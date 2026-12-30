//! The Mac's media player: a `WKWebView` over the app's window, showing the page Windows shows. WebKit asks for the page
//! and the file on a private scheme (`tjommie-media`), which [`Link`] answers from the same routes and ranges.
//!
//! WebKit ignores the page's `controlslist` and has no callback for "this file cannot be played", for Tab leaving the
//! page or for Escape. A small script of the app's own ([`WATCH`]) reports those. It runs in the app's content world,
//! apart from the page, which has no script.

use std::cell::{Cell, RefCell};
use std::ffi::c_void;
use std::path::Path;
use std::ptr::NonNull;
use std::rc::Rc;
use std::sync::Arc;
use std::time::{Duration, Instant};

use block2::{DynBlock, RcBlock};
use futures::channel::oneshot;
use objc2::rc::Retained;
use objc2::runtime::{NSObject, NSObjectProtocol, ProtocolObject};
use objc2::{
    AnyThread as _, DefinedClass as _, MainThreadMarker, MainThreadOnly, Message as _,
    define_class, msg_send,
};
use objc2_app_kit::{NSBitmapImageFileType, NSBitmapImageRep, NSImage, NSResponder, NSView};
use objc2_foundation::{
    NSData, NSDictionary, NSError, NSHTTPURLResponse, NSPoint, NSRect, NSSize, NSString, NSTimer,
    NSURL, NSURLRequest,
};
use objc2_web_kit::{
    WKContentWorld, WKNavigation, WKNavigationAction, WKNavigationActionPolicy,
    WKNavigationDelegate, WKScriptMessage, WKScriptMessageHandler, WKURLSchemeHandler,
    WKURLSchemeTask, WKUserContentController, WKUserScript, WKUserScriptInjectionTime, WKWebView,
    WKWebViewConfiguration, WKWebsiteDataStore,
};

use super::{
    CHUNK, Counted, MediaError, MediaSource, Reply, Route, SCHEME, SCHEME_URL, Span, Spawn, asked,
    media_type, page_reply, partial_headers, route_on, unsatisfiable,
};
use crate::browser::engine::{Shield, png_size};
use crate::browser::keyboard::FocusDirection;
use crate::browser::{Bounds, ComError};

/// A file that neither plays nor fails is given up on once nothing of it was read for this long.
const IDLE: Duration = Duration::from_secs(30);
/// How often that is looked at, in seconds.
const IDLE_CHECK: f64 = 5.0;
/// The virtual-key code of Escape, as Windows reports it.
const ESCAPE: u32 = 0x1B;
/// What [`WATCH`] posts to.
const HANDLER: &str = "player";
/// Reports when the file can play (`ready`) or cannot (`failed`), Escape, and Tab past the player's ends: an empty stop
/// on each side of the player takes the focus then. A stop reached from nowhere hands the focus to the player. No menu
/// opens: WebKit's own offers to download the file and to open it in a window.
const WATCH: &str = r#"(() => {
  const player = document.querySelector('video,audio');
  const say = word => webkit.messageHandlers.player.postMessage(word);
  addEventListener('contextmenu', event => event.preventDefault(), true);
  addEventListener('keydown', event => {
    if (event.key !== 'Escape' || event.ctrlKey || event.shiftKey || event.altKey || event.metaKey) return;
    event.preventDefault();
    say('escape');
  }, true);
  for (const [word, side] of [['previous', 'beforebegin'], ['next', 'afterend']]) {
    const stop = document.createElement('div');
    stop.tabIndex = 0;
    stop.style.cssText = 'position:fixed;outline:none';
    stop.addEventListener('focus', event => {
      if (!event.relatedTarget) return player.focus();
      stop.blur();
      say(word);
    });
    player.insertAdjacentElement(side, stop);
  }
  player.addEventListener('canplay', () => say('ready'));
  player.addEventListener('error', () => say('failed'));
  if (player.error) say('failed');
  else if (player.readyState >= 3) say('ready');
})()"#;
const FOCUS: &str = "document.querySelector('video,audio').focus()";

type Task = ProtocolObject<dyn WKURLSchemeTask>;

/// The view the player is put in: the app window's content view.
pub struct ParentView(Retained<NSView>);

