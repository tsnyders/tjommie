//! "Import agents" from a copied Tjommie data folder (plan §4.6–4.8). The source is staged by the backup API, checked,
//! and merged into the live database in one transaction that never overwrites: a repeat import adds nothing. Secrets
//! never come along: only the columns named below are read, and the Claude sign-in and browser profiles stay behind.

use std::collections::HashSet;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use protocol::migration::{
    ImportAgent, ImportAgentStatus, ImportChoice, ImportPreview, ImportProgress, ImportRun,
    ImportState, ImportSummary,
};
use protocol::model::{Autonomy, Provider};
use protocol::wire::{Empty, method};
use protocol::{ErrorCode, Event};
use rusqlite::{Connection, OptionalExtension, params};

use crate::attachments::{free_bytes, storage_name_ok};
use crate::bots::text;
use crate::context::Context;
use crate::db::{self, MIGRATIONS};
use crate::fsid;
use crate::ids::{new_id, now_iso};
use crate::migration::{copy_tree, tree_size};
use crate::project_handlers::local_and_live;
use crate::server::{Handlers, RequestContext, RpcError};

/// Settings keys: the first-run choice and the last import's summary, both as JSON.
pub const CHOICE: &str = "import.choice";
pub const LAST: &str = "import.last";
const STAGING: &str = "import-staging";
const INCOMING: &str = ".incoming";
/// Leftovers older than this are swept at start.
const STALE: Duration = Duration::from_secs(24 * 60 * 60);
const NAME_MAX: usize = 40;
const SOURCE_MAX: usize = 20;

/// The tables read from the source, checked with `foreign_key_check` before anything is merged.
const IMPORTED: [&str; 11] = [
    "bots",
    "bot_links",
    "allow_rules",
    "conversations",
    "room_members",
    "messages",
    "approvals",
    "routines",
    "routine_runs",
    "attachments",
    "message_attachments",
];

fn bad_state(message: &str) -> RpcError {
    RpcError::new(ErrorCode::BadState, message)
}

fn not_a_root() -> RpcError {
    bad_state("This folder isn't a Tjommie data folder.")
}

fn damaged() -> RpcError {
    bad_state("This folder's database is damaged, so it can't be imported.")
}

fn cancelled() -> RpcError {
    bad_state("The import was cancelled.")
}

fn lock(db: &Mutex<Connection>) -> std::sync::MutexGuard<'_, Connection> {
    db.lock().unwrap_or_else(PoisonError::into_inner)
}

/// A staged copy, removed when this goes out of scope. Declare it before the connection to the staged database, so
/// that connection closes first.
struct Stage(PathBuf);

