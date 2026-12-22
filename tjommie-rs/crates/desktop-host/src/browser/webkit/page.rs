//! One agent page in the helper: a `WKWebView` in its own invisible window, in its bot's data store (plan B1). Pages
//! live in a main-thread registry keyed by the desktop's page id; a caller clones the `Rc` out before calling WebKit,
//! so a delegate callback that runs inside that call can look the page up again.

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::path::PathBuf;
use std::rc::Rc;
use std::time::Duration;

use block2::{DynBlock, RcBlock};
use futures::future::{Either, select};
use objc2::rc::{Retained, autoreleasepool};
use objc2::runtime::{AnyObject, Bool, NSObject, ProtocolObject};
use objc2::{
    DefinedClass as _, MainThreadMarker, MainThreadOnly, Message as _, define_class, msg_send,
};
use objc2_app_kit::{
    NSAppearance, NSAppearanceCustomization, NSAppearanceNameAqua, NSAppearanceNameDarkAqua,
    NSBitmapImageFileType, NSBitmapImageRep, NSImage, NSView, NSWindow,
};
use objc2_foundation::{
    NSArray, NSData, NSDictionary, NSError, NSHTTPURLResponse, NSNumber, NSObjectProtocol, NSPoint,
    NSRect, NSSize, NSString, NSURL, NSURLRequest, NSURLResponse, NSUUID,
};
use objc2_web_kit::{
    WKContentWorld, WKDownload, WKDownloadDelegate, WKFrameInfo, WKInactiveSchedulingPolicy,
    WKMediaCaptureType, WKNavigation, WKNavigationAction, WKNavigationActionPolicy,
    WKNavigationDelegate, WKNavigationResponse, WKNavigationResponsePolicy, WKOpenPanelParameters,
    WKPermissionDecision, WKScriptMessage, WKScriptMessageHandler, WKSecurityOrigin,
    WKSnapshotConfiguration, WKUIDelegate, WKUserContentController, WKUserScript,
    WKUserScriptInjectionTime, WKWebView, WKWebViewConfiguration, WKWebsiteDataStore,
    WKWindowFeatures,
};
use serde::Deserialize;

use super::wire::{FromHelper, Nav, PageNeed, Viewport};
use super::{layer, recorder, rt, spi, window};
use crate::browser::{downloads, policy};

/// How long a navigation may take before the caller gets "still loading" (`false` from `navigate` only on failure).
const NAVIGATION_WAIT: Duration = Duration::from_secs(15);
/// As on Chrome: a navigation ends on its load event, or this long after its document is parsed while slow
/// resources (ads, trackers) still load.
const LOAD_GRACE: Duration = Duration::from_secs(3);
/// The same end for a page WebKit never says was parsed: this long after its document commits.
const COMMIT_GRACE: Duration = Duration::from_secs(8);
/// How long a finished navigation waits for the document's title, and for its cookies to reach the disk.
const TITLE_WAIT: Duration = Duration::from_secs(2);
const COOKIE_WAIT: Duration = Duration::from_secs(1);
/// The script message handler every binding posts to.
const BINDING_HANDLER: &str = "tjBinding";
/// The page side of the DOM shim (plan B2), installed at document start in every frame before any other script.
pub(super) const DOM_JS: &str = include_str!("dom.js");
/// The isolated world a private login's script runs in: the page's own scripts cannot see into it.
const PRIVATE_WORLD: &str = "Tjommie private login";
/// The largest window a full-page capture or a device-metrics override may ask for, in points.
pub(super) const LARGEST: u32 = 16000;

thread_local! {
    static PAGES: RefCell<HashMap<String, Rc<Page>>> = RefCell::new(HashMap::new());
    /// WebContent processes of pages that closed: the process check (plan B1) watches them die.
    static CLOSED_PIDS: RefCell<Vec<i32>> = const { RefCell::new(Vec::new()) };
}

pub(super) fn get(id: &str) -> Option<Rc<Page>> {
    PAGES.with_borrow(|pages| pages.get(id).cloned())
}

pub(super) fn all() -> Vec<Rc<Page>> {
    PAGES.with_borrow(|pages| pages.values().cloned().collect())
}

pub(super) fn remove(id: &str) -> Option<Rc<Page>> {
    PAGES.with_borrow_mut(|pages| pages.remove(id))
}

/// Closed pages' WebContent processes that are still alive (each is checked with `kill(pid, 0)`).
pub(super) fn strays() -> Vec<i32> {
    let open: Vec<i32> = all().iter().filter_map(|page| page.pid()).collect();
    CLOSED_PIDS.with_borrow_mut(|closed| {
        // SAFETY: signal 0 only checks that the process exists.
        closed.retain(|pid| !open.contains(pid) && unsafe { libc::kill(*pid, 0) } == 0);
        closed.clone()
    })
}

/// The completion handler WebKit gave for a file chooser held for the tools.
type ChooserDone = RcBlock<dyn Fn(*mut NSArray<NSURL>)>;

/// A JavaScript dialog the page is blocked on, held until the bot or the person answers it.
enum Held {
    Alert(RcBlock<dyn Fn()>),
    Confirm(RcBlock<dyn Fn(Bool)>),
    Prompt(RcBlock<dyn Fn(*mut NSString)>),
}

pub(super) struct Page {
    pub(super) id: String,
    pub(super) view: Retained<WKWebView>,
    window: Retained<NSWindow>,
    pub(super) viewport: Cell<Viewport>,
    /// The size before `Emulation.setDeviceMetricsOverride`, restored when the override is cleared.
    saved: Cell<Option<Viewport>>,
    /// Main-frame documents committed so far: the frame id of `Page.getFrameTree`.
    documents: Cell<u64>,
    /// `Runtime.enable` and `Network.enable` are on: the page's console and network events are passed on.
    pub(super) runtime_on: Cell<bool>,
    pub(super) network_on: Cell<bool>,
    /// `Page.setInterceptFileChooserDialog`: a file chooser is held for the tools instead of cancelled.
    pub(super) intercept: Cell<bool>,
    chooser: RefCell<Option<ChooserDone>>,
    dialog: RefCell<Option<Held>>,
    /// The bot's home folder: downloads are saved in its `browser-files` folder (`downloads::target`).
    pub(super) home: RefCell<Option<PathBuf>>,
    /// The window's content view, holding `view`.
    holder: Retained<NSView>,
    /// The page's layer as the desktop's panel shows it (B3); made at the first `place`.
    export: RefCell<Option<layer::Export>>,
    /// Where the panel last placed the page (Cocoa global points).
    placed: Cell<Option<NSRect>>,
    /// "Open in window" is showing the page's window to the person.
    in_window: Cell<bool>,
    /// The page's need, kept while "Open in window" overrides it.
    need: Cell<PageNeed>,
    /// The CSS cursor last sent to the desktop.
    pub(super) cursor: RefCell<String>,
    /// A cursor question is on its way to the page.
    pub(super) cursor_asking: Cell<bool>,
    pid: Cell<i32>,
    waiters: RefCell<Vec<(usize, futures::channel::oneshot::Sender<bool>)>>,
    /// The main-frame navigation under way or last seen (its `WKNavigation` address), and a count that moves on at
    /// each start and commit; the count whose load was last reported to the desktop.
    current: Cell<usize>,
    generation: Cell<u64>,
    reported: Cell<u64>,
    /// `Page.addScriptToEvaluateOnNewDocument` scripts, by identifier, in the order they were added.
    scripts: RefCell<Vec<(String, String)>>,
    next_script: Cell<u64>,
    /// The synthetic mouse's last position and held buttons, for moves and drags.
    pub(super) mouse: Cell<(f64, f64, usize)>,
    _delegate: Retained<NavDelegate>,
    _handler: Retained<BindingHandler>,
    _ui: Retained<UiDelegate>,
    downloads: Retained<DownloadDelegate>,
    _mirror: Retained<recorder::MirrorHandler>,
}

