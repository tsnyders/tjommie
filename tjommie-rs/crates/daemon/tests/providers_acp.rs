//! The ACP session (Antigravity and OpenCode): a test-owned `JsonRpcLines` stands in for `<cli> acp`, answering the
//! handshake itself; each test answers `session/prompt` when it wants the turn to end.

mod providers_fakes;

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex, Weak};

use daemon::cli::{ChildExit, CliExit, CliHost, KillTree};
use daemon::providers::acp::{AcpSession, launch_env};
use daemon::providers::codex_rpc::{CodexServer, JsonRpcLines};
use daemon::providers::{ApprovalAnswer, ProviderEvent, ProviderSession, StartOptions, TurnResult};
use protocol::model::Autonomy;
use providers_fakes::{FakeHost, command, drain, settle};
use serde_json::{Value, json};
use tokio::sync::mpsc;

fn options() -> StartOptions {
    StartOptions {
        cwd: "/bots/b1".into(),
        extra_dirs: vec![],
        model: "gemini-4-neon-high".into(),
        instructions: "Be brief.".into(),
        autonomy: Autonomy::Folder,
        codex_sandbox_ready: false,
        allow_rules: vec![],
        resume_id: None,
        resume_cost_usd: None,
        env: BTreeMap::new(),
        api_key: None,
        max_budget_usd: None,
        mcp_servers: vec![],
        effort: None,
    }
}

struct Harness {
    acp: AcpSession,
    rpc: Arc<JsonRpcLines>,
    sent: Arc<Mutex<Vec<Value>>>,
    events: mpsc::UnboundedReceiver<ProviderEvent>,
    exit: ChildExit,
}

impl Harness {
    fn line(&self, message: Value) {
        self.rpc.handle_line(&message.to_string());
    }
    fn update(&self, update: Value) {
        self.line(json!({ "jsonrpc": "2.0", "method": "session/update", "params": { "sessionId": "s1", "update": update } }));
    }
    fn requests(&self, method: &str) -> Vec<Value> {
        self.sent
            .lock()
            .unwrap()
            .iter()
            .filter(|message| message["method"] == method)
            .cloned()
            .collect()
    }
    fn responses(&self) -> Vec<Value> {
        self.sent
            .lock()
            .unwrap()
            .iter()
            .filter(|message| message.get("method").is_none())
            .cloned()
            .collect()
    }
    fn events(&mut self) -> Vec<ProviderEvent> {
        drain(&mut self.events)
    }
    /// Ends the waiting prompt with `stop`.
    fn end_turn(&self, stop: &str) {
        let prompt = self.requests("session/prompt").pop().expect("a prompt");
        self.line(
            json!({ "jsonrpc": "2.0", "id": prompt["id"], "result": { "stopReason": stop } }),
        );
    }
}

/// `load_ok`: whether `session/load` succeeds (a saved session the CLI still knows).
fn build(change: impl FnOnce(&mut StartOptions), load_ok: bool) -> Harness {
    let sent = Arc::new(Mutex::new(Vec::new()));
    let rpc = Arc::new_cyclic(|weak: &Weak<JsonRpcLines>| {
        let (weak, sent) = (weak.clone(), Arc::clone(&sent));
        JsonRpcLines::tagged(move |line| {
            let message: Value = serde_json::from_str(&line).unwrap();
            sent.lock().unwrap().push(message.clone());
            let answer = match message["method"].as_str() {
                Some("initialize") => Some(json!({ "result": { "protocolVersion": 1 } })),
                Some("session/new") => {
                    Some(json!({ "result": { "sessionId": "s1", "configOptions": [
                        { "id": "model" },
                        { "id": "effort", "category": "thought_level", "options": [{ "value": "low" }, { "value": "high" }] }
                    ] } }))
                }
                Some("session/load") if load_ok => {
                    // A replayed message the session must ignore.
                    let rpc = weak.upgrade().unwrap();
                    rpc.handle_line(&json!({ "jsonrpc": "2.0", "method": "session/update", "params": { "sessionId": "saved", "update": { "sessionUpdate": "agent_message_chunk", "content": { "type": "text", "text": "old" } } } }).to_string());
                    Some(json!({ "result": {} }))
                }
                Some("session/load") => {
                    Some(json!({ "error": { "code": -32002, "message": "Session not found" } }))
                }
                Some("session/set_config_option" | "session/set_model") => {
                    Some(json!({ "result": {} }))
                }
                _ => None,
            };
            if let Some(mut answer) = answer {
                answer["id"] = message["id"].clone();
                answer["jsonrpc"] = json!("2.0");
                weak.upgrade().unwrap().handle_line(&answer.to_string());
            }
            Ok(())
        })
    });
    let exit = ChildExit::new();
    let kill_tree: KillTree = {
        let exit = exit.clone();
        Arc::new(move || {
            exit.fire(CliExit::Exited {
                code: Some(0),
                signal: None,
            });
            Box::pin(async { Ok(()) })
        })
    };
    let close: Arc<dyn Fn() + Send + Sync> = {
        let exit = exit.clone();
        Arc::new(move || {
            exit.fire(CliExit::Exited {
                code: Some(0),
                signal: None,
            })
        })
    };
    let host = Arc::new(FakeHost::default());
    host.push_server(CodexServer {
        rpc: Arc::clone(&rpc),
        pid: Some(5001),
        exit: exit.clone(),
        kill_tree,
        close,
        retirement: None,
    });
    let mut options = options();
    change(&mut options);
    let cli_host: Arc<dyn CliHost> = host;
    let acp = AcpSession::new(cli_host, command("agy"), options, "Antigravity");
    let events = acp.subscribe();
    Harness {
        acp,
        rpc,
        sent,
        events,
        exit,
    }
}

