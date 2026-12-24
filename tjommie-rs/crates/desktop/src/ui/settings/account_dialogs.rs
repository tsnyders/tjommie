//! The account dialogs (`accounts/account-dialogs.tsx`): add a subscription, add an API key, replace a key, the
//! spending cap, rename, and remove. Each keeps what's typed in its own state, so closing it by any route throws that
//! away. The API key lives only in its field until it's sent: `take_key` empties the field before the request goes, so
//! it's never shown again. A dialog's save closes only that dialog (`Accounts::epoch`, as `closeEpoch`). Last, a paired
//! Mac's own dialog: a second Claude subscription for its PC (`MacClaude`).

use client::{ClientMethod, RpcError};
use gpui::{
    AnyElement, AnyWindowHandle, App, AppContext as _, Entity, IntoElement, ParentElement as _,
    Role, StatefulInteractiveElement as _, Styled as _, WeakEntity, Window, div, px,
};
use gpui_kit::component::WindowExt as _;
use gpui_kit::component::input::InputState;
use protocol::ErrorCode;
use protocol::accounts::{
    AccountInfo, AccountInput, AccountKind, AccountPatch, AccountsCheck, AccountsUpdate, ApiKey,
    RemoteClaudeSignIn, RemoteClaudeSignInAttempt, RemoteClaudeSignInCompletion,
    RemoteClaudeSignInOutcome, RemoteClaudeSignInRequest, SignInCode, claude_sign_in_state,
};
use protocol::model::{Bot, Provider};
use protocol::wire::{Empty, Id, method};

use super::accounts::{Accounts, HOST_SIGN_IN, remote_mac, short_name};
use crate::guard::{guarded, guarded_async};
use crate::model::accounts::{
    bots_on, key_ready, money, parse_cap, remember_url, signs_in_here, take_key,
};
use crate::model::connection::RequestError;
use crate::model::labels::{AddedIn072, error_text, pc_update_error_text};
use crate::model::setup::provider_name;
use crate::semantic::SemanticExt as _;
use crate::ui::fields::{Link, TextField, label, problem};
use crate::ui::primitives::button::{IconButton, Pill, PillVariant};
use crate::ui::primitives::dialog::{open_dialog, opened, title};
use crate::ui::primitives::toggle::Toggle;
use crate::ui::projects::line;
use crate::ui::shell::route::{Navigate as _, Route};
use crate::ui::store;
use crate::ui::style::{TypeExt as _, hsla, palette, r, theme};

const CAP_HELP: &str = "Agents stop using the key once its total spend reaches this. It's an estimate from the prices \
                        Tjommie knows, not an invoice. Your provider bill may be higher.";

/// What each form keeps besides its fields (`Form`): busy while its request runs, and why it failed.
#[derive(Default)]
struct Form {
    busy: bool,
    problem: Option<String>,
}

/// The next dialog's epoch: a save closes its dialog only while no other has opened since.
fn open_epoch(accounts: &Entity<Accounts>, cx: &mut App) -> u64 {
    accounts.update(cx, |accounts, _| {
        accounts.epoch += 1;
        accounts.epoch
    })
}

/// Closes the dialog whose save finished, if it's still the latest one opened (`closeEpoch`).
fn close(accounts: &WeakEntity<Accounts>, epoch: u64, window: AnyWindowHandle, cx: &mut App) {
    if accounts
        .read_with(cx, |accounts, _| accounts.epoch == epoch)
        .unwrap_or(false)
    {
        let _ = window.update(cx, |_, window, cx| window.close_dialog(cx));
    }
}

/// The form is sending.
fn busy<T: 'static>(dialog: &Entity<T>, form: fn(&mut T) -> &mut Form, cx: &mut App) {
    dialog.update(cx, |dialog, cx| {
        let form = form(dialog);
        form.busy = true;
        form.problem = None;
        cx.notify();
    });
}

/// The form's request failed (or was refused before it went): it says why and keeps what was typed.
fn failed<T: 'static>(
    dialog: &WeakEntity<T>,
    form: fn(&mut T) -> &mut Form,
    said: String,
    cx: &mut App,
) {
    let _ = dialog.update(cx, |dialog, cx| {
        let form = form(dialog);
        form.busy = false;
        form.problem = Some(said);
        cx.notify();
    });
}

/// Sends the form's one request: done, the dialog closes (while it's still the latest), else it says why.
fn send<T: 'static, M: ClientMethod>(
    dialog: &Entity<T>,
    form: fn(&mut T) -> &mut Form,
    params: M::Params,
    accounts: &Entity<Accounts>,
    epoch: u64,
    window: AnyWindowHandle,
    cx: &mut App,
) {
    busy(dialog, form, cx);
    let call = store::request::<M>(cx, params);
    let (dialog, accounts) = (dialog.downgrade(), accounts.downgrade());
    cx.spawn(async move |cx| {
        guarded_async("save an account", async move {
            let done = call.await;
            cx.update(|cx| match done {
                Ok(_) => close(&accounts, epoch, window, cx),
                Err(error) => failed(&dialog, form, error_text(&error), cx),
            });
        })
        .await;
    })
    .detach();
}

/// Focuses the dialog's first field once it's drawn.
fn focus_soon(input: &Entity<InputState>, window: &mut Window, cx: &mut App) {
    let input = input.clone();
    window.defer(cx, move |window, cx| {
        guarded("focus the account form's first field", || {
            input.update(cx, |input, cx| input.focus(window, cx))
        });
    });
}

/// A labelled field, with a line of help under it (`Field`).
fn field(
    text: &'static str,
    input: impl IntoElement,
    help: Option<AnyElement>,
    cx: &App,
) -> AnyElement {
    let theme = theme(cx);
    div()
        .mt(r(theme.space.s16))
        .flex()
        .flex_col()
        .child(label(text, cx))
        .child(input)
        .children(help.map(|help| div().mt(r(theme.space.s6)).child(help)))
        .into_any_element()
}

fn name_field(name: &Entity<InputState>, cx: &App) -> AnyElement {
    field(
        "Name",
        TextField::new("account_form.name", "Name", name),
        None,
        cx,
    )
}

/// The key (`KeyField`): masked, with Show key, and the line saying where it's kept.
fn key_field(
    provider: Provider,
    key: &Entity<InputState>,
    shown: bool,
    on_show: impl Fn(&mut Window, &mut App) + 'static,
    cx: &App,
) -> AnyElement {
    let (icon, toggle) = if shown {
        ("eye-off", "Hide key")
    } else {
        ("eye", "Show key")
    };
    let on_host = if remote_mac(cx) {
        " on the host PC"
    } else {
        ""
    };
    let (wanted, process) = match provider {
        Provider::Opencode => (
            "An Anthropic key (sk-ant-…) or an OpenCode key. ",
            "OpenCode",
        ),
        Provider::Antigravity => ("A Gemini API key. ", "Antigravity"),
        // OpenRouter runs through OpenCode.
        Provider::Openrouter => (
            "An OpenRouter key (sk-or-…), from openrouter.ai/keys. ",
            "OpenCode",
        ),
        _ => ("", provider_name(provider)),
    };
    let store = if crate::ui::this_mac::this_mac(cx) {
        "Stored on this Mac".to_owned()
    } else {
        format!("Stored in Windows Credential Manager{on_host}")
    };
    let help = format!("{wanted}{store} and given only to the {process} process.");
    let input =
        div()
            .relative()
            .child(TextField::new("account_form.key", "API key", key))
            .child(
                div().absolute().top(px(2.)).right(px(2.)).child(
                    IconButton::new("account_form.show_key", icon, toggle).on_press(on_show),
                ),
            );
    field(
        "API key",
        input,
        Some(line("account_form.key_help", Role::Paragraph, help, cx)),
        cx,
    )
}

/// The cap in dollars (`CapField`), with what it means, or a warning when it's below what's already spent.
fn cap_field(cap: &Entity<InputState>, below: Option<String>, cx: &App) -> AnyElement {
    let theme = theme(cx);
    let input = div()
        .flex()
        .items_center()
        .gap(r(theme.space.s8))
        .child(
            div()
                .type_style(&theme.typography.desktop.ui)
                .text_color(hsla(palette(cx).text.secondary))
                .child("$"),
        )
        .child(div().flex_1().child(TextField::new(
            "account_form.cap",
            "Spending cap in dollars",
            cap,
        )));
    let help = below.unwrap_or_else(|| CAP_HELP.to_owned());
    field(
        "Spending cap",
        input,
        Some(line("account_form.cap_help", Role::Paragraph, help, cx)),
        cx,
    )
}

/// Cancel and the form's own button, off until the form can go (`Form`'s buttons): the dialog's footer.
fn buttons(
    submit: &'static str,
    danger: bool,
    ready: bool,
    on_submit: impl Fn(&mut Window, &mut App) + 'static,
    cx: &App,
) -> AnyElement {
    let theme = theme(cx);
    let pill = Pill::new("account_form.save", submit)
        .variant(if danger {
            PillVariant::Danger
        } else {
            PillVariant::Primary
        })
        .disabled(!ready)
        .on_press(on_submit)
        .into_any_element();
    div()
        .flex()
        .justify_end()
        .gap(r(theme.space.s8))
        .child(
            Pill::new("account_form.cancel", "Cancel")
                .on_press(|window, cx| window.close_dialog(cx)),
        )
        .child(pill)
        .into_any_element()
}

/// Show key and Hide key: the field unmasks, or masks again.
fn toggle_shown<T: 'static>(
    dialog: &Entity<T>,
    parts: fn(&mut T) -> (&mut bool, Entity<InputState>),
    window: &mut Window,
    cx: &mut App,
) {
    dialog.update(cx, |dialog, cx| {
        let (shown, key) = parts(dialog);
        *shown = !*shown;
        let masked = !*shown;
        key.update(cx, |key, cx| key.set_masked(masked, window, cx));
        cx.notify();
    });
}

/// Add subscription (`AddSubscriptionDialog`): a name, then the provider's own sign-in page.
struct NewSubscription {
    name: Entity<InputState>,
    form: Form,
}

pub(super) fn open_add_subscription(
    provider: Provider,
    accounts: Entity<Accounts>,
    window: &mut Window,
    cx: &mut App,
) {
    let placeholder = format!("{} (Personal)", short_name(provider));
    let name = cx.new(|cx| InputState::new(window, cx).placeholder(placeholder));
    let dialog = cx.new(|_| NewSubscription {
        name: name.clone(),
        form: Form::default(),
    });
    let epoch = open_epoch(&accounts, cx);
    let handle = window.window_handle();
    open_dialog(window, cx, move |surface, window, cx| {
        let state = dialog.read(cx);
        let ready = !state.name.read(cx).value().trim().is_empty() && !state.form.busy;
        let here = signs_in_here(provider);
        let name = provider_name(provider);
        let opens = if !here {
            format!("Uses the sign-in you made in {name} itself.")
        } else if remote_mac(cx) {
            format!("{HOST_SIGN_IN}.")
        } else {
            "Signing in opens the provider's own page in your browser.".to_owned()
        };
        let note = format!("{opens} Tjommie never sees your password.");
        let (heading, confirm) = if here {
            (format!("Add {name} subscription"), "Add and sign in")
        } else {
            (format!("Use {name}'s own sign-in"), "Add")
        };
        let save = {
            let (dialog, accounts) = (dialog.clone(), accounts.clone());
            move |_: &mut Window, cx: &mut App| {
                add_subscription(&dialog, &accounts, provider, epoch, handle, cx)
            }
        };
        surface
            .w(window.rem_size() * 26.25)
            .title(title(heading, cx))
            // unguarded: returns a constant, nothing in it can panic
            .on_ok(|_, _, _| false)
            .child(
                div()
                    .flex()
                    .flex_col()
                    .child(name_field(&state.name, cx))
                    .child(div().mt(r(theme(cx).space.s12)).child(line(
                        "account_form.note",
                        Role::Paragraph,
                        note,
                        cx,
                    ))),
            )
            .problem(
                state
                    .form
                    .problem
                    .clone()
                    .map(|said| problem("account_form.problem", said, cx)),
            )
            .footer(buttons(confirm, false, ready, save, cx))
    });
    focus_soon(&name, window, cx);
}

