//! Antigravity (`agy acp`) and OpenCode (`opencode acp`) over the Agent Client Protocol: JSON-RPC 2.0 lines on the
//! CLI's stdio. One session is one CLI process and one ACP session in it.
//!
//! `initialize` → `session/load` (a saved session; the updates it replays are ignored) or `session/new` → the model,
//! with `session/set_config_option` when the session offered config options, else `session/set_model` → one
//! `session/prompt` per turn. `session/update` streams the turn; `session/request_permission` asks for approvals; Stop
//! sends `session/cancel`. ACP has no system prompt, so the agent's instructions lead the first prompt of a new session.
//! These CLIs report no usage, cost or limits.

use std::collections::{BTreeMap, HashMap};
use std::sync::{Arc, Mutex, Weak};
use std::time::Duration;

use crate::cli::BoxFuture;
use protocol::model::Autonomy;
use serde_json::{Value, json};
use tokio::sync::mpsc;

use super::codex_rpc::{CodexServer, JsonRpcLines, RpcId, launch_rpc_server};
use super::{
    Approval, ApprovalAnswer, McpServer, ProviderError, ProviderEvent, ProviderSession,
    StartOptions, Subscribers, TurnResult,
};
use crate::cli::{CliCommand, CliExit, CliHost, wait_for_cli_exit};

/// How long one turn may run before Tjommie gives up waiting for its end.
const TURN_LIMIT: Duration = Duration::from_secs(6 * 60 * 60);

/// The environment `<cli> acp` starts with: the session's own, and for OpenCode, which edits and runs commands without
/// asking unless its config says otherwise, every permission set to ask when the agent has less than Full autonomy (its
/// questions then come as `session/request_permission`). Antigravity's `agy acp` asks by default.
pub fn launch_env(label: &str, options: &StartOptions) -> BTreeMap<String, String> {
    let mut env = options.env.clone();
    if label == "OpenCode" && options.autonomy != Autonomy::Full {
        env.insert(
            "OPENCODE_CONFIG_CONTENT".into(),
            json!({ "permission": "ask" }).to_string(),
        );
    }
    env
}

/// `<cli> acp` with `env`, in `cwd`, without any handshake.
pub async fn start_acp_server<H: CliHost + ?Sized>(
    host: &H,
    cmd: &CliCommand,
    env: &BTreeMap<String, String>,
    cwd: &str,
    label: &'static str,
) -> Result<(CodexServer, Arc<Mutex<String>>), ProviderError> {
    launch_rpc_server(host, cmd, vec!["acp".into()], env, cwd, label, true).await
}

fn failed(message: impl Into<String>) -> ProviderError {
    ProviderError::Failed(message.into())
}

struct State {
    server: Option<Arc<CodexServer>>,
    stderr: Arc<Mutex<String>>,
    session_id: String,
    /// While `session/load` replays the saved conversation, its updates are not this session's.
    loading: bool,
    /// The instructions haven't gone with a prompt yet (a new session).
    fresh: bool,
    in_turn: bool,
    streamed: bool,
    approvals: HashMap<String, (RpcId, Vec<Value>)>,
    approvals_made: u64,
    closed: bool,
}

struct Inner {
    host: Arc<dyn CliHost>,
    cmd: CliCommand,
    options: StartOptions,
    label: &'static str,
    subscribers: Subscribers,
    state: Mutex<State>,
}

impl Inner {
    fn lock(&self) -> std::sync::MutexGuard<'_, State> {
        self.state
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    fn emit(&self, event: ProviderEvent) {
        self.subscribers.emit(event);
    }

    fn rpc(&self) -> Result<Arc<JsonRpcLines>, ProviderError> {
        self.lock()
            .server
            .as_ref()
            .map(|server| Arc::clone(&server.rpc))
            .ok_or_else(|| failed(format!("The {} session isn't running", self.label)))
    }

