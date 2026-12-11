//! Settings in a window of its own on a Mac (plan M3a B3): ⌘, and the gear beside the PC switcher open one window, and a
//! second open brings that one forward. The window holds its own route, so a deep link (the setup banner's, a limit
//! notice's) lands in it while the main pane keeps what it shows. Windows keeps Settings inside its one window: nothing
//! here runs there, because [`init`] is called only on a Mac.

use gpui::{
    AnyWindowHandle, App, AppContext as _, Bounds, Context, FocusHandle, Global,
    InteractiveElement as _, IntoElement, ParentElement as _, Render, Role, Styled as _,
    Subscription, TitlebarOptions, Window, WindowBounds, WindowOptions, actions, div, px, size,
};

use crate::guard::guarded;
use crate::semantic::SemanticExt as _;
use crate::ui::shell::route::{Route, Section};
use crate::ui::shell::{Chrome, drags_the_window};
use crate::ui::style::{hsla, palette, window_background};

actions!(
    settings,
    [
        /// Opens the Settings window, or brings it forward (⌘, on a Mac).
        OpenSettings
    ]
);

/// How far down the window's content starts: the traffic lights sit above it, with room to spare, and the strip over
/// it moves the window.
const TOP: f32 = 44.;
/// The pane's inset and corner, as the main window's Mac panes have them.
const INSET: f32 = 6.;
const RADIUS: f32 = 10.;

/// Set once by [`init`]: this app gives Settings a window of its own.
struct Enabled;

impl Global for Enabled {}

/// The open window, if one is, and the route it shows.
#[derive(Default)]
struct State {
    window: Option<AnyWindowHandle>,
    route: Option<Route>,
}

impl Global for State {}

/// Gives Settings a window of its own: `navigate` to Settings or an account opens it, and `OpenSettings` opens it on
/// what it showed last. Called at start on a Mac only.
pub fn init(cx: &mut App) {
    cx.set_global(Enabled);
    cx.on_action(|_: &OpenSettings, cx: &mut App| {
        guarded("open Settings", || open_or_focus(route(cx), cx));
    });
}

/// Whether Settings is a window of its own now: a Mac that [`init`]ed it. Under Windows, and in every test that doesn't
/// ask, Settings is the main window's route.
pub fn on(cx: &App) -> bool {
    Chrome::of(cx) == Chrome::Mac && cx.has_global::<Enabled>()
}

/// The route the Settings window shows (General when it has none yet).
pub fn route(cx: &App) -> Route {
    cx.try_global::<State>()
        .and_then(|state| state.route.clone())
        .unwrap_or(Route::Settings(Section::General))
}

/// The section a Settings route is on.
fn section_of(route: &Route) -> Section {
    match route {
        Route::Settings(section) => *section,
        Route::Account { .. } => Section::Accounts,
        _ => Section::General,
    }
}

/// Opens the Settings window on `route` (`Route::Settings` or `Route::Account`), or, with one open, shows `route` in it
/// and brings it forward: there is never a second one. Whether one is open is the release observer's word alone: a
/// window can't be updated from inside its own handler (a click on one of its sections lands here), so a failed update
/// says nothing about it. The forward is deferred, to after the handler that asked.
pub fn open_or_focus(route: Route, cx: &mut App) {
    let state = cx.default_global::<State>();
    state.route = Some(route);
    let Some(handle) = state.window else {
        open(cx);
        return;
    };
    cx.refresh_windows();
    cx.defer(move |cx| {
        guarded("bring Settings forward", || {
            let _ = handle.update(cx, |_, window, _| window.activate_window());
        });
    });
}

/// The Settings window's account link has been followed: the route keeps the account but drops the action, so the same
/// link, pressed again, is a new wish (on Windows it is forgotten when the route moves back to the chat).
pub(crate) fn wish_met(cx: &mut App) {
    let state = cx.default_global::<State>();
    if let Some(Route::Account { action, .. }) = &mut state.route {
        *action = None;
    }
}

