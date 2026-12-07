//! `botDetails.ts`: each agent's thinking level and the Paseo profile it came from, kept apart from the strict `Bot`.

use serde::{Deserialize, Serialize};

/// How hard the model thinks. Absent means the CLI's default.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Effort {
    Low,
    Medium,
    High,
    Xhigh,
    Max,
}

impl Effort {
    /// The word the CLIs take.
    pub fn as_str(self) -> &'static str {
        match self {
            Effort::Low => "low",
            Effort::Medium => "medium",
            Effort::High => "high",
            Effort::Xhigh => "xhigh",
            Effort::Max => "max",
        }
    }
}

/// `bots.details` / `bots.setDetails`. Both fields absent removes the agent's details.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BotDetails {
    pub bot_id: String,
    pub effort: Option<Effort>,
    pub paseo_id: Option<String>,
}
