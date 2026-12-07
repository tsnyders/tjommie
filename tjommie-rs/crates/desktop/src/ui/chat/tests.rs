//! The chat's view tests (T4.1): the component tests' behaviours, over a fake store, read back through the semantic
//! tree. Sample data is invented.

use gpui::{
    Modifiers, ScrollDelta, ScrollEvent, ScrollSource, TestAppContext, TouchPhase, point, px,
};
use protocol::model::{BotState, Message, MessageKind, MessageStatus};
use protocol::wire::{MessagePage, method};
use serde_json::{Value, json};

use crate::model::state::{AppState, Conversation, ConversationStatus};
use crate::model::testing::FakeRpc;
use crate::ui::shell::route::{self, Route};
use crate::ui::store;
use crate::ui::testing::{app, bot, click, draw, node, room, state};

pub(super) fn message(id: &str, author: &str, body: &str, minute: usize) -> Message {
    Message {
        id: id.into(),
        conversation_id: "b1".into(),
        author: author.into(),
        kind: MessageKind::Text,
        body: body.into(),
        data: None,
        status: MessageStatus::Done,
        created_at: format!(
            "2026-11-15T{:02}:{:02}:00.000Z",
            8 + minute / 60,
            minute % 60
        ),
    }
}

pub(super) fn with(kind: MessageKind, data: Value, mut message: Message) -> Message {
    message.kind = kind;
    message.data = data.as_object().cloned();
    message
}

/// A turn of `count` messages, yours and Forge's in turn.
pub(super) fn turns(count: usize) -> Vec<Message> {
    (0..count)
        .map(|n| {
            let author = if n % 2 == 0 { "you" } else { "b1" };
            message(&format!("m{n}"), author, &format!("Message {n}"), n)
        })
        .collect()
}

/// Forge's chat, loaded with `messages`.
pub(super) fn chat(messages: Vec<Message>, has_more: bool) -> AppState {
    let mut state = state(vec![bot("b1", "Forge", BotState::Idle)], vec![], vec![]);
    state.conversations.insert(
        "b1".into(),
        Conversation {
            status: ConversationStatus::Ready,
            messages,
            has_more,
            pending: Vec::new(),
        },
    );
    state
}

pub(super) fn calls_to(rpc: &FakeRpc, name: &str) -> Vec<Value> {
    rpc.calls()
        .into_iter()
        .filter(|(method, _)| *method == name)
        .map(|(_, params)| params)
        .collect()
}

#[gpui::test]
fn opens_on_the_newest_page_and_loads_it_once(cx: &mut TestAppContext) {
    let page = turns(3);
    let rpc = FakeRpc::new().on::<method::ChatHistory>(move |_| {
        Ok(MessagePage {
            messages: page.clone(),
            has_more: false,
        })
    });
    let ready = state(vec![bot("b1", "Forge", BotState::Idle)], vec![], vec![]);
    let (cx, calls) = app(cx, Route::Chat("b1".into()), ready, rpc);
    draw(cx);
    draw(cx);
    assert!(node("bubble.m0").is_some(), "your first message shows");
    assert!(node("prose.m1").is_some(), "Forge's reply shows");
    let history = calls_to(&calls, "chat.history");
    assert_eq!(history.len(), 1, "one load: {history:?}");
    assert_eq!(history[0]["botId"], "b1");
    assert!(history[0].get("before").is_none(), "the newest page");
}

#[gpui::test]
fn a_long_thread_sits_at_the_bottom_and_draws_only_what_shows(cx: &mut TestAppContext) {
    let (cx, _) = app(
        cx,
        Route::Chat("b1".into()),
        chat(turns(300), false),
        FakeRpc::new(),
    );
    draw(cx);
    assert!(node("bubble.m298").is_some(), "the newest of yours shows");
    assert!(node("prose.m299").is_some(), "and the reply under it");
    assert!(node("bubble.m0").is_none(), "the oldest isn't drawn");
    let thread = cx.debug_bounds("chat.thread").unwrap();
    let last = cx.debug_bounds("prose.m299").unwrap();
    assert!(
        thread.bottom() - last.bottom() < px(48.),
        "bottom-anchored: {last:?} in {thread:?}"
    );
}

#[gpui::test]
fn your_own_message_always_comes_into_view(cx: &mut TestAppContext) {
    let (cx, _) = app(
        cx,
        Route::Chat("b1".into()),
        chat(turns(300), false),
        FakeRpc::new(),
    );
    draw(cx);
    let thread = cx.debug_bounds("screen.chat").unwrap().center();
    cx.simulate_event(ScrollEvent {
        position: thread,
        delta: ScrollDelta::Pixels(point(px(0.), px(6000.))),
        modifiers: Modifiers::none(),
        touch_phase: TouchPhase::Moved,
        source: ScrollSource::Pointer,
    });
    draw(cx);
    assert!(
        node("prose.m299").is_none(),
        "scrolled up, away from the newest"
    );
    cx.update(|_, cx| {
        store::update(cx, |state| {
            let messages = &mut state.conversations.get_mut("b1").unwrap().messages;
            messages.push(message("m300", "b1", "A reply you scrolled away from", 300));
            true
        });
    });
    draw(cx);
    assert!(
        node("prose.m300").is_none(),
        "an agent's message doesn't pull you down"
    );
    cx.update(|_, cx| {
        store::update(cx, |state| {
            let messages = &mut state.conversations.get_mut("b1").unwrap().messages;
            messages.push(message("m301", "you", "Also run clippy.", 301));
            true
        });
    });
    draw(cx);
    draw(cx);
    assert!(
        node("bubble.m301").is_some(),
        "your own message brings the thread to the bottom"
    );
}

#[gpui::test]
fn the_older_page_loads_when_the_top_is_in_reach(cx: &mut TestAppContext) {
    let older = vec![message("m-1", "b1", "An older reply", 0)];
    let rpc = FakeRpc::new().on::<method::ChatHistory>(move |_| {
        Ok(MessagePage {
            messages: older.clone(),
            has_more: false,
        })
    });
    let (cx, calls) = app(cx, Route::Chat("b1".into()), chat(turns(4), true), rpc);
    draw(cx);
    draw(cx);
    draw(cx);
    let history = calls_to(&calls, "chat.history");
    assert_eq!(history.len(), 1, "one older page: {history:?}");
    assert_eq!(
        history[0]["before"], "m0",
        "the page before the oldest message"
    );
    assert!(node("prose.m-1").is_some(), "the older reply shows above");
}

#[gpui::test]
fn an_empty_chat_says_the_agent_is_ready(cx: &mut TestAppContext) {
    let _ = app(
        cx,
        Route::Chat("b1".into()),
        chat(Vec::new(), false),
        FakeRpc::new(),
    );
    assert_eq!(node("chat.empty").unwrap().text, "Forge is ready");
}

#[gpui::test]
fn a_chat_that_didnt_load_offers_retry(cx: &mut TestAppContext) {
    let ready = state(vec![bot("b1", "Forge", BotState::Idle)], vec![], vec![]);
    let (cx, calls) = app(cx, Route::Chat("b1".into()), ready, FakeRpc::new());
    draw(cx);
    assert_eq!(
        node("chat.failed.text").unwrap().text,
        "Couldn't load this chat."
    );
    click(cx, "chat.failed.retry");
    draw(cx);
    assert_eq!(calls_to(&calls, "chat.history").len(), 2, "loaded again");
}

#[gpui::test]
fn a_deleted_agent_has_no_chat(cx: &mut TestAppContext) {
    let ready = state(vec![bot("b1", "Forge", BotState::Idle)], vec![], vec![]);
    let (cx, _) = app(cx, Route::Chat("gone".into()), ready, FakeRpc::new());
    draw(cx);
    assert_eq!(cx.update(|_, cx| route::current(cx)), Route::Agents);
}

#[gpui::test]
fn a_reply_says_thinking_until_its_first_word_and_a_blank_one_shows_nothing(
    cx: &mut TestAppContext,
) {
    let mut typing = message("m1", "b1", "", 1);
    typing.status = MessageStatus::Streaming;
    let mut blank = message("m2", "b1", "\n\n", 2);
    blank.status = MessageStatus::Done;
    let (cx, _) = app(
        cx,
        Route::Chat("b1".into()),
        chat(vec![message("m0", "you", "Hi", 0), typing, blank], false),
        FakeRpc::new(),
    );
    assert!(
        node("thinking.m1").is_some(),
        "a reply with no words yet says Thinking"
    );
    assert!(
        node("prose.m2").is_none() && node("thinking.m2").is_none(),
        "a blank reply shows nothing"
    );
    cx.update(|_, cx| {
        store::update(cx, |state| {
            let messages = &mut state.conversations.get_mut("b1").unwrap().messages;
            messages[1].body = "**Done.**".into();
            true
        });
    });
    draw(cx);
    assert!(
        node("prose.m1").is_some() && node("thinking.m1").is_none(),
        "its words replace Thinking"
    );
}

#[gpui::test]
fn an_error_with_retry_runs_the_work_again(cx: &mut TestAppContext) {
    let error = with(
        MessageKind::Error,
        json!({ "retryMessageId": "m0" }),
        message("m1", "system", "Codex stopped unexpectedly.", 1),
    );
    let rpc = FakeRpc::new().on::<method::ChatRetry>(|_| Ok(message("m0", "you", "Hi", 0)));
    let (cx, calls) = app(
        cx,
        Route::Chat("b1".into()),
        chat(vec![message("m0", "you", "Hi", 0), error], false),
        rpc,
    );
    click(cx, "error.m1.retry");
    draw(cx);
    let retries = calls_to(&calls, "chat.retry");
    assert_eq!(retries.len(), 1);
    assert_eq!(retries[0]["messageId"], "m0");
}

#[gpui::test]
fn a_room_answer_opens_its_room(cx: &mut TestAppContext) {
    let answer = with(
        MessageKind::Handoff,
        json!({ "roomMessageId": "p1", "roomId": "r 1" }),
        message("m1", "b1", "Answered in Growth", 1),
    );
    // The room exists: the room screen sends an unknown one back to Rooms.
    let mut state = chat(vec![answer], false);
    state.rooms.push(room("r 1", "Growth", &["b1"]));
    let (cx, _) = app(cx, Route::Chat("b1".into()), state, FakeRpc::new());
    assert_eq!(node("handoff.m1").unwrap().text, "Answered in Growth");
    click(cx, "handoff.m1");
    assert_eq!(
        cx.update(|_, cx| route::current(cx)),
        Route::Room("r 1".into())
    );
}

#[gpui::test]
fn pause_asks_the_daemon(cx: &mut TestAppContext) {
    let paused = bot("b1", "Forge", BotState::Paused);
    let rpc = FakeRpc::new().on::<method::BotsPause>(move |_| Ok(paused.clone()));
    let (cx, calls) = app(cx, Route::Chat("b1".into()), chat(turns(2), false), rpc);
    assert_eq!(node("chat.b1.name").unwrap().text, "Forge");
    click(cx, "chat.b1.pause");
    draw(cx);
    let pauses = calls_to(&calls, "bots.pause");
    assert_eq!(pauses.len(), 1);
    assert_eq!(pauses[0], json!({ "id": "b1", "paused": true }));
}

/// chat-header.test.tsx's desktop case: the state beside the name and the panel button; More says whether its menu is
/// open (M4 review C-N3).
#[gpui::test]
fn the_header_shows_the_state_the_panel_button_and_whether_more_is_open(cx: &mut TestAppContext) {
    let mut state = chat(turns(2), false);
    state.bots[0].state = BotState::Working;
    let (cx, _) = app(cx, Route::Chat("b1".into()), state, FakeRpc::new());
    assert_eq!(node("chat.b1.state").unwrap().text, "Working");
    assert_eq!(node("chat.b1.panel").unwrap().text, "Show the panel");
    assert_eq!(node("chat.b1.more.open").unwrap().expanded, Some(false));
    click(cx, "chat.b1.more.open");
    draw(cx);
    assert_eq!(
        node("chat.b1.more.open").unwrap().expanded,
        Some(true),
        "its menu is open"
    );
}

/// M2.M2 review I1: on a Mac the header's name column moves the window, and none of its buttons lies in it, so each
/// keeps its click; on Windows the header moves nothing (the caption bar does).
#[gpui::test]
fn a_mac_chat_header_moves_the_window_from_its_name_not_its_buttons(cx: &mut TestAppContext) {
    cx.update(|cx| cx.set_global(crate::ui::shell::Chrome::Mac));
    let (cx, _) = app(
        cx,
        Route::Chat("b1".into()),
        chat(turns(2), false),
        FakeRpc::new(),
    );
    assert!(node("chat.b1.pause").is_some() && node("chat.b1.panel").is_some());
    let (areas, inside) = crate::ui::testing::drag_areas(cx, &["chat.b1.drag"]);
    assert_eq!(areas.len(), 1, "the name's column is a handle");
    assert!(inside.is_empty(), "no button in it: {inside:?}");
}

#[gpui::test]
fn a_windows_chat_header_moves_nothing(cx: &mut TestAppContext) {
    cx.update(|cx| cx.set_global(crate::ui::shell::Chrome::Windows));
    let (cx, _) = app(
        cx,
        Route::Chat("b1".into()),
        chat(turns(2), false),
        FakeRpc::new(),
    );
    let (areas, _) = crate::ui::testing::drag_areas(cx, &["chat.b1.drag"]);
    assert!(areas.is_empty());
}

mod exchange_view {
    use super::*;
    use protocol::wire::ExchangeView;

    fn handoff() -> Message {
        with(
            MessageKind::Handoff,
            json!({ "exchangeId": "x1", "fromBotId": "b1", "toBotId": "b2", "messages": 2, "status": "replied" }),
            message("m1", "b1", "Does the bundled SQLite match?", 1),
        )
    }

    fn team() -> AppState {
        let mut state = chat(vec![handoff()], false);
        state.bots.push(bot("b2", "Scout", BotState::Idle));
        // Everyone, which Open room goes to.
        let mut everyone = room("team", "Everyone", &["b1", "b2"]);
        everyone.everyone = true;
        state.rooms.push(everyone);
        state
    }

    fn exchanges() -> FakeRpc {
        FakeRpc::new()
            .on::<method::ExchangesGet>(|_| {
                let mut asked = message("e1", "b1", "Does the bundled SQLite match?", 1);
                asked.conversation_id = "x1".into();
                let mut answer = message("e2", "b2", "Yes, both are 3.50.", 2);
                answer.conversation_id = "x1".into();
                Ok(serde_json::from_value::<ExchangeView>(json!({
                    "messages": [asked, answer],
                    "hasMore": false,
                    "exchange": {
                        "id": "x1", "fromBotId": "b1", "toBotId": "b2", "request": "Does the bundled SQLite match?",
                        "reply": "Yes, both are 3.50.", "status": "replied",
                        "createdAt": "2026-11-15T08:01:00.000Z", "repliedAt": "2026-11-15T08:02:00.000Z"
                    }
                }))
                .unwrap())
            })
            .on::<method::RoomPost>(|_| Ok(message("p1", "you", "posted", 3)))
    }

    #[gpui::test]
    fn view_thread_opens_the_exchange_beside_the_chat(cx: &mut TestAppContext) {
        let (cx, calls) = app(cx, Route::Chat("b1".into()), team(), exchanges());
        click(cx, "exchange.x1.open");
        draw(cx);
        draw(cx);
        assert_eq!(node("exchange.x1.title").unwrap().text, "Forge asked Scout");
        assert!(
            node("bubble.e1").is_none() && node("prose.e2").is_some(),
            "the exchange's messages"
        );
        assert!(!calls_to(&calls, "exchanges.get").is_empty());
        assert_eq!(
            node("chat.b1.panel").unwrap().text,
            "Hide the panel",
            "the panel button closes it"
        );
    }