fn options(cx: &App) -> WindowOptions {
    WindowOptions {
        window_bounds: Some(WindowBounds::Windowed(Bounds::centered(
            None,
            size(px(960.), px(680.)),
            cx,
        ))),
        window_min_size: Some(size(px(720.), px(480.))),
        // As the main window's: no title bar drawn, and the lights where `Chrome` puts them.
        titlebar: Some(TitlebarOptions {
            title: Some("Settings".into()),
            appears_transparent: true,
            traffic_light_position: Chrome::Mac.traffic_lights(),
        }),
        app_owns_titlebar_drag: true,
        // The theme's backdrop, unchanged: every window takes the same.
        window_background: window_background(cx),
        inactive_frame_interval: None,
        ..WindowOptions::default()
    }
}

fn open(cx: &mut App) {
    let opened = gpui_kit::open_window(options(cx), cx, |window, cx| {
        crate::ui::style::give_backdrop(window, cx);
        let view = cx.new(|cx| SettingsView::new(window, cx));
        let focus = view.read(cx).focus.clone();
        focus.focus(window, cx);
        view
    });
    match opened {
        Ok((handle, view)) => {
            cx.global_mut::<State>().window = Some(handle);
            // Closing the window, by its button or otherwise, forgets it: the next open starts a new one on General.
            cx.observe_release(&view, move |_, cx| {
                guarded("forget the closed Settings window", || {
                    let state = cx.global_mut::<State>();
                    if state.window.map(|open| open.window_id()) == Some(handle.window_id()) {
                        state.window = None;
                        state.route = None;
                    }
                });
            })
            .detach();
        }
        Err(error) => {
            log::error!("Could not open the Settings window: {error:#}");
            cx.global_mut::<State>().window = None;
        }
    }
}

/// The window's content: Settings on the section its route names.
struct SettingsView {
    focus: FocusHandle,
    _hold_focus: Subscription,
}

impl SettingsView {
    fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let focus = cx.focus_handle();
        // Key bindings fire only while something in the window has focus (GPUI limit 17): the root takes it back.
        let hold_focus = cx.on_focus_lost(window, |this, window, cx| {
            guarded("hold focus in Settings", || this.focus.focus(window, cx));
        });
        Self {
            focus,
            _hold_focus: hold_focus,
        }
    }
}

impl Render for SettingsView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        #[cfg(any(test, feature = "test-driver"))]
        crate::test_driver::begin_frame();
        crate::motion::clock::begin_frame(cx);
        let section = section_of(&route(cx));
        let content = super::screen(section, window, cx);
        let colors = palette(cx);
        div()
            .semantic("settings.window", Role::Group)
            .track_focus(&self.focus)
            .size_full()
            .relative()
            .flex()
            .flex_col()
            // The frame under the pane, as the main window has it.
            .bg(hsla(colors.surface.frame))
            .pt(px(TOP))
            .px(px(INSET))
            .pb(px(INSET))
            .child(
                div()
                    .flex_1()
                    .min_h_0()
                    .flex()
                    .flex_col()
                    .overflow_hidden()
                    .bg(hsla(colors.surface.panel))
                    .rounded(px(RADIUS))
                    .border_t_1()
                    .border_color(hsla(crate::ui::shell::edge_color(colors)))
                    .child(content),
            )
            // The window moves from the strip the lights sit in.
            .child(drags_the_window(
                div().absolute().top_0().left_0().right_0().h(px(TOP)),
                Chrome::Mac,
                "window.drag.settings",
            ))
            .child(crate::motion::clock::painted())
    }
}

/// Runs `f` in the open Settings window, as an event of its own would.
#[cfg(test)]
pub(crate) fn in_window<R>(
    cx: &mut gpui::VisualTestContext,
    f: impl FnOnce(&mut Window, &mut App) -> R,
) -> R {
    let handle = cx
        .update(|_, cx| cx.try_global::<State>().and_then(|state| state.window))
        .expect("the Settings window");
    cx.update(|_, cx| handle.update(cx, |_, window, cx| f(window, cx)).unwrap())
}

/// Draws the open Settings window's next frame.
#[cfg(test)]
pub(crate) fn draw_window(cx: &mut gpui::VisualTestContext) {
    in_window(cx, |window, cx| window.draw(cx).clear(cx));
}

