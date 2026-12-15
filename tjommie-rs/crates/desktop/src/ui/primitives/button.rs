//! Buttons (overlays.html `.btn` and `.icon-btn`; `pill.tsx`, `icon-button.tsx`). Pressing compresses the fill to the
//! press-fill size and leaves the label where it is. Enter and Space press a focused button. The press handler is
//! guarded here, so callers pass a plain closure.
//!
//! In Kiln on a Mac (`style::liquid`, plan 0.7.LG1) the icon buttons are Liquid controls: the grey one is glass, the
//! dark one ink, and one in a capsule is a slot. Every other theme, and every Windows build, draws them as before.

use std::rc::Rc;

use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyView, App, AppContext as _, Div, Entity, InteractiveElement as _, IntoElement, MouseButton,
    ParentElement as _, RenderOnce, Rgba, Role, SharedString, Stateful,
    StatefulInteractiveElement as _, Styled as _, Transformation, Window, div, relative, svg,
};

use super::focus_handle;
use super::liquid::{self, Liquid as _, Look};
use crate::guard::guarded;
use crate::keymap::{self, Press};
use crate::semantic::{Semantic, SemanticDisabled as _, SemanticExt as _};
use crate::theme::{LiquidSet, Palette, Recipe, Theme};
use crate::ui::style::{TypeExt as _, hsla, palette, r, ring_or_reveal, shadows, theme};

/// A press or select handler; the primitives run it inside the guard.
pub type Handler = Rc<dyn Fn(&mut Window, &mut App)>;

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum PillVariant {
    /// The near-black action.
    Primary,
    /// Stone: the quiet choice.
    Grey,
    /// White with the card shadow.
    Raised,
    /// A destructive confirm, quiet but in the danger colour (`danger.text`).
    Danger,
}

/// A text button: 40 px, or 32 px small.
#[derive(IntoElement)]
pub struct Pill {
    id: SharedString,
    label: SharedString,
    name: Option<SharedString>,
    icon: Option<&'static str>,
    variant: PillVariant,
    small: bool,
    tight: bool,
    wraps: bool,
    disabled: bool,
    expanded: Option<bool>,
    on_press: Option<Handler>,
}

impl Pill {
    pub fn new(id: impl Into<SharedString>, label: impl Into<SharedString>) -> Self {
        Pill {
            id: id.into(),
            label: label.into(),
            name: None,
            icon: None,
            variant: PillVariant::Grey,
            small: false,
            tight: false,
            wraps: false,
            disabled: false,
            expanded: None,
            on_press: None,
        }
    }

    /// A menu's trigger: whether its menu is open, as `aria-expanded` said (M4 review C-N3).
    pub fn expanded(mut self, open: bool) -> Self {
        self.expanded = Some(open);
        self
    }

    /// Unavailable now (M5 review M2): dimmed, not pressable and not a Tab stop, and said so (", unavailable" in its
    /// name until gpui's accessibility tree has a disabled state). A focused one keeps the focus, so Tab goes on from
    /// where it was.
    pub fn disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }

    pub fn variant(mut self, variant: PillVariant) -> Self {
        self.variant = variant;
        self
    }

    /// Its accessible name, when that says more than the label (M5 review Minor 25): a card's Rename reads as
    /// "Rename Sample Phone".
    pub fn name(mut self, name: impl Into<SharedString>) -> Self {
        self.name = Some(name.into());
        self
    }

    pub fn small(mut self) -> Self {
        self.small = true;
        self
    }

    /// The full height with 16 px sides, as the sidebar's New agent pill has.
    pub fn tight(mut self) -> Self {
        self.tight = true;
        self
    }

    /// A Lucide icon before the label.
    pub fn icon(mut self, name: &'static str) -> Self {
        self.icon = Some(name);
        self
    }

    /// Whether its words may take more lines. Where its row has less room than they need, such a pill narrows to the
    /// room and grows taller, instead of running past it; with room it is the pill it always is.
    pub fn wraps(mut self, wraps: bool) -> Self {
        self.wraps = wraps;
        self
    }

    pub fn on_press(mut self, on_press: impl Fn(&mut Window, &mut App) + 'static) -> Self {
        self.on_press = Some(Rc::new(on_press));
        self
    }
}

impl RenderOnce for Pill {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let focus = focus_handle(&self.id, window, cx).tab_stop(!self.disabled);
        let theme = theme(cx);
        let colors = palette(cx);
        let (fill, hover, text): (Rgba, Rgba, Rgba) = match self.variant {
            PillVariant::Primary => (colors.action.primary, colors.ink.hover, colors.on.primary),
            PillVariant::Grey => (
                colors.surface.sunk,
                colors.state.sunk_hover,
                colors.text.primary,
            ),
            PillVariant::Raised => (
                colors.surface.raised,
                colors.surface.raised,
                colors.text.primary,
            ),
            PillVariant::Danger => (
                colors.surface.sunk,
                colors.state.sunk_hover,
                colors.danger.text,
            ),
        };
        let (height, pad) = if self.small {
            (32.0, theme.space.s16)
        } else if self.tight {
            (theme.size.control_desktop, theme.space.s16)
        } else {
            (theme.size.control_desktop, theme.space.s20)
        };
        let hover = if self.disabled { fill } else { hover };
        let named = self.name.clone().unwrap_or_else(|| self.label.clone());
        let name: SharedString = if self.disabled {
            format!("{named}, unavailable").into()
        } else {
            named
        };
        let pressed_to = theme.motion.distance.press_fill;
        let (scale, down) = press_motion(&self.id, pressed_to, window, cx);
        let theme = crate::ui::style::theme(cx);
        let pill = div()
            .semantic(self.id.clone(), Role::Button)
            .aria_label(name)
            .when_some(self.expanded, |pill, open| pill.aria_expanded(open))
            .semantic_disabled(self.disabled)
            .track_focus(&focus)
            .map(|pill| {
                if self.wraps {
                    // At least its height, so one line is the same pill; more lines keep 8 above and below.
                    pill.min_h(r(height)).min_w_0().py(r(theme.space.s8))
                } else {
                    pill.h(r(height))
                }
            })
            .px(r(pad))
            .gap(r(theme.space.s8))
            .type_style(&theme.typography.desktop.button)
            .text_color(hsla(text))
            .child(
                press_fill(self.id.clone(), fill, hover, scale)
                    .when(self.variant == PillVariant::Raised, |fill| {
                        fill.shadow(shadows(&theme.shadow.light.card))
                    }),
            )
            .when_some(self.icon, |pill, icon| {
                pill.child(
                    svg()
                        .path(format!("icons/i/175/{icon}.svg"))
                        .size(r(18.))
                        .flex_none()
                        .text_color(hsla(text)),
                )
            })
            .map(|pill| {
                if self.wraps {
                    // Text alone never narrows: in a box that may, it wraps to the box.
                    pill.child(div().min_w_0().text_center().child(self.label))
                } else {
                    pill.child(self.label)
                }
            })
            .children(ring_or_reveal(&focus, theme.radius.pill, window, cx));
        if self.disabled {
            return base(pill, self.id).opacity(0.38).cursor_default();
        }
        pressable(press_listeners(base(pill, self.id), down), self.on_press)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum IconVariant {
    /// No fill until hover.
    Plain,
    /// On stone.
    Grey,
    /// Near-black.
    Dark,
    /// On a dark surface, such as a toast.
    OnDark,
    /// Floating over what scrolls under it (the thread's scroll to newest, Kiln on a Mac): the denser glass, so the
    /// icon reads over sharp text. Any other theme has no floating buttons and draws it as `Grey`.
    Float,
}

/// A round 36 px icon button. `label` is its accessible name.
#[derive(IntoElement)]
pub struct IconButton {
    id: SharedString,
    icon: &'static str,
    label: SharedString,
    variant: IconVariant,
    disabled: bool,
    busy: bool,
    expanded: Option<bool>,
    on_press: Option<Handler>,
    icon_scale: f32,
    slot: Option<bool>,
    bold: bool,
    large: bool,
    ghost: bool,
}

/// What an icon button's fill is.
#[derive(Clone, Debug, PartialEq)]
enum Face {
    /// One colour, and the colour the pointer gives it.
    Flat { fill: Rgba, hover: Rgba },
    /// A Liquid recipe: its gradient, border, rims and shadow.
    Recipe(Recipe),
}

/// How an icon button is drawn: its fill, its icon's colour and size, and how far a press springs the fill in.
#[derive(Clone, Debug, PartialEq)]
struct Drawn {
    face: Face,
    icon: Rgba,
    icon_size: f32,
    pressed_to: f32,
}

/// How `variant` is drawn. `liquid` is Kiln's recipes when the window draws Liquid controls (`style::liquid`): the grey
/// button is then glass and the dark one ink, with the recipe's own colour for the icon, at the design's 18 pt, pressed
/// to 97 %. A slot (`chosen` or not) has no fill of its own on its capsule's glass: the wash once when hovered or
/// chosen, twice when `held` (or hovered while chosen), and it never shrinks. Without `liquid` a button is what every
/// other theme draws, whatever else is asked.
fn drawn(
    variant: IconVariant,
    slot: Option<bool>,
    held: bool,
    colors: &Palette,
    theme: &Theme,
    liquid: Option<&LiquidSet>,
) -> Drawn {
    let clear = colors.surface.raised_clear;
    let (fill, hover, icon): (Rgba, Rgba, Rgba) = match variant {
        IconVariant::Plain => (clear, colors.state.hover, colors.icon.base),
        IconVariant::Grey | IconVariant::Float => (
            colors.surface.sunk,
            colors.state.sunk_hover,
            colors.text.primary,
        ),
        IconVariant::Dark => (colors.action.primary, colors.ink.hover, colors.on.primary),
        IconVariant::OnDark => (clear, colors.ink.hover, colors.on.primary),
    };
    let flat = Drawn {
        face: Face::Flat { fill, hover },
        icon,
        icon_size: theme.size.icon,
        pressed_to: theme.motion.distance.press_fill,
    };
    let Some(set) = liquid else {
        return flat;
    };
    if let Some(chosen) = slot {
        let once = colors.state.hover;
        let twice = liquid::wash(once, true);
        let (fill, hover) = match (held, chosen) {
            (true, _) => (twice, twice),
            (false, true) => (once, twice),
            (false, false) => (clear, once),
        };
        return Drawn {
            face: Face::Flat { fill, hover },
            icon: colors.icon.base,
            icon_size: liquid::ICON,
            pressed_to: 1.,
        };
    }
    let recipe = match variant {
        IconVariant::Grey => &set.glass,
        IconVariant::Float => &set.float,
        IconVariant::Dark => &set.ink,
        IconVariant::Plain | IconVariant::OnDark => return flat,
    };
    Drawn {
        face: Face::Recipe(recipe.clone()),
        icon: recipe.content,
        icon_size: liquid::ICON,
        pressed_to: liquid::PRESS_SCALE,
    }
}

/// An icon button's outline.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Frame {
    /// The 36 px round button every theme has.
    Round,
    /// The composer's 40 pt round button.
    Large,
    /// One action in a capsule: 36 x 34 pt.
    Slot,
    /// A 28 pt round button inside a field.
    Ghost,
}

