//! What the browser tests share on the Mac: a UI thread (a local executor; the pages live in the WebKit helper, a
//! process of its own, so there is no message pump to run), a loopback fixture server, and the same `Rig` the Windows
//! tests use, as far as the Mac engine has it (no panel, live stream or test clock until B3).
//!
//! They need a Mac with a window server, so they only run with `TJOMMIE_WEBKIT_IT=1` (the Duet run); otherwise each
//! test returns at once through [`skip`].

#![allow(dead_code)] // each test binary uses a different part
#![allow(
    clippy::expect_used,
    clippy::unwrap_used,
    clippy::panic,
    clippy::indexing_slicing
)]

use std::cell::RefCell;
use std::future::Future;
use std::io::{Read as _, Write as _};
use std::net::TcpListener;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Once;
use std::time::{Duration, Instant};

use futures::executor::LocalPool;
use futures::task::LocalSpawnExt as _;
use serde::Deserialize;

use desktop_host::browser::engine::{
    Engine, EngineConfig, EngineError, Notification, Reply, TabHandle, ToolGuard,
};
use desktop_host::browser::webkit::client::EXE_ENV;
use desktop_host::browser::{BotIdentity, ParentWindow};
use protocol::browser::{BrowserFrame, BrowserState};
use protocol::native_browser::{NativeBrowserCommand, NativeBrowserStreamMessage};

const HELPER: &str = env!("CARGO_BIN_EXE_tjommie-browser-helper");

/// `true` (and says why) unless this run may drive WebKit: the caller returns at once.
pub fn skip() -> bool {
    let on = std::env::var("TJOMMIE_WEBKIT_IT").is_ok_and(|value| value == "1");
    if !on {
        eprintln!("skipped: set TJOMMIE_WEBKIT_IT=1 on a Mac to run the WebKit browser tests");
    }
    !on
}

/// Gaps of WebKit alone: with the pages in Chrome (`TJOMMIE_BROWSER_ENGINE=chrome`, plan B4) these parts run.
const WEBKIT_ONLY: &[&str] = &[
    "WebKit has no Runtime.terminateExecution",
    "WebKit cannot emulate reduced motion",
    "WebKit snapshots leave out frames",
    "WebKit is not checked for cut snapshots, named covers and settled answers",
];

/// A known gap of WebKit against WebView2: the test (or its part) is skipped here, with the reason.
pub fn gap(reason: &str) -> bool {
    let chrome = std::env::var("TJOMMIE_BROWSER_ENGINE").is_ok_and(|engine| engine == "chrome");
    if chrome && WEBKIT_ONLY.iter().any(|gap| reason.starts_with(gap)) {
        return false;
    }
    eprintln!("skipped on the Mac: {reason}");
    true
}

static ENV: Once = Once::new();

/// Points the engine at the helper this build made and switches the WebKit engine on, once; a run that already set
/// `TJOMMIE_BROWSER_ENGINE` (`chrome`, plan B4) keeps its engine.
fn setup_env() {
    ENV.call_once(|| {
        // SAFETY: every rig calls this before its engine starts, so no other thread reads the environment meanwhile.
        unsafe {
            std::env::set_var(EXE_ENV, HELPER);
            if std::env::var_os("TJOMMIE_BROWSER_ENGINE").is_none() {
                std::env::set_var("TJOMMIE_BROWSER_ENGINE", "webkit");
            }
        }
    });
}

/// The UI thread of a test: a local executor.
pub struct Ui {
    pool: LocalPool,
}

impl Ui {
    pub fn new() -> Ui {
        Ui {
            pool: LocalPool::new(),
        }
    }

    pub fn spawner(&self) -> futures::executor::LocalSpawner {
        self.pool.spawner()
    }

    pub fn spawn(&self, future: impl Future<Output = ()> + 'static) {
        self.pool.spawner().spawn_local(future).expect("spawn");
    }

