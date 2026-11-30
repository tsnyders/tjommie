//! What the app opens outside itself (T6.6; the link rules of `app-protocol.ts`, `main.ts:567-585`). The native app has no
//! pages of its own to navigate, so only the second half of `navigationFor` survives: a web link goes to the default
//! browser, anything else is blocked. Folders and files open only when they pass the local-path rules.
//!
//! On macOS (plan M1.3) `/usr/bin/open` does what `ShellExecuteW "open"` does, and `/usr/bin/open -R` selects a file in
//! Finder as Explorer's `/select` does.

use std::path::Path;
#[cfg(windows)]
use std::path::PathBuf;

use url::Url;

use crate::paths::local_file_path;
use crate::spawn;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Navigation {
    /// Hand it to the default browser.
    Browser,
    /// Do nothing with it: a `file:` address, a script, another app's scheme, or nothing that parses.
    Block,
}

/// `navigationFor`, without the in-app pages: only `http` and `https` leave the app.
pub fn navigation_for(url: &str) -> Navigation {
    match Url::parse(url) {
        Ok(url) if matches!(url.scheme(), "http" | "https") && url.host().is_some() => {
            Navigation::Browser
        }
        _ => Navigation::Block,
    }
}

/// `ShellExecuteW "open"`: the default handler for `target`.
#[cfg(windows)]
fn shell_open(target: &str) -> Result<(), String> {
    use windows::Win32::UI::Shell::ShellExecuteW;
    use windows::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;
    use windows::core::{PCWSTR, w};

    let target: Vec<u16> = target.encode_utf16().chain(std::iter::once(0)).collect();
    // SAFETY: NUL-terminated strings that outlive the call.
    let result = unsafe {
        ShellExecuteW(
            None,
            w!("open"),
            PCWSTR(target.as_ptr()),
            None,
            None,
            SW_SHOWNORMAL,
        )
    };
    // ShellExecute reports success with a value above 32.
    if result.0 as usize > 32 {
        Ok(())
    } else {
        Err("Windows could not open that.".into())
    }
}

/// macOS's `open`, by absolute path (never a PATH lookup). A web address or an absolute path, never an option: callers
/// pass a parsed `http(s)` URL or a path `local_file_path` accepted, which starts with `/`.
#[cfg(not(windows))]
const OPEN: &str = "/usr/bin/open";

/// `open <args>`: the default handler, or with `-R` Finder showing the file. It is reaped on a thread of its own, so the
/// caller doesn't wait for it and no zombie is left behind.
#[cfg(not(windows))]
fn open_command(args: &[&str]) -> spawn::NoWindowCommand {
    let mut command = spawn::command(OPEN);
    command.args(args);
    command
}

#[cfg(not(windows))]
fn run_open(args: &[&str]) -> Result<(), String> {
    let mut child = open_command(args)
        .spawn()
        .map_err(|_| "macOS could not open that.".to_string())?;
    std::thread::spawn(move || child.wait());
    Ok(())
}

#[cfg(not(windows))]
fn shell_open(target: &str) -> Result<(), String> {
    run_open(&[target])
}

/// Opens a web link in the default browser. The address Windows gets is the parsed, normalized one, never the raw text.
pub fn open_external(url: &str) -> Result<(), String> {
    open_external_with(url, shell_open)
}

/// `open_external` with the opener passed in, so a test can see what would have been opened. The address must be
/// written whole, `//` and a host after the scheme: the URL standard reads `http:x` as `http://x/`, which isn't what the
/// text said (M4 review B1).
pub fn open_external_with(
    url: &str,
    open: impl FnOnce(&str) -> Result<(), String>,
) -> Result<(), String> {
    let written_whole = url
        .split_once(':')
        .is_some_and(|(_, rest)| rest.starts_with("//"));
    if !written_whole || navigation_for(url) != Navigation::Browser {
        return Err("Only web links open outside Tjommie.".into());
    }
    let parsed = Url::parse(url).map_err(|_| "Only web links open outside Tjommie.".to_string())?;
    open(parsed.as_str())
}

/// `folder:open`: shows a folder in Explorer. Only a real, local folder.
pub fn open_folder(path: &str) -> Result<(), String> {
    if !local_file_path(path) || !Path::new(path).is_dir() {
        return Err("That folder can't be opened.".into());
    }
    shell_open(path)
}

