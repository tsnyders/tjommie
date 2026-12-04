//! A conversation's thread (Phase 3 plan T4.1; `message-list.tsx`): its messages with their time labels, in a
//! virtualized GPUI `list()` anchored to the bottom (variable heights measured lazily, 400 px overdraw). A short thread
//! sits by the composer. The thread follows the newest message while you are at the bottom, and your own new message
//! always brings it there. An older page lands above what you are reading, which stays where it was.
//!
//! The list measures what it draws each frame, so a message that grows while it streams needs nothing here. The rows
//! are rebuilt only when the conversation's shape changes (a message added or dropped, an older page, the newest one
//! ending, a new day); the list is then told which rows were replaced.
//!
//! In Kiln on a Mac (plan 0.7.LG1) the rows fade out under the header, and a round floating button shows while you are
//! scrolled up from the newest message: pressing it brings the thread back there, following again.

use std::cell::Cell;
use std::rc::Rc;

use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, App, FollowMode, InteractiveElement as _, IntoElement, ListAlignment, ListState,
    ParentElement as _, Role, SharedString, StatefulInteractiveElement as _, Styled as _, Window,
    canvas, div, list, px,
};
use jiff::Zoned;
use jiff::civil::Date;
use protocol::model::{Message, MessageKind, MessageStatus};

use super::message_view::{self, MessageContext, shown};
use super::notices;
use crate::model::timeline::{TimelineItem, timeline};
use crate::semantic::SemanticExt as _;
use crate::ui::primitives::button::{IconButton, IconVariant};
use crate::ui::primitives::liquid;
use crate::ui::store;
use crate::ui::style::{Spacing, palette, r, spacing};

/// SPIKE (`mac/glass-spike`): the key of Apple's glass over the scroll-to-newest button.
const NEWEST_GLASS: &str = "thread.newest";
/// The floating button's distance from the thread's bottom edge (design/macos/liquid: 14 pt).
const NEWEST_BOTTOM: f32 = 14.;

/// Whether `list` is scrolled up from its newest row: it has stopped following its end, and its top is a row, not the
/// end. (A thread too short to scroll, and one scrolled back down, are at their end.) Right before a frame is laid out
/// and after it, except in the frame that brings a list back to within a pixel of its end: `settles` covers that one.
fn scrolled_up(list: &ListState) -> bool {
    !list.is_following_tail() && list.logical_scroll_top().item_ix < list.item_count()
}

/// How much the list draws beyond what shows (spike criterion 1).
const OVERDRAW: f32 = 400.;

/// One row of the thread.
#[derive(Debug, Clone, PartialEq)]
pub enum Row {
    Stamp {
        key: SharedString,
        label: SharedString,
    },
    /// A message, by its place in the conversation. `starts_turn`: its meta line shows. `routine`: a routine label
    /// grouped with the run row that follows it.
    Message {
        index: usize,
        id: SharedString,
        starts_turn: bool,
        routine: bool,
    },
}

impl Row {
    fn key(&self) -> &SharedString {
        match self {
            Row::Stamp { key, .. } => key,
            Row::Message { id, .. } => id,
        }
    }
}

/// What the rows are built from: any change to it rebuilds them.
#[derive(Debug, Clone, PartialEq)]
struct Shape {
    len: usize,
    first: Option<String>,
    last: Option<String>,
    last_status: Option<MessageStatus>,
    last_blank: bool,
    today: Date,
}

impl Shape {
    fn of(messages: &[Message], now: &Zoned) -> Shape {
        let last = messages.last();
        Shape {
            len: messages.len(),
            first: messages.first().map(|message| message.id.clone()),
            last: last.map(|message| message.id.clone()),
            last_status: last.map(|message| message.status),
            last_blank: last.is_some_and(|message| message.body.trim().is_empty()),
            today: now.date(),
        }
    }
}

