//! Linear per project, read only (tasks 3 and 4): Linear accounts (keys in the credential store), each project's link to
//! a team, the watched tickets read every 5 minutes into a cache, and what agents read from it.

use std::collections::HashMap;
use std::io;
use std::sync::{Arc, Mutex, MutexGuard, OnceLock, PoisonError, Weak};
use std::time::Duration;

use protocol::ErrorCode;
use protocol::linear::{
    LinearAccount, LinearTeam, LinearTeamFilters, ProjectLinear, ProjectLinearLink,
    ProjectLinearState,
};
use protocol::wire::{Empty, method};
use rusqlite::Connection;
use serde_json::{Value, json};

use crate::context::Db;
use crate::ids::now_iso;
use crate::linear_api::{LinearApi, LinearError, Ticket, TicketDetail};
use crate::linear_store::{self, StoredLink};
use crate::mcp::{McpTool, ToolFuture};
use crate::server::{Handlers, RpcError};
use crate::win::cred::{self, Namespace};

/// How often the watched tickets are read again.
pub const REFRESH: Duration = Duration::from_secs(5 * 60);

/// Where a Linear account's key is kept.
pub trait LinearKeys: Send + Sync {
    fn read(&self, id: &str) -> io::Result<Option<String>>;
    fn write(&self, id: &str, key: &str) -> io::Result<()>;
    fn delete(&self, id: &str) -> io::Result<()>;
}

impl LinearKeys for Namespace {
    fn read(&self, id: &str) -> io::Result<Option<String>> {
        cred::read(&self.linear_target(id))
    }
    fn write(&self, id: &str, key: &str) -> io::Result<()> {
        cred::write(&self.linear_target(id), key)
    }
    fn delete(&self, id: &str) -> io::Result<()> {
        cred::delete(&self.linear_target(id))
    }
}

/// A project's watched tickets as last read.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Watched {
    pub team_key: String,
    pub tickets: Vec<Ticket>,
    pub read_at: Option<String>,
    pub problem: Option<String>,
}

pub struct Linear {
    db: Db,
    api: Arc<dyn LinearApi>,
    keys: Arc<dyn LinearKeys>,
    cache: Mutex<HashMap<String, Watched>>,
    /// Each project's link generation: a change bumps it, and a refresh that began before the change is dropped.
    generations: Mutex<HashMap<String, u64>>,
}

fn bad(message: impl Into<String>) -> RpcError {
    RpcError::new(ErrorCode::BadParams, message.into())
}

fn unavailable(_: io::Error) -> RpcError {
    RpcError::new(
        ErrorCode::Internal,
        "The Linear key couldn't be read from this computer's credential store.",
    )
}

impl Linear {
    pub fn new(db: Db, api: Arc<dyn LinearApi>, keys: Arc<dyn LinearKeys>) -> Arc<Self> {
        Arc::new(Linear {
            db,
            api,
            keys,
            cache: Mutex::new(HashMap::new()),
            generations: Mutex::new(HashMap::new()),
        })
    }

    /// The database the service reads, for another service on the same data (a test's fresh start).
    pub fn db_handle(&self) -> Db {
        self.db.clone()
    }

    fn db(&self) -> MutexGuard<'_, Connection> {
        self.db.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn cache(&self) -> MutexGuard<'_, HashMap<String, Watched>> {
        self.cache.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn generation(&self, project_id: &str) -> u64 {
        self.generations
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .get(project_id)
            .copied()
            .unwrap_or(0)
    }

    /// A project's link changed: its cached tickets go, and refreshes still waiting on Linear are dropped.
    fn forget(&self, project_id: &str) {
        *self
            .generations
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .entry(project_id.to_owned())
            .or_insert(0) += 1;
        self.cache().remove(project_id);
    }

    fn key(&self, account_id: &str) -> Result<String, RpcError> {
        self.keys
            .read(account_id)
            .map_err(unavailable)?
            .ok_or_else(|| {
                bad("That Linear account has no key here. Add it again in Settings, Accounts.")
            })
    }

    pub fn accounts(&self) -> Result<Vec<LinearAccount>, RpcError> {
        linear_store::accounts(&self.db())
    }

