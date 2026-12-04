//! A Dock click (or opening the app again from Finder or Launchpad) on a Mac app that still has a window up (plan
//! 0.7.C1).
//!
//! AppKit tells only the app's delegate, as `applicationShouldHandleReopen:hasVisibleWindows:` with yes. GPUI's
//! delegate passes on only the no case (gpui-pre-macos 0.3.12, `platform.rs`, `should_handle_reopen`:
//! `if !has_open_windows`), GPUI offers no other way to hear it, and AppKit posts no notification for it (an app that
//! is already active does not even activate again). A handler of our own for the reopen Apple event would replace
//! AppKit's, and with it GPUI's `on_reopen`. So that one method of the delegate's class is wrapped: its own
//! implementation still runs first, with the same arguments, and its answer is still the one AppKit gets.

use std::sync::OnceLock;

use objc2::rc::Retained;
use objc2::runtime::{AnyObject, Bool, Imp, Sel};
use objc2::{MainThreadMarker, class, msg_send, sel};

/// `applicationShouldHandleReopen:hasVisibleWindows:` as the C function the Objective-C runtime calls: `self`, `_cmd`,
/// the `NSApplication` and the flag, answering a `BOOL`.
type ShouldReopen = unsafe extern "C-unwind" fn(&AnyObject, Sel, *mut AnyObject, Bool) -> Bool;

struct Watch {
    /// The implementation that was wrapped.
    own: ShouldReopen,
    reopened: Box<dyn Fn() + Send + Sync>,
}

/// One a process, as there is one app delegate; never taken back.
static WATCH: OnceLock<Watch> = OnceLock::new();

/// Calls `reopened`, on the main thread, each time AppKit asks the running app to reopen while a window of it is up.
/// Main thread only, once the app's delegate is set (GPUI sets it before the app's first callback); once a process.
pub fn watch(reopened: impl Fn() + Send + Sync + 'static) -> Result<(), String> {
    if MainThreadMarker::new().is_none() {
        return Err("only the main thread may ask for the app's delegate".to_owned());
    }
    // SAFETY: on the main thread, checked above. `sharedApplication` gives the app and `delegate` its delegate or nil,
    // both retained here only for this call.
    let delegate: Option<Retained<AnyObject>> = unsafe {
        let app: Retained<AnyObject> = msg_send![class!(NSApplication), sharedApplication];
        msg_send![&*app, delegate]
    };
    let Some(delegate) = delegate else {
        return Err("the app has no delegate".to_owned());
    };
    // SAFETY: the app's delegate answers this AppKit delegate method with AppKit's signature, as AppKit calls it so
    // (GPUI declares it with that signature).
    unsafe { wrap(&delegate, reopened) }
}

/// Wraps the `applicationShouldHandleReopen:hasVisibleWindows:` of `delegate`'s class, as `watch` does to the app's
/// own delegate.
///
/// # Safety
///
/// Should `delegate`'s class implement that selector, it must do so as `NSApplicationDelegate` declares it: given the
/// app and a `BOOL`, answering a `BOOL`.
pub unsafe fn wrap(
    delegate: &AnyObject,
    reopened: impl Fn() + Send + Sync + 'static,
) -> Result<(), String> {
    let class = delegate.class();
    let asked = sel!(applicationShouldHandleReopen:hasVisibleWindows:);
    // The class's own method only: an inherited one is its superclass's, which other classes use too.
    let methods = class.instance_methods();
    let Some(method) = methods.iter().find(|method| method.name() == asked) else {
        return Err(format!(
            "{} does not answer a reopen itself",
            class.name().to_string_lossy()
        ));
    };
    // SAFETY: the caller's promise: an implementation of this selector takes `self`, `_cmd`, the app and a `BOOL` and
    // answers a `BOOL`, which is `ShouldReopen`.
    let own = unsafe { std::mem::transmute::<Imp, ShouldReopen>(method.implementation()) };
    // Kept before the method is taken over: the replacement finds it there.
    let watch = Watch {
        own,
        reopened: Box::new(reopened),
    };
    if WATCH.set(watch).is_err() {
        return Err("a reopen is watched already".to_owned());
    }
    // SAFETY: `should_reopen` has the signature of the implementation it replaces, is safe on whatever thread asks
    // (`Watch` is `Send` and `Sync`), calls that implementation with the same arguments and answers what it answered.
    // The class is never unregistered, and `WATCH` lives as long as the process, so the pointers stay good.
    unsafe {
        method.set_implementation(std::mem::transmute::<ShouldReopen, Imp>(should_reopen));
    }
    Ok(())
}

/// The wrapped method.
///
/// # Safety
///
/// Called as the implementation of `applicationShouldHandleReopen:hasVisibleWindows:` it replaced would be.
unsafe extern "C-unwind" fn should_reopen(
    delegate: &AnyObject,
    command: Sel,
    app: *mut AnyObject,
    has_visible_windows: Bool,
) -> Bool {
    let Some(watch) = WATCH.get() else {
        // `WATCH` is set before the method is taken over, so there always is one; AppKit's own default if not.
        return Bool::YES;
    };
    // SAFETY: the implementation this one replaced, given what its caller gave.
    let answer = unsafe { (watch.own)(delegate, command, app, has_visible_windows) };
    // With no window up the delegate passes the reopen on itself. A panic must not unwind into AppKit.
    if has_visible_windows.as_bool() && crate::crash::catching(|| (watch.reopened)()).is_err() {
        log::error!("What follows a reopen of the app panicked.");
    }
    answer
}

#[cfg(test)]
mod tests {
    use std::sync::OnceLock;
    use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

