//! A turn's rows (chat-messages.html `.tools`, chat-cards.html `.exchange`; `activity-row.tsx`, `handoff-row.tsx`):
//! the tool log, one live line that opens to a row per step with its state, and work with another agent: an exchange's card, which opens the
//! exchange beside the chat, or a room answer's row, which opens the room.

use std::borrow::Cow;
use std::collections::HashSet;
use std::ops::Range;
use std::rc::Rc;
use std::time::Duration;

use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, App, Global, HighlightStyle, InteractiveElement as _, IntoElement,
    ParentElement as _, Role, SharedString, StatefulInteractiveElement as _, Styled as _,
    StyledText, Window, div, svg,
};
use protocol::model::{
    ActivityItem, ActivityStatus, Bot, ExchangeHandoffData, ExchangeStatus, HandoffData, Message,
    MessageStatus, RoomHandoffData, TEAM_ROOM_ID,
};

use super::message_view::MessageContext;
use crate::model::labels::DELETED_BOT;
use crate::motion::check::{DrawOn, check};
use crate::motion::keyboard::Trigger;
use crate::motion::spring::Spring;
use crate::motion::{clock, keyed, reduced};
use crate::semantic::SemanticExt as _;
use crate::ui::fields::Link;
use crate::ui::primitives::avatar::{BotAvatar, Pose};
use crate::ui::primitives::button::pressable;
use crate::ui::primitives::focus_handle;
use crate::ui::shell::connection::spinner;
use crate::ui::shell::route::{Navigate as _, Route};
use crate::ui::style::{
    TypeExt as _, focus_ring, focus_visible, hsla, palette, r, shadows, spacing, theme,
};

/// The icon for a step, by the tool's name: reading, editing, running, the web, searching, or any other tool.
pub(crate) fn tool_icon(name: &str) -> &'static str {
    let name = name.to_lowercase();
    let has = |words: &[&str]| words.iter().any(|word| name.contains(word));
    if has(&["edit", "write", "patch", "file_change"]) {
        "file-pen"
    } else if has(&["read", "view", "notebook"]) {
        "file-text"
    } else if has(&["bash", "command", "shell", "exec", "terminal"]) {
        "terminal"
    } else if has(&["grep", "glob", "search", "find"]) {
        "search"
    } else if has(&["web", "fetch", "browser", "url"]) {
        "globe"
    } else {
        "workflow"
    }
}

/// What a step's state says to a screen reader.
fn state_word(status: ActivityStatus) -> &'static str {
    match status {
        ActivityStatus::Running => "Running",
        ActivityStatus::Done => "Done",
        ActivityStatus::Failed => "Failed",
    }
}

/// The messages whose steps are open. Kept for the app, as a row scrolled out of the thread loses its own state.
#[derive(Default)]
struct OpenSteps(HashSet<String>);

impl Global for OpenSteps {}

/// The steps as the UI has them. The daemon ends every step with its message; should one still say it runs in a message
/// nobody writes any more, it never finished, so it shows as failed.
fn settled(status: MessageStatus, items: &[ActivityItem]) -> Cow<'_, [ActivityItem]> {
    let running = |item: &ActivityItem| item.status == ActivityStatus::Running;
    if status == MessageStatus::Streaming || !items.iter().any(running) {
        return Cow::Borrowed(items);
    }
    let mut items = items.to_vec();
    for item in items.iter_mut().filter(|item| running(item)) {
        item.status = ActivityStatus::Failed;
    }
    Cow::Owned(items)
}

/// "1 step", "4 steps", or "4 steps, 1 failed".
fn count(items: &[ActivityItem]) -> String {
    let steps = match items.len() {
        1 => "1 step".to_owned(),
        count => format!("{count} steps"),
    };
    let failed = items
        .iter()
        .filter(|item| item.status == ActivityStatus::Failed)
        .count();
    match failed {
        0 => steps,
        failed => format!("{steps}, {failed} failed"),
    }
}

/// A turn's tool log: one line, what the agent does now or how many steps it took, which opens to every step below it.
/// Away from the daemon (`connected` is false) nothing can end a running step, so it keeps its words but rests: it isn't
/// known to run, nor to have failed.
pub fn tools(
    message: &Message,
    items: &[ActivityItem],
    connected: bool,
    window: &mut Window,
    cx: &mut App,
) -> AnyElement {
    let id = message.id.as_str();
    let items = settled(message.status, items);
    let open = cx.default_global::<OpenSteps>().0.contains(id);
    let row = spacing(cx);
    let height = 2. * row.tool_block_inset
        + items.len() as f32 * (row.tool_row_height + row.tool_row_gap)
        - row.tool_row_gap;
    let snappy = theme(cx).motion.spring.snappy.clone();
    let shown = keyed::spring(
        &format!("tools.{id}.open"),
        if open { 1. } else { 0. },
        &snappy,
        height,
        Trigger::of(window).snaps(cx),
        window,
        cx,
    )
    .clamp(0., 1.);
    let line = line(id, &items, open, connected, window, cx);
    let steps = (open || shown > 0.).then(|| {
        div()
            .flex_none()
            .when(shown < 1., |steps| {
                steps.h(r(height * shown)).overflow_hidden().opacity(shown)
            })
            .child(steps(id, &items, connected, window, cx))
    });
    div()
        .w_full()
        .max_w(r(600.))
        .flex()
        .flex_col()
        .child(line)
        .children(steps)
        .into_any_element()
}

