//! The desktop's side of the live panel (plan B3, B3-0 verdict variant A): an `NSView` over the panel's page area that
//! shows the helper's exported page layer through a `CALayerHost` (looked up at run time, private) and hands the
//! person's mouse, wheel and keys to the engine as `PersonInput`. The `CALayerHost` keeps the `frame` geometry the
//! B3-0 spike proved: identity transform, not flipped, centred anchor, frame = the page (the view's bounds at rest).

use std::cell::{Cell, RefCell};
use std::ffi::{CStr, c_void};
use std::ptr::NonNull;
use std::rc::Rc;

use objc2::rc::Retained;
use objc2::runtime::{AnyClass, AnyObject, Imp, Sel};
use objc2::{
    AnyThread as _, DefinedClass as _, MainThreadMarker, MainThreadOnly, define_class, msg_send,
};
use objc2_app_kit::{
    NSCursor, NSEvent, NSEventModifierFlags, NSResponder, NSTrackingArea, NSTrackingAreaOptions,
    NSView,
};
use objc2_core_graphics::CGEvent;
use objc2_foundation::{NSPoint, NSRect, NSSize};

use super::layer::{inst_imp, layer_of, no_animation};
use super::wire::{MouseEvent, PersonInput};

/// Where the person's input goes.
pub type OnInput = Rc<dyn Fn(PersonInput)>;

pub struct HostIvars {
    on_input: OnInput,
    /// Input reaches the page only while the person has control (the agent and the person never both drive).
    accepting: Cell<bool>,
    cursor: RefCell<Retained<NSCursor>>,
    /// The page's part cut off at the view's left and top while the panel slides (points).
    offset: Cell<(f64, f64)>,
}

define_class!(
    /// The panel's page: holds the `CALayerHost` and forwards input to the page.
    #[unsafe(super(NSView, NSResponder, objc2::runtime::NSObject))]
    #[thread_kind = MainThreadOnly]
    #[name = "TjommieLayerHostView"]
    #[ivars = HostIvars]
    struct HostView;

    impl HostView {
        #[unsafe(method(acceptsFirstResponder))]
        fn accepts_first_responder(&self) -> bool {
            self.ivars().accepting.get()
        }

        #[unsafe(method(acceptsFirstMouse:))]
        fn accepts_first_mouse(&self, _event: *mut NSEvent) -> bool {
            true
        }

        #[unsafe(method(isFlipped))]
        fn is_flipped(&self) -> bool {
            false
        }

        #[unsafe(method(mouseDown:))]
        fn mouse_down(&self, event: &NSEvent) {
            if self.ivars().accepting.get()
                && let Some(window) = self.window()
            {
                let me: &NSResponder = self;
                let _ = window.makeFirstResponder(Some(me));
            }
            self.mouse(event, MouseEvent::Down, true);
        }

        #[unsafe(method(mouseUp:))]
        fn mouse_up(&self, event: &NSEvent) {
            self.mouse(event, MouseEvent::Up, true);
        }

        #[unsafe(method(mouseDragged:))]
        fn mouse_dragged(&self, event: &NSEvent) {
            self.mouse(event, MouseEvent::Dragged, false);
        }

        #[unsafe(method(mouseMoved:))]
        fn mouse_moved(&self, event: &NSEvent) {
            self.mouse(event, MouseEvent::Moved, false);
            self.ivars().cursor.borrow().set();
        }

        #[unsafe(method(rightMouseDown:))]
        fn right_mouse_down(&self, event: &NSEvent) {
            self.mouse(event, MouseEvent::RightDown, true);
        }

        #[unsafe(method(rightMouseUp:))]
        fn right_mouse_up(&self, event: &NSEvent) {
            self.mouse(event, MouseEvent::RightUp, true);
        }

        #[unsafe(method(scrollWheel:))]
        fn scroll_wheel(&self, event: &NSEvent) {
            let (x, y) = self.point(event);
            let cg = event
                .CGEvent()
                .and_then(|cg| CGEvent::new_data(None, Some(&*cg)))
                .map(|data| data.to_vec())
                .unwrap_or_default();
            // A mouse wheel counts lines, a trackpad points; CDP wants pixels, down and right positive.
            let lines = if event.hasPreciseScrollingDeltas() { 1.0 } else { 40.0 };
            let (dx, dy) = (-event.scrollingDeltaX() * lines, -event.scrollingDeltaY() * lines);
            self.give(PersonInput::Wheel { x, y, cg, dx, dy });
        }

        #[unsafe(method(keyDown:))]
        fn key_down(&self, event: &NSEvent) {
            self.key(event, true);
        }

        #[unsafe(method(keyUp:))]
        fn key_up(&self, event: &NSEvent) {
            self.key(event, false);
        }

        /// Cmd shortcuts (Cmd+A, C, V, X, Z) go to the page while it has the keyboard; the helper turns them into the
        /// web view's own selectors.
        #[unsafe(method(performKeyEquivalent:))]
        fn perform_key_equivalent(&self, event: &NSEvent) -> bool {
            let me: &NSResponder = self;
            let mine = self
                .window()
                .and_then(|window| window.firstResponder())
                .is_some_and(|responder| std::ptr::eq(&*responder, me));
            let shortcut = event
                .charactersIgnoringModifiers()
                .is_some_and(|chars| matches!(chars.to_string().as_str(), "a" | "c" | "v" | "x" | "z"));
            let take = mine && shortcut && event.modifierFlags().contains(NSEventModifierFlags::Command);
            if take {
                self.key(event, true);
            }
            take
        }

        #[unsafe(method(resetCursorRects))]
        fn reset_cursor_rects(&self) {
            self.addCursorRect_cursor(self.bounds(), &self.ivars().cursor.borrow());
        }
    }
);

