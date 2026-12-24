//! "Use this Mac's Claude account": the daemon signs a new Claude subscription in on this computer while another device
//! opens the page and sends the pasted code back. And every `claude` launch for a subscription account keeps to that
//! account's own folder. `Claude` stands in for Claude Code: no real CLI runs, and every account here is invented.

mod common;

use std::collections::HashMap;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, Weak};
use std::time::Duration;

use common::{Client, MemoryKeys, NoFetch, TempRoot, connect, launch, test_context_with};
use daemon::account_runtime::AccountSelection;
use daemon::accounts_store::{StoredAccount, get_account, list_accounts};
use daemon::bots::get_stored_bot;
use daemon::cli::{
    BoxFuture, ChildExit, CliChild, CliCommand, CliExit, CliHost, CliOutput, Env, KillTree,
    LaunchOptions, WorkerTermination,
};
use daemon::context::{Context, handlers};
use daemon::protect::FolderProtection;
use daemon::providers::ProviderError;
use daemon::providers::codex_rpc::{CodexServer, JsonRpcLines};
use daemon::server::{Handlers, Principal, RequestContext, RpcError, Server, ServerOptions};
use daemon::setup::{Account, Setup};
use daemon::win::acl::{ProtectedAccount, ProtectedPaths, Protection};
use futures_util::FutureExt;
use protocol::ErrorCode;
use protocol::accounts::claude_sign_in_state;
use protocol::model::Provider;
use serde_json::{Value, json};
use tokio::io::{AsyncReadExt, AsyncWriteExt, DuplexStream, duplex};
use tokio_util::sync::CancellationToken;

const START: &str = "accounts.startRemoteClaudeSignIn";
const COMPLETE: &str = "accounts.completeRemoteClaudeSignIn";
const CANCEL: &str = "accounts.cancelRemoteClaudeSignIn";

/// The file that marks a folder as a sign-in no account owns yet.
const MARKER: &str = ".tjommie-pending";
const EMAIL: &str = "alex@example.test";
const STATE: &str = "synthetic-state_0123456789abcdefghijklmnopq";
const CHALLENGE: &str = "synthetic-challenge_0123456789abcdefghijklm";
const CODE: &str = "synthetic-code-0123456789";
const CREDENTIALS: &str = r#"{"claudeAiOauth":{"accessToken":"synthetic-access-token"}}"#;

const ACCEPTED: &str = "Login successful.\n";
const NOT_ACCEPTED_OUTPUT: &str = "Couldn't log in: That code wasn't accepted. It may be incomplete, expired, already used, or from an earlier sign-in attempt. Sign in again to get a new code.\n";
const SIGNED_OUT_OUTPUT: &str = "Successfully logged out from your Anthropic account.\n";
const UNCONFIRMED_OUTPUT: &str =
    "Logged out on this computer, but Anthropic didn't confirm the login was revoked.\n";

// The messages are part of the contract with the client.
const NOT_WHOLE: &str = "That doesn't look like the whole sign-in code. Copy all of it from the browser page, then paste it again.";
const OTHER_SIGN_IN: &str = "That code is from a different sign-in. Use the code from the page Tjommie just opened, then paste it again.";
const BAD_NAME: &str = "Choose an account name of 1 to 60 characters";
const REFUSED: &str = "Claude didn't accept that code. Start the sign-in again to get a new one.";
const DID_NOT_FINISH: &str =
    "Claude sign-in didn't finish on your PC. Try again, or sign in on the PC instead.";
const NO_LINK: &str = "Claude Code on your PC didn't give a sign-in link Tjommie recognises. Update Claude Code, or sign in on the PC instead.";
const ALREADY_OPEN: &str =
    "Another Claude sign-in for your PC is already open. Finish or cancel it, then try again.";
const CHECKING: &str = "Tjommie is already checking that code. Wait a moment.";
const ENDED: &str = "That sign-in has ended or timed out. Start it again.";
const NO_EMAIL: &str = "Claude didn't say which account that was, so Tjommie didn't add it. Sign in on the PC instead.";
const CANNOT_COMPARE: &str =
    "Tjommie couldn't check the other Claude accounts on your PC, so nothing was added. Try again.";
const NOT_INSTALLED: &str =
    "Claude Code isn't installed on your PC. Install it there, then try again.";
const STILL_RUNNING: &str = "Tjommie couldn't close the sign-in on your PC. Try cancelling again.";
const STUCK: &str = "Tjommie couldn't close an earlier Claude sign-in on your PC. Restart Tjommie there, then try again.";
const TOO_SLOW: &str =
    "Claude took too long to finish signing in on your PC. Start the sign-in again.";

/// What the daemon would inherit from a PC where Claude Code has settings of its own, in odd capitals.
const INHERITED: [(&str, &str); 6] = [
    ("Anthropic_Config_Dir", r"C:\shared\anthropic"),
    ("anthropic_profile", "shared-profile"),
    ("Claude_SecureStorage_Config_Dir", r"C:\shared\credentials"),
    ("force_hyperlink", "1"),
    ("Browser", r"C:\shared\browser.exe"),
    ("claude_code_full_sign_in_link", "0"),
];

fn link() -> String {
    format!(
        "https://claude.com/cai/oauth/authorize?code=true&client_id=00000000-1111-2222-3333-444444abcdef&response_type=code&redirect_uri=https%3A%2F%2Fplatform.claude.com%2Foauth%2Fcode%2Fcallback&scope=user%3Aprofile+user%3Ainference&code_challenge={CHALLENGE}&code_challenge_method=S256&state={STATE}"
    )
}

/// What `claude auth login --claudeai` 2.1.335 writes to a pipe before it waits for a code.
fn printed(link: &str) -> String {
    format!(
        "Opening browser to sign in\u{2026}\nIf the browser didn't open, visit:\n{link}\nPaste code here if prompted > "
    )
}

fn pasted() -> String {
    format!("{CODE}#{STATE}")
}

fn completion(attempt: &str) -> Value {
    json!({ "attemptId": attempt, "code": pasted(), "label": "Studio Mac" })
}

fn text(path: &Path) -> String {
    path.to_string_lossy().into_owned()
}

fn output(code: Option<i32>, stdout: &str, stderr: &str) -> CliOutput {
    CliOutput {
        code,
        stdout: stdout.into(),
        stderr: stderr.into(),
    }
}

/// `claude auth status --json` for a claude.ai login.
fn signed_in_to(email: Value, organisation: &str) -> CliOutput {
    let status = json!({ "loggedIn": true, "authMethod": "claude.ai", "apiProvider": "firstParty", "email": email,
        "orgId": organisation, "orgName": "Synthetic", "subscriptionType": "max" });
    output(Some(0), &status.to_string(), "")
}

fn signed_in(email: &str) -> CliOutput {
    signed_in_to(json!(email), "organisation-1")
}

fn signed_out() -> CliOutput {
    output(
        Some(1),
        r#"{"loggedIn":false,"authMethod":"none","apiProvider":"firstParty"}"#,
        "",
    )
}

fn spellings<'a>(env: &'a Env, name: &str) -> Vec<(&'a str, &'a str)> {
    env.iter()
        .filter(|(key, _)| key.eq_ignore_ascii_case(name))
        .map(|(key, value)| (key.as_str(), value.as_str()))
        .collect()
}

/// The environment of a `claude` launch for a subscription account: whatever it signs in or out of is in that account's
/// own folder.
#[track_caller]
fn keeps_to(env: &Env, folder: &Path) {
    assert_eq!(
        spellings(env, "CLAUDE_CONFIG_DIR"),
        [("CLAUDE_CONFIG_DIR", text(folder).as_str())]
    );
    assert_eq!(
        spellings(env, "ANTHROPIC_CONFIG_DIR"),
        [(
            "ANTHROPIC_CONFIG_DIR",
            text(&folder.join("anthropic-profile")).as_str()
        )]
    );
    for removed in [
        "ANTHROPIC_PROFILE",
        "CLAUDE_SECURESTORAGE_CONFIG_DIR",
        "FORCE_HYPERLINK",
    ] {
        assert_eq!(spellings(env, removed), [], "{removed}");
    }
}

/// The extra variables of a sign-in finished from another device: the full link is printed, and no browser opens here.
#[track_caller]
fn quiet(env: &Env) {
    assert_eq!(spellings(env, "BROWSER"), [("BROWSER", "true")]);
    assert_eq!(
        spellings(env, "CLAUDE_CODE_FULL_SIGN_IN_LINK"),
        [("CLAUDE_CODE_FULL_SIGN_IN_LINK", "1")]
    );
}

fn end(exit: &ChildExit, code: i32) {
    exit.fire(CliExit::Exited {
        code: Some(code),
        signal: None,
    });
}

