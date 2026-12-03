//! The screens' view tests (Phase 3 plan M5): the app's shell on a route, over a fake store, read back through the
//! semantic tree the test driver serves (each `semantic()` element's id, role, text and focus, as UI Automation sees
//! them). Sample data is invented: no real names, paths or accounts.

use std::sync::Arc;

use gpui::{AppContext as _, TestAppContext, VisualTestContext};
use protocol::model::{Autonomy, Bot, BotColor, BotShape, BotState, Provider, Room, Routine};

use crate::model::state::{AppState, Connection};
use crate::model::testing::FakeRpc;
use crate::test_driver::UiNode;
use crate::theme::Theme;
use crate::ui::shell::Shell;
use crate::ui::shell::data::{self, ShellData};
use crate::ui::shell::route::{Navigate as _, Route};

/// The app's window on `route`, connected, with `state` in the store and calls answered by `rpc`. Returns the window
/// and the handle that reads the calls made.
pub fn app(
    cx: &mut TestAppContext,
    route: Route,
    state: AppState,
    rpc: FakeRpc,
) -> (&mut VisualTestContext, Arc<FakeRpc>) {
    open(cx, route, state, rpc, false)
}

/// `app`, with the browser panel beside the main column, closed, as the app has it: the bots it reads, and its keys
/// (Ctrl+B, Escape).
pub fn app_with_panel(
    cx: &mut TestAppContext,
    route: Route,
    state: AppState,
    rpc: FakeRpc,
) -> (&mut VisualTestContext, Arc<FakeRpc>) {
    open(cx, route, state, rpc, true)
}

fn open(
    cx: &mut TestAppContext,
    route: Route,
    state: AppState,
    rpc: FakeRpc,
    with_panel: bool,
) -> (&mut VisualTestContext, Arc<FakeRpc>) {
    if with_panel {
        let bots = state.bots.clone();
        cx.update(|cx| {
            cx.set_global(crate::ui::browser::BrowserData {
                bots,
                ..Default::default()
            });
            crate::ui::browser::init(cx);
        });
    }
    let calls = cx.update(|cx| {
        gpui_kit::init(cx);
        cx.bind_keys(crate::keymap::field_tab(cx));
        cx.bind_keys(crate::keymap::bindings());
        cx.set_global(Theme::aegis().unwrap());
        crate::ui::style::show_type_scale(cx);
        crate::notices::init(cx);
        cx.set_global(ShellData {
            connection: data::Connection::Ready,
            ..ShellData::default()
        });
        cx.navigate(route);
        crate::motion::clock::fixed_step(1. / 60., cx);
        crate::ui::store::fake(cx, state, rpc)
    });
    let (_, cx) = cx.add_window_view(|window, cx| {
        let panel = with_panel.then(|| crate::ui::browser::panel::BrowserPanel::create(window, cx));
        let shell = cx.new(|cx| {
            let mut shell = Shell::new(window, cx);
            shell.set_panel(panel.map(Into::into), cx);
            shell
        });
        gpui_kit::component::Root::new(shell, window, cx)
    });
    draw(cx);
    (cx, calls)
}

/// Presses Tab `times` times: each time the keyboard is on an element `inside` takes for the sheet's, and it moves between
/// more than one (a sheet over the content keeps Tab inside it: gpui-kit's focus trap).
pub fn tab_stays_in(cx: &mut VisualTestContext, times: usize, inside: impl Fn(&str) -> bool) {
    let mut seen: Vec<String> = Vec::new();
    for _ in 0..times {
        cx.simulate_keystrokes("tab");
        draw(cx);
        let focused: Vec<String> = crate::test_driver::nodes()
            .into_iter()
            .filter(|node| node.focused)
            .map(|node| node.id)
            .collect();
        assert!(
            !focused.is_empty() && focused.iter().all(|id| inside(id)),
            "Tab stays in the sheet: {focused:?}"
        );
        for id in focused {
            if !seen.contains(&id) {
                seen.push(id);
            }
        }
    }
    assert!(
        seen.len() > 1,
        "Tab moves between the sheet's controls: {seen:?}"
    );
}

/// Runs what's pending, then draws a frame, so the semantic tree is current.
pub fn draw(cx: &mut VisualTestContext) {
    cx.run_until_parked();
    cx.update(|window, cx| window.draw(cx).clear(cx));
}

/// The platform's next frame, only if the last one asked for it (`request_animation_frame`): a test then sees what the
/// app draws with no other event to prompt it. Whether a frame was asked for.
pub fn next_frame(cx: &mut VisualTestContext) -> bool {
    let asked = cx.update(|window, cx| window.simulate_next_frame(cx)) > 0;
    if asked {
        draw(cx);
    }
    asked
}