/// Creates the subscription, then starts its sign-in (`AccountsSection`'s onSubmit). The account exists once it's
/// created: if its sign-in can't start, the section says so and the card offers Try again; creating it again would only
/// collide. An own sign-in has no sign-in to start: it is checked instead.
fn add_subscription(
    dialog: &Entity<NewSubscription>,
    accounts: &Entity<Accounts>,
    provider: Provider,
    epoch: u64,
    window: AnyWindowHandle,
    cx: &mut App,
) {
    let label = dialog.read(cx).name.read(cx).value().trim().to_owned();
    let form: fn(&mut NewSubscription) -> &mut Form = |dialog| &mut dialog.form;
    busy(dialog, form, cx);
    let create = store::request::<method::AccountsCreate>(
        cx,
        AccountInput::Subscription { provider, label },
    );
    let (dialog, accounts) = (dialog.downgrade(), accounts.downgrade());
    cx.spawn(async move |cx| {
        guarded_async("add a subscription", async move {
            let created = match create.await {
                Ok(created) => created,
                Err(error) => {
                    cx.update(|cx| failed(&dialog, form, error_text(&error), cx));
                    return;
                }
            };
            if !signs_in_here(provider) {
                let check = cx.update(|cx| {
                    let id = Some(created.id.clone());
                    store::request::<method::AccountsCheck>(cx, AccountsCheck { id })
                });
                let checked = check.await;
                cx.update(|cx| {
                    if let Err(error) = checked {
                        let _ = accounts.update(cx, |accounts, cx| {
                            accounts.problem = Some(error_text(&error));
                            cx.notify();
                        });
                    }
                    close(&accounts, epoch, window, cx);
                });
                return;
            }
            let start = cx.update(|cx| {
                store::request::<method::AccountsSignIn>(
                    cx,
                    Id {
                        id: created.id.clone(),
                    },
                )
            });
            let started = start.await;
            cx.update(|cx| {
                let _ = accounts.update(cx, |accounts, cx| {
                    match started {
                        Ok(started) => {
                            accounts.urls =
                                remember_url(&accounts.urls, &created.id, started.url.as_deref())
                        }
                        Err(error) => accounts.problem = Some(error_text(&error)),
                    }
                    cx.notify();
                });
                close(&accounts, epoch, window, cx);
            });
        })
        .await;
    })
    .detach();
}

/// Add API key (`AddKeyDialog`): a name, the key, its cap, and whether it's the provider's fallback.
struct NewKey {
    name: Entity<InputState>,
    key: Entity<InputState>,
    shown: bool,
    cap: Entity<InputState>,
    fallback: bool,
    form: Form,
}

pub(super) fn open_add_key(
    provider: Provider,
    accounts: Entity<Accounts>,
    window: &mut Window,
    cx: &mut App,
) {
    let placeholder = format!("{} (API key)", short_name(provider));
    let name = cx.new(|cx| InputState::new(window, cx).placeholder(placeholder));
    let key = cx.new(|cx| InputState::new(window, cx).masked(true));
    let cap = cx.new(|cx| InputState::new(window, cx));
    let dialog = cx.new(|_| NewKey {
        name: name.clone(),
        key,
        shown: false,
        cap,
        fallback: false,
        form: Form::default(),
    });
    let epoch = open_epoch(&accounts, cx);
    let handle = window.window_handle();
    open_dialog(window, cx, move |surface, window, cx| {
        let state = dialog.read(cx);
        let ready = !state.name.read(cx).value().trim().is_empty()
            && key_ready(&state.key.read(cx).value())
            && parse_cap(&state.cap.read(cx).value()).is_some()
            && !state.form.busy;
        let short = short_name(provider);
        let show = {
            let dialog = dialog.clone();
            move |window: &mut Window, cx: &mut App| {
                toggle_shown(
                    &dialog,
                    |dialog: &mut NewKey| (&mut dialog.shown, dialog.key.clone()),
                    window,
                    cx,
                );
            }
        };
        let flip = {
            let dialog = dialog.clone();
            move |on: bool, _: &mut Window, cx: &mut App| {
                dialog.update(cx, |dialog, cx| {
                    dialog.fallback = on;
                    cx.notify();
                });
            }
        };
        let save = {
            let (dialog, accounts) = (dialog.clone(), accounts.clone());
            move |window: &mut Window, cx: &mut App| {
                add_key(&dialog, &accounts, provider, epoch, handle, window, cx)
            }
        };
        let theme = theme(cx);
        let fallback = div()
            .mt(r(theme.space.s16))
            .flex()
            .items_start()
            .justify_between()
            .gap(r(theme.space.s16))
            .child(
                div()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .child(
                        div()
                            .type_style(&theme.typography.desktop.body)
                            .text_color(hsla(palette(cx).text.primary))
                            .child(format!("Fallback for {short}")),
                    )
                    .child(line(
                        "account_form.fallback_note",
                        Role::Paragraph,
                        format!("When a {short} subscription account hits its limit, agents carry on with this key until it resets."),
                        cx,
                    )),
            )
            .child(Toggle::new("account_form.fallback", format!("Fallback for {short}"), state.fallback).on_toggle(flip));
        surface
            .w(window.rem_size() * 26.25)
            .title(title(
                format!("Add {} API key", provider_name(provider)),
                cx,
            ))
            // unguarded: returns a constant, nothing in it can panic
            .on_ok(|_, _, _| false)
            .child(
                div()
                    .flex()
                    .flex_col()
                    .child(name_field(&state.name, cx))
                    .child(key_field(provider, &state.key, state.shown, show, cx))
                    .child(cap_field(&state.cap, None, cx))
                    .children((provider != Provider::Openrouter).then_some(fallback)),
            )
            .problem(
                state
                    .form
                    .problem
                    .clone()
                    .map(|said| problem("account_form.problem", said, cx)),
            )
            .footer(buttons("Add key", false, ready, save, cx))
    });
    focus_soon(&name, window, cx);
}

/// Takes the key out of its field (emptied before anything is sent) as the wire's `ApiKey`, or says why it can't go.
fn take<T: 'static>(
    dialog: &Entity<T>,
    form: fn(&mut T) -> &mut Form,
    key: &Entity<InputState>,
    window: &mut Window,
    cx: &mut App,
) -> Option<ApiKey> {
    let typed = key.read(cx).value().to_string();
    let secret = take_key(&typed, || {
        key.update(cx, |key, cx| key.set_value("", window, cx))
    });
    match ApiKey::new(&secret) {
        Ok(key) => Some(key),
        Err(invalid) => {
            failed(&dialog.downgrade(), form, invalid.0, cx);
            None
        }
    }
}

fn add_key(
    dialog: &Entity<NewKey>,
    accounts: &Entity<Accounts>,
    provider: Provider,
    epoch: u64,
    handle: AnyWindowHandle,
    window: &mut Window,
    cx: &mut App,
) {
    let (label, cap, fallback, key) = {
        let state = dialog.read(cx);
        let label = state.name.read(cx).value().trim().to_owned();
        (
            label,
            parse_cap(&state.cap.read(cx).value()),
            state.fallback,
            state.key.clone(),
        )
    };
    let Some(cap) = cap else {
        return;
    };
    let form: fn(&mut NewKey) -> &mut Form = |dialog| &mut dialog.form;
    let Some(api_key) = take(dialog, form, &key, window, cx) else {
        return;
    };
    let input = AccountInput::ApiKey {
        provider,
        label,
        api_key,
        spending_cap_usd: cap,
        is_fallback: Some(fallback),
    };
    send::<NewKey, method::AccountsCreate>(dialog, form, input, accounts, epoch, handle, cx);
}

/// Replace key (`ReplaceKeyDialog`): the key goes alone, never with any other change to the account.
struct ReplaceKey {
    key: Entity<InputState>,
    shown: bool,
    form: Form,
}

pub(super) fn open_replace_key(
    account: &AccountInfo,
    accounts: Entity<Accounts>,
    window: &mut Window,
    cx: &mut App,
) {
    let key = cx.new(|cx| InputState::new(window, cx).masked(true));
    let dialog = cx.new(|_| ReplaceKey {
        key: key.clone(),
        shown: false,
        form: Form::default(),
    });
    let epoch = open_epoch(&accounts, cx);
    let handle = window.window_handle();
    let (id, provider) = (account.id.clone(), account.provider);
    open_dialog(window, cx, move |surface, window, cx| {
        let state = dialog.read(cx);
        let ready = key_ready(&state.key.read(cx).value()) && !state.form.busy;
        let show = {
            let dialog = dialog.clone();
            move |window: &mut Window, cx: &mut App| {
                toggle_shown(
                    &dialog,
                    |dialog: &mut ReplaceKey| (&mut dialog.shown, dialog.key.clone()),
                    window,
                    cx,
                );
            }
        };
        let save = {
            let (dialog, accounts, id) = (dialog.clone(), accounts.clone(), id.clone());
            move |window: &mut Window, cx: &mut App| {
                let form: fn(&mut ReplaceKey) -> &mut Form = |dialog| &mut dialog.form;
                let key = dialog.read(cx).key.clone();
                if let Some(api_key) = take(&dialog, form, &key, window, cx) {
                    let patch = AccountPatch {
                        api_key: Some(api_key),
                        ..AccountPatch::default()
                    };
                    let params = AccountsUpdate {
                        id: id.clone(),
                        patch,
                    };
                    send::<ReplaceKey, method::AccountsUpdate>(
                        &dialog, form, params, &accounts, epoch, handle, cx,
                    );
                }
            }
        };
        surface
            .w(window.rem_size() * 26.25)
            .title(title("Replace key", cx))
            // unguarded: returns a constant, nothing in it can panic
            .on_ok(|_, _, _| false)
            .child(div().flex().flex_col().child(key_field(
                provider,
                &state.key,
                state.shown,
                show,
                cx,
            )))
            .problem(
                state
                    .form
                    .problem
                    .clone()
                    .map(|said| problem("account_form.problem", said, cx)),
            )
            .footer(buttons("Save key", false, ready, save, cx))
    });
    focus_soon(&key, window, cx);
}

/// Spending cap (`CapDialog`): starts at the cap, and warns when a new one is below what's already spent.
struct Cap {
    cap: Entity<InputState>,
    form: Form,
}

pub(super) fn open_cap(
    account: &AccountInfo,
    accounts: Entity<Accounts>,
    window: &mut Window,
    cx: &mut App,
) {
    let start = account
        .spending_cap_usd
        .map(|cap| cap.to_string())
        .unwrap_or_default();
    let cap = cx.new(|cx| InputState::new(window, cx).default_value(start));
    let dialog = cx.new(|_| Cap {
        cap: cap.clone(),
        form: Form::default(),
    });
    let epoch = open_epoch(&accounts, cx);
    let handle = window.window_handle();
    let (id, spent) = (account.id.clone(), account.spending.known_usd);
    open_dialog(window, cx, move |surface, window, cx| {
        let state = dialog.read(cx);
        let amount = parse_cap(&state.cap.read(cx).value());
        let below = amount.filter(|amount| *amount < spent).map(|_| {
            format!(
                "This is below the {} already spent, so agents stop using the key right away.",
                money(spent)
            )
        });
        let ready = amount.is_some() && !state.form.busy;
        let save = {
            let (dialog, accounts, id) = (dialog.clone(), accounts.clone(), id.clone());
            move |_: &mut Window, cx: &mut App| {
                let Some(amount) = parse_cap(&dialog.read(cx).cap.read(cx).value()) else {
                    return;
                };
                let patch = AccountPatch {
                    spending_cap_usd: Some(amount),
                    ..AccountPatch::default()
                };
                let params = AccountsUpdate {
                    id: id.clone(),
                    patch,
                };
                send::<Cap, method::AccountsUpdate>(
                    &dialog,
                    |dialog| &mut dialog.form,
                    params,
                    &accounts,
                    epoch,
                    handle,
                    cx,
                );
            }
        };
        surface
            .w(window.rem_size() * 20.0)
            .title(title("Spending cap", cx))
            // unguarded: returns a constant, nothing in it can panic
            .on_ok(|_, _, _| false)
            .child(
                div()
                    .flex()
                    .flex_col()
                    .child(cap_field(&state.cap, below, cx)),
            )
            .problem(
                state
                    .form
                    .problem
                    .clone()
                    .map(|said| problem("account_form.problem", said, cx)),
            )
            .footer(buttons("Save", false, ready, save, cx))
    });
    focus_soon(&cap, window, cx);
}

