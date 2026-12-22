//! The desktop services M6 built, wired into the app (Phase 3 plan T6.1 to T6.4; `main.ts:119-189`, `389-437`, `684-716`):
//!
//! - **The tray** (T6.1). Closing the window hides it and the app keeps running; the first time, a toast says so. A left
//!   click on the icon shows the window; its menu has Show, Restart to update and Quit. Quit hides the window at once, then
//!   runs the graceful quit. Without a tray icon to bring the window back, closing quits instead.
//! - **Notifications** (T6.2). The daemon's `notify` events and its pending routine failures become toasts, except while
//!   the window is shown and focused; a routine failure is acknowledged only after the OS took its toast. A click shows the
//!   window and goes to the notice's chat or room.
//! - **Start at sign-in** (T6.3). Set once on the first packaged run (production only: `LoginItem` writes nothing for any
//!   other identity), and the switch in Settings, General.
//! - **The updater** (T6.4). Production only (`resolve_feed`): the first check after 60 s, then every 6 h. At quit it
//!   installs the ready update after the daemon has stopped, or, if the daemon had to be forced, doesn't: the window comes
//!   back and says so.
//!
//! WebView2, COM and the tray's window never touch GPUI state: each of them pushes a typed event into a channel that a
//! foreground task applies here. Win32 show and hide go out as `ShowWindowAsync`, which posts the change to the window's
//! own message loop instead of re-entering GPUI's window procedure.
//!
//! An e2e build (the test driver, e2e identity) swaps the real tray, toasts and registry for in-memory fakes the driver can
//! read, so a test never puts an icon in the owner's tray, a toast on their desktop or a value in their registry.
//!
//! On macOS (plan M1.6) the toasts are `UNUserNotificationCenter`'s (`MacNotifications`; a click shows the window and goes
//! to the notice's chat or room, as on Windows), the window is shown and hidden through GPUI (`activate_window`,
//! `App::activate`, `App::hide`), and there is no registry: the login item is off until M3 and its stand-in reads nothing.
//! A full-screen window closed with Keep running leaves full screen before the app hides; a Dock click meanwhile keeps it.
//! Every notification is shown off the UI thread: `MacNotifications` waits for the notification center's answers.

use std::cell::{Cell, RefCell};
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::mpsc::channel;
use std::sync::{Arc, OnceLock};

use client::Client;
use desktop_host::app_dirs::{AppDirs, DirsEnv};
use desktop_host::daemon_process::{DaemonError, QUIT_TIMEOUT, StopOutcome};
use desktop_host::device_settings::CloseBehavior;
use desktop_host::identity::{Identity, Kind};
use desktop_host::shell::login_item::{LoginItem, LoginItemConfig, LoginItemStatus};
#[cfg(target_os = "macos")]
use desktop_host::shell::notify::MacNotifications;
use desktop_host::shell::notify::{
    Acknowledge, Notifications, Notifier, ToastBackend, WindowState,
};
#[cfg(windows)]
use desktop_host::shell::notify::{WinRtToasts, register_aumid};
#[cfg(not(windows))]
use desktop_host::shell::registry::Hive;
use desktop_host::shell::registry::Registry;
#[cfg(windows)]
use desktop_host::shell::registry::Windows;
use desktop_host::shell::tray::{self, Tray, TrayConfig, TrayEvent};
use desktop_host::updater::{
    DaemonStop, Http, Inspector, InstallerLauncher, Policy, QuitHost, QuitOutcome,
    ReleaseCheckConfig, ReleaseHttp, ReleaseResponse, ReqwestHttp, ReqwestReleaseHttp, UpdateEnv,
    UpdateState, Updater, UpdaterConfig, UpdaterDeps, resolve_feed, resolve_release_check,
    run_quit, this_version,
};
use futures::FutureExt as _;
use futures::StreamExt as _;
use futures::channel::mpsc::unbounded;
use futures::future::{BoxFuture, Either};
use gpui::{AnyWindowHandle, App, AsyncApp, Global, Window};
use protocol::wire::{NotificationsAck, Notify, PendingNotification, method};
use url::Url;

use crate::app_controls::{AppControls, DesktopApp};
use crate::guard::{guarded, guarded_async};
use crate::hosts::AppHosts;
use crate::live::DaemonControl;
use crate::notices::{self, Notice};
#[cfg(windows)]
use crate::ui::browser::local::window_hwnd;
use crate::ui::shell::route::{Navigate as _, Route};

/// The tray's icon, the project's own 32 px mark.
const TRAY_ICON: &[u8] = include_bytes!("../../../design/tray-32.png");

// ---- the window ------------------------------------------------------------------------------------------------------

/// What a window needs to be shown or hidden from the tray.
#[cfg(windows)]
fn show_command(window: &Window, _cx: &mut App) {
    use windows::Win32::UI::WindowsAndMessaging::{IsIconic, SW_RESTORE, SW_SHOW, ShowWindowAsync};
    if let Some(hwnd) = window_hwnd(window) {
        // SAFETY: the app's own window handle; both calls only post a request to its message loop.
        unsafe {
            let _ = ShowWindowAsync(hwnd, SW_SHOW);
            if IsIconic(hwnd).as_bool() {
                let _ = ShowWindowAsync(hwnd, SW_RESTORE);
            }
        }
    }
    window.activate_window();
}

#[cfg(windows)]
fn hide_command(window: &Window, _cx: &mut App) {
    use windows::Win32::UI::WindowsAndMessaging::{SW_HIDE, ShowWindowAsync};
    if let Some(hwnd) = window_hwnd(window) {
        // SAFETY: the app's own window handle; this only posts a request to its message loop.
        unsafe {
            let _ = ShowWindowAsync(hwnd, SW_HIDE);
        }
    }
}

/// macOS: the app comes to the front (from another app, or from hidden) and the window takes the keyboard.
#[cfg(not(windows))]
fn show_command(window: &Window, cx: &mut App) {
    cx.activate(true);
    window.activate_window();
}

/// macOS: the app hides, as Cmd-H does; the Dock or a notification brings it back.
#[cfg(all(not(windows), not(test)))]
fn hide_command(_window: &Window, cx: &mut App) {
    cx.hide();
}

/// GPUI's `TestPlatform::hide` is `unimplemented!()`, so tests no-op the OS hide (`on_close_requested_with` injects a
/// recorder where a test checks that hiding ran).
#[cfg(all(not(windows), test))]
fn hide_command(_window: &Window, _cx: &mut App) {}

/// The registry, on Windows.
#[cfg(windows)]
fn system_registry() -> Arc<dyn Registry> {
    Arc::new(Windows)
}

/// macOS has no registry: what stands in reads nothing and writes nothing (the login item it would serve is off there
/// until the macOS plan's M3).
#[cfg(not(windows))]
fn system_registry() -> Arc<dyn Registry> {
    struct NoRegistry;
    impl Registry for NoRegistry {
        fn read_string(&self, _: Hive, _: &str, _: &str) -> Option<String> {
            None
        }
        fn read_binary(&self, _: Hive, _: &str, _: &str) -> Option<Vec<u8>> {
            None
        }
        fn write_string(&self, _: &str, _: &str, _: &str) -> Result<(), String> {
            Err("macOS has no registry".into())
        }
        fn delete_value(&self, _: &str, _: &str) -> Result<(), String> {
            Err("macOS has no registry".into())
        }
    }
    Arc::new(NoRegistry)
}

/// The OS's notifications, under this build's own id. A click sends its route to `clicks`.
#[cfg(windows)]
fn system_toasts(
    identity: &Identity,
    clicks: std::sync::mpsc::Sender<String>,
) -> Arc<dyn ToastBackend> {
    Arc::new(WinRtToasts::new(identity.app_id, clicks))
}

/// macOS: Notification Center, inside the app bundle (outside one, every notice is "off" and stays pending).
#[cfg(target_os = "macos")]
fn system_toasts(
    _identity: &Identity,
    clicks: std::sync::mpsc::Sender<String>,
) -> Arc<dyn ToastBackend> {
    Arc::new(MacNotifications::new(clicks))
}

/// Shows the window and gives it the keyboard (`showWindow`): a hidden one comes back, a minimized one is restored. Asked
/// from anywhere, even inside an update of the window itself, so it is done once that update has finished.
pub fn show_window(window: AnyWindowHandle, cx: &mut App) {
    forget_pending_hide(cx);
    cx.defer(move |cx| {
        guarded("show the window", || {
            let _ = window.update(cx, |_, window, cx| show_command(window, cx));
        });
    });
}

/// Hides the window; the app and its agents keep running. Deferred like `show_window`.
pub fn hide_window(window: AnyWindowHandle, cx: &mut App) {
    cx.defer(move |cx| {
        guarded("hide the window", || {
            let _ = window.update(cx, |_, window, cx| hide_command(window, cx));
        });
    });
}

/// What the window says of itself (shown, focused): the local hosts' facts, which the Logins gate reads too, or on a
/// remote-only Mac, which starts no local hosts (M1.7), the services' own. Kept up by `look_at_window`.
#[derive(Clone)]
enum Facts {
    Hosts(Arc<desktop_host::hosts::Hosts>),
    Own(Arc<desktop_host::hosts::WindowFacts>),
}

impl Facts {
    fn get(&self) -> &desktop_host::hosts::WindowFacts {
        match self {
            Facts::Hosts(hosts) => hosts.window(),
            Facts::Own(facts) => facts,
        }
    }
}

/// Whether a notice is already in front of the person: the window is shown and focused (`win.isVisible() && win.isFocused()`).
struct Up(Facts);

impl WindowState for Up {
    fn visible_and_focused(&self) -> bool {
        self.0.get().visible_and_focused()
    }
}

// ---- what the app holds ------------------------------------------------------------------------------------------------

/// The services of one run, for the UI thread: a global.
#[derive(Clone)]
pub struct Services {
    window: AnyWindowHandle,
    facts: Facts,
    /// Where the "still running" hint's marker is kept; `None` when the folders were refused (no hint is shown then).
    user_data: Option<PathBuf>,
    notifier: Arc<Notifier>,
    notifications: Arc<Notifications>,
    updater: Updater,
    login_item: Arc<LoginItem>,
    /// The tray, when this run has one. Without one nothing could bring a hidden window back.
    tray: Option<Arc<Tray>>,
    runtime: tokio::runtime::Handle,
    /// The connection the notices came in on: what acknowledges them.
    client: Rc<RefCell<Option<Arc<Client>>>>,
    #[cfg(any(test, feature = "test-driver"))]
    fakes: Option<Arc<fakes::Fakes>>,
}

impl Global for Services {}

/// How many agents of the active host wait on an approval from you: the number on a Mac's Dock icon. None while the
/// connection isn't up (a lost connection, a host being switched to), and none once the app is closing.
fn waiting_for_you(state: &crate::model::state::AppState, quitting: bool) -> usize {
    if quitting || state.connection != crate::model::state::Connection::Ready {
        return 0;
    }
    state
        .bots
        .iter()
        .filter(|bot| bot.state == protocol::model::BotState::Waiting)
        .count()
}

/// Writes the Dock badge: AppKit's on a Mac (nothing elsewhere, and nothing in a view test), or a test's own, and what
/// it last showed.
struct DockBadge {
    set: fn(usize),
    shown: usize,
}

impl Default for DockBadge {
    fn default() -> Self {
        fn nothing(_: usize) {}
        let set: fn(usize) = if cfg!(test) {
            nothing
        } else {
            desktop_host::shell::dock::set_badge
        };
        Self {
            set,
            // The Dock starts with no badge: nothing is written until a count first shows.
            shown: 0,
        }
    }
}

impl Global for DockBadge {}

/// Keeps the Dock badge at the number of agents waiting for you. The store calls it where a change of the state lands
/// (a hidden or minimized window draws nothing, so the badge can't wait for a frame), and a quit calls it too. It writes
/// the badge only when the number moved.
pub fn sync_dock_badge(cx: &mut App) {
    let count = waiting_for_you(crate::ui::store::state(cx), cx.has_global::<Quit>());
    let badge = cx.default_global::<DockBadge>();
    if badge.shown == count {
        return;
    }
    badge.shown = count;
    (badge.set)(count);
}

/// The app is closing: its clients and daemon are being stopped.
struct Quit {
    done: bool,
}

impl Global for Quit {}

/// Whether this run uses in-memory stand-ins for the tray, the toasts and the registry: an e2e build, or a unit test
/// that starts the services (never a real tray icon or toast on the test machine).
fn uses_fakes(identity: &Identity) -> bool {
    cfg!(any(test, feature = "test-driver")) && identity.kind == Kind::E2e
}

/// The start-at-sign-in setting of this run: allowed for an identity that has one, never for a run with its own
/// `TJOMMIE_USER_DATA`. It writes nothing until `sync` or `set` is called, and `LoginItem` refuses both for any other
/// identity, so a dev, e2e or update-test run never touches the registry.
fn login_item_for(
    identity: &Identity,
    user_data: &Path,
    own_user_data: Option<&str>,
    registry: Arc<dyn Registry>,
) -> std::io::Result<LoginItem> {
    let config = LoginItemConfig::for_this_run(identity, user_data, own_user_data)?;
    Ok(LoginItem::new(registry, config))
}

/// A stand-in for the updater's HTTP when there is no feed (nothing is ever fetched then).
struct NoFeed;

impl Http for NoFeed {
    fn get_text<'a>(&'a self, _: &'a Url, _: usize) -> BoxFuture<'a, Result<String, String>> {
        async { Err("This build has no update feed.".to_owned()) }.boxed()
    }

    fn download<'a>(
        &'a self,
        _: &'a Url,
        _: &'a Path,
        _: u64,
        _: desktop_host::updater::Progress<'a>,
    ) -> BoxFuture<'a, Result<(), String>> {
        async { Err("This build has no update feed.".to_owned()) }.boxed()
    }
}

/// The updater's HTTP client, made when its first request asks (on the updater's runtime) rather than while the window
/// opens: making it reads the system's proxy settings (M6 re-review Nit 3). One that can't be made fails each request.
struct LazyHttp {
    policy: Policy,
    client: OnceLock<Option<ReqwestHttp>>,
}

impl LazyHttp {
    fn client(&self) -> Result<&ReqwestHttp, String> {
        self.client
            .get_or_init(|| {
                ReqwestHttp::new(self.policy)
                    .inspect_err(|error| log::warn!("Updates can't be fetched: {error}"))
                    .ok()
            })
            .as_ref()
            .ok_or_else(|| "The update check could not start.".to_owned())
    }
}

impl Http for LazyHttp {
    fn get_text<'a>(
        &'a self,
        url: &'a Url,
        max_bytes: usize,
    ) -> BoxFuture<'a, Result<String, String>> {
        match self.client() {
            Ok(http) => http.get_text(url, max_bytes),
            Err(error) => async move { Err(error) }.boxed(),
        }
    }

    fn download<'a>(
        &'a self,
        url: &'a Url,
        destination: &'a Path,
        max_bytes: u64,
        progress: desktop_host::updater::Progress<'a>,
    ) -> BoxFuture<'a, Result<(), String>> {
        match self.client() {
            Ok(http) => http.download(url, destination, max_bytes, progress),
            Err(error) => async move { Err(error) }.boxed(),
        }
    }
}