/// The element with `id` in the last frame, as the test driver's snapshot has it.
pub fn node(id: &str) -> Option<UiNode> {
    crate::test_driver::nodes()
        .into_iter()
        .find(|node| node.id == id)
}

/// The text of the element with `id`; panics when it isn't on screen.
pub fn text(id: &str) -> String {
    node(id)
        .unwrap_or_else(|| panic!("{id} is not on screen"))
        .text
}

/// The ids on screen that start with `prefix`, in paint order.
pub fn ids(prefix: &str) -> Vec<String> {
    crate::test_driver::nodes()
        .into_iter()
        .map(|node| node.id)
        .filter(|id| id.starts_with(prefix))
        .collect()
}

/// Clicks the element with `id` and draws the next frame.
pub fn click(cx: &mut VisualTestContext, id: &'static str) {
    let bounds = cx
        .debug_bounds(id)
        .unwrap_or_else(|| panic!("{id} is not on screen"));
    cx.simulate_click(bounds.center(), gpui::Modifiers::none());
    draw(cx);
}

/// The dialog fit, which every dialog's view tests run (the README pictures' routine editor ran its Save off a 1000 x
/// 700 window): with the dialog open, at 1000 x 600, at 360 x 600 (the window's smallest), and at 1000 x 600 with Larger
/// text and the zoom at 125 % (a rem of 25 px), its title and each control in `footer` (its actions) sit whole inside the
/// window, not clipped by the body that scrolls between them. The window then goes back to its size and scale.
pub fn dialog_fits(cx: &mut VisualTestContext, footer: &[&str]) {
    fits(cx, None, footer);
}

/// `dialog_fits` after a failed save: the dialog's `problem` sits whole in the window too, above its actions, so the
/// person sees why however the body is scrolled (release review m2).
pub fn dialog_fits_with_problem(cx: &mut VisualTestContext, problem: &str, footer: &[&str]) {
    fits(cx, Some(problem), footer);
}

fn fits(cx: &mut VisualTestContext, problem: Option<&str>, footer: &[&str]) {
    let before = cx.update(|window, _| window.viewport_size());
    for (width, height, larger) in [
        (1000., 600., false),
        (360., 600., false),
        (1000., 600., true),
    ] {
        larger_text_and_zoom(cx, larger);
        cx.simulate_resize(gpui::size(gpui::px(width), gpui::px(height)));
        draw(cx);
        let at = if larger {
            format!("{width} x {height}, Larger text at 125 %")
        } else {
            format!("{width} x {height}")
        };
        let whole = |id: &str| {
            let control = node(id).unwrap_or_else(|| panic!("{id} is drawn at {at}"));
            let bounds = control.bounds;
            assert!(
                bounds.x >= 0.
                    && bounds.y >= 0.
                    && bounds.x + bounds.width <= width
                    && bounds.y + bounds.height <= height,
                "{id} sits inside the window at {at}: {bounds:?}"
            );
            assert_eq!(
                control.visible,
                Some(bounds),
                "{id} is whole at {at}, not clipped"
            );
            bounds
        };
        for id in ["dialog.title"].iter().chain(footer) {
            whole(id);
        }
        if let Some(problem) = problem {
            let said = whole(problem);
            for id in footer {
                let action = whole(id);
                assert!(
                    said.y + said.height <= action.y,
                    "{problem} sits above {id} at {at}: {said:?}, {action:?}"
                );
            }
        }
    }
    larger_text_and_zoom(cx, false);
    cx.simulate_resize(before);
    draw(cx);
}

/// Settings, Appearance's Larger text with the zoom at 125 % (a rem of 25 px) when `on`, else System text at 100 %:
/// the largest scale a dialog is checked at.
pub fn larger_text_and_zoom(cx: &mut VisualTestContext, on: bool) {
    use desktop_host::device_settings::TextSize;
    cx.update(|_, cx| {
        let text = if on {
            TextSize::Larger
        } else {
            TextSize::System
        };
        cx.set_global(crate::ui::style::Appearance {
            text,
            ..crate::ui::style::appearance(cx)
        });
        let zoom = crate::zoom::Zoom::default();
        let zoom = if on { zoom.zoom_in().zoom_in() } else { zoom };
        crate::ui::shell::set_rem(zoom, cx);
    });
}

