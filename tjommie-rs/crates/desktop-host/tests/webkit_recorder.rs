//! The phone page mirror's recorder in the WebKit helper, end to end (plan B5a): switched on, it sends a full snapshot
//! with passwords and `data-tj-mask` text masked; a fresh snapshot comes on request; `/res` fetches an image the page
//! named with the store's cookie, the page's User-Agent and Referer, keeps its content type, and refuses an address
//! the page never named.
//!
//! They need a Mac with a window server, so they only run with `TJOMMIE_WEBKIT_IT=1` (the Duet run); otherwise each
//! returns at once. `TJOMMIE_WEBKIT_SITE` also records a real site.
#![cfg(target_os = "macos")]
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::indexing_slicing)]

use std::cell::RefCell;
use std::future::Future;
use std::io::{BufRead as _, BufReader, Write as _};
use std::net::TcpListener;
use std::rc::Rc;
use std::sync::Once;
use std::time::{Duration, Instant};

use base64::Engine as _;
use desktop_host::browser::engine::{Engine, EngineConfig, Reply};
use desktop_host::browser::webkit::client::EXE_ENV;
use desktop_host::browser::{BotIdentity, ParentWindow};
use futures::executor::LocalPool;
use futures::task::LocalSpawnExt as _;
use protocol::native_browser::mirror::{NativeBrowserMirrorAction, NativeBrowserMirrorCommand};
use protocol::native_browser::{
    NativeBrowserCommand, NativeBrowserHostCommand, NativeBrowserStreamMessage,
};

const HELPER: &str = env!("CARGO_BIN_EXE_tjommie-browser-helper");

static ENV: Once = Once::new();

const PAGE: &str = r#"<!doctype html><html><body>
<input id="name" value="visible-name">
<input id="pw" type="password" value="secret-pw">
<input id="code" autocomplete="one-time-code" value="424242">
<div data-tj-mask>private-words</div>
<img src="/pic.png">
</body></html>"#;

/// A local site: `/set` sets a cookie, `/` is [`PAGE`], and any `.png` answers `image/png` with the request's
/// cookie, Referer and User-Agent as its body.
fn site() -> String {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let address = listener.local_addr().unwrap();
    std::thread::spawn(move || {
        for stream in listener.incoming().flatten() {
            let mut reader = BufReader::new(stream.try_clone().unwrap());
            let mut line = String::new();
            let _ = reader.read_line(&mut line);
            let (mut cookie, mut referer, mut agent) =
                (String::new(), String::new(), String::new());
            loop {
                let mut header = String::new();
                if reader.read_line(&mut header).unwrap_or(0) == 0 || header.trim().is_empty() {
                    break;
                }
                let Some((name, value)) = header.split_once(':') else {
                    continue;
                };
                let value = value.trim().to_owned();
                match name.to_ascii_lowercase().as_str() {
                    "cookie" => cookie = value,
                    "referer" => referer = value,
                    "user-agent" => agent = value,
                    _ => {}
                }
            }
            let (kind, extra, body) = if line.contains("/set") {
                (
                    "text/html",
                    "Set-Cookie: tj=signed-in; Max-Age=3600; Path=/\r\n",
                    "set".to_owned(),
                )
            } else if line.contains(".png") {
                (
                    "image/png",
                    "",
                    format!("cookie={cookie}\nreferer={referer}\nagent={agent}"),
                )
            } else {
                ("text/html", "", PAGE.to_owned())
            };
            let reply = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: {kind}\r\n{extra}Content-Length: {}\r\nConnection: close\r\n\r\n{body}",
                body.len()
            );
            let mut stream = stream;
            let _ = stream.write_all(reply.as_bytes());
        }
    });
    format!("http://{address}")
}

fn mirror(action: NativeBrowserMirrorAction) -> NativeBrowserCommand {
    NativeBrowserCommand::Host(NativeBrowserHostCommand::Mirror(
        NativeBrowserMirrorCommand { action },
    ))
}

/// Waits until `seen` holds a snapshot batch after the first `skip` messages, and returns its events as JSON text.
async fn snapshot_after(
    engine: &Engine,
    seen: &RefCell<Vec<NativeBrowserStreamMessage>>,
    skip: usize,
) -> String {
    let started = Instant::now();
    loop {
        let found = seen
            .borrow()
            .iter()
            .skip(skip)
            .find_map(|message| match message {
                NativeBrowserStreamMessage::DomBatch {
                    snapshot: true,
                    events,
                    ..
                } => Some(serde_json::to_string(events).unwrap()),
                _ => None,
            });
        if let Some(events) = found {
            return events;
        }
        assert!(
            started.elapsed() < Duration::from_secs(10),
            "no snapshot batch came"
        );
        engine.sleep(Duration::from_millis(100)).await;
    }
}

type Seen = Rc<RefCell<Vec<NativeBrowserStreamMessage>>>;

fn enabled() -> bool {
    let on = std::env::var("TJOMMIE_WEBKIT_IT").is_ok_and(|value| value == "1");
    if !on {
        eprintln!("skipped: set TJOMMIE_WEBKIT_IT=1 on a Mac to run the WebKit recorder tests");
    }
    on
}