/// The outline an icon button takes. Only a window that draws Liquid controls (`liquid`) has slots, ghosts and large
/// buttons: in any other, whatever is asked, the button is the round one. A ghost or a slot is never large.
fn frame(slot: bool, ghost: bool, large: bool, liquid: bool) -> Frame {
    match (liquid, slot, ghost, large) {
        (false, ..) => Frame::Round,
        (true, true, true, _) => Frame::Ghost,
        (true, true, false, _) => Frame::Slot,
        (true, false, _, true) => Frame::Large,
        (true, false, _, false) => Frame::Round,
    }
}

/// The stroke an icon button's icon is drawn in, as its folder under `icons/i`: the 2 pt one for a `bold` icon in a
/// window that draws Liquid controls, and everywhere else the 1.75 pt one every icon button has always had.
fn stroke(bold: bool, liquid: bool) -> &'static str {
    if bold && liquid { "200" } else { "175" }
}

impl IconButton {
    pub fn new(
        id: impl Into<SharedString>,
        icon: &'static str,
        label: impl Into<SharedString>,
    ) -> Self {
        IconButton {
            id: id.into(),
            icon,
            label: label.into(),
            variant: IconVariant::Plain,
            disabled: false,
            busy: false,
            expanded: None,
            on_press: None,
            icon_scale: 1.,
            slot: None,
            bold: false,
            large: false,
            ghost: false,
        }
    }

    /// The composer's size (Kiln on a Mac, plan 0.7.LG2): 40 pt round with a 20 pt icon, as high as the field it
    /// stands beside. Only a window that draws Liquid controls takes it: anywhere else the button is the 36 px one.
    pub fn large(mut self) -> Self {
        self.large = true;
        self
    }

    /// A small round button inside a Liquid field, as the composer's @ is (Kiln on a Mac, plan 0.7.LG2): 28 pt, clear
    /// on the field's glass until the pointer is on it, as a capsule's slot is, with the focus ring inside its edge.
    /// Only a window that draws Liquid controls has one: anywhere else this changes nothing.
    pub fn ghost(mut self) -> Self {
        self.ghost = true;
        self
    }

    /// The icon in its 2 pt stroke, where Kiln's design asks for it (the filled + and Back, plan 0.7.LG1). Only a
    /// window that draws Liquid controls takes it: anywhere else the icon keeps the stroke it always had.
    pub fn bold(mut self) -> Self {
        self.bold = true;
        self
    }

    /// One action in a Liquid capsule (`liquid::capsule`; Kiln on a Mac, plan 0.7.LG1): 36 x 34 pt, clear on the
    /// capsule's glass until the pointer is on it. `chosen` keeps the wash, as the grey fill says "on" elsewhere (a
    /// menu that is open, a panel that shows). Only a window that draws Liquid controls has capsules: anywhere else
    /// this changes nothing.
    pub fn slot(mut self, chosen: bool) -> Self {
        self.slot = Some(chosen);
        self
    }

    /// The icon scaled about its centre: an icon button may scale whole, as the send button's pop does (motion.html
    /// "Press, hover and lift"); GPUI scales the icon, the fill keeps its size.
    pub fn icon_scale(mut self, scale: f32) -> Self {
        self.icon_scale = scale;
        self
    }

    pub fn variant(mut self, variant: IconVariant) -> Self {
        self.variant = variant;
        self
    }

    /// A menu's trigger: whether its menu is open, as `aria-expanded` said (M4 review C-N3).
    pub fn expanded(mut self, open: bool) -> Self {
        self.expanded = Some(open);
        self
    }

    /// At work (a refresh, a check): the icon is the turning loader (it stands still under reduced motion), the name
    /// says so, and a press does nothing. It keeps the focus, so the key press that started the work keeps its place.
    pub fn busy(mut self, busy: bool) -> Self {
        self.busy = busy;
        self
    }

    /// Unavailable now, as [`Pill::disabled`].
    pub fn disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }

    pub fn on_press(mut self, on_press: impl Fn(&mut Window, &mut App) + 'static) -> Self {
        self.on_press = Some(Rc::new(on_press));
        self
    }
}

