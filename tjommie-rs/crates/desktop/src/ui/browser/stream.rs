//! Another PC's page as a picture (Phase 3 plan T3.7; browser-panel.tsx `Viewport`): the live stream's frames
//! (`browser.streamFrame`), or the polled `browser.frame` on a daemon without the stream, drawn contained in the page's
//! place. A new frame is decoded while the last one stays on screen, and shown before the newest one after it is started;
//! once it is drawn, the session is told (`Drawn`), so the stream sends the next: the daemon holds at most two
//! unacknowledged frames, so the viewer paces the stream. A private interaction shows no picture at all, whatever
//! reaches the panel.

use std::cell::Cell;
use std::rc::Rc;
use std::sync::Arc;

use base64::Engine as _;
use gpui::{
    AnyElement, App, Asset, Image, ImageFormat, ImageSource, IntoElement, ObjectFit,
    ParentElement as _, RenderImage, Styled as _, StyledImage as _, Window, canvas, div, img,
};
use protocol::browser::BrowserFrame;

use crate::guard::guarded;

/// Decodes a frame's picture off the main thread: none if it isn't one. (GPUI's own decoder doesn't tell a broken
/// picture from one still being decoded.)
enum Decoder {}

impl Asset for Decoder {
    type Source = Arc<Image>;
    type Output = Option<Arc<RenderImage>>;

    fn load(
        image: Arc<Image>,
        cx: &mut App,
    ) -> impl Future<Output = Self::Output> + Send + 'static {
        let renderer = cx.svg_renderer();
        async move {
            image
                .to_image_data(renderer)
                .inspect_err(|error| log::warn!("A browser frame was no picture: {error}"))
                .ok()
        }
    }
}

/// A frame and its picture.
struct Shown {
    frame: BrowserFrame,
    image: Arc<Image>,
    /// The decoded picture, once GPUI has it.
    render: Option<Arc<RenderImage>>,
    /// The session has been told it was drawn.
    reported: Rc<Cell<bool>>,
}

/// The picture a remote panel shows, kept across frames.
#[derive(Default)]
pub struct RemotePicture {
    current: Option<Shown>,
    /// The next frame, being decoded.
    pending: Option<Shown>,
}

/// Whether two frames are the same picture: the same stream, sequence and page layout.
fn same(a: &BrowserFrame, b: &BrowserFrame) -> bool {
    a.sequence == b.sequence && same_page(a, b) && a.data.len() == b.data.len()
}

/// Whether two frames are of the same stream and page layout.
fn same_page(a: &BrowserFrame, b: &BrowserFrame) -> bool {
    a.stream_id == b.stream_id
        && a.page_id == b.page_id
        && a.viewport_revision == b.viewport_revision
}

impl RemotePicture {
    /// Takes the view's frame (none while private): a new one starts decoding, and replaces the picture on screen once
    /// it is ready. One of the same page that is still being decoded is finished and shown first: dropping it for each
    /// newer one would freeze the screen while frames come faster than they decode. Its being ready draws the panel
    /// again, which then takes the newest.
    pub fn take(
        &mut self,
        frame: Option<&BrowserFrame>,
        private: bool,
        window: &mut Window,
        cx: &mut App,
    ) {
        let frame = frame.filter(|_| !private);
        let Some(frame) = frame else {
            self.clear(window, cx);
            return;
        };
        if let Some(old) = self
            .pending
            .take_if(|pending| !same_page(&pending.frame, frame))
        {
            forget(old, window, cx);
        }
        let decoding = self.show_decoded(window, cx);
        let known = [&self.current, &self.pending]
            .into_iter()
            .flatten()
            .any(|shown| same(&shown.frame, frame));
        if decoding || known {
            return;
        }
        let Ok(bytes) = base64::engine::general_purpose::STANDARD.decode(&frame.data) else {
            log::warn!("A browser frame that isn't base64 was dropped");
            return;
        };
        let next = Shown {
            frame: frame.clone(),
            image: Arc::new(Image::from_bytes(ImageFormat::Jpeg, bytes)),
            render: None,
            reported: Rc::default(),
        };
        if let Some(broken) = self.pending.replace(next) {
            forget(broken, window, cx);
        }
        self.show_decoded(window, cx);
    }

    /// Puts the pending picture on screen if it is decoded. Whether it is still being decoded; a broken one stays
    /// pending, so it isn't decoded again.
    fn show_decoded(&mut self, window: &mut Window, cx: &mut App) -> bool {
        let Some(pending) = &self.pending else {
            return false;
        };
        let Some(decoded) = window.use_asset::<Decoder>(&pending.image, cx) else {
            return true;
        };
        if let Some(render) = decoded
            && let Some(mut pending) = self.pending.take()
        {
            pending.render = Some(render);
            if let Some(old) = self.current.replace(pending) {
                forget(old, window, cx);
            }
        }
        false
    }

    /// Drops every picture (private, or no frame).
    pub fn clear(&mut self, window: &mut Window, cx: &mut App) {
        for shown in [self.current.take(), self.pending.take()]
            .into_iter()
            .flatten()
        {
            forget(shown, window, cx);
        }
    }

    /// The frame on screen, if any.
    pub fn frame(&self) -> Option<&BrowserFrame> {
        self.current.as_ref().map(|shown| &shown.frame)
    }

    /// Whether GPUI still holds the picture now on screen, decoded and in its atlas: asked again later.
    #[cfg(test)]
    pub fn held(&self) -> impl Fn(&Window, &App) -> (bool, bool) + use<> {
        let shown = self.current.as_ref().expect("a picture on screen");
        let (image, render) = (shown.image.clone(), shown.render.clone().unwrap());
        move |window, cx| {
            (
                cx.has_asset::<Decoder>(&image),
                window.has_image_atlas_entry(&render),
            )
        }
    }

    /// The picture on screen as GPUI decoded it, four bytes a pixel.
    #[cfg(test)]
    pub fn pixels(&self) -> Vec<u8> {
        let shown = self.current.as_ref().expect("a picture on screen");
        let render = shown.render.as_ref().unwrap();
        render.as_bytes(0).unwrap().to_vec()
    }

    /// The picture, letterboxed in its place, telling `drawn` once per frame after it is painted.
    pub fn element(
        &self,
        drawn: impl Fn(BrowserFrame, &mut Window, &mut App) + 'static,
    ) -> Option<AnyElement> {
        let shown = self.current.as_ref()?;
        let render = shown.render.clone()?;
        let (frame, reported) = (shown.frame.clone(), shown.reported.clone());
        Some(
            div()
                .absolute()
                .size_full()
                .child(
                    img(ImageSource::Render(render))
                        .size_full()
                        .object_fit(ObjectFit::Contain),
                )
                .child(
                    canvas(
                        |_, _, _| {},
                        move |_, _, window, cx| {
                            if !reported.replace(true) {
                                let frame = frame.clone();
                                let drawn = Rc::new(drawn);
                                window.defer(cx, move |window, cx| {
                                    guarded("report a drawn frame", || drawn(frame, window, cx));
                                });
                            }
                        },
                    )
                    .absolute()
                    .size_full(),
                )
                .into_any_element(),
        )
    }
}

/// Lets GPUI forget a picture no longer shown: its decoded asset and its place in the atlas.
fn forget(shown: Shown, window: &mut Window, cx: &mut App) {
    if let Some(render) = shown.render {
        let _ = window.drop_image(render);
    }
    cx.remove_asset::<Decoder>(&shown.image);
}