#[cfg(test)]
mod tests {
    use gpui::{Action as _, TestAppContext, VisualTestContext};

    use super::*;
    use crate::model::testing::FakeRpc;
    use crate::ui::shell::route::{AccountAction, Navigate as _};
    use crate::ui::testing::{app, click, draw, ids, node, state};

    /// The main window on Agents, with this app a Mac's: Settings is a window of its own.
    fn on_a_mac(cx: &mut TestAppContext) -> &mut VisualTestContext {
        let (cx, _) = app(
            cx,
            Route::Agents,
            state(vec![], vec![], vec![]),
            FakeRpc::new(),
        );
        cx.update(|_, cx| {
            cx.set_global(Chrome::Mac);
            init(cx);
        });
        draw(cx);
        cx
    }

    fn windows(cx: &mut VisualTestContext) -> usize {
        cx.update(|_, cx| cx.windows().len())
    }

    fn open_window_handle(cx: &mut VisualTestContext) -> Option<AnyWindowHandle> {
        cx.update(|_, cx| cx.try_global::<State>().and_then(|state| state.window))
    }

    use super::draw_window as draw_settings;

    #[gpui::test]
    fn a_second_open_brings_the_same_window_forward(cx: &mut TestAppContext) {
        let cx = on_a_mac(cx);
        assert_eq!(windows(cx), 1, "the main window");
        cx.update(|_, cx| open_or_focus(Route::Settings(Section::General), cx));
        assert_eq!(windows(cx), 2, "Settings opened");
        let first = open_window_handle(cx).expect("a handle");
        cx.update(|_, cx| open_or_focus(Route::Settings(Section::Devices), cx));
        cx.dispatch_action(OpenSettings);
        assert_eq!(windows(cx), 2, "no second Settings window");
        assert_eq!(open_window_handle(cx), Some(first), "the same one");
        assert_eq!(
            cx.update(|_, cx| route(cx)),
            Route::Settings(Section::Devices),
            "showing the section the second open asked for"
        );
    }

    #[gpui::test]
    fn navigate_to_settings_opens_the_window_and_the_main_pane_keeps_its_route(
        cx: &mut TestAppContext,
    ) {
        let cx = on_a_mac(cx);
        cx.update(|_, cx| cx.navigate(Route::Settings(Section::Notifications)));
        assert_eq!(windows(cx), 2);
        assert_eq!(
            cx.update(|_, cx| crate::ui::shell::route::current(cx)),
            Route::Agents,
            "the main pane stays where it was"
        );
        draw_settings(cx);
        assert!(node("settings.nav.notifications").is_some_and(|link| link.selected));
        assert_eq!(ids("settings.nav.").len(), 12);
    }

    #[gpui::test]
    fn an_account_link_opens_accounts_with_its_action(cx: &mut TestAppContext) {
        let cx = on_a_mac(cx);
        let link = Route::Account {
            account: "a1".into(),
            action: Some(AccountAction::Cap),
        };
        cx.update(|_, cx| cx.navigate(link.clone()));
        assert_eq!(windows(cx), 2);
        assert_eq!(
            cx.update(|_, cx| crate::ui::shell::route::settings_current(cx)),
            link,
            "Accounts reads the link's action from the Settings window"
        );
        assert_eq!(
            cx.update(|_, cx| crate::ui::shell::route::current(cx)),
            Route::Agents
        );
        draw_settings(cx);
        assert!(node("settings.nav.accounts").is_some_and(|nav| nav.selected));
    }

    #[gpui::test]
    fn closing_the_window_clears_it(cx: &mut TestAppContext) {
        let cx = on_a_mac(cx);
        cx.update(|_, cx| open_or_focus(Route::Settings(Section::Voice), cx));
        let handle = open_window_handle(cx).expect("open");
        cx.update(|_, cx| {
            handle
                .update(cx, |_, window, _| window.remove_window())
                .unwrap();
        });
        cx.run_until_parked();
        assert!(open_window_handle(cx).is_none(), "the handle is cleared");
        assert_eq!(
            cx.update(|_, cx| route(cx)),
            Route::Settings(Section::General),
            "and it opens on General again"
        );
        cx.update(|_, cx| open_or_focus(Route::Settings(Section::General), cx));
        assert_eq!(windows(cx), 2, "a new one opens");
    }

