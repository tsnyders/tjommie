//! The Aegis menu (overlays.html `.menu`): a raised card of rows beside its trigger, on gpui-kit's popover. It raises
//! the browser shield while open; Escape closes it at once. Selecting a row runs its handler (guarded here) and closes
//! the menu. From the keyboard (T5.6): the first row takes the focus when the menu opens, the arrows move between rows,
//! and Enter or Space chooses one, as a click does.

use std::rc::Rc;

use gpui::prelude::FluentBuilder as _;
use gpui::{
    Anchor, AnyElement, App, ElementId, Entity, FocusHandle, InteractiveElement as _, IntoElement,
    ParentElement as _, Pixels, RenderOnce, Role, SharedString, StatefulInteractiveElement as _,
    Styled as _, Toggled, Window, div, px, svg,
};
use gpui_kit::base::{Popover, PopoverState};

use super::button::pressable;
use super::focus_handle;
use super::shield::{BrowserShield, ShieldGuard};
use crate::guard::guarded;
use crate::semantic::{SemanticDisabled as _, SemanticExt as _};
use crate::ui::fields::arrows;
use crate::ui::style::{TypeExt as _, focus_ring, focus_visible, hsla, palette, r, shadows, theme};

type Trigger = Box<dyn FnOnce(bool, &Window, &App) -> AnyElement>;
type Handler = Rc<dyn Fn(&mut Window, &mut App)>;

enum Entry {
    Item(MenuItem),
    Rule,
    /// Quiet text that isn't a choice: its semantic id, and the text.
    Note(SharedString, SharedString),
}

pub struct MenuItem {
    id: SharedString,
    label: SharedString,
    icon: Option<&'static str>,
    picture: Option<AnyElement>,
    end: Option<SharedString>,
    detail: Option<SharedString>,
    selected: bool,
    checked: Option<bool>,
    on_select: Handler,
    /// Choosing it leaves the menu open (a step of a picker, whose next step shows in the menu).
    keep_open: bool,
    /// Shown but not chosen: dimmed, and its handler never runs.
    disabled: bool,
}

impl MenuItem {
    pub fn new(
        id: impl Into<SharedString>,
        label: impl Into<SharedString>,
        on_select: impl Fn(&mut Window, &mut App) + 'static,
    ) -> Self {
        MenuItem {
            id: id.into(),
            label: label.into(),
            icon: None,
            picture: None,
            end: None,
            detail: None,
            selected: false,
            checked: None,
            on_select: Rc::new(on_select),
            keep_open: false,
            disabled: false,
        }
    }

    /// A Lucide icon by name, drawn at 17 px.
    pub fn icon(mut self, name: &'static str) -> Self {
        self.icon = Some(name);
        self
    }

    /// A picture where the icon goes, such as an agent's avatar; the caller sizes it (the icon's 17 px, or 18 px on a
    /// two-line row).
    pub fn picture(mut self, picture: impl IntoElement) -> Self {
        self.picture = Some(picture.into_any_element());
        self
    }

    /// Quiet text at the row's end, such as a shortcut or a count.
    pub fn end(mut self, text: impl Into<SharedString>) -> Self {
        self.end = Some(text.into());
        self
    }

    pub fn selected(mut self, selected: bool) -> Self {
        self.selected = selected;
        self
    }

    /// A second, quieter line under the label, as the host list's rows have (navigation-host-switcher.html
    /// `.host-row`): the row grows to 52 px and its icon to 18 px.
    pub fn detail(mut self, text: impl Into<SharedString>) -> Self {
        self.detail = Some(text.into());
        self
    }

    /// One choice of a set (a radio item): the chosen one is selected and ends with a check.
    /// Choosing the row leaves the menu open.
    pub fn keep_open(mut self) -> Self {
        self.keep_open = true;
        self
    }

    /// Shows the row dimmed; choosing it does nothing.
    pub fn disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }

    pub fn checked(mut self, checked: bool) -> Self {
        self.checked = Some(checked);
        self
    }
}

