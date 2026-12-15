//! A Mac's install step (plan M3 U2). The download is the app's ditto zip, already checked against the feed's size and
//! SHA-512 before anything here runs. `BundleInspector` unzips it into a temporary folder and reads the app's bundle id
//! and version; `SwapLauncher` unzips it again next to the installed app, checks it again, and starts a small helper
//! that waits for this app to quit, moves the old `.app` aside, moves the new one in, and (on Restart to update) opens
//! it with `--updated`. Any failure before the helper's first move leaves the installed app as it was; a failed second
//! move puts the old app back.

use std::ffi::CString;
use std::os::unix::ffi::OsStrExt as _;
use std::os::unix::process::CommandExt as _;
use std::path::{Component, Path, PathBuf};
use std::process::Stdio;

use semver::Version;

use super::{FOREIGN_APP, Inspector, InstallerLauncher};
use crate::spawn;

const APPLICATIONS: &str = "/Applications";
pub const NOT_NEWER: &str = "The update is not newer than this version and was not installed.";
pub const UNREADABLE: &str = "The update could not be opened and was not installed.";
pub const NOT_IN_APPLICATIONS: &str = "Tjommie updates itself only from the Applications folder. Move it there, or download the update from GitHub.";
pub const READ_ONLY: &str = "This Mac account can't change the Applications folder. Ask an administrator, or download the update from GitHub.";
const HELPER_FAILED: &str =
    "The update helper could not be started, so the update was not installed.";

/// `CFBundleShortVersionString` as a version: `0.9.0`, or `0.9` read as `0.9.0`.
pub fn bundle_version(text: &str) -> Option<Version> {
    let text = text.trim();
    Version::parse(text)
        .ok()
        .or_else(|| match text.matches('.').count() {
            1 => Version::parse(&format!("{text}.0")).ok(),
            _ => None,
        })
}

/// Whether an unzipped app may replace this one: its bundle id is `expected_id` and its version is newer than
/// `current`. `Ok` is its version; `Err` is what the settings screen shows.
pub fn check_bundle(
    id: &str,
    short_version: &str,
    expected_id: &str,
    current: &Version,
) -> Result<Version, String> {
    if id != expected_id {
        return Err(FOREIGN_APP.into());
    }
    let version = bundle_version(short_version).ok_or(UNREADABLE)?;
    if version <= *current {
        return Err(NOT_NEWER.into());
    }
    Ok(version)
}

/// Where the swap happens, worked out from this app's executable: the installed `.app`, the folder the new one is
/// unzipped into, and where the old one waits until the new one is in place. All three are in /Applications, so the
/// moves are renames on one volume.
#[derive(Debug, PartialEq, Eq)]
pub struct SwapPlan {
    pub app: PathBuf,
    pub staging: PathBuf,
    pub backup: PathBuf,
}

impl SwapPlan {
    /// `exe` must be `/Applications/<Name>.app/Contents/MacOS/<binary>`. Anything else (a copy in Downloads, a
    /// translocated or nested app, a bare binary) can't be updated in place.
    pub fn for_exe(exe: &Path) -> Result<SwapPlan, String> {
        let refused = || NOT_IN_APPLICATIONS.to_string();
        if !exe.is_absolute()
            || exe
                .components()
                .any(|part| matches!(part, Component::ParentDir | Component::CurDir))
        {
            return Err(refused());
        }
        let macos = exe
            .parent()
            .filter(|dir| dir.file_name() == Some("MacOS".as_ref()))
            .ok_or_else(refused)?;
        let contents = macos
            .parent()
            .filter(|dir| dir.file_name() == Some("Contents".as_ref()))
            .ok_or_else(refused)?;
        let app = contents
            .parent()
            .filter(|dir| dir.extension() == Some("app".as_ref()))
            .ok_or_else(refused)?;
        if app.parent() != Some(Path::new(APPLICATIONS)) {
            return Err(refused());
        }
        let name = app.file_name().ok_or_else(refused)?.to_string_lossy();
        let applications = Path::new(APPLICATIONS);
        Ok(SwapPlan {
            app: app.to_path_buf(),
            staging: applications.join(format!(".{name}.update")),
            backup: applications.join(format!(".{name}.previous")),
        })
    }