async fn started(change: impl FnOnce(&mut StartOptions)) -> Harness {
    let mut h = build(change, false);
    h.acp.start().await.unwrap();
    h.events();
    h
}

#[tokio::test]
async fn starts_and_streams_a_turn() {
    let mut h = build(|_| {}, false);
    h.acp.start().await.unwrap();
    assert_eq!(h.requests("initialize").len(), 1);
    assert_eq!(h.requests("session/new")[0]["params"]["cwd"], "/bots/b1");
    assert_eq!(
        h.requests("session/set_config_option")[0]["params"],
        json!({ "sessionId": "s1", "configId": "model", "value": "gemini-4-neon-high" })
    );
    assert!(
        h.requests("initialize")[0]["jsonrpc"] == "2.0",
        "every message is tagged"
    );
    assert_eq!(
        h.events(),
        [ProviderEvent::Session {
            cli_session_id: "s1".into()
        }]
    );
    h.acp.send("Hello").await.unwrap();
    h.update(json!({ "sessionUpdate": "agent_message_chunk", "content": { "type": "text", "text": "Hi " } }));
    h.update(json!({ "sessionUpdate": "agent_message_chunk", "content": { "type": "text", "text": "there" } }));
    h.end_turn("end_turn");
    settle().await;
    assert_eq!(
        h.events(),
        [
            ProviderEvent::Text {
                delta: "Hi ".into()
            },
            ProviderEvent::Text {
                delta: "there".into()
            },
            ProviderEvent::TextEnd,
            ProviderEvent::TurnDone(TurnResult {
                ok: true,
                error: None
            }),
        ]
    );
}

#[tokio::test]
async fn instructions_lead_the_first_prompt() {
    let h = started(|_| {}).await;
    h.acp.send("First").await.unwrap();
    h.end_turn("end_turn");
    settle().await;
    h.acp.send("Second").await.unwrap();
    let prompts = h.requests("session/prompt");
    let first = prompts[0]["params"]["prompt"][0]["text"]
        .as_str()
        .unwrap()
        .to_owned();
    assert!(
        first.starts_with("[Tjommie instructions]\nBe brief."),
        "{first}"
    );
    assert!(first.ends_with("\n\nFirst"), "{first}");
    assert_eq!(prompts[1]["params"]["prompt"][0]["text"], "Second");
}

#[tokio::test]
async fn resumes_with_session_load() {
    let mut h = build(|options| options.resume_id = Some("saved".into()), true);
    h.acp.start().await.unwrap();
    assert!(h.requests("session/new").is_empty());
    assert_eq!(
        h.requests("session/load")[0]["params"]["sessionId"],
        "saved"
    );
    assert_eq!(
        h.events(),
        [ProviderEvent::Session {
            cli_session_id: "saved".into()
        }],
        "the replayed message is ignored"
    );
    h.acp.send("Again").await.unwrap();
    assert_eq!(
        h.requests("session/prompt")[0]["params"]["prompt"][0]["text"],
        "Again",
        "a resumed session has its instructions already"
    );
}

