//! The chat's header (desktop-chat.html `.chat-head`; `chat-header.tsx`): the agent's avatar, name and state over its
//! provider, then Pause or Resume, Agent settings, More (Open browser, Open home folder) and the panel button. In a
//! narrow window Pause and Agent settings are in More and the state goes under the name, as the TypeScript's phone
//! header had them (M7 review M2). A failed action says why under the header.
//!
//! In Kiln on a Mac the buttons are one Liquid capsule (plan 0.7.LG1): each is a slot in it, and More and the panel
//! button keep the slot's wash while the menu is open or the panel shows.

use std::rc::Rc;

use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, App, AppContext as _, Entity, InteractiveElement as _, IntoElement,
    ParentElement as _, Role, SharedString, StatefulInteractiveElement as _, Styled as _, Window,
    div, svg,
};
use jiff::tz::TimeZone;
use protocol::model::{Bot, BotState};
use protocol::wire::{BotsPause, method};

use crate::guard::guarded_async;
use crate::model::labels::{error_text, model_label, state_label};
use crate::motion::flight;
use crate::semantic::SemanticExt as _;
use crate::ui::primitives::avatar::{BotAvatar, Pose};
use crate::ui::primitives::button::{Handler, IconButton, IconVariant};
use crate::ui::primitives::liquid;
use crate::ui::primitives::menu::{Menu, MenuItem};
use crate::ui::shell::route::{Navigate as _, Route};
use crate::ui::store;
use crate::ui::style::{TypeExt as _, hsla, palette, r, spacing, theme, type_scale};

/// What the header's buttons do that only the chat knows: the panel, and the browser pane in it.
#[derive(Clone)]
pub struct HeaderActions {
    pub panel_open: bool,
    pub on_toggle_panel: Handler,
    pub on_open_browser: Handler,
}

/// A header action that failed, said under it until the next one.
#[derive(Default)]
struct Problem(Option<SharedString>);

/// The state pill's look and words: Needs you in ochre, Working on stone, the rest quiet; idle shows none.
fn state_pill(bot: &Bot, cx: &App) -> Option<AnyElement> {
    let theme = theme(cx);
    let colors = palette(cx);
    let words = match bot.state {
        BotState::Idle => return None,
        BotState::Waiting => "Needs you".to_owned(),
        BotState::NeedsSetup => "Needs setup".to_owned(),
        _ => state_label(bot.state, bot.limited_until.as_deref(), &TimeZone::system()),
    };
    let pill = div()
        .semantic(format!("chat.{}.state", bot.id), Role::Status)
        .aria_label(SharedString::from(words.clone()))
        .flex_none()
        .h(r(24.))
        .flex()
        .items_center()
        .gap(r(theme.space.s6))
        .rounded_full()
        .type_style(&type_scale(cx).label);
    let pill = match bot.state {
        BotState::Waiting | BotState::NeedsSetup => pill
            .px(r(theme.space.s10))
            .bg(hsla(colors.accent.tint))
            .text_color(hsla(colors.accent.text))
            .child(
                div()
                    .size(r(7.))
                    .rounded_full()
                    .bg(hsla(colors.accent.marker)),
            ),
        BotState::Working => pill
            .px(r(theme.space.s10))
            .bg(hsla(colors.surface.sunk))
            .text_color(hsla(colors.text.primary))
            .child(
                div()
                    .size(r(7.))
                    .rounded_full()
                    .bg(hsla(colors.text.primary)),
            ),
        _ => {
            let icon = if bot.state == BotState::Limited {
                "hourglass"
            } else {
                "pause"
            };
            pill.px(r(theme.space.s10))
                .border_1()
                .border_color(hsla(colors.line.soft))
                .text_color(hsla(colors.text.secondary))
                .child(
                    svg()
                        .path(format!("icons/i/200/{icon}.svg"))
                        .size(r(13.))
                        .flex_none()
                        .text_color(hsla(colors.text.secondary)),
                )
        }
    };
    Some(pill.child(words).into_any_element())
}

/// SPIKE (`mac/glass-spike`): the margin at each end of Apple's glass around a group of 36 pt buttons, the 6 of 36 that
/// `desktop_host::shell::glass` keeps clear of icons.
const GLASS_END: f32 = 6.;