impl Drop for Stage {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

impl Stage {
    fn db(&self) -> PathBuf {
        self.0.join("tjommie.db")
    }
}

/// The source's database, in today's layout or the one before `data\`.
fn source_db(folder: &Path) -> Result<PathBuf, RpcError> {
    [
        folder.join("data").join("tjommie.db"),
        folder.join("tjommie.db"),
    ]
    .into_iter()
    .find(|file| file.is_file())
    .ok_or_else(not_a_root)
}

/// The folder's own name, to tell imported agents apart: "Scout (from Studio)".
fn source_name(folder: &Path) -> String {
    let name = folder
        .file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_default();
    let name = if name.is_empty() {
        "import".to_owned()
    } else {
        name
    };
    name.chars().take(SOURCE_MAX).collect()
}

/// Copies the source's database into `<root>/import-staging/<id>`, refuses a newer one, migrates an older one and
/// checks it. Nothing in the source is written.
fn stage(root: &Path, folder: &Path) -> Result<(Stage, Connection), RpcError> {
    let source = source_db(folder)?;
    if fsid::same_location(folder, root).unwrap_or(false) {
        return Err(bad_state(
            "That is this computer's own Tjommie data folder.",
        ));
    }
    let stage = Stage(root.join(STAGING).join(new_id()));
    fs::create_dir_all(&stage.0)?;
    crate::migration::back_up(&source, &stage.db())
        .map_err(|_| bad_state("Tjommie couldn't read this folder's database."))?;
    let version: i64 = Connection::open(stage.db())
        .and_then(|db| {
            let version = db.pragma_query_value(None, "user_version", |row| row.get(0))?;
            scrub(&db);
            Ok(version)
        })
        .map_err(|_| not_a_root())?;
    if version <= 0 {
        return Err(not_a_root());
    }
    if version as usize > MIGRATIONS.len() {
        return Err(bad_state(if cfg!(target_os = "macos") {
            "Update Tjommie on this Mac first."
        } else {
            "Update Tjommie on this computer first."
        }));
    }
    let db = db::open(&stage.db()).map_err(|_| damaged())?;
    check(&db)?;
    Ok((stage, db))
}

/// The secrets the import never reads are removed from the stage as well, before anything else copies it, so a stage
/// a crash leaves behind holds none. An older schema may lack some of these, so each goes on its own.
fn scrub(db: &Connection) {
    for statement in [
        "PRAGMA secure_delete = ON",
        "DELETE FROM sessions",
        "DELETE FROM devices",
        "DELETE FROM remote_host",
        "DELETE FROM pairing_codes",
        "UPDATE accounts SET credential_ref = NULL",
    ] {
        let _ = db.execute_batch(statement);
    }
}

/// `integrity_check`, `foreign_key_check` on every table read, and names that become file names.
fn check(db: &Connection) -> Result<(), RpcError> {
    let integrity: String = db.query_row("PRAGMA integrity_check", [], |row| row.get(0))?;
    if integrity != "ok" {
        return Err(damaged());
    }
    for table in IMPORTED {
        if db
            .prepare(&format!("PRAGMA foreign_key_check({table})"))?
            .exists([])?
        {
            return Err(damaged());
        }
    }
    let ids: Vec<String> = db
        .prepare("SELECT id FROM bots")?
        .query_map([], |row| row.get(0))?
        .collect::<Result<_, _>>()?;
    if !ids.iter().all(|id| plain_name(id)) {
        return Err(damaged());
    }
    let files: Vec<(String, String)> = db
        .prepare("SELECT id, storage_name FROM attachments")?
        .query_map([], |row| Ok((row.get(0)?, row.get(1)?)))?
        .collect::<Result<_, _>>()?;
    if !files
        .iter()
        .all(|(id, storage)| storage_name_ok(id, storage))
    {
        return Err(damaged());
    }
    Ok(())
}

/// An id that is safe as one folder name: no separators, no `..`, nothing absolute.
fn plain_name(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= 64
        && id
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || byte == b'-' || byte == b'_')
}

struct Agent {
    id: String,
    name: String,
    provider: Provider,
    model: String,
    project: bool,
    messages: u64,
    bytes: u64,
    /// The shared files its own chat and its rooms hold (`files` copies them).
    file_bytes: u64,
}

/// What a run needs free, twice over (plan §4.8), as the app counts it from the preview: each agent's folder with
/// Files on, and its shared files with History on too. A file two agents share counts twice: never too little.
fn needed(agents: &[&Agent], request: &ImportRun) -> u64 {
    if !request.files {
        return 0;
    }
    agents
        .iter()
        .map(|agent| agent.bytes + if request.history { agent.file_bytes } else { 0 })
        .sum()
}

fn agents(stage: &Connection, folder: &Path) -> Result<Vec<Agent>, RpcError> {
    let mut statement = stage.prepare(
        "SELECT b.id, b.name, b.provider, b.model, COALESCE(b.project_folder, '') != '',
           (SELECT COUNT(*) FROM messages m WHERE m.conversation_id = b.id)
         FROM bots b ORDER BY b.created_at, b.id",
    )?;
    let rows = statement
        .query_map([], |row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, String>(1)?,
                crate::bots::from_text::<Provider>(row, 2),
                row.get::<_, String>(3)?,
                row.get::<_, bool>(4)?,
                row.get::<_, i64>(5)? as u64,
            ))
        })?
        .collect::<Result<Vec<_>, _>>()?;
    let mut shared = stage.prepare(
        "SELECT COALESCE(SUM(byte_length), 0) FROM attachments WHERE id IN
           (SELECT l.attachment_id FROM message_attachments l JOIN messages m ON m.id = l.message_id
            WHERE m.conversation_id = ?1
               OR m.conversation_id IN (SELECT room_id FROM room_members WHERE bot_id = ?1))",
    )?;
    rows.into_iter()
        .map(|(id, name, provider, model, project, messages)| {
            Ok(Agent {
                bytes: tree_size(&folder.join("bots").join(&id)),
                file_bytes: shared.query_row([&id], |row| row.get::<_, i64>(0))? as u64,
                provider: provider.map_err(|_| damaged())?,
                id,
                name,
                model,
                project,
                messages,
            })
        })
        .collect()
}