    /// The README screenshot run's bug, for an exchange: at 1000 x 700 the chat can't keep its 480 beside it, so the
    /// exchange lies over the chat as a sheet instead of squeezing it. As a sheet it says so, has the keyboard, keeps Tab
    /// inside, and Escape closes it, the keyboard back on View thread.
    #[gpui::test]
    fn at_1000_by_700_the_exchange_lies_over_the_chat(cx: &mut TestAppContext) {
        let (cx, _) = app(cx, Route::Chat("b1".into()), team(), exchanges());
        cx.simulate_resize(gpui::size(px(1000.), px(700.)));
        draw(cx);
        keys::tab_to(cx, "exchange.x1.open");
        cx.simulate_keystrokes("enter");
        draw(cx);
        draw(cx);
        let view = node("exchange.x1.view").expect("the exchange is open");
        let chat = node("screen.chat").expect("the chat");
        assert!(
            chat.bounds.width >= 480.,
            "the chat keeps its width: {:?}",
            chat.bounds
        );
        assert!(
            view.bounds.x > chat.bounds.x
                && view.bounds.x + view.bounds.width <= chat.bounds.x + chat.bounds.width + 0.5,
            "the exchange lies over the chat's right: {:?} over {:?}",
            view.bounds,
            chat.bounds
        );
        assert_eq!(view.text, "Exchange, covers the chat");
        assert!(view.focused, "the keyboard went into the sheet");
        crate::ui::testing::tab_stays_in(cx, 6, |id| {
            id.starts_with("exchange.x1.") && id != "exchange.x1.open"
        });
        keys::tab_to(cx, "exchange.x1.close");
        cx.simulate_keystrokes("escape");
        draw(cx);
        assert!(node("exchange.x1.view").is_none(), "Escape closed it");
        assert!(
            node("exchange.x1.open").unwrap().focused,
            "the keyboard is back on View thread"
        );
    }

    #[gpui::test]
    fn replies_in_everyone_with_both_agents_mentioned(cx: &mut TestAppContext) {
        let (cx, calls) = app(cx, Route::Chat("b1".into()), team(), exchanges());
        click(cx, "exchange.x1.open");
        draw(cx);
        draw(cx);
        assert_eq!(
            node("exchange.x1.reply").unwrap().text,
            "Ask both agents in Everyone"
        );
        assert_eq!(
            node("exchange.x1.recipients").unwrap().text,
            "Reply recipients"
        );
        click(cx, "exchange.x1.reply");
        cx.simulate_input("Compare sqlite_master too.");
        cx.simulate_keystrokes("enter");
        draw(cx);
        let posts = calls_to(&calls, "room.post");
        assert_eq!(posts.len(), 1, "{posts:?}");
        assert_eq!(posts[0]["roomId"], "team");
        assert_eq!(posts[0]["text"], "@Forge @Scout Compare sqlite_master too.");
        assert_eq!(
            node("exchange.x1.posted").unwrap().text,
            "Posted in Everyone."
        );
        click(cx, "exchange.x1.room");
        assert_eq!(
            cx.update(|_, cx| route::current(cx)),
            Route::Room("team".into())
        );
    }

    #[gpui::test]
    fn closing_the_exchange_forgets_it(cx: &mut TestAppContext) {
        let (cx, _) = app(cx, Route::Chat("b1".into()), team(), exchanges());
        click(cx, "exchange.x1.open");
        draw(cx);
        draw(cx);
        assert!(cx.update(|_, cx| store::state(cx).conversations.contains_key("x1")));
        click(cx, "exchange.x1.close");
        draw(cx);
        assert!(node("exchange.x1.view").is_none());
        assert!(
            !cx.update(|_, cx| store::state(cx).conversations.contains_key("x1")),
            "forgotten"
        );
        // The header's panel button closes an open exchange too.
        click(cx, "exchange.x1.open");
        draw(cx);
        click(cx, "chat.b1.panel");
        draw(cx);
        assert!(node("exchange.x1.view").is_none());
    }
}

/// T4.4: a shared file's card, the viewer reading a Markdown file through the transfer, and the card offline.
mod file_card {
    use super::*;
    use base64::Engine as _;
    use protocol::attachments::{AttachmentChunk, AttachmentInfo, AttachmentOpen};
    use protocol::wire::Empty;

    use crate::model::state::Connection;

    /// The protocol wants a UUID.
    const FILE_ID: &str = "7d3f5b1e-2c4a-4e6b-9f80-1a2b3c4d5e6f";

    fn shared(name: &str, size: u64, content_type: &str) -> AppState {
        let file = with(
            MessageKind::File,
            json!({
                "path": format!(r"D:\Shared\{name}"), "name": name, "size": size,
                "attachmentId": FILE_ID, "contentType": content_type
            }),
            message("m1", "b1", "", 1),
        );
        chat(vec![file], false)
    }

    /// The daemon's side of one Markdown file: open, read in chunks as asked, close.
    fn serving(text: &'static str) -> FakeRpc {
        let size = text.len() as u64;
        FakeRpc::new()
            .on::<method::AttachmentsOpen>(move |_| {
                Ok(AttachmentOpen {
                    transfer_id: "t1".into(),
                    attachment: AttachmentInfo {
                        id: FILE_ID.into(),
                        host_id: "h1".into(),
                        name: "notes.md".into(),
                        size,
                        content_type: "text/markdown".into(),
                        sha256: "rev".into(),
                    },
                    chunk_bytes: 262_144,
                    expires_at: "2026-11-15T09:00:00.000Z".into(),
                })
            })
            .on::<method::AttachmentsRead>(move |params| {
                let offset = params["offset"].as_u64().unwrap();
                let end = (offset + params["length"].as_u64().unwrap()).min(size);
                let bytes = &text.as_bytes()[offset as usize..end as usize];
                Ok(AttachmentChunk {
                    transfer_id: "t1".into(),
                    revision: "rev".into(),
                    offset,
                    bytes: base64::engine::general_purpose::STANDARD.encode(bytes),
                    eof: end == size,
                })
            })
            .on::<method::AttachmentsClose>(|_| Ok(Empty {}))
    }

    #[gpui::test]
    fn a_shared_file_is_a_card_with_its_actions(cx: &mut TestAppContext) {
        let (cx, _) = app(
            cx,
            Route::Chat("b1".into()),
            shared("report.pdf", 2_516_582, "application/pdf"),
            FakeRpc::new(),
        );
        draw(cx);
        assert_eq!(node("file.m1.0").unwrap().text, "report.pdf");
        assert_eq!(
            node("file.m1.0.preview").unwrap().text,
            "Preview report.pdf"
        );
        assert_eq!(
            node("file.m1.0.download").unwrap().text,
            "Download report.pdf"
        );
        assert_eq!(
            node("file.m1.0.folder").unwrap().text,
            "Show report.pdf in its folder",
            "on this PC, the file's folder"
        );
    }

    #[gpui::test]
    fn the_viewer_reads_a_markdown_file_and_closes_its_transfer_with_it(cx: &mut TestAppContext) {
        let (cx, calls) = app(
            cx,
            Route::Chat("b1".into()),
            shared("notes.md", 26, "text/markdown"),
            serving("# Plan\n\nShip **T4.4** now."),
        );
        draw(cx);
        click(cx, "file.m1.0.preview");
        draw(cx);
        draw(cx);
        assert!(node("file.m1.0.viewer").is_some(), "the viewer is open");
        assert!(
            node("file.m1.0.viewer.status").is_none() && node("file.m1.0.viewer.problem").is_none(),
            "and its section is read"
        );
        let opens = calls_to(&calls, "attachments.open");
        assert_eq!(
            opens,
            [json!({ "messageId": "m1", "attachmentIndex": 0, "attachmentId": FILE_ID })]
        );
        assert_eq!(calls_to(&calls, "attachments.read")[0]["offset"], 0);
        assert!(calls_to(&calls, "attachments.close").is_empty());
        cx.simulate_keystrokes("escape");
        draw(cx);
        assert!(node("file.m1.0.viewer").is_none(), "Escape closes it");
        assert_eq!(
            calls_to(&calls, "attachments.close"),
            [json!({ "transferId": "t1" })],
            "and its transfer with it"
        );
    }

    /// The dialog fit (every dialog's check): the file shows whole in the viewer's body, however many lines its name takes
    /// in the title, with Expand and Download pinned under it, at its size and expanded (release review m3).
    #[gpui::test]
    fn dialog_fits_the_viewer(cx: &mut TestAppContext) {
        let (cx, _) = app(
            cx,
            Route::Chat("b1".into()),
            shared(
                "Harbour team quarterly planning review with every appendix and the minutes.md",
                26,
                "text/markdown",
            ),
            serving("# Plan\n\nShip **T4.4** now."),
        );
        draw(cx);
        click(cx, "file.m1.0.preview");
        draw(cx);
        let parts = [
            "file.m1.0.viewer",
            "file.m1.0.viewer.expand",
            "file.m1.0.viewer.download",
        ];
        crate::ui::testing::dialog_fits(cx, &parts);
        // Expand and Download are the dialog's actions, pinned under the file (release review m3).
        let file = node("file.m1.0.viewer").expect("the file");
        for id in ["file.m1.0.viewer.expand", "file.m1.0.viewer.download"] {
            let action = node(id).unwrap_or_else(|| panic!("{id} is drawn"));
            assert!(
                action.bounds.y >= file.bounds.y + file.bounds.height,
                "{id} sits under the file: {:?}, {:?}",
                action.bounds,
                file.bounds
            );
        }
        click(cx, "file.m1.0.viewer.expand");
        crate::ui::testing::dialog_fits(cx, &parts);
    }

    #[gpui::test]
    fn offline_the_card_says_why_it_cannot_download(cx: &mut TestAppContext) {
        let mut state = shared("report.pdf", 2_516_582, "application/pdf");
        state.connection = Connection::Reconnecting;
        let (cx, calls) = app(cx, Route::Chat("b1".into()), state, FakeRpc::new());
        draw(cx);
        assert!(
            !node("file.m1.0.preview").unwrap().enabled,
            "no preview offline"
        );
        click(cx, "file.m1.0.download");
        draw(cx);
        assert_eq!(
            node("file.m1.0.status").unwrap().text,
            "The file host is offline. Reconnect to download it."
        );
        let asked: Vec<&str> = calls.calls().into_iter().map(|(name, _)| name).collect();
        assert!(
            !asked.iter().any(|name| name.starts_with("attachments.")),
            "nothing asked of the file host: {asked:?}"
        );
        assert_eq!(
            node("file.m1.0.preview").unwrap().text,
            "Preview report.pdf, unavailable",
            "M4 review C3: an unavailable Preview says so"
        );
    }

    use std::sync::{Arc, Mutex};
    use std::time::Duration;

    use client::RpcError;
    use desktop_host::sha2::{Digest as _, Sha256};
    use gpui::{Image, ImageFormat, VisualTestContext};
    use protocol::wire::ErrorCode;

    /// A 1 x 1 PNG and a still 1 x 1 GIF, real enough for GPUI's decoder.
    const PNG: &str = "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mNkYPhfDwAChwGA60e6kgAAAABJRU5ErkJggg==";
    const STILL_GIF: &str = "R0lGODlhAQABAIAAAP///wAAACH5BAEAAAAALAAAAAABAAEAAAICRAEAOw==";

    fn decoded(text: &str) -> Vec<u8> {
        base64::engine::general_purpose::STANDARD
            .decode(text)
            .unwrap()
    }

    /// A 64 x 64 GIF of three frames, which no decoder is given.
    fn animated_gif() -> Vec<u8> {
        let mut gif = b"GIF89a".to_vec();
        gif.extend_from_slice(&[64, 0, 64, 0, 0x80, 0, 0, 0, 0, 0, 255, 255, 255]);
        for _ in 0..3 {
            gif.extend_from_slice(&[0x2C, 0, 0, 0, 0, 64, 0, 64, 0, 0, 2, 2, 0x4C, 0x01, 0]);
        }
        gif.push(0x3B);
        gif
    }

    fn sha256(bytes: &[u8]) -> String {
        format!("{:x}", Sha256::digest(bytes))
    }

    /// The live runtime the app's file work runs on, for the test's life.
    fn runtime(cx: &mut VisualTestContext) -> tokio::runtime::Runtime {
        let runtime = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(1)
            .enable_all()
            .build()
            .unwrap();
        let handle = runtime.handle().clone();
        cx.update(|_, cx| cx.set_global(crate::live::Tokio(handle)));
        // The runtime's threads (a save's file writes) wake the app's tasks from outside the test's executor.
        cx.executor().allow_parking();
        runtime
    }