impl RenderOnce for IconButton {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let focus = focus_handle(&self.id, window, cx).tab_stop(!self.disabled);
        let held = *press_state(&self.id, window, cx).read(cx);
        let (look, frame, stroke) = {
            let liquid = crate::ui::style::liquid(cx);
            // A ghost is a slot that nothing has chosen, at its own size.
            let slot =
                (if self.ghost { Some(false) } else { self.slot }).filter(|_| liquid.is_some());
            let look = drawn(self.variant, slot, held, palette(cx), theme(cx), liquid);
            let stroke = stroke(self.bold, liquid.is_some());
            let frame = frame(slot.is_some(), self.ghost, self.large, liquid.is_some());
            (look, frame, stroke)
        };
        let in_slot = matches!(frame, Frame::Slot | Frame::Ghost);
        let icon = look.icon;
        let icon_size = if frame == Frame::Large {
            liquid::LARGE_ICON
        } else {
            look.icon_size
        };
        let spinner = self
            .busy
            .then(|| crate::ui::shell::connection::spinner(icon_size, window, cx));
        let theme = theme(cx);
        let size = theme.size.icon_button;
        // An unavailable or busy button doesn't answer the pointer.
        let still = self.disabled || self.busy;
        let has_label = !self.label.is_empty();
        let name: SharedString = if self.disabled {
            format!("{}, unavailable", self.label).into()
        } else if self.busy {
            format!("{}, busy", self.label).into()
        } else {
            self.label
        };
        let glyph = spinner.unwrap_or_else(|| {
            let drawn_as = format!("{}.icon.{stroke}", self.id);
            svg()
                .debug_selector(|| drawn_as)
                .path(format!("icons/i/{stroke}/{}.svg", self.icon))
                .size(r(icon_size))
                .text_color(hsla(icon))
                .with_transformation(Transformation::scale(gpui::size(
                    self.icon_scale,
                    self.icon_scale,
                )))
                .into_any_element()
        });
        let (scale, down) = press_motion(&self.id, look.pressed_to, window, cx);
        // Plan 0.7.T1: an icon button says its accessible name on hover. Nothing floats when it has no label, when its
        // menu is already open (the menu names the action), or while it is pressed (the press is the answer then);
        // GPUI draws the tooltip over the window, so it never joins the layout. The view is made here, so the closure
        // GPUI registers only clones it, and has nothing in it that can panic (it is a builder, not a handler).
        let tooltip = (has_label && self.expanded != Some(true) && !*down.read(cx))
            .then(|| cx.new(|_| super::tooltip::Tooltip::new(name.clone())));
        let tooltip = tooltip.map(|view| {
            move |_window: &mut Window, _cx: &mut App| -> AnyView { view.clone().into() }
        });
        let theme = crate::ui::style::theme(cx);
        let fill = match &look.face {
            Face::Flat { fill, hover } => {
                let hover = if still { *fill } else { *hover };
                press_fill(self.id.clone(), *fill, hover, scale)
            }
            Face::Recipe(recipe) => liquid_fill(self.id.clone(), recipe, held, still, scale),
        };
        let ring = if in_slot {
            liquid::ring_or_reveal_inside(&focus, window, cx)
        } else {
            ring_or_reveal(&focus, theme.radius.pill, window, cx)
        };
        let button = div()
            .semantic(self.id.clone(), Role::Button)
            .aria_label(name)
            .when_some(self.expanded, |button, open| button.aria_expanded(open))
            .semantic_disabled(self.disabled)
            .track_focus(&focus)
            .map(|button| match frame {
                Frame::Round => button.size(r(size)),
                Frame::Large => button.size(r(liquid::LARGE)),
                Frame::Slot => button.w(r(liquid::SLOT.0)).h(r(liquid::SLOT.1)),
                Frame::Ghost => button.size(r(liquid::GHOST)),
            })
            .flex_none()
            .when_some(tooltip, |button, tooltip| button.tooltip(tooltip))
            .child(fill)
            .child(glyph)
            .children(ring);
        if self.disabled {
            return base(button, self.id).opacity(0.38).cursor_default();
        }
        if self.busy {
            return base(button, self.id).cursor_default();
        }
        pressable(press_listeners(base(button, self.id), down), self.on_press)
    }
}

/// The round, centred frame both buttons share, its press group named after the button.
fn base(element: Semantic<Stateful<Div>>, id: SharedString) -> Semantic<Stateful<Div>> {
    element
        .group(id)
        .relative()
        .flex()
        .items_center()
        .justify_center()
        .rounded_full()
        .cursor_pointer()
}

/// The fill behind the label: it takes the hover colour, and is drawn at `scale` of the button (the press).
fn press_fill(group: SharedString, fill: Rgba, hover: Rgba, scale: f32) -> Stateful<Div> {
    let inset = relative(((1. - scale) / 2.).max(0.));
    div()
        .id("press-fill")
        .debug_selector(|| format!("{group}.fill"))
        .absolute()
        .top(inset)
        .bottom(inset)
        .left(inset)
        .right(inset)
        .rounded_full()
        .bg(hsla(fill))
        .group_hover(group, |style| style.bg(hsla(hover)))
}

/// A Liquid button's fill (Kiln on a Mac): `recipe` at rest, its hover stops under the pointer, and while `held` its
/// pressed stops and compressed shadow. Like [`press_fill`] it is drawn at `scale` of the button. A `still` button
/// (unavailable or busy) doesn't answer the pointer.
fn liquid_fill(
    group: SharedString,
    recipe: &Recipe,
    held: bool,
    still: bool,
    scale: f32,
) -> Stateful<Div> {
    let inset = relative(((1. - scale) / 2.).max(0.));
    let look = if held { Look::Pressed } else { Look::Rest };
    let hover = liquid::gradient(recipe.hover);
    div()
        .id("press-fill")
        .debug_selector(|| format!("{group}.fill"))
        .absolute()
        .top(inset)
        .bottom(inset)
        .left(inset)
        .right(inset)
        .rounded_full()
        .liquid(recipe, look)
        .when(!held && !still, |fill| {
            fill.group_hover(group, move |style| style.bg(hover))
        })
}

/// Whether the pointer holds the button down, kept across frames under the button's id.
fn press_state(id: &SharedString, window: &mut Window, cx: &mut App) -> Entity<bool> {
    window.use_keyed_state(SharedString::from(format!("{id}.down")), cx, |_, _| false)
}

/// The press (motion.html "Press, hover and lift"): the pointer pressing springs the fill in to `pressed` of its size
/// (the theme's press-fill size; a Liquid button's 97 %), letting go springs it back with the snappy settle, and the
/// words never move. A key's press (Enter, Space) shows none; reduced motion lands it at once. The fill's scale now,
/// and the pressed state the button's listeners set.
fn press_motion(
    id: &SharedString,
    pressed: f32,
    window: &mut Window,
    cx: &mut App,
) -> (f32, Entity<bool>) {
    let down = press_state(id, window, cx);
    let snappy = theme(cx).motion.spring.snappy.clone();
    let target = if *down.read(cx) { pressed } else { 1. };
    let scale = crate::motion::keyed::spring(
        &format!("{id}.press"),
        target,
        &snappy,
        // A 40 px button: a unit of scale is 40 px of fill.
        40.,
        crate::motion::reduced::is_on(cx),
        window,
        cx,
    );
    (scale, down)
}

/// The pointer down on the button presses its fill; up, here or anywhere, lets go.
fn press_listeners(
    element: Semantic<Stateful<Div>>,
    down: Entity<bool>,
) -> Semantic<Stateful<Div>> {
    let set = |down: &Entity<bool>, pressed: bool, window: &mut Window, cx: &mut App| {
        down.update(cx, |down, _| *down = pressed);
        window.refresh();
    };
    let (press, release, outside) = (down.clone(), down.clone(), down);
    element
        .on_mouse_down(MouseButton::Left, move |_, window, cx| {
            guarded("press a button's fill", || set(&press, true, window, cx));
        })
        .on_mouse_up(MouseButton::Left, move |_, window, cx| {
            guarded("let go of a button", || set(&release, false, window, cx));
        })
        .on_mouse_up_out(MouseButton::Left, move |_, window, cx| {
            guarded("let go of a button outside it", || {
                set(&outside, false, window, cx)
            });
        })
}

