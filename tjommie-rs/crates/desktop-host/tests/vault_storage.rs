//! The login vault's storage: the cases of the retired TypeScript `login-vault.test.ts` that concern records and secrets,
//! and the cross-implementation checks against the TypeScript vault, frozen in `fixtures/ts-oracles/` by
//! `fixtures/ts-oracles/record.ts` (see git history): the namespaces it gave, the records file it wrote, which secrets it
//! accepted and how it read stored blobs. What this no longer checks: the TypeScript reading a records file or a
//! Credential Manager entry that Rust wrote; Rust instead writes rows, schema and blobs byte-identical to the TypeScript's.
//! Each test works in a fresh folder under %TEMP%, so its Credential Manager targets live in a namespace of their own.
//! Every target a test creates is deleted when the test ends, even when the test fails.

// Windows Credential Manager itself, so no M3 task frees it; the Keychain's own tests are credman's and device_keys' (macOS plan M1.2, M1.3).
#![cfg(windows)]
#![allow(
    clippy::expect_used,
    clippy::unwrap_used,
    clippy::panic,
    clippy::indexing_slicing
)]

use desktop_host::owner_safety::test_root;
use desktop_host::spawn;
use desktop_host::vault::credential::{self, LoginCredentials, login_target, namespace};
use desktop_host::vault::storage::{VaultError, VaultRecords, VaultSecret, validate_vault_secret};
use protocol::vault::{LoginEntry, LoginOrigin};
use rusqlite::Connection;
use serde::Deserialize;
use std::fs;
use std::path::{Path, PathBuf};
use tempfile::TempDir;
use uuid::Uuid;

/// A password that no record, log or fixture output may contain.
const SECRET: &str = "Synthetic-Login-Secret-ABSENT-FROM-OUTPUT-7d14";
const TIME: &str = "2026-11-15T10:00:00.000Z";

/// A test's folder, its Credential Manager namespace and every reference it created. Dropping it deletes those targets,
/// so a failing test leaves nothing behind in Credential Manager.
struct Sandbox {
    root: TempDir,
    ns: String,
    references: Vec<String>,
}

impl Sandbox {
    fn new() -> Self {
        let root = test_root().expect("a folder under %TEMP%");
        let ns = namespace(root.path()).expect("a namespace");
        Self {
            root,
            ns,
            references: Vec::new(),
        }
    }

    fn records_path(&self) -> PathBuf {
        self.root.path().join("data").join("logins.sqlite")
    }

    fn credentials(&self) -> LoginCredentials {
        LoginCredentials::new(self.root.path()).expect("credentials for this folder")
    }

    fn track(&mut self, reference: &str) {
        self.references.push(reference.to_owned());
    }
}

impl Drop for Sandbox {
    fn drop(&mut self) {
        for reference in &self.references {
            if let Some(target) = login_target(&self.ns, reference) {
                // A target the test never reached is not there, which is fine.
                let _ = credential::delete_blob(&target);
            }
        }
    }
}

fn origin() -> LoginOrigin {
    LoginOrigin::new("https://login.invalid").expect("a valid origin")
}

fn login(id: &str, bot: &str, revision: u64) -> LoginEntry {
    LoginEntry {
        id: id.to_owned(),
        name: "Synthetic account".to_owned(),
        origin: origin(),
        bot_id: bot.to_owned(),
        revision,
        created_at: TIME.to_owned(),
        updated_at: TIME.to_owned(),
    }
}

/// What the TypeScript `JSON.stringify(entry)` writes for the same login. Stored rows must match it byte for byte.
fn stored_json(entry: &LoginEntry) -> String {
    format!(
        r#"{{"id":"{}","name":"{}","origin":"{}","botId":"{}","revision":{},"createdAt":"{}","updatedAt":"{}"}}"#,
        entry.id,
        entry.name,
        entry.origin.as_str(),
        entry.bot_id,
        entry.revision,
        entry.created_at,
        entry.updated_at
    )
}

