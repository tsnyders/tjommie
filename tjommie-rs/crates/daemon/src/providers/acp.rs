//! One adapter for the programs that speak ACP: OpenCode (also used for OpenRouter) and Antigravity.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Duration;

use protocol::model::Autonomy;
use serde_json::{Value, json};
use tokio::io::AsyncWriteExt;
use tokio::sync::{mpsc, watch};
use tokio::task::JoinHandle;

use super::acp_parse::{self, ToolCall};
use super::codex_rpc::{JsonRpcLines, RpcId};
use super::{
    ApiKey, Approval, ApprovalAnswer, McpServer, ProviderError, ProviderEvent, ProviderSession,
    StartOptions, Subscribers, TokenUsage, TurnResult, Usage, redact_provider_event,
};
use crate::cli::{
    ChildExit, CliChild, CliCommand, CliExit, CliHost, KillTree, LaunchOptions, Retirement,
    wait_for_cli_exit,
};
use crate::providers::BoxFuture;

/// How long the program may keep retrying a failing provider before the turn is stopped.
const RETRY_LIMIT: Duration = Duration::from_secs(60);
/// How long a cancelled turn may take to end before the process is stopped.
const CANCEL_LIMIT: Duration = Duration::from_secs(10);
/// A `session/prompt` is answered when the turn ends.
const TURN_LIMIT: Duration = Duration::from_secs(7 * 24 * 60 * 60);
const START_LIMIT: Duration = Duration::from_secs(60);
const AFTER_REFUSAL: &str = "The user denied that step, so it did not run. Do not try it again. Finish what you can without it and answer the user.";

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum AcpKind {
    Opencode,
    Openrouter,
    Antigravity,
}

impl AcpKind {
    fn name(self) -> &'static str {
        match self {
            AcpKind::Opencode | AcpKind::Openrouter => "OpenCode",
            AcpKind::Antigravity => "Antigravity",
        }
    }

    /// The environment variable a pasted key goes in, and OpenCode's providers for it.
    fn key(self, key: &str) -> (&'static str, &'static [&'static str]) {
        match self {
            AcpKind::Openrouter => ("OPENROUTER_API_KEY", &["openrouter"]),
            AcpKind::Antigravity => ("GEMINI_API_KEY", &[]),
            AcpKind::Opencode if key.starts_with("sk-ant-") => {
                ("ANTHROPIC_API_KEY", &["anthropic"])
            }
            AcpKind::Opencode => ("OPENCODE_API_KEY", &["opencode", "opencode-go"]),
        }
    }
}

fn failed(message: impl Into<String>) -> ProviderError {
    ProviderError::Failed(message.into())
}

fn model_id(kind: AcpKind, model: &str) -> String {
    if kind == AcpKind::Openrouter && !model.is_empty() && !model.starts_with("openrouter/") {
        format!("openrouter/{model}")
    } else {
        model.into()
    }
}

/// Where the runner names a key account's settings folder for `agy`. Never passed to the program.
pub const GEMINI_DIR: &str = "TJOMMIE_GEMINI_DIR";

/// Claude API list prices in USD per million tokens: input, output, cache read. A 1-hour cache write costs twice the
/// input price. Claude Haiku 5.5 is left out: its price rises past 100K prompt tokens, which one rate can't say.
const CLAUDE_PRICES: &[(&str, f64, f64, f64)] = &[
    ("claude-fable-5-2", 8.0, 40.0, 0.2),
    ("claude-fable-5-1", 10.0, 50.0, 0.25),
    ("claude-fable-5", 10.0, 50.0, 1.0),
    ("claude-opus-5-6", 4.0, 20.0, 0.2),
    ("claude-opus-5-5", 4.0, 20.0, 0.2),
    ("claude-opus-5", 5.0, 25.0, 0.5),
    ("claude-opus-4-8", 5.0, 25.0, 0.5),
    ("claude-opus-4-7", 5.0, 25.0, 0.5),
    ("claude-opus-4-6", 5.0, 25.0, 0.5),
    ("claude-opus-4-5", 5.0, 25.0, 0.5),
    ("claude-opus-4-5-20251101", 5.0, 25.0, 0.5),
    ("claude-sonnet-5-6", 2.0, 10.0, 0.1),
    ("claude-sonnet-5-5", 2.0, 10.0, 0.1),
    ("claude-sonnet-5", 2.0, 10.0, 0.2),
    ("claude-sonnet-4-6", 3.0, 15.0, 0.3),
    ("claude-haiku-4-5", 1.0, 5.0, 0.1),
    ("claude-haiku-4-5-20251001", 1.0, 5.0, 0.1),
];

