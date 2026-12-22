//! The updater's tests. None reaches a real server: the state machine runs against a fake `Http`, and the one test of
//! the real client talks to a throw-away server on 127.0.0.1 (the test build of `Policy::check` refuses every other
//! address).

use std::collections::VecDeque;
use std::sync::atomic::AtomicUsize;

use futures_util::FutureExt as _;

use super::*;

const APP_ID: &str = "com.example.app";
const INSTALLER: &str = "App-Setup-0.7.0.exe";

fn sha512(bytes: &[u8]) -> [u8; 64] {
    Sha512::digest(bytes).into()
}

fn feed_for(version: &str, name: &str, bytes: &[u8]) -> String {
    feed::feed_text(version, name, &sha512(bytes), bytes.len() as u64)
}

#[derive(Default)]
struct FakeHttp {
    feed: Mutex<Option<Result<String, String>>>,
    installer: Mutex<Vec<u8>>,
    download_error: Mutex<Option<String>>,
    texts: AtomicUsize,
    downloads: AtomicUsize,
    asked: Mutex<Vec<String>>,
}

impl FakeHttp {
    fn serving(feed: String, installer: &[u8]) -> Arc<FakeHttp> {
        let http = FakeHttp::default();
        *http.feed.lock().unwrap() = Some(Ok(feed));
        *http.installer.lock().unwrap() = installer.to_vec();
        Arc::new(http)
    }
}

impl Http for FakeHttp {
    fn get_text<'a>(&'a self, url: &'a Url, _max: usize) -> BoxFuture<'a, Result<String, String>> {
        self.texts.fetch_add(1, Ordering::SeqCst);
        self.asked.lock().unwrap().push(url.to_string());
        let answer = self.feed.lock().unwrap().clone();
        async move {
            // A real request takes time; this lets a second check start while the first is still going.
            tokio::task::yield_now().await;
            answer.unwrap_or_else(|| Err("no feed".into()))
        }
        .boxed()
    }

    fn download<'a>(
        &'a self,
        url: &'a Url,
        destination: &'a Path,
        _max: u64,
        progress: Progress<'a>,
    ) -> BoxFuture<'a, Result<(), String>> {
        self.downloads.fetch_add(1, Ordering::SeqCst);
        self.asked.lock().unwrap().push(url.to_string());
        let bytes = self.installer.lock().unwrap().clone();
        let error = self.download_error.lock().unwrap().clone();
        async move {
            if let Some(error) = error {
                std::fs::write(destination, b"partial").unwrap();
                return Err(error);
            }
            std::fs::write(destination, &bytes).unwrap();
            let total = bytes.len() as u64;
            progress(total / 2, Some(total));
            progress(total, Some(total));
            Ok(())
        }
        .boxed()
    }
}

/// The `AppId` it reads, and (a Mac's bundle check) a refusal of its own.
struct FakeInspector(Result<String, String>, Option<String>);

impl Inspector for FakeInspector {
    fn app_id(&self, _installer: &Path) -> Result<String, String> {
        self.0.clone()
    }

    fn check(&self, _installer: &Path, app_id: &str, _current: &Version) -> Result<(), String> {
        if let Some(message) = &self.1 {
            return Err(message.clone());
        }
        match &self.0 {
            Ok(id) if id == app_id => Ok(()),
            _ => Err(FOREIGN_APP.into()),
        }
    }
}

#[derive(Default)]
struct FakeLauncher {
    launches: Mutex<Vec<(PathBuf, Vec<String>)>>,
    /// What a writer with the user's rights could do to the installer at the moment it is launched: (open it for
    /// writing, delete it, rename it), each true if it was refused.
    swaps: Mutex<Vec<(bool, bool, bool)>>,
    /// Why this app can't install an update at all (a Mac outside /Applications), if it can't.
    refused: Option<String>,
}

impl InstallerLauncher for FakeLauncher {
    fn launch(&self, installer: &Path, args: &[&str]) -> Result<(), String> {
        let write_refused = std::fs::OpenOptions::new()
            .write(true)
            .open(installer)
            .is_err();
        let delete_refused = std::fs::remove_file(installer).is_err();
        let rename_refused = std::fs::rename(installer, installer.with_extension("moved")).is_err();
        self.swaps
            .lock()
            .unwrap()
            .push((write_refused, delete_refused, rename_refused));
        self.launches.lock().unwrap().push((
            installer.to_path_buf(),
            args.iter().map(|arg| (*arg).to_string()).collect(),
        ));
        Ok(())
    }

    fn preflight(&self) -> Result<(), String> {
        self.refused.clone().map_or(Ok(()), Err)
    }
}

struct Fixture {
    updater: Updater,
    launcher: Arc<FakeLauncher>,
    quits: Arc<AtomicUsize>,
    order: Arc<Mutex<Vec<&'static str>>>,
    root: tempfile::TempDir,
}

fn feed_url() -> Url {
    Url::parse("http://127.0.0.1:9/updates/latest.yml").unwrap()
}

struct Options {
    feed: Option<Url>,
    app_id: Result<String, String>,
    before_restart: Option<BeforeRestart>,
    current: &'static str,
    check_error: Option<String>,
    preflight_error: Option<String>,
}

impl Default for Options {
    fn default() -> Options {
        Options {
            feed: Some(feed_url()),
            app_id: Ok(APP_ID.into()),
            before_restart: None,
            current: "0.5.0",
            check_error: None,
            preflight_error: None,
        }
    }
}

fn fixture(http: Arc<FakeHttp>, options: Options) -> Fixture {
    let root = tempfile::tempdir().unwrap();
    let launcher = Arc::new(FakeLauncher {
        refused: options.preflight_error,
        ..FakeLauncher::default()
    });
    let quits = Arc::new(AtomicUsize::new(0));
    let order = Arc::new(Mutex::new(Vec::new()));
    let quit = {
        let quits = Arc::clone(&quits);
        let order = Arc::clone(&order);
        Arc::new(move || {
            quits.fetch_add(1, Ordering::SeqCst);
            order.lock().unwrap().push("quit");
        })
    };
    let updater = Updater::new(
        UpdaterConfig {
            app_id: APP_ID.into(),
            current: Version::parse(options.current).unwrap(),
            feed: options.feed,
            download_root: root.path().to_path_buf(),
        },
        UpdaterDeps {
            http: Arc::clone(&http) as Arc<dyn Http>,
            inspector: Arc::new(FakeInspector(options.app_id, options.check_error)),
            launcher: Arc::clone(&launcher) as Arc<dyn InstallerLauncher>,
            quit,
            before_restart: options.before_restart,
        },
        Handle::current(),
    );
    Fixture {
        updater,
        launcher,
        quits,
        order,
        root,
    }
}

fn installer_bytes() -> Vec<u8> {
    b"MZ a pretend installer".to_vec()
}

fn serving_a_new_version() -> Arc<FakeHttp> {
    let bytes = installer_bytes();
    FakeHttp::serving(feed_for("0.7.0", INSTALLER, &bytes), &bytes)
}

fn ready(version: &str) -> UpdateState {
    UpdateState::Ready {
        version: version.into(),
    }
}

// `updater.test.ts` "reports unsupported without configuring or checking an unpackaged app"
#[tokio::test]
async fn reports_unsupported_without_a_feed_and_checks_nothing() {
    let http = serving_a_new_version();
    let f = fixture(
        Arc::clone(&http),
        Options {
            feed: None,
            ..Options::default()
        },
    );
    assert_eq!(f.updater.state(), UpdateState::Unsupported);
    f.updater.check().await;
    f.updater.start();
    f.updater.restart();
    assert_eq!(http.texts.load(Ordering::SeqCst), 0);
    assert_eq!(f.quits.load(Ordering::SeqCst), 0);
    assert!(!f.updater.installation_pending());
    f.updater.stop();
}