/// Same id: already here. Same name (any case) as a bot here or one imported before it: renamed.
fn statuses(
    target: &Connection,
    agents: &[&Agent],
    source: &str,
) -> Result<Vec<ImportAgentStatus>, RpcError> {
    let column = |sql: &str| -> Result<HashSet<String>, RpcError> {
        Ok(target
            .prepare(sql)?
            .query_map([], |row| row.get(0))?
            .collect::<Result<_, _>>()?)
    };
    let ids = column("SELECT id FROM bots")?;
    let mut taken = column("SELECT lower(name) FROM bots")?;
    Ok(agents
        .iter()
        .map(|agent| {
            if ids.contains(&agent.id) {
                return ImportAgentStatus::AlreadyHere;
            }
            if taken.insert(agent.name.to_lowercase()) {
                return ImportAgentStatus::New;
            }
            let to = renamed(&agent.name, source, &taken);
            taken.insert(to.to_lowercase());
            ImportAgentStatus::Renamed { to }
        })
        .collect())
}

/// "Scout (from Studio)", then "Scout (from Studio 2)" and on, cut to the 40 characters a name may have.
fn renamed(name: &str, source: &str, taken: &HashSet<String>) -> String {
    (1..)
        .map(|n| {
            let suffix = if n == 1 {
                format!(" (from {source})")
            } else {
                format!(" (from {source} {n})")
            };
            let base: String = name
                .chars()
                .take(NAME_MAX.saturating_sub(suffix.chars().count()))
                .collect();
            format!("{}{suffix}", base.trim_end())
        })
        .find(|candidate| !taken.contains(&candidate.to_lowercase()))
        .expect("some number is free")
}

fn attachment_bytes(stage: &Connection) -> Result<u64, RpcError> {
    Ok(stage.query_row(
        "SELECT COALESCE(SUM(byte_length), 0) FROM attachments",
        [],
        |row| row.get::<_, i64>(0),
    )? as u64)
}

/// What `import.preview` shows. The stage is gone when it returns.
pub fn preview(
    db: &Mutex<Connection>,
    root: &Path,
    folder: &Path,
) -> Result<ImportPreview, RpcError> {
    let source = source_name(folder);
    let (_stage, staged) = stage(root, folder)?;
    let agents = agents(&staged, folder)?;
    let statuses = statuses(&lock(db), &agents.iter().collect::<Vec<_>>(), &source)?;
    let routines: u32 = staged.query_row("SELECT COUNT(*) FROM routines", [], |row| row.get(0))?;
    let total_bytes =
        agents.iter().map(|agent| agent.bytes).sum::<u64>() + attachment_bytes(&staged)?;
    Ok(ImportPreview {
        source,
        agents: agents
            .into_iter()
            .zip(statuses)
            .map(|(agent, status)| ImportAgent {
                id: agent.id,
                name: agent.name,
                provider: agent.provider,
                model: agent.model,
                messages: agent.messages,
                bytes: agent.bytes,
                file_bytes: agent.file_bytes,
                status,
            })
            .collect(),
        routines,
        total_bytes,
        free_bytes: free_bytes(root),
    })
}

/// What a run imported: its summary, and the ids of the agents it added.
pub struct Outcome {
    pub summary: ImportSummary,
    pub imported: Vec<String>,
}

/// Progress is reported at most this many times per run, plus once at the end.
const STEPS: u64 = 100;

struct Progress<'a> {
    done: u64,
    total: u64,
    reported: u64,
    cancel: &'a AtomicBool,
    report: &'a mut dyn FnMut(u64, u64),
}

impl Progress<'_> {
    fn add(&mut self, bytes: u64) -> io::Result<()> {
        if self.cancel.load(Ordering::SeqCst) {
            return Err(io::Error::new(io::ErrorKind::Interrupted, "cancelled"));
        }
        self.done = (self.done + bytes).min(self.total);
        if self.done == self.total || self.done - self.reported >= self.total / STEPS {
            self.reported = self.done;
            (self.report)(self.done, self.total);
        }
        Ok(())
    }
}

