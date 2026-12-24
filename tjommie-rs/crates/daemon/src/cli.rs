//! `packages/daemon/src/cli.ts`: finding, launching and stopping the provider CLIs. Every process starts through
//! `spawn::command()`, so none opens a console window, and every CLI gets a scrubbed environment: it must use the
//! login in its Tjommie account folder, never keys or config folders the daemon happens to inherit.
//!
//! `openConsole` is not ported: nothing calls it, and the owner's rule is that sign-in never opens a console.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::fmt;
use std::future::Future;
use std::io;
use std::io::Read as _;
use std::path::{Path, PathBuf};
use std::pin::Pin;
use std::process::Stdio;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, LazyLock, Mutex, PoisonError};
use std::time::Duration;

use futures_util::future::Shared;
use protocol::model::Provider;
use regex::Regex;
use sha2::{Digest, Sha256};
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite};
use tokio::sync::watch;

use crate::providers::codex_rpc::{self, CodexServer};
use crate::providers::{ApiKey, ProviderError};

pub type BoxFuture<'a, T> = Pin<Box<dyn Future<Output = T> + Send + 'a>>;

/// A process environment. Keys keep their case, as on `process.env`.
pub type Env = BTreeMap<String, String>;

/// An npm-installed Codex whose native binary runs directly (`codexPackage` in TypeScript).
#[derive(Debug, Clone, PartialEq)]
pub struct CodexPackage {
    pub root: String,
    pub path_dir: Option<String>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct CliCommand {
    pub file: String,
    pub args: Vec<String>,
    pub codex_package: Option<CodexPackage>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct LaunchOptions {
    pub cwd: String,
    pub env: Env,
    /// Only this explicit private capability restores a key after inherited-environment scrubbing.
    pub claude_api_key: Option<ApiKey>,
    /// The same for another provider's pasted key, under the name its program reads it by.
    pub provider_key: Option<(&'static str, ApiKey)>,
}

/// How a child ended: Node's `exit` event, or its `error` event (it failed to start or was lost).
#[derive(Debug, Clone, PartialEq)]
pub enum CliExit {
    Exited {
        code: Option<i32>,
        signal: Option<String>,
    },
    Failed(String),
}

/// Stops the child's whole process tree and waits for it (`killTreeAndWait(child.pid)`). Claude's fire-and-forget
/// `killTree` is the same call, unawaited.
pub type KillTree = Arc<dyn Fn() -> BoxFuture<'static, Result<(), String>> + Send + Sync>;

/// A worker's proof that a child's whole process tree has gone (`workerProcessRetired`). An error means the tree may
/// still run.
pub type Retirement = Shared<BoxFuture<'static, Result<(), String>>>;

type ExitListener = Box<dyn FnOnce(&CliExit) + Send>;

struct ExitState {
    status: watch::Sender<Option<CliExit>>,
    listeners: Mutex<Vec<ExitListener>>,
}

/// A child's exit, like Node's `exit` event plus `exitCode`: listeners run synchronously when it fires.
#[derive(Clone)]
pub struct ChildExit(Arc<ExitState>);

impl Default for ChildExit {
    fn default() -> Self {
        Self::new()
    }
}

impl ChildExit {
    pub fn new() -> Self {
        ChildExit(Arc::new(ExitState {
            status: watch::channel(None).0,
            listeners: Mutex::new(Vec::new()),
        }))
    }

    /// Records the exit and runs the listeners. Only the first call counts.
    pub fn fire(&self, exit: CliExit) {
        let first = self
            .0
            .status
            .send_if_modified(|status| status.is_none() && status.replace(exit.clone()).is_none());
        if first {
            let listeners =
                std::mem::take(&mut *self.0.listeners.lock().expect("exit listeners lock"));
            listeners.into_iter().for_each(|listener| listener(&exit));
        }
    }

    /// Runs `listener` when the child exits, or now if it already has.
    pub fn on_exit(&self, listener: impl FnOnce(&CliExit) + Send + 'static) {
        let mut listeners = self.0.listeners.lock().expect("exit listeners lock");
        match self.status() {
            Some(exit) => {
                drop(listeners);
                listener(&exit);
            }
            None => listeners.push(Box::new(listener)),
        }
    }

    pub fn status(&self) -> Option<CliExit> {
        self.0.status.borrow().clone()
    }

    pub async fn wait(&self) -> CliExit {
        let mut status = self.0.status.subscribe();
        let exit = status
            .wait_for(Option::is_some)
            .await
            .expect("the sender lives in self");
        exit.clone().expect("waited for an exit")
    }
}

/// A launched CLI with piped stdio.
pub struct CliChild {
    pub pid: Option<u32>,
    pub stdin: Box<dyn AsyncWrite + Send + Unpin>,
    pub stdout: Box<dyn AsyncRead + Send + Unpin>,
    pub stderr: Box<dyn AsyncRead + Send + Unpin>,
    pub exit: ChildExit,
    pub kill_tree: KillTree,
    /// Set for a child inside a worker boundary, whose exit alone doesn't prove its tree has gone.
    pub retirement: Option<Retirement>,
}

pub trait CliHost: Send + Sync {
    /// `launchCli`: starts `cmd` with `args` appended, in `options.cwd` with exactly `options.env`.
    fn launch<'a>(
        &'a self,
        cmd: &'a CliCommand,
        args: Vec<String>,
        options: LaunchOptions,
    ) -> BoxFuture<'a, io::Result<CliChild>>;

    /// `startCodexServer`. Tests replace this to drive a Codex session's RPC directly, as the TypeScript tests mock it.
    fn start_codex_server<'a>(
        &'a self,
        cmd: &'a CliCommand,
        env: &'a Env,
        cwd: &'a str,
        ephemeral_auth: bool,
    ) -> BoxFuture<'a, Result<CodexServer, ProviderError>> {
        Box::pin(codex_rpc::start_codex_server(
            self,
            cmd,
            env,
            cwd,
            ephemeral_auth,
        ))
    }

    /// `prepareProviderDirectories`: lets the worker boundary reach these folders. Nothing to do without one.
    fn prepare_provider_directories(
        &self,
        _folders: Vec<PathBuf>,
    ) -> BoxFuture<'_, io::Result<()>> {
        Box::pin(async { Ok(()) })
    }

    // The rest of `cli.ts` that setup uses. The defaults run nothing: a fake that doesn't override one sees "not
    // installed", never a real process.

    /// `resolveCli(name)` on this host.
    fn find_cli(&self, _name: Provider) -> Option<CliCommand> {
        None
    }

    /// `runCli`.
    fn run_cli<'a>(
        &'a self,
        _cmd: &'a CliCommand,
        _args: &'a [String],
        _env: &'a Env,
        _timeout: Duration,
    ) -> BoxFuture<'a, io::Result<CliOutput>> {
        Box::pin(async {
            Ok(CliOutput {
                code: None,
                stdout: String::new(),
                stderr: "This host runs no CLI.".into(),
            })
        })
    }

    /// `openUrl`.
    fn open_url(&self, _url: &str) -> Result<(), String> {
        Err("This host opens no browser.".into())
    }

    /// `providerAccountFolder`.
    fn provider_account_folder(&self, folder: &str) -> String {
        folder.to_string()
    }

    /// `workerAccountsRoot`.
    fn worker_accounts_root(&self) -> Option<PathBuf> {
        None
    }

    /// `cliEnv(extra, base)`, mapping account folders into the worker.
    fn cli_env_from(&self, extra: &Env, base: &Env) -> Env {
        cli_env(extra, base)
    }
}

/// What a short command run printed (`runCli`).
#[derive(Debug, Clone, PartialEq)]
pub struct CliOutput {
    pub code: Option<i32>,
    pub stdout: String,
    pub stderr: String,
}

/// `WorkerLaunchTerminationError`: a worker launch whose process tree may still run. It is never an ordinary failure:
/// the account and its folders stay reserved.
#[derive(Debug)]
pub struct WorkerTermination;

