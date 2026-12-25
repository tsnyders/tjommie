//! An agent's question (0.10.0): a raised card like the approval card, with one button per option and Something else,
//! which goes to the message box. An option is sent as your normal message, in a room with the agent's mention in
//! front. The digits 1 to 6 choose too, outside text fields.
//!
//! Whether it is answered comes from the messages alone (`model/question.rs`). A card that was open here folds into its
//! record on the calm spring; a key press or Reduce Motion folds it at once, and a question answered before it was
//! shown is folded from the start. The keyboard stays with the card: on the pressed option while it is sent and after a
//! failure, and on the record once it folds.

use std::collections::{HashMap, HashSet};
use std::rc::Rc;

use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, App, Entity, FocusHandle, Global, InteractiveElement as _, IntoElement,
    ParentElement as _, Role, SharedString, StatefulInteractiveElement as _, Styled as _, Window,
    canvas, div, px, svg,
};
use protocol::model::{Bot, Message, Question};
use protocol::wire::{ChatSend, RoomPost, method};

use super::approval::needs_you;
use super::bubbles;
use crate::guard::{guarded, guarded_async};
use crate::keymap::ChooseOption;
use crate::model::labels::error_text;
use crate::model::question::{Answer, answer, open_in_chat, question_of};
use crate::model::state::{AppState, room_bots};
use crate::motion::clock;
use crate::motion::keyboard::Trigger;
use crate::motion::spring::Spring;
use crate::semantic::{SemanticDisabled as _, SemanticExt as _};
use crate::ui::fields::Link;
use crate::ui::primitives::button::{Handler, pressable};
use crate::ui::primitives::{focus_by_id, focus_handle};
use crate::ui::shell::route::{self, Route};
use crate::ui::store;
use crate::ui::style::{
    TypeExt as _, focus_ring, focus_visible, hsla, palette, r, ring_or_reveal, shadows, theme,
};

/// Answers on their way, by the question's message. Kept for the app, not the card, so a card scrolled away and back is
/// still locked.
#[derive(Default)]
struct Sending(HashMap<String, Sent>);

impl Global for Sending {}

enum Sent {
    OnItsWay,
    /// The daemon has it as this message, which the conversation may not hold yet.
    As(String),
}

/// What a message box should say about an answer sent from a card, by conversation: a problem, or that it is over.
#[derive(Default)]
struct Problems(HashMap<String, Option<SharedString>>);

impl Global for Problems {}

/// Questions whose last answer from here failed: a card that folds takes its notice away.
#[derive(Default)]
struct Failed(HashSet<String>);

impl Global for Failed {}

/// A card as this window last drew it.
struct Fold {
    focus: FocusHandle,
    /// It was drawn open, so an answer folds it.
    open: bool,
    /// Its height while open, in px.
    height: f32,
    /// How far the record has arrived, in percent (the spring rests within a quarter of a unit).
    arrival: Spring,
}

/// A question's agent and, in a room, the room.
struct Asked<'a> {
    bot: &'a Bot,
    room: bool,
    answer: Answer,
}

