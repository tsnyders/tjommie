//! The Aegis sidebar (Phase 3 plan T2.1; navigation-shell.html `.sidebar`, navigation-host-switcher.html; the port of
//! `rail.tsx` and `host-switcher.tsx`): the wordmark, the five sections, Recents with living avatars and state marks,
//! View all, and at the foot the host button, which opens the host list, beside the New agent pill. On a device that
//! reaches only saved PCs (a Mac until the macOS plan's M3) the list has no This PC: its saved PCs, Forget for each,
//! "Pair with another PC…", and a note that local agents come later.

use std::cell::RefCell;
use std::rc::Rc;

use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, App, BoxShadow, Div, FocusHandle, FontWeight, InteractiveElement as _, IntoElement,
    ParentElement as _, Pixels, Point, Rgba, Role, SharedString, Stateful,
    StatefulInteractiveElement as _, Styled as _, Window, div, point, px, svg,
};
use protocol::model::BotState;

use super::data::{Command, Connection, Recent, RecentKind, SavedHost, ShellData};
use super::pair_pc;
use super::route::{Navigate as _, Route, Section};
use crate::assets::DISPLAY_FAMILY;
use crate::motion::flight;
use crate::motion::flip::{self, Flip};
use crate::motion::spring::Spring;
use crate::motion::{clock, reduced};
use crate::semantic::{Semantic, SemanticExt as _};
use crate::theme::Palette;
use crate::ui::fields::arrows;
use crate::ui::primitives::avatar::{BotAvatar, Pose};
use crate::ui::primitives::button::{Handler, Pill, PillVariant, pressable};
use crate::ui::primitives::focus_handle;
use crate::ui::primitives::menu::{Menu, MenuItem};
use crate::ui::primitives::scroll::{follow_focus, scroll_handle};
use crate::ui::style::{
    TypeExt as _, focus_ring, focus_visible, hsla, palette, r, shadows, spacing, theme,
};

/// This PC's value in the host list; a saved PC's is its id (`THIS_PC`).
pub(super) const THIS_PC: &str = "this-pc";
/// What the host list says of this device where it reaches only saved PCs: it has no agents of its own yet.
pub(super) const THIS_MAC: &str = "This Mac \u{2014} local agents coming later";
/// A Recents row's height, in design px.
const RECENT_HEIGHT: f32 = 36.;

/// Recents in motion (motion.html "Lists reorder and reflow"): a row that moves slides from where it was to its new
/// place (FLIP), and a row that leaves fades and slides 12 px out from where it was while the rows below close its gap
/// on the same spring. Under reduced motion both happen at once.
pub(super) struct RecentsMotion {
    calm: crate::theme::Spring,
    flip: Rc<RefCell<Flip>>,
    /// The rows of the last frame, to tell which left.
    shown: Vec<Recent>,
    leaving: Vec<Leaving>,
    /// The window's rem in the last frame: a zoom or text-size change moves every row, which is no reorder (M7 review m10).
    rem: Option<Pixels>,
}

/// A row on its way out: what it showed, where it was painted (relative to the list), and how much of it is left (1
/// whole, 0 gone).
pub(super) struct Leaving {
    pub recent: Recent,
    pub at: Point<f32>,
    pub left: Spring,
}

impl RecentsMotion {
    pub(super) fn new(calm: &crate::theme::Spring) -> Self {
        RecentsMotion {
            calm: calm.clone(),
            flip: Rc::new(RefCell::new(Flip::new(calm))),
            shown: Vec::new(),
            leaving: Vec::new(),
            rem: None,
        }
    }

    /// The frame's start: `recents` are the rows now. A row that was shown and is gone starts leaving (at once under
    /// `snap`); one that comes back stops. Steps every motion by `dt`; whether any still moves.
    pub(super) fn frame(&mut self, recents: &[Recent], snap: bool, dt: f32) -> bool {
        let here = |id: &SharedString| recents.iter().any(|recent| recent.id == *id);
        if !snap {
            let flip = self.flip.borrow();
            for gone in self.shown.iter().filter(|shown| !here(&shown.id)) {
                if let Some(at) = flip.painted(&gone.id) {
                    let mut left = Spring::scaled(1., &self.calm, RECENT_HEIGHT);
                    left.set_target(0.);
                    self.leaving.push(Leaving {
                        recent: gone.clone(),
                        at,
                        left,
                    });
                }
            }
        }
        self.leaving
            .retain(|leaving| !snap && !here(&leaving.recent.id));
        self.shown = recents.to_vec();
        let mut moving = false;
        for leaving in &mut self.leaving {
            moving |= leaving.left.step(dt);
        }
        self.leaving.retain(|leaving| !leaving.left.at_rest());
        moving | self.flip.borrow_mut().step(dt)
    }

    pub(super) fn leaving(&self) -> &[Leaving] {
        &self.leaving
    }
}

/// The sections, in the order they show: id key, icon, name, where they go. Five; four where Settings is a window of its
/// own (a Mac), whose gear sits beside the PC switcher instead (`settings_gear`).
fn sections(cx: &App) -> Vec<(&'static str, &'static str, &'static str, Route)> {
    let mut sections = vec![
        ("agents", "bot", "Agents", Route::Agents),
        ("rooms", "messages-square", "Rooms", Route::Rooms),
        ("projects", "folder-git-2", "Projects", Route::Projects),
        ("routines", "calendar-clock", "Routines", Route::Routines),
    ];
    if !crate::ui::settings::window::on(cx) {
        sections.push((
            "settings",
            "settings",
            "Settings",
            Route::Settings(Section::General),
        ));
    }
    sections
}

/// The gear that opens the Settings window, beside the PC switcher: only where Settings is a window of its own.
fn settings_gear(cx: &App) -> Option<AnyElement> {
    crate::ui::settings::window::on(cx).then(|| {
        crate::ui::primitives::button::IconButton::new("sidebar.settings", "settings", "Settings")
            .ghost()
            .on_press(|_, cx| cx.navigate(Route::Settings(Section::General)))
            .into_any_element()
    })
}

/// The compact navigation of a narrow window (below 640 px, as `rail.tsx` hid itself under `sm`): a 56 px column of the
/// five sections as icon links, then at its foot the host button (its face; Switch PC, M7 review m1) and New agent.
/// Recents wait for a wider window: Agents lists every agent and room. The links keep their ids, names and keys: Tab and
/// the arrows reach them as they reach the full sidebar's.
pub(super) fn compact(
    route: &Route,
    data: &ShellData,
    window: &mut Window,
    cx: &mut App,
) -> AnyElement {
    #[cfg(test)]
    super::paint_glass(|paint| {
        paint.selection = Rgba::default();
        paint.need_glow = None;
    });
    let links: Vec<AnyElement> = sections(cx)
        .into_iter()
        .map(|(key, icon, label, to)| {
            let selected = section_selected(&to, route);
            let link = link_row(
                format!("sidebar.nav.{key}").into(),
                label.into(),
                selected,
                40.,
                Rc::new(move |_, cx| cx.navigate(to.clone())),
                window,
                cx,
            );
            let theme = theme(cx);
            link.w(r(40.))
                .px(px(0.))
                .justify_center()
                .child(
                    svg()
                        .path(format!("icons/i/175/{icon}.svg"))
                        .size(r(theme.size.icon))
                        .flex_none()
                        .text_color(hsla(palette(cx).icon.base)),
                )
                .into_any_element()
        })
        .collect();
    let list = window
        .use_keyed_state("sidebar.sections.list", cx, |_, cx| cx.focus_handle())
        .read(cx)
        .clone();
    let new = crate::ui::primitives::button::IconButton::new("sidebar.new", "plus", "New agent")
        .variant(crate::ui::primitives::button::IconVariant::Dark)
        .bold()
        .on_press(|_, cx| cx.navigate(Route::NewBot));
    let host = host_menu(
        data,
        focus_handle("sidebar.host", window, cx),
        true,
        pair_pc::remote_only(cx),
        this_name(super::Chrome::of(cx)),
    );
    let gear = settings_gear(cx);
    let chrome = super::Chrome::of(cx);
    let fullscreen = window.is_fullscreen();
    let theme = theme(cx);
    div()
        .semantic("sidebar.compact", Role::Navigation)
        .aria_label("Tjommie")
        .w(chrome.rail(theme, fullscreen))
        .h_full()
        .flex_none()
        .flex()
        .flex_col()
        .items_center()
        .pt(chrome.rail_top(theme, fullscreen))
        .pb(r(theme.space.s16))
        .child(
            arrows(div(), &list)
                .flex()
                .flex_col()
                .items_center()
                .gap(r(theme.space.s4))
                .children(links),
        )
        .child(
            div()
                .mt_auto()
                .flex()
                .flex_col()
                .items_center()
                .gap(r(theme.space.s8))
                .child(host)
                .children(gear)
                .child(new),
        )
        .into_any_element()
}

