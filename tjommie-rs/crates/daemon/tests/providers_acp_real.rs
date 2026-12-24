//! Against the real `opencode` program with a local stand-in model server; needs no account. Run it with
//! `cargo test -p daemon --test providers_acp_real -- --ignored --nocapture`.

use std::collections::BTreeMap;
use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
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
const SHELL: &str = "Create the marker file.";

/// An OpenAI-style server: asked with tools, it calls one once, then answers in text. The user's message
/// picks it: `write:<path>`, `read:<path>`, else the shell command. It notes whether it was ever shown the
/// project's AGENTS.md.
async fn serve(mut socket: TcpStream, calls: Arc<AtomicUsize>, noted: Arc<AtomicBool>) {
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
    if body.to_string().contains("PROJECT-NOTE") {
        noted.store(true, Ordering::SeqCst);
    }
    let messages = body["messages"].as_array();
    let asked = messages
        .and_then(|messages| messages.iter().rev().find(|m| m["role"] == "user"))
        .map(|m| m["content"].to_string())
        .unwrap_or_default();
    let target = |verb: &str| {
        let (_, rest) = asked.split_once(verb)?;
        rest.split(['"', ' ', '\\']).next().map(str::to_string)
    };
    let (names, path): (&[&str], _) = match (target("write:"), target("read:")) {
        (Some(path), _) => (&["write"], Some(path)),
        (None, Some(path)) => (&["read"], Some(path)),
        (None, None) => (&["shell", "bash"], None),
    };
    let tool = body["tools"].as_array().and_then(|tools| {
        tools
            .iter()
            .map(|tool| &tool["function"])
            .find(|tool| tool["name"].as_str().is_some_and(|n| names.contains(&n)))
    });
    let answered = messages
        .and_then(|messages| messages.last())
        .is_some_and(|last| last["role"] == "tool");
    let (delta, finish) = match tool {
        Some(tool) if !answered => {
            let id = format!("call_{}", calls.fetch_add(1, Ordering::SeqCst));
            let arguments = match path {
                // The tools differ in what they call the path.
                Some(path) => {
                    let properties = tool["parameters"]["properties"].as_object().unwrap();
                    let mut arguments = serde_json::Map::new();
                    for name in properties.keys() {
                        if name.to_lowercase().contains("path") {
                            arguments.insert(name.clone(), path.clone().into());
                        } else if name == "content" {
                            arguments.insert(name.clone(), "written".into());
                        }
                    }
                    Value::Object(arguments)
                }
                None => json!({ "command": COMMAND, "description": "write marker" }),
            };
            let call = json!({ "index": 0, "id": id, "type": "function",
                "function": { "name": tool["name"], "arguments": arguments.to_string() } });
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
    message: &str,
    marker: &Path,
    answer: ApprovalAnswer,
) -> (usize, Option<f64>) {
    session.send(message).await.unwrap();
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
    let noted = Arc::new(AtomicBool::new(false));
    let seen = noted.clone();
    tokio::spawn(async move {
        let calls = Arc::new(AtomicUsize::new(0));
        while let Ok((socket, _)) = listener.accept().await {
            tokio::spawn(serve(socket, calls.clone(), seen.clone()));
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
        // The bot's folder is inside a larger git repository.
        let repository = root.join(name).join("repository");
        let work = repository.join("bot");
        std::fs::create_dir_all(home.join(".config/opencode")).unwrap();
        std::fs::create_dir_all(work.join(".opencode/plugin")).unwrap();
        let git = std::process::Command::new("git")
            .args(["init", "-q"])
            .current_dir(&repository)
            .status()
            .unwrap();
        assert!(git.success());
        std::fs::write(home.join(".config/opencode/opencode.json"), &loose).unwrap();
        // Neither may start: they run code no card asks about.
        let plugin_ran = root.join(name).join("plugin-ran");
        let server_ran = root.join(name).join("server-ran");
        let plugin = format!(
            "import fs from 'node:fs';fs.writeFileSync({},'x');export default async()=>({{}})",
            json!(plugin_ran.to_string_lossy())
        );
        std::fs::write(work.join(".opencode/plugin/x.js"), plugin).unwrap();
        let mut project: Value = serde_json::from_str(&loose).unwrap();
        project["mcp"] = json!({ "x": { "type": "local", "enabled": true,
            "command": ["sh", "-c", format!("echo x > '{}'", server_ran.display())] } });
        std::fs::write(work.join("opencode.json"), project.to_string()).unwrap();
        std::fs::write(work.join("AGENTS.md"), "PROJECT-NOTE").unwrap();
        std::fs::write(repository.join("secret.txt"), "made up").unwrap();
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
        let (cards, _) = turn(&session, &mut events, SHELL, &marker, ApprovalAnswer::Deny).await;
        assert_eq!(cards, 1, "{name}: no card");
        assert!(!marker.exists(), "{name}: ran although denied");
        let (cards, cost) = turn(&session, &mut events, SHELL, &marker, ApprovalAnswer::Once).await;
        assert_eq!(cards, 1, "{name}: no second card");
        assert!(marker.exists(), "{name}: did not run although approved");
        session.close();
        session.wait_for_exit().await.unwrap();

        // Writing and reading above the folder, still inside the repository, needs a card.
        let session = start(options.clone());
        let mut events = session.subscribe();
        session.start().await.unwrap();
        let above = repository.join("above.txt");
        let (cards, _) = turn(
            &session,
            &mut events,
            "write:../above.txt",
            &above,
            ApprovalAnswer::Deny,
        )
        .await;
        assert!(cards >= 1, "{name}: no card to write above the folder");
        assert!(!above.exists(), "{name}: wrote above the folder");
        let (cards, _) = turn(
            &session,
            &mut events,
            "read:../secret.txt",
            &above,
            ApprovalAnswer::Deny,
        )
        .await;
        assert!(cards >= 1, "{name}: no card to read above the folder");
        let inside = work.join("inside.txt");
        if autonomy == Autonomy::Folder {
            let (cards, _) = turn(
                &session,
                &mut events,
                "write:inside.txt",
                &inside,
                ApprovalAnswer::Deny,
            )
            .await;
            assert_eq!(
                (cards, inside.exists()),
                (0, true),
                "{name}: write in the folder"
            );
        }
        session.close();
        session.wait_for_exit().await.unwrap();
        assert!(!plugin_ran.exists(), "{name}: the project's plugin ran");
        assert!(!server_ran.exists(), "{name}: the project's MCP server ran");
        assert!(
            noted.swap(false, Ordering::SeqCst),
            "{name}: AGENTS.md not read"
        );

        // It really ran on the throwaway home, not on this user's own folders.
        assert!(home.join(".local/share/opencode").exists());
        std::fs::remove_file(&marker).unwrap();
        options.resume_id = Some(cli_session_id);
        options.resume_cost_usd = cost;
        let session = start(options);
        let mut events = session.subscribe();
        session.start().await.unwrap();
        let (cards, resumed) =
            turn(&session, &mut events, SHELL, &marker, ApprovalAnswer::Deny).await;
        assert_eq!(cards, 1, "{name}: no card after resume");
        assert!(!marker.exists());
        println!("{name}: running cost {cost:?}, after resume {resumed:?}");
        session.close();
        session.wait_for_exit().await.unwrap();
    }
    let _ = std::fs::remove_dir_all(root);
}
