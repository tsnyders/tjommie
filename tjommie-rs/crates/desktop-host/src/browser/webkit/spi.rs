//! WebKit's private calls the agent browser leans on, and the start-up check of each (plan B1 "Start-up SPI check").
//! Every call goes through [`responds`] first, so a macOS that drops one degrades instead of crashing. The test hook
//! [`HIDE_ENV`] (a comma-separated list of selectors) makes the helper act as if those selectors were missing.

use std::ffi::CStr;
use std::panic::AssertUnwindSafe;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

use objc2::runtime::{AnyClass, AnyObject, Bool, Imp, MessageReceiver as _, Sel};
use objc2::{ClassType as _, msg_send, sel};
use objc2_app_kit::NSEvent;
use objc2_web_kit::{WKWebView, WKWebsiteDataStore};

use super::wire::SpiReport;

/// Selectors the helper must treat as missing (a test hook): `TJOMMIE_WEBKIT_SPI_HIDE=_simulateMouseMove:`.
pub const HIDE_ENV: &str = "TJOMMIE_WEBKIT_SPI_HIDE";

/// Turns off WebKit's own "is the window covered" check, so a covered invisible page keeps its frame rate.
pub(super) const OCCLUSION: &CStr = c"_setWindowOcclusionDetectionEnabled:";
/// A mouse move WebKit handles as the real mouse's (`:hover`, trusted `mouseover`), without a tracking area.
pub(super) const HOVER: &CStr = c"_simulateMouseMove:";
/// The page's WebContent process id.
pub(super) const PID: &CStr = c"_webProcessIdentifier";
/// Runs a block once WebKit has handled every mouse event it queued for the page.
pub(super) const MOUSE_DONE: &CStr = c"_doAfterProcessingAllPendingMouseEvents:";
/// Writes the data store's cookies to disk now, rather than when WebKit gets round to it.
pub(super) const COOKIE_FLUSH: &CStr = c"_flushCookiesToDiskWithCompletionHandler:";
/// Closes the page at once, so its WebContent process ends without waiting for the view to be freed.
pub(super) const CLOSE: &CStr = c"_close";
const BUTTONS: &CStr = c"pressedMouseButtons";

/// The engine the desktop picks from a helper's report (plan B1 "Engine switch").
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Choice {
    /// WebKit at full speed, with hover.
    WebKit,
    /// WebKit with pages slowed while not shown and no hover; the panel says so. B4 tries Chrome before this.
    Degraded,
}

/// Occlusion and hover both work → WebKit; otherwise degraded.
pub fn choose(spi: &SpiReport) -> Choice {
    if spi.occlusion && spi.hover {
        Choice::WebKit
    } else {
        Choice::Degraded
    }
}

fn hidden(name: &CStr) -> bool {
    std::env::var(HIDE_ENV).is_ok_and(|hide| {
        hide.split(',')
            .any(|selector| selector.trim().as_bytes() == name.to_bytes())
    })
}

/// Whether `object` answers `name` (and the test hook does not hide it).
pub(super) fn responds(object: &AnyObject, name: &CStr) -> bool {
    if hidden(name) {
        return false;
    }
    let selector = Sel::register(name);
    // SAFETY: `respondsToSelector:` is NSObject's, and every object passed here is an NSObject.
    unsafe { msg_send![object, respondsToSelector: selector] }
}

fn instances_respond(class: &AnyClass, name: &CStr) -> bool {
    !hidden(name) && class.responds_to(Sel::register(name))
}

fn class_responds(class: &AnyClass, name: &CStr) -> bool {
    !hidden(name) && class.class_method(Sel::register(name)).is_some()
}

/// Sends a private `-set…:(BOOL)` switch if the object answers it. Debug builds check the argument types and panic on
/// a mismatch; that is caught, and the switch counts as not set.
pub(super) fn set_flag(object: &AnyObject, name: &CStr, value: bool) -> bool {
    if !responds(object, name) {
        return false;
    }
    let selector = Sel::register(name);
    std::panic::catch_unwind(AssertUnwindSafe(|| {
        // SAFETY: the object answers the selector, a `-(void)set…:(BOOL)` setter.
        unsafe { object.send_message::<(Bool,), ()>(selector, (Bool::new(value),)) }
    }))
    .is_ok()
}

/// Keeps `view` at full speed while its window is covered (plan §3 "Window placement per need").
pub(super) fn occlusion_off(view: &WKWebView) {
    let object: &AnyObject = view;
    set_flag(object, OCCLUSION, false);
}

/// The page's WebContent process, if WebKit says.
pub(super) fn web_pid(view: &WKWebView) -> Option<i32> {
    let object: &AnyObject = view;
    if !responds(object, PID) {
        return None;
    }
    // SAFETY: the view answers `_webProcessIdentifier`, a `-(pid_t)` getter.
    let pid: i32 = unsafe { msg_send![object, _webProcessIdentifier] };
    (pid > 0).then_some(pid)
}

/// The buttons `+[NSEvent pressedMouseButtons]` reports once [`swap_buttons`] ran: 1 left, 2 right, 4 middle.
static PRESSED: AtomicUsize = AtomicUsize::new(0);
static SWAPPED: AtomicBool = AtomicBool::new(false);

