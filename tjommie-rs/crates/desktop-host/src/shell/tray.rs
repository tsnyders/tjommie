//! The notification-area icon (T6.1; `main.ts:698-716`, `updater.ts` `trayTemplate`): a left click shows the window, the
//! right-click menu has Open, Restart to update (once an update is ready) and Quit.
//!
//! The icon lives on a hidden top-level window with its own thread and message loop, so it works while the UI thread is
//! busy, and the UI thread never waits for it: Explorer can take seconds to take an icon. The window procedure only turns
//! messages into typed `TrayEvent`s on a channel; it never calls into the UI and never panics (a panic across a window
//! procedure aborts the process).
//!
//! The menu and the still-running hint are plain logic and build everywhere. Windows draws a notification-area icon;
//! macOS draws a menu-bar `NSStatusItem` (plan 0.7.C1), with a template image and a menu built from the same
//! [`menu_items`]; any other OS keeps the refusing stub.

#[cfg(windows)]
use std::ffi::c_void;
#[cfg(windows)]
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::Path;
#[cfg(windows)]
use std::sync::atomic::{AtomicBool, AtomicIsize, AtomicU8, AtomicU32, Ordering};
#[cfg(not(target_os = "macos"))]
use std::sync::mpsc::Sender;
#[cfg(windows)]
use std::sync::{Arc, Mutex};
#[cfg(windows)]
use std::thread::JoinHandle;

#[cfg(windows)]
use windows::Win32::Foundation::{HINSTANCE, HWND, LPARAM, LRESULT, POINT, WPARAM};
#[cfg(windows)]
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
#[cfg(windows)]
use windows::Win32::UI::Shell::{
    NIF_ICON, NIF_MESSAGE, NIF_TIP, NIM_ADD, NIM_DELETE, NOTIFYICONDATAW, Shell_NotifyIconW,
};
#[cfg(windows)]
use windows::Win32::UI::WindowsAndMessaging::{
    AppendMenuW, CreateIconFromResourceEx, CreatePopupMenu, CreateWindowExW, DefWindowProcW,
    DestroyMenu, DestroyWindow, DispatchMessageW, GWLP_USERDATA, GetCursorPos, GetMessageW,
    GetWindowLongPtrW, HICON, IDI_APPLICATION, LR_DEFAULTCOLOR, LoadIconW, MF_GRAYED, MF_SEPARATOR,
    MF_STRING, MSG, PostMessageW, PostQuitMessage, RegisterClassW, RegisterWindowMessageW,
    SetForegroundWindow, SetWindowLongPtrW, TPM_RETURNCMD, TPM_RIGHTBUTTON, TrackPopupMenu,
    TranslateMessage, UnregisterClassW, WM_APP, WM_CLOSE, WM_DESTROY, WM_LBUTTONUP, WM_NULL,
    WM_RBUTTONUP, WNDCLASSW, WS_EX_TOOLWINDOW, WS_POPUP,
};
#[cfg(windows)]
use windows::core::{PCWSTR, w};

use crate::updater::{SHUTDOWN_FAILURE, UpdateState};

/// One line of the right-click menu.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TrayItem {
    Open,
    Separator,
    RestartToUpdate {
        version: String,
    },
    /// A Mac's newer release (plan 0.7.U1): opens its disk image's download in the browser.
    DownloadUpdate {
        version: String,
    },
    /// A greyed-out line that says what went wrong; never the raw error text, which can carry request headers.
    Info(&'static str),
    Quit,
}

impl TrayItem {
    /// The text shown, `None` for the separator.
    pub fn label(&self) -> Option<String> {
        match self {
            TrayItem::Open => Some("Open Tjommie".into()),
            TrayItem::Separator => None,
            TrayItem::RestartToUpdate { version } => {
                Some(format!("Restart to update to v{version}"))
            }
            TrayItem::DownloadUpdate { version } => Some(format!("Download v{version}")),
            TrayItem::Info(text) => Some((*text).into()),
            TrayItem::Quit => Some("Quit Tjommie".into()),
        }
    }
}

/// The menu for an update state (`trayTemplate`, `updater.ts:79-93`).
pub fn menu_items(state: &UpdateState) -> Vec<TrayItem> {
    let mut items = vec![TrayItem::Open, TrayItem::Separator];
    match state {
        UpdateState::Ready { version } => items.push(TrayItem::RestartToUpdate {
            version: version.clone(),
        }),
        UpdateState::Available { version, .. } => items.push(TrayItem::DownloadUpdate {
            version: version.clone(),
        }),
        UpdateState::Error { message } => {
            items.push(TrayItem::Info(if message == SHUTDOWN_FAILURE {
                "Couldn't install the update"
            } else {
                "Couldn't check for updates"
            }));
        }
        _ => {}
    }
    items.push(TrayItem::Quit);
    items
}

/// What the tray asks the app to do.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TrayEvent {
    /// Show and focus the window (a left click, or Open).
    Show,
    /// Restart to install the ready update.
    Restart,
    /// Open the available update's download (a Mac's menu bar icon, plan 0.7.U1).
    DownloadUpdate,
    Quit,
}

/// One line of the Mac's menu bar menu, reduced to plain data (plan 0.7.C1). This is the single source of truth for
/// the title, whether the line is enabled and the event it sends; keeping it free of AppKit lets the mapping be tested
/// on every OS, without a main-thread run loop. The Windows menu keeps its own byte-identical builder.
#[cfg(any(target_os = "macos", test))]
#[derive(Debug, Clone, PartialEq, Eq)]
struct MenuEntry {
    /// `None` marks a separator line (no title, no event, not enabled).
    title: Option<String>,
    enabled: bool,
    event: Option<TrayEvent>,
}

/// The (title, enabled, event) for one `TrayItem` (plan 0.7.C1). Info lines are greyed-out and send nothing, and a
/// separator has no title. `DownloadUpdate` maps to `TrayEvent::DownloadUpdate`, the Mac-only update event.
#[cfg(any(target_os = "macos", test))]
fn entry_for(item: &TrayItem) -> MenuEntry {
    let (enabled, event) = match item {
        TrayItem::Open => (true, Some(TrayEvent::Show)),
        TrayItem::RestartToUpdate { .. } => (true, Some(TrayEvent::Restart)),
        TrayItem::DownloadUpdate { .. } => (true, Some(TrayEvent::DownloadUpdate)),
        TrayItem::Quit => (true, Some(TrayEvent::Quit)),
        // A greyed-out info line and a separator both do nothing.
        TrayItem::Info(_) | TrayItem::Separator => (false, None),
    };
    MenuEntry {
        title: item.label(),
        enabled,
        event,
    }
}

/// The whole menu for an update state, as plain data (plan 0.7.C1).
#[cfg(any(target_os = "macos", test))]
fn menu_entries(state: &UpdateState) -> Vec<MenuEntry> {
    menu_items(state).iter().map(entry_for).collect()
}

#[cfg(windows)]
const ID_OPEN: usize = 1;
#[cfg(windows)]
const ID_RESTART: usize = 2;
#[cfg(windows)]
const ID_QUIT: usize = 3;
#[cfg(windows)]
const ID_INFO: usize = 4;
#[cfg(windows)]
const ICON_ID: u32 = 1;
/// The callback message the icon posts to the window; `lParam` is the mouse message.
#[cfg(windows)]
const WM_TRAY: u32 = WM_APP + 1;
/// Posted by `Drop` and by nothing else: it is the only thing that ends the tray's window. A `WM_CLOSE` from outside is
/// ignored, since default handling would destroy the window and take the icon with it.
#[cfg(windows)]
const WM_STOP: u32 = WM_APP + 2;

#[cfg(windows)]
fn event_for_command(id: usize) -> Option<TrayEvent> {
    match id {
        ID_OPEN => Some(TrayEvent::Show),
        ID_RESTART => Some(TrayEvent::Restart),
        ID_QUIT => Some(TrayEvent::Quit),
        _ => None,
    }
}

