//! Lead drafts: a project's lead drafts an agent (the `draft_agent` tool) for the owner to review in the project chat.
//! A draft never makes an agent, whatever "Lead may create agents without asking" says: the owner saves it from the
//! card (the app makes the agent as the New agent form does, then `projects.saveDraft` marks it saved) or discards it.

use protocol::ErrorCode;
use protocol::model::Provider;
use protocol::project_chat::{AgentDraft, AgentDraftFields};
use protocol::projects::{Project, ProjectRole};
use rusqlite::{Connection, OptionalExtension as _, params};
use serde::Deserialize;
use serde_json::Value;

use std::sync::{Arc, OnceLock};

use serde_json::json;

use crate::ids::{new_id, now_iso};
use crate::mcp::{McpTool, ToolFuture};
use crate::server::RpcError;
use crate::tasks::Tasks;

/// A lead's drafts wait while the team has fewer than this many agents.
const MOST_MEMBERS: usize = 8;
/// At most this many drafts wait for the owner per project.
const MOST_PENDING: i64 = 5;
const NO_LEAD: &str = "Only a project's lead can draft agents.";

/// What the lead asks for (`draft_agent`'s input).
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DraftInput {
    pub name: String,
    pub role: ProjectRole,
    pub provider: Provider,
    pub model: String,
    #[serde(default)]
    pub description: String,
    #[serde(default)]
    pub instructions: String,
}

fn refused(message: impl Into<String>) -> RpcError {
    RpcError::new(ErrorCode::BadState, message.into())
}

/// `draft_agent`: stores the lead's draft and says so. The lead's project, its cap and its accounts are checked; a
/// model Tjommie doesn't know becomes the provider's default, with a note on the description.
pub fn draft_agent(db: &Connection, lead_id: &str, input: &DraftInput) -> Result<String, RpcError> {
    let project = crate::project_chat::active_project_of(db, lead_id)?
        .filter(|project| leads(project, lead_id))
        .ok_or_else(|| refused(NO_LEAD))?;
    let name = input.name.trim();
    if name.is_empty() || name.chars().count() > 40 {
        return Err(RpcError::new(
            ErrorCode::BadParams,
            "An agent's name is 1 to 40 characters.",
        ));
    }
    if input.role == ProjectRole::Lead {
        return Err(refused("This project already has a lead."));
    }
    if project.input.members.len() >= MOST_MEMBERS {
        return Err(refused(format!(
            "This project already has {MOST_MEMBERS} agents."
        )));
    }
    let waiting: i64 = db.query_row(
        "SELECT COUNT(*) FROM project_agent_drafts WHERE project_id = ?1 AND state = 'pending'",
        [&project.id],
        |row| row.get(0),
    )?;
    if waiting >= MOST_PENDING {
        return Err(refused(format!(
            "The owner already has {MOST_PENDING} drafts to review."
        )));
    }
    let account_id = first_account(db, &project, input.provider)?;
    let (model, description) = checked_model(input);
    // A description is at most 140 characters (`bots.setDescription`), its note included.
    let description: String = description.chars().take(140).collect();
    db.execute(
        "INSERT INTO project_agent_drafts (id, project_id, lead_id, name, role, provider, model, account_id, description,
           instructions, state, told, created_at) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, 'pending', 0, ?11)",
        params![
            new_id(),
            project.id,
            lead_id,
            name,
            role_name(input.role),
            provider_name(input.provider),
            model,
            account_id,
            description,
            input.instructions,
            now_iso(),
        ],
    )?;
    Ok(format!("Drafted {name}; the owner will review it."))
}

fn leads(project: &Project, bot_id: &str) -> bool {
    project
        .input
        .members
        .iter()
        .any(|member| member.bot_id == bot_id && member.roles.contains(&ProjectRole::Lead))
}

