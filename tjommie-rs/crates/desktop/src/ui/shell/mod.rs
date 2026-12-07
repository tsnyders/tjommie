//! The app shell (Phase 3 plan T2.1; navigation-shell.html, `app-shell.tsx`): the stone frame, the sidebar, and the
//! main column, which shows the route's screen, or the connection screen while there is no connection, with the
//! browser panel's slot beside it. The caption buttons are drawn in GPUI over the window's control areas, so Windows
//! still handles them (snap layouts included).

pub mod connection;
pub mod data;
pub mod pair_pc;
pub mod route;
mod sidebar;

use gpui::prelude::FluentBuilder as _;
use gpui::{
    AbsoluteLength, AnyElement, AnyView, App, Context, DefiniteLength, FocusHandle, Global,
    InteractiveElement, IntoElement, MouseButton, ParentElement as _, Pixels, Point, Render, Rgba,
    Role, StatefulInteractiveElement as _, Styled as _, Subscription, Window, WindowControlArea,
    div, point, px, svg,
};

use self::data::ShellData;
use self::route::Route;
use crate::guard::guarded;
use crate::keymap::{Dismiss, ZoomIn, ZoomOut, ZoomReset};
use crate::model::panel_layout::is_overlay;
use crate::semantic::SemanticExt as _;
use crate::theme::{Palette, Theme};
use crate::ui::style::{hsla, r, shadows};
use crate::zoom::Zoom;
use gpui_kit::component::WindowExt as _;

/// Below this width, in design px, the window is narrow (`sm` in the TypeScript): the sidebar becomes the compact
/// navigation and the side panels (the browser panel, an exchange, a room's members) open as sheets over the content.
pub const NARROW: f32 = 640.;

/// Whether `window` is narrow: under 640 design px wide at its rem, which the zoom and the text size (Settings,
/// Appearance) both scale (M7 review n7).
pub fn narrow(window: &Window) -> bool {
    let zoom = f32::from(window.rem_size()) / 16.;
    f32::from(window.viewport_size().width) / zoom.max(0.1) < NARROW
}

/// plan 0.7.K0.5: what a press on a Mac drag handle does. macOS hides the title bar in full-screen, so a press there
/// must neither move nor zoom the window; otherwise a double-click zooms (or minimizes, as System Settings says) and a
/// single press starts a move. A pure function, so the full-screen decision is unit-testable on every CI OS.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum DragAction {
    Nothing,
    Move,
    Zoom,
}

// What the last press on a drag handle did, for a test: the test window can't be moved, so the press's decision is
// what there is to see.
#[cfg(test)]
thread_local! {
    static LAST_DRAG: std::cell::Cell<Option<DragAction>> = const { std::cell::Cell::new(None) };
}

fn drag_action(fullscreen: bool, click_count: usize) -> DragAction {
    if fullscreen {
        return DragAction::Nothing;
    }
    if click_count == 2 {
        DragAction::Zoom
    } else {
        DragAction::Move
    }
}

/// The Mac's narrow rail width in points: 88 to clear the traffic lights, 56 in full-screen where macOS hides them
/// (plan 0.7.K0.5). Points, not rems: the lights don't follow the zoom.
fn mac_rail(fullscreen: bool) -> f32 {
    if fullscreen { 56. } else { MAC_RAIL }
}

/// plan 0.7.K0.2: the shell's outer frame fill. An inactive window uses `glass.frame_inactive`, which wins over an
/// agent needing you; an active window warms the frame with `glass.frame_need` while any agent waits on the person;
/// otherwise the theme's ordinary frame. `style.rs` already swaps the two frame fields for solid fills under Reduce
/// transparency, so this reads the fills as shown. Aegis passes its own colours through (frame_need == frame_inactive
/// == surface.frame), so it looks exactly as in 0.7.0.
fn frame_fill(palette: &Palette, needs_you: bool, active: bool) -> Rgba {
    if !active {
        palette.glass.frame_inactive
    } else if needs_you {
        palette.glass.frame_need
    } else {
        palette.surface.frame
    }
}

/// plan 0.7.K0.2: a panel's top/inner lit border. Aegis's `glass.edge` is fully transparent, so where its alpha is 0
/// the main pane keeps exactly today's `overlay.highlight` border colour; Kiln's lit edge is drawn only when it has
/// alpha. That alpha test is the least invasive way to keep Aegis byte-identical (plan 0.7.K0.2's chosen approach).
fn edge_color(palette: &Palette) -> Rgba {
    if palette.glass.edge.a > 0. {
        palette.glass.edge
    } else {
        palette.overlay.highlight
    }
}

/// plan 0.7.K0.2: what the shell and sidebar painted this frame, so the glass view tests can assert which Glass role
/// each surface used. A colour has no place in the semantic tree, so test builds record the decisions here; a release
/// build records nothing.
#[cfg(test)]
#[derive(Clone, Copy, Default)]
pub(crate) struct GlassPaint {
    pub frame: Rgba,
    pub edge: Rgba,
    pub selection: Rgba,
    pub need_glow: Option<Rgba>,
}

#[cfg(test)]
thread_local! {
    static GLASS_PAINT: std::cell::Cell<GlassPaint> =
        std::cell::Cell::new(GlassPaint::default());
}

#[cfg(test)]
pub(crate) fn reset_glass_paint() {
    GLASS_PAINT.with(|cell| cell.set(GlassPaint::default()));
}

#[cfg(test)]
pub(crate) fn paint_glass(update: impl FnOnce(&mut GlassPaint)) {
    GLASS_PAINT.with(|cell| {
        let mut paint = cell.get();
        update(&mut paint);
        cell.set(paint);
    });
}

#[cfg(test)]
pub(crate) fn glass_paint() -> GlassPaint {
    GLASS_PAINT.with(|cell| cell.get())
}

/// The window's frame around the sidebar and the panes, by platform (macOS plan M2.M2, from the owner's first launch on
/// a Mac). Windows draws its own caption bar: a 32 px strip above the panes with Minimize, Maximize and Close at its
/// right, the panes 12 px in with the theme's panel corners, and a 272 px sidebar. A Mac has no title bar and no caption
/// buttons: macOS draws the traffic lights, and they sit in the 264 px sidebar on the panes' toolbar line
/// ([`TRAFFIC_LIGHTS`]); the panes are 6 px in from the window's edge with 10 px corners, concentric with its 16 px
/// corner; the wordmark starts below the lights (design/macos/aegis, frame 1). The lights don't follow the zoom, so
/// what clears them is in points, not rems. A window takes its build's platform's; a test sets either.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Chrome {
    Windows,
    Mac,
}

impl Global for Chrome {}

impl Default for Chrome {
    /// This build's platform's.
    fn default() -> Self {
        if cfg!(target_os = "macos") {
            Chrome::Mac
        } else {
            Chrome::Windows
        }
    }
}

