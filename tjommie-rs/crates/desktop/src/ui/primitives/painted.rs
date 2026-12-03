//! Reads the colour GPUI paints each glyph in (tests only).
//!
//! A test window keeps no glyphs in its scene: its text system has no rasters, so `Window::paint_glyph` adds no
//! sprite, and GPUI's test API reads quads and underlines only. But for every glyph it paints, `paint_glyph` asks the
//! text system two things in turn: how far to dilate a glyph of this colour, then the glyph's raster bounds. The text
//! system here notes the colour from the first and the glyph from the second, so a test can ask what colour a text
//! was painted in.
//!
//! GPUI keeps the raster bounds it has asked for, by glyph and dilation. So that every glyph of a frame is asked
//! for, this text system gives each glyph it lays out an id of its own, and answers the dilation with a number that
//! `forget` changes. A laid-out line painted twice between two `forget`s is noted the second time with its colours
//! alone, so read one frame at a time: `forget`, draw, read.
//!
//! The colour is the glyph's own, as its element gave it to GPUI: an enclosing element's opacity is not in it.

use std::borrow::Cow;
use std::panic::AssertUnwindSafe;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use gpui::{
    Bounds, DevicePixels, Font, FontId, FontMetrics, FontRun, GlyphId, Hsla, LineLayout,
    NoopTextSystem, Pixels, PlatformTextSystem, RenderGlyphParams, Rgba, Size, TestAppContext,
    TextRenderingMode, VisualTestContext,
};

/// `top` over `under` (source-over), as the screen blends them.
fn over(top: Rgba, under: Rgba) -> Rgba {
    let a = top.a + under.a * (1. - top.a);
    if a <= 0. {
        return under;
    }
    let blend = |top_part: f32, under_part: f32| {
        (top_part * top.a + under_part * under.a * (1. - top.a)) / a
    };
    Rgba {
        r: blend(top.r, under.r),
        g: blend(top.g, under.g),
        b: blend(top.b, under.b),
        a,
    }
}

/// The colour that the fills painted under the middle of `id` give together in the last frame, the later over the
/// earlier. Panics when they don't cover it: what shows there would then depend on what is behind the window.
pub(crate) fn fill_under(cx: &mut VisualTestContext, id: &'static str) -> Rgba {
    let middle = cx
        .debug_bounds(id)
        .unwrap_or_else(|| panic!("{id} is not on screen"))
        .center();
    cx.update(|window, _| {
        let at = middle.scale(window.scale_factor());
        let mut under = Rgba {
            r: 0.,
            g: 0.,
            b: 0.,
            a: 0.,
        };
        for quad in window.painted_quads() {
            if !quad.bounds.contains(&at) || !quad.content_mask.bounds.contains(&at) {
                continue;
            }
            let fill = quad
                .background
                .as_solid()
                .unwrap_or_else(|| panic!("a gradient is painted under {id}"));
            under = over(Rgba::from(fill), under);
        }
        assert!(
            under.a > 0.999,
            "the fills under {id} let the backdrop through: {under:?}"
        );
        under
    })
}

/// WCAG's contrast of `ink` drawn on `fill`: a see-through ink is blended onto the fill first.
pub(crate) fn contrast(ink: Hsla, fill: Rgba) -> f32 {
    fn luminance(colour: Rgba) -> f32 {
        let linear = |part: f32| {
            if part <= 0.04045 {
                part / 12.92
            } else {
                ((part + 0.055) / 1.055).powf(2.4)
            }
        };
        0.2126 * linear(colour.r) + 0.7152 * linear(colour.g) + 0.0722 * linear(colour.b)
    }
    let (ink, fill) = (luminance(over(Rgba::from(ink), fill)), luminance(fill));
    (ink.max(fill) + 0.05) / (ink.min(fill) + 0.05)
}

/// The first id given to a laid-out glyph: far above the ids the plain text system gives a character.
const FIRST_ID: u32 = 1 << 24;

#[derive(Default)]
struct Notes {
    /// The character of each glyph laid out, by its id less `FIRST_ID`.
    laid_out: Vec<char>,
    /// The colour `paint_glyph` last asked about, until its glyph is known.
    asked: Option<Hsla>,
    /// What was painted since `forget`, in order: the character (when GPUI asked for its bounds) and its colour.
    painted: Vec<(Option<char>, Hsla)>,
    /// What the dilation is answered with: another number after each `forget`.
    round: u8,
}

