//! "Use this Mac's Claude account" (`accounts.*RemoteClaudeSignIn`): a Claude subscription signed in on this computer
//! while another device opens the page and sends the pasted code back. Claude Code does the signing in. Tjommie types
//! the code into it, asks it who signed in and adds the account. No token or credential file is read, and neither the
//! code nor anything Claude Code prints is logged or returned.
//!
//! One attempt at a time, run by its own task from the new folder to the account or the clean-up, so it ends the same
//! way whoever is still waiting for an answer. Its folder is the account's final folder, marked as pending until the
//! account has a row. A marked folder with no row belongs to nobody: the next start signs it out and removes it.

use std::io;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use futures_util::future::join_all;
use protocol::ErrorCode;
use protocol::accounts::{
    AccountInfo, AccountKind, RemoteClaudeSignIn, RemoteClaudeSignInAttempt,
    RemoteClaudeSignInCompletion, RemoteClaudeSignInOutcome, RemoteClaudeSignInRequest,
    RemoteSignInMode, claude_sign_in_state,
};
use protocol::model::{Provider, ProviderSetup};
use protocol::wire::Empty;
use serde_json::Value;
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};
use tokio::sync::{mpsc, oneshot};
use tokio::task::JoinHandle;
use tokio::time::{sleep, timeout};
use tokio_util::sync::CancellationToken;

use crate::account_handlers::Accounts;
use crate::accounts_store::{
    AccountInput, StoredAccount, create_account, label_problem, list_accounts,
};
use crate::cli::{
    BoxFuture, ChildExit, CliCommand, CliExit, CliOutput, Env, KillTree, LaunchOptions, Retirement,
    is_worker_termination, wait_for_cli_exit,
};
use crate::ids::new_id;
use crate::server::{RequestContext, RpcError};
use crate::setup::Account;

/// Marks a sign-in's folder until an account owns it.
const PENDING_MARKER: &str = ".tjommie-pending";
/// How long `claude auth login` has to print its link.
const LINK_TIMEOUT: Duration = Duration::from_secs(30);
/// How long the person has to come back with the code.
const CODE_TIMEOUT: Duration = Duration::from_secs(10 * 60);
/// How long Claude Code has to finish once it has the code.
const FINISH_TIMEOUT: Duration = Duration::from_secs(90);
/// For `claude auth status` and `claude auth logout`.
const RUN_TIMEOUT: Duration = Duration::from_secs(20);
/// How long the rest of the error output is waited for once the login has ended.
const ERRORS_TIMEOUT: Duration = Duration::from_secs(2);
/// How much of the login's output is searched for the link, and how much of the end of its error output is kept.
const OUTPUT_LIMIT: usize = 64 * 1024;

// What Claude Code 2.1.335 prints.
const LINK_FOLLOWS: &str = "If the browser didn't open, visit:";
const CODE_REFUSED: &str = "That code wasn't accepted";
const REVOKE_UNCONFIRMED: &str = "confirm the login was revoked";

/// On top of the account's own environment: Claude Code prints the whole link and opens no browser on this computer.
const REMOTE_ENV: [(&str, &str); 2] = [("BROWSER", "true"), ("CLAUDE_CODE_FULL_SIGN_IN_LINK", "1")];

/// Every refusal these methods choose themselves. A client tells them apart by code and message. None is
/// `unknown_method` or `bad_params`, which a client could read as an older Tjommie on the PC.
#[derive(Debug, Clone, Copy)]
enum Refusal {
    NotWholeCode,
    OtherSignInsCode,
    CodeRefused,
    DidNotFinish,
    NoLink,
    AlreadyOpen,
    Checking,
    Ended,
    NoEmail,
    CannotCompare,
    NotInstalled,
    StillRunning,
    Stuck,
    TooSlow,
    Stopping,
}

impl From<Refusal> for RpcError {
    fn from(refusal: Refusal) -> Self {
        use ErrorCode::{BadState, Busy, Expired, NotInstalled, Unavailable};
        let (code, message) = match refusal {
            Refusal::NotWholeCode => (
                BadState,
                "That doesn't look like the whole sign-in code. Copy all of it from the browser page, then paste it again.",
            ),
            Refusal::OtherSignInsCode => (
                BadState,
                "That code is from a different sign-in. Use the code from the page Tjommie just opened, then paste it again.",
            ),
            Refusal::CodeRefused => (
                BadState,
                "Claude didn't accept that code. Start the sign-in again to get a new one.",
            ),
            Refusal::DidNotFinish => (
                BadState,
                "Claude sign-in didn't finish on your PC. Try again, or sign in on the PC instead.",
            ),
            Refusal::NoLink => (
                Unavailable,
                "Claude Code on your PC didn't give a sign-in link Tjommie recognises. Update Claude Code, or sign in on the PC instead.",
            ),
            Refusal::AlreadyOpen => (
                Busy,
                "Another Claude sign-in for your PC is already open. Finish or cancel it, then try again.",
            ),
            Refusal::Checking => (
                Busy,
                "Tjommie is already checking that code. Wait a moment.",
            ),
            Refusal::Ended => (
                Expired,
                "That sign-in has ended or timed out. Start it again.",
            ),
            Refusal::NoEmail => (
                Unavailable,
                "Claude didn't say which account that was, so Tjommie didn't add it. Sign in on the PC instead.",
            ),
            Refusal::CannotCompare => (
                Unavailable,
                "Tjommie couldn't check the other Claude accounts on your PC, so nothing was added. Try again.",
            ),
            Refusal::NotInstalled => (
                NotInstalled,
                "Claude Code isn't installed on your PC. Install it there, then try again.",
            ),
            Refusal::StillRunning => (
                BadState,
                "Tjommie couldn't close the sign-in on your PC. Try cancelling again.",
            ),
            Refusal::Stuck => (
                Busy,
                "Tjommie couldn't close an earlier Claude sign-in on your PC. Restart Tjommie there, then try again.",
            ),
            Refusal::TooSlow => (
                Expired,
                "Claude took too long to finish signing in on your PC. Start the sign-in again.",
            ),
            Refusal::Stopping => (BadState, "Tjommie is stopping."),
        };
        RpcError::new(code, message)
    }
}

