//! The screens' form controls (forms-settings.html; `controls.tsx`'s FIELD, `Segmented` and radio groups): a text field
//! and a text area over gpui-kit's input, a radio group (a segmented control, the colour and shape swatches), an
//! underlined text action, a problem line, and arrow keys for a list of tab stops. Every control is reachable from the
//! keyboard and shows the Aegis focus ring (T5.6).
//!
//! A radio group is one tab stop, as Base UI's is: Tab reaches the chosen option, the arrow keys move the choice (and
//! the focus with it), and a click picks one. A list (`arrows`) keeps each item a tab stop and lets the arrow keys
//! step through them too, staying inside the list.
//!
//! In Kiln on a Mac (`style::liquid`, plan 0.7.LG1) the segmented control is a glass track with the chosen option on a
//! light pill. Its size, its keys and its names are the same in every theme.

use std::rc::Rc;

use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, App, Context, Entity, FocusHandle, Focusable as _, InteractiveElement, IntoElement,
    ParentElement as _, RenderOnce, Rgba, Role, SharedString, StatefulInteractiveElement as _,
    Styled as _, Toggled, Window, div, px, svg,
};
use gpui_kit::component::input::Input;
use gpui_kit::component::input::{InputState, TextareaState};

use crate::guard::guarded;
use crate::keymap::{self, Next, Prev};
use crate::semantic::{SemanticDisabled as _, SemanticExt as _, SemanticFocus as _};
use crate::theme::{Palette, Recipe};
use crate::ui::primitives::button::pressable;
use crate::ui::primitives::focus_handle;
use crate::ui::primitives::liquid::{self, Liquid as _};
use crate::ui::style::{
    TypeExt as _, focus_ring, focus_visible, hsla, palette, r, ring_or_reveal, theme,
};

type OnChange<V> = Rc<dyn Fn(V, &mut Window, &mut App)>;

/// A field's label (`.field-label`).
pub fn label(text: impl Into<SharedString>, cx: &App) -> AnyElement {
    let theme = theme(cx);
    div()
        .mb(r(theme.space.s6))
        .type_style(&theme.typography.desktop.ui_strong)
        .text_color(hsla(palette(cx).text.primary))
        .child(text.into())
        .into_any_element()
}

/// Why a field or an action failed (`.err`, `role="alert"`): an alert, so Windows reads it out.
pub fn problem(id: impl Into<SharedString>, text: impl Into<SharedString>, cx: &App) -> AnyElement {
    let theme = theme(cx);
    let colors = palette(cx);
    let text = text.into();
    div()
        .semantic(id, Role::Alert)
        .aria_label(text.clone())
        .flex()
        .items_center()
        .gap(r(theme.space.s6))
        .mt(r(theme.space.s6))
        .type_style(&theme.typography.desktop.small)
        .text_color(hsla(colors.text.primary))
        .child(
            svg()
                .path("icons/i/175/circle-alert.svg")
                .size(r(15.))
                .flex_none()
                .text_color(hsla(colors.text.primary)),
        )
        .child(text)
        .into_any_element()
}

/// A one-line text field (`.textfield`): 40 px, the field edge, white; `bad` gives it the 2 px ink edge of a field
/// with a problem. The text lives in `state`, which the screen owns.
#[derive(IntoElement)]
pub struct TextField {
    id: SharedString,
    label: SharedString,
    state: Entity<InputState>,
    bad: bool,
}

impl TextField {
    /// `label` is its accessible name.
    pub fn new(
        id: impl Into<SharedString>,
        label: impl Into<SharedString>,
        state: &Entity<InputState>,
    ) -> Self {
        TextField {
            id: id.into(),
            label: label.into(),
            state: state.clone(),
            bad: false,
        }
    }

    pub fn bad(mut self, bad: bool) -> Self {
        self.bad = bad;
        self
    }
}

impl RenderOnce for TextField {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let focus = self.state.focus_handle(cx);
        field_frame(
            self.id,
            self.label.clone(),
            &focus,
            self.bad,
            40.,
            window,
            cx,
        )
        .child(
            Input::new(&self.state)
                .appearance(false)
                .aria_label(self.label),
        )
    }
}

/// The state of a [`TextArea`] that starts with `text`: two lines at least, and it grows with its text to eight, then
/// scrolls.
pub fn area_state(
    text: impl Into<SharedString>,
    window: &mut Window,
    cx: &mut Context<TextareaState>,
) -> TextareaState {
    TextareaState::new(window, cx)
        .auto_grow(2, 8)
        .default_value(text)
}

/// A text area (`.textfield`, several lines) for what an agent or a routine should do. Its state is [`area_state`]'s.
#[derive(IntoElement)]
pub struct TextArea {
    id: SharedString,
    label: SharedString,
    state: Entity<TextareaState>,
}

impl TextArea {
    pub fn new(
        id: impl Into<SharedString>,
        label: impl Into<SharedString>,
        state: &Entity<TextareaState>,
    ) -> Self {
        TextArea {
            id: id.into(),
            label: label.into(),
            state: state.clone(),
        }
    }
}

impl RenderOnce for TextArea {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let focus = self.state.focus_handle(cx);
        field_frame(self.id, self.label.clone(), &focus, false, 72., window, cx)
            .py(r(theme(cx).space.s10))
            .child(
                gpui_kit::component::input::Textarea::new(&self.state)
                    .appearance(false)
                    .aria_label(self.label),
            )
    }
}