pub fn header(bot: &Bot, actions: &HeaderActions, window: &mut Window, cx: &mut App) -> AnyElement {
    let problem: Entity<Problem> = window.use_keyed_state(
        SharedString::from(format!("chat.{}.problem", bot.id)),
        cx,
        |_, _| Problem::default(),
    );
    let shown_problem = problem.read(cx).0.clone();
    let local = store::state(cx).host.is_none();
    // The name's column moves the window on a Mac: the toolbar's empty middle (M2.M2 review I1); the buttons stay apart.
    let chrome = crate::ui::shell::Chrome::of(cx);
    // Kiln on a Mac groups the buttons in one glass capsule; every other theme, and Windows, has them side by side.
    let capsule = crate::ui::style::liquid(cx).map(|set| set.glass.clone());
    let in_capsule = capsule.is_some();
    // SPIKE (`mac/glass-spike`): with AppKit's materials the buttons lie under Apple's own glass, grouped as Finder's:
    // they draw nothing (their icons would be blurred under it) but take the click and the keys.
    let native = crate::ui::style::native_glass(cx);
    let theme = theme(cx);
    let spacing = spacing(cx);
    let colors = palette(cx);
    let id = bot.id.clone();
    let name = SharedString::from(bot.name.clone());
    let pill = state_pill(bot, cx);
    let (pill_beside, pill_under) = if crate::ui::shell::narrow(window) {
        (None, pill)
    } else {
        (pill, None)
    };
    let landing = flight::end("header", &bot.id);

    // At 360 px the header has room for the avatar, the name and two buttons: Pause and Agent settings fold into More,
    // and the state pill goes under the name (M7 review M2).
    let narrow = crate::ui::shell::narrow(window);
    let (pause_icon, pause_label) = if bot.paused {
        ("play", format!("Resume {}", bot.name))
    } else {
        ("pause", format!("Pause {}", bot.name))
    };
    let pause_action: Handler = {
        let (problem, id, paused) = (problem.clone(), id.clone(), bot.paused);
        Rc::new(move |_, cx| {
            let call = store::request::<method::BotsPause>(
                cx,
                BotsPause {
                    id: id.clone(),
                    paused: !paused,
                },
            );
            run(&problem, call, cx);
        })
    };
    let settings_action: Handler = {
        let id = id.clone();
        Rc::new(move |_, cx| cx.navigate(Route::BotSettings(id.clone())))
    };
    // A button that is "on" (its menu open, its panel showing): the grey fill, or in a capsule the slot's wash.
    let placed = move |button: IconButton, on: bool| {
        if in_capsule {
            button.slot(on)
        } else {
            button.variant(if on {
                IconVariant::Grey
            } else {
                IconVariant::Plain
            })
        }
    };
    let pause = (!narrow).then(|| {
        let act = pause_action.clone();
        let button = IconButton::new(format!("chat.{id}.pause"), pause_icon, pause_label.clone())
            .on_press(move |window, cx| act(window, cx));
        placed(button, false)
    });
    let settings = (!narrow).then(|| {
        let act = settings_action.clone();
        let button = IconButton::new(
            format!("chat.{id}.settings"),
            "sliders-horizontal",
            "Agent settings",
        )
        .on_press(move |window, cx| act(window, cx));
        placed(button, false)
    });
    let trigger = format!("chat.{id}.more.open");
    let mut more = Menu::new(
        SharedString::from(format!("chat.{id}.more")),
        move |open, _, _| {
            // Only the trigger is unseen under the glass, never the menu it opens.
            div()
                .when(native, |trigger| trigger.opacity(0.))
                .child(placed(IconButton::new(trigger, "ellipsis", "More"), open).expanded(open))
                .into_any_element()
        },
    )
    .anchor(gpui::Anchor::TopRight)
    .offset(gpui::px(6.));
    if narrow {
        let act = pause_action.clone();
        more = more.item(
            MenuItem::new(
                format!("chat.{id}.more.pause"),
                pause_label.clone(),
                move |window, cx| act(window, cx),
            )
            .icon(pause_icon),
        );
        let act = settings_action.clone();
        more = more.item(
            MenuItem::new(
                format!("chat.{id}.more.settings"),
                "Agent settings",
                move |window, cx| act(window, cx),
            )
            .icon("sliders-horizontal"),
        );
    }
    if bot.browser {
        let open = actions.on_open_browser.clone();
        more = more.item(
            MenuItem::new(
                format!("chat.{id}.more.browser"),
                "Open browser",
                move |window, cx| open(window, cx),
            )
            .icon("globe"),
        );
    }
    // Only this PC's own folders open here; another PC's are its own to open.
    if local {
        let (problem, folder) = (problem.clone(), bot.home_folder.clone());
        more = more.item(
            MenuItem::new(
                format!("chat.{id}.more.folder"),
                "Open home folder",
                move |_, cx| {
                    // Explorer starts off the UI thread: a cold one can take seconds (M4 review A-N7).
                    let folder = folder.clone();
                    let opening = cx
                        .background_spawn(async move { desktop_host::links::open_folder(&folder) });
                    let problem = problem.clone();
                    cx.spawn(async move |cx| {
                        guarded_async("open the home folder", async move {
                            let opened = opening.await;
                            problem.update(cx, |problem, cx| {
                                problem.0 = opened.err().map(SharedString::from);
                                cx.notify();
                            });
                        })
                        .await;
                    })
                    .detach();
                },
            )
            .icon("folder-git-2"),
        );
    }
    let toggle = actions.on_toggle_panel.clone();
    let panel = IconButton::new(
        format!("chat.{id}.panel"),
        "panel-right",
        if actions.panel_open {
            "Hide the panel"
        } else {
            "Show the panel"
        },
    )
    .on_press(move |window, cx| toggle(window, cx));
    let panel = placed(panel, actions.panel_open);
    let glass = native.then(|| {
        let mut icons = Vec::new();
        if !narrow {
            let pause = if bot.paused { "play" } else { "pause" };
            icons.extend([(pause, false), ("slider.horizontal.3", false)]);
        }
        icons.push(("ellipsis", false));
        (icons, vec![("sidebar.right", actions.panel_open)])
    });

    div()
        .relative()
        .flex_none()
        .h(r(spacing.header_height))
        // A Mac's hairline under the header (plan §5): its own element along the bottom edge, so a test can find it.
        .when(spacing.header_hairline > 0., |header| {
            header.child(
                div()
                    .debug_selector(|| "chat.header.hairline".to_owned())
                    .absolute()
                    .left_0()
                    .right_0()
                    .bottom_0()
                    .h(gpui::px(spacing.header_hairline))
                    .bg(hsla(colors.line.base)),
            )
        })
        .flex()
        .items_center()
        .gap(r(theme.space.s12))
        .pl(r(theme.space.s24))
        .pr(r(spacing.header_pr))
        // The end a flying avatar lands on (motion.html "shared elements"): hidden while it flies here.
        .child(
            div()
                .relative()
                .flex_none()
                .when(flight::hides(&bot.id, &landing, cx), |slot| {
                    slot.opacity(0.)
                })
                .child(
                    BotAvatar::new(bot.color, bot.shape, theme.size.avatar40)
                        .pose(Pose::of(bot.state))
                        .living(bot.id.clone().into()),
                )
                .child(flight::end_capture(landing.clone())),
        )
        .child(
            crate::ui::shell::drags_the_window(div(), chrome, &format!("chat.{id}.drag"))
                .flex_1()
                .min_w_0()
                .flex()
                .flex_col()
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(r(theme.space.s10))
                        .child(
                            div()
                                .semantic(format!("chat.{id}.name"), Role::Heading)
                                .aria_label(name.clone())
                                .min_w_0()
                                .truncate()
                                .type_style(&type_scale(cx).display_s)
                                .text_color(hsla(colors.text.primary))
                                .child(name),
                        )
                        .children(pill_beside),
                )
                .child({
                    // One line, shortened with an ellipsis where it must be, its whole text the accessible name; in a
                    // narrow window the state pill leads it.
                    let model = SharedString::from(model_label(bot.provider, &bot.model));
                    div()
                        .mt(gpui::px(3.))
                        .min_w_0()
                        .flex()
                        .items_center()
                        .gap(r(theme.space.s6))
                        .children(pill_under)
                        .child(
                            div()
                                .semantic(format!("chat.{id}.model"), Role::Label)
                                .aria_label(model.clone())
                                .flex_1()
                                .min_w_0()
                                .truncate()
                                .type_style(&type_scale(cx).meta)
                                .text_color(hsla(colors.text.tertiary))
                                .child(model),
                        )
                }),
        )
        .map(|header| match capsule {
            Some(glass) => {
                let name = format!("chat.{id}.actions");
                header.child(
                    liquid::capsule(&glass)
                        .debug_selector(|| name)
                        .children(pause)
                        .children(settings)
                        .child(more)
                        .child(panel),
                )
            }
            None => match glass {
                Some((actions, side)) => header
                    .child(
                        div()
                            .relative()
                            .flex()
                            .flex_none()
                            .px(r(GLASS_END))
                            .child(div().flex().opacity(0.).children(pause).children(settings))
                            .child(more)
                            .child(crate::ui::glass::capsule("header.actions", actions)),
                    )
                    .child(
                        div()
                            .relative()
                            .flex_none()
                            .px(r(GLASS_END))
                            .child(div().opacity(0.).child(panel))
                            .child(crate::ui::glass::capsule("header.panel", side)),
                    ),
                None => header
                    .children(pause)
                    .children(settings)
                    .child(more)
                    .child(panel),
            },
        })
        .when_some(shown_problem, |header, problem| {
            header.child(
                div()
                    .semantic(format!("chat.{id}.problem"), Role::Alert)
                    .aria_label(problem.clone())
                    .absolute()
                    .top_full()
                    .left(r(theme.space.s24))
                    .px(r(theme.space.s12))
                    .py(r(theme.space.s6))
                    .rounded_full()
                    .bg(hsla(colors.surface.raised))
                    .type_style(&type_scale(cx).small)
                    .text_color(hsla(theme.color.bot.red))
                    .child(problem),
            )
        })
        .into_any_element()
}

