//! One lock around every credential-store call Tjommie makes: Windows Credential Manager, and the Mac's Keychain
//! ([`keychain`]). While several threads or processes use Credential Manager at once, Windows can drop a credential that
//! was just written and keep one that was just deleted (open-source-cooperative/windows-native-keyring-store issue 20;
//! this app's own tests showed both). So every `Cred*` call of the daemon and the desktop runs inside [`locked`], and
//! every delete is checked with [`delete_gone`]. It orders Tjommie's own calls only: another program may use the store
//! at any time. The cross-process half is a named mutex per Windows user (`windows.rs`), or a `flock` on a per-user file
//! in the temp folder (`unix.rs`).

use std::io;
#[cfg(not(windows))]
use std::path::{Component, Path};
use std::sync::{LazyLock, Mutex, PoisonError};
use std::time::Duration;

#[cfg(target_os = "macos")]
pub mod keychain;
#[cfg(unix)]
mod unix;
#[cfg(windows)]
mod windows;
#[cfg(unix)]
use self::unix as os;
#[cfg(windows)]
use self::windows as os;

/// How long a caller waits for another process's call before it goes on without it. A call takes milliseconds, unless
/// the Mac shows a Keychain dialog (see [`keychain`]).
const WAIT: Duration = Duration::from_secs(10);

/// One lock per user, because the credential set is per user and spans that user's sessions.
static SHARED: LazyLock<Lock> = LazyLock::new(|| match os::shared_name() {
    Ok(name) => Lock::new(Some(&name), WAIT),
    Err(error) => {
        warn(&format!("{} ({error}).", os::NO_SHARED_NAME));
        Lock::new(None, WAIT)
    }
});

/// Runs `call` while no other Tjommie thread or process of this user is inside a credential-store call. A lock that
/// cannot be had never refuses the call: this process's own lock then covers it, and the log says so.
/// Not reentrant: `call` must not call `locked` again.
pub fn locked<T>(call: impl FnOnce() -> T) -> T {
    SHARED.with(call)
}

/// Deletes, then looks: Windows can keep a credential whose delete it reported as done. Deletes once more, and is an
/// error when the credential is still there, so that the caller keeps its note of it. Call it inside [`locked`].
pub fn delete_gone(
    mut delete: impl FnMut() -> io::Result<()>,
    mut still_there: impl FnMut() -> io::Result<bool>,
) -> io::Result<()> {
    for _ in 0..2 {
        delete()?;
        if !still_there()? {
            return Ok(());
        }
    }
    Err(io::Error::other("Windows kept a deleted credential."))
}

/// Node's `path.posix.resolve()`: absolute, `/` separators, `.` and `..` folded by name (links are not followed), and no
/// trailing `/` except the root itself. The one spelling of a data root that the daemon and the desktop both hash into
/// their credential namespace, so they agree on it on a Mac.
#[cfg(not(windows))]
pub fn posix_root(root: &Path) -> io::Result<String> {
    let absolute = std::path::absolute(root)?;
    let mut names = Vec::new();
    for part in absolute.components() {
        match part {
            Component::Normal(name) => {
                names.push(name.to_str().ok_or(io::ErrorKind::InvalidInput)?)
            }
            Component::ParentDir => {
                names.pop();
            }
            _ => {}
        }
    }
    Ok(format!("/{}", names.join("/")))
}

struct Lock {
    process: Mutex<()>,
    /// `None` when the cross-process lock could not be created or opened.
    user: Option<os::Named>,
    wait: Duration,
}

impl Lock {
    fn new(name: Option<&str>, wait: Duration) -> Self {
        let user = name.and_then(|name| match os::Named::open(name) {
            Ok(named) => Some(named),
            Err(error) => {
                warn(&format!(
                    "The {} lock could not be opened ({error}).",
                    os::STORE
                ));
                None
            }
        });
        Self {
            process: Mutex::new(()),
            user,
            wait,
        }
    }

    fn with<T>(&self, call: impl FnOnce() -> T) -> T {
        let _process = self.process.lock().unwrap_or_else(PoisonError::into_inner);
        let _user = self.user.as_ref().and_then(|named| named.hold(self.wait));
        call()
    }
}