pub(super) fn sidebar(
    route: &Route,
    data: &ShellData,
    window: &mut Window,
    cx: &mut App,
) -> AnyElement {
    #[cfg(test)]
    super::paint_glass(|paint| {
        paint.selection = Rgba::default();
        paint.need_glow = None;
    });
    let sections = sections(cx);
    let nav: Vec<AnyElement> = sections
        .into_iter()
        .map(|(key, icon, label, to)| {
            let selected = section_selected(&to, route);
            nav_row(key, icon, label, selected, to, window, cx)
        })
        .collect();
    // The rows move to new places and close the gap a leaving row held; a reorder is the app's own move, so only
    // reduced motion makes it happen at once.
    let motion = window.use_keyed_state("sidebar.recents.motion", cx, |_, cx| {
        RecentsMotion::new(&theme(cx).motion.spring.calm)
    });
    // A zoom or text-size change (a new rem) puts every row in place at once: it moves them all, and is no reorder.
    let rem = window.rem_size();
    let resized = motion.update(cx, |motion, _| {
        motion.rem.replace(rem).is_some_and(|was| was != rem)
    });
    let snap = reduced::is_on(cx) || resized;
    let dt = clock::dt(cx);
    if motion.update(cx, |motion, _| motion.frame(&data.recents, snap, dt)) {
        clock::keep_moving(window, cx);
    }
    let flip = motion.read(cx).flip.clone();
    let recents: Vec<AnyElement> = data
        .recents
        .iter()
        .map(|recent| {
            let row = recent_row(recent, route, window, cx);
            flip::item(flip.clone(), recent.id.clone(), snap, row).into_any_element()
        })
        .collect();
    let leaving: Vec<AnyElement> = motion
        .read(cx)
        .leaving()
        .iter()
        .map(|leaving| leaving_row(leaving, cx))
        .collect();
    let view_all = view_all(window, cx);
    let host = host_menu(
        data,
        focus_handle("sidebar.host", window, cx),
        false,
        pair_pc::remote_only(cx),
        this_name(super::Chrome::of(cx)),
    );
    // The arrows move between the sections, and between Recents (T5.6); Tab still stops at each.
    let sections_list = window
        .use_keyed_state("sidebar.sections.list", cx, |_, cx| cx.focus_handle())
        .read(cx)
        .clone();
    let recents_list = window
        .use_keyed_state("sidebar.recents.list", cx, |_, cx| cx.focus_handle())
        .read(cx)
        .clone();
    let recents_scroll = scroll_handle("sidebar.recents", window, cx);
    let gear = settings_gear(cx);
    let chrome = super::Chrome::of(cx);
    let fullscreen = window.is_fullscreen();
    let theme = theme(cx);
    let colors = palette(cx);
    let spacing = spacing(cx);
    let wordmark = &theme.typography.desktop.wordmark;
    div()
        .w(r(chrome.sidebar(theme)))
        .h_full()
        .flex_none()
        .flex()
        .flex_col()
        .pt(chrome.sidebar_top(theme, fullscreen))
        .px(r(theme.space.s16))
        .pb(r(spacing.sidebar_footer_bottom))
        .child(
            div().pl(r(theme.space.s12)).pr(r(theme.space.s8)).child(
                div()
                    .semantic("sidebar.wordmark", Role::Heading)
                    .aria_label("Tjommie")
                    .font_family(DISPLAY_FAMILY)
                    .font_weight(FontWeight(wordmark.weight))
                    .text_size(r(wordmark.size))
                    .line_height(r(wordmark.line_height))
                    .text_color(hsla(colors.text.primary))
                    .child("Tjommie"),
            ),
        )
        .child(
            arrows(div(), &sections_list)
                .mt(r(theme.space.s28))
                .flex()
                .flex_col()
                .gap(px(spacing.sidebar_nav_gap))
                .children(nav),
        )
        .child(
            div()
                .debug_selector(|| "sidebar.divider".to_owned())
                .mx(r(theme.space.s12))
                .my(r(spacing.sidebar_divider_my))
                .h(px(1.))
                .flex_none()
                .bg(hsla(colors.line.base)),
        )
        .child(
            div()
                .px(r(theme.space.s12))
                .pb(r(theme.space.s6))
                .type_style(&theme.typography.desktop.label)
                .text_color(hsla(colors.text.tertiary))
                .child("Recents"),
        )
        .child(follow_focus(
            &recents_scroll,
            arrows(div(), &recents_list)
                .id("sidebar.recents")
                .track_scroll(&recents_scroll)
                .flex()
                .flex_col()
                .min_h_0()
                .overflow_y_scroll()
                .child(flip::list(
                    flip,
                    div()
                        .relative()
                        .flex()
                        .flex_col()
                        .gap(px(spacing.sidebar_recent_gap))
                        .children(recents)
                        .children(leaving),
                )),
        ))
        .child(view_all)
        .child(
            div()
                .debug_selector(|| "sidebar.foot".to_owned())
                .mt_auto()
                .flex()
                .items_center()
                .gap(r(spacing.sidebar_footer_gap))
                .pt(r(spacing.sidebar_footer_top))
                .pl(r(theme.space.s4))
                // The host button gives way to New agent (`.host-btn`'s min-width: 0): a PC name too long for the space ends
                // with "…" at the button's edge, 8 px clear of New agent (`host_line`).
                .child(div().flex_1().min_w_0().child(host))
                .children(gear.map(|gear| div().flex_none().child(gear)))
                .child(div().flex_none().child(new_agent(chrome))),
        )
        .into_any_element()
}

/// Whether the section that goes `to` shows as selected on `route`: Settings in any section, and Rooms in a room
/// too, as `rail.tsx` kept it for `/room/?id=` (M2 review F7).
fn section_selected(to: &Route, route: &Route) -> bool {
    match (to, route) {
        (Route::Settings(_), Route::Settings(_) | Route::Account { .. })
        | (Route::Rooms, Route::Room(_)) => true,
        (to, route) => to == route,
    }
}

/// plan 0.7.K0.2: fill for the selected sidebar nav and Recents row. Aegis passes `surface.raised` through
/// `glass.selection` (light `#FFFFFF`, dark `#272724`), so Aegis is unchanged while Kiln paints its translucent
/// selection highlight.
pub(super) fn selection_fill(palette: &Palette) -> Rgba {
    palette.glass.selection
}

/// plan 0.7.K0.2: subtle glow behind the needing-attention dot in the sidebar when the theme's `glass.need_glow` has
/// alpha (Kiln); `None` in Aegis, where `need_glow` is fully transparent, so Aegis draws nothing.
pub(super) fn need_glow_shadow(palette: &Palette) -> Option<BoxShadow> {
    (palette.glass.need_glow.a > 0.).then(|| BoxShadow {
        color: hsla(palette.glass.need_glow),
        offset: point(px(0.), px(0.)),
        blur_radius: px(8.),
        spread_radius: px(2.),
        inset: false,
    })
}

/// A sidebar row that goes somewhere: a link and a tab stop, followed by a click, Enter or Space. The selected row sits
/// on a raised card (or Kiln's `glass.selection` fill, plan 0.7.K0.2).
fn link_row(
    id: SharedString,
    label: SharedString,
    selected: bool,
    height: f32,
    on_press: Handler,
    window: &mut Window,
    cx: &mut App,
) -> Semantic<Stateful<Div>> {
    let focus = focus_handle(&id, window, cx);
    let ring = focus_visible(&focus, window);
    let theme = theme(cx);
    let colors = palette(cx);
    let row = div()
        .semantic(id, Role::Link)
        .aria_label(label)
        .aria_selected(selected)
        .track_focus(&focus)
        .relative()
        .flex()
        .items_center()
        .gap(r(theme.space.s12))
        .h(r(height))
        .flex_none()
        .px(r(theme.space.s12))
        .rounded(r(theme.radius.field))
        .cursor_pointer()
        .text_color(hsla(colors.text.primary))
        .map(|row| {
            if selected {
                let fill = selection_fill(colors);
                #[cfg(test)]
                super::paint_glass(|paint| paint.selection = fill);
                row.bg(hsla(fill))
                    .shadow(shadows(&theme.shadow.light.card))
                    .font_weight(FontWeight::SEMIBOLD)
            } else {
                row.hover(|style| style.bg(hsla(colors.state.hover)))
            }
        })
        .when(ring, |row| row.child(focus_ring(theme.radius.field, cx)));
    pressable(row, Some(on_press))
}

