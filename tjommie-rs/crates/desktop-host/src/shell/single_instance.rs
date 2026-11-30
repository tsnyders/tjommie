//! One app per Windows session (Electron's single-instance lock and its `second-instance` → `showWindow`). The first
//! launch holds the named mutex `Local\<appId>`. A later launch sets the named event `Local\<appId>.show`, which the
//! first launch waits on to show its window, and exits. An event rather than a registered window message: GPUI owns
//! the window procedure and has no hook for one.
//!
//! On macOS (plan M1.3) the first launch holds an exclusive `flock` on `<dir>/<id hash>.lock` and listens on the Unix
//! socket `<dir>/<id hash>.sock`; a later launch finds the lock taken, connects to the socket (the connection itself is the
//! "show" signal) and exits. `<dir>` is `<temp>/tjommie-<uid>`: made `0700`, and (checked through an open handle) refused unless it is a real folder of
//! this user's that no one else can open, so another account can neither take the lock nor reach the socket even when
//! the temp folder is a shared `/tmp`; the lock file and the socket are `0600` too. One app per user, as `Local\` is one
//! per Windows session. A socket path may be only 103 bytes (`sun_path` is 104, its NUL included), so the id is hashed,
//! and a temp folder too long for that gives way to `/tmp`.

#[cfg(windows)]
use windows::Win32::Foundation::{
    CloseHandle, ERROR_ALREADY_EXISTS, GetLastError, HANDLE, WAIT_OBJECT_0,
};
#[cfg(windows)]
use windows::Win32::System::Threading::{
    CreateEventW, CreateMutexW, INFINITE, SetEvent, WaitForSingleObject,
};
#[cfg(windows)]
use windows::core::HSTRING;

pub enum Launch {
    /// The first launch: it holds the lock as long as its `Instance` lives.
    First(Instance),
    /// Another launch holds the lock and has been asked to show its window. Exit.
    Second,
}

#[cfg(windows)]
pub struct Instance {
    _lock: Handle,
    show: Handle,
}

/// The held lock file and the socket a later launch connects to.
#[cfg(unix)]
pub struct Instance {
    _lock: std::fs::File,
    show: std::os::unix::net::UnixListener,
}

/// A kernel handle, closed on drop. Kernel handles may be used from any thread.
#[cfg(windows)]
struct Handle(HANDLE);

// SAFETY: a kernel object handle is not tied to the thread that opened it.
#[cfg(windows)]
unsafe impl Send for Handle {}

#[cfg(windows)]
impl Drop for Handle {
    fn drop(&mut self) {
        // SAFETY: the handle came from a successful Create* call and is closed only here.
        unsafe {
            let _ = CloseHandle(self.0);
        }
    }
}

#[cfg(windows)]
pub fn acquire(app_id: &str) -> windows::core::Result<Launch> {
    // SAFETY: plain Win32 calls with owned names; every handle is closed by `Handle`.
    unsafe {
        let lock = Handle(CreateMutexW(
            None,
            false,
            &HSTRING::from(format!("Local\\{app_id}")),
        )?);
        let held_elsewhere = GetLastError() == ERROR_ALREADY_EXISTS;
        let show = Handle(CreateEventW(
            None,
            false,
            false,
            &HSTRING::from(format!("Local\\{app_id}.show")),
        )?);
        if held_elsewhere {
            SetEvent(show.0)?;
            return Ok(Launch::Second);
        }
        Ok(Launch::First(Instance { _lock: lock, show }))
    }
}

/// The longest socket path macOS binds: `sun_path` is 104 bytes, its NUL included.
#[cfg(unix)]
const SOCKET_PATH_MAX: usize = 103;

/// How long a later launch tries to reach the first one, which listens right after it takes the lock.
#[cfg(unix)]
const SIGNAL_WAIT: std::time::Duration = std::time::Duration::from_secs(2);

/// The lock file's mode when it is made (`openat`'s variadic mode is an `unsigned`).
#[cfg(unix)]
const LOCK_MODE: libc::c_uint = 0o600;

/// This user's id: the private folder's name and the owner its files must have.
#[cfg(unix)]
fn euid() -> u32 {
    // SAFETY: geteuid has no preconditions and can't fail.
    unsafe { libc::geteuid() }
}

