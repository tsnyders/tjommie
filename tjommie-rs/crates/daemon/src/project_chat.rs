//! The project chat: the short brief a project's agents get before each turn from the owner's own chat, so the chat
//! already knows the project. It is rebuilt every turn (never stale) and goes before the turn text, outside the
//! session's instructions, so it never restarts the session (the runner's `turn_note`).

use protocol::model::Provider;
use protocol::projects::{Project, ProjectRole, ProjectState, TaskState};
use rusqlite::{Connection, OptionalExtension as _, params};

use crate::bots::get_stored_bot;
use crate::queue::{WorkItem, WorkSource};
use crate::runner::TaskExecutionContext;
use crate::server::RpcError;
use crate::tasks::Tasks;

/// The brief's longest, in characters; past it the brief ends at a whole line.
const MOST: usize = 1500;
/// How many open tasks it names; the rest are counted.
const TASKS: usize = 15;

/// The active project `bot_id` is a member of. An agent is in at most one (`Projects::members` refuses a second).
pub fn active_project_of(db: &Connection, bot_id: &str) -> Result<Option<Project>, RpcError> {
    let data: Option<String> = db
        .query_row(
            "SELECT projects.data FROM projects JOIN project_members ON project_members.project_id = projects.id
             WHERE project_members.bot_id = ?1 AND project_members.active = 1 LIMIT 1",
            [bot_id],
            |row| row.get(0),
        )
        .optional()?;
    let project = data
        .map(|data| serde_json::from_str::<Project>(&data))
        .transpose()
        .map_err(|error| RpcError::new(protocol::ErrorCode::Internal, error.to_string()))?;
    Ok(project.filter(|project| project.state == ProjectState::Active))
}

/// The runner's turn note for a turn from the owner's own chat (not a task, room, routine or another agent's turn): a
/// waiting hand-over's conversation, then the brief of the agent's project, whichever there are. A part that fails to
/// build is logged and the turn goes without it.
pub fn turn_note(
    db: &Connection,
    tasks: &Tasks,
    bot_id: &str,
    item: &WorkItem,
    execution: Option<&TaskExecutionContext>,
) -> Option<String> {
    if item.source != WorkSource::You || execution.is_some() {
        return None;
    }
    let logged = |part: &str, error: RpcError| {
        eprintln!("Tjommie: the {part} failed: {}", error.message);
    };
    let hand = read_hand_over(db, bot_id, &item.id).unwrap_or_else(|error| {
        logged("hand-over", error);
        None
    });
    let brief = match active_project_of(db, bot_id) {
        Ok(Some(project)) => brief(db, tasks, &project, bot_id)
            .map_err(|error| logged("project brief", error))
            .ok(),
        Ok(None) => None,
        Err(error) => {
            logged("project brief", error);
            None
        }
    };
    let parts: Vec<String> = [hand, brief].into_iter().flatten().collect();
    (!parts.is_empty()).then(|| parts.join("\n\n"))
}

/// How long a hand-over waits for its agent's next answer.
const HAND_OVER_FOR: jiff::SignedDuration = jiff::SignedDuration::from_hours(2);
/// How many of the other chat's messages a hand-over carries, and in how many characters at most.
const HAND_OVER_MESSAGES: u32 = 12;
const HAND_OVER_MOST: usize = 3000;

/// `chat.handOver`: `bot_id`'s next answer in its own chat first reads `from_bot_id`'s recent conversation.
pub fn hand_over(db: &Connection, bot_id: &str, from_bot_id: &str) -> Result<(), RpcError> {
    get_stored_bot(db, bot_id)?;
    get_stored_bot(db, from_bot_id)?;
    db.execute(
        "INSERT INTO chat_handovers (bot_id, from_bot_id, created_at) VALUES (?1, ?2, ?3)
         ON CONFLICT(bot_id) DO UPDATE SET from_bot_id = excluded.from_bot_id, created_at = excluded.created_at",
        params![bot_id, from_bot_id, crate::ids::now_iso()],
    )?;
    // A new hand-over belongs to no turn yet.
    db.execute(
        "DELETE FROM chat_handover_reads WHERE bot_id = ?1",
        [bot_id],
    )?;
    Ok(())
}

/// The waiting hand-over's block for the turn `reader` (a work item's id), which then owns it: only that turn's good
/// end uses it up (`turn_finished`), so a turn that started earlier can't take a newer hand-over with it.
fn read_hand_over(db: &Connection, bot_id: &str, reader: &str) -> Result<Option<String>, RpcError> {
    let block = hand_over_block(db, bot_id)?;
    if block.is_some() {
        db.execute(
            "INSERT INTO chat_handover_reads (bot_id, read_by) VALUES (?1, ?2)
             ON CONFLICT(bot_id) DO UPDATE SET read_by = excluded.read_by",
            [bot_id, reader],
        )?;
    }
    Ok(block)
}

