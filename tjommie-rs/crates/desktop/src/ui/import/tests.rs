//! The import screens over the store's fake: the first run's choice, Settings' entry, the preview, the run and its
//! result. Invented agents, folders and sizes.

use std::path::PathBuf;
use std::sync::Arc;

use gpui::{App, IntoElement as _, TestAppContext, VisualTestContext, Window, div};
use protocol::Event;
use protocol::migration::{
    ImportAgent, ImportAgentStatus, ImportChoice, ImportPreview, ImportProgress, ImportState,
    ImportSummary,
};
use protocol::model::Provider;
use protocol::wire::{Empty, method};
use serde_json::{Value, json};

use super::{CANCELLED, Stage, agent_line, checklist, size};
use crate::model::testing::FakeRpc;
use crate::ui::testing::{click, draw, node, state, text};

const GB: u64 = 1_000_000_000;

fn asked(calls: &FakeRpc, method: &str) -> Vec<Value> {
    calls
        .calls()
        .into_iter()
        .filter(|(name, _)| *name == method)
        .map(|(_, params)| params)
        .collect()
}

fn unchosen(rpc: FakeRpc) -> FakeRpc {
    rpc.on::<method::ImportState>(|_| {
        Ok(ImportState {
            choice: None,
            last: None,
        })
    })
}

fn agent(id: &str, name: &str, status: ImportAgentStatus) -> ImportAgent {
    ImportAgent {
        id: id.to_owned(),
        name: name.to_owned(),
        provider: Provider::Claude,
        model: "sonnet".to_owned(),
        messages: 12,
        bytes: 2 * GB,
        file_bytes: GB,
        status,
    }
}

/// Three agents in a copied folder: one new, one already here, one that comes in renamed.
fn folder_preview(free_bytes: u64) -> ImportPreview {
    ImportPreview {
        source: "Tjommie-copy".to_owned(),
        agents: vec![
            agent("bot-a", "Scout", ImportAgentStatus::New),
            agent("bot-b", "Ada", ImportAgentStatus::AlreadyHere),
            agent(
                "bot-c",
                "Wren",
                ImportAgentStatus::Renamed {
                    to: "Wren (from Tjommie-copy)".to_owned(),
                },
            ),
        ],
        routines: 2,
        total_bytes: 6 * GB,
        free_bytes: Some(free_bytes),
    }
}

fn summary() -> ImportSummary {
    ImportSummary {
        source: "Tjommie-copy".to_owned(),
        at: "2026-12-13T10:00:00Z".to_owned(),
        imported: 2,
        skipped: 1,
        routines_paused: 2,
        needs_folder: vec!["Scout".to_owned()],
        needs_sign_in: vec![Provider::Claude, Provider::Codex],
    }
}

/// The first run alone, over the store's fake: no agents, on this computer's own daemon (or `host`'s).
fn first_run<'a>(
    cx: &'a mut TestAppContext,
    host: Option<&str>,
    rpc: FakeRpc,
) -> (&'a mut VisualTestContext, Arc<FakeRpc>) {
    let mut connected = state(vec![], vec![], vec![]);
    connected.host = host.map(str::to_owned);
    let calls = cx.update(|cx| crate::ui::store::fake(cx, connected, rpc));
    let cx = crate::ui::primitives::test_window(cx, crate::ui::setup::first_run);
    draw(cx);
    draw(cx);
    (cx, calls)
}

fn settings_card(window: &mut Window, cx: &mut App) -> gpui::AnyElement {
    super::settings_card(window, cx).unwrap_or_else(|| div().into_any_element())
}

/// Settings' Import entry alone, over the store's fake.
fn settings<'a>(
    cx: &'a mut TestAppContext,
    host: Option<&str>,
    rpc: FakeRpc,
) -> (&'a mut VisualTestContext, Arc<FakeRpc>) {
    let mut connected = state(vec![], vec![], vec![]);
    connected.host = host.map(str::to_owned);
    let calls = cx.update(|cx| crate::ui::store::fake(cx, connected, rpc));
    let cx = crate::ui::primitives::test_window(cx, settings_card);
    draw(cx);
    (cx, calls)
}

