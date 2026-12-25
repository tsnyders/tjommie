//! Forward-compatibility tests for unknown providers (0.9.2).

mod common;

use std::collections::BTreeMap;
use std::io;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use common::{TempRoot, test_db};
use daemon::account_quota::{UsageFetch, UsageResponse};
use daemon::accounts_store::{
    get_default_account, get_fallback_account, list_accounts, remove_account,
};
use daemon::bots::{
    UNKNOWN_PROVIDER_ERROR, create_bot, delete_bot, get_stored_bot, list_stored_bots, update_bot,
};
use daemon::cli::{CliChild, CliCommand, CliHost, LaunchOptions};
use daemon::providers::StartOptions;
use daemon::queue::{NewWork, WorkSource, enqueue};
use daemon::routines::create_routine;
use daemon::runner::{Runner, RunnerDeps, cli_session_factory};
use daemon::server::RpcError;
use daemon::setup::Setup;
use futures_util::future::BoxFuture;
use protocol::ErrorCode;
use protocol::model::{BotInput, BotPatch, Provider, RoutineInput};
use rusqlite::{Connection, params};
use serde_json::json;

fn insert_future_bot(db: &Connection, root: &std::path::Path, id: &str, name: &str) {
    let home = root.join("bots").join(id);
    std::fs::create_dir_all(home.join("inbox")).unwrap();
    db.execute(
        "INSERT INTO bots (id, name, color, shape, instructions, provider, model, account_id, autonomy, home_folder, project_folder, browser, paused, created_at)
         VALUES (?1, ?2, 'blue', 'circle', 'Future instructions', 'future', 'future-model', NULL, 'folder', ?3, NULL, 0, 0, '2026-12-01T00:00:00.000Z')",
        params![id, name, home.to_string_lossy()],
    )
    .unwrap();
    db.execute(
        "INSERT INTO conversations (id, kind, bot_id) VALUES (?1, 'bot', ?1)",
        [id],
    )
    .unwrap();
}

fn insert_future_account(
    db: &Connection,
    root: &std::path::Path,
    id: &str,
    is_default: bool,
    is_fallback: bool,
) {
    let folder = root.join("accounts").join(id);
    db.execute(
        "INSERT INTO accounts (id, provider, label, kind, folder, created_at, is_default, is_fallback)
         VALUES (?1, 'future', 'Future Account', 'subscription', ?2, '2026-12-01T00:00:00.000Z', ?3, ?4)",
        params![
            id,
            folder.to_string_lossy(),
            i64::from(is_default),
            i64::from(is_fallback)
        ],
    )
    .unwrap();
}

fn raw_provider(db: &Connection, table: &str, id: &str) -> String {
    db.query_row(
        &format!("SELECT provider FROM {table} WHERE id = ?1"),
        [id],
        |row| row.get(0),
    )
    .unwrap()
}