/// Rename (`RenameDialog`): starts with the name; Save is off until it changes.
struct Rename {
    name: Entity<InputState>,
    form: Form,
}

pub(super) fn open_rename(
    account: &AccountInfo,
    accounts: Entity<Accounts>,
    window: &mut Window,
    cx: &mut App,
) {
    let start = account.label.clone();
    let name = cx.new(|cx| {
        InputState::new(window, cx)
            .placeholder("Account name")
            .default_value(start)
    });
    let dialog = cx.new(|_| Rename {
        name: name.clone(),
        form: Form::default(),
    });
    let epoch = open_epoch(&accounts, cx);
    let handle = window.window_handle();
    let (id, was) = (account.id.clone(), account.label.clone());
    open_dialog(window, cx, move |surface, window, cx| {
        let state = dialog.read(cx);
        let typed = state.name.read(cx).value().trim().to_owned();
        let ready = !typed.is_empty() && typed != was && !state.form.busy;
        let save = {
            let (dialog, accounts, id) = (dialog.clone(), accounts.clone(), id.clone());
            move |_: &mut Window, cx: &mut App| {
                let label = dialog.read(cx).name.read(cx).value().trim().to_owned();
                let params = AccountsUpdate {
                    id: id.clone(),
                    patch: AccountPatch {
                        label: Some(label),
                        ..AccountPatch::default()
                    },
                };
                send::<Rename, method::AccountsUpdate>(
                    &dialog,
                    |dialog| &mut dialog.form,
                    params,
                    &accounts,
                    epoch,
                    handle,
                    cx,
                );
            }
        };
        surface
            .w(window.rem_size() * 20.0)
            .title(title("Rename account", cx))
            // unguarded: returns a constant, nothing in it can panic
            .on_ok(|_, _, _| false)
            .child(div().flex().flex_col().child(name_field(&state.name, cx)))
            .problem(
                state
                    .form
                    .problem
                    .clone()
                    .map(|said| problem("account_form.problem", said, cx)),
            )
            .footer(buttons("Save", false, ready, save, cx))
    });
    focus_soon(&name, window, cx);
}

/// Remove (`RemoveDialog`). An account with agents on it can't be removed: the dialog says which agents to move first.
/// Otherwise it says what is and isn't removed; a sign-in the provider's own tool keeps in its folder isn't claimed to
/// be deleted.
struct Remove {
    form: Form,
}

pub(super) fn open_remove(
    account: &AccountInfo,
    bots: &[Bot],
    accounts: Entity<Accounts>,
    window: &mut Window,
    cx: &mut App,
) {
    let using: Vec<(String, String)> = bots_on(&account.id, bots)
        .into_iter()
        .map(|bot| (bot.id.clone(), bot.name.clone()))
        .collect();
    let name = account.label.clone();
    if !using.is_empty() {
        // Its own epoch: a save still on its way from an earlier dialog mustn't close this one (M5 review Minor 3).
        let _ = open_epoch(&accounts, cx);
        open_dialog(window, cx, move |surface, window, cx| {
            let theme = theme(cx);
            let links = using.iter().map(|(id, name)| {
                let route = Route::BotSettings(id.clone());
                Link::new(format!("account_remove.bot.{id}"), name.clone()).on_press(
                    move |window, cx| {
                        window.close_dialog(cx);
                        cx.navigate(route.clone());
                    },
                )
            });
            surface
                .w(window.rem_size() * 20.0)
                .title(title(format!("Can't remove {name}"), cx))
                // unguarded: returns a constant, nothing in it can panic
                .on_ok(|_, _, _| false)
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .gap(r(theme.space.s8))
                        .child(line(
                            "account_remove.note",
                            Role::Paragraph,
                            "Move these agents to another account first:",
                            cx,
                        ))
                        .child(
                            div()
                                .semantic("account_remove.bots", Role::List)
                                .aria_label("Agents on this account")
                                .flex()
                                .flex_col()
                                .items_start()
                                .gap(r(theme.space.s6))
                                .children(links),
                        ),
                )
                .footer(
                    div().flex().justify_end().child(
                        Pill::new("account_remove.ok", "OK")
                            .variant(PillVariant::Primary)
                            .on_press(|window, cx| window.close_dialog(cx)),
                    ),
                )
        });
        return;
    }
    let dialog = cx.new(|_| Remove {
        form: Form::default(),
    });
    let epoch = open_epoch(&accounts, cx);
    let handle = window.window_handle();
    let what = match account.kind {
        AccountKind::ApiKey if remote_mac(cx) => {
            "The key is removed from Windows Credential Manager on the host PC."
        }
        AccountKind::ApiKey if crate::ui::this_mac::this_mac(cx) => {
            "The key is removed from this Mac."
        }
        AccountKind::ApiKey => "The key is removed from Windows Credential Manager.",
        AccountKind::Subscription => "Disconnects this account from Tjommie.",
    };
    let id = account.id.clone();
    open_dialog(window, cx, move |surface, window, cx| {
        let state = dialog.read(cx);
        let save = {
            let (dialog, accounts, id) = (dialog.clone(), accounts.clone(), id.clone());
            move |_: &mut Window, cx: &mut App| {
                send::<Remove, method::AccountsRemove>(
                    &dialog,
                    |dialog| &mut dialog.form,
                    Id { id: id.clone() },
                    &accounts,
                    epoch,
                    handle,
                    cx,
                );
            }
        };
        surface
            .w(window.rem_size() * 20.0)
            .title(title(format!("Remove {name}?"), cx))
            // unguarded: returns a constant, nothing in it can panic
            .on_ok(|_, _, _| false)
            .child(div().flex().flex_col().child(line(
                "account_form.note",
                Role::Paragraph,
                format!("{what} Usage history stays."),
                cx,
            )))
            .problem(
                state
                    .form
                    .problem
                    .clone()
                    .map(|said| problem("account_form.problem", said, cx)),
            )
            .footer(buttons("Remove", true, !state.form.busy, save, cx))
    });
}

/// "Use this Mac's Claude account" (plan 0.7.A2): a paired Mac adds a second Claude subscription on its PC. The PC runs
/// Claude Code's sign-in; this Mac's browser approves it, and the code that page shows goes back to the PC. Closing the
/// dialog by any route ends an attempt that is still open, and a late answer to a closed dialog does nothing but that.
///
/// No `Debug`: the dialog holds the field the code is pasted into.
struct MacClaude {
    name: Entity<InputState>,
    code: Entity<InputState>,
    step: Step,
    /// The sign-in the PC holds open for this dialog.
    attempt: Option<Attempt>,
    /// The code is with the PC.
    completing: bool,
    /// Cancel was pressed, and the PC hasn't answered.
    cancelling: bool,
    problem: Option<String>,
    /// The dialog was dismissed: whatever still answers it is not shown.
    gone: bool,
    /// The number of this dialog among those opened (`dialog::opened`): only while it's the latest may it close itself.
    number: u64,
}

enum Step {
    /// The name, before anything is asked of the PC.
    Name,
    /// The PC has been asked for a sign-in page.
    Starting,
    /// The browser has the page, and the PC waits for its code.
    Code,
    /// The attempt ended without an account.
    Over,
    Duplicate {
        existing: String,
        revoke: bool,
    },
    Added,
}

struct Attempt {
    id: String,
    /// The sign-in page, kept only once [`claude_sign_in_state`] has passed it.
    page: String,
}

const MAC_ACCOUNT_NAME: &str = "Mac Claude";
const UPDATE_PC_FOR_MAC_ACCOUNT: &str =
    "Update Tjommie on your PC to add this Mac's Claude account.";
const BAD_NAME: &str = "Choose an account name of 1 to 60 characters";
const CODE_TOO_LONG: &str = "That's too long to be a sign-in code. Copy just the code from the browser page, then paste \
                             it again.";
const CODE_REPEATED: &str = "Your PC couldn't use that code. Start the sign-in again.";
const REFUSED_PAGE: &str = "Your PC sent a sign-in address Tjommie doesn't trust, so nothing was opened and the sign-in \
                            was cancelled. Update Claude Code on your PC, or sign in on the PC instead.";
const NO_BROWSER: &str = "Tjommie couldn't open your browser. Try Open the page again.";
const CONNECTION_LOST: &str = "The connection to your PC was lost, so this sign-in stopped. If the account isn't listed \
                               once you're connected again, start again.";
/// The PC's `bad_state` refusals that leave the attempt open, so the code can be pasted again (its other `bad_state`
/// answers to a code end it). A sentence not listed here is taken as the end, and the attempt cancelled.
const STILL_OPEN: [&str; 3] = [
    "That doesn't look like the whole sign-in code. Copy all of it from the browser page, then paste it again.",
    "That code is from a different sign-in. Use the code from the page Tjommie just opened, then paste it again.",
    BAD_NAME,
];

/// Opens the checked sign-in page in this Mac's default browser.
fn open_page(url: &str, cx: &App) -> Result<(), String> {
    #[cfg(test)]
    {
        // A view test never starts a browser: without its recorder, nothing opens.
        cx.try_global::<TestBrowser>().map_or_else(
            || Err("no browser in tests".to_owned()),
            |browser| (browser.0)(url),
        )
    }
    #[cfg(not(test))]
    {
        let _ = cx;
        desktop_host::links::open_external(url)
    }
}

/// A call's refusal as the dialog says it.
fn refusal_text(error: &RequestError) -> String {
    match error {
        RequestError::Rpc(RpcError::Closed(_)) => CONNECTION_LOST.to_owned(),
        RequestError::Rpc(error) => {
            pc_update_error_text(error, AddedIn072::Method, UPDATE_PC_FOR_MAC_ACCOUNT)
        }
        RequestError::NotConnected => error_text(error),
    }
}

/// Ends an attempt nobody waits on. One already over answers `expired`. Only the error's code is logged.
fn abandon(attempt_id: String, cx: &mut App) {
    let call = store::request::<method::AccountsCancelRemoteClaudeSignIn>(
        cx,
        RemoteClaudeSignInAttempt { attempt_id },
    );
    cx.spawn(async move |_| {
        guarded_async("cancel an abandoned Claude sign-in", async move {
            if let Err(RequestError::Rpc(RpcError::Daemon { code, .. })) = call.await
                && code != ErrorCode::Expired
            {
                log::warn!("Accounts: an abandoned Claude sign-in wasn't cancelled ({code:?})");
            }
        })
        .await;
    })
    .detach();
}

/// The dialog is going: it ends its attempt, and shows nothing that arrives from now on.
fn dismiss(dialog: &Entity<MacClaude>, cx: &mut App) {
    let attempt = dialog.update(cx, |dialog, _| {
        dialog.gone = true;
        dialog.attempt.take()
    });
    if let Some(attempt) = attempt {
        abandon(attempt.id, cx);
    }
}

/// The dialog while something may still answer it: not dismissed, and not torn down.
fn live(dialog: &WeakEntity<MacClaude>, cx: &App) -> Option<Entity<MacClaude>> {
    dialog.upgrade().filter(|dialog| !dialog.read(cx).gone)
}

/// Closes the dialog from an answer. If another dialog has opened over it, it stays, showing where it ended up.
fn shut(dialog: &Entity<MacClaude>, window: AnyWindowHandle, cx: &mut App) {
    if dialog.read(cx).number == opened(cx) {
        dialog.update(cx, |dialog, _| dialog.gone = true);
        let _ = window.update(cx, |_, window, cx| window.close_dialog(cx));
    } else {
        dialog.update(cx, |_, cx| cx.notify());
    }
}

