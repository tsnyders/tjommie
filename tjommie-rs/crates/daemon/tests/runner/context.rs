//! The memory gauge (`chat.context`): the last size a provider reported for the agent's live session, cleared with it.

use super::*;
use protocol::project_chat::ChatContext;

fn context(used: u64, window: Option<u64>) -> ProviderEvent {
    ProviderEvent::Context { used, window }
}

#[tokio::test]
async fn context_follows_the_last_report() {
    let session = FakeSession::new();
    let h = harness_with(Setup {
        factory: single(&session),
        ..Setup::default()
    });
    let bot = h.bot(json!({}));
    assert_eq!(
        h.runner.context(&bot.id),
        ChatContext {
            used: None,
            window: None,
            model: "haiku".into()
        }
    );
    h.runner.submit(&bot.id, "first", &[]).unwrap();
    wait_for(|| session.sent().len() == 1).await;
    session.emit(context(10_000, Some(200_000)));
    session.emit(context(42_000, Some(200_000)));
    settle().await;
    assert_eq!(
        h.runner.context(&bot.id),
        ChatContext {
            used: Some(42_000),
            window: Some(200_000),
            model: "haiku".into()
        }
    );
}

#[tokio::test]
async fn gauge_clears_when_the_session_closes() {
    let session = FakeSession::new();
    let h = harness_with(Setup {
        factory: single(&session),
        ..Setup::default()
    });
    let bot = h.bot(json!({}));
    h.runner.submit(&bot.id, "first", &[]).unwrap();
    wait_for(|| session.sent().len() == 1).await;
    session.emit(context(42_000, Some(200_000)));
    session.emit(turn_done(true, None));
    settle().await;
    assert_eq!(h.runner.context(&bot.id).used, Some(42_000));
    session.emit(exit(None));
    settle().await;
    assert_eq!(h.runner.context(&bot.id).used, None);
}