    fn mcp_servers(&self) -> Value {
        Value::Array(
            self.options
                .mcp_servers
                .iter()
                .map(|server| match server {
                    McpServer::Http {
                        name, url, headers, ..
                    } => json!({
                        "type": "http",
                        "name": name,
                        "url": url,
                        "headers": headers
                            .iter()
                            .map(|(name, value)| json!({ "name": name, "value": value }))
                            .collect::<Vec<_>>(),
                    }),
                    McpServer::Stdio {
                        name,
                        command,
                        args,
                        env,
                        ..
                    } => json!({
                        "name": name,
                        "command": command,
                        "args": args,
                        "env": env
                            .iter()
                            .map(|(name, value)| json!({ "name": name, "value": value }))
                            .collect::<Vec<_>>(),
                    }),
                })
                .collect(),
        )
    }

    async fn start(self: Arc<Self>) -> Result<(), ProviderError> {
        let (server, stderr) = self
            .host
            .start_acp_server(
                &self.cmd,
                &launch_env(self.label, &self.options),
                &self.options.cwd,
                self.label,
            )
            .await?;
        let server = Arc::new(server);
        let rpc = Arc::clone(&server.rpc);
        let weak = Arc::downgrade(&self);
        rpc.set_on_notification({
            let weak = Weak::clone(&weak);
            move |method, params| {
                if let Some(inner) = weak.upgrade() {
                    inner.on_notification(method, &params);
                }
            }
        });
        rpc.set_on_request({
            let weak = Weak::clone(&weak);
            move |id, method, params| {
                if let Some(inner) = weak.upgrade() {
                    inner.on_request(id, method, &params);
                }
            }
        });
        server.exit.on_exit({
            let weak = Weak::clone(&weak);
            move |exit| {
                if let Some(inner) = weak.upgrade() {
                    inner.on_exit(exit);
                }
            }
        });
        {
            let mut state = self.lock();
            state.server = Some(Arc::clone(&server));
            state.stderr = stderr;
        }
        let initialize = json!({
            "protocolVersion": 1,
            "clientCapabilities": { "fs": { "readTextFile": false, "writeTextFile": false }, "terminal": false },
            "clientInfo": { "name": "tjommie", "title": "Tjommie", "version": "0.1.0" },
        });
        rpc.request_with_timeout("initialize", initialize, Duration::from_secs(60))
            .await?;
        let cwd = self.options.cwd.clone();
        let mcp = self.mcp_servers();
        // A saved session first; one the CLI no longer knows starts afresh.
        let mut opened = None;
        if let Some(saved) = &self.options.resume_id {
            self.lock().loading = true;
            let loaded = rpc
                .request(
                    "session/load",
                    json!({ "sessionId": saved, "cwd": cwd, "mcpServers": mcp }),
                )
                .await;
            self.lock().loading = false;
            if let Ok(result) = loaded {
                opened = Some((saved.clone(), result, false));
            }
        }
        let (session_id, result, fresh) = match opened {
            Some(opened) => opened,
            None => {
                let result = rpc
                    .request("session/new", json!({ "cwd": cwd, "mcpServers": mcp }))
                    .await?;
                let id = result["sessionId"]
                    .as_str()
                    .ok_or_else(|| failed(format!("{} gave no session id", self.label)))?
                    .to_owned();
                (id, result, true)
            }
        };
        {
            let mut state = self.lock();
            state.session_id = session_id.clone();
            state.fresh = fresh;
        }
        self.emit(ProviderEvent::Session {
            cli_session_id: session_id.clone(),
        });
        self.set_model(&rpc, &session_id, &result).await;
        self.set_effort(&rpc, &session_id, &result).await;
        Ok(())
    }

    /// The agent's thinking level, when the session offers a `thought_level` option with that value; else nothing.
    async fn set_effort(&self, rpc: &JsonRpcLines, session_id: &str, opened: &Value) {
        let Some(effort) = self.options.effort else {
            return;
        };
        let offered = opened["configOptions"].as_array().and_then(|options| {
            options.iter().find_map(|option| {
                let fits = option["category"] == "thought_level"
                    && option["options"].as_array().is_some_and(|values| {
                        values.iter().any(|value| {
                            value["value"]
                                .as_str()
                                .is_some_and(|value| value.eq_ignore_ascii_case(effort.as_str()))
                        })
                    });
                fits.then(|| option["id"].clone())
            })
        });
        if let Some(id) = offered {
            let _ = rpc
                .request(
                    "session/set_config_option",
                    json!({ "sessionId": session_id, "configId": id, "value": effort.as_str() }),
                )
                .await;
        }
    }

