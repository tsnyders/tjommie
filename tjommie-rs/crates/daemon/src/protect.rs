//! The folder-protection service from `daemon.ts:128-145`: the Codex data ACL pass (`win::acl::protect_codex_data`), the
//! status it last returned, a serialising queue so passes never overlap, and the 60 s throttle for passes nobody forced.
//! `refresh` is `refreshProtection`; callers force a pass after accounts or bot homes change.

use std::path::PathBuf;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use protocol::ErrorCode;
use protocol::model::Provider;
use rusqlite::Connection;
use tokio::time::Instant;

use crate::bots::list_stored_bots;
use crate::context::Db;
use crate::remote_sign_in::pending_folders;
use crate::server::RpcError;
#[cfg(windows)]
use crate::win::acl::protect_codex_data;
use crate::win::acl::{BotHome, ProtectedAccount, ProtectedPaths, Protection};
#[cfg(unix)]
use crate::win::acl::{Mode, PassResult, finish, plan_targets};

/// How long an unforced `refresh` waits before running another pass (`Date.now() - lastProtectionAt < 60_000`).
const THROTTLE: Duration = Duration::from_secs(60);

/// The pass off Windows: there are no ACLs and no Codex sandbox group, so what the Windows pass denies a worker, this
/// one keeps to the owner with the file mode: folders `0o700` and files `0o600` (the same targets, found the same safe
/// way, so a link or a path outside the data root is refused here too). Blocking; call it off the runtime.
///
/// The data root itself is not touched here: this pass relies on it having been created `0o700` (`paths`, A2), and on
/// the daemon token having been created `0o600`, so nothing under it is reachable by another user.
#[cfg(unix)]
pub fn protect_codex_data(
    paths: &ProtectedPaths,
    bot_homes: &[BotHome],
    accounts: Option<&[ProtectedAccount]>,
) -> Protection {
    use std::os::unix::fs::PermissionsExt;
    let mut plan = plan_targets(paths, bot_homes, accounts);
    // Codex's sandbox setup is a Windows step: its absence is not a reason to hold Codex back here.
    plan.setup_missing = false;
    // A folder that isn't there yet has nothing to keep private. On a Mac the first pass runs before the default
    // accounts are made, so saying so only logged a Windows-style warning (#65).
    if cfg!(target_os = "macos") {
        plan.expected.clear();
    }
    let (mut failures, mut applied) = (vec![], 0);
    for target in plan
        .targets
        .iter()
        .filter(|target| target.mode == Mode::Deny)
    {
        let mode = if target.folder { 0o700 } else { 0o600 };
        match std::fs::set_permissions(&target.path, std::fs::Permissions::from_mode(mode)) {
            Ok(()) => applied += 1,
            Err(error) => failures.push(format!("{}: {error}", target.path.display())),
        }
    }
    let report = finish(
        &plan,
        Ok(PassResult {
            sid: None,
            group_missing: false,
            failures,
            applied,
        }),
    );
    report.info.iter().for_each(|line| println!("{line}"));
    report.errors.iter().for_each(|line| eprintln!("{line}"));
    report.protection
}

/// One pass over the protected folders. [`FolderProtection::new`] uses the real, native one; tests substitute their own.
pub type Pass = Arc<
    dyn Fn(&ProtectedPaths, &[BotHome], Option<&[ProtectedAccount]>) -> Protection + Send + Sync,
>;

/// `listAccounts(db)` as the pass wants it: every account folder and its provider. The accounts store supplies it.
pub type ListAccounts =
    Arc<dyn Fn(&Connection) -> Result<Vec<ProtectedAccount>, RpcError> + Send + Sync>;

struct Inner {
    protection: Protection,
    last: Option<Instant>,
}

pub struct FolderProtection {
    paths: ProtectedPaths,
    db: Db,
    list_accounts: ListAccounts,
    pass: Pass,
    inner: Mutex<Inner>,
    /// `aclQueue`: one pass at a time, in the order they were asked for.
    queue: tokio::sync::Mutex<()>,
}