// "tracks download and ready states, and restarts silently"
#[tokio::test(start_paused = true)]
async fn tracks_download_and_ready_states_and_restarts_silently() {
    let http = serving_a_new_version();
    let f = fixture(Arc::clone(&http), Options::default());
    let seen = Arc::new(Mutex::new(Vec::new()));
    let sink = Arc::clone(&seen);
    let _stop = f
        .updater
        .on_state(move |state| sink.lock().unwrap().push(state.clone()));
    assert_eq!(f.updater.state(), UpdateState::Idle);
    f.updater.start();
    tokio::task::yield_now().await; // the timers register their sleeps now, not after the clock moves
    // The first check comes after 60 s, not before.
    tokio::time::advance(Duration::from_secs(59)).await;
    assert_eq!(http.texts.load(Ordering::SeqCst), 0);
    tokio::time::advance(Duration::from_secs(1)).await;
    for _ in 0..50 {
        tokio::task::yield_now().await;
    }
    assert_eq!(http.texts.load(Ordering::SeqCst), 1);
    assert_eq!(f.updater.state(), ready("0.7.0"));
    assert_eq!(
        *seen.lock().unwrap(),
        [
            UpdateState::Checking,
            UpdateState::Downloading { percent: 0.0 },
            UpdateState::Downloading { percent: 50.0 },
            UpdateState::Downloading { percent: 100.0 },
            ready("0.7.0"),
        ]
    );
    assert!(f.updater.installation_pending());

    // A later check that fails, or finds nothing, doesn't take Ready away.
    *http.feed.lock().unwrap() = Some(Err("offline".into()));
    f.updater.check().await;
    assert_eq!(f.updater.state(), ready("0.7.0"));
    // The next check is six hours after the start, not six after the first.
    tokio::time::advance(CHECK_EVERY - FIRST_CHECK).await;
    for _ in 0..50 {
        tokio::task::yield_now().await;
    }
    assert_eq!(
        http.texts.load(Ordering::SeqCst),
        3,
        "the first, the manual one and the six-hourly one"
    );

    f.updater.restart();
    assert_eq!(f.quits.load(Ordering::SeqCst), 1);
    assert!(
        f.launcher.launches.lock().unwrap().is_empty(),
        "the installer starts from the quit path, not here"
    );
    assert_eq!(f.updater.install_on_quit(), Ok(true));
    {
        let launches = f.launcher.launches.lock().unwrap();
        assert_eq!(launches.len(), 1);
        let (path, args) = launches.first().unwrap();
        assert_eq!(
            path,
            &f.root.path().join("tjommie-update-0.7.0").join(INSTALLER)
        );
        // electron-updater's arguments for a silent restart: `--updated` so the new app starts in the tray, `/S`,
        // and `--force-run` so the silent installer starts it again.
        assert_eq!(args, &["--updated", "/S", "--force-run"]);
    }
    assert_eq!(f.updater.install_on_quit(), Ok(false), "once");
    assert_eq!(f.launcher.launches.lock().unwrap().len(), 1);
    // Once the installer has started, nothing checks again.
    f.updater.check().await;
    assert_eq!(http.texts.load(Ordering::SeqCst), 3);
    f.updater.stop();
}

// A plain Quit with a downloaded update installs it, silently and without relaunching (autoInstallOnAppQuit).
#[tokio::test]
async fn a_plain_quit_installs_a_ready_update_without_relaunching() {
    let f = fixture(serving_a_new_version(), Options::default());
    f.updater.check().await;
    assert_eq!(f.updater.state(), ready("0.7.0"));
    assert!(f.updater.installation_pending());
    assert_eq!(f.updater.install_on_quit(), Ok(true));
    let launches = f.launcher.launches.lock().unwrap();
    assert_eq!(launches.first().unwrap().1, ["--updated", "/S"]);
}

// "exports the paired PCs and appearance first, then quits, when restarting for an update"
#[tokio::test]
async fn runs_before_restart_first_then_quits() {
    let order_for_hook = Arc::new(Mutex::new(Vec::new()));
    let hook_order = Arc::clone(&order_for_hook);
    let hook: BeforeRestart = Arc::new(move || {
        let order = Arc::clone(&hook_order);
        async move {
            order.lock().unwrap().push("export");
            Ok(())
        }
        .boxed()
    });
    let f = fixture(
        serving_a_new_version(),
        Options {
            before_restart: Some(hook),
            ..Options::default()
        },
    );
    f.updater.check().await;
    let shared_order = Arc::clone(&f.order);
    f.updater.restart();
    assert_eq!(
        f.quits.load(Ordering::SeqCst),
        0,
        "not before the hook has run"
    );
    for _ in 0..50 {
        if f.quits.load(Ordering::SeqCst) == 1 {
            break;
        }
        tokio::task::yield_now().await;
    }
    assert_eq!(f.quits.load(Ordering::SeqCst), 1);
    assert_eq!(*order_for_hook.lock().unwrap(), ["export"]);
    assert_eq!(*shared_order.lock().unwrap(), ["quit"]);
    assert_eq!(f.updater.install_on_quit(), Ok(true));
}

// "a hung export can't hold the update install past 2 seconds"
#[tokio::test(start_paused = true)]
async fn a_hung_before_restart_cant_hold_the_update_past_two_seconds() {
    let gate = Arc::new(tokio::sync::Notify::new());
    let hook_gate = Arc::clone(&gate);
    let hook: BeforeRestart = Arc::new(move || {
        let gate = Arc::clone(&hook_gate);
        async move {
            gate.notified().await;
            Ok(())
        }
        .boxed()
    });
    let f = fixture(
        serving_a_new_version(),
        Options {
            before_restart: Some(hook),
            ..Options::default()
        },
    );
    f.updater.check().await;
    f.updater.restart();
    tokio::task::yield_now().await; // the bounded wait starts its 2 s now
    tokio::time::advance(Duration::from_millis(1_999)).await;
    tokio::task::yield_now().await;
    assert_eq!(f.quits.load(Ordering::SeqCst), 0);
    tokio::time::advance(Duration::from_millis(1)).await;
    for _ in 0..20 {
        tokio::task::yield_now().await;
    }
    assert_eq!(f.quits.load(Ordering::SeqCst), 1);
    // The page answers at last, too late: that must not quit a second time.
    gate.notify_waiters();
    for _ in 0..20 {
        tokio::task::yield_now().await;
    }
    assert_eq!(f.quits.load(Ordering::SeqCst), 1);
    assert_eq!(f.updater.install_on_quit(), Ok(true));
}

// "an export that fails doesn't stop the update install"
#[tokio::test]
async fn a_failing_before_restart_doesnt_stop_the_install() {
    let hook: BeforeRestart = Arc::new(|| async { Err("The page is gone.".to_string()) }.boxed());
    let f = fixture(
        serving_a_new_version(),
        Options {
            before_restart: Some(hook),
            ..Options::default()
        },
    );
    f.updater.check().await;
    f.updater.restart();
    for _ in 0..50 {
        if f.quits.load(Ordering::SeqCst) == 1 {
            break;
        }
        tokio::task::yield_now().await;
    }
    assert_eq!(f.quits.load(Ordering::SeqCst), 1);
    assert_eq!(f.updater.install_on_quit(), Ok(true));
}

// "restarting again while the export runs quits only once"
#[tokio::test]
async fn restarting_again_while_the_hook_runs_quits_only_once() {
    let started = Arc::new(AtomicUsize::new(0));
    let gate = Arc::new(tokio::sync::Notify::new());
    let (hook_started, hook_gate) = (Arc::clone(&started), Arc::clone(&gate));
    let hook: BeforeRestart = Arc::new(move || {
        hook_started.fetch_add(1, Ordering::SeqCst);
        let gate = Arc::clone(&hook_gate);
        async move {
            gate.notified().await;
            Ok(())
        }
        .boxed()
    });
    let f = fixture(
        serving_a_new_version(),
        Options {
            before_restart: Some(hook),
            ..Options::default()
        },
    );
    f.updater.check().await;
    f.updater.restart();
    f.updater.restart();
    for _ in 0..20 {
        tokio::task::yield_now().await;
    }
    assert_eq!(started.load(Ordering::SeqCst), 1);
    gate.notify_waiters();
    for _ in 0..50 {
        tokio::task::yield_now().await;
    }
    assert_eq!(f.quits.load(Ordering::SeqCst), 1);
}

// "cancels installation when daemon shutdown fails"
#[tokio::test]
async fn cancels_installation_when_daemon_shutdown_fails() {
    let f = fixture(serving_a_new_version(), Options::default());
    f.updater.check().await;
    assert!(f.updater.installation_pending());
    f.updater.restart();
    f.updater.shutdown_failed();
    assert_eq!(f.updater.install_on_quit(), Ok(false));
    assert_eq!(
        f.updater.state(),
        UpdateState::Error {
            message: SHUTDOWN_FAILURE.into()
        }
    );
    assert!(!f.updater.installation_pending());
    assert!(f.launcher.launches.lock().unwrap().is_empty());
    assert_eq!(f.quits.load(Ordering::SeqCst), 1);
}

// "does not treat a plain Quit or unsupported build as an update install"
#[tokio::test]
async fn a_plain_quit_or_an_unsupported_build_is_not_an_install() {
    let f = fixture(serving_a_new_version(), Options::default());
    assert!(!f.updater.installation_pending());
    f.updater.check().await;
    assert!(f.updater.installation_pending());
    let off = fixture(
        serving_a_new_version(),
        Options {
            feed: None,
            ..Options::default()
        },
    );
    assert!(!off.updater.installation_pending());
}

// "maps no-update and errors to state without throwing"
#[tokio::test]
async fn maps_no_update_and_errors_to_state_without_panicking() {
    let bytes = installer_bytes();
    let http = FakeHttp::serving(feed_for("0.5.0", INSTALLER, &bytes), &bytes);
    let f = fixture(Arc::clone(&http), Options::default());
    f.updater.check().await;
    assert_eq!(f.updater.state(), UpdateState::None);
    *http.feed.lock().unwrap() = Some(Err("offline".into()));
    f.updater.check().await;
    assert_eq!(
        f.updater.state(),
        UpdateState::Error {
            message: "offline".into()
        }
    );
    // A rejected download is the same.
    *http.feed.lock().unwrap() = Some(Ok(feed_for("0.7.0", INSTALLER, &bytes)));
    *http.download_error.lock().unwrap() = Some("download failed".into());
    f.updater.check().await;
    assert_eq!(
        f.updater.state(),
        UpdateState::Error {
            message: "download failed".into()
        }
    );
    let leftovers: Vec<_> = std::fs::read_dir(f.root.path().join("tjommie-update-0.7.0"))
        .unwrap()
        .collect();
    assert!(
        leftovers.is_empty(),
        "a failed download leaves nothing behind"
    );
    // And the next check can still succeed.
    *http.download_error.lock().unwrap() = None;
    f.updater.check().await;
    assert_eq!(f.updater.state(), ready("0.7.0"));
}

