//! Settings (Phase 3 plan T5.5; `app/settings/page.tsx`, `settings/section.tsx`): the sections at the left and the
//! chosen one beside them. Each section is its own module with `section(window, cx)`; they share the frame (a title
//! and a line saying what's in it), the card and its rows (`SettingsRow`), and the problem line.

mod about;
mod account_dialogs;
mod accounts;
mod appearance;
mod bots;
mod devices;
mod diagnostics;
mod files;
mod general;
mod logins;
mod notifications;
mod usage;
mod voice;
pub mod window;

use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, App, Div, FontWeight, InteractiveElement as _, IntoElement, ParentElement as _,
    Role, SharedString, StatefulInteractiveElement as _, Styled as _, Window, div, px, svg,
};

use crate::semantic::SemanticExt as _;
use crate::ui::fields::arrows;
use crate::ui::primitives::button::pressable;
use crate::ui::primitives::focus_handle;
use crate::ui::primitives::scroll::{follow_focus, scroll_handle};
use crate::ui::shell::connection;
use crate::ui::shell::route::{Navigate as _, Route, Section};
use crate::ui::style::{
    TypeExt as _, focus_ring, focus_visible, hsla, palette, r, shadows, spacing, theme,
};

/// The sections in the order they show (`SECTIONS`): the key in ids, the label and the icon.
pub const SECTIONS: [(Section, &str, &str, &str); 12] = [
    (Section::General, "general", "General", "sliders-horizontal"),
    (Section::Appearance, "appearance", "Appearance", "palette"),
    (
        Section::Notifications,
        "notifications",
        "Notifications",
        "bell",
    ),
    (Section::Files, "files", "Files", "file"),
    (Section::Voice, "voice", "Voice", "mic"),
    (Section::Logins, "logins", "Logins", "key-round"),
    (Section::Bots, "bots", "Agents", "bot"),
    (Section::Accounts, "accounts", "Accounts", "key-round"),
    (Section::Usage, "usage", "Usage", "chart-column"),
    (Section::Devices, "devices", "Devices", "smartphone"),
    (
        Section::Diagnostics,
        "diagnostics",
        "Diagnostics",
        "stethoscope",
    ),
    (Section::About, "about", "About", "info"),
];

/// Whether `section` shows the PC's own things, so none of it can show while the PC can't be reached.
fn of_the_pc(section: Section) -> bool {
    matches!(
        section,
        Section::Logins | Section::Bots | Section::Accounts | Section::Usage | Section::Devices
    )
}

/// Settings on `section`.
pub fn screen(section: Section, window: &mut Window, cx: &mut App) -> AnyElement {
    let nav = nav(section, window, cx);
    // 0.7.2: where Settings stays open without the PC, the PC's sections aren't drawn, so they send nothing and keep
    // no stale control: each says why in its place.
    let away = SECTIONS
        .iter()
        .find(|each| each.0 == section && of_the_pc(section))
        .and_then(|(_, key, title, _)| {
            let note = connection::in_place_of_a_section(window, cx)?;
            Some(frame(key, title, "", cx).child(note).into_any_element())
        });
    let content = away.unwrap_or_else(|| match section {
        Section::General => general::section(window, cx),
        Section::Appearance => appearance::section(window, cx),
        Section::Notifications => notifications::section(window, cx),
        Section::Files => files::section(window, cx),
        Section::Voice => voice::section(window, cx),
        Section::Logins => logins::section(window, cx),
        Section::Bots => bots::section(window, cx),
        Section::Accounts => accounts::section(window, cx),
        Section::Usage => usage::section(window, cx),
        Section::Devices => devices::section(window, cx),
        Section::Diagnostics => diagnostics::section(window, cx),
        Section::About => about::section(window, cx),
    });
    let scroll = scroll_handle("settings.scroll", window, cx);
    // One scroll area serves every page, so a page opens at its top: the place left on the last one isn't carried over.
    let shown = window.use_keyed_state("settings.scroll.section", cx, |_, _| section);
    if shown.read(cx) != &section {
        shown.update(cx, |shown, _| *shown = section);
        scroll.set_offset(gpui::point(px(0.), px(0.)));
    }
    let theme = theme(cx);
    div()
        .flex_1()
        .min_h_0()
        .flex()
        .child(nav)
        .child(follow_focus(
            &scroll,
            div()
                .id("settings.scroll")
                .track_scroll(&scroll)
                .flex_1()
                .min_w_0()
                .overflow_y_scroll()
                .pt(r(theme.space.s32))
                .px(r(theme.space.s32))
                .pb(r(theme.space.s40))
                .child(content),
        ))
        .into_any_element()
}

