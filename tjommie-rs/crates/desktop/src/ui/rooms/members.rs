//! A room's members panel (`members-panel.tsx`; WF5): its agents with their state, each opening its chat; Edit members
//! (not in Everyone, which always holds every agent); and the chain limit with Change, which opens Settings at Agents.

use std::rc::Rc;

use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, App, FocusHandle, InteractiveElement as _, IntoElement, ParentElement as _, Role,
    SharedString, StatefulInteractiveElement as _, Styled as _, Window, div, svg,
};
use gpui_kit::base::FocusTrapElement as _;
use protocol::model::{Bot, Room, Settings};

use crate::guard::guarded;
use crate::keymap::Dismiss;
use crate::semantic::SemanticExt as _;
use crate::ui::agents::cards::state_pill;
use crate::ui::fields::Link;
use crate::ui::primitives::avatar::BotAvatar;
use crate::ui::primitives::button::{IconButton, pressable};
use crate::ui::primitives::focus_handle;
use crate::ui::primitives::scroll::{follow_focus, scroll_handle};
use crate::ui::shell::Chrome;
use crate::ui::shell::route::{Navigate as _, Route, Section};
use crate::ui::style::{TypeExt as _, focus_ring, focus_visible, hsla, palette, r, theme};

/// "Agents can ask each other up to 3 times per chain."
pub fn chain_line(limit: u32) -> String {
    let times = if limit == 1 { "time" } else { "times" };
    format!("Agents can ask each other up to {limit} {times} per chain.")
}

/// The members panel's width beside the posts.
const WIDTH: f32 = 320.;

/// The narrowest panel whose bar holds "Agents settings" in words and still 44 to move the window by: the link (about
/// 140), Hide (36), 16 at each side, and the 44.
const ROOMY: f32 = 252.;

/// On a Mac, a narrower panel shows the link's gear alone, so that some of the bar is left to drag the window by.
fn gear_alone(chrome: Chrome, panel: f32) -> bool {
    chrome == Chrome::Mac && panel < ROOMY
}

/// Whether the members sit beside the posts: not in a narrow window, nor where the posts would keep less than the
/// panel's own width beside it (at the 640 threshold, a sliver: a letter a line); then the panel is a sheet over them.
pub fn beside(window: &Window, cx: &App) -> bool {
    !crate::ui::shell::narrow(window) && crate::ui::shell::room(window, cx) - WIDTH >= WIDTH
}

