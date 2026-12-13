//! `tjommie-daemon import --from <root> [--replace]`: a one-way copy of an install into this build's data root, so a
//! dev build can run against real data (spec §4). The source is only read: SQLite files go through the backup API,
//! which is safe while that install runs.

use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use rusqlite::Connection;

use crate::fsid;
use crate::migration::{Roots, back_up, copy_tree, detach, identity, ignore_missing, plain};
use crate::paths::data_paths;
use crate::win::cred::{self, Namespace};

/// What `copy_secrets` re-wrote, so an import that found none can say so.
#[derive(Debug, PartialEq, Eq)]
pub struct Secrets {
    pub account_keys: usize,
    pub logins: usize,
}

/// Whether `to` is inside the production data root. Unix can't rule that out when the root is unknown, so that is an
/// error; Windows without `%LOCALAPPDATA%` has no production root.
fn in_production(to: &Path, production: Option<PathBuf>) -> io::Result<bool> {
    match production {
        Some(production) => fsid::is_within(to, &production),
        None if cfg!(windows) => Ok(false),
        None => Err(io::Error::other("there is no home folder to find it in")),
    }
}

/// `copy_data`, then `copy_secrets`.
pub fn run(from: &Path, to: &Path, replace: bool) -> io::Result<Secrets> {
    copy_data(from, to, replace)?;
    copy_secrets(from, to)
}

/// Copies `tjommie.db`, `logins.sqlite` and `bots\`, then detaches the copy from the source install: it forgets the
/// paired phones, this PC's remote identity and the project teams, and bot and account folders under the source root
/// move to `to`.
/// Refuses a target that already has a database unless `replace`, and never writes into the source root.
pub fn copy_data(from: &Path, to: &Path, replace: bool) -> io::Result<()> {
    // The guards compare file identities (`fsid`), which every spelling of a folder shares: `\\?\`, junctions, 8.3
    // names and UNC loopback shares. When that can't be told, the import is refused.
    let refuse = |inside: io::Result<bool>, message: &str| match inside {
        Ok(false) => Ok(()),
        Ok(true) => Err(io::Error::other(message.to_owned())),
        Err(error) => Err(io::Error::other(format!(
            "{message} Tjommie couldn't tell where {} is: {error}",
            to.display()
        ))),
    };
    refuse(
        fsid::is_within(to, from),
        "Tjommie can't import into the source data root or a folder inside it.",
    )?;
    refuse(
        in_production(to, cred::production_root()),
        "Tjommie won't import into the production data root. Set TJOMMIE_HOME to a dev root.",
    )?;
    let source = identity(from)?;
    // The copy is written, and its folders named, the way this install spells its own root.
    let target = plain(&std::path::absolute(to)?);
    let (source, target) = (Path::new(&source), Path::new(&target));
    let source_db = source.join("data").join("tjommie.db");
    if !source_db.is_file() {
        return Err(io::Error::other(format!(
            "There is no Tjommie database at {}.",
            source_db.display()
        )));
    }
    if target.join("data").join("tjommie.db").exists() && !replace {
        return Err(io::Error::other(format!(
            "{} already has a Tjommie database. Import again with --replace to overwrite it.",
            target.display()
        )));
    }

    // Everything is staged under `.partial` names first, so a failed import leaves an earlier one as it was.
    let paths = data_paths(target)?;
    let logins = paths.data.join("logins.sqlite");
    let staged = |path: &Path| {
        let mut name = path.as_os_str().to_owned();
        name.push(".partial");
        PathBuf::from(name)
    };
    let (staged_db, staged_logins, staged_bots) =
        (staged(&paths.db), staged(&logins), staged(&paths.bots));
    remove_files(&[&staged_db, &staged_logins])?;
    ignore_missing(fs::remove_dir_all(&staged_bots))?;
    back_up(&source_db, &staged_db)?;
    let source_logins = source.join("data").join("logins.sqlite");
    if source_logins.is_file() {
        back_up(&source_logins, &staged_logins)?;
    }
    copy_tree(&source.join("bots"), &staged_bots, &mut |_| Ok(()))?;
    let roots = Roots {
        from,
        source: &source.to_string_lossy(),
        target: &target.to_string_lossy(),
    };
    detach(&staged_db, &roots).map_err(io::Error::other)?;

    // The swap. A database's old -wal must go with it, or SQLite would replay it into the new one.
    let swapped = (|| {
        remove_files(&[&paths.db, &logins])?;
        put_in_place(&staged_db, &paths.db)?;
        if source_logins.is_file() {
            put_in_place(&staged_logins, &logins)?;
        }
        ignore_missing(fs::remove_dir_all(&paths.bots))
            .map_err(|error| naming(&paths.bots, error))?;
        put_in_place(&staged_bots, &paths.bots)
    })();
    swapped.map_err(|error| {
        io::Error::new(
            error.kind(),
            format!(
                "{error} Close the Tjommie daemon that uses {} and import again.",
                target.display()
            ),
        )
    })
}