/// The provider's first account the project allows, or its default account when the project allows any.
fn first_account(
    db: &Connection,
    project: &Project,
    provider: Provider,
) -> Result<String, RpcError> {
    let allowed = crate::project_setup::get(db, project)?.account_ids;
    let provider_text = provider_name(provider);
    let found: Option<String> = if allowed.is_empty() {
        db.query_row(
            "SELECT id FROM accounts WHERE provider = ?1 AND deleted_at IS NULL ORDER BY is_default DESC, created_at, id LIMIT 1",
            [provider_text],
            |row| row.get(0),
        )
        .optional()?
    } else {
        let mut first = None;
        for id in &allowed {
            let matches: Option<String> = db
                .query_row(
                    "SELECT id FROM accounts WHERE id = ?1 AND provider = ?2 AND deleted_at IS NULL",
                    [id.as_str(), provider_text],
                    |row| row.get(0),
                )
                .optional()?;
            if matches.is_some() {
                first = matches;
                break;
            }
        }
        first
    };
    found.ok_or_else(|| {
        refused(match provider {
            Provider::Claude => "This project has no Claude account.",
            Provider::Codex => "This project has no Codex account.",
            Provider::Antigravity => "This project has no Antigravity account.",
            Provider::OpenCode => "This project has no OpenCode account.",
        })
    })
}

/// The draft's model and description: a Claude model Tjommie doesn't know becomes `sonnet`, noted on the description.
/// Codex's models can only be listed by starting its app server, so a Codex model is kept as asked.
fn checked_model(input: &DraftInput) -> (String, String) {
    let model = input.model.trim();
    let known = match input.provider {
        Provider::Claude => {
            model.starts_with("claude-")
                || crate::models::claude_models()
                    .iter()
                    .any(|info| info.id == model)
        }
        // These list their models only by starting a session: a model is kept as asked.
        Provider::Codex | Provider::Antigravity | Provider::OpenCode => !model.is_empty(),
    };
    let description = input.description.trim();
    if known {
        return (model.to_owned(), description.to_owned());
    }
    // The note is kept whole; the description gives way to it within 140 characters.
    let note = format!(" (model {model} unknown; using the default)");
    let room = 140usize.saturating_sub(note.chars().count());
    let short: String = description.chars().take(room).collect();
    let noted = format!("{short}{note}");
    ("sonnet".to_owned(), noted.trim().to_owned())
}

fn role_name(role: ProjectRole) -> &'static str {
    match role {
        ProjectRole::Lead => "lead",
        ProjectRole::Developer => "developer",
        ProjectRole::Reviewer => "reviewer",
        ProjectRole::Tester => "tester",
    }
}

fn provider_name(provider: Provider) -> &'static str {
    match provider {
        Provider::Claude => "claude",
        Provider::Codex => "codex",
        Provider::Antigravity => "antigravity",
        Provider::OpenCode => "opencode",
    }
}

/// `projects.drafts`: the project's pending drafts, oldest first, each flagged when its name is already an agent's.
pub fn pending(db: &Connection, project_id: &str) -> Result<Vec<AgentDraft>, RpcError> {
    let mut statement = db.prepare(
        "SELECT id, project_id, lead_id, name, role, provider, model, account_id, description, instructions, created_at,
           EXISTS (SELECT 1 FROM bots WHERE lower(bots.name) = lower(project_agent_drafts.name))
         FROM project_agent_drafts WHERE project_id = ?1 AND state = 'pending' ORDER BY created_at, rowid",
    )?;
    let rows = statement
        .query_map([project_id], |row| {
            Ok(Row {
                id: row.get(0)?,
                project_id: row.get(1)?,
                lead_id: row.get(2)?,
                name: row.get(3)?,
                role: row.get(4)?,
                provider: row.get(5)?,
                model: row.get(6)?,
                account_id: row.get(7)?,
                description: row.get(8)?,
                instructions: row.get(9)?,
                created_at: row.get(10)?,
                name_taken: row.get(11)?,
            })
        })?
        .collect::<Result<Vec<_>, _>>()?;
    rows.into_iter().map(Row::draft).collect()
}

/// A draft's row as stored: role and provider as their wire names.
struct Row {
    id: String,
    project_id: String,
    lead_id: String,
    name: String,
    role: String,
    provider: String,
    model: String,
    account_id: Option<String>,
    description: String,
    instructions: String,
    created_at: String,
    name_taken: bool,
}

