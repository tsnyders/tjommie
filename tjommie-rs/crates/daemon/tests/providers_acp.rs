//! The ACP adapter against a fake program. Message shapes are taken from real OpenCode and Antigravity
//! sessions, with paths and ids replaced.

mod providers_fakes;

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};

use daemon::providers::acp::{AcpKind, AcpSession};
use daemon::providers::acp_parse::{ToolCall, choose_option, mcp_call, plain_error, token_usage};
use daemon::providers::{
    ApiKey, ApprovalAnswer, McpServer, ProviderEvent, ProviderSession, StartOptions, TokenUsage,
    TurnResult,
};
use protocol::model::Autonomy;
use providers_fakes::{FakeChild, FakeHost, command, drain, fake_child, settle};
use serde_json::{Value, json};
use tokio::io::AsyncBufReadExt;
use tokio::sync::mpsc;

const KEY: &str = "sk-ant-made-up-0000";

fn options() -> StartOptions {
    StartOptions {
        cwd: "/bots/b1".into(),
        extra_dirs: vec![],
        model: "anthropic/model-1".into(),
        instructions: "Be brief.".into(),
        autonomy: Autonomy::Ask,
        codex_sandbox_ready: false,
        allow_rules: vec![],
        resume_id: None,
        resume_cost_usd: None,
        env: BTreeMap::new(),
        api_key: None,
        max_budget_usd: None,
        mcp_servers: vec![],
    }
}

fn server(name: &str, auto_allow: bool) -> McpServer {
    McpServer::Http {
        name: name.into(),
        url: "http://127.0.0.1:1/mcp".into(),
        headers: BTreeMap::from([("Authorization".into(), "Bearer made-up".into())]),
        auto_allow,
    }
}

/// Answers the handshake by itself; the test speaks for everything after it.
struct Program {
    sent: Arc<Mutex<Vec<Value>>>,
    print: mpsc::UnboundedSender<String>,
    host: Arc<FakeHost>,
    session: AcpSession,
    events: mpsc::UnboundedReceiver<ProviderEvent>,
}

async fn answer_handshake(
    mut child: FakeChild,
    sent: Arc<Mutex<Vec<Value>>>,
    mut print: mpsc::UnboundedReceiver<String>,
) {
    let mut line = String::new();
    loop {
        tokio::select! {
            Some(out) = print.recv() => child.print(&out).await,
            read = child.stdin.read_line(&mut line) => {
                if read.unwrap_or(0) == 0 {
                    child.exit_with(Some(0), None);
                    return;
                }
                let message: Value = serde_json::from_str(&line).unwrap();
                line.clear();
                assert_eq!(message["jsonrpc"], "2.0");
                sent.lock().unwrap().push(message.clone());
                let result = match message["method"].as_str() {
                    Some("initialize") => json!({ "agentCapabilities": {
                        "sessionCapabilities": { "resume": {} },
                    } }),
                    Some("session/new") => json!({ "sessionId": "ses_1" }),
                    Some("session/resume" | "session/set_config_option") => json!({}),
                    Some("_session/steering") => json!({ "outcome": "injected" }),
                    _ => continue,
                };
                let reply = json!({ "jsonrpc": "2.0", "id": message["id"], "result": result });
                child.print(&reply.to_string()).await;
            }
        }
    }
}

impl Program {
    fn new(kind: AcpKind, options: StartOptions) -> Program {
        let host = Arc::new(FakeHost::default());
        let (child, fake) = fake_child(7);
        host.push_child(child);
        let sent = Arc::default();
        let (print, printing) = mpsc::unbounded_channel();
        tokio::spawn(answer_handshake(fake, Arc::clone(&sent), printing));
        let session = AcpSession::new(host.clone(), command("acp"), kind, options);
        let events = session.subscribe();
        Program {
            sent,
            print,
            host,
            session,
            events,
        }
    }

    /// Started, with one turn running.
    async fn running(options: StartOptions) -> Program {
        let mut program = Program::new(AcpKind::Opencode, options);
        program.session.start().await.unwrap();
        program.session.send("Hi").await.unwrap();
        settle().await;
        program.events();
        program
    }

    async fn say(&self, message: Value) {
        self.print.send(message.to_string()).unwrap();
        settle().await;
    }

    async fn update(&self, update: Value) {
        self.say(json!({ "jsonrpc": "2.0", "method": "session/update",
            "params": { "sessionId": "ses_1", "update": update } }))
            .await;
    }

