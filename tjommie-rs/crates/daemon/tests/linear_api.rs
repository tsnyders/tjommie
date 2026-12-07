//! Linear per project, task 2: the GraphQL client's pure parts — the tickets query, parsing Linear's answers, and saying
//! why a call failed. Sample data is invented; no test touches the network.

use daemon::linear_api::{
    LinearError, interpret, parse_filters, parse_teams, parse_ticket, parse_tickets, parse_viewer,
    tickets_query, tickets_query_after,
};
use protocol::linear::{LinearChoice, LinearTeam, ProjectLinearLink};
use serde_json::json;

fn link(projects: &[&str], labels: &[&str]) -> ProjectLinearLink {
    ProjectLinearLink {
        account_id: "u1".into(),
        team_id: "t1".into(),
        project_ids: projects.iter().map(|id| (*id).to_owned()).collect(),
        label_ids: labels.iter().map(|id| (*id).to_owned()).collect(),
    }
}

#[test]
fn the_tickets_query_narrows_only_when_asked() {
    let plain = tickets_query(&link(&[], &[]));
    let filter = &plain["variables"]["filter"];
    assert_eq!(filter["team"]["id"]["eq"], "t1");
    assert_eq!(
        filter["state"]["type"]["nin"],
        json!(["completed", "canceled"])
    );
    assert!(filter.get("project").is_none() && filter.get("labels").is_none());
    assert!(plain["query"].as_str().unwrap().contains("issues("));
    let narrow = tickets_query(&link(&["lp1"], &["lb1", "lb2"]));
    let filter = &narrow["variables"]["filter"];
    assert_eq!(filter["project"]["id"]["in"], json!(["lp1"]));
    assert_eq!(filter["labels"]["some"]["id"]["in"], json!(["lb1", "lb2"]));
}

#[test]
fn parses_viewer_teams_and_filters() {
    let viewer = parse_viewer(
        &json!({ "viewer": { "id": "u1", "name": "Sam Example", "email": "sam@example.com" } }),
    )
    .unwrap();
    assert_eq!(
        (
            viewer.id.as_str(),
            viewer.name.as_str(),
            viewer.email.as_str()
        ),
        ("u1", "Sam Example", "sam@example.com")
    );
    let teams = parse_teams(&json!({ "teams": { "nodes": [
        { "id": "t2", "key": "OPS", "name": "Operations" },
        { "id": "t1", "key": "SHE", "name": "ShelfTech" }
    ] } }))
    .unwrap();
    assert_eq!(
        teams,
        [
            LinearTeam {
                id: "t2".into(),
                key: "OPS".into(),
                name: "Operations".into()
            },
            LinearTeam {
                id: "t1".into(),
                key: "SHE".into(),
                name: "ShelfTech".into()
            },
        ]
    );
    let filters = parse_filters(&json!({ "team": {
        "projects": { "nodes": [{ "id": "lp1", "name": "POS" }] },
        "labels": { "nodes": [{ "id": "lb1", "name": "Bug" }] }
    } }))
    .unwrap();
    assert_eq!(
        filters.projects,
        [LinearChoice {
            id: "lp1".into(),
            name: "POS".into()
        }]
    );
    assert_eq!(
        filters.labels,
        [LinearChoice {
            id: "lb1".into(),
            name: "Bug".into()
        }]
    );
}

#[test]
fn parses_tickets_newest_first() {
    let tickets = parse_tickets(&json!({ "issues": { "nodes": [
        { "identifier": "SHE-1", "title": "Old", "url": "https://linear.app/x/issue/SHE-1", "updatedAt": "2026-12-01T10:00:00.000Z",
          "state": { "name": "Todo" }, "assignee": null },
        { "identifier": "SHE-2", "title": "New", "url": "https://linear.app/x/issue/SHE-2", "updatedAt": "2026-12-06T10:00:00.000Z",
          "state": { "name": "In Progress" }, "assignee": { "name": "Sam Example" } }
    ] } }))
    .unwrap();
    let order: Vec<&str> = tickets
        .iter()
        .map(|ticket| ticket.identifier.as_str())
        .collect();
    assert_eq!(order, ["SHE-2", "SHE-1"]);
    assert_eq!(tickets[0].state, "In Progress");
    assert_eq!(tickets[0].assignee.as_deref(), Some("Sam Example"));
    assert_eq!(tickets[1].assignee, None);
}

