//! The Agents overview's view tests (T5.1): `agents/cards.test.tsx` one for one, and the page's behaviours.

use gpui::TestAppContext;
use protocol::model::BotState;
use protocol::wire::method;

use crate::model::overview::overview_summary;
use crate::model::state::{Conversation, ConversationStatus};
use crate::model::testing::FakeRpc;
use crate::ui::shell::route::{self, Route};
use crate::ui::testing::{app, bot, click, draw, ids, node, room, state, text};

fn conversation(status: ConversationStatus) -> Conversation {
    Conversation {
        status,
        messages: Vec::new(),
        has_more: false,
        pending: Vec::new(),
    }
}

/// `cards.test.tsx`: "says nothing of the room's posts while they're being read, and that it has none once they are".
#[gpui::test]
fn a_room_card_says_nothing_while_its_posts_are_read_and_that_it_has_none_once_they_are(
    cx: &mut TestAppContext,
) {
    // The room's agent exists, so Agents shows its overview, not the first run (M5 review M6).
    let mut reading = state(
        vec![bot("b1", "Atlas", BotState::Idle)],
        vec![room("r1", "Growth", &["b1"])],
        vec![],
    );
    reading
        .conversations
        .insert("r1".into(), conversation(ConversationStatus::Loading));
    let (cx, _) = app(cx, Route::Agents, reading, FakeRpc::new());
    assert!(node("agents.room.r1").is_some(), "the room's card");
    assert!(
        node("agents.room.r1.none").is_none(),
        "nothing while reading"
    );
    // A blank line that keeps its height: no "No posts yet" while reading.
    assert!(text("agents.room.r1.line").trim().is_empty());

    cx.update(|_, cx| {
        crate::ui::store::update(cx, |state| {
            state
                .conversations
                .insert("r1".into(), conversation(ConversationStatus::Ready));
            true
        })
    });
    draw(cx);
    assert_eq!(text("agents.room.r1.none"), "No agent chats yet");
    assert_eq!(text("agents.room.r1.line"), "No posts yet");
}

#[gpui::test]
fn every_agent_has_a_card_under_the_summary(cx: &mut TestAppContext) {
    let bots = vec![
        bot("b1", "Forge", BotState::Waiting),
        bot("b2", "Scout", BotState::Working),
        bot("b3", "Ledger", BotState::Idle),
    ];
    let summary = overview_summary(&bots);
    let (_, _) = app(
        cx,
        Route::Agents,
        state(bots, vec![], vec![]),
        FakeRpc::new(),
    );
    assert_eq!(text("screen.agents"), "Agents");
    assert_eq!(text("agents.summary"), summary);
    for id in ["agents.card.b1", "agents.card.b2", "agents.card.b3"] {
        assert!(node(id).is_some(), "{id}");
    }
    assert_eq!(text("agents.card.b2.name"), "Scout");
    // The New agent tile, with everything shown.
    assert!(node("agents.new_bot").is_some());
}

#[gpui::test]
fn the_filter_and_search_narrow_the_cards(cx: &mut TestAppContext) {
    let bots = vec![
        bot("b1", "Forge", BotState::Waiting),
        bot("b2", "Scout", BotState::Working),
        bot("b3", "Ledger", BotState::Idle),
    ];
    let (cx, _) = app(
        cx,
        Route::Agents,
        state(bots, vec![], vec![]),
        FakeRpc::new(),
    );
    click(cx, "agents.filter.working");
    assert_eq!(cards(), ["agents.card.b2"]);
    assert!(
        node("agents.new_bot").is_none(),
        "the tiles only show with everything"
    );

    click(cx, "agents.filter.all");
    click(cx, "agents.search.open");
    cx.simulate_input("led");
    draw(cx);
    assert_eq!(cards(), ["agents.card.b3"]);

    cx.simulate_input("zzz");
    draw(cx);
    assert!(cards().is_empty());
    assert_eq!(text("agents.empty"), "No agents match.");
}

