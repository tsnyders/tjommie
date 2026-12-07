//! Projects (T5.3): `project-workspace.test.tsx`, `task-detail.test.tsx` and `task-diff.test.tsx` one for one, through
//! the store's fake. Sample data is invented.

use gpui::{IntoElement as _, TestAppContext};
use protocol::model::BotState;
use protocol::projects::{Project, ProjectTask, TaskDetail, TaskDiff};
use protocol::wire::method;
use serde_json::{Value, json};

use super::detail::diff_view;
use crate::model::testing::FakeRpc;
use crate::ui::shell::route::Route;
use crate::ui::testing::{
    app, bot, click, dialog_fits, dialog_fits_with_problem, draw, ids, node, state, text,
};

const STAMP: &str = "2026-11-03T00:00:00.000Z";

fn project_json(members: Value) -> Value {
    json!({
        "id": "project", "name": "UI team", "repositoryId": "repo", "roomId": null,
        "baseRef": "refs/heads/main", "targetRef": "refs/heads/phase4", "members": members, "checks": [],
        "state": "active", "revision": 7, "createdAt": STAMP, "updatedAt": STAMP
    })
}

fn project(members: Value) -> Project {
    serde_json::from_value(project_json(members)).unwrap()
}

fn task(index: usize, title: &str) -> ProjectTask {
    serde_json::from_value(json!({
        "id": format!("task-{index}"), "projectId": "project", "title": title, "instructions": "Review UI",
        "acceptance": [], "assigneeId": "dev", "reviewerId": "review", "testerId": "test", "state": "todo",
        "currentAttemptId": null, "revision": 1, "createdAt": STAMP, "updatedAt": STAMP
    }))
    .unwrap()
}

fn detail_of(task: &ProjectTask, evaluations: Value) -> TaskDetail {
    serde_json::from_value(json!({
        "task": serde_json::to_value(task).unwrap(), "attempts": [], "evaluations": evaluations, "integrations": []
    }))
    .unwrap()
}

/// The workspace's fake daemon: one team (`members`) with two tasks; `evaluations` for every task's detail.
fn rpc(members: Value, evaluations: Value) -> FakeRpc {
    let team = project(members);
    let tasks = vec![task(0, "First task"), task(1, "Second task")];
    let (listed, archived, updated) = (team.clone(), team.clone(), team.clone());
    let (all, read, saved) = (
        tasks.clone(),
        tasks.clone(),
        tasks.first().cloned().unwrap(),
    );
    FakeRpc::new()
        .on::<method::ProjectsList>(move |_| Ok(vec![listed.clone()]))
        .on::<method::ProjectsRepositories>(|_| Ok(vec![]))
        .on::<method::ProjectsHeads>(|_| {
            Ok(serde_json::from_value(
                json!({ "baseSha": "b".repeat(40), "targetSha": "c".repeat(40) }),
            )
            .unwrap())
        })
        .on::<method::TasksList>(move |_| Ok(all.clone()))
        .on::<method::TasksGet>(move |params| {
            let id = params["id"].as_str().unwrap_or_default();
            let task = read.iter().find(|task| task.id == id).cloned().unwrap();
            Ok(detail_of(&task, evaluations.clone()))
        })
        .on::<method::ProjectsArchive>(move |_| {
            let mut gone = archived.clone();
            gone.state = protocol::projects::ProjectState::Archived;
            Ok(gone)
        })
        .on::<method::ProjectsUpdate>(move |_| Ok(updated.clone()))
        .on::<method::TasksUpdate>(move |_| Ok(saved.clone()))
}