/// The sections' list (`NavLink`s): a link each, the chosen one on a raised card; the arrow keys step through them.
fn nav(chosen: Section, window: &mut Window, cx: &mut App) -> AnyElement {
    let links: Vec<AnyElement> = SECTIONS
        .iter()
        .map(|(section, key, label, icon)| {
            nav_link(*section, key, label, icon, *section == chosen, window, cx)
        })
        .collect();
    let list = window
        .use_keyed_state("settings.nav.list", cx, |_, cx| cx.focus_handle())
        .read(cx)
        .clone();
    let theme = theme(cx);
    let colors = palette(cx);
    // The heading, as 0.7.0 draws it. Windows shows that one element and nothing around it. On a Mac it sits in the
    // window-move handle for every section (plan 0.7.K0.4): the handle takes the 16 px to the links as its margin,
    // outside its bounds, so no link touches it.
    let title = div()
        .semantic("settings.title", Role::Heading)
        .aria_label("Settings")
        .px(r(theme.space.s12))
        .type_style(&theme.typography.desktop.display_s)
        .text_color(hsla(colors.text.primary))
        .child("Settings");
    let title = match crate::ui::shell::Chrome::of(cx) {
        chrome @ crate::ui::shell::Chrome::Mac => {
            crate::ui::shell::drags_the_window(div(), chrome, "settings.drag")
                .mb(r(theme.space.s16))
                .child(title)
                .into_any_element()
        }
        crate::ui::shell::Chrome::Windows => title.mb(r(theme.space.s16)).into_any_element(),
    };
    div()
        .w(r(220.))
        .flex_none()
        .flex()
        .flex_col()
        .pt(r(theme.space.s32))
        .px(r(theme.space.s12))
        .pb(r(theme.space.s16))
        .border_r_1()
        .border_color(hsla(colors.line.base))
        .child(title)
        .child(arrows(
            div()
                .id("settings.nav")
                .flex()
                .flex_col()
                .gap(px(2.))
                .children(links),
            &list,
        ))
        .into_any_element()
}

fn nav_link(
    section: Section,
    key: &str,
    label: &'static str,
    icon: &str,
    selected: bool,
    window: &mut Window,
    cx: &mut App,
) -> AnyElement {
    let id: SharedString = format!("settings.nav.{key}").into();
    let focus = focus_handle(&id, window, cx);
    let ring = focus_visible(&focus, window);
    let theme = theme(cx);
    let colors = palette(cx);
    let link = div()
        .semantic(id, Role::Link)
        .aria_label(label)
        .aria_selected(selected)
        .track_focus(&focus)
        .relative()
        .flex()
        .items_center()
        .gap(r(theme.space.s10))
        .h(r(36.))
        .px(r(theme.space.s12))
        .rounded(r(theme.radius.field))
        .cursor_pointer()
        .type_style(&theme.typography.desktop.ui)
        .text_color(hsla(colors.text.primary))
        .map(|link| {
            if selected {
                link.bg(hsla(colors.surface.raised))
                    .shadow(shadows(&theme.shadow.light.card))
                    .font_weight(FontWeight::MEDIUM)
            } else {
                link.hover(|style| style.bg(hsla(colors.state.hover)))
            }
        })
        .child(
            svg()
                .path(format!("icons/i/175/{icon}.svg"))
                .size(r(16.))
                .flex_none()
                .text_color(hsla(if selected {
                    colors.text.primary
                } else {
                    colors.text.secondary
                })),
        )
        .child(label)
        .when(ring, |link| link.child(focus_ring(theme.radius.field, cx)));
    pressable(
        link,
        Some(std::rc::Rc::new(move |_, cx: &mut App| {
            cx.navigate(Route::Settings(section))
        })),
    )
    .into_any_element()
}

