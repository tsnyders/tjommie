//! K0.3 / K0.4 (plan 0.7.x): on a Mac, every screen's empty header space moves the window; on Windows none of these
//! handles exists, so the caption bar keeps its own drag strip. The global `window.drag.top` strip is not a screen
//! handle and cannot stand in for a missing one.

use gpui::{Pixels, ScrollDelta, ScrollEvent, Size, TestAppContext, point, px, size};
use protocol::model::BotState;

use crate::model::state::AppState;
use crate::model::testing::FakeRpc;
use crate::motion::keyboard::Trigger;
use crate::test_driver::UiNode;
use crate::ui::browser::panel::BrowserPanel;
use crate::ui::shell::Chrome;
use crate::ui::shell::data::{Connection, SavedHost, ShellData};
use crate::ui::shell::pair_pc::Pairing;
use crate::ui::shell::route::{self, AccountAction, Navigate as _, Route, Section};
use crate::ui::testing::{
    app, app_with_panel, bot, click, drag_areas, drag_areas_in_sheet_top_band,
    drag_areas_in_top_band, draw, larger_text_and_zoom, next_frame, node, room, state,
};

/// Every `<screen>.drag` name a screen or side panel may expose. The chat header (owned by the Chat lane) is here so
/// the Chat route is covered; the browser panel, the members panel and the exchange are side panels rather than routes,
/// but their names are here too so the Windows "none of these" check covers them as well. The global `window.drag.*`
/// strips are deliberately absent: a screen must have a handle of its own.
const SCREEN_DRAGS: &[&str] = &[
    "agents.drag",
    "projects.drag",
    "routines.drag",
    "rooms.drag",
    "room.drag",
    "room.members.drag",
    "settings.drag",
    "new_bot.drag",
    "bot_settings.drag",
    "chat.b1.drag",
    "browser.panel.drag",
    "exchange.drag",
    "connection.drag",
];

/// One representative of every `Route` variant paired with its own expected drag handle name, so bouncing to another
/// screen fails the test instead of passing on the fallback screen's handle. One bot, one room and one routine keep the
/// id-based routes (Chat, Room, BotSettings, Account) on a real screen instead of bouncing home.
fn routes() -> Vec<(Route, &'static str)> {
    vec![
        (Route::Agents, "agents.drag"),
        (Route::Projects, "projects.drag"),
        (Route::Routines, "routines.drag"),
        (Route::Rooms, "rooms.drag"),
        (Route::Room("r1".into()), "room.drag"),
        (Route::Settings(Section::General), "settings.drag"),
        (
            Route::Account {
                account: "acct-1".into(),
                action: Some(AccountAction::SignIn),
            },
            "settings.drag",
        ),
        (Route::NewBot, "new_bot.drag"),
        (Route::BotSettings("b1".into()), "bot_settings.drag"),
        (Route::Chat("b1".into()), "chat.b1.drag"),
    ]
}

fn world() -> AppState {
    state(
        vec![bot("b1", "Forge", BotState::Idle)],
        vec![room("r1", "Growth", &["b1"])],
        vec![],
    )
}

/// K0.4: each Mac screen exposes its own non-zero drag handle in its top band, and no interactive control lies in any
/// of the screen's drag handles.
#[gpui::test]
fn on_a_mac_every_route_has_a_window_drag_handle_in_its_top_band(cx: &mut TestAppContext) {
    cx.update(|cx| cx.set_global(Chrome::Mac));
    let (cx, _) = app(cx, Route::Agents, world(), FakeRpc::new());
    for (route, handle) in routes() {
        cx.update(|_, cx| cx.navigate(route.clone()));
        draw(cx);
        let (areas, inside) = drag_areas_in_top_band(cx, &[handle]);
        assert!(
            !areas.is_empty(),
            "{route:?} has its own non-zero drag handle ({handle}) in its top band"
        );
        assert!(
            inside.is_empty(),
            "{route:?}: no interactive control lies in {handle}: {inside:?}"
        );
    }
}

/// K0.4, Windows stays byte-identical: no `<screen>.drag` handle exists under `Chrome::Windows`.
#[gpui::test]
fn on_windows_no_screen_has_a_window_drag_handle(cx: &mut TestAppContext) {
    cx.update(|cx| cx.set_global(Chrome::Windows));
    let (cx, _) = app(cx, Route::Agents, world(), FakeRpc::new());
    for (route, _) in routes() {
        cx.update(|_, cx| cx.navigate(route.clone()));
        draw(cx);
        let (areas, _) = drag_areas(cx, SCREEN_DRAGS);
        assert!(
            areas.is_empty(),
            "{route:?} has no <screen>.drag handle on Windows"
        );
    }
}