    /// The agent's model: through the session's "model" config option when it has one, else `session/set_model`. A
    /// model the CLI refuses leaves its own default.
    async fn set_model(&self, rpc: &JsonRpcLines, session_id: &str, opened: &Value) {
        let model = self.options.model.trim();
        if model.is_empty() {
            return;
        }
        let configurable = opened["configOptions"]
            .as_array()
            .is_some_and(|options| options.iter().any(|option| option["id"] == "model"));
        let by_option = json!({ "sessionId": session_id, "configId": "model", "value": model });
        let by_model = json!({ "sessionId": session_id, "modelId": model });
        let set = if configurable {
            rpc.request("session/set_config_option", by_option).await
        } else {
            rpc.request("session/set_model", by_model).await
        };
        if set.is_err() && configurable {
            let _ = rpc
                .request(
                    "session/set_model",
                    json!({ "sessionId": session_id, "modelId": model }),
                )
                .await;
        }
    }

    fn on_notification(&self, method: &str, params: &Value) {
        if method != "session/update" || self.lock().loading {
            return;
        }
        let update = &params["update"];
        match update["sessionUpdate"].as_str() {
            Some("agent_message_chunk") => {
                if let Some(text) = update["content"]["text"].as_str()
                    && !text.is_empty()
                {
                    self.lock().streamed = true;
                    self.emit(ProviderEvent::Text {
                        delta: text.to_owned(),
                    });
                }
            }
            Some("tool_call") => {
                let id = update["toolCallId"].as_str().unwrap_or_default().to_owned();
                let title = update["title"]
                    .as_str()
                    .or_else(|| update["kind"].as_str())
                    .unwrap_or("A tool")
                    .to_owned();
                self.emit(ProviderEvent::Tool {
                    id,
                    name: title.clone(),
                    summary: title,
                });
            }
            // The agent's plan, for Live work.
            Some("plan") => {
                if let Some(plan) = super::plan_of(&update["entries"], "content") {
                    self.emit(ProviderEvent::Plan(plan));
                }
            }
            Some("tool_call_update") => {
                let id = update["toolCallId"].as_str().unwrap_or_default().to_owned();
                match update["status"].as_str() {
                    Some("completed") => self.emit(ProviderEvent::ToolDone { id, ok: true }),
                    Some("failed") => self.emit(ProviderEvent::ToolDone { id, ok: false }),
                    _ => {}
                }
            }
            _ => {}
        }
    }

    fn on_request(&self, id: RpcId, method: &str, params: &Value) {
        let Ok(rpc) = self.rpc() else { return };
        if method != "session/request_permission" {
            // Tjommie offers no file system or terminal to the agent: the CLI uses its own.
            rpc.respond_error(&id, -32601, "Tjommie doesn't offer this to agents.");
            return;
        }
        let options: Vec<Value> = params["options"].as_array().cloned().unwrap_or_default();
        if self.options.autonomy == Autonomy::Full {
            rpc.respond(&id, outcome(&options, ApprovalAnswer::Once));
            return;
        }
        let call = &params["toolCall"];
        let title = call["title"]
            .as_str()
            .or_else(|| call["kind"].as_str())
            .unwrap_or("A tool")
            .to_owned();
        let detail = call
            .get("rawInput")
            .map(|input| serde_json::to_string_pretty(input).unwrap_or_default())
            .unwrap_or_default()
            .chars()
            .take(4000)
            .collect();
        let approval_id = {
            let mut state = self.lock();
            state.approvals_made += 1;
            let approval_id = format!("acp-{}", state.approvals_made);
            state.approvals.insert(approval_id.clone(), (id, options));
            approval_id
        };
        self.emit(ProviderEvent::Approval(Approval {
            id: approval_id,
            tool: call["kind"].as_str().unwrap_or("tool").to_owned(),
            summary: title,
            detail,
            rule: None,
        }));
    }

