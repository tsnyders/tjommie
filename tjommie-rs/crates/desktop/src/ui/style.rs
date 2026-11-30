//! The Aegis design tokens as GPUI styles: theme access, design px as rems (so they follow the app zoom), shadows,
//! type styles and the focus ring. Shadows stay in px and don't zoom (accepted, as in the spike).

use desktop_host::device_settings::{Density, KilnGlass, TextSize, Theme as Mode, ThemeSkin};
use gpui::{
    App, BoxShadow, Div, FocusHandle, FontWeight, Global, Hsla, ParentElement as _, Rems, Rgba,
    Styled, Window, WindowAppearance, WindowBackgroundAppearance, div, point, px, rems,
};

use crate::assets::{DISPLAY_FAMILY, MONO_FAMILY, TEXT_FAMILY};
use crate::guard::guarded;
#[cfg(target_os = "macos")]
use crate::guard::guarded_async;
use crate::theme::{FontRole, Palette, Shadow, TextStyle, Theme};

pub fn theme(cx: &App) -> &Theme {
    cx.global::<Theme>()
}

/// The current mode's colours. `color.light` holds the mode shown: `show_appearance` puts the dark colours there in
/// dark mode, so every view follows the mode through it (and `shadow.light` the same way).
pub fn palette(cx: &App) -> &Palette {
    &theme(cx).color.light
}

/// How this device chose to look (Settings, Appearance; saved in `desktop-ui.json`): the mode, the theme (Aegis, or Kiln
/// on a Mac), the text size and the spacing.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Appearance {
    pub mode: Mode,
    pub skin: ThemeSkin,
    /// Kiln's glass as chosen (Frosted or Liquid glass); unset is this Mac's default ([`effective_glass`]).
    pub glass: Option<KilnGlass>,
    pub text: TextSize,
    pub density: Density,
}

impl Global for Appearance {}

impl Appearance {
    /// The rem's scale: Large is 112.5 % and Larger 125 % (`globals.css`).
    pub fn text_scale(self) -> f32 {
        match self.text {
            TextSize::System => 1.0,
            TextSize::Large => 1.125,
            TextSize::Larger => 1.25,
        }
    }

    pub fn compact(self) -> bool {
        self.density == Density::Compact
    }
}

/// The appearance shown (the default, comfortable and system-sized, before one is chosen).
pub fn appearance(cx: &App) -> Appearance {
    cx.try_global::<Appearance>().copied().unwrap_or_default()
}

/// The gap between cards in a grid: 16 px, or 8 px in compact spacing (`[data-slot="bot-list"]` in `globals.css`).
pub fn card_gap(cx: &App) -> Rems {
    if appearance(cx).compact() {
        r(8.)
    } else {
        r(theme(cx).space.s16)
    }
}

/// The Aegis theme as it loaded, with both modes: the theme shown is made from it (or from Kiln).
struct Aegis(Theme);

impl Global for Aegis {}

/// Kiln as it loaded, the first time it was shown.
struct Kiln(Theme);

impl Global for Kiln {}

/// Whether macOS asks apps for less transparency (Reduce transparency or Increase contrast, plan Track K): Kiln then
/// shows its solid fills over an opaque window. Read at the first show; `services` follows it on a Mac.
#[derive(Clone, Copy)]
pub struct LessTransparency(pub bool);

impl Global for LessTransparency {}

/// The theme shown for a choice: Kiln on a Mac only (the owner keeps every new theme to macOS), Aegis everywhere else.
pub fn shown_skin(skin: ThemeSkin) -> ThemeSkin {
    if cfg!(target_os = "macos") {
        skin
    } else {
        ThemeSkin::Aegis
    }
}

/// `base`'s colours as shown: the mode's, with its solid fills in place of its translucent ones with less transparency.
pub fn shown_palette(base: &Theme, dark: bool, solid: bool) -> Palette {
    let (colors, fills) = if dark {
        (&base.color.dark, &base.reduce_transparency.dark)
    } else {
        (&base.color.light, &base.reduce_transparency.light)
    };
    if solid {
        colors.clone().solid(fills)
    } else {
        colors.clone()
    }
}

