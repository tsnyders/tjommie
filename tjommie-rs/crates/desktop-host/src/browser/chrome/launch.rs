//! Starting the bot's Chrome (plan B4, SP7 §1 and §5), which is Tjommie's own copy (`own`). Each bot gets its own `--user-data-dir`
//! under `<data root>/browser-profiles/<profile hash>`: branded Chrome 136+ refuses remote debugging on the default
//! profile, and the user's own profile is never touched. The folder is named by the same 64-hex hash as the Windows
//! profiles (`policy::profile_name`), so a bot id never chooses a path.
//!
//! Lifetime: Chrome runs in its own process group with the pipe on fds 3 and 4. [`Chrome`] closes it on drop:
//! `Browser.close`, up to 5 s for it to exit, then `SIGKILL` to the whole group. If the app dies first, Chrome sees the
//! pipe close and exits by itself; a Chrome left over from a crash is killed at the next start (`SingletonLock`).

use std::ffi::OsString;
use std::fs::File;
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};
use std::os::unix::ffi::OsStringExt;
use std::os::unix::fs::DirBuilderExt;
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Stdio};
use std::sync::mpsc::Receiver;
use std::sync::{Mutex, MutexGuard, OnceLock, PoisonError};
use std::time::{Duration, Instant};

use serde::Deserialize;
use serde_json::{Value, json};

use super::pipe::{Pipe, PipeEvent};
use crate::browser::cdp::CdpError;
use crate::browser::policy;

/// The folder under the data root that holds one Chrome profile per bot.
pub const PROFILES_FOLDER: &str = "browser-profiles";

/// The kinds of address a bot's Chrome loads (see [`write_preferences`]); the `chrome` ones are its own pages and PDF viewer.
const ALLOWED_ADDRESSES: [&str; 11] = [
    "http:*",
    "https:*",
    "about:*",
    "blob:*",
    "data:*",
    "file:*",
    "filesystem:*",
    "javascript:*",
    "chrome:*",
    "chrome-extension:*",
    "chrome-untrusted:*",
];

/// How long a closing Chrome gets before its process group is killed.
pub const CLOSE_GRACE: Duration = Duration::from_secs(5);

/// How long a new Chrome gets to answer its first command.
pub const START_TIMEOUT: Duration = Duration::from_secs(20);

#[derive(Debug)]
pub enum LaunchError {
    /// The bot's profile folder could not be named or made.
    Profile(String),
    /// Chrome could not be started.
    Spawn(std::io::Error),
    /// Chrome started but did not answer on the pipe (a `RemoteDebuggingAllowed` policy, for one).
    NotReady(CdpError),
}

impl std::fmt::Display for LaunchError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Profile(message) => write!(f, "Chrome profile: {message}"),
            Self::Spawn(error) => write!(f, "Chrome could not start: {error}"),
            Self::NotReady(error) => write!(f, "Chrome did not answer: {error}"),
        }
    }
}

impl std::error::Error for LaunchError {}

/// The bot's profile folder. It is not made here.
pub fn profile_dir(data_root: &Path, bot_id: &str) -> Result<PathBuf, LaunchError> {
    let name =
        policy::profile_name(bot_id).map_err(|error| LaunchError::Profile(error.to_string()))?;
    Ok(data_root.join(PROFILES_FOLDER).join(name))
}

/// Makes the profile folder (owner only) and refuses one that is a link or not a folder.
fn make_profile(profile: &Path) -> Result<(), LaunchError> {
    std::fs::DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(profile)
        .map_err(|error| LaunchError::Profile(error.to_string()))?;
    let meta = std::fs::symlink_metadata(profile)
        .map_err(|error| LaunchError::Profile(error.to_string()))?;
    if meta.is_dir() && !meta.file_type().is_symlink() {
        Ok(())
    } else {
        Err(LaunchError::Profile(
            "the profile must be a physical folder".into(),
        ))
    }
}

