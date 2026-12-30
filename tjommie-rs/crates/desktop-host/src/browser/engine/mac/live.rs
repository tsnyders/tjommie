//! The live page on Chrome (plan B9): the bot's Chrome runs invisibly, and its active page's screencast is the one
//! picture of it. The panel paints its frames and sends the person's input back over CDP; the phone and other PCs get
//! the same frames through the daemon's frames lane and drive the page with `Input.dispatch*`, as on Windows
//! (`engine/stream.rs`, `engine/commands.rs`). The screencast runs while the panel shows the bot, or while a remote
//! controller watches it; no frame leaves the Mac during a private interaction.

use std::collections::{HashMap, HashSet};

use objc2_app_kit::{NSPasteboard, NSPasteboardTypeString};
use objc2_foundation::NSString;
use protocol::browser::{
    BrowserFrame, BrowserFrameResult, BrowserInput, FrameMime, KeyAction, MouseAction, MouseButton,
};
use protocol::native_browser::{NativeBrowserRemoteAction, StreamEnd};
use serde::Serialize;

use super::*;
use crate::browser::cdp::{
    DispatchMouseParams, EmulationSetDeviceMetricsOverride, InputDispatchKeyEvent,
    InputDispatchMouseEvent, InputInsertText, InsertTextParams, Method, MouseEventType, NoParams,
    Nothing, PointerButton, SetDeviceMetricsParams, method,
};
use crate::browser::chrome::launch::{ScaleMode, scale_mode};
use crate::browser::chrome::wire::{MouseEvent, Waiting};
use crate::browser::keys;
use crate::browser::stream::{
    AckParams, Frame, Newest, PageScreencastFrameAck, PageStartScreencast, PageStopScreencast,
    SCREENCAST, ScreencastFrame, StartScreencastParams, Throttle, jpeg_size, validate,
};
use crate::browser::tools::protocol::{
    CaptureScreenshotParams, Clip, PageCaptureScreenshot, PageGetLayoutMetrics,
};

/// `Emulation.setDeviceMetricsOverride` with the `scale` of its view image ([`ScaleMode::Emulation`]).
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ScaledMetricsParams {
    pub width: u32,
    pub height: u32,
    pub device_scale_factor: f64,
    pub mobile: bool,
    pub scale: f64,
}
method!(
    /// Fixes the page's viewport size and scales the picture of it.
    EmulationSetScaledMetrics, "Emulation.setDeviceMetricsOverride", ScaledMetricsParams, Nothing
);

/// On Chrome's clipboard before a page copies: still there after, the page copied no text.
const NOTHING_COPIED: &str = "\u{2063}tjommie: nothing copied\u{2063}";
/// A picture that is not in device pixels is asked for again at most this often after the panel was fitted.
const REFETCH_LIMIT: u8 = 3;
/// How long the screencast may take to start, and to stop.
const START_LIMIT: Duration = Duration::from_secs(5);
const STOP_LIMIT: Duration = Duration::from_millis(500);
/// How long one DevTools command of a capture may take.
const CAPTURE_LIMIT: Duration = Duration::from_secs(10);
/// A thumbnail fits this box and this many bytes.
const THUMBNAIL: (f64, f64) = (320.0, 240.0);
const THUMBNAIL_BYTES: usize = 64 * 1024;
/// The size a frame, or a viewport, may have at most.
const MAX_SIDE: u32 = 4096;
/// A controller that disconnected is refused for this long, as on Windows.
pub(super) const CONTROLLER_MEMORY: Duration = Duration::from_secs(60);
const PRIVATE_INPUT: &str = "Remote input is disabled during a private interaction.";
/// The screencast while only the panel shows the page: sharper than the phone's (`SCREENCAST`), and large enough for
/// a Retina panel's device pixels (the phone's 2560 by 1600 cap scaled a tall or wide panel down, then up again).
/// Within the frame limits of `validate`.
const PANEL_SCREENCAST: StartScreencastParams = StartScreencastParams {
    format: "jpeg",
    quality: 80,
    max_width: 3840,
    max_height: 2400,
    every_nth_frame: 1,
};
// A panel frame must pass `validate`.
const _: () =
    assert!(PANEL_SCREENCAST.max_width <= MAX_SIDE && PANEL_SCREENCAST.max_height <= MAX_SIDE);

/// The screencast of one page, while it runs.
pub(super) struct Source {
    page: String,
    throttle: Throttle,
    newest: Newest,
    /// When the stream began: frame times are milliseconds since.
    started: Instant,
    /// Started for the panel alone (`PANEL_SCREENCAST`): a controller that joins restarts it with `SCREENCAST`.
    panel_only: bool,
    /// The newest sound frame, for a controller that joins while the page does not change.
    last: Option<Frame>,
    /// The controllers that have had a frame of this source, or will have its first.
    greeted: HashSet<String>,
    /// Its picture is not in device pixels ([`unsettled`]): the screencast starts anew, for a new one.
    stale: bool,
}

impl Source {
    fn new(page: String, max_fps: u32, controllers: &HashMap<String, u32>) -> Self {
        Self {
            page,
            throttle: Throttle::new(max_fps),
            newest: Newest::default(),
            started: Instant::now(),
            panel_only: controllers.is_empty(),
            last: None,
            greeted: controllers.keys().cloned().collect(),
            stale: false,
        }
    }

    /// The controllers now watching. If one joined since the last look, the newest frame is to be delivered again
    /// (Chrome sends a frame only when the page changes, so a still page would show the newcomer nothing); `None`
    /// also when a delivery runs, which then delivers it next.
    fn greet(&mut self, controllers: &HashMap<String, u32>) -> Option<Frame> {
        let joined = controllers
            .keys()
            .any(|owner| !self.greeted.contains(owner));
        self.greeted = controllers.keys().cloned().collect();
        let last = self.last.clone().filter(|_| joined)?;
        self.newest.offer(last)
    }
}

/// A bot's live page: its screencast, who watches it, and the input held down on it.
#[derive(Default)]
pub(super) struct Live {
    /// Each watching remote controller and the frame rate it asked for.
    pub(super) controllers: HashMap<String, u32>,
    pub(super) source: Option<Source>,
    /// Bumped each time the screencast starts or stops: a frame or delivery of an older run is dropped.
    pub(super) run: u64,
    pub(super) frame_sequence: u64,
    /// Keys and buttons held down on the page, for the modifiers and `buttons` of the next event.
    pub(super) keys: Vec<String>,
    pub(super) buttons: Vec<MouseButton>,
    /// The CSS viewport of the newest frame.
    pub(super) viewport: Option<(u32, u32)>,
    /// The page, size and scale the panel last fitted the page to.
    pub(super) sized: Option<(String, [u32; 2], f64)>,
    /// The panel was fitted anew: the next panel frame logs its size.
    pub(super) report_size: bool,
    /// How often the panel's picture was asked for again since the fit ([`REFETCH_LIMIT`]).
    pub(super) refetched: u8,
    /// The Mac clipboard's `changeCount` when Chrome's own clipboard last held the same: a paste then needs no text
    /// from the Mac, and keeps what only Chrome's holds (the formatting, a picture).
    pub(super) clipboard: Option<isize>,
    /// The newest frame for the panel, and whether the panel was told of it and has not taken it yet.
    pub(super) panel_frame: Option<BrowserFrame>,
    pub(super) panel_pending: bool,
    /// [`ScaleMode::Shot`]: a picture for the panel is being taken, and the page changed again meanwhile.
    pub(super) shooting: bool,
    pub(super) shoot_again: bool,
    /// One screencast change at a time, and one of the panel's inputs at a time, from those waiting.
    pub(super) lock: Arc<QueueMutex<()>>,
    pub(super) input: Arc<QueueMutex<()>>,
    pub(super) waiting: Rc<RefCell<Waiting>>,
}

/// The `deviceScaleFactor` the panel's viewport override asks for: 0 keeps the one Chrome started at
/// ([`ScaleMode::Flag`]); otherwise the screen's.
fn panel_device_scale(mode: ScaleMode, scale: f64) -> f64 {
    match mode {
        ScaleMode::Flag => 0.0,
        ScaleMode::Emulation | ScaleMode::Shot => scale,
    }
}

/// Whether the bot's screencast should run: the panel shows it, or a remote controller watches and it is not private.
fn wanted(bot: &Bot) -> bool {
    bot.shown || (!bot.access.private_active() && !bot.live.controllers.is_empty())
}

fn active_is(bot: &Bot, page: &str) -> bool {
    bot.tabs.get(bot.active).is_some_and(|tab| tab.page == page)
}