/// `import.run`: merges the chosen agents. `cancel` stops it any time before the merge commits.
pub fn run(
    db: &Mutex<Connection>,
    root: &Path,
    request: &ImportRun,
    cancel: &AtomicBool,
    report: &mut dyn FnMut(u64, u64),
) -> Result<Outcome, RpcError> {
    let folder = Path::new(&request.folder);
    let source = source_name(folder);
    let (stage, staged) = stage(root, folder)?;
    let wanted: HashSet<&str> = request.agents.iter().map(String::as_str).collect();
    let all = agents(&staged, folder)?;
    let chosen: Vec<&Agent> = all
        .iter()
        .filter(|agent| wanted.contains(agent.id.as_str()))
        .collect();
    let preliminary = statuses(&lock(db), &chosen, &source)?;
    let copying: Vec<&Agent> = chosen
        .iter()
        .zip(&preliminary)
        .filter(|(_, status)| **status != ImportAgentStatus::AlreadyHere)
        .map(|(agent, _)| *agent)
        .collect();
    let files = if attachment_host(&lock(db))?.is_some() {
        files(&staged, &copying, request)?
    } else {
        Vec::new()
    };
    drop(staged);

    let bots_dir = root.join("bots");
    let attachments_dir = root.join("shared-files").join("attachments");
    let mut progress = Progress {
        done: 0,
        total: copying
            .iter()
            .map(|agent| if request.files { agent.bytes } else { 0 })
            .sum::<u64>()
            + files.iter().map(|file| file.2).sum::<u64>(),
        reported: 0,
        cancel,
        report,
    };
    if free_bytes(root).is_some_and(|free| free < needed(&copying, request).saturating_mul(2)) {
        return Err(bad_state("There isn't enough free space for this import."));
    }
    let mut placed = Placed::default();
    let copied = (|| -> io::Result<()> {
        for agent in &copying {
            let incoming = bots_dir.join(format!("{}{INCOMING}", agent.id));
            let _ = fs::remove_dir_all(&incoming);
            placed.folders.push(incoming.clone());
            if request.files {
                copy_tree(
                    &folder.join("bots").join(&agent.id),
                    &incoming,
                    &mut |bytes| progress.add(bytes),
                )?;
            }
            fs::create_dir_all(incoming.join("inbox"))?;
            let notes = incoming.join("notes.md");
            if !notes.exists() {
                fs::write(notes, format!("# {}'s notes\n", agent.name))?;
            }
        }
        fs::create_dir_all(&attachments_dir)?;
        for (_, storage, bytes) in &files {
            let target = attachments_dir.join(storage);
            if !target.exists() {
                let from = folder
                    .join("shared-files")
                    .join("attachments")
                    .join(storage);
                if fs::symlink_metadata(&from).is_ok_and(|metadata| metadata.is_file()) {
                    let part = attachments_dir.join(format!("{storage}.part"));
                    fs::copy(&from, &part)?;
                    fs::rename(&part, &target)?;
                    placed.files.push(target);
                }
            }
            progress.add(*bytes)?;
        }
        Ok(())
    })();
    if let Err(error) = copied {
        placed.undo();
        return Err(if cancel.load(Ordering::SeqCst) {
            cancelled()
        } else {
            error.into()
        });
    }
    if cancel.load(Ordering::SeqCst) {
        placed.undo();
        return Err(cancelled());
    }
    let copied_files: Vec<String> = files
        .iter()
        .filter(|(_, storage, _)| attachments_dir.join(storage).is_file())
        .map(|(id, _, _)| id.clone())
        .collect();

    let merged = {
        let target = lock(db);
        merge(
            &target,
            &stage,
            &bots_dir,
            &chosen,
            &copied_files,
            &source,
            request,
        )
    };
    let outcome = match merged {
        Ok(outcome) => outcome,
        Err(error) => {
            placed.undo();
            return Err(error);
        }
    };
    // Committed. A folder that can't move now is finished at the next start (`sweep`).
    for id in &outcome.imported {
        let incoming = bots_dir.join(format!("{id}{INCOMING}"));
        if let Err(error) = fs::rename(&incoming, bots_dir.join(id)) {
            eprintln!("An imported agent's folder will be finished at the next start. {error}");
        }
    }
    for agent in &copying {
        if !outcome.imported.contains(&agent.id) {
            let _ = fs::remove_dir_all(bots_dir.join(format!("{}{INCOMING}", agent.id)));
        }
    }
    drop(stage);
    Ok(outcome)
}

/// What a failed run copied in, to take back out.
#[derive(Default)]
struct Placed {
    folders: Vec<PathBuf>,
    files: Vec<PathBuf>,
}

impl Placed {
    fn undo(&self) {
        for folder in &self.folders {
            let _ = fs::remove_dir_all(folder);
        }
        for file in &self.files {
            let _ = fs::remove_file(file);
        }
    }
}