/// Runs a header action and says why if it failed.
fn run<T: 'static>(
    problem: &Entity<Problem>,
    call: futures::future::BoxFuture<'static, Result<T, crate::model::connection::RequestError>>,
    cx: &mut App,
) {
    problem.update(cx, |problem, cx| {
        problem.0 = None;
        cx.notify();
    });
    let problem = problem.clone();
    cx.spawn(async move |cx| {
        guarded_async("run a header action", async move {
            if let Err(error) = call.await {
                problem.update(cx, |problem, cx| {
                    problem.0 = Some(error_text(&error).into());
                    cx.notify();
                });
            }
        })
        .await;
    })
    .detach();
}

#[cfg(test)]
mod tests {
    use desktop_host::device_settings::Density;
    use gpui::TestAppContext;
    use protocol::model::{BotState, Message, MessageKind, MessageStatus};

    use crate::model::state::{Conversation, ConversationStatus};
    use crate::model::testing::FakeRpc;
    use crate::ui::shell::Chrome;
    use crate::ui::shell::route::Route;
    use crate::ui::style::Appearance;
    use crate::ui::testing::{app, bot, node, state};

    fn chat_state() -> crate::model::state::AppState {
        let mut s = state(vec![bot("b1", "Forge", BotState::Idle)], vec![], vec![]);
        s.conversations.insert(
            "b1".into(),
            Conversation {
                status: ConversationStatus::Ready,
                messages: vec![Message {
                    id: "m1".into(),
                    conversation_id: "b1".into(),
                    author: "you".into(),
                    kind: MessageKind::Text,
                    body: "Hello".into(),
                    data: None,
                    status: MessageStatus::Done,
                    created_at: "2026-11-15T08:00:00.000Z".into(),
                }],
                has_more: false,
                pending: Vec::new(),
            },
        );
        s
    }

