//! SPIKE (branch `mac/glass-spike`; never merged without the owner): AppKit's own materials around GPUI's view.
//! - Under it, the window's frosted surface: an `NSVisualEffectView` with the sidebar material, as Finder's sidebar,
//!   so the desktop shows through, blurred, wherever GPUI paints nothing.
//! - Over it, Liquid Glass capsules (`NSGlassEffectView`, macOS 26) that carry SF Symbols: one per group of GPUI's
//!   buttons, at the group's bounds. They are deaf to the pointer, so the click goes to GPUI's button underneath.
//!
//! GPUI can't sample what it drew, so its own glass is a drawing. `NSGlassEffectView` is found by name while the app
//! runs, so the build needs no macOS 26 SDK and an older macOS simply has none of this.

use std::collections::HashMap;
use std::ffi::c_void;
use std::ptr::NonNull;
use std::sync::OnceLock;

use objc2::rc::{Allocated, Retained};
use objc2::runtime::{AnyClass, AnyObject, ClassBuilder, NSObjectProtocol, Sel};
use objc2::{MainThreadMarker, class, msg_send, sel};
use objc2_app_kit::NSView;
use objc2_foundation::{NSPoint, NSRect, NSSize, NSString};

/// `NSWindowAbove` and `NSWindowBelow`.
const ABOVE: isize = 1;
const BELOW: isize = -1;
/// An icon's size on a capsule 36 pt high, and how far the first and last icons' cells are from its ends.
const ICON: f64 = 15.;
const HEIGHT: f64 = 36.;
/// The capsule's inner margin at each end, as a part of its height (`ui::glass::END` is the same 6 of 36).
const END: f64 = 6. / 36.;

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

/// Where the `count` icons of a capsule `width` by `height` stand: each one's cell, `[x, width]`, side by side between
/// the capsule's two end margins.
pub fn cells(count: usize, width: f64, height: f64) -> Vec<[f64; 2]> {
    let end = height * END;
    let cell = (width - 2. * end) / count.max(1) as f64;
    (0..count)
        .map(|index| [end + cell * index as f64, cell])
        .collect()
}

/// One capsule of Apple's glass and the icons on it.
struct Capsule {
    view: Retained<NSView>,
    content: Retained<NSView>,
    icons: Vec<(String, bool)>,
    images: Vec<Retained<NSView>>,
    /// Placed since `Chrome::begin`.
    seen: bool,
}

/// The native views around GPUI's view in one window. Dropping it takes them all out of the window.
pub struct Chrome {
    backdrop: Option<Retained<NSView>>,
    capsules: HashMap<String, Capsule>,
    dark: Option<bool>,
}

impl Chrome {
    /// Nothing in the window yet; `None` before macOS 26 or off the main thread.
    pub fn new() -> Option<Chrome> {
        MainThreadMarker::new()?;
        glass_class()?;
        Some(Chrome {
            backdrop: None,
            capsules: HashMap::new(),
            dark: None,
        })
    }