/// The panel. `on_edit` opens the room form, `on_hide` closes the panel. As a sheet over the room (`sheet`, its trap's
/// focus), it says so, keeps Tab inside it, and Escape closes it.
#[allow(clippy::too_many_arguments)]
pub fn panel(
    room: &Room,
    members: &[&Bot],
    settings: Option<&Settings>,
    on_edit: impl Fn(&mut Window, &mut App) + 'static,
    on_hide: impl Fn(&mut Window, &mut App) + 'static,
    sheet: Option<FocusHandle>,
    window: &mut Window,
    cx: &mut App,
) -> AnyElement {
    let on_hide = Rc::new(on_hide);
    let rows: Vec<AnyElement> = members
        .iter()
        .map(|bot| {
            let id: SharedString = format!("room.members.{}", bot.id).into();
            let focus = focus_handle(&id, window, cx);
            let ring = focus_visible(&focus, window);
            let theme = theme(cx);
            let colors = palette(cx);
            let chat = Route::Chat(bot.id.clone());
            let row = div()
                .semantic(id, Role::Link)
                .aria_label(bot.name.clone())
                .track_focus(&focus)
                .relative()
                .h(r(44.))
                .flex()
                .items_center()
                .gap(r(theme.space.s12))
                .px(r(theme.space.s8))
                .rounded(r(theme.radius.field))
                .cursor_pointer()
                .hover(|row| row.bg(hsla(colors.state.hover)))
                .child(BotAvatar::new(bot.color, bot.shape, 24.))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .truncate()
                        .type_style(&theme.typography.desktop.ui)
                        .text_color(hsla(colors.text.primary))
                        .child(bot.name.clone()),
                )
                .child(state_pill(bot, cx))
                .when(ring, |row| row.child(focus_ring(theme.radius.field, cx)));
            pressable(
                row,
                Some(Rc::new(move |_: &mut Window, cx: &mut App| {
                    cx.navigate(chat.clone())
                })),
            )
            .into_any_element()
        })
        .collect();
    let chrome = Chrome::of(cx);
    // As a sheet the panel is as wide as the room; beside the posts the room is far wider than `ROOMY` (see `beside`).
    let gear = gear_alone(chrome, crate::ui::shell::room(window, cx));
    let open_settings = |_: &mut Window, cx: &mut App| cx.navigate(Route::Settings(Section::Bots));
    let to_settings = if gear {
        IconButton::new("room.members.settings", "settings", "Agents settings")
            .on_press(open_settings)
            .into_any_element()
    } else {
        Link::new("room.members.settings", "Agents settings")
            .quiet()
            .icon("settings")
            .on_press(open_settings)
            .into_any_element()
    };
    let bar = div()
        .h(r(56.))
        .flex_none()
        .flex()
        .items_center()
        .justify_between()
        .px(r(theme(cx).space.s16))
        .child(to_settings)
        // plan 0.7.K0.4: on a Mac, the empty space in the 56 pt bar moves the window (crucial when the panel
        // opens as a narrow full-pane sheet covering `room.drag`); Windows adds no element at all.
        .when(chrome == Chrome::Mac, |bar| {
            bar.child(crate::ui::shell::drags_the_window(
                div().flex_1().min_w_0().h_full(),
                chrome,
                "room.members.drag",
            ))
        })
        .child(
            IconButton::new("room.members.hide", "x", "Hide the members").on_press({
                let hide = on_hide.clone();
                move |window, cx| hide(window, cx)
            }),
        );
    let edit =
        (!room.everyone).then(|| Link::new("room.members.edit", "Edit members").on_press(on_edit));
    let chain = settings.map(|settings| {
        let theme = theme(cx);
        div()
            .mt(r(theme.space.s24))
            .flex()
            .flex_wrap()
            .items_center()
            .gap(r(theme.space.s8))
            .type_style(&theme.typography.desktop.small)
            .text_color(hsla(palette(cx).text.secondary))
            .child(
                svg()
                    .path("icons/i/175/info.svg")
                    .size(r(14.))
                    .flex_none()
                    .text_color(hsla(palette(cx).icon.base)),
            )
            .child(
                div()
                    .semantic("room.members.chain", Role::Paragraph)
                    .aria_label(chain_line(settings.chain_limit))
                    .child(chain_line(settings.chain_limit)),
            )
            .child(
                Link::new("room.members.change", "Change")
                    .on_press(|_, cx| cx.navigate(Route::Settings(Section::Bots))),
            )
    });
    let scroll = scroll_handle("room.members.scroll", window, cx);
    let theme = theme(cx);
    let colors = palette(cx);
    let panel = div()
        .semantic("room.members", Role::Complementary)
        // Over the room it says so: a keyboard user knows the posts, and the composer, are behind it.
        .aria_label(if sheet.is_some() {
            format!("{} members, covers the room", room.name)
        } else {
            format!("{} members", room.name)
        })
        .map(|panel| {
            // Without room beside the posts, the panel is a sheet over them that nothing is clicked through.
            if sheet.is_some() {
                panel.w_full().h_full().bg(hsla(colors.surface.panel))
            } else {
                panel.w(r(WIDTH))
            }
        })
        .occlude()
        .flex_none()
        .flex()
        .flex_col()
        .border_l_1()
        .border_color(hsla(colors.line.base))
        .child(bar)
        .child(follow_focus(
            &scroll,
            div()
                .id("room.members.scroll")
                .track_scroll(&scroll)
                .flex_1()
                .min_h_0()
                .overflow_y_scroll()
                .px(r(theme.space.s16))
                .pb(r(theme.space.s16))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .justify_between()
                        .gap(r(theme.space.s12))
                        .mb(r(theme.space.s6))
                        .child(
                            div()
                                .type_style(&theme.typography.desktop.label)
                                .text_color(hsla(colors.text.tertiary))
                                .child("Members"),
                        )
                        .children(edit),
                )
                .child(div().flex().flex_col().children(rows))
                .children(chain),
        ));
    match sheet {
        // Over the room: Tab stays in it, and Escape closes it, the keyboard going back to Members panel.
        Some(trap) => panel
            .on_action(move |_: &Dismiss, window, cx| {
                guarded("close the members sheet by Escape", || on_hide(window, cx));
            })
            .focus_trap("room.members.trap", &trap)
            .into_any_element(),
        None => panel.into_any_element(),
    }
}

#[cfg(test)]
mod tests {
    use desktop_host::device_settings::TextSize;
    use gpui::{TestAppContext, VisualTestContext, px, size};
    use protocol::model::BotState;

    use super::*;
    use crate::model::testing::FakeRpc;
    use crate::test_driver::{UiBounds, UiNode};
    use crate::ui::shell::route;
    use crate::ui::testing::{app, bot, click, draw, node, room, scale, scales, state, text};

    /// A room with its members sheet asked for, in a window of `chrome`'s narrowest.
    fn narrow_sheet(cx: &mut TestAppContext, chrome: Chrome) -> &mut VisualTestContext {
        cx.update(|cx| cx.set_global(chrome));
        let world = state(
            vec![bot("b1", "Forge", BotState::Idle)],
            vec![room("r1", "Growth", &["b1"])],
            vec![],
        );
        let (cx, _) = app(cx, Route::Room("r1".into()), world, FakeRpc::new());
        cx.simulate_resize(size(px(chrome.min_width()), px(600.)));
        draw(cx);
        click(cx, "room.panel");
        draw(cx);
        cx
    }

    fn shown(id: &str) -> UiNode {
        node(id).unwrap_or_else(|| panic!("{id} is drawn"))
    }

    fn close(a: f32, b: f32) -> bool {
        (a - b).abs() <= 1.
    }