impl HostView {
    /// The event's point in the page's points from its top left.
    fn point(&self, event: &NSEvent) -> (f64, f64) {
        let at = self.convertPoint_fromView(event.locationInWindow(), None);
        let (left, top) = self.ivars().offset.get();
        (at.x + left, self.bounds().size.height - at.y + top)
    }

    fn give(&self, input: PersonInput) {
        if self.ivars().accepting.get() {
            (self.ivars().on_input)(input);
        }
    }

    fn mouse(&self, event: &NSEvent, kind: MouseEvent, click: bool) {
        let (x, y) = self.point(event);
        // `clickCount` throws on an event that is not a click.
        let clicks = if click { event.clickCount() as i64 } else { 0 };
        self.give(PersonInput::Mouse {
            event: kind,
            x,
            y,
            clicks,
            mods: event.modifierFlags().bits() as u64,
        });
    }

    fn key(&self, event: &NSEvent, down: bool) {
        let text = |chars: Option<Retained<objc2_foundation::NSString>>| {
            chars.map(|chars| chars.to_string()).unwrap_or_default()
        };
        self.give(PersonInput::Key {
            down,
            chars: text(event.characters()),
            chars_ign: text(event.charactersIgnoringModifiers()),
            code: event.keyCode(),
            mods: event.modifierFlags().bits() as u64,
            repeat: event.isARepeat(),
        });
    }
}

type SetU32 = unsafe extern "C-unwind" fn(*const AnyObject, Sel, u32);
type SetT3d = unsafe extern "C-unwind" fn(*const AnyObject, Sel, T3d);

/// `CATransform3D` (m11 … m44), set through a typed function pointer.
#[repr(C)]
#[derive(Clone, Copy)]
struct T3d([f64; 16]);

const IDENTITY: T3d = T3d([
    1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0,
]);

fn set_u32(object: &AnyObject, name: &CStr, value: u32) {
    if let Some(imp) = inst_imp(object, name) {
        // SAFETY: the object's own implementation of a `(uint32_t)` setter.
        let call = unsafe { std::mem::transmute::<Imp, SetU32>(imp) };
        // SAFETY: an instance method called on its own object.
        unsafe { call(object, Sel::register(name), value) };
    }
}

fn set_transform(object: &AnyObject, value: T3d) {
    let name = c"setTransform:";
    if let Some(imp) = inst_imp(object, name) {
        // SAFETY: the layer's own `setTransform:(CATransform3D)`.
        let call = unsafe { std::mem::transmute::<Imp, SetT3d>(imp) };
        // SAFETY: as above.
        unsafe { call(object, Sel::register(name), value) };
    }
}

/// The panel's live page in the app's window: a view over the page area holding a `CALayerHost`.
pub struct LayerHost {
    view: Retained<HostView>,
    layer_host: Retained<AnyObject>,
    context: Cell<Option<u32>>,
}

