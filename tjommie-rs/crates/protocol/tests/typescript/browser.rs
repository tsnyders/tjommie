//! `browser.test.ts`

use super::{invalid, params, rejects, round_trip, with, without};
use protocol::browser::{BrowserFrameResult, BrowserState, BrowserStreamFrame};
use protocol::wire::Empty;
use serde_json::{Value, json};

fn target() -> Value {
    json!({ "botId": "b1", "generation": "generation", "pageId": "page" })
}

#[test]
fn requires_a_page_and_session_generation_for_input() {
    rejects(
        "browser.input",
        json!({ "botId": "b1", "input": { "kind": "text", "text": "hello" } }),
    );
    let parsed = params(
        "browser.input",
        with(
            target(),
            json!({ "input": { "kind": "key", "action": "down", "key": "Control" } }),
        ),
    );
    for key in ["botId", "generation", "pageId"] {
        assert_eq!(parsed[key], target()[key]);
    }
}

#[test]
fn rejects_nonfinite_and_oversized_coordinate_and_viewport_payloads() {
    for x in [json!(-1), Value::Null, json!(5000)] {
        rejects(
            "browser.input",
            with(
                target(),
                json!({ "input": { "kind": "mouse", "action": "down", "x": x, "y": 0 } }),
            ),
        );
    }
    rejects(
        "browser.resize",
        with(target(), json!({ "width": 100_000, "height": 900 })),
    );
    rejects(
        "browser.input",
        with(
            target(),
            json!({ "input": { "kind": "text", "text": "x".repeat(100_001) } }),
        ),
    );
}

#[test]
fn keeps_frame_cursors_css_viewport_dimensions_and_input_layout_fences_on_the_wire() {
    let after = json!({ "streamId": "stream", "sequence": 3 });
    assert_eq!(
        params("browser.frame", json!({ "botId": "b1", "after": after }))["after"],
        after
    );
    let input = with(
        target(),
        json!({ "viewportRevision": 4, "input": { "kind": "text", "text": "hello" } }),
    );
    assert_eq!(
        params("browser.input", input.clone())["viewportRevision"],
        4
    );
    rejects(
        "browser.input",
        with(input, json!({ "viewportRevision": -1 })),
    );
    let result: BrowserFrameResult = round_trip(
        "browser.frame",
        json!({ "state": { "botId": "b1", "generation": "generation", "control": "bot", "activePageId": "page", "tabs": [], "dialog": null,
                "revision": 7, "viewportRevision": 4, "busy": true },
            "frame": { "data": "image", "mime": "image/jpeg", "width": 1280, "height": 800, "viewportWidth": 2560, "viewportHeight": 1600,
                "pageId": "page", "viewportRevision": 4, "streamId": "stream", "sequence": 3 } }),
    );
    let frame = result.frame.unwrap();
    assert_eq!(
        (frame.width, frame.viewport_width, frame.viewport_revision),
        (1280, Some(2560), Some(4))
    );
    assert_eq!(
        (result.state.revision, result.state.busy),
        (Some(7), Some(true))
    );
}

fn streamed() -> Value {
    json!({ "data": "image", "mime": "image/jpeg", "width": 1280, "height": 800, "viewportWidth": 1280, "viewportHeight": 800,
        "pageId": "page", "viewportRevision": 4, "streamId": "stream", "sequence": 9 })
}

#[test]
fn turns_the_stream_on_or_off_for_a_bot_with_an_optional_frame_rate_cap_of_1_to_60() {
    assert_eq!(
        params("browser.stream", json!({ "botId": "b1", "on": true })),
        json!({ "botId": "b1", "on": true })
    );
    assert_eq!(
        params(
            "browser.stream",
            json!({ "botId": "b1", "on": true, "maxFps": 60 })
        )["maxFps"],
        60
    );
    for max_fps in [json!(0), json!(61), json!(29.5), json!(-1)] {
        rejects(
            "browser.stream",
            json!({ "botId": "b1", "on": true, "maxFps": max_fps }),
        );
    }
    for bad in [
        json!({ "botId": "b1" }),
        json!({ "botId": "", "on": true }),
        json!({ "botId": "b1", "on": "yes" }),
    ] {
        rejects("browser.stream", bad);
    }
}