fn field_frame(
    id: SharedString,
    label: SharedString,
    focus: &FocusHandle,
    bad: bool,
    min_height: f32,
    window: &Window,
    cx: &App,
) -> crate::semantic::Semantic<gpui::Stateful<gpui::Div>> {
    let theme = theme(cx);
    let colors = palette(cx);
    let ring = focus_visible(focus, window);
    div()
        .semantic(id, Role::TextInput)
        .aria_label(label)
        .semantic_focus(focus)
        .relative()
        .flex()
        .items_center()
        .min_h(r(min_height))
        .px(r(theme.space.s12))
        .rounded(r(theme.radius.field))
        .border(px(if bad { 2. } else { 1. }))
        .border_color(hsla(if bad {
            colors.text.primary
        } else {
            colors.line.field
        }))
        .bg(hsla(colors.surface.raised))
        .type_style(&theme.typography.desktop.ui)
        .text_color(hsla(colors.text.primary))
        .when(ring, |frame| {
            frame.child(focus_ring(theme.radius.field, cx))
        })
}

/// How a radio group draws: a segmented control (`.seg`), round swatches and shape tiles beside each other, or cards beside
/// each other (the Mac's theme cards).
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Look {
    Segmented,
    Swatches,
    Cards,
}

type Draw = Box<dyn Fn(bool, &App) -> AnyElement>;

struct Choice<V> {
    value: V,
    key: SharedString,
    label: SharedString,
    draw: Option<Draw>,
}

/// One choice of several (a radio group): the segmented control, or the colour and shape swatches.
#[derive(IntoElement)]
pub struct RadioGroup<V: Copy + PartialEq + 'static> {
    id: SharedString,
    label: SharedString,
    value: V,
    choices: Vec<Choice<V>>,
    look: Look,
    on_change: Option<OnChange<V>>,
    off: Vec<V>,
}

impl<V: Copy + PartialEq + 'static> RadioGroup<V> {
    /// `label` is the group's accessible name; `value` is the choice now.
    pub fn new(id: impl Into<SharedString>, label: impl Into<SharedString>, value: V) -> Self {
        RadioGroup {
            id: id.into(),
            label: label.into(),
            value,
            choices: Vec::new(),
            look: Look::Segmented,
            on_change: None,
            off: Vec::new(),
        }
    }

    pub fn look(mut self, look: Look) -> Self {
        self.look = look;
        self
    }

    /// A choice with its text: `key` names it in its id (`<group>.<key>`), `label` is what it says.
    pub fn choice(
        mut self,
        value: V,
        key: impl Into<SharedString>,
        label: impl Into<SharedString>,
    ) -> Self {
        self.choices.push(Choice {
            value,
            key: key.into(),
            label: label.into(),
            draw: None,
        });
        self
    }

    /// A choice that draws itself (a swatch, a shape), told whether it is chosen.
    pub fn drawn(
        mut self,
        value: V,
        key: impl Into<SharedString>,
        label: impl Into<SharedString>,
        draw: impl Fn(bool, &App) -> AnyElement + 'static,
    ) -> Self {
        self.choices.push(Choice {
            value,
            key: key.into(),
            label: label.into(),
            draw: Some(Box::new(draw)),
        });
        self
    }

    /// Choices that are shown but can't be picked.
    pub fn off(mut self, values: impl IntoIterator<Item = V>) -> Self {
        self.off.extend(values);
        self
    }

    /// Runs when a choice is picked (a click, Enter, Space or an arrow key), inside the group's guarded handlers.
    pub fn on_choose(mut self, on_change: impl Fn(V, &mut Window, &mut App) + 'static) -> Self {
        self.on_change = Some(Rc::new(on_change));
        self
    }
}