/// Chrome's screencast tells the size of a page fitted at a scale above 1 in device pixels, not CSS pixels. A frame
/// whose size is the fitted size at that scale gets the fitted size back, so a phone's taps and the viewport check
/// stay in CSS pixels.
fn to_css(frame: &mut Frame, sized: Option<&(String, [u32; 2], f64)>, page: &str) {
    let Some((fitted, [width, height], scale)) = sized else {
        return;
    };
    let device =
        |css: u32, told: u32| ((f64::from(css) * scale).round() - f64::from(told)).abs() <= 1.0;
    if fitted == page
        && *scale > 1.0
        && device(*width, frame.device_width)
        && device(*height, frame.device_height)
    {
        frame.device_width = *width;
        frame.device_height = *height;
    }
}

/// Whether a frame told in the fitted CSS size is a picture of another size than that in device pixels (`scale` is
/// Chrome's own). Chrome can send one right after the fit, taken before its surface had the new size; a still page
/// would then keep it.
fn unsettled(
    frame: &Frame,
    sized: Option<&(String, [u32; 2], f64)>,
    page: &str,
    scale: f64,
) -> bool {
    let Some((fitted, [width, height], _)) = sized else {
        return false;
    };
    let [wide, high] = [f64::from(*width) * scale, f64::from(*height) * scale];
    fitted == page
        && (frame.device_width, frame.device_height) == (*width, *height)
        && wide <= f64::from(PANEL_SCREENCAST.max_width)
        && high <= f64::from(PANEL_SCREENCAST.max_height)
        && (f64::from(frame.width) - wide).abs() > 2.0
}

/// Makes `frame` the panel's newest picture (logging its size once after a fit); `true` if the panel must be told.
fn to_panel(bot: &mut Bot, page: &str, frame: Frame) -> bool {
    if std::mem::take(&mut bot.live.report_size) {
        let ([fitted_width, fitted_height], scale) = bot
            .live
            .sized
            .as_ref()
            .map_or(([0, 0], 1.0), |(_, size, scale)| (*size, *scale));
        log::info!(
            "browser panel frame: image {}x{} px, page {}x{} css px, scale {scale} (fitted {}x{}, mode {:?})",
            frame.width,
            frame.height,
            frame.device_width,
            frame.device_height,
            fitted_width,
            fitted_height,
            scale_mode().0,
        );
    }
    let picture = browser_frame(bot, page, frame);
    bot.live.panel_frame = Some(picture);
    !std::mem::replace(&mut bot.live.panel_pending, true)
}

/// A frame of `page` as the panel and the daemon take it, numbered in the bot's sequence.
fn browser_frame(bot: &mut Bot, page: &str, frame: Frame) -> BrowserFrame {
    let ticket = bot.access.ticket();
    bot.live.frame_sequence += 1;
    BrowserFrame {
        data: frame.data,
        mime: FrameMime::Jpeg,
        width: frame.width,
        height: frame.height,
        sequence: bot.live.frame_sequence,
        viewport_width: Some(frame.device_width),
        viewport_height: Some(frame.device_height),
        page_id: Some(page.to_owned()),
        viewport_revision: Some(bot.viewport_revision),
        stream_id: Some(format!(
            "{}:{}:{}",
            bot.generation, page, ticket.private_epoch
        )),
        control_epoch: Some(ticket.control_epoch),
        private_epoch: Some(ticket.private_epoch),
    }
}

/// The phone's message for a frame of `run`, unless the page is no longer active, privacy began or nobody watches.
fn stream_message(
    bot: &mut Bot,
    id: &str,
    run: u64,
    page: &str,
    frame: Frame,
) -> Option<NativeBrowserStreamMessage> {
    if bot.live.run != run
        || !active_is(bot, page)
        || bot.access.private_active()
        || bot.live.controllers.is_empty()
    {
        return None;
    }
    Some(NativeBrowserStreamMessage::StreamFrame {
        bot_id: id.to_owned(),
        frame: browser_frame(bot, page, frame),
    })
}

/// A CDP button for a protocol one.
fn pointer(button: MouseButton) -> PointerButton {
    match button {
        MouseButton::Left => PointerButton::Left,
        MouseButton::Middle => PointerButton::Middle,
        MouseButton::Right => PointerButton::Right,
    }
}

/// A button's bit in a CDP `buttons` mask: left 1, right 2, middle 4.
fn button_bit(button: MouseButton) -> u32 {
    match button {
        MouseButton::Left => 1,
        MouseButton::Right => 2,
        MouseButton::Middle => 4,
    }
}

/// One CDP input event made from a person's event on the panel.
#[derive(Debug, Clone, PartialEq)]
pub(super) struct PanelEvent {
    pub(super) input: BrowserInput,
    /// CDP modifier bits the event carries beyond the keys held on the page.
    pub(super) modifiers: u32,
    /// A press's click count (a double click is 2).
    pub(super) clicks: Option<u32>,
    /// Chrome's editing commands for a shortcut, which a headless page does not run on its own.
    pub(super) commands: &'static [&'static str],
}

const SHIFT: u64 = 1 << 17;
const CONTROL: u64 = 1 << 18;
const OPTION: u64 = 1 << 19;
const COMMAND: u64 = 1 << 20;

/// CDP modifier bits (Alt 1, Control 2, Meta 4, Shift 8) for `NSEventModifierFlags`.
pub(super) fn cdp_modifiers(mods: u64) -> u32 {
    [(OPTION, 1), (CONTROL, 2), (COMMAND, 4), (SHIFT, 8)]
        .iter()
        .filter(|(flag, _)| mods & flag != 0)
        .fold(0, |bits, (_, bit)| bits | bit)
}

/// The DOM key of a Mac key code that types no character of its own.
fn named_key(code: u16) -> Option<&'static str> {
    Some(match code {
        36 | 76 => "Enter",
        51 => "Backspace",
        48 => "Tab",
        53 => "Escape",
        123 => "ArrowLeft",
        124 => "ArrowRight",
        125 => "ArrowDown",
        126 => "ArrowUp",
        117 => "Delete",
        115 => "Home",
        119 => "End",
        116 => "PageUp",
        121 => "PageDown",
        122 => "F1",
        120 => "F2",
        99 => "F3",
        118 => "F4",
        96 => "F5",
        97 => "F6",
        98 => "F7",
        100 => "F8",
        101 => "F9",
        109 => "F10",
        103 => "F11",
        111 => "F12",
        _ => return None,
    })
}

/// The editing command Chrome runs for a Command shortcut: a headless page has no menu to run it.
fn editing_commands(key: &str, mods: u64) -> &'static [&'static str] {
    if mods & COMMAND == 0 || mods & CONTROL != 0 {
        return &[];
    }
    match (key, mods & SHIFT != 0) {
        ("a", false) => &["selectAll"],
        ("c", false) => &["copy"],
        ("x", false) => &["cut"],
        ("v", false) => &["paste"],
        ("z", false) => &["undo"],
        ("z", true) => &["redo"],
        _ => &[],
    }
}

/// What a shortcut's press does with the clipboard.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Clipboard {
    /// Copy or cut: the page's text goes to the Mac.
    ToMac,
    /// Paste: the Mac's text goes to the page.
    FromMac,
}

fn clipboard_use(event: &PanelEvent) -> Option<Clipboard> {
    let BrowserInput::Key {
        action: KeyAction::Down,
        ..
    } = event.input
    else {
        return None;
    };
    match event.commands {
        ["copy" | "cut"] => Some(Clipboard::ToMac),
        ["paste"] => Some(Clipboard::FromMac),
        _ => None,
    }
}