/// The attachments of the chosen agents' chats, as (id, storage name, size), when history and files are both wanted.
fn files(
    stage: &Connection,
    agents: &[&Agent],
    request: &ImportRun,
) -> Result<Vec<(String, String, u64)>, RpcError> {
    if !(request.history && request.files) {
        return Ok(Vec::new());
    }
    fill(
        stage,
        "import_bots",
        agents.iter().map(|agent| agent.id.as_str()),
    )?;
    let found = stage
        .prepare(
            "SELECT DISTINCT a.id, a.storage_name, a.byte_length FROM attachments a
               JOIN message_attachments l ON l.attachment_id = a.id
               JOIN messages m ON m.id = l.message_id
             WHERE m.conversation_id IN (SELECT id FROM temp.import_bots)
                OR m.conversation_id IN (SELECT r.room_id FROM room_members r WHERE r.bot_id IN (SELECT id FROM temp.import_bots))",
        )?
        .query_map([], |row| {
            Ok((row.get(0)?, row.get(1)?, row.get::<_, i64>(2)? as u64))
        })?
        .collect::<Result<_, _>>()?;
    Ok(found)
}

/// A temp table `name (id)` holding `ids`.
fn fill<'a>(
    db: &Connection,
    name: &str,
    ids: impl Iterator<Item = &'a str>,
) -> rusqlite::Result<()> {
    db.execute_batch(&format!(
        "DROP TABLE IF EXISTS temp.{name}; CREATE TEMP TABLE {name} (id TEXT PRIMARY KEY);"
    ))?;
    let mut insert = db.prepare(&format!(
        "INSERT OR IGNORE INTO temp.{name} (id) VALUES (?1)"
    ))?;
    for id in ids {
        insert.execute([id])?;
    }
    Ok(())
}

const CLEAN_UP: &str =
    "DROP TABLE IF EXISTS temp.import_bots; DROP TABLE IF EXISTS temp.import_chats;
                        DROP TABLE IF EXISTS temp.import_files;";

/// The one transaction. Names are decided again here, under the lock, so a bot made meanwhile is not doubled.
fn merge(
    target: &Connection,
    stage: &Stage,
    bots_dir: &Path,
    chosen: &[&Agent],
    files: &[String],
    source: &str,
    request: &ImportRun,
) -> Result<Outcome, RpcError> {
    target.execute(
        "ATTACH DATABASE ?1 AS import_source",
        [stage.db().to_string_lossy()],
    )?;
    let merged = (|| {
        target.execute_batch(CLEAN_UP)?;
        let transaction = target.unchecked_transaction()?;
        let outcome = merge_in(&transaction, bots_dir, chosen, files, source, request)?;
        transaction.commit()?;
        Ok(outcome)
    })();
    let _ = target.execute_batch(CLEAN_UP);
    let _ = target.execute_batch("DETACH DATABASE import_source");
    merged
}