/// The agents' cards on screen, in order.
fn cards() -> Vec<String> {
    ids("agents.card.")
        .into_iter()
        .filter(|id| id.matches('.').count() == 2)
        .collect()
}

#[gpui::test]
fn a_waiting_agent_needs_you_and_review_opens_its_chat(cx: &mut TestAppContext) {
    let bots = vec![
        bot("b1", "Forge", BotState::Waiting),
        bot("b2", "Scout", BotState::Working),
    ];
    let (cx, _) = app(
        cx,
        Route::Agents,
        state(bots, vec![], vec![]),
        FakeRpc::new(),
    );
    assert!(node("agents.need.b1").is_some(), "Forge needs you");
    assert!(node("agents.need.b2").is_none());
    assert_eq!(text("agents.needs.count"), "1 need you");
    click(cx, "agents.need.b1.review");
    assert_eq!(
        cx.update(|_, cx| route::current(cx)),
        Route::Chat("b1".into())
    );
}

#[gpui::test]
fn pause_on_a_card_asks_the_daemon_and_a_failure_says_why(cx: &mut TestAppContext) {
    let bots = vec![bot("b2", "Scout", BotState::Working)];
    let rpc = FakeRpc::new().on::<method::BotsPause>(|_| {
        Err(client::RpcError::Daemon {
            code: protocol::ErrorCode::Internal,
            message: "The agent is busy.".into(),
        })
    });
    let (cx, calls) = app(cx, Route::Agents, state(bots, vec![], vec![]), rpc);
    click(cx, "agents.card.b2.pause");
    let paused: Vec<_> = calls
        .calls()
        .into_iter()
        .filter(|(name, _)| *name == "bots.pause")
        .collect();
    assert_eq!(paused.len(), 1);
    assert_eq!(paused[0].1["id"], "b2");
    assert_eq!(paused[0].1["paused"], true);
    assert!(
        text("agents.card.b2.problem").contains("The agent is busy."),
        "{}",
        text("agents.card.b2.problem")
    );
}

#[gpui::test]
fn new_agent_opens_the_new_agent_screen(cx: &mut TestAppContext) {
    let (cx, _) = app(
        cx,
        Route::Agents,
        state(vec![], vec![], vec![]),
        FakeRpc::new(),
    );
    click(cx, "agents.new");
    assert_eq!(cx.update(|_, cx| route::current(cx)), Route::NewBot);
}

/// M5 review M3: a card whose history failed is asked for again. A change to the agents tries it once more (the
/// TypeScript fetched again on `[bots, ready]`), with no loop while nothing changes; a reconnect (`connected` forgets a
/// failed chat) asks for it again.
#[gpui::test]
fn a_card_asks_again_for_its_history_after_a_failure_and_a_reconnect(cx: &mut TestAppContext) {
    use std::sync::Arc;
    use std::sync::atomic::{AtomicUsize, Ordering};

    let tries = Arc::new(AtomicUsize::new(0));
    let counted = Arc::clone(&tries);
    let rpc = FakeRpc::new().on::<method::ChatHistory>(move |_| {
        if counted.fetch_add(1, Ordering::SeqCst) < 2 {
            Err(client::RpcError::BadResult("down".into()))
        } else {
            Ok(protocol::wire::MessagePage {
                messages: Vec::new(),
                has_more: false,
            })
        }
    });
    let (cx, _) = app(
        cx,
        Route::Agents,
        state(vec![bot("b1", "Atlas", BotState::Idle)], vec![], vec![]),
        rpc,
    );
    draw(cx);
    let status = |cx: &mut gpui::VisualTestContext| {
        cx.update(|_, cx| {
            crate::ui::store::state(cx)
                .conversations
                .get("b1")
                .map(|chat| chat.status)
        })
    };
    assert_eq!(status(cx), Some(ConversationStatus::Failed));
    assert_eq!(tries.load(Ordering::SeqCst), 1);

    // The agent changes: the failed load is tried once more, and fails again.
    cx.update(|_, cx| {
        crate::ui::store::update(cx, |state| {
            state.bots[0].state = BotState::Working;
            true
        })
    });
    draw(cx);
    draw(cx);
    assert_eq!(tries.load(Ordering::SeqCst), 2, "tried again on the change");
    assert_eq!(status(cx), Some(ConversationStatus::Failed));
    draw(cx);
    assert_eq!(
        tries.load(Ordering::SeqCst),
        2,
        "no loop while nothing changes"
    );

    // A reconnect: the same lists again, and the failed chat forgotten. The card asks again.
    cx.update(|_, cx| {
        crate::ui::store::update(cx, |state| {
            let snapshot = crate::model::state::Snapshot {
                bots: state.bots.clone(),
                settings: protocol::model::Settings {
                    chain_limit: 5,
                    relay_url: None,
                },
                routines: state.routines.clone(),
                rooms: state.rooms.clone(),
                accounts: state.accounts.clone(),
                notifications: None,
            };
            crate::model::state::connected(state, snapshot)
        })
    });
    draw(cx);
    draw(cx);
    assert_eq!(
        tries.load(Ordering::SeqCst),
        3,
        "asked again after the reconnect"
    );
    assert_eq!(status(cx), Some(ConversationStatus::Ready));
}

