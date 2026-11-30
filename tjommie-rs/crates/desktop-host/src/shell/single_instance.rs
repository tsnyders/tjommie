//! One app per Windows session (Electron's single-instance lock and its `second-instance` → `showWindow`). The first
//! launch holds the named mutex `Local\<appId>`. A later launch sets the named event `Local\<appId>.show`, which the
//! first launch waits on to show its window, and exits. An event rather than a registered window message: GPUI owns
//! the window procedure and has no hook for one.
//!
//! On macOS (plan M1.3) the first launch holds an exclusive `flock` on `<dir>/<id hash>.lock` and listens on the Unix
//! socket `<dir>/<id hash>.sock`; a later launch finds the lock taken, connects to the socket (the connection itself is the
//! "show" signal) and exits. `<dir>` is `<temp>/tjommie-<uid>`: made `0700`, and refused unless it is a real folder of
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

/// `<base>/tjommie-<uid>`, made `0700` when it isn't there yet. Refused unless it is a folder (not a link) owned by this
/// user and closed to everyone else: a folder another account made, or opened up, must not hold the lock or the socket.
#[cfg(unix)]
fn private_dir(base: &std::path::Path, uid: u32) -> std::io::Result<std::path::PathBuf> {
    use std::os::unix::fs::{DirBuilderExt, MetadataExt};
    let dir = base.join(format!("tjommie-{uid}"));
    match std::fs::DirBuilder::new().mode(0o700).create(&dir) {
        Err(error) if error.kind() != std::io::ErrorKind::AlreadyExists => return Err(error),
        _ => {}
    }
    let found = std::fs::symlink_metadata(&dir)?;
    if !found.is_dir() || found.uid() != uid || found.mode() & 0o077 != 0 {
        return Err(std::io::Error::new(
            std::io::ErrorKind::PermissionDenied,
            format!("{} is not a private folder of this user's", dir.display()),
        ));
    }
    Ok(dir)
}

/// The lock file and the socket of `app_id`, in this user's private folder under `temp`, or under `/tmp` when `temp` is
/// too long for the socket's path.
#[cfg(unix)]
fn unix_paths(
    temp: &std::path::Path,
    app_id: &str,
) -> std::io::Result<(std::path::PathBuf, std::path::PathBuf)> {
    use sha2::{Digest, Sha256};
    let digest = Sha256::digest(app_id.as_bytes());
    let hash: String = format!("{digest:x}").chars().take(16).collect();
    // SAFETY: geteuid has no preconditions and can't fail.
    let uid = unsafe { libc::geteuid() };
    let socket_in = |base: &std::path::Path| {
        base.join(format!("tjommie-{uid}"))
            .join(format!("{hash}.sock"))
    };
    let base = if socket_in(temp).as_os_str().len() <= SOCKET_PATH_MAX {
        temp
    } else {
        std::path::Path::new("/tmp")
    };
    let dir = private_dir(base, uid)?;
    Ok((
        dir.join(format!("{hash}.lock")),
        dir.join(format!("{hash}.sock")),
    ))
}

/// How long a later launch tries to reach the first one, which listens right after it takes the lock.
#[cfg(unix)]
const SIGNAL_WAIT: std::time::Duration = std::time::Duration::from_secs(2);

#[cfg(unix)]
pub fn acquire(app_id: &str) -> std::io::Result<Launch> {
    acquire_in(&std::env::temp_dir(), app_id)
}

/// `acquire` with the temp folder passed in, for a test's.
#[cfg(unix)]
fn acquire_in(temp: &std::path::Path, app_id: &str) -> std::io::Result<Launch> {
    use std::fs::{OpenOptions, TryLockError};
    use std::os::unix::fs::OpenOptionsExt;
    use std::os::unix::net::UnixStream;
    use std::time::Instant;

    let (lock_path, socket) = unix_paths(temp, app_id)?;
    let lock = OpenOptions::new()
        .create(true)
        .truncate(false)
        .write(true)
        .mode(0o600)
        .open(&lock_path)?;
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

/// The first launch, holding `lock`: listens on `socket`, which only this user may reach.
#[cfg(unix)]
fn first(lock: std::fs::File, socket: &std::path::Path) -> std::io::Result<Launch> {
    use std::os::unix::fs::PermissionsExt;
    // The lock is ours, so a socket file still there is an earlier run's.
    let _ = std::fs::remove_file(socket);
    let show = std::os::unix::net::UnixListener::bind(socket)?;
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

    /// One launch's own files: in a private `0700` folder, the lock and the socket `0600`. A socket an earlier run left
    /// behind doesn't stop the next first launch, and a second launch in the same temp folder finds the first.
    #[cfg(unix)]
    #[test]
    fn a_unix_launch_keeps_its_lock_and_socket_private_and_replaces_a_stale_socket() {
        use std::os::unix::fs::PermissionsExt;
        let temp = tempfile::tempdir().unwrap();
        let app_id = "dev.tjommie.app.test.single-instance";
        let (lock, socket) = unix_paths(temp.path(), app_id).unwrap();
        // An earlier run's socket file, no one listening.
        drop(std::os::unix::net::UnixListener::bind(&socket).unwrap());
        assert!(socket.exists());
        let Launch::First(instance) = acquire_in(temp.path(), app_id).unwrap() else {
            panic!("a stale socket made this launch the second");
        };
        let mode = |path: &Path| std::fs::metadata(path).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode(lock.parent().unwrap()), 0o700);
        assert_eq!(mode(&lock), 0o600);
        assert_eq!(mode(&socket), 0o600);
        assert!(matches!(
            acquire_in(temp.path(), app_id).unwrap(),
            Launch::Second
        ));
        drop(instance);
    }

    /// A folder that is open to others, or a link where the folder should be, is refused rather than used.
    #[cfg(unix)]
    #[test]
    fn a_unix_lock_folder_that_isnt_private_is_refused() {
        use std::os::unix::fs::PermissionsExt;
        // SAFETY: geteuid has no preconditions.
        let uid = unsafe { libc::geteuid() };
        let open = tempfile::tempdir().unwrap();
        let dir = open.path().join(format!("tjommie-{uid}"));
        std::fs::create_dir(&dir).unwrap();
        std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o755)).unwrap();
        assert!(private_dir(open.path(), uid).is_err(), "open to others");
        let linked = tempfile::tempdir().unwrap();
        let elsewhere = tempfile::tempdir().unwrap();
        std::os::unix::fs::symlink(
            elsewhere.path(),
            linked.path().join(format!("tjommie-{uid}")),
        )
        .unwrap();
        assert!(private_dir(linked.path(), uid).is_err(), "a link");
        let fine = tempfile::tempdir().unwrap();
        assert_eq!(
            private_dir(fine.path(), uid).unwrap(),
            fine.path().join(format!("tjommie-{uid}"))
        );
    }

    /// A temp folder too long for a socket path gives way to `/tmp`, and every socket path fits `sun_path`.
    #[cfg(unix)]
    #[test]
    fn a_long_temp_folder_gives_way_to_tmp() {
        let temp = tempfile::tempdir().unwrap();
        let long = temp.path().join("a".repeat(100));
        std::fs::create_dir(&long).unwrap();
        let (_, socket) = unix_paths(&long, "dev.tjommie.app.test.long").unwrap();
        assert!(socket.starts_with("/tmp"), "{}", socket.display());
        assert!(socket.as_os_str().len() <= SOCKET_PATH_MAX);
        let (_, short) = unix_paths(temp.path(), "dev.tjommie.app.test.long").unwrap();
        assert!(short.starts_with(temp.path()), "{}", short.display());
    }
    use std::time::{Duration, Instant};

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
