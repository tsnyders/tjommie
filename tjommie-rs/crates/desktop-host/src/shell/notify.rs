//! Toast notifications (T6.2; port of `notification-delivery.ts` and `main.ts:401-449`).
//!
//! Three layers, so the rules can be tested without a desktop:
//! - `Delivery` decides when a notice is shown and when the daemon is told it was (`notifications.ack`);
//! - `Notifier` skips a toast while the window is visible and focused, and says whether the OS took one; on a Mac it
//!   also applies live device notification prefs (plan 0.7.N1), so a locally muted routine failure is never acked;
//! - `WinRtToasts` is the real `ToastNotificationManager` behind the `ToastBackend` trait; on macOS (plan M1.3)
//!   `MacNotifications` is `UNUserNotificationCenter` behind the same trait.
//!
//! A routine failure stays pending in the daemon until it is acknowledged, and only an OS-backed `Show()` with
//! notifications enabled permits that: otherwise it is shown again on the next start.

use std::collections::{HashMap, HashSet};
use std::future::Future;
use std::sync::atomic::{AtomicU64, Ordering};
#[cfg(windows)]
use std::sync::mpsc::Sender;
use std::sync::{Arc, Mutex, PoisonError};

use crate::device_settings::NotificationPrefs;
use futures_util::future::{BoxFuture, FutureExt, Shared};
use protocol::wire::{Notify, PendingNotification};
#[cfg(windows)]
use windows::Data::Xml::Dom::XmlDocument;
#[cfg(windows)]
use windows::Foundation::TypedEventHandler;
#[cfg(windows)]
use windows::UI::Notifications::{
    NotificationSetting, ToastNotification, ToastNotificationManager, ToastNotifier,
};
#[cfg(windows)]
use windows::core::HSTRING;

#[cfg(windows)]
use super::registry::Registry;
#[cfg(windows)]
use crate::identity::{Identity, Kind};
#[cfg(target_os = "macos")]
pub use mac::MacNotifications;

/// macOS's answer to "may Tjommie show notifications?", for Settings → Notifications (plan 0.7.N1). `NotBundled`
/// covers every OS with no `UNUserNotificationCenter` and any process that is not an app bundle (a test binary or
/// `cargo run`), where the center has no settings to report. `Provisional` and `Ephemeral` read as `Authorized`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Authorization {
    Authorized,
    Denied,
    NotDetermined,
    NotBundled,
}

/// Reads this build's macOS notification permission for the settings readout (plan 0.7.N1). BLOCKS while the
/// notification center answers on its own queue, so the app must call it off the main thread (a spawned blocking
/// task), never from a GPUI handler on the UI thread. On other OSes, or outside an app bundle, it is `NotBundled`.
#[cfg(target_os = "macos")]
pub fn authorization_status() -> Authorization {
    mac::authorization_status()
}

/// Windows and other OSes have no `UNUserNotificationCenter` (plan 0.7.N1); the Mac-only settings UI never calls this.
#[cfg(not(target_os = "macos"))]
pub fn authorization_status() -> Authorization {
    Authorization::NotBundled
}

/// `encodeURIComponent`: everything but letters, digits and `-_.!~*'()` is percent-encoded as UTF-8.
fn encode_uri_component(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for byte in text.bytes() {
        if byte.is_ascii_alphanumeric() || b"-_.!~*'()".contains(&byte) {
            out.push(char::from(byte));
        } else {
            out.push_str(&format!("%{byte:02X}"));
        }
    }
    out
}

struct Parts<'a> {
    title: &'a str,
    body: &'a str,
    bot_id: &'a str,
    room_id: Option<&'a str>,
    run_id: Option<&'a str>,
}

fn parts(notice: &Notify) -> Parts<'_> {
    match notice {
        Notify::Approval {
            bot_id,
            title,
            body,
            ..
        }
        | Notify::Limit {
            bot_id,
            title,
            body,
        } => Parts {
            title,
            body,
            bot_id,
            room_id: None,
            run_id: None,
        },
        Notify::RoutineFailed {
            bot_id,
            title,
            body,
            run_id,
            ..
        } => Parts {
            title,
            body,
            bot_id,
            room_id: None,
            run_id: run_id.as_deref(),
        },
        Notify::Done {
            bot_id,
            title,
            body,
            room_id,
        }
        | Notify::Failed {
            bot_id,
            title,
            body,
            room_id,
        } => Parts {
            title,
            body,
            bot_id,
            room_id: room_id.as_deref(),
            run_id: None,
        },
    }
}

/// Where a click on the toast goes: the room, else the agent's chat (`notificationRoute`).
pub fn notification_route(notice: &Notify) -> String {
    let parts = parts(notice);
    match parts.room_id {
        Some(room) if !room.is_empty() => format!("/room/?id={}", encode_uri_component(room)),
        _ => format!("/chat/?bot={}", encode_uri_component(parts.bot_id)),
    }
}

/// A notice the daemon kept because nothing acknowledged it, as a live notice (`notifications.pending`).
pub fn notice_from_pending(pending: PendingNotification) -> Notify {
    match pending {
        PendingNotification::RoutineFailed {
            bot_id,
            routine_id,
            run_id,
            title,
            body,
        } => Notify::RoutineFailed {
            bot_id,
            title,
            body,
            routine_id: Some(routine_id),
            run_id: Some(run_id),
        },
    }
}

type DeliveryResult = Result<(), String>;
/// A delivery in flight, shared by everyone who asks for it, with the number that tells it from a later one.
type InFlight = (u64, Shared<BoxFuture<'static, DeliveryResult>>);

#[derive(Default)]
struct DeliveryState {
    /// Run ids already shown in this process, so a retried acknowledgement doesn't show the toast twice.
    shown: Mutex<HashSet<String>>,
    /// Deliveries in flight, keyed by run id: a live event and the startup replay of the same failure are one delivery.
    pending: Mutex<HashMap<String, InFlight>>,
    next: AtomicU64,
}

/// `notificationDelivery()`: retains delivery identities across notifier reconnects.
#[derive(Clone, Default)]
pub struct Delivery {
    state: Arc<DeliveryState>,
}

impl Delivery {
    /// Shows `notice` with `show` and, for a routine failure with a run id, acknowledges it with `acknowledge` once
    /// shown. `show` returning false (failed, unsupported, notifications off) leaves it pending. A failed
    /// acknowledgement is an error here and is retried by the next delivery without showing the toast again.
    pub async fn deliver<S, SF, A, AF>(
        &self,
        notice: Notify,
        show: S,
        acknowledge: A,
    ) -> Result<(), String>
    where
        S: FnOnce(Notify) -> SF + Send + 'static,
        SF: Future<Output = bool> + Send + 'static,
        A: FnOnce(String) -> AF + Send + 'static,
        AF: Future<Output = Result<(), String>> + Send + 'static,
    {
        let Some(run_id) = parts(&notice).run_id.map(str::to_owned) else {
            show(notice).await;
            return Ok(());
        };
        let (id, delivery) = {
            let mut pending = self
                .state
                .pending
                .lock()
                .unwrap_or_else(PoisonError::into_inner);
            if let Some((id, active)) = pending.get(&run_id) {
                (*id, active.clone())
            } else {
                let state = Arc::clone(&self.state);
                let key = run_id.clone();
                let future: BoxFuture<'static, DeliveryResult> = async move {
                    let already = state
                        .shown
                        .lock()
                        .unwrap_or_else(PoisonError::into_inner)
                        .contains(&key);
                    if !already {
                        if !show(notice).await {
                            return Ok(());
                        }
                        state
                            .shown
                            .lock()
                            .unwrap_or_else(PoisonError::into_inner)
                            .insert(key.clone());
                    }
                    acknowledge(key).await
                }
                .boxed();
                let shared = future.shared();
                let id = self.state.next.fetch_add(1, Ordering::SeqCst);
                pending.insert(run_id.clone(), (id, shared.clone()));
                (id, shared)
            }
        };
        let result = delivery.await;
        let mut pending = self
            .state
            .pending
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        if pending
            .get(&run_id)
            .is_some_and(|(current, _)| *current == id)
        {
            pending.remove(&run_id);
        }
        result
    }
}

/// One toast.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Toast {
    pub title: String,
    pub body: String,
    /// Where a click goes (`notification_route`); `None` for a toast that only informs.
    pub route: Option<String>,
    /// Whether the OS may play a sound (plan 0.7.N1). `WinRtToasts` ignores it, so Windows' XML is byte-identical;
    /// `MacNotifications` attaches the default sound only when this is set.
    pub sound: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ToastError {
    /// The user or policy turned notifications off for the app.
    Disabled(String),
    Failed(String),
}

pub trait ToastBackend: Send + Sync {
    /// Asks the OS to show the toast. `Ok` only when notifications are enabled and the OS accepted it.
    fn show(&self, toast: &Toast) -> Result<(), ToastError>;
}

/// Whether the app's own window is up front, in which case the notice is already in the app's history.
pub trait WindowState: Send + Sync {
    fn visible_and_focused(&self) -> bool;
}