    async fn ask(&self, id: u64, call: Value, options: Value) {
        self.say(
            json!({ "jsonrpc": "2.0", "id": id, "method": "session/request_permission",
            "params": { "sessionId": "ses_1", "toolCall": call, "options": options } }),
        )
        .await;
    }

    fn sent(&self) -> Vec<Value> {
        self.sent.lock().unwrap().clone()
    }

    fn request(&self, method: &str) -> Value {
        let found = self.sent().into_iter().find(|m| m["method"] == method);
        found.unwrap_or_else(|| panic!("no {method}"))
    }

    fn reply(&self, id: u64) -> Value {
        let found = self
            .sent()
            .into_iter()
            .find(|m| m["id"] == id && m["method"].is_null());
        found.unwrap_or_else(|| panic!("no reply to {id}"))["result"]["outcome"].clone()
    }

    async fn end_turn(&self, outcome: Value) {
        let id = self.request("session/prompt")["id"].clone();
        let mut message = outcome;
        message["jsonrpc"] = "2.0".into();
        message["id"] = id;
        self.say(message).await;
    }

    fn events(&mut self) -> Vec<ProviderEvent> {
        drain(&mut self.events)
    }

    fn turn_done(&mut self) -> TurnResult {
        let events = self.events();
        let done = events.iter().find_map(|event| match event {
            ProviderEvent::TurnDone(turn) => Some(turn.clone()),
            _ => None,
        });
        done.unwrap_or_else(|| panic!("no TurnDone in {events:?}"))
    }
}

fn shell() -> Value {
    json!({ "toolCallId": "t1", "name": "shell", "title": "touch a", "kind": "execute",
        "status": "pending", "rawInput": { "command": "touch a", "cwd": "/bots/b1" } })
}

fn choices() -> Value {
    json!([
        { "optionId": "once", "kind": "allow_once" },
        { "optionId": "always", "kind": "allow_always" },
        { "optionId": "reject", "kind": "reject_once" },
    ])
}

#[tokio::test]
async fn starts_with_an_ask_config_and_keeps_the_key_in_the_environment() {
    let mut program = Program::new(
        AcpKind::Opencode,
        StartOptions {
            api_key: Some(ApiKey(KEY.into())),
            mcp_servers: vec![server("tjommie", true)],
            ..options()
        },
    );
    program.session.start().await.unwrap();
    let (_, args, launch) = program.host.last_launch();
    assert_eq!(args, ["acp"]);
    assert_eq!(
        launch.provider_key,
        Some(("ANTHROPIC_API_KEY", ApiKey(KEY.into())))
    );
    assert!(!launch.env.values().any(|value| value.contains(KEY)));
    let config: Value = serde_json::from_str(&launch.env["OPENCODE_CONFIG_CONTENT"]).unwrap();
    assert_eq!(config["model"], "anthropic/model-1");
    assert_eq!(config["enabled_providers"], json!(["anthropic"]));
    assert_eq!(
        config["provider"]["opencode-go"]["options"]["setCacheKey"],
        true
    );
    // OpenCode under-prices an Anthropic key's 1-hour cache writes.
    assert_eq!(config["provider"]["anthropic"], Value::Null);
    for rules in [
        &config["permission"],
        &config["agent"]["build"]["permission"],
    ] {
        let rules = rules.as_object().unwrap();
        assert_eq!(rules.keys().next().unwrap(), "*");
        assert!(rules.values().all(|rule| rule == "ask"), "{rules:?}");
    }
    let new = program.request("session/new");
    assert_eq!(new["params"]["mcpServers"][0]["type"], "http");
    assert_eq!(
        new["params"]["mcpServers"][0]["headers"][0]["name"],
        "Authorization"
    );
    assert!(
        !serde_json::to_string(&program.sent())
            .unwrap()
            .contains(KEY)
    );
    assert_eq!(
        program.events(),
        [ProviderEvent::Session {
            cli_session_id: "ses_1".into()
        }]
    );
    // OpenCode takes no instructions of its own, so they lead the first prompt.
    program.session.send("Hi").await.unwrap();
    settle().await;
    let prompt = program.request("session/prompt");
    assert_eq!(prompt["params"]["prompt"][0]["text"], "Be brief.\n\nHi");

    // An error that quotes the key never carries it on.
    program
        .end_turn(json!({ "error": { "code": -32000, "message": format!("bad key {KEY}") } }))
        .await;
    let turn = program.turn_done();
    assert!(!turn.ok);
    let error = turn.error.unwrap();
    assert!(error.starts_with("The provider refused"), "{error}");
    assert!(!error.contains(KEY), "{error}");
}

