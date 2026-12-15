//! The desktop updater (spec §3.10; port of `updater.ts`, with electron-updater's job done here).
//!
//! The chain of trust, link by link, because the app runs whatever this downloads:
//! 1. The feed's address is compiled into production builds only, or (update-test builds) a local address from the
//!    environment. Dev and e2e builds have none, and the address isn't even in their binary (`identity`).
//! 2. The feed and the installer are fetched over HTTPS from github.com or the two hosts its release downloads redirect to
//!    (objects. and release-assets.githubusercontent.com, by name), and every redirect hop is
//!    checked against that list (`http::Policy`).
//! 3. `latest.yml` is parsed strictly (`feed`): a plain `.exe` name, a SHA-512 of exactly 64 bytes, agreeing fields.
//! 4. The download's SHA-512 must equal the feed's, and its size must match. It is checked again just before the
//!    installer starts, so a file changed on disk in between is not run.
//! 5. The installer's embedded `AppId` must be this app's own (`version_info`), so a feed can't make a production
//!    app install a dev or other build.
//! 6. The version must be newer than the running one.
//!
//! There is no publisher signature: Windows builds are unsigned (owner decision, 2026-10-25), so links 1 and 2 (the
//! GitHub account and TLS) are what the checksum in link 3 rests on, exactly as with electron-updater.
//!
//! A Mac (plan M3 U2) walks the same chain with `latest-mac.yml` and the app's zip: link 5 is the unzipped app's
//! `CFBundleIdentifier`, link 6 also holds for its `CFBundleShortVersionString`, and the install is a swap of the
//! `.app` in /Applications by a small helper once the app has quit (`mac_swap`).

mod feed;
mod github;
mod http;
#[cfg(target_os = "macos")]
pub mod mac_swap;
mod quit;
mod state;
pub mod version_info;

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use futures_util::future::BoxFuture;
use semver::Version;
use sha2::{Digest as _, Sha512};
use tokio::runtime::Handle;
use tokio::task::JoinHandle;
use url::Url;

use crate::identity::{Identity, Kind};
use crate::spawn;

pub use feed::{MAX_FEED_BYTES, MAX_INSTALLER_BYTES, Package, Release};
pub use github::{ReleaseChecker, ReleaseHttp, ReleaseResponse, ReqwestReleaseHttp, parse_latest};
pub use http::{Http, Policy, Progress, ReqwestHttp, is_model_host};
pub use quit::{DaemonStop, QuitHost, QuitOutcome, run_quit};
pub use state::{SHUTDOWN_FAILURE, UpdateState};

/// The version this build is (the workspace's), for `UpdaterConfig::current`.
pub fn this_version() -> Version {
    // The package version is a valid semver at compile time (Cargo checks it), so this can't fall back.
    Version::parse(env!("CARGO_PKG_VERSION")).unwrap_or(Version::new(0, 0, 0))
}

/// How long Restart to update waits for `before_restart`. A page that never answers must not hold an update up.
pub const BEFORE_RESTART: Duration = Duration::from_secs(2);
/// The first check, after start-up has settled; then every six hours.
pub const FIRST_CHECK: Duration = Duration::from_secs(60);
pub const CHECK_EVERY: Duration = Duration::from_secs(6 * 60 * 60);

/// What the settings screen shows for an installer that didn't pass a check. Never the server's own words.
const BAD_CHECKSUM: &str = "The update didn't match its checksum and was not installed.";
const FOREIGN_APP: &str = "The update is for a different app and was not installed.";
const CHANGED_ON_DISK: &str = "The downloaded update changed on disk and was not installed.";

/// The environment variables the updater honours (`TJOMMIE_UPDATES`, `TJOMMIE_UPDATE_FEED`, `TJOMMIE_USER_DATA`).
#[derive(Debug, Default, Clone, Copy)]
pub struct UpdateEnv<'a> {
    pub updates: Option<&'a str>,
    pub update_feed: Option<&'a str>,
    pub user_data: Option<&'a str>,
}