impl Page {
    /// Makes the page and registers it; it shows nothing until a need is set.
    pub(super) fn open(
        mtm: MainThreadMarker,
        id: &str,
        store: &str,
        viewport: Viewport,
    ) -> Result<Rc<Self>, String> {
        let uuid = NSUUID::from_string(&NSString::from_str(store))
            .ok_or_else(|| format!("{store} is not a data store id"))?;
        let delegate = NavDelegate::new(mtm, id);
        let handler = BindingHandler::new(mtm, id);
        let ui = UiDelegate::new(mtm, id);
        let downloads = DownloadDelegate::new(mtm, id);
        // SAFETY: main-thread WebKit set-up, each object fully initialised before it is passed on.
        let (view, mirror) = unsafe {
            let config = WKWebViewConfiguration::new(mtm);
            config
                .preferences()
                .setInactiveSchedulingPolicy(WKInactiveSchedulingPolicy::None);
            config.setWebsiteDataStore(&WKWebsiteDataStore::dataStoreForIdentifier(&uuid, mtm));
            config
                .userContentController()
                .addScriptMessageHandler_contentWorld_name(
                    ProtocolObject::from_ref(&*handler),
                    &WKContentWorld::pageWorld(mtm),
                    &NSString::from_str(BINDING_HANDLER),
                );
            let mirror = recorder::attach(mtm, &config.userContentController(), id, store);
            let size = NSSize::new(f64::from(viewport.width), f64::from(viewport.height));
            let rect = NSRect::new(NSPoint::new(0.0, 0.0), size);
            let view = WKWebView::initWithFrame_configuration(WKWebView::alloc(mtm), rect, &config);
            view.setNavigationDelegate(Some(ProtocolObject::from_ref(&*delegate)));
            view.setUIDelegate(Some(ProtocolObject::from_ref(&*ui)));
            (view, mirror)
        };
        let (window, holder) = window::make(mtm, id, &view, viewport);
        let page = Rc::new(Self {
            id: id.to_owned(),
            view,
            window,
            viewport: Cell::new(viewport),
            saved: Cell::new(None),
            documents: Cell::new(1),
            runtime_on: Cell::new(false),
            network_on: Cell::new(false),
            intercept: Cell::new(false),
            chooser: RefCell::new(None),
            dialog: RefCell::new(None),
            home: RefCell::new(None),
            holder,
            export: RefCell::new(None),
            placed: Cell::new(None),
            in_window: Cell::new(false),
            need: Cell::new(PageNeed::None),
            cursor: RefCell::new(String::new()),
            cursor_asking: Cell::new(false),
            pid: Cell::new(0),
            waiters: RefCell::new(Vec::new()),
            current: Cell::new(0),
            generation: Cell::new(0),
            reported: Cell::new(0),
            scripts: RefCell::new(Vec::new()),
            next_script: Cell::new(1),
            mouse: Cell::new((0.0, 0.0, 0)),
            _delegate: delegate,
            _handler: handler,
            _ui: ui,
            downloads,
            _mirror: mirror,
        });
        page.install_script(DOM_JS);
        PAGES.with_borrow_mut(|pages| pages.insert(id.to_owned(), page.clone()));
        Ok(page)
    }

    /// The main frame's id: it changes with each committed document.
    pub(super) fn frame_id(&self) -> String {
        format!("frame-{}", self.documents.get())
    }

    /// Gives the page a new size (an emulated device or a full-page capture), keeping its window's origin.
    pub(super) fn resize(&self, viewport: Viewport) {
        self.viewport.set(viewport);
        self.window.setContentSize(NSSize::new(
            f64::from(viewport.width),
            f64::from(viewport.height),
        ));
    }

    /// An emulated device size; the first override keeps the size to go back to.
    pub(super) fn override_size(&self, viewport: Viewport) {
        if self.saved.get().is_none() {
            self.saved.set(Some(self.viewport.get()));
        }
        self.resize(viewport);
    }

    /// Ends a device size override.
    pub(super) fn clear_size(&self) {
        if let Some(viewport) = self.saved.take() {
            self.resize(viewport);
        }
    }

    /// `print`, `screen` or the default (`""`) media type, and a `light`, `dark` or the system's (`""`) colour scheme.
    pub(super) fn emulate_media(&self, media: &str, scheme: &str) {
        let media = (!media.is_empty()).then(|| NSString::from_str(media));
        // SAFETY: main-thread WebKit call.
        unsafe { self.view.setMediaType(media.as_deref()) };
        // SAFETY: the appearance names are AppKit's own constants.
        let name = unsafe {
            match scheme {
                "dark" => Some(NSAppearanceNameDarkAqua),
                "light" => Some(NSAppearanceNameAqua),
                _ => None,
            }
        };
        let appearance = name.and_then(NSAppearance::appearanceNamed);
        self.view.setAppearance(appearance.as_deref());
    }

    fn hold_dialog(&self, held: Held) {
        // A second dialog cannot open while one is held; if one did, the older one is dismissed so WebKit is answered.
        if let Some(older) = self.dialog.replace(Some(held)) {
            answer(older, false, None);
        }
    }

    /// Answers the held dialog: accept or dismiss, with the prompt's text when accepted.
    pub(super) fn answer_dialog(&self, accept: bool, text: Option<&str>) -> Result<(), String> {
        let held = self
            .dialog
            .borrow_mut()
            .take()
            .ok_or("No dialog is showing")?;
        answer(held, accept, text);
        Ok(())
    }

