//! The window an agent page lives in (plan §3, "Window placement per need"). A page that a tool, a stream or a panel
//! needs sits on screen in a window nobody sees: alpha 0, click-through, not captured, below normal windows, with
//! WebKit's occlusion detection off, so WebKit keeps it at full speed. A page nobody needs is ordered out, and WebKit
//! throttles it, which is what an idle agent should cost.
//!
//! The window says it is key (`isKeyWindow`), because WebKit only handles a hover in a key window's page; it is never
//! made key for real and the helper never activates, so Tjommie keeps the keyboard.

use objc2::rc::Retained;
use objc2::runtime::AnyObject;
use objc2::{MainThreadMarker, MainThreadOnly, define_class, msg_send};
use objc2_app_kit::{
    NSBackingStoreType, NSResponder, NSScreen, NSWindow, NSWindowCollectionBehavior,
    NSWindowSharingType, NSWindowStyleMask,
};
use objc2_foundation::{NSPoint, NSRect, NSSize};
use objc2_web_kit::WKWebView;

use super::spi;
use super::wire::{PageNeed, Viewport};

define_class!(
    #[unsafe(super(NSWindow, NSResponder, objc2::runtime::NSObject))]
    #[thread_kind = MainThreadOnly]
    #[name = "TjommieAgentWindow"]
    pub(super) struct AgentWindow;

    impl AgentWindow {
        #[unsafe(method(isKeyWindow))]
        fn is_key_window(&self) -> bool {
            true
        }

        #[unsafe(method(canBecomeKeyWindow))]
        fn can_become_key_window(&self) -> bool {
            true
        }

        #[unsafe(method(constrainFrameRect:toScreen:))]
        fn constrain_frame_rect(&self, rect: NSRect, _screen: *mut AnyObject) -> NSRect {
            rect
        }

        /// WebKit's older drag path (`NSView`'s `dragImage:…`, which lands here): a real one runs AppKit's drag loop
        /// until the person's own mouse button comes up, which never happens for a synthetic drag. Counted with the
        /// refused drag sessions, and nothing starts.
        #[allow(clippy::too_many_arguments)]
        #[unsafe(method(dragImage:at:offset:event:pasteboard:source:slideBack:))]
        fn drag_image(
            &self,
            _image: *mut AnyObject,
            _at: NSPoint,
            _offset: NSSize,
            _event: *mut AnyObject,
            _pasteboard: *mut AnyObject,
            _source: *mut AnyObject,
            _slide_back: bool,
        ) {
            spi::refuse_native_drag();
        }
    }
);

/// Below `NSNormalWindowLevel`: nothing the person uses is ever under it.
const BELOW_NORMAL: isize = -1;

/// A borderless agent window holding `view` at the viewport's size, not yet ordered in.
pub(super) fn make(
    mtm: MainThreadMarker,
    view: &WKWebView,
    viewport: Viewport,
) -> Retained<NSWindow> {
    let size = NSSize::new(f64::from(viewport.width), f64::from(viewport.height));
    let rect = NSRect::new(origin(mtm), size);
    // SAFETY: a plain NSWindow initialiser on the main thread; the class adds only the three overrides above.
    let window: Retained<AgentWindow> = unsafe {
        msg_send![AgentWindow::alloc(mtm), initWithContentRect: rect,
            styleMask: NSWindowStyleMask::Borderless, backing: NSBackingStoreType::Buffered, defer: false]
    };
    let window = Retained::into_super(window);
    // SAFETY: the window is owned by its page through `Retained`, never by AppKit's release-on-close.
    unsafe { window.setReleasedWhenClosed(false) };
    window.setAcceptsMouseMovedEvents(true);
    window.setContentView(Some(view));
    hide(&window);
    let _ = window.makeFirstResponder(Some(view));
    window
}

/// The bottom-left corner of the main screen: on screen, so the window server counts the window as visible.
fn origin(mtm: MainThreadMarker) -> NSPoint {
    NSScreen::mainScreen(mtm)
        .map(|screen| screen.frame().origin)
        .unwrap_or(NSPoint::new(0.0, 0.0))
}

fn hide(window: &NSWindow) {
    window.setAlphaValue(0.0);
    window.setIgnoresMouseEvents(true);
    window.setHasShadow(false);
    window.setOpaque(false);
    window.setLevel(BELOW_NORMAL);
    window.setCollectionBehavior(
        NSWindowCollectionBehavior::CanJoinAllSpaces
            | NSWindowCollectionBehavior::Stationary
            | NSWindowCollectionBehavior::IgnoresCycle,
    );
    window.setSharingType(NSWindowSharingType::None);
}

/// Places the page's window for what it is needed for.
pub(super) fn apply(window: &NSWindow, view: &WKWebView, need: PageNeed) {
    match need {
        PageNeed::Shown | PageNeed::Streaming | PageNeed::Tool => {
            spi::occlusion_off(view);
            let mtm = MainThreadMarker::from(window);
            window.setFrameOrigin(origin(mtm));
            window.orderFrontRegardless();
        }
        PageNeed::None => window.orderOut(None),
    }
}