/// The CDP events for a person's event on the panel's page.
pub(super) fn panel_events(input: &PersonInput) -> Vec<PanelEvent> {
    let event = |input: BrowserInput,
                 modifiers: u32,
                 clicks: Option<u32>,
                 commands: &'static [&'static str]| PanelEvent {
        input,
        modifiers,
        clicks,
        commands,
    };
    match input {
        PersonInput::Mouse {
            event: kind,
            x,
            y,
            clicks,
            mods,
        } => {
            let (action, button) = match kind {
                MouseEvent::Down => (MouseAction::Down, Some(MouseButton::Left)),
                MouseEvent::Up => (MouseAction::Up, Some(MouseButton::Left)),
                MouseEvent::RightDown => (MouseAction::Down, Some(MouseButton::Right)),
                MouseEvent::RightUp => (MouseAction::Up, Some(MouseButton::Right)),
                MouseEvent::Dragged | MouseEvent::Moved => (MouseAction::Move, None),
            };
            let clicks =
                (action != MouseAction::Move).then(|| u32::try_from((*clicks).max(1)).unwrap_or(1));
            vec![event(
                BrowserInput::Mouse {
                    action,
                    x: *x,
                    y: *y,
                    button,
                },
                cdp_modifiers(*mods),
                clicks,
                &[],
            )]
        }
        PersonInput::Wheel { x, y, dx, dy, .. } => vec![event(
            BrowserInput::Wheel {
                x: *x,
                y: *y,
                delta_x: *dx,
                delta_y: *dy,
            },
            0,
            None,
            &[],
        )],
        PersonInput::Key {
            down,
            chars,
            chars_ign,
            code,
            mods,
            ..
        } => {
            let action = if *down {
                KeyAction::Down
            } else {
                KeyAction::Up
            };
            let shortcut = mods & (CONTROL | COMMAND) != 0;
            // A shortcut names the key it was pressed on; Option only changes what a key types.
            let modifiers = if shortcut {
                cdp_modifiers(*mods)
            } else {
                cdp_modifiers(*mods & !OPTION)
            };
            if let Some(name) = named_key(*code) {
                return vec![event(
                    BrowserInput::Key {
                        action,
                        key: name.to_owned(),
                    },
                    modifiers,
                    None,
                    &[],
                )];
            }
            let typed: String = if shortcut {
                chars_ign.to_lowercase()
            } else {
                chars.clone()
            }
            .chars()
            .filter(|c| !c.is_control() && !('\u{F700}'..='\u{F8FF}').contains(c))
            .collect();
            let mut letters = typed.chars();
            match (letters.next(), letters.next()) {
                (None, _) => Vec::new(),
                (Some(one), None) => {
                    let key = one.to_string();
                    let commands = editing_commands(&key, *mods);
                    vec![event(
                        BrowserInput::Key { action, key },
                        modifiers,
                        None,
                        commands,
                    )]
                }
                // A dead key or an input method gave more than one character at once.
                (Some(_), Some(_)) if *down && !shortcut => {
                    vec![event(BrowserInput::Text { text: typed }, 0, None, &[])]
                }
                _ => Vec::new(),
            }
        }
    }
}

/// Puts `text` on the clipboard of the page's Chrome.
async fn write_clipboard(tab: &TabHandle, text: &str) -> bool {
    let params = serde_json::json!({ "text": text }).to_string();
    match tab.call("Tj.writeClipboard", &params).await {
        Ok(_) => true,
        Err(error) => {
            log::warn!("could not write the browser page's clipboard: {error}");
            false
        }
    }
}

impl Engine {
    /// Looks at the screencast again after a change (on the task runner, as nothing here may wait).
    pub(super) fn kick_stream(&self, id: &str) {
        let busy = self.bots.borrow().get(id).is_some_and(|bot| {
            bot.live.source.is_some() || bot.shown || !bot.live.controllers.is_empty()
        });
        let Some(engine) = self.weak.upgrade().filter(|_| busy) else {
            return;
        };
        let id = id.to_owned();
        (self.spawn)(Box::pin(async move {
            if let Err(error) = engine.sync_stream(&id).await {
                log::warn!("the browser stream could not follow a change: {error}");
            }
        }));
    }

    /// Brings the screencast in line with what is wanted now. One at a time per bot; a failure to start reaches the
    /// caller.
    async fn sync_stream(self: &Rc<Self>, id: &str) -> Result<(), EngineError> {
        let Ok(lock) = self.with_bot(id, |bot| bot.live.lock.clone()) else {
            return Ok(());
        };
        let _turn = lock.lock_owned().await;
        let Ok((went_private, want, max_fps, panel_only)) = self.with_bot(id, |bot| {
            let went_private = bot.access.private_active() && !bot.live.controllers.is_empty();
            if went_private {
                bot.live.controllers.clear();
            }
            let max_fps = bot.live.controllers.values().copied().max().unwrap_or(60);
            (
                went_private,
                wanted(bot),
                max_fps,
                bot.live.controllers.is_empty(),
            )
        }) else {
            return Ok(());
        };
        if went_private {
            self.stream_end(id, StreamEnd::Private).await;
        }
        let Some((page, state)) = self.active_page(id).filter(|_| want) else {
            let watched = self
                .with_bot(id, |bot| {
                    !std::mem::take(&mut bot.live.controllers).is_empty()
                })
                .unwrap_or(false);
            self.stop_source(id).await;
            if watched {
                self.stream_end(id, StreamEnd::Failed).await;
            }
            return Ok(());
        };
        let same = self.with_bot(id, |bot| {
            let run = bot.live.run;
            let live = &mut bot.live;
            match live.source.as_mut() {
                Some(source)
                    if source.page == page && source.panel_only == panel_only && !source.stale =>
                {
                    source.throttle.set_max_fps(max_fps);
                    Some(source.greet(&live.controllers).map(|frame| (run, frame)))
                }
                _ => None,
            }
        })?;
        if let Some(greeting) = same {
            // A controller joined a stream that already runs: it gets the current picture now.
            if let Some((run, frame)) = greeting {
                let (engine, id) = (self.clone(), id.to_owned());
                (self.spawn)(Box::pin(async move {
                    engine.deliver(&id, run, &page, frame).await;
                }));
            }
            return Ok(());
        }
        // The panel's newest picture of this page, for whoever joins it now (`greet`).
        let carried = self.with_bot(id, |bot| {
            bot.live
                .source
                .as_ref()
                .filter(|source| source.page == page)
                .and_then(|source| source.last.clone())
        })?;
        self.stop_source(id).await;
        // The source is in place before the screencast starts: its first frame must not be lost.
        let (run, first) = self.with_bot(id, |bot| {
            bot.live.run += 1;
            let mut source = Source::new(page.clone(), max_fps, &bot.live.controllers);
            source.last = carried;
            let first = source.last.clone().filter(|_| !source.panel_only);
            let first = first.and_then(|frame| source.newest.offer(frame));
            bot.live.source = Some(source);
            (bot.live.run, first)
        })?;
        if let Some(frame) = first {
            // Delivered before the restarted screencast's own frames, which wait for it (newest wins).
            let (engine, id, page) = (self.clone(), id.to_owned(), page.clone());
            (self.spawn)(Box::pin(async move {
                engine.deliver(&id, run, &page, frame).await;
            }));
        }
        let tab = self.handle(page.clone(), state);
        let params = if panel_only {
            &PANEL_SCREENCAST
        } else {
            &SCREENCAST
        };
        let started = self
            .within(START_LIMIT, tab.cdp::<PageStartScreencast>(params))
            .await;
        let failed = match started {
            Some(Ok(_)) => None,
            Some(Err(error)) => Some(EngineError::from(error)),
            None => Some(EngineError::refused("The browser stream did not start.")),
        };
        let current = self
            .with_bot(id, |bot| {
                bot.live.run == run && wanted(bot) && active_is(bot, &page)
            })
            .unwrap_or(false);
        if failed.is_some() || !current {
            self.stop_screencast(&tab).await;
            let _ = self.with_bot(id, |bot| {
                if bot.live.run == run {
                    bot.live.run += 1;
                    bot.live.source = None;
                }
            });
        }
        failed.map_or(Ok(()), Err)
    }

    /// Stops the screencast that runs, if any, and forgets it. The controllers stay.
    async fn stop_source(&self, id: &str) {
        let page = self
            .with_bot(id, |bot| {
                bot.live.run += 1;
                bot.live.source.take().map(|source| source.page)
            })
            .ok()
            .flatten();
        if let Some(page) = page
            && let Ok(tab) = self.tab_of(id, &page)
        {
            self.stop_screencast(&tab).await;
        }
    }

    async fn stop_screencast(&self, tab: &TabHandle) {
        let _ = self
            .within(STOP_LIMIT, tab.cdp::<PageStopScreencast>(&NoParams {}))
            .await;
    }

    /// Tells the daemon that the bot's stream ended, for whoever watched it.
    pub(super) async fn stream_end(&self, id: &str, reason: StreamEnd) {
        if let Some(on_stream) = self.config.on_stream.clone() {
            let _ = on_stream(NativeBrowserStreamMessage::StreamEnd {
                bot_id: id.to_owned(),
                reason,
            })
            .await;
        }
    }