/// K0.4: the Agents first-run screen (no agents yet) keeps its own Mac drag handle in its top band without covering any
/// interactive control; on Windows none exists.
#[gpui::test]
fn on_a_mac_the_agents_first_run_screen_has_a_drag_handle_in_its_top_band(cx: &mut TestAppContext) {
    cx.update(|cx| cx.set_global(Chrome::Mac));
    let (cx, _) = app(
        cx,
        Route::Agents,
        state(vec![], vec![], vec![]),
        FakeRpc::new(),
    );
    assert!(
        node("setup.title").is_some(),
        "first-run setup is shown when there are no agents"
    );
    let (areas, inside) = drag_areas_in_top_band(cx, &["agents.drag"]);
    assert_eq!(
        areas.len(),
        1,
        "Agents first-run has agents.drag in its top band"
    );
    assert!(
        inside.is_empty(),
        "no interactive control lies in agents.drag on first-run: {inside:?}"
    );
}

#[gpui::test]
fn on_windows_the_agents_first_run_screen_has_no_drag_handle(cx: &mut TestAppContext) {
    cx.update(|cx| cx.set_global(Chrome::Windows));
    let (cx, _) = app(
        cx,
        Route::Agents,
        state(vec![], vec![], vec![]),
        FakeRpc::new(),
    );
    assert!(
        node("setup.title").is_some(),
        "first-run setup is shown when there are no agents"
    );
    let (areas, _) = drag_areas(cx, SCREEN_DRAGS);
    assert!(
        areas.is_empty(),
        "Agents first-run has no <screen>.drag handle on Windows"
    );
}

/// K0.3: on a Mac the browser panel header's empty middle moves the window on both Details and Browser panes (where the
/// expand button also appears), with a positive size and no button in it; the switch and header buttons keep their clicks.
#[gpui::test]
fn a_mac_browser_panel_header_moves_the_window_from_its_empty_middle(cx: &mut TestAppContext) {
    cx.update(|cx| cx.set_global(Chrome::Mac));
    let mut scout = bot("b1", "Forge", BotState::Idle);
    scout.browser = true;
    let (cx, _) = app_with_panel(
        cx,
        Route::Chat("b1".into()),
        state(vec![scout], vec![], vec![]),
        FakeRpc::new(),
    );
    // The panel starts closed; open it the way the app's Ctrl+B does (a keyboard toggle snaps open at once).
    cx.update(|_, cx| BrowserPanel::toggle(Trigger::Keyboard, cx));
    draw(cx);
    let (areas, inside) = drag_areas(cx, &["browser.panel.drag"]);
    assert_eq!(areas.len(), 1, "the header's empty middle is a handle");
    let area = &areas[0];
    assert!(
        f32::from(area.size.width) > 0. && f32::from(area.size.height) > 0.,
        "the handle has a positive width and height"
    );
    assert!(
        inside.is_empty(),
        "no button lies in the handle: {inside:?}"
    );

    // Switch to the Browser pane, where the expand button renders beside the handle.
    click(cx, "browser.pane.browser");
    draw(cx);
    assert!(
        node("browser.expand").is_some(),
        "the expand button shows on the Browser pane"
    );
    let (areas, inside) = drag_areas(cx, &["browser.panel.drag"]);
    assert_eq!(
        areas.len(),
        1,
        "the Browser pane header keeps browser.panel.drag"
    );
    let area = &areas[0];
    assert!(
        f32::from(area.size.width) > 0. && f32::from(area.size.height) > 0.,
        "the handle keeps a positive width and height with expand shown"
    );
    assert!(
        inside.is_empty(),
        "neither expand nor any other button lies in the handle: {inside:?}"
    );
}