/// `base` as shown: its colours as `shown_palette` makes them and, in dark mode, its dark shadows, both where the light
/// ones were (every view reads those).
pub fn shown(base: &Theme, dark: bool, solid: bool) -> Theme {
    let mut shown = base.clone();
    shown.color.light = shown_palette(base, dark, solid);
    if dark {
        shown.shadow.light = shown.shadow.dark.clone();
    }
    shown
}

/// Whether `mode` shows dark now: System follows the app mode of Windows or macOS.
fn is_dark(mode: Mode, cx: &App) -> bool {
    match mode {
        Mode::Dark => true,
        Mode::Light => false,
        Mode::System => matches!(
            cx.window_appearance(),
            WindowAppearance::Dark | WindowAppearance::VibrantDark
        ),
    }
}

/// `skin`'s colours as they would show now, in the mode and transparency in force: the theme cards' pictures (TK.5).
pub fn preview(skin: ThemeSkin, cx: &mut App) -> Palette {
    let (dark, solid) = (is_dark(appearance(cx).mode, cx), less_transparency(cx));
    if skin == ThemeSkin::Kiln
        && kiln_loaded(cx)
        && let Some(kiln) = cx.try_global::<Kiln>()
    {
        return shown_palette(&kiln.0, dark, solid);
    }
    match cx.try_global::<Aegis>() {
        Some(aegis) => shown_palette(&aegis.0, dark, solid),
        None => palette(cx).clone(),
    }
}

/// What a window shows behind the theme's colours (TK.2): Kiln's glass is drawn over the blurred desktop; anything else,
/// Kiln's solid fills included, over an opaque window, which draws a translucent fill over black.
pub fn backdrop_for(skin: ThemeSkin, solid: bool) -> WindowBackgroundAppearance {
    match (shown_skin(skin), solid) {
        (ThemeSkin::Kiln, false) => WindowBackgroundAppearance::Blurred,
        _ => WindowBackgroundAppearance::Opaque,
    }
}

/// The backdrop every window takes now.
pub fn window_background(cx: &App) -> WindowBackgroundAppearance {
    backdrop_for(appearance(cx).skin, less_transparency(cx))
}

/// Whether macOS asks for less transparency now (as last read).
pub fn less_transparency(cx: &App) -> bool {
    cx.try_global::<LessTransparency>()
        .is_some_and(|less| less.0)
}

/// Loads Kiln the first time it is shown; false (and logged) if its file doesn't read, so Aegis shows instead.
fn kiln_loaded(cx: &mut App) -> bool {
    if cx.has_global::<Kiln>() {
        return true;
    }
    match Theme::kiln() {
        Ok(kiln) => {
            cx.set_global(Kiln(kiln));
            true
        }
        Err(error) => {
            log::error!("The Kiln theme does not load: {error}");
            false
        }
    }
}

/// Shows `chosen`: the theme chosen (Aegis on Windows), in the mode chosen, with its solid fills when macOS asks for less
/// transparency; the rem follows the text size (on top of the zoom), every window takes the theme's backdrop and draws
/// again. System follows the app mode of Windows or macOS when chosen and at start.
/// ponytail: a change of the system's mode while the app runs shows at the next start or choice; `observe_window_appearance`
/// on the main window would follow it live.
pub fn show_appearance(chosen: Appearance, cx: &mut App) {
    let aegis = match cx.try_global::<Aegis>() {
        Some(aegis) => aegis.0.clone(),
        None => {
            let loaded = theme(cx).clone();
            cx.set_global(Aegis(loaded.clone()));
            loaded
        }
    };
    let base = match shown_skin(chosen.skin) {
        ThemeSkin::Kiln if kiln_loaded(cx) => {
            cx.try_global::<Kiln>().map_or(aegis, |kiln| kiln.0.clone())
        }
        _ => aegis,
    };
    if cx.try_global::<LessTransparency>().is_none() {
        cx.set_global(LessTransparency(
            desktop_host::shell::transparency::reduced(),
        ));
    }
    let shown = shown(&base, is_dark(chosen.mode, cx), less_transparency(cx));
    let before = appearance(cx).text_scale();
    cx.set_global(shown);
    cx.set_global(chosen);
    let kit = gpui_kit::component::Theme::global_mut(cx);
    kit.font_size *= chosen.text_scale() / before;
    cx.refresh_windows();
    give_windows_the_backdrop(cx);
}

