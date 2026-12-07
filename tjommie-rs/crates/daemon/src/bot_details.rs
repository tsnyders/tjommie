//! Agent details (many-agents plan, task 3): each agent's thinking level and the Paseo profile it came from, in the
//! `bot_details` side table (migration 18), so the strict `Bot` never changes.

use rusqlite::{Connection, OptionalExtension as _, params};

use crate::server::RpcError;
use protocol::ErrorCode;
use protocol::bot_details::{BotDetails, Effort};

fn effort_of(stored: Option<String>) -> Option<Effort> {
    stored.and_then(|word| serde_json::from_value(serde_json::Value::String(word)).ok())
}

fn read(row: &rusqlite::Row<'_>) -> rusqlite::Result<BotDetails> {
    Ok(BotDetails {
        bot_id: row.get(0)?,
        effort: effort_of(row.get(1)?),
        paseo_id: row.get(2)?,
    })
}

/// `bots.details`: every agent that has any.
pub fn all(db: &Connection) -> Result<Vec<BotDetails>, RpcError> {
    let mut statement =
        db.prepare("SELECT bot_id, effort, paseo_id FROM bot_details ORDER BY bot_id")?;
    let rows = statement.query_map([], read)?;
    Ok(rows.collect::<rusqlite::Result<_>>()?)
}

/// One agent's details, if it has any.
pub fn of(db: &Connection, bot_id: &str) -> Result<Option<BotDetails>, RpcError> {
    Ok(db
        .query_row(
            "SELECT bot_id, effort, paseo_id FROM bot_details WHERE bot_id = ?1",
            [bot_id],
            read,
        )
        .optional()?)
}

/// `bots.setDetails`: keeps them; both absent removes them. An unknown agent is refused.
pub fn set(db: &Connection, details: &BotDetails) -> Result<(), RpcError> {
    let known: Option<String> = db
        .query_row(
            "SELECT id FROM bots WHERE id = ?1",
            [&details.bot_id],
            |row| row.get(0),
        )
        .optional()?;
    if known.is_none() {
        return Err(RpcError::new(ErrorCode::NotFound, "Agent not found"));
    }
    if details.effort.is_none() && details.paseo_id.is_none() {
        db.execute(
            "DELETE FROM bot_details WHERE bot_id = ?1",
            [&details.bot_id],
        )?;
        return Ok(());
    }
    db.execute(
        "INSERT INTO bot_details (bot_id, effort, paseo_id) VALUES (?1, ?2, ?3) \
         ON CONFLICT(bot_id) DO UPDATE SET effort = excluded.effort, paseo_id = excluded.paseo_id",
        params![
            details.bot_id,
            details.effort.map(Effort::as_str),
            details.paseo_id
        ],
    )?;
    Ok(())
}