/// Shows the window at a rem a person can reach: a text size (Settings, Appearance) and `steps` of zoom over 100 %.
pub fn scale(
    cx: &mut VisualTestContext,
    text: desktop_host::device_settings::TextSize,
    steps: usize,
) {
    cx.update(|_, cx| {
        cx.set_global(crate::ui::style::Appearance {
            text,
            ..crate::ui::style::appearance(cx)
        });
        let zoom = (0..steps).fold(crate::zoom::Zoom::default(), |zoom, _| zoom.zoom_in());
        crate::ui::shell::set_rem(zoom, cx);
        cx.refresh_windows();
    });
    draw(cx);
}

/// Every text size with every zoom from 100 % up: the scales that leave a screen less room.
pub fn scales() -> Vec<(desktop_host::device_settings::TextSize, usize)> {
    use desktop_host::device_settings::TextSize;
    [TextSize::System, TextSize::Large, TextSize::Larger]
        .into_iter()
        .flat_map(|text| (0..4).map(move |steps| (text, steps)))
        .collect()
}

/// A connected state with these bots, rooms and routines.
pub fn state(bots: Vec<Bot>, rooms: Vec<Room>, routines: Vec<Routine>) -> AppState {
    AppState {
        connection: Connection::Ready,
        bots,
        rooms,
        routines,
        ..AppState::default()
    }
}

/// A sample agent. Created in id order, so lists keep the order given.
pub fn bot(id: &str, name: &str, state: BotState) -> Bot {
    Bot {
        id: id.into(),
        name: name.into(),
        color: BotColor::Blue,
        shape: BotShape::Hexagon,
        instructions: String::new(),
        provider: Provider::Claude,
        model: "sonnet".into(),
        account_id: None,
        effective_account_id: None,
        using_fallback: None,
        autonomy: Autonomy::Ask,
        home_folder: format!("C:/Agents/{name}"),
        project_folder: None,
        browser: false,
        paused: state == BotState::Paused,
        can_message: Vec::new(),
        state,
        setup_reason: None,
        limited_until: None,
        created_at: format!("2026-11-01T09:00:0{}.000Z", id.len() % 10),
    }
}

/// A sample room with these agents.
pub fn room(id: &str, name: &str, bot_ids: &[&str]) -> Room {
    Room {
        id: id.into(),
        name: name.into(),
        bot_ids: bot_ids.iter().map(|id| (*id).to_owned()).collect(),
        everyone: false,
        created_at: Some("2026-11-02T09:00:00.000Z".into()),
    }
}

