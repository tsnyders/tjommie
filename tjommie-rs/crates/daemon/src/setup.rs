//! `setup.ts`: each provider account's CLI check, sign-in, sandbox setup and quota reads.

use std::collections::{HashMap, HashSet};
use std::io;
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, LazyLock, Mutex, Weak};
use std::time::Duration;

use protocol::ErrorCode;
use protocol::accounts::{AccountKind, SignInStart};
use protocol::model::{
    CodexSandboxReadiness, CodexSetup, ModelInfo, Provider, ProviderSetup, SetupFields,
};
use regex::Regex;
use rusqlite::Connection;
use serde_json::{Map, Value, json};

use crate::account_pricing::GEMINI_MODELS;
use crate::account_quota::{
    AccountUsageRead, ClaudeUsageOptions, LimitSnapshot, UsageFetch, normalize_codex_usage, now_ms,
    read_claude_account_usage,
};
use crate::accounts_store::{
    StoredAccount, bind_legacy_bots, chosen_account, get_default_account, list_accounts,
    try_provider_name,
};
use crate::cli::{
    BoxFuture, CliCommand, CliExit, CliHost, CliOutput, Env, LaunchOptions, process_env,
};
use crate::ids::{new_id, now_iso};
use crate::providers::codex_rpc::{CodexServer, JsonRpcLines};
use crate::providers::{ApiKey, LimitState, LimitWindow, ProviderError, js};
use crate::server::RpcError;

const SIGN_IN_TIMEOUT: Duration = Duration::from_secs(10 * 60);
pub const SANDBOX_SETUP_TIMEOUT: Duration = Duration::from_secs(15 * 60);
const RUN_TIMEOUT: Duration = Duration::from_secs(20);

/// One provider account as the CLI sees it: its folder is the CLI's config home, so bots never load the person's own
/// CLI setup (hooks, plugins, skills, memories, MCP servers).
#[derive(Debug, Clone, PartialEq)]
pub struct Account {
    pub id: String,
    pub provider: Provider,
    /// A subscription's folder holds its own sign-in; an API key account is given its key at each launch.
    pub kind: AccountKind,
    pub label: String,
    pub folder: String,
}

/// Variables that can point `claude` at a sign-in outside the account folder, or wrap the links it prints.
const SHARED_CLAUDE_ENV: [&str; 4] = [
    "ANTHROPIC_CONFIG_DIR",
    "ANTHROPIC_PROFILE",
    "CLAUDE_SECURESTORAGE_CONFIG_DIR",
    "FORCE_HYPERLINK",
];

/// A subscription's `claude` signs in to, and out of, nothing outside its own folder. Besides its config folder, Claude
/// Code keeps a Console login in an Anthropic profile folder that every config folder shares, and signing in or out
/// revokes it, so that folder is moved inside the account's too.
fn keep_to_own_folder(env: &mut Env, folder: &str) {
    env.retain(|key, _| {
        !SHARED_CLAUDE_ENV
            .iter()
            .any(|name| key.eq_ignore_ascii_case(name))
    });
    // The folder as the CLI sees it: inside a worker, its own copy.
    let config = env.get("CLAUDE_CONFIG_DIR").map_or(folder, String::as_str);
    let profile = Path::new(config)
        .join("anthropic-profile")
        .to_string_lossy()
        .into_owned();
    env.insert("ANTHROPIC_CONFIG_DIR".into(), profile);
}

fn limit_state(used: f64) -> LimitState {
    if used >= 100.0 {
        LimitState::Reached
    } else if used >= 90.0 {
        LimitState::Near
    } else {
        LimitState::Ok
    }
}

/// A present value: neither missing nor `null` (JavaScript's `!= null`).
fn present<'a>(map: &'a Map<String, Value>, key: &str) -> Option<&'a Value> {
    map.get(key).filter(|value| !value.is_null())
}

/// Codex's `account/rateLimits/read` as limit snapshots. A malformed or incomplete read is `None`: it must never clear
/// a known exhausted window.
pub fn parse_codex_account_limits(value: &Value) -> Option<Vec<LimitSnapshot>> {
    let value = value.as_object()?;
    let entries: Vec<(Option<&String>, &Value)> = match present(value, "rateLimitsByLimitId") {
        Some(multi) => multi
            .as_object()?
            .iter()
            .map(|(key, bucket)| (Some(key), bucket))
            .collect(),
        None => vec![(None, value.get("rateLimits").unwrap_or(&Value::Null))],
    };
    if entries.is_empty() || entries.len() > 32 {
        return None;
    }
    let mut snapshots = Vec::new();
    for (key, bucket) in entries {
        let bucket = bucket.as_object()?;
        let named = present(bucket, "limitId");
        let limit_id = match key {
            Some(key) => key.as_str(),
            None => named.map_or(Some("codex"), Value::as_str)?,
        };
        if limit_id.trim().is_empty()
            || js::utf16_len(limit_id) > 100
            || key.is_some_and(|key| named.is_some_and(|named| named.as_str() != Some(key)))
        {
            return None;
        }
        let mut windows = Vec::new();
        for window_key in ["primary", "secondary"] {
            let Some(window) = present(bucket, window_key) else {
                continue;
            };
            let window = window.as_object()?;
            let used = window
                .get("usedPercent")
                .and_then(Value::as_f64)
                .filter(|used| (0.0..=100.0).contains(used))?;
            let duration = match present(window, "windowDurationMins") {
                None => None,
                Some(duration) => Some(
                    duration
                        .as_f64()
                        .filter(|minutes| minutes.is_finite() && *minutes > 0.0)?,
                ),
            };
            let resets_at = match present(window, "resetsAt") {
                None => None,
                Some(reset) => Some(js::iso_from_millis(reset.as_f64()? * 1000.0)?),
            };
            windows.push(LimitWindow {
                window_key: window_key.into(),
                duration_minutes: duration,
                used_percent: Some(used),
                resets_at,
                state: limit_state(used),
            });
        }
        if let Some(reached) = present(bucket, "rateLimitReachedType") {
            if reached.as_str()?.trim().is_empty() {
                return None;
            }
            if !windows
                .iter()
                .any(|window| window.state == LimitState::Reached)
            {
                windows.push(LimitWindow {
                    window_key: "provider".into(),
                    duration_minutes: None,
                    used_percent: None,
                    resets_at: None,
                    state: LimitState::Reached,
                });
            }
        }
        if windows.is_empty() {
            return None;
        }
        snapshots.push(LimitSnapshot {
            limit_id: limit_id.to_string(),
            windows,
        });
    }
    Some(snapshots)
}

static VERSION: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\d+\.\d+\.\d+").unwrap());

pub fn parse_version(text: &str) -> Option<String> {
    VERSION
        .find(text)
        .map(|version| version.as_str().to_string())
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct ClaudeStatus {
    pub signed_in: bool,
    pub account: Option<String>,
    pub plan: Option<String>,
}

fn try_parse_claude_status(text: &str) -> Option<ClaudeStatus> {
    let status: Value = serde_json::from_str(text).ok()?;
    let status = status.as_object()?;
    let logged_in = status.get("loggedIn")?.as_bool()?;
    let method = status
        .get("authMethod")
        .map_or_else(|| "undefined".to_string(), js::string);
    Some(ClaudeStatus {
        signed_in: logged_in
            && !["api_key", "api_key_helper", "third_party"].contains(&method.as_str()),
        account: status
            .get("email")
            .and_then(Value::as_str)
            .map(str::to_string),
        plan: status
            .get("subscriptionType")
            .and_then(Value::as_str)
            .map(str::to_string),
    })
}

/// `claude auth status --json`. Anything else is signed out.
pub fn parse_claude_status(text: &str) -> ClaudeStatus {
    try_parse_claude_status(text).unwrap_or_default()
}

pub(crate) fn provider_title(provider: Provider) -> &'static str {
    match provider {
        Provider::Claude => "Claude Code",
        Provider::Codex => "Codex",
        Provider::Opencode => "OpenCode",
        Provider::Antigravity => "Antigravity",
        Provider::Openrouter => "OpenRouter",
        Provider::Unknown => "Unknown provider",
    }
}