/// A signed-in Claude report (invented version and account).
fn signed_in_claude() -> protocol::model::ProviderSetup {
    protocol::model::ProviderSetup::Claude(protocol::model::SetupFields {
        installed: true,
        version: Some("2.1.280".into()),
        signed_in: true,
        account: Some("fixture-account".into()),
        plan: None,
        error: None,
    })
}

/// M5 review M6: Agents shows the first-run setup under its header until the first agent exists, signed in or not, as
/// the TypeScript's home page did; then it's the overview.
#[gpui::test]
fn no_agents_shows_the_first_run_setup_until_the_first_agent(cx: &mut TestAppContext) {
    let (cx, _) = app(
        cx,
        Route::Agents,
        state(vec![], vec![], vec![]),
        FakeRpc::new(),
    );
    assert_eq!(text("setup.title"), "Set up Tjommie");
    assert!(node("setup.claude").is_some(), "Claude Code's card");
    assert!(node("screen.agents").is_some(), "under the Agents header");
    assert!(node("agents.new_bot").is_none(), "in place of the overview");
    // Signing in doesn't end it.
    cx.update(|_, cx| {
        crate::ui::store::update(cx, |state| {
            state.setup = Some(vec![signed_in_claude()]);
            true
        })
    });
    draw(cx);
    assert!(
        node("setup.claude").is_some(),
        "still the first run once signed in"
    );
    // The first agent does.
    cx.update(|_, cx| {
        crate::ui::store::update(cx, |state| {
            state.bots = vec![bot("b1", "Atlas", BotState::Idle)];
            true
        })
    });
    draw(cx);
    assert!(node("setup.claude").is_none(), "an agent: the overview");
    assert!(node("agents.new_bot").is_some(), "with its New agent tile");
}

/// Create your first agent opens New agent.
#[gpui::test]
fn create_your_first_agent_opens_new_agent(cx: &mut TestAppContext) {
    let (cx, _) = app(
        cx,
        Route::Agents,
        state(vec![], vec![], vec![]),
        FakeRpc::new(),
    );
    click(cx, "setup.create");
    assert_eq!(cx.update(|_, cx| route::current(cx)), Route::NewBot);
}

/// M7 review m9: the Needs you count rolls when it changes, not each time Agents opens (its screen is made afresh then):
/// arriving, the count shows at once; a change then rolls.
#[gpui::test]
fn the_needs_you_count_shows_on_arrival_and_rolls_when_it_changes(cx: &mut TestAppContext) {
    use crate::ui::testing::next_frame;
    let waiting = state(
        vec![
            bot("b1", "Forge", BotState::Waiting),
            bot("b2", "Scout", BotState::Waiting),
        ],
        vec![],
        vec![],
    );
    let (cx, _) = app(cx, Route::Agents, waiting, FakeRpc::new());
    // An inactive window gets its frames at 30 fps by timer instead (gate condition 5).
    cx.update(|window, _| window.activate_window());
    draw(cx);
    assert!(
        !next_frame(cx),
        "the count shows at once, with no roll on arrival"
    );
    cx.update(|_, cx| {
        crate::ui::store::update(cx, |state| {
            state.bots[1].state = BotState::Idle;
            true
        })
    });
    draw(cx);
    assert!(next_frame(cx), "a change rolls");
}