    /// The plan for the running app, if this account may change both the app and its folder.
    fn for_this_app() -> Result<SwapPlan, String> {
        let exe = std::env::current_exe()
            .and_then(std::fs::canonicalize)
            .map_err(|_| NOT_IN_APPLICATIONS.to_string())?;
        let plan = SwapPlan::for_exe(&exe)?;
        if !writable(Path::new(APPLICATIONS)) || !writable(&plan.app) {
            return Err(READ_ONLY.into());
        }
        Ok(plan)
    }
}

fn writable(path: &Path) -> bool {
    let Ok(path) = CString::new(path.as_os_str().as_bytes()) else {
        return false;
    };
    // SAFETY: `path` is a valid NUL-terminated string that outlives the call.
    unsafe { libc::access(path.as_ptr(), libc::W_OK) == 0 }
}

/// `ditto -x -k`: the inverse of how `installer/macos/bundle-app.sh` zips the app, keeping its signature.
fn unzip(zip: &Path, into: &Path) -> Result<(), String> {
    let mut command = spawn::command("/usr/bin/ditto");
    command.arg("-x").arg("-k").arg(zip).arg(into);
    command
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    match command.status() {
        Ok(status) if status.success() => Ok(()),
        _ => Err(UNREADABLE.into()),
    }
}

/// The one `.app` at the top of an unzipped folder.
fn single_app(folder: &Path) -> Result<PathBuf, String> {
    let mut apps = std::fs::read_dir(folder)
        .map_err(|_| UNREADABLE.to_string())?
        .filter_map(Result::ok)
        .map(|entry| entry.path())
        .filter(|path| path.extension() == Some("app".as_ref()) && path.is_dir());
    match (apps.next(), apps.next()) {
        (Some(app), None) => Ok(app),
        _ => Err(UNREADABLE.into()),
    }
}

fn plist_string(app: &Path, key: &str) -> Result<String, String> {
    let mut command = spawn::command("/usr/bin/plutil");
    command
        .args(["-extract", key, "raw", "-o", "-"])
        .arg(app.join("Contents/Info.plist"));
    command.stdin(Stdio::null()).stderr(Stdio::null());
    let output = command.output().map_err(|_| UNREADABLE.to_string())?;
    if !output.status.success() {
        return Err(UNREADABLE.into());
    }
    String::from_utf8(output.stdout)
        .map(|text| text.trim().to_owned())
        .map_err(|_| UNREADABLE.into())
}

/// The unzipped app's `CFBundleIdentifier` and `CFBundleShortVersionString`.
fn read_bundle(app: &Path) -> Result<(String, String), String> {
    Ok((
        plist_string(app, "CFBundleIdentifier")?,
        plist_string(app, "CFBundleShortVersionString")?,
    ))
}

/// Unzips `zip` into a temporary folder beside it and reads the app inside.
fn read_zip(zip: &Path) -> Result<(String, String), String> {
    let parent = zip.parent().unwrap_or(Path::new("."));
    let folder = tempfile::Builder::new()
        .prefix("check-")
        .tempdir_in(parent)
        .map_err(|_| UNREADABLE.to_string())?;
    unzip(zip, folder.path())?;
    read_bundle(&single_app(folder.path())?)
}

/// The Mac's `Inspector`: the zip's app must carry this app's bundle id and a newer version.
pub struct BundleInspector;

impl Inspector for BundleInspector {
    fn app_id(&self, installer: &Path) -> Result<String, String> {
        read_zip(installer).map(|(id, _)| id)
    }

    fn check(&self, installer: &Path, app_id: &str, current: &Version) -> Result<(), String> {
        let (id, version) = read_zip(installer)?;
        check_bundle(&id, &version, app_id, current).map(drop)
    }
}

