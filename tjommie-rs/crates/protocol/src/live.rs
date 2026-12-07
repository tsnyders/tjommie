//! `live.ts`: Live work — every agent at work or in line: what it works on and where, how far along, its tokens and
//! memory. The daemon keeps it per running turn and sends `live.changed` when it changes.

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LiveWork {
    pub bot_id: String,
    /// `false`: waiting in line at `place` (first is 1).
    pub working: bool,
    pub place: Option<u32>,
    pub started_at: Option<String>,
    /// "Its chat", a room's name, a task's title, a routine's name, "Its own follow-up"…
    pub doing: String,
    pub project: Option<String>,
    pub repository: Option<String>,
    pub steps_done: u32,
    pub steps_total: u32,
    /// The step being done, when the CLI keeps a to-do list.
    pub step: Option<String>,
    pub tools: u32,
    pub turn_tokens: u64,
    pub context_used: Option<u64>,
    pub context_window: Option<u64>,
}