/// The one remote sign-in that can be open. Cloning shares it.
#[derive(Clone, Default)]
pub(crate) struct RemoteSignIn(Arc<Mutex<Slot>>);

#[derive(Default)]
struct Slot {
    /// Set for good as Tjommie stops.
    stopping: bool,
    open: Option<Open>,
}

struct Open {
    attempt: String,
    /// Its login would not die: only finishing it off frees the slot.
    stuck: bool,
    commands: mpsc::UnboundedSender<Command>,
}

/// A request to the open sign-in's task.
enum Command {
    Complete {
        completion: RemoteClaudeSignInCompletion,
        reply: Completed,
    },
    Cancel {
        reply: Cancelled,
    },
    /// Tjommie is stopping.
    Stop {
        done: oneshot::Sender<()>,
    },
}

type Started = oneshot::Sender<Result<RemoteClaudeSignIn, RpcError>>;
type Completed = oneshot::Sender<Result<RemoteClaudeSignInOutcome, RpcError>>;
type Cancelled = oneshot::Sender<Result<(), RpcError>>;

impl RemoteSignIn {
    fn slot(&self) -> MutexGuard<'_, Slot> {
        lock(&self.0)
    }

    /// Where to send requests about `attempt`, while it is open.
    fn commands(&self, attempt: &str) -> Result<mpsc::UnboundedSender<Command>, RpcError> {
        let slot = self.slot();
        let open = slot.open.as_ref().filter(|open| open.attempt == attempt);
        open.map(|open| open.commands.clone())
            .ok_or_else(|| Refusal::Ended.into())
    }

    fn release(&self, attempt: &str) {
        let mut slot = self.slot();
        if slot
            .open
            .as_ref()
            .is_some_and(|open| open.attempt == attempt)
        {
            slot.open = None;
        }
    }

    fn mark_stuck(&self, attempt: &str) {
        let mut slot = self.slot();
        if let Some(open) = slot.open.as_mut().filter(|open| open.attempt == attempt) {
            open.stuck = true;
        }
    }

    /// Refuses new sign-ins for good, and says where to reach the open one.
    fn stop(&self) -> Option<mpsc::UnboundedSender<Command>> {
        let mut slot = self.slot();
        slot.stopping = true;
        slot.open.as_ref().map(|open| open.commands.clone())
    }
}

/// A sign-in's folder: Tjommie's own, and the one `claude` sees, which inside a worker is the worker's copy.
struct Folder {
    id: String,
    owner: PathBuf,
    mapped: PathBuf,
}

/// One `claude auth login`, with what is needed to undo it.
struct Login {
    folder: Folder,
    command: CliCommand,
    env: Env,
    /// Open until the login has ended: end of input would abort it.
    stdin: Option<Box<dyn AsyncWrite + Send + Unpin>>,
    exit: ChildExit,
    kill_tree: KillTree,
    retirement: Option<Retirement>,
    /// The end of what it wrote to stderr, and the task still reading it.
    errors: Arc<Mutex<Vec<u8>>>,
    reading_errors: JoinHandle<()>,
}

impl Login {
    /// Ends the login: kills it if it still runs, then waits for it and for a worker's proof that its whole tree has
    /// gone. `false` when it may still be running.
    async fn stop(&mut self) -> bool {
        if self.exit.status().is_none() && (self.kill_tree)().await.is_err() {
            return false;
        }
        if wait_for_cli_exit(&self.exit, self.retirement.as_ref())
            .await
            .is_err()
        {
            return false;
        }
        self.stdin = None;
        true
    }

    /// Types `line` in and waits for the login to end. `true` when it ended well.
    async fn finish(&mut self, line: &str) -> bool {
        let Some(stdin) = &mut self.stdin else {
            return false;
        };
        if stdin.write_all(line.as_bytes()).await.is_err() || stdin.flush().await.is_err() {
            return false;
        }
        wait_for_cli_exit(&self.exit, self.retirement.as_ref())
            .await
            .is_ok()
            && matches!(
                self.exit.status(),
                Some(CliExit::Exited { code: Some(0), .. })
            )
    }
}