impl<V: Copy + PartialEq + 'static> RenderOnce for RadioGroup<V> {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let ids: Vec<SharedString> = self
            .choices
            .iter()
            .map(|choice| format!("{}.{}", self.id, choice.key).into())
            .collect();
        let handles: Vec<FocusHandle> = ids.iter().map(|id| focus_handle(id, window, cx)).collect();
        let theme = theme(cx);
        let colors = palette(cx);
        let values: Vec<V> = self.choices.iter().map(|choice| choice.value).collect();
        let chosen = values.iter().position(|value| *value == self.value);
        let segmented = self.look == Look::Segmented;
        // Kiln on a Mac: the track's recipe and the chosen pill's (a segmented control only).
        let glass = crate::ui::style::liquid(cx)
            .filter(|_| segmented)
            .map(|set| (set.track.clone(), set.on.clone()));
        // A drawn choice's corners, and its focus ring's: a card's, or round.
        let corner = if self.look == Look::Cards {
            theme.radius.card
        } else {
            theme.radius.pill
        };
        let mut group = div()
            .semantic(self.id.clone(), Role::RadioGroup)
            .aria_label(self.label)
            .flex()
            .items_center();
        group = match (&glass, segmented) {
            // 2 px inside the track's 1 px border: the same 36 px as the 3 px of padding below.
            (Some((track, _)), _) => group
                .p(px(2.))
                .gap(px(2.))
                .rounded_full()
                .liquid(track, liquid::Look::Rest),
            (None, true) => group
                .p(px(3.))
                .gap(px(2.))
                .rounded_full()
                .bg(hsla(colors.surface.sunk)),
            (None, false) => group.gap(r(theme.space.s10)).flex_wrap(),
        };
        // Segments that don't fit (in a narrow window, or a little wider) go on a second line; 18 px is the round end
        // of one line.
        if segmented {
            group = group.min_w_0().flex_wrap().rounded(px(18.));
        }
        let off = self.off;
        let moves = |by: isize| {
            let off = off.clone();
            let handles = handles.clone();
            let values = values.clone();
            let on_change = self.on_change.clone();
            move |window: &mut Window, cx: &mut App| {
                let Some(at) = handles.iter().position(|handle| handle.is_focused(window)) else {
                    return;
                };
                let count = handles.len() as isize;
                let to = (at as isize + by).rem_euclid(count) as usize;
                if let (Some(handle), Some(value)) = (handles.get(to), values.get(to)) {
                    handle.focus(window, cx);
                    if let Some(on_change) = &on_change
                        && !off.contains(value)
                    {
                        on_change(*value, window, cx);
                    }
                }
            }
        };
        let (back, on) = (moves(-1), moves(1));
        let group = group
            .key_context(keymap::LIST)
            .on_action(move |_: &Prev, window, cx| {
                guarded("move back in a radio group", || back(window, cx));
            })
            .on_action(move |_: &Next, window, cx| {
                guarded("move on in a radio group", || on(window, cx));
            });
        let options = self.choices.into_iter().enumerate().map(|(at, choice)| {
            let on = Some(at) == chosen;
            let id = ids.get(at).cloned().unwrap_or_default();
            // Roving: only the chosen option is a tab stop (the first when none is).
            let stop = on || (chosen.is_none() && at == 0);
            let handle = handles
                .get(at)
                .cloned()
                .unwrap_or_else(|| cx.focus_handle())
                .tab_stop(stop);
            let ring = focus_visible(&handle, window);
            let option = div()
                .semantic(id, Role::RadioButton)
                .aria_label(choice.label.clone())
                .aria_toggled(if on { Toggled::True } else { Toggled::False })
                .track_focus(&handle)
                .relative()
                .flex()
                .items_center()
                .justify_center()
                .cursor_pointer()
                .when(off.contains(&choice.value), |option| {
                    option.semantic_disabled(true).cursor_default().opacity(0.4)
                })
                .map(|option| match (&choice.draw, &glass) {
                    (Some(draw), _) => option.rounded(r(corner)).child(draw(on, cx)),
                    (None, Some((track, pill))) => {
                        let option = option
                            .h(px(30.))
                            .px(r(theme.space.s14))
                            .rounded_full()
                            .type_style(&theme.typography.desktop.button);
                        let text = option_text(on, Some((track, pill)), colors);
                        let option = if on {
                            let pressed = liquid::gradient(pill.pressed);
                            let compressed = liquid::shadows(pill, true);
                            option
                                .liquid(pill, liquid::Look::Rest)
                                .active(move |style| style.bg(pressed).shadow(compressed))
                        } else {
                            // The pill's 1 px border, clear, so a label stays put when its option is chosen.
                            let once = colors.state.hover;
                            let twice = liquid::wash(once, true);
                            option
                                .border_1()
                                .border_color(gpui::transparent_black())
                                .hover(move |style| style.bg(hsla(once)))
                                .active(move |style| style.bg(hsla(twice)))
                        };
                        option.text_color(hsla(text)).child(choice.label.clone())
                    }
                    (None, None) => option
                        .h(px(30.))
                        .px(r(theme.space.s14))
                        .rounded_full()
                        .type_style(&theme.typography.desktop.button)
                        .when(on, |option| {
                            option
                                .bg(hsla(colors.surface.raised))
                                .shadow(crate::ui::style::shadows(&theme.shadow.light.card))
                        })
                        .text_color(hsla(option_text(on, None, colors)))
                        .when(!on, |option| {
                            option.hover(|style| style.bg(hsla(colors.state.hover)))
                        })
                        .child(choice.label.clone()),
                })
                .when(ring, |option| option.child(focus_ring(corner, cx)));
            let value = choice.value;
            let on_change = self.on_change.clone();
            let press: Option<crate::ui::primitives::button::Handler> = on_change
                .filter(|_| !off.contains(&value))
                .map(|on_change| {
                    Rc::new(move |window: &mut Window, cx: &mut App| on_change(value, window, cx))
                        as crate::ui::primitives::button::Handler
                });
            pressable(option, press).into_any_element()
        });
        group.children(options)
    }
}

/// A segmented option's text colour. On Kiln's glass (`glass`: the track's recipe and the chosen pill's) it is the
/// recipe's own content colour, the pill's for the chosen option and the track's for the rest. Everywhere else it is
/// what it always was: primary for the chosen option, secondary for the rest.
fn option_text(on: bool, glass: Option<(&Recipe, &Recipe)>, colors: &Palette) -> Rgba {
    match (glass, on) {
        (Some((_, pill)), true) => pill.content,
        (Some((track, _)), false) => track.content,
        (None, true) => colors.text.primary,
        (None, false) => colors.text.secondary,
    }
}

/// An underlined text action (`.link`), quiet or not: a button to Windows.
#[derive(IntoElement)]
pub struct Link {
    id: SharedString,
    label: SharedString,
    quiet: bool,
    icon: Option<&'static str>,
    disabled: bool,
    on_press: Option<crate::ui::primitives::button::Handler>,
}

impl Link {
    pub fn new(id: impl Into<SharedString>, label: impl Into<SharedString>) -> Self {
        Link {
            id: id.into(),
            label: label.into(),
            quiet: false,
            icon: None,
            disabled: false,
            on_press: None,
        }
    }

    pub fn quiet(mut self) -> Self {
        self.quiet = true;
        self
    }

    /// Unavailable for now, and says so: dimmed and pressing does nothing, but it keeps the keyboard if it has it (M4
    /// re-review R9).
    pub fn disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }

    pub fn icon(mut self, icon: &'static str) -> Self {
        self.icon = Some(icon);
        self
    }

    pub fn on_press(mut self, on_press: impl Fn(&mut Window, &mut App) + 'static) -> Self {
        self.on_press = Some(Rc::new(on_press));
        self
    }
}