/// The rows for `messages`: a time label before each group, and each shown message, marked when it starts a turn (the
/// first after a label, or another author than the message before).
pub fn rows(messages: &[Message], now: &Zoned) -> Vec<Row> {
    let shown: Vec<(usize, &Message)> = messages
        .iter()
        .enumerate()
        .filter(|(_, message)| shown(message))
        .collect();
    // The timeline reads only ids and times, so it gets light copies.
    let light: Vec<Message> = shown
        .iter()
        .map(|(_, message)| Message {
            id: message.id.clone(),
            conversation_id: String::new(),
            author: String::new(),
            kind: message.kind,
            body: String::new(),
            data: None,
            status: message.status,
            created_at: message.created_at.clone(),
        })
        .collect();
    let mut places = shown.iter();
    let mut previous: Option<&str> = None;
    let mut rows = Vec::with_capacity(light.len() + 8);
    for item in timeline(&light, now) {
        match item {
            TimelineItem::Stamp { key, label } => {
                rows.push(Row::Stamp {
                    key: key.into(),
                    label: label.into(),
                });
                previous = None;
            }
            TimelineItem::Message { .. } => {
                let Some((index, message)) = places.next() else {
                    break;
                };
                let author = message.author.as_str();
                rows.push(Row::Message {
                    index: *index,
                    id: message.id.clone().into(),
                    starts_turn: previous != Some(author),
                    routine: message.kind == MessageKind::Routine,
                });
                previous = Some(author);
            }
        }
    }
    rows
}

/// Vertical gap above `row` in the thread, given the row before it (or `None` for row 0).
pub fn gap_above(prev: Option<&Row>, row: &Row, spacing: &Spacing) -> f32 {
    let Some(prev) = prev else {
        return spacing.thread_top;
    };
    match row {
        Row::Stamp { .. } => spacing.turn_gap,
        Row::Message { routine: true, .. } => spacing.routine_above_gap,
        Row::Message { starts_turn, .. } => match prev {
            Row::Message { routine: true, .. } => spacing.routine_to_run_gap,
            Row::Stamp { .. } => spacing.turn_gap,
            Row::Message { .. } if *starts_turn => spacing.turn_gap,
            Row::Message { .. } => spacing.row_gap,
        },
    }
}

pub struct Thread {
    conversation_id: SharedString,
    list: ListState,
    rows: Rc<Vec<Row>>,
    shape: Option<Shape>,
    /// The newest shown message, to see your own new one arrive.
    newest: Option<SharedString>,
    /// Whether the last frame drew the oldest row (the list draws only what shows and its overdraw); cleared when an
    /// older row takes its place.
    top_drawn: Rc<Cell<bool>>,
}

impl Thread {
    pub fn new(conversation_id: SharedString) -> Self {
        let list = ListState::new(0, ListAlignment::Bottom, px(OVERDRAW));
        list.set_follow_mode(FollowMode::Tail);
        Thread {
            conversation_id,
            list,
            rows: Rc::default(),
            shape: None,
            newest: None,
            top_drawn: Rc::default(),
        }
    }

    pub fn rows(&self) -> &[Row] {
        &self.rows
    }

    /// Brings the rows up to date with `messages`.
    pub fn sync(&mut self, messages: &[Message], now: &Zoned) {
        let shape = Shape::of(messages, now);
        if self.shape.as_ref() == Some(&shape) {
            return;
        }
        self.shape = Some(shape);
        let next = rows(messages, now);
        let old = &self.rows;
        let same = |pair: (&Row, &Row)| pair.0.key() == pair.1.key();
        let prefix = old
            .iter()
            .zip(next.iter())
            .take_while(|pair| same(*pair))
            .count();
        let most = old.len().min(next.len()) - prefix;
        let suffix = old
            .iter()
            .rev()
            .zip(next.iter().rev())
            .take(most)
            .take_while(|pair| same(*pair))
            .count();
        if prefix + suffix < old.len().max(next.len()) {
            self.list
                .splice(prefix..old.len() - suffix, next.len() - prefix - suffix);
        }
        // A new oldest row (an older page landed above): the last frame drew the one before it, so the top is in reach
        // again only once this one is drawn, not on the strength of the last frame (M4 review A1).
        if prefix == 0 {
            self.top_drawn.set(false);
        }
        let newest = messages.iter().rev().find(|message| shown(message));
        let newest_id = newest.map(|message| SharedString::from(message.id.clone()));
        // Your own message always comes into view, even when you had scrolled up.
        if newest.is_some_and(|message| message.author == "you")
            && self.newest.is_some()
            && newest_id != self.newest
        {
            self.list.set_follow_mode(FollowMode::Tail);
        }
        self.newest = newest_id;
        self.rows = Rc::new(next);
    }