/// What Claude Code and the other accounts say about a login that was given its code.
enum Verdict {
    New,
    Have { id: String, label: String },
}

/// What `claude auth status --json` says about one folder.
enum Identity {
    /// Signed in, with the email as accounts are compared.
    Named {
        email: String,
        claude_ai: bool,
    },
    Unnamed {
        claude_ai: bool,
    },
    SignedOut,
    Unreadable,
}

fn identity(output: &io::Result<CliOutput>) -> Identity {
    let Ok(output) = output else {
        return Identity::Unreadable;
    };
    let status: Value = serde_json::from_str(&output.stdout).unwrap_or_default();
    let Some(logged_in) = status["loggedIn"].as_bool() else {
        return Identity::Unreadable;
    };
    let method = status["authMethod"].as_str().unwrap_or_default();
    let signed_in = logged_in && !matches!(method, "api_key" | "api_key_helper" | "third_party");
    match (output.code, signed_in) {
        (Some(0 | 1), false) => Identity::SignedOut,
        (Some(0), true) => {
            let claude_ai = method == "claude.ai";
            match status["email"].as_str().and_then(normalised) {
                Some(email) => Identity::Named { email, claude_ai },
                None => Identity::Unnamed { claude_ai },
            }
        }
        _ => Identity::Unreadable,
    }
}

/// An email as accounts are compared: trimmed and in lower case. `None` when nothing is left.
fn normalised(email: &str) -> Option<String> {
    let email = email.trim().to_lowercase();
    (!email.is_empty()).then_some(email)
}

/// The email an account's last check saw.
fn checked_email(setup: ProviderSetup) -> Option<String> {
    match setup {
        ProviderSetup::Claude(fields) => fields.account.as_deref().and_then(normalised),
        ProviderSetup::Codex(_) => None,
    }
}

fn subscription(id: &str, folder: String) -> Account {
    Account {
        id: id.into(),
        provider: Provider::Claude,
        kind: AccountKind::Subscription,
        label: String::new(),
        folder,
    }
}

/// The account store's name rule, answered with a code of its own.
fn check_label(label: &str) -> Result<(), RpcError> {
    match label_problem(label) {
        Some(problem) => Err(RpcError::new(ErrorCode::BadState, problem)),
        None => Ok(()),
    }
}

/// What to type into the login for `completion`. A refusal here types nothing and leaves the attempt open.
fn code_line(completion: &RemoteClaudeSignInCompletion, state: &str) -> Result<String, RpcError> {
    check_label(&completion.label)?;
    let (code, theirs) = completion.code.parts().ok_or(Refusal::NotWholeCode)?;
    if theirs != state {
        return Err(Refusal::OtherSignInsCode.into());
    }
    Ok(format!("{code}#{theirs}\n"))
}

/// `text` without terminal escape sequences, which can wrap the link (OSC 8) or colour it. An unfinished one takes the
/// rest with it, until more arrives.
fn without_escapes(text: &str) -> String {
    let mut plain = String::with_capacity(text.len());
    let mut rest = text.chars();
    while let Some(next) = rest.next() {
        if next != '\u{1b}' {
            plain.push(next);
            continue;
        }
        match rest.next() {
            // An operating system command ends at BEL, or at ESC and a backslash.
            Some(']') => {
                if rest.find(|c| matches!(c, '\u{7}' | '\u{1b}')) == Some('\u{1b}') {
                    rest.next();
                }
            }
            // A control sequence ends at its first character from `@` to `~`.
            Some('[') => {
                rest.find(|c| ('@'..='~').contains(c));
            }
            _ => {}
        }
    }
    plain
}

/// The whole line after Claude Code's "If the browser didn't open, visit:", once its line end has arrived.
fn line_after_the_words(output: &[u8]) -> Option<String> {
    let text = without_escapes(&String::from_utf8_lossy(output));
    let mut lines = text
        .split_inclusive('\n')
        .filter_map(|line| line.strip_suffix('\n'))
        .map(|line| line.strip_suffix('\r').unwrap_or(line));
    lines.find(|line| *line == LINK_FOLLOWS)?;
    lines.next().map(str::to_string)
}

/// Reads until the line with the link has arrived: the link and its `state`. `None` when the output ends or passes the
/// limit first, or that line isn't a sign-in page Tjommie recognises. Nothing else in the output is tried.
async fn read_link(output: &mut (impl AsyncRead + Unpin)) -> Option<(String, String)> {
    let mut read = Vec::new();
    let mut chunk = [0u8; 4096];
    while read.len() < OUTPUT_LIMIT {
        let count = output
            .read(&mut chunk)
            .await
            .ok()
            .filter(|count| *count > 0)?;
        read.extend_from_slice(&chunk[..count]);
        if let Some(link) = line_after_the_words(&read[..read.len().min(OUTPUT_LIMIT)]) {
            return claude_sign_in_state(&link).map(|state| (link, state));
        }
    }
    None
}

