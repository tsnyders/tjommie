//! `turn-notices.ts`: the phone notice a finished turn earns, once its whole chain is done.

use protocol::wire::Notify;
use rusqlite::{Connection, OptionalExtension};

use crate::bots::get_stored_bot;
use crate::queue::{WorkItem, WorkSource, get_work_item};
use crate::server::RpcError;

pub use crate::runner::{TurnOutcome, TurnResult};

/// The agent's question in this conversation that the person has not answered yet: its text and when it was asked.
/// In a room only a message sent to this agent answers it, since another agent may have asked something too.
pub(crate) fn open_question(
    db: &Connection,
    bot_id: &str,
    conversation_id: &str,
) -> Result<Option<(String, String)>, RpcError> {
    Ok(db
        .query_row(
            "SELECT json_extract(data, '$.question.text'), created_at FROM messages
                 WHERE conversation_id = ?1 AND author = ?2 AND json_extract(data, '$.question.text') IS NOT NULL
                   AND seq > COALESCE((SELECT answer.seq FROM messages answer
                         WHERE answer.conversation_id = ?1 AND answer.author = 'you'
                           AND (NOT EXISTS(SELECT 1 FROM conversations WHERE id = ?1 AND kind = 'room')
                             OR EXISTS(SELECT 1 FROM work_items WHERE message_id = answer.id AND bot_id = ?2))
                         ORDER BY answer.seq DESC LIMIT 1), 0)
                 ORDER BY seq DESC LIMIT 1",
            [conversation_id, bot_id],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .optional()?)
}

/// The text of the question this turn asked, when it is still open. One left from an earlier turn was announced then.
pub(crate) fn asked_in_turn(db: &Connection, item: &WorkItem) -> Result<Option<String>, RpcError> {
    let Some((text, asked_at)) = open_question(db, &item.bot_id, &item.conversation_id)? else {
        return Ok(None);
    };
    let in_turn: bool = db.query_row(
        "SELECT EXISTS(SELECT 1 FROM work_items WHERE id = ?1 AND started_at <= ?2)",
        [&item.id, &asked_at],
        |row| row.get(0),
    )?;
    Ok(in_turn.then_some(text))
}

pub fn turn_notice(
    db: &Connection,
    item: &WorkItem,
    result: &TurnResult,
) -> Result<Option<Notify>, RpcError> {
    // Before the checks below: the person is needed now, also by a routine or while others in the chain still work.
    let question = match result.outcome {
        TurnOutcome::Done => asked_in_turn(db, item)?,
        _ => None,
    };
    if let Some(question) = question {
        let bot = get_stored_bot(db, &item.bot_id)?;
        let title = format!("{} is waiting for you", bot.name);
        let body = question.chars().take(140).collect();
        return Ok(Some(match room_name(db, &item.conversation_id)? {
            Some(_) => Notify::Done {
                bot_id: bot.id,
                title,
                body,
                room_id: Some(item.conversation_id.clone()),
            },
            None => Notify::Approval {
                bot_id: bot.id,
                title,
                body,
                approval_id: None,
            },
        }));
    }
    if matches!(item.source, WorkSource::Routine | WorkSource::BotRequest)
        || result.outcome == TurnOutcome::Interrupted
    {
        return Ok(None);
    }
    // A chain can be assigned during the turn, so a done turn reads it again.
    let chain_id = match (result.outcome, &item.chain_id) {
        (TurnOutcome::Done, Some(chain_id)) => Some(chain_id.clone()),
        (TurnOutcome::Done, None) => get_work_item(db, &item.id)?.chain_id,
        _ => None,
    };
    if let Some(chain_id) = chain_id {
        let busy: bool = db.query_row(
            "SELECT EXISTS(SELECT 1 FROM work_items WHERE chain_id = ?1 AND id <> ?2 AND status IN ('queued', 'running'))
                 OR EXISTS(SELECT 1 FROM work_items WHERE chain_id = ?1 AND routine_run_id IS NOT NULL)
                 OR EXISTS(SELECT 1 FROM exchanges WHERE chain_id = ?1 AND status = 'waiting')",
            [&chain_id, &item.id],
            |row| row.get(0),
        )?;
        if busy {
            return Ok(None);
        }
    }
    let bot = get_stored_bot(db, &item.bot_id)?;
    let room = room_name(db, &item.conversation_id)?;
    let room_id = room.as_ref().map(|_| item.conversation_id.clone());
    Ok(Some(match result.outcome {
        TurnOutcome::Failed => Notify::Failed {
            title: format!("{} ran into a problem", bot.name),
            body: result
                .error
                .clone()
                .unwrap_or_else(|| "Something went wrong.".into()),
            bot_id: bot.id,
            room_id,
        },
        _ => Notify::Done {
            title: room.map_or_else(
                || format!("{} is done", bot.name),
                |room| format!("Done in {room}"),
            ),
            body: result
                .text
                .as_deref()
                .unwrap_or_default()
                .chars()
                .take(140)
                .collect(),
            bot_id: bot.id,
            room_id,
        },
    }))
}

fn room_name(db: &Connection, conversation_id: &str) -> Result<Option<String>, RpcError> {
    Ok(db
        .query_row(
            "SELECT name FROM conversations WHERE id = ?1 AND kind = 'room'",
            [conversation_id],
            |row| row.get(0),
        )
        .optional()?)
}