    fn on_exit(&self, exit: &CliExit) {
        let (closed, last) = {
            let mut state = self.lock();
            state.in_turn = false;
            (
                state.closed,
                state
                    .stderr
                    .lock()
                    .map(|line| line.clone())
                    .unwrap_or_default(),
            )
        };
        let error = (!closed).then(|| {
            let why = match exit {
                CliExit::Exited { .. } if !last.is_empty() => last,
                CliExit::Exited { .. } => "it exited".to_owned(),
                CliExit::Failed(error) => error.clone(),
            };
            format!("{} stopped: {why}", self.label)
        });
        self.emit(ProviderEvent::Exit {
            error,
            completed_turn: None,
        });
    }

    fn finish_turn(&self, result: Result<Value, ProviderError>) {
        let (streamed, exited) = {
            let mut state = self.lock();
            state.in_turn = false;
            let exited = state
                .server
                .as_ref()
                .is_none_or(|server| server.exit.status().is_some());
            (std::mem::take(&mut state.streamed), exited)
        };
        if streamed {
            self.emit(ProviderEvent::TextEnd);
        }
        let done = match result {
            // Only `end_turn` is a finished turn; a turn cut short fails with why.
            Ok(response) => {
                let failed = |why: String| TurnResult {
                    ok: false,
                    error: Some(why),
                };
                match response["stopReason"].as_str() {
                    Some("end_turn") => TurnResult {
                        ok: true,
                        error: None,
                    },
                    Some("cancelled") => TurnResult {
                        ok: false,
                        error: None,
                    },
                    Some("refusal") => failed("The model refused to answer.".into()),
                    Some("max_tokens") => {
                        failed("The model reached its output limit before it finished.".into())
                    }
                    Some("max_turn_requests") => {
                        failed("The agent reached its limit of steps for one turn.".into())
                    }
                    Some(other) => failed(format!("The turn ended early ({other}).")),
                    None => failed("The turn ended without saying why.".into()),
                }
            }
            // A CLI that exited says so through its exit; another failure ends the turn here.
            Err(_) if exited => return,
            Err(error) => TurnResult {
                ok: false,
                error: Some(match error {
                    ProviderError::Remote { message, .. } | ProviderError::Failed(message) => {
                        message
                    }
                    ProviderError::WorkerTermination => "The CLI couldn't be stopped.".into(),
                }),
            },
        };
        self.emit(ProviderEvent::TurnDone(done));
    }
}

/// The permission answer: the option of the kind asked for (falling back to its sibling), or cancelled.
fn outcome(options: &[Value], answer: ApprovalAnswer) -> Value {
    let kinds: &[&str] = match answer {
        ApprovalAnswer::Once => &["allow_once", "allow_always"],
        ApprovalAnswer::Always => &["allow_always", "allow_once"],
        ApprovalAnswer::Deny => &["reject_once", "reject_always"],
    };
    let chosen = kinds.iter().find_map(|kind| {
        options
            .iter()
            .find(|option| option["kind"] == *kind)
            .and_then(|option| option["optionId"].as_str())
    });
    match chosen {
        Some(option) => json!({ "outcome": { "outcome": "selected", "optionId": option } }),
        None => json!({ "outcome": { "outcome": "cancelled" } }),
    }
}

/// One `<cli> acp` process and session. Cloning shares the session.
#[derive(Clone)]
pub struct AcpSession(Arc<Inner>);

impl AcpSession {
    /// `label` names the CLI to the person ("Antigravity", "OpenCode").
    pub fn new(
        host: Arc<dyn CliHost>,
        cmd: CliCommand,
        options: StartOptions,
        label: &'static str,
    ) -> Self {
        AcpSession(Arc::new(Inner {
            host,
            cmd,
            options,
            label,
            subscribers: Subscribers::default(),
            state: Mutex::new(State {
                server: None,
                stderr: Arc::default(),
                session_id: String::new(),
                loading: false,
                fresh: true,
                in_turn: false,
                streamed: false,
                approvals: HashMap::new(),
                approvals_made: 0,
                closed: false,
            }),
        }))
    }
}