fn contains(haystack: &[u8], needle: &str) -> bool {
    haystack
        .windows(needle.len())
        .any(|window| window == needle.as_bytes())
}

fn with_suffix(path: &Path, suffix: &str) -> PathBuf {
    let mut text = path.as_os_str().to_owned();
    text.push(suffix);
    PathBuf::from(text)
}

/// Fills the records with `rows` valid logins written straight to SQL, which is quicker than the entry limit's
/// own O(n) check. Returns the first row's id and reference.
fn fill(path: &Path, rows: usize) -> (String, String) {
    let db = Connection::open(path).expect("the records open");
    let mut first = None;
    for index in 0..rows {
        let entry = login(&Uuid::new_v4().to_string(), "bot", 1);
        let reference = Uuid::new_v4().to_string();
        db.execute(
            "INSERT INTO logins VALUES (?1,?2,?3)",
            (&entry.id, stored_json(&entry), &reference),
        )
        .expect("the row is inserted");
        if index == 0 {
            first = Some((entry.id.clone(), reference));
        }
    }
    first.expect("at least one row")
}

#[test]
fn records_hold_metadata_and_an_opaque_reference_never_the_password() {
    let mut sandbox = Sandbox::new();
    let id = Uuid::new_v4().to_string();
    let mut records = VaultRecords::open(&sandbox.records_path()).expect("records open");
    let reference = records.prepare().expect("a reference is journalled");
    sandbox.track(&reference);
    sandbox
        .credentials()
        .write(&reference, &VaultSecret::new("alice", SECRET))
        .expect("the secret is written");
    records
        .saved(&login(&id, "bot", 1), &reference, None)
        .expect("the login is saved");
    assert!(records.pending().expect("pending").is_empty());
    assert_eq!(
        records.get(&id, Some(1)).expect("the login").reference,
        reference
    );
    drop(records);

    let path = sandbox.records_path();
    for file in [path.clone(), with_suffix(&path, "-wal")] {
        if let Ok(bytes) = fs::read(&file) {
            assert!(
                !contains(&bytes, SECRET),
                "{} holds the password",
                file.display()
            );
        }
    }
    let secret = sandbox
        .credentials()
        .read(&reference)
        .expect("read")
        .expect("the secret is in Credential Manager");
    assert_eq!(secret.password(), SECRET);
}

#[test]
fn replacing_a_login_keeps_the_old_secret_pending_until_it_is_deleted() {
    let mut sandbox = Sandbox::new();
    let mut records = VaultRecords::open(&sandbox.records_path()).expect("records open");
    let creds = sandbox.credentials();
    let id = Uuid::new_v4().to_string();

    let first = records.prepare().expect("prepare");
    sandbox.track(&first);
    creds
        .write(&first, &VaultSecret::new("alice", SECRET))
        .expect("write");
    records
        .saved(&login(&id, "bot", 1), &first, None)
        .expect("first save");

    let second = records.prepare().expect("prepare");
    sandbox.track(&second);
    creds
        .write(&second, &VaultSecret::new("alice", "second-secret"))
        .expect("write");
    records
        .saved(&login(&id, "bot", 2), &second, Some(1))
        .expect("the edit");

    assert_eq!(records.pending().expect("pending"), vec![first.clone()]);
    assert_eq!(
        records.get(&id, Some(2)).expect("current").reference,
        second
    );
    assert!(matches!(
        records.get(&id, Some(1)),
        Err(VaultError::Changed)
    ));

    creds
        .delete(&first)
        .expect("the replaced secret is deleted");
    assert!(creds.read(&first).expect("read").is_none());
    records
        .deleted(&first)
        .expect("the journal entry is cleared");
    assert!(records.pending().expect("pending").is_empty());
}

