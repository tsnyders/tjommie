//! The Aegis design tokens as GPUI styles: theme access, design px as rems (so they follow the app zoom), shadows,
//! type styles and the focus ring. Shadows stay in px and don't zoom (accepted, as in the spike).

use desktop_host::device_settings::{Density, TextSize, Theme as Mode, ThemeSkin};
use gpui::{
    App, BoxShadow, Div, FocusHandle, FontWeight, Global, Hsla, ParentElement as _, Rems, Rgba,
    Styled, Window, WindowAppearance, WindowBackgroundAppearance, div, point, px, rems,
};

use crate::assets::{DISPLAY_FAMILY, MONO_FAMILY, TEXT_FAMILY};
use crate::guard::guarded;
#[cfg(target_os = "macos")]
use crate::guard::guarded_async;
use crate::theme::{FontRole, LiquidSet, Palette, Shadow, TextStyle, Theme, TypeScale};
use crate::ui::shell::Chrome;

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

/// A three-sided inset (sides, top, bottom) in design px, for the composer's outer box and its card. The struct holds
/// numbers only; callers keep today's unit (`r()` rems or `px()`) when they apply them (plan 0.7.P1, §5).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Insets3 {
    pub sides: f32,
    pub top: f32,
    pub bottom: f32,
}

/// The Mac spacing pass's layout constants (plan 0.7.P1, §5), in design px. `spacing(cx)` picks the Windows (0.7.0)
/// or the Mac Comfortable/Compact profile by the window's chrome and the chosen density; a later worker (0.7.P2)
/// applies the values at the call sites. Windows stays byte-identical to 0.7.0.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Spacing {
    pub header_height: f32,
    pub header_hairline: f32,
    pub header_pr: f32,
    pub thread_top: f32,
    pub stamp_py: f32,
    pub thread_side: f32,
    pub thread_bottom: f32,
    pub row_gap: f32,
    pub turn_gap: f32,
    pub routine_above_gap: f32,
    pub routine_to_run_gap: f32,
    pub meta_gap: f32,
    pub bubble_px: f32,
    pub bubble_py: f32,
    pub bubble_max_w_ratio: f32,
    pub bubble_max_w_px: Option<f32>,
    pub tool_row_height: f32,
    pub tool_row_gap: f32,
    pub tool_block_inset: f32,
    pub md_paragraph_gap: f32,
    /// Between a Markdown list's items. Not drawn yet: gpui-kit sets that gap itself, a quarter of the body size (3.5 pt
    /// on a Mac, 3.625 px on Windows), and its `TextViewStyle` has no setting for it (`render_list_item`:
    /// https://github.com/longbridge/gpui-kit/blob/39ab849a93b5f15507b969164d49891db8d5b470/crates/base/src/text/node.rs#L3982).
    /// A Mac's 6 / 4 are the owner's approved values and apply once gpui-kit has one. Windows' is what 0.7.0 draws,
    /// 0.25 x its 14.5 px body exactly (the plan rounds it to 3.6), so applying the field can't move Windows.
    pub md_list_gap: f32,
    pub body_line_height: f32,
    pub composer_outer: Insets3,
    pub composer_card: Insets3,
    pub composer_text_to_buttons: f32,
    pub sidebar_nav_height: f32,
    pub sidebar_nav_gap: f32,
    pub sidebar_divider_my: f32,
    pub sidebar_recent_height: f32,
    pub sidebar_recent_gap: f32,
    pub sidebar_footer_top: f32,
    pub sidebar_footer_gap: f32,
    pub sidebar_footer_bottom: f32,
    pub settings_row_py: f32,
    pub settings_row_min_h: Option<f32>,
    pub settings_row_gap: f32,
    /// Between the cards of a grid (Agents, Rooms).
    pub card_gap: f32,
    /// Above a settings card.
    pub settings_card_gap: f32,
}

impl Spacing {
    /// Windows 0.7.0's exact layout constants, each verified against the §5 call sites. Only the settings row's
    /// padding/min height and the card grid gap differ in compact spacing: a settings card keeps 16 px above it in
    /// both, and a row's label sits 2 px over its description (`theme.space.s2`).
    pub fn windows(compact: bool) -> Spacing {
        Spacing {
            header_height: 52.,
            header_hairline: 0.,
            header_pr: 16.,
            thread_top: 10.,
            stamp_py: 8.,
            thread_side: 28.,
            thread_bottom: 12.,
            row_gap: 10.,
            turn_gap: 10.,
            routine_above_gap: 10.,
            routine_to_run_gap: 10.,
            meta_gap: 6.,
            bubble_px: 16.,
            bubble_py: 8.,
            bubble_max_w_ratio: 0.9,
            bubble_max_w_px: None,
            tool_row_height: 28.,
            tool_row_gap: 0.,
            tool_block_inset: 0.,
            md_paragraph_gap: 12.,
            md_list_gap: 3.625,
            body_line_height: 22.,
            composer_outer: Insets3 {
                sides: 16.,
                top: 0.,
                bottom: 16.,
            },
            composer_card: Insets3 {
                sides: 12.,
                top: 12.,
                bottom: 10.,
            },
            composer_text_to_buttons: 10.,
            sidebar_nav_height: 40.,
            sidebar_nav_gap: 2.,
            sidebar_divider_my: 16.,
            sidebar_recent_height: 36.,
            sidebar_recent_gap: 1.,
            sidebar_footer_top: 8.,
            sidebar_footer_gap: 8.,
            sidebar_footer_bottom: 16.,
            settings_row_py: if compact { 8. } else { 14. },
            settings_row_min_h: if compact { Some(44.) } else { None },
            settings_row_gap: 2.,
            card_gap: if compact { 8. } else { 16. },
            settings_card_gap: 16.,
        }
    }