    /// Whether the last frame drew the oldest row, so the top is within the overdraw: time to load the page before
    /// it. (The list's own geometry can't say: while it follows the newest message it has no bounds above it.)
    pub fn top_in_reach(&self) -> bool {
        !self.rows.is_empty() && self.top_drawn.get()
    }

    pub fn render(&self, context: MessageContext, cx: &App) -> AnyElement {
        let rows = Rc::clone(&self.rows);
        let conversation = self.conversation_id.clone();
        let top_drawn = Rc::clone(&self.top_drawn);
        top_drawn.set(false);
        let spacing = spacing(cx);
        let (side, bottom) = (spacing.thread_side, spacing.thread_bottom);
        let list = list(
            self.list.clone(),
            move |ix, window: &mut Window, cx: &mut App| {
                if ix == 0 {
                    top_drawn.set(true);
                }
                let content = match rows.get(ix) {
                    Some(Row::Stamp { label, .. }) => notices::stamp(label, cx),
                    Some(Row::Message {
                        index, starts_turn, ..
                    }) => {
                        // The state's pointer, so the row borrows its message (M4 review A8).
                        let state = store::snapshot(cx);
                        let message = state
                            .conversations
                            .get(conversation.as_ref())
                            .and_then(|conversation| conversation.messages.get(*index));
                        match message {
                            Some(message) => {
                                message_view::row(message, *starts_turn, &context, window, cx)
                            }
                            None => div().into_any_element(),
                        }
                    }
                    None => div().into_any_element(),
                };
                let prev = ix.checked_sub(1).and_then(|prev| rows.get(prev));
                let gap = rows
                    .get(ix)
                    .map_or(spacing.row_gap, |row| gap_above(prev, row, &spacing));
                let last = ix + 1 == rows.len();
                div()
                    .w_full()
                    .px(r(side))
                    .pt(r(gap))
                    .when_last(last, r(bottom))
                    .child(content)
                    .into_any_element()
            },
        )
        .size_full();
        let thread = div()
            .semantic("chat.thread", Role::Log)
            .aria_label("Messages")
            .flex_1()
            .min_h_0()
            .w_full()
            .overflow_hidden()
            .child(list);
        // Only Kiln on a Mac has the fade and the floating button; every other theme, and Windows, has the list alone.
        // SPIKE (`mac/glass-spike`): with AppKit's materials the button is Apple's own glass and there is no drawn fade.
        // The button then draws nothing (its chevron would be blurred under the glass) but takes the click and the keys.
        let native = crate::ui::style::native_glass(cx);
        if crate::ui::style::liquid(cx).is_none() && !native {
            return thread.into_any_element();
        }
        let up = scrolled_up(&self.list);
        if native && !up {
            crate::ui::glass::hide(NEWEST_GLASS, cx);
        }
        let newest = up.then(|| {
            let list = self.list.clone();
            let field = format!("composer.{}.field", self.conversation_id);
            div()
                .absolute()
                .right(r(side))
                .bottom(r(NEWEST_BOTTOM))
                .child(
                    div().when(native, |button| button.opacity(0.)).child(
                        IconButton::new(
                            "chat.thread.newest",
                            "chevron-down",
                            "Scroll to the newest message",
                        )
                        .variant(IconVariant::Float)
                        .on_press(move |window, cx| {
                            // Following again puts the thread at its end. The button goes, so the keys go to the field.
                            list.set_follow_mode(FollowMode::Tail);
                            let _ = crate::ui::primitives::focus_by_id(&field, window, cx);
                            window.refresh();
                        }),
                    ),
                )
                .when(native, |button| {
                    button.child(crate::ui::glass::capsule(
                        NEWEST_GLASS,
                        vec![("chevron.down", false)],
                    ))
                })
        });
        if native {
            return thread
                .relative()
                .children(newest)
                .child(settles(self.list.clone(), up))
                .into_any_element();
        }
        thread
            .relative()
            .child(
                liquid::fade(palette(cx).surface.paper)
                    .debug_selector(|| "chat.thread.fade".to_owned()),
            )
            .children(newest)
            .child(settles(self.list.clone(), up))
            .into_any_element()
    }
}