#[test]
fn a_pending_deletion_survives_a_restart() {
    let mut sandbox = Sandbox::new();
    let path = sandbox.records_path();
    let id = Uuid::new_v4().to_string();
    let mut records = VaultRecords::open(&path).expect("records open");
    let reference = records.prepare().expect("prepare");
    sandbox.track(&reference);
    sandbox
        .credentials()
        .write(&reference, &VaultSecret::new("alice", SECRET))
        .expect("write");
    records
        .saved(&login(&id, "bot", 1), &reference, None)
        .expect("save");

    records.deleting(&id, 1).expect("the login is marked");
    assert!(records.list(None).expect("list").is_empty());
    assert_eq!(records.pending().expect("pending"), vec![reference.clone()]);
    drop(records);

    let records = VaultRecords::open(&path).expect("reopen after a restart");
    assert_eq!(records.pending().expect("pending"), vec![reference.clone()]);
    sandbox
        .credentials()
        .delete(&reference)
        .expect("the secret is deleted");
    records
        .deleted(&reference)
        .expect("the journal entry clears");
    assert!(records.pending().expect("pending").is_empty());
}

#[test]
fn a_missing_or_changed_login_is_refused_with_the_typescript_wording() {
    let sandbox = Sandbox::new();
    let mut records = VaultRecords::open(&sandbox.records_path()).expect("records open");
    let id = Uuid::new_v4().to_string();

    let missing = records.get(&id, None).expect_err("no such login");
    assert_eq!(missing.to_string(), "This login no longer exists.");

    records
        .saved(&login(&id, "bot", 1), &Uuid::new_v4().to_string(), None)
        .expect("save");
    let changed = records.get(&id, Some(2)).expect_err("the revision moved");
    assert_eq!(
        changed.to_string(),
        "This login changed. Refresh Logins before continuing."
    );
    assert!(matches!(records.deleting(&id, 2), Err(VaultError::Changed)));
}

#[test]
fn list_filters_by_bot_in_insertion_order() {
    let sandbox = Sandbox::new();
    let mut records = VaultRecords::open(&sandbox.records_path()).expect("records open");
    let (first, second, third) = (
        Uuid::new_v4().to_string(),
        Uuid::new_v4().to_string(),
        Uuid::new_v4().to_string(),
    );
    records
        .saved(
            &login(&first, "bot-a", 1),
            &Uuid::new_v4().to_string(),
            None,
        )
        .expect("save");
    records
        .saved(
            &login(&second, "bot-b", 1),
            &Uuid::new_v4().to_string(),
            None,
        )
        .expect("save");
    records
        .saved(
            &login(&third, "bot-a", 1),
            &Uuid::new_v4().to_string(),
            None,
        )
        .expect("save");

    let all: Vec<String> = records
        .list(None)
        .expect("list")
        .into_iter()
        .map(|entry| entry.id)
        .collect();
    assert_eq!(all, vec![first.clone(), second, third.clone()]);
    let bot_a: Vec<String> = records
        .list(Some("bot-a"))
        .expect("list")
        .into_iter()
        .map(|entry| entry.id)
        .collect();
    assert_eq!(bot_a, vec![first, third]);
}

#[test]
fn the_1001st_login_is_refused_but_an_existing_one_can_still_be_saved() {
    let sandbox = Sandbox::new();
    let path = sandbox.records_path();
    drop(VaultRecords::open(&path).expect("records open"));
    let (existing_id, existing_reference) = fill(&path, 1000);

    let mut records = VaultRecords::open(&path).expect("reopen");
    let newcomer = Uuid::new_v4().to_string();
    let refused = records
        .saved(
            &login(&newcomer, "bot", 1),
            &Uuid::new_v4().to_string(),
            None,
        )
        .expect_err("the entry limit");
    assert_eq!(refused.to_string(), "Logins has reached its entry limit.");

    let edited = Uuid::new_v4().to_string();
    records
        .saved(&login(&existing_id, "bot", 2), &edited, Some(1))
        .expect("an edit does not add an entry");
    assert_eq!(
        records.pending().expect("pending"),
        vec![existing_reference]
    );
}

