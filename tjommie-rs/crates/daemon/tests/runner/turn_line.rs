//! The turn limit and its line (many-agents plan, task 1): at most `limit` turns run at once, the rest wait in order.

use super::*;
use daemon::bots::set_paused;
use daemon::turn_line::{get_turn_limit, set_turn_limit};

/// A harness whose runner lets `limit` turns run at once, with `count` bots.
fn limited(limit: u32, count: usize) -> (Harness, Vec<String>) {
    let h = harness();
    h.runner.set_turn_limit(limit).unwrap();
    let bots = (0..count).map(|_| h.bot(json!({})).id).collect();
    (h, bots)
}

fn running(h: &Harness) -> Vec<String> {
    let mut running = h.runner.turn_line().running;
    running.sort();
    running
}

fn sorted(ids: &[&String]) -> Vec<String> {
    let mut ids: Vec<String> = ids.iter().map(|id| (*id).clone()).collect();
    ids.sort();
    ids
}

/// Ends the turn of the session made `index`th (sessions are made in the order turns start).
async fn finish(h: &Harness, index: usize) {
    h.session(index).emit(turn_done(true, None));
    settle().await;
}

#[tokio::test]
async fn turns_beyond_the_limit_wait_in_line() {
    let (h, b) = limited(2, 4);
    for bot in &b {
        h.runner.submit(bot, "go", &[]).unwrap();
    }
    settle().await;
    assert_eq!(running(&h), sorted(&[&b[0], &b[1]]));
    assert_eq!(h.runner.turn_line().waiting, [b[2].clone(), b[3].clone()]);
    assert_eq!(h.runner.turn_line().limit, 2);
    let queued: String = h
        .db()
        .query_row(
            "SELECT status FROM work_items WHERE bot_id = ?1",
            [&b[2]],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(queued, "queued");
}

#[tokio::test]
async fn a_freed_slot_goes_to_the_first_in_line() {
    let (h, b) = limited(2, 4);
    for bot in &b {
        h.runner.submit(bot, "go", &[]).unwrap();
    }
    settle().await;
    finish(&h, 0).await;
    assert_eq!(running(&h), sorted(&[&b[1], &b[2]]));
    // A message sent while its turn ran is steered into it, so the next one comes after.
    h.runner.submit(&b[0], "again", &[]).unwrap();
    assert_eq!(
        h.runner.turn_line().waiting,
        [b[3].clone(), b[0].clone()],
        "the finished agent's next turn waits behind the others"
    );
}

#[tokio::test]
async fn a_blocked_agent_does_not_hold_the_line() {
    let (h, b) = limited(2, 4);
    for bot in &b {
        h.runner.submit(bot, "go", &[]).unwrap();
    }
    settle().await;
    set_paused(&h.db(), &b[2], true).unwrap();
    finish(&h, 0).await;
    assert_eq!(running(&h), sorted(&[&b[1], &b[3]]));
    assert!(h.runner.turn_line().waiting.is_empty());
    set_paused(&h.db(), &b[2], false).unwrap();
    h.runner.pump(&b[2]);
    assert_eq!(
        h.runner.turn_line().waiting,
        [b[2].clone()],
        "unpaused, it waits again"
    );
}

#[tokio::test]
async fn stop_and_delete_leave_the_line() {
    let (h, b) = limited(2, 4);
    for bot in &b {
        h.runner.submit(bot, "go", &[]).unwrap();
    }
    settle().await;
    drop(h.runner.stop_waiting(&b[2]));
    h.runner.forget(&b[3]);
    settle().await;
    assert!(
        h.runner.turn_line().waiting.is_empty(),
        "{:?}",
        h.runner.turn_line()
    );
}

#[tokio::test]
async fn lowering_the_limit_stops_nothing() {
    let (h, b) = limited(2, 3);
    for bot in &b {
        h.runner.submit(bot, "go", &[]).unwrap();
    }
    settle().await;
    h.runner.set_turn_limit(1).unwrap();
    assert_eq!(running(&h), sorted(&[&b[0], &b[1]]));
    finish(&h, 0).await;
    assert_eq!(running(&h), [b[1].clone()], "still one too many to start");
    finish(&h, 1).await;
    assert_eq!(running(&h), [b[2].clone()]);
}

#[tokio::test]
async fn a_turn_the_cli_started_frees_its_slot() {
    let (h, b) = limited(2, 3);
    h.runner.submit(&b[0], "first", &[]).unwrap();
    settle().await;
    finish(&h, 0).await;
    // The CLI starts a turn by itself (a background task finished).
    h.session(0).emit(text("Done in the background."));
    settle().await;
    h.runner.submit(&b[1], "go", &[]).unwrap();
    h.runner.submit(&b[2], "go", &[]).unwrap();
    settle().await;
    assert_eq!(running(&h), sorted(&[&b[0], &b[1]]));
    assert_eq!(h.runner.turn_line().waiting, [b[2].clone()]);
    h.session(0).emit(turn_done(true, None));
    settle().await;
    assert_eq!(running(&h), sorted(&[&b[1], &b[2]]));
}

#[tokio::test]
async fn the_longest_idle_cli_unloads() {
    let (h, b) = limited(1, 5);
    for (index, bot) in b.iter().enumerate() {
        h.runner.submit(bot, "go", &[]).unwrap();
        settle().await;
        h.session(index).emit(turn_done(true, None));
        settle().await;
    }
    let closed: Vec<bool> = (0..5).map(|index| h.session(index).closed()).collect();
    assert_eq!(
        closed,
        [true, true, true, false, false],
        "at most twice the limit stay loaded, the longest idle goes first"
    );
}

#[tokio::test]
async fn turns_changed_tells_clients() {
    let (h, b) = limited(1, 2);
    h.runner.submit(&b[0], "go", &[]).unwrap();
    h.runner.submit(&b[1], "go", &[]).unwrap();
    settle().await;
    let lines: Vec<(Vec<String>, Vec<String>)> = h
        .events()
        .into_iter()
        .filter_map(|event| match event {
            Event::TurnsChanged(line) => Some((line.running, line.waiting)),
            _ => None,
        })
        .collect();
    assert_eq!(
        lines.last(),
        Some(&(vec![b[0].clone()], vec![b[1].clone()])),
        "{lines:?}"
    );
}

#[tokio::test]
async fn the_turn_limit_defaults_to_3_and_stays_between_1_and_10() {
    let h = harness();
    assert_eq!(get_turn_limit(&h.db()).unwrap(), 3);
    set_turn_limit(&h.db(), 5).unwrap();
    assert_eq!(get_turn_limit(&h.db()).unwrap(), 5);
    for wrong in [0, 11] {
        let error = set_turn_limit(&h.db(), wrong).unwrap_err();
        assert_eq!(error.code, ErrorCode::BadParams);
        assert_eq!(error.message, "Choose between 1 and 10 agents");
    }
}

/// Final review: the person's Stop ends an agent's waiting work even after a pause took it out of the line.
#[tokio::test]
async fn stop_ends_waiting_work_after_a_pause_took_it_out_of_line() {
    let (h, b) = limited(1, 2);
    h.runner.submit(&b[0], "go", &[]).unwrap();
    h.runner.submit(&b[1], "go", &[]).unwrap();
    settle().await;
    set_paused(&h.db(), &b[1], true).unwrap();
    finish(&h, 0).await;
    assert!(
        h.runner.turn_line().waiting.is_empty(),
        "paused, it left the line"
    );
    drop(h.runner.stop_waiting(&b[1]));
    set_paused(&h.db(), &b[1], false).unwrap();
    h.runner.pump(&b[1]);
    settle().await;
    assert!(running(&h).is_empty(), "the stopped turn doesn't start");
    let status: String = h
        .db()
        .query_row(
            "SELECT status FROM work_items WHERE bot_id = ?1",
            [&b[1]],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(status, "interrupted");
}

/// Changing an agent (its model or provider) stops its session but keeps the turn it waits for.
#[tokio::test]
async fn changing_an_agent_keeps_its_waiting_work() {
    let (h, b) = limited(1, 2);
    h.runner.submit(&b[0], "go", &[]).unwrap();
    h.runner.submit(&b[1], "go", &[]).unwrap();
    settle().await;
    drop(h.runner.stop(&b[1]));
    settle().await;
    let status: String = h
        .db()
        .query_row(
            "SELECT status FROM work_items WHERE bot_id = ?1",
            [&b[1]],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(status, "queued");
    finish(&h, 0).await;
    assert_eq!(running(&h), [b[1].clone()], "it still gets its turn");
}