/// A click presses the button, and so do Enter and Space while it has the focus: they are the keymap's `Press`
/// binding in the `Button` context, which beats an enclosing dialog's own Enter (review F1) and ignores Shift+Enter
/// and the like (F5). Each runs through the guard.
pub(crate) fn pressable(
    element: Semantic<Stateful<Div>>,
    on_press: Option<Handler>,
) -> Semantic<Stateful<Div>> {
    let Some(on_press) = on_press else {
        return element;
    };
    let on_key = on_press.clone();
    // On a Mac an accessibility press (VoiceOver, AXPress) runs the handler itself (#74). GPUI's `on_click` registers
    // no accessibility action: a press falls back to a pretend mouse click at the button's centre, which hit-testing
    // can lose. Windows keeps that fallback unchanged.
    #[cfg(target_os = "macos")]
    let element = {
        let on_a11y = on_press.clone();
        element.on_a11y_action(gpui::AccessibleAction::Click, move |_, window, cx| {
            guarded("press a button by accessibility", || on_a11y(window, cx));
        })
    };
    element
        .key_context(keymap::BUTTON)
        .on_click(move |_, window, cx| {
            guarded("press a button", || on_press(window, cx));
        })
        .on_action(move |_: &Press, window, cx| {
            guarded("press a button by key", || on_key(window, cx));
        })
}

#[cfg(test)]
mod tests {
    use std::cell::Cell;
    use std::rc::Rc;

    use gpui::{IntoElement as _, ParentElement as _, Rgba, div};

    use super::{Drawn, Face, IconButton, IconVariant, Pill, drawn};
    use crate::theme::{Palette, Theme};
    use crate::ui::primitives::liquid;
    use crate::ui::testing::{click, draw, node, text};

    const VARIANTS: [IconVariant; 5] = [
        IconVariant::Plain,
        IconVariant::Grey,
        IconVariant::Dark,
        IconVariant::OnDark,
        IconVariant::Float,
    ];

    /// An icon button's fill, hover fill and icon colour as 0.7.1 drew them: origin/main's `IconButton::render`,
    /// written out. (The floating button is new in 0.7.2 and only Kiln has one: elsewhere it is the grey button.)
    fn as_0_7_1(variant: IconVariant, colors: &Palette) -> (Rgba, Rgba, Rgba) {
        let clear = colors.surface.raised_clear;
        match variant {
            IconVariant::Plain => (clear, colors.state.hover, colors.icon.base),
            IconVariant::Grey | IconVariant::Float => (
                colors.surface.sunk,
                colors.state.sunk_hover,
                colors.text.primary,
            ),
            IconVariant::Dark => (colors.action.primary, colors.ink.hover, colors.on.primary),
            IconVariant::OnDark => (clear, colors.ink.hover, colors.on.primary),
        }
    }

    /// Plan 0.7.LG1, "Aegis and Windows unchanged": a window that doesn't draw Liquid controls gets 0.7.1's icon
    /// buttons, whatever is asked of them (a slot, a press, any theme's colours): a flat fill, a 20 px icon, pressed to
    /// 94 %.
    #[test]
    fn without_liquid_an_icon_button_is_drawn_as_0_7_1_drew_it() {
        for theme in [Theme::aegis().unwrap(), Theme::kiln().unwrap()] {
            for colors in [&theme.color.light, &theme.color.dark] {
                for variant in VARIANTS {
                    let (fill, hover, icon) = as_0_7_1(variant, colors);
                    let expected = Drawn {
                        face: Face::Flat { fill, hover },
                        icon,
                        icon_size: 20.,
                        pressed_to: 0.94,
                    };
                    for slot in [None, Some(false), Some(true)] {
                        for held in [false, true] {
                            assert_eq!(
                                drawn(variant, slot, held, colors, &theme, None),
                                expected,
                                "{variant:?}, slot {slot:?}, held {held}"
                            );
                        }
                    }
                }
            }
        }
    }

    /// Plan 0.7.LG1: in Kiln the grey button is glass, the dark one ink and the floating one the denser glass, each
    /// with its recipe's own colour for an 18 pt icon, pressed to 97 %. The plain button and a toast's stay flat.
    #[test]
    fn kilns_grey_button_is_glass_its_dark_one_ink_and_its_floating_one_denser_glass() {
        let kiln = Theme::kiln().unwrap();
        for (colors, set) in [
            (&kiln.color.light, &kiln.liquid.light),
            (&kiln.color.dark, &kiln.liquid.dark),
        ] {
            for (variant, recipe, icon) in [
                (IconVariant::Grey, &set.glass, colors.icon.base),
                (IconVariant::Dark, &set.ink, colors.on.primary),
                (IconVariant::Float, &set.float, colors.icon.base),
            ] {
                for held in [false, true] {
                    assert_eq!(
                        drawn(variant, None, held, colors, &kiln, Some(set)),
                        Drawn {
                            face: Face::Recipe(recipe.clone()),
                            icon,
                            icon_size: 18.,
                            pressed_to: 0.97,
                        },
                        "{variant:?}, held {held}"
                    );
                }
            }
            for variant in [IconVariant::Plain, IconVariant::OnDark] {
                assert_eq!(
                    drawn(variant, None, false, colors, &kiln, Some(set)),
                    drawn(variant, None, false, colors, &kiln, None),
                    "{variant:?} has no recipe"
                );
            }
        }
    }

    /// Plan 0.7.LG1: a capsule's slot is clear on the capsule's glass; the pointer gives it the theme's hover wash,
    /// the chosen one keeps it, and a press (or the pointer on the chosen one) lays it on twice. Its icon is the
    /// theme's icon colour at 18 pt, whatever kind of button it would be alone, and it doesn't shrink when pressed.
    #[test]
    fn a_slot_takes_the_hover_wash_once_when_chosen_and_twice_when_pressed() {
        let kiln = Theme::kiln().unwrap();
        for (colors, set) in [
            (&kiln.color.light, &kiln.liquid.light),
            (&kiln.color.dark, &kiln.liquid.dark),
        ] {
            let clear = colors.surface.raised_clear;
            let once = colors.state.hover;
            let twice = liquid::wash(once, true);
            for variant in VARIANTS {
                for (chosen, held, fill, hover) in [
                    (false, false, clear, once),
                    (true, false, once, twice),
                    (false, true, twice, twice),
                    (true, true, twice, twice),
                ] {
                    assert_eq!(
                        drawn(variant, Some(chosen), held, colors, &kiln, Some(set)),
                        Drawn {
                            face: Face::Flat { fill, hover },
                            icon: colors.icon.base,
                            icon_size: 18.,
                            pressed_to: 1.,
                        },
                        "{variant:?}, chosen {chosen}, held {held}"
                    );
                }
            }
        }
    }

    /// Kiln's design draws its ink +, its Back chevron and its Send in a 2 pt stroke. Only a window with Liquid
    /// controls takes it: everywhere else a bold icon is the 1.75 pt one origin/main's `IconButton::render` names
    /// (`icons/i/175/<icon>.svg`). The 2 pt files the app asks for are bundled.
    #[test]
    fn a_bold_icon_is_2_pt_on_liquid_controls_only() {
        use super::stroke;
        assert_eq!(stroke(true, true), "200");
        for (bold, liquid) in [(true, false), (false, true), (false, false)] {
            assert_eq!(stroke(bold, liquid), "175", "bold {bold}, liquid {liquid}");
        }
        for icon in ["plus", "chevron-left", "arrow-up"] {
            for weight in ["175", "200"] {
                let path = format!("icons/i/{weight}/{icon}.svg");
                assert!(crate::assets::icon(&path).is_some(), "{path}");
            }
        }
    }

