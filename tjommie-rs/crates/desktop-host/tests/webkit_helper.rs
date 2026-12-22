//! The Mac agent browser's helper, end to end (plan B1): a page opens in the helper, navigates, evaluates, takes
//! clicks, typing, Cmd shortcuts, hover and a pointer drag (all trusted), and a snapshot; closed pages leave no
//! WebContent process behind; a `kill -9` of the helper fails the running call cleanly and brings the page back at its
//! last address, still signed in; hiding a private call flips the engine choice; the drag probe's verdict.
//!
//! With an installed Google Chrome, the same tools also run on the Chrome engine (plan B4), and closing its last page
//! leaves no Chrome process behind.
//!
//! They need a Mac with a window server, so they only run with `TJOMMIE_WEBKIT_IT=1` (the dedicated CI job and the
//! Duet run); otherwise each returns at once.
#![cfg(target_os = "macos")]
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::indexing_slicing)]

use std::future::Future;
use std::io::{BufRead as _, BufReader, Write as _};
use std::net::TcpListener;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::Once;
use std::time::{Duration, Instant};

use desktop_host::browser::engine::{Engine, EngineConfig, TabHandle};
use desktop_host::browser::engine_select::{self, Forced, Selected};
use desktop_host::browser::webkit::client::{EXE_ENV, RESTARTED};
use desktop_host::browser::webkit::spi::HIDE_ENV;
use desktop_host::browser::webkit::wire::SpiReport;
use desktop_host::browser::{BotIdentity, ParentWindow};
use futures::executor::LocalPool;
use futures::task::LocalSpawnExt as _;
use serde_json::{Value, json};

const HELPER: &str = env!("CARGO_BIN_EXE_tjommie-browser-helper");

fn enabled() -> bool {
    let on = std::env::var("TJOMMIE_WEBKIT_IT").is_ok_and(|value| value == "1");
    if !on {
        eprintln!("skipped: set TJOMMIE_WEBKIT_IT=1 on a Mac to run the WebKit helper tests");
    }
    on
}

static ENV: Once = Once::new();

/// Points the engine at the helper this build made and switches the engine on, once, before any test reads them.
fn setup_env() {
    ENV.call_once(|| {
        // SAFETY: every test calls this first, so no other thread reads the environment while it is written.
        unsafe {
            std::env::set_var(EXE_ENV, HELPER);
            std::env::set_var("TJOMMIE_BROWSER_ENGINE", "webkit");
        }
    });
}

/// The installed Chrome for the Chrome engine tests, or `None` (and a note) when they cannot run.
fn chrome_enabled() -> Option<PathBuf> {
    if !enabled() {
        return None;
    }
    let chrome = engine_select::installed_chrome();
    if chrome.is_none() {
        eprintln!("skipped: Google Chrome is not installed");
    }
    chrome
}

fn bot(id: &str) -> BotIdentity {
    BotIdentity {
        id: id.to_owned(),
        name: id.to_owned(),
        home_folder: String::new(),
        project_folder: None,
    }
}

/// Runs `test` with a fresh engine on a local executor that also runs the engine's own tasks.
fn with_engine<F: Future<Output = ()>>(test: impl FnOnce(Rc<Engine>) -> F) {
    with_engine_on("webkit", test);
}