    /// Draws until `done`, giving the runtime's threads time: their wakes come from outside the test's executor.
    fn until(cx: &mut VisualTestContext, what: &str, mut done: impl FnMut() -> bool) {
        for _ in 0..300 {
            draw(cx);
            if done() {
                return;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        panic!("timed out: {what}");
    }

    /// Shared files in Forge's chat: one file message each, `(message id, name, content type, bytes)`.
    fn files_chat(files: &[(&str, &str, &str, &[u8])]) -> AppState {
        let messages = files
            .iter()
            .enumerate()
            .map(|(at, (id, name, content_type, bytes))| {
                with(
                    MessageKind::File,
                    json!({
                        "path": format!(r"D:\Shared\{name}"), "name": name, "size": bytes.len(),
                        "attachmentId": FILE_ID, "contentType": content_type
                    }),
                    message(id, "b1", "", at),
                )
            })
            .collect();
        chat(messages, false)
    }

    /// The files a fake host serves: (message id, name, content type, bytes).
    type Served = Arc<Vec<(String, String, String, Vec<u8>)>>;

    /// The daemon's side of shared files, by message id: metadata, open, read in chunks, close. At most two transfers
    /// are open at once, as the daemon allows; a third is refused as busy. The pair is (open now, most open at once).
    fn host(files: &[(&str, &str, &str, &[u8])]) -> (FakeRpc, Arc<Mutex<(usize, usize)>>) {
        let served: Served = Arc::new(
            files
                .iter()
                .map(|(id, name, kind, bytes)| {
                    (
                        id.to_string(),
                        name.to_string(),
                        kind.to_string(),
                        bytes.to_vec(),
                    )
                })
                .collect(),
        );
        let leases = Arc::new(Mutex::new((0usize, 0usize)));
        let info = |served: &Served, id: &str| {
            let (_, name, kind, bytes) = served.iter().find(|(known, ..)| known == id).unwrap();
            AttachmentInfo {
                id: FILE_ID.into(),
                host_id: "h1".into(),
                name: name.clone(),
                size: bytes.len() as u64,
                content_type: kind.clone(),
                sha256: sha256(bytes),
            }
        };
        let (opening, reading, metadata) = (served.clone(), served.clone(), served);
        let (opened, closed) = (leases.clone(), leases.clone());
        let rpc = FakeRpc::new()
            .on::<method::AttachmentsMetadata>(move |params| {
                Ok(info(&metadata, params["messageId"].as_str().unwrap()))
            })
            .on::<method::AttachmentsOpen>(move |params| {
                let mut leases = opened.lock().unwrap();
                if leases.0 >= 2 {
                    return Err(RpcError::Daemon {
                        code: ErrorCode::Busy,
                        message: "Two file transfers are already active".into(),
                    });
                }
                leases.0 += 1;
                leases.1 = leases.1.max(leases.0);
                let id = params["messageId"].as_str().unwrap();
                Ok(AttachmentOpen {
                    transfer_id: id.into(),
                    attachment: info(&opening, id),
                    chunk_bytes: 262_144,
                    expires_at: "2026-11-15T09:00:00.000Z".into(),
                })
            })
            .on::<method::AttachmentsRead>(move |params| {
                let id = params["transferId"].as_str().unwrap();
                let (.., bytes) = reading.iter().find(|(known, ..)| known == id).unwrap();
                let offset = params["offset"].as_u64().unwrap();
                let end = (offset + params["length"].as_u64().unwrap()).min(bytes.len() as u64);
                Ok(AttachmentChunk {
                    transfer_id: id.into(),
                    revision: sha256(bytes),
                    offset,
                    bytes: base64::engine::general_purpose::STANDARD
                        .encode(&bytes[offset as usize..end as usize]),
                    eof: end == bytes.len() as u64,
                })
            })
            .on::<method::AttachmentsClose>(move |_| {
                let mut leases = closed.lock().unwrap();
                leases.0 = leases.0.saturating_sub(1);
                Ok(Empty {})
            });
        (rpc, leases)
    }

    /// M4 review C1: a reply quoted twenty thousand deep draws as plain text; parsed as written it was a stack overflow,
    /// which no guard catches, and the chat aborted the app on every open.
    #[gpui::test]
    fn a_reply_nested_thousands_deep_draws_as_text(cx: &mut TestAppContext) {
        let deep = format!("{}hello", ">".repeat(20_000));
        let state = chat(vec![message("m1", "b1", &deep, 1)], false);
        let (cx, _) = app(cx, Route::Chat("b1".into()), state, FakeRpc::new());
        draw(cx);
        assert!(node("prose.m1").is_some(), "the reply is drawn");
    }

    /// M4 review M1 (`file-viewer-download.test.tsx`: "retires a background thumbnail before opening the explicit
    /// viewer"): three image cards read their thumbnails one at a time, and a preview opened meanwhile isn't refused
    /// by the daemon's two-transfer limit.
    #[gpui::test]
    fn three_thumbnails_and_a_preview_share_the_two_transfers(cx: &mut TestAppContext) {
        let png = decoded(PNG);
        let files: [(&str, &str, &str, &[u8]); 3] = [
            ("m1", "one.png", "image/png", &png),
            ("m2", "two.png", "image/png", &png),
            ("m3", "three.png", "image/png", &png),
        ];
        let (rpc, leases) = host(&files);
        let (cx, _) = app(cx, Route::Chat("b1".into()), files_chat(&files), rpc);
        let _runtime = runtime(cx);
        draw(cx);
        click(cx, "file.m2.0.preview");
        until(cx, "the preview", || {
            node("file.m2.0.viewer.image").is_some() || node("file.m2.0.viewer.problem").is_some()
        });
        assert!(
            node("file.m2.0.viewer.problem").is_none(),
            "the preview wasn't refused"
        );
        // The thumbnails held back while it was open; they all come once it closes.
        cx.simulate_keystrokes("escape");
        until(cx, "all three thumbnails", || {
            ["m1", "m2", "m3"]
                .iter()
                .all(|id| node(&format!("file.{id}.0.thumbnail")).is_some())
        });
        assert!(
            leases.lock().unwrap().1 <= 2,
            "never more than two transfers"
        );
    }

    /// M4 review M3: a card's thumbnail outlives the card: scrolled away and back (here, its message gone and back),
    /// it isn't read again.
    #[gpui::test]
    fn a_card_scrolled_away_and_back_reads_its_thumbnail_once(cx: &mut TestAppContext) {
        let png = decoded(PNG);
        let files: [(&str, &str, &str, &[u8]); 1] = [("m1", "one.png", "image/png", &png)];
        let (rpc, _) = host(&files);
        let state = files_chat(&files);
        let (cx, calls) = app(cx, Route::Chat("b1".into()), state.clone(), rpc);
        let _runtime = runtime(cx);
        until(cx, "the thumbnail", || {
            node("file.m1.0.thumbnail").is_some()
        });
        let kept = state.conversations["b1"].messages.clone();
        cx.update(|_, cx| {
            store::update(cx, |state| {
                state.conversations.get_mut("b1").unwrap().messages =
                    vec![message("m9", "b1", "Moved on.", 9)];
                true
            })
        });
        draw(cx);
        assert!(node("file.m1.0").is_none(), "the card is gone");
        cx.update(|_, cx| {
            store::update(cx, |state| {
                state.conversations.get_mut("b1").unwrap().messages = kept;
                true
            })
        });
        until(cx, "the card back", || {
            node("file.m1.0.thumbnail").is_some()
        });
        assert_eq!(calls_to(&calls, "attachments.open").len(), 1, "read once");
    }

    /// M4 review C2: an animated GIF is never decoded, neither for its thumbnail nor in the viewer, which says it's too
    /// large to preview; a still GIF still shows.
    #[gpui::test]
    fn an_animated_gif_is_refused_and_a_still_one_shows(cx: &mut TestAppContext) {
        let (animated, still) = (animated_gif(), decoded(STILL_GIF));
        let files: [(&str, &str, &str, &[u8]); 2] = [
            ("m1", "moving.gif", "image/gif", &animated),
            ("m2", "still.gif", "image/gif", &still),
        ];
        let (rpc, _) = host(&files);
        let (cx, _) = app(cx, Route::Chat("b1".into()), files_chat(&files), rpc);
        let _runtime = runtime(cx);
        until(cx, "the still GIF's thumbnail", || {
            node("file.m2.0.thumbnail").is_some()
        });
        assert!(
            node("file.m1.0.thumbnail").is_none(),
            "no thumbnail for the animation"
        );
        click(cx, "file.m1.0.preview");
        until(cx, "the viewer's answer", || {
            node("file.m1.0.viewer.problem").is_some()
        });
        assert_eq!(
            node("file.m1.0.viewer.problem").unwrap().text,
            "This image is too large to preview. Download is still available."
        );
    }

    /// M4 re-review R6: a picture refused for good (too large, or animated) isn't read again when the connection comes
    /// back.
    #[gpui::test]
    fn a_refused_thumbnail_is_not_read_again_after_a_reconnect(cx: &mut TestAppContext) {
        let animated = animated_gif();
        let files: [(&str, &str, &str, &[u8]); 1] = [("m1", "moving.gif", "image/gif", &animated)];
        let (rpc, _) = host(&files);
        let (cx, calls) = app(cx, Route::Chat("b1".into()), files_chat(&files), rpc);
        let _runtime = runtime(cx);
        until(cx, "the animation was read and refused", || {
            calls_to(&calls, "attachments.close").len() == 1
        });
        for connection in [Connection::Reconnecting, Connection::Ready] {
            cx.update(|_, cx| {
                store::update(cx, |state| {
                    state.connection = connection.clone();
                    true
                })
            });
            draw(cx);
        }
        for _ in 0..20 {
            draw(cx);
            std::thread::sleep(Duration::from_millis(10));
        }
        assert_eq!(
            calls_to(&calls, "attachments.open").len(),
            1,
            "not read again"
        );
        assert!(node("file.m1.0.thumbnail").is_none());
    }

    /// M4 re-review R3: a name past Windows' reach is suggested shortened, and the card says so; the person's own
    /// Cancel is a cancelled download.
    #[gpui::test]
    fn a_long_name_is_shortened_and_the_card_says_so(cx: &mut TestAppContext) {
        cx.update(|cx| cx.set_global(crate::ui::shell::Chrome::Windows));
        let name = format!("{}.pdf", "a".repeat(300));
        let (cx, _) = app(
            cx,
            Route::Chat("b1".into()),
            shared(&name, 10, "application/pdf"),
            FakeRpc::new(),
        );
        click(cx, "file.m1.0.download");
        assert!(cx.did_prompt_for_new_path());
        let status = || node("file.m1.0.status").map(|node| node.text);
        assert_eq!(
            status().as_deref(),
            Some("Choose where to save… Its name was shortened to fit Windows.")
        );
        cx.simulate_new_path_selection(|_| None);
        draw(cx);
        assert_eq!(status().as_deref(), Some("Download cancelled."));
    }

    /// M4 review P4: a file shared before the daemon linked its attachment draws its thumbnail once the link lands,
    /// with no scroll: the card reads its facts from the message each frame.
    #[gpui::test]
    fn a_card_takes_the_attachment_the_daemon_links_later(cx: &mut TestAppContext) {
        let png = decoded(PNG);
        let files: [(&str, &str, &str, &[u8]); 1] = [("m1", "chart.png", "image/png", &png)];
        let (rpc, _) = host(&files);
        let mut state = files_chat(&files);
        // As the daemon first shares it: no attachment and no type yet.
        let first = &mut state.conversations.get_mut("b1").unwrap().messages[0];
        let data = first.data.as_mut().unwrap();
        data.remove("attachmentId");
        data.remove("contentType");
        let (cx, _) = app(cx, Route::Chat("b1".into()), state, rpc);
        let _runtime = runtime(cx);
        draw(cx);
        assert!(node("file.m1.0.thumbnail").is_none(), "nothing to read yet");
        cx.update(|_, cx| {
            store::update(cx, |state| {
                let linked = &mut state.conversations.get_mut("b1").unwrap().messages[0];
                let data = linked.data.as_mut().unwrap();
                data.insert("attachmentId".into(), json!(FILE_ID));
                data.insert("contentType".into(), json!("image/png"));
                true
            })
        });
        until(cx, "the linked file's thumbnail", || {
            node("file.m1.0.thumbnail").is_some()
        });
    }

    /// M4 review M2: an image the viewer showed leaves GPUI's image cache when the viewer closes.
    #[gpui::test]
    fn closing_the_viewer_frees_its_image(cx: &mut TestAppContext) {
        let png = decoded(PNG);
        let files: [(&str, &str, &str, &[u8]); 1] = [("m1", "one.png", "image/png", &png)];
        let (rpc, _) = host(&files);
        let (cx, _) = app(cx, Route::Chat("b1".into()), files_chat(&files), rpc);
        let _runtime = runtime(cx);
        draw(cx);
        click(cx, "file.m1.0.preview");
        let shown = Arc::new(Image::from_bytes(ImageFormat::Png, png.clone()));
        until(cx, "the image drawn", || {
            node("file.m1.0.viewer.image").is_some()
        });
        for _ in 0..300 {
            if cx.update(|_, cx| shown.is_asset_cached(cx)) {
                break;
            }
            draw(cx);
            std::thread::sleep(Duration::from_millis(10));
        }
        assert!(
            cx.update(|_, cx| shown.is_asset_cached(cx)),
            "drawn, so cached"
        );
        cx.simulate_keystrokes("escape");
        draw(cx);
        assert!(node("file.m1.0.viewer").is_none());
        assert!(
            !cx.update(|_, cx| shown.is_asset_cached(cx)),
            "out of the cache"
        );
    }

    /// `file-card.test.tsx` ("offers local file reveal only while showing this PC") and `file-viewer-download.test.tsx`
    /// ("closes ... the document before starting a new download"): another PC's file has no Show in folder; the
    /// viewer's Download closes the preview, asks where to save and saves the file whole, verified.
    #[gpui::test]
    fn the_viewers_download_closes_it_and_saves_the_file(cx: &mut TestAppContext) {
        let png = decoded(PNG);
        let files: [(&str, &str, &str, &[u8]); 1] = [("m1", "one.png", "image/png", &png)];
        let (rpc, leases) = host(&files);
        let mut state = files_chat(&files);
        state.host = Some("pc-2".into());
        let (cx, calls) = app(cx, Route::Chat("b1".into()), state, rpc);
        let _runtime = runtime(cx);
        draw(cx);
        assert!(
            node("file.m1.0.folder").is_none(),
            "another PC's file has no folder here"
        );
        click(cx, "file.m1.0.preview");
        until(cx, "the preview", || {
            node("file.m1.0.viewer.image").is_some()
        });
        let folder = desktop_host::owner_safety::test_root().unwrap();
        let target = folder.path().join("one.png");
        click(cx, "file.m1.0.viewer.download");
        draw(cx);
        assert!(cx.did_prompt_for_new_path(), "it asks where to save");
        let answer = target.clone();
        cx.simulate_new_path_selection(move |_| Some(answer));
        until(cx, "the save", || {
            node("file.m1.0.status").is_some_and(|status| status.text == "Saved on this device.")
        });
        assert!(
            node("file.m1.0.viewer").is_none(),
            "the preview closed first"
        );
        assert_eq!(std::fs::read(&target).unwrap(), png, "the file, whole");
        assert!(leases.lock().unwrap().1 <= 2);
        let closes = calls_to(&calls, "attachments.close");
        assert!(
            closes.len() >= 2,
            "the preview's transfer and the download's both closed: {closes:?}"
        );
    }
}

/// The keyboard, as the modules below drive it.
mod keys {
    use gpui::VisualTestContext;

    use crate::ui::testing::{draw, node};

    /// Presses Tab until `id` has the focus.
    pub(super) fn tab_to(cx: &mut VisualTestContext, id: &str) {
        for _ in 0..80 {
            if node(id).is_some_and(|node| node.focused) {
                return;
            }
            cx.simulate_keystrokes("tab");
            draw(cx);
        }
        assert!(
            node(id).is_some_and(|node| node.focused),
            "Tab never reached {id}"
        );
    }

    /// The ids of the nodes with the focus.
    pub(super) fn focused() -> Vec<String> {
        crate::test_driver::nodes()
            .into_iter()
            .filter(|node| node.focused)
            .map(|node| node.id)
            .collect()
    }
}

/// M4 review A1: reaching the top asks for one older page, and for the next only once the top is reached again.
mod older_pages {
    use super::*;
    use gpui::VisualTestContext;

    /// A page from the day before, oldest first ("o0"), yours and Forge's in turn.
    fn day_before(count: usize) -> Vec<Message> {
        turns(count)
            .into_iter()
            .map(|mut older| {
                older.id = older.id.replacen('m', "o", 1);
                older.created_at = older.created_at.replace("2026-11-15", "2026-11-14");
                older
            })
            .collect()
    }

    /// Turns the wheel up as far as it goes, then draws.
    fn scroll_up(cx: &mut VisualTestContext) {
        let thread = cx.debug_bounds("chat.thread").unwrap().center();
        cx.simulate_event(ScrollEvent {
            position: thread,
            delta: ScrollDelta::Pixels(point(px(0.), px(100_000.))),
            modifiers: Modifiers::none(),
            touch_phase: TouchPhase::Moved,
            source: ScrollSource::Pointer,
        });
        draw(cx);
    }

    #[gpui::test]
    fn reaching_the_top_loads_one_page_and_the_next_only_at_the_top_again(cx: &mut TestAppContext) {
        let rpc = FakeRpc::new().on::<method::ChatHistory>(|params| {
            // The page before the messages the chat opened with has more before it; the one before that is empty.
            let more = params["before"] == "m0";
            Ok(MessagePage {
                messages: if more { day_before(60) } else { Vec::new() },
                has_more: more,
            })
        });
        let (cx, calls) = app(cx, Route::Chat("b1".into()), chat(turns(4), true), rpc);
        for _ in 0..4 {
            draw(cx);
        }
        let history = calls_to(&calls, "chat.history");
        assert_eq!(
            history.len(),
            1,
            "one page for one reach of the top: {history:?}"
        );
        assert_eq!(history[0]["before"], "m0");
        assert!(
            node("prose.m3").is_some() && node("bubble.o0").is_none(),
            "the page landed above what shows"
        );
        for _ in 0..40 {
            if calls_to(&calls, "chat.history").len() > 1 {
                break;
            }
            scroll_up(cx);
        }
        let history = calls_to(&calls, "chat.history");
        assert_eq!(history.len(), 2, "the top reached again: {history:?}");
        assert_eq!(
            history[1]["before"], "o0",
            "the page before the oldest loaded message"
        );
    }
}

/// M4 review A4: a card answered from the keyboard leaves the keyboard near: when its record takes its place, the focus
/// goes on to the composer's field, or the record keeps it; it never falls back to the window.
mod answered_card_focus {
    use super::*;

    #[gpui::test]
    fn approving_by_keys_keeps_the_keyboard_near(cx: &mut TestAppContext) {
        let card = with(
            MessageKind::Approval,
            json!({
                "approvalId": "a1", "tool": "Bash", "detail": "{\"command\":\"git push\"}", "status": "pending",
                "rule": null
            }),
            message("m1", "b1", "Forge wants to run a command", 1),
        );
        let rpc = FakeRpc::new().on::<method::ApprovalsRespond>(|_| {
            Ok(serde_json::from_value(json!({
                "id": "a1", "botId": "b1", "kind": "tool", "tool": "Bash", "summary": "Forge wants to run a command",
                "detail": "{\"command\":\"git push\"}", "rule": null, "payload": null, "status": "allowed",
                "messageId": "m1", "createdAt": "2026-11-15T08:01:00.000Z"
            }))
            .unwrap())
        });
        let (cx, calls) = app(cx, Route::Chat("b1".into()), chat(vec![card], false), rpc);
        keys::tab_to(cx, "approval.m1.approve");
        cx.simulate_keystrokes("enter");
        draw(cx);
        draw(cx);
        assert_eq!(calls_to(&calls, "approvals.respond").len(), 1);
        assert_eq!(
            node("approval.m1").unwrap().text,
            "Approved: Forge wants to run a command",
            "the record took the card's place"
        );
        assert!(
            !node("root").unwrap().focused,
            "the keyboard didn't fall back to the window"
        );
        assert_eq!(
            keys::focused(),
            ["composer.b1.field"],
            "on to the composer's field"
        );
    }
}

/// M4 review A4, A5, C4, A-N9: the exchange view gives the keyboard back to the "View thread" link that opened it, from
/// its x and by Escape.
mod exchange_focus {
    use super::*;
    use protocol::wire::ExchangeView;

    /// Forge's chat with its exchange with Scout, and the daemon's answer for that exchange.
    fn asked() -> (AppState, FakeRpc) {
        let handoff = with(
            MessageKind::Handoff,
            json!({ "exchangeId": "x1", "fromBotId": "b1", "toBotId": "b2", "messages": 0, "status": "replied" }),
            message("m1", "b1", "Does the bundled SQLite match?", 1),
        );
        let mut state = chat(vec![handoff], false);
        state.bots.push(bot("b2", "Scout", BotState::Idle));
        let rpc = FakeRpc::new().on::<method::ExchangesGet>(|_| {
            Ok(serde_json::from_value::<ExchangeView>(json!({
                "messages": [],
                "hasMore": false,
                "exchange": {
                    "id": "x1", "fromBotId": "b1", "toBotId": "b2", "request": "Does the bundled SQLite match?",
                    "reply": "Yes.", "status": "replied",
                    "createdAt": "2026-11-15T08:01:00.000Z", "repliedAt": "2026-11-15T08:02:00.000Z"
                }
            }))
            .unwrap())
        });
        (state, rpc)
    }

    #[gpui::test]
    fn its_x_gives_the_keyboard_back_to_view_thread(cx: &mut TestAppContext) {
        let (state, rpc) = asked();
        let (cx, _) = app(cx, Route::Chat("b1".into()), state, rpc);
        click(cx, "exchange.x1.open");
        draw(cx);
        assert_eq!(
            node("exchange.x1").unwrap().text,
            "Forge asked Scout, selected",
            "the open exchange's card says so"
        );
        click(cx, "exchange.x1.reply");
        assert!(
            node("exchange.x1.reply").unwrap().focused,
            "the reply field reports its focus"
        );
        click(cx, "exchange.x1.close");
        assert!(node("exchange.x1.view").is_none(), "closed");
        assert!(
            node("exchange.x1.open").unwrap().focused,
            "View thread has the keyboard again"
        );
        assert_eq!(node("exchange.x1").unwrap().text, "Forge asked Scout");
    }

    #[gpui::test]
    fn escape_closes_it_and_gives_the_keyboard_back(cx: &mut TestAppContext) {
        let (state, rpc) = asked();
        let (cx, _) = app(cx, Route::Chat("b1".into()), state, rpc);
        keys::tab_to(cx, "exchange.x1.open");
        cx.simulate_keystrokes("enter");
        draw(cx);
        assert!(node("exchange.x1.view").is_some(), "opened by keys");
        keys::tab_to(cx, "exchange.x1.close");
        cx.simulate_keystrokes("escape");
        draw(cx);
        assert!(node("exchange.x1.view").is_none(), "Escape closed it");
        assert!(
            node("exchange.x1.open").unwrap().focused,
            "and View thread has the keyboard again"
        );
    }

    /// M4 review A6: Ctrl+B with an exchange open closes only the exchange, as the header's panel button does.
    #[gpui::test]
    fn ctrl_b_closes_only_the_exchange(cx: &mut TestAppContext) {
        let (state, rpc) = asked();
        let (cx, _) = app(cx, Route::Chat("b1".into()), state, rpc);
        // Ctrl+B's app-level handler, as the app registers it (app.rs).
        cx.update(|_, cx| crate::ui::browser::init(cx));
        click(cx, "exchange.x1.open");
        draw(cx);
        assert!(node("exchange.x1.view").is_some());
        cx.simulate_keystrokes("ctrl-b");
        draw(cx);
        assert!(
            node("exchange.x1.view").is_none(),
            "Ctrl+B closed the exchange"
        );
        assert!(
            node("browser.panel").is_none(),
            "and opened no panel in its place"
        );
    }
}

/// motion.html "shared elements": opened from its Recents row by the pointer, the agent's avatar flies into the chat
/// header, the two ends hiding their own copies on the way; a key opens the chat with no flight.
mod shared_avatar {
    use super::*;
    use crate::ui::shell::data::{Recent, RecentKind, ShellData};
    use crate::ui::testing::next_frame;
    use gpui::VisualTestContext;
    use protocol::model::{BotColor, BotShape};

    fn forge_recent() -> Recent {
        Recent {
            id: "b1".into(),
            name: "Forge".into(),
            kind: RecentKind::Bot {
                color: BotColor::Blue,
                shape: BotShape::Hexagon,
                state: BotState::Idle,
            },
        }
    }

    fn agents_with_forge(cx: &mut TestAppContext) -> &mut VisualTestContext {
        let (cx, _) = app(cx, Route::Agents, chat(turns(2), false), FakeRpc::default());
        cx.update(|_, cx| cx.global_mut::<ShellData>().recents = vec![forge_recent()]);
        // An inactive window gets its frames at 30 fps by timer instead (gate condition 5).
        cx.update(|window, _| window.activate_window());
        draw(cx);
        draw(cx);
        cx
    }

    #[gpui::test]
    fn the_avatar_flies_from_its_row_into_the_chat_header(cx: &mut TestAppContext) {
        let cx = agents_with_forge(cx);
        click(cx, "sidebar.recent.b1");
        assert_eq!(
            cx.update(|_, cx| route::current(cx)),
            Route::Chat("b1".into())
        );
        let first = cx
            .debug_bounds("flight.avatar")
            .expect("the avatar takes off");
        let mut frames = 0;
        let mut last = first;
        while let Some(now) = cx.debug_bounds("flight.avatar") {
            last = now;
            assert!(next_frame(cx), "it flies frame by frame");
            frames += 1;
            assert!(frames < 200, "and lands");
        }
        assert!(frames > 5, "over several frames: {frames}");
        assert!(
            last.origin.y < first.origin.y || last.origin.x > first.origin.x,
            "from the sidebar row toward the header: {first:?} -> {last:?}"
        );
        assert!(
            !cx.update(|_, cx| crate::motion::flight::is_flying(cx)),
            "landed"
        );
        for _ in 0..10 {
            next_frame(cx);
        }
        assert!(
            cx.debug_bounds("flight.avatar").is_none(),
            "and it stays landed"
        );
        assert!(
            flight_frames(cx) > 5,
            "its frames are marked for the motion checks"
        );
    }

    /// The frames the flight drew in, by the frame log's marks.
    fn flight_frames(cx: &mut VisualTestContext) -> usize {
        cx.update(|_, cx| {
            crate::motion::clock::frames(cx)
                .iter()
                .filter(|frame| frame.marks & crate::motion::clock::FLIGHT != 0)
                .count()
        })
    }

    /// Clicks `opener` and follows the flight: it takes off, lives on past its second frame, and lands.
    fn flies_from(cx: &mut VisualTestContext, opener: &'static str) {
        click(cx, opener);
        assert_eq!(
            cx.update(|_, cx| route::current(cx)),
            Route::Chat("b1".into())
        );
        assert!(
            cx.debug_bounds("flight.avatar").is_some(),
            "the avatar takes off"
        );
        let mut frames = 0;
        while cx.debug_bounds("flight.avatar").is_some() {
            assert!(next_frame(cx), "it flies frame by frame");
            frames += 1;
            assert!(frames < 200, "and lands");
        }
        assert!(frames > 5, "past its second frame, over several: {frames}");
        assert!(
            !cx.update(|_, cx| crate::motion::flight::is_flying(cx)),
            "landed"
        );
    }

    /// M7 review M1: from an Agents card the avatar flies too, though the card's screen is gone from the chat's first frame
    /// on: the flight keeps the bounds it took off from.
    #[gpui::test]
    fn the_avatar_flies_from_its_card_into_the_chat_header(cx: &mut TestAppContext) {
        let cx = agents_with_forge(cx);
        flies_from(cx, "agents.card.b1.open");
    }

    /// A narrow window has no Recents in its rail: an Agents card is where a chat opens from, and the avatar flies from it.
    #[gpui::test]
    fn in_a_narrow_window_the_avatar_flies_from_its_card(cx: &mut TestAppContext) {
        let cx = agents_with_forge(cx);
        // 768 high, so Forge's card is on screen without scrolling.
        cx.simulate_resize(gpui::size(px(360.), px(768.)));
        draw(cx);
        draw(cx);
        assert!(node("sidebar.compact").is_some(), "narrow: no Recents");
        flies_from(cx, "agents.card.b1.open");
    }

    #[gpui::test]
    fn a_key_opens_the_chat_with_no_flight(cx: &mut TestAppContext) {
        let cx = agents_with_forge(cx);
        assert!(cx.update(|window, cx| {
            crate::ui::primitives::focus_by_id("sidebar.recent.b1", window, cx)
        }));
        cx.simulate_keystrokes("enter");
        draw(cx);
        assert_eq!(
            cx.update(|_, cx| route::current(cx)),
            Route::Chat("b1".into())
        );
        assert!(
            cx.debug_bounds("flight.avatar").is_none(),
            "no flight after a key"
        );
        assert_eq!(flight_frames(cx), 0, "no frame drew one");
    }
}

/// motion.html "Message arrival": a tool step that shows up while it runs ticks in, and its check draws on when it
/// finishes; an older turn's steps show still, and reduced motion shows everything at once.
mod tool_rows {
    use super::*;
    use crate::ui::testing::next_frame;
    use gpui::VisualTestContext;

    fn steps(status: &str) -> Message {
        with(
            MessageKind::Activity,
            json!({ "items": [{ "id": "t1", "name": "Read", "summary": "Read the schema", "status": status }] }),
            message("m1", "b1", "", 1),
        )
    }

    fn settle(cx: &mut VisualTestContext) -> usize {
        let mut frames = 0;
        while next_frame(cx) {
            frames += 1;
            assert!(frames < 120, "it comes to rest");
        }
        frames
    }

    fn open<'a>(cx: &'a mut TestAppContext, status: &str) -> &'a mut VisualTestContext {
        let (cx, _) = app(
            cx,
            Route::Chat("b1".into()),
            chat(vec![steps(status)], false),
            FakeRpc::default(),
        );
        // An inactive window gets its frames at 30 fps by timer instead (gate condition 5).
        cx.update(|window, _| window.activate_window());
        draw(cx);
        cx
    }

