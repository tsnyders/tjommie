//! What the `import` CLI and the folder import share: reading a live install's files safely and moving its stored
//! folders under another root.

use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use rusqlite::backup::NO_PROGRESS;
use rusqlite::config::DbConfig;
use rusqlite::{Connection, MAIN_DB};

use crate::fsid;

pub mod ingest;

/// The Claude CLI's sign-in is never copied: refresh-token rotation would sign one of the two installs out.
pub(crate) const CLAUDE_SIGN_IN: &str = ".credentials.json";

/// A bot's browser profile (`browser-manager.ts:14`) holds its signed-in web sessions, so it stays behind too. It is
/// also locked while that browser runs.
pub(crate) const BROWSER_PROFILE: &str = "chrome-profile";

/// The project-team schema (migration 11), children first: its foreign keys have no `ON DELETE CASCADE`.
pub(crate) const PROJECT_TEAM_TABLES: [&str; 9] = [
    "task_evaluations",
    "task_integrations",
    "task_attempts",
    "project_tasks",
    "project_members",
    "projects",
    "project_repositories",
    "project_bot_leases",
    "task_requests",
];

/// `new Date().toISOString()` in SQL.
pub(crate) const NOW: &str = "strftime('%Y-%m-%dT%H:%M:%fZ', 'now')";

/// What a path names, for comparing roots: `fs::canonicalize` of its deepest existing part, which sees through
/// junctions, 8.3 names and `\\?\`, then the rest as written. `bots.ts` checks project folders with
/// `realpathSync.native` the same way.
pub(crate) fn identity(path: &Path) -> io::Result<String> {
    let absolute = std::path::absolute(path)?;
    let mut existing = absolute.as_path();
    while !existing.exists() {
        match existing.parent() {
            Some(parent) => existing = parent,
            None => return Ok(plain(&absolute)), // Not even the drive exists.
        }
    }
    let rest = absolute
        .strip_prefix(existing)
        .expect("an ancestor is a prefix");
    Ok(plain(&fs::canonicalize(existing)?.join(rest)))
}

/// A path as text, without a `\\?\` prefix or a trailing separator.
pub(crate) fn plain(path: &Path) -> String {
    let text = path.to_string_lossy();
    let text = match text.strip_prefix(r"\\?\UNC\") {
        Some(share) => format!(r"\\{share}"),
        None => text.strip_prefix(r"\\?\").unwrap_or(&text).to_owned(),
    };
    text.trim_end_matches(std::path::MAIN_SEPARATOR).to_owned()
}

/// What follows `root` in `path` (empty, or starting with `\`), if `path` is `root` or inside it. Windows ignores case.
#[cfg(windows)]
pub(crate) fn inside<'a>(path: &'a str, root: &str) -> Option<&'a str> {
    let mut chars = path.char_indices();
    for expected in root.chars() {
        let (_, actual) = chars.next()?;
        if !actual.to_lowercase().eq(expected.to_lowercase()) {
            return None;
        }
    }
    let rest = &path[chars.offset()..];
    (rest.is_empty() || rest.starts_with('\\')).then_some(rest)
}

/// What follows `root` in `path` (empty, or starting with `/`), if `path` is `root` or inside it, compared by path
/// components. Both come from `identity`, so they are spelled alike and have no trailing separator.
#[cfg(unix)]
pub(crate) fn inside<'a>(path: &'a str, root: &str) -> Option<&'a str> {
    Path::new(path).strip_prefix(root).ok()?;
    path.get(root.len()..)
}

pub(crate) fn ignore_missing(result: io::Result<()>) -> io::Result<()> {
    match result {
        Err(error) if error.kind() != io::ErrorKind::NotFound => Err(error),
        _ => Ok(()),
    }
}