pub const WORKER_TERMINATION: &str = "The Windows worker launch could not confirm process-tree termination. Keep its account and working folders reserved.";

impl fmt::Display for WorkerTermination {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(WORKER_TERMINATION)
    }
}

impl std::error::Error for WorkerTermination {}

pub fn is_worker_termination(error: &io::Error) -> bool {
    error
        .get_ref()
        .is_some_and(|inner| inner.is::<WorkerTermination>())
}

/// The Windows worker that runs provider CLIs under their own account (spec §3.8). T2.3 implements it; `SystemCli`
/// routes launches, folder grants and CLI lookup through it when it is required.
pub trait WorkerBoundary: Send + Sync {
    fn required(&self) -> bool;
    fn purpose(&self) -> WorkerPurpose;
    /// `configuration()`'s `(workerSid, peerSid)`, or `None` when the configuration can't be read.
    fn sids(&self) -> Option<(String, String)>;
    /// `configuration().workerRoot`: account folders live under its `accounts` folder.
    fn worker_root(&self) -> PathBuf;
    /// `configuration().runtimeRoot`: the only place a worker's CLIs are found.
    fn runtime_root(&self) -> PathBuf;
    fn grant_directory<'a>(&'a self, folder: &'a Path) -> BoxFuture<'a, io::Result<()>>;
    /// Launches inside the worker. A `WorkerTermination` error means the launch may have left a running tree.
    fn spawn<'a>(
        &'a self,
        file: &'a str,
        args: Vec<String>,
        cwd: &'a str,
        env: Env,
    ) -> BoxFuture<'a, io::Result<CliChild>>;
}

/// A worker's half of the provider/review pair.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WorkerPurpose {
    Provider,
    Review,
}

type WorkerPair = (Arc<dyn WorkerBoundary>, Arc<dyn WorkerBoundary>);

/// `installWindowsWorker` and `workerCliExclusive` (`cli.ts:12-27`): the daemon's installed provider and review workers,
/// and whether any CLI has run outside them. One per daemon, shared with its `SystemCli`s (`reporting_to`) and its
/// boundaries' `exclusive` checks, instead of TypeScript's module globals.
#[derive(Default)]
pub struct WorkerInstall {
    installed: Mutex<Option<WorkerPair>>,
    legacy_used: AtomicBool,
}

/// An installed pair. Dropping it uninstalls the pair.
pub struct InstalledWorkers {
    install: Arc<WorkerInstall>,
    pair: WorkerPair,
}

impl WorkerInstall {
    fn installed(&self) -> std::sync::MutexGuard<'_, Option<WorkerPair>> {
        self.installed
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
    }

    /// Makes this pair the daemon's CLI launch path: a provider and a review worker under two different accounts, each
    /// the other's peer. Pair the boundaries both ways first: pairing runs the rest of `validateWorkerPair` (owner,
    /// roots, names, credential targets, provisioning) and lets each see the other's receipts.
    pub fn install(
        self: &Arc<Self>,
        worker: Arc<dyn WorkerBoundary>,
        review: Arc<dyn WorkerBoundary>,
    ) -> Result<InstalledWorkers, String> {
        let mut installed = self.installed();
        if installed.is_some() {
            return Err("A different Windows worker boundary is already installed.".into());
        }
        let peers = match (worker.sids(), review.sids()) {
            (Some((worker_sid, worker_peer)), Some((review_sid, review_peer))) => {
                worker_sid != review_sid && worker_peer == review_sid && review_peer == worker_sid
            }
            _ => false,
        };
        if worker.purpose() != WorkerPurpose::Provider
            || review.purpose() != WorkerPurpose::Review
            || !peers
        {
            return Err("review_isolated_identity_unavailable".into());
        }
        *installed = Some((Arc::clone(&worker), Arc::clone(&review)));
        Ok(InstalledWorkers {
            install: Arc::clone(self),
            pair: (worker, review),
        })
    }

    /// `workerCliExclusive`: a worker of this purpose is installed and no CLI has run outside the pair. A boundary's
    /// `exclusive` option is `move || install.exclusive(purpose)`. ponytail: identity by purpose, since one daemon
    /// builds one pair; compare boundaries if a daemon ever holds two.
    pub fn exclusive(&self, purpose: WorkerPurpose) -> bool {
        let installed = self.installed();
        let present = installed.as_ref().is_some_and(|(worker, review)| {
            worker.purpose() == purpose || review.purpose() == purpose
        });
        present && !self.legacy_used.load(Ordering::SeqCst)
    }

    fn legacy_launch(&self) {
        self.legacy_used.store(true, Ordering::SeqCst);
    }
}

impl Drop for InstalledWorkers {
    fn drop(&mut self) {
        let mut installed = self.install.installed();
        let ours = installed.as_ref().is_some_and(|(worker, review)| {
            Arc::ptr_eq(worker, &self.pair.0) && Arc::ptr_eq(review, &self.pair.1)
        });
        if ours {
            *installed = None;
        }
    }
}

const STRIPPED_ENV: [&str; 20] = [
    "ANTHROPIC_API_KEY",
    "ANTHROPIC_AUTH_TOKEN",
    "CLAUDE_CODE_OAUTH_TOKEN",
    "CLAUDE_CONFIG_DIR",
    "CLAUDECODE",
    "CLAUDE_CODE_ENTRYPOINT",
    "OPENAI_API_KEY",
    "CODEX_API_KEY",
    "CODEX_HOME",
    "CODEX_MANAGED_PACKAGE_ROOT",
    "CODEX_MANAGED_BY_NPM",
    "CODEX_MANAGED_BY_PNPM",
    "CODEX_MANAGED_BY_BUN",
    "CODEX_MANAGED_BY_VITE_PLUS",
    "ANTHROPIC_BASE_URL",
    "ANTHROPIC_CUSTOM_HEADERS",
    "CLAUDE_CODE_USE_BEDROCK",
    "CLAUDE_CODE_USE_VERTEX",
    "OPENAI_BASE_URL",
    "OPENAI_API_BASE",
];
// `(?i-u)`: JavaScript's `/i` without `/u` folds ASCII only.
static SECRET_ENV: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new("(?i-u)(TOKEN|SECRET|PASSWORD|PASSWD|CREDENTIAL|CREDENTIALS|PRIVATE_KEY|API_KEY|ACCESS_KEY|_KEY)$").unwrap()
});
static CLOUD_ENV: LazyLock<Regex> =
    LazyLock::new(|| Regex::new("(?i-u)^(AWS_|AZURE_|GOOGLE_|GCP_)").unwrap());

fn is_account_folder_key(key: &str) -> bool {
    matches!(
        key.to_uppercase().as_str(),
        "CODEX_HOME" | "CLAUDE_CONFIG_DIR"
    )
}

/// The daemon's own environment.
pub fn process_env() -> Env {
    std::env::vars_os()
        .map(|(key, value)| {
            (
                key.to_string_lossy().into_owned(),
                value.to_string_lossy().into_owned(),
            )
        })
        .collect()
}

/// `cliEnv(extra, base)`: `base` without inherited keys, config folders, endpoint overrides, secrets or cloud settings,
/// then `extra` (secrets and cloud settings still dropped).
pub fn cli_env(extra: &Env, base: &Env) -> Env {
    cli_env_mapped(extra, base, &|folder| folder.to_string())
}

fn cli_env_mapped(extra: &Env, base: &Env, map_folder: &dyn Fn(&str) -> String) -> Env {
    // Prompt caching is always on, so nothing may switch it off.
    let allowed = |key: &str| {
        !SECRET_ENV.is_match(key)
            && !CLOUD_ENV.is_match(key)
            && !key.to_uppercase().starts_with("DISABLE_PROMPT_CACHING")
    };
    let mut env: Env = base
        .iter()
        .filter(|(key, _)| !STRIPPED_ENV.contains(&key.to_uppercase().as_str()) && allowed(key))
        .map(|(key, value)| (key.clone(), value.clone()))
        .collect();
    for (key, value) in extra.iter().filter(|(key, _)| allowed(key)) {
        env.insert(
            key.clone(),
            if is_account_folder_key(key) {
                map_folder(value)
            } else {
                value.clone()
            },
        );
    }
    env
}