#[test]
fn parses_a_ticket_with_comments() {
    let detail = parse_ticket(&json!({ "issue": {
        "identifier": "SHE-2", "title": "New", "url": "https://linear.app/x/issue/SHE-2", "updatedAt": "2026-12-06T10:00:00.000Z",
        "description": "The till prints twice.", "state": { "name": "In Progress" }, "assignee": { "name": "Sam Example" },
        "team": { "id": "t1" }, "labels": { "nodes": [{ "name": "Bug" }] },
        "comments": { "nodes": [{ "body": "Seen at store 4.", "createdAt": "2026-12-06T11:00:00.000Z", "user": { "name": "Ann Example" } }] }
    } }))
    .unwrap()
    .expect("a ticket");
    assert_eq!(detail.team_id, "t1");
    assert_eq!(detail.description, "The till prints twice.");
    assert_eq!(detail.labels, ["Bug"]);
    assert_eq!(detail.comments.len(), 1);
    assert_eq!(detail.comments[0].author, "Ann Example");
    assert_eq!(parse_ticket(&json!({ "issue": null })).unwrap(), None);
}

#[test]
fn graphql_errors_and_refusals_say_why() {
    assert_eq!(interpret(401, b"{}"), Err(LinearError::Refused));
    assert_eq!(interpret(403, b"{}"), Err(LinearError::Refused));
    assert_eq!(
        interpret(200, br#"{"errors":[{"message":"Entity not found"}]}"#),
        Err(LinearError::Failed("Entity not found".into()))
    );
    assert_eq!(
        interpret(200, br#"{"data":{"viewer":{"id":"u1"}}}"#),
        Ok(json!({ "viewer": { "id": "u1" } }))
    );
    assert!(matches!(
        interpret(500, b"oops"),
        Err(LinearError::Failed(_))
    ));
    assert_eq!(
        LinearError::Refused.message(),
        "Linear refused this account's key. Add it again in Settings, Accounts."
    );
}

/// Final review: more than 100 open tickets are read page by page.
#[test]
fn tickets_are_read_page_by_page() {
    let first = tickets_query(&link(&[], &[]));
    assert!(
        first["query"]
            .as_str()
            .unwrap()
            .contains("pageInfo { hasNextPage endCursor }")
    );
    assert!(
        first["variables"]
            .get("after")
            .is_none_or(serde_json::Value::is_null)
    );
    let next = tickets_query_after(&link(&[], &[]), Some("c100"));
    assert_eq!(next["variables"]["after"], "c100");
    let page = json!({ "issues": { "nodes": [], "pageInfo": { "hasNextPage": true, "endCursor": "c200" } } });
    let (tickets, cursor) = daemon::linear_api::parse_tickets_page(&page).unwrap();
    assert!(tickets.is_empty());
    assert_eq!(cursor.as_deref(), Some("c200"));
    let last = json!({ "issues": { "nodes": [], "pageInfo": { "hasNextPage": false, "endCursor": "c300" } } });
    assert_eq!(
        daemon::linear_api::parse_tickets_page(&last).unwrap().1,
        None
    );
}

/// A ticket with more comments than one page says the rest are in Linear.
#[test]
fn a_ticket_says_when_its_comments_continue_in_linear() {
    let detail = parse_ticket(&json!({ "issue": {
        "identifier": "SHE-2", "title": "New", "url": "u", "updatedAt": "2026-12-06", "description": "",
        "state": { "name": "Todo" }, "assignee": null, "team": { "id": "t1" }, "labels": { "nodes": [] },
        "comments": { "nodes": [], "pageInfo": { "hasNextPage": true } }
    } }))
    .unwrap()
    .unwrap();
    assert!(detail.more_comments);
}