/// The account's name as it'll be sent: trimmed, and 1 to 60 UTF-16 units, as the PC counts it.
fn account_name(dialog: &MacClaude, cx: &App) -> Option<String> {
    let name = dialog.name.read(cx).value().trim().to_owned();
    (1..=60)
        .contains(&name.encode_utf16().count())
        .then_some(name)
}

pub(super) fn open_mac_claude(accounts: Entity<Accounts>, window: &mut Window, cx: &mut App) {
    let name = cx.new(|cx| InputState::new(window, cx).default_value(MAC_ACCOUNT_NAME));
    let code = cx.new(|cx| InputState::new(window, cx).masked(true));
    let dialog = cx.new(|_| MacClaude {
        name: name.clone(),
        code,
        step: Step::Name,
        attempt: None,
        completing: false,
        cancelling: false,
        problem: None,
        gone: false,
        number: 0,
    });
    // However the dialog is torn down, its attempt ends with it.
    cx.observe_release(&dialog, |dialog, cx| {
        guarded("end a closed dialog's Claude sign-in", || {
            if let Some(attempt) = dialog.attempt.take() {
                abandon(attempt.id, cx);
            }
        });
    })
    .detach();
    // A save still on its way from an earlier dialog mustn't close this one.
    let _ = open_epoch(&accounts, cx);
    let handle = window.window_handle();
    let shown = dialog.clone();
    open_dialog(window, cx, move |surface, window, cx| {
        let closing = shown.clone();
        let body = mac_claude_body(&shown, cx);
        let footer = mac_claude_buttons(&shown, handle, cx);
        let problem_line = shown
            .read(cx)
            .problem
            .clone()
            .map(|said| problem("mac_claude.problem", said, cx));
        surface
            .w(window.rem_size() * 26.25)
            .title(title("Use this Mac's Claude account", cx))
            // unguarded: returns a constant, nothing in it can panic
            .on_ok(|_, _, _| false)
            // Escape, the close button and a press outside.
            .on_close(move |_, _, cx| {
                guarded("end a dismissed Claude sign-in", || dismiss(&closing, cx));
            })
            .child(body)
            .problem(problem_line)
            .footer(footer)
    });
    let number = opened(cx);
    dialog.update(cx, |dialog, _| dialog.number = number);
    focus_soon(&name, window, cx);
}

fn mac_claude_body(dialog: &Entity<MacClaude>, cx: &App) -> AnyElement {
    let theme = theme(cx);
    let state = dialog.read(cx);
    let said = |id: &'static str, text: String| {
        div()
            .mt(r(theme.space.s12))
            .child(line(id, Role::Paragraph, text, cx))
    };
    let body = div().flex().flex_col();
    match &state.step {
        Step::Duplicate { existing, revoke } => body
            .child(said(
                "mac_claude.duplicate",
                format!(
                    "There is already another Claude account on this PC with the same email (\"{existing}\"). Nothing \
                     was added or replaced."
                ),
            ))
            .children(revoke.then(|| {
                said(
                    "mac_claude.revoke",
                    "Claude didn't confirm that the unused sign-in was revoked. Revoke it in your claude.ai settings."
                        .to_owned(),
                )
            })),
        Step::Added => body.child(said(
            "mac_claude.status",
            "The account was added to your PC.".to_owned(),
        )),
        step => {
            let status = match step {
                _ if state.cancelling => Some("Cancelling the sign-in on your PC…"),
                Step::Starting => Some("Asking your PC for a sign-in page…"),
                Step::Code if state.completing => {
                    Some("Your PC is finishing the sign-in. This can take a couple of minutes.")
                }
                Step::Code => Some("Approve the sign-in in your browser, then paste the code it shows."),
                _ => None,
            };
            let too_long = state.name.read(cx).value().trim().encode_utf16().count() > 60;
            let code = matches!(step, Step::Code).then(|| {
                let reopen = {
                    let dialog = dialog.clone();
                    move |_: &mut Window, cx: &mut App| reopen_page(&dialog, cx)
                };
                div()
                    .flex()
                    .flex_col()
                    .child(field(
                        "Code from the browser",
                        TextField::new("mac_claude.code", "Code from the browser", &state.code),
                        None,
                        cx,
                    ))
                    .children((!state.cancelling).then(|| {
                        div()
                            .mt(r(theme.space.s8))
                            .flex()
                            .child(Link::new("mac_claude.reopen", "Open the page again").on_press(reopen))
                    }))
            });
            body.child(said(
                "mac_claude.note",
                "Adds a second Claude subscription on your PC. Existing accounts are not replaced.".to_owned(),
            ))
            .child(field(
                "Name",
                TextField::new("mac_claude.name", "Name", &state.name),
                None,
                cx,
            ))
            .children(too_long.then(|| said("mac_claude.name_help", BAD_NAME.to_owned())))
            .children(status.map(|status| {
                div()
                    .mt(r(theme.space.s12))
                    .child(line("mac_claude.status", Role::Status, status, cx))
            }))
            .children(code)
        }
    }
    .into_any_element()
}

/// Cancel or Close, and what moves the sign-in on: Open sign-in page, Connect, or Start again.
fn mac_claude_buttons(dialog: &Entity<MacClaude>, window: AnyWindowHandle, cx: &App) -> AnyElement {
    let state = dialog.read(cx);
    let named = account_name(state, cx).is_some();
    let ended = matches!(
        state.step,
        Step::Over | Step::Duplicate { .. } | Step::Added
    );
    let back = {
        let dialog = dialog.clone();
        move |shown: &mut Window, cx: &mut App| cancel_sign_in(&dialog, window, shown, cx)
    };
    let back = if ended {
        Pill::new("mac_claude.close", "Close")
    } else {
        Pill::new("mac_claude.cancel", "Cancel").disabled(state.cancelling)
    }
    .on_press(back);
    let ask = |id: &'static str, text: &'static str, ready: bool| {
        let dialog = dialog.clone();
        Pill::new(id, text)
            .variant(PillVariant::Primary)
            .disabled(!ready)
            .on_press(move |_, cx| start_sign_in(&dialog, window, cx))
    };
    let next = match state.step {
        Step::Name => Some(ask("mac_claude.start", "Open sign-in page", named)),
        Step::Starting => Some(ask("mac_claude.start", "Open sign-in page", false)),
        Step::Over => Some(ask("mac_claude.again", "Start again", named)),
        Step::Code => {
            let ready = named
                && !state.completing
                && !state.cancelling
                && !state.code.read(cx).value().trim().is_empty();
            let dialog = dialog.clone();
            Some(
                Pill::new("mac_claude.connect", "Connect")
                    .variant(PillVariant::Primary)
                    .disabled(!ready)
                    .on_press(move |shown, cx| send_code(&dialog, window, shown, cx)),
            )
        }
        Step::Duplicate { .. } | Step::Added => None,
    };
    div()
        .flex()
        .justify_end()
        .gap(r(theme(cx).space.s8))
        .child(back)
        .children(next)
        .into_any_element()
}

/// Asks the PC for a sign-in. Its page opens only once the address has passed.
fn start_sign_in(dialog: &Entity<MacClaude>, window: AnyWindowHandle, cx: &mut App) {
    let Some(label) = account_name(dialog.read(cx), cx) else {
        return;
    };
    dialog.update(cx, |dialog, cx| {
        dialog.step = Step::Starting;
        dialog.problem = None;
        cx.notify();
    });
    let call = store::request::<method::AccountsStartRemoteClaudeSignIn>(
        cx,
        RemoteClaudeSignInRequest { label: Some(label) },
    );
    let dialog = dialog.downgrade();
    cx.spawn(async move |cx| {
        guarded_async("start a Claude sign-in from this Mac", async move {
            let done = call.await;
            cx.update(|cx| sign_in_started(&dialog, done, window, cx));
        })
        .await;
    })
    .detach();
}

fn sign_in_started(
    dialog: &WeakEntity<MacClaude>,
    done: Result<RemoteClaudeSignIn, RequestError>,
    window: AnyWindowHandle,
    cx: &mut App,
) {
    let Some(dialog) = live(dialog, cx) else {
        // Nobody waits for it any more: the PC is told, and nothing opens.
        if let Ok(started) = done {
            abandon(started.attempt_id, cx);
        }
        return;
    };
    let (step, attempt, said) = match done {
        Err(error) => (Step::Name, None, Some(refusal_text(&error))),
        Ok(started) if claude_sign_in_state(&started.authorize_url).is_none() => {
            abandon(started.attempt_id, cx);
            (Step::Over, None, Some(REFUSED_PAGE.to_owned()))
        }
        Ok(started) => {
            let said = show_page(&started.authorize_url, cx);
            let attempt = Attempt {
                id: started.attempt_id,
                page: started.authorize_url,
            };
            (Step::Code, Some(attempt), said)
        }
    };
    let code = matches!(step, Step::Code).then(|| dialog.read(cx).code.clone());
    dialog.update(cx, |dialog, cx| {
        dialog.step = step;
        dialog.attempt = attempt;
        dialog.problem = said;
        cx.notify();
    });
    if let Some(code) = code {
        let _ = window.update(cx, |_, window, cx| focus_soon(&code, window, cx));
    }
}

/// Opens a checked page; what to say if the browser didn't open. The address is never logged.
fn show_page(page: &str, cx: &App) -> Option<String> {
    open_page(page, cx).err().map(|_| {
        // A fixed line: the opener's own words never reach the log.
        log::warn!("Accounts: the Claude sign-in page didn't open");
        NO_BROWSER.to_owned()
    })
}

fn reopen_page(dialog: &Entity<MacClaude>, cx: &mut App) {
    let Some(page) = dialog
        .read(cx)
        .attempt
        .as_ref()
        .map(|attempt| attempt.page.clone())
    else {
        return;
    };
    let said = show_page(&page, cx);
    dialog.update(cx, |dialog, cx| {
        dialog.problem = said;
        cx.notify();
    });
}

/// Sends the pasted code, emptying its field first.
fn send_code(
    dialog: &Entity<MacClaude>,
    handle: AnyWindowHandle,
    window: &mut Window,
    cx: &mut App,
) {
    let (label, attempt_id, field) = {
        let state = dialog.read(cx);
        let (Some(attempt), Some(label)) = (&state.attempt, account_name(state, cx)) else {
            return;
        };
        (label, attempt.id.clone(), state.code.clone())
    };
    let typed = field.read(cx).value().trim().to_owned();
    field.update(cx, |field, cx| field.set_value("", window, cx));
    let Ok(code) = SignInCode::new(typed.as_str()) else {
        dialog.update(cx, |dialog, cx| {
            dialog.problem = Some(CODE_TOO_LONG.to_owned());
            cx.notify();
        });
        return;
    };
    dialog.update(cx, |dialog, cx| {
        dialog.completing = true;
        dialog.problem = None;
        cx.notify();
    });
    let call = store::request::<method::AccountsCompleteRemoteClaudeSignIn>(
        cx,
        RemoteClaudeSignInCompletion {
            attempt_id,
            code,
            label,
        },
    );
    let dialog = dialog.downgrade();
    cx.spawn(async move |cx| {
        guarded_async("finish a Claude sign-in from this Mac", async move {
            let done = call.await;
            cx.update(|cx| code_answered(&dialog, done, &typed, handle, cx));
        })
        .await;
    })
    .detach();
}

/// Whether the PC's words repeat the code, or either half of it. Short pieces of junk are not looked for.
fn repeats(said: &str, code: &str) -> bool {
    std::iter::once(code)
        .chain(code.split('#'))
        .any(|piece| piece.len() >= 12 && said.contains(piece))
}

