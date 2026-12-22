//! What the desktop and the browser helper say to each other over the helper's fd 3 (plan B1). A frame is a `u32`
//! little-endian length, then one kind byte, then the body; the length counts the kind byte and the body and is at
//! most [`MAX_FRAME`]. A control frame's body is the JSON of [`Request`] (desktop → helper) or [`FromHelper`]
//! (helper → desktop). A bulk frame's body is a `u32` little-endian header length, a small JSON header
//! ([`BulkHeader`]) and raw bytes (a PNG).

use std::io::{self, Read, Write};

use serde::{Deserialize, Serialize};

/// Bumped whenever a message changes shape; the desktop refuses a helper that answers another version.
pub const WIRE_VERSION: u32 = 4;

/// The largest frame either side sends or accepts: 16 MB.
pub const MAX_FRAME: usize = 16 * 1024 * 1024;

const KIND_CONTROL: u8 = 0;
const KIND_BULK: u8 = 1;

/// One request from the desktop. The helper answers each with a [`FromHelper::Reply`] (or a bulk frame for
/// [`ToHelper::Snapshot`]) carrying the same `id`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Request {
    pub id: u64,
    pub body: ToHelper,
}

/// The page's size in points.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Viewport {
    pub width: u32,
    pub height: u32,
}

impl Default for Viewport {
    fn default() -> Self {
        Self {
            width: 1280,
            height: 800,
        }
    }
}

/// Why a page must be awake. Every need but `None` keeps its window on screen, invisible (plan B1 "window per need").
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum PageNeed {
    Shown,
    Streaming,
    Tool,
    None,
}

/// A navigation a person or a tool asks for (the helper's side of `NativeBrowserUiCommand`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "op", rename_all = "camelCase")]
pub enum Nav {
    Navigate { url: String },
    Back,
    Forward,
    Reload,
    Stop,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "t", rename_all = "camelCase")]
pub enum ToHelper {
    /// First message. `live_stores` are the data store ids still in use: the helper removes every other one, before
    /// any page opens (removal never works once a store was used in the process).
    Hello {
        wire_version: u32,
        live_stores: Vec<String>,
    },
    /// Opens a page for a bot in the data store `store` (a UUID) and starts loading `url`. Replies when the page exists.
    OpenPage {
        page: String,
        bot: String,
        store: String,
        viewport: Viewport,
        url: String,
    },
    ClosePage {
        page: String,
    },
    SetNeed {
        page: String,
        need: PageNeed,
    },
    /// One DevTools-shaped command; `params` and the reply are JSON text, as with WebView2.
    Cdp {
        page: String,
        method: String,
        params: String,
    },
    /// A navigation; replies `true` when it ended well, `false` when it failed.
    Ui {
        page: String,
        nav: Nav,
    },
    /// A PNG of the page, `width` points wide; the reply is a bulk frame.
    Snapshot {
        page: String,
        width: u32,
    },
    /// Removes every kind of website data from a store (its bot is deleted).
    ClearStore {
        store: String,
    },
    /// Where the desktop panel shows the page (plan B3): a rectangle in Cocoa's global screen coordinates, in points
    /// (origin at the bottom left of the main display). The helper moves the page's invisible window there, so the
    /// page takes that size and the backing scale of that display, then answers with a [`FromHelper::LayerContext`].
    Place {
        page: String,
        x: f64,
        y: f64,
        width: f64,
        height: f64,
    },
    /// "Open in window": shows the page's own window as a normal window a person can use (`show`), or makes it
    /// invisible again.
    ShowWindow {
        page: String,
        show: bool,
    },
    /// A person's own mouse, wheel or key on the panel's page (plan B3 "input capture"), given to the page as the
    /// native event it was. Replies once the page has it.
    Person {
        page: String,
        input: PersonInput,
    },
    /// The helper's WebContent processes and its memory.
    Stats,
    Shutdown,
    /// Starts, stops or re-snapshots the page's DOM recorder (plan B5a); replies `true`.
    Mirror {
        page: String,
        op: MirrorOp,
    },
    /// Fetches one resource the page's recorded events referenced, with the page's cookies, User-Agent and Referer.
    /// The reply is the JSON of `{contentType, data}` (`data` base64).
    Resource {
        page: String,
        url: String,
    },
}

