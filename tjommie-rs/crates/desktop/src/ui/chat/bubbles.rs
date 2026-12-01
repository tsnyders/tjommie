//! Messages (chat-messages.html `.you`, `.bubble`, `.prose`; `bubbles.tsx`). Yours sit in a stone bubble on the right,
//! exactly as typed, with the files they carry above it. An agent's reply is prose, not a bubble: Markdown, its words
//! fading in as they stream. A reply still waiting for its first word says "Thinking"; one that ended blank shows
//! nothing.

use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, App, IntoElement, Role, SharedString, StatefulInteractiveElement as _, Styled as _,
    Window, div, svg,
};
use protocol::model::{Message, MessageStatus};

use crate::model::attachments::file_name;
use crate::semantic::SemanticExt as _;
use crate::theme::Theme;
use crate::ui::files::markdown;
use crate::ui::style::{TypeExt as _, hsla, palette, r, spacing, theme};

/// Your bubble's corners, top left, top right, bottom right and bottom left: round but for the corner nearest you.
pub fn corners(theme: &Theme) -> [f32; 4] {
    let radius = &theme.radius;
    [radius.slot, radius.slot, radius.xs, radius.slot]
}

/// Your message, exactly as typed, under the names of the files it carries.
pub fn you(message: &Message, files: &[String], cx: &App) -> AnyElement {
    let theme = theme(cx);
    let colors = palette(cx);
    let spacing = spacing(cx);
    let [top_left, top_right, bottom_right, bottom_left] = corners(theme);
    // One copy of the text a frame, for its name and its words (M4 review A8).
    let body = SharedString::from(message.body.clone());
    let chips = files.iter().map(|path| {
        let name = SharedString::from(file_name(path).to_owned());
        div()
            .h(r(28.))
            .max_w(r(240.))
            .flex()
            .items_center()
            .gap(r(theme.space.s6))
            .px(r(theme.space.s10))
            .rounded_full()
            .bg(hsla(colors.surface.sunk))
            .type_style(&theme.typography.desktop.small)
            .text_color(hsla(colors.text.primary))
            .child(
                svg()
                    .path("icons/i/175/file-text.svg")
                    .size(r(15.))
                    .flex_none()
                    .text_color(hsla(colors.icon.base)),
            )
            .child(div().min_w_0().truncate().child(name))
    });
    div()
        .max_w(gpui::relative(spacing.bubble_max_w_ratio))
        .flex()
        .flex_col()
        .items_end()
        .gap(r(theme.space.s4))
        .when_children(files, |column| {
            column.child(
                div()
                    .flex()
                    .flex_wrap()
                    .justify_end()
                    .gap(r(theme.space.s6))
                    .children(chips),
            )
        })
        .child(
            div()
                .semantic(format!("bubble.{}", message.id), Role::Paragraph)
                .aria_label(body.clone())
                .bg(hsla(colors.surface.sunk))
                .rounded_tl(r(top_left))
                .rounded_tr(r(top_right))
                .rounded_br(r(bottom_right))
                .rounded_bl(r(bottom_left))
                .px(r(spacing.bubble_px))
                .py(r(spacing.bubble_py))
                .when_some(spacing.bubble_max_w_px, |bubble, cap| bubble.max_w(r(cap)))
                .type_style(&theme.typography.desktop.body)
                .text_color(hsla(colors.text.primary))
                .child(body),
        )
        .into_any_element()
}

/// An agent's reply: Markdown prose, or "Thinking" until its first word.
pub fn bot(message: &Message, window: &mut Window, cx: &mut App) -> AnyElement {
    let theme = theme(cx);
    let colors = palette(cx);
    let streaming = message.status == MessageStatus::Streaming;
    if message.body.trim().is_empty() {
        if !streaming {
            return div().into_any_element();
        }
        return div()
            .semantic(format!("thinking.{}", message.id), Role::Status)
            .aria_label("Thinking")
            .type_style(&theme.typography.desktop.small)
            .text_color(hsla(colors.text.secondary))
            .child("Thinking")
            .into_any_element();
    }
    div()
        .semantic(format!("prose.{}", message.id), Role::Article)
        .w_full()
        .max_w(r(600.))
        .child(markdown::reply(
            &format!("prose.{}.md", message.id),
            &message.body,
            streaming,
            window,
            cx,
        ))
        .into_any_element()
}

trait WhenChildren: Sized {
    fn when_children<T>(self, items: &[T], then: impl FnOnce(Self) -> Self) -> Self {
        if items.is_empty() { self } else { then(self) }
    }
}

impl<E: ParentElement> WhenChildren for E {}

use gpui::ParentElement;

#[cfg(test)]
mod tests {
    use super::*;
    use desktop_host::device_settings::Density;
    use gpui::{TestAppContext, px, size};

    use crate::model::testing::FakeRpc;
    use crate::ui::chat::tests::{chat, message};
    use crate::ui::shell::Chrome;
    use crate::ui::shell::route::Route;
    use crate::ui::style::Appearance;
    use crate::ui::testing::{app, draw, node};

    #[test]
    fn your_bubble_is_round_but_for_the_corner_nearest_you() {
        let theme = Theme::aegis().unwrap();
        assert_eq!(corners(&theme), [20., 20., 6., 20.]);
    }

