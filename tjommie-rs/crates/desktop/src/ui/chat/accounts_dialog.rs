//! The chat bar's account pill opens this: the agent's provider's accounts, the one in use marked, those the project
//! leaves out shown but not choosable; choosing one moves the agent to it (a fresh session, so it catches up). Add
//! account opens Settings' Add subscription or Add API key.

use gpui::{
    App, AppContext as _, IntoElement as _, ParentElement as _, SharedString, Styled as _, Window,
    div,
};
use gpui_kit::component::WindowExt as _;
use protocol::accounts::AccountKind;
use protocol::model::{BotPatch, Provider};
use protocol::wire::{BotsUpdate, method};

use crate::guard::guarded_async;
use crate::model::labels::error_text;
use crate::ui::fields::problem;
use crate::ui::primitives::button::{Pill, PillVariant};
use crate::ui::primitives::dialog::{self, title};
use crate::ui::store;
use crate::ui::style::{r, theme};

/// The dialog while it is open: a refused move says why.
struct Choosing {
    problem: Option<SharedString>,
}

fn provider_word(provider: Provider) -> &'static str {
    match provider {
        Provider::Claude => "Claude",
        Provider::Codex => "Codex",
        Provider::Antigravity => "Antigravity",
        Provider::OpenCode => "OpenCode",
    }
}

/// Opens the accounts of `bot_id`'s provider.
pub fn open(bot_id: &str, window: &mut Window, cx: &mut App) {
    let Some(bot) = store::state(cx)
        .bots
        .iter()
        .find(|bot| bot.id == bot_id)
        .cloned()
    else {
        return;
    };
    let allowed = super::project_panel::project_of(bot_id, cx)
        .map(|(_, allowed)| allowed)
        .unwrap_or_default();
    let state = cx.new(|_| Choosing { problem: None });
    let handle = window.window_handle();
    dialog::open_dialog(window, cx, move |surface, window, cx| {
        let theme = theme(cx);
        let accounts: Vec<_> = store::state(cx)
            .accounts
            .clone()
            .unwrap_or_default()
            .into_iter()
            .filter(|account| account.provider == bot.provider)
            .collect();
        let in_use = bot.effective_account_id.clone().flatten();
        let rows = accounts.into_iter().map(|account| {
            let kind = match account.kind {
                AccountKind::Subscription => "Subscription",
                AccountKind::ApiKey => "API key",
            };
            let using = in_use.as_deref() == Some(account.id.as_str());
            let allowed_here = allowed.is_empty() || allowed.contains(&account.id);
            let mut parts = vec![account.label.clone(), kind.to_owned()];
            if using {
                parts.push("In use".to_owned());
            }
            if !allowed_here {
                parts.push("Not allowed in this project".to_owned());
            }
            let (bot_id, account_id, state) = (bot.id.clone(), account.id.clone(), state.clone());
            Pill::new(format!("accounts.row.{}", account.id), parts.join(" · "))
                .variant(if using {
                    PillVariant::Primary
                } else {
                    PillVariant::Grey
                })
                .disabled(!allowed_here || using)
                .on_press(move |_, cx| {
                    choose(
                        bot_id.clone(),
                        account_id.clone(),
                        state.clone(),
                        handle,
                        cx,
                    )
                })
                .into_any_element()
        });
        let provider = bot.provider;
        let add = |id: &'static str, label: &'static str, key: bool| {
            Pill::new(id, label).small().on_press(move |window, cx| {
                window.close_dialog(cx);
                crate::ui::settings::open_add_account(provider, key, window, cx);
            })
        };
        let failed = state.read(cx).problem.clone();
        surface
            .w(window.rem_size() * 26.)
            .title(title(
                format!("Accounts for {}", provider_word(provider)),
                cx,
            ))
            .on_ok(|_, _, _| false)
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(r(theme.space.s6))
                    .children(rows)
                    .child(
                        div()
                            .flex()
                            .flex_wrap()
                            .gap(r(theme.space.s8))
                            .pt(r(theme.space.s12))
                            .child(add(
                                "accounts.add.subscription",
                                "Add a subscription",
                                false,
                            ))
                            .child(add("accounts.add.key", "Add an API key", true)),
                    ),
            )
            .problem(failed.map(|why| problem("accounts.problem", why, cx)))
            .footer(div().flex().justify_end().child(
                Pill::new("dialog.cancel", "Cancel").on_press(|window, cx| window.close_dialog(cx)),
            ))
    });
}

/// Moves the agent to the account; it then catches up (a fresh session). A refusal stays in the dialog.
fn choose(
    bot_id: String,
    account_id: String,
    state: gpui::Entity<Choosing>,
    handle: gpui::AnyWindowHandle,
    cx: &mut App,
) {
    let call = store::request::<method::BotsUpdate>(
        cx,
        BotsUpdate {
            id: bot_id.clone(),
            patch: BotPatch {
                account_id: Some(Some(account_id)),
                ..BotPatch::default()
            },
        },
    );
    cx.spawn(async move |cx| {
        guarded_async("move the agent to another account", async move {
            let moved = call.await;
            cx.update(|cx| match moved {
                Ok(_) => {
                    super::catching_up::start(&bot_id, cx);
                    let _ = handle.update(cx, |_, window, cx| window.close_dialog(cx));
                }
                Err(error) => state.update(cx, |state, cx| {
                    state.problem = Some(error_text(&error).into());
                    cx.notify();
                }),
            });
        })
        .await;
    })
    .detach();
}