/// The test text system (`NoopTextSystem`: the same layout), noting each glyph painted and its colour.
pub(crate) struct PaintedText {
    plain: NoopTextSystem,
    notes: Mutex<Notes>,
}

impl PaintedText {
    /// Runs `test` as `#[gpui::test]` would, in an app whose text system notes what is painted.
    pub(crate) fn test(test: impl FnOnce(&mut TestAppContext, &PaintedText) + 'static) {
        let test = AssertUnwindSafe(test);
        gpui::run_test_once(
            0,
            Box::new(move |dispatcher| {
                let test = test;
                let painted = Arc::new(PaintedText {
                    plain: NoopTextSystem::new(),
                    notes: Mutex::default(),
                });
                let mut cx = TestAppContext::build_with_text_system(
                    dispatcher.clone(),
                    None,
                    painted.clone(),
                );
                let _entity_refcounts = cx.app.borrow().ref_counts_drop_handle();
                (test.0)(&mut cx, &painted);
                cx.run_until_parked();
                cx.update(|cx| {
                    cx.background_executor().forbid_parking();
                    cx.quit();
                });
                cx.run_until_parked();
                drop(cx);
                dispatcher.drain_tasks();
            }),
        );
    }

    fn notes(&self) -> MutexGuard<'_, Notes> {
        self.notes.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Forgets what was painted: what is read next is what the frames drawn from here on painted.
    pub(crate) fn forget(&self) {
        let mut notes = self.notes();
        notes.asked = None;
        notes.painted.clear();
        notes.round = notes
            .round
            .checked_add(1)
            .expect("a test forgets at most 255 times");
    }

    /// The one colour `text` was painted in since `forget`. Panics when it wasn't painted whole, or was painted in
    /// more than one colour.
    pub(crate) fn colour_of(&self, text: &str) -> Hsla {
        let mut notes = self.notes();
        if let Some(unseen) = notes.asked.take() {
            notes.painted.push((None, unseen));
        }
        let wanted: Vec<char> = text.chars().collect();
        let mut colours: Vec<Hsla> = Vec::new();
        for found in notes.painted.windows(wanted.len()) {
            let spelled = found
                .iter()
                .zip(&wanted)
                .all(|((painted, _), wanted)| *painted == Some(*wanted));
            if spelled {
                for (_, colour) in found {
                    if !colours.contains(colour) {
                        colours.push(*colour);
                    }
                }
            }
        }
        match colours.as_slice() {
            [colour] => *colour,
            [] => panic!(
                "{text:?} was not painted. Painted: {:?}",
                notes
                    .painted
                    .iter()
                    .map(|(painted, _)| painted.unwrap_or('\u{b7}'))
                    .collect::<String>()
            ),
            several => panic!("{text:?} was painted in more than one colour: {several:?}"),
        }
    }

    /// Every colour text was painted in since `forget`, each with the characters painted in it (a middle dot for one
    /// GPUI didn't name).
    pub(crate) fn colours(&self) -> Vec<(Hsla, String)> {
        let mut notes = self.notes();
        if let Some(unseen) = notes.asked.take() {
            notes.painted.push((None, unseen));
        }
        let mut found: Vec<(Hsla, String)> = Vec::new();
        for (character, colour) in &notes.painted {
            let character = character.unwrap_or('\u{b7}');
            match found.iter_mut().find(|(known, _)| known == colour) {
                Some((_, text)) => text.push(character),
                None => found.push((*colour, character.to_string())),
            }
        }
        found
    }

    /// The plain text system's id for a glyph laid out here: its metrics go by the character.
    fn plain_id(&self, font: FontId, glyph: GlyphId) -> GlyphId {
        let laid_out = glyph
            .0
            .checked_sub(FIRST_ID)
            .and_then(|at| self.notes().laid_out.get(at as usize).copied());
        laid_out
            .and_then(|character| self.plain.glyph_for_char(font, character))
            .unwrap_or(glyph)
    }
}

impl PlatformTextSystem for PaintedText {
    fn add_fonts(&self, fonts: Vec<Cow<'static, [u8]>>) -> gpui::Result<()> {
        self.plain.add_fonts(fonts)
    }

    fn all_font_names(&self) -> Vec<String> {
        self.plain.all_font_names()
    }