fn nav_row(
    key: &str,
    icon: &str,
    label: &'static str,
    selected: bool,
    to: Route,
    window: &mut Window,
    cx: &mut App,
) -> AnyElement {
    let row = link_row(
        format!("sidebar.nav.{key}").into(),
        label.into(),
        selected,
        spacing(cx).sidebar_nav_height,
        Rc::new(move |_, cx| cx.navigate(to.clone())),
        window,
        cx,
    );
    let theme = theme(cx);
    row.type_style(&theme.typography.desktop.nav)
        .child(
            svg()
                .path(format!("icons/i/175/{icon}.svg"))
                .size(r(theme.size.icon))
                .flex_none()
                .text_color(hsla(palette(cx).icon.base)),
        )
        .child(label)
        .into_any_element()
}

/// A Recents row's state mark: a dot (needs you, needs setup, unread) or an icon (limited, paused).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Mark {
    Dot,
    Icon(&'static str),
}

/// A Recents row's mark, and the state a screen reader hears after the name (navigation-shell.html's rows).
pub(super) fn mark(kind: &RecentKind) -> (Option<Mark>, Option<&'static str>) {
    match kind {
        RecentKind::Bot { state, .. } => match state {
            BotState::Waiting => (Some(Mark::Dot), Some("Needs you")),
            BotState::NeedsSetup => (Some(Mark::Dot), Some("Needs setup")),
            BotState::Limited => (Some(Mark::Icon("hourglass")), Some("Limited")),
            BotState::Paused => (Some(Mark::Icon("pause")), Some("Paused")),
            BotState::Working => (None, Some("Working")),
            BotState::Idle => (None, None),
        },
        RecentKind::Room { unread: true } => (Some(Mark::Dot), Some("Unread")),
        RecentKind::Room { unread: false } => (None, None),
    }
}

/// Whether `kind` is an agent waiting on the person (`Waiting` or `NeedsSetup`, the two bot states that [`mark`] gives
/// a dot; plan 0.7.K0.2). Shared with the shell's `glass.frame_need` fill so the sidebar and shell never disagree.
pub(super) fn bot_needs_you(kind: &RecentKind) -> bool {
    matches!(
        kind,
        RecentKind::Bot {
            state: BotState::Waiting | BotState::NeedsSetup,
            ..
        }
    )
}

/// Whether any agent in `recents` is waiting on the person (plan 0.7.K0.2).
pub(super) fn any_needs_you(recents: &[Recent]) -> bool {
    recents.iter().any(|recent| bot_needs_you(&recent.kind))
}

fn recent_row(recent: &Recent, route: &Route, window: &mut Window, cx: &mut App) -> AnyElement {
    let (to, selected) = match recent.kind {
        RecentKind::Bot { .. } => (
            Route::Chat(recent.id.to_string()),
            matches!(route, Route::Chat(id) | Route::BotSettings(id) if *id == recent.id),
        ),
        RecentKind::Room { .. } => (
            Route::Room(recent.id.to_string()),
            matches!(route, Route::Room(id) if *id == recent.id),
        ),
    };
    let (mark, said) = mark(&recent.kind);
    let label: SharedString = match said {
        Some(said) => format!("{}, {said}", recent.name).into(),
        None => recent.name.clone(),
    };
    // An agent's avatar flies from its row into the chat header (motion.html "shared elements").
    let open: Handler = match recent.kind {
        RecentKind::Bot {
            color,
            shape,
            state,
        } => {
            let id = recent.id.clone();
            Rc::new(move |window, cx| {
                let look = (color, shape, Pose::of(state));
                flight::take_off(&id, flight::end("recents", &id), look, window, cx);
                cx.navigate(to.clone());
            })
        }
        RecentKind::Room { .. } => Rc::new(move |_, cx| cx.navigate(to.clone())),
    };
    let row = link_row(
        format!("sidebar.recent.{}", recent.id).into(),
        label,
        selected,
        spacing(cx).sidebar_recent_height,
        open,
        window,
        cx,
    );
    let theme = theme(cx);
    let colors = palette(cx);
    let key = flight::end("recents", &recent.id);
    let hidden = flight::hides(&recent.id, &key, cx);
    row.type_style(&theme.typography.desktop.ui)
        .child(
            div()
                .relative()
                .flex_none()
                .when(hidden, |slot| slot.opacity(0.))
                .child(face(recent, true, cx))
                .child(flight::end_capture(key)),
        )
        .child(
            div()
                .flex_1()
                .min_w_0()
                .truncate()
                .child(recent.name.clone()),
        )
        .when_some(mark, |row, mark| {
            row.child(match mark {
                Mark::Dot => {
                    let glow = need_glow_shadow(colors);
                    #[cfg(test)]
                    if glow.is_some() {
                        super::paint_glass(|paint| paint.need_glow = Some(colors.glass.need_glow));
                    }
                    div()
                        .size(px(8.))
                        .flex_none()
                        .rounded_full()
                        .bg(hsla(colors.accent.marker))
                        .when_some(glow, |dot, shadow| dot.shadow(vec![shadow]))
                        .into_any_element()
                }
                Mark::Icon(icon) => svg()
                    .path(format!("icons/i/175/{icon}.svg"))
                    .size(r(15.))
                    .flex_none()
                    .text_color(hsla(colors.text.tertiary))
                    .into_any_element(),
            })
        })
        .into_any_element()
}

/// A Recents row's face: the agent's avatar, living when `living`, or a room's mark.
fn face(recent: &Recent, living: bool, cx: &App) -> AnyElement {
    let theme = theme(cx);
    match recent.kind {
        RecentKind::Bot {
            color,
            shape,
            state,
        } => BotAvatar::new(color, shape, theme.size.avatar20)
            .pose(Pose::of(state))
            .when(living, |avatar| avatar.living(recent.id.clone()))
            .into_any_element(),
        RecentKind::Room { .. } => div()
            .size(r(theme.size.avatar20))
            .flex_none()
            .flex()
            .items_center()
            .justify_center()
            .child(
                svg()
                    .path("icons/i/175/messages-square.svg")
                    .size(r(theme.size.icon_sm))
                    .text_color(hsla(palette(cx).icon.base)),
            )
            .into_any_element(),
    }
}

/// A row that left Recents, on its way out from where it was: it fades and slides 12 px out in the first 40% of the
/// way (motion.html's collapse), while the rows below close its gap. It is no link any more: nothing reaches it.
fn leaving_row(leaving: &Leaving, cx: &App) -> AnyElement {
    let theme = theme(cx);
    let colors = palette(cx);
    let gone = ((1. - leaving.left.value) / 0.4).clamp(0., 1.);
    div()
        .absolute()
        .left(px(leaving.at.x - 12. * gone))
        .top(px(leaving.at.y))
        .w_full()
        .h(r(spacing(cx).sidebar_recent_height))
        .opacity(1. - gone)
        .flex()
        .items_center()
        .gap(r(theme.space.s12))
        .px(r(theme.space.s12))
        .type_style(&theme.typography.desktop.ui)
        .text_color(hsla(colors.text.primary))
        .child(face(&leaving.recent, false, cx))
        .child(
            div()
                .flex_1()
                .min_w_0()
                .truncate()
                .child(leaving.recent.name.clone()),
        )
        .into_any_element()
}