#[tokio::test]
async fn only_a_newer_version_is_an_update() {
    let bytes = installer_bytes();
    for (current, feed_version) in [
        ("0.7.0", "0.7.0"),
        ("0.8.0", "0.7.0"),
        ("0.7.0-beta.1", "0.7.0-alpha.1"),
        ("1.0.0", "0.9.9"),
    ] {
        let http = FakeHttp::serving(feed_for(feed_version, INSTALLER, &bytes), &bytes);
        let f = fixture(
            Arc::clone(&http),
            Options {
                current,
                ..Options::default()
            },
        );
        f.updater.check().await;
        assert_eq!(
            f.updater.state(),
            UpdateState::None,
            "{current} -> {feed_version}"
        );
        assert_eq!(http.downloads.load(Ordering::SeqCst), 0);
    }
    // A pre-release of a later version is newer than the release before it.
    let http = FakeHttp::serving(feed_for("0.7.0-test", INSTALLER, &bytes), &bytes);
    let f = fixture(
        http,
        Options {
            current: "0.6.9",
            ..Options::default()
        },
    );
    f.updater.check().await;
    assert_eq!(f.updater.state(), ready("0.7.0-test"));
}

// Review focus: the checksum. A byte changed anywhere in the download is a refusal.
#[tokio::test]
async fn rejects_bad_sha512() {
    let good = installer_bytes();
    let mut tampered = good.clone();
    tampered[3] ^= 1;
    let http = FakeHttp::serving(feed_for("0.7.0", INSTALLER, &good), &tampered);
    let f = fixture(Arc::clone(&http), Options::default());
    f.updater.check().await;
    assert_eq!(
        f.updater.state(),
        UpdateState::Error {
            message: BAD_CHECKSUM.into()
        }
    );
    assert!(!f.updater.installation_pending());
    assert_eq!(f.updater.install_on_quit(), Ok(false));
    assert!(f.launcher.launches.lock().unwrap().is_empty());
    let folder = f.root.path().join("tjommie-update-0.7.0");
    assert!(
        std::fs::read_dir(folder).unwrap().next().is_none(),
        "the refused file is deleted"
    );

    // The right bytes with the wrong length for the feed's size are refused too.
    let wrong_size = feed::feed_text("0.7.0", INSTALLER, &sha512(&good), good.len() as u64 + 1);
    let http = FakeHttp::serving(wrong_size, &good);
    let f = fixture(http, Options::default());
    f.updater.check().await;
    assert_eq!(
        f.updater.state(),
        UpdateState::Error {
            message: BAD_CHECKSUM.into()
        }
    );
}

// Review focus: an installer built for another app (a dev build's, or one a bad feed points at) never installs.
#[tokio::test]
async fn rejects_foreign_app_id() {
    for id in [
        Ok("com.example.other".to_string()),
        Ok(String::new()),
        Err("no version information".to_string()),
    ] {
        let f = fixture(
            serving_a_new_version(),
            Options {
                app_id: id,
                ..Options::default()
            },
        );
        f.updater.check().await;
        assert_eq!(
            f.updater.state(),
            UpdateState::Error {
                message: FOREIGN_APP.into()
            }
        );
        assert!(!f.updater.installation_pending());
        assert_eq!(f.updater.install_on_quit(), Ok(false));
        assert!(f.launcher.launches.lock().unwrap().is_empty());
        let folder = f.root.path().join("tjommie-update-0.7.0");
        assert!(
            std::fs::read_dir(folder).unwrap().next().is_none(),
            "the refused file is deleted"
        );
    }
}

// Review finding 5. Checking the file and then starting it leaves a window in which the file could be swapped. The check is
// made through a handle that denies writing, deleting and renaming, held until the installer has been started.
#[tokio::test]
#[cfg(windows)]
async fn the_installer_cant_be_swapped_between_the_check_and_the_launch() {
    let f = fixture(serving_a_new_version(), Options::default());
    f.updater.check().await;
    assert_eq!(f.updater.install_on_quit(), Ok(true));
    assert_eq!(*f.launcher.swaps.lock().unwrap(), [(true, true, true)]);
    let file = f.root.path().join("tjommie-update-0.7.0").join(INSTALLER);
    assert_eq!(
        std::fs::read(&file).unwrap(),
        installer_bytes(),
        "and the file is as it was"
    );
    // Once the installer has started the handle is let go, so the installer itself can replace its own files.
    assert!(std::fs::OpenOptions::new().write(true).open(&file).is_ok());
}

// The real launcher starts a file that is held open that way (a process can be created from it), with no console.
#[tokio::test]
#[cfg(windows)]
async fn the_real_launcher_starts_an_installer_held_open_for_reading() {
    let windir = std::env::var("SystemRoot").unwrap_or_else(|_| r"C:Windows".into());
    let folder = tempfile::tempdir().unwrap();
    let installer = folder.path().join("Setup.exe");
    // Any small program will do; it ignores arguments it doesn't know and exits.
    std::fs::copy(
        Path::new(&windir).join("System32").join("whoami.exe"),
        &installer,
    )
    .unwrap();
    let held = open_for_launch(&installer, &sha512(&std::fs::read(&installer).unwrap())).unwrap();
    assert_eq!(
        DetachedLauncher.launch(&installer, &["--updated", "/S"]),
        Ok(())
    );
    drop(held);
    // Let the child finish before the folder is removed.
    tokio::time::sleep(Duration::from_millis(500)).await;
}

// The file is checked again just before it runs: whatever happened to it on disk since the download is not run.
#[tokio::test]
async fn a_file_changed_after_the_download_is_not_run() {
    let f = fixture(serving_a_new_version(), Options::default());
    f.updater.check().await;
    let file = f.root.path().join("tjommie-update-0.7.0").join(INSTALLER);
    std::fs::write(&file, b"MZ something else").unwrap();
    assert_eq!(
        f.updater.install_on_quit(),
        Err(CHANGED_ON_DISK.to_string())
    );
    assert!(f.launcher.launches.lock().unwrap().is_empty());
    assert!(!file.exists());
    assert_eq!(
        f.updater.state(),
        UpdateState::Error {
            message: CHANGED_ON_DISK.into()
        }
    );
    assert!(!f.updater.installation_pending());
}

#[tokio::test]
async fn an_intact_download_from_an_earlier_run_is_reused() {
    let http = serving_a_new_version();
    let f = fixture(Arc::clone(&http), Options::default());
    f.updater.check().await;
    assert_eq!(http.downloads.load(Ordering::SeqCst), 1);
    // A new run of the app: the same feed, the same folder.
    let again = Updater::new(
        UpdaterConfig {
            app_id: APP_ID.into(),
            current: Version::new(0, 5, 0),
            feed: Some(feed_url()),
            download_root: f.root.path().to_path_buf(),
        },
        UpdaterDeps {
            http: Arc::clone(&http) as Arc<dyn Http>,
            inspector: Arc::new(FakeInspector(Ok(APP_ID.into()), None)),
            launcher: Arc::new(FakeLauncher::default()),
            quit: Arc::new(|| {}),
            before_restart: None,
        },
        Handle::current(),
    );
    again.check().await;
    assert_eq!(again.state(), ready("0.7.0"));
    assert_eq!(
        http.downloads.load(Ordering::SeqCst),
        1,
        "no second download"
    );
}

#[tokio::test]
async fn a_feed_that_names_a_path_or_another_host_downloads_nothing() {
    let bytes = installer_bytes();
    for name in [
        "..\\evil.exe",
        "sub/evil.exe",
        "https://evil.example/a.exe",
        "C:evil.exe",
    ] {
        let http = FakeHttp::serving(feed_for("0.7.0", name, &bytes), &bytes);
        let f = fixture(Arc::clone(&http), Options::default());
        f.updater.check().await;
        assert!(
            matches!(f.updater.state(), UpdateState::Error { .. }),
            "{name}"
        );
        assert_eq!(http.downloads.load(Ordering::SeqCst), 0, "{name}");
    }
}

#[tokio::test]
async fn the_installer_is_asked_for_next_to_the_feed() {
    let http = serving_a_new_version();
    let f = fixture(Arc::clone(&http), Options::default());
    f.updater.check().await;
    let asked = http.asked.lock().unwrap().clone();
    assert_eq!(
        asked,
        [
            "http://127.0.0.1:9/updates/latest.yml",
            "http://127.0.0.1:9/updates/App-Setup-0.7.0.exe"
        ]
    );
}