/// Supplies the current device notification prefs on every notice (plan 0.7.N1). The app passes a closure that reads
/// this device's settings file, so a change in Settings applies to the next notice with no restart.
type Prefs = Arc<dyn Fn() -> NotificationPrefs + Send + Sync>;

pub struct Notifier {
    backend: Arc<dyn ToastBackend>,
    window: Arc<dyn WindowState>,
    /// All-on unless a Mac calls `with_prefs`; Windows and unconfigured builds keep the 0.7.0 behaviour unchanged.
    prefs: Prefs,
    /// Run ids of routine failures this session declined by local prefs (plan 0.7.N1). The daemon keeps an
    /// unacknowledged failure pending and replays it; remembering it here skips a replay silently, so there is no
    /// second banner, no acknowledgement, and no repeated log line.
    muted_runs: Mutex<HashSet<String>>,
}

/// Whether a notice may be a banner under the current prefs (plan 0.7.N1). The master switch gates everything, then
/// each of the five `Notify` kinds has its own switch. `Notify` has exactly these five variants, so no kind is left to
/// `enabled` alone.
fn notice_allowed(notice: &Notify, prefs: &NotificationPrefs) -> bool {
    if !prefs.enabled {
        return false;
    }
    match notice {
        Notify::Approval { .. } => prefs.approval,
        Notify::Limit { .. } => prefs.limit,
        Notify::RoutineFailed { .. } => prefs.routine_failed,
        Notify::Done { .. } => prefs.done,
        Notify::Failed { .. } => prefs.failed,
    }
}

impl Notifier {
    pub fn new(backend: Arc<dyn ToastBackend>, window: Arc<dyn WindowState>) -> Notifier {
        // No prefs: every notice is on and every toast carries a sound. This is exactly the Windows / 0.7.0 path.
        let prefs: Prefs = Arc::new(NotificationPrefs::default);
        Notifier {
            backend,
            window,
            prefs,
            muted_runs: Mutex::new(HashSet::new()),
        }
    }

    /// Live prefs for a Mac (plan 0.7.N1): `prefs` is called on every notice, so a change in Settings takes effect on
    /// the next one with no restart. Windows never calls this and keeps the all-on default, byte-for-byte unchanged.
    pub fn with_prefs(
        mut self,
        prefs: Arc<dyn Fn() -> NotificationPrefs + Send + Sync>,
    ) -> Notifier {
        self.prefs = prefs;
        self
    }

    /// `showNotice`: true when the notice may be acknowledged, because it was shown or didn't need to be. Local prefs
    /// (plan 0.7.N1) can suppress the banner and make this false: `Delivery` leaves a `show` that returned false
    /// pending and unacknowledged, so a Mac muting `routine_failed` never tells the PC the failure was seen (the PC
    /// and phone still get it).
    pub fn show_notice(&self, notice: &Notify) -> bool {
        let prefs = (self.prefs)();
        // A routine failure is the only notice with an acknowledgement identity (`run_id`). Check the muted-run memory
        // before the "window in front" early return, so a failure muted earlier is never acknowledged by a replay after
        // it is unmuted (plan 0.7.N1). Windows' prefs are all on, so it is unchanged.
        if let Notify::RoutineFailed {
            run_id: Some(run_id),
            ..
        } = notice
        {
            let mut muted = self
                .muted_runs
                .lock()
                .unwrap_or_else(PoisonError::into_inner);
            if muted.contains(run_id) {
                return false;
            }
            if !notice_allowed(notice, &prefs) {
                muted.insert(run_id.clone());
                return false;
            }
        } else if !notice_allowed(notice, &prefs) {
            return false;
        }
        // While the window is up front the notice is already in the app's history, so no banner, and an allowed notice
        // counts as seen, as before 0.7.N1.
        if self.window.visible_and_focused() {
            return true;
        }
        let parts = parts(notice);
        self.show(&Toast {
            title: parts.title.into(),
            body: parts.body.into(),
            route: Some(notification_route(notice)),
            sound: prefs.sound,
        })
    }

    /// A toast that only informs, such as the first-close "Tjommie is still running". True when the OS took it.
    /// Returns false without showing when the master `enabled` switch is off (plan 0.7.N1), and honours the live
    /// sound choice. Windows uses all-on prefs, so it is unchanged.
    pub fn show_plain(&self, title: &str, body: &str) -> bool {
        let prefs = (self.prefs)();
        if !prefs.enabled {
            return false;
        }
        self.show(&Toast {
            title: title.into(),
            body: body.into(),
            route: None,
            sound: prefs.sound,
        })
    }

    /// A toast that informs and, clicked, brings the window up: its route names no page, so the app only shows itself.
    /// Returns false without showing when the master `enabled` switch is off (plan 0.7.N1), and honours the live
    /// sound choice.
    pub fn show_opening(&self, title: &str, body: &str) -> bool {
        let prefs = (self.prefs)();
        if !prefs.enabled {
            return false;
        }
        self.show(&Toast {
            title: title.into(),
            body: body.into(),
            route: Some("/".into()),
            sound: prefs.sound,
        })
    }

    fn show(&self, toast: &Toast) -> bool {
        match self.backend.show(toast) {
            Ok(()) => true,
            Err(ToastError::Disabled(why)) => {
                log::info!("A notification was not shown because notifications are off: {why}");
                false
            }
            Err(ToastError::Failed(why)) => {
                log::warn!("A notification could not be shown: {why}");
                false
            }
        }
    }
}

/// How the app hands notices to the user: shown through a `Notifier`, acknowledged through the daemon.
pub type Acknowledge = Arc<dyn Fn(String) -> BoxFuture<'static, Result<(), String>> + Send + Sync>;

pub struct Notifications {
    delivery: Delivery,
    notifier: Arc<Notifier>,
}

impl Notifications {
    pub fn new(notifier: Arc<Notifier>) -> Notifications {
        Notifications {
            delivery: Delivery::default(),
            notifier,
        }
    }

    /// A live `notify` event. Showing it blocks (macOS waits for the notification center's answers), so it runs on a
    /// thread of its own and never on the executor that awaits this, which in the app is GPUI's UI thread.
    pub async fn deliver(&self, notice: Notify, acknowledge: Acknowledge) -> Result<(), String> {
        let notifier = Arc::clone(&self.notifier);
        self.delivery
            .deliver(
                notice,
                move |notice| async move {
                    let (shown, answer) = futures::channel::oneshot::channel();
                    let started = std::thread::Builder::new()
                        .name("notification".into())
                        .spawn(move || {
                            let _ = shown.send(notifier.show_notice(&notice));
                        })
                        .is_ok();
                    started && answer.await.unwrap_or(false)
                },
                move |run_id| acknowledge(run_id),
            )
            .await
    }

    /// `notifications.pending`, fetched after subscribing, so a failure that arrives during the fetch is one delivery.
    /// Stops at the first failure, as the TypeScript loop did: notifications then stay off until the next start.
    pub async fn replay(
        &self,
        pending: Vec<PendingNotification>,
        acknowledge: &Acknowledge,
    ) -> Result<(), String> {
        for notice in pending {
            self.deliver(notice_from_pending(notice), Arc::clone(acknowledge))
                .await?;
        }
        Ok(())
    }
}

/// XML text: the five markup characters escaped, and the control characters XML 1.0 can't hold dropped.
#[cfg(windows)]
fn xml_escape(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&apos;"),
            '\t' | '\n' | '\r' => out.push(c),
            c if (c as u32) < 0x20 || c == '\u{FFFE}' || c == '\u{FFFF}' => {}
            c => out.push(c),
        }
    }
    out
}

/// The toast's content. Titles and bodies come from agents and routines, so they are escaped, never trusted as markup.
#[cfg(windows)]
pub fn toast_xml(toast: &Toast) -> String {
    let launch = toast
        .route
        .as_ref()
        .map(|route| format!(" launch=\"{}\"", xml_escape(route)))
        .unwrap_or_default();
    format!(
        "<toast{launch}><visual><binding template=\"ToastGeneric\"><text>{}</text><text>{}</text></binding></visual></toast>",
        xml_escape(&toast.title),
        xml_escape(&toast.body)
    )
}

#[cfg(windows)]
const AUMID_KEY: &str = r"Software\Classes\AppUserModelId";

/// Windows shows a toast only for an app it knows by AppUserModelID, and `Setting()` fails ("Element not found") for
/// one it doesn't. The installers give production and update-test builds a Start-menu shortcut that carries the id
/// (M8). A dev or e2e build has no installer, so it registers its own id under the current user, with its own product
/// name. The production id is never written here, so the installed Tjommie's notification settings are untouched.
/// True when something was written.
#[cfg(windows)]
pub fn register_aumid(registry: &dyn Registry, identity: &Identity) -> Result<bool, String> {
    if matches!(identity.kind, Kind::Production | Kind::UpdateTest) {
        return Ok(false);
    }
    registry
        .write_string(
            &format!(r"{AUMID_KEY}\{}", identity.app_id),
            "DisplayName",
            identity.product,
        )
        .map(|()| true)
}

/// The real toasts. A click on one sends its route to `clicks`; the app shows the window and goes there.
#[cfg(windows)]
pub struct WinRtToasts {
    app_id: HSTRING,
    clicks: Sender<String>,
    /// Kept until dismissed, so their click handlers stay alive (Electron's `notifications` set).
    live: Arc<Mutex<HashMap<u64, ToastNotification>>>,
    next: AtomicU64,
}