/// [`with_engine`] on the engine `TJOMMIE_BROWSER_ENGINE` names (`webkit` or `chrome`).
fn with_engine_on<F: Future<Output = ()>>(kind: &str, test: impl FnOnce(Rc<Engine>) -> F) {
    setup_env();
    // SAFETY: the job runs these tests one at a time (`--test-threads=1`), so no other thread reads the environment
    // while it is written; the engine reads it only in `Engine::new` below.
    unsafe {
        std::env::set_var("TJOMMIE_BROWSER_ENGINE", kind);
    }
    let root = desktop_host::owner_safety::test_root().unwrap();
    let data = root.path().join("data");
    std::fs::create_dir_all(data.join("webview2")).unwrap();
    let mut pool = LocalPool::new();
    let spawner = pool.spawner();
    let mut config = EngineConfig::new(
        ParentWindow,
        data.join("webview2"),
        desktop_host::identity::E2E,
    );
    config.spawn = Some(Rc::new(move |task| {
        let _ = spawner.spawn_local(task);
    }));
    let (events, _events_out) = async_channel::unbounded();
    let (notify, _notify_out) = async_channel::unbounded();
    let engine = Engine::new(config, events, notify).unwrap();
    pool.run_until(async move {
        test(engine.clone()).await;
        engine.close_all().await.unwrap();
        engine
            .tick(Instant::now() + Duration::from_secs(3600))
            .await;
    });
}

async fn evaluate(tab: &TabHandle, expression: &str) -> Value {
    let params = json!({ "expression": expression, "returnByValue": true, "awaitPromise": true });
    let reply = tab
        .call("Runtime.evaluate", &params.to_string())
        .await
        .unwrap();
    let reply: Value = serde_json::from_str(&reply).unwrap();
    reply
        .pointer("/result/value")
        .cloned()
        .unwrap_or(Value::Null)
}

async fn input(tab: &TabHandle, method: &str, params: Value) {
    tab.call(method, &params.to_string()).await.unwrap();
}

async fn mouse(tab: &TabHandle, kind: &str, x: f64, y: f64, buttons: u32) {
    let params = json!({ "type": kind, "x": x, "y": y, "button": "left", "buttons": buttons, "clickCount": 1 });
    input(tab, "Input.dispatchMouseEvent", params).await;
}

async fn pause(engine: &Engine, ms: u64) {
    engine.sleep(Duration::from_millis(ms)).await;
}

/// The input fixture: a text field, a button, a hover box and a pointer-drag box; every event is logged as
/// `{type, trusted, buttons}` in `window.__log`.
const FIXTURE: &str = r#"(() => {
  document.body.style.margin = '0';
  document.body.innerHTML = '<input id="field" style="position:absolute;left:10px;top:10px;width:200px;height:30px">'
    + '<button id="button" style="position:absolute;left:10px;top:60px;width:100px;height:30px">go</button>'
    + '<div id="hover" style="position:absolute;left:10px;top:110px;width:100px;height:50px"></div>'
    + '<div id="drag" style="position:absolute;left:10px;top:180px;width:300px;height:100px"></div>'
    + '<style>#hover:hover { outline: 3px solid red }</style>';
  window.__log = [];
  for (const type of ['click', 'input', 'keydown', 'mouseover', 'pointermove', 'pointerdown', 'pointerup']) {
    document.addEventListener(type, (event) => window.__log.push({ type, id: event.target.id, trusted: event.isTrusted, buttons: event.buttons ?? 0 }), true);
  }
  return true;
})()"#;

