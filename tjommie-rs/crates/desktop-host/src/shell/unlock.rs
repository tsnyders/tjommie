//! Touch ID, or the Mac's password, for the window of a Mac that runs its own agents (macOS plan M3, the owner's "auth that
//! isn't annoying"): LocalAuthentication's device-owner policy, and the moments macOS says the owner stepped away (the Mac
//! sleeps, its screens sleep, or another user takes the session), after which the window asks again. It guards the window
//! on this Mac only: the daemon and its agents keep running, and paired devices reach them as before.

#[cfg(target_os = "macos")]
pub use mac::{Watcher, ask, watch_away};

#[cfg(target_os = "macos")]
mod mac {
    use std::ptr::NonNull;
    use std::sync::Mutex;

    use block2::RcBlock;
    use objc2::rc::Retained;
    use objc2::runtime::{AnyObject, Bool, NSObjectProtocol, ProtocolObject};
    use objc2_app_kit::{
        NSWorkspace, NSWorkspaceScreensDidSleepNotification,
        NSWorkspaceSessionDidResignActiveNotification, NSWorkspaceWillSleepNotification,
    };
    use objc2_foundation::{NSError, NSNotification, NSNotificationCenter, NSString};
    use objc2_local_authentication::{LAContext, LAPolicy};

    /// Asks macOS for the owner: Touch ID where the Mac has it, else (or after failed touches) the login password.
    /// `answer` gets `true` once the owner is confirmed, `false` when they cancel or it can't be asked; macOS calls it on a
    /// thread of its own.
    pub fn ask(reason: &str, answer: impl FnOnce(bool) + Send + 'static) {
        let answer = Mutex::new(Some(answer));
        let reply = RcBlock::new(move |confirmed: Bool, _: *mut NSError| {
            let taken = answer.lock().ok().and_then(|mut answer| answer.take());
            if let Some(answer) = taken {
                answer(confirmed.as_bool());
            }
        });
        // SAFETY: a fresh context, a policy macOS defines, a live reason and a reply block it copies before returning.
        unsafe {
            let context = LAContext::new();
            context.evaluatePolicy_localizedReason_reply(
                LAPolicy::DeviceOwnerAuthentication,
                &NSString::from_str(reason),
                &reply,
            );
        }
    }

    /// Hears the owner step away; dropping it stops the calls.
    pub struct Watcher {
        center: Retained<NSNotificationCenter>,
        observers: Vec<Retained<ProtocolObject<dyn NSObjectProtocol>>>,
    }

    impl Drop for Watcher {
        fn drop(&mut self) {
            for observer in &self.observers {
                let observer: &AnyObject = observer.as_ref();
                // SAFETY: `observer` is what this center returned when its block was added.
                unsafe { self.center.removeObserver(observer) };
            }
        }
    }

    /// Calls `away` when the Mac is about to sleep, its screens sleep (which locks a Mac that asks for its password), or
    /// another user takes the session, on the thread that posts the notice.
    pub fn watch_away(away: impl Fn() + Send + Sync + 'static) -> Watcher {
        let center = NSWorkspace::sharedWorkspace().notificationCenter();
        let away = std::sync::Arc::new(away);
        // SAFETY: AppKit's notice names, extern statics it defines.
        let names = unsafe {
            [
                NSWorkspaceWillSleepNotification,
                NSWorkspaceScreensDidSleepNotification,
                NSWorkspaceSessionDidResignActiveNotification,
            ]
        };
        let observers = names
            .into_iter()
            .map(|name| {
                let away = away.clone();
                let block = RcBlock::new(move |_: NonNull<NSNotification>| away());
                // SAFETY: no object filter and no queue, so the block runs on the posting thread, which `away` allows.
                unsafe {
                    center.addObserverForName_object_queue_usingBlock(
                        Some(name),
                        None,
                        None,
                        &block,
                    )
                }
            })
            .collect();
        Watcher { center, observers }
    }

    #[cfg(test)]
    mod tests {
        use std::sync::mpsc;

        use objc2_app_kit::{NSWorkspace, NSWorkspaceScreensDidSleepNotification};

        use super::watch_away;

        /// The window locks again when the screens sleep; a dropped watcher hears nothing more.
        #[test]
        fn the_watcher_hears_the_screens_sleep_until_it_drops() {
            let post = || {
                let center = NSWorkspace::sharedWorkspace().notificationCenter();
                // SAFETY: AppKit's notice name; no object.
                unsafe {
                    center.postNotificationName_object(NSWorkspaceScreensDidSleepNotification, None)
                };
            };
            let (heard, hears) = mpsc::channel();
            let watcher = watch_away(move || {
                let _ = heard.send(());
            });
            post();
            assert_eq!(hears.try_recv(), Ok(()));
            drop(watcher);
            post();
            assert!(hears.try_recv().is_err(), "heard after it dropped");
        }
    }
}