    /// Checks the key with Linear first: a refused key is never kept.
    pub async fn add_account(&self, key: &str) -> Result<LinearAccount, RpcError> {
        let account = self
            .api
            .viewer(key)
            .await
            .map_err(|error| bad(error.message()))?;
        // Added again (its key was refused or replaced): keep the new key and read its projects again.
        if self.accounts()?.iter().any(|known| known.id == account.id) {
            self.keys.write(&account.id, key).map_err(unavailable)?;
            let projects: Vec<String> = linear_store::links(&self.db())?
                .into_iter()
                .filter(|link| link.link.account_id == account.id)
                .map(|link| link.project_id)
                .collect();
            for project_id in projects {
                self.refresh(&project_id).await;
            }
            return Ok(account);
        }
        self.keys.write(&account.id, key).map_err(unavailable)?;
        if let Err(error) = linear_store::insert_account(&self.db(), &account) {
            let _ = self.keys.delete(&account.id);
            return Err(error);
        }
        Ok(account)
    }

    /// Removes an account, its key, and the links (and watched tickets) of the projects that used it.
    pub fn remove_account(&self, id: &str) -> Result<(), RpcError> {
        let gone: Vec<String> = linear_store::links(&self.db())?
            .into_iter()
            .filter(|link| link.link.account_id == id)
            .map(|link| link.project_id)
            .collect();
        // The key first: if the credential store refuses, nothing has changed and Remove can be tried again.
        self.keys.delete(id).map_err(unavailable)?;
        linear_store::delete_account(&self.db(), id)?;
        for project_id in gone {
            self.forget(&project_id);
        }
        Ok(())
    }

    pub async fn teams(&self, account_id: &str) -> Result<Vec<LinearTeam>, RpcError> {
        let key = self.key(account_id)?;
        self.api
            .teams(&key)
            .await
            .map_err(|error| bad(error.message()))
    }

    pub async fn filters(
        &self,
        account_id: &str,
        team_id: &str,
    ) -> Result<LinearTeamFilters, RpcError> {
        let key = self.key(account_id)?;
        self.api
            .filters(&key, team_id)
            .await
            .map_err(|error| bad(error.message()))
    }

    /// `projects.linear`: the link and what was last read for it.
    pub fn state(&self, project_id: &str) -> Result<ProjectLinearState, RpcError> {
        let Some(stored) = linear_store::link_of(&self.db(), project_id)? else {
            return Ok(ProjectLinearState { linear: None });
        };
        let watched = self.watched(project_id);
        Ok(ProjectLinearState {
            linear: Some(ProjectLinear {
                project_id: stored.project_id,
                link: stored.link,
                team_key: stored.team_key,
                team_name: stored.team_name,
                watching: watched.as_ref().map_or(0, |watched| {
                    u32::try_from(watched.tickets.len()).unwrap_or(u32::MAX)
                }),
                read_at: watched.as_ref().and_then(|watched| watched.read_at.clone()),
                problem: watched.and_then(|watched| watched.problem),
            }),
        })
    }

    /// `projects.setLinear`: keeps the link (its team checked with Linear) and reads its tickets at once; `None`
    /// disconnects.
    pub async fn set_link(
        &self,
        project_id: &str,
        link: Option<ProjectLinearLink>,
    ) -> Result<ProjectLinearState, RpcError> {
        let Some(link) = link else {
            linear_store::set_link(&self.db(), project_id, None)?;
            self.forget(project_id);
            return self.state(project_id);
        };
        if !self
            .accounts()?
            .iter()
            .any(|account| account.id == link.account_id)
        {
            return Err(bad("That Linear account isn't added here."));
        }
        let team = self
            .teams(&link.account_id)
            .await?
            .into_iter()
            .find(|team| team.id == link.team_id)
            .ok_or_else(|| bad("That team isn't in this Linear account."))?;
        let stored = StoredLink {
            project_id: project_id.to_owned(),
            link,
            team_key: team.key,
            team_name: team.name,
        };
        linear_store::set_link(&self.db(), project_id, Some(&stored))?;
        self.forget(project_id);
        self.refresh(project_id).await;
        self.state(project_id)
    }