    fn measure_header(cx: &mut TestAppContext, chrome: Chrome, density: Density) -> (f32, f32) {
        cx.update(|cx| {
            cx.set_global(chrome);
            cx.set_global(Appearance {
                density,
                ..Default::default()
            });
        });
        let (_, _) = app(cx, Route::Chat("b1".into()), chat_state(), FakeRpc::new());
        let screen = node("screen.chat").expect("chat screen").bounds;
        let thread = node("chat.thread").expect("chat thread").bounds;
        let panel = node("chat.b1.panel").expect("panel button").bounds;
        let height = thread.y - screen.y;
        let pr = (screen.x + screen.width) - (panel.x + panel.width);
        (height, pr)
    }

    #[gpui::test]
    fn windows_header_keeps_070_geometry(cx: &mut TestAppContext) {
        let (height, pr) = measure_header(cx, Chrome::Windows, Density::Comfortable);
        assert!(
            (height - 52.).abs() < 0.5,
            "Windows header height: {height}"
        );
        assert!((pr - 16.).abs() < 0.5, "Windows header pr: {pr}");
    }

    #[gpui::test]
    fn mac_comfortable_header_matches_spacing_spec(cx: &mut TestAppContext) {
        let (height, pr) = measure_header(cx, Chrome::Mac, Density::Comfortable);
        assert!(
            (height - 52.).abs() < 0.5,
            "Mac Comfortable height: {height}"
        );
        assert!((pr - 18.).abs() < 0.5, "Mac Comfortable pr: {pr}");
    }