/// The line itself, a button: the newest running step's own words with light passing over them, or the count.
fn line(
    id: &str,
    items: &[ActivityItem],
    open: bool,
    connected: bool,
    window: &mut Window,
    cx: &mut App,
) -> AnyElement {
    let running = items
        .iter()
        .rfind(|item| item.status == ActivityStatus::Running);
    let words = running.map_or_else(|| count(items), |item| item.summary.clone());
    let label = match running {
        Some(step) if connected => format!("{words}, {}", state_word(step.status)),
        _ => words.clone(),
    };
    let icon = running
        .or(items.last())
        .map_or("workflow", |item| tool_icon(&item.name));
    let light = match running {
        Some(_) if connected => sweep(&format!("tools.{id}.sweep"), &words, window, cx),
        _ => Vec::new(),
    };
    let button = format!("tools.{id}.line");
    let focus = focus_handle(&button, window, cx);
    let ring = focus_visible(&focus, window);
    let theme = theme(cx);
    let colors = palette(cx);
    let spacing = spacing(cx);
    let message = id.to_owned();
    let line = div()
        .semantic(button, Role::Button)
        .aria_label(SharedString::from(label))
        .aria_expanded(open)
        .track_focus(&focus)
        .relative()
        .self_start()
        .max_w_full()
        .flex_none()
        .my(r(spacing.tool_block_inset))
        .h(r(spacing.tool_row_height))
        .flex()
        .items_center()
        .gap(r(theme.space.s10))
        .cursor_pointer()
        .type_style(&theme.typography.desktop.small)
        .text_color(hsla(colors.text.secondary))
        .hover(|style| style.text_color(hsla(colors.text.primary)))
        .child(
            svg()
                .path(format!("icons/i/175/{icon}.svg"))
                .size(r(16.))
                .flex_none()
                .text_color(hsla(colors.icon.muted)),
        )
        .child(
            div()
                .min_w_0()
                .truncate()
                .child(StyledText::new(words).with_highlights(light)),
        )
        .child(
            svg()
                .path(if open {
                    "icons/i/175/chevron-down.svg"
                } else {
                    "icons/i/175/chevron-right.svg"
                })
                .size(r(14.))
                .flex_none()
                .text_color(hsla(colors.icon.muted)),
        )
        .when(ring, |line| line.child(focus_ring(theme.radius.slot, cx)));
    pressable(
        line,
        Some(Rc::new(move |window: &mut Window, cx: &mut App| {
            let open = &mut cx.default_global::<OpenSteps>().0;
            if !open.remove(&message) {
                open.insert(message.clone());
            }
            window.refresh();
        })),
    )
    .into_any_element()
}

/// The light passes in the first of these seconds, and the line then rests until the second is over: a resting line
/// draws no frames.
const SWEEP: f32 = 1.;
const SWEEP_EVERY: f32 = 2.;
/// Half the band's width, as a share of the line.
const SWEEP_REACH: f32 = 0.25;

/// Where the band's middle is along the line (0 its start, 1 its end) `seconds` after the first pass began: off one end
/// to off the other; `None` between passes.
fn band(seconds: f32) -> Option<f32> {
    let pass = seconds.rem_euclid(SWEEP_EVERY) / SWEEP;
    (pass < 1.).then_some(pass * (1. + 2. * SWEEP_REACH) - SWEEP_REACH)
}

/// The band of light over `words` this frame, as each letter's colour: only colours change, so the text keeps its
/// layout. Asks for frames only during a pass, and none under reduced motion or while the window is not in front.
fn sweep(
    key: &str,
    words: &str,
    window: &mut Window,
    cx: &mut App,
) -> Vec<(Range<usize>, HighlightStyle)> {
    if reduced::is_on(cx) || !window.is_window_active() {
        return Vec::new();
    }
    let now = clock::now(cx);
    let began = *window
        .use_keyed_state(SharedString::from(key.to_owned()), cx, |_, _| now)
        .read(cx);
    let Some(middle) = band(now - began) else {
        let rest = SWEEP_EVERY - (now - began).rem_euclid(SWEEP_EVERY);
        clock::wake_in(Duration::from_secs_f32(rest), window, cx);
        return Vec::new();
    };
    clock::keep_moving(window, cx);
    let (base, light) = (
        hsla(palette(cx).text.secondary),
        hsla(palette(cx).text.primary),
    );
    let letters = words.chars().count() as f32;
    words
        .char_indices()
        .enumerate()
        .filter_map(|(n, (at, letter))| {
            let away = ((n as f32 + 0.5) / letters - middle).abs() / SWEEP_REACH;
            (away < 1.).then(|| {
                let style = HighlightStyle {
                    color: Some(base.blend(light.opacity(1. - away))),
                    ..Default::default()
                };
                (at..at + letter.len_utf8(), style)
            })
        })
        .collect()
}

