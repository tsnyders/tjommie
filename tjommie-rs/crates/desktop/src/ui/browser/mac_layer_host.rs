//! macOS (plan B3): the panel's live page. The helper exports the bot's page layer (variant A of the B3-0 verdict) and
//! a `LayerHost` view over the panel's page area shows it, kept at the panel's rectangle every frame and hidden while a
//! GPUI overlay covers it, the page is private or it is open in its own window. The person's mouse, wheel and keys go
//! back to the page as their own input, only while they have control. On Chrome the view hosts no layer: the panel
//! paints the page's screencast under it, and the view only takes the person's input.

use std::collections::{HashMap, HashSet};
use std::ffi::c_void;
use std::ptr::NonNull;
use std::rc::Rc;

use desktop_host::browser::Bounds as PageBounds;
use desktop_host::browser::engine::{Engine, MacNotice, Panel};
use desktop_host::browser::webkit::host::{LayerHost, OnInput};
use gpui::Window;
use protocol::browser::BrowserFrame;

/// The live page in the panel, and what the helper last said about each bot's page.
#[derive(Default)]
pub struct MacPanel {
    /// The bot whose page the panel shows, and its view.
    host: Option<(String, LayerHost)>,
    /// Each bot's exported page layer, newest first after a crash or a restart.
    contexts: HashMap<String, u32>,
    /// The bots whose page is in a window of its own ("Open in window").
    in_window: HashSet<String>,
}

/// What the panel knows of the page this frame.
pub struct Shown {
    /// The person has control: their input reaches the page.
    pub human: bool,
    /// A private interaction: the page is hidden, as on Windows.
    pub private: bool,
}

/// Physical pixels in the window to points: the page (left, top, width, height) and the part of it shown (left, top,
/// right, bottom in the page's own points).
pub fn points(panel: &Panel, scale: f64) -> ([f64; 4], Option<[f64; 4]>) {
    let edge = |value: i32| f64::from(value) / scale;
    let PageBounds {
        left,
        top,
        right,
        bottom,
    } = panel.rect;
    let rect = [
        edge(left),
        edge(top),
        edge(right - left),
        edge(bottom - top),
    ];
    let clip = panel.clip.map(|clip| {
        [
            edge(clip.left),
            edge(clip.top),
            edge(clip.right),
            edge(clip.bottom),
        ]
    });
    (rect, clip)
}

/// On Chrome, the logical size to draw a panel frame at, pixel for pixel: the page was fitted to the panel, so a frame
/// that holds its device pixels at `scale` would only be rescaled by the rounding of the fit if drawn contained, which
/// softens the text. `None` for any other frame (a capped or CSS-pixel one): it is drawn contained, as before.
pub fn native_size(frame: &BrowserFrame, scale: f32) -> Option<(f32, f32)> {
    let device = |css: Option<u32>, image: u32| {
        css.is_some_and(|css| ((css as f32 * scale).round() - image as f32).abs() <= 1.0)
    };
    (scale.is_finite()
        && scale > 0.0
        && device(frame.viewport_width, frame.width)
        && device(frame.viewport_height, frame.height))
    .then(|| (frame.width as f32 / scale, frame.height as f32 / scale))
}

impl MacPanel {
    /// Keeps the bot's page at the panel's rectangle (made on its first frame) and tells the helper where that is.
    pub fn place(
        &mut self,
        engine: &Rc<Engine>,
        bot_id: &str,
        panel: &Panel,
        shown: Shown,
        window: &Window,
    ) {
        let in_window = self.in_window.contains(bot_id);
        let Some(host) = self.host_for(engine, bot_id, window) else {
            return;
        };
        let (rect, clip) = points(panel, f64::from(window.scale_factor()));
        if let Some(on_screen) = host.place(rect, clip) {
            engine.place_page(bot_id, on_screen, f64::from(window.scale_factor()));
        }
        let hidden = panel.occluded || shown.private || in_window;
        host.set_hidden(hidden);
        host.set_accepting(shown.human && !hidden);
    }

    fn host_for(
        &mut self,
        engine: &Rc<Engine>,
        bot_id: &str,
        window: &Window,
    ) -> Option<&LayerHost> {
        if self.host.as_ref().is_none_or(|(shown, _)| shown != bot_id) {
            self.host = None;
            let parent = ns_view(window)?;
            let (weak, bot) = (Rc::downgrade(engine), bot_id.to_owned());
            let on_input: OnInput = Rc::new(move |input| {
                if let Some(engine) = weak.upgrade() {
                    engine.person_input(&bot, input);
                }
            });
            // SAFETY: GPUI's own content view of a live window, and this runs on the main thread (a deferred draw call).
            let host = unsafe { LayerHost::new(parent, on_input) }?;
            if let Some(id) = self.contexts.get(bot_id) {
                host.set_context(*id);
            }
            self.host = Some((bot_id.to_owned(), host));
        }
        self.host.as_ref().map(|(_, host)| host)
    }