    /// Plan 0.7.LG2: the composer's round buttons are large and its @ a ghost, in a window that draws Liquid controls
    /// only. Everywhere else, whatever is asked, a button has the one outline 0.7.1 gave it (origin/main's
    /// `IconButton::render`: `.size(r(theme.size.icon_button))`).
    #[test]
    fn large_ghost_and_slot_are_outlines_of_liquid_controls_only() {
        use super::{Frame, frame};
        for slot in [false, true] {
            for ghost in [false, true] {
                for large in [false, true] {
                    assert_eq!(frame(slot, ghost, large, false), Frame::Round);
                }
            }
        }
        assert_eq!(frame(false, false, false, true), Frame::Round);
        assert_eq!(frame(false, false, true, true), Frame::Large);
        assert_eq!(frame(true, false, false, true), Frame::Slot);
        assert_eq!(frame(true, true, false, true), Frame::Ghost);
        // Neither a slot nor a ghost grows when asked to be large.
        assert_eq!(frame(true, false, true, true), Frame::Slot);
        assert_eq!(frame(true, true, true, true), Frame::Ghost);
        assert_eq!(
            (liquid::LARGE, liquid::LARGE_ICON, liquid::GHOST),
            (40., 20., 28.)
        );
    }

    /// A large glass button, a large ink one and a ghost; a press of the ghost is counted.
    fn large_and_ghost(
        cx: &mut gpui::TestAppContext,
        pressed: Rc<Cell<u32>>,
    ) -> &mut gpui::VisualTestContext {
        use gpui::Styled as _;
        crate::ui::primitives::keyboard_window(cx, move |_, _| {
            let pressed = pressed.clone();
            div()
                .flex()
                .child(
                    IconButton::new("test.large", "plus", "Attach files")
                        .variant(IconVariant::Grey)
                        .large(),
                )
                .child(
                    IconButton::new("test.ink", "mic", "Start dictation")
                        .variant(IconVariant::Dark)
                        .large(),
                )
                .child(
                    IconButton::new("test.ghost", "at-sign", "Mention an agent")
                        .variant(IconVariant::Grey)
                        .ghost()
                        .on_press(move |_, _| pressed.set(pressed.get() + 1)),
                )
                .into_any_element()
        })
    }

    /// The size on screen of `id`, and of its icon in the 1.75 pt stroke.
    fn button_and_icon(
        cx: &mut gpui::VisualTestContext,
        id: &'static str,
        icon: &'static str,
    ) -> ((f32, f32), Option<(f32, f32)>) {
        let size = cx.debug_bounds(id).expect("the button").size;
        (
            (f32::from(size.width), f32::from(size.height)),
            icon_drawn(cx, icon),
        )
    }

    /// Plan 0.7.LG2 (design/macos/liquid: `.lq.round.lg`, `.lq.field .ghost`): in Kiln on a Mac a large button is 40 pt
    /// round with a 20 pt icon, and a ghost 28 pt round with an 18 pt icon. A ghost is a button like any other: Tab
    /// reaches it, Enter and a click press it, and it says its name.
    #[cfg(target_os = "macos")]
    #[gpui::test]
    fn kilns_large_buttons_are_40_pt_and_a_ghost_is_28_pt(cx: &mut gpui::TestAppContext) {
        use desktop_host::device_settings::Theme as Mode;
        let pressed = Rc::new(Cell::new(0));
        let cx = large_and_ghost(cx, pressed.clone());
        liquid::show_kiln(cx, Mode::Light);
        for (id, icon) in [
            ("test.large", "test.large.icon.175"),
            ("test.ink", "test.ink.icon.175"),
        ] {
            assert_eq!(
                button_and_icon(cx, id, icon),
                ((40., 40.), Some((20., 20.))),
                "{id}"
            );
        }
        assert_eq!(
            button_and_icon(cx, "test.ghost", "test.ghost.icon.175"),
            ((28., 28.), Some((18., 18.)))
        );
        let ghost = node("test.ghost").expect("the ghost");
        assert_eq!(
            (ghost.role.as_str(), ghost.text.as_str()),
            ("Button", "Mention an agent")
        );
        for _ in 0..3 {
            cx.simulate_keystrokes("tab");
            draw(cx);
        }
        assert!(node("test.ghost").unwrap().focused, "Tab reaches a ghost");
        cx.simulate_keystrokes("enter");
        assert_eq!(pressed.get(), 1, "Enter presses it");
        click(cx, "test.ghost");
        assert_eq!(pressed.get(), 2, "a click presses it");
    }

    /// "Aegis and Windows unchanged": outside Kiln on a Mac a button asked to be large, or a ghost, is the 36 px round
    /// button with its 20 px icon that origin/main's `IconButton::render` draws for every icon button.
    #[gpui::test]
    fn outside_kiln_on_a_mac_large_and_ghost_buttons_are_the_36_px_ones(
        cx: &mut gpui::TestAppContext,
    ) {
        use crate::ui::shell::Chrome;
        use crate::ui::style::{Appearance, LessTransparency, show_appearance};
        use desktop_host::device_settings::{Theme as Mode, ThemeSkin};
        for (chrome, skin) in [
            (Chrome::Mac, ThemeSkin::Aegis),
            (Chrome::Windows, ThemeSkin::Aegis),
            (Chrome::Windows, ThemeSkin::Kiln),
        ] {
            let cx = large_and_ghost(cx, Rc::default());
            cx.update(|_, cx| {
                cx.set_global(chrome);
                cx.set_global(LessTransparency(false));
                show_appearance(
                    Appearance {
                        skin,
                        mode: Mode::Light,
                        ..Appearance::default()
                    },
                    cx,
                );
            });
            draw(cx);
            for (id, icon) in [
                ("test.large", "test.large.icon.175"),
                ("test.ink", "test.ink.icon.175"),
                ("test.ghost", "test.ghost.icon.175"),
            ] {
                assert_eq!(
                    button_and_icon(cx, id, icon),
                    ((36., 36.), Some((20., 20.))),
                    "{chrome:?} {skin:?} {id}"
                );
            }
        }
    }

    /// How far a held press springs `id`'s fill (`fill`) in, as a share of its size at rest. The window is drawn at
    /// ten times its size first (a rem of 160 px): GPUI lays out on whole pixels, and at 36 px a fill pressed to 97 %
    /// and one pressed to 94 % both come out 34 px wide.
    fn pressed_share(
        cx: &mut gpui::VisualTestContext,
        id: &'static str,
        fill: &'static str,
    ) -> f32 {
        use crate::ui::testing::next_frame;
        use gpui::{Modifiers, MouseButton, px};
        let rem = cx.update(|window, cx| {
            let kit = gpui_kit::component::Theme::global_mut(cx);
            let rem = kit.font_size;
            kit.font_size = px(160.);
            window.activate_window();
            rem
        });
        draw(cx);
        let button = cx.debug_bounds(id).expect("the button");
        assert_eq!(f32::from(button.size.width), 360., "ten times 36 pt");
        let full = cx.debug_bounds(fill).expect("its fill").size.width;
        cx.simulate_mouse_down(button.center(), MouseButton::Left, Modifiers::none());
        draw(cx);
        let mut frames = 0;
        while next_frame(cx) {
            frames += 1;
            assert!(frames < 60, "it lands");
        }
        let pressed = cx.debug_bounds(fill).expect("its fill").size.width;
        cx.simulate_mouse_up(button.center(), MouseButton::Left, Modifiers::none());
        draw(cx);
        while next_frame(cx) {}
        assert_eq!(
            cx.debug_bounds(fill).expect("its fill").size.width,
            full,
            "letting go springs it back"
        );
        cx.update(|_, cx| gpui_kit::component::Theme::global_mut(cx).font_size = rem);
        draw(cx);
        pressed / full
    }

    const GREY_AND_DARK: [(&str, &str); 2] = [
        ("test.grey", "test.grey.fill"),
        ("test.dark", "test.dark.fill"),
    ];

