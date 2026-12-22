//! `browser.ts`

use serde::{Deserialize, Serialize};

pub const BROWSER_START_URL: &str = "https://duckduckgo.com/";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum BrowserControl {
    Human,
    Bot,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BrowserTab {
    pub id: String,
    pub url: String,
    pub title: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BrowserDialog {
    pub page_id: String,
    #[serde(rename = "type")]
    pub kind: String,
    pub message: String,
    pub default_value: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BrowserState {
    pub bot_id: String,
    pub generation: String,
    pub control: BrowserControl,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub control_epoch: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub private_epoch: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub private_active: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub can_control: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub revision: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub viewport_revision: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub busy: Option<bool>,
    pub active_page_id: Option<String>,
    pub tabs: Vec<BrowserTab>,
    pub dialog: Option<BrowserDialog>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum MouseAction {
    Move,
    Down,
    Up,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum KeyAction {
    Down,
    Up,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum MouseButton {
    Left,
    Middle,
    Right,
}

/// Coordinates are CSS pixels in the page's viewport.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(
    tag = "kind",
    rename_all = "lowercase",
    rename_all_fields = "camelCase"
)]
pub enum BrowserInput {
    Mouse {
        action: MouseAction,
        x: f64,
        y: f64,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        button: Option<MouseButton>,
    },
    Wheel {
        x: f64,
        y: f64,
        delta_x: f64,
        delta_y: f64,
    },
    Key {
        action: KeyAction,
        key: String,
    },
    Text {
        text: String,
    },
    /// The phone page mirror (a Mac only): a tap on a replica node or region picture, at a fraction of its box.
    #[cfg(target_os = "macos")]
    Tap {
        node_id: u32,
        fx: f64,
        fy: f64,
    },
    /// A drag on a region picture.
    #[cfg(target_os = "macos")]
    Pointer {
        node_id: u32,
        phase: mirror::PointerPhase,
        fx: f64,
        fy: f64,
    },
    /// The phone's scroll position of the page (no node) or a replica node in CSS px, or a wheel delta on a region picture;
    /// `frac` is the vertical position as a fraction of the range. The newest `seq` owns the position.
    #[cfg(target_os = "macos")]
    Scroll {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        node_id: Option<u32>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        frac: Option<f64>,
        x: f64,
        y: f64,
        seq: u64,
    },
}

/// The literal `"image/jpeg"`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum FrameMime {
    #[serde(rename = "image/jpeg")]
    Jpeg,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BrowserFrame {
    /// Standard base64.
    pub data: String,
    pub mime: FrameMime,
    pub width: u32,
    pub height: u32,
    pub sequence: u64,
    /// Encoded pixels can be downsampled. Input always uses the separately reported CSS viewport.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub viewport_width: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub viewport_height: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub page_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub viewport_revision: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stream_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub control_epoch: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub private_epoch: Option<u64>,
}

/// `browser.streamFrame`: a live frame for one connection, or `None` when the stream ended (a private interaction
/// began, the browser closed or the desktop stopped it). A frame always carries its `stream_id`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BrowserStreamFrame {
    pub bot_id: String,
    pub frame: Option<BrowserFrame>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BrowserStreamParams {
    pub bot_id: String,
    pub on: bool,
    /// 1 to 60.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_fps: Option<u32>,
    /// Pictures when left out. Only a Mac knows `kind`; any other daemon ignores it and streams pictures.
    #[cfg(target_os = "macos")]
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub kind: Option<mirror::BrowserStreamKind>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BrowserStreamAckParams {
    pub bot_id: String,
    pub sequence: u64,
    /// A picture frame when left out. A DOM ack covers every batch up to `sequence`.
    #[cfg(target_os = "macos")]
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub kind: Option<mirror::AckKind>,
    /// The region a `region` ack is for.
    #[cfg(target_os = "macos")]
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub region_id: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BotTarget {
    pub bot_id: String,
}

/// A bot's browser session and, for page actions, the page.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PageTarget {
    pub bot_id: String,
    pub generation: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub control_epoch: Option<u64>,
    pub page_id: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FrameCursor {
    pub stream_id: String,
    pub sequence: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BrowserFrameParams {
    pub bot_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub thumbnail: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub after: Option<FrameCursor>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BrowserFrameResult {
    pub state: BrowserState,
    pub frame: Option<BrowserFrame>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub unchanged: Option<bool>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BrowserControlParams {
    pub bot_id: String,
    pub control: BrowserControl,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub generation: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub control_epoch: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub release_only: Option<bool>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BrowserNavigate {
    #[serde(flatten)]
    pub page: PageTarget,
    pub url: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum HistoryAction {
    Back,
    Forward,
    Reload,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BrowserHistory {
    #[serde(flatten)]
    pub page: PageTarget,
    pub action: HistoryAction,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum TabAction {
    New,
    Select,
    Close,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BrowserTabParams {
    pub bot_id: String,
    pub generation: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub control_epoch: Option<u64>,
    pub action: TabAction,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub page_id: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BrowserResize {
    #[serde(flatten)]
    pub page: PageTarget,
    pub width: u32,
    pub height: u32,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BrowserInputParams {
    #[serde(flatten)]
    pub page: PageTarget,
    pub input: BrowserInput,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub viewport_revision: Option<u64>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BrowserDialogParams {
    #[serde(flatten)]
    pub page: PageTarget,
    pub accept: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub prompt_text: Option<String>,
}

/// The phone page mirror (0.9.0, `browserMacMethods` and `browserMacEvents`): a Mac daemon streams the page as rrweb DOM
/// events, plus pictures of the regions rrweb cannot copy. `manifest-macos.json` holds their schemas.
#[cfg(target_os = "macos")]
pub mod mirror {
    use serde::{Deserialize, Serialize};
    use serde_json::{Map, Value};

    #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
    #[serde(rename_all = "lowercase")]
    pub enum BrowserStreamKind {
        Frames,
        Dom,
    }

    #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
    #[serde(rename_all = "lowercase")]
    pub enum AckKind {
        Frames,
        Dom,
        Region,
    }

    #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
    #[serde(rename_all = "lowercase")]
    pub enum PointerPhase {
        Down,
        Move,
        Up,
    }

    /// One rrweb event: `type`, `timestamp` and whatever else it carries. Untrusted page data, relayed as is.
    pub type DomEvent = Map<String, Value>;

    /// `browser.domEvent`: a batch of the DOM stream, in `seq` order. `snapshot` starts the page over from a full snapshot.
    #[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
    #[serde(rename_all = "camelCase")]
    pub struct BrowserDomEvent {
        pub bot_id: String,
        pub stream_id: String,
        pub seq: u64,
        pub snapshot: bool,
        pub events: Vec<DomEvent>,
    }

    /// Viewport CSS px.
    #[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
    pub struct RegionRect {
        pub x: f64,
        pub y: f64,
        pub width: f64,
        pub height: f64,
    }

    /// `browser.regionFrame`: the newest picture of a region over the replica node `node_id`. `jpeg: None` removes it.
    #[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
    #[serde(rename_all = "camelCase")]
    pub struct BrowserRegionFrame {
        pub bot_id: String,
        pub stream_id: String,
        pub region_id: String,
        pub node_id: u32,
        pub seq: u64,
        pub rect: RegionRect,
        pub width: u32,
        pub height: u32,
        /// Standard base64.
        pub jpeg: Option<String>,
    }

    #[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
    #[serde(rename_all = "camelCase")]
    pub struct BrowserResourceParams {
        pub bot_id: String,
        pub url: String,
    }

    #[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
    #[serde(rename_all = "camelCase")]
    pub struct BrowserResource {
        pub content_type: String,
        /// Standard base64.
        pub data: String,
    }
}