/// An updater over `feed` (none: it checks nothing and says `UpdateState::Unsupported`), started.
fn build_updater(
    app_id: &str,
    feed: Option<Url>,
    download_root: PathBuf,
    http: Arc<dyn Http>,
    runtime: &tokio::runtime::Handle,
    quit: Arc<dyn Fn() + Send + Sync>,
) -> Updater {
    let updater = Updater::new(
        UpdaterConfig {
            app_id: app_id.to_owned(),
            current: this_version(),
            feed,
            download_root,
        },
        UpdaterDeps {
            http,
            inspector: platform_inspector(),
            launcher: platform_launcher(app_id),
            quit,
            before_restart: None,
        },
        runtime.clone(),
    );
    updater.start();
    updater
}

/// What checks a download is this app's: the installer's `AppId`.
#[cfg(not(target_os = "macos"))]
fn platform_inspector() -> Arc<dyn Inspector> {
    Arc::new(desktop_host::updater::VersionResource)
}

/// What checks a download is this app's: the zipped app's bundle id and version (plan M3 U2).
#[cfg(target_os = "macos")]
fn platform_inspector() -> Arc<dyn Inspector> {
    Arc::new(desktop_host::updater::mac_swap::BundleInspector)
}

/// What installs it: the installer, started detached.
#[cfg(not(target_os = "macos"))]
fn platform_launcher(_app_id: &str) -> Arc<dyn InstallerLauncher> {
    Arc::new(desktop_host::updater::DetachedLauncher)
}

/// What installs it: a swap of the `.app` in /Applications once the app has quit (plan M3 U2).
#[cfg(target_os = "macos")]
fn platform_launcher(app_id: &str) -> Arc<dyn InstallerLauncher> {
    Arc::new(desktop_host::updater::mac_swap::SwapLauncher::new(
        app_id,
        this_version(),
    ))
}

/// An updater with no feed: nothing is ever fetched or installed, and its quit is a plain one. What the quit asks when the
/// services did not start (it needs an updater to ask whether an update is waiting).
fn no_feed_updater(runtime: &tokio::runtime::Handle) -> Updater {
    build_updater(
        "",
        None,
        PathBuf::new(),
        Arc::new(NoFeed),
        runtime,
        Arc::new(|| {}),
    )
}

/// The Mac release check's HTTP client, made on the first request rather than while the window opens (as `LazyHttp`
/// does, M6 re-review Nit 3; plan 0.7.U1). One that can't be made fails each request.
struct LazyReleaseHttp {
    client: OnceLock<Option<ReqwestReleaseHttp>>,
}

impl LazyReleaseHttp {
    fn client(&self) -> Result<&ReqwestReleaseHttp, String> {
        self.client
            .get_or_init(|| {
                ReqwestReleaseHttp::new()
                    .inspect_err(|error| log::warn!("Updates can't be checked: {error}"))
                    .ok()
            })
            .as_ref()
            .ok_or_else(|| "The update check could not start.".to_owned())
    }
}

impl ReleaseHttp for LazyReleaseHttp {
    fn latest<'a>(
        &'a self,
        url: &'a Url,
        etag: Option<&'a str>,
    ) -> BoxFuture<'a, Result<ReleaseResponse, String>> {
        match self.client() {
            Ok(http) => http.latest(url, etag),
            Err(error) => async move { Err(error) }.boxed(),
        }
    }
}

/// Decides whether this run uses the Mac GitHub release check (plan 0.7.U1). `is_mac` is a parameter so tests pin the
/// OS instead of reading the runner's (plan §2 rule 8).
fn release_check_for(
    identity: &Identity,
    env: &UpdateEnv<'_>,
    is_mac: bool,
) -> Option<ReleaseCheckConfig> {
    if is_mac == cfg!(target_os = "macos") {
        return resolve_release_check(identity, env);
    }
    if !is_mac {
        return None;
    }
    let (api, prefix) = identity.release_api()?;
    if env.updates == Some("off") || env.user_data.is_some_and(|dir| !dir.is_empty()) {
        return None;
    }
    Some(ReleaseCheckConfig {
        current: this_version(),
        api_url: Url::parse(api).ok()?,
        download_prefix: prefix.to_owned(),
    })
}

/// This run's updater: on a Mac production run, the GitHub release-check updater (plan 0.7.U1); otherwise its feed is
/// the compiled-in one in a production build, a local one in an update test, and none otherwise
/// (`UpdateState::Unsupported` says so). `quit` asks the app to run its graceful quit (Restart to update). With no
/// folder to download to (`download_root`) it has no feed either.
fn updater_for(
    identity: &Identity,
    download_root: Option<&Path>,
    runtime: &tokio::runtime::Handle,
    quit: impl Fn() + Send + Sync + 'static,
) -> Updater {
    let updates = std::env::var("TJOMMIE_UPDATES").ok();
    let update_feed = std::env::var("TJOMMIE_UPDATE_FEED").ok();
    let user_data = std::env::var("TJOMMIE_USER_DATA").ok();
    let env = UpdateEnv {
        updates: updates.as_deref(),
        update_feed: update_feed.as_deref(),
        user_data: user_data.as_deref(),
    };
    updater_for_on(
        identity,
        download_root,
        &env,
        cfg!(target_os = "macos"),
        runtime,
        quit,
    )
}

fn updater_for_on(
    identity: &Identity,
    download_root: Option<&Path>,
    env: &UpdateEnv<'_>,
    is_mac: bool,
    runtime: &tokio::runtime::Handle,
    quit: impl Fn() + Send + Sync + 'static,
) -> Updater {
    let Some(download_root) = download_root else {
        log::warn!("Updates are off: there is no folder to download them to.");
        return build_updater(
            identity.app_id,
            None,
            PathBuf::new(),
            Arc::new(NoFeed),
            runtime,
            Arc::new(quit),
        );
    };
    let feed = resolve_feed(identity, env).unwrap_or_else(|error| {
        log::warn!("Updates are off: {error}");
        None
    });
    // A Mac build with a feed (plan M3 U1) downloads and installs; without one it only checks GitHub (plan 0.7.U1).
    if feed.is_none()
        && let Some(config) = release_check_for(identity, env, is_mac)
    {
        let http: Arc<dyn ReleaseHttp> = Arc::new(LazyReleaseHttp {
            client: OnceLock::new(),
        });
        let updater = Updater::release_check(config, http, runtime.clone());
        updater.start();
        return updater;
    }
    let http: Arc<dyn Http> = match feed.as_ref().map(Policy::for_feed) {
        Some(Ok(policy)) => Arc::new(LazyHttp {
            policy,
            client: OnceLock::new(),
        }),
        _ => Arc::new(NoFeed),
    };
    build_updater(
        identity.app_id,
        feed,
        download_root.to_path_buf(),
        http,
        runtime,
        Arc::new(quit),
    )
}

/// Builds the `Notifier` (plan 0.7.N1). On a Mac (`is_mac`), wires live `NotificationPrefs` from `device_file` (or
/// all-on when absent, as in tests without a settings file); on Windows, keeps `Notifier::new` unchanged.
/// `is_mac` is a parameter so tests pin it on every OS (plan §2 rule 8).
fn build_notifier(
    backend: Arc<dyn ToastBackend>,
    window: Arc<dyn WindowState>,
    device_file: Option<Arc<crate::live::LocalSettings>>,
    is_mac: bool,
) -> Notifier {
    let notifier = Notifier::new(backend, window);
    if is_mac && let Some(settings) = device_file {
        notifier.with_prefs(Arc::new(move || settings.read().notifications))
    } else {
        notifier
    }
}

/// A start-at-sign-in setting that is never allowed: it reads off and writes nothing. What stands in when its config can't
/// be made.
fn disallowed_login_item(identity: &Identity, registry: Arc<dyn Registry>) -> LoginItem {
    LoginItem::new(
        registry,
        LoginItemConfig {
            allowed: false,
            value_name: identity.app_id.into(),
            exe: PathBuf::new(),
            user_data: PathBuf::new(),
        },
    )
}

/// Starts the tray, the notifications, the start-at-sign-in setting and the updater, for the window just opened. A part
/// that can't start is logged and the app goes on without it, and without it the others and the quit still work: folders
/// that were refused leave the setting off, the updater without a feed and the hint unshown, but keep the tray and the
/// toasts. Nothing here waits on Windows, so the window opens at once: the tray's icon, the registry's writes and the
/// updater's HTTP client come in the background (M6 re-review Nit 3). Until Windows has taken the icon, closing the
/// window quits, as it does with no tray.
pub fn start(identity: &Identity, window: &mut Window, cx: &mut App) {
    // The Kiln theme (plan Track K, macOS only): the window takes the theme's backdrop before its first frame, and the
    // theme follows Reduce transparency and Increase contrast from now on.
    #[cfg(target_os = "macos")]
    {
        crate::ui::style::give_backdrop(window, cx);
        crate::ui::style::follow_less_transparency(cx);
    }
    // The local hosts (this PC's vault, browsers and clients) are optional: a remote-only Mac starts none, and still gets
    // its notifications, its updater and its quit.
    let facts = match cx.try_global::<AppHosts>() {
        Some(hosts) => Facts::Hosts(hosts.hosts.clone()),
        None => {
            let own = Arc::new(desktop_host::hosts::WindowFacts::default());
            own.show();
            own.set_visible(window.is_visible());
            own.set_focused(window.is_window_active());
            // `hosts::watch_window` hands the close button to the services only where there are local hosts; a
            // remote-only Mac has none, so its close comes here too (Truthsayer finding 1, plan 0.7.C1).
            // unguarded: guarded() wraps the whole body; `on_close_requested` answers its own panics (a Mac quits)
            window.on_window_should_close(cx, move |window, cx| {
                guarded("close the app", || on_close_requested(window, cx)).unwrap_or(true)
            });
            Facts::Own(own)
        }
    };
    let Some(runtime) = cx
        .try_global::<crate::live::Tokio>()
        .map(|tokio| tokio.0.clone())
    else {
        return;
    };
    let Some(root) = cx
        .try_global::<crate::live::DataRoot>()
        .map(|root| root.0.clone())
    else {
        return;
    };
    let own_user_data = std::env::var("TJOMMIE_USER_DATA").ok();
    let user_data_env = own_user_data.as_deref().map(Path::new);
    let roaming = std::env::var_os("APPDATA").map(PathBuf::from);
    let dirs = match AppDirs::resolve(
        identity,
        &root,
        &DirsEnv {
            user_data: user_data_env,
            roaming: roaming.as_deref(),
        },
    ) {
        Ok(dirs) => Some(dirs),
        Err(refused) => {
            log::warn!(
                "No start-at-sign-in setting, update downloads or still-running hint: a folder was refused ({refused:?})"
            );
            None
        }
    };
    let handle = window.window_handle();
    let fake = uses_fakes(identity);
    // Cmd-Q (macOS; `keymap::app_wide`): the graceful quit the tray's Quit runs.
    cx.on_action(|_: &crate::keymap::QuitApp, cx| {
        guarded("quit from the keyboard", || begin_quit(cx));
    });
    #[cfg(any(test, feature = "test-driver"))]
    let fakes = fake.then(|| Arc::new(fakes::Fakes::default()));

    // Start at sign-in.
    #[cfg(any(test, feature = "test-driver"))]
    let registry: Arc<dyn Registry> = match &fakes {
        Some(fakes) => fakes.registry.clone(),
        None => system_registry(),
    };
    #[cfg(not(any(test, feature = "test-driver")))]
    let registry: Arc<dyn Registry> = system_registry();
    let login_item = match dirs.as_ref().map(|dirs| {
        login_item_for(
            identity,
            &dirs.user_data,
            own_user_data.as_deref(),
            registry.clone(),
        )
    }) {
        Some(Ok(item)) => Arc::new(item),
        Some(Err(error)) => {
            log::warn!("No start-at-sign-in setting: {error}");
            Arc::new(disallowed_login_item(identity, registry.clone()))
        }
        None => Arc::new(disallowed_login_item(identity, registry.clone())),
    };

    // Toasts, under this build's own id: an installed build has its shortcut, a dev or e2e one registers it (below).
    let (clicks, clicked) = channel::<String>();
    #[cfg(any(test, feature = "test-driver"))]
    let backend: Arc<dyn ToastBackend> = match &fakes {
        Some(fakes) => fakes.toasts.clone(),
        None => system_toasts(identity, clicks),
    };
    #[cfg(not(any(test, feature = "test-driver")))]
    let backend: Arc<dyn ToastBackend> = system_toasts(identity, clicks);
    let notifier = Arc::new(build_notifier(
        backend,
        Arc::new(Up(facts.clone())),
        cx.try_global::<crate::live::DeviceFile>()
            .map(|file| Arc::clone(&file.0)),
        cfg!(target_os = "macos"),
    ));
    let notifications = Arc::new(Notifications::new(notifier.clone()));

    // What waits on the registry (start at sign-in, set once on the first packaged run, and the toasts' id) is written
    // off the UI thread, so the window opens without waiting for it (M6 re-review Nit 3). Each is logged if it fails.
    let syncing = login_item.clone();
    #[cfg(windows)]
    let (toasts_id, this_run) = ((!fake).then(|| registry.clone()), *identity);
    runtime.spawn_blocking(move || {
        if let Err(error) = syncing.sync() {
            log::warn!("Could not set start at sign-in: {error}");
        }
        // Windows shows a toast only for an id it knows; a macOS bundle's id is its own.
        #[cfg(windows)]
        if let Some(registry) = toasts_id
            && let Err(error) = register_aumid(&*registry, &this_run)
        {
            log::warn!("The notification id was not registered: {error}");
        }
    });

    // The updater, and the quits it asks for.
    let (quit_asked, quit_requests) = unbounded::<()>();
    let updater = updater_for(
        identity,
        dirs.as_ref().map(|dirs| dirs.download_root.as_path()),
        &runtime,
        move || {
            let _ = quit_asked.unbounded_send(());
        },
    );

    // The tray.
    let (picked, tray_events) = channel::<TrayEvent>();
    let tray = if fake {
        None
    } else {
        match Tray::start(
            TrayConfig {
                tooltip: identity.product.to_owned(),
                icon_png: Some(TRAY_ICON),
            },
            picked,
        ) {
            Ok(tray) => Some(Arc::new(tray)),
            Err(error) => {
                log::warn!("No tray icon: {error}");
                None
            }
        }
    };
    if let Some(tray) = &tray {
        let showing = tray.clone();
        // unguarded: the updater's own listener, run on its thread, not a GPUI handler; it only tells the tray
        let _ = updater.on_state(move |state| showing.set_update_state(state.clone()));
    }

    let services = Services {
        window: handle,
        facts,
        user_data: dirs.map(|dirs| dirs.user_data),
        notifier,
        notifications,
        updater: updater.clone(),
        login_item,
        tray,
        runtime: runtime.clone(),
        client: Rc::default(),
        #[cfg(any(test, feature = "test-driver"))]
        fakes,
    };
    cx.set_global(AppControls(Arc::new(RealApp {
        login_item: services.login_item.clone(),
        updater: updater.clone(),
        runtime: runtime.clone(),
    })));
    cx.set_global(services);

    // What the tray, the toasts and the updater tell the app comes in through channels, and is applied here.
    let (state_changed, state_changes) = unbounded::<()>();
    // unguarded: the updater's own listener, run on its thread, not a GPUI handler; it only sends a signal
    let _ = updater.on_state(move |_| {
        let _ = state_changed.unbounded_send(());
    });
    pump(
        "follow the updater",
        state_changes,
        |(), cx| cx.refresh_windows(),
        cx,
    );
    pump(
        "quit when asked",
        quit_requests,
        |(), cx| begin_quit(cx),
        cx,
    );
    pump("follow the tray", forward(tray_events), tray_event, cx);
    pump(
        "follow the toasts",
        forward(clicked),
        |link, cx| clicked_toast(&link, cx),
        cx,
    );
    #[cfg(target_os = "macos")]
    follow_the_macs_dock(cx);
}

