//! The project chat (project-chat plan, task 6): the brief a project's agents get before each turn from the owner's chat.

mod common;
mod project_support;

use daemon::chat::{NewMessage, add_message};
use daemon::project_chat::{
    active_project_of, brief, hand_over, hand_over_block, turn_finished, turn_note,
};
use daemon::queue::{WorkItem, WorkSource, WorkStatus};
use daemon::tasks::TasksOptions;
use project_support::fixture;
use protocol::model::{MessageKind, MessageStatus};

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

// ---- hand-overs (chat picker plan, task 2) ----

fn say(db: &rusqlite::Connection, chat: &str, author: &str, body: &str) {
    add_message(
        db,
        &NewMessage {
            conversation_id: chat.into(),
            author: author.into(),
            kind: MessageKind::Text,
            body: body.into(),
            data: None,
            status: MessageStatus::Done,
        },
    )
    .unwrap();
}

#[tokio::test]
async fn hand_over_block_reads_the_other_chat() {
    let f = fixture(TasksOptions::default());
    let (from, to) = (&f.bots[0], &f.bots[1]);
    let db = f.db.lock().unwrap();
    for index in 0..14 {
        let author = if index % 2 == 0 {
            "you"
        } else {
            from.id.as_str()
        };
        say(&db, &from.id, author, &format!("Line {index:02}"));
    }
    hand_over(&db, &to.id, &from.id).unwrap();
    let block = hand_over_block(&db, &to.id).unwrap().unwrap();
    let lines: Vec<&str> = block.lines().collect();
    assert_eq!(
        lines[0],
        format!("Conversation so far, with {}:", from.name)
    );
    assert_eq!(lines.len(), 13, "{block}");
    assert_eq!(lines[1], "Person: Line 02");
    assert_eq!(lines[12], format!("{}: Line 13", from.name));
}

#[tokio::test]
async fn hand_over_block_keeps_the_newest_within_3000() {
    let f = fixture(TasksOptions::default());
    let (from, to) = (&f.bots[0], &f.bots[1]);
    let db = f.db.lock().unwrap();
    for index in 0..12 {
        say(
            &db,
            &from.id,
            "you",
            &format!("{index:02} {}", "x".repeat(400)),
        );
    }
    hand_over(&db, &to.id, &from.id).unwrap();
    let block = hand_over_block(&db, &to.id).unwrap().unwrap();
    assert!(block.chars().count() <= 3000, "{}", block.chars().count());
    assert!(block.contains("Person: 11 "), "the newest is kept");
    assert!(!block.contains("Person: 00 "), "the oldest went");
}

#[tokio::test]
async fn an_old_hand_over_is_ignored() {
    let f = fixture(TasksOptions::default());
    let (from, to) = (&f.bots[0], &f.bots[1]);
    let db = f.db.lock().unwrap();
    say(&db, &from.id, "you", "Hello");
    hand_over(&db, &to.id, &from.id).unwrap();
    db.execute(
        "UPDATE chat_handovers SET created_at = '2020-01-01T00:00:00.000Z'",
        [],
    )
    .unwrap();
    assert_eq!(hand_over_block(&db, &to.id).unwrap(), None);
    let left: i64 = db
        .query_row("SELECT COUNT(*) FROM chat_handovers", [], |row| row.get(0))
        .unwrap();
    assert_eq!(left, 0);
}

#[tokio::test]
async fn the_hand_over_goes_before_the_brief() {
    let f = fixture(TasksOptions::default());
    let (from, to) = (&f.bots[0], &f.bots[1]);
    let db = f.db.lock().unwrap();
    say(&db, &from.id, "you", "Fix the login page");
    hand_over(&db, &to.id, &from.id).unwrap();
    let note = turn_note(&db, &f.tasks, &to.id, &item(&to.id, WorkSource::You), None).unwrap();
    let hand = note.find("Conversation so far").unwrap();
    let project = note.find("Project: Synthetic project").unwrap();
    assert!(hand < project, "{note}");
}