/// Where a Mac window's close button goes (GPUI's `traffic_light_position`: the top-left corner of the button's frame).
/// The lights centre on y 32, the panes' toolbar line (the design draws them at y 26). On current macOS they are 14 pt
/// at a 23 pt pitch (the owner's MacBook), so the three span x 20 to 80, inside the sidebar and the rail.
pub const TRAFFIC_LIGHTS: Point<Pixels> = point(px(20.), px(24.));

/// A Mac's narrow rail: the traffic lights end near x 80, and 8 pt more (M2.M2 review I2).
const MAC_RAIL: f32 = 88.;

/// Makes `element` a handle for the window on a Mac, where the app owns the title bar's drag (`app_owns_titlebar_drag`):
/// pressing it moves the window (AppKit follows the mouse until it's released), and a double-click does what System
/// Settings says for a title bar (zoom or minimize). Only for an area with no button in it: the move takes the mouse's
/// release, so a button there would lose its click (M2.M2 review I1). On Windows it does nothing: the caption bar's drag
/// strip moves the window. In full-screen it does nothing either, as macOS hides the title bar (plan 0.7.K0.5).
/// `name` finds it in a test.
pub(crate) fn drags_the_window<E: InteractiveElement>(element: E, chrome: Chrome, name: &str) -> E {
    if chrome != Chrome::Mac {
        return element;
    }
    let name = name.to_owned();
    element
        .debug_selector(move || name)
        .on_mouse_down(MouseButton::Left, |event, window, _| {
            guarded("move the window", || {
                // plan 0.7.K0.5: in full-screen macOS hides the title bar, so a press here must not move/zoom it.
                let action = drag_action(window.is_fullscreen(), event.click_count);
                #[cfg(test)]
                LAST_DRAG.with(|last| last.set(Some(action)));
                match action {
                    DragAction::Nothing => {}
                    DragAction::Zoom => window.titlebar_double_click(),
                    DragAction::Move => window.start_window_move(),
                }
            });
        })
}

impl Chrome {
    /// The window's (a test's choice), or this build's platform's.
    pub fn of(cx: &App) -> Chrome {
        cx.try_global::<Chrome>().copied().unwrap_or_default()
    }

    /// The window's narrowest, in points: Windows' 360, and on a Mac 26 more (its rail is 32 wider than Windows' 56, its
    /// inset 6 narrower than 12), so the content keeps Windows' 292 and the narrow chat header still fits (the Mac run of
    /// `a_narrow_window_folds_pause_and_settings_into_more`, M2.M2 round 1).
    pub fn min_width(self) -> f32 {
        match self {
            Chrome::Windows => 360.,
            Chrome::Mac => 386.,
        }
    }

    /// Where macOS puts the traffic lights; `None` where the app draws its own caption buttons.
    pub fn traffic_lights(self) -> Option<Point<Pixels>> {
        (self == Chrome::Mac).then_some(TRAFFIC_LIGHTS)
    }

    /// Whether the app draws the caption bar: its drag strip and Minimize, Maximize and Close.
    fn caption_bar(self) -> bool {
        self == Chrome::Windows
    }

    /// The panes' top edge: under the caption bar, or 6 pt from the top on a Mac, beside the traffic lights.
    fn top(self, theme: &Theme) -> DefiniteLength {
        match self {
            Chrome::Windows => r(theme.size.titlebar_height).into(),
            Chrome::Mac => px(6.).into(),
        }
    }

    /// Between the panes, and between them and the window's right and bottom edges.
    fn inset(self, theme: &Theme) -> DefiniteLength {
        match self {
            Chrome::Windows => r(theme.space.s12).into(),
            Chrome::Mac => px(6.).into(),
        }
    }

    fn radius(self, theme: &Theme) -> AbsoluteLength {
        match self {
            Chrome::Windows => r(theme.radius.panel).into(),
            Chrome::Mac => px(10.).into(),
        }
    }

    /// The sidebar's width, in design px (rems at the zoom).
    fn sidebar(self, theme: &Theme) -> f32 {
        match self {
            Chrome::Windows => theme.size.sidebar,
            Chrome::Mac => 264.,
        }
    }

    /// Above the wordmark: on a Mac, room for the traffic lights' row and a gap under it. In full-screen macOS hides the
    /// lights, so the clearance collapses; Windows ignores `fullscreen` (plan 0.7.K0.5).
    fn sidebar_top(self, theme: &Theme, fullscreen: bool) -> DefiniteLength {
        match self {
            Chrome::Windows => r(theme.space.s24).into(),
            Chrome::Mac => px(if fullscreen { 16. } else { 64. }).into(),
        }
    }

    /// The compact rail's width: on a Mac wide enough for the traffic lights ([`mac_rail`]); Windows ignores
    /// `fullscreen` (plan 0.7.K0.5).
    fn rail(self, theme: &Theme, fullscreen: bool) -> DefiniteLength {
        match self {
            Chrome::Windows => r(theme.space.s56).into(),
            Chrome::Mac => px(mac_rail(fullscreen)).into(),
        }
    }

    /// Above the rail's first link: under the caption bar, or under the traffic lights on a Mac. In full-screen the
    /// lights are hidden, so the clearance collapses; Windows ignores `fullscreen` (plan 0.7.K0.5).
    fn rail_top(self, theme: &Theme, fullscreen: bool) -> DefiniteLength {
        match self {
            Chrome::Windows => r(theme.size.titlebar_height + theme.space.s8).into(),
            Chrome::Mac => px(if fullscreen { 16. } else { 52. }).into(),
        }
    }
}

/// The content area's width beside the sidebar (the compact one in a narrow window), in design px: what the main column
/// and a side panel beside it share.
pub fn room(window: &Window, cx: &App) -> f32 {
    let theme = crate::ui::style::theme(cx);
    let chrome = Chrome::of(cx);
    let zoom = f32::from(window.rem_size()) / 16.;
    let viewport = f32::from(window.viewport_size().width) / zoom.max(0.1);
    // plan 0.7.K0.5: a full-screen Mac hides the traffic lights, so its narrow rail narrows to 56 pt. Windows keeps
    // its own width whatever `fullscreen` says.
    let fullscreen = window.is_fullscreen();
    let (beside, inset) = match (narrow(window), chrome) {
        (true, Chrome::Windows) => (theme.space.s56, theme.space.s12),
        (true, Chrome::Mac) => (mac_rail(fullscreen) / zoom.max(0.1), 6. / zoom.max(0.1)),
        (false, Chrome::Windows) => (theme.size.sidebar, theme.space.s12),
        (false, Chrome::Mac) => (chrome.sidebar(theme), 6. / zoom.max(0.1)),
    };
    viewport - beside - inset
}

/// Whether the chat's side panels (the browser panel, an exchange) go over the main column as sheets instead of beside
/// it: in a narrow window, and wherever the content area is under 1000 design px, too little for the chat to keep its 480
/// beside one (0.5.x's overlay, `panel_layout::is_overlay`). Beside one, the chat never gets narrower than that, so its
/// rows never wrap a letter a line (the README screenshot run, 1000 x 700).
pub fn overlaid(window: &Window, cx: &App) -> bool {
    narrow(window) || is_overlay(f64::from(room(window, cx)))
}

