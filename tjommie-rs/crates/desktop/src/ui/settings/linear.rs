//! Linear accounts in Settings, Accounts (Linear per project, task 5): add one with a personal API key (the daemon checks
//! it with Linear first), list them, remove one.

use client::RpcError;
use gpui::{
    AnyElement, App, AppContext as _, Entity, IntoElement as _, ParentElement as _, Role,
    SharedString, StatefulInteractiveElement as _, Styled as _, Window, div,
};
use gpui_kit::component::WindowExt as _;
use gpui_kit::component::input::InputState;
use protocol::ErrorCode;
use protocol::accounts::ApiKey;
use protocol::linear::{AddLinearAccount, LinearAccount};
use protocol::wire::{Id, method};

use crate::guard::guarded_async;
use crate::model::connection::RequestError;
use crate::model::labels::error_text;
use crate::semantic::SemanticExt as _;
use crate::ui::fields::{TextField, problem};
use crate::ui::primitives::button::{IconButton, IconVariant, Pill, PillVariant};
use crate::ui::primitives::dialog::{self, open_confirm, title};
use crate::ui::store;
use crate::ui::style::{TypeExt as _, hsla, palette, r, theme};

#[derive(Default)]
struct LinearList {
    requested: bool,
    /// `None` while the first list is read.
    accounts: Option<Vec<LinearAccount>>,
    /// The daemon is older than Linear.
    unsupported: bool,
    problem: Option<SharedString>,
}

/// Reads the Linear accounts again.
fn reload(list: &Entity<LinearList>, cx: &mut App) {
    let call = store::request::<method::LinearAccounts>(cx, protocol::wire::Empty {});
    let list = list.clone();
    cx.spawn(async move |cx| {
        guarded_async("read Linear accounts", async move {
            let read = call.await;
            cx.update(|cx| {
                list.update(cx, |list, cx| {
                    match read {
                        Ok(accounts) => {
                            list.accounts = Some(accounts);
                            list.problem = None;
                        }
                        Err(RequestError::Rpc(RpcError::Daemon {
                            code: ErrorCode::UnknownMethod,
                            ..
                        })) => list.unsupported = true,
                        Err(error) => list.problem = Some(error_text(&error).into()),
                    }
                    cx.notify();
                })
            });
        })
        .await;
    })
    .detach();
}

/// The Linear part of Settings, Accounts.
pub(super) fn group(window: &mut Window, cx: &mut App) -> AnyElement {
    let list = window.use_keyed_state("settings.linear.list", cx, |_, _| LinearList::default());
    if !list.read(cx).requested {
        list.update(cx, |list, _| list.requested = true);
        reload(&list, cx);
    }
    let theme = theme(cx);
    let colors = palette(cx);
    let state = list.read(cx);
    let line = |id: String, text: String| {
        div()
            .semantic(id, Role::Paragraph)
            .aria_label(SharedString::from(text.clone()))
            .type_style(&theme.typography.desktop.small)
            .text_color(hsla(colors.text.secondary))
            .child(text)
    };
    let add = {
        let list = list.clone();
        Pill::new("settings.linear.add", "Add")
            .small()
            .icon("plus")
            .disabled(state.unsupported)
            .on_press(move |window, cx| open_add(list.clone(), window, cx))
    };
    let rows: Vec<AnyElement> = state
        .accounts
        .iter()
        .flatten()
        .map(|account| {
            let said = format!("{} · {}", account.name, account.email);
            let remove = {
                let (list, id) = (list.clone(), account.id.clone());
                IconButton::new(
                    format!("settings.linear.{}.remove", account.id),
                    "trash-2",
                    "Remove",
                )
                .variant(IconVariant::Grey)
                .on_press(move |window, cx| {
                    let (list, id) = (list.clone(), id.clone());
                    open_confirm(
                        window,
                        cx,
                        "Remove this Linear account?",
                        "Projects using it stop watching their tickets.",
                        "Remove",
                        true,
                        move |_, cx| remove(list.clone(), id.clone(), cx),
                    );
                })
            };
            div()
                .flex()
                .items_center()
                .justify_between()
                .gap(r(theme.space.s8))
                .py(r(theme.space.s6))
                .child(
                    div()
                        .semantic(format!("settings.linear.{}", account.id), Role::Paragraph)
                        .aria_label(SharedString::from(said.clone()))
                        .min_w_0()
                        .truncate()
                        .type_style(&theme.typography.desktop.ui)
                        .text_color(hsla(colors.text.primary))
                        .child(said),
                )
                .child(remove)
                .into_any_element()
        })
        .collect();
    let body: AnyElement = if state.unsupported {
        line(
            "settings.linear.unsupported".into(),
            "Update Tjommie on that PC to use Linear.".into(),
        )
        .into_any_element()
    } else if matches!(&state.accounts, Some(accounts) if accounts.is_empty()) {
        line(
            "settings.linear.none".into(),
            "No Linear accounts yet.".into(),
        )
        .into_any_element()
    } else {
        div().flex().flex_col().children(rows).into_any_element()
    };
    div()
        .semantic("settings.linear", Role::Region)
        .mt(r(theme.space.s32))
        .flex()
        .flex_col()
        .gap(r(theme.space.s8))
        .child(
            div()
                .flex()
                .items_center()
                .justify_between()
                .child(super::heading("Linear", cx))
                .child(add),
        )
        .child(line(
            "settings.linear.note".into(),
            "Linear accounts let a project's agents read its tickets. Tjommie uses the key to read only and never gives it to agents."
                .into(),
        ))
        .child(super::card(cx).child(body))
        .children(state.problem.clone().map(|said| problem("settings.linear.problem", said, cx)))
        .into_any_element()
}