    /// The owner-approved Mac Comfortable / Compact values from design/macos/spacing/index.html (plan 0.7.P0, §5).
    pub fn mac(compact: bool) -> Spacing {
        if compact {
            Spacing {
                header_height: 52.,
                header_hairline: 1.,
                header_pr: 16.,
                thread_top: 12.,
                stamp_py: 8.,
                thread_side: 24.,
                thread_bottom: 12.,
                row_gap: 8.,
                turn_gap: 14.,
                routine_above_gap: 14.,
                routine_to_run_gap: 8.,
                meta_gap: 6.,
                bubble_px: 16.,
                bubble_py: 9.,
                bubble_max_w_ratio: 0.82,
                bubble_max_w_px: Some(520.),
                tool_row_height: 28.,
                tool_row_gap: 2.,
                tool_block_inset: 2.,
                md_paragraph_gap: 8.,
                md_list_gap: 4.,
                body_line_height: 20.,
                composer_outer: Insets3 {
                    sides: 20.,
                    top: 4.,
                    bottom: 12.,
                },
                composer_card: Insets3 {
                    sides: 14.,
                    top: 10.,
                    bottom: 10.,
                },
                composer_text_to_buttons: 8.,
                sidebar_nav_height: 36.,
                sidebar_nav_gap: 2.,
                sidebar_divider_my: 12.,
                sidebar_recent_height: 34.,
                sidebar_recent_gap: 1.,
                sidebar_footer_top: 10.,
                sidebar_footer_gap: 8.,
                sidebar_footer_bottom: 12.,
                settings_row_py: 10.,
                settings_row_min_h: Some(44.),
                settings_row_gap: 2.,
                card_gap: 10.,
                settings_card_gap: 10.,
            }
        } else {
            Spacing {
                header_height: 52.,
                header_hairline: 1.,
                header_pr: 18.,
                thread_top: 20.,
                stamp_py: 12.,
                thread_side: 32.,
                thread_bottom: 20.,
                row_gap: 12.,
                turn_gap: 22.,
                routine_above_gap: 22.,
                routine_to_run_gap: 12.,
                meta_gap: 8.,
                bubble_px: 18.,
                bubble_py: 12.,
                bubble_max_w_ratio: 0.76,
                bubble_max_w_px: Some(520.),
                tool_row_height: 32.,
                tool_row_gap: 4.,
                tool_block_inset: 4.,
                md_paragraph_gap: 14.,
                md_list_gap: 6.,
                body_line_height: 22.,
                composer_outer: Insets3 {
                    sides: 24.,
                    top: 6.,
                    bottom: 16.,
                },
                composer_card: Insets3 {
                    sides: 16.,
                    top: 14.,
                    bottom: 14.,
                },
                composer_text_to_buttons: 10.,
                sidebar_nav_height: 40.,
                sidebar_nav_gap: 4.,
                sidebar_divider_my: 18.,
                sidebar_recent_height: 38.,
                sidebar_recent_gap: 3.,
                sidebar_footer_top: 14.,
                sidebar_footer_gap: 10.,
                sidebar_footer_bottom: 16.,
                settings_row_py: 16.,
                settings_row_min_h: None,
                settings_row_gap: 4.,
                card_gap: 20.,
                settings_card_gap: 20.,
            }
        }
    }
}

/// The layout constants for this window (plan 0.7.P1): Windows keeps 0.7.0's values byte-identical; a Mac takes its
/// Comfortable/Compact profile. `Chrome` is a Global a test can set to either value on any OS.
pub fn spacing(cx: &App) -> Spacing {
    let compact = appearance(cx).compact();
    match Chrome::of(cx) {
        Chrome::Windows => Spacing::windows(compact),
        Chrome::Mac => Spacing::mac(compact),
    }
}

/// The type scale for this window (plan 0.7.P1, 0.7.P2): on Windows, `type.desktop` as loaded; on a Mac, `type.mac`
/// with the body and body_strong line heights replaced by `spacing(cx).body_line_height` (22 Comfortable / 20 Compact).
/// `show_type_scale` puts this scale into the shown theme's `typography.desktop` so every view reading it gets the
/// active chrome's scale, and `type_scale(cx)` returns the exact same values.
pub fn type_scale(cx: &App) -> TypeScale {
    shown_type_scale(loaded_base(cx), cx)
}

fn loaded_base(cx: &App) -> &Theme {
    if shown_skin(appearance(cx).skin) == ThemeSkin::Kiln
        && let Some(kiln) = cx.try_global::<Kiln>()
    {
        return &kiln.0;
    }
    cx.try_global::<Aegis>()
        .map_or_else(|| theme(cx), |aegis| &aegis.0)
}

fn shown_type_scale(base: &Theme, cx: &App) -> TypeScale {
    match Chrome::of(cx) {
        Chrome::Windows => base.typography.desktop.clone(),
        Chrome::Mac => {
            let mut mac = base.typography.mac.clone();
            let line_height = spacing(cx).body_line_height;
            mac.body.line_height = line_height;
            mac.body_strong.line_height = line_height;
            mac
        }
    }
}

/// Puts this window's type scale into the shown theme's `typography.desktop`, from the loaded theme so re-showing
/// never compounds (plan 0.7.P2): `type.mac` with Comfortable (22) or Compact (20) body line height on a Mac, and the
/// loaded `type.desktop` byte-for-byte on Windows.
pub fn show_type_scale(cx: &mut App) {
    if !cx.has_global::<Aegis>() {
        cx.set_global(Aegis(theme(cx).clone()));
    }
    let scale = shown_type_scale(loaded_base(cx), cx);
    cx.global_mut::<Theme>().typography.desktop = scale;
}