fn safe_child_env(env: &Env, map_folder: &dyn Fn(&str) -> String) -> Env {
    let folders: Env = env
        .iter()
        .filter(|(key, _)| is_account_folder_key(key))
        .map(|(key, value)| (key.clone(), value.clone()))
        .collect();
    cli_env_mapped(&folders, env, map_folder)
}

#[cfg(windows)]
const PATH_SEPARATOR: &str = ";";
#[cfg(not(windows))]
const PATH_SEPARATOR: &str = ":";

/// `nodeEnv`: the environment a CLI is started with.
pub fn node_env(cmd: &CliCommand, env: &Env) -> Env {
    node_env_mapped(cmd, env, &|folder| folder.to_string())
}

fn node_env_mapped(cmd: &CliCommand, env: &Env, map_folder: &dyn Fn(&str) -> String) -> Env {
    let mut safe = safe_child_env(env, map_folder);
    if let Some(package) = &cmd.codex_package {
        safe.insert("CODEX_MANAGED_PACKAGE_ROOT".into(), package.root.clone());
        safe.insert("CODEX_MANAGED_BY_NPM".into(), "1".into());
        if let Some(path_dir) = &package.path_dir {
            let path = safe
                .iter()
                .find(|(key, _)| key.eq_ignore_ascii_case("PATH"))
                .map(|(_, value)| value.clone())
                .unwrap_or_default();
            safe.retain(|key, _| !key.eq_ignore_ascii_case("PATH"));
            let joined: Vec<&str> = [path_dir.as_str(), path.as_str()]
                .into_iter()
                .filter(|part| !part.is_empty())
                .collect();
            safe.insert("PATH".into(), joined.join(PATH_SEPARATOR));
        }
    }
    // The Rust daemon never runs as Electron, so TypeScript's ELECTRON_RUN_AS_NODE has no counterpart.
    safe
}

/// Puts the explicitly selected keys back after scrubbing.
pub(crate) fn with_keys(mut env: Env, options: &LaunchOptions) -> Env {
    if let Some((name, key)) = &options.provider_key {
        env.insert((*name).into(), key.0.clone());
    }
    if let Some(key) = &options.claude_api_key {
        env.insert("ANTHROPIC_API_KEY".into(), key.0.clone());
        env.insert("CLAUDE_CODE_SUBPROCESS_ENV_SCRUB".into(), "1".into());
        env.insert("CLAUDE_CODE_PROVIDER_MANAGED_BY_HOST".into(), "1".into());
    }
    env
}

/// The platform and architecture CLI lookup resolves for (`process.platform`, `process.arch`).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Runtime {
    pub platform: &'static str,
    pub arch: &'static str,
}

impl Runtime {
    pub fn current() -> Self {
        let arch = match std::env::consts::ARCH {
            "x86_64" => "x64",
            "aarch64" => "arm64",
            "x86" => "ia32",
            other => other,
        };
        Runtime {
            platform: match std::env::consts::OS {
                "windows" => "win32",
                "macos" => "darwin",
                other => other,
            },
            arch,
        }
    }
}

fn npm_entry(name: Provider) -> Option<PathBuf> {
    let parts: &[&str] = match name {
        Provider::Claude => &["@anthropic-ai", "claude-code", "cli.js"],
        Provider::Codex => &["@openai", "codex", "bin", "codex.js"],
        // Their installers give a native program, found on PATH.
        Provider::Opencode | Provider::Antigravity | Provider::Openrouter => return None,
        Provider::Unknown => return None,
    };
    Some(
        parts
            .iter()
            .fold(PathBuf::from("node_modules"), |path, part| path.join(part)),
    )
}

fn cli_name(name: Provider) -> Option<&'static str> {
    match name {
        Provider::Claude => Some("claude"),
        Provider::Codex => Some("codex"),
        Provider::Opencode => Some("opencode"),
        Provider::Antigravity => Some("agy"),
        Provider::Openrouter => Some("opencode"),
        Provider::Unknown => None,
    }
}

fn text(path: &Path) -> String {
    path.to_string_lossy().into_owned()
}

