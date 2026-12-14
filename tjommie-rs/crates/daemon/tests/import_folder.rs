//! "Import agents" from a copied data folder (plan §4.6–4.8). Every source and target is a temp root.

mod common;

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;
use std::sync::{Arc, Mutex};

use daemon::db::{self, MIGRATIONS};
use daemon::migration::ingest::{self, Outcome};
use daemon::paths::data_paths;
use protocol::migration::{ImportAgentStatus, ImportChoice, ImportRun};
use protocol::model::Provider;
use rusqlite::Connection;
use serde_json::json;
use tempfile::TempDir;

/// Planted in every secret column and file of the source. None of it may reach the target.
const SECRET: &str = "planted-secret-7f3a";
const SCOUT: &str = "11111111-1111-4111-8111-111111111111";
const ROBIN: &str = "22222222-2222-4222-8222-222222222222";
const FILE: &str = "33333333-3333-4333-8333-333333333333";

/// Two agents made on Windows: Scout in the team room with a project folder, a routine, history and a shared file;
/// Robin with nothing. Every secret table and column holds `SECRET`.
fn source_sql() -> String {
    format!(
        r#"
INSERT INTO accounts (id, provider, label, kind, folder, created_at, credential_ref)
  VALUES ('acct', 'claude', 'Work', 'subscription', 'C:\Tjommie\accounts\acct', 'then', '{SECRET}');
INSERT INTO bots (id, name, color, shape, instructions, provider, model, autonomy, home_folder, project_folder,
                  browser, paused, created_at, account_id)
  VALUES ('{SCOUT}', 'Scout', 'teal', 'circle', 'Look around.', 'claude', 'sonnet', 'full',
          'C:\Tjommie\bots\{SCOUT}', 'D:\Code\app', 0, 0, '2026-01-01T00:00:00.000Z', 'acct'),
         ('{ROBIN}', 'Robin', 'red', 'pill', 'Sing.', 'codex', 'gpt', 'folder',
          'C:\Tjommie\bots\{ROBIN}', NULL, 0, 0, '2026-01-02T00:00:00.000Z', NULL);
INSERT INTO conversations (id, kind, bot_id) VALUES ('{SCOUT}', 'bot', '{SCOUT}'), ('{ROBIN}', 'bot', '{ROBIN}');
INSERT INTO room_members (room_id, bot_id) VALUES ('team', '{SCOUT}');
INSERT INTO bot_links (bot_id, target_bot_id) VALUES ('{SCOUT}', '{ROBIN}');
INSERT INTO allow_rules (bot_id, rule) VALUES ('{SCOUT}', 'Bash(ls)');
INSERT INTO messages (id, conversation_id, author, kind, body, status, created_at, seq)
  VALUES ('m1', '{SCOUT}', 'user', 'text', 'Hello Scout', 'done', 'then', 1),
         ('m2', '{SCOUT}', '{SCOUT}', 'text', 'Hello', 'done', 'then', 2),
         ('m3', 'team', 'user', 'text', 'Hello team', 'done', 'then', 1);
INSERT INTO sessions (bot_id, provider, account_id, cli_session_id, updated_at)
  VALUES ('{SCOUT}', 'claude', 'acct', '{SECRET}', 'then');
INSERT INTO devices (id, name, public_key, paired_at, push_token) VALUES ('d', 'Phone', '{SECRET}-key', 'then', '{SECRET}');
INSERT INTO remote_host (singleton, id, name, public_key, created_at) VALUES (1, 'h', 'Studio', '{SECRET}', 'then');
INSERT INTO pairing_codes (id, secret_hash, expires_at, created_at) VALUES ('p', '{SECRET}', 'then', 'then');
INSERT INTO routines (id, bot_id, name, prompt, days, times, time_zone, enabled, next_run_at, created_at)
  VALUES ('r1', '{SCOUT}', 'Morning', 'Report', '[1]', '["08:00"]', 'UTC', 1, '2026-01-03T08:00:00.000Z', 'then');
INSERT INTO approvals (id, bot_id, tool, summary, detail, status, message_id, created_at)
  VALUES ('a1', '{SCOUT}', 'Bash', 'ls', 'ls', 'approved', 'm2', 'then'),
         ('a2', '{SCOUT}', 'Bash', 'rm', 'rm', 'pending', 'm2', 'then');
INSERT INTO attachments (id, host_id, storage_name, original_name, byte_length, content_type, sha256, created_at)
  VALUES ('{FILE}', 'studio-host', '{FILE}.bin', 'plan.txt', 5, 'text/plain', 'x', 'then');
INSERT INTO message_attachments (message_id, attachment_index, attachment_id) VALUES ('m1', 0, '{FILE}');
"#
    )
}