impl RenderOnce for Link {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let focus = focus_handle(&self.id, window, cx);
        let theme = theme(cx);
        let colors = palette(cx);
        let (text, edge) = if self.quiet {
            (colors.text.secondary, colors.line.soft)
        } else {
            (colors.text.primary, colors.text.primary)
        };
        let link = div()
            .semantic(self.id, Role::Button)
            .aria_label(self.label.clone())
            .semantic_disabled(self.disabled)
            .when(self.disabled, |link| link.opacity(0.5))
            .track_focus(&focus)
            .relative()
            .flex()
            .flex_none()
            .items_center()
            .gap(r(theme.space.s6))
            .pb(px(1.))
            .border_b(px(1.))
            .border_color(hsla(edge))
            .cursor_pointer()
            .type_style(&theme.typography.desktop.button)
            .line_height(r(18.))
            .text_color(hsla(text))
            .hover(|style| style.border_color(hsla(colors.accent.marker)))
            .when_some(self.icon, |link, icon| {
                link.child(
                    svg()
                        .path(format!("icons/i/175/{icon}.svg"))
                        .size(r(16.))
                        .flex_none()
                        .text_color(hsla(text)),
                )
            })
            .child(self.label)
            .children(ring_or_reveal(&focus, theme.radius.xs, window, cx));
        pressable(link, self.on_press.filter(|_| !self.disabled))
    }
}

/// A number with a less and a more button (`controls.tsx`'s `Stepper`), from `min` to `max`. The value is read out
/// with the label; each button is a tab stop, off at its end of the range.
#[derive(IntoElement)]
pub struct Stepper {
    id: SharedString,
    label: SharedString,
    value: u32,
    min: u32,
    max: u32,
    on_change: Option<OnChange<u32>>,
}

impl Stepper {
    pub fn new(
        id: impl Into<SharedString>,
        label: impl Into<SharedString>,
        value: u32,
        min: u32,
        max: u32,
    ) -> Self {
        Stepper {
            id: id.into(),
            label: label.into(),
            value,
            min,
            max,
            on_change: None,
        }
    }

    /// Runs with the next value when a button is pressed, inside the button's guarded handler.
    pub fn on_choose(mut self, on_change: impl Fn(u32, &mut Window, &mut App) + 'static) -> Self {
        self.on_change = Some(Rc::new(on_change));
        self
    }
}

impl RenderOnce for Stepper {
    fn render(self, _window: &mut Window, cx: &mut App) -> impl IntoElement {
        let theme = theme(cx);
        let colors = palette(cx);
        let button = |key: &str, icon: &'static str, label: &str, next: Option<u32>| {
            let mut button = crate::ui::primitives::button::IconButton::new(
                format!("{}.{key}", self.id),
                icon,
                format!("{label}: {}", self.label),
            )
            .variant(crate::ui::primitives::button::IconVariant::Grey)
            .disabled(next.is_none());
            if let (Some(next), Some(on_change)) = (next, self.on_change.clone()) {
                button = button.on_press(move |window, cx| on_change(next, window, cx));
            }
            button
        };
        let less = (self.value > self.min).then(|| self.value.saturating_sub(1));
        let more = (self.value < self.max).then(|| self.value.saturating_add(1));
        div()
            .flex()
            .flex_none()
            .items_center()
            .gap(r(theme.space.s8))
            .child(button("less", "minus", "Fewer", less))
            .child(
                div()
                    .semantic(format!("{}.value", self.id), Role::Status)
                    .aria_label(self.value.to_string())
                    .min_w(r(28.))
                    .text_center()
                    .font_family(crate::assets::MONO_FAMILY)
                    .type_style(&theme.typography.desktop.ui_strong)
                    .text_color(hsla(colors.text.primary))
                    .child(self.value.to_string()),
            )
            .child(button("more", "plus", "More", more))
    }
}

/// The arrow keys step between a list's tab stops (Recents, a card grid, a menu's rows), staying inside it: at either
/// end they stop there. `focus` is the list's own handle, kept by the caller.
pub fn arrows<E: InteractiveElement>(element: E, focus: &FocusHandle) -> E {
    let (back, on) = (focus.clone(), focus.clone());
    element
        .track_focus(focus)
        .key_context(keymap::LIST)
        .on_action(move |_: &Prev, window, cx| {
            guarded("move back in a list", || step(&back, false, window, cx));
        })
        .on_action(move |_: &Next, window, cx| {
            guarded("move on in a list", || step(&on, true, window, cx));
        })
}

