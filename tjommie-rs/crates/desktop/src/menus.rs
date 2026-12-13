//! The Mac's menu bar (plan M3a B2): Tjommie, Edit, View, Agent and Window. The tree and its keys are plain functions, so
//! they are tested on every OS; `init` installs them and is called on a Mac only, so Windows has no menus and no new
//! bindings.
//!
//! Approve (⌘↩) and Deny (⌘⌫) are bound outside text fields and overlays, so ⌘⌫ still deletes to the start of the line
//! while typing. A focused approval card answers itself; anywhere else the app-wide handler answers the open chat's
//! oldest waiting approval (`approval::answer_open_chat`). Picking either item with the mouse always works, so the
//! handler never refuses; instead a key the window leaves unhandled never reaches the menu. AppKit offers a key to the
//! menu bar's equivalent when the window reports it unhandled, so a field's unhandled ⌘↩ (a one-line field, the
//! composer) is taken here (`init`), and an overlay holds both keys (`KeepKey`). The Mac spike (SP4) confirms it.

use gpui::{
    AnyWindowHandle, App, KeyBinding, Menu, MenuItem, OsAction, SystemMenuType, Window, actions,
};
use gpui_kit::component::input as edit;

use crate::guard::guarded;
use crate::keymap::{Approve, Deny, QuitApp, ZoomIn, ZoomOut, ZoomReset};
use crate::motion::keyboard::Trigger;
use crate::ui::chat::approval::answer_open_chat;
use crate::ui::settings::window::OpenSettings;
use crate::ui::shell::data::{Command, ShellData};
use crate::ui::shell::route::{Navigate as _, Route, Section};

actions!(
    menus,
    [
        /// Tjommie menu: About Tjommie (Settings, About).
        About,
        /// Tjommie menu: checks for an update now.
        CheckForUpdates,
        /// Tjommie menu: the dialog that pairs with a PC.
        PairWithPc,
        /// Tjommie menu: hides the app (⌘H).
        HideApp,
        /// Tjommie menu: hides every other app (⌥⌘H).
        HideOthers,
        /// Tjommie menu: shows the other apps again.
        ShowAll,
        /// Agent menu: the New agent screen (⌘N).
        NewAgent,
        /// Agent menu: the New room dialog (⇧⌘N).
        NewRoom,
        /// Agent menu: opens or closes the browser panel (⇧⌘B; ⌘B stays, unlisted).
        ShowBrowser,
        /// Window menu: minimizes the window in front (⌘M).
        Minimize,
        /// Window menu: zooms the window in front.
        ZoomWindow,
        /// Window menu: brings every window of the app forward.
        BringAllToFront,
        /// ⌘↩ and ⌘⌫ inside an overlay: nothing to do. It is bound so that the window reports the key handled, and the
        /// menu's Approve and Deny don't answer for it.
        KeepKey,
    ]
);

/// The menu bar, left to right.
pub fn menus() -> Vec<Menu> {
    vec![
        Menu::new("Tjommie").items([
            MenuItem::action("About Tjommie", About),
            MenuItem::action("Check for Updates\u{2026}", CheckForUpdates),
            MenuItem::separator(),
            MenuItem::action("Settings\u{2026}", OpenSettings),
            MenuItem::action("Pair with a PC\u{2026}", PairWithPc),
            MenuItem::separator(),
            MenuItem::os_submenu("Services", SystemMenuType::Services),
            MenuItem::separator(),
            MenuItem::action("Hide Tjommie", HideApp),
            MenuItem::action("Hide Others", HideOthers),
            MenuItem::action("Show All", ShowAll),
            MenuItem::separator(),
            MenuItem::action("Quit Tjommie", QuitApp),
        ]),
        Menu::new("Edit").items([
            MenuItem::os_action("Undo", edit::Undo, OsAction::Undo),
            MenuItem::os_action("Redo", edit::Redo, OsAction::Redo),
            MenuItem::separator(),
            MenuItem::os_action("Cut", edit::Cut, OsAction::Cut),
            MenuItem::os_action("Copy", edit::Copy, OsAction::Copy),
            MenuItem::os_action("Paste", edit::Paste, OsAction::Paste),
            MenuItem::os_action("Select All", edit::SelectAll, OsAction::SelectAll),
        ]),
        Menu::new("View").items([
            MenuItem::action("Zoom In", ZoomIn),
            MenuItem::action("Zoom Out", ZoomOut),
            MenuItem::action("Actual Size", ZoomReset),
        ]),
        Menu::new("Agent").items([
            MenuItem::action("New Agent\u{2026}", NewAgent),
            MenuItem::action("New Room\u{2026}", NewRoom),
            MenuItem::separator(),
            MenuItem::action("Approve", Approve),
            MenuItem::action("Deny", Deny),
            MenuItem::separator(),
            MenuItem::action("Show Browser", ShowBrowser),
        ]),
        Menu::new("Window").items([
            MenuItem::action("Minimize", Minimize),
            MenuItem::action("Zoom", ZoomWindow),
            MenuItem::separator(),
            MenuItem::action("Bring All to Front", BringAllToFront),
        ]),
    ]
}