/// Where `app_id`'s files go: the base folder (`temp`, or `/tmp` when `temp` is too long for the socket's path) and the
/// files' name (a hash of the id).
#[cfg(unix)]
fn location(temp: &std::path::Path, app_id: &str) -> (std::path::PathBuf, String) {
    use sha2::{Digest, Sha256};
    let digest = Sha256::digest(app_id.as_bytes());
    let hash: String = format!("{digest:x}").chars().take(16).collect();
    let socket_in = |base: &std::path::Path| {
        base.join(format!("tjommie-{}", euid()))
            .join(format!("{hash}.sock"))
    };
    let base = if socket_in(temp).as_os_str().len() <= SOCKET_PATH_MAX {
        temp
    } else {
        std::path::Path::new("/tmp")
    };
    (base.to_path_buf(), hash)
}

/// Refused: `what` isn't the private thing of this user's it must be.
#[cfg(unix)]
fn not_private(what: &std::path::Path, found: &std::fs::Metadata) -> std::io::Error {
    use std::os::unix::fs::MetadataExt;
    std::io::Error::new(
        std::io::ErrorKind::PermissionDenied,
        format!(
            "{} is not this user's own (mode {:o}, owner {})",
            what.display(),
            found.mode() & 0o7777,
            found.uid()
        ),
    )
}

/// `<base>/tjommie-<uid>` and an open handle on it. Every check is made on what was opened, never on a name looked up
/// again (review M1.3 NI1):
/// - the base, opened, must not let another user rename or replace what is in it (not writable by others, or sticky,
///   as `/tmp` is; macOS's own temp folder is `0700`), so the folder's name keeps naming the folder checked here;
/// - the folder, made `0700` if it is missing and opened with `O_NOFOLLOW` (a link in its place fails), must be a folder
///   owned by this user with mode exactly `0700`.
#[cfg(unix)]
pub fn private_dir(base: &std::path::Path) -> std::io::Result<(std::path::PathBuf, std::fs::File)> {
    use std::os::unix::fs::{DirBuilderExt, MetadataExt, OpenOptionsExt};
    let open_dir = |path: &std::path::Path, no_follow: libc::c_int| {
        std::fs::OpenOptions::new()
            .read(true)
            .custom_flags(libc::O_DIRECTORY | no_follow)
            .open(path)
    };
    let shared = open_dir(base, 0)?.metadata()?;
    if shared.mode() & 0o022 != 0 && shared.mode() & 0o1000 == 0 {
        return Err(not_private(base, &shared));
    }
    let path = base.join(format!("tjommie-{}", euid()));
    match std::fs::DirBuilder::new().mode(0o700).create(&path) {
        Err(error) if error.kind() != std::io::ErrorKind::AlreadyExists => return Err(error),
        _ => {}
    }
    let dir = open_dir(&path, libc::O_NOFOLLOW)?;
    let found = dir.metadata()?;
    if !found.is_dir() || found.uid() != euid() || found.mode() & 0o777 != 0o700 {
        return Err(not_private(&path, &found));
    }
    Ok((path, dir))
}

/// The lock file `name` in the private folder `dir`, opened through the folder's handle (`openat`, never through a link,
/// made `0600` if it is missing), and refused unless it is a regular file of this user's that no one else may use:
/// credman's lock-file check (`credman/src/unix.rs`).
#[cfg(unix)]
fn open_lock(dir: &std::fs::File, name: &str) -> std::io::Result<std::fs::File> {
    use std::os::fd::{AsRawFd, FromRawFd};
    use std::os::unix::fs::MetadataExt;
    let relative = std::ffi::CString::new(name).map_err(std::io::Error::other)?;
    let flags = libc::O_RDWR | libc::O_CREAT | libc::O_NOFOLLOW | libc::O_CLOEXEC;
    // SAFETY: a NUL-terminated name relative to a directory handle this function borrows for the call.
    let fd = unsafe { libc::openat(dir.as_raw_fd(), relative.as_ptr(), flags, LOCK_MODE) };
    if fd < 0 {
        return Err(std::io::Error::last_os_error());
    }
    // SAFETY: a descriptor openat just returned, owned by nothing else.
    let lock = unsafe { std::fs::File::from_raw_fd(fd) };
    let found = lock.metadata()?;
    if !found.is_file() || found.uid() != euid() || found.mode() & 0o077 != 0 {
        return Err(not_private(std::path::Path::new(name), &found));
    }
    Ok(lock)
}

