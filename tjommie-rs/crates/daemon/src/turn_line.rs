//! The turn limit (many-agents plan, task 1): how many agent turns run at once, kept in the settings table under
//! `turnLimit`. The line itself lives in the runner.

use rusqlite::{Connection, OptionalExtension as _, params};

use crate::server::RpcError;
use protocol::ErrorCode;

pub const DEFAULT_TURN_LIMIT: u32 = 3;
pub const MAX_TURN_LIMIT: u32 = 10;
const KEY: &str = "turnLimit";

/// The stored limit, or 3.
pub fn get_turn_limit(db: &Connection) -> Result<u32, RpcError> {
    let stored: Option<String> = db
        .query_row("SELECT value FROM settings WHERE key = ?1", [KEY], |row| {
            row.get(0)
        })
        .optional()?;
    Ok(stored
        .and_then(|value| value.parse::<u32>().ok())
        .filter(|limit| (1..=MAX_TURN_LIMIT).contains(limit))
        .unwrap_or(DEFAULT_TURN_LIMIT))
}

/// Keeps `limit`, between 1 and 10.
pub fn set_turn_limit(db: &Connection, limit: u32) -> Result<(), RpcError> {
    if !(1..=MAX_TURN_LIMIT).contains(&limit) {
        return Err(RpcError::new(
            ErrorCode::BadParams,
            "Choose between 1 and 10 agents",
        ));
    }
    db.execute(
        "INSERT INTO settings (key, value) VALUES (?1, ?2) ON CONFLICT(key) DO UPDATE SET value = excluded.value",
        params![KEY, limit.to_string()],
    )?;
    Ok(())
}
