//! Appearance in Settings (Phase 3 plan T5.5; `settings/appearance-section.tsx`): the theme, the text size and the
//! spacing, shown at once and saved on this device (`desktop-ui.json`). The phone's style and Reduce effects are
//! Android's. A Mac also chooses between the Aegis and Kiln themes on two cards (plan Track K, TK.5); Windows keeps Aegis.

use std::sync::Arc;

use desktop_host::device_settings::{Density, KilnGlass, TextSize, Theme as Mode, ThemeSkin};
use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, App, AppContext as _, Div, Global, IntoElement, ParentElement as _, Role,
    StatefulInteractiveElement as _, Styled as _, Window, div, px, svg,
};

use crate::guard::guarded_async;
use crate::semantic::SemanticExt as _;
use crate::theme::Palette;
use crate::ui::fields::{Look, RadioGroup, problem};
use crate::ui::primitives::settings_row::SettingsRow;
use crate::ui::style::{
    Appearance, TypeExt as _, appearance, hsla, kiln_glass, less_transparency, liquid_glass,
    palette, preview, r, show_appearance, theme,
};

const MODES: [(Mode, &str, &str); 3] = [
    (Mode::Dark, "dark", "Dark"),
    (Mode::Light, "light", "Light"),
    (Mode::System, "system", "System"),
];
const TEXT: [(TextSize, &str, &str); 3] = [
    (TextSize::System, "system", "System"),
    (TextSize::Large, "large", "Large"),
    (TextSize::Larger, "larger", "Larger"),
];
const SPACING: [(Density, &str, &str); 2] = [
    (Density::Comfortable, "comfortable", "Comfortable"),
    (Density::Compact, "compact", "Compact"),
];
/// The themes a Mac shows: Aegis, the default, and Kiln's glass. The owner keeps every new theme to macOS.
const SKINS: [(ThemeSkin, &str, &str, &str); 2] = [
    (
        ThemeSkin::Aegis,
        "aegis",
        "Aegis",
        "Solid stone and paper. The default.",
    ),
    (
        ThemeSkin::Kiln,
        "kiln",
        "Kiln",
        "Glass: the desktop shows through the window.",
    ),
];

/// Kiln's glass (the Liquid Glass choice): the frosted blur, or Apple's Liquid Glass (macOS 26 and later).
const GLASS: [(KilnGlass, &str, &str); 2] = [
    (KilnGlass::Frosted, "frosted", "Frosted"),
    (KilnGlass::Liquid, "liquid", "Liquid glass"),
];

/// Why a Mac can't show Liquid glass.
pub(crate) const NEEDS_MACOS_26: &str = "Liquid glass needs macOS 26 or later.";

/// Whether the last choice couldn't be written to this device (M5 review Minor 19).
#[derive(Default)]
struct Unsaved(bool);

impl Global for Unsaved {}

/// Shows a choice at once and saves it on this device, off the UI thread. A write that fails keeps the choice for this
/// run and says so, as the TypeScript did.
fn choose(next: Appearance, cx: &mut App) {
    if let Some(file) = cx.try_global::<crate::live::DeviceFile>() {
        let file = Arc::clone(&file.0);
        let write = cx.background_spawn(async move {
            file.try_update(|stored| {
                stored.theme = next.mode;
                stored.theme_skin = next.skin;
                stored.kiln_glass = next.glass;
                stored.text_size = next.text;
                stored.density = next.density;
            })
        });
        cx.spawn(async move |cx| {
            guarded_async("say whether the appearance was saved", async move {
                let failed = write.await.is_err();
                cx.update(|cx| {
                    cx.set_global(Unsaved(failed));
                    cx.refresh_windows();
                });
            })
            .await;
        })
        .detach();
    }
    show_appearance(next, cx);
}