#[cfg(unix)]
pub fn acquire(app_id: &str) -> std::io::Result<Launch> {
    acquire_in(&std::env::temp_dir(), app_id)
}

/// `acquire` with the temp folder passed in, for a test's.
///
/// The socket is bound, reached and removed by path (`bind` takes one), but only inside the folder `private_dir` checked
/// through its handle: that folder is this user's `0700` one, so no one else can reach, plant or replace anything in it,
/// and its base doesn't let another user swap the folder's name for something else between the check and the use.
#[cfg(unix)]
fn acquire_in(temp: &std::path::Path, app_id: &str) -> std::io::Result<Launch> {
    use std::fs::TryLockError;
    use std::os::unix::net::UnixStream;
    use std::time::Instant;

    let (base, name) = location(temp, app_id);
    let (dir_path, dir) = private_dir(&base)?;
    let lock = open_lock(&dir, &format!("{name}.lock"))?;
    let socket = dir_path.join(format!("{name}.sock"));
    match lock.try_lock() {
        Ok(()) => return first(lock, &socket),
        Err(TryLockError::WouldBlock) => {}
        Err(TryLockError::Error(error)) => return Err(error),
    }
    let deadline = Instant::now() + SIGNAL_WAIT;
    loop {
        if UnixStream::connect(&socket).is_ok() {
            return Ok(Launch::Second);
        }
        // The first launch may have ended (or died before it listened): then this one is the first.
        if lock.try_lock().is_ok() {
            return first(lock, &socket);
        }
        if Instant::now() >= deadline {
            log::warn!("The running Tjommie could not be asked to show its window.");
            return Ok(Launch::Second);
        }
        std::thread::sleep(std::time::Duration::from_millis(25));
    }
}

/// The first launch, holding `lock`: listens on `socket`, in the private folder.
#[cfg(unix)]
fn first(lock: std::fs::File, socket: &std::path::Path) -> std::io::Result<Launch> {
    use std::os::unix::fs::PermissionsExt;
    // The lock is ours, so a socket file still there is an earlier run's.
    let _ = std::fs::remove_file(socket);
    let show = std::os::unix::net::UnixListener::bind(socket)?;
    // The folder already keeps others out; the socket's own mode says the same.
    std::fs::set_permissions(socket, std::fs::Permissions::from_mode(0o600))?;
    Ok(Launch::First(Instance { _lock: lock, show }))
}

#[cfg(unix)]
impl Instance {
    /// Calls `on_show`, on a thread of its own, each time a later launch connects. The lock is held as long as that
    /// thread runs: the app's lifetime. A panic in `on_show` is caught, as on Windows.
    pub fn on_show(self, on_show: impl Fn() + Send + 'static) {
        std::thread::spawn(move || {
            // The whole instance moves in, so the lock lives as long as this thread.
            let instance = self;
            for connection in instance.show.incoming() {
                match connection {
                    Ok(_asked) => {
                        let _ = crate::crash::catching(&on_show);
                    }
                    // A failed accept (out of descriptors) must not spin, nor end the thread and drop the lock.
                    Err(_) => std::thread::sleep(std::time::Duration::from_millis(100)),
                }
            }
        });
    }
}

