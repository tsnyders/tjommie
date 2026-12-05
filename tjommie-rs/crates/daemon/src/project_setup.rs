//! What a project holds beyond its strict `Project` object (agent-led projects, stage 1): its extra repositories, each
//! with its own branches and checks; the accounts its agents may use; whether it was made with the setup steps (and so
//! needs exactly one lead); whether its lead may create agents without asking; and a task's repository. All of it lives
//! in migration 14's side tables, so an app that doesn't know about it never sees it.
//!
//! A task's flows load its project through [`overlay`]: a task in an extra repository gets a copy of the project whose
//! repository, refs and checks are that repository's, so worktrees, reviews, checks and integration run unchanged.

use std::collections::HashSet;

use protocol::ErrorCode;
use protocol::project_setup::{
    GuidedProject, ProjectRepositorySettings, ProjectSetup, ProjectSetupInput,
};
use protocol::projects::{
    Project, ProjectCheck, ProjectMember, ProjectRole, ProjectState, ProjectTask,
};
use rusqlite::{Connection, OptionalExtension, params};

use crate::bots::get_stored_bot;
use crate::projects::{Projects, exists, transaction};
use crate::server::RpcError;

/// Extra repositories a project may hold besides its main one (10 in all).
pub const MAX_EXTRA: usize = 9;
pub const MAX_ACCOUNTS: usize = 20;

fn bad_params(message: impl Into<String>) -> RpcError {
    RpcError::new(ErrorCode::BadParams, message.into())
}

fn json(error: serde_json::Error) -> RpcError {
    RpcError::new(ErrorCode::Internal, error.to_string())
}

fn extras(db: &Connection, project_id: &str) -> Result<Vec<ProjectRepositorySettings>, RpcError> {
    let mut statement = db.prepare(
        "SELECT repository_id, base_ref, target_ref, checks FROM project_extra_repositories
         WHERE project_id = ?1 ORDER BY position",
    )?;
    let rows = statement
        .query_map([project_id], |row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, String>(1)?,
                row.get::<_, String>(2)?,
                row.get::<_, String>(3)?,
            ))
        })?
        .collect::<Result<Vec<_>, _>>()?;
    rows.into_iter()
        .map(|(repository_id, base_ref, target_ref, checks)| {
            Ok(ProjectRepositorySettings {
                repository_id,
                base_ref,
                target_ref,
                checks: serde_json::from_str::<Vec<ProjectCheck>>(&checks).map_err(json)?,
            })
        })
        .collect()
}

/// The project's setup. An old project reads as empty; an account deleted since it was chosen is left out.
pub fn get(db: &Connection, project: &Project) -> Result<ProjectSetup, RpcError> {
    let account_ids = db
        .prepare(
            "SELECT chosen.account_id FROM project_accounts chosen JOIN accounts ON accounts.id = chosen.account_id AND accounts.deleted_at IS NULL
             WHERE chosen.project_id = ?1 ORDER BY chosen.position",
        )?
        .query_map([&project.id], |row| row.get::<_, String>(0))?
        .collect::<Result<Vec<_>, _>>()?;
    let (lead_required, lead_may_create) = db
        .query_row(
            "SELECT lead_required, lead_may_create FROM project_flags WHERE project_id = ?1",
            [&project.id],
            |row| Ok((row.get::<_, bool>(0)?, row.get::<_, bool>(1)?)),
        )
        .optional()?
        .unwrap_or((false, false));
    Ok(ProjectSetup {
        project_id: project.id.clone(),
        repositories: extras(db, &project.id)?,
        account_ids,
        lead_required,
        lead_may_create,
    })
}