/// Writes the profile's safety settings into Chrome's own preferences, before every start (Chrome is not running then).
/// The rest of the file stays; one that is not a JSON object is started afresh, as Chrome itself would.
///
/// - Only the browser's own kinds of address load. Chrome hands a `mailto:` link to the Mac's mail app without asking, and
///   for any other app's link it puts up a question that nobody can see here, and which holds the page.
/// - Screen capture is refused, instead of waiting on a picker nobody can see.
/// - Chrome itself never signs in: a Google sign-in in the window of [`open_window`] stays with the page, so the
///   person's own Chrome data never syncs into the bot's profile.
fn write_preferences(profile: &Path) -> std::io::Result<()> {
    type Fields = serde_json::Map<String, Value>;
    let folder = profile.join("Default");
    std::fs::DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(&folder)?;
    let file = folder.join("Preferences");
    let mut preferences: Fields = match std::fs::read(&file) {
        Ok(bytes) => serde_json::from_slice(&bytes).unwrap_or_default(),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Fields::new(),
        Err(error) => return Err(error),
    };
    for (group, name, value) in [
        ("policy", "url_blocklist", json!(["*"])),
        ("policy", "url_allowlist", json!(ALLOWED_ADDRESSES)),
        ("hardware", "screen_capture_enabled", json!(false)),
        ("signin", "allowed_on_next_startup", json!(false)),
    ] {
        let group = preferences.entry(group).or_insert_with(|| json!({}));
        if !group.is_object() {
            *group = json!({});
        }
        if let Value::Object(fields) = group {
            fields.insert(name.to_owned(), value);
        }
    }
    // Written beside it and moved into place, so a crash never leaves half a file.
    let new = folder.join("Preferences.tjommie");
    std::fs::write(&new, serde_json::to_vec(&preferences)?)?;
    std::fs::rename(&new, &file)
}

/// How the panel gets frames in device pixels on a Retina screen (B9), from `TJOMMIE_CHROME_SCALE_MODE`, read once:
/// - `flag` (the default): Chrome starts with `--force-device-scale-factor=<the main screen's scale>` and the panel's
///   viewport override keeps that scale (`deviceScaleFactor` 0). Headless Chrome's screencast sent CSS-pixel frames
///   whatever `Emulation.setDeviceMetricsOverride` emulated (a Retina run: 536x662 px for a 536x662 page at scale 2),
///   so the scale must be Chrome's own.
/// - `emulation`: no flag; the override emulates the screen's scale and also asks for that `scale` of the view image.
/// - `shot`: no flag; the override emulates the screen's scale and the panel shows `Page.captureScreenshot` pictures
///   (device pixels), one taken after each screencast frame, the screencast serving only as the sign of a change.
///
/// Any other value is `flag`. Remote controllers keep the screencast and its own smaller limits in every mode.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ScaleMode {
    Flag,
    Emulation,
    Shot,
}

impl ScaleMode {
    pub fn parse(value: Option<&str>) -> Self {
        match value.map(str::trim) {
            Some("emulation") => Self::Emulation,
            Some("shot") => Self::Shot,
            _ => Self::Flag,
        }
    }
}

/// This run's [`ScaleMode`] and the main screen's scale, logged once.
pub fn scale_mode() -> (ScaleMode, f64) {
    static MODE: OnceLock<(ScaleMode, f64)> = OnceLock::new();
    *MODE.get_or_init(|| {
        let value = std::env::var("TJOMMIE_CHROME_SCALE_MODE").ok();
        let mode = ScaleMode::parse(value.as_deref());
        let scale = screen_scale();
        log::info!(
            "chrome scale mode: {mode:?} (TJOMMIE_CHROME_SCALE_MODE={value:?}), main screen scale {scale}"
        );
        (mode, scale)
    })
}

/// The main screen's backing scale: its mode's pixel width over its point width. CoreGraphics, so any thread may ask
/// (Chrome starts off the main thread).
fn screen_scale() -> f64 {
    use objc2_core_graphics::{CGDisplayCopyDisplayMode, CGDisplayMode, CGMainDisplayID};
    let mode = CGDisplayCopyDisplayMode(CGMainDisplayID());
    device_scale(
        CGDisplayMode::pixel_width(mode.as_deref()),
        CGDisplayMode::width(mode.as_deref()),
    )
}

/// `pixels` over `points`, between 1 and 4; 2 (a Retina screen) when either is unknown.
fn device_scale(pixels: usize, points: usize) -> f64 {
    if pixels == 0 || points == 0 {
        return 2.0;
    }
    (pixels as f64 / points as f64).clamp(1.0, 4.0)
}

