//! Spike B3-0 (macOS 0.9.0, plan "B3 — The Mac desktop panel (live page)"): can Tjommie show the agent's LIVE page
//! inside its own window when the page lives in a separate helper process? Throwaway code on
//! `mac/b3-0-layer-host-spike`; not for merging.
//!
//! Two processes, one binary. The host (this process) is a plain AppKit window; it re-launches itself with
//! `--helper <fd>` over a `socketpair`. The helper (accessory app, never activated) puts a WKWebView in SP7b's hidden
//! window (alpha 0, ignores mouse, sharing none, level -1, window occlusion detection off), exports a layer through a
//! private `CAContext` (class looked up at run time, no private framework linked) and sends the context id over the
//! socket. The host draws it with a `CALayerHost` (also looked up at run time) in its content view, forwards mouse,
//! wheel and keys to the helper, and the helper injects them the way SP7b proved (view responder methods,
//! `_simulateMouseMove:` for hover, the wheel as a `CGEvent` re-targeted at the helper window).
//!
//! Run on a Mac, from `tjommie-rs`: `cargo run -p desktop-host --example b3_0_layer_host`. It runs about a minute of
//! scripted phases, then prints one JSON block between `=== B3-0 RESULT BEGIN ===` and `=== B3-0 RESULT END ===` (also
//! written to `$B30_OUT/result.json`).
//! - `B30_CONTEXT=cgs|remote`: `+[CAContext contextWithCGSConnection:options:]` (default, Chrome's way) or
//!   `+[CAContext remoteContextWithOptions:]` (WebKit's way).
//! - `B30_LAYER=view|content|webroot|webcontent`: export the web view's layer (default), its holder view's layer, the
//!   largest sublayer of the web view's layer (WebKit's own root), or skip our own context and host a `CALayerHost`
//!   WebKit already has inside the web view (`B30_PICK=largest|first|last|<n>` picks which one, default largest; round
//!   1 picked the first, which may be the video's).
//! - `B30_GEOM=auto|frame|flip|origin|top|top_flip|copy|same|same_raw`: how our `CALayerHost` is placed in the view
//!   (see `Host::apply_geom`). `auto` (default) tries every mode once on screen, checks the screenshot's pixels and
//!   keeps the first that shows the whole page; `B30_SWEEP=0` skips that sweep (then `auto` means `frame`).
//! - `B30_REEXPORT=change|place|off`: for our own context, set its layer again when the web view's layer changed
//!   (default), also after every resize, or never.
//! - `B30_URL`: load this page instead of the built-in test page (frame rate is still measured).
//! - `B30_FREE_SECS`: after the scripted phases, keep running this long for hands-on testing (default 0).
//! - `B30_SPACES=1`: also switch Space with Ctrl+Right / Ctrl+Left through System Events (needs two Spaces and
//!   Accessibility permission for the terminal).
//! - `B30_SHARING=none|readonly`: the helper window's sharing type (default none, as the plan says).
//! - `B30_OUT`: folder for the screenshots and result (default `$TMPDIR/b3-0`).

#[cfg(not(target_os = "macos"))]
fn main() {}

#[cfg(target_os = "macos")]
fn main() {
    mac::run();
}

// Throwaway spike: JSON is read with serde_json's `value["key"]` (Null when absent, never a panic on a Value), and the
// helper, screencapture and osascript are started directly (spawn::command() exists for Windows' CREATE_NO_WINDOW).
// `activateIgnoringOtherApps` is deprecated on 14 but is what brings an unbundled binary's window to the front.
#[cfg(target_os = "macos")]
#[allow(
    clippy::indexing_slicing,
    clippy::disallowed_methods,
    clippy::too_many_lines,
    deprecated
)]
mod mac {
    use std::cell::RefCell;
    use std::ffi::CStr;
    use std::io::{BufRead as _, BufReader, Write as _};
    use std::os::fd::FromRawFd as _;
    use std::os::unix::net::UnixStream;
    use std::panic::AssertUnwindSafe;
    use std::path::PathBuf;
    use std::process::{Child, Command};
    use std::ptr::NonNull;
    use std::rc::Rc;
    use std::sync::mpsc;
    use std::time::{Duration, Instant};

    use block2::RcBlock;
    use objc2::rc::{Retained, autoreleasepool};
    use objc2::runtime::{
        AnyClass, AnyObject, Bool, Imp, MessageReceiver as _, NSObject, NSObjectProtocol,
        ProtocolObject, Sel,
    };
    use objc2::{MainThreadMarker, MainThreadOnly, define_class, msg_send};
    use objc2_app_kit::{
        NSApplication, NSApplicationActivationPolicy, NSBackingStoreType, NSEvent, NSEventMask,
        NSEventModifierFlags, NSEventType, NSResponder, NSScreen, NSView, NSWindow,
        NSWindowCollectionBehavior, NSWindowSharingType, NSWindowStyleMask, NSWorkspace,
    };
    use objc2_core_foundation::{CFData, CGPoint};
    use objc2_core_graphics::{CGEvent, CGEventField, CGScrollEventUnit};
    use objc2_foundation::{
        NSArray, NSDate, NSDefaultRunLoopMode, NSDictionary, NSError, NSNotification,
        NSNotificationCenter, NSPoint, NSProcessInfo, NSRect, NSSize, NSString, NSURL,
        NSURLRequest,
    };
    use objc2_web_kit::{
        WKInactiveSchedulingPolicy, WKUserContentController, WKUserScript,
        WKUserScriptInjectionTime, WKWebView, WKWebViewConfiguration,
    };
    use serde_json::{Value, json};

    // ---------------------------------------------------------------- shared

    const BEGIN: &str = "=== B3-0 RESULT BEGIN ===";
    const END: &str = "=== B3-0 RESULT END ===";

    /// Frame counters in every page, the built-in one or `B30_URL`: rAF per second and a 10 ms timer per second.
    const COUNTERS: &str = "(()=>{const B=window.__b30={fps:0,tick:0,frames:0};let fr=0,tk=0;\
(function r(){fr++;B.frames++;requestAnimationFrame(r)})();setInterval(()=>tk++,10);\
setInterval(()=>{B.fps=fr;fr=0;B.tick=tk;tk=0},1000)})();";

