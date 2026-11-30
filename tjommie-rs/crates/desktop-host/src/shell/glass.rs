//! Apple's Liquid Glass behind a window (plan Track K, the Liquid Glass spike, level A): on macOS 26 and later the Kiln
//! theme's window background is AppKit's `NSGlassEffectView` instead of GPUI's behind-window blur (an
//! `NSVisualEffectView`). Public API only, looked up at run time: the class exists from macOS 26, and the macOS 15 SDK the
//! app is built with has no headers for it, which Rust doesn't need. The view goes where GPUI puts its blur: in the
//! window's content view, below GPUI's own view, which keeps every click. macOS 15 to 25 and Windows have no Liquid Glass,
//! and the caller keeps today's blur or opaque window there.

/// Whether this Mac has Liquid Glass: AppKit's `NSGlassEffectView` class exists, which it does from macOS 26.
#[cfg(target_os = "macos")]
pub fn available() -> bool {
    objc2::runtime::AnyClass::get(c"NSGlassEffectView").is_some()
}

/// Windows has no Liquid Glass.
#[cfg(not(target_os = "macos"))]
pub fn available() -> bool {
    false
}

#[cfg(target_os = "macos")]
pub use mac::set;

#[cfg(target_os = "macos")]
mod mac {
    use std::ffi::c_void;
    use std::ptr::{NonNull, null_mut};

    use objc2::msg_send;
    use objc2::rc::{Allocated, Retained};
    use objc2::runtime::{AnyClass, AnyObject, Bool};
    use objc2_foundation::NSRect;

    /// `NSViewWidthSizable | NSViewHeightSizable`: the glass follows its window's size.
    const FILLS_ITS_WINDOW: usize = 2 | 16;
    /// `NSWindowBelow`: under every other view in the content view.
    const BELOW: isize = -1;
    /// `NSGlassEffectViewStyleRegular`, Apple's default (`Clear` wants a dimming layer under text to stay legible).
    const REGULAR: isize = 0;

    /// Puts Liquid Glass behind everything in the window `view` is in (`on`), or takes away the glass this put there.
    /// Does nothing where the class doesn't exist (macOS 15 to 25), or the view has no window.
    ///
    /// # Safety
    /// `view` is a live `NSView` (the window's raw handle), and this runs on the main thread.
    pub unsafe fn set(view: NonNull<c_void>, on: bool) {
        let Some(glass) = AnyClass::get(c"NSGlassEffectView") else {
            return;
        };
        let view = view.as_ptr().cast::<AnyObject>();
        // SAFETY: `view` is a live NSView on the main thread (the caller's promise); each message is public AppKit API
        // with the types its header gives, and `glass` exists, so it is only messaged on macOS 26 and later.
        unsafe {
            let window: *mut AnyObject = msg_send![view, window];
            if window.is_null() {
                return;
            }
            let content: *mut AnyObject = msg_send![window, contentView];
            if content.is_null() {
                return;
            }
            let there = put_there(content, glass);
            match (on, there) {
                (true, None) => {
                    let bounds: NSRect = msg_send![content, bounds];
                    let made: Allocated<AnyObject> = msg_send![glass, alloc];
                    let made: Retained<AnyObject> = msg_send![made, initWithFrame: bounds];
                    let _: () = msg_send![&*made, setAutoresizingMask: FILLS_ITS_WINDOW];
                    let _: () = msg_send![&*made, setStyle: REGULAR];
                    let _: () = msg_send![
                        content,
                        addSubview: &*made,
                        positioned: BELOW,
                        relativeTo: null_mut::<AnyObject>()
                    ];
                }
                (false, Some(there)) => {
                    let _: () = msg_send![there, removeFromSuperview];
                }
                _ => {}
            }
        }
    }

    /// The glass view in `content` (this module's: nothing else puts one there), if any.
    ///
    /// # Safety
    /// `content` is a live NSView on the main thread.
    unsafe fn put_there(content: *mut AnyObject, glass: &AnyClass) -> Option<*mut AnyObject> {
        // SAFETY: the caller's promise; `subviews` is an NSArray of NSViews.
        unsafe {
            let subviews: *mut AnyObject = msg_send![content, subviews];
            let count: usize = msg_send![subviews, count];
            (0..count).find_map(|at| {
                let sub: *mut AnyObject = msg_send![subviews, objectAtIndex: at];
                let is: Bool = msg_send![sub, isKindOfClass: glass];
                is.as_bool().then_some(sub)
            })
        }
    }
}

#[cfg(test)]
mod tests {
    /// The availability check is a run-time lookup: on macOS before 26 (the CI runner's 15) it finds no class, so nothing
    /// is ever sent to one; from 26 it does. On Windows there is none.
    #[test]
    fn liquid_glass_is_found_only_where_macos_has_it() {
        #[cfg(target_os = "macos")]
        {
            let version = objc2_foundation::NSProcessInfo::processInfo().operatingSystemVersion();
            assert_eq!(
                super::available(),
                version.majorVersion >= 26,
                "macOS {}",
                version.majorVersion
            );
        }
        #[cfg(not(target_os = "macos"))]
        assert!(!super::available());
    }
}