/// Chrome's arguments (SP7 §1, B9). New headless (`--headless=new`, the full browser without its windows): on macOS
/// Chrome then makes itself a background application, so it shows no window, Dock icon, menu bar or Cmd+Tab entry
/// and never takes focus (Chromium `chrome/browser/headless/headless_mode_platform_mac.mm`); the page reaches the
/// panel and the phone as screencast frames. Headless changes nothing a page sees but the User-Agent's product
/// (`HeadlessChrome`, `user_agent_utils.cc`), so `user_agent` ([`user_agent`]) puts back the one a person's Chrome
/// sends. The features turned off are the Windows WebView2 set (`flags.rs`) without Edge's own; nothing weakens
/// site isolation. `scale`, if any, is the device scale Chrome renders at ([`ScaleMode::Flag`]).
pub fn arguments(profile: &Path, user_agent: Option<&str>, scale: Option<f64>) -> Vec<OsString> {
    let mut user_data = OsString::from("--user-data-dir=");
    user_data.push(profile);
    let mut arguments = vec![user_data];
    arguments.extend(
        [
            "--headless=new",
            "--remote-debugging-pipe",
            "--no-first-run",
            "--no-default-browser-check",
            "--disable-background-timer-throttling",
            "--disable-backgrounding-occluded-windows",
            "--disable-renderer-backgrounding",
            "--disable-features=Translate,MediaRouter,OptimizationHints",
            "--window-size=1280,800",
        ]
        .map(OsString::from),
    );
    if let Some(user_agent) = user_agent {
        arguments.push(format!("--user-agent={user_agent}").into());
    }
    if let Some(scale) = scale {
        arguments.push(format!("--force-device-scale-factor={scale}").into());
    }
    arguments.push("about:blank".into());
    arguments
}

/// The scale Chrome starts at: the main screen's in [`ScaleMode::Flag`], else Chrome's own.
fn flag_scale() -> Option<f64> {
    match scale_mode() {
        (ScaleMode::Flag, scale) => Some(scale),
        _ => None,
    }
}

/// The User-Agent a person's Chrome of this version sends on a Mac (the reduced form: major version only, and macOS
/// frozen at 10_15_7 whatever the Mac runs), from the app's `Info.plist`. `None` if the version can't be read.
pub fn user_agent(chrome: &Path) -> Option<String> {
    let plist = chrome.parent()?.parent()?.join("Info.plist");
    let major = bundle_major(&std::fs::read_to_string(plist).ok()?)?;
    Some(reduced_user_agent(major))
}

/// The major version in an XML `Info.plist`'s `CFBundleShortVersionString`.
fn bundle_major(plist: &str) -> Option<u32> {
    let (_, after) = plist.split_once("<key>CFBundleShortVersionString</key>")?;
    let (_, value) = after.split_once("<string>")?;
    let (version, _) = value.split_once("</string>")?;
    version.trim().split('.').next()?.parse().ok()
}

fn reduced_user_agent(major: u32) -> String {
    format!(
        "Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/{major}.0.0.0 Safari/537.36"
    )
}

/// The pid in a `SingletonLock` link's target, `<host>-<pid>`.
pub fn lock_pid(target: &Path) -> Option<libc::pid_t> {
    let (_, pid) = target.to_str()?.rsplit_once('-')?;
    pid.parse().ok().filter(|pid| *pid > 0)
}

/// The raw argument block of a process (`KERN_PROCARGS2`), or `None` when it is gone or not ours to read.
fn process_arguments(pid: libc::pid_t) -> Option<Vec<u8>> {
    let mut max: libc::c_int = 0;
    let mut size = std::mem::size_of::<libc::c_int>();
    let mut mib = [libc::CTL_KERN, libc::KERN_ARGMAX];
    // SAFETY: `mib` names a 2-level int, `max` is an int of `size` bytes.
    let done = unsafe {
        libc::sysctl(
            mib.as_mut_ptr(),
            2,
            (&raw mut max).cast(),
            &mut size,
            std::ptr::null_mut(),
            0,
        )
    };
    let max = usize::try_from(max).ok().filter(|_| done == 0)?;
    let mut buffer = vec![0_u8; max];
    let mut size = buffer.len();
    let mut mib = [libc::CTL_KERN, libc::KERN_PROCARGS2, pid];
    // SAFETY: `buffer` has `size` writable bytes; the kernel writes at most that many and updates `size`.
    let done = unsafe {
        libc::sysctl(
            mib.as_mut_ptr(),
            3,
            buffer.as_mut_ptr().cast(),
            &mut size,
            std::ptr::null_mut(),
            0,
        )
    };
    if done != 0 {
        return None;
    }
    buffer.truncate(size);
    Some(buffer)
}