    /// One screencast frame of a page: acknowledged at once (Chrome sends no further frame until it is), kept for the
    /// panel, and throttled and handed to the delivery for the phone (newest frame wins while a delivery runs).
    pub(super) fn screencast_frame(&self, id: &str, page: &str, params: &str) {
        let Ok(frame) = serde_json::from_str::<ScreencastFrame>(params) else {
            return;
        };
        if let (Some(session_id), Some(state)) = (frame.session_id, self.state_of(page)) {
            let tab = self.handle(page.to_owned(), state);
            (self.spawn)(Box::pin(async move {
                let _ = tab
                    .cdp::<PageScreencastFrameAck>(&AckParams { session_id })
                    .await;
            }));
        }
        let Some(mut valid) = validate(&frame) else {
            return;
        };
        let (tell, shoot, work, refetch) = {
            let mut bots = self.bots.borrow_mut();
            let Some(bot) = bots.get_mut(id) else {
                return;
            };
            let run = bot.live.run;
            if bot
                .live
                .source
                .as_ref()
                .is_none_or(|source| source.page != page)
            {
                return;
            }
            to_css(&mut valid, bot.live.sized.as_ref(), page);
            bot.live.viewport = Some((valid.device_width, valid.device_height));
            if let Some(source) = bot.live.source.as_mut() {
                source.last = Some(valid.clone());
            }
            let refetch = bot.live.refetched < REFETCH_LIMIT
                && matches!(scale_mode(), (ScaleMode::Flag, scale)
                    if unsettled(&valid, bot.live.sized.as_ref(), page, scale))
                && bot.live.source.as_mut().is_some_and(|source| {
                    source.panel_only && !std::mem::replace(&mut source.stale, true)
                });
            if refetch {
                bot.live.refetched += 1;
            }
            // The panel shows the page also during a private interaction: that is the person's own, on this Mac.
            let (mut tell, mut shoot) = (false, false);
            if bot.shown {
                if scale_mode().0 == ScaleMode::Shot {
                    // The frame only tells of a change; the panel's picture is a screenshot in device pixels.
                    shoot = !std::mem::replace(&mut bot.live.shooting, true);
                    bot.live.shoot_again = !shoot;
                } else {
                    tell = to_panel(bot, page, valid.clone());
                }
            }
            let watched = !bot.access.private_active() && !bot.live.controllers.is_empty();
            let work = match bot.live.source.as_mut() {
                Some(source) if watched => {
                    let at = source.started.elapsed().as_secs_f64() * 1000.0;
                    if source.throttle.ready(at) {
                        source.throttle.mark(at);
                        source.newest.offer(valid).map(|first| (run, first))
                    } else {
                        None
                    }
                }
                _ => None,
            };
            (tell, shoot, work, refetch)
        };
        if tell {
            self.tell_panel(id);
        }
        if refetch {
            log::info!("the browser panel's picture was not in device pixels; asking again");
            self.kick_stream(id);
        }
        if shoot && let Some(engine) = self.weak.upgrade() {
            let (id, page) = (id.to_owned(), page.to_owned());
            (self.spawn)(Box::pin(async move {
                engine.shoot_panel(&id, &page).await;
            }));
        }
        if let Some((run, first)) = work
            && let Some(engine) = self.weak.upgrade()
        {
            let (id, page) = (id.to_owned(), page.to_owned());
            (self.spawn)(Box::pin(async move {
                engine.deliver(&id, run, &page, first).await;
            }));
        }
    }

    /// Tells the panel a new picture waits.
    fn tell_panel(&self, id: &str) {
        let told = self.notify.try_send(Notification::PanelFrame);
        if told.is_err() {
            // Told of the next frame instead.
            let _ = self.with_bot(id, |bot| bot.live.panel_pending = false);
        }
    }

    /// [`ScaleMode::Shot`]: takes the panel's picture of `page`, and again while the page changed meanwhile.
    async fn shoot_panel(&self, id: &str, page: &str) {
        let showing = |bot: &Bot| bot.shown && active_is(bot, page);
        loop {
            let check = || -> Result<(), EngineError> {
                self.with_bot(id, |bot| {
                    if showing(bot) {
                        Ok(())
                    } else {
                        Err(EngineError::refused("The panel no longer shows this page."))
                    }
                })?
            };
            let shot = match self.tab_of(id, page) {
                Ok(tab) => self.capture(&tab, false, &check).await,
                Err(error) => Err(error),
            };
            let (tell, again) = self
                .with_bot(id, |bot| {
                    let tell = match shot {
                        Ok(picture) if showing(bot) => to_panel(bot, page, picture),
                        Ok(_) => false,
                        Err(error) => {
                            log::debug!("no panel picture: {error}");
                            false
                        }
                    };
                    let again = std::mem::take(&mut bot.live.shoot_again) && showing(bot);
                    bot.live.shooting = again;
                    (tell, again)
                })
                .unwrap_or((false, false));
            if tell {
                self.tell_panel(id);
            }
            if !again {
                return;
            }
        }
    }

    /// Delivers `first`, then whichever frame arrived last while it was being delivered, until none waits.
    async fn deliver(&self, id: &str, run: u64, page: &str, first: Frame) {
        let mut frame = Some(first);
        while let Some(current) = frame.take() {
            let message = self
                .with_bot(id, |bot| stream_message(bot, id, run, page, current))
                .ok()
                .flatten();
            if let (Some(message), Some(on_stream)) = (message, self.config.on_stream.clone())
                && !on_stream(message).await
            {
                // Nobody watches this bot at the daemon (it restarted, or the viewers left): stop sending.
                let _ = self.with_bot(id, |bot| bot.live.controllers.clear());
                self.kick_stream(id);
            }
            frame = self
                .with_bot(id, |bot| {
                    if bot.live.run == run {
                        bot.live
                            .source
                            .as_mut()
                            .and_then(|source| source.newest.delivered())
                    } else {
                        None
                    }
                })
                .ok()
                .flatten();
        }
    }

    /// The newest frame for the panel: taking it lets the next frame tell the panel again.
    pub fn panel_frame(&self, id: &str) -> Option<BrowserFrame> {
        let mut bots = self.bots.borrow_mut();
        let bot = bots.get_mut(id)?;
        bot.live.panel_pending = false;
        bot.live.panel_frame.clone()
    }

    /// Sizes the bot's page to the panel (in points, at the screen's `scale`), so the page follows the panel.
    pub fn fit_panel(&self, id: &str, width: f64, height: f64, scale: f64) {
        if !width.is_finite() || !height.is_finite() || width < 1.0 || height < 1.0 {
            return;
        }
        let scale = if scale.is_finite() && scale > 0.0 {
            scale
        } else {
            1.0
        };
        let size = [
            width.round().min(f64::from(MAX_SIDE)) as u32,
            height.round().min(f64::from(MAX_SIDE)) as u32,
        ];
        let Some((page, state)) = self.active_page(id) else {
            return;
        };
        let fitted = (page.clone(), size, scale);
        let changed = self
            .with_bot(id, |bot| {
                if bot.live.sized.as_ref() == Some(&fitted) {
                    false
                } else {
                    bot.live.sized = Some(fitted);
                    true
                }
            })
            .unwrap_or(false);
        let Some(engine) = self.weak.upgrade() else {
            return;
        };
        if !changed {
            self.kick_stream(id);
            return;
        }
        let tab = self.handle(page, state);
        let id = id.to_owned();
        (self.spawn)(Box::pin(async move {
            let fitted = match scale_mode().0 {
                ScaleMode::Emulation => {
                    let fit = ScaledMetricsParams {
                        width: size[0],
                        height: size[1],
                        device_scale_factor: scale,
                        mobile: false,
                        scale,
                    };
                    tab.cdp::<EmulationSetScaledMetrics>(&fit).await.map(drop)
                }
                mode => {
                    let fit = SetDeviceMetricsParams {
                        width: size[0],
                        height: size[1],
                        device_scale_factor: panel_device_scale(mode, scale),
                        mobile: false,
                    };
                    tab.cdp::<EmulationSetDeviceMetricsOverride>(&fit)
                        .await
                        .map(drop)
                }
            };
            match fitted {
                Ok(()) => {
                    let _ = engine.with_bot(&id, |bot| {
                        bot.viewport_revision += 1;
                        bot.live.viewport = None;
                        bot.live.report_size = true;
                        bot.live.refetched = 0;
                    });
                    engine.changed(&id);
                }
                Err(error) => {
                    log::warn!("could not size the browser page to the panel: {error}");
                    let _ = engine.with_bot(&id, |bot| bot.live.sized = None);
                }
            }
        }));
    }

    /// The person's own input on the panel's page, once they control the browser here.
    pub fn person_input(&self, id: &str, input: &PersonInput) {
        let allowed = self.bots.borrow().get(id).is_some_and(|bot| {
            bot.access.owner() == Some(LOCAL) && bot.access.control() == BrowserControl::Human
        });
        if !allowed {
            return;
        }
        let (Some(engine), Ok((lock, waiting)), Ok(tab)) = (
            self.weak.upgrade(),
            self.with_bot(id, |bot| (bot.live.input.clone(), bot.live.waiting.clone())),
            self.page_of(id, None),
        ) else {
            return;
        };
        if !waiting.borrow_mut().add(tab.id(), input) {
            return; // it goes with one that has its turn already
        }
        let id = id.to_owned();
        (self.spawn)(Box::pin(async move {
            let _turn = lock.lock_owned().await;
            let Some((page, input)) = waiting.borrow_mut().take() else {
                return;
            };
            let Ok(tab) = engine.page_of(&id, Some(&page)) else {
                // Closed meanwhile. A button let go there is up, or moves over the next page would drag.
                for event in panel_events(&input) {
                    if let BrowserInput::Mouse {
                        action: MouseAction::Up,
                        button: Some(up),
                        ..
                    } = event.input
                    {
                        let _ = engine
                            .with_bot(&id, |bot| bot.live.buttons.retain(|button| *button != up));
                    }
                }
                return;
            };
            for mut event in panel_events(&input) {
                let clipboard = clipboard_use(&event);
                let ready = match clipboard {
                    Some(Clipboard::ToMac) => engine.expect_copy(&id, &tab).await,
                    Some(Clipboard::FromMac) => engine.lend_clipboard(&id, &tab).await,
                    None => true,
                };
                // Chrome's clipboard is not the Mac's now: pasting would put in something else.
                if clipboard == Some(Clipboard::FromMac) && !ready {
                    event.commands = &[];
                }
                let sent = engine
                    .inject(
                        &id,
                        &tab,
                        &event.input,
                        event.modifiers,
                        event.clicks,
                        event.commands,
                    )
                    .await;
                if let Err(error) = sent {
                    log::warn!("the browser page refused the person's input: {error}");
                    break;
                }
                if clipboard == Some(Clipboard::ToMac) && ready {
                    engine.take_copied(&id, &tab).await;
                }
            }
        }));
    }