fn plain(path: PathBuf) -> PathBuf {
    let shown = text(&path);
    match shown.strip_prefix(r"\\?\UNC\") {
        Some(rest) => PathBuf::from(format!(r"\\{rest}")),
        None => shown.strip_prefix(r"\\?\").map_or(path, PathBuf::from),
    }
}

/// Prefer native executables: Codex's npm wrapper starts its binary without windowsHide, opening a terminal even when
/// the wrapper is hidden. Unknown layouts keep their JS entry.
fn npm_codex(entry: &Path, runtime: Runtime) -> Option<CliCommand> {
    if !["win32", "darwin"].contains(&runtime.platform) || !["x64", "arm64"].contains(&runtime.arch)
    {
        return None;
    }
    let (triple, exe) = match (runtime.platform, runtime.arch) {
        ("win32", "x64") => ("x86_64-pc-windows-msvc", "codex.exe"),
        ("win32", _) => ("aarch64-pc-windows-msvc", "codex.exe"),
        (_, "x64") => ("x86_64-apple-darwin", "codex"),
        _ => ("aarch64-apple-darwin", "codex"),
    };
    let canonical = plain(std::fs::canonicalize(entry).ok()?);
    let root = canonical.parent()?.parent()?.to_path_buf();
    // Node's module lookup for @openai/codex-<platform>-<arch>; older npm releases bundle vendor in the main package.
    let platform_package = Path::new("node_modules")
        .join("@openai")
        .join(format!("codex-{}-{}", runtime.platform, runtime.arch))
        .join("package.json");
    let vendor = canonical
        .parent()?
        .ancestors()
        .filter(|dir| dir.file_name().is_none_or(|name| name != "node_modules"))
        .map(|dir| dir.join(&platform_package))
        .find(|candidate| candidate.is_file())
        .and_then(|package| Some(package.parent()?.join("vendor")))
        .unwrap_or_else(|| root.join("vendor"));
    let target = vendor.join(triple);
    let file = [target.join("bin").join(exe), target.join("codex").join(exe)]
        .into_iter()
        .find(|file| file.exists())?;
    let path_dir = target.join("path");
    Some(CliCommand {
        file: text(&file),
        args: vec![],
        codex_package: Some(CodexPackage {
            root: text(&root),
            path_dir: path_dir.exists().then(|| text(&path_dir)),
        }),
    })
}

/// npm on Windows puts only `opencode.cmd` on PATH, which is never started. The program is inside the package: in
/// `bin` once the install script has run (a text stub until then), and in the platform package either way.
fn npm_opencode(dir: &Path, arch: &str) -> Option<PathBuf> {
    let modules = dir.join("node_modules");
    [
        ("@opencode/cli", "@opencode/cli-windows"),
        ("opencode-ai", "opencode-windows"),
    ]
    .into_iter()
    .flat_map(|(main, platform)| {
        let main = modules.join(main);
        let nested = main.join("node_modules");
        [
            main,
            nested.join(format!("{platform}-{arch}")),
            nested.join(format!("{platform}-{arch}-baseline")),
        ]
    })
    .map(|package| package.join("bin").join("opencode.exe"))
    .find(|file| {
        let mut magic = [0; 2];
        std::fs::File::open(file).is_ok_and(|mut file| file.read_exact(&mut magic).is_ok())
            && magic == *b"MZ"
    })
}

/// Runs and stops the provider CLIs on this PC, inside the worker boundary when one is required.
pub struct SystemCli {
    worker: Option<Arc<dyn WorkerBoundary>>,
    /// Told about every launch outside a required worker (`legacyUsed`).
    install: Option<Arc<WorkerInstall>>,
    /// Owner account folders already mapped into the worker, by lower-cased resolved path.
    account_folders: Mutex<HashMap<String, String>>,
    /// Fixed folders searched after PATH, outside Windows.
    system_dirs: Vec<PathBuf>,
}

impl Default for SystemCli {
    fn default() -> Self {
        Self::new()
    }
}

fn resolved_lower(path: &str) -> String {
    crate::win::cred::resolve(Path::new(path))
        .unwrap_or_else(|_| path.to_string())
        .to_lowercase()
}

impl SystemCli {
    /// Launches directly, with no worker boundary.
    pub fn new() -> Self {
        SystemCli {
            worker: None,
            install: None,
            account_folders: Mutex::default(),
            system_dirs: ["/opt/homebrew/bin", "/usr/local/bin"]
                .map(PathBuf::from)
                .to_vec(),
        }
    }

    pub fn with_worker(worker: Arc<dyn WorkerBoundary>) -> Self {
        SystemCli {
            worker: Some(worker),
            ..Self::new()
        }
    }

    /// Replaces the fixed folders searched after PATH, so a test never finds the host's own installs.
    pub fn with_system_dirs(mut self, dirs: Vec<PathBuf>) -> Self {
        self.system_dirs = dirs;
        self
    }

    /// Reports launches outside a required worker to the daemon's worker install, which then stops being exclusive.
    pub fn reporting_to(mut self, install: Arc<WorkerInstall>) -> Self {
        self.install = Some(install);
        self
    }

    fn legacy_launch(&self) {
        if let Some(install) = &self.install {
            install.legacy_launch();
        }
    }

    fn boundary(&self) -> Option<&Arc<dyn WorkerBoundary>> {
        self.worker.as_ref().filter(|worker| worker.required())
    }

    /// `workerAccountsRoot`.
    pub fn worker_accounts_root(&self) -> Option<PathBuf> {
        self.boundary()
            .map(|worker| worker.worker_root().join("accounts"))
    }

    /// `providerAccountFolder`: an owner account folder's private copy inside the worker root, named by a hash of its
    /// path. Folders already inside the worker root, and every folder without a worker, stay as they are.
    pub fn provider_account_folder(&self, folder: &str) -> String {
        let Some(worker) = self.boundary() else {
            return folder.to_string();
        };
        let root = text(&worker.worker_root());
        let (root_key, folder_key) = (resolved_lower(&root), resolved_lower(folder));
        let separator = std::path::MAIN_SEPARATOR;
        let inside = folder_key == root_key
            || folder_key.starts_with(&format!(
                "{}{separator}",
                root_key.trim_end_matches(separator)
            ));
        if inside {
            return folder.to_string();
        }
        let hash = format!("{:x}", Sha256::digest(folder_key.as_bytes()));
        let mapped = text(&Path::new(&root).join("accounts").join(&hash[..24]));
        self.account_folders
            .lock()
            .expect("account folders lock")
            .insert(folder_key, mapped.clone());
        mapped
    }

    /// `cliEnv(extra)` over the daemon's own environment.
    pub fn cli_env(&self, extra: &Env) -> Env {
        self.cli_env_from(extra, &process_env())
    }

    pub fn cli_env_from(&self, extra: &Env, base: &Env) -> Env {
        cli_env_mapped(extra, base, &|folder| self.provider_account_folder(folder))
    }

    /// `resolveCli`: the native executable on PATH, else an npm install. Inside a worker, only its protected runtime.
    pub fn resolve_cli(&self, name: Provider, env: &Env, runtime: Runtime) -> Option<CliCommand> {
        let cli = cli_name(name)?;
        let npm = npm_entry(name);
        let command = |file: &Path, args: Vec<String>| CliCommand {
            file: text(file),
            args,
            codex_package: None,
        };
        if let Some(worker) = self.boundary() {
            let root = worker.runtime_root();
            for file in [
                root.join(format!("{cli}.exe")),
                root.join(cli).join(format!("{cli}.exe")),
            ] {
                if file.exists() {
                    return Some(command(&file, vec![]));
                }
            }
            if cli == "opencode" {
                return npm_opencode(&root, runtime.arch).map(|file| command(&file, vec![]));
            }
            let entry = root.join(npm?);
            if !entry.exists() {
                return None;
            }
            if name == Provider::Codex
                && let Some(native) = npm_codex(&entry, runtime)
            {
                return Some(native);
            }
            let node = root.join("node.exe");
            return node.exists().then(|| command(&node, vec![text(&entry)]));
        }
        let path = env
            .iter()
            .find(|(key, _)| key.eq_ignore_ascii_case("PATH"))
            .map(|(_, value)| value.as_str())
            .unwrap_or("");
        // Relative entries (`.`) would make the lookup depend on the daemon's working directory.
        let mut dirs: Vec<PathBuf> = path
            .split(PATH_SEPARATOR)
            .map(PathBuf::from)
            .filter(|dir| dir.is_absolute())
            .collect();
        let windows = runtime.platform == "win32";
        if !windows {
            dirs.extend(unix_install_dirs(&self.system_dirs, env));
        }
        let exe = if windows {
            format!("{cli}.exe")
        } else {
            cli.to_string()
        };
        let found = dirs
            .iter()
            .map(|dir| dir.join(&exe))
            .find(|file| file.exists());
        // npm on Unix links `bin/<cli>` to the JS entry. Treat that as an npm install: run directly, its `env node`
        // line fails under a Dock-launched app's PATH.
        let linked_entry = found
            .as_deref()
            .filter(|_| !windows)
            .and_then(|file| std::fs::canonicalize(file).ok())
            .filter(|target| {
                target
                    .extension()
                    .is_some_and(|extension| extension == "js")
            });
        let own_node = found
            .as_deref()
            .filter(|_| linked_entry.is_some())
            .and_then(Path::parent)
            .and_then(|bin| version_manager_node(bin, env));
        let entry = match (linked_entry, found) {
            (Some(entry), _) => entry,
            (None, Some(file)) => return Some(command(&file, vec![])),
            (None, None) if windows && cli == "opencode" => {
                return dirs
                    .iter()
                    .find_map(|dir| npm_opencode(dir, runtime.arch))
                    .map(|file| command(&file, vec![]));
            }
            (None, None) => dirs
                .iter()
                .map(|dir| Some(dir.join(npm.as_ref()?)))
                .collect::<Option<Vec<_>>>()?
                .into_iter()
                .find(|entry| entry.exists())?,
        };
        if name == Provider::Codex
            && let Some(native) = npm_codex(&entry, runtime)
        {
            return Some(native);
        }
        // TypeScript runs a JS entry on its own Node. The Rust daemon has none, so it uses the Node on PATH, unless a
        // version manager installed the entry beside its own.
        let node_name = if windows { "node.exe" } else { "node" };
        let node = own_node.or_else(|| {
            dirs.iter()
                .map(|dir| dir.join(node_name))
                .find(|file| file.exists())
        })?;
        Some(command(&node, vec![text(&entry)]))
    }

    /// `runCli`: runs a short command (version and status checks) and collects its output, stopping its tree after
    /// `timeout`. The only error is a `WorkerTermination`; a failed start is an output with no code.
    pub async fn run_cli(
        &self,
        cmd: &CliCommand,
        args: &[String],
        env: &Env,
        timeout: Duration,
    ) -> io::Result<CliOutput> {
        if self.boundary().is_none() {
            self.legacy_launch();
            let mut command = crate::spawn::command(&cmd.file);
            command
                .args(&cmd.args)
                .args(args)
                .env_clear()
                .envs(node_env(cmd, env))
                .stdin(Stdio::null())
                .stdout(Stdio::piped())
                .stderr(Stdio::piped());
            return Ok(
                match tokio::process::Command::from(std::process::Command::from(command)).spawn() {
                    Ok(child) => collect(wrap(child), timeout).await?,
                    Err(error) => CliOutput {
                        code: None,
                        stdout: String::new(),
                        stderr: error.to_string(),
                    },
                },
            );
        }
        let cwd = ["CODEX_HOME", "CLAUDE_CONFIG_DIR"]
            .iter()
            .find_map(|key| env.get(*key).cloned())
            .unwrap_or_else(|| text(&std::env::current_dir().unwrap_or_default()));
        match self
            .launch(
                cmd,
                args.to_vec(),
                LaunchOptions {
                    cwd,
                    env: env.clone(),
                    claude_api_key: None,
                    provider_key: None,
                },
            )
            .await
        {
            Ok(child) => collect(child, timeout).await,
            Err(error) if is_worker_termination(&error) => Err(error),
            Err(_) => Ok(CliOutput {
                code: None,
                stdout: String::new(),
                stderr: "The provider could not start in its required execution boundary.".into(),
            }),
        }
    }
}

/// Where the CLIs' own installers, npm, bun, pnpm, the Node version managers (Volta, fnm, nvm, asdf, mise) and Homebrew
/// put commands that a Dock-launched app's PATH lacks. The user's own folders come before Homebrew and `/usr/local`, as
/// in a login shell, so a newer installer copy beats an old cask (#76). The home folder comes from the environment at
/// run time.
fn unix_install_dirs(system_dirs: &[PathBuf], env: &Env) -> Vec<PathBuf> {
    let home = env
        .get("HOME")
        .map(PathBuf::from)
        .filter(|home| home.is_absolute());
    let mut dirs = vec![];
    let mut shims = vec![];
    if let Some(home) = home {
        dirs.extend(
            [
                ".local/bin",
                ".npm-global/bin",
                ".volta/bin",
                ".bun/bin",
                // OpenCode's own installer.
                ".opencode/bin",
                // pnpm's global folder on a Mac (`PNPM_HOME`).
                "Library/pnpm",
                // Claude Code's older local install: its wrapper script needs `node` on PATH, the link beside it doesn't.
                ".claude/local/node_modules/.bin",
                // fnm's per-shell folders come and go; its default alias stays.
                ".local/share/fnm/aliases/default/bin",
                "Library/Application Support/fnm/aliases/default/bin",
            ]
            .map(|folder| home.join(folder)),
        );
        dirs.extend(node_version_bins(&home));
        // Last: the shims need asdf or mise itself to pick a version. Best effort.
        shims = [".asdf/shims", ".local/share/mise/shims"]
            .map(|folder| home.join(folder))
            .to_vec();
    }
    dirs.extend_from_slice(system_dirs);
    dirs.extend(shims);
    dirs
}

/// Where nvm, asdf and mise keep a folder per Node version.
const NODE_VERSION_ROOTS: [&str; 3] = [
    ".nvm/versions/node",
    ".asdf/installs/nodejs",
    ".local/share/mise/installs/node",
];

/// The `node` in `bin`, if that is a Node version's own folder under nvm, asdf, mise or fnm.
fn version_manager_node(bin: &Path, env: &Env) -> Option<PathBuf> {
    let home = Path::new(env.get("HOME")?);
    let managed = NODE_VERSION_ROOTS
        .iter()
        .any(|root| bin.starts_with(home.join(root)))
        || bin.ends_with("fnm/aliases/default/bin");
    Some(bin.join("node")).filter(|node| managed && node.exists())
}

/// Every Node version's `bin` under nvm, asdf and mise, newest first: a CLI installed under an older Node is found too,
/// and none of them has a fixed folder for its default.
fn node_version_bins(home: &Path) -> Vec<PathBuf> {
    let mut bins = vec![];
    for root in NODE_VERSION_ROOTS {
        let Ok(entries) = std::fs::read_dir(home.join(root)) else {
            continue;
        };
        let mut versions: Vec<(Vec<u32>, PathBuf)> = entries
            .flatten()
            .filter_map(|entry| {
                let version = entry
                    .file_name()
                    .to_str()?
                    .trim_start_matches('v')
                    .split('.')
                    .map(|part| part.parse().ok())
                    .collect::<Option<Vec<u32>>>()?;
                Some((version, entry.path().join("bin")))
            })
            .collect();
        versions.sort_by(|a, b| b.cmp(a));
        bins.extend(versions.into_iter().map(|(_, bin)| bin));
    }
    bins
}

impl CliHost for SystemCli {
    fn launch<'a>(
        &'a self,
        cmd: &'a CliCommand,
        args: Vec<String>,
        options: LaunchOptions,
    ) -> BoxFuture<'a, io::Result<CliChild>> {
        Box::pin(async move {
            let map = |folder: &str| self.provider_account_folder(folder);
            let env = with_keys(node_env_mapped(cmd, &options.env, &map), &options);
            let all: Vec<String> = cmd.args.iter().cloned().chain(args).collect();
            if let Some(worker) = self.boundary() {
                let mapped = self
                    .account_folders
                    .lock()
                    .expect("account folders lock")
                    .get(&resolved_lower(&options.cwd))
                    .cloned();
                let cwd = mapped.unwrap_or(options.cwd);
                return worker.spawn(&cmd.file, all, &cwd, env).await;
            }
            self.legacy_launch();
            // This is a new pipe for the CLI protocol. It never shares the daemon's token input pipe.
            let mut command = crate::spawn::command(&cmd.file);
            command
                .args(&all)
                .env_clear()
                .envs(&env)
                .current_dir(&options.cwd)
                .stdin(Stdio::piped())
                .stdout(Stdio::piped())
                .stderr(Stdio::piped());
            Ok(wrap(
                tokio::process::Command::from(std::process::Command::from(command)).spawn()?,
            ))
        })
    }

    fn find_cli(&self, name: Provider) -> Option<CliCommand> {
        self.resolve_cli(name, &process_env(), Runtime::current())
    }

    fn run_cli<'a>(
        &'a self,
        cmd: &'a CliCommand,
        args: &'a [String],
        env: &'a Env,
        timeout: Duration,
    ) -> BoxFuture<'a, io::Result<CliOutput>> {
        Box::pin(SystemCli::run_cli(self, cmd, args, env, timeout))
    }

    fn open_url(&self, url: &str) -> Result<(), String> {
        open_url(url)
    }

    fn provider_account_folder(&self, folder: &str) -> String {
        SystemCli::provider_account_folder(self, folder)
    }

    fn worker_accounts_root(&self) -> Option<PathBuf> {
        SystemCli::worker_accounts_root(self)
    }

    fn cli_env_from(&self, extra: &Env, base: &Env) -> Env {
        SystemCli::cli_env_from(self, extra, base)
    }

    fn prepare_provider_directories(&self, folders: Vec<PathBuf>) -> BoxFuture<'_, io::Result<()>> {
        Box::pin(async move {
            let Some(worker) = self.boundary() else {
                return Ok(());
            };
            let mut seen = HashSet::new();
            for folder in folders
                .into_iter()
                .filter(|folder| seen.insert(folder.clone()))
            {
                worker.grant_directory(&folder).await?;
            }
            Ok(())
        })
    }
}