/// K0.3, Windows: the browser panel's header has no drag handle on either pane.
#[gpui::test]
fn a_windows_browser_panel_header_moves_nothing(cx: &mut TestAppContext) {
    cx.update(|cx| cx.set_global(Chrome::Windows));
    let mut scout = bot("b1", "Forge", BotState::Idle);
    scout.browser = true;
    let (cx, _) = app_with_panel(
        cx,
        Route::Chat("b1".into()),
        state(vec![scout], vec![], vec![]),
        FakeRpc::new(),
    );
    cx.update(|_, cx| BrowserPanel::toggle(Trigger::Keyboard, cx));
    draw(cx);
    let (areas, _) = drag_areas(cx, &["browser.panel.drag"]);
    assert!(areas.is_empty(), "Windows keeps the caption bar's own drag");

    click(cx, "browser.pane.browser");
    draw(cx);
    assert!(
        node("browser.expand").is_some(),
        "the expand button shows on the Browser pane"
    );
    let (areas, _) = drag_areas(cx, &["browser.panel.drag"]);
    assert!(
        areas.is_empty(),
        "Windows has no browser.panel.drag on the Browser pane either"
    );
}

/// K0.4: the exchange side panel's title column is a window-move handle on a Mac, and none on Windows.
#[gpui::test]
fn a_mac_exchange_header_moves_the_window_from_its_title(cx: &mut TestAppContext) {
    cx.update(|cx| cx.set_global(Chrome::Mac));
    let (cx, _) = app(cx, Route::Chat("b1".into()), world(), FakeRpc::new());
    cx.update(|window, cx| {
        crate::ui::chat::exchange::open("x1".into(), "b1".into(), window, cx);
    });
    draw(cx);
    draw(cx);
    let (areas, inside) = drag_areas(cx, &["exchange.drag"]);
    assert_eq!(areas.len(), 1, "the exchange's title column is a handle");
    let area = &areas[0];
    assert!(
        f32::from(area.size.width) > 0. && f32::from(area.size.height) > 0.,
        "the handle has a positive width and height"
    );
    assert!(
        inside.is_empty(),
        "no control lies in the handle: {inside:?}"
    );
}

#[gpui::test]
fn a_windows_exchange_header_moves_nothing(cx: &mut TestAppContext) {
    cx.update(|cx| cx.set_global(Chrome::Windows));
    let (cx, _) = app(cx, Route::Chat("b1".into()), world(), FakeRpc::new());
    cx.update(|window, cx| {
        crate::ui::chat::exchange::open("x1".into(), "b1".into(), window, cx);
    });
    draw(cx);
    draw(cx);
    let (areas, _) = drag_areas(cx, &["exchange.drag"]);
    assert!(areas.is_empty(), "Windows keeps the caption bar's own drag");
}

struct ConnectionCase {
    label: &'static str,
    connection: Connection,
    remote_only: bool,
    host: Option<&'static str>,
    saved: Vec<SavedHost>,
    problem: Option<&'static str>,
}

fn connection_cases() -> Vec<ConnectionCase> {
    let saved = vec![SavedHost {
        id: "h1".into(),
        name: "Studio PC".into(),
    }];
    vec![
        ConnectionCase {
            label: "pairing",
            connection: Connection::Outside,
            remote_only: true,
            host: None,
            saved: vec![],
            problem: None,
        },
        ConnectionCase {
            label: "connecting",
            connection: Connection::Connecting,
            remote_only: true,
            host: Some("h1"),
            saved: saved.clone(),
            problem: None,
        },
        ConnectionCase {
            label: "failed",
            connection: Connection::Failed {
                reason: "Can't reach your PC. Check that it's awake with Tjommie open.".into(),
            },
            remote_only: true,
            host: Some("h1"),
            saved: saved.clone(),
            problem: None,
        },
        ConnectionCase {
            label: "failed_long",
            connection: Connection::Failed {
                reason: "Can't reach Studio PC over the local network or the relay after several tries. Check that Studio PC is awake, connected to the internet, and has Tjommie open before trying again.".into(),
            },
            remote_only: true,
            host: Some("h1"),
            saved: saved.clone(),
            problem: None,
        },
        ConnectionCase {
            label: "update",
            connection: Connection::Update,
            remote_only: false,
            host: None,
            saved: vec![],
            problem: None,
        },
        ConnectionCase {
            label: "removed",
            connection: Connection::Removed,
            remote_only: true,
            host: Some("h1"),
            saved,
            problem: Some("Keychain refused."),
        },
        ConnectionCase {
            label: "outside",
            connection: Connection::Outside,
            remote_only: false,
            host: None,
            saved: vec![],
            problem: None,
        },
    ]
}

