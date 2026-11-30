//! The cross-process half of the lock on Unix (macOS plan M1.2): an exclusive `flock` (std's `File::try_lock`) on
//! `<temp_dir>/tjommie-credman-<uid>.lock`, polled until [`crate::WAIT`] runs out. The Mac's temp folder is already
//! per user; the uid in the name keeps users apart where it is shared. The kernel lets go of the lock when the holding
//! process ends, however it ends.

use std::fs::{File, OpenOptions, TryLockError};
use std::io;
use std::os::unix::fs::OpenOptionsExt;
use std::time::{Duration, Instant};

use crate::warn;

/// The store the lock orders, as its messages name it.
pub(crate) const STORE: &str = "Keychain";
pub(crate) const NO_SHARED_NAME: &str = "The lock file's path is not UTF-8";

/// How often a waiting caller tries the lock again.
const POLL: Duration = Duration::from_millis(10);

/// The shared lock file: one per user.
pub(crate) fn shared_name() -> io::Result<String> {
    // SAFETY: getuid has no preconditions and cannot fail.
    let uid = unsafe { libc::getuid() };
    std::env::temp_dir()
        .join(format!("tjommie-credman-{uid}.lock"))
        .into_os_string()
        .into_string()
        .map_err(|path| io::Error::other(format!("{}", path.display())))
}

/// The cross-process lock: the lock file, open for as long as this lives.
pub(crate) struct Named(File);

impl Named {
    /// Opens the lock file, creating it (owner-only) if it is missing. A symlink in its place is refused.
    pub(crate) fn open(name: &str) -> io::Result<Self> {
        OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .mode(0o600)
            .custom_flags(libc::O_NOFOLLOW)
            .open(name)
            .map(Self)
    }

    /// Takes the lock, trying until `wait` runs out.
    pub(crate) fn hold(&self, wait: Duration) -> Option<Held<'_>> {
        let started = Instant::now();
        loop {
            match self.0.try_lock() {
                Ok(()) => return Some(Held(self)),
                Err(TryLockError::WouldBlock) if started.elapsed() < wait => {
                    std::thread::sleep(POLL)
                }
                Err(TryLockError::WouldBlock) => {
                    warn("The Keychain lock was not free in time.");
                    return None;
                }
                Err(TryLockError::Error(error)) => {
                    warn(&format!("Waiting for the Keychain lock failed ({error})."));
                    return None;
                }
            }
        }
    }
}

/// The lock, held by this process; released on drop, also when the call panics.
pub(crate) struct Held<'a>(&'a Named);

impl Drop for Held<'_> {
    fn drop(&mut self) {
        let _ = self.0.0.unlock();
    }
}

/// A lock file no other test run uses, removed (with a squatter in its place) when the test ends.
#[cfg(test)]
pub(crate) struct TestName(String);

#[cfg(test)]
impl TestName {
    pub(crate) fn as_str(&self) -> &str {
        &self.0
    }
}

#[cfg(test)]
impl Drop for TestName {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
        let _ = std::fs::remove_dir(&self.0);
    }
}

#[cfg(test)]
pub(crate) fn test_name(label: &str) -> TestName {
    let path = std::env::temp_dir().join(format!(
        "tjommie-credman-test-{}-{label}.lock",
        std::process::id()
    ));
    TestName(
        path.into_os_string()
            .into_string()
            .expect("a UTF-8 temp path"),
    )
}

/// Something at `name` that makes opening it as the lock fail, as a file another account owns would: a folder, which
/// the `TestName` removes.
#[cfg(test)]
pub(crate) fn squat(name: &str) -> Squatter {
    std::fs::create_dir(name).expect("a folder");
    Squatter
}

#[cfg(test)]
pub(crate) struct Squatter;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_shared_file_is_per_user_in_the_temp_folder() {
        // SAFETY: as in `shared_name`.
        let uid = unsafe { libc::getuid() };
        let name = shared_name().expect("a name");
        assert!(
            name.ends_with(&format!("tjommie-credman-{uid}.lock")),
            "{name}"
        );
        assert!(name.starts_with(std::env::temp_dir().to_str().expect("UTF-8")));
    }

    #[test]
    fn a_lock_whose_holder_closed_it_is_free() {
        let name = test_name("closed");
        let holder = Named::open(name.as_str()).expect("opened");
        std::mem::forget(holder.hold(crate::WAIT).expect("taken"));
        // What the kernel does when a holding process ends: its descriptor closes.
        drop(holder);

        let other = Named::open(name.as_str()).expect("opened");
        assert!(other.hold(Duration::ZERO).is_some());
    }

    #[test]
    fn a_symlink_in_the_files_place_is_refused() {
        let name = test_name("symlink");
        let target = test_name("symlink-target");
        std::fs::write(target.as_str(), b"").expect("a target");
        std::os::unix::fs::symlink(target.as_str(), name.as_str()).expect("a symlink");

        assert!(Named::open(name.as_str()).is_err());
    }
}