/// Reads `output` to its end, keeping the last of it.
async fn keep_end(mut output: Box<dyn AsyncRead + Send + Unpin>, end: Arc<Mutex<Vec<u8>>>) {
    let mut chunk = [0u8; 4096];
    while let Ok(count @ 1..) = output.read(&mut chunk).await {
        let mut end = lock(&end);
        end.extend_from_slice(&chunk[..count]);
        let excess = end.len().saturating_sub(OUTPUT_LIMIT);
        end.drain(..excess);
    }
}

/// Each account folder marked as pending, with its name. Links are not followed.
pub(crate) fn pending_folders(accounts_dir: &Path) -> Vec<(String, PathBuf)> {
    let Ok(entries) = std::fs::read_dir(accounts_dir) else {
        return Vec::new();
    };
    entries
        .filter_map(Result::ok)
        .filter(|entry| entry.file_type().is_ok_and(|kind| kind.is_dir()))
        .filter(|entry| entry.path().join(PENDING_MARKER).is_file())
        .filter_map(|entry| Some((entry.file_name().into_string().ok()?, entry.path())))
        .collect()
}

/// Removes a sign-in's folders without following a link. The marker goes last, so a removal that stops part way is
/// swept again.
fn remove_folders(folder: &Folder) -> io::Result<()> {
    if folder.mapped != folder.owner {
        gone(std::fs::remove_dir_all(&folder.mapped))?;
    }
    let kind = match std::fs::symlink_metadata(&folder.owner) {
        Ok(found) => found.file_type(),
        Err(error) => return gone(Err(error)),
    };
    if !kind.is_dir() {
        return remove_entry(&folder.owner, kind);
    }
    for entry in std::fs::read_dir(&folder.owner)? {
        let entry = entry?;
        if entry.file_name().to_str() != Some(PENDING_MARKER) {
            remove_entry(&entry.path(), entry.file_type()?)?;
        }
    }
    gone(std::fs::remove_file(folder.owner.join(PENDING_MARKER)))?;
    std::fs::remove_dir(&folder.owner)
}

fn remove_entry(path: &Path, kind: std::fs::FileType) -> io::Result<()> {
    if kind.is_dir() {
        std::fs::remove_dir_all(path)
    } else {
        // A link to a folder is removed as a folder. Neither kind of removal follows it.
        std::fs::remove_file(path).or_else(|_| std::fs::remove_dir(path))
    }
}

