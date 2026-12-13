//! A real test and `#[ignore]` by default, so CI never runs it: the whole daemon in process on a data root you keep and a
//! temporary project folder, with the real `claude` CLI (no provider fixtures), answering over the real WebSocket. It
//! proves two things a fixture cannot: a first turn gets a real reply, and Stop leaves nothing running.
//!
//! The daemon gives its Claude account its own config folder (`<data root>/accounts/claude-main`) and never uses the
//! machine's own `claude` login, so this test needs a data root of its own that is signed in once. On a Mac the login is
//! kept in the Keychain under that folder's path, so the same path must be used every time: that is why the root is a
//! folder you name, not a temporary one. The test deletes nothing in it. Each run adds one bot there, and leaves it.
//!
//! One time (the path is only an example; any absolute folder works):
//!
//!     export TJOMMIE_A8_HOME="$HOME/.tjommie-a8-test"
//!     cargo test -p daemon --test real_claude_turn -- --ignored --nocapture
//!
//! The first run stops at once and prints the sign-in command for that root's account folder: the exact environment the
//! daemon gives `claude`, then `claude auth login --claudeai`, the command Tjommie's own sign-in runs. Run it, sign in
//! in the browser, and the test then finds the account signed in.
//!
//! Every run after that, with `TJOMMIE_A8_HOME` still set to the same folder:
//!
//!     cargo test -p daemon --test real_claude_turn -- --ignored --nocapture
//!
//! A run sends two short prompts, so it uses a little of that account's quota:
//!
//! 1. One tiny prompt gets a non-empty reply, and the turn ends.
//! 2. A second turn runs `sleep 60` through Bash (the bot is on `full` autonomy, so nothing waits for an approval).
//!    Once the `sleep` is running, `chat.stop` is sent, as the app's Stop button does. Then, within 10 s, none of the
//!    processes that turn started is left: not `claude`, not the shell, not `sleep 60`. That check reads `ps`, so it runs
//!    on Mac and Linux; on Windows the test prints a note and skips it.

mod common;

use std::collections::BTreeMap;
use std::net::{IpAddr, Ipv4Addr};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use common::{Client, TempRoot, connect};
use daemon::paths::data_paths;
use daemon::startup::{Auth, Launch, Mode, start_in};
use serde_json::{Value, json};

/// A real turn can be slow: the CLI starts, thinks and answers.
const TURN_TIMEOUT: Duration = Duration::from_secs(180);
/// The folder that holds the kept data root; see the header.
const HOME_VAR: &str = "TJOMMIE_A8_HOME";
/// How long the processes of a stopped turn get to go.
#[cfg(unix)]
const GONE_WITHIN: Duration = Duration::from_secs(10);

/// Sends a request and returns its `res` frame, keeping events that arrive first. `Client::call` gives up after 20 s
/// without a frame, which a real CLI's Stop can exceed.
async fn request(client: &mut Client, id: i64, method: &str, params: Value) -> Value {
    client
        .send(json!({ "type": "req", "id": id, "method": method, "params": params }))
        .await;
    let deadline = Instant::now() + Duration::from_secs(60);
    while Instant::now() < deadline {
        let Some(frame) = next_frame(client).await else {
            continue;
        };
        if frame["type"] == "res" && frame["id"] == id {
            assert_eq!(frame["ok"], true, "{method}: {frame}");
            return frame["result"].clone();
        }
    }
    panic!("{method} got no response in 60 s");
}

/// `text` as one shell word, so a path with a space or a quote can be pasted.
fn shell_word(text: &str) -> String {
    format!("'{}'", text.replace('\'', "'\\''"))
}

/// The one-time sign-in for the account folder, with the environment `Setup::account_env` gives `claude` (the config
/// folder, and the Anthropic profile folder inside it) and the command `remote_sign_in.rs` runs.
fn sign_in_command(account_folder: &Path) -> String {
    let folder = account_folder.to_string_lossy();
    let profile = account_folder.join("anthropic-profile");
    format!(
        "CLAUDE_CONFIG_DIR={} ANTHROPIC_CONFIG_DIR={} claude auth login --claudeai",
        shell_word(&folder),
        shell_word(&profile.to_string_lossy())
    )
}

/// The next frame within a second, with events kept in `client.events`. Panics if the socket closed.
async fn next_frame(client: &mut Client) -> Option<Value> {
    let started = Instant::now();
    match client.try_next(Duration::from_secs(1)).await {
        Some(frame) => {
            if frame["type"] == "event" {
                client.events.push(frame.clone());
            }
            Some(frame)
        }
        None if started.elapsed() < Duration::from_millis(200) => {
            panic!("the daemon closed the socket")
        }
        None => None,
    }
}

fn error_text(events: &[Value]) -> Option<String> {
    events
        .iter()
        .filter(|event| event["event"] == "message.added" && event["data"]["kind"] == "error")
        .find_map(|event| event["data"]["body"].as_str().map(str::to_owned))
}

