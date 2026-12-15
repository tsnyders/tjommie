//! Start at sign-in.
//!
//! On Windows (T6.3; a port of `login-item.ts`) this writes what Electron's `setLoginItemSettings` writes:
//! the value named by the app's AppUserModelID in `HKCU\Software\Microsoft\Windows\CurrentVersion\Run`,
//! holding `"<exe>" --hidden`, so an entry R1 already made keeps working for the Rust app in the same install
//! folder. Dev, e2e and update-test builds and a run with its own `TJOMMIE_USER_DATA` never write it. Windows'
//! `get`/`set`/`sync` are byte-identical to 0.7.0.
//!
//! On macOS (plan 0.7.L1) the same [`LoginItem`] manages the app as an `SMAppService` login item behind the
//! [`LaunchService`] trait, so the state machine is testable on any OS. Only a production app installed in
//! Applications may register; a run from a mounted disk image or a bare executable is refused with plain words.
//! A Mac's `sync()` never enables the item by itself (it follows only the person's choice), and `get()` reads
//! the live status each call so changes in System Settings → Login Items show at once. [`LoginItem::status`]
//! reports the four states and [`drifted`] flags the ad-hoc `CDHash` reset that can follow an update (§8).

use std::path::{Path, PathBuf};
use std::sync::Arc;

use super::registry::{Hive, Registry};
use crate::identity::{Identity, Kind};

pub const RUN_KEY: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";
/// Where Task Manager and Settings record whether the user turned a startup entry off.
pub const APPROVED_KEY: &str =
    r"Software\Microsoft\Windows\CurrentVersion\Explorer\StartupApproved\Run";
const ARGS: &str = "--hidden";
/// The marker Electron's `syncLoginItem` leaves in its userData folder once it has made its one-time default.
const MARKER: &str = "login-item-set";
/// Plan 0.7.L1: why a Mac run that cannot manage a login item refuses, in words for the person. The name is
/// kept from the old "coming in M3" refusal because `desktop` still refers to it; the wording now explains why.
pub const MAC_NOT_YET: &str =
    "Start at login is only available in Tjommie installed in Applications.";
/// Why a dev or test build shows start at login as unavailable, on Windows and on a Mac alike.
const NOT_INSTALLED: &str = "Start at login is only available in an installed build of Tjommie.";
/// Plan 0.7.L1: why `SMAppServiceStatusNotFound` reads as unavailable, in words for the person.
const SERVICE_NOT_FOUND: &str =
    "macOS could not find this login item. Reinstall Tjommie, then try again.";

/// `startsHidden`: NSIS relaunches an updated app with `--updated`; that restart stays in the tray too.
pub fn starts_hidden(argv: &[String]) -> bool {
    argv.iter()
        .any(|arg| arg == "--hidden" || arg == "--updated")
}

/// Whether this run may touch the start-at-login entry at all (Windows' rule, unchanged).
pub fn allowed(identity_login_item: bool, own_user_data_dir: Option<&str>) -> bool {
    identity_login_item && own_user_data_dir.is_none_or(str::is_empty)
}

pub struct LoginItemConfig {
    pub allowed: bool,
    /// The Run value's name: the AppUserModelID (Electron's default).
    pub value_name: String,
    pub exe: PathBuf,
    /// Electron's userData folder (`%APPDATA%\Tjommie`), where the one-time marker lives.
    pub user_data: PathBuf,
}

impl LoginItemConfig {
    /// The config for this run, all from the identity. Windows' rule is byte-identical to 0.7.0. On a Mac
    /// (plan 0.7.L1) a production run inside a `.app` bundle is allowed so `/Volumes/...` runs reach
    /// `mac_status` and `mac_set`'s disk-image refusal (while still allowing turning off); bare binaries and
    /// non-production runs stay not allowed. `user_data` is `AppDirs::user_data`, already through `owner_safety`.
    pub fn for_this_run(
        identity: &Identity,
        user_data: &Path,
        own_user_data_env: Option<&str>,
    ) -> std::io::Result<LoginItemConfig> {
        let exe = std::env::current_exe()?;
        let permitted = if cfg!(windows) {
            allowed(identity.login_item, own_user_data_env)
        } else if cfg!(target_os = "macos") {
            mac_allowed(identity, own_user_data_env, &exe)
        } else {
            false
        };
        Ok(LoginItemConfig {
            allowed: permitted,
            value_name: identity.app_id.into(),
            exe,
            user_data: user_data.to_path_buf(),
        })
    }
}

