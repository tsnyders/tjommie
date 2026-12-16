//! Spike SP7b (macOS 0.9.0, plan S4): can the Safari engine (WKWebView) be an agent's browser instead of Chrome? Throwaway
//! code on `mac/sp7b-webkit-spike`; not for merging. Findings: docs/superpowers/spikes/2026-12-16-sp7b-webkit.md.
//!
//! Run on a Mac, from `tjommie-rs`: `cargo run -p desktop-host --example sp7b_webkit`. It opens a few windows for about
//! two minutes, then prints one JSON block between `=== SP7B RESULT BEGIN ===` and `=== SP7B RESULT END ===`.
//! - `SP7B_INSTANCES`: web views in the cost run (default 3).
//! - `SP7B_CHROME`: the Chrome binary for the side-by-side cost (default: Google Chrome in /Applications); `none` skips it.
//! - `SP7B_DND=0`: skip the HTML5 drag and drop (run 1 showed it does not hang); the JSON then says it was skipped.
//! - `SP7B_FULL=1`: also run the run 1-2 input matrix and editing checks (settled; off by default in round 3).
//!
//! Round 3 adds: throttling with WebKit's private switches, an invisible window and a 1x1 pt window; every hover
//! path; a stepwise store removal; and Chrome with one browser context per agent over a CDP pipe. Each phase runs
//! on its own (a panic is recorded as `{"panicked": ...}`) and prints a `SP7B step:` line to stderr.
//!
//! It answers: (1) does a `WKUserScript` with forMainFrameOnly=false reach same- and cross-origin iframes, and how fast
//! can it post messages; (2) do native `NSEvent`s reach the page as trusted events with the window visible, hidden,
//! off-screen and minimised, plus IME and Cmd shortcuts; (3) per-agent `WKWebsiteDataStore(forIdentifier:)`; (4) memory
//! and CPU per web view, idle and busy, beside one Chrome per agent; (5) the agent tools it can serve.

#[cfg(not(target_os = "macos"))]
fn main() {}

#[cfg(target_os = "macos")]
fn main() {
    mac::run();
}

// Throwaway spike: JSON replies are read with serde_json's `value["key"]` (Null when absent, never a panic on a Value),
// and `ps`/Chrome are started directly (spawn::command() exists for Windows' CREATE_NO_WINDOW; this is macOS only).
// `activateIgnoringOtherApps` is deprecated on 14 but is what brings an unbundled binary's window to the front.
#[cfg(target_os = "macos")]
#[allow(clippy::indexing_slicing, clippy::disallowed_methods, deprecated)]
mod mac {
    use std::cell::RefCell;
    use std::collections::{BTreeMap, BTreeSet, HashMap};
    use std::ffi::CStr;
    use std::io::{Read as _, Write as _};
    use std::net::{TcpListener, TcpStream};
    use std::os::fd::FromRawFd as _;
    use std::os::unix::process::CommandExt as _;
    use std::panic::AssertUnwindSafe;
    use std::process::{Command, Stdio};
    use std::ptr::NonNull;
    use std::rc::Rc;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::mpsc;
    use std::time::{Duration, Instant};

    use block2::RcBlock;
    use objc2::rc::{Retained, autoreleasepool};
    use objc2::runtime::{
        AnyClass, AnyObject, Bool, Imp, MessageReceiver as _, NSObject, NSObjectProtocol,
        ProtocolObject, Sel,
    };
    use objc2::{
        ClassType as _, DefinedClass as _, MainThreadMarker, MainThreadOnly, define_class,
        msg_send, sel,
    };
    use objc2_app_kit::{
        NSApplication, NSApplicationActivationPolicy, NSBackingStoreType, NSEvent, NSEventMask,
        NSEventModifierFlags, NSEventType, NSImage, NSResponder, NSScreen, NSView, NSWindow,
        NSWindowCollectionBehavior, NSWindowDidBecomeKeyNotification, NSWindowOcclusionState,
        NSWindowSharingType, NSWindowStyleMask,
    };
    use objc2_foundation::{
        NSActivityOptions, NSArray, NSDate, NSDefaultRunLoopMode, NSError, NSNotFound,
        NSNotificationCenter, NSPoint, NSProcessInfo, NSRange, NSRect, NSSize, NSString, NSURL,
        NSURLRequest, NSUUID,
    };
    use objc2_web_kit::{
        WKContentWorld, WKFindResult, WKFrameInfo, WKInactiveSchedulingPolicy,
        WKOpenPanelParameters, WKScriptMessage, WKScriptMessageHandler, WKUIDelegate,
        WKUserContentController, WKUserScript, WKUserScriptInjectionTime, WKWebView,
        WKWebViewConfiguration, WKWebsiteDataStore,
    };
    use serde_json::{Value, json};

    const W: f64 = 1000.0;
    const H: f64 = 700.0;

    /// The recorder stand-in (SP8 brings rrweb): injected at document start into every frame, in the page's world.
    /// It reports where it runs, every DOM mutation batch, console.log and errors, and can post a burst on request.
    const RECORDER: &str = r#"(()=>{const h=window.webkit&&webkit.messageHandlers&&webkit.messageHandlers.sp7b;if(!h)return;
const href=location.href;const p=o=>h.postMessage(JSON.stringify(o));
p({k:'hello',href,top:window===window.top});
const c=console.log;console.log=function(...a){p({k:'console',href,text:a.map(String).join(' ')});return c.apply(this,a)};
addEventListener('error',e=>p({k:'error',href,text:String(e.message)}));
new MutationObserver(ms=>p({k:'mut',href,n:ms.length})).observe(document,{subtree:true,childList:true,attributes:true,characterData:true});
window.__sp7bBurst=(n,size)=>{const pad='x'.repeat(size);const t=performance.now();
for(let i=0;i<n;i++)h.postMessage('{"k":"b","i":'+i+',"p":"'+pad+'"}');return performance.now()-t};})();"#;

    /// The same idea in an isolated content world: the page's own scripts can neither see nor forge it.
    const ISOLATED: &str = r#"(()=>{const h=window.webkit&&webkit.messageHandlers&&webkit.messageHandlers.sp7bIso;