/// The overlays: gpui-kit's dialog, sheet and menu, and a Logins window.
const OVERLAYS: &str = "Sheet || Dialog || PopoverContent || Logins";

/// The menus' own keys, for a Mac. The zoom keys, ⌘B and ⌘Q are `keymap::app_wide`'s already.
pub fn bindings() -> Vec<KeyBinding> {
    // Outside text fields and overlays only: inside a field ⌘⌫ deletes to the start of the line and ⌘↩ is the field's;
    // under an open dialog a key answers the dialog, not the approval behind it.
    let outside = format!("!Input && {}", crate::keymap::OUTSIDE_OVERLAYS);
    vec![
        // In an overlay (a field in it keeps its own, deeper binding of these keys), the key is held, not passed on.
        KeyBinding::new("cmd-enter", KeepKey, Some(OVERLAYS)),
        KeyBinding::new("cmd-backspace", KeepKey, Some(OVERLAYS)),
        KeyBinding::new("cmd-,", OpenSettings, None),
        KeyBinding::new("cmd-n", NewAgent, None),
        KeyBinding::new("cmd-shift-n", NewRoom, None),
        KeyBinding::new("cmd-enter", Approve, Some(outside.as_str())),
        KeyBinding::new("cmd-backspace", Deny, Some(outside.as_str())),
        KeyBinding::new("cmd-shift-b", ShowBrowser, Some("!Logins")),
        KeyBinding::new("cmd-h", HideApp, None),
        KeyBinding::new("cmd-alt-h", HideOthers, None),
        KeyBinding::new("cmd-m", Minimize, None),
    ]
}

/// Runs `work` in `window` once the action that asked for it has returned. An action handler runs inside the update of
/// the window in front, and GPUI takes that window out of its slot meanwhile: updating it from the handler fails with
/// "window not found". After the handler the window is back. A window that is gone is logged, never dropped silently.
fn later(
    window: AnyWindowHandle,
    what: &'static str,
    cx: &mut App,
    work: impl FnOnce(&mut Window, &mut App) + 'static,
) {
    cx.defer(move |cx| {
        guarded(what, || {
            if let Err(error) = window.update(cx, |_, window, cx| work(window, cx)) {
                log::error!("Could not {what}: the window is gone ({error})");
            }
        });
    });
}