fn remove(list: Entity<LinearList>, id: String, cx: &mut App) {
    let call = store::request::<method::LinearRemoveAccount>(cx, Id { id });
    cx.spawn(async move |cx| {
        guarded_async("remove a Linear account", async move {
            let done = call.await;
            cx.update(|cx| {
                if let Err(error) = &done {
                    list.update(cx, |list, cx| {
                        list.problem = Some(error_text(error).into());
                        cx.notify();
                    });
                }
                reload(&list, cx);
            });
        })
        .await;
    })
    .detach();
}

struct Adding {
    key: Entity<InputState>,
    shown: bool,
    busy: bool,
    problem: Option<SharedString>,
}

/// Add a Linear account: the key, masked, sent once; the field is emptied as it goes.
fn open_add(list: Entity<LinearList>, window: &mut Window, cx: &mut App) {
    let key = cx.new(|cx| InputState::new(window, cx).masked(true));
    let form = cx.new(|_| Adding {
        key,
        shown: false,
        busy: false,
        problem: None,
    });
    let handle = window.window_handle();
    dialog::open_dialog(window, cx, move |surface, window, cx| {
        let theme = theme(cx);
        let colors = palette(cx);
        let state = form.read(cx);
        let typed = state.key.read(cx).value().trim().to_owned();
        let ready = !state.busy && ApiKey::new(&typed).is_ok();
        let show = {
            let form = form.clone();
            IconButton::new(
                "linear_form.show_key",
                if state.shown { "eye-off" } else { "eye" },
                if state.shown { "Hide key" } else { "Show key" },
            )
            .variant(IconVariant::Grey)
            .on_press(move |window, cx| {
                form.update(cx, |form, cx| {
                    form.shown = !form.shown;
                    let shown = form.shown;
                    form.key
                        .update(cx, |key, cx| key.set_masked(!shown, window, cx));
                    cx.notify();
                })
            })
        };
        let save = {
            let (form, list) = (form.clone(), list.clone());
            Pill::new("linear_form.save", "Add account")
                .variant(PillVariant::Primary)
                .disabled(!ready)
                .on_press(move |window, cx| save(form.clone(), list.clone(), handle, window, cx))
        };
        surface
            .w(window.rem_size() * 26.)
            .title(title("Add a Linear account", cx))
            .on_ok(|_, _, _| false)
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(r(theme.space.s8))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(r(theme.space.s6))
                            .child(div().flex_1().child(TextField::new("linear_form.key", "Personal API key", &state.key)))
                            .child(show),
                    )
                    .child(
                        div()
                            .semantic("linear_form.help", Role::Paragraph)
                            .type_style(&theme.typography.desktop.small)
                            .text_color(hsla(colors.text.secondary))
                            .child(
                                "Make a personal API key in Linear: Settings, Account, Security & access. Tjommie checks it with \
                                 Linear, keeps it in this computer's credential store and only reads with it.",
                            ),
                    ),
            )
            .problem(state.problem.clone().map(|why| problem("linear_form.problem", why, cx)))
            .footer(
                div()
                    .flex()
                    .justify_end()
                    .gap(r(theme.space.s8))
                    .child(Pill::new("linear_form.cancel", "Cancel").on_press(|window, cx| window.close_dialog(cx)))
                    .child(save),
            )
    });
}

fn save(
    form: Entity<Adding>,
    list: Entity<LinearList>,
    handle: gpui::AnyWindowHandle,
    window: &mut Window,
    cx: &mut App,
) {
    // The key leaves the field as it is sent.
    let field = form.read(cx).key.clone();
    let typed = field.read(cx).value().trim().to_owned();
    field.update(cx, |field, cx| field.set_value("", window, cx));
    let Ok(key) = ApiKey::new(&typed) else {
        return;
    };
    form.update(cx, |form, cx| {
        form.busy = true;
        form.problem = None;
        cx.notify();
    });
    let call = store::request::<method::LinearAddAccount>(cx, AddLinearAccount { key });
    cx.spawn(async move |cx| {
        guarded_async("add a Linear account", async move {
            let added = call.await;
            cx.update(|cx| match added {
                Ok(_) => {
                    reload(&list, cx);
                    let _ = handle.update(cx, |_, window, cx| window.close_dialog(cx));
                }
                Err(error) => form.update(cx, |form, cx| {
                    form.busy = false;
                    form.problem = Some(error_text(&error).into());
                    cx.notify();
                }),
            });
        })
        .await;
    })
    .detach();
}