/// What a provider answers while its sessions (WP1) or its setup, sign-in, accounts and models (WP2) aren't built.
pub(crate) fn not_ready_text(provider: Provider) -> String {
    format!("{} is not ready yet.", provider_title(provider))
}

fn not_ready(provider: Provider) -> RpcError {
    RpcError::new(ErrorCode::Unavailable, not_ready_text(provider))
}

fn setup_of(
    provider: Provider,
    fields: SetupFields,
    sandbox: CodexSandboxReadiness,
) -> ProviderSetup {
    match provider {
        Provider::Claude => ProviderSetup::Claude(fields),
        Provider::Codex => ProviderSetup::Codex(CodexSetup {
            setup: fields,
            sandbox,
        }),
        Provider::Opencode => ProviderSetup::Opencode(fields),
        Provider::Antigravity => ProviderSetup::Antigravity(fields),
        Provider::Openrouter => ProviderSetup::Openrouter(fields),
        Provider::Unknown => ProviderSetup::Unknown,
    }
}

/// The providers added with one adapter (`providers/acp.rs`). None has an account until the owner adds one.
pub const NEW_PROVIDERS: [Provider; 3] = [
    Provider::Opencode,
    Provider::Antigravity,
    Provider::Openrouter,
];

const SIGN_IN_NOT_CHECKED: &str =
    "Sign-in not checked. If you are already signed in, choose Check again.";

/// A model list larger than this is not a model list.
const MODELS_OUTPUT_LIMIT: usize = 256 * 1024;

pub(crate) fn sign_in_instruction(provider: Provider) -> String {
    let command = match provider {
        Provider::Antigravity => "agy login",
        _ => "opencode auth login",
    };
    format!("Open a terminal, run `{command}`, then choose Check again.")
}

fn sign_out_instruction(provider: Provider) -> String {
    let command = match provider {
        Provider::Antigravity => "agy logout",
        _ => "opencode auth logout",
    };
    format!(
        "Sign out in {} itself: open a terminal and run `{command}`.",
        provider_title(provider)
    )
}

/// Whether the program says someone is signed in; `None` when its answer says neither.
fn own_sign_in(provider: Provider, output: &CliOutput) -> Option<bool> {
    if provider == Provider::Antigravity {
        let text = format!("{}{}", output.stdout, output.stderr);
        if text.contains("Please sign in") {
            return Some(false);
        }
        return (output.code == Some(0) && !antigravity_models(&output.stdout).is_empty())
            .then_some(true);
    }
    if output.code != Some(0) {
        return None;
    }
    let listed: Value = serde_json::from_str(&output.stdout).ok()?;
    listed.as_array().map(|entries| !entries.is_empty())
}

/// The environment variable `providers/acp.rs` hands this key to the program in.
fn key_variable(provider: Provider, key: &str) -> &'static str {
    match provider {
        Provider::Openrouter => "OPENROUTER_API_KEY",
        Provider::Antigravity => "GEMINI_API_KEY",
        _ if key.starts_with("sk-ant-") => "ANTHROPIC_API_KEY",
        _ => "OPENCODE_API_KEY",
    }
}

/// `opencode models`: one `service/model` per line, kept to the services the account may use.
fn opencode_models(stdout: &str, provider: Provider, key: Option<&str>) -> Vec<ModelInfo> {
    let services: &[&str] = match (provider, key) {
        (Provider::Openrouter, _) => &["openrouter"],
        (_, Some(key)) if key.starts_with("sk-ant-") => &["anthropic"],
        (_, Some(_)) => &["opencode", "opencode-go"],
        (_, None) => &[],
    };
    stdout
        .lines()
        .map(str::trim)
        .filter(|line| !line.contains(char::is_whitespace))
        .filter(|line| {
            line.split_once('/')
                .is_some_and(|(service, _)| services.is_empty() || services.contains(&service))
        })
        .map(|line| ModelInfo {
            id: line.to_string(),
            label: line.to_string(),
            is_default: false,
        })
        .collect()
}

/// `agy models`: `id<TAB>Label (Level)` lines. The ACP session takes the model and its thought level apart, so the
/// levels of one model are one entry.
fn antigravity_models(stdout: &str) -> Vec<ModelInfo> {
    let mut models: Vec<ModelInfo> = Vec::new();
    for line in stdout.lines() {
        let Some((id, label)) = line.trim().split_once('\t') else {
            continue;
        };
        let (id, label) = match ["-low", "-medium", "-high", "-xhigh"]
            .iter()
            .find_map(|level| id.strip_suffix(level))
        {
            Some(base) => (
                base,
                label.rsplit_once(" (").map_or(label, |(name, _)| name),
            ),
            None => (id, label),
        };
        if !models.iter().any(|model| model.id == id) {
            models.push(ModelInfo {
                id: id.to_string(),
                label: label.to_string(),
                is_default: models.is_empty(),
            });
        }
    }
    models
}

fn not_installed(provider: Provider) -> ProviderSetup {
    let error = format!("{} is not installed", provider_title(provider));
    let fields = SetupFields {
        installed: false,
        version: None,
        signed_in: false,
        account: None,
        plan: None,
        error: Some(error),
    };
    setup_of(provider, fields, CodexSandboxReadiness::Unavailable)
}

/// What a check that could not run at all leaves (`#check`'s catch in `account-runtime.ts:90-92`): the provider's CLI
/// lookup says whether it is installed, and nothing else is known.
pub(crate) fn could_not_check(provider: Provider, installed: bool) -> ProviderSetup {
    let fields = SetupFields {
        installed,
        version: None,
        signed_in: false,
        account: None,
        plan: None,
        error: Some("This account could not be checked. Try again in Accounts.".into()),
    };
    setup_of(provider, fields, CodexSandboxReadiness::Unavailable)
}

fn failed_check(provider: Provider, version: Option<String>, error: &str) -> ProviderSetup {
    let fields = SetupFields {
        installed: true,
        version,
        signed_in: false,
        account: None,
        plan: None,
        error: Some(error.into()),
    };
    setup_of(provider, fields, CodexSandboxReadiness::Unavailable)
}

fn bad_state(message: &str) -> RpcError {
    RpcError::new(ErrorCode::BadState, message)
}

fn internal(error: impl std::fmt::Display) -> RpcError {
    RpcError::new(ErrorCode::Internal, error.to_string())
}

fn rpc_error(error: ProviderError) -> RpcError {
    internal(error)
}

/// `Read(//c/...)`: Claude matches absolute Windows paths as POSIX drive paths, prefixed with `//`.
fn claude_read_rules(data_root: &Path) -> Vec<String> {
    let resolved = crate::win::cred::resolve(data_root)
        .unwrap_or_else(|_| data_root.to_string_lossy().into_owned())
        .replace('\\', "/");
    let root = match resolved.split_once(':') {
        Some((drive, rest))
            if drive.len() == 1 && drive.chars().all(|c| c.is_ascii_alphabetic()) =>
        {
            format!("/{}{rest}", drive.to_lowercase())
        }
        _ => resolved,
    };
    vec![
        format!("Read(/{root}/accounts/**)"),
        format!("Read(/{root}/daemon-token)"),
        format!("Read(/{root}/data/**)"),
    ]
}