#[derive(IntoElement)]
pub struct Menu {
    id: ElementId,
    trigger: Trigger,
    entries: Vec<Entry>,
    anchor: Anchor,
    offset: Pixels,
    shrinks: bool,
}

impl Menu {
    /// `trigger` draws the control that opens the menu; it is told whether the menu is open.
    pub fn new(
        id: impl Into<ElementId>,
        trigger: impl FnOnce(bool, &Window, &App) -> AnyElement + 'static,
    ) -> Self {
        Menu {
            id: id.into(),
            trigger: Box::new(trigger),
            entries: Vec::new(),
            anchor: Anchor::TopLeft,
            offset: px(0.),
            shrinks: false,
        }
    }

    /// Lets the trigger give way in a row too narrow for it (Kiln's model chip, plan 0.7.LG2): the menu's own frame
    /// around the trigger may then be narrower than what the trigger says, so a trigger that truncates its text does.
    pub fn shrinks(mut self) -> Self {
        self.shrinks = true;
        self
    }

    /// Which corner of the menu meets the trigger: the top left (below it) by default, `BottomLeft` to open above.
    pub fn anchor(mut self, anchor: Anchor) -> Self {
        self.anchor = anchor;
        self
    }

    /// The gap between the trigger and the menu.
    pub fn offset(mut self, offset: Pixels) -> Self {
        self.offset = offset;
        self
    }

    pub fn item(mut self, item: MenuItem) -> Self {
        self.entries.push(Entry::Item(item));
        self
    }

    pub fn rule(mut self) -> Self {
        self.entries.push(Entry::Rule);
        self
    }

    /// Quiet text under the rows, read as a paragraph. Its id is the menu's and its place among the menu's notes
    /// (`<menu>.note.0`, `.note.1`…), so two notes, or two menus' notes, never share one (M1.7 re-review N1).
    pub fn note(self, text: impl Into<SharedString>) -> Self {
        let place = self
            .entries
            .iter()
            .filter(|entry| matches!(entry, Entry::Note(..)))
            .count();
        let id = format!("{}.note.{place}", self.id);
        self.note_with_id(id, text)
    }

    /// A note with an id of its own choosing, for a test or a screen that looks for it.
    pub fn note_with_id(
        mut self,
        id: impl Into<SharedString>,
        text: impl Into<SharedString>,
    ) -> Self {
        self.entries.push(Entry::Note(id.into(), text.into()));
        self
    }
}

impl RenderOnce for Menu {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        // The guard outlives this render: it lives in the element's state while the menu is open.
        let shield = window.use_keyed_state(self.id.clone(), cx, |_, _| None::<ShieldGuard>);
        let entries = self.entries;
        // Each row's focus, made here so the popover can give the first row the keyboard as it opens.
        let focuses: Vec<Option<FocusHandle>> = entries
            .iter()
            .map(|entry| match entry {
                Entry::Item(item) => Some(focus_handle(&item.id, window, cx)),
                Entry::Rule | Entry::Note(..) => None,
            })
            .collect();
        let popover = Popover::new(self.id);
        let popover = match focuses.iter().flatten().next() {
            Some(first) => popover.track_focus(first),
            None => popover,
        };
        let popover = if self.shrinks {
            popover.min_w_0()
        } else {
            popover
        };
        popover
            .anchor(self.anchor)
            .offset(self.offset)
            .trigger_with(self.trigger)
            .on_open_change(move |open, _, cx| {
                guarded("open or close a menu", || {
                    let open = *open;
                    shield.update(cx, |held, cx| {
                        *held = open.then(|| BrowserShield::raise(cx))
                    });
                });
            })
            .content(move |_, window, cx| {
                let popover = cx.entity();
                let list = window
                    .use_keyed_state("menu.rows", cx, |_, cx| cx.focus_handle())
                    .read(cx)
                    .clone();
                let rows: Vec<AnyElement> = entries
                    .into_iter()
                    .zip(focuses)
                    .map(|(entry, focus)| entry_row(entry, focus, &popover, window, cx))
                    .collect();
                let theme = theme(cx);
                let colors = palette(cx);
                arrows(div(), &list)
                    .min_w(r(240.))
                    .p(r(theme.space.s6))
                    .flex()
                    .flex_col()
                    .bg(hsla(colors.surface.raised))
                    .rounded(r(theme.radius.md))
                    .border_t_1()
                    .border_color(hsla(colors.overlay.highlight))
                    .shadow(shadows(&theme.shadow.light.raised))
                    .children(rows)
            })
    }
}

