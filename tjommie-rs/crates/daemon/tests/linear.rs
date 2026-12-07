//! Linear per project, tasks 3 and 4: the Linear service (accounts, links, the watched tickets) and what agents read. A
//! fake Linear and in-memory keys; sample data is invented.

#[path = "common/mod.rs"]
mod common;

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use common::{TempRoot, test_db};
use daemon::linear::{Linear, LinearKeys};
use daemon::linear_api::{LinearApi, LinearError, Ticket, TicketDetail};
use futures_util::future::BoxFuture;
use protocol::ErrorCode;
use protocol::linear::{LinearAccount, LinearTeam, LinearTeamFilters, ProjectLinearLink};

#[derive(Default)]
struct FakeState {
    refuse_viewer: bool,
    tickets: Vec<Result<Vec<Ticket>, LinearError>>,
    details: HashMap<String, TicketDetail>,
}

#[derive(Default, Clone)]
struct FakeLinear(Arc<Mutex<FakeState>>);

impl LinearApi for FakeLinear {
    fn viewer<'a>(&'a self, _: &'a str) -> BoxFuture<'a, Result<LinearAccount, LinearError>> {
        let refused = self.0.lock().unwrap().refuse_viewer;
        Box::pin(async move {
            if refused {
                return Err(LinearError::Refused);
            }
            Ok(LinearAccount {
                id: "u1".into(),
                name: "Sam Example".into(),
                email: "sam@example.com".into(),
            })
        })
    }
    fn teams<'a>(&'a self, _: &'a str) -> BoxFuture<'a, Result<Vec<LinearTeam>, LinearError>> {
        Box::pin(async {
            Ok(vec![LinearTeam {
                id: "t1".into(),
                key: "SHE".into(),
                name: "ShelfTech".into(),
            }])
        })
    }
    fn filters<'a>(
        &'a self,
        _: &'a str,
        _: &'a str,
    ) -> BoxFuture<'a, Result<LinearTeamFilters, LinearError>> {
        Box::pin(async {
            Ok(LinearTeamFilters {
                projects: vec![],
                labels: vec![],
            })
        })
    }
    fn tickets<'a>(
        &'a self,
        _: &'a str,
        _: &'a ProjectLinearLink,
    ) -> BoxFuture<'a, Result<Vec<Ticket>, LinearError>> {
        let mut state = self.0.lock().unwrap();
        let next = if state.tickets.len() > 1 {
            state.tickets.remove(0)
        } else {
            state.tickets[0].clone()
        };
        Box::pin(async move { next })
    }
    fn ticket<'a>(
        &'a self,
        _: &'a str,
        identifier: &'a str,
    ) -> BoxFuture<'a, Result<Option<TicketDetail>, LinearError>> {
        let found = self.0.lock().unwrap().details.get(identifier).cloned();
        Box::pin(async move { Ok(found) })
    }
}

#[derive(Default, Clone)]
struct Keys(Arc<Mutex<HashMap<String, String>>>);

impl LinearKeys for Keys {
    fn read(&self, id: &str) -> std::io::Result<Option<String>> {
        Ok(self.0.lock().unwrap().get(id).cloned())
    }
    fn write(&self, id: &str, key: &str) -> std::io::Result<()> {
        self.0.lock().unwrap().insert(id.into(), key.into());
        Ok(())
    }
    fn delete(&self, id: &str) -> std::io::Result<()> {
        self.0.lock().unwrap().remove(id);
        Ok(())
    }
}

pub fn ticket(id: &str, updated: &str) -> Ticket {
    Ticket {
        identifier: id.into(),
        title: format!("Fix {id}"),
        state: "Todo".into(),
        assignee: None,
        updated_at: updated.into(),
        url: format!("https://linear.app/x/issue/{id}"),
    }
}

struct World {
    _root: TempRoot,
    linear: Arc<Linear>,
    fake: FakeLinear,
    keys: Keys,
}

const KEY: &str = "lin_api_example_key_0123456789";

fn world() -> World {
    let root = TempRoot::new();
    let db = test_db(&root.0);
    db.execute(
        "INSERT INTO project_repositories (id, path, common_dir, name, created_at) VALUES ('r1', '/r1', '/r1/.git', 'r1', '2026-12-07')",
        [],
    )
    .unwrap();
    db.execute(
        "INSERT INTO projects (id, repository_id, state, revision, data) VALUES ('p1', 'r1', 'idle', 1, '{}')",
        [],
    )
    .unwrap();
    let fake = FakeLinear::default();
    fake.0.lock().unwrap().tickets = vec![Ok(vec![
        ticket("SHE-2", "2026-12-06"),
        ticket("SHE-1", "2026-12-01"),
    ])];
    let keys = Keys::default();
    let linear = Linear::new(
        Arc::new(Mutex::new(db)),
        Arc::new(fake.clone()),
        Arc::new(keys.clone()),
    );
    World {
        _root: root,
        linear,
        fake,
        keys,
    }
}