/// The feed to check, if any (`main.ts:223-229`):
/// - `TJOMMIE_UPDATES=off` turns it off;
/// - a production build checks its compiled-in feed, unless the run has its own `TJOMMIE_USER_DATA`, which is a smoke
///   run beside a real install and must never update it;
/// - an update-test build checks only the local feed in `TJOMMIE_UPDATE_FEED` (a folder address: `latest.yml` is
///   looked for in it), and nothing without one;
/// - dev and e2e builds never check anything, whatever the environment says;
/// - a Mac (plan M3 U1) does the same with its own feed, `latest-mac.yml`; other systems never check.
pub fn resolve_feed(identity: &Identity, env: &UpdateEnv<'_>) -> Result<Option<Url>, String> {
    if cfg!(not(any(windows, target_os = "macos"))) || env.updates == Some("off") {
        return Ok(None);
    }
    match identity.kind {
        Kind::Production => {
            if env.user_data.is_some_and(|dir| !dir.is_empty()) {
                return Ok(None);
            }
            identity
                .update_feed
                .map(|feed| {
                    Url::parse(feed)
                        .map_err(|_| "The built-in update feed is not an address.".to_string())
                })
                .transpose()
        }
        Kind::UpdateTest => {
            let Some(base) = env.update_feed.filter(|base| !base.is_empty()) else {
                return Ok(None);
            };
            let mut base = Url::parse(base)
                .map_err(|_| "TJOMMIE_UPDATE_FEED is not an address.".to_string())?;
            if Policy::for_feed(&base)? != Policy::Loopback {
                return Err("TJOMMIE_UPDATE_FEED must be an address on this PC.".into());
            }
            if !base.path().ends_with('/') {
                let path = format!("{}/", base.path());
                base.set_path(&path);
            }
            let feed_file = if cfg!(target_os = "macos") {
                feed::MAC_FEED_FILE
            } else {
                "latest.yml"
            };
            base.join(feed_file)
                .map(Some)
                .map_err(|_| "TJOMMIE_UPDATE_FEED is not an address.".to_string())
        }
        Kind::Dev | Kind::E2e => Ok(None),
    }
}

/// What a Mac production build needs for the GitHub release check (plan 0.7.U1). Built by `resolve_release_check`;
/// passed to `Updater::release_check`. A separate type, so `UpdaterConfig`/`UpdaterDeps` keep the exact shape the
/// settings-tray wiring already constructs with struct literals.
pub struct ReleaseCheckConfig {
    /// The running app's version: only a strictly newer release is offered.
    pub current: Version,
    /// The GitHub Releases API `releases/latest` address.
    pub api_url: Url,
    /// A `.dmg`'s `browser_download_url` must start with this to be trusted.
    pub download_prefix: String,
}

/// Whether an update check answers to the user (manual "Check now") or runs quietly in the background. A scheduled
/// failure is silent so a transient rate limit never replaces a known "Update available".
#[derive(Clone, Copy, PartialEq, Eq)]
enum CheckKind {
    Manual,
    Scheduled,
}

/// The Mac's decision to check GitHub Releases (plan 0.7.U1): `Some` only on macOS, for a production build, when
/// `TJOMMIE_UPDATES` isn't `off` and the run has no `TJOMMIE_USER_DATA` (a smoke run beside a real install). Windows
/// keeps its `latest.yml` updater untouched.
pub fn resolve_release_check(
    identity: &Identity,
    env: &UpdateEnv<'_>,
) -> Option<ReleaseCheckConfig> {
    resolve_release_check_on(identity, env, cfg!(target_os = "macos"))
}

/// The OS is a parameter so tests pin it explicitly rather than assuming the runner's OS (plan §2 rule 8).
fn resolve_release_check_on(
    identity: &Identity,
    env: &UpdateEnv<'_>,
    is_mac: bool,
) -> Option<ReleaseCheckConfig> {
    if !is_mac {
        return None;
    }
    // `release_api` returns the endpoints only for Kind::Production (and none in a dev/e2e run).
    let (api, prefix) = identity.release_api()?;
    if env.updates == Some("off") {
        return None;
    }
    if env.user_data.is_some_and(|dir| !dir.is_empty()) {
        return None;
    }
    Some(ReleaseCheckConfig {
        current: this_version(),
        api_url: Url::parse(api).ok()?,
        download_prefix: prefix.to_owned(),
    })
}

