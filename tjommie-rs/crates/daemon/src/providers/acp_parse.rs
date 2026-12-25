//! Pure decoding of the ACP messages OpenCode and Antigravity send.

use serde_json::{Map, Value, json};
use std::path::Path;

use super::acp::AcpKind;
use super::activity_labels::plain_activity_text;
use super::{ApprovalAnswer, TokenUsage, js};
use protocol::model::Autonomy;

/// OpenCode's permission rules. The keys named here replace a more specific `allow` from the user's own
/// config, which a `"*"` alone would leave standing; a key not named (`write`) falls under `"*"`.
/// `execute` runs a small script and never asks itself; each tool or web request inside it does.
/// The `DENIED` tools never ask either, and they work where Tjommie cannot see or count it: subagents and
/// automations start turns of their own, `classify` sends text to a model other than the agent's, and `question`
/// waits for an answer Tjommie cannot show (its own `ask_user` does that).
pub fn permissions(autonomy: Autonomy) -> Value {
    const DENIED: [&str; 7] = [
        "task",
        "subagent",
        "automation_*",
        "classify",
        "opencode_session_*",
        "opencode_worktree_*",
        "question",
    ];
    const KEYS: [&str; 15] = [
        "*",
        "read",
        "glob",
        "grep",
        "list",
        "edit",
        "bash",
        "shell",
        "external_directory",
        "skill",
        "lsp",
        "webfetch",
        "websearch",
        "codesearch",
        "todowrite",
    ];
    KEYS.into_iter()
        .map(|key| {
            // Inside a git repository OpenCode counts the whole repository as inside. The order matters.
            // Removing one of OpenCode's worktrees is an `edit` that skips the `external_directory` check.
            if autonomy == Autonomy::Folder && matches!(key, "read" | "edit") {
                let rules = json!({ "*": "allow", "*/opencode/worktree/*": "ask", "../*": "ask" });
                return (key.to_string(), rules);
            }
            let allowed = match autonomy {
                Autonomy::Full => true,
                Autonomy::Folder => matches!(key, "glob" | "grep" | "list"),
                Autonomy::Ask => false,
            };
            (
                key.to_string(),
                if allowed { "allow" } else { "ask" }.into(),
            )
        })
        .chain(DENIED.map(|key| (key.to_string(), "deny".into())))
        .collect::<Map<_, _>>()
        .into()
}

/// A tool call as far as it is known; later updates fill in what the first message left out.
#[derive(Debug, Default, Clone, PartialEq)]
pub struct ToolCall {
    pub name: String,
    pub title: String,
    pub kind: String,
    pub input: Map<String, Value>,
}

impl ToolCall {
    pub fn update(&mut self, call: &Value) {
        for (field, key) in [
            (&mut self.name, "name"),
            (&mut self.title, "title"),
            (&mut self.kind, "kind"),
        ] {
            if let Some(text) = call[key].as_str() {
                *field = text.into();
            }
        }
        if let Some(input) = call["rawInput"].as_object() {
            self.input.extend(input.clone());
        }
    }

    fn input_text(&self, keys: &[&str]) -> Option<&str> {
        keys.iter()
            .find_map(|key| self.input.get(*key)?.as_str())
            .filter(|text| !text.is_empty())
    }

    pub fn command(&self) -> Option<&str> {
        self.input_text(&["command", "CommandLine"])
    }

    pub fn label(&self) -> String {
        match (self.input.get("ServerName"), self.input.get("ToolName")) {
            (Some(Value::String(server)), Some(Value::String(tool))) => format!("{server}.{tool}"),
            _ if self.command().is_some() => "Shell".into(),
            _ if self.kind == "edit" => "Edit".into(),
            _ if self.kind == "read" => "Read".into(),
            _ if !self.name.is_empty() => self.name.clone(),
            _ => "Tool".into(),
        }
    }

    pub fn summary(&self) -> String {
        let text = self
            .command()
            .or_else(|| self.input_text(&["path", "filePath", "file_path", "TargetFile"]))
            .unwrap_or(&self.title);
        plain_activity_text(text)
    }
}

/// The MCP tool a permission request is for, when the request is for exactly one call of one tool.
/// Antigravity names it. OpenCode sends code, which may hold anything: only `tools.<server>.<tool>(JSON)`,
/// optionally returned or awaited, counts.
pub fn mcp_call(call: &ToolCall, kind: AcpKind, servers: &[&str]) -> Option<(String, String)> {
    if kind == AcpKind::Antigravity && call.name == "call_mcp_tool" {
        let server = call.input.get("ServerName")?.as_str()?;
        let tool = call.input.get("ToolName")?.as_str()?;
        return Some((server.into(), tool.into()));
    }
    if call.name != "execute" || call.input.len() != 1 {
        return None;
    }
    let mut code = call.input.get("code")?.as_str()?.trim();
    for prefix in ["return ", "await "] {
        code = code.strip_prefix(prefix).unwrap_or(code);
    }
    let code = code.strip_suffix(';').unwrap_or(code);
    let code = code.strip_prefix("tools.")?.strip_suffix(')')?;
    let (name, arguments) = code.split_once('(')?;
    let (server, tool) = name.split_once('.')?;
    let plain = !tool.is_empty() && tool.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_');
    let arguments = arguments.trim();
    let data = arguments.is_empty() || serde_json::from_str::<Value>(arguments).is_ok();
    (plain && data && servers.contains(&server)).then(|| (server.into(), tool.into()))
}

