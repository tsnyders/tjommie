//! `projectChat.ts`: the project chat's data, kept apart from the strict wire objects so older apps never see it: how
//! full an agent's memory is, agents' one-line descriptions, and the agents a project's lead drafts for the owner.

use serde::{Deserialize, Serialize};

use crate::model::Provider;
use crate::projects::ProjectRole;

/// `chat.context`: the memory in use and the model's window as the provider last reported them; unknown is `None`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ChatContext {
    pub used: Option<u64>,
    pub window: Option<u64>,
    pub model: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BotDescription {
    pub bot_id: String,
    pub text: String,
}

/// `bots.setDescription` params. Empty text removes the description.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SetDescription {
    pub bot_id: String,
    pub text: String,
}

/// What a draft (or the New agent form) says the agent will be.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AgentDraftFields {
    pub name: String,
    pub role: ProjectRole,
    pub provider: Provider,
    pub model: String,
    pub account_id: Option<String>,
    pub description: String,
    pub instructions: String,
}

/// A pending agent the project's lead drafted for the owner to review.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AgentDraft {
    pub id: String,
    pub project_id: String,
    pub lead_id: String,
    pub fields: AgentDraftFields,
    pub name_taken: bool,
    pub created_at: String,
}

/// `paseo.profiles`: one of Paseo's agent profiles on the daemon's computer, as Paseo saves it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PaseoProfile {
    pub id: String,
    pub name: String,
    /// Paseo's provider id (`claude`, `claude-shelftech`, `codex`, `antigravity`, `opencode`…).
    pub provider: String,
    pub model: String,
    /// The profile's notes: its role and rules, the agent's instructions when imported.
    pub notes: String,
    /// Paseo's mode (`auto`, `plan`, `auto-review`, `build`…); empty when unset.
    pub mode: String,
    /// Paseo's thinking option (`low`, `medium`, `high`, `xhigh`, `max`, `default`…); empty when unset.
    pub thinking: String,
}

/// `chat.handOver` params: `bot_id`'s next answer in its own chat first reads the recent conversation of `from_bot_id`'s.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HandOver {
    pub bot_id: String,
    pub from_bot_id: String,
}

/// `projects.saveDraft` params: the draft, and the agent the owner made from it (with `bots.create` and the team's
/// update, as the New agent form does).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SaveDraft {
    pub id: String,
    pub bot_id: String,
}