/// At most this many toasts are kept alive for clicks; older ones just stop reacting.
#[cfg(windows)]
const LIVE_TOASTS: usize = 32;

#[cfg(windows)]
impl WinRtToasts {
    pub fn new(app_id: &str, clicks: Sender<String>) -> WinRtToasts {
        WinRtToasts {
            app_id: HSTRING::from(app_id),
            clicks,
            live: Arc::new(Mutex::new(HashMap::new())),
            next: AtomicU64::new(0),
        }
    }

    fn notifier(&self) -> Result<ToastNotifier, ToastError> {
        ToastNotificationManager::CreateToastNotifierWithId(&self.app_id)
            .map_err(|error| ToastError::Failed(format!("no notifier: {error}")))
    }
}

#[cfg(windows)]
impl ToastBackend for WinRtToasts {
    fn show(&self, toast: &Toast) -> Result<(), ToastError> {
        let notifier = self.notifier()?;
        let failed = |error: windows::core::Error| ToastError::Failed(error.to_string());
        // Windows has no setting to read for an id it hasn't shown a toast for yet ("Element not found"), so the first
        // toast ever can only be checked after it is shown. Anything but Enabled means the user or policy turned
        // notifications off; an id still unknown afterwards was not registered, and nothing was displayed.
        let before = notifier.Setting();
        if let Ok(setting) = &before
            && *setting != NotificationSetting::Enabled
        {
            return Err(ToastError::Disabled(format!("{setting:?}")));
        }
        let document = XmlDocument::new().map_err(failed)?;
        document
            .LoadXml(&HSTRING::from(toast_xml(toast)))
            .map_err(failed)?;
        let notification = ToastNotification::CreateToastNotification(&document).map_err(failed)?;
        let id = self.next.fetch_add(1, Ordering::SeqCst);
        if let Some(route) = toast.route.clone() {
            let clicks = self.clicks.clone();
            notification
                .Activated(&TypedEventHandler::new(move |_, _| {
                    let _ = clicks.send(route.clone());
                    Ok(())
                }))
                .map_err(failed)?;
        }
        let live = Arc::clone(&self.live);
        notification
            .Dismissed(&TypedEventHandler::new(move |_, _| {
                live.lock()
                    .unwrap_or_else(PoisonError::into_inner)
                    .remove(&id);
                Ok(())
            }))
            .map_err(failed)?;
        notifier.Show(&notification).map_err(failed)?;
        match before.or_else(|_| notifier.Setting()) {
            Ok(NotificationSetting::Enabled) => {}
            Ok(setting) => return Err(ToastError::Disabled(format!("{setting:?}"))),
            Err(error) => {
                return Err(ToastError::Failed(format!(
                    "the notification id isn't registered with Windows: {error}"
                )));
            }
        }
        let mut kept = self.live.lock().unwrap_or_else(PoisonError::into_inner);
        if kept.len() >= LIVE_TOASTS
            && let Some(oldest) = kept.keys().min().copied()
        {
            kept.remove(&oldest);
        }
        kept.insert(id, notification);
        Ok(())
    }
}

/// The request id of a macOS notification: a fresh UUID, then a space and the click's route when it has one. The route
/// travels in the id rather than in `userInfo`, so the click handler reads it back with no dictionary to build or check.
/// A route has no spaces (`notification_route` percent-encodes its ids, and the others are fixed).
#[cfg(any(target_os = "macos", test))]
fn request_id(toast: &Toast) -> String {
    let id = uuid::Uuid::new_v4();
    match &toast.route {
        Some(route) => format!("{id} {route}"),
        None => id.to_string(),
    }
}

/// The route a clicked notification carries in its request id, if any.
#[cfg(any(target_os = "macos", test))]
fn route_of(request_id: &str) -> Option<&str> {
    request_id
        .split_once(' ')
        .map(|(_, route)| route)
        .filter(|route| !route.is_empty())
}

/// macOS: `UNUserNotificationCenter`. It works only inside an app bundle (the center throws for a bare executable, such
/// as `cargo run` or a test), so outside one every notice is "notifications are off", logged, and left pending. Inside
/// one, the app asks for permission once at start (alerts and sounds); a notice is shown only while the owner allows it.
/// A sound is attached only when the toast asks for one (plan 0.7.N1): macOS still decides in System Settings whether
/// sounds are allowed, and the app never plays one itself. A click sends the notice's route to `clicks`, as on Windows.
#[cfg(target_os = "macos")]
mod mac {
    use std::ptr::NonNull;
    use std::sync::mpsc::{Sender, SyncSender, sync_channel};
    use std::time::Duration;

    use block2::RcBlock;
    use objc2::rc::Retained;
    use objc2::runtime::{Bool, NSObject, NSObjectProtocol, ProtocolObject};
    use objc2::{AnyThread, DefinedClass, define_class, msg_send};
    use objc2_foundation::{NSBundle, NSError, NSString};
    use objc2_user_notifications::{
        UNAuthorizationOptions, UNAuthorizationStatus, UNMutableNotificationContent,
        UNNotification, UNNotificationDefaultActionIdentifier, UNNotificationPresentationOptions,
        UNNotificationRequest, UNNotificationResponse, UNNotificationSettings, UNNotificationSound,
        UNUserNotificationCenter, UNUserNotificationCenterDelegate,
    };

    use super::{Authorization, Toast, ToastBackend, ToastError, request_id, route_of};

    /// How long `show` waits for the notification center's answer.
    const ANSWER: Duration = Duration::from_secs(5);

    pub struct MacNotifications {
        /// Whether this process is an app bundle's, the only place the center works.
        bundled: bool,
    }

    impl MacNotifications {
        /// Sets the click handler and asks for permission, inside an app bundle; outside one it only says why there
        /// will be no notifications. Call once, at start: a click that launched the app reaches it only once the
        /// handler is set.
        pub fn new(clicks: Sender<String>) -> MacNotifications {
            let bundled = in_app_bundle();
            if !bundled {
                log::info!("Notifications are off: Tjommie is not running from its app bundle.");
                return MacNotifications { bundled };
            }
            let center = UNUserNotificationCenter::currentNotificationCenter();
            let delegate = Delegate::new(clicks);
            center.setDelegate(Some(ProtocolObject::from_ref(&*delegate)));
            // The center holds its delegate weakly; this one lives as long as the process.
            let _ = Retained::into_raw(delegate);
            let asked = RcBlock::new(|granted: Bool, error: *mut NSError| {
                // SAFETY: null, or an error the center keeps alive for this call.
                match unsafe { error.as_ref() } {
                    Some(error) => log::warn!(
                        "macOS could not ask about notifications: {}",
                        error.localizedDescription()
                    ),
                    None if !granted.as_bool() => {
                        log::info!("Notifications are off in System Settings for Tjommie.");
                    }
                    None => {}
                }
            });
            // Badge too: without it macOS hides the Dock badge (B4) and shows no "Badge application icon" setting.
            center.requestAuthorizationWithOptions_completionHandler(
                UNAuthorizationOptions::Alert
                    | UNAuthorizationOptions::Sound
                    | UNAuthorizationOptions::Badge,
                &asked,
            );
            MacNotifications { bundled }
        }
    }

    /// An app bundle's executable: the main bundle is a `.app` folder with an identifier. A bare executable's main bundle
    /// is its folder, with none.
    fn in_app_bundle() -> bool {
        let bundle = NSBundle::mainBundle();
        bundle.bundleIdentifier().is_some() && bundle.bundlePath().to_string().ends_with(".app")
    }

