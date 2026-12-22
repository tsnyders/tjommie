//! Which app this binary is (spec §4, "Coexistence identity"). `TJOMMIE_IDENTITY` picks it at build time through
//! build.rs: `dev` when unset, `production`, `updatetest` or `e2e`. A dev or e2e binary can't become production at
//! run time, and only the production identity carries the update feed (spec §3.10).
//!
//! On macOS (plan M1.3) the id is the bundle identifier (`dev.tjommie.app`, with `.dev`, `.updatetest` or `.e2e` after it
//! for the other three), the executable has no `.exe`, and the data folder is under `~/Library/Application Support`.

use std::path::PathBuf;

/// The Windows value, or the macOS one.
const fn per_os(windows: &'static str, macos: &'static str) -> &'static str {
    if cfg!(target_os = "macos") {
        macos
    } else {
        windows
    }
}

/// Which of the four apps this is, for code that behaves differently per app (the updater, the login item, the
/// notification id, the diagnostics report). One match on this, never string compares on `name`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Production,
    UpdateTest,
    Dev,
    E2e,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Identity {
    pub kind: Kind,
    /// The TJOMMIE_IDENTITY value.
    pub name: &'static str,
    /// Windows' AppUserModelID; on macOS the bundle identifier.
    pub app_id: &'static str,
    /// The product name: window title, shortcuts, the installer.
    pub product: &'static str,
    /// The installed exe's name; on macOS the executable in the bundle's `Contents/MacOS`.
    pub exe: &'static str,
    pub data_root: DataRoot,
    pub ports: Ports,
    /// GitHub Releases `latest.yml` (a Mac: `latest-mac.yml`) for the updater (T6.4); only production has one.
    pub update_feed: Option<&'static str>,
    /// Start at login (T6.3).
    pub login_item: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DataRoot {
    /// This folder under %LOCALAPPDATA%; on macOS under `~/Library/Application Support`.
    LocalAppData(&'static str),
    /// A disposable folder under %TEMP% (macOS: `std::env::temp_dir()`), given as TJOMMIE_HOME (tests, the update test).
    Disposable,
}

/// The daemon's ports: the app's and the phone's (LAN). 0 asks for any free port.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Ports {
    pub app: u16,
    pub lan: u16,
}

/// The release feed (`latest.yml` of the newest GitHub release). The address is written only in a production build,
/// so a dev, e2e or update-test binary has no way to look for an update and doesn't even contain the address (spec
/// §3.10). A `const` holding it in every build wouldn't reach the binary while nothing refers to it, but one non-test
/// use (a comparison, a log line) would put it there; `tests/no_feed_in_binary.rs` and CI's binary scan are the
/// backstop for that. A Mac reads the release's `latest-mac.yml` (plan M3 U1), which names the app's zip.
#[cfg(tjommie_identity = "production")]
const PRODUCTION_FEED: Option<&str> = Some(per_os(
    "https://github.com/tsnyders/tjommie/releases/latest/download/latest.yml",
    "https://github.com/tsnyders/tjommie/releases/latest/download/latest-mac.yml",
));
#[cfg(not(tjommie_identity = "production"))]
const PRODUCTION_FEED: Option<&str> = None;

/// The GitHub Releases API address the Mac checks for a newer `.dmg` (plan 0.7.U1, owner decision Q4). Same repository
/// as `PRODUCTION_FEED`, but a different path for a different purpose: the feed's `.../releases/latest/download/...` is
/// the Windows installer's `latest.yml`, while this is the REST endpoint that lists a release's assets.
pub const PRODUCTION_RELEASES: &str =
    "https://api.github.com/repos/tsnyders/tjommie/releases/latest";
/// A `.dmg`'s `browser_download_url` must start with this prefix before the Mac offers it. Anything else isn't ours.
pub const PRODUCTION_DOWNLOAD_PREFIX: &str =
    "https://github.com/tsnyders/tjommie/releases/download/";

pub const PRODUCTION: Identity = Identity {
    kind: Kind::Production,
    name: "production",
    app_id: per_os("com.tsnyders.tjommie", "dev.tjommie.app"),
    product: "Tjommie",
    exe: per_os("Tjommie.exe", "Tjommie"),
    data_root: DataRoot::LocalAppData("Tjommie"),
    ports: Ports {
        app: 47100,
        lan: 47101,
    },
    update_feed: PRODUCTION_FEED,
    login_item: true,
};

pub const DEV: Identity = Identity {
    kind: Kind::Dev,
    name: "dev",
    app_id: per_os("com.tsnyders.tjommie-rs", "dev.tjommie.app.dev"),
    product: "Tjommie RS",
    exe: per_os("TjommieRS.exe", "TjommieRS"),
    data_root: DataRoot::LocalAppData("Tjommie-rs"),
    ports: Ports {
        app: 47200,
        lan: 47201,
    },
    update_feed: None,
    login_item: false,
};

/// The isolated update-test app (`packages/desktop/scripts/update-test-guards.ts`). The test hands it its feed.
pub const UPDATE_TEST: Identity = Identity {
    kind: Kind::UpdateTest,
    name: "updatetest",
    app_id: per_os(
        "com.tsnyders.tjommie.updatetest",
        "dev.tjommie.app.updatetest",
    ),
    product: "Tjommie Update Test",
    exe: per_os("Tjommie Update Test.exe", "Tjommie Update Test"),
    data_root: DataRoot::Disposable,
    ports: Ports { app: 0, lan: 0 },
    update_feed: None,
    login_item: false,
};

/// The e2e tests' app: a temp root, any free port.
pub const E2E: Identity = Identity {
    kind: Kind::E2e,
    name: "e2e",
    app_id: per_os("com.tsnyders.tjommie.e2e", "dev.tjommie.app.e2e"),
    product: "Tjommie E2E",
    exe: per_os("tjommie-desktop.exe", "tjommie-desktop"),
    data_root: DataRoot::Disposable,
    ports: Ports { app: 0, lan: 0 },
    update_feed: None,
    login_item: false,
};

#[cfg(tjommie_identity = "production")]
pub const CURRENT: Identity = PRODUCTION;
#[cfg(tjommie_identity = "dev")]
pub const CURRENT: Identity = DEV;
#[cfg(tjommie_identity = "updatetest")]
pub const CURRENT: Identity = UPDATE_TEST;
#[cfg(tjommie_identity = "e2e")]
pub const CURRENT: Identity = E2E;

impl Identity {
    /// Where this run keeps its data: TJOMMIE_HOME when set (as in Electron's `dataRootFor`), else the identity's folder
    /// under %LOCALAPPDATA% (macOS: `~/Library/Application Support`). A disposable identity has no folder of its own and
    /// needs TJOMMIE_HOME. The caller still checks the result with `owner_safety::assert_root_allowed`.
    pub fn data_root(&self) -> Result<PathBuf, String> {
        if let Some(home) = std::env::var_os("TJOMMIE_HOME") {
            return Ok(PathBuf::from(home));
        }
        match self.data_root {
            DataRoot::LocalAppData(folder) => app_data()
                .map(|base| base.join(folder))
                .ok_or_else(|| per_os("LOCALAPPDATA is not set", "HOME is not set").to_owned()),
            DataRoot::Disposable => Err(format!(
                "{} needs TJOMMIE_HOME, a folder under the temp folder",
                self.product
            )),
        }
    }

    /// The Mac's release-check endpoints (plan 0.7.U1): the GitHub Releases API address and the prefix a `.dmg`
    /// download must use. `None` for every non-production app, so only production ever polls GitHub. The addresses are
    /// public URLs, not the Windows `latest.yml` feed the binary-hygiene scan hides; a dev binary can't become
    /// production at run time (`CURRENT` is fixed at build time), so no dev run ever asks for them.
    pub fn release_api(&self) -> Option<(&'static str, &'static str)> {
        (self.kind == Kind::Production).then_some((PRODUCTION_RELEASES, PRODUCTION_DOWNLOAD_PREFIX))
    }
}

/// Where the apps' data folders live: %LOCALAPPDATA%, or on macOS `$HOME/Library/Application Support`. `None` when the
/// variable is unset or empty.
pub fn app_data() -> Option<PathBuf> {
    let variable = per_os("LOCALAPPDATA", "HOME");
    let base = std::env::var_os(variable)
        .filter(|value| !value.is_empty())
        .map(PathBuf::from)?;
    Some(if cfg!(target_os = "macos") {
        base.join("Library").join("Application Support")
    } else {
        base
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dev_has_no_feed() {
        // Dev and the test identities: no update feed and no start at login (spec §4); production has both.
        for identity in [DEV, UPDATE_TEST, E2E] {
            assert_eq!(identity.update_feed, None, "{}", identity.name);
            assert!(!identity.login_item, "{}", identity.name);
        }
        // Production carries the feed in a production build, and in no other: its address isn't compiled in.
        assert_eq!(
            PRODUCTION.update_feed.is_some(),
            cfg!(tjommie_identity = "production")
        );
    }

    #[test]
    fn kind_matches_the_name() {
        for (identity, kind) in [
            (PRODUCTION, Kind::Production),
            (UPDATE_TEST, Kind::UpdateTest),
            (DEV, Kind::Dev),
            (E2E, Kind::E2e),
        ] {
            assert_eq!(identity.kind, kind, "{}", identity.name);
        }
        assert_eq!(
            CURRENT.kind == Kind::Production,
            cfg!(tjommie_identity = "production")
        );
    }

    #[test]
    fn only_production_has_the_release_check_endpoints() {
        // Plan 0.7.U1: the release check is a production-only feature. The other three must never see the addresses.
        for identity in [DEV, UPDATE_TEST, E2E] {
            assert!(identity.release_api().is_none(), "{}", identity.name);
        }
        assert_eq!(
            PRODUCTION.release_api(),
            Some((PRODUCTION_RELEASES, PRODUCTION_DOWNLOAD_PREFIX))
        );
        // Both endpoints name the same repository as the Windows feed.
        for endpoint in [PRODUCTION_RELEASES, PRODUCTION_DOWNLOAD_PREFIX] {
            assert!(endpoint.contains("tsnyders/tjommie"), "{endpoint}");
        }
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn a_mac_build_has_bundle_ids_and_application_support_folders() {
        assert_eq!(
            [PRODUCTION, DEV, UPDATE_TEST, E2E].map(|identity| identity.app_id),
            [
                "dev.tjommie.app",
                "dev.tjommie.app.dev",
                "dev.tjommie.app.updatetest",
                "dev.tjommie.app.e2e"
            ]
        );
        for identity in [PRODUCTION, DEV, UPDATE_TEST, E2E] {
            assert!(!identity.exe.ends_with(".exe"), "{}", identity.exe);
        }
        let home = PathBuf::from(std::env::var_os("HOME").expect("a Mac user has a HOME"));
        let support = home.join("Library").join("Application Support");
        assert_eq!(app_data(), Some(support.clone()));
        if std::env::var_os("TJOMMIE_HOME").is_none() {
            assert_eq!(DEV.data_root(), Ok(support.join("Tjommie-rs")));
            assert_eq!(PRODUCTION.data_root(), Ok(support.join("Tjommie")));
            assert!(
                E2E.data_root().is_err(),
                "a disposable app needs TJOMMIE_HOME"
            );
        }
    }

    #[test]
    fn follows_tjommie_identity_and_defaults_to_dev() {
        assert_eq!(
            CURRENT.name,
            option_env!("TJOMMIE_IDENTITY").unwrap_or("dev")
        );
    }
}
