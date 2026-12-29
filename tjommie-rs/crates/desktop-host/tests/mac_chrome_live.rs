//! The Mac browser built into the panel, with Chrome as the engine: a phone that watches gets live JPEG frames, and once
//! it takes control its clicks, typing and keys land on the page over CDP. Needs a Mac; runs only
//! with `TJOMMIE_MAC_BROWSER_IT=1` (the Duet run), otherwise each test returns at once.

#![cfg(target_os = "macos")]
// Test helpers may panic: a failure here is the test failing (the deny lints guard shipped code).
#![allow(
    clippy::expect_used,
    clippy::unwrap_used,
    clippy::panic,
    clippy::indexing_slicing
)]

#[path = "common_mac/mod.rs"]
mod common;

use std::time::{Duration, Instant};

use base64::Engine as _;
use common::Rig;
use desktop_host::browser::Bounds;
use desktop_host::browser::chrome::wire::PersonInput;
use desktop_host::browser::engine::{Panel, Reply};
use desktop_host::browser::stream::jpeg_size;
use objc2_app_kit::{NSPasteboard, NSPasteboardTypeString};
use objc2_foundation::NSString;
use protocol::browser::{BrowserControl, BrowserState};
use serde_json::{Value, json};

const PHONE: &str = "rpc:phone";
const PC: &str = "rpc:pc";

/// A corner of the page that changes every 50 ms, out of the controls' way: Chrome's screencast sends a frame only
/// when the page changes, so a stream of several frames needs a page that moves.
const TICKER: &str = "(() => { const t = document.createElement('div'); t.style.cssText = 'position:fixed;right:0;bottom:0;font:12px monospace'; document.body.appendChild(t); let n = 0; setInterval(() => { n += 1; t.textContent = String(n); }, 50); return 'ticking'; })()";

fn state_of(reply: Reply) -> BrowserState {
    match reply {
        Reply::State(state) => *state,
        other => panic!("expected a browser state, got {other:?}"),
    }
}

fn input(rig: &mut Rig, input: Value) {
    let state = rig.state("alpha");
    rig.remote(
        "alpha",
        PHONE,
        json!({
            "kind": "input", "controlEpoch": state.control_epoch, "generation": state.generation,
            "pageId": state.active_page_id, "viewportRevision": state.viewport_revision, "input": input,
        }),
    )
    .expect("the input to land");
}

fn center(rig: &mut Rig, id: &str) -> (f64, f64) {
    let rect = rig.eval(
        "alpha",
        &format!("(() => {{ const r = document.getElementById('{id}').getBoundingClientRect(); return `${{r.x + r.width / 2}},${{r.y + r.height / 2}}`; }})()"),
    );
    let (x, y) = rect.split_once(',').expect("x,y");
    (x.parse().expect("x"), y.parse().expect("y"))
}

