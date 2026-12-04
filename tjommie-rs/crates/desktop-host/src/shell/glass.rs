//! SPIKE (branch `mac/glass-spike`; never merged without the owner): Apple's own Liquid Glass (`NSGlassEffectView`,
//! macOS 26) laid over one of GPUI's controls. GPUI can't sample what it drew, so its glass is a drawing; this view sits
//! above GPUI's Metal view as its sibling, and the window server blurs and bends whatever GPUI draws under it. The class
//! is found by name while the app runs, so the build needs no macOS 26 SDK and an older macOS simply has no glass.

use std::cell::Cell;
use std::ffi::c_void;
use std::ptr::NonNull;
use std::sync::OnceLock;

use objc2::rc::{Allocated, Retained};
use objc2::runtime::{AnyClass, AnyObject, ClassBuilder, NSObjectProtocol, Sel};
use objc2::{MainThreadMarker, class, msg_send, sel};
use objc2_app_kit::NSView;
use objc2_foundation::{NSPoint, NSRect, NSSize, NSString};

/// No point of the glass is "in" it: the click goes on to GPUI's view underneath.
extern "C-unwind" fn hit_nothing(_: &AnyObject, _: Sel, _: NSPoint) -> *mut AnyObject {
    std::ptr::null_mut()
}

/// `NSGlassEffectView`, made deaf to the pointer; `None` before macOS 26.
fn glass_class() -> Option<&'static AnyClass> {
    static CLASS: OnceLock<Option<&'static AnyClass>> = OnceLock::new();
    *CLASS.get_or_init(|| {
        let apple = AnyClass::get(c"NSGlassEffectView")?;
        let mut class = ClassBuilder::new(c"TjommieGlassView", apple)?;
        // SAFETY: the signature AppKit gives `hitTest:`.
        unsafe {
            class.add_method(
                sel!(hitTest:),
                hit_nothing as extern "C-unwind" fn(_, _, _) -> _,
            );
        }
        Some(class.register())
    })
}

/// Whether this macOS has Apple's glass.
pub fn available() -> bool {
    glass_class().is_some()
}

/// An AppKit rectangle's `y` (measured up from the bottom of a view `parent_height` tall) for a rectangle `height`
/// tall whose top is `top` below the view's top, which is how GPUI measures.
pub fn y_from_bottom(top: f64, height: f64, parent_height: f64) -> f64 {
    parent_height - top - height
}

/// One round piece of Apple's glass with a chevron on it. Dropping it takes it out of its window.
pub struct Glass {
    view: Retained<NSView>,
    icon: Option<Retained<NSView>>,
    dark: Cell<Option<bool>>,
}

impl Glass {
    /// The glass, in no window yet; `None` before macOS 26 or off the main thread.
    pub fn new() -> Option<Glass> {
        MainThreadMarker::new()?;
        let class = glass_class()?;
        let zero = NSRect::new(NSPoint::new(0., 0.), NSSize::new(0., 0.));
        // SAFETY: an NSView subclass, made on the main thread with NSView's own initialiser.
        let view: Retained<NSView> = unsafe {
            let empty: Allocated<NSView> = msg_send![class, alloc];
            msg_send![empty, initWithFrame: zero]
        };
        let icon = chevron();
        if let Some(icon) = &icon
            && view.respondsToSelector(sel!(setContentView:))
        {
            // SAFETY: `NSGlassEffectView.contentView` takes an NSView.
            let _: () = unsafe { msg_send![&*view, setContentView: &**icon] };
        }
        Some(Glass {
            view,
            icon,
            dark: Cell::new(None),
        })
    }