/// The keyboard's way into a side panel lying over the content as a sheet, and back out. When the sheet starts covering
/// the content, the keyboard goes into it (its trap, gpui-kit's focus trap, keeps Tab there), so nobody types into what
/// it hides; when it closes with the keyboard inside, the keyboard goes back to where it was, the sheet's opener.
#[derive(Default)]
pub struct SheetFocus {
    opener: Option<FocusHandle>,
    open: bool,
    covering: bool,
}

impl SheetFocus {
    /// Each frame: whether the sheet is `open`, whether it lies `over` the content, and its trap's focus.
    pub fn follow(
        &mut self,
        open: bool,
        over: bool,
        trap: &FocusHandle,
        window: &mut Window,
        cx: &mut App,
    ) {
        let covering = open && over;
        if covering && !self.covering && !trap.contains_focused(window, cx) {
            self.opener = window.focused(cx);
            let trap = trap.clone();
            window.defer(cx, move |window, cx| {
                guarded("give the keyboard to a sheet", || trap.focus(window, cx));
            });
        }
        if self.open && !open {
            let opener = self.opener.take();
            if let Some(opener) = opener
                && trap.contains_focused(window, cx)
            {
                window.defer(cx, move |window, cx| {
                    guarded("give the keyboard back to a sheet's opener", || {
                        opener.focus(window, cx)
                    });
                });
            }
        }
        self.open = open;
        self.covering = covering;
    }
}

/// The rem follows the zoom and the text size (Settings, Appearance): gpui-kit's root sets the window's rem from its
/// theme's font size every frame.
pub fn set_rem(zoom: Zoom, cx: &mut App) {
    let scale = crate::ui::style::appearance(cx).text_scale();
    gpui_kit::component::Theme::global_mut(cx).font_size = px(zoom.rem_px(1.0) * scale);
}

/// The log's `ui ready` line is written once: the first frame with the connection ready (Phase 3 plan T7.4, cold start).
static UI_READY: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

pub struct Shell {
    focus: FocusHandle,
    zoom: Zoom,
    /// The browser panel (T3.7), beside the main column while a chat shows it.
    panel: Option<AnyView>,
    _hold_focus: Subscription,
    _blur: Subscription,
}

impl Shell {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let focus = cx.focus_handle();
        focus.focus(window, cx);
        // Key bindings fire only while something in the window has focus (GPUI limit 17): the root takes it back.
        let hold_focus = cx.on_focus_lost(window, |this, window, cx| {
            guarded("hold focus", || this.focus.focus(window, cx));
        });
        // Dictation that has heard something stops when the window loses focus, as 0.5.x's did (M4 re-review R2).
        // Repaint on activation change so Kiln switches between `glass.frame_inactive` and the active frame at once
        // (plan 0.7.K0.2).
        let blur = cx.observe_window_activation(window, |_, window, cx| {
            guarded("stop dictation behind another window", || {
                if !window.is_window_active() {
                    crate::ui::chat::voice::blur(cx);
                }
                cx.notify();
            });
        });
        Self {
            focus,
            zoom: Zoom::default(),
            panel: None,
            _hold_focus: hold_focus,
            _blur: blur,
        }
    }

    /// Puts the browser panel beside the main column, or takes it away.
    pub fn set_panel(&mut self, panel: Option<AnyView>, cx: &mut Context<Self>) {
        self.panel = panel;
        cx.notify();
    }

    fn zoom_to(&mut self, zoom: Zoom, cx: &mut Context<Self>) {
        self.zoom = zoom;
        set_rem(zoom, cx);
        cx.notify();
    }
}