#[test]
fn a_tool_page_opens_navigates_evaluates_takes_trusted_input_and_a_snapshot() {
    if !enabled() {
        return;
    }
    with_engine(|engine| async move {
        let guard = engine.begin_tool(&bot("it-input")).await.unwrap();
        let tab = guard.tab().unwrap();
        assert!(tab.navigate("about:blank").await.unwrap());
        // The helper said hello, so the run's engine is picked (B4) and full WebKit has no panel notice.
        assert_eq!(engine.choice(), Some(Selected::WebKit));
        assert_eq!(engine.notice(), None);
        assert_eq!(evaluate(&tab, "1 + 1").await, json!(2));
        assert_eq!(evaluate(&tab, FIXTURE).await, json!(true));

        // Click into the field and type.
        mouse(&tab, "mousePressed", 50.0, 25.0, 1).await;
        mouse(&tab, "mouseReleased", 50.0, 25.0, 0).await;
        input(&tab, "Input.insertText", json!({ "text": "hello" })).await;
        assert_eq!(
            evaluate(&tab, "document.getElementById('field').value").await,
            json!("hello")
        );
        // Cmd+A selects it all.
        input(
            &tab,
            "Input.dispatchKeyEvent",
            json!({ "type": "keyDown", "key": "a", "modifiers": 4 }),
        )
        .await;
        input(
            &tab,
            "Input.dispatchKeyEvent",
            json!({ "type": "keyUp", "key": "a", "modifiers": 4 }),
        )
        .await;
        assert_eq!(
            evaluate(&tab, "(() => { const f = document.getElementById('field'); return f.selectionEnd - f.selectionStart; })()").await,
            json!(5)
        );

        // A click on the button.
        mouse(&tab, "mousePressed", 60.0, 75.0, 1).await;
        mouse(&tab, "mouseReleased", 60.0, 75.0, 0).await;

        // Hover: `:hover` matches and a trusted mouseover arrives.
        mouse(&tab, "mouseMoved", 60.0, 135.0, 0).await;
        pause(&engine, 100).await;
        // `#hover:hover`, not a bare `:hover`: about:blank is in quirks mode, where a bare `:hover` never matches an
        // element that is not a link.
        let hovered = evaluate(
            &tab,
            "document.getElementById('hover').matches('#hover:hover')",
        )
        .await;
        if hovered != json!(true) {
            let focus = evaluate(&tab, "document.hasFocus()").await;
            let log = evaluate(&tab, "window.__log").await;
            panic!("no :hover ({hovered}); focus {focus}; events {log}");
        }

        // A pointer drag with the left button held.
        mouse(&tab, "mouseMoved", 20.0, 200.0, 0).await;
        mouse(&tab, "mousePressed", 20.0, 200.0, 1).await;
        for x in [60.0, 120.0, 200.0, 280.0] {
            mouse(&tab, "mouseMoved", x, 230.0, 1).await;
        }
        mouse(&tab, "mouseReleased", 280.0, 230.0, 0).await;
        pause(&engine, 100).await;

        let log = evaluate(&tab, "window.__log").await;
        let events = log.as_array().unwrap();
        let untrusted: Vec<&Value> = events
            .iter()
            .filter(|event| event["trusted"] != json!(true))
            .collect();
        assert!(untrusted.is_empty(), "untrusted events: {untrusted:?}");
        let seen = |kind: &str, id: &str| {
            events
                .iter()
                .any(|event| event["type"] == kind && event["id"] == id)
        };
        assert!(seen("click", "field"), "{log}");
        assert!(seen("input", "field"), "{log}");
        assert!(seen("click", "button"), "{log}");
        assert!(seen("pointerup", "button"), "{log}");
        assert!(seen("mouseover", "hover"), "{log}");
        let dragged = events.iter().any(|event| {
            event["type"] == "pointermove" && event["id"] == "drag" && event["buttons"] == json!(1)
        });
        assert!(
            dragged,
            "no pointermove with buttons == 1 over the drag box: {log}"
        );

        let png = engine.capture_preview("it-input").await.unwrap();
        assert!(png.starts_with(b"\x89PNG"), "the snapshot is not a PNG");
        guard.end();
    });
}

/// rAF and 10 ms timers keep their rate in a tool page nothing shows (plan B1: rAF ≥ 50/s, timers ≥ 75/s).
#[test]
fn a_hidden_tool_page_keeps_its_frame_and_timer_rate() {
    if !enabled() {
        return;
    }
    with_engine(|engine| async move {
        let guard = engine.begin_tool(&bot("it-rate")).await.unwrap();
        let tab = guard.tab().unwrap();
        assert!(tab.navigate("about:blank").await.unwrap());
        let rates = evaluate(
            &tab,
            "new Promise((done) => { let frames = 0, ticks = 0; const start = performance.now();
               const frame = () => { frames++; if (performance.now() - start < 2000) requestAnimationFrame(frame); };
               requestAnimationFrame(frame);
               const timer = setInterval(() => ticks++, 10);
               setTimeout(() => { clearInterval(timer); done({ raf: frames / 2, timers: ticks / 2 }); }, 2000); })",
        )
        .await;
        eprintln!("hidden tool page rates per second: {rates}");
        assert!(rates["raf"].as_f64().unwrap() >= 50.0, "{rates}");
        assert!(rates["timers"].as_f64().unwrap() >= 75.0, "{rates}");
        guard.end();
    });
}