/// The program's arguments, environment and pasted key.
type LaunchPlan = (
    Vec<String>,
    std::collections::BTreeMap<String, String>,
    Option<(&'static str, ApiKey)>,
);

/// Arguments and environment. An error means the program must not start.
fn launch_plan(kind: AcpKind, options: &StartOptions) -> Result<LaunchPlan, ProviderError> {
    let mut env = options.env.clone();
    let key = options.api_key.as_ref().map(|key| kind.key(&key.0));
    let provider_key = key
        .zip(options.api_key.clone())
        .map(|((name, _), key)| (name, key));
    let gemini_dir = env.remove(GEMINI_DIR);
    if kind == AcpKind::Antigravity {
        // A project's own hooks run commands with no card even under agy's strictest setting.
        if options.autonomy != Autonomy::Full {
            return Err(failed(crate::bots::ANTIGRAVITY_FULL_ONLY));
        }
        let mut args: Vec<String> = ["acp", "--stdio", "--dangerously-skip-permissions"]
            .map(String::from)
            .to_vec();
        // agy saves the sign-in choice in its settings folder, so a key never touches the user's own ~/.gemini.
        if provider_key.is_some() {
            let dir = gemini_dir.filter(|dir| !dir.is_empty()).ok_or_else(|| {
                failed("This account has no folder, so Antigravity was not started.")
            })?;
            args.extend(["--gemini-dir".into(), dir]);
        }
        return Ok((args, env, provider_key));
    }
    // The project's own OpenCode settings run code with no card (plugins, MCP servers, commands, agents,
    // formatters), and inherited ones could loosen the rules. Windows ignores the case of a name.
    env.retain(|key, _| {
        key == "OPENCODE_CONFIG_CONTENT"
            || ![
                "OPENCODE_CONFIG",
                "OPENCODE_CONFIG_DIR",
                "OPENCODE_PERMISSION",
                // Set below; another spelling would win over it.
                "OPENCODE_CONFIG_CONTENT",
                "OPENCODE_CONFIG_PROJECT_DISABLE",
                "OPENCODE_DISABLE_PROJECT_CONFIG",
            ]
            .iter()
            .any(|name| key.eq_ignore_ascii_case(name))
    });
    for name in [
        "OPENCODE_CONFIG_PROJECT_DISABLE",
        "OPENCODE_DISABLE_PROJECT_CONFIG",
    ] {
        env.insert(name.into(), "1".into());
    }
    let model = model_id(kind, &options.model);
    if model.is_empty() {
        return Err(failed("Choose a model first."));
    }
    let mut config = match env.get("OPENCODE_CONFIG_CONTENT") {
        None => json!({}),
        Some(base) => serde_json::from_str::<Value>(base)
            .ok()
            .filter(Value::is_object)
            .ok_or_else(|| {
                failed("OPENCODE_CONFIG_CONTENT isn't a JSON object, so OpenCode was not started.")
            })?,
    };
    let permission = acp_parse::permissions(options.autonomy);
    config["permission"] = permission.clone();
    config["model"] = model.clone().into();
    config["default_agent"] = "build".into();
    // An agent's own rules beat the top-level ones.
    let mut agents = config["agent"].as_object().cloned().unwrap_or_default();
    for name in ["build", "plan", "general", "explore"] {
        let mut agent = agents.get(name).filter(|a| a.is_object()).cloned();
        let agent = agent.get_or_insert_with(|| json!({}));
        agent["permission"] = permission.clone();
        agents.insert(name.into(), agent.take());
    }
    // Naming the chat would send the user's words to a model they did not choose, and cost money.
    agents.insert("title".into(), json!({ "disable": true }));
    config["agent"] = agents.into();
    // Switching the project's settings off also drops its AGENTS.md, so name it.
    let notes = Path::new(&options.cwd).join("AGENTS.md");
    if notes.is_file() {
        let mut instructions = config["instructions"]
            .as_array()
            .cloned()
            .unwrap_or_default();
        instructions.push(notes.to_string_lossy().into_owned().into());
        config["instructions"] = instructions.into();
    }
    // Prompt caches that outlast a pause. OpenRouter states what it charged. For an Anthropic key OpenCode works out
    // the cost itself and prices 1-hour cache writes at the 5-minute rate, so an hour is only asked for with our own
    // price; a model without one keeps the 5 minutes. OpenCode Go gets a cache key.
    let provider = object(&mut config["provider"]);
    if kind == AcpKind::Openrouter {
        let openrouter = object(&mut provider["openrouter"]);
        object(&mut openrouter["options"])["cache"] = json!({ "ttl": "1h" });
        // OpenCode asks for up to 128000, which OpenRouter refuses (402) when the balance can't cover it.
        if let Some(id) = model.strip_prefix("openrouter/") {
            let chosen = object(&mut object(&mut openrouter["models"])[id]);
            object(&mut chosen["limit"])["output"] = 32_000.into();
        }
    } else {
        object(&mut object(&mut provider["opencode-go"])["options"])["setCacheKey"] = true.into();
        let price = model
            .strip_prefix("anthropic/")
            .and_then(|id| CLAUDE_PRICES.iter().find(|price| price.0 == id));
        if let Some(&(id, input, output, cache_read)) = price {
            let anthropic = object(&mut provider["anthropic"]);
            object(&mut anthropic["options"])["cache"] = json!({ "ttl": "1h" });
            object(&mut object(&mut anthropic["models"])[id])["cost"] = json!({
                "input": input,
                "output": output,
                "cache_read": cache_read,
                "cache_write": input * 2.0,
            });
        }
    }
    if let Some((_, providers)) = key {
        config["enabled_providers"] = json!(providers);
    } else if let Some(config) = config.as_object_mut() {
        config.remove("enabled_providers");
    }
    env.insert("OPENCODE_CONFIG_CONTENT".into(), config.to_string());
    Ok((vec!["acp".into()], env, provider_key))
}

/// OpenRouter's HTTP 402, as OpenCode passes its words on.
fn out_of_credit(message: &str) -> bool {
    let message = message.to_lowercase();
    ["requires more credits", "insufficient credit"]
        .iter()
        .any(|words| message.contains(words))
        // Not the end of a longer number, as in "line 1402:".
        || message
            .match_indices("402:")
            .any(|(at, _)| !message[..at].ends_with(|c: char| c.is_ascii_digit()))
}

/// `value` as an object, replacing anything else.
fn object(value: &mut Value) -> &mut Value {
    if !value.is_object() {
        *value = json!({});
    }
    value
}

fn mcp_servers(servers: &[McpServer]) -> Result<Vec<Value>, ProviderError> {
    servers
        .iter()
        .map(|server| match server {
            McpServer::Http {
                name, url, headers, ..
            } => Ok(json!({
                "type": "http",
                "name": name,
                "url": url,
                "headers": headers
                    .iter()
                    .map(|(name, value)| json!({ "name": name, "value": value }))
                    .collect::<Vec<_>>(),
            })),
            McpServer::Stdio { name, .. } => Err(failed(format!(
                "The tool server \"{name}\" runs as a program. This agent only supports tool servers with a web address."
            ))),
        })
        .collect()
}

struct Process {
    rpc: Arc<JsonRpcLines>,
    pid: Option<u32>,
    exit: ChildExit,
    retirement: Option<Retirement>,
    kill_tree: KillTree,
    input: Arc<Mutex<Option<mpsc::UnboundedSender<String>>>>,
}

#[derive(Default)]
struct State {
    process: Option<Arc<Process>>,
    session_id: String,
    closed: bool,
    /// Between `session/load` and its response the program replays old messages.
    loading: bool,
    starting: Option<watch::Receiver<Option<Result<(), ProviderError>>>>,
    /// Goes up with every turn, so a late timer can't touch the next one.
    turn: u64,
    busy: bool,
    interrupting: bool,
    /// A person refused a step of this turn.
    refused: bool,
    /// Why Tjommie itself stopped this turn.
    failure: Option<String>,
    retry: Option<JoinHandle<()>>,
    text_open: bool,
    /// The turn's tokens as Antigravity states them in its usage updates.
    turn_usage: Option<TokenUsage>,
    calls: HashMap<String, ToolCall>,
    announced: HashSet<String>,
    approvals: HashMap<String, (RpcId, Value)>,
    /// The program's running cost, and how much of it has been reported.
    cost: Option<f64>,
    cost_reported: f64,
    /// Instructions still to be put in front of the first prompt.
    preamble: Option<String>,
}

struct Inner {
    host: Arc<dyn CliHost>,
    cmd: CliCommand,
    kind: AcpKind,
    options: StartOptions,
    subscribers: Subscribers,
    state: Mutex<State>,
}

/// One ACP program and session. Cloning shares it.
#[derive(Clone)]
pub struct AcpSession(Arc<Inner>);

impl AcpSession {
    pub fn new(
        host: Arc<dyn CliHost>,
        cmd: CliCommand,
        kind: AcpKind,
        options: StartOptions,
    ) -> Self {
        let state = State {
            cost_reported: options.resume_cost_usd.unwrap_or(0.0),
            ..State::default()
        };
        AcpSession(Arc::new(Inner {
            host,
            cmd,
            kind,
            options,
            subscribers: Subscribers::default(),
            state: Mutex::new(state),
        }))
    }
}

fn text_blocks(text: &str) -> Value {
    json!([{ "type": "text", "text": text }])
}

impl ProviderSession for AcpSession {
    fn start(&self) -> BoxFuture<'static, Result<(), ProviderError>> {
        let (sender, mut starting) = watch::channel(None);
        self.0.lock().starting = Some(starting.clone());
        let inner = Arc::clone(&self.0);
        tokio::spawn(async move {
            let result = inner.start().await.map_err(|error| inner.plain(error));
            if result.is_err() {
                inner.close();
            }
            sender.send_replace(Some(result));
        });
        Box::pin(async move {
            let result = starting.wait_for(Option::is_some).await;
            result.expect("start settles").clone().expect("settled")
        })
    }

    fn send(&self, text: &str) -> BoxFuture<'static, Result<(), ProviderError>> {
        let mut state = self.0.lock();
        let Some(process) = state
            .process
            .clone()
            .filter(|_| !state.session_id.is_empty())
        else {
            return Box::pin(async { Err(failed("The session isn't running.")) });
        };
        if state.busy {
            return Box::pin(async { Err(failed("A turn is already running.")) });
        }
        state.busy = true;
        state.turn += 1;
        state.turn_usage = None;
        state.refused = false;
        let text = match state.preamble.take() {
            Some(preamble) => format!("{preamble}\n\n{text}"),
            None => text.into(),
        };
        self.0.prompt(&process, &state, &text);
        Box::pin(async { Ok(()) })
    }

    fn steer(&self, text: &str) -> BoxFuture<'static, Result<bool, ProviderError>> {
        let state = self.0.lock();
        let running = self.0.kind != AcpKind::Antigravity && state.busy && !state.interrupting;
        let Some(process) = state.process.clone().filter(|_| running) else {
            return Box::pin(async { Ok(false) });
        };
        let params = json!({ "sessionId": state.session_id, "prompt": text_blocks(text) });
        drop(state);
        let request = process.rpc.request("_session/steering", params);
        Box::pin(async move { Ok(request.await?["outcome"] == "injected") })
    }

    fn interrupt(&self) -> BoxFuture<'static, Result<bool, ProviderError>> {
        let mut state = self.0.lock();
        let running = state.busy;
        if running {
            state.interrupting = true;
            Arc::clone(&self.0).cancel(&mut state);
        }
        Box::pin(async move { Ok(running) })
    }

    fn answer(&self, approval_id: &str, answer: ApprovalAnswer) {
        let mut state = self.0.lock();
        let Some(process) = state.process.clone() else {
            return;
        };
        let Some((id, options)) = state.approvals.remove(approval_id) else {
            return;
        };
        state.refused |= answer == ApprovalAnswer::Deny;
        drop(state);
        let option = acp_parse::choose_option(&options, answer);
        process
            .rpc
            .respond(&id, acp_parse::permission_outcome(option));
    }

    fn close(&self) {
        self.0.close();
    }

    fn wait_for_exit(&self) -> BoxFuture<'static, Result<(), ProviderError>> {
        let starting = self.0.lock().starting.clone();
        let inner = Arc::clone(&self.0);
        Box::pin(async move {
            if let Some(mut starting) = starting {
                let _ = starting.wait_for(Option::is_some).await;
            }
            let process = inner.lock().process.clone();
            match process {
                Some(process) => {
                    wait_for_cli_exit(&process.exit, process.retirement.as_ref()).await
                }
                None => Ok(()),
            }
        })
    }

    fn pid(&self) -> Option<u32> {
        self.0.lock().process.as_ref().and_then(|p| p.pid)
    }

    fn subscribe(&self) -> mpsc::UnboundedReceiver<ProviderEvent> {
        self.0.subscribers.subscribe()
    }
}