impl Render for Shell {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        #[cfg(any(test, feature = "test-driver"))]
        crate::test_driver::begin_frame();
        #[cfg(test)]
        reset_glass_paint();
        crate::motion::clock::begin_frame(cx);
        let route = route::current(cx);
        // An avatar flying into a chat header, over everything (motion.html "shared elements").
        let flight = crate::motion::flight::frame(&route, window, cx);
        let data = cx.try_global::<ShellData>().cloned().unwrap_or_default();
        let narrow = narrow(window);
        let sidebar = if narrow {
            sidebar::compact(&route, &data, window, cx)
        } else {
            sidebar::sidebar(&route, &data, window, cx)
        };
        let remote_only = pair_pc::remote_only(cx);
        // A locked Mac shows nothing of its chats, not even their names in the sidebar.
        let locked = crate::ui::unlock::locked(cx);
        let sidebar = if locked {
            div().into_any_element()
        } else {
            sidebar
        };
        // 0.7.2: a paired device's Settings opens while its PC can't be reached; its PC sections say why in their place.
        let settings = matches!(route, Route::Settings(_) | Route::Account { .. })
            && connection::keeps_settings(&data.connection, remote_only);
        let words = connection::words(
            &data.connection,
            data.host.as_deref(),
            &data.saved,
            remote_only,
        );
        // Dialogs and sheets draw on the window's own layers, above this shell: locked, they close, even one a shortcut
        // opens meanwhile. What they held is dropped, as a lock should.
        if locked && (window.has_active_dialog(cx) || window.has_active_sheet(cx)) {
            window.defer(cx, |window, cx| {
                guarded("close dialogs while locked", || {
                    window.close_all_dialogs(cx);
                    window.close_sheet(cx);
                });
            });
        }
        let shown = if locked {
            crate::ui::unlock::screen(window, cx)
        } else {
            match words.filter(|_| !settings) {
                Some(words) => connection::screen(&data, words, window, cx),
                None => screen(&route, window, cx),
            }
        };
        if data.connection == data::Connection::Ready
            && !UI_READY.swap(true, std::sync::atomic::Ordering::Relaxed)
        {
            log::info!("ui ready");
        }
        let status = connection::status_pill(&data.connection, window, cx);
        // The account notice a chat raised is the app's, as `sign-in-toast.tsx`'s viewport was: it stays through a
        // navigation for its 8 s (M4 review A9).
        let notice = crate::ui::chat::sign_in_toast::view(cx);
        let toasts = crate::ui::primitives::toast::toasts(window, cx);
        // Where the content is too narrow for both, a side panel lies over the main column; the browser panel also while
        // its browser is expanded to fill the content area.
        let side_over = overlaid(window, cx);
        let panel_over = crate::ui::browser::panel::BrowserPanel::over_chat(window, cx);
        let chrome = Chrome::of(cx);
        let theme = cx.global::<Theme>();
        let colors = crate::ui::style::palette(cx);
        // plan 0.7.K0.2: reuse the sidebar's own "needs you" rule, and read the window's active state, to pick the
        // frame's Glass role; the lit edge is chosen the same way. Read every frame, so leaving full-screen or
        // refocusing restores at once (plan 0.7.K0.5).
        let fullscreen = window.is_fullscreen();
        let active = window.is_window_active();
        let needs_you = sidebar::any_needs_you(&data.recents);
        let frame = frame_fill(colors, needs_you, active);
        let edge = edge_color(colors);
        #[cfg(test)]
        paint_glass(|paint| {
            paint.frame = frame;
            paint.edge = edge;
        });
        div()
            .semantic("root", Role::Group)
            .track_focus(&self.focus)
            .on_action(cx.listener(|this, _: &ZoomIn, _, cx| {
                guarded("zoom in", || this.zoom_to(this.zoom.zoom_in(), cx));
            }))
            .on_action(cx.listener(|this, _: &ZoomOut, _, cx| {
                guarded("zoom out", || this.zoom_to(this.zoom.zoom_out(), cx));
            }))
            .on_action(cx.listener(|this, _: &ZoomReset, _, cx| {
                guarded("reset the zoom", || this.zoom_to(Zoom::default(), cx));
            }))
            // Escape closes an open exchange first, wherever the focus is, giving the keyboard back to the link that
            // opened it; with none open, Escape goes on to the browser panel's handler (M4 review A5).
            .on_action(|_: &Dismiss, window, cx| {
                guarded("close the exchange by Escape", || {
                    if !crate::ui::chat::exchange::dismiss(window, cx) {
                        cx.propagate();
                    }
                });
            })
            .size_full()
            .relative()
            .flex()
            .bg(hsla(frame))
            .child(sidebar)
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .h_full()
                    .flex()
                    .gap(chrome.inset(theme))
                    .pt(chrome.top(theme))
                    .pr(chrome.inset(theme))
                    .pb(chrome.inset(theme))
                    .child(
                        div()
                            .semantic("main", Role::Main)
                            .flex_1()
                            .min_w_0()
                            .relative()
                            .flex()
                            .flex_col()
                            .overflow_hidden()
                            .bg(hsla(colors.surface.panel))
                            .rounded(chrome.radius(theme))
                            .border_t_1()
                            .border_color(hsla(edge))
                            .shadow(shadows(&theme.shadow.light.glass))
                            .child(shown)
                            .children(status),
                    )
                    // An open exchange takes the right panel's place (T4.1); the panel stays drawn, closed, beside it.
                    // Where the content is too narrow for both, they open as sheets over the main column (`overlaid`).
                    .relative()
                    // Locked, neither panel shows: an exchange or a page could be open when the owner steps away.
                    .children(
                        crate::ui::chat::exchange::side(cx)
                            .filter(|_| !locked)
                            .map(|side| sheet(side, side_over, chrome, theme)),
                    )
                    .when_some(self.panel.clone().filter(|_| !locked), |column, panel| {
                        column.child(sheet(panel, panel_over, chrome, theme))
                    }),
            )
            // On a Mac, macOS draws the traffic lights, and the window moves from the top's empty parts: the sidebar above
            // the wordmark (or the rail above its links) and the 6 pt over the panes. Nothing in them is a button. In
            // full-screen macOS hides the title bar, so no drag strips are added (plan 0.7.K0.5).
            .when(chrome == Chrome::Mac && !fullscreen, |shell| {
                let (width, height) = if narrow {
                    (
                        chrome.rail(theme, fullscreen),
                        chrome.rail_top(theme, fullscreen),
                    )
                } else {
                    (
                        r(chrome.sidebar(theme)).into(),
                        chrome.sidebar_top(theme, fullscreen),
                    )
                };
                shell
                    .child(drags_the_window(
                        div().absolute().top_0().left_0().w(width).h(height),
                        chrome,
                        "window.drag.sidebar",
                    ))
                    // From the sidebar's edge: the two never overlap, or a press in both would move the window
                    // twice, and a double-click would zoom it and back (M2.M2 re-review m1).
                    .child(drags_the_window(
                        div()
                            .absolute()
                            .top_0()
                            .left(width)
                            .right_0()
                            .h(chrome.top(theme)),
                        chrome,
                        "window.drag.top",
                    ))
            })
            .when(chrome.caption_bar(), |shell| {
                shell
                    .child(
                        div()
                            .absolute()
                            .top_0()
                            .left_0()
                            .right(px(3.0 * theme.size.caption_button_width))
                            .h(px(theme.size.titlebar_height))
                            .window_control_area(WindowControlArea::Drag),
                    )
                    .child(caption_buttons(theme))
            })
            // Nor do toasts, the account notice or a flying avatar while locked: each can carry a chat's words or face.
            .when(!locked, |shell| shell.child(toasts))
            .children(notice.filter(|_| !locked).map(|notice| {
                // Under the chat header's line, at the main column's right.
                div()
                    .absolute()
                    .top(chrome.top(theme))
                    .pt(r(theme.space.s56))
                    .right(r(theme.space.s28))
                    .child(notice)
            }))
            .children(flight.filter(|_| !locked))
            .child(crate::motion::clock::painted())
    }
}

/// A side panel beside the main column, or `over` it as a sheet, its right edge at the column's: the panel keeps its own
/// width within the content area, takes the pointer and keeps the keyboard (each panel's own trap, `SheetFocus`).
fn sheet(panel: AnyView, over: bool, chrome: Chrome, theme: &Theme) -> AnyElement {
    if over {
        div()
            .absolute()
            .top(chrome.top(theme))
            .bottom(chrome.inset(theme))
            .left_0()
            .right(chrome.inset(theme))
            .flex()
            .justify_end()
            .child(panel)
            .into_any_element()
    } else {
        panel.into_any_element()
    }
}

/// The route's screen.
fn screen(route: &Route, window: &mut gpui::Window, cx: &mut App) -> AnyElement {
    match route {
        Route::Agents => crate::ui::agents::screen(window, cx),
        Route::Live => crate::ui::live::screen(window, cx),
        Route::Projects => crate::ui::projects::screen(window, cx),
        Route::Routines => crate::ui::routines::screen(window, cx),
        Route::NewBot => crate::ui::bots::new::screen(window, cx),
        Route::BotSettings(id) => crate::ui::bots::settings::screen(id, window, cx),
        Route::Settings(section) => crate::ui::settings::screen(*section, window, cx),
        Route::Account { .. } => crate::ui::settings::screen(route::Section::Accounts, window, cx),
        Route::Rooms => crate::ui::rooms::list::screen(window, cx),
        Route::Room(id) => crate::ui::rooms::screen::screen(id, window, cx),
        Route::Chat(id) => crate::ui::chat::screen(id, window, cx),
    }
}

/// Minimize, maximize and close: Lucide at stroke 1.25, as the Aegis shell draws them.
fn caption_buttons(theme: &Theme) -> impl IntoElement {
    let colors = &theme.color.light;
    let button = |id: &'static str, label: &'static str, icon: &str, area: WindowControlArea| {
        div()
            .semantic(id, Role::Button)
            .aria_label(label)
            .w(px(theme.size.caption_button_width))
            .h(px(theme.size.titlebar_height))
            .flex()
            .items_center()
            .justify_center()
            .hover(|style| style.bg(hsla(colors.state.hover)))
            .window_control_area(area)
            .child(
                svg()
                    .path(format!("icons/i/125/{icon}.svg"))
                    .size(px(16.0))
                    .text_color(hsla(colors.icon.base)),
            )
    };
    div()
        .absolute()
        .top_0()
        .right_0()
        .flex()
        .child(button(
            "caption.minimize",
            "Minimize",
            "minus",
            WindowControlArea::Min,
        ))
        .child(button(
            "caption.maximize",
            "Maximize",
            "square",
            WindowControlArea::Max,
        ))
        .child(button(
            "caption.close",
            "Close",
            "x",
            WindowControlArea::Close,
        ))
}