/// Draws nothing. Once the list is laid out for this frame it knows whether it is back at its end, which `drawn_up`
/// (what this frame showed) could only guess: if they differ, the next frame draws the thread again.
fn settles(list: ListState, drawn_up: bool) -> impl IntoElement {
    canvas(
        |_, _, _| (),
        move |_, (), window, _| {
            if scrolled_up(&list) != drawn_up {
                window.request_animation_frame();
            }
        },
    )
    .absolute()
    .size_0()
}

trait LastPad: gpui::Styled + Sized {
    /// The thread's bottom padding, under its last row.
    fn when_last(self, last: bool, pad: gpui::Rems) -> Self {
        if last { self.pb(pad) } else { self }
    }
}

impl<E: gpui::Styled> LastPad for E {}

#[cfg(test)]
mod tests {
    use super::*;
    use desktop_host::device_settings::Density;
    use gpui::TestAppContext;
    use protocol::model::{BotState, RoutineLabelData, RoutineRunStatus};

    use crate::model::state::{Conversation, ConversationStatus};
    use crate::model::testing::FakeRpc;
    use crate::ui::shell::Chrome;
    use crate::ui::shell::route::Route;
    use crate::ui::style::Appearance;
    use crate::ui::testing::{app, bot, node, state};

    fn message(id: &str, author: &str, at: &str) -> Message {
        Message {
            id: id.into(),
            conversation_id: "b1".into(),
            author: author.into(),
            kind: MessageKind::Text,
            body: "Hello".into(),
            data: None,
            status: MessageStatus::Done,
            created_at: at.into(),
        }
    }

    fn keys(rows: &[Row]) -> Vec<String> {
        rows.iter()
            .map(|row| match row {
                Row::Stamp { .. } => "stamp".into(),
                Row::Message {
                    id, starts_turn, ..
                } => format!("{id}{}", if *starts_turn { "*" } else { "" }),
            })
            .collect()
    }

    #[test]
    fn a_turn_starts_after_a_label_or_with_another_author() {
        let now = Zoned::now();
        let messages = [
            message("m1", "you", "2026-09-27T07:14:00.000Z"),
            message("m2", "b1", "2026-09-27T07:14:30.000Z"),
            message("m3", "b1", "2026-09-27T07:15:00.000Z"),
            message("m4", "you", "2026-09-27T07:16:00.000Z"),
            // Fifteen minutes later: a new label, and a new turn even for the same author.
            message("m5", "you", "2026-09-27T07:31:00.000Z"),
        ];
        assert_eq!(
            keys(&rows(&messages, &now)),
            ["stamp", "m1*", "m2*", "m3", "m4*", "stamp", "m5*"]
        );
    }

    #[test]
    fn rows_keep_their_place_in_the_conversation() {
        let now = Zoned::now();
        let mut blank = message("m2", "b1", "2026-09-27T07:14:30.000Z");
        blank.body = "  ".into();
        let messages = [
            message("m1", "you", "2026-09-27T07:14:00.000Z"),
            blank,
            message("m3", "b1", "2026-09-27T07:15:00.000Z"),
        ];
        let places: Vec<usize> = rows(&messages, &now)
            .iter()
            .filter_map(|row| match row {
                Row::Message { index, .. } => Some(*index),
                Row::Stamp { .. } => None,
            })
            .collect();
        assert_eq!(
            places,
            [0, 2],
            "a blank reply has no row, and the rest keep their index"
        );
    }