impl ParentView {
    /// `None` off the main thread.
    ///
    /// # Safety
    /// `view` must be a live `NSView`.
    pub unsafe fn new(view: NonNull<c_void>) -> Option<Self> {
        MainThreadMarker::new()?;
        // SAFETY: the caller's promise; the view is kept alive from here.
        unsafe { Retained::retain(view.cast::<NSView>().as_ptr()) }.map(Self)
    }
}

/// What the app hears of the keyboard.
struct Keyboard {
    leave: Box<dyn FnMut(FocusDirection)>,
    keys: Box<dyn FnMut(u32, bool, bool, bool) -> bool>,
}

/// What the page's requests are answered from, and what its news goes to.
struct Desk {
    total: u64,
    content_type: String,
    source: Arc<dyn MediaSource>,
    video: bool,
    spawn: Spawn,
    /// The requests WebKit still waits for. It raises an exception when a request it stopped is answered, so every answer
    /// first looks here, on the main thread, where WebKit also stops them.
    tasks: RefCell<Vec<Retained<Task>>>,
    /// Told once whether the file can play.
    opened: RefCell<Option<oneshot::Sender<bool>>>,
    /// When the page last asked for or was given something.
    active: Cell<Instant>,
    keyboard: RefCell<Option<Keyboard>>,
}

impl Desk {
    fn settle(&self, plays: bool) {
        let opened = self.opened.borrow_mut().take();
        if let Some(opened) = opened {
            let _ = opened.send(plays);
        }
    }

    fn waits(&self, task: &Task) -> bool {
        self.tasks
            .borrow()
            .iter()
            .any(|waiting| std::ptr::eq(&**waiting, task))
    }

    fn forget(&self, task: &Task) {
        // Taken out before it drops, so that nothing WebKit does then finds the list borrowed.
        let gone: Vec<_> = self
            .tasks
            .borrow_mut()
            .extract_if(.., |waiting| std::ptr::eq(&**waiting, task))
            .collect();
        drop(gone);
    }

    /// Answers one request to its end, or until WebKit stops it.
    async fn serve(self: Rc<Self>, task: Retained<Task>) {
        let (address, range) = request_of(&task);
        let reply = match route_on(SCHEME, &address) {
            Route::Page => page_reply(self.video),
            Route::File => match asked(range.as_deref(), self.total) {
                Span::Bytes { start, end } => return self.stream(&task, start, end).await,
                Span::Unsatisfiable => unsatisfiable(self.total),
            },
            Route::Refused => Reply::bare(403, "Forbidden"),
        };
        if self.respond(&task, reply.status, &reply.headers) && self.send(&task, &reply.body) {
            self.finish(&task);
        }
    }

    /// Bytes `start..=end` of the file as one answer, a read at a time: AVFoundation takes an answer shorter than it
    /// asked for as the end of the file.
    async fn stream(&self, task: &Task, start: u64, end: u64) {
        let mut at = start;
        while at <= end {
            let count =
                usize::try_from(end - at).map_or(CHUNK, |rest| rest.saturating_add(1).min(CHUNK));
            let mut bytes = match self.read(at, count).await {
                Ok(bytes) if !bytes.is_empty() => bytes,
                Ok(_) => return self.fail(task, "the file ended early"),
                Err(message) => return self.fail(task, &message),
            };
            bytes.truncate(count);
            let headers = partial_headers(&self.content_type, start, end, self.total);
            if (at == start && !self.respond(task, 206, &headers)) || !self.send(task, &bytes) {
                return;
            }
            at = at.saturating_add(bytes.len() as u64);
        }
        self.finish(task);
    }

    /// One read, on a thread of its own, as on Windows.
    async fn read(&self, offset: u64, count: usize) -> Result<Vec<u8>, String> {
        let (done, read) = oneshot::channel();
        let source = self.source.clone();
        std::thread::Builder::new()
            .name("media-read".into())
            .spawn(move || {
                let _ = done.send(source.read(offset, count));
            })
            .map_err(|error| error.to_string())?;
        read.await
            .unwrap_or_else(|_| Err("the read stopped".to_owned()))
    }