/// `%SystemRoot%explorer.exe`, by absolute path (the daemon's convention for system tools, `cli::system32`): never a
/// lookup through the PATH or the current folder.
#[cfg(windows)]
fn explorer_exe() -> PathBuf {
    std::env::var_os("SystemRoot")
        .map_or_else(|| PathBuf::from(r"C:Windows"), PathBuf::from)
        .join("explorer.exe")
}

/// Explorer asked to select `path`. The path was checked to be an existing local file, which can't hold a quote, so
/// quoting it by hand (Explorer wants `/select,"path"` as one argument) is safe.
#[cfg(windows)]
fn explorer_command(path: &str) -> spawn::NoWindowCommand {
    use std::os::windows::process::CommandExt as _;
    let mut command = spawn::command(explorer_exe());
    command.raw_arg(format!("/select,\"{path}\""));
    command
}

/// `file:show`: selects a file in Explorer. Only a real, local file.
pub fn show_in_folder(path: &str) -> Result<(), String> {
    if !local_file_path(path) || !Path::new(path).is_file() {
        return Err("That file can't be shown.".into());
    }
    select_in_folder(path)
}

/// Explorer, showing the folder with `path` selected.
#[cfg(windows)]
fn select_in_folder(path: &str) -> Result<(), String> {
    explorer_command(path)
        .spawn()
        .map(drop)
        .map_err(|_| "Windows could not show that file.".to_string())
}

/// Finder, showing the folder with `path` selected.
#[cfg(not(windows))]
fn select_in_folder(path: &str) -> Result<(), String> {
    run_open(&["-R", path])
}

/// A pane of macOS System Settings Tjommie may open (plan 0.7.L1, 0.7.N1): a fixed list, never an address from anywhere
/// else.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SettingsPane {
    /// General, Login Items: where macOS asks to approve a login item, and where it can be turned off.
    LoginItems,
    /// Notifications: where macOS keeps Tjommie's permission, banner style and sound.
    Notifications,
}

impl SettingsPane {
    pub fn address(self) -> &'static str {
        match self {
            SettingsPane::LoginItems => {
                "x-apple.systempreferences:com.apple.LoginItems-Settings.extension"
            }
            SettingsPane::Notifications => {
                "x-apple.systempreferences:com.apple.Notifications-Settings.extension"
            }
        }
    }
}

/// Opens a pane of System Settings on a Mac. Windows has none to open.
pub fn open_system_settings(pane: SettingsPane) -> Result<(), String> {
    open_system_settings_with(pane, shell_open)
}

/// `open_system_settings` with the opener passed in, so a test can see what would have been opened.
pub fn open_system_settings_with(
    pane: SettingsPane,
    open: impl FnOnce(&str) -> Result<(), String>,
) -> Result<(), String> {
    if cfg!(target_os = "macos") {
        open(pane.address())
    } else {
        Err("System Settings is on a Mac.".into())
    }
}