    #[gpui::test]
    fn a_running_step_ticks_in_and_its_check_draws_on(cx: &mut TestAppContext) {
        let cx = open(cx, "running");
        let first = cx.debug_bounds("tools.m1.t1").expect("the step");
        // Its spinner turns while it runs, so the frames go on: 40 of them (two thirds of a second) land the rise.
        for _ in 0..40 {
            assert!(next_frame(cx), "it moves");
        }
        let rest = cx.debug_bounds("tools.m1.t1").expect("the step");
        assert!(
            first.origin.y > rest.origin.y,
            "from below its place: {first:?} -> {rest:?}"
        );
        cx.update(|_, cx| {
            store::update(cx, |state| {
                if let Some(chat) = state.conversations.get_mut("b1") {
                    chat.messages = vec![steps("done")];
                }
                true
            })
        });
        draw(cx);
        assert!(settle(cx) > 3, "its check draws on");
    }

    #[gpui::test]
    fn an_older_turns_steps_show_still(cx: &mut TestAppContext) {
        let cx = open(cx, "done");
        assert_eq!(
            settle(cx),
            0,
            "no frames for a step that was over when drawn"
        );
    }

    #[gpui::test]
    fn under_reduced_motion_a_step_shows_at_once(cx: &mut TestAppContext) {
        let (cx, _) = app(
            cx,
            Route::Agents,
            chat(vec![steps("running")], false),
            FakeRpc::default(),
        );
        cx.update(|window, cx| {
            window.activate_window();
            crate::motion::reduced::set_for_test(true, cx);
            crate::ui::shell::route::Navigate::navigate(cx, Route::Chat("b1".into()));
        });
        draw(cx);
        assert_eq!(settle(cx), 0, "no frames in between");
    }
}

/// The README screenshot run (1000 x 700): with the browser panel open, the chat was squeezed until its rows wrapped a
/// letter a line. Where the content is too narrow for both (under 1000 design px beside the sidebar, 0.5.x's overlay), the
/// panel lies over the chat as a sheet, a strip of the chat showing, and the chat keeps its width; at the 640 threshold
/// the panel fits the window. As a sheet it says so, has the keyboard, keeps Tab inside, and Escape closes it, the
/// keyboard back on its opener.
mod side_panels {
    use super::*;
    use crate::ui::testing::{app_with_panel, tab_stays_in, text};
    use gpui::{VisualTestContext, size};

    /// Forge's chat: a tool step, "Messaged Scout", and the exchange with Scout, waiting for Scout's answer.
    fn working() -> AppState {
        let step = with(
            MessageKind::Activity,
            json!({ "items": [{ "id": "t1", "name": "send_message", "summary": "Messaged Scout", "status": "done" }] }),
            message("m1", "b1", "", 1),
        );
        let asked = with(
            MessageKind::Handoff,
            json!({ "exchangeId": "x1", "fromBotId": "b1", "toBotId": "b2", "messages": 0, "status": "waiting" }),
            message("m2", "b1", "Does the bundled SQLite match?", 2),
        );
        let mut state = chat(vec![step, asked], false);
        state.bots.push(bot("b2", "Scout", BotState::Idle));
        state
    }

    /// Forge's chat in a window `width` wide and 700 high, the panel opened by Enter on the header's panel button, its
    /// opener (at once, as after any key).
    fn open_at(cx: &mut TestAppContext, width: f32) -> &mut VisualTestContext {
        let (cx, _) = app_with_panel(cx, Route::Chat("b1".into()), working(), FakeRpc::default());
        cx.simulate_resize(size(px(width), px(700.)));
        draw(cx);
        cx.update(|window, cx| {
            assert!(
                crate::ui::primitives::focus_by_id("chat.b1.panel", window, cx),
                "the panel button"
            )
        });
        cx.simulate_keystrokes("enter");
        draw(cx);
        draw(cx);
        cx
    }

    /// The chat header's title and subtitle (the model) are one line each, shortened with an ellipsis where they must be,
    /// their whole text in the accessible name (the README capture: the subtitle wrapped a letter a line over the thread).
    fn header_lines_are_one_line_each() {
        let model = crate::model::labels::model_label(protocol::model::Provider::Claude, "sonnet");
        for (id, full, line) in [
            ("chat.b1.name", "Forge", 20.),
            ("chat.b1.model", model.as_str(), 16.),
        ] {
            let node = node(id).unwrap_or_else(|| panic!("{id} is on screen"));
            assert!(
                node.bounds.height < 2. * line,
                "{id} is one line, not a letter a line: {:?}",
                node.bounds
            );
            assert_eq!(
                node.text, full,
                "{id}'s whole text, however it is shortened"
            );
        }
    }

    /// The panel over the chat says so, has the keyboard and keeps Tab inside; Escape closes it, the keyboard back on
    /// its opener.
    fn holds_the_keyboard_until_escape(cx: &mut VisualTestContext) {
        assert_eq!(text("browser.panel"), "About Forge, covers the chat");
        assert!(
            node("browser.panel").unwrap().focused,
            "the keyboard went into the sheet"
        );
        tab_stays_in(cx, 6, |id| id.starts_with("browser."));
        cx.simulate_keystrokes("escape");
        draw(cx);
        draw(cx);
        assert!(node("browser.panel").is_none(), "Escape closed it");
        assert!(
            node("chat.b1.panel").unwrap().focused,
            "the keyboard is back on its opener"
        );
    }