fn merge_in(
    db: &Connection,
    bots_dir: &Path,
    chosen: &[&Agent],
    files: &[String],
    source: &str,
    request: &ImportRun,
) -> Result<Outcome, RpcError> {
    let statuses = statuses(db, chosen, source)?;
    db.execute_batch(
        "CREATE TEMP TABLE import_bots (id TEXT PRIMARY KEY, name TEXT NOT NULL, home TEXT NOT NULL);
         CREATE TEMP TABLE import_chats (id TEXT PRIMARY KEY, base INTEGER NOT NULL DEFAULT 0);",
    )?;
    let (mut imported, mut needs_folder, mut providers) = (Vec::new(), Vec::new(), Vec::new());
    for (agent, status) in chosen.iter().zip(&statuses) {
        if agent.provider == Provider::Unknown {
            return Err(RpcError::new(
                ErrorCode::BadParams,
                crate::bots::UNKNOWN_PROVIDER_ERROR,
            ));
        }
        let name = match status {
            ImportAgentStatus::AlreadyHere => continue,
            ImportAgentStatus::New => agent.name.clone(),
            ImportAgentStatus::Renamed { to } => to.clone(),
        };
        let home = bots_dir.join(&agent.id);
        db.execute(
            "INSERT INTO temp.import_bots (id, name, home) VALUES (?1, ?2, ?3)",
            params![agent.id, name, home.to_string_lossy()],
        )?;
        if agent.project {
            needs_folder.push(name);
        }
        if !providers.contains(&agent.provider) {
            providers.push(agent.provider);
        }
        imported.push(agent.id.clone());
    }
    let skipped = (chosen.len() - imported.len()) as u32;

    // Agents land at the strictest autonomy, with no project folder and no account: the Mac signs in again.
    db.execute(
        "INSERT OR IGNORE INTO main.bots (id, name, color, shape, instructions, provider, model, autonomy, home_folder,
           project_folder, browser, paused, limited_until, created_at, account_id)
         SELECT b.id, i.name, b.color, b.shape, b.instructions, b.provider, b.model, ?1, i.home,
           NULL, b.browser, b.paused, NULL, b.created_at, NULL
         FROM import_source.bots b JOIN temp.import_bots i ON i.id = b.id",
        [text(&Autonomy::Ask)],
    )?;
    db.execute_batch(
        "INSERT OR IGNORE INTO main.conversations (id, kind, bot_id) SELECT id, 'bot', id FROM temp.import_bots;
         INSERT OR IGNORE INTO main.bot_links (bot_id, target_bot_id)
           SELECT bot_id, target_bot_id FROM import_source.bot_links
           WHERE bot_id IN (SELECT id FROM temp.import_bots) AND target_bot_id IN (SELECT id FROM temp.import_bots);
         INSERT OR IGNORE INTO main.allow_rules (bot_id, rule)
           SELECT bot_id, rule FROM import_source.allow_rules WHERE bot_id IN (SELECT id FROM temp.import_bots);",
    )?;
    if request.history {
        // Messages follow what each chat already holds here, in their own order. Rooms keep only imported members.
        db.execute_batch(
            "INSERT INTO temp.import_chats (id) SELECT id FROM temp.import_bots;
             INSERT OR IGNORE INTO temp.import_chats (id)
               SELECT DISTINCT r.room_id FROM import_source.room_members r
               JOIN import_source.conversations c ON c.id = r.room_id
               WHERE c.kind = 'room' AND r.bot_id IN (SELECT id FROM temp.import_bots);
             UPDATE temp.import_chats SET base =
               COALESCE((SELECT MAX(seq) FROM main.messages m WHERE m.conversation_id = temp.import_chats.id), 0);
             INSERT OR IGNORE INTO main.conversations (id, kind, bot_id, name, created_at)
               SELECT id, kind, NULL, name, created_at FROM import_source.conversations
               WHERE kind = 'room' AND id IN (SELECT id FROM temp.import_chats);
             INSERT OR IGNORE INTO main.room_members (room_id, bot_id)
               SELECT room_id, bot_id FROM import_source.room_members
               WHERE room_id IN (SELECT id FROM temp.import_chats) AND bot_id IN (SELECT id FROM temp.import_bots);
             INSERT OR IGNORE INTO main.messages (id, conversation_id, author, kind, body, data, status, created_at, seq)
               SELECT m.id, m.conversation_id, m.author, m.kind, m.body, m.data, m.status, m.created_at, m.seq + c.base
               FROM import_source.messages m JOIN temp.import_chats c ON c.id = m.conversation_id;
             INSERT OR IGNORE INTO main.approvals
               (id, bot_id, tool, summary, detail, rule, status, message_id, created_at, decided_at, kind, payload)
               SELECT id, bot_id, tool, summary, detail, rule, status, message_id, created_at, decided_at, kind, payload
               FROM import_source.approvals
               WHERE status != 'pending' AND bot_id IN (SELECT id FROM temp.import_bots);",
        )?;
        if let Some(host) = attachment_host(db)? {
            fill(db, "import_files", files.iter().map(String::as_str))?;
            db.execute(
                "INSERT OR IGNORE INTO main.attachments
                   (id, host_id, storage_name, original_name, byte_length, content_type, sha256, created_at)
                 SELECT id, ?1, storage_name, original_name, byte_length, content_type, sha256, created_at
                 FROM import_source.attachments WHERE id IN (SELECT id FROM temp.import_files)",
                [host],
            )?;
            db.execute_batch(
                "INSERT OR IGNORE INTO main.message_attachments (message_id, attachment_index, attachment_id)
                   SELECT l.message_id, l.attachment_index, l.attachment_id FROM import_source.message_attachments l
                   JOIN import_source.messages m ON m.id = l.message_id
                   WHERE m.conversation_id IN (SELECT id FROM temp.import_chats)
                     AND l.attachment_id IN (SELECT id FROM main.attachments)
                     AND l.message_id IN (SELECT id FROM main.messages);",
            )?;
        }
    }
    let mut routines_paused = 0;
    if request.routines {
        // Paused, so two computers never run the same routine.
        routines_paused = db.execute(
            "INSERT OR IGNORE INTO main.routines
               (id, bot_id, name, prompt, days, times, time_zone, time_limit_minutes, enabled, next_run_at, created_at)
             SELECT id, bot_id, name, prompt, days, times, time_zone, time_limit_minutes, 0, NULL, created_at
             FROM import_source.routines WHERE bot_id IN (SELECT id FROM temp.import_bots)",
            [],
        )? as u32;
        if request.history {
            db.execute_batch(
                "INSERT OR IGNORE INTO main.routine_runs (id, routine_id, due_at, started_at, ended_at, status, note)
                   SELECT id, routine_id, due_at, started_at, ended_at, status, note FROM import_source.routine_runs
                   WHERE status NOT IN ('queued', 'running') AND routine_id IN
                     (SELECT id FROM main.routines WHERE bot_id IN (SELECT id FROM temp.import_bots));",
            )?;
        }
    }
    let mut needs_sign_in = Vec::new();
    for provider in providers {
        let signed_in = db
            .prepare("SELECT 1 FROM main.accounts WHERE provider = ?1 AND deleted_at IS NULL")?
            .exists([text(&provider)])?;
        if !signed_in {
            needs_sign_in.push(provider);
        }
    }
    let summary = ImportSummary {
        source: source.to_owned(),
        at: now_iso(),
        imported: imported.len() as u32,
        skipped,
        routines_paused,
        needs_folder,
        needs_sign_in,
    };
    put(db, LAST, &summary)?;
    put(db, CHOICE, &ImportChoice::Imported)?;
    Ok(Outcome { summary, imported })
}

