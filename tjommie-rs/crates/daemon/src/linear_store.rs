//! Linear per project, task 1: Linear accounts and each project's link, in their side tables (migration 19). The keys
//! live in the credential store (`Namespace::linear_target`), never here.

use rusqlite::{Connection, OptionalExtension as _, params};

use crate::ids::now_iso;
use crate::server::RpcError;
use protocol::ErrorCode;
use protocol::linear::{LinearAccount, ProjectLinearLink};

/// A project's link as kept: what it watches, and the team's key and name as Linear gave them.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StoredLink {
    pub project_id: String,
    pub link: ProjectLinearLink,
    pub team_key: String,
    pub team_name: String,
}

/// Every Linear account, oldest first.
pub fn accounts(db: &Connection) -> Result<Vec<LinearAccount>, RpcError> {
    let mut statement =
        db.prepare("SELECT id, name, email FROM linear_accounts ORDER BY created_at, id")?;
    let rows = statement.query_map([], |row| {
        Ok(LinearAccount {
            id: row.get(0)?,
            name: row.get(1)?,
            email: row.get(2)?,
        })
    })?;
    Ok(rows.collect::<rusqlite::Result<_>>()?)
}

/// Keeps an account; the same Linear account twice is refused.
pub fn insert_account(db: &Connection, account: &LinearAccount) -> Result<(), RpcError> {
    let known: Option<String> = db
        .query_row(
            "SELECT id FROM linear_accounts WHERE id = ?1",
            [&account.id],
            |row| row.get(0),
        )
        .optional()?;
    if known.is_some() {
        return Err(RpcError::new(
            ErrorCode::BadParams,
            "That Linear account is already added.",
        ));
    }
    db.execute(
        "INSERT INTO linear_accounts (id, name, email, created_at) VALUES (?1, ?2, ?3, ?4)",
        params![account.id, account.name, account.email, now_iso()],
    )?;
    Ok(())
}

/// Removes an account; the projects linked to it lose their link with it.
pub fn delete_account(db: &Connection, id: &str) -> Result<(), RpcError> {
    db.execute("DELETE FROM linear_accounts WHERE id = ?1", [id])?;
    Ok(())
}

fn read_link(row: &rusqlite::Row<'_>) -> rusqlite::Result<StoredLink> {
    let list = |text: String| serde_json::from_str::<Vec<String>>(&text).unwrap_or_default();
    Ok(StoredLink {
        project_id: row.get(0)?,
        link: ProjectLinearLink {
            account_id: row.get(1)?,
            team_id: row.get(2)?,
            project_ids: list(row.get(5)?),
            label_ids: list(row.get(6)?),
        },
        team_key: row.get(3)?,
        team_name: row.get(4)?,
    })
}

const LINK_COLUMNS: &str =
    "project_id, account_id, team_id, team_key, team_name, project_ids, label_ids";

pub fn link_of(db: &Connection, project_id: &str) -> Result<Option<StoredLink>, RpcError> {
    Ok(db
        .query_row(
            &format!("SELECT {LINK_COLUMNS} FROM project_linear WHERE project_id = ?1"),
            [project_id],
            read_link,
        )
        .optional()?)
}

pub fn links(db: &Connection) -> Result<Vec<StoredLink>, RpcError> {
    let mut statement = db.prepare(&format!(
        "SELECT {LINK_COLUMNS} FROM project_linear ORDER BY project_id"
    ))?;
    let rows = statement.query_map([], read_link)?;
    Ok(rows.collect::<rusqlite::Result<_>>()?)
}

/// Keeps a project's link, or removes it.
pub fn set_link(
    db: &Connection,
    project_id: &str,
    link: Option<&StoredLink>,
) -> Result<(), RpcError> {
    let Some(link) = link else {
        db.execute(
            "DELETE FROM project_linear WHERE project_id = ?1",
            [project_id],
        )?;
        return Ok(());
    };
    let json = |ids: &[String]| serde_json::to_string(ids).unwrap_or_else(|_| "[]".into());
    db.execute(
        &format!(
            "INSERT INTO project_linear ({LINK_COLUMNS}) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7) \
             ON CONFLICT(project_id) DO UPDATE SET account_id = excluded.account_id, team_id = excluded.team_id, \
             team_key = excluded.team_key, team_name = excluded.team_name, project_ids = excluded.project_ids, \
             label_ids = excluded.label_ids"
        ),
        params![
            project_id,
            link.link.account_id,
            link.link.team_id,
            link.team_key,
            link.team_name,
            json(&link.link.project_ids),
            json(&link.link.label_ids)
        ],
    )?;
    Ok(())
}
