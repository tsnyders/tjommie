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

/// The runner's turn note for a project's agent: the brief, for a turn from the owner's chat only (not a task, room,
/// routine or another agent's turn). A failure to build it is logged and the turn goes without.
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
    let project = match active_project_of(db, bot_id) {
        Ok(project) => project?,
        Err(error) => {
            eprintln!("Tjommie: the project brief failed: {}", error.message);
            return None;
        }
    };
    match brief(db, tasks, &project, bot_id) {
        Ok(text) => Some(text),
        Err(error) => {
            eprintln!("Tjommie: the project brief failed: {}", error.message);
            None
        }
    }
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
