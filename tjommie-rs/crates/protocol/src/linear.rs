//! `linear.ts`: Linear per project, read only. Linear accounts (a personal API key the daemon keeps), and a project's link
//! to a Linear team whose open tickets its agents read. Kept apart from the strict wire objects.

use serde::{Deserialize, Serialize};

use crate::accounts::ApiKey;

/// A Linear account as Linear names it; its key never leaves the daemon.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LinearAccount {
    pub id: String,
    pub name: String,
    pub email: String,
}

/// `linear.addAccount`: the key, sent once to be checked with Linear and kept.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AddLinearAccount {
    pub key: ApiKey,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LinearAccountId {
    pub account_id: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LinearTeam {
    pub id: String,
    pub key: String,
    pub name: String,
}

/// A Linear project or label to narrow the watched tickets to.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LinearChoice {
    pub id: String,
    pub name: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LinearTeamParams {
    pub account_id: String,
    pub team_id: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LinearTeamFilters {
    pub projects: Vec<LinearChoice>,
    pub labels: Vec<LinearChoice>,
}

/// What a project watches: a team's open tickets, in any of `project_ids` and with any of `label_ids` (empty: all).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProjectLinearLink {
    pub account_id: String,
    pub team_id: String,
    pub project_ids: Vec<String>,
    pub label_ids: Vec<String>,
}

/// A linked project: its link, the team, how many open tickets were last read, when, and why the last read failed.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProjectLinear {
    pub project_id: String,
    pub link: ProjectLinearLink,
    pub team_key: String,
    pub team_name: String,
    pub watching: u32,
    pub read_at: Option<String>,
    pub problem: Option<String>,
}

/// `projects.linear` / `projects.setLinear`: `None` for a project without a link.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProjectLinearState {
    pub linear: Option<ProjectLinear>,
}

/// `projects.setLinear`: a link, or `None` to disconnect.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SetProjectLinear {
    pub project_id: String,
    pub link: Option<ProjectLinearLink>,
}