    /// Puts the frosted surface under the whole of GPUI's view, in the light or dark look (which the capsules take too).
    ///
    /// # Safety
    /// `ns_view` must point to a live `NSView` (GPUI's, from `RawWindowHandle::AppKit`), on the main thread.
    pub unsafe fn backdrop(&mut self, ns_view: NonNull<c_void>, dark: bool) {
        // SAFETY: the caller hands a live NSView on the main thread; the rest are plain AppKit calls on live views.
        unsafe {
            let native = ns_view.cast::<NSView>().as_ref();
            let Some(parent) = native.superview() else {
                return;
            };
            let view = self.backdrop.get_or_insert_with(|| {
                let empty: Allocated<NSView> = msg_send![class!(NSVisualEffectView), alloc];
                let view: Retained<NSView> = msg_send![empty, initWithFrame: parent.bounds()];
                // NSVisualEffectMaterialSidebar, behind the window, lit as the window is active or not (as Finder's).
                let _: () = msg_send![&*view, setMaterial: 7isize];
                let _: () = msg_send![&*view, setBlendingMode: 0isize];
                let _: () = msg_send![&*view, setState: 0isize];
                // Width and height follow the parent's.
                let _: () = msg_send![&*view, setAutoresizingMask: 18usize];
                view
            });
            if !inside(view, &parent) {
                view.setFrame(parent.bounds());
                let _: () =
                    msg_send![&*parent, addSubview: &**view, positioned: BELOW, relativeTo: native];
                let subs: Retained<AnyObject> = msg_send![&*parent, subviews];
                let d: Retained<NSString> = msg_send![&*subs, description];
                let w: Option<Retained<AnyObject>> = msg_send![native, window];
                let wd: Option<Retained<NSString>> = w.as_deref().map(|w| msg_send![w, description]);
                let cv: Option<Retained<AnyObject>> = w.as_deref().and_then(|w| msg_send![w, contentView]);
                let cd: Option<Retained<NSString>> = cv.as_deref().map(|w| msg_send![w, description]);
                let pd: Retained<NSString> = msg_send![&*parent, description];
                if std::env::var("GLASS_F").is_ok() && let Some(w) = w.as_deref() {
                    let _: () = msg_send![w, orderOut: None::<&AnyObject>];
                    let _: () = msg_send![w, setCollectionBehavior: 257usize];
                    let _: () = msg_send![w, setLevel: 21isize];
                    let _: () = msg_send![w, orderFrontRegardless];
                }
                match std::env::var("GLASS_V").as_deref() {
                    Ok("hideblur") => {
                        let first: Option<Retained<NSView>> = msg_send![&*subs, firstObject];
                        if let Some(first) = first { first.setHidden(true); }
                    }
                    Ok("within") => { let _: () = msg_send![&**view, setBlendingMode: 1isize]; }
                    Ok("active") => { let _: () = msg_send![&**view, setState: 1isize]; }
                    Ok("bottom") => {
                        let _: () = msg_send![&*parent, addSubview: &**view, positioned: BELOW, relativeTo: None::<&NSView>];
                    }
                    Ok("win") => {
                        let look: Option<Retained<AnyObject>> = msg_send![class!(NSAppearance), appearanceNamed: &*NSString::from_str("NSAppearanceNameDarkAqua")];
                        log::info!("GLASSPROBE look={}", look.is_some());
                        if let Some(w) = w.as_deref() { let _: () = msg_send![w, setAppearance: look.as_deref()]; }
                    }
                    Ok("nomine") => { view.setHidden(true); }
                    Ok("red") => {
                        view.setHidden(true);
                        let e: Allocated<NSView> = msg_send![class!(NSView), alloc];
                        let r: Retained<NSView> = msg_send![e, initWithFrame: parent.bounds()];
                        r.setWantsLayer(true);
                        let c: Retained<AnyObject> = msg_send![class!(NSColor), redColor];
                        let cg: *mut c_void = msg_send![&*c, CGColor];
                        let l: Option<Retained<AnyObject>> = msg_send![&*r, layer];
                        if let Some(l) = l { let _: () = msg_send![&*l, setBackgroundColor: cg]; }
                        let _: () = msg_send![&*parent, addSubview: &*r, positioned: BELOW, relativeTo: native];
                        std::mem::forget(r);
                    }
                    _ => {}
                }
                {
                    let subs: Retained<AnyObject> = msg_send![&*parent, subviews];
                    let n: usize = msg_send![&*subs, count];
                    for i in 0..n {
                        let v: Retained<NSView> = msg_send![&*subs, objectAtIndex: i];
                        let hidden: bool = msg_send![&*v, isHidden];
                        let alpha: f64 = msg_send![&*v, alphaValue];
                        let f = v.frame();
                        let l: Option<Retained<AnyObject>> = msg_send![&*v, layer];
                        let ld: Option<Retained<NSString>> = l.as_deref().map(|l| msg_send![l, debugDescription]);
                        let lo: Option<bool> = l.as_deref().map(|l| msg_send![l, isOpaque]);
                        let ea: Retained<AnyObject> = msg_send![&*v, effectiveAppearance];
                        let ead: Retained<NSString> = msg_send![&*ea, name];
                        let vd: Retained<NSString> = msg_send![&*v, description];
                        log::info!("GLASSPROBE sub{i} {vd} hidden={hidden} alpha={alpha} frame={:?} layer={ld:?} opaque={lo:?} look={ead}", (f.origin.x, f.origin.y, f.size.width, f.size.height));
                    }
                    if let Some(w) = w.as_deref() {
                        let vis: bool = msg_send![w, isVisible];
                        let sp: bool = msg_send![w, isOnActiveSpace];
                        let oc: usize = msg_send![w, occlusionState];
                        let op: bool = msg_send![w, isOpaque];
                        let pl: Option<Retained<AnyObject>> = msg_send![&*parent, layer];
                        let pld: Option<Retained<NSString>> = pl.as_deref().map(|l| msg_send![l, debugDescription]);
                        log::info!("GLASSPROBE win visible={vis} activespace={sp} occlusion={oc} opaque={op} parentlayer={pld:?}");
                    }
                }
                log::info!("GLASSPROBE dark={dark} parent={pd} content={cd:?} window={wd:?} subviews={d}");
            }
            {
                static N: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
                if N.fetch_add(1, std::sync::atomic::Ordering::Relaxed) == 4 {
                    log::info!("GLASSPROBE frame4");
                    let top: Option<Retained<NSView>> = parent.superview();
                    if let Some(top) = top {
                        let d: Retained<NSString> = msg_send![&*top, _subtreeDescription];
                        std::fs::write("/tmp/glass-probe/tree.txt", d.to_string()).ok();
                    }
                }
            }
            if self.dark.replace(dark) != Some(dark) {
                look(view, dark);
                for capsule in self.capsules.values() {
                    look(&capsule.view, dark);
                }
            }
        }
    }

