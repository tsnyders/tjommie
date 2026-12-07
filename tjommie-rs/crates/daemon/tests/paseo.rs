//! Paseo's agent profiles (providers and imports plan, task 5): read-only from `~/.paseo/config.json`.

use daemon::paseo::profiles_in;

#[test]
fn reads_paseo_profiles() {
    let home = tempfile::tempdir().unwrap();
    std::fs::create_dir(home.path().join(".paseo")).unwrap();
    std::fs::write(
        home.path().join(".paseo").join("config.json"),
        serde_json::json!({ "daemon": { "agentProfiles": [
            { "id": "p1", "name": "Kuumba - Small Worker — Gemini", "provider": "antigravity", "model": "gemini-4-hydrogen",
              "notes": "Small edits.", "modeId": "auto", "thinkingOptionId": "low" },
            { "id": "p2", "name": "Lead Developer", "provider": "codex", "model": "gpt-6.1-sol" }
        ] } })
        .to_string(),
    )
    .unwrap();
    let profiles = profiles_in(home.path());
    assert_eq!(profiles.len(), 2);
    assert_eq!(profiles[0].name, "Kuumba - Small Worker — Gemini");
    assert_eq!(profiles[0].notes, "Small edits.");
    assert_eq!(profiles[1].notes, "", "notes are optional");
    assert_eq!(
        (profiles[0].mode.as_str(), profiles[0].thinking.as_str()),
        ("auto", "low")
    );
    assert_eq!(
        (profiles[1].mode.as_str(), profiles[1].thinking.as_str()),
        ("", "")
    );
}

#[test]
fn no_paseo_gives_none() {
    let home = tempfile::tempdir().unwrap();
    assert!(profiles_in(home.path()).is_empty());
    std::fs::create_dir(home.path().join(".paseo")).unwrap();
    std::fs::write(home.path().join(".paseo").join("config.json"), "not json").unwrap();
    assert!(
        profiles_in(home.path()).is_empty(),
        "an unreadable config gives none"
    );
}