/// Checks `input` against `project` without saving it: every extra repository registered, distinct and not the main
/// one, its refs resolving there and its check ids unique; every account existing; and no extra repository dropped
/// that a task still works in.
pub fn validate(
    db: &Connection,
    projects: &Projects,
    project: &Project,
    input: &ProjectSetupInput,
) -> Result<(), RpcError> {
    if input.repositories.len() > MAX_EXTRA {
        return Err(bad_params("A project holds at most 10 repositories."));
    }
    let main = project.input.repository_id.as_str();
    let mut seen = HashSet::new();
    for extra in &input.repositories {
        if extra.repository_id == main {
            return Err(bad_params(
                "The project's main repository can't be an extra one too.",
            ));
        }
        if !seen.insert(extra.repository_id.as_str()) {
            return Err(bad_params("Each repository can be in a project once."));
        }
        let repo = projects
            .repository(db, &extra.repository_id)
            .map_err(|_| bad_params("That repository isn't registered on this computer."))?;
        for branch in [&extra.base_ref, &extra.target_ref] {
            projects
                .worktrees
                .resolve_ref(&repo, branch)
                .map_err(|_| bad_params(format!("{} has no branch {branch}.", repo.name)))?;
        }
        let ids: HashSet<_> = extra.checks.iter().map(|check| check.id.as_str()).collect();
        if ids.len() != extra.checks.len() {
            return Err(bad_params(format!(
                "{}'s check IDs must be unique.",
                repo.name
            )));
        }
    }
    if !input.account_ids.is_empty() {
        // The members must already use one of them: move agents first, then leave an account out.
        members_use(db, &project.input.members, &input.account_ids)?;
    }
    if input.account_ids.len() > MAX_ACCOUNTS {
        return Err(bad_params("A project can use at most 20 accounts."));
    }
    let mut accounts = HashSet::new();
    for account in &input.account_ids {
        if !accounts.insert(account.as_str()) {
            return Err(bad_params("Each account can be chosen once."));
        }
        if !exists(
            db,
            "SELECT 1 FROM accounts WHERE id = ?1 AND deleted_at IS NULL",
            [account],
        )? {
            return Err(bad_params("That account isn't in Accounts any more."));
        }
    }
    let kept: HashSet<&str> = seen;
    let mut used = db.prepare(
        "SELECT DISTINCT chosen.repository_id, repo.name FROM task_repositories chosen
         JOIN project_tasks task ON task.id = chosen.task_id
         JOIN project_repositories repo ON repo.id = chosen.repository_id
         WHERE task.project_id = ?1",
    )?;
    let used = used
        .query_map([&project.id], |row| {
            Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
        })?
        .collect::<Result<Vec<_>, _>>()?;
    if let Some((_, name)) = used
        .iter()
        .find(|(id, _)| id != main && !kept.contains(id.as_str()))
    {
        return Err(bad_params(format!(
            "A task still works in {name}. Move or delete the task first."
        )));
    }
    Ok(())
}

/// Writes a validated `input`. Inside a transaction the caller holds ([`set`] and guided creation open one).
pub fn save(db: &Connection, project_id: &str, input: &ProjectSetupInput) -> Result<(), RpcError> {
    db.execute(
        "DELETE FROM project_extra_repositories WHERE project_id = ?1",
        [project_id],
    )?;
    for (position, extra) in input.repositories.iter().enumerate() {
        db.execute(
            "INSERT INTO project_extra_repositories VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
            params![
                project_id,
                extra.repository_id,
                position as i64,
                extra.base_ref,
                extra.target_ref,
                serde_json::to_string(&extra.checks).map_err(json)?,
            ],
        )?;
    }
    db.execute(
        "DELETE FROM project_accounts WHERE project_id = ?1",
        [project_id],
    )?;
    for (position, account) in input.account_ids.iter().enumerate() {
        db.execute(
            "INSERT INTO project_accounts VALUES (?1, ?2, ?3)",
            params![project_id, account, position as i64],
        )?;
    }
    db.execute(
        "INSERT INTO project_flags (project_id, lead_may_create) VALUES (?1, ?2)
         ON CONFLICT(project_id) DO UPDATE SET lead_may_create = excluded.lead_may_create",
        params![project_id, input.lead_may_create],
    )?;
    Ok(())
}