    fn font_id(&self, descriptor: &Font) -> gpui::Result<FontId> {
        self.plain.font_id(descriptor)
    }

    fn font_metrics(&self, font_id: FontId) -> FontMetrics {
        self.plain.font_metrics(font_id)
    }

    fn typographic_bounds(&self, font_id: FontId, glyph_id: GlyphId) -> gpui::Result<Bounds<f32>> {
        self.plain
            .typographic_bounds(font_id, self.plain_id(font_id, glyph_id))
    }

    fn advance(&self, font_id: FontId, glyph_id: GlyphId) -> gpui::Result<Size<f32>> {
        self.plain
            .advance(font_id, self.plain_id(font_id, glyph_id))
    }

    fn glyph_for_char(&self, font_id: FontId, ch: char) -> Option<GlyphId> {
        self.plain.glyph_for_char(font_id, ch)
    }

    /// The second thing `paint_glyph` asks: which glyph the colour just asked about belongs to.
    fn glyph_raster_bounds(
        &self,
        params: &RenderGlyphParams,
    ) -> gpui::Result<Bounds<DevicePixels>> {
        let mut notes = self.notes();
        if let Some(colour) = notes.asked.take() {
            let character = params
                .glyph_id
                .0
                .checked_sub(FIRST_ID)
                .and_then(|at| notes.laid_out.get(at as usize).copied());
            notes.painted.push((character, colour));
        }
        drop(notes);
        self.plain.glyph_raster_bounds(params)
    }

    fn rasterize_glyph(
        &self,
        params: &RenderGlyphParams,
        raster_bounds: Bounds<DevicePixels>,
    ) -> gpui::Result<(Size<DevicePixels>, Vec<u8>)> {
        self.plain.rasterize_glyph(params, raster_bounds)
    }

    /// The plain layout, each glyph under an id of its own that leads back to its character.
    fn layout_line(&self, text: &str, font_size: Pixels, runs: &[FontRun]) -> LineLayout {
        let mut layout = self.plain.layout_line(text, font_size, runs);
        let mut notes = self.notes();
        for glyph in layout.runs.iter_mut().flat_map(|run| run.glyphs.iter_mut()) {
            let character = text
                .get(glyph.index..)
                .and_then(|rest| rest.chars().next())
                .unwrap_or(char::REPLACEMENT_CHARACTER);
            glyph.id = GlyphId(FIRST_ID + notes.laid_out.len() as u32);
            notes.laid_out.push(character);
        }
        layout
    }

    fn recommended_rendering_mode(&self, font_id: FontId, font_size: Pixels) -> TextRenderingMode {
        self.plain.recommended_rendering_mode(font_id, font_size)
    }

    /// The first thing `paint_glyph` asks, with the glyph's colour. A colour whose glyph GPUI then didn't ask for
    /// (it had its bounds already) is noted without its character.
    fn glyph_dilation_for_color(&self, color: Hsla) -> u8 {
        let mut notes = self.notes();
        if let Some(unseen) = notes.asked.replace(color) {
            notes.painted.push((None, unseen));
        }
        notes.round
    }
}

/// The caret's colour in the last frame: the one narrow upright bar filled inside `id`. Panics when there is none
/// (nothing in `id` has the keys, or the caret is in the dark half of its blink) or more than one.
pub(crate) fn caret_in(cx: &mut VisualTestContext, id: &'static str) -> Hsla {
    let inside = cx
        .debug_bounds(id)
        .unwrap_or_else(|| panic!("{id} is not on screen"));
    cx.update(|window, _| {
        let scale = window.scale_factor();
        let inside = inside.scale(scale);
        let bars: Vec<Hsla> = window
            .painted_quads()
            .into_iter()
            .filter(|quad| {
                let (width, height) = (quad.bounds.size.width.0, quad.bounds.size.height.0);
                inside.contains(&quad.bounds.origin)
                    && inside.contains(&quad.bounds.bottom_right())
                    && width <= 3. * scale
                    && height >= 8. * scale
            })
            .filter_map(|quad| quad.background.as_solid())
            .filter(|fill| fill.a > 0.)
            .collect();
        match bars.as_slice() {
            [caret] => *caret,
            bars => panic!("{id} holds {} carets: {bars:?}", bars.len()),
        }
    })
}