/// A data root called "Studio", as copied from another computer.
fn source(dir: &Path) -> PathBuf {
    let root = dir.join("Studio");
    let paths = data_paths(&root).unwrap();
    db::open(&paths.db)
        .unwrap()
        .execute_batch(&source_sql())
        .unwrap();
    let scout = paths.bots.join(SCOUT);
    fs::create_dir_all(scout.join("chrome-profile")).unwrap();
    fs::write(scout.join("notes.md"), "# Scout's notes\n").unwrap();
    fs::write(scout.join(".credentials.json"), SECRET).unwrap();
    fs::write(scout.join("chrome-profile").join("Cookies"), SECRET).unwrap();
    fs::create_dir_all(paths.accounts.join("acct")).unwrap();
    fs::write(paths.accounts.join("acct").join("auth.json"), SECRET).unwrap();
    fs::write(paths.data.join("logins.sqlite"), SECRET).unwrap();
    let attachments = paths.shared_files.join("attachments");
    fs::create_dir_all(&attachments).unwrap();
    fs::write(attachments.join(format!("{FILE}.bin")), "plan!").unwrap();
    root
}

struct Target {
    _dir: TempDir,
    root: PathBuf,
    db: Mutex<Connection>,
}

fn target() -> Target {
    let dir = TempDir::new().unwrap();
    let root = dir.path().join("Here");
    let paths = data_paths(&root).unwrap();
    let db = db::open(&paths.db).unwrap();
    db.execute(
        "INSERT INTO settings (key, value) VALUES ('attachmentHostId', 'this-host')",
        [],
    )
    .unwrap();
    Target {
        _dir: dir,
        root,
        db: Mutex::new(db),
    }
}

fn everything(folder: &Path) -> ImportRun {
    ImportRun {
        folder: folder.to_string_lossy().into_owned(),
        agents: vec![SCOUT.to_owned(), ROBIN.to_owned()],
        history: true,
        routines: true,
        files: true,
    }
}

fn import(target: &Target, request: &ImportRun) -> Outcome {
    ingest::run(
        &target.db,
        &target.root,
        request,
        &AtomicBool::new(false),
        &mut |_, _| {},
    )
    .unwrap_or_else(|error| panic!("{}", error.message))
}

fn count(target: &Target, sql: &str) -> i64 {
    target
        .db
        .lock()
        .unwrap()
        .query_row(sql, [], |row| row.get(0))
        .unwrap()
}

fn files_under(dir: &Path, found: &mut Vec<PathBuf>) {
    for entry in fs::read_dir(dir).unwrap().flatten() {
        if entry.file_type().unwrap().is_dir() {
            files_under(&entry.path(), found);
        } else {
            found.push(entry.path());
        }
    }
}

