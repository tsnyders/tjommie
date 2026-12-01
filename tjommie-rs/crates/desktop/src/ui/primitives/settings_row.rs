//! A settings row (forms-settings `.setting`): the label and an optional description on the left, the control on
//! the right. Rows after the first carry a rule above them (`.setting + .setting`). In compact spacing (Appearance)
//! a row is at least 44 px tall with 8 px above and below (`[data-slot="settings-row"]` in `globals.css`).

use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, App, IntoElement, ParentElement as _, RenderOnce, SharedString, Styled as _,
    Window, div, px,
};

use crate::ui::style::{TypeExt as _, hsla, palette, r, spacing, theme, type_scale};

#[derive(IntoElement)]
pub struct SettingsRow {
    label: SharedString,
    description: Option<SharedString>,
    control: Option<AnyElement>,
    ruled: bool,
}

impl SettingsRow {
    pub fn new(label: impl Into<SharedString>) -> Self {
        SettingsRow {
            label: label.into(),
            description: None,
            control: None,
            ruled: false,
        }
    }

    pub fn description(mut self, text: impl Into<SharedString>) -> Self {
        self.description = Some(text.into());
        self
    }

    pub fn control(mut self, control: impl IntoElement) -> Self {
        self.control = Some(control.into_any_element());
        self
    }

    /// A rule above: every row but a list's first.
    pub fn ruled(mut self) -> Self {
        self.ruled = true;
        self
    }
}

impl RenderOnce for SettingsRow {
    fn render(self, _window: &mut Window, cx: &mut App) -> impl IntoElement {
        let spacing = spacing(cx);
        let theme = theme(cx);
        let colors = palette(cx);
        let type_scale = type_scale(cx);
        div()
            .flex()
            .items_center()
            .gap(r(theme.space.s16))
            .py(r(spacing.settings_row_py))
            .when_some(spacing.settings_row_min_h, |row, min_h| row.min_h(r(min_h)))
            .when(self.ruled, |row| {
                row.border_t(px(1.)).border_color(hsla(colors.line.base))
            })
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .gap(r(spacing.settings_row_gap))
                    .child(
                        div()
                            .type_style(&type_scale.ui_strong)
                            .text_color(hsla(colors.text.primary))
                            .child(self.label),
                    )
                    .when_some(self.description, |text, description| {
                        text.child(
                            div()
                                .type_style(&type_scale.small)
                                .text_color(hsla(colors.text.secondary))
                                .child(description),
                        )
                    }),
            )
            .when_some(self.control, |row, control| row.child(control))
    }
}

#[cfg(test)]
mod tests {
    use desktop_host::device_settings::Density;
    use gpui::{IntoElement as _, ParentElement as _, Role, div};

    use super::SettingsRow;
    use crate::semantic::SemanticExt as _;
    use crate::ui::shell::Chrome;
    use crate::ui::style::Appearance;
    use crate::ui::testing::{draw, node};

    fn measure_row(cx: &mut gpui::TestAppContext, chrome: Chrome, density: Density) -> (f32, f32) {
        cx.update(|cx| {
            cx.set_global(chrome);
            cx.set_global(Appearance {
                density,
                ..Appearance::default()
            });
        });
        let cx =
            crate::ui::primitives::test_window(cx, |_, _| {
                div()
                    .child(
                        div()
                            .semantic("test.row.single", Role::Group)
                            .child(SettingsRow::new("Start at login")),
                    )
                    .child(div().semantic("test.row.desc", Role::Group).child(
                        SettingsRow::new("Start at login").description("Opens with Windows."),
                    ))
                    .into_any_element()
            });
        // The window has its theme now: show the chrome's type scale in it (plan 0.7.P2).
        cx.update(|window, cx| {
            crate::ui::style::show_type_scale(cx);
            window.refresh();
        });
        draw(cx);
        let single = node("test.row.single").unwrap().bounds.height;
        let desc = node("test.row.desc").unwrap().bounds.height;
        (single, desc)
    }

    /// Screens' request: compact spacing brings a row down to 44 px, with 8 px above and below.
    #[gpui::test]
    fn a_compact_row_is_44_px(cx: &mut gpui::TestAppContext) {
        cx.update(|cx| cx.set_global(Chrome::Windows));
        let cx =
            crate::ui::primitives::test_window(cx, |_, _| {
                div()
                    .child(div().semantic("test.row", Role::Group).child(
                        SettingsRow::new("Start at login").description("Opens with Windows."),
                    ))
                    .into_any_element()
            });
        draw(cx);
        let comfortable = node("test.row").unwrap().bounds.height;
        cx.update(|_, cx| {
            cx.set_global(Appearance {
                density: Density::Compact,
                ..Appearance::default()
            })
        });
        cx.update(|window, _| window.refresh());
        draw(cx);
        let compact = node("test.row").unwrap().bounds.height;
        assert!(compact < comfortable, "{compact} < {comfortable}");
        assert!(compact >= 44., "at least 44 px: {compact}");
    }

    /// 0.7.0's rows on Windows: 14 px above and below (8 px, and at least 44 px tall, in compact spacing), a 20 px
    /// label, and 2 px between it and an 18 px description. The 2 px is `theme.space.s2`, as 0.7.0 wrote it.
    #[gpui::test]
    fn windows_settings_row_keeps_070_geometry(cx: &mut gpui::TestAppContext) {
        let (single_comf, desc_comf) = measure_row(cx, Chrome::Windows, Density::Comfortable);
        let (single_comp, desc_comp) = measure_row(cx, Chrome::Windows, Density::Compact);
        assert!(
            (single_comf - 48.).abs() < 0.5,
            "Windows comfortable single row: {single_comf}"
        );
        assert!(
            (desc_comf - 68.).abs() < 0.5,
            "Windows comfortable row with desc: {desc_comf}"
        );
        assert!(
            (single_comp - 44.).abs() < 0.5,
            "Windows compact single row (min 44): {single_comp}"
        );
        assert!(
            (desc_comp - 56.).abs() < 0.5,
            "Windows compact row with desc: {desc_comp}"
        );
    }

    #[gpui::test]
    fn mac_comfortable_settings_row_matches_spacing_spec(cx: &mut gpui::TestAppContext) {
        let (single, desc) = measure_row(cx, Chrome::Mac, Density::Comfortable);
        assert!(
            (single - 50.).abs() < 0.5,
            "Mac comfortable single row: {single}"
        );
        assert!(
            (desc - 72.).abs() < 0.5,
            "Mac comfortable row with desc: {desc}"
        );
    }

    #[gpui::test]
    fn mac_compact_settings_row_matches_spacing_spec(cx: &mut gpui::TestAppContext) {
        let (single, desc) = measure_row(cx, Chrome::Mac, Density::Compact);
        assert!(
            (single - 44.).abs() < 0.5,
            "Mac compact single row (min 44): {single}"
        );
        assert!(
            (desc - 58.).abs() < 0.5,
            "Mac compact row with desc: {desc}"
        );
    }
}