/// The option to answer with. An answer the program did not offer falls back to a safer one, never to a
/// wider one; `None` means cancel. "Always" is sent as "once": Tjommie remembers the rule itself, and the
/// program's own "always" would outlive the bot's settings.
pub fn choose_option(options: &Value, answer: ApprovalAnswer) -> Option<String> {
    let wanted: &[&str] = match answer {
        ApprovalAnswer::Once | ApprovalAnswer::Always => &["allow_once", "reject_once"],
        ApprovalAnswer::Deny => &["reject_once", "reject_always"],
    };
    let options = options.as_array()?;
    wanted.iter().find_map(|kind| {
        options.iter().find(|option| option["kind"] == *kind)?["optionId"]
            .as_str()
            .map(str::to_string)
    })
}

pub fn permission_outcome(option: Option<String>) -> Value {
    match option {
        Some(id) => json!({ "outcome": { "outcome": "selected", "optionId": id } }),
        None => json!({ "outcome": { "outcome": "cancelled" } }),
    }
}

fn same_folder(a: &str, b: &str) -> bool {
    let real = |path: &str| {
        let path = Path::new(path);
        path.is_absolute()
            .then(|| path.canonicalize().ok())
            .flatten()
    };
    Path::new(a) == Path::new(b) || real(a).is_some_and(|a| Some(a) == real(b))
}

/// The approval card: summary, detail and the rule "Always allow" remembers. A command for another folder than
/// the bot's says which, and gets no rule: the rule names only the command, so it would run anywhere.
pub fn approval_text(
    call: &ToolCall,
    folder: &str,
    mcp: Option<&(String, String)>,
) -> (String, String, String, Option<String>) {
    if let Some((server, tool)) = mcp {
        let name = format!("{server}.{tool}");
        return (
            name.clone(),
            format!("Use {name}"),
            details(&call.input),
            Some(format!("acp-mcp:{name}")),
        );
    }
    if let Some(command) = call.command() {
        let elsewhere = call
            .input_text(&["cwd", "Cwd"])
            .filter(|cwd| !same_folder(cwd, folder));
        if let Some(cwd) = elsewhere {
            return (
                "Shell".into(),
                format!("Run {} in {cwd}", js::slice(command, 200)),
                format!("{command}\n\nIn folder: {cwd}"),
                None,
            );
        }
        return (
            "Shell".into(),
            format!("Run {}", js::slice(command, 200)),
            command.into(),
            Some(format!("acp-shell:{command}")),
        );
    }
    let summary = match call.summary() {
        text if call.kind == "edit" => format!("Change {text}"),
        text => format!("Use {}: {text}", call.label()),
    };
    (call.label(), summary, details(&call.input), None)
}

fn details(input: &Map<String, Value>) -> String {
    let text = serde_json::to_string_pretty(input).unwrap_or_default();
    js::slice(&text, 4000).to_string()
}

/// `agy` reports a failed turn as a text chunk and still says it ended well.
pub fn agy_failure(chunk: &str) -> Option<String> {
    let text = chunk.trim();
    let failed = ["⚠ agent executor error:", "⚠ There was a network issue"]
        .iter()
        .any(|start| text.starts_with(start));
    let status = |code: &str| text.contains(&format!("Error {code},"));
    failed.then(|| {
        if status("401") || status("403") {
            "The provider refused the sign-in or key.".into()
        } else if status("429") {
            "The provider's limit was reached. Try again later.".into()
        } else {
            text.into()
        }
    })
}

/// `session/prompt`'s `usage`. Its `inputTokens` leaves out what came from the cache.
pub fn token_usage(usage: &Value) -> Option<TokenUsage> {
    let usage = usage.as_object()?;
    let number = |key| usage.get(key).and_then(Value::as_f64).unwrap_or(0.0);
    Some(TokenUsage {
        input: number("inputTokens") + number("cachedWriteTokens"),
        cached_input: number("cachedReadTokens"),
        output: number("outputTokens"),
        reasoning: number("thoughtTokens"),
    })
}

/// What a failure means, in plain English. `text` is the program's own message.
pub fn plain_error(code: i64, text: &str) -> String {
    let lower = text.to_lowercase();
    let starts = |status: &str| lower.starts_with(status);
    let reason = if starts("402:") || lower.contains("insufficient credit") {
        "There is no credit left at the provider."
    } else if starts("429:") || lower.contains("rate limit") {
        "The provider is limiting requests. Try again later."
    } else if lower.contains("context length") || lower.contains("context window") {
        "The conversation is too long for this model. Start a new one or pick a larger model."
    } else if code == -32000 || starts("401:") || starts("403:") {
        "The provider refused the sign-in or key."
    } else {
        return text.into();
    };
    format!("{reason} ({text})")
}