fn gone(removed: io::Result<()>) -> io::Result<()> {
    match removed {
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(()),
        other => other,
    }
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

fn text(path: &Path) -> String {
    path.to_string_lossy().into_owned()
}

impl Accounts {
    /// Starts `claude auth login` in a new account folder and answers with the page to open elsewhere. The sign-in ends
    /// with the connection that started it.
    pub async fn start_remote_claude_sign_in(
        &self,
        request: RemoteClaudeSignInRequest,
        caller: Option<RequestContext>,
    ) -> Result<RemoteClaudeSignIn, RpcError> {
        if let Some(label) = &request.label {
            check_label(label)?;
        }
        let command = self
            .setup
            .cli()
            .find_cli(Provider::Claude)
            .ok_or(Refusal::NotInstalled)?;
        let (id, commands) = self.claim_remote_sign_in().await?;
        let attempt = Attempt {
            accounts: self.clone(),
            id,
            starter: caller.map(|caller| caller.signal).unwrap_or_default(),
            commands,
        };
        let (started, answer) = oneshot::channel();
        tokio::spawn(attempt.run(command, started));
        answer.await.unwrap_or_else(|_| Err(Refusal::Ended.into()))
    }

    /// Types the pasted code into the open sign-in, then adds the account it signed in to, unless Tjommie has it.
    pub async fn complete_remote_claude_sign_in(
        &self,
        completion: RemoteClaudeSignInCompletion,
    ) -> Result<RemoteClaudeSignInOutcome, RpcError> {
        let commands = self.remote.commands(&completion.attempt_id)?;
        let (reply, answer) = oneshot::channel();
        // A sign-in that has just ended drops the request, and with it the reply.
        let _ = commands.send(Command::Complete { completion, reply });
        answer.await.unwrap_or_else(|_| Err(Refusal::Ended.into()))
    }

    pub async fn cancel_remote_claude_sign_in(
        &self,
        attempt: RemoteClaudeSignInAttempt,
    ) -> Result<Empty, RpcError> {
        let commands = self.remote.commands(&attempt.attempt_id)?;
        let (reply, answer) = oneshot::channel();
        let _ = commands.send(Command::Cancel { reply });
        answer
            .await
            .unwrap_or_else(|_| Err(Refusal::Ended.into()))?;
        Ok(Empty {})
    }

    /// Stops any sign-in in progress as Tjommie stops. Its folder stays, marked, for the next start to sweep.
    pub async fn close_remote_sign_in(&self) {
        let Some(commands) = self.remote.stop() else {
            return;
        };
        let (done, stopped) = oneshot::channel();
        if commands.send(Command::Stop { done }).is_ok() {
            // An error means the sign-in ended by itself.
            let _ = stopped.await;
        }
    }

    /// Signs out and removes the sign-in folders that no account owns, left by a daemon that stopped part way. The
    /// folders are listed during the call, which must come before a new sign-in can start; the future does the rest.
    pub fn sweep_remote_sign_ins(&self) -> BoxFuture<'static, ()> {
        let mut unowned = Vec::new();
        let rows = list_accounts(&self.db(), true);
        match rows {
            Ok(rows) => {
                for (id, owner) in pending_folders(&self.accounts_dir) {
                    if rows.iter().any(|row| row.id == id) {
                        // Tjommie stopped between adding the account and removing the marker.
                        let _ = std::fs::remove_file(owner.join(PENDING_MARKER));
                    } else {
                        unowned.push(self.sign_in_folder(id));
                    }
                }
            }
            Err(_) => eprintln!(
                "Unfinished Claude sign-ins could not be checked. Tjommie will try again when it next starts."
            ),
        }
        let accounts = self.clone();
        Box::pin(async move {
            for folder in unowned {
                accounts.sweep(folder).await;
            }
        })
    }

    async fn sweep(&self, folder: Folder) {
        // Without the folder `claude` sees, nothing ever signed in there.
        if folder.mapped.exists() {
            let Some(command) = self.setup.cli().find_cli(Provider::Claude) else {
                return;
            };
            let env = self.remote_env(&folder);
            if self.sign_out(&command, &env).await.is_none() {
                eprintln!(
                    "An unfinished Claude sign-in could not be signed out. Tjommie will try again when it next starts."
                );
                return;
            }
        }
        self.remove_pending(&folder).await;
    }

    /// Takes the one sign-in slot, first finishing off an earlier login that would not die.
    async fn claim_remote_sign_in(
        &self,
    ) -> Result<(String, mpsc::UnboundedReceiver<Command>), RpcError> {
        let id = new_id();
        let (commands, received) = mpsc::unbounded_channel();
        let mut retried = false;
        loop {
            let stuck = {
                let mut slot = self.remote.slot();
                if slot.stopping {
                    return Err(Refusal::Stopping.into());
                }
                match &slot.open {
                    None => {
                        slot.open = Some(Open {
                            attempt: id.clone(),
                            stuck: false,
                            commands,
                        });
                        return Ok((id, received));
                    }
                    Some(open) if !open.stuck => return Err(Refusal::AlreadyOpen.into()),
                    Some(_) if retried => return Err(Refusal::Stuck.into()),
                    Some(open) => open.commands.clone(),
                }
            };
            retried = true;
            let (reply, answer) = oneshot::channel();
            let _ = stuck.send(Command::Cancel { reply });
            if matches!(answer.await, Ok(Err(_))) {
                return Err(Refusal::Stuck.into());
            }
        }
    }

    fn sign_in_folder(&self, id: String) -> Folder {
        let owner = self.accounts_dir.join(&id);
        let mapped = self.setup.cli().provider_account_folder(&text(&owner));
        Folder {
            id,
            owner,
            mapped: PathBuf::from(mapped),
        }
    }

    /// The environment of everything `claude` is asked about a sign-in from another device.
    fn remote_env(&self, folder: &Folder) -> Env {
        let account = subscription(&folder.id, text(&folder.owner));
        let mut env = self.setup.account_env(&account);
        env.retain(|key, _| {
            !REMOTE_ENV
                .iter()
                .any(|(name, _)| key.eq_ignore_ascii_case(name))
        });
        env.extend(REMOTE_ENV.map(|(name, value)| (name.to_string(), value.to_string())));
        env
    }

    /// Makes the new account's folder, protected and prepared like any account's, and starts `claude auth login` in it.
    /// On failure nothing is left, unless a worker can't say that its launch has ended.
    async fn launch_login(
        &self,
        command: CliCommand,
    ) -> Result<(Login, Box<dyn AsyncRead + Send + Unpin>), RpcError> {
        let folder = self.sign_in_folder(new_id());
        let env = match self.prepare_sign_in(&folder).await {
            Ok(env) => env,
            Err(error) => {
                self.remove_pending(&folder).await;
                return Err(error);
            }
        };
        let args = vec!["auth".into(), "login".into(), "--claudeai".into()];
        let options = LaunchOptions {
            cwd: text(&folder.mapped),
            env: env.clone(),
            claude_api_key: None,
        };
        let child = match self.setup.cli().launch(&command, args, options).await {
            Ok(child) => child,
            Err(error) => {
                // A launch the worker couldn't end may still be running: its folder is left for the next start.
                if !is_worker_termination(&error) {
                    self.remove_pending(&folder).await;
                }
                return Err(Refusal::NoLink.into());
            }
        };
        let errors = Arc::default();
        let reading_errors = tokio::spawn(keep_end(child.stderr, Arc::clone(&errors)));
        let login = Login {
            folder,
            command,
            env,
            stdin: Some(child.stdin),
            exit: child.exit,
            kill_tree: child.kill_tree,
            retirement: child.retirement,
            errors,
            reading_errors,
        };
        Ok((login, child.stdout))
    }

    async fn prepare_sign_in(&self, folder: &Folder) -> Result<Env, RpcError> {
        let failed = |_: io::Error| RpcError::from(Refusal::DidNotFinish);
        std::fs::create_dir_all(&folder.owner).map_err(failed)?;
        std::fs::write(folder.owner.join(PENDING_MARKER), "").map_err(failed)?;
        // The Codex read protection covers the folder from here, before it can hold a login.
        self.protect(true, None).await?;
        let account = subscription(&folder.id, text(&folder.owner));
        self.setup
            .prepare_account_folder(&account, &self.root)
            .map_err(failed)?;
        Ok(self.remote_env(folder))
    }

    /// Types the code into the login, waits for it to end, and finds out who signed in.
    async fn judge(&self, login: &mut Login, line: String) -> Result<Verdict, RpcError> {
        let ended_well = timeout(FINISH_TIMEOUT, login.finish(&line))
            .await
            .map_err(|_| Refusal::TooSlow)?;
        if !ended_well {
            let _ = timeout(ERRORS_TIMEOUT, &mut login.reading_errors).await;
            let refused = String::from_utf8_lossy(&lock(&login.errors)).contains(CODE_REFUSED);
            let refusal = if refused {
                Refusal::CodeRefused
            } else {
                Refusal::DidNotFinish
            };
            return Err(refusal.into());
        }
        let args = ["auth".to_string(), "status".to_string()];
        let status = self
            .setup
            .cli()
            .run_cli(&login.command, &args, &login.env, RUN_TIMEOUT)
            .await;
        let email = match identity(&status) {
            Identity::Named {
                email,
                claude_ai: true,
            } => email,
            Identity::Unnamed { claude_ai: true } => return Err(Refusal::NoEmail.into()),
            _ => return Err(Refusal::DidNotFinish.into()),
        };
        Ok(match self.same_account(&login.command, &email).await? {
            Some((id, label)) => Verdict::Have { id, label },
            None => Verdict::New,
        })
    }

    /// The Claude subscription Tjommie already has for `email`: its id and name. Only emails are compared. An account
    /// that can't be asked who it is fails the whole check unless another one matches. One that is signed out is
    /// compared by the email its last check saw, if any.
    async fn same_account(
        &self,
        command: &CliCommand,
        email: &str,
    ) -> Result<Option<(String, String)>, RpcError> {
        let subscriptions: Vec<StoredAccount> = list_accounts(&self.db(), false)?
            .into_iter()
            .filter(|account| {
                account.provider == Provider::Claude && account.kind == AccountKind::Subscription
            })
            .collect();
        // What was seen last is read first: the status asked now no longer names a signed-out account.
        let others: Vec<(StoredAccount, Option<String>, Env)> = subscriptions
            .into_iter()
            .map(|account| {
                let info = self.runtime.info(&account.id).ok();
                let seen = info.and_then(|info| info.setup).and_then(checked_email);
                let env = self
                    .setup
                    .account_env(&subscription(&account.id, account.folder.clone()));
                (account, seen, env)
            })
            .collect();
        let args = ["auth".to_string(), "status".to_string()];
        let mut asked = Vec::new();
        for (_, _, env) in &others {
            asked.push(self.setup.cli().run_cli(command, &args, env, RUN_TIMEOUT));
        }
        let statuses = join_all(asked).await;
        let mut unasked = false;
        for ((account, seen, _), status) in others.iter().zip(&statuses) {
            let theirs = match identity(status) {
                Identity::Named { email, .. } => Some(email),
                Identity::SignedOut => seen.clone(),
                Identity::Unnamed { .. } | Identity::Unreadable => {
                    unasked = true;
                    None
                }
            };
            if theirs.as_deref() == Some(email) {
                return Ok(Some((account.id.clone(), account.label.clone())));
            }
        }
        if unasked {
            return Err(Refusal::CannotCompare.into());
        }
        Ok(None)
    }

    /// Adds the account the login signed in to. Its folder stays where Claude Code signed in. It replaces nothing: it
    /// becomes the default only when there is no other Claude account.
    fn add_signed_in(&self, folder: &Folder, label: String) -> Result<(), RpcError> {
        let input = AccountInput {
            id: Some(folder.id.clone()),
            provider: Provider::Claude,
            label,
            kind: AccountKind::Subscription,
            folder: text(&folder.owner),
            credential_ref: None,
            is_default: false,
            is_fallback: false,
            spending_cap_usd: None,
        };
        create_account(&self.db(), input)?;
        Ok(())
    }

    async fn announce(&self, folder: &Folder) -> Result<AccountInfo, RpcError> {
        // A marker left behind is removed at the next start, since an account owns the folder now.
        let _ = std::fs::remove_file(folder.owner.join(PENDING_MARKER));
        if self.protect(true, None).await.is_err() {
            eprintln!("Folder protection could not be refreshed after a Claude sign-in.");
        }
        self.runtime.changed(&folder.id);
        // The check runs on without a caller.
        drop(self.runtime.check(&folder.id));
        self.runtime.info(&folder.id)
    }

    /// `claude auth logout` for a sign-in's folder. `None` when it didn't sign out; otherwise whether Anthropic left the
    /// revocation unconfirmed.
    async fn sign_out(&self, command: &CliCommand, env: &Env) -> Option<bool> {
        let args = ["auth".to_string(), "logout".to_string()];
        let output = self
            .setup
            .cli()
            .run_cli(command, &args, env, RUN_TIMEOUT)
            .await
            .ok()?;
        (output.code == Some(0)).then(|| {
            [&output.stdout, &output.stderr]
                .iter()
                .any(|said| said.contains(REVOKE_UNCONFIRMED))
        })
    }

    async fn remove_pending(&self, folder: &Folder) {
        if remove_folders(folder).is_err() {
            eprintln!(
                "A Claude sign-in folder could not be removed. Tjommie will try again when it next starts."
            );
        }
        // The protection pass expects the folder for as long as it is pending.
        if self.protect(true, None).await.is_err() {
            eprintln!("Folder protection could not be refreshed after a Claude sign-in.");
        }
    }

    /// Ends the login, signs its folder out and removes it. A folder that can't be signed out stays, marked, for the
    /// next start. `None` when the login may still be running; otherwise whether its sign-in may not be revoked.
    async fn discard(&self, login: &mut Login) -> Option<bool> {
        if !login.stop().await {
            return None;
        }
        let unconfirmed = self.sign_out(&login.command, &login.env).await;
        if unconfirmed.is_some() {
            self.remove_pending(&login.folder).await;
        }
        Some(unconfirmed.unwrap_or(true))
    }
}