/// An error that says which file it was about.
fn naming(path: &Path, error: io::Error) -> io::Error {
    io::Error::new(
        error.kind(),
        format!("Couldn't replace {}: {error}.", path.display()),
    )
}

fn put_in_place(staged: &Path, path: &Path) -> io::Result<()> {
    fs::rename(staged, path).map_err(|error| naming(path, error))
}

/// Re-writes the source's `account/` and `login/` secrets under this root's namespace. The `remote-host` and
/// `relay-login` keys and the worker passwords stay behind: the new install makes its own.
pub fn copy_secrets(from: &Path, to: &Path) -> io::Result<Secrets> {
    // The source named its secrets after its root as it spelled it, most likely as given here; an 8.3 or `\\?\`
    // spelling gives another namespace, so the canonical one is tried too. The target is named as this install
    // spells its own root.
    let mut sources = vec![Namespace::new(from)?];
    let canonical = Namespace::new(Path::new(&identity(from)?))?;
    if canonical.short() != sources[0].short() {
        sources.push(canonical);
    }
    let target = Namespace::new(to)?;
    let data = to.join("data");
    let mut secrets = Secrets {
        account_keys: 0,
        logins: 0,
    };
    for id in column(&data.join("tjommie.db"), "SELECT id FROM accounts")? {
        let from = sources
            .iter()
            .map(|source| source.account_target(&id))
            .collect::<Result<Vec<_>, _>>()
            .map_err(io::Error::other)?;
        let to = target.account_target(&id).map_err(io::Error::other)?;
        secrets.account_keys += usize::from(copy_secret(&from, &to)?);
    }
    let logins = data.join("logins.sqlite");
    if logins.is_file() {
        for reference in column(&logins, "SELECT reference FROM logins")? {
            let from: Vec<String> = sources
                .iter()
                .filter_map(|source| source.login_target(&reference))
                .collect();
            if let Some(to) = target.login_target(&reference) {
                secrets.logins += usize::from(copy_secret(&from, &to)?);
            }
        }
    }
    Ok(secrets)
}

/// Copies the first of `from` that holds a secret. Says whether one did.
fn copy_secret(from: &[String], to: &str) -> io::Result<bool> {
    for target in from {
        if let Some(secret) = cred::read(target)? {
            cred::write(to, &secret)?;
            return Ok(true);
        }
    }
    Ok(false)
}

/// SQLite databases with their sidecar files.
fn remove_files(databases: &[&Path]) -> io::Result<()> {
    for database in databases {
        for suffix in ["", "-wal", "-shm", "-journal"] {
            let mut file = database.as_os_str().to_owned();
            file.push(suffix);
            ignore_missing(fs::remove_file(&file))
                .map_err(|error| naming(Path::new(&file), error))?;
        }
    }
    Ok(())
}

fn column(db: &Path, sql: &str) -> io::Result<Vec<String>> {
    let db = Connection::open(db).map_err(io::Error::other)?;
    let mut statement = db.prepare(sql).map_err(io::Error::other)?;
    statement
        .query_map([], |row| row.get(0))
        .map_err(io::Error::other)?
        .collect::<Result<_, _>>()
        .map_err(io::Error::other)
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;

    #[test]
    fn an_unknown_production_root_refuses_the_import() {
        assert!(in_production(Path::new("/isolated/tjommie-test"), None).is_err());
    }
}