/// Reads the `AppId` an installer carries.
pub trait Inspector: Send + Sync {
    fn app_id(&self, installer: &Path) -> Result<String, String>;

    /// Whether the verified download is this app's, and newer than `current`. `Err` is what the settings screen shows.
    /// Windows' check is the `AppId` alone (the feed's version was already compared); a Mac's unzips the app and reads
    /// its bundle id and version (`mac_swap::BundleInspector`).
    fn check(&self, installer: &Path, app_id: &str, _current: &Version) -> Result<(), String> {
        match self.app_id(installer) {
            Ok(id) if id == app_id => Ok(()),
            _ => Err(FOREIGN_APP.into()),
        }
    }
}

/// The real one: the installer's version resource.
pub struct VersionResource;

impl Inspector for VersionResource {
    fn app_id(&self, installer: &Path) -> Result<String, String> {
        version_info::read_string(installer, "AppId")
    }
}

/// Starts the installer. It must outlive this process.
pub trait InstallerLauncher: Send + Sync {
    fn launch(&self, installer: &Path, args: &[&str]) -> Result<(), String>;

    /// Whether this app could install an update at all, asked once a newer version is known and before it is
    /// downloaded. Windows' installer always can; a Mac's swap needs the app in /Applications and a folder this user
    /// may change (`mac_swap::SwapLauncher`).
    fn preflight(&self) -> Result<(), String> {
        Ok(())
    }
}

const DETACHED_PROCESS: u32 = 0x0000_0008;
const CREATE_NEW_PROCESS_GROUP: u32 = 0x0000_0200;

/// The real one: through `spawn::command` (no console window), detached so closing this app doesn't close the installer.
pub struct DetachedLauncher;

impl InstallerLauncher for DetachedLauncher {
    fn launch(&self, installer: &Path, args: &[&str]) -> Result<(), String> {
        let mut command = spawn::command(installer);
        command.args(args);
        command.creation_flags(DETACHED_PROCESS | CREATE_NEW_PROCESS_GROUP);
        command
            .spawn()
            .map(drop)
            .map_err(|_| "The installer could not be started.".to_string())
    }
}

pub type BeforeRestart = Arc<dyn Fn() -> BoxFuture<'static, Result<(), String>> + Send + Sync>;

pub struct UpdaterConfig {
    /// The app's own id: an installer must carry the same one.
    pub app_id: String,
    pub current: Version,
    /// `latest.yml`'s address. `None`: there is nothing to check.
    pub feed: Option<Url>,
    /// Where updates are downloaded: `%TEMP%`.
    pub download_root: PathBuf,
}

pub struct UpdaterDeps {
    pub http: Arc<dyn Http>,
    pub inspector: Arc<dyn Inspector>,
    pub launcher: Arc<dyn InstallerLauncher>,
    /// Quits the app. The installer starts from the quit path (`install_on_quit`), after the daemon has stopped.
    pub quit: Arc<dyn Fn() + Send + Sync>,
    /// Runs, bounded by `BEFORE_RESTART`, before `quit` when the user restarts to update: the page is gone once the
    /// window closes, so anything that needs it happens here.
    pub before_restart: Option<BeforeRestart>,
}

type Listener = Arc<dyn Fn(&UpdateState) + Send + Sync>;

/// A downloaded installer that passed every check.
#[derive(Debug, Clone)]
struct Ready {
    path: PathBuf,
    sha512: [u8; 64],
    version: Version,
}