    fn grey_and_dark(cx: &mut gpui::TestAppContext) -> &mut gpui::VisualTestContext {
        use gpui::Styled as _;
        crate::ui::primitives::keyboard_window(cx, |_, _| {
            div()
                .flex()
                .child(
                    IconButton::new("test.grey", "plus", "Attach files")
                        .variant(IconVariant::Grey)
                        .on_press(|_, _| {}),
                )
                .child(
                    IconButton::new("test.dark", "arrow-up", "Send")
                        .variant(IconVariant::Dark)
                        .on_press(|_, _| {}),
                )
                .into_any_element()
        })
    }

    /// Plan 0.7.LG1: Kiln's glass and ink buttons press to 97 % (the design's `scale(.97)`), and stay 36 pt round.
    #[cfg(target_os = "macos")]
    #[gpui::test]
    fn kilns_glass_and_ink_buttons_press_to_97_percent(cx: &mut gpui::TestAppContext) {
        use desktop_host::device_settings::Theme as Mode;
        for mode in [Mode::Light, Mode::Dark] {
            let cx = grey_and_dark(cx);
            liquid::show_kiln(cx, mode);
            for (id, _) in GREY_AND_DARK {
                let size = cx.debug_bounds(id).expect("the button").size;
                assert_eq!((f32::from(size.width), f32::from(size.height)), (36., 36.));
            }
            for (id, fill) in GREY_AND_DARK {
                let share = pressed_share(cx, id, fill);
                assert!((share - 0.97).abs() < 0.004, "{id} in {mode:?}: {share}");
            }
        }
    }

    /// "Aegis and Windows unchanged": the same buttons press to 0.7.1's 94 % in Aegis on a Mac, and under Windows'
    /// chrome whatever theme is chosen.
    #[gpui::test]
    fn icon_buttons_press_to_94_percent_outside_kiln_on_a_mac(cx: &mut gpui::TestAppContext) {
        use crate::ui::shell::Chrome;
        use crate::ui::style::{Appearance, LessTransparency, show_appearance};
        use desktop_host::device_settings::{Theme as Mode, ThemeSkin};
        for (chrome, skin) in [
            (Chrome::Mac, ThemeSkin::Aegis),
            (Chrome::Windows, ThemeSkin::Aegis),
            (Chrome::Windows, ThemeSkin::Kiln),
        ] {
            let cx = grey_and_dark(cx);
            cx.update(|_, cx| {
                cx.set_global(chrome);
                cx.set_global(LessTransparency(false));
                show_appearance(
                    Appearance {
                        skin,
                        mode: Mode::Light,
                        ..Appearance::default()
                    },
                    cx,
                );
            });
            draw(cx);
            for (id, fill) in GREY_AND_DARK {
                let share = pressed_share(cx, id, fill);
                assert!(
                    (share - 0.94).abs() < 0.004,
                    "{id}, {chrome:?} {skin:?}: {share}"
                );
            }
        }
    }

    /// A capsule of two slots, the second the chosen one; a press of the first is counted.
    fn capsule_of_two(
        cx: &mut gpui::TestAppContext,
        pressed: Rc<Cell<u32>>,
    ) -> &mut gpui::VisualTestContext {
        use gpui::{InteractiveElement as _, Styled as _};
        crate::ui::primitives::keyboard_window(cx, move |_, cx| {
            let pressed = pressed.clone();
            let slots = [
                IconButton::new("test.pause", "pause", "Pause Scout")
                    .slot(false)
                    .on_press(move |_, _| pressed.set(pressed.get() + 1)),
                IconButton::new("test.more", "ellipsis", "More").slot(true),
            ];
            let row = match crate::ui::style::liquid(cx).map(|set| set.glass.clone()) {
                Some(glass) => liquid::capsule(&glass)
                    .debug_selector(|| "test.capsule".to_owned())
                    .children(slots),
                None => div().flex().children(slots),
            };
            div().flex().child(row).into_any_element()
        })
    }

    /// Plan 0.7.LG1: a capsule is 36 pt high and exactly as wide as its slots and its 1 pt border; each slot is 36 x
    /// 34 pt inside the border, side by side. A slot is a button like any other: Tab reaches it, Enter and a click
    /// press it, and it says its name.
    #[cfg(target_os = "macos")]
    #[gpui::test]
    fn a_capsules_slots_are_36_by_34_and_press_like_buttons(cx: &mut gpui::TestAppContext) {
        use desktop_host::device_settings::Theme as Mode;
        let pressed = Rc::new(Cell::new(0));
        let cx = capsule_of_two(cx, pressed.clone());
        liquid::show_kiln(cx, Mode::Light);
        let capsule = cx.debug_bounds("test.capsule").expect("the capsule");
        let (x, y) = (f32::from(capsule.origin.x), f32::from(capsule.origin.y));
        assert_eq!(f32::from(capsule.size.height), 36.);
        assert_eq!(f32::from(capsule.size.width), 2. * 36. + 2.);
        for (at, id, name) in [(0., "test.pause", "Pause Scout"), (1., "test.more", "More")] {
            let slot = node(id).expect("a slot");
            let bounds = slot.bounds;
            assert_eq!(
                (bounds.x, bounds.y, bounds.width, bounds.height),
                (x + 1. + 36. * at, y + 1., 36., 34.),
                "{id}"
            );
            assert_eq!((slot.role.as_str(), slot.text.as_str()), ("Button", name));
        }
        cx.simulate_keystrokes("tab");
        draw(cx);
        assert!(node("test.pause").unwrap().focused, "Tab reaches a slot");
        cx.simulate_keystrokes("enter");
        assert_eq!(pressed.get(), 1, "Enter presses it");
        click(cx, "test.pause");
        assert_eq!(pressed.get(), 2, "a click presses it");
    }

    /// A slot is Kiln's: under any other theme, and under Windows' chrome, asking for one changes nothing, so the
    /// button is 0.7.1's 36 px round one.
    #[gpui::test]
    fn a_slot_outside_kiln_is_the_round_button_it_always_was(cx: &mut gpui::TestAppContext) {
        for chrome in [
            crate::ui::shell::Chrome::Windows,
            crate::ui::shell::Chrome::Mac,
        ] {
            cx.update(|cx| cx.set_global(chrome));
            let cx = capsule_of_two(cx, Rc::default());
            draw(cx);
            assert!(cx.debug_bounds("test.capsule").is_none(), "{chrome:?}");
            for id in ["test.pause", "test.more"] {
                let bounds = node(id).expect("the button").bounds;
                assert_eq!((bounds.width, bounds.height), (36., 36.), "{chrome:?} {id}");
            }
        }
    }

    /// Hovers the middle of `id` and lets GPUI's tooltip delay (500 ms) pass, so the tooltip, if it has one, shows.
    fn hover_until_tooltip(cx: &mut gpui::VisualTestContext, id: &'static str) {
        use gpui::Modifiers;
        use std::time::Duration;
        let bounds = cx
            .debug_bounds(id)
            .unwrap_or_else(|| panic!("{id} is not on screen"));
        cx.simulate_mouse_move(bounds.center(), None, Modifiers::none());
        draw(cx);
        cx.executor().advance_clock(Duration::from_millis(600));
        draw(cx);
        draw(cx);
    }