// A second check while one runs (the timer and the settings screen's button) is one check.
#[tokio::test]
async fn overlapping_checks_are_one_check() {
    let http = serving_a_new_version();
    let f = fixture(Arc::clone(&http), Options::default());
    tokio::join!(f.updater.check(), f.updater.check());
    assert_eq!(http.texts.load(Ordering::SeqCst), 1);
    assert_eq!(f.updater.state(), ready("0.7.0"));
}

// Plan M3 U1: a Mac reads `latest-mac.yml`, production from the build, an update-test build from a local folder.
#[cfg(target_os = "macos")]
#[test]
fn a_mac_reads_latest_mac_yml() {
    let production = Identity {
        update_feed: Some("https://github.com/example/app/releases/latest/download/latest-mac.yml"),
        ..crate::identity::PRODUCTION
    };
    let feed = resolve_feed(&production, &UpdateEnv::default())
        .unwrap()
        .unwrap();
    assert_eq!(Package::for_feed(&feed), Package::Zip);
    let test = Identity {
        kind: Kind::UpdateTest,
        ..crate::identity::DEV
    };
    let local = UpdateEnv {
        update_feed: Some("http://127.0.0.1:9/feed/"),
        ..UpdateEnv::default()
    };
    assert_eq!(
        resolve_feed(&test, &local).unwrap().unwrap().as_str(),
        "http://127.0.0.1:9/feed/latest-mac.yml"
    );
    // A dev build has no feed at all.
    assert_eq!(resolve_feed(&crate::identity::DEV, &local).unwrap(), None);
}

#[cfg(not(any(windows, target_os = "macos")))]
#[test]
fn linux_has_no_update_feed() {
    let production = Identity {
        update_feed: Some("https://github.com/example/app/releases/latest/download/latest.yml"),
        ..crate::identity::PRODUCTION
    };
    assert_eq!(
        resolve_feed(&production, &UpdateEnv::default()).unwrap(),
        None
    );
}

// Plan M3 U2: an app that can't swap itself (a Mac outside /Applications, or a folder it may not change) says so and
// downloads nothing.
#[tokio::test]
async fn an_app_that_cant_install_downloads_nothing() {
    let http = serving_a_new_version();
    let f = fixture(
        Arc::clone(&http),
        Options {
            preflight_error: Some("Move it to Applications.".into()),
            ..Options::default()
        },
    );
    f.updater.check().await;
    assert_eq!(
        f.updater.state(),
        UpdateState::Error {
            message: "Move it to Applications.".into()
        }
    );
    assert_eq!(http.downloads.load(Ordering::SeqCst), 0);
    assert_eq!(f.updater.install_on_quit(), Ok(false));
}

// Plan M3 U2: the download's own check (a Mac's bundle id and version) shows its message and deletes the file.
#[tokio::test]
async fn a_refused_download_shows_why_and_is_deleted() {
    let f = fixture(
        serving_a_new_version(),
        Options {
            check_error: Some("The update is not newer.".into()),
            ..Options::default()
        },
    );
    f.updater.check().await;
    assert_eq!(
        f.updater.state(),
        UpdateState::Error {
            message: "The update is not newer.".into()
        }
    );
    assert_eq!(f.updater.install_on_quit(), Ok(false));
    assert!(f.launcher.launches.lock().unwrap().is_empty());
    let folder = f.root.path().join("tjommie-update-0.7.0");
    assert!(std::fs::read_dir(folder).unwrap().next().is_none());
}

// "disables checks by environment and ignores restart before an update is ready"
#[test]
#[cfg(windows)]
fn the_environment_and_the_identity_decide_whether_there_is_a_feed() {
    fn identity(kind: Kind, update_feed: Option<&'static str>) -> Identity {
        Identity {
            kind,
            app_id: APP_ID,
            product: "App",
            update_feed,
            ..crate::identity::DEV
        }
    }
    let production = identity(
        Kind::Production,
        Some("https://github.com/example/app/releases/latest/download/latest.yml"),
    );
    let none = UpdateEnv::default();
    assert_eq!(
        resolve_feed(&production, &none).unwrap().unwrap().as_str(),
        "https://github.com/example/app/releases/latest/download/latest.yml"
    );
    // Off by TJOMMIE_UPDATES, and off for a smoke run with its own user-data folder.
    assert_eq!(
        resolve_feed(
            &production,
            &UpdateEnv {
                updates: Some("off"),
                ..none
            }
        )
        .unwrap(),
        None
    );
    assert_eq!(
        resolve_feed(
            &production,
            &UpdateEnv {
                user_data: Some(r"C:\tmp\smoke"),
                ..none
            }
        )
        .unwrap(),
        None
    );
    // A production build never takes its feed from the environment.
    let redirected = UpdateEnv {
        update_feed: Some("http://127.0.0.1:9/"),
        ..none
    };
    assert_eq!(
        resolve_feed(&production, &redirected).unwrap(),
        production.update_feed.map(|f| Url::parse(f).unwrap())
    );

    // The update test takes only a local feed, as a folder, and nothing without one.
    let test = identity(Kind::UpdateTest, None);
    assert_eq!(resolve_feed(&test, &none).unwrap(), None);
    let local = |text| {
        resolve_feed(
            &test,
            &UpdateEnv {
                update_feed: Some(text),
                ..none
            },
        )
    };
    assert_eq!(
        local("http://127.0.0.1:8765").unwrap().unwrap().as_str(),
        "http://127.0.0.1:8765/latest.yml"
    );
    assert_eq!(
        local("http://127.0.0.1:8765/feed/")
            .unwrap()
            .unwrap()
            .as_str(),
        "http://127.0.0.1:8765/feed/latest.yml"
    );
    assert_eq!(
        local("http://localhost:1/feed").unwrap().unwrap().as_str(),
        "http://localhost:1/feed/latest.yml"
    );
    for refused in [
        "https://evil.example/",
        "http://192.168.1.2/",
        "https://github.com/a/b/",
        "not an address",
    ] {
        assert!(local(refused).is_err(), "{refused}");
    }
}

// `identity::dev_has_no_feed`, from the updater's side: no environment gives a dev or e2e build a feed.
#[test]
fn dev_identity_has_no_feed() {
    let env = UpdateEnv {
        updates: None,
        update_feed: Some("http://127.0.0.1:8765"),
        user_data: None,
    };
    for kind in [Kind::Dev, Kind::E2e] {
        let identity = Identity {
            kind,
            app_id: APP_ID,
            product: "App",
            ..crate::identity::DEV
        };
        assert_eq!(resolve_feed(&identity, &env).unwrap(), None);
    }
    assert_eq!(
        crate::identity::CURRENT.update_feed.is_some(),
        crate::identity::CURRENT.kind == Kind::Production
    );
}

// ---- the quit path ----------------------------------------------------------------------------------------------

struct FakeHost {
    stop: Mutex<VecDeque<Result<DaemonStop, String>>>,
    calls: Mutex<Vec<String>>,
}

impl FakeHost {
    fn stopping(result: Result<DaemonStop, String>) -> FakeHost {
        FakeHost {
            stop: Mutex::new(VecDeque::from([result])),
            calls: Mutex::new(Vec::new()),
        }
    }
    fn calls(&self) -> Vec<String> {
        self.calls.lock().unwrap().clone()
    }
}

impl QuitHost for FakeHost {
    async fn close_native(&self) {
        self.calls.lock().unwrap().push("close_native".into());
    }
    async fn stop_daemon(&self) -> Result<DaemonStop, String> {
        self.calls.lock().unwrap().push("stop_daemon".into());
        self.stop
            .lock()
            .unwrap()
            .pop_front()
            .unwrap_or(Ok(DaemonStop::Graceful))
    }
    async fn close_native_host(&self) {
        self.calls.lock().unwrap().push("close_native_host".into());
    }
    fn update_not_installed(&self, daemon_stopped: bool) {
        self.calls
            .lock()
            .unwrap()
            .push(format!("update_not_installed({daemon_stopped})"));
    }
}

async fn ready_for_quit() -> Fixture {
    let f = fixture(serving_a_new_version(), Options::default());
    f.updater.check().await;
    f.updater.restart();
    f
}

#[tokio::test]
async fn quit_stops_the_daemon_before_the_installer_starts() {
    let f = ready_for_quit().await;
    let host = FakeHost::stopping(Ok(DaemonStop::Graceful));
    assert_eq!(
        run_quit(&host, &f.updater).await,
        QuitOutcome::Quit {
            installer_started: true
        }
    );
    assert_eq!(
        host.calls(),
        ["close_native", "stop_daemon", "close_native_host"]
    );
    assert_eq!(f.launcher.launches.lock().unwrap().len(), 1);
}

// Review focus and the plan's test: a daemon that had to be forced means the update is not installed.
#[tokio::test]
async fn quit_with_forced_daemon_stop_skips_install() {
    let f = ready_for_quit().await;
    let host = FakeHost::stopping(Ok(DaemonStop::Forced));
    assert_eq!(run_quit(&host, &f.updater).await, QuitOutcome::Aborted);
    assert!(f.launcher.launches.lock().unwrap().is_empty());
    assert_eq!(
        host.calls().last().map(String::as_str),
        Some("update_not_installed(true)")
    );
    assert_eq!(
        f.updater.state(),
        UpdateState::Error {
            message: SHUTDOWN_FAILURE.into()
        }
    );
    assert!(!f.updater.installation_pending());
    // Quitting again, later, doesn't install it either.
    assert_eq!(f.updater.install_on_quit(), Ok(false));
}