/// Waits (at most a minute) for the app to quit, swaps the bundles, puts the old one back if the new one won't move
/// in, and opens the app again when asked. Arguments: pid, app, staged app, staging folder, backup, relaunch (1/0).
/// The paths arrive as arguments, never inside the script's text.
const HELPER: &str = r#"pid=$1 app=$2 staged=$3 staging=$4 backup=$5 relaunch=$6
i=0
while kill -0 "$pid" 2>/dev/null; do
  i=$((i + 1))
  if [ "$i" -gt 600 ]; then rm -rf "$staging"; exit 1; fi
  sleep 0.1
done
rm -rf "$backup"
if mv "$app" "$backup"; then
  if mv "$staged" "$app"; then rm -rf "$backup"; else mv "$backup" "$app"; fi
fi
rm -rf "$staging"
if [ "$relaunch" = 1 ]; then /usr/bin/open "$app" --args --updated; fi
exit 0
"#;

fn helper_command(
    pid: u32,
    plan: &SwapPlan,
    staged: &Path,
    relaunch: bool,
) -> spawn::NoWindowCommand {
    let mut command = spawn::command("/bin/sh");
    command
        .arg("-c")
        .arg(HELPER)
        .arg("tjommie-update")
        .arg(pid.to_string())
        .arg(&plan.app)
        .arg(staged)
        .arg(&plan.staging)
        .arg(&plan.backup)
        .arg(if relaunch { "1" } else { "0" });
    command
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    command
}

/// The Mac's `InstallerLauncher`: unzips the verified download next to the app, checks it, and starts the helper.
pub struct SwapLauncher {
    app_id: String,
    current: Version,
}

impl SwapLauncher {
    pub fn new(app_id: &str, current: Version) -> SwapLauncher {
        SwapLauncher {
            app_id: app_id.to_owned(),
            current,
        }
    }

    fn stage_and_start(&self, plan: &SwapPlan, zip: &Path, relaunch: bool) -> Result<(), String> {
        let _ = std::fs::remove_dir_all(&plan.staging);
        std::fs::create_dir(&plan.staging).map_err(|_| READ_ONLY.to_string())?;
        unzip(zip, &plan.staging)?;
        let staged = single_app(&plan.staging)?;
        let (id, version) = read_bundle(&staged)?;
        check_bundle(&id, &version, &self.app_id, &self.current)?;
        let mut command = helper_command(std::process::id(), plan, &staged, relaunch);
        command.process_group(0);
        command
            .spawn()
            .map(drop)
            .map_err(|_| HELPER_FAILED.to_string())
    }
}

impl InstallerLauncher for SwapLauncher {
    fn launch(&self, installer: &Path, args: &[&str]) -> Result<(), String> {
        let plan = SwapPlan::for_this_app()?;
        let result = self.stage_and_start(&plan, installer, args.contains(&"--force-run"));
        if result.is_err() {
            let _ = std::fs::remove_dir_all(&plan.staging);
        }
        result
    }