    /// motion.html "Press, hover and lift": the pointer pressing springs the fill in to 94%, letting go springs it back;
    /// the words stay put. Enter presses with no motion.
    #[gpui::test]
    fn a_press_springs_the_fill_in_and_back(cx: &mut gpui::TestAppContext) {
        use crate::ui::testing::next_frame;
        use gpui::{Modifiers, MouseButton};
        let cx = crate::ui::primitives::keyboard_window(cx, |_, _| {
            div()
                .child(Pill::new("test.press", "Approve").on_press(|_, _| {}))
                .into_any_element()
        });
        cx.update(|window, _| window.activate_window());
        draw(cx);
        let button = cx.debug_bounds("test.press").expect("the pill");
        let full = cx
            .debug_bounds("test.press.fill")
            .expect("its fill")
            .size
            .width;
        cx.simulate_mouse_down(button.center(), MouseButton::Left, Modifiers::none());
        draw(cx);
        let mut frames = 0;
        while next_frame(cx) {
            frames += 1;
            assert!(frames < 60, "it lands");
        }
        assert!(frames > 2, "pressed over several frames: {frames}");
        let pressed = cx
            .debug_bounds("test.press.fill")
            .expect("its fill")
            .size
            .width;
        assert!(
            (pressed / full - 0.94).abs() < 0.01,
            "pressed to 94%: {pressed:?} of {full:?}"
        );
        cx.simulate_mouse_up(button.center(), MouseButton::Left, Modifiers::none());
        draw(cx);
        assert!(next_frame(cx), "letting go springs it back");
        while next_frame(cx) {}
        let back = cx
            .debug_bounds("test.press.fill")
            .expect("its fill")
            .size
            .width;
        assert_eq!(back, full);
        cx.simulate_keystrokes("tab");
        cx.simulate_keystrokes("enter");
        draw(cx);
        assert!(!next_frame(cx), "a key's press shows no motion");
    }

