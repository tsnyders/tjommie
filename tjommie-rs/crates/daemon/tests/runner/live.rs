//! Live work, task 2: the runner's snapshot of every working and waiting agent, and `live.changed`.

use super::*;
use daemon::providers::{PlanStep, StepStatus};
use protocol::live::LiveWork;

fn entry(h: &Harness, bot_id: &str) -> Option<LiveWork> {
    h.runner
        .live_list()
        .into_iter()
        .find(|work| work.bot_id == bot_id)
}

fn changes(h: &Harness) -> usize {
    h.events()
        .iter()
        .filter(|event| matches!(event, Event::LiveChanged(_)))
        .count()
}

fn step(text: &str, status: StepStatus) -> PlanStep {
    PlanStep {
        text: text.into(),
        status,
    }
}

#[tokio::test]
async fn a_working_agent_shows_what_it_does_and_since_when() {
    let h = harness();
    let bot = h.bot(json!({}));
    h.runner.submit(&bot.id, "go", &[]).unwrap();
    settle().await;
    let work = entry(&h, &bot.id).expect("working");
    assert!(work.working);
    assert_eq!(work.doing, "Its chat");
    assert!(work.started_at.is_some());
    assert_eq!((work.tools, work.turn_tokens, work.steps_total), (0, 0, 0));
    assert!(changes(&h) > 0, "clients heard");
}

#[tokio::test]
async fn a_waiting_agent_shows_its_place() {
    let h = harness();
    h.runner.set_turn_limit(1).unwrap();
    let (a, b) = (h.bot(json!({})), h.bot(json!({})));
    h.runner.submit(&a.id, "go", &[]).unwrap();
    h.runner.submit(&b.id, "go", &[]).unwrap();
    settle().await;
    let waiting = entry(&h, &b.id).expect("in line");
    assert!(!waiting.working);
    assert_eq!(waiting.place, Some(1));
}

#[tokio::test]
async fn tools_and_tokens_count_up() {
    let h = harness();
    let bot = h.bot(json!({}));
    h.runner.submit(&bot.id, "go", &[]).unwrap();
    settle().await;
    let session = h.session(0);
    session.emit(tool("t1", "Bash", "Run tests"));
    session.emit(tool("t2", "Read", "Read README.md"));
    session.emit(usage(0.01, 0.01));
    settle().await;
    let work = entry(&h, &bot.id).unwrap();
    assert_eq!(work.tools, 2);
    assert_eq!(work.turn_tokens, 2, "input 1 + output 1");
}

#[tokio::test]
async fn a_plan_counts_steps() {
    let h = harness();
    let bot = h.bot(json!({}));
    h.runner.submit(&bot.id, "go", &[]).unwrap();
    settle().await;
    let session = h.session(0);
    session.emit(ProviderEvent::Plan(vec![
        step("Read", StepStatus::Done),
        step("Fix", StepStatus::Done),
        step("Run the tests", StepStatus::Doing),
    ]));
    settle().await;
    let work = entry(&h, &bot.id).unwrap();
    assert_eq!((work.steps_done, work.steps_total), (2, 3));
    assert_eq!(work.step.as_deref(), Some("Run the tests"));
    session.emit(ProviderEvent::Plan(vec![
        step("Read", StepStatus::Done),
        step("Fix", StepStatus::Done),
        step("Run the tests", StepStatus::Done),
    ]));
    settle().await;
    let work = entry(&h, &bot.id).unwrap();
    assert_eq!((work.steps_done, work.steps_total), (3, 3));
    assert_eq!(work.step, None);
}

#[tokio::test]
async fn a_turn_the_cli_began_shows() {
    let h = harness();
    let bot = h.bot(json!({}));
    h.runner.submit(&bot.id, "go", &[]).unwrap();
    settle().await;
    h.session(0).emit(turn_done(true, None));
    settle().await;
    assert!(entry(&h, &bot.id).is_none(), "idle");
    h.session(0).emit(text("A background task finished."));
    settle().await;
    let work = entry(&h, &bot.id).expect("working again");
    assert_eq!(work.doing, "Its own follow-up");
}

