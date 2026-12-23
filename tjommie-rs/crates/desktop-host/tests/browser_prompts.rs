//! F2: a bot's page can raise three native prompts that no one can see, because the page is parked or hidden: a screen
//! picker (`getDisplayMedia`), an HTTP basic-auth credential dialog and a client-certificate picker. Each is cancelled,
//! the page gets the refusal, and the person is told. If one were shown it would block its page, so each test also
//! has a bound: a prompt left open fails it.

// WebView2 on Windows; the installed Chrome on the Mac, where a known gap is skipped with its reason.
#![cfg(any(windows, target_os = "macos"))]
// Test helpers may panic: a failure here is the test failing (the deny lints guard shipped code).
#![allow(
    clippy::expect_used,
    clippy::unwrap_used,
    clippy::panic,
    clippy::indexing_slicing
)]

#[cfg_attr(target_os = "macos", path = "common_mac/mod.rs")]
mod common;

use std::io::{Read as _, Write as _};
use std::net::TcpListener;
use std::sync::Arc;
use std::time::{Duration, Instant};

use common::Rig;
use rustls::server::WebPkiClientVerifier;
use rustls::{RootCertStore, ServerConfig, ServerConnection, Stream};

/// An HTTPS server on loopback that asks every client for a certificate (and accepts one without). Its identity is made
/// for this run (`common::tls_identity`).
fn start_tls_server() -> u16 {
    let (certs, key) = common::tls_identity();
    let provider = Arc::new(rustls::crypto::ring::default_provider());
    let mut roots = RootCertStore::empty();
    roots.add(certs[0].clone()).expect("root");
    let verifier = WebPkiClientVerifier::builder_with_provider(Arc::new(roots), provider.clone())
        .allow_unauthenticated()
        .build()
        .expect("a client verifier");
    let config = Arc::new(
        ServerConfig::builder_with_provider(provider)
            .with_safe_default_protocol_versions()
            .expect("protocol versions")
            .with_client_cert_verifier(verifier)
            .with_single_cert(certs, key)
            .expect("server certificate"),
    );
    let listener = TcpListener::bind("127.0.0.1:0").expect("bind");
    let port = listener.local_addr().expect("addr").port();
    std::thread::spawn(move || {
        for tcp in listener.incoming() {
            let Ok(mut tcp) = tcp else { continue };
            let config = config.clone();
            std::thread::spawn(move || {
                let Ok(mut connection) = ServerConnection::new(config) else {
                    return;
                };
                let mut tls = Stream::new(&mut connection, &mut tcp);
                let mut request = [0u8; 2048];
                if tls.read(&mut request).unwrap_or(0) == 0 {
                    return;
                }
                let body = "<title>tls ok</title>tls ok";
                let reply = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: text/html\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                    body.len()
                );
                let _ = tls.write_all(reply.as_bytes());
                let _ = tls.flush();
                connection.send_close_notify();
                let _ = connection.complete_io(&mut tcp);
            });
        }
    });
    port
}

#[test]
fn screen_capture_is_denied_so_a_hidden_page_never_raises_the_screen_picker() {
    if common::skip() {
        return;
    }
    let mut rig = Rig::new();
    rig.open("alpha");
    rig.load("alpha", "blank.html");
    let awake = rig.begin("alpha");
    let tab = awake.tab().expect("active tab");
    // CDP-injected input gives the page user activation, which is all `getDisplayMedia` asks for.
    let params = serde_json::json!({
        "expression": "navigator.mediaDevices.getDisplayMedia({ video: true }).then(() => 'granted', (error) => error.name)",
        "awaitPromise": true, "returnByValue": true, "userGesture": true,
    })
    .to_string();
    let answered = rig.ui.run_within(Duration::from_secs(20), async move {
        tab.call("Runtime.evaluate", &params).await
    });
    let reply = answered
        .expect("a screen picker would hold the page; it must be refused at once")
        .expect("evaluate");
    if cfg!(target_os = "macos") {
        // The Mac gives no notice for screen capture, so only the refusal is checked.
        assert!(
            !reply.contains("granted"),
            "the page must be refused: {reply}"
        );
        awake.end();
        return;
    }
    assert!(
        reply.contains("NotAllowedError"),
        "the page must be refused: {reply}"
    );
    assert_eq!(
        rig.wait_notice("media"),
        "Browser permission 'media' is unavailable in Tjommie."
    );
    awake.end();
}