#[test]
fn no_planted_secret_reaches_the_target() {
    let source_dir = TempDir::new().unwrap();
    let folder = source(source_dir.path());
    let target = target();
    let outcome = import(&target, &everything(&folder));
    assert_eq!(outcome.summary.imported, 2);
    target
        .db
        .lock()
        .unwrap()
        .execute_batch("PRAGMA wal_checkpoint(TRUNCATE)")
        .unwrap();
    let mut files = Vec::new();
    files_under(&target.root, &mut files);
    assert!(!files.is_empty());
    for file in files {
        let bytes = fs::read(&file).unwrap();
        assert!(
            !bytes
                .windows(SECRET.len())
                .any(|window| window == SECRET.as_bytes()),
            "{} holds a planted secret",
            file.display()
        );
    }
    let scout = target.root.join("bots").join(SCOUT);
    assert!(scout.join("notes.md").is_file());
    assert!(!scout.join(".credentials.json").exists());
    assert!(!scout.join("chrome-profile").exists());
    assert!(
        !target
            .root
            .join("import-staging")
            .read_dir()
            .unwrap()
            .any(|_| true)
    );
    assert_eq!(count(&target, "SELECT COUNT(*) FROM sessions"), 0);
    assert_eq!(count(&target, "SELECT COUNT(*) FROM accounts"), 0);
    assert_eq!(count(&target, "SELECT COUNT(*) FROM devices"), 0);
    // History, the finished approval, links, rules and the shared file come along; the pending approval doesn't.
    assert_eq!(count(&target, "SELECT COUNT(*) FROM messages"), 3);
    assert_eq!(count(&target, "SELECT COUNT(*) FROM approvals"), 1);
    assert_eq!(count(&target, "SELECT COUNT(*) FROM bot_links"), 1);
    assert_eq!(count(&target, "SELECT COUNT(*) FROM allow_rules"), 1);
    assert_eq!(
        count(
            &target,
            "SELECT COUNT(*) FROM message_attachments m JOIN attachments a ON a.id = m.attachment_id WHERE a.host_id = 'this-host'"
        ),
        1
    );
    assert!(
        target
            .root
            .join("shared-files")
            .join("attachments")
            .join(format!("{FILE}.bin"))
            .is_file()
    );
    assert_eq!(
        outcome.summary.needs_sign_in,
        vec![Provider::Claude, Provider::Codex]
    );
}

#[test]
fn imported_agents_ask_first_and_their_routines_are_paused() {
    let source_dir = TempDir::new().unwrap();
    let folder = source(source_dir.path());
    let target = target();
    let outcome = import(&target, &everything(&folder));
    assert_eq!(outcome.summary.routines_paused, 1);
    assert_eq!(
        count(&target, "SELECT COUNT(*) FROM bots WHERE autonomy != 'ask'"),
        0
    );
    assert_eq!(
        count(
            &target,
            "SELECT COUNT(*) FROM routines WHERE enabled = 0 AND next_run_at IS NULL"
        ),
        1
    );
    let state = ingest::state(&target.db.lock().unwrap()).unwrap();
    assert_eq!(state.choice, Some(ImportChoice::Imported));
    assert_eq!(state.last, Some(outcome.summary));
}

/// #53: a database made on Windows stores `C:\...` folders. They move under this root instead of failing.
#[test]
fn windows_made_folders_are_remapped_under_this_root() {
    let source_dir = TempDir::new().unwrap();
    let folder = source(source_dir.path());
    let target = target();
    let outcome = import(&target, &everything(&folder));
    let db = target.db.lock().unwrap();
    let (home, project, account): (String, Option<String>, Option<String>) = db
        .query_row(
            "SELECT home_folder, project_folder, account_id FROM bots WHERE id = ?1",
            [SCOUT],
            |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
        )
        .unwrap();
    assert_eq!(home, target.root.join("bots").join(SCOUT).to_string_lossy());
    assert_eq!((project, account), (None, None));
    assert_eq!(outcome.summary.needs_folder, vec!["Scout".to_owned()]);
    assert!(target.root.join("bots").join(ROBIN).join("inbox").is_dir());
}

#[test]
fn importing_twice_adds_nothing() {
    let source_dir = TempDir::new().unwrap();
    let folder = source(source_dir.path());
    let target = target();
    import(&target, &everything(&folder));
    let tables = [
        "bots",
        "messages",
        "routines",
        "approvals",
        "attachments",
        "room_members",
        "conversations",
    ];
    let before: Vec<i64> = tables
        .iter()
        .map(|table| count(&target, &format!("SELECT COUNT(*) FROM {table}")))
        .collect();
    let again = import(&target, &everything(&folder));
    assert_eq!((again.summary.imported, again.summary.skipped), (0, 2));
    let after: Vec<i64> = tables
        .iter()
        .map(|table| count(&target, &format!("SELECT COUNT(*) FROM {table}")))
        .collect();
    assert_eq!(before, after);
    let preview = ingest::preview(&target.db, &target.root, &folder).unwrap();
    assert!(
        preview
            .agents
            .iter()
            .all(|agent| agent.status == ImportAgentStatus::AlreadyHere)
    );
}