#[tokio::test]
async fn an_unknown_session_starts_fresh() {
    let mut h = build(|options| options.resume_id = Some("gone".into()), false);
    h.acp.start().await.unwrap();
    assert_eq!(h.requests("session/new").len(), 1);
    assert_eq!(
        h.events(),
        [ProviderEvent::Session {
            cli_session_id: "s1".into()
        }]
    );
}

#[tokio::test]
async fn tool_calls_become_activity() {
    let mut h = started(|_| {}).await;
    h.acp.send("Look").await.unwrap();
    h.update(json!({ "sessionUpdate": "tool_call", "toolCallId": "t1", "title": "Read README.md", "kind": "read", "status": "pending" }));
    h.update(
        json!({ "sessionUpdate": "tool_call_update", "toolCallId": "t1", "status": "completed" }),
    );
    h.update(json!({ "sessionUpdate": "tool_call", "toolCallId": "t2", "title": "Run tests", "kind": "execute" }));
    h.update(
        json!({ "sessionUpdate": "tool_call_update", "toolCallId": "t2", "status": "failed" }),
    );
    assert_eq!(
        h.events(),
        [
            ProviderEvent::Tool {
                id: "t1".into(),
                name: "Read README.md".into(),
                summary: "Read README.md".into()
            },
            ProviderEvent::ToolDone {
                id: "t1".into(),
                ok: true
            },
            ProviderEvent::Tool {
                id: "t2".into(),
                name: "Run tests".into(),
                summary: "Run tests".into()
            },
            ProviderEvent::ToolDone {
                id: "t2".into(),
                ok: false
            },
        ]
    );
}

fn permission(id: u64) -> Value {
    json!({ "jsonrpc": "2.0", "id": id, "method": "session/request_permission", "params": {
        "sessionId": "s1",
        "toolCall": { "toolCallId": "t1", "title": "Delete build/", "kind": "delete", "rawInput": { "path": "build" } },
        "options": [
            { "optionId": "yes", "name": "Allow", "kind": "allow_once" },
            { "optionId": "always", "name": "Always", "kind": "allow_always" },
            { "optionId": "no", "name": "Reject", "kind": "reject_once" }
        ]
    } })
}

#[tokio::test]
async fn permission_requests_become_approvals_and_answers_pick_options() {
    let mut h = started(|_| {}).await;
    h.acp.send("Clean up").await.unwrap();
    h.line(permission(41));
    let events = h.events();
    let [ProviderEvent::Approval(approval)] = events.as_slice() else {
        panic!("one approval: {events:?}")
    };
    assert_eq!(approval.summary, "Delete build/");
    assert_eq!(approval.tool, "delete");
    assert!(
        approval.detail.contains("\"path\": \"build\""),
        "{}",
        approval.detail
    );
    h.acp.answer(&approval.id, ApprovalAnswer::Always);
    h.line(permission(42));
    let events = h.events();
    let [ProviderEvent::Approval(second)] = events.as_slice() else {
        panic!("{events:?}")
    };
    h.acp.answer(&second.id, ApprovalAnswer::Deny);
    let answers = h.responses();
    assert_eq!(answers[0]["id"], 41);
    assert_eq!(answers[0]["result"]["outcome"]["optionId"], "always");
    assert_eq!(answers[1]["result"]["outcome"]["optionId"], "no");
}

#[tokio::test]
async fn full_auto_approves_without_asking() {
    let mut h = started(|options| options.autonomy = Autonomy::Full).await;
    h.acp.send("Clean up").await.unwrap();
    h.line(permission(41));
    assert!(h.events().is_empty(), "no approval shown");
    assert_eq!(h.responses()[0]["result"]["outcome"]["optionId"], "yes");
}

#[tokio::test]
async fn stop_cancels_the_turn() {
    let mut h = started(|_| {}).await;
    h.acp.send("Long job").await.unwrap();
    h.line(permission(41));
    h.events();
    assert!(h.acp.interrupt().await.unwrap());
    assert_eq!(h.requests("session/cancel")[0]["params"]["sessionId"], "s1");
    assert_eq!(
        h.responses()[0]["result"]["outcome"]["outcome"],
        "cancelled",
        "the open question is cancelled"
    );
    h.end_turn("cancelled");
    settle().await;
    assert_eq!(
        h.events(),
        [ProviderEvent::TurnDone(TurnResult {
            ok: false,
            error: None
        })]
    );
}