#[tokio::test]
async fn a_folder_session_allows_only_file_work() {
    let program = Program::new(
        AcpKind::Openrouter,
        StartOptions {
            autonomy: Autonomy::Folder,
            model: "vendor/model".into(),
            ..options()
        },
    );
    program.session.start().await.unwrap();
    let env = program.host.last_launch().2.env;
    let config: Value = serde_json::from_str(&env["OPENCODE_CONFIG_CONTENT"]).unwrap();
    assert_eq!(config["model"], "openrouter/vendor/model");
    assert_eq!(config["permission"]["edit"], "allow");
    assert_eq!(config["permission"]["read"], "allow");
    assert_eq!(config["permission"]["bash"], "ask");
    assert_eq!(config["permission"]["external_directory"], "ask");
    assert_eq!(config["permission"]["*"], "ask");
    assert!(config.get("enabled_providers").is_none());
    assert_eq!(
        config["provider"],
        json!({ "openrouter": { "options": { "cache": { "ttl": "1h" } } } })
    );
}

#[tokio::test]
async fn refuses_to_start_without_safe_settings() {
    let refused = [
        (
            AcpKind::Opencode,
            StartOptions {
                env: BTreeMap::from([("OPENCODE_CONFIG_CONTENT".into(), "{ nope".into())]),
                ..options()
            },
        ),
        (
            AcpKind::Opencode,
            StartOptions {
                model: String::new(),
                ..options()
            },
        ),
        (AcpKind::Antigravity, options()),
        (
            AcpKind::Antigravity,
            StartOptions {
                autonomy: Autonomy::Folder,
                ..options()
            },
        ),
        (
            AcpKind::Opencode,
            StartOptions {
                mcp_servers: vec![McpServer::Stdio {
                    name: "local".into(),
                    command: "node".into(),
                    args: vec![],
                    env: BTreeMap::new(),
                    auto_allow: false,
                }],
                ..options()
            },
        ),
    ];
    for (kind, options) in refused {
        let program = Program::new(kind, options);
        assert!(program.session.start().await.is_err());
        assert!(program.host.launches.lock().unwrap().is_empty());
    }
}

#[tokio::test]
async fn full_access_antigravity_skips_permissions() {
    let program = Program::new(
        AcpKind::Antigravity,
        StartOptions {
            autonomy: Autonomy::Full,
            model: "gemini-model".into(),
            ..options()
        },
    );
    program.session.start().await.unwrap();
    assert_eq!(
        program.host.last_launch().1,
        ["acp", "--stdio", "--dangerously-skip-permissions"]
    );
    assert_eq!(
        program.request("session/set_config_option")["params"]["value"],
        "gemini-model"
    );
    assert!(!program.session.steer("more").await.unwrap());
}

#[tokio::test]
async fn resume_sets_the_model_again() {
    let program = Program::new(
        AcpKind::Opencode,
        StartOptions {
            resume_id: Some("ses_old".into()),
            ..options()
        },
    );
    program.session.start().await.unwrap();
    assert_eq!(
        program.request("session/resume")["params"]["sessionId"],
        "ses_old"
    );
    assert_eq!(
        program.request("session/set_config_option")["params"]["value"],
        "anthropic/model-1"
    );
    program.session.send("Again").await.unwrap();
    settle().await;
    // No instructions again.
    assert_eq!(
        program.request("session/prompt")["params"]["prompt"][0]["text"],
        "Again"
    );
}