    #[gpui::test]
    fn windows_user_bubble_geometry_unchanged(cx: &mut TestAppContext) {
        cx.update(|cx| {
            cx.set_global(Chrome::Windows);
            cx.set_global(Appearance::default());
        });
        let long_body = "Word ".repeat(80);
        let messages = vec![
            message("m0", "you", "Hi", 0),
            message("m1", "you", &long_body, 1),
        ];
        let (cx, _) = app(
            cx,
            Route::Chat("b1".into()),
            chat(messages, false),
            FakeRpc::new(),
        );
        cx.simulate_resize(size(px(1400.), px(700.)));
        draw(cx);

        let b0 = node("bubble.m0").expect("bubble.m0");
        // Windows height: 2 * 8. + 22. = 38.
        assert!(
            (b0.bounds.height - 38.0).abs() <= 1.0,
            "Windows bubble height is 38: {}",
            b0.bounds.height
        );

        let b1 = node("bubble.m1").expect("bubble.m1");
        let thread = node("chat.thread").expect("chat.thread");
        let col_w = thread.bounds.width - 2.0 * 28.0;
        assert!(
            b1.bounds.width <= col_w * 0.9 + 1.0,
            "Windows bubble max 90%: {} <= {}",
            b1.bounds.width,
            col_w * 0.9
        );
        assert!(
            b1.bounds.width > 520.0,
            "Windows bubble not capped at 520: {}",
            b1.bounds.width
        );
    }

    #[gpui::test]
    fn mac_user_bubble_comfortable(cx: &mut TestAppContext) {
        cx.update(|cx| {
            cx.set_global(Chrome::Mac);
            cx.set_global(Appearance {
                density: Density::Comfortable,
                ..Default::default()
            });
        });
        let long_body = "Word ".repeat(80);
        let messages = vec![
            message("m0", "you", "Hi", 0),
            message("m1", "you", &long_body, 1),
        ];
        let (cx, _) = app(
            cx,
            Route::Chat("b1".into()),
            chat(messages, false),
            FakeRpc::new(),
        );
        cx.simulate_resize(size(px(1400.), px(700.)));
        draw(cx);

        let b0 = node("bubble.m0").expect("bubble.m0");
        // Mac comfortable height: 2 * 12. + 22. = 46.
        assert!(
            (b0.bounds.height - 46.0).abs() <= 1.0,
            "Mac comfortable bubble height is 46: {}",
            b0.bounds.height
        );

        let b1 = node("bubble.m1").expect("bubble.m1");
        // Wide window: capped at 520 rem-px
        assert!(
            b1.bounds.width <= 520.0 + 1.0,
            "Mac comfortable bubble capped at 520: {}",
            b1.bounds.width
        );

        // Narrow window: ratio 0.76 binds
        cx.simulate_resize(size(px(600.), px(700.)));
        draw(cx);
        let thread_n = node("chat.thread").expect("chat.thread");
        let col_n = thread_n.bounds.width - 2.0 * 32.0;
        let b1_narrow = node("bubble.m1").expect("bubble.m1 narrow");
        assert!(
            b1_narrow.bounds.width <= col_n * 0.76 + 1.0,
            "Mac comfortable narrow bubble capped at 76%: {}",
            b1_narrow.bounds.width
        );
    }

    #[gpui::test]
    fn mac_user_bubble_compact(cx: &mut TestAppContext) {
        cx.update(|cx| {
            cx.set_global(Chrome::Mac);
            cx.set_global(Appearance {
                density: Density::Compact,
                ..Default::default()
            });
        });
        let long_body = "Word ".repeat(80);
        let messages = vec![
            message("m0", "you", "Hi", 0),
            message("m1", "you", &long_body, 1),
        ];
        let (cx, _) = app(
            cx,
            Route::Chat("b1".into()),
            chat(messages, false),
            FakeRpc::new(),
        );
        cx.simulate_resize(size(px(1400.), px(700.)));
        draw(cx);

        let b0 = node("bubble.m0").expect("bubble.m0");
        // Mac compact height: 2 * 9. + 20. = 38.
        assert!(
            (b0.bounds.height - 38.0).abs() <= 1.0,
            "Mac compact bubble height is 38: {}",
            b0.bounds.height
        );

        let b1 = node("bubble.m1").expect("bubble.m1");
        // Wide window: capped at 520 rem-px
        assert!(
            b1.bounds.width <= 520.0 + 1.0,
            "Mac compact bubble capped at 520: {}",
            b1.bounds.width
        );

        // Narrow window: ratio 0.82 binds
        cx.simulate_resize(size(px(600.), px(700.)));
        draw(cx);
        let thread_n = node("chat.thread").expect("chat.thread");
        let col_n = thread_n.bounds.width - 2.0 * 24.0;
        let b1_narrow = node("bubble.m1").expect("bubble.m1 narrow");
        assert!(
            b1_narrow.bounds.width <= col_n * 0.82 + 1.0,
            "Mac compact narrow bubble capped at 82%: {}",
            b1_narrow.bounds.width
        );
    }
}