impl FolderProtection {
    /// `initial` is what the synchronous pass before SQLite opens returned (`protectCodexData(paths)`, see
    /// [`FolderProtection::first_pass`]); the status stays that until the first [`FolderProtection::refresh`].
    pub fn new(
        paths: ProtectedPaths,
        db: Db,
        list_accounts: ListAccounts,
        initial: Protection,
    ) -> Arc<Self> {
        Self::with_pass(
            paths,
            db,
            list_accounts,
            initial,
            Arc::new(protect_codex_data),
        )
    }

    pub fn with_pass(
        paths: ProtectedPaths,
        db: Db,
        list_accounts: ListAccounts,
        initial: Protection,
        pass: Pass,
    ) -> Arc<Self> {
        Arc::new(Self {
            paths,
            db,
            list_accounts,
            pass,
            inner: Mutex::new(Inner {
                protection: initial,
                last: None,
            }),
            queue: tokio::sync::Mutex::new(()),
        })
    }

    /// `protectCodexData(paths)`: the only synchronous pass. It finishes before SQLite opens. Blocking.
    pub fn first_pass(paths: &ProtectedPaths) -> Protection {
        protect_codex_data(paths, &[], None)
    }

    fn inner(&self) -> MutexGuard<'_, Inner> {
        self.inner.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// `protection`: what the last pass found.
    pub fn status(&self) -> Protection {
        self.inner().protection
    }

    /// `protection.reason`: why Codex isn't ready, if it isn't.
    pub fn reason(&self) -> Option<&'static str> {
        self.status().reason()
    }

    /// `refreshProtection(force, override)`. Unforced calls within 60 s of the last pass do nothing. `override_home`
    /// replaces that bot's home folder and provider in this pass, for a provider change not yet saved.
    pub async fn refresh(
        &self,
        force: bool,
        override_home: Option<BotHome>,
    ) -> Result<(), RpcError> {
        let _turn = self.queue.lock().await;
        if !force && self.inner().last.is_some_and(|at| at.elapsed() < THROTTLE) {
            return Ok(());
        }
        let (db, list_accounts) = (self.db.clone(), self.list_accounts.clone());
        let accounts_dir = self.paths.accounts.clone();
        let (mut homes, accounts) = blocking(move || -> Result<_, RpcError> {
            let db = db.lock().unwrap_or_else(PoisonError::into_inner);
            let homes: Vec<BotHome> = list_stored_bots(&db)?
                .into_iter()
                .map(|bot| BotHome {
                    id: bot.id,
                    home_folder: PathBuf::from(bot.home_folder),
                    provider: bot.provider,
                })
                .collect();
            let mut accounts = list_accounts(&db)?;
            drop(db);
            // A sign-in finished from another device has a folder, and soon a login in it, before it has an account.
            for (id, folder) in pending_folders(&accounts_dir) {
                if accounts.iter().all(|account| account.id != id) {
                    accounts.push(ProtectedAccount {
                        id,
                        provider: Provider::Claude,
                        folder,
                    });
                }
            }
            Ok((homes, accounts))
        })
        .await??;
        if let Some(over) = &override_home {
            for home in homes.iter_mut().filter(|home| home.id == over.id) {
                *home = over.clone();
            }
        }
        let (paths, pass) = (self.paths.clone(), self.pass.clone());
        let status = blocking(move || pass(&paths, &homes, Some(&accounts))).await?;
        let mut inner = self.inner();
        inner.protection = status;
        inner.last = Some(Instant::now());
        Ok(())
    }
}

async fn blocking<T: Send + 'static>(
    work: impl FnOnce() -> T + Send + 'static,
) -> Result<T, RpcError> {
    tokio::task::spawn_blocking(work).await.map_err(|_| {
        RpcError::new(
            ErrorCode::Internal,
            "Folder protection stopped unexpectedly.",
        )
    })
}
