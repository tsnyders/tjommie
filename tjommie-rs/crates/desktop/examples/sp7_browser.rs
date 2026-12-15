//! Spike SP7 (macOS 0.9.0, plan S4): an agent's own Chrome, streamed into a GPUI panel and driven from it. Throwaway
//! code on `mac/sp7-browser-spike`; not for merging. Findings: docs/superpowers/spikes/2026-12-15-sp7-mac-browser.md.
//!
//! Run on a Mac, from `tjommie-rs`: `cargo run -p desktop --example sp7_browser [-- <url>]`.
//! - `SP7_CHROME`: the Chrome binary (default: Google Chrome in /Applications).
//! - `SP7_TRANSPORT`: `pipe` (default, `--remote-debugging-pipe`) or `port` (`--remote-debugging-port=0` + WebSocket).
//! - `SP7_WINDOW`: `minimized` (default), `normal`, `offscreen` or `headless`: where Chrome's own window sits.
//!
//! Every 5 s it prints frames received and drawn per second, and input-to-painted latency (median, p95).

#[cfg(not(target_os = "macos"))]
fn main() {}

#[cfg(target_os = "macos")]
fn main() {
    mac::run();
}

// Throwaway spike: CDP replies are read with serde_json's `value["key"]` (Null when absent, never a panic on a Value),
// and Chrome is started directly (spawn::command() exists for Windows' CREATE_NO_WINDOW; this is macOS only).
#[cfg(target_os = "macos")]
#[allow(clippy::indexing_slicing, clippy::disallowed_methods)]
mod mac {
    use std::cell::{Cell, RefCell};
    use std::collections::HashMap;
    use std::io::{Read as _, Write as _};
    use std::ops::Range;
    use std::os::fd::AsRawFd as _;
    use std::os::unix::process::CommandExt as _;
    use std::process::{Child, Command, Stdio};
    use std::rc::Rc;
    use std::time::{Duration, Instant};

    use desktop::ui::browser::stream::RemotePicture;
    use desktop_host::browser::cdp::{
        DispatchMouseParams, EmulationClearDeviceMetricsOverride,
        EmulationSetDeviceMetricsOverride, InputInsertText, InsertTextParams, Method,
        MouseEventType, NoParams, PointerButton, SetDeviceMetricsParams,
    };
    use desktop_host::browser::keys::key_event;
    use desktop_host::browser::stream::{
        AckParams, PageScreencastFrameAck, PageStartScreencast, SCREENCAST, ScreencastFrame,
        validate,
    };
    use futures::{SinkExt as _, StreamExt as _};
    use gpui::{
        App, AppContext as _, Bounds, Context, ElementInputHandler, EntityInputHandler,
        FocusHandle, InteractiveElement as _, IntoElement, KeyDownEvent, KeyUpEvent, Keystroke,
        Modifiers, MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent, ParentElement as _,
        Pixels, Render, ScrollEvent, SharedString, Styled as _, TitlebarOptions, UTF16Selection,
        Window, WindowBounds, WindowOptions, canvas, div, px, rgb, size,
    };
    use protocol::browser::{BrowserFrame, FrameMime, KeyAction};
    use serde_json::{Value, json};
    use tokio::sync::mpsc::{UnboundedReceiver, UnboundedSender, unbounded_channel};

    const DEFAULT_CHROME: &str = "/Applications/Google Chrome.app/Contents/MacOS/Google Chrome";

    /// A test page: an animation (frame rate), a text field and a button (input, focus, IME, clipboard).
    const PAGE: &str = "data:text/html,<title>SP7</title><body style='font:16px system-ui;margin:16px'>\
<canvas id=c width=320 height=120></canvas><br><input id=t size=40 autofocus placeholder='type here'> \
<button onclick=\"this.textContent='clicked '+(++window.n||(window.n=1))\">click me</button>\
<textarea id=a rows=4 cols=50></textarea><div style='height:2000px'>scroll</div>\
<script>let n=0;const x=c.getContext('2d');(function f(){x.fillStyle='hsl('+(n++%25360)+',80%25,60%25)';\
x.fillRect(0,0,320,120);requestAnimationFrame(f)})()</script>";

    /// What the UI asks the CDP thread to do.
    enum ToCdp {
        Key(Value),
        Mouse(DispatchMouseParams),
        Text(String),
        Compose(String),
        Resize { width: u32, height: u32, scale: f64 },
        PopOut,
        PopIn,
        Close,
    }

    /// What the CDP thread tells the UI.
    enum ToUi {
        Frame(BrowserFrame),
        Status(String),
        Closed,
    }