/// Pure `allowed` decision for a Mac run (plan 0.7.L1): production identity, no own `TJOMMIE_USER_DATA`,
/// and running from inside a `.app` bundle. A mounted `/Volumes/...` `.app` bundle remains allowed so
/// `mac_status` and `mac_set(true)` return the disk-image refusal while `mac_set(false)` stays allowed.
fn mac_allowed(identity: &Identity, own_user_data_env: Option<&str>, exe: &Path) -> bool {
    allowed(identity.login_item, own_user_data_env)
        && identity.kind == Kind::Production
        && in_mac_app_bundle(exe)
}

/// Plan 0.7.L1: what Settings → General shows for start at login.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LoginItemStatus {
    Enabled,
    Disabled,
    RequiresApproval,
    Unavailable(String),
}

/// Plan 0.7.L1 (§8, ad-hoc CDHash drift): an ad-hoc-signed update changes the binary's CDHash, so macOS
/// can drop the registration or ask for approval again. General offers "Open Login Items" only when the
/// person wants it on (`Some(true)`) but macOS no longer has it ready.
pub fn drifted(desired: Option<bool>, status: &LoginItemStatus) -> bool {
    desired == Some(true)
        && matches!(
            status,
            LoginItemStatus::Disabled | LoginItemStatus::RequiresApproval
        )
}

fn in_mac_app_bundle(exe: &Path) -> bool {
    fn name(path: &Path) -> Option<&str> {
        path.file_name().and_then(|part| part.to_str())
    }
    let macos = exe.parent();
    let contents = macos.and_then(|p| p.parent());
    let app = contents.and_then(|p| p.parent());
    macos.is_some_and(|p| name(p) == Some("MacOS"))
        && contents.is_some_and(|p| name(p) == Some("Contents"))
        && app.is_some_and(|p| name(p).is_some_and(|n| n.ends_with(".app")))
}

/// Plan 0.7.L1: the pure path decision for a Mac run — why it cannot register a login item from where it
/// is running, or `None` when it may. A mounted disk image (under `/Volumes/`) must be copied to
/// Applications first; a bare executable not inside `*.app/Contents/MacOS/` is not an installed app. Pure
/// so every OS tests it, with no personal paths.
fn mac_refusal(exe: &Path) -> Option<String> {
    if exe.starts_with("/Volumes") {
        return Some("Move Tjommie to Applications first, then turn this on.".to_owned());
    }
    if in_mac_app_bundle(exe) {
        None
    } else {
        Some(
            "Start at login is available once Tjommie is installed as an app in Applications."
                .to_owned(),
        )
    }
}

/// The four answers `SMAppService.mainApp.status` can give (plan 0.7.L1), kept distinct from
/// [`LoginItemStatus`] so the launch service need not know the UI's wording; [`status_of`] maps them.
/// Only the real `SMAppService` (macOS) and the tests make the other three, so elsewhere they are never made.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[cfg_attr(not(any(test, target_os = "macos")), allow(dead_code))]
enum MacStatus {
    Enabled,
    NotRegistered,
    RequiresApproval,
    NotFound,
}

fn status_of(mac: MacStatus) -> LoginItemStatus {
    match mac {
        MacStatus::Enabled => LoginItemStatus::Enabled,
        MacStatus::NotRegistered => LoginItemStatus::Disabled,
        MacStatus::RequiresApproval => LoginItemStatus::RequiresApproval,
        MacStatus::NotFound => LoginItemStatus::Unavailable(SERVICE_NOT_FOUND.to_owned()),
    }
}

/// Plan 0.7.L1: the small seam behind the macOS `SMAppService` calls, injected into [`LoginItem`] so the
/// whole state machine (status, register, unregister, drift) is testable on any OS with a fake.
trait LaunchService: Send + Sync {
    fn status(&self) -> MacStatus;
    fn register(&self) -> Result<(), String>;
    fn unregister(&self) -> Result<(), String>;
}

#[cfg(target_os = "macos")]
struct SMAppServiceLaunch;

#[cfg(target_os = "macos")]
impl LaunchService for SMAppServiceLaunch {
    fn status(&self) -> MacStatus {
        use objc2_service_management::{SMAppService, SMAppServiceStatus};
        // SAFETY: `mainAppService` and `status` take no arguments and hand back an object / a plain enum;
        // neither keeps a pointer past the call.
        unsafe {
            let service = SMAppService::mainAppService();
            let status = service.status();
            if status == SMAppServiceStatus::Enabled {
                MacStatus::Enabled
            } else if status == SMAppServiceStatus::NotRegistered {
                MacStatus::NotRegistered
            } else if status == SMAppServiceStatus::RequiresApproval {
                MacStatus::RequiresApproval
            } else {
                // Any future or unexpected value reads as "not found", i.e. unavailable, never a crash.
                MacStatus::NotFound
            }
        }
    }