/// Every step, its icon, the daemon's one-line summary, and how it went.
fn steps(
    id: &str,
    items: &[ActivityItem],
    connected: bool,
    window: &mut Window,
    cx: &mut App,
) -> AnyElement {
    let rows: Vec<AnyElement> = items
        .iter()
        .map(|item| step(id, item, connected, window, cx))
        .collect();
    let spacing = spacing(cx);
    div()
        .semantic(format!("tools.{id}"), Role::List)
        .w_full()
        .py(r(spacing.tool_block_inset))
        .flex()
        .flex_col()
        .gap(r(spacing.tool_row_gap))
        .children(rows)
        .into_any_element()
}

/// A step's motion (motion.html "Message arrival"): a step that shows up while it runs ticks in, rising 8 px into its
/// place as it fades in on the snappy spring, and when its result lands its check draws on. A step already over when it
/// is first drawn (an older turn) shows still, and reduced motion, or no connection, shows everything at once.
struct StepMotion {
    /// 1 a whole rise below its place and unseen, 0 in place.
    rise: Spring,
    /// It was drawn running, so its result arrives now.
    ran: bool,
    check: Option<DrawOn>,
}

/// The step's rise (0 in place) and how much of its check shows, if it is drawing on; asks for frames while they move.
fn step_motion(
    key: String,
    item: &ActivityItem,
    connected: bool,
    window: &mut Window,
    cx: &mut App,
) -> (f32, Option<f32>) {
    let running = item.status == ActivityStatus::Running;
    let snap = reduced::is_on(cx) || !connected;
    let motion = theme(cx).motion.clone();
    let rise = motion.distance.rise;
    let state = window.use_keyed_state(SharedString::from(key), cx, |_, _| {
        let mut spring = Spring::scaled(
            if running && !snap { 1. } else { 0. },
            &motion.spring.snappy,
            rise,
        );
        spring.set_target(0.);
        StepMotion {
            rise: spring,
            ran: running,
            check: None,
        }
    });
    let dt = clock::dt(cx);
    let (rise, drawn, moving) = state.update(cx, |step, _| {
        if step.ran && item.status == ActivityStatus::Done && step.check.is_none() {
            let mut check = DrawOn::new(&motion.spring.calm);
            check.draw(snap);
            step.check = Some(check);
        }
        step.ran |= running;
        if snap {
            step.rise.snap(0.);
        }
        let mut moving = step.rise.step(dt);
        if let Some(check) = &mut step.check {
            moving |= check.step(dt);
        }
        (
            step.rise.value,
            step.check.as_ref().map(DrawOn::progress),
            moving,
        )
    });
    if moving {
        clock::keep_moving(window, cx);
    }
    (rise, drawn)
}

fn step(
    id: &str,
    item: &ActivityItem,
    connected: bool,
    window: &mut Window,
    cx: &mut App,
) -> AnyElement {
    let running = item.status == ActivityStatus::Running;
    let (rise, drawn) = step_motion(
        format!("tools.{id}.{}.motion", item.id),
        item,
        connected,
        window,
        cx,
    );
    let result = match item.status {
        ActivityStatus::Running if connected => spinner(14., window, cx),
        ActivityStatus::Running => svg()
            .path("icons/i/175/loader-circle.svg")
            .size(r(14.))
            .flex_none()
            .text_color(hsla(palette(cx).icon.base))
            .into_any_element(),
        ActivityStatus::Done if drawn.is_some() => check(
            drawn.unwrap_or(1.),
            14.,
            crate::ui::style::hsla(palette(cx).text.primary),
        )
        .into_any_element(),
        ActivityStatus::Done | ActivityStatus::Failed => {
            let icon = if item.status == ActivityStatus::Done {
                "check"
            } else {
                "x"
            };
            svg()
                .path(format!("icons/i/220/{icon}.svg"))
                .size(r(14.))
                .flex_none()
                .text_color(hsla(palette(cx).text.primary))
                .into_any_element()
        }
    };
    let theme = theme(cx);
    let colors = palette(cx);
    let spacing = spacing(cx);
    let label = SharedString::from(if running && !connected {
        item.summary.clone()
    } else {
        format!("{}, {}", item.summary, state_word(item.status))
    });
    let rise_px = theme.motion.distance.rise;
    div()
        .semantic(format!("tools.{id}.{}", item.id), Role::ListItem)
        .aria_label(label)
        .h(r(spacing.tool_row_height))
        .when(rise != 0., |row| {
            row.relative()
                .top(r(rise_px * rise))
                .opacity((1. - rise).clamp(0., 1.))
        })
        .flex()
        .items_center()
        .gap(r(theme.space.s10))
        .type_style(&theme.typography.desktop.small)
        .text_color(hsla(if running {
            colors.text.primary
        } else {
            colors.text.secondary
        }))
        .child(
            svg()
                .path(format!("icons/i/175/{}.svg", tool_icon(&item.name)))
                .size(r(16.))
                .flex_none()
                .text_color(hsla(if running {
                    colors.text.primary
                } else {
                    colors.icon.muted
                })),
        )
        .child(
            div()
                .flex_1()
                .min_w_0()
                .truncate()
                .child(SharedString::from(item.summary.clone())),
        )
        .child(div().flex_none().flex().items_center().child(result))
        .into_any_element()
}