/// What a login does once a whole line is typed into it.
#[derive(Clone)]
enum Answer {
    Accepts,
    /// It writes this to stderr and exits 1.
    Refuses(&'static str),
    Waits,
}

#[derive(Clone)]
struct Script {
    /// What it prints at the start, one write at a time.
    prints: Vec<Vec<u8>>,
    /// It ends by itself with this code once it has printed.
    ends: Option<i32>,
    answer: Answer,
}

impl Default for Script {
    fn default() -> Self {
        Script {
            prints: vec![printed(&link()).into_bytes()],
            ends: None,
            answer: Answer::Accepts,
        }
    }
}

/// One `claude auth login` the fake ran.
#[derive(Clone)]
struct Login {
    args: Vec<String>,
    cwd: String,
    env: Env,
    exit: ChildExit,
    input: Arc<Mutex<Vec<u8>>>,
    input_closed: Arc<AtomicBool>,
}

impl Login {
    fn typed(&self) -> String {
        String::from_utf8(self.input.lock().unwrap().clone()).unwrap()
    }
}

/// A login with piped stdio: it prints, then waits for a line. It ends when it is killed or when its script says so,
/// and its pipes close with it. End of input does not end it.
async fn run_login(
    script: Script,
    login: Login,
    mut stdin: DuplexStream,
    mut stdout: DuplexStream,
    mut stderr: DuplexStream,
) {
    for (index, chunk) in script.prints.iter().enumerate() {
        if index > 0 {
            tokio::time::sleep(Duration::from_millis(1)).await;
        }
        let _ = stdout.write_all(chunk).await;
    }
    if let Some(code) = script.ends {
        end(&login.exit, code);
        return;
    }
    let mut buffer = [0u8; 256];
    loop {
        let read = tokio::select! {
            _ = login.exit.wait() => return,
            read = stdin.read(&mut buffer) => read,
        };
        let Ok(read @ 1..) = read else {
            login.input_closed.store(true, Ordering::SeqCst);
            login.exit.wait().await;
            return;
        };
        let whole = {
            let mut input = login.input.lock().unwrap();
            input.extend_from_slice(&buffer[..read]);
            input.contains(&b'\n')
        };
        if !whole {
            continue;
        }
        match script.answer {
            Answer::Waits => continue,
            Answer::Accepts => {
                // Claude Code keeps the new login in the folder it was given.
                let folder = Path::new(&login.env["CLAUDE_CONFIG_DIR"]);
                std::fs::write(folder.join(".credentials.json"), CREDENTIALS).unwrap();
                let _ = stdout.write_all(ACCEPTED.as_bytes()).await;
                end(&login.exit, 0);
            }
            Answer::Refuses(message) => {
                let _ = stderr.write_all(message.as_bytes()).await;
                end(&login.exit, 1);
            }
        }
        return;
    }
}

/// A Codex app-server that is signed in to the same email as the Claude accounts here.
fn codex_server() -> CodexServer {
    let rpc = Arc::new_cyclic(|weak: &Weak<JsonRpcLines>| {
        let weak = weak.clone();
        JsonRpcLines::new(move |line| {
            let message: Value = serde_json::from_str(&line).unwrap();
            if let (Some(id), Some(method)) = (message.get("id"), message["method"].as_str()) {
                let result = match method {
                    "account/read" => {
                        json!({ "account": { "type": "chatgpt", "email": EMAIL, "planType": "plus" } })
                    }
                    _ => json!({}),
                };
                if let Some(rpc) = weak.upgrade() {
                    rpc.handle_line(&json!({ "id": id, "result": result }).to_string());
                }
            }
            Ok(())
        })
    });
    let exit = ChildExit::new();
    let close = {
        let exit = exit.clone();
        Arc::new(move || end(&exit, 0))
    };
    CodexServer {
        rpc,
        pid: Some(4242),
        exit,
        kill_tree: Arc::new(|| Box::pin(async { Ok(()) })),
        close,
        retirement: None,
    }
}

struct Claude {
    installed: AtomicBool,
    fail_launch: AtomicBool,
    /// A worker launch whose process tree may still run.
    unended_launch: AtomicBool,
    /// Logins whose worker can't prove their whole process tree has gone.
    unproven: AtomicBool,
    script: Mutex<Script>,
    /// How many kills fail before one works.
    failing_kills: Arc<AtomicUsize>,
    kills: Arc<AtomicUsize>,
    logins: Mutex<Vec<Login>>,
    runs: Mutex<Vec<(Vec<String>, Env)>>,
    /// `auth status` by account folder name; any other folder answers `new_status`.
    statuses: Mutex<HashMap<String, CliOutput>>,
    new_status: Mutex<CliOutput>,
    logout: Mutex<CliOutput>,
    opened: AtomicUsize,
    /// A worker boundary's root: account folders are mapped into it.
    worker: Option<PathBuf>,
}

impl Claude {
    fn new() -> Self {
        Claude {
            installed: AtomicBool::new(true),
            fail_launch: AtomicBool::new(false),
            unended_launch: AtomicBool::new(false),
            unproven: AtomicBool::new(false),
            script: Mutex::default(),
            failing_kills: Arc::default(),
            kills: Arc::default(),
            logins: Mutex::default(),
            runs: Mutex::default(),
            statuses: Mutex::new(HashMap::from([("claude-main".to_string(), signed_out())])),
            new_status: Mutex::new(signed_in(EMAIL)),
            logout: Mutex::new(output(Some(0), SIGNED_OUT_OUTPUT, "")),
            opened: AtomicUsize::new(0),
            worker: None,
        }
    }

    fn script(&self, script: Script) {
        *self.script.lock().unwrap() = script;
    }

    fn answer(&self, answer: Answer) {
        self.script.lock().unwrap().answer = answer;
    }

    fn status(&self, account: &str, status: CliOutput) {
        self.statuses.lock().unwrap().insert(account.into(), status);
    }

    fn new_status(&self, status: CliOutput) {
        *self.new_status.lock().unwrap() = status;
    }

    fn logout(&self, result: CliOutput) {
        *self.logout.lock().unwrap() = result;
    }

    fn kills(&self) -> usize {
        self.kills.load(Ordering::SeqCst)
    }

    fn logins(&self) -> usize {
        self.logins.lock().unwrap().len()
    }
}

impl CliHost for Claude {
    fn launch<'a>(
        &'a self,
        _cmd: &'a CliCommand,
        args: Vec<String>,
        options: LaunchOptions,
    ) -> BoxFuture<'a, io::Result<CliChild>> {
        Box::pin(async move {
            if self.fail_launch.load(Ordering::SeqCst) {
                return Err(io::Error::other("synthetic launch failure"));
            }
            if self.unended_launch.load(Ordering::SeqCst) {
                return Err(io::Error::other(WorkerTermination));
            }
            let (stdin, stdin_end) = duplex(1 << 16);
            let (stdout_end, stdout) = duplex(1 << 18);
            let (stderr_end, stderr) = duplex(1 << 16);
            let exit = ChildExit::new();
            let login = Login {
                args,
                cwd: options.cwd,
                env: options.env,
                exit: exit.clone(),
                input: Arc::default(),
                input_closed: Arc::default(),
            };
            let script = self.script.lock().unwrap().clone();
            tokio::spawn(run_login(
                script,
                login.clone(),
                stdin_end,
                stdout_end,
                stderr_end,
            ));
            self.logins.lock().unwrap().push(login);
            let kill_tree: KillTree = {
                let (exit, failing, kills) = (
                    exit.clone(),
                    Arc::clone(&self.failing_kills),
                    Arc::clone(&self.kills),
                );
                Arc::new(move || {
                    let (exit, failing, kills) =
                        (exit.clone(), Arc::clone(&failing), Arc::clone(&kills));
                    Box::pin(async move {
                        let fails = failing
                            .fetch_update(Ordering::SeqCst, Ordering::SeqCst, |left| {
                                left.checked_sub(1)
                            })
                            .is_ok();
                        if fails {
                            return Err("synthetic containment failure".to_string());
                        }
                        kills.fetch_add(1, Ordering::SeqCst);
                        end(&exit, 1);
                        Ok(())
                    })
                })
            };
            Ok(CliChild {
                pid: Some(12345),
                stdin: Box::new(stdin),
                stdout: Box::new(stdout),
                stderr: Box::new(stderr),
                exit,
                kill_tree,
                retirement: self.unproven.load(Ordering::SeqCst).then(|| {
                    let proof: BoxFuture<'static, Result<(), String>> =
                        Box::pin(async { Err("synthetic containment failure".to_string()) });
                    proof.shared()
                }),
            })
        })
    }

    fn start_codex_server<'a>(
        &'a self,
        _cmd: &'a CliCommand,
        _env: &'a Env,
        _cwd: &'a str,
        _ephemeral_auth: bool,
    ) -> BoxFuture<'a, Result<CodexServer, ProviderError>> {
        Box::pin(async { Ok(codex_server()) })
    }

    fn find_cli(&self, name: Provider) -> Option<CliCommand> {
        let file = match name {
            Provider::Claude if self.installed.load(Ordering::SeqCst) => "claude",
            Provider::Claude
            | Provider::Opencode
            | Provider::Antigravity
            | Provider::Openrouter
            | Provider::Unknown => return None,
            Provider::Codex => "codex",
        };
        Some(CliCommand {
            file: file.into(),
            args: vec![],
            codex_package: None,
        })
    }

    fn run_cli<'a>(
        &'a self,
        _cmd: &'a CliCommand,
        args: &'a [String],
        env: &'a Env,
        _timeout: Duration,
    ) -> BoxFuture<'a, io::Result<CliOutput>> {
        self.runs.lock().unwrap().push((args.to_vec(), env.clone()));
        let result = match args.join(" ").as_str() {
            "--version" => output(Some(0), "2.1.335 (Claude Code)\n", ""),
            "auth status" => {
                let folder = env
                    .get("CLAUDE_CONFIG_DIR")
                    .and_then(|folder| Path::new(folder).file_name())
                    .map(|name| {
                        name.to_string_lossy()
                            .trim_start_matches("mapped-")
                            .to_string()
                    })
                    .unwrap_or_default();
                let known = self.statuses.lock().unwrap().get(&folder).cloned();
                known.unwrap_or_else(|| self.new_status.lock().unwrap().clone())
            }
            "auth logout" => self.logout.lock().unwrap().clone(),
            other => output(None, "", &format!("unexpected run: {other}")),
        };
        Box::pin(async move { Ok(result) })
    }

    fn open_url(&self, _url: &str) -> Result<(), String> {
        self.opened.fetch_add(1, Ordering::SeqCst);
        Ok(())
    }

    fn provider_account_folder(&self, folder: &str) -> String {
        match &self.worker {
            Some(worker) if !Path::new(folder).starts_with(worker) => {
                let name = Path::new(folder).file_name().unwrap().to_string_lossy();
                text(&worker.join("accounts").join(format!("mapped-{name}")))
            }
            _ => folder.to_string(),
        }
    }

    fn worker_accounts_root(&self) -> Option<PathBuf> {
        self.worker.as_ref().map(|worker| worker.join("accounts"))
    }

    fn cli_env_from(&self, extra: &Env, base: &Env) -> Env {
        let mut base = base.clone();
        base.extend(INHERITED.map(|(key, value)| (key.to_string(), value.to_string())));
        let mut env = daemon::cli::cli_env(extra, &base);
        if let Some(folder) = env.get_mut("CLAUDE_CONFIG_DIR") {
            *folder = self.provider_account_folder(folder);
        }
        env
    }
}