/// Stands in for `+[NSEvent pressedMouseButtons]`: WebKit fills `MouseEvent.buttons` from it, so a synthetic drag
/// would report 0 without it.
extern "C-unwind" fn pressed_mouse_buttons(_class: *const AnyClass, _selector: Sel) -> usize {
    PRESSED.load(Ordering::Relaxed)
}

/// What the synthetic mouse holds now.
pub(super) fn set_pressed(buttons: usize) {
    PRESSED.store(buttons, Ordering::Relaxed);
}

/// Puts [`pressed_mouse_buttons`] in place of AppKit's, once per process (the helper has no real mouse to report).
/// `true` when a value set here reads back through `NSEvent`.
pub(super) fn swap_buttons() -> bool {
    if hidden(BUTTONS) {
        return false;
    }
    if !SWAPPED.load(Ordering::Relaxed) {
        let Some(method) = NSEvent::class().class_method(sel!(pressedMouseButtons)) else {
            return false;
        };
        // SAFETY: the replacement has the method's C signature, `+(NSUInteger)pressedMouseButtons`.
        let fake = unsafe {
            std::mem::transmute::<extern "C-unwind" fn(*const AnyClass, Sel) -> usize, Imp>(
                pressed_mouse_buttons,
            )
        };
        // SAFETY: as above; the original is not needed again in this process.
        unsafe { method.set_implementation(fake) };
        SWAPPED.store(true, Ordering::Relaxed);
    }
    let before = PRESSED.load(Ordering::Relaxed);
    set_pressed(5);
    let read_back = NSEvent::pressedMouseButtons();
    set_pressed(before);
    read_back == 5
}

/// Native drag sessions WebKit asked AppKit for since [`block_native_drags`] ran.
static DRAG_SESSIONS: AtomicUsize = AtomicUsize::new(0);
static DRAGS_BLOCKED: AtomicBool = AtomicBool::new(false);

/// Stands in for `-[NSView beginDraggingSessionWithItems:event:source:]` on `WKWebView`: counts the request and starts
/// nothing. A real session would follow the person's own cursor until they click.
extern "C-unwind" fn begin_dragging_session(
    _view: *mut AnyObject,
    _selector: Sel,
    _items: *mut AnyObject,
    _event: *mut AnyObject,
    _source: *mut AnyObject,
) -> *mut AnyObject {
    refuse_native_drag();
    std::ptr::null_mut()
}

/// Counts a native drag WebKit asked for and was refused (here or by the agent window's `dragImage:…`).
pub(super) fn refuse_native_drag() {
    DRAG_SESSIONS.fetch_add(1, Ordering::Relaxed);
}

/// Gives `WKWebView` its own `beginDraggingSessionWithItems:event:source:` that starts no AppKit drag session, once per
/// process. An HTML5 drag a page starts from synthetic mouse events then fires a trusted `dragstart` and no `drop`;
/// the tools use the script fallback for drag and drop (plan B1 drag verdict).
pub(super) fn block_native_drags() -> bool {
    if DRAGS_BLOCKED.swap(true, Ordering::Relaxed) {
        return true;
    }
    // SAFETY: the replacement has the method's C signature, `-(NSDraggingSession *)beginDraggingSessionWithItems:
    // (NSArray *)items event:(NSEvent *)event source:(id)source`, and returns nil, which AppKit callers accept.
    let added = unsafe {
        let imp = std::mem::transmute::<
            extern "C-unwind" fn(
                *mut AnyObject,
                Sel,
                *mut AnyObject,
                *mut AnyObject,
                *mut AnyObject,
            ) -> *mut AnyObject,
            Imp,
        >(begin_dragging_session);
        let class = std::ptr::from_ref::<AnyClass>(WKWebView::class()).cast_mut();
        objc2::ffi::class_addMethod(
            class,
            sel!(beginDraggingSessionWithItems:event:source:),
            imp,
            c"@@:@@@".as_ptr(),
        )
    };
    added.as_bool()
}

/// How many native drag sessions WebKit asked for (and [`block_native_drags`] refused).
pub(super) fn native_drag_requests() -> usize {
    DRAG_SESSIONS.load(Ordering::Relaxed)
}

/// The start-up check, before any page opens. `drag` stays false: the private drag call is only tried by the
/// `--probe` run (an exception there must not take the helper down), and is not adopted in B1.
pub(super) fn report() -> SpiReport {
    let view = WKWebView::class();
    let stores = WKWebsiteDataStore::class();
    SpiReport {
        occlusion: instances_respond(view, OCCLUSION),
        hover: instances_respond(view, HOVER),
        buttons: swap_buttons(),
        drag: false,
        stores: class_responds(stores, c"dataStoreForIdentifier:")
            && class_responds(stores, c"fetchAllDataStoreIdentifiers:"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn all() -> SpiReport {
        SpiReport {
            occlusion: true,
            hover: true,
            buttons: true,
            drag: false,
            stores: true,
        }
    }

    #[test]
    fn occlusion_and_hover_pick_webkit_and_either_missing_degrades() {
        assert_eq!(choose(&all()), Choice::WebKit);
        let no_hover = SpiReport {
            hover: false,
            ..all()
        };
        assert_eq!(choose(&no_hover), Choice::Degraded);
        let no_occlusion = SpiReport {
            occlusion: false,
            ..all()
        };
        assert_eq!(choose(&no_occlusion), Choice::Degraded);
        let no_buttons = SpiReport {
            buttons: false,
            ..all()
        };
        assert_eq!(choose(&no_buttons), Choice::WebKit);
    }
}