    /// Before the page copies: marks Chrome's clipboard, so that [`Self::take_copied`] can tell whether it did.
    async fn expect_copy(&self, id: &str, tab: &TabHandle) -> bool {
        let _ = self.with_bot(id, |bot| bot.live.clipboard = None);
        write_clipboard(tab, NOTHING_COPIED).await
    }

    /// After the page copied: its text goes on the Mac's clipboard, which stays as it is if there is none.
    async fn take_copied(&self, id: &str, tab: &TabHandle) {
        match tab.call("Tj.readClipboard", "{}").await {
            Ok(text) if text == NOTHING_COPIED || text.is_empty() => {}
            Ok(text) => {
                let mac = NSPasteboard::generalPasteboard();
                mac.clearContents();
                // SAFETY: a constant string AppKit defines, never changed.
                let kind = unsafe { NSPasteboardTypeString };
                if mac.setString_forType(&NSString::from_str(&text), kind) {
                    let count = mac.changeCount();
                    let _ = self.with_bot(id, |bot| bot.live.clipboard = Some(count));
                } else {
                    log::warn!("the Mac's clipboard did not take the page's text");
                }
            }
            Err(error) => log::warn!("could not read what the browser page copied: {error}"),
        }
    }

    /// Before the page pastes: Chrome's clipboard gets the Mac's text. `false` if it could not, or there is no text.
    async fn lend_clipboard(&self, id: &str, tab: &TabHandle) -> bool {
        let mac = NSPasteboard::generalPasteboard();
        let count = mac.changeCount();
        if self.with_bot(id, |bot| bot.live.clipboard).ok().flatten() == Some(count) {
            return true;
        }
        // SAFETY: a constant string AppKit defines, never changed.
        let Some(text) = mac.stringForType(unsafe { NSPasteboardTypeString }) else {
            return false;
        };
        let lent = write_clipboard(tab, &text.to_string()).await;
        let _ = self.with_bot(id, |bot| bot.live.clipboard = lent.then_some(count));
        lent
    }

    /// Input for a page through the DevTools protocol: the same events a person's hands would make. `extra` adds
    /// modifier bits, `clicks` a press's click count and `commands` the editing commands of a shortcut.
    async fn inject(
        &self,
        id: &str,
        tab: &TabHandle,
        input: &BrowserInput,
        extra: u32,
        clicks: Option<u32>,
        commands: &[&str],
    ) -> Result<(), EngineError> {
        let modifiers = extra
            | self.with_bot(id, |bot| {
                bot.live
                    .keys
                    .iter()
                    .fold(0, |held, key| held | keys::modifier_bit(key))
            })?;
        match input {
            BrowserInput::Text { text } => {
                tab.cdp::<InputInsertText>(&InsertTextParams { text: text.clone() })
                    .await?;
            }
            BrowserInput::Key { action, key } => {
                let event = keys::key_event(key, *action, modifiers);
                if commands.is_empty() {
                    tab.cdp::<InputDispatchKeyEvent>(&event).await?;
                } else {
                    let mut value = serde_json::to_value(&event).map_err(|error| {
                        EngineError::refused(&format!("Could not encode a key: {error}"))
                    })?;
                    if let Some(object) = value.as_object_mut() {
                        object.insert("commands".to_owned(), serde_json::json!(commands));
                    }
                    tab.call(InputDispatchKeyEvent::NAME, &value.to_string())
                        .await?;
                }
                self.with_bot(id, |bot| {
                    let held = &mut bot.live.keys;
                    match action {
                        KeyAction::Down => {
                            if !held.contains(key) {
                                held.push(key.clone());
                            }
                        }
                        KeyAction::Up => held.retain(|other| other != key),
                    }
                })?;
            }
            BrowserInput::Wheel {
                x,
                y,
                delta_x,
                delta_y,
            } => {
                tab.cdp::<InputDispatchMouseEvent>(&DispatchMouseParams {
                    kind: MouseEventType::MouseWheel,
                    x: x.round(),
                    y: y.round(),
                    modifiers,
                    button: PointerButton::None,
                    buttons: 0,
                    click_count: 0,
                    delta_x: Some(*delta_x),
                    delta_y: Some(*delta_y),
                })
                .await?;
            }
            BrowserInput::Mouse {
                action,
                x,
                y,
                button,
            } => {
                if *action != MouseAction::Move && button.is_none() {
                    return Err(EngineError::refused(
                        "A pointer press or release needs a button.",
                    ));
                }
                let kind = match action {
                    MouseAction::Move => MouseEventType::MouseMoved,
                    MouseAction::Down => MouseEventType::MousePressed,
                    MouseAction::Up => MouseEventType::MouseReleased,
                };
                let buttons = self.with_bot(id, |bot| {
                    let held = &mut bot.live.buttons;
                    if let Some(button) = button {
                        match action {
                            MouseAction::Down if !held.contains(button) => held.push(*button),
                            MouseAction::Up => held.retain(|other| other != button),
                            _ => {}
                        }
                    }
                    held.iter().fold(0, |mask, held| mask | button_bit(*held))
                })?;
                let click_count = if *action == MouseAction::Move {
                    0
                } else {
                    clicks.unwrap_or(1)
                };
                tab.cdp::<InputDispatchMouseEvent>(&DispatchMouseParams {
                    kind,
                    x: x.round(),
                    y: y.round(),
                    modifiers,
                    button: button.map_or(PointerButton::None, pointer),
                    buttons,
                    click_count,
                    delta_x: None,
                    delta_y: None,
                })
                .await?;
            }
            _ => {
                return Err(EngineError::refused(
                    "This input is not supported by the browser's live view.",
                ));
            }
        }
        Ok(())
    }

    // ---- remote ----------------------------------------------------------------------------------------------