/// Plan B1 "Process check": 20 pages opened and closed; 10 s later no WebContent process of a closed page is alive
/// (if some were, the helper has been recycled and the new one has none).
#[test]
fn closed_pages_leave_no_web_content_process_behind() {
    if !enabled() {
        return;
    }
    with_engine(|engine| async move {
        let before = web_content_count();
        for index in 0..20 {
            let id = format!("it-pages-{index}");
            engine.open(&bot(&id)).await.unwrap();
            engine.close_bot(&id).await.unwrap();
        }
        pause(&engine, 12_000).await;
        engine.open(&bot("it-pages-check")).await.unwrap();
        let stats = engine.helper_stats().await.unwrap();
        eprintln!(
            "after 20 closed pages: {stats:?}; WebContent processes on the Mac: {before} before, {} now (one open page)",
            web_content_count()
        );
        assert!(
            stats.strays.is_empty(),
            "stray WebContent processes: {:?}",
            stats.strays
        );
    });
}

/// Every `com.apple.WebKit.WebContent` process on the Mac, as Activity Monitor would count them.
fn web_content_count() -> usize {
    let output = desktop_host::spawn::command("pgrep")
        .args(["-f", "com.apple.WebKit.WebContent"])
        .output()
        .unwrap();
    String::from_utf8_lossy(&output.stdout).lines().count()
}

/// A tiny HTTP server: `/set` sets a cookie, `/check` shows the cookies it was sent.
fn cookie_server() -> String {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let address = listener.local_addr().unwrap();
    std::thread::spawn(move || {
        for stream in listener.incoming().flatten() {
            let mut reader = BufReader::new(stream.try_clone().unwrap());
            let mut line = String::new();
            let _ = reader.read_line(&mut line);
            let mut cookie = String::new();
            loop {
                let mut header = String::new();
                if reader.read_line(&mut header).unwrap_or(0) == 0 || header.trim().is_empty() {
                    break;
                }
                if let Some(value) = header
                    .strip_prefix("Cookie:")
                    .or_else(|| header.strip_prefix("cookie:"))
                {
                    cookie = value.trim().to_owned();
                }
            }
            let (extra, body) = if line.contains("/set") {
                (
                    "Set-Cookie: tj=signed-in; Max-Age=3600; Path=/\r\n",
                    "set".to_owned(),
                )
            } else {
                ("", format!("cookies:{cookie}"))
            };
            let reply = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: text/html\r\n{extra}Content-Length: {}\r\nConnection: close\r\n\r\n{body}",
                body.len()
            );
            let mut stream = stream;
            let _ = stream.write_all(reply.as_bytes());
        }
    });
    format!("http://{address}")
}

/// Whether any process of the group Chrome led (its main process and its helpers) is still alive.
fn group_alive(pid: u32) -> bool {
    let group = libc::pid_t::try_from(pid).unwrap();
    // SAFETY: signal 0 only asks whether the group exists; nothing is sent.
    unsafe { libc::kill(-group, 0) == 0 }
}

