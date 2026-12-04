//! SPIKE (branch `mac/glass-spike`; never merged without the owner): Kiln drawn with AppKit's own materials
//! (`desktop_host::shell::glass`), where the main window is a real one on macOS 26 or later (`style::native_glass`).
//! - `frame()`, which the shell calls each time it draws, keeps the frosted window under GPUI's view.
//! - `capsule()` is laid over a group of GPUI's buttons: each frame it is painted, Apple's glass with the group's
//!   icons takes its bounds, above GPUI's view. The buttons under it draw nothing but take the click and the keys.
//!
//! A frame that painted no `capsule()` for a key hides that glass. Anything else (Aegis, Windows, macOS before 26, less
//! transparency, a test window) draws what it always did.

use gpui::{App, Bounds, IntoElement, Pixels, Styled, Window, canvas};

/// `bounds` as `[x, top, width, height]` in points from the window's top left. GPUI's pixels are AppKit's points, zoom
/// and text size already in them.
pub fn rect(bounds: Bounds<Pixels>) -> [f64; 4] {
    [
        bounds.origin.x,
        bounds.origin.y,
        bounds.size.width,
        bounds.size.height,
    ]
    .map(|length| f64::from(f32::from(length)))
}

/// The services start: where `window` is a real one on a macOS with Apple's glass, Kiln is drawn with AppKit's
/// materials from now on.
pub fn start(window: &mut Window, cx: &mut App) {
    #[cfg(target_os = "macos")]
    mac::start(window, cx);
    #[cfg(not(target_os = "macos"))]
    let _ = (window, cx);
}

/// The shell draws a frame: keeps the frosted window under it and, once the frame is painted, hides the glass that no
/// `capsule()` placed in it. Says whether the window is drawn with AppKit's materials, so the frame paints nothing.
pub fn frame(window: &mut Window, cx: &mut App) -> bool {
    let native = crate::ui::style::native_glass(cx);
    #[cfg(target_os = "macos")]
    mac::frame(native, window, cx);
    #[cfg(not(target_os = "macos"))]
    let _ = window;
    native
}

/// Fills its parent and draws nothing itself: the glass `key` follows its bounds and carries `icons`, SF Symbols'
/// names, one over each button of the group, tinted with the accent when "on".
pub fn capsule(key: &'static str, icons: Vec<(&'static str, bool)>) -> impl IntoElement {
    canvas(
        |_, _, _| (),
        move |bounds, (), window, cx| {
            #[cfg(target_os = "macos")]
            mac::capsule(key, bounds, &icons, window, cx);
            #[cfg(not(target_os = "macos"))]
            let _ = (key, &icons, bounds, window, cx);
        },
    )
    .absolute()
    .size_full()
}

/// Hides the glass `key` now: its control is gone, and the shell may not draw again to notice.
pub fn hide(key: &str, cx: &App) {
    #[cfg(target_os = "macos")]
    mac::hide(key, cx);
    #[cfg(not(target_os = "macos"))]
    let _ = (key, cx);
}

#[cfg(target_os = "macos")]
mod mac {
    use std::ffi::c_void;
    use std::ptr::NonNull;

    use desktop_host::shell::glass::{Chrome, available};
    use gpui::{App, Bounds, Global, Pixels, Subscription, Window};
    use raw_window_handle::{HasWindowHandle, RawWindowHandle};

    use crate::guard::guarded;
    use crate::ui::style::{NativeGlass, appearance, dark_now, show_appearance};

    #[derive(Default)]
    struct Overlay {
        chrome: Option<Chrome>,
        /// Drops the native views when a window closes, so they aren't kept with a closed window.
        closed: Option<Subscription>,
    }

    impl Global for Overlay {}

    /// GPUI's own `NSView` of `window`; `None` for a test window.
    fn view(window: &Window) -> Option<NonNull<c_void>> {
        match HasWindowHandle::window_handle(window).map(|handle| handle.as_raw()) {
            Ok(RawWindowHandle::AppKit(handle)) => Some(handle.ns_view),
            _ => None,
        }
    }

    pub(super) fn start(window: &mut Window, cx: &mut App) {
        if available() && view(window).is_some() {
            cx.set_global(NativeGlass);
            show_appearance(appearance(cx), cx);
        }
    }

    pub(super) fn frame(native: bool, window: &mut Window, cx: &mut App) {
        if !native {
            // The theme or the transparency changed: the native views leave the window.
            if cx
                .try_global::<Overlay>()
                .is_some_and(|overlay| overlay.chrome.is_some())
            {
                cx.global_mut::<Overlay>().chrome = None;
            }
            return;
        }
        let Some(view) = view(window) else {
            return;
        };
        let dark = dark_now(cx);
        let overlay = cx.default_global::<Overlay>();
        if overlay.chrome.is_none() {
            overlay.chrome = Chrome::new();
        }
        let Some(chrome) = &mut overlay.chrome else {
            return;
        };
        // SAFETY: GPUI's own view of this window, live while the window draws, on the main thread.
        unsafe { chrome.backdrop(view, dark) };
        chrome.begin();
        cx.defer(|cx| {
            guarded("hide Apple's glass whose control is gone", || {
                if let Some(chrome) = &cx.global::<Overlay>().chrome {
                    chrome.end();
                }
            });
        });
        if cx.global::<Overlay>().closed.is_none() {
            let closed = cx.on_window_closed(|cx, _| {
                guarded("drop the native glass with its window", || {
                    cx.global_mut::<Overlay>().chrome = None;
                });
            });
            cx.global_mut::<Overlay>().closed = Some(closed);
        }
    }

    pub(super) fn capsule(
        key: &str,
        bounds: Bounds<Pixels>,
        icons: &[(&str, bool)],
        window: &mut Window,
        cx: &mut App,
    ) {
        let Some(view) = view(window) else {
            return;
        };
        if !cx.has_global::<Overlay>() {
            return;
        }
        if let Some(chrome) = &mut cx.global_mut::<Overlay>().chrome {
            // SAFETY: GPUI's own view of this window, live while the window paints, on the main thread.
            unsafe { chrome.capsule(view, key, super::rect(bounds), icons) };
        }
    }

    pub(super) fn hide(key: &str, cx: &App) {
        if let Some(chrome) = cx
            .try_global::<Overlay>()
            .and_then(|overlay| overlay.chrome.as_ref())
        {
            chrome.hide(key);
        }
    }
}

#[cfg(test)]
mod tests {
    use gpui::{ParentElement as _, TestAppContext, point, px, size};

    use super::*;

    #[test]
    fn the_glass_takes_the_controls_bounds_in_points() {
        let bounds = Bounds::new(point(px(900.5), px(640.)), size(px(36.), px(36.)));
        assert_eq!(rect(bounds), [900.5, 640., 36., 36.]);
    }

    /// A test window has no AppKit view, so starting on it turns nothing native on, and drawing a frame with a capsule
    /// in it makes no native view: every control draws itself, as on Windows.
    #[gpui::test]
    fn a_window_without_an_appkit_view_gets_no_native_glass(cx: &mut TestAppContext) {
        let cx = cx.add_empty_window();
        cx.update(start);
        cx.draw(
            point(px(0.), px(0.)),
            size(px(40.), px(40.)),
            |window, cx| {
                assert!(!frame(window, cx));
                gpui::div()
                    .size_full()
                    .child(capsule("test", vec![("chevron.down", false)]))
            },
        );
        cx.update(|_, cx| {
            hide("test", cx);
            assert!(!cx.has_global::<crate::ui::style::NativeGlass>());
            assert!(!crate::ui::style::native_glass(cx));
        });
    }
}
