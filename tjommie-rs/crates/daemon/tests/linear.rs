//! Linear per project, tasks 3 and 4: the Linear service (accounts, links, the watched tickets) and what agents read. A
//! fake Linear and in-memory keys; sample data is invented.

#[path = "common/mod.rs"]
mod common;

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use common::{TempRoot, test_db};
use daemon::linear::{Linear, LinearKeys, Watched, brief_block};
use daemon::linear_api::{LinearApi, LinearError, Ticket, TicketDetail};
use futures_util::future::BoxFuture;
use protocol::ErrorCode;
use protocol::linear::{LinearAccount, LinearTeam, LinearTeamFilters, ProjectLinearLink};

#[derive(Default)]
struct FakeState {
    /// When set, a tickets read waits until it is notified.
    gate: Option<Arc<tokio::sync::Notify>>,
    /// How many tickets reads have started.
    reads: usize,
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
        let gate = state.gate.clone();
        state.reads += 1;
        Box::pin(async move {
            if let Some(gate) = gate {
                gate.notified().await;
            }
            next
        })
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
struct Keys(
    Arc<Mutex<HashMap<String, String>>>,
    Arc<std::sync::atomic::AtomicBool>,
);

impl LinearKeys for Keys {
    fn read(&self, id: &str) -> std::io::Result<Option<String>> {
        Ok(self.0.lock().unwrap().get(id).cloned())
    }
    fn write(&self, id: &str, key: &str) -> std::io::Result<()> {
        self.0.lock().unwrap().insert(id.into(), key.into());
        Ok(())
    }
    fn delete(&self, id: &str) -> std::io::Result<()> {
        if self.1.load(std::sync::atomic::Ordering::SeqCst) {
            return Err(std::io::Error::other("Keychain is locked"));
        }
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

// ---- task 4: what agents read ----

#[test]
fn the_brief_lists_up_to_20_tickets() {
    let mut tickets: Vec<Ticket> = (1..=25)
        .map(|n| ticket(&format!("SHE-{n}"), "2026-12-06"))
        .collect();
    tickets[0].state = "In Progress".into();
    tickets[0].assignee = Some("Sam Example".into());
    let watched = Watched {
        team_key: "SHE".into(),
        tickets,
        read_at: Some("2026-12-07T10:00:00.000Z".into()),
        problem: None,
    };
    let block = brief_block(&watched);
    let lines: Vec<&str> = block.lines().collect();
    assert_eq!(lines[0], "Linear tickets (SHE):");
    assert_eq!(lines[1], "- SHE-1 [In Progress] Fix SHE-1 — Sam Example");
    assert_eq!(lines[2], "- SHE-2 [Todo] Fix SHE-2 — unassigned");
    assert_eq!(
        lines.iter().filter(|line| line.starts_with("- ")).count(),
        20
    );
    assert!(block.contains("and 5 more"), "{block}");
    assert!(
        block.ends_with("Read one in full with the linear_ticket tool."),
        "{block}"
    );
    assert!(block.chars().count() <= 1500);
    let none = Watched {
        team_key: "SHE".into(),
        tickets: vec![],
        read_at: Some("2026-12-07T10:00:00.000Z".into()),
        problem: None,
    };
    assert_eq!(brief_block(&none), "Linear tickets (SHE): none open.");
}

#[tokio::test]
async fn tools_say_when_there_is_no_link() {
    let w = world();
    assert_eq!(
        w.linear.tickets_text(None),
        "This project has no Linear connection."
    );
    assert_eq!(
        w.linear.tickets_text(Some("p1")),
        "This project has no Linear connection."
    );
    assert_eq!(
        w.linear.ticket_text(Some("p1"), "SHE-1").await,
        Err("This project has no Linear connection.".to_owned())
    );
}

#[tokio::test]
async fn linear_tickets_lists_every_watched_ticket() {
    let w = linked().await;
    let text = w.linear.tickets_text(Some("p1"));
    assert_eq!(
        text,
        "- SHE-2 [Todo] Fix SHE-2 — unassigned\n- SHE-1 [Todo] Fix SHE-1 — unassigned"
    );
}

fn detail(team: &str) -> TicketDetail {
    TicketDetail {
        ticket: Ticket {
            assignee: Some("Sam Example".into()),
            ..ticket("SHE-2", "2026-12-06")
        },
        team_id: team.into(),
        description: "The till prints twice.".into(),
        labels: vec!["Bug".into()],
        comments: vec![daemon::linear_api::Comment {
            author: "Ann Example".into(),
            created_at: "2026-12-06T11:00:00.000Z".into(),
            body: "Seen at store 4.".into(),
        }],
        more_comments: false,
    }
}

#[tokio::test]
async fn linear_ticket_reads_one_in_full() {
    let w = linked().await;
    w.fake
        .0
        .lock()
        .unwrap()
        .details
        .insert("SHE-2".into(), detail("t1"));
    let text = w.linear.ticket_text(Some("p1"), " SHE-2 ").await.unwrap();
    for part in [
        "SHE-2: Fix SHE-2",
        "Status: Todo",
        "Assignee: Sam Example",
        "Labels: Bug",
        "https://linear.app/x/issue/SHE-2",
        "The till prints twice.",
        "Ann Example (2026-12-06): Seen at store 4.",
    ] {
        assert!(text.contains(part), "{part} in {text}");
    }
}

#[tokio::test]
async fn a_ticket_of_another_team_is_refused() {
    let w = linked().await;
    w.fake
        .0
        .lock()
        .unwrap()
        .details
        .insert("OPS-9".into(), detail("t9"));
    assert_eq!(
        w.linear.ticket_text(Some("p1"), "OPS-9").await,
        Err("That ticket isn't in this project's Linear team.".to_owned())
    );
}

// ---- final review fixes ----

/// A refresh still waiting on Linear when the project is disconnected doesn't bring its tickets back.
#[tokio::test]
async fn a_refresh_that_lands_after_a_disconnect_is_dropped() {
    let w = linked().await;
    let gate = Arc::new(tokio::sync::Notify::new());
    w.fake.0.lock().unwrap().gate = Some(gate.clone());
    let refreshing = {
        let linear = w.linear.clone();
        tokio::spawn(async move { linear.refresh("p1").await })
    };
    // Wait until the refresh is waiting on Linear.
    let started = w.fake.0.lock().unwrap().reads;
    while w.fake.0.lock().unwrap().reads == started {
        tokio::task::yield_now().await;
    }
    w.fake.0.lock().unwrap().gate = None;
    w.linear.set_link("p1", None).await.unwrap();
    gate.notify_one();
    refreshing.await.unwrap();
    assert!(
        w.linear.watched("p1").is_none(),
        "the late answer is dropped"
    );
    assert_eq!(
        w.linear.tickets_text(Some("p1")),
        "This project has no Linear connection."
    );
}

/// The key never reaches an agent, even when Linear's own text holds it.
#[tokio::test]
async fn the_key_is_hidden_from_tickets_and_refused_in_a_full_ticket() {
    let w = world();
    let leaky = Ticket {
        title: format!("Rotate {KEY} today"),
        ..ticket("SHE-3", "2026-12-07")
    };
    w.fake.0.lock().unwrap().tickets = vec![Ok(vec![leaky])];
    w.linear.add_account(KEY).await.unwrap();
    w.linear.set_link("p1", Some(link())).await.unwrap();
    assert!(!w.linear.tickets_text(Some("p1")).contains(KEY));
    let watched = w.linear.watched("p1").unwrap();
    assert!(!brief_block(&watched).contains(KEY));
    let mut leaked = detail("t1");
    leaked.description = format!("The key is {KEY}");
    w.fake
        .0
        .lock()
        .unwrap()
        .details
        .insert("SHE-2".into(), leaked);
    assert_eq!(
        w.linear.ticket_text(Some("p1"), "SHE-2").await,
        Err("That ticket holds this Linear account's key, so Tjommie won't show it. Remove the key from the ticket in Linear.".to_owned())
    );
}

/// A key Keychain won't delete leaves the account and its projects as they were, to try again.
#[tokio::test]
async fn a_key_that_cant_be_deleted_changes_nothing() {
    let w = linked().await;
    w.keys.1.store(true, std::sync::atomic::Ordering::SeqCst);
    assert!(w.linear.remove_account("u1").is_err());
    assert_eq!(w.linear.accounts().unwrap().len(), 1);
    assert!(w.linear.state("p1").unwrap().linear.is_some());
    assert!(w.linear.watched("p1").is_some());
}

// ---- completion review fixes ----

/// Agents aren't told "none open" when Linear simply hasn't been read: before the first read, or when it failed.
#[tokio::test]
async fn unread_tickets_are_not_called_none() {
    let w = world();
    w.linear.add_account(KEY).await.unwrap();
    w.fake.0.lock().unwrap().tickets = vec![Err(LinearError::Unreachable("no network".into()))];
    w.linear.set_link("p1", Some(link())).await.unwrap();
    let watched = w.linear.watched("p1").unwrap();
    assert_eq!(
        brief_block(&watched),
        "Linear tickets (SHE): not read yet (Linear couldn't be reached: no network)."
    );
    assert_eq!(
        w.linear.tickets_text(Some("p1")),
        "SHE's tickets couldn't be read yet: Linear couldn't be reached: no network"
    );
    // A daemon just started, before its first read.
    let fresh = Linear::new(
        w.linear.db_handle(),
        Arc::new(w.fake.clone()),
        Arc::new(w.keys.clone()),
    );
    assert_eq!(
        fresh.tickets_text(Some("p1")),
        "This project's Linear tickets haven't been read yet. Try again in a minute."
    );
}

/// "Add it again" replaces a refused key: the same Linear account added again keeps the new key and reads its projects.
#[tokio::test]
async fn adding_an_account_again_replaces_its_key() {
    let w = linked().await;
    let newer = "lin_api_newer_example_key_9876543210";
    let account = w.linear.add_account(newer).await.unwrap();
    assert_eq!(account.id, "u1");
    assert_eq!(w.keys.read("u1").unwrap().as_deref(), Some(newer));
    assert_eq!(w.linear.accounts().unwrap().len(), 1);
    assert!(
        w.linear.state("p1").unwrap().linear.is_some(),
        "its projects stay linked"
    );
}