/// One sign-in's task. Dropping it frees the slot for the next.
struct Attempt {
    accounts: Accounts,
    id: String,
    /// Cancelled when the client that started the sign-in goes away.
    starter: CancellationToken,
    commands: mpsc::UnboundedReceiver<Command>,
}

impl Drop for Attempt {
    fn drop(&mut self) {
        self.accounts.remote.release(&self.id);
    }
}

/// How the wait for the link ended.
enum First {
    Read(Option<(String, String)>),
    StarterGone,
    Stop(Option<oneshot::Sender<()>>),
}

/// How the wait for Claude Code to finish with the code ended.
enum Ending {
    Judged(Result<Verdict, RpcError>),
    StarterGone,
    Cancel(Cancelled),
    Stop(Option<oneshot::Sender<()>>),
}

/// Waits until Tjommie stops. Nothing else can ask about a sign-in before its link has been answered.
async fn stop_asked(
    commands: &mut mpsc::UnboundedReceiver<Command>,
) -> Option<oneshot::Sender<()>> {
    while let Some(command) = commands.recv().await {
        if let Command::Stop { done } = command {
            return Some(done);
        }
    }
    None
}

impl Attempt {
    /// Starts the login and answers with its link.
    async fn run(mut self, command: CliCommand, started: Started) {
        let (login, mut output) = match self.accounts.launch_login(command).await {
            Ok(launched) => launched,
            Err(error) => {
                drop(self);
                let _ = started.send(Err(error));
                return;
            }
        };
        let first = tokio::select! {
            link = timeout(LINK_TIMEOUT, read_link(&mut output)) => First::Read(link.ok().flatten()),
            () = self.starter.cancelled() => First::StarterGone,
            done = stop_asked(&mut self.commands) => First::Stop(done),
        };
        match first {
            First::Read(Some((authorize_url, state))) => {
                // The rest of its output is read too, so it never blocks on a full pipe.
                tokio::spawn(async move {
                    let _ = tokio::io::copy(&mut output, &mut tokio::io::sink()).await;
                });
                let _ = started.send(Ok(RemoteClaudeSignIn {
                    attempt_id: self.id.clone(),
                    authorize_url,
                    mode: RemoteSignInMode::PasteCode,
                }));
                self.wait_for_code(login, state).await;
            }
            First::Read(None) => {
                self.put_away(login, |_| {
                    let _ = started.send(Err(Refusal::NoLink.into()));
                })
                .await;
            }
            First::StarterGone => {
                self.put_away(login, |_| {
                    let _ = started.send(Err(Refusal::Ended.into()));
                })
                .await;
            }
            First::Stop(done) => {
                self.abandon(login, done).await;
                let _ = started.send(Err(Refusal::Stopping.into()));
            }
        }
    }