/// A section's frame (`SettingsSection`): its title and the line saying what's in it (none for `""`, as Usage's
/// bare heading has), then its parts.
pub(crate) fn frame(key: &str, title: &'static str, note: &'static str, cx: &App) -> Div {
    let theme = theme(cx);
    let colors = palette(cx);
    div()
        .max_w(r(700.))
        .flex()
        .flex_col()
        .child(
            div()
                .semantic(format!("settings.{key}.title"), Role::Heading)
                .aria_label(title)
                .type_style(&theme.typography.desktop.display_m)
                .text_color(hsla(colors.text.primary))
                .child(title),
        )
        .when(!note.is_empty(), |frame| {
            frame.child(
                div()
                    .mt(r(theme.space.s8))
                    .type_style(&theme.typography.desktop.ui)
                    .text_color(hsla(colors.text.secondary))
                    .child(note),
            )
        })
}

/// A settings card (`SettingsCard`): raised, its rows ruled between (`SettingsRow::ruled`).
pub(crate) fn card(cx: &App) -> Div {
    let theme = theme(cx);
    let colors = palette(cx);
    div()
        .mt(r(spacing(cx).settings_card_gap))
        .flex()
        .flex_col()
        .min_w_0()
        .px(r(theme.space.s16))
        .rounded(r(theme.radius.card))
        .bg(hsla(colors.surface.raised))
        .border_t_1()
        .border_color(hsla(colors.overlay.highlight))
        .shadow(shadows(&theme.shadow.light.card))
}