    /// Starts the answer. `false` when WebKit no longer waits for it.
    fn respond(&self, task: &Task, status: i32, headers: &str) -> bool {
        if !self.waits(task) {
            return false;
        }
        // SAFETY: a main-thread getter on a request WebKit waits for.
        let url = unsafe { task.request() }.URL();
        let response = url.and_then(|url| {
            let (names, values): (Vec<_>, Vec<_>) = headers
                .split("\r\n")
                .filter_map(|line| line.split_once(": "))
                .map(|(name, value)| (NSString::from_str(name), NSString::from_str(value)))
                .unzip();
            let names: Vec<&NSString> = names.iter().map(|name| &**name).collect();
            let fields = NSDictionary::from_retained_objects(&names, &values);
            NSHTTPURLResponse::initWithURL_statusCode_HTTPVersion_headerFields(
                NSHTTPURLResponse::alloc(),
                &url,
                status as isize,
                Some(&NSString::from_str("HTTP/1.1")),
                Some(&fields),
            )
        });
        let Some(response) = response else {
            self.fail(task, "no response could be made");
            return false;
        };
        // SAFETY: WebKit waits for the request, and this is its first answer.
        unsafe { task.didReceiveResponse(&response) };
        true
    }

    /// Adds `bytes` to the answer. `false` when WebKit no longer waits for it.
    fn send(&self, task: &Task, bytes: &[u8]) -> bool {
        if !self.waits(task) {
            return false;
        }
        self.active.set(Instant::now());
        // SAFETY: WebKit waits for the request, and it has its response.
        unsafe { task.didReceiveData(&NSData::with_bytes(bytes)) };
        true
    }

    fn finish(&self, task: &Task) {
        if self.waits(task) {
            self.forget(task);
            // SAFETY: WebKit waits for the request, and hears nothing more of it.
            unsafe { task.didFinish() };
        }
    }

    fn fail(&self, task: &Task, why: &str) {
        log::warn!("media read failed: {why}");
        if self.waits(task) {
            self.forget(task);
            let error = NSError::new(-1, &NSString::from_str("TjommieMedia"));
            // SAFETY: WebKit waits for the request, and hears nothing more of it.
            unsafe { task.didFailWithError(&error) };
        }
    }

    /// News from [`WATCH`].
    fn hear(&self, word: &str, view: Option<&WKWebView>) {
        let direction = match word {
            "ready" => return self.settle(true),
            "failed" => return self.settle(false),
            "previous" => Some(FocusDirection::Previous),
            "next" => Some(FocusDirection::Next),
            "escape" => None,
            _ => return,
        };
        if let Some(view) = view {
            give_keyboard_back(view);
        }
        if let Ok(mut keyboard) = self.keyboard.try_borrow_mut()
            && let Some(keyboard) = keyboard.as_mut()
        {
            match direction {
                Some(direction) => (keyboard.leave)(direction),
                None => {
                    let _ = (keyboard.keys)(ESCAPE, false, false, false);
                }
            }
        }
    }
}

/// The request's address and its `Range` header. A request without an address is refused.
fn request_of(task: &Task) -> (String, Option<String>) {
    // SAFETY: a main-thread getter; the request can be read after WebKit stopped it too.
    let request = unsafe { task.request() };
    let range = request.valueForHTTPHeaderField(&NSString::from_str("Range"));
    (address_of(&request), range.map(|range| range.to_string()))
}

fn address_of(request: &NSURLRequest) -> String {
    request
        .URL()
        .and_then(|url| url.absoluteString())
        .map(|address| address.to_string())
        .unwrap_or_default()
}