#[cfg(test)]
mod tests {
    use super::data::{Connection, Recent, RecentKind};
    use super::route::Navigate as _;
    use super::*;
    use gpui::{AppContext as _, Modifiers, VisualTestContext};
    use protocol::model::{BotColor, BotShape, BotState};

    fn shell_window(cx: &mut gpui::TestAppContext, data: ShellData) -> &mut VisualTestContext {
        cx.update(|cx| {
            gpui_kit::init(cx);
            cx.set_global(Theme::aegis().unwrap());
            cx.set_global(data);
            crate::notices::init(cx);
        });
        let (_, cx) = cx.add_window_view(|window, cx| {
            let shell = cx.new(|cx| Shell::new(window, cx));
            gpui_kit::component::Root::new(shell, window, cx)
        });
        cx.update(|window, cx| window.draw(cx).clear(cx));
        cx
    }

    fn forge() -> Recent {
        Recent {
            id: "bot-1".into(),
            name: "Forge".into(),
            kind: RecentKind::Bot {
                color: BotColor::Blue,
                shape: BotShape::Hexagon,
                state: BotState::Waiting,
            },
        }
    }

    #[gpui::test]
    fn navigates_to_chat_from_recents(cx: &mut gpui::TestAppContext) {
        let cx = shell_window(
            cx,
            ShellData {
                connection: Connection::Ready,
                recents: vec![forge()],
                ..ShellData::default()
            },
        );
        assert!(
            cx.debug_bounds("screen.agents").is_some(),
            "the app opens on Agents"
        );

        let forge = cx
            .debug_bounds("sidebar.recent.bot-1")
            .expect("Forge's row");
        cx.simulate_click(forge.center(), Modifiers::none());
        cx.update(|window, cx| window.draw(cx).clear(cx));

        assert_eq!(
            cx.update(|_, cx| route::current(cx)),
            Route::Chat("bot-1".into())
        );
        assert!(
            cx.debug_bounds("screen.chat").is_some(),
            "Forge's chat shows"
        );
        assert!(cx.debug_bounds("screen.agents").is_none());
    }

    #[gpui::test]
    fn recents_slide_to_new_places_and_snap_under_reduced_motion(cx: &mut gpui::TestAppContext) {
        use crate::ui::testing::next_frame;
        let room = |id: &str| Recent {
            id: id.to_owned().into(),
            name: id.to_owned().into(),
            kind: RecentKind::Room { unread: false },
        };
        let cx = shell_window(
            cx,
            ShellData {
                connection: Connection::Ready,
                recents: vec![room("launch"), room("everyone"), room("design")],
                ..ShellData::default()
            },
        );
        let draw = |cx: &mut VisualTestContext| cx.update(|window, cx| window.draw(cx).clear(cx));
        // An inactive window would get its frames at 30 fps by timer instead (gate condition 5).
        cx.update(|window, cx| {
            window.activate_window();
            crate::motion::clock::fixed_step(1. / 60., cx);
        });
        cx.run_until_parked();
        draw(cx);
        let settle = |cx: &mut VisualTestContext| {
            for _ in 0..300 {
                if !next_frame(cx) {
                    return;
                }
            }
            panic!("still moving after 300 frames");
        };
        settle(cx);
        let before = cx
            .debug_bounds("sidebar.recent.launch")
            .expect("Launch's row");
        cx.update(|_, cx| cx.global_mut::<ShellData>().recents.rotate_left(1));
        draw(cx);
        let moved = cx
            .debug_bounds("sidebar.recent.launch")
            .expect("Launch's row");
        assert!(
            (moved.origin.y - before.origin.y).abs() < gpui::px(1.),
            "on the first frame Launch is painted where it was: {before:?} -> {moved:?}"
        );
        assert!(next_frame(cx), "then the rows slide to their new places");
        settle(cx);
        let landed = cx
            .debug_bounds("sidebar.recent.launch")
            .expect("Launch's row");
        assert!(
            landed.origin.y > before.origin.y,
            "Launch ends at the bottom"
        );

        cx.update(|_, cx| crate::motion::reduced::set_for_test(true, cx));
        cx.update(|_, cx| cx.global_mut::<ShellData>().recents.rotate_left(1));
        draw(cx);
        assert!(!next_frame(cx), "reduced: the rows are in place at once");
    }

    /// M7 review m10: a zoom (or text-size) change moves every Recents row by its new size, which is no reorder: they are in
    /// place at once, as a key's change always is.
    #[gpui::test]
    fn a_zoom_change_puts_recents_in_place_at_once(cx: &mut gpui::TestAppContext) {
        use crate::ui::testing::next_frame;
        let room = |id: &str| Recent {
            id: id.to_owned().into(),
            name: id.to_owned().into(),
            kind: RecentKind::Room { unread: false },
        };
        let cx = shell_window(
            cx,
            ShellData {
                connection: Connection::Ready,
                recents: vec![room("launch"), room("everyone"), room("design")],
                ..ShellData::default()
            },
        );
        cx.update(|window, cx| {
            window.activate_window();
            crate::motion::clock::fixed_step(1. / 60., cx);
        });
        cx.run_until_parked();
        cx.update(|window, cx| window.draw(cx).clear(cx));
        for _ in 0..300 {
            if !next_frame(cx) {
                break;
            }
        }
        let before = cx
            .debug_bounds("sidebar.recent.design")
            .expect("Design's row");
        cx.dispatch_action(ZoomIn);
        cx.run_until_parked();
        cx.update(|window, cx| window.draw(cx).clear(cx));
        let after = cx
            .debug_bounds("sidebar.recent.design")
            .expect("Design's row");
        assert!(
            after.origin.y > before.origin.y,
            "the bigger rows above moved it down: {before:?} -> {after:?}"
        );
        assert!(
            !next_frame(cx),
            "in place at once, with no frames in between"
        );
    }

    /// What `frame` measures: the caption buttons, the main pane's top-left, the wordmark's top, the rail's width.
    type Measured = (Vec<String>, (f32, f32), Option<f32>, Option<f32>);

    /// The shell's frame as `chrome` draws it, in a window of `width` x 900: the caption buttons there are, where the
    /// main pane starts (its left edge is the sidebar's right), where the wordmark starts, and the rail's width.
    fn frame(cx: &mut gpui::TestAppContext, chrome: Chrome, width: f32) -> Measured {
        frame_window(cx, chrome, width).1
    }