    fn preflight(&self) -> Result<(), String> {
        SwapPlan::for_this_app().map(drop)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn v(text: &str) -> Version {
        Version::parse(text).unwrap()
    }

    #[test]
    fn only_a_newer_production_app_may_replace_this_one() {
        let current = v("0.9.0");
        assert_eq!(
            check_bundle("dev.tjommie.app", "0.9.1", "dev.tjommie.app", &current),
            Ok(v("0.9.1"))
        );
        assert_eq!(
            check_bundle("dev.tjommie.app", "1.0", "dev.tjommie.app", &current),
            Ok(v("1.0.0"))
        );
        // A dev build ("Tjommie RS") is never installed over production, nor production over a dev build.
        assert_eq!(
            check_bundle("dev.tjommie.app.dev", "9.0.0", "dev.tjommie.app", &current),
            Err(FOREIGN_APP.to_string())
        );
        assert_eq!(
            check_bundle("dev.tjommie.app", "9.0.0", "dev.tjommie.app.dev", &current),
            Err(FOREIGN_APP.to_string())
        );
        assert_eq!(
            check_bundle("dev.tjommie.app", "0.9.0", "dev.tjommie.app", &current),
            Err(NOT_NEWER.to_string())
        );
        assert_eq!(
            check_bundle("dev.tjommie.app", "0.8.2", "dev.tjommie.app", &current),
            Err(NOT_NEWER.to_string())
        );
        assert_eq!(
            check_bundle("dev.tjommie.app", "", "dev.tjommie.app", &current),
            Err(UNREADABLE.to_string())
        );
        assert_eq!(
            check_bundle("dev.tjommie.app", "nine", "dev.tjommie.app", &current),
            Err(UNREADABLE.to_string())
        );
    }

    #[test]
    fn the_swap_happens_only_in_applications() {
        assert_eq!(
            SwapPlan::for_exe(Path::new(
                "/Applications/Tjommie.app/Contents/MacOS/Tjommie"
            )),
            Ok(SwapPlan {
                app: PathBuf::from("/Applications/Tjommie.app"),
                staging: PathBuf::from("/Applications/.Tjommie.app.update"),
                backup: PathBuf::from("/Applications/.Tjommie.app.previous"),
            })
        );
        for refused in [
            "/Users/someone/Downloads/Tjommie.app/Contents/MacOS/Tjommie",
            "/private/var/folders/xy/AppTranslocation/1234/d/Tjommie.app/Contents/MacOS/Tjommie",
            "/Applications/Utilities/Tjommie.app/Contents/MacOS/Tjommie",
            "/Applications/Tjommie/Contents/MacOS/Tjommie",
            "/Applications/Tjommie.app/Contents/Resources/Tjommie",
            "/Applications/Tjommie.app/Contents/MacOS/../MacOS/Tjommie",
            "/usr/local/bin/tjommie",
            "Applications/Tjommie.app/Contents/MacOS/Tjommie",
        ] {
            assert_eq!(
                SwapPlan::for_exe(Path::new(refused)),
                Err(NOT_IN_APPLICATIONS.to_string()),
                "{refused}"
            );
        }
    }

    fn exited_pid() -> u32 {
        let mut child = spawn::command("/usr/bin/true").spawn().unwrap();
        let pid = child.id();
        child.wait().unwrap();
        pid
    }

    fn app_in(folder: &Path, name: &str, marker: &str) -> PathBuf {
        let app = folder.join(name);
        std::fs::create_dir_all(app.join("Contents")).unwrap();
        std::fs::write(app.join("Contents/marker"), marker).unwrap();
        app
    }

    fn plan_in(folder: &Path) -> SwapPlan {
        SwapPlan {
            app: folder.join("Tjommie.app"),
            staging: folder.join(".Tjommie.app.update"),
            backup: folder.join(".Tjommie.app.previous"),
        }
    }

    #[test]
    fn the_helper_swaps_the_app_once_it_has_quit() {
        let folder = tempfile::tempdir().unwrap();
        let plan = plan_in(folder.path());
        app_in(folder.path(), "Tjommie.app", "old");
        let staged = app_in(&plan.staging, "Tjommie.app", "new");
        let status = helper_command(exited_pid(), &plan, &staged, false)
            .status()
            .unwrap();
        assert!(status.success());
        assert_eq!(
            std::fs::read_to_string(plan.app.join("Contents/marker")).unwrap(),
            "new"
        );
        assert!(!plan.backup.exists());
        assert!(!plan.staging.exists());
    }

    #[test]
    fn the_helper_puts_the_old_app_back_when_the_new_one_wont_move_in() {
        let folder = tempfile::tempdir().unwrap();
        let plan = plan_in(folder.path());
        app_in(folder.path(), "Tjommie.app", "old");
        let missing = plan.staging.join("Tjommie.app");
        let status = helper_command(exited_pid(), &plan, &missing, false)
            .status()
            .unwrap();
        assert!(status.success());
        assert_eq!(
            std::fs::read_to_string(plan.app.join("Contents/marker")).unwrap(),
            "old"
        );
        assert!(!plan.backup.exists());
    }
}
