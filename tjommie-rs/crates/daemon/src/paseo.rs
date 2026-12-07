//! Paseo's agent profiles on this computer, read-only, for Settings' Import from Paseo: `<home>/.paseo/config.json`,
//! `daemon.agentProfiles`. A missing or unreadable file gives none.

use std::path::Path;

use protocol::project_chat::PaseoProfile;
use serde_json::Value;

/// The profiles under `home`'s `.paseo/config.json`.
pub fn profiles_in(home: &Path) -> Vec<PaseoProfile> {
    let Ok(text) = std::fs::read_to_string(home.join(".paseo").join("config.json")) else {
        return Vec::new();
    };
    let Ok(config) = serde_json::from_str::<Value>(&text) else {
        return Vec::new();
    };
    let field = |profile: &Value, key: &str| profile[key].as_str().unwrap_or_default().to_owned();
    config["daemon"]["agentProfiles"]
        .as_array()
        .map(|profiles| {
            profiles
                .iter()
                .filter(|profile| profile["name"].is_string() && profile["provider"].is_string())
                .map(|profile| PaseoProfile {
                    id: field(profile, "id"),
                    name: field(profile, "name"),
                    provider: field(profile, "provider"),
                    model: field(profile, "model"),
                    notes: field(profile, "notes"),
                    mode: field(profile, "modeId"),
                    thinking: field(profile, "thinkingOptionId"),
                })
                .collect()
        })
        .unwrap_or_default()
}

/// `paseo.profiles`: the daemon user's Paseo profiles.
pub fn profiles() -> Vec<PaseoProfile> {
    // The platform's home: HOME on a Mac, the user's profile on Windows.
    std::env::home_dir()
        .map(|home| profiles_in(&home))
        .unwrap_or_default()
}