fn drag_bounds(
    cx: &mut VisualTestContext,
    names: &[&'static str],
) -> Vec<gpui::Bounds<gpui::Pixels>> {
    names
        .iter()
        .filter_map(|name| cx.debug_bounds(name))
        .collect()
}

fn intersects_any(
    bounds: &crate::test_driver::UiBounds,
    areas: &[gpui::Bounds<gpui::Pixels>],
) -> bool {
    areas.iter().any(|area| {
        let (x, y) = (f32::from(area.origin.x), f32::from(area.origin.y));
        let (w, h) = (f32::from(area.size.width), f32::from(area.size.height));
        bounds.x < x + w
            && x < bounds.x + bounds.width
            && bounds.y < y + h
            && y < bounds.y + bounds.height
    })
}

/// The window's drag areas (`drags_the_window`), and every control that lies in one: none may (a press there would
/// move the window instead of pressing it).
pub fn drag_areas(
    cx: &mut VisualTestContext,
    names: &[&'static str],
) -> (Vec<gpui::Bounds<gpui::Pixels>>, Vec<String>) {
    let areas = drag_bounds(cx, names);
    let inside = crate::test_driver::nodes()
        .into_iter()
        .filter(|node| node.interactive && intersects_any(&node.bounds, &areas))
        .map(|node| node.id)
        .collect();
    (areas, inside)
}

/// plan 0.7.K0.4: the drag handles `names` that sit, at a non-zero size, in the main pane's top band (its first
/// ~60 pt), and every interactive control that lies in any of `names` (in band or not). A screen passes only when it
/// has a handle of its own: the global `window.drag.top` strip is never one of `names`, so it cannot stand in for a
/// missing screen handle.
pub fn drag_areas_in_top_band(
    cx: &mut VisualTestContext,
    names: &[&'static str],
) -> (Vec<gpui::Bounds<gpui::Pixels>>, Vec<String>) {
    drag_areas_in_band(cx, None, names)
}

/// Like [`drag_areas_in_top_band`], for an occluding sheet `sheet_id` layered over `main`: interactive controls drawn
/// earlier inside `sheet_id`'s bounds are covered by the sheet and excluded, while the sheet's own controls remain
/// checked for intersection with `names`. Every area in `names` must lie inside the sheet, or it panics: a handle
/// outside it is not the sheet's. That the sheet really occludes what is behind it is for the caller to prove by a click.
pub fn drag_areas_in_sheet_top_band(
    cx: &mut VisualTestContext,
    sheet_id: &str,
    names: &[&'static str],
) -> (Vec<gpui::Bounds<gpui::Pixels>>, Vec<String>) {
    drag_areas_in_band(cx, Some(sheet_id), names)
}

fn drag_areas_in_band(
    cx: &mut VisualTestContext,
    occluded_by: Option<&str>,
    names: &[&'static str],
) -> (Vec<gpui::Bounds<gpui::Pixels>>, Vec<String>) {
    let areas = drag_bounds(cx, names);
    let nodes = crate::test_driver::nodes();
    let sheet = occluded_by.map(|sheet_id| {
        nodes
            .iter()
            .enumerate()
            .find(|(_, node)| node.id == sheet_id)
            .map(|(index, node)| (index, node.bounds))
            .unwrap_or_else(|| panic!("{sheet_id} is not on screen"))
    });
    if let (Some(sheet_id), Some((_, s))) = (occluded_by, sheet) {
        for area in &areas {
            let (x, y) = (f32::from(area.origin.x), f32::from(area.origin.y));
            let (w, h) = (f32::from(area.size.width), f32::from(area.size.height));
            assert!(
                x >= s.x - 0.5
                    && y >= s.y - 0.5
                    && x + w <= s.x + s.width + 0.5
                    && y + h <= s.y + s.height + 0.5,
                "drag area {area:?} must lie inside sheet {sheet_id} ({s:?})"
            );
        }
    }
    let main_top = nodes
        .iter()
        .find(|node| node.id == "main")
        .expect("the main pane")
        .bounds
        .y;
    let inside = nodes
        .into_iter()
        .enumerate()
        .filter(|(index, node)| {
            if !node.interactive {
                return false;
            }
            if let Some((sheet_index, s)) = sheet {
                let b = &node.bounds;
                let occluded = *index < sheet_index
                    && b.x >= s.x - 0.5
                    && b.y >= s.y - 0.5
                    && b.x + b.width <= s.x + s.width + 0.5
                    && b.y + b.height <= s.y + s.height + 0.5;
                if occluded {
                    return false;
                }
            }
            intersects_any(&node.bounds, &areas)
        })
        .map(|(_, node)| node.id)
        .collect();
    let top = areas
        .into_iter()
        .filter(|area| {
            let (w, h) = (f32::from(area.size.width), f32::from(area.size.height));
            let y = f32::from(area.origin.y);
            w > 0. && h > 0. && y >= main_top - 1. && y < main_top + 60.
        })
        .collect();
    (top, inside)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ui::primitives::button::Pill;
    use crate::ui::primitives::test_window;
    use gpui::IntoElement as _;

    #[gpui::test]
    fn the_semantic_tree_is_readable_in_view_tests(cx: &mut TestAppContext) {
        let cx = test_window(cx, |_, _| Pill::new("test.pill", "Save").into_any_element());
        draw(cx);
        let pill = node("test.pill").expect("the pill is in the tree");
        assert_eq!((pill.role.as_str(), pill.text.as_str()), ("Button", "Save"));
    }

    #[gpui::test]
    #[should_panic(expected = "must lie inside sheet")]
    fn drag_areas_in_sheet_top_band_rejects_a_handle_outside_the_sheet(cx: &mut TestAppContext) {
        use crate::semantic::SemanticExt as _;
        use gpui::{InteractiveElement as _, ParentElement as _, Role, Styled as _, div, px};
        let cx = test_window(cx, |_, _| {
            div()
                .semantic("main", Role::Main)
                .w(px(600.))
                .h(px(400.))
                .relative()
                .child(
                    div()
                        .debug_selector(|| "outside.drag".to_owned())
                        .absolute()
                        .top_0()
                        .left_0()
                        .w(px(100.))
                        .h(px(50.)),
                )
                .child(Pill::new("behind", "Behind"))
                .child(
                    div()
                        .semantic("sheet", Role::Complementary)
                        .absolute()
                        .top_0()
                        .left(px(300.))
                        .w(px(300.))
                        .h(px(400.)),
                )
                .into_any_element()
        });
        draw(cx);
        drag_areas_in_sheet_top_band(cx, "sheet", &["outside.drag"]);
    }
}