/// Plan B4: with `TJOMMIE_BROWSER_ENGINE=chrome` the tools run on the installed Chrome (navigate, cookies, evaluate,
/// trusted clicks and typing, a snapshot), and closing the bot's last page leaves no Chrome process 3 s later.
#[test]
fn the_tools_run_on_chrome_and_closing_leaves_no_chrome_process() {
    let Some(chrome) = chrome_enabled() else {
        return;
    };
    let server = cookie_server();
    with_engine_on("chrome", |engine| async move {
        let guard = engine.begin_tool(&bot("it-chrome")).await.unwrap();
        let tab = guard.tab().unwrap();
        assert!(tab.navigate(&format!("{server}/set")).await.unwrap());
        assert_eq!(engine.choice(), Some(Selected::Chrome(chrome)));
        assert!(tab.navigate(&format!("{server}/check")).await.unwrap());
        assert_eq!(
            evaluate(&tab, "document.body.textContent").await,
            json!("cookies:tj=signed-in")
        );
        assert!(tab.navigate("about:blank").await.unwrap());
        assert_eq!(evaluate(&tab, "1 + 1").await, json!(2));
        assert_eq!(evaluate(&tab, FIXTURE).await, json!(true));

        mouse(&tab, "mousePressed", 50.0, 25.0, 1).await;
        mouse(&tab, "mouseReleased", 50.0, 25.0, 0).await;
        input(&tab, "Input.insertText", json!({ "text": "hello" })).await;
        assert_eq!(
            evaluate(&tab, "document.getElementById('field').value").await,
            json!("hello")
        );
        mouse(&tab, "mousePressed", 60.0, 75.0, 1).await;
        mouse(&tab, "mouseReleased", 60.0, 75.0, 0).await;
        pause(&engine, 100).await;
        let log = evaluate(&tab, "window.__log").await;
        let events = log.as_array().unwrap();
        assert!(
            events.iter().all(|event| event["trusted"] == json!(true)),
            "untrusted events: {log}"
        );
        assert!(
            events
                .iter()
                .any(|event| event["type"] == "click" && event["id"] == "button"),
            "{log}"
        );

        let png = engine.capture_preview("it-chrome").await.unwrap();
        assert!(png.starts_with(b"\x89PNG"), "the snapshot is not a PNG");

        let pid = engine.helper_pid().unwrap();
        assert!(group_alive(pid));
        guard.end();
        engine.close_all().await.unwrap();
        let until = Instant::now() + Duration::from_secs(3);
        while group_alive(pid) && Instant::now() < until {
            pause(&engine, 100).await;
        }
        assert!(
            !group_alive(pid),
            "Chrome (process group {pid}) is still running 3 s after its last page closed"
        );
    });
}

/// Plan B1: `kill -9` of the helper during a tool call fails the call cleanly; the helper is back within 5 s with the
/// page at its last address and still signed in.
#[test]
fn a_killed_helper_comes_back_with_the_page_and_its_cookie() {
    if !enabled() {
        return;
    }
    let site = cookie_server();
    with_engine(|engine| async move {
        let guard = engine.begin_tool(&bot("it-crash")).await.unwrap();
        let tab = guard.tab().unwrap();
        assert!(tab.navigate(&format!("{site}/set")).await.unwrap());
        let check = format!("{site}/check");
        assert!(tab.navigate(&check).await.unwrap());
        assert_eq!(
            evaluate(&tab, "document.body.innerText").await,
            json!("cookies:tj=signed-in")
        );

        let pid = engine.helper_pid().unwrap();
        let slow_params =
            json!({ "expression": "new Promise((done) => setTimeout(done, 5000))", "awaitPromise": true }).to_string();
        let slow = tab.call("Runtime.evaluate", &slow_params);
        let kill = async {
            pause(&engine, 300).await;
            let status = desktop_host::spawn::command("kill")
                .args(["-9", &pid.to_string()])
                .status()
                .unwrap();
            assert!(status.success());
        };
        let (failed, ()) = futures::join!(slow, kill);
        let error = failed.unwrap_err();
        assert!(error.0.contains(RESTARTED), "the call failed with: {error}");

        let killed_at = Instant::now();
        let back = loop {
            // Back means the new helper has the page at its last address and that address has loaded again.
            if engine.helper_pid().is_some_and(|new| new != pid)
                && tab.source().unwrap() == check
                && tab
                    .call(
                        "Runtime.evaluate",
                        &json!({ "expression": "document.body.innerText" }).to_string(),
                    )
                    .await
                    .is_ok_and(|reply| reply.contains("cookies:"))
            {
                break Instant::now() - killed_at;
            }
            assert!(
                killed_at.elapsed() < Duration::from_secs(10),
                "the helper did not come back"
            );
            pause(&engine, 100).await;
        };
        eprintln!("the helper was back in {back:?}");
        assert!(back <= Duration::from_secs(5), "back only after {back:?}");
        assert_eq!(
            evaluate(&tab, "document.body.innerText").await,
            json!("cookies:tj=signed-in")
        );
        guard.end();
    });
}