#[test]
fn answers_a_stream_request_with_the_browser_state_as_every_browser_method_does() {
    let state: BrowserState = round_trip(
        "browser.stream",
        json!({ "botId": "b1", "generation": "generation", "control": "bot", "activePageId": "page", "tabs": [], "dialog": null,
            "privateActive": false }),
    );
    assert_eq!(
        (state.bot_id.as_str(), state.private_active),
        ("b1", Some(false))
    );
}

#[test]
fn acknowledges_a_frame_by_bot_and_sequence() {
    assert_eq!(
        params("browser.streamAck", json!({ "botId": "b1", "sequence": 9 })),
        json!({ "botId": "b1", "sequence": 9 })
    );
    for sequence in [json!(-1), json!(1.5), json!("9")] {
        rejects(
            "browser.streamAck",
            json!({ "botId": "b1", "sequence": sequence }),
        );
    }
    rejects("browser.streamAck", json!({ "sequence": 9 }));
    let _: Empty = round_trip("browser.streamAck", json!({}));
}

#[test]
fn carries_a_frame_with_its_stream_id_and_ends_the_stream_with_a_null_frame() {
    let event: BrowserStreamFrame = round_trip(
        "browser.streamFrame",
        json!({ "botId": "b1", "frame": streamed() }),
    );
    let frame = event.frame.unwrap();
    assert_eq!(
        (frame.stream_id.as_deref(), frame.sequence),
        (Some("stream"), 9)
    );
    let ended: BrowserStreamFrame = round_trip(
        "browser.streamFrame",
        json!({ "botId": "b1", "frame": null }),
    );
    assert_eq!(ended.frame, None);
    invalid("browser.streamFrame", json!({ "botId": "b1" }));
    invalid(
        "browser.streamFrame",
        json!({ "botId": "b1", "frame": without(streamed(), "streamId") }),
    );
    invalid(
        "browser.streamFrame",
        json!({ "botId": "b1", "frame": with(streamed(), json!({ "mime": "image/png" })) }),
    );
}

/// `the phone page mirror wire (a Mac daemon)`: a Mac reads `manifest-macos.json` over `manifest.json`.
#[cfg(target_os = "macos")]
mod mirror {
    use super::{invalid, params, rejects, round_trip, target, with};
    use protocol::browser::mirror::{BrowserDomEvent, BrowserRegionFrame, BrowserResource};
    use protocol::wire::Empty;
    use serde_json::json;

    #[test]
    fn takes_taps_drags_and_scrolls_on_replica_nodes_and_every_input_the_base_takes() {
        let input = |input| params("browser.input", with(target(), json!({ "input": input })));
        assert_eq!(
            input(json!({ "kind": "tap", "nodeId": 42, "fx": 0.5, "fy": 1 }))["input"]["nodeId"],
            42
        );
        assert_eq!(
            input(json!({ "kind": "pointer", "nodeId": 7, "phase": "move", "fx": 0, "fy": 0.25 }))
                ["input"]["phase"],
            "move"
        );
        assert_eq!(
            input(json!({ "kind": "scroll", "x": 0, "y": 1200, "seq": 3 }))["input"]["seq"],
            3
        );
        assert_eq!(
            input(
                json!({ "kind": "scroll", "nodeId": 9, "frac": 0.4, "x": -20, "y": 30, "seq": 4 })
            )["input"]["frac"],
            0.4
        );
        assert_eq!(
            input(json!({ "kind": "text", "text": "hello" }))["input"]["text"],
            "hello"
        );
        for bad in [
            json!({ "kind": "tap", "nodeId": -1, "fx": 0, "fy": 0 }),
            json!({ "kind": "tap", "nodeId": 1.5, "fx": 0, "fy": 0 }),
            json!({ "kind": "tap", "nodeId": 1, "fx": 1.01, "fy": 0 }),
            json!({ "kind": "pointer", "nodeId": 1, "phase": "drag", "fx": 0, "fy": 0 }),
            json!({ "kind": "scroll", "x": 0, "y": 0 }),
            json!({ "kind": "scroll", "x": 0, "y": 0, "seq": 1, "frac": 2 }),
        ] {
            rejects("browser.input", with(target(), json!({ "input": bad })));
        }
    }