/// The marker `hintTray` leaves in Electron's userData folder (`%APPDATA%\Tjommie` for a real install): the hint
/// shows the first time the window closes, ever, and a rollback to R1 doesn't repeat it.
const HINT_MARKER: &str = "tray-hint-shown";
pub const HINT_TITLE: &str = "Tjommie is still running";
pub const HINT_BODY_WINDOWS: &str =
    "Your agents and routines keep working. Quit from the Tjommie icon in the taskbar tray.";
/// Plan 0.7.C1: macOS has no taskbar tray; the Dock and menu bar reopen the window, and Command-Q quits.
pub const HINT_BODY_MAC: &str = "Your agents keep working. Click Tjommie in the Dock or the menu bar to come back, or press Command-Q to quit.";
#[cfg(not(target_os = "macos"))]
pub const HINT_BODY: &str = HINT_BODY_WINDOWS;
#[cfg(target_os = "macos")]
pub const HINT_BODY: &str = HINT_BODY_MAC;

/// Closing the window only hides it. The first time, says that Tjommie keeps running. `show` shows the notice and
/// says whether it could. True if the notice was shown now.
///
/// On Windows, the marker is written before showing (0.7.0 behaviour, matching `hintTray`: even a refused toast is
/// never repeated), and a marker that can't be written means no notice. On a Mac (plan 0.7.C1), when notifications
/// are denied or not yet allowed (`show` returns false), the marker is not written so the next close tries again; we
/// still verify the marker folder can be made and is writable before showing so an unwritable folder never repeats
/// forever.
pub fn hint_once(user_data: &Path, show: impl FnOnce(&str, &str) -> bool) -> bool {
    hint_once_for(user_data, cfg!(target_os = "macos"), show)
}

/// Probes whether a file can be created inside `user_data` by creating and immediately removing a unique temporary
/// sibling. Uses `create_new(true)` so concurrent probes never collide and no existing file is truncated.
fn probe_writable(user_data: &Path) -> bool {
    static PROBE: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let n = PROBE.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let probe = user_data.join(format!(".{HINT_MARKER}.{}.{n}.probe", std::process::id()));
    match std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&probe)
    {
        Ok(file) => {
            drop(file);
            let _ = std::fs::remove_file(&probe);
            true
        }
        Err(_) => false,
    }
}

fn hint_once_for(user_data: &Path, is_mac: bool, show: impl FnOnce(&str, &str) -> bool) -> bool {
    let marker = user_data.join(HINT_MARKER);
    if marker.exists() {
        return false;
    }
    if std::fs::create_dir_all(user_data).is_err() {
        return false;
    }
    if !is_mac {
        if std::fs::write(&marker, b"").is_err() {
            return false;
        }
        return show(HINT_TITLE, HINT_BODY_WINDOWS);
    }
    if !probe_writable(user_data) {
        return false;
    }
    if !show(HINT_TITLE, HINT_BODY_MAC) {
        return false;
    }
    if let Err(error) = std::fs::write(&marker, b"") {
        log::warn!(
            "Could not write the first-close notice marker {}: {error}",
            marker.display()
        );
    }
    true
}

pub struct TrayConfig {
    pub tooltip: String,
    /// A 32x32 PNG; `None` uses the system's default application icon.
    pub icon_png: Option<&'static [u8]>,
}

/// Where the tray icon stands (M7 review m2): offered to Windows and not answered yet (Explorer can take seconds), taken,
/// or not there (Windows refused it, the tray's window could not be made, or the icon was taken away).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum IconState {
    Pending,
    Added,
    Failed,
}

#[cfg(windows)]
impl IconState {
    fn from_u8(value: u8) -> IconState {
        match value {
            1 => IconState::Added,
            2 => IconState::Failed,
            _ => IconState::Pending,
        }
    }

    fn to_u8(self) -> u8 {
        match self {
            IconState::Pending => 0,
            IconState::Added => 1,
            IconState::Failed => 2,
        }
    }
}

#[cfg(target_os = "macos")]
pub use mac::Tray;

/// macOS: the menu bar icon (`NSStatusItem`, plan 0.7.C1). Everything AppKit lives here and is only touched on the
/// main thread; `Tray` itself is `Send + Sync` because `services` keeps it in an `Arc` and the updater's listener calls
/// [`Tray::set_update_state`] from its own thread.
#[cfg(target_os = "macos")]
mod mac {
    use std::ffi::c_void;
    use std::sync::mpsc::Sender;
    use std::sync::{Arc, Mutex, PoisonError};

    use objc2::rc::Retained;
    use objc2::runtime::{AnyObject, NSObject, NSObjectProtocol, ProtocolObject, Sel};
    use objc2::{
        AnyThread as _, DefinedClass, MainThreadMarker, MainThreadOnly, class, define_class,
        msg_send, sel,
    };
    use objc2_app_kit::{NSImage, NSMenu, NSMenuDelegate, NSMenuItem, NSStatusBar, NSStatusItem};
    use objc2_foundation::{NSSize, NSString};

    use super::{IconState, MenuEntry, TrayConfig, TrayEvent, UpdateState, menu_entries};

    /// Apple's `NSVariableStatusItemLength` (-1.0): the item is as wide as its (18 pt, square) template image needs.
    const VARIABLE_LENGTH: f64 = -1.0;
    /// The template image's point size, so it reads cleanly in the menu bar at 1x and 2x.
    const ICON_POINTS: f64 = 18.0;
    /// Tjommie's mark, black with its shape in the alpha: 36 px for the 18 pt (`design/scripts/gen-menubar-mark.py`).
    const MARK: &[u8] = include_bytes!("../../../../design/menubar-mark@2x.png");
    /// Should the mark not load: a crisp monochrome SF Symbol (since macOS 11; the deployment target is 15.0).
    const SYMBOL: &str = "message.fill";

    /// Pure, thread-safe state shared with the off-main-thread updater listener and the Objective-C delegate. No AppKit
    /// crosses this boundary: `set_update_state` only writes `state`, and `menuNeedsUpdate:` reads it on the main thread.
    struct Shared {
        state: Mutex<UpdateState>,
        events: Sender<TrayEvent>,
    }

    /// Every AppKit object the icon owns. Created, rebuilt, removed and dropped only on the main thread. The menu,
    /// delegate and image are held purely to keep their Objective-C objects alive for the icon's lifetime (the menu's
    /// delegate and item targets are weak references), so they are never read back — hence the allow.
    #[allow(dead_code)]
    struct MacState {
        status_bar: Retained<NSStatusBar>,
        status_item: Retained<NSStatusItem>,
        menu: Retained<NSMenu>,
        delegate: Retained<MenuDelegate>,
        image: Option<Retained<NSImage>>,
    }

    /// A `MainThreadBound`-style wrapper: it makes the main-thread-only `MacState` `Send + Sync` so `Tray` can be held
    /// in an `Arc`. Every accessor takes a `MainThreadMarker` as proof the inner value is touched on the main thread;
    /// the only way to get the value out is [`MainThreadBound::into_inner`].
    struct MainThreadBound<T>(T);

    // SAFETY: the inner `T` is only ever created (with a `MainThreadMarker`), moved, and consumed by `into_inner`
    // (also with a `MainThreadMarker`) on the main thread. `Tray::remove`/`Drop` never release it off the main thread:
    // off-thread they take it out and `mem::forget` it, so no AppKit object is ever messaged from another thread.
    #[allow(clippy::non_send_fields_in_send_ty)]
    unsafe impl<T> Send for MainThreadBound<T> {}

    impl<T> MainThreadBound<T> {
        fn new(value: T, _mtm: MainThreadMarker) -> Self {
            Self(value)
        }

        fn into_inner(self, _mtm: MainThreadMarker) -> T {
            self.0
        }
    }

