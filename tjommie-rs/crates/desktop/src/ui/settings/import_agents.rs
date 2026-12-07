//! Import agents onto an account: from another of your accounts (copies of its agents), with the copy rule Paseo's
//! import shares: the name kept (" (<account>)" added when taken), the instructions kept, the model kept when the new
//! provider lists it, else that provider's default.

use gpui::{
    App, AppContext as _, IntoElement as _, ParentElement as _, SharedString, Styled as _, Window,
    div,
};
use gpui_kit::component::WindowExt as _;
use protocol::accounts::AccountInfo;
use protocol::model::{Bot, BotColor, BotInput, BotShape, ModelInfo, Provider};
use protocol::wire::{ProviderParams, method};

use crate::guard::guarded_async;
use crate::model::labels::error_text;
use crate::ui::fields::problem;
use crate::ui::primitives::button::{Pill, PillVariant};
use crate::ui::primitives::dialog::{self, title};
use crate::ui::store;
use crate::ui::style::{TypeExt as _, hsla, palette, r, theme};

/// The default model of `provider` when its list says none: Claude's alias, else the first listed.
fn default_model(provider: Provider, models: &[ModelInfo]) -> String {
    models
        .iter()
        .find(|model| model.is_default)
        .or_else(|| models.first())
        .map(|model| model.id.clone())
        .unwrap_or_else(|| match provider {
            Provider::Claude => "sonnet".to_owned(),
            Provider::Codex | Provider::Antigravity | Provider::OpenCode => String::new(),
        })
}

/// An agent name's longest, in characters (the daemon's limit).
const NAME_MAX: usize = 40;

/// `name`, or when it's taken (lowercase, as the daemon compares) `name (label)`, then `name (label 2)` and on, cut so
/// the whole stays within the daemon's 40 characters with the suffix kept.
fn unique_name(name: &str, label: &str, taken: &[String]) -> String {
    let name: String = name.trim().chars().take(NAME_MAX).collect();
    if !taken.contains(&name.to_lowercase()) {
        return name;
    }
    let label: String = label.trim().chars().take(NAME_MAX / 2).collect();
    (1..)
        .map(|n| {
            let suffix = if n == 1 {
                format!(" ({label})")
            } else {
                format!(" ({label} {n})")
            };
            let room = NAME_MAX.saturating_sub(suffix.chars().count());
            let base: String = name.chars().take(room).collect();
            format!("{}{suffix}", base.trim_end())
        })
        .find(|candidate| !taken.contains(&candidate.to_lowercase()))
        .unwrap_or(name)
}

/// One copy onto `target`: see the module's rule. `taken` holds every agent name already in use (lowercase).
pub fn copy_input(
    name: &str,
    look: (BotColor, BotShape),
    instructions: &str,
    from: (Provider, &str),
    target: &AccountInfo,
    target_models: &[ModelInfo],
    taken: &[String],
) -> BotInput {
    let name = unique_name(name, &target.label, taken);
    let (provider, model) = from;
    // Kept when the target lists it, or when the target's provider is the same and lists nothing to check against.
    let listed = target_models.iter().any(|listed| listed.id == model);
    let model = if listed || (provider == target.provider && target_models.is_empty()) {
        model.to_owned()
    } else {
        default_model(target.provider, target_models)
    };
    let (color, shape) = look;
    BotInput {
        name,
        color,
        shape,
        instructions: instructions.to_owned(),
        provider: target.provider,
        model,
        account_id: Some(Some(target.id.clone())),
        autonomy: None,
        project_folder: None,
        browser: None,
        can_message: None,
    }
}

/// Makes `inputs` one after another; the first refusal stops there and is returned with how many were made.
pub fn create_all(
    inputs: Vec<BotInput>,
    cx: &mut App,
    done: impl FnOnce(usize, Option<String>, &mut App) + 'static,
) {
    let calls: Vec<_> = inputs
        .into_iter()
        .map(|input| store::request::<method::BotsCreate>(cx, input))
        .collect();
    cx.spawn(async move |cx| {
        guarded_async("import agents", async move {
            let mut made = 0;
            let mut failed = None;
            for call in calls {
                match call.await {
                    Ok(_) => made += 1,
                    Err(error) => {
                        failed = Some(error_text(&error));
                        break;
                    }
                }
            }
            cx.update(|cx| done(made, failed, cx));
        })
        .await;
    })
    .detach();
}