if(h)h.postMessage(JSON.stringify({k:'iso',href:location.href,sees:document.title!==undefined}));})();"#;

    fn main_page(port: u16) -> String {
        format!(
            r#"<!doctype html><title>SP7B main</title><body style="font:16px system-ui;margin:0">
<button id=b style="position:absolute;left:20px;top:20px;width:120px;height:40px">click me</button>
<input id=t style="position:absolute;left:20px;top:80px;width:300px;height:30px">
<input id=t2 style="position:absolute;left:20px;top:130px;width:300px;height:30px">
<div id=h style="position:absolute;left:360px;top:20px;width:100px;height:40px;background:#ddd">hover</div>
<div id=d style="position:absolute;left:360px;top:80px;width:60px;height:60px;background:#9cf;user-select:none">drag</div>
<div id=src draggable=true style="position:absolute;left:480px;top:20px;width:80px;height:40px;background:#fc9">dnd</div>
<div id=dst style="position:absolute;left:480px;top:80px;width:80px;height:60px;background:#cfc">drop</div>
<select id=s style="position:absolute;left:20px;top:180px"><option>one<option>two<option>three</select>
<input id=f type=file style="position:absolute;left:200px;top:180px">
<p id=m style="position:absolute;left:20px;top:210px">needle 0</p>
<iframe id=same src="/child?same" style="position:absolute;left:20px;top:260px;width:300px;height:120px"></iframe>
<iframe id=cross src="http://localhost:{port}/child?cross" style="position:absolute;left:340px;top:260px;width:300px;height:120px"></iframe>
<script>
const S=window.S={{clicks:0,ev:[],comp:[],hover:0,hoverEv:[],moves:0,lastMove:null,drag:0,dragMoves:0,dragButtons:0,dnd:[],file:'',selectEv:[],fps:0,tick:0}};
const log=e=>{{if(S.ev.length<200)S.ev.push(e.type+':'+(e.target.id||e.target.tagName)+':'+e.isTrusted)}};
b.addEventListener('click',e=>{{S.clicks++;log(e)}});
for(const k of ['keydown','keyup','beforeinput','input']){{t.addEventListener(k,log);t2.addEventListener(k,log)}}
for(const k of ['compositionstart','compositionupdate','compositionend'])t.addEventListener(k,e=>S.comp.push(e.type+':'+e.data));
h.addEventListener('mouseover',e=>{{S.hover++;log(e)}});
for(const k of ['mouseover','mouseenter','pointerover','mousemove'])h.addEventListener(k,e=>{{if(S.hoverEv.length<20)S.hoverEv.push(k+':'+e.isTrusted)}});
let dragging=false;d.addEventListener('mousedown',e=>{{dragging=true;S.dragStart=e.clientX;log(e)}});
// Every mousemove on the page: does WebKit deliver moves at all, and where. The drag no longer needs e.buttons:
// WebKit fills it from the real mouse ([NSEvent pressedMouseButtons]), so a synthetic drag reports 0.
addEventListener('mousemove',e=>{{S.moves++;S.lastMove=[e.clientX,e.clientY,e.buttons,e.isTrusted];
if(dragging){{S.dragMoves++;S.dragButtons=Math.max(S.dragButtons,e.buttons);S.drag=Math.round(e.clientX-S.dragStart)}}}});
addEventListener('mouseup',()=>{{dragging=false}});
const dnd=e=>{{if(S.dnd.length<40)S.dnd.push(e.type+':'+(e.target.id||e.target.tagName)+':'+e.isTrusted)}};
for(const k of ['mousedown','dragstart','drag','dragend'])src.addEventListener(k,dnd);
src.addEventListener('dragstart',e=>e.dataTransfer.setData('text/plain','x'));
for(const k of ['dragenter','dragover','drop'])dst.addEventListener(k,e=>{{e.preventDefault();dnd(e)}});
for(const k of ['input','change'])s.addEventListener(k,e=>S.selectEv.push(k+':'+s.value+':'+e.isTrusted));
f.addEventListener('change',()=>{{S.file=[...f.files].map(x=>x.name+':'+x.size).join(',')}});
let frames=0;(function r(){{frames++;requestAnimationFrame(r)}})();let ticks=0;setInterval(()=>ticks++,10);
setInterval(()=>{{S.fps=frames;frames=0;S.tick=ticks;ticks=0}},1000);
</script>"#
        )
    }

    const CHILD: &str = "<!doctype html><title>SP7B child</title><p id=c>child</p>\
<script>setInterval(()=>{document.getElementById('c').textContent='child '+Date.now()},500)</script>";

    const IDLE: &str = "<!doctype html><title>SP7B idle</title><body style='font:16px system-ui'>\
<h1>Idle page</h1><p>Static text, no scripts, no timers.</p><p>Lorem ipsum dolor sit amet.</p>";

    /// A busy page: a full canvas redraw and 50 text changes among 500 nodes every frame (rrweb's worst kind of page).
    const BUSY: &str = "<!doctype html><title>SP7B busy</title><body style='font:12px system-ui;margin:0'>\
<canvas id=c width=800 height=300></canvas><div id=g></div><script>\
const g=document.getElementById('g');for(let i=0;i<500;i++){const d=document.createElement('span');d.textContent=i+' ';g.appendChild(d)}\
const x=c.getContext('2d');let n=0,frames=0;window.S={fps:0};setInterval(()=>{S.fps=frames;frames=0},1000);\
(function f(){frames++;n++;x.fillStyle='hsl('+(n%360)+',80%,60%)';x.fillRect(0,0,800,300);\
for(let i=0;i<50;i++)g.children[(n*7+i*13)%500].textContent=(n+i)+' ';requestAnimationFrame(f)})()</script>";

    const ISO: &str = "<!doctype html><title>SP7B iso</title><p>isolation</p>";

    // ---------------------------------------------------------------- the local test server (two origins, one port)

    fn start_server() -> Option<u16> {
        let listener = TcpListener::bind("127.0.0.1:0").ok()?;
        let port = listener.local_addr().ok()?.port();
        std::thread::spawn(move || {
            for stream in listener.incoming().flatten() {
                std::thread::spawn(move || serve(stream, port));
            }
        });
        Some(port)
    }

    fn serve(mut s: TcpStream, port: u16) {
        let mut buf = [0u8; 8192];
        let n = s.read(&mut buf).unwrap_or(0);
        let req = String::from_utf8_lossy(buf.get(..n).unwrap_or_default()).into_owned();
        let path = req.split_whitespace().nth(1).unwrap_or("/").to_owned();
        let body = match path.split('?').next().unwrap_or("/") {
            "/main" => main_page(port),
            "/child" => CHILD.to_owned(),
            "/busy" => BUSY.to_owned(),
            "/iso" => ISO.to_owned(),
            _ => IDLE.to_owned(),
        };
        let head = format!(
            "HTTP/1.1 200 OK\r\nContent-Type: text/html; charset=utf-8\r\nContent-Length: {}\r\n\
Cache-Control: no-store\r\nConnection: close\r\n\r\n",
            body.len()
        );
        let _ = s.write_all(head.as_bytes());
        let _ = s.write_all(body.as_bytes());
    }

    // ---------------------------------------------------------------- the script message handler (the recorder's sink)

    #[derive(Default)]
    struct Stats {
        hellos: Vec<Value>,
        frames: HashMap<String, Retained<WKFrameInfo>>,
        mut_main: u64,
        mut_origins: BTreeSet<String>,
        muts: u64,
        console: Vec<String>,
        burst_n: u64,
        burst_bytes: u64,
        burst_last: Option<Instant>,
        iso: Vec<Value>,
    }

    struct HandlerIvars {
        stats: RefCell<Stats>,
    }

    define_class!(
        #[unsafe(super(NSObject))]
        #[thread_kind = MainThreadOnly]
        #[name = "Sp7bMessageHandler"]
        #[ivars = HandlerIvars]
        struct Handler;

        unsafe impl NSObjectProtocol for Handler {}

        unsafe impl WKScriptMessageHandler for Handler {
            #[unsafe(method(userContentController:didReceiveScriptMessage:))]
            fn did_receive(
                &self,
                _controller: &WKUserContentController,
                message: &WKScriptMessage,
            ) {
                self.receive(message);
            }
        }
    );

    impl Handler {
        fn new(mtm: MainThreadMarker) -> Retained<Self> {
            let this = Self::alloc(mtm).set_ivars(HandlerIvars {
                stats: RefCell::new(Stats::default()),
            });
            unsafe { msg_send![super(this), init] }
        }

        fn stats(&self) -> std::cell::RefMut<'_, Stats> {
            self.ivars().stats.borrow_mut()
        }

        fn receive(&self, message: &WKScriptMessage) {
            let body = unsafe { message.body() };
            let text = body
                .downcast_ref::<NSString>()
                .map(|s| s.to_string())
                .unwrap_or_default();
            let frame = unsafe { message.frameInfo() };
            let is_main = unsafe { frame.isMainFrame() };
            let origin = unsafe { frame.securityOrigin() };
            let origin = format!(
                "{}://{}:{}",
                unsafe { origin.protocol() },
                unsafe { origin.host() },
                unsafe { origin.port() }
            );
            let mut st = self.stats();
            if text.starts_with("{\"k\":\"b\"") {
                st.burst_n += 1;
                st.burst_bytes += text.len() as u64;
                st.burst_last = Some(Instant::now());
                return;
            }
            let name = unsafe { message.name() }.to_string();
            let v: Value = serde_json::from_str(&text).unwrap_or(Value::Null);
            if name == "sp7bIso" {
                st.iso
                    .push(json!({ "href": v["href"], "native_main_frame": is_main }));
                return;
            }
            let href = v["href"].as_str().unwrap_or_default().to_owned();
            match v["k"].as_str().unwrap_or_default() {
                "hello" => {
                    let kind = if href.contains("?cross") {
                        "cross"
                    } else if href.contains("?same") {
                        "same"
                    } else {
                        "main"
                    };
                    st.frames.insert(kind.to_owned(), frame.clone());
                    st.hellos.push(json!({
                        "kind": kind, "href": href, "js_top": v["top"],
                        "native_main_frame": is_main, "native_origin": origin,
                    }));
                }
                "mut" => {
                    st.muts += 1;
                    if is_main {
                        st.mut_main += 1;
                    }
                    st.mut_origins.insert(origin);
                }
                "console" | "error" if st.console.len() < 50 => {
                    st.console.push(format!(
                        "{origin} {}",
                        v["text"].as_str().unwrap_or_default()
                    ));
                }
                _ => {}
            }
        }
    }

    // ---------------------------------------------------------------- the UI delegate: dialogs and file upload

    #[derive(Default)]
    struct UiLog {
        dialogs: Vec<String>,
        open_panels: u32,
        upload: Option<String>,
    }

    struct UiIvars {
        log: RefCell<UiLog>,
    }

    define_class!(
        #[unsafe(super(NSObject))]
        #[thread_kind = MainThreadOnly]
        #[name = "Sp7bUiDelegate"]
        #[ivars = UiIvars]
        struct UiDelegate;

        unsafe impl NSObjectProtocol for UiDelegate {}

        unsafe impl WKUIDelegate for UiDelegate {
            #[unsafe(method(webView:runJavaScriptAlertPanelWithMessage:initiatedByFrame:completionHandler:))]
            fn alert(
                &self,
                _view: &WKWebView,
                message: &NSString,
                _frame: &WKFrameInfo,
                done: &block2::DynBlock<dyn Fn()>,
            ) {
                self.ivars()
                    .log
                    .borrow_mut()
                    .dialogs
                    .push(format!("alert:{message}"));
                done.call(());
            }

            #[unsafe(method(webView:runJavaScriptConfirmPanelWithMessage:initiatedByFrame:completionHandler:))]
            fn confirm(
                &self,
                _view: &WKWebView,
                message: &NSString,
                _frame: &WKFrameInfo,
                done: &block2::DynBlock<dyn Fn(Bool)>,
            ) {
                self.ivars()
                    .log
                    .borrow_mut()
                    .dialogs
                    .push(format!("confirm:{message}"));
                done.call((Bool::YES,));
            }

            #[unsafe(method(webView:runOpenPanelWithParameters:initiatedByFrame:completionHandler:))]
            fn open_panel(
                &self,
                _view: &WKWebView,
                _parameters: &WKOpenPanelParameters,
                _frame: &WKFrameInfo,
                done: &block2::DynBlock<dyn Fn(*mut NSArray<NSURL>)>,
            ) {
                let mut log = self.ivars().log.borrow_mut();
                log.open_panels += 1;
                match &log.upload {
                    Some(path) => {
                        let url = NSURL::fileURLWithPath(&NSString::from_str(path));
                        let urls = NSArray::from_retained_slice(&[url]);
                        done.call((Retained::as_ptr(&urls).cast_mut(),));
                    }
                    None => done.call((std::ptr::null_mut(),)),
                }
            }
        }
    );

    impl UiDelegate {
        fn new(mtm: MainThreadMarker) -> Retained<Self> {
            let this = Self::alloc(mtm).set_ivars(UiIvars {
                log: RefCell::new(UiLog::default()),
            });
            unsafe { msg_send![super(this), init] }
        }
    }

    // ---------------------------------------------------------------- the agent window: always "key", never constrained

    // WebKit on the Mac handles a mouse move with no button down only as a scrollbar update unless the page is active
    // (WebPage.cpp: `focusController().isActive()`), and the page is active only while its window is key. An agent's
    // window is never the key window, so hover cannot work in it. Run 2 tries the public override point: a window
    // subclass that says it is key, and that does not let AppKit pull it back onto a screen when it is parked off-screen.
    define_class!(
        #[unsafe(super(NSWindow, NSResponder, NSObject))]
        #[thread_kind = MainThreadOnly]
        #[name = "Sp7bAgentWindow"]
        struct AgentWindow;

        impl AgentWindow {
            #[unsafe(method(isKeyWindow))]
            fn is_key_window(&self) -> bool {
                true
            }

            #[unsafe(method(canBecomeKeyWindow))]
            fn can_become_key_window(&self) -> bool {
                true
            }

            #[unsafe(method(constrainFrameRect:toScreen:))]
            fn constrain_frame_rect(&self, rect: NSRect, _screen: *mut AnyObject) -> NSRect {
                rect
            }
        }
    );

    // ---------------------------------------------------------------- run loop, windows, JavaScript

    fn ns(s: &str) -> Retained<NSString> {
        NSString::from_str(s)
    }

    /// Runs the event loop for `d`. Each turn drains an autorelease pool: run 1 had none, so closed windows, web views
    /// and data stores were never freed (extra WebContent processes, "Data store is in use").
    fn pump(app: &NSApplication, d: Duration) {
        let end = Instant::now() + d;
        loop {
            let left = end.saturating_duration_since(Instant::now());
            if left.is_zero() {
                break;
            }
            autoreleasepool(|_| {
                let until = NSDate::dateWithTimeIntervalSinceNow(left.as_secs_f64().min(0.02));
                let ev = app.nextEventMatchingMask_untilDate_inMode_dequeue(
                    NSEventMask::Any,
                    Some(&until),
                    unsafe { NSDefaultRunLoopMode },
                    true,
                );
                if let Some(ev) = ev {
                    app.sendEvent(&ev);
                }
            });
        }
    }

    fn wait(app: &NSApplication, timeout: Duration, cond: impl Fn() -> bool) -> bool {
        let end = Instant::now() + timeout;
        while Instant::now() < end {
            if cond() {
                return true;
            }
            pump(app, Duration::from_millis(10));
        }
        cond()
    }

    struct Probe {
        window: Retained<NSWindow>,
        view: Retained<WKWebView>,
    }

    /// The window class: AppKit's own, or the agent window that says it is key.
    #[derive(Clone, Copy, PartialEq)]
    enum Kind {
        Plain,
        Agent,
    }

    fn titled() -> NSWindowStyleMask {
        NSWindowStyleMask::Titled
            | NSWindowStyleMask::Closable
            | NSWindowStyleMask::Miniaturizable
            | NSWindowStyleMask::Resizable
    }

    impl Probe {
        fn new(
            mtm: MainThreadMarker,
            config: &WKWebViewConfiguration,
            title: &str,
            at: f64,
            kind: Kind,
        ) -> Self {
            let rect = NSRect::new(NSPoint::new(at, at), NSSize::new(W, H));
            Self::build(mtm, config, title, rect, titled(), kind)
        }

        /// A window with content `rect`; the web view is always W x H. A smaller window holds it in a plain view that
        /// does not resize its subviews, so the page keeps the full viewport (the 1x1 pt window).
        fn build(
            mtm: MainThreadMarker,
            config: &WKWebViewConfiguration,
            title: &str,
            rect: NSRect,
            style: NSWindowStyleMask,
            kind: Kind,
        ) -> Self {
            let window = if kind == Kind::Agent {
                let w: Retained<AgentWindow> = unsafe {
                    msg_send![AgentWindow::alloc(mtm), initWithContentRect: rect, styleMask: style,
                        backing: NSBackingStoreType::Buffered, defer: false]
                };
                Retained::into_super(w)
            } else {
                unsafe {
                    NSWindow::initWithContentRect_styleMask_backing_defer(
                        NSWindow::alloc(mtm),
                        rect,
                        style,
                        NSBackingStoreType::Buffered,
                        false,
                    )
                }
            };
            unsafe { window.setReleasedWhenClosed(false) };
            window.setTitle(&ns(title));
            window.setAcceptsMouseMovedEvents(true);
            let frame = NSRect::new(NSPoint::new(0.0, 0.0), NSSize::new(W, H));
            let view = unsafe {
                WKWebView::initWithFrame_configuration(WKWebView::alloc(mtm), frame, config)
            };
            if rect.size.width < W || rect.size.height < H {
                let holder = NSView::initWithFrame(
                    NSView::alloc(mtm),
                    NSRect::new(NSPoint::new(0.0, 0.0), rect.size),
                );
                holder.setAutoresizesSubviews(false);
                holder.addSubview(&view);
                window.setContentView(Some(&holder));
            } else {
                window.setContentView(Some(&view));
            }
            Probe { window, view }
        }

        fn web_pid(&self) -> Option<i32> {
            let responds: bool =
                unsafe { msg_send![&*self.view, respondsToSelector: sel!(_webProcessIdentifier)] };
            if !responds {
                return None;
            }
            let pid: i32 = unsafe { msg_send![&*self.view, _webProcessIdentifier] };
            (pid > 0).then_some(pid)
        }

        /// Tears the view down and frees it (inside a pool), so its WebContent process and data store are let go.
        fn close(self, app: &NSApplication) {
            autoreleasepool(|_| {
                unsafe { self.view.stopLoading() };
                self.view.removeFromSuperview();
                self.window.setContentView(None);
                self.window.close();
                drop(self);
            });
            pump(app, Duration::from_millis(300));
        }
    }

    fn config(
        mtm: MainThreadMarker,
        handler: Option<&Handler>,
        store: Option<&WKWebsiteDataStore>,
        no_throttle: bool,
    ) -> Retained<WKWebViewConfiguration> {
        let cfg = unsafe { WKWebViewConfiguration::new(mtm) };
        if no_throttle {
            // macOS 14+: keep the page at full speed while its view is not visible (default: Throttle).
            let prefs = unsafe { cfg.preferences() };
            unsafe { prefs.setInactiveSchedulingPolicy(WKInactiveSchedulingPolicy::None) };
        }
        let ucc = unsafe { WKUserContentController::new(mtm) };
        if let Some(handler) = handler {
            let handler = ProtocolObject::from_ref(handler);
            let script = unsafe {
                WKUserScript::initWithSource_injectionTime_forMainFrameOnly(
                    WKUserScript::alloc(mtm),
                    &ns(RECORDER),
                    WKUserScriptInjectionTime::AtDocumentStart,
                    false,
                )
            };
            unsafe { ucc.addUserScript(&script) };
            unsafe { ucc.addScriptMessageHandler_name(handler, &ns("sp7b")) };
            let world = unsafe { WKContentWorld::worldWithName(&ns("sp7b"), mtm) };
            let iso = unsafe {
                WKUserScript::initWithSource_injectionTime_forMainFrameOnly_inContentWorld(
                    WKUserScript::alloc(mtm),
                    &ns(ISOLATED),
                    WKUserScriptInjectionTime::AtDocumentEnd,
                    false,
                    &world,
                )
            };
            unsafe { ucc.addUserScript(&iso) };
            unsafe {
                ucc.addScriptMessageHandler_contentWorld_name(handler, &world, &ns("sp7bIso"))
            };
        }
        unsafe { cfg.setUserContentController(&ucc) };
        if let Some(store) = store {
            unsafe { cfg.setWebsiteDataStore(store) };
        }
        cfg
    }

    type JsResult = Rc<RefCell<Option<Result<String, String>>>>;

    fn js_block(out: JsResult) -> RcBlock<dyn Fn(*mut AnyObject, *mut NSError)> {
        RcBlock::new(move |res: *mut AnyObject, err: *mut NSError| {
            let v = if let Some(err) = unsafe { err.as_ref() } {
                Err(err.localizedDescription().to_string())
            } else if let Some(obj) = unsafe { res.as_ref() } {
                Ok(obj
                    .downcast_ref::<NSString>()
                    .map(|s| s.to_string())
                    .unwrap_or_else(|| format!("{obj:?}")))
            } else {
                Ok("null".to_owned())
            };
            *out.borrow_mut() = Some(v);
        })
    }

    /// Runs `js` in the main frame and waits for it. `js` is an expression; its value comes back as JSON.
    fn eval(app: &NSApplication, view: &WKWebView, js: &str) -> Value {
        let out: JsResult = Rc::default();
        let block = js_block(out.clone());
        let src = format!("JSON.stringify((()=>{{return ({js})}})())");
        unsafe { view.evaluateJavaScript_completionHandler(&ns(&src), Some(&block)) };
        wait(app, Duration::from_secs(10), || out.borrow().is_some());
        match out.borrow_mut().take() {
            Some(Ok(s)) => serde_json::from_str(&s).unwrap_or(Value::String(s)),
            Some(Err(e)) => json!({ "js_error": e }),
            None => json!({ "js_error": "timeout" }),
        }
    }

    fn eval_in_frame(
        app: &NSApplication,
        view: &WKWebView,
        frame: &WKFrameInfo,
        js: &str,
    ) -> Value {
        let mtm = MainThreadMarker::from(view);
        let out: JsResult = Rc::default();
        let block = js_block(out.clone());
        let world = unsafe { WKContentWorld::pageWorld(mtm) };
        unsafe {
            view.evaluateJavaScript_inFrame_inContentWorld_completionHandler(
                &ns(js),
                Some(frame),
                &world,
                Some(&block),
            )
        };
        wait(app, Duration::from_secs(10), || out.borrow().is_some());
        match out.borrow_mut().take() {
            Some(Ok(s)) => Value::String(s),
            Some(Err(e)) => json!({ "js_error": e }),
            None => json!({ "js_error": "timeout" }),
        }
    }

    fn load(app: &NSApplication, view: &WKWebView, url: &str) -> bool {
        let Some(u) = NSURL::URLWithString(&ns(url)) else {
            return false;
        };
        let req = NSURLRequest::requestWithURL(&u);
        unsafe { view.loadRequest(&req) };
        let end = Instant::now() + Duration::from_secs(15);
        while Instant::now() < end {
            pump(app, Duration::from_millis(100));
            let v = eval(app, view, "location.href+'|'+document.readyState");
            if v.as_str() == Some(&format!("{url}|complete")) {
                pump(app, Duration::from_millis(300));
                return true;
            }
        }
        false
    }

    // ---------------------------------------------------------------- native input

    #[derive(Clone, Copy)]
    enum Route {
        /// `NSWindow.sendEvent`, as AppKit delivers a real event.
        Window,
        /// The web view's own `NSResponder` methods (`mouseDown:`, `keyDown:` ...), no window routing.
        View,
    }

    fn uptime() -> f64 {
        NSProcessInfo::processInfo().systemUptime()
    }

    fn deliver(p: &Probe, route: Route, ev: &NSEvent) {
        match route {
            Route::Window => p.window.sendEvent(ev),
            Route::View => {
                let v = &p.view;
                match ev.r#type() {
                    NSEventType::LeftMouseDown => v.mouseDown(ev),
                    NSEventType::LeftMouseUp => v.mouseUp(ev),
                    NSEventType::LeftMouseDragged => v.mouseDragged(ev),
                    NSEventType::MouseMoved => v.mouseMoved(ev),
                    NSEventType::MouseEntered => v.mouseEntered(ev),
                    NSEventType::KeyDown => v.keyDown(ev),
                    NSEventType::KeyUp => v.keyUp(ev),
                    _ => {}
                }
            }
        }
    }

    fn mouse_event(p: &Probe, ty: NSEventType, x: f64, y: f64) -> Option<Retained<NSEvent>> {
        // CSS px from the top left of the view are window points from the bottom left (zoom 1, the view's origin is the
        // window's, W x H).
        NSEvent::mouseEventWithType_location_modifierFlags_timestamp_windowNumber_context_eventNumber_clickCount_pressure(
            ty,
            NSPoint::new(x, H - y),
            NSEventModifierFlags::empty(),
            uptime(),
            p.window.windowNumber(),
            None,
            0,
            1,
            1.0,
        )
    }

    fn mouse(p: &Probe, route: Route, ty: NSEventType, x: f64, y: f64) {
        if let Some(ev) = mouse_event(p, ty, x, y) {
            deliver(p, route, &ev);
        }
    }

    /// A `mouseEntered:` as a tracking area would send it (WebKit treats it like a move).
    fn mouse_entered(p: &Probe, route: Route, x: f64, y: f64) {
        if let Some(ev) = enter_event(p, x, y) {
            deliver(p, route, &ev);
        }
    }

    fn enter_event(p: &Probe, x: f64, y: f64) -> Option<Retained<NSEvent>> {
        unsafe {
            NSEvent::enterExitEventWithType_location_modifierFlags_timestamp_windowNumber_context_eventNumber_trackingNumber_userData(
                NSEventType::MouseEntered,
                NSPoint::new(x, H - y),
                NSEventModifierFlags::empty(),
                uptime(),
                p.window.windowNumber(),
                None,
                0,
                0,
                std::ptr::null_mut(),
            )
        }
    }

    /// mouseDown, eight mouseDragged 10 px apart with rising timestamps, mouseUp: the sequence a real drag sends.
    fn drag(
        app: &NSApplication,
        p: &Probe,
        route: Route,
        (x, y): (f64, f64),
        (dx, dy): (f64, f64),
    ) {
        mouse(p, route, NSEventType::LeftMouseDown, x, y);
        pump(app, Duration::from_millis(30));
        for i in 1..=8 {
            let k = f64::from(i) / 8.0;
            mouse(
                p,
                route,
                NSEventType::LeftMouseDragged,
                x + dx * k,
                y + dy * k,
            );
            pump(app, Duration::from_millis(30));
        }
        mouse(p, route, NSEventType::LeftMouseUp, x + dx, y + dy);
        pump(app, Duration::from_millis(300));
    }

    fn click(app: &NSApplication, p: &Probe, route: Route, (x, y): (f64, f64)) {
        mouse(p, route, NSEventType::LeftMouseDown, x, y);
        pump(app, Duration::from_millis(30));
        mouse(p, route, NSEventType::LeftMouseUp, x, y);
        pump(app, Duration::from_millis(60));
    }

    fn key_code(c: char) -> u16 {
        match c {
            'a' => 0,
            's' => 1,
            'd' => 2,
            'f' => 3,
            'h' => 4,
            'g' => 5,
            'z' => 6,
            'x' => 7,
            'c' => 8,
            'v' => 9,
            'b' => 11,
            'q' => 12,
            'w' => 13,
            'e' => 14,
            'r' => 15,
            'y' => 16,
            't' => 17,
            'o' => 31,
            'u' => 32,
            'i' => 34,
            'p' => 35,
            'l' => 37,
            'j' => 38,
            'k' => 40,
            'n' => 45,
            'm' => 46,
            _ => 49,
        }
    }

    fn key_event(
        p: &Probe,
        ty: NSEventType,
        c: char,
        flags: NSEventModifierFlags,
    ) -> Option<Retained<NSEvent>> {
        let s = ns(&c.to_string());
        NSEvent::keyEventWithType_location_modifierFlags_timestamp_windowNumber_context_characters_charactersIgnoringModifiers_isARepeat_keyCode(
            ty,
            NSPoint::new(0.0, 0.0),
            flags,
            uptime(),
            p.window.windowNumber(),
            None,
            &s,
            &s,
            false,
            key_code(c),
        )
    }

    fn type_text(app: &NSApplication, p: &Probe, route: Route, text: &str) {
        for c in text.chars() {
            for ty in [NSEventType::KeyDown, NSEventType::KeyUp] {
                if let Some(ev) = key_event(p, ty, c, NSEventModifierFlags::empty()) {
                    deliver(p, route, &ev);
                }
            }
            pump(app, Duration::from_millis(20));
        }
        pump(app, Duration::from_millis(100));
    }

    fn center(app: &NSApplication, p: &Probe, id: &str) -> (f64, f64) {
        let v = eval(
            app,
            &p.view,
            &format!(
                "(r=>[r.x+r.width/2,r.y+r.height/2])(document.getElementById('{id}').getBoundingClientRect())"
            ),
        );
        (v[0].as_f64().unwrap_or(0.0), v[1].as_f64().unwrap_or(0.0))
    }

    const RESET: &str = "(S.clicks=0,S.ev=[],S.comp=[],S.hover=0,S.hoverEv=[],S.moves=0,S.lastMove=null,S.drag=0,S.dragMoves=0,\
S.dragButtons=0,t.value='',t2.value='',document.activeElement&&document.activeElement.blur(),true)";
    const STATE: &str = "({clicks:S.clicks,value:t.value,value2:t2.value,ev:S.ev,comp:S.comp,hover:S.hover,hover_events:S.hoverEv,\
moves:S.moves,last_move:S.lastMove,drag:S.drag,drag_moves:S.dragMoves,drag_buttons_max:S.dragButtons,\
active:document.activeElement&&document.activeElement.id,has_focus:document.hasFocus(),visibility:document.visibilityState,\
raf_fps:S.fps,interval_10ms_per_s:S.tick})";

    fn input_case(app: &NSApplication, p: &Probe, route: Route) -> Value {
        eval(app, &p.view, RESET);
        p.window.makeFirstResponder(Some(&p.view));
        let b = center(app, p, "b");
        let t = center(app, p, "t");
        let h = center(app, p, "h");
        let d = center(app, p, "d");
        click(app, p, route, b);
        click(app, p, route, t);
        type_text(app, p, route, "ab");
        // Hover: a move on empty page first (so the next one is an entry), then onto #h.
        mouse(p, route, NSEventType::MouseMoved, 700.0, 600.0);
        pump(app, Duration::from_millis(60));
        mouse(p, route, NSEventType::MouseMoved, h.0, h.1);
        pump(app, Duration::from_millis(150));
        let moved = eval(
            app,
            &p.view,
            "({hover:S.hover,moves:S.moves,last_move:S.lastMove})",
        );
        // mouseEntered: straight to the view only (the window would look up a tracking area by number).
        let entered = if matches!(route, Route::View) {
            mouse(p, route, NSEventType::MouseMoved, 700.0, 600.0);
            pump(app, Duration::from_millis(60));
            eval(app, &p.view, "(S.hover=0,true)");
            mouse_entered(p, route, h.0, h.1);
            pump(app, Duration::from_millis(150));
            eval(app, &p.view, "S.hover")
        } else {
            Value::Null
        };
        drag(app, p, route, d, (80.0, 0.0));
        let s = eval(app, &p.view, STATE);
        let ev: Vec<String> = s["ev"]
            .as_array()
            .map(|a| {
                a.iter()
                    .filter_map(|e| e.as_str().map(str::to_owned))
                    .collect()
            })
            .unwrap_or_default();
        let untrusted = ev.iter().filter(|e| e.ends_with(":false")).count();
        json!({
            "click_ok": s["clicks"] == json!(1),
            "type_ok": s["value"] == json!("ab"),
            "hover_ok": moved["hover"].as_u64().unwrap_or(0) > 0,
            "hover_moves_seen": moved["moves"],
            "hover_via_mouse_entered": entered,
            "drag_px": s["drag"],
            "drag_moves_seen": s["drag_moves"],
            "drag_buttons_max": s["drag_buttons_max"],
            "all_trusted": !ev.is_empty() && untrusted == 0,
            "untrusted_events": untrusted,
            "page": s,
        })
    }

    /// Where to park a window so no display shows it: beyond the union of every screen's frame, with a margin.
    fn park_origin(mtm: MainThreadMarker) -> (NSPoint, Value) {
        let screens = NSScreen::screens(mtm);
        let frames: Vec<NSRect> = screens.to_vec().iter().map(|s| s.frame()).collect();
        let min_x = frames.iter().map(|f| f.origin.x).fold(0.0, f64::min);
        let min_y = frames.iter().map(|f| f.origin.y).fold(0.0, f64::min);
        let info = json!({
            "screens": frames.len(),
            "frames": frames.iter().map(|f| [f.origin.x, f.origin.y, f.size.width, f.size.height]).collect::<Vec<_>>(),
        });
        (NSPoint::new(min_x - W - 2000.0, min_y - H - 2000.0), info)
    }

    fn intersects_a_screen(mtm: MainThreadMarker, r: NSRect) -> bool {
        NSScreen::screens(mtm).to_vec().iter().any(|s| {
            let f = s.frame();
            r.origin.x < f.origin.x + f.size.width
                && f.origin.x < r.origin.x + r.size.width
                && r.origin.y < f.origin.y + f.size.height
                && f.origin.y < r.origin.y + r.size.height
        })
    }

    const STATES: [&str; 5] = ["visible", "hidden", "offscreen", "transparent", "minimised"];

    fn window_state(app: &NSApplication, p: &Probe, state: &str) -> Value {
        let w = &p.window;
        let mtm = MainThreadMarker::from(&**w);
        if w.isMiniaturized() {
            w.deminiaturize(None);
            wait(app, Duration::from_secs(3), || !w.isMiniaturized());
        }
        w.setAlphaValue(1.0);
        w.setIgnoresMouseEvents(false);
        w.setFrameOrigin(NSPoint::new(80.0, 80.0));
        let mut parked = Value::Null;
        match state {
            "visible" => {
                w.makeKeyAndOrderFront(None);
                NSApplication::sharedApplication(mtm).activateIgnoringOtherApps(true);
            }
            "hidden" => w.orderOut(None),
            "offscreen" => {
                // Run 1 asked for (-6000,-6000) and AppKit kept the window at (-960,-700), touching the main screen:
                // on a Mac with a second display to the left or below, that is on screen. Park beyond every display.
                let (at, screens) = park_origin(mtm);
                w.orderFront(None);
                w.setFrameOrigin(at);
                parked = json!({ "requested": [at.x, at.y], "screens": screens });
            }
            "transparent" => {
                // On screen as far as the window server knows, but fully transparent and click-through.
                w.setAlphaValue(0.0);
                w.setIgnoresMouseEvents(true);
                w.orderFront(None);
            }
            _ => {
                w.makeKeyAndOrderFront(None);
                pump(app, Duration::from_millis(200));
                w.miniaturize(None);
                wait(app, Duration::from_secs(4), || w.isMiniaturized());
            }
        }
        // Long enough for the page's once-a-second rAF and timer counters to show any throttling.
        pump(app, Duration::from_millis(2500));
        let f = w.frame();
        json!({
            "is_visible": w.isVisible(),
            "is_miniaturized": w.isMiniaturized(),
            "is_key": w.isKeyWindow(),
            "app_active": NSApplication::sharedApplication(mtm).isActive(),
            "occlusion_visible": w.occlusionState().contains(NSWindowOcclusionState::Visible),
            "origin": [f.origin.x, f.origin.y],
            "on_a_screen": intersects_a_screen(mtm, f),
            "parked": parked,
        })
    }

    fn snapshot(app: &NSApplication, view: &WKWebView) -> Value {
        let out: Rc<RefCell<Option<Value>>> = Rc::default();
        let o = out.clone();
        let t0 = Instant::now();
        let block = RcBlock::new(move |img: *mut NSImage, err: *mut NSError| {
            let v = if let Some(img) = unsafe { img.as_ref() } {
                let s = img.size();
                json!({ "ok": true, "points": [s.width, s.height], "ms": t0.elapsed().as_millis() })
            } else {
                let e = unsafe { err.as_ref() }.map(|e| e.localizedDescription().to_string());
                json!({ "ok": false, "error": e })
            };
            *o.borrow_mut() = Some(v);
        });
        unsafe { view.takeSnapshotWithConfiguration_completionHandler(None, &block) };
        wait(app, Duration::from_secs(5), || out.borrow().is_some());
        out.borrow_mut()
            .take()
            .unwrap_or(json!({ "ok": false, "error": "timeout" }))
    }

    /// Cmd+A, clipboard and IME, sent to the web view without any menu (the agent's browser has no menu of its own).
    fn editing(app: &NSApplication, p: &Probe) -> Value {
        let v = &*p.view;
        let t = center(app, p, "t");
        let t2 = center(app, p, "t2");
        let cmd = NSEventModifierFlags::Command;
        let mut out = serde_json::Map::new();

        let prep = |label: &str| {
            eval(app, v, RESET);
            p.window.makeFirstResponder(Some(v));
            click(app, p, Route::View, t);
            eval(app, v, "(t.value='hello',t.setSelectionRange(5,5),true)");
            let _ = label;
        };
        prep("perform_key_equivalent");
        let handled = key_event(p, NSEventType::KeyDown, 'a', cmd)
            .is_some_and(|ev| v.performKeyEquivalent(&ev));
        type_text(app, p, Route::View, "x");
        out.insert(
            "cmd_a_perform_key_equivalent".into(),
            json!({ "handled": handled, "value": eval(app, v, "t.value"), "select_all_worked": eval(app, v, "t.value") == json!("x") }),
        );
        prep("key_down");
        if let Some(ev) = key_event(p, NSEventType::KeyDown, 'a', cmd) {
            v.keyDown(&ev);
        }
        pump(app, Duration::from_millis(100));
        type_text(app, p, Route::View, "x");
        out.insert(
            "cmd_a_key_down".into(),
            json!({ "value": eval(app, v, "t.value"), "select_all_worked": eval(app, v, "t.value") == json!("x") }),
        );
        prep("window_send_event");
        if let Some(ev) = key_event(p, NSEventType::KeyDown, 'a', cmd) {
            p.window.sendEvent(&ev);
        }
        pump(app, Duration::from_millis(100));
        type_text(app, p, Route::View, "x");
        out.insert(
            "cmd_a_window_send_event".into(),
            json!({ "value": eval(app, v, "t.value"), "select_all_worked": eval(app, v, "t.value") == json!("x") }),
        );
        prep("selector");
        let _: () = unsafe { msg_send![v, selectAll: None::<&AnyObject>] };
        pump(app, Duration::from_millis(100));
        type_text(app, p, Route::View, "x");
        out.insert(
            "select_all_selector".into(),
            json!({ "value": eval(app, v, "t.value"), "select_all_worked": eval(app, v, "t.value") == json!("x") }),
        );

        // Clipboard: select all, copy:, focus the second field, paste:. Uses the real pasteboard.
        prep("clipboard");
        let _: () = unsafe { msg_send![v, selectAll: None::<&AnyObject>] };
        let _: () = unsafe { msg_send![v, copy: None::<&AnyObject>] };
        pump(app, Duration::from_millis(100));
        click(app, p, Route::View, t2);
        let _: () = unsafe { msg_send![v, paste: None::<&AnyObject>] };
        pump(app, Duration::from_millis(300));
        out.insert(
            "copy_paste_selectors".into(),
            json!({ "pasted": eval(app, v, "t2.value"), "ok": eval(app, v, "t2.value") == json!("hello") }),
        );

        // IME through NSTextInputClient, as an input method would call it: marked text, then the committed text.
        eval(app, v, RESET);
        click(app, p, Route::View, t);
        let not_found = NSNotFound as usize;
        let _: () = unsafe {
            msg_send![v, setMarkedText: &*ns("にほ"), selectedRange: NSRange::new(2, 0),
                replacementRange: NSRange::new(not_found, 0)]
        };
        pump(app, Duration::from_millis(200));
        let marked = eval(app, v, "t.value");
        let _: () = unsafe {
            msg_send![v, insertText: &*ns("日本"), replacementRange: NSRange::new(not_found, 0)]
        };
        pump(app, Duration::from_millis(200));
        let s = eval(app, v, STATE);
        out.insert(
            "ime".into(),
            json!({ "marked_value": marked, "committed_value": s["value"], "ok": s["value"] == json!("日本"),
                "composition_events": s["comp"] }),
        );

        // Bulk text without key events (CDP's Input.insertText): insertText: outside a key event.
        eval(app, v, RESET);
        click(app, p, Route::View, t);
        let _: () = unsafe {
            msg_send![v, insertText: &*ns("hello world"), replacementRange: NSRange::new(not_found, 0)]
        };
        pump(app, Duration::from_millis(200));
        let s = eval(app, v, STATE);
        out.insert(
            "insert_text".into(),
            json!({ "value": s["value"], "ok": s["value"] == json!("hello world"), "events": s["ev"] }),
        );
        Value::Object(out)
    }

    // ---------------------------------------------------------------- process cost

    fn ps(args: &[&str]) -> String {
        Command::new("/bin/ps")
            .args(args)
            .stderr(Stdio::null())
            .output()
            .map(|o| String::from_utf8_lossy(&o.stdout).into_owned())
            .unwrap_or_default()
    }

    /// `ps -o time` ([dd-][hh:]mm:ss.cc) in seconds.
    fn cpu_secs(s: &str) -> f64 {
        let (days, rest) = match s.split_once('-') {
            Some((d, r)) => (d.parse::<f64>().unwrap_or(0.0), r),
            None => (0.0, s),
        };
        rest.split(':').fold(0.0, |acc, part| {
            acc * 60.0 + part.parse::<f64>().unwrap_or(0.0)
        }) + days * 86400.0
    }

    /// Every WebKit helper process (WebContent, Networking, GPU) on the Mac, pid → short name.
    fn webkit_pids() -> BTreeMap<i32, String> {
        ps(&["-axo", "pid=,comm="])
            .lines()
            .filter_map(|l| {
                let (pid, comm) = l.trim().split_once(' ')?;
                let name = comm.rsplit('/').next()?.trim();
                name.contains("com.apple.WebKit")
                    .then(|| (pid.parse().ok(), name.to_owned()))
                    .and_then(|(p, n)| Some((p?, n)))
            })
            .collect()
    }

    fn footprint_mb(pid: i32) -> Option<f64> {
        let mut info: libc::rusage_info_v2 = unsafe { std::mem::zeroed() };
        let r = unsafe {
            libc::proc_pid_rusage(
                pid,
                libc::RUSAGE_INFO_V2,
                (&raw mut info).cast::<libc::rusage_info_t>(),
            )
        };
        (r == 0).then(|| info.ri_phys_footprint as f64 / 1_048_576.0)
    }

    /// RSS and footprint at the end, CPU % of one core over `secs`.
    fn measure(app: &NSApplication, pids: &[i32], secs: u64) -> BTreeMap<i32, Value> {
        let list = pids
            .iter()
            .map(i32::to_string)
            .collect::<Vec<_>>()
            .join(",");
        let read = || -> HashMap<i32, (f64, f64)> {
            ps(&["-o", "pid=,rss=,time=", "-p", &list])
                .lines()
                .filter_map(|l| {
                    let mut it = l.split_whitespace();
                    let pid = it.next()?.parse().ok()?;
                    let rss_kb: f64 = it.next()?.parse().ok()?;
                    Some((pid, (rss_kb, cpu_secs(it.next()?))))
                })
                .collect()
        };
        let a = read();
        let t0 = Instant::now();
        pump(app, Duration::from_secs(secs));
        let b = read();
        let dt = t0.elapsed().as_secs_f64();
        pids.iter()
            .map(|pid| {
                let v = match (a.get(pid), b.get(pid)) {
                    (Some(a), Some(b)) => json!({
                        "rss_mb": round1(b.0 / 1024.0),
                        "footprint_mb": footprint_mb(*pid).map(round1),
                        "cpu_pct": round1((b.1 - a.1) / dt * 100.0),
                    }),
                    _ => json!({ "gone": true }),
                };
                (*pid, v)
            })
            .collect()
    }

    fn round1(x: f64) -> f64 {
        (x * 10.0).round() / 10.0
    }

    fn sum(vals: &BTreeMap<i32, Value>, key: &str, only: &[i32]) -> f64 {
        round1(only.iter().filter_map(|p| vals.get(p)?[key].as_f64()).sum())
    }

    /// Only this phase's processes: the cost views' WebContent, plus the shared helpers (Networking, GPU) that
    /// were not running before the run. WebContent from other (closed) views is reported apart, never summed.
    fn cost_phase(
        app: &NSApplication,
        probes: &[Probe],
        baseline: &BTreeMap<i32, String>,
        secs: u64,
    ) -> Value {
        let content: Vec<i32> = probes.iter().filter_map(Probe::web_pid).collect();
        let (stray, shared): (BTreeMap<i32, String>, BTreeMap<i32, String>) = webkit_pids()
            .into_iter()
            .filter(|(p, _)| !baseline.contains_key(p) && !content.contains(p))
            .partition(|(_, name)| name.contains("WebContent"));
        let own = i32::try_from(std::process::id()).unwrap_or(0);
        let mut all = content.clone();
        all.extend(shared.keys());
        all.push(own);
        let m = measure(app, &all, secs);
        let fps: Vec<Value> = probes
            .iter()
            .map(|p| {
                eval(
                    app,
                    &p.view,
                    "typeof S==='undefined'?null:{fps:S.fps,vis:document.visibilityState}",
                )
            })
            .collect();
        let shared_ids: Vec<i32> = shared.keys().copied().collect();
        let n = probes.len().max(1) as f64;
        let total_fp = sum(&m, "footprint_mb", &all);
        let total_cpu = sum(&m, "cpu_pct", &all);
        json!({
            "web_content": content.iter().map(|p| m.get(p).cloned().unwrap_or(Value::Null)).collect::<Vec<_>>(),
            "shared": shared.iter().map(|(p, name)| json!({ "name": name, "m": m.get(p) })).collect::<Vec<_>>(),
            "stray_web_content_not_counted": stray.len(),
            "own_process": m.get(&own),
            "web_content_total": { "rss_mb": sum(&m, "rss_mb", &content), "footprint_mb": sum(&m, "footprint_mb", &content), "cpu_pct": sum(&m, "cpu_pct", &content) },
            "shared_total": { "rss_mb": sum(&m, "rss_mb", &shared_ids), "footprint_mb": sum(&m, "footprint_mb", &shared_ids), "cpu_pct": sum(&m, "cpu_pct", &shared_ids) },
            "all_total": { "rss_mb": sum(&m, "rss_mb", &all), "footprint_mb": total_fp, "cpu_pct": total_cpu },
            "per_instance": { "footprint_mb": round1(total_fp / n), "cpu_pct": round1(total_cpu / n) },
            "page": fps,
        })
    }

    /// One Chrome per agent (its own --user-data-dir, SP7's flags), on the same page: the whole process tree.
    fn chrome_cost(app: &NSApplication, chrome: &str, url: &str, secs: u64) -> Value {
        let dir = std::env::temp_dir().join(format!("sp7b-chrome-{}", std::process::id()));
        let child = Command::new(chrome)
            .arg(format!("--user-data-dir={}", dir.display()))
            .args([
                "--no-first-run",
                "--no-default-browser-check",
                "--disable-background-timer-throttling",
                "--disable-backgrounding-occluded-windows",
                "--disable-renderer-backgrounding",
                "--window-size=1000,700",
                url,
            ])
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn();
        let Ok(mut child) = child else {
            return json!({ "error": "could not start Chrome" });
        };
        let root = i32::try_from(child.id()).unwrap_or(0);
        pump(app, Duration::from_secs(8));
        let tree = descendants(root);
        let m = measure(app, &tree, secs);
        let out = json!({
            "processes": tree.len(),
            "rss_mb": sum(&m, "rss_mb", &tree),
            "footprint_mb": sum(&m, "footprint_mb", &tree),
            "cpu_pct": sum(&m, "cpu_pct", &tree),
        });
        unsafe { libc::kill(root, libc::SIGTERM) };
        let end = Instant::now() + Duration::from_secs(5);
        while Instant::now() < end && child.try_wait().ok().flatten().is_none() {
            pump(app, Duration::from_millis(100));
        }
        for pid in descendants(root) {
            unsafe { libc::kill(pid, libc::SIGKILL) };
        }
        let _ = child.wait();
        let _ = std::fs::remove_dir_all(&dir);
        out
    }

    fn descendants(root: i32) -> Vec<i32> {
        let pairs: Vec<(i32, i32)> = ps(&["-axo", "pid=,ppid="])
            .lines()
            .filter_map(|l| {
                let mut it = l.split_whitespace();
                Some((it.next()?.parse().ok()?, it.next()?.parse().ok()?))
            })
            .collect();
        let mut out = vec![root];
        let mut i = 0;
        while let Some(&p) = out.get(i) {
            out.extend(pairs.iter().filter(|(_, pp)| *pp == p).map(|(c, _)| *c));
            i += 1;
        }
        out
    }

    // ---------------------------------------------------------------- round 3: helpers

    /// Runs `f`; a panic becomes `{"panicked": ...}`, so one failed test never hides the others.
    fn guard(f: impl FnOnce() -> Value) -> Value {
        match std::panic::catch_unwind(AssertUnwindSafe(f)) {
            Ok(v) => v,
            Err(e) => {
                let msg = e
                    .downcast_ref::<String>()
                    .cloned()
                    .or_else(|| e.downcast_ref::<&str>().map(|s| (*s).to_owned()))
                    .unwrap_or_default();
                json!({ "panicked": msg })
            }
        }
    }

    /// One guarded step, logged to stderr (a hang shows which step it was in).
    fn phase(out: &mut serde_json::Map<String, Value>, key: &str, f: impl FnOnce() -> Value) {
        eprintln!("SP7B step: {key}");
        let t0 = Instant::now();
        let v = guard(f);
        eprintln!(
            "SP7B step: {key} done in {:.1}s",
            t0.elapsed().as_secs_f64()
        );
        out.insert(key.into(), v);
    }

    fn responds(obj: &AnyObject, name: &CStr) -> bool {
        let sel = Sel::register(name);
        unsafe { msg_send![obj, respondsToSelector: sel] }
    }

    fn spi_name(name: &CStr) -> String {
        name.to_string_lossy().into_owned()
    }

    /// A private `-set...:(BOOL)` switch, only if the object answers it. Debug builds check the argument types first
    /// and panic on a mismatch, which `catch_unwind` records as `ok: false`.
    fn set_spi(obj: &AnyObject, name: &CStr, v: bool) -> Value {
        if !responds(obj, name) {
            return json!({ "exists": false });
        }
        let sel = Sel::register(name);
        let r = std::panic::catch_unwind(AssertUnwindSafe(|| unsafe {
            obj.send_message::<(Bool,), ()>(sel, (Bool::new(v),));
        }));
        json!({ "exists": true, "set": v, "ok": r.is_ok() })
    }

    /// A private method with no arguments and no result, only if the object answers it.
    fn call_spi(obj: &AnyObject, name: &CStr) -> Value {
        if !responds(obj, name) {
            return json!({ "selector": spi_name(name), "exists": false });
        }
        let sel = Sel::register(name);
        let r = std::panic::catch_unwind(AssertUnwindSafe(|| unsafe {
            obj.send_message::<(), ()>(sel, ());
        }));
        json!({ "selector": spi_name(name), "exists": true, "ok": r.is_ok() })
    }

    const SPEED: &str = "({visibility:document.visibilityState,raf_fps:S.fps,interval_10ms_per_s:S.tick,\
inner:[innerWidth,innerHeight],has_focus:document.hasFocus()})";

    /// The page's speed over the last second. Full speed: rAF at least 50 fps and the 10 ms timer at least 75 a second
    /// (a visible window gave 60 and 83 in run 2). Callers pump first.
    fn speed(app: &NSApplication, view: &WKWebView) -> Value {
        let page = eval(app, view, SPEED);
        let full = page["raf_fps"].as_f64().is_some_and(|f| f >= 50.0)
            && page["interval_10ms_per_s"]
                .as_f64()
                .is_some_and(|t| t >= 75.0);
        json!({ "page": page, "full_speed": full })
    }

    fn win_info(w: &NSWindow) -> Value {
        let mtm = MainThreadMarker::from(w);
        let f = w.frame();
        json!({
            "alpha": w.alphaValue(),
            "level": w.level(),
            "ignores_mouse": w.ignoresMouseEvents(),
            "has_shadow": w.hasShadow(),
            "opaque": w.isOpaque(),
            "sharing_type": w.sharingType().0,
            "collection_behavior": w.collectionBehavior().0,
            "is_visible": w.isVisible(),
            "is_key": w.isKeyWindow(),
            "occlusion_visible": w.occlusionState().contains(NSWindowOcclusionState::Visible),
            "frame": [f.origin.x, f.origin.y, f.size.width, f.size.height],
            "on_a_screen": intersects_a_screen(mtm, f),
            "app_active": NSApplication::sharedApplication(mtm).isActive(),
        })
    }

    /// An opaque borderless window 20 pt larger than `r` on every side, in front at `level`.
    fn cover(mtm: MainThreadMarker, r: NSRect, level: isize) -> Retained<NSWindow> {
        let rect = NSRect::new(
            NSPoint::new(r.origin.x - 20.0, r.origin.y - 20.0),
            NSSize::new(r.size.width + 40.0, r.size.height + 40.0),
        );
        let w = unsafe {
            NSWindow::initWithContentRect_styleMask_backing_defer(
                NSWindow::alloc(mtm),
                rect,
                NSWindowStyleMask::Borderless,
                NSBackingStoreType::Buffered,
                false,
            )
        };
        unsafe { w.setReleasedWhenClosed(false) };
        w.setOpaque(true);
        w.setLevel(level);
        w.orderFrontRegardless();
        w
    }

    // ---------------------------------------------------------------- round 3: WebKit's private throttling switches

    /// WKPreferences switches, each set to NO.
    const PREFS_SPI: [&CStr; 4] = [
        c"_setHiddenPageDOMTimerThrottlingEnabled:",
        c"_setHiddenPageDOMTimerThrottlingAutoIncreases:",
        c"_setPageVisibilityBasedProcessSuppressionEnabled:",
        c"_setBackgroundWebContentRunningBoardThrottlingEnabled:",
    ];
    /// WKWebViewConfiguration switches, each set to YES.
    const CONFIG_SPI: [&CStr; 2] = [
        c"_setAlwaysRunsAtForegroundPriority:",
        c"_setClientNavigationsRunAtForegroundPriority:",
    ];
    /// On the WKWebView, set to NO.
    const OCCLUSION: &CStr = c"_setWindowOcclusionDetectionEnabled:";

    #[derive(Clone, Copy, Default)]
    struct Spi {
        policy_none: bool,
        prefs: bool,
        config: bool,
        occlusion_off: bool,
    }

    const ALL_SPI: Spi = Spi {
        policy_none: true,
        prefs: true,
        config: true,
        occlusion_off: true,
    };

    fn spi_config(
        mtm: MainThreadMarker,
        handler: Option<&Handler>,
        spi: Spi,
    ) -> (Retained<WKWebViewConfiguration>, Value) {
        let cfg = config(mtm, handler, None, spi.policy_none);
        let mut sw = serde_json::Map::new();
        sw.insert(
            "inactive_scheduling_policy_none".into(),
            json!(spi.policy_none),
        );
        if spi.prefs {
            let prefs = unsafe { cfg.preferences() };
            for name in PREFS_SPI {
                sw.insert(spi_name(name), set_spi(&prefs, name, false));
            }
        }
        if spi.config {
            for name in CONFIG_SPI {
                sw.insert(spi_name(name), set_spi(&cfg, name, true));
            }
        }
        (cfg, Value::Object(sw))
    }

    fn occlusion(view: &WKWebView, spi: Spi) -> Value {
        if spi.occlusion_off {
            set_spi(view, OCCLUSION, false)
        } else {
            Value::Null
        }
    }

    const THROTTLE_STATES: [&str; 4] = ["visible", "hidden", "minimised", "offscreen"];

    fn throttling(mtm: MainThreadMarker, app: &NSApplication, url: &str) -> Value {
        let only = |f: fn(&mut Spi)| {
            let mut s = Spi::default();
            f(&mut s);
            s
        };
        let variants: [(&str, Spi, bool); 7] = [
            ("control", Spi::default(), false),
            ("policy_none", only(|s| s.policy_none = true), false),
            ("prefs_spi", only(|s| s.prefs = true), false),
            ("config_spi", only(|s| s.config = true), false),
            ("occlusion_off", only(|s| s.occlusion_off = true), false),
            ("all_spi", ALL_SPI, false),
            ("all_spi_plus_activity", ALL_SPI, true),
        ];
        let mut out = serde_json::Map::new();
        let mut full = Vec::new();
        for (name, spi, activity) in variants {
            eprintln!("SP7B step: throttling.{name}");
            let v = guard(|| throttle_variant(mtm, app, url, spi, activity));
            if v["all_hidden_states_full_speed"] == json!(true) {
                full.push(name);
            }
            out.insert(name.into(), v);
        }
        out.insert("full_speed_when_not_visible".into(), json!(full));
        Value::Object(out)
    }

    fn throttle_variant(
        mtm: MainThreadMarker,
        app: &NSApplication,
        url: &str,
        spi: Spi,
        activity: bool,
    ) -> Value {
        let info = NSProcessInfo::processInfo();
        let token = activity.then(|| {
            info.beginActivityWithOptions_reason(
                NSActivityOptions::UserInitiated | NSActivityOptions::LatencyCritical,
                &ns("SP7b agent browser"),
            )
        });
        let (cfg, switches) = spi_config(mtm, None, spi);
        let p = Probe::new(mtm, &cfg, "SP7b throttle", 110.0, Kind::Plain);
        let occ = occlusion(&p.view, spi);
        let loaded = load(app, &p.view, url);
        let mut states = serde_json::Map::new();
        let mut all = true;
        for state in THROTTLE_STATES {
            let w = window_state(app, &p, state);
            let s = speed(app, &p.view);
            if state != "visible" && s["full_speed"] != json!(true) {
                all = false;
            }
            states.insert(state.into(), json!({ "window": w, "speed": s }));
        }
        p.close(app);
        if let Some(t) = &token {
            unsafe { info.endActivity(t) };
        }
        json!({
            "loaded": loaded,
            "switches": switches,
            "occlusion_detection_off": occ,
            "process_activity": activity,
            "states": states,
            "all_hidden_states_full_speed": all,
        })
    }

    // ---------------------------------------------------------------- round 3: a window nobody sees

    /// Transient and Stationary are mutually exclusive (AppKit throws), so: all spaces, stationary, not in Cmd-`.
    fn behaviour() -> NSWindowCollectionBehavior {
        NSWindowCollectionBehavior::CanJoinAllSpaces
            | NSWindowCollectionBehavior::Stationary
            | NSWindowCollectionBehavior::IgnoresCycle
    }

    fn hide_window(w: &NSWindow, alpha: f64, level: isize) {
        w.setAlphaValue(alpha);
        w.setIgnoresMouseEvents(true);
        w.setHasShadow(false);
        w.setOpaque(false);
        w.setLevel(level);
        w.setCollectionBehavior(behaviour());
        w.setSharingType(NSWindowSharingType::None);
        w.orderFrontRegardless();
    }

    fn invisible_window(mtm: MainThreadMarker, app: &NSApplication, url: &str) -> Value {
        let mut cases = Vec::new();
        let mut winners = Vec::new();
        for alpha in [0.0, 0.01] {
            for level in [-1isize, 3] {
                for occ_off in [false, true] {
                    let name = format!(
                        "alpha_{alpha}_level_{level}_occlusion_{}",
                        if occ_off { "off" } else { "on" }
                    );
                    eprintln!("SP7B step: invisible_window.{name}");
                    let v = guard(|| invisible_case(mtm, app, url, (alpha, level), occ_off));
                    if v["alone"]["full_speed"] == json!(true)
                        && v["covered"]["full_speed"] == json!(true)
                    {
                        winners.push(name.clone());
                    }
                    cases.push(json!({ "case": name, "result": v }));
                }
            }
        }
        json!({
            "collection_behavior": "CanJoinAllSpaces|Stationary|IgnoresCycle (Transient and Stationary are mutually exclusive)",
            "cases": cases,
            "full_speed_alone_and_covered": winners,
        })
    }

    fn invisible_case(
        mtm: MainThreadMarker,
        app: &NSApplication,
        url: &str,
        (alpha, level): (f64, isize),
        occ_off: bool,
    ) -> Value {
        let spi = Spi {
            policy_none: true,
            occlusion_off: occ_off,
            ..Spi::default()
        };
        let (cfg, _) = spi_config(mtm, None, spi);
        let rect = NSRect::new(NSPoint::new(80.0, 80.0), NSSize::new(W, H));
        let p = Probe::build(
            mtm,
            &cfg,
            "SP7b invisible",
            rect,
            NSWindowStyleMask::Borderless,
            Kind::Agent,
        );
        let occ = occlusion(&p.view, spi);
        let loaded = load(app, &p.view, url);
        hide_window(&p.window, alpha, level);
        pump(app, Duration::from_millis(2500));
        let alone = speed(app, &p.view);
        let window = win_info(&p.window);
        let input = input_case(app, &p, Route::View);
        // A normal window in front of it (same level for a floating one, level 0 for one below normal).
        let c = cover(mtm, p.window.frame(), level.max(0));
        pump(app, Duration::from_millis(2500));
        let covered = speed(app, &p.view);
        let window_covered = win_info(&p.window);
        c.close();
        let snap = snapshot(app, &p.view);
        p.close(app);
        json!({
            "loaded": loaded,
            "occlusion_detection_off": occ,
            "window": window,
            "alone": alone,
            "covered": covered,
            "window_covered": window_covered,
            "input_via_view": input,
            "snapshot": snap,
        })
    }

    /// A 1x1 pt window at the top right of the main screen; the web view inside stays W x H.
    fn tiny_window(mtm: MainThreadMarker, app: &NSApplication, url: &str) -> Value {
        let Some(screen) = NSScreen::mainScreen(mtm) else {
            return json!({ "error": "no main screen" });
        };
        let vf = screen.visibleFrame();
        let at = NSPoint::new(
            vf.origin.x + vf.size.width - 1.0,
            vf.origin.y + vf.size.height - 1.0,
        );
        let mut cases = Vec::new();
        let mut winners = Vec::new();
        for alpha in [1.0, 0.01] {
            for occ_off in [false, true] {
                let name = format!(
                    "alpha_{alpha}_occlusion_{}",
                    if occ_off { "off" } else { "on" }
                );
                eprintln!("SP7B step: tiny_window.{name}");
                let v = guard(|| tiny_case(mtm, app, url, at, (alpha, occ_off)));
                if v["full_viewport"] == json!(true) && v["alone"]["full_speed"] == json!(true) {
                    winners.push(name.clone());
                }
                cases.push(json!({ "case": name, "result": v }));
            }
        }
        json!({
            "origin": [at.x, at.y],
            "cases": cases,
            "full_speed_and_full_viewport": winners,
        })
    }

    fn tiny_case(
        mtm: MainThreadMarker,
        app: &NSApplication,
        url: &str,
        at: NSPoint,
        (alpha, occ_off): (f64, bool),
    ) -> Value {
        let spi = Spi {
            policy_none: true,
            occlusion_off: occ_off,
            ..Spi::default()
        };
        let (cfg, _) = spi_config(mtm, None, spi);
        let rect = NSRect::new(at, NSSize::new(1.0, 1.0));
        let p = Probe::build(
            mtm,
            &cfg,
            "SP7b tiny",
            rect,
            NSWindowStyleMask::Borderless,
            Kind::Agent,
        );
        let occ = occlusion(&p.view, spi);
        let loaded = load(app, &p.view, url);
        hide_window(&p.window, alpha, 0);
        pump(app, Duration::from_millis(2500));
        let alone = speed(app, &p.view);
        let inner = &alone["page"]["inner"];
        let full_viewport = inner[0].as_f64().is_some_and(|w| (w - W).abs() < 0.5)
            && inner[1].as_f64().is_some_and(|h| (h - H).abs() < 0.5);
        let vf = p.view.frame();
        let window = win_info(&p.window);
        let input = input_case(app, &p, Route::View);
        let c = cover(mtm, p.window.frame(), 0);
        pump(app, Duration::from_millis(2500));
        let covered = speed(app, &p.view);
        c.close();
        let snap = snapshot(app, &p.view);
        p.close(app);
        json!({
            "loaded": loaded,
            "occlusion_detection_off": occ,
            "full_viewport": full_viewport,
            "view_frame": [vf.origin.x, vf.origin.y, vf.size.width, vf.size.height],
            "window": window,
            "alone": alone,
            "covered": covered,
            "input_via_view": input,
            "snapshot": snap,
        })
    }

    // ---------------------------------------------------------------- round 3: every hover path

    const HOVER_PATHS: [&str; 9] = [
        "window_send_event",
        "view_mouse_moved",
        "view_mouse_entered",
        "hit_test_view_mouse_moved",
        "hit_test_view_mouse_entered",
        "update_tracking_areas_then_view_mouse_moved",
        "app_post_event",
        "did_become_key_notification_then_view_mouse_moved",
        "simulate_mouse_move_spi",
    ];

    /// One move to (x, y) along `path`; returns anything worth recording (the hit view's class, a missing SPI).
    fn move_to(app: &NSApplication, p: &Probe, path: &str, x: f64, y: f64) -> Value {
        let Some(ev) = mouse_event(p, NSEventType::MouseMoved, x, y) else {
            return json!("no event");
        };
        let view = &p.view;
        match path {
            "window_send_event" => p.window.sendEvent(&ev),
            "view_mouse_moved" => view.mouseMoved(&ev),
            "view_mouse_entered" => {
                if let Some(e) = enter_event(p, x, y) {
                    view.mouseEntered(&e);
                }
            }
            "hit_test_view_mouse_moved" | "hit_test_view_mouse_entered" => {
                // The point is in the superview's coordinates; the content view sits at the window's origin.
                let Some(hit) = view.hitTest(NSPoint::new(x, H - y)) else {
                    return json!("hit test found no view");
                };
                let o: &AnyObject = &hit;
                let class = o.class().name().to_string_lossy().into_owned();
                if path.ends_with("entered") {
                    if let Some(e) = enter_event(p, x, y) {
                        hit.mouseEntered(&e);
                    }
                } else {
                    hit.mouseMoved(&ev);
                }
                return json!({ "hit_view_class": class });
            }
            "update_tracking_areas_then_view_mouse_moved" => {
                view.updateTrackingAreas();
                view.mouseMoved(&ev);
            }
            "app_post_event" => {
                app.postEvent_atStart(&ev, false);
                pump(app, Duration::from_millis(100));
            }
            "did_become_key_notification_then_view_mouse_moved" => {
                let w: &AnyObject = &p.window;
                unsafe {
                    NSNotificationCenter::defaultCenter()
                        .postNotificationName_object(NSWindowDidBecomeKeyNotification, Some(w));
                }
                pump(app, Duration::from_millis(50));
                view.mouseMoved(&ev);
            }
            _ => {
                let o: &AnyObject = view;
                if !responds(o, c"_simulateMouseMove:") {
                    return json!("_simulateMouseMove: does not exist");
                }
                let _: () = unsafe { msg_send![o, _simulateMouseMove: &*ev] };
            }
        }
        Value::Null
    }

    fn hover_path(app: &NSApplication, p: &Probe, path: &str, (hx, hy): (f64, f64)) -> Value {
        move_to(app, p, path, 700.0, 600.0);
        pump(app, Duration::from_millis(100));
        let before = eval(app, &p.view, "h.matches(':hover')");
        eval(
            app,
            &p.view,
            "(S.hover=0,S.hoverEv=[],S.moves=0,S.lastMove=null,true)",
        );
        let detail = move_to(app, p, path, hx, hy);
        pump(app, Duration::from_millis(200));
        let s = eval(
            app,
            &p.view,
            "({hover:S.hover,moves:S.moves,last_move:S.lastMove,hover_events:S.hoverEv,\
matches_hover:h.matches(':hover'),has_focus:document.hasFocus()})",
        );
        let trusted = |k: &str| {
            let want = format!("{k}:true");
            s["hover_events"]
                .as_array()
                .is_some_and(|a| a.iter().any(|e| e.as_str() == Some(want.as_str())))
        };
        json!({
            "matches_hover_before": before,
            "matches_hover": s["matches_hover"],
            "mouseover_count": s["hover"],
            "trusted_mouseover": trusted("mouseover"),
            "trusted_mousemove": trusted("mousemove"),
            "moves": s["moves"],
            "last_move": s["last_move"],
            "hover_events": s["hover_events"],
            "has_focus": s["has_focus"],
            "detail": detail,
        })
    }

    fn hover_case(
        mtm: MainThreadMarker,
        app: &NSApplication,
        url: &str,
        kind: Kind,
        state: &str,
    ) -> Value {
        let cfg = config(mtm, None, None, true);
        let p = Probe::new(mtm, &cfg, "SP7b hover", 110.0, kind);
        let loaded = load(app, &p.view, url);
        let w = window_state(app, &p, state);
        p.window.makeFirstResponder(Some(&p.view));
        let h = center(app, &p, "h");
        let mut paths = serde_json::Map::new();
        let mut working = Vec::new();
        for path in HOVER_PATHS {
            let v = guard(|| hover_path(app, &p, path, h));
            if v["matches_hover"] == json!(true) || v["trusted_mouseover"] == json!(true) {
                working.push(path);
            }
            paths.insert(path.into(), v);
        }
        p.close(app);
        json!({ "loaded": loaded, "window": w, "paths": paths, "working": working })
    }

    static FAKE_BUTTONS: AtomicUsize = AtomicUsize::new(1);

    /// Stands in for `+[NSEvent pressedMouseButtons]` (WebKit fills MouseEvent.buttons from it): the left button.
    extern "C-unwind" fn fake_pressed(_cls: *const AnyClass, _sel: Sel) -> usize {
        FAKE_BUTTONS.load(Ordering::Relaxed)
    }

    const DRAG_STATE: &str = "({drag:S.drag,drag_moves:S.dragMoves,drag_buttons_max:S.dragButtons,last_move:S.lastMove})";
    const DRAG_RESET: &str = "(S.drag=0,S.dragMoves=0,S.dragButtons=0,S.lastMove=null,true)";

    fn drag_buttons(mtm: MainThreadMarker, app: &NSApplication, url: &str) -> Value {
        let cfg = config(mtm, None, None, true);
        let p = Probe::new(mtm, &cfg, "SP7b drag buttons", 110.0, Kind::Plain);
        let loaded = load(app, &p.view, url);
        window_state(app, &p, "visible");
        p.window.makeFirstResponder(Some(&p.view));
        let d = center(app, &p, "d");
        eval(app, &p.view, DRAG_RESET);
        drag(app, &p, Route::View, d, (80.0, 0.0));
        let before = eval(app, &p.view, DRAG_STATE);
        let Some(method) = NSEvent::class().class_method(sel!(pressedMouseButtons)) else {
            p.close(app);
            return json!({ "loaded": loaded, "before": before, "swizzle": "no class method pressedMouseButtons" });
        };
        let fake = unsafe {
            std::mem::transmute::<extern "C-unwind" fn(*const AnyClass, Sel) -> usize, Imp>(
                fake_pressed,
            )
        };
        let original = unsafe { method.set_implementation(fake) };
        let read_back = NSEvent::pressedMouseButtons();
        let after = guard(|| {
            eval(app, &p.view, DRAG_RESET);
            drag(app, &p, Route::View, d, (80.0, 0.0));
            eval(app, &p.view, DRAG_STATE)
        });
        unsafe { method.set_implementation(original) };
        let restored = NSEvent::pressedMouseButtons();
        p.close(app);
        json!({
            "loaded": loaded,
            "before_swizzle": before,
            "pressed_mouse_buttons_read_back": read_back,
            "after_swizzle": after,
            "buttons_seen_by_page": after["drag_buttons_max"],
            "restored_pressed_mouse_buttons": restored,
        })
    }

    fn hover(mtm: MainThreadMarker, app: &NSApplication, url: &str) -> Value {
        let mut out = serde_json::Map::new();
        for kind in [Kind::Plain, Kind::Agent] {
            for state in ["visible", "hidden"] {
                let key = format!(
                    "{}_{state}",
                    if kind == Kind::Agent {
                        "agent_window"
                    } else {
                        "plain_window"
                    }
                );
                eprintln!("SP7B step: hover.{key}");
                out.insert(key, guard(|| hover_case(mtm, app, url, kind, state)));
            }
        }
        eprintln!("SP7B step: hover.drag_buttons");
        out.insert("drag_buttons".into(), guard(|| drag_buttons(mtm, app, url)));
        Value::Object(out)
    }

    // ---------------------------------------------------------------- round 3: stepwise store removal

    fn try_remove(mtm: MainThreadMarker, app: &NSApplication, id: &NSUUID) -> Result<(), String> {
        let res: Rc<RefCell<Option<Option<String>>>> = Rc::default();
        let r = res.clone();
        let block = RcBlock::new(move |e: *mut NSError| {
            *r.borrow_mut() =
                Some(unsafe { e.as_ref() }.map(|e| e.localizedDescription().to_string()));
        });
        unsafe {
            WKWebsiteDataStore::removeDataStoreForIdentifier_completionHandler(id, &block, mtm)
        };
        wait(app, Duration::from_secs(5), || res.borrow().is_some());
        let outcome = res.borrow_mut().take();
        match outcome {
            Some(None) => Ok(()),
            Some(Some(e)) => Err(e),
            None => Err("timeout".to_owned()),
        }
    }

    struct Removal {
        ids: Vec<Retained<NSUUID>>,
        done: Vec<Option<String>>,
        log: Vec<Value>,
    }

    impl Removal {
        /// Try every store not yet removed; record the step at which each one went.
        fn attempt(&mut self, mtm: MainThreadMarker, app: &NSApplication, step: &str) {
            let mut results = Vec::new();
            for (i, id) in self.ids.iter().enumerate() {
                if self.done.get(i).is_some_and(Option::is_some) {
                    continue;
                }
                let r = try_remove(mtm, app, id);
                if r.is_ok()
                    && let Some(d) = self.done.get_mut(i)
                {
                    *d = Some(step.to_owned());
                }
                results.push(json!({ "store": i, "result": r.err().unwrap_or_else(|| "removed".to_owned()) }));
            }
            self.log.push(json!({ "step": step, "attempts": results }));
        }

        fn all_done(&self) -> bool {
            self.done.iter().all(Option::is_some)
        }
    }

    struct Teardown<'a> {
        probes: Vec<Probe>,
        stores: Vec<Retained<WKWebsiteDataStore>>,
        ids: Vec<Retained<NSUUID>>,
        handler: Option<&'a Handler>,
        kill_first: bool,
    }

    /// Lets go of the views and stores one step at a time and tries removeDataStore after each step.
    fn teardown(mtm: MainThreadMarker, app: &NSApplication, t: Teardown<'_>) -> Value {
        let Teardown {
            probes,
            stores,
            ids,
            handler,
            kill_first,
        } = t;
        let pids: Vec<i32> = probes.iter().filter_map(Probe::web_pid).collect();
        let mut rm = Removal {
            done: vec![None; ids.len()],
            ids,
            log: Vec::new(),
        };
        let mut spi = Vec::new();
        if kill_first {
            for p in &probes {
                spi.push(call_spi(&p.view, c"_killWebContentProcess"));
            }
            pump(app, Duration::from_millis(500));
            rm.attempt(mtm, app, "web_content_killed");
        }
        for p in &probes {
            autoreleasepool(|_| {
                unsafe { p.view.stopLoading() };
                p.view.removeFromSuperview();
                p.window.setContentView(None);
                p.window.close();
            });
        }
        pump(app, Duration::from_millis(300));
        rm.attempt(mtm, app, "views_removed_windows_closed");
        for p in &probes {
            unsafe { p.view.setUIDelegate(None) };
            let _: () = unsafe { msg_send![&*p.view, setNavigationDelegate: None::<&AnyObject>] };
            let ucc = unsafe { p.view.configuration().userContentController() };
            unsafe { ucc.removeAllScriptMessageHandlers() };
            unsafe { ucc.removeAllUserScripts() };
        }
        if let Some(h) = handler {
            h.stats().frames.clear();
        }
        pump(app, Duration::from_millis(300));
        rm.attempt(mtm, app, "delegates_and_handlers_cleared");
        autoreleasepool(|_| drop(probes));
        pump(app, Duration::from_millis(300));
        rm.attempt(mtm, app, "views_and_configs_dropped");
        autoreleasepool(|_| drop(stores));
        pump(app, Duration::from_secs(1));
        rm.attempt(mtm, app, "stores_dropped_pool_drained");
        let exited = wait(app, Duration::from_secs(10), || {
            pids.iter().all(|p| unsafe { libc::kill(*p, 0) } != 0)
        });
        rm.attempt(mtm, app, "web_content_exited");
        if !rm.all_done() {
            let cfg = unsafe { WKWebViewConfiguration::new(mtm) };
            let pool: Retained<AnyObject> = unsafe { msg_send![&*cfg, processPool] };
            spi.push(call_spi(&pool, c"_clearWebProcessCache"));
            spi.push(call_spi(&pool, c"_terminateServiceWorkers"));
            pump(app, Duration::from_millis(500));
            rm.attempt(mtm, app, "process_pool_cleared");
        }
        if !rm.all_done() {
            let ds = unsafe { WKWebsiteDataStore::defaultDataStore(mtm) };
            spi.push(call_spi(&ds, c"_terminateNetworkProcess"));
            pump(app, Duration::from_secs(1));
            rm.attempt(mtm, app, "network_process_terminated");
        }
        for s in [0.5, 1.0, 2.0, 4.0] {
            if rm.all_done() {
                break;
            }
            pump(app, Duration::from_secs_f64(s));
            rm.attempt(mtm, app, &format!("retry_after_{s}s"));
        }
        let all = rm.all_done();
        json!({
            "removed_at_step": rm.done,
            "all_removed": all,
            "steps": rm.log,
            "web_content_pids": pids,
            "web_content_exited": exited,
            "spi": spi,
        })
    }

    // ---------------------------------------------------------------- round 3: Chrome, one browser context per agent

    struct Cdp {
        tx: std::fs::File,
        rx: mpsc::Receiver<Value>,
        next: u64,
    }

    impl Cdp {
        fn call(&mut self, method: &str, params: Value, session: Option<&str>) -> Value {
            self.next += 1;
            let id = self.next;
            let mut msg = json!({ "id": id, "method": method, "params": params });
            if let Some(s) = session {
                msg["sessionId"] = json!(s);
            }
            let mut bytes = msg.to_string().into_bytes();
            bytes.push(0);
            if self.tx.write_all(&bytes).is_err() {
                return json!({ "error": "pipe write failed", "method": method });
            }
            let end = Instant::now() + Duration::from_secs(15);
            while let Some(left) = end.checked_duration_since(Instant::now()) {
                match self.rx.recv_timeout(left) {
                    Ok(v) if v["id"] == json!(id) => return v,
                    Ok(_) => {}
                    Err(_) => break,
                }
            }
            json!({ "error": "timeout", "method": method })
        }
    }

    /// Chrome with `--remote-debugging-pipe`: it reads CDP from fd 3 and writes to fd 4, NUL-terminated JSON.
    fn chrome_pipe(
        chrome: &str,
        dir: &std::path::Path,
        url: &str,
    ) -> Option<(std::process::Child, Cdp)> {
        let mut to_chrome = [0i32; 2];
        let mut from_chrome = [0i32; 2];
        unsafe {
            if libc::pipe(to_chrome.as_mut_ptr()) != 0 {
                return None;
            }
            if libc::pipe(from_chrome.as_mut_ptr()) != 0 {
                libc::close(to_chrome[0]);
                libc::close(to_chrome[1]);
                return None;
            }
            for fd in to_chrome.iter().chain(from_chrome.iter()) {
                libc::fcntl(*fd, libc::F_SETFD, libc::FD_CLOEXEC);
            }
        }
        let (child_in, child_out) = (to_chrome[0], from_chrome[1]);
        let mut cmd = Command::new(chrome);
        cmd.arg(format!("--user-data-dir={}", dir.display()))
            .args([
                "--remote-debugging-pipe",
                "--no-first-run",
                "--no-default-browser-check",
                "--disable-background-timer-throttling",
                "--disable-backgrounding-occluded-windows",
                "--disable-renderer-backgrounding",
                "--window-size=1000,700",
                url,
            ])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null());
        // In the child: copy both ends above fd 10 first (either may already be 3 or 4), then onto 3 and 4.
        unsafe {
            cmd.pre_exec(move || {
                let a = libc::fcntl(child_in, libc::F_DUPFD_CLOEXEC, 10);
                let b = libc::fcntl(child_out, libc::F_DUPFD_CLOEXEC, 10);
                if a < 0 || b < 0 || libc::dup2(a, 3) < 0 || libc::dup2(b, 4) < 0 {
                    return Err(std::io::Error::last_os_error());
                }
                Ok(())
            });
        }
        let child = cmd.spawn();
        unsafe {
            libc::close(child_in);
            libc::close(child_out);
        }
        let tx = unsafe { std::fs::File::from_raw_fd(to_chrome[1]) };
        let mut rx_file = unsafe { std::fs::File::from_raw_fd(from_chrome[0]) };
        let child = child.ok()?;
        let (send, rx) = mpsc::channel();
        std::thread::spawn(move || {
            let mut buf: Vec<u8> = Vec::new();
            let mut chunk = vec![0u8; 65536];
            loop {
                let n = match rx_file.read(&mut chunk) {
                    Ok(0) | Err(_) => break,
                    Ok(n) => n,
                };
                buf.extend_from_slice(chunk.get(..n).unwrap_or_default());
                while let Some(i) = buf.iter().position(|b| *b == 0) {
                    let msg: Vec<u8> = buf.drain(..=i).collect();
                    let body = msg.get(..i).unwrap_or_default();
                    if let Ok(v) = serde_json::from_slice::<Value>(body)
                        && send.send(v).is_err()
                    {
                        return;
                    }
                }
            }
        });
        Some((child, Cdp { tx, rx, next: 0 }))
    }

    fn chrome_level(app: &NSApplication, root: i32, secs: u64, agents: usize) -> Value {
        let tree = descendants(root);
        let m = measure(app, &tree, secs);
        json!({
            "agents": agents,
            "processes": tree.len(),
            "rss_mb": sum(&m, "rss_mb", &tree),
            "footprint_mb": sum(&m, "footprint_mb", &tree),
            "cpu_pct": sum(&m, "cpu_pct", &tree),
        })
    }

    fn delta(a: &Value, b: &Value, k: &str) -> f64 {
        round1(b[k].as_f64().unwrap_or(0.0) - a[k].as_f64().unwrap_or(0.0))
    }

    /// One Chrome; agents 1..3 each in their own browser context (Target.createBrowserContext) and window, on `url`.
    fn chrome_contexts(app: &NSApplication, chrome: &str, url: &str, secs: u64) -> Value {
        let dir = std::env::temp_dir().join(format!("sp7b-chrome-ctx-{}", std::process::id()));
        let Some((mut child, mut cdp)) = chrome_pipe(chrome, &dir, "about:blank") else {
            return json!({ "error": "could not start Chrome with a CDP pipe" });
        };
        let root = i32::try_from(child.id()).unwrap_or(0);
        pump(app, Duration::from_secs(8));
        let version = cdp.call("Browser.getVersion", json!({}), None);
        let mut levels = vec![chrome_level(app, root, secs, 0)];
        let mut sessions: Vec<String> = Vec::new();
        let mut errors = Vec::new();
        for k in 1..=3usize {
            let ctx = cdp.call(
                "Target.createBrowserContext",
                json!({ "disposeOnDetach": false }),
                None,
            );
            let ctx_id = ctx["result"]["browserContextId"]
                .as_str()
                .unwrap_or_default()
                .to_owned();
            let target = cdp.call(
                "Target.createTarget",
                json!({ "url": url, "browserContextId": ctx_id, "newWindow": true }),
                None,
            );
            let tid = target["result"]["targetId"]
                .as_str()
                .unwrap_or_default()
                .to_owned();
            let att = cdp.call(
                "Target.attachToTarget",
                json!({ "targetId": tid, "flatten": true }),
                None,
            );
            match att["result"]["sessionId"].as_str() {
                Some(s) => sessions.push(s.to_owned()),
                None => errors
                    .push(json!({ "agent": k, "context": ctx, "target": target, "attach": att })),
            }
            pump(app, Duration::from_secs(4));
            let mut level = chrome_level(app, root, secs, k);
            let page: Vec<Value> = sessions
                .iter()
                .map(|s| {
                    cdp.call(
                        "Runtime.evaluate",
                        json!({ "expression": "typeof S==='undefined'?null:{fps:S.fps,vis:document.visibilityState}", "returnByValue": true }),
                        Some(s),
                    )["result"]["result"]["value"]
                        .clone()
                })
                .collect();
            level["page"] = json!(page);
            levels.push(level);
        }
        let marginal: Vec<Value> = levels
            .windows(2)
            .filter_map(|w| match w {
                [a, b] => Some(json!({
                    "to_agents": b["agents"],
                    "footprint_mb": delta(a, b, "footprint_mb"),
                    "rss_mb": delta(a, b, "rss_mb"),
                    "cpu_pct": delta(a, b, "cpu_pct"),
                })),
                _ => None,
            })
            .collect();
        let per_extra_agent = match (levels.get(1), levels.get(3)) {
            (Some(a), Some(b)) => json!({
                "footprint_mb": round1(delta(a, b, "footprint_mb") / 2.0),
                "rss_mb": round1(delta(a, b, "rss_mb") / 2.0),
                "cpu_pct": round1(delta(a, b, "cpu_pct") / 2.0),
            }),
            _ => Value::Null,
        };
        let tree = descendants(root);
        let _ = cdp.call("Browser.close", json!({}), None);
        let end = Instant::now() + Duration::from_secs(5);
        while Instant::now() < end && child.try_wait().ok().flatten().is_none() {
            pump(app, Duration::from_millis(100));
        }
        for pid in tree {
            unsafe { libc::kill(pid, libc::SIGKILL) };
        }
        let _ = child.wait();
        let _ = std::fs::remove_dir_all(&dir);
        json!({
            "product": version["result"]["product"],
            "levels": levels,
            "marginal": marginal,
            "per_extra_agent_from_1_to_3": per_extra_agent,
            "errors": errors,
        })
    }

    // ---------------------------------------------------------------- environment

    fn sysctl_str(name: &CStr) -> Option<String> {
        let mut len: libc::size_t = 0;
        let r = unsafe {
            libc::sysctlbyname(
                name.as_ptr(),
                std::ptr::null_mut(),
                &mut len,
                std::ptr::null_mut(),
                0,
            )
        };
        if r != 0 || len == 0 {
            return None;
        }
        let mut buf = vec![0u8; len];
        let r = unsafe {
            libc::sysctlbyname(
                name.as_ptr(),
                buf.as_mut_ptr().cast(),
                &mut len,
                std::ptr::null_mut(),
                0,
            )
        };
        if r != 0 {
            return None;
        }
        buf.truncate(len);
        buf.push(0);
        CStr::from_bytes_until_nul(&buf)
            .ok()
            .map(|s| s.to_string_lossy().trim().to_owned())
    }

    fn sysctl_u64(name: &CStr) -> Option<u64> {
        let mut v: u64 = 0;
        let mut len = std::mem::size_of::<u64>();
        let r = unsafe {
            libc::sysctlbyname(
                name.as_ptr(),
                (&raw mut v).cast(),
                &mut len,
                std::ptr::null_mut(),
                0,
            )
        };
        (r == 0).then_some(v)
    }

    // ---------------------------------------------------------------- the run

    pub fn run() {
        let Some(mtm) = MainThreadMarker::new() else {
            return;
        };
        let app = NSApplication::sharedApplication(mtm);
        app.setActivationPolicy(NSApplicationActivationPolicy::Regular);
        app.finishLaunching();
        let mut out = serde_json::Map::new();
        let os = NSProcessInfo::processInfo().operatingSystemVersion();
        let mem_gb = sysctl_u64(c"hw.memsize").map(|b| round1(b as f64 / 1_073_741_824.0));
        out.insert(
            "env".into(),
            json!({
                "macos": format!("{}.{}.{}", os.majorVersion, os.minorVersion, os.patchVersion),
                "arch": std::env::consts::ARCH,
                "cpus": std::thread::available_parallelism().map(|n| n.get()).unwrap_or(0),
                "mac_model": sysctl_str(c"hw.model"),
                "cpu": sysctl_str(c"machdep.cpu.brand_string"),
                "memory_gb": mem_gb,
                "screens": park_origin(mtm).1,
                "sp7b_dnd": std::env::var("SP7B_DND").ok(),
                "sp7b_full": std::env::var("SP7B_FULL").ok(),
            }),
        );
        let Some(port) = start_server() else {
            println!("SP7B: could not start the local server");
            return;
        };
        let baseline = webkit_pids();
        let main_url = format!("http://127.0.0.1:{port}/main");
        let handler = Handler::new(mtm);
        let ui = UiDelegate::new(mtm);
        let upload = std::env::temp_dir().join("sp7b-upload.txt");
        let _ = std::fs::write(&upload, "hello upload");
        ui.ivars().log.borrow_mut().upload = Some(upload.display().to_string());

        // The main probe: recorder, throughput, (input), tools.
        let cfg = config(mtm, Some(&handler), None, false);
        let p = Probe::new(mtm, &cfg, "SP7b probe", 80.0, Kind::Plain);
        unsafe { p.view.setUIDelegate(Some(ProtocolObject::from_ref(&*ui))) };
        p.window.makeKeyAndOrderFront(None);
        app.activateIgnoringOtherApps(true);
        phase(&mut out, "recorder", || {
            recorder(&app, &p, &handler, &main_url)
        });
        phase(&mut out, "throughput", || throughput(&app, &p, &handler));
        if std::env::var("SP7B_FULL").as_deref() == Ok("1") {
            phase(&mut out, "input", || input(&app, &p));
        } else {
            out.insert(
                "input".into(),
                json!({ "skipped": "settled in runs 1-2; SP7B_FULL=1 runs it" }),
            );
        }
        phase(&mut out, "tools", || tools(&app, &p, &ui, port));
        p.close(&app);

        phase(&mut out, "throttling", || throttling(mtm, &app, &main_url));
        phase(&mut out, "invisible_window", || {
            invisible_window(mtm, &app, &main_url)
        });
        phase(&mut out, "tiny_window", || {
            tiny_window(mtm, &app, &main_url)
        });
        phase(&mut out, "hover", || hover(mtm, &app, &main_url));
        phase(&mut out, "isolation", || {
            isolation(mtm, &app, port, os.majorVersion)
        });
        phase(&mut out, "cost", || {
            cost(mtm, &app, &handler, port, &baseline, os.majorVersion)
        });

        let _ = std::fs::remove_file(&upload);
        println!("=== SP7B RESULT BEGIN ===");
        println!(
            "{}",
            serde_json::to_string_pretty(&Value::Object(out)).unwrap_or_default()
        );
        println!("=== SP7B RESULT END ===");
        std::process::exit(0);
    }

    /// Frames reached, worlds, console, cross-frame scripting.
    fn recorder(app: &NSApplication, p: &Probe, handler: &Handler, url: &str) -> Value {
        let loaded = load(app, &p.view, url);
        wait(app, Duration::from_secs(5), || {
            handler.stats().frames.len() >= 3
        });
        pump(app, Duration::from_millis(1500));
        let _ = eval(app, &p.view, "(console.log('sp7b console from main'),true)");
        pump(app, Duration::from_millis(300));
        let cross_eval = {
            let frames = handler.stats().frames.clone();
            let mut v = serde_json::Map::new();
            for kind in ["same", "cross"] {
                if let Some(f) = frames.get(kind) {
                    v.insert(
                        kind.into(),
                        eval_in_frame(app, &p.view, f, "document.title+' @ '+location.origin"),
                    );
                }
            }
            Value::Object(v)
        };
        let worlds = eval(
            app,
            &p.view,
            "({page_sees_recorder_handler:typeof webkit.messageHandlers.sp7b,page_sees_isolated_handler:typeof webkit.messageHandlers.sp7bIso,\
main_reads_cross_dom:(()=>{try{return !!cross.contentDocument}catch(e){return 'blocked: '+e.name}})(),\
main_reads_same_dom:(()=>{try{return !!same.contentDocument.body}catch(e){return 'blocked: '+e.name}})()})",
        );
        let st = handler.stats();
        let kinds: BTreeSet<&str> = st
            .hellos
            .iter()
            .filter_map(|h| h["kind"].as_str())
            .collect();
        json!({
            "page_loaded": loaded,
            "reached_main": kinds.contains("main"),
            "reached_same_origin_iframe": kinds.contains("same"),
            "reached_cross_origin_iframe": kinds.contains("cross"),
            "hellos": st.hellos,
            "mutation_messages": st.muts,
            "mutation_origins": st.mut_origins,
            "isolated_world_hellos": st.iso,
            "console": st.console,
            "native_eval_in_frame": cross_eval,
            "worlds": worlds,
        })
    }

    fn throughput(app: &NSApplication, p: &Probe, handler: &Handler) -> Value {
        let mut bursts = Vec::new();
        for (n, size) in [(20_000u64, 100usize), (2_000, 10_000), (50, 1_000_000)] {
            {
                let mut st = handler.stats();
                st.burst_n = 0;
                st.burst_bytes = 0;
            }
            let t0 = Instant::now();
            let js_ms = eval(app, &p.view, &format!("__sp7bBurst({n},{size})"));
            wait(app, Duration::from_secs(60), || {
                handler.stats().burst_n >= n
            });
            let st = handler.stats();
            let secs = st
                .burst_last
                .map_or(0.0, |l| l.duration_since(t0).as_secs_f64())
                .max(1e-6);
            bursts.push(json!({
                "messages": n, "payload_bytes": size, "received": st.burst_n,
                "ms": round1(secs * 1000.0),
                "messages_per_s": (st.burst_n as f64 / secs).round(),
                "mb_per_s": round1(st.burst_bytes as f64 / 1_048_576.0 / secs),
                "js_post_ms": js_ms,
            }));
        }
        let mut lat = Vec::new();
        for i in 0..50 {
            let before = handler.stats().mut_main;
            let t0 = Instant::now();
            let src = ns(&format!("m.textContent='needle {i}'"));
            unsafe { p.view.evaluateJavaScript_completionHandler(&src, None) };
            if wait(app, Duration::from_secs(2), || {
                handler.stats().mut_main > before
            }) {
                lat.push(t0.elapsed().as_secs_f64() * 1000.0);
            }
        }
        lat.sort_by(f64::total_cmp);
        let pct = |q: f64| {
            lat.get(((lat.len() as f64 - 1.0) * q).round() as usize)
                .copied()
                .map(round1)
        };
        json!({ "bursts": bursts, "eval_to_mutation_message_ms": { "samples": lat.len(), "median": pct(0.5), "p95": pct(0.95) } })
    }

    /// Runs 1-2's input matrix (SP7B_FULL=1 only): native input in each window state, plus editing.
    fn input(app: &NSApplication, p: &Probe) -> Value {
        let mut input = serde_json::Map::new();
        for state in STATES {
            let w = window_state(app, p, state);
            let via_window = input_case(app, p, Route::Window);
            let via_view = input_case(app, p, Route::View);
            input.insert(
                state.into(),
                json!({ "window": w, "via_window_send_event": via_window, "via_view_responder": via_view,
                    "snapshot": snapshot(app, &p.view) }),
            );
        }
        window_state(app, p, "visible");
        input.insert("editing_visible".into(), guard(|| editing(app, p)));
        window_state(app, p, "hidden");
        input.insert("editing_hidden".into(), guard(|| editing(app, p)));
        window_state(app, p, "visible");
        Value::Object(input)
    }

    /// The other agent tools: dialogs, file upload, find, select_option, HTML5 drag and drop, back. Each on its own.
    fn tools(app: &NSApplication, p: &Probe, ui: &UiDelegate, port: u16) -> Value {
        let mut tools = serde_json::Map::new();
        window_state(app, p, "visible");
        phase(&mut tools, "tools.dialogs", || {
            eval(
                app,
                &p.view,
                "(setTimeout(()=>{alert('sp7b alert');S.confirmed=confirm('sp7b confirm?')},0),true)",
            );
            pump(app, Duration::from_millis(500));
            json!({ "delegate_saw": ui.ivars().log.borrow().dialogs.clone(), "confirm_returned": eval(app, &p.view, "S.confirmed") })
        });
        phase(&mut tools, "tools.file_upload", || {
            let f = center(app, p, "f");
            click(app, p, Route::View, f);
            pump(app, Duration::from_millis(800));
            let after_click = eval(app, &p.view, "S.file");
            let panels_after_click = ui.ivars().log.borrow().open_panels;
            eval(app, &p.view, "(S.file='',f.value='',f.click(),true)");
            pump(app, Duration::from_millis(800));
            json!({ "native_click": { "open_panels": panels_after_click, "files": after_click },
                "js_click_from_evaluate": { "open_panels": ui.ivars().log.borrow().open_panels, "files": eval(app, &p.view, "S.file") } })
        });
        phase(&mut tools, "tools.find_string", || {
            let found: Rc<RefCell<Option<bool>>> = Rc::default();
            let fo = found.clone();
            let block = RcBlock::new(move |r: NonNull<WKFindResult>| {
                *fo.borrow_mut() = Some(unsafe { r.as_ref().matchFound() });
            });
            unsafe {
                p.view
                    .findString_withConfiguration_completionHandler(&ns("needle"), None, &block)
            };
            wait(app, Duration::from_secs(5), || found.borrow().is_some());
            let m = *found.borrow();
            json!({ "match_found": m })
        });
        phase(&mut tools, "tools.select_option", || {
            let js = eval(
                app,
                &p.view,
                "(S.selectEv=[],s.value='three',s.dispatchEvent(new Event('input',{bubbles:true})),\
s.dispatchEvent(new Event('change',{bubbles:true})),S.selectEv)",
            );
            eval(app, &p.view, "(s.value='one',S.selectEv=[],s.focus(),true)");
            p.window.makeFirstResponder(Some(&p.view));
            type_text(app, p, Route::View, "th");
            pump(app, Duration::from_millis(300));
            let keys = eval(app, &p.view, "({value:s.value,events:S.selectEv})");
            json!({ "js_set_value_and_dispatch": js, "native_typeahead_keys": keys,
                "native_trusted_change": keys["events"].as_array().is_some_and(|e| e.iter().any(|x| x == "change:three:true")) })
        });
        // Always emits a result: run 2's JSON had no html5_dnd key at all.
        if std::env::var("SP7B_DND").as_deref() == Ok("0") {
            tools.insert("html5_dnd".into(), json!({ "skipped": "SP7B_DND=0" }));
        } else {
            phase(&mut tools, "tools.html5_dnd", || html5_dnd(app, p));
        }
        phase(&mut tools, "tools.go_back", || {
            let idle_url = format!("http://127.0.0.1:{port}/idle");
            load(app, &p.view, &idle_url);
            unsafe { p.view.goBack() };
            let back = wait(app, Duration::from_secs(5), || {
                eval(app, &p.view, "location.pathname") == json!("/main")
            });
            json!(back)
        });
        // phase() keys carry the "tools." prefix; strip it inside the tools object.
        Value::Object(
            tools
                .into_iter()
                .map(|(k, v)| (k.trim_start_matches("tools.").to_owned(), v))
                .collect(),
        )
    }

    fn html5_dnd(app: &NSApplication, p: &Probe) -> Value {
        eval(app, &p.view, "(S.dnd=[],true)");
        let a = center(app, p, "src");
        let b = center(app, p, "dst");
        drag(app, p, Route::View, a, (b.0 - a.0, b.1 - a.1));
        pump(app, Duration::from_millis(500));
        let ev = eval(app, &p.view, "S.dnd");
        let has = |k: &str| {
            ev.as_array().is_some_and(|a| {
                a.iter()
                    .any(|e| e.as_str().is_some_and(|e| e.starts_with(k)))
            })
        };
        let verdict = if has("drop:") {
            "works: drop fired"
        } else if has("dragstart:") {
            "drag started (dragstart) but no drop: the native drag session did not follow the synthetic events"
        } else if has("mousedown:") {
            "mousedown reached the source but WebKit never started a drag (no dragstart)"
        } else {
            "nothing reached the drag source"
        };
        let js_dnd = eval(
            app,
            &p.view,
            "(()=>{S.dnd=[];const dt=new DataTransfer();for(const [k,el] of [['dragstart',src],['dragenter',dst],\
['dragover',dst],['drop',dst],['dragend',src]])el.dispatchEvent(new DragEvent(k,{bubbles:true,cancelable:true,dataTransfer:dt}));\
return {events:S.dnd,data:dt.getData('text/plain')}})()",
        );
        json!({ "native_events": ev, "verdict": verdict, "js_fallback": js_dnd })
    }

    fn isolation(mtm: MainThreadMarker, app: &NSApplication, port: u16, major: isize) -> Value {
        let url = format!("http://127.0.0.1:{port}/iso");
        let write = "(localStorage.setItem('k','A'),document.cookie='c=A; max-age=3600',true)";
        let read = "({local:localStorage.getItem('k'),cookie:document.cookie})";
        let check = |a: &WKWebsiteDataStore,
                     b: &WKWebsiteDataStore,
                     a2: &WKWebsiteDataStore|
         -> (Value, Vec<Probe>) {
            let mk = |s: &WKWebsiteDataStore, title: &str, at: f64| {
                Probe::new(
                    mtm,
                    &config(mtm, None, Some(s), false),
                    title,
                    at,
                    Kind::Plain,
                )
            };
            let pa = mk(a, "SP7b iso A", 100.0);
            load(app, &pa.view, &url);
            eval(app, &pa.view, write);
            pump(app, Duration::from_secs(1));
            let pb = mk(b, "SP7b iso B", 140.0);
            load(app, &pb.view, &url);
            let b_sees = eval(app, &pb.view, read);
            let pa2 = mk(a2, "SP7b iso A again", 180.0);
            load(app, &pa2.view, &url);
            let a2_sees = eval(app, &pa2.view, read);
            let pids = json!([pa.web_pid(), pb.web_pid(), pa2.web_pid()]);
            let v = json!({
                "b_sees": b_sees,
                "b_isolated": b_sees["local"].is_null() && b_sees["cookie"] == json!(""),
                "a_again_sees": a2_sees,
                "a_again_kept_data": a2_sees["local"] == json!("A"),
                "web_content_pids_a_b_a2": pids,
            });
            (v, vec![pa, pb, pa2])
        };
        if major >= 14 {
            let (ia, ib) = (NSUUID::new(), NSUUID::new());
            let (a, b, a2) = unsafe {
                (
                    WKWebsiteDataStore::dataStoreForIdentifier(&ia, mtm),
                    WKWebsiteDataStore::dataStoreForIdentifier(&ib, mtm),
                    WKWebsiteDataStore::dataStoreForIdentifier(&ia, mtm),
                )
            };
            let (mut v, probes) = check(&a, &b, &a2);
            v["mode"] = json!("dataStoreForIdentifier");
            v["teardown"] = teardown(
                mtm,
                app,
                Teardown {
                    probes,
                    stores: vec![a, b, a2],
                    ids: vec![ia, ib],
                    handler: None,
                    kill_first: false,
                },
            );
            v
        } else {
            let (a, b) = unsafe {
                (
                    WKWebsiteDataStore::nonPersistentDataStore(mtm),
                    WKWebsiteDataStore::nonPersistentDataStore(mtm),
                )
            };
            let (mut v, probes) = check(&a, &b, &a);
            for q in probes {
                q.close(app);
            }
            v["mode"] =
                json!("nonPersistentDataStore (macOS < 14: no per-identifier persistent store)");
            v
        }
    }

    /// N web views, each with its own data store and the recorder: idle hidden, busy hidden, offscreen, visible.
    /// Then the stepwise teardown, then Chrome (one instance per agent, and one Chrome with a context per agent).
    fn cost(
        mtm: MainThreadMarker,
        app: &NSApplication,
        handler: &Handler,
        port: u16,
        baseline: &BTreeMap<i32, String>,
        major: isize,
    ) -> Value {
        let n: usize = std::env::var("SP7B_INSTANCES")
            .ok()
            .and_then(|s| s.parse().ok())
            .unwrap_or(3);
        let mut ids: Vec<Retained<NSUUID>> = Vec::new();
        let stores: Vec<Retained<WKWebsiteDataStore>> = (0..n)
            .map(|_| {
                if major >= 14 {
                    let id = NSUUID::new();
                    let s = unsafe { WKWebsiteDataStore::dataStoreForIdentifier(&id, mtm) };
                    ids.push(id);
                    s
                } else {
                    unsafe { WKWebsiteDataStore::nonPersistentDataStore(mtm) }
                }
            })
            .collect();
        let probes: Vec<Probe> = stores
            .iter()
            .enumerate()
            .map(|(i, s)| {
                Probe::new(
                    mtm,
                    &config(mtm, Some(handler), Some(s), true),
                    "SP7b cost",
                    60.0 + 30.0 * i as f64,
                    Kind::Plain,
                )
            })
            .collect();
        let idle_url = format!("http://127.0.0.1:{port}/idle");
        let busy_url = format!("http://127.0.0.1:{port}/busy");
        let mut out = serde_json::Map::new();
        out.insert("instances".into(), json!(n));
        for q in &probes {
            load(app, &q.view, &idle_url);
        }
        pump(app, Duration::from_secs(5));
        phase(&mut out, "webkit_idle_hidden", || {
            cost_phase(app, &probes, baseline, 5)
        });
        for q in &probes {
            load(app, &q.view, &busy_url);
        }
        pump(app, Duration::from_secs(3));
        phase(&mut out, "webkit_busy_hidden", || {
            cost_phase(app, &probes, baseline, 5)
        });
        for q in &probes {
            window_state(app, q, "offscreen");
        }
        pump(app, Duration::from_secs(3));
        phase(&mut out, "webkit_busy_offscreen", || {
            cost_phase(app, &probes, baseline, 5)
        });
        for q in &probes {
            window_state(app, q, "visible");
        }
        let animating = wait(app, Duration::from_secs(5), || {
            probes.iter().all(|q| {
                eval(app, &q.view, "typeof S==='undefined'?0:S.fps")
                    .as_f64()
                    .is_some_and(|f| f > 0.0)
            })
        });
        phase(&mut out, "webkit_busy_visible", || {
            let mut v = cost_phase(app, &probes, baseline, 5);
            v["all_animating_before_measure"] = json!(animating);
            v
        });
        eprintln!("SP7B step: cost.teardown");
        let td = guard(|| {
            teardown(
                mtm,
                app,
                Teardown {
                    probes,
                    stores,
                    ids,
                    handler: Some(handler),
                    kill_first: true,
                },
            )
        });
        out.insert("teardown".into(), td);

        let chrome = std::env::var("SP7B_CHROME").unwrap_or_else(|_| {
            "/Applications/Google Chrome.app/Contents/MacOS/Google Chrome".to_owned()
        });
        if chrome != "none" && std::path::Path::new(&chrome).exists() {
            phase(&mut out, "chrome_one_instance", || {
                json!({
                    "binary": chrome.rsplit('/').next(),
                    "idle": chrome_cost(app, &chrome, &idle_url, 5),
                    "busy": chrome_cost(app, &chrome, &busy_url, 5),
                })
            });
            phase(&mut out, "chrome_contexts", || {
                json!({
                    "idle": guard(|| chrome_contexts(app, &chrome, &idle_url, 5)),
                    "busy": guard(|| chrome_contexts(app, &chrome, &busy_url, 5)),
                })
            });
        } else {
            out.insert("chrome_one_instance".into(), json!({ "skipped": true }));
            out.insert("chrome_contexts".into(), json!({ "skipped": true }));
        }
        Value::Object(out)
    }
}