fn set_connection(cx: &mut gpui::VisualTestContext, case: &ConnectionCase) {
    cx.update(|_, cx| {
        cx.set_global(ShellData {
            connection: case.connection.clone(),
            host: case.host.map(Into::into),
            saved: case.saved.clone(),
            problem: case.problem.map(Into::into),
            ..ShellData::default()
        });
        cx.set_global(Pairing {
            remote_only: case.remote_only,
            ..Pairing::default()
        });
        cx.refresh_windows();
    });
    draw(cx);
}

/// The one control that may be cut at the side: at 386 pt wide under Larger text + 125% zoom the pairing form's button
/// is wider than its card, as in 0.7.0 (`pair_pc`'s layout). Scrolling must still show all of its height.
const WIDER_THAN_ITS_CARD: (&str, &str) = ("zoomed pairing at 386x600", "pair_pc.submit");

fn is_whole_in_view(node: &UiNode, viewport: Size<Pixels>) -> bool {
    let b = &node.bounds;
    let vw = f32::from(viewport.width);
    let vh = f32::from(viewport.height);
    if b.x < -0.5 || b.y < -0.5 || b.x + b.width > vw + 0.5 || b.y + b.height > vh + 0.5 {
        return false;
    }
    node.visible.is_some_and(|v| {
        (v.x - b.x).abs() <= 0.5
            && (v.y - b.y).abs() <= 0.5
            && (v.width - b.width).abs() <= 0.5
            && (v.height - b.height).abs() <= 0.5
    })
}

fn scroll_connection(cx: &mut gpui::VisualTestContext, delta_y: f32) {
    let main = node("main").expect("main pane");
    let pos = point(
        px(main.bounds.x + main.bounds.width / 2.),
        px(main.bounds.y + 60. + (main.bounds.height - 60.).max(20.) / 2.),
    );
    cx.simulate_event(ScrollEvent {
        position: pos,
        delta: ScrollDelta::Pixels(point(px(0.), px(delta_y))),
        ..Default::default()
    });
    draw(cx);
}

/// Every point of the control's height is on screen (and, unless `any_width`, of its width).
fn is_in_view(node: &UiNode, viewport: Size<Pixels>, any_width: bool) -> bool {
    if !any_width {
        return is_whole_in_view(node, viewport);
    }
    let b = &node.bounds;
    b.y >= -0.5
        && b.y + b.height <= f32::from(viewport.height) + 0.5
        && node.visible.is_some_and(|v| {
            v.width > 0. && (v.y - b.y).abs() <= 0.5 && (v.height - b.height).abs() <= 0.5
        })
}

fn assert_control_reachable(cx: &mut gpui::VisualTestContext, id: &str, context: &str) {
    let any_width = (context, id) == WIDER_THAN_ITS_CARD;
    let viewport = cx.update(|window, _| window.viewport_size());
    let (areas, _) = drag_areas_in_top_band(cx, &["connection.drag"]);
    assert_eq!(areas.len(), 1, "{context}: connection.drag in top band");
    let drag_bottom = f32::from(areas[0].origin.y) + f32::from(areas[0].size.height);

    let mut control = node(id).unwrap_or_else(|| panic!("{context}: {id} exists"));
    for _ in 0..24 {
        if is_in_view(&control, viewport, any_width) {
            break;
        }
        scroll_connection(cx, -100.);
        control = node(id).unwrap_or_else(|| panic!("{context}: {id} exists after scroll"));
    }
    assert!(
        is_in_view(&control, viewport, any_width),
        "{context}: {id} is whole in view ({:?}, visible={:?}, viewport={viewport:?})",
        control.bounds,
        control.visible
    );
    assert!(
        control.bounds.y >= drag_bottom - 0.5,
        "{context}: {id} ({:?}) stays below connection.drag (bottom {drag_bottom})",
        control.bounds
    );
    scroll_connection(cx, 3000.);
}

fn assert_connection_controls_reachable(
    cx: &mut gpui::VisualTestContext,
    label: &str,
    context: &str,
) {
    match label {
        "pairing" => assert_control_reachable(cx, "pair_pc.submit", context),
        "failed" | "failed_long" => assert_control_reachable(cx, "connection.retry", context),
        "removed" => {
            assert_control_reachable(cx, "connection.pair", context);
            assert_control_reachable(cx, "connection.forget", context);
        }
        _ => {}
    }
}