    /// Hands a navigation that turned into a download to this page's download delegate.
    fn adopt(&self, download: &WKDownload) {
        // SAFETY: main-thread WebKit call; the page keeps the delegate alive.
        unsafe { download.setDelegate(Some(ProtocolObject::from_ref(&*self.downloads))) };
    }

    /// Whether a file chooser is held for the tools.
    pub(super) fn has_chooser(&self) -> bool {
        self.chooser.borrow().is_some()
    }

    /// Completes the held file chooser with `paths` (absolute, already checked by the desktop); none cancels it.
    pub(super) fn choose_files(&self, paths: &[String]) -> bool {
        let Some(chooser) = self.chooser.borrow_mut().take() else {
            return false;
        };
        if paths.is_empty() {
            chooser.call((std::ptr::null_mut(),));
            return true;
        }
        let urls: Vec<Retained<NSURL>> = paths
            .iter()
            .map(|path| NSURL::fileURLWithPath(&NSString::from_str(path)))
            .collect();
        let array = NSArray::from_retained_slice(&urls);
        chooser.call((Retained::as_ptr(&array).cast_mut(),));
        true
    }

    pub(super) fn pid(&self) -> Option<i32> {
        let pid = spi::web_pid(&self.view).unwrap_or(self.pid.get());
        self.pid.set(pid);
        (pid > 0).then_some(pid)
    }

    pub(super) fn set_need(&self, need: PageNeed) {
        self.need.set(need);
        if !self.in_window.get() {
            window::apply(&self.window, &self.view, need, self.placed.get().is_some());
        }
    }

    /// Puts the invisible window where the panel shows the page (Cocoa global points), so the page takes the panel's
    /// size and its display's scale, and answers the id of the context that carries the page's layer (`None`: the
    /// private calls are missing here, and the panel draws pictures instead).
    pub(super) fn place(&self, rect: NSRect) -> Option<u32> {
        self.placed.set(Some(rect));
        if !self.in_window.get() {
            window::place(&self.window, rect);
            // The agent's tools read the page's size from `viewport` (B2): keep it the panel's size.
            self.viewport.set(Viewport {
                width: rect.size.width.round().max(1.0) as u32,
                height: rect.size.height.round().max(1.0) as u32,
            });
            let local = NSRect::new(NSPoint::new(0.0, 0.0), rect.size);
            self.holder.setFrame(local);
            self.view.setFrame(local);
        }
        let mut export = self.export.borrow_mut();
        if export.is_none() {
            *export = layer::Export::new(&self.view);
        }
        export.as_ref().map(|export| export.id)
    }

    /// Tells the desktop the page's context again after WebKit may have replaced the page's layer (a new document,
    /// the reload after a WebContent crash).
    fn relayer(&self) {
        let export = self.export.borrow();
        if let Some(export) = export.as_ref() {
            export.follow(&self.view);
            rt::emit(&FromHelper::LayerContext {
                page: self.id.clone(),
                context_id: export.id,
            });
        }
    }

    /// "Open in window" (`show`), or back to the invisible window where the panel last placed it.
    pub(super) fn show_window(&self, show: bool) {
        if show == self.in_window.get() {
            return;
        }
        self.in_window.set(show);
        if show {
            spi::occlusion_off(&self.view);
            window::show(&self.window, &self.title());
            let _ = self.window.makeFirstResponder(Some(&self.view));
        } else {
            window::conceal(&self.window);
            if let Some(rect) = self.placed.get() {
                let _ = self.place(rect);
            }
            window::apply(
                &self.window,
                &self.view,
                self.need.get(),
                self.placed.get().is_some(),
            );
            self.relayer();
        }
    }

    pub(super) fn url(&self) -> String {
        // SAFETY: main-thread getters.
        unsafe { self.view.URL() }
            .and_then(|url| url.absoluteString())
            .map(|url| url.to_string())
            .unwrap_or_default()
    }

    pub(super) fn title(&self) -> String {
        // SAFETY: main-thread getter.
        unsafe { self.view.title() }
            .map(|title| title.to_string())
            .unwrap_or_default()
    }

    pub(super) fn is_loading(&self) -> bool {
        // SAFETY: main-thread getter.
        unsafe { self.view.isLoading() }
    }

    /// Runs a navigation and waits for it: `true` when it finished, `false` when it failed or there was nowhere to go.
    pub(super) async fn navigate(&self, nav: &Nav) -> Result<bool, String> {
        // SAFETY: main-thread WebKit calls; each returns the navigation it started, if any.
        let started = unsafe {
            match nav {
                Nav::Navigate { url } => {
                    let url = NSURL::URLWithString(&NSString::from_str(url))
                        .ok_or_else(|| format!("{url} is not a URL"))?;
                    self.view.loadRequest(&NSURLRequest::requestWithURL(&url))
                }
                Nav::Back => self.view.goBack(),
                Nav::Forward => self.view.goForward(),
                Nav::Reload => self.view.reload(),
                Nav::Stop => {
                    self.view.stopLoading();
                    return Ok(true);
                }
            }
        };
        let Some(navigation) = started else {
            return Ok(false);
        };
        let (sender, receiver) = futures::channel::oneshot::channel();
        self.waiters
            .borrow_mut()
            .push((Retained::as_ptr(&navigation) as usize, sender));
        match select(receiver, rt::sleep(NAVIGATION_WAIT)).await {
            Either::Left((settled, _)) => Ok(settled.unwrap_or(false)),
            Either::Right(_) => Ok(!self.is_loading()),
        }
    }

    fn settle(&self, key: Option<usize>, ok: bool) {
        let Some(key) = key else {
            return;
        };
        let mut waiters = self.waiters.borrow_mut();
        let (done, rest): (Vec<_>, Vec<_>) = waiters.drain(..).partition(|(at, _)| *at == key);
        *waiters = rest;
        drop(waiters);
        for (_, sender) in done {
            let _ = sender.send(ok);
        }
    }

    /// Runs `body` as an async function in the page world with `arguments` as its named locals; resolves to the
    /// JSON text of what it returned, or the error WebKit gave.
    pub(super) async fn call_js(
        &self,
        body: &str,
        arguments: &[(&str, &str)],
    ) -> Result<Option<String>, JsError> {
        self.call_js_in(body, arguments, false).await
    }

