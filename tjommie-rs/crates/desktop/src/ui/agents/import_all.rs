//! Import all, on the Agents tab (many-agents plan, task 5): every Paseo profile onto its matching account, after a
//! preview. Agents remember the profile they came from, so importing again updates them instead of copying.

use std::collections::{HashMap, HashSet};

use protocol::accounts::AccountInfo;
use protocol::bot_details::{BotDetails, Effort};
use protocol::model::{Autonomy, Bot, BotColor, BotInput, BotPatch, BotShape, ModelInfo, Provider};
use protocol::project_chat::PaseoProfile;

use crate::model::labels::clamp_effort;
use crate::ui::settings::import_agents::copy_input;
use crate::ui::settings::import_paseo::{family, role, tjommie_provider};

/// What importing one profile does.
#[derive(Debug, Clone, PartialEq)]
pub enum ImportStep {
    /// A new agent on `account_id`; `details.bot_id` is filled once it is made.
    Create {
        account_id: String,
        input: BotInput,
        description: String,
        details: BotDetails,
    },
    /// An agent already imported (or copied earlier with the same rules): its rules, model and autonomy follow the
    /// profile; its name stays.
    Update {
        bot_id: String,
        account_id: String,
        patch: BotPatch,
        description: String,
        details: BotDetails,
    },
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct ImportPlan {
    pub steps: Vec<ImportStep>,
    /// Profiles whose provider has no account here.
    pub skipped: usize,
}

const COLOURS: [BotColor; 6] = [
    BotColor::Orange,
    BotColor::Teal,
    BotColor::Purple,
    BotColor::Green,
    BotColor::Blue,
    BotColor::Amber,
];

/// The account a profile goes onto: a Kuumba or ShelfTech Claude profile onto the Claude account named for its family,
/// anything else onto its provider's default account; `None` when the provider has no account.
pub fn account_for<'a>(
    profile: &PaseoProfile,
    accounts: &'a [AccountInfo],
) -> Option<&'a AccountInfo> {
    let provider = tjommie_provider(&profile.provider)?;
    let mine: Vec<&AccountInfo> = accounts
        .iter()
        .filter(|account| account.provider == provider)
        .collect();
    let named = match (provider, family(&profile.name), profile.provider.as_str()) {
        (Provider::Claude, _, "claude-shelftech") | (Provider::Claude, "ShelfTech", _) => {
            Some("shelftech")
        }
        (Provider::Claude, "Kuumba", _) => Some("kuumba"),
        _ => None,
    };
    named
        .and_then(|word| {
            mine.iter()
                .find(|account| account.label.to_lowercase().contains(word))
        })
        .or_else(|| mine.iter().find(|account| account.is_default))
        .or_else(|| mine.first())
        .copied()
}

/// Paseo's thinking option as a level the provider takes.
pub fn effort_of(thinking: &str, provider: Provider) -> Option<Effort> {
    let effort = match thinking.trim().to_lowercase().as_str() {
        "low" => Effort::Low,
        "medium" => Effort::Medium,
        "high" => Effort::High,
        "xhigh" => Effort::Xhigh,
        "max" => Effort::Max,
        _ => return None,
    };
    clamp_effort(Some(effort), provider)
}

/// Paseo's `plan` mode asks first; anything else works in its own folder. An import never gives Full autonomy.
pub fn autonomy_of(mode: &str) -> Autonomy {
    if mode.trim() == "plan" {
        Autonomy::Ask
    } else {
        Autonomy::Folder
    }
}

/// The first sentence of the notes' first line that reads as a sentence (one with a lowercase letter), at most 120
/// characters.
pub fn description_of(notes: &str) -> String {
    let line = notes
        .lines()
        .map(str::trim)
        .find(|line| line.chars().any(char::is_lowercase))
        .unwrap_or_default();
    let mut sentence = String::new();
    let mut chars = line.chars().peekable();
    while let Some(c) = chars.next() {
        sentence.push(c);
        if matches!(c, '.' | '!' | '?') && chars.peek().is_none_or(|next| next.is_whitespace()) {
            break;
        }
    }
    sentence.chars().take(120).collect()
}