static MANAGED_RULE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"^Read\((//.+)/(?:accounts/\*\*|daemon-token|data/\*\*|tjommie\.db\*)\)$").unwrap()
});
static GLOB: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"[*?\[\]{}]").unwrap());
static DRIVE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^/([a-z])(/|$)").unwrap());

/// Tjommie's managed read rules for data roots that no longer exist. Partial groups, globs, live roots and roots in an
/// uncertain state (access denied) are kept.
fn stale_claude_read_rules(existing: &[String]) -> HashSet<String> {
    let rules: HashSet<&str> = existing.iter().map(String::as_str).collect();
    let (mut checked, mut stale) = (HashSet::new(), HashSet::new());
    for rule in existing {
        let Some(root) = MANAGED_RULE
            .captures(rule)
            .map(|captures| captures[1].to_string())
        else {
            continue;
        };
        if GLOB.is_match(&root) || !checked.insert(root.clone()) {
            continue;
        }
        let folder = DRIVE.replace(&root[1..], "$1:$2").into_owned();
        if !Path::new(&folder).is_absolute() {
            continue;
        }
        let managed = claude_read_rules(Path::new(&folder));
        // Tjommie always writes this exact group together.
        let legacy_db_rule = format!("Read({root}/tjommie.db*)");
        if !managed.contains(rule) && *rule != legacy_db_rule {
            continue;
        }
        if !managed.iter().all(|entry| rules.contains(entry.as_str()))
            && !(*rule == legacy_db_rule && rules.contains(legacy_db_rule.as_str()))
        {
            continue;
        }
        if let Err(error) = std::fs::symlink_metadata(&folder)
            && error.kind() == io::ErrorKind::NotFound
        {
            stale.extend(managed);
            if rules.contains(legacy_db_rule.as_str()) {
                stale.insert(legacy_db_rule);
            }
        }
    }
    stale
}

/// A settings object and its deny rules.
type ClaudeSettings = (Map<String, Value>, Vec<String>);

/// The settings, or `None` (logged) when the file isn't the shape Tjommie can merge into. Filesystem errors are
/// errors.
fn read_claude_settings(file: &Path) -> io::Result<Option<ClaudeSettings>> {
    let contents = if file.exists() {
        std::fs::read_to_string(file)?
    } else {
        "{}".to_string()
    };
    let parsed = (|| {
        let Ok(Value::Object(settings)) = serde_json::from_str::<Value>(&contents) else {
            return None;
        };
        let permissions = match settings.get("permissions") {
            None => Map::new(),
            Some(Value::Object(permissions)) => permissions.clone(),
            Some(_) => return None,
        };
        let deny = match permissions.get("deny") {
            None => vec![],
            Some(Value::Array(rules)) => rules
                .iter()
                .map(|rule| rule.as_str().map(str::to_string))
                .collect::<Option<Vec<_>>>()?,
            Some(_) => return None,
        };
        Some((settings, deny))
    })();
    if parsed.is_none() {
        // No parser error: it can contain values from the settings file.
        eprintln!(
            "Could not read Claude's settings. The existing file was left unchanged. {}",
            file.display()
        );
    }
    Ok(parsed)
}

fn harden_claude_settings(folder: &Path, data_root: &Path) -> io::Result<()> {
    let file = folder.join("settings.json");
    let Some((mut settings, existing)) = read_claude_settings(&file)? else {
        return Ok(());
    };
    let stale = stale_claude_read_rules(&existing);
    let mut seen = HashSet::new();
    let deny: Vec<String> = existing
        .iter()
        .filter(|rule| !stale.contains(*rule))
        .cloned()
        .chain([
            "Edit(**/.claude/**)".to_string(),
            "Write(**/.claude/**)".to_string(),
        ])
        .chain(claude_read_rules(data_root))
        .filter(|rule| seen.insert(rule.clone()))
        .collect();
    if deny == existing {
        return Ok(());
    }
    let mut permissions = settings
        .get("permissions")
        .and_then(Value::as_object)
        .cloned()
        .unwrap_or_default();
    permissions.insert("deny".into(), json!(deny));
    settings.insert("permissions".into(), Value::Object(permissions));
    std::fs::write(&file, format!("{}\n", js::pretty(&Value::Object(settings))))
}

/// The owner's callback for a finished sign-in: `(ok, attempt)`.
pub type OnDone = Arc<dyn Fn(bool, String) + Send + Sync>;
type Cancel = Arc<dyn Fn() -> BoxFuture<'static, Result<(), RpcError>> + Send + Sync>;

/// One provider sign-in. Tjommie never sees a password or token; each CLI stores its login in the account folder.
struct Attempt {
    id: String,
    provider: Provider,
    folder: String,
    /// `None` while starting; then Claude's `Some(None)` or Codex's `Some(Some(url))`.
    url: Mutex<Option<Option<String>>>,
    finished: AtomicBool,
    cleanup: Mutex<Option<Box<dyn FnOnce() + Send>>>,
    cancel: Mutex<Option<Cancel>>,
    on_done: OnDone,
    registry: Weak<Inner>,
}

impl Attempt {
    fn finished(&self) -> bool {
        self.finished.load(Ordering::SeqCst)
    }

    fn finish(self: &Arc<Self>, ok: bool) {
        if self.finished.swap(true, Ordering::SeqCst) {
            return;
        }
        if let Some(cleanup) = self.cleanup.lock().expect("cleanup lock").take() {
            cleanup();
        }
        if let Some(inner) = self.registry.upgrade() {
            let mut sign_ins = inner.sign_ins.lock().expect("sign-ins lock");
            if sign_ins
                .get(&self.folder)
                .is_some_and(|running| Arc::ptr_eq(running, self))
            {
                sign_ins.remove(&self.folder);
            }
        }
        (self.on_done)(ok, self.id.clone());
    }
}

struct Inner {
    cli: Arc<dyn CliHost>,
    fetch: Arc<dyn UsageFetch>,
    sign_ins: Mutex<HashMap<String, Arc<Attempt>>>,
    sandbox_setups: Mutex<HashSet<String>>,
}

/// Provider setup over a CLI host. Cloning shares its sign-in and sandbox-setup state.
#[derive(Clone)]
pub struct Setup(Arc<Inner>);

impl Setup {
    pub fn new(cli: Arc<dyn CliHost>, fetch: Arc<dyn UsageFetch>) -> Self {
        Setup(Arc::new(Inner {
            cli,
            fetch,
            sign_ins: Mutex::default(),
            sandbox_setups: Mutex::default(),
        }))
    }

    pub fn cli(&self) -> &Arc<dyn CliHost> {
        &self.0.cli
    }

    fn mapped(&self, account: &Account) -> Account {
        Account {
            folder: self.0.cli.provider_account_folder(&account.folder),
            ..account.clone()
        }
    }