/// What [`ToHelper::Mirror`] asks of a page's recorder.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum MirrorOp {
    Start,
    Stop,
    Snapshot,
}

/// Which mouse event a person made on the panel's page.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum MouseEvent {
    Down,
    Up,
    Dragged,
    Moved,
    RightDown,
    RightUp,
}

/// One of a person's own input events on the panel's page, in the page's points from its top left. `mods` is the
/// `NSEventModifierFlags` bits.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum PersonInput {
    Mouse {
        event: MouseEvent,
        x: f64,
        y: f64,
        clicks: i64,
        mods: u64,
    },
    /// A scroll: the `CGEvent` bytes of the person's own wheel or trackpad event, so its phase and momentum survive
    /// (WebKit), and how far it scrolls in CSS pixels, down and right positive (Chrome).
    Wheel {
        x: f64,
        y: f64,
        cg: Vec<u8>,
        #[serde(default)]
        dx: f64,
        #[serde(default)]
        dy: f64,
    },
    /// A key: what it types (`chars`), what it would type without modifiers, its key code and modifiers.
    Key {
        down: bool,
        chars: String,
        chars_ign: String,
        code: u16,
        mods: u64,
        repeat: bool,
    },
}

/// What the start-up check found (plan B1 "SPI check"): each entry is whether that private call works here.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SpiReport {
    /// `_setWindowOcclusionDetectionEnabled:` exists and a covered invisible page keeps its frame rate.
    pub occlusion: bool,
    /// `_simulateMouseMove:` exists and a page sees `:hover`.
    pub hover: bool,
    /// `+[NSEvent pressedMouseButtons]` can be swapped and put back (a drag's `buttons == 1`).
    pub buttons: bool,
    /// The private drag call delivers a trusted `drop`.
    pub drag: bool,
    /// `dataStoreForIdentifier:` and `fetchAllDataStoreIdentifiers:` exist.
    pub stores: bool,
}

/// A page's WebContent process.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PagePid {
    pub page: String,
    pub pid: i32,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "t", rename_all = "camelCase")]
pub enum FromHelper {
    HelloReply {
        wire_version: u32,
        helper_version: String,
        macos: String,
        spi: SpiReport,
    },
    Reply {
        id: u64,
        result: Result<String, String>,
    },
    /// A DevTools-shaped event a page raised (`Runtime.bindingCalled`, `Page.frameNavigated`, ...).
    CdpEvent {
        page: String,
        method: String,
        params: String,
    },
    /// A main-frame navigation started; its document has not arrived yet.
    Loading { page: String },
    /// A main-frame document began loading.
    NewDocument { page: String },
    Navigated {
        page: String,
        url: String,
        title: String,
    },
    /// The page's WebContent process died; the helper is reloading it.
    PageCrashed { page: String },
    /// A checked batch of rrweb events from the page's recorder; `snapshot` when it starts with a full snapshot.
    Recorder {
        page: String,
        snapshot: bool,
        events: Vec<serde_json::Map<String, serde_json::Value>>,
    },
    /// The id of the CoreAnimation context that carries the page's own layer (plan B3): the desktop hosts it in a
    /// `CALayerHost`. Sent after each [`ToHelper::Place`], and again whenever the page's layer changes (a reload after
    /// a WebContent crash).
    LayerContext { page: String, context_id: u32 },
    /// The cursor the page shows where a person points: a CSS cursor name (`default`, `pointer`, `text`, ...), with
    /// `auto` resolved.
    Cursor { page: String, cursor: String },
    /// A person closed the page's "Open in window" window; the page is invisible again.
    WindowClosed { page: String },
}