#[tokio::test]
async fn quit_when_the_daemons_stop_cant_be_confirmed_skips_install() {
    let f = ready_for_quit().await;
    let host = FakeHost::stopping(Err("the process list failed".into()));
    assert_eq!(run_quit(&host, &f.updater).await, QuitOutcome::Aborted);
    assert!(f.launcher.launches.lock().unwrap().is_empty());
    assert_eq!(
        host.calls().last().map(String::as_str),
        Some("update_not_installed(false)")
    );
}

// With no update to install, a daemon that needed forcing doesn't hold the quit.
#[tokio::test]
async fn a_plain_quit_goes_ahead_whatever_the_daemon_did() {
    for stop in [Ok(DaemonStop::Forced), Err("unknown".to_string())] {
        let f = fixture(serving_a_new_version(), Options::default());
        let host = FakeHost::stopping(stop);
        assert_eq!(
            run_quit(&host, &f.updater).await,
            QuitOutcome::Quit {
                installer_started: false
            }
        );
        assert!(
            !host
                .calls()
                .iter()
                .any(|call| call.starts_with("update_not_installed"))
        );
        assert!(f.launcher.launches.lock().unwrap().is_empty());
    }
}

#[tokio::test]
async fn a_downloaded_file_that_changed_is_not_run_at_quit() {
    let f = ready_for_quit().await;
    std::fs::write(
        f.root.path().join("tjommie-update-0.7.0").join(INSTALLER),
        b"MZ changed",
    )
    .unwrap();
    let host = FakeHost::stopping(Ok(DaemonStop::Graceful));
    assert_eq!(
        run_quit(&host, &f.updater).await,
        QuitOutcome::Quit {
            installer_started: false
        }
    );
    assert!(f.launcher.launches.lock().unwrap().is_empty());
}

// ---- the real HTTP client, against a server on 127.0.0.1 ----------------------------------------------------------

/// A path, the status to answer it with, extra headers, and the body.
type Route = (&'static str, u16, Vec<(&'static str, String)>, Vec<u8>);

/// Serves `routes` on a loopback port and returns it with a log of the paths asked for. One request per connection.
async fn serve(routes: Vec<Route>) -> (u16, Arc<Mutex<Vec<String>>>) {
    use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let log = Arc::new(Mutex::new(Vec::new()));
    let seen = Arc::clone(&log);
    tokio::spawn(async move {
        loop {
            let Ok((mut socket, _)) = listener.accept().await else {
                return;
            };
            let mut buffer = vec![0u8; 4096];
            let read = socket.read(&mut buffer).await.unwrap_or(0);
            let request = String::from_utf8_lossy(&buffer[..read]).to_string();
            let path = request.split_whitespace().nth(1).unwrap_or("/").to_string();
            seen.lock().unwrap().push(path.clone());
            let (status, headers, body) = routes.iter().find(|(route, ..)| *route == path).map_or(
                (404, Vec::new(), b"not found".to_vec()),
                |(_, status, headers, body)| (*status, headers.clone(), body.clone()),
            );
            let mut response = format!(
                "HTTP/1.1 {status} X\r\ncontent-length: {}\r\nconnection: close\r\n",
                body.len()
            );
            for (name, value) in headers {
                response.push_str(&format!("{name}: {value}\r\n"));
            }
            response.push_str("\r\n");
            let _ = socket.write_all(response.as_bytes()).await;
            let _ = socket.write_all(&body).await;
            let _ = socket.shutdown().await;
        }
    });
    (port, log)
}

#[tokio::test]
async fn the_real_client_follows_allowed_redirects_and_refuses_the_rest() {
    let bytes = installer_bytes();
    let feed = feed_for("0.7.0", INSTALLER, &bytes);
    // Another local server, which a redirect tries to send the updater to. The policy allows one port, so the updater
    // must refuse it without asking, even though the address is on this PC.
    let (other_port, other_log) = serve(vec![("/steal", 200, vec![], b"gotcha".to_vec())]).await;
    let (port, log) = serve(vec![
        ("/feed/latest.yml", 200, vec![], feed.into_bytes()),
        // The installer sits behind a redirect, as GitHub's release downloads do.
        (
            "/feed/App-Setup-0.7.0.exe",
            302,
            vec![("location", "/assets/1".into())],
            vec![],
        ),
        ("/assets/1", 200, vec![], bytes.clone()),
        // A redirect off this PC is never followed.
        (
            "/escape",
            302,
            vec![("location", format!("http://127.0.0.1:{other_port}/steal"))],
            vec![],
        ),
        ("/loop", 302, vec![("location", "/loop".into())], vec![]),
        ("/big", 200, vec![], vec![b'x'; 100]),
    ])
    .await;
    let base = Url::parse(&format!("http://127.0.0.1:{port}")).unwrap();
    let client = ReqwestHttp::new(Policy::LoopbackPort(port)).unwrap();

    let text = client
        .get_text(&base.join("/feed/latest.yml").unwrap(), MAX_FEED_BYTES)
        .await
        .unwrap();
    assert!(text.starts_with("version: 0.7.0"));
    let dir = tempfile::tempdir().unwrap();
    let target = dir.path().join("a.exe");
    let received = Mutex::new(Vec::new());
    client
        .download(
            &base.join("/feed/App-Setup-0.7.0.exe").unwrap(),
            &target,
            1024,
            &|done, total| received.lock().unwrap().push((done, total)),
        )
        .await
        .unwrap();
    assert_eq!(std::fs::read(&target).unwrap(), bytes);
    assert_eq!(
        received.lock().unwrap().last().copied(),
        Some((bytes.len() as u64, Some(bytes.len() as u64)))
    );

    assert!(
        client
            .get_text(&base.join("/escape").unwrap(), 1024)
            .await
            .is_err()
    );
    assert!(
        log.lock().unwrap().iter().any(|path| path == "/escape"),
        "the redirect was served"
    );
    assert!(
        other_log.lock().unwrap().is_empty(),
        "the address the redirect pointed at was never asked for"
    );
    assert!(
        client
            .get_text(&base.join("/loop").unwrap(), 1024)
            .await
            .unwrap_err()
            .contains("too many")
    );
    assert!(
        client
            .get_text(&base.join("/missing").unwrap(), 1024)
            .await
            .unwrap_err()
            .contains("404")
    );
    // The size limits hold on text and on downloads.
    assert!(
        client
            .get_text(&base.join("/big").unwrap(), 10)
            .await
            .is_err()
    );
    let capped = dir.path().join("capped.exe");
    assert!(
        client
            .download(&base.join("/big").unwrap(), &capped, 10, &|_, _| {})
            .await
            .is_err()
    );
}

// The whole flow through the real client, with only the installer inspection faked.
#[tokio::test]
async fn an_update_flows_through_the_real_client_to_ready() {
    let bytes = installer_bytes();
    let (port, _log) = serve(vec![
        (
            "/latest.yml",
            200,
            vec![],
            feed_for("0.7.0", INSTALLER, &bytes).into_bytes(),
        ),
        ("/App-Setup-0.7.0.exe", 200, vec![], bytes),
    ])
    .await;
    let root = tempfile::tempdir().unwrap();
    let updater = Updater::new(
        UpdaterConfig {
            app_id: APP_ID.into(),
            current: Version::new(0, 5, 0),
            feed: Some(Url::parse(&format!("http://127.0.0.1:{port}/latest.yml")).unwrap()),
            download_root: root.path().to_path_buf(),
        },
        UpdaterDeps {
            http: Arc::new(ReqwestHttp::new(Policy::Loopback).unwrap()),
            inspector: Arc::new(FakeInspector(Ok(APP_ID.into()), None)),
            launcher: Arc::new(FakeLauncher::default()),
            quit: Arc::new(|| {}),
            before_restart: None,
        },
        Handle::current(),
    );
    updater.check().await;
    assert_eq!(updater.state(), ready("0.7.0"));
}

// ---- the Mac release-check mode (plan 0.7.U1) ------------------------------------------------------------------
//
// These tests never reach a server: `MockReleaseHttp` hands the state machine canned GitHub answers. The OS/capability
// is pinned through `resolve_release_check_on`'s `is_mac` argument (plan §2 rule 8), so the matrix holds on every CI
// runner.

const RELEASE_API: &str = "https://api.github.com/example/app/releases/latest";
const DOWNLOAD_PREFIX: &str = "https://github.com/example/app/releases/download/";

fn dmg_url(tag: &str) -> String {
    format!("{DOWNLOAD_PREFIX}{tag}/Tjommie-{tag}.dmg")
}

/// The shape of GitHub's `releases/latest` answer: a tag, its flags, and named assets with download addresses.
fn release_json(tag: &str, draft: bool, prerelease: bool, assets: &[(&str, &str)]) -> String {
    let list: Vec<serde_json::Value> = assets
        .iter()
        .map(|(name, url)| serde_json::json!({ "name": name, "browser_download_url": url }))
        .collect();
    serde_json::json!({
        "tag_name": tag,
        "draft": draft,
        "prerelease": prerelease,
        "assets": list,
    })
    .to_string()
}