define_class!(
    /// What WebKit calls: it answers the page's requests, keeps it on its page, and hears [`WATCH`]. It holds nothing of
    /// the view, which holds it.
    #[unsafe(super(NSObject))]
    #[thread_kind = MainThreadOnly]
    #[name = "TjommieMediaLink"]
    #[ivars = Rc<Desk>]
    struct Link;

    unsafe impl NSObjectProtocol for Link {}

    unsafe impl WKURLSchemeHandler for Link {
        #[unsafe(method(webView:startURLSchemeTask:))]
        fn start(&self, _view: &WKWebView, task: &Task) {
            let desk = self.ivars();
            let task = task.retain();
            desk.active.set(Instant::now());
            desk.tasks.borrow_mut().push(task.clone());
            (desk.spawn)(Box::pin(desk.clone().serve(task)));
        }

        #[unsafe(method(webView:stopURLSchemeTask:))]
        fn stop(&self, _view: &WKWebView, task: &Task) {
            self.ivars().forget(task);
        }
    }

    unsafe impl WKNavigationDelegate for Link {
        #[unsafe(method(webView:decidePolicyForNavigationAction:decisionHandler:))]
        fn decide(
            &self,
            _view: &WKWebView,
            action: &WKNavigationAction,
            decide: &DynBlock<dyn Fn(WKNavigationActionPolicy)>,
        ) {
            // SAFETY: a main-thread getter.
            let request = unsafe { action.request() };
            let address = address_of(&request);
            decide.call((if route_on(SCHEME, &address) == Route::Page {
                WKNavigationActionPolicy::Allow
            } else {
                WKNavigationActionPolicy::Cancel
            },));
        }

        #[unsafe(method(webView:didFailNavigation:withError:))]
        fn failed(&self, _view: &WKWebView, _navigation: Option<&WKNavigation>, _error: &NSError) {
            self.ivars().settle(false);
        }

        #[unsafe(method(webView:didFailProvisionalNavigation:withError:))]
        fn failed_early(
            &self,
            _view: &WKWebView,
            _navigation: Option<&WKNavigation>,
            _error: &NSError,
        ) {
            self.ivars().settle(false);
        }

        #[unsafe(method(webViewWebContentProcessDidTerminate:))]
        fn terminated(&self, _view: &WKWebView) {
            self.ivars().settle(false);
        }
    }

    unsafe impl WKScriptMessageHandler for Link {
        #[unsafe(method(userContentController:didReceiveScriptMessage:))]
        fn heard(&self, _controller: &WKUserContentController, message: &WKScriptMessage) {
            // SAFETY: main-thread getters.
            let (body, view) = unsafe { (message.body(), message.webView()) };
            if let Some(word) = body.downcast_ref::<NSString>() {
                self.ivars().hear(&word.to_string(), view.as_deref());
            }
        }
    }
);

impl Link {
    fn new(mtm: MainThreadMarker, desk: Rc<Desk>) -> Retained<Self> {
        let this = Self::alloc(mtm).set_ivars(desk);
        // SAFETY: NSObject's `init`.
        unsafe { msg_send![super(this), init] }
    }
}

/// An open media player: a web view in the app's window, counted in [`live_controllers`](super::live_controllers) until
/// it closes. Use it only on the main thread. Dropping it closes it, as [`close`](Self::close) does.
pub struct MediaViewer {
    view: Retained<WKWebView>,
    desk: Rc<Desk>,
    /// The view holds its navigation delegate weakly.
    _link: Retained<Link>,
    /// Gives up on a file that says nothing ([`IDLE`]).
    timer: Retained<NSTimer>,
    _counted: Counted,
}

impl MediaViewer {
    /// Opens a player for `source` at `bounds` (physical pixels in `parent`): a `<video>` player, or an `<audio>` one. It
    /// keeps nothing on disk, so the folder Windows uses is not. `spawn` runs the tasks that answer reads.
    ///
    /// It returns once the file can play, and fails when macOS cannot play it. Dropped before then (a caller that stops
    /// waiting), or failing, the player is closed again.
    pub async fn open(
        parent: ParentView,
        bounds: Bounds,
        source: Arc<dyn MediaSource>,
        video: bool,
        _user_data_folder: &Path,
        spawn: Spawn,
    ) -> Result<Self, MediaError> {
        let (viewer, opened) = Self::load(parent, bounds, source, video, spawn)?;
        if opened.await != Ok(true) {
            return Err(MediaError::Page);
        }
        viewer.timer.invalidate();
        viewer.set_bounds(bounds);
        Ok(viewer)
    }