/// The gap between cards in a grid (plan 0.7.P1): Windows keeps 0.7.0's 16 px / compact 8 px (r(theme.space.s16) is
/// r(16.)); a Mac takes its spacing profile. `[data-slot="bot-list"]` in `globals.css`.
pub fn card_gap(cx: &App) -> Rems {
    r(spacing(cx).card_gap)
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

/// `base` as shown: its colours as `shown_palette` makes them and, in dark mode, its dark shadows and Liquid recipes, all
/// where the light ones were (every view reads those).
pub fn shown(base: &Theme, dark: bool, solid: bool) -> Theme {
    let mut shown = base.clone();
    shown.color.light = shown_palette(base, dark, solid);
    if dark {
        shown.shadow.light = shown.shadow.dark.clone();
        shown.liquid.light = shown.liquid.dark.clone();
    }
    shown
}

/// Kiln's Liquid Glass controls (plan 0.7.LG0; design/macos/liquid/index.html): the recipes this window draws its
/// controls with, in the mode shown. `None` unless the window has a Mac's chrome and Kiln is the theme shown, so Aegis
/// (on a Mac too) and every Windows build draw the controls they always did. There is no setting: Kiln is the frosted
/// window with Liquid controls, always. With less transparency the recipes stay and sit on Kiln's solid fills.
pub fn liquid(cx: &App) -> Option<&LiquidSet> {
    (kiln_on_a_mac(cx) && !native_glass(cx)).then(|| &theme(cx).liquid.light)
}

/// Whether the window has a Mac's chrome and Kiln is the theme shown.
fn kiln_on_a_mac(cx: &App) -> bool {
    Chrome::of(cx) == Chrome::Mac
        && shown_skin(appearance(cx).skin) == ThemeSkin::Kiln
        && cx.has_global::<Kiln>()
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

/// Whether the app shows dark now.
pub fn dark_now(cx: &App) -> bool {
    is_dark(appearance(cx).mode, cx)
}

/// SPIKE (`mac/glass-spike`): the main window has an AppKit view on a macOS with Apple's glass (26 and later), so Kiln
/// is drawn with AppKit's own materials (`ui::glass`). Never set on Windows or in a test window.
pub struct NativeGlass;

impl Global for NativeGlass {}

/// SPIKE: how opaque the content pane is over the frosted window, in percent, for this run of a test build; `None` is
/// the theme's own (80 % light, 74 % dark). Settings, Appearance sets it; it isn't saved.
#[derive(Clone, Copy, Default)]
pub struct PaneOpacity(pub Option<u8>);

impl Global for PaneOpacity {}

/// SPIKE: whether this window is Kiln drawn with AppKit's materials: the frosted window under GPUI's view and Apple's
/// glass capsules over it. Then `liquid` is `None`: none of 0.7.2's drawn glass is used.
pub fn native_glass(cx: &App) -> bool {
    cx.has_global::<NativeGlass>() && kiln_on_a_mac(cx) && !less_transparency(cx)
}

/// SPIKE: `colors` without Kiln's warm wash, for the native glass: every surface, line, wash and edge becomes the grey
/// of its own lightness, at its own alpha, so the system material's tint is the only one. Text, icons, the accent, the
/// agents' colours and the red stay. `pane` is the content pane's opacity in percent, if one is chosen.
pub fn neutral(mut colors: Palette, pane: Option<u8>) -> Palette {
    for color in [
        &mut colors.surface.background,
        &mut colors.surface.paper,
        &mut colors.surface.card,
        &mut colors.surface.raised_clear,
        &mut colors.surface.frame,
        &mut colors.surface.panel,
        &mut colors.surface.raised,
        &mut colors.surface.sunk,
        &mut colors.line.base,
        &mut colors.line.soft,
        &mut colors.line.field,
        &mut colors.state.hover,
        &mut colors.state.sunk_hover,
        &mut colors.state.panel_hover,
        &mut colors.state.pressed,
        &mut colors.overlay.highlight,
        &mut colors.glass.frame_need,
        &mut colors.glass.frame_inactive,
        &mut colors.glass.selection,
        &mut colors.glass.edge,
    ] {
        let grey = 0.2126 * color.r + 0.7152 * color.g + 0.0722 * color.b;
        (color.r, color.g, color.b) = (grey, grey, grey);
    }
    if let Some(percent) = pane {
        colors.surface.panel.a = f32::from(percent) / 100.;
    }
    colors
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
    let dark = is_dark(chosen.mode, cx);
    let mut shown = shown(&base, dark, less_transparency(cx));
    // SPIKE (`mac/glass-spike`): under AppKit's materials Kiln's colours lose their warm wash.
    let kiln = shown_skin(chosen.skin) == ThemeSkin::Kiln && cx.has_global::<Kiln>();
    if kiln && cx.has_global::<NativeGlass>() && !less_transparency(cx) {
        let pane = cx.try_global::<PaneOpacity>().and_then(|pane| pane.0);
        shown.color.light = neutral(shown.color.light, pane);
    }
    let before = appearance(cx).text_scale();
    cx.set_global(shown);
    cx.set_global(chosen);
    show_type_scale(cx);
    show_field_text(dark, cx);
    let kit = gpui_kit::component::Theme::global_mut(cx);
    kit.font_size *= chosen.text_scale() / before;
    cx.refresh_windows();
    give_windows_the_backdrop(cx);
}

/// The colours gpui-kit's own text fields take from the kit's theme (the placeholder, the caret, the selection), as
/// the kit starts with them. What is typed is not among them: a field draws it in the colour of the element it sits
/// in, which every field of the app sets to the theme's primary text.
#[derive(Clone, Copy)]
struct KitFieldText {
    muted_foreground: Hsla,
    caret: Hsla,
    selection: Hsla,
}

impl Global for KitFieldText {}

/// Gives the kit's text fields the theme's colours where the kit's own can't be read. The kit keeps its light theme
/// whatever the app shows, so its caret is near-black and its placeholder one fixed grey.
/// - In dark mode, in every theme and on Windows too, the caret is the theme's primary text and the placeholder its
///   tertiary: the kit's are 1.3:1 and 3.2:1 on a dark field.
/// - While Kiln's Liquid controls show (plan 0.7.LG1), in light and dark, those two and the composer's selection:
///   the search capsule is glass, where the kit's fixed grey doesn't clear AA.
///
/// Light Aegis keeps the kit's colours exactly as before, and the kit's own are put back when the mode or Kiln goes.
fn show_field_text(dark: bool, cx: &mut App) {
    let kit = gpui_kit::component::Theme::global(cx);
    let own = match cx.try_global::<KitFieldText>() {
        Some(own) => *own,
        None => {
            let own = KitFieldText {
                muted_foreground: kit.muted_foreground,
                caret: kit.caret,
                selection: kit.selection,
            };
            cx.set_global(own);
            own
        }
    };
    let colors = palette(cx);
    let text = if liquid(cx).is_some() {
        KitFieldText {
            muted_foreground: hsla(colors.text.tertiary),
            caret: hsla(colors.text.primary),
            selection: hsla(colors.state.pressed),
        }
    } else if dark {
        KitFieldText {
            muted_foreground: hsla(colors.text.tertiary),
            caret: hsla(colors.text.primary),
            ..own
        }
    } else {
        own
    };
    let kit = gpui_kit::component::Theme::global_mut(cx);
    kit.muted_foreground = text.muted_foreground;
    kit.caret = text.caret;
    kit.selection = text.selection;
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

/// Gives `window` the backdrop the theme shown needs (TK.2): the main window as the services start, the Logins window as
/// it opens, every window when the theme or the transparency changes. Windows' windows keep theirs (no Kiln there).
pub fn give_backdrop(window: &mut Window, cx: &mut App) {
    if !cfg!(target_os = "macos") {
        return;
    }
    let backdrop = window_background(cx);
    window.set_background_appearance(backdrop);
    cx.set_global(GivenBackdrop(backdrop));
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
    use desktop_host::device_settings::{Density, TextSize, Theme as Mode, ThemeSkin};
    use gpui::{TestAppContext, WindowBackgroundAppearance};

    use super::{
        Appearance, GivenBackdrop, Insets3, LessTransparency, NativeGlass, Spacing, backdrop_for,
        card_gap, liquid, native_glass, neutral, palette, r, set_less_transparency,
        show_appearance, show_type_scale, shown, shown_skin, spacing, theme, type_scale,
        window_background,
    };
    use crate::theme::Theme;
    use crate::ui::shell::Chrome;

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

    /// SPIKE (`mac/glass-spike`): under AppKit's materials Kiln's surfaces, lines and washes are greys at their own
    /// alpha, the content pane takes the opacity chosen, and text, icons and the accent stay Kiln's.
    #[test]
    fn the_neutral_palette_keeps_alpha_and_text_and_drops_the_warm_wash() {
        let kiln = Theme::kiln().unwrap();
        for warm in [&kiln.color.light, &kiln.color.dark] {
            let grey = neutral(warm.clone(), None);
            for (was, now) in [
                (warm.surface.frame, grey.surface.frame),
                (warm.surface.panel, grey.surface.panel),
                (warm.surface.sunk, grey.surface.sunk),
                (warm.line.base, grey.line.base),
                (warm.state.hover, grey.state.hover),
                (warm.glass.selection, grey.glass.selection),
                (warm.glass.frame_need, grey.glass.frame_need),
            ] {
                assert_eq!((now.r, now.g), (now.g, now.b));
                assert_eq!(now.a, was.a);
            }
            assert_eq!(grey.text, warm.text);
            assert_eq!(grey.icon, warm.icon);
            assert_eq!(grey.accent, warm.accent);
            assert_eq!(grey.state.focus, warm.state.focus);
            let chosen = neutral(warm.clone(), Some(60));
            assert_eq!(chosen.surface.panel.a, 0.6);
            assert_eq!(chosen.surface.frame, grey.surface.frame);
        }
    }

    /// SPIKE: the native glass shows only for Kiln on a Mac with transparency. There the drawn Liquid recipes are off
    /// and the colours are neutral; Aegis, less transparency and every Windows build show exactly what they did.
    #[gpui::test]
    fn only_kiln_on_a_mac_with_transparency_is_drawn_with_native_glass(cx: &mut TestAppContext) {
        start(false, cx);
        let (kiln, aegis) = (Theme::kiln().unwrap(), Theme::aegis().unwrap());
        let show = |skin, cx: &mut TestAppContext| {
            cx.update(|cx| {
                let chosen = Appearance {
                    mode: Mode::Light,
                    skin,
                    ..Appearance::default()
                };
                show_appearance(chosen, cx);
                (native_glass(cx), palette(cx).clone())
            })
        };
        // Nothing native was found (a test window, an older macOS): Kiln is the theme's own.
        let (native, shown) = show(ThemeSkin::Kiln, cx);
        assert!(!native);
        if cfg!(target_os = "macos") {
            assert_eq!(shown, kiln.color.light);
        } else {
            assert_eq!(shown, aegis.color.light);
        }
        cx.update(|cx| cx.set_global(NativeGlass));
        let (native, shown) = show(ThemeSkin::Aegis, cx);
        assert!(!native);
        assert_eq!(shown, aegis.color.light);
        let (native, shown) = show(ThemeSkin::Kiln, cx);
        let mac = cfg!(target_os = "macos") && cx.update(|cx| Chrome::of(cx) == Chrome::Mac);
        assert_eq!(native, mac);
        if mac {
            assert_eq!(shown, neutral(kiln.color.light.clone(), None));
            assert!(cx.update(|cx| liquid(cx).is_none()));
        } else if !cfg!(target_os = "macos") {
            assert_eq!(shown, aegis.color.light);
        }
        cx.update(|cx| set_less_transparency(true, cx));
        assert!(!cx.update(|cx| native_glass(cx)));
        if cfg!(target_os = "macos") {
            let solid = kiln
                .color
                .light
                .clone()
                .solid(&kiln.reduce_transparency.light);
            assert_eq!(cx.update(|cx| palette(cx).clone()), solid);
        }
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

    /// Shows `skin` in `mode` under `chrome`, as the app does at start and when Appearance changes.
    fn show(cx: &mut TestAppContext, chrome: Chrome, skin: ThemeSkin, mode: Mode) {
        cx.update(|cx| {
            cx.set_global(chrome);
            show_appearance(
                Appearance {
                    mode,
                    skin,
                    ..Appearance::default()
                },
                cx,
            );
        });
    }

    /// Plan 0.7.LG0: only Kiln on a Mac draws Liquid controls. Aegis on a Mac has none, and a window with Windows'
    /// chrome has none whatever is chosen, so both draw the controls 0.7.1 drew. (Off macOS a Kiln choice shows Aegis,
    /// so there are none there either.)
    #[gpui::test]
    fn only_kiln_on_a_mac_has_liquid_controls(cx: &mut TestAppContext) {
        start(false, cx);
        for mode in [Mode::Light, Mode::Dark] {
            show(cx, Chrome::Mac, ThemeSkin::Aegis, mode);
            cx.update(|cx| assert!(liquid(cx).is_none(), "Aegis on a Mac, {mode:?}"));
            for skin in [ThemeSkin::Aegis, ThemeSkin::Kiln] {
                show(cx, Chrome::Windows, skin, mode);
                cx.update(|cx| assert!(liquid(cx).is_none(), "Windows chrome, {skin:?} {mode:?}"));
            }
            show(cx, Chrome::Mac, ThemeSkin::Kiln, mode);
            cx.update(|cx| {
                assert_eq!(
                    liquid(cx).is_some(),
                    cfg!(target_os = "macos"),
                    "Kiln on a Mac, {mode:?}"
                );
            });
        }
    }

    /// The recipes shown are the mode's: Kiln's light ones in light and its dark ones in dark, and with less
    /// transparency too (the controls keep their recipes on Kiln's solid fills).
    #[cfg(target_os = "macos")]
    #[gpui::test]
    fn kilns_liquid_recipes_follow_the_mode_and_stay_with_less_transparency(
        cx: &mut TestAppContext,
    ) {
        let kiln = Theme::kiln().unwrap();
        for less in [false, true] {
            start(less, cx);
            show(cx, Chrome::Mac, ThemeSkin::Kiln, Mode::Light);
            cx.update(|cx| assert_eq!(liquid(cx), Some(&kiln.liquid.light), "light, less {less}"));
            show(cx, Chrome::Mac, ThemeSkin::Kiln, Mode::Dark);
            cx.update(|cx| assert_eq!(liquid(cx), Some(&kiln.liquid.dark), "dark, less {less}"));
            show(cx, Chrome::Mac, ThemeSkin::Kiln, Mode::Light);
            cx.update(|cx| assert_eq!(liquid(cx), Some(&kiln.liquid.light), "light again"));
        }
    }

    /// A Kiln choice whose theme never loaded shows Aegis, so it has no Liquid controls: the gate follows the theme
    /// shown, not the choice alone.
    #[gpui::test]
    fn a_kiln_choice_that_shows_aegis_has_no_liquid_controls(cx: &mut TestAppContext) {
        start(false, cx);
        cx.update(|cx| {
            cx.set_global(Chrome::Mac);
            // The choice alone, as a test or a failed load leaves it: Aegis's colours are the ones shown.
            cx.set_global(Appearance {
                skin: ThemeSkin::Kiln,
                ..Appearance::default()
            });
            assert!(liquid(cx).is_none());
        });
    }

    /// The colours the kit's theme holds for its text fields: the kit's own text colour (which the app's fields
    /// never draw with), the placeholder, the caret and the selection.
    fn kit_field_text(cx: &mut TestAppContext) -> [gpui::Hsla; 4] {
        cx.update(|cx| {
            let kit = gpui_kit::component::Theme::global(cx);
            [
                kit.foreground,
                kit.muted_foreground,
                kit.caret,
                kit.selection,
            ]
        })
    }

    /// "Aegis and Windows unchanged" in light mode: the app never set the colours of the kit's text fields
    /// (origin/main's `show_appearance` touches the kit's font size only), so in light mode outside Kiln on a Mac
    /// they are the kit's own. In dark mode the kit's caret and placeholder can't be read on a field, so those two
    /// are the dark theme's primary and tertiary text, on Windows too; the selection and the kit's own text colour
    /// stay. Back in light, the kit's own are back.
    #[gpui::test]
    fn outside_kiln_on_a_mac_text_fields_keep_the_kits_colours_in_light_and_can_be_read_in_dark(
        cx: &mut TestAppContext,
    ) {
        use super::hsla;
        start(false, cx);
        let own = kit_field_text(cx);
        let [text, _, _, selection] = own;
        let aegis = Theme::aegis().unwrap().color.dark;
        for _ in 0..2 {
            for (chrome, skin) in [
                (Chrome::Windows, ThemeSkin::Aegis),
                (Chrome::Windows, ThemeSkin::Kiln),
                (Chrome::Mac, ThemeSkin::Aegis),
            ] {
                show(cx, chrome, skin, Mode::Light);
                assert_eq!(kit_field_text(cx), own, "{chrome:?} {skin:?} light");
                show(cx, chrome, skin, Mode::Dark);
                // The dark colours shown: Aegis's, or Kiln's where a Kiln choice shows Kiln (a Mac).
                let dark = cx.update(|cx| palette(cx).clone());
                if skin == ThemeSkin::Aegis {
                    assert_eq!(dark, aegis, "{chrome:?}: Aegis shows its dark colours");
                }
                assert_eq!(
                    kit_field_text(cx),
                    [
                        text,
                        hsla(dark.text.tertiary),
                        hsla(dark.text.primary),
                        selection
                    ],
                    "{chrome:?} {skin:?} dark"
                );
                assert_ne!(kit_field_text(cx), own, "{chrome:?} {skin:?} dark");
            }
        }
        show(cx, Chrome::Windows, ThemeSkin::Aegis, Mode::Light);
        assert_eq!(kit_field_text(cx), own, "light after dark");
    }

    /// Plan 0.7.LG1: while Kiln's Liquid controls show, the kit's text fields (the search capsule, and every field on
    /// a card) take Kiln's colours, light and dark: the tertiary placeholder, the primary caret and the composer's
    /// selection. The kit's own text colour is left alone: no field draws with it. They go back to the kit's own the
    /// moment Kiln doesn't show (in light; in dark, to the dark theme's placeholder and caret).
    #[cfg(target_os = "macos")]
    #[gpui::test]
    fn kilns_text_fields_take_kilns_colours_and_give_the_kits_back(cx: &mut TestAppContext) {
        use super::hsla;
        let kiln = Theme::kiln().unwrap();
        let aegis = Theme::aegis().unwrap();
        for less in [false, true] {
            start(less, cx);
            let own = kit_field_text(cx);
            let [text, _, _, selection] = own;
            let aegis_dark = [
                text,
                hsla(aegis.color.dark.text.tertiary),
                hsla(aegis.color.dark.text.primary),
                selection,
            ];
            for (mode, colors) in [
                (Mode::Light, &kiln.color.light),
                (Mode::Dark, &kiln.color.dark),
            ] {
                // Without Kiln's controls: the kit's own in light, the dark theme's placeholder and caret in dark.
                let outside = if mode == Mode::Dark { aegis_dark } else { own };
                // Kiln's colours under Windows chrome (a test's combination: no Windows build shows Kiln).
                let unglazed = if mode == Mode::Dark {
                    [
                        text,
                        hsla(colors.text.tertiary),
                        hsla(colors.text.primary),
                        selection,
                    ]
                } else {
                    own
                };
                show(cx, Chrome::Mac, ThemeSkin::Kiln, mode);
                assert_eq!(
                    kit_field_text(cx),
                    [
                        text,
                        hsla(colors.text.tertiary),
                        hsla(colors.text.primary),
                        hsla(colors.state.pressed),
                    ],
                    "{mode:?}, less {less}"
                );
                assert_ne!(kit_field_text(cx), outside);
                show(cx, Chrome::Mac, ThemeSkin::Aegis, mode);
                assert_eq!(kit_field_text(cx), outside, "Aegis after Kiln, {mode:?}");
                show(cx, Chrome::Mac, ThemeSkin::Kiln, mode);
                show(cx, Chrome::Windows, ThemeSkin::Kiln, mode);
                assert_eq!(kit_field_text(cx), unglazed, "Windows chrome after Kiln");
            }
        }
    }

    /// Sets the globals `spacing`, `type_scale` and `card_gap` read: the theme, the window chrome and the density.
    fn set_up(cx: &mut TestAppContext, chrome: Chrome, density: Density) {
        cx.update(|cx| {
            cx.set_global(Theme::aegis().unwrap());
            cx.set_global(chrome);
            cx.set_global(Appearance {
                density,
                ..Appearance::default()
            });
        });
    }

    /// Plan 0.7.P1: every field of the four Spacing profiles, pinned to the §5 values (Windows = 0.7.0 today).
    #[test]
    fn spacing_windows_comfortable_pins_every_field() {
        assert_eq!(
            Spacing::windows(false),
            Spacing {
                header_height: 52.,
                header_hairline: 0.,
                header_pr: 16.,
                thread_top: 10.,
                stamp_py: 8.,
                thread_side: 28.,
                thread_bottom: 12.,
                row_gap: 10.,
                turn_gap: 10.,
                routine_above_gap: 10.,
                routine_to_run_gap: 10.,
                meta_gap: 6.,
                bubble_px: 16.,
                bubble_py: 8.,
                bubble_max_w_ratio: 0.9,
                bubble_max_w_px: None,
                tool_row_height: 28.,
                tool_row_gap: 0.,
                tool_block_inset: 0.,
                md_paragraph_gap: 12.,
                md_list_gap: 3.625,
                body_line_height: 22.,
                composer_outer: Insets3 {
                    sides: 16.,
                    top: 0.,
                    bottom: 16.
                },
                composer_card: Insets3 {
                    sides: 12.,
                    top: 12.,
                    bottom: 10.
                },
                composer_text_to_buttons: 10.,
                sidebar_nav_height: 40.,
                sidebar_nav_gap: 2.,
                sidebar_divider_my: 16.,
                sidebar_recent_height: 36.,
                sidebar_recent_gap: 1.,
                sidebar_footer_top: 8.,
                sidebar_footer_gap: 8.,
                sidebar_footer_bottom: 16.,
                settings_row_py: 14.,
                settings_row_min_h: None,
                settings_row_gap: 2.,
                card_gap: 16.,
                settings_card_gap: 16.,
            }
        );
    }

    #[test]
    fn spacing_windows_compact_pins_every_field() {
        assert_eq!(
            Spacing::windows(true),
            Spacing {
                header_height: 52.,
                header_hairline: 0.,
                header_pr: 16.,
                thread_top: 10.,
                stamp_py: 8.,
                thread_side: 28.,
                thread_bottom: 12.,
                row_gap: 10.,
                turn_gap: 10.,
                routine_above_gap: 10.,
                routine_to_run_gap: 10.,
                meta_gap: 6.,
                bubble_px: 16.,
                bubble_py: 8.,
                bubble_max_w_ratio: 0.9,
                bubble_max_w_px: None,
                tool_row_height: 28.,
                tool_row_gap: 0.,
                tool_block_inset: 0.,
                md_paragraph_gap: 12.,
                md_list_gap: 3.625,
                body_line_height: 22.,
                composer_outer: Insets3 {
                    sides: 16.,
                    top: 0.,
                    bottom: 16.,
                },
                composer_card: Insets3 {
                    sides: 12.,
                    top: 12.,
                    bottom: 10.,
                },
                composer_text_to_buttons: 10.,
                sidebar_nav_height: 40.,
                sidebar_nav_gap: 2.,
                sidebar_divider_my: 16.,
                sidebar_recent_height: 36.,
                sidebar_recent_gap: 1.,
                sidebar_footer_top: 8.,
                sidebar_footer_gap: 8.,
                sidebar_footer_bottom: 16.,
                settings_row_py: 8.,
                settings_row_min_h: Some(44.),
                settings_row_gap: 2.,
                card_gap: 8.,
                settings_card_gap: 16.,
            },
            "compact changes only the settings row and the card gap"
        );
    }

    #[test]
    fn spacing_mac_comfortable_pins_every_field() {
        assert_eq!(
            Spacing::mac(false),
            Spacing {
                header_height: 52.,
                header_hairline: 1.,
                header_pr: 18.,
                thread_top: 20.,
                stamp_py: 12.,
                thread_side: 32.,
                thread_bottom: 20.,
                row_gap: 12.,
                turn_gap: 22.,
                routine_above_gap: 22.,
                routine_to_run_gap: 12.,
                meta_gap: 8.,
                bubble_px: 18.,
                bubble_py: 12.,
                bubble_max_w_ratio: 0.76,
                bubble_max_w_px: Some(520.),
                tool_row_height: 32.,
                tool_row_gap: 4.,
                tool_block_inset: 4.,
                md_paragraph_gap: 14.,
                md_list_gap: 6.,
                body_line_height: 22.,
                composer_outer: Insets3 {
                    sides: 24.,
                    top: 6.,
                    bottom: 16.
                },
                composer_card: Insets3 {
                    sides: 16.,
                    top: 14.,
                    bottom: 14.
                },
                composer_text_to_buttons: 10.,
                sidebar_nav_height: 40.,
                sidebar_nav_gap: 4.,
                sidebar_divider_my: 18.,
                sidebar_recent_height: 38.,
                sidebar_recent_gap: 3.,
                sidebar_footer_top: 14.,
                sidebar_footer_gap: 10.,
                sidebar_footer_bottom: 16.,
                settings_row_py: 16.,
                settings_row_min_h: None,
                settings_row_gap: 4.,
                card_gap: 20.,
                settings_card_gap: 20.,
            }
        );
    }

    #[test]
    fn spacing_mac_compact_pins_every_field() {
        assert_eq!(
            Spacing::mac(true),
            Spacing {
                header_height: 52.,
                header_hairline: 1.,
                header_pr: 16.,
                thread_top: 12.,
                stamp_py: 8.,
                thread_side: 24.,
                thread_bottom: 12.,
                row_gap: 8.,
                turn_gap: 14.,
                routine_above_gap: 14.,
                routine_to_run_gap: 8.,
                meta_gap: 6.,
                bubble_px: 16.,
                bubble_py: 9.,
                bubble_max_w_ratio: 0.82,
                bubble_max_w_px: Some(520.),
                tool_row_height: 28.,
                tool_row_gap: 2.,
                tool_block_inset: 2.,
                md_paragraph_gap: 8.,
                md_list_gap: 4.,
                body_line_height: 20.,
                composer_outer: Insets3 {
                    sides: 20.,
                    top: 4.,
                    bottom: 12.
                },
                composer_card: Insets3 {
                    sides: 14.,
                    top: 10.,
                    bottom: 10.
                },
                composer_text_to_buttons: 8.,
                sidebar_nav_height: 36.,
                sidebar_nav_gap: 2.,
                sidebar_divider_my: 12.,
                sidebar_recent_height: 34.,
                sidebar_recent_gap: 1.,
                sidebar_footer_top: 10.,
                sidebar_footer_gap: 8.,
                sidebar_footer_bottom: 12.,
                settings_row_py: 10.,
                settings_row_min_h: Some(44.),
                settings_row_gap: 2.,
                card_gap: 10.,
                settings_card_gap: 10.,
            }
        );
    }

    /// Plan 0.7.P1: Windows resolves type.desktop and the Windows spacing exactly; Mac resolves type.mac with the
    /// body line height from spacing (22 Comfortable / 20 Compact).
    #[gpui::test]
    fn spacing_and_type_scale_follow_the_chrome_and_density(cx: &mut TestAppContext) {
        for (chrome, density, compact) in [
            (Chrome::Windows, Density::Comfortable, false),
            (Chrome::Windows, Density::Compact, true),
            (Chrome::Mac, Density::Comfortable, false),
            (Chrome::Mac, Density::Compact, true),
        ] {
            set_up(cx, chrome, density);
            cx.update(|cx| {
                let expected = if chrome == Chrome::Mac {
                    Spacing::mac(compact)
                } else {
                    Spacing::windows(compact)
                };
                assert_eq!(spacing(cx), expected, "{chrome:?} {density:?} spacing");
                let typography = &theme(cx).typography;
                let mut want = if chrome == Chrome::Mac {
                    typography.mac.clone()
                } else {
                    typography.desktop.clone()
                };
                if chrome == Chrome::Mac {
                    want.body.line_height = expected.body_line_height;
                    want.body_strong.line_height = expected.body_line_height;
                    assert_eq!(want.body.line_height, if compact { 20. } else { 22. });
                }
                assert_eq!(type_scale(cx), want, "{chrome:?} {density:?} type_scale");
                if chrome == Chrome::Windows {
                    assert_eq!(
                        type_scale(cx),
                        typography.desktop,
                        "Windows is exactly type.desktop"
                    );
                }
            });
        }
    }

    /// Plan 0.7.P1: card_gap reads spacing(cx) and keeps Windows byte-identical to 0.7.0's r(s16) / r(8.).
    #[gpui::test]
    fn card_gap_uses_spacing_and_keeps_windows_identical(cx: &mut TestAppContext) {
        for (chrome, density, compact) in [
            (Chrome::Windows, Density::Comfortable, false),
            (Chrome::Windows, Density::Compact, true),
            (Chrome::Mac, Density::Comfortable, false),
            (Chrome::Mac, Density::Compact, true),
        ] {
            set_up(cx, chrome, density);
            cx.update(|cx| {
                let s16 = theme(cx).space.s16;
                assert_eq!(card_gap(cx), r(spacing(cx).card_gap));
                if chrome == Chrome::Windows {
                    assert_eq!(
                        card_gap(cx),
                        if compact { r(8.) } else { r(s16) },
                        "Windows unchanged"
                    );
                } else {
                    assert_eq!(
                        card_gap(cx),
                        if compact { r(10.) } else { r(20.) },
                        "Mac card_gap"
                    );
                }
                // r(theme.space.s16) is exactly r(16.) today (plan 0.7.P1).
                assert_eq!(r(s16), r(16.));
            });
        }
    }

    /// Plan 0.7.P2: `show_type_scale` puts the active chrome's type scale into the shown `theme(cx).typography.desktop`
    /// so every view reading `typography.desktop` gets `type.desktop` byte-for-byte on Windows and `type.mac` with body
    /// 14/22 (Comfortable) or 14/20 (Compact) on a Mac; `show_appearance` re-shows it when the density changes.
    #[gpui::test]
    fn shown_typography_desktop_holds_mac_scale_on_mac_and_desktop_on_windows(
        cx: &mut TestAppContext,
    ) {
        let loaded = Theme::aegis().unwrap();
        let mut mac_comfortable = loaded.typography.mac.clone();
        mac_comfortable.body.line_height = 22.;
        mac_comfortable.body_strong.line_height = 22.;
        let mut mac_compact = loaded.typography.mac.clone();
        mac_compact.body.line_height = 20.;
        mac_compact.body_strong.line_height = 20.;
        assert_eq!(
            (mac_comfortable.body.size, mac_comfortable.body.line_height),
            (14., 22.)
        );
        assert_eq!(
            (mac_compact.body.size, mac_compact.body.line_height),
            (14., 20.)
        );

        start(false, cx);
        cx.update(|cx| {
            cx.set_global(Chrome::Windows);
            show_type_scale(cx);
            assert_eq!(theme(cx).typography.desktop, loaded.typography.desktop);
            assert_eq!(type_scale(cx), loaded.typography.desktop);

            cx.set_global(Chrome::Mac);
            show_type_scale(cx);
            assert_eq!(theme(cx).typography.desktop, mac_comfortable);
            assert_eq!(type_scale(cx), mac_comfortable);

            show_appearance(
                Appearance {
                    density: Density::Compact,
                    ..Appearance::default()
                },
                cx,
            );
            assert_eq!(theme(cx).typography.desktop, mac_compact);
            assert_eq!(type_scale(cx), mac_compact);

            show_appearance(
                Appearance {
                    density: Density::Comfortable,
                    ..Appearance::default()
                },
                cx,
            );
            assert_eq!(theme(cx).typography.desktop, mac_comfortable);
            assert_eq!(type_scale(cx), mac_comfortable);

            cx.set_global(Chrome::Windows);
            show_appearance(Appearance::default(), cx);
            assert_eq!(theme(cx).typography.desktop, loaded.typography.desktop);
            assert_eq!(type_scale(cx), loaded.typography.desktop);
        });
    }

    /// Every appearance a person can choose: both spacings, the three text sizes, both modes and both themes.
    fn every_appearance() -> Vec<Appearance> {
        let mut all = Vec::new();
        for density in [Density::Comfortable, Density::Compact] {
            for text in [TextSize::System, TextSize::Large, TextSize::Larger] {
                for mode in [Mode::Light, Mode::Dark] {
                    for skin in [ThemeSkin::Aegis, ThemeSkin::Kiln] {
                        all.push(Appearance {
                            mode,
                            skin,
                            text,
                            density,
                        });
                    }
                }
            }
        }
        all
    }

    /// The type scale's mechanism on Windows (0.7.P2 writes a Mac's scale over the shown theme's `typography.desktop`
    /// instead of changing every reader): whatever is chosen, one choice after another, all three scales stay exactly
    /// as the theme file holds them, so Windows draws 0.7.0's type.
    #[gpui::test]
    fn windows_typography_is_the_theme_files_in_every_appearance(cx: &mut TestAppContext) {
        let loaded = Theme::aegis().unwrap();
        assert_eq!(
            Theme::kiln().unwrap().typography,
            loaded.typography,
            "Kiln changes colours only"
        );
        start(false, cx);
        cx.update(|cx| {
            cx.set_global(Chrome::Windows);
            for chosen in every_appearance() {
                show_appearance(chosen, cx);
                assert_eq!(theme(cx).typography, loaded.typography, "{chosen:?}");
                assert_eq!(type_scale(cx), loaded.typography.desktop, "{chosen:?}");
            }
        });
    }

    /// The same on a Mac: `typography.desktop` is the Mac scale with the spacing's body line height (22 Comfortable,
    /// 20 Compact) after every choice, never a scale left from the choice before, and the phone's scale and the Mac's
    /// own stay as loaded (a second pass would otherwise compound).
    #[gpui::test]
    fn a_mac_shows_its_type_scale_in_every_appearance(cx: &mut TestAppContext) {
        let loaded = Theme::aegis().unwrap();
        start(false, cx);
        cx.update(|cx| {
            cx.set_global(Chrome::Mac);
            for chosen in every_appearance() {
                show_appearance(chosen, cx);
                let mut mac = loaded.typography.mac.clone();
                let line_height = if chosen.compact() { 20. } else { 22. };
                mac.body.line_height = line_height;
                mac.body_strong.line_height = line_height;
                let shown = &theme(cx).typography;
                assert_eq!(shown.desktop, mac, "{chosen:?}");
                assert_eq!(shown.mac, loaded.typography.mac, "{chosen:?}");
                assert_eq!(shown.phone, loaded.typography.phone, "{chosen:?}");
                assert_eq!(type_scale(cx), mac, "{chosen:?}");
            }
        });
    }

    /// The theme is one for the whole app, so a window opened after the appearance is shown (the main window at
    /// start, the Logins window later, any other) draws its first frame with the scale shown, and a window already
    /// open draws its next frame with a new choice.
    #[gpui::test]
    fn every_window_draws_with_the_type_scale_shown(cx: &mut TestAppContext) {
        use std::cell::RefCell;
        use std::rc::Rc;

        /// Notes the body type it drew with, as any view reads it.
        struct Reads(Rc<RefCell<Vec<(f32, f32)>>>);
        impl gpui::Render for Reads {
            fn render(
                &mut self,
                _window: &mut gpui::Window,
                cx: &mut gpui::Context<Self>,
            ) -> impl gpui::IntoElement {
                let body = &theme(cx).typography.desktop.body;
                self.0.borrow_mut().push((body.size, body.line_height));
                gpui::div()
            }
        }

        start(false, cx);
        let compact = Appearance {
            mode: Mode::Light,
            density: Density::Compact,
            ..Appearance::default()
        };
        cx.update(|cx| {
            cx.set_global(Chrome::Mac);
            show_appearance(compact, cx);
        });
        let (first, second) = (Rc::default(), Rc::default());
        let drawn = |cx: &mut TestAppContext, read: &Rc<RefCell<Vec<(f32, f32)>>>| {
            let read = Rc::clone(read);
            let (_, cx) = cx.add_window_view(move |_, _| Reads(read));
            cx.update(|window, cx| window.draw(cx).clear(cx));
        };
        drawn(cx, &first);
        drawn(cx, &second);
        assert_eq!(first.borrow().first(), Some(&(14., 20.)), "its first frame");
        assert_eq!(
            second.borrow().first(),
            Some(&(14., 20.)),
            "its first frame"
        );

        // A choice made while both are open reaches both on their next frame.
        cx.update(|cx| {
            show_appearance(
                Appearance {
                    density: Density::Comfortable,
                    ..compact
                },
                cx,
            )
        });
        cx.run_until_parked();
        for window in cx.windows() {
            window
                .update(cx, |_, window, cx| window.draw(cx).clear(cx))
                .unwrap();
        }
        assert_eq!(first.borrow().last(), Some(&(14., 22.)));
        assert_eq!(second.borrow().last(), Some(&(14., 22.)));
    }
}
