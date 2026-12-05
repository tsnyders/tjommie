//! `projectSetup.ts`: what a project holds beyond its strict `Project` object, kept apart so older apps never see it.
//! Its extra repositories (each with its own branches and checks), the accounts its agents may use, whether it was made
//! with the setup steps (and so needs one lead), whether its lead may create agents without asking, and a task's
//! repository.

use serde::{Deserialize, Serialize};

use crate::projects::{ProjectCheck, ProjectInput};

/// One of a project's extra repositories: refs are `refs/heads/...`, as the project's own are.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProjectRepositorySettings {
    pub repository_id: String,
    pub base_ref: String,
    pub target_ref: String,
    pub checks: Vec<ProjectCheck>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProjectSetup {
    pub project_id: String,
    pub repositories: Vec<ProjectRepositorySettings>,
    pub account_ids: Vec<String>,
    pub lead_required: bool,
    pub lead_may_create: bool,
}

/// `projects.setSetup` params. The lists replace what was saved.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProjectSetupInput {
    pub project_id: String,
    pub repositories: Vec<ProjectRepositorySettings>,
    pub account_ids: Vec<String>,
    pub lead_may_create: bool,
}

/// `projects.createGuided` params: a project made with the setup steps.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GuidedProject {
    pub input: ProjectInput,
    pub repositories: Vec<ProjectRepositorySettings>,
    pub account_ids: Vec<String>,
    pub lead_may_create: bool,
}

/// A task's repository; `None` is its project's main one.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TaskRepository {
    pub task_id: String,
    pub repository_id: Option<String>,
}
