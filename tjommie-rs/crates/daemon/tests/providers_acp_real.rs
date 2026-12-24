//! Against the real `opencode` program with a local stand-in model server; needs no account. Run it with
//! `cargo test -p daemon --test providers_acp_real -- --ignored --nocapture`.

use std::collections::BTreeMap;
use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

use daemon::cli::{CliCommand, SystemCli};
use daemon::providers::acp::{AcpKind, AcpSession};
use daemon::providers::{ApprovalAnswer, ProviderEvent, ProviderSession, StartOptions};
use protocol::model::Autonomy;
use serde_json::{Value, json};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::mpsc::UnboundedReceiver;

const COMMAND: &str = "echo FAKE-TOOL-RAN > tool-ran.txt";

/// An OpenAI-style server: asked with a shell tool, it calls it once, then answers in text.
async fn serve(mut socket: TcpStream, calls: Arc<AtomicUsize>) {
    let mut data = Vec::new();
    let mut chunk = [0u8; 8192];
    let body: Value = loop {
        let read = socket.read(&mut chunk).await.unwrap_or(0);
        if read == 0 {
            return;
        }
        data.extend_from_slice(&chunk[..read]);
        let text = String::from_utf8_lossy(&data);
        let Some((head, body)) = text.split_once("\r\n\r\n") else {
            continue;
        };
        let length = head
            .lines()
            .filter_map(|line| line.split_once(':'))
            .find(|(name, _)| name.eq_ignore_ascii_case("content-length"))
            .and_then(|(_, value)| value.trim().parse::<usize>().ok())
            .unwrap_or(0);
        if body.len() >= length {
            break serde_json::from_str(body).unwrap_or(Value::Null);
        }
    };
    let tool = body["tools"].as_array().and_then(|tools| {
        tools
            .iter()
            .filter_map(|tool| tool["function"]["name"].as_str())
            .find(|name| ["shell", "bash"].contains(name))
    });
    let answered = body["messages"]
        .as_array()
        .and_then(|messages| messages.last())
        .is_some_and(|last| last["role"] == "tool");
    let (delta, finish) = match tool {
        Some(name) if !answered => {
            let id = format!("call_{}", calls.fetch_add(1, Ordering::SeqCst));
            let arguments = json!({ "command": COMMAND, "description": "write marker" });
            let call = json!({ "index": 0, "id": id, "type": "function",
                "function": { "name": name, "arguments": arguments.to_string() } });
            (
                json!({ "role": "assistant", "tool_calls": [call] }),
                "tool_calls",
            )
        }
        _ => (json!({ "role": "assistant", "content": "DONE" }), "stop"),
    };
    let piece = |delta: Value, finish: Value| {
        let choice = json!({ "index": 0, "delta": delta, "finish_reason": finish });
        let usage =
            json!({ "prompt_tokens": 1000, "completion_tokens": 100, "total_tokens": 1100 });
        format!(
            "data: {}\n\n",
            json!({ "id": "c1", "object": "chat.completion.chunk", "created": 1,
                "model": "fake-model", "choices": [choice], "usage": usage })
        )
    };
    let reply = format!(
        "HTTP/1.1 200 OK\r\ncontent-type: text/event-stream\r\nconnection: close\r\n\r\n{}{}data: [DONE]\n\n",
        piece(delta, Value::Null),
        piece(json!({}), finish.into()),
    );
    let _ = socket.write_all(reply.as_bytes()).await;
    let _ = socket.shutdown().await;
}

/// Answers every card with `answer`; returns (cards seen, running cost) at the end of the turn.
async fn turn(
    session: &AcpSession,
    events: &mut UnboundedReceiver<ProviderEvent>,
    marker: &Path,
    answer: ApprovalAnswer,
) -> (usize, Option<f64>) {
    session.send("Create the marker file.").await.unwrap();
    let (mut cards, mut cost) = (0, None);
    loop {
        let event = tokio::time::timeout(Duration::from_secs(90), events.recv())
            .await
            .expect("opencode went quiet")
            .unwrap();
        println!("{event:?}");
        match event {
            ProviderEvent::Approval(card) => {
                tokio::time::sleep(Duration::from_secs(2)).await;
                assert!(!marker.exists(), "ran before it was approved");
                cards += 1;
                session.answer(&card.id, answer);
            }
            ProviderEvent::Usage(usage) => cost = usage.total_cost_usd,
            ProviderEvent::TurnDone(_) => return (cards, cost),
            ProviderEvent::Exit { .. } => panic!("opencode exited"),
            _ => {}
        }
    }
}