    /// One Tjommie-owned account per provider, created once with its own folder, then each account folder prepared
    /// and legacy bots pinned.
    pub fn ensure_accounts(
        &self,
        db: &Connection,
        accounts_dir: &Path,
        data_root: &Path,
    ) -> Result<Vec<Account>, RpcError> {
        for provider in [Provider::Claude, Provider::Codex] {
            if list_accounts(db, true)?
                .iter()
                .any(|entry| entry.provider == provider)
            {
                continue;
            }
            let name = try_provider_name(provider)?;
            let id = format!("{name}-main");
            let folder = accounts_dir.join(&id);
            std::fs::create_dir_all(&folder)?;
            db.execute(
                "INSERT OR IGNORE INTO accounts (id, provider, label, kind, folder, created_at) VALUES (?1, ?2, ?3, 'subscription', ?4, ?5)",
                rusqlite::params![
                    id,
                    name,
                    match provider {
                        Provider::Claude => "Claude",
                        Provider::Codex => "Codex",
                        Provider::Opencode => "OpenCode",
                        Provider::Antigravity => "Antigravity",
                        Provider::Openrouter => "OpenRouter",
                        Provider::Unknown => return Err(RpcError::new(ErrorCode::BadParams, crate::bots::UNKNOWN_PROVIDER_ERROR)),
                    },
                    folder.to_string_lossy(),
                    now_iso()
                ],
            )?;
        }
        for account in list_accounts(db, false)? {
            if account.provider == Provider::Unknown {
                continue;
            }
            let account = Account {
                id: account.id,
                provider: account.provider,
                kind: account.kind,
                label: account.label,
                folder: account.folder,
            };
            self.prepare_account_folder(&account, data_root)?;
        }
        for provider in [Provider::Claude, Provider::Codex] {
            let accounts: Vec<_> = list_accounts(db, false)?
                .into_iter()
                .filter(|account| account.provider == provider)
                .collect();
            if !accounts.is_empty() && !accounts.iter().any(|account| account.is_default) {
                db.execute(
                    "UPDATE accounts SET is_default = 1 WHERE id = ?1",
                    [get_default_account(db, provider)?.id],
                )?;
            }
        }
        bind_legacy_bots(db)?;
        let accounts = list_accounts(db, false)?;
        Ok(accounts
            .into_iter()
            .map(|account| Account {
                id: account.id,
                provider: account.provider,
                kind: account.kind,
                label: account.label,
                folder: account.folder,
            })
            .collect())
    }

    pub fn prepare_account_folder(&self, account: &Account, data_root: &Path) -> io::Result<()> {
        if account.provider == Provider::Unknown {
            return Ok(());
        }
        let account = self.mapped(account);
        let folder = Path::new(&account.folder);
        std::fs::create_dir_all(folder)?;
        if std::fs::symlink_metadata(folder)?.file_type().is_symlink() {
            return Err(io::Error::other("The account folder must not be a link."));
        }
        if account.provider == Provider::Claude {
            crate::providers::claude_files::sweep_claude_session_files(folder);
            harden_claude_settings(folder, data_root)?;
        }
        Ok(())
    }

    pub fn account_for(&self, db: &Connection, provider: Provider) -> Result<Account, RpcError> {
        Ok(self.program_account(get_default_account(db, provider)?))
    }

    fn program_account(&self, account: StoredAccount) -> Account {
        self.mapped(&Account {
            id: account.id,
            provider: account.provider,
            kind: account.kind,
            label: account.label,
            folder: account.folder,
        })
    }

    /// `accountEnv`: the account folder as the CLI's config home, over a scrubbed environment. Every `claude` launch
    /// for an account gets its environment here, and a subscription's keeps to the account's own folder.
    pub fn account_env(&self, account: &Account) -> Env {
        self.account_env_from(account, &process_env())
    }

    pub fn account_env_from(&self, account: &Account, base: &Env) -> Env {
        let key = match account.provider {
            Provider::Claude => "CLAUDE_CONFIG_DIR",
            Provider::Codex => "CODEX_HOME",
            // OpenCode prefers a sign-in it saved itself over the key it is given, which would charge the wrong
            // account, and copies its old sign-in file into any new database. So a key gets its own data folder.
            Provider::Opencode | Provider::Openrouter if account.kind == AccountKind::ApiKey => {
                const DATA: &str = "XDG_DATA_HOME";
                let mut env = self.0.cli.cli_env_from(&Env::new(), base);
                // Windows ignores the case of a name.
                env.retain(|name, _| !name.eq_ignore_ascii_case(DATA));
                let folder = self.0.cli.provider_account_folder(&account.folder);
                env.insert(DATA.into(), folder);
                return env;
            }
            // No config home of ours: an own sign-in is the program's, and a key travels in the environment.
            Provider::Opencode | Provider::Antigravity | Provider::Openrouter => {
                return self.0.cli.cli_env_from(&Env::new(), base);
            }
            Provider::Unknown => return Env::new(),
        };
        let mut env = self.0.cli.cli_env_from(
            &Env::from([(key.to_string(), account.folder.clone())]),
            base,
        );
        if account.provider == Provider::Claude && account.kind == AccountKind::Subscription {
            keep_to_own_folder(&mut env, &account.folder);
        }
        env
    }