    /// A frame begins: a capsule nothing places before `end` is hidden then.
    pub fn begin(&mut self) {
        for capsule in self.capsules.values_mut() {
            capsule.seen = false;
        }
    }

    /// The frame is painted: hides the capsules it didn't place.
    pub fn end(&self) {
        for capsule in self.capsules.values().filter(|capsule| !capsule.seen) {
            capsule.view.setHidden(true);
        }
    }

    /// Hides the capsule `key`, whose control is gone.
    pub fn hide(&self, key: &str) {
        if let Some(capsule) = self.capsules.get(key) {
            capsule.view.setHidden(true);
        }
    }

    /// Shows the capsule `key` over `rect` (`[x, top, width, height]` in points from the top left of GPUI's view, as
    /// GPUI measures), above that view, carrying `icons`: SF Symbols' names, each tinted with the accent when "on".
    ///
    /// # Safety
    /// `ns_view` must point to a live `NSView` (GPUI's, from `RawWindowHandle::AppKit`), on the main thread.
    pub unsafe fn capsule(
        &mut self,
        ns_view: NonNull<c_void>,
        key: &str,
        rect: [f64; 4],
        icons: &[(&str, bool)],
    ) {
        let Some(class) = glass_class() else {
            return;
        };
        let dark = self.dark;
        let [x, top, width, height] = rect;
        // SAFETY: the caller hands a live NSView on the main thread; the rest are plain AppKit calls on live views.
        unsafe {
            let native = ns_view.cast::<NSView>().as_ref();
            let Some(parent) = native.superview() else {
                return;
            };
            let capsule = self.capsules.entry(key.to_owned()).or_insert_with(|| {
                let zero = NSRect::new(NSPoint::new(0., 0.), NSSize::new(0., 0.));
                let empty: Allocated<NSView> = msg_send![class, alloc];
                let view: Retained<NSView> = msg_send![empty, initWithFrame: zero];
                let empty: Allocated<NSView> = msg_send![class!(NSView), alloc];
                let content: Retained<NSView> = msg_send![empty, initWithFrame: zero];
                if view.respondsToSelector(sel!(setContentView:)) {
                    let _: () = msg_send![&*view, setContentView: &*content];
                }
                if let Some(dark) = dark {
                    look(&view, dark);
                }
                Capsule {
                    view,
                    content,
                    icons: Vec::new(),
                    images: Vec::new(),
                    seen: false,
                }
            });
            capsule.seen = true;
            if !inside(&capsule.view, &parent) {
                // Full screen can move GPUI's view to another parent.
                let _: () = msg_send![&*parent, addSubview: &*capsule.view, positioned: ABOVE, relativeTo: native];
            }
            let y = if native.isFlipped() {
                top
            } else {
                y_from_bottom(top, height, native.bounds().size.height)
            };
            let frame = NSRect::new(NSPoint::new(x, y), NSSize::new(width, height));
            capsule
                .view
                .setFrame(native.convertRect_toView(frame, Some(&parent)));
            if capsule.view.respondsToSelector(sel!(setCornerRadius:)) {
                let _: () = msg_send![&*capsule.view, setCornerRadius: height / 2.];
            }
            let same = capsule.icons.len() == icons.len()
                && capsule
                    .icons
                    .iter()
                    .zip(icons)
                    .all(|(had, new)| had.0 == new.0 && had.1 == new.1);
            if !same {
                for image in capsule.images.drain(..) {
                    image.removeFromSuperview();
                }
                for (name, on) in icons {
                    if let Some(image) = symbol(name, *on) {
                        capsule.content.addSubview(&image);
                        capsule.images.push(image);
                    }
                }
                capsule.icons = icons
                    .iter()
                    .map(|(name, on)| ((*name).to_owned(), *on))
                    .collect();
            }
            // 15 pt on a 36 pt capsule, so the zoom and the text size carry to the icons.
            let size: Retained<AnyObject> = msg_send![
                class!(NSImageSymbolConfiguration),
                configurationWithPointSize: ICON * height / HEIGHT,
                weight: 0.3f64
            ];
            for (image, [x, cell]) in capsule.images.iter().zip(cells(icons.len(), width, height)) {
                let _: () = msg_send![&**image, setSymbolConfiguration: &*size];
                image.setFrame(NSRect::new(NSPoint::new(x, 0.), NSSize::new(cell, height)));
            }
            capsule.view.setHidden(false);
        }
    }
}