    #[gpui::test]
    fn at_1000_by_700_the_panel_lies_over_the_chat_and_its_rows_keep_one_line(
        cx: &mut TestAppContext,
    ) {
        let cx = open_at(cx, 1000.);
        let panel = node("browser.panel").expect("the panel is open");
        let chat = node("screen.chat").expect("the chat");
        assert!(
            chat.bounds.width >= 480.,
            "the chat keeps its width: {:?}",
            chat.bounds
        );
        assert!(
            panel.bounds.x >= chat.bounds.x + 48.
                && panel.bounds.x + panel.bounds.width <= chat.bounds.x + chat.bounds.width + 0.5,
            "the panel lies over the chat's right, a strip of the chat showing: {:?} over {:?}",
            panel.bounds,
            chat.bounds
        );
        for row in ["tools.m1.t1", "exchange.x1.answering"] {
            let bounds = node(row)
                .unwrap_or_else(|| panic!("{row} is on screen"))
                .bounds;
            // One line: Windows' tool row is 28 and a Mac's comfortable one 32 (plan §5); a row wrapped a letter a line
            // is hundreds tall.
            assert!(
                bounds.height <= 34.,
                "{row} is one line, not a letter a line: {bounds:?}"
            );
        }
        assert_eq!(
            text("exchange.x1.answering"),
            "Scout is answering",
            "its whole text, however it is shortened"
        );
        header_lines_are_one_line_each();
        holds_the_keyboard_until_escape(cx);
    }

    #[gpui::test]
    fn at_the_640_threshold_the_panel_fits_the_window_over_the_chat(cx: &mut TestAppContext) {
        let cx = open_at(cx, 640.);
        assert!(
            node("sidebar.wordmark").is_some(),
            "640 is not narrow: the full sidebar"
        );
        let panel = node("browser.panel").expect("the panel is open");
        let chat = node("screen.chat").expect("the chat");
        assert!(
            chat.bounds.width >= 300.,
            "the chat keeps the content area: {:?}",
            chat.bounds
        );
        assert!(
            panel.bounds.x >= chat.bounds.x - 0.5 && panel.bounds.x + panel.bounds.width <= 640.,
            "the panel lies over the chat, inside the window: {:?} over {:?}",
            panel.bounds,
            chat.bounds
        );
        header_lines_are_one_line_each();
        holds_the_keyboard_until_escape(cx);
    }

    /// M7 review M2: at the window's narrowest (Windows' 360 px; a Mac's 386, M2.M2 round 1) the chat header keeps the
    /// name readable and every button inside the window: Pause and Agent settings fold into More, and the state pill sits
    /// under the name, clear of the buttons.
    #[gpui::test]
    fn a_narrow_window_folds_pause_and_settings_into_more(cx: &mut TestAppContext) {
        narrowest_header_folds_into_more(cx, crate::ui::shell::Chrome::Windows);
    }

    #[gpui::test]
    fn a_narrow_mac_window_folds_pause_and_settings_into_more(cx: &mut TestAppContext) {
        narrowest_header_folds_into_more(cx, crate::ui::shell::Chrome::Mac);
    }

    fn narrowest_header_folds_into_more(cx: &mut TestAppContext, chrome: crate::ui::shell::Chrome) {
        cx.update(|cx| cx.set_global(chrome));
        let width = chrome.min_width();
        let mut state = working();
        state.bots[0].state = BotState::Waiting;
        let (cx, _) = app_with_panel(cx, Route::Chat("b1".into()), state, FakeRpc::default());
        cx.simulate_resize(size(px(width), px(600.)));
        draw(cx);
        let name = node("chat.b1.name").expect("the name");
        assert!(
            name.bounds.width >= 40.,
            "the name has width: {:?}",
            name.bounds
        );
        let pill = node("chat.b1.state").expect("the state pill");
        assert!(
            pill.bounds.y >= name.bounds.y + name.bounds.height - 0.5,
            "the pill is under the name: {:?} under {:?}",
            pill.bounds,
            name.bounds
        );
        let more = node("chat.b1.more.open").expect("More");
        let panel = node("chat.b1.panel").expect("the panel button");
        assert!(
            pill.bounds.x + pill.bounds.width <= more.bounds.x,
            "the pill clears the buttons: {:?} beside {:?}",
            pill.bounds,
            more.bounds
        );
        assert!(
            panel.bounds.x + panel.bounds.width <= width,
            "the panel button ends inside the window: {:?}",
            panel.bounds
        );
        assert!(
            node("chat.b1.pause").is_none() && node("chat.b1.settings").is_none(),
            "Pause and Agent settings are in More"
        );
        click(cx, "chat.b1.more.open");
        assert!(
            node("chat.b1.more.pause").is_some() && node("chat.b1.more.settings").is_some(),
            "More holds them"
        );
    }

    /// A narrow window (360 x 600): the chat header's title and subtitle keep one line each, however little room they
    /// have beside the header's buttons.
    #[gpui::test]
    fn a_narrow_window_keeps_the_chat_header_to_one_line_each(cx: &mut TestAppContext) {
        let (cx, _) = app_with_panel(cx, Route::Chat("b1".into()), working(), FakeRpc::default());
        cx.simulate_resize(size(px(360.), px(600.)));
        draw(cx);
        assert!(
            node("sidebar.compact").is_some(),
            "narrow: the compact navigation"
        );
        header_lines_are_one_line_each();
    }
}

/// Plan 0.7.P3: regression pins for the Mac spacing pass (§5) and Windows byte-identical geometry.
mod mac_spacing_pins {
    use super::*;
    use desktop_host::device_settings::Density;
    use gpui::{VisualTestContext, size};

    use crate::ui::shell::Chrome;
    use crate::ui::style::{Appearance, LessTransparency, Spacing, show_appearance, spacing};
    use crate::ui::testing::larger_text_and_zoom;

    fn open_chat(
        cx: &mut TestAppContext,
        chrome: Chrome,
        density: Density,
        messages: Vec<Message>,
        width: f32,
        height: f32,
    ) -> &mut VisualTestContext {
        cx.update(|cx| {
            cx.set_global(chrome);
            cx.set_global(Appearance {
                density,
                ..Default::default()
            });
        });
        let (cx, _) = app(
            cx,
            Route::Chat("b1".into()),
            chat(messages, false),
            FakeRpc::new(),
        );
        cx.simulate_resize(size(px(width), px(height)));
        draw(cx);
        cx
    }

    /// Truthsayer finding 6 (plan §5 "Header height, hairline"): a Mac's chat header draws a 1 pt hairline along its
    /// bottom, at the header's bottom edge; Windows draws none.
    #[gpui::test]
    fn a_mac_header_has_its_hairline_and_windows_has_none(cx: &mut TestAppContext) {
        let cx = open_chat(cx, Chrome::Mac, Density::Comfortable, turns(2), 1000., 600.);
        let hairline = cx
            .debug_bounds("chat.header.hairline")
            .expect("a Mac's header hairline");
        assert_eq!(f32::from(hairline.size.height), 1.);
        let screen = node("screen.chat").expect("screen.chat").bounds;
        let bottom = f32::from(hairline.origin.y + hairline.size.height);
        assert!(
            (bottom - (screen.y + 52.)).abs() < 0.5,
            "at the header's bottom: {bottom}"
        );
    }

    #[gpui::test]
    fn a_windows_header_has_no_hairline(cx: &mut TestAppContext) {
        let cx = open_chat(
            cx,
            Chrome::Windows,
            Density::Comfortable,
            turns(2),
            1000.,
            600.,
        );
        assert!(cx.debug_bounds("chat.header.hairline").is_none());
    }

    #[gpui::test]
    fn mac_header_and_transcript_clear_the_hairline_comfortable(cx: &mut TestAppContext) {
        check_mac_header_and_transcript(cx, Density::Comfortable, 20., 12.);
    }

    #[gpui::test]
    fn mac_header_and_transcript_clear_the_hairline_compact(cx: &mut TestAppContext) {
        check_mac_header_and_transcript(cx, Density::Compact, 12., 8.);
    }

    fn check_mac_header_and_transcript(
        cx: &mut TestAppContext,
        density: Density,
        expected_top: f32,
        expected_stamp_py: f32,
    ) {
        let cx = open_chat(cx, Chrome::Mac, density, turns(4), 1000., 600.);
        let s = cx.update(|_, cx| spacing(cx));
        assert_eq!(s.header_height, 52.);
        assert_eq!(s.header_hairline, 1.);
        assert_eq!(s.thread_top, expected_top);
        assert_eq!(s.stamp_py, expected_stamp_py);

        let screen = node("screen.chat").expect("screen.chat");
        let thread = node("chat.thread").expect("chat.thread");
        let header_span = thread.bounds.y - screen.bounds.y;
        assert!(
            (51.5..=53.5).contains(&header_span),
            "Mac {density:?} header + hairline span: {header_span}"
        );

        let first = node("bubble.m0").expect("first message");
        assert!(
            first.bounds.y >= thread.bounds.y - 0.5,
            "Mac {density:?} first row clears header: {:?} vs {:?}",
            first.bounds,
            thread.bounds
        );
        assert!(first.visible.is_some(), "first row is not clipped");
    }

    #[gpui::test]
    fn mac_full_transcript_never_clips_above_the_thread_top_comfortable(cx: &mut TestAppContext) {
        check_mac_full_transcript(cx, Density::Comfortable);
    }

    #[gpui::test]
    fn mac_full_transcript_never_clips_above_the_thread_top_compact(cx: &mut TestAppContext) {
        check_mac_full_transcript(cx, Density::Compact);
    }

    fn check_mac_full_transcript(cx: &mut TestAppContext, density: Density) {
        let _cx = open_chat(cx, Chrome::Mac, density, turns(40), 1000., 600.);
        let screen = node("screen.chat").expect("screen.chat");
        let thread = node("chat.thread").expect("chat.thread");
        assert!(
            thread.bounds.y - screen.bounds.y >= 52. - 0.5,
            "Mac {density:?} thread starts below header"
        );
        let newest = node("prose.m39").expect("newest reply");
        assert!(
            newest.bounds.y >= thread.bounds.y - 0.5,
            "Mac {density:?} newest reply inside thread: {:?} vs {:?}",
            newest.bounds,
            thread.bounds
        );
    }

    #[gpui::test]
    fn mac_user_bubble_padding_and_max_width_comfortable(cx: &mut TestAppContext) {
        check_mac_user_bubble(cx, Density::Comfortable, 18., 12., 0.76, 22.);
    }

    #[gpui::test]
    fn mac_user_bubble_padding_and_max_width_compact(cx: &mut TestAppContext) {
        check_mac_user_bubble(cx, Density::Compact, 16., 9., 0.82, 20.);
    }

    fn check_mac_user_bubble(
        cx: &mut TestAppContext,
        density: Density,
        exp_px: f32,
        exp_py: f32,
        exp_ratio: f32,
        exp_lh: f32,
    ) {
        let long_body = "Word ".repeat(80);
        let messages = vec![
            message("m0", "you", "Hi", 0),
            message("m1", "you", &long_body, 1),
        ];
        let cx = open_chat(cx, Chrome::Mac, density, messages, 1400., 700.);
        let s = cx.update(|_, cx| spacing(cx));
        assert_eq!(s.bubble_px, exp_px);
        assert_eq!(s.bubble_py, exp_py);
        assert_eq!(s.bubble_max_w_ratio, exp_ratio);
        assert_eq!(s.bubble_max_w_px, Some(520.));
        assert_eq!(s.body_line_height, exp_lh);

        let short = node("bubble.m0").expect("one-line bubble");
        let expected_h = 2.0 * exp_py + exp_lh;
        assert!(
            (short.bounds.height - expected_h).abs() <= 1.0,
            "Mac {density:?} one-line height: {} vs {expected_h}",
            short.bounds.height
        );

        // Wide window: 520 rem-px cap binds before ratio * col_w.
        let rem_px: f32 = cx.update(|window, _| window.rem_size().into());
        let thread = node("chat.thread").expect("chat.thread");
        let col_w = thread.bounds.width - 2.0 * s.thread_side * (rem_px / 16.0);
        let cap_wide = (col_w * exp_ratio).min(520.0 * rem_px / 16.0);
        let long_wide = node("bubble.m1").expect("long bubble wide");
        assert!(
            long_wide.bounds.width <= cap_wide + 1.0,
            "Mac {density:?} wide cap: {} <= {cap_wide}",
            long_wide.bounds.width
        );

        // Narrower window: ratio * col_w binds before 520 rem-px.
        cx.simulate_resize(size(px(600.), px(700.)));
        draw(cx);
        let thread_n = node("chat.thread").expect("chat.thread");
        let col_n = thread_n.bounds.width - 2.0 * s.thread_side * (rem_px / 16.0);
        let cap_narrow = (col_n * exp_ratio).min(520.0 * rem_px / 16.0);
        let long_narrow = node("bubble.m1").expect("long bubble narrow");
        assert!(
            long_narrow.bounds.width <= cap_narrow + 1.0,
            "Mac {density:?} narrow cap: {} <= {cap_narrow}",
            long_narrow.bounds.width
        );

        // Zoomed (Larger text + zoom in): 520 rem-px scales with rem_px.
        cx.simulate_resize(size(px(1400.), px(700.)));
        larger_text_and_zoom(cx, true);
        draw(cx);
        let rem_zoom: f32 = cx.update(|window, _| window.rem_size().into());
        let thread_z = node("chat.thread").expect("chat.thread");
        let col_z = thread_z.bounds.width - 2.0 * s.thread_side * (rem_zoom / 16.0);
        let cap_zoom = (col_z * exp_ratio).min(520.0 * rem_zoom / 16.0);
        let long_zoom = node("bubble.m1").expect("long bubble zoomed");
        assert!(
            long_zoom.bounds.width <= cap_zoom + 1.0,
            "Mac {density:?} zoomed cap: {} <= {cap_zoom} (rem={rem_zoom})",
            long_zoom.bounds.width
        );
        larger_text_and_zoom(cx, false);
    }

    /// The type scale's mechanism, live (plan 0.7.P2): choosing the other Spacing in Settings shows the Mac scale
    /// again, and a chat already on screen follows on its next frame. Its bubbles take the new padding and line
    /// height, and the list lays its rows out with the new gap (it keeps a row's height once measured).
    #[gpui::test]
    fn a_drawn_mac_chat_follows_a_live_spacing_switch(cx: &mut TestAppContext) {
        use desktop_host::device_settings::Theme as Mode;

        /// The first bubble's height and the gap to the second, a row of the same turn.
        fn bubbles() -> (f32, f32) {
            let first = node("bubble.m0").expect("bubble.m0").bounds;
            let second = node("bubble.m1").expect("bubble.m1").bounds;
            (first.height, second.y - (first.y + first.height))
        }
        fn near((height, gap): (f32, f32), want: (f32, f32), spacing: Density) {
            assert!(
                (height - want.0).abs() <= 0.5 && (gap - want.1).abs() <= 0.5,
                "{spacing:?}: a {height} px bubble and {gap} px to the next, not {want:?}"
            );
        }

        let messages = vec![
            message("m0", "you", "Hi", 0),
            message("m1", "you", "Second", 1),
        ];
        let cx = open_chat(cx, Chrome::Mac, Density::Comfortable, messages, 1000., 600.);
        cx.update(|_, cx| cx.set_global(LessTransparency(false)));
        // One line of body: 12 + 22 + 12 Comfortable, 9 + 20 + 9 Compact; the same-turn gap is 12 or 8.
        near(bubbles(), (46., 12.), Density::Comfortable);
        for (density, want) in [
            (Density::Compact, (38., 8.)),
            (Density::Comfortable, (46., 12.)),
        ] {
            cx.update(|_, cx| {
                show_appearance(
                    Appearance {
                        mode: Mode::Light,
                        density,
                        ..Default::default()
                    },
                    cx,
                )
            });
            draw(cx);
            near(bubbles(), want, density);
        }
    }