    /// `frame`, with its window.
    fn frame_window(
        cx: &mut gpui::TestAppContext,
        chrome: Chrome,
        width: f32,
    ) -> (&mut VisualTestContext, Measured) {
        cx.update(|cx| cx.set_global(chrome));
        let cx = shell_window(cx, ShellData::default());
        cx.simulate_resize(gpui::size(px(width), px(900.)));
        cx.update(|window, cx| window.draw(cx).clear(cx));
        let captions = ["caption.minimize", "caption.maximize", "caption.close"]
            .into_iter()
            .filter(|id| crate::ui::testing::node(id).is_some())
            .map(str::to_owned)
            .collect();
        let main = crate::ui::testing::node("main")
            .expect("the main pane")
            .bounds;
        let measured = (
            captions,
            (main.x, main.y),
            crate::ui::testing::node("sidebar.wordmark").map(|node| node.bounds.y),
            crate::ui::testing::node("sidebar.compact").map(|node| node.bounds.width),
        );
        (cx, measured)
    }

    /// macOS plan M2.M2 (the owner's first launch on a Mac): no Windows caption buttons; the panes 6 pt from the top
    /// beside a 264 px sidebar; the wordmark below the traffic lights' row; a rail wide enough for the lights.
    #[gpui::test]
    fn a_mac_window_has_no_caption_buttons_and_clears_the_traffic_lights(
        cx: &mut gpui::TestAppContext,
    ) {
        let (captions, main, wordmark, rail) = frame(cx, Chrome::Mac, 1440.);
        assert!(
            captions.is_empty(),
            "macOS draws the window's controls: {captions:?}"
        );
        assert_eq!(
            main,
            (264., 6.),
            "the panes start beside the 264 px sidebar, 6 pt down"
        );
        let lights_bottom = f32::from(TRAFFIC_LIGHTS.y) + 16.;
        let wordmark = wordmark.expect("the wordmark");
        assert!(
            wordmark >= lights_bottom + 16.,
            "the wordmark clears the lights: {wordmark}"
        );
        assert_eq!(rail, None, "a wide window has the full sidebar");
        assert_eq!(Chrome::Mac.traffic_lights(), Some(TRAFFIC_LIGHTS));
    }

    /// M2.M2 review I1 and M4: a Mac window moves from the top's empty parts (the sidebar above the wordmark, the 6 pt
    /// over the panes), and no control lies in them, so every button keeps its click; its content area is 1440 less the
    /// 264 px sidebar and the 6 pt inset.
    #[gpui::test]
    fn a_mac_window_moves_only_from_the_tops_empty_parts(cx: &mut gpui::TestAppContext) {
        let (cx, _) = frame_window(cx, Chrome::Mac, 1440.);
        let (areas, inside) =
            crate::ui::testing::drag_areas(cx, &["window.drag.sidebar", "window.drag.top"]);
        let sizes: Vec<_> = areas
            .iter()
            .map(|area| (f32::from(area.size.width), f32::from(area.size.height)))
            .collect();
        assert_eq!(sizes, [(264., 64.), (1440. - 264., 6.)]);
        assert!(apart(&areas), "no press lands in two: {areas:?}");
        assert!(inside.is_empty(), "no control in a drag area: {inside:?}");
        assert_eq!(cx.update(|window, cx| room(window, cx)), 1440. - 264. - 6.);
    }

    #[gpui::test]
    fn a_narrow_mac_window_moves_from_its_rails_top(cx: &mut gpui::TestAppContext) {
        let (cx, _) = frame_window(cx, Chrome::Mac, 500.);
        let (areas, inside) =
            crate::ui::testing::drag_areas(cx, &["window.drag.sidebar", "window.drag.top"]);
        let sizes: Vec<_> = areas
            .iter()
            .map(|area| (f32::from(area.size.width), f32::from(area.size.height)))
            .collect();
        assert_eq!(sizes, [(MAC_RAIL, 52.), (500. - MAC_RAIL, 6.)]);
        assert!(apart(&areas), "no press lands in two: {areas:?}");
        assert!(inside.is_empty(), "no control in a drag area: {inside:?}");
    }

    #[gpui::test]
    fn a_narrow_mac_window_keeps_the_traffic_lights_in_its_rail(cx: &mut gpui::TestAppContext) {
        let (captions, main, _, rail) = frame(cx, Chrome::Mac, 500.);
        assert!(captions.is_empty());
        // The three lights end near x 80: 14 pt lights at a 23 pt pitch from x 20 (the owner's MacBook).
        let lights_end = f32::from(TRAFFIC_LIGHTS.x) + 60.;
        let rail = rail.expect("the rail");
        assert!(rail >= lights_end + 6., "the rail holds the lights: {rail}");
        assert_eq!(main.0, rail, "the panes start where the rail ends");
    }

    /// Windows keeps its own caption bar: Minimize, Maximize and Close, the panes under the 32 px strip, the 272 px sidebar.
    #[gpui::test]
    fn a_windows_window_keeps_its_caption_bar(cx: &mut gpui::TestAppContext) {
        let (captions, main, wordmark, _) = frame(cx, Chrome::Windows, 1440.);
        assert_eq!(
            captions,
            ["caption.minimize", "caption.maximize", "caption.close"]
        );
        assert_eq!(main, (272., 32.));
        assert_eq!(wordmark, Some(24.));
        assert_eq!(Chrome::Windows.traffic_lights(), None);
    }

    /// Whether no two of `areas` overlap: a press in two would move the window twice (M2.M2 re-review m1).
    fn apart(areas: &[gpui::Bounds<gpui::Pixels>]) -> bool {
        areas.iter().enumerate().all(|(n, area)| {
            areas
                .iter()
                .skip(n + 1)
                .all(|other| !area.intersects(other))
        })
    }

    /// Windows moves by its caption bar's strip: no Mac drag areas.
    #[gpui::test]
    fn a_windows_window_has_no_mac_drag_areas(cx: &mut gpui::TestAppContext) {
        let (cx, _) = frame_window(cx, Chrome::Windows, 1440.);
        let (areas, _) =
            crate::ui::testing::drag_areas(cx, &["window.drag.sidebar", "window.drag.top"]);
        assert!(areas.is_empty());
    }

    /// The build's own platform: the Mac runner draws the Mac's frame, Windows its own.
    #[test]
    fn a_window_takes_its_builds_platforms_chrome() {
        let mac = Chrome::default() == Chrome::Mac;
        assert_eq!(mac, cfg!(target_os = "macos"));
    }

    #[gpui::test]
    fn the_connection_screen_takes_the_main_columns_place(cx: &mut gpui::TestAppContext) {
        let cx = shell_window(cx, ShellData::default());
        assert!(
            cx.debug_bounds("connection.title").is_some(),
            "connecting: the connection screen"
        );
        assert!(cx.debug_bounds("screen.agents").is_none());
        // The sidebar still works while connecting.
        assert!(cx.debug_bounds("sidebar.nav.rooms").is_some());

        cx.update(|_, cx| {
            cx.global_mut::<ShellData>().connection = Connection::Offline {
                reason: data::OfflineReason::Unreachable,
            };
            cx.navigate(Route::Rooms);
        });
        cx.update(|window, cx| window.draw(cx).clear(cx));
        assert!(
            cx.debug_bounds("screen.rooms").is_some(),
            "offline: the cached screen stays"
        );
        assert!(
            cx.debug_bounds("shell.status").is_some(),
            "under the status pill"
        );
    }