#[test]
fn a_name_already_here_is_renamed_and_team_history_follows_this_one() {
    let source_dir = TempDir::new().unwrap();
    let folder = source(source_dir.path());
    let target = target();
    target
        .db
        .lock()
        .unwrap()
        .execute_batch(
            "INSERT INTO bots (id, name, color, shape, instructions, provider, model, autonomy, home_folder, created_at)
               VALUES ('here', 'scout', 'blue', 'circle', '', 'claude', 'sonnet', 'ask', 'x', 'then');
             INSERT INTO messages (id, conversation_id, author, kind, body, status, created_at, seq)
               VALUES ('t1', 'team', 'user', 'text', 'Hi', 'done', 'then', 1),
                      ('t2', 'team', 'user', 'text', 'Hi again', 'done', 'then', 2);",
        )
        .unwrap();
    let preview = ingest::preview(&target.db, &target.root, &folder).unwrap();
    assert_eq!(preview.source, "Studio");
    assert_eq!(
        preview.agents[0].status,
        ImportAgentStatus::Renamed {
            to: "Scout (from Studio)".to_owned()
        }
    );
    import(&target, &everything(&folder));
    assert_eq!(
        count(
            &target,
            &format!(
                "SELECT COUNT(*) FROM bots WHERE id = '{SCOUT}' AND name = 'Scout (from Studio)'"
            )
        ),
        1
    );
    assert_eq!(
        count(&target, "SELECT seq FROM messages WHERE id = 'm3'"),
        3
    );
}

/// The preview gives each agent's shared files apart from its folder, so the app counts what the run checks.
#[test]
fn the_preview_counts_each_agents_shared_files() {
    let source_dir = TempDir::new().unwrap();
    let folder = source(source_dir.path());
    let target = target();
    let preview = ingest::preview(&target.db, &target.root, &folder).unwrap();
    let file_bytes: Vec<u64> = preview
        .agents
        .iter()
        .map(|agent| agent.file_bytes)
        .collect();
    assert_eq!(file_bytes, vec![5, 0]);
    assert!(preview.free_bytes.is_some());
}

#[test]
fn a_newer_source_is_refused() {
    let source_dir = TempDir::new().unwrap();
    let folder = source(source_dir.path());
    Connection::open(folder.join("data").join("tjommie.db"))
        .unwrap()
        .pragma_update(None, "user_version", MIGRATIONS.len() as i64 + 1)
        .unwrap();
    let target = target();
    let error = ingest::preview(&target.db, &target.root, &folder).unwrap_err();
    assert!(
        error.message.starts_with("Update Tjommie on this"),
        "{}",
        error.message
    );
    assert_eq!(count(&target, "SELECT COUNT(*) FROM bots"), 0);
}

#[test]
fn a_folder_without_a_database_is_refused() {
    let target = target();
    let empty = TempDir::new().unwrap();
    let error = ingest::preview(&target.db, &target.root, empty.path()).unwrap_err();
    assert_eq!(error.message, "This folder isn't a Tjommie data folder.");
}

/// A row that points at no agent: `foreign_key_check` finds it and nothing is read.
#[test]
fn a_damaged_database_is_refused() {
    let source_dir = TempDir::new().unwrap();
    let folder = source(source_dir.path());
    Connection::open(folder.join("data").join("tjommie.db"))
        .unwrap()
        .execute_batch(
            "PRAGMA foreign_keys = OFF;
             INSERT INTO allow_rules (bot_id, rule) VALUES ('no-such-agent', 'Bash(ls)');",
        )
        .unwrap();
    let target = target();
    let error = ingest::preview(&target.db, &target.root, &folder).unwrap_err();
    assert_eq!(
        error.message,
        "This folder's database is damaged, so it can't be imported."
    );
    assert_eq!(count(&target, "SELECT COUNT(*) FROM bots"), 0);
}