    use objc2::rc::Retained;
    use objc2::runtime::{AnyClass, AnyObject, Bool, ClassBuilder, NSObject, Sel};
    use objc2::{ClassType, msg_send, sel};

    use super::{watch, wrap};

    /// How often the delegate's own implementation was asked, with a window up and with none.
    static OWN_UP: AtomicUsize = AtomicUsize::new(0);
    static OWN_NONE: AtomicUsize = AtomicUsize::new(0);

    /// The delegate's own answer: no, so that it shows when it is passed on.
    extern "C-unwind" fn own_answer(_: &AnyObject, _: Sel, _: *mut AnyObject, up: Bool) -> Bool {
        let asked = if up.as_bool() { &OWN_UP } else { &OWN_NONE };
        asked.fetch_add(1, Ordering::SeqCst);
        Bool::NO
    }

    /// A delegate class that answers a reopen itself, as GPUI's does.
    fn answering() -> &'static AnyClass {
        static CLASS: OnceLock<&'static AnyClass> = OnceLock::new();
        CLASS.get_or_init(|| {
            let mut class = ClassBuilder::new(c"TjommieReopenTestDelegate", NSObject::class())
                .expect("a class name of this test's own");
            // SAFETY: the signature AppKit gives `applicationShouldHandleReopen:hasVisibleWindows:`.
            unsafe {
                class.add_method(
                    sel!(applicationShouldHandleReopen:hasVisibleWindows:),
                    own_answer as extern "C-unwind" fn(_, _, _, _) -> _,
                );
            }
            class.register()
        })
    }

    /// A class that only inherits the answer.
    fn inheriting() -> &'static AnyClass {
        ClassBuilder::new(c"TjommieReopenInheritingTestDelegate", answering())
            .expect("a class name of this test's own")
            .register()
    }

    fn new(class: &AnyClass) -> Retained<AnyObject> {
        // SAFETY: both are NSObject subclasses, whose `new` this is.
        unsafe { msg_send![class, new] }
    }

    /// `wrap` for a delegate made here.
    fn wrap_here(
        delegate: &AnyObject,
        reopened: impl Fn() + Send + Sync + 'static,
    ) -> Result<(), String> {
        // SAFETY: the classes made here answer with AppKit's signature, or not at all.
        unsafe { wrap(delegate, reopened) }
    }

    /// Asks as AppKit does.
    fn ask(delegate: &AnyObject, up: bool) -> bool {
        let app: *mut AnyObject = std::ptr::null_mut();
        // SAFETY: the delegate's class implements or inherits the method, with this signature; it does not read the app.
        let answer: Bool = unsafe {
            msg_send![delegate, applicationShouldHandleReopen: app, hasVisibleWindows: Bool::new(up)]
        };
        answer.as_bool()
    }

    /// Plan 0.7.C1 follow-up. One test, since a process watches one delegate: a class that does not answer a reopen
    /// itself is refused and stays as it was; a watched one still runs its own answer first and gives that answer; the
    /// watcher hears the reopen with a window up and only that one (GPUI passes on the other); a panic in the watcher
    /// stays out of AppKit; and a second watch is refused without wrapping twice.
    #[test]
    fn a_reopen_with_a_window_up_is_heard_after_the_delegates_own_answer() {
        let off_main = std::thread::spawn(|| watch(|| {})).join().unwrap();
        assert!(
            off_main.is_err_and(|error| error.contains("main thread")),
            "watched off the main thread"
        );

        assert!(
            wrap_here(&new(NSObject::class()), || {}).is_err(),
            "a class with no answer was watched"
        );
        let inherited = inheriting();
        assert!(
            wrap_here(&new(inherited), || {}).is_err(),
            "an inherited answer is the superclass's, and must not be replaced"
        );

        static HEARD: AtomicUsize = AtomicUsize::new(0);
        static OWN_BEFORE_HEARD: AtomicUsize = AtomicUsize::new(0);
        static PANIC: AtomicBool = AtomicBool::new(false);
        let delegate = new(answering());
        wrap_here(&delegate, || {
            OWN_BEFORE_HEARD.store(OWN_UP.load(Ordering::SeqCst), Ordering::SeqCst);
            HEARD.fetch_add(1, Ordering::SeqCst);
            if PANIC.load(Ordering::SeqCst) {
                panic!("a planted panic in the watcher");
            }
        })
        .unwrap();

        assert!(!ask(&delegate, true), "the delegate's own answer is given");
        assert_eq!(
            OWN_UP.load(Ordering::SeqCst),
            1,
            "its own implementation runs"
        );
        assert_eq!(HEARD.load(Ordering::SeqCst), 1, "the reopen was not heard");
        assert_eq!(
            OWN_BEFORE_HEARD.load(Ordering::SeqCst),
            1,
            "the delegate's own implementation runs first"
        );

        assert!(!ask(&delegate, false));
        assert_eq!(OWN_NONE.load(Ordering::SeqCst), 1);
        assert_eq!(
            HEARD.load(Ordering::SeqCst),
            1,
            "a reopen with no window up is the delegate's alone"
        );

        PANIC.store(true, Ordering::SeqCst);
        assert!(
            !ask(&delegate, true),
            "the answer survives a watcher's panic"
        );
        assert_eq!(HEARD.load(Ordering::SeqCst), 2);
        PANIC.store(false, Ordering::SeqCst);

        assert!(wrap_here(&delegate, || {}).is_err(), "watched twice");
        assert!(!ask(&delegate, true));
        assert_eq!(OWN_UP.load(Ordering::SeqCst), 3, "wrapped twice");
        assert_eq!(HEARD.load(Ordering::SeqCst), 3);
    }
}