    fn register(&self) -> Result<(), String> {
        use objc2_service_management::SMAppService;
        // SAFETY: as above; the NSError is owned by the call and turned into plain words at once.
        unsafe { SMAppService::mainAppService().registerAndReturnError() }.map_err(|error| {
            format!(
                "Tjommie could not turn on start at login: {}. Open System Settings → General → Login Items to check it.",
                error.localizedDescription()
            )
        })
    }

    fn unregister(&self) -> Result<(), String> {
        use objc2_service_management::SMAppService;
        // SAFETY: as above; the NSError is owned by the call and turned into plain words at once.
        unsafe { SMAppService::mainAppService().unregisterAndReturnError() }.map_err(|error| {
            format!(
                "Tjommie could not turn off start at login: {}. Open System Settings → General → Login Items to check it.",
                error.localizedDescription()
            )
        })
    }
}

pub struct LoginItem {
    registry: Arc<dyn Registry>,
    config: LoginItemConfig,
    /// `Some` on a macOS run (the real `SMAppService`, or a fake injected by a test): `get`/`set`/`sync`/
    /// `status` use the launch service. `None` selects the Windows registry backend, byte-identical to 0.7.0.
    launch: Option<Arc<dyn LaunchService>>,
}

impl LoginItem {
    pub fn new(registry: Arc<dyn Registry>, config: LoginItemConfig) -> LoginItem {
        LoginItem {
            registry,
            config,
            launch: default_launch(),
        }
    }

    /// Test seam (plan 0.7.L1): build the Windows registry backend explicitly, so its 0.7.0 behaviour is
    /// pinned on any OS (the stand-in for `Chrome::Windows`, which lives in the `desktop` crate, not here).
    #[cfg(test)]
    fn windows(registry: Arc<dyn Registry>, config: LoginItemConfig) -> LoginItem {
        LoginItem {
            registry,
            config,
            launch: None,
        }
    }

    /// Test seam (plan 0.7.L1): inject a fake (or the real) launch service, so the Mac state machine runs
    /// and is asserted on any OS.
    #[cfg(test)]
    fn mac(
        registry: Arc<dyn Registry>,
        config: LoginItemConfig,
        launch: Arc<dyn LaunchService>,
    ) -> LoginItem {
        LoginItem {
            registry,
            config,
            launch: Some(launch),
        }
    }

    fn command(&self) -> String {
        format!("\"{}\" {ARGS}", self.config.exe.display())
    }

    /// Windows records "the user turned this off" as a 12-byte value whose first byte is odd (Task Manager
    /// writes 03). Without a record, the entry is on.
    fn approved(&self) -> bool {
        self.registry
            .read_binary(Hive::CurrentUser, APPROVED_KEY, &self.config.value_name)
            .and_then(|bytes| bytes.first().copied())
            .is_none_or(|first| first & 1 == 0)
    }

    /// Windows: turns it on once, the first packaged run (T6.3). A Mac never enables it on its own —
    /// it follows only the person's choice (plan 0.7.L1).
    pub fn sync(&self) -> Result<(), String> {
        match &self.launch {
            Some(_) => Ok(()),
            None => self.windows_sync(),
        }
    }

    /// Whether Windows will start the app at sign-in, or (on a Mac) the live `SMAppService` status.
    pub fn get(&self) -> bool {
        match &self.launch {
            Some(launch) => self.mac_get(launch.as_ref()),
            None => self.windows_get(),
        }
    }

    /// Turns start at login on or off. On Windows it writes the Run key; on a Mac it registers or
    /// unregisters the `SMAppService` login item.
    pub fn set(&self, on: bool) -> Result<(), String> {
        match &self.launch {
            Some(launch) => self.mac_set(launch.as_ref(), on),
            None => self.windows_set(on),
        }
    }

    /// Plan 0.7.L1: the state Settings → General shows. Windows derives it from [`LoginItem::get`], or
    /// `Unavailable` when the run may not write an entry; a Mac reads the live `SMAppService` status, or
    /// `Unavailable` with a reason when the run cannot register.
    pub fn status(&self) -> LoginItemStatus {
        match &self.launch {
            Some(launch) => self.mac_status(launch.as_ref()),
            None => self.windows_status(),
        }
    }

    // --- Windows registry backend (byte-identical to 0.7.0) ---