/// Settings' Choose folder…, with the copied folder picked in the system's dialog.
fn pick_folder(cx: &mut VisualTestContext) {
    click(cx, "settings.import.choose");
    cx.simulate_path_prompt_response(|_| Some(vec![PathBuf::from("/tmp/Tjommie-copy")]));
    draw(cx);
}

fn stage(cx: &mut VisualTestContext) -> Stage {
    cx.update(|_, cx| super::stage(cx))
}

#[gpui::test]
fn a_computer_without_a_choice_offers_start_fresh_or_import(cx: &mut TestAppContext) {
    let (_, calls) = first_run(cx, None, unchosen(FakeRpc::new()));
    assert!(text("import.choice.title").starts_with("Set up this "));
    assert!(node("import.choice.fresh").is_some());
    assert!(node("import.choice.folder").is_some());
    assert!(node("setup.title").is_none(), "the choice comes first");
    assert_eq!(asked(&calls, "import.state").len(), 1);
}

#[gpui::test]
fn start_fresh_records_the_choice_and_opens_set_up(cx: &mut TestAppContext) {
    let rpc = unchosen(FakeRpc::new()).on::<method::ImportChoose>(|_| Ok(Empty {}));
    let (cx, calls) = first_run(cx, None, rpc);
    click(cx, "import.choice.fresh");
    draw(cx);
    assert_eq!(
        asked(&calls, "import.choose"),
        vec![json!({ "choice": "fresh" })]
    );
    assert!(node("import.choice.title").is_none());
    assert_eq!(text("setup.title"), "Set up Tjommie");
}

#[gpui::test]
fn a_refused_choice_says_why_and_stays(cx: &mut TestAppContext) {
    let (cx, _) = first_run(cx, None, unchosen(FakeRpc::new()));
    click(cx, "import.choice.fresh");
    draw(cx);
    assert!(node("import.choice.title").is_some());
    assert!(node("import.problem").is_some());
}

#[gpui::test]
fn an_older_daemon_keeps_the_first_run_as_it_was(cx: &mut TestAppContext) {
    first_run(cx, None, FakeRpc::new());
    assert!(node("import.choice.title").is_none());
    assert_eq!(text("setup.title"), "Set up Tjommie");
}

#[gpui::test]
fn a_choice_already_made_keeps_the_first_run_as_it_was(cx: &mut TestAppContext) {
    let rpc = FakeRpc::new().on::<method::ImportState>(|_| {
        Ok(ImportState {
            choice: Some(ImportChoice::Fresh),
            last: None,
        })
    });
    first_run(cx, None, rpc);
    assert!(node("import.choice.title").is_none());
    assert_eq!(text("setup.title"), "Set up Tjommie");
}

#[gpui::test]
fn a_paired_device_neither_asks_nor_offers_import(cx: &mut TestAppContext) {
    let (_, calls) = first_run(cx, Some("studio"), unchosen(FakeRpc::new()));
    assert!(node("import.choice.title").is_none());
    assert!(asked(&calls, "import.state").is_empty());
}

#[gpui::test]
fn settings_offers_import_on_this_computer_only(cx: &mut TestAppContext) {
    settings(cx, None, FakeRpc::new());
    assert_eq!(text("settings.import.choose"), "Choose folder…");
}

#[gpui::test]
fn settings_on_a_paired_device_has_no_import(cx: &mut TestAppContext) {
    settings(cx, Some("studio"), FakeRpc::new());
    assert!(node("settings.import.choose").is_none());
}