    /// plan 0.7.K0.2: every field of `theme::Glass` (`frame_need`, `frame_inactive`, `selection`, `edge`, `need_glow`)
    /// is read by its role helper, Kiln activates each role (translucent and under Reduce transparency), and Aegis
    /// resolves to its exact 0.7.0 colours.
    #[test]
    fn glass_roles_resolve_every_field_for_kiln_and_keep_aegis_unchanged() {
        let kiln = Theme::kiln().unwrap();
        for dark in [false, true] {
            for solid in [false, true] {
                let palette = crate::ui::style::shown_palette(&kiln, dark, solid);
                assert_eq!(frame_fill(&palette, false, true), palette.surface.frame);
                assert_eq!(frame_fill(&palette, true, true), palette.glass.frame_need);
                assert_ne!(
                    frame_fill(&palette, true, true),
                    palette.surface.frame,
                    "Kiln warms the active frame when an agent needs you (dark={dark}, solid={solid})"
                );
                assert_eq!(
                    frame_fill(&palette, false, false),
                    palette.glass.frame_inactive
                );
                assert_eq!(
                    frame_fill(&palette, true, false),
                    palette.glass.frame_inactive,
                    "inactive takes precedence over frame_need"
                );
                assert_eq!(edge_color(&palette), palette.glass.edge);
                // Kiln's edge is the colour of its `overlay.highlight`, so a lit edge of its own tells the two apart.
                let mut lit = palette.clone();
                lit.glass.edge = gpui::Rgba {
                    r: 0.1,
                    g: 0.2,
                    b: 0.3,
                    a: 1.,
                };
                assert_ne!(lit.glass.edge, lit.overlay.highlight);
                assert_eq!(edge_color(&lit), lit.glass.edge);
                assert_eq!(sidebar::selection_fill(&palette), palette.glass.selection);
                let glow = sidebar::need_glow_shadow(&palette).expect("Kiln draws need_glow");
                assert_eq!(glow.color, hsla(palette.glass.need_glow));
            }
        }

        let aegis = Theme::aegis().unwrap();
        for palette in [&aegis.color.light, &aegis.color.dark] {
            for needs_you in [false, true] {
                for active in [false, true] {
                    assert_eq!(
                        frame_fill(palette, needs_you, active),
                        palette.surface.frame,
                        "Aegis keeps surface.frame in every state"
                    );
                }
            }
            assert_eq!(
                edge_color(palette),
                palette.overlay.highlight,
                "Aegis keeps overlay.highlight where glass.edge is transparent"
            );
            assert_eq!(
                sidebar::selection_fill(palette),
                palette.surface.raised,
                "Aegis keeps surface.raised on selected sidebar rows"
            );
            assert!(
                sidebar::need_glow_shadow(palette).is_none(),
                "Aegis draws no need_glow"
            );
        }
    }

    /// plan 0.7.K0.2: in a live Shell view with Kiln on `Chrome::Mac`, an inactive window uses `frame_inactive`,
    /// an active window with a Waiting agent uses `frame_need`, an active window with no waiting agent uses
    /// `surface.frame`, the main pane uses `glass.edge`, the selected sidebar row uses `glass.selection`, and the
    /// needing-attention dot paints `glass.need_glow`; under Aegis every surface keeps its exact 0.7.0 colour.
    #[gpui::test]
    fn kiln_shell_paints_frame_need_frame_inactive_edge_selection_and_glow(
        cx: &mut gpui::TestAppContext,
    ) {
        let kiln = Theme::kiln().unwrap();
        let aegis = Theme::aegis().unwrap();
        cx.update(|cx| cx.set_global(Chrome::Mac));
        let cx = shell_window(
            cx,
            ShellData {
                connection: Connection::Ready,
                recents: vec![forge()],
                ..ShellData::default()
            },
        );
        cx.update(|_, cx| cx.set_global(kiln.clone()));
        cx.update(|window, cx| window.draw(cx).clear(cx));

        // TestWindow starts inactive: frame_inactive wins over the Waiting bot.
        let inactive = glass_paint();
        assert_eq!(inactive.frame, kiln.color.light.glass.frame_inactive);
        assert_eq!(inactive.edge, kiln.color.light.glass.edge);
        assert_eq!(inactive.selection, kiln.color.light.glass.selection);
        assert_eq!(inactive.need_glow, Some(kiln.color.light.glass.need_glow));

        // Activate the window: Waiting bot warms the frame with frame_need.
        cx.update(|window, _| window.activate_window());
        cx.run_until_parked();
        cx.update(|window, cx| window.draw(cx).clear(cx));
        let active_need = glass_paint();
        assert_eq!(active_need.frame, kiln.color.light.glass.frame_need);
        assert_eq!(active_need.edge, kiln.color.light.glass.edge);
        assert_eq!(active_need.selection, kiln.color.light.glass.selection);
        assert_eq!(
            active_need.need_glow,
            Some(kiln.color.light.glass.need_glow)
        );

        // No agent waiting: frame returns to surface.frame and no glow is drawn.
        let idle = Recent {
            id: "bot-1".into(),
            name: "Forge".into(),
            kind: RecentKind::Bot {
                color: BotColor::Blue,
                shape: BotShape::Hexagon,
                state: BotState::Idle,
            },
        };
        cx.update(|_, cx| cx.global_mut::<ShellData>().recents = vec![idle]);
        cx.update(|window, cx| window.draw(cx).clear(cx));
        let active_idle = glass_paint();
        assert_eq!(active_idle.frame, kiln.color.light.surface.frame);
        assert_eq!(active_idle.need_glow, None);

        // Switch to Aegis with a Waiting bot: exact 0.7.0 colours and no glow.
        cx.update(|_, cx| {
            cx.set_global(aegis.clone());
            cx.global_mut::<ShellData>().recents = vec![forge()];
        });
        cx.update(|window, cx| window.draw(cx).clear(cx));
        let aegis_paint = glass_paint();
        assert_eq!(aegis_paint.frame, aegis.color.light.surface.frame);
        assert_eq!(aegis_paint.edge, aegis.color.light.overlay.highlight);
        assert_eq!(aegis_paint.selection, aegis.color.light.surface.raised);
        assert_eq!(aegis_paint.need_glow, None);
    }