    pub fn run<T: 'static>(&mut self, future: impl Future<Output = T> + 'static) -> T {
        self.run_within(Duration::from_secs(120), future)
            .expect("the test future did not finish in 120 s")
    }

    pub fn run_within<T: 'static>(
        &mut self,
        within: Duration,
        future: impl Future<Output = T> + 'static,
    ) -> Option<T> {
        let slot: Rc<RefCell<Option<T>>> = Rc::new(RefCell::new(None));
        let out = slot.clone();
        self.spawn(async move {
            let value = future.await;
            *out.borrow_mut() = Some(value);
        });
        let deadline = Instant::now() + within;
        loop {
            self.pool.run_until_stalled();
            if let Some(value) = slot.borrow_mut().take() {
                return Some(value);
            }
            if Instant::now() >= deadline {
                return None;
            }
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    pub fn wait_until(&mut self, what: &str, timeout: Duration, condition: impl Fn() -> bool) {
        let deadline = Instant::now() + timeout;
        loop {
            self.pool.run_until_stalled();
            if condition() {
                return;
            }
            assert!(Instant::now() < deadline, "timed out waiting for: {what}");
            std::thread::sleep(Duration::from_millis(20));
        }
    }

    pub fn settle(&mut self, time: Duration) {
        let until = Instant::now() + time;
        while Instant::now() < until {
            self.pool.run_until_stalled();
            std::thread::sleep(Duration::from_millis(20));
        }
    }
}

/// A loopback HTTP server for `tests/fixtures`, as on Windows.
pub struct FixtureServer {
    pub port: u16,
}

impl FixtureServer {
    pub fn start() -> FixtureServer {
        let dir: PathBuf = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("tests")
            .join("fixtures");
        let listener = TcpListener::bind("127.0.0.1:0").expect("bind");
        let port = listener.local_addr().expect("addr").port();
        std::thread::spawn(move || {
            for stream in listener.incoming() {
                let Ok(mut stream) = stream else { continue };
                let dir = dir.clone();
                std::thread::spawn(move || {
                    let mut request = [0u8; 4096];
                    let read = stream.read(&mut request).unwrap_or(0);
                    let text = String::from_utf8_lossy(request.get(..read).unwrap_or_default())
                        .into_owned();
                    let path = text
                        .split_whitespace()
                        .nth(1)
                        .unwrap_or("/")
                        .trim_start_matches('/')
                        .split('?')
                        .next()
                        .unwrap_or("")
                        .to_string();
                    // A resource that never comes in time: the page that asks for it keeps loading.
                    if path.starts_with("hang") {
                        std::thread::sleep(Duration::from_secs(40));
                    }
                    // A page whose server is slow to answer, as a real site's often is.
                    if path.starts_with("late") {
                        std::thread::sleep(Duration::from_secs(1));
                    }
                    let file = dir.join(if path.is_empty() { "blank.html" } else { &path });
                    let (status, body) = match std::fs::read(&file) {
                        Ok(body) if !path.contains("..") => ("200 OK", body),
                        _ => ("404 Not Found", b"not found".to_vec()),
                    };
                    let (kind, extra) = match path.as_str() {
                        "download.txt" => (
                            "application/octet-stream",
                            "Content-Disposition: attachment; filename=\"report.txt\"\r\n",
                        ),
                        "basic-auth" => (
                            "text/html; charset=utf-8",
                            "WWW-Authenticate: Basic realm=\"fixture\"\r\n",
                        ),
                        _ => ("text/html; charset=utf-8", ""),
                    };
                    let status = if path == "basic-auth" {
                        "401 Unauthorized"
                    } else {
                        status
                    };
                    let head = format!(
                        "HTTP/1.1 {status}\r\nContent-Type: {kind}\r\n{extra}Content-Length: {}\r\nCache-Control: no-store\r\nConnection: close\r\n\r\n",
                        body.len()
                    );
                    let _ = stream.write_all(head.as_bytes());
                    let _ = stream.write_all(&body);
                });
            }
        });
        FixtureServer { port }
    }

    pub fn url(&self, page: &str) -> String {
        format!("http://127.0.0.1:{}/{page}", self.port)
    }
}

pub fn trace(step: &str) {
    if std::env::var_os("TJOMMIE_TEST_TRACE").is_some() {
        eprintln!(
            "[trace {:?}] {step}",
            std::thread::current().name().unwrap_or("?")
        );
    }
}

/// A future that is ready after `time`, without blocking the UI thread.
pub fn after(time: Duration) -> futures::future::LocalBoxFuture<'static, ()> {
    let (tx, rx) = futures::channel::oneshot::channel();
    std::thread::spawn(move || {
        std::thread::sleep(time);
        let _ = tx.send(());
    });
    Box::pin(async move {
        let _ = rx.await;
    })
}