    #[gpui::test]
    fn windows_spacing_stays_unchanged(cx: &mut TestAppContext) {
        let long_body = "Word ".repeat(80);
        let messages = vec![
            message("m0", "you", "Hi", 0),
            message("m1", "you", "Second", 1),
            message("m2", "you", &long_body, 2),
        ];
        let cx = open_chat(
            cx,
            Chrome::Windows,
            Density::Comfortable,
            messages,
            1400.,
            700.,
        );
        let s = cx.update(|_, cx| spacing(cx));
        assert_eq!(s, Spacing::windows(false));
        assert_eq!(s.header_height, 52.);
        assert_eq!(s.header_hairline, 0.);
        assert_eq!(s.bubble_px, 16.);
        assert_eq!(s.bubble_py, 8.);
        assert_eq!(s.bubble_max_w_ratio, 0.9);
        assert_eq!(s.bubble_max_w_px, None);
        assert_eq!(s.row_gap, 10.);

        let screen = node("screen.chat").expect("screen.chat");
        let thread = node("chat.thread").expect("chat.thread");
        assert!(
            (thread.bounds.y - screen.bounds.y - 52.).abs() <= 0.5,
            "Windows header is 52 with no hairline: {} vs {}",
            thread.bounds.y,
            screen.bounds.y
        );

        let b0 = node("bubble.m0").expect("bubble.m0");
        assert!(
            (b0.bounds.height - (2.0 * 8.0 + 22.0)).abs() <= 1.0,
            "Windows bubble height 38: {}",
            b0.bounds.height
        );

        let b1 = node("bubble.m1").expect("bubble.m1");
        let gap = b1.bounds.y - (b0.bounds.y + b0.bounds.height);
        assert!(
            (gap - 10.0).abs() <= 0.5,
            "Windows rows are 10 apart: {gap}"
        );

        let b2 = node("bubble.m2").expect("bubble.m2");
        let col_w = thread.bounds.width - 2.0 * 28.0;
        assert!(
            b2.bounds.width <= col_w * 0.9 + 1.0,
            "Windows bubble max 90%: {} <= {}",
            b2.bounds.width,
            col_w * 0.9
        );
        assert!(
            b2.bounds.width > 520.0,
            "Windows bubble is not capped at 520: {}",
            b2.bounds.width
        );
    }

    #[gpui::test]
    fn narrow_mac_window_lays_out_chat_header_without_overlap_comfortable(cx: &mut TestAppContext) {
        check_narrow_mac_header(cx, Density::Comfortable);
    }

    #[gpui::test]
    fn narrow_mac_window_lays_out_chat_header_without_overlap_compact(cx: &mut TestAppContext) {
        check_narrow_mac_header(cx, Density::Compact);
    }

    fn check_narrow_mac_header(cx: &mut TestAppContext, density: Density) {
        cx.update(|cx| {
            cx.set_global(Chrome::Mac);
            cx.set_global(Appearance {
                density,
                ..Default::default()
            });
        });
        let mut st = chat(turns(2), false);
        st.bots[0].state = BotState::Waiting;
        let (cx, _) = app(cx, Route::Chat("b1".into()), st, FakeRpc::new());
        cx.simulate_resize(size(px(386.), px(600.)));
        draw(cx);

        let screen = node("screen.chat").expect("screen.chat");
        let thread = node("chat.thread").expect("chat.thread");
        let name = node("chat.b1.name").expect("chat.b1.name");
        let pill = node("chat.b1.state").expect("chat.b1.state");
        let model = node("chat.b1.model").expect("chat.b1.model");
        let more = node("chat.b1.more.open").expect("chat.b1.more.open");
        let panel = node("chat.b1.panel").expect("chat.b1.panel");

        for n in [&name, &pill, &model, &more, &panel] {
            assert!(
                n.bounds.x >= 0. && n.bounds.x + n.bounds.width <= 386. + 0.5,
                "Mac {density:?} {} inside 386pt width: {:?}",
                n.id,
                n.bounds
            );
            assert!(
                n.bounds.y >= screen.bounds.y - 0.5
                    && n.bounds.y + n.bounds.height <= thread.bounds.y + 0.5,
                "Mac {density:?} {} inside header band: {:?}",
                n.id,
                n.bounds
            );
        }
        assert!(
            pill.bounds.y >= name.bounds.y + name.bounds.height - 0.5,
            "pill below name: {:?} vs {:?}",
            pill.bounds,
            name.bounds
        );
        assert!(
            model.bounds.y >= name.bounds.y + name.bounds.height - 0.5,
            "model below name: {:?} vs {:?}",
            model.bounds,
            name.bounds
        );
        assert!(
            model.bounds.x >= pill.bounds.x + pill.bounds.width - 0.5,
            "model right of pill: {:?} vs {:?}",
            model.bounds,
            pill.bounds
        );
        for left in [&name, &pill, &model] {
            assert!(
                left.bounds.x + left.bounds.width <= more.bounds.x + 0.5,
                "{} clears more button: {:?} vs {:?}",
                left.id,
                left.bounds,
                more.bounds
            );
        }
        assert!(
            more.bounds.x + more.bounds.width <= panel.bounds.x + 0.5,
            "more clears panel: {:?} vs {:?}",
            more.bounds,
            panel.bounds
        );
    }
}

/// Project chat (project-chat plan, task 11): the side panel's Project pane for an agent in an active project.
mod project_pane {
    use super::*;
    use crate::ui::testing::text;
    use protocol::project_chat::{BotDescription, ChatContext};

    const STAMP: &str = "2026-12-05T08:00:00.000Z";

    fn team_project() -> protocol::projects::Project {
        serde_json::from_value(json!({
            "id": "p1", "name": "Home Lab", "repositoryId": "repo", "roomId": null,
            "baseRef": "refs/heads/main", "targetRef": "refs/heads/phase4",
            "members": [{ "botId": "b1", "roles": ["lead"], "instructions": "" }], "checks": [],
            "state": "active", "revision": 3, "createdAt": STAMP, "updatedAt": STAMP
        }))
        .unwrap()
    }

    fn serving(context: ChatContext, described: bool) -> FakeRpc {
        let project = team_project();
        FakeRpc::new()
            .on::<method::ProjectsList>(move |_| Ok(vec![project.clone()]))
            .on::<method::ProjectsSetup>(|_| {
                Ok(serde_json::from_value(json!({ "projectId": "p1", "repositories": [], "accountIds": [],
                    "leadRequired": true, "leadMayCreate": false }))
                .unwrap())
            })
            .on::<method::ProjectsRepositories>(|_| {
                Ok(vec![protocol::projects::ProjectRepository {
                    id: "repo".into(),
                    name: "home-lab-dashboard".into(),
                    created_at: STAMP.into(),
                }])
            })
            .on::<method::TasksList>(|_| {
                Ok(vec![serde_json::from_value(json!({
                    "id": "t1", "projectId": "p1", "title": "Fix the login", "instructions": "", "acceptance": [],
                    "assigneeId": "b1", "reviewerId": "b1", "testerId": "b1", "state": "todo",
                    "currentAttemptId": null, "revision": 1, "createdAt": STAMP, "updatedAt": STAMP
                }))
                .unwrap()])
            })
            .on::<method::BotsDescriptions>(move |_| {
                Ok(if described {
                    vec![BotDescription {
                        bot_id: "b1".into(),
                        text: "Plans the work".into(),
                    }]
                } else {
                    vec![]
                })
            })
            .on::<method::ChatContext>(move |_| Ok(context.clone()))
            .on::<method::ProjectsDrafts>(|_| Ok(vec![]))
    }

    fn used(used: Option<u64>, window: Option<u64>) -> ChatContext {
        ChatContext {
            used,
            window,
            model: "sonnet".into(),
        }
    }