/// Installs the menu bar and the handlers of its items. `main` is the app's main window: the dialogs and the chat's
/// approvals are its, so those items bring it forward. Handlers of Approve and Deny here run when no approval card has
/// the keyboard.
pub fn init(main: AnyWindowHandle, cx: &mut App) {
    cx.on_action(|_: &About, cx: &mut App| {
        guarded("open About", || {
            cx.navigate(Route::Settings(Section::About))
        });
    });
    cx.on_action(|_: &CheckForUpdates, cx: &mut App| {
        guarded("check for updates", || {
            if let Some(app) = crate::app_controls::controls(cx) {
                app.check_for_updates();
            }
            // General shows how the check goes.
            cx.navigate(Route::Settings(Section::General));
        });
    });
    cx.on_action(move |_: &PairWithPc, cx: &mut App| {
        guarded("pair with a PC", || {
            later(main, "open the pairing dialog", cx, |window, cx| {
                window.activate_window();
                ShellData::command(Command::ConnectAnother, window, cx);
            });
        });
    });
    cx.on_action(|_: &HideApp, cx: &mut App| {
        guarded("hide the app", || cx.hide());
    });
    cx.on_action(|_: &HideOthers, cx: &mut App| {
        guarded("hide the other apps", || cx.hide_other_apps());
    });
    cx.on_action(|_: &ShowAll, cx: &mut App| {
        guarded("show the other apps", || cx.unhide_other_apps());
    });
    cx.on_action(move |_: &NewAgent, cx: &mut App| {
        guarded("open New agent", || {
            later(main, "open New agent", cx, |window, cx| {
                window.activate_window();
                cx.navigate(Route::NewBot);
            });
        });
    });
    cx.on_action(move |_: &NewRoom, cx: &mut App| {
        guarded("open New room", || {
            later(main, "open New room", cx, |window, cx| {
                window.activate_window();
                crate::ui::rooms::open_room_form(None, window, cx);
            });
        });
    });
    cx.on_action(move |_: &Approve, cx: &mut App| {
        guarded("approve from the menu", || answer(main, true, cx));
    });
    cx.on_action(move |_: &Deny, cx: &mut App| {
        guarded("deny from the menu", || answer(main, false, cx));
    });
    cx.on_action(|_: &ShowBrowser, cx: &mut App| {
        guarded("show the browser", || {
            crate::ui::chat::exchange::toggle_panel(Trigger::Keyboard, cx)
        });
    });
    cx.on_action(|_: &Minimize, cx: &mut App| {
        guarded("minimize the window", || {
            if let Some(window) = cx.active_window() {
                later(window, "minimize the window", cx, |window, _| {
                    window.minimize_window()
                });
            }
        });
    });
    cx.on_action(|_: &ZoomWindow, cx: &mut App| {
        guarded("zoom the window", || {
            if let Some(window) = cx.active_window() {
                later(window, "zoom the window", cx, |window, _| {
                    window.zoom_window()
                });
            }
        });
    });
    cx.on_action(|_: &BringAllToFront, cx: &mut App| {
        guarded("bring the windows forward", || {
            for window in cx.windows() {
                later(window, "bring the window forward", cx, |window, _| {
                    window.activate_window()
                });
            }
        });
    });
    cx.on_action(|_: &KeepKey, _: &mut App| {
        guarded("hold a key in an overlay", || {});
    });
    // ⌘↩ in a text field that leaves it unhandled (a one-line field, the composer) is the field's, not the menu's
    // Approve: taking it here makes the window report it handled, so AppKit never offers it to the menu bar. Plain
    // Enter and Shift+Enter pass on as before.
    cx.on_action(|action: &edit::Enter, cx: &mut App| {
        guarded("hold ⌘↩ in a field", || {
            if !action.secondary {
                cx.propagate();
            }
        });
    });
    cx.set_menus(menus());
}

/// The open chat's oldest waiting approval, answered: approved once, or denied. It happens in the main window, which
/// comes forward so that the answer is seen. A mouse pick of the item always answers.
fn answer(main: AnyWindowHandle, approve: bool, cx: &mut App) {
    use protocol::model::ApprovalDecision;
    let decision = if approve {
        ApprovalDecision::Once
    } else {
        ApprovalDecision::Deny
    };
    later(main, "answer from the menu", cx, move |window, cx| {
        window.activate_window();
        answer_open_chat(decision, window, cx);
    });
}

#[cfg(test)]
mod tests {
    use std::cell::Cell;
    use std::rc::Rc;

    use gpui::{
        Action, InteractiveElement as _, IntoElement as _, ParentElement as _, Styled as _, div,
    };

    use super::*;
    use crate::ui::primitives::test_window;

    actions!(menus_test, [Probe]);

    fn names(menu: &Menu) -> Vec<String> {
        menu.items
            .iter()
            .map(|item| match item {
                MenuItem::Separator => "-".to_owned(),
                MenuItem::Submenu(menu) => menu.name.to_string(),
                MenuItem::SystemMenu(menu) => menu.name.to_string(),
                MenuItem::Action { name, .. } => name.to_string(),
            })
            .collect()
    }

    /// Whether the item called `label` in `menu` runs `expected`.
    fn runs(menu: &Menu, label: &str, expected: impl Action) -> bool {
        menu.items.iter().any(|item| {
            matches!(item, MenuItem::Action { name, action, .. }
                if name.as_ref() == label && action.partial_eq(&expected))
        })
    }

    #[test]
    fn the_menu_bar_has_tjommie_edit_view_agent_and_window_in_order() {
        let bar = menus();
        let titles: Vec<_> = bar.iter().map(|menu| menu.name.to_string()).collect();
        assert_eq!(titles, ["Tjommie", "Edit", "View", "Agent", "Window"]);
        assert_eq!(
            names(&bar[0]),
            [
                "About Tjommie",
                "Check for Updates\u{2026}",
                "-",
                "Settings\u{2026}",
                "Pair with a PC\u{2026}",
                "-",
                "Services",
                "-",
                "Hide Tjommie",
                "Hide Others",
                "Show All",
                "-",
                "Quit Tjommie",
            ]
        );
        assert_eq!(
            names(&bar[1]),
            ["Undo", "Redo", "-", "Cut", "Copy", "Paste", "Select All"]
        );
        assert_eq!(names(&bar[2]), ["Zoom In", "Zoom Out", "Actual Size"]);
        assert_eq!(
            names(&bar[3]),
            [
                "New Agent\u{2026}",
                "New Room\u{2026}",
                "-",
                "Approve",
                "Deny",
                "-",
                "Show Browser"
            ]
        );
        assert_eq!(
            names(&bar[4]),
            ["Minimize", "Zoom", "-", "Bring All to Front"]
        );
    }