    #[test]
    fn gap_above_follows_turn_stamp_and_routine_grouping() {
        let stamp = Row::Stamp {
            key: "s1".into(),
            label: "Today 8:00 AM".into(),
        };
        let turn_start = Row::Message {
            index: 0,
            id: "m0".into(),
            starts_turn: true,
            routine: false,
        };
        let same_turn = Row::Message {
            index: 1,
            id: "m1".into(),
            starts_turn: false,
            routine: false,
        };
        let routine_row = Row::Message {
            index: 2,
            id: "m2".into(),
            starts_turn: false,
            routine: true,
        };

        for (label, s) in [
            ("win", Spacing::windows(false)),
            ("mac_comf", Spacing::mac(false)),
            ("mac_comp", Spacing::mac(true)),
        ] {
            assert_eq!(gap_above(None, &stamp, &s), s.thread_top, "{label} row 0");
            assert_eq!(
                gap_above(Some(&stamp), &turn_start, &s),
                s.turn_gap,
                "{label} after stamp"
            );
            assert_eq!(
                gap_above(Some(&turn_start), &same_turn, &s),
                s.row_gap,
                "{label} same turn"
            );
            assert_eq!(
                gap_above(Some(&same_turn), &turn_start, &s),
                s.turn_gap,
                "{label} new turn"
            );
            assert_eq!(
                gap_above(Some(&same_turn), &routine_row, &s),
                s.routine_above_gap,
                "{label} above routine"
            );
            assert_eq!(
                gap_above(Some(&routine_row), &same_turn, &s),
                s.routine_to_run_gap,
                "{label} routine to run"
            );
            assert_eq!(
                gap_above(Some(&same_turn), &stamp, &s),
                s.turn_gap,
                "{label} before stamp"
            );
        }
    }

    #[test]
    fn rows_mark_routine_labels_for_grouping() {
        let now = Zoned::now();
        let mut routine = message("m2", "b1", "2026-09-27T07:14:30.000Z");
        routine.kind = MessageKind::Routine;
        let messages = [
            message("m1", "b1", "2026-09-27T07:14:00.000Z"),
            routine,
            message("m3", "b1", "2026-09-27T07:14:40.000Z"),
        ];
        let built = rows(&messages, &now);
        assert!(matches!(built[1], Row::Message { routine: false, .. }));
        assert!(matches!(built[2], Row::Message { routine: true, .. }));
        assert!(matches!(built[3], Row::Message { routine: false, .. }));
    }

    struct ThreadMetrics {
        side: f32,
        bottom: f32,
        same_turn: f32,
        routine_above: f32,
        routine_to_run: f32,
        stamp_top: f32,
        header_bottom: f32,
    }

    fn measure_thread(cx: &mut TestAppContext, chrome: Chrome, density: Density) -> ThreadMetrics {
        cx.update(|cx| {
            cx.set_global(chrome);
            cx.set_global(Appearance {
                density,
                ..Default::default()
            });
        });
        let mut routine = message("m3", "b1", "2026-11-15T08:03:00.000Z");
        routine.kind = MessageKind::Routine;
        routine.body = "Routine: Log check".into();
        routine.data = serde_json::to_value(RoutineLabelData {
            routine_id: "r1".into(),
            run_id: "u1".into(),
            status: RoutineRunStatus::Done,
            note: None,
        })
        .ok()
        .and_then(|value| value.as_object().cloned());
        let messages = vec![
            message("m0", "you", "2026-11-15T08:00:00.000Z"),
            message("m1", "b1", "2026-11-15T08:01:00.000Z"),
            message("m2", "b1", "2026-11-15T08:02:00.000Z"),
            routine,
            message("m4", "b1", "2026-11-15T08:03:10.000Z"),
        ];
        let mut s = state(vec![bot("b1", "Forge", BotState::Idle)], vec![], vec![]);
        s.conversations.insert(
            "b1".into(),
            Conversation {
                status: ConversationStatus::Ready,
                messages,
                has_more: false,
                pending: Vec::new(),
            },
        );
        let (cx, _) = app(cx, Route::Chat("b1".into()), s, FakeRpc::new());
        let thread = node("chat.thread").expect("chat thread").bounds;
        let m1 = node("prose.m1").expect("m1 prose").bounds;
        let m2 = node("prose.m2").expect("m2 prose").bounds;
        let m3 = node("routine.m3").expect("m3 routine").bounds;
        let m4 = node("prose.m4").expect("m4 prose").bounds;
        let stamp_top = f32::from(cx.debug_bounds("chat.stamp").expect("first stamp").origin.y);
        ThreadMetrics {
            side: m1.x - thread.x,
            bottom: (thread.y + thread.height) - (m4.y + m4.height),
            same_turn: m2.y - (m1.y + m1.height),
            routine_above: m3.y - (m2.y + m2.height),
            routine_to_run: m4.y - (m3.y + m3.height),
            stamp_top,
            header_bottom: thread.y,
        }
    }

