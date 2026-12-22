//! The Mac panel's input: an invisible `NSView` over the panel's page area (the page's picture is drawn by the app
//! itself, underneath) that hands the person's mouse, wheel and keys to the engine as [`PersonInput`].

use std::cell::Cell;
use std::ffi::c_void;
use std::ptr::NonNull;
use std::rc::Rc;

use objc2::rc::Retained;
use objc2::{
    AnyThread as _, DefinedClass as _, MainThreadMarker, MainThreadOnly, define_class, msg_send,
};
use objc2_app_kit::{
    NSCursor, NSEvent, NSEventModifierFlags, NSResponder, NSTrackingArea, NSTrackingAreaOptions,
    NSView,
};
use objc2_foundation::{NSPoint, NSRect, NSSize};

use super::chrome::wire::{MouseEvent, PersonInput};

/// Where the person's input goes.
pub type OnInput = Rc<dyn Fn(PersonInput)>;

pub struct PageIvars {
    on_input: OnInput,
    /// Input reaches the page only while the person has control (the agent and the person never both drive).
    accepting: Cell<bool>,
    /// The page's part cut off at the view's left and top while the panel slides (points).
    offset: Cell<(f64, f64)>,
}

define_class!(
    /// Covers the panel's page and forwards input to it.
    #[unsafe(super(NSView, NSResponder, objc2::runtime::NSObject))]
    #[thread_kind = MainThreadOnly]
    #[name = "TjommieBrowserInputView"]
    #[ivars = PageIvars]
    struct PageView;

    impl PageView {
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
            NSCursor::arrowCursor().set();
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
            // A mouse wheel counts lines, a trackpad points; CDP wants pixels, down and right positive.
            let lines = if event.hasPreciseScrollingDeltas() { 1.0 } else { 40.0 };
            let (dx, dy) = (-event.scrollingDeltaX() * lines, -event.scrollingDeltaY() * lines);
            self.give(PersonInput::Wheel { x, y, dx, dy });
        }

        #[unsafe(method(keyDown:))]
        fn key_down(&self, event: &NSEvent) {
            self.key(event, true);
        }

        #[unsafe(method(keyUp:))]
        fn key_up(&self, event: &NSEvent) {
            self.key(event, false);
        }

        /// Cmd shortcuts (Cmd+A, C, V, X, Z) go to the page while it has the keyboard.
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
            self.addCursorRect_cursor(self.bounds(), &NSCursor::arrowCursor());
        }
    }
);

impl PageView {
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

/// The panel's input view in the app's window.
pub struct InputView {
    view: Retained<PageView>,
}

impl InputView {
    /// An input view inside `parent` (the app window's `NSView`, as `raw-window-handle` gives it), hidden until placed.
    /// `None` off the main thread.
    ///
    /// # Safety
    /// `parent` must be a live `NSView` on the main thread.
    pub unsafe fn new(parent: NonNull<c_void>, on_input: OnInput) -> Option<Self> {
        // SAFETY: the caller's promise.
        let parent: &NSView = unsafe { parent.cast::<NSView>().as_ref() };
        let mtm = MainThreadMarker::new()?;
        let this = PageView::alloc(mtm).set_ivars(PageIvars {
            on_input,
            accepting: Cell::new(false),
            offset: Cell::new((0.0, 0.0)),
        });
        let zero = NSRect::new(NSPoint::new(0.0, 0.0), NSSize::new(0.0, 0.0));
        // SAFETY: a plain NSView initialiser on the main thread; the class adds only the overrides above.
        let view: Retained<PageView> = unsafe { msg_send![super(this), initWithFrame: zero] };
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
        parent.addSubview(&view);
        Some(Self { view })
    }

    /// Puts the page at `rect` (points from the parent's top left: left, top, width, height), showing only `clip` of it
    /// (the page's own points: left, top, right, bottom) while the panel slides.
    pub fn place(&self, rect: [f64; 4], clip: Option<[f64; 4]>) {
        let [left, top, width, height] = rect;
        let [cut_left, cut_top, right, bottom] = clip.unwrap_or([0.0, 0.0, width, height]);
        let (shown_width, shown_height) =
            ((right - cut_left).max(0.0), (bottom - cut_top).max(0.0));
        // SAFETY: reading the view's own superview on the main thread.
        let Some(parent) = (unsafe { self.view.superview() }) else {
            return;
        };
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
        self.view.ivars().offset.set((cut_left, cut_top));
        self.view.setFrame(frame);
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
}

impl Drop for InputView {
    fn drop(&mut self) {
        self.give_keyboard_back();
        self.view.removeFromSuperview();
    }
}