    // The single Objective-C object behind the menu: it is the `NSMenuDelegate` that rebuilds the items before they
    // are shown, and the target whose action selectors send the chosen `TrayEvent`. The menu keeps delegate and
    // targets weakly; `MacState` holds this object strongly for the icon's whole life.
    define_class!(
        // SAFETY: NSObject has no further subclassing requirements, and the class adds no `Drop` of its own.
        #[unsafe(super(NSObject))]
        #[thread_kind = MainThreadOnly]
        #[name = "TjommieMenuDelegate"]
        #[ivars = Arc<Shared>]
        struct MenuDelegate;

        // SAFETY: NSObjectProtocol asks nothing more of a subclass of NSObject.
        unsafe impl NSObjectProtocol for MenuDelegate {}

        // SAFETY: each selector and type is NSMenuDelegate's. Only `menuNeedsUpdate:`/`menuWillOpen:` are implemented;
        // the protocol's other methods are optional. Both rebuild from the shared state (status-item menus are not
        // guaranteed to call `menuNeedsUpdate:`, so `menuWillOpen:` is the reliable hook).
        unsafe impl NSMenuDelegate for MenuDelegate {
            // A panic unwinding into AppKit would abort the process, so each rebuild is caught (Truthsayer finding 4).
            #[unsafe(method(menuNeedsUpdate:))]
            fn menu_needs_update(&self, menu: &NSMenu) {
                let _ = crate::crash::catching(|| rebuild_menu(self, menu));
            }

            #[unsafe(method(menuWillOpen:))]
            fn menu_will_open(&self, menu: &NSMenu) {
                let _ = crate::crash::catching(|| rebuild_menu(self, menu));
            }
        }

        // Action selectors. AppKit sends `(id)sender`; each just forwards the mapped event.
        impl MenuDelegate {
            #[unsafe(method(openTjommie:))]
            fn open_tjommie(&self, _sender: &AnyObject) {
                emit(self, TrayEvent::Show);
            }

            #[unsafe(method(restartToUpdate:))]
            fn restart_to_update(&self, _sender: &AnyObject) {
                emit(self, TrayEvent::Restart);
            }

            #[unsafe(method(downloadUpdate:))]
            fn download_update(&self, _sender: &AnyObject) {
                emit(self, TrayEvent::DownloadUpdate);
            }

            #[unsafe(method(quitTjommie:))]
            fn quit_tjommie(&self, _sender: &AnyObject) {
                emit(self, TrayEvent::Quit);
            }
        }
    );

    impl MenuDelegate {
        fn new(shared: Arc<Shared>, mtm: MainThreadMarker) -> Retained<Self> {
            let this = mtm.alloc::<Self>().set_ivars(shared);
            // SAFETY: NSObject's `init`, on an object just allocated on the main thread.
            unsafe { msg_send![super(this), init] }
        }
    }

    /// Sends an event from an Objective-C action method. A panic unwinding across the AppKit boundary would abort the
    /// process, so the send is caught here (plan 0.7.C1); a closed receiver is simply ignored.
    fn emit(delegate: &MenuDelegate, event: TrayEvent) {
        let _ = crate::crash::catching(|| {
            let _ = delegate.ivars().events.send(event);
        });
    }

    /// The action selector for an event; matches the selectors on `MenuDelegate`.
    fn event_selector(event: TrayEvent) -> Sel {
        match event {
            TrayEvent::Show => sel!(openTjommie:),
            TrayEvent::Restart => sel!(restartToUpdate:),
            TrayEvent::DownloadUpdate => sel!(downloadUpdate:),
            TrayEvent::Quit => sel!(quitTjommie:),
        }
    }

    /// Rebuilds the menu from the current shared state (plan 0.7.C1). Called on the main thread before the menu is
    /// shown, so it never holds the state lock across an AppKit call. The delegate is the (weakly held) target of every
    /// enabled item; `MacState` keeps it alive.
    fn rebuild_menu(delegate: &MenuDelegate, menu: &NSMenu) {
        let state = {
            let guard = delegate
                .ivars()
                .state
                .lock()
                .unwrap_or_else(PoisonError::into_inner);
            (*guard).clone()
        };
        let mtm = delegate.mtm();
        let target: &AnyObject = delegate;
        menu.removeAllItems();
        for entry in menu_entries(&state) {
            let MenuEntry {
                title,
                enabled,
                event,
            } = entry;
            let Some(title) = title else {
                let separator = NSMenuItem::separatorItem(mtm);
                menu.addItem(&separator);
                continue;
            };
            let action = event.map(event_selector);
            // SAFETY: plain strings, a registered selector (or none), and an empty key equivalent.
            let item = unsafe {
                menu.addItemWithTitle_action_keyEquivalent(
                    &NSString::from_str(&title),
                    action,
                    &NSString::from_str(""),
                )
            };
            item.setEnabled(enabled);
            if let Some(selector) = action {
                // SAFETY: the delegate answers every action selector (they are defined above); the selector is valid.
                unsafe {
                    item.setTarget(Some(target));
                    item.setAction(Some(selector));
                }
            }
            // A disabled info line (or a stray enabled line with no event) keeps a nil target/action: it does nothing.
        }
    }

    /// The template image, 18 pt: a template follows a light or dark menu bar. The tooltip is its accessibility
    /// description, so VoiceOver reads the app's name rather than "image" (plan 0.7.C1).
    pub(super) fn status_image(tip: &NSString) -> Option<Retained<NSImage>> {
        let image = mark(tip).or_else(|| {
            NSImage::imageWithSystemSymbolName_accessibilityDescription(
                &NSString::from_str(SYMBOL),
                Some(tip),
            )
        })?;
        image.setSize(NSSize::new(ICON_POINTS, ICON_POINTS));
        image.setTemplate(true);
        Some(image)
    }

    fn mark(tip: &NSString) -> Option<Retained<NSImage>> {
        // `NSData` and `initWithData:` sit behind objc2 features that aren't enabled, so call the selectors directly.
        // SAFETY: `MARK` is `MARK.len()` readable bytes, which `NSData` copies; `initWithData:` returns nil for bytes
        // it can't read.
        let image: Option<Retained<NSImage>> = unsafe {
            let data: Retained<AnyObject> = msg_send![class!(NSData), dataWithBytes: MARK.as_ptr().cast::<c_void>(), length: MARK.len()];
            msg_send![NSImage::alloc(), initWithData: &*data]
        };
        image.inspect(|image| image.setAccessibilityDescription(Some(tip)))
    }

    /// The macOS menu-bar `Tray` (plan 0.7.C1). AppKit state is held behind `MainThreadBound`; the rest is thread-safe.
    pub struct Tray {
        shared: Arc<Shared>,
        appkit: Mutex<Option<MainThreadBound<MacState>>>,
    }

    // `services` keeps `Tray` in an `Arc` and calls `set_update_state` from the updater's own thread (plan 0.7.C1), so
    // `Tray` must be `Send + Sync`. Prove it here: a regression fails this crate's build, not a later consumer's.
    const _: fn() = || {
        fn assert_send_sync<T: Send + Sync>() {}
        assert_send_sync::<Tray>();
    };

    impl Tray {
        /// Creates the `NSStatusItem` on the system status bar and attaches the menu. Called on the app's main thread;
        /// off it, there is no `MainThreadMarker` and the icon is refused cleanly rather than touching AppKit.
        pub fn start(config: TrayConfig, events: Sender<TrayEvent>) -> Result<Tray, String> {
            let mtm = MainThreadMarker::new()
                .ok_or_else(|| "The menu bar icon must be made on the main thread.".to_string())?;

            let shared = Arc::new(Shared {
                state: Mutex::new(UpdateState::Idle),
                events,
            });

            let status_bar = NSStatusBar::systemStatusBar();
            // `statusItemWithLength:` is gated behind objc2-app-kit's `objc2-core-foundation` feature (not enabled), so
            // call the selector directly. `VARIABLE_LENGTH` is Apple's `NSVariableStatusItemLength`; `msg_send!` returns
            // the retained status item the bar also owns (plan 0.7.C1).
            let status_item: Retained<NSStatusItem> =
                unsafe { msg_send![&*status_bar, statusItemWithLength: VARIABLE_LENGTH] };

            let tip = NSString::from_str(&config.tooltip);
            let image = status_image(&tip);
            if let Some(button) = status_item.button(mtm) {
                button.setImage(image.as_deref());
                button.setToolTip(Some(&tip));
                if image.is_none() {
                    // A build without the SF Symbol catalog still shows a short, clickable title.
                    button.setTitle(&NSString::from_str("T"));
                }
            }

            let menu = NSMenu::new(mtm);
            // Our `setEnabled` is authoritative: AppKit must not re-enable the greyed-out info lines.
            menu.setAutoenablesItems(false);
            let delegate = MenuDelegate::new(Arc::clone(&shared), mtm);
            menu.setDelegate(Some(ProtocolObject::from_ref(&*delegate)));
            rebuild_menu(&delegate, &menu);
            // Assigning a menu is the standard macOS way to show it on a click of the icon; "Open Tjommie" is first.
            status_item.setMenu(Some(&*menu));

            Ok(Tray {
                shared,
                appkit: Mutex::new(Some(MainThreadBound::new(
                    MacState {
                        status_bar,
                        status_item,
                        menu,
                        delegate,
                        image,
                    },
                    mtm,
                ))),
            })
        }