fn assert_connection_drag_clear(cx: &mut gpui::VisualTestContext, context: &str) {
    let title =
        node("connection.title").unwrap_or_else(|| panic!("{context}: connection.title shows"));
    let (areas, inside) = drag_areas_in_top_band(cx, &["connection.drag"]);
    assert_eq!(
        areas.len(),
        1,
        "{context} exposes connection.drag in its top band"
    );
    let drag_bottom = f32::from(areas[0].origin.y) + f32::from(areas[0].size.height);
    assert!(
        inside.is_empty(),
        "{context}: no interactive control lies in connection.drag: {inside:?}"
    );
    assert!(
        title.bounds.y >= drag_bottom - 0.5,
        "{context}: title ({:?}) clears connection.drag (bottom {drag_bottom})",
        title.bounds
    );
}

fn assert_members_drag_between_controls(drag: gpui::Bounds<gpui::Pixels>, context: &str) {
    let settings = node("room.members.settings").expect("Agents settings link");
    let hide = node("room.members.hide").expect("hide button");
    let drag_left = f32::from(drag.origin.x);
    let drag_right = drag_left + f32::from(drag.size.width);
    assert!(
        drag_left >= settings.bounds.x + settings.bounds.width - 0.5
            && drag_right <= hide.bounds.x + 0.5,
        "{context}: room.members.drag ({drag_left}..{drag_right}) sits between settings ({:?}) and hide ({:?})",
        settings.bounds,
        hide.bounds
    );
}

/// K0.4: every blocking connection screen on a Mac (pairing, connecting, failed, update, removed, outside) exposes
/// `connection.drag` in its top band without overlapping any control or moving the centred content from where 0.7.0
/// had it when it fits.
#[gpui::test]
fn on_a_mac_every_connection_screen_has_a_drag_handle_in_its_top_band(cx: &mut TestAppContext) {
    cx.update(|cx| cx.set_global(Chrome::Mac));
    let (cx, _) = app(cx, Route::Agents, world(), FakeRpc::new());
    let cases = connection_cases();
    for (width, height) in [(1000., 700.), (1000., 600.)] {
        cx.simulate_resize(size(px(width), px(height)));
        for case in &cases {
            set_connection(cx, case);
            match case.label {
                "pairing" => {
                    assert!(node("pair_pc.code").is_some(), "pairing shows code input");
                    assert!(node("pair_pc.name").is_some(), "pairing shows name input");
                    assert!(
                        node("pair_pc.submit").is_some(),
                        "pairing shows submit button"
                    );
                }
                "failed" | "failed_long" => assert!(
                    node("connection.retry").is_some(),
                    "{} shows retry button",
                    case.label
                ),
                "removed" => {
                    assert!(
                        node("connection.pair").is_some(),
                        "removed shows pair again"
                    );
                    assert!(node("connection.forget").is_some(), "removed shows forget");
                }
                _ => {}
            }
            assert_connection_drag_clear(cx, &format!("{} at {width}x{height}", case.label));
            let main = node("main").expect("main pane");
            let title = node("connection.title").expect("title");
            let content_bottom = match case.label {
                "pairing" => {
                    let submit = node("pair_pc.submit").expect("submit");
                    submit.bounds.y + submit.bounds.height + 20.
                }
                "failed" | "failed_long" => {
                    let retry = node("connection.retry").expect("retry");
                    retry.bounds.y + retry.bounds.height
                }
                "removed" => {
                    let pair = node("connection.pair").expect("pair again");
                    pair.bounds.y + pair.bounds.height
                }
                "update" | "outside" => {
                    let body = node("connection.body").expect("body");
                    body.bounds.y + body.bounds.height
                }
                _ => title.bounds.y + title.bounds.height,
            };
            let content_top = if case.label == "connecting" {
                // The 20 px spinner and 12 px flex gap sit above connection.title.
                title.bounds.y - 32.
            } else {
                title.bounds.y
            };
            let top_gap = content_top - main.bounds.y;
            // 0.7.0's centre: `main` less the 32 pt it pads below the content.
            let bottom_gap = (main.bounds.y + main.bounds.height - 32.) - content_bottom;
            assert!(
                (top_gap - bottom_gap).abs() <= 2.0,
                "{} at {width}x{height} remains centred in main: top_gap={top_gap}, bottom_gap={bottom_gap}",
                case.label
            );
        }
    }
}