/// Waits for something the daemon does after it has answered.
async fn eventually(what: &str, done: impl Fn() -> bool) {
    for _ in 0..500 {
        if done() {
            return;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    panic!("never happened: {what}");
}

/// Lets everything that is ready run, without letting a paused clock move.
async fn settle() {
    for _ in 0..500 {
        tokio::task::yield_now().await;
    }
}

/// The daemon's handlers over a data root with the usual two accounts, `claude-main` and `codex-main`.
struct Pc {
    server: Server,
    client: Client,
    root: TempRoot,
    context: Context,
    claude: Arc<Claude>,
    setup: Setup,
    next: i64,
    answers: HashMap<i64, Value>,
}

async fn pc() -> Pc {
    pc_with(Claude::new()).await
}

async fn pc_with(claude: Claude) -> Pc {
    let root = TempRoot::new();
    let claude = Arc::new(claude);
    let setup = Setup::new(claude.clone(), Arc::new(NoFetch));
    let options = ServerOptions {
        port: 0,
        token: "t".into(),
        handlers: Handlers::default(),
        allowed_origins: vec![],
        defer_requests: true,
    };
    let server = Server::start(options).await.unwrap();
    let context = test_context_with(
        &root.0,
        server.broadcaster(),
        setup.clone(),
        Arc::new(setup.clone()),
        Arc::new(MemoryKeys::default()),
    );
    server.activate("t", handlers(&context)).unwrap();
    let mut client = connect(server.port()).await;
    client.hello("t").await;
    Pc {
        server,
        client,
        root,
        context,
        claude,
        setup,
        next: 0,
        answers: HashMap::new(),
    }
}

impl Pc {
    async fn send(&mut self, method: &str, params: Value) -> i64 {
        self.next += 1;
        self.client
            .send(json!({ "type": "req", "id": self.next, "method": method, "params": params }))
            .await;
        self.next
    }

    /// The answer to request `id`. Answers can arrive in any order.
    async fn answer(&mut self, id: i64) -> Value {
        loop {
            if let Some(answer) = self.answers.remove(&id) {
                return answer;
            }
            let frame = self.client.next().await;
            if frame["type"] == "event" {
                self.client.events.push(frame);
            } else {
                self.answers.insert(frame["id"].as_i64().unwrap(), frame);
            }
        }
    }

    async fn call(&mut self, method: &str, params: Value) -> Value {
        let id = self.send(method, params).await;
        self.answer(id).await
    }

    async fn ok(&mut self, method: &str, params: Value) -> Value {
        let response = self.call(method, params).await;
        assert_eq!(response["ok"], true, "{method}: {response}");
        protocol::assert_valid(method, &response["result"]);
        response["result"].clone()
    }

    async fn refused(&mut self, method: &str, params: Value, code: &str, message: &str) {
        let response = self.call(method, params).await;
        refusal(&response, code, message);
    }

    async fn start(&mut self) -> String {
        let started = self.ok(START, json!({})).await;
        started["attemptId"].as_str().unwrap().to_string()
    }

    async fn complete(&mut self, attempt: &str) -> Value {
        self.ok(COMPLETE, completion(attempt)).await
    }

    async fn dispatch(
        &self,
        method: &str,
        params: Value,
        signal: &CancellationToken,
    ) -> Result<Value, RpcError> {
        let context = RequestContext {
            connection_id: "synthetic-connection".into(),
            principal: Principal::Device {
                device_id: "synthetic-device".into(),
            },
            signal: signal.clone(),
        };
        self.server.dispatch(method, params, Some(context)).await
    }

    async fn event(&mut self, wanted: impl Fn(&Value) -> bool) {
        let mut seen = 0;
        loop {
            if self.client.events[seen..].iter().any(&wanted) {
                return;
            }
            seen = self.client.events.len();
            let frame = self.client.next().await;
            assert_eq!(frame["type"], "event", "{frame}");
            self.client.events.push(frame);
        }
    }

    fn accounts_dir(&self) -> PathBuf {
        self.root.0.join("accounts")
    }

    fn login(&self, index: usize) -> Login {
        self.claude.logins.lock().unwrap()[index].clone()
    }

    /// The folder the latest login was started in.
    fn folder(&self) -> PathBuf {
        PathBuf::from(
            self.claude
                .logins
                .lock()
                .unwrap()
                .last()
                .unwrap()
                .cwd
                .clone(),
        )
    }

    /// Every account row, removed ones included.
    fn rows(&self) -> Vec<StoredAccount> {
        list_accounts(&self.context.db.lock().unwrap(), true).unwrap()
    }

    fn row(&self, id: &str) -> StoredAccount {
        get_account(&self.context.db.lock().unwrap(), id, false).unwrap()
    }

    fn account(&self, id: &str) -> Account {
        let row = self.row(id);
        Account {
            id: row.id,
            provider: row.provider,
            kind: row.kind,
            label: row.label,
            folder: row.folder,
        }
    }

    /// The environments `claude` or `codex` was run with these arguments.
    fn runs(&self, args: &str) -> Vec<Env> {
        let runs = self.claude.runs.lock().unwrap();
        runs.iter()
            .filter(|(ran, _)| ran.join(" ") == args)
            .map(|(_, env)| env.clone())
            .collect()
    }

    async fn subscription(&mut self, label: &str) -> String {
        let input = json!({ "provider": "claude", "label": label, "kind": "subscription" });
        let account = self.ok("accounts.create", input).await;
        account["id"].as_str().unwrap().to_string()
    }

    async fn api_key(&mut self) -> String {
        let input = json!({ "provider": "claude", "label": "API", "kind": "api_key", "apiKey": "synthetic-key", "spendingCapUsd": 1 });
        let account = self.ok("accounts.create", input).await;
        account["id"].as_str().unwrap().to_string()
    }

    /// The environment a turn of a new agent on `account` starts its CLI with.
    async fn turn_env(&mut self, account: &str) -> Env {
        // A bot's name is at most 40 characters, so it can't carry an account id.
        let input = json!({ "name": "Synthetic agent", "color": "blue", "shape": "circle", "provider": "claude",
            "model": "sonnet", "instructions": "Synthetic", "autonomy": "ask", "browser": false, "accountId": account });
        let bot = self.ok("bots.create", input).await;
        let stored = get_stored_bot(
            &self.context.db.lock().unwrap(),
            bot["id"].as_str().unwrap(),
        )
        .unwrap();
        let runtime = &self.context.accounts.runtime;
        let selection = runtime.inspect(&stored);
        let AccountSelection::Ready(context) = selection else {
            panic!("the agent's account is ready: {selection:?}");
        };
        let prepared = runtime.prepare(&context).await.unwrap();
        runtime.release(&context);
        prepared.env
    }
}

/// A refusal with its fixed message, which never repeats what was pasted or what the CLI said.
#[track_caller]
fn refusal(response: &Value, code: &str, message: &str) {
    assert_eq!(response["ok"], false, "{response}");
    assert_eq!(
        (&response["error"]["code"], &response["error"]["message"]),
        (&json!(code), &json!(message))
    );
    let shown = response.to_string();
    assert!(!shown.contains(CODE) && !shown.contains(STATE), "{shown}");
}

#[track_caller]
fn failed(result: Result<Value, RpcError>, code: ErrorCode, message: &str) {
    let error = result.expect_err("refused");
    assert_eq!((error.code, error.message.as_str()), (code, message));
}

// ---------------------------------------------------------------------------------------------------------------------
// Every other place that starts `claude` for a subscription account. The runner's own fallback is in `runner/launch.rs`.

#[tokio::test]
async fn checking_a_claude_subscription_keeps_to_its_own_folder() {
    let pc = pc().await;
    pc.setup
        .check_account_setup(&pc.account("claude-main"))
        .await
        .unwrap();
    for args in ["--version", "auth status"] {
        let envs = pc.runs(args);
        assert_eq!(envs.len(), 1, "{args}");
        keeps_to(&envs[0], &pc.accounts_dir().join("claude-main"));
    }
}

#[tokio::test]
async fn signing_in_on_the_pc_keeps_to_the_account_folder() {
    let pc = pc().await;
    let account = pc.account("claude-main");
    let started = pc
        .setup
        .sign_in_account(&account, Arc::new(|_, _| {}))
        .await
        .unwrap();
    let folder = pc.accounts_dir().join("claude-main");
    let status = pc.runs("auth status");
    assert_eq!(status.len(), 1);
    keeps_to(&status[0], &folder);
    let login = pc.login(0);
    assert_eq!(login.args, ["auth", "login", "--claudeai"]);
    keeps_to(&login.env, &folder);
    // This sign-in is finished in the PC's own browser, as before.
    assert_eq!(login.env["Browser"], r"C:\shared\browser.exe");
    assert!(!login.env.contains_key("BROWSER"));
    pc.setup
        .cancel_account_sign_in(&account, &started.attempt)
        .await
        .unwrap();
}

#[tokio::test]
async fn removing_a_claude_subscription_signs_out_only_its_own_folder() {
    let mut pc = pc().await;
    let id = pc.subscription("Work").await;
    pc.ok("accounts.remove", json!({ "id": id })).await;
    let logouts = pc.runs("auth logout");
    assert_eq!(logouts.len(), 1);
    keeps_to(&logouts[0], &pc.accounts_dir().join(&id));
}

#[tokio::test]
async fn an_agents_turn_on_a_subscription_keeps_to_the_account_folder() {
    let mut pc = pc().await;
    pc.claude
        .status("claude-main", signed_in("owner@example.test"));
    pc.ok("accounts.check", json!({ "id": "claude-main" }))
        .await;
    let env = pc.turn_env("claude-main").await;
    keeps_to(&env, &pc.accounts_dir().join("claude-main"));
}

#[tokio::test]
async fn api_key_accounts_and_codex_keep_the_environment_they_had() {
    let mut pc = pc().await;
    let key = pc.api_key().await;
    pc.ok("accounts.check", json!({ "id": key })).await;
    let own = std::env::var("ANTHROPIC_CONFIG_DIR").ok();
    for env in [
        pc.turn_env(&key).await,
        pc.setup.account_env(&pc.account("codex-main")),
    ] {
        assert_eq!(env.get("ANTHROPIC_CONFIG_DIR"), own.as_ref());
        assert_eq!(env["Anthropic_Config_Dir"], r"C:\shared\anthropic");
        assert_eq!(env["anthropic_profile"], "shared-profile");
        assert_eq!(env["force_hyperlink"], "1");
    }
}

#[tokio::test]
async fn inside_a_worker_the_profile_folder_is_beside_the_workers_copy_of_the_account() {
    let worker = TempRoot::new();
    let claude = Claude {
        worker: Some(worker.0.clone()),
        ..Claude::new()
    };
    let pc = pc_with(claude).await;
    let env = pc.setup.account_env(&pc.account("claude-main"));
    keeps_to(&env, &worker.0.join("accounts").join("mapped-claude-main"));
}

// ---------------------------------------------------------------------------------------------------------------------
// The sign-in finished from another device.

#[tokio::test]
async fn starts_a_claude_sign_in_in_a_new_pending_folder_of_its_own() {
    let mut pc = pc().await;
    let started = pc.ok(START, json!({ "label": "Studio Mac" })).await;
    assert_eq!(started["mode"], "paste_code");
    assert_eq!(started["authorizeUrl"], link());
    assert_eq!(claude_sign_in_state(&link()).as_deref(), Some(STATE));
    assert!(!started["attemptId"].as_str().unwrap().is_empty());
    let login = pc.login(0);
    assert_eq!(login.args, ["auth", "login", "--claudeai"]);
    let folder = pc.folder();
    assert_eq!(folder.parent(), Some(pc.accounts_dir().as_path()));
    assert!(folder.join(MARKER).is_file());
    assert!(
        folder.join("settings.json").is_file(),
        "the folder is prepared like any account's"
    );
    keeps_to(&login.env, &folder);
    quiet(&login.env);
    assert_eq!(pc.rows().len(), 2, "no account until Claude says who it is");
    assert_eq!(login.typed(), "");
    assert!(!login.input_closed.load(Ordering::SeqCst));
    assert_eq!(pc.claude.opened.load(Ordering::SeqCst), 0);
}

#[tokio::test]
async fn a_new_email_adds_a_second_claude_subscription_that_replaces_nothing() {
    let mut pc = pc().await;
    pc.claude
        .status("claude-main", signed_in("owner@example.test"));
    let main = pc.row("claude-main");
    let attempt = pc.start().await;
    let folder = pc.folder();
    let result = pc
        .ok(
            COMPLETE,
            json!({ "attemptId": attempt, "code": format!("  {}\n", pasted()), "label": " Studio Mac " }),
        )
        .await;
    assert_eq!(result["kind"], "added");
    let account = &result["account"];
    assert_eq!(
        (
            &account["label"],
            &account["provider"],
            &account["kind"],
            &account["isDefault"],
            &account["isFallback"]
        ),
        (
            &json!("Studio Mac"),
            &json!("claude"),
            &json!("subscription"),
            &json!(false),
            &json!(false)
        )
    );
    let id = account["id"].as_str().unwrap().to_string();
    assert_eq!(pc.login(0).typed(), format!("{}\n", pasted()));
    // The account's folder is the one Claude signed in to: it is never moved or renamed.
    assert_eq!(folder, pc.accounts_dir().join(&id));
    assert_eq!(pc.row(&id).folder, text(&folder));
    assert!(folder.join(".credentials.json").is_file());
    assert!(!folder.join(MARKER).exists());
    assert_eq!(pc.row("claude-main"), main);
    assert!(pc.runs("auth logout").is_empty());
    let statuses = pc.runs("auth status");
    let asked = |folder: &Path| {
        statuses
            .iter()
            .find(|env| env["CLAUDE_CONFIG_DIR"] == text(folder))
            .expect("the folder was asked who it is")
    };
    keeps_to(asked(&folder), &folder);
    quiet(asked(&folder));
    let main_folder = pc.accounts_dir().join("claude-main");
    keeps_to(asked(&main_folder), &main_folder);
    pc.event(|event| {
        event["event"] == "accounts.changed"
            && event["data"]
                .as_array()
                .is_some_and(|accounts| accounts.iter().any(|account| account["id"] == id.as_str()))
    })
    .await;
    // The sign-in is over: its attempt is gone, and another can start.
    pc.refused(COMPLETE, completion(&attempt), "expired", ENDED)
        .await;
    pc.start().await;
}

/// A sign-in that ends in a duplicate of `claude-main`.
async fn duplicate_of_main(main: CliOutput, new: CliOutput) -> (Pc, Value, PathBuf) {
    let mut pc = pc().await;
    pc.claude.status("claude-main", main);
    pc.claude.new_status(new);
    let attempt = pc.start().await;
    let folder = pc.folder();
    let result = pc.complete(&attempt).await;
    (pc, result, folder)
}

fn duplicate_main() -> Value {
    json!({ "kind": "duplicate", "existingAccountId": "claude-main", "existingLabel": "Claude" })
}

#[tokio::test]
async fn the_same_email_in_any_case_adds_nothing_and_signs_the_new_folder_out_again() {
    let mut pc = pc().await;
    pc.claude
        .status("claude-main", signed_in(" Alex@Example.Test "));
    let rows = pc.rows();
    let attempt = pc.start().await;
    let folder = pc.folder();
    assert_eq!(pc.complete(&attempt).await, duplicate_main());
    assert_eq!(pc.rows(), rows, "nothing was written");
    let logouts = pc.runs("auth logout");
    assert_eq!(logouts.len(), 1);
    keeps_to(&logouts[0], &folder);
    quiet(&logouts[0]);
    assert!(!folder.exists());
    assert!(pc.accounts_dir().join("claude-main").is_dir());
    pc.start().await;
}

#[tokio::test]
async fn the_same_email_in_another_organisation_is_still_the_same_account() {
    let (pc, result, folder) = duplicate_of_main(
        signed_in_to(json!(EMAIL), "organisation-1"),
        signed_in_to(json!(EMAIL), "organisation-2"),
    )
    .await;
    assert_eq!(result, duplicate_main());
    assert!(!folder.exists());
    assert_eq!(pc.rows().len(), 2);
}

#[tokio::test]
async fn a_codex_account_with_the_same_email_is_not_the_same_account() {
    let mut pc = pc().await;
    let checked = pc.ok("accounts.check", json!({ "id": "codex-main" })).await;
    assert!(checked.to_string().contains(EMAIL), "{checked}");
    let attempt = pc.start().await;
    assert_eq!(pc.complete(&attempt).await["kind"], "added");
    assert_eq!(pc.rows().len(), 3);
}

#[tokio::test]
async fn compares_emails_alone_and_only_with_claude_subscriptions() {
    let mut pc = pc().await;
    pc.claude
        .status("claude-main", signed_in("owner@example.test"));
    // The same credential file in an old account means nothing: no credential is read.
    let main = pc.accounts_dir().join("claude-main");
    std::fs::write(main.join(".credentials.json"), CREDENTIALS).unwrap();
    let key = pc.api_key().await;
    // An account just added with a key is checked once by itself.
    pc.ok("accounts.check", json!({ "id": key })).await;
    let key_folder = text(&pc.accounts_dir().join(&key));
    let checks = |pc: &Pc| {
        pc.runs("auth status")
            .iter()
            .filter(|env| env["CLAUDE_CONFIG_DIR"] == key_folder)
            .count()
    };
    let before = checks(&pc);
    let attempt = pc.start().await;
    assert_eq!(pc.complete(&attempt).await["kind"], "added");
    assert_eq!(
        checks(&pc),
        before,
        "an API key account has no email to compare"
    );
}

#[tokio::test]
async fn a_signed_out_account_is_compared_by_the_email_the_daemon_last_saw() {
    let mut pc = pc().await;
    pc.claude.status("claude-main", signed_in(EMAIL));
    pc.ok("accounts.check", json!({ "id": "claude-main" }))
        .await;
    pc.claude.status("claude-main", signed_out());
    let attempt = pc.start().await;
    assert_eq!(pc.complete(&attempt).await, duplicate_main());
}

#[tokio::test]
async fn checks_that_find_no_sign_in_keep_the_email_a_signed_out_account_is_compared_by() {
    let mut pc = pc().await;
    let stray = r#"{"loggedIn":false,"email":"stray@example.test"}"#;
    // Signed in, then checked signed out, while Claude Code can't answer, and signed out again, once with an address
    // still named.
    for status in [
        signed_in(EMAIL),
        signed_out(),
        output(Some(0), "not json", ""),
        output(Some(1), stray, ""),
        signed_out(),
    ] {
        pc.claude.status("claude-main", status);
        pc.ok("accounts.check", json!({ "id": "claude-main" }))
            .await;
    }
    let attempt = pc.start().await;
    assert_eq!(pc.complete(&attempt).await, duplicate_main());
}

#[tokio::test]
async fn a_signed_out_account_is_compared_by_the_email_of_its_latest_sign_in() {
    let mut pc = pc().await;
    for status in [
        signed_in("former@example.test"),
        signed_in(EMAIL),
        signed_out(),
    ] {
        pc.claude.status("claude-main", status);
        pc.ok("accounts.check", json!({ "id": "claude-main" }))
            .await;
    }
    let attempt = pc.start().await;
    assert_eq!(pc.complete(&attempt).await, duplicate_main());
    // The address it was signed in to before that is not its own any more.
    pc.claude.new_status(signed_in("former@example.test"));
    let attempt = pc.start().await;
    assert_eq!(pc.complete(&attempt).await["kind"], "added");
}

#[tokio::test]
async fn a_signed_out_account_the_daemon_never_saw_signed_in_cannot_be_compared() {
    let mut pc = pc().await;
    let attempt = pc.start().await;
    assert_eq!(pc.complete(&attempt).await["kind"], "added");
}

#[tokio::test]
async fn an_account_that_cannot_be_asked_stops_the_new_one_from_being_added() {
    for unreadable in [
        output(None, "", "synthetic spawn failure"),
        output(Some(0), "not json", ""),
        output(Some(1), "", "synthetic crash"),
        output(Some(2), r#"{"loggedIn":false,"authMethod":"none"}"#, ""),
        signed_in_to(Value::Null, "organisation-1"),
    ] {
        let mut pc = pc().await;
        pc.claude.status("claude-main", unreadable.clone());
        let rows = pc.rows();
        let attempt = pc.start().await;
        let folder = pc.folder();
        let response = pc.call(COMPLETE, completion(&attempt)).await;
        refusal(&response, "unavailable", CANNOT_COMPARE);
        assert_eq!(pc.rows(), rows, "{unreadable:?}");
        assert!(!folder.exists(), "{unreadable:?}");
        assert_eq!(pc.runs("auth logout").len(), 1);
    }
}

#[tokio::test]
async fn a_match_is_reported_even_when_another_account_cannot_be_asked() {
    let mut pc = pc().await;
    let work = pc.subscription("Work").await;
    pc.claude
        .status("claude-main", output(Some(0), "not json", ""));
    pc.claude.status(&work, signed_in(EMAIL));
    let attempt = pc.start().await;
    assert_eq!(
        pc.complete(&attempt).await,
        json!({ "kind": "duplicate", "existingAccountId": work, "existingLabel": "Work" })
    );
}

#[tokio::test]
async fn says_when_claude_did_not_confirm_that_a_duplicates_sign_in_was_revoked() {
    for (logout, kept) in [
        (output(Some(0), UNCONFIRMED_OUTPUT, ""), false),
        (output(Some(1), "", "Couldn't log out: synthetic\n"), true),
    ] {
        let mut pc = pc().await;
        pc.claude.status("claude-main", signed_in(EMAIL));
        pc.claude.logout(logout);
        let attempt = pc.start().await;
        let folder = pc.folder();
        let mut expected = duplicate_main();
        expected["revokeUnconfirmed"] = json!(true);
        assert_eq!(pc.complete(&attempt).await, expected);
        // A folder that is still signed in stays, marked, for the next start to try again.
        assert_eq!(folder.join(MARKER).exists(), kept);
        assert_eq!(folder.exists(), kept);
    }
}

#[tokio::test]
async fn adds_nothing_when_claude_does_not_say_who_signed_in() {
    for (status, code, message) in [
        (
            signed_in_to(Value::Null, "organisation-1"),
            "unavailable",
            NO_EMAIL,
        ),
        (signed_in("  "), "unavailable", NO_EMAIL),
        (signed_out(), "bad_state", DID_NOT_FINISH),
        (
            output(
                Some(0),
                r#"{"loggedIn":true,"authMethod":"api_key","email":"alex@example.test"}"#,
                "",
            ),
            "bad_state",
            DID_NOT_FINISH,
        ),
        (output(None, "", "synthetic"), "bad_state", DID_NOT_FINISH),
    ] {
        let mut pc = pc().await;
        pc.claude.new_status(status.clone());
        let attempt = pc.start().await;
        let folder = pc.folder();
        let response = pc.call(COMPLETE, completion(&attempt)).await;
        refusal(&response, code, message);
        assert_eq!(pc.rows().len(), 2, "{status:?}");
        assert!(!folder.exists(), "{status:?}");
        assert_eq!(pc.runs("auth logout").len(), 1);
    }
}

#[tokio::test]
async fn a_code_claude_refuses_ends_the_attempt_and_leaves_nothing() {
    let mut pc = pc().await;
    pc.claude.answer(Answer::Refuses(NOT_ACCEPTED_OUTPUT));
    let attempt = pc.start().await;
    let folder = pc.folder();
    pc.refused(COMPLETE, completion(&attempt), "bad_state", REFUSED)
        .await;
    assert!(!folder.exists());
    assert_eq!(pc.runs("auth logout").len(), 1);
    assert_eq!(pc.rows().len(), 2);
    pc.refused(COMPLETE, completion(&attempt), "expired", ENDED)
        .await;
    pc.start().await;
}

#[tokio::test]
async fn any_other_failed_login_gets_one_fixed_message_without_the_clis_words() {
    let mut pc = pc().await;
    pc.claude.answer(Answer::Refuses(
        "Couldn't log in: synthetic-private-detail for alex@example.test\n",
    ));
    let attempt = pc.start().await;
    let response = pc.call(COMPLETE, completion(&attempt)).await;
    refusal(&response, "bad_state", DID_NOT_FINISH);
    assert!(!response.to_string().contains("synthetic-private-detail"));
    assert!(!pc.folder().exists());
}

#[tokio::test]
async fn a_half_copied_or_foreign_code_is_refused_before_anything_is_typed_and_the_attempt_stays_open()
 {
    let mut pc = pc().await;
    let attempt = pc.start().await;
    for (code, message) in [
        (String::new(), NOT_WHOLE),
        (CODE.to_string(), NOT_WHOLE),
        (format!("{CODE}#"), NOT_WHOLE),
        (format!("#{STATE}"), NOT_WHOLE),
        (format!("{CODE}#{STATE}#{STATE}"), NOT_WHOLE),
        (format!("synthetic code#{STATE}"), NOT_WHOLE),
        (format!("{CODE}#another-sign-in"), OTHER_SIGN_IN),
        (format!("{CODE}#{STATE}x"), OTHER_SIGN_IN),
    ] {
        let params = json!({ "attemptId": attempt, "code": code, "label": "Studio Mac" });
        let response = pc.call(COMPLETE, params).await;
        assert_eq!(
            (&response["error"]["code"], &response["error"]["message"]),
            (&json!("bad_state"), &json!(message)),
            "{code:?}: {response}"
        );
    }
    // A name the account store can't keep: 31 emoji are 31 characters to the protocol and 62 to the store.
    let named = json!({ "attemptId": attempt, "code": pasted(), "label": "\u{1F600}".repeat(31) });
    pc.refused(COMPLETE, named, "bad_state", BAD_NAME).await;
    assert_eq!(pc.login(0).typed(), "");
    assert_eq!(pc.claude.kills(), 0);
    assert!(pc.runs("auth logout").is_empty());
    assert_eq!(pc.complete(&attempt).await["kind"], "added");
}

#[tokio::test]
async fn a_pasted_web_address_is_refused_at_once_and_the_attempt_stays_open() {
    let mut pc = pc().await;
    let attempt = pc.start().await;
    // The address of the page that shows the code, which happens to end like this sign-in's code.
    let code = format!("https://platform.claude.com/oauth/code/callback?code={CODE}#{STATE}");
    let params = json!({ "attemptId": attempt, "code": code, "label": "Studio Mac" });
    pc.refused(COMPLETE, params, "bad_state", NOT_WHOLE).await;
    assert_eq!(pc.login(0).typed(), "");
    assert_eq!(pc.claude.kills(), 0);
    assert_eq!(pc.complete(&attempt).await["kind"], "added");
}

#[tokio::test]
async fn refuses_a_name_the_account_store_cannot_keep_before_anything_starts() {
    let mut pc = pc().await;
    let named = json!({ "label": "\u{1F600}".repeat(31) });
    pc.refused(START, named, "bad_state", BAD_NAME).await;
    assert_eq!(pc.claude.logins(), 0);
    assert_eq!(std::fs::read_dir(pc.accounts_dir()).unwrap().count(), 2);
}

#[tokio::test]
async fn only_one_sign_in_from_another_device_is_open_at_a_time() {
    let mut pc = pc().await;
    let attempt = pc.start().await;
    pc.refused(START, json!({}), "busy", ALREADY_OPEN).await;
    assert_eq!(pc.claude.logins(), 1);
    assert_eq!(std::fs::read_dir(pc.accounts_dir()).unwrap().count(), 3);
    pc.ok(CANCEL, json!({ "attemptId": attempt })).await;
    pc.start().await;
}

#[tokio::test]
async fn a_second_code_waits_and_cancel_still_works_while_claude_is_busy_with_the_first() {
    let mut pc = pc().await;
    pc.claude.answer(Answer::Waits);
    let attempt = pc.start().await;
    let folder = pc.folder();
    let first = pc.send(COMPLETE, completion(&attempt)).await;
    let login = pc.login(0);
    eventually("the code is typed", || login.typed().ends_with('\n')).await;
    assert!(!login.input_closed.load(Ordering::SeqCst));
    pc.refused(COMPLETE, completion(&attempt), "busy", CHECKING)
        .await;
    assert_eq!(login.typed(), format!("{}\n", pasted()), "typed once");
    pc.ok(CANCEL, json!({ "attemptId": attempt })).await;
    let answer = pc.answer(first).await;
    refusal(&answer, "expired", ENDED);
    assert_eq!(pc.claude.kills(), 1);
    assert!(!folder.exists());
    assert_eq!(pc.runs("auth logout").len(), 1);
    assert_eq!(pc.rows().len(), 2);
}

#[tokio::test]
async fn cancel_stops_the_login_signs_the_folder_out_and_removes_it() {
    let mut pc = pc().await;
    let attempt = pc.start().await;
    let folder = pc.folder();
    pc.refused(
        CANCEL,
        json!({ "attemptId": "no-such-attempt" }),
        "expired",
        ENDED,
    )
    .await;
    assert_eq!(pc.claude.kills(), 0);
    assert_eq!(
        pc.ok(CANCEL, json!({ "attemptId": attempt })).await,
        json!({})
    );
    assert_eq!(pc.claude.kills(), 1);
    let logouts = pc.runs("auth logout");
    assert_eq!(logouts.len(), 1);
    keeps_to(&logouts[0], &folder);
    quiet(&logouts[0]);
    assert!(!folder.exists());
    assert_eq!(pc.rows().len(), 2);
    pc.refused(COMPLETE, completion(&attempt), "expired", ENDED)
        .await;
    pc.refused(CANCEL, json!({ "attemptId": attempt }), "expired", ENDED)
        .await;
}

#[tokio::test]
async fn a_folder_that_could_not_be_signed_out_is_kept_for_the_next_start() {
    let mut pc = pc().await;
    pc.claude
        .logout(output(Some(1), "", "Couldn't log out: synthetic\n"));
    let attempt = pc.start().await;
    let folder = pc.folder();
    pc.ok(CANCEL, json!({ "attemptId": attempt })).await;
    assert!(folder.join(MARKER).is_file());
    pc.start().await;
}

#[tokio::test]
async fn a_login_that_will_not_die_keeps_its_folder_and_its_attempt() {
    let mut pc = pc().await;
    pc.claude.failing_kills.store(2, Ordering::SeqCst);
    let attempt = pc.start().await;
    let folder = pc.folder();
    pc.refused(
        CANCEL,
        json!({ "attemptId": attempt }),
        "bad_state",
        STILL_RUNNING,
    )
    .await;
    assert!(folder.join(MARKER).is_file());
    assert!(pc.runs("auth logout").is_empty());
    assert!(!pc.login(0).input_closed.load(Ordering::SeqCst));
    // Another sign-in tries to finish this one off first, and can't yet.
    pc.refused(START, json!({}), "busy", STUCK).await;
    assert_eq!(pc.claude.logins(), 1);
    pc.refused(COMPLETE, completion(&attempt), "expired", ENDED)
        .await;
    assert_eq!(pc.login(0).typed(), "");
    pc.ok(CANCEL, json!({ "attemptId": attempt })).await;
    assert!(!folder.exists());
    assert_eq!(pc.runs("auth logout").len(), 1);
}

#[tokio::test]
async fn a_new_start_finishes_off_a_login_that_would_not_die_before() {
    let mut pc = pc().await;
    pc.claude.failing_kills.store(1, Ordering::SeqCst);
    let attempt = pc.start().await;
    let folder = pc.folder();
    pc.refused(
        CANCEL,
        json!({ "attemptId": attempt }),
        "bad_state",
        STILL_RUNNING,
    )
    .await;
    pc.start().await;
    assert_eq!(pc.claude.logins(), 2);
    assert!(!folder.exists());
}

#[tokio::test]
async fn a_login_that_would_not_die_is_cleaned_up_when_it_ends_by_itself() {
    let mut pc = pc().await;
    pc.claude.failing_kills.store(1, Ordering::SeqCst);
    let attempt = pc.start().await;
    let folder = pc.folder();
    pc.refused(
        CANCEL,
        json!({ "attemptId": attempt }),
        "bad_state",
        STILL_RUNNING,
    )
    .await;
    end(&pc.login(0).exit, 0);
    eventually("the folder goes", || !folder.exists()).await;
    pc.start().await;
}

#[tokio::test]
async fn a_login_that_ends_before_a_code_is_typed_failed_even_with_exit_0() {
    // It was approved in a browser on the PC, possibly by someone else's account.
    let mut pc = pc().await;
    let attempt = pc.start().await;
    let folder = pc.folder();
    end(&pc.login(0).exit, 0);
    eventually("the folder goes", || !folder.exists()).await;
    assert_eq!(pc.runs("auth logout").len(), 1);
    pc.refused(COMPLETE, completion(&attempt), "expired", ENDED)
        .await;
    assert_eq!(pc.rows().len(), 2);
}

#[tokio::test]
async fn takes_only_the_full_link_on_the_line_after_claude_codes_own_words() {
    let full = link();
    for after_the_words in [
        // The packed short link Claude Code prints when it isn't asked for the full one.
        printed("https://claude.ai/oauth/authorize?c3ludGhldGlj"),
        printed(&full.replace("claude.com/cai", "claude.com.example.test/cai")),
        printed(&full.replace("/cai/oauth/authorize", "/cai/oauth/token")),
        printed(&full.replace("https://claude.com", "http://claude.com")),
        printed(&full.replace("code_challenge_method=S256", "code_challenge_method=plain")),
        printed(&full.replace("platform.claude.com%2Foauth", "example.test%2Foauth")),
        printed(&format!("{full}&state={STATE}")),
        // A good link elsewhere in the output is not looked for.
        format!("{full}\nIf the browser didn't open, visit:\nhttps://example.test/\n{full}\n"),
    ] {
        let mut pc = pc().await;
        pc.claude.script(Script {
            prints: vec![after_the_words.clone().into_bytes()],
            ..Script::default()
        });
        pc.refused(START, json!({}), "unavailable", NO_LINK).await;
        assert_eq!(pc.claude.kills(), 1, "{after_the_words}");
        assert!(!pc.folder().exists(), "{after_the_words}");
        assert_eq!(pc.rows().len(), 2);
    }
    for without_the_words in [
        format!("{full}\nPaste code here if prompted > \n"),
        format!("If the browser didn't open, visit: {full}\nPaste code here if prompted > \n"),
        "Opening browser to sign in\u{2026}\nLogin successful.\n".to_string(),
        // More than 64 KiB first: the link is never read.
        format!(
            "{}{}",
            "synthetic noise line\n".repeat(4000),
            printed(&full)
        ),
    ] {
        let mut pc = pc().await;
        pc.claude.script(Script {
            prints: vec![without_the_words.into_bytes()],
            ends: Some(0),
            ..Script::default()
        });
        pc.refused(START, json!({}), "unavailable", NO_LINK).await;
        assert!(!pc.folder().exists());
        pc.refused(START, json!({}), "unavailable", NO_LINK).await;
    }
}

#[tokio::test]
async fn reads_the_link_through_terminal_escapes_split_reads_and_windows_line_ends() {
    let full = link();
    let bel = format!("\u{1b}]8;;{full}\u{7}{full}\u{1b}]8;;\u{7}");
    let terminator = format!("\u{1b}]8;id=a;{full}\u{1b}\\{full}\u{1b}]8;;\u{1b}\\");
    let coloured = format!("\u{1b}[2m\u{1b}[4m{full}\u{1b}[0m");
    let pieces = |text: String, size: usize| {
        text.into_bytes()
            .chunks(size)
            .map(<[u8]>::to_vec)
            .collect::<Vec<_>>()
    };
    for prints in [
        vec![printed(&bel).into_bytes()],
        vec![printed(&terminator).into_bytes()],
        vec![printed(&coloured).into_bytes()],
        pieces(printed(&full), 3),
        pieces(printed(&bel), 11),
        vec![printed(&full).replace('\n', "\r\n").into_bytes()],
    ] {
        let mut pc = pc().await;
        pc.claude.script(Script {
            prints,
            ..Script::default()
        });
        let started = pc.ok(START, json!({})).await;
        assert_eq!(started["authorizeUrl"], full);
    }
}

#[tokio::test]
async fn says_when_claude_code_is_not_installed_and_makes_no_folder() {
    let mut pc = pc().await;
    pc.claude.installed.store(false, Ordering::SeqCst);
    pc.refused(START, json!({}), "not_installed", NOT_INSTALLED)
        .await;
    assert_eq!(std::fs::read_dir(pc.accounts_dir()).unwrap().count(), 2);
}

#[tokio::test]
async fn leaves_nothing_when_the_login_cannot_be_started() {
    let mut pc = pc().await;
    pc.claude.fail_launch.store(true, Ordering::SeqCst);
    pc.refused(START, json!({}), "unavailable", NO_LINK).await;
    assert_eq!(std::fs::read_dir(pc.accounts_dir()).unwrap().count(), 2);
    assert!(pc.runs("auth logout").is_empty(), "nothing ever signed in");
    pc.claude.fail_launch.store(false, Ordering::SeqCst);
    pc.start().await;
}

#[tokio::test]
async fn gives_up_on_a_login_that_prints_no_link_within_30_seconds() {
    let pc = pc().await;
    pc.claude.script(Script {
        prints: vec!["Opening browser to sign in\u{2026}\n".into()],
        ..Script::default()
    });
    let signal = CancellationToken::new();
    let clock = async {
        eventually("the login starts", || pc.claude.logins() == 1).await;
        tokio::time::pause();
        tokio::time::advance(Duration::from_secs(25)).await;
        settle().await;
        assert_eq!(pc.claude.kills(), 0);
        tokio::time::advance(Duration::from_secs(10)).await;
    };
    let (result, ()) = tokio::join!(pc.dispatch(START, json!({}), &signal), clock);
    failed(result, ErrorCode::Unavailable, NO_LINK);
    assert_eq!(pc.claude.kills(), 1);
    assert!(!pc.folder().exists());
}

#[tokio::test]
async fn a_sign_in_nobody_finishes_ends_after_ten_minutes() {
    let pc = pc().await;
    let signal = CancellationToken::new();
    let started = pc.dispatch(START, json!({}), &signal).await.unwrap();
    let attempt = started["attemptId"].as_str().unwrap();
    let folder = pc.folder();
    tokio::time::pause();
    tokio::time::advance(Duration::from_secs(10 * 60 - 5)).await;
    settle().await;
    assert_eq!(pc.claude.kills(), 0);
    assert!(folder.exists());
    tokio::time::advance(Duration::from_secs(10)).await;
    eventually("the folder goes", || !folder.exists()).await;
    assert_eq!(pc.claude.kills(), 1);
    assert_eq!(pc.runs("auth logout").len(), 1);
    let late = pc.dispatch(COMPLETE, completion(attempt), &signal).await;
    failed(late, ErrorCode::Expired, ENDED);
}

#[tokio::test]
async fn gives_up_when_claude_does_not_finish_within_90_seconds_of_the_code() {
    let pc = pc().await;
    pc.claude.answer(Answer::Waits);
    let signal = CancellationToken::new();
    let started = pc.dispatch(START, json!({}), &signal).await.unwrap();
    let attempt = started["attemptId"].as_str().unwrap();
    let folder = pc.folder();
    let login = pc.login(0);
    let clock = async {
        eventually("the code is typed", || login.typed().ends_with('\n')).await;
        tokio::time::pause();
        tokio::time::advance(Duration::from_secs(85)).await;
        settle().await;
        assert_eq!(pc.claude.kills(), 0);
        tokio::time::advance(Duration::from_secs(10)).await;
    };
    let (result, ()) = tokio::join!(pc.dispatch(COMPLETE, completion(attempt), &signal), clock);
    failed(result, ErrorCode::Expired, TOO_SLOW);
    assert_eq!(pc.claude.kills(), 1);
    assert!(!folder.exists());
}

#[tokio::test]
async fn closing_the_connection_that_started_it_ends_the_sign_in() {
    let mut pc = pc().await;
    pc.start().await;
    let folder = pc.folder();
    let mut second = connect(pc.server.port()).await;
    second.hello("t").await;
    std::mem::replace(&mut pc.client, second).close().await;
    eventually("the folder goes", || !folder.exists()).await;
    assert_eq!(pc.claude.kills(), 1);
    assert_eq!(pc.runs("auth logout").len(), 1);
    pc.start().await;
}

#[tokio::test]
async fn a_disconnect_while_claude_is_busy_with_the_code_ends_the_sign_in() {
    let pc = pc().await;
    pc.claude.answer(Answer::Waits);
    let starter = CancellationToken::new();
    let started = pc.dispatch(START, json!({}), &starter).await.unwrap();
    let attempt = started["attemptId"].as_str().unwrap();
    let folder = pc.folder();
    let login = pc.login(0);
    let drop_it = async {
        eventually("the code is typed", || login.typed().ends_with('\n')).await;
        starter.cancel();
    };
    let other = CancellationToken::new();
    let (result, ()) = tokio::join!(pc.dispatch(COMPLETE, completion(attempt), &other), drop_it);
    failed(result, ErrorCode::Expired, ENDED);
    assert_eq!(pc.claude.kills(), 1);
    assert!(!folder.exists());
}

#[tokio::test]
async fn a_disconnect_before_the_link_arrives_ends_the_sign_in() {
    let pc = pc().await;
    pc.claude.script(Script {
        prints: Vec::new(),
        ..Script::default()
    });
    let signal = CancellationToken::new();
    let drop_it = async {
        eventually("the login starts", || pc.claude.logins() == 1).await;
        signal.cancel();
    };
    let (result, ()) = tokio::join!(pc.dispatch(START, json!({}), &signal), drop_it);
    failed(result, ErrorCode::Expired, ENDED);
    assert_eq!(pc.claude.kills(), 1);
    assert!(!pc.folder().exists());
}

#[tokio::test]
async fn inside_a_worker_the_sign_in_runs_in_the_workers_copy_and_both_folders_go_together() {
    let worker = TempRoot::new();
    let claude = Claude {
        worker: Some(worker.0.clone()),
        ..Claude::new()
    };
    let mut pc = pc_with(claude).await;
    pc.claude.status("claude-main", signed_in(EMAIL));
    let attempt = pc.start().await;
    let mapped = pc.folder();
    assert_eq!(mapped.parent(), Some(worker.0.join("accounts").as_path()));
    let name = mapped.file_name().unwrap().to_string_lossy().into_owned();
    let owner = pc.accounts_dir().join(name.trim_start_matches("mapped-"));
    assert!(owner.join(MARKER).is_file());
    keeps_to(&pc.login(0).env, &mapped);
    quiet(&pc.login(0).env);
    assert_eq!(pc.complete(&attempt).await, duplicate_main());
    keeps_to(&pc.runs("auth logout")[0], &mapped);
    assert!(!mapped.exists());
    assert!(!owner.exists());

    // An added account's row names the owner's folder, which maps to the copy Claude signed in to.
    pc.claude
        .status("claude-main", signed_in("owner@example.test"));
    let attempt = pc.start().await;
    let mapped = pc.folder();
    let added = pc.complete(&attempt).await;
    let id = added["account"]["id"].as_str().unwrap();
    assert_eq!(pc.row(id).folder, text(&pc.accounts_dir().join(id)));
    assert!(mapped.join(".credentials.json").is_file());
}

#[tokio::test]
async fn a_worker_that_cannot_prove_the_whole_login_is_gone_keeps_the_folder() {
    let mut pc = pc().await;
    pc.claude.unproven.store(true, Ordering::SeqCst);
    let attempt = pc.start().await;
    let folder = pc.folder();
    pc.refused(
        CANCEL,
        json!({ "attemptId": attempt }),
        "bad_state",
        STILL_RUNNING,
    )
    .await;
    assert!(folder.join(MARKER).is_file());
    assert!(pc.runs("auth logout").is_empty());
}

#[tokio::test]
async fn a_launch_the_worker_could_not_end_keeps_its_folder() {
    let mut pc = pc().await;
    pc.claude.unended_launch.store(true, Ordering::SeqCst);
    pc.refused(START, json!({}), "unavailable", NO_LINK).await;
    let kept: Vec<PathBuf> = std::fs::read_dir(pc.accounts_dir())
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .filter(|folder| folder.join(MARKER).is_file())
        .collect();
    assert_eq!(kept.len(), 1);
    assert!(pc.runs("auth logout").is_empty());
}

/// A protection pass: the account folders it covered, and how many logins had started by then.
type Covered = (Vec<PathBuf>, usize);

/// A Codex agent must not be able to read the new login, and its folder has no account row until Claude says who it is.
#[tokio::test]
async fn the_new_folder_is_protected_before_claude_signs_in_to_it() {
    let mut pc = pc().await;
    let passes: Arc<Mutex<Vec<Covered>>> = Arc::default();
    let record = {
        let (passes, claude) = (Arc::clone(&passes), Arc::clone(&pc.claude));
        Arc::new(
            move |_: &ProtectedPaths, _: &[_], accounts: Option<&[ProtectedAccount]>| {
                let folders = accounts
                    .unwrap_or_default()
                    .iter()
                    .map(|account| account.folder.clone())
                    .collect();
                passes.lock().unwrap().push((folders, claude.logins()));
                Protection::Ready
            },
        )
    };
    let rows = Arc::new(|db: &rusqlite::Connection| {
        Ok(list_accounts(db, false)?
            .into_iter()
            .map(|account| ProtectedAccount {
                id: account.id,
                provider: account.provider,
                folder: PathBuf::from(account.folder),
            })
            .collect())
    });
    pc.context
        .accounts
        .attach_protection(FolderProtection::with_pass(
            ProtectedPaths::new(&pc.root.0),
            pc.context.db.clone(),
            rows,
            Protection::Ready,
            record,
        ));
    let attempt = pc.start().await;
    let folder = pc.folder();
    assert!(
        passes
            .lock()
            .unwrap()
            .iter()
            .any(|(folders, logins)| *logins == 0 && folders.contains(&folder))
    );
    pc.ok(CANCEL, json!({ "attemptId": attempt })).await;
    // Once the folder is gone a last pass no longer expects it.
    let last = passes.lock().unwrap().last().unwrap().0.clone();
    assert!(!last.contains(&folder), "{last:?}");
}

#[tokio::test]
async fn startup_signs_out_and_removes_pending_folders_no_account_owns() {
    let pc = pc().await;
    let accounts = pc.accounts_dir();
    let (orphan, owned, plain) = (
        accounts.join("orphan"),
        accounts.join("claude-main"),
        accounts.join("not-pending"),
    );
    let outside = TempRoot::new();
    std::fs::write(outside.0.join("keep.txt"), "kept").unwrap();
    for folder in [&orphan, &plain] {
        std::fs::create_dir_all(folder).unwrap();
        std::fs::write(folder.join(".credentials.json"), CREDENTIALS).unwrap();
    }
    for folder in [&orphan, &owned] {
        std::fs::write(folder.join(MARKER), "").unwrap();
    }
    common::junction(&outside.0, &orphan.join("inner"));
    pc.context.accounts.sweep_remote_sign_ins().await;
    assert!(!orphan.exists());
    assert!(owned.is_dir() && !owned.join(MARKER).exists());
    assert!(plain.join(".credentials.json").is_file());
    assert!(outside.0.join("keep.txt").is_file());
    let logouts = pc.runs("auth logout");
    assert_eq!(logouts.len(), 1);
    keeps_to(&logouts[0], &orphan);
}

#[tokio::test]
async fn the_sweep_keeps_a_folder_it_could_not_sign_out() {
    let pc = pc().await;
    pc.claude
        .logout(output(Some(1), "", "Couldn't log out: synthetic\n"));
    let orphan = pc.accounts_dir().join("orphan");
    std::fs::create_dir_all(&orphan).unwrap();
    std::fs::write(orphan.join(MARKER), "").unwrap();
    pc.context.accounts.sweep_remote_sign_ins().await;
    assert_eq!(pc.runs("auth logout").len(), 1);
    assert!(orphan.join(MARKER).is_file());
}

#[tokio::test]
async fn the_sweep_never_follows_a_linked_account_folder() {
    let pc = pc().await;
    let outside = TempRoot::new();
    std::fs::write(outside.0.join(MARKER), "").unwrap();
    std::fs::write(outside.0.join("keep.txt"), "kept").unwrap();
    common::junction(&outside.0, &pc.accounts_dir().join("linked"));
    // A real leftover beside it is swept.
    let orphan = pc.accounts_dir().join("orphan");
    std::fs::create_dir_all(&orphan).unwrap();
    std::fs::write(orphan.join(MARKER), "").unwrap();
    pc.context.accounts.sweep_remote_sign_ins().await;
    assert!(!orphan.exists());
    assert!(outside.0.join(MARKER).is_file());
    assert!(outside.0.join("keep.txt").is_file());
    let logouts = pc.runs("auth logout");
    assert_eq!(logouts.len(), 1);
    keeps_to(&logouts[0], &orphan);
}

#[tokio::test]
async fn shutting_down_stops_the_login_and_leaves_its_folder_for_the_next_start() {
    let mut pc = pc().await;
    pc.start().await;
    let folder = pc.folder();
    pc.context.accounts.close_remote_sign_in().await;
    assert_eq!(pc.claude.kills(), 1);
    assert!(folder.join(MARKER).is_file());
    assert!(pc.runs("auth logout").is_empty());
    pc.refused(START, json!({}), "bad_state", "Tjommie is stopping.")
        .await;
    pc.context.accounts.sweep_remote_sign_ins().await;
    assert!(!folder.exists());
}

/// The daemon sweeps as it starts, before it answers: a folder an account owns only loses its marker.
#[tokio::test]
async fn the_daemon_sweeps_pending_folders_as_it_starts() {
    let token = common::token();
    let mut first = launch(&["--token-stdin"], TempRoot::new(), &[]);
    first.write(&format!("{token}\n")).await;
    first.ready().await;
    first.close_stdin();
    assert_eq!(first.exited().await.code(), Some(0));
    let root = first.root;
    let marker = root.0.join("accounts").join("claude-main").join(MARKER);
    std::fs::write(&marker, "").unwrap();
    let mut second = launch(&["--token-stdin"], root, &[]);
    second.write(&format!("{token}\n")).await;
    second.ready().await;
    assert!(!marker.exists());
    assert!(marker.parent().unwrap().is_dir());
}