#[cfg(windows)]
impl Instance {
    /// Calls `on_show`, on a thread of its own, each time a later launch asks for the window. The lock is held as long
    /// as that thread runs: the app's lifetime. A panic in `on_show` is caught (and logged by the crash hook), so it
    /// can't end the thread and drop the lock while the app runs on.
    pub fn on_show(self, on_show: impl Fn() + Send + 'static) {
        std::thread::spawn(move || {
            // The whole instance moves in (a closure would capture only the fields it reads, and drop the lock).
            let instance = self;
            // SAFETY: `instance` owns the event handle and lives as long as this thread.
            while unsafe { WaitForSingleObject(instance.show.0, INFINITE) } == WAIT_OBJECT_0 {
                let _ = crate::crash::catching(&on_show);
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::Path;
    use std::time::{Duration, Instant};

    /// The private folder and the paths of one app id under a test's temp folder.
    #[cfg(unix)]
    fn files(
        temp: &Path,
        app_id: &str,
    ) -> (std::path::PathBuf, std::path::PathBuf, std::path::PathBuf) {
        let (base, name) = location(temp, app_id);
        let dir = base.join(format!("tjommie-{}", euid()));
        (
            dir.clone(),
            dir.join(format!("{name}.lock")),
            dir.join(format!("{name}.sock")),
        )
    }

    /// One launch's own files: the folder `0700`, the lock and the socket `0600`. A socket an earlier run left behind
    /// doesn't stop the next first launch, and a second launch in the same temp folder finds the first.
    #[cfg(unix)]
    #[test]
    fn a_unix_launch_keeps_its_lock_and_socket_private_and_replaces_a_stale_socket() {
        use std::os::unix::fs::PermissionsExt;
        let temp = tempfile::tempdir().unwrap();
        let app_id = "dev.tjommie.app.test.single-instance";
        let (dir, lock, socket) = files(temp.path(), app_id);
        private_dir(&location(temp.path(), app_id).0).unwrap();
        // An earlier run's socket file, no one listening.
        drop(std::os::unix::net::UnixListener::bind(&socket).unwrap());
        assert!(socket.exists());
        let Launch::First(instance) = acquire_in(temp.path(), app_id).unwrap() else {
            panic!("a stale socket made this launch the second");
        };
        let mode = |path: &Path| std::fs::metadata(path).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode(&dir), 0o700);
        assert_eq!(mode(&lock), 0o600);
        assert_eq!(mode(&socket), 0o600);
        assert!(matches!(
            acquire_in(temp.path(), app_id).unwrap(),
            Launch::Second
        ));
        drop(instance);
    }

    /// Review M1.3 NI1: the folder is checked through its handle. Not exactly `0700`, or a link where it should be, is
    /// refused, and so is a base another user may rename things in; a sticky one (as `/tmp`) is fine.
    #[cfg(unix)]
    #[test]
    fn a_unix_lock_folder_that_isnt_private_is_refused() {
        use std::os::unix::fs::PermissionsExt;
        let chmod = |path: &Path, mode| {
            std::fs::set_permissions(path, std::fs::Permissions::from_mode(mode)).unwrap()
        };
        let mine = format!("tjommie-{}", euid());
        for wrong in [0o755, 0o750, 0o711, 0o500] {
            let base = tempfile::tempdir().unwrap();
            std::fs::create_dir(base.path().join(&mine)).unwrap();
            chmod(&base.path().join(&mine), wrong);
            assert!(private_dir(base.path()).is_err(), "{wrong:o}");
        }
        let linked = tempfile::tempdir().unwrap();
        let elsewhere = tempfile::tempdir().unwrap();
        chmod(elsewhere.path(), 0o700);
        std::os::unix::fs::symlink(elsewhere.path(), linked.path().join(&mine)).unwrap();
        assert!(private_dir(linked.path()).is_err(), "a link");
        let open = tempfile::tempdir().unwrap();
        chmod(open.path(), 0o777);
        assert!(
            private_dir(open.path()).is_err(),
            "a base others may write to"
        );
        chmod(open.path(), 0o1777);
        assert!(private_dir(open.path()).is_ok(), "a sticky base");
        let fine = tempfile::tempdir().unwrap();
        assert_eq!(private_dir(fine.path()).unwrap().0, fine.path().join(&mine));
    }

    /// Review M1.3 NI1: a lock file already there is checked through its handle: one others may read or write, or a
    /// link in its place, is refused rather than used.
    #[cfg(unix)]
    #[test]
    fn a_unix_lock_file_that_isnt_private_is_refused() {
        use std::os::unix::fs::PermissionsExt;
        let app_id = "dev.tjommie.app.test.lock-file";
        let temp = tempfile::tempdir().unwrap();
        let (_, lock, _) = files(temp.path(), app_id);
        let (_, dir) = private_dir(&location(temp.path(), app_id).0).unwrap();
        std::fs::write(&lock, b"").unwrap();
        std::fs::set_permissions(&lock, std::fs::Permissions::from_mode(0o644)).unwrap();
        let name = lock.file_name().unwrap().to_str().unwrap();
        assert!(open_lock(&dir, name).is_err(), "readable by others");
        assert!(acquire_in(temp.path(), app_id).is_err());
        std::fs::remove_file(&lock).unwrap();
        let target = temp.path().join("target");
        std::fs::write(&target, b"").unwrap();
        std::fs::set_permissions(&target, std::fs::Permissions::from_mode(0o600)).unwrap();
        std::os::unix::fs::symlink(&target, &lock).unwrap();
        assert!(open_lock(&dir, name).is_err(), "a link");
        std::fs::remove_file(&lock).unwrap();
        assert!(open_lock(&dir, name).is_ok(), "made fresh, 0600");
    }

    /// A temp folder too long for a socket path gives way to `/tmp`, and every socket path fits `sun_path`.
    #[cfg(unix)]
    #[test]
    fn a_long_temp_folder_gives_way_to_tmp() {
        let temp = tempfile::tempdir().unwrap();
        let long = temp.path().join("a".repeat(100));
        std::fs::create_dir(&long).unwrap();
        let (_, _, socket) = files(&long, "dev.tjommie.app.test.long");
        assert!(socket.starts_with("/tmp"), "{}", socket.display());
        assert!(socket.as_os_str().len() <= SOCKET_PATH_MAX);
        let (_, _, short) = files(temp.path(), "dev.tjommie.app.test.long");
        assert!(short.as_os_str().len() <= SOCKET_PATH_MAX);
    }

    /// The two halves of `second_launch_signals_first` run as this test binary again: `first` or `second`.
    const ROLE: &str = "TJOMMIE_SINGLE_INSTANCE_ROLE";
    const APP_ID: &str = "TJOMMIE_SINGLE_INSTANCE_APP_ID";
    const READY: &str = "TJOMMIE_SINGLE_INSTANCE_READY";

    fn child(role: &str, app_id: &str, ready: &Path) -> std::process::Child {
        crate::spawn::command(std::env::current_exe().unwrap())
            .args([
                "--exact",
                "shell::single_instance::tests::second_launch_signals_first",
                "--test-threads=1",
            ])
            .env(ROLE, role)
            .env(APP_ID, app_id)
            .env(READY, ready)
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .spawn()
            .unwrap()
    }

    #[test]
    fn second_launch_signals_first() {
        if let (Ok(role), Ok(app_id), Some(ready)) = (
            std::env::var(ROLE),
            std::env::var(APP_ID),
            std::env::var_os(READY),
        ) {
            match (role.as_str(), acquire(&app_id).unwrap()) {
                ("first", Launch::First(instance)) => {
                    let (shown, show) = std::sync::mpsc::channel();
                    instance.on_show(move || {
                        let _ = shown.send(());
                    });
                    std::fs::write(&ready, "holding").unwrap();
                    show.recv_timeout(Duration::from_secs(20)).unwrap();
                }
                ("second", Launch::Second) => {}
                (role, _) => panic!("the {role} launch got the wrong side of the lock"),
            }
            return;
        }
        // A name of its own, so a running Tjommie is never involved.
        let stamp = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let app_id = format!("com.tsnyders.tjommie.test.{}.{stamp}", std::process::id());
        let dir = tempfile::tempdir().unwrap();
        let ready = dir.path().join("ready");
        let mut first = child("first", &app_id, &ready);
        let deadline = Instant::now() + Duration::from_secs(20);
        while !ready.exists() {
            assert!(
                Instant::now() < deadline,
                "the first launch never took the lock"
            );
            std::thread::sleep(Duration::from_millis(25));
        }
        let second = child("second", &app_id, &ready).wait().unwrap();
        assert!(second.success(), "the second launch: {second}");
        let first = first.wait().unwrap();
        assert!(
            first.success(),
            "the first launch was never signalled: {first}"
        );
    }
}