fn probe(hide: Option<&str>) -> Value {
    let mut command = desktop_host::spawn::command(HELPER);
    command.arg("--probe");
    if let Some(hide) = hide {
        command.env(HIDE_ENV, hide);
    }
    let output = command.output().unwrap();
    assert!(output.status.success(), "{output:?}");
    serde_json::from_slice(&output.stdout).unwrap()
}

/// The start-up check sees every private call on this macOS, and hiding one flips the engine choice. Prints the drag
/// probe's verdict for the PR.
#[test]
fn the_spi_check_picks_webkit_and_a_hidden_call_degrades_it() {
    if !enabled() {
        return;
    }
    let report = probe(None);
    eprintln!("probe: {report}");
    let spi = &report["spi"];
    for name in ["occlusion", "hover", "buttons", "stores"] {
        assert_eq!(spi[name], json!(true), "{name} is missing: {report}");
    }
    assert_eq!(report["choice"], json!("WebKit"));
    assert!(
        report["drag"]["events"]["dragstart"].is_boolean() || report["drag"]["error"].is_string()
    );
    let hidden = probe(Some("_simulateMouseMove:"));
    assert_eq!(hidden["spi"]["hover"], json!(false));
    assert_eq!(hidden["choice"], json!("Degraded"));
}

/// The engine choice (B9) on this Mac's real start-up check and real Chrome lookup: unforced, the installed Chrome is the
/// engine whatever the check says, and without Chrome the browser stays off; forcing WebKit takes the check's answer.
/// Prints where Chrome was found.
#[test]
fn the_engine_is_the_installed_chrome_unless_webkit_is_forced() {
    if !enabled() {
        return;
    }
    let passing: SpiReport = serde_json::from_value(probe(None)["spi"].clone()).unwrap();
    let failing: SpiReport =
        serde_json::from_value(probe(Some("_simulateMouseMove:"))["spi"].clone()).unwrap();
    let chrome = engine_select::installed_chrome();
    eprintln!("Chrome: {chrome:?}");
    let expected = match &chrome {
        Some(path) => {
            assert!(path.is_file(), "{path:?}");
            Selected::Chrome(path.clone())
        }
        None => Selected::NoChrome,
    };
    for check in [&passing, &failing] {
        assert_eq!(engine_select::select(None, check, chrome.clone()), expected);
    }
    assert_eq!(
        engine_select::select(Some(Forced::WebKit), &passing, chrome.clone()),
        Selected::WebKit
    );
    assert_eq!(
        engine_select::select(Some(Forced::WebKit), &failing, chrome),
        Selected::Degraded
    );
}

/// The app in front, as Launch Services says (no permission needed).
fn frontmost() -> String {
    let output = desktop_host::spawn::command("sh")
        .args(["-c", "lsappinfo info -only name \"$(lsappinfo front)\""])
        .output()
        .unwrap();
    String::from_utf8_lossy(&output.stdout).trim().to_owned()
}