fn calls_of(calls: &[(&'static str, Value)], method: &str) -> Vec<Value> {
    calls
        .iter()
        .filter(|(name, _)| *name == method)
        .map(|(_, params)| params.clone())
        .collect()
}

fn people() -> Vec<protocol::model::Bot> {
    ["dev", "dev2", "review", "test"]
        .into_iter()
        .map(|id| bot(id, id, BotState::Idle))
        .collect()
}

/// `project-workspace.test.tsx`: "requires a separate confirmation to archive the selected team and preserves its
/// revision".
#[gpui::test]
fn archiving_a_team_asks_first_and_sends_its_revision(cx: &mut TestAppContext) {
    let members = json!([{ "botId": "dev", "roles": ["developer"] }]);
    let (cx, calls) = app(
        cx,
        Route::Projects,
        state(people(), vec![], vec![]),
        rpc(members, json!([])),
    );
    assert_eq!(text("screen.projects"), "Developer teams");
    click(cx, "projects.team.project");
    assert_eq!(text("projects.name"), "UI team");
    assert_eq!(text("projects.refs"), "refs/heads/main → refs/heads/phase4");
    click(cx, "projects.archive");
    assert!(calls_of(&calls.calls(), "projects.archive").is_empty());
    assert_eq!(text("dialog.title"), "Archive UI team?");
    click(cx, "dialog.cancel");
    assert!(calls_of(&calls.calls(), "projects.archive").is_empty());
    click(cx, "projects.archive");
    click(cx, "dialog.confirm");
    assert_eq!(
        calls_of(&calls.calls(), "projects.archive"),
        [json!({ "id": "project", "expectedRevision": 7 })]
    );
}

/// `project-workspace.test.tsx`: "brings a selected task into view and focus once, without stealing focus on
/// background refresh".
#[gpui::test]
fn a_chosen_task_takes_the_focus_once_and_a_refresh_leaves_it(cx: &mut TestAppContext) {
    let members = json!([{ "botId": "dev", "roles": ["developer"] }]);
    let (cx, calls) = app(
        cx,
        Route::Projects,
        state(people(), vec![], vec![]),
        rpc(members, json!([])),
    );
    click(cx, "projects.team.project");
    assert_eq!(
        ids("projects.task."),
        ["projects.task.task-0", "projects.task.task-1"]
    );
    click(cx, "projects.task.task-1");
    draw(cx);
    assert_eq!(text("projects.detail"), "Task: Second task");
    assert!(
        node("projects.detail").unwrap().focused,
        "the detail has the focus"
    );
    // The focus moves on; a background refresh doesn't take it back.
    cx.simulate_keystrokes("shift-tab");
    draw(cx);
    assert!(!node("projects.detail").unwrap().focused);
    let reads = calls_of(&calls.calls(), "tasks.get").len();
    cx.update(|_, cx| {
        crate::ui::store::fake_event(cx, &protocol::Event::ProjectUpdated(project(json!([]))))
    });
    draw(cx);
    draw(cx);
    assert!(
        calls_of(&calls.calls(), "tasks.get").len() > reads,
        "a project event read it again"
    );
    assert!(
        !node("projects.detail").unwrap().focused,
        "and left the focus where it was"
    );
    // Choosing it again brings it again.
    click(cx, "projects.task.task-1");
    draw(cx);
    assert!(node("projects.detail").unwrap().focused);
}

/// `project-workspace.test.tsx`: "uses the existing role switches without changing repository identity or starting
/// work when saving a team".
#[gpui::test]
fn editing_a_team_keeps_its_repository_and_saves_only_on_save(cx: &mut TestAppContext) {
    let members = json!([{ "botId": "dev", "roles": ["developer"] }]);
    let bots = vec![bot("dev", "Developer", BotState::Idle)];
    let (cx, calls) = app(
        cx,
        Route::Projects,
        state(bots, vec![], vec![]),
        rpc(members, json!([])),
    );
    click(cx, "projects.team.project");
    click(cx, "projects.edit");
    assert_eq!(text("dialog.title"), "Edit project team");
    // The repository can't change once the team exists.
    click(cx, "project_form.repository");
    assert!(
        ids("project_form.repository.")
            .iter()
            .all(|id| id.ends_with(".value") || id.ends_with(".menu")),
        "no repositories to choose"
    );
    assert!(node("project_form.role.dev.developer").unwrap().toggled);
    click(cx, "project_form.role.dev.tester");
    assert!(node("project_form.role.dev.tester").unwrap().toggled);
    assert!(calls_of(&calls.calls(), "projects.update").is_empty());
    click(cx, "project_form.save");
    assert_eq!(
        calls_of(&calls.calls(), "projects.update"),
        [json!({
            "id": "project", "expectedRevision": 7,
            "patch": {
                "name": "UI team", "baseRef": "refs/heads/main", "targetRef": "refs/heads/phase4",
                "members": [{ "botId": "dev", "roles": ["developer", "tester"], "instructions": "" }], "checks": []
            }
        })]
    );
    assert!(
        node("project_form.save").is_none(),
        "saved: the editor closed"
    );
    assert!(
        calls_of(&calls.calls(), "tasks.start").is_empty(),
        "saving starts no work"
    );
}

/// `project-workspace.test.tsx`: "keeps task pickers limited to assigned roles and submits the selected developer
/// with the original revision".
#[gpui::test]
fn task_pickers_offer_the_role_holders_and_save_with_the_revision(cx: &mut TestAppContext) {
    let members = json!([
        { "botId": "dev", "roles": ["developer"] }, { "botId": "dev2", "roles": ["developer"] },
        { "botId": "review", "roles": ["reviewer"] }, { "botId": "test", "roles": ["tester"] }
    ]);
    let (cx, calls) = app(
        cx,
        Route::Projects,
        state(people(), vec![], vec![]),
        rpc(members, json!([])),
    );
    click(cx, "projects.team.project");
    click(cx, "projects.task.task-0");
    click(cx, "projects.detail.edit");
    assert_eq!(text("dialog.title"), "Edit task");
    assert_eq!(text("task_form.developer.value"), "dev");
    click(cx, "task_form.developer");
    let offered: Vec<String> = ids("task_form.developer.")
        .into_iter()
        .filter(|id| !id.ends_with(".value") && !id.ends_with(".menu"))
        .collect();
    assert_eq!(
        offered,
        [
            "task_form.developer.none",
            "task_form.developer.dev",
            "task_form.developer.dev2"
        ],
        "only developers"
    );
    click(cx, "task_form.developer.dev2");
    assert!(calls_of(&calls.calls(), "tasks.update").is_empty());
    click(cx, "task_form.save");
    assert_eq!(
        calls_of(&calls.calls(), "tasks.update"),
        [json!({
            "id": "task-0", "expectedRevision": 1,
            "patch": {
                "title": "First task", "instructions": "Review UI", "acceptance": [], "assigneeId": "dev2",
                "reviewerId": "review", "testerId": "test"
            }
        })]
    );
}

/// `task-detail.test.tsx`: "shows the exact supplied coverage manifest and explains paid enforcement acceptance".
#[gpui::test]
fn a_review_shows_its_coverage_manifest_or_says_it_has_none(cx: &mut TestAppContext) {
    let source = "a".repeat(40);
    let evaluation = |coverage: Value| {
        json!([{
            "id": "e", "attemptId": "a", "revision": 1, "projectRevision": 1, "sourceSha": source, "kind": "review",
            "botId": "reviewer", "worktreePath": null, "state": "passed", "reason": null, "findings": [], "checks": [],
            "createdAt": STAMP, "updatedAt": STAMP, "reviewCoverage": coverage
        }])
    };
    let coverage = json!({
        "sourceSha": source, "snapshotSha256": "b".repeat(64), "diffSha256": "c".repeat(64), "complete": true,
        "files": [{ "path": "source.ts", "bytes": 10, "sha256": "d".repeat(64) }]
    });
    let members = json!([{ "botId": "dev", "roles": ["developer"] }]);
    let (cx, _) = app(
        cx,
        Route::Projects,
        state(people(), vec![], vec![]),
        rpc(members, evaluation(coverage)),
    );
    click(cx, "projects.team.project");
    click(cx, "projects.task.task-0");
    assert_eq!(
        text("projects.open.coverage.e"),
        "Complete snapshot supplied · 1 files"
    );
    click(cx, "projects.open.coverage.e");
    assert!(text("projects.coverage.file.0").contains("source.ts"));
    assert!(text("projects.coverage.snapshot").contains(&"b".repeat(64)));
    assert!(text("projects.detail.allowance").contains("first review verifies"));
    assert!(node("projects.evaluation.e.coverage").is_none());
}

#[gpui::test]
fn a_review_without_coverage_says_so(cx: &mut TestAppContext) {
    let evaluation = json!([{
        "id": "e", "attemptId": "a", "revision": 1, "projectRevision": 1, "sourceSha": "a".repeat(40),
        "kind": "review", "botId": "reviewer", "worktreePath": null, "state": "passed", "reason": null,
        "findings": [], "checks": [], "createdAt": STAMP, "updatedAt": STAMP, "reviewCoverage": null
    }]);
    let members = json!([{ "botId": "dev", "roles": ["developer"] }]);
    let (cx, _) = app(
        cx,
        Route::Projects,
        state(people(), vec![], vec![]),
        rpc(members, evaluation),
    );
    click(cx, "projects.team.project");
    click(cx, "projects.task.task-0");
    assert_eq!(
        text("projects.evaluation.e.coverage"),
        "Complete source coverage is unavailable for this result."
    );
    assert!(node("projects.open.coverage.e").is_none());
}

/// `task-diff.test.tsx`: "renders source as text and exposes dirty/truncated limitations accessibly".
#[gpui::test]
fn the_diff_shows_as_text_with_its_limits(cx: &mut TestAppContext) {
    let diff: TaskDiff = serde_json::from_value(json!({
        "attemptId": "a", "revision": 1, "sourceSha": "a".repeat(40), "baseSha": "b".repeat(40),
        "text": "<script>bad()</script>", "truncated": true, "dirty": true
    }))
    .unwrap();
    let cx = crate::ui::primitives::test_window(cx, move |_, cx| {
        diff_view(Some(&diff), cx).into_any_element()
    });
    draw(cx);
    assert_eq!(text("projects.diff.text"), "Committed diff");
    assert_eq!(text("projects.diff.text.body"), "<script>bad()</script>");
    assert!(text("projects.diff.dirty").contains("outside this commit"));
    assert!(text("projects.diff.truncated").contains("cannot claim complete coverage"));
}

#[gpui::test]
fn offline_projects_say_how_to_see_them(cx: &mut TestAppContext) {
    let offline = crate::model::state::AppState {
        connection: crate::model::state::Connection::Connecting,
        ..state(people(), vec![], vec![])
    };
    let (_, calls) = app(cx, Route::Projects, offline, FakeRpc::new());
    assert_eq!(
        text("projects.offline"),
        "Connect to the host PC to view and run project work."
    );
    assert!(
        calls_of(&calls.calls(), "projects.list").is_empty(),
        "nothing is asked meanwhile"
    );
}

/// M5 review M4: another PC starts Projects afresh (the TypeScript's `key={host}`): the last PC's team and task aren't
/// chosen there, and nothing of theirs is asked for.
#[gpui::test]
fn another_pc_starts_projects_with_nothing_chosen(cx: &mut TestAppContext) {
    let members = json!([{ "botId": "dev", "roles": ["developer"] }]);
    let (cx, calls) = app(
        cx,
        Route::Projects,
        state(people(), vec![], vec![]),
        rpc(members, json!([])),
    );
    click(cx, "projects.team.project");
    click(cx, "projects.task.task-1");
    draw(cx);
    assert_eq!(text("projects.detail"), "Task: Second task");
    let before = calls.calls().len();
    cx.update(|_, cx| {
        crate::ui::store::update(cx, |state| {
            state.host = Some("pc-2".into());
            true
        })
    });
    draw(cx);
    assert!(
        node("projects.detail").is_none(),
        "no task chosen on the other PC"
    );
    assert!(
        node("projects.name").is_none(),
        "no team chosen on the other PC"
    );
    let after = calls.calls().split_off(before);
    assert!(
        !calls_of(&after, "projects.list").is_empty(),
        "the other PC's teams are read"
    );
    for method in ["tasks.list", "tasks.get", "projects.heads"] {
        assert!(
            calls_of(&after, method).is_empty(),
            "the last PC's {method} asked of the other: {after:?}"
        );
    }
}

/// A narrow window (360 × 600, the window's minimum): the sidebar is the compact navigation, the Projects header wraps
/// with New project on screen, and the navigation still works from the keyboard (`app-shell.tsx` and `page.tsx` under
/// `sm`).
#[gpui::test]
fn a_narrow_window_has_compact_navigation_and_projects_fits(cx: &mut TestAppContext) {
    use gpui::{px, size};
    let members = json!([{ "botId": "dev", "roles": ["developer"] }]);
    let (cx, _) = app(
        cx,
        Route::Projects,
        state(people(), vec![], vec![]),
        rpc(members, json!([])),
    );
    assert!(node("sidebar.wordmark").is_some(), "wide: the full sidebar");
    cx.simulate_resize(size(px(360.), px(600.)));
    draw(cx);
    assert!(
        node("sidebar.compact").is_some(),
        "narrow: the compact navigation"
    );
    assert!(node("sidebar.wordmark").is_none() && node("sidebar.view_all").is_none());
    // M7 review m1: switching PCs stays at hand, at the rail's foot.
    let host = node("sidebar.host").expect("the host button at the rail's foot");
    let rail = node("sidebar.compact").expect("the rail").bounds;
    assert!(
        host.bounds.x + host.bounds.width <= rail.x + rail.width && host.bounds.width <= 48.,
        "a face in the rail: {:?}",
        host.bounds
    );
    let new = node("projects.new").expect("New project");
    assert!(
        new.bounds.x >= 0. && new.bounds.x + new.bounds.width <= 360.,
        "New project is on screen: {:?}",
        new.bounds
    );
    let title = node("screen.projects").expect("the title");
    assert!(
        title.bounds.width >= 200.,
        "the title has a line of its own, not a word per line: {:?}",
        title.bounds
    );
    assert!(
        new.bounds.y < title.bounds.y,
        "New project above the title, as `page.tsx` put it"
    );
    let rooms = node("sidebar.nav.rooms").expect("the Rooms link");
    assert!(
        rooms.bounds.width <= 48.,
        "an icon link: {:?}",
        rooms.bounds
    );
    // The keys still go: Enter on a focused section opens it.
    cx.update(|window, cx| {
        assert!(crate::ui::primitives::focus_by_id(
            "sidebar.nav.rooms",
            window,
            cx
        ));
    });
    cx.simulate_keystrokes("enter");
    draw(cx);
    assert_eq!(
        cx.update(|_, cx| crate::ui::shell::route::current(cx)),
        Route::Rooms
    );
    // The host button's menu opens by Enter, as the full sidebar's does.
    cx.update(|window, cx| {
        assert!(crate::ui::primitives::focus_by_id(
            "sidebar.host",
            window,
            cx
        ));
    });
    cx.simulate_keystrokes("enter");
    draw(cx);
    assert!(
        node("host.connect").is_some(),
        "its menu offers the other PCs"
    );
    cx.simulate_keystrokes("escape");
    draw(cx);
    // Wide again: the full sidebar comes back.
    cx.simulate_resize(size(px(1000.), px(700.)));
    draw(cx);
    assert!(node("sidebar.wordmark").is_some());
}

/// The dialog fit (every dialog's check): New project team, Edit project team, New task, Edit task and Archive, at
/// 1000 x 600 and at 360 x 600.
#[gpui::test]
fn dialog_fits_every_projects_dialog(cx: &mut TestAppContext) {
    let members = json!([{ "botId": "dev", "roles": ["developer"] }]);
    let refusing = rpc(members, json!([])).on::<method::ProjectsUpdate>(|_| {
        Err(client::RpcError::Daemon {
            code: protocol::ErrorCode::Internal,
            message: "The host is busy.".into(),
        })
    });
    let (cx, _) = app(
        cx,
        Route::Projects,
        state(people(), vec![], vec![]),
        refusing,
    );
    let team = ["project_form.cancel", "project_form.save"];
    let task = ["task_form.cancel", "task_form.save"];
    click(cx, "projects.new");
    assert_eq!(text("dialog.title"), "New project");
    dialog_fits(cx, &["project_setup.cancel", "project_setup.continue"]);
    click(cx, "project_setup.cancel");
    click(cx, "projects.team.project");
    click(cx, "projects.edit");
    dialog_fits(cx, &team);
    click(cx, "project_form.save");
    dialog_fits_with_problem(cx, "project_form.problem", &team);
    click(cx, "project_form.cancel");
    click(cx, "projects.new_task");
    assert_eq!(text("dialog.title"), "New task");
    dialog_fits(cx, &task);
    click(cx, "task_form.cancel");
    click(cx, "projects.task.task-0");
    click(cx, "projects.detail.edit");
    assert_eq!(text("dialog.title"), "Edit task");
    dialog_fits(cx, &task);
    click(cx, "task_form.cancel");
    click(cx, "projects.archive");
    dialog_fits(cx, &["dialog.cancel", "dialog.confirm"]);
}

fn cowork_view(enabled: bool) -> protocol::cowork::CoworkView {
    let settings = json!({ "enabled": enabled, "name": "Robin", "remote": "origin", "id": "me" });
    serde_json::from_value(json!({
        "projectId": "project", "settings": settings,
        "me": { "name": "Robin", "branches": [], "work": [
            { "task": "Login page", "branch": "tjommie/a", "base": "main", "files": ["src/login.rs", "src/own.rs"] }
        ] },
        "friends": [
            { "id": "sam", "name": "Sam", "state": "friend", "updatedAt": STAMP, "idle": false,
              "work": [], "branches": [{ "name": "feat/login", "files": ["src/login.rs"] }],
              "overlap": ["src/login.rs"] },
            { "id": "alex", "name": "Alex", "state": "pending", "updatedAt": STAMP, "idle": false,
              "work": [], "branches": [], "overlap": [] }
        ],
        "lastSyncAt": STAMP, "problem": "offline"
    }))
    .unwrap()
}

fn cowork_rpc(enabled: bool) -> FakeRpc {
    rpc(json!([]), json!([]))
        .on::<method::CoworkGet>(move |_| Ok(cowork_view(enabled)))
        .on::<method::CoworkSync>(|_| Ok(cowork_view(true)))
        .on::<method::CoworkSetFriend>(|_| Ok(cowork_view(true)))
        .on::<method::CoworkConfigure>(|params| {
            Ok(cowork_view(params["enabled"].as_bool().unwrap()))
        })
}

/// `cowork-card.test.tsx`: the overlap, the friends and the card's actions, on a device paired with the PC.
#[gpui::test]
fn cowork_shows_friends_and_acts_on_the_paired_pc(cx: &mut TestAppContext) {
    let (cx, calls) = app(
        cx,
        Route::Projects,
        state(people(), vec![], vec![]),
        cowork_rpc(true),
    );
    cx.update(|_, cx| {
        crate::ui::store::update(cx, |state| {
            state.host = Some("pc-3".into());
            true
        })
    });
    draw(cx);
    click(cx, "projects.team.project");
    draw(cx);
    assert!(text("cowork.state").starts_with("As Robin · synced"));
    assert_eq!(text("cowork.problem"), "Couldn't sync: offline");
    assert!(text("cowork.overlap.sam").contains("both changing src/login.rs."));
    assert_eq!(text("cowork.me.work.0.file.0"), "src/login.rs, both of you");
    assert_eq!(text("cowork.me.work.0.file.1"), "src/own.rs");
    assert_eq!(
        text("cowork.friend.sam.branch.0"),
        "GitHub feat/login · 1 file"
    );
    assert_eq!(text("cowork.asks.alex"), "Add Alex as a friend?");
    click(cx, "cowork.friend.alex.add");
    click(cx, "cowork.friend.sam.remove");
    click(cx, "cowork.sync");
    assert_eq!(
        calls_of(&calls.calls(), "cowork.setFriend"),
        [
            json!({ "projectId": "project", "friendId": "alex", "state": "friend" }),
            json!({ "projectId": "project", "friendId": "sam", "state": "removed" })
        ]
    );
    assert_eq!(
        calls_of(&calls.calls(), "cowork.sync"),
        [json!({ "projectId": "project" })]
    );
    // The PC's own syncs arrive as the project's event.
    let reads = calls_of(&calls.calls(), "cowork.get").len();
    cx.update(|_, cx| {
        crate::ui::store::fake_event(cx, &protocol::Event::ProjectUpdated(project(json!([]))))
    });
    draw(cx);
    assert!(calls_of(&calls.calls(), "cowork.get").len() > reads);
    click(cx, "cowork.off");
    assert_eq!(
        calls_of(&calls.calls(), "cowork.configure"),
        [json!({ "projectId": "project", "enabled": false, "name": "Robin", "remote": "origin" })]
    );
}

#[gpui::test]
fn cowork_says_what_it_shares_before_it_turns_on(cx: &mut TestAppContext) {
    let (cx, calls) = app(
        cx,
        Route::Projects,
        state(people(), vec![], vec![]),
        cowork_rpc(false),
    );
    click(cx, "projects.team.project");
    draw(cx);
    assert!(node("cowork.me").is_none());
    click(cx, "cowork.on");
    draw(cx);
    assert!(text("cowork_form.notice").contains("pushed to origin"));
    assert!(calls_of(&calls.calls(), "cowork.configure").is_empty());
    click(cx, "cowork_form.save");
    draw(cx);
    assert_eq!(
        calls_of(&calls.calls(), "cowork.configure"),
        [json!({ "projectId": "project", "enabled": true, "name": "Robin", "remote": "origin" })]
    );
    assert!(
        node("cowork_form.notice").is_none(),
        "saving closed the form"
    );
    assert!(node("cowork.sync").is_some());
}

/// A PC from before CoWork answers `unknown_method`; the team's page still works.
#[gpui::test]
fn cowork_on_an_older_pc_asks_for_an_update(cx: &mut TestAppContext) {
    let (cx, _) = app(
        cx,
        Route::Projects,
        state(people(), vec![], vec![]),
        rpc(json!([]), json!([])),
    );
    click(cx, "projects.team.project");
    draw(cx);
    assert_eq!(
        text("cowork.state"),
        "Update Tjommie on that PC to use CoWork."
    );
    assert!(node("cowork.on").is_none());
    assert!(node("projects.task.task-0").is_some());
}

fn github_rpc(signed_in: bool) -> FakeRpc {
    let repos = json!([
        { "fullName": "sam/harbour", "private": true, "description": "Shipping schedules", "updatedAt": STAMP },
        { "fullName": "sam/notes", "private": false, "description": null, "updatedAt": STAMP }
    ]);
    let registered = json!({ "id": "repo-gh", "name": "harbour", "createdAt": STAMP });
    let signed = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(signed_in));
    let (listing, finishing) = (signed.clone(), signed.clone());
    rpc(json!([]), json!([]))
        .on::<method::GithubAccounts>(move |_| {
            Ok(if listing.load(std::sync::atomic::Ordering::SeqCst) {
                serde_json::from_value(json!([{ "login": "sam" }])).unwrap()
            } else {
                vec![]
            })
        })
        .on::<method::GithubSignIn>(|_| {
            Ok(serde_json::from_value(json!({
                "id": "a".repeat(32), "code": "AB12-CD34", "url": "https://github.com/login/device"
            }))
            .unwrap())
        })
        .on::<method::GithubSignInStatus>(move |_| {
            finishing.store(true, std::sync::atomic::Ordering::SeqCst);
            Ok(
                serde_json::from_value(json!({ "state": "done", "login": "sam", "message": null }))
                    .unwrap(),
            )
        })
        .on::<method::GithubRepos>(move |_| Ok(serde_json::from_value(repos.clone()).unwrap()))
        .on::<method::GithubClone>(move |_| Ok(serde_json::from_value(registered.clone()).unwrap()))
}

/// A new team signs in to GitHub on the host: the code shows until GitHub says it's done, then the account's
/// repositories list.
#[gpui::test]
fn a_new_team_signs_in_to_github_and_lists_the_accounts_repositories(cx: &mut TestAppContext) {
    let (cx, calls) = app(
        cx,
        Route::Projects,
        state(people(), vec![], vec![]),
        github_rpc(false),
    );
    click(cx, "projects.new");
    draw(cx);
    assert_eq!(text("project_form.github.sign_in"), "Sign in to GitHub");
    click(cx, "project_form.github.sign_in");
    draw(cx);
    assert!(text("project_form.github.code").contains("AB12-CD34"));
    assert_eq!(calls_of(&calls.calls(), "github.signIn").len(), 1);
    cx.executor()
        .advance_clock(std::time::Duration::from_secs(3));
    draw(cx);
    draw(cx);
    assert!(node("project_form.github.code").is_none(), "signed in");
    assert!(node("project_form.github.repo.sam/harbour").is_some());
    assert_eq!(
        calls_of(&calls.calls(), "github.repos"),
        [json!({ "login": "sam" })]
    );
}

/// Cloning a repository registers it on the host and chooses it for the team, named after it; the search narrows the
/// list.
#[gpui::test]
fn cloning_a_github_repository_chooses_it_for_the_new_team(cx: &mut TestAppContext) {
    let (cx, calls) = app(
        cx,
        Route::Projects,
        state(people(), vec![], vec![]),
        github_rpc(true),
    );
    click(cx, "projects.new");
    draw(cx);
    draw(cx);
    assert_eq!(ids("project_form.github.repo.").len(), 2);
    click(cx, "project_form.github.search");
    cx.simulate_input("harb");
    draw(cx);
    assert_eq!(
        ids("project_form.github.repo."),
        ["project_form.github.repo.sam/harbour"]
    );
    click(cx, "project_form.github.clone.sam/harbour");
    draw(cx);
    draw(cx);
    assert_eq!(
        calls_of(&calls.calls(), "github.clone"),
        [json!({ "login": "sam", "repo": "sam/harbour" })]
    );
    assert!(
        node("project_setup.repo.repo-gh").is_some(),
        "the clone joins the project's repositories"
    );
}

/// An agent made from the team's form gets the provider's default model and joins the team as a developer.
#[gpui::test]
fn a_new_teams_form_makes_an_agent_that_joins_as_a_developer(cx: &mut TestAppContext) {
    let made = serde_json::to_value(bot("forge", "Forge", BotState::Idle)).unwrap();
    let rpc = github_rpc(true)
        .on::<method::ModelsList>(|_| {
            Ok(serde_json::from_value(json!([
                { "id": "haiku", "label": "Haiku", "isDefault": false },
                { "id": "sonnet", "label": "Sonnet", "isDefault": true }
            ]))
            .unwrap())
        })
        .on::<method::BotsCreate>(move |_| Ok(serde_json::from_value(made.clone()).unwrap()));
    let (cx, calls) = app(cx, Route::Projects, state(people(), vec![], vec![]), rpc);
    click(cx, "projects.team.project");
    click(cx, "projects.edit");
    draw(cx);
    click(cx, "project_form.agent.claude");
    draw(cx);
    assert!(
        calls_of(&calls.calls(), "bots.create").is_empty(),
        "no name, no agent"
    );
    assert!(node("project_form.agent.problem").is_some());
    click(cx, "project_form.agent.name");
    cx.simulate_input("Forge");
    click(cx, "project_form.agent.claude");
    draw(cx);
    draw(cx);
    let created = calls_of(&calls.calls(), "bots.create");
    assert_eq!(created.len(), 1);
    assert_eq!(created[0]["name"], "Forge");
    assert_eq!(created[0]["provider"], "claude");
    assert_eq!(created[0]["model"], "sonnet");
    cx.update(|_, cx| {
        crate::ui::store::fake_event(
            cx,
            &protocol::Event::BotUpdated(bot("forge", "Forge", BotState::Idle)),
        )
    });
    draw(cx);
    assert!(node("project_form.role.forge.developer").unwrap().toggled);
}

// ---- New project: the setup steps (agent-led projects, stage 1) ----

fn account_info(id: &str, provider: &str, label: &str) -> Value {
    json!({
        "id": id, "provider": provider, "label": label, "kind": "subscription",
        "isDefault": false, "isFallback": false, "spendingCapUsd": null,
        "createdAt": STAMP, "hasCredential": false, "setup": null, "limits": [], "signIn": null,
        "spending": { "knownUsd": 0, "unknownRows": 0, "capUsd": null, "blocked": false }
    })
}

/// GitHub as `github_rpc`, each clone its own repository; two Claude accounts and a Codex one; agents made as asked.
fn setup_rpc() -> FakeRpc {
    github_rpc(true)
        .on::<method::GithubClone>(|params| {
            let name = params["repo"]
                .as_str()
                .unwrap()
                .trim_start_matches("sam/")
                .to_owned();
            Ok(serde_json::from_value(
                json!({ "id": format!("repo-{name}"), "name": name, "createdAt": STAMP }),
            )
            .unwrap())
        })
        .on::<method::AccountsList>(|_| {
            Ok(serde_json::from_value(json!([
                account_info("claude-home", "claude", "Claude (Home)"),
                account_info("claude-work", "claude", "Claude (Work)"),
                account_info("codex-work", "codex", "Codex (Work)")
            ]))
            .unwrap())
        })
        .on::<method::ModelsList>(|_| {
            Ok(serde_json::from_value(
                json!([{ "id": "sonnet", "label": "Sonnet", "isDefault": true }]),
            )
            .unwrap())
        })
        .on::<method::BotsCreate>(|params| {
            let mut made = bot("forge", "Forge", BotState::Idle);
            made.account_id = Some(params["accountId"].as_str().map(str::to_owned));
            Ok(made)
        })
        .on::<method::ProjectsCreateGuided>(|_| Ok(project(json!([]))))
}

fn step(cx: &mut gpui::VisualTestContext) -> String {
    draw(cx);
    text("project_setup.step")
}

fn forge_arrives(cx: &mut gpui::VisualTestContext) {
    cx.update(|_, cx| {
        crate::ui::store::fake_event(
            cx,
            &protocol::Event::BotUpdated(bot("forge", "Forge", BotState::Idle)),
        )
    });
    draw(cx);
}

/// The whole path: two clones (the first is main), one account, a new lead, Create.
#[gpui::test]
fn setup_walks_four_steps_and_creates_a_guided_project(cx: &mut TestAppContext) {
    let (cx, calls) = app(
        cx,
        Route::Projects,
        state(people(), vec![], vec![]),
        setup_rpc(),
    );
    click(cx, "projects.new");
    assert_eq!(step(cx), "1 of 4 · Repositories");
    click(cx, "project_form.github.clone.sam/harbour");
    draw(cx);
    click(cx, "project_form.github.clone.sam/notes");
    draw(cx);
    assert_eq!(
        ids("project_setup.repo.")
            .iter()
            .filter(|id| id.matches('.').count() == 2)
            .count(),
        2
    );
    click(cx, "project_setup.continue");
    assert_eq!(step(cx), "2 of 4 · Subscriptions");
    click(cx, "project_setup.account.claude-work");
    click(cx, "project_setup.continue");
    assert_eq!(step(cx), "3 of 4 · Lead agent");
    click(cx, "project_setup.agent.name");
    cx.simulate_input("Forge");
    click(cx, "project_setup.agent.claude");
    draw(cx);
    forge_arrives(cx);
    assert!(
        node("project_setup.lead.forge").unwrap().toggled,
        "the first agent made is the lead"
    );
    click(cx, "project_setup.continue");
    assert_eq!(step(cx), "4 of 4 · Start");
    assert_eq!(text("project_setup.summary.lead"), "Lead: Forge");
    click(cx, "project_setup.create");
    draw(cx);
    let created = calls_of(&calls.calls(), "projects.createGuided");
    assert_eq!(created.len(), 1);
    let guided = &created[0];
    assert_eq!(guided["input"]["name"], "harbour");
    assert_eq!(guided["input"]["repositoryId"], "repo-harbour");
    assert_eq!(guided["input"]["baseRef"], "refs/heads/main");
    assert_eq!(
        guided["input"]["members"],
        json!([{ "botId": "forge", "roles": ["lead"], "instructions": "" }])
    );
    assert_eq!(
        guided["repositories"],
        json!([{ "repositoryId": "repo-notes", "baseRef": "refs/heads/main", "targetRef": "refs/heads/main", "checks": [] }])
    );
    assert_eq!(guided["accountIds"], json!(["claude-work"]));
    assert_eq!(guided["leadMayCreate"], json!(false));
}

#[gpui::test]
fn continue_waits_for_each_step(cx: &mut TestAppContext) {
    let (cx, calls) = app(
        cx,
        Route::Projects,
        state(people(), vec![], vec![]),
        setup_rpc(),
    );
    click(cx, "projects.new");
    draw(cx);
    assert!(
        !node("project_setup.continue").unwrap().enabled,
        "no repository yet"
    );
    click(cx, "project_form.github.clone.sam/harbour");
    draw(cx);
    assert!(node("project_setup.continue").unwrap().enabled);
    click(cx, "project_setup.continue");
    draw(cx);
    assert!(
        !node("project_setup.continue").unwrap().enabled,
        "no account yet"
    );
    click(cx, "project_setup.account.codex-work");
    click(cx, "project_setup.continue");
    draw(cx);
    assert!(
        !node("project_setup.continue").unwrap().enabled,
        "no lead yet"
    );
    click(cx, "project_setup.lead.dev");
    draw(cx);
    assert!(node("project_setup.continue").unwrap().enabled);
    click(cx, "project_setup.back");
    assert_eq!(step(cx), "2 of 4 · Subscriptions");
    assert!(calls_of(&calls.calls(), "projects.createGuided").is_empty());
}

/// A new agent uses a chosen account of its provider, never one left out.
#[gpui::test]
fn the_new_agent_uses_a_chosen_account(cx: &mut TestAppContext) {
    let (cx, calls) = app(
        cx,
        Route::Projects,
        state(people(), vec![], vec![]),
        setup_rpc(),
    );
    click(cx, "projects.new");
    draw(cx);
    click(cx, "project_form.github.clone.sam/harbour");
    draw(cx);
    click(cx, "project_setup.continue");
    draw(cx);
    click(cx, "project_setup.account.claude-work");
    click(cx, "project_setup.continue");
    draw(cx);
    assert!(
        node("project_setup.agent.codex").is_none(),
        "no Codex account chosen, no Codex agent"
    );
    click(cx, "project_setup.agent.name");
    cx.simulate_input("Forge");
    click(cx, "project_setup.agent.claude");
    draw(cx);
    let made = calls_of(&calls.calls(), "bots.create");
    assert_eq!(made.len(), 1);
    assert_eq!(made[0]["accountId"], "claude-work");
    assert_eq!(made[0]["provider"], "claude");
}

// ---- the team page's Setup card, account moves and a task's repository (stage 1, task 6) ----

fn card_setup(extra: bool) -> Value {
    json!({
        "projectId": "project",
        "repositories": if extra {
            json!([{ "repositoryId": "repo-api", "baseRef": "refs/heads/trunk", "targetRef": "refs/heads/trunk", "checks": [] }])
        } else {
            json!([])
        },
        "accountIds": ["claude-home", "claude-work", "codex-work"],
        "leadRequired": true,
        "leadMayCreate": false,
    })
}

fn card_rpc(members: Value, extra: bool) -> FakeRpc {
    let read = card_setup(extra);
    let made = task(5, "New task");
    rpc(members, json!([]))
        .on::<method::ProjectsRepositories>(|_| {
            Ok(serde_json::from_value(json!([
                { "id": "repo", "name": "ui", "createdAt": STAMP },
                { "id": "repo-api", "name": "api", "createdAt": STAMP }
            ]))
            .unwrap())
        })
        .on::<method::ProjectsSetup>(move |_| Ok(serde_json::from_value(read.clone()).unwrap()))
        .on::<method::ProjectsSetSetup>(|params| {
            let mut saved = params.clone();
            saved["leadRequired"] = json!(true);
            Ok(serde_json::from_value(saved).unwrap())
        })
        .on::<method::AccountsList>(|_| {
            Ok(serde_json::from_value(json!([
                account_info("claude-home", "claude", "Claude (Home)"),
                account_info("claude-work", "claude", "Claude (Work)"),
                account_info("codex-work", "codex", "Codex (Work)")
            ]))
            .unwrap())
        })
        .on::<method::BotsUpdate>(|params| {
            Ok(bot(params["id"].as_str().unwrap(), "Agent", BotState::Idle))
        })
        .on::<method::TasksCreate>(move |_| Ok(made.clone()))
        .on::<method::TasksRepository>(|params| {
            Ok(
                serde_json::from_value(json!({ "taskId": params["id"], "repositoryId": null }))
                    .unwrap(),
            )
        })
        .on::<method::TasksSetRepository>(|params| {
            Ok(serde_json::from_value(params.clone()).unwrap())
        })
}

#[gpui::test]
fn the_setup_card_lists_repositories_and_accounts(cx: &mut TestAppContext) {
    let members = json!([{ "botId": "dev", "roles": ["lead", "developer"] }]);
    let (cx, calls) = app(
        cx,
        Route::Projects,
        state(people(), vec![], vec![]),
        card_rpc(members, true),
    );
    click(cx, "projects.team.project");
    draw(cx);
    draw(cx);
    assert!(text("project_setup_card.repo.repo-api").contains("api"));
    assert!(
        node("project_setup_card.account.claude-work")
            .unwrap()
            .toggled
    );
    assert!(!node("project_setup_card.lead_may_create").unwrap().toggled);
    click(cx, "project_setup_card.lead_may_create");
    draw(cx);
    let saved = calls_of(&calls.calls(), "projects.setSetup");
    assert_eq!(saved.len(), 1);
    assert_eq!(saved[0]["leadMayCreate"], json!(true));
    assert_eq!(
        saved[0]["accountIds"],
        json!(["claude-home", "claude-work", "codex-work"])
    );
    assert_eq!(saved[0]["repositories"][0]["repositoryId"], "repo-api");
}

/// A PC from before project setup answers `unknown_method`; the team page still works.
#[gpui::test]
fn the_setup_card_on_an_older_pc_asks_for_an_update(cx: &mut TestAppContext) {
    let (cx, _) = app(
        cx,
        Route::Projects,
        state(people(), vec![], vec![]),
        rpc(json!([]), json!([])),
    );
    click(cx, "projects.team.project");
    draw(cx);
    assert_eq!(
        text("project_setup_card.state"),
        "Update Tjommie on that PC to use project setup."
    );
    assert!(node("projects.task.task-0").is_some());
}

#[gpui::test]
fn moving_agents_repins_each_member_of_that_provider(cx: &mut TestAppContext) {
    let members = json!([
        { "botId": "dev", "roles": ["lead", "developer"] }, { "botId": "dev2", "roles": ["developer"] },
        { "botId": "review", "roles": ["reviewer"] }
    ]);
    let mut bots = people();
    for bot in &mut bots {
        if bot.id == "review" {
            bot.provider = protocol::model::Provider::Codex;
            bot.account_id = Some(Some("codex-work".into()));
        }
        if bot.id == "dev2" {
            bot.account_id = Some(Some("claude-work".into()));
        }
    }
    let (cx, calls) = app(
        cx,
        Route::Projects,
        state(bots, vec![], vec![]),
        card_rpc(members, false),
    );
    click(cx, "projects.team.project");
    draw(cx);
    draw(cx);
    click(cx, "project_setup_card.move.claude.claude-work");
    draw(cx);
    assert_eq!(
        calls_of(&calls.calls(), "bots.update"),
        [json!({ "id": "dev", "patch": { "accountId": "claude-work" } })],
        "only the Claude member not on it already"
    );
}

#[gpui::test]
fn a_task_can_choose_its_repository(cx: &mut TestAppContext) {
    let members = json!([{ "botId": "dev", "roles": ["lead", "developer"] }]);
    let (cx, calls) = app(
        cx,
        Route::Projects,
        state(people(), vec![], vec![]),
        card_rpc(members, true),
    );
    click(cx, "projects.team.project");
    draw(cx);
    click(cx, "projects.new_task");
    draw(cx);
    assert_eq!(text("task_form.repository.value"), "ui");
    click(cx, "task_form.repository");
    click(cx, "task_form.repository.repo-api");
    click(cx, "task_form.title");
    cx.simulate_input("Login API");
    click(cx, "task_form.instructions");
    cx.simulate_input("Add the endpoint.");
    click(cx, "task_form.save");
    draw(cx);
    draw(cx);
    assert_eq!(calls_of(&calls.calls(), "tasks.create").len(), 1);
    assert_eq!(
        calls_of(&calls.calls(), "tasks.setRepository"),
        [json!({ "taskId": "task-5", "repositoryId": "repo-api" })]
    );
}

#[gpui::test]
fn a_task_in_a_one_repository_project_has_no_repository_picker(cx: &mut TestAppContext) {
    let members = json!([{ "botId": "dev", "roles": ["lead", "developer"] }]);
    let (cx, _) = app(
        cx,
        Route::Projects,
        state(people(), vec![], vec![]),
        card_rpc(members, false),
    );
    click(cx, "projects.team.project");
    draw(cx);
    click(cx, "projects.new_task");
    draw(cx);
    assert!(node("task_form.repository").is_none());
}

// ---- final review fixes ----

/// Final review 1: a task's page integrates against its own repository's target, not the main one's.
#[gpui::test]
fn a_tasks_page_uses_its_repositorys_target(cx: &mut TestAppContext) {
    let members = json!([{ "botId": "dev", "roles": ["lead", "developer"] }]);
    let rpc = card_rpc(members.clone(), true)
        .on::<method::TasksHeads>(|_| {
            Ok(serde_json::from_value(
                json!({ "baseSha": "e".repeat(40), "targetSha": "d".repeat(40) }),
            )
            .unwrap())
        })
        .on::<method::TasksProject>(move |_| {
            let mut overlaid = project_json(members.clone());
            overlaid["repositoryId"] = json!("repo-api");
            Ok(serde_json::from_value(overlaid).unwrap())
        });
    let (cx, calls) = app(cx, Route::Projects, state(people(), vec![], vec![]), rpc);
    click(cx, "projects.team.project");
    click(cx, "projects.task.task-0");
    draw(cx);
    assert!(text("projects.integration.source").contains(&"d".repeat(12)));
    assert_eq!(
        calls_of(&calls.calls(), "tasks.heads"),
        [json!({ "id": "task-0" })]
    );
}

/// Final review 4: a repository that fails to save keeps the editor open with the saved task, and Save again updates it.
#[gpui::test]
fn a_repository_that_fails_to_save_keeps_the_task_editor_open(cx: &mut TestAppContext) {
    let members = json!([{ "botId": "dev", "roles": ["lead", "developer"] }]);
    let failed = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
    let once = failed.clone();
    let saved = task(5, "Login API");
    let rpc = card_rpc(members, true)
        .on::<method::TasksSetRepository>(move |params| {
            if !once.swap(true, std::sync::atomic::Ordering::SeqCst) {
                return Err(client::RpcError::Daemon {
                    code: protocol::ErrorCode::BadParams,
                    message: "That repository isn't in this project.".into(),
                });
            }
            Ok(serde_json::from_value(params.clone()).unwrap())
        })
        .on::<method::TasksUpdate>(move |_| Ok(saved.clone()));
    let (cx, calls) = app(cx, Route::Projects, state(people(), vec![], vec![]), rpc);
    click(cx, "projects.team.project");
    draw(cx);
    click(cx, "projects.new_task");
    draw(cx);
    click(cx, "task_form.repository");
    click(cx, "task_form.repository.repo-api");
    click(cx, "task_form.title");
    cx.simulate_input("Login API");
    click(cx, "task_form.instructions");
    cx.simulate_input("Add the endpoint.");
    click(cx, "task_form.save");
    draw(cx);
    draw(cx);
    assert!(
        node("task_form.problem").is_some(),
        "the editor stays open and says so"
    );
    assert!(text("task_form.problem").contains("isn't in this project"));
    click(cx, "task_form.save");
    draw(cx);
    draw(cx);
    assert_eq!(
        calls_of(&calls.calls(), "tasks.create").len(),
        1,
        "never created twice"
    );
    assert_eq!(calls_of(&calls.calls(), "tasks.update").len(), 1);
    assert_eq!(calls_of(&calls.calls(), "tasks.setRepository").len(), 2);
    assert!(
        node("task_form.problem").is_none(),
        "closed once it's saved"
    );
}

/// Final review 5: an extra repository's branches and checks can be edited on the Setup card.
#[gpui::test]
fn an_extra_repositorys_branches_and_checks_can_be_edited(cx: &mut TestAppContext) {
    let members = json!([{ "botId": "dev", "roles": ["lead", "developer"] }]);
    let (cx, calls) = app(
        cx,
        Route::Projects,
        state(people(), vec![], vec![]),
        card_rpc(members, true),
    );
    click(cx, "projects.team.project");
    draw(cx);
    draw(cx);
    click(cx, "project_setup_card.repo.repo-api.edit");
    draw(cx);
    let clear = if cfg!(target_os = "macos") {
        "cmd-a backspace"
    } else {
        "ctrl-a backspace"
    };
    click(cx, "project_setup_card.edit.target");
    cx.simulate_keystrokes(clear);
    cx.simulate_input("release");
    click(cx, "project_setup_card.edit.checks");
    cx.simulate_keystrokes(clear);
    cx.simulate_input(r#"[{"id":"api","label":"API tests","command":"cargo","args":["test"]}]"#);
    click(cx, "project_setup_card.edit.save");
    draw(cx);
    let saved = calls_of(&calls.calls(), "projects.setSetup");
    assert_eq!(saved.len(), 1);
    let extra = &saved[0]["repositories"][0];
    assert_eq!(extra["repositoryId"], "repo-api");
    assert_eq!(extra["baseRef"], "refs/heads/trunk");
    assert_eq!(extra["targetRef"], "refs/heads/release");
    assert_eq!(extra["checks"][0]["command"], "cargo");
}

/// Completion review: account switches are saved together, so a team whose agents use two providers can get its list
/// (one switch at a time would always leave the other provider's agent out, which the PC refuses).
#[gpui::test]
fn account_switches_are_saved_together(cx: &mut TestAppContext) {
    let members = json!([{ "botId": "dev", "roles": ["lead", "developer"] }]);
    let mut empty = card_setup(false);
    empty["accountIds"] = json!([]);
    let rpc = card_rpc(members, false)
        .on::<method::ProjectsSetup>(move |_| Ok(serde_json::from_value(empty.clone()).unwrap()));
    let (cx, calls) = app(cx, Route::Projects, state(people(), vec![], vec![]), rpc);
    click(cx, "projects.team.project");
    draw(cx);
    draw(cx);
    assert!(
        node("project_setup_card.accounts.save").is_none(),
        "nothing to save yet"
    );
    click(cx, "project_setup_card.account.claude-home");
    click(cx, "project_setup_card.account.codex-work");
    draw(cx);
    assert!(
        calls_of(&calls.calls(), "projects.setSetup").is_empty(),
        "not one at a time"
    );
    assert!(
        node("project_setup_card.account.codex-work")
            .unwrap()
            .toggled
    );
    click(cx, "project_setup_card.accounts.save");
    draw(cx);
    let saved = calls_of(&calls.calls(), "projects.setSetup");
    assert_eq!(saved.len(), 1);
    assert_eq!(saved[0]["accountIds"], json!(["claude-home", "codex-work"]));
}

// ---- Chat about this project (project-chat plan, task 10) ----

fn route_now(cx: &mut gpui::VisualTestContext) -> Route {
    cx.update(|_, cx| crate::ui::shell::route::current(cx))
}

/// The button opens the lead's chat, which already knows the project.
#[gpui::test]
fn chat_button_opens_the_leads_chat(cx: &mut TestAppContext) {
    let members = json!([
        { "botId": "dev", "roles": ["lead"] },
        { "botId": "dev2", "roles": ["developer"] }
    ]);
    let (cx, _) = app(
        cx,
        Route::Projects,
        state(people(), vec![], vec![]),
        rpc(members, json!([])),
    );
    click(cx, "projects.team.project");
    assert_eq!(text("projects.chat"), "Chat about this project");
    click(cx, "projects.chat");
    assert_eq!(route_now(cx), Route::Chat("dev".into()));
}

/// A team without a lead asks which agent to talk to, and remembers it on this device.
#[gpui::test]
fn chat_button_without_lead_asks_and_remembers(cx: &mut TestAppContext) {
    use crate::ui::shell::route::Navigate as _;
    let members = json!([
        { "botId": "dev", "roles": ["developer"] },
        { "botId": "test", "roles": ["tester"] }
    ]);
    let (cx, _) = app(
        cx,
        Route::Projects,
        state(people(), vec![], vec![]),
        rpc(members, json!([])),
    );
    click(cx, "projects.team.project");
    click(cx, "projects.chat");
    assert_eq!(route_now(cx), Route::Projects, "it asks first");
    assert!(node("projects.chat.member.dev").is_some());
    click(cx, "projects.chat.member.test");
    assert_eq!(route_now(cx), Route::Chat("test".into()));
    cx.update(|_, cx| cx.navigate(Route::Projects));
    draw(cx);
    click(cx, "projects.team.project");
    click(cx, "projects.chat");
    assert_eq!(route_now(cx), Route::Chat("test".into()), "remembered");
}

/// An archived team has no chat button.
#[gpui::test]
fn archived_project_has_no_chat_button(cx: &mut TestAppContext) {
    let mut gone = project_json(json!([{ "botId": "dev", "roles": ["lead"] }]));
    gone["state"] = json!("archived");
    let gone: Project = serde_json::from_value(gone).unwrap();
    let rpc = FakeRpc::new()
        .on::<method::ProjectsList>(move |_| Ok(vec![gone.clone()]))
        .on::<method::ProjectsRepositories>(|_| Ok(vec![]))
        .on::<method::TasksList>(|_| Ok(vec![]));
    let (cx, _) = app(cx, Route::Projects, state(people(), vec![], vec![]), rpc);
    click(cx, "projects.team.project");
    assert_eq!(text("projects.name"), "UI team");
    assert!(node("projects.chat").is_none());
}

// ---- Linear per project, task 6 ----

fn linked_state(watching: u32, problem: Option<&str>) -> protocol::linear::ProjectLinearState {
    protocol::linear::ProjectLinearState {
        linear: Some(protocol::linear::ProjectLinear {
            project_id: "project".into(),
            link: protocol::linear::ProjectLinearLink {
                account_id: "u1".into(),
                team_id: "t1".into(),
                project_ids: vec!["lp1".into()],
                label_ids: vec![],
            },
            team_key: "SHE".into(),
            team_name: "ShelfTech".into(),
            watching,
            read_at: Some("2026-12-07T10:00:00.000Z".into()),
            problem: problem.map(str::to_owned),
        }),
    }
}

/// The projects fake with Linear: `linked` or not, and Linear accounts or none.
fn linear_rpc(linked: bool, with_accounts: bool) -> FakeRpc {
    let state = if linked {
        linked_state(12, None)
    } else {
        protocol::linear::ProjectLinearState { linear: None }
    };
    let accounts = if with_accounts {
        vec![protocol::linear::LinearAccount {
            id: "u1".into(),
            name: "Sam Example".into(),
            email: "sam@example.com".into(),
        }]
    } else {
        vec![]
    };
    rpc(json!([]), json!([]))
        .on::<method::ProjectsLinear>(move |_| Ok(state.clone()))
        .on::<method::LinearAccounts>(move |_| Ok(accounts.clone()))
        .on::<method::LinearTeams>(|_| {
            Ok(vec![protocol::linear::LinearTeam {
                id: "t1".into(),
                key: "SHE".into(),
                name: "ShelfTech".into(),
            }])
        })
        .on::<method::LinearTeamFilters>(|_| {
            Ok(protocol::linear::LinearTeamFilters {
                projects: vec![protocol::linear::LinearChoice {
                    id: "lp1".into(),
                    name: "POS".into(),
                }],
                labels: vec![protocol::linear::LinearChoice {
                    id: "lb1".into(),
                    name: "Bug".into(),
                }],
            })
        })
        .on::<method::ProjectsSetLinear>(|params| {
            Ok(if params["link"].is_null() {
                protocol::linear::ProjectLinearState { linear: None }
            } else {
                linked_state(2, None)
            })
        })
}

fn open_project(cx: &mut gpui::VisualTestContext) {
    click(cx, "projects.team.project");
    for _ in 0..4 {
        draw(cx);
    }
}

#[gpui::test]
fn an_unlinked_project_offers_connect(cx: &mut TestAppContext) {
    let (cx, _) = app(
        cx,
        Route::Projects,
        state(people(), vec![], vec![]),
        linear_rpc(false, true),
    );
    open_project(cx);
    assert_eq!(text("project_linear.state"), "Not connected.");
    assert!(node("project_linear.connect").is_some());
}

#[gpui::test]
fn connecting_picks_account_team_and_filters(cx: &mut TestAppContext) {
    let (cx, calls) = app(
        cx,
        Route::Projects,
        state(people(), vec![], vec![]),
        linear_rpc(false, true),
    );
    open_project(cx);
    click(cx, "project_linear.connect");
    for _ in 0..4 {
        draw(cx);
    }
    // The only account is chosen; then the team, then a Linear project.
    click(cx, "project_linear.team.t1");
    for _ in 0..4 {
        draw(cx);
    }
    click(cx, "project_linear.project.lp1");
    click(cx, "project_linear.save");
    for _ in 0..4 {
        draw(cx);
    }
    assert_eq!(
        calls_of(&calls.calls(), "projects.setLinear"),
        [
            json!({ "projectId": "project", "link": { "accountId": "u1", "teamId": "t1", "projectIds": ["lp1"], "labelIds": [] } })
        ]
    );
    assert!(node("project_linear.save").is_none(), "closed");
    assert!(text("project_linear.state").starts_with("Watching 2 open tickets in SHE"));
}

#[gpui::test]
fn a_linked_project_says_what_it_watches(cx: &mut TestAppContext) {
    let (cx, _) = app(
        cx,
        Route::Projects,
        state(people(), vec![], vec![]),
        linear_rpc(true, true),
    );
    open_project(cx);
    let said = text("project_linear.state");
    assert!(
        said.starts_with("Watching 12 open tickets in SHE (ShelfTech)"),
        "{said}"
    );
    assert!(node("project_linear.change").is_some());
}

#[gpui::test]
fn a_linked_project_says_why_it_couldnt_read(cx: &mut TestAppContext) {
    let refused = linear_rpc(true, true).on::<method::ProjectsLinear>(|_| {
        Ok(linked_state(
            12,
            Some("Linear refused this account's key. Add it again in Settings, Accounts."),
        ))
    });
    let (cx, _) = app(
        cx,
        Route::Projects,
        state(people(), vec![], vec![]),
        refused,
    );
    open_project(cx);
    assert!(text("project_linear.state").contains("Linear refused this account's key"));
}

#[gpui::test]
fn disconnect_asks_first(cx: &mut TestAppContext) {
    let (cx, calls) = app(
        cx,
        Route::Projects,
        state(people(), vec![], vec![]),
        linear_rpc(true, true),
    );
    open_project(cx);
    click(cx, "project_linear.off");
    assert_eq!(
        text("dialog.title"),
        "Stop watching Linear for this project?"
    );
    assert!(calls_of(&calls.calls(), "projects.setLinear").is_empty());
    click(cx, "dialog.confirm");
    for _ in 0..4 {
        draw(cx);
    }
    assert_eq!(
        calls_of(&calls.calls(), "projects.setLinear"),
        [json!({ "projectId": "project", "link": null })]
    );
}

#[gpui::test]
fn no_linear_account_points_to_settings(cx: &mut TestAppContext) {
    let (cx, _) = app(
        cx,
        Route::Projects,
        state(people(), vec![], vec![]),
        linear_rpc(false, false),
    );
    open_project(cx);
    click(cx, "project_linear.connect");
    for _ in 0..4 {
        draw(cx);
    }
    assert_eq!(
        text("project_linear.no_account"),
        "Add a Linear account in Settings, Accounts first."
    );
    assert!(node("project_linear.save").is_none());
}

/// Final review: the card reads again while it shows, so a refusal found in the background appears.
#[gpui::test]
fn the_linear_card_reads_again_while_it_shows(cx: &mut TestAppContext) {
    let (cx, calls) = app(
        cx,
        Route::Projects,
        state(people(), vec![], vec![]),
        linear_rpc(true, true),
    );
    open_project(cx);
    let reads = calls_of(&calls.calls(), "projects.linear").len();
    cx.executor()
        .advance_clock(std::time::Duration::from_secs(61));
    for _ in 0..4 {
        draw(cx);
    }
    assert!(calls_of(&calls.calls(), "projects.linear").len() > reads);
}