/// Work with another agent: an exchange's card, or a room answer's row.
pub fn handoff(
    id: &str,
    body: &str,
    data: &HandoffData,
    context: &MessageContext,
    window: &mut Window,
    cx: &mut App,
) -> AnyElement {
    match data {
        HandoffData::Room(room) => room_row(id, body, room, cx),
        HandoffData::Exchange(exchange) => exchange_card(body, exchange, context, window, cx),
    }
}

fn avatar(bot: Option<&Bot>, cx: &App) -> AnyElement {
    let theme = theme(cx);
    match bot {
        Some(bot) => BotAvatar::new(bot.color, bot.shape, theme.size.avatar20)
            .pose(Pose::of(bot.state))
            .into_any_element(),
        // A deleted agent: an empty stone disc where its avatar was.
        None => div()
            .size(r(theme.size.avatar20))
            .flex_none()
            .rounded_full()
            .bg(hsla(palette(cx).surface.sunk))
            .into_any_element(),
    }
}

/// The room a room answer went to: rows from before there were other rooms have no room and open Everyone.
pub fn answer_room(room: &RoomHandoffData) -> String {
    room.room_id
        .clone()
        .unwrap_or_else(|| TEAM_ROOM_ID.to_owned())
}

/// A room answer's row ("Answered in Growth"): it opens that room.
fn room_row(id: &str, body: &str, room: &RoomHandoffData, cx: &App) -> AnyElement {
    let theme = theme(cx);
    let colors = palette(cx);
    let target = answer_room(room);
    let row = div()
        .semantic(format!("handoff.{id}"), Role::Link)
        .aria_label(SharedString::from(body.to_owned()))
        .max_w_full()
        .flex()
        .items_center()
        .gap(r(theme.space.s8))
        .px(r(theme.space.s12))
        .py(r(theme.space.s6))
        .rounded_full()
        .border_1()
        .border_color(hsla(colors.line.base))
        .cursor_pointer()
        .hover(|style| style.bg(hsla(colors.state.hover)))
        .type_style(&theme.typography.desktop.small)
        .text_color(hsla(colors.text.secondary))
        .child(
            svg()
                .path("icons/i/175/messages-square.svg")
                .size(r(14.))
                .flex_none()
                .text_color(hsla(colors.icon.base)),
        )
        .child(
            div()
                .min_w_0()
                .truncate()
                .child(SharedString::from(body.to_owned())),
        )
        .child(
            svg()
                .path("icons/i/175/chevron-right.svg")
                .size(r(14.))
                .flex_none()
                .text_color(hsla(colors.icon.muted)),
        );
    pressable(
        row,
        Some(Rc::new(move |_: &mut Window, cx: &mut App| {
            cx.navigate(Route::Room(target.clone()));
        })),
    )
    .into_any_element()
}

/// The count, or how the exchange stands while there is no answer yet.
fn exchange_count(exchange: &ExchangeHandoffData) -> String {
    match exchange.status {
        ExchangeStatus::Waiting => "Waiting for a reply".into(),
        ExchangeStatus::Failed => "No reply".into(),
        ExchangeStatus::Replied => match exchange.messages {
            1 => "1 message".into(),
            count => format!("{count} messages"),
        },
    }
}