fn ok_response(etag: &str, body: String) -> ReleaseResponse {
    ReleaseResponse {
        status: 200,
        etag: Some(etag.into()),
        body,
    }
}

fn release_config(current: &str) -> ReleaseCheckConfig {
    ReleaseCheckConfig {
        current: Version::parse(current).unwrap(),
        api_url: Url::parse(RELEASE_API).unwrap(),
        download_prefix: DOWNLOAD_PREFIX.to_owned(),
    }
}

#[derive(Default)]
struct MockReleaseHttp {
    answers: Mutex<VecDeque<Result<ReleaseResponse, String>>>,
    etags: Mutex<Vec<Option<String>>>,
    urls: Mutex<Vec<String>>,
}

impl MockReleaseHttp {
    fn new(answers: Vec<Result<ReleaseResponse, String>>) -> Arc<MockReleaseHttp> {
        Arc::new(MockReleaseHttp {
            answers: Mutex::new(answers.into()),
            ..Default::default()
        })
    }
    fn etags(&self) -> Vec<Option<String>> {
        self.etags.lock().unwrap().clone()
    }
    fn urls(&self) -> Vec<String> {
        self.urls.lock().unwrap().clone()
    }
}

impl ReleaseHttp for MockReleaseHttp {
    fn latest<'a>(
        &'a self,
        url: &'a Url,
        etag: Option<&'a str>,
    ) -> BoxFuture<'a, Result<ReleaseResponse, String>> {
        self.etags.lock().unwrap().push(etag.map(String::from));
        self.urls.lock().unwrap().push(url.to_string());
        let answer = self
            .answers
            .lock()
            .unwrap()
            .pop_front()
            .unwrap_or_else(|| Err("the mock ran out of answers".into()));
        async move {
            tokio::task::yield_now().await;
            answer
        }
        .boxed()
    }
}

fn release_updater(http: Arc<MockReleaseHttp>, current: &str) -> Updater {
    Updater::release_check(release_config(current), http, Handle::current())
}

#[tokio::test]
async fn a_newer_release_with_a_dmg_reports_available() {
    let dmg = dmg_url("v0.7.1");
    let body = release_json(
        "v0.7.1",
        false,
        false,
        &[
            ("Tjommie-0.7.1.dmg", dmg.as_str()),
            (
                "Tjommie-Setup-0.7.1.exe",
                &format!("{DOWNLOAD_PREFIX}v0.7.1/Setup.exe"),
            ),
        ],
    );
    let http = MockReleaseHttp::new(vec![Ok(ok_response("etag-1", body))]);
    let updater = release_updater(Arc::clone(&http), "0.7.0");
    let seen = Arc::new(Mutex::new(Vec::new()));
    let sink = Arc::clone(&seen);
    let _stop = updater.on_state(move |s| sink.lock().unwrap().push(s.clone()));

    assert_eq!(updater.state(), UpdateState::Idle);
    updater.check_now().await;
    let available = UpdateState::Available {
        version: "0.7.1".into(),
        download_url: dmg,
    };
    assert_eq!(updater.state(), available);
    assert_eq!(
        *seen.lock().unwrap(),
        [UpdateState::Checking, available],
        "a manual check shows Checking, then the result"
    );
    assert_eq!(
        http.etags(),
        vec![None],
        "the first check sends no If-None-Match"
    );
}

#[tokio::test]
async fn a_newer_release_with_only_an_exe_reports_none() {
    let body = release_json(
        "v0.7.1",
        false,
        false,
        &[
            (
                "Tjommie-Setup-0.7.1.exe",
                &format!("{DOWNLOAD_PREFIX}v0.7.1/Setup.exe"),
            ),
            ("latest.yml", &format!("{DOWNLOAD_PREFIX}v0.7.1/latest.yml")),
        ],
    );
    let http = MockReleaseHttp::new(vec![Ok(ok_response("etag-1", body))]);
    let updater = release_updater(http, "0.7.0");
    updater.check_now().await;
    assert_eq!(
        updater.state(),
        UpdateState::None,
        "no .dmg means nothing to offer"
    );
}

#[tokio::test]
async fn same_and_older_releases_report_none() {
    for tag in ["v0.7.0", "v0.6.9"] {
        let dmg = dmg_url(tag);
        let body = release_json(tag, false, false, &[("Tjommie.dmg", dmg.as_str())]);
        let http = MockReleaseHttp::new(vec![Ok(ok_response("etag-1", body))]);
        let updater = release_updater(http, "0.7.0");
        updater.check_now().await;
        assert_eq!(updater.state(), UpdateState::None, "{tag}");
    }
}

#[tokio::test]
async fn a_foreign_download_url_is_rejected() {
    let body = release_json(
        "v0.7.1",
        false,
        false,
        &[(
            "Tjommie-0.7.1.dmg",
            "https://evil.example/Tjommie-0.7.1.dmg",
        )],
    );
    // The parser refuses an address off the repository's download prefix.
    assert!(parse_latest(&body, &Version::new(0, 7, 0), DOWNLOAD_PREFIX).is_err());
    // A manual check surfaces that refusal as a clean error, never an Available.
    let http = MockReleaseHttp::new(vec![Ok(ok_response("etag-1", body))]);
    let updater = release_updater(http, "0.7.0");
    updater.check_now().await;
    assert!(matches!(updater.state(), UpdateState::Error { .. }));
}

#[tokio::test]
async fn http_304_keeps_the_prior_state_and_sends_if_none_match() {
    let dmg = dmg_url("v0.7.1");
    let body = release_json("v0.7.1", false, false, &[("Tjommie.dmg", dmg.as_str())]);
    let http = MockReleaseHttp::new(vec![
        Ok(ok_response("etag-1", body)),
        Ok(ReleaseResponse {
            status: 304,
            etag: Some("etag-1".into()),
            body: String::new(),
        }),
    ]);
    let updater = release_updater(Arc::clone(&http), "0.7.0");
    updater.check_now().await;
    let available = UpdateState::Available {
        version: "0.7.1".into(),
        download_url: dmg,
    };
    assert_eq!(updater.state(), available);
    updater.check_now().await;
    assert_eq!(updater.state(), available, "a 304 keeps the prior state");
    assert_eq!(
        http.etags(),
        vec![None, Some("etag-1".into())],
        "the second check sends If-None-Match"
    );
}

#[tokio::test]
async fn a_rate_limit_is_a_clean_error_manually_and_silent_when_scheduled() {
    for status in [403u16, 429] {
        let limited = ReleaseResponse {
            status,
            etag: None,
            body: String::new(),
        };
        // A manual "Check now" tells the user, in plain words.
        let http = MockReleaseHttp::new(vec![Ok(limited.clone())]);
        let updater = release_updater(http, "0.7.0");
        updater.check_now().await;
        assert_eq!(
            updater.state(),
            UpdateState::Error {
                message: "GitHub is limiting update checks; try again later.".into()
            },
            "manual {status}"
        );
        // A scheduled check stays quiet: no error replaces the prior state.
        let http = MockReleaseHttp::new(vec![Ok(limited.clone())]);
        let updater = release_updater(http, "0.7.0");
        updater.run_check(CheckKind::Scheduled).await;
        assert_eq!(
            updater.state(),
            UpdateState::Idle,
            "scheduled {status} is silent"
        );
    }
    // And a scheduled failure must not replace an already-known Available.
    let dmg = dmg_url("v0.7.1");
    let body = release_json("v0.7.1", false, false, &[("Tjommie.dmg", dmg.as_str())]);
    let http = MockReleaseHttp::new(vec![
        Ok(ok_response("etag-1", body)),
        Ok(ReleaseResponse {
            status: 429,
            etag: None,
            body: String::new(),
        }),
    ]);
    let updater = release_updater(http, "0.7.0");
    updater.check_now().await;
    let available = updater.state();
    updater.run_check(CheckKind::Scheduled).await;
    assert_eq!(
        updater.state(),
        available,
        "a scheduled failure keeps Available"
    );
}

