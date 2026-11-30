//! K0.3 / K0.4 (plan 0.7.x): on a Mac, every screen's empty header space moves the window; on Windows none of these
//! handles exists, so the caption bar keeps its own drag strip. The global `window.drag.top` strip is not a screen
//! handle and cannot stand in for a missing one.

use gpui::TestAppContext;
use protocol::model::BotState;

use crate::model::state::AppState;
use crate::model::testing::FakeRpc;
use crate::motion::keyboard::Trigger;
use crate::ui::browser::panel::BrowserPanel;
use crate::ui::shell::route::{AccountAction, Navigate as _, Route, Section};
use crate::ui::shell::Chrome;
use crate::ui::testing::{
    app, app_with_panel, bot, drag_areas, drag_areas_in_top_band, draw, room, state,
};

/// Every `<screen>.drag` name a screen or side panel may expose. The chat header (owned by the Chat lane) is here so
/// the Chat route is covered; the browser panel and the exchange are side panels rather than routes, but their names
/// are here too so the Windows "none of these" check covers them as well. The global `window.drag.*` strips are
/// deliberately absent: a screen must have a handle of its own.
const SCREEN_DRAGS: &[&'static str] = &[
    "agents.drag",
    "projects.drag",
    "routines.drag",
    "rooms.drag",
    "room.drag",
    "settings.drag",
    "new_bot.drag",
    "bot_settings.drag",
    "chat.b1.drag",
    "browser.panel.drag",
    "exchange.drag",
];

/// One representative of every `Route` variant. One bot, one room and one routine keep the id-based routes (Chat,
/// Room, BotSettings, Account) on a real screen instead of bouncing home.
fn routes() -> Vec<Route> {
    vec![
        Route::Agents,
        Route::Projects,
        Route::Routines,
        Route::Rooms,
        Route::Room("r1".into()),
        Route::Settings(Section::General),
        Route::Account {
            account: "acct-1".into(),
            action: Some(AccountAction::SignIn),
        },
        Route::NewBot,
        Route::BotSettings("b1".into()),
        Route::Chat("b1".into()),
    ]
}

fn world() -> AppState {
    state(
        vec![bot("b1", "Forge", BotState::Idle)],
        vec![room("r1", "Growth", &["b1"])],
        vec![],
    )
}

/// K0.4: each Mac screen exposes at least one non-zero drag handle in its top band, and no interactive control lies
/// in any of the screen's drag handles.
#[gpui::test]
fn on_a_mac_every_route_has_a_window_drag_handle_in_its_top_band(cx: &mut TestAppContext) {
    cx.update(|cx| cx.set_global(Chrome::Mac));
    let (cx, _) = app(cx, Route::Agents, world(), FakeRpc::new());
    for route in routes() {
        cx.update(|_, cx| cx.navigate(route.clone()));
        draw(cx);
        let (areas, inside) = drag_areas_in_top_band(cx, SCREEN_DRAGS);
        assert!(
            !areas.is_empty(),
            "{route:?} has a non-zero drag handle in its top band"
        );
        assert!(
            inside.is_empty(),
            "{route:?}: no interactive control lies in a drag handle: {inside:?}"
        );
    }
}

/// K0.4, Windows stays byte-identical: no `<screen>.drag` handle exists under `Chrome::Windows`.
#[gpui::test]
fn on_windows_no_screen_has_a_window_drag_handle(cx: &mut TestAppContext) {
    cx.update(|cx| cx.set_global(Chrome::Windows));
    let (cx, _) = app(cx, Route::Agents, world(), FakeRpc::new());
    for route in routes() {
        cx.update(|_, cx| cx.navigate(route.clone()));
        draw(cx);
        let (areas, _) = drag_areas(cx, SCREEN_DRAGS);
        assert!(
            areas.is_empty(),
            "{route:?} has no <screen>.drag handle on Windows"
        );
    }
}

/// K0.3: on a Mac the browser panel header's empty middle moves the window, with a positive size and no button in
/// it; the switch and the settings/hide buttons keep their clicks.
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
}

/// K0.3, Windows: the browser panel's header has no drag handle.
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