/// Three agents: Forge waiting, Scout working, Ledger idle.
fn three() -> crate::model::state::AppState {
    state(
        vec![
            bot("b1", "Forge", BotState::Waiting),
            bot("b2", "Scout", BotState::Working),
            bot("b3", "Ledger", BotState::Idle),
        ],
        vec![],
        vec![],
    )
}

/// Agents in Kiln on a Mac, light.
#[cfg(target_os = "macos")]
fn kiln_agents(cx: &mut TestAppContext) -> &mut gpui::VisualTestContext {
    cx.update(|cx| cx.set_global(crate::ui::shell::Chrome::Mac));
    let (cx, _) = app(cx, Route::Agents, three(), FakeRpc::new());
    crate::ui::primitives::liquid::show_kiln(cx, desktop_host::device_settings::Theme::Light);
    cx
}

/// The id of the control the keyboard is on.
#[cfg(target_os = "macos")]
fn focused() -> Option<String> {
    crate::test_driver::nodes()
        .into_iter()
        .rev()
        .find(|node| node.focused)
        .map(|node| node.id)
}

/// Plan 0.7.LG1: in Kiln on a Mac the search is always there, a glass capsule 36 pt high across the page, 16 pt under
/// the title row. Nothing opens it. A press anywhere on it (its magnifier too) puts the caret in the field, Tab reaches
/// it after the + button, and what you type narrows the cards as it always did.
#[cfg(target_os = "macos")]
#[gpui::test]
fn kilns_search_is_a_capsule_across_the_page_that_is_always_there(cx: &mut TestAppContext) {
    use gpui::{Modifiers, point, px};
    let cx = kiln_agents(cx);
    assert!(node("agents.search.open").is_none(), "nothing to open");
    let search = node("agents.search").expect("the search");
    assert_eq!(
        (search.role.as_str(), search.text.as_str(), search.focused),
        ("Group", "", false),
        "the capsule has no name of its own: the field in it is the one that says Search agents"
    );
    let title = cx.debug_bounds("agents.drag").expect("the title column");
    let new = node("agents.new").expect("the + button").bounds;
    let at = search.bounds;
    assert_eq!(at.height, 36.);
    assert_eq!(
        at.x,
        f32::from(title.origin.x),
        "from the title's left edge"
    );
    assert_eq!(
        at.x + at.width,
        new.x + new.width,
        "to the + button's right edge"
    );
    assert_eq!(
        at.y,
        f32::from(title.origin.y + title.size.height) + 16.,
        "16 pt under the title row"
    );

    // Tab goes on from the + button to the search.
    click(cx, "agents.filter.all");
    cx.simulate_keystrokes("tab");
    draw(cx);
    assert_eq!(focused().as_deref(), Some("agents.new"));
    cx.simulate_keystrokes("tab");
    draw(cx);
    assert!(node("agents.search").unwrap().focused, "{:?}", focused());
    // Reached by the keyboard, it shows the app's ring, 2 pt clear of the glass's edge.
    let ring = cx.debug_bounds("agents.search.ring").expect("the ring");
    assert_eq!(
        (
            f32::from(ring.origin.x),
            f32::from(ring.origin.y),
            f32::from(ring.size.width),
            f32::from(ring.size.height)
        ),
        (at.x - 4., at.y - 4., at.width + 8., at.height + 8.)
    );

    // A press on the magnifier, 20 pt in from the capsule's left end, puts the caret in the field too.
    click(cx, "agents.filter.all");
    assert!(!node("agents.search").unwrap().focused);
    cx.simulate_click(
        point(px(at.x + 20.), px(at.y + at.height / 2.)),
        Modifiers::none(),
    );
    draw(cx);
    assert!(node("agents.search").unwrap().focused);

    cx.simulate_input("led");
    draw(cx);
    assert_eq!(cards(), ["agents.card.b3"]);
    cx.simulate_input("zzz");
    draw(cx);
    assert!(cards().is_empty());
    assert_eq!(text("agents.empty"), "No agents match.");
    assert_eq!(
        node("agents.search").unwrap().bounds,
        at,
        "the capsule stays where it was"
    );
}