/// The account an agent runs on: its own, else its provider's default.
fn bot_account(bot: &Bot, accounts: &[AccountInfo]) -> Option<String> {
    bot.effective_account_id
        .clone()
        .flatten()
        .or_else(|| bot.account_id.clone().flatten())
        .or_else(|| {
            accounts
                .iter()
                .find(|account| account.provider == bot.provider && account.is_default)
                .map(|account| account.id.clone())
        })
}

/// What Import all will do: per profile, update the agent made from it (by its Paseo id, or one on the same account
/// with the same rules from an earlier import), else make one.
pub fn plan_import(
    profiles: &[PaseoProfile],
    accounts: &[AccountInfo],
    bots: &[Bot],
    details: &[BotDetails],
    models: &HashMap<Provider, Vec<ModelInfo>>,
) -> ImportPlan {
    let mut plan = ImportPlan::default();
    let mut taken: Vec<String> = bots.iter().map(|bot| bot.name.to_lowercase()).collect();
    let mut matched: HashSet<String> = HashSet::new();
    let origin = |bot_id: &str| {
        details
            .iter()
            .find(|each| each.bot_id == bot_id)
            .and_then(|each| each.paseo_id.clone())
    };
    for profile in profiles {
        let Some(account) = account_for(profile, accounts) else {
            plan.skipped += 1;
            continue;
        };
        let provider = account.provider;
        let notes = profile.notes.trim();
        let listed = models.get(&provider).map(Vec::as_slice).unwrap_or(&[]);
        let input = copy_input(
            &role(&profile.name),
            (
                COLOURS
                    .get(plan.steps.len() % COLOURS.len())
                    .copied()
                    .unwrap_or(BotColor::Blue),
                BotShape::Circle,
            ),
            notes,
            (
                tjommie_provider(&profile.provider).unwrap_or(provider),
                &profile.model,
            ),
            account,
            listed,
            &taken,
        );
        let autonomy = autonomy_of(&profile.mode);
        let description = description_of(notes);
        let existing = bots
            .iter()
            .find(|bot| origin(&bot.id).as_deref() == Some(profile.id.as_str()))
            .or_else(|| {
                bots.iter().find(|bot| {
                    !notes.is_empty()
                        && !matched.contains(&bot.id)
                        && origin(&bot.id).is_none()
                        && bot.instructions.trim() == notes
                        && bot_account(bot, accounts).as_deref() == Some(account.id.as_str())
                })
            });
        let made = BotDetails {
            bot_id: existing.map(|bot| bot.id.clone()).unwrap_or_default(),
            effort: effort_of(&profile.thinking, provider),
            paseo_id: Some(profile.id.clone()),
        };
        match existing {
            Some(bot) => {
                matched.insert(bot.id.clone());
                plan.steps.push(ImportStep::Update {
                    bot_id: bot.id.clone(),
                    account_id: account.id.clone(),
                    patch: BotPatch {
                        instructions: Some(notes.to_owned()),
                        model: Some(input.model.clone()),
                        autonomy: Some(autonomy),
                        ..BotPatch::default()
                    },
                    description,
                    details: made,
                });
            }
            None => {
                taken.push(input.name.to_lowercase());
                plan.steps.push(ImportStep::Create {
                    account_id: account.id.clone(),
                    input: BotInput {
                        autonomy: Some(autonomy),
                        ..input
                    },
                    description,
                    details: made,
                });
            }
        }
    }
    plan
}

// ---- the dialog ----

use futures::FutureExt as _;
use gpui::{
    App, AppContext as _, Entity, IntoElement as _, ParentElement as _, SharedString,
    StatefulInteractiveElement as _, Styled as _, Window, div,
};
use gpui_kit::component::WindowExt as _;
use protocol::project_chat::SetDescription;
use protocol::wire::{BotsUpdate, Empty, ProviderParams, method};

use crate::guard::guarded_async;
use crate::model::connection::RequestError;
use crate::model::labels::error_text;
use crate::semantic::SemanticExt as _;
use crate::ui::fields::problem;
use crate::ui::primitives::button::{Pill, PillVariant};
use crate::ui::primitives::dialog::{self, title};
use crate::ui::store;
use crate::ui::style::{TypeExt as _, hsla, palette, r, theme};