    /// Reads a project's watched tickets again. A failure keeps the last tickets and says why.
    pub async fn refresh(&self, project_id: &str) {
        let generation = self.generation(project_id);
        let stored = match linear_store::link_of(&self.db(), project_id) {
            Ok(Some(stored)) => stored,
            _ => return,
        };
        let (read, key) = match self.key(&stored.link.account_id) {
            Ok(key) => (self.api.tickets(&key, &stored.link).await, Some(key)),
            Err(error) => (Err(LinearError::Failed(error.message)), None),
        };
        // The link changed while Linear answered: this answer is for a link that no longer is.
        if self.generation(project_id) != generation {
            return;
        }
        let read = read.map(|tickets| match &key {
            Some(key) => tickets
                .into_iter()
                .map(|ticket| hide_key(ticket, key))
                .collect(),
            None => tickets,
        });
        let mut cache = self.cache();
        let entry = cache
            .entry(project_id.to_owned())
            .or_insert_with(|| Watched {
                team_key: stored.team_key.clone(),
                tickets: Vec::new(),
                read_at: None,
                problem: None,
            });
        entry.team_key = stored.team_key;
        match read {
            Ok(tickets) => {
                entry.tickets = tickets;
                entry.read_at = Some(now_iso());
                entry.problem = None;
            }
            Err(error) => entry.problem = Some(error.message()),
        }
    }

    pub async fn refresh_all(&self) {
        let projects: Vec<String> = linear_store::links(&self.db())
            .unwrap_or_default()
            .into_iter()
            .map(|link| link.project_id)
            .collect();
        for project_id in projects {
            self.refresh(&project_id).await;
        }
    }

    /// The cached tickets; agents never wait on Linear for these.
    pub fn watched(&self, project_id: &str) -> Option<Watched> {
        self.cache().get(project_id).cloned()
    }

    /// One ticket in full, read live, only from the project's team.
    pub async fn ticket(&self, project_id: &str, identifier: &str) -> Result<TicketDetail, String> {
        let stored = linear_store::link_of(&self.db(), project_id)
            .map_err(|error| error.message)?
            .ok_or_else(|| NO_LINK.to_owned())?;
        let key = self
            .key(&stored.link.account_id)
            .map_err(|error| error.message)?;
        let detail = self
            .api
            .ticket(&key, identifier.trim())
            .await
            .map_err(|error| error.message())?
            .ok_or_else(|| format!("Linear has no ticket {}.", identifier.trim()))?;
        if detail.team_id != stored.link.team_id {
            return Err(OTHER_TEAM.to_owned());
        }
        Ok(detail)
    }
}

impl Linear {
    /// The brief's Linear part for `bot_id`'s project, from the cache. `db` is the runner's own connection: the brief is
    /// built under its lock, so this never takes the service's.
    pub fn brief_for(&self, db: &Connection, bot_id: &str) -> Option<String> {
        let project = crate::project_chat::active_project_of(db, bot_id).ok()??;
        self.watched(&project.id)
            .map(|watched| brief_block(&watched))
    }

    /// `linear_tickets`: every watched ticket, one per line.
    pub fn tickets_text(&self, project_id: Option<&str>) -> String {
        let Some(project_id) = project_id else {
            return NO_LINK.to_owned();
        };
        let Some(watched) = self.watched(project_id) else {
            // Linked, but not read since this daemon started.
            let linked = linear_store::link_of(&self.db(), project_id)
                .ok()
                .flatten()
                .is_some();
            return if linked {
                NOT_READ_YET.to_owned()
            } else {
                NO_LINK.to_owned()
            };
        };
        if watched.read_at.is_none() {
            return format!(
                "{}'s tickets couldn't be read yet: {}",
                watched.team_key,
                watched
                    .problem
                    .as_deref()
                    .unwrap_or("Tjommie is still reading them.")
            );
        }
        if watched.tickets.is_empty() {
            return format!("No open tickets in {}.", watched.team_key);
        }
        watched
            .tickets
            .iter()
            .map(ticket_line)
            .collect::<Vec<_>>()
            .join("\n")
    }