/// A segmented choice; `change` puts the chosen value into the appearance shown.
fn group<V: Copy + PartialEq + 'static>(
    id: &'static str,
    label: &'static str,
    value: V,
    choices: &[(V, &'static str, &'static str)],
    change: fn(Appearance, V) -> Appearance,
) -> AnyElement {
    choices
        .iter()
        .fold(
            RadioGroup::new(id, label, value).look(Look::Segmented),
            |group, (value, key, text)| group.choice(*value, *key, *text),
        )
        .on_choose(move |next, _, cx| choose(change(appearance(cx), next), cx))
        .into_any_element()
}

/// A small window in a theme's colours: its frame with the sidebar's rows, and a panel with a message box.
fn picture(colours: &Palette, cx: &App) -> Div {
    let radius = &theme(cx).radius;
    let line = |width| {
        div()
            .h(px(4.))
            .w(r(width))
            .rounded_full()
            .bg(hsla(colours.line.field))
    };
    div()
        .h(r(96.))
        .flex()
        .gap(r(6.))
        .p(r(6.))
        .rounded(r(radius.md))
        .bg(hsla(colours.surface.frame))
        .child(
            div()
                .w(r(56.))
                .pt(r(10.))
                .px(r(4.))
                .flex()
                .flex_col()
                .gap(r(6.))
                .children([line(44.), line(44.), line(30.)]),
        )
        .child(
            div()
                .flex_1()
                .flex()
                .flex_col()
                .justify_end()
                .p(r(6.))
                .rounded(r(radius.sm))
                .bg(hsla(colours.surface.panel))
                .child(
                    div()
                        .h(r(14.))
                        .rounded(r(radius.sm))
                        .bg(hsla(colours.surface.raised)),
                ),
        )
}

/// One theme's card: its picture, its name with a check while it is chosen, and what it is.
fn skin_card(
    on: bool,
    name: &'static str,
    about: &'static str,
    colours: &Palette,
    cx: &App,
) -> AnyElement {
    let theme = theme(cx);
    let colors = palette(cx);
    div()
        .w(r(224.))
        .flex()
        .flex_col()
        .gap(r(theme.space.s8))
        .p(r(theme.space.s8))
        .rounded(r(theme.radius.card))
        .bg(hsla(colors.surface.raised))
        .border(px(if on { 2. } else { 1. }))
        .border_color(hsla(if on {
            colors.text.primary
        } else {
            colors.line.base
        }))
        .child(picture(colours, cx))
        .child(
            div()
                .px(r(theme.space.s4))
                .flex()
                .items_center()
                .justify_between()
                .type_style(&theme.typography.desktop.ui_strong)
                .text_color(hsla(colors.text.primary))
                .child(name)
                .when(on, |row| {
                    row.child(
                        svg()
                            .path("icons/i/220/check.svg")
                            .size(r(14.))
                            .flex_none()
                            .text_color(hsla(colors.text.primary)),
                    )
                }),
        )
        .child(
            div()
                .px(r(theme.space.s4))
                .pb(r(theme.space.s4))
                .type_style(&theme.typography.desktop.small)
                .text_color(hsla(colors.text.secondary))
                .child(about),
        )
        .into_any_element()
}

/// Kiln's Glass row (the Liquid Glass choice): Frosted or Liquid glass, Liquid the default where the Mac has it. A Mac
/// before macOS 26 shows Liquid glass unavailable, and says why.
fn glass_choice(cx: &mut App) -> AnyElement {
    let available = liquid_glass(cx);
    let group = GLASS
        .iter()
        .fold(
            RadioGroup::new("settings.appearance.glass", "Glass", kiln_glass(cx))
                .look(Look::Segmented),
            |group, (glass, key, text)| group.choice(*glass, *key, *text),
        )
        .on_choose(|glass, _, cx| {
            choose(
                Appearance {
                    glass: Some(glass),
                    ..appearance(cx)
                },
                cx,
            )
        });
    let group = if available {
        group
    } else {
        group.unavailable(KilnGlass::Liquid)
    };
    let row = SettingsRow::new("Glass").control(group);
    let theme = theme(cx);
    let colors = palette(cx);
    div()
        .flex()
        .flex_col()
        .child(row)
        .when(!available, |glass| {
            glass.child(
                div()
                    .semantic("settings.appearance.glass.note", Role::Label)
                    .aria_label(NEEDS_MACOS_26)
                    .type_style(&theme.typography.desktop.small)
                    .text_color(hsla(colors.text.secondary))
                    .child(NEEDS_MACOS_26),
            )
        })
        .into_any_element()
}

