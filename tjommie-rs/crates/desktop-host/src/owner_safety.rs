//! Keeps every build but production off the owner's data (spec §4): %LOCALAPPDATA%\Tjommie (the data folder) and
//! %APPDATA%\Tjommie (Electron's profile), and anything inside them, however the path is spelled. They also keep to
//! local drives and refuse to start when LOCALAPPDATA or APPDATA is unset. Disposable identities (e2e, the update test)
//! must also stay under %TEMP%.
//!
//! On macOS (plan M1.3) the owner's folder is `~/Library/Application Support/Tjommie`, a non-production build refuses to start
//! when HOME is unset, and the comparison folds `..`, follows links and ignores case (APFS is case-insensitive).
//!
//! Electron's `owner-safety.ts` is a different guard: a test-only snapshot of the owner's folders and registry before
//! and after a run. That one is ported when a Phase 3 test runs an installer or a real app (M8).

use std::path::{Component, Path, PathBuf};

use crate::identity::{DataRoot, Identity};

#[derive(Debug)]
pub struct Refused(pub String);

impl std::fmt::Display for Refused {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

/// Refuses `root` unless `identity` may use it: production may use any root; every other identity is refused the
/// owner's folders, and a disposable identity anything outside %TEMP%.
pub fn assert_root_allowed(root: &Path, identity: &Identity) -> Result<(), Refused> {
    check(root, identity, owner_folders().as_deref())?;
    if identity.data_root == DataRoot::Disposable && !within(root, &std::env::temp_dir()) {
        return Err(Refused(format!(
            "{} keeps its data under %TEMP%, not in {}",
            identity.product,
            root.display()
        )));
    }
    Ok(())
}

/// A fresh folder under %TEMP% for one test, removed when dropped. On Unix it is made under the temp folder as the OS
/// resolves it: macOS reaches `/var/folders/…` through `/var`, a link to `/private/var`, and code that refuses any link
/// on the way (the login vault's records) must not meet the OS's own in a test's root.
pub fn test_root() -> std::io::Result<tempfile::TempDir> {
    let temp = if cfg!(windows) {
        std::env::temp_dir()
    } else {
        std::fs::canonicalize(std::env::temp_dir())?
    };
    let root = tempfile::Builder::new()
        .prefix("tjommie-test-")
        .tempdir_in(temp)?;
    if within(root.path(), &std::env::temp_dir()) {
        Ok(root)
    } else {
        Err(std::io::Error::other(format!(
            "{} is not under %TEMP%",
            root.path().display()
        )))
    }
}

/// The owner's folders: `%LOCALAPPDATA%\Tjommie` and `%APPDATA%\Tjommie`, or on macOS
/// `~/Library/Application Support/Tjommie`. `None` when a variable they come from is unset or empty.
fn owner_folders() -> Option<Vec<PathBuf>> {
    let folder = |name| {
        std::env::var_os(name)
            .filter(|value| !value.is_empty())
            .map(PathBuf::from)
    };
    let bases = if cfg!(target_os = "macos") {
        vec![folder("HOME")?.join("Library").join("Application Support")]
    } else {
        vec![folder("LOCALAPPDATA")?, folder("APPDATA")?]
    };
    Some(bases.into_iter().map(|base| base.join("Tjommie")).collect())
}

fn check(root: &Path, identity: &Identity, owners: Option<&[PathBuf]>) -> Result<(), Refused> {
    if identity.name == "production" {
        return Ok(());
    }
    // Unknown owner folders rule nothing out (review F3).
    let Some(owners) = owners else {
        return Err(Refused(format!(
            "{} needs {} set to keep off the owner's data",
            identity.product,
            if cfg!(target_os = "macos") {
                "HOME"
            } else {
                "LOCALAPPDATA and APPDATA"
            }
        )));
    };
    if !on_local_drive(root) {
        return Err(Refused(format!(
            "{} keeps its data on a local drive, not {}",
            identity.product,
            root.display()
        )));
    }
    for owner in owners {
        if within(root, owner) {
            return Err(Refused(format!(
                "{} must not use the owner's {} (resolved from {})",
                identity.product,
                owner.display(),
                root.display()
            )));
        }
    }
    Ok(())
}

/// A share reaches the owner's folder under another name (\\localhost\C$\...), so local drives only (review F2).
#[cfg(windows)]
fn on_local_drive(root: &Path) -> bool {
    use std::path::Prefix;
    matches!(
        resolve(root).components().next(),
        Some(Component::Prefix(prefix)) if matches!(prefix.kind(), Prefix::Disk(_) | Prefix::VerbatimDisk(_))
    )
}

/// A POSIX path has no share prefix: once resolved it is absolute on this machine's file system. (A network volume mounted
/// under `/Volumes` that resolves into the owner's folder is still refused by the owner-folder check.)
#[cfg(not(windows))]
fn on_local_drive(root: &Path) -> bool {
    resolve(root).has_root()
}

/// Whether `path` is `base` or inside it, compared as the OS resolves them: absolute, `..` folded, links and short
/// names followed where the path exists, and case-insensitive.
fn within(path: &Path, base: &Path) -> bool {
    let path = components(&resolve(path));
    let base = components(&resolve(base));
    path.starts_with(&base)
}

fn components(path: &Path) -> Vec<String> {
    path.components()
        .map(|part| part.as_os_str().to_string_lossy().to_lowercase())
        .collect()
}

/// The path as Windows would open it: the deepest part that exists, canonicalized, with the rest appended.
#[cfg(windows)]
fn resolve(path: &Path) -> PathBuf {
    use std::ffi::OsString;
    let absolute = std::path::absolute(path).unwrap_or_else(|_| path.to_path_buf());
    let mut rest: Vec<OsString> = Vec::new();
    let mut existing = absolute.as_path();
    loop {
        if let Ok(real) = std::fs::canonicalize(existing) {
            return rest
                .iter()
                .rev()
                .fold(real, |resolved, part| resolved.join(part));
        }
        match (existing.parent(), existing.file_name()) {
            (Some(parent), Some(name)) => {
                rest.push(name.to_owned());
                existing = parent;
            }
            _ => return absolute,
        }
    }
}

/// The path as macOS would open it: one part at a time, each canonicalized while it exists (so a link is followed before
/// a `..` after it), `..` folded, and the parts that don't exist yet appended as written. `std::path::absolute` keeps `..`
/// on POSIX, so the fold happens here.
#[cfg(not(windows))]
fn resolve(path: &Path) -> PathBuf {
    let absolute = std::path::absolute(path).unwrap_or_else(|_| path.to_path_buf());
    let mut resolved = PathBuf::new();
    for part in absolute.components() {
        match part {
            Component::CurDir => {}
            Component::ParentDir => {
                resolved.pop();
            }
            part => {
                resolved.push(part);
                if let Ok(real) = std::fs::canonicalize(&resolved) {
                    resolved = real;
                }
            }
        }
    }
    resolved
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::identity::{DEV, E2E, PRODUCTION};

    /// The owner's folders of a test: `<local>/Tjommie` and `<roaming>/Tjommie`.
    fn owners(local: &Path, roaming: &Path) -> Vec<PathBuf> {
        vec![local.join("Tjommie"), roaming.join("Tjommie")]
    }

    #[test]
    fn refuses_prod_root_for_dev() {
        let base = tempfile::tempdir().unwrap();
        let local = base.path().join("Local");
        let roaming = base.path().join("Roaming");
        std::fs::create_dir_all(local.join("Tjommie").join("data")).unwrap();
        std::fs::create_dir_all(local.join("Tjommie-rs")).unwrap();
        let owners = owners(&local, &roaming);
        let refused = |root: &Path| check(root, &DEV, Some(&owners)).is_err();
        // The owner's data folder and Electron's profile, however the path is spelled.
        assert!(refused(&local.join("Tjommie")));
        assert!(refused(&local.join("TJOMMIE")));
        assert!(refused(&local.join("Tjommie").join("data")));
        assert!(refused(
            &local.join("Tjommie-rs").join("..").join("Tjommie")
        ));
        assert!(refused(&local.join("Tjommie").join("not-made-yet")));
        assert!(refused(&roaming.join("Tjommie")));
        // A folder whose name only starts with Tjommie is not the owner's.
        assert!(!refused(&local.join("Tjommie-rs")));
        // Production may use its own root.
        assert!(check(&local.join("Tjommie"), &PRODUCTION, Some(&owners)).is_ok());
    }

    #[test]
    fn test_root_is_fresh_and_under_temp() {
        let first = test_root().unwrap();
        let second = test_root().unwrap();
        assert_ne!(first.path(), second.path());
        assert!(first.path().is_dir());
        assert!(within(first.path(), &std::env::temp_dir()));
        assert!(assert_root_allowed(first.path(), &E2E).is_ok());
        // A disposable identity outside %TEMP%.
        let elsewhere = if cfg!(windows) {
            "C:\\Tjommie-e2e"
        } else {
            "/Tjommie-e2e"
        };
        assert!(assert_root_allowed(Path::new(elsewhere), &E2E).is_err());
    }

    /// macOS follow-up to M1.3: a test's root has no link on its way (macOS's temp folder is reached through `/var`, a
    /// link), so code that refuses links, as the login vault's records do, can be tested in it.
    #[cfg(unix)]
    #[test]
    fn a_test_root_has_no_link_on_its_way() {
        let root = test_root().unwrap();
        for folder in root.path().ancestors() {
            let link = std::fs::symlink_metadata(folder).unwrap().is_symlink();
            assert!(!link, "{} is a link", folder.display());
        }
    }

    /// Review F3: without LOCALAPPDATA or APPDATA the owner's folders are unknown, so a non-production root is refused
    /// (Electron's owner-safety.ts threw).
    #[test]
    fn refuses_without_the_owner_folders_known() {
        let base = tempfile::tempdir().unwrap();
        let root = base.path().join("Tjommie-rs");
        assert!(check(&root, &DEV, None).is_err());
        assert!(check(&root, &PRODUCTION, None).is_ok());
    }

    /// Review F2: the owner's folder through the loopback admin share is still the owner's folder. Nothing is written.
    #[cfg(windows)]
    #[test]
    fn refuses_unc_alias() {
        let base = tempfile::tempdir().unwrap();
        let local = base.path().join("Local");
        let roaming = base.path().join("Roaming");
        std::fs::create_dir_all(local.join("Tjommie")).unwrap();
        let owner = local.join("Tjommie").display().to_string();
        let (drive, rest) = owner.split_once(":\\").unwrap();
        let owners = owners(&local, &roaming);
        for alias in [
            format!(r"\\localhost\{drive}$\{rest}"),
            format!(r"\\127.0.0.1\{drive}$\{rest}"),
            format!(r"\\?\UNC\localhost\{drive}$\{rest}"),
        ] {
            assert!(
                check(Path::new(&alias), &DEV, Some(&owners)).is_err(),
                "{alias}"
            );
        }
        assert!(check(&local.join("Tjommie-rs"), &DEV, Some(&owners)).is_ok());
    }

    /// POSIX: the owner's folder reached through a link, through `..` past folders that don't exist, in another case, or
    /// through `..` right after a link, is still the owner's folder. Nothing is written there.
    #[cfg(unix)]
    #[test]
    fn a_posix_spelling_of_the_owners_folder_is_refused() {
        let base = tempfile::tempdir().unwrap();
        let support = base.path().join("Library").join("Application Support");
        let elsewhere = base.path().join("elsewhere");
        std::fs::create_dir_all(support.join("Tjommie")).unwrap();
        std::fs::create_dir_all(support.join("Tjommie-rs")).unwrap();
        std::fs::create_dir_all(&elsewhere).unwrap();
        let owners = vec![support.join("Tjommie")];
        let link = base.path().join("link");
        std::os::unix::fs::symlink(&support, &link).unwrap();
        // A link to the dev folder, sitting elsewhere: `..` after it leaves from Application Support.
        let dev_link = elsewhere.join("dev");
        std::os::unix::fs::symlink(support.join("Tjommie-rs"), &dev_link).unwrap();
        let refused = |root: &Path| check(root, &DEV, Some(&owners)).is_err();
        assert!(refused(&support.join("Tjommie")));
        assert!(refused(&support.join("TJOMMIE").join("data")));
        assert!(refused(&link.join("Tjommie")));
        assert!(refused(
            &support
                .join("not-made")
                .join("deeper")
                .join("..")
                .join("..")
                .join("Tjommie")
        ));
        assert!(refused(&dev_link.join("..").join("Tjommie")));
        assert!(!refused(&support.join("Tjommie-rs")));
        assert!(!refused(&elsewhere.join("Tjommie")));
        assert!(check(&support.join("Tjommie"), &PRODUCTION, Some(&owners)).is_ok());
    }

    /// macOS: the owner's folder is `$HOME/Library/Application Support/Tjommie`; with no HOME it is unknown and every
    /// build but production is refused (`refuses_without_the_owner_folders_known`).
    #[cfg(target_os = "macos")]
    #[test]
    fn the_mac_owner_folder_comes_from_home() {
        let home = std::env::var_os("HOME").expect("a Mac user has a HOME");
        assert_eq!(
            owner_folders(),
            Some(vec![
                PathBuf::from(home)
                    .join("Library")
                    .join("Application Support")
                    .join("Tjommie")
            ])
        );
    }
}