    #[gpui::test]
    fn windows_thread_keeps_070_spacing(cx: &mut TestAppContext) {
        let m = measure_thread(cx, Chrome::Windows, Density::Comfortable);
        assert!((m.side - 28.).abs() < 0.5, "Windows side: {}", m.side);
        assert!((m.bottom - 12.).abs() < 0.5, "Windows bottom: {}", m.bottom);
        assert!(
            (m.same_turn - 10.).abs() < 0.5,
            "Windows row_gap: {}",
            m.same_turn
        );
        assert!(
            (m.routine_above - 10.).abs() < 0.5,
            "Windows routine_above: {}",
            m.routine_above
        );
        assert!(
            (m.routine_to_run - 10.).abs() < 0.5,
            "Windows routine_to_run: {}",
            m.routine_to_run
        );
        assert!(
            m.stamp_top >= m.header_bottom,
            "stamp {} >= header {}",
            m.stamp_top,
            m.header_bottom
        );
    }

    #[gpui::test]
    fn mac_comfortable_thread_matches_spacing_spec(cx: &mut TestAppContext) {
        let m = measure_thread(cx, Chrome::Mac, Density::Comfortable);
        assert!((m.side - 32.).abs() < 0.5, "Mac Comf side: {}", m.side);
        assert!(
            (m.bottom - 20.).abs() < 0.5,
            "Mac Comf bottom: {}",
            m.bottom
        );
        assert!(
            (m.same_turn - 12.).abs() < 0.5,
            "Mac Comf row_gap: {}",
            m.same_turn
        );
        assert!(
            (m.routine_above - 22.).abs() < 0.5,
            "Mac Comf routine_above: {}",
            m.routine_above
        );
        assert!(
            (m.routine_to_run - 12.).abs() < 0.5,
            "Mac Comf routine_to_run: {}",
            m.routine_to_run
        );
        assert!(
            m.stamp_top >= m.header_bottom,
            "stamp {} >= header {}",
            m.stamp_top,
            m.header_bottom
        );
    }

    #[gpui::test]
    fn mac_compact_thread_matches_spacing_spec(cx: &mut TestAppContext) {
        let m = measure_thread(cx, Chrome::Mac, Density::Compact);
        assert!((m.side - 24.).abs() < 0.5, "Mac Comp side: {}", m.side);
        assert!(
            (m.bottom - 12.).abs() < 0.5,
            "Mac Comp bottom: {}",
            m.bottom
        );
        assert!(
            (m.same_turn - 8.).abs() < 0.5,
            "Mac Comp row_gap: {}",
            m.same_turn
        );
        assert!(
            (m.routine_above - 14.).abs() < 0.5,
            "Mac Comp routine_above: {}",
            m.routine_above
        );
        assert!(
            (m.routine_to_run - 8.).abs() < 0.5,
            "Mac Comp routine_to_run: {}",
            m.routine_to_run
        );
        assert!(
            m.stamp_top >= m.header_bottom,
            "stamp {} >= header {}",
            m.stamp_top,
            m.header_bottom
        );
    }

    /// Forge's chat with `count` messages, yours and Forge's in turn, a minute apart: "m0" the oldest.
    fn chat_of(count: usize) -> crate::model::state::AppState {
        let messages = (0..count)
            .map(|n| {
                let author = if n % 2 == 0 { "you" } else { "b1" };
                let at = format!("2026-11-15T{:02}:{:02}:00.000Z", 8 + n / 60, n % 60);
                message(&format!("m{n}"), author, &at)
            })
            .collect();
        let mut s = state(vec![bot("b1", "Forge", BotState::Idle)], vec![], vec![]);
        s.conversations.insert(
            "b1".into(),
            Conversation {
                status: ConversationStatus::Ready,
                messages,
                has_more: false,
                pending: Vec::new(),
            },
        );
        s
    }

    /// Turns the wheel over the thread by `dy` px (up the thread when positive), draws, and lets the thread settle.
    fn wheel(cx: &mut gpui::VisualTestContext, dy: f32) {
        wheel_as_the_app_draws_it(cx, dy);
        crate::ui::testing::draw(cx);
    }