    /// [`Self::call_js`] in the page world, or in the private login world, which the page's scripts cannot reach.
    pub(super) async fn call_js_in(
        &self,
        body: &str,
        arguments: &[(&str, &str)],
        private: bool,
    ) -> Result<Option<String>, JsError> {
        let mtm = MainThreadMarker::from(&*self.view);
        // SAFETY: main-thread WebKit getters.
        let world = unsafe {
            if private {
                WKContentWorld::worldWithName(&NSString::from_str(PRIVATE_WORLD), mtm)
            } else {
                WKContentWorld::pageWorld(mtm)
            }
        };
        let keys: Vec<Retained<NSString>> = arguments
            .iter()
            .map(|(key, _)| NSString::from_str(key))
            .collect();
        let values: Vec<Retained<NSString>> = arguments
            .iter()
            .map(|(_, value)| NSString::from_str(value))
            .collect();
        let keys: Vec<&NSString> = keys.iter().map(|key| &**key).collect();
        let values: Vec<&AnyObject> = values
            .iter()
            .map(|value| {
                let object: &AnyObject = value;
                object
            })
            .collect();
        let arguments: Retained<NSDictionary<NSString, AnyObject>> =
            NSDictionary::from_slices(&keys, &values);
        let (done, receiver) = rt::completion::<Result<Option<String>, JsError>>();
        let block = RcBlock::new(move |value: *mut AnyObject, error: *mut NSError| {
            // SAFETY: WebKit passes a valid NSError or nil.
            if let Some(error) = unsafe { error.as_ref() } {
                done(Err(JsError::from_ns(error)));
                return;
            }
            // SAFETY: WebKit passes a valid object or nil; the body returns a string (JSON) or nothing.
            let text = unsafe { value.as_ref() }
                .and_then(|value| value.downcast_ref::<NSString>())
                .map(|text| text.to_string());
            done(Ok(text));
        });
        // SAFETY: the dictionary holds NSStrings only; the block lives until WebKit drops it.
        unsafe {
            self.view
                .callAsyncJavaScript_arguments_inFrame_inContentWorld_completionHandler(
                    &NSString::from_str(body),
                    Some(&arguments),
                    None,
                    &world,
                    Some(&block),
                );
        }
        receiver
            .await
            .unwrap_or_else(|_| Err(JsError::message("the page went away")))
    }

    /// A PNG (or JPEG) of what the page shows, `width` points wide (0: the viewport's width).
    pub(super) async fn picture(&self, width: u32, jpeg: bool) -> Result<Vec<u8>, String> {
        self.picture_of(width, jpeg, None).await
    }

    /// [`Self::picture`] of a rectangle of the view (`x`, `y`, `width`, `height` in points from its top left).
    pub(super) async fn picture_of(
        &self,
        width: u32,
        jpeg: bool,
        rect: Option<(f64, f64, f64, f64)>,
    ) -> Result<Vec<u8>, String> {
        let mtm = MainThreadMarker::from(&*self.view);
        // SAFETY: main-thread WebKit set-up of a fresh configuration.
        let config = unsafe {
            let config = WKSnapshotConfiguration::new(mtm);
            if width > 0 {
                config.setSnapshotWidth(Some(&NSNumber::new_f64(f64::from(width))));
            }
            if let Some((x, y, w, h)) = rect {
                config.setRect(NSRect::new(NSPoint::new(x, y), NSSize::new(w, h)));
            }
            config
        };
        let (done, receiver) = rt::completion::<Result<Vec<u8>, String>>();
        let block = RcBlock::new(move |image: *mut NSImage, error: *mut NSError| {
            // SAFETY: WebKit passes a valid NSError or nil.
            if let Some(error) = unsafe { error.as_ref() } {
                done(Err(error.localizedDescription().to_string()));
                return;
            }
            // SAFETY: WebKit passes a valid image or nil.
            let Some(image) = (unsafe { image.as_ref() }) else {
                done(Err("WebKit made no picture".to_owned()));
                return;
            };
            done(encode(image, jpeg));
        });
        // SAFETY: the block lives until WebKit drops it.
        unsafe {
            self.view
                .takeSnapshotWithConfiguration_completionHandler(Some(&config), &block);
        }
        receiver
            .await
            .unwrap_or_else(|_| Err("the page went away".to_owned()))
    }

    /// Adds a script that runs at the start of every document, in every frame; answers its identifier.
    pub(super) fn add_script(&self, source: &str) -> String {
        let id = self.next_script.get();
        self.next_script.set(id + 1);
        let id = id.to_string();
        self.scripts
            .borrow_mut()
            .push((id.clone(), source.to_owned()));
        self.install_script(source);
        id
    }

    pub(super) fn remove_script(&self, id: &str) {
        self.scripts.borrow_mut().retain(|(at, _)| at != id);
        // SAFETY: main-thread WebKit call.
        unsafe {
            self.view
                .configuration()
                .userContentController()
                .removeAllUserScripts();
        }
        self.install_script(DOM_JS);
        // SAFETY: main-thread WebKit call.
        let controller = unsafe { self.view.configuration().userContentController() };
        recorder::install(MainThreadMarker::from(&*self.view), &controller);
        let scripts = self.scripts.borrow().clone();
        for (_, source) in scripts {
            self.install_script(&source);
        }
    }

    fn install_script(&self, source: &str) {
        let mtm = MainThreadMarker::from(&*self.view);
        // SAFETY: main-thread WebKit set-up.
        unsafe {
            let script = WKUserScript::initWithSource_injectionTime_forMainFrameOnly(
                WKUserScript::alloc(mtm),
                &NSString::from_str(source),
                WKUserScriptInjectionTime::AtDocumentStart,
                false,
            );
            self.view
                .configuration()
                .userContentController()
                .addUserScript(&script);
        }
    }

    /// Takes the page down and leaves its window and view to be freed; the WebContent process is watched until it
    /// exits (plan B1 "Process check").
    pub(super) fn close(&self) {
        recorder::forget(&self.id);
        if let Some(pid) = self.pid() {
            CLOSED_PIDS.with_borrow_mut(|closed| closed.push(pid));
        }
        for (_, sender) in self.waiters.borrow_mut().drain(..) {
            let _ = sender.send(false);
        }
        // WebKit must hear back from every completion handler it gave out.
        if let Some(held) = self.dialog.borrow_mut().take() {
            answer(held, false, None);
        }
        self.choose_files(&[]);
        self.downloads.stop_all();
        autoreleasepool(|_| {
            // SAFETY: main-thread WebKit and AppKit tear-down of objects this page owns.
            unsafe {
                self.view.setNavigationDelegate(None);
                self.view.setUIDelegate(None);
                self.view.stopLoading();
                let controller = self.view.configuration().userContentController();
                controller.removeAllScriptMessageHandlers();
                controller.removeAllUserScripts();
                let object: &AnyObject = &self.view;
                if spi::responds(object, spi::CLOSE) {
                    let () = msg_send![object, _close];
                }
            }
            self.export.borrow_mut().take();
            self.view.removeFromSuperview();
            self.window.setContentView(None);
            self.window.close();
        });
    }
}

