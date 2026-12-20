//! The Mac browser built into the panel, with Chrome as the engine: a phone that watches gets live JPEG frames, and once
//! it takes control its clicks, typing and keys land on the page over CDP. Needs a Mac with Chrome installed; runs only
//! with `TJOMMIE_WEBKIT_IT=1 TJOMMIE_BROWSER_ENGINE=chrome` (the Duet run), otherwise each test returns at once.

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

use std::time::Duration;

use base64::Engine as _;
use common::Rig;
use desktop_host::browser::engine::Reply;
use desktop_host::browser::stream::jpeg_size;
use protocol::browser::BrowserState;
use serde_json::{Value, json};

const PHONE: &str = "rpc:phone";

/// `true` (and says why) unless this run drives Chrome.
fn skip() -> bool {
    if common::skip() {
        return true;
    }
    let chrome = std::env::var("TJOMMIE_BROWSER_ENGINE").is_ok_and(|engine| engine == "chrome");
    if !chrome {
        eprintln!("skipped: set TJOMMIE_BROWSER_ENGINE=chrome to run the Chrome panel tests");
    }
    !chrome
}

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
    if skip() {
        return;
    }
    let mut rig = Rig::new();
    rig.open("alpha");
    rig.load("alpha", "controls.html");

    // Frames out: the stream sends valid JPEGs whose size is their own.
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