/// Plan 0.7.LG1: in Kiln on a Mac New agent is a round ink + beside the filter, 36 pt, under its 0.7.1 name and id,
/// and it opens New agent. The filter beside it still narrows the cards, and the title column still moves the window
/// with no control in it.
#[cfg(target_os = "macos")]
#[gpui::test]
fn kilns_new_agent_is_a_round_button_beside_the_filter(cx: &mut TestAppContext) {
    use crate::ui::testing::drag_areas_in_top_band;
    let cx = kiln_agents(cx);
    let new = node("agents.new").expect("the + button");
    assert_eq!(
        (new.role.as_str(), new.text.as_str(), new.enabled),
        ("Button", "New agent", true)
    );
    assert_eq!((new.bounds.width, new.bounds.height), (36., 36.));
    let filter = node("agents.filter").expect("the filter").bounds;
    assert_eq!(filter.height, 36.);
    assert_eq!(
        filter.y, new.bounds.y,
        "the track and the button are one height, in one row"
    );
    assert_eq!(new.bounds.x - (filter.x + filter.width), 8.);

    let (areas, inside) = drag_areas_in_top_band(cx, &["agents.drag"]);
    assert!(!areas.is_empty(), "the title column moves the window");
    assert!(inside.is_empty(), "no control lies in it: {inside:?}");

    click(cx, "agents.filter.working");
    assert_eq!(cards(), ["agents.card.b2"]);
    click(cx, "agents.new");
    assert_eq!(cx.update(|_, cx| route::current(cx)), Route::NewBot);
}