/// Shows the appearance again after macOS's Reduce transparency or Increase contrast changed (TK.3).
#[cfg(any(test, target_os = "macos"))]
pub fn set_less_transparency(less: bool, cx: &mut App) {
    cx.set_global(LessTransparency(less));
    show_appearance(appearance(cx), cx);
}

/// Holds the watcher of Reduce transparency for the app's life.
#[cfg(target_os = "macos")]
struct TransparencyWatcher {
    _watcher: desktop_host::shell::transparency::Watcher,
}

#[cfg(target_os = "macos")]
impl Global for TransparencyWatcher {}

/// Follows macOS's Reduce transparency and Increase contrast while the app runs (TK.3): Kiln turns solid, or back to
/// glass, in every window at once.
#[cfg(target_os = "macos")]
pub fn follow_less_transparency(cx: &mut App) {
    use futures::StreamExt as _;
    let (changed, mut changes) = futures::channel::mpsc::unbounded();
    let watcher = desktop_host::shell::transparency::watch(move |less| {
        let _ = changed.unbounded_send(less);
    });
    cx.set_global(TransparencyWatcher { _watcher: watcher });
    cx.spawn(async move |cx| {
        guarded_async("follow Reduce transparency", async move {
            while let Some(less) = changes.next().await {
                cx.update(|cx| set_less_transparency(less, cx));
            }
        })
        .await
    })
    .detach();
}

/// The backdrop a window was given last (TK.2). GPUI's test windows ignore a backdrop, so this is how a test sees the
/// windows take it (Track K review I2).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct GivenBackdrop(pub WindowBackgroundAppearance);

impl Global for GivenBackdrop {}

/// Whether the Liquid Glass a window was given last is on (the Liquid Glass spike), as [`GivenBackdrop`] for the backdrop.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct GivenGlass(pub bool);

impl Global for GivenGlass {}

/// A test's answer to whether this Mac has Liquid Glass (CI's macOS 15 has not): unset, the Mac is asked.
#[derive(Clone, Copy, Debug)]
pub struct LiquidGlass(pub bool);

impl Global for LiquidGlass {}

/// Kiln's glass as this Mac draws it (the Liquid Glass spike, level A). Where the Mac has Liquid Glass (macOS 26 and
/// later) the window is transparent and AppKit's glass lies behind the app's view (`shell::glass`), so GPUI adds no blur of
/// its own; where it hasn't, GPUI's behind-window blur as before. An opaque window (Aegis, Kiln's solid fills under Reduce
/// transparency or Increase contrast) never gets glass. Returns what GPUI is given, and whether the glass is on.
pub fn glass_plan(
    backdrop: WindowBackgroundAppearance,
    liquid_glass: bool,
) -> (WindowBackgroundAppearance, bool) {
    match backdrop {
        WindowBackgroundAppearance::Blurred if liquid_glass => {
            (WindowBackgroundAppearance::Transparent, true)
        }
        other => (other, false),
    }
}

/// Kiln's glass as a Mac shows it: Frosted when chosen, or where the Mac has no Liquid Glass (a Liquid choice made on
/// another Mac included); Liquid glass otherwise, so it is the default where the Mac has it.
pub fn effective_glass(chosen: Option<KilnGlass>, liquid_glass: bool) -> KilnGlass {
    match chosen {
        Some(KilnGlass::Frosted) => KilnGlass::Frosted,
        _ if liquid_glass => KilnGlass::Liquid,
        _ => KilnGlass::Frosted,
    }
}

/// Kiln's glass shown now ([`effective_glass`] of this device's choice and this Mac).
pub fn kiln_glass(cx: &App) -> KilnGlass {
    effective_glass(appearance(cx).glass, liquid_glass(cx))
}