impl<'a> Asked<'a> {
    /// `None` when the conversation isn't loaded, or the agent is no longer in it: nothing sent would reach it.
    fn of(message: &Message, question: &Question, state: &'a AppState) -> Option<Asked<'a>> {
        let messages = &state.conversations.get(&message.conversation_id)?.messages;
        let room = state
            .rooms
            .iter()
            .find(|room| room.id == message.conversation_id);
        let bot = match room {
            Some(room) => room_bots(room, &state.bots)
                .into_iter()
                .find(|bot| bot.id == message.author)?,
            None => state.bots.iter().find(|bot| bot.id == message.author)?,
        };
        let bots = room.map(|_| state.bots.as_slice());
        Some(Asked {
            bot,
            room: room.is_some(),
            answer: answer(messages, message, question, bots),
        })
    }
}

/// The problem `conversation`'s message box should now show, or `Some(None)` to take one away.
pub fn take_problem(conversation: &str, cx: &mut App) -> Option<Option<SharedString>> {
    if !cx.has_global::<Problems>() {
        return None;
    }
    cx.global_mut::<Problems>().0.remove(conversation)
}

fn tell(conversation: &str, problem: Option<SharedString>, cx: &mut App) {
    cx.default_global::<Problems>()
        .0
        .insert(conversation.to_owned(), problem);
    cx.refresh_windows();
}

/// Whether an answer to `message` is on its way: sent, and not yet among the conversation's messages.
fn sending(message: &Message, state: &AppState, cx: &App) -> bool {
    match cx
        .try_global::<Sending>()
        .and_then(|sending| sending.0.get(&message.id))
    {
        None => false,
        Some(Sent::OnItsWay) => true,
        Some(Sent::As(id)) => !state
            .conversations
            .get(&message.conversation_id)
            .is_some_and(|conversation| conversation.messages.iter().any(|m| m.id == *id)),
    }
}

/// Answers `message`'s question with its option at `at`, if it is still open and no answer is on its way.
fn choose(message: &Message, at: usize, cx: &mut App) {
    let state = store::snapshot(cx);
    let Some(question) = question_of(message) else {
        return;
    };
    let (Some(option), Some(asked)) = (
        question.options.get(at),
        Asked::of(message, &question, &state),
    ) else {
        return;
    };
    if asked.answer != Answer::Open || sending(message, &state, cx) {
        return;
    }
    let conversation = message.conversation_id.clone();
    let call = if asked.room {
        store::request::<method::RoomPost>(
            cx,
            RoomPost {
                room_id: conversation.clone(),
                // The comma ends the name: "@Bot 2 days" would mention an agent called "Bot 2".
                text: format!("@{}, {option}", asked.bot.name),
                attachment_ids: Vec::new(),
            },
        )
    } else {
        store::request::<method::ChatSend>(
            cx,
            ChatSend {
                bot_id: conversation.clone(),
                text: option.clone(),
                files: Vec::new(),
                attachment_ids: Vec::new(),
            },
        )
    };
    let id = message.id.clone();
    cx.default_global::<Sending>()
        .0
        .insert(id.clone(), Sent::OnItsWay);
    cx.default_global::<Failed>().0.remove(&id);
    tell(&conversation, None, cx);
    let asked = message.clone();
    cx.spawn(async move |cx| {
        guarded_async("answer a question", async move {
            let outcome = call.await;
            cx.update(|cx| match outcome {
                Ok(sent) => {
                    cx.default_global::<Sending>()
                        .0
                        .insert(id, Sent::As(sent.id));
                    cx.refresh_windows();
                }
                Err(error) => {
                    cx.default_global::<Sending>().0.remove(&id);
                    // Answered elsewhere meanwhile: a folded card has no error.
                    let state = store::snapshot(cx);
                    let open = Asked::of(&asked, &question, &state)
                        .is_some_and(|asked| asked.answer == Answer::Open);
                    if open {
                        cx.default_global::<Failed>().0.insert(id);
                        tell(&conversation, Some(error_text(&error).into()), cx);
                    }
                }
            });
        })
        .await;
    })
    .detach();
}

/// A digit outside the cards: the open question on screen. With several open in a room it says nothing about which, so
/// only a card with the keyboard takes it there.
pub fn choose_on_screen(at: usize, cx: &mut App) {
    let state = store::snapshot(cx);
    let messages = |id: &str| {
        state
            .conversations
            .get(id)
            .map_or(&[][..], |conversation| &conversation.messages)
    };
    let asked = match route::current(cx) {
        Route::Chat(id) => open_in_chat(messages(&id)),
        Route::Room(id) => {
            let mut open = messages(&id).iter().filter(|message| {
                question_of(message)
                    .and_then(|question| Asked::of(message, &question, &state))
                    .is_some_and(|asked| asked.answer == Answer::Open)
            });
            open.next().filter(|_| open.next().is_none())
        }
        _ => None,
    };
    if let Some(message) = asked {
        choose(message, at, cx);
    }
}

/// An agent's question: the card while it is open, its record once answered.
pub fn card(
    message: &Message,
    question: &Question,
    state: &AppState,
    window: &mut Window,
    cx: &mut App,
) -> AnyElement {
    let Some(asked) = Asked::of(message, question, state) else {
        return bubbles::bot(message, window, cx);
    };
    let calm = theme(cx).motion.spring.calm.clone();
    let fold = window.use_keyed_state(
        SharedString::from(format!("question.{}.fold", message.id)),
        cx,
        |_, cx| Fold {
            focus: cx.focus_handle(),
            open: false,
            height: 0.,
            arrival: Spring::new(100., &calm),
        },
    );
    if asked.answer == Answer::Open {
        fold.update(cx, |fold, _| {
            fold.open = true;
            fold.arrival.snap(0.);
        });
        let busy = sending(message, state, cx);
        return open(message, question, &asked, busy, &fold, window, cx);
    }
    settle(message, &fold, window, cx);
    let dt = clock::dt(cx);
    let (moving, arrived) = fold.update(cx, |fold, _| {
        let moving = fold.arrival.step(dt);
        (moving, (fold.arrival.value / 100.).clamp(0., 1.))
    });
    if moving {
        clock::keep_moving(window, cx);
    }
    let (focus, height) = {
        let fold = fold.read(cx);
        (fold.focus.clone(), fold.height)
    };
    let record = folded(message, question, asked.answer, &focus, window, cx);
    div()
        .w_full()
        .when(arrived < 1., |place| {
            place.min_h(px(height * (1. - arrived))).opacity(arrived)
        })
        .child(record)
        .into_any_element()
}

/// The first time the answer shows: starts the fold, keeps the keyboard, and lets go of what was kept for sending.
fn settle(message: &Message, fold: &Entity<Fold>, window: &mut Window, cx: &mut App) {
    if cx.has_global::<Sending>() {
        cx.global_mut::<Sending>().0.remove(&message.id);
    }
    if cx.has_global::<Failed>() && cx.global_mut::<Failed>().0.remove(&message.id) {
        let conversation = message.conversation_id.clone();
        // After this frame: its message box may be drawn already.
        cx.defer(move |cx| {
            guarded("clear a question's failure", || {
                tell(&conversation, None, cx)
            });
        });
    }
    if !fold.read(cx).open {
        return;
    }
    let snaps = Trigger::of(window).snaps(cx);
    let focus = fold.update(cx, |fold, _| {
        fold.open = false;
        if snaps {
            fold.arrival.snap(100.);
        } else {
            fold.arrival.set_target(100.);
        }
        fold.focus.clone()
    });
    // The option with the keyboard goes with the card, so the record takes it, once the options are gone.
    if focus.contains_focused(window, cx) {
        window.defer(cx, move |window, cx| {
            guarded("keep the keyboard on an answered question", || {
                window.focus(&focus, cx);
            });
        });
    }
}

/// The open card.
fn open(
    message: &Message,
    question: &Question,
    asked: &Asked,
    busy: bool,
    fold: &Entity<Fold>,
    window: &mut Window,
    cx: &mut App,
) -> AnyElement {
    let id = &message.id;
    let options: Vec<AnyElement> = question
        .options
        .iter()
        .enumerate()
        .map(|(at, option)| option_row(message, at, option, busy, window, cx))
        .collect();
    let field = if asked.room {
        "room.composer.field".to_owned()
    } else {
        format!("composer.{}.field", asked.bot.id)
    };
    let focus = fold.read(cx).focus.clone();
    let measured = fold.clone();
    let on_digit = message.clone();
    let title = SharedString::from(question.text.clone());
    let theme = theme(cx);
    let colors = palette(cx);
    div()
        .semantic(format!("question.{id}"), Role::Group)
        .aria_label(format!("Question from {}", asked.bot.name))
        .track_focus(&focus)
        .on_action(move |choice: &ChooseOption, _, cx| {
            guarded("answer a question by its digit", || {
                choose(&on_digit, choice.0, cx);
            });
        })
        .relative()
        .w_full()
        .max_w(r(600.))
        .flex()
        .flex_col()
        .gap(r(theme.space.s10))
        .px(r(theme.space.s16))
        .py(r(theme.space.s14))
        .bg(hsla(colors.surface.raised))
        .rounded(r(theme.radius.slot))
        .border_t_1()
        .border_color(hsla(colors.overlay.highlight))
        .shadow(shadows(&theme.shadow.light.raised))
        .child(
            canvas(
                move |bounds, _, cx| {
                    measured.update(cx, |fold, _| fold.height = bounds.size.height.into());
                },
                |_, _, _, _| {},
            )
            .absolute()
            .inset_0(),
        )
        .child(
            div()
                .flex()
                .items_start()
                .gap(r(theme.space.s12))
                .child(
                    div()
                        .semantic(format!("question.{id}.title"), Role::Heading)
                        .aria_label(title.clone())
                        .flex_1()
                        .min_w_0()
                        .type_style(&theme.typography.desktop.body_strong)
                        .text_color(hsla(colors.text.primary))
                        .child(title),
                )
                .child(needs_you(cx)),
        )
        .child(
            div()
                .flex()
                .flex_col()
                .gap(r(theme.space.s8))
                .children(options),
        )
        .child(
            div().flex().child(
                Link::new(format!("question.{id}.else"), "Something else")
                    .disabled(busy)
                    .on_press(move |window, cx| {
                        focus_by_id(&field, window, cx);
                    }),
            ),
        )
        .into_any_element()
}

/// One option: its letter and its text, over the whole width. While an answer goes it is dimmed and does nothing, but
/// keeps the keyboard if it has it.
fn option_row(
    message: &Message,
    at: usize,
    option: &str,
    busy: bool,
    window: &mut Window,
    cx: &mut App,
) -> AnyElement {
    let id = format!("question.{}.option.{at}", message.id);
    let focus = focus_handle(&id, window, cx);
    let theme = theme(cx);
    let colors = palette(cx);
    let letter = char::from(b'A' + at as u8);
    let asked = message.clone();
    let on_press: Handler = Rc::new(move |_, cx| choose(&asked, at, cx));
    let row = div()
        .semantic(id, Role::Button)
        .aria_label(format!("{letter}: {option}"))
        .semantic_disabled(busy)
        .track_focus(&focus)
        .relative()
        .w_full()
        .min_h(r(theme.size.control_desktop))
        .flex()
        .items_center()
        .gap(r(theme.space.s10))
        .px(r(theme.space.s12))
        .py(r(theme.space.s8))
        .rounded(r(theme.radius.field))
        .bg(hsla(colors.surface.sunk))
        .type_style(&theme.typography.desktop.button)
        .text_color(hsla(colors.text.primary))
        .map(|row| {
            if busy {
                row.opacity(0.38).cursor_default()
            } else {
                row.cursor_pointer()
                    .hover(|style| style.bg(hsla(colors.state.sunk_hover)))
            }
        })
        .child(
            div()
                .flex_none()
                .text_color(hsla(colors.text.secondary))
                .child(letter.to_string()),
        )
        .child(
            div()
                .flex_1()
                .min_w_0()
                .child(SharedString::from(option.to_owned())),
        )
        .children(ring_or_reveal(&focus, theme.radius.field, window, cx));
    pressable(row, (!busy).then_some(on_press)).into_any_element()
}

/// The record: the question on one line, and what you chose under it.
fn folded(
    message: &Message,
    question: &Question,
    answer: Answer,
    focus: &FocusHandle,
    window: &Window,
    cx: &App,
) -> AnyElement {
    let theme = theme(cx);
    let colors = palette(cx);
    let chosen = match answer {
        Answer::Option(at) => question.options.get(at),
        _ => None,
    };
    let (said, line) = match chosen {
        Some(option) => (format!("You chose {option}"), option.clone()),
        None => {
            let own = "You answered in your own words".to_owned();
            (own.clone(), own)
        }
    };
    div()
        .semantic(format!("question.{}", message.id), Role::Status)
        .aria_label(format!("{} {said}", question.text))
        .track_focus(focus)
        .relative()
        .w_full()
        .max_w(r(600.))
        .flex()
        .flex_col()
        .gap(r(theme.space.s4))
        .px(r(theme.space.s12))
        .py(r(theme.space.s8))
        .rounded(r(theme.radius.slot))
        .border_1()
        .border_color(hsla(colors.line.base))
        .type_style(&theme.typography.desktop.small)
        .text_color(hsla(colors.text.secondary))
        .child(
            div()
                .min_w_0()
                .truncate()
                .child(SharedString::from(question.text.clone())),
        )
        .child(
            div()
                .flex()
                .items_center()
                .gap(r(theme.space.s8))
                .text_color(hsla(colors.text.primary))
                .when(chosen.is_some(), |row| {
                    row.child(
                        svg()
                            .path("icons/i/200/check.svg")
                            .size(r(14.))
                            .flex_none()
                            .text_color(hsla(colors.text.primary)),
                    )
                })
                .child(div().min_w_0().child(SharedString::from(line))),
        )
        .when(focus_visible(focus, window), |record| {
            record.child(focus_ring(theme.radius.slot, cx))
        })
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use gpui::{TestAppContext, VisualTestContext};
    use protocol::model::{BotState, MessageKind};
    use serde_json::json;

    use super::super::tests::{calls_to, chat, message, with};
    use crate::model::state::{AppState, Conversation, ConversationStatus};
    use crate::model::testing::FakeRpc;
    use crate::ui::primitives::painted::PaintedText;
    use crate::ui::shell::route::Route;
    use crate::ui::store;
    use crate::ui::testing::{app, bot, click, draw, next_frame, node, room, state, text};
    use protocol::model::Message;
    use protocol::wire::method;

    const HINT: &str = "Type your answer, or talk about something else";

    fn asks(id: &str, author: &str, minute: usize) -> Message {
        let body = "How long?\n\nA. 1 day\nB. A week\nC. No limit";
        let data = json!({ "question": {
            "text": "How long?", "options": ["1 day", "A week", "No limit"]
        }});
        with(MessageKind::Text, data, message(id, author, body, minute))
    }

    fn in_room(mut message: Message) -> Message {
        message.conversation_id = "r1".into();
        message
    }

    /// The room r1 of Forge (b1) and Scout (b2).
    fn in_team(messages: Vec<Message>) -> AppState {
        let bots = vec![
            bot("b1", "Forge", BotState::Idle),
            bot("b2", "Scout", BotState::Idle),
        ];
        let mut state = state(bots, vec![room("r1", "Team", &["b1", "b2"])], vec![]);
        state.conversations.insert(
            "r1".into(),
            Conversation {
                status: ConversationStatus::Ready,
                messages: messages.into_iter().map(in_room).collect(),
                has_more: false,
                pending: Vec::new(),
            },
        );
        state
    }

    /// A daemon that takes messages, as "a1".
    fn takes() -> FakeRpc {
        FakeRpc::new()
            .on::<method::ChatSend>(|params| {
                Ok(message("a1", "you", params["text"].as_str().unwrap(), 9))
            })
            .on::<method::RoomPost>(|params| {
                Ok(in_room(message(
                    "a1",
                    "you",
                    params["text"].as_str().unwrap(),
                    9,
                )))
            })
    }

    /// `message` arrives.
    fn arrives(cx: &mut VisualTestContext, message: Message) {
        cx.update(|_, cx| {
            store::update(cx, |state| {
                let id = message.conversation_id.clone();
                state
                    .conversations
                    .get_mut(&id)
                    .unwrap()
                    .messages
                    .push(message);
                true
            });
        });
        draw(cx);
    }

    fn focus(cx: &mut VisualTestContext, id: &str) {
        let there = cx.update(|window, cx| crate::ui::primitives::focus_by_id(id, window, cx));
        assert!(there, "{id} is on screen");
        draw(cx);
    }

    fn focused(id: &str) -> bool {
        node(id).is_some_and(|node| node.focused)
    }

    #[gpui::test]
    fn a_click_sends_the_option_and_the_card_folds(cx: &mut TestAppContext) {
        let rpc = takes();
        let release = rpc.hold::<method::ChatSend>();
        let (cx, calls) = app(
            cx,
            Route::Chat("b1".into()),
            chat(vec![asks("q", "b1", 0)], false),
            rpc,
        );
        // Frames run in the window that has the keys.
        cx.update(|window, _| window.activate_window());
        draw(cx);
        assert_eq!(text("question.q"), "Question from Forge");
        assert_eq!(text("question.q.title"), "How long?");
        assert_eq!(text("question.q.option.1"), "B: A week");
        assert!(node("prose.q").is_none(), "the card replaces the text");
        click(cx, "question.q.option.1");
        draw(cx);
        let row = node("question.q.option.1").unwrap();
        assert!(!row.enabled, "off while it is sent");
        assert!(row.focused, "and keeps the keyboard");
        click(cx, "question.q.option.0");
        draw(cx);
        let sent = calls_to(&calls, "chat.send");
        assert_eq!(sent.len(), 1, "one answer: {sent:?}");
        assert_eq!(sent[0]["botId"], "b1");
        assert_eq!(sent[0]["text"], "A week");
        release.send(()).unwrap();
        draw(cx);
        assert!(
            !node("question.q.option.1").unwrap().enabled,
            "off until the answer is in the chat"
        );
        let open = cx.debug_bounds("question.q").unwrap().size.height;
        arrives(cx, message("a1", "you", "A week", 9));
        assert_eq!(text("question.q"), "How long? You chose A week");
        assert!(node("question.q.option.1").is_none());
        assert!(next_frame(cx), "it folds over a few frames");
        assert!(focused("question.q"), "the record has the keyboard");
        while next_frame(cx) {}
        assert!(cx.debug_bounds("question.q").unwrap().size.height < open);
    }

    /// What `key` sends in a chat, with the keyboard on the second option or nowhere.
    fn key_sends(cx: &mut TestAppContext, key: &str, on_option: bool, answer: &str) {
        let state = chat(vec![asks("q", "b1", 0)], false);
        let (cx, calls) = app(cx, Route::Chat("b1".into()), state, takes());
        draw(cx);
        if on_option {
            focus(cx, "question.q.option.1");
        } else {
            cx.update(|window, cx| window.blur(cx));
            draw(cx);
        }
        cx.simulate_keystrokes(key);
        draw(cx);
        let sent = calls_to(&calls, "chat.send");
        assert_eq!(sent.len(), 1);
        assert_eq!(sent[0]["text"], answer);
    }

    #[gpui::test]
    fn enter_chooses(cx: &mut TestAppContext) {
        key_sends(cx, "enter", true, "A week");
    }

    #[gpui::test]
    fn space_chooses(cx: &mut TestAppContext) {
        key_sends(cx, "space", true, "A week");
    }

    #[gpui::test]
    fn a_digit_chooses_in_the_card(cx: &mut TestAppContext) {
        key_sends(cx, "3", true, "No limit");
    }

    #[gpui::test]
    fn a_digit_chooses_with_the_keyboard_nowhere(cx: &mut TestAppContext) {
        key_sends(cx, "3", false, "No limit");
    }

    #[gpui::test]
    fn tab_goes_through_the_options(cx: &mut TestAppContext) {
        let (cx, _) = app(
            cx,
            Route::Chat("b1".into()),
            chat(vec![asks("q", "b1", 0)], false),
            FakeRpc::new(),
        );
        draw(cx);
        focus(cx, "question.q.option.0");
        for next in [
            "question.q.option.1",
            "question.q.option.2",
            "question.q.else",
        ] {
            cx.simulate_keystrokes("tab");
            draw(cx);
            assert!(focused(next), "{next}");
        }
        cx.simulate_keystrokes("enter");
        draw(cx);
        assert!(
            focused("composer.b1.field"),
            "Something else goes to the box"
        );
    }

    #[gpui::test]
    fn a_digit_in_the_message_box_is_only_text(cx: &mut TestAppContext) {
        let (cx, calls) = app(
            cx,
            Route::Chat("b1".into()),
            chat(vec![asks("q", "b1", 0)], false),
            takes(),
        );
        draw(cx);
        click(cx, "question.q.else");
        draw(cx);
        cx.simulate_keystrokes("3");
        cx.simulate_input(" days");
        draw(cx);
        assert!(calls_to(&calls, "chat.send").is_empty());
        cx.simulate_keystrokes("enter");
        draw(cx);
        let sent = calls_to(&calls, "chat.send");
        assert_eq!(sent.len(), 1);
        assert_eq!(sent[0]["text"], "3 days", "as typed");
        arrives(cx, message("a1", "you", "3 days", 9));
        assert_eq!(
            text("question.q"),
            "How long? You answered in your own words"
        );
    }

    #[gpui::test]
    fn in_a_room_the_answer_mentions_the_agent_that_asked(cx: &mut TestAppContext) {
        let (cx, calls) = app(
            cx,
            Route::Room("r1".into()),
            in_team(vec![asks("q1", "b1", 0), asks("q2", "b2", 1)]),
            takes(),
        );
        draw(cx);
        let width = cx.debug_bounds("question.q2.option.0").unwrap().size.width;
        assert!(width > gpui::px(300.), "over the card's width: {width:?}");
        cx.update(|window, cx| window.blur(cx));
        draw(cx);
        cx.simulate_keystrokes("1");
        draw(cx);
        assert!(
            calls_to(&calls, "room.post").is_empty(),
            "two are open: a digit alone doesn't say which"
        );
        focus(cx, "question.q2.option.0");
        cx.simulate_keystrokes("2");
        draw(cx);
        let sent = calls_to(&calls, "room.post");
        assert_eq!(sent.len(), 1);
        assert_eq!(sent[0]["roomId"], "r1");
        assert_eq!(sent[0]["text"], "@Scout, A week");
        assert!(
            node("question.q1.option.0").unwrap().enabled,
            "its own state"
        );
        arrives(cx, in_room(message("a1", "you", "@Scout, A week", 9)));
        assert_eq!(text("question.q2"), "How long? You chose A week");
        assert_eq!(text("question.q1"), "Question from Forge", "still open");
        cx.update(|window, cx| window.blur(cx));
        draw(cx);
        cx.simulate_keystrokes("1");
        draw(cx);
        let sent = calls_to(&calls, "room.post");
        assert_eq!(sent[1]["text"], "@Forge, 1 day", "the only one open");
    }

    #[test]
    fn the_message_box_asks_for_an_answer_while_the_question_is_open() {
        PaintedText::test(|cx, painted| {
            let (cx, _) = app(
                cx,
                Route::Chat("b1".into()),
                chat(vec![asks("q", "b1", 0)], false),
                FakeRpc::new(),
            );
            // `colour_of` panics unless the text was painted whole.
            let shows = |cx: &mut VisualTestContext, hint: &str| {
                painted.forget();
                draw(cx);
                painted.colour_of(hint);
            };
            draw(cx);
            shows(cx, HINT);
            arrives(cx, message("a1", "you", "A week", 9));
            shows(cx, "Message Forge");
            arrives(cx, asks("q2", "b1", 10));
            shows(cx, HINT);
        });
    }

    /// A refused answer from `id`'s card, then one from the phone.
    fn fails(cx: &mut TestAppContext, route: Route, state: AppState, id: &str, problem: &str) {
        let option = "question.q.option.1";
        // Refuses every call.
        let (cx, _) = app(cx, route, state, FakeRpc::new());
        draw(cx);
        click(cx, option);
        draw(cx);
        assert!(node(problem).is_some(), "{problem} shows");
        let row = node(option).unwrap();
        assert!(row.enabled, "the options are back");
        assert!(row.focused, "with the keyboard where it was");
        let mut answer = message("a1", "you", "@Forge, 1 day", 9);
        answer.conversation_id = id.into();
        arrives(cx, answer);
        draw(cx);
        assert!(node(option).is_none());
        assert!(node(problem).is_none(), "no error on a folded card");
    }

    #[gpui::test]
    fn a_failed_answer_in_a_chat_says_so_and_can_be_given_again(cx: &mut TestAppContext) {
        let state = chat(vec![asks("q", "b1", 0)], false);
        fails(
            cx,
            Route::Chat("b1".into()),
            state,
            "b1",
            "composer.b1.problem",
        );
    }

    #[gpui::test]
    fn a_failed_answer_in_a_room_says_so_and_can_be_given_again(cx: &mut TestAppContext) {
        let state = in_team(vec![asks("q", "b1", 0)]);
        fails(
            cx,
            Route::Room("r1".into()),
            state,
            "r1",
            "room.composer.problem",
        );
    }

    #[gpui::test]
    fn an_answered_question_from_before_is_folded_from_the_start(cx: &mut TestAppContext) {
        let (cx, _) = app(
            cx,
            Route::Chat("b1".into()),
            chat(
                vec![asks("q", "b1", 0), message("a", "you", "A week", 1)],
                false,
            ),
            FakeRpc::new(),
        );
        draw(cx);
        assert_eq!(text("question.q"), "How long? You chose A week");
        assert!(cx.debug_bounds("question.q").unwrap().size.height < gpui::px(70.));
    }

    #[gpui::test]
    fn reduce_motion_folds_at_once(cx: &mut TestAppContext) {
        let (cx, _) = app(
            cx,
            Route::Chat("b1".into()),
            chat(vec![asks("q", "b1", 0)], false),
            FakeRpc::new(),
        );
        cx.update(|window, cx| {
            crate::motion::reduced::set_for_test(true, cx);
            // Without this a fold that moved would ask a timer, not for a frame.
            window.activate_window();
        });
        draw(cx);
        arrives(cx, message("a", "you", "A week", 1));
        assert_eq!(text("question.q"), "How long? You chose A week");
        assert!(!next_frame(cx), "nothing moves");
    }
}