fn step(list: &FocusHandle, forward: bool, window: &mut Window, cx: &mut App) {
    let before = window.focused(cx);
    if forward {
        window.focus_next(cx);
    } else {
        window.focus_prev(cx);
    }
    // Out of the list: back to where it was.
    if !list.contains_focused(window, cx)
        && let Some(before) = before
    {
        before.focus(window, cx);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ui::primitives::keyboard_window;
    use crate::ui::testing::{draw, node};
    use gpui::AppContext as _;
    use std::cell::Cell;

    #[derive(Clone, Copy, PartialEq, Debug)]
    enum Size {
        Small,
        Large,
        Huge,
    }

    /// However long its text, a text area shows whole lines: two at least, eight at most. (An agent's instructions
    /// showed a sliced second line on a Mac.)
    #[gpui::test]
    fn a_text_area_shows_whole_lines(cx: &mut gpui::TestAppContext) {
        for (lines, shown) in [(1, 2.), (2, 2.), (3, 3.), (8, 8.), (20, 8.)] {
            let made = Rc::new(std::cell::RefCell::new(None::<Entity<TextareaState>>));
            let state = made.clone();
            let cx = keyboard_window(cx, move |window, cx| {
                let state = state
                    .borrow_mut()
                    .get_or_insert_with(|| {
                        cx.new(|cx| {
                            area_state(vec!["Sort the inbox."; lines].join("\n"), window, cx)
                        })
                    })
                    .clone();
                TextArea::new("test.area", "What to do", &state).into_any_element()
            });
            draw(cx);
            draw(cx);
            let state = made.borrow().clone().expect("the state");
            let (height, line) = cx.update(|_, cx| {
                let state = state.read(cx);
                let line = state.line_height().expect("drawn");
                (state.input_bounds().size.height, line)
            });
            assert_eq!(height / line, shown, "{lines} lines: {height} of {line}");
        }
    }

    #[gpui::test]
    fn a_radio_group_is_one_tab_stop_whose_arrows_move_the_choice(cx: &mut gpui::TestAppContext) {
        let picked = Rc::new(Cell::new(Size::Large));
        let shown = picked.clone();
        let cx = keyboard_window(cx, move |_, _| {
            let set = shown.clone();
            RadioGroup::new("test.size", "Size", shown.get())
                .choice(Size::Small, "small", "Small")
                .choice(Size::Large, "large", "Large")
                .choice(Size::Huge, "huge", "Huge")
                .on_choose(move |value, _, _| set.set(value))
                .into_any_element()
        });
        draw(cx);
        let group = node("test.size").expect("the group");
        assert_eq!(
            (group.role.as_str(), group.text.as_str()),
            ("RadioGroup", "Size")
        );
        // Tab reaches the chosen option.
        cx.simulate_keystrokes("tab");
        draw(cx);
        assert!(node("test.size.large").unwrap().focused);
        // The arrows move the choice and the focus, wrapping at the ends.
        cx.simulate_keystrokes("right");
        draw(cx);
        assert_eq!(picked.get(), Size::Huge);
        assert!(node("test.size.huge").unwrap().focused);
        cx.simulate_keystrokes("right");
        draw(cx);
        assert_eq!(picked.get(), Size::Small);
        cx.simulate_keystrokes("up");
        draw(cx);
        assert_eq!(picked.get(), Size::Huge);
    }

    /// A segmented control of three sizes, the choice kept in `picked`. Beside it, for a width to measure against, is
    /// the option 0.7.1 drew for "Small" (origin/main's `RadioGroup::render`: 30 px high, 14 pt of padding each side,
    /// the button type, and nothing else that takes room).
    fn sizes<'a>(
        cx: &'a mut gpui::TestAppContext,
        picked: &Rc<Cell<Size>>,
    ) -> &'a mut gpui::VisualTestContext {
        let shown = picked.clone();
        let cx = keyboard_window(cx, move |_, cx| {
            let set = shown.clone();
            let theme = theme(cx);
            let as_0_7_1 = div()
                .debug_selector(|| "test.size.small.as_0_7_1".into())
                .flex()
                .items_center()
                .justify_center()
                .h(px(30.))
                .px(r(theme.space.s14))
                .rounded_full()
                .type_style(&theme.typography.desktop.button)
                .child("Small");
            div()
                .flex()
                .flex_col()
                .items_start()
                .child(
                    RadioGroup::new("test.size", "Size", shown.get())
                        .choice(Size::Small, "small", "Small")
                        .choice(Size::Large, "large", "Large")
                        .choice(Size::Huge, "huge", "Huge")
                        .on_choose(move |value, _, _| set.set(value)),
                )
                .child(as_0_7_1)
                .into_any_element()
        });
        draw(cx);
        cx
    }

    /// The track's height, and "Small"'s place in it: its left and top inset, its height, and how much wider it is
    /// than 0.7.1's option.
    fn track_and_small(cx: &mut gpui::VisualTestContext) -> (f32, (f32, f32, f32, f32)) {
        let track = node("test.size").expect("the group").bounds;
        let small = node("test.size.small").expect("Small").bounds;
        let was = cx
            .debug_bounds("test.size.small.as_0_7_1")
            .expect("0.7.1's option");
        (
            track.height,
            (
                small.x - track.x,
                small.y - track.y,
                small.height,
                small.width - f32::from(was.size.width),
            ),
        )
    }

    /// Plan 0.7.LG1: in Kiln on a Mac the segmented control is a glass track, 36 pt high as it is in every theme, with
    /// its options 30 pt high inside the track's 1 pt border and 2 pt of padding. Each option carries the chosen
    /// pill's 1 pt border (clear until it is chosen), so a label doesn't move when its option is picked. A click and
    /// the arrow keys choose exactly as before, under the same names.
    #[cfg(target_os = "macos")]
    #[gpui::test]
    fn kilns_segmented_control_is_a_glass_track_that_chooses_as_before(
        cx: &mut gpui::TestAppContext,
    ) {
        use crate::ui::testing::click;
        use desktop_host::device_settings::Theme as Mode;
        let picked = Rc::new(Cell::new(Size::Large));
        let cx = sizes(cx, &picked);
        for mode in [Mode::Light, Mode::Dark] {
            crate::ui::primitives::liquid::show_kiln(cx, mode);
            let (height, small) = track_and_small(cx);
            assert_eq!(height, 36., "{mode:?}");
            assert_eq!(small, (3., 3., 30., 2.), "{mode:?}");
            // Chosen or not, an option is the same size: the pill's border is always there.
            let large = node("test.size.large").unwrap().bounds;
            assert_eq!(
                (large.y, large.height),
                (3. + node("test.size").unwrap().bounds.y, 30.)
            );
        }
        let group = node("test.size").unwrap();
        assert_eq!(
            (group.role.as_str(), group.text.as_str()),
            ("RadioGroup", "Size")
        );
        let large = node("test.size.large").unwrap();
        assert_eq!(
            (large.role.as_str(), large.text.as_str(), large.toggled),
            ("RadioButton", "Large", true)
        );
        assert!(!node("test.size.small").unwrap().toggled);

        // A click picks; the pill moves and no label does.
        let before = node("test.size.huge").unwrap().bounds;
        click(cx, "test.size.small");
        draw(cx);
        assert_eq!(picked.get(), Size::Small);
        assert!(node("test.size.small").unwrap().toggled);
        assert!(!node("test.size.large").unwrap().toggled);
        let after = node("test.size.huge").unwrap().bounds;
        assert_eq!((before.x, before.width), (after.x, after.width));

        // Tab reaches the chosen option; the arrows move the choice and the focus, wrapping at the ends.
        cx.simulate_keystrokes("tab");
        draw(cx);
        assert!(node("test.size.small").unwrap().focused);
        cx.simulate_keystrokes("left");
        draw(cx);
        assert_eq!(picked.get(), Size::Huge);
        assert!(node("test.size.huge").unwrap().focused);
        cx.simulate_keystrokes("down");
        draw(cx);
        assert_eq!(picked.get(), Size::Small);
    }

    /// "Aegis and Windows unchanged": outside Kiln on a Mac the segmented control is 0.7.1's, to the pixel: 36 px
    /// high, its options 30 px high behind 3 px of padding, and each option exactly as wide as 0.7.1's (no border).
    #[gpui::test]
    fn outside_kiln_on_a_mac_the_segmented_control_is_0_7_1s(cx: &mut gpui::TestAppContext) {
        use crate::ui::shell::Chrome;
        use crate::ui::style::{Appearance, LessTransparency, show_appearance};
        use desktop_host::device_settings::{Theme as Mode, ThemeSkin};
        let picked = Rc::new(Cell::new(Size::Large));
        let cx = sizes(cx, &picked);
        for (chrome, skin) in [
            (Chrome::Windows, ThemeSkin::Aegis),
            (Chrome::Windows, ThemeSkin::Kiln),
            (Chrome::Mac, ThemeSkin::Aegis),
        ] {
            for mode in [Mode::Light, Mode::Dark] {
                cx.update(|_, cx| {
                    cx.set_global(chrome);
                    cx.set_global(LessTransparency(false));
                    show_appearance(
                        Appearance {
                            skin,
                            mode,
                            ..Appearance::default()
                        },
                        cx,
                    );
                });
                draw(cx);
                let (height, small) = track_and_small(cx);
                assert_eq!(height, 36., "{chrome:?} {skin:?} {mode:?}");
                assert_eq!(small, (3., 3., 30., 0.), "{chrome:?} {skin:?} {mode:?}");
            }
        }
    }

    /// The chosen option's text is the pill's own colour on Kiln's glass and the rest take the track's; with no glass
    /// they are primary and secondary, as origin/main's `RadioGroup::render` has them.
    #[test]
    fn a_segmented_options_text_is_the_recipes_on_glass_and_0_7_1s_elsewhere() {
        let kiln = crate::theme::Theme::kiln().unwrap();
        for (set, colors) in [
            (&kiln.liquid.light, &kiln.color.light),
            (&kiln.liquid.dark, &kiln.color.dark),
        ] {
            let glass = Some((&set.track, &set.on));
            assert_eq!(option_text(true, glass, colors), set.on.content);
            assert_eq!(option_text(false, glass, colors), set.track.content);
            assert_ne!(set.on.content, set.track.content);
        }
        let aegis = crate::theme::Theme::aegis().unwrap();
        for colors in [&aegis.color.light, &aegis.color.dark, &kiln.color.light] {
            assert_eq!(option_text(true, None, colors), colors.text.primary);
            assert_eq!(option_text(false, None, colors), colors.text.secondary);
        }
    }

    /// One text field in a window (its placeholder "ξψω"), and its state.
    fn one_field(
        cx: &mut gpui::TestAppContext,
    ) -> (&mut gpui::VisualTestContext, Entity<InputState>) {
        use gpui::AppContext as _;
        use std::cell::RefCell;
        let made: Rc<RefCell<Option<Entity<InputState>>>> = Rc::default();
        let keep = made.clone();
        let cx = crate::ui::primitives::test_window(cx, move |window, cx| {
            let state = keep
                .borrow_mut()
                .get_or_insert_with(|| cx.new(|cx| InputState::new(window, cx).placeholder("ξψω")))
                .clone();
            TextField::new("test.field", "Name", &state).into_any_element()
        });
        let state = made.borrow().clone().expect("the field");
        (cx, state)
    }

    /// The colours the kit's text fields have as the kit starts (its light theme's): the placeholder and the caret.
    /// Read before the app shows an appearance, they are what origin/main's fields drew with in every mode.
    fn the_kits_own(cx: &mut gpui::VisualTestContext) -> (gpui::Hsla, gpui::Hsla) {
        cx.update(|_, cx| {
            let kit = gpui_kit::component::Theme::global(cx);
            (kit.muted_foreground, kit.caret)
        })
    }

    /// What `field` shows, read from what GPUI painted: its placeholder (`hint`), then "ζζζ" typed into it, then its
    /// caret, and the fill they are all on.
    fn painted_in(
        cx: &mut gpui::VisualTestContext,
        painted: &crate::ui::primitives::painted::PaintedText,
        field: &'static str,
        hint: &str,
    ) -> (gpui::Hsla, gpui::Hsla, gpui::Hsla, gpui::Rgba) {
        use crate::ui::primitives::painted::{caret_in, fill_under};
        painted.forget();
        draw(cx);
        let fill = fill_under(cx, field);
        let hint = painted.colour_of(hint);
        // A caret shows in the window that has the keys.
        cx.update(|window, _| window.activate_window());
        crate::ui::testing::click(cx, field);
        cx.simulate_input("ζζζ");
        painted.forget();
        draw(cx);
        (hint, painted.colour_of("ζζζ"), caret_in(cx, field), fill)
    }

    /// Checkpoint A's question, answered from what is painted: is a field's text near-black on a dark field? What you
    /// type is not: every field sets its own text colour, the theme's primary, in each mode. But the kit keeps its
    /// light theme whatever the app shows, so in dark mode its caret was near-black (1.3:1 on the field) and its
    /// placeholder a fixed grey (3.2:1). In dark mode both are now the theme's, on Windows too; light Aegis keeps the
    /// kit's own, which is what origin/main drew with.
    #[test]
    fn a_text_fields_text_hint_and_caret_can_be_read_in_light_and_dark() {
        use crate::ui::primitives::painted::{PaintedText, contrast};
        use crate::ui::shell::Chrome;
        use crate::ui::style::{Appearance, LessTransparency, show_appearance};
        use desktop_host::device_settings::{Theme as Mode, ThemeSkin};
        for chrome in [Chrome::Windows, Chrome::Mac] {
            for mode in [Mode::Light, Mode::Dark] {
                PaintedText::test(move |cx, painted| {
                    let why = format!("{chrome:?} {mode:?}");
                    cx.update(|cx| cx.set_global(chrome));
                    let (cx, _) = one_field(cx);
                    let (kit_hint, kit_caret) = the_kits_own(cx);
                    cx.update(|_, cx| {
                        cx.set_global(LessTransparency(false));
                        show_appearance(
                            Appearance {
                                skin: ThemeSkin::Aegis,
                                mode,
                                ..Appearance::default()
                            },
                            cx,
                        );
                    });
                    let (hint, typed, caret, fill) = painted_in(cx, painted, "test.field", "ξψω");
                    let (primary, tertiary) = cx.update(|_, cx| {
                        let colors = palette(cx);
                        (hsla(colors.text.primary), hsla(colors.text.tertiary))
                    });
                    assert_eq!(typed, primary, "{why}: what is typed");
                    let dark = mode == Mode::Dark;
                    assert_eq!(
                        hint,
                        if dark { tertiary } else { kit_hint },
                        "{why}: the placeholder"
                    );
                    assert_eq!(
                        caret,
                        if dark { primary } else { kit_caret },
                        "{why}: the caret"
                    );
                    for (what, ink, least) in [
                        ("typed", typed, 4.5),
                        ("placeholder", hint, 4.5),
                        ("caret", caret, 3.),
                    ] {
                        let ratio = contrast(ink, fill);
                        assert!(
                            ratio >= least,
                            "{why}: the {what} is {ratio:.2}:1 on its field"
                        );
                    }
                });
            }
        }
    }

    /// Kiln on a Mac gives the kit's fields its own placeholder and caret in light and dark (plan 0.7.LG1). What is
    /// typed needs nothing from the kit: it is the field's own colour, Kiln's primary.
    #[cfg(target_os = "macos")]
    #[test]
    fn kilns_text_field_is_painted_in_kilns_colours() {
        use crate::ui::primitives::painted::{PaintedText, caret_in};
        use desktop_host::device_settings::Theme as Mode;
        for mode in [Mode::Light, Mode::Dark] {
            PaintedText::test(move |cx, painted| {
                let (cx, state) = one_field(cx);
                crate::ui::primitives::liquid::show_kiln(cx, mode);
                let (primary, tertiary) = cx.update(|_, cx| {
                    let colors = palette(cx);
                    (hsla(colors.text.primary), hsla(colors.text.tertiary))
                });
                painted.forget();
                draw(cx);
                assert_eq!(
                    painted.colour_of("ξψω"),
                    tertiary,
                    "{mode:?}: the placeholder"
                );
                cx.update(|window, cx| {
                    window.activate_window();
                    state.update(cx, |state, cx| {
                        state.focus(window, cx);
                        state.set_value("ζζζ", window, cx);
                    });
                });
                painted.forget();
                draw(cx);
                assert_eq!(painted.colour_of("ζζζ"), primary, "{mode:?}: what is typed");
                assert_eq!(caret_in(cx, "test.field"), primary, "{mode:?}: the caret");
            });
        }
    }

    /// The same in a room's message box, which is the kit's field too: in dark mode its hint and its caret are the
    /// theme's, readable on the card.
    #[test]
    fn a_rooms_message_box_shows_its_hint_and_caret_in_dark_mode() {
        use crate::model::testing::FakeRpc;
        use crate::ui::primitives::painted::{PaintedText, contrast};
        use crate::ui::shell::Chrome;
        use crate::ui::shell::route::Route;
        use crate::ui::style::{Appearance, LessTransparency, show_appearance};
        use crate::ui::testing::{app, bot, room, state};
        use desktop_host::device_settings::{Theme as Mode, ThemeSkin};
        use protocol::model::BotState;
        for chrome in [Chrome::Windows, Chrome::Mac] {
            PaintedText::test(move |cx, painted| {
                cx.update(|cx| cx.set_global(chrome));
                let sample = state(
                    vec![bot("b1", "Forge", BotState::Idle)],
                    vec![room("r1", "Growth", &["b1"])],
                    vec![],
                );
                let (cx, _) = app(cx, Route::Room("r1".into()), sample, FakeRpc::new());
                cx.update(|_, cx| {
                    cx.set_global(LessTransparency(false));
                    show_appearance(
                        Appearance {
                            skin: ThemeSkin::Aegis,
                            mode: Mode::Dark,
                            ..Appearance::default()
                        },
                        cx,
                    );
                });
                let (hint, typed, caret, fill) = painted_in(
                    cx,
                    painted,
                    "room.composer.field",
                    "Message Growth. Type @ to mention an agent.",
                );
                let (primary, tertiary) = cx.update(|_, cx| {
                    let colors = palette(cx);
                    (hsla(colors.text.primary), hsla(colors.text.tertiary))
                });
                assert_eq!(
                    (hint, typed, caret),
                    (tertiary, primary, primary),
                    "{chrome:?}"
                );
                assert!(
                    contrast(hint, fill) >= 4.5,
                    "{chrome:?}: {:.2}",
                    contrast(hint, fill)
                );
                assert!(
                    contrast(caret, fill) >= 3.,
                    "{chrome:?}: {:.2}",
                    contrast(caret, fill)
                );
            });
        }
    }

    /// In dark mode no screen paints text in the kit's own colours (its near-black, its grey), which are made for a
    /// light surface: every text the app draws takes a colour of the theme shown. Aegis under both chromes, and Kiln
    /// on a Mac.
    #[test]
    fn in_dark_mode_no_screen_paints_text_in_the_kits_own_colours() {
        use crate::model::testing::FakeRpc;
        use crate::ui::primitives::painted::PaintedText;
        use crate::ui::shell::Chrome;
        use crate::ui::shell::route::{Navigate as _, Route, Section};
        use crate::ui::style::{Appearance, LessTransparency, show_appearance};
        use crate::ui::testing::{app, bot, room, state};
        use desktop_host::device_settings::{Theme as Mode, ThemeSkin};
        use protocol::model::BotState;
        let mut looks = vec![
            (Chrome::Windows, ThemeSkin::Aegis),
            (Chrome::Mac, ThemeSkin::Aegis),
        ];
        if cfg!(target_os = "macos") {
            looks.push((Chrome::Mac, ThemeSkin::Kiln));
        }
        for (chrome, skin) in looks {
            PaintedText::test(move |cx, painted| {
                cx.update(|cx| cx.set_global(chrome));
                let sample = state(
                    vec![
                        bot("b1", "Forge", BotState::Idle),
                        bot("b2", "Scout", BotState::Working),
                    ],
                    vec![room("r1", "Growth", &["b1", "b2"])],
                    vec![],
                );
                let (cx, _) = app(cx, Route::Agents, sample, FakeRpc::new());
                let kit = cx.update(|_, cx| {
                    let kit = gpui_kit::component::Theme::global(cx);
                    [kit.foreground, kit.muted_foreground]
                });
                cx.update(|_, cx| {
                    cx.set_global(LessTransparency(false));
                    show_appearance(
                        Appearance {
                            skin,
                            mode: Mode::Dark,
                            ..Appearance::default()
                        },
                        cx,
                    );
                    assert_eq!(
                        crate::ui::style::liquid(cx).is_some(),
                        skin == ThemeSkin::Kiln,
                        "{chrome:?} {skin:?}"
                    );
                });
                let mut routes = vec![
                    Route::Agents,
                    Route::Chat("b1".into()),
                    Route::Rooms,
                    Route::Room("r1".into()),
                    Route::Projects,
                    Route::Routines,
                    Route::NewBot,
                    Route::BotSettings("b1".into()),
                ];
                routes.extend(
                    [
                        Section::General,
                        Section::Appearance,
                        Section::Notifications,
                        Section::Files,
                        Section::Voice,
                        Section::Logins,
                        Section::Bots,
                        Section::Accounts,
                        Section::Usage,
                        Section::Devices,
                        Section::Diagnostics,
                        Section::About,
                    ]
                    .map(Route::Settings),
                );
                for route in routes {
                    cx.update(|_, cx| cx.navigate(route.clone()));
                    draw(cx);
                    painted.forget();
                    draw(cx);
                    let colours = painted.colours();
                    assert!(
                        !colours.is_empty(),
                        "{chrome:?} {skin:?} {route:?} paints text"
                    );
                    for (colour, text) in colours {
                        assert!(
                            !kit.contains(&colour),
                            "{chrome:?} {skin:?} {route:?} paints {text:?} in the kit's {:?}",
                            gpui::Rgba::from(colour)
                        );
                    }
                }
            });
        }
    }

    #[gpui::test]
    fn a_link_is_a_button_that_enter_presses(cx: &mut gpui::TestAppContext) {
        let pressed = Rc::new(Cell::new(0));
        let count = pressed.clone();
        let cx = keyboard_window(cx, move |_, _| {
            let count = count.clone();
            Link::new("test.link", "Open chat")
                .on_press(move |_, _| count.set(count.get() + 1))
                .into_any_element()
        });
        draw(cx);
        assert_eq!(node("test.link").unwrap().role, "Button");
        cx.simulate_keystrokes("tab enter");
        assert_eq!(pressed.get(), 1);
    }
}