    // ---- Transport: the CdpTransport idea (plan B1). Both carry one JSON message at a time. ----

    enum Out {
        /// `--remote-debugging-pipe`: commands on the child's fd 3, NUL-terminated.
        Pipe(std::io::PipeWriter),
        Ws(
            futures::stream::SplitSink<
                tokio_tungstenite::WebSocketStream<
                    tokio_tungstenite::MaybeTlsStream<tokio::net::TcpStream>,
                >,
                tokio_tungstenite::tungstenite::Message,
            >,
        ),
    }

    struct Link {
        out: Out,
        inbox: UnboundedReceiver<String>,
    }

    impl Link {
        async fn send(&mut self, text: String) -> Result<(), String> {
            match &mut self.out {
                Out::Pipe(pipe) => {
                    let mut bytes = text.into_bytes();
                    bytes.push(0);
                    pipe.write_all(&bytes).map_err(|e| e.to_string())
                }
                Out::Ws(sink) => sink
                    .send(tokio_tungstenite::tungstenite::Message::text(text))
                    .await
                    .map_err(|e| e.to_string()),
            }
        }
    }

    struct Cdp {
        link: Link,
        next: u64,
        session: Option<String>,
        target: String,
        ui: async_channel::Sender<ToUi>,
        sequence: u64,
    }

    impl Cdp {
        async fn post(&mut self, method: &str, params: Value, page: bool) -> Result<u64, String> {
            self.next += 1;
            let mut message = json!({"id": self.next, "method": method, "params": params});
            if page && let Some(session) = &self.session {
                message["sessionId"] = json!(session);
            }
            self.link.send(message.to_string()).await?;
            Ok(self.next)
        }

        /// One command and its reply; events that arrive meanwhile are handled.
        async fn raw(&mut self, method: &str, params: Value, page: bool) -> Result<Value, String> {
            let id = self.post(method, params, page).await?;
            loop {
                let text = self
                    .link
                    .inbox
                    .recv()
                    .await
                    .ok_or("the browser went away")?;
                let message: Value = serde_json::from_str(&text).map_err(|e| e.to_string())?;
                if message["id"].as_u64() == Some(id) {
                    if let Some(error) = message.get("error") {
                        return Err(format!("{method}: {error}"));
                    }
                    return Ok(message["result"].clone());
                }
                self.event(message).await;
            }
        }

        /// The typed call the engine already uses on Windows, over this transport.
        async fn call<M: Method>(&mut self, params: &M::Params) -> Result<M::Reply, String> {
            let params = serde_json::to_value(params).map_err(|e| e.to_string())?;
            let reply = self.raw(M::NAME, params, true).await?;
            serde_json::from_value(reply).map_err(|e| format!("{}: {e}", M::NAME))
        }

        async fn event(&mut self, message: Value) {
            if message["method"] != "Page.screencastFrame" {
                return;
            }
            let Ok(frame) = serde_json::from_value::<ScreencastFrame>(message["params"].clone())
            else {
                return;
            };
            if let Some(session_id) = frame.session_id {
                let ack = serde_json::to_value(AckParams { session_id }).unwrap_or_default();
                // The reply is not awaited: an unknown id is ignored by `raw`.
                let _ = self.post(PageScreencastFrameAck::NAME, ack, true).await;
            }
            if let Some(valid) = validate(&frame) {
                self.sequence += 1;
                let _ = self.ui.try_send(ToUi::Frame(BrowserFrame {
                    data: valid.data,
                    mime: FrameMime::Jpeg,
                    width: valid.width,
                    height: valid.height,
                    sequence: self.sequence,
                    viewport_width: Some(valid.device_width),
                    viewport_height: Some(valid.device_height),
                    page_id: None,
                    viewport_revision: None,
                    stream_id: None,
                    control_epoch: None,
                    private_epoch: None,
                }));
            }
        }

        async fn window(&mut self, bounds: Value) -> Result<(), String> {
            let found = self
                .raw(
                    "Browser.getWindowForTarget",
                    json!({"targetId": self.target}),
                    false,
                )
                .await?;
            let id = found["windowId"].clone();
            self.raw(
                "Browser.setWindowBounds",
                json!({"windowId": id, "bounds": bounds}),
                false,
            )
            .await
            .map(|_| ())
        }
    }

    fn status(ui: &async_channel::Sender<ToUi>, text: impl Into<String>) {
        let text = text.into();
        println!("SP7 {text}");
        let _ = ui.try_send(ToUi::Status(text));
    }