impl Drop for Chrome {
    fn drop(&mut self) {
        // AppKit lets a view with no parent be removed.
        if let Some(view) = &self.backdrop {
            view.removeFromSuperview();
        }
        for capsule in self.capsules.values() {
            capsule.view.removeFromSuperview();
        }
    }
}

/// Whether `view` is a child of `parent`.
///
/// # Safety
/// Both are live views, on the main thread.
unsafe fn inside(view: &NSView, parent: &NSView) -> bool {
    // SAFETY: a plain AppKit getter on a live view.
    let ours = unsafe { view.superview() };
    ours.as_deref().map(std::ptr::from_ref) == Some(std::ptr::from_ref(parent))
}

/// Gives `view` the light or dark look of the app, which need not be the system's.
///
/// # Safety
/// `view` is a live view, on the main thread.
unsafe fn look(view: &NSView, dark: bool) {
    let name = if dark {
        "NSAppearanceNameDarkAqua"
    } else {
        "NSAppearanceNameAqua"
    };
    // SAFETY: AppKit calls with the argument types their headers give.
    unsafe {
        let look: Option<Retained<AnyObject>> =
            msg_send![class!(NSAppearance), appearanceNamed: &*NSString::from_str(name)];
        let _: () = msg_send![view, setAppearance: look.as_deref()];
    }
}

/// The SF Symbol `name` as a view, in the label colour of its capsule's look, or the accent when `on`. GPUI's own icon
/// would lie under the glass and be blurred.
///
/// # Safety
/// On the main thread.
unsafe fn symbol(name: &str, on: bool) -> Option<Retained<NSView>> {
    // SAFETY: AppKit class methods with the argument types their headers give.
    unsafe {
        let image: Option<Retained<AnyObject>> = msg_send![
            class!(NSImage),
            imageWithSystemSymbolName: &*NSString::from_str(name),
            accessibilityDescription: None::<&NSString>
        ];
        let icon: Retained<NSView> = msg_send![class!(NSImageView), imageViewWithImage: &*image?];
        let colour: Retained<AnyObject> = if on {
            msg_send![class!(NSColor), controlAccentColor]
        } else {
            msg_send![class!(NSColor), labelColor]
        };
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

    /// Three 36 pt buttons between two 6 pt ends: each icon stands over its button. One round button fills its capsule
    /// less the ends, and the ends grow with the capsule (the zoom).
    #[test]
    fn a_capsules_icons_stand_over_its_buttons() {
        assert_eq!(cells(3, 120., 36.), [[6., 36.], [42., 36.], [78., 36.]]);
        assert_eq!(cells(1, 48., 36.), [[6., 36.]]);
        assert_eq!(cells(1, 96., 72.), [[12., 72.]]);
        assert!(cells(0, 36., 36.).is_empty());
    }

    /// The glass is there exactly when this macOS has `NSGlassEffectView` (26 and later), and making its class twice is
    /// safe. Off the main thread, as tests run, nothing native is made at all.
    #[test]
    fn the_glass_is_there_only_where_macos_has_it() {
        assert_eq!(available(), AnyClass::get(c"NSGlassEffectView").is_some());
        assert_eq!(available(), glass_class().is_some());
        if MainThreadMarker::new().is_none() {
            assert!(Chrome::new().is_none());
        }
    }
}