/// Runs `test` with a fresh engine whose stream messages land in `Seen`, on a local executor that also runs the
/// engine's own tasks.
fn with_mirror<F: Future<Output = ()>>(test: impl FnOnce(Rc<Engine>, Seen) -> F) {
    ENV.call_once(|| {
        // SAFETY: every test calls this first, so no other thread reads the environment while it is written.
        unsafe {
            std::env::set_var(EXE_ENV, HELPER);
            std::env::set_var("TJOMMIE_BROWSER_ENGINE", "webkit");
        }
    });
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
    let seen: Seen = Rc::new(RefCell::new(Vec::new()));
    let sink = seen.clone();
    config.on_stream = Some(Rc::new(move |message| {
        sink.borrow_mut().push(message);
        Box::pin(async { true })
    }));
    let (events, _events_out) = async_channel::unbounded();
    let (notify, _notify_out) = async_channel::unbounded();
    let engine = Engine::new(config, events, notify).unwrap();
    pool.run_until(async move {
        test(engine.clone(), seen).await;
        engine.close_all().await.unwrap();
        engine
            .tick(Instant::now() + Duration::from_secs(3600))
            .await;
    });
}

fn bot(id: &str) -> BotIdentity {
    BotIdentity {
        id: id.to_owned(),
        name: id.to_owned(),
        home_folder: String::new(),
        project_folder: None,
    }
}

#[test]
fn the_recorder_masks_snapshots_on_request_and_fetches_named_resources() {
    if !enabled() {
        return;
    }
    let site = site();
    with_mirror(|engine, seen| async move {
        let bot = bot("it-mirror");
        let guard = engine.begin_tool(&bot).await.unwrap();
        let tab = guard.tab().unwrap();
        assert!(tab.navigate(&format!("{site}/set")).await.unwrap());
        assert!(tab.navigate(&format!("{site}/")).await.unwrap());

        engine
            .execute(&bot, mirror(NativeBrowserMirrorAction::Dom { on: true }))
            .await
            .unwrap();
        let first = snapshot_after(&engine, &seen, 0).await;
        eprintln!("first snapshot: {} bytes", first.len());
        assert!(first.contains("visible-name"), "the plain field is missing");
        for secret in ["secret-pw", "424242", "private-words"] {
            assert!(!first.contains(secret), "{secret} left the page");
        }

        let count = seen.borrow().len();
        engine
            .execute(&bot, mirror(NativeBrowserMirrorAction::Snapshot))
            .await
            .unwrap();
        snapshot_after(&engine, &seen, count).await;

        let reply = engine
            .execute(
                &bot,
                mirror(NativeBrowserMirrorAction::Resource {
                    url: format!("{site}/pic.png"),
                }),
            )
            .await
            .unwrap();
        let Reply::Resource(resource) = reply else {
            panic!("not a resource: {reply:?}");
        };
        assert!(resource.content_type.starts_with("image/png"));
        let body = base64::engine::general_purpose::STANDARD
            .decode(&resource.data)
            .unwrap();
        let body = String::from_utf8(body).unwrap();
        eprintln!("the image request carried:\n{body}");
        assert!(body.contains("cookie=tj=signed-in"), "no cookie");
        assert!(body.contains(&format!("referer={site}")), "no referer");
        assert!(body.contains("AppleWebKit"), "not the page's User-Agent");

        let refused = engine
            .execute(
                &bot,
                mirror(NativeBrowserMirrorAction::Resource {
                    url: format!("{site}/never-named.png"),
                }),
            )
            .await;
        assert!(
            refused.is_err(),
            "an address the page never named was fetched"
        );

        engine
            .execute(&bot, mirror(NativeBrowserMirrorAction::Dom { on: false }))
            .await
            .unwrap();
        guard.end();
    });
}

/// A real site, named by `TJOMMIE_WEBKIT_SITE`: the recorder runs for 10 s while the page scrolls; the batches go to
/// `$TJOMMIE_WEBKIT_OUT/mirror-events.json` and a summary is printed (`mirror summary: …`).
#[test]
fn a_real_site_records() {
    let Ok(url) = std::env::var("TJOMMIE_WEBKIT_SITE") else {
        eprintln!("skipped: set TJOMMIE_WEBKIT_SITE to record a real site");
        return;
    };
    if !enabled() {
        return;
    }
    with_mirror(|engine, seen| async move {
        let bot = bot("it-mirror-site");
        let guard = engine.begin_tool(&bot).await.unwrap();
        let tab = guard.tab().unwrap();
        let _ = tab.navigate(&url).await;
        engine
            .execute(&bot, mirror(NativeBrowserMirrorAction::Dom { on: true }))
            .await
            .unwrap();
        snapshot_after(&engine, &seen, 0).await;
        let scroll = r#"{"expression": "window.scrollBy(0, 600); true", "returnByValue": true}"#;
        for _ in 0..10 {
            let _ = tab.call("Runtime.evaluate", scroll).await;
            engine.sleep(Duration::from_secs(1)).await;
        }
        let batches: Vec<(bool, Vec<serde_json::Map<String, serde_json::Value>>)> = seen
            .borrow()
            .iter()
            .filter_map(|message| match message {
                NativeBrowserStreamMessage::DomBatch {
                    snapshot, events, ..
                } => Some((*snapshot, events.clone())),
                _ => None,
            })
            .collect();
        let events: Vec<_> = batches
            .iter()
            .flat_map(|(_, events)| events.clone())
            .collect();
        let text = serde_json::to_string(&events).unwrap();
        let fallbacks: Vec<_> = events
            .iter()
            .filter(|event| event.get("type").and_then(serde_json::Value::as_u64) == Some(5))
            .map(|event| serde_json::Value::Object(event.clone()).to_string())
            .collect();
        eprintln!(
            "mirror summary: {} batches, {} snapshot batches, {} events, {} bytes, custom events {:?}",
            batches.len(),
            batches.iter().filter(|(snapshot, _)| *snapshot).count(),
            events.len(),
            text.len(),
            fallbacks
        );
        if let Ok(out) = std::env::var("TJOMMIE_WEBKIT_OUT") {
            std::fs::write(std::path::Path::new(&out).join("mirror-events.json"), &text).unwrap();
        }
        assert!(!events.is_empty());
        guard.end();
    });
}