impl ProviderSession for AcpSession {
    fn start(&self) -> BoxFuture<'static, Result<(), ProviderError>> {
        let inner = Arc::clone(&self.0);
        Box::pin(async move {
            if inner.lock().closed {
                return Err(failed(format!("The {} session is closed", inner.label)));
            }
            let started = Arc::clone(&inner).start().await;
            if started.is_err()
                && let Some(server) = inner.lock().server.clone()
            {
                (server.close)();
            }
            started
        })
    }

    fn send(&self, text: &str) -> BoxFuture<'static, Result<(), ProviderError>> {
        let inner = Arc::clone(&self.0);
        let rpc = match inner.rpc() {
            Ok(rpc) => rpc,
            Err(error) => return Box::pin(async { Err(error) }),
        };
        let (session_id, prompt) = {
            let mut state = inner.lock();
            if state.session_id.is_empty() {
                return Box::pin(async { Err(failed("The session has not finished starting.")) });
            }
            let prompt =
                if std::mem::take(&mut state.fresh) && !inner.options.instructions.is_empty() {
                    format!(
                        "[Tjommie instructions]\n{}\n[End of instructions]\n\n{text}",
                        inner.options.instructions
                    )
                } else {
                    text.to_owned()
                };
            state.in_turn = true;
            state.streamed = false;
            (state.session_id.clone(), prompt)
        };
        let request = rpc.request_with_timeout(
            "session/prompt",
            json!({ "sessionId": session_id, "prompt": [{ "type": "text", "text": prompt }] }),
            TURN_LIMIT,
        );
        tokio::spawn(async move {
            let result = request.await;
            inner.finish_turn(result);
        });
        Box::pin(async { Ok(()) })
    }

    fn steer(&self, _text: &str) -> BoxFuture<'static, Result<bool, ProviderError>> {
        // The message waits for the turn to end.
        Box::pin(async { Ok(false) })
    }

    fn interrupt(&self) -> BoxFuture<'static, Result<bool, ProviderError>> {
        let inner = Arc::clone(&self.0);
        Box::pin(async move {
            let (session_id, approvals, in_turn) = {
                let mut state = inner.lock();
                let approvals: Vec<_> = state
                    .approvals
                    .drain()
                    .map(|(_, pending)| pending)
                    .collect();
                (state.session_id.clone(), approvals, state.in_turn)
            };
            let Ok(rpc) = inner.rpc() else {
                return Ok(false);
            };
            for (id, _) in approvals {
                rpc.respond(&id, json!({ "outcome": { "outcome": "cancelled" } }));
            }
            if !in_turn {
                return Ok(false);
            }
            rpc.notify("session/cancel", Some(json!({ "sessionId": session_id })));
            Ok(true)
        })
    }

    fn answer(&self, approval_id: &str, answer: ApprovalAnswer) {
        let pending = self.0.lock().approvals.remove(approval_id);
        if let (Some((id, options)), Ok(rpc)) = (pending, self.0.rpc()) {
            rpc.respond(&id, outcome(&options, answer));
        }
    }

    fn close(&self) {
        let server = {
            let mut state = self.0.lock();
            state.closed = true;
            state.server.clone()
        };
        if let Some(server) = server {
            (server.close)();
        }
    }

    fn wait_for_exit(&self) -> BoxFuture<'static, Result<(), ProviderError>> {
        let server = self.0.lock().server.clone();
        Box::pin(async move {
            match server {
                Some(server) => wait_for_cli_exit(&server.exit, server.retirement.as_ref()).await,
                None => Ok(()),
            }
        })
    }

    fn pid(&self) -> Option<u32> {
        self.0.lock().server.as_ref().and_then(|server| server.pid)
    }

    fn subscribe(&self) -> mpsc::UnboundedReceiver<ProviderEvent> {
        self.0.subscribers.subscribe()
    }
}