        /// Stores the new state only. The menu is rebuilt lazily by `menuNeedsUpdate:`/`menuWillOpen:` on the main
        /// thread, so this is safe from the updater's thread without dispatching or a main-thread run loop (plan 0.7.C1).
        pub fn set_update_state(&self, state: UpdateState) {
            *self
                .shared
                .state
                .lock()
                .unwrap_or_else(PoisonError::into_inner) = state;
        }

        /// `Added` while the status item exists; `Failed` once `remove`/`Drop` has taken it away.
        pub fn icon_state(&self) -> IconState {
            if self
                .appkit
                .lock()
                .map(|guard| guard.is_some())
                .unwrap_or(false)
            {
                IconState::Added
            } else {
                IconState::Failed
            }
        }

        pub fn icon_added(&self) -> bool {
            self.icon_state() == IconState::Added
        }

        /// A macOS status item has no window handle; 0 keeps the shared signature honest.
        pub fn window(&self) -> isize {
            0
        }

        /// Removes the status item now (plan 0.7.C1). In the app this runs on the main thread from the quit path.
        pub fn remove(&self) {
            self.cleanup_or_leak();
        }

        fn cleanup(&self, mtm: MainThreadMarker) {
            let taken = self
                .appkit
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .take();
            if let Some(bound) = taken {
                let state = bound.into_inner(mtm);
                // SAFETY: on the main thread (`mtm`). The menu lets go of its delegate and the item of its menu first, so
                // nothing messages the delegate as it goes; then the item leaves the bar, before our retains are released.
                state.menu.setDelegate(None);
                state.status_item.setMenu(None);
                state.status_bar.removeStatusItem(&state.status_item);
                // `state` (and all its `Retained` AppKit objects) is dropped here, on the main thread.
                drop(state);
            }
        }

        /// Cleanup that never messages AppKit off the main thread: off it, the state is forgotten (leaked at process
        /// teardown) rather than dropped on the wrong thread. The app's `remove`/`Drop` run on the main thread.
        fn cleanup_or_leak(&self) {
            match MainThreadMarker::new() {
                Some(mtm) => self.cleanup(mtm),
                None => {
                    let taken = self
                        .appkit
                        .lock()
                        .unwrap_or_else(PoisonError::into_inner)
                        .take();
                    if let Some(bound) = taken {
                        std::mem::forget(bound);
                    }
                }
            }
        }
    }

    impl Drop for Tray {
        fn drop(&mut self) {
            self.cleanup_or_leak();
        }
    }
}

/// Any other non-Windows OS: no menu-bar icon. Nothing can make one (it holds an `Infallible`), so every method past
/// `start` is unreachable by construction.
#[cfg(not(any(windows, target_os = "macos")))]
pub struct Tray {
    never: std::convert::Infallible,
}

#[cfg(not(any(windows, target_os = "macos")))]
impl Tray {
    /// Always refused, in words the app can log.
    pub fn start(_config: TrayConfig, _events: Sender<TrayEvent>) -> Result<Tray, String> {
        Err("The menu bar icon is only available on Windows and macOS.".into())
    }

    pub fn set_update_state(&self, _state: UpdateState) {
        match self.never {}
    }

    pub fn icon_state(&self) -> IconState {
        match self.never {}
    }

    pub fn icon_added(&self) -> bool {
        match self.never {}
    }

    pub fn window(&self) -> isize {
        match self.never {}
    }

    pub fn remove(&self) {
        match self.never {}
    }
}

#[cfg(windows)]
struct Shared {
    state: Mutex<UpdateState>,
    events: Sender<TrayEvent>,
    icon: isize,
    tooltip: String,
    icon_state: AtomicU8,
    /// The registered `TaskbarCreated` message: Explorer restarted, so the icon has to be added again.
    taskbar_created: AtomicU32,
    /// The tray's window, once its thread has made it and offered Windows the icon; 0 until then.
    hwnd: AtomicIsize,
    /// Asked to go. A window made after the ask had no `WM_STOP` posted to it, so its thread takes it down.
    stopping: AtomicBool,
}

#[cfg(windows)]
pub struct Tray {
    shared: Arc<Shared>,
    thread: Option<JoinHandle<()>>,
}

#[cfg(windows)]
impl Tray {
    /// Starts the tray's thread, which makes its window, adds the icon and sends what the user picks to `events`. It
    /// returns without waiting for them, as Explorer can take seconds to take an icon (M6 re-review Nit 3): until it has,
    /// the icon is `Pending`. A window that can't be made is logged, and leaves it `Failed`, as a panic on the thread does.
    pub fn start(config: TrayConfig, events: Sender<TrayEvent>) -> Result<Tray, String> {
        let shared = Arc::new(Shared {
            state: Mutex::new(UpdateState::Idle),
            events,
            icon: icon_from(config.icon_png).0 as isize,
            tooltip: config.tooltip,
            icon_state: AtomicU8::new(IconState::Pending.to_u8()),
            taskbar_created: AtomicU32::new(0),
            hwnd: AtomicIsize::new(0),
            stopping: AtomicBool::new(false),
        });
        let thread_shared = Arc::clone(&shared);
        let thread = std::thread::Builder::new()
            .name("tray".into())
            .spawn(move || {
                if catch_unwind(AssertUnwindSafe(|| run(&thread_shared))).is_err() {
                    thread_shared.set_icon(IconState::Failed);
                }
            })
            .map_err(|error| format!("The tray thread could not start: {error}"))?;
        Ok(Tray {
            shared,
            thread: Some(thread),
        })
    }

    /// The menu is built from this when the user opens it.
    pub fn set_update_state(&self, state: UpdateState) {
        if let Ok(mut current) = self.shared.state.lock() {
            *current = state;
        }
    }

    /// Where the icon stands: on its way, taken, or not there.
    pub fn icon_state(&self) -> IconState {
        IconState::from_u8(self.shared.icon_state.load(Ordering::SeqCst))
    }

    /// Whether Windows took the icon (it doesn't when there is no shell, such as in some services).
    pub fn icon_added(&self) -> bool {
        self.icon_state() == IconState::Added
    }

    /// The tray's window, so tests can post it the icon's messages; 0 until its thread has made it.
    pub fn window(&self) -> isize {
        self.shared.hwnd.load(Ordering::SeqCst)
    }

    /// Takes the icon away now, without waiting for the drop: an app that is quitting must not leave its icon in the
    /// notification area until the pointer passes over it. The window goes with it (on its own thread, a moment later).
    pub fn remove(&self) {
        stop(&self.shared);
    }
}

#[cfg(windows)]
impl Shared {
    fn set_icon(&self, state: IconState) {
        self.icon_state.store(state.to_u8(), Ordering::SeqCst);
    }
}