/// "Aegis and Windows unchanged": outside Kiln on a Mac the header is 0.7.1's (origin/main's `AgentsScreen::header`):
/// a round Search agents button that opens a 200 px field in its place, and New agent as a small pill, 32 px high,
/// with its words.
#[gpui::test]
fn outside_kiln_on_a_mac_agents_keeps_its_search_button_and_its_new_agent_pill(
    cx: &mut TestAppContext,
) {
    use crate::ui::shell::Chrome;
    use crate::ui::style::{Appearance, LessTransparency, show_appearance};
    use desktop_host::device_settings::{Theme as Mode, ThemeSkin};
    for (chrome, skin) in [
        (Chrome::Windows, ThemeSkin::Aegis),
        (Chrome::Windows, ThemeSkin::Kiln),
        (Chrome::Mac, ThemeSkin::Aegis),
    ] {
        cx.update(|cx| cx.set_global(chrome));
        let (cx, _) = app(cx, Route::Agents, three(), FakeRpc::new());
        cx.update(|_, cx| {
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
        draw(cx);
        let said = format!("{chrome:?} {skin:?}");
        assert!(node("agents.search").is_none(), "{said}: no field yet");
        let open = node("agents.search.open").expect("the search button");
        assert_eq!(
            (open.role.as_str(), open.text.as_str()),
            ("Button", "Search agents"),
            "{said}"
        );
        assert_eq!(
            (open.bounds.width, open.bounds.height),
            (36., 36.),
            "{said}"
        );
        let new = node("agents.new").expect("the pill");
        assert_eq!(new.text, "New agent", "{said}");
        assert_eq!(new.bounds.height, 32., "{said}");
        assert!(
            new.bounds.width > 100.,
            "{said}: the pill carries its words"
        );
        assert_eq!(
            new.bounds.x - (open.bounds.x + open.bounds.width),
            8.,
            "{said}"
        );

        click(cx, "agents.search.open");
        assert!(node("agents.search.open").is_none(), "{said}");
        let field = node("agents.search").expect("the field");
        assert_eq!(
            (field.bounds.width, field.bounds.height),
            (200., 40.),
            "{said}"
        );
        assert!(field.focused, "{said}");
        cx.simulate_input("led");
        draw(cx);
        assert_eq!(cards(), ["agents.card.b3"], "{said}");
    }
}

/// Many-agents plan, task 2: an idle agent whose turn waits says its place in line, on its card and in its chat.
#[gpui::test]
fn a_waiting_agent_says_its_place(cx: &mut TestAppContext) {
    let bots = vec![
        bot("b1", "Forge", BotState::Working),
        bot("b2", "Scout", BotState::Idle),
    ];
    let line = protocol::turns::TurnLine {
        limit: 1,
        running: vec!["b1".into()],
        waiting: vec!["b9".into(), "b2".into()],
    };
    let (cx, _) = app(
        cx,
        Route::Agents,
        crate::model::state::AppState {
            turn_line: Some(line),
            ..state(bots, vec![], vec![])
        },
        FakeRpc::new(),
    );
    assert_eq!(
        text("agents.card.b2.state"),
        "Waiting for a turn (2nd in line)"
    );
    assert_eq!(text("agents.card.b1.state"), "Working");
    use crate::ui::shell::route::Navigate as _;
    cx.update(|_, cx| cx.navigate(Route::Chat("b2".into())));
    draw(cx);
    assert_eq!(text("chat.b2.state"), "Waiting for a turn (2nd in line)");
}

/// Many-agents plan, task 4: a card shows its agent's description.
#[gpui::test]
fn a_card_shows_its_description(cx: &mut TestAppContext) {
    let bots = vec![
        bot("b1", "Forge", BotState::Idle),
        bot("b2", "Scout", BotState::Idle),
    ];
    let (_cx, _) = app(
        cx,
        Route::Agents,
        crate::model::state::AppState {
            bot_descriptions: Some(vec![protocol::project_chat::BotDescription {
                bot_id: "b1".into(),
                text: "Reviews pull requests".into(),
            }]),
            ..state(bots, vec![], vec![])
        },
        FakeRpc::new(),
    );
    assert_eq!(text("agents.card.b1.description"), "Reviews pull requests");
    assert!(node("agents.card.b2.description").is_none());
}

/// Many-agents plan, task 5: Import all shows what it will do per account, then makes and updates the agents in order.
#[gpui::test]
fn import_all_previews_then_imports(cx: &mut TestAppContext) {
    let profile =
        |id: &str, name: &str, provider: &str, notes: &str| protocol::project_chat::PaseoProfile {
            id: id.into(),
            name: name.into(),
            provider: provider.into(),
            model: "sonnet".into(),
            notes: notes.into(),
            mode: "auto".into(),
            thinking: "high".into(),
        };
    let profiles = vec![
        profile("p1", "Kuumba - Small Worker", "claude", "Small edits."),
        profile("p2", "Kuumba - Code Reviewer", "claude", "Reviews code."),
        profile("p3", "Lead Developer", "codex", "Leads."),
    ];
    let account: protocol::accounts::AccountInfo = serde_json::from_value(serde_json::json!({
        "id": "a1", "provider": "claude", "label": "Claude Kuumba", "kind": "subscription", "isDefault": true,
        "isFallback": false, "spendingCapUsd": null, "createdAt": "2026-12-01T00:00:00Z",
        "hasCredential": true, "setup": null, "limits": [], "signIn": null,
        "spending": { "knownUsd": 0.0, "unknownRows": 0, "capUsd": null, "blocked": false }
    }))
    .unwrap();
    let mut reviewer = bot("b1", "Reviewer", BotState::Idle);
    reviewer.account_id = Some(Some("a1".into()));
    reviewer.instructions = "Reviews code.".into();
    let updated = reviewer.clone();
    let rpc = FakeRpc::new()
        .on::<method::PaseoProfiles>(move |_| Ok(profiles.clone()))
        .on::<method::ModelsList>(|_| Ok(vec![]))
        .on::<method::BotsCreate>(|params| {
            Ok(bot(
                "n1",
                params["name"].as_str().unwrap_or_default(),
                BotState::Idle,
            ))
        })
        .on::<method::BotsUpdate>(move |_| Ok(updated.clone()))
        .on::<method::BotsSetDescription>(|_| Ok(protocol::wire::Empty {}))
        .on::<method::BotsSetDetails>(|_| Ok(protocol::wire::Empty {}));
    let (cx, calls) = app(
        cx,
        Route::Agents,
        crate::model::state::AppState {
            accounts: Some(vec![account]),
            bot_details: Some(vec![]),
            ..state(vec![reviewer], vec![], vec![])
        },
        rpc,
    );
    click(cx, "agents.import_all");
    for _ in 0..6 {
        draw(cx);
    }
    assert_eq!(
        text("import_all.account.a1"),
        "Claude Kuumba: 2 agents — 1 new, 1 updated"
    );
    assert_eq!(
        text("import_all.skipped"),
        "1 profile has no matching account. Add one in Settings, Accounts."
    );
    assert_eq!(text("import_all.go"), "Import 2 agents");
    click(cx, "import_all.go");
    for _ in 0..10 {
        draw(cx);
    }
    let order: Vec<&str> = calls
        .calls()
        .into_iter()
        .map(|(name, _)| name)
        .filter(|name| name.starts_with("bots."))
        .collect();
    assert_eq!(
        order,
        [
            "bots.create",
            "bots.setDescription",
            "bots.setDetails",
            "bots.update",
            "bots.setDescription",
            "bots.setDetails"
        ]
    );
    assert!(node("import_all.go").is_none(), "closed");
}

/// Many-agents plan, task 6: Remove duplicates lists each set's kept agent and ticks the rest; what stays ticked goes.
#[gpui::test]
fn remove_duplicates_lists_then_deletes(cx: &mut TestAppContext) {
    let agent = |id: &str, name: &str, instructions: &str, made: &str| {
        let mut each = bot(id, name, BotState::Idle);
        each.account_id = Some(Some("a1".into()));
        each.instructions = instructions.into();
        each.created_at = made.into();
        each
    };
    let bots = vec![
        agent("b1", "Reviewer", "Review.", "2026-12-01"),
        agent("b2", "Reviewer (Work)", "Review.", "2026-12-02"),
        agent("b3", "Reviewer (Work 2)", "Review.", "2026-12-03"),
        agent("c1", "Writer", "Write.", "2026-12-01"),
        agent("c2", "Writer (Work)", "Write.", "2026-12-04"),
        agent("d1", "Lone", "Alone.", "2026-12-01"),
    ];
    let rpc = FakeRpc::new().on::<method::BotsDelete>(|_| Ok(protocol::wire::Empty {}));
    let (cx, calls) = app(cx, Route::Agents, state(bots, vec![], vec![]), rpc);
    click(cx, "agents.duplicates");
    assert_eq!(text("duplicates.group.b1"), "Keeping Reviewer");
    assert_eq!(text("duplicates.group.c1"), "Keeping Writer");
    assert_eq!(
        text("duplicates.note"),
        "Their chats are deleted with them."
    );
    assert_eq!(text("duplicates.go"), "Remove 3 agents");
    click(cx, "duplicates.bot.b3");
    assert_eq!(text("duplicates.go"), "Remove 2 agents");
    click(cx, "duplicates.go");
    for _ in 0..6 {
        draw(cx);
    }
    let deleted: Vec<serde_json::Value> = calls
        .calls()
        .into_iter()
        .filter(|(name, _)| *name == "bots.delete")
        .map(|(_, params)| params["id"].clone())
        .collect();
    assert_eq!(deleted, [serde_json::json!("b2"), serde_json::json!("c2")]);
    assert!(node("duplicates.go").is_none(), "closed");
}

#[gpui::test]
fn no_duplicates_says_so(cx: &mut TestAppContext) {
    let bots = vec![
        bot("b1", "Forge", BotState::Idle),
        bot("b2", "Scout", BotState::Idle),
    ];
    let (cx, _) = app(
        cx,
        Route::Agents,
        state(bots, vec![], vec![]),
        FakeRpc::new(),
    );
    click(cx, "agents.duplicates");
    assert_eq!(text("duplicates.none"), "No duplicate agents.");
}

/// Final review: an Import all the daemon stops part way, run again, updates what it already made instead of making it
/// again (the second Create would be refused for its taken name).
#[gpui::test]
fn a_stopped_import_resumes_without_copying_again(cx: &mut TestAppContext) {
    use std::sync::Arc;
    use std::sync::atomic::{AtomicUsize, Ordering};
    let profile = |id: &str, name: &str, notes: &str| protocol::project_chat::PaseoProfile {
        id: id.into(),
        name: name.into(),
        provider: "claude".into(),
        model: "sonnet".into(),
        notes: notes.into(),
        mode: "auto".into(),
        thinking: "high".into(),
    };
    let profiles = vec![
        profile("p1", "Kuumba - Small Worker", "Small edits."),
        profile("p2", "Kuumba - Code Reviewer", "Reviews code."),
    ];
    let account: protocol::accounts::AccountInfo = serde_json::from_value(serde_json::json!({
        "id": "a1", "provider": "claude", "label": "Claude Kuumba", "kind": "subscription", "isDefault": true,
        "isFallback": false, "spendingCapUsd": null, "createdAt": "2026-12-01T00:00:00Z",
        "hasCredential": true, "setup": null, "limits": [], "signIn": null,
        "spending": { "knownUsd": 0.0, "unknownRows": 0, "capUsd": null, "blocked": false }
    }))
    .unwrap();
    let creates = Arc::new(AtomicUsize::new(0));
    let rpc = FakeRpc::new()
        .on::<method::PaseoProfiles>(move |_| Ok(profiles.clone()))
        .on::<method::ModelsList>(|_| Ok(vec![]))
        .on::<method::BotsCreate>(move |params| {
            let n = creates.fetch_add(1, Ordering::SeqCst);
            if n == 1 {
                return Err(client::RpcError::Daemon {
                    code: protocol::ErrorCode::Internal,
                    message: "The disk is full.".into(),
                });
            }
            let mut made = bot(
                &format!("n{n}"),
                params["name"].as_str().unwrap_or_default(),
                BotState::Idle,
            );
            made.account_id = Some(Some("a1".into()));
            made.instructions = params["instructions"].as_str().unwrap_or_default().into();
            Ok(made)
        })
        .on::<method::BotsUpdate>(|_| Ok(bot("n0", "Small Worker", BotState::Idle)))
        .on::<method::BotsSetDescription>(|_| Ok(protocol::wire::Empty {}))
        .on::<method::BotsSetDetails>(|_| Ok(protocol::wire::Empty {}));
    let (cx, calls) = app(
        cx,
        Route::Agents,
        crate::model::state::AppState {
            accounts: Some(vec![account]),
            bot_details: Some(vec![]),
            ..state(vec![], vec![], vec![])
        },
        rpc,
    );
    click(cx, "agents.import_all");
    for _ in 0..6 {
        draw(cx);
    }
    click(cx, "import_all.go");
    for _ in 0..10 {
        draw(cx);
    }
    assert!(text("import_all.problem").contains("The disk is full."));
    assert_eq!(
        text("import_all.account.a1"),
        "Claude Kuumba: 2 agents — 1 new, 1 updated"
    );
    let before = calls.calls().len();
    click(cx, "import_all.go");
    for _ in 0..10 {
        draw(cx);
    }
    let again: Vec<&str> = calls.calls()[before..]
        .iter()
        .map(|(name, _)| *name)
        .filter(|name| name.starts_with("bots."))
        .collect();
    assert_eq!(again.first(), Some(&"bots.update"), "{again:?}");
    assert!(node("import_all.go").is_none(), "closed");
}