    /// `checkSetup`: Claude's and Codex's default accounts, and a newer provider's once it has an account. TypeScript's version rejects when a check ends in a worker
    /// termination; here the account runtime's outcome stands in, "could not be checked".
    pub fn check_setup(&self, db: &Connection) -> BoxFuture<'static, Vec<ProviderSetup>> {
        let added = NEW_PROVIDERS
            .into_iter()
            .filter(|provider| get_default_account(db, *provider).is_ok());
        let accounts: Vec<_> = [Provider::Claude, Provider::Codex]
            .into_iter()
            .chain(added)
            .map(|provider| (provider, self.account_for(db, provider)))
            .collect();
        let setup = self.clone();
        Box::pin(async move {
            let mut setups = Vec::new();
            for (provider, account) in accounts {
                setups.push(match account {
                    Ok(account) => match setup.check_account_setup(&account).await {
                        Ok(checked) => checked,
                        Err(_) => {
                            could_not_check(provider, setup.0.cli.find_cli(provider).is_some())
                        }
                    },
                    Err(_) => failed_check(provider, None, "Add an account in Accounts."),
                });
            }
            setups
        })
    }

    /// `checkAccountSetup`. The only error is a command that ended in a worker termination (or could not be stopped):
    /// `runCli` rejects for nothing else, so a command that merely failed is a failed check, not an error. The account
    /// runtime reports the error as "could not be checked".
    pub async fn check_account_setup(
        &self,
        account: &Account,
    ) -> Result<ProviderSetup, ProviderError> {
        match account.provider {
            Provider::Claude => self.claude_setup(account).await,
            Provider::Codex => self.codex_setup(account).await,
            Provider::Opencode | Provider::Antigravity | Provider::Openrouter => {
                self.acp_setup(account).await
            }
            Provider::Unknown => Ok(ProviderSetup::Unknown),
        }
    }

    /// OpenCode, Antigravity and OpenRouter. An own sign-in is asked of the program; what it prints is only counted,
    /// never kept. For a key account the runtime decides `signed_in` from the stored key.
    async fn acp_setup(&self, account: &Account) -> Result<ProviderSetup, ProviderError> {
        let provider = account.provider;
        let Some(cmd) = self.0.cli.find_cli(provider) else {
            return Ok(not_installed(provider));
        };
        let env = self.account_env(account);
        let version = self
            .0
            .cli
            .run_cli(&cmd, &["--version".to_string()], &env, RUN_TIMEOUT)
            .await?;
        if version.code != Some(0) {
            let error = format!("{} version check failed", provider_title(provider));
            return Ok(failed_check(provider, None, &error));
        }
        let mut fields = SetupFields {
            installed: true,
            version: parse_version(&version.stdout),
            signed_in: false,
            account: None,
            plan: None,
            error: None,
        };
        if account.kind == AccountKind::Subscription {
            let args: &[&str] = match provider {
                Provider::Antigravity => &["models"],
                _ => &["auth", "list", "--format", "json", "--standalone"],
            };
            let args: Vec<String> = args.iter().map(ToString::to_string).collect();
            let output = self.0.cli.run_cli(&cmd, &args, &env, RUN_TIMEOUT).await?;
            match own_sign_in(provider, &output) {
                Some(true) => fields.signed_in = true,
                Some(false) => {
                    fields.error =
                        Some(format!("Not signed in. {}", sign_in_instruction(provider)));
                }
                // Not known: agents may try, and the note says why.
                None => {
                    fields.signed_in = true;
                    fields.error = Some(SIGN_IN_NOT_CHECKED.into());
                }
            }
        }
        Ok(setup_of(
            provider,
            fields,
            CodexSandboxReadiness::Unavailable,
        ))
    }

    async fn claude_setup(&self, account: &Account) -> Result<ProviderSetup, ProviderError> {
        let account = self.mapped(account);
        let Some(cmd) = self.0.cli.find_cli(Provider::Claude) else {
            return Ok(not_installed(Provider::Claude));
        };
        let env = self.account_env(&account);
        let (version_args, status_args) = (
            ["--version".to_string()],
            ["auth".to_string(), "status".into()],
        );
        let (version, status) = tokio::join!(
            self.0.cli.run_cli(&cmd, &version_args, &env, RUN_TIMEOUT),
            self.0.cli.run_cli(&cmd, &status_args, &env, RUN_TIMEOUT)
        );
        // `Promise.all`: either command ending in a worker termination leaves the check.
        let (version, status) = (version?, status?);
        if version.code != Some(0) {
            return Ok(failed_check(
                Provider::Claude,
                None,
                "Claude Code version check failed",
            ));
        }
        let version = parse_version(&version.stdout);
        let status = Some(status)
            .filter(|status| status.code.is_some())
            .and_then(|status| try_parse_claude_status(&status.stdout));
        let Some(status) = status else {
            return Ok(failed_check(
                Provider::Claude,
                version,
                "Claude sign-in check failed",
            ));
        };
        let fields = SetupFields {
            installed: true,
            version,
            signed_in: status.signed_in,
            account: status.account,
            plan: status.plan,
            error: None,
        };
        Ok(ProviderSetup::Claude(fields))
    }

    async fn codex_setup(&self, account: &Account) -> Result<ProviderSetup, ProviderError> {
        let account = self.mapped(account);
        let Some(cmd) = self.0.cli.find_cli(Provider::Codex) else {
            return Ok(not_installed(Provider::Codex));
        };
        let env = self.account_env(&account);
        let version = self
            .0
            .cli
            .run_cli(&cmd, &["--version".to_string()], &env, RUN_TIMEOUT)
            .await?;
        if version.code != Some(0) {
            return Ok(failed_check(
                Provider::Codex,
                None,
                "Codex version check failed",
            ));
        }
        let version = parse_version(&version.stdout);
        let checked = async {
            let server = self
                .0
                .cli
                .start_codex_server(&cmd, &env, &account.folder, false)
                .await?;
            let read = server.rpc.request("account/read", json!({})).await;
            let sandbox = match &read {
                Ok(_) => codex_sandbox_status(&server.rpc, &account.folder).await,
                Err(_) => CodexSandboxReadiness::Unavailable,
            };
            close_server(&server).await;
            Ok::<_, ProviderError>((read?, sandbox))
        };
        Ok(match checked.await {
            // TypeScript reads `account.type`, so a read without `account` throws into the failed check.
            Ok((read, sandbox)) if read.get("account").is_some() => {
                let signed_in = read.get("account").filter(|account| account.is_object());
                let fields = SetupFields {
                    installed: true,
                    version,
                    signed_in: signed_in.is_some_and(|account| {
                        account.get("type").and_then(Value::as_str) != Some("apiKey")
                    }),
                    account: signed_in
                        .and_then(|account| account.get("email"))
                        .and_then(Value::as_str)
                        .map(str::to_string),
                    plan: signed_in
                        .and_then(|account| account.get("planType"))
                        .and_then(Value::as_str)
                        .map(str::to_string),
                    error: None,
                };
                ProviderSetup::Codex(CodexSetup {
                    setup: fields,
                    sandbox,
                })
            }
            _ => failed_check(Provider::Codex, version, "Codex account check failed."),
        })
    }

    /// ChatGPT subscription metadata only: never creates a thread or starts a model turn.
    async fn read_codex_account_limits(&self, account: &Account) -> Option<Value> {
        let account = self.mapped(account);
        if account.provider != Provider::Codex {
            return None;
        }
        let cmd = self.0.cli.find_cli(Provider::Codex)?;
        let server = self
            .0
            .cli
            .start_codex_server(&cmd, &self.account_env(&account), &account.folder, false)
            .await
            .ok()?;
        let read = server
            .rpc
            .request_with_timeout(
                "account/rateLimits/read",
                json!({}),
                Duration::from_secs(15),
            )
            .await;
        (server.close)();
        let closed = tokio::time::timeout(
            Duration::from_secs(5),
            crate::cli::wait_for_cli_exit(&server.exit, server.retirement.as_ref()),
        )
        .await;
        if !matches!(closed, Ok(Ok(()))) {
            return None; // The account check process did not close.
        }
        read.ok()
    }

    pub async fn check_account_limits(&self, account: &Account) -> Option<Vec<LimitSnapshot>> {
        parse_codex_account_limits(&self.read_codex_account_limits(account).await?)
    }

    pub async fn check_account_usage(
        &self,
        account: &Account,
        accounts_root: &Path,
    ) -> AccountUsageRead {
        let account = self.mapped(account);
        let root = self
            .0
            .cli
            .worker_accounts_root()
            .unwrap_or_else(|| accounts_root.to_path_buf());
        match account.provider {
            Provider::Claude => {
                let options = ClaudeUsageOptions {
                    accounts_root: root,
                    fetch: self.0.fetch.as_ref(),
                    now: &now_ms,
                };
                read_claude_account_usage(&account, &options).await
            }
            Provider::Codex => {
                let value = self
                    .read_codex_account_limits(&account)
                    .await
                    .unwrap_or(Value::Null);
                normalize_codex_usage(&value, parse_codex_account_limits(&value).as_deref())
            }
            // These report no usage windows.
            Provider::Opencode
            | Provider::Antigravity
            | Provider::Openrouter
            | Provider::Unknown => AccountUsageRead::Unavailable { error: None },
        }
    }

    pub fn prepare_codex_sandbox(
        &self,
        db: &Connection,
        timeout: Duration,
    ) -> BoxFuture<'static, Result<(), RpcError>> {
        let account = self.account_for(db, Provider::Codex);
        let setup = self.clone();
        Box::pin(async move {
            setup
                .prepare_account_codex_sandbox(&account?, timeout)
                .await
        })
    }

    /// An explicit user action. A failed or declined setup is never retried automatically.
    pub async fn prepare_account_codex_sandbox(
        &self,
        account: &Account,
        timeout: Duration,
    ) -> Result<(), RpcError> {
        let account = self.mapped(account);
        if account.provider != Provider::Codex {
            return Err(RpcError::new(
                ErrorCode::BadParams,
                "Choose a Codex account.",
            ));
        }
        if !self
            .0
            .sandbox_setups
            .lock()
            .expect("sandbox lock")
            .insert(account.folder.clone())
        {
            return Err(RpcError::new(
                ErrorCode::Busy,
                "Codex's sandbox setup is already running.",
            ));
        }
        let result = async {
            let cmd =
                self.0.cli.find_cli(Provider::Codex).ok_or_else(|| {
                    RpcError::new(ErrorCode::NotInstalled, "Codex is not installed")
                })?;
            let cwd = tempfile::Builder::new()
                .prefix("tjommie-codex-setup-")
                .tempdir()?;
            let cwd_text = cwd.path().to_string_lossy().into_owned();
            let env = self.account_env(&account);
            let server = self
                .0
                .cli
                .start_codex_server(&cmd, &env, &cwd_text, false)
                .await
                .map_err(rpc_error)?;
            let outcome = run_sandbox_setup(&server.rpc, &cwd_text, timeout).await;
            close_server(&server).await;
            outcome?;
            let fresh = self
                .0
                .cli
                .start_codex_server(&cmd, &env, &cwd_text, false)
                .await
                .map_err(rpc_error)?;
            let readiness = codex_sandbox_status(&fresh.rpc, &cwd_text).await;
            close_server(&fresh).await;
            if readiness != CodexSandboxReadiness::Ready {
                return Err(bad_state("Codex's sandbox is still not ready after setup."));
            }
            Ok(())
        }
        .await;
        self.0
            .sandbox_setups
            .lock()
            .expect("sandbox lock")
            .remove(&account.folder);
        result
    }

    /// Explicit owner removal only. The provider removes its own authentication using the selected account home;
    /// Tjommie never reads or copies a credential file.
    pub async fn logout_account(&self, account: &Account) -> Result<(), RpcError> {
        let args: Vec<String> = match account.provider {
            Provider::Claude => vec!["auth".into(), "logout".into()],
            Provider::Codex => vec!["logout".into()],
            Provider::Opencode | Provider::Antigravity | Provider::Openrouter => {
                return Err(bad_state(&sign_out_instruction(account.provider)));
            }
            Provider::Unknown => {
                return Err(RpcError::new(
                    ErrorCode::BadParams,
                    crate::bots::UNKNOWN_PROVIDER_ERROR,
                ));
            }
        };
        let account = self.mapped(account);
        let cmd = self.0.cli.find_cli(account.provider).ok_or_else(|| {
            RpcError::new(
                ErrorCode::NotInstalled,
                "Install this account's provider before removing its local sign-in.",
            )
        })?;
        match self
            .0
            .cli
            .run_cli(&cmd, &args, &self.account_env(&account), RUN_TIMEOUT)
            .await
        {
            Ok(output) if output.code == Some(0) => Ok(()),
            _ => Err(bad_state(
                "This account could not sign out. It has been kept so you can retry removal.",
            )),
        }
    }

    pub fn sign_in(
        &self,
        db: &Connection,
        provider: Provider,
        on_done: OnDone,
    ) -> BoxFuture<'static, Result<SignInStart, RpcError>> {
        let account = self.account_for(db, provider);
        let setup = self.clone();
        Box::pin(async move { setup.sign_in_account(&account?, on_done).await })
    }

    pub async fn cancel_account_sign_in(
        &self,
        account: &Account,
        id: &str,
    ) -> Result<(), RpcError> {
        let account = self.mapped(account);
        let attempt = self
            .0
            .sign_ins
            .lock()
            .expect("sign-ins lock")
            .get(&account.folder)
            .filter(|attempt| attempt.id == id)
            .cloned();
        let attempt =
            attempt.ok_or_else(|| bad_state("That sign-in attempt is no longer active."))?;
        let cancel = attempt.cancel.lock().expect("cancel lock").clone();
        match cancel {
            Some(cancel) => cancel().await,
            None => {
                attempt.finish(false);
                Ok(())
            }
        }
    }

    /// Starts the provider's own sign-in for this account and calls `on_done` once it finishes or times out. Claude:
    /// hidden `claude auth login`, which opens its own browser callback. Codex: the app server's sign-in URL, opened in
    /// the browser.
    pub async fn sign_in_account(
        &self,
        account: &Account,
        on_done: OnDone,
    ) -> Result<SignInStart, RpcError> {
        let account = self.mapped(account);
        let provider = account.provider;
        let name = match provider {
            Provider::Claude => "Claude",
            Provider::Codex => "Codex",
            Provider::Opencode | Provider::Antigravity | Provider::Openrouter => {
                return Err(bad_state(&sign_in_instruction(provider)));
            }
            Provider::Unknown => {
                return Err(RpcError::new(
                    ErrorCode::BadParams,
                    crate::bots::UNKNOWN_PROVIDER_ERROR,
                ));
            }
        };
        let attempt = {
            let mut sign_ins = self.0.sign_ins.lock().expect("sign-ins lock");
            if let Some(running) = sign_ins.get(&account.folder) {
                let url = running.url.lock().expect("url lock").clone();
                let Some(url) = url.filter(|_| running.provider == provider) else {
                    return Err(RpcError::new(
                        ErrorCode::Busy,
                        format!("{name} sign-in is already running."),
                    ));
                };
                if let Some(url) = url.as_deref().filter(|_| provider == Provider::Codex) {
                    self.0.cli.open_url(url).map_err(internal)?;
                }
                return Ok(SignInStart {
                    url,
                    attempt: running.id.clone(),
                });
            }
            let attempt = Arc::new(Attempt {
                id: new_id(),
                provider,
                folder: account.folder.clone(),
                url: Mutex::new(None),
                finished: AtomicBool::new(false),
                cleanup: Mutex::new(None),
                cancel: Mutex::new(None),
                on_done,
                registry: Arc::downgrade(&self.0),
            });
            sign_ins.insert(account.folder.clone(), Arc::clone(&attempt));
            attempt
        };
        let started = match provider {
            Provider::Claude => self.start_claude_sign_in(&account, &attempt).await,
            Provider::Codex => self.start_codex_sign_in(&account, &attempt).await,
            // Answered above; kept so the match stays complete.
            Provider::Opencode | Provider::Antigravity | Provider::Openrouter => {
                Err(not_ready(provider))
            }
            Provider::Unknown => Err(RpcError::new(
                ErrorCode::BadParams,
                crate::bots::UNKNOWN_PROVIDER_ERROR,
            )),
        };
        if started.is_err() {
            attempt.finish(false);
        }
        started
    }

    async fn start_claude_sign_in(
        &self,
        account: &Account,
        attempt: &Arc<Attempt>,
    ) -> Result<SignInStart, RpcError> {
        let cmd = self.0.cli.find_cli(Provider::Claude).ok_or_else(|| {
            RpcError::new(ErrorCode::NotInstalled, "Claude Code is not installed")
        })?;
        let env = self.account_env(account);
        let before = self
            .0
            .cli
            .run_cli(
                &cmd,
                &["auth".to_string(), "status".into()],
                &env,
                RUN_TIMEOUT,
            )
            .await
            .map_err(internal)?;
        if attempt.finished() {
            return Err(bad_state("The sign-in attempt was cancelled."));
        }
        if before.code.is_none() || try_parse_claude_status(&before.stdout).is_none() {
            return Err(bad_state("Claude sign-in check failed."));
        }
        let args = vec!["auth".to_string(), "login".into(), "--claudeai".into()];
        let options = LaunchOptions {
            cwd: account.folder.clone(),
            env,
            claude_api_key: None,
            provider_key: None,
        };
        let child = self
            .0
            .cli
            .launch(&cmd, args, options)
            .await
            .map_err(internal)?;
        // `auth login` opens the automatic loopback URL itself. Its printed URL is the manual-code fallback, so it is
        // never offered as a reopen link, and no auth output is logged or returned.
        *attempt.url.lock().expect("url lock") = Some(None);
        let (exit, kill_tree) = (child.exit.clone(), child.kill_tree.clone());
        tokio::spawn(drain(child.stdout));
        tokio::spawn(drain(child.stderr));
        // Claude's login reads stdin ("Paste code here if prompted") and end-of-input would abort it, so the pipe stays
        // open, unwritten, until the process exits.
        let stdin = child.stdin;
        let cancelling = Arc::new(AtomicBool::new(false));
        let deadline = tokio::spawn({
            let attempt = Arc::downgrade(attempt);
            async move {
                tokio::time::sleep(SIGN_IN_TIMEOUT).await;
                let cancel = attempt
                    .upgrade()
                    .and_then(|attempt| attempt.cancel.lock().expect("cancel lock").clone());
                if let Some(cancel) = cancel {
                    // Its own task: the attempt's cleanup aborts this timer once the login exits, which can be partway
                    // through the kill. A failed containment keeps the attempt for an explicit retry.
                    let cancelling = cancel();
                    tokio::spawn(async move {
                        let _ = cancelling.await;
                    });
                }
            }
        });
        *attempt.cleanup.lock().expect("cleanup lock") = Some(Box::new(move || deadline.abort()));
        let cancel: Cancel = {
            let (attempt, exit, cancelling) =
                (Arc::clone(attempt), exit.clone(), Arc::clone(&cancelling));
            Arc::new(move || {
                let (attempt, exit, kill_tree, cancelling) = (
                    Arc::clone(&attempt),
                    exit.clone(),
                    kill_tree.clone(),
                    Arc::clone(&cancelling),
                );
                Box::pin(async move {
                    cancelling.store(true, Ordering::SeqCst);
                    if exit.status().is_none() {
                        kill_tree().await.map_err(internal)?;
                    }
                    exit.wait().await;
                    attempt.finish(false);
                    Ok(())
                })
            })
        };
        *attempt.cancel.lock().expect("cancel lock") = Some(cancel);
        exit.on_exit({
            let attempt = Arc::clone(attempt);
            move |exit| {
                drop(stdin);
                let ok = matches!(exit, CliExit::Exited { code: Some(0), .. })
                    && !cancelling.load(Ordering::SeqCst);
                attempt.finish(ok);
            }
        });
        Ok(SignInStart {
            url: None,
            attempt: attempt.id.clone(),
        })
    }

    async fn start_codex_sign_in(
        &self,
        account: &Account,
        attempt: &Arc<Attempt>,
    ) -> Result<SignInStart, RpcError> {
        let cmd = self
            .0
            .cli
            .find_cli(Provider::Codex)
            .ok_or_else(|| RpcError::new(ErrorCode::NotInstalled, "Codex is not installed"))?;
        let server = Arc::new(
            self.0
                .cli
                .start_codex_server(&cmd, &self.account_env(account), &account.folder, false)
                .await
                .map_err(rpc_error)?,
        );
        if attempt.finished() {
            close_server(&server).await;
            return Err(bad_state("The sign-in attempt was cancelled."));
        }
        let timer = tokio::spawn({
            let attempt = Arc::downgrade(attempt);
            async move {
                tokio::time::sleep(SIGN_IN_TIMEOUT).await;
                if let Some(attempt) = attempt.upgrade() {
                    attempt.finish(false);
                }
            }
        });
        *attempt.cleanup.lock().expect("cleanup lock") = Some(Box::new({
            let server = Arc::clone(&server);
            move || {
                timer.abort();
                (server.close)();
            }
        }));
        let login_id: Arc<Mutex<Option<String>>> = Arc::default();
        let early: Arc<Mutex<Vec<Map<String, Value>>>> = Arc::default();
        server.rpc.set_on_notification({
            let (attempt, login_id, early) = (
                Arc::downgrade(attempt),
                Arc::clone(&login_id),
                Arc::clone(&early),
            );
            move |method, params| {
                let Value::Object(params) = params else {
                    return;
                };
                if method != "account/login/completed" {
                    return;
                }
                let current = login_id.lock().expect("login lock").clone();
                match current {
                    None => {
                        let mut early = early.lock().expect("early lock");
                        if early.len() < 10 {
                            early.push(params);
                        }
                    }
                    Some(current)
                        if params.get("loginId").and_then(Value::as_str)
                            == Some(current.as_str()) =>
                    {
                        if let Some(attempt) = attempt.upgrade() {
                            attempt.finish(params.get("success") == Some(&Value::Bool(true)));
                        }
                    }
                    Some(_) => {}
                }
            }
        });
        let cancel: Cancel = {
            let (attempt, server, login_id) = (
                Arc::clone(attempt),
                Arc::clone(&server),
                Arc::clone(&login_id),
            );
            Arc::new(move || {
                let (attempt, server, login_id) = (
                    Arc::clone(&attempt),
                    Arc::clone(&server),
                    login_id.lock().expect("login lock").clone(),
                );
                Box::pin(async move {
                    if let Some(login_id) = login_id {
                        let _ = server
                            .rpc
                            .request("account/login/cancel", json!({ "loginId": login_id }))
                            .await;
                    }
                    attempt.finish(false);
                    let _ = crate::cli::wait_for_cli_exit(&server.exit, server.retirement.as_ref())
                        .await;
                    Ok(())
                })
            })
        };
        *attempt.cancel.lock().expect("cancel lock") = Some(cancel);
        let login = server
            .rpc
            .request("account/login/start", json!({ "type": "chatgpt" }))
            .await
            .map_err(rpc_error)?;
        let (Some(id), Some(url)) = (
            login
                .get("loginId")
                .and_then(Value::as_str)
                .filter(|id| !id.is_empty()),
            login.get("authUrl").and_then(Value::as_str),
        ) else {
            return Err(bad_state("Codex returned an invalid sign-in attempt."));
        };
        *login_id.lock().expect("login lock") = Some(id.to_string());
        if attempt.finished() {
            let _ = server
                .rpc
                .request("account/login/cancel", json!({ "loginId": id }))
                .await;
            return Err(bad_state("The sign-in attempt was cancelled."));
        }
        *attempt.url.lock().expect("url lock") = Some(Some(url.to_string()));
        let completed = early
            .lock()
            .expect("early lock")
            .iter()
            .find(|event| event.get("loginId").and_then(Value::as_str) == Some(id))
            .cloned();
        if let Some(completed) = completed {
            attempt.finish(completed.get("success") == Some(&Value::Bool(true)));
        }
        if !attempt.finished() {
            // A refused URL ends the attempt, as TypeScript's `openUrl` throws.
            self.0.cli.open_url(url).map_err(internal)?;
        }
        Ok(SignInStart {
            url: Some(url.to_string()),
            attempt: attempt.id.clone(),
        })
    }

    /// `listModels`: Claude's aliases, or the Codex app server's visible models for the default account.
    pub fn list_models(
        &self,
        db: &Connection,
        provider: Provider,
    ) -> BoxFuture<'static, Result<Vec<ModelInfo>, RpcError>> {
        self.list_models_of(db, provider, None, None)
    }

    /// `list_models` for the chosen account of OpenCode, Antigravity or OpenRouter, with its stored key when it runs
    /// on one. Claude's and Codex's lists don't follow the account.
    pub fn list_models_of(
        &self,
        db: &Connection,
        provider: Provider,
        account_id: Option<&str>,
        key: Option<String>,
    ) -> BoxFuture<'static, Result<Vec<ModelInfo>, RpcError>> {
        match provider {
            Provider::Claude => return Box::pin(async { Ok(crate::models::claude_models()) }),
            Provider::Unknown => {
                return Box::pin(async {
                    Err(RpcError::new(
                        ErrorCode::BadParams,
                        crate::bots::UNKNOWN_PROVIDER_ERROR,
                    ))
                });
            }
            Provider::Opencode | Provider::Antigravity | Provider::Openrouter => {
                let account = chosen_account(db, provider, account_id)
                    .map(|account| self.program_account(account));
                let setup = self.clone();
                return Box::pin(async move { setup.acp_models(&account?, key).await });
            }
            Provider::Codex => {}
        }
        let account = self.account_for(db, Provider::Codex);
        let setup = self.clone();
        Box::pin(async move {
            let cmd =
                setup.0.cli.find_cli(Provider::Codex).ok_or_else(|| {
                    RpcError::new(ErrorCode::NotInstalled, "Codex is not installed")
                })?;
            let account = account?;
            let server = setup
                .0
                .cli
                .start_codex_server(&cmd, &setup.account_env(&account), &account.folder, false)
                .await
                .map_err(rpc_error)?;
            let listed = server.rpc.request("model/list", json!({})).await;
            close_server(&server).await;
            let data = listed.map_err(rpc_error)?;
            let models = data["data"].as_array().cloned().unwrap_or_default();
            Ok(models
                .iter()
                .filter(|model| model["hidden"] != Value::Bool(true))
                .map(|model| ModelInfo {
                    id: model["model"].as_str().unwrap_or_default().to_string(),
                    label: model["displayName"]
                        .as_str()
                        .unwrap_or_default()
                        .to_string(),
                    is_default: model["isDefault"] == Value::Bool(true),
                })
                .collect())
        })
    }

    /// The models of OpenCode, Antigravity or OpenRouter, asked of the program.
    async fn acp_models(
        &self,
        account: &Account,
        key: Option<String>,
    ) -> Result<Vec<ModelInfo>, RpcError> {
        let provider = account.provider;
        let keyed = account.kind == AccountKind::ApiKey;
        if keyed && key.is_none() {
            return Err(bad_state("Add an API key in Accounts."));
        }
        let cmd = self.0.cli.find_cli(provider).ok_or_else(|| {
            let text = format!("{} is not installed", provider_title(provider));
            RpcError::new(ErrorCode::NotInstalled, text)
        })?;
        // `agy models` answers only for a signed-in user, whatever key it is given: a key account offers the
        // models it can be charged for.
        if provider == Provider::Antigravity && keyed {
            return Ok(GEMINI_MODELS
                .iter()
                .enumerate()
                .map(|(index, (id, label, ..))| ModelInfo {
                    id: id.to_string(),
                    label: label.to_string(),
                    is_default: index == 0,
                })
                .collect());
        }
        let args: &[&str] = match provider {
            Provider::Antigravity => &["models"],
            // Standalone: the shared background service would not see this child's key.
            _ => &["models", "--standalone"],
        };
        let args: Vec<String> = args.iter().map(ToString::to_string).collect();
        let listed = self
            .run_with_key(&cmd, &args, account, key.as_deref())
            .await;
        let failed = || {
            let text = format!(
                "{} could not list its models. Check the account in Accounts.",
                provider_title(provider)
            );
            RpcError::new(ErrorCode::Unavailable, text)
        };
        let output = listed.map_err(|_| failed())?;
        if output.code != Some(0) || output.stdout.len() > MODELS_OUTPUT_LIMIT {
            return Err(failed());
        }
        let models = match provider {
            Provider::Antigravity => antigravity_models(&output.stdout),
            _ => opencode_models(&output.stdout, provider, key.as_deref()),
        };
        if models.is_empty() {
            return Err(failed());
        }
        Ok(models)
    }

    /// `run_cli`, handing over a pasted key the only way a child may get one (`LaunchOptions::provider_key`).
    async fn run_with_key(
        &self,
        cmd: &CliCommand,
        args: &[String],
        account: &Account,
        key: Option<&str>,
    ) -> io::Result<CliOutput> {
        let env = self.account_env(account);
        let Some(key) = key else {
            return self.0.cli.run_cli(cmd, args, &env, RUN_TIMEOUT).await;
        };
        let options = LaunchOptions {
            cwd: std::env::current_dir()?.to_string_lossy().into_owned(),
            env,
            claude_api_key: None,
            provider_key: Some((key_variable(account.provider, key), ApiKey(key.into()))),
        };
        let child = self.0.cli.launch(cmd, args.to_vec(), options).await?;
        crate::cli::collect(child, RUN_TIMEOUT).await
    }
}

