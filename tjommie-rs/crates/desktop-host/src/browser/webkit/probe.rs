//! `tjommie-browser-helper --probe`: runs the start-up SPI check on its own, then the drag probe (plan B1 "Private
//! drag call"), and prints both as one JSON line, for CI and for a person checking a new macOS.
//!
//! The drag probe drags a `draggable` box onto a drop zone in a fixture page with the same mouse events the tools send,
//! and reports which drag events the page saw and whether they were trusted, and whether WebKit asked AppKit for a
//! native drag session. macOS WebKit has no private "simulate a drag" call (its `_simulate…` drag calls are iOS
//! only), so a trusted `drop` would need a forged `NSDraggingInfo`; B1 blocks the native session instead (see
//! [`spi::block_native_drags`]) and the verdict is recorded as `drag: false` unless this probe sees a trusted drop.

use std::cell::RefCell;
use std::rc::Rc;
use std::time::{Duration, Instant};

use futures::executor::LocalPool;
use objc2::MainThreadMarker;
use objc2::rc::autoreleasepool;
use objc2_app_kit::{NSApplication, NSApplicationActivationPolicy};
use serde_json::{Value, json};

use super::page::{self, Page};
use super::wire::{Nav, PageNeed, Viewport};
use super::{helper_main, rt, shim, spi};

const PROBE_WAIT: Duration = Duration::from_secs(20);
const PAGE_ID: &str = "drag-probe";

/// The fixture: a red box to drag at (20,20)–(120,120) and a green drop zone at (300,20)–(450,170). Every drag event
/// is recorded as `{type: isTrusted}` in `window.__drag`.
const FIXTURE: &str = r#"(() => {
  document.body.innerHTML = '<div id="src" draggable="true" style="position:absolute;left:20px;top:20px;width:100px;height:100px;background:#c00"></div>'
    + '<div id="dst" style="position:absolute;left:300px;top:20px;width:150px;height:150px;background:#0a0"></div>';
  window.__drag = {};
  for (const type of ['pointerdown', 'dragstart', 'drag', 'dragenter', 'dragover', 'drop', 'dragend', 'pointerup']) {
    document.addEventListener(type, (event) => { window.__drag[type] = event.isTrusted; }, true);
  }
  const dst = document.getElementById('dst');
  dst.addEventListener('dragenter', (event) => event.preventDefault());
  dst.addEventListener('dragover', (event) => event.preventDefault());
  dst.addEventListener('drop', (event) => event.preventDefault());
  return true;
})()"#;

pub(super) fn run(mtm: MainThreadMarker) -> u8 {
    let report = spi::report();
    let drag = drag(mtm);
    println!(
        "{}",
        json!({ "spi": report, "choice": format!("{:?}", spi::choose(&report)), "drag": drag })
    );
    0
}

/// Runs AppKit and the probe task until the probe ends or [`PROBE_WAIT`] passes.
fn drag(mtm: MainThreadMarker) -> Value {
    let app = NSApplication::sharedApplication(mtm);
    let _ = app.setActivationPolicy(NSApplicationActivationPolicy::Accessory);
    app.finishLaunching();
    let blocked = spi::block_native_drags();
    let mut pool = LocalPool::new();
    rt::set_spawner(pool.spawner());
    let result: Rc<RefCell<Option<Value>>> = Rc::new(RefCell::new(None));
    let into = result.clone();
    rt::spawn(async move {
        let found = fixture(mtm)
            .await
            .unwrap_or_else(|error| json!({ "error": error }));
        *into.borrow_mut() = Some(found);
    });
    let deadline = Instant::now() + PROBE_WAIT;
    while result.borrow().is_none() && Instant::now() < deadline {
        autoreleasepool(|_| helper_main::pump(&app, 0.005));
        rt::fire_timers();
        pool.run_until_stalled();
    }
    if let Some(open) = page::remove(PAGE_ID) {
        open.close();
    }
    let mut found = result
        .take()
        .unwrap_or_else(|| json!({ "error": "the drag probe timed out" }));
    if let Some(fields) = found.as_object_mut() {
        fields.insert("sessionBlocked".into(), json!(blocked));
        fields.insert(
            "nativeSessionRequests".into(),
            json!(spi::native_drag_requests()),
        );
    }
    found
}

async fn mouse(page: &Page, kind: &str, x: f64, y: f64, buttons: u32) -> Result<(), String> {
    let params = json!({ "type": kind, "x": x, "y": y, "button": "left", "buttons": buttons, "clickCount": 1 });
    shim::dispatch(page, "Input.dispatchMouseEvent", &params.to_string()).await?;
    rt::sleep(Duration::from_millis(50)).await;
    Ok(())
}

async fn evaluate(page: &Page, expression: &str) -> Result<Value, String> {
    let params = json!({ "expression": expression, "returnByValue": true });
    let reply = shim::dispatch(page, "Runtime.evaluate", &params.to_string()).await?;
    let reply: Value = serde_json::from_str(&reply).map_err(|error| error.to_string())?;
    Ok(reply
        .pointer("/result/value")
        .cloned()
        .unwrap_or(Value::Null))
}

async fn fixture(mtm: MainThreadMarker) -> Result<Value, String> {
    let store = uuid::Uuid::new_v4().to_string().to_uppercase();
    let page = Page::open(mtm, PAGE_ID, &store, Viewport::default())?;
    page.set_need(PageNeed::Tool);
    page.navigate(&Nav::Navigate {
        url: "about:blank".to_owned(),
    })
    .await?;
    evaluate(&page, FIXTURE).await?;
    mouse(&page, "mouseMoved", 70.0, 70.0, 0).await?;
    mouse(&page, "mousePressed", 70.0, 70.0, 1).await?;
    for (x, y) in [
        (80.0, 75.0),
        (120.0, 80.0),
        (250.0, 90.0),
        (360.0, 90.0),
        (375.0, 95.0),
    ] {
        mouse(&page, "mouseMoved", x, y, 1).await?;
    }
    mouse(&page, "mouseReleased", 375.0, 95.0, 0).await?;
    rt::sleep(Duration::from_millis(500)).await;
    let seen = evaluate(&page, "window.__drag").await?;
    let trusted_drop = seen.get("drop").and_then(Value::as_bool) == Some(true);
    Ok(json!({ "events": seen, "trustedDrop": trusted_drop }))
}