    /// Chrome's flags. A non-default `--user-data-dir` is what Chrome 136+ requires for remote debugging at all.
    fn flags(profile: &std::path::Path, pipe: bool, headless: bool) -> Vec<String> {
        let mut flags = vec![
            format!("--user-data-dir={}", profile.display()),
            if pipe {
                "--remote-debugging-pipe".to_string()
            } else {
                "--remote-debugging-port=0".to_string()
            },
            "--no-first-run".into(),
            "--no-default-browser-check".into(),
            "--disable-background-timer-throttling".into(),
            "--disable-backgrounding-occluded-windows".into(),
            "--disable-renderer-backgrounding".into(),
            "--window-size=1280,800".into(),
        ];
        if headless {
            flags.push("--headless=new".into());
        }
        flags.push("about:blank".into());
        flags
    }

    /// Starts Chrome and connects to it.
    async fn launch(
        chrome: &str,
        profile: &std::path::Path,
        pipe: bool,
        headless: bool,
    ) -> Result<(Child, Link), String> {
        let mut command = Command::new(chrome);
        command
            .args(flags(profile, pipe, headless))
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null());
        if !pipe {
            let child = command
                .spawn()
                .map_err(|e| format!("start {chrome}: {e}"))?;
            let port_file = profile.join("DevToolsActivePort");
            let mut text = String::new();
            for _ in 0..200 {
                if let Ok(read) = std::fs::read_to_string(&port_file)
                    && read.lines().count() >= 2
                {
                    text = read;
                    break;
                }
                tokio::time::sleep(Duration::from_millis(25)).await;
            }
            let mut lines = text.lines();
            let (Some(port), Some(path)) = (lines.next(), lines.next()) else {
                return Err("no DevToolsActivePort after 5 s".into());
            };
            let url = format!("ws://127.0.0.1:{port}{path}");
            let (socket, _) = tokio_tungstenite::connect_async(url)
                .await
                .map_err(|e| e.to_string())?;
            let (sink, mut stream) = socket.split();
            let (tx, inbox) = unbounded_channel();
            tokio::spawn(async move {
                while let Some(Ok(message)) = stream.next().await {
                    if let tokio_tungstenite::tungstenite::Message::Text(text) = message
                        && tx.send(text.as_str().to_owned()).is_err()
                    {
                        break;
                    }
                }
            });
            return Ok((
                child,
                Link {
                    out: Out::Ws(sink),
                    inbox,
                },
            ));
        }
        // Pipe mode: our ends close on exec (std pipes are CLOEXEC); Chrome gets its ends as fd 3 and 4.
        let (command_read, command_write) = std::io::pipe().map_err(|e| e.to_string())?;
        let (reply_read, reply_write) = std::io::pipe().map_err(|e| e.to_string())?;
        let (theirs_in, theirs_out) = (command_read.as_raw_fd(), reply_write.as_raw_fd());
        let hook = move || {
            // SAFETY: only async-signal-safe libc calls, between fork and exec. Copies above fd 10 first, so moving
            // them to 3 and 4 never overwrites the other.
            let moved = unsafe {
                let high_in = libc::fcntl(theirs_in, libc::F_DUPFD, 10);
                let high_out = libc::fcntl(theirs_out, libc::F_DUPFD, 10);
                high_in >= 0
                    && high_out >= 0
                    && libc::dup2(high_in, 3) >= 0
                    && libc::dup2(high_out, 4) >= 0
            };
            if moved {
                Ok(())
            } else {
                Err(std::io::Error::last_os_error())
            }
        };
        // SAFETY: the hook only calls async-signal-safe functions.
        unsafe {
            command.pre_exec(hook);
        }
        let child = command
            .spawn()
            .map_err(|e| format!("start {chrome}: {e}"))?;
        drop((command_read, reply_write));
        let (tx, inbox) = unbounded_channel();
        std::thread::spawn(move || {
            let mut reader = reply_read;
            let mut buffer = Vec::new();
            let mut chunk = [0u8; 65536];
            while let Ok(read) = reader.read(&mut chunk) {
                if read == 0 {
                    break;
                }
                buffer.extend_from_slice(chunk.get(..read).unwrap_or_default());
                while let Some(end) = buffer.iter().position(|b| *b == 0) {
                    let message: Vec<u8> = buffer.drain(..=end).collect();
                    let text = String::from_utf8_lossy(message.get(..end).unwrap_or_default());
                    if tx.send(text.into_owned()).is_err() {
                        return;
                    }
                }
            }
        });
        Ok((
            child,
            Link {
                out: Out::Pipe(command_write),
                inbox,
            },
        ))
    }

    async fn cdp_main(
        url: String,
        mut commands: UnboundedReceiver<ToCdp>,
        ui: async_channel::Sender<ToUi>,
    ) -> Result<(), String> {
        let chrome = std::env::var("SP7_CHROME").unwrap_or_else(|_| DEFAULT_CHROME.into());
        let pipe = std::env::var("SP7_TRANSPORT").as_deref() != Ok("port");
        let mode = std::env::var("SP7_WINDOW").unwrap_or_else(|_| "minimized".into());
        let headless = mode == "headless";
        let profile = tempfile::Builder::new()
            .prefix("sp7-profile-")
            .tempdir()
            .map_err(|e| e.to_string())?;
        status(&ui, format!("profile {}", profile.path().display()));
        let started = Instant::now();
        let (mut child, link) = launch(&chrome, profile.path(), pipe, headless).await?;
        let mut cdp = Cdp {
            link,
            next: 0,
            session: None,
            target: String::new(),
            ui: ui.clone(),
            sequence: 0,
        };
        let version = cdp.raw("Browser.getVersion", json!({}), false).await?;
        let version_text = version["product"].as_str().unwrap_or("?").to_string();
        let created = cdp
            .raw("Target.createTarget", json!({"url": "about:blank"}), false)
            .await?;
        cdp.target = created["targetId"].as_str().unwrap_or_default().to_string();
        let attached = cdp
            .raw(
                "Target.attachToTarget",
                json!({"targetId": cdp.target, "flatten": true}),
                false,
            )
            .await?;
        cdp.session = attached["sessionId"].as_str().map(str::to_string);
        status(
            &ui,
            format!(
                "{version_text} over {}, attached in {} ms, window {mode}",
                if pipe { "pipe" } else { "port" },
                started.elapsed().as_millis()
            ),
        );
        cdp.raw("Page.enable", json!({}), true).await?;
        cdp.raw("Page.navigate", json!({"url": url}), true).await?;
        if !headless {
            let bounds = match mode.as_str() {
                "normal" => json!({"windowState": "normal"}),
                "offscreen" => json!({"left": -3000, "top": 0}),
                _ => json!({"windowState": "minimized"}),
            };
            if let Err(error) = cdp.window(bounds).await {
                status(&ui, format!("window: {error}"));
            }
        }
        cdp.call::<PageStartScreencast>(&SCREENCAST).await?;
        let mut size = None;
        loop {
            tokio::select! {
                command = commands.recv() => {
                    let Some(command) = command else { break };
                    let result = match command {
                        ToCdp::Key(params) => cdp.raw("Input.dispatchKeyEvent", params, true).await.map(|_| ()),
                        ToCdp::Mouse(params) => {
                            let params = serde_json::to_value(params).map_err(|e| e.to_string())?;
                            cdp.raw("Input.dispatchMouseEvent", params, true).await.map(|_| ())
                        }
                        ToCdp::Text(text) => cdp.call::<InputInsertText>(&InsertTextParams { text }).await.map(|_| ()),
                        ToCdp::Compose(text) => {
                            let end = text.encode_utf16().count();
                            cdp.raw("Input.imeSetComposition", json!({"text": text, "selectionStart": end, "selectionEnd": end}), true)
                                .await
                                .map(|_| ())
                        }
                        ToCdp::Resize { width, height, scale } => {
                            let params = SetDeviceMetricsParams { width, height, device_scale_factor: scale, mobile: false };
                            size = Some(params.clone());
                            cdp.call::<EmulationSetDeviceMetricsOverride>(&params).await.map(|_| ())
                        }
                        ToCdp::PopOut => {
                            let _ = cdp.call::<EmulationClearDeviceMetricsOverride>(&NoParams {}).await;
                            let _ = cdp.window(json!({"windowState": "normal"})).await;
                            let _ = cdp.window(json!({"left": 80, "top": 80, "width": 1280, "height": 800})).await;
                            let _ = cdp.raw("Target.activateTarget", json!({"targetId": cdp.target}), false).await;
                            let raised = cdp.raw("Page.bringToFront", json!({}), true).await.map(|_| ());
                            status(&ui, "popped out to Chrome");
                            raised
                        }
                        ToCdp::PopIn => {
                            let _ = cdp.window(json!({"windowState": "minimized"})).await;
                            if let Some(params) = size.clone() {
                                let _ = cdp.call::<EmulationSetDeviceMetricsOverride>(&params).await;
                            }
                            status(&ui, "back in the panel");
                            Ok(())
                        }
                        ToCdp::Close => break,
                    };
                    if let Err(error) = result {
                        status(&ui, error);
                    }
                }
                message = cdp.link.inbox.recv() => {
                    let Some(text) = message else {
                        status(&ui, "the browser closed its connection");
                        break;
                    };
                    if let Ok(message) = serde_json::from_str::<Value>(&text) {
                        cdp.event(message).await;
                    }
                }
            }
        }
        // Shutdown: Browser.close, then the main process must exit and nothing may run on this profile.
        let closing = Instant::now();
        let _ = cdp.post("Browser.close", json!({}), false).await;
        let mut exited = None;
        while closing.elapsed() < Duration::from_secs(10) {
            if let Ok(Some(code)) = child.try_wait() {
                exited = Some(code);
                break;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        if exited.is_none() {
            let _ = child.kill();
        }
        tokio::time::sleep(Duration::from_millis(500)).await;
        let leftovers = Command::new("pgrep")
            .args(["-f", &profile.path().display().to_string()])
            .output()
            .map(|out| String::from_utf8_lossy(&out.stdout).lines().count())
            .unwrap_or(usize::MAX);
        status(
            &ui,
            format!(
                "shutdown: exited {:?} after {} ms, leftover processes {leftovers}",
                exited,
                closing.elapsed().as_millis()
            ),
        );
        Ok(())
    }

    // ---- The panel ----

    #[derive(Default)]
    struct Stats {
        /// Frame sequence -> when it arrived.
        arrived: HashMap<u64, Instant>,
        /// The last input sent and whether a drawn frame has answered it.
        input: Option<(Instant, bool)>,
        latencies: Vec<f64>,
        received: u32,
        drawn: u32,
    }

    struct Panel {
        focus: FocusHandle,
        cdp: UnboundedSender<ToCdp>,
        picture: RemotePicture,
        latest: Option<BrowserFrame>,
        viewport: Rc<Cell<Bounds<Pixels>>>,
        stats: Rc<RefCell<Stats>>,
        line: SharedString,
        status: SharedString,
        marked: Option<Range<usize>>,
        buttons: u32,
        closing: bool,
    }

    fn modifiers(m: &Modifiers) -> u32 {
        u32::from(m.alt)
            | (u32::from(m.control) << 1)
            | (u32::from(m.platform) << 2)
            | (u32::from(m.shift) << 3)
    }

    /// GPUI's key name as a DOM key.
    fn dom_key(keystroke: &Keystroke) -> Option<String> {
        let named = match keystroke.key.as_str() {
            "enter" => "Enter",
            "backspace" => "Backspace",
            "delete" => "Delete",
            "tab" => "Tab",
            "escape" => "Escape",
            "left" => "ArrowLeft",
            "right" => "ArrowRight",
            "up" => "ArrowUp",
            "down" => "ArrowDown",
            "home" => "Home",
            "end" => "End",
            "pageup" => "PageUp",
            "pagedown" => "PageDown",
            "space" => " ",
            _ => "",
        };
        if !named.is_empty() {
            return Some(named.into());
        }
        match &keystroke.key_char {
            Some(c) if c.chars().count() == 1 && !c.chars().any(char::is_control) => {
                Some(c.clone())
            }
            _ if keystroke.key.chars().count() == 1 => Some(keystroke.key.clone()),
            _ => None,
        }
    }

    /// Cmd shortcuts Chrome only performs when told the editing command (a synthetic Cmd+key types nothing on macOS).
    fn command(keystroke: &Keystroke) -> Option<&'static str> {
        match (keystroke.key.as_str(), keystroke.modifiers.shift) {
            ("a", _) => Some("selectAll"),
            ("c", _) => Some("copy"),
            ("v", _) => Some("paste"),
            ("x", _) => Some("cut"),
            ("z", false) => Some("undo"),
            ("z", true) => Some("redo"),
            _ => None,
        }
    }

    fn percentile(sorted: &[f64], p: f64) -> f64 {
        let index = ((sorted.len().saturating_sub(1)) as f64 * p).round() as usize;
        sorted.get(index).copied().unwrap_or(f64::NAN)
    }

    impl Panel {
        fn send(&self, command: ToCdp) {
            let _ = self.cdp.send(command);
        }

        fn mark_input(&self) {
            self.stats.borrow_mut().input = Some((Instant::now(), false));
        }

        /// A point in the panel as a CSS pixel on the page, through the frame's letterbox.
        fn page_point(&self, position: gpui::Point<Pixels>) -> (f64, f64) {
            let bounds = self.viewport.get();
            let (bw, bh) = (
                f64::from(f32::from(bounds.size.width)),
                f64::from(f32::from(bounds.size.height)),
            );
            let (x, y) = (
                f64::from(f32::from(position.x - bounds.origin.x)),
                f64::from(f32::from(position.y - bounds.origin.y)),
            );
            let Some(frame) = &self.latest else {
                return (x, y);
            };
            let (pw, ph) = (
                f64::from(frame.viewport_width.unwrap_or(frame.width).max(1)),
                f64::from(frame.viewport_height.unwrap_or(frame.height).max(1)),
            );
            let scale = (bw / pw).min(bh / ph).max(f64::EPSILON);
            let (ox, oy) = ((bw - pw * scale) / 2.0, (bh - ph * scale) / 2.0);
            ((x - ox) / scale, (y - oy) / scale)
        }

        fn mouse(
            &mut self,
            kind: MouseEventType,
            position: gpui::Point<Pixels>,
            button: PointerButton,
            mods: &Modifiers,
            clicks: usize,
        ) {
            let (x, y) = self.page_point(position);
            self.send(ToCdp::Mouse(DispatchMouseParams {
                kind,
                x,
                y,
                modifiers: modifiers(mods),
                button,
                buttons: self.buttons,
                click_count: u32::try_from(clicks).unwrap_or(1),
                delta_x: None,
                delta_y: None,
            }));
        }

        fn tick(&mut self, seconds: u32) {
            let mut stats = self.stats.borrow_mut();
            let mut sorted = stats.latencies.clone();
            sorted.sort_by(f64::total_cmp);
            self.line = format!(
                "recv {} fps · drawn {} fps · input→painted median {:.1} ms p95 {:.1} ms (n={})",
                stats.received / seconds.max(1),
                stats.drawn / seconds.max(1),
                percentile(&sorted, 0.5),
                percentile(&sorted, 0.95),
                sorted.len()
            )
            .into();
            println!("SP7 {}", self.line);
            stats.received = 0;
            stats.drawn = 0;
        }
    }

    impl EntityInputHandler for Panel {
        fn text_for_range(
            &mut self,
            _: Range<usize>,
            _: &mut Option<Range<usize>>,
            _: &mut Window,
            _: &mut Context<Self>,
        ) -> Option<String> {
            None
        }

        fn selected_text_range(
            &mut self,
            _: bool,
            _: &mut Window,
            _: &mut Context<Self>,
        ) -> Option<UTF16Selection> {
            let end = self.marked.as_ref().map_or(0, |range| range.end);
            Some(UTF16Selection {
                range: end..end,
                reversed: false,
            })
        }

        fn marked_text_range(&self, _: &mut Window, _: &mut Context<Self>) -> Option<Range<usize>> {
            self.marked.clone()
        }

        fn unmark_text(&mut self, _: &mut Window, _: &mut Context<Self>) {
            self.marked = None;
        }

        /// Committed text (an IME's result, or any text the system inserts): typed into the page's focused field.
        fn replace_text_in_range(
            &mut self,
            _: Option<Range<usize>>,
            text: &str,
            _: &mut Window,
            _: &mut Context<Self>,
        ) {
            self.marked = None;
            self.mark_input();
            self.send(ToCdp::Text(text.to_string()));
        }

        /// An IME composition in progress: shown in the page, uncommitted.
        fn replace_and_mark_text_in_range(
            &mut self,
            _: Option<Range<usize>>,
            text: &str,
            _: Option<Range<usize>>,
            _: &mut Window,
            _: &mut Context<Self>,
        ) {
            let length = text.encode_utf16().count();
            self.marked = (length > 0).then_some(0..length);
            self.mark_input();
            self.send(ToCdp::Compose(text.to_string()));
        }

        fn bounds_for_range(
            &mut self,
            _: Range<usize>,
            element: Bounds<Pixels>,
            _: &mut Window,
            _: &mut Context<Self>,
        ) -> Option<Bounds<Pixels>> {
            // Where the candidate window goes: the page's caret is not known here (B3 asks the page for it).
            Some(Bounds::new(element.origin, size(px(1.), px(20.))))
        }

        fn character_index_for_point(
            &mut self,
            _: gpui::Point<Pixels>,
            _: &mut Window,
            _: &mut Context<Self>,
        ) -> Option<usize> {
            None
        }
    }

    impl Render for Panel {
        fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
            self.picture.take(self.latest.as_ref(), false, window, cx);
            let stats = self.stats.clone();
            let picture = self.picture.element(move |frame, _, _| {
                let mut stats = stats.borrow_mut();
                stats.drawn += 1;
                let arrived = stats.arrived.remove(&frame.sequence);
                if let (Some(arrived), Some((sent, false))) = (arrived, stats.input)
                    && arrived >= sent
                {
                    stats.latencies.push(sent.elapsed().as_secs_f64() * 1000.0);
                    stats.input = Some((sent, true));
                }
            });
            let (viewport, cdp, entity, focus) = (
                self.viewport.clone(),
                self.cdp.clone(),
                cx.entity(),
                self.focus.clone(),
            );
            let button = |label: &'static str| {
                div()
                    .px_2()
                    .py_1()
                    .rounded_md()
                    .bg(rgb(0xe8e8ec))
                    .cursor_pointer()
                    .child(label)
            };
            div()
                .size_full()
                .flex()
                .flex_col()
                .bg(rgb(0xffffff))
                .text_color(rgb(0x1c1c1e))
                .font_family(".SystemUIFont")
                .text_sm()
                .child(
                    div()
                        .flex()
                        .gap_2()
                        .p_2()
                        .items_center()
                        .child(button("Pop out to Chrome").on_mouse_down(
                            MouseButton::Left,
                            cx.listener(|this, _, _, _| this.send(ToCdp::PopOut)),
                        ))
                        .child(button("Back to panel").on_mouse_down(
                            MouseButton::Left,
                            cx.listener(|this, _, window, cx| {
                                this.send(ToCdp::PopIn);
                                this.focus.focus(window, cx);
                            }),
                        ))
                        .child(div().flex_1().child(self.line.clone()))
                        .child(self.status.clone()),
                )
                .child(
                    div()
                        .id("viewport")
                        .flex_1()
                        .relative()
                        .overflow_hidden()
                        .bg(rgb(0xf2f2f5))
                        .track_focus(&self.focus)
                        .on_mouse_down(
                            MouseButton::Left,
                            cx.listener(|this, event: &MouseDownEvent, window, cx| {
                                this.focus.focus(window, cx);
                                this.buttons = 1;
                                this.mark_input();
                                this.mouse(
                                    MouseEventType::MousePressed,
                                    event.position,
                                    PointerButton::Left,
                                    &event.modifiers,
                                    event.click_count,
                                );
                            }),
                        )
                        .on_mouse_up(
                            MouseButton::Left,
                            cx.listener(|this, event: &MouseUpEvent, _, _| {
                                this.buttons = 0;
                                this.mouse(
                                    MouseEventType::MouseReleased,
                                    event.position,
                                    PointerButton::Left,
                                    &event.modifiers,
                                    event.click_count,
                                );
                            }),
                        )
                        .on_mouse_move(cx.listener(|this, event: &MouseMoveEvent, _, _| {
                            this.mouse(
                                MouseEventType::MouseMoved,
                                event.position,
                                PointerButton::None,
                                &event.modifiers,
                                0,
                            );
                        }))
                        .on_scroll(cx.listener(|this, event: &ScrollEvent, _, _| {
                            let delta = event.delta.pixel_delta(px(16.));
                            let (x, y) = this.page_point(event.position);
                            this.mark_input();
                            this.send(ToCdp::Mouse(DispatchMouseParams {
                                kind: MouseEventType::MouseWheel,
                                x,
                                y,
                                modifiers: modifiers(&event.modifiers),
                                button: PointerButton::None,
                                buttons: 0,
                                click_count: 0,
                                delta_x: Some(-f64::from(f32::from(delta.x))),
                                delta_y: Some(-f64::from(f32::from(delta.y))),
                            }));
                        }))
                        .on_key_down(cx.listener(|this, event: &KeyDownEvent, _, cx| {
                            let keystroke = &event.keystroke;
                            if keystroke.modifiers.platform {
                                // Cmd+Q, Cmd+W and the rest stay the app's.
                                let Some(name) = command(keystroke) else {
                                    return;
                                };
                                let mut params = serde_json::to_value(key_event(
                                    &keystroke.key,
                                    KeyAction::Down,
                                    modifiers(&keystroke.modifiers),
                                ))
                                .unwrap_or_default();
                                params["commands"] = json!([name]);
                                this.mark_input();
                                this.send(ToCdp::Key(params));
                                cx.stop_propagation();
                                return;
                            }
                            let Some(key) = dom_key(keystroke) else {
                                return;
                            };
                            this.mark_input();
                            this.send(ToCdp::Key(
                                serde_json::to_value(key_event(
                                    &key,
                                    KeyAction::Down,
                                    modifiers(&keystroke.modifiers),
                                ))
                                .unwrap_or_default(),
                            ));
                            cx.stop_propagation();
                        }))
                        .on_key_up(cx.listener(|this, event: &KeyUpEvent, _, _| {
                            let keystroke = &event.keystroke;
                            if let Some(key) = dom_key(keystroke) {
                                this.send(ToCdp::Key(
                                    serde_json::to_value(key_event(
                                        &key,
                                        KeyAction::Up,
                                        modifiers(&keystroke.modifiers),
                                    ))
                                    .unwrap_or_default(),
                                ));
                            }
                        }))
                        .child(
                            canvas(
                                move |bounds, window, _| {
                                    if viewport.get() != bounds {
                                        viewport.set(bounds);
                                        let _ = cdp.send(ToCdp::Resize {
                                            width: f32::from(bounds.size.width).round() as u32,
                                            height: f32::from(bounds.size.height).round() as u32,
                                            scale: f64::from(window.scale_factor()),
                                        });
                                    }
                                },
                                move |bounds, (), window, cx| {
                                    window.handle_input(
                                        &focus,
                                        ElementInputHandler::new(bounds, entity),
                                        cx,
                                    );
                                },
                            )
                            .absolute()
                            .size_full(),
                        )
                        .children(picture),
                )
        }
    }

    pub fn run() {
        let url = std::env::args().nth(1).unwrap_or_else(|| PAGE.to_string());
        let (to_cdp, from_ui) = unbounded_channel();
        let (to_ui, from_cdp) = async_channel::bounded(4);
        let ui = to_ui.clone();
        std::thread::spawn(move || {
            let runtime = tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build();
            let result = match runtime {
                Ok(runtime) => runtime.block_on(cdp_main(url, from_ui, ui.clone())),
                Err(error) => Err(error.to_string()),
            };
            if let Err(error) = result {
                status(&ui, format!("error: {error}"));
            }
            let _ = ui.send_blocking(ToUi::Closed);
        });
        gpui_kit::application().run(move |cx: &mut App| {
            gpui_kit::init(cx);
            let options = WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(Bounds::centered(
                    None,
                    size(px(1100.), px(760.)),
                    cx,
                ))),
                titlebar: Some(TitlebarOptions {
                    title: Some("SP7 agent browser".into()),
                    ..Default::default()
                }),
                ..Default::default()
            };
            let opened = cx.open_window(options, move |window, cx| {
                cx.new(|cx: &mut Context<Panel>| {
                    let focus = cx.focus_handle();
                    focus.focus(window, cx);
                    let close = to_cdp.clone();
                    let entity = cx.entity().downgrade();
                    window.on_window_should_close(cx, move |_, cx| {
                        // Closing the agent: Chrome is closed first, and the app quits once it is gone.
                        let first = entity
                            .update(cx, |panel, _| !std::mem::replace(&mut panel.closing, true))
                            .unwrap_or(true);
                        if first {
                            let _ = close.send(ToCdp::Close);
                        }
                        false
                    });
                    let frames = from_cdp.clone();
                    cx.spawn(async move |this, cx| {
                        while let Ok(message) = frames.recv().await {
                            let closed = matches!(message, ToUi::Closed);
                            let alive = this.update(cx, |panel, cx| {
                                match message {
                                    ToUi::Frame(frame) => {
                                        let mut stats = panel.stats.borrow_mut();
                                        stats.received += 1;
                                        stats.arrived.insert(frame.sequence, Instant::now());
                                        if stats.arrived.len() > 120 {
                                            let oldest = frame.sequence.saturating_sub(120);
                                            stats.arrived.retain(|sequence, _| *sequence > oldest);
                                        }
                                        drop(stats);
                                        panel.latest = Some(frame);
                                    }
                                    ToUi::Status(text) => panel.status = text.into(),
                                    ToUi::Closed => {}
                                }
                                cx.notify();
                            });
                            if closed {
                                cx.update(|cx| cx.quit());
                                break;
                            }
                            if alive.is_err() {
                                break;
                            }
                        }
                    })
                    .detach();
                    cx.spawn(async move |this, cx| {
                        let mut elapsed = 0;
                        loop {
                            cx.background_executor().timer(Duration::from_secs(1)).await;
                            elapsed += 1;
                            let report = elapsed % 5 == 0;
                            if this
                                .update(cx, |panel, cx| {
                                    if report {
                                        panel.tick(5);
                                    }
                                    cx.notify();
                                })
                                .is_err()
                            {
                                break;
                            }
                        }
                    })
                    .detach();
                    Panel {
                        focus,
                        cdp: to_cdp.clone(),
                        picture: RemotePicture::default(),
                        latest: None,
                        viewport: Rc::default(),
                        stats: Rc::default(),
                        line: "waiting for frames".into(),
                        status: SharedString::default(),
                        marked: None,
                        buttons: 0,
                        closing: false,
                    }
                })
            });
            if let Err(error) = opened {
                println!("SP7 error: no window: {error}");
                cx.quit();
            }
            cx.activate(true);
        });
    }
}