/// The waiting hand-over's block: the other chat's last messages, newest kept within the limit (the newest cut to fit
/// when it alone is too long). One older than [`HAND_OVER_FOR`] is deleted and gives nothing.
pub fn hand_over_block(db: &Connection, bot_id: &str) -> Result<Option<String>, RpcError> {
    let waiting: Option<(String, String)> = db
        .query_row(
            "SELECT from_bot_id, created_at FROM chat_handovers WHERE bot_id = ?1",
            [bot_id],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .optional()?;
    let Some((from_bot_id, created_at)) = waiting else {
        return Ok(None);
    };
    let cutoff = jiff::Timestamp::now()
        .checked_sub(HAND_OVER_FOR)
        .map(|at| at.strftime("%Y-%m-%dT%H:%M:%S%.3fZ").to_string())
        .unwrap_or_default();
    let Ok(from) = get_stored_bot(db, &from_bot_id) else {
        db.execute("DELETE FROM chat_handovers WHERE bot_id = ?1", [bot_id])?;
        return Ok(None);
    };
    if created_at < cutoff {
        db.execute("DELETE FROM chat_handovers WHERE bot_id = ?1", [bot_id])?;
        return Ok(None);
    }
    // The last text messages, however many tool steps came between them.
    let mut texts: Vec<(String, String)> = db
        .prepare(
            "SELECT author, body FROM messages WHERE conversation_id = ?1 AND kind = 'text' AND trim(body) != ''
             ORDER BY seq DESC LIMIT ?2",
        )?
        .query_map(params![from_bot_id, HAND_OVER_MESSAGES], |row| {
            Ok((row.get(0)?, row.get(1)?))
        })?
        .collect::<rusqlite::Result<_>>()?;
    texts.reverse();
    let lines: Vec<String> = texts
        .iter()
        .map(|(author, body)| {
            let speaker = if author == "you" {
                "Person"
            } else {
                from.name.as_str()
            };
            format!("{speaker}: {}", body.trim())
        })
        .collect();
    if lines.is_empty() {
        return Ok(None);
    }
    let header = format!("Conversation so far, with {}:", from.name);
    // The newest lines that fit, in their order.
    let mut kept: Vec<String> = Vec::new();
    let mut size = header.chars().count();
    for line in lines.iter().rev() {
        let next = size + 1 + line.chars().count();
        if next > HAND_OVER_MOST {
            if kept.is_empty() {
                // The newest alone is too long: its start, cut to what is left.
                let room = HAND_OVER_MOST.saturating_sub(size + 2);
                let cut: String = line.chars().take(room).collect();
                kept.push(format!("{cut}…"));
            }
            break;
        }
        size = next;
        kept.push(line.clone());
    }
    kept.reverse();
    Ok(Some(
        std::iter::once(header.clone())
            .chain(kept)
            .collect::<Vec<_>>()
            .join("\n"),
    ))
}

/// The runner's turn-ended hook: a good answer from the owner's chat used up its hand-over; a failed or stopped one
/// keeps it for the next.
pub fn turn_finished(db: &Connection, item: &WorkItem, ok: bool) -> Result<(), RpcError> {
    if ok && item.source == WorkSource::You {
        let owned = db.execute(
            "DELETE FROM chat_handover_reads WHERE bot_id = ?1 AND read_by = ?2",
            [&item.bot_id, &item.id],
        )?;
        if owned > 0 {
            db.execute(
                "DELETE FROM chat_handovers WHERE bot_id = ?1",
                [&item.bot_id],
            )?;
        }
    }
    Ok(())
}

/// The brief: the project's repositories, team, open tasks and accounts, and (for the lead) what the owner did with its
/// drafts since the last brief, which this marks told. At most [`MOST`] characters.
pub fn brief(
    db: &Connection,
    tasks: &Tasks,
    project: &Project,
    bot_id: &str,
) -> Result<String, RpcError> {
    let setup = crate::project_setup::get(db, project)?;
    // What became of the lead's drafts goes first, so a full brief never cuts it off.
    let outcomes = draft_outcomes(db, &project.id, bot_id)?;
    let mut lines = vec![format!("Project: {}", project.input.name)];
    lines.extend(outcomes.iter().map(|(_, line)| line.clone()));
    lines.push("Repositories:".to_owned());
    let main = tasks
        .projects
        .repository(db, &project.input.repository_id)?;
    lines.push(format!(
        "- {} (main): {} → {}",
        main.name,
        short_ref(&project.input.base_ref),
        short_ref(&project.input.target_ref)
    ));
    for extra in &setup.repositories {
        let repository = tasks.projects.repository(db, &extra.repository_id)?;
        lines.push(format!(
            "- {}: {} → {}",
            repository.name,
            short_ref(&extra.base_ref),
            short_ref(&extra.target_ref)
        ));
    }
    lines.push("Team:".to_owned());
    for member in &project.input.members {
        let bot = get_stored_bot(db, &member.bot_id)?;
        let roles: Vec<&str> = member.roles.iter().map(role_name).collect();
        let description = description_of(db, &bot.id, &bot.instructions)?;
        let you = if bot.id == bot_id { " (you)" } else { "" };
        lines.push(format!(
            "- {}{you} — {} — {}{}",
            bot.name,
            roles.join(", "),
            model_name(bot.provider, &bot.model),
            if description.is_empty() {
                String::new()
            } else {
                format!(" — {description}")
            }
        ));
    }
    let mut open: Vec<_> = tasks
        .list(db, &project.id)?
        .into_iter()
        .filter(|task| !matches!(task.state, TaskState::Done | TaskState::Cancelled))
        .collect();
    open.sort_by(|a, b| b.created_at.cmp(&a.created_at));
    if !open.is_empty() {
        lines.push("Open tasks:".to_owned());
        for task in open.iter().take(TASKS) {
            let assignee = get_stored_bot(db, &task.input.assignee_id)
                .map(|bot| bot.name)
                .unwrap_or_else(|_| "a deleted agent".to_owned());
            lines.push(format!(
                "- {} — {} — {}",
                task.input.title,
                state_name(task.state),
                assignee
            ));
        }
        if open.len() > TASKS {
            lines.push(format!("- and {} more", open.len() - TASKS));
        }
    }
    lines.push(accounts_line(db, &setup.account_ids)?);
    let text = fit(&lines);
    // Only what the brief says is told; anything it couldn't fit waits for the next one.
    for (id, line) in &outcomes {
        if text.lines().any(|said| said == line) {
            db.execute(
                "UPDATE project_agent_drafts SET told = 1 WHERE id = ?1",
                [id],
            )?;
        }
    }
    Ok(text)
}

fn short_ref(reference: &str) -> &str {
    reference.strip_prefix("refs/heads/").unwrap_or(reference)
}

fn role_name(role: &ProjectRole) -> &'static str {
    match role {
        ProjectRole::Lead => "lead",
        ProjectRole::Developer => "developer",
        ProjectRole::Reviewer => "reviewer",
        ProjectRole::Tester => "tester",
    }
}