#[test]
fn a_basic_auth_prompt_is_cancelled_and_the_page_reports_the_401() {
    if common::skip() {
        return;
    }
    let mut rig = Rig::new();
    rig.open("alpha");
    rig.load("alpha", "blank.html");
    let awake = rig.begin("alpha");
    let (tab, url) = (
        awake.tab().expect("active tab"),
        rig.server.url("basic-auth"),
    );
    // A credential dialog would hold this navigation for good.
    let wanted = url.clone();
    let finished = rig.ui.run_within(Duration::from_secs(30), async move {
        tab.navigate(&wanted).await
    });
    let reported = finished.expect("the navigation was held by a credential dialog");
    if cfg!(target_os = "macos") {
        // Chrome without a window cancels the challenge itself and ends on its own error page, not on the server's 401
        // page; and the person is not told.
        assert!(
            !matches!(reported, Ok(true)),
            "the page needs credentials, so it must be reported as failed: {reported:?}"
        );
        awake.end();
        return;
    }
    // `navigate` returning does not mean the page is there. WebView2 ends a navigation whose password prompt was cancelled at once, and
    // reports it as failed (the page needs credentials); the 401 document is committed and loaded after that. Read in the same task right
    // after `navigate`, the page was still "loading", with no body, in about 4 runs in 10 here (and `document.body` was null in CI, which
    // `eval` reports as "undefined"). So the page is waited for the way `Rig::load` waits for one: until it says it is this page and is
    // complete, within a limit, and a failure says where the browser was and what it saw.
    let tab = awake.tab().expect("active tab");
    let (loaded, body, seen) = rig.ui.run(async move {
        let wanted = format!("complete|{url}");
        let deadline = Instant::now() + Duration::from_secs(30);
        let mut seen = String::new();
        while Instant::now() < deadline {
            match common::try_eval(&tab, "document.readyState + '|' + location.href").await {
                Ok(answer) => seen = answer,
                // The one error a page gives for a moment while it is between documents; any other is not that.
                Err(error) if error.contains(common::TRANSIENT) => {
                    seen = format!("refused: {error}")
                }
                Err(error) => panic!("evaluating the page: {error}"),
            }
            if seen == wanted {
                let body =
                    common::eval(&tab, "document.body ? document.body.innerText : 'no body'").await;
                return (true, body, seen);
            }
            std::thread::sleep(Duration::from_millis(25));
        }
        (false, String::new(), seen)
    });
    assert!(
        loaded,
        "the 401 page never finished loading: the browser is on {seen:?} (navigate said {reported:?})"
    );
    assert_eq!(
        body.trim(),
        "unauthorized",
        "the page shows the server's 401 body: the browser is on {seen:?} (navigate said {reported:?})"
    );
    assert_eq!(
        rig.wait_notice("password"),
        "A page asked for a password, which Tjommie's browser never gives."
    );
    awake.end();
}

#[test]
fn a_client_certificate_request_is_declined_and_the_page_still_loads() {
    if common::skip()
        || cfg!(target_os = "macos")
            && common::gap(
                "the engine cannot trust a self-signed test server, and gives no notice of a client-certificate request",
            )
    {
        return;
    }
    let mut rig = Rig::new();
    let port = start_tls_server();
    rig.open("alpha");
    rig.load("alpha", "blank.html");
    let awake = rig.begin("alpha");
    let tab = awake.tab().expect("active tab");
    // The fixture's certificate is self-signed: this test alone tells its own browser to ignore that.
    let (prepare, url) = (tab.clone(), format!("https://127.0.0.1:{port}/"));
    let finished = rig.ui.run_within(Duration::from_secs(30), async move {
        prepare
            .call("Security.setIgnoreCertificateErrors", r#"{"ignore":true}"#)
            .await
            .expect("ignore the test certificate");
        prepare.navigate(&url).await
    });
    assert!(
        finished.is_some(),
        "the navigation was held by a certificate picker"
    );
    let title = rig
        .ui
        .run(async move { common::eval(&tab, "document.title").await });
    assert_eq!(title, "tls ok");
    assert_eq!(
        rig.wait_notice("certificate"),
        "A page asked for a client certificate, which Tjommie's browser never gives."
    );
    awake.end();
}

#[test]
fn a_link_to_another_app_is_stopped_by_the_address_policy_before_any_launch_prompt() {
    if common::skip() {
        return;
    }
    let mut rig = Rig::new();
    rig.open("alpha");
    rig.load("alpha", "blank.html");
    let awake = rig.begin("alpha");
    let tab = awake.tab().expect("active tab");
    // A click on a mailto: or ms-settings: link, as a person's click would make it.
    for scheme in ["mailto:someone@example.test", "ms-settings:display"] {
        let params = serde_json::json!({
            "expression": format!("location.href = '{scheme}'; 'tried'"), "returnByValue": true, "userGesture": true,
        })
        .to_string();
        let tab = tab.clone();
        let answered = rig.ui.run_within(Duration::from_secs(15), async move {
            tab.call("Runtime.evaluate", &params).await
        });
        assert!(answered.is_some(), "{scheme}: the page was held");
        rig.wait_notice("unsupported browser address");
    }
    // The page is still there and still answers.
    let tab = awake.tab().expect("active tab");
    let title = rig
        .ui
        .run(async move { common::eval(&tab, "document.title").await });
    assert_eq!(title, "Blank fixture");
    awake.end();
}

#[test]
fn notifications_are_denied_like_every_other_permission() {
    if common::skip()
        || cfg!(target_os = "macos") && common::gap("a denied permission gives no notice")
    {
        return;
    }
    let mut rig = Rig::new();
    rig.open("alpha");
    rig.load("alpha", "blank.html");
    let awake = rig.begin("alpha");
    let tab = awake.tab().expect("active tab");
    let params = serde_json::json!({
        "expression": "Notification.requestPermission()", "awaitPromise": true, "returnByValue": true, "userGesture": true,
    })
    .to_string();
    let answered = rig.ui.run_within(Duration::from_secs(20), async move {
        tab.call("Runtime.evaluate", &params).await
    });
    let reply = answered
        .expect("the request must be answered, not left on a prompt")
        .expect("evaluate");
    assert!(
        reply.contains("denied"),
        "notifications must be denied: {reply}"
    );
    awake.end();
}