fn view_all(window: &mut Window, cx: &mut App) -> AnyElement {
    let focus = focus_handle("sidebar.view_all", window, cx);
    let ring = focus_visible(&focus, window);
    let theme = theme(cx);
    let colors = palette(cx);
    let link = div()
        .semantic("sidebar.view_all", Role::Link)
        .aria_label("View all")
        .track_focus(&focus)
        .relative()
        .self_start()
        .flex()
        .flex_none()
        .items_center()
        .gap(r(theme.space.s4))
        .h(r(32.))
        .px(r(theme.space.s12))
        .rounded(r(theme.radius.field))
        .cursor_pointer()
        .type_style(&theme.typography.desktop.ui)
        .text_color(hsla(colors.text.secondary))
        .hover(|style| style.bg(hsla(colors.state.hover)))
        .child("View all")
        .child(
            svg()
                .path("icons/i/175/chevron-right.svg")
                .size(r(15.))
                .text_color(hsla(colors.text.secondary)),
        )
        .when(ring, |link| link.child(focus_ring(theme.radius.field, cx)));
    pressable(link, Some(Rc::new(|_, cx| cx.navigate(Route::Agents)))).into_any_element()
}

/// A row of the host list (`hostRows`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct HostRow {
    pub value: SharedString,
    pub label: SharedString,
    pub status: Option<&'static str>,
}

/// What the device's own Tjommie is called in the host list: "This Mac" on a Mac (plan M3 L2), "This PC" on Windows. It
/// shows only where the device runs a Tjommie of its own, which a Mac does once it has found its daemon.
fn this_name(chrome: super::Chrome) -> &'static str {
    match chrome {
        super::Chrome::Mac => "This Mac",
        super::Chrome::Windows => "This PC",
    }
}

/// The host list: This PC (This Mac, on a Mac), then the saved PCs. Only the PC in use has a known state; the others
/// aren't connected. A device that reaches only saved PCs (`remote_only`) has no This PC to go back to.
pub(super) fn host_rows(
    saved: &[SavedHost],
    current: Option<&str>,
    connection: &Connection,
    remote_only: bool,
    this_name: &'static str,
) -> Vec<HostRow> {
    let status = |id: &str| -> &'static str {
        if current != Some(id) {
            return "Not connected";
        }
        match connection {
            Connection::Ready => "Connected",
            Connection::Connecting | Connection::Reconnecting => "Connecting",
            Connection::Offline { .. } => "Offline",
            _ => "Not connected",
        }
    };
    let this_pc = (!remote_only).then(|| HostRow {
        value: THIS_PC.into(),
        label: this_name.into(),
        status: None,
    });
    this_pc
        .into_iter()
        .chain(saved.iter().map(|host| HostRow {
            value: host.id.clone(),
            label: host.name.clone(),
            status: Some(status(&host.id)),
        }))
        .collect()
}

/// What picking `value` in the host list asks for (`chooseHost`). The PC in use is left alone, so its link isn't
/// dropped.
pub(super) fn choose_host(value: &str, current: Option<&str>) -> Option<Command> {
    if value == current.unwrap_or(THIS_PC) {
        None
    } else if value == THIS_PC {
        Some(Command::ConnectLocal)
    } else {
        Some(Command::ConnectRemote(value.to_owned().into()))
    }
}

/// The host button (`HostSwitcher`): its accessible name, the PC's name, and its face: the account's initial on This
/// PC, a monitor on another PC (`None`), since the window is somewhere else. A device that reaches only saved PCs names
/// the PC it is on, or that it has none yet.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct HostButton {
    pub label: SharedString,
    pub name: SharedString,
    pub initial: Option<SharedString>,
}

pub(super) fn host_button(
    data: &ShellData,
    remote_only: bool,
    this_name: &'static str,
) -> HostButton {
    let name: SharedString = match &data.host {
        None if remote_only => "No PC yet".into(),
        None => this_name.into(),
        Some(id) => data
            .saved
            .iter()
            .find(|host| host.id == *id)
            .map_or_else(|| "Another PC".into(), |host| host.name.clone()),
    };
    HostButton {
        label: format!("Switch PC, now on {name}").into(),
        // A Mac's window may know no account initial yet: its face is then the monitor, as on another PC.
        initial: (data.host.is_none() && !remote_only && !data.initial.is_empty())
            .then(|| data.initial.clone()),
        name,
    }
}

/// The host button's menu. The button is a tab stop: Enter or Space opens the menu (T5.6). `compact`: the rail's, its
/// face alone. `remote_only`: the list of a device that reaches only saved PCs (`host_rows`), with Forget for each.
fn host_menu(
    data: &ShellData,
    focus: FocusHandle,
    compact: bool,
    remote_only: bool,
    this_name: &'static str,
) -> Menu {
    let button = host_button(data, remote_only, this_name);
    let via = data.via.clone();
    let current: Option<SharedString> = data.host.clone();
    let on = current.clone().unwrap_or_else(|| THIS_PC.into());
    let menu = Menu::new("sidebar.host.menu", move |open, window, cx| {
        host_trigger(button, via, open, &focus, compact, window, cx)
    })
    .anchor(gpui::Anchor::BottomLeft)
    .offset(px(8.));
    let menu = host_rows(
        &data.saved,
        data.host.as_deref(),
        &data.connection,
        remote_only,
        this_name,
    )
    .into_iter()
    .fold(menu, |menu, row| {
        let picked = row.value.clone();
        let current = current.clone();
        let item = MenuItem::new(
            format!("host.{}", row.value),
            row.label,
            move |window, cx| {
                if let Some(command) = choose_host(&picked, current.as_deref()) {
                    ShellData::command(command, window, cx);
                }
            },
        )
        .icon("monitor")
        .checked(row.value == on);
        menu.item(match row.status {
            Some(status) => item.detail(status),
            None => item,
        })
    });
    if !remote_only {
        return menu.rule().item(
            MenuItem::new(
                "host.connect",
                "Connect to another computer\u{2026}",
                |window, cx| ShellData::command(Command::ConnectAnother, window, cx),
            )
            .icon("plus"),
        );
    }
    // With no PC yet the list above is empty: no rule under nothing (M1.7 review M2).
    let menu = if data.saved.is_empty() {
        menu
    } else {
        menu.rule()
    };
    let menu = data.saved.iter().fold(menu, |menu, host| {
        let (id, name) = (host.id.clone(), host.name.clone());
        menu.item(
            MenuItem::new(
                format!("host.forget.{id}"),
                format!("Forget {name}\u{2026}"),
                move |window, cx| pair_pc::open_forget(id.clone(), name.clone(), window, cx),
            )
            .icon("trash-2"),
        )
    });
    menu.item(
        MenuItem::new(
            "host.connect",
            "Pair with another PC\u{2026}",
            |window, cx| ShellData::command(Command::ConnectAnother, window, cx),
        )
        .icon("plus"),
    )
    .rule()
    .note_with_id("host.this-mac", THIS_MAC)
}

/// New agent at the sidebar's foot: the pill on Windows; on a Mac, whose sidebar is narrower, the rail's icon button (its
/// accessible name "New agent"), so a PC's name beside it shows whole (pre-0.7.0 review I1).
fn new_agent(chrome: super::Chrome) -> AnyElement {
    match chrome {
        super::Chrome::Mac => {
            crate::ui::primitives::button::IconButton::new("sidebar.new", "plus", "New agent")
                .variant(crate::ui::primitives::button::IconVariant::Dark)
                .bold()
                .on_press(|_, cx| cx.navigate(Route::NewBot))
                .into_any_element()
        }
        super::Chrome::Windows => Pill::new("sidebar.new", "New agent")
            .variant(PillVariant::Primary)
            .tight()
            .icon("plus")
            .on_press(|_, cx| cx.navigate(Route::NewBot))
            .into_any_element(),
    }
}

/// A line of the host button's text (the PC's name, or how it is reached): shortened with "…" when the foot is short of
/// room, and clipped to its box, so it never paints under New agent beside it. Without it, a name wider than its share of
/// the foot ran on past the host's edge, under the pill (a six-letter name on a Mac's 264 px sidebar; on Windows too, by a little less).
fn host_line(style: &crate::theme::TextStyle, color: gpui::Rgba) -> gpui::Div {
    div()
        .min_w_0()
        .truncate()
        .type_style(style)
        .text_color(hsla(color))
}

