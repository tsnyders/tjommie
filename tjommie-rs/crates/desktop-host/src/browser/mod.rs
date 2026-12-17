//! The native browser (spec §3.9; Phase 3 plan M3): one WebView2 environment, a profile per bot, and the bridge
//! the daemon's `/browser-host` jobs arrive through. Ports `packages/desktop/src/native-browser*.ts`.
//!
//! Threading: the engine and everything that touches WebView2 lives on the UI thread, the one that owns the parent
//! window and pumps its messages. Nothing here is `Send`.
//!
//! WebView2 is Windows-only: on macOS `com` is not built and [`engine::Engine`] is a stand-in that refuses to start
//! (a local browser on the Mac is the macOS plan's M3). Everything else here builds and is tested on both, because the
//! Mac draws and drives a Windows PC's bot browsers through the same protocol, stream and tool types.

use serde::Deserialize;

pub mod access;
pub mod cdp;
#[cfg(target_os = "macos")]
pub mod chrome;
#[cfg(windows)]
pub mod com;
pub mod downloads;
pub mod engine;
#[cfg(target_os = "macos")]
pub mod engine_select;
pub mod flags;
pub mod host;
pub mod host_bridge;
pub mod keyboard;
pub mod keys;
pub mod lifecycle;
pub mod login;
pub mod permissions;
pub mod policy;
pub mod profiles;
pub mod stream;
pub mod tools;
#[cfg(target_os = "macos")]
pub mod webkit;

/// The bot a browser belongs to, as the daemon names it in a `/browser-host` job (`native-browser-host.ts:6`).
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BotIdentity {
    pub id: String,
    #[serde(default)]
    pub name: String,
    pub home_folder: String,
    #[serde(default)]
    pub project_folder: Option<String>,
}

/// A rectangle in physical pixels, edges inclusive of `left`/`top` and exclusive of `right`/`bottom` (Win32's `RECT`
/// rule). The engine and the media player speak this on every platform; Windows converts it at the Win32 call.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Bounds {
    pub left: i32,
    pub top: i32,
    pub right: i32,
    pub bottom: i32,
}

#[cfg(windows)]
impl From<Bounds> for windows::Win32::Foundation::RECT {
    fn from(bounds: Bounds) -> Self {
        Self {
            left: bounds.left,
            top: bounds.top,
            right: bounds.right,
            bottom: bounds.bottom,
        }
    }
}

#[cfg(windows)]
impl From<windows::Win32::Foundation::RECT> for Bounds {
    fn from(rect: windows::Win32::Foundation::RECT) -> Self {
        Self {
            left: rect.left,
            top: rect.top,
            right: rect.right,
            bottom: rect.bottom,
        }
    }
}

/// The app window a bot's pages or the media player live in: its `HWND` on Windows. A Mac has no local browser or
/// player to give one to until the macOS plan's M3, so there it is an empty marker; either way the constructors that
/// take it have one signature.
#[cfg(windows)]
pub type ParentWindow = windows::Win32::Foundation::HWND;
#[cfg(not(windows))]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ParentWindow;

/// A WebView2 failure, in words. The HRESULT's own message is kept. It is plain text, so the errors built on it
/// (`EngineError`, `CdpError`, `MediaError`) have one shape on every platform; only Windows ever makes one.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ComError(pub String);

impl std::fmt::Display for ComError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for ComError {}

/// Folder links for tests: what another program could plant to lead a write out of its folder.
#[cfg(test)]
pub(crate) mod test_links {
    use std::path::Path;

    /// Makes `link` point at the folder `target`: a junction on Windows (it needs no privilege, unlike a symlink:
    /// `mklink /J`), a symbolic link elsewhere.
    pub fn link_folder(link: &Path, target: &Path) {
        #[cfg(windows)]
        {
            let made = crate::spawn::command("cmd")
                .args(["/C", "mklink", "/J"])
                .arg(link)
                .arg(target)
                .output()
                .unwrap();
            assert!(made.status.success(), "mklink failed");
        }
        #[cfg(unix)]
        std::os::unix::fs::symlink(target, link).unwrap();
    }

    /// Removes the link itself, never what it points at.
    pub fn unlink_folder(link: &Path) {
        #[cfg(windows)]
        std::fs::remove_dir(link).unwrap();
        #[cfg(unix)]
        std::fs::remove_file(link).unwrap();
    }
}