fn answer(held: Held, accept: bool, text: Option<&str>) {
    match held {
        Held::Alert(block) => block.call(()),
        Held::Confirm(block) => block.call((Bool::new(accept),)),
        Held::Prompt(block) => {
            if accept {
                let text = NSString::from_str(text.unwrap_or_default());
                block.call((Retained::as_ptr(&text).cast_mut(),));
            } else {
                block.call((std::ptr::null_mut(),));
            }
        }
    }
}

/// Raises a DevTools-shaped event for the desktop.
pub(super) fn event(page: &str, method: &str, params: serde_json::Value) {
    rt::emit(&FromHelper::CdpEvent {
        page: page.to_owned(),
        method: method.to_owned(),
        params: params.to_string(),
    });
}

fn encode(image: &NSImage, jpeg: bool) -> Result<Vec<u8>, String> {
    let tiff = image
        .TIFFRepresentation()
        .ok_or("the picture has no bitmap")?;
    let bitmap = NSBitmapImageRep::imageRepWithData(&tiff).ok_or("the picture has no bitmap")?;
    let kind = if jpeg {
        NSBitmapImageFileType::JPEG
    } else {
        NSBitmapImageFileType::PNG
    };
    // SAFETY: an empty property dictionary is valid for every file type.
    let data = unsafe { bitmap.representationUsingType_properties(kind, &NSDictionary::new()) }
        .ok_or("the picture could not be encoded")?;
    Ok(data.to_vec())
}

/// An error from a script WebKit ran.
#[derive(Debug, Clone)]
pub(super) struct JsError {
    pub(super) message: String,
    /// WebKit could not parse the body (`WKErrorJavaScriptExceptionOccurred` has a line; a syntax error has none).
    pub(super) syntax: bool,
}

impl JsError {
    fn message(message: &str) -> Self {
        Self {
            message: message.to_owned(),
            syntax: false,
        }
    }

    fn from_ns(error: &NSError) -> Self {
        let info = error.userInfo();
        let detail = info
            .objectForKey(&NSString::from_str("WKJavaScriptExceptionMessage"))
            .and_then(|value| value.downcast::<NSString>().ok())
            .map(|value| value.to_string());
        let message = detail.unwrap_or_else(|| error.localizedDescription().to_string());
        Self {
            syntax: message.contains("SyntaxError"),
            message,
        }
    }
}

fn nav_key(navigation: Option<&WKNavigation>) -> Option<usize> {
    navigation.map(|navigation| std::ptr::from_ref(navigation) as usize)
}

/// A main-frame navigation started (or committed): it is the page's current one from now on.
fn started(page: &Page, navigation: Option<&WKNavigation>) {
    if let Some(key) = nav_key(navigation) {
        page.current.set(key);
    }
    page.generation.set(page.generation.get() + 1);
}

/// Ends a navigation, finished (`ok`) or not: the desktop hears where the page is and the document's own title
/// (WebKit's can still be empty right after a reload), then its waiters hear `ok`. A navigation a newer one
/// replaced tells the desktop nothing, so the newer one stays loading.
fn report(page: &Rc<Page>, navigation: Option<usize>, ok: bool) {
    let current = navigation.is_none_or(|key| key == page.current.get());
    let generation = page.generation.get();
    if current {
        page.reported.set(generation);
    }
    let page = Rc::clone(page);
    rt::spawn(async move {
        let read = rt::within(TITLE_WAIT, page.call_js("return document.title;", &[])).await;
        let title = read
            .and_then(Result::ok)
            .flatten()
            .and_then(|text| serde_json::from_str::<String>(&text).ok())
            .filter(|title| !title.is_empty())
            .unwrap_or_else(|| page.title());
        if ok {
            flush_cookies(&page).await;
        }
        if current && page.generation.get() == generation {
            rt::emit(&FromHelper::Navigated {
                page: page.id.clone(),
                url: page.url(),
                title,
            });
        }
        page.settle(navigation, ok);
    });
}

/// A loaded page's cookies go to disk at once, so a helper that is killed next brings its sign-ins back.
async fn flush_cookies(page: &Page) {
    // SAFETY: main-thread WebKit getters.
    let store = unsafe {
        page.view
            .configuration()
            .websiteDataStore()
            .httpCookieStore()
    };
    let object: &AnyObject = &store;
    if !spi::responds(object, spi::COOKIE_FLUSH) {
        return;
    }
    let (done, flushed) = rt::completion::<()>();
    let block = RcBlock::new(move || done(()));
    // SAFETY: the store answers `_flushCookiesToDiskWithCompletionHandler:(void (^)(void))`; WebKit copies the block.
    let () = unsafe { msg_send![object, _flushCookiesToDiskWithCompletionHandler: &*block] };
    let _ = rt::within(COOKIE_WAIT, flushed).await;
}

/// Chrome's rule for a page whose last resources never arrive: once `delay` passes with the same navigation still
/// loading and not yet reported, it ends as if its load event fired.
fn grace(page: &Rc<Page>, navigation: Option<&WKNavigation>, delay: Duration) {
    let navigation = nav_key(navigation);
    let generation = page.generation.get();
    let page = Rc::clone(page);
    rt::spawn(async move {
        rt::sleep(delay).await;
        if page.generation.get() == generation
            && page.reported.get() != generation
            && page.is_loading()
        {
            report(&page, navigation, true);
        }
    });
}

/// Whether a `Content-Disposition` header asks for the response to be saved rather than shown.
fn is_attachment(disposition: &str) -> bool {
    disposition
        .split(';')
        .next()
        .is_some_and(|kind| kind.trim().eq_ignore_ascii_case("attachment"))
}

fn with_page(id: &str, action: impl FnOnce(&Rc<Page>)) {
    if let Some(page) = get(id) {
        action(&page);
    }
}

/// A person closed the "Open in window" window: it turns invisible again, and the desktop hears so.
pub(super) fn window_closed(id: &str) {
    with_page(id, |page| page.show_window(false));
    rt::emit(&FromHelper::WindowClosed {
        page: id.to_owned(),
    });
}