/// The names in use, lowercase.
pub fn taken_names(cx: &App) -> Vec<String> {
    store::state(cx)
        .bots
        .iter()
        .map(|bot| bot.name.to_lowercase())
        .collect()
}

/// The target provider's models, then `then`.
pub fn with_models(
    provider: Provider,
    cx: &mut App,
    then: impl FnOnce(Vec<ModelInfo>, &mut App) + 'static,
) {
    let listed = store::request::<method::ModelsList>(cx, ProviderParams { provider });
    cx.spawn(async move |cx| {
        guarded_async("list the models for an import", async move {
            let models = listed.await.unwrap_or_default();
            cx.update(|cx| then(models, cx));
        })
        .await;
    })
    .detach();
}

struct Importing {
    from: Option<String>,
    chosen: Vec<String>,
    busy: bool,
    problem: Option<SharedString>,
}

/// Opens Import agents for `account_id`: choose another account, then its agents.
pub fn open(account_id: &str, window: &mut Window, cx: &mut App) {
    let Some(target) = store::state(cx)
        .accounts
        .clone()
        .unwrap_or_default()
        .into_iter()
        .find(|account| account.id == account_id)
    else {
        return;
    };
    let form = cx.new(|_| Importing {
        from: None,
        chosen: Vec::new(),
        busy: false,
        problem: None,
    });
    let handle = window.window_handle();
    dialog::open_dialog(window, cx, move |surface, window, cx| {
        let theme = theme(cx);
        let colors = palette(cx);
        let state = form.read(cx);
        let (from, chosen, busy, failed) = (
            state.from.clone(),
            state.chosen.clone(),
            state.busy,
            state.problem.clone(),
        );
        let app_state = store::state(cx);
        let others: Vec<AccountInfo> = app_state
            .accounts
            .clone()
            .unwrap_or_default()
            .into_iter()
            .filter(|account| account.id != target.id)
            .collect();
        let label = |text: &'static str| {
            div()
                .pt(r(theme.space.s12))
                .pb(r(theme.space.s4))
                .type_style(&theme.typography.desktop.label)
                .text_color(hsla(colors.text.tertiary))
                .child(text)
        };
        let sources = others.iter().map(|account| {
            let (form, id) = (form.clone(), account.id.clone());
            Pill::new(format!("import.from.{}", account.id), account.label.clone())
                .small()
                .variant(if from.as_deref() == Some(account.id.as_str()) {
                    PillVariant::Primary
                } else {
                    PillVariant::Grey
                })
                .on_press(move |_, cx| {
                    form.update(cx, |form, cx| {
                        form.from = Some(id.clone());
                        form.chosen.clear();
                        cx.notify();
                    })
                })
                .into_any_element()
        });
        let agents: Vec<Bot> = from
            .as_ref()
            .map(|from| {
                app_state
                    .bots
                    .iter()
                    .filter(|bot| {
                        bot.account_id.clone().flatten().as_deref() == Some(from.as_str())
                    })
                    .cloned()
                    .collect()
            })
            .unwrap_or_default();
        let rows = agents.iter().map(|bot| {
            let (form, id) = (form.clone(), bot.id.clone());
            let on = chosen.contains(&bot.id);
            Pill::new(format!("import.agent.{}", bot.id), bot.name.clone())
                .small()
                .variant(if on {
                    PillVariant::Primary
                } else {
                    PillVariant::Grey
                })
                .on_press(move |_, cx| {
                    form.update(cx, |form, cx| {
                        if let Some(at) = form.chosen.iter().position(|chosen| *chosen == id) {
                            form.chosen.remove(at);
                        } else {
                            form.chosen.push(id.clone());
                        }
                        cx.notify();
                    })
                })
                .into_any_element()
        });
        let go = {
            let (form, target, agents) = (form.clone(), target.clone(), agents.clone());
            let count = chosen.len();
            Pill::new(
                "import.go",
                if count == 1 {
                    "Copy 1 agent".to_owned()
                } else {
                    format!("Copy {count} agents")
                },
            )
            .variant(PillVariant::Primary)
            .disabled(busy || count == 0)
            .on_press(move |_, cx| {
                let picked: Vec<Bot> = agents
                    .iter()
                    .filter(|bot| form.read(cx).chosen.contains(&bot.id))
                    .cloned()
                    .collect();
                let (form, target) = (form.clone(), target.clone());
                form.update(cx, |form, cx| {
                    form.busy = true;
                    form.problem = None;
                    cx.notify();
                });
                with_models(target.provider, cx, move |models, cx| {
                    let taken = taken_names(cx);
                    let inputs = picked
                        .iter()
                        .map(|bot| {
                            copy_input(
                                &bot.name,
                                (bot.color, bot.shape),
                                &bot.instructions,
                                (bot.provider, &bot.model),
                                &target,
                                &models,
                                &taken,
                            )
                        })
                        .collect();
                    // What was made before a refusal is unticked, so trying again doesn't make it twice.
                    let ids: Vec<String> = picked.iter().map(|each| each.id.clone()).collect();
                    create_all(inputs, cx, move |made, failed, cx| match failed {
                        None => {
                            let _ = handle.update(cx, |_, window, cx| window.close_dialog(cx));
                        }
                        Some(why) => form.update(cx, |form, cx| {
                            form.busy = false;
                            form.chosen
                                .retain(|id| !ids.iter().take(made).any(|done| done == id));
                            form.problem = Some(why.into());
                            cx.notify();
                        }),
                    });
                });
            })
        };
        let row = |children: Vec<gpui::AnyElement>| {
            div()
                .flex()
                .flex_wrap()
                .gap(r(theme.space.s6))
                .children(children)
        };
        surface
            .w(window.rem_size() * 30.)
            .title(title(format!("Import agents onto {}", target.label), cx))
            .on_ok(|_, _, _| false)
            .child(label("From"))
            .child(row(sources.collect()))
            .child(label("Agents"))
            .child(if from.is_none() {
                div()
                    .type_style(&theme.typography.desktop.small)
                    .text_color(hsla(colors.text.secondary))
                    .child("Choose an account to copy from.")
                    .into_any_element()
            } else if agents.is_empty() {
                div()
                    .type_style(&theme.typography.desktop.small)
                    .text_color(hsla(colors.text.secondary))
                    .child("That account has no agents.")
                    .into_any_element()
            } else {
                row(rows.collect()).into_any_element()
            })
            .problem(failed.map(|why| problem("import.problem", why, cx)))
            .footer(
                div()
                    .flex()
                    .justify_end()
                    .gap(r(theme.space.s8))
                    .child(
                        Pill::new("dialog.cancel", "Cancel")
                            .on_press(|window, cx| window.close_dialog(cx)),
                    )
                    .child(go),
            )
    });
}