#[cfg(windows)]
impl Drop for Tray {
    fn drop(&mut self) {
        stop(&self.shared);
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

/// Asks the tray's window to go: posted to it once it is made, else taken up by its thread when it makes it. One of the
/// two always sees the other's write, so the ask is never lost.
#[cfg(windows)]
fn stop(shared: &Shared) {
    shared.stopping.store(true, Ordering::SeqCst);
    let hwnd = shared.hwnd.load(Ordering::SeqCst);
    if hwnd != 0 {
        // SAFETY: a window handle of ours; if it is already gone, the post just fails.
        unsafe {
            let _ = PostMessageW(
                Some(HWND(hwnd as *mut c_void)),
                WM_STOP,
                WPARAM(0),
                LPARAM(0),
            );
        }
    }
}

#[cfg(windows)]
fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().chain(std::iter::once(0)).collect()
}

#[cfg(windows)]
fn icon_from(png: Option<&[u8]>) -> HICON {
    // SAFETY: plain Win32 calls with valid arguments; a failure falls back to the stock icon.
    unsafe {
        if let Some(png) = png
            && let Ok(icon) =
                CreateIconFromResourceEx(png, true, 0x0003_0000, 32, 32, LR_DEFAULTCOLOR)
        {
            return icon;
        }
        LoadIconW(None, IDI_APPLICATION).unwrap_or_default()
    }
}

#[cfg(windows)]
fn add_icon(hwnd: HWND, shared: &Shared) {
    let mut data = NOTIFYICONDATAW {
        cbSize: size_of::<NOTIFYICONDATAW>() as u32,
        hWnd: hwnd,
        uID: ICON_ID,
        uFlags: NIF_ICON | NIF_MESSAGE | NIF_TIP,
        uCallbackMessage: WM_TRAY,
        hIcon: HICON(shared.icon as *mut c_void),
        ..Default::default()
    };
    // The tip holds 127 characters and a terminator.
    for (slot, unit) in data
        .szTip
        .iter_mut()
        .zip(wide(&shared.tooltip).into_iter().take(127))
    {
        *slot = unit;
    }
    // SAFETY: `data` is a fully initialised NOTIFYICONDATAW for our own window.
    let added = unsafe { Shell_NotifyIconW(NIM_ADD, &data).as_bool() };
    shared.set_icon(if added {
        IconState::Added
    } else {
        IconState::Failed
    });
    if !added {
        log::warn!("Windows didn't take the tray icon; Tjommie keeps running without it.");
    }
}

#[cfg(windows)]
fn remove_icon(hwnd: HWND) {
    let data = NOTIFYICONDATAW {
        cbSize: size_of::<NOTIFYICONDATAW>() as u32,
        hWnd: hwnd,
        uID: ICON_ID,
        ..Default::default()
    };
    // SAFETY: removes only the icon this window added.
    unsafe {
        let _ = Shell_NotifyIconW(NIM_DELETE, &data);
    }
}

#[cfg(windows)]
static CLASS_COUNTER: AtomicU32 = AtomicU32::new(0);

#[cfg(windows)]
fn run(shared: &Arc<Shared>) {
    let class_name = wide(&format!(
        "TjommieTray-{}-{}",
        std::process::id(),
        CLASS_COUNTER.fetch_add(1, Ordering::SeqCst)
    ));
    // SAFETY: Win32 window creation on this thread; the window and class are destroyed before it ends, and the
    // `Shared` the window procedure reads stays alive (this thread holds an `Arc`) until the window is gone.
    unsafe {
        let instance: HINSTANCE = GetModuleHandleW(None).map(Into::into).unwrap_or_default();
        let class = WNDCLASSW {
            lpfnWndProc: Some(window_proc),
            hInstance: instance,
            lpszClassName: PCWSTR(class_name.as_ptr()),
            ..Default::default()
        };
        if RegisterClassW(&class) == 0 {
            log::warn!("No tray icon: the tray window class could not be registered.");
            shared.set_icon(IconState::Failed);
            return;
        }
        // A hidden top-level window, never shown. Not message-only: `SetForegroundWindow` (which makes the context menu
        // close when the user clicks elsewhere) can't activate a message-only window, and message-only windows don't get
        // broadcasts like `TaskbarCreated`. A tool window stays out of the taskbar and Alt+Tab. Chromium's notify-icon host
        // and the `tray-icon` crate do the same.
        let hwnd = match CreateWindowExW(
            WS_EX_TOOLWINDOW,
            PCWSTR(class_name.as_ptr()),
            w!("Tjommie tray"),
            WS_POPUP,
            0,
            0,
            0,
            0,
            None,
            None,
            Some(instance),
            None,
        ) {
            Ok(hwnd) => hwnd,
            Err(error) => {
                let _ = UnregisterClassW(PCWSTR(class_name.as_ptr()), Some(instance));
                log::warn!("No tray icon: the tray window could not be created: {error}");
                shared.set_icon(IconState::Failed);
                return;
            }
        };
        SetWindowLongPtrW(hwnd, GWLP_USERDATA, Arc::as_ptr(shared) as isize);
        shared.taskbar_created.store(
            RegisterWindowMessageW(w!("TaskbarCreated")),
            Ordering::SeqCst,
        );
        if shared.stopping.load(Ordering::SeqCst) {
            // Asked to go before the icon was offered: there is none.
            shared.set_icon(IconState::Failed);
        } else {
            add_icon(hwnd, shared);
        }
        shared.hwnd.store(hwnd.0 as isize, Ordering::SeqCst);
        // Asked to go before the window was known: no `WM_STOP` was posted, so it goes now.
        if shared.stopping.load(Ordering::SeqCst) {
            let _ = DestroyWindow(hwnd);
        }
        let mut message = MSG::default();
        while GetMessageW(&mut message, None, 0, 0).0 > 0 {
            let _ = TranslateMessage(&message);
            DispatchMessageW(&message);
        }
        let _ = UnregisterClassW(PCWSTR(class_name.as_ptr()), Some(instance));
    }
}

/// A panic must not cross the window procedure, so everything runs inside `catch_unwind`.
#[cfg(windows)]
unsafe extern "system" fn window_proc(
    hwnd: HWND,
    message: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    let handled = catch_unwind(AssertUnwindSafe(|| handle(hwnd, message, lparam)));
    match handled {
        Ok(Some(result)) => result,
        // SAFETY: the default procedure for the message we were given.
        _ => unsafe { DefWindowProcW(hwnd, message, wparam, lparam) },
    }
}

#[cfg(windows)]
fn handle(hwnd: HWND, message: u32, lparam: LPARAM) -> Option<LRESULT> {
    // SAFETY: set in `run` to an `Arc<Shared>` that outlives the window; null before that.
    let shared = unsafe {
        let pointer = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *const Shared;
        pointer.as_ref()?
    };
    if message == WM_TRAY {
        match lparam.0 as u32 & 0xFFFF {
            WM_LBUTTONUP => {
                let _ = shared.events.send(TrayEvent::Show);
            }
            WM_RBUTTONUP => open_menu(hwnd, shared),
            _ => {}
        }
        return Some(LRESULT(0));
    }
    if message == WM_STOP {
        // SAFETY: destroys this thread's own window, from this thread.
        let _ = unsafe { DestroyWindow(hwnd) };
        return Some(LRESULT(0));
    }
    if message == WM_CLOSE {
        // Nobody of ours asks this way: a stray close must not take the icon away.
        return Some(LRESULT(0));
    }
    if message == WM_DESTROY {
        remove_icon(hwnd);
        // The icon is gone, so the tray stops saying the window can be brought back from it.
        shared.set_icon(IconState::Failed);
        // SAFETY: ends this thread's message loop.
        unsafe { PostQuitMessage(0) };
        return Some(LRESULT(0));
    }
    let taskbar_created = shared.taskbar_created.load(Ordering::SeqCst);
    if taskbar_created != 0 && message == taskbar_created {
        add_icon(hwnd, shared);
        return Some(LRESULT(0));
    }
    None
}

#[cfg(windows)]
fn open_menu(hwnd: HWND, shared: &Shared) {
    let state = shared
        .state
        .lock()
        .map(|state| state.clone())
        .unwrap_or(UpdateState::Unsupported);
    // SAFETY: a popup menu made and destroyed here; the label buffers outlive each AppendMenuW call.
    unsafe {
        let Ok(menu) = CreatePopupMenu() else { return };
        for item in menu_items(&state) {
            let (flags, id) = match &item {
                TrayItem::Open => (MF_STRING, ID_OPEN),
                TrayItem::Separator => (MF_SEPARATOR, 0),
                TrayItem::RestartToUpdate { .. } => (MF_STRING, ID_RESTART),
                // Windows' updater installs its own updates and never reports one only to download.
                TrayItem::DownloadUpdate { .. } => continue,
                TrayItem::Info(_) => (MF_STRING | MF_GRAYED, ID_INFO),
                TrayItem::Quit => (MF_STRING, ID_QUIT),
            };
            let label = wide(&item.label().unwrap_or_default());
            let _ = AppendMenuW(menu, flags, id, PCWSTR(label.as_ptr()));
        }
        let mut point = POINT::default();
        let _ = GetCursorPos(&mut point);
        // Without this the menu doesn't close when the user clicks elsewhere.
        let _ = SetForegroundWindow(hwnd);
        let command = TrackPopupMenu(
            menu,
            TPM_RETURNCMD | TPM_RIGHTBUTTON,
            point.x,
            point.y,
            None,
            hwnd,
            None,
        );
        let _ = PostMessageW(Some(hwnd), WM_NULL, WPARAM(0), LPARAM(0));
        let _ = DestroyMenu(menu);
        if let Some(event) = event_for_command(command.0 as usize) {
            let _ = shared.events.send(event);
        }
    }
}

#[cfg(test)]
mod tests {
    #[cfg(windows)]
    use std::sync::mpsc::channel;
    #[cfg(windows)]
    use std::time::Duration;

