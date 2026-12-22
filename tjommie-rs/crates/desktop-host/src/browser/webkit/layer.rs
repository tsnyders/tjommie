//! The page's own layer, shown live in the desktop's panel (plan B3, B3-0 verdict variant A). The helper exports the
//! `WKWebView`'s layer through a CoreAnimation context on the window server's main connection
//! (`+[CAContext contextWithCGSConnection:options:]`); the desktop hosts that context's id in a `CALayerHost`. Every
//! call here is private and reached through the runtime: a missing one gives `None`, and the desktop falls back to the
//! picture stream.

use std::ffi::CStr;

use objc2::msg_send;
use objc2::rc::Retained;
use objc2::runtime::{AnyClass, AnyObject, Imp, Sel};
use objc2_app_kit::NSView;
use objc2_foundation::NSDictionary;

/// The spare: a remote context (`+[CAContext remoteContextWithOptions:]`) instead of one on the main connection
/// (B3-0 variant B). Off; flip it only if variant A stops working on a later macOS.
const REMOTE_CONTEXT: bool = false;

type GetU32 = unsafe extern "C-unwind" fn(*const AnyObject, Sel) -> u32;
type CtxCgs =
    unsafe extern "C-unwind" fn(*const AnyClass, Sel, u32, *const AnyObject) -> *mut AnyObject;
type CtxRemote =
    unsafe extern "C-unwind" fn(*const AnyClass, Sel, *const AnyObject) -> *mut AnyObject;

fn class_imp(class: &AnyClass, name: &CStr) -> Option<Imp> {
    class
        .class_method(Sel::register(name))
        .map(objc2::runtime::Method::implementation)
}

pub(super) fn inst_imp(object: &AnyObject, name: &CStr) -> Option<Imp> {
    object
        .class()
        .instance_method(Sel::register(name))
        .map(objc2::runtime::Method::implementation)
}

/// `CGSMainConnectionID()`, found with `dlsym`, never linked by name.
fn main_connection() -> Option<u32> {
    // SAFETY: a lookup of a C symbol by a NUL-terminated name.
    let symbol = unsafe { libc::dlsym(libc::RTLD_DEFAULT, c"CGSMainConnectionID".as_ptr()) };
    if symbol.is_null() {
        return None;
    }
    // SAFETY: `CGSMainConnectionID` takes nothing and returns the connection id.
    let call =
        unsafe { std::mem::transmute::<*mut libc::c_void, unsafe extern "C" fn() -> u32>(symbol) };
    // SAFETY: as above.
    Some(unsafe { call() })
}

fn make_context() -> Option<Retained<AnyObject>> {
    let class = AnyClass::get(c"CAContext")?;
    let options = NSDictionary::<AnyObject, AnyObject>::new();
    let options = Retained::as_ptr(&options).cast::<AnyObject>();
    let raw = if REMOTE_CONTEXT {
        let name = c"remoteContextWithOptions:";
        // SAFETY: the method's real signature is `+(id)remoteContextWithOptions:(NSDictionary *)`.
        let call = unsafe { std::mem::transmute::<Imp, CtxRemote>(class_imp(class, name)?) };
        // SAFETY: a class method called with its own class, selector and a valid dictionary.
        unsafe { call(class, Sel::register(name), options) }
    } else {
        let name = c"contextWithCGSConnection:options:";
        // SAFETY: the method's real signature is `+(id)contextWithCGSConnection:(uint32_t)options:(NSDictionary *)`.
        let call = unsafe { std::mem::transmute::<Imp, CtxCgs>(class_imp(class, name)?) };
        let connection = main_connection()?;
        // SAFETY: as above.
        unsafe { call(class, Sel::register(name), connection, options) }
    };
    // SAFETY: an autoreleased object or nil, retained here.
    unsafe { Retained::retain(raw) }
}

fn context_id(context: &AnyObject) -> Option<u32> {
    let name = c"contextId";
    // SAFETY: `-(uint32_t)contextId`.
    let call = unsafe { std::mem::transmute::<Imp, GetU32>(inst_imp(context, name)?) };
    // SAFETY: an instance method called on its own object.
    Some(unsafe { call(context, Sel::register(name)) })
}

/// Runs `change` with CoreAnimation's implicit animations off.
pub(super) fn no_animation(change: impl FnOnce()) {
    let Some(transaction) = AnyClass::get(c"CATransaction") else {
        change();
        return;
    };
    // SAFETY: public CATransaction class methods, on the main thread.
    unsafe {
        let _: () = msg_send![transaction, begin];
        let _: () = msg_send![transaction, setDisableActions: true];
    }
    change();
    // SAFETY: as above.
    let _: () = unsafe { msg_send![transaction, commit] };
}

pub(super) fn layer_of(view: &NSView) -> Option<Retained<AnyObject>> {
    // SAFETY: `-[NSView layer]`.
    unsafe { msg_send![view, layer] }
}

/// A page's exported context. It lives as long as the page; its id stays the same while the page does.
pub(super) struct Export {
    context: Retained<AnyObject>,
    pub(super) id: u32,
}

impl Export {
    /// Exports `view`'s own layer. `None` when a private call is missing or the view has no layer yet.
    pub(super) fn new(view: &NSView) -> Option<Self> {
        let layer = layer_of(view)?;
        let context = make_context()?;
        let id = context_id(&context).filter(|id| *id != 0)?;
        // SAFETY: `-[CAContext setLayer:]` with a live layer, on the main thread.
        no_animation(|| unsafe {
            let _: () = msg_send![&*context, setLayer: &*layer];
        });
        Some(Self { context, id })
    }

    /// Gives the context `view`'s layer again when WebKit replaced it (a new document, a reload after a crash);
    /// `true` when it did.
    pub(super) fn follow(&self, view: &NSView) -> bool {
        let Some(want) = layer_of(view) else {
            return false;
        };
        // SAFETY: `-[CAContext layer]`.
        let has: Option<Retained<AnyObject>> = unsafe { msg_send![&*self.context, layer] };
        if has.is_some_and(|has| Retained::as_ptr(&has) == Retained::as_ptr(&want)) {
            return false;
        }
        // SAFETY: as in `new`.
        no_animation(|| unsafe {
            let _: () = msg_send![&*self.context, setLayer: &*want];
        });
        true
    }
}

impl Drop for Export {
    fn drop(&mut self) {
        let none: Option<&AnyObject> = None;
        // SAFETY: lets go of the layer before the context goes.
        let _: () = unsafe { msg_send![&*self.context, setLayer: none] };
    }
}