#[cfg(test)]
mod tests {
    use super::unique_name;

    fn taken(names: &[&str]) -> Vec<String> {
        names.iter().map(|name| name.to_lowercase()).collect()
    }

    #[test]
    fn a_free_name_is_kept() {
        assert_eq!(
            unique_name(" Scout ", "Work", &taken(&["Reviewer"])),
            "Scout"
        );
    }

    #[test]
    fn a_taken_name_gets_the_account_then_a_number() {
        assert_eq!(
            unique_name("Scout", "Work", &taken(&["scout"])),
            "Scout (Work)"
        );
        assert_eq!(
            unique_name("Scout", "Work", &taken(&["Scout", "Scout (Work)"])),
            "Scout (Work 2)"
        );
    }

    #[test]
    fn a_long_name_keeps_room_for_its_suffix() {
        let long = "A".repeat(40);
        let name = unique_name(&long, "Work", &taken(&[&long]));
        assert_eq!(name.chars().count(), 40, "{name}");
        assert!(name.ends_with(" (Work)"), "{name}");
        let label = "L".repeat(60);
        let name = unique_name(&long, &label, &taken(&[&long]));
        assert!(name.chars().count() <= 40, "{name}");
        assert_ne!(name.to_lowercase(), long.to_lowercase());
    }
}
