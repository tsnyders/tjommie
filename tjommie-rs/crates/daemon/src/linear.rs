//! Linear per project, read only (tasks 3 and 4): Linear accounts (keys in the credential store), each project's link to
//! a team, the watched tickets read every 5 minutes into a cache, and what agents read from it.

use std::collections::HashMap;
use std::io;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError, Weak};
use std::time::Duration;

use protocol::ErrorCode;
use protocol::linear::{
    LinearAccount, LinearTeam, LinearTeamFilters, ProjectLinear, ProjectLinearLink,
    ProjectLinearState,
};
use protocol::wire::{Empty, method};
use rusqlite::Connection;

use crate::context::Db;
use crate::ids::now_iso;
use crate::linear_api::{LinearApi, LinearError, Ticket, TicketDetail};
use crate::linear_store::{self, StoredLink};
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
        })
    }

    fn db(&self) -> MutexGuard<'_, Connection> {
        self.db.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn cache(&self) -> MutexGuard<'_, HashMap<String, Watched>> {
        self.cache.lock().unwrap_or_else(PoisonError::into_inner)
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
        if self.accounts()?.iter().any(|known| known.id == account.id) {
            return Err(bad("That Linear account is already added."));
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
        linear_store::delete_account(&self.db(), id)?;
        self.keys.delete(id).map_err(unavailable)?;
        let mut cache = self.cache();
        for project_id in gone {
            cache.remove(&project_id);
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
            self.cache().remove(project_id);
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
        self.cache().remove(project_id);
        self.refresh(project_id).await;
        self.state(project_id)
    }

    /// Reads a project's watched tickets again. A failure keeps the last tickets and says why.
    pub async fn refresh(&self, project_id: &str) {
        let stored = match linear_store::link_of(&self.db(), project_id) {
            Ok(Some(stored)) => stored,
            _ => return,
        };
        let read = match self.key(&stored.link.account_id) {
            Ok(key) => self.api.tickets(&key, &stored.link).await,
            Err(error) => Err(LinearError::Failed(error.message)),
        };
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

pub const NO_LINK: &str = "This project has no Linear connection.";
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