#[test]
fn stored_future_bot_lists_preserves_provider_on_update_refuses_mutations_and_deletes() {
    let root = TempRoot::new();
    let db = test_db(&root.0);
    insert_future_bot(&db, &root.0, "future-1", "FutureBot");
    insert_future_account(&db, &root.0, "acc-future-1", true, false);
    insert_future_account(&db, &root.0, "acc-future-2", false, true);

    // Listing decodes unknown providers cleanly without breaking known records.
    let bots = list_stored_bots(&db).unwrap();
    assert_eq!(bots.len(), 1);
    assert_eq!(bots[0].provider, Provider::Unknown);
    assert_eq!(bots[0].name, "FutureBot");

    let accounts = list_accounts(&db, false).unwrap();
    assert_eq!(accounts.len(), 2);
    assert_eq!(accounts[0].provider, Provider::Unknown);
    assert!(get_default_account(&db, Provider::Unknown).is_err());
    assert!(
        get_fallback_account(&db, Provider::Unknown)
            .unwrap()
            .is_none()
    );

    // Updating another field preserves the stored SQLite provider string ("future").
    let updated = update_bot(
        &db,
        "future-1",
        &BotPatch {
            name: Some("RenamedFuture".into()),
            instructions: Some("Updated instructions".into()),
            ..BotPatch::default()
        },
    )
    .unwrap();
    assert_eq!(updated.name, "RenamedFuture");
    assert_eq!(updated.provider, Provider::Unknown);
    assert_eq!(raw_provider(&db, "bots", "future-1"), "future");

    // Mutating provider, model, or account pin on an unknown bot is refused; "unknown" is never written.
    for bad_patch in [
        BotPatch {
            provider: Some(Provider::Unknown),
            model: Some("future-model".into()),
            ..BotPatch::default()
        },
        BotPatch {
            model: Some("other-model".into()),
            ..BotPatch::default()
        },
        BotPatch {
            account_id: Some(Some("acc-1".into())),
            ..BotPatch::default()
        },
    ] {
        let bad_update = update_bot(&db, "future-1", &bad_patch).unwrap_err();
        assert_eq!(bad_update.code, ErrorCode::BadParams);
        assert_eq!(raw_provider(&db, "bots", "future-1"), "future");
    }

    // ACL planning denies unknown bot homes and existing unknown account folders without failing when absent.
    std::fs::create_dir_all(root.0.join("data")).unwrap();
    let paths = daemon::win::acl::ProtectedPaths::new(&root.0);
    let homes = vec![daemon::win::acl::BotHome {
        id: "future-1".into(),
        home_folder: root.0.join("bots").join("future-1"),
        provider: Provider::Unknown,
    }];
    let existing_acc = root.0.join("accounts").join("acc-future-existing");
    std::fs::create_dir_all(&existing_acc).unwrap();
    let accounts = vec![
        daemon::win::acl::ProtectedAccount {
            id: "acc-future-existing".into(),
            provider: Provider::Unknown,
            folder: existing_acc.clone(),
        },
        daemon::win::acl::ProtectedAccount {
            id: "acc-future-missing".into(),
            provider: Provider::Unknown,
            folder: root.0.join("accounts").join("acc-future-missing"),
        },
    ];
    let plan = daemon::win::acl::plan_targets(&paths, &homes, Some(&accounts));
    assert!(plan.failures.is_empty(), "{:?}", plan.failures);
    assert!(
        plan.expected
            .iter()
            .all(|entry| !entry.contains("acc-future-missing")),
        "{:?}",
        plan.expected
    );
    assert!(
        plan.targets
            .iter()
            .any(|t| t.path == root.0.join("bots").join("future-1")
                && t.mode == daemon::win::acl::Mode::Deny)
    );
    assert!(
        plan.targets
            .iter()
            .any(|t| t.path == existing_acc && t.mode == daemon::win::acl::Mode::Deny)
    );

    let bad_create: BotInput = serde_json::from_value(json!({
        "name": "BadBot",
        "color": "blue",
        "shape": "circle",
        "instructions": "",
        "provider": "claude",
        "model": "sonnet"
    }))
    .unwrap();
    let bad_create = BotInput {
        provider: Provider::Unknown,
        ..bad_create
    };
    assert_eq!(
        create_bot(&db, &root.0.join("bots"), &bad_create)
            .unwrap_err()
            .code,
        ErrorCode::BadParams
    );

    // Removing one default unknown account must not promote another unknown account.
    remove_account(&db, "acc-future-1").unwrap();
    let remaining = list_accounts(&db, false).unwrap();
    assert_eq!(remaining.len(), 1);
    assert!(!remaining[0].is_default);

    // Routines cannot be created for an unknown-provider bot.
    let routine_input: RoutineInput = serde_json::from_value(json!({
        "botId": "future-1",
        "name": "Daily",
        "prompt": "Hello",
        "days": [1],
        "times": ["09:00"],
        "timeZone": "UTC"
    }))
    .unwrap();
    let routine_err = create_routine(&db, &routine_input, 0).unwrap_err();
    assert_eq!(routine_err.code, ErrorCode::BadState);
    assert_eq!(routine_err.message, UNKNOWN_PROVIDER_ERROR);

    // Deleting the unknown-provider bot stays possible.
    delete_bot(&db, "future-1").unwrap();
    assert!(get_stored_bot(&db, "future-1").is_err());
}

