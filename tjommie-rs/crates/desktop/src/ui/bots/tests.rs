//! New agent and Agent settings (T5.1): `bot-form/identity.test.tsx` one for one, and the pages' flows, through the
//! store's fake. Sample data is invented.

use gpui::TestAppContext;
use gpui_kit::component::WindowExt as _;
use protocol::model::{Bot, BotState, Routine, TimeZone};
use protocol::wire::{Empty, Notes, method};

use crate::model::testing::FakeRpc;
use crate::ui::shell::route::{self, Route};
use crate::ui::testing::{app, bot, click, dialog_fits, draw, ids, node, state, text};

fn made(id: &str, name: &str) -> Bot {
    bot(id, name, BotState::Idle)
}

fn routine(id: &str, bot_id: &str, name: &str) -> Routine {
    Routine {
        id: id.into(),
        bot_id: bot_id.into(),
        name: name.into(),
        prompt: "Sum up the inbox.".into(),
        days: vec![1, 2, 3, 4, 5],
        times: vec!["08:30".into()],
        time_zone: TimeZone::from_stored("UTC"),
        time_limit_minutes: None,
        enabled: true,
        next_run_at: None,
        created_at: "2026-11-01T09:00:00.000Z".into(),
    }
}

fn calls_of(calls: &[(&'static str, serde_json::Value)], method: &str) -> Vec<serde_json::Value> {
    calls
        .iter()
        .filter(|(name, _)| *name == method)
        .map(|(_, params)| params.clone())
        .collect()
}

/// In the narrowest window every control of an agent's form is whole inside the page, and the name keeps room to type
/// in. (A Mac's New agent at 386 pt had lost Full auto and the Browser switch.)
#[test]
fn the_narrowest_window_cuts_nothing_off_an_agent_s_form() {
    use crate::ui::primitives::painted::PaintedText;
    use crate::ui::shell::Chrome;
    use gpui::{px, size};
    for chrome in [Chrome::Mac, Chrome::Windows] {
        for (route, last) in [
            (Route::NewBot, "new_bot.create"),
            (Route::BotSettings("b1".into()), "bot_settings.save"),
        ] {
            PaintedText::test(move |cx, _| {
                cx.update(|cx| cx.set_global(chrome));
                let rpc = FakeRpc::new().on::<method::BotsNotes>(|_| {
                    Ok(Notes {
                        text: String::new(),
                    })
                });
                let agents = vec![made("b1", "Forge"), made("b2", "Scout")];
                let (cx, _) = app(cx, route.clone(), state(agents, vec![], vec![]), rpc);
                cx.simulate_resize(size(px(chrome.min_width()), px(4000.)));
                draw(cx);
                click(cx, "bot_form.folder");
                draw(cx);
                let main = node("main").expect("the page").bounds;
                let inside = |inner: &str, outer: crate::test_driver::UiBounds| {
                    let b = node(inner).unwrap_or_else(|| panic!("{inner}")).bounds;
                    assert!(
                        b.x >= outer.x - 0.5
                            && b.x + b.width <= outer.x + outer.width + 0.5
                            && b.y + b.height <= outer.y + outer.height + 0.5,
                        "{chrome:?}: {inner} is cut off: {b:?} in {outer:?}"
                    );
                };
                for prefix in ["bot_form.", "new_bot.", "bot_settings."] {
                    for id in crate::ui::testing::ids(prefix) {
                        inside(&id, main);
                    }
                }
                inside(last, main);
                inside("bot_form.browser", main);
                let levels = node("bot_form.autonomy.levels").expect("levels").bounds;
                inside("bot_form.autonomy.levels.full", levels);
                let name = node("bot_form.name").expect("the name").bounds;
                assert!(name.width >= 200., "{chrome:?}: room for a name: {name:?}");
            });
        }
    }
}

/// At every width the action bar's buttons are whole inside the page, also beside a problem. (A Mac's Agent settings at
/// 640 and 701 pt had lost most of Save changes: the bar wrapped by the window's width, not its own.)
#[test]
fn the_action_bar_keeps_its_buttons_and_its_problem_at_every_width() {
    use crate::ui::primitives::painted::PaintedText;
    use crate::ui::shell::Chrome;
    use gpui::{px, size};
    for chrome in [Chrome::Mac, Chrome::Windows] {
        PaintedText::test(move |cx, _| {
            cx.update(|cx| cx.set_global(chrome));
            let rpc = FakeRpc::new()
                .on::<method::BotsNotes>(|_| {
                    Ok(Notes {
                        text: String::new(),
                    })
                })
                .on::<method::BotsPause>(|_| {
                    Err(client::RpcError::Daemon {
                        code: protocol::ErrorCode::Internal,
                        message: "Forge couldn't be paused: the background service is busy.".into(),
                    })
                });
            let agents = vec![made("b1", "Forge"), made("b2", "Scout")];
            let route = Route::BotSettings("b1".into());
            let (cx, _) = app(cx, route, state(agents, vec![], vec![]), rpc);
            for problem in [false, true] {
                if problem {
                    cx.simulate_resize(size(px(1440.), px(900.)));
                    draw(cx);
                    click(cx, "bot_settings.pause");
                    draw(cx);
                    assert!(node("bot_settings.problem").is_some());
                }
                for width in (chrome.min_width() as u32..=1100)
                    .step_by(9)
                    .chain([640, 701])
                {
                    cx.simulate_resize(size(px(width as f32), px(900.)));
                    draw(cx);
                    let main = node("main").expect("the page").bounds;
                    let bar = ["delete", "pause", "cancel", "save"];
                    for id in bar.into_iter().chain(problem.then_some("problem")) {
                        let b = node(&format!("bot_settings.{id}")).unwrap().bounds;
                        assert!(
                            b.x >= main.x - 0.5
                                && b.x + b.width <= main.x + main.width + 0.5
                                && b.y + b.height <= main.y + main.height + 0.5,
                            "{chrome:?} at {width}, problem {problem}: {id} is cut off: {b:?} in {main:?}"
                        );
                    }
                    let (cancel, save) = (
                        node("bot_settings.cancel").unwrap().bounds,
                        node("bot_settings.save").unwrap().bounds,
                    );
                    assert_eq!(
                        cancel.y, save.y,
                        "{chrome:?} at {width}: Cancel and Save part"
                    );
                }
            }
        });
    }
}

/// At every width from the narrowest to just past the narrow limit, a row's title keeps its whole width, its value sits
/// after it, and the Autonomy control stays inside its card. (At 640-700 pt "Account and model" was overprinted by its
/// value, and "Full auto" stuck out past the card at 640.)
#[test]
fn form_rows_keep_title_value_and_controls_inside_the_card_at_every_width() {
    use crate::ui::primitives::painted::PaintedText;
    use crate::ui::shell::Chrome;
    use gpui::{px, size};
    for chrome in [Chrome::Mac, Chrome::Windows] {
        for width in [386., 640., 700., 720.] {
            let width = f32::max(width, chrome.min_width());
            PaintedText::test(move |cx, _| {
                cx.update(|cx| cx.set_global(chrome));
                let (cx, _) = app(
                    cx,
                    Route::NewBot,
                    state(vec![made("b1", "Forge")], vec![], vec![]),
                    FakeRpc::new(),
                );
                // `debug_bounds` wants a `'static` id: a test may leak a few.
                let leak = |id: String| -> &'static str { Box::leak(id.into_boxed_str()) };
                let bounds = |cx: &mut gpui::VisualTestContext, id: String| {
                    let id = leak(id);
                    cx.debug_bounds(id)
                        .unwrap_or_else(|| panic!("{id} is not on screen"))
                };
                let rows = [
                    "bot_form.model",
                    "bot_form.folder",
                    "bot_form.autonomy",
                    "bot_form.routines",
                ];
                cx.simulate_resize(size(px(width), px(4000.)));
                draw(cx);
                // Autonomy closed says its level at the right, as the others say theirs.
                click(cx, "bot_form.autonomy");
                for row in rows {
                    let (title, header) = (
                        bounds(cx, format!("{row}.title")),
                        bounds(cx, row.to_string()),
                    );
                    let said = format!("{chrome:?} at {width}: {row}");
                    // How wide the title is when nothing shortens it, in its own type.
                    let title_text = text(row);
                    let natural = cx.update(|window, cx| {
                        let style = &crate::ui::style::theme(cx).typography.desktop.ui;
                        let font = gpui::Font {
                            weight: gpui::FontWeight(style.weight),
                            ..gpui::font(crate::ui::style::family(style.font))
                        };
                        let run = gpui::TextRun {
                            len: title_text.len(),
                            font,
                            color: gpui::black(),
                            background_color: None,
                            underline: None,
                            strikethrough: None,
                        };
                        f32::from(
                            window
                                .text_system()
                                .shape_line(title_text.clone().into(), px(style.size), &[run], None)
                                .width,
                        )
                    });
                    // In a narrow window the value goes under the title, which has the whole line.
                    let beside = width >= crate::ui::shell::NARROW;
                    assert!(
                        !beside || f32::from(title.size.width) >= natural - 0.5,
                        "{said}: the title shrank to {title:?}, from {natural}"
                    );
                    if let Some(value) = cx.debug_bounds(leak(format!("{row}.value"))) {
                        assert!(
                            !beside
                                || f32::from(value.left())
                                    >= f32::from(title.left()) + natural - 0.5,
                            "{said}: the value {value:?} overprints the title {title:?}"
                        );
                        assert!(
                            f32::from(value.right()) <= f32::from(header.right()) + 0.5,
                            "{said}: the value {value:?} passes the card {header:?}"
                        );
                    }
                }
                // Autonomy open: every level sits inside its card.
                click(cx, "bot_form.autonomy");
                let card = bounds(cx, "bot_form.autonomy.card".into());
                for level in ["ask", "folder", "full"] {
                    let level = bounds(cx, format!("bot_form.autonomy.levels.{level}"));
                    assert!(
                        f32::from(level.right()) <= f32::from(card.right()) + 0.5
                            && f32::from(level.left()) >= f32::from(card.left()) - 0.5,
                        "{chrome:?} at {width}: a level {level:?} sticks out of its card {card:?}"
                    );
                }
            });
        }
    }
}

/// `identity.test.tsx`: "makes the color and shape pickers two radio groups, with the chosen swatches checked".
#[gpui::test]
fn the_colour_and_shape_pickers_are_two_radio_groups_with_the_choices_checked(
    cx: &mut TestAppContext,
) {
    let (cx, _) = app(
        cx,
        Route::NewBot,
        state(vec![], vec![], vec![]),
        FakeRpc::new(),
    );
    assert_eq!(node("bot_form.color").unwrap().role, "RadioGroup");
    assert_eq!(text("bot_form.color"), "Color");
    assert_eq!(node("bot_form.shape").unwrap().role, "RadioGroup");
    assert_eq!(text("bot_form.shape"), "Shape");
    let radios = ids("bot_form.color.").len() + ids("bot_form.shape.").len();
    assert_eq!(radios, 18);
    click(cx, "bot_form.color.teal");
    click(cx, "bot_form.shape.cloud");
    let checked: Vec<String> = crate::test_driver::nodes()
        .into_iter()
        .filter(|node| {
            (node.id.starts_with("bot_form.color.") || node.id.starts_with("bot_form.shape."))
                && node.toggled
        })
        .map(|node| node.text)
        .collect();
    assert_eq!(checked, ["teal", "cloud"]);
    assert_eq!(text("bot_form.color.teal"), "teal");
    assert_eq!(text("bot_form.shape.rounded-square"), "rounded square");
}

#[gpui::test]
fn create_agent_makes_the_agent_and_opens_its_chat(cx: &mut TestAppContext) {
    let rpc = FakeRpc::new().on::<method::BotsCreate>(|params| {
        let mut bot = made("b9", params["name"].as_str().unwrap_or_default());
        bot.instructions = params["instructions"]
            .as_str()
            .unwrap_or_default()
            .to_owned();
        Ok(bot)
    });
    let (cx, calls) = app(cx, Route::NewBot, state(vec![], vec![], vec![]), rpc);
    assert_eq!(text("screen.new"), "New agent");
    click(cx, "bot_form.name");
    cx.simulate_input("Harbour");
    click(cx, "bot_form.instructions");
    cx.simulate_input("Watch the shipping schedule.");
    click(cx, "new_bot.create");
    draw(cx);
    let made = calls_of(&calls.calls(), "bots.create");
    assert_eq!(made.len(), 1);
    assert_eq!(made[0]["name"], "Harbour");
    assert_eq!(made[0]["instructions"], "Watch the shipping schedule.");
    assert_eq!(
        cx.update(|_, cx| route::current(cx)),
        Route::Chat("b9".into())
    );
}

#[gpui::test]
fn a_name_another_agent_has_is_refused_before_asking_the_daemon(cx: &mut TestAppContext) {
    let (cx, calls) = app(
        cx,
        Route::NewBot,
        state(vec![made("b1", "Forge")], vec![], vec![]),
        FakeRpc::new(),
    );
    click(cx, "bot_form.name");
    cx.simulate_input("Forge");
    click(cx, "new_bot.create");
    draw(cx);
    assert!(node("bot_form.name.problem").is_some(), "says why");
    assert!(calls_of(&calls.calls(), "bots.create").is_empty());
}

#[gpui::test]
fn a_name_over_the_limit_is_said_while_typing_in_new_agent(cx: &mut TestAppContext) {
    let (cx, calls) = app(
        cx,
        Route::NewBot,
        state(vec![], vec![], vec![]),
        FakeRpc::new(),
    );
    click(cx, "bot_form.name");
    cx.simulate_input(&"a".repeat(41));
    draw(cx);
    assert!(
        node("bot_form.name.problem").is_some(),
        "says the name is too long before Create agent"
    );
    assert!(calls_of(&calls.calls(), "bots.create").is_empty());
}

#[gpui::test]
fn a_suggestion_fills_the_form(cx: &mut TestAppContext) {
    let rpc = FakeRpc::new().on::<method::BotsCreate>(|params| {
        Ok(made("b9", params["name"].as_str().unwrap_or_default()))
    });
    let (cx, calls) = app(cx, Route::NewBot, state(vec![], vec![], vec![]), rpc);
    let first = crate::model::suggestions::suggestions()
        .into_iter()
        .next()
        .expect("a suggestion");
    click(cx, "new_bot.suggestion.0");
    click(cx, "new_bot.create");
    draw(cx);
    let made = calls_of(&calls.calls(), "bots.create");
    assert_eq!(made[0]["name"], first.form.name);
    // Its routines are created with it.
    assert_eq!(
        calls_of(&calls.calls(), "routines.create").len(),
        first.routines.len()
    );
}

#[gpui::test]
fn a_routine_that_fails_leaves_the_agent_made_and_names_it(cx: &mut TestAppContext) {
    let rpc = FakeRpc::new()
        .on::<method::BotsCreate>(|_| Ok(made("b9", "Harbour")))
        .on::<method::RoutinesCreate>(|_| {
            Err(client::RpcError::Daemon {
                code: protocol::ErrorCode::Internal,
                message: "No time left today.".into(),
            })
        });
    let (cx, _) = app(cx, Route::NewBot, state(vec![], vec![], vec![]), rpc);
    click(cx, "bot_form.name");
    cx.simulate_input("Harbour");
    click(cx, "bot_form.routines");
    click(cx, "new_bot.routines.add");
    cx.simulate_input("Morning check");
    click(cx, "routine.prompt");
    cx.simulate_input("Check the schedule.");
    click(cx, "routine.save");
    draw(cx);
    click(cx, "new_bot.create");
    draw(cx);
    let said = text("new_bot.problem");
    assert!(
        said.starts_with("Harbour was created, but not these routines: Morning check ("),
        "{said}"
    );
    assert_eq!(text("new_bot.open"), "Open Harbour");
    assert!(node("new_bot.create").is_none(), "it isn't offered again");
}

#[gpui::test]
fn agent_settings_saves_only_what_changed_and_goes_to_the_chat(cx: &mut TestAppContext) {
    let rpc = FakeRpc::new()
        .on::<method::BotsNotes>(|_| {
            Ok(Notes {
                text: String::new(),
            })
        })
        .on::<method::BotsUpdate>(|_| Ok(made("b1", "Forge Two")));
    let (cx, calls) = app(
        cx,
        Route::BotSettings("b1".into()),
        state(vec![made("b1", "Forge")], vec![], vec![]),
        rpc,
    );
    assert_eq!(text("screen.bot_settings"), "Forge");
    assert_eq!(text("bot_settings.notes"), "No notes yet.");
    click(cx, "bot_form.name");
    cx.simulate_input(" Two");
    click(cx, "bot_settings.save");
    draw(cx);
    let updated = calls_of(&calls.calls(), "bots.update");
    assert_eq!(updated.len(), 1);
    assert_eq!(updated[0]["id"], "b1");
    assert_eq!(updated[0]["patch"]["name"], "Forge Two");
    assert!(
        updated[0]["patch"].get("instructions").is_none(),
        "only the name"
    );
    assert_eq!(
        cx.update(|_, cx| route::current(cx)),
        Route::Chat("b1".into())
    );
}

#[gpui::test]
fn delete_agent_asks_first_and_then_goes_home(cx: &mut TestAppContext) {
    let rpc = FakeRpc::new()
        .on::<method::BotsNotes>(|_| {
            Ok(Notes {
                text: "Ship log kept.".into(),
            })
        })
        .on::<method::BotsDelete>(|_| Ok(Empty::default()));
    let (cx, calls) = app(
        cx,
        Route::BotSettings("b1".into()),
        state(vec![made("b1", "Forge")], vec![], vec![]),
        rpc,
    );
    assert_eq!(text("bot_settings.notes"), "Ship log kept.");
    click(cx, "bot_settings.delete");
    draw(cx);
    assert_eq!(text("dialog.title"), "Delete Forge?");
    assert!(
        calls_of(&calls.calls(), "bots.delete").is_empty(),
        "asks first"
    );
    click(cx, "dialog.confirm");
    draw(cx);
    assert_eq!(calls_of(&calls.calls(), "bots.delete")[0]["id"], "b1");
    assert_eq!(cx.update(|_, cx| route::current(cx)), Route::Agents);
    assert!(!cx.update(|window, cx| window.has_active_dialog(cx)));
}

#[gpui::test]
fn an_agent_s_settings_list_its_routines(cx: &mut TestAppContext) {
    let rpc = FakeRpc::new().on::<method::BotsNotes>(|_| {
        Ok(Notes {
            text: String::new(),
        })
    });
    let (cx, _) = app(
        cx,
        Route::BotSettings("b1".into()),
        state(
            vec![made("b1", "Forge")],
            vec![],
            vec![routine("r1", "b1", "Morning check")],
        ),
        rpc,
    );
    click(cx, "bot_form.routines");
    assert!(text("bot_settings.routines.r1").starts_with("Morning check, "));
}

#[gpui::test]
fn an_unknown_agent_has_no_settings_and_goes_home(cx: &mut TestAppContext) {
    let (cx, _) = app(
        cx,
        Route::BotSettings("gone".into()),
        state(vec![], vec![], vec![]),
        FakeRpc::new(),
    );
    draw(cx);
    assert_eq!(cx.update(|_, cx| route::current(cx)), Route::Agents);
}

/// T5.6: Tab leaves a multi-line field (gpui-kit's would indent, trapping the keyboard), and Shift+Tab comes back.
#[gpui::test]
fn tab_leaves_the_instructions_and_shift_tab_comes_back(cx: &mut TestAppContext) {
    let (cx, _) = app(
        cx,
        Route::NewBot,
        state(vec![], vec![], vec![]),
        FakeRpc::new(),
    );
    click(cx, "bot_form.instructions");
    assert!(node("bot_form.instructions").unwrap().focused);
    cx.simulate_keystrokes("tab");
    draw(cx);
    assert!(
        !node("bot_form.instructions").unwrap().focused,
        "Tab moved on"
    );
    cx.simulate_keystrokes("shift-tab");
    draw(cx);
    assert!(
        node("bot_form.instructions").unwrap().focused,
        "Shift+Tab came back"
    );
}

/// The dialog fit (every dialog's check): Delete agent, and the Full auto warning, at 1000 x 600 and at 360 x 600.
#[gpui::test]
fn dialog_fits_every_agent_confirmation(cx: &mut TestAppContext) {
    let rpc = FakeRpc::new().on::<method::BotsNotes>(|_| {
        Ok(Notes {
            text: String::new(),
        })
    });
    let (cx, _) = app(
        cx,
        Route::BotSettings("b1".into()),
        state(vec![made("b1", "Forge")], vec![], vec![]),
        rpc,
    );
    let confirm = ["dialog.cancel", "dialog.confirm"];
    click(cx, "bot_settings.delete");
    assert_eq!(text("dialog.title"), "Delete Forge?");
    dialog_fits(cx, &confirm);
    click(cx, "dialog.cancel");
    click(cx, "bot_form.autonomy.levels.full");
    assert_eq!(text("dialog.title"), "Let Forge work without asking?");
    dialog_fits(cx, &confirm);
}

/// Agent settings for Scout, in Kiln on a Mac, light.
#[cfg(target_os = "macos")]
fn kiln_settings(cx: &mut TestAppContext) -> &mut gpui::VisualTestContext {
    cx.update(|cx| cx.set_global(crate::ui::shell::Chrome::Mac));
    let (cx, _) = app(
        cx,
        Route::BotSettings("b1".into()),
        state(vec![made("b1", "Scout")], vec![], vec![]),
        FakeRpc::new(),
    );
    crate::ui::primitives::liquid::show_kiln(cx, desktop_host::device_settings::Theme::Light);
    cx
}

/// The chip's bounds, and how far its name (the page's heading) sits from its left and right ends.
fn chip_and_name(
    cx: &mut gpui::VisualTestContext,
    heading: &str,
) -> (crate::test_driver::UiBounds, (f32, f32)) {
    let chip = cx.debug_bounds("bots.chip").expect("the chip");
    let name = node(heading).expect("the heading").bounds;
    let chip = crate::test_driver::UiBounds {
        x: f32::from(chip.origin.x),
        y: f32::from(chip.origin.y),
        width: f32::from(chip.size.width),
        height: f32::from(chip.size.height),
    };
    let insets = (name.x - chip.x, chip.x + chip.width - (name.x + name.width));
    (chip, insets)
}

/// Plan 0.7.LG1: in Kiln on a Mac, Back on Agent settings and on New agent is a round glass button, 36 pt, still named
/// "Back" under its 0.7.1 id, and it still goes to Agents. The agent's chip is 40 pt high in the middle of the page
/// (as much room is left free after it as Back takes before it), and the room around it still moves the window with
/// no control in it.
#[cfg(target_os = "macos")]
#[gpui::test]
fn kilns_back_is_a_round_button_and_the_chip_sits_in_the_middle(cx: &mut TestAppContext) {
    use crate::ui::testing::drag_areas_in_top_band;
    let cx = kiln_settings(cx);
    for (route, back, drag, heading) in [
        (
            Route::BotSettings("b1".into()),
            "bot_settings.back",
            "bot_settings.drag",
            "screen.bot_settings",
        ),
        (Route::NewBot, "new_bot.back", "new_bot.drag", "screen.new"),
    ] {
        cx.update(|_, cx| {
            use crate::ui::shell::route::Navigate as _;
            cx.navigate(route.clone());
        });
        draw(cx);
        let button = node(back).unwrap_or_else(|| panic!("{back}"));
        assert_eq!(
            (button.role.as_str(), button.text.as_str(), button.enabled),
            ("Button", "Back", true),
            "{back}"
        );
        assert_eq!(
            (button.bounds.width, button.bounds.height),
            (36., 36.),
            "{back}"
        );

        // Back starts at the header's 40 pt of padding, and the chip is in the middle of the header.
        let header = cx.debug_bounds("bots.header").expect("the header");
        assert_eq!(button.bounds.x, f32::from(header.origin.x) + 40., "{back}");
        let page = f32::from(header.center().x);
        let (chip, _) = chip_and_name(cx, heading);
        assert_eq!(chip.height, 40., "{heading}");
        assert!(
            (chip.x + chip.width / 2. - page).abs() <= 0.5,
            "{heading}: the chip's middle {} is the header's {page}",
            chip.x + chip.width / 2.
        );

        let (areas, inside) = drag_areas_in_top_band(cx, &[drag]);
        assert!(!areas.is_empty(), "{drag} moves the window");
        assert!(inside.is_empty(), "no control lies in {drag}: {inside:?}");

        click(cx, back);
        assert_eq!(
            cx.update(|_, cx| route::current(cx)),
            Route::Agents,
            "{back}"
        );
    }
}

/// The design's glass chip (`.lq.bchip`): inside its 1 pt border, 10 pt before the 24 pt avatar, 8 pt to the name, and
/// 16 pt after the last word.
#[cfg(target_os = "macos")]
#[gpui::test]
fn kilns_agent_chip_has_the_designs_padding(cx: &mut TestAppContext) {
    let cx = kiln_settings(cx);
    cx.update(|_, cx| {
        use crate::ui::shell::route::Navigate as _;
        cx.navigate(Route::NewBot);
    });
    draw(cx);
    assert_eq!(text("screen.new"), "New agent");
    let (chip, insets) = chip_and_name(cx, "screen.new");
    assert_eq!(chip.height, 40.);
    assert_eq!(insets, (1. + 10. + 24. + 8., 16. + 1.));
}

/// "Aegis and Windows unchanged": outside Kiln on a Mac, Back is the quiet link 0.7.1 drew (origin/main's
/// `bots::header`: `Link::new(back, "Back").quiet().icon("arrow-left")`), its word beside its arrow, and the chip is
/// 0.7.1's (origin/main's `bots::chip`: 40 px high, 14 px each side, the 24 px avatar, 8 px, the name).
#[gpui::test]
fn outside_kiln_on_a_mac_back_is_the_link_and_the_chip_is_the_one_it_was(cx: &mut TestAppContext) {
    use crate::ui::shell::Chrome;
    use crate::ui::style::{Appearance, LessTransparency, show_appearance};
    use desktop_host::device_settings::{Theme as Mode, ThemeSkin};
    for (chrome, skin) in [
        (Chrome::Windows, ThemeSkin::Aegis),
        (Chrome::Windows, ThemeSkin::Kiln),
        (Chrome::Mac, ThemeSkin::Aegis),
    ] {
        cx.update(|cx| cx.set_global(chrome));
        let (cx, _) = app(
            cx,
            Route::NewBot,
            state(vec![made("b1", "Scout")], vec![], vec![]),
            FakeRpc::new(),
        );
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
        draw(cx);
        let said = format!("{chrome:?} {skin:?}");
        let back = node("new_bot.back").expect("Back");
        assert_eq!(
            (back.role.as_str(), back.text.as_str()),
            ("Button", "Back"),
            "{said}"
        );
        // A link: an 18 px line over its 1 px gap and 1 px underline, the word beside a 16 px arrow.
        assert_eq!(back.bounds.height, 20., "{said}");
        assert!(back.bounds.width > 36., "{said}: the word shows");

        let (chip, insets) = chip_and_name(cx, "screen.new");
        assert_eq!(chip.height, 40., "{said}");
        assert_eq!(insets, (14. + 24. + 8., 14.), "{said}");
        // Nothing is left free after the chip: its room runs from 16 px after Back to the header's 40 px of padding.
        let header = cx.debug_bounds("bots.header").expect("the header");
        let room = (
            back.bounds.x + back.bounds.width + 16.,
            f32::from(header.origin.x + header.size.width) - 40.,
        );
        let middle = (room.0 + room.1) / 2.;
        assert!(
            (chip.x + chip.width / 2. - middle).abs() <= 0.5,
            "{said}: the chip's middle {} is the middle {middle} of the room after Back, as it was",
            chip.x + chip.width / 2.
        );

        click(cx, "new_bot.back");
        assert_eq!(
            cx.update(|_, cx| route::current(cx)),
            Route::Agents,
            "{said}"
        );
    }
}

/// A dialog's close cross is the kit's ghost button, whose icon takes the kit's `secondary_foreground`. The kit keeps
/// its light theme whatever the app shows, so in dark mode the cross was near-black on the dark dialog (1.2:1).
#[test]
fn a_dialog_s_close_cross_can_be_seen_in_light_and_dark() {
    use crate::ui::primitives::painted::{PaintedText, contrast};
    use crate::ui::shell::Chrome;
    use crate::ui::style::{Appearance, show_appearance};
    use desktop_host::device_settings::{Theme as Mode, ThemeSkin};
    for (chrome, skin) in [
        (Chrome::Windows, ThemeSkin::Aegis),
        (Chrome::Mac, ThemeSkin::Aegis),
        (Chrome::Mac, ThemeSkin::Kiln),
    ] {
        for mode in [Mode::Light, Mode::Dark] {
            PaintedText::test(move |cx, _| {
                cx.update(|cx| cx.set_global(chrome));
                let (cx, _) = app(
                    cx,
                    Route::NewBot,
                    state(vec![], vec![], vec![]),
                    FakeRpc::new(),
                );
                cx.update(|_, cx| {
                    show_appearance(
                        Appearance {
                            mode,
                            skin,
                            ..Appearance::default()
                        },
                        cx,
                    )
                });
                draw(cx);
                let (ink, fill) = cx.update(|_, cx| {
                    let fill = crate::ui::style::palette(cx).surface.raised;
                    (
                        gpui_kit::component::Theme::global(cx).secondary_foreground,
                        gpui::Rgba::from(crate::ui::style::hsla(fill)),
                    )
                });
                let ratio = contrast(ink, fill);
                assert!(
                    ratio >= 3.,
                    "{chrome:?} {skin:?} {mode:?}: the close cross is {ratio}:1 on the dialog"
                );
            });
        }
    }
}

fn account(provider: &str) -> protocol::accounts::AccountInfo {
    serde_json::from_value(serde_json::json!({
        "id": format!("{provider}-1"), "provider": provider, "label": format!("{provider} key"), "kind": "api_key",
        "isDefault": true, "isFallback": false, "spendingCapUsd": null, "createdAt": "2026-10-01T00:00:00.000Z",
        "hasCredential": true, "setup": null, "limits": [], "signIn": null,
        "spending": { "knownUsd": 0, "unknownRows": 0, "capUsd": null, "blocked": false }
    }))
    .expect("an account")
}

fn with_accounts(bots: Vec<Bot>, providers: &[&str]) -> crate::model::state::AppState {
    let mut state = state(bots, vec![], vec![]);
    state.accounts = Some(providers.iter().map(|provider| account(provider)).collect());
    state
}

fn models(count: usize) -> Vec<protocol::model::ModelInfo> {
    (0..count)
        .map(|at| {
            serde_json::from_value(serde_json::json!(
                { "id": format!("m{at}"), "label": format!("Model {at}"), "isDefault": false }
            ))
            .expect("a model")
        })
        .collect()
}

#[gpui::test]
fn a_new_provider_has_a_tab_only_with_an_account(cx: &mut TestAppContext) {
    let rpc = FakeRpc::new().on::<method::ModelsList>(|_| Ok(models(2)));
    let state = with_accounts(vec![], &["openrouter"]);
    let (cx, _) = app(cx, Route::NewBot, state, rpc);
    click(cx, "bot_form.model");
    draw(cx);
    assert!(node("bot_form.model.provider.claude").is_some());
    assert!(node("bot_form.model.provider.codex").is_some());
    assert!(node("bot_form.model.provider.openrouter").is_some());
    assert!(node("bot_form.model.provider.opencode").is_none());
    assert!(node("bot_form.model.provider.antigravity").is_none());
    assert!(node("bot_form.model.filter").is_none(), "a short list");
}

#[gpui::test]
fn a_long_model_list_can_be_filtered(cx: &mut TestAppContext) {
    let rpc = FakeRpc::new().on::<method::ModelsList>(|_| Ok(models(20)));
    let state = with_accounts(vec![], &["openrouter"]);
    let (cx, _) = app(cx, Route::NewBot, state, rpc);
    click(cx, "bot_form.model");
    draw(cx);
    click(cx, "bot_form.model.provider.openrouter");
    draw(cx);
    click(cx, "bot_form.model.filter");
    cx.simulate_input("model 17");
    draw(cx);
    assert!(node("bot_form.model.model.m17").is_some());
    assert!(node("bot_form.model.model.m1").is_none());
}

#[gpui::test]
fn antigravity_is_created_only_on_full_auto(cx: &mut TestAppContext) {
    let rpc = FakeRpc::new()
        .on::<method::ModelsList>(|_| Ok(models(2)))
        .on::<method::BotsCreate>(|_| Ok(made("b9", "Harbour")));
    let state = with_accounts(vec![], &["antigravity"]);
    let (cx, calls) = app(cx, Route::NewBot, state, rpc);
    click(cx, "bot_form.name");
    cx.simulate_input("Harbour");
    click(cx, "bot_form.model");
    draw(cx);
    click(cx, "bot_form.model.provider.antigravity");
    draw(cx);
    click(cx, "new_bot.create");
    draw(cx);
    assert!(calls_of(&calls.calls(), "bots.create").is_empty());
    assert!(node("new_bot.problem").is_some(), "says why beside Create");
    click(cx, "bot_form.autonomy.levels.ask");
    draw(cx);
    click(cx, "bot_form.autonomy.levels.full");
    draw(cx);
    click(cx, "dialog.confirm");
    draw(cx);
    click(cx, "new_bot.create");
    draw(cx);
    let made = calls_of(&calls.calls(), "bots.create");
    assert_eq!(made.len(), 1);
    assert_eq!(made[0]["provider"], "antigravity");
    assert_eq!(made[0]["autonomy"], "full");
}

#[gpui::test]
fn an_antigravity_agent_on_another_autonomy_cannot_be_saved(cx: &mut TestAppContext) {
    let rpc = FakeRpc::new()
        .on::<method::BotsNotes>(|_| {
            Ok(Notes {
                text: String::new(),
            })
        })
        .on::<method::ModelsList>(|_| Ok(models(2)));
    let mut forge = made("b1", "Forge");
    forge.provider = protocol::model::Provider::Antigravity;
    let state = with_accounts(vec![forge], &["antigravity"]);
    let (cx, calls) = app(cx, Route::BotSettings("b1".into()), state, rpc);
    click(cx, "bot_form.name");
    cx.simulate_input(" Two");
    click(cx, "bot_settings.save");
    draw(cx);
    assert!(calls_of(&calls.calls(), "bots.update").is_empty());
    assert!(
        node("bot_settings.problem").is_some(),
        "says why beside Save"
    );
}

#[gpui::test]
fn a_new_agent_starts_on_the_ready_provider_and_a_suggestion_keeps_it(cx: &mut TestAppContext) {
    let rpc = FakeRpc::new()
        .on::<method::ModelsList>(|_| Ok(models(2)))
        .on::<method::BotsCreate>(|_| Ok(made("b9", "Harbour")))
        .on::<method::RoutinesCreate>(|_| Ok(routine("r1", "b9", "Inbox")));
    let state = with_accounts(vec![], &["openrouter"]);
    let (cx, calls) = app(cx, Route::NewBot, state, rpc);
    draw(cx);
    click(cx, "new_bot.suggestion.0");
    draw(cx);
    click(cx, "new_bot.create");
    draw(cx);
    let made = calls_of(&calls.calls(), "bots.create");
    assert_eq!(made[0]["provider"], "openrouter");
    assert_eq!(made[0]["model"], "m0");
}

#[gpui::test]
fn tab_brings_each_model_of_a_long_list_into_view(cx: &mut TestAppContext) {
    let rpc = FakeRpc::new().on::<method::ModelsList>(|_| Ok(models(20)));
    let state = with_accounts(vec![], &["openrouter"]);
    let (cx, _) = app(cx, Route::NewBot, state, rpc);
    cx.simulate_resize(gpui::size(gpui::px(1200.), gpui::px(600.)));
    click(cx, "bot_form.model");
    draw(cx);
    click(cx, "bot_form.model.filter");
    // A few stops more than the models, for what stands between the filter and the list.
    for _ in 0..30 {
        cx.simulate_keystrokes("tab");
        draw(cx);
        draw(cx);
        if node("bot_form.model.model.m19").is_some_and(|model| model.focused) {
            break;
        }
    }
    let last = node("bot_form.model.model.m19").expect("the last model");
    assert!(last.focused);
    let page = node("main").expect("the page").bounds;
    assert!(
        last.bounds.y >= page.y && last.bounds.y + last.bounds.height <= page.y + page.height,
        "{:?} in {page:?}",
        last.bounds
    );
}

/// Two accounts of one new provider can have different models: the list, and a model the new account lacks, follow.
#[gpui::test]
fn the_models_are_those_of_the_chosen_account(cx: &mut TestAppContext) {
    let rpc = FakeRpc::new()
        .on::<method::ModelsList>(|params| {
            let mut models = models(3);
            Ok(match params["accountId"].as_str() {
                Some("go") => models.split_off(2),
                _ => models.drain(..2).collect(),
            })
        })
        .on::<method::BotsCreate>(|_| Ok(made("b9", "Harbour")));
    let mut state = with_accounts(vec![], &["opencode", "opencode"]);
    let go = &mut state.accounts.as_mut().expect("accounts")[1];
    (go.id, go.is_default) = ("go".into(), false);
    let (cx, calls) = app(cx, Route::NewBot, state, rpc);
    click(cx, "bot_form.name");
    cx.simulate_input("Harbour");
    click(cx, "bot_form.model");
    draw(cx);
    assert!(node("bot_form.model.model.m0").is_some());
    assert!(node("bot_form.model.model.m2").is_none());
    click(cx, "bot_form.model.account.go");
    draw(cx);
    assert!(node("bot_form.model.model.m0").is_none());
    assert!(node("bot_form.model.model.m2").is_some());
    cx.simulate_keystrokes("escape");
    draw(cx);
    click(cx, "new_bot.create");
    draw(cx);
    let made = calls_of(&calls.calls(), "bots.create");
    assert_eq!(made[0]["accountId"], "go");
    assert_eq!(made[0]["model"], "m2");
}