/// A read-write connection that never writes. A read-only one would leave behind the `-wal` and `-shm` it creates;
/// this one removes them when it closes. A `-wal` that was already there (the install is running, or crashed) must
/// not be checkpointed into its database on close, so it is left as found; then the `-shm` that SQLite built to read
/// it stays too, and goes if it wasn't there before. SQLite may still refresh an `-shm` that was. An orphan `-shm`
/// with no `-wal` beside it (left by a crash) is deleted by SQLite's own cleanup when this last connection closes.
pub(crate) fn back_up(source: &Path, target: &Path) -> io::Result<()> {
    let sidecar = |suffix: &str| {
        let mut name = source.as_os_str().to_owned();
        name.push(suffix);
        PathBuf::from(name)
    };
    let (wal, shm) = (sidecar("-wal"), sidecar("-shm"));
    let (had_wal, had_shm) = (wal.exists(), shm.exists());
    let copied = (|| {
        let db = Connection::open(source)?;
        if had_wal {
            db.set_db_config(DbConfig::SQLITE_DBCONFIG_NO_CKPT_ON_CLOSE, true)?;
        }
        db.backup(MAIN_DB, target, NO_PROGRESS)
    })();
    if !had_shm {
        let _ = fs::remove_file(&shm); // Best effort: the source install may have opened it meanwhile.
    }
    copied.map_err(io::Error::other)
}

/// Folders and regular files, without the Claude sign-in or browser profiles. Links are skipped: they could reach
/// outside the root. `copied` hears each file's size once it is copied; an error from it stops the copy.
pub(crate) fn copy_tree(
    from: &Path,
    to: &Path,
    copied: &mut dyn FnMut(u64) -> io::Result<()>,
) -> io::Result<()> {
    fs::create_dir_all(to)?;
    if !is_real_dir(from) {
        return Ok(());
    }
    for entry in fs::read_dir(from)? {
        let entry = entry?;
        let kind = entry.file_type()?;
        let (source, target) = (entry.path(), to.join(entry.file_name()));
        if kind.is_dir() && entry.file_name() != BROWSER_PROFILE {
            copy_tree(&source, &target, copied)?;
        } else if kind.is_file() && entry.file_name() != CLAUDE_SIGN_IN {
            let bytes = fs::copy(&source, &target).map_err(|error| {
                io::Error::new(
                    error.kind(),
                    format!("Couldn't copy {}: {error}", source.display()),
                )
            })?;
            copied(bytes)?;
        }
    }
    Ok(())
}

/// The source root as it really is (its identity) and as it was given, and the target as this install spells it.
pub(crate) struct Roots<'a> {
    pub(crate) from: &'a Path,
    pub(crate) source: &'a str,
    pub(crate) target: &'a str,
}

/// Where a stored folder goes. It moves under the target if it is spelled under the source root (one of its own
/// ancestors is that root, by `fsid`; this also moves a junction spelled inside the source, which isn't copied, so
/// the moved path finds nothing instead of sharing it), or if what it names is in the source (a link elsewhere into
/// it, placed by its canonical path). A doubt fails the import loudly; `None` leaves the folder as it is.
pub(crate) fn rebased(path: &str, roots: &Roots) -> io::Result<Option<String>> {
    // A Windows path means nothing here: it parses as one relative name.
    #[cfg(unix)]
    if is_windows_path(path) {
        return Err(io::Error::other(format!(
            "This database was made on Windows (it stores the folder {path}), so it can't be imported on this computer."
        )));
    }
    let stored = Path::new(path);
    let lost = || {
        io::Error::other(format!(
            "Tjommie can't tell where {path} is in the source data root, so it won't import it."
        ))
    };
    // Unix keeps `..` in an absolute path, so a missing part followed by it could lead anywhere. Windows resolves it.
    #[cfg(unix)]
    if stored
        .components()
        .any(|part| part == std::path::Component::ParentDir)
    {
        return Err(lost());
    }
    for ancestor in stored.ancestors() {
        if located(fsid::same_location(ancestor, roots.from))? {
            let rest = stored
                .strip_prefix(ancestor)
                .expect("an ancestor is a prefix");
            return Ok(Some(plain(&Path::new(roots.target).join(rest))));
        }
    }
    if !located(fsid::is_within(stored, roots.from))? {
        return Ok(None);
    }
    match inside(&identity(stored)?, roots.source) {
        Some(rest) => Ok(Some(format!("{}{rest}", roots.target))),
        None => Err(lost()),
    }
}

