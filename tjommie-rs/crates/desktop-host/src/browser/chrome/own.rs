//! The browser Tjommie brings itself: Google Chrome Beta, kept in Tjommie's data folder and downloaded from Google the
//! first time an agent needs it. It is never the person's own Google Chrome. macOS takes every running copy of one app
//! for the same app, so a click on Chrome in the Dock would bring forward an agent's hidden browser instead of theirs;
//! the Beta is an app of its own. It is signed as Chrome is, so it opens the profiles Chrome made, and updates itself.

use std::ffi::OsStr;
use std::path::{Path, PathBuf};

use crate::spawn;

const APP: &str = "Google Chrome Beta.app";
/// Google's address for the newest Beta.
const SOURCE: &str = "https://dl.google.com/chrome/mac/universal/beta/googlechromebeta.dmg";
/// What macOS must find true of the app's signature: Chrome Beta, signed by Google.
const FROM_GOOGLE: &str = "-R=anchor apple generic and certificate leaf[subject.OU] = \"EQHXZ8M8AV\" and identifier \"com.google.Chrome.beta\"";

/// Shown while the browser is fetched.
pub const DOWNLOADING: &str = "Tjommie is downloading the agent browser (about 300 MB, only once). Try again in a few minutes.";
/// Shown once it is there.
pub const READY: &str = "The agent browser is ready. Choose Try again to open it.";
pub const NOT_DOWNLOADED: &str =
    "The agent browser could not be downloaded. Check the internet connection, then try again.";
pub const NOT_INSTALLED: &str = "The agent browser could not be installed. Check that this Mac has 2 GB of free space, then try again.";
pub const NOT_FROM_GOOGLE: &str =
    "The downloaded browser is not signed by Google, so it was not installed. Try again later.";

/// The browser's executable, there or not.
pub fn executable(data_root: &Path) -> PathBuf {
    folder(data_root)
        .join(APP)
        .join("Contents/MacOS/Google Chrome Beta")
}

fn folder(data_root: &Path) -> PathBuf {
    data_root.join("browser")
}

/// Downloads the browser, checks that Google signed it, and puts it in its place. Blocks for as long as that takes.
pub fn install(data_root: &Path) -> Result<(), &'static str> {
    let folder = folder(data_root);
    let work = folder.join("download");
    clear(&work);
    let result = fetch(&folder, &work);
    clear(&work);
    result
}

fn fetch(folder: &Path, work: &Path) -> Result<(), &'static str> {
    let (image, volume, app) = (work.join("chrome.dmg"), work.join("volume"), work.join(APP));
    if let Err(error) = std::fs::create_dir_all(&volume) {
        log::error!("could not make the folder of the agent browser: {error}");
        return Err(NOT_INSTALLED);
    }
    // Ended when nothing arrives for a minute.
    #[rustfmt::skip]
    let download = [
        "--fail", "--silent", "--show-error", "--location", "--proto", "=https", "--proto-redir", "=https",
        "--connect-timeout", "30", "--speed-limit", "1", "--speed-time", "60", SOURCE, "--output",
    ];
    run("/usr/bin/curl", &download, &[image.as_path()]).ok_or(NOT_DOWNLOADED)?;
    let attach = [
        "attach",
        "-nobrowse",
        "-readonly",
        "-noautoopen",
        "-mountpoint",
    ];
    run("/usr/bin/hdiutil", &attach, &[volume.as_path(), &image]).ok_or(NOT_INSTALLED)?;
    // Without the image's Finder information (an icon position on every file): the check below refuses an app that has any.
    let copy = ["--norsrc"];
    run("/usr/bin/ditto", &copy, &[volume.join(APP).as_path(), &app]).ok_or(NOT_INSTALLED)?;
    let verify = ["--verify", "--deep", "--strict", FROM_GOOGLE];
    run("/usr/bin/codesign", &verify, &[app.as_path()]).ok_or(NOT_FROM_GOOGLE)?;
    let place = folder.join(APP);
    // What is left of a damaged one would be in the way.
    if place.exists() {
        std::fs::remove_dir_all(&place).ok();
    }
    std::fs::rename(&app, place).map_err(|error| {
        log::error!("could not put the agent browser in its place: {error}");
        NOT_INSTALLED
    })
}

/// Removes what a download left, also one that the app's end cut short.
fn clear(work: &Path) {
    let volume = work.join("volume");
    if volume.join(APP).exists() {
        run(
            "/usr/bin/hdiutil",
            &["detach", "-force"],
            &[volume.as_path()],
        );
    }
    if let Err(error) = std::fs::remove_dir_all(work)
        && error.kind() != std::io::ErrorKind::NotFound
    {
        log::warn!("could not remove the agent browser's download: {error}");
    }
}

/// Runs one of macOS's own tools to its end. `None`, with the reason in the log, if it fails.
fn run(tool: &str, arguments: &[&str], paths: &[&Path]) -> Option<()> {
    let paths = paths.iter().map(|path| path.as_os_str());
    let arguments = arguments.iter().map(OsStr::new).chain(paths);
    match spawn::command(tool).args(arguments).output() {
        Ok(output) if output.status.success() => Some(()),
        Ok(output) => {
            let said = String::from_utf8_lossy(&output.stderr);
            log::error!("{tool} failed ({}): {}", output.status, said.trim());
            None
        }
        Err(error) => {
            log::error!("could not start {tool}: {error}");
            None
        }
    }
}