/// The bot worked and is idle again: the turn is over.
fn turn_over(events: &[Value], bot_id: &str) -> bool {
    let states: Vec<&str> = events
        .iter()
        .filter(|event| event["event"] == "bot.updated" && event["data"]["id"] == bot_id)
        .filter_map(|event| event["data"]["state"].as_str())
        .collect();
    states
        .iter()
        .position(|state| *state != "idle")
        .is_some_and(|worked| states[worked..].contains(&"idle"))
}

/// Reads frames until `done` is true of the events kept, or `limit` passes.
async fn until(client: &mut Client, what: &str, limit: Duration, done: impl Fn(&[Value]) -> bool) {
    let deadline = Instant::now() + limit;
    while !done(&client.events) {
        assert!(Instant::now() < deadline, "never saw {what} in {limit:?}");
        next_frame(client).await;
    }
}

/// Every text the bot wrote this turn, the latest body of each message.
fn reply_texts(events: &[Value], bot_id: &str) -> Vec<String> {
    let mut texts: BTreeMap<String, String> = BTreeMap::new();
    for event in events {
        let data = &event["data"];
        let is_message = event["event"] == "message.added" || event["event"] == "message.updated";
        if is_message && data["author"] == bot_id && data["kind"] == "text" {
            texts.insert(
                data["id"].to_string(),
                data["body"].as_str().unwrap_or_default().to_owned(),
            );
        }
    }
    texts.into_values().collect()
}

/// One process of `ps`.
#[cfg(unix)]
struct Proc {
    ppid: u32,
    live: bool,
    command: String,
}

/// Every process now, by PID. `ps -axo` works the same on macOS and Linux.
#[cfg(unix)]
async fn processes() -> BTreeMap<u32, Proc> {
    let mut command = daemon::spawn::command("ps");
    command.args(["-axo", "pid=,ppid=,stat=,command="]);
    let output = tokio::process::Command::from(std::process::Command::from(command))
        .output()
        .await
        .expect("ps runs");
    String::from_utf8_lossy(&output.stdout)
        .lines()
        .filter_map(|line| {
            let mut parts = line.split_whitespace();
            let (pid, ppid, stat) = (parts.next()?, parts.next()?, parts.next()?);
            let command = parts.collect::<Vec<_>>().join(" ");
            Some((
                pid.parse().ok()?,
                Proc {
                    ppid: ppid.parse().ok()?,
                    live: !stat.starts_with('Z'),
                    command,
                },
            ))
        })
        .collect()
}

/// The processes below this one (the daemon runs in it), at any depth.
#[cfg(unix)]
fn descendants(all: &BTreeMap<u32, Proc>) -> BTreeMap<u32, String> {
    let mut found: BTreeMap<u32, String> = BTreeMap::new();
    let mut parents = vec![std::process::id()];
    while let Some(parent) = parents.pop() {
        for (pid, process) in all {
            if process.ppid == parent && process.live && !found.contains_key(pid) {
                found.insert(*pid, process.command.clone());
                parents.push(*pid);
            }
        }
    }
    found
}