/// K0.4: in a short window (and on the tall pairing form with error / long failed reason under Larger text + 125% zoom),
/// `connection.drag` stays non-zero in the top band and every action button stays visible or reachable by scrolling or
/// keyboard focus without intersecting `connection.drag`.
#[gpui::test]
fn on_a_mac_a_short_connection_screen_keeps_controls_clear_of_the_drag_handle(
    cx: &mut TestAppContext,
) {
    cx.update(|cx| cx.set_global(Chrome::Mac));
    let (cx, _) = app(cx, Route::Agents, world(), FakeRpc::new());
    let cases = connection_cases();
    for (width, height) in [(1000., 400.), (386., 420.)] {
        cx.simulate_resize(size(px(width), px(height)));
        for case in &cases {
            set_connection(cx, case);
            let ctx = format!("{} at {width}x{height}", case.label);
            assert_connection_drag_clear(cx, &ctx);
            assert_connection_controls_reachable(cx, case.label, &ctx);
        }
    }

    // Tallest cases at minimum window height (600) with Larger text + 125% zoom.
    larger_text_and_zoom(cx, true);
    for (width, height) in [(1000., 600.), (386., 600.)] {
        cx.simulate_resize(size(px(width), px(height)));
        for case in &cases {
            set_connection(cx, case);
            let ctx = format!("zoomed {} at {width}x{height}", case.label);
            assert_connection_drag_clear(cx, &ctx);
            assert_connection_controls_reachable(cx, case.label, &ctx);
        }
    }

    // Pairing with validation error shown: check short heights, zoomed 600 height, and keyboard follow_focus.
    larger_text_and_zoom(cx, false);
    cx.simulate_resize(size(px(1000.), px(700.)));
    set_connection(cx, &cases[0]);
    click(cx, "pair_pc.submit");
    assert!(
        node("pair_pc.problem").is_some(),
        "empty submit raises pairing validation error"
    );
    for (width, height) in [(1000., 400.), (386., 420.)] {
        cx.simulate_resize(size(px(width), px(height)));
        draw(cx);
        let ctx = format!("pairing-with-error at {width}x{height}");
        assert_connection_drag_clear(cx, &ctx);
        assert!(
            node("pair_pc.problem").is_some(),
            "{ctx}: problem stays shown"
        );
        assert_control_reachable(cx, "pair_pc.submit", &ctx);
    }

    // Tab to the clipped submit button: the scroll area brings it into view.
    cx.simulate_resize(size(px(1000.), px(400.)));
    draw(cx);
    let viewport = cx.update(|window, _| window.viewport_size());
    let submit = node("pair_pc.submit").expect("pair_pc.submit");
    assert!(
        !is_whole_in_view(&submit, viewport),
        "pair_pc.submit starts out of view at 1000x400: {:?}",
        submit.bounds
    );
    for _ in 0..12 {
        cx.simulate_keystrokes("tab");
        draw(cx);
        next_frame(cx);
        if node("pair_pc.submit").is_some_and(|node| node.focused) {
            break;
        }
    }
    let submit = node("pair_pc.submit").expect("pair_pc.submit after Tab");
    assert!(submit.focused, "Tab reaches pair_pc.submit");
    assert!(
        is_whole_in_view(&submit, viewport),
        "Tab brings pair_pc.submit whole into view: {:?}, visible={:?}",
        submit.bounds,
        submit.visible
    );
    let (areas, _) = drag_areas_in_top_band(cx, &["connection.drag"]);
    let drag_bottom = f32::from(areas[0].origin.y) + f32::from(areas[0].size.height);
    assert!(
        submit.bounds.y >= drag_bottom - 0.5,
        "Tab keeps pair_pc.submit below connection.drag (bottom {drag_bottom})"
    );
    scroll_connection(cx, 3000.);

    larger_text_and_zoom(cx, true);
    cx.simulate_resize(size(px(1000.), px(600.)));
    draw(cx);
    assert_connection_drag_clear(cx, "zoomed pairing-with-error at 1000x600");
    assert!(
        node("pair_pc.problem").is_some(),
        "zoomed pairing-with-error shows problem"
    );
    assert_control_reachable(
        cx,
        "pair_pc.submit",
        "zoomed pairing-with-error at 1000x600",
    );
    larger_text_and_zoom(cx, false);
}