/// The theme cards (TK.5), with a note on what Kiln does, or why it shows solid colours now; with Kiln chosen, its Glass.
fn skins(now: Appearance, cx: &mut App) -> AnyElement {
    let glass = (now.skin == ThemeSkin::Kiln).then(|| glass_choice(cx));
    let pictures = SKINS.map(|(skin, ..)| preview(skin, cx));
    let note = if now.skin == ThemeSkin::Kiln && less_transparency(cx) {
        "Reduce transparency or Increase contrast is on in System Settings, so Kiln shows solid colours."
    } else {
        "Kiln blurs the desktop behind the window and warms it. Aegis stays solid."
    };
    let cards = SKINS
        .into_iter()
        .zip(pictures)
        .fold(
            RadioGroup::new("settings.appearance.skin", "Theme", now.skin).look(Look::Cards),
            |group, ((skin, key, name, about), colours)| {
                group.drawn(skin, key, name, move |on, cx| {
                    skin_card(on, name, about, &colours, cx)
                })
            },
        )
        .on_choose(|skin, _, cx| {
            choose(
                Appearance {
                    skin,
                    ..appearance(cx)
                },
                cx,
            )
        });
    let theme = theme(cx);
    let colors = palette(cx);
    div()
        .flex()
        .flex_col()
        .gap(r(theme.space.s10))
        .py(r(theme.space.s14))
        .child(
            div()
                .flex()
                .flex_col()
                .gap(r(theme.space.s2))
                .child(
                    div()
                        .type_style(&theme.typography.desktop.ui_strong)
                        .text_color(hsla(colors.text.primary))
                        .child("Theme"),
                )
                .child(
                    div()
                        .semantic("settings.appearance.skin.note", Role::Label)
                        .aria_label(note)
                        .type_style(&theme.typography.desktop.small)
                        .text_color(hsla(colors.text.secondary))
                        .child(note),
                ),
        )
        .child(cards)
        .children(glass)
        .into_any_element()
}

pub(super) fn section(window: &mut Window, cx: &mut App) -> AnyElement {
    let _ = window;
    let now = appearance(cx);
    let unsaved = cx
        .try_global::<Unsaved>()
        .is_some_and(|unsaved| unsaved.0)
        .then(|| {
            problem(
                "settings.appearance.problem",
                "This device could not save the appearance choice.",
                cx,
            )
        });
    // A Mac chooses its theme first; its light and dark then have a row of their own. Windows keeps its one Theme row.
    let mac = cfg!(target_os = "macos");
    let label = if mac { "Light and dark" } else { "Theme" };
    let mode = SettingsRow::new(label).control(group(
        "settings.appearance.theme",
        label,
        now.mode,
        &MODES,
        |shown, mode| Appearance { mode, ..shown },
    ));
    let mode = if mac { mode.ruled() } else { mode };
    let card = super::card(cx);
    let card = if mac {
        card.child(skins(now, cx))
    } else {
        card
    };
    super::frame(
        "appearance",
        "Appearance",
        "Saved on this device. Switching PCs keeps your appearance choices.",
        cx,
    )
    .child(
        card.child(mode)
            .child(
                SettingsRow::new("Text size")
                    .description(
                        "System follows your device's default text size. Larger choices also give controls more room.",
                    )
                    .control(group(
                        "settings.appearance.text",
                        "Text size",
                        now.text,
                        &TEXT,
                        |shown, text| Appearance { text, ..shown },
                    ))
                    .ruled(),
            )
            .child(
                SettingsRow::new("Spacing")
                    .description(
                        "Compact brings cards and settings rows closer together. Phone touch targets keep their size.",
                    )
                    .control(group(
                        "settings.appearance.spacing",
                        "Spacing",
                        now.density,
                        &SPACING,
                        |shown, density| Appearance { density, ..shown },
                    ))
                    .ruled(),
            ),
    )
    .children(unsaved)
    .into_any_element()
}