    use super::*;

    fn labels(state: &UpdateState) -> Vec<String> {
        menu_items(state)
            .iter()
            .map(|item| item.label().unwrap_or_else(|| "separator".into()))
            .collect()
    }

    /// The menu bar mark is a template: 36 x 36 (18 pt at 2x), black with the shape in its alpha, the art filling 16
    /// of the 18 pt. Its generator stores the pixels unpacked, so no decoder is needed.
    #[test]
    fn the_menu_bar_mark_is_a_black_36_px_template_with_its_art_inside_16_points() {
        let png: &[u8] = include_bytes!("../../../../design/menubar-mark@2x.png");
        assert_eq!(&png[..8], b"\x89PNG\r\n\x1a\n");
        // 36 wide, 36 high, 8 bits, RGBA, not interlaced.
        assert_eq!(&png[12..29], b"IHDR\0\0\0\x24\0\0\0\x24\x08\x06\0\0\0");
        let be = |at: usize| u32::from_be_bytes([png[at], png[at + 1], png[at + 2], png[at + 3]]);
        let (mut at, mut packed) = (8, Vec::new());
        while at < png.len() {
            let length = be(at) as usize;
            if &png[at + 4..at + 8] == b"IDAT" {
                packed.extend_from_slice(&png[at + 8..at + 8 + length]);
            }
            at += 12 + length;
        }
        // zlib: two bytes of header, then stored blocks, the last one marked.
        let (mut at, mut rows) = (2, Vec::new());
        loop {
            let head = packed[at];
            assert_eq!(head & 0b110, 0, "a stored block");
            let length = usize::from(u16::from_le_bytes([packed[at + 1], packed[at + 2]]));
            rows.extend_from_slice(&packed[at + 5..at + 5 + length]);
            at += 5 + length;
            if head & 1 == 1 {
                break;
            }
        }
        assert_eq!(rows.len(), 36 * (1 + 36 * 4));
        let (mut xs, mut ys, mut solid, mut clear) = (Vec::new(), Vec::new(), 0, 0);
        for (y, row) in rows.chunks(1 + 36 * 4).enumerate() {
            assert_eq!(row[0], 0, "row {y} has no filter");
            for (x, pixel) in row[1..].chunks(4).enumerate() {
                assert_eq!(pixel[..3], [0, 0, 0], "black at {x},{y}");
                if pixel[3] > 0 {
                    xs.push(x);
                    ys.push(y);
                }
                solid += usize::from(pixel[3] == 255);
                clear += usize::from(pixel[3] == 0);
            }
        }
        assert!(
            solid > 200 && clear > 400,
            "a shape: {solid} solid, {clear} clear"
        );
        let span = |all: &[usize]| {
            let (low, high) = (all.iter().min().copied(), all.iter().max().copied());
            low.zip(high).expect("something is drawn")
        };
        let ((left, right), (top, bottom)) = (span(&xs), span(&ys));
        assert!(left >= 2 && top >= 2 && right <= 33 && bottom <= 33);
        assert_eq!((right - left).max(bottom - top) + 1, 32);
    }

    /// On a Mac the status item draws that mark (not the SF Symbol it falls back to), 18 pt, as a template.
    #[cfg(target_os = "macos")]
    #[test]
    fn the_menu_bar_draws_tjommies_mark_as_an_18_point_template() {
        use objc2::msg_send;
        use objc2::rc::Retained;
        use objc2::runtime::AnyObject;
        use objc2_foundation::NSString;

        let tip = NSString::from_str("Tjommie");
        let image = mac::status_image(&tip).expect("an image");
        assert!(image.isTemplate());
        assert_eq!((image.size().width, image.size().height), (18., 18.));
        // SAFETY: `representations` is an array of image reps, and `pixelsWide` an `NSInteger` of each.
        let wide: isize = unsafe {
            let reps: Retained<AnyObject> = msg_send![&*image, representations];
            let first: Retained<AnyObject> = msg_send![&*reps, objectAtIndex: 0usize];
            msg_send![&*first, pixelsWide]
        };
        assert_eq!(wide, 36);
        let said = image
            .accessibilityDescription()
            .map(|said| said.to_string());
        assert_eq!(said.as_deref(), Some("Tjommie"));
    }

    #[cfg(windows)]
    fn config() -> TrayConfig {
        TrayConfig {
            tooltip: "Tjommie RS test".into(),
            icon_png: None,
        }
    }

    /// A tray for a test, once its thread has made its window and offered the icon (`start` doesn't wait for them).
    #[cfg(windows)]
    fn started(events: Sender<TrayEvent>) -> Tray {
        let tray = Tray::start(config(), events).unwrap();
        let begun = std::time::Instant::now();
        while tray.window() == 0 {
            assert!(
                begun.elapsed() < Duration::from_secs(5),
                "the tray's window was never made"
            );
            std::thread::sleep(Duration::from_millis(10));
        }
        tray
    }

    /// Plan 0.7.U1 and 0.7.C1: a Mac's menu bar menu offers the newer release's disk image once one is available.
    #[test]
    fn an_available_update_offers_its_download() {
        let available = UpdateState::Available {
            version: "0.7.2".into(),
            download_url: "https://github.com/owner/repo/releases/download/v0.7.2/Tjommie.dmg"
                .into(),
        };
        assert_eq!(
            labels(&available),
            [
                "Open Tjommie",
                "separator",
                "Download v0.7.2",
                "Quit Tjommie"
            ]
        );
        assert_eq!(
            menu_items(&available)[2],
            TrayItem::DownloadUpdate {
                version: "0.7.2".into()
            }
        );
    }

    // `updater.test.ts` "shows restart in the tray only after an update is ready".
    #[test]
    fn menu_items_follow_update_state() {
        assert_eq!(
            labels(&UpdateState::Idle),
            ["Open Tjommie", "separator", "Quit Tjommie"]
        );
        assert_eq!(
            labels(&UpdateState::Ready {
                version: "0.3.1".into()
            }),
            [
                "Open Tjommie",
                "separator",
                "Restart to update to v0.3.1",
                "Quit Tjommie"
            ]
        );
        assert_eq!(
            labels(&UpdateState::Error {
                message: SHUTDOWN_FAILURE.into()
            }),
            [
                "Open Tjommie",
                "separator",
                "Couldn't install the update",
                "Quit Tjommie"
            ]
        );
        // The raw error text, which can carry request headers, is never shown.
        let http = UpdateState::Error {
            message: "Cannot download update\nHeaders: { authorization: secret }".into(),
        };
        assert_eq!(labels(&http)[2], "Couldn't check for updates");
        assert!(matches!(menu_items(&http)[2], TrayItem::Info(_)));
        for state in [
            UpdateState::Checking,
            UpdateState::None,
            UpdateState::Downloading { percent: 4.0 },
            UpdateState::Unsupported,
        ] {
            assert_eq!(labels(&state).len(), 3);
        }
    }