/// K0.4, Windows: none of the connection screens expose `connection.drag`.
#[gpui::test]
fn on_windows_no_connection_screen_has_a_drag_handle(cx: &mut TestAppContext) {
    cx.update(|cx| cx.set_global(Chrome::Windows));
    let (cx, _) = app(cx, Route::Agents, world(), FakeRpc::new());
    for case in &connection_cases() {
        set_connection(cx, case);
        assert!(
            node("connection.title").is_some(),
            "{}: connection.title shows",
            case.label
        );
        let (areas, _) = drag_areas(cx, &["connection.drag"]);
        assert!(
            areas.is_empty(),
            "{} has no connection.drag on Windows",
            case.label
        );
    }
}

/// K0.4: on a Mac, the members panel's 56 pt header bar has `room.members.drag` in the empty space between
/// "Agents settings" and the hide button when beside the room.
#[gpui::test]
fn a_mac_members_panel_bar_moves_the_window_beside_the_room(cx: &mut TestAppContext) {
    cx.update(|cx| cx.set_global(Chrome::Mac));
    let (cx, _) = app(cx, Route::Room("r1".into()), world(), FakeRpc::new());
    cx.simulate_resize(size(px(1000.), px(700.)));
    draw(cx);
    assert!(
        node("room.members").is_some(),
        "members panel shows beside the room"
    );
    let (areas, inside) = drag_areas_in_top_band(cx, &["room.members.drag"]);
    assert_eq!(
        areas.len(),
        1,
        "members bar has room.members.drag in its top band"
    );
    assert!(
        inside.is_empty(),
        "no control lies in room.members.drag: {inside:?}"
    );
    assert_members_drag_between_controls(areas[0], "wide members bar");
}

/// K0.4: when the members panel opens as a narrow full-pane sheet covering `room.drag`, its own 56 pt bar exposes
/// `room.members.drag` in the top band (both normal and short heights) with zero interactive controls inside, really
/// occludes the room header controls behind it, and keeps its own settings and hide controls clickable.
#[gpui::test]
fn a_mac_narrow_members_sheet_has_a_drag_handle_in_its_top_band(cx: &mut TestAppContext) {
    cx.update(|cx| cx.set_global(Chrome::Mac));
    let (cx, _) = app(cx, Route::Room("r1".into()), world(), FakeRpc::new());
    cx.simulate_resize(size(px(386.), px(600.)));
    draw(cx);
    assert!(
        node("room.members").is_none(),
        "narrow sheet stays closed until asked for"
    );
    let panel_pos = cx
        .debug_bounds("room.panel")
        .expect("room.panel trigger")
        .center();
    click(cx, "room.panel");
    draw(cx);
    for (width, height) in [(386., 600.), (386., 420.)] {
        cx.simulate_resize(size(px(width), px(height)));
        draw(cx);
        let sheet = node("room.members").expect("the members sheet");
        let room = node("room").expect("the room");
        assert!(
            (sheet.bounds.x - room.bounds.x).abs() < 1.
                && (sheet.bounds.width - room.bounds.width).abs() < 1.,
            "{width}x{height}: sheet covers the room ({:?} over {:?})",
            sheet.bounds,
            room.bounds
        );
        let (areas, inside) =
            drag_areas_in_sheet_top_band(cx, "room.members", &["room.members.drag"]);
        assert_eq!(
            areas.len(),
            1,
            "{width}x{height}: narrow members sheet has room.members.drag in its top band"
        );
        assert!(
            inside.is_empty(),
            "{width}x{height}: no control in the sheet lies in room.members.drag: {inside:?}"
        );
        assert_members_drag_between_controls(areas[0], &format!("{width}x{height} sheet"));
    }

    // Prove the sheet really occludes `room.panel` behind it while its own Hide and Agents settings still work.
    cx.simulate_resize(size(px(386.), px(600.)));
    draw(cx);
    let sheet = node("room.members").expect("the members sheet").bounds;
    let (x, y) = (f32::from(panel_pos.x), f32::from(panel_pos.y));
    assert!(
        x >= sheet.x && x <= sheet.x + sheet.width && y >= sheet.y && y <= sheet.y + sheet.height,
        "room.panel ({panel_pos:?}) lies behind the sheet ({sheet:?})"
    );
    cx.simulate_click(panel_pos, gpui::Modifiers::none());
    draw(cx);
    assert!(
        node("room.members").is_some(),
        "clicking where room.panel sits behind the sheet does not toggle the sheet closed"
    );
    assert_eq!(
        cx.update(|_, cx| route::current(cx)),
        Route::Room("r1".into()),
        "clicking behind the sheet keeps the room route"
    );

    click(cx, "room.members.hide");
    draw(cx);
    assert!(
        node("room.members").is_none(),
        "room.members.hide still closes the sheet"
    );

    click(cx, "room.panel");
    draw(cx);
    assert!(node("room.members").is_some(), "reopened the members sheet");
    click(cx, "room.members.settings");
    draw(cx);
    assert_eq!(
        cx.update(|_, cx| route::current(cx)),
        Route::Settings(Section::Bots),
        "room.members.settings still opens Settings -> Agents"
    );
}

