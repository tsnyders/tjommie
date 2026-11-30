//! The Mac's Keychain for Tjommie's secrets (macOS plan M1.2, ruling R1): generic passwords of service `Tjommie` whose
//! account is the target (`Tjommie/<ns24>/device/identity-<host_id>`, `Tjommie/<ns24>/login/<reference>`), in the
//! user's default keychain. Shared by the desktop's device keys and login vault, and the daemon's credentials (M3).
//!
//! A call can wait on a macOS dialog. Each ad-hoc signed build of the app has a new code signature, so macOS asks the
//! owner once per build to let it use the items an earlier build wrote ("Always Allow"), and a locked keychain asks for
//! its password (M1.0 spike S3). The owner's ruling is to let macOS ask, and never to turn its questions off, so call
//! these functions off the UI thread.
//!
//! Every call runs inside [`crate::locked`], and holds the lock while a dialog is open. This process's other credential
//! calls wait for the answer, so the owner sees one dialog at a time rather than a stack of them. Another Tjommie
//! process waits 10 s (`WAIT`) and then goes on without the lock, as it does whenever the lock can't be had. The
//! wait loses nothing. The lock never refuses a call, the Keychain applies each item change whole, and a write that
//! meets a concurrent delete returns an error rather than vanishing.

use std::io;

use security_framework::passwords::{self, PasswordOptions};
use zeroize::Zeroizing;

const SERVICE: &str = "Tjommie";
/// errSecItemNotFound.
const ITEM_NOT_FOUND: i32 = -25300;

/// The item's bytes; a missing target is `None`. The copy is wiped on drop (the Keychain's own copy is not ours to
/// wipe).
pub fn read_blob(target: &str) -> io::Result<Option<Zeroizing<Vec<u8>>>> {
    let options = PasswordOptions::new_generic_password(SERVICE, target);
    crate::locked(|| match passwords::generic_password(options) {
        Ok(bytes) => Ok(Some(Zeroizing::new(bytes))),
        Err(error) if error.code() == ITEM_NOT_FOUND => Ok(None),
        Err(error) => Err(io::Error::other(error)),
    })
}

/// Writes the item, adding it or replacing its bytes.
pub fn write_blob(target: &str, bytes: &[u8]) -> io::Result<()> {
    crate::locked(|| passwords::set_generic_password(SERVICE, target, bytes))
        .map_err(io::Error::other)
}

/// Deletes the item. A missing target is not an error.
pub fn delete_blob(target: &str) -> io::Result<()> {
    crate::locked(
        || match passwords::delete_generic_password(SERVICE, target) {
            Err(error) if error.code() != ITEM_NOT_FOUND => Err(io::Error::other(error)),
            _ => Ok(()),
        },
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::mpsc;
    use std::time::{Duration, SystemTime, UNIX_EPOCH};

    /// A target no other test run uses, deleted when the test ends however it ends.
    struct TestTarget(String);

    impl TestTarget {
        fn new(label: &str) -> Self {
            let nanos = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .expect("after 1970")
                .as_nanos();
            Self(format!(
                "Tjommie/credman-test-{}-{nanos}/{label}",
                std::process::id()
            ))
        }
    }

    impl Drop for TestTarget {
        fn drop(&mut self) {
            let _ = delete_blob(&self.0);
        }
    }

    /// Runs `check` on a thread of its own and fails when it hasn't ended within a minute. A Keychain call that waits on
    /// a dialog (a locked keychain, an item an older build wrote) would otherwise hang the run: a test can't answer
    /// one. CI runs these against an unlocked keychain of their own (mac-dev.yml).
    fn within_a_minute(check: impl FnOnce() + Send + 'static) {
        let (done, ended) = mpsc::channel();
        let thread = std::thread::spawn(move || {
            check();
            let _ = done.send(());
        });
        match ended.recv_timeout(Duration::from_secs(60)) {
            Ok(()) => {}
            Err(mpsc::RecvTimeoutError::Disconnected) => match thread.join() {
                Err(panic) => std::panic::resume_unwind(panic),
                Ok(()) => panic!("the check ended without saying so"),
            },
            Err(mpsc::RecvTimeoutError::Timeout) => panic!(
                "The Keychain didn't answer within a minute: it is locked or showing a dialog, which a test can't answer."
            ),
        }
    }

    #[test]
    fn a_blob_is_written_read_replaced_and_deleted() {
        within_a_minute(|| {
            let target = TestTarget::new("roundtrip");
            assert!(read_blob(&target.0).expect("read").is_none(), "nothing yet");
            // Binary-safe, as the sealed identity envelopes are.
            let bytes = b"{\"v\":1}\x00\xff".to_vec();
            write_blob(&target.0, &bytes).expect("written");
            assert_eq!(read_blob(&target.0).expect("read").as_deref(), Some(&bytes));

            write_blob(&target.0, b"again").expect("replaced");
            assert_eq!(
                read_blob(&target.0).expect("read").as_deref(),
                Some(&b"again".to_vec())
            );

            delete_blob(&target.0).expect("deleted");
            assert!(read_blob(&target.0).expect("read").is_none(), "gone");
            delete_blob(&target.0).expect("a missing target is not an error");
        });
    }

    /// Starts `call` on another thread while this one holds [`crate::locked`]: it must not finish until the lock is let
    /// go, and must finish after.
    fn waits_for_the_lock(call: impl FnOnce() + Send + 'static) {
        let (done, finished) = mpsc::channel();
        let thread = crate::locked(|| {
            let thread = std::thread::spawn(move || {
                call();
                let _ = done.send(());
            });
            assert!(
                finished.recv_timeout(Duration::from_millis(300)).is_err(),
                "it ran while another call held the lock"
            );
            thread
        });
        finished
            .recv_timeout(Duration::from_secs(30))
            .expect("it ran once the lock was free");
        thread.join().expect("the call");
    }

    #[test]
    fn a_write_waits_while_the_lock_is_held() {
        within_a_minute(|| {
            let target = TestTarget::new("write-waits");
            let name = target.0.clone();
            waits_for_the_lock(move || write_blob(&name, b"bytes").expect("written"));
            assert_eq!(
                read_blob(&target.0).expect("read").as_deref(),
                Some(&b"bytes".to_vec())
            );
        });
    }

    #[test]
    fn a_read_waits_while_the_lock_is_held() {
        within_a_minute(|| {
            let target = TestTarget::new("read-waits");
            write_blob(&target.0, b"bytes").expect("written");
            let name = target.0.clone();
            waits_for_the_lock(move || {
                let read = read_blob(&name).expect("read");
                assert_eq!(read.as_deref(), Some(&b"bytes".to_vec()));
            });
        });
    }

    #[test]
    fn a_delete_waits_while_the_lock_is_held() {
        within_a_minute(|| {
            let target = TestTarget::new("delete-waits");
            write_blob(&target.0, b"bytes").expect("written");
            let name = target.0.clone();
            waits_for_the_lock(move || delete_blob(&name).expect("deleted"));
            assert!(read_blob(&target.0).expect("read").is_none());
        });
    }

    #[test]
    fn targets_are_kept_apart() {
        within_a_minute(|| {
            let (one, two) = (TestTarget::new("one"), TestTarget::new("two"));
            write_blob(&one.0, b"one").expect("written");
            write_blob(&two.0, b"two").expect("written");
            delete_blob(&one.0).expect("deleted");

            assert!(read_blob(&one.0).expect("read").is_none());
            assert_eq!(
                read_blob(&two.0).expect("read").as_deref(),
                Some(&b"two".to_vec())
            );
        });
    }
}