/// `projects.setSetup`: replaces the extra repositories and accounts and sets the lead switch. Never changes whether the
/// project needs a lead.
pub fn set(
    db: &Connection,
    projects: &Projects,
    project: &Project,
    input: &ProjectSetupInput,
) -> Result<ProjectSetup, RpcError> {
    validate(db, projects, project, input)?;
    // New refs or checks for a repository make results against the old ones stale: the project's revision moves.
    let changed = extras(db, &project.id)? != input.repositories;
    let saved = transaction(db, || {
        save(db, &project.id, input)?;
        if changed {
            projects.bump(db, project).map(Some)
        } else {
            Ok(None)
        }
    })?;
    // Every open window reads the setup again on the project's own event.
    projects.emit(protocol::Event::ProjectUpdated(
        saved.unwrap_or_else(|| project.clone()),
    ));
    get(db, project)
}

/// Marks a project as made with the setup steps: it needs exactly one lead.
pub fn mark_guided(db: &Connection, project_id: &str) -> Result<(), RpcError> {
    db.execute(
        "INSERT INTO project_flags (project_id, lead_required) VALUES (?1, 1)
         ON CONFLICT(project_id) DO UPDATE SET lead_required = 1",
        [project_id],
    )?;
    Ok(())
}

/// The repository a task works in, if it isn't its project's main one.
pub fn task_repository(db: &Connection, task_id: &str) -> Result<Option<String>, RpcError> {
    Ok(db
        .query_row(
            "SELECT repository_id FROM task_repositories WHERE task_id = ?1",
            [task_id],
            |row| row.get(0),
        )
        .optional()?)
}

/// `tasks.setRepository`: one of the project's repositories (`None` or the main one is the main one). A task that has
/// started keeps its repository.
pub fn set_task_repository(
    db: &Connection,
    project: &Project,
    task: &ProjectTask,
    repository_id: Option<&str>,
) -> Result<(), RpcError> {
    if task.input.project_id != project.id {
        return Err(bad_params("That task isn't in this project."));
    }
    let main = project.input.repository_id.as_str();
    let wanted = repository_id.filter(|id| *id != main);
    if let Some(id) = wanted
        && !exists(
            db,
            "SELECT 1 FROM project_extra_repositories WHERE project_id = ?1 AND repository_id = ?2",
            params![project.id, id],
        )?
    {
        return Err(bad_params("That repository isn't in this project."));
    }
    if task.current_attempt_id.is_some() && task_repository(db, &task.id)?.as_deref() != wanted {
        return Err(RpcError::new(
            ErrorCode::BadState,
            "A started task keeps its repository.",
        ));
    }
    match wanted {
        None => {
            db.execute(
                "DELETE FROM task_repositories WHERE task_id = ?1",
                [&task.id],
            )?;
        }
        Some(id) => {
            db.execute(
                "INSERT INTO task_repositories VALUES (?1, ?2)
                 ON CONFLICT(task_id) DO UPDATE SET repository_id = excluded.repository_id",
                params![task.id, id],
            )?;
        }
    }
    Ok(())
}

/// The project as a task in it sees it: with the task's repository, refs and checks when it works in an extra one,
/// else unchanged.
pub fn overlay(db: &Connection, mut project: Project, task_id: &str) -> Result<Project, RpcError> {
    let Some(repository_id) = task_repository(db, task_id)? else {
        return Ok(project);
    };
    if repository_id == project.input.repository_id {
        return Ok(project);
    }
    let extra = extras(db, &project.id)?
        .into_iter()
        .find(|extra| extra.repository_id == repository_id)
        .ok_or_else(|| {
            RpcError::new(
                ErrorCode::BadState,
                "This task's repository is no longer in its project.",
            )
        })?;
    project.input.repository_id = extra.repository_id;
    project.input.base_ref = extra.base_ref;
    project.input.target_ref = extra.target_ref;
    project.input.checks = extra.checks;
    Ok(project)
}

// ---- guided projects: exactly one lead, and the project's accounts ----

const ONE_LEAD: &str = "A project made with the setup steps keeps exactly one lead.";
const NEEDS_LEAD: &str = "This project needs a lead agent first.";

fn leads(members: &[ProjectMember]) -> usize {
    members
        .iter()
        .filter(|member| member.roles.contains(&ProjectRole::Lead))
        .count()
}

fn lead_required(db: &Connection, project_id: &str) -> Result<bool, RpcError> {
    Ok(db
        .query_row(
            "SELECT lead_required FROM project_flags WHERE project_id = ?1",
            [project_id],
            |row| row.get::<_, bool>(0),
        )
        .optional()?
        .unwrap_or(false))
}