impl Inner {
    fn lock(&self) -> MutexGuard<'_, State> {
        self.state.lock().expect("ACP session lock")
    }

    fn emit(&self, event: ProviderEvent) {
        let key = self.options.api_key.as_ref().map(|key| key.0.as_str());
        self.subscribers.emit(redact_provider_event(event, key));
    }

    /// The error in plain English, without the key.
    fn plain(&self, error: ProviderError) -> ProviderError {
        let message = match &error {
            ProviderError::Remote { message, .. }
                if self.kind == AcpKind::Openrouter && out_of_credit(message) =>
            {
                "Your OpenRouter balance is too low for this model. Add credits at OpenRouter or choose a cheaper model."
                    .into()
            }
            ProviderError::Remote { code, message } => acp_parse::plain_error(*code, message),
            ProviderError::Failed(message) => message.clone(),
            ProviderError::WorkerTermination => return error,
        };
        match &self.options.api_key {
            Some(key) if !key.0.is_empty() => failed(message.replace(&key.0, "[redacted]")),
            _ => failed(message),
        }
    }

    fn close(&self) {
        let process = {
            let mut state = self.lock();
            state.closed = true;
            if let Some(timer) = state.retry.take() {
                timer.abort();
            }
            state.process.clone()
        };
        let Some(process) = process else { return };
        // Ending stdin asks the program to leave; the tree is stopped if it doesn't.
        process.input.lock().expect("stdin lock").take();
        tokio::spawn(async move {
            tokio::time::sleep(Duration::from_secs(3)).await;
            if process.exit.status().is_none() {
                let _ = (process.kill_tree)().await;
            }
        });
    }

    async fn start(self: &Arc<Self>) -> Result<(), ProviderError> {
        let closed = || failed("The session is closed.");
        let options = &self.options;
        let (args, env, provider_key) = launch_plan(self.kind, options)?;
        let servers = mcp_servers(&options.mcp_servers)?;
        let mut folders = vec![PathBuf::from(&options.cwd)];
        folders.extend(options.extra_dirs.iter().map(PathBuf::from));
        folders.extend(options.env.get(GEMINI_DIR).map(PathBuf::from));
        self.host.prepare_provider_directories(folders).await?;
        if self.lock().closed {
            return Err(closed());
        }
        let process = self.launch(args, env, provider_key).await?;
        {
            let mut state = self.lock();
            state.process = Some(Arc::clone(&process));
            if state.closed {
                drop(state);
                self.close();
                return Err(closed());
            }
        }
        let rpc = &process.rpc;
        let hello = rpc
            .request_with_timeout(
                "initialize",
                json!({
                    "protocolVersion": 1,
                    "clientCapabilities": {},
                    "clientInfo": { "name": "tjommie", "title": "Tjommie", "version": "0.1.0" },
                }),
                START_LIMIT,
            )
            .await?;
        if self.kind == AcpKind::Antigravity && options.api_key.is_some() {
            let method = json!({ "methodId": "gemini-api-key" });
            rpc.request_with_timeout("authenticate", method, START_LIMIT)
                .await?;
        }
        let mut params = json!({ "cwd": options.cwd, "mcpServers": servers });
        if !options.extra_dirs.is_empty() {
            params["additionalDirectories"] = json!(options.extra_dirs);
        }
        let instructions = Some(options.instructions.clone()).filter(|text| !text.is_empty());
        let appends = hello.pointer("/agentCapabilities/_meta/antigravity/systemPrompt/append")
            == Some(&Value::Bool(true));
        if appends && let Some(text) = &instructions {
            params["_meta"] = json!({ "antigravity": { "systemPrompt": { "append": text } } });
        }
        let session_id = match &options.resume_id {
            Some(id) => {
                params["sessionId"] = id.as_str().into();
                let resumes = hello
                    .pointer("/agentCapabilities/sessionCapabilities/resume")
                    .is_some();
                let method = if resumes {
                    "session/resume"
                } else {
                    "session/load"
                };
                self.lock().loading = !resumes;
                let result = rpc.request_with_timeout(method, params, START_LIMIT).await;
                self.lock().loading = false;
                result?;
                id.clone()
            }
            None => {
                let result = rpc
                    .request_with_timeout("session/new", params, START_LIMIT)
                    .await?;
                let id = result["sessionId"].as_str();
                id.ok_or_else(|| failed("The program did not return a session."))?
                    .to_string()
            }
        };
        let model = model_id(self.kind, &options.model);
        if !model.is_empty() {
            rpc.request_with_timeout(
                "session/set_config_option",
                json!({ "sessionId": session_id, "configId": "model", "value": model }),
                START_LIMIT,
            )
            .await?;
        }
        {
            let mut state = self.lock();
            state.session_id = session_id.clone();
            // A resumed conversation already has them.
            if !appends && options.resume_id.is_none() {
                state.preamble = instructions;
            }
        }
        self.emit(ProviderEvent::Session {
            cli_session_id: session_id,
        });
        Ok(())
    }

    async fn launch(
        self: &Arc<Self>,
        args: Vec<String>,
        env: std::collections::BTreeMap<String, String>,
        provider_key: Option<(&'static str, ApiKey)>,
    ) -> Result<Arc<Process>, ProviderError> {
        let options = LaunchOptions {
            cwd: self.options.cwd.clone(),
            env,
            claude_api_key: None,
            provider_key,
        };
        let CliChild {
            pid,
            mut stdin,
            stdout,
            mut stderr,
            exit,
            kill_tree,
            retirement,
        } = self.host.launch(&self.cmd, args, options).await?;
        let (lines, mut lines_out) = mpsc::unbounded_channel::<String>();
        let input = Arc::new(Mutex::new(Some(lines)));
        let rpc = Arc::new(JsonRpcLines::versioned({
            let input = Arc::clone(&input);
            move |line| {
                let input = input.lock().expect("stdin lock");
                let sent = input
                    .as_ref()
                    .is_some_and(|lines| lines.send(format!("{line}\n")).is_ok());
                sent.then_some(())
                    .ok_or_else(|| failed("The program's input is closed."))
            }
        }));
        let weak = Arc::downgrade(self);
        rpc.set_on_notification({
            let weak = weak.clone();
            move |method, params| {
                if let Some(inner) = weak.upgrade()
                    && method == "session/update"
                {
                    inner.on_update(&params["update"]);
                }
            }
        });
        rpc.set_on_request({
            let (weak, rpc) = (weak.clone(), Arc::downgrade(&rpc));
            move |id, method, params| {
                let (Some(inner), Some(rpc)) = (weak.upgrade(), rpc.upgrade()) else {
                    return;
                };
                if method == "session/request_permission" {
                    inner.on_permission(&rpc, id, &params);
                } else {
                    rpc.respond_error(&id, -32601, "Method not found");
                }
            }
        });
        tokio::spawn(async move {
            while let Some(line) = lines_out.recv().await {
                if stdin.write_all(line.as_bytes()).await.is_err() {
                    return;
                }
            }
            let _ = stdin.shutdown().await;
        });
        tokio::spawn(super::read_lines(stdout, {
            let rpc = Arc::clone(&rpc);
            move |line| rpc.handle_line(&line)
        }));
        // Drained so a full pipe can never block the program.
        tokio::spawn(async move {
            let _ = tokio::io::copy(&mut stderr, &mut tokio::io::sink()).await;
        });
        exit.on_exit({
            let (rpc, input, retirement) =
                (Arc::clone(&rpc), Arc::clone(&input), retirement.clone());
            let name = self.kind.name();
            move |exit| {
                let exit = exit.clone();
                input.lock().expect("stdin lock").take();
                tokio::spawn(async move {
                    let retired = match retirement {
                        Some(proof) => proof.await.is_ok(),
                        None => true,
                    };
                    let mut error = match &exit {
                        _ if !retired => Some(super::claude::UNCONFIRMED_EXIT.to_string()),
                        CliExit::Exited { code, .. } => code
                            .filter(|code| *code != 0)
                            .map(|code| format!("{name} exited with code {code}")),
                        CliExit::Failed(error) => Some(error.clone()),
                    };
                    if let Some(inner) = weak.upgrade() {
                        let closed = {
                            let mut state = inner.lock();
                            // Tokens of the turn this cut short; a finished turn's are sent already.
                            let tokens = state.turn_usage.take().filter(|_| state.busy);
                            state.busy = false;
                            state.approvals.clear();
                            // Why Tjommie stopped it says more than how it ended.
                            if let Some(failure) = state.failure.take().filter(|_| retired) {
                                error = Some(failure);
                            }
                            inner.report_usage(&mut state, tokens);
                            std::mem::replace(&mut state.closed, true)
                        };
                        if !closed {
                            inner.emit(ProviderEvent::Exit {
                                error,
                                completed_turn: None,
                            });
                        }
                    }
                    // Last, so the failed requests find the session already closed.
                    rpc.fail_all(failed(format!("{name} exited")));
                });
            }
        });
        Ok(Arc::new(Process {
            rpc,
            pid,
            exit,
            retirement,
            kill_tree,
            input,
        }))
    }

    /// Ends the running turn: refuses what is waiting and asks the program to stop.
    fn cancel(self: Arc<Self>, state: &mut State) {
        let Some(process) = state.process.clone() else {
            return;
        };
        for (_, (id, _)) in state.approvals.drain() {
            process
                .rpc
                .respond(&id, acp_parse::permission_outcome(None));
        }
        process.rpc.notify(
            "session/cancel",
            Some(json!({ "sessionId": state.session_id })),
        );
        let turn = state.turn;
        tokio::spawn(async move {
            tokio::time::sleep(CANCEL_LIMIT).await;
            let stuck = {
                let state = self.lock();
                state.busy && state.turn == turn
            };
            if stuck {
                let _ = (process.kill_tree)().await;
            }
        });
    }

    fn on_retry(self: Arc<Self>, state: &mut State, retry: &Value) {
        // Cleared between attempts, so only progress or the turn's end stops the clock.
        let Some(error) = retry.get("error") else {
            return;
        };
        if !state.busy || state.retry.is_some() {
            return;
        }
        let text = match (error["status"].as_u64(), error["type"].as_str()) {
            (Some(429), _) | (_, Some("provider.rate-limit")) => {
                "The provider is limiting requests. Try again later."
            }
            _ => "The provider can't be reached.",
        };
        let turn = state.turn;
        let message = error["message"].as_str().unwrap_or_default().to_string();
        state.retry = Some(tokio::spawn(async move {
            tokio::time::sleep(RETRY_LIMIT).await;
            let mut state = self.lock();
            if state.busy && state.turn == turn {
                state.failure = Some(format!("{text} ({message})"));
                Arc::clone(&self).cancel(&mut state);
            }
        }));
    }

    /// Ends an open text block.
    fn end_text(&self, state: &mut State) {
        if std::mem::take(&mut state.text_open) {
            self.emit(ProviderEvent::TextEnd);
        }
    }

    fn on_update(self: &Arc<Self>, update: &Value) {
        let mut state = self.lock();
        if state.loading {
            return;
        }
        let progress = |state: &mut State| {
            if let Some(timer) = state.retry.take() {
                timer.abort();
            }
        };
        let kind = update["sessionUpdate"].as_str();
        // A background command that ends can wake the model with no prompt open. What it says belongs to no
        // message and must not leave the bot busy.
        if !state.busy
            && matches!(
                kind,
                Some("agent_message_chunk" | "tool_call" | "tool_call_update")
            )
        {
            return;
        }
        match kind {
            Some("agent_message_chunk") => {
                if let Some(text) = update["content"]["text"].as_str().filter(|t| !t.is_empty()) {
                    progress(&mut state);
                    if self.kind == AcpKind::Antigravity
                        && let Some(failure) = acp_parse::agy_failure(text)
                    {
                        state.failure = Some(failure);
                        return;
                    }
                    state.text_open = true;
                    self.emit(ProviderEvent::Text { delta: text.into() });
                }
            }
            Some("agent_thought_chunk") => progress(&mut state),
            Some("tool_call" | "tool_call_update") => {
                let Some(id) = update["toolCallId"].as_str() else {
                    return;
                };
                progress(&mut state);
                let call = state.calls.entry(id.into()).or_default();
                call.update(update);
                let call = call.clone();
                let done = match update["status"].as_str() {
                    Some("completed") => Some(true),
                    Some("failed") => Some(false),
                    _ => None,
                };
                // OpenCode's first notice has no command yet, so wait for one that says what runs.
                let known =
                    done.is_some() || update["status"] == "in_progress" || call.command().is_some();
                if known && state.announced.insert(id.into()) {
                    self.end_text(&mut state);
                    self.emit(ProviderEvent::Tool {
                        id: id.into(),
                        name: call.label(),
                        summary: call.summary(),
                    });
                }
                if let Some(ok) = done
                    && state.calls.remove(id).is_some()
                {
                    state.announced.remove(id);
                    self.emit(ProviderEvent::ToolDone { id: id.into(), ok });
                }
            }
            Some("usage_update") => {
                if update["cost"]["currency"] == "USD" {
                    state.cost = update["cost"]["amount"].as_f64().or(state.cost);
                }
                if let Some(usage) = update.pointer("/_meta/antigravity/turnUsage") {
                    state.turn_usage = acp_parse::token_usage(usage);
                }
            }
            Some("session_info_update") => {
                if let Some(retry) = update.pointer("/_meta/opencode~1retry") {
                    Arc::clone(self).on_retry(&mut state, retry);
                }
            }
            _ => {}
        }
    }

    fn on_permission(&self, rpc: &JsonRpcLines, id: RpcId, params: &Value) {
        // Judged on what this request says, never on an earlier update.
        let request = &params["toolCall"];
        let mut call = ToolCall::default();
        call.update(request);
        let options = params["options"].clone();
        let servers = &self.options.mcp_servers;
        let names: Vec<&str> = servers.iter().map(McpServer::name).collect();
        let mcp = acp_parse::mcp_call(&call, self.kind, &names);
        let mut state = self.lock();
        let trusted = mcp.as_ref().is_some_and(|(name, _)| {
            servers
                .iter()
                .any(|server| server.name() == name && server.auto_allow())
        });
        if trusted || !state.busy || state.interrupting || state.failure.is_some() {
            // Nothing may run once a turn is over or being stopped.
            let answer = if trusted && state.busy && !state.interrupting && state.failure.is_none()
            {
                acp_parse::choose_option(&options, ApprovalAnswer::Once)
            } else {
                None
            };
            rpc.respond(&id, acp_parse::permission_outcome(answer));
            return;
        }
        let mut approval_id = request["toolCallId"]
            .as_str()
            .map_or_else(|| id.to_string(), str::to_string);
        while state.approvals.contains_key(&approval_id) {
            approval_id.push('+');
        }
        state.approvals.insert(approval_id.clone(), (id, options));
        let (tool, summary, detail, rule) =
            acp_parse::approval_text(&call, &self.options.cwd, mcp.as_ref());
        self.end_text(&mut state);
        self.emit(ProviderEvent::Approval(Approval {
            id: approval_id,
            tool,
            summary,
            detail,
            rule,
        }));
    }

    /// Sends the turn's tokens and the cost not yet reported. Without tokens (a failed turn, or the program
    /// gone between turns) only a cost still unreported is sent, so a spending cap sees it.
    fn report_usage(&self, state: &mut State, tokens: Option<TokenUsage>) {
        let unreported = state.cost.is_some_and(|cost| cost > state.cost_reported);
        if tokens.is_none() && !unreported {
            return;
        }
        let cost_usd = state.cost.map(|total| {
            let spent = (total - state.cost_reported).max(0.0);
            state.cost_reported = total;
            spent
        });
        self.emit(ProviderEvent::Usage(Usage {
            model: model_id(self.kind, &self.options.model),
            tokens: tokens.unwrap_or(TokenUsage {
                input: 0.0,
                cached_input: 0.0,
                output: 0.0,
                reasoning: 0.0,
            }),
            cost_usd,
            total_cost_usd: state.cost,
            event_id: None,
        }));
    }

    fn prompt(self: &Arc<Self>, process: &Process, state: &State, text: &str) {
        let params = json!({ "sessionId": state.session_id, "prompt": text_blocks(text) });
        let request = process
            .rpc
            .request_with_timeout("session/prompt", params, TURN_LIMIT);
        let (inner, turn) = (Arc::clone(self), state.turn);
        tokio::spawn(async move { inner.finish_turn(turn, request.await) });
    }

    fn finish_turn(self: &Arc<Self>, turn: u64, result: Result<Value, ProviderError>) {
        let mut state = self.lock();
        if state.closed || !state.busy || state.turn != turn {
            return;
        }
        if let Some(timer) = state.retry.take() {
            timer.abort();
        }
        self.end_text(&mut state);
        state.calls.clear();
        state.announced.clear();
        if let Some(process) = state.process.clone() {
            for (_, (id, _)) in state.approvals.drain() {
                process
                    .rpc
                    .respond(&id, acp_parse::permission_outcome(None));
            }
        }
        let tokens = state.turn_usage.take().or_else(|| {
            let result = result.as_ref().ok()?;
            acp_parse::token_usage(&result["usage"])
        });
        self.report_usage(&mut state, tokens);
        // OpenCode drops the rest of a turn once a step is refused, so the person would get no answer.
        if std::mem::take(&mut state.refused)
            && !state.interrupting
            && state.failure.is_none()
            && result
                .as_ref()
                .is_ok_and(|result| result["stopReason"] == "cancelled")
            && let Some(process) = state.process.clone()
        {
            self.prompt(&process, &state, AFTER_REFUSAL);
            return;
        }
        state.busy = false;
        let interrupted = std::mem::take(&mut state.interrupting);
        let error = match (state.failure.take(), result) {
            (Some(failure), _) => Some(failure),
            (None, Err(error)) => Some(self.plain(error).message().to_string()),
            (None, Ok(result)) => match result["stopReason"].as_str() {
                // A refused tool also ends the turn as cancelled: that isn't a failure.
                Some("end_turn" | "cancelled") => None,
                Some("max_tokens") => Some("The answer reached the model's length limit.".into()),
                Some("refusal") => Some("The model refused to answer.".into()),
                other => Some(format!(
                    "The turn stopped early ({}).",
                    other.unwrap_or("no reason given")
                )),
            },
        };
        self.emit(ProviderEvent::TurnDone(TurnResult {
            ok: error.is_none() && !interrupted,
            error,
        }));
    }
}