fn wrap(mut child: tokio::process::Child) -> CliChild {
    let pid = child.id();
    let stdin: Box<dyn AsyncWrite + Send + Unpin> = match child.stdin.take() {
        Some(stdin) => Box::new(stdin),
        None => Box::new(tokio::io::sink()),
    };
    let stdout: Box<dyn AsyncRead + Send + Unpin> = match child.stdout.take() {
        Some(stdout) => Box::new(stdout),
        None => Box::new(tokio::io::empty()),
    };
    let stderr: Box<dyn AsyncRead + Send + Unpin> = match child.stderr.take() {
        Some(stderr) => Box::new(stderr),
        None => Box::new(tokio::io::empty()),
    };
    let exit = ChildExit::new();
    #[cfg(unix)]
    let retired = Arc::new(AtomicBool::new(false));
    #[cfg(unix)]
    if let Some(pid) = pid {
        children().insert(pid, (exit.clone(), Arc::clone(&retired)));
    }
    tokio::spawn({
        let exit = exit.clone();
        #[cfg(unix)]
        let retired = Arc::clone(&retired);
        async move {
            exit.fire(match child.wait().await {
                Ok(status) => CliExit::Exited {
                    code: status.code(),
                    signal: None,
                },
                Err(error) => CliExit::Failed(error.to_string()),
            });
            #[cfg(unix)]
            group_retired(pid, &exit, &retired);
        }
    });
    #[cfg(unix)]
    let seen = exit.clone();
    let kill_tree: KillTree = Arc::new(move || {
        #[cfg(unix)]
        let skip = group_retired(pid, &seen, &retired);
        Box::pin(async move {
            #[cfg(unix)]
            if skip {
                return Ok(());
            }
            kill_tree_and_wait(pid)
                .await
                .map_err(|error| error.to_string())
        })
    });
    CliChild {
        pid,
        stdin,
        stdout,
        stderr,
        exit,
        kill_tree,
        retirement: None,
    }
}