    /// Asks the center something and waits for its completion handler, which runs on a queue of the center's own.
    fn answer<T: Send + 'static>(ask: impl FnOnce(SyncSender<T>)) -> Result<T, ToastError> {
        let (reply, answered) = sync_channel(1);
        ask(reply);
        answered
            .recv_timeout(ANSWER)
            .map_err(|_| ToastError::Failed("macOS did not answer in time".into()))
    }

    /// Whether `UNUserNotificationCenter`'s authorization status permits notifications: `Authorized`, `Provisional`,
    /// and `Ephemeral` all count as authorized, shared by `authorization_status` and `MacNotifications::show`.
    fn is_authorized(status: UNAuthorizationStatus) -> bool {
        status == UNAuthorizationStatus::Authorized
            || status == UNAuthorizationStatus::Provisional
            || status == UNAuthorizationStatus::Ephemeral
    }

    /// Queries the center's permission for the settings readout (plan 0.7.N1). BLOCKS on `answer`, so the app calls it
    /// off the main thread; a process that isn't an app bundle has no settings to query. `Provisional` and `Ephemeral`
    /// count as `Authorized`.
    pub(super) fn authorization_status() -> Authorization {
        if !in_app_bundle() {
            return Authorization::NotBundled;
        }
        let center = UNUserNotificationCenter::currentNotificationCenter();
        let status = answer(|reply| {
            let block = RcBlock::new(move |settings: NonNull<UNNotificationSettings>| {
                // SAFETY: the center hands a live settings object for the length of this call.
                let _ = reply.send(unsafe { settings.as_ref() }.authorizationStatus());
            });
            center.getNotificationSettingsWithCompletionHandler(&block);
        });
        match status {
            Ok(status) if is_authorized(status) => Authorization::Authorized,
            Ok(status) if status == UNAuthorizationStatus::Denied => Authorization::Denied,
            // NotDetermined, a timeout, or an unexpected future value: the app can still ask for permission.
            _ => Authorization::NotDetermined,
        }
    }

    fn require_authorized(status: UNAuthorizationStatus) -> Result<(), ToastError> {
        if is_authorized(status) {
            Ok(())
        } else {
            Err(ToastError::Disabled(format!("{status:?}")))
        }
    }

    impl ToastBackend for MacNotifications {
        fn show(&self, toast: &Toast) -> Result<(), ToastError> {
            // Waiting for the center's answers there would freeze the app (review M1.3 I5). `Notifications` never
            // calls this on it; a direct `Notifier::show_plain`/`show_opening` must not either.
            if objc2::MainThreadMarker::new().is_some() {
                log::error!(
                    "A notification was refused on the main thread, where waiting for macOS would freeze the app."
                );
                return Err(ToastError::Failed("called on the main thread".into()));
            }
            if !self.bundled {
                return Err(ToastError::Disabled(
                    "Tjommie is not running from its app bundle".into(),
                ));
            }
            let center = UNUserNotificationCenter::currentNotificationCenter();
            let status = answer(|reply| {
                let block = RcBlock::new(move |settings: NonNull<UNNotificationSettings>| {
                    // SAFETY: the center hands a live settings object for the length of this call.
                    let _ = reply.send(unsafe { settings.as_ref() }.authorizationStatus());
                });
                center.getNotificationSettingsWithCompletionHandler(&block);
            })?;
            require_authorized(status)?;
            let content = UNMutableNotificationContent::new();
            content.setTitle(&NSString::from_str(&toast.title));
            content.setBody(&NSString::from_str(&toast.body));
            // A sound is attached only when the notice asks for one (plan 0.7.N1); a muted notice leaves `sound`
            // unset (`None`), so the center presents it silently. Before 0.7.N1 every request carried the default
            // sound and macOS decided in System Settings whether to play it.
            if toast.sound {
                content.setSound(Some(&UNNotificationSound::defaultSound()));
            }
            let request = UNNotificationRequest::requestWithIdentifier_content_trigger(
                &NSString::from_str(&request_id(toast)),
                &content,
                None,
            );
            let added = answer(|reply| {
                let block = RcBlock::new(move |error: *mut NSError| {
                    // SAFETY: null, or an error the center keeps alive for this call.
                    let why = unsafe { error.as_ref() }
                        .map(|error| error.localizedDescription().to_string());
                    let _ = reply.send(why);
                });
                center.addNotificationRequest_withCompletionHandler(&request, Some(&block));
            })?;
            match added {
                None => Ok(()),
                Some(why) => Err(ToastError::Failed(why)),
            }
        }
    }

    /// The delegate's state. The center calls the delegate through `&self` on a queue of its own, possibly on several
    /// threads at once, so the state must be `Sync`: `mpsc::Sender` is (since Rust 1.72), and this stops compiling if it
    /// ever isn't (review M1.3 C1).
    type Clicks = Sender<String>;
    const _: () = {
        const fn shared_across_threads<T: Send + Sync>() {}
        shared_across_threads::<Clicks>();
    };

    /// The route a response carries, only when the owner clicked the notification itself: a dismissal (or any other
    /// action) must not bring the window up (review M1.3 I4).
    fn clicked_route(action: &NSString, request_id: &str) -> Option<String> {
        // SAFETY: a constant string UserNotifications exports for the life of the process.
        let default = unsafe { UNNotificationDefaultActionIdentifier };
        if !action.isEqualToString(default) {
            return None;
        }
        route_of(request_id).map(str::to_owned)
    }

    /// Presentation options for a notice shown while Tjommie is active (plan 0.7.N1): banner and list always, sound
    /// only when the request carries one. Kept pure so a test can pin it without a notification center.
    fn presentation_options(sound: bool) -> UNNotificationPresentationOptions {
        let mut options =
            UNNotificationPresentationOptions::Banner | UNNotificationPresentationOptions::List;
        if sound {
            options |= UNNotificationPresentationOptions::Sound;
        }
        options
    }

    define_class!(
        // SAFETY: NSObject has no subclassing requirements, and the class adds no Drop of its own.
        #[unsafe(super(NSObject))]
        #[name = "TjommieNotificationDelegate"]
        #[ivars = Clicks]
        struct Delegate;

        // SAFETY: NSObjectProtocol asks nothing more of a subclass of NSObject.
        unsafe impl NSObjectProtocol for Delegate {}

        // SAFETY: each method's selector and types are the protocol's.
        unsafe impl UNUserNotificationCenterDelegate for Delegate {
            // A click: the route, if the notice has one, goes to the app, which shows its window and goes there.
            #[unsafe(method(userNotificationCenter:didReceiveNotificationResponse:withCompletionHandler:))]
            fn did_receive(
                &self,
                _center: &UNUserNotificationCenter,
                response: &UNNotificationResponse,
                done: &block2::DynBlock<dyn Fn()>,
            ) {
                // A panic must not unwind into the center; it is logged as caught instead.
                let _ = crate::crash::catching(|| {
                    let id = response.notification().request().identifier().to_string();
                    if let Some(route) = clicked_route(&response.actionIdentifier(), &id) {
                        let _ = self.ivars().send(route);
                    }
                });
                done.call(());
            }

            // While Tjommie is the active app: still show it. `Notifier` skips a notice altogether while the window is
            // visible and focused, so one that reaches the center is for a window that isn't.
            #[unsafe(method(userNotificationCenter:willPresentNotification:withCompletionHandler:))]
            fn will_present(
                &self,
                _center: &UNUserNotificationCenter,
                notification: &UNNotification,
                done: &block2::DynBlock<dyn Fn(UNNotificationPresentationOptions)>,
            ) {
                // A notice with no sound (plan 0.7.N1) is presented silently, but the banner and list behaviour is
                // unchanged.
                // A panic must not unwind into the center (Truthsayer finding 4); then it is presented as before 0.7.N1.
                let sound =
                    crate::crash::catching(|| notification.request().content().sound().is_some())
                        .unwrap_or(true);
                done.call((presentation_options(sound),));
            }
        }
    );

    impl Delegate {
        fn new(clicks: Clicks) -> Retained<Self> {
            let this = Self::alloc().set_ivars(clicks);
            // SAFETY: NSObject's init, on an object just allocated.
            unsafe { msg_send![super(this), init] }
        }
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        /// A test binary is no app bundle: the center is never touched (it would throw), and a notice is "off", so it
        /// stays pending and isn't acknowledged.
        #[test]
        fn outside_an_app_bundle_a_notice_is_off_and_nothing_crashes() {
            // Off the main thread even under `--test-threads=1`, where `show` refuses before it looks at the bundle.
            std::thread::spawn(|| {
                assert!(!in_app_bundle());
                let (clicks, received) = std::sync::mpsc::channel();
                let notifications = MacNotifications::new(clicks);
                let shown = notifications.show(&Toast {
                    title: "Tjommie test".into(),
                    body: "Never shown".into(),
                    route: Some("/chat/?bot=test".into()),
                    sound: true,
                });
                assert!(matches!(shown, Err(ToastError::Disabled(_))), "{shown:?}");
                assert!(received.try_recv().is_err());
            })
            .join()
            .unwrap();
        }

        /// Review M1.3 I4: only a click on the notification itself routes; a dismissal or another action doesn't.
        #[test]
        fn only_a_click_on_the_notification_itself_routes() {
            use objc2_user_notifications::UNNotificationDismissActionIdentifier;
            let id = "00000000-0000-4000-8000-000000000000 /chat/?bot=a";
            // SAFETY: constant strings UserNotifications exports for the life of the process.
            let (open, dismiss) = unsafe {
                (
                    UNNotificationDefaultActionIdentifier,
                    UNNotificationDismissActionIdentifier,
                )
            };
            assert_eq!(clicked_route(open, id).as_deref(), Some("/chat/?bot=a"));
            assert_eq!(clicked_route(dismiss, id), None);
            assert_eq!(clicked_route(&NSString::from_str("reply"), id), None);
        }

        /// A notice with no sound is still a banner and a list entry, but no sound is presented (plan 0.7.N1).
        #[test]
        fn a_silent_notification_is_presented_without_sound_but_keeps_banner_and_list() {
            let loud = presentation_options(true);
            let silent = presentation_options(false);
            assert!(loud.contains(UNNotificationPresentationOptions::Sound));
            assert!(!silent.contains(UNNotificationPresentationOptions::Sound));
            for options in [loud, silent] {
                assert!(options.contains(UNNotificationPresentationOptions::Banner));
                assert!(options.contains(UNNotificationPresentationOptions::List));
            }
        }

        /// Plan 0.7.C1: MacNotifications::show permits Authorized, Provisional, and Ephemeral (matching
        /// `authorization_status`) and refuses Denied or NotDetermined so first-close notice callers get false and can
        /// try again once allowed.
        #[test]
        fn only_authorized_status_allows_showing() {
            for allowed in [
                UNAuthorizationStatus::Authorized,
                UNAuthorizationStatus::Provisional,
                UNAuthorizationStatus::Ephemeral,
            ] {
                assert!(is_authorized(allowed), "{allowed:?} is authorized");
                assert_eq!(require_authorized(allowed), Ok(()));
            }
            for blocked in [
                UNAuthorizationStatus::Denied,
                UNAuthorizationStatus::NotDetermined,
            ] {
                assert!(!is_authorized(blocked), "{blocked:?} is not authorized");
                assert!(matches!(
                    require_authorized(blocked),
                    Err(ToastError::Disabled(_))
                ));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::AtomicUsize;

    use tokio::sync::oneshot;

    use super::*;

    fn routine(run_id: &str) -> Notify {
        Notify::RoutineFailed {
            bot_id: "bot".into(),
            title: "Routine failed".into(),
            body: "Failure".into(),
            routine_id: Some("routine".into()),
            run_id: Some(run_id.into()),
        }
    }

    fn counter() -> Arc<AtomicUsize> {
        Arc::new(AtomicUsize::new(0))
    }

    fn acknowledging(
        count: &Arc<AtomicUsize>,
    ) -> impl FnOnce(String) -> BoxFuture<'static, Result<(), String>> + use<> {
        let count = Arc::clone(count);
        move |_| {
            count.fetch_add(1, Ordering::SeqCst);
            async { Ok(()) }.boxed()
        }
    }

    // `notification-delivery.test.ts` "routes a room notice to the room and other notices to the bot chat"
    #[test]
    fn routes_a_room_notice_to_the_room_and_other_notices_to_the_agent_chat() {
        let done = Notify::Done {
            bot_id: "bot".into(),
            title: "Done".into(),
            body: String::new(),
            room_id: Some("room /?".into()),
        };
        assert_eq!(notification_route(&done), "/room/?id=room%20%2F%3F");
        assert_eq!(notification_route(&routine("run")), "/chat/?bot=bot");
        // An empty room id is no room.
        let empty = Notify::Failed {
            bot_id: "b ü".into(),
            title: String::new(),
            body: String::new(),
            room_id: Some(String::new()),
        };
        assert_eq!(notification_route(&empty), "/chat/?bot=b%20%C3%BC");
    }

    // "coalesces a live event and pending replay until acknowledgement completes"
    #[tokio::test]
    async fn coalesces_a_live_event_and_the_replay_until_acknowledgement_completes() {
        let delivery = Delivery::default();
        let shown = counter();
        let acked = counter();
        let (release, gate) = oneshot::channel::<()>();
        let gate = Arc::new(Mutex::new(Some(gate)));
        let ack_gate = Arc::clone(&gate);
        let ack_count = Arc::clone(&acked);
        let live = delivery.deliver(
            routine("run"),
            {
                let shown = Arc::clone(&shown);
                move |_| {
                    shown.fetch_add(1, Ordering::SeqCst);
                    async { true }
                }
            },
            move |_| {
                ack_count.fetch_add(1, Ordering::SeqCst);
                let gate = ack_gate.lock().unwrap().take();
                async move {
                    if let Some(gate) = gate {
                        let _ = gate.await;
                    }
                    Ok(())
                }
            },
        );
        let replay = delivery.deliver(
            routine("run"),
            |_| async { panic!("the replay must join the live delivery, not show again") },
            |_| async { panic!("nor acknowledge again") },
        );
        let release = async {
            tokio::task::yield_now().await;
            let _ = release.send(());
        };
        let (live, replay, ()) = tokio::join!(live, replay, release);
        live.unwrap();
        replay.unwrap();
        assert_eq!(shown.load(Ordering::SeqCst), 1);
        assert_eq!(acked.load(Ordering::SeqCst), 1);
    }

    // "retries acknowledgement after reconnect without repeating the popup"
    #[tokio::test]
    async fn retries_acknowledgement_without_repeating_the_popup() {
        let delivery = Delivery::default();
        let shown = counter();
        let show = |shown: &Arc<AtomicUsize>| {
            let shown = Arc::clone(shown);
            move |_| {
                shown.fetch_add(1, Ordering::SeqCst);
                async { true }
            }
        };
        let failed = delivery
            .deliver(routine("run"), show(&shown), |_| async {
                Err("Disconnected".to_string())
            })
            .await;
        assert_eq!(failed, Err("Disconnected".to_string()));
        let acked = counter();
        delivery
            .deliver(routine("run"), show(&shown), acknowledging(&acked))
            .await
            .unwrap();
        assert_eq!(shown.load(Ordering::SeqCst), 1);
        assert_eq!(acked.load(Ordering::SeqCst), 1);
    }

    // "keeps unsupported delivery pending and allows it to be retried later"
    #[tokio::test]
    async fn keeps_an_undelivered_notice_pending_and_allows_a_retry() {
        let delivery = Delivery::default();
        let acked = counter();
        delivery
            .deliver(routine("run"), |_| async { false }, acknowledging(&acked))
            .await
            .unwrap();
        assert_eq!(acked.load(Ordering::SeqCst), 0);
        let shown = counter();
        let shown_again = Arc::clone(&shown);
        delivery
            .deliver(
                routine("run"),
                move |_| {
                    shown_again.fetch_add(1, Ordering::SeqCst);
                    async { true }
                },
                acknowledging(&acked),
            )
            .await
            .unwrap();
        assert_eq!(shown.load(Ordering::SeqCst), 1);
        assert_eq!(acked.load(Ordering::SeqCst), 1);
    }

    // "waits for asynchronous OS confirmation and retries a failed display"
    #[tokio::test]
    async fn waits_for_the_os_and_retries_a_failed_display() {
        let delivery = Delivery::default();
        let acked = counter();
        let (confirm, os) = oneshot::channel::<bool>();
        let first = delivery.deliver(
            routine("run"),
            |_| async move { os.await.unwrap_or(false) },
            acknowledging(&acked),
        );
        let answer = async {
            tokio::task::yield_now().await;
            assert_eq!(
                acked.load(Ordering::SeqCst),
                0,
                "not acknowledged before the OS answers"
            );
            let _ = confirm.send(false);
        };
        let (first, ()) = tokio::join!(first, answer);
        first.unwrap();
        assert_eq!(
            acked.load(Ordering::SeqCst),
            0,
            "a failed display is not acknowledged"
        );
        delivery
            .deliver(routine("run"), |_| async { true }, acknowledging(&acked))
            .await
            .unwrap();
        assert_eq!(acked.load(Ordering::SeqCst), 1);
    }

    // "does not coalesce distinct failures or acknowledgement-free notices"
    #[tokio::test]
    async fn does_not_coalesce_distinct_failures_or_notices_without_a_run_id() {
        let delivery = Delivery::default();
        let shown = counter();
        let acked = counter();
        let show = |shown: &Arc<AtomicUsize>| {
            let shown = Arc::clone(shown);
            move |_| {
                shown.fetch_add(1, Ordering::SeqCst);
                async { true }
            }
        };
        delivery
            .deliver(routine("run"), show(&shown), acknowledging(&acked))
            .await
            .unwrap();
        delivery
            .deliver(routine("another"), show(&shown), acknowledging(&acked))
            .await
            .unwrap();
        let limit = Notify::Limit {
            bot_id: "bot".into(),
            title: "Limit".into(),
            body: "Wait".into(),
        };
        delivery
            .deliver(limit, show(&shown), acknowledging(&acked))
            .await
            .unwrap();
        assert_eq!(shown.load(Ordering::SeqCst), 3);
        assert_eq!(acked.load(Ordering::SeqCst), 2);
    }

    struct Window(bool);
    impl WindowState for Window {
        fn visible_and_focused(&self) -> bool {
            self.0
        }
    }

    struct LiveWindow(Arc<std::sync::atomic::AtomicBool>);
    impl WindowState for LiveWindow {
        fn visible_and_focused(&self) -> bool {
            self.0.load(Ordering::SeqCst)
        }
    }

    struct Backend {
        result: Result<(), ToastError>,
        shown: Mutex<Vec<Toast>>,
    }
    impl Backend {
        fn new(result: Result<(), ToastError>) -> Arc<Backend> {
            Arc::new(Backend {
                result,
                shown: Mutex::new(Vec::new()),
            })
        }
    }
    impl ToastBackend for Backend {
        fn show(&self, toast: &Toast) -> Result<(), ToastError> {
            self.shown.lock().unwrap().push(toast.clone());
            self.result.clone()
        }
    }

    fn notifications(backend: &Arc<Backend>, focused: bool) -> Notifications {
        let backend: Arc<dyn ToastBackend> = Arc::clone(backend) as Arc<dyn ToastBackend>;
        Notifications::new(Arc::new(Notifier::new(backend, Arc::new(Window(focused)))))
    }

    fn ack_counter(count: &Arc<AtomicUsize>) -> Acknowledge {
        let count = Arc::clone(count);
        Arc::new(move |_| {
            count.fetch_add(1, Ordering::SeqCst);
            async { Ok(()) }.boxed()
        })
    }

    // ---- plan 0.7.N1: live notification prefs on a Mac ----

    /// A fixed prefs value, for tests that don't change Settings mid-run.
    fn fixed_prefs(prefs: NotificationPrefs) -> Prefs {
        Arc::new(move || prefs)
    }

    /// A live prefs source whose backing value a test can change between notices (plan 0.7.N1).
    fn live_prefs(prefs: NotificationPrefs) -> (Arc<Mutex<NotificationPrefs>>, Prefs) {
        let current = Arc::new(Mutex::new(prefs));
        let source = Arc::clone(&current);
        let provider: Prefs = Arc::new(move || *source.lock().unwrap());
        (current, provider)
    }

    fn notifier_with_prefs(backend: &Arc<Backend>, focused: bool, prefs: Prefs) -> Arc<Notifier> {
        let backend: Arc<dyn ToastBackend> = Arc::clone(backend) as Arc<dyn ToastBackend>;
        Arc::new(Notifier::new(backend, Arc::new(Window(focused))).with_prefs(prefs))
    }

    fn notifications_with_prefs(
        backend: &Arc<Backend>,
        focused: bool,
        prefs: Prefs,
    ) -> Notifications {
        Notifications::new(notifier_with_prefs(backend, focused, prefs))
    }

    fn approval() -> Notify {
        Notify::Approval {
            bot_id: "bot".into(),
            title: "Approval".into(),
            body: "Needs you".into(),
            approval_id: None,
        }
    }

    /// One of each `Notify` kind (plan 0.7.N1): there are exactly five, one per pref switch.
    fn all_kinds() -> [(&'static str, Notify); 5] {
        [
            ("approval", approval()),
            (
                "limit",
                Notify::Limit {
                    bot_id: "bot".into(),
                    title: "Limit".into(),
                    body: "Wait".into(),
                },
            ),
            ("routine_failed", routine("run")),
            (
                "done",
                Notify::Done {
                    bot_id: "bot".into(),
                    title: "Done".into(),
                    body: "Finished".into(),
                    room_id: None,
                },
            ),
            (
                "failed",
                Notify::Failed {
                    bot_id: "bot".into(),
                    title: "Failed".into(),
                    body: "Error".into(),
                    room_id: None,
                },
            ),
        ]
    }

    fn with_kind_off(kind: &str) -> NotificationPrefs {
        // Each switch is on unless it is this kind's; no string match to get wrong, and no panic macro.
        NotificationPrefs {
            approval: kind != "approval",
            limit: kind != "limit",
            routine_failed: kind != "routine_failed",
            done: kind != "done",
            failed: kind != "failed",
            ..NotificationPrefs::default()
        }
    }

    #[test]
    fn every_kind_is_filtered_by_its_own_pref() {
        for (kind, notice) in all_kinds() {
            // Off: no banner, and `show_notice` says it wasn't shown (so a routine failure is left pending).
            let backend = Backend::new(Ok(()));
            let notifier = notifier_with_prefs(&backend, false, fixed_prefs(with_kind_off(kind)));
            assert!(!notifier.show_notice(&notice), "{kind} should be filtered");
            assert!(
                backend.shown.lock().unwrap().is_empty(),
                "{kind} showed a banner"
            );
            // On (default): it is shown.
            let backend = Backend::new(Ok(()));
            let notifier =
                notifier_with_prefs(&backend, false, fixed_prefs(NotificationPrefs::default()));
            assert!(notifier.show_notice(&notice), "{kind} should be shown");
            assert_eq!(backend.shown.lock().unwrap().len(), 1, "{kind}");
        }
    }

    #[test]
    fn the_master_switch_filters_every_kind() {
        let off = NotificationPrefs {
            enabled: false,
            ..NotificationPrefs::default()
        };
        for (kind, notice) in all_kinds() {
            let backend = Backend::new(Ok(()));
            let notifier = notifier_with_prefs(&backend, false, fixed_prefs(off));
            assert!(
                !notifier.show_notice(&notice),
                "{kind} should be filtered by the master switch"
            );
            assert!(
                backend.shown.lock().unwrap().is_empty(),
                "{kind} showed a banner"
            );
        }
    }

    #[test]
    fn the_prefs_sound_flag_reaches_every_toast_the_backend_receives() {
        for sound in [true, false] {
            let prefs = NotificationPrefs {
                sound,
                ..NotificationPrefs::default()
            };
            let backend = Backend::new(Ok(()));
            let notifier = notifier_with_prefs(&backend, false, fixed_prefs(prefs));
            assert!(notifier.show_notice(&approval()));
            assert!(notifier.show_plain("Tjommie", "still running"));
            assert!(notifier.show_opening("Tjommie", "open"));
            let shown = backend.shown.lock().unwrap();
            assert_eq!(shown.len(), 3, "three toasts");
            assert!(
                shown.iter().all(|toast| toast.sound == sound),
                "sound flag {sound} must reach every toast"
            );
        }
    }

    #[tokio::test]
    async fn a_muted_routine_failure_is_never_acknowledged() {
        let backend = Backend::new(Ok(()));
        let acked = counter();
        let prefs = NotificationPrefs {
            routine_failed: false,
            ..NotificationPrefs::default()
        };
        notifications_with_prefs(&backend, false, fixed_prefs(prefs))
            .deliver(routine("run"), ack_counter(&acked))
            .await
            .unwrap();
        assert_eq!(acked.load(Ordering::SeqCst), 0, "no ack to the PC/daemon");
        assert!(backend.shown.lock().unwrap().is_empty(), "no banner");
    }

    #[tokio::test]
    async fn an_unmuted_routine_failure_is_acknowledged_once() {
        let backend = Backend::new(Ok(()));
        let acked = counter();
        notifications_with_prefs(&backend, false, fixed_prefs(NotificationPrefs::default()))
            .deliver(routine("run"), ack_counter(&acked))
            .await
            .unwrap();
        assert_eq!(acked.load(Ordering::SeqCst), 1);
        assert_eq!(backend.shown.lock().unwrap().len(), 1);
    }

    #[tokio::test]
    async fn a_muted_routine_failure_delivered_twice_is_skipped_both_times() {
        let backend = Backend::new(Ok(()));
        let acked = counter();
        let prefs = NotificationPrefs {
            routine_failed: false,
            ..NotificationPrefs::default()
        };
        let notifications = notifications_with_prefs(&backend, false, fixed_prefs(prefs));
        let acknowledge = ack_counter(&acked);
        // A live event and the daemon's replay of the same still-pending failure: both are declined before `show`, so
        // there is no banner, no ack, and no repeated log line from the OS handling (plan 0.7.N1, §8 risk).
        notifications
            .deliver(routine("run"), Arc::clone(&acknowledge))
            .await
            .unwrap();
        notifications
            .deliver(routine("run"), Arc::clone(&acknowledge))
            .await
            .unwrap();
        assert_eq!(acked.load(Ordering::SeqCst), 0, "never acknowledged");
        assert!(backend.shown.lock().unwrap().is_empty(), "never shown");
    }

    #[test]
    fn with_prefs_reads_the_current_value_on_each_notice() {
        let backend = Backend::new(Ok(()));
        let (current, prefs) = live_prefs(NotificationPrefs::default());
        let notifier = notifier_with_prefs(&backend, false, prefs);
        assert!(notifier.show_notice(&approval()), "enabled at first");
        // The user turns approvals off in Settings; the very next notice is filtered, with no restart.
        current.lock().unwrap().approval = false;
        assert!(
            !notifier.show_notice(&approval()),
            "the change applies to the next notice"
        );
        assert_eq!(
            backend.shown.lock().unwrap().len(),
            1,
            "only the first was shown"
        );
        // Turning it back on is just as live.
        current.lock().unwrap().approval = true;
        assert!(notifier.show_notice(&approval()));
        assert_eq!(backend.shown.lock().unwrap().len(), 2);
    }

    #[test]
    fn a_window_in_front_shows_no_banner_and_muted_kinds_stay_unacknowledged() {
        // While the window is up front the notice is already in the app's history: no banner, and a notice the prefs
        // allow is "shown" for acknowledgement, as before 0.7.N1 (and always on Windows, whose prefs are all on). A kind
        // this Mac muted is not: acknowledging it would clear it on the PC and the phone (Truthsayer finding 2).
        let backend = Backend::new(Ok(()));
        let on = notifier_with_prefs(&backend, true, fixed_prefs(NotificationPrefs::default()));
        for (kind, notice) in all_kinds() {
            assert!(on.show_notice(&notice), "{kind} in front, allowed");
        }
        let off = NotificationPrefs {
            enabled: false,
            sound: false,
            approval: false,
            limit: false,
            routine_failed: false,
            done: false,
            failed: false,
        };
        let muted = notifier_with_prefs(&backend, true, fixed_prefs(off));
        for (kind, notice) in all_kinds() {
            assert!(!muted.show_notice(&notice), "{kind} in front, muted");
        }
        assert!(
            backend.shown.lock().unwrap().is_empty(),
            "no banner while in front"
        );
    }

    #[test]
    fn show_plain_and_show_opening_do_nothing_when_master_switch_is_off() {
        let off = NotificationPrefs {
            enabled: false,
            ..NotificationPrefs::default()
        };
        let backend = Backend::new(Ok(()));
        let notifier = notifier_with_prefs(&backend, false, fixed_prefs(off));
        assert!(
            !notifier.show_plain("Tjommie is still running", "Body"),
            "show_plain must return false when enabled is false"
        );
        assert!(
            !notifier.show_opening("Tjommie closed unexpectedly", "Body"),
            "show_opening must return false when enabled is false"
        );
        assert!(
            backend.shown.lock().unwrap().is_empty(),
            "master off must show nothing"
        );

        let kinds_off = NotificationPrefs {
            enabled: true,
            sound: false,
            approval: false,
            limit: false,
            routine_failed: false,
            done: false,
            failed: false,
        };
        let backend = Backend::new(Ok(()));
        let notifier = notifier_with_prefs(&backend, false, fixed_prefs(kinds_off));
        assert!(notifier.show_plain("Tjommie is still running", "Body"));
        assert!(notifier.show_opening("Tjommie closed unexpectedly", "Body"));
        let shown = backend.shown.lock().unwrap();
        assert_eq!(shown.len(), 2);
        assert!(shown.iter().all(|toast| !toast.sound));

        // Windows keeps all-on defaults via Notifier::new.
        let win_backend = Backend::new(Ok(()));
        let win = Notifier::new(
            Arc::clone(&win_backend) as Arc<dyn ToastBackend>,
            Arc::new(Window(false)),
        );
        assert!(win.show_plain("Tjommie is still running", "Body"));
        assert!(win.show_opening("Tjommie closed unexpectedly", "Body"));
        let win_shown = win_backend.shown.lock().unwrap();
        assert_eq!(win_shown.len(), 2);
        assert!(win_shown.iter().all(|toast| toast.sound));
    }

    #[tokio::test]
    async fn a_muted_routine_failure_unmuted_and_replayed_with_window_in_front_is_not_acknowledged()
    {
        let backend = Backend::new(Ok(()));
        let focused = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let (current, prefs) = live_prefs(NotificationPrefs {
            routine_failed: false,
            ..NotificationPrefs::default()
        });
        let notifier = Arc::new(
            Notifier::new(
                Arc::clone(&backend) as Arc<dyn ToastBackend>,
                Arc::new(LiveWindow(Arc::clone(&focused))),
            )
            .with_prefs(prefs),
        );
        let notifications = Notifications::new(notifier);
        let acked = counter();
        let acknowledge = ack_counter(&acked);

        // 1. Muted routine failure arrives while the window is away.
        notifications
            .deliver(routine("run"), Arc::clone(&acknowledge))
            .await
            .unwrap();
        assert_eq!(acked.load(Ordering::SeqCst), 0);
        assert!(backend.shown.lock().unwrap().is_empty());

        // 2. Unmute routine failures and replay while still unfocused, then again with the window in front.
        current.lock().unwrap().routine_failed = true;
        let pending = |id: &str| {
            vec![PendingNotification::RoutineFailed {
                bot_id: "bot".into(),
                routine_id: "routine".into(),
                run_id: id.into(),
                title: "Routine failed".into(),
                body: "Failure".into(),
            }]
        };
        notifications
            .replay(pending("run"), &acknowledge)
            .await
            .unwrap();
        assert_eq!(
            acked.load(Ordering::SeqCst),
            0,
            "muted routine failure must not be acknowledged on replay after unmuting while unfocused"
        );
        assert!(
            backend.shown.lock().unwrap().is_empty(),
            "muted routine failure must not show a banner on replay after unmuting while unfocused"
        );

        focused.store(true, Ordering::SeqCst);
        notifications
            .replay(pending("run"), &acknowledge)
            .await
            .unwrap();
        assert_eq!(
            acked.load(Ordering::SeqCst),
            0,
            "muted routine failure must not be acknowledged on replay after unmuting with window in front"
        );
        assert!(backend.shown.lock().unwrap().is_empty());

        // 3. Same if the routine failure originally arrived while the window was already in front.
        current.lock().unwrap().routine_failed = false;
        notifications
            .deliver(routine("run-front"), Arc::clone(&acknowledge))
            .await
            .unwrap();
        assert_eq!(acked.load(Ordering::SeqCst), 0);
        current.lock().unwrap().routine_failed = true;
        focused.store(false, Ordering::SeqCst);
        notifications
            .replay(pending("run-front"), &acknowledge)
            .await
            .unwrap();
        assert_eq!(
            acked.load(Ordering::SeqCst),
            0,
            "routine failure muted while in front must not be acknowledged on replay after unmuting while unfocused"
        );
        assert!(
            backend.shown.lock().unwrap().is_empty(),
            "routine failure muted while in front must not show a banner on replay after unmuting while unfocused"
        );
        focused.store(true, Ordering::SeqCst);
        notifications
            .replay(pending("run-front"), &acknowledge)
            .await
            .unwrap();
        assert_eq!(
            acked.load(Ordering::SeqCst),
            0,
            "routine failure muted while in front must not be acknowledged on replay after unmuting"
        );

        // 4. A fresh routine failure arriving while unmuted and in front is acknowledged (without a banner).
        notifications
            .deliver(routine("run-2"), Arc::clone(&acknowledge))
            .await
            .unwrap();
        assert_eq!(acked.load(Ordering::SeqCst), 1);
        assert!(backend.shown.lock().unwrap().is_empty());
    }

    #[tokio::test]
    async fn a_muted_routine_failure_is_never_acknowledged_while_the_window_is_in_front() {
        let backend = Backend::new(Ok(()));
        let acked = counter();
        let prefs = NotificationPrefs {
            routine_failed: false,
            ..NotificationPrefs::default()
        };
        notifications_with_prefs(&backend, true, fixed_prefs(prefs))
            .deliver(routine("run"), ack_counter(&acked))
            .await
            .unwrap();
        assert_eq!(
            acked.load(Ordering::SeqCst),
            0,
            "no ack to the PC while in front"
        );
    }

    #[test]
    fn no_prefs_keeps_the_windows_default_all_on_path_unchanged() {
        // Windows and every build that doesn't call `with_prefs` uses `Notifier::new` directly: all kinds show, every
        // toast carries a sound, and a focused window still short-circuits. This is the 0.7.0 behaviour (plan 0.7.N1).
        let backend = Backend::new(Ok(()));
        let notifier = Notifier::new(
            Arc::clone(&backend) as Arc<dyn ToastBackend>,
            Arc::new(Window(false)),
        );
        for (kind, notice) in all_kinds() {
            assert!(
                notifier.show_notice(&notice),
                "{kind} shown with default prefs"
            );
        }
        assert!(
            backend
                .shown
                .lock()
                .unwrap()
                .iter()
                .all(|toast| toast.sound)
        );
        // The focused window path is unchanged too: no banner, but still "shown" for acknowledgement.
        let focused = Notifier::new(
            Arc::clone(&backend) as Arc<dyn ToastBackend>,
            Arc::new(Window(true)),
        );
        assert!(focused.show_notice(&approval()));
    }

    #[test]
    fn authorization_status_outside_a_bundle_is_not_bundled() {
        // A test binary is never an app bundle; on macOS the center is never queried, on other OSes there is no center.
        // The Mac settings UI (plan 0.7.N1) treats this as "no permission readout".
        assert_eq!(authorization_status(), Authorization::NotBundled);
    }

    #[tokio::test]
    async fn not_acked_when_disabled() {
        let backend = Backend::new(Err(ToastError::Disabled("DisabledForUser".into())));
        let acked = counter();
        notifications(&backend, false)
            .deliver(routine("run"), ack_counter(&acked))
            .await
            .unwrap();
        assert_eq!(backend.shown.lock().unwrap().len(), 1, "the OS was asked");
        assert_eq!(
            acked.load(Ordering::SeqCst),
            0,
            "but a notice it didn't show stays pending"
        );
        // A failing Show() is the same.
        let failing = Backend::new(Err(ToastError::Failed("boom".into())));
        notifications(&failing, false)
            .deliver(routine("run"), ack_counter(&acked))
            .await
            .unwrap();
        assert_eq!(acked.load(Ordering::SeqCst), 0);
    }

    #[tokio::test]
    async fn acked_after_the_os_shows_it_with_the_click_route() {
        let backend = Backend::new(Ok(()));
        let acked = counter();
        notifications(&backend, false)
            .deliver(routine("run"), ack_counter(&acked))
            .await
            .unwrap();
        assert_eq!(acked.load(Ordering::SeqCst), 1);
        assert_eq!(
            backend.shown.lock().unwrap().as_slice(),
            [Toast {
                title: "Routine failed".into(),
                body: "Failure".into(),
                route: Some("/chat/?bot=bot".into()),
                sound: true,
            }]
        );
    }

    #[tokio::test]
    async fn skipped_but_acked_while_the_window_is_visible_and_focused() {
        let backend = Backend::new(Err(ToastError::Failed("must not be asked".into())));
        let acked = counter();
        notifications(&backend, true)
            .deliver(routine("run"), ack_counter(&acked))
            .await
            .unwrap();
        assert!(backend.shown.lock().unwrap().is_empty());
        assert_eq!(acked.load(Ordering::SeqCst), 1);
    }

    #[tokio::test]
    async fn the_pending_replay_goes_through_the_same_delivery() {
        let backend = Backend::new(Ok(()));
        let acked = counter();
        let acknowledge = ack_counter(&acked);
        let notifications = notifications(&backend, false);
        let pending = vec![
            PendingNotification::RoutineFailed {
                bot_id: "bot".into(),
                routine_id: "routine".into(),
                run_id: "run-1".into(),
                title: "T1".into(),
                body: "B1".into(),
            },
            PendingNotification::RoutineFailed {
                bot_id: "bot".into(),
                routine_id: "routine".into(),
                run_id: "run-2".into(),
                title: "T2".into(),
                body: "B2".into(),
            },
        ];
        notifications
            .replay(pending.clone(), &acknowledge)
            .await
            .unwrap();
        assert_eq!(acked.load(Ordering::SeqCst), 2);
        // Replaying again (after a reconnect) shows nothing twice, and acknowledges again.
        notifications.replay(pending, &acknowledge).await.unwrap();
        assert_eq!(backend.shown.lock().unwrap().len(), 2);
        assert_eq!(acked.load(Ordering::SeqCst), 4);
    }

    #[cfg(windows)]
    #[test]
    fn a_toast_escapes_what_agents_and_routines_write() {
        let toast = Toast {
            title: "a<b>&\"c\"".into(),
            body: "</text><text>x</text>\u{7}ok'".into(),
            route: Some("/chat/?bot=a&b=\"".into()),
            sound: true,
        };
        let xml = toast_xml(&toast);
        assert!(xml.contains("<text>a&lt;b&gt;&amp;&quot;c&quot;</text>"));
        assert!(xml.contains("<text>&lt;/text&gt;&lt;text&gt;x&lt;/text&gt;ok&apos;</text>"));
        assert!(xml.contains("launch=\"/chat/?bot=a&amp;b=&quot;\""));
        // Windows itself parses it, and finds exactly the two text nodes we wrote.
        let document = XmlDocument::new().unwrap();
        document.LoadXml(&HSTRING::from(xml)).unwrap();
        let texts = document
            .GetElementsByTagName(&HSTRING::from("text"))
            .unwrap();
        assert_eq!(texts.Size().unwrap(), 2);
        assert_eq!(
            texts.Item(0).unwrap().InnerText().unwrap().to_string(),
            "a<b>&\"c\""
        );
        let plain = toast_xml(&Toast {
            title: "t".into(),
            body: "b".into(),
            route: None,
            sound: true,
        });
        assert!(plain.starts_with("<toast><visual>"));
        // `WinRtToasts` never reads `sound` (plan 0.7.N1), so Windows' XML is byte-identical to 0.7.0 either way.
        let silent = Toast {
            sound: false,
            ..toast.clone()
        };
        assert_eq!(toast_xml(&toast), toast_xml(&silent));
    }

    /// Review M1.3 I5: a backend that blocks (macOS waits on the notification center) doesn't hold the executor that
    /// delivers. On one thread, the release the backend waits for is sent by other work on the same executor; shown inline,
    /// the backend would wait out its time and the release would come too late.
    #[test]
    fn a_blocking_backend_does_not_hold_the_delivering_executor() {
        struct Waits {
            release: Mutex<std::sync::mpsc::Receiver<()>>,
            released: std::sync::atomic::AtomicBool,
        }
        impl ToastBackend for Waits {
            fn show(&self, _: &Toast) -> Result<(), ToastError> {
                let wait = std::time::Duration::from_secs(3);
                let released = self.release.lock().unwrap().recv_timeout(wait).is_ok();
                self.released.store(released, Ordering::SeqCst);
                Ok(())
            }
        }
        struct Away;
        impl WindowState for Away {
            fn visible_and_focused(&self) -> bool {
                false
            }
        }
        let (release, waiting) = std::sync::mpsc::channel();
        let backend = Arc::new(Waits {
            release: Mutex::new(waiting),
            released: std::sync::atomic::AtomicBool::new(false),
        });
        let notifications =
            Notifications::new(Arc::new(Notifier::new(backend.clone(), Arc::new(Away))));
        let acknowledge: Acknowledge = Arc::new(|_| async { Ok(()) }.boxed());
        let done = Notify::Done {
            bot_id: "bot".into(),
            title: "Done".into(),
            body: "Finished".into(),
            room_id: None,
        };
        futures::executor::block_on(async {
            let (delivered, ()) = futures::join!(notifications.deliver(done, acknowledge), async {
                release.send(()).unwrap();
            });
            delivered.unwrap();
        });
        assert!(
            backend.released.load(Ordering::SeqCst),
            "the backend held the executor"
        );
    }

    // macOS carries a click's route in the notification's request id.
    #[test]
    fn a_request_id_carries_the_route_back_to_the_click() {
        let routed = Toast {
            title: "t".into(),
            body: "b".into(),
            route: Some("/room/?id=a%20b".into()),
            sound: true,
        };
        let id = request_id(&routed);
        assert_eq!(route_of(&id), Some("/room/?id=a%20b"));
        assert_ne!(
            request_id(&routed),
            id,
            "each notification is a new request"
        );
        let plain = Toast {
            route: None,
            ..routed
        };
        assert_eq!(route_of(&request_id(&plain)), None);
        let opening = request_id(&Toast {
            route: Some("/".into()),
            ..plain
        });
        assert_eq!(route_of(&opening), Some("/"));
    }

    #[cfg(windows)]
    fn identity(kind: Kind, app_id: &'static str) -> Identity {
        Identity {
            kind,
            app_id,
            product: "Tjommie RS",
            ..crate::identity::DEV
        }
    }

    #[cfg(windows)]
    #[test]
    fn only_a_build_without_an_installer_registers_its_own_id() {
        let registry = super::super::registry::Fake::default();
        assert!(
            !register_aumid(
                &registry,
                &identity(Kind::Production, "com.tsnyders.tjommie")
            )
            .unwrap()
        );
        assert!(
            !register_aumid(
                &registry,
                &identity(Kind::UpdateTest, "com.tsnyders.tjommie.updatetest")
            )
            .unwrap()
        );
        assert_eq!(registry.writes(), 0, "never the installed apps' ids");
        assert!(
            register_aumid(&registry, &identity(Kind::Dev, "com.tsnyders.tjommie-rs")).unwrap()
        );
        assert_eq!(
            registry
                .read_string(
                    super::super::registry::Hive::CurrentUser,
                    r"Software\Classes\AppUserModelId\com.tsnyders.tjommie-rs",
                    "DisplayName"
                )
                .as_deref(),
            Some("Tjommie RS")
        );
    }

    // Windows has no setting to read for an id it has never shown a toast for. That is why `show` asks again after
    // showing, and why a notice for an unregistered id is never acknowledged.
    #[cfg(windows)]
    #[test]
    fn an_id_windows_has_not_met_has_no_notification_setting() {
        let (clicks, _received) = std::sync::mpsc::channel();
        let toasts = WinRtToasts::new(
            &format!("com.tsnyders.tjommie-rs.test.{}", uuid::Uuid::new_v4()),
            clicks,
        );
        // A desktop has the notification platform, and this must hold there. Only a CI runner may lack it, and then the
        // skip is said out loud rather than passing as a silent no-op.
        let notifier = match toasts.notifier() {
            Ok(notifier) => notifier,
            Err(error) => {
                assert!(
                    std::env::var_os("CI").is_some(),
                    "a desktop has a notification platform: {error:?}"
                );
                eprintln!("skipped: this CI machine has no notification platform ({error:?})");
                return;
            }
        };
        assert!(notifier.Setting().is_err());
    }

    // Shows one real toast ("Tjommie RS notify test") under its own test id, which this test registers and removes.
    // Run by hand: cargo test -p desktop-host --locked real_toast -- --ignored. Not in the normal run: it appears on
    // the screen, and leaves the notification platform's own record of the id (a few bytes under HKCU).
    #[cfg(windows)]
    #[test]
    #[ignore = "shows a real toast"]
    fn real_toast_is_shown_and_clicked_under_its_own_test_id() {
        let app_id = "com.tsnyders.tjommie-rs.notifytest";
        let key = format!(r"Software\Classes\AppUserModelId\{app_id}");
        super::super::registry::Windows
            .write_string(&key, "DisplayName", "Tjommie RS notify test")
            .unwrap();
        let (clicks, received) = std::sync::mpsc::channel();
        let toasts = WinRtToasts::new(app_id, clicks);
        let shown = toasts.show(&Toast {
            title: "Tjommie RS notify test".into(),
            body: "A test toast. It is safe to dismiss.".into(),
            route: Some("/chat/?bot=test".into()),
            sound: true,
        });
        assert!(received.try_recv().is_err());
        if let Ok(history) = ToastNotificationManager::History() {
            let _ = history.ClearWithId(&HSTRING::from(app_id));
        }
        super::super::registry::delete_tree(&key);
        assert_eq!(shown, Ok(()));
    }
}