#[test]
fn a_watching_phone_gets_frames_and_its_taps_and_typing_land() {
    if common::skip() {
        return;
    }
    let mut rig = Rig::new();
    rig.open("alpha");
    rig.load("alpha", "controls.html");
    assert_eq!(rig.eval("alpha", TICKER), "ticking");

    // Frames out: the stream sends valid JPEGs whose size is their own, one for each change of the page.
    rig.remote(
        "alpha",
        PHONE,
        json!({ "kind": "stream", "on": true, "maxFps": 10 }),
    )
    .expect("a stream to start");
    let frames = rig.frames.clone();
    rig.ui
        .wait_until("frames to arrive", Duration::from_secs(20), move || {
            frames.borrow().len() >= 3
        });
    for frame in rig.frames.borrow().iter() {
        let jpeg = base64::engine::general_purpose::STANDARD
            .decode(&frame.data)
            .expect("a frame is standard base64");
        let (width, height) = jpeg_size(&jpeg).expect("a JPEG with a size");
        assert_eq!((frame.width, frame.height), (width, height));
        assert!(width >= 100 && height >= 100);
    }

    // Input in: the phone takes control, clicks the Count button, then types into the Name box.
    let taken = state_of(
        rig.remote(
            "alpha",
            PHONE,
            json!({ "kind": "control", "control": "human" }),
        )
        .expect("take control"),
    );
    assert_eq!(taken.can_control, Some(true));
    let (x, y) = center(&mut rig, "count");
    for action in ["move", "down", "up"] {
        input(
            &mut rig,
            json!({ "kind": "mouse", "action": action, "x": x, "y": y, "button": "left" }),
        );
    }
    rig.eval_until(
        "alpha",
        "document.getElementById('clicks').value",
        "1",
        Duration::from_secs(5),
    );
    let (x, y) = center(&mut rig, "person");
    for action in ["down", "up"] {
        input(
            &mut rig,
            json!({ "kind": "mouse", "action": action, "x": x, "y": y, "button": "left" }),
        );
    }
    input(&mut rig, json!({ "kind": "text", "text": "hello" }));
    for action in ["down", "up"] {
        input(
            &mut rig,
            json!({ "kind": "key", "action": action, "key": "x" }),
        );
    }
    rig.eval_until(
        "alpha",
        "document.getElementById('person').value",
        "hellox",
        Duration::from_secs(5),
    );

    // Handing back and stopping the stream leave the bot in charge.
    let epoch = rig.state("alpha").control_epoch;
    let back = state_of(
        rig.remote(
            "alpha",
            PHONE,
            json!({ "kind": "control", "control": "bot", "controlEpoch": epoch }),
        )
        .expect("hand back"),
    );
    assert_eq!(back.control, protocol::browser::BrowserControl::Bot);
    rig.remote("alpha", PHONE, json!({ "kind": "stream", "on": false }))
        .expect("a stream to stop");
}

/// The panel already streams a still page when a phone, then another PC, starts watching: each gets the current
/// picture at once, though the page never changes (Chrome itself would send nothing more).
#[test]
fn a_controller_that_joins_a_still_page_the_panel_streams_gets_its_picture() {
    if common::skip() {
        return;
    }
    let mut rig = Rig::new();
    rig.open("alpha");
    rig.load("alpha", "controls.html");

    // The panel shows the page at 800 by 600 points on a Retina screen.
    let rect = Bounds {
        left: 0,
        top: 0,
        right: 1600,
        bottom: 1200,
    };
    rig.engine
        .set_panel(
            "alpha",
            Some(Panel {
                rect,
                occluded: false,
                clip: None,
            }),
        )
        .expect("show the panel");
    rig.engine.fit_panel("alpha", 800.0, 600.0, 2.0);
    let engine = rig.engine.clone();
    rig.ui
        .wait_until("a panel frame", Duration::from_secs(20), move || {
            engine.panel_frame("alpha").is_some()
        });
    rig.ui.settle(Duration::from_secs(1));
    let panel = rig.engine.panel_frame("alpha").expect("a panel frame");
    // The panel is sharp when its picture is in device pixels: CSS pixels times the page's devicePixelRatio.
    let ratio: f64 = rig
        .eval("alpha", "String(window.devicePixelRatio)")
        .parse()
        .expect("a devicePixelRatio");
    let css_width = panel.viewport_width.expect("the frame's CSS width");
    eprintln!(
        "panel frame: image {}x{} px, page {:?}x{:?} css px, devicePixelRatio {ratio}",
        panel.width, panel.height, panel.viewport_width, panel.viewport_height
    );
    if ratio > 1.0 {
        let device_width = f64::from(css_width) * ratio;
        assert!(
            (f64::from(panel.width) - device_width).abs() <= 2.0,
            "a panel frame {} px wide for {css_width} css px at {ratio}",
            panel.width
        );
    }
    assert!(rig.frames.borrow().is_empty(), "nothing goes out unwatched");

    let page = rig.state("alpha").active_page_id;
    for (owner, seen) in [(PHONE, 1), (PC, 2)] {
        rig.remote(
            "alpha",
            owner,
            json!({ "kind": "stream", "on": true, "maxFps": 10 }),
        )
        .expect("a stream to start");
        let frames = rig.frames.clone();
        rig.ui.wait_until(
            &format!("a frame for {owner}"),
            Duration::from_secs(5),
            move || frames.borrow().len() >= seen,
        );
        let frames = rig.frames.borrow();
        let newest = frames.last().expect("a frame");
        assert_eq!(newest.page_id, page, "a frame of the active page");
        let jpeg = base64::engine::general_purpose::STANDARD
            .decode(&newest.data)
            .expect("a frame is standard base64");
        assert_eq!(
            jpeg_size(&jpeg),
            Some((newest.width, newest.height)),
            "a sound JPEG"
        );
    }

    for owner in [PHONE, PC] {
        rig.remote("alpha", owner, json!({ "kind": "stream", "on": false }))
            .expect("a stream to stop");
    }
    rig.engine.set_panel("alpha", None).expect("hide the panel");
}