/// The reply to [`ToHelper::Stats`], as the JSON text of a [`FromHelper::Reply`].
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct HelperStats {
    pub pids: Vec<PagePid>,
    /// WebContent processes still alive that belong to no open page.
    pub strays: Vec<i32>,
    /// The helper's peak resident memory, in bytes.
    pub footprint: u64,
}

/// The header of a bulk frame: the request it answers.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BulkHeader {
    pub id: u64,
}

/// One decoded frame.
#[derive(Debug, Clone, PartialEq)]
pub enum Frame {
    Control(Vec<u8>),
    Bulk { header: BulkHeader, data: Vec<u8> },
}

fn too_big(len: usize) -> io::Error {
    io::Error::new(
        io::ErrorKind::InvalidData,
        format!("a frame of {len} bytes is over the {MAX_FRAME} byte limit"),
    )
}

fn bad(message: impl Into<String>) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, message.into())
}

fn write_raw(out: &mut impl Write, kind: u8, parts: &[&[u8]]) -> io::Result<()> {
    let len = 1 + parts.iter().map(|part| part.len()).sum::<usize>();
    if len > MAX_FRAME {
        return Err(too_big(len));
    }
    let prefix = u32::try_from(len).map_err(|_| too_big(len))?;
    let mut frame = Vec::with_capacity(4 + len);
    frame.extend_from_slice(&prefix.to_le_bytes());
    frame.push(kind);
    for part in parts {
        frame.extend_from_slice(part);
    }
    out.write_all(&frame)?;
    out.flush()
}

/// Writes one control frame: `message` as JSON.
pub fn write_control<T: Serialize>(out: &mut impl Write, message: &T) -> io::Result<()> {
    let body = serde_json::to_vec(message).map_err(|error| bad(error.to_string()))?;
    write_raw(out, KIND_CONTROL, &[&body])
}

/// Writes one bulk frame.
pub fn write_bulk(out: &mut impl Write, header: &BulkHeader, data: &[u8]) -> io::Result<()> {
    let head = serde_json::to_vec(header).map_err(|error| bad(error.to_string()))?;
    let head_len = u32::try_from(head.len()).map_err(|_| too_big(head.len()))?;
    write_raw(out, KIND_BULK, &[&head_len.to_le_bytes(), &head, data])
}

/// Reads one frame. `Ok(None)` is a clean end (the other side closed between frames).
pub fn read_frame(input: &mut impl Read) -> io::Result<Option<Frame>> {
    let mut prefix = [0_u8; 4];
    match input.read_exact(&mut prefix) {
        Ok(()) => {}
        Err(error) if error.kind() == io::ErrorKind::UnexpectedEof => return Ok(None),
        Err(error) => return Err(error),
    }
    let len = usize::try_from(u32::from_le_bytes(prefix)).map_err(|_| bad("frame length"))?;
    if len > MAX_FRAME {
        return Err(too_big(len));
    }
    if len == 0 {
        return Err(bad("an empty frame"));
    }
    let mut body = vec![0_u8; len];
    input.read_exact(&mut body)?;
    let (kind, rest) = body.split_first().ok_or_else(|| bad("an empty frame"))?;
    match *kind {
        KIND_CONTROL => Ok(Some(Frame::Control(rest.to_vec()))),
        KIND_BULK => {
            let (head_len, rest) = rest
                .split_first_chunk::<4>()
                .ok_or_else(|| bad("a bulk frame without a header length"))?;
            let head_len = usize::try_from(u32::from_le_bytes(*head_len))
                .map_err(|_| bad("bulk header length"))?;
            if head_len > rest.len() {
                return Err(bad("a bulk header longer than its frame"));
            }
            let (head, data) = rest.split_at(head_len);
            let header = serde_json::from_slice(head).map_err(|error| bad(error.to_string()))?;
            Ok(Some(Frame::Bulk {
                header,
                data: data.to_vec(),
            }))
        }
        other => Err(bad(format!("unknown frame kind {other}"))),
    }
}