#[gpui::test]
fn the_preview_lists_each_agent_and_the_space_it_needs(cx: &mut TestAppContext) {
    let rpc = FakeRpc::new().on::<method::ImportPreview>(|_| Ok(folder_preview(50 * GB)));
    let (cx, calls) = settings(cx, None, rpc);
    pick_folder(cx);
    assert_eq!(
        asked(&calls, "import.preview"),
        vec![json!({ "folder": "/tmp/Tjommie-copy" })]
    );
    assert_eq!(text("import.preview.lead"), "3 agents in Tjommie-copy.");
    assert!(text("import.agent_row.0").contains("New"));
    assert!(text("import.agent_row.1").contains("Already here, left as it is"));
    assert!(text("import.agent_row.2").contains("Will be renamed to Wren (from Tjommie-copy)"));
    assert!(node("import.agent.0").is_some());
    assert!(
        node("import.agent.1").is_none(),
        "an agent already here can't be picked"
    );
    assert!(node("import.agent.2").is_some());
    assert!(text("import.space").starts_with("Needs about 5.6 GB."));
    assert!(node("import.space_short").is_none());
    assert!(node("import.run").unwrap().enabled);
}

#[gpui::test]
fn short_space_disables_import_until_files_are_left_out(cx: &mut TestAppContext) {
    let rpc = FakeRpc::new().on::<method::ImportPreview>(|_| Ok(folder_preview(GB)));
    let (cx, _) = settings(cx, None, rpc);
    pick_folder(cx);
    assert!(node("import.space_short").is_some());
    assert!(!node("import.run").unwrap().enabled);
    cx.update(|_, cx| super::edit_picked(cx, |picked| picked.files = false));
    draw(cx);
    assert!(node("import.space_short").is_none());
    assert!(node("import.run").unwrap().enabled);
}

#[gpui::test]
fn an_unreadable_folder_says_why(cx: &mut TestAppContext) {
    let (cx, _) = settings(cx, None, FakeRpc::new());
    pick_folder(cx);
    assert!(matches!(stage(cx), Stage::Idle));
    assert!(node("import.problem").is_some());
}

#[gpui::test]
fn import_sends_what_was_picked_and_shows_the_checklist(cx: &mut TestAppContext) {
    let rpc = FakeRpc::new()
        .on::<method::ImportPreview>(|_| Ok(folder_preview(50 * GB)))
        .on::<method::ImportRun>(|_| Ok(summary()));
    let (cx, calls) = settings(cx, None, rpc);
    pick_folder(cx);
    cx.update(|_, cx| {
        super::edit_picked(cx, |picked| {
            picked.agents.retain(|id| id != "bot-a");
            picked.routines = false;
        });
        super::run(cx);
    });
    draw(cx);
    assert_eq!(
        asked(&calls, "import.run"),
        vec![json!({
            "folder": "/tmp/Tjommie-copy",
            "agents": ["bot-c"],
            "history": true,
            "routines": false,
            "files": true
        })]
    );
    assert_eq!(text("import.result.title"), "Imported 2 agents");
    assert!(text("import.result.skipped").starts_with("1 "));
    assert!(text("import.result.todo.0").contains("Claude Code and Codex"));
    assert!(text("import.result.todo.1").contains("Scout"));
    assert!(text("import.result.todo.2").contains("2 routines"));
    assert!(text("import.result.todo.3").contains("Always ask"));
    click(cx, "import.done");
    assert!(node("import.result.title").is_none());
    assert!(matches!(stage(cx), Stage::Idle));
}

#[gpui::test]
fn progress_moves_the_bar_and_cancel_ends_the_run(cx: &mut TestAppContext) {
    let rpc = FakeRpc::new()
        .on::<method::ImportPreview>(|_| Ok(folder_preview(50 * GB)))
        .on::<method::ImportCancel>(|_| Ok(Empty {}));
    let release = rpc.hold::<method::ImportRun>();
    let (cx, calls) = settings(cx, None, rpc);
    pick_folder(cx);
    cx.update(|_, cx| super::run(cx));
    draw(cx);
    assert_eq!(text("import.progress"), "Importing… 0%");
    cx.update(|_, cx| {
        crate::ui::store::fake_event(
            cx,
            &Event::ImportProgress(ImportProgress {
                done_bytes: GB,
                total_bytes: 4 * GB,
            }),
        )
    });
    draw(cx);
    assert_eq!(text("import.progress"), "Importing… 25%");
    click(cx, "import.cancel");
    draw(cx);
    assert_eq!(asked(&calls, "import.cancel").len(), 1);
    assert_eq!(text("import.progress"), "Cancelling…");
    // The daemon ends the run with an error once cancelled; the fake has no answer for it.
    drop(release);
    draw(cx);
    assert!(matches!(stage(cx), Stage::Idle));
    assert_eq!(text("import.problem"), CANCELLED);
}

