//! The window an agent page lives in (plan §3, "Window placement per need"). A page that a tool, a stream or a panel
//! needs sits on screen in a window nobody sees: alpha 0, click-through, not captured, below normal windows, with
//! WebKit's occlusion detection off, so WebKit keeps it at full speed. A page nobody needs is ordered out, and WebKit
//! throttles it, which is what an idle agent should cost.
//!
//! The window says it is key (`isKeyWindow`), because WebKit only handles a hover in a key window's page; it is never
//! made key for real and the helper never activates, so Tjommie keeps the keyboard.
//!
//! "Open in window" (plan B3) is the one exception: the same window turns into a normal titled window a person uses
//! (to log in, say), and back to the invisible one when they close it or hand it back.

use objc2::rc::Retained;
use objc2::runtime::AnyObject;
use objc2::{DefinedClass as _, MainThreadMarker, MainThreadOnly, define_class, msg_send};
use objc2_app_kit::{
    NSApplication, NSAutoresizingMaskOptions, NSBackingStoreType, NSResponder, NSScreen, NSView,
    NSWindow, NSWindowCollectionBehavior, NSWindowSharingType, NSWindowStyleMask,
};
use objc2_foundation::{NSPoint, NSRect, NSSize, NSString};
use objc2_web_kit::WKWebView;

use super::wire::{PageNeed, Viewport};
use super::{page, spi};

define_class!(
    #[unsafe(super(NSWindow, NSResponder, objc2::runtime::NSObject))]
    #[thread_kind = MainThreadOnly]
    #[name = "TjommieAgentWindow"]
    #[ivars = String]
    pub(super) struct AgentWindow;

    impl AgentWindow {
        /// The close button of "Open in window": the window turns invisible again; it is never closed while its page
        /// lives.
        #[unsafe(method(performClose:))]
        fn perform_close(&self, _sender: *mut AnyObject) {
            page::window_closed(self.ivars());
        }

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

/// The size "Open in window" opens at, in points.
const SHOWN_SIZE: NSSize = NSSize::new(1100.0, 800.0);

/// A borderless agent window for page `page`, holding `view` at the viewport's size inside a layer-backed holder
/// view (the page's layer is exported, B3), not yet ordered in. Answers the window and the holder.
pub(super) fn make(
    mtm: MainThreadMarker,
    page: &str,
    view: &WKWebView,
    viewport: Viewport,
) -> (Retained<NSWindow>, Retained<NSView>) {
    let size = NSSize::new(f64::from(viewport.width), f64::from(viewport.height));
    let rect = NSRect::new(origin(mtm), size);
    let this = AgentWindow::alloc(mtm).set_ivars(page.to_owned());
    // SAFETY: a plain NSWindow initialiser on the main thread; the class adds only the overrides above.
    let window: Retained<AgentWindow> = unsafe {
        msg_send![super(this), initWithContentRect: rect,
            styleMask: NSWindowStyleMask::Borderless, backing: NSBackingStoreType::Buffered, defer: false]
    };
    let window = Retained::into_super(window);
    // SAFETY: the window is owned by its page through `Retained`, never by AppKit's release-on-close.
    unsafe { window.setReleasedWhenClosed(false) };
    window.setAcceptsMouseMovedEvents(true);
    let local = NSRect::new(NSPoint::new(0.0, 0.0), size);
    let holder = NSView::initWithFrame(NSView::alloc(mtm), local);
    holder.setWantsLayer(true);
    let sizable =
        NSAutoresizingMaskOptions::ViewWidthSizable | NSAutoresizingMaskOptions::ViewHeightSizable;
    holder.setAutoresizingMask(sizable);
    view.setFrame(local);
    view.setAutoresizingMask(sizable);
    holder.addSubview(view);
    window.setContentView(Some(&holder));
    hide(&window);
    let _ = window.makeFirstResponder(Some(view));
    (window, holder)
}

/// The bottom-left corner of the main screen: on screen, so the window server counts the window as visible.
fn origin(mtm: MainThreadMarker) -> NSPoint {
    NSScreen::mainScreen(mtm)
        .map(|screen| screen.frame().origin)
        .unwrap_or(NSPoint::new(0.0, 0.0))
}

fn hide(window: &NSWindow) {
    window.setStyleMask(NSWindowStyleMask::Borderless);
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

/// Places the page's window for what it is needed for. A window the panel placed (`placed`) stays where it is.
pub(super) fn apply(window: &NSWindow, view: &WKWebView, need: PageNeed, placed: bool) {
    match need {
        PageNeed::Shown | PageNeed::Streaming | PageNeed::Tool => {
            spi::occlusion_off(view);
            if !placed {
                let mtm = MainThreadMarker::from(window);
                window.setFrameOrigin(origin(mtm));
            }
            window.orderFrontRegardless();
        }
        PageNeed::None => window.orderOut(None),
    }
}

/// Moves the invisible window onto `rect` (Cocoa global points): the page takes its size and that display's scale.
pub(super) fn place(window: &NSWindow, rect: NSRect) {
    window.setFrame_display(rect, true);
}

/// "Open in window": the page's window as a normal one, in front, with the keyboard (the helper activates).
pub(super) fn show(window: &NSWindow, title: &str) {
    let mtm = MainThreadMarker::from(window);
    window.setStyleMask(
        NSWindowStyleMask::Titled
            | NSWindowStyleMask::Closable
            | NSWindowStyleMask::Miniaturizable
            | NSWindowStyleMask::Resizable,
    );
    window.setTitle(&NSString::from_str(title));
    window.setAlphaValue(1.0);
    window.setIgnoresMouseEvents(false);
    window.setHasShadow(true);
    window.setOpaque(true);
    window.setLevel(0);
    window.setCollectionBehavior(NSWindowCollectionBehavior::Default);
    window.setSharingType(NSWindowSharingType::ReadOnly);
    let area = window
        .screen()
        .or_else(|| NSScreen::mainScreen(mtm))
        .map(|screen| screen.visibleFrame());
    if let Some(area) = area {
        let width = SHOWN_SIZE.width.min(area.size.width);
        let height = SHOWN_SIZE.height.min(area.size.height);
        let content = NSRect::new(
            NSPoint::new(
                area.origin.x + (area.size.width - width) / 2.0,
                area.origin.y + (area.size.height - height) / 2.0,
            ),
            NSSize::new(width, height),
        );
        window.setFrame_display(window.frameRectForContentRect(content), true);
    }
    window.makeKeyAndOrderFront(None);
    #[allow(deprecated)] // `activate` needs macOS 14; this works on every macOS the app runs on.
    NSApplication::sharedApplication(mtm).activateIgnoringOtherApps(true);
}

/// Back from "Open in window": invisible again; the caller places it where the panel is.
pub(super) fn conceal(window: &NSWindow) {
    hide(window);
    NSApplication::sharedApplication(MainThreadMarker::from(window)).deactivate();
}