/// The identity of the TLS fixture servers, made for this run, as on Windows.
pub fn tls_identity() -> (
    Vec<rustls::pki_types::CertificateDer<'static>>,
    rustls::pki_types::PrivateKeyDer<'static>,
) {
    let key = rcgen::KeyPair::generate().expect("a key pair");
    let mut params = rcgen::CertificateParams::new(vec!["127.0.0.1".to_string()])
        .expect("certificate parameters");
    params
        .distinguished_name
        .push(rcgen::DnType::CommonName, "127.0.0.1");
    let cert = params.self_signed(&key).expect("a self-signed certificate");
    (
        vec![cert.der().clone()],
        rustls::pki_types::PrivateKeyDer::Pkcs8(key.serialize_der().into()),
    )
}

pub struct Rig {
    pub ui: Ui,
    pub engine: Rc<Engine>,
    pub root: tempfile::TempDir,
    pub server: FixtureServer,
    pub notices: async_channel::Receiver<Notification>,
    /// The live frames the engine sent to the daemon's stream, oldest first.
    pub frames: Rc<RefCell<Vec<BrowserFrame>>>,
}

impl Rig {
    pub fn new() -> Rig {
        setup_env();
        let ui = Ui::new();
        let root = desktop_host::owner_safety::test_root().expect("temp root");
        let server = FixtureServer::start();
        let mut config = EngineConfig::new(
            ParentWindow,
            root.path().join("data").join("webview2"),
            desktop_host::identity::E2E,
        );
        config.start_url = server.url("blank.html");
        let spawner = ui.spawner();
        config.spawn = Some(Rc::new(move |task| {
            let _ = spawner.spawn_local(task);
        }));
        let frames = Rc::new(RefCell::new(Vec::new()));
        let recorder = frames.clone();
        config.on_stream = Some(Rc::new(move |message| {
            if let NativeBrowserStreamMessage::StreamFrame { frame, .. } = message {
                recorder.borrow_mut().push(frame);
            }
            Box::pin(async { true })
        }));
        let (events, inbox) = async_channel::unbounded();
        let (notify, notices) = async_channel::unbounded();
        let engine = Engine::new(config, events, notify).expect("a root the e2e identity may use");
        let applier = engine.clone();
        ui.spawn(async move {
            while let Ok(event) = inbox.recv().await {
                applier.apply_event(event).await;
            }
        });
        Rig {
            ui,
            engine,
            root,
            server,
            notices,
            frames,
        }
    }

    pub fn bot(&self, id: &str) -> BotIdentity {
        BotIdentity {
            id: id.into(),
            name: id.into(),
            home_folder: self
                .root
                .path()
                .join("bots")
                .join(id)
                .to_string_lossy()
                .into_owned(),
            project_folder: None,
        }
    }

    pub fn open(&mut self, id: &str) {
        trace(&format!("open {id}"));
        let (engine, bot) = (self.engine.clone(), self.bot(id));
        self.ui
            .run(async move { engine.open(&bot).await.expect("open") });
    }

    pub fn begin(&mut self, id: &str) -> ToolGuard {
        let (engine, bot) = (self.engine.clone(), self.bot(id));
        self.ui
            .run(async move { engine.begin_tool(&bot).await.expect("begin tool") })
    }

    pub fn load(&mut self, id: &str, page: &str) {
        trace(&format!("load {id} {page}"));
        let guard = self.begin(id);
        let (tab, url) = (guard.tab().expect("active tab"), self.server.url(page));
        self.ui.run(async move {
            tab.navigate(&url).await.expect("navigate");
            let deadline = Instant::now() + Duration::from_secs(60);
            let mut last = String::new();
            while Instant::now() < deadline {
                last = eval(&tab, "document.readyState + '|' + location.href").await;
                if last == format!("complete|{url}") {
                    return;
                }
                after(Duration::from_millis(25)).await;
            }
            panic!("page did not load: {url} (the page says {last:?})");
        });
        guard.end();
    }

