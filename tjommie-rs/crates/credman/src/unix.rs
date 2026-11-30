//! The cross-process half of the lock on Unix (macOS plan M1.2): an exclusive `flock` (std's `File::try_lock`) on
//! `<temp_dir>/tjommie-credman-<euid>.lock`, polled until [`crate::WAIT`] runs out. The Mac's temp folder is already
//! per user; where it is shared (`/tmp`), the euid in the name keeps users apart, and a file that isn't this user's own
//! private regular file is refused, so another user can't plant one and hold it. The kernel lets go of the lock when
//! the holding process ends, however it ends.

use std::fs::{File, OpenOptions, TryLockError};
use std::io;
use std::os::unix::fs::{MetadataExt, OpenOptionsExt};
use std::time::{Duration, Instant};

use crate::warn;

/// The store the lock orders, as its messages name it.
pub(crate) const STORE: &str = "Keychain";
pub(crate) const NO_SHARED_NAME: &str = "The lock file's path is not UTF-8";

/// How often a waiting caller tries the lock again.
const POLL: Duration = Duration::from_millis(10);

/// The user this process acts as: the lock file's name and its required owner.
fn euid() -> libc::uid_t {
    // SAFETY: geteuid has no preconditions and cannot fail.
    unsafe { libc::geteuid() }
}

/// The shared lock file: one per user.
pub(crate) fn shared_name() -> io::Result<String> {
    std::env::temp_dir()
        .join(format!("tjommie-credman-{}.lock", euid()))
        .into_os_string()
        .into_string()
        .map_err(|path| io::Error::other(format!("{}", path.display())))
}

/// The cross-process lock: the lock file, open for as long as this lives.
pub(crate) struct Named(File);

impl Named {
    /// Opens the lock file, creating it (owner-only) if it is missing. A symlink in its place is refused, and so is
    /// anything but a regular file of this user's that no one else may read or write: the file opened is the one
    /// checked, so nothing can be swapped in between.
    pub(crate) fn open(name: &str) -> io::Result<Self> {
        let file = OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .mode(0o600)
            .custom_flags(libc::O_NOFOLLOW)
            .open(name)?;
        let meta = file.metadata()?;
        if !meta.file_type().is_file() || meta.uid() != euid() || meta.mode() & 0o077 != 0 {
            return Err(io::Error::new(
                io::ErrorKind::PermissionDenied,
                format!(
                    "{name} is not this user's private lock file (mode {:o}, owner {})",
                    meta.mode() & 0o7777,
                    meta.uid()
                ),
            ));
        }
        Ok(Self(file))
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
        let name = shared_name().expect("a name");
        assert!(
            name.ends_with(&format!("tjommie-credman-{}.lock", euid())),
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
    fn a_new_lock_file_is_the_users_alone() {
        let name = test_name("private");
        let _named = Named::open(name.as_str()).expect("opened");
        let meta = std::fs::metadata(name.as_str()).expect("there");
        assert_eq!(meta.mode() & 0o777, 0o600);
        assert_eq!(meta.uid(), euid());
    }

    #[test]
    fn a_file_others_can_read_or_write_is_refused_and_the_call_still_runs() {
        use std::os::unix::fs::PermissionsExt;
        for mode in [0o644, 0o660, 0o666, 0o606] {
            let name = test_name(&format!("open-{mode:o}"));
            std::fs::write(name.as_str(), b"").expect("planted");
            // Set after creating, so the umask can't take the bits away.
            std::fs::set_permissions(name.as_str(), std::fs::Permissions::from_mode(mode))
                .expect("its mode");

            let refused = Named::open(name.as_str()).err();
            assert_eq!(
                refused.map(|error| error.kind()),
                Some(io::ErrorKind::PermissionDenied),
                "mode {mode:o}"
            );
            let lock = crate::Lock::new(Some(name.as_str()), crate::WAIT);
            assert!(lock.user.is_none(), "mode {mode:o}");
            assert_eq!(lock.with(|| 7), 7, "the call runs under the process lock");
        }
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