    fn windows_sync(&self) -> Result<(), String> {
        if !self.config.allowed {
            return Ok(());
        }
        let marker = self.config.user_data.join(MARKER);
        if marker.exists() {
            return Ok(());
        }
        self.windows_set(true)?;
        std::fs::create_dir_all(&self.config.user_data)
            .and_then(|()| std::fs::write(&marker, b""))
            .map_err(|error| format!("The start-at-login marker could not be written: {error}"))
    }

    fn windows_get(&self) -> bool {
        if !self.config.allowed {
            return false;
        }
        let registered =
            self.registry
                .read_string(Hive::CurrentUser, RUN_KEY, &self.config.value_name);
        registered.is_some_and(|value| value.eq_ignore_ascii_case(&self.command()))
            && self.approved()
    }

    fn windows_set(&self, on: bool) -> Result<(), String> {
        if !self.config.allowed {
            return if cfg!(windows) {
                Ok(())
            } else {
                Err(MAC_NOT_YET.into())
            };
        }
        let name = &self.config.value_name;
        if on {
            self.registry.write_string(RUN_KEY, name, &self.command())?;
            // Turning it on again clears an earlier "off" from Task Manager, as Electron's default does.
            self.registry.delete_value(APPROVED_KEY, name)
        } else {
            self.registry.delete_value(RUN_KEY, name)?;
            self.registry.delete_value(APPROVED_KEY, name)
        }
    }

    fn windows_status(&self) -> LoginItemStatus {
        if !self.config.allowed {
            LoginItemStatus::Unavailable(NOT_INSTALLED.to_owned())
        } else if self.windows_get() {
            LoginItemStatus::Enabled
        } else {
            LoginItemStatus::Disabled
        }
    }

    // --- macOS SMAppService backend (plan 0.7.L1) ---

    fn mac_status(&self, launch: &dyn LaunchService) -> LoginItemStatus {
        if let Some(reason) = mac_refusal(&self.config.exe) {
            return LoginItemStatus::Unavailable(reason);
        }
        // Inside a bundle but not allowed: a dev or test build, which has no login item by design.
        if !self.config.allowed {
            return LoginItemStatus::Unavailable(NOT_INSTALLED.to_owned());
        }
        status_of(launch.status())
    }

    fn mac_get(&self, launch: &dyn LaunchService) -> bool {
        // Reads the live status each call so changes in System Settings → Login Items show at once.
        self.config.allowed
            && mac_refusal(&self.config.exe).is_none()
            && launch.status() == MacStatus::Enabled
    }

    fn mac_set(&self, launch: &dyn LaunchService, on: bool) -> Result<(), String> {
        if !self.config.allowed {
            return Err(MAC_NOT_YET.to_string());
        }
        // A Mac follows only the person's choice: on registers, off unregisters, nothing else.
        if on {
            if let Some(reason) = mac_refusal(&self.config.exe) {
                return Err(reason);
            }
            launch.register()
        } else {
            launch.unregister()
        }
    }
}

#[cfg(target_os = "macos")]
fn default_launch() -> Option<Arc<dyn LaunchService>> {
    Some(Arc::new(SMAppServiceLaunch))
}

#[cfg(not(target_os = "macos"))]
fn default_launch() -> Option<Arc<dyn LaunchService>> {
    None
}

#[cfg(test)]
mod tests {
    use std::sync::{Arc, Mutex};

    use super::super::registry::Fake;
    use super::*;

    // A Windows install folder (named after the package, so lowercase) — no personal paths.
    const EXE: &str = r"C:\Programs\tjommie\Tjommie.exe";
    const NAME: &str = "com.tsnyders.tjommie";

    /// A Windows-backed item: pins the 0.7.0 registry behaviour on any OS.
    fn item(registry: &Arc<Fake>, user_data: &Path, allowed: bool) -> LoginItem {
        LoginItem::windows(
            Arc::clone(registry) as Arc<dyn Registry>,
            LoginItemConfig {
                allowed,
                value_name: NAME.into(),
                exe: PathBuf::from(EXE),
                user_data: user_data.to_path_buf(),
            },
        )
    }

    /// An installed Mac app's executable (plan 0.7.L1) — no personal paths.
    fn bundle_exe() -> PathBuf {
        PathBuf::from("/Applications/Tjommie.app/Contents/MacOS/Tjommie")
    }

    /// A Mac-backed item with an injected fake launch service: the whole state machine runs on any OS.
    fn mac_item(launch: &Arc<FakeLaunch>, allowed: bool, exe: PathBuf) -> LoginItem {
        LoginItem::mac(
            Arc::new(Fake::default()) as Arc<dyn Registry>,
            LoginItemConfig {
                allowed,
                value_name: NAME.into(),
                exe,
                user_data: PathBuf::new(),
            },
            Arc::clone(launch) as Arc<dyn LaunchService>,
        )
    }