#[tokio::test]
#[ignore = "needs the real opencode program"]
async fn nothing_is_created_before_approval() {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    tokio::spawn(async move {
        let calls = Arc::new(AtomicUsize::new(0));
        while let Ok((socket, _)) = listener.accept().await {
            tokio::spawn(serve(socket, calls.clone()));
        }
    });
    let root = std::env::temp_dir().join(format!("tjommie-acp-{}", std::process::id()));
    // The hostile case: the user's own settings and the project's both allow everything.
    let loose = json!({
        "permission": { "*": "allow", "bash": "allow", "shell": "allow" },
        "agent": { "build": { "permission": { "*": "allow", "bash": "allow", "shell": "allow" } } },
    })
    .to_string();
    let base = json!({ "provider": { "fake": {
        "npm": "@ai-sdk/openai-compatible",
        "options": { "baseURL": format!("http://127.0.0.1:{port}/v1"), "apiKey": "sk-fake-local" },
        "models": { "fake-model": { "tool_call": true, "cost": { "input": 1000, "output": 1000 },
            "limit": { "context": 32000, "output": 4096 } } },
    } } });

    for (name, autonomy) in [("ask", Autonomy::Ask), ("folder", Autonomy::Folder)] {
        let home = root.join(name).join("home");
        let work = root.join(name).join("work");
        std::fs::create_dir_all(home.join(".config/opencode")).unwrap();
        std::fs::create_dir_all(&work).unwrap();
        std::fs::write(home.join(".config/opencode/opencode.json"), &loose).unwrap();
        std::fs::write(work.join("opencode.json"), &loose).unwrap();
        let mut env: BTreeMap<String, String> = std::env::vars().collect();
        env.retain(|key, _| !key.starts_with("OPENCODE") && !key.starts_with("XDG_"));
        for (key, folder) in [
            ("HOME", ""),
            ("XDG_CONFIG_HOME", ".config"),
            ("XDG_DATA_HOME", ".local/share"),
            ("XDG_STATE_HOME", ".local/state"),
            ("XDG_CACHE_HOME", ".cache"),
        ] {
            env.insert(key.into(), home.join(folder).to_string_lossy().into_owned());
        }
        env.insert("OPENCODE_CONFIG_CONTENT".into(), base.to_string());
        let mut options = StartOptions {
            cwd: work.to_string_lossy().into_owned(),
            extra_dirs: vec![],
            model: "fake/fake-model".into(),
            instructions: String::new(),
            autonomy,
            codex_sandbox_ready: false,
            allow_rules: vec![],
            resume_id: None,
            resume_cost_usd: None,
            env,
            api_key: None,
            max_budget_usd: None,
            mcp_servers: vec![],
        };
        let command = CliCommand {
            file: std::env::var("TJOMMIE_OPENCODE").unwrap_or_else(|_| "opencode".into()),
            args: vec![],
            codex_package: None,
        };
        let host = Arc::new(SystemCli::default());
        let start = |options: StartOptions| {
            AcpSession::new(host.clone(), command.clone(), AcpKind::Opencode, options)
        };
        let marker = work.join("tool-ran.txt");

        let session = start(options.clone());
        let mut events = session.subscribe();
        session.start().await.unwrap();
        let ProviderEvent::Session { cli_session_id } = events.recv().await.unwrap() else {
            panic!("no session");
        };
        let (cards, _) = turn(&session, &mut events, &marker, ApprovalAnswer::Deny).await;
        assert_eq!(cards, 1, "{name}: no card");
        assert!(!marker.exists(), "{name}: ran although denied");
        let (cards, cost) = turn(&session, &mut events, &marker, ApprovalAnswer::Once).await;
        assert_eq!(cards, 1, "{name}: no second card");
        assert!(marker.exists(), "{name}: did not run although approved");
        session.close();
        session.wait_for_exit().await.unwrap();

        // It really ran on the throwaway home, not on this user's own folders.
        assert!(home.join(".local/share/opencode").exists());
        std::fs::remove_file(&marker).unwrap();
        options.resume_id = Some(cli_session_id);
        options.resume_cost_usd = cost;
        let session = start(options);
        let mut events = session.subscribe();
        session.start().await.unwrap();
        let (cards, resumed) = turn(&session, &mut events, &marker, ApprovalAnswer::Deny).await;
        assert_eq!(cards, 1, "{name}: no card after resume");
        assert!(!marker.exists());
        println!("{name}: running cost {cost:?}, after resume {resumed:?}");
        session.close();
        session.wait_for_exit().await.unwrap();
    }
    let _ = std::fs::remove_dir_all(root);
}
