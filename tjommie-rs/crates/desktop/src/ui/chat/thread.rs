//! A conversation's thread (Phase 3 plan T4.1; `message-list.tsx`): its messages with their time labels, in a
//! virtualized GPUI `list()` anchored to the bottom (variable heights measured lazily, 400 px overdraw). A short thread
//! sits by the composer. The thread follows the newest message while you are at the bottom, and your own new message
//! always brings it there. An older page lands above what you are reading, which stays where it was.
//!
//! The list measures what it draws each frame, so a message that grows while it streams needs nothing here. The rows
//! are rebuilt only when the conversation's shape changes (a message added or dropped, an older page, the newest one
//! ending, a new day); the list is then told which rows were replaced.

use std::cell::Cell;
use std::rc::Rc;

use gpui::{
    AnyElement, App, FollowMode, IntoElement, ListAlignment, ListState, ParentElement as _, Role,
    SharedString, StatefulInteractiveElement as _, Styled as _, Window, div, list, px,
};
use jiff::Zoned;
use jiff::civil::Date;
use protocol::model::{Message, MessageKind, MessageStatus};

use super::message_view::{self, MessageContext, shown};
use super::notices;
use crate::model::timeline::{TimelineItem, timeline};
use crate::semantic::SemanticExt as _;
use crate::ui::store;
use crate::ui::style::{Spacing, r, spacing};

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
        div()
            .semantic("chat.thread", Role::Log)
            .aria_label("Messages")
            .flex_1()
            .min_h_0()
            .w_full()
            .overflow_hidden()
            .child(list)
            .into_any_element()
    }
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
}