/// The host id this computer records shared files under. Without one, shared files are neither copied nor recorded.
fn attachment_host(db: &Connection) -> rusqlite::Result<Option<String>> {
    db.query_row(
        "SELECT value FROM main.settings WHERE key = 'attachmentHostId'",
        [],
        |row| row.get(0),
    )
    .optional()
}

fn put<T: serde::Serialize>(db: &Connection, key: &str, value: &T) -> Result<(), RpcError> {
    db.execute(
        "INSERT INTO main.settings (key, value) VALUES (?1, ?2) ON CONFLICT(key) DO UPDATE SET value = excluded.value",
        params![key, serde_json::to_string(value).expect("import values serialize")],
    )?;
    Ok(())
}

fn get<T: serde::de::DeserializeOwned>(db: &Connection, key: &str) -> Result<Option<T>, RpcError> {
    let value: Option<String> = db
        .query_row("SELECT value FROM settings WHERE key = ?1", [key], |row| {
            row.get(0)
        })
        .optional()?;
    Ok(value.and_then(|value| serde_json::from_str(&value).ok()))
}

pub fn state(db: &Connection) -> Result<ImportState, RpcError> {
    Ok(ImportState {
        choice: get(db, CHOICE)?,
        last: get(db, LAST)?,
    })
}

/// At start, before any import can run: finishes imported agents' folders a crash left as `.incoming`, and removes
/// stages and uncommitted `.incoming` folders (of ids that are not agents here) older than a day.
pub fn sweep(db: &Connection, root: &Path) {
    let stale = |path: &Path| {
        fs::symlink_metadata(path)
            .and_then(|metadata| metadata.modified())
            .ok()
            .and_then(|at| at.elapsed().ok())
            .is_some_and(|age| age > STALE)
    };
    if let Ok(entries) = fs::read_dir(root.join(STAGING)) {
        for entry in entries.flatten() {
            if stale(&entry.path()) {
                let _ = fs::remove_dir_all(entry.path());
            }
        }
    }
    let live: HashSet<String> = match db.prepare("SELECT id FROM bots").and_then(|mut statement| {
        statement
            .query_map([], |row| row.get(0))?
            .collect::<Result<_, _>>()
    }) {
        Ok(live) => live,
        Err(error) => {
            eprintln!("Could not check for unfinished imports. {error}");
            return;
        }
    };
    let bots = root.join("bots");
    let Ok(entries) = fs::read_dir(&bots) else {
        return;
    };
    for entry in entries.flatten() {
        let name = entry.file_name().to_string_lossy().into_owned();
        let Some(id) = name.strip_suffix(INCOMING) else {
            continue;
        };
        if !entry.file_type().is_ok_and(|kind| kind.is_dir()) {
            continue;
        }
        let home = bots.join(id);
        if live.contains(id) {
            // A live agent's: finished if its home is missing, otherwise kept, never deleted.
            if home.exists() {
                eprintln!("An unfinished import folder for agent {id} is kept beside its home.");
            } else if let Err(error) = fs::rename(entry.path(), &home) {
                eprintln!("Could not finish an imported agent's folder. {error}");
            }
        } else if stale(&entry.path()) {
            let _ = fs::remove_dir_all(entry.path());
        }
    }
}

fn local(request: &Option<RequestContext>) -> Result<(), RpcError> {
    if local_and_live(request) {
        Ok(())
    } else {
        Err(RpcError::new(
            ErrorCode::Forbidden,
            "Import agents on the computer itself.",
        ))
    }
}

/// The running import's cancel switch; one import at a time.
type Running = Arc<Mutex<Option<Arc<AtomicBool>>>>;