/// Whether this Mac has Liquid Glass (macOS 26 and later), unless a test says otherwise.
pub fn liquid_glass(cx: &App) -> bool {
    cx.try_global::<LiquidGlass>()
        .map_or_else(desktop_host::shell::glass::available, |glass| glass.0)
}

/// Puts AppKit's Liquid Glass behind `window`'s view, or takes it away. Only where this Mac really has it, so a test's
/// window (no native window behind it) and macOS 15 to 25 are never touched.
#[cfg(target_os = "macos")]
fn put_glass(window: &Window, on: bool) {
    use raw_window_handle::{HasWindowHandle, RawWindowHandle};
    if !desktop_host::shell::glass::available() {
        return;
    }
    // The trait's, not `Window::window_handle` (GPUI's own handle, which wins a method call).
    let Ok(handle) = HasWindowHandle::window_handle(window) else {
        return;
    };
    if let RawWindowHandle::AppKit(appkit) = handle.as_raw() {
        // SAFETY: GPUI's own NSView of this live window, on the main thread, where every backdrop is given.
        unsafe { desktop_host::shell::glass::set(appkit.ns_view, on) }
    }
}

/// Windows has no Kiln, so no glass.
#[cfg(not(target_os = "macos"))]
fn put_glass(_window: &Window, _on: bool) {}

/// Gives `window` the backdrop the theme shown needs (TK.2): the main window as the services start, the Logins window as
/// it opens, every window when the theme or the transparency changes. Windows' windows keep theirs (no Kiln there). On a
/// Mac with Liquid Glass, Kiln's backdrop is that glass (`glass_plan`).
pub fn give_backdrop(window: &mut Window, cx: &mut App) {
    if !cfg!(target_os = "macos") {
        return;
    }
    let liquid = kiln_glass(cx) == KilnGlass::Liquid;
    let (backdrop, glass) = glass_plan(window_background(cx), liquid);
    window.set_background_appearance(backdrop);
    put_glass(window, glass);
    cx.set_global(GivenBackdrop(backdrop));
    cx.set_global(GivenGlass(glass));
}

/// Gives every open window its backdrop once the current update ends: a window can't be changed while it handles the
/// click that chose the theme.
fn give_windows_the_backdrop(cx: &mut App) {
    if !cfg!(target_os = "macos") {
        return;
    }
    cx.defer(|cx| {
        guarded("give the windows the theme's backdrop", || {
            for window in cx.windows() {
                let _ = window.update(cx, |_, window, cx| give_backdrop(window, cx));
            }
        });
    });
}

/// A design length in px, as rems.
pub fn r(px: f32) -> Rems {
    rems(px / 16.0)
}

pub fn hsla(color: Rgba) -> Hsla {
    Hsla::from(color)
}

pub fn shadows(layers: &[Shadow]) -> Vec<BoxShadow> {
    layers
        .iter()
        .map(|layer| BoxShadow {
            color: hsla(layer.color),
            offset: point(px(layer.x), px(layer.y)),
            blur_radius: px(layer.blur),
            spread_radius: px(layer.spread),
            inset: false,
        })
        .collect()
}

pub fn family(role: FontRole) -> &'static str {
    match role {
        FontRole::Text => TEXT_FAMILY,
        FontRole::Display => DISPLAY_FAMILY,
        FontRole::Mono => MONO_FAMILY,
    }
}

pub trait TypeExt: Styled + Sized {
    /// One of the theme's type styles: family, weight, size and line height.
    fn type_style(self, style: &TextStyle) -> Self {
        self.font_family(family(style.font))
            .font_weight(FontWeight(style.weight))
            .text_size(r(style.size))
            .line_height(r(style.line_height))
    }
}

impl<E: Styled> TypeExt for E {}

/// Whether `focus` should show its ring: focused, and reached by keyboard.
pub fn focus_visible(focus: &FocusHandle, window: &Window) -> bool {
    focus.is_focused(window) && window.last_input_was_keyboard()
}

