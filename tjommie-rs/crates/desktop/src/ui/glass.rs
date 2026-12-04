//! SPIKE (branch `mac/glass-spike`; never merged without the owner): Apple's own Liquid Glass over ONE control, the
//! thread's round "scroll to the newest message" button, where messages really pass under it. `under()` is laid over
//! the button; each frame it is painted it puts an `NSGlassEffectView` (`desktop_host::shell::glass`) at its bounds,
//! above GPUI's Metal view. The shell calls `frame()` each time it draws, and a frame that painted no `under()` hides
//! the glass. Kiln on a Mac with macOS 26 or later only; anything else draws what it always did.

use gpui::{App, Bounds, IntoElement, Pixels, Styled, canvas};

/// Whether a window asks for Apple's glass: it draws Kiln's Liquid controls on a Mac (`liquid`), and macOS doesn't ask
/// for less transparency.
pub fn wanted(liquid: bool, less_transparency: bool) -> bool {
    cfg!(target_os = "macos") && liquid && !less_transparency
}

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

/// Whether Apple's glass is in the window now, so the control under it draws nothing of its own. Never in a test
/// window, on Windows, or before macOS 26.
pub fn live(cx: &App) -> bool {
    #[cfg(target_os = "macos")]
    return cx
        .try_global::<mac::Overlay>()
        .is_some_and(|overlay| overlay.glass.is_some());
    #[cfg(not(target_os = "macos"))]
    {
        let _ = cx;
        false
    }
}

/// The shell draws a frame: once it is painted, glass that no `under()` placed in it is hidden.
pub fn frame(cx: &mut App) {
    #[cfg(target_os = "macos")]
    mac::frame(cx);
    #[cfg(not(target_os = "macos"))]
    let _ = cx;
}

/// Fills its parent and draws nothing itself: Apple's glass follows its bounds.
pub fn under() -> impl IntoElement {
    canvas(
        |_, _, _| (),
        |bounds, (), window, cx| {
            #[cfg(target_os = "macos")]
            mac::place(bounds, window, cx);
            #[cfg(not(target_os = "macos"))]
            let _ = (bounds, window, cx);
        },
    )
    .absolute()
    .size_full()
}

#[cfg(target_os = "macos")]
mod mac {
    use desktop_host::shell::glass::Glass;
    use gpui::{App, Bounds, Global, Pixels, Subscription, Window};
    use raw_window_handle::{HasWindowHandle, RawWindowHandle};

    use crate::guard::guarded;

    #[derive(Default)]
    pub(super) struct Overlay {
        pub glass: Option<Glass>,
        /// An `under()` was painted since the shell last began a frame.
        placed: bool,
        /// Drops the glass when a window closes, so it isn't kept with a closed window.
        closed: Option<Subscription>,
    }

    impl Global for Overlay {}

    pub(super) fn frame(cx: &mut App) {
        let Some(overlay) = cx.try_global::<Overlay>() else {
            return;
        };
        if overlay.glass.is_none() {
            return;
        }
        cx.global_mut::<Overlay>().placed = false;
        cx.defer(|cx| {
            guarded("hide Apple's glass when its control is gone", || {
                let overlay = cx.global::<Overlay>();
                if let (false, Some(glass)) = (overlay.placed, &overlay.glass) {
                    glass.hide();
                }
            });
        });
    }

    pub(super) fn place(bounds: Bounds<Pixels>, window: &mut Window, cx: &mut App) {
        let Ok(RawWindowHandle::AppKit(handle)) =
            HasWindowHandle::window_handle(window).map(|handle| handle.as_raw())
        else {
            return;
        };
        let dark = crate::ui::style::dark_now(cx);
        let overlay = cx.default_global::<Overlay>();
        if overlay.glass.is_none() {
            overlay.glass = Glass::new();
            if overlay.glass.is_none() {
                return;
            }
            // The control still drew itself this frame: the next one leaves it to the glass.
            window.request_animation_frame();
        }
        overlay.placed = true;
        if let Some(glass) = &overlay.glass {
            // SAFETY: GPUI's own view of this window, live while the window paints, on the main thread.
            unsafe { glass.place(handle.ns_view, super::rect(bounds), dark) };
        }
        if cx.global::<Overlay>().closed.is_none() {
            let closed = cx.on_window_closed(|cx, _| {
                guarded("drop Apple's glass with its window", || {
                    cx.global_mut::<Overlay>().glass = None;
                });
            });
            cx.global_mut::<Overlay>().closed = Some(closed);
        }
    }
}

#[cfg(test)]
mod tests {
    use gpui::{ParentElement as _, TestAppContext, point, px, size};

    use super::*;

    /// Apple's glass is for Kiln's Liquid controls on a Mac, and never when macOS asks for less transparency. Windows
    /// never asks for it, whatever else is true.
    #[test]
    fn only_kiln_on_a_mac_with_transparency_asks_for_apples_glass() {
        let mac = cfg!(target_os = "macos");
        assert_eq!(wanted(true, false), mac);
        assert!(!wanted(true, true));
        assert!(!wanted(false, false));
        assert!(!wanted(false, true));
    }

    /// The test build's frame opacity changes only a window that draws Kiln's glass: with no choice, or anywhere else
    /// (Aegis, Windows, less transparency), the frame is the theme's own fill, bit for bit.
    #[test]
    fn the_chosen_frame_opacity_shows_only_on_kilns_glass() {
        use crate::ui::style::frame_shown;
        let fill = gpui::rgba(0xEDE2_CDC7);
        assert_eq!(frame_shown(fill, None, true), fill);
        assert_eq!(frame_shown(fill, Some(40), false), fill);
        let shown = frame_shown(fill, Some(40), true);
        assert_eq!((shown.r, shown.g, shown.b), (fill.r, fill.g, fill.b));
        assert_eq!(shown.a, 0.4);
    }

    #[test]
    fn the_glass_takes_the_controls_bounds_in_points() {
        let bounds = Bounds::new(point(px(900.5), px(640.)), size(px(36.), px(36.)));
        assert_eq!(rect(bounds), [900.5, 640., 36., 36.]);
    }

    /// A test window has no AppKit view, so no glass is made: the control draws itself, as on Windows.
    #[gpui::test]
    fn a_window_without_an_appkit_view_gets_no_glass(cx: &mut TestAppContext) {
        let cx = cx.add_empty_window();
        cx.draw(point(px(0.), px(0.)), size(px(40.), px(40.)), |_, cx| {
            frame(cx);
            gpui::div().size_full().child(under())
        });
        cx.update(|_, cx| assert!(!live(cx)));
    }
}