    #[test]
    fn asks_for_the_dom_stream_by_kind_and_pictures_when_left_out() {
        let on = json!({ "botId": "b1", "on": true });
        assert_eq!(
            params("browser.stream", with(on.clone(), json!({ "kind": "dom" }))),
            json!({ "botId": "b1", "on": true, "kind": "dom" })
        );
        assert_eq!(params("browser.stream", on.clone()), on);
        rejects("browser.stream", with(on, json!({ "kind": "video" })));
    }

    #[test]
    fn acknowledges_dom_batches_and_region_pictures() {
        let ack = json!({ "botId": "b1", "sequence": 2 });
        assert_eq!(
            params(
                "browser.streamAck",
                with(ack.clone(), json!({ "kind": "dom" }))
            )["kind"],
            "dom"
        );
        assert_eq!(
            params(
                "browser.streamAck",
                with(ack.clone(), json!({ "kind": "region", "regionId": "r1" }))
            )["regionId"],
            "r1"
        );
        assert_eq!(params("browser.streamAck", ack.clone()), ack);
        rejects(
            "browser.streamAck",
            with(ack, json!({ "kind": "region", "regionId": "" })),
        );
    }

    #[test]
    fn asks_for_a_snapshot_and_fetches_only_bounded_resources() {
        assert_eq!(
            params("browser.domSnapshot", json!({ "botId": "b1" })),
            json!({ "botId": "b1" })
        );
        round_trip::<Empty>("browser.domSnapshot", json!({}));
        let long = format!("https://example.test/{}", "a".repeat(8192));
        rejects("browser.resource", json!({ "botId": "b1", "url": long }));
        rejects("browser.resource", json!({ "botId": "b1", "url": "" }));
        let resource = json!({ "contentType": "image/png", "data": "aGk=" });
        round_trip::<BrowserResource>("browser.resource", resource);
        invalid(
            "browser.resource",
            json!({ "contentType": "image/png", "data": "not base64!" }),
        );
    }

    #[test]
    fn carries_dom_batches_in_order_and_region_pictures_that_a_null_removes() {
        let batch = json!({
            "botId": "b1", "streamId": "s1", "seq": 0, "snapshot": true,
            "events": [{ "type": 4, "timestamp": 1, "data": { "href": "https://example.test/" } }, { "type": 2, "timestamp": 2, "data": {} }],
        });
        round_trip::<BrowserDomEvent>("browser.domEvent", batch.clone());
        invalid(
            "browser.domEvent",
            with(batch.clone(), json!({ "events": [{ "timestamp": 1 }] })),
        );
        invalid("browser.domEvent", super::without(batch, "snapshot"));
        let region = json!({
            "botId": "b1", "streamId": "s1", "regionId": "r1", "nodeId": 12, "seq": 3,
            "rect": { "x": -4, "y": 10, "width": 300, "height": 150 }, "width": 600, "height": 300, "jpeg": "aGk=",
        });
        round_trip::<BrowserRegionFrame>("browser.regionFrame", region.clone());
        let removed = round_trip::<BrowserRegionFrame>(
            "browser.regionFrame",
            with(region.clone(), json!({ "jpeg": null })),
        );
        assert!(removed.jpeg.is_none());
        invalid(
            "browser.regionFrame",
            with(region.clone(), json!({ "jpeg": "x".repeat(1_400_000) })),
        );
        invalid(
            "browser.regionFrame",
            with(
                region,
                json!({ "rect": { "x": 0, "y": 0, "width": -1, "height": 1 } }),
            ),
        );
    }
}