#[tokio::test]
async fn a_turn_cut_short_is_not_a_success() {
    for (stop, error) in [
        (
            "max_tokens",
            "The model reached its output limit before it finished.",
        ),
        (
            "max_turn_requests",
            "The agent reached its limit of steps for one turn.",
        ),
        ("something_new", "The turn ended early (something_new)."),
    ] {
        let mut h = started(|_| {}).await;
        h.acp.send("Work").await.unwrap();
        h.events();
        h.end_turn(stop);
        settle().await;
        assert_eq!(
            h.events(),
            [ProviderEvent::TurnDone(TurnResult {
                ok: false,
                error: Some(error.into())
            })],
            "{stop}"
        );
    }
}

#[tokio::test]
async fn a_cli_that_exits_mid_turn_fails_the_turn() {
    let mut h = started(|_| {}).await;
    h.acp.send("Work").await.unwrap();
    h.exit.fire(CliExit::Exited {
        code: Some(1),
        signal: None,
    });
    h.rpc.fail_all(daemon::providers::ProviderError::Failed(
        "Antigravity exited".into(),
    ));
    settle().await;
    let events = h.events();
    assert!(
        events.iter().any(|event| matches!(event, ProviderEvent::Exit { error: Some(error), .. } if error.starts_with("Antigravity stopped"))),
        "{events:?}"
    );
    assert!(
        !events
            .iter()
            .any(|event| matches!(event, ProviderEvent::TurnDone(_))),
        "the exit fails the turn, once: {events:?}"
    );
}

/// OpenCode acts without asking unless its config says otherwise, so an agent short of Full autonomy launches it with
/// every permission set to ask; Antigravity's `agy acp` asks by default (it auto-approves only with a flag Tjommie never
/// passes).
#[test]
fn opencode_asks_before_acting_unless_the_agent_has_full_autonomy() {
    let mut folder = options();
    folder.env.insert("KEEP".into(), "1".into());
    let env = launch_env("OpenCode", &folder);
    assert_eq!(env.get("KEEP").map(String::as_str), Some("1"));
    let content: Value =
        serde_json::from_str(env.get("OPENCODE_CONFIG_CONTENT").expect("set")).unwrap();
    assert_eq!(content, json!({ "permission": "ask" }));

    let mut full = options();
    full.autonomy = Autonomy::Full;
    assert!(!launch_env("OpenCode", &full).contains_key("OPENCODE_CONFIG_CONTENT"));
    assert!(!launch_env("Antigravity", &folder).contains_key("OPENCODE_CONFIG_CONTENT"));
}

/// Many-agents plan, task 3: the thinking level, when the CLI offers one with that value.
#[tokio::test]
async fn sets_the_thinking_level_when_offered() {
    let h = started(|options| options.effort = Some(protocol::bot_details::Effort::High)).await;
    let set = h.requests("session/set_config_option");
    assert_eq!(set.len(), 2, "{set:?}");
    assert_eq!(set[1]["params"]["configId"], "effort");
    assert_eq!(set[1]["params"]["value"], "high");
}

#[tokio::test]
async fn ignores_a_thinking_level_the_cli_does_not_offer() {
    let h = started(|options| options.effort = Some(protocol::bot_details::Effort::Max)).await;
    assert_eq!(
        h.requests("session/set_config_option").len(),
        1,
        "only the model"
    );
}

/// Live work, task 1: an ACP `plan` session update becomes a plan; an unknown status counts as pending.
#[tokio::test]
async fn acp_plan_updates_become_a_plan() {
    use daemon::providers::{PlanStep, StepStatus};
    let mut h = started(|_| {}).await;
    h.acp.send("Plan it").await.unwrap();
    h.update(json!({ "sessionUpdate": "plan", "entries": [
        { "content": "Read the till code", "priority": "high", "status": "completed" },
        { "content": "Fix the double print", "priority": "high", "status": "in_progress" },
        { "content": "Run the tests", "priority": "medium", "status": "someday" }
    ] }));
    assert_eq!(
        h.events(),
        [ProviderEvent::Plan(vec![
            PlanStep {
                text: "Read the till code".into(),
                status: StepStatus::Done
            },
            PlanStep {
                text: "Fix the double print".into(),
                status: StepStatus::Doing
            },
            PlanStep {
                text: "Run the tests".into(),
                status: StepStatus::Pending
            },
        ])]
    );
}