fn warn(problem: &str) {
    let line = format!(
        "{problem} {} calls are ordered inside this process only.",
        os::STORE
    );
    log::warn!("{line}");
    eprintln!("{line}");
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::mpsc;
    use std::time::Instant;

    /// Whether another thread, which stands for another process, can take the lock right now.
    fn free_for_another(name: &str) -> bool {
        std::thread::scope(|scope| {
            scope
                .spawn(|| {
                    os::Named::open(name)
                        .expect("opened")
                        .hold(Duration::ZERO)
                        .is_some()
                })
                .join()
                .expect("the other thread")
        })
    }

    #[test]
    fn the_shared_lock_opens_for_this_user() {
        assert!(os::shared_name().is_ok());
        assert_eq!(locked(|| 7), 7);
        assert!(SHARED.user.is_some(), "the cross-process lock was opened");
    }

    #[test]
    fn a_call_keeps_every_other_holder_out_until_it_ends() {
        let name = os::test_name("held");
        let lock = Lock::new(Some(name.as_str()), WAIT);
        lock.with(|| assert!(!free_for_another(name.as_str()), "held during the call"));
        assert!(free_for_another(name.as_str()), "released after it");
    }

    /// Two threads of this process share `lock`: the second can't enter while the first is inside its call.
    fn one_caller_at_a_time(lock: &Lock) {
        let (inside, is_inside) = mpsc::channel();
        let (leave, may_leave) = mpsc::channel::<()>();
        let (entered, has_entered) = mpsc::channel();
        std::thread::scope(|scope| {
            // Owned in here, so that a failed assert below drops it and the first caller ends instead of waiting.
            let leave = leave;
            scope.spawn(move || {
                lock.with(|| {
                    inside.send(()).expect("told");
                    let _ = may_leave.recv();
                })
            });
            is_inside.recv().expect("the first is inside");
            scope.spawn(move || lock.with(|| entered.send(()).expect("told")));

            assert!(
                has_entered
                    .recv_timeout(Duration::from_millis(300))
                    .is_err(),
                "the second caller got in while the first was inside"
            );
            leave.send(()).expect("let go");
            has_entered
                .recv_timeout(WAIT)
                .expect("the second caller got in after");
        });
    }

    #[test]
    fn one_lock_lets_one_thread_in_at_a_time() {
        // The process lock alone: what is left when the cross-process lock can't be had.
        one_caller_at_a_time(&Lock::new(None, WAIT));
        // With the cross-process lock too, which on Unix doesn't keep out a thread using the same open file.
        let name = os::test_name("one-at-a-time");
        one_caller_at_a_time(&Lock::new(Some(name.as_str()), WAIT));
    }

    #[test]
    fn a_call_that_panics_leaves_the_lock_usable() {
        let name = os::test_name("panic");
        let lock = Lock::new(Some(name.as_str()), WAIT);
        let panicked = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            lock.with(|| panic!("a call that panics"))
        }));

        assert!(panicked.is_err());
        assert!(
            free_for_another(name.as_str()),
            "the cross-process lock was let go"
        );
        assert_eq!(lock.with(|| 7), 7, "the next call runs");
    }

    #[test]
    fn a_name_that_cannot_be_opened_still_runs_the_call() {
        let name = os::test_name("squatted");
        let _squatter = os::squat(name.as_str());
        let lock = Lock::new(Some(name.as_str()), WAIT);

        assert!(lock.user.is_none());
        assert_eq!(lock.with(|| 7), 7);
    }

    #[test]
    fn a_wait_that_times_out_still_runs_the_call() {
        let name = os::test_name("busy");
        let (taken, is_taken) = mpsc::channel();
        let (release, may_release) = mpsc::channel::<()>();
        std::thread::scope(|scope| {
            // Owned in here, so that a failed assert below drops it and the holder ends instead of waiting for ever.
            let release = release;
            let name = name.as_str();
            scope.spawn(move || {
                let named = os::Named::open(name).expect("opened");
                let _held = named.hold(WAIT).expect("taken");
                taken.send(()).expect("told");
                let _ = may_release.recv();
            });
            is_taken.recv().expect("the holder has it");
            let lock = Lock::new(Some(name), Duration::from_millis(100));
            let started = Instant::now();

            assert_eq!(lock.with(|| 7), 7);
            assert!(started.elapsed() >= Duration::from_millis(90), "it waited");
            release.send(()).expect("let go");
        });
    }

    /// `path.posix.resolve`: `.` and `..` fold, a trailing `/` goes, and links aren't followed.
    #[cfg(not(windows))]
    #[test]
    fn a_posix_root_is_resolved_as_node_does() {
        let root = |path: &str| posix_root(Path::new(path)).expect("resolved");
        assert_eq!(root("/isolated/tjommie-test"), "/isolated/tjommie-test");
        assert_eq!(root("/isolated/tjommie-test/"), "/isolated/tjommie-test");
        assert_eq!(
            root("/isolated/./other/../tjommie-test"),
            "/isolated/tjommie-test"
        );
        assert_eq!(root("/../.."), "/");
        assert_eq!(root("/"), "/");
        let relative = root("synthetic/root");
        assert!(relative.starts_with('/') && relative.ends_with("/synthetic/root"));
    }

    #[test]
    fn a_delete_is_repeated_once_while_the_credential_stays() {
        let run = |stays_for: u32| {
            let mut deletes = 0;
            let mut looks = 0;
            let result = delete_gone(
                || {
                    deletes += 1;
                    Ok(())
                },
                || {
                    looks += 1;
                    Ok(looks <= stays_for)
                },
            );
            (result.is_ok(), deletes)
        };
        assert_eq!(run(0), (true, 1));
        assert_eq!(run(1), (true, 2));
        assert_eq!(
            run(2),
            (false, 2),
            "still there: an error, so the note of it is kept"
        );
    }
}