/// An exchange's card: who asked whom, the question, and View thread, which opens it beside the chat. While the
/// other agent answers, the card says so.
fn exchange_card(
    body: &str,
    exchange: &ExchangeHandoffData,
    context: &MessageContext,
    window: &mut Window,
    cx: &mut App,
) -> AnyElement {
    let bots = context.bots();
    let selected = context
        .open_exchange
        .as_ref()
        .is_some_and(|open| **open == exchange.exchange_id);
    let from = bots.iter().find(|bot| bot.id == exchange.from_bot_id);
    let to = bots.iter().find(|bot| bot.id == exchange.to_bot_id);
    let from_name = from.map_or(DELETED_BOT, |bot| bot.name.as_str());
    let to_name = to.map_or(DELETED_BOT, |bot| bot.name.as_str());
    let title = SharedString::from(format!("{from_name} asked {to_name}"));
    let answering = (exchange.status == ExchangeStatus::Waiting)
        .then(|| (format!("{to_name} is answering"), spinner(14., window, cx)));
    let from_avatar = avatar(from, cx);
    let to_avatar = avatar(to, cx);
    let theme = theme(cx);
    let colors = palette(cx);
    let id = exchange.exchange_id.clone();
    let open = context.on_open_exchange.clone();
    let open_id = SharedString::from(id.clone());
    // The open exchange's card says so to a screen reader too (legacy `aria-pressed`; M4 review A-N9).
    let name = if selected {
        SharedString::from(format!("{title}, selected"))
    } else {
        title.clone()
    };
    div()
        .semantic(format!("exchange.{id}"), Role::Group)
        .aria_label(name)
        .w_full()
        .max_w(r(600.))
        .flex()
        .flex_col()
        .gap(r(theme.space.s6))
        .px(r(theme.space.s16))
        .py(r(theme.space.s10))
        .bg(hsla(colors.surface.raised))
        .rounded(r(theme.radius.slot))
        .border_t_1()
        .border_color(hsla(colors.overlay.highlight))
        .shadow(shadows(&theme.shadow.light.card))
        // The open exchange's card is marked while the view beside the chat shows it: an ink edge all round, with a
        // pixel less padding on the sides and bottom, so nothing inside moves (M4 review A-N9).
        .when(selected, |card| {
            card.border_1()
                .border_color(hsla(colors.ink.base))
                .px(r(theme.space.s16 - 1.))
                .pb(r(theme.space.s10 - 1.))
        })
        .child(
            div()
                .flex()
                .items_center()
                .gap(r(theme.space.s8))
                .type_style(&theme.typography.desktop.ui_strong)
                .text_color(hsla(colors.text.primary))
                .child(
                    svg()
                        .path("icons/i/175/arrow-left-right.svg")
                        .size(r(14.))
                        .flex_none()
                        .text_color(hsla(colors.icon.muted)),
                )
                .child(div().min_w_0().truncate().child(title))
                .child(
                    div()
                        .ml_auto()
                        .flex_none()
                        .type_style(&theme.typography.desktop.meta)
                        .text_color(hsla(colors.text.tertiary))
                        .child(SharedString::from(exchange_count(exchange))),
                )
                .child(
                    div().ml(r(theme.space.s12)).flex_none().child(
                        Link::new(format!("exchange.{id}.open"), "View thread")
                            .on_press(move |window, cx| open(open_id.clone(), window, cx)),
                    ),
                ),
        )
        .child(
            div()
                .flex()
                .gap(r(theme.space.s10))
                .type_style(&theme.typography.desktop.small)
                .text_color(hsla(colors.text.primary))
                .child(from_avatar)
                .child(div().min_w_0().child(SharedString::from(body.to_owned()))),
        )
        .when_some(answering, |card, (text, spinner)| {
            card.child(
                div()
                    .flex()
                    .items_center()
                    .gap(r(theme.space.s10))
                    .type_style(&theme.typography.desktop.small)
                    .text_color(hsla(colors.text.secondary))
                    .child(to_avatar)
                    .child(
                        div()
                            .semantic(format!("exchange.{id}.answering"), Role::Status)
                            .aria_label(SharedString::from(text.clone()))
                            .min_w_0()
                            .flex()
                            .items_center()
                            .gap(r(theme.space.s6))
                            .child(spinner)
                            // One line, shortened with an ellipsis where it must be: never a letter a line.
                            .child(div().min_w_0().truncate().child(text)),
                    ),
            )
        })
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_room_answer_opens_its_room_or_everyone() {
        let growth = RoomHandoffData {
            room_message_id: "m1".into(),
            room_id: Some("r 1".into()),
        };
        assert_eq!(answer_room(&growth), "r 1");
        let old = RoomHandoffData {
            room_message_id: "m1".into(),
            room_id: None,
        };
        assert_eq!(answer_room(&old), "team");
    }

    #[test]
    fn the_light_passes_once_every_two_seconds() {
        assert_eq!(band(0.), Some(-SWEEP_REACH), "from before the line");
        assert_eq!(band(0.5), Some(0.5), "its middle half way");
        assert_eq!(band(1.5), None, "it rests");
        assert_eq!(band(2.5), Some(0.5), "and passes again");
    }

    #[test]
    fn steps_show_their_tool() {
        assert_eq!(tool_icon("Read"), "file-text");
        assert_eq!(tool_icon("MultiEdit"), "file-pen");
        assert_eq!(tool_icon("Bash"), "terminal");
        assert_eq!(tool_icon("command_execution"), "terminal");
        assert_eq!(tool_icon("Grep"), "search");
        assert_eq!(tool_icon("WebFetch"), "globe");
        assert_eq!(tool_icon("mcp__tjommie__message_bot"), "workflow");
    }

    #[test]
    fn an_exchange_counts_its_messages_until_it_has_an_answer() {
        let card = |status, messages| ExchangeHandoffData {
            exchange_id: "x1".into(),
            from_bot_id: "a".into(),
            to_bot_id: "b".into(),
            messages,
            status,
        };
        assert_eq!(
            exchange_count(&card(ExchangeStatus::Waiting, 1)),
            "Waiting for a reply"
        );
        assert_eq!(exchange_count(&card(ExchangeStatus::Failed, 1)), "No reply");
        assert_eq!(
            exchange_count(&card(ExchangeStatus::Replied, 1)),
            "1 message"
        );
        assert_eq!(
            exchange_count(&card(ExchangeStatus::Replied, 2)),
            "2 messages"
        );
    }

    use desktop_host::device_settings::Density;
    use gpui::{TestAppContext, VisualTestContext, px, size};
    use serde_json::json;

    use crate::model::state::{Connection, OfflineReason};
    use crate::model::testing::FakeRpc;
    use crate::ui::chat::tests::{chat, message, open_steps, with};
    use crate::ui::shell::Chrome;
    use crate::ui::shell::route::Route;
    use crate::ui::store;
    use crate::ui::style::Appearance;
    use crate::ui::testing::{app, click, draw, next_frame, node, text};
    use protocol::model::{Message, MessageKind, MessageStatus};

    fn tool_activity_message() -> protocol::model::Message {
        with(
            MessageKind::Activity,
            json!({
                "items": [
                    { "id": "t1", "name": "Read", "summary": "Read file", "status": "done" },
                    { "id": "t2", "name": "Bash", "summary": "Run cargo", "status": "done" },
                ]
            }),
            message("m1", "b1", "", 1),
        )
    }

    #[gpui::test]
    fn windows_tool_rows_geometry_unchanged(cx: &mut TestAppContext) {
        cx.update(|cx| {
            cx.set_global(Chrome::Windows);
            cx.set_global(Appearance::default());
        });
        let (cx, _) = app(
            cx,
            Route::Chat("b1".into()),
            chat(vec![tool_activity_message()], false),
            FakeRpc::new(),
        );
        cx.simulate_resize(size(px(1000.), px(600.)));
        draw(cx);
        open_steps(cx);

        let t1 = node("tools.m1.t1").expect("step t1");
        let t2 = node("tools.m1.t2").expect("step t2");
        let tools = node("tools.m1").expect("tools container");

        // Tool row height on Windows is 28.0
        assert_eq!(t1.bounds.height, 28.0);
        assert_eq!(t2.bounds.height, 28.0);

        // Gap between steps is 0.0
        let gap = t2.bounds.y - (t1.bounds.y + t1.bounds.height);
        assert_eq!(gap, 0.0);

        // Block inset top and bottom is 0.0
        let inset_top = t1.bounds.y - tools.bounds.y;
        assert_eq!(inset_top, 0.0);
        assert_eq!(tools.bounds.height, 56.0);
    }

    #[gpui::test]
    fn mac_tool_rows_comfortable(cx: &mut TestAppContext) {
        cx.update(|cx| {
            cx.set_global(Chrome::Mac);
            cx.set_global(Appearance {
                density: Density::Comfortable,
                ..Default::default()
            });
        });
        let (cx, _) = app(
            cx,
            Route::Chat("b1".into()),
            chat(vec![tool_activity_message()], false),
            FakeRpc::new(),
        );
        cx.simulate_resize(size(px(1000.), px(600.)));
        draw(cx);
        open_steps(cx);

        let t1 = node("tools.m1.t1").expect("step t1");
        let t2 = node("tools.m1.t2").expect("step t2");
        let tools = node("tools.m1").expect("tools container");

        // Tool row height on Mac Comfortable is 32.0
        assert_eq!(t1.bounds.height, 32.0);
        assert_eq!(t2.bounds.height, 32.0);

        // Gap between steps is 4.0
        let gap = t2.bounds.y - (t1.bounds.y + t1.bounds.height);
        assert!(
            (gap - 4.0).abs() <= 0.5,
            "Mac comfortable tool row gap: {gap}"
        );

        // Block inset top is 4.0, total container height is 2 * 32 + 4 + 2 * 4 = 76.0
        let inset_top = t1.bounds.y - tools.bounds.y;
        assert!(
            (inset_top - 4.0).abs() <= 0.5,
            "Mac comfortable tool inset: {inset_top}"
        );
        assert!(
            (tools.bounds.height - 76.0).abs() <= 1.0,
            "Mac comfortable tools height: {}",
            tools.bounds.height
        );
    }

    #[gpui::test]
    fn mac_tool_rows_compact(cx: &mut TestAppContext) {
        cx.update(|cx| {
            cx.set_global(Chrome::Mac);
            cx.set_global(Appearance {
                density: Density::Compact,
                ..Default::default()
            });
        });
        let (cx, _) = app(
            cx,
            Route::Chat("b1".into()),
            chat(vec![tool_activity_message()], false),
            FakeRpc::new(),
        );
        cx.simulate_resize(size(px(1000.), px(600.)));
        draw(cx);
        open_steps(cx);

        let t1 = node("tools.m1.t1").expect("step t1");
        let t2 = node("tools.m1.t2").expect("step t2");
        let tools = node("tools.m1").expect("tools container");

        // Tool row height on Mac Compact is 28.0
        assert_eq!(t1.bounds.height, 28.0);
        assert_eq!(t2.bounds.height, 28.0);

        // Gap between steps is 2.0
        let gap = t2.bounds.y - (t1.bounds.y + t1.bounds.height);
        assert!((gap - 2.0).abs() <= 0.5, "Mac compact tool row gap: {gap}");

        // Block inset top is 2.0, total container height is 2 * 28 + 2 + 2 * 2 = 62.0
        let inset_top = t1.bounds.y - tools.bounds.y;
        assert!(
            (inset_top - 2.0).abs() <= 0.5,
            "Mac compact tool inset: {inset_top}"
        );
        assert!(
            (tools.bounds.height - 62.0).abs() <= 1.0,
            "Mac compact tools height: {}",
            tools.bounds.height
        );
    }

    /// Message `m1` with a step per `(summary, status)`, named t1, t2 and so on.
    fn activity(status: MessageStatus, steps: &[(&str, &str)]) -> Message {
        let items: Vec<_> = steps
            .iter()
            .enumerate()
            .map(|(n, (summary, status))| {
                json!({ "id": format!("t{}", n + 1), "name": "Read", "summary": summary, "status": status })
            })
            .collect();
        let mut activity = with(
            MessageKind::Activity,
            json!({ "items": items }),
            message("m1", "b1", "", 1),
        );
        activity.status = status;
        activity
    }

    /// Forge's chat with `activity` in it, in a window in front.
    fn shown(cx: &mut TestAppContext, activity: Message) -> &mut VisualTestContext {
        let (cx, _) = app(
            cx,
            Route::Chat("b1".into()),
            chat(vec![activity], false),
            FakeRpc::new(),
        );
        cx.update(|window, cx| {
            window.activate_window();
            crate::motion::clock::fixed_step(1. / 60., cx);
        });
        draw(cx);
        cx
    }

    fn becomes(cx: &mut VisualTestContext, activity: Message) {
        cx.update(|_, cx| {
            store::update(cx, |state| {
                if let Some(chat) = state.conversations.get_mut("b1") {
                    chat.messages = vec![activity];
                }
                true
            })
        });
        draw(cx);
    }

    /// The frames until nothing moves.
    fn settle(cx: &mut VisualTestContext) -> usize {
        let mut frames = 0;
        while next_frame(cx) {
            frames += 1;
            assert!(frames < 120, "it comes to rest");
        }
        frames
    }

    #[gpui::test]
    fn the_line_says_the_newest_running_step_until_it_ends(cx: &mut TestAppContext) {
        use MessageStatus::Streaming;
        let cx = shown(
            cx,
            activity(
                Streaming,
                &[
                    ("Read the schema", "running"),
                    ("Run cargo", "running"),
                    ("List files", "done"),
                ],
            ),
        );
        assert_eq!(text("tools.m1.line"), "Run cargo, Running");
        assert!(node("tools.m1.t1").is_none(), "the list starts closed");
        assert!(next_frame(cx), "the sweep moves");

        becomes(
            cx,
            activity(
                Streaming,
                &[
                    ("Read the schema", "running"),
                    ("Run cargo", "done"),
                    ("List files", "done"),
                ],
            ),
        );
        assert_eq!(text("tools.m1.line"), "Read the schema, Running");

        becomes(
            cx,
            activity(
                Streaming,
                &[
                    ("Read the schema", "done"),
                    ("Run cargo", "done"),
                    ("List files", "done"),
                ],
            ),
        );
        assert_eq!(text("tools.m1.line"), "3 steps");
        assert!(settle(cx) <= 1, "no step runs: the sweep has stopped");
    }

    #[gpui::test]
    fn the_line_counts_the_steps_and_the_failed_ones(cx: &mut TestAppContext) {
        use MessageStatus::Done;
        let cx = shown(cx, activity(Done, &[("Read the schema", "done")]));
        assert_eq!(text("tools.m1.line"), "1 step");
        let steps = [("Read", "done"), ("Edit", "failed"), ("Run", "done")];
        becomes(cx, activity(Done, &steps));
        assert_eq!(text("tools.m1.line"), "3 steps, 1 failed");
    }

    /// The daemon ends a stopped turn's steps itself; should one still say it runs, the message's own status decides.
    #[gpui::test]
    fn a_stopped_turn_shows_no_running_step(cx: &mut TestAppContext) {
        let steps = [("Read the schema", "done"), ("Run cargo", "running")];
        let cx = shown(cx, activity(MessageStatus::Interrupted, &steps));
        open_steps(cx);
        for status in [
            MessageStatus::Interrupted,
            MessageStatus::Failed,
            MessageStatus::Done,
        ] {
            becomes(cx, activity(status, &steps));
            assert_eq!(text("tools.m1.line"), "2 steps, 1 failed");
            assert_eq!(text("tools.m1.t2"), "Run cargo, Failed");
            assert_eq!(settle(cx), 0, "nothing moves");
        }
    }

    #[gpui::test]
    fn a_click_opens_the_list_on_a_spring_and_closes_it(cx: &mut TestAppContext) {
        let cx = shown(cx, tool_activity_message());
        assert!(node("tools.m1").is_none(), "closed");
        click(cx, "tools.m1.line");
        assert!(settle(cx) > 3, "it opens over some frames");
        assert_eq!(text("tools.m1.t1"), "Read file, Done");
        assert_eq!(text("tools.m1.t2"), "Run cargo, Done");
        click(cx, "tools.m1.line");
        assert!(settle(cx) > 3, "it closes over some frames");
        assert!(node("tools.m1").is_none(), "closed again");
    }

    #[gpui::test]
    fn a_key_opens_the_list_at_once(cx: &mut TestAppContext) {
        let cx = shown(cx, tool_activity_message());
        open_steps(cx);
        assert!(node("tools.m1.t2").is_some());
        assert_eq!(settle(cx), 0, "no frames in between");
        cx.simulate_keystrokes("space");
        draw(cx);
        assert!(node("tools.m1").is_none(), "Space closes it");
    }

    #[gpui::test]
    fn under_reduced_motion_nothing_sweeps_and_the_list_opens_at_once(cx: &mut TestAppContext) {
        let steps = [("Run cargo", "running")];
        let cx = shown(cx, activity(MessageStatus::Streaming, &steps));
        cx.update(|_, cx| crate::motion::reduced::set_for_test(true, cx));
        settle(cx);
        becomes(cx, activity(MessageStatus::Streaming, &steps));
        assert_eq!(text("tools.m1.line"), "Run cargo, Running");
        assert_eq!(settle(cx), 0, "no sweep");
        click(cx, "tools.m1.line");
        assert!(node("tools.m1.t1").is_some());
        assert_eq!(settle(cx), 0, "no frames in between");
    }

    /// With the link down no event can end the message, so its running step rests until the app is connected again.
    #[gpui::test]
    fn away_from_the_daemon_a_running_step_rests(cx: &mut TestAppContext) {
        let steps = [("Read the schema", "done"), ("Run cargo", "running")];
        let cx = shown(cx, activity(MessageStatus::Streaming, &steps));
        let connection = |cx: &mut VisualTestContext, to: Connection| {
            cx.update(|_, cx| {
                store::update(cx, |state| {
                    state.connection = to;
                    true
                })
            });
            draw(cx);
        };
        let offline = Connection::Offline {
            reason: OfflineReason::HostOffline,
        };
        for away in [Connection::Reconnecting, offline] {
            connection(cx, away.clone());
            assert_eq!(text("tools.m1.line"), "Run cargo", "{away:?}");
            settle(cx);
            open_steps(cx);
            assert_eq!(text("tools.m1.t2"), "Run cargo", "{away:?}");
            assert_eq!(settle(cx), 0, "nothing moves: {away:?}");

            connection(cx, Connection::Ready);
            assert_eq!(text("tools.m1.line"), "Run cargo, Running");
            assert_eq!(text("tools.m1.t2"), "Run cargo, Running");
            assert!(next_frame(cx), "it moves again");
            cx.simulate_keystrokes("space");
            draw(cx);
            assert!(node("tools.m1").is_none(), "closed for the next round");
            assert!(next_frame(cx), "the line alone moves");
        }
    }
}
