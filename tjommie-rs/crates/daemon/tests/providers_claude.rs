//! Port of `packages/daemon/src/providers/claude.test.ts`. Fake children stand in for the CLI; no real Claude runs.

mod providers_fakes;

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use daemon::cli::CliHost;
use daemon::providers::claude::{ClaudeSession, SessionFiles, claude_args, claude_mode};
use daemon::providers::{ApiKey, McpServer, ProviderEvent, ProviderSession, StartOptions, Usage};
use protocol::model::Autonomy;
use providers_fakes::{FakeHost, command, drain, fake_child, settle, temp_root};
use serde_json::{Value, json};
use tokio::io::AsyncWriteExt;

fn base(cwd: &Path) -> StartOptions {
    StartOptions {
        cwd: cwd.to_string_lossy().into_owned(),
        extra_dirs: vec![],
        model: "sonnet".into(),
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

fn files() -> SessionFiles {
    SessionFiles {
        instructions: "instructions.txt".into(),
        mcp: "mcp.json".into(),
    }
}

fn arg_after(args: &[String], flag: &str) -> String {
    args[args.iter().position(|arg| arg == flag).expect(flag) + 1].clone()
}

fn session(host: &Arc<FakeHost>, options: StartOptions) -> ClaudeSession {
    let host: Arc<dyn CliHost> = host.clone();
    ClaudeSession::new(host, command("claude"), options)
}

fn read_json(path: &Path) -> Value {
    serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap()
}

// describe("claudeArgs")

#[test]
fn maps_autonomy_to_claudes_permission_modes() {
    assert_eq!(
        [
            claude_mode(Autonomy::Ask),
            claude_mode(Autonomy::Folder),
            claude_mode(Autonomy::Full)
        ],
        ["manual", "acceptEdits", "bypassPermissions"]
    );
}

/// Many-agents plan, task 3: the agent's thinking level goes right after its model.
#[test]
fn claude_args_pass_the_thinking_level() {
    let root = temp_root();
    let options = StartOptions {
        effort: Some(protocol::bot_details::Effort::Xhigh),
        ..base(root.path())
    };
    let args = claude_args(&options, &files()).unwrap();
    let model = args.iter().position(|arg| arg == "--model").unwrap();
    assert_eq!(args[model + 2..model + 4], ["--effort", "xhigh"]);
    let plain = claude_args(&base(root.path()), &files()).unwrap();
    assert!(!plain.iter().any(|arg| arg == "--effort"));
}

#[test]
fn starts_a_headless_stream_json_session_with_approvals_over_stdio_and_no_outside_mcp_servers() {
    let root = temp_root();
    assert_eq!(
        claude_args(&base(root.path()), &files()).unwrap(),
        [
            "-p",
            "--input-format",
            "stream-json",
            "--output-format",
            "stream-json",
            "--verbose",
            "--include-partial-messages",
            "--permission-prompt-tool",
            "stdio",
            "--permission-mode",
            "acceptEdits",
            "--model",
            "sonnet",
            "--append-system-prompt-file",
            "instructions.txt",
            "--strict-mcp-config",
        ]
    );
}

#[test]
fn adds_extra_folders_the_session_to_resume_and_saved_rules_last() {
    let root = temp_root();
    let options = StartOptions {
        extra_dirs: vec!["C:\\home".into()],
        resume_id: Some("abc".into()),
        allow_rules: vec!["Write".into(), "Bash(npm test *)".into()],
        ..base(root.path())
    };
    let args = claude_args(&options, &files()).unwrap();
    assert_eq!(
        args[args.len() - 7..],
        [
            "--add-dir",
            "C:\\home",
            "--resume",
            "abc",
            "--allowedTools",
            "Write",
            "Bash(npm test *)"
        ]
    );
}

#[test]
fn attaches_mcp_servers_and_allows_the_tools_of_the_ones_marked_auto_allow() {
    let root = temp_root();
    let options = StartOptions {
        allow_rules: vec!["Write".into()],
        mcp_servers: vec![
            McpServer::Http {
                name: "tjommie".into(),
                url: "http://127.0.0.1:47100/mcp".into(),
                headers: BTreeMap::from([("Authorization".into(), "Bearer t0k".into())]),
                auto_allow: true,
            },
            McpServer::Stdio {
                name: "browser".into(),
                command: "C:\\node.exe".into(),
                args: vec!["cli.js".into(), "--headless".into()],
                env: BTreeMap::new(),
                auto_allow: false,
            },
        ],
        ..base(root.path())
    };
    let args = claude_args(&options, &files()).unwrap();
    assert_eq!(arg_after(&args, "--mcp-config"), files().mcp);
    assert!(!args.join(" ").contains("Bearer t0k"));
    assert_eq!(
        args[args.len() - 3..],
        ["--allowedTools", "mcp__tjommie", "Write"]
    );
}

#[test]
fn passes_awkward_instructions_through_process_arguments_unchanged_argument_round_trip() {
    let root = temp_root();
    let instructions =
        "Say \"hi\" & 'bye'\n100% ^caret <tag> | pipe naïve ✓ C:\\Users\\Thabo Mokoena";
    let args = claude_args(
        &StartOptions {
            instructions: instructions.into(),
            ..base(root.path())
        },
        &files(),
    )
    .unwrap();
    let script = root.path().join("print-args.js");
    std::fs::write(
        &script,
        "process.stdout.write(JSON.stringify(process.argv.slice(2)))",
    )
    .unwrap();
    let out = daemon::spawn::command("node")
        .arg(&script)
        .args(&args)
        .output()
        .expect("node runs");
    assert_eq!(
        serde_json::from_slice::<Vec<String>>(&out.stdout).unwrap(),
        args
    );
}

// describe("ClaudeSession folder permissions")

/// What `icacls /inheritance:r /grant:r *<sid>:(OI)(CI)F` leaves on a session folder, read as SDDL so principals are SIDs and
/// not display names: the DACL is protected, nothing is inherited, the user has full control of the folder and below, and
/// nobody else is trusted except SYSTEM and Administrators. The owner's non-elevated account ends up with its own entry
/// only, but the hosted runner's elevated administrator also keeps explicit SYSTEM and Administrators entries. Those two can
/// take ownership of any folder anyway, so they don't weaken it; an entry for Everyone, Users or Authenticated Users would.
#[cfg(windows)] // Windows-only behaviour (file sharing, ACLs, short names); a Mac has none.
fn assert_private_folder(folder: &Path, user: &str) {
    let sddl = daemon::win::logon::sddl(folder).unwrap();
    let (head, aces) = sddl.split_at(sddl.find('(').expect("the DACL has entries"));
    let flags = &head[head.rfind("D:").expect("a DACL") + 2..];
    assert!(flags.contains('P'), "inheritance is still on: {sddl}");
    // SDDL spells the machine's built-in Administrator (RID 500) as `LA`, not as its SID.
    let is_user = |trustee: &str| trustee == user || (trustee == "LA" && user.ends_with("-500"));
    let mut user_has_full_control = false;
    for ace in aces.split(')').filter(|ace| !ace.is_empty()) {
        let parts: Vec<&str> = ace.trim_start_matches('(').split(';').collect();
        let &[kind, ace_flags, rights, _, _, trustee] = parts.as_slice() else {
            panic!("an ACE this test can't read: {ace}) in {sddl}");
        };
        assert_eq!(kind, "A", "only allow entries: {sddl}");
        assert!(
            !ace_flags.as_bytes().chunks(2).any(|flag| flag == b"ID"),
            "an inherited entry: {sddl}"
        );
        if is_user(trustee) {
            user_has_full_control |= ace_flags == "OICI" && rights == "FA";
        } else {
            let system_or_administrators = ["SY", "S-1-5-18", "BA", "S-1-5-32-544"];
            assert!(
                system_or_administrators.contains(&trustee),
                "{trustee} can reach the folder: {sddl}"
            );
        }
    }
    assert!(
        user_has_full_control,
        "{user} lacks (OI)(CI) full control: {sddl}"
    );
}

/// TypeScript counts the whoami and icacls calls (its `spawnSync` is a mock that never reads an ACL back). This checks their
/// effect on each session folder.
#[tokio::test]
#[cfg(windows)] // Windows-only behaviour (file sharing, ACLs, short names); a Mac has none.
async fn applies_a_private_acl_to_every_new_session_folder() {
    let host = Arc::new(FakeHost::default());
    let root = temp_root();
    let mut fakes = Vec::new();
    let mut sessions = Vec::new();
    for pid in [1, 2] {
        let (child, fake) = fake_child(pid);
        host.push_child(child);
        fakes.push(fake);
        let claude = session(&host, base(root.path()));
        claude.start().await.unwrap();
        sessions.push(claude);
    }
    let user = daemon::win::logon::current_user_sid().unwrap();
    for (_, args, _) in host.launches.lock().unwrap().iter() {
        let folder = PathBuf::from(arg_after(args, "--append-system-prompt-file"))
            .parent()
            .unwrap()
            .to_path_buf();
        assert_private_folder(&folder, &user);
    }
    sessions.iter().for_each(ProviderSession::close);
    fakes.iter().for_each(|fake| fake.exit_with(Some(0), None));
}

/// A folder locked down the way the session folders are, plus the extra grants a test wants. Not an elevated administrator,
/// so SYSTEM and Administrators entries have to be added by hand to stand in for the hosted runner's.
#[cfg(windows)] // Windows-only behaviour (file sharing, ACLs, short names); a Mac has none.
fn locked_down_folder(grants: &[&str]) -> (tempfile::TempDir, PathBuf, String) {
    let root = temp_root();
    let folder = root.path().join("session");
    std::fs::create_dir(&folder).unwrap();
    let user = daemon::win::logon::current_user_sid().unwrap();
    let icacls = |args: Vec<String>| {
        let out = daemon::spawn::command(daemon::cli::system32("icacls.exe"))
            .arg(&folder)
            .args(args)
            .output()
            .unwrap();
        assert!(
            out.status.success(),
            "{}",
            String::from_utf8_lossy(&out.stdout)
        );
    };
    icacls(vec![
        "/inheritance:r".into(),
        "/grant:r".into(),
        format!("*{user}:(OI)(CI)F"),
    ]);
    for grant in grants {
        icacls(vec!["/grant".into(), (*grant).into()]);
    }
    (root, folder, user)
}

#[test]
#[cfg(windows)] // Windows-only behaviour (file sharing, ACLs, short names); a Mac has none.
fn the_private_folder_check_tolerates_system_and_administrators_next_to_the_user() {
    let grants = ["*S-1-5-18:(OI)(CI)F", "*S-1-5-32-544:(OI)(CI)F"];
    let (_root, folder, user) = locked_down_folder(&grants);
    assert_private_folder(&folder, &user);
}

#[test]
#[should_panic(expected = "can reach the folder")]
#[cfg(windows)] // Windows-only behaviour (file sharing, ACLs, short names); a Mac has none.
fn the_private_folder_check_refuses_a_broad_group() {
    let (_root, folder, user) = locked_down_folder(&["*S-1-5-32-545:(OI)(CI)RX"]);
    assert_private_folder(&folder, &user);
}

// describe("ClaudeSession activity")

#[tokio::test]
async fn emits_no_activity_for_tool_loading_and_emits_a_plain_label_for_the_selected_tool() {
    let host = Arc::new(FakeHost::default());
    let root = temp_root();
    let (child, mut fake) = fake_child(4321);
    host.push_child(child);
    let claude = session(&host, base(root.path()));
    let mut events = claude.subscribe();
    claude.start().await.unwrap();
    let assistant = |id: &str, name: &str, input: Value| {
        json!({ "type": "assistant", "message": { "content": [{ "type": "tool_use", "id": id, "name": name, "input": input }] } }).to_string()
    };
    fake.print(&assistant(
        "search-1",
        "ToolSearch",
        json!({ "query": "select:mcp__tjommie__add_routine" }),
    ))
    .await;
    assert_eq!(drain(&mut events), vec![]);

    fake.print(&assistant(
        "routine-1",
        "mcp__tjommie__add_routine",
        json!({ "name": "Morning check" }),
    ))
    .await;
    assert_eq!(
        drain(&mut events),
        vec![ProviderEvent::Tool {
            id: "routine-1".into(),
            name: "Proposed a routine: Morning check".into(),
            summary: "Proposed a routine: Morning check".into(),
        }]
    );
    fake.exit_with(Some(0), None);
}

/// Live work, task 1: Claude Code's TodoWrite list becomes a plan, beside its activity line.
#[tokio::test]
async fn claude_todo_write_becomes_a_plan() {
    use daemon::providers::{PlanStep, StepStatus};
    let host = Arc::new(FakeHost::default());
    let root = temp_root();
    let (child, mut fake) = fake_child(4322);
    host.push_child(child);
    let claude = session(&host, base(root.path()));
    let mut events = claude.subscribe();
    claude.start().await.unwrap();
    let todos = json!({ "todos": [
        { "content": "Read the till code", "activeForm": "Reading the till code", "status": "completed" },
        { "content": "Fix the double print", "activeForm": "Fixing the double print", "status": "in_progress" },
        { "content": "Run the tests", "activeForm": "Running the tests", "status": "pending" }
    ] });
    fake.print(&json!({ "type": "assistant", "message": { "content": [{ "type": "tool_use", "id": "todo-1", "name": "TodoWrite", "input": todos }] } }).to_string())
        .await;
    let plan: Vec<Vec<PlanStep>> = drain(&mut events)
        .into_iter()
        .filter_map(|event| match event {
            ProviderEvent::Plan(steps) => Some(steps),
            _ => None,
        })
        .collect();
    assert_eq!(
        plan,
        [vec![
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
        ]]
    );
    fake.exit_with(Some(0), None);
}

/// Completion review: Claude Code keeps its TodoWrite list (its newer task tools off), so Live work sees its steps.
#[tokio::test]
async fn claude_sessions_keep_the_todo_list() {
    let host = Arc::new(FakeHost::default());
    let root = temp_root();
    let (child, fake) = fake_child(4323);
    host.push_child(child);
    let claude = session(&host, base(root.path()));
    claude.start().await.unwrap();
    let launches = host.launches.lock().unwrap();
    let (_, _, options) = launches.last().expect("launched");
    assert_eq!(
        options
            .env
            .get("CLAUDE_CODE_ENABLE_TASKS")
            .map(String::as_str),
        Some("false")
    );
    // Current models (Sonnet 5.5, Opus 5.5) list TodoWrite only with the to-do tools switched on too.
    assert_eq!(
        options
            .env
            .get("CLAUDE_CODE_ENABLE_TODO_TOOLS")
            .map(String::as_str),
        Some("1")
    );
    drop(launches);
    fake.exit_with(Some(0), None);
}

/// Completion review: each assistant message's tokens (uncached input plus output) as a running count for Live work.
#[tokio::test]
async fn claude_messages_report_running_tokens() {
    let host = Arc::new(FakeHost::default());
    let root = temp_root();
    let (child, mut fake) = fake_child(4324);
    host.push_child(child);
    let claude = session(&host, base(root.path()));
    let mut events = claude.subscribe();
    claude.start().await.unwrap();
    fake.print(
        &json!({ "type": "assistant", "message": { "id": "msg_1", "model": "claude-sonnet-5-5",
        "usage": { "input_tokens": 10, "cache_creation_input_tokens": 100, "cache_read_input_tokens": 500, "output_tokens": 20 },
        "content": [{ "type": "text", "text": "Looking." }] } })
        .to_string(),
    )
    .await;
    let running: Vec<ProviderEvent> = drain(&mut events)
        .into_iter()
        .filter(|event| matches!(event, ProviderEvent::TurnTokens { .. }))
        .collect();
    assert_eq!(
        running,
        [ProviderEvent::TurnTokens {
            message_id: "msg_1".into(),
            tokens: 130
        }]
    );
    fake.exit_with(Some(0), None);
}

// describe("ClaudeSession cost accounting")

fn usages(events: Vec<ProviderEvent>) -> Vec<Usage> {
    events
        .into_iter()
        .filter_map(|event| {
            if let ProviderEvent::Usage(usage) = event {
                Some(usage)
            } else {
                None
            }
        })
        .collect()
}

#[tokio::test]
async fn reports_only_new_cost() {
    struct Case {
        name: &'static str,
        resume_id: Option<&'static str>,
        resume_cost_usd: Option<f64>,
        total: f64,
        expected: Option<f64>,
        init_session_id: Option<&'static str>,
    }
    for case in [
        Case {
            name: "a fresh session",
            resume_id: None,
            resume_cost_usd: None,
            total: 0.0140522,
            expected: Some(0.0140522),
            init_session_id: None,
        },
        Case {
            name: "a fresh session with an unrelated baseline",
            resume_id: None,
            resume_cost_usd: Some(0.0169623),
            total: 0.0140522,
            expected: Some(0.0140522),
            init_session_id: None,
        },
        Case {
            name: "a resumed session with its saved baseline",
            resume_id: Some("saved"),
            resume_cost_usd: Some(0.0169623),
            total: 0.0198706,
            expected: Some(0.0029083),
            init_session_id: None,
        },
        // TypeScript's undefined and null baselines are both None here.
        Case {
            name: "a legacy resumed session",
            resume_id: Some("saved"),
            resume_cost_usd: None,
            total: 0.0198706,
            expected: None,
            init_session_id: None,
        },
        Case {
            name: "a replacement CLI session",
            resume_id: Some("saved"),
            resume_cost_usd: Some(0.0169623),
            total: 0.0140522,
            expected: Some(0.0140522),
            init_session_id: Some("replacement"),
        },
    ] {
        let host = Arc::new(FakeHost::default());
        let root = temp_root();
        let (child, mut fake) = fake_child(4321);
        host.push_child(child);
        let options = StartOptions {
            resume_id: case.resume_id.map(str::to_string),
            resume_cost_usd: case.resume_cost_usd,
            ..base(root.path())
        };
        let claude = session(&host, options);
        let mut events = claude.subscribe();
        claude.start().await.unwrap();
        let init = json!({ "type": "system", "subtype": "init", "session_id": case.init_session_id.or(case.resume_id).unwrap_or("fresh") }).to_string();

        fake.print(&init).await;
        fake.print(
            &json!({ "type": "result", "subtype": "success", "total_cost_usd": case.total })
                .to_string(),
        )
        .await;
        let first = usages(drain(&mut events));
        assert_eq!(first.len(), 1, "{}", case.name);
        match case.expected {
            None => assert_eq!(first[0].cost_usd, None, "{}", case.name),
            Some(expected) => assert!(
                (first[0].cost_usd.unwrap() - expected).abs() < 1e-10,
                "{}",
                case.name
            ),
        }
        assert_eq!(first[0].total_cost_usd, Some(case.total), "{}", case.name);

        fake.print(&init).await;
        fake.print(&json!({ "type": "result", "subtype": "success", "total_cost_usd": case.total + 0.003 }).to_string()).await;
        let second = usages(drain(&mut events));
        assert_eq!(second.len(), 1, "{}", case.name);
        assert!(
            (second[0].cost_usd.unwrap() - 0.003).abs() < 1e-10,
            "{}",
            case.name
        );
        assert_eq!(
            second[0].total_cost_usd,
            Some(case.total + 0.003),
            "{}",
            case.name
        );
        fake.exit_with(Some(0), None);
    }
}

// describe("ClaudeSession fallback kills")

#[tokio::test(start_paused = true)]
async fn cancels_the_delayed_close_kill_when_that_child_exits() {
    let host = Arc::new(FakeHost::default());
    let root = temp_root();
    let (child, fake) = fake_child(4321);
    host.push_child(child);
    let claude = session(&host, base(root.path()));
    claude.start().await.unwrap();
    claude.close();
    fake.exit_with(Some(0), None);
    tokio::time::sleep(Duration::from_millis(5000)).await;
    settle().await;
    assert_eq!(fake.kills(), 0);
}

/// The other half of the TypeScript test's timer count: close arms a 5-second tree kill.
#[tokio::test(start_paused = true)]
async fn kills_the_tree_when_the_child_outlives_close_by_five_seconds() {
    let host = Arc::new(FakeHost::default());
    let root = temp_root();
    let (child, fake) = fake_child(4321);
    host.push_child(child);
    let claude = session(&host, base(root.path()));
    claude.start().await.unwrap();
    claude.close();
    tokio::time::sleep(Duration::from_millis(5000)).await;
    settle().await;
    assert_eq!(fake.kills(), 1);
    fake.exit_with(Some(1), None);
}

#[tokio::test(start_paused = true)]
async fn cancels_the_delayed_interrupt_kill_when_that_child_exits() {
    let host = Arc::new(FakeHost::default());
    let root = temp_root();
    let (child, mut fake) = fake_child(4321);
    host.push_child(child);
    let claude = session(&host, base(root.path()));
    claude.start().await.unwrap();
    fake.print(
        &json!({ "type": "system", "subtype": "init", "session_id": "session" }).to_string(),
    )
    .await;
    claude.interrupt().await.unwrap();
    fake.exit_with(Some(0), None);
    tokio::time::sleep(Duration::from_millis(10_000)).await;
    settle().await;
    assert_eq!(fake.kills(), 0);
}

/// The other half of the TypeScript test's timer count: an interrupt arms a 10-second tree kill.
#[tokio::test(start_paused = true)]
async fn kills_the_tree_when_an_interrupted_turn_outlives_its_grace_period() {
    let host = Arc::new(FakeHost::default());
    let root = temp_root();
    let (child, mut fake) = fake_child(4321);
    host.push_child(child);
    let claude = session(&host, base(root.path()));
    let mut events = claude.subscribe();
    claude.start().await.unwrap();
    fake.print(
        &json!({ "type": "system", "subtype": "init", "session_id": "session" }).to_string(),
    )
    .await;
    claude.interrupt().await.unwrap();
    tokio::time::sleep(Duration::from_millis(9999)).await;
    settle().await;
    assert_eq!(fake.kills(), 0);
    tokio::time::sleep(Duration::from_millis(1)).await;
    settle().await;
    assert_eq!(fake.kills(), 1);
    fake.exit_with(Some(1), None); // the killed CLI's exit is intentional
    assert_eq!(
        drain(&mut events).last(),
        Some(&ProviderEvent::Exit {
            error: None,
            completed_turn: None
        })
    );
}

// describe("ClaudeSession lifecycle")

#[tokio::test]
async fn stores_instructions_and_mcp_config_in_private_files_and_removes_them_when_closing() {
    let host = Arc::new(FakeHost::default());
    let root = temp_root();
    let (child, fake) = fake_child(4321);
    host.push_launch(move |args| {
        let prompt_file = PathBuf::from(arg_after(args, "--append-system-prompt-file"));
        let owner = read_json(&prompt_file.parent().unwrap().join("owner.json"));
        assert_eq!(owner, json!({ "version": 1, "ownerPid": std::process::id(), "phase": "starting", "childPid": null }));
        child
    });
    let instructions = "Say \"hi\" & 'bye'\n100% ^caret <tag> | pipe";
    let options = StartOptions {
        instructions: instructions.into(),
        mcp_servers: vec![McpServer::Http {
            name: "test".into(),
            url: "http://127.0.0.1:1/mcp".into(),
            headers: BTreeMap::from([("Authorization".into(), "Bearer test-only-value".into())]),
            auto_allow: true,
        }],
        ..base(root.path())
    };
    let claude = session(&host, options);
    claude.start().await.unwrap();
    let (_, args, _) = host.last_launch();
    let prompt_file = PathBuf::from(arg_after(&args, "--append-system-prompt-file"));
    let mcp_file = PathBuf::from(arg_after(&args, "--mcp-config"));
    assert_eq!(std::fs::read_to_string(&prompt_file).unwrap(), instructions);
    assert_eq!(
        read_json(&mcp_file)["mcpServers"]["test"]["headers"],
        json!({ "Authorization": "Bearer test-only-value" })
    );
    assert!(!args.join(" ").contains(instructions));
    assert!(!args.join(" ").contains("test-only-value"));
    assert_eq!(
        read_json(&prompt_file.parent().unwrap().join("owner.json")),
        json!({ "version": 1, "ownerPid": std::process::id(), "phase": "started", "childPid": fake.pid })
    );
    claude.close();
    assert!(!prompt_file.exists());
    assert!(!mcp_file.exists());
    fake.exit_with(Some(0), None);
}

#[tokio::test]
async fn keeps_managing_a_live_child_if_recording_its_pid_fails() {
    let host = Arc::new(FakeHost::default());
    let root = temp_root();
    let (child, fake) = fake_child(4321);
    let folder = Arc::new(std::sync::Mutex::new(PathBuf::new()));
    host.push_launch({
        let folder = Arc::clone(&folder);
        move |args| {
            let path = PathBuf::from(arg_after(args, "--append-system-prompt-file"))
                .parent()
                .unwrap()
                .to_path_buf();
            std::fs::create_dir(path.join("owner.json.tmp")).unwrap();
            *folder.lock().unwrap() = path;
            child
        }
    });
    let claude = session(&host, base(root.path()));
    // TypeScript also checks the error is logged once; this logs to stderr.
    assert_eq!(claude.start().await, Ok(()));
    assert_eq!(claude.pid(), Some(fake.pid));
    let folder = folder.lock().unwrap().clone();
    let owner = read_json(&folder.join("owner.json"));
    assert_eq!(
        (owner["phase"].clone(), owner["childPid"].clone()),
        (json!("starting"), Value::Null)
    );
    claude.close();
    fake.exit_with(Some(0), None);
    assert!(!folder.exists());
}

#[tokio::test]
async fn does_not_write_after_close_and_reports_the_intentional_exit_quietly() {
    let host = Arc::new(FakeHost::default());
    let root = temp_root();
    let (child, mut fake) = fake_child(4321);
    host.push_child(child);
    let claude = session(&host, base(root.path()));
    let mut events = claude.subscribe();
    claude.start().await.unwrap();
    claude.close();
    assert_eq!(claude.send("too late").await, Ok(()));
    settle().await;
    assert_eq!(
        fake.read_line().await,
        "",
        "stdin ended with nothing written"
    );
    assert_eq!(claude.steer("too late").await, Ok(false));

    fake.exit_with(None, Some("SIGTERM"));
    assert_eq!(
        drain(&mut events),
        vec![ProviderEvent::Exit {
            error: None,
            completed_turn: None
        }]
    );
}

#[tokio::test(start_paused = true)]
async fn can_interrupt_immediately_after_send_before_claude_emits_init() {
    let host = Arc::new(FakeHost::default());
    let root = temp_root();
    let (child, mut fake) = fake_child(4321);
    host.push_child(child);
    let claude = session(&host, base(root.path()));
    claude.start().await.unwrap();
    claude.send("start").await.unwrap();
    claude.interrupt().await.unwrap();
    settle().await;

    assert!(fake.read_line().await.contains(r#""content":"start""#));
    assert!(fake.read_line().await.contains(r#""subtype":"interrupt""#));
    fake.exit_with(Some(0), None);
    tokio::time::sleep(Duration::from_millis(10_000)).await;
    settle().await;
    assert_eq!(fake.kills(), 0);
}

#[tokio::test]
async fn reports_the_signal_when_an_unexpected_exit_has_no_code() {
    let host = Arc::new(FakeHost::default());
    let root = temp_root();
    let (child, fake) = fake_child(4321);
    host.push_child(child);
    let claude = session(&host, base(root.path()));
    let mut events = claude.subscribe();
    claude.start().await.unwrap();
    fake.exit_with(None, Some("SIGTERM"));
    assert_eq!(
        drain(&mut events),
        vec![ProviderEvent::Exit {
            error: Some("Claude exited with signal SIGTERM".into()),
            completed_turn: None
        }]
    );
}

// describe("Claude API accounts")

#[test]
fn passes_only_the_positive_remaining_local_allowance_as_a_provider_estimate_threshold() {
    let root = temp_root();
    let args = claude_args(
        &StartOptions {
            max_budget_usd: Some(0.25),
            ..base(root.path())
        },
        &files(),
    )
    .unwrap();
    assert!(args.contains(&"--max-budget-usd".to_string()));
    assert!(args.contains(&"0.25".to_string()));
    for value in [0.0, -1.0, f64::NAN, f64::INFINITY] {
        let error = claude_args(
            &StartOptions {
                max_budget_usd: Some(value),
                ..base(root.path())
            },
            &files(),
        )
        .unwrap_err();
        assert!(error.message().contains("remaining"), "{value}");
    }
}

#[tokio::test]
async fn keeps_api_authentication_out_of_argv_and_redacts_provider_errors_while_deduplicating_results()
 {
    let host = Arc::new(FakeHost::default());
    let root = temp_root();
    let (child, mut fake) = fake_child(4321);
    host.push_child(child);
    let options = StartOptions {
        api_key: Some(ApiKey("synthetic-private-key".into())),
        max_budget_usd: Some(1.0),
        ..base(root.path())
    };
    let claude = session(&host, options);
    let mut events = claude.subscribe();
    claude.start().await.unwrap();
    let (_, args, launch) = host.last_launch();
    assert!(!args.join(" ").contains("synthetic-private-key"));
    assert_eq!(
        launch.claude_api_key,
        Some(ApiKey("synthetic-private-key".into()))
    );

    let result = json!({ "type": "result", "uuid": "result-one", "subtype": "success", "total_cost_usd": 0.1 }).to_string();
    fake.print(&result).await;
    fake.print(&result).await;
    let mut seen = drain(&mut events);
    assert_eq!(
        seen.iter()
            .filter(|event| matches!(event, ProviderEvent::Usage(_)))
            .count(),
        1
    );

    fake.stderr
        .write_all(b"Rejected synthetic-private-key")
        .await
        .unwrap();
    settle().await;
    fake.exit_with(Some(1), None);
    seen.extend(drain(&mut events));
    assert!(!format!("{seen:?}").contains("synthetic-private-key"));
    assert_eq!(
        seen.last(),
        Some(&ProviderEvent::Exit {
            error: Some("Rejected [redacted]".into()),
            completed_turn: None
        })
    );
    claude.close();
}

// Worker boundaries (T3.4; covered in TypeScript by the runner and worker real tests).

const UNCONFIRMED: &str =
    "The isolated provider could not confirm process-tree exit. Its account stays reserved.";

#[tokio::test]
async fn grants_the_session_project_and_extra_folders_before_launching() {
    let host = Arc::new(FakeHost::default());
    let root = temp_root();
    let (child, fake) = fake_child(4321);
    host.push_child(child);
    let claude = session(
        &host,
        StartOptions {
            extra_dirs: vec![r"C:\home".into()],
            ..base(root.path())
        },
    );
    claude.start().await.unwrap();
    let (_, args, _) = host.last_launch();
    let folder = PathBuf::from(arg_after(&args, "--append-system-prompt-file"))
        .parent()
        .unwrap()
        .to_path_buf();
    assert_eq!(
        *host.grants.lock().unwrap(),
        vec![vec![
            folder,
            root.path().to_path_buf(),
            PathBuf::from(r"C:\home")
        ]]
    );
    claude.close();
    fake.exit_with(Some(0), None);
}

#[tokio::test]
async fn holds_a_worker_childs_exit_until_its_tree_has_gone() {
    let host = Arc::new(FakeHost::default());
    let root = temp_root();
    let (mut child, fake) = fake_child(4321);
    let (proof, settle_proof) = providers_fakes::retirement();
    child.retirement = Some(proof);
    host.push_child(child);
    let claude = session(&host, base(root.path()));
    let mut events = claude.subscribe();
    claude.start().await.unwrap();
    let exited = tokio::spawn(claude.wait_for_exit());
    fake.exit_with(Some(0), None);
    settle().await;
    assert_eq!(drain(&mut events), vec![]);
    assert!(!exited.is_finished());
    settle_proof.send(Ok(())).unwrap();
    assert_eq!(exited.await.unwrap(), Ok(()));
    assert_eq!(
        drain(&mut events),
        vec![ProviderEvent::Exit {
            error: None,
            completed_turn: None
        }]
    );
}

#[tokio::test]
async fn reports_an_unconfirmed_tree_as_a_failed_turn_and_keeps_waiting_callers_informed() {
    let host = Arc::new(FakeHost::default());
    let root = temp_root();
    let (mut child, fake) = fake_child(4321);
    let (proof, settle_proof) = providers_fakes::retirement();
    child.retirement = Some(proof);
    host.push_child(child);
    let claude = session(&host, base(root.path()));
    let mut events = claude.subscribe();
    claude.start().await.unwrap();
    fake.exit_with(Some(1), None);
    settle_proof
        .send(Err("the job could not be closed".into()))
        .unwrap();
    let exited = claude.wait_for_exit().await;
    assert!(
        exited
            .unwrap_err()
            .message()
            .contains("could not confirm process-tree termination")
    );
    assert_eq!(
        drain(&mut events),
        vec![ProviderEvent::TurnDone(daemon::providers::TurnResult {
            ok: false,
            error: Some(UNCONFIRMED.into())
        })]
    );
    assert_eq!(
        claude.steer("too late").await,
        Ok(false),
        "the session is closing"
    );
}

/// The session turns each main-thread call's usage into a memory reading, with its model's window.
#[tokio::test]
async fn claude_session_reports_context_with_its_window() {
    let host = Arc::new(FakeHost::default());
    let root = temp_root();
    let (child, mut fake) = fake_child(4321);
    host.push_child(child);
    let claude = session(&host, base(root.path()));
    let mut events = claude.subscribe();
    claude.start().await.unwrap();
    fake.print(&json!({ "type": "system", "subtype": "init", "session_id": "s" }).to_string())
        .await;
    fake.print(&json!({ "type": "assistant", "parent_tool_use_id": null, "session_id": "s", "message": {
        "model": "claude-opus-5-5", "role": "assistant", "content": [{ "type": "text", "text": "Hi" }],
        "usage": { "input_tokens": 1000, "cache_creation_input_tokens": 2000, "cache_read_input_tokens": 39000 } } })
    .to_string())
    .await;
    let contexts: Vec<ProviderEvent> = drain(&mut events)
        .into_iter()
        .filter(|event| matches!(event, ProviderEvent::Context { .. }))
        .collect();
    assert_eq!(
        contexts,
        [ProviderEvent::Context {
            used: 42_000,
            window: Some(1_000_000)
        }]
    );
    fake.exit_with(Some(0), None);
}