#[cfg(test)]
mod tests {
    use desktop_host::device_settings::{Density, KilnGlass, TextSize, Theme as Mode, ThemeSkin};
    use gpui::{TestAppContext, WindowBackgroundAppearance};

    use crate::theme::Theme;

    use crate::model::testing::FakeRpc;
    use crate::ui::shell::route::{Route, Section};
    use crate::ui::style::{appearance, palette};
    use crate::ui::testing::{app, click, node, state, text};

    /// M5 review Minor 19: a choice this device can't write is still shown, and the section says it wasn't saved.
    #[gpui::test]
    fn a_choice_that_cannot_be_saved_says_so(cx: &mut TestAppContext) {
        // The settings' folder is a file, so the write fails.
        let root = desktop_host::owner_safety::test_root().unwrap();
        let blocked = root.path().join("not-a-folder");
        std::fs::write(&blocked, b"").unwrap();
        let (cx, _) = app(
            cx,
            Route::Settings(Section::Appearance),
            state(vec![], vec![], vec![]),
            FakeRpc::new(),
        );
        cx.update(|_, cx| {
            cx.set_global(crate::live::DeviceFile(std::sync::Arc::new(
                crate::live::LocalSettings::load(&blocked),
            )))
        });
        assert!(node("settings.appearance.problem").is_none());
        click(cx, "settings.appearance.theme.light");
        crate::ui::testing::draw(cx);
        assert!(
            node("settings.appearance.theme.light").unwrap().toggled,
            "shown all the same"
        );
        assert_eq!(
            text("settings.appearance.problem"),
            "This device could not save the appearance choice."
        );
    }

    /// Plan Track K, TK.5: a Mac chooses its theme on two cards, Aegis until Kiln is chosen. Kiln shows at once and is
    /// saved, says when Reduce transparency keeps it solid, and Aegis comes back the same way. Windows shows no cards: the
    /// owner keeps Kiln to macOS.
    #[gpui::test]
    fn a_mac_chooses_between_aegis_and_kiln_and_the_choice_is_saved(cx: &mut TestAppContext) {
        let root = desktop_host::owner_safety::test_root().unwrap();
        let (cx, _) = app(
            cx,
            Route::Settings(Section::Appearance),
            state(vec![], vec![], vec![]),
            FakeRpc::new(),
        );
        cx.update(|_, cx| {
            cx.set_global(crate::ui::style::LessTransparency(false));
            cx.set_global(crate::live::DeviceFile(std::sync::Arc::new(
                crate::live::LocalSettings::load(root.path()),
            )));
        });
        crate::ui::testing::draw(cx);
        if !cfg!(target_os = "macos") {
            assert!(node("settings.appearance.skin").is_none(), "no theme cards");
            assert!(node("settings.appearance.theme.dark").is_some());
            return;
        }
        assert!(node("settings.appearance.skin.aegis").unwrap().toggled);
        let saved = || desktop_host::device_settings::load_or_import(root.path()).theme_skin;
        let frame = |cx: &mut gpui::VisualTestContext| cx.update(|_, cx| palette(cx).surface.frame);
        // What the window was given (review I2).
        let given = |cx: &mut gpui::VisualTestContext| {
            cx.update(|_, cx| {
                cx.try_global::<crate::ui::style::GivenBackdrop>()
                    .map(|given| given.0)
            })
        };
        click(cx, "settings.appearance.skin.kiln");
        assert!(node("settings.appearance.skin.kiln").unwrap().toggled);
        assert_eq!(frame(cx), Theme::kiln().unwrap().color.dark.surface.frame);
        cx.run_until_parked();
        assert_eq!(saved(), ThemeSkin::Kiln);
        assert_eq!(given(cx), Some(WindowBackgroundAppearance::Blurred));
        cx.update(|_, cx| crate::ui::style::set_less_transparency(true, cx));
        crate::ui::testing::draw(cx);
        assert_eq!(
            text("settings.appearance.skin.note"),
            "Reduce transparency or Increase contrast is on in System Settings, so Kiln shows solid colours."
        );
        assert_eq!(given(cx), Some(WindowBackgroundAppearance::Opaque));
        cx.update(|_, cx| crate::ui::style::set_less_transparency(false, cx));
        assert_eq!(given(cx), Some(WindowBackgroundAppearance::Blurred));
        click(cx, "settings.appearance.skin.aegis");
        assert_eq!(frame(cx), Theme::aegis().unwrap().color.dark.surface.frame);
        cx.run_until_parked();
        assert_eq!(saved(), ThemeSkin::Aegis);
        assert_eq!(given(cx), Some(WindowBackgroundAppearance::Opaque));
    }