#[tokio::test]
async fn the_next_turn_starts_fresh() {
    let h = harness();
    let bot = h.bot(json!({}));
    h.runner.submit(&bot.id, "go", &[]).unwrap();
    settle().await;
    h.session(0).emit(tool("t1", "Bash", "Run tests"));
    h.session(0)
        .emit(ProviderEvent::Plan(vec![step("Read", StepStatus::Done)]));
    h.session(0).emit(turn_done(true, None));
    settle().await;
    h.runner.submit(&bot.id, "again", &[]).unwrap();
    settle().await;
    let work = entry(&h, &bot.id).expect("working");
    assert_eq!((work.tools, work.steps_total, work.turn_tokens), (0, 0, 0));
}

#[tokio::test]
async fn text_alone_sends_nothing() {
    let h = harness();
    let bot = h.bot(json!({}));
    h.runner.submit(&bot.id, "go", &[]).unwrap();
    settle().await;
    let before = changes(&h);
    for word in ["Look", "ing", " at it"] {
        h.session(0).emit(text(word));
    }
    settle().await;
    assert_eq!(changes(&h), before);
}

#[tokio::test]
async fn a_deleted_agent_leaves_live_work() {
    let h = harness();
    let bot = h.bot(json!({}));
    h.runner.submit(&bot.id, "go", &[]).unwrap();
    settle().await;
    h.runner.forget(&bot.id);
    settle().await;
    assert!(entry(&h, &bot.id).is_none());
}

fn tokens_usage(event_id: Option<&str>, reasoning: f64) -> ProviderEvent {
    ProviderEvent::Usage(daemon::providers::Usage {
        model: "haiku".into(),
        tokens: daemon::providers::TokenUsage {
            input: 3.0,
            cached_input: 10.0,
            output: 4.0,
            reasoning,
        },
        cost_usd: Some(0.01),
        total_cost_usd: Some(0.01),
        event_id: event_id.map(str::to_owned),
    })
}

/// Final review: output already holds the reasoning tokens, so they aren't added again (nor cached input).
#[tokio::test]
async fn reasoning_is_not_counted_twice() {
    let h = harness();
    let bot = h.bot(json!({}));
    h.runner.submit(&bot.id, "go", &[]).unwrap();
    settle().await;
    h.session(0).emit(tokens_usage(None, 2.0));
    settle().await;
    assert_eq!(
        entry(&h, &bot.id).unwrap().turn_tokens,
        7,
        "input 3 + output 4"
    );
}

/// Final review: a usage report the CLI repeats (same event id) counts once, as billing does.
#[tokio::test]
async fn a_repeated_usage_report_counts_once() {
    let h = harness();
    let bot = h.bot(json!({}));
    h.runner.submit(&bot.id, "go", &[]).unwrap();
    settle().await;
    h.session(0).emit(tokens_usage(Some("e1"), 0.0));
    h.session(0).emit(tokens_usage(Some("e1"), 0.0));
    settle().await;
    assert_eq!(entry(&h, &bot.id).unwrap().turn_tokens, 7);
}

/// Final review: an old session's late usage is billed but doesn't count toward the next turn's tokens.
#[tokio::test]
async fn an_old_sessions_late_usage_stays_out_of_the_new_turn() {
    let h = harness();
    let bot = h.bot(json!({}));
    h.runner.submit(&bot.id, "First", &[]).unwrap();
    settle().await;
    let first = h.session(0);
    h.runner.bot_changed(&bot.id, true).unwrap();
    first.emit(turn_done(true, None));
    settle().await;
    h.runner.submit(&bot.id, "Second", &[]).unwrap();
    wait_for(|| h.session_count() > 1).await;
    settle().await;
    first.emit(tokens_usage(Some("late"), 0.0));
    settle().await;
    assert_eq!(entry(&h, &bot.id).expect("working").turn_tokens, 0);
}

/// Completion review: running token counts (Claude's, per message) show during the turn; a message seen again counts
/// at its latest figure.
#[tokio::test]
async fn running_tokens_show_during_the_turn() {
    let h = harness();
    let bot = h.bot(json!({}));
    h.runner.submit(&bot.id, "go", &[]).unwrap();
    settle().await;
    let running = |id: &str, tokens: u64| ProviderEvent::TurnTokens {
        message_id: id.into(),
        tokens,
    };
    h.session(0).emit(running("m1", 30));
    h.session(0).emit(running("m1", 35));
    h.session(0).emit(running("m2", 10));
    settle().await;
    assert_eq!(entry(&h, &bot.id).unwrap().turn_tokens, 45);
}