/// Moves what a std channel's receiver gets onto an async stream: a thread of its own waits, since the tray's and the
/// toasts' senders live on threads that must never touch GPUI.
fn forward<T: Send + 'static>(
    events: std::sync::mpsc::Receiver<T>,
) -> futures::channel::mpsc::UnboundedReceiver<T> {
    let (sender, receiver) = unbounded();
    // unguarded: a plain thread that only moves values from one channel to another
    std::thread::spawn(move || {
        while let Ok(event) = events.recv() {
            if sender.unbounded_send(event).is_err() {
                break;
            }
        }
    });
    receiver
}

/// Runs `apply` on the UI thread for each value that arrives, guarded.
fn pump<T: 'static>(
    what: &'static str,
    mut values: futures::channel::mpsc::UnboundedReceiver<T>,
    apply: impl Fn(T, &mut App) + Clone + 'static,
    cx: &mut App,
) {
    cx.spawn(async move |cx| {
        guarded_async(what, async move {
            while let Some(value) = values.next().await {
                let apply = apply.clone();
                cx.update(|cx| {
                    guarded(what, || apply(value, cx));
                });
            }
        })
        .await;
    })
    .detach();
}

// ---- the tray, closing and quitting --------------------------------------------------------------------------------------

fn services(cx: &App) -> Option<Services> {
    cx.try_global::<Services>().cloned()
}

/// What the tray's icon and menu ask for.
pub fn tray_event(event: TrayEvent, cx: &mut App) {
    let Some(services) = services(cx) else {
        return;
    };
    match event {
        TrayEvent::Show => show_window(services.window, cx),
        TrayEvent::Restart => services.updater.restart(),
        TrayEvent::DownloadUpdate => {
            if let UpdateState::Available { download_url, .. } = services.updater.state()
                && let Err(error) = desktop_host::links::open_external(&download_url)
            {
                log::warn!("The update's download did not open: {error}");
            }
        }
        TrayEvent::Quit => begin_quit(cx),
    }
}

/// Follows the Dock's clicks on an app that still has a window up, which GPUI does not pass on (`app::run`'s
/// `on_reopen` hears only the clicks on an app with none). `watch` is given what to call for each; a parameter, so a test
/// stands in for AppKit.
#[cfg(any(target_os = "macos", test))]
fn follow_dock_clicks(
    watch: impl FnOnce(Box<dyn Fn() + Send + Sync>) -> Result<(), String>,
    cx: &mut App,
) {
    let (clicked, clicks) = unbounded::<()>();
    // AppKit asks in the middle of its own event handling, so a click is only sent on here, and applied by the app.
    let watched = watch(Box::new(move || {
        let _ = clicked.unbounded_send(());
    }));
    if let Err(error) = watched {
        log::warn!(
            "A Dock click will not keep a closed window that is still leaving full screen: {error}"
        );
        return;
    }
    pump("follow the Dock", clicks, |(), cx| dock_clicked(cx), cx);
}

/// The Dock (or Finder, or Launchpad) asked for the app while a window of it was up. macOS brings the app forward itself;
/// the one thing left to do is for a closed window that is still leaving full screen: its hide is called off and it is
/// shown, as from the menu bar. With no hide waiting, nothing is done.
#[cfg(any(target_os = "macos", test))]
fn dock_clicked(cx: &mut App) {
    if !pending_hide(cx).is_some_and(|then_hide| then_hide.get()) {
        return;
    }
    if let Some(services) = services(cx) {
        log::info!("The Dock was clicked while a closed window was leaving full screen: it stays.");
        show_window(services.window, cx);
    }
}

/// Follows a Mac's Dock: through AppKit (`desktop_host::shell::reopen`), or in a test or e2e run through the fakes.
#[cfg(target_os = "macos")]
fn follow_the_macs_dock(cx: &mut App) {
    #[cfg(any(test, feature = "test-driver"))]
    if let Some(fakes) = services(cx).and_then(|services| services.fakes) {
        follow_dock_clicks(
            move |clicked| {
                let mut dock = fakes.dock.lock().map_err(|error| error.to_string())?;
                *dock = Some(clicked);
                Ok(())
            },
            cx,
        );
        return;
    }
    follow_dock_clicks(desktop_host::shell::reopen::watch, cx);
}

/// How often a window leaving full screen is looked at.
const FULL_SCREEN_POLL: std::time::Duration = std::time::Duration::from_millis(100);
/// How many looks (5 s) before it is taken that the window will not leave.
const FULL_SCREEN_POLLS: u32 = 50;
/// GPUI says when the window's full-screen style is gone, not when AppKit's animation has ended, so this passes between
/// that and the hide.
const FULL_SCREEN_SETTLE: std::time::Duration = std::time::Duration::from_secs(1);

/// A closed Mac window on its way out of full screen (plan 0.7.C1): whether to hide it once it is out. The task waiting
/// for that holds the only strong reference, so the wait is pending only while the task (before there is one, the call
/// starting it) is alive. Dropping that reference is the guard: it happens however the task ends, a panic included.
///
/// The hide is called off by `show_window` (the menu bar's Show, a notification, a second launch), by a Dock click (the
/// window is still up then, so it is `follow_dock_clicks` that hears it, not GPUI's `on_reopen`) and by a quit starting.
struct LeavingFullScreen(std::rc::Weak<Cell<bool>>);

impl Global for LeavingFullScreen {}

/// Whether to hide, of the wait still alive; none when no window is on its way out of full screen.
fn pending_hide(cx: &App) -> Option<Rc<Cell<bool>>> {
    cx.try_global::<LeavingFullScreen>()
        .and_then(|leaving| leaving.0.upgrade())
}

/// A hide still waiting for full screen to be left is no longer wanted.
fn forget_pending_hide(cx: &mut App) {
    if let Some(then_hide) = pending_hide(cx) {
        then_hide.set(false);
    }
}

/// What closing the window should do (plan 0.7.C1).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum CloseAction {
    Hide,
    LeaveFullScreenThenHide,
    Quit,
}

/// Decides whether closing the window hides it or quits the app (plan 0.7.C1).
/// - On a Mac (`chrome_is_mac`), follows `CloseBehavior` (`KeepRunning` hides even if the menu bar icon failed,
///   because the Dock icon always reopens the app; `Quit` quits). A `full_screen` window leaves full screen before it
///   hides: hiding the app there may do nothing, or leave an empty black Space.
/// - On Windows, byte-identical to 0.7.0: hides when a tray icon can bring it back, quits without one, whatever
///   `choice` and `full_screen` say.
fn close_action(
    chrome_is_mac: bool,
    choice: CloseBehavior,
    has_tray: bool,
    full_screen: bool,
) -> CloseAction {
    if chrome_is_mac {
        match choice {
            CloseBehavior::KeepRunning if full_screen => CloseAction::LeaveFullScreenThenHide,
            CloseBehavior::KeepRunning => CloseAction::Hide,
            CloseBehavior::Quit => CloseAction::Quit,
        }
    } else if has_tray {
        CloseAction::Hide
    } else {
        CloseAction::Quit
    }
}

/// The window's close button (`window.on("close")`): on a Mac (plan 0.7.C1), follows `DeviceSettings::close_behavior`
/// (default `KeepRunning`, hiding the window and showing the one-time still-running notice); on Windows, with a tray
/// icon to bring it back it only hides, and without one it quits. The app's own graceful quit is what finally lets it
/// close.
pub fn on_close_requested(window: &mut Window, cx: &mut App) -> bool {
    answer_close(window, cx, |window, cx| {
        on_close_requested_with(window, cx, hide_command)
    })
}

/// The close hook's answer, even when `close` panics. On Windows that answer is "close". A Mac app whose window closes
/// runs on with nothing to bring one back, so there a panic quits it.
fn answer_close(
    window: &mut Window,
    cx: &mut App,
    close: impl FnOnce(&mut Window, &mut App) -> bool,
) -> bool {
    if let Some(answer) = guarded("close the app", || close(window, cx)) {
        return answer;
    }
    guarded("quit after the close failed", || {
        if crate::ui::shell::Chrome::of(cx) != crate::ui::shell::Chrome::Mac {
            return true;
        }
        // The graceful quit, unless the panic was inside one: that one will never finish.
        if !cx.has_global::<Quit>()
            && guarded("quit gracefully after the close failed", || begin_quit(cx)).is_some()
        {
            return false;
        }
        quit_now(cx, App::quit);
        true
    })
    .unwrap_or(true)
}

/// Asks the window to leave full screen and hides it once it has (plan 0.7.C1). GPUI's `toggle_fullscreen` only queues
/// AppKit's animated `toggleFullScreen:`, so the window is looked at until it is out. A window that stays in full screen
/// is left in view, and the next close tries again.
fn leave_full_screen_then_hide(
    window: &mut Window,
    cx: &mut App,
    toggle: fn(&Window),
    is_full_screen: fn(&Window) -> bool,
    hide: impl FnOnce(&Window, &mut App) + 'static,
) {
    // Before the toggle: should anything from here on panic, this drops and nothing stays pending.
    let then_hide = Rc::new(Cell::new(true));
    cx.set_global(LeavingFullScreen(Rc::downgrade(&then_hide)));
    toggle(window);
    let handle = window.window_handle();
    cx.spawn(async move |cx| {
        guarded_async("hide after leaving full screen", async move {
            for _ in 0..FULL_SCREEN_POLLS {
                cx.background_executor().timer(FULL_SCREEN_POLL).await;
                let full_screen =
                    cx.update(|cx| handle.update(cx, |_, window, _| is_full_screen(window)));
                if !matches!(full_screen, Ok(true)) {
                    cx.background_executor().timer(FULL_SCREEN_SETTLE).await;
                    break;
                }
            }
            cx.update(|cx| {
                // The wait is over before the hide.
                let wanted = then_hide.get();
                drop(then_hide);
                if !wanted || cx.has_global::<Quit>() {
                    return;
                }
                let _ = handle.update(cx, |_, window, cx| {
                    if is_full_screen(window) {
                        log::warn!("The window did not leave full screen, so it was not hidden.");
                    } else {
                        hide(window, cx);
                    }
                });
            });
        })
        .await;
    })
    .detach();
}

fn on_close_requested_with(
    window: &mut Window,
    cx: &mut App,
    hide: impl FnOnce(&Window, &mut App) + 'static,
) -> bool {
    if let Some(quit) = cx.try_global::<Quit>() {
        return quit.done;
    }
    let Some(services) = services(cx) else {
        // The services did not start: nothing can bring a hidden window back, so the window stays up and the app quits
        // gracefully, as it did before the tray. (`begin_quit` quits at once where there is nothing to stop.)
        begin_quit(cx);
        return false;
    };
    let chrome_is_mac = crate::ui::shell::Chrome::of(cx) == crate::ui::shell::Chrome::Mac;
    let choice = cx
        .try_global::<crate::live::DeviceFile>()
        .map(|file| file.0.read().close_behavior)
        .unwrap_or_default();
    let full_screen = chrome_is_mac && window.is_fullscreen();
    let action = close_action(chrome_is_mac, choice, services.has_tray(), full_screen);
    if action == CloseAction::Quit {
        begin_quit(cx);
        return false;
    }
    // Already on its way out of full screen for an earlier close, which showed the notice: that one's wait hides it.
    if let Some(then_hide) = pending_hide(cx) {
        then_hide.set(true);
        return false;
    }
    // The window is being updated now (this is its close hook), so it is hidden through the handle we were given.
    if action == CloseAction::LeaveFullScreenThenHide {
        leave_full_screen_then_hide(
            window,
            cx,
            Window::toggle_fullscreen,
            Window::is_fullscreen,
            hide,
        );
    } else {
        hide(window, cx);
    }
    // The marker's write and the toast are OS calls the close hook (inside the window's WM_CLOSE and its update) must not
    // make, and showing a toast can wait (macOS waits on the notification center), so both run off the UI thread.
    if let Some(user_data) = services.user_data.clone() {
        let notifier = services.notifier.clone();
        services.runtime.spawn_blocking(move || {
            guarded("show the still-running hint", || {
                tray::hint_once(&user_data, |title, body| notifier.show_plain(title, body));
            });
        });
    }
    false
}

impl Services {
    fn has_tray(&self) -> bool {
        #[cfg(any(test, feature = "test-driver"))]
        if self.fakes.is_some() {
            return true;
        }
        can_hide(self.tray.as_ref().map(|tray| tray.icon_state()))
    }
}

/// Whether a closed window may hide rather than quit: its tray icon is there, or still on its way (Explorer can take
/// seconds to take one, and closing meanwhile must not quit; M7 review m2); not when Windows refused it or there is no
/// tray. An icon refused after the window hid leaves a second launch to show it.
fn can_hide(icon: Option<tray::IconState>) -> bool {
    matches!(
        icon,
        Some(tray::IconState::Pending | tray::IconState::Added)
    )
}

/// How the daemon's stop reads to the quit (`stopDaemonBeforeQuit`'s "forced" or not). `Ok(None)` is that there was no daemon
/// to stop, which is a plain stop to `run_quit` but is not logged as one.
pub fn daemon_stop(
    outcome: Option<Result<StopOutcome, DaemonError>>,
) -> Result<Option<DaemonStop>, String> {
    match outcome {
        None => Ok(None),
        Some(Ok(StopOutcome::Stopped)) => Ok(Some(DaemonStop::Graceful)),
        Some(Ok(StopOutcome::Forced)) => Ok(Some(DaemonStop::Forced)),
        Some(Err(error)) => Err(error.to_string()),
    }
}

/// The app's side of `run_quit`.
struct AppQuit {
    cx: AsyncApp,
    hosts: AppHosts,
    stopper: Option<Arc<dyn DaemonControl>>,
    /// The window to bring back if the quit is given up; none without the services.
    window: Option<AnyWindowHandle>,
    /// An e2e run can hold the quit once the daemon has stopped, to look at the app while it is still alive.
    #[cfg(any(test, feature = "test-driver"))]
    held: Option<Arc<std::sync::atomic::AtomicBool>>,
}

impl QuitHost for AppQuit {
    async fn close_native(&self) {
        // The clients, the vault and the browsers go first, within the quit timeout.
        let timer = self.cx.background_executor().clone();
        let stop = self.hosts.control.stop(true);
        futures::pin_mut!(stop);
        // Which arm won is said: a quit that went on after the timeout is not one that stopped them.
        match futures::future::select(stop, timer.timer(QUIT_TIMEOUT)).await {
            Either::Left(_) => log::info!("The browser, Logins and worker clients stopped."),
            Either::Right(_) => log::warn!(
                "The browser, Logins and worker clients did not stop within {} s; the quit goes on.",
                QUIT_TIMEOUT.as_secs()
            ),
        }
    }