    /// The player, loading beside the window's left edge: hidden, WebKit could hold the file back, and in its place it
    /// would cover whatever the app draws there meanwhile.
    fn load(
        parent: ParentView,
        bounds: Bounds,
        source: Arc<dyn MediaSource>,
        video: bool,
        spawn: Spawn,
    ) -> Result<(Self, oneshot::Receiver<bool>), MediaError> {
        let refused = |what: &str| MediaError::WebView(ComError(what.to_owned()));
        let mtm = MainThreadMarker::new().ok_or_else(|| refused("not on the main thread"))?;
        let url = NSURL::URLWithString(&NSString::from_str(SCHEME_URL))
            .ok_or_else(|| refused("no address"))?;
        let (opening, opened) = oneshot::channel();
        let desk = Rc::new(Desk {
            total: source.len(),
            content_type: media_type(source.content_type()).to_owned(),
            source,
            video,
            spawn,
            tasks: RefCell::default(),
            opened: RefCell::new(Some(opening)),
            active: Cell::new(Instant::now()),
            keyboard: RefCell::default(),
        });
        let link = Link::new(mtm, desk.clone());
        // SAFETY: plain WebKit calls on objects made here, on the main thread.
        let view = unsafe {
            let config = WKWebViewConfiguration::new(mtm);
            config.setWebsiteDataStore(&WKWebsiteDataStore::nonPersistentDataStore(mtm));
            config.setAllowsAirPlayForMediaPlayback(false);
            // Tab reaches the player's buttons whatever the Mac's keyboard setting says, as on Windows.
            config.preferences().setTabFocusesLinks(true);
            config.setURLSchemeHandler_forURLScheme(
                Some(ProtocolObject::from_ref(&*link)),
                &NSString::from_str(SCHEME),
            );
            let world = WKContentWorld::defaultClientWorld(mtm);
            let content = config.userContentController();
            content.addScriptMessageHandler_contentWorld_name(
                ProtocolObject::from_ref(&*link),
                &world,
                &NSString::from_str(HANDLER),
            );
            content.addUserScript(
                &WKUserScript::initWithSource_injectionTime_forMainFrameOnly_inContentWorld(
                    WKUserScript::alloc(mtm),
                    &NSString::from_str(WATCH),
                    WKUserScriptInjectionTime::AtDocumentEnd,
                    true,
                    &world,
                ),
            );
            let zero = NSRect::new(NSPoint::new(0.0, 0.0), NSSize::new(0.0, 0.0));
            let view = WKWebView::initWithFrame_configuration(WKWebView::alloc(mtm), zero, &config);
            view.setNavigationDelegate(Some(ProtocolObject::from_ref(&*link)));
            view.setAllowsLinkPreview(false);
            view
        };
        let weak = Rc::downgrade(&desk);
        let idle = RcBlock::new(move |_: NonNull<NSTimer>| {
            if let Some(desk) = weak.upgrade()
                && desk.active.get().elapsed() >= IDLE
            {
                desk.settle(false);
            }
        });
        // SAFETY: made on the main thread, whose run loop is the only one to call the block.
        let timer = unsafe {
            NSTimer::scheduledTimerWithTimeInterval_repeats_block(IDLE_CHECK, true, &idle)
        };
        // From here on, dropping it closes it.
        let viewer = Self {
            view,
            desk,
            _link: link,
            timer,
            _counted: Counted::new(),
        };
        parent.0.addSubview(&viewer.view);
        let width = bounds.right.saturating_sub(bounds.left);
        viewer.set_bounds(Bounds {
            left: width.saturating_neg(),
            right: 0,
            ..bounds
        });
        // SAFETY: a plain call on the view, on the main thread.
        let _ = unsafe { viewer.view.loadRequest(&NSURLRequest::requestWithURL(&url)) };
        Ok((viewer, opened))
    }

    /// Moves the player to `bounds`, in physical pixels in the parent. The app calls it when the viewer's frame moves or
    /// the display scale changes, after the draw (`window.defer`).
    pub fn set_bounds(&self, bounds: Bounds) {
        // SAFETY: reading the view's own superview on the main thread.
        let (Some(window), Some(parent)) = (self.view.window(), unsafe { self.view.superview() })
        else {
            return;
        };
        let scale = window.backingScaleFactor();
        let edge = |value: i32| f64::from(value) / scale;
        let height = edge(bounds.bottom) - edge(bounds.top);
        let y = if parent.isFlipped() {
            edge(bounds.top)
        } else {
            parent.bounds().size.height - edge(bounds.bottom)
        };
        let width = edge(bounds.right) - edge(bounds.left);
        self.view.setFrame(NSRect::new(
            NSPoint::new(edge(bounds.left), y),
            NSSize::new(width, height),
        ));
    }

    /// Shows or hides the player. Hidden, it goes on playing: its sound is still heard.
    pub fn set_visible(&self, visible: bool) {
        self.view.setHidden(!visible);
    }

    /// Gives the player the keyboard: when the viewer opens, or when Tab comes to it from the app's controls.
    pub fn focus(&self) {
        let Some(window) = self.view.window() else {
            return;
        };
        let _ = window.makeFirstResponder(Some(&self.view));
        // SAFETY: a script of the app's own, in its own world, on the main thread.
        unsafe {
            let world = WKContentWorld::defaultClientWorld(MainThreadMarker::from(&*self.view));
            self.view
                .evaluateJavaScript_inFrame_inContentWorld_completionHandler(
                    &NSString::from_str(FOCUS),
                    None,
                    &world,
                    None,
                );
        }
    }