fn entry_row(
    entry: Entry,
    focus: Option<FocusHandle>,
    popover: &Entity<PopoverState>,
    window: &Window,
    cx: &App,
) -> AnyElement {
    let theme = theme(cx);
    let colors = palette(cx);
    match (entry, focus) {
        (Entry::Item(item), Some(focus)) => row(item, focus, popover.clone(), window, cx),
        (Entry::Rule, _) => div()
            .mx(r(theme.space.s4))
            .my(r(theme.space.s6))
            .h(px(1.))
            .bg(hsla(colors.line.base))
            .into_any_element(),
        (Entry::Note(id, text), _) => div()
            .semantic(id, Role::Paragraph)
            .aria_label(text.clone())
            .px(r(theme.space.s10))
            .pt(r(theme.space.s6))
            .pb(r(theme.space.s8))
            .type_style(&theme.typography.desktop.small)
            .text_color(hsla(colors.text.tertiary))
            .child(text)
            .into_any_element(),
        // Every row has its focus (made with the entries); none is left out.
        (Entry::Item(_), None) => div().into_any_element(),
    }
}

fn row(
    item: MenuItem,
    focus: FocusHandle,
    popover: Entity<PopoverState>,
    window: &Window,
    cx: &App,
) -> AnyElement {
    let theme = theme(cx);
    let colors = palette(cx);
    let on_select = item.on_select;
    let (keep_open, disabled) = (item.keep_open, item.disabled);
    let on = item.selected || item.checked == Some(true);
    let two_lines = item.detail.is_some();
    let role = if item.checked.is_some() {
        Role::MenuItemRadio
    } else {
        Role::MenuItem
    };
    let label: SharedString = match (&item.detail, disabled) {
        (Some(detail), false) => format!("{}, {detail}", item.label).into(),
        (Some(detail), true) => format!("{}, {detail}, unavailable", item.label).into(),
        (None, false) => item.label.clone(),
        (None, true) => format!("{}, unavailable", item.label).into(),
    };
    let ring = focus_visible(&focus, window);
    let chosen = div()
        .semantic(item.id, role)
        .aria_label(label)
        .semantic_disabled(disabled)
        .when(disabled, |row| row.opacity(0.5))
        .track_focus(&focus)
        .relative()
        .when_some(item.checked, |row, checked| {
            row.aria_toggled(if checked {
                Toggled::True
            } else {
                Toggled::False
            })
        })
        .flex()
        .items_center()
        .gap(r(if two_lines {
            theme.space.s12
        } else {
            theme.space.s10
        }))
        .min_h(r(if two_lines { 52. } else { 36. }))
        .px(r(theme.space.s10))
        .rounded(r(theme.radius.sm))
        .type_style(&theme.typography.desktop.ui)
        .text_color(hsla(colors.text.primary))
        .when(on, |row| row.bg(hsla(colors.state.hover)))
        .hover(|style| style.bg(hsla(colors.state.hover)))
        .when_some(item.icon, |row, icon| {
            row.child(
                svg()
                    .path(format!("icons/i/175/{icon}.svg"))
                    .size(r(if two_lines { 18. } else { 17. }))
                    .flex_none()
                    .text_color(hsla(colors.icon.base)),
            )
        })
        .when_some(item.picture, |row, picture| {
            row.child(div().flex_none().flex().items_center().child(picture))
        })
        .map(|row| match item.detail {
            Some(detail) => row.child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .child(
                        div()
                            .type_style(&theme.typography.desktop.ui_strong)
                            .child(item.label),
                    )
                    .child(
                        div()
                            .type_style(&theme.typography.desktop.meta)
                            .text_color(hsla(colors.text.tertiary))
                            .child(detail),
                    ),
            ),
            None => row.child(item.label),
        })
        .when_some(item.end, |row, end| {
            row.child(
                div()
                    .ml_auto()
                    .type_style(&theme.typography.desktop.meta)
                    .text_color(hsla(colors.text.tertiary))
                    .child(end),
            )
        })
        .when(item.checked == Some(true), |row| {
            row.child(
                svg()
                    .path("icons/i/175/check.svg")
                    .size(r(18.))
                    .flex_none()
                    .ml_auto()
                    .text_color(hsla(colors.text.primary)),
            )
        })
        .when(ring, |row| row.child(focus_ring(theme.radius.sm, cx)));
    // A click, Enter or Space: the row's handler, then the menu closes (`pressable` guards both).
    pressable(
        chosen,
        Some(Rc::new(move |window: &mut Window, cx: &mut App| {
            if disabled {
                return;
            }
            on_select(window, cx);
            if !keep_open {
                popover.update(cx, |state, cx| state.dismiss(window, cx));
            }
        })),
    )
    .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ui::primitives::test_window;
    use gpui::{Modifiers, point};

    /// T5.6: Enter on the trigger opens the menu with its first row focused; the arrows move; Enter chooses.
    #[gpui::test]
    fn the_keyboard_opens_moves_through_and_chooses_rows(cx: &mut gpui::TestAppContext) {
        use std::cell::Cell;
        let chosen = Rc::new(Cell::new(""));
        let (first, second) = (chosen.clone(), chosen.clone());
        let trigger = cx.update(|cx| cx.focus_handle());
        let held = trigger.clone();
        let cx = crate::ui::primitives::keyboard_window(cx, move |_, _| {
            let (first, second, held) = (first.clone(), second.clone(), held.clone());
            Menu::new("test.menu", move |_, _, _| {
                div()
                    .id("test.trigger")
                    .track_focus(&held)
                    .size(px(20.))
                    .into_any_element()
            })
            .item(MenuItem::new("test.one", "One", move |_, _| {
                first.set("one")
            }))
            .item(MenuItem::new("test.two", "Two", move |_, _| {
                second.set("two")
            }))
            .into_any_element()
        });
        cx.update(|window, cx| trigger.focus(window, cx));
        crate::ui::testing::draw(cx);
        cx.simulate_keystrokes("enter");
        crate::ui::testing::draw(cx);
        crate::ui::testing::draw(cx);
        let focused = || {
            crate::test_driver::nodes()
                .into_iter()
                .filter(|node| node.focused)
                .map(|node| node.id)
                .collect::<Vec<_>>()
        };
        assert_eq!(focused(), ["test.one"], "the first row has the keyboard");
        cx.simulate_keystrokes("down");
        crate::ui::testing::draw(cx);
        assert_eq!(focused(), ["test.two"]);
        cx.simulate_keystrokes("enter");
        crate::ui::testing::draw(cx);
        assert_eq!(chosen.get(), "two");
        assert!(
            crate::ui::testing::node("test.two").is_none(),
            "and the menu closed"
        );
    }

    /// Chat picker: a step's row keeps the menu open (the next step shows in it); a disabled row does nothing.
    #[gpui::test]
    fn keep_open_rows_leave_the_menu_open(cx: &mut gpui::TestAppContext) {
        use std::cell::Cell;
        let chosen = Rc::new(Cell::new(0));
        let (stay, off) = (chosen.clone(), chosen.clone());
        let trigger = cx.update(|cx| cx.focus_handle());
        let held = trigger.clone();
        let cx = crate::ui::primitives::keyboard_window(cx, move |_, _| {
            let (stay, off, held) = (stay.clone(), off.clone(), held.clone());
            Menu::new("test.menu", move |_, _, _| {
                div()
                    .id("test.trigger")
                    .track_focus(&held)
                    .size(px(20.))
                    .into_any_element()
            })
            .item(
                MenuItem::new("test.stay", "Stay", move |_, _| stay.set(stay.get() + 1))
                    .keep_open(),
            )
            .item(
                MenuItem::new("test.off", "Off", move |_, _| off.set(off.get() + 10))
                    .disabled(true),
            )
            .into_any_element()
        });
        cx.update(|window, cx| trigger.focus(window, cx));
        crate::ui::testing::draw(cx);
        cx.simulate_keystrokes("enter");
        crate::ui::testing::draw(cx);
        crate::ui::testing::click(cx, "test.stay");
        assert_eq!(chosen.get(), 1);
        assert!(
            crate::ui::testing::node("test.stay").is_some(),
            "still open"
        );
        crate::ui::testing::click(cx, "test.off");
        assert_eq!(chosen.get(), 1, "a disabled row does nothing");
        assert!(!crate::ui::testing::node("test.off").unwrap().enabled);
    }

    /// Screens' request: a row can show a picture (an agent's avatar) where the icon goes.
    #[gpui::test]
    fn a_row_shows_its_picture(cx: &mut gpui::TestAppContext) {
        let cx = test_window(cx, |_, _| {
            Menu::new("test.menu", |_, _, _| {
                div().id("test.trigger").size(px(40.)).into_any_element()
            })
            .item(
                MenuItem::new("test.forge", "Forge", |_, _| {}).picture(
                    div()
                        .semantic("test.avatar", Role::Image)
                        .aria_label("Forge's avatar")
                        .size(px(17.)),
                ),
            )
            .into_any_element()
        });
        cx.simulate_click(point(px(20.), px(20.)), Modifiers::none());
        crate::ui::testing::draw(cx);
        let (row, picture) = (
            crate::ui::testing::node("test.forge").unwrap(),
            crate::ui::testing::node("test.avatar").unwrap(),
        );
        assert!(picture.bounds.x < row.bounds.x + 40., "at the row's start");
    }

    /// M1.7 re-review N1: a menu with two notes (the browser's logins menu) gives each an id of its own.
    #[gpui::test]
    fn each_note_has_an_id_of_its_own(cx: &mut gpui::TestAppContext) {
        let cx = test_window(cx, |_, _| {
            Menu::new("test.menu", |_, _, _| {
                div().id("test.trigger").size(px(40.)).into_any_element()
            })
            .note("First")
            .item(MenuItem::new("test.one", "One", |_, _| {}))
            .note("Second")
            .into_any_element()
        });
        cx.simulate_click(point(px(20.), px(20.)), Modifiers::none());
        crate::ui::testing::draw(cx);
        assert_eq!(crate::ui::testing::text("test.menu.note.0"), "First");
        assert_eq!(crate::ui::testing::text("test.menu.note.1"), "Second");
        let ids: Vec<_> = crate::test_driver::nodes()
            .into_iter()
            .map(|node| node.id)
            .collect();
        let unique: std::collections::HashSet<_> = ids.iter().collect();
        assert_eq!(unique.len(), ids.len(), "no two nodes share an id: {ids:?}");
    }

    #[gpui::test]
    fn raises_shield(cx: &mut gpui::TestAppContext) {
        let cx = test_window(cx, |_, _| {
            Menu::new("test.menu", |_, _, _| {
                div().id("test.trigger").size(px(40.)).into_any_element()
            })
            .item(MenuItem::new("test.one", "One", |_, _| {}))
            .into_any_element()
        });
        assert!(!cx.update(|_, cx| BrowserShield::is_raised(cx)));

        cx.simulate_click(point(px(20.), px(20.)), Modifiers::none());
        cx.update(|window, cx| window.draw(cx).clear(cx));
        assert!(
            cx.update(|_, cx| BrowserShield::is_raised(cx)),
            "open: the shield is up"
        );

        cx.simulate_keystrokes("escape");
        cx.update(|window, cx| window.draw(cx).clear(cx));
        assert!(
            !cx.update(|_, cx| BrowserShield::is_raised(cx)),
            "closed: the shield is down"
        );
    }
}