    pub fn eval_until(&mut self, id: &str, expression: &str, expected: &str, within: Duration) {
        let label = format!("{expression} never became {expected:?}");
        let guard = self.begin(id);
        let (tab, expression, expected) = (
            guard.tab().expect("active tab"),
            expression.to_string(),
            expected.to_string(),
        );
        let outcome = self.ui.run(async move {
            let deadline = Instant::now() + within;
            let mut last = String::new();
            while Instant::now() < deadline {
                match try_eval(&tab, &expression).await {
                    Ok(answer) if answer == expected => return Ok(()),
                    Ok(answer) => last = answer,
                    Err(error) if error.contains(TRANSIENT) => last = format!("refused: {error}"),
                    Err(error) => {
                        panic!("{expression}: a refusal that is not the transient one: {error}")
                    }
                }
                after(Duration::from_millis(50)).await;
            }
            Err(last)
        });
        guard.end();
        assert!(outcome.is_ok(), "{label}: {outcome:?}");
    }

    pub fn eval(&mut self, id: &str, expression: &str) -> String {
        trace(&format!("eval {expression}"));
        let guard = self.begin(id);
        let (tab, expression) = (guard.tab().expect("active tab"), expression.to_string());
        let answer = self.ui.run(async move { eval(&tab, &expression).await });
        guard.end();
        answer
    }

    pub fn exec(&mut self, id: &str, command: serde_json::Value) -> Result<Reply, EngineError> {
        trace(&format!("exec {command}"));
        let command: NativeBrowserCommand =
            serde_json::from_value(command).expect("a command the protocol accepts");
        let (engine, bot) = (self.engine.clone(), self.bot(id));
        self.ui
            .run(async move { engine.execute(&bot, command).await })
    }

    /// A remote controller's command for a bot, as the daemon sends it.
    pub fn remote(
        &mut self,
        id: &str,
        controller: &str,
        action: serde_json::Value,
    ) -> Result<Reply, EngineError> {
        self.exec(
            id,
            serde_json::json!({ "kind": "remote", "controllerId": controller, "action": action }),
        )
    }

    pub fn exec_state(&mut self, id: &str, command: serde_json::Value) -> BrowserState {
        match self.exec(id, command).expect("the command to succeed") {
            Reply::State(state) => *state,
            other => panic!("expected a browser state, got {other:?}"),
        }
    }

    pub fn exec_error(&mut self, id: &str, command: serde_json::Value) -> String {
        match self.exec(id, command) {
            Err(error) => error.to_string(),
            Ok(reply) => panic!("expected a refusal, got {reply:?}"),
        }
    }

    pub fn state(&self, id: &str) -> BrowserState {
        self.engine.state(id, "local").expect("state")
    }

    pub fn notifications(&self) -> Vec<Notification> {
        let mut seen = Vec::new();
        while let Ok(item) = self.notices.try_recv() {
            seen.push(item);
        }
        seen
    }

    pub fn wait_notice(&mut self, text: &str) -> String {
        let deadline = Instant::now() + Duration::from_secs(15);
        let mut others = Vec::new();
        loop {
            for item in self.notifications() {
                if let Notification::Notice { message, .. } = item {
                    if message.contains(text) {
                        return message;
                    }
                    others.push(message);
                }
            }
            assert!(
                Instant::now() < deadline,
                "no notice containing {text:?}; the other notices: {others:?}"
            );
            self.ui.settle(Duration::from_millis(100));
        }
    }
}

#[derive(Deserialize)]
struct Evaluated {
    result: RemoteObject,
}
#[derive(Deserialize)]
struct RemoteObject {
    value: Option<serde_json::Value>,
}

/// What the helper says to a command sent to a page whose dialog has only just closed.
pub const TRANSIENT: &str = "No dialog is showing";

pub async fn try_eval(tab: &TabHandle, expression: &str) -> Result<String, String> {
    let params = serde_json::json!({ "expression": expression, "returnByValue": true, "awaitPromise": true }).to_string();
    let json = tab
        .call("Runtime.evaluate", &params)
        .await
        .map_err(|error| error.to_string())?;
    let evaluated: Evaluated = serde_json::from_str(&json).map_err(|error| error.to_string())?;
    Ok(match evaluated.result.value {
        Some(serde_json::Value::String(text)) => text,
        Some(other) => other.to_string(),
        None => "undefined".to_string(),
    })
}

pub async fn eval(tab: &TabHandle, expression: &str) -> String {
    try_eval(tab, expression).await.expect("Runtime.evaluate")
}