async fn drain(mut output: Box<dyn tokio::io::AsyncRead + Send + Unpin>) {
    let _ = tokio::io::copy(&mut output, &mut tokio::io::sink()).await;
}

/// Closes a server and waits for its process (or its worker's proof that the tree has gone).
async fn close_server(server: &CodexServer) {
    (server.close)();
    let _ = crate::cli::wait_for_cli_exit(&server.exit, server.retirement.as_ref()).await;
}

async fn codex_sandbox_status(rpc: &JsonRpcLines, cwd: &str) -> CodexSandboxReadiness {
    // On a Mac Codex uses macOS's own sandbox (Seatbelt), which needs no setup: the checks below are Windows ones (#65).
    if cfg!(target_os = "macos") {
        return CodexSandboxReadiness::Ready;
    }
    let (Ok(config), Ok(readiness)) = (
        rpc.request("config/read", json!({ "cwd": cwd })).await,
        rpc.request("windowsSandbox/readiness", json!({})).await,
    ) else {
        return CodexSandboxReadiness::Unavailable;
    };
    if !config["config"].is_object() || !readiness.is_object() {
        return CodexSandboxReadiness::Unavailable;
    }
    if config["config"]["windows"]["sandbox"] != "elevated" {
        return CodexSandboxReadiness::NotConfigured;
    }
    match readiness["status"].as_str() {
        Some("ready") => CodexSandboxReadiness::Ready,
        Some("notConfigured") => CodexSandboxReadiness::NotConfigured,
        Some("updateRequired") => CodexSandboxReadiness::UpdateRequired,
        _ => CodexSandboxReadiness::Unavailable,
    }
}