fn mac_text() -> Option<String> {
    // SAFETY: a constant string AppKit defines, never changed.
    NSPasteboard::generalPasteboard()
        .stringForType(unsafe { NSPasteboardTypeString })
        .map(|text| text.to_string())
}

fn set_mac_text(text: &str) {
    let mac = NSPasteboard::generalPasteboard();
    mac.clearContents();
    // SAFETY: as in `mac_text`.
    assert!(mac.setString_forType(&NSString::from_str(text), unsafe { NSPasteboardTypeString }));
}

/// The text that was on the person's clipboard, put back when the test ends, passed or not.
struct Restore(Option<String>);

impl Drop for Restore {
    fn drop(&mut self) {
        if let Some(text) = &self.0 {
            set_mac_text(text);
        }
    }
}

/// The person presses Command and `letter` (key code `code`) on the panel's page.
fn command_key(rig: &Rig, letter: &str, code: u16) {
    for down in [true, false] {
        rig.engine.person_input(
            "alpha",
            &PersonInput::Key {
                down,
                chars: letter.to_owned(),
                chars_ign: letter.to_owned(),
                code,
                mods: 1 << 20,
                repeat: false,
            },
        );
    }
}

/// Copy, cut and paste between the panel's page and the Mac, whose clipboard Chrome does not share.
#[test]
fn copy_cut_and_paste_reach_the_mac_clipboard() {
    if common::skip() {
        return;
    }
    let _restore = Restore(mac_text());
    let mut rig = Rig::new();
    rig.open("alpha");
    rig.load("alpha", "controls.html");
    let (engine, bot) = (rig.engine.clone(), rig.bot("alpha"));
    rig.ui
        .run(async move {
            engine
                .control(&bot, BrowserControl::Human, "local", true, None)
                .await
        })
        .expect("take control on the Mac");
    let on_mac = |rig: &mut Rig, expected: &'static str| {
        rig.ui.wait_until(
            &format!("{expected:?} on the Mac's clipboard"),
            Duration::from_secs(10),
            move || mac_text().as_deref() == Some(expected),
        );
    };
    let value = "document.getElementById('person').value";

    // Copy: the page's selected text reaches the Mac.
    set_mac_text("from the Mac");
    rig.eval("alpha", "(() => { getSelection().selectAllChildren(document.getElementById('copy')); return ''; })()");
    command_key(&rig, "c", 8);
    on_mac(&mut rig, "copy-me-4417");

    // Paste: what the Mac holds now, not what the page copied before.
    set_mac_text("déjà vu from the Mac");
    rig.eval(
        "alpha",
        "(() => { document.getElementById('person').focus(); return ''; })()",
    );
    command_key(&rig, "v", 9);
    rig.eval_until(
        "alpha",
        value,
        "déjà vu from the Mac",
        Duration::from_secs(10),
    );

    // Copy with nothing selected leaves the Mac's clipboard alone; the cut after it takes the text along.
    set_mac_text("kept");
    command_key(&rig, "c", 8);
    rig.ui.settle(Duration::from_secs(2));
    assert_eq!(mac_text().as_deref(), Some("kept"));
    command_key(&rig, "a", 0);
    command_key(&rig, "x", 7);
    on_mac(&mut rig, "déjà vu from the Mac");
    rig.eval_until("alpha", value, "", Duration::from_secs(5));
}

