//! `cowork.ts`: CoWork status notes shared through a project's Git remote.

use serde::{Deserialize, Serialize};

/// One active task in a note: its title, its branch and base, and the repo-relative files it changes.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CoworkWork {
    pub task: String,
    pub branch: String,
    pub base: String,
    pub files: Vec<String>,
}

/// What a person's Tjommie publishes to `refs/tjommie/cowork/<id>`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct CoworkNote {
    pub v: u8,
    pub id: String,
    pub name: String,
    pub updated_at: String,
    pub work: Vec<CoworkWork>,
    pub branches: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CoworkSettings {
    pub enabled: bool,
    pub name: String,
    pub remote: String,
    pub id: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum CoworkFriendState {
    Pending,
    Friend,
    Ignored,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CoworkBranch {
    pub name: String,
    pub files: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CoworkFriend {
    pub id: String,
    pub name: String,
    pub state: CoworkFriendState,
    pub updated_at: Option<String>,
    pub idle: bool,
    pub work: Vec<CoworkWork>,
    pub branches: Vec<CoworkBranch>,
    pub overlap: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CoworkMe {
    pub name: String,
    pub work: Vec<CoworkWork>,
    pub branches: Vec<CoworkBranch>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CoworkView {
    pub project_id: String,
    pub settings: Option<CoworkSettings>,
    pub me: Option<CoworkMe>,
    pub friends: Vec<CoworkFriend>,
    pub last_sync_at: Option<String>,
    pub problem: Option<String>,
}

/// `cowork.configure` params.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CoworkConfigure {
    pub project_id: String,
    pub enabled: bool,
    pub name: String,
    pub remote: String,
}

/// What `cowork.setFriend` makes of a friend. `Removed` forgets them until their next note.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum CoworkFriendChange {
    Friend,
    Ignored,
    Removed,
}

/// `cowork.setFriend` params.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CoworkSetFriend {
    pub project_id: String,
    pub friend_id: String,
    pub state: CoworkFriendChange,
}
