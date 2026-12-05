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