/// Whether `pid` is a Chrome started with exactly this profile: the user's own Chrome, which may have taken over a
/// stale lock's pid, is never killed.
fn is_our_chrome(pid: libc::pid_t, profile: &Path) -> bool {
    let Some(arguments) = process_arguments(pid) else {
        return false;
    };
    let mut wanted = OsString::from("--user-data-dir=").into_vec();
    wanted.extend_from_slice(profile.as_os_str().as_encoded_bytes());
    wanted.push(0);
    arguments
        .windows(wanted.len())
        .any(|window| window == wanted.as_slice())
}

/// The Chrome that runs on this profile now.
fn chrome_on(profile: &Path) -> Option<libc::pid_t> {
    let target = std::fs::read_link(profile.join("SingletonLock")).ok()?;
    lock_pid(&target).filter(|pid| is_our_chrome(*pid, profile))
}

/// Signals the Chrome [`chrome_on`] found, and waits up to `grace` for its end. One that has ended but that nobody has
/// collected yet keeps its pid, not its arguments.
fn end(pid: libc::pid_t, profile: &Path, signal: libc::c_int, grace: Duration) {
    // SAFETY: plain signal to a pid `chrome_on` checked.
    unsafe {
        libc::kill(pid, signal);
    }
    let deadline = Instant::now() + grace;
    while is_our_chrome(pid, profile) && Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(50));
    }
}

/// The options of the ordinary window a person signs in with: none that controls Chrome, which is what Google refuses.
/// Web addresses only, since pages chose them: never an option.
pub fn window_arguments(profile: &Path, urls: &[String]) -> Vec<OsString> {
    let mut user_data = OsString::from("--user-data-dir=");
    user_data.push(profile);
    let web = |url: &&String| url.starts_with("https://") || url.starts_with("http://");
    [
        user_data,
        "--no-first-run".into(),
        "--no-default-browser-check".into(),
    ]
    .into_iter()
    .chain(urls.iter().filter(web).map(OsString::from))
    .collect()
}

/// Opens the bot's profile (its browser must be closed) in an ordinary Chrome window that nothing controls. The child ends
/// when that Chrome quits.
pub fn open_window(
    chrome: &Path,
    data_root: &Path,
    bot_id: &str,
    urls: &[String],
) -> Result<Child, LaunchError> {
    let profile = profile_dir(data_root, bot_id)?;
    make_profile(&profile)?;
    end_window(&profile);
    write_preferences(&profile).map_err(|error| LaunchError::Profile(error.to_string()))?;
    // `chrome` is `<name>.app/Contents/MacOS/<name>`. macOS opens the app, so its window comes to the front.
    let app = chrome.ancestors().nth(3).unwrap_or(chrome);
    let mut opener = crate::spawn::command("/usr/bin/open")
        .args(["-n", "-W", "-a"])
        .arg(app)
        .arg("--args")
        .args(window_arguments(&profile, urls))
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .map_err(LaunchError::Spawn)?;
    await_window(&mut opener, &profile);
    Ok(opener)
}

/// Waits until the Chrome that `opener` opens has the profile: [`end_window`] finds it only then.
fn await_window(opener: &mut Child, profile: &Path) {
    let deadline = Instant::now() + START_TIMEOUT;
    while chrome_on(profile).is_none()
        && matches!(opener.try_wait(), Ok(None))
        && Instant::now() < deadline
    {
        std::thread::sleep(Duration::from_millis(50));
    }
}

/// Quits the Chrome on this profile, such as the one of [`open_window`] or one an earlier run left (SP7 §5), and waits
/// until it is gone. One that does not quit is killed.
pub fn end_window(profile: &Path) {
    let Some(pid) = chrome_on(profile) else {
        return;
    };
    end(pid, profile, libc::SIGTERM, CLOSE_GRACE);
    if is_our_chrome(pid, profile) {
        log::warn!("killing a Chrome that does not quit (pid {pid})");
        end(pid, profile, libc::SIGKILL, Duration::from_secs(2));
    }
}

/// A pipe both ends of which close on exec, so no other child inherits them.
fn cloexec_pipe() -> std::io::Result<(OwnedFd, OwnedFd)> {
    let mut fds: [libc::c_int; 2] = [-1, -1];
    // SAFETY: `fds` has room for the two descriptors `pipe` writes.
    if unsafe { libc::pipe(fds.as_mut_ptr()) } != 0 {
        return Err(std::io::Error::last_os_error());
    }
    let [read, write] = fds;
    // SAFETY: `pipe` just opened both and nothing else owns them.
    let (read, write) = unsafe { (OwnedFd::from_raw_fd(read), OwnedFd::from_raw_fd(write)) };
    for fd in [&read, &write] {
        // SAFETY: an open descriptor we own.
        if unsafe { libc::fcntl(fd.as_raw_fd(), libc::F_SETFD, libc::FD_CLOEXEC) } != 0 {
            return Err(std::io::Error::last_os_error());
        }
    }
    Ok((read, write))
}

