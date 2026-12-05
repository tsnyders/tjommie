//! Claude's model list for `models.list`. Codex asks its app server (`Setup::list_models`).

use protocol::model::ModelInfo;

/// `CLAUDE_MODELS`: Claude Code takes these aliases and resolves the latest model behind each.
pub fn claude_models() -> Vec<ModelInfo> {
    [
        ("sonnet", "Claude Sonnet (latest)", true),
        ("opus", "Claude Opus (latest)", false),
        ("haiku", "Claude Haiku (latest)", false),
        ("claude-fable-5-2", "Claude Fable 5.2", false),
        ("claude-opus-5-5", "Claude Opus 5.5", false),
        ("claude-sonnet-5-5", "Claude Sonnet 5.5", false),
        ("claude-haiku-5-5", "Claude Haiku 5.5", false),
    ]
    .map(|(id, label, is_default)| ModelInfo {
        id: id.to_owned(),
        label: label.to_owned(),
        is_default,
    })
    .to_vec()
}

/// How many tokens a Claude model holds in memory, from Anthropic's model table (the claude-api reference, cached
/// 2026-11-03). The CLI reports full ids, some with a date (`claude-haiku-4-5-20251001`); an alias or an id not in the
/// table is `None`, and the gauge then shows only what is used.
pub fn claude_window(model: &str) -> Option<u64> {
    let id = match model.rsplit_once('-') {
        Some((head, date)) if date.len() == 8 && date.bytes().all(|b| b.is_ascii_digit()) => head,
        _ => model,
    };
    match id {
        "claude-fable-5-2" | "claude-fable-5-1" | "claude-fable-5" | "claude-mythos-5-2"
        | "claude-mythos-5-1" | "claude-opus-5-5" | "claude-opus-5" | "claude-opus-4-8"
        | "claude-opus-4-7" | "claude-opus-4-6" | "claude-sonnet-5-5" | "claude-sonnet-5"
        | "claude-sonnet-4-6" | "claude-haiku-5-5" => Some(1_000_000),
        "claude-haiku-4-5" => Some(200_000),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn known_models_have_their_window() {
        assert_eq!(claude_window("claude-opus-5-5"), Some(1_000_000));
        assert_eq!(claude_window("claude-haiku-4-5"), Some(200_000));
        // The CLI reports dated ids for some models.
        assert_eq!(claude_window("claude-haiku-4-5-20251001"), Some(200_000));
    }

    #[test]
    fn unknown_window_reports_used_only() {
        assert_eq!(claude_window("claude-opus-4-1"), None);
        assert_eq!(claude_window("sonnet"), None);
    }
}
