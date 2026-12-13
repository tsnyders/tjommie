//! `migration.ts`: bringing agents in from a copied Tjommie data folder (plan 2026-12-09-mac-m3 §4.4-4.8). Local-only:
//! the daemon refuses a paired device.

use serde::{Deserialize, Serialize};

use crate::model::Provider;

/// `fresh`: "Start fresh" or "Not now". `dismissed`: the offer was closed. `imported`: an import ran.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ImportChoice {
    Fresh,
    Imported,
    Dismissed,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ImportSummary {
    /// The source data folder's name, as the user would recognise it.
    pub source: String,
    /// When the import finished, an ISO time.
    pub at: String,
    pub imported: u32,
    /// Agents already on this computer (same id), left as they were.
    pub skipped: u32,
    pub routines_paused: u32,
    /// Imported agents that had a project folder, which was cleared: the user picks one on this computer.
    pub needs_folder: Vec<String>,
    /// Providers the imported agents use: each needs a sign-in on this computer.
    pub needs_sign_in: Vec<Provider>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ImportState {
    pub choice: Option<ImportChoice>,
    pub last: Option<ImportSummary>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ImportChoose {
    pub choice: ImportChoice,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum ImportAgentStatus {
    New,
    /// The same agent id is on this computer: it is skipped.
    AlreadyHere,
    /// Another agent here has its name: it comes in as `to`.
    Renamed {
        to: String,
    },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ImportAgent {
    pub id: String,
    pub name: String,
    pub provider: Provider,
    pub model: String,
    pub messages: u64,
    /// The agent's home folder files.
    pub bytes: u64,
    /// The shared files its chats and rooms hold, copied when History and Files are both on. The space a run needs is
    /// the sum over the picked agents not already here of `bytes`, plus `file_bytes` with History on, when Files is on.
    pub file_bytes: u64,
    pub status: ImportAgentStatus,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ImportPreview {
    pub source: String,
    pub agents: Vec<ImportAgent>,
    pub routines: u32,
    /// Home folders and attachments: what the Files switch copies.
    pub total_bytes: u64,
    /// `None` when this computer can't tell: the import isn't held back for it.
    pub free_bytes: Option<u64>,
}

/// A data root: the folder that holds `data/tjommie.db`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ImportFolder {
    pub folder: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ImportRun {
    pub folder: String,
    /// The agent ids to bring in.
    pub agents: Vec<String>,
    pub history: bool,
    pub routines: bool,
    pub files: bool,
}

/// Sent only to the connection that called `import.run`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ImportProgress {
    pub done_bytes: u64,
    pub total_bytes: u64,
}