#[test]
fn a_stored_login_with_an_extra_key_is_refused_as_the_strict_schema_refuses_it() {
    let sandbox = Sandbox::new();
    let path = sandbox.records_path();
    let id = Uuid::new_v4().to_string();
    drop(VaultRecords::open(&path).expect("records open"));
    let db = Connection::open(&path).expect("open");
    let clean = stored_json(&login(&id, "bot", 1));
    db.execute(
        "INSERT INTO logins VALUES (?1,?2,?3)",
        (&id, &clean, Uuid::new_v4().to_string()),
    )
    .expect("insert");
    let records = VaultRecords::open(&path).expect("reopen");
    assert_eq!(records.list(None).expect("a clean row lists").len(), 1);

    let with_extra = format!(
        r#"{{"id":"{id}","name":"Synthetic account","origin":"https://login.invalid","botId":"bot","revision":1,"createdAt":"{TIME}","updatedAt":"{TIME}","extra":1}}"#
    );
    db.execute("UPDATE logins SET data=?1 WHERE id=?2", (&with_extra, &id))
        .expect("update");
    assert!(matches!(records.list(None), Err(VaultError::InvalidEntry)));
}

#[test]
fn a_records_folder_behind_a_junction_is_refused() {
    let sandbox = Sandbox::new();
    let real = sandbox.root.path().join("real");
    fs::create_dir(&real).expect("the real folder");
    let link = sandbox.root.path().join("linked");
    let mut command = spawn::command("cmd");
    let status = command
        .args(["/C", "mklink", "/J"])
        .arg(&link)
        .arg(&real)
        .status()
        .expect("cmd runs");
    assert!(status.success(), "mklink /J failed");

    let refused = VaultRecords::open(&link.join("logins.sqlite"))
        .expect_err("a junction in the records path");
    assert!(matches!(refused, VaultError::Storage));
}

#[test]
fn a_secret_with_a_line_break_is_refused_before_credential_manager_is_touched() {
    let mut sandbox = Sandbox::new();
    let creds = sandbox.credentials();
    let reference = Uuid::new_v4().to_string();
    sandbox.track(&reference);

    let refused = creds
        .write(&reference, &VaultSecret::new("alice", "line\nbreak"))
        .expect_err("a line break is refused");
    assert_eq!(
        refused.to_string(),
        "Enter a username and password without line breaks, within the protected storage limit."
    );
    assert!(creds.read(&reference).expect("read").is_none());
}

#[test]
fn credential_manager_keeps_a_website_login_in_its_own_namespace() {
    let mut sandbox = Sandbox::new();
    let creds = sandbox.credentials();
    let reference = Uuid::new_v4().to_string();
    sandbox.track(&reference);
    let password = format!("{SECRET} with spaces");

    creds
        .write(
            &reference,
            &VaultSecret::new("Person With Spaces", password.clone()),
        )
        .expect("write");
    let read = creds.read(&reference).expect("read").expect("present");
    assert_eq!(read.username(), "Person With Spaces");
    assert_eq!(read.password(), password);

    let target = login_target(&sandbox.ns, &reference).expect("a target");
    let parts: Vec<&str> = target.split('/').collect();
    assert_eq!(parts.len(), 4);
    assert_eq!(parts[0], "Tjommie");
    assert_eq!(parts[1], sandbox.ns);
    assert_eq!(parts[2], "login");
    assert_eq!(parts[3], reference);
    assert_eq!(sandbox.ns.len(), 24);
    assert!(
        sandbox
            .ns
            .bytes()
            .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
    );

    creds.delete(&reference).expect("delete");
    assert!(creds.read(&reference).expect("read").is_none());
}

#[test]
fn a_malformed_reference_fails_closed_without_credential_manager() {
    let sandbox = Sandbox::new();
    let creds = sandbox.credentials();
    let secret = VaultSecret::new("alice", "pw");
    assert!(matches!(creds.read("../escape"), Err(VaultError::Storage)));
    assert!(matches!(
        creds.write("ABCDEF00-0000-4000-8000-000000000123", &secret),
        Err(VaultError::Storage)
    ));
    assert!(matches!(creds.delete("short"), Err(VaultError::Storage)));
}