    /// The Liquid Glass choice: with Kiln chosen, a Glass row offers Frosted and Liquid glass. Liquid glass is the
    /// default where the Mac has it; where it hasn't (CI's macOS 15), it is shown unavailable and the row says why. A
    /// choice is saved on this device and adds or takes away the window's glass; Reduce transparency still wins. Aegis
    /// has no Glass row, nor has Windows.
    #[gpui::test]
    fn kilns_glass_is_frosted_or_liquid_and_liquid_needs_macos_26(cx: &mut TestAppContext) {
        use crate::ui::style::{GivenBackdrop, GivenGlass, LiquidGlass, set_less_transparency};
        use WindowBackgroundAppearance::{Blurred, Opaque, Transparent};
        let root = desktop_host::owner_safety::test_root().unwrap();
        let (cx, _) = app(
            cx,
            Route::Settings(Section::Appearance),
            state(vec![], vec![], vec![]),
            FakeRpc::new(),
        );
        cx.update(|_, cx| {
            cx.set_global(crate::ui::style::LessTransparency(false));
            cx.set_global(LiquidGlass(false));
            cx.set_global(crate::live::DeviceFile(std::sync::Arc::new(
                crate::live::LocalSettings::load(root.path()),
            )));
        });
        crate::ui::testing::draw(cx);
        assert!(
            node("settings.appearance.glass").is_none(),
            "Aegis: no Glass row"
        );
        if !cfg!(target_os = "macos") {
            return;
        }
        let saved = || desktop_host::device_settings::load_or_import(root.path()).kiln_glass;
        let given = |cx: &mut gpui::VisualTestContext| {
            cx.run_until_parked();
            cx.update(|_, cx| {
                (
                    cx.try_global::<GivenBackdrop>().map(|given| given.0),
                    cx.try_global::<GivenGlass>().map(|given| given.0),
                )
            })
        };
        // A Mac before macOS 26: Frosted, and Liquid glass shown but unavailable, with why.
        click(cx, "settings.appearance.skin.kiln");
        crate::ui::testing::draw(cx);
        assert!(node("settings.appearance.glass.frosted").unwrap().toggled);
        let liquid = node("settings.appearance.glass.liquid").unwrap();
        assert!(
            !liquid.enabled && !liquid.toggled,
            "Liquid glass unavailable"
        );
        assert_eq!(
            text("settings.appearance.glass.note"),
            super::NEEDS_MACOS_26
        );
        click(cx, "settings.appearance.glass.liquid");
        assert_eq!(
            given(cx),
            (Some(Blurred), Some(false)),
            "a click doesn't take it"
        );
        assert_eq!(saved(), None);
        // A macOS 26 Mac: Liquid glass by default, and no note.
        cx.update(|_, cx| {
            cx.set_global(LiquidGlass(true));
            crate::ui::style::show_appearance(appearance(cx), cx);
        });
        crate::ui::testing::draw(cx);
        let liquid = node("settings.appearance.glass.liquid").unwrap();
        assert!(liquid.enabled && liquid.toggled, "Liquid glass by default");
        assert!(node("settings.appearance.glass.note").is_none());
        assert_eq!(given(cx), (Some(Transparent), Some(true)));
        // Frosted takes the glass away and is saved; Liquid glass brings it back.
        click(cx, "settings.appearance.glass.frosted");
        assert_eq!(given(cx), (Some(Blurred), Some(false)));
        assert_eq!(saved(), Some(KilnGlass::Frosted));
        click(cx, "settings.appearance.glass.liquid");
        assert_eq!(given(cx), (Some(Transparent), Some(true)));
        assert_eq!(saved(), Some(KilnGlass::Liquid));
        // Reduce transparency still wins: solid fills, no glass.
        cx.update(|_, cx| set_less_transparency(true, cx));
        assert_eq!(given(cx), (Some(Opaque), Some(false)));
        cx.update(|_, cx| set_less_transparency(false, cx));
        assert_eq!(given(cx), (Some(Transparent), Some(true)));
        // Aegis: no glass and no Glass row; the choice stays saved for Kiln.
        click(cx, "settings.appearance.skin.aegis");
        crate::ui::testing::draw(cx);
        assert!(node("settings.appearance.glass").is_none());
        assert_eq!(given(cx), (Some(Opaque), Some(false)));
        assert_eq!(saved(), Some(KilnGlass::Liquid));
    }