#[cfg(test)]
mod tests {
    use gpui::TestAppContext;
    use protocol::linear::LinearAccount;
    use protocol::wire::{Empty, method};

    use crate::model::state::AppState;
    use crate::model::testing::FakeRpc;
    use crate::ui::shell::route::{Route, Section};
    use crate::ui::testing::{app, click, draw, node, state, text};

    fn sam() -> LinearAccount {
        LinearAccount {
            id: "u1".into(),
            name: "Sam Example".into(),
            email: "sam@example.com".into(),
        }
    }

    fn settings() -> AppState {
        AppState {
            accounts: Some(vec![]),
            ..state(vec![], vec![], vec![])
        }
    }

    fn rpc(listed: Vec<LinearAccount>) -> FakeRpc {
        FakeRpc::new()
            .on::<method::UsageQuery>(|_| {
                Err(client::RpcError::Daemon {
                    code: protocol::ErrorCode::Unavailable,
                    message: "No usage".into(),
                })
            })
            .on::<method::LinearAccounts>(move |_| Ok(listed.clone()))
    }

    fn calls_of(calls: &[(&'static str, serde_json::Value)], name: &str) -> Vec<serde_json::Value> {
        calls
            .iter()
            .filter(|(each, _)| *each == name)
            .map(|(_, params)| params.clone())
            .collect()
    }

    fn opened(
        cx: &mut TestAppContext,
        rpc: FakeRpc,
    ) -> (&mut gpui::VisualTestContext, std::sync::Arc<FakeRpc>) {
        let (cx, calls) = app(cx, Route::Settings(Section::Accounts), settings(), rpc);
        for _ in 0..4 {
            draw(cx);
        }
        (cx, calls)
    }

    #[gpui::test]
    fn lists_linear_accounts_and_says_none(cx: &mut TestAppContext) {
        let (_cx, _) = opened(cx, rpc(vec![sam()]));
        assert_eq!(text("settings.linear.u1"), "Sam Example · sam@example.com");
        assert!(text("settings.linear.note").contains("never gives it to agents"));
    }

    #[gpui::test]
    fn says_when_there_are_none(cx: &mut TestAppContext) {
        let (_cx, _) = opened(cx, rpc(vec![]));
        assert_eq!(text("settings.linear.none"), "No Linear accounts yet.");
    }

    #[gpui::test]
    fn adding_sends_the_key_once_and_clears_the_field(cx: &mut TestAppContext) {
        // Linear lists the account once it is added.
        let added = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        let (listing, adding) = (added.clone(), added);
        let fake = rpc(vec![])
            .on::<method::LinearAccounts>(move |_| {
                Ok(if listing.load(std::sync::atomic::Ordering::SeqCst) {
                    vec![sam()]
                } else {
                    vec![]
                })
            })
            .on::<method::LinearAddAccount>(move |_| {
                adding.store(true, std::sync::atomic::Ordering::SeqCst);
                Ok(sam())
            });
        let (cx, calls) = opened(cx, fake);
        click(cx, "settings.linear.add");
        click(cx, "linear_form.key");
        cx.simulate_input("lin_api_example_0123456789");
        click(cx, "linear_form.save");
        for _ in 0..4 {
            draw(cx);
        }
        assert_eq!(
            calls_of(&calls.calls(), "linear.addAccount"),
            [serde_json::json!({ "key": "lin_api_example_0123456789" })]
        );
        assert!(node("linear_form.save").is_none(), "closed");
        assert_eq!(text("settings.linear.u1"), "Sam Example · sam@example.com");
    }

    #[gpui::test]
    fn a_refused_key_says_why_and_keeps_the_dialog(cx: &mut TestAppContext) {
        let refuse = rpc(vec![]).on::<method::LinearAddAccount>(|_| {
            Err(client::RpcError::Daemon {
                code: protocol::ErrorCode::BadParams,
                message: "Linear refused this account's key. Add it again in Settings, Accounts."
                    .into(),
            })
        });
        let (cx, _) = opened(cx, refuse);
        click(cx, "settings.linear.add");
        click(cx, "linear_form.key");
        cx.simulate_input("lin_api_wrong");
        click(cx, "linear_form.save");
        for _ in 0..4 {
            draw(cx);
        }
        assert!(text("linear_form.problem").contains("Linear refused this account's key"));
        assert!(node("linear_form.save").is_some(), "still open");
    }

    #[gpui::test]
    fn removing_asks_first(cx: &mut TestAppContext) {
        let (cx, calls) = opened(
            cx,
            rpc(vec![sam()]).on::<method::LinearRemoveAccount>(|_| Ok(Empty {})),
        );
        click(cx, "settings.linear.u1.remove");
        assert_eq!(text("dialog.title"), "Remove this Linear account?");
        assert!(calls_of(&calls.calls(), "linear.removeAccount").is_empty());
        click(cx, "dialog.confirm");
        for _ in 0..4 {
            draw(cx);
        }
        assert_eq!(
            calls_of(&calls.calls(), "linear.removeAccount"),
            [serde_json::json!({ "id": "u1" })]
        );
    }
}