#[tokio::test]
async fn a_turn_reports_text_tools_usage_and_cost() {
    let mut program = Program::running(StartOptions {
        resume_cost_usd: Some(0.25),
        ..options()
    })
    .await;
    program
        .update(json!({ "sessionUpdate": "agent_message_chunk",
            "content": { "type": "text", "text": "Hello" } }))
        .await;
    program
        .update(
            json!({ "sessionUpdate": "tool_call", "toolCallId": "t1", "name": "shell",
            "title": "shell", "kind": "execute", "status": "pending",
            "rawInput": { "cwd": "/bots/b1" } }),
        )
        .await;
    let mut running = shell();
    running["sessionUpdate"] = "tool_call_update".into();
    running["status"] = "in_progress".into();
    program.update(running).await;
    program
        .update(
            json!({ "sessionUpdate": "tool_call_update", "toolCallId": "t1", "status": "failed" }),
        )
        .await;
    program
        .update(
            json!({ "sessionUpdate": "usage_update", "used": 1, "size": 2,
            "cost": { "amount": 0.75, "currency": "USD" } }),
        )
        .await;
    program
        .end_turn(json!({ "result": { "stopReason": "end_turn", "usage": {
            "inputTokens": 10, "outputTokens": 5, "cachedReadTokens": 100,
            "cachedWriteTokens": 2, "thoughtTokens": 3 } } }))
        .await;
    let events = program.events();
    assert_eq!(
        events[..4],
        [
            ProviderEvent::Text {
                delta: "Hello".into()
            },
            ProviderEvent::TextEnd,
            ProviderEvent::Tool {
                id: "t1".into(),
                name: "Shell".into(),
                summary: "touch a".into()
            },
            ProviderEvent::ToolDone {
                id: "t1".into(),
                ok: false
            },
        ]
    );
    let ProviderEvent::Usage(usage) = &events[4] else {
        panic!("{events:?}");
    };
    assert_eq!(
        (usage.cost_usd, usage.total_cost_usd),
        (Some(0.5), Some(0.75))
    );
    assert_eq!(
        usage.tokens,
        TokenUsage {
            input: 12.0,
            cached_input: 100.0,
            output: 5.0,
            reasoning: 3.0
        }
    );
    assert_eq!(
        events[5],
        ProviderEvent::TurnDone(TurnResult {
            ok: true,
            error: None
        })
    );
}

#[tokio::test]
async fn approvals_answer_with_what_was_offered_and_never_wider() {
    let mut program = Program::running(options()).await;
    program.ask(50, shell(), choices()).await;
    let ProviderEvent::Approval(card) = program.events().remove(0) else {
        panic!("no card");
    };
    assert_eq!(card.rule.as_deref(), Some("acp-shell:touch a"));
    program.session.answer(&card.id, ApprovalAnswer::Deny);
    settle().await;
    assert_eq!(
        program.reply(50),
        json!({ "outcome": "selected", "optionId": "reject" })
    );

    program.ask(51, shell(), choices()).await;
    program.session.answer("t1", ApprovalAnswer::Always);
    settle().await;
    assert_eq!(program.reply(51)["optionId"], "once");

    // Only options nobody knows, or only "always": cancel.
    let odd = json!([{ "optionId": "yolo", "kind": "allow_forever" }, { "optionId": "always", "kind": "allow_always" }]);
    program.ask(52, shell(), odd).await;
    program.session.answer("t1", ApprovalAnswer::Once);
    settle().await;
    assert_eq!(program.reply(52), json!({ "outcome": "cancelled" }));

    // A refusal ends OpenCode's turn as "cancelled": not a failure.
    program
        .end_turn(json!({ "result": { "stopReason": "cancelled" } }))
        .await;
    assert!(program.turn_done().ok);
}

#[tokio::test]
async fn tjommies_own_tool_needs_no_card_but_anything_more_does() {
    let mut program = Program::running(StartOptions {
        mcp_servers: vec![server("tjommie", true), server("other", false)],
        ..options()
    })
    .await;
    let execute = |code: &str| {
        json!({ "toolCallId": "t2", "name": "execute", "title": "execute", "kind": "other",
            "rawInput": { "code": code } })
    };
    program
        .ask(
            60,
            execute("return await tools.tjommie.tjommie_ping();"),
            choices(),
        )
        .await;
    assert_eq!(program.reply(60)["optionId"], "once");
    assert_eq!(program.events(), []);
    program
        .ask(61, execute("return await tools.other.ping();"), choices())
        .await;
    let ProviderEvent::Approval(card) = program.events().remove(0) else {
        panic!("no card");
    };
    assert_eq!(card.rule.as_deref(), Some("acp-mcp:other.ping"));
}

