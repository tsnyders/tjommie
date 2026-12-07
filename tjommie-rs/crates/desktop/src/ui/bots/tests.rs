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

/// Agent settings lists every model too: the provider's listed ones, then its hidden ones under More models.
#[gpui::test]
fn agent_settings_lists_more_models(cx: &mut TestAppContext) {
    use protocol::model::ModelInfo;
    let model = |id: &str, label: &str| ModelInfo {
        id: id.into(),
        label: label.into(),
        is_default: false,
    };
    let rpc = FakeRpc::new()
        .on::<method::BotsNotes>(|_| {
            Ok(Notes {
                text: String::new(),
            })
        })
        .on::<method::ModelsList>(move |_| Ok(vec![model("opus", "Claude Opus (latest)")]))
        .on::<method::ModelsMore>(move |_| Ok(vec![model("x-hidden", "Hidden one")]));
    let (cx, _) = app(
        cx,
        Route::BotSettings("b1".into()),
        state(vec![made("b1", "Forge")], vec![], vec![]),
        rpc,
    );
    click(cx, "bot_form.model");
    draw(cx);
    draw(cx);
    assert!(node("bot_form.model.model.opus").is_some());
    assert_eq!(text("bot_form.model.more"), "More models");
    assert!(node("bot_form.model.model.x-hidden").is_some());
}

/// Many-agents plan, task 4: New agent saves the description and thinking level after making the agent.
#[gpui::test]
fn new_agent_saves_description_and_thinking(cx: &mut TestAppContext) {
    let rpc = FakeRpc::new()
        .on::<method::BotsCreate>(|params| {
            Ok(made("b9", params["name"].as_str().unwrap_or_default()))
        })
        .on::<method::BotsSetDescription>(|_| Ok(Empty {}))
        .on::<method::BotsSetDetails>(|_| Ok(Empty {}));
    let (cx, calls) = app(cx, Route::NewBot, state(vec![], vec![], vec![]), rpc);
    click(cx, "bot_form.name");
    cx.simulate_input("Harbour");
    click(cx, "bot_form.description");
    cx.simulate_input("Reviews pull requests");
    click(cx, "bot_form.effort");
    click(cx, "bot_form.effort.levels.high");
    click(cx, "new_bot.create");
    for _ in 0..4 {
        draw(cx);
    }
    assert_eq!(
        calls_of(&calls.calls(), "bots.setDescription"),
        [serde_json::json!({ "botId": "b9", "text": "Reviews pull requests" })]
    );
    assert_eq!(
        calls_of(&calls.calls(), "bots.setDetails"),
        [serde_json::json!({ "botId": "b9", "effort": "high", "paseoId": null })]
    );
}

/// Changing the thinking level keeps the Paseo profile the agent came from; an unchanged description isn't sent.
#[gpui::test]
fn editing_keeps_the_paseo_origin(cx: &mut TestAppContext) {
    let rpc = FakeRpc::new()
        .on::<method::BotsNotes>(|_| {
            Ok(Notes {
                text: String::new(),
            })
        })
        .on::<method::BotsUpdate>(|_| Ok(made("b1", "Forge")))
        .on::<method::BotsSetDescription>(|_| Ok(Empty {}))
        .on::<method::BotsSetDetails>(|_| Ok(Empty {}));
    let details = protocol::bot_details::BotDetails {
        bot_id: "b1".into(),
        effort: Some(protocol::bot_details::Effort::Low),
        paseo_id: Some("p1".into()),
    };
    let (cx, calls) = app(
        cx,
        Route::BotSettings("b1".into()),
        crate::model::state::AppState {
            bot_details: Some(vec![details]),
            ..state(vec![made("b1", "Forge")], vec![], vec![])
        },
        rpc,
    );
    click(cx, "bot_form.effort");
    click(cx, "bot_form.effort.levels.max");
    click(cx, "bot_settings.save");
    for _ in 0..4 {
        draw(cx);
    }
    assert_eq!(
        calls_of(&calls.calls(), "bots.setDetails"),
        [serde_json::json!({ "botId": "b1", "effort": "max", "paseoId": "p1" })]
    );
    assert!(calls_of(&calls.calls(), "bots.setDescription").is_empty());
}

/// The thinking choices are the provider's: Codex has no Max, OpenCode has none.
#[gpui::test]
fn thinking_follows_the_provider(cx: &mut TestAppContext) {
    use crate::model::labels::{clamp_effort, efforts_for};
    use protocol::bot_details::Effort;
    use protocol::model::Provider;
    assert!(!efforts_for(Provider::Codex).contains(&Effort::Max));
    assert!(efforts_for(Provider::Claude).contains(&Effort::Max));
    assert!(efforts_for(Provider::OpenCode).is_empty());
    assert_eq!(
        clamp_effort(Some(Effort::Max), Provider::Codex),
        Some(Effort::Xhigh)
    );
    assert_eq!(clamp_effort(Some(Effort::High), Provider::OpenCode), None);
    assert_eq!(clamp_effort(None, Provider::Claude), None);
    let mut open = made("b1", "Forge");
    open.provider = Provider::OpenCode;
    let rpc = FakeRpc::new().on::<method::BotsNotes>(|_| {
        Ok(Notes {
            text: String::new(),
        })
    });
    let (_cx, _) = app(
        cx,
        Route::BotSettings("b1".into()),
        state(vec![open], vec![], vec![]),
        rpc,
    );
    assert!(
        node("bot_form.effort").is_none(),
        "OpenCode has no thinking level"
    );
    assert!(node("bot_form.description").is_some());
}