pub(crate) async fn collect(child: CliChild, timeout: Duration) -> io::Result<CliOutput> {
    let CliChild {
        stdin,
        mut stdout,
        mut stderr,
        exit,
        kill_tree,
        retirement,
        ..
    } = child;
    drop(stdin);
    let timer = tokio::spawn(async move {
        tokio::time::sleep(timeout).await;
        let _ = kill_tree().await;
    });
    let (mut out, mut err) = (Vec::new(), Vec::new());
    let _ = tokio::join!(stdout.read_to_end(&mut out), stderr.read_to_end(&mut err));
    let status = exit.wait().await;
    timer.abort();
    if let Some(proof) = retirement {
        proof
            .await
            .map_err(|_| io::Error::other(WorkerTermination))?;
    }
    let (stdout, stderr) = (
        String::from_utf8_lossy(&out).into_owned(),
        String::from_utf8_lossy(&err).into_owned(),
    );
    Ok(match status {
        CliExit::Exited { code, .. } => CliOutput {
            code,
            stdout,
            stderr,
        },
        CliExit::Failed(error) => CliOutput {
            code: None,
            stdout,
            stderr: error,
        },
    })
}

/// A Windows system tool by absolute path: `%SystemRoot%\System32\<program>`, or `C:\Windows\System32` when `SystemRoot`
/// is unset. Never found through PATH, where Git's Unix `whoami` (which rejects `/user`) can come before the real one, and
/// any folder could hold a look-alike.
#[cfg(windows)]
pub fn system32(program: &str) -> PathBuf {
    let root =
        std::env::var_os("SystemRoot").map_or_else(|| PathBuf::from(r"C:\Windows"), PathBuf::from);
    root.join("System32").join(program)
}

/// `killTree`: stops a CLI and everything it started, without waiting. The CLIs start their own children (shells,
/// MCP servers), so stopping one means stopping its whole tree.
pub fn kill_tree(pid: Option<u32>) {
    let Some(pid) = pid else { return };
    #[cfg(unix)]
    if child_running(pid) {
        let _ = kill_group(pid);
    }
    #[cfg(windows)]
    let _ = crate::spawn::command(system32("taskkill.exe"))
        .args(["/pid", &pid.to_string(), "/T", "/F"])
        .env_clear()
        .envs(cli_env(&Env::new(), &process_env()))
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn();
}

/// Whether the child has been reaped and nothing is left in its group. From then on the system may give its PID to an
/// unrelated process, so the answer sticks in `retired`, the child leaves `CHILDREN` and that PID is never signalled
/// again.
#[cfg(unix)]
fn group_retired(pid: Option<u32>, exit: &ChildExit, retired: &AtomicBool) -> bool {
    if exit.status().is_some() && pid.is_some_and(group_gone) {
        retired.store(true, Ordering::Relaxed);
    }
    let gone = retired.load(Ordering::Relaxed);
    if let Some(pid) = pid.filter(|_| gone) {
        let mut children = children();
        // A newer child may already have this PID: only this child's own entry goes.
        if children
            .get(&pid)
            .is_some_and(|(_, other)| std::ptr::eq(Arc::as_ptr(other), retired))
        {
            children.remove(&pid);
        }
    }
    gone
}

#[cfg(unix)]
type Launched = (ChildExit, Arc<AtomicBool>);

/// Each launched child's exit and `retired` flag by PID, until its group is retired, so the PID-only `kill_tree` has
/// the same reuse guard as the child's own stop.
#[cfg(unix)]
static CHILDREN: LazyLock<Mutex<HashMap<u32, Launched>>> = LazyLock::new(Default::default);

#[cfg(unix)]
fn children() -> std::sync::MutexGuard<'static, HashMap<u32, Launched>> {
    CHILDREN.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Whether `pid` is a launched child whose group is not retired (`group_retired`): the only PIDs `kill_tree` signals.
#[cfg(unix)]
fn child_running(pid: u32) -> bool {
    // Its own statement, so the lock is released before `group_retired` takes it again.
    let child = children().get(&pid).cloned();
    child.is_some_and(|(exit, retired)| !group_retired(Some(pid), &exit, &retired))
}

/// `killpg(SIGKILL)` to the process group `spawn::command` gave the child, and to every process below it that left that
/// group. `ESRCH` (already gone) is success. A PID that is 0, 1 or out of range is refused: `killpg(0)` would be the
/// daemon's own group.
#[cfg(unix)]
fn kill_group(pid: u32) -> io::Result<()> {
    let group = libc::pid_t::try_from(pid)
        .ok()
        .filter(|group| *group > 1)
        .ok_or_else(|| io::Error::from(io::ErrorKind::InvalidInput))?;
    // Claude Code runs every shell command with `setsid`, so a command it moved to the background is in a session of its
    // own and outlives a `killpg` of the CLI's group (#71). Find them while the CLI still parents them.
    let below = descendants(pid);
    // SAFETY: killpg takes plain integers and touches no memory.
    let killed = unsafe { libc::killpg(group, libc::SIGKILL) };
    for (child, child_group) in &below {
        // A group led by a process of this tree also takes what that process started after the list was read.
        let leads = *child == *child_group && *child_group > 1 && *child_group != group;
        // SAFETY: kill and killpg take plain integers and touch no memory.
        unsafe {
            if leads {
                libc::killpg(*child_group, libc::SIGKILL);
            }
            libc::kill(*child, libc::SIGKILL);
        }
    }
    if killed == 0 {
        return Ok(());
    }
    match io::Error::last_os_error() {
        error if error.raw_os_error() == Some(libc::ESRCH) => Ok(()),
        error => Err(error),
    }
}

/// Every process below `root` as `(pid, process group)`, read from `ps`. Empty when `ps` fails.
#[cfg(unix)]
fn descendants(root: u32) -> Vec<(libc::pid_t, libc::pid_t)> {
    let output = crate::spawn::command("/bin/ps")
        .args(["-A", "-o", "pid=", "-o", "ppid=", "-o", "pgid="])
        .env_clear()
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .output();
    output.map_or_else(
        |_| Vec::new(),
        |output| tree_below(root, &String::from_utf8_lossy(&output.stdout)),
    )
}

/// The processes below `root` in `ps -o pid=,ppid=,pgid=` output, parents before their children.
#[cfg(unix)]
fn tree_below(root: u32, table: &str) -> Vec<(libc::pid_t, libc::pid_t)> {
    let rows: Vec<[libc::pid_t; 3]> = table
        .lines()
        .filter_map(|line| {
            let mut fields = line.split_whitespace().map(str::parse::<libc::pid_t>);
            match (fields.next(), fields.next(), fields.next()) {
                (Some(Ok(pid)), Some(Ok(parent)), Some(Ok(group))) if pid > 1 => {
                    Some([pid, parent, group])
                }
                _ => None,
            }
        })
        .collect();
    let Ok(root) = libc::pid_t::try_from(root) else {
        return Vec::new();
    };
    let mut found = Vec::new();
    let mut parents = vec![root];
    while let Some(parent) = parents.pop() {
        for [pid, _, group] in rows.iter().filter(|row| row[1] == parent) {
            if *pid != root && !found.iter().any(|(seen, _)| seen == pid) {
                found.push((*pid, *group));
                parents.push(*pid);
            }
        }
    }
    found
}