/// K0.4: at the 386 pt minimum width under 150% zoom or Larger text + 125% zoom, `room.members.drag` has zero margin
/// so it never pushes `room.members.hide` further right than 0.7.0.
#[gpui::test]
fn a_mac_zoomed_narrow_members_sheet_adds_no_margin_pushing_hide(cx: &mut TestAppContext) {
    cx.update(|cx| cx.set_global(Chrome::Mac));
    let (cx, _) = app(cx, Route::Room("r1".into()), world(), FakeRpc::new());
    cx.simulate_resize(size(px(386.), px(600.)));
    draw(cx);
    click(cx, "room.panel");
    draw(cx);

    type Scale = fn(&mut gpui::VisualTestContext);
    let cases: [(&str, Scale); 2] = [
        ("150% zoom", |cx| {
            use desktop_host::device_settings::TextSize;
            cx.update(|_, cx| {
                cx.set_global(crate::ui::style::Appearance {
                    text: TextSize::System,
                    ..crate::ui::style::appearance(cx)
                });
                let zoom = crate::zoom::Zoom::default().zoom_in().zoom_in().zoom_in();
                crate::ui::shell::set_rem(zoom, cx);
                cx.refresh_windows();
            });
            draw(cx);
        }),
        ("Larger + 125% zoom", |cx| {
            larger_text_and_zoom(cx, true);
            cx.update(|_, cx| cx.refresh_windows());
            draw(cx);
        }),
    ];

    for (label, apply) in cases {
        apply(cx);
        let sheet = node("room.members").expect("the members sheet");
        let settings = node("room.members.settings").expect("Agents settings link");
        let hide = node("room.members.hide").expect("hide button");
        let drag = cx
            .debug_bounds("room.members.drag")
            .expect("room.members.drag exists on Mac");
        let drag_left = f32::from(drag.origin.x);
        let drag_width = f32::from(drag.size.width);
        assert!(
            (drag_left - (settings.bounds.x + settings.bounds.width)).abs() <= 1.0,
            "{label}: no margin before room.members.drag (drag_left={drag_left}, settings_right={}, sheet={:?})",
            settings.bounds.x + settings.bounds.width,
            sheet.bounds
        );
        assert!(
            (hide.bounds.x - (drag_left + drag_width)).abs() <= 1.0,
            "{label}: no margin after room.members.drag (hide_x={}, drag_right={}, drag_width={drag_width}, hide={:?}, sheet={:?})",
            hide.bounds.x,
            drag_left + drag_width,
            hide.bounds,
            sheet.bounds
        );
        let (areas, inside) =
            drag_areas_in_sheet_top_band(cx, "room.members", &["room.members.drag"]);
        assert!(
            inside.is_empty(),
            "{label}: no control inside room.members.drag: {inside:?}"
        );
        if drag_width > 0. {
            assert_eq!(areas.len(), 1, "{label}: positive handle is in top band");
        }
    }
    larger_text_and_zoom(cx, false);
}

/// K0.4, Windows: the members panel bar has no drag handle beside the room or as a narrow sheet.
#[gpui::test]
fn a_windows_members_panel_bar_moves_nothing(cx: &mut TestAppContext) {
    cx.update(|cx| cx.set_global(Chrome::Windows));
    let (cx, _) = app(cx, Route::Room("r1".into()), world(), FakeRpc::new());
    cx.simulate_resize(size(px(1000.), px(700.)));
    draw(cx);
    assert!(node("room.members").is_some());
    assert!(
        drag_areas(cx, &["room.members.drag"]).0.is_empty(),
        "Windows wide members panel has no room.members.drag"
    );

    cx.simulate_resize(size(px(360.), px(600.)));
    draw(cx);
    click(cx, "room.panel");
    draw(cx);
    assert!(node("room.members").is_some());
    assert!(
        drag_areas(cx, &["room.members.drag"]).0.is_empty(),
        "Windows narrow members sheet has no room.members.drag"
    );
}