fn code_answered(
    dialog: &WeakEntity<MacClaude>,
    done: Result<RemoteClaudeSignInOutcome, RequestError>,
    code: &str,
    window: AnyWindowHandle,
    cx: &mut App,
) {
    let Some(dialog) = live(dialog, cx) else {
        return;
    };
    let cancelling = dialog.read(cx).cancelling;
    dialog.update(cx, |dialog, _| dialog.completing = false);
    let error = match done {
        Ok(outcome) => {
            let added = matches!(outcome, RemoteClaudeSignInOutcome::Added { .. });
            dialog.update(cx, |dialog, _| {
                dialog.attempt = None;
                dialog.cancelling = false;
                dialog.problem = None;
                dialog.step = match outcome {
                    RemoteClaudeSignInOutcome::Added { .. } => Step::Added,
                    RemoteClaudeSignInOutcome::Duplicate {
                        existing_label,
                        revoke_unconfirmed,
                        ..
                    } => Step::Duplicate {
                        existing: existing_label,
                        revoke: revoke_unconfirmed == Some(true),
                    },
                };
            });
            if added || cancelling {
                shut(&dialog, window, cx);
            } else {
                dialog.update(cx, |_, cx| cx.notify());
            }
            return;
        }
        Err(error) => error,
    };
    if cancelling {
        // The cancel's own answer says how this ends.
        dialog.update(cx, |_, cx| cx.notify());
        return;
    }
    let said = refusal_text(&error);
    let repeated = repeats(&said, code);
    let (open, expired) = match &error {
        RequestError::Rpc(RpcError::Daemon { code, message }) => (
            match code {
                ErrorCode::Busy | ErrorCode::BadParams => true,
                ErrorCode::BadState => STILL_OPEN.contains(&message.as_str()),
                _ => false,
            },
            *code == ErrorCode::Expired,
        ),
        _ => (false, false),
    };
    if open && !repeated {
        let field = dialog.read(cx).code.clone();
        dialog.update(cx, |dialog, cx| {
            dialog.problem = Some(said);
            cx.notify();
        });
        let _ = window.update(cx, |_, window, cx| focus_soon(&field, window, cx));
        return;
    }
    let attempt = dialog.update(cx, |dialog, cx| {
        dialog.step = Step::Over;
        dialog.problem = Some(if repeated {
            CODE_REPEATED.to_owned()
        } else {
            said
        });
        cx.notify();
        dialog.attempt.take()
    });
    // Unless the PC said it has ended, it's told to end it, so the next start isn't refused as busy.
    if let Some(attempt) = attempt.filter(|_| !expired) {
        abandon(attempt.id, cx);
    }
}

/// Cancel and Close. With an attempt open, the dialog waits to hear that the PC ended it, and says why if it couldn't.
fn cancel_sign_in(
    dialog: &Entity<MacClaude>,
    handle: AnyWindowHandle,
    window: &mut Window,
    cx: &mut App,
) {
    let Some(attempt_id) = dialog
        .read(cx)
        .attempt
        .as_ref()
        .map(|attempt| attempt.id.clone())
    else {
        dismiss(dialog, cx);
        window.close_dialog(cx);
        return;
    };
    dialog.update(cx, |dialog, cx| {
        dialog.cancelling = true;
        dialog.problem = None;
        cx.notify();
    });
    let call = store::request::<method::AccountsCancelRemoteClaudeSignIn>(
        cx,
        RemoteClaudeSignInAttempt { attempt_id },
    );
    let dialog = dialog.downgrade();
    cx.spawn(async move |cx| {
        guarded_async("cancel a Claude sign-in from this Mac", async move {
            let done = call.await;
            cx.update(|cx| cancel_answered(&dialog, done, handle, cx));
        })
        .await;
    })
    .detach();
}

fn cancel_answered(
    dialog: &WeakEntity<MacClaude>,
    done: Result<Empty, RequestError>,
    window: AnyWindowHandle,
    cx: &mut App,
) {
    // With no attempt left, the code's answer has settled it already.
    let Some(dialog) = live(dialog, cx).filter(|dialog| dialog.read(cx).attempt.is_some()) else {
        return;
    };
    match done {
        // The PC still holds it. `expired` is an attempt already over; a PC too old for it started none.
        Err(error @ RequestError::Rpc(RpcError::Daemon { code, .. }))
            if !matches!(code, ErrorCode::Expired | ErrorCode::UnknownMethod) =>
        {
            let said = refusal_text(&error);
            dialog.update(cx, |dialog, cx| {
                dialog.cancelling = false;
                dialog.problem = Some(said);
                cx.notify();
            });
        }
        // Done, or the connection is gone, and the PC ends a sign-in with the connection that started it.
        _ => {
            dialog.update(cx, |dialog, _| {
                dialog.attempt = None;
                dialog.cancelling = false;
                dialog.completing = false;
                dialog.step = Step::Over;
            });
            shut(&dialog, window, cx);
        }
    }
}

/// What opens a web page in a view test: it records the address, and no browser starts.
#[cfg(test)]
type Opener = std::rc::Rc<dyn Fn(&str) -> Result<(), String>>;

#[cfg(test)]
struct TestBrowser(Opener);

#[cfg(test)]
impl gpui::Global for TestBrowser {}

/// Plan 0.7.A2: "Use this Mac's Claude account", against a fake PC. Every address, code, name and message is invented
/// or is the daemon's own fixed sentence.
#[cfg(test)]
mod tests {
    use std::cell::RefCell;
    use std::collections::VecDeque;
    use std::rc::Rc;
    use std::sync::{Arc, Mutex, Once};

    use client::{CloseReason, RpcError};
    use gpui::{
        ClipboardItem, Entity, ParentElement as _, Role, TestAppContext, VisualTestContext,
    };
    use gpui_kit::component::WindowExt as _;
    use protocol::ErrorCode;
    use protocol::accounts::{
        AccountInfo, RemoteClaudeSignIn, RemoteClaudeSignInOutcome, RemoteSignInMode,
        claude_sign_in_state,
    };
    use protocol::wire::{Empty, method};
    use serde_json::{Value, json};

    use super::{MacClaude, TestBrowser};
    use crate::model::state::AppState;
    use crate::model::testing::FakeRpc;
    use crate::ui::primitives::dialog::open_dialog;
    use crate::ui::projects::line;
    use crate::ui::shell::Chrome;
    use crate::ui::shell::route::{Route, Section};
    use crate::ui::testing::{
        app, click, dialog_fits, dialog_fits_with_problem, draw, node, state, text,
    };

    const BUTTON: &str = "settings.accounts.claude.mac_account";
    const CODE: &str = "pretend-code-4417#pretend-state-4417";
    const REFUSED: &str = "Your PC sent a sign-in address Tjommie doesn't trust, so nothing was opened and the \
                           sign-in was cancelled. Update Claude Code on your PC, or sign in on the PC instead.";
    const OLD_PC: &str = "Update Tjommie on your PC to add this Mac's Claude account.";
    const LOST: &str = "The connection to your PC was lost, so this sign-in stopped. If the account isn't listed \
                        once you're connected again, start again.";

    /// The full sign-in link Claude Code prints, with made-up values.
    fn page() -> String {
        format!(
            "https://claude.com/cai/oauth/authorize?code=true&client_id=00000000-1111-2222-3333-444444abcdef\
             &response_type=code&redirect_uri=https%3A%2F%2Fplatform.claude.com%2Foauth%2Fcode%2Fcallback\
             &scope=user%3Aprofile+user%3Ainference&code_challenge={}&code_challenge_method=S256&state={}",
            "c".repeat(43),
            "s".repeat(43)
        )
    }

    fn started(attempt: &str, url: String) -> RemoteClaudeSignIn {
        RemoteClaudeSignIn {
            attempt_id: attempt.into(),
            authorize_url: url,
            mode: RemoteSignInMode::PasteCode,
        }
    }

    fn account() -> AccountInfo {
        serde_json::from_value(json!({
            "id": "m1", "provider": "claude", "label": "Mac Claude", "kind": "subscription", "isDefault": false,
            "isFallback": false, "spendingCapUsd": null, "createdAt": "2026-12-01T00:00:00.000Z",
            "hasCredential": false,
            "setup": { "provider": "claude", "installed": true, "version": "2.1.335", "signedIn": true,
                       "account": "alex@example.test", "plan": "max", "error": null },
            "limits": [], "signIn": null,
            "spending": { "knownUsd": 0, "unknownRows": 0, "capUsd": null, "blocked": false }
        }))
        .unwrap()
    }

    fn added() -> RemoteClaudeSignInOutcome {
        RemoteClaudeSignInOutcome::Added {
            account: Box::new(account()),
        }
    }

    fn refusal(code: ErrorCode, message: &str) -> RpcError {
        RpcError::Daemon {
            code,
            message: message.into(),
        }
    }

    fn dropped() -> RpcError {
        RpcError::Closed(CloseReason {
            code: 1006,
            reason: String::new(),
            opened: true,
        })
    }

    /// A current PC: it opens attempt "try-1" on the real page, adds the account, and cancels what it's asked to.
    fn pc() -> FakeRpc {
        FakeRpc::new()
            .on::<method::AccountsStartRemoteClaudeSignIn>(|_| Ok(started("try-1", page())))
            .on::<method::AccountsCompleteRemoteClaudeSignIn>(|_| Ok(added()))
            .on::<method::AccountsCancelRemoteClaudeSignIn>(|_| Ok(Empty {}))
    }

    type Opened = Arc<Mutex<Vec<String>>>;