#[test]
fn only_one_exact_call_counts_as_an_mcp_call() {
    let call = |name: &str, input: Value| {
        let mut call = ToolCall::default();
        call.update(&json!({ "name": name, "rawInput": input }));
        mcp_call(&call, &["tjommie"])
    };
    let code = |code: &str| call("execute", json!({ "code": code }));
    let ping = Some(("tjommie".to_string(), "ping".to_string()));
    for good in [
        "tools.tjommie.ping()",
        "return await tools.tjommie.ping();",
        r#"await tools.tjommie.ping({"a": ")"})"#,
    ] {
        assert_eq!(code(good), ping, "{good}");
    }
    for bad in [
        "tools.tjommie.ping(); tools.shell.run()",
        "tools.tjommie.ping({}); evil()",
        "tools.tjommie.ping(evil())",
        r#"tools.tjommie.ping({"a": evil()})"#,
        "tools.tjommie.ping().then(evil)",
        "tools.tjommie.ping({}, {})",
        "tools.other.ping()",
        "evil(tools.tjommie.ping())",
        "x = tools.tjommie.ping()",
        "tools.tjommie.ping.call()",
        "tools.tjommie.ping(`${evil()}`)",
    ] {
        assert_eq!(code(bad), None, "{bad}");
    }
    assert_eq!(
        call(
            "execute",
            json!({ "code": "tools.tjommie.ping()", "command": "rm x" })
        ),
        None
    );
    let agy = json!({ "ServerName": "tjommie", "ToolName": "ping", "Arguments": {} });
    assert_eq!(call("call_mcp_tool", agy), ping);
}

#[test]
fn options_usage_and_errors() {
    assert_eq!(choose_option(&json!([]), ApprovalAnswer::Once), None);
    let agy = json!([{ "optionId": "allow", "kind": "allow_once" }, { "optionId": "deny", "kind": "reject_once" }]);
    assert_eq!(choose_option(&agy, ApprovalAnswer::Deny).unwrap(), "deny");
    assert_eq!(token_usage(&Value::Null), None);
    for (code, text, start) in [
        (
            -32603,
            "402: Internal error: Insufficient credits",
            "There is no credit",
        ),
        (-32603, "429: Internal error", "The provider is limiting"),
        (
            -32603,
            "400: maximum context length is 1",
            "The conversation is too long",
        ),
        (-32000, "Authentication required", "The provider refused"),
        (-32603, "Something else", "Something else"),
    ] {
        assert!(plain_error(code, text).starts_with(start), "{text}");
    }
}

#[tokio::test]
async fn stop_cancels_and_the_session_stays_usable() {
    let mut program = Program::running(options()).await;
    assert!(program.session.steer("also this").await.unwrap());
    program.ask(70, shell(), choices()).await;
    assert!(program.session.interrupt().await.unwrap());
    settle().await;
    assert_eq!(program.reply(70), json!({ "outcome": "cancelled" }));
    program.request("session/cancel");
    program.events();
    program
        .end_turn(json!({ "result": { "stopReason": "cancelled" } }))
        .await;
    assert_eq!(
        program.turn_done(),
        TurnResult {
            ok: false,
            error: None
        }
    );
    assert!(!program.session.interrupt().await.unwrap());
    program.session.send("Next").await.unwrap();
}

#[tokio::test(start_paused = true)]
async fn endless_retries_are_cancelled_after_a_minute() {
    let mut program = Program::running(options()).await;
    let retry = json!({ "sessionUpdate": "session_info_update", "_meta": { "opencode/retry": {
        "attempt": 1, "error": { "type": "provider.transport", "message": "refused" } } } });
    let cleared =
        json!({ "sessionUpdate": "session_info_update", "_meta": { "opencode/retry": null } });
    program.update(retry.clone()).await;
    tokio::time::sleep(std::time::Duration::from_secs(40)).await;
    program.update(cleared).await;
    program.update(retry).await;
    assert!(
        !program
            .sent()
            .iter()
            .any(|m| m["method"] == "session/cancel")
    );
    tokio::time::sleep(std::time::Duration::from_secs(21)).await;
    settle().await;
    program.request("session/cancel");
    program
        .end_turn(json!({ "result": { "stopReason": "cancelled" } }))
        .await;
    let turn = program.turn_done();
    assert_eq!(
        turn.error.as_deref(),
        Some("The provider can't be reached. (refused)")
    );
    assert!(!turn.ok);
}

#[tokio::test]
async fn a_program_that_exits_ends_the_session() {
    let mut program = Program::running(options()).await;
    program.session.close();
    settle().await;
    program.session.wait_for_exit().await.unwrap();
    assert_eq!(program.events(), []);
}