    async fn stop_daemon(&self) -> Result<DaemonStop, String> {
        let stopped = match &self.stopper {
            Some(stopper) => stopper.stop().await,
            None => Ok(None),
        };
        // A forced stop or one that could not be confirmed is warned about by `run_quit`.
        match &stopped {
            Ok(Some(DaemonStop::Graceful)) => log::info!("The daemon stopped when asked."),
            Ok(None) => log::info!("There was no daemon to stop."),
            Ok(Some(DaemonStop::Forced)) | Err(_) => {}
        }
        // Nothing to stop is a plain stop to the quit.
        stopped.map(|stop| stop.unwrap_or(DaemonStop::Graceful))
    }

    async fn close_native_host(&self) {
        // `close_native` stopped the clients already: there is no connection left to close.
        #[cfg(any(test, feature = "test-driver"))]
        if let Some(held) = &self.held {
            let timer = self.cx.background_executor().clone();
            while held.load(std::sync::atomic::Ordering::SeqCst) {
                timer.timer(std::time::Duration::from_millis(50)).await;
            }
        }
    }

    fn update_not_installed(&self, daemon_stopped: bool) {
        let (hosts, window) = (self.hosts.clone(), self.window);
        let restarting = daemon_stopped.then(|| self.stopper.clone()).flatten();
        self.cx.update(|cx| {
            hosts.hosts.cancel_quit();
            // The app runs on: the daemon may restart and its clients start again.
            hosts.control.resume();
            if let Some(window) = window {
                show_window(window, cx);
            }
            notices::raise(Notice::UpdateNotInstalled { daemon_stopped });
            // The service did not stop in time and is gone now: it starts again, and its clients with it.
            if let Some(stopper) = restarting {
                stopper.restart_daemon();
            }
        });
    }
}

/// Quits the app, gracefully: the window hides at once (the stop can take a while), the browser, Logins and worker clients
/// stop, the daemon stops, and only then does a ready update's installer start (`will-quit`). If an update was waiting
/// and the daemon had to be forced, nothing is installed: the window comes back, says so, and the daemon starts again.
pub fn begin_quit(cx: &mut App) {
    if cx.has_global::<Quit>() {
        return;
    }
    forget_pending_hide(cx);
    // The quit needs the clients' control, the daemon's owner and an updater to ask whether an update waits: not the services
    // as a whole. Without them (a part that failed to start) it still stops everything, with a no-feed updater; only a
    // view test with no hosts at all just quits.
    let services = services(cx);
    let hosts = cx.try_global::<AppHosts>().cloned();
    let updater = match &services {
        Some(services) => Some(services.updater.clone()),
        None => cx
            .try_global::<crate::live::Tokio>()
            .map(|tokio| no_feed_updater(&tokio.0)),
    };
    let (Some(hosts), Some(updater)) = (hosts, updater) else {
        // Nothing local to stop (a remote-only Mac, or a view test): the quit is done now, so the close hook agrees and
        // the menu bar icon goes with the app (Truthsayer finding 1, plan 0.7.C1).
        cx.set_global(Quit { done: true });
        sync_dock_badge(cx);
        quit_now(cx, App::quit);
        return;
    };
    cx.set_global(Quit { done: false });
    sync_dock_badge(cx);
    let window = services.as_ref().map(|services| services.window);
    if let Some(window) = window {
        hide_window(window, cx);
    }
    hosts.hosts.begin_quit();
    log::info!("Closing: the browser, Logins and worker clients stop, then the daemon.");
    let stopper = crate::live::stopper(cx);
    #[cfg(any(test, feature = "test-driver"))]
    let held = services
        .as_ref()
        .and_then(|services| services.fakes.as_ref())
        .map(|fakes| fakes.hold_quit.clone());
    cx.spawn(async move |cx| {
        guarded_async("finish the quit", async move {
            let for_host = cx.clone();
            let outcome = guarded_async("quit", async move {
                let host = AppQuit {
                    cx: for_host,
                    hosts,
                    stopper,
                    window,
                    #[cfg(any(test, feature = "test-driver"))]
                    held,
                };
                run_quit(&host, &updater).await
            })
            .await;
            cx.update(|cx| finish_quit(outcome, cx, App::quit));
        })
        .await;
    })
    .detach();
}

/// What the quit does once it is over: the app quits, or, when the quit was given up (an update that could not be installed),
/// goes on. `None` is a quit task that panicked part way: the window is already hidden and nothing else would let the app
/// quit, so it quits (the panic is in the crash log). `quit` is `App::quit`; a test passes its own.
fn finish_quit(outcome: Option<QuitOutcome>, cx: &mut App, quit: fn(&App)) {
    match outcome {
        Some(QuitOutcome::Aborted) => {
            cx.remove_global::<Quit>();
        }
        Some(QuitOutcome::Quit { installer_started }) => {
            log::info!(
                "Closed: the app quits now{}.",
                if installer_started {
                    ", and the update's installer started"
                } else {
                    ""
                }
            );
            quit_now(cx, quit);
        }
        None => {
            log::error!("The quit stopped part way; the app quits now.");
            quit_now(cx, quit);
        }
    }
}

fn quit_now(cx: &mut App, quit: fn(&App)) {
    // The close hook agrees to a window that closes as the app goes.
    if cx.has_global::<Quit>() {
        cx.global_mut::<Quit>().done = true;
    }
    // The tray's icon goes now: left to the drop it would linger in the notification area until the pointer passed over it
    // (the updater's listener holds the tray too, so removing the services would not drop it).
    if let Some(tray) = services(cx).and_then(|services| services.tray) {
        tray.remove();
    }
    quit(cx);
}

// ---- notifications -----------------------------------------------------------------------------------------------------

/// Where the connection the notices came in on is kept, for acknowledging them.
pub fn connected(client: Arc<Client>, cx: &mut App) {
    if let Some(services) = services(cx) {
        *services.client.borrow_mut() = Some(client);
    }
}

impl Services {
    /// Tells the notifier whether the window is up front, as it is now.
    fn look_at_window(&self, cx: &mut App) {
        let facts = self.facts.get();
        let pretend = self.pretended_focus();
        let _ = self.window.update(cx, |_, window, _| {
            facts.set_visible(window.is_visible());
            facts.set_focused(pretend.unwrap_or_else(|| window.is_window_active()));
        });
    }

    /// An e2e run decides for itself whether the window has the keyboard: the real answer depends on the desktop it runs on.
    #[cfg(any(test, feature = "test-driver"))]
    fn pretended_focus(&self) -> Option<bool> {
        self.fakes
            .as_ref()
            .map(|fakes| fakes.focused.load(std::sync::atomic::Ordering::SeqCst))
    }

    #[cfg(not(any(test, feature = "test-driver")))]
    fn pretended_focus(&self) -> Option<bool> {
        None
    }

    /// The daemon's acknowledgement of a routine failure, on the live connection.
    fn acknowledge(&self) -> Acknowledge {
        let (client, runtime) = (self.client.borrow().clone(), self.runtime.clone());
        Arc::new(move |run_id| {
            let (client, runtime) = (client.clone(), runtime.clone());
            async move {
                let Some(client) = client else {
                    return Err("Tjommie isn't connected right now.".to_owned());
                };
                // unguarded: a tokio task on the live runtime, not a GPUI handler; a panic in it ends that task alone
                let sent = runtime.spawn(async move {
                    client
                        .call::<method::NotificationsAck>(NotificationsAck { run_id })
                        .await
                        .map(drop)
                        .map_err(|error| error.to_string())
                });
                sent.await
                    .unwrap_or_else(|_| Err("The acknowledgement did not finish.".to_owned()))
            }
            .boxed()
        })
    }

    /// Shows `notice` as a toast (or not, while the window is up front) and acknowledges it once shown.
    fn deliver(&self, notice: Notify, acknowledge: Acknowledge, cx: &mut App) {
        self.look_at_window(cx);
        let notifications = self.notifications.clone();
        cx.spawn(async move |_| {
            guarded_async("show a notice", async move {
                if let Err(error) = notifications.deliver(notice, acknowledge).await {
                    log::warn!("A notice could not be acknowledged: {error}");
                }
            })
            .await;
        })
        .detach();
    }
}

/// Windows restarts a crashed app into the tray, where no window shows the in-app notice, so Windows says it too.
pub fn tell_of_a_restart_in_the_tray(cx: &mut App) {
    let Some(services) = services(cx) else {
        return;
    };
    // An OS call that can wait (macOS waits on the notification center): off the UI thread, so it never holds up the window
    // that is being built.
    let notifier = services.notifier.clone();
    services.runtime.spawn_blocking(move || {
        guarded("tell of the restart", || {
            notifier.show_opening(
                "Tjommie closed unexpectedly",
                "It restarted, and your agents were restarted too. It is waiting in the tray.",
            );
        });
    });
}

/// A live `notify` event from the daemon.
pub fn notify(notice: Notify, cx: &mut App) {
    if let Some(acknowledge) = services(cx).map(|services| services.acknowledge()) {
        notify_with(notice, acknowledge, cx);
    }
}

/// `notify`, acknowledged through `acknowledge`: a saved PC's notice on a device whose only connection is the live one
/// (a Mac, macOS plan M1.9), where the services have no daemon client of their own.
pub fn notify_with(notice: Notify, acknowledge: Acknowledge, cx: &mut App) {
    if let Some(services) = services(cx) {
        services.deliver(notice, acknowledge, cx);
    }
}

/// `notifications.pending`, fetched after subscribing: what the daemon still holds because nothing acknowledged it.
pub fn replay(pending: Vec<PendingNotification>, cx: &mut App) {
    if let Some(acknowledge) = services(cx).map(|services| services.acknowledge()) {
        replay_with(pending, acknowledge, cx);
    }
}

/// `replay`, acknowledged through `acknowledge` (as `notify_with`).
pub fn replay_with(pending: Vec<PendingNotification>, acknowledge: Acknowledge, cx: &mut App) {
    let Some(services) = services(cx) else {
        return;
    };
    services.look_at_window(cx);
    let notifications = services.notifications.clone();
    cx.spawn(async move |_| {
        guarded_async("show the pending notices", async move {
            if let Err(error) = notifications.replay(pending, &acknowledge).await {
                log::warn!("Notifications are off until the next start: {error}");
            }
        })
        .await;
    })
    .detach();
}

/// A click on a toast: the window comes up and goes where the notice says.
fn clicked_toast(link: &str, cx: &mut App) {
    let Some(services) = services(cx) else {
        return;
    };
    show_window(services.window, cx);
    if let Some(route) = Route::from_notification_link(link) {
        cx.navigate(route);
    }
}

// ---- Settings, General -------------------------------------------------------------------------------------------------

/// The real controls General shows: the login item and the updater.
struct RealApp {
    login_item: Arc<LoginItem>,
    updater: Updater,
    /// The runtime the updater was built on: its timers run there, and so does a check the person asks for.
    runtime: tokio::runtime::Handle,
}

impl DesktopApp for RealApp {
    fn login_item(&self) -> bool {
        self.login_item.get()
    }

    fn set_login_item(&self, on: bool) -> Result<(), String> {
        self.login_item.set(on)
    }

    fn login_item_status(&self) -> LoginItemStatus {
        self.login_item.status()
    }

    fn update_state(&self) -> UpdateState {
        self.updater.state()
    }

    fn check_for_updates(&self) {
        let updater = self.updater.clone();
        // On the updater's own runtime, not a throwaway one: a connection the check pools must outlive it, for the scheduled
        // checks that follow. `check_now` itself refuses a second check while one runs.
        // unguarded: a tokio task, off the UI thread, where a panic ends only that task
        self.runtime.spawn(async move {
            updater.check_now().await;
        });
    }

    fn restart_to_update(&self) {
        self.updater.restart();
    }
}

// ---- the e2e stand-ins and the test driver's reach into them -----------------------------------------------------------

/// In-memory stand-ins for the tray, the toasts and the registry, so an e2e run touches none of the owner's desktop.
#[cfg(any(test, feature = "test-driver"))]
mod fakes {
    use std::collections::HashMap;
    use std::sync::Mutex;
    use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

    use super::*;
    use desktop_host::shell::notify::{Toast, ToastError};
    use desktop_host::shell::registry::Hive;

    /// A toast backend that records what it was asked to show, and says "off" while notifications are disabled.
    pub struct FakeToasts {
        pub shown: Mutex<Vec<Toast>>,
        pub enabled: AtomicBool,
    }

    impl Default for FakeToasts {
        fn default() -> Self {
            FakeToasts {
                shown: Mutex::default(),
                enabled: AtomicBool::new(true),
            }
        }
    }

    impl ToastBackend for FakeToasts {
        fn show(&self, toast: &Toast) -> Result<(), ToastError> {
            if !self.enabled.load(Ordering::SeqCst) {
                return Err(ToastError::Disabled("Disabled".into()));
            }
            if let Ok(mut shown) = self.shown.lock() {
                shown.push(toast.clone());
            }
            Ok(())
        }
    }

    /// A registry in memory that counts what is written to it.
    #[derive(Default)]
    pub struct RecordingRegistry {
        values: Mutex<HashMap<(String, String), String>>,
        pub writes: AtomicUsize,
    }

    impl Registry for RecordingRegistry {
        fn read_string(&self, _: Hive, key: &str, name: &str) -> Option<String> {
            self.values
                .lock()
                .ok()?
                .get(&(key.to_owned(), name.to_owned()))
                .cloned()
        }

        fn read_binary(&self, _: Hive, _: &str, _: &str) -> Option<Vec<u8>> {
            None
        }

        fn write_string(&self, key: &str, name: &str, value: &str) -> Result<(), String> {
            self.writes.fetch_add(1, Ordering::SeqCst);
            if let Ok(mut values) = self.values.lock() {
                values.insert((key.to_owned(), name.to_owned()), value.to_owned());
            }
            Ok(())
        }

        fn delete_value(&self, key: &str, name: &str) -> Result<(), String> {
            self.writes.fetch_add(1, Ordering::SeqCst);
            if let Ok(mut values) = self.values.lock() {
                values.remove(&(key.to_owned(), name.to_owned()));
            }
            Ok(())
        }
    }

    #[derive(Default)]
    pub struct Fakes {
        pub toasts: Arc<FakeToasts>,
        pub registry: Arc<RecordingRegistry>,
        /// The run ids the fake acknowledgement was asked for, in order.
        pub acked: Mutex<Vec<String>>,
        /// Whether the window counts as having the keyboard (a toast is skipped while it is shown and focused).
        pub focused: AtomicBool,
        /// A quit waits, once the daemon has stopped, for this to be cleared (the app is alive to be looked at).
        pub hold_quit: Arc<AtomicBool>,
        /// What a Mac's services asked to be called with for a Dock click, where AppKit would be.
        #[cfg(target_os = "macos")]
        pub dock: Mutex<Option<Box<dyn Fn() + Send + Sync>>>,
    }
}

/// What the test driver reads of the services (`Request::Services`).
#[cfg(any(test, feature = "test-driver"))]
#[derive(Debug, Clone, Default, serde::Serialize, serde::Deserialize)]
pub struct ServicesSnapshot {
    /// The app's window is shown (not hidden to the tray).
    pub visible: bool,
    /// The toasts the fake notifier took, as `(title, body, link)`.
    pub toasts: Vec<(String, String, Option<String>)>,
    /// The run ids the fake acknowledgement was asked for.
    pub acked: Vec<String>,
    /// How many times the start-at-sign-in setting wrote to the (in-memory) registry.
    pub registry_writes: usize,
    pub login_item: bool,
}