    /// plan 0.7.K0.5: on `Chrome::Mac`, full-screen collapses traffic-light clearance (`sidebar_top` 64 → 16,
    /// `rail_top` 52 → 16, rail width 88 → 56) and suppresses drag/double-click actions; `Chrome::Windows` ignores
    /// `fullscreen` completely.
    #[test]
    fn chrome_fullscreen_helpers_collapse_mac_clearance_and_ignore_windows() {
        let theme = Theme::aegis().unwrap();

        assert_eq!(Chrome::Mac.sidebar_top(&theme, false), px(64.).into());
        assert_eq!(Chrome::Mac.sidebar_top(&theme, true), px(16.).into());
        assert_eq!(Chrome::Mac.rail_top(&theme, false), px(52.).into());
        assert_eq!(Chrome::Mac.rail_top(&theme, true), px(16.).into());
        assert_eq!(Chrome::Mac.rail(&theme, false), px(MAC_RAIL).into());
        assert_eq!(Chrome::Mac.rail(&theme, true), px(56.).into());
        assert_eq!(mac_rail(false), 88.);
        assert_eq!(mac_rail(true), 56.);

        assert_eq!(
            Chrome::Windows.sidebar_top(&theme, false),
            Chrome::Windows.sidebar_top(&theme, true)
        );
        assert_eq!(
            Chrome::Windows.rail_top(&theme, false),
            Chrome::Windows.rail_top(&theme, true)
        );
        assert_eq!(
            Chrome::Windows.rail(&theme, false),
            Chrome::Windows.rail(&theme, true)
        );
        assert_eq!(
            Chrome::Windows.sidebar_top(&theme, true),
            r(theme.space.s24).into()
        );
        assert_eq!(
            Chrome::Windows.rail_top(&theme, true),
            r(theme.size.titlebar_height + theme.space.s8).into()
        );
        assert_eq!(
            Chrome::Windows.rail(&theme, true),
            r(theme.space.s56).into()
        );

        assert_eq!(drag_action(false, 1), DragAction::Move);
        assert_eq!(drag_action(false, 2), DragAction::Zoom);
        assert_eq!(drag_action(true, 1), DragAction::Nothing);
        assert_eq!(drag_action(true, 2), DragAction::Nothing);
    }

    /// plan 0.7.K0.5: entering full-screen on `Chrome::Mac` collapses the wordmark clearance and narrow rail width
    /// and removes the Mac drag strips; leaving full-screen restores them on the next frame.
    #[gpui::test]
    fn mac_fullscreen_collapses_traffic_light_clearance_and_hides_drag_strips(
        cx: &mut gpui::TestAppContext,
    ) {
        let (cx, (_, _, wordmark, _)) = frame_window(cx, Chrome::Mac, 1440.);
        assert_eq!(wordmark, Some(64.));
        let (windowed_drags, _) =
            crate::ui::testing::drag_areas(cx, &["window.drag.sidebar", "window.drag.top"]);
        assert_eq!(windowed_drags.len(), 2);

        cx.update(|window, _| window.toggle_fullscreen());
        cx.update(|window, cx| window.draw(cx).clear(cx));
        let fs_wordmark = crate::ui::testing::node("sidebar.wordmark")
            .expect("wordmark in full-screen")
            .bounds
            .y;
        assert_eq!(fs_wordmark, 16.);
        let (fs_drags, _) =
            crate::ui::testing::drag_areas(cx, &["window.drag.sidebar", "window.drag.top"]);
        assert!(fs_drags.is_empty(), "no Mac drag strips in full-screen");

        // Narrow window in full-screen: rail narrows from 88 to 56 and room() grows to match.
        cx.simulate_resize(gpui::size(px(500.), px(900.)));
        cx.update(|window, cx| window.draw(cx).clear(cx));
        let fs_rail = crate::ui::testing::node("sidebar.compact")
            .expect("compact rail in full-screen")
            .bounds
            .width;
        assert_eq!(fs_rail, 56.);
        assert_eq!(cx.update(|window, cx| room(window, cx)), 500. - 56. - 6.);

        // Leaving full-screen restores immediately on the next frame.
        cx.update(|window, _| window.toggle_fullscreen());
        cx.update(|window, cx| window.draw(cx).clear(cx));
        let restored_rail = crate::ui::testing::node("sidebar.compact")
            .expect("compact rail restored")
            .bounds
            .width;
        assert_eq!(restored_rail, MAC_RAIL);
        assert_eq!(
            cx.update(|window, cx| room(window, cx)),
            500. - MAC_RAIL - 6.
        );
        let (restored_drags, _) =
            crate::ui::testing::drag_areas(cx, &["window.drag.sidebar", "window.drag.top"]);
        assert_eq!(restored_drags.len(), 2);
    }

    /// plan 0.7.K0.5: a drag handle that stays on screen in full-screen (a chat header's name column, a screen's top
    /// band) asks the window whether it is full-screen, and does nothing there.
    #[gpui::test]
    fn a_press_on_a_drag_handle_in_full_screen_does_nothing(cx: &mut gpui::TestAppContext) {
        use gpui::{Modifiers, MouseButton, Styled as _};
        let cx = crate::ui::primitives::test_window(cx, |_, _| {
            drags_the_window(div().size(px(40.)), Chrome::Mac, "test.drag").into_any_element()
        });
        cx.update(|window, _| window.toggle_fullscreen());
        cx.update(|window, cx| window.draw(cx).clear(cx));
        let handle = cx.debug_bounds("test.drag").expect("the handle");
        LAST_DRAG.with(|last| last.set(None));
        cx.simulate_mouse_down(handle.center(), MouseButton::Left, Modifiers::none());
        assert_eq!(LAST_DRAG.with(|last| last.get()), Some(DragAction::Nothing));
    }

    /// plan 0.7.K0.5: Windows ignores `window.is_fullscreen()` in both wide and narrow layouts.
    #[gpui::test]
    fn windows_fullscreen_leaves_layout_unchanged(cx: &mut gpui::TestAppContext) {
        let (cx, (_, main_before, wordmark_before, _)) = frame_window(cx, Chrome::Windows, 1440.);
        cx.update(|window, _| window.toggle_fullscreen());
        cx.update(|window, cx| window.draw(cx).clear(cx));
        let main_after = crate::ui::testing::node("main").expect("main").bounds;
        let wordmark_after = crate::ui::testing::node("sidebar.wordmark").map(|n| n.bounds.y);
        assert_eq!((main_after.x, main_after.y), main_before);
        assert_eq!(wordmark_after, wordmark_before);

        cx.simulate_resize(gpui::size(px(500.), px(900.)));
        cx.update(|window, cx| window.draw(cx).clear(cx));
        let rail_fs = crate::ui::testing::node("sidebar.compact")
            .expect("Windows compact rail")
            .bounds
            .width;
        let room_fs = cx.update(|window, cx| room(window, cx));
        cx.update(|window, _| window.toggle_fullscreen());
        cx.update(|window, cx| window.draw(cx).clear(cx));
        let rail_win = crate::ui::testing::node("sidebar.compact")
            .expect("Windows compact rail")
            .bounds
            .width;
        let room_win = cx.update(|window, cx| room(window, cx));
        assert_eq!(rail_fs, rail_win);
        assert_eq!(room_fs, room_win);
    }
}