define_class!(
    #[unsafe(super(NSObject))]
    #[thread_kind = MainThreadOnly]
    #[name = "TjommieNavDelegate"]
    #[ivars = String]
    struct NavDelegate;

    impl NavDelegate {
        /// The main frame's document is parsed (`DOMContentLoaded`; `WKNavigationDelegatePrivate`): its load ends
        /// on the load event or a grace after this, whichever is first.
        #[unsafe(method(_webView:navigationDidFinishDocumentLoad:))]
        fn document_loaded(&self, _view: &WKWebView, navigation: Option<&WKNavigation>) {
            with_page(self.ivars(), |page| grace(page, navigation, LOAD_GRACE));
        }
    }

    unsafe impl NSObjectProtocol for NavDelegate {}

    unsafe impl WKNavigationDelegate for NavDelegate {
        #[unsafe(method(webView:didStartProvisionalNavigation:))]
        fn did_start(&self, _view: &WKWebView, navigation: Option<&WKNavigation>) {
            with_page(self.ivars(), |page| started(page, navigation));
            // The desktop counts the page as loading from here, so an action's answer waits for the page it opened.
            rt::emit(&FromHelper::Loading {
                page: self.ivars().clone(),
            });
        }

        #[unsafe(method(webView:didCommitNavigation:))]
        fn did_commit(&self, _view: &WKWebView, navigation: Option<&WKNavigation>) {
            with_page(self.ivars(), |page| {
                page.documents.set(page.documents.get() + 1);
                started(page, navigation);
                grace(page, navigation, COMMIT_GRACE);
            });
            recorder::committed(self.ivars());
            rt::emit(&FromHelper::NewDocument {
                page: self.ivars().clone(),
            });
            with_page(self.ivars(), |page| page.relayer());
        }

        #[unsafe(method(webView:didFinishNavigation:))]
        fn did_finish(&self, _view: &WKWebView, navigation: Option<&WKNavigation>) {
            with_page(self.ivars(), |page| {
                let _ = page.pid();
                report(page, nav_key(navigation), true);
            });
        }

        #[unsafe(method(webView:didFailNavigation:withError:))]
        fn did_fail(&self, _view: &WKWebView, navigation: Option<&WKNavigation>, _error: &NSError) {
            with_page(self.ivars(), |page| report(page, nav_key(navigation), false));
        }

        #[unsafe(method(webView:didFailProvisionalNavigation:withError:))]
        fn did_fail_provisional(
            &self,
            _view: &WKWebView,
            navigation: Option<&WKNavigation>,
            _error: &NSError,
        ) {
            with_page(self.ivars(), |page| report(page, nav_key(navigation), false));
        }

        #[unsafe(method(webView:decidePolicyForNavigationAction:decisionHandler:))]
        fn decide_action(
            &self,
            _view: &WKWebView,
            action: &WKNavigationAction,
            decide: &DynBlock<dyn Fn(WKNavigationActionPolicy)>,
        ) {
            // SAFETY: main-thread getters.
            let (url, main) = unsafe {
                (
                    action
                        .request()
                        .URL()
                        .and_then(|url| url.absoluteString())
                        .map(|url| url.to_string())
                        .unwrap_or_default(),
                    action.targetFrame().is_none_or(|frame| frame.isMainFrame()),
                )
            };
            // As on Windows: refused addresses (another app's link, a file) are cancelled on the spot.
            if policy::native_browser_frame_url(&url, main).is_err() {
                decide.call((WKNavigationActionPolicy::Cancel,));
                event(
                    self.ivars(),
                    "Tj.notice",
                    serde_json::json!({ "message": "That page tried to open an unsupported browser address." }),
                );
                return;
            }
            // SAFETY: main-thread getter.
            let download = unsafe { action.shouldPerformDownload() };
            decide.call((if download {
                WKNavigationActionPolicy::Download
            } else {
                WKNavigationActionPolicy::Allow
            },));
        }

        #[unsafe(method(webView:decidePolicyForNavigationResponse:decisionHandler:))]
        fn decide_response(
            &self,
            _view: &WKWebView,
            response: &WKNavigationResponse,
            decide: &DynBlock<dyn Fn(WKNavigationResponsePolicy)>,
        ) {
            // SAFETY: main-thread getters.
            let (shown, main, inner) = unsafe {
                (
                    response.canShowMIMEType(),
                    response.isForMainFrame(),
                    response.response(),
                )
            };
            let attachment = inner
                .downcast_ref::<NSHTTPURLResponse>()
                .and_then(|http| {
                    http.valueForHTTPHeaderField(&NSString::from_str("Content-Disposition"))
                })
                .is_some_and(|value| is_attachment(&value.to_string()));
            decide.call((if !shown || (main && attachment) {
                WKNavigationResponsePolicy::Download
            } else {
                WKNavigationResponsePolicy::Allow
            },));
        }

        #[unsafe(method(webView:navigationAction:didBecomeDownload:))]
        fn action_download(
            &self,
            _view: &WKWebView,
            _action: &WKNavigationAction,
            download: &WKDownload,
        ) {
            with_page(self.ivars(), |page| {
                page.adopt(download);
                // A link that turned into a download leaves the page where it was, and loaded.
                report(page, None, false);
            });
        }

        #[unsafe(method(webView:navigationResponse:didBecomeDownload:))]
        fn response_download(
            &self,
            _view: &WKWebView,
            _response: &WKNavigationResponse,
            download: &WKDownload,
        ) {
            with_page(self.ivars(), |page| {
                page.adopt(download);
                // A link that turned into a download leaves the page where it was, and loaded.
                report(page, None, false);
            });
        }

        #[unsafe(method(webViewWebContentProcessDidTerminate:))]
        fn content_died(&self, view: &WKWebView) {
            rt::emit(&FromHelper::PageCrashed {
                page: self.ivars().clone(),
            });
            // SAFETY: main-thread WebKit call; the reload starts a fresh WebContent process.
            let _ = unsafe { view.reload() };
        }
    }
);

impl NavDelegate {
    fn new(mtm: MainThreadMarker, page: &str) -> Retained<Self> {
        let this = Self::alloc(mtm).set_ivars(page.to_owned());
        // SAFETY: NSObject's `init`.
        unsafe { msg_send![super(this), init] }
    }
}

/// What a binding posts: `{"name": ..., "payload": ...}` (the script in `shim.rs` builds it).
#[derive(Deserialize)]
struct BindingMessage {
    name: String,
    payload: String,
}

/// What `dom.js` posts: a DevTools-shaped console or network event.
#[derive(Deserialize)]
struct PageEvent {
    event: String,
    params: serde_json::Value,
}

/// Whether the page's `event` may go up: console and errors only after `Runtime.enable`, network only after
/// `Network.enable`, and nothing else the page could make up.
fn passes(event: &str, runtime_on: bool, network_on: bool) -> bool {
    match event {
        "Runtime.consoleAPICalled" | "Runtime.exceptionThrown" => runtime_on,
        "Network.requestWillBeSent" | "Network.responseReceived" => network_on,
        _ => false,
    }
}