#[test]
fn resolve_release_check_depends_on_kind_env_and_os() {
    let production = crate::identity::PRODUCTION;
    let none = UpdateEnv::default();

    // The public resolver pins the OS to the build it ships on.
    assert_eq!(
        resolve_release_check(&production, &none).is_some(),
        cfg!(target_os = "macos")
    );

    // macOS + Production + a normal run gives the compiled-in endpoints.
    let config = resolve_release_check_on(&production, &none, true)
        .expect("a production Mac checks releases");
    assert_eq!(
        config.api_url.as_str(),
        crate::identity::PRODUCTION_RELEASES
    );
    assert_eq!(
        config.download_prefix,
        crate::identity::PRODUCTION_DOWNLOAD_PREFIX
    );
    assert_eq!(config.current, this_version());

    // Not macOS (Windows and everything else): nothing to check.
    assert!(resolve_release_check_on(&production, &none, false).is_none());
    // Dev, e2e and update-test builds never check.
    for identity in [
        crate::identity::DEV,
        crate::identity::UPDATE_TEST,
        crate::identity::E2E,
    ] {
        assert!(
            resolve_release_check_on(&identity, &none, true).is_none(),
            "{}",
            identity.name
        );
    }
    // TJOMMIE_UPDATES=off turns it off; any other value leaves it on.
    assert!(
        resolve_release_check_on(
            &production,
            &UpdateEnv {
                updates: Some("off"),
                ..none
            },
            true,
        )
        .is_none()
    );
    assert!(
        resolve_release_check_on(
            &production,
            &UpdateEnv {
                updates: Some("on"),
                ..none
            },
            true,
        )
        .is_some()
    );
    // A smoke run with its own user-data folder never checks; an empty value doesn't count as set.
    assert!(
        resolve_release_check_on(
            &production,
            &UpdateEnv {
                user_data: Some("/tmp/smoke"),
                ..none
            },
            true,
        )
        .is_none()
    );
    assert!(
        resolve_release_check_on(
            &production,
            &UpdateEnv {
                user_data: Some(""),
                ..none
            },
            true,
        )
        .is_some()
    );
}

#[tokio::test(start_paused = true)]
async fn release_check_start_checks_after_the_first_delay_then_every_six_hours() {
    let dmg = dmg_url("v0.7.1");
    let body = release_json("v0.7.1", false, false, &[("Tjommie.dmg", dmg.as_str())]);
    let answers = (0..3)
        .map(|_| Ok(ok_response("etag-1", body.clone())))
        .collect();
    let http = MockReleaseHttp::new(answers);
    let updater = release_updater(Arc::clone(&http), "0.7.0");

    updater.start();
    tokio::task::yield_now().await; // the timers register their sleeps now, not after the clock moves
    tokio::time::advance(Duration::from_secs(59)).await;
    for _ in 0..20 {
        tokio::task::yield_now().await;
    }
    assert_eq!(http.urls().len(), 0, "no check before 60 s");
    tokio::time::advance(Duration::from_secs(1)).await;
    for _ in 0..50 {
        tokio::task::yield_now().await;
    }
    assert_eq!(http.urls().len(), 1, "the first check ran at 60 s");
    assert_eq!(
        updater.state(),
        UpdateState::Available {
            version: "0.7.1".into(),
            download_url: dmg
        }
    );
    // The six-hourly check is six hours after start, not six after the first.
    tokio::time::advance(CHECK_EVERY - FIRST_CHECK).await;
    for _ in 0..50 {
        tokio::task::yield_now().await;
    }
    assert_eq!(http.urls().len(), 2, "the six-hourly check ran");
    updater.stop();
}

#[tokio::test]
async fn release_check_restart_and_install_on_quit_do_nothing() {
    let http = MockReleaseHttp::new(vec![]);
    let updater = release_updater(http, "0.7.0");
    updater.restart();
    assert_eq!(updater.install_on_quit(), Ok(false));
    assert!(!updater.installation_pending());
    updater.shutdown_failed();
    assert_eq!(
        updater.state(),
        UpdateState::Idle,
        "nothing is downloaded or installed"
    );
}

#[derive(Default)]
struct HeldReleaseHttp {
    entered: Arc<tokio::sync::Notify>,
    release: Arc<tokio::sync::Notify>,
    answers: Mutex<VecDeque<Result<ReleaseResponse, String>>>,
    calls: AtomicUsize,
}

impl HeldReleaseHttp {
    fn new(answers: Vec<Result<ReleaseResponse, String>>) -> Arc<HeldReleaseHttp> {
        Arc::new(HeldReleaseHttp {
            answers: Mutex::new(answers.into()),
            ..Default::default()
        })
    }
}

impl ReleaseHttp for HeldReleaseHttp {
    fn latest<'a>(
        &'a self,
        _url: &'a Url,
        _etag: Option<&'a str>,
    ) -> BoxFuture<'a, Result<ReleaseResponse, String>> {
        let call = self.calls.fetch_add(1, Ordering::SeqCst);
        let answer = self
            .answers
            .lock()
            .unwrap()
            .pop_front()
            .unwrap_or_else(|| Err("the mock ran out of answers".into()));
        let entered = Arc::clone(&self.entered);
        let release = Arc::clone(&self.release);
        async move {
            if call == 0 {
                entered.notify_one();
                release.notified().await;
            }
            answer
        }
        .boxed()
    }
}

#[tokio::test]
async fn a_manual_check_during_a_scheduled_check_shows_checking_and_reports_the_error() {
    let http = HeldReleaseHttp::new(vec![Ok(ReleaseResponse {
        status: 429,
        etag: None,
        body: String::new(),
    })]);
    let updater = Updater::release_check(
        release_config("0.7.0"),
        Arc::clone(&http) as Arc<dyn ReleaseHttp>,
        Handle::current(),
    );
    let seen = Arc::new(Mutex::new(Vec::new()));
    let sink = Arc::clone(&seen);
    let _stop = updater.on_state(move |s| sink.lock().unwrap().push(s.clone()));

    let scheduled = {
        let updater = updater.clone();
        tokio::spawn(async move {
            updater.run_check(CheckKind::Scheduled).await;
        })
    };
    http.entered.notified().await;
    assert_eq!(updater.state(), UpdateState::Idle);
    assert!(seen.lock().unwrap().is_empty());

    updater.check_now().await;
    assert_eq!(updater.state(), UpdateState::Checking);
    assert_eq!(http.calls.load(Ordering::SeqCst), 1);

    // Pressing Check now again while already promoted does not duplicate Checking or start a second request.
    updater.check_now().await;
    assert_eq!(*seen.lock().unwrap(), [UpdateState::Checking]);
    assert_eq!(http.calls.load(Ordering::SeqCst), 1);

    http.release.notify_one();
    scheduled.await.unwrap();

    let expected = UpdateState::Error {
        message: "GitHub is limiting update checks; try again later.".into(),
    };
    assert_eq!(updater.state(), expected);
    assert_eq!(*seen.lock().unwrap(), [UpdateState::Checking, expected]);
    assert_eq!(http.calls.load(Ordering::SeqCst), 1);
}

#[tokio::test]
async fn a_manual_check_during_a_scheduled_check_shows_available_when_it_succeeds() {
    let dmg = dmg_url("v0.7.1");
    let body = release_json("v0.7.1", false, false, &[("Tjommie.dmg", dmg.as_str())]);
    let http = HeldReleaseHttp::new(vec![Ok(ok_response("etag-1", body))]);
    let updater = Updater::release_check(
        release_config("0.7.0"),
        Arc::clone(&http) as Arc<dyn ReleaseHttp>,
        Handle::current(),
    );
    let seen = Arc::new(Mutex::new(Vec::new()));
    let sink = Arc::clone(&seen);
    let _stop = updater.on_state(move |s| sink.lock().unwrap().push(s.clone()));

    let scheduled = {
        let updater = updater.clone();
        tokio::spawn(async move {
            updater.run_check(CheckKind::Scheduled).await;
        })
    };
    http.entered.notified().await;
    updater.check_now().await;
    assert_eq!(updater.state(), UpdateState::Checking);

    http.release.notify_one();
    scheduled.await.unwrap();

    let expected = UpdateState::Available {
        version: "0.7.1".into(),
        download_url: dmg,
    };
    assert_eq!(updater.state(), expected);
    assert_eq!(*seen.lock().unwrap(), [UpdateState::Checking, expected]);
    assert_eq!(http.calls.load(Ordering::SeqCst), 1);
}

#[tokio::test]
async fn a_dropped_check_future_does_not_block_the_next() {
    let dmg = dmg_url("v0.7.1");
    let body = release_json("v0.7.1", false, false, &[("Tjommie.dmg", dmg.as_str())]);
    let http = HeldReleaseHttp::new(vec![
        Err("cancelled before answering".into()),
        Ok(ok_response("etag-1", body)),
    ]);
    let updater = Updater::release_check(
        release_config("0.7.0"),
        Arc::clone(&http) as Arc<dyn ReleaseHttp>,
        Handle::current(),
    );
    {
        let mut pending = std::pin::pin!(updater.check_now());
        tokio::select! {
            _ = &mut pending => panic!("the first check should be held open"),
            _ = http.entered.notified() => {}
        }
    }
    assert_eq!(http.calls.load(Ordering::SeqCst), 1);
    updater.check_now().await;
    assert_eq!(http.calls.load(Ordering::SeqCst), 2);
    assert_eq!(
        updater.state(),
        UpdateState::Available {
            version: "0.7.1".into(),
            download_url: dmg,
        }
    );
}