    /// What a phone or another PC may do, as on Windows. Only the authenticated daemon adds the controller id.
    pub async fn remote(
        self: &Rc<Self>,
        bot: &BotIdentity,
        command: &NativeBrowserRemoteCommand,
    ) -> Result<Reply, EngineError> {
        let owner = command.controller_id.as_str();
        let id = bot.id.as_str();
        self.remotes
            .borrow_mut()
            .entry(owner.to_owned())
            .or_insert(None);
        if matches!(command.action, NativeBrowserRemoteAction::Disconnect) {
            if let Some(closed) = self.remotes.borrow_mut().get_mut(owner) {
                *closed = Some(self.now() + CONTROLLER_MEMORY);
            }
            if self.bots.borrow().contains_key(id) {
                // Its stream is over, and the handback must not wait for the screencast to stop.
                let _ = self.with_bot(id, |open| open.live.controllers.remove(owner));
                self.kick_stream(id);
                self.control(bot, BrowserControl::Bot, owner, false, None)
                    .await?;
            }
            return Ok(Reply::empty());
        }
        let connection = || -> Result<(), EngineError> {
            if self
                .remotes
                .borrow()
                .get(owner)
                .is_some_and(Option::is_some)
            {
                Err(EngineError::refused(
                    "This browser controller disconnected.",
                ))
            } else {
                Ok(())
            }
        };
        connection()?;
        self.open(bot).await?;
        connection()?;
        match &command.action {
            NativeBrowserRemoteAction::State => {
                return Ok(Reply::state(self.browser_state(id, owner)?));
            }
            NativeBrowserRemoteAction::Frame { thumbnail } => {
                let frame = self
                    .remote_frame(bot, owner, &connection, thumbnail.unwrap_or(false))
                    .await?;
                return Ok(Reply::Frame(Box::new(frame)));
            }
            NativeBrowserRemoteAction::Stream { on, max_fps } => {
                if self.config.on_stream.is_none() {
                    return Err(EngineError::refused(
                        "The live view of a bot's browser is not available.",
                    ));
                }
                let state = self
                    .remote_stream(id, owner, *on, *max_fps, &connection)
                    .await?;
                return Ok(Reply::state(state));
            }
            NativeBrowserRemoteAction::Control {
                generation: Some(generation),
                ..
            } => {
                self.check_generation(id, generation)?;
            }
            _ => {}
        }
        if let NativeBrowserRemoteAction::Control {
            control,
            control_epoch,
            release_only,
            ..
        } = &command.action
        {
            if *control == BrowserControl::Bot {
                let Some(epoch) = control_epoch else {
                    return Err(EngineError::refused(
                        "Use the current browser control epoch.",
                    ));
                };
                self.with_bot(id, |open| open.access.require(owner, *epoch))??;
            }
            let explicit = !release_only.unwrap_or(false);
            return self
                .control(bot, *control, owner, explicit, Some(&connection))
                .await
                .map(Reply::state);
        }
        let (generation, control_epoch) = match &command.action {
            NativeBrowserRemoteAction::Navigate {
                generation,
                control_epoch,
                ..
            }
            | NativeBrowserRemoteAction::History {
                generation,
                control_epoch,
                ..
            }
            | NativeBrowserRemoteAction::Tab {
                generation,
                control_epoch,
                ..
            }
            | NativeBrowserRemoteAction::Dialog {
                generation,
                control_epoch,
                ..
            }
            | NativeBrowserRemoteAction::Resize {
                generation,
                control_epoch,
                ..
            }
            | NativeBrowserRemoteAction::Input {
                generation,
                control_epoch,
                ..
            } => (generation.as_str(), *control_epoch),
            _ => return Ok(Reply::state(self.browser_state(id, owner)?)),
        };
        let check = || -> Result<(), EngineError> {
            connection()?;
            self.check_generation(id, generation)?;
            self.with_bot(id, |open| -> Result<(), EngineError> {
                open.access.require(owner, control_epoch)?;
                if open.access.private_active() {
                    return Err(EngineError::refused(PRIVATE_INPUT));
                }
                Ok(())
            })?
        };
        check()?;
        let ui = match &command.action {
            NativeBrowserRemoteAction::Navigate {
                generation,
                page_id,
                url,
                ..
            } => NativeBrowserUiCommand::Navigate {
                generation: generation.clone(),
                page_id: page_id.clone(),
                url: url.clone(),
            },
            NativeBrowserRemoteAction::History {
                generation,
                page_id,
                action,
                ..
            } => NativeBrowserUiCommand::History {
                generation: generation.clone(),
                page_id: page_id.clone(),
                action: *action,
            },
            NativeBrowserRemoteAction::Tab {
                generation,
                action,
                page_id,
                ..
            } => NativeBrowserUiCommand::Tab {
                generation: generation.clone(),
                action: *action,
                page_id: page_id.clone(),
            },
            NativeBrowserRemoteAction::Dialog {
                generation,
                page_id,
                accept,
                prompt_text,
                ..
            } => NativeBrowserUiCommand::Dialog {
                generation: generation.clone(),
                page_id: page_id.clone(),
                accept: *accept,
                prompt_text: prompt_text.clone(),
            },
            NativeBrowserRemoteAction::Resize {
                page_id,
                width,
                height,
                ..
            } => {
                return self
                    .remote_resize(bot, page_id, *width, *height, owner, &check)
                    .await;
            }
            NativeBrowserRemoteAction::Input {
                page_id,
                viewport_revision,
                input,
                ..
            } => {
                return self
                    .remote_input(bot, page_id, *viewport_revision, input, &check)
                    .await;
            }
            _ => return Ok(Reply::state(self.browser_state(id, owner)?)),
        };
        self.act(bot, &ui, Actor::Human, Some(&check), owner)
            .await
            .map(Reply::state)
    }

    /// `stream`: a controller turns its live view on (at `max_fps`) or off.
    async fn remote_stream(
        self: &Rc<Self>,
        id: &str,
        owner: &str,
        on: bool,
        max_fps: Option<u32>,
        connection: Check<'_>,
    ) -> Result<BrowserState, EngineError> {
        self.with_bot(id, |bot| {
            if !on {
                bot.live.controllers.remove(owner);
            } else if !bot.access.private_active() && !bot.tabs.is_empty() {
                // While a private interaction is on there is nothing to show: no controller is registered, and the
                // state says why.
                bot.live
                    .controllers
                    .insert(owner.to_owned(), max_fps.unwrap_or(60).clamp(1, 60));
            }
        })?;
        let started = self.sync_stream(id).await.and_then(|()| connection());
        if let Err(error) = started {
            // A stream that could not start must not keep this controller registered.
            let _ = self.with_bot(id, |bot| bot.live.controllers.remove(owner));
            self.kick_stream(id);
            return Err(error);
        }
        self.browser_state(id, owner)
    }

    /// The bot's command queue, for a remote command to take its turn.
    fn queue_of(&self, id: &str) -> Result<Arc<QueueMutex<()>>, EngineError> {
        self.with_bot(id, |bot| bot.queue.clone())
    }

    fn require_active(&self, id: &str, page: &str) -> Result<(), EngineError> {
        if self.with_bot(id, |bot| active_is(bot, page))? {
            Ok(())
        } else {
            Err(EngineError::refused("The active browser page changed."))
        }
    }

    /// `frame`: one picture of the active page, as a JPEG with the CSS viewport it was taken at, or a thumbnail of it.
    async fn remote_frame(
        self: &Rc<Self>,
        bot: &BotIdentity,
        owner: &str,
        connection: Check<'_>,
        thumbnail: bool,
    ) -> Result<BrowserFrameResult, EngineError> {
        connection()?;
        self.open(bot).await?;
        let id = bot.id.as_str();
        let (ticket, page, revision, private) = self.with_bot(id, |open| {
            (
                open.access.ticket(),
                open.tabs.get(open.active).map(|tab| tab.page.clone()),
                open.viewport_revision,
                open.access.private_active(),
            )
        })?;
        let page = match page {
            Some(page) if !private => page,
            _ => {
                return Ok(BrowserFrameResult {
                    state: self.browser_state(id, owner)?,
                    frame: None,
                    unchanged: None,
                });
            }
        };
        let check = || -> Result<(), EngineError> {
            connection()?;
            self.with_bot(id, |open| -> Result<(), EngineError> {
                open.access.check(ticket, false)?;
                if !active_is(open, &page) || open.viewport_revision != revision {
                    return Err(EngineError::refused(
                        "The browser page or viewport changed; this frame was discarded.",
                    ));
                }
                Ok(())
            })?
        };
        // A capture is a command like any other: it takes its turn.
        let guard = self.begin_tool(bot).await?;
        let result = async {
            let _turn = self.queue_of(id)?.lock_owned().await;
            check()?;
            let tab = self.tab_of(id, &page)?;
            let picture = self.capture(&tab, thumbnail, &check).await?;
            check()?;
            let state = self.browser_state(id, owner)?;
            let frame = self.with_bot(id, |open| browser_frame(open, &page, picture))?;
            Ok(BrowserFrameResult {
                state,
                frame: Some(frame),
                unchanged: None,
            })
        }
        .await;
        guard.end();
        result
    }