/// taskkill's output, keeping at most 65,536 characters of each stream.
#[derive(Debug, Clone, PartialEq)]
pub struct TaskkillReport {
    pub code: Option<i32>,
    pub stdout: String,
    pub stderr: String,
    pub stdout_truncated: bool,
    pub stderr_truncated: bool,
}

const REPORT_LIMIT: usize = 65_536;

impl TaskkillReport {
    pub fn new(code: Option<i32>, stdout: &str, stderr: &str) -> Self {
        let bounded = |text: &str| {
            (
                text.chars().take(REPORT_LIMIT).collect::<String>(),
                text.chars().nth(REPORT_LIMIT).is_some(),
            )
        };
        let ((stdout, stdout_truncated), (stderr, stderr_truncated)) =
            (bounded(stdout), bounded(stderr));
        TaskkillReport {
            code,
            stdout,
            stderr,
            stdout_truncated,
            stderr_truncated,
        }
    }
}

/// A process tree that could not be shown to have stopped. Carries no key material: taskkill output names processes.
#[derive(Debug)]
pub struct KillTreeError {
    pub pid: Option<u32>,
    pub report: Option<TaskkillReport>,
    message: String,
}

impl fmt::Display for KillTreeError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.message)
    }
}

impl std::error::Error for KillTreeError {}

/// `killTreeAndWait`: Stop must wait for taskkill /T to finish, not just for the parent CLI's exit. The caller supplies
/// only a PID from its own live child.
pub async fn kill_tree_and_wait(pid: Option<u32>) -> Result<(), KillTreeError> {
    let Some(pid) = pid else {
        return Err(KillTreeError {
            pid: None,
            report: None,
            message: "Cannot stop a CLI without its process ID".into(),
        });
    };
    stop_tree(pid).await
}

#[cfg(unix)]
async fn stop_tree(pid: u32) -> Result<(), KillTreeError> {
    // macOS can refuse the signal to a group of unreaped processes, so what counts is that the group empties.
    let signalled = kill_group(pid);
    if targets_gone(pid, &[], &mut group_gone).await {
        return Ok(());
    }
    Err(KillTreeError {
        pid: Some(pid),
        report: None,
        message: signalled.err().map_or_else(
            || "Could not stop the CLI process tree. Try Stop again.".into(),
            |error| format!("Could not stop the CLI process tree ({error}). Try Stop again."),
        ),
    })
}

/// The process and every other member of the group it leads have gone.
#[cfg(unix)]
fn group_gone(pid: u32) -> bool {
    process_gone(pid)
        && libc::pid_t::try_from(pid).is_ok_and(|group| {
            // SAFETY: signal 0 only checks that the group has a member.
            let found = unsafe { libc::killpg(group, 0) } == 0;
            !found && io::Error::last_os_error().raw_os_error() == Some(libc::ESRCH)
        })
}

#[cfg(windows)]
async fn stop_tree(pid: u32) -> Result<(), KillTreeError> {
    let mut command = crate::spawn::command(system32("taskkill.exe"));
    command
        .args(["/pid", &pid.to_string(), "/T", "/F"])
        .env_clear()
        .envs(cli_env(&Env::new(), &process_env()))
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let output = tokio::process::Command::from(std::process::Command::from(command))
        .output()
        .await
        .map_err(|error| KillTreeError {
            pid: Some(pid),
            report: None,
            message: error.to_string(),
        })?;
    let report = TaskkillReport::new(
        output.status.code(),
        &String::from_utf8_lossy(&output.stdout),
        &String::from_utf8_lossy(&output.stderr),
    );
    confirm_tree_stopped(pid, std::process::id(), report, process_gone).await
}

/// Accepts a nonzero taskkill exit only with a complete reported tree and proof that every PID in it has gone:
/// sandboxed descendants can refuse taskkill yet disappear when their owner is terminated. `gone(pid)` probes one PID.
pub async fn confirm_tree_stopped(
    root: u32,
    own_pid: u32,
    report: TaskkillReport,
    mut gone: impl FnMut(u32) -> bool,
) -> Result<(), KillTreeError> {
    if report.code == Some(0) {
        return Ok(());
    }
    let targets = if report.code.is_some_and(|code| code > 0)
        && !report.stdout_truncated
        && !report.stderr_truncated
    {
        taskkill_targets(root, own_pid, &report.stdout, &report.stderr)
    } else {
        None
    };
    if let Some(targets) = targets
        && targets_gone(root, &targets, &mut gone).await
    {
        return Ok(());
    }
    let code = report
        .code
        .map_or_else(|| "null".to_string(), |code| code.to_string());
    Err(KillTreeError {
        pid: Some(root),
        report: Some(report),
        message: format!(
            "Could not stop the CLI process tree (taskkill exit {code}). Try Stop again."
        ),
    })
}

static TERMINATED: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"^SUCCESS: The process with PID (\d+) \(child process of PID (\d+)\) has been terminated\.$").unwrap()
});
static REFUSED: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"^ERROR: The process with PID (\d+) \(child process of PID (\d+)\) could not be terminated\.$").unwrap()
});
static REASON: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^Reason: .+$").unwrap());

/// Every PID of a complete reported tree under `root`, which this process owns. Unrecognized or localized output
/// keeps the failure: it cannot prove a complete tree.
fn taskkill_targets(root: u32, own_pid: u32, stdout: &str, stderr: &str) -> Option<Vec<u32>> {
    let lines = |text: &str| -> Vec<String> {
        text.split('\n')
            .map(|line| line.trim().to_string())
            .filter(|line| !line.is_empty())
            .collect()
    };
    let mut parents: Vec<(u32, u32)> = Vec::new();
    let mut add = |captures: Option<regex::Captures>| -> Option<u32> {
        let captures = captures?;
        let number = |index: usize| {
            captures[index]
                .parse::<u64>()
                .ok()
                .filter(|value| (1..=0xffff_ffff).contains(value))
                .map(|value| value as u32)
        };
        let (pid, parent) = (number(1)?, number(2)?);
        if parents.iter().any(|(known, _)| *known == pid) {
            return None;
        }
        parents.push((pid, parent));
        Some(pid)
    };
    let mut root_terminated = false;
    for line in lines(stdout) {
        root_terminated |= add(TERMINATED.captures(&line))? == root;
    }
    let errors = lines(stderr);
    for pair in errors.chunks(2) {
        add(REFUSED.captures(&pair[0]))?;
        if !pair.get(1).is_some_and(|reason| REASON.is_match(reason)) {
            return None;
        }
    }
    let parent_of = |pid: u32| {
        parents
            .iter()
            .find(|(known, _)| *known == pid)
            .map(|(_, parent)| *parent)
    };
    // An absent or failed root alone gives no evidence that taskkill enumerated its descendants.
    if !root_terminated || parent_of(root) != Some(own_pid) || parent_of(own_pid).is_some() {
        return None;
    }
    for (pid, _) in &parents {
        let mut seen = HashSet::new();
        let mut ancestor = *pid;
        while ancestor != root {
            if !seen.insert(ancestor) {
                return None;
            }
            ancestor = parent_of(ancestor)?;
        }
    }
    Some(parents.into_iter().map(|(pid, _)| pid).collect())
}

