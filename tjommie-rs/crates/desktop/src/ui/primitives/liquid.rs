//! Kiln's Liquid Glass controls, drawn by GPUI (plan 0.7.LG0; design/macos/liquid/index.html, Recipes and Limits). A
//! recipe (`theme::Recipe`) is a two-stop vertical gradient, a 1 px border in one colour, lit rims as inset shadows and a
//! soft drop shadow: nothing blurs or refracts what is in the window, because GPUI can't. The window stays Kiln's frosted
//! glass; these are its controls. `style::liquid(cx)` says whether a window draws with them (Kiln on a Mac only).
//!
//! States, as the design's sheet has them: hover and press change the fill's two stops, a press also takes the
//! compressed shadow and springs the fill in to [`PRESS_SCALE`], keyboard focus is the app's ring (2 px, 2 px off; inside
//! the edge of a capsule's slot), and an unavailable control is at [`DISABLED`] opacity.

use gpui::{Background, BoxShadow, Rgba, Styled, linear_color_stop, linear_gradient, point, px};

use crate::theme::{Recipe, Shadow};
use crate::ui::style::hsla;

/// A round glass or ink button, the header's capsule, the search capsule and the segmented track: 36 pt.
pub const CONTROL: f32 = 36.;
/// A capsule's slot (one header action): 36 x 34 pt, inside the capsule's 1 pt border.
pub const SLOT: (f32, f32) = (36., 34.);
/// The segmented control's chosen pill, and each of its options: 30 pt.
pub const SEGMENT: f32 = 30.;
/// The icon on a 36 pt control.
pub const ICON: f32 = 18.;
/// The fill's size while pressed, about its centre.
pub const PRESS_SCALE: f32 = 0.97;
/// An unavailable control's opacity, as every Tjommie control's.
pub const DISABLED: f32 = 0.38;
/// The thread fades out over this much under the header: GPUI can't blur what scrolls under it (Limits).
pub const FADE: f32 = 20.;

/// A recipe's fill: its two stops, top to bottom.
pub fn gradient(stops: [Rgba; 2]) -> Background {
    linear_gradient(
        180.,
        linear_color_stop(hsla(stops[0]), 0.),
        linear_color_stop(hsla(stops[1]), 1.),
    )
}

fn box_shadows(layers: &[Shadow], inset: bool) -> impl Iterator<Item = BoxShadow> + '_ {
    layers.iter().map(move |layer| BoxShadow {
        color: hsla(layer.color),
        offset: point(px(layer.x), px(layer.y)),
        blur_radius: px(layer.blur),
        spread_radius: px(layer.spread),
        inset,
    })
}

/// A recipe's shadows: the lit rims inside its edge, then its drop shadow, the compressed one while `pressed`.
pub fn shadows(recipe: &Recipe, pressed: bool) -> Vec<BoxShadow> {
    let drop = if pressed {
        &recipe.pressed_drop
    } else {
        &recipe.drop
    };
    box_shadows(&recipe.inset, true)
        .chain(box_shadows(drop, false))
        .collect()
}

/// Which of a recipe's looks a surface takes. Hover is the pointer's, so an element mostly asks GPUI for it (`.hover`);
/// `Pressed` is set by the control that knows it is held.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Look {
    Rest,
    Hover,
    Pressed,
}

pub trait Liquid: Styled + Sized {
    /// Draws `recipe` on this element: fill, border and shadows. The corners are the caller's.
    fn liquid(self, recipe: &Recipe, look: Look) -> Self {
        let stops = match look {
            Look::Rest => recipe.fill,
            Look::Hover => recipe.hover,
            Look::Pressed => recipe.pressed,
        };
        self.bg(gradient(stops))
            .border_1()
            .border_color(hsla(recipe.border))
            .shadow(shadows(recipe, look == Look::Pressed))
    }
}

impl<E: Styled> Liquid for E {}

#[cfg(test)]
mod tests {
    use gpui::{Hsla, px};

    use super::{CONTROL, Look, SEGMENT, SLOT, gradient, shadows};
    use crate::theme::Theme;
    use crate::ui::style::hsla;

    /// A fill is the recipe's two stops from top to bottom (CSS's 180 degrees), blended in sRGB as the design's page
    /// and its contrast table blend them.
    #[test]
    fn a_fill_runs_from_its_top_stop_to_its_bottom_stop() {
        let kiln = Theme::kiln().unwrap();
        let glass = &kiln.liquid.light.glass;
        let expected = gpui::linear_gradient(
            180.,
            gpui::linear_color_stop(hsla(glass.fill[0]), 0.),
            gpui::linear_color_stop(hsla(glass.fill[1]), 1.),
        );
        assert_eq!(gradient(glass.fill), expected);
        assert_ne!(gradient(glass.fill), gradient(glass.hover));
        assert_ne!(
            gradient(glass.fill),
            gradient([glass.fill[1], glass.fill[0]])
        );
    }

    /// The rims are inset shadows and come first; the drop shadow follows, and a press swaps it for the compressed one
    /// while the rims stay.
    #[test]
    fn a_recipes_rims_are_inset_and_a_press_compresses_its_drop_shadow() {
        let kiln = Theme::kiln().unwrap();
        for set in [&kiln.liquid.light, &kiln.liquid.dark] {
            for recipe in [&set.glass, &set.float, &set.on, &set.ink] {
                let (rest, pressed) = (shadows(recipe, false), shadows(recipe, true));
                let rims = recipe.inset.len();
                assert_eq!(rest.len(), rims + recipe.drop.len());
                assert_eq!(pressed.len(), rims + recipe.pressed_drop.len());
                assert!(rest.iter().take(rims).all(|shadow| shadow.inset));
                assert!(rest.iter().skip(rims).all(|shadow| !shadow.inset));
                assert_eq!(rest[..rims], pressed[..rims], "the rims stay while pressed");
                assert_ne!(rest[rims..], pressed[rims..], "the drop shadow compresses");
            }
        }
        // The glass control's shadows as the design writes them: x, y, blur, spread.
        let glass = shadows(&kiln.liquid.light.glass, false);
        let said: Vec<(bool, f32, f32, f32, f32)> = glass
            .iter()
            .map(|shadow| {
                (
                    shadow.inset,
                    f32::from(shadow.offset.x),
                    f32::from(shadow.offset.y),
                    f32::from(shadow.blur_radius),
                    f32::from(shadow.spread_radius),
                )
            })
            .collect();
        assert_eq!(
            said,
            vec![
                (true, 0., 1., 0., 0.),
                (true, 0., -1., 0., 0.),
                (false, 0., 1., 2., 0.),
                (false, 0., 4., 12., -4.),
            ]
        );
        assert_eq!(glass[0].blur_radius, px(0.));
        let white_90: Hsla = hsla(kiln.liquid.light.glass.inset[0].color);
        assert_eq!(glass[0].color, white_90);
    }

    /// The sizes the design's Recipes tab gives: 36 pt controls, a 36 x 34 pt slot inside the capsule's border, and a
    /// 30 pt pill in the 36 pt track (2 pt of padding and the 1 pt border each side).
    #[test]
    fn the_sizes_are_the_designs() {
        assert_eq!(CONTROL, 36.);
        assert_eq!(SLOT, (36., 34.));
        assert_eq!(
            SLOT.1 + 2.,
            CONTROL,
            "a slot and the capsule's two 1 pt borders"
        );
        assert_eq!(
            SEGMENT + 2. * (2. + 1.),
            CONTROL,
            "a pill, the track's padding and its border"
        );
        let _ = Look::Rest;
    }
}