#[tokio::test]
async fn a_bot_outside_projects_still_gets_its_hand_over() {
    let f = fixture(TasksOptions::default());
    let db = f.db.lock().unwrap();
    f.projects
        .archive(&db, &f.project.id, f.project.revision)
        .unwrap();
    let (from, to) = (&f.bots[0], &f.bots[1]);
    say(&db, &from.id, "you", "Fix the login page");
    hand_over(&db, &to.id, &from.id).unwrap();
    let note = turn_note(&db, &f.tasks, &to.id, &item(&to.id, WorkSource::You), None).unwrap();
    assert!(note.starts_with("Conversation so far"), "{note}");
    assert!(!note.contains("Project:"), "{note}");
}

#[tokio::test]
async fn a_failed_turn_keeps_the_hand_over() {
    let f = fixture(TasksOptions::default());
    let (from, to) = (&f.bots[0], &f.bots[1]);
    let db = f.db.lock().unwrap();
    say(&db, &from.id, "you", "Fix the login page");
    hand_over(&db, &to.id, &from.id).unwrap();
    let turn = item(&to.id, WorkSource::You);
    turn_note(&db, &f.tasks, &to.id, &turn, None).unwrap();
    turn_finished(&db, &turn, false).unwrap();
    assert!(
        hand_over_block(&db, &to.id).unwrap().is_some(),
        "kept after a failed turn"
    );
    turn_finished(&db, &turn, true).unwrap();
    assert_eq!(
        hand_over_block(&db, &to.id).unwrap(),
        None,
        "gone after a good one"
    );
}

/// Final review 2: a newest message longer than the whole limit is cut to fit, not dropped with the rest.
#[tokio::test]
async fn a_long_newest_message_is_cut_to_fit() {
    let f = fixture(TasksOptions::default());
    let (from, to) = (&f.bots[0], &f.bots[1]);
    let db = f.db.lock().unwrap();
    say(&db, &from.id, "you", "Short and earlier");
    say(
        &db,
        &from.id,
        "you",
        &format!("Newest {}", "y".repeat(5000)),
    );
    hand_over(&db, &to.id, &from.id).unwrap();
    let block = hand_over_block(&db, &to.id).unwrap().unwrap();
    assert!(block.chars().count() <= 3000, "{}", block.chars().count());
    let start: String = block.chars().take(80).collect();
    assert!(
        block.contains("Person: Newest yyy"),
        "the newest is kept, cut: {start}"
    );
}

/// Final review 3: a turn that started before a new hand-over doesn't use it up when it finishes.
#[tokio::test]
async fn an_earlier_turn_doesnt_use_up_a_newer_hand_over() {
    let f = fixture(TasksOptions::default());
    let (from, to) = (&f.bots[0], &f.bots[1]);
    let db = f.db.lock().unwrap();
    say(&db, &from.id, "you", "Fix the login page");
    let earlier = item(&to.id, WorkSource::You);
    // The earlier turn was already prepared, with no hand-over waiting.
    turn_note(&db, &f.tasks, &to.id, &earlier, None);
    hand_over(&db, &to.id, &from.id).unwrap();
    turn_finished(&db, &earlier, true).unwrap();
    assert!(
        hand_over_block(&db, &to.id).unwrap().is_some(),
        "still waiting for its turn"
    );
}

/// Completion review 1: tool steps after the request don't push the conversation out: the last 12 *text* messages.
#[tokio::test]
async fn tool_steps_dont_crowd_out_the_conversation() {
    let f = fixture(TasksOptions::default());
    let (from, to) = (&f.bots[0], &f.bots[1]);
    let db = f.db.lock().unwrap();
    say(&db, &from.id, "you", "Please fix the login page");
    for index in 0..12 {
        add_message(
            &db,
            &NewMessage {
                conversation_id: from.id.clone(),
                author: from.id.clone(),
                kind: MessageKind::Activity,
                body: format!("Ran step {index}"),
                data: None,
                status: MessageStatus::Done,
            },
        )
        .unwrap();
    }
    hand_over(&db, &to.id, &from.id).unwrap();
    let block = hand_over_block(&db, &to.id)
        .unwrap()
        .expect("the request is handed over");
    assert!(
        block.contains("Person: Please fix the login page"),
        "{block}"
    );
}