/// A small heading over a card (`h3`, `.section-label`).
pub(crate) fn heading(text: &'static str, cx: &App) -> Div {
    let theme = theme(cx);
    div()
        .mt(r(theme.space.s32))
        .type_style(&theme.typography.desktop.label)
        .text_color(hsla(palette(cx).text.tertiary))
        .child(text)
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;
    use std::rc::Rc;
    use std::sync::Arc;

    use desktop_host::device_settings::Density;
    use gpui::{
        IntoElement as _, ParentElement as _, Role, Styled as _, TestAppContext, VisualTestContext,
        div, px,
    };

    use super::card;
    use crate::model::state::AppState;
    use crate::model::testing::FakeRpc;
    use crate::semantic::SemanticExt as _;
    use crate::ui::shell::Chrome;
    use crate::ui::shell::data::{Command, Connection, SavedHost, ShellData};
    use crate::ui::shell::pair_pc::Pairing;
    use crate::ui::shell::route::{self, AccountAction, Navigate as _, Route, Section};
    use crate::ui::style::Appearance;
    use crate::ui::testing::{app, click, draw, ids, next_frame, node, state, text};

    fn measure_card_gap(cx: &mut gpui::TestAppContext, chrome: Chrome, density: Density) -> f32 {
        cx.update(|cx| {
            cx.set_global(chrome);
            cx.set_global(Appearance {
                density,
                ..Default::default()
            });
        });
        let cx = crate::ui::primitives::test_window(cx, |_, cx| {
            div()
                .flex()
                .flex_col()
                .child(card(cx).semantic("test.card.1", Role::Group).h(px(50.)))
                .child(card(cx).semantic("test.card.2", Role::Group).h(px(50.)))
                .into_any_element()
        });
        draw(cx);
        let c1 = node("test.card.1").expect("card 1").bounds;
        let c2 = node("test.card.2").expect("card 2").bounds;
        c2.y - (c1.y + c1.height)
    }

    #[gpui::test]
    fn windows_card_gap_keeps_070_spacing(cx: &mut gpui::TestAppContext) {
        let comf = measure_card_gap(cx, Chrome::Windows, Density::Comfortable);
        let comp = measure_card_gap(cx, Chrome::Windows, Density::Compact);
        assert!(
            (comf - 16.).abs() < 0.5,
            "Windows Comfortable card gap: {comf}"
        );
        // 0.7.0 drew a settings card 16 px under the one before it in compact spacing too: only the Agents and Rooms
        // grids (`card_gap`) close up to 8 px.
        assert!((comp - 16.).abs() < 0.5, "Windows Compact card gap: {comp}");
    }

    #[gpui::test]
    fn mac_comfortable_card_gap_matches_spacing_spec(cx: &mut gpui::TestAppContext) {
        let gap = measure_card_gap(cx, Chrome::Mac, Density::Comfortable);
        assert!((gap - 20.).abs() < 0.5, "Mac Comfortable card gap: {gap}");
    }

    #[gpui::test]
    fn mac_compact_card_gap_matches_spacing_spec(cx: &mut gpui::TestAppContext) {
        let gap = measure_card_gap(cx, Chrome::Mac, Density::Compact);
        assert!((gap - 10.).abs() < 0.5, "Mac Compact card gap: {gap}");
    }

    /// The Settings heading on Windows is 0.7.0's: one element, 12 px in from the links' column, 20 px tall, with the
    /// first link 16 px under it, and no window-move handle (Windows moves by its caption bar). The numbers are
    /// 0.7.0's own, read from a build of `2b6db08`.
    #[gpui::test]
    fn windows_settings_title_is_070s(cx: &mut gpui::TestAppContext) {
        cx.update(|cx| {
            cx.set_global(Chrome::Windows);
            cx.set_global(Appearance::default());
        });
        let (cx, _) = app(
            cx,
            Route::Settings(Section::Files),
            state(vec![], vec![], vec![]),
            FakeRpc::new(),
        );
        cx.simulate_resize(gpui::size(px(1000.), px(700.)));
        draw(cx);
        let title = node("settings.title").expect("the heading").bounds;
        let first = node("settings.nav.general").expect("the first link").bounds;
        assert_eq!(
            (title.x, title.y, title.width, title.height),
            (284., 65., 195., 20.)
        );
        assert_eq!((first.x, first.y), (284., 101.));
        assert!(cx.debug_bounds("settings.drag").is_none());
    }

    /// On a Mac the heading sits in the window-move handle (plan 0.7.K0.4): the handle holds the heading whole and
    /// ends 16 px over the first link, so a press on a link never moves the window.
    #[gpui::test]
    fn a_macs_settings_title_sits_in_the_drag_handle(cx: &mut gpui::TestAppContext) {
        cx.update(|cx| {
            cx.set_global(Chrome::Mac);
            cx.set_global(Appearance::default());
        });
        let (cx, _) = app(
            cx,
            Route::Settings(Section::Files),
            state(vec![], vec![], vec![]),
            FakeRpc::new(),
        );
        cx.simulate_resize(gpui::size(px(1000.), px(700.)));
        draw(cx);
        let handle = cx.debug_bounds("settings.drag").expect("the handle");
        let title = node("settings.title").expect("the heading").bounds;
        let first = node("settings.nav.general").expect("the first link").bounds;
        let (top, bottom) = (
            f32::from(handle.origin.y),
            f32::from(handle.origin.y + handle.size.height),
        );
        assert!(
            top <= title.y && title.y + title.height <= bottom,
            "the heading in the handle: {title:?} in {handle:?}"
        );
        assert!(
            (first.y - bottom - 16.).abs() <= 0.5,
            "the first link 16 px under the handle: {} after {bottom}",
            first.y
        );
    }

    /// The chat's setup banner links to one account (`?section=accounts&account=…&action=signin`).
    #[gpui::test]
    fn an_account_link_opens_accounts(cx: &mut gpui::TestAppContext) {
        let link = Route::Account {
            account: "acct-1".into(),
            action: Some(crate::ui::shell::route::AccountAction::SignIn),
        };
        let (_, _) = app(cx, link, state(vec![], vec![], vec![]), FakeRpc::new());
        assert!(node("settings.accounts.title").is_some());
        assert!(node("settings.nav.accounts").unwrap().selected);
        assert!(node("sidebar.nav.settings").unwrap().selected);
    }

    #[gpui::test]
    fn every_section_is_listed_and_a_link_opens_it(cx: &mut gpui::TestAppContext) {
        let (cx, _) = app(
            cx,
            Route::Settings(Section::General),
            state(vec![], vec![], vec![]),
            FakeRpc::new(),
        );
        assert_eq!(ids("settings.nav.").len(), 12);
        assert!(node("settings.nav.general").unwrap().selected);
        assert!(node("settings.general.title").is_some());
        click(cx, "settings.nav.devices");
        assert_eq!(
            cx.update(|_, cx| route::current(cx)),
            Route::Settings(Section::Devices)
        );
        assert!(node("settings.nav.devices").unwrap().selected);
        assert!(node("settings.devices.title").is_some());
    }

    /// T5.6: Tab moving to a control below the fold scrolls the section so that control shows.
    #[gpui::test]
    fn tab_brings_a_control_below_the_fold_into_view(cx: &mut gpui::TestAppContext) {
        // Appearance: its choices are Tab stops all the way down.
        let (cx, _) = app(
            cx,
            Route::Settings(Section::Appearance),
            state(vec![], vec![], vec![]),
            FakeRpc::new(),
        );
        let height = 240.;
        cx.simulate_resize(gpui::size(gpui::px(960.), gpui::px(height)));
        draw(cx);
        let content = |id: &str| id.starts_with("settings.") && !id.starts_with("settings.nav.");
        // The controls whose middle is below the fold before anything is focused: one shown later was scrolled to.
        let below: Vec<String> = crate::test_driver::nodes()
            .into_iter()
            .filter(|node| {
                node.interactive
                    && content(&node.id)
                    && node.bounds.y + node.bounds.height / 2. > height
            })
            .map(|node| node.id)
            .collect();
        assert!(
            !below.is_empty(),
            "Appearance reaches below the fold at this height"
        );
        let mut reached = Vec::new();
        for _ in 0..80 {
            // One draw for the key, then only the frame the app asks for (M5 review M1): no other event prompts it.
            cx.simulate_keystrokes("tab");
            draw(cx);
            next_frame(cx);
            let Some(now) = crate::test_driver::nodes()
                .into_iter()
                .find(|node| node.focused)
            else {
                continue;
            };
            if content(&now.id) {
                let middle = now.bounds.y + now.bounds.height / 2.;
                assert!(
                    (0. ..=height).contains(&middle),
                    "{} has the focus out of view at {:?}",
                    now.id,
                    now.bounds
                );
                reached.push(now.id);
            }
        }
        assert!(
            below.iter().any(|id| reached.contains(id)),
            "Tab reached one that started below: {below:?}, {reached:?}"
        );
    }

    /// M5 review M1: a control is brought into view once per focus. A wheel that then scrolls away from it (a wheel
    /// leaves the keyboard modality, so the ring stays) isn't undone on the frames after.
    #[gpui::test]
    fn a_wheel_after_tab_is_not_undone(cx: &mut gpui::TestAppContext) {
        let (cx, _) = app(
            cx,
            Route::Settings(Section::Appearance),
            state(vec![], vec![], vec![]),
            FakeRpc::new(),
        );
        let height = 240.;
        cx.simulate_resize(gpui::size(gpui::px(960.), gpui::px(height)));
        draw(cx);
        let focused = || {
            crate::test_driver::nodes()
                .into_iter()
                .find(|node| node.focused)
        };
        // Tab until the focus has scrolled the page: the focused control is then near the bottom of the view.
        let mut revealed = None;
        for _ in 0..80 {
            cx.simulate_keystrokes("tab");
            draw(cx);
            if next_frame(cx) {
                revealed = focused();
                break;
            }
        }
        let revealed = revealed.expect("a Tab scrolled the page");
        // The wheel scrolls back up: the content, and the control with it, move down.
        cx.simulate_event(gpui::ScrollEvent {
            position: gpui::point(gpui::px(700.), gpui::px(120.)),
            delta: gpui::ScrollDelta::Pixels(gpui::point(gpui::px(0.), gpui::px(120.))),
            ..Default::default()
        });
        draw(cx);
        let wheeled = focused().expect("the focus stays");
        assert_eq!(wheeled.id, revealed.id);
        assert!(
            wheeled.bounds.y > revealed.bounds.y,
            "the wheel scrolled: {:?} then {:?}",
            revealed.bounds,
            wheeled.bounds
        );
        // Nothing asks for a frame to undo it, and a later frame leaves it where the wheel put it.
        assert!(!next_frame(cx), "no reveal after the wheel");
        draw(cx);
        assert_eq!(focused().map(|node| node.bounds), Some(wheeled.bounds));
    }

    /// Each page opens at its top: scrolling one page down doesn't carry its place over to the next.
    #[gpui::test]
    fn a_page_opens_at_the_top_after_another_was_scrolled(cx: &mut gpui::TestAppContext) {
        let (cx, _) = app(
            cx,
            Route::Settings(Section::Appearance),
            state(vec![], vec![], vec![]),
            FakeRpc::new(),
        );
        cx.simulate_resize(gpui::size(gpui::px(960.), gpui::px(240.)));
        draw(cx);
        let top = node("settings.appearance.title")
            .expect("the heading")
            .bounds
            .y;
        cx.simulate_event(gpui::ScrollEvent {
            position: gpui::point(gpui::px(700.), gpui::px(120.)),
            delta: gpui::ScrollDelta::Pixels(gpui::point(gpui::px(0.), gpui::px(-100.))),
            ..Default::default()
        });
        draw(cx);
        let scrolled = node("settings.appearance.title")
            .expect("the heading")
            .bounds
            .y;
        assert!(
            scrolled < top - 50.,
            "the wheel scrolled: {top} then {scrolled}"
        );
        click(cx, "settings.nav.general");
        draw(cx);
        let opened = node("settings.general.title")
            .expect("the heading")
            .bounds
            .y;
        assert!(
            (opened - top).abs() < 0.5,
            "General opens at the top ({top}), not where Appearance was left ({opened})"
        );
    }

    const WHY: &str = "Can't reach your PC. Check that it's awake with Tjommie open.";
    /// The sections that show the PC's own things, and the ones that live on the device.
    const THE_PCS: [(Section, &str); 5] = [
        (Section::Logins, "logins"),
        (Section::Bots, "bots"),
        (Section::Accounts, "accounts"),
        (Section::Usage, "usage"),
        (Section::Devices, "devices"),
    ];
    const THE_DEVICES: [(Section, &str); 7] = [
        (Section::General, "general"),
        (Section::Appearance, "appearance"),
        (Section::Notifications, "notifications"),
        (Section::Files, "files"),
        (Section::Voice, "voice"),
        (Section::Diagnostics, "diagnostics"),
        (Section::About, "about"),
    ];

    fn failed() -> Connection {
        Connection::Failed { reason: WHY.into() }
    }

    type Asked = Rc<RefCell<Vec<Command>>>;

    /// The app's window on the PC `host` ("pc1" is Studio PC) with the connection at `connection` and nothing from the
    /// PC yet; returns the calls made and what the shell asks of the store.
    fn on_a_pc<'a>(
        cx: &'a mut TestAppContext,
        chrome: Chrome,
        remote_only: bool,
        host: Option<&'static str>,
        connection: Connection,
    ) -> (&'a mut VisualTestContext, Arc<FakeRpc>, Asked) {
        cx.update(|cx| {
            cx.set_global(chrome);
            cx.set_global(Appearance::default());
        });
        let (cx, rpc) = app(
            cx,
            Route::Settings(Section::Files),
            AppState::default(),
            FakeRpc::new(),
        );
        let asked = Asked::default();
        let heard = asked.clone();
        cx.update(|_, cx| {
            cx.set_global(ShellData {
                connection,
                host: host.map(Into::into),
                saved: vec![SavedHost {
                    id: "pc1".into(),
                    name: "Studio PC".into(),
                }],
                on_command: Some(Rc::new(move |command, _, _| {
                    heard.borrow_mut().push(command)
                })),
                ..ShellData::default()
            });
            cx.set_global(Pairing {
                remote_only,
                ..Pairing::default()
            });
            cx.refresh_windows();
        });
        draw(cx);
        (cx, rpc, asked)
    }

    fn go(cx: &mut VisualTestContext, route: Route) {
        cx.update(|_, cx| cx.navigate(route));
        draw(cx);
        draw(cx);
    }

    /// What Settings draws beside its list of sections, and every control there.
    fn beside_the_list() -> (Vec<String>, Vec<String>) {
        let mut shown: Vec<String> = ids("settings.")
            .into_iter()
            .filter(|id| !id.starts_with("settings.nav."))
            .collect();
        shown.sort();
        // `settings.title` is the list's heading; the section's own ids are the rest.
        shown.retain(|id| id != "settings.title");
        let controls = crate::test_driver::nodes()
            .into_iter()
            .filter(|node| {
                node.interactive
                    && !node.id.starts_with("settings.nav.")
                    && !node.id.starts_with("sidebar.")
            })
            .map(|node| node.id)
            .collect();
        (shown, controls)
    }

    /// 0.7.2: with the PC off, a paired Mac's sidebar still opens Settings; it showed the offline screen for every route.
    #[gpui::test]
    fn a_paired_mac_opens_settings_while_its_pc_cant_be_reached(cx: &mut TestAppContext) {
        let (cx, rpc, _) = on_a_pc(cx, Chrome::Mac, true, Some("pc1"), failed());
        go(cx, Route::Agents);
        let before = rpc.calls().len();
        assert_eq!(text("connection.title"), "Can't connect to Studio PC");
        click(cx, "sidebar.nav.settings");
        draw(cx);
        assert!(node("settings.title").is_some());
        assert!(node("connection.title").is_none());
        for (section, key) in THE_DEVICES {
            go(cx, Route::Settings(section));
            assert!(node(&format!("settings.{key}.title")).is_some(), "{key}");
            assert!(node("settings.offline.title").is_none(), "{key}");
            assert!(node("connection.title").is_none(), "{key}");
        }
        assert_eq!(rpc.calls().len(), before, "nor do they send anything");
        go(cx, Route::Settings(Section::Appearance));
        assert!(ids("settings.appearance.").len() > 1, "its choices");
    }

    #[gpui::test]
    fn the_pcs_sections_say_why_and_offer_try_again_in_place_of_their_parts(
        cx: &mut TestAppContext,
    ) {
        let (cx, rpc, asked) = on_a_pc(cx, Chrome::Mac, true, Some("pc1"), failed());
        let before = rpc.calls().len();
        for (section, key) in THE_PCS {
            go(cx, Route::Settings(section));
            let (shown, controls) = beside_the_list();
            let mut expected = [
                "settings.offline.body".to_owned(),
                "settings.offline.title".to_owned(),
                format!("settings.{key}.title"),
            ];
            expected.sort();
            assert_eq!(shown, expected, "{key}");
            assert_eq!(controls, ["connection.retry"], "{key}");
            assert_eq!(text("settings.offline.title"), "Can't connect to Studio PC");
            assert_eq!(text("settings.offline.body"), WHY);
            assert_eq!(text("connection.retry"), "Try again");
            assert!(node(&format!("settings.nav.{key}")).unwrap().selected);
        }
        assert_eq!(rpc.calls().len(), before, "nothing is sent to a dead link");
        assert!(asked.borrow().is_empty());
        click(cx, "connection.retry");
        assert_eq!(*asked.borrow(), [Command::Retry]);
    }

    /// "Try again" turns Failed into Connecting: Settings stays where it is meanwhile.
    #[gpui::test]
    fn settings_stays_while_the_pc_is_being_reached(cx: &mut TestAppContext) {
        let (cx, rpc, _) = on_a_pc(cx, Chrome::Mac, true, Some("pc1"), Connection::Connecting);
        let before = rpc.calls().len();
        for (section, key) in THE_PCS {
            go(cx, Route::Settings(section));
            let (shown, controls) = beside_the_list();
            let mut expected = [
                "settings.offline.title".to_owned(),
                format!("settings.{key}.title"),
            ];
            expected.sort();
            assert_eq!(shown, expected, "{key}");
            assert!(controls.is_empty(), "{key}: {controls:?}");
            assert_eq!(text("settings.offline.title"), "Connecting to Studio PC");
        }
        assert_eq!(rpc.calls().len(), before);
        go(cx, Route::Settings(Section::Files));
        assert!(node("settings.files.title").is_some());
        assert!(node("settings.offline.title").is_none());
    }

    #[gpui::test]
    fn an_account_link_says_why_while_the_pc_cant_be_reached(cx: &mut TestAppContext) {
        let (cx, rpc, _) = on_a_pc(cx, Chrome::Mac, true, Some("pc1"), failed());
        let before = rpc.calls().len();
        go(
            cx,
            Route::Account {
                account: "acct-1".into(),
                action: Some(AccountAction::SignIn),
            },
        );
        assert!(node("settings.accounts.title").is_some());
        assert_eq!(text("settings.offline.body"), WHY);
        assert_eq!(rpc.calls().len(), before);
    }

    #[gpui::test]
    fn every_other_screen_keeps_the_offline_screen(cx: &mut TestAppContext) {
        let (cx, _, _) = on_a_pc(cx, Chrome::Mac, true, Some("pc1"), failed());
        for route in [Route::Agents, Route::NewBot, Route::Chat("b1".into())] {
            go(cx, route.clone());
            assert_eq!(
                text("connection.title"),
                "Can't connect to Studio PC",
                "{route:?}"
            );
            assert!(node("settings.title").is_none(), "{route:?}");
        }
    }

    #[gpui::test]
    fn a_removed_or_outdated_or_unpaired_device_keeps_its_screen_over_settings(
        cx: &mut TestAppContext,
    ) {
        let (cx, _, _) = on_a_pc(cx, Chrome::Mac, true, Some("pc1"), Connection::Removed);
        for connection in [Connection::Removed, Connection::Update, Connection::Outside] {
            cx.update(|_, cx| {
                cx.global_mut::<ShellData>().connection = connection.clone();
                cx.refresh_windows();
            });
            go(cx, Route::Settings(Section::Appearance));
            assert!(node("connection.title").is_some(), "{connection:?}");
            assert!(node("settings.title").is_none(), "{connection:?}");
        }
    }

    /// Windows runs its own Tjommie (a paired Windows PC too): Settings is blocked there as in 0.7.1 (`c29756e`).
    #[gpui::test]
    fn windows_keeps_the_connection_screen_over_settings(cx: &mut TestAppContext) {
        let (cx, _, _) = on_a_pc(cx, Chrome::Windows, false, None, failed());
        let cases = [
            (None, failed(), "Tjommie's background service didn't start"),
            (None, Connection::Connecting, "Starting Tjommie"),
            (Some("pc1"), failed(), "Can't connect to Studio PC"),
            (
                Some("pc1"),
                Connection::Connecting,
                "Connecting to Studio PC",
            ),
        ];
        for (host, connection, title) in cases {
            cx.update(|_, cx| {
                let data = cx.global_mut::<ShellData>();
                data.host = host.map(Into::into);
                data.connection = connection;
                cx.refresh_windows();
            });
            for route in [
                Route::Settings(Section::General),
                Route::Settings(Section::Accounts),
                Route::Account {
                    account: "acct-1".into(),
                    action: None,
                },
            ] {
                go(cx, route.clone());
                assert_eq!(text("connection.title"), title, "{route:?}");
                assert!(ids("settings.").is_empty(), "{title} {route:?}");
            }
        }
    }
}