async fn targets_gone(root: u32, targets: &[u32], gone: &mut impl FnMut(u32) -> bool) -> bool {
    let deadline = tokio::time::Instant::now() + Duration::from_secs(2);
    while !gone(root) {
        if tokio::time::Instant::now() >= deadline {
            return false;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    loop {
        let states: Vec<bool> = targets.iter().map(|pid| gone(*pid)).collect();
        if states.into_iter().all(|state| state) {
            return true;
        }
        if tokio::time::Instant::now() >= deadline {
            return false;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
}

#[cfg(unix)]
pub fn process_gone(pid: u32) -> bool {
    let Ok(pid) = libc::pid_t::try_from(pid) else {
        return true;
    };
    // SAFETY: signal 0 only checks that the process exists.
    unsafe {
        libc::kill(pid, 0) != 0 && io::Error::last_os_error().raw_os_error() == Some(libc::ESRCH)
    }
}

/// `process.kill(pid, 0)` failing with ESRCH: no such process, or it has exited. A process this user may not open
/// counts as still there.
#[cfg(windows)]
pub fn process_gone(pid: u32) -> bool {
    use windows::Win32::Foundation::{CloseHandle, ERROR_INVALID_PARAMETER, STILL_ACTIVE};
    use windows::Win32::System::Threading::{
        GetExitCodeProcess, OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION,
    };
    // SAFETY: the handle is checked and closed; the exit-code pointer outlives the call.
    unsafe {
        match OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) {
            Err(error) => error.code() == ERROR_INVALID_PARAMETER.to_hresult(),
            Ok(handle) => {
                let mut code = 0u32;
                let read = GetExitCodeProcess(handle, &mut code).is_ok();
                let _ = CloseHandle(handle);
                read && code != STILL_ACTIVE.0 as u32
            }
        }
    }
}

/// `openUrl`: opens a sign-in URL in the default browser. No shell: URLs contain `&`, which cmd.exe would split on.
pub fn open_url(url: &str) -> Result<(), String> {
    if !url.starts_with("https://") {
        return Err(format!("Refusing to open a non-https URL: {url}"));
    }
    #[cfg(windows)]
    let (program, args) = (
        system32("rundll32.exe"),
        vec!["url.dll,FileProtocolHandler", url],
    );
    #[cfg(unix)]
    let (program, args) = (PathBuf::from("/usr/bin/open"), vec![url]);
    let _ = crate::spawn::command(program)
        .args(args)
        .env_clear()
        .envs(cli_env(&Env::new(), &process_env()))
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn();
    Ok(())
}

/// `waitForCliExit`: a worker child's retirement proof, else its exit.
pub async fn wait_for_cli_exit(
    exit: &ChildExit,
    retirement: Option<&Retirement>,
) -> Result<(), ProviderError> {
    match retirement {
        Some(proof) => proof
            .clone()
            .await
            .map_err(|_| ProviderError::WorkerTermination),
        None => {
            exit.wait().await;
            Ok(())
        }
    }
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;

    #[test]
    fn the_version_managers_under_the_home_folder_are_searched() {
        let home = tempfile::tempdir().unwrap();
        let home = home.path();
        // v9 sorts after v20 as text; a name that isn't a version (an alias) is left out.
        for version in [
            ".nvm/versions/node/v9.11.2",
            ".nvm/versions/node/v20.1.0",
            ".nvm/versions/node/v18.20.4",
            ".asdf/installs/nodejs/22.3.0",
            ".local/share/mise/installs/node/22.3.0",
            ".local/share/mise/installs/node/latest",
        ] {
            std::fs::create_dir_all(home.join(version)).unwrap();
        }
        let env = Env::from([("HOME".to_owned(), text(home))]);
        let mut expected = vec![];
        expected.extend(
            [
                ".local/bin",
                ".npm-global/bin",
                ".volta/bin",
                ".bun/bin",
                ".opencode/bin",
                "Library/pnpm",
                ".claude/local/node_modules/.bin",
                ".local/share/fnm/aliases/default/bin",
                "Library/Application Support/fnm/aliases/default/bin",
                ".nvm/versions/node/v20.1.0/bin",
                ".nvm/versions/node/v18.20.4/bin",
                ".nvm/versions/node/v9.11.2/bin",
                ".asdf/installs/nodejs/22.3.0/bin",
                ".local/share/mise/installs/node/22.3.0/bin",
            ]
            .map(|folder| home.join(folder)),
        );
        // The fixed folders (Homebrew) come after the user's own, and before the shims.
        expected.push(PathBuf::from("/fixed/bin"));
        expected.extend([".asdf/shims", ".local/share/mise/shims"].map(|folder| home.join(folder)));
        assert_eq!(
            unix_install_dirs(&[PathBuf::from("/fixed/bin")], &env),
            expected
        );
    }

    #[test]
    fn a_reaped_empty_group_is_never_signalled_again() {
        let mut child = crate::spawn::command("/bin/sh")
            .args(["-c", "exit 0"])
            .spawn()
            .unwrap();
        let pid = Some(child.id());
        child.wait().unwrap();
        let exit = ChildExit::new();
        let retired = AtomicBool::new(false);
        assert!(!group_retired(pid, &exit, &retired));
        exit.fire(CliExit::Exited {
            code: Some(0),
            signal: None,
        });
        assert!(group_retired(pid, &exit, &retired));
        // The answer holds once the number is in use again.
        assert!(group_retired(Some(std::process::id()), &exit, &retired));
    }

    #[tokio::test]
    async fn the_pid_only_stop_knows_a_launched_child_has_gone() {
        let command = |script: &str| {
            let mut command = tokio::process::Command::from(std::process::Command::from({
                let mut command = crate::spawn::command("/bin/sh");
                command.args(["-c", script]);
                command
            }));
            command.kill_on_drop(true);
            command
        };
        let done = wrap(command("exit 0").spawn().unwrap());
        let running = wrap(command("sleep 30").spawn().unwrap());
        done.exit.wait().await;
        assert!(!child_running(done.pid.unwrap()));
        assert!(!children().contains_key(&done.pid.unwrap()));
        assert!(child_running(running.pid.unwrap()));
        kill_tree(running.pid);
        running.exit.wait().await;
    }

    #[test]
    fn the_tree_below_a_cli_is_read_from_ps() {
        let table = "  1     0     1\n 50     1    50\n 60    50    50\n 70    60    70\n 80    70    70\n 90     1    90\n";
        assert_eq!(tree_below(50, table), [(60, 50), (70, 70), (80, 70)]);
        assert!(tree_below(90, table).is_empty());
        assert!(tree_below(50, "not a table").is_empty());
    }

    /// #71: Claude Code runs shell commands with `setsid`, so a command it moved to the background has left the CLI's
    /// process group. Stopping the CLI must still end it.
    #[tokio::test]
    async fn a_stop_ends_a_command_that_left_the_cli_group() {
        let script = r#"perl -e 'use POSIX; POSIX::setsid(); $| = 1; print "$$\n"; exec "sleep", "30"' & wait"#;
        let mut command = tokio::process::Command::from(std::process::Command::from({
            let mut command = crate::spawn::command("/bin/sh");
            command.args(["-c", script]).stdout(Stdio::piped());
            command
        }));
        command.kill_on_drop(true);
        let mut cli = wrap(command.spawn().unwrap());
        let mut line = Vec::new();
        let mut byte = [0u8; 1];
        while cli.stdout.read(&mut byte).await.unwrap() == 1 && byte[0] != b'\n' {
            line.push(byte[0]);
        }
        let shell: u32 = String::from_utf8(line).unwrap().trim().parse().unwrap();
        // SAFETY: `getpgid` only reads the process table.
        let shell_group = unsafe { libc::getpgid(shell as libc::pid_t) };
        assert_ne!(
            shell_group as u32,
            cli.pid.unwrap(),
            "the command must have left the group"
        );
        (cli.kill_tree)().await.unwrap();
        let deadline = std::time::Instant::now() + Duration::from_secs(5);
        while !process_gone(shell) {
            assert!(
                std::time::Instant::now() < deadline,
                "the background command survived the stop"
            );
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    }
}