fn link() -> ProjectLinearLink {
    ProjectLinearLink {
        account_id: "u1".into(),
        team_id: "t1".into(),
        project_ids: vec![],
        label_ids: vec![],
    }
}

async fn linked() -> World {
    let w = world();
    w.linear.add_account(KEY).await.unwrap();
    w.linear.set_link("p1", Some(link())).await.unwrap();
    w
}

#[tokio::test]
async fn adding_checks_the_key_with_linear_first() {
    let w = world();
    let account = w.linear.add_account(KEY).await.unwrap();
    assert_eq!(account.id, "u1");
    assert_eq!(w.keys.read("u1").unwrap().as_deref(), Some(KEY));
    assert_eq!(w.linear.accounts().unwrap(), [account]);
}

#[tokio::test]
async fn a_refused_key_is_not_kept() {
    let w = world();
    w.fake.0.lock().unwrap().refuse_viewer = true;
    let error = w.linear.add_account(KEY).await.unwrap_err();
    assert_eq!(error.code, ErrorCode::BadParams);
    assert_eq!(
        error.message,
        "Linear refused this account's key. Add it again in Settings, Accounts."
    );
    assert!(w.keys.0.lock().unwrap().is_empty());
    assert!(w.linear.accounts().unwrap().is_empty());
}

#[tokio::test]
async fn a_link_reads_its_tickets_at_once() {
    let w = linked().await;
    let state = w.linear.state("p1").unwrap().linear.expect("linked");
    assert_eq!(
        (state.team_key.as_str(), state.team_name.as_str()),
        ("SHE", "ShelfTech")
    );
    assert_eq!(state.watching, 2);
    assert!(state.read_at.is_some() && state.problem.is_none());
    assert_eq!(w.linear.watched("p1").unwrap().tickets.len(), 2);
}

#[tokio::test]
async fn a_link_to_a_team_the_account_lacks_is_refused() {
    let w = world();
    w.linear.add_account(KEY).await.unwrap();
    let error = w
        .linear
        .set_link(
            "p1",
            Some(ProjectLinearLink {
                team_id: "t9".into(),
                ..link()
            }),
        )
        .await
        .unwrap_err();
    assert_eq!(error.message, "That team isn't in this Linear account.");
}

#[tokio::test]
async fn removing_an_account_disconnects_its_projects() {
    let w = linked().await;
    w.linear.remove_account("u1").unwrap();
    assert_eq!(w.linear.state("p1").unwrap().linear, None);
    assert!(w.linear.watched("p1").is_none());
    assert!(w.keys.0.lock().unwrap().is_empty());
}

#[tokio::test]
async fn a_failed_refresh_keeps_the_last_tickets() {
    let w = linked().await;
    w.fake.0.lock().unwrap().tickets = vec![Err(LinearError::Unreachable("no network".into()))];
    w.linear.refresh_all().await;
    let watched = w.linear.watched("p1").unwrap();
    assert_eq!(watched.tickets.len(), 2, "the last tickets stay");
    assert_eq!(
        watched.problem.as_deref(),
        Some("Linear couldn't be reached: no network")
    );
}

#[tokio::test]
async fn a_later_refusal_is_said_on_the_project() {
    let w = linked().await;
    w.fake.0.lock().unwrap().tickets = vec![Err(LinearError::Refused)];
    w.linear.refresh("p1").await;
    assert_eq!(
        w.linear
            .state("p1")
            .unwrap()
            .linear
            .unwrap()
            .problem
            .as_deref(),
        Some("Linear refused this account's key. Add it again in Settings, Accounts.")
    );
}

#[tokio::test]
async fn no_answer_ever_carries_the_key() {
    let w = linked().await;
    let said = format!(
        "{:?}{:?}{:?}{:?}",
        w.linear.accounts().unwrap(),
        w.linear.state("p1").unwrap(),
        w.linear.teams("u1").await.unwrap(),
        w.linear.watched("p1").map(|watched| watched.tickets),
    );
    assert!(!said.contains(KEY));
}