fn host_trigger(
    button: HostButton,
    via: Option<SharedString>,
    open: bool,
    focus: &FocusHandle,
    compact: bool,
    window: &Window,
    cx: &App,
) -> AnyElement {
    let ring = focus_visible(focus, window);
    let theme = theme(cx);
    let colors = palette(cx);
    let face = div()
        .size(r(36.))
        .flex_none()
        .flex()
        .items_center()
        .justify_center()
        .rounded_full()
        .bg(hsla(colors.surface.raised))
        .shadow(shadows(&theme.shadow.light.card))
        .type_style(&theme.typography.desktop.ui_strong)
        .text_color(hsla(colors.text.primary))
        .map(|face| match button.initial {
            Some(initial) => face.child(initial),
            None => face.child(
                svg()
                    .path("icons/i/175/monitor.svg")
                    .size(r(theme.size.icon_sm))
                    .text_color(hsla(colors.icon.base)),
            ),
        });
    div()
        .semantic("sidebar.host", Role::Button)
        .aria_label(button.label)
        .aria_expanded(open)
        .track_focus(focus)
        .relative()
        .when(ring, |host| host.child(focus_ring(theme.radius.pill, cx)))
        .flex()
        .items_center()
        .gap(r(theme.space.s10))
        .min_w_0()
        .p(r(theme.space.s4))
        // The name may run to the button's own edge, where it is clipped: one that fits beside New agent shows whole
        // (pre-0.7.0 review I1: an inner right padding cut Windows' "This PC" short).
        .when(!compact, |host| host.pr_0())
        .rounded_full()
        .cursor_pointer()
        .when(open, |host| host.bg(hsla(colors.state.hover)))
        .hover(|style| style.bg(hsla(colors.state.hover)))
        .child(face)
        // In the rail the face alone: its name is the button's accessible name.
        .when(!compact, |host| {
            host.child(
                div()
                    .flex()
                    .flex_col()
                    .min_w_0()
                    .child(
                        host_line(&theme.typography.desktop.ui_strong, colors.text.primary)
                            .debug_selector(|| "sidebar.host.name".into())
                            .child(button.name),
                    )
                    .when_some(via, |lines, via| {
                        lines.child(
                            host_line(&theme.typography.desktop.meta, colors.text.tertiary)
                                .child(via),
                        )
                    }),
            )
        })
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;
    use protocol::model::{BotColor, BotShape};

    const HOME: &str = "5b0e2c8e-6f1a-4c55-9a43-2f0d7b1e9c11";
    const WORK: &str = "9c4f6b1d-2a7e-4e3b-8d55-0f6a1c2b3d4e";

    fn room(id: &str) -> Recent {
        Recent {
            id: id.to_owned().into(),
            name: id.to_owned().into(),
            kind: RecentKind::Room { unread: false },
        }
    }

    /// The list's prepaint, as the frame lays the rows out.
    fn lay_out(motion: &RecentsMotion, rows: &[(&str, f32)]) {
        for (id, y) in rows {
            motion
                .flip
                .borrow_mut()
                .place(&(*id).to_owned().into(), gpui::point(0., *y), false);
        }
    }

    fn calm() -> crate::theme::Spring {
        crate::theme::Theme::aegis().unwrap().motion.spring.calm
    }

    #[test]
    fn a_row_that_leaves_fades_out_from_where_it_was() {
        let mut motion = RecentsMotion::new(&calm());
        let (launch, scout) = (room("launch"), room("scout"));
        motion.frame(&[launch.clone(), scout.clone()], false, 0.016);
        lay_out(&motion, &[("launch", 0.), ("scout", 37.)]);
        assert!(
            motion.frame(std::slice::from_ref(&launch), false, 0.016),
            "Scout left: something moves"
        );
        let leaving = motion.leaving();
        assert_eq!(leaving.len(), 1);
        assert_eq!(leaving[0].recent.id, scout.id);
        assert_eq!(
            leaving[0].at,
            gpui::point(0., 37.),
            "it fades out from where it was painted"
        );
        lay_out(&motion, &[("launch", 0.)]);
        let mut frames = 0;
        while motion.frame(std::slice::from_ref(&launch), false, 0.016) {
            lay_out(&motion, &[("launch", 0.)]);
            frames += 1;
            assert!(frames < 200, "it ends");
        }
        assert!(motion.leaving().is_empty(), "then it is gone");
        assert!(frames > 5, "over several frames, not at once: {frames}");
    }

    #[test]
    fn under_reduced_motion_a_row_leaves_at_once_and_a_returning_row_stops_leaving() {
        let mut motion = RecentsMotion::new(&calm());
        let (launch, scout) = (room("launch"), room("scout"));
        motion.frame(&[launch.clone(), scout.clone()], true, 0.016);
        lay_out(&motion, &[("launch", 0.), ("scout", 37.)]);
        assert!(
            !motion.frame(std::slice::from_ref(&launch), true, 0.016),
            "reduced: nothing moves"
        );
        assert!(motion.leaving().is_empty(), "it is gone at once");

        let mut motion = RecentsMotion::new(&calm());
        motion.frame(&[launch.clone(), scout.clone()], false, 0.016);
        lay_out(&motion, &[("launch", 0.), ("scout", 37.)]);
        motion.frame(std::slice::from_ref(&launch), false, 0.016);
        assert_eq!(motion.leaving().len(), 1);
        motion.frame(&[launch.clone(), scout.clone()], false, 0.016);
        assert!(
            motion.leaving().is_empty(),
            "back before it was gone: it is a row again, not a ghost"
        );
    }

    /// On a Mac, New agent painted over the PC's name at the sidebar's foot. Now a name that fits beside New agent (up to
    /// the host button's own edge) shows whole, a longer one ends with "…" at that edge, and nothing paints under New agent.
    /// On a Mac New agent is the icon button, so a typical name fits (pre-0.7.0 review I1). Names are invented. GPUI's test
    /// text system measures every character 0.6 em (8.4 px): "Lab 4" (42 px) fits Windows' 44 only if nothing clips it
    /// short of the edge, and "Garage" (50.4) and "Studio Mac 2" (100.8) fit a Mac's foot only beside the icon button.
    #[gpui::test]
    fn the_pcs_name_shows_whole_where_it_fits_and_never_runs_under_new_agent(
        cx: &mut gpui::TestAppContext,
    ) {
        use crate::ui::shell::Chrome::{Mac, Windows};
        let long = "The studio workstation upstairs";
        for (chrome, name, fits) in [
            (Windows, Some("Lab 4"), Some(true)),
            // "This PC": 58.8 px in the test's metric, more than the room beside the pill; Archivo's is narrower and fits.
            (Windows, None, None),
            (Windows, Some(long), Some(false)),
            (Mac, Some("Garage"), Some(true)),
            (Mac, Some("Studio Mac 2"), Some(true)),
            (Mac, Some(long), Some(false)),
        ] {
            foot_shows_the_name(cx, chrome, name, fits);
        }
    }

    /// The foot of `chrome`'s sidebar with `name` saved and on (none: This PC), measured: the name's line, the room up to
    /// the host button's edge, where it paints, and New agent. `fits` says whether the name should fit that room.
    fn foot_shows_the_name(
        cx: &mut gpui::TestAppContext,
        chrome: crate::ui::shell::Chrome,
        name: Option<&'static str>,
        fits: Option<bool>,
    ) {
        use crate::ui::testing::{draw, node};
        cx.update(|cx| {
            cx.set_global(chrome);
            cx.set_global(ShellData {
                connection: Connection::Ready,
                host: name.map(|_| HOME.into()),
                saved: name
                    .map(|name| {
                        vec![SavedHost {
                            id: HOME.into(),
                            name: name.into(),
                        }]
                    })
                    .unwrap_or_default(),
                ..ShellData::default()
            });
            cx.set_global(pair_pc::Pairing {
                remote_only: chrome == crate::ui::shell::Chrome::Mac,
                ..pair_pc::Pairing::default()
            });
        });
        let cx = crate::ui::primitives::test_window(cx, |window, cx| {
            let data = cx.global::<ShellData>().clone();
            sidebar(&Route::Agents, &data, window, cx)
        });
        draw(cx);
        let shown = name.unwrap_or("This PC");
        let host = node("sidebar.host").expect("the host button").bounds;
        let new = node("sidebar.new").expect("New agent").bounds;
        let line = cx
            .debug_bounds("sidebar.host.name")
            .expect("the name's line");
        let (x, width) = (f32::from(line.origin.x), f32::from(line.size.width));
        let host_end = host.x + host.width;
        // How wide the name is when nothing shortens it, in the line's own type.
        let natural = cx.update(|window, cx| {
            let style = &crate::ui::style::theme(cx).typography.desktop.ui_strong;
            let font = gpui::Font {
                weight: gpui::FontWeight(style.weight),
                ..gpui::font(crate::ui::style::family(style.font))
            };
            let run = gpui::TextRun {
                len: shown.len(),
                font,
                color: gpui::black(),
                background_color: None,
                underline: None,
                strikethrough: None,
            };
            f32::from(
                window
                    .text_system()
                    .shape_line(shown.into(), px(style.size), &[run], None)
                    .width,
            )
        });
        // A line that clips paints within its box; one that doesn't paints all of its text.
        let mut probe = cx.update(|_, cx| {
            let theme = crate::ui::style::theme(cx);
            host_line(
                &theme.typography.desktop.ui_strong,
                palette(cx).text.primary,
            )
        });
        let clips = gpui::Styled::style(&mut probe).overflow.x == Some(gpui::Overflow::Hidden);
        let painted_end = if clips {
            x + width
        } else {
            x + width.max(natural)
        };
        let room = host_end - x;
        let case =
            format!("{chrome:?} {shown:?} (natural {natural}, room {room}, line {x} + {width})");
        assert!(
            host_end + 8. <= new.x + 0.5,
            "{case}: the host ends 8 px before New agent {new:?}"
        );
        assert!(
            painted_end <= host_end + 0.5,
            "{case}: the name paints to {painted_end}, past its button's edge {host_end}"
        );
        if natural <= room {
            assert!(width + 0.5 >= natural, "{case}: it fits, so it shows whole");
        }
        if let Some(fits) = fits {
            assert_eq!(natural <= room, fits, "{case}: fits beside New agent");
        }
    }

    fn hosts() -> Vec<SavedHost> {
        vec![
            SavedHost {
                id: HOME.into(),
                name: "Home PC".into(),
            },
            SavedHost {
                id: WORK.into(),
                name: "Work PC".into(),
            },
        ]
    }

    fn row(value: &str, label: &str, status: Option<&'static str>) -> HostRow {
        HostRow {
            value: value.to_owned().into(),
            label: label.to_owned().into(),
            status,
        }
    }

    #[test]
    fn lists_this_pc_first_then_each_saved_pc_with_how_its_doing() {
        assert_eq!(
            host_rows(&hosts(), None, &Connection::Ready, false, "This PC"),
            [
                row(THIS_PC, "This PC", None),
                row(HOME, "Home PC", Some("Not connected")),
                row(WORK, "Work PC", Some("Not connected")),
            ]
        );
    }

    #[test]
    fn gives_the_pc_in_use_the_connections_state_and_the_others_not_connected() {
        let status = |connection: Connection| {
            host_rows(&hosts(), Some(HOME), &connection, false, "This PC")[1].status
        };
        assert_eq!(status(Connection::Ready), Some("Connected"));
        assert_eq!(status(Connection::Connecting), Some("Connecting"));
        assert_eq!(status(Connection::Reconnecting), Some("Connecting"));
        for reason in [
            super::super::data::OfflineReason::HostOffline,
            super::super::data::OfflineReason::Unreachable,
        ] {
            assert_eq!(status(Connection::Offline { reason }), Some("Offline"));
        }
        assert_eq!(status(Connection::Removed), Some("Not connected"));
        assert_eq!(
            host_rows(&hosts(), Some(HOME), &Connection::Ready, false, "This PC")[2].status,
            Some("Not connected")
        );
    }

    #[test]
    fn connects_to_the_saved_pc_picked() {
        assert_eq!(
            choose_host(WORK, Some(HOME)),
            Some(Command::ConnectRemote(WORK.into()))
        );
    }

    #[test]
    fn goes_back_to_this_pcs_own_tjommie_on_this_pc() {
        assert_eq!(
            choose_host(THIS_PC, Some(HOME)),
            Some(Command::ConnectLocal)
        );
    }

    #[test]
    fn leaves_the_pc_in_use_alone_when_its_picked_again() {
        assert_eq!(choose_host(HOME, Some(HOME)), None);
        assert_eq!(choose_host(THIS_PC, None), None);
    }

    #[test]
    fn is_the_avatar_on_this_pc_with_the_accounts_initial() {
        let data = ShellData {
            initial: "T".into(),
            saved: hosts(),
            ..ShellData::default()
        };
        assert_eq!(
            host_button(&data, false, "This PC"),
            HostButton {
                label: "Switch PC, now on This PC".into(),
                name: "This PC".into(),
                initial: Some("T".into()),
            }
        );
    }

    #[test]
    fn shows_the_pcs_name_in_the_button_while_on_another_pc() {
        let data = ShellData {
            initial: "T".into(),
            host: Some(HOME.into()),
            saved: hosts(),
            ..ShellData::default()
        };
        assert_eq!(
            host_button(&data, false, "This PC"),
            HostButton {
                label: "Switch PC, now on Home PC".into(),
                name: "Home PC".into(),
                initial: None,
            }
        );
        assert_eq!(host_button(&data, true, "This PC").name, "Home PC");
    }

    /// macOS plan M1.7: a device that reaches only saved PCs lists them without This PC, and its button names the PC it
    /// is on, or that it has none yet.
    #[test]
    fn a_device_that_reaches_only_saved_pcs_lists_no_this_pc() {
        assert_eq!(
            host_rows(&hosts(), Some(HOME), &Connection::Ready, true, "This PC"),
            [
                row(HOME, "Home PC", Some("Connected")),
                row(WORK, "Work PC", Some("Not connected")),
            ]
        );
        let none = ShellData {
            initial: "T".into(),
            connection: Connection::Outside,
            ..ShellData::default()
        };
        assert_eq!(
            host_button(&none, true, "This PC"),
            HostButton {
                label: "Switch PC, now on No PC yet".into(),
                name: "No PC yet".into(),
                initial: None,
            }
        );
    }

    #[gpui::test]
    fn the_host_list_of_a_mac_offers_its_pcs_forget_and_pairing_but_no_this_pc(
        cx: &mut gpui::TestAppContext,
    ) {
        use crate::ui::testing::{click, node, text};
        cx.update(|cx| {
            cx.set_global(ShellData {
                connection: Connection::Ready,
                host: Some(HOME.into()),
                saved: hosts(),
                ..ShellData::default()
            });
            cx.set_global(pair_pc::Pairing {
                remote_only: true,
                ..pair_pc::Pairing::default()
            });
        });
        let cx = crate::ui::primitives::test_window(cx, |window, cx| {
            let data = cx.global::<ShellData>().clone();
            sidebar(&Route::Agents, &data, window, cx)
        });
        assert_eq!(text("sidebar.host"), "Switch PC, now on Home PC");
        click(cx, "sidebar.host");
        assert!(node("host.this-pc").is_none(), "no This PC to connect to");
        assert!(node(&format!("host.{HOME}")).is_some());
        assert!(node(&format!("host.{WORK}")).is_some());
        assert_eq!(
            text(&format!("host.forget.{HOME}")),
            "Forget Home PC\u{2026}"
        );
        assert_eq!(text("host.connect"), "Pair with another PC\u{2026}");
        assert_eq!(
            text("host.this-mac"),
            THIS_MAC,
            "says why there's no This Mac"
        );
    }

    /// M1.7 review I3: a device with its own Tjommie lists This PC and says nothing of a Mac.
    #[gpui::test]
    fn the_host_list_of_a_pc_has_this_pc_and_no_mac_note(cx: &mut gpui::TestAppContext) {
        use crate::ui::testing::{click, node};
        cx.update(|cx| {
            cx.set_global(ShellData {
                connection: Connection::Ready,
                saved: hosts(),
                ..ShellData::default()
            });
            cx.set_global(pair_pc::Pairing::default());
        });
        let cx = crate::ui::primitives::test_window(cx, |window, cx| {
            let data = cx.global::<ShellData>().clone();
            sidebar(&Route::Agents, &data, window, cx)
        });
        click(cx, "sidebar.host");
        assert!(node("host.this-pc").is_some());
        assert!(node("host.this-mac").is_none());
    }

    /// Plan M3 L2: a Mac that runs its own daemon lists This Mac first, then its paired PCs, and its button names it.
    /// A PC's list is as it was.
    #[gpui::test]
    fn the_host_list_of_a_mac_with_its_own_daemon_lists_this_mac_first(
        cx: &mut gpui::TestAppContext,
    ) {
        use crate::ui::testing::{click, node, text};
        cx.update(|cx| {
            cx.set_global(super::super::Chrome::Mac);
            cx.set_global(ShellData {
                connection: Connection::Ready,
                saved: hosts(),
                ..ShellData::default()
            });
            cx.set_global(pair_pc::Pairing::default());
        });
        let cx = crate::ui::primitives::test_window(cx, |window, cx| {
            let data = cx.global::<ShellData>().clone();
            sidebar(&Route::Agents, &data, window, cx)
        });
        assert_eq!(text("sidebar.host"), "Switch PC, now on This Mac");
        click(cx, "sidebar.host");
        assert_eq!(text("host.this-pc"), "This Mac");
        assert!(
            node(&format!("host.{HOME}")).is_some(),
            "its paired PCs follow"
        );
        assert!(
            node("host.this-mac").is_none(),
            "no local-agents-later note"
        );
    }

    #[test]
    fn this_mac_is_the_macs_own_name_and_this_pc_windows() {
        assert_eq!(this_name(super::super::Chrome::Mac), "This Mac");
        assert_eq!(this_name(super::super::Chrome::Windows), "This PC");
        assert_eq!(
            host_rows(&hosts(), None, &Connection::Ready, false, "This Mac")[0].label,
            "This Mac"
        );
    }

    /// Forget is asked first; only the confirm forgets.
    #[gpui::test]
    fn forgetting_a_pc_from_the_host_list_is_confirmed_first(cx: &mut gpui::TestAppContext) {
        use crate::ui::testing::{click, node};
        let sent: Rc<RefCell<Vec<String>>> = Rc::default();
        let noted = sent.clone();
        cx.update(|cx| {
            cx.set_global(ShellData {
                connection: Connection::Ready,
                host: Some(HOME.into()),
                saved: hosts(),
                ..ShellData::default()
            });
            cx.set_global(pair_pc::Pairing {
                remote_only: true,
                forget: Some(Rc::new(move |id| {
                    noted.borrow_mut().push(id);
                    Box::pin(std::future::ready(Ok(())))
                })),
                ..pair_pc::Pairing::default()
            });
        });
        let cx = crate::ui::primitives::test_window(cx, |window, cx| {
            let data = cx.global::<ShellData>().clone();
            sidebar(&Route::Agents, &data, window, cx)
        });
        click(cx, "sidebar.host");
        click(cx, "host.forget.5b0e2c8e-6f1a-4c55-9a43-2f0d7b1e9c11");
        assert!(node("dialog.confirm").is_some(), "asked first");
        assert!(sent.borrow().is_empty());
        click(cx, "dialog.confirm");
        assert_eq!(sent.borrow().as_slice(), [HOME]);
    }

    #[test]
    fn rooms_stays_selected_in_a_room() {
        assert!(section_selected(&Route::Rooms, &Route::Rooms));
        assert!(section_selected(
            &Route::Rooms,
            &Route::Room("launch-crew".into())
        ));
        assert!(section_selected(
            &Route::Settings(Section::General),
            &Route::Settings(Section::Devices)
        ));
        assert!(!section_selected(
            &Route::Agents,
            &Route::Chat("forge".into())
        ));
        assert!(!section_selected(&Route::Rooms, &Route::Agents));
    }

    #[test]
    fn marks_follow_the_design() {
        let bot = |state| RecentKind::Bot {
            color: BotColor::Blue,
            shape: BotShape::Hexagon,
            state,
        };
        assert_eq!(
            mark(&bot(BotState::Waiting)),
            (Some(Mark::Dot), Some("Needs you"))
        );
        assert_eq!(
            mark(&bot(BotState::NeedsSetup)),
            (Some(Mark::Dot), Some("Needs setup"))
        );
        assert_eq!(
            mark(&bot(BotState::Limited)),
            (Some(Mark::Icon("hourglass")), Some("Limited"))
        );
        assert_eq!(
            mark(&bot(BotState::Paused)),
            (Some(Mark::Icon("pause")), Some("Paused"))
        );
        assert_eq!(mark(&bot(BotState::Working)), (None, Some("Working")));
        assert_eq!(mark(&bot(BotState::Idle)), (None, None));
        assert_eq!(
            mark(&RecentKind::Room { unread: true }),
            (Some(Mark::Dot), Some("Unread"))
        );
        assert_eq!(mark(&RecentKind::Room { unread: false }), (None, None));
    }

    #[test]
    fn any_needs_you_matches_waiting_and_needs_setup_agents_only() {
        let bot = |id: &str, state| Recent {
            id: id.to_owned().into(),
            name: id.to_owned().into(),
            kind: RecentKind::Bot {
                color: BotColor::Blue,
                shape: BotShape::Hexagon,
                state,
            },
        };
        let unread_room = Recent {
            id: "launch".into(),
            name: "Launch".into(),
            kind: RecentKind::Room { unread: true },
        };
        assert!(!any_needs_you(&[]));
        assert!(any_needs_you(&[bot("forge", BotState::Waiting)]));
        assert!(any_needs_you(&[bot("setup", BotState::NeedsSetup)]));
        assert!(any_needs_you(&[
            bot("idle", BotState::Idle),
            bot("forge", BotState::Waiting),
        ]));
        assert!(!any_needs_you(&[
            bot("idle", BotState::Idle),
            bot("work", BotState::Working),
            bot("limit", BotState::Limited),
            bot("pause", BotState::Paused),
            unread_room,
            room("quiet"),
        ]));
    }

    #[test]
    fn glass_selection_and_need_glow_follow_the_theme() {
        let aegis = crate::theme::Theme::aegis().unwrap();
        for palette in [&aegis.color.light, &aegis.color.dark] {
            assert_eq!(selection_fill(palette), palette.surface.raised);
            assert!(need_glow_shadow(palette).is_none());
        }
        let kiln = crate::theme::Theme::kiln().unwrap();
        for palette in [&kiln.color.light, &kiln.color.dark] {
            assert_eq!(selection_fill(palette), palette.glass.selection);
            let glow = need_glow_shadow(palette).expect("Kiln draws need_glow");
            assert_eq!(glow.color, hsla(palette.glass.need_glow));
        }
    }

    /// plan 0.7.K0.2: selected sidebar nav and Recents rows paint `glass.selection` and the needing-attention dot
    /// paints `glass.need_glow` in Kiln, while Aegis keeps its exact 0.7.0 colours and draws no glow.
    #[gpui::test]
    fn selected_sidebar_row_and_need_dot_paint_kiln_glass_and_leave_aegis_unchanged(
        cx: &mut gpui::TestAppContext,
    ) {
        use crate::ui::testing::draw;
        let waiting = Recent {
            id: "bot-1".into(),
            name: "Forge".into(),
            kind: RecentKind::Bot {
                color: BotColor::Blue,
                shape: BotShape::Hexagon,
                state: BotState::Waiting,
            },
        };
        let kiln = crate::theme::Theme::kiln().unwrap();
        let aegis = crate::theme::Theme::aegis().unwrap();
        cx.update(|cx| {
            cx.set_global(super::super::Chrome::Mac);
            cx.set_global(ShellData {
                connection: Connection::Ready,
                recents: vec![waiting],
                ..ShellData::default()
            });
            cx.navigate(Route::Agents);
        });
        let cx = crate::ui::primitives::test_window(cx, |window, cx| {
            let data = cx.global::<ShellData>().clone();
            let route = super::super::route::current(cx);
            sidebar(&route, &data, window, cx)
        });

        // Kiln with selected nav row (Agents) and a Waiting bot.
        cx.update(|_, cx| cx.set_global(kiln.clone()));
        draw(cx);
        let paint = super::super::glass_paint();
        assert_eq!(paint.selection, kiln.color.light.glass.selection);
        assert_eq!(paint.need_glow, Some(kiln.color.light.glass.need_glow));

        // Kiln with selected Recents row (Forge's chat).
        cx.update(|_, cx| cx.navigate(Route::Chat("bot-1".into())));
        draw(cx);
        let paint = super::super::glass_paint();
        assert_eq!(paint.selection, kiln.color.light.glass.selection);
        assert_eq!(paint.need_glow, Some(kiln.color.light.glass.need_glow));

        // Aegis resolves to exact 0.7.0 colours (surface.raised and no glow).
        cx.update(|_, cx| cx.set_global(aegis.clone()));
        draw(cx);
        let paint = super::super::glass_paint();
        assert_eq!(paint.selection, aegis.color.light.surface.raised);
        assert_eq!(paint.need_glow, None);
    }

    struct WantSidebarSpacing {
        nav_h: f32,
        nav_gap: f32,
        divider_my: f32,
        recent_h: f32,
        recent_gap: f32,
        footer_top: f32,
        footer_gap: f32,
        footer_bottom: f32,
    }

    /// Plan 0.7.P2: sidebar spacing under Chrome::Windows keeps 0.7.0 layout geometry unchanged in both comfortable
    /// and compact density.
    #[gpui::test]
    fn sidebar_spacing_windows_keeps_today_geometry_unchanged(cx: &mut gpui::TestAppContext) {
        use crate::ui::shell::Chrome::Windows;
        use desktop_host::device_settings::Density;

        for density in [Density::Comfortable, Density::Compact] {
            check_sidebar_spacing(
                cx,
                Windows,
                density,
                WantSidebarSpacing {
                    nav_h: 40.,
                    nav_gap: 2.,
                    divider_my: 16.,
                    recent_h: 36.,
                    recent_gap: 1.,
                    footer_top: 8.,
                    footer_gap: 8.,
                    footer_bottom: 16.,
                },
            );
        }
    }

    /// Plan 0.7.P2: sidebar spacing under Chrome::Mac comfortable profile matches the approved plan §5 values.
    #[gpui::test]
    fn sidebar_spacing_mac_comfortable_applies_new_values(cx: &mut gpui::TestAppContext) {
        use crate::ui::shell::Chrome::Mac;
        use desktop_host::device_settings::Density;

        check_sidebar_spacing(
            cx,
            Mac,
            Density::Comfortable,
            WantSidebarSpacing {
                nav_h: 40.,
                nav_gap: 4.,
                divider_my: 18.,
                recent_h: 38.,
                recent_gap: 3.,
                footer_top: 14.,
                footer_gap: 10.,
                footer_bottom: 16.,
            },
        );
    }

    /// Plan 0.7.P2: sidebar spacing under Chrome::Mac compact profile matches the approved tighter plan §5 values.
    #[gpui::test]
    fn sidebar_spacing_mac_compact_applies_tighter_values(cx: &mut gpui::TestAppContext) {
        use crate::ui::shell::Chrome::Mac;
        use desktop_host::device_settings::Density;

        check_sidebar_spacing(
            cx,
            Mac,
            Density::Compact,
            WantSidebarSpacing {
                nav_h: 36.,
                nav_gap: 2.,
                divider_my: 12.,
                recent_h: 34.,
                recent_gap: 1.,
                footer_top: 10.,
                footer_gap: 8.,
                footer_bottom: 12.,
            },
        );
    }

    fn check_sidebar_spacing(
        cx: &mut gpui::TestAppContext,
        chrome: crate::ui::shell::Chrome,
        density: desktop_host::device_settings::Density,
        want: WantSidebarSpacing,
    ) {
        use crate::ui::style::Appearance;
        use crate::ui::testing::{draw, node};

        cx.update(|cx| {
            cx.set_global(chrome);
            cx.set_global(Appearance {
                density,
                ..Default::default()
            });
            cx.set_global(ShellData {
                connection: Connection::Ready,
                host: Some(HOME.into()),
                saved: vec![SavedHost {
                    id: HOME.into(),
                    name: "The studio workstation upstairs".into(),
                }],
                recents: vec![
                    Recent {
                        id: "bot-1".into(),
                        name: "Bot 1".into(),
                        kind: RecentKind::Bot {
                            color: BotColor::Blue,
                            shape: BotShape::Hexagon,
                            state: BotState::Idle,
                        },
                    },
                    Recent {
                        id: "bot-2".into(),
                        name: "Bot 2".into(),
                        kind: RecentKind::Bot {
                            color: BotColor::Blue,
                            shape: BotShape::Hexagon,
                            state: BotState::Idle,
                        },
                    },
                ],
                ..ShellData::default()
            });
            cx.set_global(pair_pc::Pairing {
                remote_only: chrome == crate::ui::shell::Chrome::Mac,
                ..pair_pc::Pairing::default()
            });
        });
        let cx = crate::ui::primitives::test_window(cx, |window, cx| {
            let data = cx.global::<ShellData>().clone();
            sidebar(&Route::Agents, &data, window, cx)
        });
        draw(cx);

        let s = cx.update(|_, cx| spacing(cx));
        assert_eq!(s.sidebar_nav_height, want.nav_h);
        assert_eq!(s.sidebar_nav_gap, want.nav_gap);
        assert_eq!(s.sidebar_divider_my, want.divider_my);
        assert_eq!(s.sidebar_recent_height, want.recent_h);
        assert_eq!(s.sidebar_recent_gap, want.recent_gap);
        assert_eq!(s.sidebar_footer_top, want.footer_top);
        assert_eq!(s.sidebar_footer_gap, want.footer_gap);
        assert_eq!(s.sidebar_footer_bottom, want.footer_bottom);

        let agents = node("sidebar.nav.agents")
            .expect("sidebar.nav.agents")
            .bounds;
        let rooms = node("sidebar.nav.rooms").expect("sidebar.nav.rooms").bounds;
        assert!(
            (agents.height - want.nav_h).abs() <= 0.5,
            "{chrome:?} {density:?} nav height: expected {}, got {}",
            want.nav_h,
            agents.height
        );
        let nav_gap = rooms.y - (agents.y + agents.height);
        assert!(
            (nav_gap - want.nav_gap).abs() <= 0.5,
            "{chrome:?} {density:?} nav gap: expected {}, got {nav_gap}",
            want.nav_gap
        );

        let r1 = node("sidebar.recent.bot-1")
            .expect("sidebar.recent.bot-1")
            .bounds;
        let r2 = node("sidebar.recent.bot-2")
            .expect("sidebar.recent.bot-2")
            .bounds;
        assert!(
            (r1.height - want.recent_h).abs() <= 0.5,
            "{chrome:?} {density:?} recent height: expected {}, got {}",
            want.recent_h,
            r1.height
        );
        let recent_gap = r2.y - (r1.y + r1.height);
        assert!(
            (recent_gap - want.recent_gap).abs() <= 0.5,
            "{chrome:?} {density:?} recent gap: expected {}, got {recent_gap}",
            want.recent_gap
        );

        let host = node("sidebar.host").expect("sidebar.host").bounds;
        let new = node("sidebar.new").expect("sidebar.new").bounds;
        let footer_gap = new.x - (host.x + host.width);
        assert!(
            (footer_gap - want.footer_gap).abs() <= 0.5,
            "{chrome:?} {density:?} footer gap: expected {}, got {footer_gap}",
            want.footer_gap
        );

        // The rule sits its margin under the last section.
        let settings = node("sidebar.nav.settings")
            .expect("sidebar.nav.settings")
            .bounds;
        let divider = cx.debug_bounds("sidebar.divider").expect("the rule");
        let divider_my = f32::from(divider.origin.y) - (settings.y + settings.height);
        assert!(
            (divider_my - want.divider_my).abs() <= 0.5,
            "{chrome:?} {density:?} divider margin: expected {}, got {divider_my}",
            want.divider_my
        );

        // The foot's top padding, over its taller button.
        let foot = cx.debug_bounds("sidebar.foot").expect("the foot");
        let footer_top = host.y.min(new.y) - f32::from(foot.origin.y);
        assert!(
            (footer_top - want.footer_top).abs() <= 0.5,
            "{chrome:?} {density:?} footer top: expected {}, got {footer_top}",
            want.footer_top
        );

        let win_h = cx.update(|window, _| f32::from(window.viewport_size().height));
        let footer_bottom = win_h - (host.y + host.height);
        assert!(
            (footer_bottom - want.footer_bottom).abs() <= 0.5,
            "{chrome:?} {density:?} footer bottom: expected {}, got {footer_bottom}",
            want.footer_bottom
        );
    }
}