fn run_with_timeout(
    name: &'static str,
    body: impl FnOnce(&tokio::runtime::Handle) -> Result<(), String> + Send + 'static,
) {
    let (done_tx, done_rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let rt = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(2)
            .enable_all()
            .build()
            .unwrap();
        let outcome = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| body(rt.handle())));
        let result = match outcome {
            Ok(inner) => inner,
            Err(payload) => {
                let msg = payload
                    .downcast_ref::<&str>()
                    .map(|s| (*s).to_string())
                    .or_else(|| payload.downcast_ref::<String>().cloned())
                    .unwrap_or_else(|| "panic inside test body".to_string());
                Err(msg)
            }
        };
        let ok = result.is_ok();
        let _ = done_tx.send(result);
        if !ok {
            // A deadlocked worker thread keeps Tokio Runtime::drop from returning; forget it on failure so the test
            // fails at once rather than hanging.
            std::mem::forget(rt);
        }
    });
    match done_rx.recv_timeout(Duration::from_secs(5)) {
        Ok(Ok(())) => {}
        Ok(Err(err)) => panic!("{name}: {err}"),
        Err(_) => panic!("{name}: timed out after 5s (deadlock)"),
    }
}

#[test]
fn a_release_listener_can_reenter_the_updater_without_deadlocking() {
    use std::sync::atomic::AtomicBool;
    run_with_timeout(
        "a_release_listener_can_reenter_the_updater_without_deadlocking",
        |handle| {
            let dmg = dmg_url("v0.7.1");
            let body = release_json("v0.7.1", false, false, &[("Tjommie.dmg", dmg.as_str())]);
            let http = MockReleaseHttp::new(vec![
                Ok(ReleaseResponse {
                    status: 429,
                    etag: None,
                    body: String::new(),
                }),
                Ok(ok_response("etag-2", body)),
            ]);
            let updater = Updater::release_check(
                release_config("0.7.0"),
                Arc::clone(&http) as Arc<dyn ReleaseHttp>,
                handle.clone(),
            );
            let checked_on_checking = Arc::new(AtomicBool::new(false));
            let checked_on_error = Arc::new(AtomicBool::new(false));
            let listener_updater = updater.clone();
            let listener_handle = handle.clone();
            let _stop = updater.on_state(move |state| {
                let _ = listener_updater.state();
                match state {
                    UpdateState::Checking if !checked_on_checking.swap(true, Ordering::SeqCst) => {
                        let (tx, rx) = std::sync::mpsc::channel();
                        let u = listener_updater.clone();
                        listener_handle.spawn(async move {
                            u.check_now().await;
                            let _ = tx.send(());
                        });
                        assert!(
                            rx.recv_timeout(Duration::from_secs(2)).is_ok(),
                            "re-entrant check_now during Checking deadlocked"
                        );
                    }
                    UpdateState::Error { .. } if !checked_on_error.swap(true, Ordering::SeqCst) => {
                        let (tx, rx) = std::sync::mpsc::channel();
                        let u = listener_updater.clone();
                        listener_handle.spawn(async move {
                            u.check_now().await;
                            let _ = tx.send(());
                        });
                        assert!(
                            rx.recv_timeout(Duration::from_secs(2)).is_ok(),
                            "re-entrant check_now during Error deadlocked"
                        );
                    }
                    _ => {}
                }
            });

            handle.block_on(updater.check_now());
            assert_eq!(http.urls().len(), 2);
            assert_eq!(
                updater.state(),
                UpdateState::Available {
                    version: "0.7.1".into(),
                    download_url: dmg,
                }
            );
            Ok(())
        },
    );
}

#[test]
fn a_feed_listener_can_reenter_the_updater_without_deadlocking() {
    use std::sync::atomic::AtomicBool;
    run_with_timeout(
        "a_feed_listener_can_reenter_the_updater_without_deadlocking",
        |handle| {
            let http = Arc::new(FakeHttp::default());
            *http.feed.lock().unwrap() = Some(Err("offline".into()));
            let root = tempfile::tempdir().unwrap();
            let updater = Updater::new(
                UpdaterConfig {
                    app_id: APP_ID.into(),
                    current: Version::new(0, 5, 0),
                    feed: Some(feed_url()),
                    download_root: root.path().to_path_buf(),
                },
                UpdaterDeps {
                    http: Arc::clone(&http) as Arc<dyn Http>,
                    inspector: Arc::new(FakeInspector(Ok(APP_ID.into()), None)),
                    launcher: Arc::new(FakeLauncher::default()),
                    quit: Arc::new(|| {}),
                    before_restart: None,
                },
                handle.clone(),
            );
            let checked_on_checking = Arc::new(AtomicBool::new(false));
            let checked_on_error = Arc::new(AtomicBool::new(false));
            let listener_updater = updater.clone();
            let listener_http = Arc::clone(&http);
            let listener_handle = handle.clone();
            let _stop = updater.on_state(move |state| {
                let _ = listener_updater.state();
                match state {
                    UpdateState::Checking if !checked_on_checking.swap(true, Ordering::SeqCst) => {
                        let (tx, rx) = std::sync::mpsc::channel();
                        let u = listener_updater.clone();
                        listener_handle.spawn(async move {
                            u.check().await;
                            let _ = tx.send(());
                        });
                        assert!(
                            rx.recv_timeout(Duration::from_secs(2)).is_ok(),
                            "re-entrant feed check during Checking deadlocked"
                        );
                    }
                    UpdateState::Error { .. } if !checked_on_error.swap(true, Ordering::SeqCst) => {
                        *listener_http.feed.lock().unwrap() =
                            Some(Ok(feed_for("0.5.0", INSTALLER, &installer_bytes())));
                        let (tx, rx) = std::sync::mpsc::channel();
                        let u = listener_updater.clone();
                        listener_handle.spawn(async move {
                            u.check().await;
                            let _ = tx.send(());
                        });
                        assert!(
                            rx.recv_timeout(Duration::from_secs(2)).is_ok(),
                            "re-entrant feed check during Error deadlocked"
                        );
                    }
                    _ => {}
                }
            });

            handle.block_on(updater.check());
            assert_eq!(http.texts.load(Ordering::SeqCst), 2);
            assert_eq!(updater.state(), UpdateState::None);
            Ok(())
        },
    );
}

#[test]
fn a_stale_state_is_never_the_last_one_a_listener_sees() {
    use std::sync::atomic::AtomicBool;
    run_with_timeout(
        "a_stale_state_is_never_the_last_one_a_listener_sees",
        |handle| {
            let http = HeldReleaseHttp::new(vec![Ok(ReleaseResponse {
                status: 429,
                etag: None,
                body: String::new(),
            })]);
            let expected = UpdateState::Error {
                message: "GitHub is limiting update checks; try again later.".into(),
            };
            let updater = Updater::release_check(
                release_config("0.7.0"),
                Arc::clone(&http) as Arc<dyn ReleaseHttp>,
                handle.clone(),
            );
            let seen = Arc::new(Mutex::new(Vec::new()));
            let terminal_signal = Arc::new((Mutex::new(false), std::sync::Condvar::new()));

            let hit_checking = Arc::new(AtomicBool::new(false));
            let release_http = Arc::clone(&http.release);
            let signal_a = Arc::clone(&terminal_signal);
            let _stop_a = updater.on_state(move |state| {
                if matches!(state, UpdateState::Checking)
                    && !hit_checking.swap(true, Ordering::SeqCst)
                {
                    release_http.notify_one();
                    let (lock, cvar) = &*signal_a;
                    let guard = lock.lock().unwrap();
                    let (guard, _) = cvar
                        .wait_timeout_while(guard, Duration::from_secs(2), |ready| !*ready)
                        .unwrap();
                    assert!(
                        *guard,
                        "concurrent release completion blocked while a listener ran"
                    );
                }
            });
            let sink = Arc::clone(&seen);
            let signal_b = Arc::clone(&terminal_signal);
            let _stop_b = updater.on_state(move |state| {
                sink.lock().unwrap().push(state.clone());
                if matches!(state, UpdateState::Error { .. }) {
                    let (lock, cvar) = &*signal_b;
                    *lock.lock().unwrap() = true;
                    cvar.notify_all();
                }
            });

            handle.block_on(async {
                let scheduled = {
                    let updater = updater.clone();
                    handle.spawn(async move {
                        updater.run_check(CheckKind::Scheduled).await;
                    })
                };
                http.entered.notified().await;
                updater.check_now().await;
                scheduled.await.unwrap();
            });

            assert_eq!(updater.state(), expected);
            let seen = seen.lock().unwrap();
            assert_eq!(seen.first(), Some(&expected));
            assert!(seen.contains(&UpdateState::Checking), "{seen:?}");
            assert_eq!(seen.last(), Some(&expected), "{seen:?}");
            Ok(())
        },
    );
}

#[tokio::test]
async fn a_stale_notification_is_dropped_before_notifying() {
    let body = release_json("v0.7.0", false, false, &[]);
    let http = MockReleaseHttp::new(vec![Ok(ok_response("etag-1", body))]);
    let updater = release_updater(http, "0.7.0");
    updater.check_now().await;
    assert_eq!(updater.state(), UpdateState::None);

    let seen = Arc::new(Mutex::new(Vec::new()));
    let sink = Arc::clone(&seen);
    let _stop = updater.on_state(move |state| sink.lock().unwrap().push(state.clone()));
    let listeners = updater
        .core()
        .listeners
        .iter()
        .map(|(_, listener)| Arc::clone(listener))
        .collect();
    updater.notify_release(0, UpdateState::Checking, listeners);
    assert!(seen.lock().unwrap().is_empty());
}