    /// Plan 0.7.L1 test double: a settable `SMAppService` status and a log of register/unregister calls.
    struct FakeLaunch {
        status: Mutex<MacStatus>,
        calls: Mutex<Vec<&'static str>>,
    }

    impl FakeLaunch {
        fn new(status: MacStatus) -> Arc<FakeLaunch> {
            Arc::new(FakeLaunch {
                status: Mutex::new(status),
                calls: Mutex::new(Vec::new()),
            })
        }
        fn calls(&self) -> Vec<&'static str> {
            self.calls.lock().unwrap().clone()
        }
    }

    impl LaunchService for FakeLaunch {
        fn status(&self) -> MacStatus {
            *self.status.lock().unwrap()
        }
        fn register(&self) -> Result<(), String> {
            self.calls.lock().unwrap().push("register");
            Ok(())
        }
        fn unregister(&self) -> Result<(), String> {
            self.calls.lock().unwrap().push("unregister");
            Ok(())
        }
    }

    fn argv(args: &[&str]) -> Vec<String> {
        args.iter().map(|arg| (*arg).to_string()).collect()
    }

    // A Mac production run launched from a bare test binary is not an installed .app bundle, so the config
    // is not allowed and the run refuses with a reason, leaving no marker and no registry writes.
    #[cfg(not(windows))]
    #[test]
    fn a_mac_run_outside_a_bundle_is_not_allowed_and_refuses() {
        let user_data = tempfile::tempdir().unwrap();
        let config =
            LoginItemConfig::for_this_run(&crate::identity::PRODUCTION, user_data.path(), None)
                .unwrap();
        assert!(
            !config.allowed,
            "a test binary is not an installed .app bundle"
        );
        let registry = Arc::new(Fake::default());
        let login = LoginItem::new(Arc::clone(&registry) as Arc<dyn Registry>, config);
        login.sync().unwrap();
        assert_eq!(login.set(true), Err(MAC_NOT_YET.to_string()));
        assert_eq!(login.set(false), Err(MAC_NOT_YET.to_string()));
        assert!(!login.get());
        assert!(matches!(login.status(), LoginItemStatus::Unavailable(_)));
        assert_eq!(registry.writes(), 0);
    }

    // `login-item.test.ts` "starts hidden only when requested".
    #[test]
    fn starts_hidden_only_when_requested() {
        assert!(!starts_hidden(&argv(&["Tjommie.exe"])));
        assert!(starts_hidden(&argv(&["Tjommie.exe", "--hidden"])));
        assert!(starts_hidden(&argv(&["Tjommie.exe", "--updated"])));
    }

    // "defaults on once for a packaged app and preserves a later user choice" (Windows registry backend).
    #[test]
    fn defaults_on_once_and_preserves_a_later_user_choice() {
        let user_data = tempfile::tempdir().unwrap();
        let registry = Arc::new(Fake::default());
        let login = item(&registry, user_data.path(), true);
        login.sync().unwrap();
        assert_eq!(
            registry
                .read_string(Hive::CurrentUser, RUN_KEY, NAME)
                .as_deref(),
            Some(format!("\"{EXE}\" --hidden").as_str())
        );
        assert!(login.get());
        assert!(user_data.path().join("login-item-set").exists());
        login.set(false).unwrap();
        login.sync().unwrap();
        assert!(!login.get());
        assert_eq!(registry.read_string(Hive::CurrentUser, RUN_KEY, NAME), None);
    }

    // "does not register a login item in an unpackaged app", widened to every build that may not.
    #[test]
    fn a_build_that_may_not_never_writes() {
        assert!(allowed(true, None));
        assert!(allowed(true, Some("")));
        assert!(!allowed(false, None));
        assert!(!allowed(true, Some(r"C:\tmp\smoke")));
        let user_data = tempfile::tempdir().unwrap();
        let registry = Arc::new(Fake::default());
        let login = item(&registry, user_data.path(), false);
        login.sync().unwrap();
        // A Windows build that may not stays quiet; a Mac says why (a_mac_run_outside_a_bundle...).
        if cfg!(windows) {
            login.set(true).unwrap();
            login.set(false).unwrap();
        }
        assert!(!login.get());
        assert_eq!(registry.writes(), 0);
        assert!(!user_data.path().join("login-item-set").exists());
    }

    #[test]
    fn the_config_for_this_run_comes_from_the_identity_and_the_running_exe() {
        use crate::identity::{DEV, E2E, PRODUCTION, UPDATE_TEST};
        let user_data = tempfile::tempdir().unwrap();
        let config = LoginItemConfig::for_this_run(&PRODUCTION, user_data.path(), None).unwrap();
        assert_eq!(
            config.allowed,
            cfg!(windows),
            "a Mac test binary is not an installed .app bundle"
        );
        // The identity's id, which on Windows is the Run key's value name and must never change.
        let id = if cfg!(windows) {
            "com.tsnyders.tjommie"
        } else {
            "dev.tjommie.app"
        };
        assert_eq!(config.value_name, id);
        assert_eq!(config.exe, std::env::current_exe().unwrap());
        assert_eq!(config.user_data, user_data.path());
        // Not for a smoke run beside a real install, and never for the other identities.
        let smoke =
            LoginItemConfig::for_this_run(&PRODUCTION, user_data.path(), Some(r"C:\tmp\smoke"))
                .unwrap();
        assert!(!smoke.allowed);
        for identity in [DEV, E2E, UPDATE_TEST] {
            let config = LoginItemConfig::for_this_run(&identity, user_data.path(), None).unwrap();
            assert!(!config.allowed, "{}", identity.name);
            assert_eq!(config.value_name, identity.app_id);
        }
    }

    // "reports Windows startup approval, not just the Run key".
    #[test]
    fn reports_startup_approval_not_just_the_run_key() {
        let user_data = tempfile::tempdir().unwrap();
        let registry = Arc::new(Fake::default());
        let login = item(&registry, user_data.path(), true);
        login.sync().unwrap();
        // Task Manager's "Disabled" is 03 00 00 00 and a timestamp.
        registry.set_binary(APPROVED_KEY, NAME, &[3, 0, 0, 0, 1, 2, 3, 4, 5, 6, 7, 8]);
        assert!(!login.get());
        // Its "Enabled" is 02 00 00 00 ...
        registry.set_binary(APPROVED_KEY, NAME, &[2, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0]);
        assert!(login.get());
        // Turning it on in Tjommie's own settings clears an earlier "Disabled".
        registry.set_binary(APPROVED_KEY, NAME, &[3, 0, 0, 0, 1, 2, 3, 4, 5, 6, 7, 8]);
        login.set(true).unwrap();
        assert!(login.get());
    }

    // The point of the same value name and data: an entry R1's Electron app wrote keeps working.
    #[test]
    fn an_entry_r1_wrote_keeps_working_and_is_left_alone() {
        let user_data = tempfile::tempdir().unwrap();
        // R1 had already made its one-time default, so the marker is there.
        std::fs::write(user_data.path().join("login-item-set"), b"").unwrap();
        let registry = Arc::new(Fake::default());
        registry.set_string(
            RUN_KEY,
            NAME,
            &format!("\"{}\" --hidden", EXE.to_uppercase()),
        );
        let login = item(&registry, user_data.path(), true);
        assert!(login.get(), "the same exe and --hidden, whatever the case");
        login.sync().unwrap();
        assert_eq!(registry.writes(), 0);
        // Another exe, or another argument, is not ours.
        registry.set_string(RUN_KEY, NAME, r#""C:\other\Tjommie.exe" --hidden"#);
        assert!(!login.get());
        registry.set_string(RUN_KEY, NAME, &format!("\"{EXE}\""));
        assert!(!login.get());
    }

    /// Plan 0.7.L1, §8: the pure path decision, tested on every OS.
    #[test]
    fn mac_refusal_refuses_a_dmg_and_a_non_bundle_run_but_allows_an_installed_app() {
        assert_eq!(
            mac_refusal(Path::new(
                "/Volumes/Tjommie/Tjommie.app/Contents/MacOS/Tjommie"
            )),
            Some("Move Tjommie to Applications first, then turn this on.".to_owned()),
            "a mounted .dmg must be copied to Applications first"
        );
        assert_eq!(
            mac_refusal(&bundle_exe()),
            None,
            "an installed .app bundle is allowed"
        );
        assert!(
            mac_refusal(Path::new("/opt/tjommie/tjommie-desktop")).is_some(),
            "a bare executable is not an installed app"
        );
        assert!(
            mac_refusal(Path::new("/Applications/Tjommie.app/MacOS/Tjommie")).is_some(),
            "a .app folder without Contents/MacOS is not the real layout"
        );
    }

    /// Plan 0.7.L1: the four SMAppService answers map to what General shows, and get() reads live.
    #[test]
    fn mac_status_maps_each_service_status_with_a_fake() {
        for (mac, expected) in [
            (MacStatus::Enabled, LoginItemStatus::Enabled),
            (MacStatus::NotRegistered, LoginItemStatus::Disabled),
            (
                MacStatus::RequiresApproval,
                LoginItemStatus::RequiresApproval,
            ),
            (
                MacStatus::NotFound,
                LoginItemStatus::Unavailable(SERVICE_NOT_FOUND.to_owned()),
            ),
        ] {
            let launch = FakeLaunch::new(mac);
            let item = mac_item(&launch, true, bundle_exe());
            assert_eq!(item.status(), expected, "status of {mac:?}");
            assert_eq!(
                item.get(),
                mac == MacStatus::Enabled,
                "get reads the live status"
            );
        }
    }

    /// Plan 0.7.L1: set(true) registers, set(false) unregisters, and sync never enables on its own.
    #[test]
    fn mac_set_registers_and_unregisters_and_sync_never_enables() {
        let launch = FakeLaunch::new(MacStatus::NotRegistered);
        let item = mac_item(&launch, true, bundle_exe());
        item.sync().unwrap();
        assert!(
            launch.calls().is_empty(),
            "a Mac follows only the person's choice"
        );
        item.set(true).unwrap();
        assert_eq!(launch.calls(), vec!["register"]);
        item.set(false).unwrap();
        assert_eq!(launch.calls(), vec!["register", "unregister"]);
    }

    /// Plan 0.7.L1: a run that may not register refuses with a reason and shows Unavailable.
    #[test]
    fn a_mac_run_that_is_not_allowed_refuses_and_shows_unavailable() {
        let launch = FakeLaunch::new(MacStatus::NotRegistered);
        let item = mac_item(&launch, false, bundle_exe());
        assert_eq!(item.set(true), Err(MAC_NOT_YET.to_string()));
        assert_eq!(item.set(false), Err(MAC_NOT_YET.to_string()));
        assert!(
            launch.calls().is_empty(),
            "no SMAppService call when not allowed"
        );
        assert!(matches!(item.status(), LoginItemStatus::Unavailable(_)));
        assert!(!item.get());
    }

    /// A dev build installed in Applications is not allowed; it says so, not that it must be installed.
    #[test]
    fn a_dev_build_in_applications_says_it_is_not_an_installed_build() {
        let launch = FakeLaunch::new(MacStatus::NotRegistered);
        let item = mac_item(&launch, false, bundle_exe());
        assert_eq!(
            item.status(),
            LoginItemStatus::Unavailable(NOT_INSTALLED.to_owned())
        );
    }

    /// Plan 0.7.L1: a run from a mounted disk image shows the "move to Applications" words.
    #[test]
    fn mac_status_refuses_a_dmg_run() {
        let launch = FakeLaunch::new(MacStatus::Enabled);
        let item = mac_item(
            &launch,
            true,
            PathBuf::from("/Volumes/Tjommie/Tjommie.app/Contents/MacOS/Tjommie"),
        );
        assert!(
            matches!(item.status(), LoginItemStatus::Unavailable(ref reason)
                if reason.contains("Move Tjommie to Applications first")),
            "the mounted-disk-image words are shown"
        );
        assert!(launch.calls().is_empty());
    }

    /// Plan 0.7.L1: enabling from a mounted disk image returns the refusal without registering;
    /// turning it off stays allowed.
    #[test]
    fn mac_set_refuses_enabling_from_a_dmg_but_allows_turning_off() {
        let launch = FakeLaunch::new(MacStatus::NotRegistered);
        let item = mac_item(
            &launch,
            true,
            PathBuf::from("/Volumes/Tjommie/Tjommie.app/Contents/MacOS/Tjommie"),
        );
        assert_eq!(
            item.set(true),
            Err("Move Tjommie to Applications first, then turn this on.".to_owned()),
            "enabling from /Volumes must return the mac_refusal message"
        );
        assert!(
            launch.calls().is_empty(),
            "enabling from /Volumes must not call register"
        );
        assert_eq!(item.set(false), Ok(()), "turning off stays allowed");
        assert_eq!(launch.calls(), vec!["unregister"]);
    }

    /// Plan 0.7.L1: `mac_refusal` compares whole path components, so `/VolumesExtra/...` is allowed.
    #[test]
    fn mac_refusal_compares_whole_path_components_so_volumes_extra_is_allowed() {
        let exe = PathBuf::from("/VolumesExtra/Tjommie.app/Contents/MacOS/Tjommie");
        assert_eq!(
            mac_refusal(&exe),
            None,
            "/VolumesExtra is not the /Volumes mount root"
        );
        let launch = FakeLaunch::new(MacStatus::NotRegistered);
        let item = mac_item(&launch, true, exe);
        assert_eq!(item.status(), LoginItemStatus::Disabled);
        assert_eq!(item.set(true), Ok(()));
        assert_eq!(launch.calls(), vec!["register"]);
    }

    /// Plan 0.7.L1: `for_this_run`'s Mac `allowed` check gates on production + `.app` bundle, not
    /// `mac_refusal`, so a production `.app` mounted under `/Volumes` reaches `mac_status` and
    /// `mac_set`'s disk-image refusal (while allowing turning off) instead of failing with `MAC_NOT_YET`.
    #[test]
    fn mac_allowed_permits_a_dmg_app_bundle_so_mac_status_and_mac_set_reach_the_dmg_refusal() {
        use crate::identity::{DEV, E2E, PRODUCTION, UPDATE_TEST};
        let dmg_exe = PathBuf::from("/Volumes/Tjommie/Tjommie.app/Contents/MacOS/Tjommie");
        assert!(
            mac_allowed(&PRODUCTION, None, &dmg_exe),
            "production .app under /Volumes must be allowed so mac_set reaches mac_refusal"
        );
        assert!(mac_allowed(&PRODUCTION, None, &bundle_exe()));
        assert!(
            !mac_allowed(&PRODUCTION, None, Path::new("/opt/tjommie/tjommie-desktop")),
            "bare binary stays not allowed"
        );
        assert!(
            !mac_allowed(&PRODUCTION, Some("/tmp/smoke"), &dmg_exe),
            "own user data stays not allowed"
        );
        for identity in [DEV, E2E, UPDATE_TEST] {
            assert!(
                !mac_allowed(&identity, None, &dmg_exe),
                "non-production {} stays not allowed",
                identity.name
            );
            assert!(
                !mac_allowed(&identity, None, &bundle_exe()),
                "non-production {} stays not allowed in Applications",
                identity.name
            );
        }

        let launch = FakeLaunch::new(MacStatus::NotRegistered);
        let item = mac_item(&launch, mac_allowed(&PRODUCTION, None, &dmg_exe), dmg_exe);
        assert_eq!(
            item.status(),
            LoginItemStatus::Unavailable(
                "Move Tjommie to Applications first, then turn this on.".to_owned()
            )
        );
        assert_eq!(
            item.set(true),
            Err("Move Tjommie to Applications first, then turn this on.".to_owned())
        );
        assert!(launch.calls().is_empty());
        assert_eq!(item.set(false), Ok(()));
        assert_eq!(launch.calls(), vec!["unregister"]);
    }

    /// Plan 0.7.L1, §8 (ad-hoc CDHash drift): the post-update "Open Login Items" rule.
    #[test]
    fn drifted_truth_table() {
        use LoginItemStatus::*;
        assert!(drifted(Some(true), &Disabled));
        assert!(drifted(Some(true), &RequiresApproval));
        assert!(!drifted(Some(true), &Enabled));
        assert!(!drifted(Some(true), &Unavailable("off".into())));
        assert!(!drifted(Some(false), &Disabled));
        assert!(!drifted(Some(false), &RequiresApproval));
        assert!(!drifted(None, &Disabled));
        assert!(!drifted(None, &RequiresApproval));
    }

    /// Plan 0.7.L1: Windows' status is Enabled/Disabled from get(), or Unavailable when not allowed.
    #[test]
    fn windows_status_follows_get_and_is_unavailable_when_not_allowed() {
        let user_data = tempfile::tempdir().unwrap();
        let registry = Arc::new(Fake::default());
        let off = item(&registry, user_data.path(), false);
        assert!(matches!(off.status(), LoginItemStatus::Unavailable(_)));
        let on = item(&registry, user_data.path(), true);
        assert_eq!(on.status(), LoginItemStatus::Disabled);
        on.sync().unwrap();
        assert_eq!(on.status(), LoginItemStatus::Enabled);
        on.set(false).unwrap();
        assert_eq!(on.status(), LoginItemStatus::Disabled);
    }

    /// Plan 0.7.L1 (§8 risk row): asking the REAL SMAppService for its status from a non-bundled test
    /// binary never panics; any status is fine here.
    #[cfg(target_os = "macos")]
    #[test]
    fn real_smapp_service_status_does_not_panic_outside_a_bundle() {
        let status = SMAppServiceLaunch.status();
        assert!(matches!(
            status,
            MacStatus::Enabled
                | MacStatus::NotRegistered
                | MacStatus::RequiresApproval
                | MacStatus::NotFound
        ));
    }
}