    #[gpui::test]
    fn the_choices_show_at_once_light_dark_text_size_and_spacing(cx: &mut TestAppContext) {
        let (cx, _) = app(
            cx,
            Route::Settings(Section::Appearance),
            state(vec![], vec![], vec![]),
            FakeRpc::new(),
        );
        let colors = |cx: &mut gpui::VisualTestContext| {
            cx.update(|_, cx| {
                let theme = crate::ui::style::theme(cx);
                (palette(cx).surface.frame, theme.color.dark.surface.frame)
            })
        };
        click(cx, "settings.appearance.theme.light");
        assert!(node("settings.appearance.theme.light").unwrap().toggled);
        let (shown, dark) = colors(cx);
        assert_ne!(shown, dark, "light mode shows the light colours");
        click(cx, "settings.appearance.theme.dark");
        let (shown, dark) = colors(cx);
        assert_eq!(shown, dark, "dark mode shows the dark ones");
        click(cx, "settings.appearance.theme.light");
        let (shown, dark) = colors(cx);
        assert_ne!(shown, dark, "and light again");
        assert_eq!(cx.update(|_, cx| appearance(cx).mode), Mode::Light);

        let rem = |cx: &mut gpui::VisualTestContext| {
            cx.update(|_, cx| f32::from(gpui_kit::component::Theme::global(cx).font_size))
        };
        let system = rem(cx);
        click(cx, "settings.appearance.text.larger");
        assert!((rem(cx) - system * 1.25).abs() < 0.01, "Larger is 125 %");
        click(cx, "settings.appearance.text.system");
        assert!((rem(cx) - system).abs() < 0.01);
        assert_eq!(cx.update(|_, cx| appearance(cx).text), TextSize::System);

        click(cx, "settings.appearance.spacing.compact");
        assert_eq!(cx.update(|_, cx| appearance(cx).density), Density::Compact);
        assert!(node("settings.appearance.spacing.compact").unwrap().toggled);
    }
}