    /// `linear_ticket`: one ticket in full, from the project's team only.
    pub async fn ticket_text(
        &self,
        project_id: Option<&str>,
        identifier: &str,
    ) -> Result<String, String> {
        let Some(project_id) = project_id else {
            return Err(NO_LINK.to_owned());
        };
        let detail = self.ticket(project_id, identifier).await?;
        let ticket = &detail.ticket;
        let mut text = vec![
            format!("{}: {}", ticket.identifier, ticket.title),
            format!("Status: {}", ticket.state),
            format!(
                "Assignee: {}",
                ticket.assignee.as_deref().unwrap_or("unassigned")
            ),
            format!(
                "Labels: {}",
                if detail.labels.is_empty() {
                    "none".to_owned()
                } else {
                    detail.labels.join(", ")
                }
            ),
            format!("Link: {}", ticket.url),
            String::new(),
            if detail.description.trim().is_empty() {
                "(No description.)".to_owned()
            } else {
                detail.description.trim().to_owned()
            },
        ];
        if !detail.comments.is_empty() {
            text.push(String::new());
            text.push("Comments:".to_owned());
            text.extend(detail.comments.iter().map(|comment| {
                let day: String = comment.created_at.chars().take(10).collect();
                format!("- {} ({day}): {}", comment.author, comment.body.trim())
            }));
        }
        if detail.more_comments {
            text.push("(More comments in Linear.)".to_owned());
        }
        let text = text.join("\n");
        // Never hand an agent the account's key, even when the ticket itself holds it.
        let key = linear_store::link_of(&self.db(), project_id)
            .ok()
            .flatten()
            .and_then(|stored| self.keys.read(&stored.link.account_id).ok().flatten());
        if key.is_some_and(|key| !key.is_empty() && text.contains(&key)) {
            return Err(KEY_IN_TICKET.to_owned());
        }
        Ok(text)
    }

    fn project_of(&self, bot_id: &str) -> Option<String> {
        crate::project_chat::active_project_of(&self.db(), bot_id)
            .ok()
            .flatten()
            .map(|project| project.id)
    }
}

/// `- SHE-12 [In Progress] Title — Assignee`.
fn ticket_line(ticket: &Ticket) -> String {
    format!(
        "- {} [{}] {} — {}",
        ticket.identifier,
        ticket.state,
        ticket.title,
        ticket.assignee.as_deref().unwrap_or("unassigned")
    )
}

/// The most watched tickets the brief lists, and its Linear part's longest, in characters.
const BRIEF_TICKETS: usize = 20;
const BRIEF_MOST: usize = 1500;

/// The brief's Linear part: up to 20 tickets within 1500 characters, then how many more, then the tool to read one.
pub fn brief_block(watched: &Watched) -> String {
    if watched.read_at.is_none() {
        return match &watched.problem {
            Some(problem) => format!(
                "Linear tickets ({}): not read yet ({problem}).",
                watched.team_key
            ),
            None => format!("Linear tickets ({}): not read yet.", watched.team_key),
        };
    }
    if watched.tickets.is_empty() {
        return format!("Linear tickets ({}): none open.", watched.team_key);
    }
    let head = format!("Linear tickets ({}):", watched.team_key);
    let tail = "Read one in full with the linear_ticket tool.";
    let mut lines = vec![head];
    let mut used = lines[0].chars().count() + tail.chars().count() + 40;
    let mut shown = 0;
    for ticket in watched.tickets.iter().take(BRIEF_TICKETS) {
        let line = ticket_line(ticket);
        let size = line.chars().count() + 1;
        if used + size > BRIEF_MOST {
            break;
        }
        used += size;
        lines.push(line);
        shown += 1;
    }
    let more = watched.tickets.len() - shown;
    if more > 0 {
        lines.push(format!("and {more} more"));
    }
    if watched.problem.is_some() {
        lines.push(
            "(Linear couldn't be read just now; these are the last tickets read.)".to_owned(),
        );
    }
    lines.push(tail.to_owned());
    lines.join("\n")
}