    /// Plan 0.7.C1: the (title, enabled, event) mapping is pure, so it is pinned on every OS without a main-thread
    /// run loop. `DownloadUpdate` must reach `TrayEvent::DownloadUpdate`, and Info lines must be greyed out.
    #[test]
    fn every_tray_item_maps_to_a_title_enabled_and_event() {
        use TrayEvent::{DownloadUpdate, Quit, Restart, Show};
        let entries: Vec<MenuEntry> = [
            TrayItem::Open,
            TrayItem::Separator,
            TrayItem::RestartToUpdate {
                version: "1.2.3".into(),
            },
            TrayItem::DownloadUpdate {
                version: "0.7.2".into(),
            },
            TrayItem::Info("Couldn't check for updates"),
            TrayItem::Quit,
        ]
        .iter()
        .map(entry_for)
        .collect();
        assert_eq!(
            entries,
            vec![
                MenuEntry {
                    title: Some("Open Tjommie".into()),
                    enabled: true,
                    event: Some(Show),
                },
                MenuEntry {
                    title: None,
                    enabled: false,
                    event: None,
                },
                MenuEntry {
                    title: Some("Restart to update to v1.2.3".into()),
                    enabled: true,
                    event: Some(Restart),
                },
                MenuEntry {
                    title: Some("Download v0.7.2".into()),
                    enabled: true,
                    event: Some(DownloadUpdate),
                },
                MenuEntry {
                    title: Some("Couldn't check for updates".into()),
                    enabled: false,
                    event: None,
                },
                MenuEntry {
                    title: Some("Quit Tjommie".into()),
                    enabled: true,
                    event: Some(Quit),
                },
            ]
        );
    }

    /// Plan 0.7.C1: the whole menu for an available Mac update offers its download, and an update error is a greyed-out
    /// info line that sends nothing. Both come from the same pure mapping the AppKit menu is built from.
    #[test]
    fn menu_entries_follow_the_update_state() {
        let available = UpdateState::Available {
            version: "0.7.2".into(),
            download_url: "https://github.com/owner/repo/releases/download/v0.7.2/Tjommie.dmg"
                .into(),
        };
        let entries = menu_entries(&available);
        assert_eq!(entries.len(), 4);
        assert_eq!(entries[2].title.as_deref(), Some("Download v0.7.2"));
        assert_eq!(entries[2].event, Some(TrayEvent::DownloadUpdate));
        assert!(entries[2].enabled);

        let error = UpdateState::Error {
            message: SHUTDOWN_FAILURE.into(),
        };
        let entries = menu_entries(&error);
        assert_eq!(
            entries[2].title.as_deref(),
            Some("Couldn't install the update")
        );
        assert!(!entries[2].enabled, "info lines are greyed out");
        assert_eq!(entries[2].event, None);

        // The plain idle menu: Open, a separator, Quit.
        let idle = menu_entries(&UpdateState::Idle);
        assert_eq!(idle.len(), 3);
        assert_eq!(idle[0].event, Some(TrayEvent::Show));
        assert_eq!(idle[1].title, None);
        assert_eq!(idle[2].event, Some(TrayEvent::Quit));
    }

    #[test]
    fn the_still_running_hint_shows_once_ever() {
        let user_data = tempfile::tempdir().unwrap();
        let mut shown = Vec::new();
        let mut show = |title: &str, body: &str| {
            shown.push((title.to_string(), body.to_string()));
            true
        };
        assert!(hint_once(user_data.path(), &mut show));
        assert!(!hint_once(user_data.path(), &mut show));
        assert_eq!(shown.len(), 1);
        assert_eq!(shown[0].0, "Tjommie is still running");
        assert_eq!(shown[0].1, HINT_BODY);
        assert!(user_data.path().join("tray-hint-shown").exists());
        // A folder that can't be made (a file is in the way) means no hint, not a hint on every close.
        let blocked = user_data.path().join("blocked");
        std::fs::write(&blocked, b"a file").unwrap();
        assert!(!hint_once(&blocked.join("sub"), |_, _| panic!(
            "must not show"
        )));
    }

    /// Plan 0.7.C1: on a Mac, a first-close notice that failed or was denied (show returned false) must not write the
    /// marker, so the next close tries again; once accepted (show returns true), the marker is written and it never
    /// repeats. A folder that cannot be created never shows or loops.
    #[test]
    fn mac_still_running_hint_writes_marker_only_after_showing() {
        let user_data = tempfile::tempdir().unwrap();
        let marker = user_data.path().join(HINT_MARKER);
        let refused = hint_once_for(user_data.path(), true, |title, body| {
            assert_eq!(title, HINT_TITLE);
            assert_eq!(body, HINT_BODY_MAC);
            assert!(
                !marker.exists(),
                "marker must not be written before showing on a Mac"
            );
            false
        });
        assert!(!refused);
        assert!(
            !marker.exists(),
            "refused notice must not write marker on a Mac"
        );
        assert!(
            std::fs::read_dir(user_data.path())
                .unwrap()
                .next()
                .is_none(),
            "writable probe sibling must be removed"
        );

        let shown = hint_once_for(user_data.path(), true, |title, body| {
            assert_eq!(title, HINT_TITLE);
            assert_eq!(body, HINT_BODY_MAC);
            assert!(
                !marker.exists(),
                "marker is written only after show returns true"
            );
            true
        });
        assert!(shown);
        assert!(marker.exists(), "accepted notice writes marker on a Mac");
        assert!(!hint_once_for(user_data.path(), true, |_, _| panic!(
            "must not show again"
        )));

        let blocked = user_data.path().join("blocked");
        std::fs::write(&blocked, b"a file").unwrap();
        assert!(!hint_once_for(&blocked.join("sub"), true, |_, _| panic!(
            "must not show when marker folder cannot be created"
        )));
    }

    /// Windows 0.7.0 rule: the marker is written before showing, so even a refused toast is never repeated.
    #[test]
    fn windows_still_running_hint_writes_marker_even_when_show_fails() {
        let refused = tempfile::tempdir().unwrap();
        let refused_marker = refused.path().join(HINT_MARKER);
        assert!(!hint_once_for(refused.path(), false, |title, body| {
            assert_eq!(title, HINT_TITLE);
            assert_eq!(body, HINT_BODY_WINDOWS);
            assert!(
                refused_marker.exists(),
                "Windows writes the marker before showing"
            );
            false
        }));
        assert!(refused_marker.exists());
        assert!(!hint_once_for(refused.path(), false, |_, _| panic!(
            "must not show again"
        )));

        let accepted = tempfile::tempdir().unwrap();
        assert!(hint_once_for(accepted.path(), false, |title, body| {
            assert_eq!(title, HINT_TITLE);
            assert_eq!(body, HINT_BODY_WINDOWS);
            true
        }));
        assert!(accepted.path().join(HINT_MARKER).exists());
        assert!(!hint_once_for(accepted.path(), false, |_, _| panic!(
            "must not show again"
        )));

        let blocked = accepted.path().join("blocked");
        std::fs::write(&blocked, b"a file").unwrap();
        assert!(!hint_once_for(&blocked.join("sub"), false, |_, _| panic!(
            "must not show when marker cannot be written"
        )));
    }

    #[cfg(unix)]
    #[test]
    fn mac_still_running_hint_does_not_show_in_a_read_only_folder() {
        use std::os::unix::fs::PermissionsExt as _;

        struct RestoreWritable(std::path::PathBuf);
        impl Drop for RestoreWritable {
            fn drop(&mut self) {
                let _ = std::fs::set_permissions(&self.0, std::fs::Permissions::from_mode(0o755));
            }
        }

        let readonly = tempfile::tempdir().unwrap();
        let dir = readonly.path().to_path_buf();
        std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o555)).unwrap();
        let _restore = RestoreWritable(dir.clone());