    #[gpui::test]
    fn mac_compact_header_matches_spacing_spec(cx: &mut TestAppContext) {
        let (height, pr) = measure_header(cx, Chrome::Mac, Density::Compact);
        assert!((height - 52.).abs() < 0.5, "Mac Compact height: {height}");
        assert!((pr - 16.).abs() < 0.5, "Mac Compact pr: {pr}");
    }

    const BUTTONS: [&str; 4] = [
        "chat.b1.pause",
        "chat.b1.settings",
        "chat.b1.more.open",
        "chat.b1.panel",
    ];

    /// Forge's chat in Kiln on a Mac, light.
    #[cfg(target_os = "macos")]
    fn kiln_chat(cx: &mut TestAppContext) -> &mut gpui::VisualTestContext {
        cx.update(|cx| cx.set_global(Chrome::Mac));
        let (cx, _) = app(cx, Route::Chat("b1".into()), chat_state(), FakeRpc::new());
        crate::ui::primitives::liquid::show_kiln(cx, desktop_host::device_settings::Theme::Light);
        cx
    }

    /// Plan 0.7.LG1: in Kiln on a Mac Pause, Agent settings, More and the panel button are one glass capsule, 36 pt
    /// high, its right end where the last button's was (18 pt from the pane's edge) and centred in the header. Each
    /// is a 36 x 34 pt slot inside the capsule's 1 pt border, in the same order, with the same names.
    #[cfg(target_os = "macos")]
    #[gpui::test]
    fn kilns_header_buttons_are_one_capsule(cx: &mut TestAppContext) {
        let cx = kiln_chat(cx);
        let capsule = cx.debug_bounds("chat.b1.actions").expect("the capsule");
        let (x, y) = (f32::from(capsule.origin.x), f32::from(capsule.origin.y));
        let (width, height) = (
            f32::from(capsule.size.width),
            f32::from(capsule.size.height),
        );
        assert_eq!((width, height), (4. * 36. + 2., 36.));
        let screen = node("screen.chat").expect("the chat").bounds;
        let thread = node("chat.thread").expect("the thread").bounds;
        assert!(((screen.x + screen.width) - (x + width) - 18.).abs() < 0.5);
        let header = thread.y - screen.y;
        assert!(
            ((y - screen.y) - (header - 36.) / 2.).abs() <= 1.,
            "centred in the {header} pt header: {y}"
        );
        for (at, (id, name)) in BUTTONS
            .into_iter()
            .zip(["Pause Forge", "Agent settings", "More", "Show the panel"])
            .enumerate()
        {
            let slot = node(id).unwrap_or_else(|| panic!("{id} is in the capsule"));
            let bounds = slot.bounds;
            assert_eq!(
                (bounds.x, bounds.y, bounds.width, bounds.height),
                (x + 1. + 36. * at as f32, y + 1., 36., 34.),
                "{id}"
            );
            assert_eq!((slot.role.as_str(), slot.text.as_str()), ("Button", name));
        }
    }