    /// A click on one of its own sections navigates from inside the Settings window's event: that is still the one
    /// window (a failed update of a window being updated once read as "closed", and a second one opened).
    #[gpui::test]
    fn a_section_picked_inside_the_window_stays_in_the_one_window(cx: &mut TestAppContext) {
        let cx = on_a_mac(cx);
        cx.update(|_, cx| open_or_focus(Route::Settings(Section::General), cx));
        let first = open_window_handle(cx).expect("open");
        super::in_window(cx, |_, cx| cx.navigate(Route::Settings(Section::Devices)));
        cx.run_until_parked();
        assert_eq!(windows(cx), 2, "no second Settings window");
        assert_eq!(open_window_handle(cx), Some(first));
        assert_eq!(
            cx.update(|_, cx| route(cx)),
            Route::Settings(Section::Devices)
        );
        draw_settings(cx);
        assert!(node("settings.nav.devices").is_some_and(|link| link.selected));
    }

    /// ⌘, (or the menu's Settings) while the Settings window is the one in front.
    #[gpui::test]
    fn open_settings_inside_the_window_stays_in_the_one_window(cx: &mut TestAppContext) {
        let cx = on_a_mac(cx);
        cx.update(|_, cx| open_or_focus(Route::Settings(Section::Voice), cx));
        let first = open_window_handle(cx).expect("open");
        super::in_window(cx, |window, cx| {
            window.dispatch_action(OpenSettings.boxed_clone(), cx)
        });
        cx.run_until_parked();
        assert_eq!(windows(cx), 2, "no second Settings window");
        assert_eq!(open_window_handle(cx), Some(first));
        assert_eq!(
            cx.update(|_, cx| route(cx)),
            Route::Settings(Section::Voice),
            "it keeps what it showed"
        );
    }

    /// The narrow rail has the gear too.
    #[gpui::test]
    fn the_narrow_rail_has_the_gear(cx: &mut TestAppContext) {
        let cx = on_a_mac(cx);
        cx.simulate_resize(gpui::size(gpui::px(500.), gpui::px(900.)));
        draw(cx);
        assert!(node("sidebar.settings").is_some(), "the gear");
        assert!(node("sidebar.nav.settings").is_none());
    }

    /// Windows keeps Settings in the main window: the route moves, and no window opens.
    #[gpui::test]
    fn under_windows_settings_stays_in_the_main_window(cx: &mut TestAppContext) {
        let cx = on_a_mac(cx);
        cx.update(|_, cx| cx.set_global(Chrome::Windows));
        cx.update(|_, cx| cx.navigate(Route::Settings(Section::Devices)));
        assert_eq!(windows(cx), 1);
        assert_eq!(
            cx.update(|_, cx| crate::ui::shell::route::current(cx)),
            Route::Settings(Section::Devices)
        );
    }

    /// A Mac's sidebar has four sections and the gear; the gear opens the window.
    #[gpui::test]
    fn the_sidebar_has_four_sections_and_a_gear(cx: &mut TestAppContext) {
        let cx = on_a_mac(cx);
        assert_eq!(ids("sidebar.nav.").len(), 4, "{:?}", ids("sidebar.nav."));
        assert!(node("sidebar.nav.settings").is_none());
        click(cx, "sidebar.settings");
        assert_eq!(windows(cx), 2, "the gear opened Settings");
    }

    /// Without a window of its own (Windows, or an app that didn't ask) the sidebar keeps its five and has no gear.
    #[gpui::test]
    fn without_a_settings_window_the_sidebar_is_unchanged(cx: &mut TestAppContext) {
        app(
            cx,
            Route::Agents,
            state(vec![], vec![], vec![]),
            FakeRpc::new(),
        );
        assert_eq!(ids("sidebar.nav.").len(), 5);
        assert!(node("sidebar.settings").is_none());
    }
}