    /// 0.7.1 follow-up: a pill whose words may wrap is the same pill where it has room. Where its row is narrower than
    /// its words it is as wide as the row and taller, and a plain pill runs past its row as it always has.
    #[gpui::test]
    fn a_pill_that_wraps_narrows_to_its_row_and_grows_taller(cx: &mut gpui::TestAppContext) {
        use gpui::Styled as _;
        let cx = crate::ui::primitives::test_window(cx, |_, _| {
            let row = |id: &'static str, width: f32, wraps: bool| {
                div()
                    .flex()
                    .w(gpui::px(width))
                    .child(Pill::new(id, "Pair & Connect").wraps(wraps))
            };
            div()
                .child(row("test.plain", 400., false))
                .child(row("test.roomy", 400., true))
                .child(row("test.tight", 120., true))
                .child(row("test.stiff", 120., false))
                .into_any_element()
        });
        draw(cx);
        let size = |id: &str| {
            let bounds = node(id).unwrap().bounds;
            (bounds.width, bounds.height)
        };
        let plain = size("test.plain");
        assert!(plain.0 > 120., "wider than the narrow rows: {plain:?}");
        assert_eq!(plain.1, 40.);
        assert_eq!(size("test.roomy"), plain, "with room, the same pill");
        let tight = size("test.tight");
        assert_eq!(tight.0, 120., "as wide as its row");
        assert_eq!(tight.1, 56., "two lines of 20, with 8 above and below");
        assert_eq!(size("test.stiff"), plain, "a plain pill keeps its width");
    }

    /// M5 review M2: an unavailable pill is no Tab stop, says so, and does nothing when pressed.
    #[gpui::test]
    fn an_unavailable_pill_is_skipped_by_tab_and_says_so(cx: &mut gpui::TestAppContext) {
        let pressed = Rc::new(Cell::new(0));
        let counted = pressed.clone();
        let cx = crate::ui::primitives::keyboard_window(cx, move |_, _| {
            let (off, on) = (counted.clone(), counted.clone());
            div()
                .child(
                    Pill::new("test.off", "Save")
                        .disabled(true)
                        .on_press(move |_, _| off.set(off.get() + 1)),
                )
                .child(Pill::new("test.on", "Cancel").on_press(move |_, _| on.set(on.get() + 10)))
                .into_any_element()
        });
        draw(cx);
        let off = node("test.off").unwrap();
        assert!(!off.enabled, "the snapshot reads it unavailable");
        assert_eq!(off.text, "Save, unavailable");
        assert!(node("test.on").unwrap().enabled);
        for _ in 0..2 {
            cx.simulate_keystrokes("tab");
            draw(cx);
            assert!(
                node("test.on").unwrap().focused,
                "Tab goes to the available pill only"
            );
            assert!(!node("test.off").unwrap().focused);
        }
        click(cx, "test.off");
        assert_eq!(pressed.get(), 0, "pressing it does nothing");
    }

    /// Screens' request: a busy icon button says so, keeps its Tab stop and ignores presses.
    #[gpui::test]
    fn a_busy_icon_button_says_so_and_ignores_presses(cx: &mut gpui::TestAppContext) {
        let pressed = Rc::new(Cell::new(0));
        let counted = pressed.clone();
        let cx = crate::ui::primitives::keyboard_window(cx, move |_, _| {
            let counted = counted.clone();
            div()
                .child(
                    super::IconButton::new("test.refresh", "rotate-cw", "Refresh")
                        .busy(true)
                        .on_press(move |_, _| counted.set(counted.get() + 1)),
                )
                .into_any_element()
        });
        draw(cx);
        assert_eq!(node("test.refresh").unwrap().text, "Refresh, busy");
        cx.simulate_keystrokes("tab");
        draw(cx);
        assert!(node("test.refresh").unwrap().focused, "still a Tab stop");
        cx.simulate_keystrokes("enter");
        click(cx, "test.refresh");
        assert_eq!(pressed.get(), 0, "neither Enter nor a click presses it");
    }

    /// Plan 0.7.T1: an icon button says its accessible label on hover, in a floating tooltip, so every icon-only button
    /// across the app names its action.
    #[gpui::test]
    fn an_icon_button_shows_its_label_on_hover(cx: &mut gpui::TestAppContext) {
        let cx = crate::ui::primitives::keyboard_window(cx, |_, _| {
            div()
                .child(super::IconButton::new(
                    "test.attach",
                    "plus",
                    "Attach files",
                ))
                .into_any_element()
        });
        draw(cx);
        assert!(
            node("tooltip").is_none(),
            "no tooltip before the pointer rests on it"
        );
        hover_until_tooltip(cx, "test.attach");
        assert_eq!(text("tooltip"), "Attach files");
    }

    /// Plan 0.7.T1: the tooltip floats over the page, so the button keeps the exact bounds it has without one, on both
    /// platforms (Windows stays byte-identical to 0.7.0).
    #[gpui::test]
    fn an_icon_buttons_bounds_do_not_change_with_its_tooltip(cx: &mut gpui::TestAppContext) {
        for chrome in [
            crate::ui::shell::Chrome::Windows,
            crate::ui::shell::Chrome::Mac,
        ] {
            tooltip_leaves_the_button_alone(cx, chrome);
        }
    }

    fn tooltip_leaves_the_button_alone(
        cx: &mut gpui::TestAppContext,
        chrome: crate::ui::shell::Chrome,
    ) {
        cx.update(|cx| cx.set_global(chrome));
        let cx = crate::ui::primitives::keyboard_window(cx, |_, _| {
            div()
                .child(super::IconButton::new("test.hide", "plus", "Hide panel"))
                .into_any_element()
        });
        draw(cx);
        let before = cx.debug_bounds("test.hide").expect("the button");
        hover_until_tooltip(cx, "test.hide");
        assert_eq!(text("tooltip"), "Hide panel");
        let after = cx.debug_bounds("test.hide").expect("the button");
        assert_eq!(
            before, after,
            "{chrome:?}: the tooltip floats, the button stays"
        );
    }

    /// Plan 0.7.T1: a button with no label has nothing to say, so it gets no tooltip, whether it is available or not
    /// (an unavailable one's name is ", unavailable", which is not a name to float).
    #[gpui::test]
    fn an_icon_button_with_no_label_shows_no_tooltip(cx: &mut gpui::TestAppContext) {
        let cx = crate::ui::primitives::keyboard_window(cx, |_, _| {
            div()
                .child(super::IconButton::new("test.quiet", "plus", ""))
                .child(super::IconButton::new("test.quiet.off", "plus", "").disabled(true))
                .into_any_element()
        });
        draw(cx);
        for id in ["test.quiet", "test.quiet.off"] {
            hover_until_tooltip(cx, id);
            assert!(node("tooltip").is_none(), "{id}: no label, no tooltip");
        }
    }

    /// Plan 0.7.T1: an open menu already says what the trigger does, so its tooltip stays away.
    #[gpui::test]
    fn an_icon_button_with_its_menu_open_shows_no_tooltip(cx: &mut gpui::TestAppContext) {
        let cx = crate::ui::primitives::keyboard_window(cx, |_, _| {
            div()
                .child(super::IconButton::new("test.more", "plus", "More").expanded(true))
                .into_any_element()
        });
        draw(cx);
        hover_until_tooltip(cx, "test.more");
        assert!(node("tooltip").is_none(), "the menu is open");
    }

    /// Plan 0.7.T1: a press hides the tooltip (GPUI's own doing), and none comes back while the button is held: GPUI
    /// would show one again when the pointer moves on the button and rests, so the pressed button draws without one.
    #[gpui::test]
    fn a_press_hides_the_tooltip(cx: &mut gpui::TestAppContext) {
        use gpui::{Modifiers, MouseButton, point, px};
        use std::time::Duration;
        let cx = crate::ui::primitives::keyboard_window(cx, |_, _| {
            div()
                .child(super::IconButton::new("test.press", "plus", "Pause Scout"))
                .into_any_element()
        });
        draw(cx);
        hover_until_tooltip(cx, "test.press");
        assert_eq!(text("tooltip"), "Pause Scout");
        let bounds = cx.debug_bounds("test.press").expect("the button");
        cx.simulate_mouse_down(bounds.center(), MouseButton::Left, Modifiers::none());
        draw(cx);
        assert!(node("tooltip").is_none(), "pressed: no tooltip");
        // Still held: the pointer moves a little on the button and rests there longer than the tooltip's delay.
        let held = bounds.center() + point(px(2.), px(0.));
        cx.simulate_mouse_move(held, MouseButton::Left, Modifiers::none());
        draw(cx);
        cx.executor().advance_clock(Duration::from_millis(600));
        draw(cx);
        draw(cx);
        assert!(node("tooltip").is_none(), "held: no tooltip comes back");
    }

    /// Plan 0.7.T1: the sidebar foot's "+" is an icon button on a Mac, and its tooltip says "New agent", through the
    /// whole app as a person sees it.
    #[gpui::test]
    fn the_sidebar_foot_plus_shows_new_agent_on_a_mac(cx: &mut gpui::TestAppContext) {
        use crate::model::testing::FakeRpc;
        use crate::ui::shell::route::Route;
        use crate::ui::testing::{app, state};
        cx.update(|cx| cx.set_global(crate::ui::shell::Chrome::Mac));
        let (cx, _) = app(
            cx,
            Route::Agents,
            state(vec![], vec![], vec![]),
            FakeRpc::new(),
        );
        assert_eq!(node("sidebar.new").expect("New agent").text, "New agent");
        hover_until_tooltip(cx, "sidebar.new");
        assert_eq!(text("tooltip"), "New agent");
    }

    /// An icon's size on screen, by its button's id and the stroke it is drawn in (`<id>.icon.<stroke>`).
    fn icon_drawn(cx: &mut gpui::VisualTestContext, selector: &'static str) -> Option<(f32, f32)> {
        cx.debug_bounds(selector)
            .map(|bounds| (f32::from(bounds.size.width), f32::from(bounds.size.height)))
    }

    /// Plan 0.7.LG1: in Kiln on a Mac the filled + (the sidebar's foot, Agents) and Back are 18 pt icons in the 2 pt
    /// stroke the design draws them in, on their ink and glass. A capsule's slot keeps the 1.75 pt stroke.
    #[cfg(target_os = "macos")]
    #[gpui::test]
    fn kilns_plus_and_back_are_drawn_in_the_2_pt_stroke(cx: &mut gpui::TestAppContext) {
        use crate::model::testing::FakeRpc;
        use crate::ui::shell::route::{Navigate as _, Route};
        use crate::ui::testing::{app, bot, state};
        use protocol::model::BotState;
        cx.update(|cx| cx.set_global(crate::ui::shell::Chrome::Mac));
        let (cx, _) = app(
            cx,
            Route::Agents,
            state(vec![bot("b1", "Forge", BotState::Idle)], vec![], vec![]),
            FakeRpc::new(),
        );
        liquid::show_kiln(cx, desktop_host::device_settings::Theme::Light);
        for plus in ["sidebar.new.icon.200", "agents.new.icon.200"] {
            assert_eq!(icon_drawn(cx, plus), Some((18., 18.)), "{plus}");
        }
        assert_eq!(icon_drawn(cx, "sidebar.new.icon.175"), None);
        cx.update(|_, cx| cx.navigate(Route::BotSettings("b1".into())));
        draw(cx);
        assert_eq!(
            icon_drawn(cx, "bot_settings.back.icon.200"),
            Some((18., 18.))
        );
        cx.update(|_, cx| cx.navigate(Route::Chat("b1".into())));
        draw(cx);
        assert_eq!(
            icon_drawn(cx, "chat.b1.settings.icon.175"),
            Some((18., 18.)),
            "a slot's icon"
        );
        // The narrow window's sidebar of icons has the same + at its foot.
        cx.simulate_resize(gpui::size(gpui::px(500.), gpui::px(900.)));
        draw(cx);
        assert_eq!(
            icon_drawn(cx, "sidebar.new.icon.200"),
            Some((18., 18.)),
            "the narrow sidebar's +"
        );
    }

    /// "Aegis and Windows unchanged": outside Kiln on a Mac every icon button's icon is the 20 px one in the 1.75 px
    /// stroke (origin/main's `IconButton::render`: `icons/i/175/<icon>.svg` at `theme.size.icon`), the buttons Kiln
    /// draws bolder included.
    #[gpui::test]
    fn outside_kiln_on_a_mac_icons_keep_their_stroke_and_size(cx: &mut gpui::TestAppContext) {
        use crate::model::testing::FakeRpc;
        use crate::ui::shell::Chrome;
        use crate::ui::shell::route::Route;
        use crate::ui::style::{Appearance, LessTransparency, show_appearance};
        use crate::ui::testing::{app, bot, state};
        use desktop_host::device_settings::{Theme as Mode, ThemeSkin};
        use protocol::model::BotState;
        for (chrome, skin, drawn, bolder) in [
            (
                Chrome::Mac,
                ThemeSkin::Aegis,
                "sidebar.new.icon.175",
                "sidebar.new.icon.200",
            ),
            (
                Chrome::Windows,
                ThemeSkin::Kiln,
                "chat.b1.settings.icon.175",
                "chat.b1.settings.icon.200",
            ),
            (
                Chrome::Windows,
                ThemeSkin::Aegis,
                "chat.b1.settings.icon.175",
                "chat.b1.settings.icon.200",
            ),
        ] {
            cx.update(|cx| cx.set_global(chrome));
            let (cx, _) = app(
                cx,
                Route::Chat("b1".into()),
                state(vec![bot("b1", "Forge", BotState::Idle)], vec![], vec![]),
                FakeRpc::new(),
            );
            cx.update(|_, cx| {
                cx.set_global(LessTransparency(false));
                show_appearance(
                    Appearance {
                        skin,
                        mode: Mode::Light,
                        ..Appearance::default()
                    },
                    cx,
                );
            });
            draw(cx);
            assert_eq!(
                icon_drawn(cx, drawn),
                Some((20., 20.)),
                "{chrome:?} {skin:?}"
            );
            assert_eq!(icon_drawn(cx, bolder), None, "{chrome:?} {skin:?}");
        }
    }
}