pub fn register(handlers: Handlers, context: &Context) -> Handlers {
    let running: Running = Arc::default();
    let root = context
        .bots_dir
        .parent()
        .unwrap_or(&context.bots_dir)
        .to_path_buf();
    let (show, choose, look, go, stop) = (
        context.clone(),
        context.clone(),
        (context.clone(), root.clone()),
        (context.clone(), root, running.clone()),
        running,
    );
    handlers
        .on::<method::ImportState, _>(move |_, request| {
            let result = local(&request).and_then(|()| show.with_db(state));
            async move { result }
        })
        .on::<method::ImportChoose, _>(move |params, request| {
            let result = local(&request).and_then(|()| {
                choose.with_db(|db| put(db, CHOICE, &params.choice))?;
                Ok(Empty {})
            });
            async move { result }
        })
        .on::<method::ImportPreview, _>(move |params, request| {
            let (context, root) = &look;
            let result = local(&request)
                .and_then(|()| preview(&context.db, root, Path::new(&params.folder)));
            async move { result }
        })
        .on::<method::ImportRun, _>(move |params, request| {
            let (context, root, running) = &go;
            let result = local(&request).and_then(|()| {
                let caller = request.as_ref().expect("a local request has its context");
                let cancel = {
                    let mut running = lock_running(running);
                    if running.is_some() {
                        return Err(RpcError::new(
                            ErrorCode::Busy,
                            "An import is already running.",
                        ));
                    }
                    running.insert(Arc::new(AtomicBool::new(false))).clone()
                };
                // A caller that goes away cancels its import.
                let (signal, stop) = (caller.signal.clone(), cancel.clone());
                let _finish = Finish {
                    running,
                    watch: tokio::runtime::Handle::current().spawn(async move {
                        signal.cancelled().await;
                        stop.store(true, Ordering::SeqCst);
                    }),
                };
                let events = context.events.clone();
                run(
                    &context.db,
                    root,
                    &params,
                    &cancel,
                    &mut |done_bytes, total_bytes| {
                        events.send_to(
                            &caller.connection_id,
                            &Event::ImportProgress(ImportProgress {
                                done_bytes,
                                total_bytes,
                            }),
                        );
                    },
                )
            });
            let context = context.clone();
            async move {
                let outcome = result?;
                if !outcome.imported.is_empty() {
                    context.accounts.protect(true, None).await?;
                    if let Some(runner) = context.late.runner.get() {
                        runner.setup_changed();
                    }
                    // The usual change events, so open lists show the new agents, their routines and rooms.
                    let (bots, routines, rooms) = context.with_db(|db| {
                        let (mut bots, mut routines) = (Vec::new(), Vec::new());
                        let mut room_ids = std::collections::BTreeSet::new();
                        for id in &outcome.imported {
                            let stored = crate::bots::get_stored_bot(db, id)?;
                            bots.push(context.bot_view.to_bot(db, stored));
                            routines.extend(crate::routines::list_routines(db, Some(id))?);
                            for room in db
                                .prepare("SELECT room_id FROM room_members WHERE bot_id = ?1")?
                                .query_map([id], |row| row.get::<_, String>(0))?
                            {
                                room_ids.insert(room?);
                            }
                        }
                        let rooms = room_ids
                            .iter()
                            .map(|id| crate::rooms::get_room(db, id))
                            .collect::<Result<Vec<_>, _>>()?;
                        Ok((bots, routines, rooms))
                    })?;
                    for bot in bots {
                        context.events.send(Event::BotUpdated(bot));
                    }
                    for routine in routines {
                        context.events.send(Event::RoutineUpdated(routine));
                    }
                    for room in rooms {
                        context.events.send(Event::RoomUpdated(room));
                    }
                }
                Ok(outcome.summary)
            }
        })
        .on::<method::ImportCancel, _>(move |_, request| {
            let result = local(&request).map(|()| {
                if let Some(cancel) = lock_running(&stop).as_ref() {
                    cancel.store(true, Ordering::SeqCst);
                }
                Empty {}
            });
            async move { result }
        })
}

/// Ends a run however it ends, a panic too: the next import may start and the caller's watch stops.
struct Finish<'a> {
    running: &'a Running,
    watch: tokio::task::JoinHandle<()>,
}

impl Drop for Finish<'_> {
    fn drop(&mut self) {
        self.watch.abort();
        *lock_running(self.running) = None;
    }
}

fn lock_running(running: &Running) -> std::sync::MutexGuard<'_, Option<Arc<AtomicBool>>> {
    running.lock().unwrap_or_else(PoisonError::into_inner)
}