/// The agents' read-only Linear tools, under Tjommie's own MCP server.
pub fn tools(cell: Arc<OnceLock<Arc<Linear>>>) -> Vec<McpTool> {
    let list = {
        let cell = cell.clone();
        McpTool::define(
            "linear_tickets",
            "Lists your project's open Linear tickets (the ones it watches), most recently updated first. Read only.",
            json!({ "type": "object", "properties": {} }),
            |_: &Value| Ok(()),
            move |bot_id: String, ()| -> ToolFuture {
                let cell = cell.clone();
                Box::pin(async move {
                    let Some(linear) = cell.get().cloned() else {
                        return Ok(NO_LINK.to_owned());
                    };
                    tokio::task::spawn_blocking(move || {
                        let project = linear.project_of(&bot_id);
                        linear.tickets_text(project.as_deref())
                    })
                    .await
                    .map_err(|error| error.to_string())
                })
            },
        )
    };
    let one = McpTool::define(
        "linear_ticket",
        "Reads one of your project's Linear tickets in full: status, assignee, labels, link, description and comments. Read only.",
        json!({
            "type": "object",
            "properties": { "identifier": { "type": "string", "description": "The ticket's identifier, like SHE-12." } },
            "required": ["identifier"]
        }),
        |input: &Value| {
            input["identifier"]
                .as_str()
                .map(str::to_owned)
                .filter(|identifier| !identifier.trim().is_empty())
                .ok_or_else(|| "Give the ticket's identifier, like SHE-12.".to_owned())
        },
        move |bot_id: String, identifier: String| -> ToolFuture {
            let cell = cell.clone();
            Box::pin(async move {
                let Some(linear) = cell.get().cloned() else {
                    return Err(NO_LINK.to_owned());
                };
                let project = {
                    let linear = linear.clone();
                    tokio::task::spawn_blocking(move || linear.project_of(&bot_id))
                        .await
                        .map_err(|error| error.to_string())?
                };
                linear.ticket_text(project.as_deref(), &identifier).await
            })
        },
    );
    vec![list, one]
}

pub const NO_LINK: &str = "This project has no Linear connection.";
pub const NOT_READ_YET: &str =
    "This project's Linear tickets haven't been read yet. Try again in a minute.";
pub const KEY_IN_TICKET: &str = "That ticket holds this Linear account's key, so Tjommie won't show it. Remove the key from the ticket in Linear.";

/// A watched ticket with the account's key, wherever Linear's text holds it, hidden.
fn hide_key(ticket: Ticket, key: &str) -> Ticket {
    if key.is_empty() {
        return ticket;
    }
    let hide = |text: String| text.replace(key, "[hidden]");
    Ticket {
        identifier: hide(ticket.identifier),
        title: hide(ticket.title),
        state: hide(ticket.state),
        assignee: ticket.assignee.map(hide),
        updated_at: ticket.updated_at,
        url: hide(ticket.url),
    }
}
pub const OTHER_TEAM: &str = "That ticket isn't in this project's Linear team.";

/// Reads every linked project's tickets now and every 5 minutes, while the service lives.
pub fn watch(linear: &Arc<Linear>) {
    let weak: Weak<Linear> = Arc::downgrade(linear);
    tokio::spawn(async move {
        let mut every = tokio::time::interval(REFRESH);
        loop {
            every.tick().await;
            let Some(linear) = weak.upgrade() else {
                return;
            };
            linear.refresh_all().await;
        }
    });
}

/// The Linear methods.
pub fn register(handlers: Handlers, linear: Arc<Linear>) -> Handlers {
    let (accounts, add, remove, teams, filters, state, set) = (
        linear.clone(),
        linear.clone(),
        linear.clone(),
        linear.clone(),
        linear.clone(),
        linear.clone(),
        linear,
    );
    handlers
        .on::<method::LinearAccounts, _>(move |_, _| {
            let listed = accounts.accounts();
            async move { listed }
        })
        .on::<method::LinearAddAccount, _>(move |params, _| {
            let linear = add.clone();
            async move { linear.add_account(params.key.as_str()).await }
        })
        .on::<method::LinearRemoveAccount, _>(move |params, _| {
            let done = remove.remove_account(&params.id).map(|()| Empty {});
            async move { done }
        })
        .on::<method::LinearTeams, _>(move |params, _| {
            let linear = teams.clone();
            async move { linear.teams(&params.account_id).await }
        })
        .on::<method::LinearTeamFilters, _>(move |params, _| {
            let linear = filters.clone();
            async move { linear.filters(&params.account_id, &params.team_id).await }
        })
        .on::<method::ProjectsLinear, _>(move |params, _| {
            let read = state.state(&params.project_id);
            async move { read }
        })
        .on::<method::ProjectsSetLinear, _>(move |params, _| {
            let linear = set.clone();
            async move { linear.set_link(&params.project_id, params.link).await }
        })
}