    /// Turns the wheel as [`wheel`] does, and then draws only what the app itself asks for: the frame the scroll
    /// prompts and any frame that one asks for. No draw is forced, so a frame the app forgot to ask for stays missing.
    fn wheel_as_the_app_draws_it(cx: &mut gpui::VisualTestContext, dy: f32) {
        use crate::ui::testing::next_frame;
        use gpui::{Modifiers, ScrollDelta, ScrollEvent, ScrollSource, TouchPhase, point};
        let at = cx.debug_bounds("chat.thread").expect("the thread").center();
        cx.simulate_event(ScrollEvent {
            position: at,
            delta: ScrollDelta::Pixels(point(px(0.), px(dy))),
            modifiers: Modifiers::none(),
            touch_phase: TouchPhase::Moved,
            source: ScrollSource::Pointer,
        });
        cx.run_until_parked();
        for _ in 0..3 {
            if !next_frame(cx) {
                break;
            }
        }
    }

    /// Forge's chat of `count` messages in Kiln on a Mac, light.
    #[cfg(target_os = "macos")]
    fn kiln_chat(cx: &mut TestAppContext, count: usize) -> &mut gpui::VisualTestContext {
        cx.update(|cx| cx.set_global(Chrome::Mac));
        let (cx, _) = app(cx, Route::Chat("b1".into()), chat_of(count), FakeRpc::new());
        cx.update(|window, _| window.activate_window());
        crate::ui::primitives::liquid::show_kiln(cx, desktop_host::device_settings::Theme::Light);
        cx
    }

    /// Plan 0.7.LG1: in Kiln the thread's rows fade out over the 20 pt under the header, across the thread's width.
    #[cfg(target_os = "macos")]
    #[gpui::test]
    fn kilns_thread_fades_out_under_the_header(cx: &mut TestAppContext) {
        let cx = kiln_chat(cx, 120);
        let thread = cx.debug_bounds("chat.thread").expect("the thread");
        let fade = cx.debug_bounds("chat.thread.fade").expect("the fade");
        assert_eq!(fade.origin, thread.origin);
        assert_eq!(fade.size.width, thread.size.width);
        assert_eq!(f32::from(fade.size.height), 20.);
        // Paint only: the rows under it still take the pointer (the wheel scrolls the thread from there).
        assert!(
            node("chat.thread.fade").is_none(),
            "nothing to press or read"
        );
    }

    /// Plan 0.7.LG1: the floating button shows only while the thread is scrolled up from its newest message. It is
    /// 36 pt round, 32 pt from the thread's right edge and 14 pt from its bottom, and says what it does. Pressing it
    /// brings the newest message back and gives the keys to the message field; scrolling back down hides it too.
    #[cfg(target_os = "macos")]
    #[gpui::test]
    fn kilns_scroll_to_newest_shows_only_when_scrolled_up_and_brings_the_newest_back(
        cx: &mut TestAppContext,
    ) {
        use crate::ui::testing::click;
        let cx = kiln_chat(cx, 120);
        assert!(node("prose.m119").is_some(), "the newest message shows");
        assert!(
            node("chat.thread.newest").is_none(),
            "at the newest: no button"
        );

        wheel(cx, 2000.);
        assert!(node("prose.m119").is_none(), "scrolled up from the newest");
        let button = node("chat.thread.newest").expect("the floating button");
        assert_eq!(
            (button.role.as_str(), button.text.as_str()),
            ("Button", "Scroll to the newest message")
        );
        let thread = node("chat.thread").expect("the thread").bounds;
        let bounds = button.bounds;
        assert_eq!((bounds.width, bounds.height), (36., 36.));
        assert!(((thread.x + thread.width) - (bounds.x + bounds.width) - 32.).abs() < 0.5);
        assert!(((thread.y + thread.height) - (bounds.y + bounds.height) - 14.).abs() < 0.5);

        // A reply that arrives while you read further up doesn't pull the thread down, and the button stays.
        cx.update(|_, cx| {
            store::update(cx, |state| {
                let messages = &mut state.conversations.get_mut("b1").unwrap().messages;
                messages.push(message("m120", "b1", "2026-11-15T10:00:00.000Z"));
                true
            });
        });
        wheel(cx, 1.);
        assert!(node("prose.m120").is_none());
        assert!(node("chat.thread.newest").is_some());

        click(cx, "chat.thread.newest");
        wheel(cx, 0.);
        assert!(node("prose.m120").is_some(), "the newest message is back");
        assert!(
            node("chat.thread.newest").is_none(),
            "and the button is gone"
        );
        assert!(
            node("composer.b1.field").expect("the field").focused,
            "the keys go to the message field"
        );

        // Scrolled up, then all the way back down with the wheel: the button goes when the thread is at its end.
        wheel(cx, 2000.);
        assert!(node("chat.thread.newest").is_some());
        wheel(cx, -100_000.);
        assert!(node("prose.m120").is_some());
        assert!(node("chat.thread.newest").is_none(), "back at the newest");
    }