    /// Hands the keyboard back to the app. `leave` is called when Tab or Shift+Tab moves past the player's first or last
    /// control, `keys(key, ctrl, shift, alt)` for Escape, the only key the app takes from the player; the app's view has
    /// the keyboard again by then. Both run inside WebKit's callback: they may only hand the news on. Call it once.
    pub fn on_keyboard(
        &self,
        leave: impl FnMut(FocusDirection) + 'static,
        keys: impl FnMut(u32, bool, bool, bool) -> bool + 'static,
    ) -> Result<(), MediaError> {
        *self.desk.keyboard.borrow_mut() = Some(Keyboard {
            leave: Box::new(leave),
            keys: Box::new(keys),
        });
        Ok(())
    }

    /// Raises the shield: a picture of the player taken now, while it shows, then the player hidden, so the app can draw
    /// the picture in its place and a menu or dialog over it. The picture is empty if WebKit could not take one. It
    /// waits for WebKit without a limit, as on Windows.
    pub fn raise_shield(&self) -> impl Future<Output = Shield> + use<> {
        let view = self.view.clone();
        async move {
            let (done, taken) = oneshot::channel();
            let done = RefCell::new(Some(done));
            let block = RcBlock::new(move |image: *mut NSImage, _error: *mut NSError| {
                // SAFETY: WebKit gives a live image or null.
                let png = unsafe { image.as_ref() }.and_then(png_of);
                if let Some(done) = done.borrow_mut().take() {
                    let _ = done.send(png);
                }
            });
            // SAFETY: a plain call on the view, on the main thread; WebKit copies the block.
            unsafe { view.takeSnapshotWithConfiguration_completionHandler(None, &block) };
            drop(block);
            let png = taken.await.ok().flatten().unwrap_or_default();
            if png.is_empty() {
                log::warn!("media player shield without a picture");
            }
            view.setHidden(true);
            let (width, height) = png_size(&png).unwrap_or((0, 0));
            Shield { png, width, height }
        }
    }

    /// Lowers the shield: the live player comes back.
    pub fn lower_shield(&self) {
        self.set_visible(true);
    }

    /// Closes the player: its sound stops, its view leaves the window, and it is no longer counted. A read still on its
    /// way finishes, and its answer goes nowhere.
    pub fn close(self) {
        drop(self);
    }
}

impl Drop for MediaViewer {
    fn drop(&mut self) {
        self.timer.invalidate();
        // No request is answered from here on.
        let tasks = self.desk.tasks.take();
        drop(tasks);
        self.desk.keyboard.take();
        // SAFETY: plain calls on the player's own view, on the main thread.
        unsafe {
            // At once: the view itself goes when WebKit lets go of it, which may be later.
            self.view
                .setAllMediaPlaybackSuspended_completionHandler(true, None);
            self.view
                .closeAllMediaPresentationsWithCompletionHandler(None);
            self.view.stopLoading();
            self.view.setNavigationDelegate(None);
            let content = self.view.configuration().userContentController();
            content.removeAllScriptMessageHandlers();
        }
        give_keyboard_back(&self.view);
        self.view.removeFromSuperview();
    }
}

/// The keyboard leaves the player (its view, or one inside it) for the app's own view.
fn give_keyboard_back(view: &WKWebView) {
    // SAFETY: reading the view's own superview on the main thread.
    let (Some(window), Some(parent)) = (view.window(), unsafe { view.superview() }) else {
        return;
    };
    let mine = window
        .firstResponder()
        .and_then(|responder| responder.downcast::<NSView>().ok())
        .is_some_and(|holder| holder.isDescendantOf(view));
    if mine {
        let parent: &NSResponder = &parent;
        let _ = window.makeFirstResponder(Some(parent));
    }
}

fn png_of(image: &NSImage) -> Option<Vec<u8>> {
    let picture = NSBitmapImageRep::imageRepWithData(&*image.TIFFRepresentation()?)?;
    // SAFETY: no properties are given, so none has a wrong type.
    let png = unsafe {
        picture.representationUsingType_properties(NSBitmapImageFileType::PNG, &NSDictionary::new())
    }?;
    Some(png.to_vec())
}
