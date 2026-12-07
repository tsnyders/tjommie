//! Linear per project, task 1: Linear accounts and project links in their side tables (migration 19).

#[path = "common/mod.rs"]
mod common;

use common::{TempRoot, test_db};
use daemon::linear_store::{
    StoredLink, accounts, delete_account, insert_account, link_of, links, set_link,
};
use protocol::ErrorCode;
use protocol::linear::{LinearAccount, ProjectLinearLink};
use rusqlite::Connection;

fn account(id: &str) -> LinearAccount {
    LinearAccount {
        id: id.into(),
        name: "Sam Example".into(),
        email: "sam@example.com".into(),
    }
}

fn project(db: &Connection, id: &str) {
    db.execute(
        "INSERT OR IGNORE INTO project_repositories (id, path, common_dir, name, created_at) VALUES ('r1', '/r1', '/r1/.git', 'r1', '2026-12-07')",
        [],
    )
    .unwrap();
    db.execute(
        "INSERT INTO projects (id, repository_id, state, revision, data) VALUES (?1, 'r1', 'idle', 1, '{}')",
        [id],
    )
    .unwrap();
}

fn link(project_id: &str, account_id: &str) -> StoredLink {
    StoredLink {
        project_id: project_id.into(),
        link: ProjectLinearLink {
            account_id: account_id.into(),
            team_id: "t1".into(),
            project_ids: vec!["lp1".into()],
            label_ids: vec![],
        },
        team_key: "SHE".into(),
        team_name: "ShelfTech".into(),
    }
}

#[test]
fn accounts_are_kept_listed_and_refused_twice() {
    let root = TempRoot::new();
    let db = test_db(&root.0);
    insert_account(&db, &account("u1")).unwrap();
    assert_eq!(accounts(&db).unwrap(), [account("u1")]);
    let error = insert_account(&db, &account("u1")).unwrap_err();
    assert_eq!(error.code, ErrorCode::BadParams);
    assert_eq!(error.message, "That Linear account is already added.");
}

#[test]
fn a_link_is_kept_and_cleared() {
    let root = TempRoot::new();
    let db = test_db(&root.0);
    insert_account(&db, &account("u1")).unwrap();
    project(&db, "p1");
    set_link(&db, "p1", Some(&link("p1", "u1"))).unwrap();
    assert_eq!(link_of(&db, "p1").unwrap(), Some(link("p1", "u1")));
    assert_eq!(links(&db).unwrap(), [link("p1", "u1")]);
    set_link(&db, "p1", None).unwrap();
    assert_eq!(link_of(&db, "p1").unwrap(), None);
}

#[test]
fn removing_an_account_drops_its_links() {
    let root = TempRoot::new();
    let db = test_db(&root.0);
    insert_account(&db, &account("u1")).unwrap();
    project(&db, "p1");
    set_link(&db, "p1", Some(&link("p1", "u1"))).unwrap();
    delete_account(&db, "u1").unwrap();
    assert!(accounts(&db).unwrap().is_empty());
    assert_eq!(link_of(&db, "p1").unwrap(), None);
}

#[test]
fn deleting_a_project_drops_its_link() {
    let root = TempRoot::new();
    let db = test_db(&root.0);
    insert_account(&db, &account("u1")).unwrap();
    project(&db, "p1");
    set_link(&db, "p1", Some(&link("p1", "u1"))).unwrap();
    db.execute("DELETE FROM projects WHERE id = 'p1'", [])
        .unwrap();
    assert!(links(&db).unwrap().is_empty());
}