define_class!(
    #[unsafe(super(NSObject))]
    #[thread_kind = MainThreadOnly]
    #[name = "TjommieBindingHandler"]
    #[ivars = String]
    struct BindingHandler;

    unsafe impl NSObjectProtocol for BindingHandler {}

    unsafe impl WKScriptMessageHandler for BindingHandler {
        #[unsafe(method(userContentController:didReceiveScriptMessage:))]
        fn did_receive(&self, _controller: &WKUserContentController, message: &WKScriptMessage) {
            // SAFETY: main-thread getter.
            let body = unsafe { message.body() };
            let Some(text) = body.downcast_ref::<NSString>().map(|text| text.to_string()) else {
                return;
            };
            if let Ok(page_event) = serde_json::from_str::<PageEvent>(&text) {
                let on = get(self.ivars())
                    .map(|page| (page.runtime_on.get(), page.network_on.get()))
                    .unwrap_or_default();
                if passes(&page_event.event, on.0, on.1) {
                    event(self.ivars(), &page_event.event, page_event.params);
                }
                return;
            }
            let Ok(message) = serde_json::from_str::<BindingMessage>(&text) else {
                return;
            };
            let params = serde_json::json!({
                "name": message.name,
                "payload": message.payload,
                "executionContextId": 1,
            });
            rt::emit(&FromHelper::CdpEvent {
                page: self.ivars().clone(),
                method: "Runtime.bindingCalled".to_owned(),
                params: params.to_string(),
            });
        }
    }
);

impl BindingHandler {
    fn new(mtm: MainThreadMarker, page: &str) -> Retained<Self> {
        let this = Self::alloc(mtm).set_ivars(page.to_owned());
        // SAFETY: NSObject's `init`.
        unsafe { msg_send![super(this), init] }
    }
}

define_class!(
    #[unsafe(super(NSObject))]
    #[thread_kind = MainThreadOnly]
    #[name = "TjommieUiDelegate"]
    #[ivars = String]
    struct UiDelegate;

    unsafe impl NSObjectProtocol for UiDelegate {}

    unsafe impl WKUIDelegate for UiDelegate {
        /// `window.open` and `target=_blank`: the desktop opens the address as a new agent tab; WebKit gets no view.
        #[unsafe(method_id(webView:createWebViewWithConfiguration:forNavigationAction:windowFeatures:))]
        fn create_view(
            &self,
            _view: &WKWebView,
            _config: &WKWebViewConfiguration,
            action: &WKNavigationAction,
            _features: &WKWindowFeatures,
        ) -> Option<Retained<WKWebView>> {
            // SAFETY: main-thread getters.
            let url = unsafe { action.request().URL() }
                .and_then(|url| url.absoluteString())
                .map(|url| url.to_string())
                .unwrap_or_default();
            event(
                self.ivars(),
                "Tj.windowOpen",
                serde_json::json!({ "url": url }),
            );
            None
        }

        /// Camera and microphone: always refused (a hidden page must never raise a prompt), and the person is told.
        #[unsafe(method(webView:requestMediaCapturePermissionForOrigin:initiatedByFrame:type:decisionHandler:))]
        fn media_permission(
            &self,
            _view: &WKWebView,
            _origin: &WKSecurityOrigin,
            _frame: &WKFrameInfo,
            kind: WKMediaCaptureType,
            decide: &DynBlock<dyn Fn(WKPermissionDecision)>,
        ) {
            decide.call((WKPermissionDecision::Deny,));
            let name = match kind {
                WKMediaCaptureType::Camera => "camera",
                WKMediaCaptureType::Microphone => "microphone",
                _ => "media",
            };
            event(
                self.ivars(),
                "Tj.notice",
                serde_json::json!({ "message": format!("Browser permission '{name}' is unavailable in Tjommie.") }),
            );
        }

        #[unsafe(method(webView:requestDeviceOrientationAndMotionPermissionForOrigin:initiatedByFrame:decisionHandler:))]
        fn motion_permission(
            &self,
            _view: &WKWebView,
            _origin: &WKSecurityOrigin,
            _frame: &WKFrameInfo,
            decide: &DynBlock<dyn Fn(WKPermissionDecision)>,
        ) {
            decide.call((WKPermissionDecision::Deny,));
        }

        #[unsafe(method(webViewDidClose:))]
        fn did_close(&self, _view: &WKWebView) {
            event(self.ivars(), "Tj.windowClose", serde_json::json!({}));
        }

        #[unsafe(method(webView:runJavaScriptAlertPanelWithMessage:initiatedByFrame:completionHandler:))]
        fn alert(
            &self,
            _view: &WKWebView,
            message: &NSString,
            _frame: &WKFrameInfo,
            done: &DynBlock<dyn Fn()>,
        ) {
            self.dialog(Held::Alert(done.copy()), "alert", message, None);
        }

        #[unsafe(method(webView:runJavaScriptConfirmPanelWithMessage:initiatedByFrame:completionHandler:))]
        fn confirm(
            &self,
            _view: &WKWebView,
            message: &NSString,
            _frame: &WKFrameInfo,
            done: &DynBlock<dyn Fn(Bool)>,
        ) {
            self.dialog(Held::Confirm(done.copy()), "confirm", message, None);
        }

        #[unsafe(method(webView:runJavaScriptTextInputPanelWithPrompt:defaultText:initiatedByFrame:completionHandler:))]
        fn prompt(
            &self,
            _view: &WKWebView,
            message: &NSString,
            default_text: Option<&NSString>,
            _frame: &WKFrameInfo,
            done: &DynBlock<dyn Fn(*mut NSString)>,
        ) {
            self.dialog(Held::Prompt(done.copy()), "prompt", message, default_text);
        }

        /// A file chooser: held for the tools when they asked for it (`Page.setInterceptFileChooserDialog`),
        /// cancelled otherwise; the helper never shows a panel.
        #[unsafe(method(webView:runOpenPanelWithParameters:initiatedByFrame:completionHandler:))]
        fn open_panel(
            &self,
            _view: &WKWebView,
            parameters: &WKOpenPanelParameters,
            _frame: &WKFrameInfo,
            done: &DynBlock<dyn Fn(*mut NSArray<NSURL>)>,
        ) {
            let Some(page) = get(self.ivars()).filter(|page| page.intercept.get()) else {
                done.call((std::ptr::null_mut(),));
                return;
            };
            // SAFETY: main-thread getter.
            let multiple = unsafe { parameters.allowsMultipleSelection() };
            page.choose_files(&[]);
            page.chooser.replace(Some(done.copy()));
            rt::spawn(async move {
                let node = page
                    .call_js(
                        "const dom = globalThis[Symbol.for('tjommie.dom')]; \
                         return JSON.stringify(dom ? dom.fileInput() : null);",
                        &[],
                    )
                    .await
                    .ok()
                    .flatten()
                    .and_then(|text| serde_json::from_str::<Option<u64>>(&text).ok())
                    .flatten();
                let mut params = serde_json::json!({
                    "frameId": page.frame_id(),
                    "mode": if multiple { "selectMultiple" } else { "selectSingle" },
                });
                if let (Some(node), Some(fields)) = (node, params.as_object_mut()) {
                    fields.insert("backendNodeId".to_owned(), node.into());
                }
                event(&page.id, "Page.fileChooserOpened", params);
            });
        }
    }
);