    /// The panel left the bot's page: its view goes.
    pub fn hide(&mut self, bot_id: &str) {
        if self.host.as_ref().is_some_and(|(shown, _)| shown == bot_id) {
            self.host = None;
        }
    }

    /// The keyboard goes back to the app.
    pub fn focus_app(&self) {
        if let Some((_, host)) = &self.host {
            host.give_keyboard_back();
        }
    }

    /// Whether the page's view has the keyboard: GPUI must not keep a field (the address bar) focused then, or GPUI takes
    /// Cmd+A and the other shortcuts before the page sees them.
    pub fn page_has_keyboard(&self) -> bool {
        self.host
            .as_ref()
            .is_some_and(|(_, host)| host.has_keyboard())
    }

    /// Whether the bot's page is in a window of its own.
    pub fn in_window(&self, bot_id: &str) -> bool {
        self.in_window.contains(bot_id)
    }

    /// "Open in window" (`true`) or back in the panel.
    pub fn open_in_window(&mut self, engine: &Engine, bot_id: &str, show: bool) {
        if show {
            self.in_window.insert(bot_id.to_owned());
        } else {
            self.in_window.remove(bot_id);
        }
        engine.open_in_window(bot_id, show);
    }

    /// What the helper said about the bot's page. Answers whether the panel must draw again.
    pub fn heard(&mut self, bot_id: &str, notice: MacNotice) -> bool {
        let host = self
            .host
            .as_ref()
            .filter(|(shown, _)| shown == bot_id)
            .map(|(_, host)| host);
        match notice {
            MacNotice::LayerContext(id) => {
                self.contexts.insert(bot_id.to_owned(), id);
                if let Some(host) = host {
                    host.set_context(id);
                }
                false
            }
            MacNotice::Cursor(css) => {
                if let Some(host) = host {
                    host.set_cursor(&css);
                }
                false
            }
            // The person closed the page's window: the page is back in the panel.
            MacNotice::WindowClosed => self.in_window.remove(bot_id),
            // A new screencast frame (Chrome): the panel paints it.
            MacNotice::Frame => true,
        }
    }
}

/// The app window's `NSView`, the live page's parent.
fn ns_view(window: &Window) -> Option<NonNull<c_void>> {
    match raw_window_handle::HasWindowHandle::window_handle(window)
        .ok()?
        .as_raw()
    {
        raw_window_handle::RawWindowHandle::AppKit(handle) => Some(handle.ns_view),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_panel_rect_becomes_points_and_the_clip_stays_in_the_pages_own_points() {
        let panel = Panel {
            rect: PageBounds {
                left: 200,
                top: 100,
                right: 1000,
                bottom: 700,
            },
            occluded: false,
            clip: Some(PageBounds {
                left: 0,
                top: 0,
                right: 400,
                bottom: 600,
            }),
        };
        let (rect, clip) = points(&panel, 2.0);
        assert_eq!(rect, [100.0, 50.0, 400.0, 300.0]);
        assert_eq!(clip, Some([0.0, 0.0, 200.0, 300.0]));
        let at_rest = Panel {
            clip: None,
            ..panel
        };
        assert_eq!(points(&at_rest, 1.0).1, None);
    }

    fn frame(width: u32, height: u32, css: Option<(u32, u32)>) -> BrowserFrame {
        BrowserFrame {
            data: String::new(),
            mime: protocol::browser::FrameMime::Jpeg,
            width,
            height,
            sequence: 1,
            viewport_width: css.map(|(width, _)| width),
            viewport_height: css.map(|(_, height)| height),
            page_id: None,
            viewport_revision: None,
            stream_id: None,
            control_epoch: None,
            private_epoch: None,
        }
    }

    #[test]
    fn a_frame_of_device_pixels_is_drawn_pixel_for_pixel_and_any_other_contained() {
        assert_eq!(
            native_size(&frame(1600, 1200, Some((800, 600))), 2.0),
            Some((800.0, 600.0))
        );
        // A pixel off from rounding the fit still is the page's own pixels.
        assert_eq!(
            native_size(&frame(1601, 1200, Some((800, 600))), 2.0),
            Some((800.5, 600.0))
        );
        // Scaled down to the screencast's cap, or taken at CSS pixels: drawn contained.
        assert_eq!(
            native_size(&frame(2560, 1600, Some((1400, 875))), 2.0),
            None
        );
        assert_eq!(native_size(&frame(800, 600, Some((800, 600))), 2.0), None);
        assert_eq!(native_size(&frame(800, 600, None), 1.0), None);
        assert_eq!(native_size(&frame(800, 600, Some((800, 600))), 0.0), None);
    }
}