/// The focus ring while `focus` shows keyboard focus; for a control a link has just focused by mouse, the reveal alone, so
/// it still scrolls into view with no ring (M5 review M9).
pub fn ring_or_reveal(
    focus: &FocusHandle,
    radius: f32,
    window: &Window,
    cx: &App,
) -> Option<gpui::AnyElement> {
    use gpui::IntoElement as _;
    if focus_visible(focus, window) {
        return Some(focus_ring(radius, cx).into_any_element());
    }
    crate::ui::primitives::scroll::wants_reveal(focus, window, cx)
        .then(|| crate::ui::primitives::scroll::reveal().into_any_element())
}

/// The Aegis focus ring (2 px ink, 2 px gap): a child laid over the element's edge, for an element with this corner
/// radius in design px. Add it to a `relative()` element while `focus_visible`. It also scrolls its element into view
/// in the nearest scroll area (`primitives::scroll`, T5.6): keyboard focus never sits below the fold.
pub fn focus_ring(radius: f32, cx: &App) -> Div {
    let size = &theme(cx).size;
    let outset = size.focus_ring + size.focus_offset;
    div()
        .absolute()
        .top(px(-outset))
        .left(px(-outset))
        .right(px(-outset))
        .bottom(px(-outset))
        .rounded(r(radius + outset))
        .border(px(size.focus_ring))
        .border_color(hsla(palette(cx).state.focus))
        .child(crate::ui::primitives::scroll::reveal())
}

#[cfg(test)]
mod tests {
    use desktop_host::device_settings::{KilnGlass, Theme as Mode, ThemeSkin};
    use gpui::{TestAppContext, WindowBackgroundAppearance};

    use super::{
        Appearance, GivenBackdrop, GivenGlass, LessTransparency, LiquidGlass, backdrop_for,
        effective_glass, glass_plan, palette, set_less_transparency, show_appearance, shown,
        shown_skin, window_background,
    };
    use crate::theme::Theme;

    /// Plan Track K, owner decision: Kiln is for macOS only.
    #[test]
    fn kiln_shows_on_a_mac_only() {
        let kiln = if cfg!(target_os = "macos") {
            ThemeSkin::Kiln
        } else {
            ThemeSkin::Aegis
        };
        assert_eq!(shown_skin(ThemeSkin::Kiln), kiln);
        assert_eq!(shown_skin(ThemeSkin::Aegis), ThemeSkin::Aegis);
    }

    /// Dark mode shows the dark colours and shadows, and less transparency puts the solid fills in place of the glass,
    /// leaving every other role as it was.
    #[test]
    fn the_theme_shown_takes_the_modes_colours_and_the_solid_fills_when_asked() {
        let kiln = Theme::kiln().unwrap();
        assert_eq!(shown(&kiln, false, false).color.light, kiln.color.light);
        let dark = shown(&kiln, true, false);
        assert_eq!(dark.color.light, kiln.color.dark);
        assert_eq!(dark.shadow.light, kiln.shadow.dark);
        let solid = shown(&kiln, true, true).color.light;
        let fills = &kiln.reduce_transparency.dark;
        assert_eq!(solid.surface.frame, fills.surface.frame);
        assert_eq!(solid.surface.paper, fills.surface.paper);
        assert_eq!(solid.glass.frame_need, fills.glass.frame_need);
        assert_eq!(
            solid.surface.sunk, kiln.color.dark.surface.sunk,
            "no solid fill: stays"
        );
        assert_eq!(solid.glass.selection, kiln.color.dark.glass.selection);
        let light = shown(&kiln, false, true).color.light;
        assert_eq!(
            light.surface.frame,
            kiln.reduce_transparency.light.surface.frame
        );
    }

    fn start(less: bool, cx: &mut TestAppContext) {
        cx.update(|cx| {
            gpui_kit::init(cx);
            cx.set_global(Theme::aegis().unwrap());
            cx.set_global(LessTransparency(less));
        });
    }

    /// A Kiln choice shows Kiln on a Mac. Anywhere else it shows Aegis exactly as before: the owner keeps Windows as it
    /// is.
    #[gpui::test]
    fn a_kiln_choice_shows_kiln_on_a_mac_and_aegis_elsewhere(cx: &mut TestAppContext) {
        start(false, cx);
        cx.update(|cx| {
            let kiln = Appearance {
                mode: Mode::Light,
                skin: ThemeSkin::Kiln,
                ..Appearance::default()
            };
            show_appearance(kiln, cx);
            let expected = if cfg!(target_os = "macos") {
                Theme::kiln()
            } else {
                Theme::aegis()
            };
            assert_eq!(palette(cx), &expected.unwrap().color.light);
        });
    }