    async fn wait_for_code(mut self, login: Login, state: String) {
        let exit = login.exit.clone();
        let deadline = sleep(CODE_TIMEOUT);
        tokio::pin!(deadline);
        loop {
            let command = tokio::select! {
                command = self.commands.recv() => command,
                () = self.starter.cancelled() => break,
                () = &mut deadline => break,
                // A login that ends before it has the code was finished in a browser on this computer, perhaps by
                // someone else, so even a good ending counts for nothing.
                _ = exit.wait() => break,
            };
            match command {
                Some(Command::Complete { completion, reply }) => {
                    match code_line(&completion, &state) {
                        Err(error) => {
                            let _ = reply.send(Err(error));
                        }
                        Ok(_) if exit.status().is_some() => {
                            return self
                                .put_away(login, |_| {
                                    let _ = reply.send(Err(Refusal::Ended.into()));
                                })
                                .await;
                        }
                        Ok(line) => {
                            return self.complete(login, line, completion.label, reply).await;
                        }
                    }
                }
                Some(Command::Cancel { reply }) => return self.cancel(login, reply, None).await,
                Some(Command::Stop { done }) => return self.abandon(login, Some(done)).await,
                None => return self.abandon(login, None).await,
            }
        }
        self.put_away(login, |_| {}).await;
    }

