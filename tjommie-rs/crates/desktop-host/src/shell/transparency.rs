//! macOS's Reduce transparency and Increase contrast (System Settings, Accessibility, Display), which the Kiln theme
//! follows (plan Track K, TK.3): with either on, Kiln shows its solid fills over an opaque window. Read only. Windows has
//! no Kiln (owner decision), so there it is never asked for.

/// Whether macOS asks apps for less transparency: Reduce transparency or Increase contrast is on.
#[cfg(target_os = "macos")]
pub fn reduced() -> bool {
    let workspace = objc2_app_kit::NSWorkspace::sharedWorkspace();
    workspace.accessibilityDisplayShouldReduceTransparency()
        || workspace.accessibilityDisplayShouldIncreaseContrast()
}

/// Elsewhere there is no Kiln, so nothing to make solid.
#[cfg(not(target_os = "macos"))]
pub fn reduced() -> bool {
    false
}

#[cfg(target_os = "macos")]
pub use mac::{Watcher, watch};

#[cfg(target_os = "macos")]
mod mac {
    use std::ptr::NonNull;

    use block2::RcBlock;
    use objc2::rc::Retained;
    use objc2::runtime::{AnyObject, NSObjectProtocol, ProtocolObject};
    use objc2_app_kit::{NSWorkspace, NSWorkspaceAccessibilityDisplayOptionsDidChangeNotification};
    use objc2_foundation::{NSNotification, NSNotificationCenter};

    /// Hears macOS's accessibility display options change; dropping it stops the calls.
    pub struct Watcher {
        center: Retained<NSNotificationCenter>,
        observer: Retained<ProtocolObject<dyn NSObjectProtocol>>,
    }

    impl Drop for Watcher {
        fn drop(&mut self) {
            let observer: &AnyObject = self.observer.as_ref();
            // SAFETY: `observer` is what this center returned when the block was added.
            unsafe { self.center.removeObserver(observer) };
        }
    }

    /// Calls `changed` with `reduced()` each time macOS posts that its accessibility display options changed (Reduce
    /// transparency, Increase contrast and the rest share the notice), on the thread that posts it.
    pub fn watch(changed: impl Fn(bool) + Send + Sync + 'static) -> Watcher {
        let center = NSWorkspace::sharedWorkspace().notificationCenter();
        let block = RcBlock::new(move |_: NonNull<NSNotification>| changed(super::reduced()));
        // SAFETY: AppKit's notice name, an extern static it defines; no object filter; no queue, so the block runs on the
        // posting thread, which `changed` may be called on (it is Send and Sync).
        let observer = unsafe {
            center.addObserverForName_object_queue_usingBlock(
                Some(NSWorkspaceAccessibilityDisplayOptionsDidChangeNotification),
                None,
                None,
                &block,
            )
        };
        Watcher { center, observer }
    }

    #[cfg(test)]
    mod tests {
        use std::sync::mpsc;

        use objc2_app_kit::{
            NSWorkspace, NSWorkspaceAccessibilityDisplayOptionsDidChangeNotification,
        };

        use super::{super::reduced, watch};

        /// What macOS does when the setting changes, posted here: the notice, on this thread.
        fn post() {
            let center = NSWorkspace::sharedWorkspace().notificationCenter();
            // SAFETY: AppKit's notice name, an extern static it defines; no object.
            unsafe {
                center.postNotificationName_object(
                    NSWorkspaceAccessibilityDisplayOptionsDidChangeNotification,
                    None,
                )
            };
        }

        /// Plan Track K, TK.3: the watcher hears macOS's notice and reports the setting as it is then; dropped, it hears
        /// nothing more.
        #[test]
        fn the_watcher_hears_the_display_options_change_until_it_drops() {
            let (heard, hears) = mpsc::channel();
            let watcher = watch(move |less| {
                let _ = heard.send(less);
            });
            post();
            assert_eq!(hears.try_recv(), Ok(reduced()));
            drop(watcher);
            post();
            assert!(hears.try_recv().is_err(), "heard after it dropped");
        }
    }
}