struct Importing {
    /// `None` while Paseo and the models are read.
    plan: Option<ImportPlan>,
    /// What the plan is made from, kept to plan again after a refusal.
    profiles: Vec<PaseoProfile>,
    models: HashMap<Provider, Vec<ModelInfo>>,
    busy: bool,
    done: usize,
    problem: Option<SharedString>,
}

/// Opens Import all: reads Paseo's profiles and each account provider's models, then shows the plan.
pub fn open(window: &mut Window, cx: &mut App) {
    let form = cx.new(|_| Importing {
        plan: None,
        profiles: Vec::new(),
        models: HashMap::new(),
        busy: false,
        done: 0,
        problem: None,
    });
    let state = store::state(cx);
    let accounts = state.accounts.clone().unwrap_or_default();
    let mut providers: Vec<Provider> = accounts.iter().map(|account| account.provider).collect();
    providers.sort_by_key(|provider| *provider as u8);
    providers.dedup();
    let profiles = store::request::<method::PaseoProfiles>(cx, Empty {});
    let listed: Vec<_> = providers
        .iter()
        .map(|provider| {
            let provider = *provider;
            store::request::<method::ModelsList>(cx, ProviderParams { provider })
                .map(move |models| (provider, models.unwrap_or_default()))
        })
        .collect();
    {
        let form = form.clone();
        cx.spawn(async move |cx| {
            guarded_async("plan Import all", async move {
                let profiles = profiles.await.unwrap_or_default();
                let models: HashMap<Provider, Vec<ModelInfo>> = futures::future::join_all(listed)
                    .await
                    .into_iter()
                    .collect();
                cx.update(|cx| {
                    form.update(cx, |form, _| {
                        form.profiles = profiles;
                        form.models = models;
                    });
                    replan(&form, cx);
                });
            })
            .await;
        })
        .detach();
    }
    let handle = window.window_handle();
    dialog::open_dialog(window, cx, move |surface, window, cx| {
        let theme = theme(cx);
        let colors = palette(cx);
        let state = form.read(cx);
        let (busy, done, failed) = (state.busy, state.done, state.problem.clone());
        let plan = state.plan.clone();
        let note = |id: String, text: String| {
            div()
                .semantic(id, gpui::Role::Paragraph)
                .aria_label(SharedString::from(text.clone()))
                .type_style(&theme.typography.desktop.small)
                .text_color(hsla(colors.text.secondary))
                .child(text)
        };
        let accounts = store::state(cx).accounts.clone().unwrap_or_default();
        let body = match &plan {
            None => note(
                "import_all.loading".into(),
                "Reading Paseo's agents…".into(),
            )
            .into_any_element(),
            Some(plan) if plan.steps.is_empty() && plan.skipped == 0 => note(
                "import_all.none".into(),
                "No Paseo agents found on this computer.".into(),
            )
            .into_any_element(),
            Some(plan) => {
                let mut order: Vec<String> = Vec::new();
                for step in &plan.steps {
                    let id = step_account(step).to_owned();
                    if !order.contains(&id) {
                        order.push(id);
                    }
                }
                let rows = order.into_iter().map(|id| {
                    let label = accounts
                        .iter()
                        .find(|account| account.id == id)
                        .map_or(id.clone(), |account| account.label.clone());
                    let mine = plan.steps.iter().filter(|step| step_account(step) == id);
                    let (new, updated) = mine.fold((0, 0), |(new, updated), step| match step {
                        ImportStep::Create { .. } => (new + 1, updated),
                        ImportStep::Update { .. } => (new, updated + 1),
                    });
                    let agents = if new + updated == 1 {
                        "agent"
                    } else {
                        "agents"
                    };
                    note(
                        format!("import_all.account.{id}"),
                        format!(
                            "{label}: {} {agents} — {new} new, {updated} updated",
                            new + updated
                        ),
                    )
                });
                let skipped = (plan.skipped > 0).then(|| {
                    let (count, has) = if plan.skipped == 1 {
                        ("1 profile".to_owned(), "has")
                    } else {
                        (format!("{} profiles", plan.skipped), "have")
                    };
                    note(
                        "import_all.skipped".into(),
                        format!(
                            "{count} {has} no matching account. Add one in Settings, Accounts."
                        ),
                    )
                });
                let progress = busy.then(|| {
                    note(
                        "import_all.progress".into(),
                        format!(
                            "Importing {} of {}…",
                            (done + 1).min(plan.steps.len()),
                            plan.steps.len()
                        ),
                    )
                });
                div()
                    .flex()
                    .flex_col()
                    .gap(r(theme.space.s8))
                    .child(note(
                        "import_all.intro".into(),
                        "Each Paseo agent goes onto its matching account with its rules, model, thinking level \
                         and a description. Agents imported before are updated, not copied. Paseo isn't changed."
                            .into(),
                    ))
                    .children(rows)
                    .children(skipped)
                    .children(progress)
                    .into_any_element()
            }
        };
        let count = plan.as_ref().map_or(0, |plan| plan.steps.len());
        let go = {
            let form = form.clone();
            Pill::new(
                "import_all.go",
                if count == 1 {
                    "Import 1 agent".to_owned()
                } else {
                    format!("Import {count} agents")
                },
            )
            .variant(PillVariant::Primary)
            .disabled(busy || count == 0)
            .on_press(move |_, cx| run(form.clone(), handle, cx))
        };
        surface
            .w(window.rem_size() * 32.)
            .title(title("Import all from Paseo", cx))
            .on_ok(|_, _, _| false)
            .child(body)
            .problem(failed.map(|why| problem("import_all.problem", why, cx)))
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

/// Plans from what Tjommie has now: after a refusal, the agents already made are updated, not made again.
fn replan(form: &Entity<Importing>, cx: &mut App) {
    let state = store::state(cx);
    let (accounts, bots, details) = (
        state.accounts.clone().unwrap_or_default(),
        state.bots.clone(),
        state.bot_details.clone().unwrap_or_default(),
    );
    form.update(cx, |form, cx| {
        form.plan = Some(plan_import(
            &form.profiles,
            &accounts,
            &bots,
            &details,
            &form.models,
        ));
        cx.notify();
    });
}

fn step_account(step: &ImportStep) -> &str {
    match step {
        ImportStep::Create { account_id, .. } | ImportStep::Update { account_id, .. } => account_id,
    }
}

/// Saves one agent's description (when there is one) and details, then keeps them in the store.
async fn finish_agent(
    bot_id: String,
    description: String,
    details: BotDetails,
    cx: &mut gpui::AsyncApp,
) -> Result<(), RequestError> {
    let details = BotDetails {
        bot_id: bot_id.clone(),
        ..details
    };
    let calls = cx.update(|cx| {
        let text = (!description.is_empty()).then(|| {
            store::request::<method::BotsSetDescription>(
                cx,
                SetDescription {
                    bot_id: bot_id.clone(),
                    text: description.clone(),
                },
            )
        });
        (
            text,
            store::request::<method::BotsSetDetails>(cx, details.clone()),
        )
    });
    if let Some(call) = calls.0 {
        call.await?;
    }
    calls.1.await?;
    cx.update(|cx| crate::ui::bots::form::remember_details(cx, (description, details)));
    Ok(())
}

/// Runs the plan one agent at a time; the first refusal stops it and stays in the dialog (running it again is safe).
fn run(form: Entity<Importing>, handle: gpui::AnyWindowHandle, cx: &mut App) {
    let Some(plan) = form.read(cx).plan.clone() else {
        return;
    };
    form.update(cx, |form, cx| {
        form.busy = true;
        form.done = 0;
        form.problem = None;
        cx.notify();
    });
    cx.spawn(async move |cx| {
        guarded_async("Import all", async move {
            for step in plan.steps {
                let outcome: Result<(), RequestError> = async {
                    match step {
                        ImportStep::Create {
                            input,
                            description,
                            details,
                            ..
                        } => {
                            let call =
                                cx.update(|cx| store::request::<method::BotsCreate>(cx, input));
                            let bot = call.await?;
                            cx.update(|cx| {
                                store::update(cx, |state| {
                                    crate::model::state::apply_event(
                                        state,
                                        &protocol::wire::Event::BotUpdated(bot.clone()),
                                    )
                                })
                            });
                            finish_agent(bot.id, description, details, cx).await
                        }
                        ImportStep::Update {
                            bot_id,
                            patch,
                            description,
                            details,
                            ..
                        } => {
                            let call = cx.update(|cx| {
                                store::request::<method::BotsUpdate>(
                                    cx,
                                    BotsUpdate {
                                        id: bot_id.clone(),
                                        patch,
                                    },
                                )
                            });
                            call.await?;
                            finish_agent(bot_id, description, details, cx).await
                        }
                    }
                }
                .await;
                if let Err(error) = outcome {
                    cx.update(|cx| {
                        form.update(cx, |form, cx| {
                            form.busy = false;
                            form.problem = Some(error_text(&error).into());
                            cx.notify();
                        });
                        replan(&form, cx);
                    });
                    return;
                }
                cx.update(|cx| {
                    form.update(cx, |form, cx| {
                        form.done += 1;
                        cx.notify();
                    })
                });
            }
            cx.update(|cx| {
                let _ = handle.update(cx, |_, window, cx| window.close_dialog(cx));
            });
        })
        .await;
    })
    .detach();
}

#[cfg(test)]
mod tests {
    use std::collections::HashMap;

    use protocol::accounts::AccountInfo;
    use protocol::bot_details::{BotDetails, Effort};
    use protocol::model::{Autonomy, Bot, BotState, Provider};
    use protocol::project_chat::PaseoProfile;

    use super::*;
    use crate::ui::testing::bot;

    fn account(id: &str, provider: &str, label: &str, default: bool) -> AccountInfo {
        serde_json::from_value(serde_json::json!({
            "id": id, "provider": provider, "label": label, "kind": "subscription", "isDefault": default,
            "isFallback": false, "spendingCapUsd": null, "createdAt": "2026-12-01T00:00:00Z",
            "hasCredential": true, "setup": null, "limits": [], "signIn": null,
            "spending": { "knownUsd": 0.0, "unknownRows": 0, "capUsd": null, "blocked": false }
        }))
        .unwrap()
    }

    fn profile(id: &str, name: &str, provider: &str, notes: &str) -> PaseoProfile {
        PaseoProfile {
            id: id.into(),
            name: name.into(),
            provider: provider.into(),
            model: "claude-opus-5-5".into(),
            notes: notes.into(),
            mode: "auto".into(),
            thinking: "high".into(),
        }
    }

    fn on(id: &str, account: &str, instructions: &str) -> Bot {
        let mut made = bot(id, id, BotState::Idle);
        made.account_id = Some(Some(account.into()));
        made.instructions = instructions.into();
        made
    }

    fn accounts() -> Vec<AccountInfo> {
        vec![
            account("k", "claude", "Claude Kuumba", true),
            account("s", "claude", "Claude Shelftech", false),
        ]
    }

    #[test]
    fn kuumba_and_shelftech_go_to_their_accounts() {
        let accounts = accounts();
        let to = |name: &str, provider: &str| {
            account_for(&profile("p", name, provider, ""), &accounts)
                .map(|account| account.id.clone())
        };
        assert_eq!(to("Kuumba - Small Worker", "claude").as_deref(), Some("k"));
        assert_eq!(
            to("ShelfTech - Small Worker", "claude-shelftech").as_deref(),
            Some("s")
        );
        assert_eq!(
            to("General - Writer", "claude").as_deref(),
            Some("k"),
            "the default"
        );
        assert_eq!(to("Lead Developer", "codex"), None, "no Codex account");
    }

    #[test]
    fn profiles_without_an_account_are_counted() {
        let plan = plan_import(
            &[profile("x", "Lead Developer", "codex", "Lead.")],
            &accounts(),
            &[],
            &[],
            &HashMap::new(),
        );
        assert_eq!(plan.skipped, 1);
        assert!(plan.steps.is_empty());
    }

    #[test]
    fn an_imported_agent_matches_by_its_paseo_id() {
        let details = BotDetails {
            bot_id: "b1".into(),
            effort: None,
            paseo_id: Some("p1".into()),
        };
        let plan = plan_import(
            &[profile(
                "p1",
                "Kuumba - Small Worker",
                "claude",
                "New rules.",
            )],
            &accounts(),
            &[on("b1", "k", "Old rules.")],
            &[details],
            &HashMap::new(),
        );
        assert!(
            matches!(&plan.steps[..], [ImportStep::Update { bot_id, patch, .. }] if bot_id == "b1" && patch.instructions.as_deref() == Some("New rules.") && patch.name.is_none()),
            "{:?}",
            plan.steps
        );
    }

    #[test]
    fn an_earlier_import_is_adopted_by_its_instructions() {
        let plan = plan_import(
            &[profile(
                "p1",
                "Kuumba - Small Worker",
                "claude",
                "  Small edits.  ",
            )],
            &accounts(),
            &[on("b2", "k", "Small edits.")],
            &[],
            &HashMap::new(),
        );
        assert!(
            matches!(&plan.steps[..], [ImportStep::Update { bot_id, details, .. }] if bot_id == "b2" && details.paseo_id.as_deref() == Some("p1")),
            "{:?}",
            plan.steps
        );
    }

    #[test]
    fn importing_twice_updates_instead_of_copying() {
        let profiles = [
            profile("p1", "Kuumba - Small Worker", "claude", "Small."),
            profile(
                "p2",
                "ShelfTech - Small Worker",
                "claude-shelftech",
                "Small, ShelfTech.",
            ),
        ];
        let first = plan_import(&profiles, &accounts(), &[], &[], &HashMap::new());
        assert_eq!(first.steps.len(), 2);
        let (mut bots, mut details) = (Vec::new(), Vec::new());
        for (n, step) in first.steps.iter().enumerate() {
            let ImportStep::Create {
                account_id,
                input,
                details: made,
                ..
            } = step
            else {
                panic!("{step:?}");
            };
            let id = format!("n{n}");
            bots.push(on(&id, account_id, &input.instructions));
            details.push(BotDetails {
                bot_id: id,
                ..made.clone()
            });
        }
        let again = plan_import(&profiles, &accounts(), &bots, &details, &HashMap::new());
        assert!(
            again
                .steps
                .iter()
                .all(|step| matches!(step, ImportStep::Update { .. })),
            "{:?}",
            again.steps
        );
    }

    #[test]
    fn mode_thinking_and_description_carry_over() {
        assert_eq!(autonomy_of("plan"), Autonomy::Ask);
        assert_eq!(autonomy_of("auto"), Autonomy::Folder);
        assert_eq!(effort_of("xhigh", Provider::Claude), Some(Effort::Xhigh));
        assert_eq!(effort_of("max", Provider::Codex), Some(Effort::Xhigh));
        assert_eq!(effort_of("default", Provider::Claude), None);
        assert_eq!(effort_of("high", Provider::OpenCode), None);
        assert_eq!(
            description_of(
                "KUUMBA ONLY\n\nCOMPLETION REVIEWER\nMandatory final check on finished work. Runs after any task."
            ),
            "Mandatory final check on finished work."
        );
        assert_eq!(
            description_of(&format!("{}.", "word ".repeat(40)))
                .chars()
                .count(),
            120
        );
        let plan = plan_import(
            &[PaseoProfile {
                mode: "plan".into(),
                ..profile(
                    "p1",
                    "Kuumba - Prompt Architect",
                    "claude",
                    "Plans work. Then hands it over.",
                )
            }],
            &accounts(),
            &[],
            &[],
            &HashMap::new(),
        );
        let [
            ImportStep::Create {
                input,
                description,
                details,
                ..
            },
        ] = &plan.steps[..]
        else {
            panic!("{:?}", plan.steps);
        };
        assert_eq!(input.name, "Prompt Architect");
        assert_eq!(input.autonomy, Some(Autonomy::Ask));
        assert_eq!(input.model, "claude-opus-5-5");
        assert_eq!(description, "Plans work.");
        assert_eq!(details.effort, Some(Effort::High));
        assert_eq!(details.paseo_id.as_deref(), Some("p1"));
    }
}