/// `notes:open`: an agent's notes.md in the default editor, and no other file.
pub fn open_notes(agents_dir: &Path, home_folder: &Path) -> Result<(), String> {
    let file = crate::paths::notes_file(agents_dir, home_folder)
        .ok_or_else(|| "That agent has no notes to open.".to_string())?;
    shell_open(&file.to_string_lossy())
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;

    use super::*;

    // `app-protocol.test.ts` "keeps Tjommie's own pages in the window and sends web links to the browser": the half that
    // still applies. (The `stay` cases, and `uiFile`, served the static export, which the native app doesn't have.)
    #[test]
    fn web_links_go_to_the_browser_and_everything_else_is_blocked() {
        assert_eq!(
            navigation_for("https://pnet.co.za/jobs"),
            Navigation::Browser
        );
        assert_eq!(
            navigation_for("http://localhost:3000/chat/"),
            Navigation::Browser
        );
        for blocked in [
            "file:///C:/Windows/win.ini",
            "javascript:alert(1)",
            "app://evil/",
            "app://tjommie/chat/",
            "ftp://example.com/a",
            "mailto:a@b.c",
            "data:text/html,<b>x</b>",
            "C:\\Windows\\System32\\calc.exe",
            "calc.exe",
            "",
            "not a url",
            "https://",
        ] {
            assert_eq!(navigation_for(blocked), Navigation::Block, "{blocked:?}");
        }
    }

    #[test]
    fn only_a_web_link_reaches_windows_and_as_the_normalized_address() {
        let opened = RefCell::new(Vec::new());
        let open = |target: &str| {
            opened.borrow_mut().push(target.to_string());
            Ok(())
        };
        assert!(open_external_with("https://example.com/a b?x=1&y=\"2\"", open).is_ok());
        assert_eq!(
            opened.borrow().as_slice(),
            ["https://example.com/a%20b?x=1&y=%222%22"]
        );
        let never = |_: &str| -> Result<(), String> { panic!("must not open") };
        for blocked in [
            "file:///C:/Windows/win.ini",
            "javascript:alert(1)",
            "calc.exe",
            "https://",
            "http:x",
            "https:example.com",
        ] {
            assert!(open_external_with(blocked, never).is_err(), "{blocked}");
        }
    }

    // Review finding 6: a system tool is started by its absolute path, as the daemon starts taskkill, never found through the
    // PATH or the current folder, where a look-alike could sit.
    #[cfg(windows)]
    #[test]
    fn explorer_is_started_by_its_full_system_path() {
        let explorer = explorer_exe();
        assert!(explorer.is_absolute(), "{}", explorer.display());
        assert!(explorer.is_file(), "{}", explorer.display());
        assert!(explorer.ends_with("explorer.exe"));
        let command = explorer_command(r"C:a bc.txt");
        assert_eq!(command.get_program(), explorer.as_os_str());
    }

    // macOS: the same rule for `open`, and Finder's select is `open -R <file>`.
    #[cfg(not(windows))]
    #[test]
    fn open_is_started_by_its_full_system_path() {
        assert!(Path::new(OPEN).is_absolute());
        let command = open_command(&["-R", "/tmp/a b.txt"]);
        assert_eq!(command.get_program(), OPEN);
        let args: Vec<_> = command.get_args().collect();
        assert_eq!(args, ["-R", "/tmp/a b.txt"]);
        #[cfg(target_os = "macos")]
        assert!(Path::new(OPEN).is_file(), "macOS ships {OPEN}");
    }

    /// Plan 0.7.L1 and 0.7.N1: only these two System Settings panes open, by their fixed addresses; a Windows build
    /// opens none.
    #[test]
    fn only_the_two_mac_settings_panes_open() {
        assert_eq!(
            SettingsPane::LoginItems.address(),
            "x-apple.systempreferences:com.apple.LoginItems-Settings.extension"
        );
        assert_eq!(
            SettingsPane::Notifications.address(),
            "x-apple.systempreferences:com.apple.Notifications-Settings.extension"
        );
        let opened = RefCell::new(Vec::new());
        let result = open_system_settings_with(SettingsPane::LoginItems, |target| {
            opened.borrow_mut().push(target.to_owned());
            Ok(())
        });
        if cfg!(target_os = "macos") {
            assert_eq!(result, Ok(()));
            assert_eq!(
                *opened.borrow(),
                ["x-apple.systempreferences:com.apple.LoginItems-Settings.extension"]
            );
        } else {
            assert!(result.is_err());
            assert!(opened.borrow().is_empty());
        }
    }

    #[test]
    fn folders_and_files_open_only_when_they_are_local_and_real() {
        assert!(open_folder(r"\\attacker\share").is_err());
        assert!(open_folder(r"C:\no\such\folder\anywhere").is_err());
        assert!(open_folder("/no/such/folder/anywhere").is_err());
        assert!(open_folder("//attacker/share").is_err());
        assert!(open_folder("relative").is_err());
        assert!(show_in_folder(r"\\attacker\share\a.txt").is_err());
        assert!(show_in_folder(r"C:\no\such\file.txt").is_err());
        assert!(show_in_folder("/no/such/file.txt").is_err());
        let dir = tempfile::tempdir().unwrap();
        // A folder is not a file to show, and a file is not a folder to open.
        assert!(show_in_folder(&dir.path().to_string_lossy()).is_err());
        let file = dir.path().join("a.txt");
        std::fs::write(&file, "x").unwrap();
        assert!(open_folder(&file.to_string_lossy()).is_err());
        assert!(open_notes(dir.path(), &dir.path().join("b1")).is_err());
    }
}