struct NoCli;

impl CliHost for NoCli {
    fn launch<'a>(
        &'a self,
        _cmd: &'a CliCommand,
        _args: Vec<String>,
        _options: LaunchOptions,
    ) -> BoxFuture<'a, io::Result<CliChild>> {
        Box::pin(async { Err(io::Error::from(io::ErrorKind::NotFound)) })
    }
}

struct NoFetch;

impl UsageFetch for NoFetch {
    fn get<'a>(
        &'a self,
        _url: &'a str,
        _headers: &'a [(&'static str, String)],
        _timeout: Duration,
    ) -> BoxFuture<'a, Result<UsageResponse, String>> {
        Box::pin(async { Err("no network in tests".to_owned()) })
    }
}

#[tokio::test]
async fn runner_never_starts_or_spawns_unknown_provider_and_returns_plain_error() {
    let root = TempRoot::new();
    let db = Arc::new(Mutex::new(test_db(&root.0)));
    insert_future_bot(&db.lock().unwrap(), &root.0, "future-1", "FutureBot");
    let host = Arc::new(NoCli);
    let factory = cli_session_factory(host.clone());
    let bot = get_stored_bot(&db.lock().unwrap(), "future-1").unwrap();
    let err = match factory(
        &bot,
        StartOptions {
            cwd: bot.home_folder.clone(),
            extra_dirs: Vec::new(),
            model: bot.model.clone(),
            instructions: String::new(),
            autonomy: bot.autonomy,
            codex_sandbox_ready: false,
            allow_rules: Vec::new(),
            resume_id: None,
            resume_cost_usd: None,
            env: BTreeMap::new(),
            api_key: None,
            max_budget_usd: None,
            mcp_servers: Vec::new(),
        },
    ) {
        Ok(_) => panic!("unknown provider must never construct a CLI session"),
        Err(error) => error,
    };
    assert_eq!(err, UNKNOWN_PROVIDER_ERROR);

    let setup = Setup::new(host, Arc::new(NoFetch));
    let broadcast = Arc::new(|_| Ok(()));
    let runner = Runner::new(RunnerDeps {
        log: Arc::new(|_, _| {}),
        ..RunnerDeps::new(db.clone(), broadcast, factory, setup)
    });
    runner.start().unwrap();

    let send_err: RpcError = runner.submit("future-1", "hello", &[]).unwrap_err();
    assert_eq!(send_err.code, ErrorCode::BadState);
    assert_eq!(send_err.message, UNKNOWN_PROVIDER_ERROR);

    let deliver_err: RpcError = runner
        .deliver(NewWork::new("future-1", WorkSource::You, "hello"))
        .unwrap_err();
    assert_eq!(deliver_err.code, ErrorCode::BadState);
    assert_eq!(deliver_err.message, UNKNOWN_PROVIDER_ERROR);

    // A work item queued before downgrade also refuses to run.
    let queued = enqueue(
        &db.lock().unwrap(),
        &NewWork::new("future-1", WorkSource::You, "queued"),
    )
    .unwrap();
    let queued_err = runner.deliver(queued).unwrap_err();
    assert_eq!(queued_err.code, ErrorCode::BadState);
    assert_eq!(queued_err.message, UNKNOWN_PROVIDER_ERROR);

    // Bot view reports NeedsSetup with the plain update message and never falls back to Claude/Codex.
    let view = runner.to_bot(bot);
    assert_eq!(view.state, protocol::model::BotState::NeedsSetup);
    assert_eq!(view.setup_reason.as_deref(), Some(UNKNOWN_PROVIDER_ERROR));
}
