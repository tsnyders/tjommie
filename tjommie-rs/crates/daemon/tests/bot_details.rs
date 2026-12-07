//! Agent details (many-agents plan, task 3): each agent's thinking level and the Paseo profile it came from.

#[path = "common/mod.rs"]
mod common;

use common::{TempRoot, test_db};
use daemon::bot_details::{all, of, set};
use daemon::bots::{create_bot, delete_bot};
use protocol::ErrorCode;
use protocol::bot_details::{BotDetails, Effort};
use serde_json::json;

fn bot(db: &rusqlite::Connection, root: &TempRoot) -> String {
    let input = json!({ "name": "Reviewer", "color": "blue", "shape": "circle", "instructions": "Review.", "provider": "claude", "model": "sonnet" });
    create_bot(
        db,
        &root.0.join("bots"),
        &serde_json::from_value(input).unwrap(),
    )
    .unwrap()
    .id
}

#[test]
fn details_are_kept_and_cleared() {
    let root = TempRoot::new();
    let db = test_db(&root.0);
    let id = bot(&db, &root);
    let details = BotDetails {
        bot_id: id.clone(),
        effort: Some(Effort::High),
        paseo_id: Some("p1".into()),
    };
    set(&db, &details).unwrap();
    assert_eq!(all(&db).unwrap(), std::slice::from_ref(&details));
    assert_eq!(of(&db, &id).unwrap(), Some(details));
    set(
        &db,
        &BotDetails {
            bot_id: id.clone(),
            effort: None,
            paseo_id: None,
        },
    )
    .unwrap();
    assert!(all(&db).unwrap().is_empty());
    assert_eq!(of(&db, &id).unwrap(), None);
}

#[test]
fn details_go_with_their_agent() {
    let root = TempRoot::new();
    let db = test_db(&root.0);
    let id = bot(&db, &root);
    set(
        &db,
        &BotDetails {
            bot_id: id.clone(),
            effort: Some(Effort::Low),
            paseo_id: None,
        },
    )
    .unwrap();
    delete_bot(&db, &id).unwrap();
    assert!(all(&db).unwrap().is_empty());
}

#[test]
fn an_unknown_agent_is_refused() {
    let root = TempRoot::new();
    let db = test_db(&root.0);
    let error = set(
        &db,
        &BotDetails {
            bot_id: "nobody".into(),
            effort: Some(Effort::Max),
            paseo_id: None,
        },
    )
    .unwrap_err();
    assert_eq!(error.code, ErrorCode::NotFound);
}