/// What the TypeScript vault did, frozen in `fixtures/ts-oracles/vault.json`.
#[derive(Deserialize)]
struct Oracle {
    root: String,
    namespaces: Vec<OracleNamespace>,
    records: OracleRecords,
    secret: OracleSecret,
    secrets: Vec<OracleSecretCase>,
    blobs: Vec<OracleBlob>,
}

#[derive(Deserialize)]
struct OracleNamespace {
    root: String,
    namespace: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct OracleRecords {
    steps: Vec<OracleStep>,
    pending: Vec<String>,
    list: Vec<LoginEntry>,
    list_bot: Vec<LoginEntry>,
    rows: Vec<OracleRow>,
    schema: Vec<OracleSchema>,
    journal_mode: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct OracleStep {
    save: LoginEntry,
    reference: String,
    previous_revision: Option<u64>,
}

#[derive(Debug, PartialEq, Eq, Deserialize)]
struct OracleRow {
    id: String,
    data: String,
    reference: String,
}

#[derive(Debug, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
struct OracleSchema {
    #[serde(rename = "type")]
    kind: String,
    name: String,
    table_name: String,
    sql: Option<String>,
}

#[derive(Deserialize)]
struct OracleSecret {
    reference: String,
    username: String,
    password: String,
    target: String,
    blob: String,
}

#[derive(Deserialize)]
struct OracleSecretCase {
    username: String,
    password: String,
    accepted: bool,
}

/// A stored blob and what the TypeScript read made of it: a secret or an error.
#[derive(Deserialize)]
struct OracleBlob {
    blob: String,
    username: Option<String>,
    password: Option<String>,
    error: Option<String>,
}

fn oracle() -> Oracle {
    serde_json::from_str(include_str!("fixtures/ts-oracles/vault.json")).expect("vault.json parses")
}

/// The records file the TypeScript vault wrote, as it wrote it.
const TYPESCRIPT_RECORDS: &[u8] = include_bytes!("fixtures/ts-oracles/vault.sqlite");

fn rows(path: &Path) -> Vec<OracleRow> {
    let db = Connection::open(path).expect("the records open");
    let mut statement = db
        .prepare("SELECT id, data, reference FROM logins ORDER BY rowid")
        .expect("prepare");
    statement
        .query_map([], |row| {
            Ok(OracleRow {
                id: row.get(0)?,
                data: row.get(1)?,
                reference: row.get(2)?,
            })
        })
        .expect("query")
        .collect::<Result<_, _>>()
        .expect("the rows read")
}

fn schema(path: &Path) -> (Vec<OracleSchema>, String) {
    let db = Connection::open(path).expect("the records open");
    let mut statement = db
        .prepare("SELECT type, name, tbl_name, sql FROM sqlite_master ORDER BY name")
        .expect("prepare");
    let schema = statement
        .query_map([], |row| {
            Ok(OracleSchema {
                kind: row.get(0)?,
                name: row.get(1)?,
                table_name: row.get(2)?,
                sql: row.get(3)?,
            })
        })
        .expect("query")
        .collect::<Result<_, _>>()
        .expect("the schema reads");
    let journal_mode = db
        .query_row("PRAGMA journal_mode", [], |row| row.get(0))
        .expect("the journal mode");
    (schema, journal_mode)
}

#[test]
fn every_data_root_gets_the_namespace_the_typescript_vault_gave_it() {
    let oracle = oracle();
    assert!(oracle.namespaces.len() >= 2);
    for case in &oracle.namespaces {
        assert_eq!(
            namespace(Path::new(&case.root)).expect("a namespace"),
            case.namespace,
            "the namespace of {}",
            case.root
        );
    }
    let ns = namespace(Path::new(&oracle.root)).expect("a namespace");
    assert_eq!(
        login_target(&ns, &oracle.secret.reference).as_deref(),
        Some(oracle.secret.target.as_str())
    );
}

#[test]
fn rust_reads_the_records_the_typescript_vault_wrote() {
    let oracle = oracle();
    let sandbox = Sandbox::new();
    let path = sandbox.records_path();
    fs::create_dir_all(path.parent().expect("a parent")).expect("the data folder");
    fs::write(&path, TYPESCRIPT_RECORDS).expect("the TypeScript records are copied");

    let records = VaultRecords::open(&path).expect("Rust opens the TypeScript records");
    assert_eq!(records.list(None).expect("list"), oracle.records.list);
    assert_eq!(
        records.list(Some("bot")).expect("list"),
        oracle.records.list_bot
    );
    assert_eq!(records.pending().expect("pending"), oracle.records.pending);
    for row in &oracle.records.rows {
        let stored = records.get(&row.id, None).expect("the TypeScript's login");
        assert_eq!(stored.reference, row.reference);
        assert_eq!(stored_json(&stored.entry), row.data);
    }
}

#[test]
fn rust_writes_the_records_the_typescript_vault_wrote() {
    let oracle = oracle();
    let sandbox = Sandbox::new();
    let path = sandbox.records_path();
    let mut records = VaultRecords::open(&path).expect("records open");
    for step in &oracle.records.steps {
        records
            .saved(&step.save, &step.reference, step.previous_revision)
            .expect("the TypeScript's save");
    }
    assert_eq!(records.pending().expect("pending"), oracle.records.pending);
    drop(records);

    assert_eq!(rows(&path), oracle.records.rows, "byte-identical rows");
    assert_eq!(
        schema(&path),
        (oracle.records.schema, oracle.records.journal_mode),
        "the same tables, indexes and journal"
    );
}

#[test]
fn rust_accepts_and_refuses_the_secrets_the_typescript_vault_did() {
    let oracle = oracle();
    assert!(oracle.secrets.iter().any(|case| case.accepted));
    assert!(oracle.secrets.iter().any(|case| !case.accepted));
    for (index, case) in oracle.secrets.iter().enumerate() {
        let secret = VaultSecret::new(case.username.clone(), case.password.clone());
        assert_eq!(
            validate_vault_secret(&secret).is_ok(),
            case.accepted,
            "secret case {index}"
        );
    }
}

#[test]
fn rust_writes_and_reads_credential_manager_blobs_as_the_typescript_vault_did() {
    let oracle = oracle();
    let mut sandbox = Sandbox::new();
    let creds = sandbox.credentials();
    let reference = oracle.secret.reference.clone();
    sandbox.track(&reference);
    let target = login_target(&sandbox.ns, &reference).expect("a target");

    creds
        .write(
            &reference,
            &VaultSecret::new(
                oracle.secret.username.clone(),
                oracle.secret.password.clone(),
            ),
        )
        .expect("write");
    let blob = credential::read_blob(&target)
        .expect("read")
        .expect("present");
    assert_eq!(
        blob.as_slice(),
        oracle.secret.blob.as_bytes(),
        "byte-identical blob"
    );

    for (index, case) in oracle.blobs.iter().enumerate() {
        credential::write_blob(&target, case.blob.as_bytes()).expect("the blob is stored");
        let read = creds.read(&reference);
        match (&case.username, &case.password, &case.error) {
            (Some(username), Some(password), None) => {
                let secret = read.expect("read").expect("present");
                assert_eq!(
                    (secret.username(), secret.password()),
                    (username.as_str(), password.as_str()),
                    "blob case {index}"
                );
            }
            (None, None, Some(error)) => {
                let refused = read.expect_err("the TypeScript refused this blob");
                assert_eq!(&refused.to_string(), error, "blob case {index}");
            }
            _ => panic!("a blob case has a secret or an error"),
        }
    }
}
