//! Spike SP7b (macOS 0.9.0, plan S4): can the Safari engine (WKWebView) be an agent's browser instead of Chrome? Throwaway
//! code on `mac/sp7b-webkit-spike`; not for merging. Findings: docs/superpowers/spikes/2026-12-16-sp7b-webkit.md.
//!
//! Run on a Mac, from `tjommie-rs`: `cargo run -p desktop-host --example sp7b_webkit`. It opens a few windows for about
//! two minutes, then prints one JSON block between `=== SP7B RESULT BEGIN ===` and `=== SP7B RESULT END ===`.
//! - `SP7B_INSTANCES`: web views in the cost run (default 3).
//! - `SP7B_CHROME`: the Chrome binary for the side-by-side cost (default: Google Chrome in /Applications); `none` skips it.
//! - `SP7B_DND=0`: skip the HTML5 drag and drop (run 1 showed it does not hang).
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
    use std::io::{Read as _, Write as _};
    use std::net::{TcpListener, TcpStream};
    use std::process::{Command, Stdio};
    use std::ptr::NonNull;
    use std::rc::Rc;
    use std::time::{Duration, Instant};

    use block2::RcBlock;
    use objc2::rc::{Retained, autoreleasepool};
    use objc2::runtime::{AnyObject, Bool, NSObject, NSObjectProtocol, ProtocolObject};
    use objc2::{DefinedClass as _, MainThreadMarker, MainThreadOnly, define_class, msg_send, sel};
    use objc2_app_kit::{
        NSApplication, NSApplicationActivationPolicy, NSBackingStoreType, NSEvent, NSEventMask,
        NSEventModifierFlags, NSEventType, NSImage, NSResponder, NSScreen, NSWindow,
        NSWindowOcclusionState, NSWindowStyleMask,
    };
    use objc2_foundation::{
        NSArray, NSDate, NSDefaultRunLoopMode, NSError, NSNotFound, NSPoint, NSProcessInfo,
        NSRange, NSRect, NSSize, NSString, NSURL, NSURLRequest, NSUUID,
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

    impl Probe {
        fn new(
            mtm: MainThreadMarker,
            config: &WKWebViewConfiguration,
            title: &str,
            at: f64,
            agent_window: bool,
        ) -> Self {
            let rect = NSRect::new(NSPoint::new(at, at), NSSize::new(W, H));
            let style = NSWindowStyleMask::Titled
                | NSWindowStyleMask::Closable
                | NSWindowStyleMask::Miniaturizable
                | NSWindowStyleMask::Resizable;
            let window = if agent_window {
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
            window.setContentView(Some(&view));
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

    fn mouse(p: &Probe, route: Route, ty: NSEventType, x: f64, y: f64) {
        // CSS px from the top left of the view are window points from the bottom left (zoom 1, view fills the window).
        let ev = NSEvent::mouseEventWithType_location_modifierFlags_timestamp_windowNumber_context_eventNumber_clickCount_pressure(
            ty,
            NSPoint::new(x, H - y),
            NSEventModifierFlags::empty(),
            uptime(),
            p.window.windowNumber(),
            None,
            0,
            1,
            1.0,
        );
        if let Some(ev) = ev {
            deliver(p, route, &ev);
        }
    }

    /// A `mouseEntered:` as a tracking area would send it (WebKit treats it like a move).
    fn mouse_entered(p: &Probe, route: Route, x: f64, y: f64) {
        let ev = unsafe {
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
        };
        if let Some(ev) = ev {
            deliver(p, route, &ev);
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

    /// Remove a persistent store, retrying once a second while WebKit still reports it in use.
    fn remove_store(mtm: MainThreadMarker, app: &NSApplication, id: &NSUUID) -> Value {
        let mut attempts = Vec::new();
        for _ in 0..10 {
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
            let outcome = res.borrow().clone();
            match outcome {
                Some(None) => {
                    attempts.push(json!("ok"));
                    return json!({ "ok": true, "attempts": attempts });
                }
                Some(Some(e)) => attempts.push(json!(e)),
                None => attempts.push(json!("timeout")),
            }
            pump(app, Duration::from_secs(1));
        }
        json!({ "ok": false, "attempts": attempts })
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
        out.insert(
            "env".into(),
            json!({
                "macos": format!("{}.{}.{}", os.majorVersion, os.minorVersion, os.patchVersion),
                "arch": std::env::consts::ARCH,
                "cpus": std::thread::available_parallelism().map(|n| n.get()).unwrap_or(0),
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

        // 1. The recorder: frames reached, worlds, console, cross-frame scripting, throughput, latency.
        let cfg = config(mtm, Some(&handler), None, false);
        let p = Probe::new(mtm, &cfg, "SP7b probe", 80.0, false);
        unsafe { p.view.setUIDelegate(Some(ProtocolObject::from_ref(&*ui))) };
        p.window.makeKeyAndOrderFront(None);
        app.activateIgnoringOtherApps(true);
        let loaded = load(&app, &p.view, &main_url);
        wait(&app, Duration::from_secs(5), || {
            handler.stats().frames.len() >= 3
        });
        pump(&app, Duration::from_millis(1500));
        let _ = eval(
            &app,
            &p.view,
            "(console.log('sp7b console from main'),true)",
        );
        pump(&app, Duration::from_millis(300));
        let cross_eval = {
            let frames = handler.stats().frames.clone();
            let mut v = serde_json::Map::new();
            for kind in ["same", "cross"] {
                if let Some(f) = frames.get(kind) {
                    v.insert(
                        kind.into(),
                        eval_in_frame(&app, &p.view, f, "document.title+' @ '+location.origin"),
                    );
                }
            }
            Value::Object(v)
        };
        let worlds = eval(
            &app,
            &p.view,
            "({page_sees_recorder_handler:typeof webkit.messageHandlers.sp7b,page_sees_isolated_handler:typeof webkit.messageHandlers.sp7bIso,\
main_reads_cross_dom:(()=>{try{return !!cross.contentDocument}catch(e){return 'blocked: '+e.name}})(),\
main_reads_same_dom:(()=>{try{return !!same.contentDocument.body}catch(e){return 'blocked: '+e.name}})()})",
        );
        {
            let st = handler.stats();
            let kinds: BTreeSet<&str> = st
                .hellos
                .iter()
                .filter_map(|h| h["kind"].as_str())
                .collect();
            out.insert(
                "recorder".into(),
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
                }),
            );
        }

        let mut bursts = Vec::new();
        for (n, size) in [(20_000u64, 100usize), (2_000, 10_000), (50, 1_000_000)] {
            {
                let mut st = handler.stats();
                st.burst_n = 0;
                st.burst_bytes = 0;
            }
            let t0 = Instant::now();
            let js_ms = eval(&app, &p.view, &format!("__sp7bBurst({n},{size})"));
            wait(&app, Duration::from_secs(60), || {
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
            if wait(&app, Duration::from_secs(2), || {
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
        out.insert(
            "throughput".into(),
            json!({ "bursts": bursts, "eval_to_mutation_message_ms": { "samples": lat.len(), "median": pct(0.5), "p95": pct(0.95) } }),
        );

        // 2. Native input in each window state, through the window and straight to the view; snapshots too.
        let mut input = serde_json::Map::new();
        for state in STATES {
            let w = window_state(&app, &p, state);
            let via_window = input_case(&app, &p, Route::Window);
            let via_view = input_case(&app, &p, Route::View);
            input.insert(
                state.into(),
                json!({ "window": w, "via_window_send_event": via_window, "via_view_responder": via_view,
                    "snapshot": snapshot(&app, &p.view) }),
            );
        }
        window_state(&app, &p, "visible");
        input.insert("editing_visible".into(), editing(&app, &p));
        window_state(&app, &p, "hidden");
        input.insert("editing_hidden".into(), editing(&app, &p));
        out.insert("input".into(), Value::Object(input));

        // 2b. Throttling: the same page and window states with WKPreferences.inactiveSchedulingPolicy = none.
        let pn = Probe::new(
            mtm,
            &config(mtm, None, None, true),
            "SP7b no throttle",
            110.0,
            false,
        );
        load(&app, &pn.view, &main_url);
        let policy = unsafe {
            pn.view
                .configuration()
                .preferences()
                .inactiveSchedulingPolicy()
        };
        let mut throttle = serde_json::Map::new();
        throttle.insert("policy_read_back".into(), json!(policy.0));
        for state in STATES {
            let w = window_state(&app, &pn, state);
            let s = eval(&app, &pn.view, STATE);
            throttle.insert(
                state.into(),
                json!({ "window": w, "visibility": s["visibility"], "raf_fps": s["raf_fps"],
                    "interval_10ms_per_s": s["interval_10ms_per_s"] }),
            );
        }
        pn.close(&app);
        out.insert("no_throttle_policy".into(), Value::Object(throttle));

        // 2c. The agent window (says it is key, never pulled back on screen) with throttling off: hover, drag, speed.
        let pk = Probe::new(
            mtm,
            &config(mtm, None, None, true),
            "SP7b agent window",
            140.0,
            true,
        );
        load(&app, &pk.view, &main_url);
        let mut agent = serde_json::Map::new();
        for state in STATES {
            let w = window_state(&app, &pk, state);
            agent.insert(
                state.into(),
                json!({ "window": w, "via_view_responder": input_case(&app, &pk, Route::View),
                    "snapshot": snapshot(&app, &pk.view) }),
            );
        }
        pk.close(&app);
        out.insert("agent_window".into(), Value::Object(agent));
        window_state(&app, &p, "visible");

        // 5. The other agent tools that need a check: dialogs, file upload, find, select_option, back.
        let mut tools = serde_json::Map::new();
        eval(
            &app,
            &p.view,
            "(setTimeout(()=>{alert('sp7b alert');S.confirmed=confirm('sp7b confirm?')},0),true)",
        );
        pump(&app, Duration::from_millis(500));
        tools.insert(
            "dialogs".into(),
            json!({ "delegate_saw": ui.ivars().log.borrow().dialogs.clone(), "confirm_returned": eval(&app, &p.view, "S.confirmed") }),
        );
        let f = center(&app, &p, "f");
        click(&app, &p, Route::View, f);
        pump(&app, Duration::from_millis(800));
        let after_click = eval(&app, &p.view, "S.file");
        let panels_after_click = ui.ivars().log.borrow().open_panels;
        eval(&app, &p.view, "(S.file='',f.value='',f.click(),true)");
        pump(&app, Duration::from_millis(800));
        tools.insert(
            "file_upload".into(),
            json!({ "native_click": { "open_panels": panels_after_click, "files": after_click },
                "js_click_from_evaluate": { "open_panels": ui.ivars().log.borrow().open_panels, "files": eval(&app, &p.view, "S.file") } }),
        );
        let found: Rc<RefCell<Option<bool>>> = Rc::default();
        let fo = found.clone();
        let block = RcBlock::new(move |r: NonNull<WKFindResult>| {
            *fo.borrow_mut() = Some(unsafe { r.as_ref().matchFound() });
        });
        unsafe {
            p.view
                .findString_withConfiguration_completionHandler(&ns("needle"), None, &block)
        };
        wait(&app, Duration::from_secs(5), || found.borrow().is_some());
        tools.insert(
            "find_string".into(),
            json!({ "match_found": *found.borrow() }),
        );
        // select_option. Run 1's "three:false" was the value plus the isTrusted of the change event the test dispatched
        // itself: a JS-made event is always untrusted, so it said nothing about WebKit. Now: (a) the JS route, untrusted
        // by construction; (b) native keys on the focused <select> (type-ahead "th" picks "three" without opening the
        // native menu, which a click would open modally); the page logs input and change with isTrusted.
        let js = eval(
            &app,
            &p.view,
            "(S.selectEv=[],s.value='three',s.dispatchEvent(new Event('input',{bubbles:true})),\
s.dispatchEvent(new Event('change',{bubbles:true})),S.selectEv)",
        );
        eval(
            &app,
            &p.view,
            "(s.value='one',S.selectEv=[],s.focus(),true)",
        );
        p.window.makeFirstResponder(Some(&p.view));
        type_text(&app, &p, Route::View, "th");
        pump(&app, Duration::from_millis(300));
        let keys = eval(&app, &p.view, "({value:s.value,events:S.selectEv})");
        tools.insert(
            "select_option".into(),
            json!({ "js_set_value_and_dispatch": js, "native_typeahead_keys": keys,
                "native_trusted_change": keys["events"].as_array().is_some_and(|e| e.iter().any(|x| x == "change:three:true")) }),
        );
        if std::env::var("SP7B_DND").as_deref() != Ok("0") {
            // HTML5 drag and drop with the same proper mouseDown → mouseDragged… → mouseUp sequence, to the view.
            eval(&app, &p.view, "(S.dnd=[],true)");
            let a = center(&app, &p, "src");
            let b = center(&app, &p, "dst");
            drag(&app, &p, Route::View, a, (b.0 - a.0, b.1 - a.1));
            pump(&app, Duration::from_millis(500));
            let ev = eval(&app, &p.view, "S.dnd");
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
            // The fallback an agent would use: DragEvents with a DataTransfer made in JS (untrusted by construction).
            let js_dnd = eval(
                &app,
                &p.view,
                "(()=>{S.dnd=[];const dt=new DataTransfer();for(const [k,el] of [['dragstart',src],['dragenter',dst],\
['dragover',dst],['drop',dst],['dragend',src]])el.dispatchEvent(new DragEvent(k,{bubbles:true,cancelable:true,dataTransfer:dt}));\
return {events:S.dnd,data:dt.getData('text/plain')}})()",
            );
            tools.insert(
                "html5_dnd".into(),
                json!({ "native_events": ev, "verdict": verdict, "js_fallback": js_dnd }),
            );
        }
        let idle_url = format!("http://127.0.0.1:{port}/idle");
        load(&app, &p.view, &idle_url);
        unsafe { p.view.goBack() };
        let back = wait(&app, Duration::from_secs(5), || {
            eval(&app, &p.view, "location.pathname") == json!("/main")
        });
        tools.insert("go_back".into(), json!(back));
        out.insert("tools".into(), Value::Object(tools));
        p.close(&app);

        // 3. Per-agent isolation.
        out.insert(
            "isolation".into(),
            isolation(mtm, &app, port, os.majorVersion),
        );

        // 4. Cost: N hidden web views, each with its own data store and the recorder, idle then busy; then busy visible.
        let n: usize = std::env::var("SP7B_INSTANCES")
            .ok()
            .and_then(|s| s.parse().ok())
            .unwrap_or(3);
        let stores: Vec<Retained<WKWebsiteDataStore>> = (0..n)
            .map(|_| {
                if os.majorVersion >= 14 {
                    unsafe { WKWebsiteDataStore::dataStoreForIdentifier(&NSUUID::new(), mtm) }
                } else {
                    unsafe { WKWebsiteDataStore::nonPersistentDataStore(mtm) }
                }
            })
            .collect();
        // The earlier probes are closed by now. Cost views run with throttling off, so the busy page animates.
        let probes: Vec<Probe> = stores
            .iter()
            .enumerate()
            .map(|(i, s)| {
                Probe::new(
                    mtm,
                    &config(mtm, Some(&handler), Some(s), true),
                    "SP7b cost",
                    60.0 + 30.0 * i as f64,
                    false,
                )
            })
            .collect();
        let idle_url = format!("http://127.0.0.1:{port}/idle");
        let busy_url = format!("http://127.0.0.1:{port}/busy");
        for q in &probes {
            load(&app, &q.view, &idle_url);
        }
        pump(&app, Duration::from_secs(5));
        let idle_hidden = cost_phase(&app, &probes, &baseline, 5);
        for q in &probes {
            load(&app, &q.view, &busy_url);
        }
        pump(&app, Duration::from_secs(3));
        let busy_hidden = cost_phase(&app, &probes, &baseline, 5);
        for q in &probes {
            window_state(&app, q, "offscreen");
        }
        pump(&app, Duration::from_secs(3));
        let busy_offscreen = cost_phase(&app, &probes, &baseline, 5);
        for q in &probes {
            window_state(&app, q, "visible");
        }
        let animating = wait(&app, Duration::from_secs(5), || {
            probes.iter().all(|q| {
                eval(&app, &q.view, "typeof S==='undefined'?0:S.fps")
                    .as_f64()
                    .is_some_and(|f| f > 0.0)
            })
        });
        let mut busy_visible = cost_phase(&app, &probes, &baseline, 5);
        busy_visible["all_animating_before_measure"] = json!(animating);
        for q in probes {
            q.close(&app);
        }
        let cost_ids: Vec<Retained<NSUUID>> = stores
            .iter()
            .filter_map(|s| unsafe { s.identifier() })
            .collect();
        autoreleasepool(|_| drop(stores));
        pump(&app, Duration::from_secs(1));
        let cost_removed: Vec<Value> = cost_ids
            .iter()
            .map(|id| remove_store(mtm, &app, id))
            .collect();

        let chrome = std::env::var("SP7B_CHROME").unwrap_or_else(|_| {
            "/Applications/Google Chrome.app/Contents/MacOS/Google Chrome".to_owned()
        });
        let chrome_v = if chrome != "none" && std::path::Path::new(&chrome).exists() {
            json!({
                "binary": chrome.rsplit('/').next(),
                "idle": chrome_cost(&app, &chrome, &idle_url, 5),
                "busy": chrome_cost(&app, &chrome, &busy_url, 5),
            })
        } else {
            json!({ "skipped": true })
        };
        out.insert(
            "cost".into(),
            json!({
                "instances": n,
                "webkit_idle_hidden": idle_hidden,
                "webkit_busy_hidden": busy_hidden,
                "webkit_busy_offscreen": busy_offscreen,
                "webkit_busy_visible": busy_visible,
                "remove_store": cost_removed,
                "chrome_one_instance": chrome_v,
            }),
        );

        let _ = std::fs::remove_file(&upload);
        println!("=== SP7B RESULT BEGIN ===");
        println!(
            "{}",
            serde_json::to_string_pretty(&Value::Object(out)).unwrap_or_default()
        );
        println!("=== SP7B RESULT END ===");
        std::process::exit(0);
    }

    fn isolation(mtm: MainThreadMarker, app: &NSApplication, port: u16, major: isize) -> Value {
        let url = format!("http://127.0.0.1:{port}/iso");
        let write = "(localStorage.setItem('k','A'),document.cookie='c=A; max-age=3600',true)";
        let read = "({local:localStorage.getItem('k'),cookie:document.cookie})";
        let run =
            |a: &WKWebsiteDataStore, b: &WKWebsiteDataStore, a2: &WKWebsiteDataStore| -> Value {
                let pa = Probe::new(
                    mtm,
                    &config(mtm, None, Some(a), false),
                    "SP7b iso A",
                    100.0,
                    false,
                );
                load(app, &pa.view, &url);
                eval(app, &pa.view, write);
                pump(app, Duration::from_secs(1));
                let pb = Probe::new(
                    mtm,
                    &config(mtm, None, Some(b), false),
                    "SP7b iso B",
                    140.0,
                    false,
                );
                load(app, &pb.view, &url);
                let b_sees = eval(app, &pb.view, read);
                let pa2 = Probe::new(
                    mtm,
                    &config(mtm, None, Some(a2), false),
                    "SP7b iso A again",
                    180.0,
                    false,
                );
                load(app, &pa2.view, &url);
                let a2_sees = eval(app, &pa2.view, read);
                let pids = json!([pa.web_pid(), pb.web_pid(), pa2.web_pid()]);
                for p in [pa, pb, pa2] {
                    p.close(app);
                }
                json!({
                    "b_sees": b_sees,
                    "b_isolated": b_sees["local"].is_null() && b_sees["cookie"] == json!(""),
                    "a_again_sees": a2_sees,
                    "a_again_kept_data": a2_sees["local"] == json!("A"),
                    "web_content_pids_a_b_a2": pids,
                })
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
            let mut v = run(&a, &b, &a2);
            // The views are closed inside run(); drop the stores too before asking WebKit to remove them.
            autoreleasepool(|_| drop((a, b, a2)));
            pump(app, Duration::from_secs(1));
            let removed: Vec<Value> = [&ia, &ib]
                .iter()
                .map(|id| remove_store(mtm, app, id))
                .collect();
            v["mode"] = json!("dataStoreForIdentifier");
            v["remove_store"] = json!(removed);
            v
        } else {
            let (a, b) = unsafe {
                (
                    WKWebsiteDataStore::nonPersistentDataStore(mtm),
                    WKWebsiteDataStore::nonPersistentDataStore(mtm),
                )
            };
            let mut v = run(&a, &b, &a);
            v["mode"] =
                json!("nonPersistentDataStore (macOS < 14: no per-identifier persistent store)");
            v
        }
    }
}