async fn run_sandbox_setup(
    rpc: &JsonRpcLines,
    cwd: &str,
    timeout: Duration,
) -> Result<(), RpcError> {
    let (completed, finished) = tokio::sync::watch::channel(None::<(bool, Option<String>)>);
    rpc.set_on_notification(move |method, params| {
        if method == "windowsSandbox/setupCompleted"
            && params.get("mode").and_then(Value::as_str) == Some("elevated")
        {
            let error = params
                .get("error")
                .and_then(Value::as_str)
                .map(str::to_string);
            completed.send_replace(Some((
                params.get("success") == Some(&Value::Bool(true)),
                error,
            )));
        }
    });
    let started = rpc
        .request(
            "windowsSandbox/setupStart",
            json!({ "mode": "elevated", "cwd": cwd }),
        )
        .await
        .map_err(rpc_error)?;
    if started.get("started") != Some(&Value::Bool(true)) {
        return Err(bad_state("Codex did not start sandbox setup."));
    }
    let mut finished = finished;
    let outcome = tokio::time::timeout(timeout, finished.wait_for(Option::is_some)).await;
    let Ok(Ok(outcome)) = outcome else {
        return Err(bad_state(
            "Codex's sandbox setup timed out after 15 minutes.",
        ));
    };
    let (success, error) = outcome.clone().expect("waited for a completion");
    if !success {
        return Err(bad_state(
            error
                .as_deref()
                .unwrap_or("Codex's sandbox setup was declined or failed."),
        ));
    }
    Ok(())
}