    /// TK.2: Kiln's glass is drawn over the blurred desktop, on a Mac only; Kiln's solid fills and Aegis over an opaque
    /// window.
    #[test]
    fn only_kilns_glass_on_a_mac_is_drawn_over_the_blur() {
        let glass = if cfg!(target_os = "macos") {
            WindowBackgroundAppearance::Blurred
        } else {
            WindowBackgroundAppearance::Opaque
        };
        assert_eq!(backdrop_for(ThemeSkin::Kiln, false), glass);
        assert_eq!(
            backdrop_for(ThemeSkin::Kiln, true),
            WindowBackgroundAppearance::Opaque
        );
        assert_eq!(
            backdrop_for(ThemeSkin::Aegis, false),
            WindowBackgroundAppearance::Opaque
        );
        assert_eq!(
            backdrop_for(ThemeSkin::Aegis, true),
            WindowBackgroundAppearance::Opaque
        );
    }

    /// The Liquid Glass spike: Kiln's blurred glass becomes Liquid Glass in a transparent window where the Mac has it, and
    /// stays GPUI's blur where it hasn't (macOS 15 to 25); an opaque window (Aegis, Kiln's solid fills) never gets glass.
    #[test]
    fn kiln_glass_is_liquid_glass_only_where_the_mac_has_it() {
        use WindowBackgroundAppearance::{Blurred, Opaque, Transparent};
        assert_eq!(glass_plan(Blurred, true), (Transparent, true));
        assert_eq!(
            glass_plan(Blurred, false),
            (Blurred, false),
            "macOS 15 to 25 keep the blur"
        );
        assert_eq!(
            glass_plan(Opaque, true),
            (Opaque, false),
            "Aegis and Kiln's solid fills: no glass"
        );
        assert_eq!(glass_plan(Opaque, false), (Opaque, false));
    }

    /// The Liquid Glass choice: Liquid glass by default where the Mac has it, Frosted where it hasn't (a Liquid choice
    /// brought from another Mac included), and Frosted whenever it is chosen.
    #[test]
    fn kilns_glass_is_liquid_by_default_where_the_mac_has_it() {
        assert_eq!(effective_glass(None, true), KilnGlass::Liquid);
        assert_eq!(effective_glass(None, false), KilnGlass::Frosted);
        assert_eq!(
            effective_glass(Some(KilnGlass::Frosted), true),
            KilnGlass::Frosted
        );
        assert_eq!(
            effective_glass(Some(KilnGlass::Liquid), true),
            KilnGlass::Liquid
        );
        assert_eq!(
            effective_glass(Some(KilnGlass::Liquid), false),
            KilnGlass::Frosted,
            "a Mac before macOS 26 can't show it"
        );
    }