#[derive(Deserialize)]
struct Version {
    product: String,
}

/// One bot's running Chrome and its pipe. Dropping it closes Chrome (module docs).
pub struct Chrome {
    /// `None` once Chrome is closed.
    child: Mutex<Option<Child>>,
    pipe: Pipe,
    /// `Browser.getVersion`'s product, e.g. `HeadlessChrome/140.0.7339.80`.
    pub product: String,
}

impl Chrome {
    pub fn pipe(&self) -> &Pipe {
        &self.pipe
    }

    fn child(&self) -> MutexGuard<'_, Option<Child>> {
        self.child.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// The main process id of a Chrome that is not closed, which is also its process group.
    pub fn pid(&self) -> Option<u32> {
        self.child().as_ref().map(Child::id)
    }

    /// Closes Chrome now, as dropping it does, also while others hold it: a call of theirs that still waits fails.
    pub fn close(&self) {
        let Some(mut child) = self.child().take() else {
            return;
        };
        if matches!(child.try_wait(), Ok(None)) {
            // Chrome may exit before it replies; the pipe then fails the call, which is fine.
            let _ =
                self.pipe
                    .call_within("Browser.close", &serde_json::json!({}), None, CLOSE_GRACE);
            let deadline = Instant::now() + CLOSE_GRACE;
            while matches!(child.try_wait(), Ok(None)) && Instant::now() < deadline {
                std::thread::sleep(Duration::from_millis(50));
            }
        }
        // Helpers left in the group (or a main process that did not exit) go too.
        if let Ok(group) = libc::pid_t::try_from(child.id()) {
            // SAFETY: plain signal to the group Chrome was started as the leader of.
            unsafe {
                libc::killpg(group, libc::SIGKILL);
            }
        }
        let _ = child.wait();
    }
}

impl Drop for Chrome {
    fn drop(&mut self) {
        self.close();
    }
}

/// Starts the bot's Chrome: makes its profile, ends a Chrome still on it, starts `chrome` with the pipe on fds 3
/// and 4, and waits for `Browser.getVersion` to answer. Returns Chrome and the pipe's events.
pub fn launch(
    chrome: &Path,
    data_root: &Path,
    bot_id: &str,
) -> Result<(Chrome, Receiver<PipeEvent>), LaunchError> {
    let profile = profile_dir(data_root, bot_id)?;
    make_profile(&profile)?;
    end_window(&profile);
    write_preferences(&profile).map_err(|error| LaunchError::Profile(error.to_string()))?;

    let (chrome_reads, to_chrome) = cloexec_pipe().map_err(LaunchError::Spawn)?;
    let (from_chrome, chrome_writes) = cloexec_pipe().map_err(LaunchError::Spawn)?;
    let reads = chrome_reads.as_raw_fd();
    let writes = chrome_writes.as_raw_fd();
    let mut command = crate::spawn::command(chrome);
    command
        .args(arguments(
            &profile,
            user_agent(chrome).as_deref(),
            flag_scale(),
        ))
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .process_group(0);
    // SAFETY: only async-signal-safe calls (`fcntl`, `dup2`) between fork and exec. The ends are first copied above
    // fd 4 so that placing one on 3 or 4 never overwrites the other; `dup2` clears close-on-exec on 3 and 4 only.
    unsafe {
        command.pre_exec(move || {
            let reads = libc::fcntl(reads, libc::F_DUPFD_CLOEXEC, 5);
            let writes = libc::fcntl(writes, libc::F_DUPFD_CLOEXEC, 5);
            if reads < 0 || writes < 0 || libc::dup2(reads, 3) < 0 || libc::dup2(writes, 4) < 0 {
                return Err(std::io::Error::last_os_error());
            }
            Ok(())
        });
    }
    let child = command.spawn().map_err(LaunchError::Spawn)?;
    // Chrome has its copies now; ours must close, or Chrome's exit would never reach the reader as EOF.
    drop(chrome_reads);
    drop(chrome_writes);

    let started = Pipe::start(File::from(to_chrome), File::from(from_chrome));
    let (pipe, events) = match started {
        Ok(started) => started,
        Err(error) => {
            kill_group(child);
            return Err(LaunchError::Spawn(error));
        }
    };
    let mut chrome = Chrome {
        child: Mutex::new(Some(child)),
        pipe,
        product: String::new(),
    };
    let version = chrome
        .pipe
        .call_within(
            "Browser.getVersion",
            &serde_json::json!({}),
            None,
            START_TIMEOUT,
        )
        .and_then(|reply| {
            serde_json::from_value::<Version>(reply)
                .map_err(|error| CdpError::Shape(format!("Browser.getVersion: {error}")))
        });
    match version {
        Ok(version) => {
            chrome.product = version.product;
            Ok((chrome, events))
        }
        // Dropping `chrome` closes and kills it.
        Err(error) => Err(LaunchError::NotReady(error)),
    }
}

