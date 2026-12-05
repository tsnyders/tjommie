//! The project chat (project-chat plan, task 6): the brief a project's agents get before each turn from the owner's chat.

mod common;
mod project_support;

use daemon::project_chat::{active_project_of, brief, turn_note};
use daemon::queue::{WorkItem, WorkSource, WorkStatus};
use daemon::tasks::TasksOptions;
use project_support::fixture;

fn item(bot_id: &str, source: WorkSource) -> WorkItem {
    WorkItem {
        id: "w1".into(),
        bot_id: bot_id.into(),
        source,
        text: "How is it going?".into(),
        message_id: None,
        conversation_id: bot_id.into(),
        chain_id: None,
        exchange_id: None,
        routine_run_id: None,
        status: WorkStatus::Queued,
        created_at: "2026-12-05T08:00:00.000Z".into(),
        task_attempt_id: None,
        task_revision: None,
        execution_context_key: None,
    }
}

#[tokio::test]
async fn brief_lists_repositories_team_tasks_and_accounts() {
    let f = fixture(TasksOptions::default());
    f.new_task(0);
    let db = f.db.lock().unwrap();
    daemon::bots::set_description(&db, &f.bots[0].id, "Owns the login page").unwrap();
    let text = brief(&db, &f.tasks, &f.project, &f.bots[0].id).unwrap();
    assert!(text.starts_with("Project: Synthetic project"), "{text}");
    assert!(text.contains(&f.repository.name), "{text}");
    assert!(text.contains("main → main"), "{text}");
    assert!(text.contains("Developer A (you) — developer"), "{text}");
    assert!(text.contains("Owns the login page"), "{text}");
    assert!(text.contains("Task 0 — todo — Developer A"), "{text}");
    assert!(text.contains("Accounts: any of yours"), "{text}");
}

#[tokio::test]
async fn brief_goes_to_any_member_of_an_active_project() {
    let f = fixture(TasksOptions::default());
    let db = f.db.lock().unwrap();
    // The fixture's project has no lead: its tester still gets the brief.
    let project = active_project_of(&db, &f.bots[3].id).unwrap().unwrap();
    assert_eq!(project.id, f.project.id);
    assert!(
        turn_note(
            &db,
            &f.tasks,
            &f.bots[3].id,
            &item(&f.bots[3].id, WorkSource::You),
            None
        )
        .is_some()
    );
}

#[tokio::test]
async fn no_brief_for_room_routine_or_task_turns() {
    let f = fixture(TasksOptions::default());
    let db = f.db.lock().unwrap();
    let bot = &f.bots[0].id;
    for source in [
        WorkSource::Room,
        WorkSource::Routine,
        WorkSource::Task,
        WorkSource::BotRequest,
    ] {
        assert_eq!(
            turn_note(&db, &f.tasks, bot, &item(bot, source), None),
            None
        );
    }
}

#[tokio::test]
async fn brief_stays_under_1500_characters() {
    let f = fixture(TasksOptions::default());
    for index in 0..40 {
        f.new_task(index % 2);
    }
    let db = f.db.lock().unwrap();
    let text = brief(&db, &f.tasks, &f.project, &f.bots[0].id).unwrap();
    assert!(
        text.chars().count() <= 1500,
        "{} characters",
        text.chars().count()
    );
    assert!(text.contains("and 25 more"), "{text}");
}

#[tokio::test]
async fn archived_project_gives_no_brief() {
    let f = fixture(TasksOptions::default());
    let db = f.db.lock().unwrap();
    f.projects
        .archive(&db, &f.project.id, f.project.revision)
        .unwrap();
    assert!(active_project_of(&db, &f.bots[0].id).unwrap().is_none());
    assert_eq!(
        turn_note(
            &db,
            &f.tasks,
            &f.bots[0].id,
            &item(&f.bots[0].id, WorkSource::You),
            None
        ),
        None
    );
}