    /// A JPEG of the page (or a thumbnail of it), with the CSS viewport it shows as its device size.
    async fn capture(
        &self,
        tab: &TabHandle,
        thumbnail: bool,
        check: Check<'_>,
    ) -> Result<Frame, EngineError> {
        let bad = |message: &str| EngineError::refused(message);
        let timed_out = || EngineError::refused("The browser frame timed out.");
        check()?;
        let metrics = self
            .within(CAPTURE_LIMIT, tab.cdp::<PageGetLayoutMetrics>(&NoParams {}))
            .await
            .ok_or_else(timed_out)??
            .css_visual_viewport;
        check()?;
        let (width, height) = (metrics.client_width.round(), metrics.client_height.round());
        if !(1.0..=f64::from(MAX_SIDE)).contains(&width)
            || !(1.0..=f64::from(MAX_SIDE)).contains(&height)
        {
            return Err(bad("The browser CSS viewport exceeds its limit."));
        }
        let viewport = (width as u32, height as u32);
        let shoot = |scale: Option<f64>| {
            let clip = scale.map(|scale| Clip {
                x: metrics.page_x,
                y: metrics.page_y,
                width,
                height,
                scale,
            });
            CaptureScreenshotParams {
                format: "jpeg".to_string(),
                quality: Some(if thumbnail { 50 } else { 60 }),
                clip,
                capture_beyond_viewport: false,
            }
        };
        let take = |params: CaptureScreenshotParams| async move {
            let reply = self
                .within(CAPTURE_LIMIT, tab.cdp::<PageCaptureScreenshot>(&params))
                .await
                .ok_or_else(timed_out)??;
            check()?;
            let head: String = reply.data.chars().take(65536).collect();
            let bytes =
                base64::Engine::decode(&base64::engine::general_purpose::STANDARD, head.as_bytes())
                    .map_err(|_| bad("The browser frame was invalid or exceeded 2 MiB."))?;
            let (w, h) = jpeg_size(&bytes)
                .ok_or_else(|| bad("The browser returned an invalid frame size."))?;
            if reply.data.len() > crate::browser::stream::IMAGE_LIMIT.div_ceil(3) * 4
                || w > MAX_SIDE
                || h > MAX_SIDE
            {
                return Err(bad("The browser returned an invalid frame size."));
            }
            Ok::<_, EngineError>((reply.data, w, h))
        };
        let picture = |(data, width, height): (String, u32, u32)| Frame {
            data,
            width,
            height,
            device_width: viewport.0,
            device_height: viewport.1,
        };
        if !thumbnail {
            return Ok(picture(take(shoot(None)).await?));
        }
        // A thumbnail fits 320 by 240: ask for the scale that does, and once more if the picture came out larger.
        let mut scale = (THUMBNAIL.0 / width).min(THUMBNAIL.1 / height).min(1.0);
        let mut taken = take(shoot(Some(scale))).await?;
        if f64::from(taken.1) > THUMBNAIL.0 || f64::from(taken.2) > THUMBNAIL.1 {
            let fit = (THUMBNAIL.0 / f64::from(taken.1)).min(THUMBNAIL.1 / f64::from(taken.2));
            scale *= fit * 0.98;
            taken = take(shoot(Some(scale))).await?;
        }
        if taken.0.len() / 4 * 3 > THUMBNAIL_BYTES {
            return Err(bad("The browser thumbnail exceeded 64 KiB."));
        }
        Ok(picture(taken))
    }

    /// `resize`: a remote controller fixes the page's viewport, unless the panel shows it (it follows the panel).
    async fn remote_resize(
        self: &Rc<Self>,
        bot: &BotIdentity,
        page_id: &str,
        width: u32,
        height: u32,
        owner: &str,
        check: Check<'_>,
    ) -> Result<Reply, EngineError> {
        let guard = self.begin_tool(bot).await?;
        let id = bot.id.as_str();
        let result = async {
            let _turn = self.queue_of(id)?.lock_owned().await;
            check()?;
            let tab = self.page_of(id, Some(page_id))?;
            self.require_active(id, page_id)?;
            if self.with_bot(id, |open| open.shown)? {
                return Err(EngineError::refused(
                    "The browser follows the local Computer panel size while that panel is visible.",
                ));
            }
            if !(240..=2560).contains(&width) || !(180..=1600).contains(&height) {
                return Err(EngineError::refused(
                    "Browser dimensions must be 240\u{2013}2560 by 180\u{2013}1600.",
                ));
            }
            tab.cdp::<EmulationSetDeviceMetricsOverride>(&SetDeviceMetricsParams {
                width,
                height,
                device_scale_factor: 0.0,
                mobile: false,
            })
            .await?;
            check()?;
            self.with_bot(id, |open| {
                open.viewport_revision += 1;
                open.live.viewport = None;
                open.live.sized = None;
            })?;
            self.changed(id);
            Ok(Reply::state(self.browser_state(id, owner)?))
        }
        .await;
        guard.end();
        result
    }

    /// `input`: a remote controller's pointer, wheel, key or text, inside the viewport of its current frame.
    async fn remote_input(
        self: &Rc<Self>,
        bot: &BotIdentity,
        page_id: &str,
        viewport_revision: u64,
        input: &BrowserInput,
        check: Check<'_>,
    ) -> Result<Reply, EngineError> {
        let guard = self.begin_tool(bot).await?;
        let id = bot.id.as_str();
        let result = async {
            let _turn = self.queue_of(id)?.lock_owned().await;
            check()?;
            let tab = self.page_of(id, Some(page_id))?;
            self.require_active(id, page_id)?;
            if self.with_bot(id, |open| open.viewport_revision)? != viewport_revision {
                return Err(EngineError::refused(
                    "The browser viewport changed; wait for its current frame.",
                ));
            }
            let (width, height) = self.css_viewport(id, &tab).await?;
            if let BrowserInput::Mouse { x, y, .. } | BrowserInput::Wheel { x, y, .. } = input
                && (*x >= width || *y >= height)
            {
                return Err(EngineError::refused(
                    "Browser input must be inside the current viewport.",
                ));
            }
            self.inject(id, &tab, input, 0, None, &[]).await?;
            check()?;
            Ok(Reply::empty())
        }
        .await;
        guard.end();
        if let Err(error) = &result {
            // The phone only hears that the PC could not do it; the reason stays here.
            log::warn!("a remote browser input was refused: {error}");
        }
        result
    }

    /// The page's viewport in CSS pixels: its newest frame's, or the page's own layout.
    async fn css_viewport(&self, id: &str, tab: &TabHandle) -> Result<(f64, f64), EngineError> {
        if let Some((width, height)) = self.with_bot(id, |bot| bot.live.viewport)? {
            return Ok((f64::from(width), f64::from(height)));
        }
        let metrics = self
            .within(CAPTURE_LIMIT, tab.cdp::<PageGetLayoutMetrics>(&NoParams {}))
            .await
            .ok_or_else(|| EngineError::refused("The browser frame timed out."))??
            .css_visual_viewport;
        Ok((metrics.client_width, metrics.client_height))
    }

    /// Forgets the controllers whose disconnect has been remembered long enough.
    pub(super) fn forget_remotes(&self, now: Instant) {
        self.remotes
            .borrow_mut()
            .retain(|_, closed| closed.is_none_or(|at| at > now));
    }