fn state_name(state: TaskState) -> &'static str {
    match state {
        TaskState::Todo => "todo",
        TaskState::Running => "running",
        TaskState::Review => "in review",
        TaskState::Done => "done",
        TaskState::Blocked => "blocked",
        TaskState::Cancelled => "cancelled",
    }
}

/// "Claude Opus 5.5", or the id as set for a model Tjommie doesn't list.
fn model_name(provider: Provider, model: &str) -> String {
    let listed = (provider == Provider::Claude)
        .then(crate::models::claude_models)
        .unwrap_or_default();
    listed
        .into_iter()
        .find(|info| info.id == model)
        .map(|info| info.label)
        .unwrap_or_else(|| match provider {
            Provider::Claude => format!("Claude {model}"),
            Provider::Codex => format!("Codex {model}"),
            Provider::Antigravity => format!("Antigravity {model}"),
            Provider::OpenCode => format!("OpenCode {model}"),
        })
}

/// The saved description, or the first line of the instructions, at most 140 characters.
fn description_of(db: &Connection, bot_id: &str, instructions: &str) -> Result<String, RpcError> {
    let saved: Option<String> = db
        .query_row(
            "SELECT text FROM bot_descriptions WHERE bot_id = ?1",
            [bot_id],
            |row| row.get(0),
        )
        .optional()?;
    Ok(saved.unwrap_or_else(|| {
        instructions
            .lines()
            .map(str::trim)
            .find(|line| !line.is_empty())
            .unwrap_or_default()
            .chars()
            .take(140)
            .collect()
    }))
}

fn accounts_line(db: &Connection, account_ids: &[String]) -> Result<String, RpcError> {
    if account_ids.is_empty() {
        return Ok("Accounts: any of yours".to_owned());
    }
    let mut labels = Vec::new();
    for id in account_ids {
        let label: Option<(String, String)> = db
            .query_row(
                "SELECT provider, label FROM accounts WHERE id = ?1 AND deleted_at IS NULL",
                [id],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .optional()?;
        if let Some((provider, label)) = label {
            labels.push(format!("{label} ({provider})"));
        }
    }
    Ok(format!("Accounts: {}", labels.join(", ")))
}

/// What the owner did with this lead's drafts since the last brief: each draft's id and its line.
fn draft_outcomes(
    db: &Connection,
    project_id: &str,
    lead_id: &str,
) -> Result<Vec<(String, String)>, RpcError> {
    let mut statement = db.prepare(
        "SELECT id, name, state FROM project_agent_drafts
         WHERE project_id = ?1 AND lead_id = ?2 AND state IN ('saved', 'discarded') AND told = 0 ORDER BY created_at",
    )?;
    let told: Vec<(String, String, String)> = statement
        .query_map(params![project_id, lead_id], |row| {
            Ok((row.get(0)?, row.get(1)?, row.get(2)?))
        })?
        .collect::<Result<_, _>>()?;
    Ok(told
        .into_iter()
        .map(|(id, name, state)| (id, format!("The owner {state} {name}.")))
        .collect())
}

/// The lines joined, ending at the last whole line that fits [`MOST`].
fn fit(lines: &[String]) -> String {
    let mut text = String::new();
    for line in lines {
        let next = if text.is_empty() { 0 } else { 1 } + line.chars().count();
        if text.chars().count() + next > MOST {
            break;
        }
        if !text.is_empty() {
            text.push('\n');
        }
        text.push_str(line);
    }
    text
}