    /// How many times 16 px the window's rem is.
    fn factor(cx: &mut VisualTestContext) -> f32 {
        cx.update(|window, _| f32::from(window.rem_size()) / 16.)
    }

    /// All of "Agents settings" is drawn, under its own name.
    fn settings_link(at: &str) -> UiBounds {
        let link = shown("room.members.settings");
        assert_eq!(text("room.members.settings"), "Agents settings", "{at}");
        let b = link.bounds;
        assert!(
            link.visible
                .is_some_and(|v| close(v.width, b.width) && close(v.height, b.height)),
            "{at}: all of Agents settings shows ({b:?})"
        );
        b
    }

    #[gpui::test]
    fn on_a_macs_narrowest_window_the_members_sheet_can_always_be_dragged(cx: &mut TestAppContext) {
        let cx = narrow_sheet(cx, Chrome::Mac);
        for (text_size, steps) in scales() {
            scale(cx, text_size, steps);
            let at = format!("{text_size:?} text, {steps} steps of zoom");
            let k = factor(cx);
            let link = settings_link(&at);
            let drag = cx.debug_bounds("room.members.drag").expect("the drag area");
            assert!(
                f32::from(drag.size.width) >= 44. * k - 0.5,
                "{at}: {drag:?} leaves 44 to move the window by (Agents settings {link:?})"
            );
            // The words where they fit; else the gear, a whole round button.
            if !close(link.width, 36. * k) {
                assert!(link.width > 100. * k, "{at}: {link:?}");
            } else {
                assert!(close(link.height, 36. * k), "{at}: {link:?}");
            }
        }
    }

    #[gpui::test]
    fn the_members_bar_keeps_the_words_where_they_fit_and_the_gear_opens_settings(
        cx: &mut TestAppContext,
    ) {
        let cx = narrow_sheet(cx, Chrome::Mac);
        let words = |cx: &mut VisualTestContext| {
            let k = factor(cx);
            settings_link("words or gear").width > 100. * k
        };
        for steps in [0, 1] {
            scale(cx, TextSize::System, steps);
            assert!(
                words(cx),
                "the narrowest sheet at {steps} steps of zoom holds the words"
            );
        }
        // Beside the posts the panel always holds them.
        cx.simulate_resize(size(px(1600.), px(600.)));
        scale(cx, TextSize::Larger, 3);
        assert!(words(cx), "beside the posts");
        cx.simulate_resize(size(px(Chrome::Mac.min_width()), px(600.)));
        scale(cx, TextSize::System, 3);
        assert!(!words(cx), "150 % leaves room for the gear only");
        click(cx, "room.members.settings");
        draw(cx);
        assert_eq!(
            cx.update(|_, cx| route::current(cx)),
            Route::Settings(Section::Bots)
        );
    }

    #[test]
    fn only_a_macs_narrow_panel_shows_the_gear_alone() {
        assert!(gear_alone(Chrome::Mac, ROOMY - 0.5));
        assert!(!gear_alone(Chrome::Mac, ROOMY));
        assert!(!gear_alone(Chrome::Mac, WIDTH));
        assert!(!gear_alone(Chrome::Windows, ROOMY - 0.5));
        assert!(!gear_alone(Chrome::Windows, 0.));
    }

    /// Windows chrome keeps 0.7.1's bar at every text size and zoom: the words, 16 in from the sheet's left edge and
    /// its border, 18 of line over a 1 px rule and its 1 px gap, and Hide 16 in from the right.
    #[gpui::test]
    fn under_windows_chrome_the_members_bar_is_as_0_7_1_drew_it(cx: &mut TestAppContext) {
        let cx = narrow_sheet(cx, Chrome::Windows);
        for (text_size, steps) in scales() {
            // The link's own width: what it has beside the posts.
            cx.simulate_resize(size(px(1600.), px(600.)));
            scale(cx, text_size, steps);
            let own = shown("room.members.settings").bounds.width;
            cx.simulate_resize(size(px(Chrome::Windows.min_width()), px(600.)));
            scale(cx, text_size, steps);
            let at = format!("{text_size:?} text, {steps} steps of zoom");
            let k = factor(cx);
            let (panel, link, hide) = (
                shown("room.members").bounds,
                shown("room.members.settings").bounds,
                shown("room.members.hide").bounds,
            );
            assert!(
                own > 100. * k && close(link.width, own),
                "{at}: {link:?}, own width {own}"
            );
            assert!(close(link.height, 18. * k + 2.), "{at}: {link:?}");
            assert!(
                close(link.x, panel.x + 1. + 16. * k),
                "{at}: {link:?} in {panel:?}"
            );
            assert!(close(hide.width, 36. * k), "{at}: {hide:?}");
            assert!(cx.debug_bounds("room.members.drag").is_none(), "{at}");
        }
        scale(cx, TextSize::System, 0);
        let link = shown("room.members.settings").bounds;
        assert_eq!(
            [link.x, link.y, link.width, link.height],
            [73., 51., 149., 20.]
        );
    }
}