    /// Forge's chat (with `instructions`), its panel opened on the Project pane.
    fn opened<'a>(
        cx: &'a mut TestAppContext,
        rpc: FakeRpc,
        instructions: &str,
    ) -> (&'a mut gpui::VisualTestContext, std::sync::Arc<FakeRpc>) {
        let mut app_state = chat(turns(2), false);
        app_state.bots[0].instructions = instructions.into();
        let (cx, calls) =
            crate::ui::testing::app_with_panel(cx, Route::Chat("b1".into()), app_state, rpc);
        for _ in 0..3 {
            draw(cx);
        }
        click(cx, "chat.b1.panel");
        for _ in 0..30 {
            draw(cx);
        }
        (cx, calls)
    }

    #[gpui::test]
    fn panel_shows_project_context_and_team(cx: &mut TestAppContext) {
        let (_cx, _) = opened(cx, serving(used(Some(42_000), Some(200_000)), true), "");
        assert_eq!(node("project_panel.title").unwrap().text, "Home Lab");
        assert_eq!(
            node("project_panel.repo.repo").unwrap().text,
            "home-lab-dashboard · main → phase4"
        );
        assert_eq!(
            node("project_panel.counts").unwrap().text,
            "1 open task · any account"
        );
        let member = node("project_panel.member.b1").unwrap().text;
        for part in ["Forge", "Lead", "Sonnet (latest)", "Plans the work"] {
            assert!(member.contains(part), "{part} in {member}");
        }
    }

    #[gpui::test]
    fn gauge_shows_used_of_window(cx: &mut TestAppContext) {
        let (_cx, _) = opened(cx, serving(used(Some(42_000), Some(200_000)), true), "");
        assert_eq!(
            node("project_panel.gauge").unwrap().text,
            "Memory 42k of 200k"
        );
        assert!(node("project_panel.gauge.warning").is_none());
    }

    #[gpui::test]
    fn gauge_without_window_shows_used_only(cx: &mut TestAppContext) {
        let (_cx, _) = opened(cx, serving(used(Some(42_000), None), true), "");
        assert_eq!(node("project_panel.gauge").unwrap().text, "Memory 42k used");
    }

    #[gpui::test]
    fn gauge_unknown_says_so(cx: &mut TestAppContext) {
        let (_cx, _) = opened(cx, serving(used(None, None), true), "");
        assert_eq!(
            node("project_panel.gauge").unwrap().text,
            "Memory: not known yet"
        );
    }

    #[gpui::test]
    fn gauge_warns_over_80_percent(cx: &mut TestAppContext) {
        let (_cx, _) = opened(cx, serving(used(Some(170_000), Some(200_000)), true), "");
        assert_eq!(
            node("project_panel.gauge.warning").unwrap().text,
            "Memory nearly full — the agent will start forgetting the start of the chat"
        );
    }

    #[gpui::test]
    fn description_falls_back_to_instructions(cx: &mut TestAppContext) {
        let (_cx, _) = opened(
            cx,
            serving(used(None, None), false),
            "Plan the work and split it.\nThen check it.",
        );
        let member = node("project_panel.member.b1").unwrap().text;
        assert!(member.contains("Plan the work and split it."), "{member}");
        assert!(!member.contains("Then check it."), "{member}");
    }

    fn account(id: &str, label: &str) -> protocol::accounts::AccountInfo {
        serde_json::from_value(json!({
            "id": id, "provider": "claude", "label": label, "kind": "subscription", "isDefault": id == "a1",
            "isFallback": false, "spendingCapUsd": null, "createdAt": STAMP, "hasCredential": true, "setup": null,
            "limits": [], "signIn": null,
            "spending": { "knownUsd": 0.0, "unknownRows": 0, "capUsd": null, "blocked": false }
        }))
        .unwrap()
    }

    /// `serving`, with the project allowing `allowed` accounts, the models listed, and New agent's calls answered;
    /// the team's update fails `failing` times first.
    fn making(allowed: &'static [&'static str], failing: usize) -> FakeRpc {
        let made: protocol::model::Bot = bot("b2", "Backend dev", BotState::Idle);
        let mut failures = failing;
        let model = |id: &str| protocol::model::ModelInfo {
            id: id.into(),
            label: format!("Claude {id}"),
            is_default: id == "sonnet",
        };
        let project = team_project();
        let read = project.clone();
        serving(used(None, None), true)
            .on::<method::ProjectsGet>(move |_| Ok(read.clone()))
            .on::<method::ProjectsSetup>(move |_| {
                Ok(
                    serde_json::from_value(json!({ "projectId": "p1", "repositories": [],
                    "accountIds": allowed, "leadRequired": true, "leadMayCreate": false }))
                    .unwrap(),
                )
            })
            .on::<method::ModelsList>(move |_| Ok(vec![model("sonnet"), model("opus")]))
            .on::<method::ModelsMore>(|_| Ok(vec![]))
            .on::<method::BotsCreate>(move |_| Ok(made.clone()))
            .on::<method::BotsSetDescription>(|_| Ok(protocol::wire::Empty {}))
            .on::<method::ChatSend>(|_| Ok(message("s1", "you", "sent", 10)))
            .on::<method::ProjectsUpdate>(move |_| {
                if failures > 0 {
                    failures -= 1;
                    return Err(client::RpcError::Daemon {
                        code: protocol::ErrorCode::Busy,
                        message: "Stop project work before changing its configuration.".into(),
                    });
                }
                Ok(project.clone())
            })
    }

    fn with_accounts(
        cx: &mut TestAppContext,
        rpc: FakeRpc,
    ) -> (&mut gpui::VisualTestContext, std::sync::Arc<FakeRpc>) {
        let mut app_state = chat(turns(2), false);
        app_state.accounts = Some(vec![account("a1", "Personal"), account("a2", "Work")]);
        let (cx, calls) =
            crate::ui::testing::app_with_panel(cx, Route::Chat("b1".into()), app_state, rpc);
        for _ in 0..3 {
            draw(cx);
        }
        click(cx, "chat.b1.panel");
        for _ in 0..30 {
            draw(cx);
        }
        (cx, calls)
    }

    fn fill_new_agent(cx: &mut gpui::VisualTestContext) {
        click(cx, "project_panel.new_agent");
        draw(cx);
        click(cx, "new_agent.name");
        cx.simulate_input("Backend dev");
        click(cx, "new_agent.model.opus");
        click(cx, "new_agent.description");
        cx.simulate_input("Owns the API");
        click(cx, "new_agent.instructions");
        cx.simulate_input("Work in the backend.");
    }

    #[gpui::test]
    fn new_agent_creates_describes_and_adds(cx: &mut TestAppContext) {
        let (cx, calls) = with_accounts(cx, making(&[], 0));
        fill_new_agent(cx);
        click(cx, "new_agent.save");
        for _ in 0..5 {
            draw(cx);
        }
        let created = calls_to(&calls, "bots.create");
        assert_eq!(created.len(), 1, "{created:?}");
        assert_eq!(created[0]["name"], "Backend dev");
        assert_eq!(created[0]["provider"], "claude");
        assert_eq!(created[0]["model"], "opus");
        assert_eq!(created[0]["accountId"], "a1");
        assert_eq!(created[0]["instructions"], "Work in the backend.");
        assert_eq!(
            calls_to(&calls, "bots.setDescription"),
            [json!({ "botId": "b2", "text": "Owns the API" })]
        );
        let updated = calls_to(&calls, "projects.update");
        assert_eq!(updated.len(), 1);
        assert_eq!(updated[0]["id"], "p1");
        assert_eq!(updated[0]["expectedRevision"], 3);
        assert_eq!(
            updated[0]["patch"]["members"][1],
            json!({ "botId": "b2", "roles": ["developer"], "instructions": "" })
        );
        assert!(node("new_agent.save").is_none(), "the form closes");
    }

    /// Final review: the team changed after the form opened. The agent joins the team as it is now, at its revision,
    /// keeping the member another window added.
    #[gpui::test]
    fn new_agent_joins_the_team_as_it_is_now(cx: &mut TestAppContext) {
        let mut moved = team_project();
        moved.revision = 4;
        moved.input.members.push(protocol::projects::ProjectMember {
            bot_id: "b3".into(),
            roles: vec![protocol::projects::ProjectRole::Tester],
            instructions: String::new(),
        });
        let rpc = making(&[], 0).on::<method::ProjectsGet>(move |_| Ok(moved.clone()));
        let (cx, calls) = with_accounts(cx, rpc);
        fill_new_agent(cx);
        click(cx, "new_agent.save");
        for _ in 0..6 {
            draw(cx);
        }
        let updated = calls_to(&calls, "projects.update");
        assert_eq!(updated.len(), 1, "{updated:?}");
        assert_eq!(updated[0]["expectedRevision"], 4);
        let members: Vec<&str> = updated[0]["patch"]["members"]
            .as_array()
            .unwrap()
            .iter()
            .map(|member| member["botId"].as_str().unwrap())
            .collect();
        assert_eq!(members, ["b1", "b3", "b2"]);
    }

    #[gpui::test]
    fn lead_role_only_without_a_lead(cx: &mut TestAppContext) {
        let (cx, _) = with_accounts(cx, making(&[], 0));
        click(cx, "project_panel.new_agent");
        draw(cx);
        assert!(node("new_agent.role.developer").is_some());
        assert!(
            node("new_agent.role.lead").is_none(),
            "this team has its lead"
        );
    }

    #[gpui::test]
    fn accounts_follow_the_project(cx: &mut TestAppContext) {
        let (cx, _) = with_accounts(cx, making(&["a2"], 0));
        click(cx, "project_panel.new_agent");
        draw(cx);
        assert!(node("new_agent.account.a2").is_some());
        assert!(
            node("new_agent.account.a1").is_none(),
            "not one the project allows"
        );
    }

    #[gpui::test]
    fn failed_member_add_keeps_the_dialog_and_retries_only_that(cx: &mut TestAppContext) {
        let (cx, calls) = with_accounts(cx, making(&[], 1));
        fill_new_agent(cx);
        click(cx, "new_agent.save");
        for _ in 0..5 {
            draw(cx);
        }
        assert_eq!(
            node("new_agent.problem").unwrap().text,
            "The agent is saved, but adding it to the team didn't work: Stop project work before changing its \
             configuration. Save again to try once more."
        );
        click(cx, "new_agent.save");
        for _ in 0..5 {
            draw(cx);
        }
        assert_eq!(calls_to(&calls, "bots.create").len(), 1, "made once");
        assert_eq!(calls_to(&calls, "projects.update").len(), 2);
        assert!(node("new_agent.save").is_none(), "closed once added");
    }

    /// New agent fits the window as every dialog must, its actions whole.
    #[gpui::test]
    fn new_agent_fits(cx: &mut TestAppContext) {
        let (cx, _) = with_accounts(cx, making(&[], 0));
        click(cx, "project_panel.new_agent");
        draw(cx);
        crate::ui::testing::dialog_fits(cx, &["dialog.cancel", "new_agent.save"]);
    }

    fn draft(name_taken: bool) -> protocol::project_chat::AgentDraft {
        serde_json::from_value(json!({
            "id": "d1", "projectId": "p1", "leadId": "b1", "nameTaken": name_taken, "createdAt": STAMP,
            "fields": { "name": "Backend dev", "role": "developer", "provider": "claude", "model": "opus",
                "accountId": "a1", "description": "Owns the API", "instructions": "Work in the backend." }
        }))
        .unwrap()
    }

    /// `making`, with one pending draft until it is saved or discarded; `refuse` fails the agent's creation.
    fn drafting(name_taken: bool, refuse: bool) -> FakeRpc {
        let open = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(true));
        let (listed, saved, discarded) = (open.clone(), open.clone(), open);
        let rpc = making(&[], 0)
            .on::<method::ProjectsDrafts>(move |_| {
                Ok(if listed.load(std::sync::atomic::Ordering::SeqCst) {
                    vec![draft(name_taken)]
                } else {
                    vec![]
                })
            })
            .on::<method::ProjectsSaveDraft>(move |_| {
                saved.store(false, std::sync::atomic::Ordering::SeqCst);
                Ok(protocol::wire::Empty {})
            })
            .on::<method::ProjectsDiscardDraft>(move |_| {
                discarded.store(false, std::sync::atomic::Ordering::SeqCst);
                Ok(protocol::wire::Empty {})
            });
        if refuse {
            rpc.on::<method::BotsCreate>(|_| {
                Err(client::RpcError::Daemon {
                    code: protocol::ErrorCode::BadParams,
                    message: "An agent named Backend dev already exists.".into(),
                })
            })
        } else {
            rpc
        }
    }

    #[gpui::test]
    fn ask_the_lead_fills_the_composer(cx: &mut TestAppContext) {
        let (cx, _) = with_accounts(cx, drafting(false, false));
        click(cx, "project_panel.ask_lead");
        draw(cx);
        draw(cx);
        assert_eq!(
            cx.update(|_, cx| crate::ui::chat::composer::draft_of("b1", cx)),
            Some("Draft an agent for this project: ".to_owned())
        );
    }

    #[gpui::test]
    fn pending_draft_shows_above_the_composer(cx: &mut TestAppContext) {
        let (_cx, _) = with_accounts(cx, drafting(false, false));
        let card = node("draft.d1.card")
            .expect("the lead's draft shows in its chat")
            .text;
        for part in ["Backend dev", "Developer", "Opus (latest)", "Owns the API"] {
            assert!(card.contains(part), "{part} in {card}");
        }
        assert!(!card.contains("Name taken"), "{card}");
    }

    #[gpui::test]
    fn edited_draft_saves_with_the_edits(cx: &mut TestAppContext) {
        let (cx, calls) = with_accounts(cx, drafting(false, false));
        click(cx, "draft.d1.review");
        draw(cx);
        click(cx, "new_agent.name");
        cx.simulate_input(" two");
        click(cx, "new_agent.save");
        for _ in 0..6 {
            draw(cx);
        }
        let created = calls_to(&calls, "bots.create");
        assert_eq!(created.len(), 1, "{created:?}");
        assert_eq!(created[0]["name"], "Backend dev two");
        assert_eq!(created[0]["model"], "opus");
        assert_eq!(created[0]["instructions"], "Work in the backend.");
        assert_eq!(
            calls_to(&calls, "projects.saveDraft"),
            [json!({ "id": "d1", "botId": "b2" })]
        );
        for _ in 0..3 {
            draw(cx);
        }
        assert!(node("draft.d1.card").is_none(), "saved drafts go");
    }

    #[gpui::test]
    fn taken_name_is_flagged_and_refusal_keeps_the_card(cx: &mut TestAppContext) {
        let (cx, calls) = with_accounts(cx, drafting(true, true));
        assert!(node("draft.d1.card").unwrap().text.contains("Name taken"));
        click(cx, "draft.d1.review");
        draw(cx);
        click(cx, "new_agent.save");
        for _ in 0..5 {
            draw(cx);
        }
        assert_eq!(
            node("new_agent.problem").unwrap().text,
            "An agent named Backend dev already exists."
        );
        assert!(calls_to(&calls, "projects.saveDraft").is_empty());
        click(cx, "dialog.cancel");
        draw(cx);
        assert!(node("draft.d1.card").is_some(), "the draft stays");
    }

    #[gpui::test]
    fn discard_removes_the_card(cx: &mut TestAppContext) {
        let (cx, calls) = with_accounts(cx, drafting(false, false));
        click(cx, "draft.d1.discard");
        for _ in 0..4 {
            draw(cx);
        }
        assert_eq!(
            calls_to(&calls, "projects.discardDraft"),
            [json!({ "id": "d1" })]
        );
        assert!(node("draft.d1.card").is_none());
    }

    /// Final review: an agent added to a project while the app runs gets its Project pane the next time its chat
    /// opens, with no restart.
    #[gpui::test]
    fn joining_a_project_shows_when_the_chat_opens_again(cx: &mut TestAppContext) {
        use crate::ui::shell::route::Navigate as _;
        let joined = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        let listed = joined.clone();
        let project = team_project();
        let rpc = serving(used(None, None), true).on::<method::ProjectsList>(move |_| {
            Ok(if listed.load(std::sync::atomic::Ordering::SeqCst) {
                vec![project.clone()]
            } else {
                vec![]
            })
        });
        let (cx, _) = opened(cx, rpc, "");
        assert!(node("project_panel.title").is_none(), "in no project yet");
        joined.store(true, std::sync::atomic::Ordering::SeqCst);
        cx.update(|_, cx| cx.navigate(Route::Agents));
        draw(cx);
        cx.update(|_, cx| cx.navigate(Route::Chat("b1".into())));
        for _ in 0..30 {
            draw(cx);
        }
        assert!(
            cx.update(|_, cx| crate::ui::chat::project_panel::in_project("b1", cx)),
            "read again as the chat opened"
        );
    }

    /// Completion review 1: the lead's new draft shows above the message box after its reply, with the side panel
    /// closed (as a chat starts).
    #[gpui::test]
    fn a_draft_shows_after_the_reply_with_the_panel_closed(cx: &mut TestAppContext) {
        let ready = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        let drafted = ready.clone();
        let rpc = serving(used(None, None), true).on::<method::ProjectsDrafts>(move |_| {
            Ok(if drafted.load(std::sync::atomic::Ordering::SeqCst) {
                vec![draft(false)]
            } else {
                vec![]
            })
        });
        let mut app_state = chat(turns(2), false);
        app_state.accounts = Some(vec![account("a1", "Personal")]);
        let (cx, _) =
            crate::ui::testing::app_with_panel(cx, Route::Chat("b1".into()), app_state, rpc);
        for _ in 0..5 {
            draw(cx);
        }
        assert!(node("draft.d1.card").is_none());
        ready.store(true, std::sync::atomic::Ordering::SeqCst);
        cx.update(|_, cx| {
            store::update(cx, |state| {
                if let Some(conversation) = state.conversations.get_mut("b1") {
                    conversation
                        .messages
                        .push(message("m9", "b1", "Drafted Backend dev.", 9));
                }
                true
            })
        });
        for _ in 0..5 {
            draw(cx);
        }
        assert!(
            node("draft.d1.card").is_some(),
            "the card shows with the panel closed"
        );
    }

    /// Completion review 2: a description past 140 characters is caught before the agent is made.
    #[gpui::test]
    fn a_long_description_is_refused_before_the_agent_is_made(cx: &mut TestAppContext) {
        let (cx, calls) = with_accounts(cx, making(&[], 0));
        click(cx, "project_panel.new_agent");
        draw(cx);
        click(cx, "new_agent.name");
        cx.simulate_input("Backend dev");
        click(cx, "new_agent.description");
        cx.simulate_input(&"a".repeat(141));
        click(cx, "new_agent.save");
        for _ in 0..3 {
            draw(cx);
        }
        assert_eq!(
            node("new_agent.problem").unwrap().text,
            "A description is at most 140 characters."
        );
        assert!(calls_to(&calls, "bots.create").is_empty());
    }

    // ---- the stepped picker (chat picker plan, task 3) ----

    fn codex_account(id: &str) -> protocol::accounts::AccountInfo {
        let mut info = account(id, "GPT work");
        info.provider = protocol::model::Provider::Codex;
        info
    }

    /// Lead dev (b1) and Tester (b2) on Home Lab; `allowed` accounts; `busy` refuses bots.update; `old` lacks
    /// chat.handOver.
    fn picking<'a>(
        cx: &'a mut TestAppContext,
        in_project: bool,
        allowed: &'static [&'static str],
        busy: bool,
        old: bool,
    ) -> (&'a mut gpui::VisualTestContext, std::sync::Arc<FakeRpc>) {
        let mut project = team_project();
        project
            .input
            .members
            .push(protocol::projects::ProjectMember {
                bot_id: "b2".into(),
                roles: vec![protocol::projects::ProjectRole::Tester],
                instructions: String::new(),
            });
        let listed = project.clone();
        let model = |id: &str| protocol::model::ModelInfo {
            id: id.into(),
            label: format!("Claude {id}"),
            is_default: id == "sonnet",
        };
        let mut rpc = making(allowed, 0)
            .on::<method::ProjectsList>(move |_| {
                Ok(if in_project {
                    vec![listed.clone()]
                } else {
                    vec![]
                })
            })
            .on::<method::ModelsList>(move |_| Ok(vec![model("sonnet"), model("claude-opus-5-5")]))
            .on::<method::BotsUpdate>(move |params| {
                if busy {
                    return Err(client::RpcError::Daemon {
                        code: protocol::ErrorCode::Busy,
                        message: "This agent is working on a task.".into(),
                    });
                }
                let id = params["id"].as_str().unwrap_or("b1").to_owned();
                Ok(bot(&id, "Agent", BotState::Idle))
            });
        if old {
            rpc = rpc.on::<method::ChatHandOver>(|_| {
                Err(client::RpcError::Daemon {
                    code: protocol::ErrorCode::NotFound,
                    message: "Unknown method".into(),
                })
            });
        } else {
            rpc = rpc.on::<method::ChatHandOver>(|_| Ok(protocol::wire::Empty {}));
        }
        let mut app_state = chat(turns(2), false);
        app_state.bots.push(bot("b2", "Tester", BotState::Idle));
        app_state.accounts = Some(vec![
            account("a1", "Personal"),
            account("a2", "Work"),
            codex_account("c1"),
        ]);
        let (cx, calls) =
            crate::ui::testing::app_with_panel(cx, Route::Chat("b1".into()), app_state, rpc);
        for _ in 0..5 {
            draw(cx);
        }
        (cx, calls)
    }

    fn to_agents(cx: &mut gpui::VisualTestContext) {
        click(cx, "composer.b1.model.open");
        click(cx, "composer.b1.provider.claude");
        draw(cx);
        click(cx, "composer.b1.model.claude-opus-5-5");
        draw(cx);
    }

    /// A message written now (later than any switch made before it).
    fn just_now(id: &str, author: &str, body: &str) -> Message {
        let mut made = message(id, author, body, 0);
        made.created_at = jiff::Timestamp::now()
            .checked_add(jiff::SignedDuration::from_secs(1))
            .unwrap()
            .strftime("%Y-%m-%dT%H:%M:%S%.3fZ")
            .to_string();
        made
    }

    /// Completion review 2: the target's history loading (its old replies) doesn't end the catching up; its first
    /// reply after the switch does.
    #[gpui::test]
    fn catching_up_survives_the_history_loading(cx: &mut TestAppContext) {
        let (cx, _) = picking(cx, true, &[], false, false);
        to_agents(cx);
        click(cx, "composer.b1.agent.b2");
        for _ in 0..5 {
            draw(cx);
        }
        cx.update(|_, cx| {
            store::update(cx, |state| {
                let mut old = message("o1", "b2", "An old answer.", 1);
                old.conversation_id = "b2".into();
                state.conversations.insert(
                    "b2".into(),
                    Conversation {
                        status: ConversationStatus::Ready,
                        messages: vec![old],
                        has_more: false,
                        pending: Vec::new(),
                    },
                );
                true
            })
        });
        for _ in 0..3 {
            draw(cx);
        }
        assert!(
            node("chat.b2.catching_up").is_some(),
            "an old reply isn't the answer"
        );
        cx.update(|_, cx| {
            store::update(cx, |state| {
                if let Some(conversation) = state.conversations.get_mut("b2") {
                    let mut reply = just_now("n1", "b2", "Caught up.");
                    reply.conversation_id = "b2".into();
                    conversation.messages.push(reply);
                }
                true
            })
        });
        for _ in 0..3 {
            draw(cx);
        }
        assert!(node("chat.b2.catching_up").is_none());
    }

    #[gpui::test]
    fn picker_goes_provider_model_agent(cx: &mut TestAppContext) {
        let (cx, _) = picking(cx, true, &[], false, false);
        click(cx, "composer.b1.model.open");
        assert!(node("composer.b1.provider.claude").is_some());
        assert!(node("composer.b1.provider.codex").is_some());
        assert!(node("composer.b1.provider.opencode").is_some());
        assert!(node("composer.b1.provider.antigravity").is_some());
        click(cx, "composer.b1.provider.claude");
        draw(cx);
        assert!(node("composer.b1.model.claude-opus-5-5").is_some());
        click(cx, "composer.b1.model.claude-opus-5-5");
        draw(cx);
        assert!(
            node("composer.b1.agent.b1")
                .unwrap()
                .text
                .contains("this chat")
        );
        assert!(node("composer.b1.agent.b2").is_some());
        assert!(node("composer.b1.add_more").is_some());
    }

    #[gpui::test]
    fn choosing_another_agent_applies_and_hands_over(cx: &mut TestAppContext) {
        let (cx, calls) = picking(cx, true, &[], false, false);
        to_agents(cx);
        click(cx, "composer.b1.agent.b2");
        for _ in 0..5 {
            draw(cx);
        }
        assert_eq!(
            calls_to(&calls, "bots.update"),
            [json!({ "id": "b2", "patch": { "model": "claude-opus-5-5" } })]
        );
        assert_eq!(
            calls_to(&calls, "chat.handOver"),
            [json!({ "botId": "b2", "fromBotId": "b1" })]
        );
        assert_eq!(
            cx.update(|_, cx| route::current(cx)),
            Route::Chat("b2".into())
        );
        assert!(cx.update(|_, cx| crate::ui::chat::catching_up::is("b2", cx)));
    }

    #[gpui::test]
    fn choosing_this_agent_stays(cx: &mut TestAppContext) {
        let (cx, calls) = picking(cx, true, &[], false, false);
        to_agents(cx);
        click(cx, "composer.b1.agent.b1");
        for _ in 0..5 {
            draw(cx);
        }
        assert_eq!(calls_to(&calls, "bots.update").len(), 1);
        assert!(calls_to(&calls, "chat.handOver").is_empty());
        assert_eq!(
            cx.update(|_, cx| route::current(cx)),
            Route::Chat("b1".into())
        );
    }

    #[gpui::test]
    fn an_agent_outside_a_project_applies_at_step_two(cx: &mut TestAppContext) {
        let (cx, calls) = picking(cx, false, &[], false, false);
        to_agents(cx);
        for _ in 0..3 {
            draw(cx);
        }
        assert!(node("composer.b1.agent.b1").is_none(), "no agent step");
        assert_eq!(
            calls_to(&calls, "bots.update"),
            [json!({ "id": "b1", "patch": { "model": "claude-opus-5-5" } })]
        );
    }

    #[gpui::test]
    fn a_provider_with_no_allowed_account_is_disabled(cx: &mut TestAppContext) {
        let (cx, _) = picking(cx, true, &["a2"], false, false);
        click(cx, "composer.b1.model.open");
        let codex = node("composer.b1.provider.codex").unwrap();
        assert!(!codex.enabled, "{}", codex.text);
        assert!(
            codex.text.contains("No account allowed in this project"),
            "{}",
            codex.text
        );
        assert!(node("composer.b1.provider.claude").unwrap().enabled);
    }

    #[gpui::test]
    fn a_busy_agent_refuses_and_nothing_moves(cx: &mut TestAppContext) {
        let (cx, calls) = picking(cx, true, &[], true, false);
        to_agents(cx);
        click(cx, "composer.b1.agent.b2");
        for _ in 0..5 {
            draw(cx);
        }
        assert_eq!(
            text("composer.b1.problem"),
            "This agent is working on a task."
        );
        assert!(calls_to(&calls, "chat.handOver").is_empty());
        assert_eq!(
            cx.update(|_, cx| route::current(cx)),
            Route::Chat("b1".into())
        );
    }

    /// Completion review 3: in a project, Other model… is still there for the agent's own provider.
    #[gpui::test]
    fn other_model_is_offered_in_a_project(cx: &mut TestAppContext) {
        let (cx, _) = picking(cx, true, &[], false, false);
        click(cx, "composer.b1.model.open");
        click(cx, "composer.b1.provider.claude");
        draw(cx);
        assert!(node("composer.b1.model.other").is_some());
    }

    /// Completion review 4: a provider with no account at all can be chosen, and its step offers to add one.
    #[gpui::test]
    fn a_provider_without_accounts_offers_to_add_one(cx: &mut TestAppContext) {
        let (cx, _) = with_accounts(cx, making(&[], 0));
        click(cx, "composer.b1.model.open");
        assert!(node("composer.b1.provider.codex").unwrap().enabled);
        click(cx, "composer.b1.provider.codex");
        draw(cx);
        assert!(
            node("composer.b1.add_account")
                .unwrap()
                .text
                .contains("Add an account for Codex")
        );
        click(cx, "composer.b1.add_account");
        for _ in 0..4 {
            draw(cx);
        }
        assert_eq!(
            cx.update(|_, cx| route::current(cx)),
            Route::Settings(crate::ui::shell::route::Section::Accounts)
        );
    }

    /// Providers and imports plan, task 4: Antigravity is a real choice; picking it moves the agent onto its account.
    #[gpui::test]
    fn picker_offers_antigravity_and_opencode(cx: &mut TestAppContext) {
        let mut gemini = account("g1", "Antigravity");
        gemini.provider = protocol::model::Provider::Antigravity;
        let model = |id: &str| protocol::model::ModelInfo {
            id: id.into(),
            label: id.into(),
            is_default: true,
        };
        let rpc = making(&[], 0)
            .on::<method::ProjectsList>(|_| Ok(vec![]))
            .on::<method::ModelsList>(move |_| Ok(vec![model("gemini-4-neon-high")]))
            .on::<method::BotsUpdate>(|_| Ok(bot("b1", "Forge", BotState::Idle)));
        let mut app_state = chat(turns(2), false);
        app_state.accounts = Some(vec![account("a1", "Personal"), gemini]);
        let (cx, calls) =
            crate::ui::testing::app_with_panel(cx, Route::Chat("b1".into()), app_state, rpc);
        for _ in 0..5 {
            draw(cx);
        }
        click(cx, "composer.b1.model.open");
        assert!(
            node("composer.b1.provider.opencode").unwrap().enabled,
            "no OpenCode account: it offers to add one"
        );
        click(cx, "composer.b1.provider.antigravity");
        for _ in 0..3 {
            draw(cx);
        }
        click(cx, "composer.b1.model.gemini-4-neon-high");
        for _ in 0..4 {
            draw(cx);
        }
        assert_eq!(
            calls_to(&calls, "bots.update"),
            [
                json!({ "id": "b1", "patch": { "provider": "antigravity", "model": "gemini-4-neon-high", "accountId": "g1" } })
            ]
        );
    }

    /// Final review 1: a busy agent refuses even when the chosen model is the one it has.
    #[gpui::test]
    fn a_busy_agent_on_the_same_model_still_refuses(cx: &mut TestAppContext) {
        let (cx, calls) = picking(cx, true, &[], true, false);
        click(cx, "composer.b1.model.open");
        click(cx, "composer.b1.provider.claude");
        draw(cx);
        click(cx, "composer.b1.model.sonnet");
        draw(cx);
        click(cx, "composer.b1.agent.b2");
        for _ in 0..5 {
            draw(cx);
        }
        assert_eq!(
            text("composer.b1.problem"),
            "This agent is working on a task."
        );
        assert!(calls_to(&calls, "chat.handOver").is_empty());
        assert_eq!(
            cx.update(|_, cx| route::current(cx)),
            Route::Chat("b1".into())
        );
    }

    #[gpui::test]
    fn an_older_pc_still_opens_the_agent(cx: &mut TestAppContext) {
        let (cx, _) = picking(cx, true, &[], false, true);
        to_agents(cx);
        click(cx, "composer.b1.agent.b2");
        for _ in 0..5 {
            draw(cx);
        }
        assert_eq!(
            cx.update(|_, cx| route::current(cx)),
            Route::Chat("b2".into())
        );
    }

    /// A provider change on this agent starts a fresh session: the chat says it is catching up until it answers.
    #[gpui::test]
    fn catching_up_clears_after_the_reply(cx: &mut TestAppContext) {
        let (cx, calls) = picking(cx, false, &[], false, false);
        click(cx, "composer.b1.model.open");
        click(cx, "composer.b1.provider.codex");
        draw(cx);
        click(cx, "composer.b1.model.sonnet");
        for _ in 0..5 {
            draw(cx);
        }
        assert_eq!(
            calls_to(&calls, "bots.update"),
            [
                json!({ "id": "b1", "patch": { "provider": "codex", "model": "sonnet", "accountId": "c1" } })
            ]
        );
        assert_eq!(
            text("chat.b1.catching_up"),
            "Catching up on the conversation…"
        );
        cx.update(|_, cx| {
            store::update(cx, |state| {
                if let Some(conversation) = state.conversations.get_mut("b1") {
                    conversation.messages.push(just_now("m9", "b1", "Done."));
                }
                true
            })
        });
        for _ in 0..3 {
            draw(cx);
        }
        assert!(node("chat.b1.catching_up").is_none());
    }

    // ---- Add more… (chat picker plan, task 4) ----

    /// The picker at its agent step, then Add more…; `lead` false makes the team leaderless.
    fn add_more(
        cx: &mut TestAppContext,
        lead: bool,
    ) -> (&mut gpui::VisualTestContext, std::sync::Arc<FakeRpc>) {
        let (cx, calls) = if lead {
            picking(cx, true, &[], false, false)
        } else {
            let mut leaderless = team_project();
            leaderless.input.members[0].roles = vec![protocol::projects::ProjectRole::Developer];
            let model = |id: &str| protocol::model::ModelInfo {
                id: id.into(),
                label: id.into(),
                is_default: false,
            };
            let rpc = making(&[], 0)
                .on::<method::ProjectsList>(move |_| Ok(vec![leaderless.clone()]))
                .on::<method::ModelsList>(move |_| Ok(vec![model("claude-opus-5-5")]));
            with_accounts(cx, rpc)
        };
        to_agents(cx);
        click(cx, "composer.b1.add_more");
        draw(cx);
        (cx, calls)
    }

    const ASKED: &str = "Draft an agent for this project.\nWhat it should do: Owns the API\nRules from me:\n- Use TypeScript\n- Write tests\nRead the project first, and add any rules it needs; put all the rules in its instructions.";

    fn describe(cx: &mut gpui::VisualTestContext, rules: &str) {
        click(cx, "add_more.describe");
        draw(cx);
        click(cx, "add_more.what");
        cx.simulate_input("Owns the API");
        if !rules.is_empty() {
            click(cx, "add_more.rules");
            cx.simulate_input(rules);
        }
    }

    #[gpui::test]
    fn create_opens_new_agent(cx: &mut TestAppContext) {
        let (cx, _) = add_more(cx, true);
        click(cx, "add_more.create");
        draw(cx);
        assert!(node("new_agent.save").is_some());
    }

    #[gpui::test]
    fn describe_sends_the_composed_message_to_the_lead(cx: &mut TestAppContext) {
        let (cx, calls) = add_more(cx, true);
        describe(cx, "Use TypeScript\nWrite tests");
        let context = node("add_more.context").unwrap().text;
        assert!(context.contains("home-lab-dashboard"), "{context}");
        assert!(
            context.contains("Fix the login"),
            "the open tasks by name: {context}"
        );
        click(cx, "add_more.send");
        for _ in 0..4 {
            draw(cx);
        }
        let sent = calls_to(&calls, "chat.send");
        assert_eq!(sent.len(), 1, "{sent:?}");
        assert_eq!(sent[0]["botId"], "b1");
        assert_eq!(sent[0]["text"], ASKED);
        assert!(node("add_more.send").is_none(), "closed");
        assert_eq!(
            cx.update(|_, cx| route::current(cx)),
            Route::Chat("b1".into())
        );
    }

    #[gpui::test]
    fn empty_rules_are_left_out(cx: &mut TestAppContext) {
        let (cx, calls) = add_more(cx, true);
        describe(cx, "");
        click(cx, "add_more.send");
        for _ in 0..4 {
            draw(cx);
        }
        assert_eq!(
            calls_to(&calls, "chat.send")[0]["text"],
            "Draft an agent for this project.\nWhat it should do: Owns the API\nRead the project first, and add any rules it needs; put all the rules in its instructions."
        );
    }

    #[gpui::test]
    fn reading_the_project_can_be_turned_off(cx: &mut TestAppContext) {
        let (cx, calls) = add_more(cx, true);
        describe(cx, "");
        click(cx, "add_more.read_project");
        click(cx, "add_more.send");
        for _ in 0..4 {
            draw(cx);
        }
        assert_eq!(
            calls_to(&calls, "chat.send")[0]["text"],
            "Draft an agent for this project.\nWhat it should do: Owns the API\nAdd any rules it needs; put all the rules in its instructions."
        );
    }

    #[gpui::test]
    fn no_lead_offers_only_create(cx: &mut TestAppContext) {
        let (_cx, _) = add_more(cx, false);
        assert!(node("add_more.create").is_some());
        assert!(node("add_more.describe").is_none());
        assert_eq!(
            node("add_more.no_lead").unwrap().text,
            "This team has no lead to ask."
        );
    }

    #[gpui::test]
    fn add_more_fits(cx: &mut TestAppContext) {
        let (cx, _) = add_more(cx, true);
        describe(cx, "");
        crate::ui::testing::dialog_fits(cx, &["dialog.cancel", "add_more.send"]);
    }

    // ---- the account pill (chat picker plan, task 5) ----

    /// Lead dev's chat on account a1; the project allows `allowed`; `accounts` false is an older PC.
    fn accounting<'a>(
        cx: &'a mut TestAppContext,
        allowed: &'static [&'static str],
        accounts: bool,
    ) -> (&'a mut gpui::VisualTestContext, std::sync::Arc<FakeRpc>) {
        let rpc =
            making(allowed, 0).on::<method::BotsUpdate>(|_| Ok(bot("b1", "Forge", BotState::Idle)));
        let mut app_state = chat(turns(2), false);
        app_state.bots[0].effective_account_id = Some(Some("a1".into()));
        app_state.accounts =
            accounts.then(|| vec![account("a1", "Personal"), account("a2", "Work")]);
        let (cx, calls) =
            crate::ui::testing::app_with_panel(cx, Route::Chat("b1".into()), app_state, rpc);
        for _ in 0..5 {
            draw(cx);
        }
        (cx, calls)
    }

    #[gpui::test]
    fn account_pill_shows_the_active_account(cx: &mut TestAppContext) {
        let (_cx, _) = accounting(cx, &[], true);
        assert!(
            node("composer.b1.account")
                .unwrap()
                .text
                .contains("Personal")
        );
        assert!(
            !node("composer.b1.model.open")
                .unwrap()
                .text
                .contains("Personal"),
            "the model pill is the model"
        );
    }

    #[gpui::test]
    fn choosing_an_account_updates_the_agent(cx: &mut TestAppContext) {
        let (cx, calls) = accounting(cx, &[], true);
        click(cx, "composer.b1.account");
        draw(cx);
        assert!(node("accounts.row.a1").unwrap().text.contains("In use"));
        click(cx, "accounts.row.a2");
        for _ in 0..4 {
            draw(cx);
        }
        assert_eq!(
            calls_to(&calls, "bots.update"),
            [json!({ "id": "b1", "patch": { "accountId": "a2" } })]
        );
        assert!(node("accounts.row.a2").is_none(), "closed");
        assert!(cx.update(|_, cx| crate::ui::chat::catching_up::is("b1", cx)));
    }

    #[gpui::test]
    fn a_disallowed_account_is_disabled(cx: &mut TestAppContext) {
        let (cx, _) = accounting(cx, &["a1"], true);
        click(cx, "composer.b1.account");
        draw(cx);
        let work = node("accounts.row.a2").unwrap();
        assert!(!work.enabled);
        assert!(
            work.text.contains("Not allowed in this project"),
            "{}",
            work.text
        );
    }

    #[gpui::test]
    fn add_account_opens_add_subscription(cx: &mut TestAppContext) {
        let (cx, _) = accounting(cx, &[], true);
        click(cx, "composer.b1.account");
        draw(cx);
        click(cx, "accounts.add.subscription");
        for _ in 0..4 {
            draw(cx);
        }
        // The add happens on Settings, Accounts, whose state shows what goes wrong with a sign-in.
        assert_eq!(
            cx.update(|_, cx| route::current(cx)),
            Route::Settings(crate::ui::shell::route::Section::Accounts)
        );
        assert!(
            text("dialog.title").contains("subscription"),
            "{}",
            text("dialog.title")
        );
    }

    #[gpui::test]
    fn accounts_dialog_fits(cx: &mut TestAppContext) {
        let (cx, _) = accounting(cx, &[], true);
        click(cx, "composer.b1.account");
        draw(cx);
        crate::ui::testing::dialog_fits(cx, &["dialog.cancel"]);
    }

    #[gpui::test]
    fn an_older_pc_shows_only_the_model_pill(cx: &mut TestAppContext) {
        let (_cx, _) = accounting(cx, &[], false);
        assert!(node("composer.b1.account").is_none());
        assert!(node("composer.b1.model.open").is_some());
    }

    /// The gauge is read again when a reply in this chat finishes.
    #[gpui::test]
    fn the_gauge_is_read_again_after_a_reply(cx: &mut TestAppContext) {
        let (cx, calls) = opened(cx, serving(used(Some(42_000), Some(200_000)), true), "");
        let before = calls_to(&calls, "chat.context").len();
        assert!(before >= 1);
        cx.update(|_, cx| {
            store::update(cx, |state| {
                if let Some(conversation) = state.conversations.get_mut("b1") {
                    conversation.messages.push(message("m9", "b1", "Done.", 9));
                }
                true
            })
        });
        for _ in 0..3 {
            draw(cx);
        }
        assert!(calls_to(&calls, "chat.context").len() > before);
    }
}