struct Core {
    state: UpdateState,
    restart_requested: bool,
    /// Whether a ready update installs when the app quits (electron-updater's `autoInstallOnAppQuit`).
    auto_install: bool,
    ready: Option<Ready>,
    checking: bool,
    launched: bool,
    listeners: Vec<(u64, Listener)>,
    next_listener: u64,
    /// Release-engine check state and notification sequence (never touched by `Engine::Feed`).
    release_checking: Option<CheckKind>,
    release_seq: u64,
}

/// Which updater an `Updater` wraps (plan 0.7.U1). The feed engine is the Windows `latest.yml` installer path; the
/// release engine is the Mac's check-only GitHub Releases path. Both drive the same `Core`/listener machinery, so the
/// settings screen and the tray need nothing new.
enum Engine {
    Feed {
        config: UpdaterConfig,
        deps: UpdaterDeps,
    },
    Release {
        config: ReleaseCheckConfig,
        http: Arc<dyn ReleaseHttp>,
        cache: Mutex<ReleaseChecker>,
    },
}

struct Inner {
    engine: Engine,
    handle: Handle,
    active: bool,
    core: Mutex<Core>,
    tasks: Mutex<Vec<JoinHandle<()>>>,
    stopped: AtomicBool,
}

struct ReleaseCheckGuard<'a> {
    updater: &'a Updater,
    active: bool,
}

impl ReleaseCheckGuard<'_> {
    /// Clears `release_checking` under an already-held `Core` lock and disarms the drop guard so ending a release
    /// check and recording its outcome happen atomically against a concurrent manual promotion.
    fn release_locked(&mut self, core: &mut Core) -> Option<CheckKind> {
        self.active = false;
        core.release_checking.take()
    }
}

impl Drop for ReleaseCheckGuard<'_> {
    fn drop(&mut self) {
        if self.active {
            self.updater.core().release_checking = None;
        }
    }
}

#[derive(Clone)]
pub struct Updater {
    inner: Arc<Inner>,
}

fn sha512_of(path: &Path) -> std::io::Result<[u8; 64]> {
    sha512_of_reader(&mut std::fs::File::open(path)?)
}

fn sha512_of_reader(file: &mut impl std::io::Read) -> std::io::Result<[u8; 64]> {
    let mut hash = Sha512::new();
    let mut buffer = vec![0u8; 1 << 20];
    loop {
        let read = file.read(&mut buffer)?;
        if read == 0 {
            break;
        }
        hash.update(buffer.get(..read).unwrap_or_default());
    }
    Ok(hash.finalize().into())
}

/// Opens the installer so nobody can change it while it is checked and started: shared for reading only, so any other
/// open for writing, deleting or renaming (a swap) is refused by Windows for as long as the returned handle lives. Checks
/// its SHA-512 through that handle. Hold it until the installer has been started. (macOS has no share modes, and never
/// gets this far: it has no feed until M3.)
fn open_for_launch(path: &Path, expected: &[u8; 64]) -> std::io::Result<std::fs::File> {
    let mut options = std::fs::OpenOptions::new();
    options.read(true);
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt as _;
        /// FILE_SHARE_READ: others may read it (the loader must, to start it), nothing else.
        const FILE_SHARE_READ: u32 = 1;
        options.share_mode(FILE_SHARE_READ);
    }
    let mut file = options.open(path)?;
    if &sha512_of_reader(&mut file)? != expected {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidData,
            "the installer does not match its checksum",
        ));
    }
    Ok(file)
}

impl Updater {
    /// `handle` runs the timers, the checks and the bounded wait of Restart to update.
    pub fn new(config: UpdaterConfig, deps: UpdaterDeps, handle: Handle) -> Updater {
        let active = config.feed.is_some();
        let core = Core {
            state: if active {
                UpdateState::Idle
            } else {
                UpdateState::Unsupported
            },
            restart_requested: false,
            auto_install: active,
            ready: None,
            checking: false,
            launched: false,
            listeners: Vec::new(),
            next_listener: 0,
            release_checking: None,
            release_seq: 0,
        };
        Updater {
            inner: Arc::new(Inner {
                engine: Engine::Feed { config, deps },
                handle,
                active,
                core: Mutex::new(core),
                tasks: Mutex::new(Vec::new()),
                stopped: AtomicBool::new(false),
            }),
        }
    }