impl LayerHost {
    /// A host view inside `parent` (the app window's `NSView`, as `raw-window-handle` gives it), hidden until placed.
    /// `None` without `CALayerHost` (the panel then shows the picture stream).
    ///
    /// # Safety
    /// `parent` must be a live `NSView` on the main thread.
    pub unsafe fn new(parent: NonNull<c_void>, on_input: OnInput) -> Option<Self> {
        // SAFETY: the caller's promise.
        let parent: &NSView = unsafe { parent.cast::<NSView>().as_ref() };
        let mtm = MainThreadMarker::new()?;
        let class = AnyClass::get(c"CALayerHost")?;
        // SAFETY: `+[CALayerHost new]`.
        let layer_host: Option<Retained<AnyObject>> = unsafe { msg_send![class, new] };
        let layer_host = layer_host?;
        let this = HostView::alloc(mtm).set_ivars(HostIvars {
            on_input,
            accepting: Cell::new(false),
            cursor: RefCell::new(NSCursor::arrowCursor()),
            offset: Cell::new((0.0, 0.0)),
        });
        let zero = NSRect::new(NSPoint::new(0.0, 0.0), NSSize::new(0.0, 0.0));
        // SAFETY: a plain NSView initialiser on the main thread; the class adds only the overrides above.
        let view: Retained<HostView> = unsafe { msg_send![super(this), initWithFrame: zero] };
        // A layer-hosting view: its layer is ours (set before `wantsLayer`), so AppKit never draws into it.
        let root_class = AnyClass::get(c"CALayer")?;
        // SAFETY: `+[CALayer layer]`, then `-[NSView setLayer:]` on the main thread.
        unsafe {
            let root: Option<Retained<AnyObject>> = msg_send![root_class, layer];
            let _: () = msg_send![&*view, setLayer: root.as_deref()];
            // The page is cut to the view while the panel slides.
            if let Some(root) = root.as_deref() {
                let _: () = msg_send![root, setMasksToBounds: true];
            }
        }
        view.setWantsLayer(true);
        view.setHidden(true);
        let options = NSTrackingAreaOptions::MouseMoved
            | NSTrackingAreaOptions::ActiveInKeyWindow
            | NSTrackingAreaOptions::InVisibleRect;
        // SAFETY: a tracking area owned by the view it tracks.
        let area = unsafe {
            NSTrackingArea::initWithRect_options_owner_userInfo(
                NSTrackingArea::alloc(),
                zero,
                options,
                Some(&view),
                None,
            )
        };
        view.addTrackingArea(&area);
        let root = layer_of(&view)?;
        // SAFETY: `-[CALayer addSublayer:]` on the view's own layer.
        no_animation(|| unsafe {
            let _: () = msg_send![&*root, addSublayer: &*layer_host];
        });
        parent.addSubview(&view);
        Some(Self {
            view,
            layer_host,
            context: Cell::new(None),
        })
    }

    /// Shows the page layer exported under `id` (a new one after the helper restarted or the page crashed).
    pub fn set_context(&self, id: u32) {
        if self.context.replace(Some(id)) == Some(id) {
            return;
        }
        no_animation(|| set_u32(&self.layer_host, c"setContextId:", id));
    }

    /// Puts the page at `rect` (points from the parent's top left: left, top, width, height), showing only `clip` of it
    /// (the page's own points: left, top, right, bottom) while the panel slides. Answers where the whole page is on
    /// screen (Cocoa global points: x, y, width, height), which is where the helper puts it.
    pub fn place(&self, rect: [f64; 4], clip: Option<[f64; 4]>) -> Option<[f64; 4]> {
        let [left, top, width, height] = rect;
        let [cut_left, cut_top, right, bottom] = clip.unwrap_or([0.0, 0.0, width, height]);
        let (shown_width, shown_height) =
            ((right - cut_left).max(0.0), (bottom - cut_top).max(0.0));
        // SAFETY: reading the view's own superview on the main thread.
        let parent = unsafe { self.view.superview() }?;
        let flipped = parent.isFlipped();
        let parent_height = parent.bounds().size.height;
        let y = |top: f64, height: f64| {
            if flipped {
                top
            } else {
                parent_height - top - height
            }
        };
        let frame = NSRect::new(
            NSPoint::new(left + cut_left, y(top + cut_top, shown_height)),
            NSSize::new(shown_width, shown_height),
        );
        // The page layer in the view's own (bottom-left) coordinates: its top left at the part cut off.
        let page = NSRect::new(
            NSPoint::new(-cut_left, shown_height + cut_top - height),
            NSSize::new(width, height),
        );
        self.view.ivars().offset.set((cut_left, cut_top));
        let layer: &AnyObject = &self.layer_host;
        no_animation(|| {
            self.view.setFrame(frame);
            set_transform(layer, IDENTITY);
            // SAFETY: public CALayer setters on the main thread.
            unsafe {
                let _: () = msg_send![layer, setGeometryFlipped: false];
                let _: () = msg_send![layer, setAnchorPoint: NSPoint::new(0.5, 0.5)];
                let _: () = msg_send![layer, setFrame: page];
            }
        });
        let window = self.view.window()?;
        let whole = NSRect::new(
            NSPoint::new(left, y(top, height)),
            NSSize::new(width, height),
        );
        let on_screen = window.convertRectToScreen(parent.convertRect_toView(whole, None));
        Some([
            on_screen.origin.x,
            on_screen.origin.y,
            on_screen.size.width,
            on_screen.size.height,
        ])
    }