/// `C:\...`, `C:/...` or `\\server\...`.
#[cfg(unix)]
pub(crate) fn is_windows_path(path: &str) -> bool {
    matches!(path.as_bytes(), [drive, b':', b'\\' | b'/', ..] if drive.is_ascii_alphabetic())
        || path.starts_with(r"\\")
}

/// A folder that is not itself a link: a linked root could reach outside the data folder.
fn is_real_dir(path: &Path) -> bool {
    fs::symlink_metadata(path).is_ok_and(|metadata| metadata.file_type().is_dir())
}

/// What `copy_tree` would copy, in bytes.
pub(crate) fn tree_size(from: &Path) -> u64 {
    if !is_real_dir(from) {
        return 0;
    }
    let Ok(entries) = fs::read_dir(from) else {
        return 0;
    };
    entries
        .flatten()
        .map(|entry| match entry.file_type() {
            Ok(kind) if kind.is_dir() && entry.file_name() != BROWSER_PROFILE => {
                tree_size(&entry.path())
            }
            Ok(kind) if kind.is_file() && entry.file_name() != CLAUDE_SIGN_IN => {
                entry.metadata().map_or(0, |metadata| metadata.len())
            }
            _ => 0,
        })
        .sum()
}

/// A path on which nothing exists (its drive is gone) names no place in the source.
pub(crate) fn located(inside: io::Result<bool>) -> io::Result<bool> {
    match inside {
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(false),
        other => other,
    }
}

pub(crate) fn detach(db: &Path, roots: &Roots) -> rusqlite::Result<()> {
    let mut db = Connection::open(db)?;
    let tx = db.transaction()?;
    tx.execute_batch("DELETE FROM devices; DELETE FROM remote_host; DELETE FROM pairing_codes;")?;
    // Project teams point at git repositories and worktrees outside the root, which a copy would then work in.
    for table in PROJECT_TEAM_TABLES {
        tx.execute(&format!("DELETE FROM {table}"), [])?;
    }
    // Live work would run in both installs (paid turns, duplicate messages), and live task work would act on attempts
    // that are gone. It ends as failed, the way the daemon ends work itself, and routines are paused. A waiting
    // exchange fails with the turn that would answer it (`team.ts:399-400`), or its asker would wait forever.
    // Finished rows keep their history; sessions keyed by a task's context are never matched again.
    tx.execute_batch(&format!(
        "UPDATE work_items SET status = 'failed', ended_at = {NOW} WHERE status IN ('queued', 'running');
         UPDATE exchanges SET status = 'failed', reply = 'Imported while waiting.', replied_at = {NOW}
           WHERE status = 'waiting';
         UPDATE routines SET enabled = 0;"
    ))?;
    // The daemon uses these folders as stored, so copies left pointing into the source would write there.
    for (table, folder) in [("bots", "home_folder"), ("accounts", "folder")] {
        let rows: Vec<(String, String)> = tx
            .prepare(&format!("SELECT id, {folder} FROM {table}"))?
            .query_map([], |row| Ok((row.get(0)?, row.get(1)?)))?
            .collect::<Result<_, _>>()?;
        for (id, path) in rows {
            let moved = rebased(&path, roots)
                .map_err(|error| rusqlite::Error::ToSqlConversionFailure(error.into()))?;
            if let Some(moved) = moved {
                tx.execute(
                    &format!("UPDATE {table} SET {folder} = ?1 WHERE id = ?2"),
                    [moved, id],
                )?;
            }
        }
    }
    tx.commit()
}