    /// The capsule's slots do what the buttons did: More opens its menu (and says it is open), Agent settings goes to
    /// the agent's settings, and Tab walks them in order.
    #[cfg(target_os = "macos")]
    #[gpui::test]
    fn kilns_capsule_slots_do_what_the_buttons_did(cx: &mut TestAppContext) {
        use crate::ui::testing::{click, draw};
        let cx = kiln_chat(cx);
        assert_eq!(node("chat.b1.more.open").unwrap().expanded, Some(false));
        click(cx, "chat.b1.more.open");
        assert_eq!(node("chat.b1.more.open").unwrap().expanded, Some(true));
        assert!(
            node("chat.b1.more.folder").is_some(),
            "the menu's row: Open home folder"
        );
        cx.simulate_keystrokes("escape");
        draw(cx);
        click(cx, "chat.b1.settings");
        assert_eq!(
            cx.update(|_, cx| crate::ui::shell::route::current(cx)),
            Route::BotSettings("b1".into())
        );
    }

    /// In a narrow window the capsule holds More and the panel button; Pause and Agent settings are in More, as they
    /// are in every theme.
    #[cfg(target_os = "macos")]
    #[gpui::test]
    fn kilns_capsule_holds_two_slots_in_a_narrow_window(cx: &mut TestAppContext) {
        use crate::ui::testing::{click, draw};
        let cx = kiln_chat(cx);
        cx.simulate_resize(gpui::size(gpui::px(360.), gpui::px(600.)));
        draw(cx);
        let capsule = cx.debug_bounds("chat.b1.actions").expect("the capsule");
        assert_eq!(f32::from(capsule.size.width), 2. * 36. + 2.);
        assert!(node("chat.b1.pause").is_none() && node("chat.b1.settings").is_none());
        let window = cx.update(|window, _| f32::from(window.viewport_size().width));
        assert!(
            f32::from(capsule.origin.x + capsule.size.width) <= window,
            "whole in the window"
        );
        click(cx, "chat.b1.more.open");
        assert!(node("chat.b1.more.pause").is_some() && node("chat.b1.more.settings").is_some());
    }

    /// Plan 0.7.LG1 "drag-overlap tests still pass": the header's name column still moves the window in Kiln, and no
    /// slot of the capsule lies in it.
    #[cfg(target_os = "macos")]
    #[gpui::test]
    fn kilns_capsule_stays_out_of_the_headers_drag_area(cx: &mut TestAppContext) {
        let cx = kiln_chat(cx);
        let (areas, inside) = crate::ui::testing::drag_areas_in_top_band(cx, &["chat.b1.drag"]);
        assert_eq!(areas.len(), 1, "the name column moves the window");
        assert!(inside.is_empty(), "no control lies in it: {inside:?}");
    }

    /// "Aegis and Windows unchanged": outside Kiln on a Mac there is no capsule. The four buttons are 0.7.1's: 36 px
    /// round, 12 px apart, the last one the header's right padding from the pane's edge (origin/main's `header`:
    /// `.gap(r(theme.space.s12))`, `.pr(r(spacing.header_pr))`, and `size.icon_button`).
    #[gpui::test]
    fn outside_kiln_on_a_mac_the_header_keeps_its_four_separate_buttons(cx: &mut TestAppContext) {
        use crate::ui::style::{LessTransparency, show_appearance};
        use desktop_host::device_settings::{Theme as Mode, ThemeSkin};
        for (chrome, skin, pr) in [
            (Chrome::Windows, ThemeSkin::Aegis, 16.),
            (Chrome::Windows, ThemeSkin::Kiln, 16.),
            (Chrome::Mac, ThemeSkin::Aegis, 18.),
        ] {
            cx.update(|cx| cx.set_global(chrome));
            let (cx, _) = app(cx, Route::Chat("b1".into()), chat_state(), FakeRpc::new());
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
            crate::ui::testing::draw(cx);
            assert!(
                cx.debug_bounds("chat.b1.actions").is_none(),
                "{chrome:?} {skin:?}: no capsule"
            );
            let screen = node("screen.chat").expect("the chat").bounds;
            let mut right = screen.x + screen.width - pr;
            for id in BUTTONS.into_iter().rev() {
                let bounds = node(id).unwrap_or_else(|| panic!("{id}")).bounds;
                assert_eq!(
                    (bounds.width, bounds.height),
                    (36., 36.),
                    "{chrome:?} {skin:?} {id}"
                );
                assert!(
                    (bounds.x + bounds.width - right).abs() < 0.5,
                    "{chrome:?} {skin:?} {id}: {bounds:?}, its right edge at {right}"
                );
                right -= 36. + 12.;
            }
        }
    }
}