/// What an e2e test asks of the services through the driver.
#[cfg(any(test, feature = "test-driver"))]
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub enum Poke {
    /// The tray's icon or menu: `show`, `restart` or `quit`.
    Tray(String),
    /// A notice as the daemon would send it: a routine failure with this run id.
    RoutineFailed { run_id: String },
    /// Notifications turned on or off in Windows (the fake notifier refuses toasts while off).
    Notifications(bool),
    /// The window has the keyboard, or doesn't (a toast is skipped, but acknowledged, while it is shown and focused).
    Focus(bool),
    /// Clicks the nth toast the fake notifier took.
    ClickToast(usize),
    /// Holds a quit once the daemon has stopped, while on: the app is alive with its daemon gone.
    HoldQuit(bool),
}

#[cfg(any(test, feature = "test-driver"))]
pub fn snapshot(window: &Window, cx: &App) -> ServicesSnapshot {
    use std::sync::atomic::Ordering;
    let Some(services) = cx.try_global::<Services>() else {
        return ServicesSnapshot::default();
    };
    let mut snapshot = ServicesSnapshot {
        visible: window.is_visible(),
        login_item: services.login_item.get(),
        ..ServicesSnapshot::default()
    };
    if let Some(fakes) = &services.fakes {
        snapshot.toasts = fakes
            .toasts
            .shown
            .lock()
            .map(|shown| {
                shown
                    .iter()
                    .map(|toast| (toast.title.clone(), toast.body.clone(), toast.route.clone()))
                    .collect()
            })
            .unwrap_or_default();
        snapshot.acked = fakes
            .acked
            .lock()
            .map(|acked| acked.clone())
            .unwrap_or_default();
        snapshot.registry_writes = fakes.registry.writes.load(Ordering::SeqCst);
    }
    snapshot
}