impl Row {
    fn draft(self) -> Result<AgentDraft, RpcError> {
        let named = |text: String| serde_json::Value::String(text);
        let bad = |error: serde_json::Error| RpcError::new(ErrorCode::Internal, error.to_string());
        Ok(AgentDraft {
            id: self.id,
            project_id: self.project_id,
            lead_id: self.lead_id,
            fields: AgentDraftFields {
                name: self.name,
                role: serde_json::from_value(named(self.role)).map_err(bad)?,
                provider: serde_json::from_value(named(self.provider)).map_err(bad)?,
                model: self.model,
                account_id: self.account_id,
                description: self.description,
                instructions: self.instructions,
            },
            name_taken: self.name_taken,
            created_at: self.created_at,
        })
    }
}

/// `projects.saveDraft`: the pending draft becomes saved as `bot_id`, an agent the owner made from it. Returns the
/// draft's project id.
pub fn mark_saved(db: &Connection, id: &str, bot_id: &str) -> Result<String, RpcError> {
    crate::bots::get_stored_bot(db, bot_id)?;
    close(db, id, "saved")
}

/// `projects.discardDraft`. Returns the draft's project id.
pub fn discard(db: &Connection, id: &str) -> Result<String, RpcError> {
    close(db, id, "discarded")
}

fn close(db: &Connection, id: &str, state: &str) -> Result<String, RpcError> {
    let project_id: Option<String> = db
        .query_row(
            "SELECT project_id FROM project_agent_drafts WHERE id = ?1 AND state = 'pending'",
            [id],
            |row| row.get(0),
        )
        .optional()?;
    let project_id = project_id.ok_or_else(|| {
        RpcError::new(
            ErrorCode::NotFound,
            "That draft was already saved or discarded.",
        )
    })?;
    db.execute(
        "UPDATE project_agent_drafts SET state = ?2 WHERE id = ?1",
        [id, state],
    )?;
    Ok(project_id)
}

/// An archived project's pending drafts are discarded, quietly (its lead gets no brief any more).
pub fn discard_for_project(db: &Connection, project_id: &str) -> Result<(), RpcError> {
    db.execute(
        "UPDATE project_agent_drafts SET state = 'discarded', told = 1 WHERE project_id = ?1 AND state = 'pending'",
        [project_id],
    )?;
    Ok(())
}

/// The `draft_agent` MCP tool. `cell` is filled once the project services exist, after `/mcp` is built. Every agent
/// sees it; only a project's lead gets a draft from it.
pub fn tool(cell: Arc<OnceLock<Arc<Tasks>>>) -> McpTool {
    McpTool::define(
        "draft_agent",
        "Drafts a new agent for your project, for your person to review: they edit it and save it to the team, or \
         discard it. Only a project's lead can draft. Use it when your person asks for an agent, or when the work \
         needs one the team lacks. You'll hear in a later turn whether it was saved.",
        json!({
            "type": "object",
            "properties": {
                "name": { "type": "string", "description": "The agent's name, 1 to 40 characters." },
                "role": { "type": "string", "enum": ["developer", "reviewer", "tester"] },
                "provider": { "type": "string", "enum": ["claude", "codex"] },
                "model": { "type": "string", "description": "A model id, such as claude-opus-5-5 or sonnet." },
                "description": { "type": "string", "description": "One line on what the agent does." },
                "instructions": { "type": "string", "description": "What the agent should do and how." }
            },
            "required": ["name", "role", "provider", "model", "description", "instructions"]
        }),
        |arguments: &Value| {
            serde_json::from_value::<DraftInput>(arguments.clone())
                .map_err(|error| error.to_string())
        },
        move |bot_id: String, input: DraftInput| -> ToolFuture {
            let cell = cell.clone();
            Box::pin(async move {
                let Some(tasks) = cell.get().cloned() else {
                    return Err(NO_LEAD.to_owned());
                };
                tokio::task::spawn_blocking(move || {
                    draft_agent(&tasks.projects.lock(), &bot_id, &input)
                })
                .await
                .map_err(|error| error.to_string())?
                .map_err(|error| error.message)
            })
        },
    )
}
