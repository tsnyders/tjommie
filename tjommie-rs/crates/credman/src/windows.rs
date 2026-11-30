//! The cross-process half of the lock on Windows: a named mutex per Windows user (`Global\`, so it spans that user's
//! sessions).

use std::io;
use std::time::Duration;

use ::windows::Win32::Foundation::{
    CloseHandle, HANDLE, HLOCAL, LocalFree, WAIT_ABANDONED, WAIT_OBJECT_0, WAIT_TIMEOUT,
};
use ::windows::Win32::Security::Authorization::ConvertSidToStringSidW;
use ::windows::Win32::Security::{GetTokenInformation, TOKEN_QUERY, TOKEN_USER, TokenUser};
use ::windows::Win32::System::Threading::{
    CreateMutexW, GetCurrentProcess, OpenProcessToken, ReleaseMutex, WaitForSingleObject,
};
use ::windows::core::{HSTRING, PWSTR};

use crate::warn;

/// The store the lock orders, as its messages name it.
pub(crate) const STORE: &str = "Credential Manager";
pub(crate) const NO_SHARED_NAME: &str = "This Windows user's id could not be read";

/// The shared mutex's name: one per Windows user.
pub(crate) fn shared_name() -> io::Result<String> {
    user_sid().map(|sid| format!("Global\\Tjommie-credman-{sid}"))
}

/// The cross-process lock: a named mutex.
pub(crate) type Named = Handle;

/// A kernel handle, closed on drop.
pub(crate) struct Handle(HANDLE);

// SAFETY: a kernel handle is not tied to the thread that opened it, and the calls made with it are thread-safe.
unsafe impl Send for Handle {}
// SAFETY: as above.
unsafe impl Sync for Handle {}

impl Handle {
    /// Creates or opens the named mutex without taking it.
    pub(crate) fn open(name: &str) -> io::Result<Self> {
        // SAFETY: creates or opens a named mutex without taking it; `Handle` closes it.
        unsafe { CreateMutexW(None, false, &HSTRING::from(name)) }
            .map(Handle)
            .map_err(io::Error::from)
    }

    /// Takes the mutex. One whose owner ended without releasing it ("abandoned") is ours too.
    pub(crate) fn hold(&self, wait: Duration) -> Option<Held<'_>> {
        let millis = u32::try_from(wait.as_millis()).unwrap_or(u32::MAX - 1);
        // SAFETY: the handle is open for as long as `self`.
        match unsafe { WaitForSingleObject(self.0, millis) } {
            WAIT_OBJECT_0 | WAIT_ABANDONED => Some(Held(self)),
            WAIT_TIMEOUT => {
                warn("The Credential Manager lock was not free in time.");
                None
            }
            _ => {
                let error = io::Error::last_os_error();
                warn(&format!(
                    "Waiting for the Credential Manager lock failed ({error})."
                ));
                None
            }
        }
    }
}

impl Drop for Handle {
    fn drop(&mut self) {
        // SAFETY: the handle came from a successful call and is closed only here.
        unsafe {
            let _ = CloseHandle(self.0);
        }
    }
}

/// The mutex, held by this thread; released on drop, also when the call panics.
pub(crate) struct Held<'a>(&'a Handle);

impl Drop for Held<'_> {
    fn drop(&mut self) {
        // SAFETY: this thread took the mutex in `hold`, and releases it once.
        unsafe {
            let _ = ReleaseMutex(self.0.0);
        }
    }
}

/// The SID of the user this process runs as, as text.
fn user_sid() -> io::Result<String> {
    let mut token = HANDLE::default();
    // SAFETY: the process pseudo handle needs no closing; the token is closed by `Handle`.
    unsafe { OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token)? };
    let token = Handle(token);
    let mut needed = 0;
    // SAFETY: with no buffer the call only says how large one must be (and fails, by design).
    let _ = unsafe { GetTokenInformation(token.0, TokenUser, None, 0, &mut needed) };
    // u64s, so that the TOKEN_USER at the start is aligned.
    let mut buffer = vec![0u64; (needed as usize).div_ceil(8).max(1)];
    // SAFETY: the buffer is at least `needed` bytes.
    unsafe {
        GetTokenInformation(
            token.0,
            TokenUser,
            Some(buffer.as_mut_ptr().cast()),
            needed,
            &mut needed,
        )?;
    }
    let mut text = PWSTR::null();
    // SAFETY: the buffer holds a TOKEN_USER whose SID points into it; the string is freed once with LocalFree.
    unsafe {
        let user = &*buffer.as_ptr().cast::<TOKEN_USER>();
        ConvertSidToStringSidW(user.User.Sid, &mut text)?;
        let sid = text.to_string().map_err(io::Error::other);
        LocalFree(Some(HLOCAL(text.0.cast())));
        sid
    }
}

/// A name no other test run uses.
#[cfg(test)]
pub(crate) fn test_name(label: &str) -> String {
    format!("Local\\Tjommie-credman-test-{}-{label}", std::process::id())
}

/// Something under `name` that makes opening it as the lock fail, as a name another account holds would: an event.
#[cfg(test)]
pub(crate) fn squat(name: &str) -> Handle {
    use ::windows::Win32::System::Threading::CreateEventW;
    // SAFETY: creates a named event, closed by `Handle`.
    Handle(unsafe { CreateEventW(None, false, false, &HSTRING::from(name)) }.expect("an event"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_shared_name_holds_this_users_sid() {
        assert!(user_sid().expect("a SID").starts_with("S-1-"));
        assert!(
            shared_name()
                .expect("a name")
                .starts_with("Global\\Tjommie-credman-S-1-")
        );
    }

    #[test]
    fn a_mutex_left_by_an_ended_owner_is_taken_over() {
        let name = test_name("abandoned");
        let _keeps_it_alive = Handle::open(&name).expect("a mutex");
        let owner = name.clone();
        std::thread::spawn(move || {
            let mutex = Handle::open(&owner).expect("a mutex");
            std::mem::forget(mutex.hold(crate::WAIT).expect("taken"));
        })
        .join()
        .expect("the owner ended");
        let mutex = Handle::open(&name).expect("a mutex");

        let held = mutex.hold(crate::WAIT);
        assert!(held.is_some(), "ours now");
        drop(held);
        let other = std::thread::scope(|scope| {
            scope
                .spawn(|| {
                    Handle::open(&name)
                        .expect("a mutex")
                        .hold(std::time::Duration::ZERO)
                        .is_some()
                })
                .join()
                .expect("the other thread")
        });
        assert!(other, "and released properly");
    }
}