/// Applies a poke; `Err` says why it can't be.
#[cfg(any(test, feature = "test-driver"))]
pub fn poke(poke: Poke, cx: &mut App) -> Result<(), String> {
    use std::sync::atomic::Ordering;
    let services = services(cx).ok_or("the app has no services")?;
    let fakes = services.fakes.clone().ok_or("this run has no stand-ins")?;
    match poke {
        Poke::Tray(item) => {
            let event = match item.as_str() {
                "show" => TrayEvent::Show,
                "restart" => TrayEvent::Restart,
                "quit" => TrayEvent::Quit,
                other => return Err(format!("no tray item {other:?}")),
            };
            tray_event(event, cx);
        }
        Poke::RoutineFailed { run_id } => {
            let notice = Notify::RoutineFailed {
                bot_id: "bot-1".into(),
                title: "Forge's routine failed".into(),
                body: "Morning check: the provider was down.".into(),
                routine_id: Some("routine-1".into()),
                run_id: Some(run_id),
            };
            // The acknowledgement is the fake's: it records the run id, so a test sees the order of toast and ack.
            let recorder = fakes.clone();
            let acknowledge: Acknowledge = Arc::new(move |run_id| {
                if let Ok(mut acked) = recorder.acked.lock() {
                    acked.push(run_id);
                }
                async { Ok(()) }.boxed()
            });
            services.deliver(notice, acknowledge, cx);
        }
        Poke::Notifications(on) => fakes.toasts.enabled.store(on, Ordering::SeqCst),
        Poke::HoldQuit(on) => fakes.hold_quit.store(on, Ordering::SeqCst),
        Poke::Focus(on) => {
            fakes.focused.store(on, Ordering::SeqCst);
            services.facts.get().set_focused(on);
        }
        Poke::ClickToast(index) => {
            let link = fakes
                .toasts
                .shown
                .lock()
                .ok()
                .and_then(|shown| shown.get(index).and_then(|toast| toast.route.clone()))
                .ok_or("no such toast")?;
            clicked_toast(&link, cx);
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    /// M7 review m2: a window closed while Windows is still taking the tray icon hides, as it does with the icon there;
    /// it quits only when Windows refused the icon, or there is no tray.
    #[test]
    fn a_window_hides_while_its_tray_icon_is_on_its_way_and_quits_without_one() {
        use desktop_host::shell::tray::IconState;
        assert!(super::can_hide(Some(IconState::Pending)));
        assert!(super::can_hide(Some(IconState::Added)));
        assert!(!super::can_hide(Some(IconState::Failed)));
        assert!(!super::can_hide(None));
    }

    use super::*;
    use crate::live::{DaemonOwner, Tokio};
    use desktop_host::daemon_process::DaemonError;
    use desktop_host::identity::{DEV, E2E, PRODUCTION, UPDATE_TEST};
    use desktop_host::shell::registry::Hive;
    use std::cell::Cell;
    use std::collections::HashMap;
    use std::sync::Mutex;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::time::Duration;

    /// A registry in memory that counts its writes.
    #[derive(Default)]
    struct Counting {
        values: Mutex<HashMap<(String, String), String>>,
        writes: AtomicUsize,
    }

    impl Registry for Counting {
        fn read_string(&self, _: Hive, key: &str, name: &str) -> Option<String> {
            self.values
                .lock()
                .ok()?
                .get(&(key.to_owned(), name.to_owned()))
                .cloned()
        }

        fn read_binary(&self, _: Hive, _: &str, _: &str) -> Option<Vec<u8>> {
            None
        }

        fn write_string(&self, key: &str, name: &str, value: &str) -> Result<(), String> {
            self.writes.fetch_add(1, Ordering::SeqCst);
            if let Ok(mut values) = self.values.lock() {
                values.insert((key.to_owned(), name.to_owned()), value.to_owned());
            }
            Ok(())
        }

        fn delete_value(&self, key: &str, name: &str) -> Result<(), String> {
            self.writes.fetch_add(1, Ordering::SeqCst);
            if let Ok(mut values) = self.values.lock() {
                values.remove(&(key.to_owned(), name.to_owned()));
            }
            Ok(())
        }
    }

    /// A daemon's owner that counts what the quit asks of it, and answers its stop as told (or panics, as a bug would).
    #[derive(Default)]
    struct Owner {
        stops: AtomicUsize,
        restarts: AtomicUsize,
        answer: Mutex<Option<DaemonStop>>,
        panics: std::sync::atomic::AtomicBool,
    }

    impl DaemonControl for Owner {
        fn stop(&self) -> BoxFuture<'static, Result<Option<DaemonStop>, String>> {
            self.stops.fetch_add(1, Ordering::SeqCst);
            if self.panics.load(Ordering::SeqCst) {
                panic!("a planted panic in the daemon's stop");
            }
            let answer = *self.answer.lock().unwrap();
            async move { Ok(answer) }.boxed()
        }

        fn restart_daemon(&self) {
            self.restarts.fetch_add(1, Ordering::SeqCst);
        }
    }

    /// A window with nothing in it, for a close hook to be asked about.
    struct Blank;

    impl gpui::Render for Blank {
        fn render(
            &mut self,
            _: &mut Window,
            _: &mut gpui::Context<Self>,
        ) -> impl gpui::IntoElement {
            gpui::div()
        }
    }

    /// Re-review M1: the quit does not depend on the services having started. With no `Services` (a folder refused, an exe
    /// path that cannot be read) closing the window used to be allowed with nothing stopped, and the process ran on with no
    /// window and no tray. It now runs the whole graceful quit, and the window stays up until it is done.
    #[gpui::test]
    fn closing_the_window_without_the_services_runs_the_graceful_quit(
        cx: &mut gpui::TestAppContext,
    ) {
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        let (app, orders, requests, root) =
            crate::hosts::testing::app_hosts(runtime.handle(), "m1");
        // Nothing serves the clients' stop, so it answers at once.
        drop((orders, requests));
        let owner = Arc::new(Owner::default());
        cx.update(|cx| {
            cx.set_global(app.clone());
            cx.set_global(Tokio(runtime.handle().clone()));
            cx.set_global(DaemonOwner(owner.clone()));
        });
        let window = cx.add_window(|_, _| Blank);
        let closed = window
            .update(cx, |_, window, cx| on_close_requested(window, cx))
            .unwrap();
        assert!(!closed, "the window closed with nothing stopped");
        cx.run_until_parked();
        assert_eq!(
            owner.stops.load(Ordering::SeqCst),
            1,
            "the daemon was not stopped"
        );
        assert!(app.control.quitting(), "the clients were not stopped");
        cx.update(|cx| {
            assert!(cx.global::<Quit>().done, "the quit did not finish");
        });
        let _ = std::fs::remove_dir_all(root);
    }

    /// The app with its hosts, the runtime handle and a daemon owner, but no services: what the quit needs and no more.
    fn quitting_app(
        cx: &mut gpui::TestAppContext,
        runtime: &tokio::runtime::Runtime,
        name: &str,
        owner: &Arc<Owner>,
    ) -> (AppHosts, PathBuf) {
        let (app, orders, requests, root) =
            crate::hosts::testing::app_hosts(runtime.handle(), name);
        // Nothing serves the clients' stop, so it answers at once.
        drop((orders, requests));
        cx.update(|cx| {
            cx.set_global(app.clone());
            cx.set_global(Tokio(runtime.handle().clone()));
            cx.set_global(DaemonOwner(owner.clone()));
        });
        (app, root)
    }

    /// Re-review M3: a panic inside the quit task (the quit's own bug, or a dropped app) used to leave `Quit` set with the
    /// window hidden and nothing able to quit the app. The panic is caught and the app quits.
    #[gpui::test]
    fn a_quit_that_panics_part_way_still_quits_the_app(cx: &mut gpui::TestAppContext) {
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        let owner = Arc::new(Owner::default());
        owner.panics.store(true, Ordering::SeqCst);
        let (_app, root) = quitting_app(cx, &runtime, "m3", &owner);
        cx.update(begin_quit);
        cx.run_until_parked();
        assert_eq!(
            owner.stops.load(Ordering::SeqCst),
            1,
            "the stop was not reached"
        );
        cx.update(|cx| {
            assert!(
                cx.global::<Quit>().done,
                "the quit task panicked and nothing finished the quit"
            );
        });
        let _ = std::fs::remove_dir_all(root);
    }

    /// Re-review M7: the app's half of the aborted quit. An update was ready and the daemon had to be forced, so it is not
    /// installed: the clients and the daemon may start again, the quit is over (a second one works), and an unconfirmed stop
    /// does not restart a daemon that may still be running.
    #[gpui::test]
    fn an_update_that_was_not_installed_brings_the_app_back_and_a_second_quit_works(
        cx: &mut gpui::TestAppContext,
    ) {
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        let owner = Arc::new(Owner::default());
        *owner.answer.lock().unwrap() = Some(DaemonStop::Forced);
        let (app, root) = quitting_app(cx, &runtime, "m7", &owner);
        let host = AppQuit {
            cx: cx.to_async(),
            hosts: app.clone(),
            stopper: Some(owner.clone()),
            window: None,
            held: None,
        };
        // The quit began and stopped the clients; the daemon needed a forced stop, and an update was waiting.
        cx.update(|cx| cx.set_global(Quit { done: false }));
        app.control.begin_quit();
        app.hosts.begin_quit();

        // The service did not stop in time and is gone: it starts again, and the app is back.
        host.update_not_installed(true);
        cx.update(|cx| finish_quit(Some(QuitOutcome::Aborted), cx, |_| panic!("the app quit")));
        assert!(!app.control.quitting(), "the clients may not start again");
        assert_eq!(
            owner.restarts.load(Ordering::SeqCst),
            1,
            "the daemon was not restarted"
        );
        cx.update(|cx| assert!(!cx.has_global::<Quit>(), "the quit is still going"));

        // Its stop could not be confirmed: Tjommie must be restarted, and nothing is started under a daemon that may run.
        app.control.begin_quit();
        host.update_not_installed(false);
        assert!(!app.control.quitting());
        assert_eq!(
            owner.restarts.load(Ordering::SeqCst),
            1,
            "a daemon was started under one that may be running"
        );

        // A second quit proceeds.
        *owner.answer.lock().unwrap() = Some(DaemonStop::Graceful);
        cx.update(begin_quit);
        cx.run_until_parked();
        assert_eq!(owner.stops.load(Ordering::SeqCst), 1);
        cx.update(|cx| {
            assert!(
                cx.global::<Quit>().done,
                "the second quit did not go through"
            )
        });
        let _ = std::fs::remove_dir_all(root);
    }

    /// What asking a login item that may not write to change answers: nothing on Windows (a dev or test build stays
    /// silent), and on a Mac, where none may until the macOS plan's M3, the reason, for the person who asked.
    fn refused_change() -> Result<(), String> {
        if cfg!(windows) {
            Ok(())
        } else {
            Err(desktop_host::shell::login_item::MAC_NOT_YET.to_owned())
        }
    }

    /// Plan 0.7.C1: Cmd-Q (`QuitApp`) and the menu bar's Quit run `begin_quit`; on a remote-only Mac there is nothing
    /// local to stop, so the quit is done at once and the close hook then agrees (Truthsayer finding 1).
    #[gpui::test]
    fn a_quit_with_nothing_local_to_stop_is_done_at_once(cx: &mut gpui::TestAppContext) {
        assert!(
            cx.update(|cx| !cx.has_global::<AppHosts>()),
            "no local hosts here"
        );
        cx.update(begin_quit);
        assert_eq!(
            cx.update(|cx| cx.try_global::<Quit>().map(|quit| quit.done)),
            Some(true)
        );
        let window = cx.add_window(|_, _| Blank);
        let closes = window
            .update(cx, |_, window, cx| on_close_requested(window, cx))
            .unwrap();
        assert!(closes, "a window closing as the app quits is let go");
    }

    /// Review M1.6 I5 (`010997b`): without the local hosts, as on a remote-only Mac, the services still start (so the
    /// remote PC's notices are shown), with window facts of their own that follow the window: a notice is skipped while
    /// the window is in front and shown once it isn't. And (Track K review I2) the window takes the theme's backdrop as
    /// they start, before its first frame: the blur under Kiln's glass on a Mac; on Windows nothing is given. One test
    /// for both, since two runs of the real services start in one test process race each other's threads.
    #[gpui::test]
    fn the_services_start_without_the_local_hosts_and_follow_the_window(
        cx: &mut gpui::TestAppContext,
    ) {
        // The services start threads of their own, which wake the app's tasks, sometimes after the test has ended (it
        // then aborted under load): not a deterministic test.
        cx.executor().allow_parking();
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        let root = desktop_host::owner_safety::test_root().unwrap();
        cx.update(|cx| {
            cx.set_global(Tokio(runtime.handle().clone()));
            cx.set_global(crate::live::DataRoot(root.path().to_path_buf()));
            cx.set_global(crate::ui::style::Appearance {
                skin: desktop_host::device_settings::ThemeSkin::Kiln,
                ..crate::ui::style::Appearance::default()
            });
            cx.set_global(crate::ui::style::LessTransparency(false));
        });
        assert!(
            cx.update(|cx| !cx.has_global::<AppHosts>()),
            "no local hosts here"
        );
        let window = cx.add_window(|_, _| Blank);
        window
            .update(cx, |_, window, cx| start(&E2E, window, cx))
            .unwrap();
        let given = cx.update(|cx| {
            cx.try_global::<crate::ui::style::GivenBackdrop>()
                .map(|given| given.0)
        });
        let blur = cfg!(target_os = "macos").then_some(gpui::WindowBackgroundAppearance::Blurred);
        assert_eq!(
            given, blur,
            "a Mac's window, before its first frame; Windows' as it is"
        );
        let services = cx
            .update(|cx| cx.try_global::<Services>().cloned())
            .expect("the services start without the local hosts");
        assert!(
            matches!(services.facts, Facts::Own(_)),
            "the services' own facts"
        );
        let fakes = services.fakes.clone().expect("a test run's fakes");
        let notice = || Notify::Done {
            bot_id: "bot".into(),
            title: "Done".into(),
            body: "Finished".into(),
            room_id: None,
        };
        fakes.focused.store(true, Ordering::SeqCst);
        cx.update(|cx| services.look_at_window(cx));
        assert!(services.facts.get().visible_and_focused(), "in front");
        assert!(
            services.notifier.show_notice(&notice()),
            "skipped, but taken"
        );
        assert!(
            fakes.toasts.shown.lock().unwrap().is_empty(),
            "nothing shown while in front"
        );
        fakes.focused.store(false, Ordering::SeqCst);
        cx.update(|cx| services.look_at_window(cx));
        assert!(!services.facts.get().visible_and_focused(), "not in front");
        assert!(services.notifier.show_notice(&notice()));
        assert_eq!(
            fakes.toasts.shown.lock().unwrap().len(),
            1,
            "shown once not in front"
        );

        // Truthsayer finding 1 (plan 0.7.C1): with no local hosts (a remote-only Mac) the window's close still goes to
        // the services, and a quit with no hosts to stop finishes: the close hook then agrees. A Mac that chose Quit
        // quits; Windows' fakes have a tray, so its window only hides.
        let settings = Arc::new(crate::live::LocalSettings::load(root.path()));
        settings.update(|stored| {
            stored.close_behavior = desktop_host::device_settings::CloseBehavior::Quit;
        });
        cx.update(|cx| cx.set_global(crate::live::DeviceFile(settings)));
        let mut visual = gpui::VisualTestContext::from_window(window.into(), cx);
        assert!(!visual.simulate_close(), "the services answer the close");
        let quitting = cx.update(|cx| cx.try_global::<Quit>().map(|quit| quit.done));
        if cfg!(target_os = "macos") {
            assert_eq!(quitting, Some(true), "a Mac that chose Quit quits at once");
        } else {
            assert_eq!(quitting, None, "Windows hides to its tray");
        }
    }

    /// Re-review M1: where the folders were refused (or the exe path can't be read) the start-at-sign-in setting stands in as
    /// one that is never allowed, and the updater has no feed; neither writes or fetches anything.
    #[test]
    fn what_cannot_start_for_want_of_folders_is_off_and_does_nothing() {
        let registry = Arc::new(Counting::default());
        let item = disallowed_login_item(&PRODUCTION, registry.clone());
        item.sync().unwrap();
        assert_eq!(item.set(true), refused_change());
        assert!(!item.get());
        assert_eq!(registry.writes.load(Ordering::SeqCst), 0);

        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        let updater = updater_for(&PRODUCTION, None, runtime.handle(), || {});
        assert_eq!(updater.state(), UpdateState::Unsupported);
        assert_eq!(
            no_feed_updater(runtime.handle()).state(),
            UpdateState::Unsupported
        );
    }

    /// Re-review M4: "Check now" runs the check on the runtime the updater was built on. It used to run on a runtime of its
    /// own that was gone when it returned, taking the check's pooled connection with it. Here that shows as the check doing
    /// nothing until the updater's runtime runs.
    #[test]
    fn check_now_runs_on_the_runtime_the_updater_was_built_on() {
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        let feed = Url::parse("https://example.invalid/latest.yml").unwrap();
        let updater = build_updater(
            "app",
            Some(feed),
            PathBuf::new(),
            Arc::new(NoFeed),
            runtime.handle(),
            Arc::new(|| {}),
        );
        assert_eq!(updater.state(), UpdateState::Idle);
        let app = RealApp {
            login_item: Arc::new(disallowed_login_item(
                &PRODUCTION,
                Arc::new(Counting::default()),
            )),
            updater: updater.clone(),
            runtime: runtime.handle().clone(),
        };
        app.check_for_updates();
        std::thread::sleep(std::time::Duration::from_millis(300));
        assert_eq!(
            updater.state(),
            UpdateState::Idle,
            "the check ran somewhere other than the updater's runtime"
        );
        runtime.block_on(async { tokio::time::sleep(std::time::Duration::from_millis(300)).await });
        assert_ne!(updater.state(), UpdateState::Idle, "the check never ran");
    }

    /// A folder of its own for one test, removed after.
    struct Folder(PathBuf);

    impl Folder {
        fn new(name: &str) -> Folder {
            let path = std::env::temp_dir()
                .join(format!("tjommie-services-{name}-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&path);
            Folder(path)
        }
    }

    impl Drop for Folder {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    /// T6.3: a dev, e2e or update-test run never writes the login item, whatever it is asked.
    #[test]
    fn a_dev_e2e_or_update_test_run_never_writes_the_login_item() {
        for identity in [&DEV, &E2E, &UPDATE_TEST] {
            let folder = Folder::new(identity.name);
            let registry = Arc::new(Counting::default());
            let item = login_item_for(identity, &folder.0, None, registry.clone()).unwrap();
            item.sync().unwrap();
            assert_eq!(item.set(true), refused_change(), "{}", identity.name);
            assert_eq!(item.set(false), refused_change(), "{}", identity.name);
            assert!(!item.get(), "{}", identity.name);
            assert_eq!(
                registry.writes.load(Ordering::SeqCst),
                0,
                "{} wrote to the registry",
                identity.name
            );
            assert!(
                !folder.0.exists(),
                "{} left a marker or a folder",
                identity.name
            );
        }
    }

    /// macOS: production's first run writes no login item, leaves no marker and says nothing (no loop, no log, no nag);
    /// only turning it on in Settings answers, with the reason. Windows' first run is the test below.
    #[cfg(not(windows))]
    #[test]
    fn a_mac_first_run_leaves_start_at_login_alone_and_says_why_when_asked() {
        let folder = Folder::new("production-mac");
        let registry = Arc::new(Counting::default());
        let item = login_item_for(&PRODUCTION, &folder.0, None, registry.clone()).unwrap();
        item.sync().unwrap();
        item.sync().unwrap();
        assert!(!item.get());
        assert_eq!(item.set(true), refused_change());
        assert_eq!(registry.writes.load(Ordering::SeqCst), 0);
        assert!(!folder.0.exists(), "a marker or a folder was left");
    }

    /// T6.3: the first packaged run turns it on once, and a later choice is left alone.
    #[cfg(windows)]
    #[test]
    fn the_first_packaged_run_sets_start_at_sign_in_once() {
        let folder = Folder::new("production");
        let registry = Arc::new(Counting::default());
        let item = login_item_for(&PRODUCTION, &folder.0, None, registry.clone()).unwrap();
        item.sync().unwrap();
        assert_eq!(
            registry.writes.load(Ordering::SeqCst),
            2,
            "the entry, and the approval cleared"
        );
        assert!(item.get());
        // The person turned it off in Settings; the next start leaves that alone.
        item.set(false).unwrap();
        let writes = registry.writes.load(Ordering::SeqCst);
        item.sync().unwrap();
        assert_eq!(registry.writes.load(Ordering::SeqCst), writes);
        assert!(!item.get());
    }

    /// A run with its own user data (a smoke run beside a real install) never touches it either.
    #[test]
    fn a_run_with_its_own_user_data_never_writes_it() {
        let folder = Folder::new("smoke");
        let registry = Arc::new(Counting::default());
        let item = login_item_for(
            &PRODUCTION,
            &folder.0,
            Some("C:/Temp/own"),
            registry.clone(),
        )
        .unwrap();
        item.sync().unwrap();
        assert_eq!(registry.writes.load(Ordering::SeqCst), 0);
    }

    #[test]
    fn the_daemons_stop_reads_as_nothing_graceful_forced_or_unconfirmed() {
        // Nothing to stop is not a stop: the quit's log must not say a daemon stopped when none did.
        assert_eq!(daemon_stop(None), Ok(None));
        assert_eq!(
            daemon_stop(Some(Ok(StopOutcome::Stopped))),
            Ok(Some(DaemonStop::Graceful))
        );
        assert_eq!(
            daemon_stop(Some(Ok(StopOutcome::Forced))),
            Ok(Some(DaemonStop::Forced))
        );
        assert!(daemon_stop(Some(Err(DaemonError::StopTimedOut))).is_err());
    }

    /// Dev and e2e builds have no update feed, so there is nothing to check and the settings say so.
    #[test]
    fn a_dev_build_has_no_updater_feed() {
        let env = UpdateEnv::default();
        for identity in [&DEV, &E2E] {
            assert_eq!(resolve_feed(identity, &env), Ok(None), "{}", identity.name);
        }
    }

    /// Plan 0.7.C1: pure close decision across every `(chrome_is_mac, choice, has_tray, full_screen)` combination.
    /// Windows stays byte-identical to 0.7.0 (tray hides, no tray quits) whatever `choice` and `full_screen` say; a Mac
    /// follows `choice`, hides on `KeepRunning` even when the menu bar icon failed (the Dock reopens it), and leaves
    /// full screen before it hides.
    #[test]
    fn close_action_follows_mac_choice_and_keeps_windows_tray_rule() {
        for choice in [CloseBehavior::KeepRunning, CloseBehavior::Quit] {
            for full_screen in [true, false] {
                assert_eq!(
                    close_action(false, choice, true, full_screen),
                    CloseAction::Hide,
                    "Windows with tray hides regardless of {choice:?}, full_screen={full_screen}"
                );
                assert_eq!(
                    close_action(false, choice, false, full_screen),
                    CloseAction::Quit,
                    "Windows without tray quits regardless of {choice:?}, full_screen={full_screen}"
                );
            }
        }
        for has_tray in [true, false] {
            assert_eq!(
                close_action(true, CloseBehavior::KeepRunning, has_tray, false),
                CloseAction::Hide,
                "Mac KeepRunning, windowed, hides (has_tray={has_tray})"
            );
            assert_eq!(
                close_action(true, CloseBehavior::KeepRunning, has_tray, true),
                CloseAction::LeaveFullScreenThenHide,
                "Mac KeepRunning, full screen, leaves it before hiding (has_tray={has_tray})"
            );
            for full_screen in [true, false] {
                assert_eq!(
                    close_action(true, CloseBehavior::Quit, has_tray, full_screen),
                    CloseAction::Quit,
                    "Mac Quit quits (has_tray={has_tray}, full_screen={full_screen})"
                );
            }
        }
    }

    /// Plan 0.7.C1: on a Mac, closing without a settings file defaults to `KeepRunning` (hides and shows the hint
    /// once), a second close does not repeat the hint, and switching `DeviceFile` to `Quit` runs the graceful quit.
    #[gpui::test]
    fn on_close_requested_follows_mac_close_behavior_and_shows_hint_once(
        cx: &mut gpui::TestAppContext,
    ) {
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .max_blocking_threads(1)
            .build()
            .unwrap();
        let folder = Folder::new("close-mac");
        let user_data = folder.0.join("user-data");
        let settings = Arc::new(crate::live::LocalSettings::load(&folder.0));
        let owner = Arc::new(Owner::default());
        let (app, root) = quitting_app(cx, &runtime, "close-mac-hosts", &owner);
        let window = cx.add_window(|_, _| Blank);
        let handle = window
            .update(cx, |_, window, _| window.window_handle())
            .unwrap();
        let toasts = Arc::new(fakes::FakeToasts::default());
        let facts = Facts::Own(Arc::new(desktop_host::hosts::WindowFacts::default()));
        let notifier = Arc::new(Notifier::new(toasts.clone(), Arc::new(Up(facts.clone()))));
        let services = Services {
            window: handle,
            facts,
            user_data: Some(user_data),
            notifier: notifier.clone(),
            notifications: Arc::new(Notifications::new(notifier)),
            updater: no_feed_updater(runtime.handle()),
            login_item: Arc::new(disallowed_login_item(
                &PRODUCTION,
                Arc::new(Counting::default()),
            )),
            tray: None,
            runtime: runtime.handle().clone(),
            client: Rc::default(),
            fakes: None,
        };
        cx.update(|cx| {
            cx.set_global(crate::ui::shell::Chrome::Mac);
            cx.set_global(services);
        });

        // 1. No DeviceFile: defaults to KeepRunning, hides (even with no tray), shows the hint once.
        let hides = Rc::new(Cell::new(0));
        assert!(!close_counting(window, cx, &hides));
        assert_eq!(
            hides.get(),
            1,
            "no settings file defaults to KeepRunning and hides"
        );
        assert!(!cx.update(|cx| cx.has_global::<Quit>()));
        runtime.block_on(runtime.spawn_blocking(|| ())).unwrap();
        {
            let shown = toasts.shown.lock().unwrap();
            assert_eq!(shown.len(), 1, "first close shows the still-running hint");
            assert_eq!(shown[0].title, tray::HINT_TITLE);
            assert_eq!(shown[0].body, tray::HINT_BODY);
        }

        // 2. Second close with DeviceFile set to KeepRunning: hides again, no second hint.
        cx.update(|cx| cx.set_global(crate::live::DeviceFile(settings.clone())));
        assert!(!close_counting(window, cx, &hides));
        assert_eq!(
            hides.get(),
            2,
            "KeepRunning hides even without a menu bar icon"
        );
        assert!(!cx.update(|cx| cx.has_global::<Quit>()));
        runtime.block_on(runtime.spawn_blocking(|| ())).unwrap();
        assert_eq!(
            toasts.shown.lock().unwrap().len(),
            1,
            "second close must not repeat the hint"
        );

        // 3. Switching DeviceFile to Quit runs the graceful quit.
        settings
            .try_update(|s| s.close_behavior = CloseBehavior::Quit)
            .unwrap();
        assert!(!close_counting(window, cx, &hides));
        assert_eq!(
            hides.get(),
            2,
            "Quit does not take the keep-running hide path"
        );
        cx.run_until_parked();
        assert_eq!(owner.stops.load(Ordering::SeqCst), 1);
        assert!(app.control.quitting());
        cx.update(|cx| assert!(cx.global::<Quit>().done));
        let _ = std::fs::remove_dir_all(root);
    }

    /// Presses the close button, with a hide that only counts.
    fn close_counting(
        window: gpui::WindowHandle<Blank>,
        cx: &mut gpui::TestAppContext,
        hides: &Rc<Cell<usize>>,
    ) -> bool {
        let hides = hides.clone();
        window
            .update(cx, |_, window, cx| {
                on_close_requested_with(window, cx, move |_, _| hides.set(hides.get() + 1))
            })
            .unwrap()
    }

    /// The services, hosts and a window for a close: `chrome` pinned, no settings file (so `KeepRunning`).
    struct Closing {
        window: gpui::WindowHandle<Blank>,
        toasts: Arc<fakes::FakeToasts>,
        runtime: tokio::runtime::Runtime,
        owner: Arc<Owner>,
        app: AppHosts,
        root: PathBuf,
        _folder: Folder,
    }

    impl Drop for Closing {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.root);
        }
    }

    impl Closing {
        fn new(
            cx: &mut gpui::TestAppContext,
            name: &str,
            chrome: crate::ui::shell::Chrome,
        ) -> Self {
            let runtime = tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .max_blocking_threads(1)
                .build()
                .unwrap();
            let folder = Folder::new(name);
            let owner = Arc::new(Owner::default());
            let (app, root) = quitting_app(cx, &runtime, &format!("{name}-hosts"), &owner);
            let window = cx.add_window(|_, _| Blank);
            let handle = window
                .update(cx, |_, window, _| window.window_handle())
                .unwrap();
            let toasts = Arc::new(fakes::FakeToasts::default());
            let facts = Facts::Own(Arc::new(desktop_host::hosts::WindowFacts::default()));
            let notifier = Arc::new(Notifier::new(toasts.clone(), Arc::new(Up(facts.clone()))));
            let services = Services {
                window: handle,
                facts,
                user_data: Some(folder.0.join("user-data")),
                notifier: notifier.clone(),
                notifications: Arc::new(Notifications::new(notifier)),
                updater: no_feed_updater(runtime.handle()),
                login_item: Arc::new(disallowed_login_item(
                    &PRODUCTION,
                    Arc::new(Counting::default()),
                )),
                // Windows hides only to a tray: the fakes stand in for one.
                tray: None,
                runtime: runtime.handle().clone(),
                client: Rc::default(),
                fakes: (chrome != crate::ui::shell::Chrome::Mac)
                    .then(|| Arc::new(fakes::Fakes::default())),
            };
            cx.update(|cx| {
                cx.set_global(chrome);
                cx.set_global(services);
            });
            Closing {
                window,
                toasts,
                runtime,
                owner,
                app,
                root,
                _folder: folder,
            }
        }

        fn full_screen(&self, cx: &mut gpui::TestAppContext) -> bool {
            self.window
                .update(cx, |_, window, _| window.is_fullscreen())
                .unwrap()
        }

        /// The test window's full screen flips at once. A Mac's takes a while: flipping it back says "still on the way
        /// out", and flipping it again says "out".
        fn flip_full_screen(&self, cx: &mut gpui::TestAppContext) {
            self.window
                .update(cx, |_, window, _| window.toggle_fullscreen())
                .unwrap();
            cx.run_until_parked();
        }

        /// The hint is shown off the UI thread, on the one blocking thread: wait for it.
        fn hints(&self) -> usize {
            self.runtime
                .block_on(self.runtime.spawn_blocking(|| ()))
                .unwrap();
            self.toasts.shown.lock().unwrap().len()
        }
    }

    fn pass(cx: &mut gpui::TestAppContext, time: Duration) {
        cx.executor().advance_clock(time);
        cx.run_until_parked();
    }

    /// Longer than any wait for full screen to be left.
    const LONG: Duration = Duration::from_secs(30);

    /// Plan 0.7.C1: on a Mac, closing a full-screen window with Keep running leaves full screen and hides only once that
    /// is over. A second close meanwhile neither toggles full screen again nor hides early; the notice is shown once.
    #[gpui::test]
    fn a_full_screen_close_hides_only_once_full_screen_is_left(cx: &mut gpui::TestAppContext) {
        let it = Closing::new(cx, "full-screen", crate::ui::shell::Chrome::Mac);
        let hides = Rc::new(Cell::new(0));
        it.flip_full_screen(cx);

        assert!(!close_counting(it.window, cx, &hides));
        assert!(!it.full_screen(cx), "the close asks to leave full screen");
        assert_eq!(hides.get(), 0, "nothing hides on the close itself");
        // AppKit is still animating.
        it.flip_full_screen(cx);

        assert!(!close_counting(it.window, cx, &hides));
        assert!(
            it.full_screen(cx),
            "a second close toggled full screen again"
        );
        pass(cx, Duration::from_secs(1));
        assert_eq!(hides.get(), 0, "hidden while still full screen");

        // Out of full screen: a moment to settle, then the window hides.
        it.flip_full_screen(cx);
        pass(cx, FULL_SCREEN_POLL);
        assert_eq!(hides.get(), 0, "hidden with no moment to settle");
        assert!(!close_counting(it.window, cx, &hides));
        assert_eq!(hides.get(), 0, "a close while settling hid early");
        pass(cx, FULL_SCREEN_SETTLE);
        assert_eq!(hides.get(), 1);
        pass(cx, LONG);
        assert_eq!(hides.get(), 1, "it hides once");
        assert_eq!(it.hints(), 1, "the notice is shown once");
        assert!(!cx.update(|cx| cx.has_global::<Quit>()));

        // Windowed now: the next close hides at once.
        assert!(!close_counting(it.window, cx, &hides));
        assert_eq!(hides.get(), 2);
    }

    /// Plan 0.7.C1: a window `show_window` is asked for (the menu bar's Show, a notification, a second launch) while it is
    /// leaving full screen is not hidden afterwards; closing it once more is.
    #[gpui::test]
    fn a_window_shown_while_leaving_full_screen_is_not_hidden(cx: &mut gpui::TestAppContext) {
        let it = Closing::new(cx, "asked-again", crate::ui::shell::Chrome::Mac);
        let hides = Rc::new(Cell::new(0));
        it.flip_full_screen(cx);
        assert!(!close_counting(it.window, cx, &hides));
        it.flip_full_screen(cx);
        cx.update(|cx| show_window(it.window.into(), cx));
        cx.run_until_parked();
        it.flip_full_screen(cx);
        pass(cx, LONG);
        assert_eq!(hides.get(), 0, "the window shown was hidden");

        // Shown, then closed again, all while on the way out: the last word is the close.
        it.flip_full_screen(cx);
        assert!(!close_counting(it.window, cx, &hides));
        it.flip_full_screen(cx);
        cx.update(|cx| show_window(it.window.into(), cx));
        assert!(!close_counting(it.window, cx, &hides));
        assert!(it.full_screen(cx), "full screen was toggled again");
        it.flip_full_screen(cx);
        pass(cx, LONG);
        assert_eq!(hides.get(), 1);
    }

    /// Plan 0.7.C1: a quit while the window is leaving full screen runs as ever, and the waiting hide does nothing, even
    /// when that quit is given up (an update not installed) and the app comes back.
    #[gpui::test]
    fn a_quit_while_leaving_full_screen_drops_the_waiting_hide(cx: &mut gpui::TestAppContext) {
        let it = Closing::new(cx, "quit-leaving", crate::ui::shell::Chrome::Mac);
        let hides = Rc::new(Cell::new(0));
        it.flip_full_screen(cx);
        assert!(!close_counting(it.window, cx, &hides));
        it.flip_full_screen(cx);

        cx.update(begin_quit);
        cx.run_until_parked();
        assert_eq!(it.owner.stops.load(Ordering::SeqCst), 1);
        assert!(it.app.control.quitting());
        cx.update(|cx| {
            assert!(cx.global::<Quit>().done);
            // The quit given up.
            cx.remove_global::<Quit>();
        });
        it.flip_full_screen(cx);
        pass(cx, LONG);
        assert_eq!(hides.get(), 0, "the app that came back was hidden");
    }

    /// Plan 0.7.C1: a window that never leaves full screen (AppKit failed to) is left in view, and the next close tries
    /// again.
    #[gpui::test]
    fn a_window_stuck_in_full_screen_stays_and_the_next_close_tries_again(
        cx: &mut gpui::TestAppContext,
    ) {
        let it = Closing::new(cx, "stuck", crate::ui::shell::Chrome::Mac);
        let hides = Rc::new(Cell::new(0));
        it.flip_full_screen(cx);
        assert!(!close_counting(it.window, cx, &hides));
        it.flip_full_screen(cx);
        pass(cx, LONG);
        assert_eq!(hides.get(), 0, "a full-screen window was hidden");
        assert!(it.full_screen(cx));

        assert!(!close_counting(it.window, cx, &hides));
        assert!(!it.full_screen(cx), "the next close did not try again");
        pass(cx, LONG);
        assert_eq!(hides.get(), 1);
    }

    /// A wait that died with a panic leaves nothing pending: closing a full-screen window then tries again. A new window,
    /// since GPUI loses one whose update panics.
    fn the_next_close_tries_again(it: &Closing, cx: &mut gpui::TestAppContext) {
        let window = cx.add_window(|_, _| Blank);
        let full_screen = |cx: &mut gpui::TestAppContext| {
            window
                .update(cx, |_, window, _| window.is_fullscreen())
                .unwrap()
        };
        window
            .update(cx, |_, window, _| window.toggle_fullscreen())
            .unwrap();
        let hides = Rc::new(Cell::new(0));
        assert!(!close_counting(window, cx, &hides));
        assert!(!full_screen(cx), "the next close did not try again");
        pass(cx, LONG);
        assert_eq!(hides.get(), 1, "the next close did not hide");
        assert!(!cx.update(|cx| cx.has_global::<Quit>()));
        assert_eq!(it.owner.stops.load(Ordering::SeqCst), 0);
    }

    #[gpui::test]
    fn a_panic_while_asking_to_leave_full_screen_leaves_nothing_pending(
        cx: &mut gpui::TestAppContext,
    ) {
        let it = Closing::new(cx, "panic-toggle", crate::ui::shell::Chrome::Mac);
        let caught = it
            .window
            .update(cx, |_, window, cx| {
                guarded("a test's close", || {
                    leave_full_screen_then_hide(
                        window,
                        cx,
                        |_| panic!("a planted panic in the toggle"),
                        Window::is_fullscreen,
                        |_, _| {},
                    )
                })
                .is_none()
            })
            .unwrap();
        assert!(caught);
        the_next_close_tries_again(&it, cx);
    }

    #[gpui::test]
    fn a_panic_while_waiting_for_full_screen_to_be_left_leaves_nothing_pending(
        cx: &mut gpui::TestAppContext,
    ) {
        let it = Closing::new(cx, "panic-poll", crate::ui::shell::Chrome::Mac);
        it.window
            .update(cx, |_, window, cx| {
                leave_full_screen_then_hide(
                    window,
                    cx,
                    Window::toggle_fullscreen,
                    |_| panic!("a planted panic in a look at the window"),
                    |_, _| {},
                )
            })
            .unwrap();
        pass(cx, FULL_SCREEN_POLL);
        the_next_close_tries_again(&it, cx);
    }

    /// A Dock click, as `follow_dock_clicks` is told of it.
    type DockClick = Box<dyn Fn() + Send + Sync>;

    /// Follows the Dock through a stand-in for AppKit; what comes back clicks it.
    fn follow_a_dock(cx: &mut gpui::TestAppContext) -> DockClick {
        let mut asked = None;
        cx.update(|cx| {
            follow_dock_clicks(
                |clicked| {
                    asked = Some(clicked);
                    Ok(())
                },
                cx,
            )
        });
        cx.run_until_parked();
        asked.expect("the Dock's clicks are followed")
    }

    /// Puts another app in front of the window.
    fn leave_the_app(window: gpui::WindowHandle<Blank>, cx: &mut gpui::TestAppContext) {
        gpui::VisualTestContext::from_window(window.into(), cx).deactivate_window();
        assert!(!in_front(window, cx));
    }

    fn in_front(window: gpui::WindowHandle<Blank>, cx: &mut gpui::TestAppContext) -> bool {
        window
            .update(cx, |_, window, _| window.is_window_active())
            .unwrap()
    }

    /// 0.7.1 follow-up (plan 0.7.C1): a Dock click while a closed window is still leaving full screen calls the hide off
    /// and brings the window up, both while AppKit animates and while the window settles. A close after the click is the
    /// last word, as ever.
    #[gpui::test]
    fn a_dock_click_while_leaving_full_screen_keeps_the_window(cx: &mut gpui::TestAppContext) {
        let it = Closing::new(cx, "dock-leaving", crate::ui::shell::Chrome::Mac);
        let click = follow_a_dock(cx);
        let hides = Rc::new(Cell::new(0));

        // While AppKit is still animating.
        it.flip_full_screen(cx);
        assert!(!close_counting(it.window, cx, &hides));
        it.flip_full_screen(cx);
        leave_the_app(it.window, cx);
        click();
        cx.run_until_parked();
        assert!(in_front(it.window, cx), "the window was not brought up");
        it.flip_full_screen(cx);
        pass(cx, LONG);
        assert_eq!(
            hides.get(),
            0,
            "the window asked for in the Dock was hidden"
        );

        // Out of full screen, while it settles.
        it.flip_full_screen(cx);
        assert!(!close_counting(it.window, cx, &hides));
        cx.run_until_parked();
        pass(cx, FULL_SCREEN_POLL);
        assert_eq!(hides.get(), 0);
        click();
        cx.run_until_parked();
        pass(cx, LONG);
        assert_eq!(hides.get(), 0, "hidden after a Dock click while settling");

        // Clicked for, then closed again, all while on the way out: the close is the last word.
        it.flip_full_screen(cx);
        assert!(!close_counting(it.window, cx, &hides));
        it.flip_full_screen(cx);
        click();
        cx.run_until_parked();
        assert!(!close_counting(it.window, cx, &hides));
        it.flip_full_screen(cx);
        pass(cx, LONG);
        assert_eq!(hides.get(), 1, "the close after the click did not hide");
        assert!(!cx.update(|cx| cx.has_global::<Quit>()));
    }

    /// A Dock click with no hide waiting (a window that is simply up, or one whose wait is over) is macOS's own to answer:
    /// the app does nothing, so nothing is shown that was not asked of it, and a later close hides as ever.
    #[gpui::test]
    fn a_dock_click_with_no_hide_waiting_is_left_to_macos(cx: &mut gpui::TestAppContext) {
        let it = Closing::new(cx, "dock-idle", crate::ui::shell::Chrome::Mac);
        let click = follow_a_dock(cx);
        let hides = Rc::new(Cell::new(0));

        leave_the_app(it.window, cx);
        click();
        cx.run_until_parked();
        assert!(!in_front(it.window, cx), "acted on with nothing waiting");

        // A full-screen close whose wait has run its course: the window is hidden, and a click is no longer for it.
        it.flip_full_screen(cx);
        assert!(!close_counting(it.window, cx, &hides));
        pass(cx, LONG);
        assert_eq!(hides.get(), 1);
        leave_the_app(it.window, cx);
        click();
        cx.run_until_parked();
        assert!(!in_front(it.window, cx), "acted on after the wait was over");
    }

    /// The services follow the Dock from their start (a Mac's, where the fakes stand in for AppKit).
    #[cfg(target_os = "macos")]
    #[gpui::test]
    fn the_services_follow_the_dock_from_their_start(cx: &mut gpui::TestAppContext) {
        cx.executor().allow_parking();
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        let root = desktop_host::owner_safety::test_root().unwrap();
        cx.update(|cx| {
            cx.set_global(Tokio(runtime.handle().clone()));
            cx.set_global(crate::live::DataRoot(root.path().to_path_buf()));
            cx.set_global(crate::ui::style::Appearance::default());
            cx.set_global(crate::ui::style::LessTransparency(false));
            cx.set_global(crate::ui::shell::Chrome::Mac);
        });
        let window = cx.add_window(|_, _| Blank);
        window
            .update(cx, |_, window, cx| start(&E2E, window, cx))
            .unwrap();
        cx.run_until_parked();
        let fakes = cx
            .update(|cx| cx.global::<Services>().fakes.clone())
            .expect("a test run's fakes");
        let click = fakes
            .dock
            .lock()
            .unwrap()
            .take()
            .expect("the services follow the Dock");

        let hides = Rc::new(Cell::new(0));
        window
            .update(cx, |_, window, _| window.toggle_fullscreen())
            .unwrap();
        assert!(!close_counting(window, cx, &hides));
        click();
        cx.run_until_parked();
        pass(cx, LONG);
        assert_eq!(hides.get(), 0, "a Dock click did not call the hide off");
    }

    /// The pinned GPUI's own delegate class, which `desktop_host::shell::reopen` wraps: it answers a reopen itself, so
    /// it can be watched; and asked with a window up it only says yes, reading nothing of the app (`should_handle_reopen`),
    /// so it can be asked here with no app running.
    #[cfg(target_os = "macos")]
    #[test]
    fn the_pinned_gpuis_delegate_can_be_watched_for_a_reopen() {
        use objc2::rc::Retained;
        use objc2::runtime::{AnyClass, AnyObject, Bool};

        let class =
            AnyClass::get(c"GPUIApplicationDelegate").expect("GPUI registers its delegate class");
        // SAFETY: an NSResponder subclass, whose `new` is NSObject's.
        let delegate: Retained<AnyObject> = unsafe { objc2::msg_send![class, new] };
        let heard = Arc::new(AtomicUsize::new(0));
        let hearing = heard.clone();
        // SAFETY: GPUI declares the method with AppKit's signature.
        unsafe {
            desktop_host::shell::reopen::wrap(&delegate, move || {
                hearing.fetch_add(1, Ordering::SeqCst);
            })
        }
        .unwrap();
        let app: *mut AnyObject = std::ptr::null_mut();
        // SAFETY: AppKit's own question, with a window up (yes), where GPUI's implementation reads neither the app nor
        // the platform the delegate was never given.
        let answer: Bool = unsafe {
            objc2::msg_send![&*delegate, applicationShouldHandleReopen: app, hasVisibleWindows: Bool::YES]
        };
        assert!(answer.as_bool(), "GPUI's answer is AppKit's still");
        assert_eq!(heard.load(Ordering::SeqCst), 1);
    }

    /// Windows unchanged: a full-screen window with a tray hides at once and stays full screen.
    #[gpui::test]
    fn a_windows_close_ignores_full_screen(cx: &mut gpui::TestAppContext) {
        let it = Closing::new(cx, "windows-full-screen", crate::ui::shell::Chrome::Windows);
        let hides = Rc::new(Cell::new(0));
        it.flip_full_screen(cx);
        assert!(!close_counting(it.window, cx, &hides));
        assert_eq!(hides.get(), 1);
        assert!(it.full_screen(cx));
    }

    /// Plan 0.7.C1: on a Mac a close hook that panics quits the app (answering "close" would leave it running with no
    /// window and no way back), gracefully.
    #[gpui::test]
    fn a_panic_in_a_macs_close_hook_quits_the_app(cx: &mut gpui::TestAppContext) {
        let it = Closing::new(cx, "panic-mac", crate::ui::shell::Chrome::Mac);
        let closes = it
            .window
            .update(cx, |_, window, cx| {
                answer_close(window, cx, |_, _| {
                    panic!("a planted panic in the close hook")
                })
            })
            .unwrap();
        assert!(!closes, "the window closed before the app quit");
        cx.run_until_parked();
        assert_eq!(
            it.owner.stops.load(Ordering::SeqCst),
            1,
            "the daemon was not stopped"
        );
        cx.update(|cx| assert!(cx.global::<Quit>().done, "the app did not quit"));
    }

    /// A panic part way through the quit leaves nothing that would finish it: a Mac quits at once and the window goes.
    #[gpui::test]
    fn a_panic_part_way_through_a_macs_quit_quits_at_once(cx: &mut gpui::TestAppContext) {
        let it = Closing::new(cx, "panic-quit", crate::ui::shell::Chrome::Mac);
        let closes = it
            .window
            .update(cx, |_, window, cx| {
                answer_close(window, cx, |_, cx| {
                    cx.set_global(Quit { done: false });
                    panic!("a planted panic in the quit")
                })
            })
            .unwrap();
        assert!(closes);
        cx.update(|cx| assert!(cx.global::<Quit>().done, "the app did not quit"));
    }

    /// Windows unchanged: a panic in the close hook answers "close", and nothing else is done.
    #[gpui::test]
    fn a_panic_in_the_windows_close_hook_answers_close(cx: &mut gpui::TestAppContext) {
        let it = Closing::new(cx, "panic-windows", crate::ui::shell::Chrome::Windows);
        let closes = it
            .window
            .update(cx, |_, window, cx| {
                answer_close(window, cx, |_, _| {
                    panic!("a planted panic in the close hook")
                })
            })
            .unwrap();
        assert!(closes);
        cx.run_until_parked();
        assert_eq!(it.owner.stops.load(Ordering::SeqCst), 0);
        cx.update(|cx| assert!(!cx.has_global::<Quit>()));
    }

    /// Plan 0.7.N1: the Mac `Notifier` reads `LocalSettings::notifications` live on every notice; muting a kind via
    /// `try_update` suppresses the next notice of that kind while leaving other kinds on. Windows keeps all-on.
    #[test]
    fn mac_notifier_reads_settings_file_prefs_live() {
        struct Unfocused;
        impl WindowState for Unfocused {
            fn visible_and_focused(&self) -> bool {
                false
            }
        }

        let folder = Folder::new("notify-live");
        let settings = Arc::new(crate::live::LocalSettings::load(&folder.0));
        let mac_toasts = Arc::new(fakes::FakeToasts::default());
        let mac = build_notifier(
            mac_toasts.clone(),
            Arc::new(Unfocused),
            Some(settings.clone()),
            true,
        );
        let done = Notify::Done {
            bot_id: "bot".into(),
            title: "Done".into(),
            body: "Finished".into(),
            room_id: None,
        };
        let limit = Notify::Limit {
            bot_id: "bot".into(),
            title: "Limit".into(),
            body: "Reached".into(),
        };

        assert!(mac.show_notice(&done), "all on by default");
        assert_eq!(mac_toasts.shown.lock().unwrap().len(), 1);

        settings
            .try_update(|s| s.notifications.done = false)
            .unwrap();
        assert!(
            !mac.show_notice(&done),
            "muted kind is suppressed immediately without restarting"
        );
        assert_eq!(mac_toasts.shown.lock().unwrap().len(), 1);
        assert!(mac.show_notice(&limit), "unmuted kinds still show");
        assert_eq!(mac_toasts.shown.lock().unwrap().len(), 2);

        // Windows ignores Mac notification prefs (byte-identical to 0.7.0).
        let win_toasts = Arc::new(fakes::FakeToasts::default());
        let win = build_notifier(
            win_toasts.clone(),
            Arc::new(Unfocused),
            Some(settings),
            false,
        );
        assert!(win.show_notice(&done));
        assert_eq!(win_toasts.shown.lock().unwrap().len(), 1);

        // Without a DeviceFile (e.g. unit tests), Mac defaults to all on.
        let no_file_toasts = Arc::new(fakes::FakeToasts::default());
        let no_file = build_notifier(no_file_toasts.clone(), Arc::new(Unfocused), None, true);
        assert!(no_file.show_notice(&done));
        assert_eq!(no_file_toasts.shown.lock().unwrap().len(), 1);
    }

    /// Plan 0.7.L1: `DesktopApp::login_item_status` defaults to Enabled/Disabled, while `RealApp` overrides it to
    /// return the real `LoginItem::status()` (including `Unavailable` when disallowed).
    #[test]
    fn login_item_status_uses_default_for_plain_app_and_real_status_for_real_app() {
        struct Plain(bool);
        impl DesktopApp for Plain {
            fn login_item(&self) -> bool {
                self.0
            }
            fn set_login_item(&self, _: bool) -> Result<(), String> {
                Ok(())
            }
            fn update_state(&self) -> UpdateState {
                UpdateState::Idle
            }
            fn check_for_updates(&self) {}
            fn restart_to_update(&self) {}
        }
        assert_eq!(Plain(true).login_item_status(), LoginItemStatus::Enabled);
        assert_eq!(Plain(false).login_item_status(), LoginItemStatus::Disabled);

        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        let item = Arc::new(disallowed_login_item(
            &PRODUCTION,
            Arc::new(Counting::default()),
        ));
        let expected = item.status();
        assert!(
            matches!(expected, LoginItemStatus::Unavailable(_)),
            "disallowed login item reports Unavailable, not Disabled"
        );
        let app = RealApp {
            login_item: item,
            updater: no_feed_updater(runtime.handle()),
            runtime: runtime.handle().clone(),
        };
        assert_eq!(app.login_item_status(), expected);
    }

    /// Plan 0.7.U1 (and §2 rule 8): `updater_for` picks the GitHub release-check updater on a pinned "macOS
    /// production" input, and falls back to the feed path otherwise (never reading the runner's OS).
    #[test]
    fn updater_for_picks_release_check_on_pinned_mac_production_and_feed_otherwise() {
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        let folder = Folder::new("updater-mac");
        let env = UpdateEnv::default();

        // Pinned macOS + Production -> active release-check updater (Idle, not Unsupported).
        assert!(release_check_for(&PRODUCTION, &env, true).is_some());
        let mac_prod = updater_for_on(
            &PRODUCTION,
            Some(&folder.0),
            &env,
            true,
            runtime.handle(),
            || {},
        );
        assert_eq!(mac_prod.state(), UpdateState::Idle);
        mac_prod.stop();

        // Pinned macOS + non-production identities -> no release check, Unsupported.
        for identity in [&DEV, &E2E, &UPDATE_TEST] {
            assert!(
                release_check_for(identity, &env, true).is_none(),
                "{}",
                identity.name
            );
            let updater = updater_for_on(
                identity,
                Some(&folder.0),
                &env,
                true,
                runtime.handle(),
                || {},
            );
            assert_eq!(
                updater.state(),
                UpdateState::Unsupported,
                "{}",
                identity.name
            );
        }

        // Pinned macOS + Production with TJOMMIE_UPDATES=off or TJOMMIE_USER_DATA -> no release check.
        for disabled in [
            UpdateEnv {
                updates: Some("off"),
                ..UpdateEnv::default()
            },
            UpdateEnv {
                user_data: Some("/tmp/smoke"),
                ..UpdateEnv::default()
            },
        ] {
            assert!(release_check_for(&PRODUCTION, &disabled, true).is_none());
            let updater = updater_for_on(
                &PRODUCTION,
                Some(&folder.0),
                &disabled,
                true,
                runtime.handle(),
                || {},
            );
            assert_eq!(updater.state(), UpdateState::Unsupported);
        }

        // Pinned Windows (is_mac = false) never picks the Mac release check.
        assert!(release_check_for(&PRODUCTION, &env, false).is_none());
        let win_dev = updater_for_on(&DEV, Some(&folder.0), &env, false, runtime.handle(), || {});
        assert_eq!(win_dev.state(), UpdateState::Unsupported);
    }
}

/// The Dock badge follows the agents waiting for you (plan M3a B4), through a setter a test replaces.
#[cfg(test)]
mod dock_badge_tests {
    use std::cell::RefCell;

    use gpui::TestAppContext;
    use protocol::model::BotState;

    use super::*;
    use crate::model::state::Connection;
    use crate::model::testing::FakeRpc;
    use crate::ui::testing::{bot, state};

    thread_local! {
        static WRITES: RefCell<Vec<usize>> = const { RefCell::new(Vec::new()) };
    }

    fn record(count: usize) {
        WRITES.with(|writes| writes.borrow_mut().push(count));
    }

    fn written() -> Vec<usize> {
        WRITES.with(|writes| writes.borrow().clone())
    }

    fn app_with(cx: &mut TestAppContext, bots: Vec<(&str, BotState)>) {
        WRITES.with(|writes| writes.borrow_mut().clear());
        let bots = bots
            .into_iter()
            .map(|(id, state)| bot(id, id, state))
            .collect();
        cx.update(|cx| {
            let mut state = state(bots, vec![], vec![]);
            state.connection = Connection::Ready;
            crate::ui::store::fake(cx, state, FakeRpc::new());
            cx.set_global(DockBadge {
                set: record,
                shown: 0,
            });
        });
    }

    #[test]
    fn only_waiting_agents_of_a_connected_host_count() {
        let mut state = state(
            vec![
                bot("a", "A", BotState::Waiting),
                bot("b", "B", BotState::Idle),
                bot("c", "C", BotState::Waiting),
                bot("d", "D", BotState::Working),
            ],
            vec![],
            vec![],
        );
        state.connection = Connection::Ready;
        assert_eq!(waiting_for_you(&state, false), 2);
        assert_eq!(waiting_for_you(&state, true), 0, "none while quitting");
        for connection in [
            Connection::Connecting,
            Connection::Reconnecting,
            Connection::Removed,
            Connection::Update,
            Connection::Outside,
            Connection::Failed {
                reason: "no".into(),
            },
        ] {
            state.connection = connection.clone();
            assert_eq!(
                waiting_for_you(&state, false),
                0,
                "none while {connection:?}"
            );
        }
    }

    #[gpui::test]
    fn the_badge_follows_the_waiting_agents_and_clears_on_a_disconnect(cx: &mut TestAppContext) {
        app_with(cx, vec![("a", BotState::Waiting), ("b", BotState::Idle)]);
        cx.update(sync_dock_badge);
        assert_eq!(written(), [1]);
        // Nothing moved: nothing is written.
        cx.update(sync_dock_badge);
        assert_eq!(written(), [1]);
        // A second agent waits.
        cx.update(|cx| {
            crate::ui::store::update(cx, |state| {
                state.bots[1].state = BotState::Waiting;
                true
            });
        });
        assert_eq!(written(), [1, 2]);
        // The connection drops: the badge clears.
        cx.update(|cx| {
            crate::ui::store::update(cx, |state| {
                state.connection = Connection::Reconnecting;
                true
            });
        });
        assert_eq!(written(), [1, 2, 0]);
    }

    /// No window is drawn in these tests, as with the main window hidden or minimized: the state alone moves the badge.
    #[gpui::test]
    fn the_badge_follows_a_change_of_the_state_with_no_frame_drawn(cx: &mut TestAppContext) {
        app_with(cx, vec![("a", BotState::Idle)]);
        cx.update(|cx| {
            crate::ui::store::update(cx, |state| {
                state.bots[0].state = BotState::Waiting;
                true
            });
        });
        assert_eq!(written(), [1], "a change through update");
        // The live connection's copy landing (`mirror`).
        cx.update(|cx| {
            let mut next = crate::ui::store::snapshot(cx).as_ref().clone();
            next.bots[0].state = BotState::Idle;
            crate::ui::store::mirror(cx, 7, std::sync::Arc::new(next));
        });
        assert_eq!(written(), [1, 0], "a change through mirror");
    }

    #[gpui::test]
    fn a_quit_clears_the_badge(cx: &mut TestAppContext) {
        app_with(cx, vec![("a", BotState::Waiting)]);
        cx.update(sync_dock_badge);
        cx.update(|cx| {
            cx.set_global(Quit { done: false });
            sync_dock_badge(cx);
        });
        assert_eq!(written(), [1, 0]);
    }

    #[gpui::test]
    fn no_waiting_agents_writes_nothing(cx: &mut TestAppContext) {
        app_with(cx, vec![("a", BotState::Idle)]);
        cx.update(sync_dock_badge);
        assert!(written().is_empty(), "the Dock starts with no badge");
    }
}
