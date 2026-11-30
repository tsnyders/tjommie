//! The hover tooltip an icon-only button shows (plan 0.7.T1): its accessible label in a small raised card. GPUI draws
//! it over the window at the pointer, so it floats: it never joins the layout or moves the button. The colours, small
//! type, corner and lift shadow are the theme's, so it reads the same in Aegis and Kiln.

use gpui::{
    Context, IntoElement, ParentElement as _, Render, Role, SharedString,
    StatefulInteractiveElement as _, Styled as _, Window, div,
};

use crate::semantic::SemanticExt as _;
use crate::ui::style::{TypeExt as _, hsla, palette, r, shadows, theme};

/// A button's name in a raised card, drawn by GPUI where the pointer rests (the `.tooltip` builder's view).
pub struct Tooltip {
    label: SharedString,
}

impl Tooltip {
    pub fn new(label: impl Into<SharedString>) -> Self {
        Tooltip {
            label: label.into(),
        }
    }
}

impl Render for Tooltip {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = theme(cx);
        let colors = palette(cx);
        div()
            // The test driver reads the tooltip's text by this id (`crate::ui::testing::text("tooltip")`).
            .semantic("tooltip", Role::Tooltip)
            .aria_label(self.label.clone())
            .px(r(theme.space.s8))
            .py(r(theme.space.s4))
            .rounded(r(theme.radius.sm))
            .bg(hsla(colors.surface.raised))
            .text_color(hsla(colors.text.primary))
            .type_style(&theme.typography.desktop.small)
            .shadow(shadows(&theme.shadow.light.lift))
            .child(self.label.clone())
    }
}