        assert!(!hint_once_for(&dir, true, |_, _| panic!(
            "must not show when marker folder is read-only"
        )));
        assert!(!dir.join(HINT_MARKER).exists());
    }

    /// Plan 0.7.C1: the Mac still-running notice names the Dock, menu bar and Command-Q; Windows keeps its 0.7.0 words.
    #[test]
    fn mac_and_windows_still_running_hints_name_their_own_chrome() {
        assert_eq!(
            HINT_BODY_WINDOWS,
            "Your agents and routines keep working. Quit from the Tjommie icon in the taskbar tray."
        );
        assert!(HINT_BODY_MAC.contains("Dock"));
        assert!(HINT_BODY_MAC.contains("menu bar"));
        assert!(HINT_BODY_MAC.contains("Command-Q"));
        assert!(!HINT_BODY_MAC.contains("taskbar"));
        let expected = if cfg!(target_os = "macos") {
            HINT_BODY_MAC
        } else {
            HINT_BODY_WINDOWS
        };
        assert_eq!(HINT_BODY, expected);
    }

    #[test]
    #[cfg(windows)]
    fn a_picked_menu_command_becomes_an_event() {
        assert_eq!(event_for_command(ID_OPEN), Some(TrayEvent::Show));
        assert_eq!(event_for_command(ID_RESTART), Some(TrayEvent::Restart));
        assert_eq!(event_for_command(ID_QUIT), Some(TrayEvent::Quit));
        // The greyed-out line, a dismissed menu (0) and anything else do nothing.
        assert_eq!(event_for_command(ID_INFO), None);
        assert_eq!(event_for_command(0), None);
    }

    // Review finding 2. The right-click menu is owned by the tray's window, and `SetForegroundWindow` (which is what makes the
    // menu close when the user clicks elsewhere) can only activate a top-level window. A message-only window is a child of
    // the hidden Message window, never top-level, and also never receives broadcasts such as `TaskbarCreated` (which is how
    // the icon comes back after Explorer restarts). So the window is a hidden top-level tool window: never shown, absent
    // from the taskbar and Alt+Tab. That a click outside really closes the menu needs real input: the owner's check.
    #[test]
    #[cfg(windows)]
    fn the_tray_window_is_a_hidden_top_level_tool_window() {
        use windows::Win32::UI::WindowsAndMessaging::{
            EnumWindows, GA_PARENT, GWL_EXSTYLE, GetAncestor, GetDesktopWindow, GetWindowLongPtrW,
            IsWindowVisible, WS_EX_TOOLWINDOW,
        };
        use windows::core::BOOL;
        unsafe extern "system" fn collect(window: HWND, found: LPARAM) -> BOOL {
            // SAFETY: `found` is the address of the Vec the test passes below, alive for the whole EnumWindows call.
            let windows = unsafe { &mut *(found.0 as *mut Vec<isize>) };
            windows.push(window.0 as isize);
            BOOL(1)
        }
        let (events, _received) = channel();
        let tray = started(events);
        let window = HWND(tray.window() as *mut c_void);
        // SAFETY: queries about the window this test owns, and one enumeration into a Vec that outlives it.
        unsafe {
            // A child of the desktop (top-level), not of the Message window; never shown.
            assert_eq!(GetAncestor(window, GA_PARENT), GetDesktopWindow());
            assert!(!IsWindowVisible(window).as_bool());
            assert_ne!(
                GetWindowLongPtrW(window, GWL_EXSTYLE) as u32 & WS_EX_TOOLWINDOW.0,
                0
            );
            // Top-level windows, visible or not, are what broadcasts reach; message-only windows are not among them.
            let mut top_level: Vec<isize> = Vec::new();
            EnumWindows(Some(collect), LPARAM(&raw mut top_level as isize)).unwrap();
            assert!(
                top_level.contains(&tray.window()),
                "the tray window must be enumerable as top-level"
            );
        }
    }

    /// Re-review Nit 1: a WM_CLOSE from outside (nothing of ours posts one) must not destroy the tray's window, which would
    /// take the icon with it while the app still hides on close for want of a way back.
    #[test]
    #[cfg(windows)]
    fn a_close_from_outside_does_not_take_the_tray_away() {
        use windows::Win32::UI::WindowsAndMessaging::IsWindow;
        let (events, _received) = channel();
        let tray = started(events);
        let window = HWND(tray.window() as *mut c_void);
        // SAFETY: posts to, and asks about, the window this test owns.
        unsafe { PostMessageW(Some(window), WM_CLOSE, WPARAM(0), LPARAM(0)) }.unwrap();
        // The message has been handled once a later one posted behind it has.
        unsafe { PostMessageW(Some(window), WM_NULL, WPARAM(0), LPARAM(0)) }.unwrap();
        std::thread::sleep(Duration::from_millis(300));
        assert!(
            // SAFETY: a query about the window this test owns.
            unsafe { IsWindow(Some(window)).as_bool() },
            "a foreign WM_CLOSE destroyed the tray window"
        );
        drop(tray);
        assert!(
            // SAFETY: a query about a window handle, which is safe to ask of one that is gone.
            !unsafe { IsWindow(Some(window)).as_bool() },
            "dropping the tray left its window"
        );
    }

    /// Re-review Nit 7: the icon of an app that is quitting is removed when it asks, not whenever the process is torn down.
    /// M6 re-review Nit 3: `start` doesn't wait for the window, so the ask can come before the window is made; it goes
    /// once it is.
    #[test]
    #[cfg(windows)]
    fn removing_the_tray_takes_its_icon_and_window_away_at_once() {
        use windows::Win32::UI::WindowsAndMessaging::IsWindow;
        let (events, _received) = channel();
        let tray = Tray::start(config(), events).unwrap();
        tray.remove();
        // The window is made either way, and taken down.
        let gone = || {
            let window = tray.window();
            // SAFETY: a query about a window handle, which is safe to ask of one that is gone.
            window != 0 && !unsafe { IsWindow(Some(HWND(window as *mut c_void))).as_bool() }
        };
        let begun = std::time::Instant::now();
        while !gone() {
            assert!(
                begun.elapsed() < Duration::from_secs(5),
                "the tray window was still there after remove()"
            );
            std::thread::sleep(Duration::from_millis(20));
        }
        assert!(!tray.icon_added(), "the tray still says it has an icon");
        drop(tray);
    }

    // Posts the icon's own callback messages to the real window. A click on the actual icon is the owner's check
    // (phase3-checklist.md, M6).
    #[test]
    #[cfg(windows)]
    fn a_left_click_on_the_icon_shows_the_window() {
        let (events, received) = channel();
        let tray = started(events);
        // A machine with no desktop shell (a CI runner, a service) can't take the icon; the routing below doesn't need it.
        if std::env::var_os("CI").is_none() {
            assert!(
                tray.icon_added(),
                "Windows should take a notification-area icon"
            );
        }
        tray.set_update_state(UpdateState::Ready {
            version: "9.9.9".into(),
        });
        let post = |mouse: u32| {
            // SAFETY: posts to the window this test owns.
            unsafe {
                PostMessageW(
                    Some(HWND(tray.window() as *mut c_void)),
                    WM_TRAY,
                    WPARAM(ICON_ID as usize),
                    LPARAM(mouse as isize),
                )
            }
            .unwrap();
        };
        post(WM_LBUTTONUP);
        assert_eq!(
            received.recv_timeout(Duration::from_secs(5)).unwrap(),
            TrayEvent::Show
        );
        // Other mouse messages (a move, a press without its release) do nothing.
        post(0x0200);
        post(0x0201);
        post(WM_LBUTTONUP);
        assert_eq!(
            received.recv_timeout(Duration::from_secs(5)).unwrap(),
            TrayEvent::Show
        );
        assert!(received.try_recv().is_err());
        drop(tray);
        // The thread has stopped and dropped its sender: nothing more will arrive.
        assert!(received.recv_timeout(Duration::from_millis(200)).is_err());
    }
}