    struct Screen<'a> {
        cx: &'a mut VisualTestContext,
        rpc: Arc<FakeRpc>,
        opened: Opened,
    }

    /// Settings, Accounts under `chrome`, on the paired PC `host` or this computer's own Tjommie.
    fn screen_as<'a>(
        cx: &'a mut TestAppContext,
        chrome: Chrome,
        host: Option<&str>,
        setup: Option<Value>,
        rpc: FakeRpc,
    ) -> Screen<'a> {
        let opened: Opened = Arc::default();
        let record = opened.clone();
        cx.update(|cx| {
            cx.set_global(chrome);
            cx.set_global(TestBrowser(Rc::new(move |url| {
                record.lock().unwrap().push(url.to_owned());
                Ok(())
            })));
        });
        let setup = setup.map(|entry| vec![serde_json::from_value(entry).unwrap()]);
        let (cx, rpc) = app(
            cx,
            Route::Settings(Section::Accounts),
            AppState {
                host: host.map(str::to_owned),
                accounts: Some(vec![]),
                setup,
                ..state(vec![], vec![], vec![])
            },
            rpc,
        );
        Screen { cx, rpc, opened }
    }

    /// A Mac paired with a PC.
    fn screen(cx: &mut TestAppContext, rpc: FakeRpc) -> Screen<'_> {
        screen_as(cx, Chrome::Mac, Some("pc-1"), None, rpc)
    }

    impl Screen<'_> {
        fn calls(&self, method: &str) -> Vec<Value> {
            self.rpc
                .calls()
                .into_iter()
                .filter(|(name, _)| *name == method)
                .map(|(_, params)| params)
                .collect()
        }

        fn starts(&self) -> Vec<Value> {
            self.calls("accounts.startRemoteClaudeSignIn")
        }

        fn completes(&self) -> Vec<Value> {
            self.calls("accounts.completeRemoteClaudeSignIn")
        }

        fn cancels(&self) -> Vec<Value> {
            self.calls("accounts.cancelRemoteClaudeSignIn")
        }

        fn opened(&self) -> Vec<String> {
            self.opened.lock().unwrap().clone()
        }

        fn click(&mut self, id: &'static str) {
            click(self.cx, id);
        }

        /// Opens the dialog and asks the PC for a sign-in.
        fn begin(&mut self) {
            self.click(BUTTON);
            self.click("mac_claude.start");
            draw(self.cx);
        }

        /// Pastes `code` into its field and presses Connect. A real paste is one edit: typing a code of thousands of
        /// characters draws the window once for each, which held a whole run for minutes.
        fn paste(&mut self, code: &str) {
            self.click("mac_claude.code");
            let item = ClipboardItem::new_string(code.to_owned());
            self.cx.update(|_, cx| cx.write_to_clipboard(item));
            self.press(if cfg!(target_os = "macos") {
                "cmd-v"
            } else {
                "ctrl-v"
            });
            self.click("mac_claude.connect");
            draw(self.cx);
        }

        fn press(&mut self, keys: &str) {
            self.cx.simulate_keystrokes(keys);
            draw(self.cx);
            draw(self.cx);
        }

        /// Lets a held answer arrive.
        fn release(&mut self, held: futures::channel::oneshot::Sender<()>) {
            let _ = held.send(());
            draw(self.cx);
            draw(self.cx);
        }

        fn dialog_open(&mut self) -> bool {
            self.cx.update(|window, cx| window.has_active_dialog(cx))
        }

        /// Whether the dialog waits for the code.
        fn asks_for_the_code(&self) -> bool {
            node("mac_claude.code").is_some() && node("mac_claude.connect").is_some()
        }

        /// Whether the attempt is over and the dialog offers another.
        fn offers_another(&self) -> bool {
            node("mac_claude.code").is_none() && node("mac_claude.again").is_some()
        }
    }

    fn one(attempt: &str) -> [Value; 1] {
        [json!({ "attemptId": attempt })]
    }

    /// Only a Mac paired with a PC has the button: not a Mac's own Tjommie, and not Windows, paired or not.
    #[gpui::test]
    fn only_a_mac_paired_with_a_pc_offers_this_macs_claude_account(cx: &mut TestAppContext) {
        let screen = screen(cx, pc());
        let cx = screen.cx;
        assert_eq!(text(BUTTON), "Use this Mac's Claude account");
        assert!(node(BUTTON).unwrap().enabled);
        assert!(node("settings.accounts.codex.mac_account").is_none());
        for (chrome, host) in [
            (Chrome::Windows, Some("pc-1")),
            (Chrome::Windows, None),
            (Chrome::Mac, None),
        ] {
            cx.update(|_, cx| {
                cx.set_global(chrome);
                crate::ui::store::update(cx, |state| {
                    state.host = host.map(str::to_owned);
                    true
                });
                cx.refresh_windows();
            });
            draw(cx);
            assert!(node("settings.accounts.claude").is_some());
            assert!(node(BUTTON).is_none(), "{chrome:?} {host:?}");
        }
    }

    #[gpui::test]
    fn the_button_waits_until_claude_code_is_installed_on_the_pc(cx: &mut TestAppContext) {
        let missing = json!({ "provider": "claude", "installed": false, "version": null, "signedIn": false,
                              "account": null, "plan": null, "error": null });
        let mut screen = screen_as(cx, Chrome::Mac, Some("pc-1"), Some(missing), pc());
        assert!(!node(BUTTON).unwrap().enabled);
        screen.click(BUTTON);
        assert!(!screen.dialog_open());
    }

    #[gpui::test]
    fn names_the_account_and_says_nothing_is_replaced_before_asking_the_pc(
        cx: &mut TestAppContext,
    ) {
        let mut screen = screen(cx, pc());
        screen.click(BUTTON);
        assert_eq!(text("dialog.title"), "Use this Mac's Claude account");
        assert_eq!(
            text("mac_claude.note"),
            "Adds a second Claude subscription on your PC. Existing accounts are not replaced."
        );
        assert!(screen.starts().is_empty() && screen.opened().is_empty());
        screen.click("mac_claude.start");
        draw(screen.cx);
        assert_eq!(screen.starts(), [json!({ "label": "Mac Claude" })]);
    }

    /// The whole flow: the checked page opens as received, the code goes back once, and the account arrives from the
    /// PC's own `accounts.changed`.
    #[gpui::test]
    fn signs_in_with_the_pasted_code_and_the_account_arrives_from_the_pc(cx: &mut TestAppContext) {
        let mut screen = screen(cx, pc());
        screen.begin();
        assert_eq!(screen.opened(), [page()]);
        assert!(screen.asks_for_the_code());
        assert_eq!(
            text("mac_claude.status"),
            "Approve the sign-in in your browser, then paste the code it shows."
        );
        assert!(node("mac_claude.code").unwrap().focused, "ready to paste");
        screen.click("mac_claude.connect");
        assert!(screen.completes().is_empty(), "off until a code is pasted");
        screen.paste(&format!("  {CODE} "));
        assert_eq!(
            screen.completes(),
            [json!({ "attemptId": "try-1", "code": CODE, "label": "Mac Claude" })]
        );
        assert!(!screen.dialog_open(), "added: the dialog closed");
        assert!(screen.cancels().is_empty(), "nothing left to cancel");
        screen.cx.update(|_, cx| {
            crate::ui::store::fake_event(cx, &protocol::Event::AccountsChanged(vec![account()]));
        });
        draw(screen.cx);
        assert_eq!(text("settings.accounts.m1"), "Mac Claude");
    }

    #[gpui::test]
    fn says_a_duplicate_exactly_and_when_to_revoke_it(cx: &mut TestAppContext) {
        let mut unconfirmed = VecDeque::from([None, Some(true)]);
        let rpc = pc().on::<method::AccountsCompleteRemoteClaudeSignIn>(move |_| {
            Ok(RemoteClaudeSignInOutcome::Duplicate {
                existing_account_id: "a1".into(),
                existing_label: "Claude (Work)".into(),
                revoke_unconfirmed: unconfirmed.pop_front().unwrap(),
            })
        });
        let mut screen = screen(cx, rpc);
        for revoke in [false, true] {
            screen.begin();
            screen.paste(CODE);
            assert_eq!(
                text("mac_claude.duplicate"),
                "There is already another Claude account on this PC with the same email (\"Claude (Work)\"). \
                 Nothing was added or replaced."
            );
            if revoke {
                assert_eq!(
                    text("mac_claude.revoke"),
                    "Claude didn't confirm that the unused sign-in was revoked. Revoke it in your claude.ai settings."
                );
            } else {
                assert!(node("mac_claude.revoke").is_none());
            }
            assert!(node("mac_claude.code").is_none() && node("mac_claude.again").is_none());
            screen.click("mac_claude.close");
            assert!(!screen.dialog_open());
        }
        assert!(screen.cancels().is_empty(), "the PC already ended both");
    }

    #[gpui::test]
    fn cancel_ends_the_open_attempt(cx: &mut TestAppContext) {
        let mut screen = screen(cx, pc());
        screen.begin();
        screen.click("mac_claude.cancel");
        draw(screen.cx);
        draw(screen.cx);
        assert_eq!(screen.cancels(), one("try-1"));
        assert!(!screen.dialog_open());
    }

    #[gpui::test]
    fn escape_ends_the_open_attempt_once(cx: &mut TestAppContext) {
        let mut screen = screen(cx, pc());
        screen.begin();
        screen.press("escape");
        assert!(!screen.dialog_open());
        assert_eq!(screen.cancels(), one("try-1"));
    }

    /// Anything else that closes the dialog ends the attempt too.
    #[gpui::test]
    fn a_dialog_closed_by_the_app_ends_its_attempt(cx: &mut TestAppContext) {
        let mut screen = screen(cx, pc());
        screen.begin();
        screen.cx.update(|window, cx| window.close_dialog(cx));
        draw(screen.cx);
        draw(screen.cx);
        assert_eq!(screen.cancels(), one("try-1"));
    }

    #[gpui::test]
    fn a_sign_in_that_starts_after_the_dialog_is_gone_is_cancelled_and_opens_nothing(
        cx: &mut TestAppContext,
    ) {
        let mut screen = screen(cx, pc());
        for dismiss in ["cancel", "escape"] {
            let held = screen.rpc.hold::<method::AccountsStartRemoteClaudeSignIn>();
            screen.begin();
            assert_eq!(
                text("mac_claude.status"),
                "Asking your PC for a sign-in page…"
            );
            if dismiss == "cancel" {
                screen.click("mac_claude.cancel");
            } else {
                screen.press("escape");
            }
            assert!(!screen.dialog_open(), "{dismiss}");
            let before = screen.cancels().len();
            screen.release(held);
            assert_eq!(screen.cancels()[before..], one("try-1"), "{dismiss}");
            assert!(screen.opened().is_empty(), "{dismiss}");
            assert!(!screen.dialog_open(), "{dismiss}");
            assert!(node("settings.accounts.problem").is_none());
        }
    }

    /// The answer can beat the teardown: the dialog is dismissed but still in memory when it lands, as it is while a
    /// frame that hasn't been replaced holds it. Here the test holds it.
    #[gpui::test]
    fn a_sign_in_that_reaches_a_dismissed_dialog_opens_nothing(cx: &mut TestAppContext) {
        let mut screen = screen(cx, pc());
        let kept: Rc<RefCell<Vec<Entity<MacClaude>>>> = Rc::default();
        let keep = kept.clone();
        screen.cx.update(|_, cx| {
            // unguarded: test only, keeps a handle on the dialog
            cx.observe_new(move |_: &mut MacClaude, _, cx| keep.borrow_mut().push(cx.entity()))
                .detach();
        });
        let held = screen.rpc.hold::<method::AccountsStartRemoteClaudeSignIn>();
        screen.begin();
        screen.press("escape");
        assert!(!screen.dialog_open());
        assert_eq!(kept.borrow().len(), 1, "the dialog is still in memory");
        screen.release(held);
        assert!(screen.opened().is_empty());
        assert!(!screen.dialog_open());
        assert_eq!(screen.cancels(), one("try-1"));
        kept.borrow_mut().clear();
    }

    #[gpui::test]
    fn an_answer_after_the_dialog_is_gone_neither_reopens_it_nor_says_anything(
        cx: &mut TestAppContext,
    ) {
        let mut outcomes = VecDeque::from([
            Ok(added()),
            Err(refusal(
                ErrorCode::Expired,
                "That sign-in has ended or timed out. Start it again.",
            )),
        ]);
        let rpc = pc().on::<method::AccountsCompleteRemoteClaudeSignIn>(move |_| {
            outcomes.pop_front().unwrap()
        });
        let mut screen = screen(cx, rpc);
        for answer in 1..=2 {
            screen.begin();
            let held = screen
                .rpc
                .hold::<method::AccountsCompleteRemoteClaudeSignIn>();
            screen.paste(CODE);
            assert_eq!(
                text("mac_claude.status"),
                "Your PC is finishing the sign-in. This can take a couple of minutes."
            );
            screen.paste(CODE);
            assert_eq!(screen.completes().len(), answer, "one code at a time");
            screen.press("escape");
            assert_eq!(
                screen.cancels().len(),
                answer,
                "cancelled while the PC finishes"
            );
            screen.release(held);
            assert!(!screen.dialog_open());
            assert!(node("settings.accounts.problem").is_none());
            assert_eq!(screen.cancels().len(), answer);
        }
    }

    #[gpui::test]
    fn cancel_works_while_the_pc_finishes(cx: &mut TestAppContext) {
        let mut screen = screen(cx, pc());
        screen.begin();
        let held = screen
            .rpc
            .hold::<method::AccountsCompleteRemoteClaudeSignIn>();
        screen.paste(CODE);
        screen.click("mac_claude.cancel");
        draw(screen.cx);
        draw(screen.cx);
        assert_eq!(screen.cancels(), one("try-1"));
        assert!(!screen.dialog_open());
        screen.release(held);
        assert!(!screen.dialog_open());
    }

    const WONT_CLOSE: &str = "Tjommie couldn't close the sign-in on your PC. Try cancelling again.";

    #[gpui::test]
    fn a_cancel_the_pc_couldnt_do_says_so_and_can_be_tried_again(cx: &mut TestAppContext) {
        let mut answers =
            VecDeque::from([Err(refusal(ErrorCode::BadState, WONT_CLOSE)), Ok(Empty {})]);
        let rpc = pc()
            .on::<method::AccountsCancelRemoteClaudeSignIn>(move |_| answers.pop_front().unwrap());
        let mut screen = screen(cx, rpc);
        screen.begin();
        let held = screen
            .rpc
            .hold::<method::AccountsCancelRemoteClaudeSignIn>();
        screen.click("mac_claude.cancel");
        assert_eq!(
            text("mac_claude.status"),
            "Cancelling the sign-in on your PC…"
        );
        screen.click("mac_claude.cancel");
        assert_eq!(screen.cancels().len(), 1, "one cancel at a time");
        assert!(
            node("mac_claude.reopen").is_none(),
            "no page for a sign-in being cancelled"
        );
        screen.release(held);
        assert!(screen.dialog_open());
        assert_eq!(text("mac_claude.problem"), WONT_CLOSE);
        assert!(screen.asks_for_the_code());
        screen.click("mac_claude.cancel");
        draw(screen.cx);
        draw(screen.cx);
        assert_eq!(screen.cancels().len(), 2);
        assert!(!screen.dialog_open());
    }

    #[gpui::test]
    fn a_cancel_that_finds_the_attempt_ended_is_done(cx: &mut TestAppContext) {
        let mut answers = VecDeque::from([
            refusal(
                ErrorCode::Expired,
                "That sign-in has ended or timed out. Start it again.",
            ),
            dropped(),
        ]);
        let rpc = pc().on::<method::AccountsCancelRemoteClaudeSignIn>(move |_| {
            Err(answers.pop_front().unwrap())
        });
        let mut screen = screen(cx, rpc);
        for ended in ["expired", "connection lost"] {
            screen.begin();
            screen.click("mac_claude.cancel");
            draw(screen.cx);
            draw(screen.cx);
            assert!(!screen.dialog_open(), "{ended}");
        }
    }

    /// The code's refusal can arrive before the cancel's: if the cancel then fails, the dialog isn't left waiting on
    /// an answer that already came.
    #[gpui::test]
    fn a_completion_refused_while_cancelling_leaves_nothing_waiting(cx: &mut TestAppContext) {
        let rpc = pc()
            .on::<method::AccountsCompleteRemoteClaudeSignIn>(|_| {
                Err(refusal(
                    ErrorCode::Expired,
                    "That sign-in has ended or timed out. Start it again.",
                ))
            })
            .on::<method::AccountsCancelRemoteClaudeSignIn>(|_| {
                Err(refusal(ErrorCode::BadState, WONT_CLOSE))
            });
        let mut screen = screen(cx, rpc);
        screen.begin();
        let complete = screen
            .rpc
            .hold::<method::AccountsCompleteRemoteClaudeSignIn>();
        screen.paste(CODE);
        let cancel = screen
            .rpc
            .hold::<method::AccountsCancelRemoteClaudeSignIn>();
        screen.click("mac_claude.cancel");
        screen.release(complete);
        assert_eq!(
            text("mac_claude.status"),
            "Cancelling the sign-in on your PC…"
        );
        screen.release(cancel);
        assert_eq!(text("mac_claude.problem"), WONT_CLOSE);
        assert_eq!(
            text("mac_claude.status"),
            "Approve the sign-in in your browser, then paste the code it shows."
        );
        screen.paste(CODE);
        assert_eq!(screen.completes().len(), 2);
    }

    #[gpui::test]
    fn an_account_added_while_cancelling_closes_the_dialog(cx: &mut TestAppContext) {
        let mut screen = screen(cx, pc());
        screen.begin();
        let complete = screen
            .rpc
            .hold::<method::AccountsCompleteRemoteClaudeSignIn>();
        screen.paste(CODE);
        let cancel = screen
            .rpc
            .hold::<method::AccountsCancelRemoteClaudeSignIn>();
        screen.click("mac_claude.cancel");
        screen.release(complete);
        assert!(!screen.dialog_open());
        screen.release(cancel);
        assert_eq!(screen.cancels().len(), 1);
    }

    /// Only the latest dialog closes itself: an answer never closes someone else's.
    #[gpui::test]
    fn a_sign_in_that_ends_under_another_dialog_leaves_that_one_open(cx: &mut TestAppContext) {
        let mut screen = screen(cx, pc());
        screen.begin();
        let held = screen
            .rpc
            .hold::<method::AccountsCompleteRemoteClaudeSignIn>();
        screen.paste(CODE);
        screen.cx.update(|window, cx| {
            open_dialog(window, cx, |surface, _, cx| {
                surface.child(line("other.marker", Role::Paragraph, "Another dialog", cx))
            });
        });
        draw(screen.cx);
        screen.release(held);
        assert!(node("other.marker").is_some(), "the one over it stays");
        screen.cx.update(|window, cx| window.close_dialog(cx));
        draw(screen.cx);
        assert_eq!(
            text("mac_claude.status"),
            "The account was added to your PC."
        );
        screen.click("mac_claude.close");
        assert!(!screen.dialog_open() && screen.cancels().is_empty());
    }

    #[gpui::test]
    fn a_save_from_an_earlier_dialog_leaves_this_one_open(cx: &mut TestAppContext) {
        let mut screen = screen(cx, pc().on::<method::AccountsCreate>(|_| Ok(account())));
        let held = screen.rpc.hold::<method::AccountsCreate>();
        screen.click("settings.accounts.codex.add");
        screen.click("settings.accounts.codex.add.key");
        screen.click("account_form.name");
        screen.cx.simulate_input("Work key");
        screen.click("account_form.key");
        screen.cx.simulate_input("sample-key-not-real");
        screen.click("account_form.cap");
        screen.cx.simulate_input("25");
        draw(screen.cx);
        screen.click("account_form.save");
        screen.click("account_form.cancel");
        screen.click(BUTTON);
        screen.release(held);
        assert_eq!(screen.calls("accounts.create").len(), 1);
        assert!(screen.dialog_open() && node("mac_claude.name").is_some());
    }

    #[gpui::test]
    fn an_older_pc_is_told_to_update(cx: &mut TestAppContext) {
        // FakeRpc answers a method it doesn't know with `unknown_method`, as a PC before 0.7.2 does.
        let mut screen = screen(cx, FakeRpc::new());
        screen.begin();
        assert_eq!(text("mac_claude.problem"), OLD_PC);
        assert!(screen.opened().is_empty() && node("mac_claude.code").is_none());
        screen.click("mac_claude.cancel");
        assert!(!screen.dialog_open() && screen.cancels().is_empty());
    }

    #[gpui::test]
    fn each_start_error_shows_its_own_words_and_can_be_tried_again(cx: &mut TestAppContext) {
        let errors = [
            (
                ErrorCode::BadState,
                "Choose an account name of 1 to 60 characters",
            ),
            (
                ErrorCode::Unavailable,
                "Claude Code on your PC didn't give a sign-in link Tjommie recognises. Update Claude Code, or sign in on the PC instead.",
            ),
            (
                ErrorCode::Busy,
                "Another Claude sign-in for your PC is already open. Finish or cancel it, then try again.",
            ),
            (
                ErrorCode::NotInstalled,
                "Claude Code isn't installed on your PC. Install it there, then try again.",
            ),
            (
                ErrorCode::Busy,
                "Tjommie couldn't close an earlier Claude sign-in on your PC. Restart Tjommie there, then try again.",
            ),
            (ErrorCode::BadState, "Tjommie is stopping."),
            // Not an older PC: a PC without the method says `unknown_method` before it reads what was sent.
            (ErrorCode::BadParams, "Expected an account name"),
            (
                ErrorCode::Internal,
                "Folder protection stopped unexpectedly.",
            ),
        ];
        let mut answers: VecDeque<_> = errors
            .iter()
            .map(|(code, said)| refusal(*code, said))
            .collect();
        let rpc = pc().on::<method::AccountsStartRemoteClaudeSignIn>(move |_| {
            Err(answers.pop_front().unwrap())
        });
        let mut screen = screen(cx, rpc);
        screen.click(BUTTON);
        for (asked, (_, said)) in errors.iter().enumerate() {
            screen.click("mac_claude.start");
            draw(screen.cx);
            assert_eq!(text("mac_claude.problem"), *said);
            assert_eq!(screen.starts().len(), asked + 1);
            assert!(node("mac_claude.start").unwrap().enabled, "{said}");
        }
        assert!(screen.opened().is_empty() && screen.cancels().is_empty());
    }

    #[gpui::test]
    fn each_completion_error_leaves_the_dialog_in_the_right_state(cx: &mut TestAppContext) {
        const OPEN: bool = true;
        const OVER: bool = false;
        let errors = [
            (
                ErrorCode::BadState,
                "That doesn't look like the whole sign-in code. Copy all of it from the browser page, then paste it again.",
                OPEN,
            ),
            (
                ErrorCode::BadState,
                "That code is from a different sign-in. Use the code from the page Tjommie just opened, then paste it again.",
                OPEN,
            ),
            (
                ErrorCode::BadState,
                "Choose an account name of 1 to 60 characters",
                OPEN,
            ),
            (
                ErrorCode::Busy,
                "Tjommie is already checking that code. Wait a moment.",
                OPEN,
            ),
            (
                ErrorCode::BadParams,
                "Expected a sign-in code of at most 4096 characters",
                OPEN,
            ),
            (
                ErrorCode::BadState,
                "Claude didn't accept that code. Start the sign-in again to get a new one.",
                OVER,
            ),
            (
                ErrorCode::BadState,
                "Claude sign-in didn't finish on your PC. Try again, or sign in on the PC instead.",
                OVER,
            ),
            (
                ErrorCode::Expired,
                "That sign-in has ended or timed out. Start it again.",
                OVER,
            ),
            (
                ErrorCode::Unavailable,
                "Claude didn't say which account that was, so Tjommie didn't add it. Sign in on the PC instead.",
                OVER,
            ),
            (
                ErrorCode::Unavailable,
                "Tjommie couldn't check the other Claude accounts on your PC, so nothing was added. Try again.",
                OVER,
            ),
            (
                ErrorCode::Expired,
                "Claude took too long to finish signing in on your PC. Start the sign-in again.",
                OVER,
            ),
            (ErrorCode::BadState, "Tjommie is stopping.", OVER),
            (ErrorCode::BadState, "This connection is closed.", OVER),
            (
                ErrorCode::Internal,
                "Folder protection stopped unexpectedly.",
                OVER,
            ),
        ];
        let mut answers: VecDeque<_> = errors
            .iter()
            .map(|(code, said, _)| refusal(*code, said))
            .collect();
        let mut attempt = 0;
        let rpc = pc()
            .on::<method::AccountsStartRemoteClaudeSignIn>(move |_| {
                attempt += 1;
                Ok(started(&format!("try-{attempt}"), page()))
            })
            .on::<method::AccountsCompleteRemoteClaudeSignIn>(move |_| {
                Err(answers.pop_front().unwrap())
            });
        let mut screen = screen(cx, rpc);
        screen.begin();
        for (_, said, open) in errors {
            let attempt = format!("try-{}", screen.starts().len());
            screen.paste(CODE);
            assert_eq!(text("mac_claude.problem"), said);
            assert_eq!(
                screen.completes().last().unwrap()["attemptId"],
                attempt.as_str(),
                "{said}"
            );
            if open {
                assert!(screen.asks_for_the_code(), "{said}");
                assert!(
                    screen
                        .cancels()
                        .iter()
                        .all(|sent| sent["attemptId"] != attempt.as_str()),
                    "{said}"
                );
            } else {
                assert!(screen.offers_another(), "{said}");
                assert!(node("mac_claude.close").is_some(), "{said}");
                let starts = screen.starts().len();
                screen.click("mac_claude.again");
                draw(screen.cx);
                assert_eq!(screen.starts().len(), starts + 1, "{said}");
                assert!(screen.asks_for_the_code(), "{said}");
                assert!(node("mac_claude.problem").is_none(), "{said}");
            }
        }
    }

    /// An attempt Tjommie can't tell the state of is cancelled, so the next one isn't refused as busy.
    #[gpui::test]
    fn an_attempt_taken_as_over_is_cancelled_unless_the_pc_said_it_ended(cx: &mut TestAppContext) {
        let mut answers = VecDeque::from([
            refusal(ErrorCode::BadState, "A sentence from a later PC."),
            refusal(
                ErrorCode::Expired,
                "That sign-in has ended or timed out. Start it again.",
            ),
        ]);
        let rpc = pc().on::<method::AccountsCompleteRemoteClaudeSignIn>(move |_| {
            Err(answers.pop_front().unwrap())
        });
        let mut screen = screen(cx, rpc);
        screen.begin();
        screen.paste(CODE);
        assert_eq!(screen.cancels(), one("try-1"));
        screen.click("mac_claude.again");
        draw(screen.cx);
        screen.paste(CODE);
        assert!(screen.offers_another());
        screen.click("mac_claude.close");
        draw(screen.cx);
        assert_eq!(
            screen.cancels(),
            one("try-1"),
            "an expired attempt needs none"
        );
    }

    #[gpui::test]
    fn an_older_pc_found_out_at_the_code_is_told_to_update_too(cx: &mut TestAppContext) {
        let rpc = pc().on::<method::AccountsCompleteRemoteClaudeSignIn>(|_| {
            Err(refusal(ErrorCode::UnknownMethod, "unknown method"))
        });
        let mut screen = screen(cx, rpc);
        screen.begin();
        screen.paste(CODE);
        assert_eq!(text("mac_claude.problem"), OLD_PC);
        assert!(screen.offers_another());
    }

    #[gpui::test]
    fn a_lost_connection_ends_the_attempt_and_says_so_plainly(cx: &mut TestAppContext) {
        let rpc = pc().on::<method::AccountsCompleteRemoteClaudeSignIn>(|_| Err(dropped()));
        let mut screen = screen(cx, rpc);
        screen.begin();
        screen.paste(CODE);
        assert_eq!(text("mac_claude.problem"), LOST);
        assert!(screen.offers_another());
    }

    #[gpui::test]
    fn a_connection_lost_before_the_page_arrives_says_so_plainly(cx: &mut TestAppContext) {
        let rpc = pc().on::<method::AccountsStartRemoteClaudeSignIn>(|_| Err(dropped()));
        let mut screen = screen(cx, rpc);
        screen.begin();
        assert_eq!(text("mac_claude.problem"), LOST);
        assert!(node("mac_claude.start").unwrap().enabled);
    }

    #[gpui::test]
    fn a_refused_address_opens_nothing_cancels_and_says_so(cx: &mut TestAppContext) {
        let good = page();
        assert!(claude_sign_in_state(&good).is_some());
        let without = |name: &str| {
            let (base, query) = good.split_once('?').unwrap();
            let kept: Vec<&str> = query
                .split('&')
                .filter(|pair| !pair.starts_with(&format!("{name}=")))
                .collect();
            format!("{base}?{}", kept.join("&"))
        };
        let moved = |to: &str| good.replace("https://claude.com/cai/oauth/authorize", to);
        let bad = [
            ("not https", moved("http://claude.com/cai/oauth/authorize")),
            (
                "another scheme",
                moved("file://claude.com/cai/oauth/authorize"),
            ),
            (
                "wrong host",
                moved("https://example.test/cai/oauth/authorize"),
            ),
            (
                "lookalike host",
                moved("https://claude.com.example.test/cai/oauth/authorize"),
            ),
            (
                "userinfo before another host",
                moved("https://claude.com@example.test/cai/oauth/authorize"),
            ),
            (
                "userinfo",
                moved("https://someone@claude.com/cai/oauth/authorize"),
            ),
            ("port", moved("https://claude.com:8443/cai/oauth/authorize")),
            ("wrong path", moved("https://claude.com/cai/oauth/token")),
            ("missing state", without("state")),
            ("missing code_challenge", without("code_challenge")),
            ("missing redirect_uri", without("redirect_uri")),
            (
                "short link",
                "https://claude.ai/oauth/authorize?AbCd0123_-packed".to_owned(),
            ),
        ];
        let mut urls: VecDeque<String> = bad.iter().map(|(_, url)| url.clone()).collect();
        let rpc = pc().on::<method::AccountsStartRemoteClaudeSignIn>(move |_| {
            Ok(started("try-1", urls.pop_front().unwrap()))
        });
        let mut screen = screen(cx, rpc);
        for (asked, (kind, url)) in bad.iter().enumerate() {
            assert_ne!(url, &good, "{kind}");
            screen.begin();
            assert!(screen.opened().is_empty(), "{kind}");
            assert_eq!(screen.cancels().len(), asked + 1, "{kind}");
            assert_eq!(text("mac_claude.problem"), REFUSED, "{kind}");
            assert!(screen.offers_another(), "{kind}");
            assert!(node("mac_claude.reopen").is_none(), "{kind}");
            screen.click("mac_claude.close");
            assert_eq!(screen.cancels().len(), asked + 1, "{kind}: cancelled once");
        }
    }

    #[gpui::test]
    fn the_checked_page_can_be_opened_again(cx: &mut TestAppContext) {
        let mut screen = screen(cx, pc());
        screen.begin();
        assert_eq!(text("mac_claude.reopen"), "Open the page again");
        screen.click("mac_claude.reopen");
        assert_eq!(screen.opened(), [page(), page()]);
        assert_eq!(screen.starts().len(), 1, "the same attempt");
    }

    #[gpui::test]
    fn a_browser_that_wont_open_says_so_and_keeps_the_attempt(cx: &mut TestAppContext) {
        listen();
        let mut screen = screen(cx, pc());
        screen.cx.update(|_, cx| {
            cx.set_global(TestBrowser(Rc::new(|_| Err("pretend-opener-words".into()))));
        });
        screen.begin();
        {
            let heard = HEARD.lock().unwrap();
            assert!(
                heard
                    .iter()
                    .any(|line| line == "Accounts: the Claude sign-in page didn't open"),
                "a fixed line"
            );
            assert!(
                !heard
                    .iter()
                    .any(|line| line.contains("pretend-opener-words")),
                "never the opener's own words"
            );
        }
        assert_eq!(
            text("mac_claude.problem"),
            "Tjommie couldn't open your browser. Try Open the page again."
        );
        assert!(screen.asks_for_the_code() && node("mac_claude.reopen").is_some());
        assert!(screen.cancels().is_empty());
        screen
            .cx
            .update(|_, cx| cx.set_global(TestBrowser(Rc::new(|_| Ok(())))));
        screen.click("mac_claude.reopen");
        assert!(node("mac_claude.problem").is_none());
    }

    /// Every log line this test binary writes once this is on, so a test can search them.
    struct Heard;

    static HEARD: Mutex<Vec<String>> = Mutex::new(Vec::new());

    impl log::Log for Heard {
        fn enabled(&self, _: &log::Metadata<'_>) -> bool {
            true
        }

        fn log(&self, record: &log::Record<'_>) {
            HEARD.lock().unwrap().push(record.args().to_string());
        }

        fn flush(&self) {}
    }

    fn listen() {
        static ON: Once = Once::new();
        ON.call_once(|| {
            log::set_logger(&Heard).expect("no other logger in the desktop tests");
            log::set_max_level(log::LevelFilter::Trace);
        });
        log::info!("listening-canary");
        assert!(
            HEARD
                .lock()
                .unwrap()
                .iter()
                .any(|line| line == "listening-canary")
        );
    }

    /// The code is typed masked, emptied once used, and appears in nothing shown or logged, even when the PC's answers
    /// repeat it, whole or in part, and the cancel that follows fails with it too.
    #[gpui::test]
    fn the_code_is_never_shown_or_logged(cx: &mut TestAppContext) {
        listen();
        let mut answers = VecDeque::from([
            refusal(ErrorCode::BadParams, &format!("unreadable: {CODE}")),
            refusal(
                ErrorCode::BadState,
                "Claude didn't accept pretend-code-4417.",
            ),
        ]);
        let rpc = pc()
            .on::<method::AccountsCompleteRemoteClaudeSignIn>(move |_| {
                Err(answers.pop_front().unwrap())
            })
            .on::<method::AccountsCancelRemoteClaudeSignIn>(|_| {
                Err(refusal(
                    ErrorCode::Internal,
                    &format!("could not forget {CODE}"),
                ))
            });
        let mut screen = screen(cx, rpc);
        let shown = || format!("{:?}", crate::test_driver::nodes());
        screen.begin();
        for sent in 1..=2 {
            screen.click("mac_claude.code");
            screen.cx.simulate_input(CODE);
            draw(screen.cx);
            assert!(!shown().contains("pretend-code"), "typed masked");
            screen.click("mac_claude.connect");
            draw(screen.cx);
            assert_eq!(screen.completes().len(), sent);
            assert!(!shown().contains("pretend-code"));
            assert_eq!(
                text("mac_claude.problem"),
                "Your PC couldn't use that code. Start the sign-in again."
            );
            assert!(screen.offers_another());
            screen.click("mac_claude.again");
            draw(screen.cx);
            screen.click("mac_claude.connect");
            assert_eq!(screen.completes().len(), sent, "the field was emptied");
        }
        let heard = HEARD.lock().unwrap();
        assert!(
            !heard.iter().any(|line| line.contains("pretend-code")),
            "{heard:?}"
        );
    }

    /// The code's field is masked: what is in it can't be copied back out.
    #[gpui::test]
    fn the_code_cant_be_copied_out_of_its_field(cx: &mut TestAppContext) {
        let mut screen = screen(cx, pc());
        screen.begin();
        screen.click("mac_claude.code");
        screen.cx.simulate_input(CODE);
        draw(screen.cx);
        screen
            .cx
            .update(|_, cx| cx.write_to_clipboard(ClipboardItem::new_string("untouched".into())));
        screen.press(if cfg!(target_os = "macos") {
            "cmd-a cmd-c"
        } else {
            "ctrl-a ctrl-c"
        });
        let held = screen.cx.update(|_, cx| cx.read_from_clipboard());
        assert_eq!(
            held.and_then(|item| item.text()),
            Some("untouched".to_owned())
        );
    }

    #[gpui::test]
    fn refuses_a_code_that_is_too_long_without_sending_it(cx: &mut TestAppContext) {
        let mut screen = screen(cx, pc());
        screen.begin();
        screen.paste(&"a".repeat(4097));
        assert!(screen.completes().is_empty());
        assert_eq!(
            text("mac_claude.problem"),
            "That's too long to be a sign-in code. Copy just the code from the browser page, then paste it again."
        );
        screen.click("mac_claude.connect");
        assert!(screen.completes().is_empty(), "the field was emptied");
        screen.paste(&"a".repeat(4096));
        assert_eq!(screen.completes().len(), 1);
    }

    #[gpui::test]
    fn asks_only_with_a_name_of_1_to_60_characters(cx: &mut TestAppContext) {
        let rpc = pc().on::<method::AccountsStartRemoteClaudeSignIn>(|_| {
            Err(refusal(ErrorCode::Busy, "Wait."))
        });
        let mut screen = screen(cx, rpc);
        screen.click(BUTTON);
        screen.click("mac_claude.name");
        screen.press(if cfg!(target_os = "macos") {
            "cmd-a backspace"
        } else {
            "ctrl-a backspace"
        });
        screen.cx.simulate_input("   ");
        draw(screen.cx);
        screen.click("mac_claude.start");
        assert!(screen.starts().is_empty(), "off without a name");
        // A press on the pill took the focus. 31 of these are 62 UTF-16 units.
        screen.click("mac_claude.name");
        screen.press("end");
        screen.cx.simulate_input(&"𝔸".repeat(31));
        draw(screen.cx);
        assert_eq!(
            text("mac_claude.name_help"),
            "Choose an account name of 1 to 60 characters"
        );
        screen.click("mac_claude.start");
        assert!(screen.starts().is_empty(), "off with a name too long");
        screen.click("mac_claude.name");
        screen.press("end backspace");
        assert!(node("mac_claude.name_help").is_none());
        screen.click("mac_claude.start");
        draw(screen.cx);
        assert_eq!(screen.starts(), [json!({ "label": "𝔸".repeat(30) })]);
    }

    #[gpui::test]
    fn the_sign_in_from_this_mac_fits_the_window(cx: &mut TestAppContext) {
        let rpc = pc().on::<method::AccountsCompleteRemoteClaudeSignIn>(|_| {
            Err(refusal(ErrorCode::BadState, "That code is from a different sign-in. Use the code from the page Tjommie just opened, then paste it again."))
        });
        let mut screen = screen(cx, rpc);
        screen.click(BUTTON);
        dialog_fits(screen.cx, &["mac_claude.cancel", "mac_claude.start"]);
        screen.click("mac_claude.start");
        draw(screen.cx);
        screen.paste(CODE);
        dialog_fits_with_problem(
            screen.cx,
            "mac_claude.problem",
            &["mac_claude.cancel", "mac_claude.connect"],
        );
    }
}