    /// The test page: a big frame counter, a moving bar, a canvas, a `<video>` playing that canvas (WebKit's media
    /// path), a button, an input, a hover box and 300 rows to scroll.
    const PAGE: &str = r#"<!doctype html><meta charset=utf-8><title>B3-0</title>
<style>body{margin:0;font:16px system-ui;background:#fff}
#hud{position:fixed;top:0;left:0;right:0;height:110px;background:#123;color:#fff;z-index:2;display:flex;gap:12px;align-items:center;padding:0 12px}
#n{font:bold 48px ui-monospace,monospace;min-width:170px}#bar{position:fixed;top:110px;left:0;height:12px;width:80px;background:#e33;z-index:2}
canvas,video{width:160px;height:80px;background:#000}#hov{width:100px;height:40px;background:#888;line-height:40px;text-align:center}
#hov:hover{background:#3c3}.row{height:40px;border-bottom:1px solid #ddd;padding:8px 12px}#content{padding-top:130px}</style>
<div id=hud><div id=n>0</div><canvas id=cv width=160 height=80></canvas><video id=v muted autoplay playsinline></video>
<button id=b>click me</button><input id=t placeholder="type here"><div id=hov>hover</div></div><div id=bar></div><div id=content></div>
<script>
const S=window.S={vfps:0,clicks:0,keys:0,hover:0};
for(let i=0;i<300;i++){const d=document.createElement('div');d.className='row';d.textContent='Row '+i+' - scroll me';content.appendChild(d)}
b.onclick=()=>S.clicks++;t.addEventListener('keydown',()=>S.keys++);hov.addEventListener('mouseenter',()=>S.hover++);
const x=cv.getContext('2d');let f=0,vf=0;
(function r(){f++;n.textContent=f;bar.style.transform='translateX('+((f*6)%Math.max(1,innerWidth-80))+'px)';
x.fillStyle='hsl('+(f%360)+',80%,50%)';x.fillRect(0,0,160,80);x.fillStyle='#fff';x.font='bold 32px monospace';x.fillText(f,10,50);
requestAnimationFrame(r)})();
try{v.srcObject=cv.captureStream(60);v.play().catch(()=>{});if(v.requestVideoFrameCallback){const cb=()=>{vf++;v.requestVideoFrameCallback(cb)};v.requestVideoFrameCallback(cb)}}catch(e){}
setInterval(()=>{S.vfps=vf;vf=0},1000);
</script>"#;

    /// What the helper reports every second.
    const STATS_JS: &str = "JSON.stringify((()=>{const B=window.__b30||{};const r=id=>{const e=document.getElementById(id);\
if(!e)return null;const b=e.getBoundingClientRect();return[b.left+b.width/2,b.top+b.height/2]};\
const v=document.querySelector('video');\
return{fps:B.fps,tick:B.tick,frames:B.frames,vis:document.visibilityState,focus:document.hasFocus(),inner:[innerWidth,innerHeight],\
dpr:devicePixelRatio,scroll_y:scrollY,video:v?{paused:v.paused,time:v.currentTime}:null,\
page:window.S?{vfps:S.vfps,clicks:S.clicks,keys:S.keys,hover:S.hover,typed:(document.getElementById('t')||{}).value,\
at:{button:r('b'),input:r('t'),hover:r('hov'),video:r('v'),canvas:r('cv')}}:null}})())";

    thread_local! {
        static OUT: RefCell<Option<UnixStream>> = const { RefCell::new(None) };
    }

    fn send(v: &Value) {
        OUT.with(|o| {
            if let Some(s) = o.borrow_mut().as_mut() {
                let mut line = v.to_string();
                line.push('\n');
                let _ = s.write_all(line.as_bytes());
            }
        });
    }

    /// Reads newline-delimited JSON on a thread; `None` is EOF.
    fn reader(stream: UnixStream) -> mpsc::Receiver<Option<Value>> {
        let (tx, rx) = mpsc::channel();
        std::thread::spawn(move || {
            for line in BufReader::new(stream).lines() {
                let Ok(line) = line else { break };
                if let Ok(v) = serde_json::from_str::<Value>(&line)
                    && tx.send(Some(v)).is_err()
                {
                    return;
                }
            }
            let _ = tx.send(None);
        });
        rx
    }

    fn ns(s: &str) -> Retained<NSString> {
        NSString::from_str(s)
    }

    fn uptime() -> f64 {
        NSProcessInfo::processInfo().systemUptime()
    }

    /// One turn of the event loop (at most `max`), in its own autorelease pool.
    fn pump_once(app: &NSApplication, max: Duration) {
        autoreleasepool(|_| {
            let until = NSDate::dateWithTimeIntervalSinceNow(max.as_secs_f64());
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

    fn rect_json(r: NSRect) -> Value {
        json!([r.origin.x, r.origin.y, r.size.width, r.size.height])
    }

    fn screens_json(mtm: MainThreadMarker) -> Value {
        let screens = NSScreen::screens(mtm);
        let mut out = Vec::new();
        for i in 0..screens.count() {
            let s = screens.objectAtIndex(i);
            out.push(json!({ "index": i, "frame": rect_json(s.frame()), "scale": s.backingScaleFactor() }));
        }
        Value::Array(out)
    }

    fn screen_index(mtm: MainThreadMarker, w: &NSWindow) -> Option<usize> {
        let cur = w.screen()?;
        let screens = NSScreen::screens(mtm);
        (0..screens.count()).find(|&i| {
            let s = screens.objectAtIndex(i);
            Retained::as_ptr(&s) == Retained::as_ptr(&cur)
        })
    }

    /// Cocoa global points (origin bottom left of the main screen) to Quartz global (origin top left).
    fn to_quartz(mtm: MainThreadMarker, p: NSPoint) -> CGPoint {
        let h = NSScreen::screens(mtm)
            .firstObject()
            .map_or(0.0, |s| s.frame().size.height);
        CGPoint::new(p.x, h - p.y)
    }

    // ---------------------------------------------------------------- private calls through the runtime

    fn responds(obj: &AnyObject, name: &CStr) -> bool {
        let sel = Sel::register(name);
        unsafe { msg_send![obj, respondsToSelector: sel] }
    }

    /// A private `-set...:(BOOL)`, only if the object answers it (SP7b's recipe).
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

    /// The implementation of a private method, called through a typed function pointer so objc2's debug type check
    /// (which needs the exact private type encoding) is not involved.
    fn class_imp(cls: &AnyClass, name: &CStr) -> Option<Imp> {
        cls.class_method(Sel::register(name))
            .map(objc2::runtime::Method::implementation)
    }

    fn inst_imp(obj: &AnyObject, name: &CStr) -> Option<Imp> {
        obj.class()
            .instance_method(Sel::register(name))
            .map(objc2::runtime::Method::implementation)
    }

    type GetU32 = unsafe extern "C-unwind" fn(*const AnyObject, Sel) -> u32;
    type SetU32 = unsafe extern "C-unwind" fn(*const AnyObject, Sel, u32);
    type CtxCgs =
        unsafe extern "C-unwind" fn(*const AnyClass, Sel, u32, *const AnyObject) -> *mut AnyObject;
    type CtxRemote =
        unsafe extern "C-unwind" fn(*const AnyClass, Sel, *const AnyObject) -> *mut AnyObject;

    fn get_u32(obj: &AnyObject, name: &CStr) -> Option<u32> {
        let imp = inst_imp(obj, name)?;
        let f = unsafe { std::mem::transmute::<Imp, GetU32>(imp) };
        Some(unsafe { f(obj, Sel::register(name)) })
    }

    fn set_u32(obj: &AnyObject, name: &CStr, v: u32) -> bool {
        let Some(imp) = inst_imp(obj, name) else {
            return false;
        };
        let f = unsafe { std::mem::transmute::<Imp, SetU32>(imp) };
        unsafe { f(obj, Sel::register(name), v) };
        true
    }

    /// `CGSMainConnectionID()` (SkyLight, re-exported by CoreGraphics), found with dlsym, never linked by name.
    fn cgs_main_connection() -> Option<u32> {
        let sym = unsafe { libc::dlsym(libc::RTLD_DEFAULT, c"CGSMainConnectionID".as_ptr()) };
        if sym.is_null() {
            return None;
        }
        let f =
            unsafe { std::mem::transmute::<*mut libc::c_void, unsafe extern "C" fn() -> u32>(sym) };
        Some(unsafe { f() })
    }

    /// `+[CAContext contextWithCGSConnection:options:]` or `+[CAContext remoteContextWithOptions:]`.
    fn make_context(mode: &str) -> Result<Retained<AnyObject>, String> {
        let cls = AnyClass::get(c"CAContext").ok_or("no CAContext class")?;
        let opts = NSDictionary::<AnyObject, AnyObject>::new();
        let opts_ptr = Retained::as_ptr(&opts).cast::<AnyObject>();
        let raw = if mode == "remote" {
            let name = c"remoteContextWithOptions:";
            let imp = class_imp(cls, name).ok_or("no remoteContextWithOptions:")?;
            let f = unsafe { std::mem::transmute::<Imp, CtxRemote>(imp) };
            unsafe { f(cls, Sel::register(name), opts_ptr) }
        } else {
            let name = c"contextWithCGSConnection:options:";
            let imp = class_imp(cls, name).ok_or("no contextWithCGSConnection:options:")?;
            let cid = cgs_main_connection().ok_or("no CGSMainConnectionID")?;
            let f = unsafe { std::mem::transmute::<Imp, CtxCgs>(imp) };
            unsafe { f(cls, Sel::register(name), cid, opts_ptr) }
        };
        unsafe { Retained::retain(raw) }.ok_or_else(|| "CAContext returned nil".to_owned())
    }

    fn layer_of(view: &NSView) -> Option<Retained<AnyObject>> {
        unsafe { msg_send![view, layer] }
    }

    fn class_name(obj: &AnyObject) -> String {
        obj.class().name().to_string_lossy().into_owned()
    }

    fn sublayers(layer: &AnyObject) -> Vec<Retained<AnyObject>> {
        let subs: Option<Retained<NSArray<AnyObject>>> = unsafe { msg_send![layer, sublayers] };
        let Some(subs) = subs else {
            return Vec::new();
        };
        (0..subs.count()).map(|i| subs.objectAtIndex(i)).collect()
    }

    /// The layer tree under `layer` (class names; context ids of layer hosts), so the result shows what WebKit built.
    fn layer_tree(layer: &AnyObject, depth: usize, out: &mut Vec<Value>) {
        if out.len() >= 60 {
            return;
        }
        let class = class_name(layer);
        let ctx = if class.contains("LayerHost") {
            get_u32(layer, c"contextId")
        } else {
            None
        };
        let frame: NSRect = unsafe { msg_send![layer, frame] };
        out.push(
            json!({ "depth": depth, "class": class, "context_id": ctx, "frame": rect_json(frame) }),
        );
        if depth < 8 {
            for s in sublayers(layer) {
                layer_tree(&s, depth + 1, out);
            }
        }
    }

    /// Every `CALayerHost` under `layer`, depth first.
    fn find_layer_hosts(layer: &AnyObject, out: &mut Vec<Retained<AnyObject>>) {
        for s in sublayers(layer) {
            if class_name(&s).contains("LayerHost") {
                out.push(s.clone());
            }
            find_layer_hosts(&s, out);
        }
    }

    fn area(layer: &AnyObject) -> f64 {
        let b: NSRect = unsafe { msg_send![layer, bounds] };
        b.size.width * b.size.height
    }

    /// `CATransform3D` (m11 … m44), read and written through typed function pointers (no objc2 encoding check).
    #[repr(C)]
    #[derive(Clone, Copy)]
    struct T3d([f64; 16]);

    const IDENTITY: T3d = T3d([
        1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0,
    ]);

    type GetT3d = unsafe extern "C-unwind" fn(*const AnyObject, Sel) -> T3d;
    type SetT3d = unsafe extern "C-unwind" fn(*const AnyObject, Sel, T3d);

    fn get_transform(l: &AnyObject) -> Option<T3d> {
        let imp = inst_imp(l, c"transform")?;
        let f = unsafe { std::mem::transmute::<Imp, GetT3d>(imp) };
        Some(unsafe { f(l, Sel::register(c"transform")) })
    }

    fn set_transform(l: &AnyObject, t: T3d) -> bool {
        let Some(imp) = inst_imp(l, c"setTransform:") else {
            return false;
        };
        let f = unsafe { std::mem::transmute::<Imp, SetT3d>(imp) };
        unsafe { f(l, Sel::register(c"setTransform:"), t) };
        true
    }

    /// One layer's geometry as Core Animation holds it.
    fn geom(l: &AnyObject) -> Value {
        let pos: NSPoint = unsafe { msg_send![l, position] };
        let anchor: NSPoint = unsafe { msg_send![l, anchorPoint] };
        let bounds: NSRect = unsafe { msg_send![l, bounds] };
        let frame: NSRect = unsafe { msg_send![l, frame] };
        let flipped: bool = unsafe { msg_send![l, isGeometryFlipped] };
        let scale: f64 = unsafe { msg_send![l, contentsScale] };
        let t = get_transform(l).map(|t| t.0);
        let class = class_name(l);
        let ctx = if class.contains("LayerHost") {
            get_u32(l, c"contextId")
        } else {
            None
        };
        json!({
            "class": class,
            "context_id": ctx,
            "position": [pos.x, pos.y],
            "anchor": [anchor.x, anchor.y],
            "bounds": rect_json(bounds),
            "frame": rect_json(frame),
            "flipped": flipped,
            "contents_scale": scale,
            "transform_identity": t.map(|t| t == IDENTITY.0),
            "transform": t.map(|t| t.to_vec()),
        })
    }

    /// The layer, then its parents up to the window's root.
    fn geom_chain(l: &AnyObject) -> Vec<Value> {
        let mut out = vec![geom(l)];
        let mut cur: Option<Retained<AnyObject>> = unsafe { msg_send![l, superlayer] };
        while let Some(p) = cur {
            if out.len() >= 12 {
                break;
            }
            out.push(geom(&p));
            cur = unsafe { msg_send![&*p, superlayer] };
        }
        out
    }

    fn no_animation(f: impl FnOnce()) {
        let Some(t) = AnyClass::get(c"CATransaction") else {
            f();
            return;
        };
        let _: () = unsafe { msg_send![t, begin] };
        let _: () = unsafe { msg_send![t, setDisableActions: true] };
        f();
        let _: () = unsafe { msg_send![t, commit] };
    }

    pub fn run() {
        let mut args = std::env::args().skip(1);
        if args.next().as_deref() == Some("--helper") {
            let fd = args.next().and_then(|s| s.parse::<i32>().ok());
            match fd {
                Some(fd) => helper::run(fd),
                None => eprintln!("B3-0 helper: no fd"),
            }
        } else {
            host::run();
        }
    }

    // ---------------------------------------------------------------- the helper: the page and its exported layer

    mod helper {
        use super::*;

        define_class!(
            /// SP7b's agent window: says it is key so keys reach the web view, never constrained to a screen.
            #[unsafe(super(NSWindow, NSResponder, NSObject))]
            #[thread_kind = MainThreadOnly]
            #[name = "B30AgentWindow"]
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

        type JsOut = Rc<RefCell<Option<String>>>;

        fn eval_async(view: &WKWebView, js: &str, out: JsOut) {
            let block = RcBlock::new(move |res: *mut AnyObject, err: *mut NSError| {
                let v = if let Some(err) = unsafe { err.as_ref() } {
                    json!({ "js_error": err.localizedDescription().to_string() }).to_string()
                } else if let Some(obj) = unsafe { res.as_ref() } {
                    obj.downcast_ref::<NSString>()
                        .map_or_else(|| "null".to_owned(), ToString::to_string)
                } else {
                    "null".to_owned()
                };
                *out.borrow_mut() = Some(v);
            });
            unsafe { view.evaluateJavaScript_completionHandler(&ns(js), Some(&block)) };
        }

        fn eval_wait(app: &NSApplication, view: &WKWebView, js: &str) -> Option<String> {
            let out: JsOut = Rc::default();
            eval_async(view, js, out.clone());
            let end = Instant::now() + Duration::from_secs(5);
            while out.borrow().is_none() && Instant::now() < end {
                pump_once(app, Duration::from_millis(5));
            }
            out.borrow_mut().take()
        }

        struct Page {
            window: Retained<NSWindow>,
            holder: Retained<NSView>,
            view: Retained<WKWebView>,
        }

        fn place(p: &Page, r: NSRect) {
            p.window.setFrame_display(r, true);
            let local = NSRect::new(NSPoint::new(0.0, 0.0), r.size);
            p.holder.setFrame(local);
            p.view.setFrame(local);
        }

        fn build(mtm: MainThreadMarker, r: NSRect, sharing: NSWindowSharingType) -> (Page, Value) {
            let cfg = unsafe { WKWebViewConfiguration::new(mtm) };
            let prefs = unsafe { cfg.preferences() };
            unsafe { prefs.setInactiveSchedulingPolicy(WKInactiveSchedulingPolicy::None) };
            let ucc = unsafe { WKUserContentController::new(mtm) };
            let script = unsafe {
                WKUserScript::initWithSource_injectionTime_forMainFrameOnly(
                    WKUserScript::alloc(mtm),
                    &ns(COUNTERS),
                    WKUserScriptInjectionTime::AtDocumentStart,
                    true,
                )
            };
            unsafe { ucc.addUserScript(&script) };
            unsafe { cfg.setUserContentController(&ucc) };

            let w: Retained<AgentWindow> = unsafe {
                msg_send![AgentWindow::alloc(mtm), initWithContentRect: r,
                    styleMask: NSWindowStyleMask::Borderless,
                    backing: NSBackingStoreType::Buffered, defer: false]
            };
            let window: Retained<NSWindow> = Retained::into_super(w);
            unsafe { window.setReleasedWhenClosed(false) };
            let local = NSRect::new(NSPoint::new(0.0, 0.0), r.size);
            let holder = NSView::initWithFrame(NSView::alloc(mtm), local);
            holder.setWantsLayer(true);
            let view = unsafe {
                WKWebView::initWithFrame_configuration(WKWebView::alloc(mtm), local, &cfg)
            };
            holder.addSubview(&view);
            window.setContentView(Some(&holder));
            let occ = set_spi(&view, c"_setWindowOcclusionDetectionEnabled:", false);
            // SP7b r3's invisible window: alpha 0, ignores mouse, no shadow, level below normal, every Space.
            window.setAlphaValue(0.0);
            window.setIgnoresMouseEvents(true);
            window.setHasShadow(false);
            window.setOpaque(false);
            window.setLevel(-1);
            window.setCollectionBehavior(
                NSWindowCollectionBehavior::CanJoinAllSpaces
                    | NSWindowCollectionBehavior::Stationary
                    | NSWindowCollectionBehavior::IgnoresCycle,
            );
            window.setSharingType(sharing);
            window.orderFrontRegardless();
            window.makeFirstResponder(Some(&view));
            let v: &AnyObject = &view;
            let spi = json!({
                "occlusion_off": occ,
                "simulate_mouse_move": responds(v, c"_simulateMouseMove:"),
                "ca_context_class": AnyClass::get(c"CAContext").is_some(),
                "ca_layer_host_class": AnyClass::get(c"CALayerHost").is_some(),
                "cgs_main_connection": cgs_main_connection().is_some(),
            });
            (
                Page {
                    window,
                    holder,
                    view,
                },
                spi,
            )
        }

        fn load(app: &NSApplication, p: &Page) -> Value {
            let url = std::env::var("B30_URL").ok().filter(|u| !u.is_empty());
            match &url {
                Some(u) => {
                    let Some(nsurl) = NSURL::URLWithString(&ns(u)) else {
                        return json!({ "error": "bad B30_URL" });
                    };
                    let req = NSURLRequest::requestWithURL(&nsurl);
                    unsafe { p.view.loadRequest(&req) };
                }
                None => {
                    unsafe { p.view.loadHTMLString_baseURL(&ns(PAGE), None) };
                }
            }
            let start = Instant::now();
            let mut state = None;
            while start.elapsed() < Duration::from_secs(20) {
                state = eval_wait(app, &p.view, "document.readyState");
                if state.as_deref() == Some("complete") {
                    break;
                }
                pump_once(app, Duration::from_millis(50));
            }
            json!({ "url": url.unwrap_or_else(|| "built-in".into()), "ready": state, "ms": start.elapsed().as_millis() })
        }

        /// The exported context (kept alive for the whole run) and the layer it shows.
        struct Export {
            context: Option<Retained<AnyObject>>,
            layer: Option<Retained<AnyObject>>,
            id: Option<u32>,
            info: Value,
        }

        /// The layer our own context exports for `B30_LAYER` (not used for `webcontent`).
        fn target_layer(p: &Page, which: &str) -> Option<Retained<AnyObject>> {
            match which {
                "content" => layer_of(&p.holder),
                "webroot" => {
                    let l = layer_of(&p.view)?;
                    sublayers(&l)
                        .into_iter()
                        .max_by(|a, b| area(a).total_cmp(&area(b)))
                }
                _ => layer_of(&p.view),
            }
        }

        /// WebKit's `CALayerHost`s in the web view, and the one `B30_PICK` chooses.
        fn pick_layer_host(p: &Page) -> (Option<Retained<AnyObject>>, Value) {
            let mut hosts = Vec::new();
            if let Some(l) = layer_of(&p.view) {
                find_layer_hosts(&l, &mut hosts);
            }
            let pick = std::env::var("B30_PICK").unwrap_or_else(|_| "largest".into());
            let index = match pick.as_str() {
                "first" => (!hosts.is_empty()).then_some(0),
                "last" => hosts.len().checked_sub(1),
                "largest" => (0..hosts.len()).max_by(|&a, &b| {
                    let (a, b) = (hosts.get(a), hosts.get(b));
                    a.map_or(0.0, |l| area(l))
                        .total_cmp(&b.map_or(0.0, |l| area(l)))
                }),
                n => n.parse::<usize>().ok().filter(|&i| i < hosts.len()),
            };
            let all: Vec<Value> = hosts.iter().map(|h| geom(h)).collect();
            let chosen = index.and_then(|i| hosts.get(i).cloned());
            (
                chosen,
                json!({ "pick": pick, "index": index, "layer_hosts": all }),
            )
        }

        /// The exported layer's geometry, plus its rectangle in the web view's layer (what the web view shows).
        fn export_geom(p: &Page, layer: &AnyObject) -> Value {
            let mut g = geom(layer);
            if let Some(vl) = layer_of(&p.view) {
                let b: NSRect = unsafe { msg_send![layer, bounds] };
                let iv: NSRect = unsafe { msg_send![&*vl, convertRect: b, fromLayer: layer] };
                let vf: bool = unsafe { msg_send![&*vl, isGeometryFlipped] };
                let vb: NSRect = unsafe { msg_send![&*vl, bounds] };
                g["in_view"] = rect_json(iv);
                g["view_flipped"] = json!(vf);
                g["view_bounds"] = rect_json(vb);
            }
            g
        }

        fn export(p: &Page, mode: &str, which: &str) -> Export {
            if which == "webcontent" {
                let (host, info) = pick_layer_host(p);
                let id = host.as_ref().and_then(|h| get_u32(h, c"contextId"));
                return Export {
                    context: None,
                    layer: host,
                    id,
                    info: json!({ "layer": which, "found_layer_host": id.is_some(), "hosts": info }),
                };
            }
            let Some(layer) = target_layer(p, which) else {
                return Export {
                    context: None,
                    layer: None,
                    id: None,
                    info: json!({ "layer": which, "error": "no layer to export" }),
                };
            };
            match make_context(mode) {
                Ok(ctx) => {
                    let _: () = unsafe { msg_send![&*ctx, setLayer: &*layer] };
                    let id = get_u32(&ctx, c"contextId");
                    Export {
                        context: Some(ctx),
                        info: json!({ "context": mode, "layer": which, "layer_class": class_name(&layer) }),
                        layer: Some(layer),
                        id,
                    }
                }
                Err(e) => Export {
                    context: None,
                    layer: None,
                    id: None,
                    info: json!({ "context": mode, "layer": which, "error": e }),
                },
            }
        }

        /// `B30_REEXPORT`: gives our context its layer again when the web view's changed (or always, on `force`).
        fn reexport(p: &Page, exp: &mut Export, which: &str, force: bool) -> Option<Value> {
            let ctx = exp.context.clone()?;
            let want = target_layer(p, which)?;
            let has: Option<Retained<AnyObject>> = unsafe { msg_send![&*ctx, layer] };
            let same = has
                .as_ref()
                .is_some_and(|h| Retained::as_ptr(h) == Retained::as_ptr(&want));
            if same && !force {
                return None;
            }
            no_animation(|| {
                if force {
                    let none: Option<&AnyObject> = None;
                    let _: () = unsafe { msg_send![&*ctx, setLayer: none] };
                }
                let _: () = unsafe { msg_send![&*ctx, setLayer: &*want] };
            });
            let v = json!({
                "t": "reexport",
                "reason": if same { "forced" } else { "layer_changed" },
                "had_layer": has.is_some(),
                "layer_class": class_name(&want),
                "context_id": get_u32(&ctx, c"contextId"),
            });
            exp.layer = Some(want);
            Some(v)
        }

        fn mods(v: &Value) -> NSEventModifierFlags {
            NSEventModifierFlags::from_bits_retain(
                v["mods"]
                    .as_u64()
                    .and_then(|m| usize::try_from(m).ok())
                    .unwrap_or(0),
            )
        }

        fn inject_mouse(p: &Page, m: &Value) {
            let h = p.view.frame().size.height;
            let (x, y) = (
                m["x"].as_f64().unwrap_or(0.0),
                m["y"].as_f64().unwrap_or(0.0),
            );
            let ty = match m["kind"].as_str().unwrap_or("") {
                "down" => NSEventType::LeftMouseDown,
                "up" => NSEventType::LeftMouseUp,
                "drag" => NSEventType::LeftMouseDragged,
                "move" => NSEventType::MouseMoved,
                "rdown" => NSEventType::RightMouseDown,
                "rup" => NSEventType::RightMouseUp,
                _ => return,
            };
            let clicks = m["clicks"]
                .as_i64()
                .and_then(|c| isize::try_from(c).ok())
                .unwrap_or(0);
            let pressure =
                if ty == NSEventType::LeftMouseDown || ty == NSEventType::LeftMouseDragged {
                    1.0
                } else {
                    0.0
                };
            let Some(ev) = NSEvent::mouseEventWithType_location_modifierFlags_timestamp_windowNumber_context_eventNumber_clickCount_pressure(
                ty,
                NSPoint::new(x, h - y),
                mods(m),
                uptime(),
                p.window.windowNumber(),
                None,
                0,
                clicks,
                pressure,
            ) else {
                return;
            };
            let v = &p.view;
            match ty {
                NSEventType::LeftMouseDown => v.mouseDown(&ev),
                NSEventType::LeftMouseUp => v.mouseUp(&ev),
                NSEventType::LeftMouseDragged => v.mouseDragged(&ev),
                NSEventType::RightMouseDown => v.rightMouseDown(&ev),
                NSEventType::RightMouseUp => v.rightMouseUp(&ev),
                _ => {
                    let o: &AnyObject = v;
                    if responds(o, c"_simulateMouseMove:") {
                        let _: () = unsafe { msg_send![o, _simulateMouseMove: &*ev] };
                    } else {
                        v.mouseMoved(&ev);
                    }
                }
            }
        }

        /// The host's wheel `CGEvent` (phases, momentum, pixel deltas intact), moved onto the helper window.
        fn inject_wheel(mtm: MainThreadMarker, p: &Page, m: &Value) -> Value {
            let bytes: Vec<u8> = m["cg"]
                .as_array()
                .map(|a| {
                    a.iter()
                        .filter_map(|b| b.as_u64().and_then(|b| u8::try_from(b).ok()))
                        .collect()
                })
                .unwrap_or_default();
            let data = CFData::from_buffer(&bytes);
            let Some(cg) = CGEvent::from_data(None, Some(&data)) else {
                return json!("CGEventCreateFromData failed");
            };
            let h = p.view.frame().size.height;
            let (x, y) = (
                m["x"].as_f64().unwrap_or(0.0),
                m["y"].as_f64().unwrap_or(0.0),
            );
            let screen = p.window.convertPointToScreen(NSPoint::new(x, h - y));
            CGEvent::set_location(Some(&cg), to_quartz(mtm, screen));
            let wnum = i64::try_from(p.window.windowNumber()).unwrap_or(0);
            CGEvent::set_integer_value_field(
                Some(&cg),
                CGEventField::MouseEventWindowUnderMousePointer,
                wnum,
            );
            CGEvent::set_integer_value_field(
                Some(&cg),
                CGEventField::MouseEventWindowUnderMousePointerThatCanHandleThisEvent,
                wnum,
            );
            let Some(ev) = NSEvent::eventWithCGEvent(&cg) else {
                return json!("eventWithCGEvent failed");
            };
            let in_window = ev.locationInWindow();
            let has_window = ev.window(mtm).is_some();
            p.view.scrollWheel(&ev);
            json!({ "event_has_window": has_window, "location_in_window": [in_window.x, in_window.y], "dy": ev.scrollingDeltaY() })
        }

        fn inject_key(p: &Page, m: &Value) {
            let ty = if m["kind"] == "up" {
                NSEventType::KeyUp
            } else {
                NSEventType::KeyDown
            };
            let chars = ns(m["chars"].as_str().unwrap_or(""));
            let ign = ns(m["chars_ign"].as_str().unwrap_or(""));
            let code = m["code"]
                .as_u64()
                .and_then(|c| u16::try_from(c).ok())
                .unwrap_or(0);
            let Some(ev) = NSEvent::keyEventWithType_location_modifierFlags_timestamp_windowNumber_context_characters_charactersIgnoringModifiers_isARepeat_keyCode(
                ty,
                NSPoint::new(0.0, 0.0),
                mods(m),
                uptime(),
                p.window.windowNumber(),
                None,
                &chars,
                &ign,
                m["repeat"].as_bool().unwrap_or(false),
                code,
            ) else {
                return;
            };
            if ty == NSEventType::KeyUp {
                p.view.keyUp(&ev);
            } else {
                p.view.keyDown(&ev);
            }
        }

        fn rect_from(m: &Value) -> Option<NSRect> {
            Some(NSRect::new(
                NSPoint::new(m["x"].as_f64()?, m["y"].as_f64()?),
                NSSize::new(m["w"].as_f64()?.max(50.0), m["h"].as_f64()?.max(50.0)),
            ))
        }

        pub fn run(fd: i32) {
            let Some(mtm) = MainThreadMarker::new() else {
                return;
            };
            let stream = unsafe { UnixStream::from_raw_fd(fd) };
            let Ok(write) = stream.try_clone() else {
                eprintln!("B3-0 helper: socket clone failed");
                return;
            };
            OUT.with(|o| *o.borrow_mut() = Some(write));
            let rx = reader(stream);
            let app = NSApplication::sharedApplication(mtm);
            app.setActivationPolicy(NSApplicationActivationPolicy::Accessory);
            app.finishLaunching();

            // The first `place` says where the host's view is.
            let mut first = None;
            let start = Instant::now();
            while first.is_none() && start.elapsed() < Duration::from_secs(10) {
                match rx.recv_timeout(Duration::from_millis(50)) {
                    Ok(Some(m)) if m["t"] == "place" => first = Some(m),
                    Ok(None) => return,
                    _ => {}
                }
            }
            let first = first.unwrap_or_else(|| json!({}));
            let r = rect_from(&first).unwrap_or(NSRect::new(
                NSPoint::new(200.0, 200.0),
                NSSize::new(900.0, 700.0),
            ));
            let sharing = if std::env::var("B30_SHARING").as_deref() == Ok("readonly") {
                NSWindowSharingType::ReadOnly
            } else {
                NSWindowSharingType::None
            };
            let (p, spi) = build(mtm, r, sharing);
            let loaded = load(&app, &p);
            // Let WebKit build its layer tree before exporting it.
            let settle = Instant::now();
            while settle.elapsed() < Duration::from_millis(800) {
                pump_once(&app, Duration::from_millis(10));
            }
            let mode = std::env::var("B30_CONTEXT").unwrap_or_else(|_| "cgs".into());
            let which = std::env::var("B30_LAYER").unwrap_or_else(|_| "view".into());
            let reexport_mode = std::env::var("B30_REEXPORT").unwrap_or_else(|_| "change".into());
            let mut exp = export(&p, &mode, &which);
            let mut tree = Vec::new();
            if let Some(l) = layer_of(&p.holder) {
                layer_tree(&l, 0, &mut tree);
            }
            let chain = exp.layer.as_ref().map(|l| geom_chain(l));
            let eg = exp.layer.as_ref().map(|l| export_geom(&p, l));
            send(&json!({
                "t": "hello",
                "pid": std::process::id(),
                "context_id": exp.id,
                "export": exp.info,
                "reexport": reexport_mode,
                "export_geom": eg,
                "hosted_layer_chain": chain,
                "spi": spi,
                "loaded": loaded,
                "window_number": p.window.windowNumber(),
                "layer_tree": tree,
            }));

            let stats_out: JsOut = Rc::default();
            let mut stats_inflight = false;
            let mut last_stats = Instant::now();
            let poll_out: JsOut = Rc::default();
            let mut poll_inflight = false;
            // (seq, w, h, started)
            let mut pending: Option<(u64, f64, f64, Instant)> = None;
            loop {
                pump_once(&app, Duration::from_millis(4));
                loop {
                    match rx.try_recv() {
                        Ok(Some(m)) => match m["t"].as_str().unwrap_or("") {
                            "place" => {
                                if let Some(r) = rect_from(&m) {
                                    place(&p, r);
                                    pending = Some((
                                        m["seq"].as_u64().unwrap_or(0),
                                        r.size.width,
                                        r.size.height,
                                        Instant::now(),
                                    ));
                                }
                            }
                            "mouse" => inject_mouse(&p, &m),
                            "wheel" => {
                                let r = inject_wheel(mtm, &p, &m);
                                if m["report"] == true {
                                    send(&json!({ "t": "wheel_report", "result": r }));
                                }
                            }
                            "key" => inject_key(&p, &m),
                            "quit" => std::process::exit(0),
                            _ => {}
                        },
                        Ok(None) => std::process::exit(0),
                        Err(mpsc::TryRecvError::Empty) => break,
                        Err(mpsc::TryRecvError::Disconnected) => std::process::exit(0),
                    }
                }
                if reexport_mode != "off"
                    && let Some(v) = reexport(&p, &mut exp, &which, false)
                {
                    send(&v);
                }
                // Resize follow: done when the page's viewport is the new size.
                if let Some((seq, w, h, started)) = pending {
                    if let Some(s) = poll_out.borrow_mut().take() {
                        poll_inflight = false;
                        let v: Value = serde_json::from_str(&s).unwrap_or(Value::Null);
                        let (iw, ih) = (v[0].as_f64().unwrap_or(0.0), v[1].as_f64().unwrap_or(0.0));
                        if (iw - w).abs() < 1.0 && (ih - h).abs() < 1.0 {
                            send(
                                &json!({ "t": "placed", "seq": seq, "helper_ms": started.elapsed().as_secs_f64() * 1000.0, "inner": [iw, ih] }),
                            );
                            pending = None;
                            if reexport_mode == "place"
                                && let Some(v) = reexport(&p, &mut exp, &which, true)
                            {
                                send(&v);
                            }
                        } else if started.elapsed() > Duration::from_secs(3) {
                            send(
                                &json!({ "t": "placed", "seq": seq, "timeout": true, "inner": [iw, ih] }),
                            );
                            pending = None;
                        }
                    }
                    if pending.is_some() && !poll_inflight {
                        poll_inflight = true;
                        eval_async(
                            &p.view,
                            "JSON.stringify([innerWidth,innerHeight])",
                            poll_out.clone(),
                        );
                    }
                }
                if let Some(s) = stats_out.borrow_mut().take() {
                    stats_inflight = false;
                    let page: Value = serde_json::from_str(&s).unwrap_or(Value::String(s));
                    let screen = p.window.screen().map(|s| rect_json(s.frame()));
                    // WebKit may replace its layer host (a new context id): follow it.
                    if which == "webcontent" {
                        let (host, _) = pick_layer_host(&p);
                        let id = host.as_ref().and_then(|h| get_u32(h, c"contextId"));
                        if id.is_some() && id != exp.id {
                            exp.id = id;
                            send(&json!({ "t": "context", "context_id": id }));
                        }
                        if host.is_some() {
                            exp.layer = host;
                        }
                    }
                    let eg = exp.layer.as_ref().map(|l| export_geom(&p, l));
                    send(&json!({
                        "t": "stats",
                        "page": page,
                        "export_geom": eg,
                        "helper_scale": p.window.backingScaleFactor(),
                        "helper_screen": screen,
                        "helper_frame": rect_json(p.window.frame()),
                        "helper_occlusion_visible": p.window.occlusionState().bits() & 2 != 0,
                    }));
                }
                if !stats_inflight && last_stats.elapsed() >= Duration::from_secs(1) {
                    last_stats = Instant::now();
                    stats_inflight = true;
                    eval_async(&p.view, STATS_JS, stats_out.clone());
                }
            }
        }
    }

    // ---------------------------------------------------------------- the host: a window that shows the remote layer

    mod host {
        use super::*;

        define_class!(
            /// The host's content view: holds the `CALayerHost` and forwards input to the helper.
            #[unsafe(super(NSView, NSResponder, NSObject))]
            #[thread_kind = MainThreadOnly]
            #[name = "B30HostView"]
            struct HostView;

            impl HostView {
                #[unsafe(method(acceptsFirstResponder))]
                fn accepts_first_responder(&self) -> bool {
                    true
                }

                #[unsafe(method(acceptsFirstMouse:))]
                fn accepts_first_mouse(&self, _e: *mut NSEvent) -> bool {
                    true
                }

                #[unsafe(method(mouseDown:))]
                fn mouse_down(&self, e: &NSEvent) {
                    forward_mouse(self, e, "down", true);
                }

                #[unsafe(method(mouseUp:))]
                fn mouse_up(&self, e: &NSEvent) {
                    forward_mouse(self, e, "up", true);
                }

                #[unsafe(method(mouseDragged:))]
                fn mouse_dragged(&self, e: &NSEvent) {
                    forward_mouse(self, e, "drag", false);
                }

                #[unsafe(method(mouseMoved:))]
                fn mouse_moved(&self, e: &NSEvent) {
                    forward_mouse(self, e, "move", false);
                }

                #[unsafe(method(rightMouseDown:))]
                fn right_mouse_down(&self, e: &NSEvent) {
                    forward_mouse(self, e, "rdown", true);
                }

                #[unsafe(method(rightMouseUp:))]
                fn right_mouse_up(&self, e: &NSEvent) {
                    forward_mouse(self, e, "rup", true);
                }

                #[unsafe(method(scrollWheel:))]
                fn scroll_wheel(&self, e: &NSEvent) {
                    let (x, y) = view_point(self, e);
                    if let Some(cg) = e.CGEvent() {
                        forward_wheel(&cg, x, y, false);
                    }
                }

                #[unsafe(method(keyDown:))]
                fn key_down(&self, e: &NSEvent) {
                    forward_key(e, "down");
                }

                #[unsafe(method(keyUp:))]
                fn key_up(&self, e: &NSEvent) {
                    forward_key(e, "up");
                }
            }
        );

        /// The event's point in CSS pixels from the view's top left.
        fn view_point(v: &NSView, e: &NSEvent) -> (f64, f64) {
            let p = v.convertPoint_fromView(e.locationInWindow(), None);
            (p.x, v.bounds().size.height - p.y)
        }

        fn forward_mouse(v: &NSView, e: &NSEvent, kind: &str, click: bool) {
            let (x, y) = view_point(v, e);
            // clickCount throws on events that are not clicks.
            let clicks = if click { e.clickCount() } else { 0 };
            send(
                &json!({ "t": "mouse", "kind": kind, "x": x, "y": y, "clicks": clicks, "mods": e.modifierFlags().bits() }),
            );
        }

        fn forward_wheel(cg: &CGEvent, x: f64, y: f64, report: bool) {
            let bytes = CGEvent::new_data(None, Some(cg))
                .map(|d| d.to_vec())
                .unwrap_or_default();
            send(&json!({ "t": "wheel", "x": x, "y": y, "cg": bytes, "report": report }));
        }

        fn forward_key(e: &NSEvent, kind: &str) {
            send(&json!({
                "t": "key",
                "kind": kind,
                "chars": e.characters().map(|s| s.to_string()),
                "chars_ign": e.charactersIgnoringModifiers().map(|s| s.to_string()),
                "code": e.keyCode(),
                "mods": e.modifierFlags().bits(),
                "repeat": e.isARepeat(),
            }));
        }

        struct Sample {
            phase: String,
            t: f64,
            v: Value,
        }

        struct Host {
            mtm: MainThreadMarker,
            app: Retained<NSApplication>,
            window: Retained<NSWindow>,
            view: Retained<HostView>,
            layer_host: Option<Retained<AnyObject>>,
            rx: mpsc::Receiver<Option<Value>>,
            start: Instant,
            phase: String,
            phase_start: f64,
            samples: Vec<Sample>,
            events: Rc<RefCell<Vec<Value>>>,
            hello: Option<Value>,
            helper_alive: bool,
            seq: u64,
            last_rect: Option<NSRect>,
            sent_at: Vec<(u64, Instant)>,
            placed: Vec<Value>,
            wheel_reports: Vec<Value>,
            out_dir: PathBuf,
            shots: serde_json::Map<String, Value>,
            /// `B30_GEOM` mode in use (see `apply_geom`).
            geom_mode: String,
            /// The helper's latest `export_geom` (the hosted layer's geometry over there).
            remote: Value,
            geom_dirty: bool,
            /// Our `CALayerHost`'s geometry after the last `apply_geom`.
            applied: Value,
            /// Pixel checks need the built-in page (not `B30_URL`).
            page_check: bool,
        }

        impl Host {
            fn now(&self) -> f64 {
                self.start.elapsed().as_secs_f64()
            }

            fn tick(&mut self) {
                pump_once(&self.app, Duration::from_millis(4));
                loop {
                    match self.rx.try_recv() {
                        Ok(Some(m)) => self.on_message(m),
                        Ok(None) | Err(mpsc::TryRecvError::Disconnected) => {
                            if self.helper_alive {
                                self.helper_alive = false;
                                let t = self.now();
                                self.events.borrow_mut().push(json!({ "t": t, "event": "helper_exited", "phase": self.phase }));
                            }
                            break;
                        }
                        Err(mpsc::TryRecvError::Empty) => break,
                    }
                }
                self.follow();
            }

            fn on_message(&mut self, m: Value) {
                match m["t"].as_str().unwrap_or("") {
                    "hello" => {
                        self.remote = m["export_geom"].clone();
                        self.geom_dirty = true;
                        self.hello = Some(m);
                    }
                    "context" => {
                        let id = m["context_id"].as_u64().and_then(|c| u32::try_from(c).ok());
                        let set = match (&self.layer_host, id) {
                            (Some(lh), Some(id)) => set_u32(lh, c"setContextId:", id),
                            _ => false,
                        };
                        let t = self.now();
                        self.events.borrow_mut().push(json!({ "t": t, "event": "context_changed", "context_id": id, "set": set, "phase": self.phase }));
                    }
                    "reexport" => {
                        let t = self.now();
                        let mut m = m;
                        m["t"] = json!(t);
                        m["event"] = json!("reexport");
                        m["phase"] = json!(self.phase);
                        self.events.borrow_mut().push(m);
                    }
                    "stats" => {
                        if m["export_geom"].is_object() && m["export_geom"] != self.remote {
                            self.remote = m["export_geom"].clone();
                            self.geom_dirty = true;
                        }
                        let t = self.now();
                        self.samples.push(Sample {
                            phase: self.phase.clone(),
                            t,
                            v: m,
                        });
                    }
                    "placed" => {
                        let seq = m["seq"].as_u64().unwrap_or(0);
                        let rtt = self
                            .sent_at
                            .iter()
                            .find(|(s, _)| *s == seq)
                            .map(|(_, at)| at.elapsed().as_secs_f64() * 1000.0);
                        let mut m = m;
                        m["host_rtt_ms"] = json!(rtt);
                        m["phase"] = json!(self.phase);
                        self.placed.push(m);
                    }
                    "wheel_report" => self.wheel_reports.push(m),
                    _ => {}
                }
            }

            /// Keeps the helper's window and the layer host at the view's rectangle (resize, move, full screen).
            fn follow(&mut self) {
                let r = self.window.convertRectToScreen(self.view.frame());
                if self.last_rect != Some(r) {
                    self.last_rect = Some(r);
                    self.seq += 1;
                    self.sent_at.push((self.seq, Instant::now()));
                    send(
                        &json!({ "t": "place", "seq": self.seq, "x": r.origin.x, "y": r.origin.y, "w": r.size.width, "h": r.size.height }),
                    );
                    self.geom_dirty = true;
                }
                if self.geom_dirty {
                    self.geom_dirty = false;
                    self.apply_geom();
                }
            }

            /// Places our `CALayerHost` in the view by `self.geom_mode`. The host view's layer is not flipped (y up);
            /// `remote` is the hosted layer's geometry in the helper.
            /// - `frame`: frame = view bounds (round 1).
            /// - `flip`: the same, geometry flipped.
            /// - `origin`: anchor and position at the origin, bounds = view bounds.
            /// - `top`: shows the hosted layer's top `h` points (bounds origin moved to its frame's top).
            /// - `top_flip`: flipped, bounds origin at the hosted layer's frame origin.
            /// - `copy`: the hosted layer's anchor, transform and flip, at the view's bounds.
            /// - `same`: where the hosted layer sits in the web view (`in_view`), y turned over when the web view's
            ///   layer is flipped and ours is not; `same_raw` without that.
            fn apply_geom(&mut self) {
                let Some(lh) = self.layer_host.clone() else {
                    return;
                };
                let b = self.view.bounds();
                let (w, h) = (b.size.width, b.size.height);
                let r = self.remote.clone();
                let rect = |v: &Value| -> Option<NSRect> {
                    Some(NSRect::new(
                        NSPoint::new(v[0].as_f64()?, v[1].as_f64()?),
                        NSSize::new(v[2].as_f64()?, v[3].as_f64()?),
                    ))
                };
                let rf = rect(&r["frame"]).unwrap_or(b);
                let mode = self.geom_mode.clone();
                let l: &AnyObject = &lh;
                let set_box = |anchor: NSPoint, pos: NSPoint, bounds: NSRect| {
                    let _: () = unsafe { msg_send![l, setAnchorPoint: anchor] };
                    let _: () = unsafe { msg_send![l, setBounds: bounds] };
                    let _: () = unsafe { msg_send![l, setPosition: pos] };
                };
                let zero = NSPoint::new(0.0, 0.0);
                no_animation(|| {
                    set_transform(l, IDENTITY);
                    let _: () = unsafe { msg_send![l, setGeometryFlipped: false] };
                    let _: () = unsafe { msg_send![l, setAnchorPoint: NSPoint::new(0.5, 0.5)] };
                    match mode.as_str() {
                        "flip" => {
                            let _: () = unsafe { msg_send![l, setGeometryFlipped: true] };
                            let _: () = unsafe { msg_send![l, setFrame: b] };
                        }
                        "origin" => set_box(zero, zero, NSRect::new(zero, b.size)),
                        "top" => set_box(
                            zero,
                            zero,
                            NSRect::new(
                                NSPoint::new(rf.origin.x, rf.origin.y + rf.size.height - h),
                                b.size,
                            ),
                        ),
                        "top_flip" => {
                            let _: () = unsafe { msg_send![l, setGeometryFlipped: true] };
                            set_box(zero, zero, NSRect::new(rf.origin, b.size));
                        }
                        "copy" => {
                            let a = NSPoint::new(
                                r["anchor"][0].as_f64().unwrap_or(0.5),
                                r["anchor"][1].as_f64().unwrap_or(0.5),
                            );
                            let flipped = r["flipped"] == true;
                            let _: () = unsafe { msg_send![l, setGeometryFlipped: flipped] };
                            set_box(a, NSPoint::new(a.x * w, a.y * h), NSRect::new(zero, b.size));
                            let t: Vec<f64> = r["transform"]
                                .as_array()
                                .map(|a| a.iter().filter_map(Value::as_f64).collect())
                                .unwrap_or_default();
                            if let Ok(t) = <[f64; 16]>::try_from(t) {
                                set_transform(l, T3d(t));
                            }
                        }
                        "same" | "same_raw" => {
                            let iv = rect(&r["in_view"]).unwrap_or(b);
                            let turn = mode == "same" && r["view_flipped"] == true;
                            let y = if turn {
                                h - iv.origin.y - iv.size.height
                            } else {
                                iv.origin.y
                            };
                            let f = NSRect::new(NSPoint::new(iv.origin.x, y), iv.size);
                            let _: () = unsafe { msg_send![l, setFrame: f] };
                        }
                        _ => {
                            let _: () = unsafe { msg_send![l, setFrame: b] };
                        }
                    }
                });
                self.applied =
                    json!({ "mode": mode, "view_bounds": rect_json(b), "layer_host": geom(l) });
            }

            fn run_for(&mut self, d: Duration) {
                let end = Instant::now() + d;
                while Instant::now() < end {
                    self.tick();
                }
            }

            fn begin(&mut self, phase: &str) {
                eprintln!("B3-0 step: {phase}");
                self.phase = phase.to_owned();
                self.phase_start = self.now();
                let t = self.phase_start;
                self.events
                    .borrow_mut()
                    .push(json!({ "t": t, "event": "phase", "phase": phase }));
            }

            /// How many `name` notifications arrived at or after `t`.
            fn events_since(&self, name: &str, t: f64) -> usize {
                self.events
                    .borrow()
                    .iter()
                    .filter(|e| e["event"] == name && e["t"].as_f64().is_some_and(|et| et >= t))
                    .count()
            }

            fn latest(&self) -> Value {
                self.samples.last().map_or(Value::Null, |s| s.v.clone())
            }

            /// Frame rates of this phase's samples, skipping the first 1.5 s (each sample covers the second before it).
            fn summary(&self, phase: &str) -> Value {
                let from = self
                    .events
                    .borrow()
                    .iter()
                    .filter(|e| e["event"] == "phase" && e["phase"] == phase)
                    .filter_map(|e| e["t"].as_f64())
                    .next_back()
                    .unwrap_or(0.0);
                let s: Vec<&Sample> = self
                    .samples
                    .iter()
                    .filter(|s| s.phase == phase && s.t >= from + 1.5)
                    .collect();
                let fps: Vec<f64> = s
                    .iter()
                    .filter_map(|x| x.v["page"]["fps"].as_f64())
                    .collect();
                let tick: Vec<f64> = s
                    .iter()
                    .filter_map(|x| x.v["page"]["tick"].as_f64())
                    .collect();
                let vfps: Vec<f64> = s
                    .iter()
                    .filter_map(|x| x.v["page"]["page"]["vfps"].as_f64())
                    .collect();
                let vis: Vec<Value> = s.iter().map(|x| x.v["page"]["vis"].clone()).collect();
                json!({
                    "samples": s.len(),
                    "fps": fps,
                    "fps_min": min(&fps),
                    "fps_median": median(&fps),
                    "timer_10ms_min": min(&tick),
                    "video_fps_median": median(&vfps),
                    "visibility": vis,
                    "full_speed": min(&fps).is_some_and(|f| f >= 50.0) && min(&tick).is_some_and(|t| t >= 75.0),
                })
            }

            /// Two screenshots of the host window 600 ms apart. `pixels` checks that the page is on screen in both
            /// (dark bar across the top, the coloured canvas and video boxes, white rows at the bottom) and that the
            /// bar's counter and boxes changed between them (live). Different bytes alone are reported as `differ`.
            fn shots(&mut self, name: &str) -> Value {
                let wid = self.window.windowNumber();
                // Where the view sits in the captured window image (points; the image is the window frame, no shadow).
                let wf = self.window.frame();
                let vr = self.view.convertRect_toView(self.view.bounds(), None);
                let layout = Layout {
                    win_w: wf.size.width,
                    left: vr.origin.x,
                    top: wf.size.height - (vr.origin.y + vr.size.height),
                    w: vr.size.width,
                    h: vr.size.height,
                };
                let at = self.latest()["page"]["page"]["at"].clone();
                let mut files = Vec::new();
                for part in ["a", "b"] {
                    let path = self.out_dir.join(format!("{name}_{part}.png"));
                    let ok = Command::new("screencapture")
                        .arg("-x")
                        .arg("-o")
                        .arg(format!("-l{wid}"))
                        .arg(&path)
                        .status()
                        .is_ok_and(|s| s.success());
                    files.push((path, ok));
                    self.run_for(Duration::from_millis(600));
                }
                let read = |i: usize| {
                    files
                        .get(i)
                        .filter(|(_, ok)| *ok)
                        .and_then(|(p, _)| std::fs::read(p).ok())
                };
                let (a, b) = (read(0), read(1));
                let differ = match (&a, &b) {
                    (Some(a), Some(b)) => Some(a != b),
                    _ => None,
                };
                let names: Vec<String> =
                    files.iter().map(|(p, _)| p.display().to_string()).collect();
                let pixels = if self.page_check {
                    let img = |i: usize| {
                        files
                            .get(i)
                            .filter(|(_, ok)| *ok)
                            .and_then(|(p, _)| decode_png(p))
                    };
                    match (img(0), img(1)) {
                        (Some(ia), Some(ib)) => page_pixels(&ia, &ib, &layout, &at),
                        _ => json!({ "error": "screenshots missing or not decodable" }),
                    }
                } else {
                    json!({ "skipped": "B30_URL page" })
                };
                let v = json!({
                    "files": names,
                    "captured": a.is_some() && b.is_some(),
                    "differ": differ,
                    "bytes": [a.as_ref().map(Vec::len), b.as_ref().map(Vec::len)],
                    "pixels": pixels,
                    "geom": self.geom_mode,
                });
                self.shots.insert(name.to_owned(), v.clone());
                v
            }

            fn event(&self, ty: NSEventType, x: f64, y: f64) -> Option<Retained<NSEvent>> {
                let h = self.view.bounds().size.height;
                let p = self.view.convertPoint_toView(NSPoint::new(x, h - y), None);
                NSEvent::mouseEventWithType_location_modifierFlags_timestamp_windowNumber_context_eventNumber_clickCount_pressure(
                    ty,
                    p,
                    NSEventModifierFlags::empty(),
                    uptime(),
                    self.window.windowNumber(),
                    None,
                    0,
                    1,
                    if ty == NSEventType::LeftMouseDown { 1.0 } else { 0.0 },
                )
            }

            /// Input through the host view's own handlers, so it takes the same path as a person's.
            fn input_phase(&mut self) -> Value {
                self.begin("input");
                self.run_for(Duration::from_millis(1200));
                let at = self.latest()["page"]["page"]["at"].clone();
                let pt = |k: &str| -> Option<(f64, f64)> {
                    Some((at[k][0].as_f64()?, at[k][1].as_f64()?))
                };
                let before = self.latest();
                if let Some((x, y)) = pt("button") {
                    if let Some(e) = self.event(NSEventType::LeftMouseDown, x, y) {
                        self.view.mouseDown(&e);
                    }
                    self.run_for(Duration::from_millis(40));
                    if let Some(e) = self.event(NSEventType::LeftMouseUp, x, y) {
                        self.view.mouseUp(&e);
                    }
                    self.run_for(Duration::from_millis(100));
                }
                if let Some((x, y)) = pt("input") {
                    for ty in [NSEventType::LeftMouseDown, NSEventType::LeftMouseUp] {
                        if let Some(e) = self.event(ty, x, y) {
                            if ty == NSEventType::LeftMouseDown {
                                self.view.mouseDown(&e);
                            } else {
                                self.view.mouseUp(&e);
                            }
                        }
                        self.run_for(Duration::from_millis(40));
                    }
                    for (c, code) in [('h', 4u16), ('e', 14), ('l', 37), ('l', 37), ('o', 31)] {
                        let s = ns(&c.to_string());
                        for ty in [NSEventType::KeyDown, NSEventType::KeyUp] {
                            if let Some(e) = NSEvent::keyEventWithType_location_modifierFlags_timestamp_windowNumber_context_characters_charactersIgnoringModifiers_isARepeat_keyCode(
                                ty, NSPoint::new(0.0, 0.0), NSEventModifierFlags::empty(), uptime(),
                                self.window.windowNumber(), None, &s, &s, false, code,
                            ) {
                                if ty == NSEventType::KeyDown {
                                    self.view.keyDown(&e);
                                } else {
                                    self.view.keyUp(&e);
                                }
                            }
                        }
                        self.run_for(Duration::from_millis(30));
                    }
                }
                if let Some((x, y)) = pt("hover") {
                    for dx in [-30.0, -10.0, 0.0] {
                        if let Some(e) = self.event(NSEventType::MouseMoved, x + dx, y) {
                            self.view.mouseMoved(&e);
                        }
                        self.run_for(Duration::from_millis(40));
                    }
                }
                // Ten wheel steps of 60 px down at the middle of the view (below the fixed bar).
                let b = self.view.bounds();
                let (wx, wy) = (b.size.width / 2.0, b.size.height / 2.0);
                for i in 0..10 {
                    if let Some(cg) = CGEvent::new_scroll_wheel_event2(
                        None,
                        CGScrollEventUnit::Pixel,
                        1,
                        -60,
                        0,
                        0,
                    ) {
                        CGEvent::set_integer_value_field(
                            Some(&cg),
                            CGEventField::ScrollWheelEventIsContinuous,
                            1,
                        );
                        forward_wheel(&cg, wx, wy, i == 0);
                    }
                    self.run_for(Duration::from_millis(30));
                }
                self.run_for(Duration::from_millis(2300));
                let after = self.latest();
                let page = &after["page"]["page"];
                let clicks = page["clicks"].as_i64().unwrap_or(0)
                    - before["page"]["page"]["clicks"].as_i64().unwrap_or(0);
                let typed = page["typed"].as_str().unwrap_or("").to_owned();
                let hover = page["hover"].as_i64().unwrap_or(0);
                let scrolled = after["page"]["scroll_y"].as_f64().unwrap_or(0.0)
                    - before["page"]["scroll_y"].as_f64().unwrap_or(0.0);
                json!({
                    "targets": at,
                    "click_reached": clicks >= 1,
                    "typed": typed,
                    "typing_reached": typed.contains("hello"),
                    "hover_reached": hover >= 1,
                    "scrolled_px": scrolled,
                    "wheel_reached": scrolled > 0.0,
                    "wheel_report": self.wheel_reports.first().cloned(),
                    "page_after": page,
                })
            }

            fn resize_phase(&mut self) -> Value {
                self.begin("resize");
                let mut out = Vec::new();
                for (w, h) in [(700.0, 500.0), (1100.0, 760.0), (900.0, 640.0)] {
                    let first = self.placed.len();
                    let t0 = Instant::now();
                    self.window.setContentSize(NSSize::new(w, h));
                    self.tick();
                    let seq = self.seq;
                    let mut got = None;
                    while t0.elapsed() < Duration::from_secs(4) {
                        self.tick();
                        if let Some(p) = self
                            .placed
                            .iter()
                            .skip(first)
                            .find(|p| p["seq"].as_u64() == Some(seq))
                        {
                            got = Some(p.clone());
                            break;
                        }
                    }
                    out.push(json!({ "size": [w, h], "placed": got }));
                    self.run_for(Duration::from_millis(700));
                }
                let shot = self.shots("after_resize");
                json!({ "steps": out, "shots": shot })
            }

            fn display_phase(&mut self) -> Value {
                let screens = NSScreen::screens(self.mtm);
                if screens.count() < 2 {
                    return json!({ "skipped": "one display" });
                }
                self.begin("display_move");
                let from = screen_index(self.mtm, &self.window);
                let from_frame = self.window.frame();
                let target = (0..screens.count()).find(|&i| Some(i) != from).unwrap_or(1);
                let sf = screens.objectAtIndex(target).visibleFrame();
                self.window.setFrameOrigin(NSPoint::new(
                    sf.origin.x + 40.0,
                    sf.origin.y + (sf.size.height - from_frame.size.height).max(0.0) / 2.0,
                ));
                self.run_for(Duration::from_secs(4));
                let to = screen_index(self.mtm, &self.window);
                let screen_events =
                    self.events_since("NSWindowDidChangeScreenNotification", self.phase_start);
                let moved = json!({
                    "from_screen": from,
                    "to_screen": to,
                    "screen_changed": to.is_some() && to != from,
                    "screen_change_events": screen_events,
                    "host_scale": self.window.backingScaleFactor(),
                    "helper": self.latest(),
                });
                let shot = self.shots("display_moved");
                let summary = self.summary("display_move");
                self.begin("display_back");
                self.window.setFrame_display(from_frame, true);
                self.run_for(Duration::from_secs(3));
                let back = json!({ "host_scale": self.window.backingScaleFactor(), "helper": self.latest() });
                let shot_back = self.shots("display_back");
                json!({ "moved": moved, "shots_moved": shot, "speed_moved": summary, "back": back, "shots_back": shot_back })
            }

            fn fullscreen_phase(&mut self) -> Value {
                self.begin("full_screen");
                self.window.toggleFullScreen(None);
                self.run_for(Duration::from_secs(5));
                let in_fs = self
                    .window
                    .styleMask()
                    .contains(NSWindowStyleMask::FullScreen);
                let helper = self.latest();
                let shot = self.shots("full_screen");
                let summary = self.summary("full_screen");
                self.begin("full_screen_exit");
                self.window.toggleFullScreen(None);
                self.run_for(Duration::from_secs(4));
                let shot_back = self.shots("full_screen_exit");
                json!({
                    "entered": in_fs,
                    "helper_in_full_screen": helper,
                    "speed_full_screen": summary,
                    "shots_full_screen": shot,
                    "shots_after_exit": shot_back,
                    "speed_after_exit": self.summary("full_screen_exit"),
                })
            }

            fn space_phase(&mut self) -> Value {
                if std::env::var("B30_SPACES").as_deref() != Ok("1") {
                    return json!({ "skipped": "B30_SPACES is not 1" });
                }
                // System Events error 1002 / -1719 / "not allowed": the terminal has no Accessibility permission.
                let key = |code: u8| match Command::new("osascript")
                    .arg("-e")
                    .arg(format!(
                        "tell application \"System Events\" to key code {code} using control down"
                    ))
                    .output()
                {
                    Ok(o) if o.status.success() => json!({ "ok": true }),
                    Ok(o) => {
                        let err = String::from_utf8_lossy(&o.stderr).trim().to_owned();
                        let perm = ["1002", "-1719", "-25211", "not allowed", "assistive"]
                            .iter()
                            .any(|k| err.contains(k));
                        json!({ "ok": false, "needs_permission": perm, "error": err })
                    }
                    Err(e) => {
                        json!({ "ok": false, "needs_permission": false, "error": e.to_string() })
                    }
                };
                self.begin("space_away");
                let t_away = self.phase_start;
                let away = key(124);
                self.run_for(Duration::from_secs(5));
                let events_away =
                    self.events_since("NSWorkspaceActiveSpaceDidChangeNotification", t_away);
                let summary_away = self.summary("space_away");
                self.begin("space_back");
                let t_back = self.phase_start;
                let back = key(123);
                self.run_for(Duration::from_secs(4));
                let events_back =
                    self.events_since("NSWorkspaceActiveSpaceDidChangeNotification", t_back);
                let shot = self.shots("space_back");
                json!({
                    "osascript_away": away,
                    "osascript_back": back,
                    "space_events_away": events_away,
                    "space_events_back": events_back,
                    "speed_while_away": summary_away,
                    "speed_back": self.summary("space_back"),
                    "shots_back": shot,
                })
            }
        }

        /// The view's place in a window screenshot, in points.
        struct Layout {
            win_w: f64,
            left: f64,
            top: f64,
            w: f64,
            h: f64,
        }

        struct Img {
            w: usize,
            h: usize,
            ch: usize,
            line: usize,
            px: Vec<u8>,
        }

        impl Img {
            fn rgb(&self, x: usize, y: usize) -> Option<[u8; 3]> {
                if x >= self.w || y >= self.h {
                    return None;
                }
                let i = y * self.line + x * self.ch;
                let p = self.px.get(i..i + self.ch.max(1))?;
                Some(if self.ch >= 3 {
                    [*p.first()?, *p.get(1)?, *p.get(2)?]
                } else {
                    [*p.first()?; 3]
                })
            }

            /// The pixel at a point of the view (top-left origin).
            fn at(&self, l: &Layout, x: f64, y: f64) -> Option<[u8; 3]> {
                let s = self.w as f64 / l.win_w.max(1.0);
                let (px, py) = ((l.left + x) * s, (l.top + y) * s);
                if px < 0.0 || py < 0.0 {
                    return None;
                }
                self.rgb(px as usize, py as usize)
            }
        }

        fn decode_png(path: &std::path::Path) -> Option<Img> {
            let f = std::fs::File::open(path).ok()?;
            let mut d = png::Decoder::new(BufReader::new(f));
            d.set_transformations(png::Transformations::EXPAND | png::Transformations::STRIP_16);
            let mut r = d.read_info().ok()?;
            let mut px = vec![0u8; r.output_buffer_size()?];
            let info = r.next_frame(&mut px).ok()?;
            Some(Img {
                w: info.width as usize,
                h: info.height as usize,
                ch: info.color_type.samples(),
                line: info.line_size,
                px,
            })
        }

        /// Share of the sampled points whose colour passes `ok` (points off the image count as misses).
        fn share(img: &Img, l: &Layout, pts: &[(f64, f64)], ok: impl Fn([u8; 3]) -> bool) -> f64 {
            if pts.is_empty() {
                return 0.0;
            }
            let hits = pts
                .iter()
                .filter(|&&(x, y)| img.at(l, x, y).is_some_and(&ok))
                .count();
            hits as f64 / pts.len() as f64
        }

        /// A row of points across the view at height `y`, 4 % in from each side.
        fn row(l: &Layout, y: f64) -> Vec<(f64, f64)> {
            (0..=40)
                .map(|i| (l.w * (0.04 + 0.92 * f64::from(i) / 40.0), y))
                .collect()
        }

        /// A grid of points in a box of `w` x `h` around a centre.
        fn grid(c: (f64, f64), w: f64, h: f64) -> Vec<(f64, f64)> {
            let mut out = Vec::new();
            for i in 0..7 {
                for j in 0..4 {
                    out.push((
                        c.0 - w / 2.0 + w * f64::from(i) / 6.0,
                        c.1 - h / 2.0 + h * f64::from(j) / 3.0,
                    ));
                }
            }
            out
        }

        /// The built-in page's dark bar is #123.
        fn is_bar(c: [u8; 3]) -> bool {
            let d = |a: u8, b: u8| (i32::from(a) - i32::from(b)).abs() <= 30;
            d(c[0], 0x11) && d(c[1], 0x22) && d(c[2], 0x33)
        }

        fn is_light(c: [u8; 3]) -> bool {
            c.iter().all(|&v| v >= 200)
        }

        /// The canvas and video fill with a saturated hue (and white digits).
        fn is_colour(c: [u8; 3]) -> bool {
            let (hi, lo) = (
                c.iter().copied().max().unwrap_or(0),
                c.iter().copied().min().unwrap_or(0),
            );
            hi - lo >= 60 || lo >= 220
        }

        fn page_visible(img: &Img, l: &Layout, at: &Value) -> Value {
            let center = |k: &str| Some((at[k][0].as_f64()?, at[k][1].as_f64()?));
            let bar_top = share(img, l, &row(l, 5.0), is_bar);
            let bar_low = share(img, l, &row(l, 105.0), is_bar);
            let bottom = share(img, l, &row(l, l.h - 6.0), is_light);
            let boxes: Vec<Option<f64>> = ["canvas", "video"]
                .iter()
                .map(|k| center(k).map(|c| share(img, l, &grid(c, 120.0, 60.0), is_colour)))
                .collect();
            let (canvas, video) = (
                boxes.first().copied().flatten(),
                boxes.get(1).copied().flatten(),
            );
            let visible = bar_top >= 0.8
                && bar_low >= 0.8
                && bottom >= 0.6
                && canvas.is_some_and(|v| v >= 0.6)
                && video.is_some_and(|v| v >= 0.6);
            json!({
                "visible": visible,
                "bar_top": bar_top,
                "bar_low": bar_low,
                "bottom_rows_light": bottom,
                "canvas_colour": canvas,
                "video_colour": video,
                "image_px": [img.w, img.h],
            })
        }

        /// Visible in both shots, and the bar (counter, canvas, video) changed between them.
        fn page_pixels(a: &Img, b: &Img, l: &Layout, at: &Value) -> Value {
            let va = page_visible(a, l, at);
            let vb = page_visible(b, l, at);
            let mut pts = Vec::new();
            for i in 0..=120 {
                for y in [30.0, 45.0, 55.0, 65.0, 80.0] {
                    pts.push((l.w * f64::from(i) / 120.0, y));
                }
            }
            let changed = pts
                .iter()
                .filter(|&&(x, y)| match (a.at(l, x, y), b.at(l, x, y)) {
                    (Some(p), Some(q)) => {
                        p.iter()
                            .zip(q.iter())
                            .map(|(&u, &v)| (i32::from(u) - i32::from(v)).abs())
                            .sum::<i32>()
                            > 30
                    }
                    _ => false,
                })
                .count();
            let visible = va["visible"] == true && vb["visible"] == true;
            json!({
                "visible": visible,
                "bar_changed_points": changed,
                "live": visible && changed >= 10,
                "a": va,
                "b": vb,
            })
        }

        /// Every `B30_GEOM` mode the sweep tries, in order.
        const GEOMS: [&str; 8] = [
            "frame", "flip", "origin", "top", "top_flip", "copy", "same", "same_raw",
        ];

        fn min(v: &[f64]) -> Option<f64> {
            v.iter().copied().reduce(f64::min)
        }

        fn median(v: &[f64]) -> Option<f64> {
            let mut s = v.to_vec();
            s.sort_by(f64::total_cmp);
            s.get(s.len() / 2).copied()
        }

        fn observe(
            center: &NSNotificationCenter,
            name: &str,
            obj: Option<&AnyObject>,
            window: &Retained<NSWindow>,
            events: &Rc<RefCell<Vec<Value>>>,
            start: Instant,
        ) -> Retained<ProtocolObject<dyn NSObjectProtocol>> {
            let events = events.clone();
            let window = window.clone();
            let block = RcBlock::new(move |n: NonNull<NSNotification>| {
                let name = unsafe { n.as_ref() }.name().to_string();
                let screen = window.screen().map(
                    |s| json!({ "frame": rect_json(s.frame()), "scale": s.backingScaleFactor() }),
                );
                events.borrow_mut().push(json!({
                    "t": start.elapsed().as_secs_f64(),
                    "event": name,
                    "window_frame": rect_json(window.frame()),
                    "scale": window.backingScaleFactor(),
                    "screen": screen,
                    "occlusion_visible": window.occlusionState().bits() & 2 != 0,
                }));
            });
            unsafe {
                center.addObserverForName_object_queue_usingBlock(
                    Some(&ns(name)),
                    obj,
                    None,
                    &block,
                )
            }
        }

        fn spawn_helper() -> Result<(Child, UnixStream), String> {
            let mut fds = [0i32; 2];
            if unsafe { libc::socketpair(libc::AF_UNIX, libc::SOCK_STREAM, 0, fds.as_mut_ptr()) }
                != 0
            {
                return Err("socketpair failed".into());
            }
            let [mine, theirs] = fds;
            unsafe { libc::fcntl(mine, libc::F_SETFD, libc::FD_CLOEXEC) };
            let exe = std::env::current_exe().map_err(|e| e.to_string())?;
            let child = Command::new(exe)
                .arg("--helper")
                .arg(theirs.to_string())
                .spawn()
                .map_err(|e| e.to_string());
            unsafe { libc::close(theirs) };
            let stream = unsafe { UnixStream::from_raw_fd(mine) };
            Ok((child?, stream))
        }

        pub fn run() {
            let Some(mtm) = MainThreadMarker::new() else {
                return;
            };
            let out_dir = std::env::var_os("B30_OUT")
                .map_or_else(|| std::env::temp_dir().join("b3-0"), PathBuf::from);
            let _ = std::fs::create_dir_all(&out_dir);
            let app = NSApplication::sharedApplication(mtm);
            app.setActivationPolicy(NSApplicationActivationPolicy::Regular);
            app.finishLaunching();

            let (mut child, stream) = match spawn_helper() {
                Ok(v) => v,
                Err(e) => {
                    println!("B3-0: could not start the helper: {e}");
                    return;
                }
            };
            let Ok(write) = stream.try_clone() else {
                println!("B3-0: socket clone failed");
                return;
            };
            OUT.with(|o| *o.borrow_mut() = Some(write));
            let rx = reader(stream);

            let rect = NSRect::new(NSPoint::new(140.0, 120.0), NSSize::new(900.0, 640.0));
            let style = NSWindowStyleMask::Titled
                | NSWindowStyleMask::Closable
                | NSWindowStyleMask::Miniaturizable
                | NSWindowStyleMask::Resizable;
            let window = unsafe {
                NSWindow::initWithContentRect_styleMask_backing_defer(
                    NSWindow::alloc(mtm),
                    rect,
                    style,
                    NSBackingStoreType::Buffered,
                    false,
                )
            };
            unsafe { window.setReleasedWhenClosed(false) };
            window.setTitle(&ns("B3-0 layer host (Tjommie spike)"));
            window.setCollectionBehavior(NSWindowCollectionBehavior::FullScreenPrimary);
            window.setAcceptsMouseMovedEvents(true);
            let view: Retained<HostView> = unsafe {
                msg_send![HostView::alloc(mtm), initWithFrame: NSRect::new(NSPoint::new(0.0, 0.0), rect.size)]
            };
            view.setWantsLayer(true);
            window.setContentView(Some(&view));
            window.makeFirstResponder(Some(&view));
            window.makeKeyAndOrderFront(None);
            app.activateIgnoringOtherApps(true);

            let events: Rc<RefCell<Vec<Value>>> = Rc::default();
            let start = Instant::now();
            let center = NSNotificationCenter::defaultCenter();
            let w_obj: &AnyObject = &window;
            let mut tokens = Vec::new();
            for name in [
                "NSWindowDidChangeScreenNotification",
                "NSWindowDidChangeBackingPropertiesNotification",
                "NSWindowDidEnterFullScreenNotification",
                "NSWindowDidExitFullScreenNotification",
                "NSWindowDidChangeOcclusionStateNotification",
                "NSWindowDidMiniaturizeNotification",
                "NSWindowDidDeminiaturizeNotification",
            ] {
                tokens.push(observe(&center, name, Some(w_obj), &window, &events, start));
            }
            let ws_center = NSWorkspace::sharedWorkspace().notificationCenter();
            tokens.push(observe(
                &ws_center,
                "NSWorkspaceActiveSpaceDidChangeNotification",
                None,
                &window,
                &events,
                start,
            ));
            tokens.push(observe(
                &center,
                "NSApplicationDidChangeScreenParametersNotification",
                None,
                &window,
                &events,
                start,
            ));

            let mut h = Host {
                mtm,
                app,
                window,
                view,
                layer_host: None,
                rx,
                start,
                phase: "start".into(),
                phase_start: 0.0,
                samples: Vec::new(),
                events,
                hello: None,
                helper_alive: true,
                seq: 0,
                last_rect: None,
                sent_at: Vec::new(),
                placed: Vec::new(),
                wheel_reports: Vec::new(),
                out_dir: out_dir.clone(),
                shots: serde_json::Map::new(),
                geom_mode: "frame".into(),
                remote: Value::Null,
                geom_dirty: false,
                applied: Value::Null,
                page_check: std::env::var("B30_URL").ok().is_none_or(|u| u.is_empty()),
            };
            let geom_env = std::env::var("B30_GEOM").unwrap_or_else(|_| "auto".into());
            let sweep_on = std::env::var("B30_SWEEP").as_deref() != Ok("0");
            if geom_env != "auto" {
                h.geom_mode.clone_from(&geom_env);
            }
            let mut out = serde_json::Map::new();
            let os = NSProcessInfo::processInfo().operatingSystemVersion();
            out.insert(
                "env".into(),
                json!({
                    "macos": format!("{}.{}.{}", os.majorVersion, os.minorVersion, os.patchVersion),
                    "arch": std::env::consts::ARCH,
                    "screens": screens_json(mtm),
                    "b30_context": std::env::var("B30_CONTEXT").unwrap_or_else(|_| "cgs".into()),
                    "b30_layer": std::env::var("B30_LAYER").unwrap_or_else(|_| "view".into()),
                    "b30_url": std::env::var("B30_URL").ok(),
                    "b30_sharing": std::env::var("B30_SHARING").unwrap_or_else(|_| "none".into()),
                    "b30_geom": geom_env,
                    "b30_pick": std::env::var("B30_PICK").unwrap_or_else(|_| "largest".into()),
                    "b30_reexport": std::env::var("B30_REEXPORT").unwrap_or_else(|_| "change".into()),
                    "b30_sweep": sweep_on,
                }),
            );

            h.begin("wait_hello");
            let t0 = Instant::now();
            while h.hello.is_none() && h.helper_alive && t0.elapsed() < Duration::from_secs(30) {
                h.tick();
            }
            let hello = h.hello.clone().unwrap_or(Value::Null);
            out.insert("hello_ms".into(), json!(t0.elapsed().as_millis()));
            out.insert("helper".into(), hello.clone());
            let ctx_id = hello["context_id"]
                .as_u64()
                .and_then(|c| u32::try_from(c).ok());
            let host_info = match (ctx_id, AnyClass::get(c"CALayerHost")) {
                (Some(id), Some(cls)) => {
                    let lh: Option<Retained<AnyObject>> = unsafe { msg_send![cls, new] };
                    match (lh, layer_of(&h.view)) {
                        (Some(lh), Some(root)) => {
                            let set = set_u32(&lh, c"setContextId:", id);
                            no_animation(|| {
                                let _: () = unsafe { msg_send![&*root, addSublayer: &*lh] };
                            });
                            let read_back = get_u32(&lh, c"contextId");
                            h.layer_host = Some(lh);
                            h.apply_geom();
                            json!({ "context_id": id, "set": set, "read_back": read_back, "host_root": geom(&root) })
                        }
                        _ => json!({ "error": "no CALayerHost instance or no root layer" }),
                    }
                }
                (None, _) => json!({ "error": "the helper sent no context id" }),
                (_, None) => json!({ "error": "no CALayerHost class" }),
            };
            out.insert("layer_host".into(), host_info);

            // Geometry sweep: every mode once, on screen, judged by the screenshot's pixels.
            let mut sweep = serde_json::Map::new();
            if sweep_on && h.layer_host.is_some() {
                h.begin("geom_sweep");
                h.run_for(Duration::from_millis(1500));
                for mode in GEOMS {
                    h.geom_mode = mode.to_owned();
                    h.apply_geom();
                    h.run_for(Duration::from_millis(500));
                    let shot = h.shots(&format!("geom_{mode}"));
                    sweep.insert(
                        mode.to_owned(),
                        json!({ "visible": shot["pixels"]["visible"], "live": shot["pixels"]["live"], "applied": h.applied, "shots": shot }),
                    );
                }
            }
            let first = |k: &str| {
                GEOMS
                    .into_iter()
                    .find(|m| sweep.get(*m).is_some_and(|v| v[k] == true))
            };
            let (mode, source) = if geom_env != "auto" {
                (geom_env.clone(), "B30_GEOM")
            } else if let Some(m) = first("live") {
                (m.to_owned(), "sweep: first visible and live")
            } else if let Some(m) = first("visible") {
                (m.to_owned(), "sweep: first visible")
            } else {
                ("frame".to_owned(), "sweep found none: frame")
            };
            eprintln!("B3-0 geometry: {mode} ({source})");
            h.geom_mode = mode.clone();
            h.apply_geom();
            out.insert(
                "geometry".into(),
                json!({ "mode": mode, "source": source, "applied": h.applied, "sweep": sweep }),
            );

            h.begin("hosted");
            h.run_for(Duration::from_secs(6));
            let shot_hosted = h.shots("hosted");
            out.insert(
                "hosted".into(),
                json!({ "speed": h.summary("hosted"), "shots": shot_hosted }),
            );

            let input = h.input_phase();
            out.insert(
                "input".into(),
                json!({ "result": input, "speed_while_scrolling": h.summary("input") }),
            );

            h.begin("host_hidden");
            h.window.orderOut(None);
            h.run_for(Duration::from_secs(6));
            let hidden = h.summary("host_hidden");
            h.begin("host_shown_again");
            h.window.makeKeyAndOrderFront(None);
            h.run_for(Duration::from_secs(2));
            let shot_again = h.shots("host_shown_again");
            out.insert(
                "host_hidden".into(),
                json!({ "speed_while_hidden": hidden, "shots_after_show": shot_again }),
            );

            let resize = h.resize_phase();
            out.insert("resize".into(), resize);
            let display = h.display_phase();
            out.insert("display_move".into(), display);
            let fs = h.fullscreen_phase();
            out.insert("full_screen".into(), fs);
            let space = h.space_phase();
            out.insert("space_change".into(), space);

            let free = std::env::var("B30_FREE_SECS")
                .ok()
                .and_then(|s| s.parse::<u64>().ok())
                .unwrap_or(0);
            if free > 0 {
                h.begin("free");
                eprintln!(
                    "B3-0: hands-on for {free} s: scroll, click, type, resize, move display, full screen, switch Space"
                );
                h.run_for(Duration::from_secs(free));
                out.insert("free".into(), json!({ "secs": free, "speed": h.summary("free"), "placed": h.placed.iter().filter(|p| p["phase"] == "free").cloned().collect::<Vec<_>>() }));
            }

            out.insert(
                "geometry_at_end".into(),
                json!({ "applied": h.applied, "remote": h.remote }),
            );
            out.insert("criteria".into(), criteria(&out));
            out.insert("helper_alive_at_end".into(), json!(h.helper_alive));
            out.insert("events".into(), Value::Array(h.events.borrow().clone()));
            out.insert(
                "screenshots_dir".into(),
                json!(out_dir.display().to_string()),
            );
            drop(tokens);

            send(&json!({ "t": "quit" }));
            let end = Instant::now();
            while end.elapsed() < Duration::from_secs(1) && matches!(child.try_wait(), Ok(None)) {
                pump_once(&h.app, Duration::from_millis(20));
            }
            let _ = child.kill();
            let _ = child.wait();

            let text = serde_json::to_string_pretty(&Value::Object(out)).unwrap_or_default();
            let _ = std::fs::write(out_dir.join("result.json"), &text);
            println!("{BEGIN}");
            println!("{text}");
            println!("{END}");
            std::process::exit(0);
        }

        const GO_PASS: [&str; 14] = [
            "context_exported",
            "page_fully_visible",
            "live_in_host_window",
            "live_while_scrolling",
            "video_plays_while_hosted",
            "input_click",
            "input_typing",
            "input_wheel",
            "full_speed_while_hosted",
            "full_speed_with_host_hidden",
            "follows_resize",
            "live_after_resize",
            "live_after_full_screen",
            "full_screen",
        ];

        /// Pass or fail from the measurements; "needs_eyes" where only a person (or the Duet looking at the
        /// screenshots) can tell.
        fn criteria(out: &serde_json::Map<String, Value>) -> Value {
            let pf = |b: bool| if b { "pass" } else { "fail" };
            // Live means the page is visible in both shots of a pair and its moving parts changed between them.
            let live = |shots: &Value| match shots["pixels"]["live"].as_bool() {
                Some(true) => "pass",
                Some(false) => "fail",
                None => "needs_eyes",
            };
            let all_live = |list: &[&Value]| {
                let v: Vec<&str> = list.iter().map(|s| live(s)).collect();
                if v.contains(&"fail") {
                    "fail"
                } else if v.contains(&"needs_eyes") {
                    "needs_eyes"
                } else {
                    "pass"
                }
            };
            let get = |k: &str| out.get(k).cloned().unwrap_or(Value::Null);
            let hosted = get("hosted");
            let input = get("input");
            let hidden = get("host_hidden");
            let resize = get("resize");
            let display = get("display_move");
            let fs = get("full_screen");
            let space = get("space_change");
            let steps = resize["steps"].as_array().cloned().unwrap_or_default();
            let resize_ms: Vec<f64> = steps
                .iter()
                .filter_map(|s| s["placed"]["host_rtt_ms"].as_f64())
                .collect();
            let resize_ok = steps.len() == 3
                && steps
                    .iter()
                    .all(|s| s["placed"].is_object() && s["placed"]["timeout"] != true);
            let display_c = if display["skipped"].is_string() {
                "skipped".to_owned()
            } else {
                let scale_ok = display["moved"]["helper"]["page"]["dpr"].as_f64()
                    == display["moved"]["host_scale"].as_f64();
                pf(scale_ok
                    && display["moved"]["screen_changed"] == true
                    && display["speed_moved"]["full_speed"] == true
                    && live(&display["shots_moved"]) != "fail")
                .to_owned()
            };
            let space_c = if space["skipped"].is_string() {
                "skipped".to_owned()
            } else if space["osascript_away"]["needs_permission"] == true
                || space["osascript_back"]["needs_permission"] == true
            {
                "needs_permission".to_owned()
            } else {
                pf(space["osascript_away"]["ok"] == true
                    && space["osascript_back"]["ok"] == true
                    && space["space_events_away"].as_u64().unwrap_or(0) > 0
                    && space["speed_while_away"]["full_speed"] == true
                    && live(&space["shots_back"]) != "fail")
                .to_owned()
            };
            // Every captured pair must show the whole page (top bar, canvas, video, bottom row).
            let pairs = [
                &hosted["shots"],
                &hidden["shots_after_show"],
                &resize["shots"],
                &fs["shots_full_screen"],
                &fs["shots_after_exit"],
                &display["shots_moved"],
                &display["shots_back"],
                &space["shots_back"],
            ];
            let seen: Vec<bool> = pairs
                .iter()
                .filter_map(|s| s["pixels"]["visible"].as_bool())
                .collect();
            let visible_c = if seen.is_empty() {
                "needs_eyes"
            } else {
                pf(seen.iter().all(|v| *v))
            };
            let c = json!({
                "context_exported": pf(get("layer_host")["read_back"].is_u64()),
                "page_fully_visible": visible_c,
                "live_in_host_window": live(&hosted["shots"]),
                "full_speed_while_hosted": pf(hosted["speed"]["full_speed"] == true),
                "video_plays_while_hosted": pf(hosted["speed"]["video_fps_median"].as_f64().is_some_and(|v| v >= 24.0)),
                "live_while_scrolling": pf(input["speed_while_scrolling"]["full_speed"] == true && input["result"]["wheel_reached"] == true),
                "input_click": pf(input["result"]["click_reached"] == true),
                "input_typing": pf(input["result"]["typing_reached"] == true),
                "input_hover": pf(input["result"]["hover_reached"] == true),
                "input_wheel": pf(input["result"]["wheel_reached"] == true),
                "full_speed_with_host_hidden": pf(hidden["speed_while_hidden"]["full_speed"] == true),
                "live_after_host_shown_again": live(&hidden["shots_after_show"]),
                "follows_resize": pf(resize_ok),
                "resize_follow_ms": resize_ms,
                "resize_within_100ms": pf(resize_ok && resize_ms.iter().all(|m| *m <= 100.0)),
                "live_after_resize": live(&resize["shots"]),
                "live_after_full_screen": all_live(&[&fs["shots_full_screen"], &fs["shots_after_exit"]]),
                "display_move": display_c,
                "full_screen": pf(fs["entered"] == true && fs["speed_full_screen"]["full_speed"] == true && live(&fs["shots_full_screen"]) != "fail" && live(&fs["shots_after_exit"]) != "fail"),
                "space_change": space_c,
            });
            // Go needs a clean pass on every core item; display and space may pass or be skipped (left open).
            let mut blockers: Vec<String> = GO_PASS
                .iter()
                .filter(|k| c[**k] != "pass")
                .map(|k| format!("{k}: {}", c[*k].as_str().unwrap_or("missing")))
                .collect();
            let mut open: Vec<&str> = Vec::new();
            for k in ["display_move", "space_change"] {
                match c[k].as_str() {
                    Some("pass") => {}
                    Some("skipped") => open.push(k),
                    other => blockers.push(format!("{k}: {}", other.unwrap_or("missing"))),
                }
            }
            let mut c = c;
            c["go"] = json!(pf(blockers.is_empty()));
            c["go_blockers"] = json!(blockers);
            c["go_open"] = json!(open);
            c
        }
    }
}