/// Plan B1 focus check: 30 s of clicks, typing and hover in a tool page never bring the helper to the front. During
/// these 30 s the Duet run also types into another app and lists the helper's Launch Services entry.
#[test]
fn a_working_tool_page_never_takes_the_focus() {
    if !enabled() {
        return;
    }
    with_engine(|engine| async move {
        let guard = engine.begin_tool(&bot("it-focus")).await.unwrap();
        let tab = guard.tab().unwrap();
        assert!(tab.navigate("about:blank").await.unwrap());
        assert_eq!(evaluate(&tab, FIXTURE).await, json!(true));
        eprintln!(
            "focus check: 30 s of input; the helper pid is {:?}",
            engine.helper_pid()
        );
        let before = frontmost();
        let until = Instant::now() + Duration::from_secs(30);
        let mut samples = 0;
        while Instant::now() < until {
            mouse(&tab, "mousePressed", 50.0, 25.0, 1).await;
            mouse(&tab, "mouseReleased", 50.0, 25.0, 0).await;
            input(&tab, "Input.insertText", json!({ "text": "x" })).await;
            mouse(&tab, "mouseMoved", 60.0, 135.0, 0).await;
            let front = frontmost();
            assert!(
                !front.contains("tjommie-browser-helper"),
                "the helper came to the front: {front}"
            );
            samples += 1;
            pause(&engine, 250).await;
        }
        eprintln!("focus check: front before {before}; {samples} samples, never the helper");
        guard.end();
    });
}

/// Hover on a real site's menu (`TJOMMIE_WEBKIT_SITE`, a URL; `TJOMMIE_WEBKIT_MENU`, a CSS selector, default
/// `nav a`): writes `site-before.png` and `site-after.png` to `TJOMMIE_WEBKIT_OUT` (default the temp folder) for a
/// person to compare, and prints whether the element matches `:hover`.
#[test]
fn a_real_site_menu_opens_on_hover() {
    if !enabled() {
        return;
    }
    let Ok(site) = std::env::var("TJOMMIE_WEBKIT_SITE") else {
        eprintln!("skipped: set TJOMMIE_WEBKIT_SITE to a URL with a hover menu");
        return;
    };
    let menu = std::env::var("TJOMMIE_WEBKIT_MENU").unwrap_or_else(|_| "nav a".to_owned());
    let out = std::env::var_os("TJOMMIE_WEBKIT_OUT").map_or_else(std::env::temp_dir, Into::into);
    with_engine(|engine| async move {
        let guard = engine.begin_tool(&bot("it-site")).await.unwrap();
        let tab = guard.tab().unwrap();
        tab.navigate(&site).await.unwrap();
        pause(&engine, 3000).await;
        let before = engine.capture_preview("it-site").await.unwrap();
        std::fs::write(out.join("site-before.png"), before).unwrap();
        let selector = serde_json::to_string(&menu).unwrap();
        let rect = evaluate(
            &tab,
            &format!("(() => {{ const r = document.querySelector({selector}).getBoundingClientRect(); return {{ x: r.x + r.width / 2, y: r.y + r.height / 2 }}; }})()"),
        )
        .await;
        let (x, y) = (rect["x"].as_f64().unwrap(), rect["y"].as_f64().unwrap());
        mouse(&tab, "mouseMoved", x - 40.0, y + 40.0, 0).await;
        mouse(&tab, "mouseMoved", x, y, 0).await;
        pause(&engine, 1500).await;
        let hovered = evaluate(
            &tab,
            &format!("document.querySelector({selector}).matches(':hover')"),
        )
        .await;
        let after = engine.capture_preview("it-site").await.unwrap();
        std::fs::write(out.join("site-after.png"), after).unwrap();
        eprintln!(
            "site hover: {menu} at ({x}, {y}) matches :hover = {hovered}; pictures in {}",
            out.display()
        );
        assert_eq!(hovered, json!(true));
        guard.end();
    });
}