/// The accounts a project's agents may use; empty is any.
fn allowed_accounts(db: &Connection, project_id: &str) -> Result<Vec<String>, RpcError> {
    Ok(db
        .prepare(
            "SELECT chosen.account_id FROM project_accounts chosen JOIN accounts ON accounts.id = chosen.account_id AND accounts.deleted_at IS NULL
             WHERE chosen.project_id = ?1",
        )?
        .query_map([project_id], |row| row.get::<_, String>(0))?
        .collect::<Result<Vec<_>, _>>()?)
}

fn account_problem(
    name: &str,
    account_id: Option<&str>,
    allowed: &[String],
) -> Result<(), RpcError> {
    if allowed.is_empty()
        || account_id.is_some_and(|account| allowed.iter().any(|id| id == account))
    {
        Ok(())
    } else {
        Err(bad_params(format!(
            "{name} must use one of this project's accounts."
        )))
    }
}

fn members_use(
    db: &Connection,
    members: &[ProjectMember],
    allowed: &[String],
) -> Result<(), RpcError> {
    for member in members {
        let bot = get_stored_bot(db, &member.bot_id)?;
        account_problem(&bot.name, bot.account_id.as_deref(), allowed)?;
    }
    Ok(())
}

/// What `Projects::members` adds for a saved project: a guided project keeps exactly one lead, and every member uses
/// one of the project's accounts. A new project has no rows yet, so nothing here applies to it.
pub fn member_rules(db: &Connection, project: &Project) -> Result<(), RpcError> {
    if lead_required(db, &project.id)? && leads(&project.input.members) != 1 {
        return Err(bad_params(ONE_LEAD));
    }
    members_use(
        db,
        &project.input.members,
        &allowed_accounts(db, &project.id)?,
    )
}

/// `tasks.start`: a guided project needs its lead before any work starts.
pub fn assert_lead(db: &Connection, project: &Project) -> Result<(), RpcError> {
    if lead_required(db, &project.id)? && leads(&project.input.members) != 1 {
        return Err(RpcError::new(ErrorCode::BadState, NEEDS_LEAD));
    }
    Ok(())
}

/// `bots.update`: an agent in an active project that limits its accounts can only move to one of them.
pub fn assert_bot_account(
    db: &Connection,
    bot_id: &str,
    account_id: Option<&str>,
) -> Result<(), RpcError> {
    let project_id: Option<String> = db
        .query_row(
            "SELECT project_id FROM project_members WHERE bot_id = ?1 AND active = 1",
            [bot_id],
            |row| row.get(0),
        )
        .optional()?;
    let Some(project_id) = project_id else {
        return Ok(());
    };
    let bot = get_stored_bot(db, bot_id)?;
    account_problem(&bot.name, account_id, &allowed_accounts(db, &project_id)?)
}

/// `projects.createGuided`: a project made with the setup steps, with its setup, all in one go or not at all. It needs
/// exactly one lead, and its members must use its accounts.
pub fn create_guided(
    db: &Connection,
    projects: &Projects,
    input: &GuidedProject,
) -> Result<Project, RpcError> {
    if leads(&input.input.members) != 1 {
        return Err(bad_params(ONE_LEAD));
    }
    let provisional = Project {
        input: input.input.clone(),
        id: String::new(),
        state: ProjectState::Active,
        revision: 1,
        created_at: String::new(),
        updated_at: String::new(),
    };
    // The members' own checks first (an agent in another project), then the setup's, then the accounts.
    projects.check_members(db, &provisional)?;
    let setup = ProjectSetupInput {
        project_id: String::new(),
        repositories: input.repositories.clone(),
        account_ids: input.account_ids.clone(),
        lead_may_create: input.lead_may_create,
    };
    validate(db, projects, &provisional, &setup)?;
    members_use(db, &input.input.members, &input.account_ids)?;
    projects.create_with(db, input.input.clone(), |project| {
        save(db, &project.id, &setup)?;
        mark_guided(db, &project.id)
    })
}