    /// The daemon restarted: nobody watches any more, and a controller that held a browser gives it back.
    pub(super) async fn forget_watchers(self: &Rc<Self>) {
        let now = self.now();
        for closed in self.remotes.borrow_mut().values_mut() {
            *closed = Some(now + CONTROLLER_MEMORY);
        }
        let held: Vec<(String, String, String)> = self
            .bots
            .borrow_mut()
            .iter_mut()
            .filter_map(|(id, bot)| {
                bot.live.controllers.clear();
                let owner = bot.access.owner().filter(|owner| *owner != LOCAL)?;
                Some((id.clone(), bot.home.clone(), owner.to_owned()))
            })
            .collect();
        let ids: Vec<String> = self.bots.borrow().keys().cloned().collect();
        for id in ids {
            self.kick_stream(&id);
        }
        for (id, home, owner) in held {
            let bot = BotIdentity {
                id,
                name: String::new(),
                home_folder: home,
                project_folder: None,
            };
            if let Err(error) = self
                .control(&bot, BrowserControl::Bot, &owner, false, None)
                .await
            {
                log::warn!("could not hand a browser back after the daemon restarted: {error}");
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn picture(n: u32) -> Frame {
        Frame {
            data: n.to_string(),
            width: 100 + n,
            height: 100,
            device_width: 100,
            device_height: 100,
        }
    }

    fn watching(owners: &[&str]) -> HashMap<String, u32> {
        owners
            .iter()
            .map(|owner| ((*owner).to_owned(), 10))
            .collect()
    }

    #[test]
    fn a_frame_told_in_device_pixels_gets_the_fitted_css_size() {
        let sized = ("page".to_owned(), [536, 654], 2.0);
        let mut frame = Frame {
            device_width: 1072,
            device_height: 1308,
            ..picture(0)
        };
        to_css(&mut frame, Some(&sized), "page");
        assert_eq!((frame.device_width, frame.device_height), (536, 654));
        // A frame from before the fit, another page's, or one at scale 1 keeps its own size.
        for (sized, page) in [
            (("page".to_owned(), [700, 654], 2.0), "page"),
            (("other".to_owned(), [536, 654], 2.0), "page"),
            (("page".to_owned(), [1072, 1308], 1.0), "page"),
        ] {
            let mut frame = Frame {
                device_width: 1072,
                device_height: 1308,
                ..picture(0)
            };
            to_css(&mut frame, Some(&sized), page);
            assert_eq!((frame.device_width, frame.device_height), (1072, 1308));
        }
    }

    #[test]
    fn a_controller_that_joins_a_still_page_gets_its_newest_frame() {
        assert!(Source::new("page".to_owned(), 60, &HashMap::new()).panel_only);
        let mut source = Source::new("page".to_owned(), 10, &watching(&["rpc:phone"]));
        assert!(!source.panel_only);
        // The first watcher gets the screencast's first frame; looking again repeats nothing.
        assert_eq!(source.greet(&watching(&["rpc:phone"])), None);
        source.last = Some(picture(1));
        assert_eq!(source.greet(&watching(&["rpc:phone"])), None);
        // A second one joins while the page stands still: the newest frame goes out again.
        assert_eq!(
            source.greet(&watching(&["rpc:phone", "rpc:pc"])),
            Some(picture(1))
        );
        // A third joins while that delivery runs: its frame waits for it, and is delivered next.
        source.last = Some(picture(2));
        assert_eq!(
            source.greet(&watching(&["rpc:phone", "rpc:pc", "rpc:tablet"])),
            None
        );
        assert_eq!(source.newest.delivered(), Some(picture(2)));
        assert_eq!(source.newest.delivered(), None);
        // One who left and comes back is greeted again.
        assert_eq!(source.greet(&watching(&["rpc:phone"])), None);
        assert_eq!(
            source.greet(&watching(&["rpc:phone", "rpc:pc"])),
            Some(picture(2))
        );
    }

    #[test]
    fn a_joined_controller_without_a_frame_yet_waits_for_the_first() {
        let mut source = Source::new("page".to_owned(), 10, &HashMap::new());
        assert_eq!(source.greet(&watching(&["rpc:phone"])), None);
        source.last = Some(picture(1));
        assert_eq!(source.greet(&watching(&["rpc:phone"])), None);
    }

    #[test]
    fn the_panel_keeps_chromes_own_scale_only_when_chrome_started_at_the_screens() {
        assert_eq!(panel_device_scale(ScaleMode::Flag, 2.0), 0.0);
        assert_eq!(panel_device_scale(ScaleMode::Emulation, 2.0), 2.0);
        assert_eq!(panel_device_scale(ScaleMode::Shot, 2.0), 2.0);
        let scaled = ScaledMetricsParams {
            width: 536,
            height: 662,
            device_scale_factor: 2.0,
            mobile: false,
            scale: 2.0,
        };
        assert_eq!(
            serde_json::to_string(&scaled).unwrap(),
            r#"{"width":536,"height":662,"deviceScaleFactor":2.0,"mobile":false,"scale":2.0}"#
        );
    }

    fn key(down: bool, chars: &str, chars_ign: &str, code: u16, mods: u64) -> Vec<PanelEvent> {
        panel_events(&PersonInput::Key {
            down,
            chars: chars.to_owned(),
            chars_ign: chars_ign.to_owned(),
            code,
            mods,
            repeat: false,
        })
    }

    #[test]
    fn mac_modifier_flags_become_cdp_bits() {
        assert_eq!(cdp_modifiers(0), 0);
        assert_eq!(cdp_modifiers(SHIFT), 8);
        assert_eq!(cdp_modifiers(CONTROL), 2);
        assert_eq!(cdp_modifiers(OPTION), 1);
        assert_eq!(cdp_modifiers(COMMAND), 4);
        assert_eq!(cdp_modifiers(COMMAND | SHIFT | 0xff), 12);
    }

    #[test]
    fn a_click_is_a_left_press_and_release_with_its_count() {
        let down = panel_events(&PersonInput::Mouse {
            event: MouseEvent::Down,
            x: 10.0,
            y: 20.0,
            clicks: 2,
            mods: SHIFT,
        });
        assert_eq!(
            down,
            vec![PanelEvent {
                input: BrowserInput::Mouse {
                    action: MouseAction::Down,
                    x: 10.0,
                    y: 20.0,
                    button: Some(MouseButton::Left),
                },
                modifiers: 8,
                clicks: Some(2),
                commands: &[],
            }]
        );
        let right = panel_events(&PersonInput::Mouse {
            event: MouseEvent::RightUp,
            x: 1.0,
            y: 1.0,
            clicks: 0,
            mods: 0,
        });
        assert!(matches!(
            right.first().map(|event| (&event.input, event.clicks)),
            Some((
                BrowserInput::Mouse {
                    action: MouseAction::Up,
                    button: Some(MouseButton::Right),
                    ..
                },
                Some(1)
            ))
        ));
        let drag = panel_events(&PersonInput::Mouse {
            event: MouseEvent::Dragged,
            x: 1.0,
            y: 1.0,
            clicks: 1,
            mods: 0,
        });
        assert!(matches!(
            drag.first().map(|event| (&event.input, event.clicks)),
            Some((
                BrowserInput::Mouse {
                    action: MouseAction::Move,
                    button: None,
                    ..
                },
                None
            ))
        ));
    }

    #[test]
    fn a_wheel_scrolls_by_its_css_pixels() {
        let wheel = panel_events(&PersonInput::Wheel {
            x: 5.0,
            y: 6.0,
            dx: 0.0,
            dy: 40.0,
        });
        assert_eq!(
            wheel.first().map(|event| &event.input),
            Some(&BrowserInput::Wheel {
                x: 5.0,
                y: 6.0,
                delta_x: 0.0,
                delta_y: 40.0,
            })
        );
    }

    #[test]
    fn keys_type_their_character_or_name_and_shortcuts_run_editing_commands() {
        let typed = key(true, "a", "a", 0, 0);
        assert_eq!(
            typed.first().map(|event| (&event.input, event.commands)),
            Some((
                &BrowserInput::Key {
                    action: KeyAction::Down,
                    key: "a".to_owned(),
                },
                &[][..]
            ))
        );
        let enter = key(true, "\r", "\r", 36, 0);
        assert!(matches!(
            enter.first().map(|event| &event.input),
            Some(BrowserInput::Key { key, .. }) if key == "Enter"
        ));
        let arrow = key(false, "\u{F702}", "\u{F702}", 123, 0);
        assert!(matches!(
            arrow.first().map(|event| &event.input),
            Some(BrowserInput::Key { action: KeyAction::Up, key }) if key == "ArrowLeft"
        ));
        let paste = key(true, "v", "v", 9, COMMAND);
        assert_eq!(
            paste.first().map(|event| (event.modifiers, event.commands)),
            Some((4, &["paste"][..]))
        );
        let redo = key(true, "Z", "z", 6, COMMAND | SHIFT);
        assert_eq!(
            redo.first().map(|event| event.commands),
            Some(&["redo"][..])
        );
        // Option types its own character, without Alt held.
        let option = key(true, "\u{e5}", "a", 0, OPTION);
        assert_eq!(
            option.first().map(|event| (&event.input, event.modifiers)),
            Some((
                &BrowserInput::Key {
                    action: KeyAction::Down,
                    key: "\u{e5}".to_owned(),
                },
                0
            ))
        );
        // A dead key's composed text goes in as text; a bare control character types nothing.
        let composed = key(true, "\u{b4}e", "e", 14, 0);
        assert_eq!(
            composed.first().map(|event| &event.input),
            Some(&BrowserInput::Text {
                text: "\u{b4}e".to_owned(),
            })
        );
        assert!(key(true, "\u{1}", "\u{1}", 0, CONTROL).is_empty());
    }

    #[test]
    fn only_the_press_of_a_clipboard_shortcut_uses_the_mac_clipboard() {
        let used = |down, letter, mods| {
            key(down, letter, letter, 0, mods)
                .first()
                .and_then(clipboard_use)
        };
        assert_eq!(used(true, "c", COMMAND), Some(Clipboard::ToMac));
        assert_eq!(used(true, "x", COMMAND), Some(Clipboard::ToMac));
        assert_eq!(used(true, "v", COMMAND), Some(Clipboard::FromMac));
        assert_eq!(used(false, "v", COMMAND), None);
        assert_eq!(used(true, "a", COMMAND), None);
        assert_eq!(used(true, "v", 0), None);
    }

    #[test]
    fn a_picture_taken_before_the_fit_is_unsettled() {
        let sized = ("page".to_owned(), [800, 600], 2.0);
        let frame = |width, height| Frame {
            data: String::new(),
            width,
            height,
            device_width: 800,
            device_height: 600,
        };
        // Seen on a Mac: 800x600 fitted into the 1426 px height the surface had before.
        assert!(unsettled(&frame(1901, 1426), Some(&sized), "page", 2.0));
        assert!(!unsettled(&frame(1600, 1200), Some(&sized), "page", 2.0));
        assert!(!unsettled(&frame(1901, 1426), Some(&sized), "other", 2.0));
        assert!(!unsettled(&frame(1901, 1426), None, "page", 2.0));
        // Larger than the screencast's limits: scaled down on purpose.
        let large = ("page".to_owned(), [800, 600], 6.0);
        assert!(!unsettled(&frame(3200, 2400), Some(&large), "page", 6.0));
    }

    #[test]
    fn editing_commands_need_command_alone() {
        assert_eq!(editing_commands("a", COMMAND), &["selectAll"]);
        assert_eq!(editing_commands("c", COMMAND | CONTROL), &[] as &[&str]);
        assert_eq!(editing_commands("c", CONTROL), &[] as &[&str]);
        assert_eq!(editing_commands("q", COMMAND), &[] as &[&str]);
    }
}