    /// Shows the glass over `rect` (`[x, top, width, height]` in points from the top left of GPUI's view, as GPUI
    /// measures), above that view, in the light or dark look.
    ///
    /// # Safety
    /// `ns_view` must point to a live `NSView` (GPUI's, from `RawWindowHandle::AppKit`), on the main thread.
    pub unsafe fn place(&self, ns_view: NonNull<c_void>, rect: [f64; 4], dark: bool) {
        // SAFETY: the caller hands a live NSView on the main thread.
        let native = unsafe { ns_view.cast::<NSView>().as_ref() };
        // SAFETY: plain AppKit calls on live views on the main thread.
        let Some(parent) = (unsafe { native.superview() }) else {
            return;
        };
        let [x, top, width, height] = rect;
        unsafe {
            let ours = self.view.superview();
            if ours.as_deref().map(std::ptr::from_ref) != Some(std::ptr::from_ref(&*parent)) {
                // Full screen can move GPUI's view to another parent; 1 is NSWindowAbove.
                let _: () = msg_send![&*parent, addSubview: &*self.view, positioned: 1isize, relativeTo: native];
            }
            let y = if native.isFlipped() {
                top
            } else {
                y_from_bottom(top, height, native.bounds().size.height)
            };
            let frame = NSRect::new(NSPoint::new(x, y), NSSize::new(width, height));
            self.view
                .setFrame(native.convertRect_toView(frame, Some(&parent)));
            if let Some(icon) = &self.icon {
                icon.setFrame(NSRect::new(
                    NSPoint::new(0., 0.),
                    NSSize::new(width, height),
                ));
            }
            if self.view.respondsToSelector(sel!(setCornerRadius:)) {
                let _: () = msg_send![&*self.view, setCornerRadius: height / 2.];
            }
            if self.dark.replace(Some(dark)) != Some(dark) {
                let name = if dark {
                    "NSAppearanceNameDarkAqua"
                } else {
                    "NSAppearanceNameAqua"
                };
                let look: Option<Retained<AnyObject>> =
                    msg_send![class!(NSAppearance), appearanceNamed: &*NSString::from_str(name)];
                let _: () = msg_send![&*self.view, setAppearance: look.as_deref()];
            }
            self.view.setHidden(false);
        }
    }

    /// Takes the glass off the screen until it is placed again.
    pub fn hide(&self) {
        self.view.setHidden(true);
    }
}

impl Drop for Glass {
    fn drop(&mut self) {
        // AppKit lets a view with no parent be removed.
        self.view.removeFromSuperview();
    }
}

/// The chevron the glass carries (SF Symbols' `chevron.down`), in the label colour of the glass's look. GPUI's own
/// chevron would lie under the glass and be blurred with the thread.
fn chevron() -> Option<Retained<NSView>> {
    // SAFETY: AppKit class methods with the argument types their headers give, on the main thread (`Glass::new`).
    unsafe {
        let image: Option<Retained<AnyObject>> = msg_send![
            class!(NSImage),
            imageWithSystemSymbolName: &*NSString::from_str("chevron.down"),
            accessibilityDescription: None::<&NSString>
        ];
        let icon: Retained<NSView> = msg_send![class!(NSImageView), imageViewWithImage: &*image?];
        // 15 pt at NSFontWeightSemibold (0.3).
        let size: Retained<AnyObject> = msg_send![
            class!(NSImageSymbolConfiguration),
            configurationWithPointSize: 15f64,
            weight: 0.3f64
        ];
        let _: () = msg_send![&*icon, setSymbolConfiguration: &*size];
        let colour: Retained<AnyObject> = msg_send![class!(NSColor), labelColor];
        let _: () = msg_send![&*icon, setContentTintColor: &*colour];
        Some(icon)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// GPUI measures down from the top, AppKit up from the bottom.
    #[test]
    fn a_rectangle_measured_from_the_top_is_measured_from_the_bottom() {
        assert_eq!(y_from_bottom(0., 36., 800.), 764.);
        assert_eq!(y_from_bottom(750., 36., 800.), 14.);
        assert_eq!(y_from_bottom(764., 36., 800.), 0.);
    }

    /// The glass is there exactly when this macOS has `NSGlassEffectView` (26 and later), and making its class twice is
    /// safe. Off the main thread, as tests run, no glass is made at all.
    #[test]
    fn the_glass_is_there_only_where_macos_has_it() {
        assert_eq!(available(), AnyClass::get(c"NSGlassEffectView").is_some());
        assert_eq!(available(), glass_class().is_some());
        if MainThreadMarker::new().is_none() {
            assert!(Glass::new().is_none());
        }
    }
}