    #[test]
    fn each_item_runs_its_action() {
        let bar = menus();
        assert!(runs(&bar[0], "About Tjommie", About));
        assert!(runs(&bar[0], "Check for Updates\u{2026}", CheckForUpdates));
        assert!(runs(&bar[0], "Settings\u{2026}", OpenSettings));
        assert!(runs(&bar[0], "Pair with a PC\u{2026}", PairWithPc));
        assert!(runs(&bar[0], "Quit Tjommie", QuitApp));
        assert!(runs(&bar[1], "Undo", edit::Undo));
        assert!(runs(&bar[1], "Paste", edit::Paste));
        assert!(runs(&bar[2], "Zoom In", ZoomIn));
        assert!(runs(&bar[3], "New Agent\u{2026}", NewAgent));
        assert!(runs(&bar[3], "New Room\u{2026}", NewRoom));
        assert!(runs(&bar[3], "Approve", Approve));
        assert!(runs(&bar[3], "Deny", Deny));
        assert!(runs(&bar[3], "Show Browser", ShowBrowser));
        assert!(runs(&bar[4], "Minimize", Minimize));
        assert!(runs(&bar[4], "Bring All to Front", BringAllToFront));
    }

    /// What the keys do in a window whose focus sits in an element with `context` (none: a plain one).
    fn press(
        cx: &mut gpui::TestAppContext,
        context: Option<&'static str>,
        chord: &str,
    ) -> (usize, usize, usize, usize) {
        let (denied, approved, settings, kept) = (
            Rc::new(Cell::new(0)),
            Rc::new(Cell::new(0)),
            Rc::new(Cell::new(0)),
            Rc::new(Cell::new(0)),
        );
        let (on_deny, on_approve, on_settings, on_kept) = (
            denied.clone(),
            approved.clone(),
            settings.clone(),
            kept.clone(),
        );
        let focus = cx.update(|cx| cx.focus_handle());
        let held = focus.clone();
        let cx = test_window(cx, move |_, _| {
            let (on_deny, on_approve, on_settings, on_kept) = (
                on_deny.clone(),
                on_approve.clone(),
                on_settings.clone(),
                on_kept.clone(),
            );
            let field = div().track_focus(&held).size_full();
            let field = match context {
                Some(context) => field.key_context(context),
                None => field,
            };
            div()
                .size_full()
                .on_action(move |_: &Deny, _, _| {
                    guarded("test deny", || on_deny.set(on_deny.get() + 1));
                })
                .on_action(move |_: &Approve, _, _| {
                    guarded("test approve", || on_approve.set(on_approve.get() + 1));
                })
                .on_action(move |_: &OpenSettings, _, _| {
                    guarded("test settings", || on_settings.set(on_settings.get() + 1));
                })
                .on_action(move |_: &KeepKey, _, _| {
                    guarded("test kept", || on_kept.set(on_kept.get() + 1));
                })
                .child(field)
                .into_any_element()
        });
        cx.update(|window, cx| {
            cx.bind_keys(bindings());
            focus.focus(window, cx);
        });
        cx.simulate_keystrokes(chord);
        (denied.get(), approved.get(), settings.get(), kept.get())
    }

    #[gpui::test]
    fn cmd_backspace_and_cmd_enter_answer_outside_a_text_field(cx: &mut gpui::TestAppContext) {
        assert_eq!(press(cx, None, "cmd-backspace"), (1, 0, 0, 0), "Deny");
        assert_eq!(press(cx, None, "cmd-enter"), (0, 1, 0, 0), "Approve");
    }

    /// Inside a text field ⌘⌫ deletes to the line's start and denies nothing; ⌘↩ approves nothing.
    #[gpui::test]
    fn cmd_backspace_inside_a_text_field_is_not_deny(cx: &mut gpui::TestAppContext) {
        assert_eq!(press(cx, Some("Input"), "cmd-backspace"), (0, 0, 0, 0));
        assert_eq!(press(cx, Some("Input"), "cmd-enter"), (0, 0, 0, 0));
    }

