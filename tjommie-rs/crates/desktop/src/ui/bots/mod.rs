//! Agents: New agent and Agent settings (Phase 3 plan T5.1; `app/bots/new`, `app/bots/settings`, `bot-form/*`). Both
//! pages share the frame here: a header with Back and the agent's chip, the form with an aside beside it, and the
//! action bar.
//!
//! In Kiln on a Mac (plan 0.7.LG1) Back is a round glass button and the chip is glass.

pub mod form;
pub mod new;
pub mod rows;
pub mod settings;

use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, App, InteractiveElement as _, IntoElement, ParentElement as _, ScrollHandle,
    StatefulInteractiveElement as _, Styled as _, Window, div,
};

use crate::ui::fields::Link;
use crate::ui::primitives::button::{IconButton, IconVariant};
use crate::ui::primitives::liquid::{self, Liquid as _};
use crate::ui::primitives::scroll::follow_focus;
use crate::ui::shell::route::{Navigate as _, Route};
use crate::ui::style::{TypeExt as _, hsla, palette, r, theme};

/// The page: the header, the form and its aside (the aside moves under the form when they don't fit side by side),
/// and the action bar. The form scrolls on `scroll`, keeping keyboard focus in view.
fn page(
    scroll: &ScrollHandle,
    header: AnyElement,
    form: AnyElement,
    aside: AnyElement,
    footer: AnyElement,
    window: &Window,
    cx: &App,
) -> AnyElement {
    let theme = theme(cx);
    div()
        .flex_1()
        .min_h_0()
        .flex()
        .flex_col()
        .child(header)
        .child(follow_focus(
            scroll,
            div()
                .id("bot_form.scroll")
                .track_scroll(scroll)
                .flex_1()
                .min_h_0()
                .overflow_y_scroll()
                .child(
                    div()
                        .flex()
                        .flex_wrap()
                        .justify_between()
                        .gap(r(theme.space.s40))
                        .pb(r(theme.space.s24))
                        .px(r(side(window, cx)))
                        .pt(r(theme.space.s8))
                        // Each column narrows once it has the row to itself, so a narrow window cuts nothing off.
                        .child(div().w(r(640.)).min_w_0().child(form))
                        .child(div().w(r(340.)).min_w_0().child(aside)),
                ),
        ))
        .child(footer)
        .into_any_element()
}

/// The page's side padding: less in a narrow window, which needs the room for the form.
fn side(window: &Window, cx: &App) -> f32 {
    let theme = theme(cx);
    if crate::ui::shell::narrow(window) {
        theme.space.s16
    } else {
        theme.space.s40
    }
}

/// The header: Back (to Agents) and the chip.
fn header(back: &'static str, chip: AnyElement, window: &mut Window, cx: &mut App) -> AnyElement {
    // Kiln on a Mac: a round glass Back, and as much room after the chip as Back takes before it, so the chip sits in
    // the middle of the page.
    let glass = crate::ui::style::liquid(cx).is_some();
    let theme = theme(cx);
    let back: AnyElement = if glass {
        IconButton::new(back, "chevron-left", "Back")
            .variant(IconVariant::Grey)
            .bold()
            .on_press(|_, cx| cx.navigate(Route::Agents))
            .into_any_element()
    } else {
        Link::new(back, "Back")
            .quiet()
            .icon("arrow-left")
            .on_press(|_, cx| cx.navigate(Route::Agents))
            .into_any_element()
    };
    div()
        .debug_selector(|| "bots.header".into())
        .h(r(56.))
        .flex_none()
        .flex()
        .items_center()
        .gap(r(theme.space.s16))
        .px(r(side(window, cx)))
        .pt(r(theme.space.s8))
        .child(back)
        .child(div().flex_1().flex().justify_center().child(chip))
        .children(glass.then(|| div().flex_none().w(r(liquid::CONTROL))))
        .into_any_element()
}

/// The agent's chip: its avatar, its name (the page's heading) and, for an agent that exists, its state.
pub(crate) fn chip(
    avatar: AnyElement,
    name: AnyElement,
    status: Option<String>,
    cx: &App,
) -> AnyElement {
    let theme = theme(cx);
    let colors = palette(cx);
    let glass = crate::ui::style::liquid(cx).map(|set| &set.glass);
    div()
        .debug_selector(|| "bots.chip".into())
        .h(r(40.))
        .min_w_0()
        .flex()
        .items_center()
        .gap(r(theme.space.s8))
        .rounded_full()
        .map(|chip| match glass {
            // The design's glass chip: the avatar nearer its round end than the words are to theirs.
            Some(glass) => chip
                .pl(r(theme.space.s10))
                .pr(r(theme.space.s16))
                .liquid(glass, liquid::Look::Rest),
            None => chip.px(r(theme.space.s14)).bg(hsla(colors.surface.sunk)),
        })
        .type_style(&theme.typography.desktop.ui_strong)
        .text_color(hsla(colors.text.primary))
        .child(avatar)
        .child(name)
        .children(status.map(|status| {
            div()
                .flex_none()
                .type_style(&theme.typography.desktop.meta)
                .text_color(hsla(colors.text.tertiary))
                .child(status)
        }))
        .into_any_element()
}

/// The action bar: a problem at the left, the actions at the right. In a narrow window it grows: the problem goes on a
/// line above the actions, which wrap.
fn footer(
    problem: Option<AnyElement>,
    actions: Vec<AnyElement>,
    window: &Window,
    cx: &App,
) -> AnyElement {
    let theme = theme(cx);
    let narrow = crate::ui::shell::narrow(window);
    let has_problem = problem.is_some();
    div()
        .min_h(r(64.))
        .flex_none()
        .when(narrow, |bar| bar.flex_wrap().py(r(theme.space.s12)))
        .when(!narrow, |bar| bar.h(r(64.)))
        .flex()
        .items_center()
        .gap(r(theme.space.s8))
        .px(r(if narrow {
            theme.space.s16
        } else {
            theme.space.s24
        }))
        .border_t_1()
        .border_color(hsla(palette(cx).line.base))
        .child(
            div()
                .min_w_0()
                .map(|slot| {
                    if narrow && has_problem {
                        slot.w_full()
                    } else {
                        slot.flex_1()
                    }
                })
                .children(problem),
        )
        .children(actions)
        .into_any_element()
}

#[cfg(test)]
mod tests;