/// A merge that fails part-way (here at the messages) rolls back: no agent, no setting, no folder, no shared file.
#[test]
fn a_merge_that_fails_part_way_changes_nothing() {
    let source_dir = TempDir::new().unwrap();
    let folder = source(source_dir.path());
    let target = target();
    target
        .db
        .lock()
        .unwrap()
        .execute_batch(
            "CREATE TRIGGER fail_import BEFORE INSERT ON messages BEGIN SELECT RAISE(ABORT, 'disk trouble'); END;",
        )
        .unwrap();
    let error = ingest::run(
        &target.db,
        &target.root,
        &everything(&folder),
        &AtomicBool::new(false),
        &mut |_, _| {},
    )
    .err()
    .expect("the merge fails");
    assert!(error.message.contains("disk trouble"), "{}", error.message);
    assert_eq!(count(&target, "SELECT COUNT(*) FROM bots"), 0);
    assert_eq!(
        count(
            &target,
            "SELECT COUNT(*) FROM conversations WHERE kind = 'bot'"
        ),
        0
    );
    assert_eq!(
        count(
            &target,
            "SELECT COUNT(*) FROM settings WHERE key LIKE 'import.%'"
        ),
        0
    );
    assert!(!target.root.join("bots").read_dir().unwrap().any(|_| true));
    let mut files = Vec::new();
    files_under(&target.root.join("shared-files"), &mut files);
    assert!(files.is_empty(), "{files:?}");
}

#[test]
fn a_cancelled_import_changes_nothing() {
    let source_dir = TempDir::new().unwrap();
    let folder = source(source_dir.path());
    let target = target();
    let error = ingest::run(
        &target.db,
        &target.root,
        &everything(&folder),
        &AtomicBool::new(true),
        &mut |_, _| {},
    )
    .err()
    .expect("cancelled");
    assert_eq!(error.message, "The import was cancelled.");
    assert_eq!(count(&target, "SELECT COUNT(*) FROM bots"), 0);
    assert!(!target.root.join("bots").read_dir().unwrap().any(|_| true));
}

/// Without an attachment host here, shared files are not recorded, so none are copied to lie there unused.
#[test]
fn without_an_attachment_host_no_shared_file_is_copied() {
    let source_dir = TempDir::new().unwrap();
    let folder = source(source_dir.path());
    let target = target();
    target
        .db
        .lock()
        .unwrap()
        .execute("DELETE FROM settings WHERE key = 'attachmentHostId'", [])
        .unwrap();
    import(&target, &everything(&folder));
    assert_eq!(count(&target, "SELECT COUNT(*) FROM attachments"), 0);
    let attachments = target.root.join("shared-files").join("attachments");
    assert!(!attachments.join(format!("{FILE}.bin")).exists());
}

/// A source agent folder that is a link is neither counted nor copied: it could reach anywhere on this computer.
#[cfg(unix)]
#[test]
fn a_linked_agent_folder_is_neither_counted_nor_copied() {
    let source_dir = TempDir::new().unwrap();
    let folder = source(source_dir.path());
    let outside = source_dir.path().join("elsewhere");
    fs::create_dir_all(&outside).unwrap();
    fs::write(outside.join("private.txt"), "not for import").unwrap();
    let scout = folder.join("bots").join(SCOUT);
    fs::remove_dir_all(&scout).unwrap();
    std::os::unix::fs::symlink(&outside, &scout).unwrap();
    let target = target();
    let preview = ingest::preview(&target.db, &target.root, &folder).unwrap();
    let scout_preview = preview
        .agents
        .iter()
        .find(|agent| agent.id == SCOUT)
        .unwrap();
    assert_eq!(scout_preview.bytes, 0);
    import(&target, &everything(&folder));
    let home = target.root.join("bots").join(SCOUT);
    assert!(!home.join("private.txt").exists());
    assert!(home.join("notes.md").is_file());
}