    /// Types the code in. Cancelling, losing the starter and Tjommie stopping still end the attempt while Claude Code
    /// works on it.
    async fn complete(mut self, mut login: Login, line: String, label: String, reply: Completed) {
        let ending = {
            let judging = self.accounts.judge(&mut login, line);
            tokio::pin!(judging);
            loop {
                let command = tokio::select! {
                    verdict = &mut judging => break Ending::Judged(verdict),
                    () = self.starter.cancelled() => break Ending::StarterGone,
                    command = self.commands.recv() => command,
                };
                match command {
                    Some(Command::Complete { reply, .. }) => {
                        let _ = reply.send(Err(Refusal::Checking.into()));
                    }
                    Some(Command::Cancel { reply }) => break Ending::Cancel(reply),
                    Some(Command::Stop { done }) => break Ending::Stop(Some(done)),
                    None => break Ending::Stop(None),
                }
            }
        };
        match ending {
            Ending::Judged(Ok(Verdict::New)) => {
                match self.accounts.add_signed_in(&login.folder, label) {
                    Ok(()) => {
                        let added = self.accounts.announce(&login.folder).await;
                        drop(self);
                        let _ = reply.send(added.map(|account| RemoteClaudeSignInOutcome::Added {
                            account: Box::new(account),
                        }));
                    }
                    Err(error) => {
                        self.put_away(login, |_| {
                            let _ = reply.send(Err(error));
                        })
                        .await;
                    }
                }
            }
            Ending::Judged(Ok(Verdict::Have { id, label })) => {
                self.put_away(login, |unconfirmed| {
                    let _ = reply.send(Ok(RemoteClaudeSignInOutcome::Duplicate {
                        existing_account_id: id,
                        existing_label: label,
                        revoke_unconfirmed: unconfirmed.unwrap_or(true).then_some(true),
                    }));
                })
                .await;
            }
            Ending::Judged(Err(error)) => {
                self.put_away(login, |_| {
                    let _ = reply.send(Err(error));
                })
                .await;
            }
            Ending::StarterGone => {
                self.put_away(login, |_| {
                    let _ = reply.send(Err(Refusal::Ended.into()));
                })
                .await;
            }
            Ending::Cancel(cancelled) => self.cancel(login, cancelled, Some(reply)).await,
            Ending::Stop(done) => {
                self.abandon(login, done).await;
                let _ = reply.send(Err(Refusal::Stopping.into()));
            }
        }
    }

    async fn cancel(self, login: Login, reply: Cancelled, completion: Option<Completed>) {
        self.put_away(login, |ended| {
            let _ = reply.send(match ended {
                Some(_) => Ok(()),
                None => Err(Refusal::StillRunning.into()),
            });
            if let Some(completion) = completion {
                let _ = completion.send(Err(Refusal::Ended.into()));
            }
        })
        .await;
    }

    /// Ends a sign-in that adds nothing. `answer` hears what `Accounts::discard` found, once the slot is free. A login
    /// that won't die keeps its folder and its attempt until it can be finished off.
    async fn put_away(self, mut login: Login, answer: impl FnOnce(Option<bool>) + Send) {
        match self.accounts.discard(&mut login).await {
            Some(unconfirmed) => {
                drop(self);
                answer(Some(unconfirmed));
            }
            None => {
                self.accounts.remote.mark_stuck(&self.id);
                answer(None);
                self.stuck(login).await;
            }
        }
    }

    /// The login would not die. Cancel tries again, and so does the next start; its own end is noticed too.
    async fn stuck(mut self, mut login: Login) {
        let exit = login.exit.clone();
        let mut watching = exit.status().is_none();
        loop {
            let command = tokio::select! {
                command = self.commands.recv() => command,
                _ = exit.wait(), if watching => {
                    // It ended by itself after all: the same as a cancel nobody waits for.
                    watching = false;
                    Some(Command::Cancel { reply: oneshot::channel().0 })
                }
            };
            match command {
                Some(Command::Cancel { reply }) => {
                    if self.accounts.discard(&mut login).await.is_some() {
                        drop(self);
                        let _ = reply.send(Ok(()));
                        return;
                    }
                    let _ = reply.send(Err(Refusal::StillRunning.into()));
                }
                Some(Command::Complete { reply, .. }) => {
                    let _ = reply.send(Err(Refusal::Ended.into()));
                }
                Some(Command::Stop { done }) => return self.abandon(login, Some(done)).await,
                None => return self.abandon(login, None).await,
            }
        }
    }

    /// Tjommie is stopping: the login is ended, and its folder left, marked, for the next start to sweep.
    async fn abandon(self, mut login: Login, done: Option<oneshot::Sender<()>>) {
        if !login.stop().await {
            eprintln!("A Claude sign-in could not be stopped with Tjommie.");
        }
        drop(self);
        if let Some(done) = done {
            let _ = done.send(());
        }
    }
}