#[tokio::test]
#[ignore = "real test: runs the real claude CLI; cargo test -p daemon --test real_claude_turn -- --ignored --nocapture"]
async fn a_real_claude_turn_replies_and_stop_leaves_no_process() {
    // The kept data root. Before the daemon starts, so nothing is made on a run that can't work.
    let home = std::env::var_os(HOME_VAR).map(PathBuf::from).unwrap_or_else(|| {
        panic!(
            "{HOME_VAR} is not set. Name a folder for this test's own data root, for example \
             export {HOME_VAR}=\"$HOME/.tjommie-a8-test\" and run the test again. See the header of this file."
        )
    });
    assert!(
        home.is_absolute(),
        "{HOME_VAR} must be an absolute path: {home:?}"
    );
    std::fs::create_dir_all(&home).expect("the data root can be made");
    // The daemon's Claude account folder, and with it the Keychain item on a Mac, is named by this path: resolve links
    // (macOS reaches /var and /tmp through them) so every run, and the sign-in command, use the same one.
    #[cfg(unix)]
    let root = std::fs::canonicalize(&home).expect("the data root resolves");
    #[cfg(not(unix))]
    let root = home;
    let project = TempRoot::new();
    let launch = Launch {
        mode: Mode::Development,
        port: 0,
        lan_port: 0,
        lan_bind: IpAddr::V4(Ipv4Addr::LOCALHOST),
        skip_account_check: false,
        // The Codex data ACL pass would change the real Codex sandbox folder, which this test has no business with.
        skip_folder_protection: true,
        accounts_dir: None,
    };
    let daemon = start_in(&launch, &Auth::Development, root.clone())
        .await
        .expect("the daemon starts on a temporary data root");
    let token = std::fs::read_to_string(data_paths(&root).unwrap().token).unwrap();
    let mut client = connect(daemon.port()).await;
    client.hello(token.trim()).await;
    let mut next_id = 0;
    let mut call = |method: &'static str, params: Value| {
        next_id += 1;
        (next_id, method, params)
    };

    // `claude` must be installed and signed in, or the turn would fail in a confusing way.
    let (id, method, params) = call("setup.status", json!({}));
    let setup = request(&mut client, id, method, params).await;
    let claude = setup
        .as_array()
        .unwrap()
        .iter()
        .find(|entry| entry["provider"] == "claude")
        .cloned()
        .expect("setup.status reports Claude");
    assert_eq!(
        claude["installed"], true,
        "`claude` was not found on PATH or in its usual install folders. Install Claude Code and try again: {claude}"
    );
    assert_eq!(
        claude["signedIn"],
        true,
        "The test's Claude account is not signed in. The daemon uses its own account folder, not your `claude` login, so \
         sign in once with this command (it opens your browser), then run the test again:\n\n    {}\n\nstatus: {claude}",
        sign_in_command(&data_paths(&root).unwrap().accounts.join("claude-main"))
    );

    // Bot names are unique and the data root is kept between runs, so each run names its bot afresh.
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_secs();
    let (id, method, params) = call(
        "bots.create",
        json!({ "name": format!("Real claude test {stamp}"), "color": "blue", "shape": "circle", "provider": "claude", "model": "sonnet",
            "instructions": "You are a test bot. Be brief and do exactly what you are asked.",
            "autonomy": "full", "browser": false, "projectFolder": project.0 }),
    );
    let bot = request(&mut client, id, method, params).await;
    assert_eq!(bot["state"], "idle", "{bot}");
    let bot_id = bot["id"].as_str().unwrap().to_owned();

    // Turn 1: a tiny prompt gets a real reply.
    client.events.clear();
    let (id, method, params) = call(
        "chat.send",
        json!({ "botId": bot_id, "text": "Reply with the single word: ok" }),
    );
    request(&mut client, id, method, params).await;
    until(
        &mut client,
        "the first turn to end",
        TURN_TIMEOUT,
        |events| turn_over(events, &bot_id) || error_text(events).is_some(),
    )
    .await;
    if let Some(error) = error_text(&client.events) {
        panic!("the first turn failed: {error}");
    }
    let replies = reply_texts(&client.events, &bot_id);
    println!("first reply: {replies:?}");
    assert!(
        replies.iter().any(|text| !text.trim().is_empty()),
        "no reply arrived: {replies:?}"
    );

    // Turn 2: keep the CLI busy in a tool, then Stop.
    client.events.clear();
    let (id, method, params) = call(
        "chat.send",
        json!({ "botId": bot_id,
            "text": "Use the Bash tool to run exactly this command and wait for it: sleep 60" }),
    );
    request(&mut client, id, method, params).await;

    // The processes of this turn, by PID, as seen while it ran.
    #[cfg(unix)]
    let mut seen: BTreeMap<u32, String> = BTreeMap::new();
    let deadline = Instant::now() + TURN_TIMEOUT;
    loop {
        assert!(Instant::now() < deadline, "the sleep never started");
        assert!(
            !turn_over(&client.events, &bot_id),
            "the turn ended before the sleep started: {:?} {:?}",
            error_text(&client.events),
            reply_texts(&client.events, &bot_id)
        );
        next_frame(&mut client).await;
        #[cfg(unix)]
        {
            seen.extend(descendants(&processes().await));
            if seen.values().any(|command| command.contains("sleep 60")) {
                break;
            }
        }
        #[cfg(not(unix))]
        {
            let tool_running = client.events.iter().any(|event| {
                event["event"]
                    .as_str()
                    .is_some_and(|name| name.starts_with("message."))
                    && event["data"]["kind"] == "activity"
            });
            if tool_running {
                // No process list here: give the tool a moment to start.
                tokio::time::sleep(Duration::from_secs(3)).await;
                break;
            }
        }
    }
    #[cfg(unix)]
    println!("running before Stop: {seen:?}");

    let (id, method, params) = call("chat.stop", json!({ "botId": bot_id }));
    request(&mut client, id, method, params).await;
    until(
        &mut client,
        "the stopped turn to end",
        Duration::from_secs(60),
        |events| turn_over(events, &bot_id),
    )
    .await;

    #[cfg(unix)]
    {
        let stopped = Instant::now();
        loop {
            let all = processes().await;
            let left: Vec<String> = all
                .iter()
                .filter(|(pid, process)| {
                    // The same PID with the same command: the process of this turn, not a reused PID.
                    process.live && seen.get(*pid) == Some(&process.command)
                })
                .map(|(pid, process)| format!("{pid} {}", process.command))
                .chain(
                    descendants(&all)
                        .into_iter()
                        .filter(|(_, command)| command.contains("sleep 60"))
                        .map(|(pid, command)| format!("{pid} {command}")),
                )
                .collect();
            if left.is_empty() {
                println!(
                    "no process of the stopped turn is left, after {:?}",
                    stopped.elapsed()
                );
                break;
            }
            assert!(
                stopped.elapsed() < GONE_WITHIN,
                "still running {GONE_WITHIN:?} after Stop: {left:?}"
            );
            tokio::time::sleep(Duration::from_millis(250)).await;
        }
    }
    #[cfg(not(unix))]
    println!("note: the process check needs `ps`, so it is skipped on Windows; the turn did stop");

    client.close().await;
    daemon.close().await;
}