    /// Under an open dialog, sheet or menu, or in a Logins window, the keys answer nothing, and are held so the menu's
    /// copy of them isn't offered the key either.
    #[gpui::test]
    fn the_answer_keys_are_held_in_an_overlay(cx: &mut gpui::TestAppContext) {
        for overlay in ["Dialog", "Sheet", "PopoverContent", "Logins"] {
            assert_eq!(
                press(cx, Some(overlay), "cmd-enter"),
                (0, 0, 0, 1),
                "{overlay}"
            );
            assert_eq!(
                press(cx, Some(overlay), "cmd-backspace"),
                (0, 0, 0, 1),
                "{overlay}"
            );
        }
    }

    #[gpui::test]
    fn cmd_comma_opens_settings(cx: &mut gpui::TestAppContext) {
        assert_eq!(press(cx, None, "cmd-,"), (0, 0, 1, 0));
        assert_eq!(
            press(cx, Some("Input"), "cmd-,"),
            (0, 0, 1, 0),
            "from a field too"
        );
    }

    /// A window in front takes an action's handler into its own update; `later` still reaches it (Minimize and Zoom).
    #[gpui::test]
    fn later_reaches_the_window_in_front_after_the_handler(cx: &mut gpui::TestAppContext) {
        let ran = Rc::new(Cell::new(false));
        let seen = ran.clone();
        let cx = test_window(cx, |_, _| div().size_full().into_any_element());
        cx.update(|window, cx| {
            let handle = window.window_handle();
            cx.on_action(move |_: &Probe, cx: &mut App| {
                guarded("test probe", || {
                    let seen = seen.clone();
                    later(handle, "probe", cx, move |_, _| seen.set(true));
                });
            });
            window.dispatch_action(Probe.boxed_clone(), cx);
        });
        assert!(ran.get());
    }

    /// The main window with the menus installed, and what the dialogs' commands were.
    fn with_menus(
        cx: &mut gpui::TestAppContext,
    ) -> (&mut gpui::VisualTestContext, Rc<Cell<usize>>) {
        use crate::model::testing::FakeRpc;
        use crate::ui::testing::{app, bot, state};
        let (cx, _) = app(
            cx,
            Route::Agents,
            state(
                vec![bot("b1", "Forge", protocol::model::BotState::Idle)],
                vec![],
                vec![],
            ),
            FakeRpc::new(),
        );
        let pairs = Rc::new(Cell::new(0));
        let counted = pairs.clone();
        cx.update(|window, cx| {
            cx.default_global::<ShellData>().on_command = Some(Rc::new(
                move |command: Command, _: &mut Window, _: &mut App| {
                    if command == Command::ConnectAnother {
                        counted.set(counted.get() + 1);
                    }
                },
            ));
            init(window.window_handle(), cx);
        });
        (cx, pairs)
    }

    fn pick(cx: &mut gpui::VisualTestContext, action: impl Action) {
        cx.update(|window, cx| window.dispatch_action(action.boxed_clone(), cx));
        crate::ui::testing::draw(cx);
    }

    #[gpui::test]
    fn new_room_opens_its_form_with_the_main_window_in_front(cx: &mut gpui::TestAppContext) {
        let (cx, _) = with_menus(cx);
        pick(cx, NewRoom);
        assert!(crate::ui::testing::node("room_form.name").is_some());
    }

    #[gpui::test]
    fn pair_with_a_pc_asks_for_the_pairing_dialog_with_the_main_window_in_front(
        cx: &mut gpui::TestAppContext,
    ) {
        let (cx, pairs) = with_menus(cx);
        pick(cx, PairWithPc);
        assert_eq!(pairs.get(), 1);
    }

    #[gpui::test]
    fn new_agent_opens_the_new_agent_screen(cx: &mut gpui::TestAppContext) {
        let (cx, _) = with_menus(cx);
        pick(cx, NewAgent);
        assert_eq!(
            cx.update(|_, cx| crate::ui::shell::route::current(cx)),
            Route::NewBot
        );
    }

    /// Windows has no menus and no new bindings: nothing here is bound or installed there.
    #[test]
    fn the_keys_here_are_all_cmd_chords() {
        for binding in bindings() {
            assert!(
                binding
                    .keystrokes()
                    .iter()
                    .all(|keystroke| keystroke.inner().modifiers.platform),
                "{binding:?}"
            );
        }
    }
}
