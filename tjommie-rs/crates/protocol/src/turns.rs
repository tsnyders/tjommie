//! `turns.ts`: how many agent turns may run at once, which are running and which wait in line (many-agents plan).

use serde::{Deserialize, Serialize};

/// `turns.line` / `turns.changed`: the limit, the agents whose turn runs, and those waiting, first in line first.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TurnLine {
    pub limit: u32,
    pub running: Vec<String>,
    pub waiting: Vec<String>,
}

/// `turns.setLimit` params: between 1 and 10.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SetTurnLimit {
    pub limit: u32,
}