#[test]
fn the_sweep_finishes_an_imported_folder_left_incoming() {
    let source_dir = TempDir::new().unwrap();
    let folder = source(source_dir.path());
    let target = target();
    import(&target, &everything(&folder));
    let bots = target.root.join("bots");
    fs::rename(bots.join(SCOUT), bots.join(format!("{SCOUT}.incoming"))).unwrap();
    ingest::sweep(&target.db.lock().unwrap(), &target.root);
    assert!(bots.join(SCOUT).join("notes.md").is_file());
    assert!(!bots.join(format!("{SCOUT}.incoming")).exists());
}

/// Marks a folder as last changed two days ago, older than the sweep's one day.
#[cfg(unix)]
fn age(path: &Path) {
    let then = std::time::SystemTime::now() - std::time::Duration::from_secs(2 * 24 * 60 * 60);
    fs::File::open(path).unwrap().set_modified(then).unwrap();
}

/// A stale `.incoming` of a live agent whose home exists is kept; one of an id that isn't an agent here goes.
#[cfg(unix)]
#[test]
fn the_sweep_never_deletes_a_live_agents_incoming_folder() {
    let source_dir = TempDir::new().unwrap();
    let folder = source(source_dir.path());
    let target = target();
    import(&target, &everything(&folder));
    let bots = target.root.join("bots");
    let kept = bots.join(format!("{SCOUT}.incoming"));
    let gone = bots.join("unknown-agent.incoming");
    for dir in [&kept, &gone] {
        fs::create_dir_all(dir).unwrap();
        fs::write(dir.join("notes.md"), "# Notes\n").unwrap();
        age(dir);
    }
    ingest::sweep(&target.db.lock().unwrap(), &target.root);
    assert!(kept.join("notes.md").is_file());
    assert!(bots.join(SCOUT).join("notes.md").is_file());
    assert!(!gone.exists());
}

/// Open lists refresh without a restart: `import.run` announces the new agents, their routines and their rooms.
#[tokio::test]
async fn a_run_announces_the_imported_agents_routines_and_rooms() {
    use daemon::server::{Handlers, Server, ServerOptions};
    let source_dir = TempDir::new().unwrap();
    let folder = source(source_dir.path());
    let root = common::TempRoot::new();
    let server = Server::start(ServerOptions {
        port: 0,
        token: "t".into(),
        handlers: Handlers::default(),
        allowed_origins: vec![],
        defer_requests: true,
    })
    .await
    .unwrap();
    let context = common::test_context(
        &root.0,
        server.broadcaster(),
        Arc::new(common::no_cli_setup()),
        Arc::new(common::MemoryKeys::default()),
    );
    server
        .activate("t", daemon::context::handlers(&context))
        .unwrap();
    let mut client = common::connect(server.port()).await;
    client.hello("t").await;
    let response = client
        .call(
            1,
            "import.run",
            serde_json::to_value(everything(&folder)).unwrap(),
        )
        .await;
    assert_eq!(response["result"]["imported"], 2, "{response}");
    let named = |name: &str| -> Vec<serde_json::Value> {
        client
            .events
            .iter()
            .filter(|event| event["event"] == name)
            .map(|event| event["data"].clone())
            .collect()
    };
    let bots: Vec<_> = named("bot.updated")
        .iter()
        .map(|bot| bot["id"].clone())
        .collect();
    assert_eq!(bots, vec![json!(SCOUT), json!(ROBIN)]);
    let routines = named("routine.updated");
    assert_eq!(routines.len(), 1);
    assert_eq!(routines[0]["enabled"], false);
    let rooms = named("room.updated");
    assert_eq!(rooms.len(), 1);
    // "team" is the Everyone room: it holds every agent, Robin too, though only Scout had a member row.
    assert_eq!(rooms[0]["id"], "team");
    assert_eq!(rooms[0]["everyone"], true);
    assert_eq!(rooms[0]["botIds"], json!([SCOUT, ROBIN]));
}