    /// Hidden under a GPUI overlay (a native view always draws above GPUI content) or while the panel moves.
    pub fn set_hidden(&self, hidden: bool) {
        if self.view.isHidden() != hidden {
            self.view.setHidden(hidden);
        }
    }

    /// Whether the person's input reaches the page (they have control). Without it the keyboard goes back to the app.
    pub fn set_accepting(&self, accepting: bool) {
        if self.view.ivars().accepting.replace(accepting) && !accepting {
            self.give_keyboard_back();
        }
    }

    /// Whether the page's view has the keyboard (the person clicked into the page).
    pub fn has_keyboard(&self) -> bool {
        let me: &NSResponder = &self.view;
        self.view
            .window()
            .and_then(|window| window.firstResponder())
            .is_some_and(|responder| std::ptr::eq(&*responder, me))
    }

    /// The keyboard leaves the page for the app's own view.
    pub fn give_keyboard_back(&self) {
        // SAFETY: reading the view's own superview on the main thread.
        let (Some(window), Some(parent)) = (self.view.window(), unsafe { self.view.superview() })
        else {
            return;
        };
        let me: &NSResponder = &self.view;
        let mine = window
            .firstResponder()
            .is_some_and(|responder| std::ptr::eq(&*responder, me));
        if mine {
            let parent: &NSResponder = &parent;
            let _ = window.makeFirstResponder(Some(parent));
        }
    }

    /// The pointer over the page takes the CSS cursor the page asks for.
    pub fn set_cursor(&self, css: &str) {
        let cursor = cursor_for(css);
        *self.view.ivars().cursor.borrow_mut() = cursor.clone();
        if let Some(window) = self.view.window() {
            window.invalidateCursorRectsForView(&self.view);
            let inside = self
                .view
                .convertPoint_fromView(window.mouseLocationOutsideOfEventStream(), None);
            let bounds = self.view.bounds();
            let over = inside.x >= 0.0
                && inside.y >= 0.0
                && inside.x < bounds.size.width
                && inside.y < bounds.size.height;
            if over && !self.view.isHidden() {
                cursor.set();
            }
        }
    }
}

impl Drop for LayerHost {
    fn drop(&mut self) {
        self.give_keyboard_back();
        self.view.removeFromSuperview();
    }
}

/// The AppKit cursor for a CSS cursor name; anything AppKit has no cursor for is the arrow. The resize cursors' new
/// names need macOS 15, so the old ones stay.
#[allow(deprecated)]
fn cursor_for(css: &str) -> Retained<NSCursor> {
    match css {
        "pointer" => NSCursor::pointingHandCursor(),
        "text" | "vertical-text" => NSCursor::IBeamCursor(),
        "crosshair" => NSCursor::crosshairCursor(),
        "not-allowed" | "no-drop" => NSCursor::operationNotAllowedCursor(),
        "grab" => NSCursor::openHandCursor(),
        "grabbing" => NSCursor::closedHandCursor(),
        "col-resize" | "ew-resize" | "e-resize" | "w-resize" => NSCursor::resizeLeftRightCursor(),
        "row-resize" | "ns-resize" | "n-resize" | "s-resize" => NSCursor::resizeUpDownCursor(),
        "context-menu" => NSCursor::contextualMenuCursor(),
        "copy" => NSCursor::dragCopyCursor(),
        "alias" => NSCursor::dragLinkCursor(),
        _ => NSCursor::arrowCursor(),
    }
}