fn kill_group(mut child: Child) {
    if let Ok(group) = libc::pid_t::try_from(child.id()) {
        // SAFETY: plain signal to the group the child leads.
        unsafe {
            libc::killpg(group, libc::SIGKILL);
        }
    }
    let _ = child.wait();
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::browser::chrome::own;

    #[test]
    fn a_profile_is_named_by_the_bot_hash_never_by_the_id() {
        let root = Path::new("/data");
        assert_eq!(
            profile_dir(root, "abc").unwrap(),
            root.join("browser-profiles")
                .join("ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad")
        );
        let escaped = profile_dir(root, "../../outside").unwrap();
        assert_eq!(
            escaped.parent(),
            Some(root.join("browser-profiles").as_path())
        );
        assert!(profile_dir(root, "").is_err());
    }

    #[test]
    fn makes_the_profile_owner_only_and_refuses_a_link() {
        use std::os::unix::fs::PermissionsExt;
        let root = tempfile::tempdir().unwrap();
        let profile = root.path().join("browser-profiles").join("p");
        make_profile(&profile).unwrap();
        let mode = std::fs::metadata(&profile).unwrap().permissions().mode();
        assert_eq!(mode & 0o777, 0o700);

        let elsewhere = tempfile::tempdir().unwrap();
        let link = root.path().join("browser-profiles").join("q");
        std::os::unix::fs::symlink(elsewhere.path(), &link).unwrap();
        assert!(make_profile(&link).is_err());
    }

    #[test]
    fn the_preferences_keep_pages_from_other_apps_and_the_screen_and_the_rest_stays() {
        let profile = tempfile::tempdir().unwrap();
        let file = profile.path().join("Default").join("Preferences");
        let read = || serde_json::from_slice::<Value>(&std::fs::read(&file).unwrap()).unwrap();
        write_preferences(profile.path()).unwrap();
        let fresh = read();
        assert_eq!(fresh["policy"]["url_blocklist"], json!(["*"]));
        assert_eq!(fresh["policy"]["url_allowlist"], json!(ALLOWED_ADDRESSES));
        assert_eq!(fresh["hardware"]["screen_capture_enabled"], json!(false));
        assert_eq!(fresh["signin"]["allowed_on_next_startup"], json!(false));

        std::fs::write(
            &file,
            r#"{"intl":{"a":1},"hardware":{"b":2,"screen_capture_enabled":true},"policy":7}"#,
        )
        .unwrap();
        write_preferences(profile.path()).unwrap();
        let kept = read();
        assert_eq!(kept["intl"], json!({ "a": 1 }));
        assert_eq!(
            kept["hardware"],
            json!({ "b": 2, "screen_capture_enabled": false })
        );
        assert_eq!(kept["policy"], fresh["policy"]);

        std::fs::write(&file, "half a fi").unwrap();
        write_preferences(profile.path()).unwrap();
        assert_eq!(read(), fresh);
    }

    /// A program with a Chrome's arguments that runs `script` in the profile's folder.
    fn stand_in(profile: &Path, script: &str) -> Child {
        let mut user_data = OsString::from("--user-data-dir=");
        user_data.push(profile);
        crate::spawn::command("/bin/bash")
            .args(["-c", script, "chrome"])
            .arg(user_data)
            .current_dir(profile)
            .stdin(Stdio::piped())
            .spawn()
            .unwrap()
    }

    #[test]
    fn a_window_is_up_before_it_can_be_ended() {
        let root = tempfile::tempdir().unwrap();
        let profile = root.path();
        let mut window = stand_in(
            profile,
            r#"sleep 0.3; ln -s "host-$$" SingletonLock; read -r _; exit"#,
        );
        await_window(&mut window, profile);
        let up = chrome_on(profile);
        window.kill().unwrap();
        window.wait().unwrap();
        assert_eq!(up, libc::pid_t::try_from(window.id()).ok());

        let asked = Instant::now();
        await_window(&mut stand_in(profile, "exit 1"), profile);
        assert!(asked.elapsed() < START_TIMEOUT / 2, "it waited for nothing");
    }

    #[test]
    fn a_start_lets_the_browser_still_on_the_profile_save_and_does_not_wait_for_it_once_gone() {
        let root = tempfile::tempdir().unwrap();
        let profile = profile_dir(root.path(), "b").unwrap();
        make_profile(&profile).unwrap();
        let mut before = stand_in(
            &profile,
            r#"trap 'echo > saved; exit' TERM; ln -s "host-$$" SingletonLock; while :; do sleep 0.05; done"#,
        );
        await_window(&mut before, &profile);
        let asked = Instant::now();
        assert!(launch(Path::new("/usr/bin/false"), root.path(), "b").is_err());
        let took = asked.elapsed();
        before.kill().unwrap();
        before.wait().unwrap();
        assert!(profile.join("saved").exists(), "it was killed at once");
        // Nobody has collected it: an ended process like that still has its pid.
        assert!(took < CLOSE_GRACE / 2, "it waited {took:?}");
    }

    #[test]
    fn a_browser_that_gives_up_the_profile_but_does_not_quit_is_killed() {
        let root = tempfile::tempdir().unwrap();
        let mut stuck = stand_in(
            root.path(),
            r#"trap 'rm SingletonLock' TERM; ln -s "host-$$" SingletonLock; while :; do sleep 0.05; done"#,
        );
        await_window(&mut stuck, root.path());
        end_window(root.path());
        let runs = is_our_chrome(stuck.id() as libc::pid_t, root.path());
        stuck.kill().unwrap();
        stuck.wait().unwrap();
        assert!(!runs);
    }

    // Google refuses a Chrome with any option that controls it.
    #[test]
    fn a_sign_in_window_is_an_ordinary_chrome_at_web_addresses_only() {
        let urls = [
            "https://a.test/?q=1",
            "--remote-debugging-port=1",
            "file:///etc/hosts",
            "http://b.test/",
        ];
        let arguments = window_arguments(Path::new("/p/r"), &urls.map(String::from));
        let arguments: Vec<&str> = arguments.iter().map(|a| a.to_str().unwrap()).collect();
        assert_eq!(
            arguments,
            [
                "--user-data-dir=/p/r",
                "--no-first-run",
                "--no-default-browser-check",
                "https://a.test/?q=1",
                "http://b.test/",
            ]
        );
    }

    #[test]
    fn arguments_are_headless_with_a_persons_user_agent() {
        let ua = reduced_user_agent(143);
        let arguments = arguments(Path::new("/p/r"), Some(&ua), None);
        let arguments: Vec<&str> = arguments.iter().map(|a| a.to_str().unwrap()).collect();
        assert_eq!(
            arguments,
            [
                "--user-data-dir=/p/r",
                "--headless=new",
                "--remote-debugging-pipe",
                "--no-first-run",
                "--no-default-browser-check",
                "--disable-background-timer-throttling",
                "--disable-backgrounding-occluded-windows",
                "--disable-renderer-backgrounding",
                "--disable-features=Translate,MediaRouter,OptimizationHints",
                "--window-size=1280,800",
                "--user-agent=Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/143.0.0.0 Safari/537.36",
                "about:blank",
            ]
        );
        let without = super::arguments(Path::new("/p/r"), None, None);
        assert_eq!(without.len(), arguments.len() - 1);
        for weakening in [
            "--disable-site-isolation-trials",
            "IsolateOrigins",
            "site-per-process",
            "--single-process",
            "--disable-gpu",
        ] {
            assert!(
                arguments.iter().all(|a| !a.contains(weakening)),
                "{weakening}"
            );
        }
    }

    #[test]
    fn the_flag_mode_starts_chrome_at_the_screens_scale() {
        assert_eq!(ScaleMode::parse(None), ScaleMode::Flag);
        assert_eq!(ScaleMode::parse(Some("flag")), ScaleMode::Flag);
        assert_eq!(ScaleMode::parse(Some(" emulation ")), ScaleMode::Emulation);
        assert_eq!(ScaleMode::parse(Some("shot")), ScaleMode::Shot);
        assert_eq!(ScaleMode::parse(Some("Shot!")), ScaleMode::Flag);

        assert_eq!(device_scale(3024, 1512), 2.0);
        assert_eq!(device_scale(1920, 1920), 1.0);
        assert_eq!(device_scale(0, 1512), 2.0);
        assert_eq!(device_scale(100_000, 10), 4.0);

        let flagged = arguments(Path::new("/p/r"), None, Some(2.0));
        let flagged: Vec<&str> = flagged.iter().map(|a| a.to_str().unwrap()).collect();
        assert_eq!(
            flagged.get(flagged.len() - 2),
            Some(&"--force-device-scale-factor=2")
        );
        assert_eq!(flagged.last(), Some(&"about:blank"));
        let plain = arguments(Path::new("/p/r"), None, None);
        assert!(
            plain
                .iter()
                .all(|a| !a.to_string_lossy().contains("device-scale"))
        );
    }

    #[test]
    fn reads_the_major_version_from_the_bundle() {
        let plist = "<dict>\n\t<key>CFBundleName</key>\n\t<string>Chrome</string>\n\t<key>CFBundleShortVersionString</key>\n\t<string>143.0.7499.40</string>\n</dict>";
        assert_eq!(bundle_major(plist), Some(143));
        assert_eq!(bundle_major("<dict></dict>"), None);
        assert!(user_agent(Path::new("/nowhere/MacOS/Google Chrome")).is_none());
    }

    #[test]
    fn reads_the_pid_from_a_singleton_lock() {
        assert_eq!(lock_pid(Path::new("my-mac.local-4242")), Some(4242));
        assert_eq!(lock_pid(Path::new("host-0")), None);
        assert_eq!(lock_pid(Path::new("host-x")), None);
        assert_eq!(lock_pid(Path::new("nodash")), None);
    }

    #[test]
    fn our_own_process_is_not_a_chrome_on_this_profile() {
        let me = libc::pid_t::try_from(std::process::id()).unwrap();
        assert!(process_arguments(me).is_some());
        assert!(!is_our_chrome(me, Path::new("/no/such/profile")));
    }

    /// Runs only on the macOS runner, because it downloads the browser: Google signed it, the pipe works end to end with
    /// a flattened page session, and closing leaves no Chrome process within 3 s (plan B4 acceptance).
    #[test]
    fn real_chrome_answers_and_leaves_nothing_behind() {
        if std::env::var_os("CI").is_none() {
            eprintln!("not on the runner; skipped");
            return;
        }
        // What macOS's tools say goes to the log, so a failure on the runner needs one.
        struct Said;
        impl log::Log for Said {
            fn enabled(&self, _: &log::Metadata) -> bool {
                true
            }
            fn log(&self, record: &log::Record) {
                eprintln!("{}", record.args());
            }
            fn flush(&self) {}
        }
        log::set_logger(&Said).unwrap();
        log::set_max_level(log::LevelFilter::Warn);
        let root = tempfile::tempdir().unwrap();
        own::install(root.path()).unwrap();
        let chrome = own::executable(root.path());
        let (chrome, _events) = launch(&chrome, root.path(), "b4-test-bot").unwrap();
        assert!(chrome.product.contains("Chrome/"), "{}", chrome.product);

        let pipe = chrome.pipe();
        let target = pipe
            .call(
                "Target.createTarget",
                &serde_json::json!({ "url": "about:blank" }),
                None,
            )
            .unwrap();
        let target = target["targetId"].as_str().unwrap();
        let session = pipe.attach(target).unwrap();
        let sum = pipe
            .call(
                "Runtime.evaluate",
                &serde_json::json!({ "expression": "1 + 1", "returnByValue": true }),
                Some(&session),
            )
            .unwrap();
        assert_eq!(sum["result"]["value"], 2);
        // Headless, yet the page sees a person's Chrome.
        let agent = pipe
            .call(
                "Runtime.evaluate",
                &serde_json::json!({ "expression": "navigator.userAgent", "returnByValue": true }),
                Some(&session),
            )
            .unwrap();
        let agent = agent["result"]["value"].as_str().unwrap();
        assert!(
            agent.contains(" Chrome/") && !agent.contains("Headless"),
            "{agent}"
        );

        let group = libc::pid_t::try_from(chrome.pid().unwrap()).unwrap();
        let closed_at = Instant::now();
        chrome.close();
        assert!(closed_at.elapsed() < Duration::from_secs(6));
        let deadline = Instant::now() + Duration::from_secs(3);
        // SAFETY: signal 0 to the group only checks whether any member is left.
        while unsafe { libc::killpg(group, 0) } == 0 && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(50));
        }
        assert_ne!(
            unsafe { libc::killpg(group, 0) },
            0,
            "a Chrome process is left"
        );
    }
}