/// Decodes a control frame's body.
pub fn decode<T: for<'de> Deserialize<'de>>(body: &[u8]) -> io::Result<T> {
    serde_json::from_slice(body).map_err(|error| bad(error.to_string()))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn round_trip<T: Serialize + for<'de> Deserialize<'de> + PartialEq + std::fmt::Debug>(
        message: T,
    ) {
        let mut bytes = Vec::new();
        write_control(&mut bytes, &message).unwrap();
        let mut input = bytes.as_slice();
        let Some(Frame::Control(body)) = read_frame(&mut input).unwrap() else {
            panic!("not a control frame");
        };
        assert_eq!(decode::<T>(&body).unwrap(), message);
        assert!(read_frame(&mut input).unwrap().is_none());
    }

    #[test]
    fn every_request_survives_the_wire() {
        let page = || "p1".to_string();
        for body in [
            ToHelper::Hello {
                wire_version: WIRE_VERSION,
                live_stores: vec!["A".into()],
            },
            ToHelper::OpenPage {
                page: page(),
                bot: "b".into(),
                store: "S".into(),
                viewport: Viewport::default(),
                url: "about:blank".into(),
            },
            ToHelper::ClosePage { page: page() },
            ToHelper::SetNeed {
                page: page(),
                need: PageNeed::Tool,
            },
            ToHelper::Cdp {
                page: page(),
                method: "Runtime.evaluate".into(),
                params: r#"{"expression":"1"}"#.into(),
            },
            ToHelper::Ui {
                page: page(),
                nav: Nav::Navigate {
                    url: "https://example.com/".into(),
                },
            },
            ToHelper::Ui {
                page: page(),
                nav: Nav::Back,
            },
            ToHelper::Snapshot {
                page: page(),
                width: 800,
            },
            ToHelper::ClearStore { store: "S".into() },
            ToHelper::Place {
                page: page(),
                x: 10.5,
                y: -20.0,
                width: 640.0,
                height: 480.0,
            },
            ToHelper::ShowWindow {
                page: page(),
                show: true,
            },
            ToHelper::Person {
                page: page(),
                input: PersonInput::Mouse {
                    event: MouseEvent::RightDown,
                    x: 1.5,
                    y: 2.0,
                    clicks: 2,
                    mods: 1 << 20,
                },
            },
            ToHelper::Person {
                page: page(),
                input: PersonInput::Wheel {
                    x: 3.0,
                    y: 4.0,
                    cg: vec![1, 2, 3],
                    dx: 0.0,
                    dy: -40.0,
                },
            },
            ToHelper::Person {
                page: page(),
                input: PersonInput::Key {
                    down: true,
                    chars: "é".into(),
                    chars_ign: "e".into(),
                    code: 14,
                    mods: 0,
                    repeat: false,
                },
            },
            ToHelper::Stats,
            ToHelper::Shutdown,
            ToHelper::Mirror {
                page: page(),
                op: MirrorOp::Snapshot,
            },
            ToHelper::Resource {
                page: page(),
                url: "https://example.com/a.css".into(),
            },
        ] {
            round_trip(Request { id: 7, body });
        }
    }

    #[test]
    fn every_helper_message_survives_the_wire() {
        for message in [
            FromHelper::HelloReply {
                wire_version: WIRE_VERSION,
                helper_version: "0.9.0".into(),
                macos: "27.0".into(),
                spi: SpiReport {
                    occlusion: true,
                    hover: true,
                    buttons: false,
                    drag: false,
                    stores: true,
                },
            },
            FromHelper::Reply {
                id: 3,
                result: Ok("{}".into()),
            },
            FromHelper::Reply {
                id: 4,
                result: Err("the page is gone".into()),
            },
            FromHelper::CdpEvent {
                page: "p".into(),
                method: "Runtime.bindingCalled".into(),
                params: "{}".into(),
            },
            FromHelper::Loading { page: "p".into() },
            FromHelper::NewDocument { page: "p".into() },
            FromHelper::Navigated {
                page: "p".into(),
                url: "https://example.com/".into(),
                title: "Example".into(),
            },
            FromHelper::PageCrashed { page: "p".into() },
            FromHelper::Recorder {
                page: "p".into(),
                snapshot: true,
                events: vec![
                    serde_json::json!({"type": 4, "timestamp": 1, "data": {"href": "https://example.com/"}})
                        .as_object()
                        .cloned()
                        .unwrap_or_default(),
                ],
            },
            FromHelper::LayerContext {
                page: "p".into(),
                context_id: 0xdead_beef,
            },
            FromHelper::Cursor {
                page: "p".into(),
                cursor: "pointer".into(),
            },
            FromHelper::WindowClosed { page: "p".into() },
        ] {
            round_trip(message);
        }
        let stats = HelperStats {
            pids: vec![PagePid {
                page: "p".into(),
                pid: 42,
            }],
            strays: vec![43],
            footprint: 1 << 20,
        };
        let text = serde_json::to_string(&stats).unwrap();
        assert_eq!(serde_json::from_str::<HelperStats>(&text).unwrap(), stats);
    }

    #[test]
    fn a_bulk_frame_keeps_its_header_and_bytes() {
        let mut bytes = Vec::new();
        let data = [0x89, b'P', b'N', b'G', 0, 1, 2];
        write_bulk(&mut bytes, &BulkHeader { id: 9 }, &data).unwrap();
        let frame = read_frame(&mut bytes.as_slice()).unwrap();
        assert_eq!(
            frame,
            Some(Frame::Bulk {
                header: BulkHeader { id: 9 },
                data: data.to_vec()
            })
        );
    }

    #[test]
    fn a_frame_over_the_limit_is_refused_both_ways() {
        let mut bytes = Vec::new();
        let data = vec![0_u8; MAX_FRAME];
        assert!(write_bulk(&mut bytes, &BulkHeader { id: 1 }, &data).is_err());
        assert!(bytes.is_empty(), "nothing is written for a refused frame");

        let mut forged = u32::try_from(MAX_FRAME + 1).unwrap().to_le_bytes().to_vec();
        forged.push(KIND_CONTROL);
        let error = read_frame(&mut forged.as_slice()).unwrap_err();
        assert_eq!(error.kind(), io::ErrorKind::InvalidData);
    }

    #[test]
    fn a_frame_at_the_limit_passes() {
        let mut bytes = Vec::new();
        let head = serde_json::to_vec(&BulkHeader { id: 1 }).unwrap();
        let data = vec![7_u8; MAX_FRAME - 1 - 4 - head.len()];
        write_bulk(&mut bytes, &BulkHeader { id: 1 }, &data).unwrap();
        let Some(Frame::Bulk { data: read, .. }) = read_frame(&mut bytes.as_slice()).unwrap()
        else {
            panic!("not a bulk frame");
        };
        assert_eq!(read.len(), data.len());
    }

    #[test]
    fn a_cut_frame_and_a_strange_kind_are_errors() {
        let mut bytes = Vec::new();
        write_control(&mut bytes, &ToHelper::Stats).unwrap();
        bytes.truncate(bytes.len() - 1);
        assert!(read_frame(&mut bytes.as_slice()).is_err());

        let strange = [1_u8, 0, 0, 0, 9];
        assert!(read_frame(&mut strange.as_slice()).is_err());
        let empty = [0_u8, 0, 0, 0];
        assert!(read_frame(&mut empty.as_slice()).is_err());
    }
}