/// Signing in where a controlled browser is refused: the page sees an ordinary Chrome, and what it stored is there once
/// the bot's browser is back.
#[test]
fn a_sign_in_in_an_ordinary_chrome_window_carries_over() {
    if common::skip() {
        return;
    }
    let mut rig = Rig::new();
    rig.open("alpha");
    let (engine, bot) = (rig.engine.clone(), rig.bot("alpha"));
    rig.ui
        .run(async move {
            engine
                .control(&bot, BrowserControl::Human, "local", true, None)
                .await
        })
        .expect("take control on the Mac");

    let (engine, bot) = (rig.engine.clone(), rig.bot("alpha"));
    let url = rig.server.url("sign-in.html");
    let state = rig
        .ui
        .run(async move {
            let person = async {
                common::after(Duration::from_secs(10)).await;
                assert!(engine.begin_tool(&bot).await.is_err(), "the bot waits");
                assert!(engine.signed_in("alpha"), "a sign-in waits for Done");
            };
            futures::join!(engine.sign_in(&bot, vec![url]), person).0
        })
        .expect("the bot's browser to come back");

    assert_eq!(state.control, BrowserControl::Human);
    rig.eval_until(
        "alpha",
        "document.cookie",
        "controlled=false",
        Duration::from_secs(10),
    );
}

/// Quitting Tjommie, or switching the bot's browser off, during a sign-in takes the ordinary window along.
#[test]
fn a_sign_in_ends_with_the_app_or_the_bots_browser() {
    use desktop_host::browser::engine::{BotEvent, EngineError};

    if common::skip() {
        return;
    }
    for quits in [true, false] {
        let mut rig = Rig::new();
        rig.open("alpha");
        let (engine, bot) = (rig.engine.clone(), rig.bot("alpha"));
        let url = rig.server.url("sign-in.html");
        let ended = rig.ui.run(async move {
            engine
                .control(&bot, BrowserControl::Human, "local", true, None)
                .await?;
            let ending = async {
                common::after(Duration::from_secs(10)).await;
                if quits {
                    engine.close_all().await.expect("close every browser");
                } else {
                    let id = "alpha".to_owned();
                    let off = BotEvent::Updated { id, browser: false };
                    engine.on_bot_event(off).await;
                }
            };
            // Well before the wait for the cookies would be over.
            let signing = engine.sign_in(&bot, vec![url]);
            let both = futures::future::join(signing, ending);
            let late = common::after(Duration::from_secs(25));
            futures::pin_mut!(both, late);
            match futures::future::select(both, late).await {
                futures::future::Either::Left(((result, ()), _)) => result,
                futures::future::Either::Right(_) => panic!("the window stayed open"),
            }
        });
        assert!(matches!(ended, Err(EngineError::NotOpen)));
    }
}

/// The minute after an agent's work starts only once its downloads are in.
#[test]
fn a_download_still_on_its_way_keeps_a_finished_agents_browser_open() {
    if common::skip() {
        return;
    }
    let mut rig = Rig::new();
    rig.load("alpha", "blank.html");
    rig.eval("alpha", "(location.href = '/slow-download', 'asked')");
    let folder = std::path::PathBuf::from(rig.bot("alpha").home_folder).join("browser-files");
    let files = || -> Vec<String> {
        let entries = std::fs::read_dir(&folder).into_iter().flatten().flatten();
        entries
            .map(|entry| entry.file_name().to_string_lossy().into_owned())
            .collect()
    };
    let begun = || !files().is_empty();
    rig.ui
        .wait_until("the download to begin", Duration::from_secs(4), begun);

    let minutes = |rig: &mut Rig, minutes: u64| {
        let (engine, later) = (rig.engine.clone(), Duration::from_secs(60 * minutes + 1));
        rig.ui
            .run(async move { engine.tick(Instant::now() + later).await });
        !rig.engine.tab_ids("alpha").is_empty()
    };
    assert!(minutes(&mut rig, 1), "closed under a download");
    let saved = || files().iter().any(|name| name.ends_with("-slow.txt"));
    rig.ui
        .wait_until("the file", Duration::from_secs(20), saved);
    assert!(!minutes(&mut rig, 3), "left open after the download");
}