    /// A nudge of the wheel of under a pixel leaves the thread at its end: GPUI takes it back there as it lays the
    /// frame out, after the frame was told it was scrolled up. The thread then draws once more by itself, so no button
    /// is left over a thread that is at its newest message, even when nothing else in the window moves.
    #[cfg(target_os = "macos")]
    #[gpui::test]
    fn kilns_scroll_to_newest_goes_when_a_nudge_leaves_the_thread_at_its_end(
        cx: &mut TestAppContext,
    ) {
        use crate::ui::testing::{draw, next_frame};
        let cx = kiln_chat(cx, 120);
        // With motion reduced nothing else in the window moves, so nothing else would draw the thread again.
        cx.update(|_, cx| crate::motion::reduced::set_for_test(true, cx));
        draw(cx);
        while next_frame(cx) {}
        assert!(node("chat.thread.newest").is_none());
        assert!(!next_frame(cx), "the window is still");

        wheel_as_the_app_draws_it(cx, 0.5);
        assert!(node("prose.m119").is_some(), "the newest message shows");
        assert!(
            node("chat.thread.newest").is_none(),
            "still at the newest: no button"
        );
        // And the thread still follows new messages.
        cx.update(|_, cx| {
            store::update(cx, |state| {
                let messages = &mut state.conversations.get_mut("b1").unwrap().messages;
                messages.push(message("m120", "b1", "2026-11-15T10:00:00.000Z"));
                true
            });
        });
        draw(cx);
        assert!(node("prose.m120").is_some(), "the reply that arrived shows");
        assert!(node("chat.thread.newest").is_none());
    }

    /// A thread too short to scroll has nowhere to go: turning the wheel shows no button.
    #[cfg(target_os = "macos")]
    #[gpui::test]
    fn kilns_scroll_to_newest_never_shows_in_a_thread_too_short_to_scroll(cx: &mut TestAppContext) {
        let cx = kiln_chat(cx, 3);
        for dy in [600., -600., 600.] {
            wheel(cx, dy);
            assert!(node("chat.thread.newest").is_none(), "after {dy}");
        }
    }

    /// "Aegis and Windows unchanged": outside Kiln on a Mac the thread has no fade and no floating button, scrolled up
    /// or not, as in 0.7.1 (origin/main's `Thread::render` draws the list alone).
    #[gpui::test]
    fn outside_kiln_on_a_mac_the_thread_has_no_fade_and_no_floating_button(
        cx: &mut TestAppContext,
    ) {
        use crate::ui::style::{LessTransparency, show_appearance};
        use desktop_host::device_settings::{Theme as Mode, ThemeSkin};
        for (chrome, skin) in [
            (Chrome::Windows, ThemeSkin::Aegis),
            (Chrome::Windows, ThemeSkin::Kiln),
            (Chrome::Mac, ThemeSkin::Aegis),
        ] {
            cx.update(|cx| cx.set_global(chrome));
            let (cx, _) = app(cx, Route::Chat("b1".into()), chat_of(120), FakeRpc::new());
            cx.update(|window, cx| {
                window.activate_window();
                cx.set_global(LessTransparency(false));
                show_appearance(
                    Appearance {
                        skin,
                        mode: Mode::Light,
                        ..Appearance::default()
                    },
                    cx,
                );
            });
            wheel(cx, 2000.);
            assert!(
                node("prose.m119").is_none(),
                "{chrome:?} {skin:?}: scrolled up"
            );
            assert!(
                node("chat.thread.newest").is_none(),
                "{chrome:?} {skin:?}: no button"
            );
            assert!(
                cx.debug_bounds("chat.thread.fade").is_none(),
                "{chrome:?} {skin:?}: no fade"
            );
        }
    }
}