    /// The Mac's check-only updater (plan 0.7.U1): it reports through the same `UpdateState`/`on_state` machinery but
    /// never downloads or installs anything. `start()` schedules checks; `check_now()` (or `check()`) runs a manual
    /// one. `restart()`/`install_on_quit()` do nothing here.
    pub fn release_check(
        config: ReleaseCheckConfig,
        http: Arc<dyn ReleaseHttp>,
        handle: Handle,
    ) -> Updater {
        let core = Core {
            state: UpdateState::Idle,
            restart_requested: false,
            auto_install: false,
            ready: None,
            checking: false,
            launched: false,
            listeners: Vec::new(),
            next_listener: 0,
            release_checking: None,
            release_seq: 0,
        };
        Updater {
            inner: Arc::new(Inner {
                engine: Engine::Release {
                    config,
                    http,
                    cache: Mutex::new(ReleaseChecker::new()),
                },
                handle,
                active: true,
                core: Mutex::new(core),
                tasks: Mutex::new(Vec::new()),
                stopped: AtomicBool::new(false),
            }),
        }
    }

    fn core(&self) -> std::sync::MutexGuard<'_, Core> {
        self.inner
            .core
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
    }

    /// The first check after 60 s, then every 6 h. Nothing for a build with no feed.
    pub fn start(&self) {
        if !self.inner.active || self.inner.stopped.load(Ordering::SeqCst) {
            return;
        }
        let first = {
            let updater = self.clone();
            self.inner.handle.spawn(async move {
                tokio::time::sleep(FIRST_CHECK).await;
                updater.run_check(CheckKind::Scheduled).await;
            })
        };
        let repeat = {
            let updater = self.clone();
            self.inner.handle.spawn(async move {
                let mut every = tokio::time::interval_at(
                    tokio::time::Instant::now() + CHECK_EVERY,
                    CHECK_EVERY,
                );
                loop {
                    every.tick().await;
                    updater.run_check(CheckKind::Scheduled).await;
                }
            })
        };
        let mut tasks = self
            .inner
            .tasks
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        tasks.push(first);
        tasks.push(repeat);
    }

    pub fn stop(&self) {
        self.inner.stopped.store(true, Ordering::SeqCst);
        for task in self
            .inner
            .tasks
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .drain(..)
        {
            task.abort();
        }
    }

    pub fn state(&self) -> UpdateState {
        self.core().state.clone()
    }

    /// Whether quitting now would install an update: it was asked for, or one is ready and installs on quit.
    pub fn installation_pending(&self) -> bool {
        let core = self.core();
        core.restart_requested
            || (matches!(core.state, UpdateState::Ready { .. }) && core.auto_install)
    }

    /// Calls `listener` with every new state. The returned function stops it.
    pub fn on_state(
        &self,
        listener: impl Fn(&UpdateState) + Send + Sync + 'static,
    ) -> impl FnOnce() {
        let id = {
            let mut core = self.core();
            core.next_listener += 1;
            let id = core.next_listener;
            core.listeners.push((id, Arc::new(listener)));
            id
        };
        let updater = self.clone();
        move || updater.core().listeners.retain(|(other, _)| *other != id)
    }

    /// A ready update is never replaced by a later "checking", "none" or error; only `forced` changes can.
    fn change(&self, state: UpdateState, forced: bool) {
        let listeners: Vec<Listener> = {
            let mut core = self.core();
            if !forced
                && matches!(core.state, UpdateState::Ready { .. })
                && !matches!(state, UpdateState::Ready { .. })
            {
                return;
            }
            core.state = state.clone();
            core.listeners
                .iter()
                .map(|(_, listener)| Arc::clone(listener))
                .collect()
        };
        for listener in listeners {
            listener(&state);
        }
    }

    fn fail(&self, message: &str) {
        self.change(
            UpdateState::Error {
                message: message.into(),
            },
            false,
        );
    }

    /// A manual "Check now". In feed mode it downloads and checks a newer installer; in release-check mode it asks
    /// GitHub and reports `Available`/`None`/`Error`. Never panics: what goes wrong becomes the state.
    pub async fn check(&self) {
        self.run_check(CheckKind::Manual).await;
    }

    /// The explicit manual-check entry point (plan 0.7.U1). Same path as `check()`; the next worker wires the
    /// settings screen's "Check now" to this name.
    pub async fn check_now(&self) {
        self.run_check(CheckKind::Manual).await;
    }

    /// One check, dispatched to the active engine, guarded so overlapping checks (a timer and the button) are one.
    async fn run_check(&self, kind: CheckKind) {
        match &self.inner.engine {
            Engine::Feed { config, deps } => {
                let Some(feed) = config.feed.clone() else {
                    return;
                };
                {
                    let mut core = self.core();
                    if core.checking || core.launched {
                        return;
                    }
                    core.checking = true;
                }
                let outcome = self.check_feed(config, deps, &feed).await;
                self.core().checking = false;
                if let Err(message) = outcome {
                    self.fail(&message);
                }
            }
            Engine::Release {
                config,
                http,
                cache,
            } => {
                let Some(mut guard) = self.begin_release_check(kind) else {
                    return;
                };
                self.check_release(config, http, cache, kind, &mut guard)
                    .await;
            }
        }
    }

    fn set_release_state(core: &mut Core, state: UpdateState) -> (u64, UpdateState, Vec<Listener>) {
        core.release_seq = core.release_seq.wrapping_add(1);
        core.state = state.clone();
        let listeners = core
            .listeners
            .iter()
            .map(|(_, listener)| Arc::clone(listener))
            .collect();
        (core.release_seq, state, listeners)
    }

    fn change_release(&self, state: UpdateState) {
        let (seq, state, listeners) = {
            let mut core = self.core();
            Self::set_release_state(&mut core, state)
        };
        self.notify_release(seq, state, listeners);
    }

    fn notify_release(&self, mut seq: u64, mut state: UpdateState, mut listeners: Vec<Listener>) {
        loop {
            if self.core().release_seq != seq {
                return;
            }
            for listener in &listeners {
                listener(&state);
            }
            let next = {
                let core = self.core();
                if core.release_seq == seq {
                    return;
                }
                let listeners = core
                    .listeners
                    .iter()
                    .map(|(_, listener)| Arc::clone(listener))
                    .collect();
                (core.release_seq, core.state.clone(), listeners)
            };
            (seq, state, listeners) = next;
        }
    }

    fn begin_release_check(&self, kind: CheckKind) -> Option<ReleaseCheckGuard<'_>> {
        let promotion = {
            let mut core = self.core();
            if core.launched {
                return None;
            }
            if let Some(active) = core.release_checking {
                if active == CheckKind::Scheduled && kind == CheckKind::Manual {
                    core.release_checking = Some(CheckKind::Manual);
                    Some(Self::set_release_state(&mut core, UpdateState::Checking))
                } else {
                    return None;
                }
            } else {
                core.release_checking = Some(kind);
                return Some(ReleaseCheckGuard {
                    updater: self,
                    active: true,
                });
            }
        };
        if let Some((seq, state, listeners)) = promotion {
            self.notify_release(seq, state, listeners);
        }
        None
    }

    /// The Mac release check (plan 0.7.U1): ask GitHub, then set `Checking` -> `Available`/`None` on a manual check.
    /// A scheduled check stays quiet: failures keep the prior state and only log a warning, so a transient rate limit
    /// never hides a known update.
    async fn check_release(
        &self,
        config: &ReleaseCheckConfig,
        http: &Arc<dyn ReleaseHttp>,
        cache: &Mutex<ReleaseChecker>,
        kind: CheckKind,
        guard: &mut ReleaseCheckGuard<'_>,
    ) {
        if kind == CheckKind::Manual {
            self.change_release(UpdateState::Checking);
        }
        let etag = cache
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .etag()
            .map(String::from);
        let response = http.latest(&config.api_url, etag.as_deref()).await;
        let answer = match response {
            Ok(response) => cache
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .process(response, &config.current, &config.download_prefix),
            Err(message) => Err(message),
        };
        let (delivery, quiet_error) = {
            let mut core = self.core();
            let manual = guard.release_locked(&mut core) == Some(CheckKind::Manual);
            match answer {
                Ok(result) => {
                    let state = match result {
                        Some((version, download_url)) => UpdateState::Available {
                            version,
                            download_url,
                        },
                        None => UpdateState::None,
                    };
                    (Some(Self::set_release_state(&mut core, state)), None)
                }
                Err(message) => {
                    if manual {
                        (
                            Some(Self::set_release_state(
                                &mut core,
                                UpdateState::Error { message },
                            )),
                            None,
                        )
                    } else {
                        (None, Some(message))
                    }
                }
            }
        };
        if let Some((seq, state, listeners)) = delivery {
            self.notify_release(seq, state, listeners);
        } else if let Some(message) = quiet_error {
            // Keep the prior state; we never set `Checking` on a scheduled check.
            log::warn!("Scheduled update check failed: {message}");
        }
    }

    async fn check_feed(
        &self,
        config: &UpdaterConfig,
        deps: &UpdaterDeps,
        feed: &Url,
    ) -> Result<(), String> {
        self.change(UpdateState::Checking, false);
        let policy = Policy::for_feed(feed)?;
        policy.check(feed)?;
        let text = deps.http.get_text(feed, MAX_FEED_BYTES).await?;
        let release = feed::parse(&text, Package::for_feed(feed))?;
        let newest_known = self
            .core()
            .ready
            .as_ref()
            .map_or_else(|| config.current.clone(), |ready| ready.version.clone());
        if release.version <= newest_known {
            self.change(UpdateState::None, false);
            return Ok(());
        }
        let installer_url = feed
            .join(&release.file_name)
            .map_err(|_| "The release feed names an installer that has no address.".to_string())?;
        policy.check(&installer_url)?;
        deps.launcher.preflight()?;

        let folder = config
            .download_root
            .join(format!("tjommie-update-{}", release.version));
        let file = folder.join(&release.file_name);
        let partial = folder.join(format!("{}.partial", release.file_name));
        std::fs::create_dir_all(&folder)
            .map_err(|_| "The update folder could not be made.".to_string())?;
        let _ = std::fs::remove_file(&partial);

        // A copy from an earlier run that is still whole needs no second download.
        let already = sha512_of(&file).is_ok_and(|sha| sha == release.sha512);
        if !already {
            self.download(deps, &installer_url, &partial, &release)
                .await?;
            let _ = std::fs::remove_file(&file);
            let verified = Self::checksum_matches(&partial, &release);
            if !verified {
                let _ = std::fs::remove_file(&partial);
                return Err(BAD_CHECKSUM.into());
            }
            std::fs::rename(&partial, &file)
                .map_err(|_| "The update could not be saved.".to_string())?;
        }
        if let Err(message) = deps.inspector.check(&file, &config.app_id, &config.current) {
            let _ = std::fs::remove_file(&file);
            return Err(message);
        }
        self.core().ready = Some(Ready {
            path: file,
            sha512: release.sha512,
            version: release.version.clone(),
        });
        self.change(
            UpdateState::Ready {
                version: release.version.to_string(),
            },
            false,
        );
        Ok(())
    }

    fn checksum_matches(path: &Path, release: &Release) -> bool {
        let size_ok = release
            .size
            .is_none_or(|size| std::fs::metadata(path).is_ok_and(|meta| meta.len() == size));
        size_ok && sha512_of(path).is_ok_and(|sha| sha == release.sha512)
    }

    async fn download(
        &self,
        deps: &UpdaterDeps,
        url: &Url,
        partial: &Path,
        release: &Release,
    ) -> Result<(), String> {
        self.change(UpdateState::Downloading { percent: 0.0 }, false);
        let last = std::sync::atomic::AtomicU64::new(0);
        let updater = self.clone();
        let report = move |received: u64, total: Option<u64>| {
            let Some(total) = total.filter(|total| *total > 0) else {
                return;
            };
            let percent = received.saturating_mul(100) / total;
            // One notice per whole percent, not one per network chunk.
            if last.swap(percent, Ordering::Relaxed) != percent {
                updater.change(
                    UpdateState::Downloading {
                        percent: percent as f64,
                    },
                    false,
                );
            }
        };
        let limit = release.size.unwrap_or(MAX_INSTALLER_BYTES);
        let result = deps.http.download(url, partial, limit, &report).await;
        if result.is_err() {
            let _ = std::fs::remove_file(partial);
        }
        result
    }

    /// Restart to update: the user chose it from the tray or the settings. Waits for `before_restart` (at most
    /// `BEFORE_RESTART`), then quits once; the installer starts from the quit path.
    pub fn restart(&self) {
        // The release-check mode downloads and installs nothing (plan 0.7.U1): Restart has no meaning there.
        let Engine::Feed { deps, .. } = &self.inner.engine else {
            return;
        };
        {
            let mut core = self.core();
            if !matches!(core.state, UpdateState::Ready { .. }) || core.restart_requested {
                return;
            }
            core.restart_requested = true;
            core.auto_install = true;
        }
        let quit = Arc::clone(&deps.quit);
        let Some(before) = deps.before_restart.clone() else {
            quit();
            return;
        };
        // Whichever comes first, the hook finishing (or failing) or the time running out, quits; only this one task
        // quits, so a hook that answers too late can't quit a second time.
        self.inner.handle.spawn(async move {
            let _ = tokio::time::timeout(BEFORE_RESTART, async {
                let _ = before().await;
            })
            .await;
            quit();
        });
    }

    /// The app is quitting and the daemon has stopped: starts the installer if one is pending. `Ok(true)` when it was
    /// started; `Ok(false)` when nothing is pending or it already was. A file that no longer matches its checksum is
    /// not run.
    pub fn install_on_quit(&self) -> Result<bool, String> {
        // Release-check mode has nothing to install (plan 0.7.U1).
        let Engine::Feed { deps, .. } = &self.inner.engine else {
            return Ok(false);
        };
        let (ready, force_run) = {
            let mut core = self.core();
            let pending = core.restart_requested
                || (matches!(core.state, UpdateState::Ready { .. }) && core.auto_install);
            let Some(ready) = core.ready.clone().filter(|_| pending && !core.launched) else {
                return Ok(false);
            };
            let force_run = core.restart_requested;
            core.restart_requested = false;
            (ready, force_run)
        };
        let Ok(held) = open_for_launch(&ready.path, &ready.sha512) else {
            let _ = std::fs::remove_file(&ready.path);
            self.core().auto_install = false;
            self.change(
                UpdateState::Error {
                    message: CHANGED_ON_DISK.into(),
                },
                true,
            );
            return Err(CHANGED_ON_DISK.into());
        };
        // electron-updater's arguments: `--updated` is how the new app knows to start in the tray, and `--force-run`
        // makes the silent installer start it again when the user chose Restart to update.
        let mut args = vec!["--updated", "/S"];
        if force_run {
            args.push("--force-run");
        }
        let launched = deps.launcher.launch(&ready.path, &args);
        drop(held); // only now: the installer has started, and may replace its own files
        launched?;
        self.core().launched = true;
        Ok(true)
    }

    /// The daemon wouldn't stop, so the update must not install: the app stays, and says so.
    pub fn shutdown_failed(&self) {
        // Release-check mode never has an installer pending; this path is feed-only (plan 0.7.U1).
        let Engine::Feed { .. } = &self.inner.engine else {
            return;
        };
        {
            let mut core = self.core();
            core.restart_requested = false;
            core.auto_install = false;
        }
        self.change(
            UpdateState::Error {
                message: SHUTDOWN_FAILURE.into(),
            },
            true,
        );
    }
}

#[cfg(test)]
mod tests;