    /// The Liquid Glass spike: on a Mac that has Liquid Glass, Kiln's windows take it in place of the blur, and lose it as
    /// Aegis shows or macOS asks for less transparency; on one that hasn't (CI's macOS 15), they keep the blur. Windows
    /// gives no backdrop at all.
    #[gpui::test]
    fn kilns_windows_take_liquid_glass_and_give_it_back(cx: &mut TestAppContext) {
        let given = |cx: &mut TestAppContext| {
            cx.update(|cx| {
                (
                    cx.try_global::<GivenBackdrop>().map(|given| given.0),
                    cx.try_global::<GivenGlass>().map(|given| given.0),
                )
            })
        };
        let show_with = |skin: ThemeSkin, glass: Option<KilnGlass>, cx: &mut TestAppContext| {
            cx.update(|cx| {
                show_appearance(
                    Appearance {
                        mode: Mode::Light,
                        skin,
                        glass,
                        ..Appearance::default()
                    },
                    cx,
                )
            });
            cx.run_until_parked();
        };
        let show = |skin: ThemeSkin, cx: &mut TestAppContext| show_with(skin, None, cx);
        start(false, cx);
        cx.add_empty_window();
        if !cfg!(target_os = "macos") {
            show(ThemeSkin::Kiln, cx);
            assert_eq!(given(cx), (None, None), "Windows: no backdrop, no glass");
            return;
        }
        use WindowBackgroundAppearance::{Blurred, Opaque, Transparent};
        cx.update(|cx| cx.set_global(LiquidGlass(true)));
        show(ThemeSkin::Kiln, cx);
        assert_eq!(
            given(cx),
            (Some(Transparent), Some(true)),
            "Kiln: Liquid Glass"
        );
        cx.update(|cx| set_less_transparency(true, cx));
        cx.run_until_parked();
        assert_eq!(
            given(cx),
            (Some(Opaque), Some(false)),
            "solid fills: no glass"
        );
        cx.update(|cx| set_less_transparency(false, cx));
        cx.run_until_parked();
        assert_eq!(
            given(cx),
            (Some(Transparent), Some(true)),
            "back to the glass"
        );
        show_with(ThemeSkin::Kiln, Some(KilnGlass::Frosted), cx);
        assert_eq!(
            given(cx),
            (Some(Blurred), Some(false)),
            "Frosted chosen: the blur"
        );
        show_with(ThemeSkin::Kiln, Some(KilnGlass::Liquid), cx);
        assert_eq!(
            given(cx),
            (Some(Transparent), Some(true)),
            "Liquid glass chosen again"
        );
        show(ThemeSkin::Aegis, cx);
        assert_eq!(given(cx), (Some(Opaque), Some(false)), "Aegis: no glass");
        cx.update(|cx| cx.set_global(LiquidGlass(false)));
        show(ThemeSkin::Kiln, cx);
        assert_eq!(
            given(cx),
            (Some(Blurred), Some(false)),
            "no Liquid Glass: the blur"
        );
    }

    /// TK.3: when macOS asks for less transparency while Kiln shows, Kiln turns solid over an opaque window at once, and
    /// back to glass over the blur when it stops asking. Windows shows Aegis throughout.
    #[gpui::test]
    fn less_transparency_turns_kiln_solid_and_back_at_once(cx: &mut TestAppContext) {
        start(false, cx);
        cx.add_empty_window();
        let mac = cfg!(target_os = "macos");
        let (kiln, aegis) = (Theme::kiln().unwrap(), Theme::aegis().unwrap());
        let aegis = aegis.color.light.surface.frame;
        let frame = |cx: &mut TestAppContext| cx.update(|cx| palette(cx).surface.frame);
        let backdrop = |cx: &mut TestAppContext| cx.update(|cx| window_background(cx));
        // What the open window was given (review I2): each step is an update of its own, at whose end the windows take
        // their backdrop.
        let given = |cx: &mut TestAppContext| {
            cx.update(|cx| cx.try_global::<GivenBackdrop>().map(|given| given.0))
        };
        cx.update(|cx| {
            let kiln = Appearance {
                mode: Mode::Light,
                skin: ThemeSkin::Kiln,
                ..Appearance::default()
            };
            show_appearance(kiln, cx);
        });
        cx.update(|cx| set_less_transparency(true, cx));
        let solid = if mac {
            kiln.reduce_transparency.light.surface.frame
        } else {
            aegis
        };
        assert_eq!(frame(cx), solid);
        assert_eq!(backdrop(cx), WindowBackgroundAppearance::Opaque);
        assert_eq!(given(cx), mac.then_some(WindowBackgroundAppearance::Opaque));
        cx.update(|cx| set_less_transparency(false, cx));
        let glass = if mac {
            kiln.color.light.surface.frame
        } else {
            aegis
        };
        assert_eq!(frame(cx), glass);
        let blur = if mac {
            WindowBackgroundAppearance::Blurred
        } else {
            WindowBackgroundAppearance::Opaque
        };
        assert_eq!(backdrop(cx), blur);
        assert_eq!(
            given(cx),
            mac.then_some(WindowBackgroundAppearance::Blurred),
            "a Mac's window takes it; Windows' windows are left as they are"
        );
    }
}