impl UiDelegate {
    fn new(mtm: MainThreadMarker, page: &str) -> Retained<Self> {
        let this = Self::alloc(mtm).set_ivars(page.to_owned());
        // SAFETY: NSObject's `init`.
        unsafe { msg_send![super(this), init] }
    }

    fn dialog(&self, held: Held, kind: &str, message: &NSString, default_text: Option<&NSString>) {
        let Some(page) = get(self.ivars()) else {
            answer(held, false, None);
            return;
        };
        page.hold_dialog(held);
        event(
            &page.id,
            "Page.javascriptDialogOpening",
            serde_json::json!({
                "url": page.url(),
                "type": kind,
                "message": message.to_string(),
                "defaultPrompt": default_text.map(|text| text.to_string()).unwrap_or_default(),
                "hasBrowserHandler": false,
            }),
        );
    }
}

/// A download in flight: what the page called it, where it is saved, and whether it was stopped for its size.
struct Saving {
    name: String,
    path: PathBuf,
    download: Retained<WKDownload>,
    too_big: Cell<bool>,
}

struct Downloads {
    page: String,
    saving: RefCell<HashMap<usize, Rc<Saving>>>,
}

fn key(download: &WKDownload) -> usize {
    std::ptr::from_ref(download) as usize
}

define_class!(
    #[unsafe(super(NSObject))]
    #[thread_kind = MainThreadOnly]
    #[name = "TjommieDownloadDelegate"]
    #[ivars = Downloads]
    struct DownloadDelegate;

    unsafe impl NSObjectProtocol for DownloadDelegate {}

    unsafe impl WKDownloadDelegate for DownloadDelegate {
        /// Saves into the bot's `browser-files` folder under a unique safe name; refuses anything over the limit.
        #[unsafe(method(download:decideDestinationUsingResponse:suggestedFilename:completionHandler:))]
        fn destination(
            &self,
            download: &WKDownload,
            response: &NSURLResponse,
            suggested: &NSString,
            done: &DynBlock<dyn Fn(*mut NSURL)>,
        ) {
            let name = downloads::safe_name(&suggested.to_string());
            if response.expectedContentLength() > downloads::LIMIT_BYTES {
                done.call((std::ptr::null_mut(),));
                self.notice("Downloads are limited to 100 MB.".to_owned());
                return;
            }
            let home = get(&self.ivars().page).and_then(|page| page.home.borrow().clone());
            let path = match home.map(|home| downloads::target(&home, &name)) {
                Some(Ok(path)) => path,
                Some(Err(error)) => {
                    done.call((std::ptr::null_mut(),));
                    self.notice(format!("Download failed: {error}"));
                    return;
                }
                None => {
                    done.call((std::ptr::null_mut(),));
                    self.notice("Download failed: this browser has no folder for files".to_owned());
                    return;
                }
            };
            let url = NSURL::fileURLWithPath(&NSString::from_str(&path.to_string_lossy()));
            let saving = Rc::new(Saving {
                name,
                path,
                download: download.retain(),
                too_big: Cell::new(false),
            });
            self.ivars()
                .saving
                .borrow_mut()
                .insert(key(download), saving.clone());
            done.call((Retained::as_ptr(&url).cast_mut(),));
            // The size may be unknown up front: watch the file and stop it past the limit.
            let this = self.retain();
            rt::spawn(async move {
                loop {
                    rt::sleep(Duration::from_secs(1)).await;
                    if !this
                        .ivars()
                        .saving
                        .borrow()
                        .contains_key(&key(&saving.download))
                    {
                        return;
                    }
                    let size = std::fs::metadata(&saving.path)
                        .map(|meta| meta.len())
                        .unwrap_or(0);
                    if size > downloads::LIMIT_BYTES as u64 {
                        saving.too_big.set(true);
                        // SAFETY: main-thread WebKit call; no resume data is wanted.
                        unsafe { saving.download.cancel(None) };
                        return;
                    }
                }
            });
        }

        #[unsafe(method(downloadDidFinish:))]
        fn finished(&self, download: &WKDownload) {
            if let Some(saving) = self.take(download) {
                self.notice(format!(
                    "Downloaded {} to the agent's browser-files folder.",
                    saving.name
                ));
            }
        }

        #[unsafe(method(download:didFailWithError:resumeData:))]
        fn failed(&self, download: &WKDownload, error: &NSError, _resume: Option<&NSData>) {
            let message = match self.take(download) {
                Some(saving) => {
                    let _ = std::fs::remove_file(&saving.path);
                    if saving.too_big.get() {
                        "Downloads are limited to 100 MB.".to_owned()
                    } else {
                        format!("Download interrupted: {}", saving.name)
                    }
                }
                None => format!("Download failed: {}", error.localizedDescription()),
            };
            self.notice(message);
        }
    }
);

impl DownloadDelegate {
    fn new(mtm: MainThreadMarker, page: &str) -> Retained<Self> {
        let this = Self::alloc(mtm).set_ivars(Downloads {
            page: page.to_owned(),
            saving: RefCell::new(HashMap::new()),
        });
        // SAFETY: NSObject's `init`.
        unsafe { msg_send![super(this), init] }
    }

    fn take(&self, download: &WKDownload) -> Option<Rc<Saving>> {
        self.ivars().saving.borrow_mut().remove(&key(download))
    }

    fn notice(&self, message: String) {
        event(
            &self.ivars().page,
            "Tj.notice",
            serde_json::json!({ "message": message }),
        );
    }

    /// Stops every download still running (the page is closing).
    fn stop_all(&self) {
        let saving: Vec<Rc<Saving>> = self
            .ivars()
            .saving
            .borrow_mut()
            .drain()
            .map(|(_, saving)| saving)
            .collect();
        for saving in saving {
            // SAFETY: main-thread WebKit call.
            unsafe { saving.download.cancel(None) };
            let _ = std::fs::remove_file(&saving.path);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_an_attachment_disposition_is_a_download() {
        assert!(is_attachment("attachment; filename=\"report.pdf\""));
        assert!(is_attachment(" Attachment "));
        assert!(!is_attachment("inline; filename=\"report.pdf\""));
        assert!(!is_attachment(""));
    }

    #[test]
    fn page_events_pass_only_once_their_domain_is_enabled() {
        assert!(!passes("Runtime.consoleAPICalled", false, true));
        assert!(passes("Runtime.consoleAPICalled", true, false));
        assert!(passes("Runtime.exceptionThrown", true, false));
        assert!(!passes("Network.responseReceived", true, false));
        assert!(passes("Network.requestWillBeSent", false, true));
        assert!(!passes("Runtime.bindingCalled", true, true));
        assert!(!passes("Page.javascriptDialogOpening", true, true));
    }
}