#[gpui::test]
fn cancel_while_reading_goes_back_and_drops_the_late_preview(cx: &mut TestAppContext) {
    let rpc = FakeRpc::new().on::<method::ImportPreview>(|_| Ok(folder_preview(50 * GB)));
    let release = rpc.hold::<method::ImportPreview>();
    let (cx, _) = settings(cx, None, rpc);
    pick_folder(cx);
    assert_eq!(text("import.reading"), "Reading the folder…");
    click(cx, "import.back");
    draw(cx);
    assert!(matches!(stage(cx), Stage::Idle));
    assert!(node("import.reading").is_none());
    drop(release);
    draw(cx);
    assert!(
        matches!(stage(cx), Stage::Idle),
        "the late preview is dropped"
    );
    assert!(node("import.preview.title").is_none());
}

#[gpui::test]
fn cancel_while_reading_on_the_first_run_returns_to_the_choice(cx: &mut TestAppContext) {
    let rpc = unchosen(FakeRpc::new()).on::<method::ImportPreview>(|_| Ok(folder_preview(50 * GB)));
    let release = rpc.hold::<method::ImportPreview>();
    let (cx, _) = first_run(cx, None, rpc);
    click(cx, "import.choice.folder");
    cx.simulate_path_prompt_response(|_| Some(vec![PathBuf::from("/tmp/Tjommie-copy")]));
    draw(cx);
    assert!(node("import.reading").is_some());
    click(cx, "import.back");
    draw(cx);
    drop(release);
    draw(cx);
    assert!(node("import.reading").is_none());
    assert!(node("import.choice.title").is_some());
}

#[test]
fn the_checklist_names_providers_folders_routines_and_autonomy() {
    let lines = checklist(&summary(), "this Mac");
    assert_eq!(lines.len(), 4);
    assert!(lines[0].contains("this Mac"));
    let quiet = ImportSummary {
        routines_paused: 0,
        needs_folder: vec![],
        needs_sign_in: vec![],
        ..summary()
    };
    assert_eq!(checklist(&quiet, "this PC").len(), 1);
    let one = ImportSummary {
        routines_paused: 1,
        ..quiet
    };
    assert!(checklist(&one, "this PC")[0].contains("the routine"));
}

#[test]
fn sizes_and_agent_lines_read_plainly() {
    assert!(size(3 * GB).ends_with("GB"));
    let line = agent_line(&agent("bot-a", "Scout", ImportAgentStatus::New));
    assert!(line.starts_with("Claude Code · sonnet · 12 messages"));
    assert!(line.ends_with("New"));
}

#[test]
fn the_space_needed_counts_only_what_this_run_copies() {
    let mut picked = super::Picked::new("/tmp/Tjommie-copy".to_owned(), folder_preview(50 * GB));
    assert_eq!(
        picked.needed(),
        6 * GB,
        "folders and shared files, not total_bytes"
    );
    picked.agents.push("bot-b".to_owned());
    assert_eq!(
        picked.needed(),
        6 * GB,
        "an agent already here copies nothing"
    );
    picked.agents.retain(|id| id != "bot-a");
    assert_eq!(picked.needed(), 3 * GB);
    picked.history = false;
    assert_eq!(picked.needed(), 2 * GB, "no history, no shared files");
    picked.files = false;
    assert_eq!(picked.needed(), 0);
}

#[test]
fn unknown_free_space_does_not_hold_the_import_back() {
    let mut preview = folder_preview(0);
    let picked = super::Picked::new("/tmp/Tjommie-copy".to_owned(), preview.clone());
    assert!(picked.short());
    preview.free_bytes = None;
    let picked = super::Picked::new("/tmp/Tjommie-copy".to_owned(), preview);
    assert!(!picked.short());
}
