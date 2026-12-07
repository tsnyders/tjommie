//! New agent, from a project's chat: name, role, provider, model, account, description and instructions. Save makes the
//! agent (`bots.create`), gives it its description, and adds it to the team. A step that fails after the agent exists
//! keeps the form open and says so; the next Save does only the steps still to do.

use std::collections::HashMap;
use std::rc::Rc;

use gpui::{
    AnyElement, App, AppContext as _, Entity, IntoElement as _, ParentElement as _, SharedString,
    Styled as _, Window, div,
};
use gpui_kit::component::WindowExt as _;
use gpui_kit::component::input::{InputState, TextareaState};
use protocol::model::{BotColor, BotInput, BotShape, ModelInfo, Provider};
use protocol::project_chat::{AgentDraft, SaveDraft, SetDescription};
use protocol::projects::{Project, ProjectMember, ProjectPatch, ProjectRole, ProjectsUpdate};
use protocol::wire::{ProviderParams, method};

use crate::guard::guarded_async;
use crate::model::labels::error_text;
use crate::ui::fields::{TextArea, TextField, problem};
use crate::ui::primitives::button::{Pill, PillVariant};
use crate::ui::primitives::dialog::{self, title};
use crate::ui::store;
use crate::ui::style::{TypeExt as _, hsla, palette, r, theme};

/// The form while it is open.
pub struct NewAgent {
    project: Project,
    /// The accounts the project allows; empty allows any.
    allowed: Vec<String>,
    name: Entity<InputState>,
    description: Entity<InputState>,
    instructions: Entity<TextareaState>,
    role: ProjectRole,
    provider: Provider,
    model: Option<String>,
    account: Option<String>,
    models: HashMap<Provider, Vec<ModelInfo>>,
    /// The agent made by an earlier Save, and whether its description was saved.
    made: Option<String>,
    described: bool,
    /// The lead's draft this form saves, if it came from one: marked saved once the agent is on the team.
    draft: Option<String>,
    busy: bool,
    problem: Option<SharedString>,
}

/// Opens New agent for `project`, filled in from the lead's `draft` if given; `done` runs once the agent is on the team.
pub fn open(
    project: Project,
    allowed: Vec<String>,
    draft: Option<AgentDraft>,
    done: Rc<dyn Fn(&mut App)>,
    window: &mut Window,
    cx: &mut App,
) {
    let fields = draft.as_ref().map(|draft| draft.fields.clone());
    let text = |pick: fn(&protocol::project_chat::AgentDraftFields) -> &String| {
        fields.as_ref().map(pick).cloned().unwrap_or_default()
    };
    let (named, described, instructed) = (
        text(|fields| &fields.name),
        text(|fields| &fields.description),
        text(|fields| &fields.instructions),
    );
    let name = cx.new(|cx| InputState::new(window, cx).default_value(named));
    let description = cx.new(|cx| InputState::new(window, cx).default_value(described));
    let instructions = cx.new(|cx| TextareaState::new(window, cx).default_value(instructed));
    let form = cx.new(|_| NewAgent {
        project,
        allowed,
        name,
        description,
        instructions,
        role: fields
            .as_ref()
            .map_or(ProjectRole::Developer, |fields| fields.role),
        provider: fields
            .as_ref()
            .map_or(Provider::Claude, |fields| fields.provider),
        model: fields.as_ref().map(|fields| fields.model.clone()),
        account: fields.as_ref().and_then(|fields| fields.account_id.clone()),
        models: HashMap::new(),
        made: None,
        described: false,
        draft: draft.map(|draft| draft.id),
        busy: false,
        problem: None,
    });
    for provider in [Provider::Claude, Provider::Codex] {
        read_models(&form, provider, cx);
    }
    let handle = window.window_handle();
    dialog::open_dialog(window, cx, move |surface, window, cx| {
        let state = form.read(cx);
        let (busy, failed) = (state.busy, state.problem.clone());
        let body = body(&form, cx);
        let save = {
            let (form, done) = (form.clone(), done.clone());
            Pill::new("new_agent.save", "Save agent")
                .variant(PillVariant::Primary)
                .disabled(busy)
                .on_press(move |_, cx| save(form.clone(), done.clone(), handle, cx))
        };
        let theme = theme(cx);
        surface
            .w(window.rem_size() * 30.)
            .title(title("New agent", cx))
            .on_ok(|_, _, _| false)
            .child(body)
            .problem(failed.map(|why| problem("new_agent.problem", why, cx)))
            .footer(
                div()
                    .flex()
                    .justify_end()
                    .gap(r(theme.space.s8))
                    .child(
                        Pill::new("dialog.cancel", "Cancel")
                            .on_press(|window, cx| window.close_dialog(cx)),
                    )
                    .child(save),
            )
    });
}

/// Each provider's listed and hidden models, read once as the form opens.
fn read_models(form: &Entity<NewAgent>, provider: Provider, cx: &mut App) {
    let listed = store::request::<method::ModelsList>(cx, ProviderParams { provider });
    let more = store::request::<method::ModelsMore>(cx, ProviderParams { provider });
    let form = form.clone();
    cx.spawn(async move |cx| {
        guarded_async("read the new agent's models", async move {
            let mut models = listed.await.unwrap_or_default();
            models.extend(more.await.unwrap_or_default());
            cx.update(|cx| {
                form.update(cx, |form, cx| {
                    form.models.insert(provider, models);
                    cx.notify();
                })
            });
        })
        .await;
    })
    .detach();
}

impl NewAgent {
    fn has_lead(&self) -> bool {
        self.project
            .input
            .members
            .iter()
            .any(|member| member.roles.contains(&ProjectRole::Lead))
    }

    /// The provider's accounts this project may use, in the project's order (or the PC's when it allows any).
    fn accounts(&self, cx: &App) -> Vec<protocol::accounts::AccountInfo> {
        let all = store::state(cx).accounts.clone().unwrap_or_default();
        let of: Vec<_> = all
            .into_iter()
            .filter(|account| account.provider == self.provider)
            .collect();
        if self.allowed.is_empty() {
            let mut of = of;
            of.sort_by_key(|account| !account.is_default);
            return of;
        }
        self.allowed
            .iter()
            .filter_map(|id| of.iter().find(|account| &account.id == id).cloned())
            .collect()
    }

    fn chosen_model(&self) -> Option<String> {
        self.model.clone().or_else(|| {
            let models = self.models.get(&self.provider)?;
            models
                .iter()
                .find(|model| model.is_default)
                .or_else(|| models.first())
                .map(|model| model.id.clone())
        })
    }

    fn chosen_account(&self, cx: &App) -> Option<String> {
        let accounts = self.accounts(cx);
        self.account
            .clone()
            .filter(|id| accounts.iter().any(|account| &account.id == id))
            .or_else(|| accounts.first().map(|account| account.id.clone()))
    }
}

fn body(form: &Entity<NewAgent>, cx: &App) -> AnyElement {
    let state = form.read(cx);
    let theme = theme(cx);
    let colors = palette(cx);
    let label = |text: &'static str| {
        div()
            .pt(r(theme.space.s12))
            .pb(r(theme.space.s4))
            .type_style(&theme.typography.desktop.label)
            .text_color(hsla(colors.text.tertiary))
            .child(text)
    };
    let choice = |id: String, text: String, on: bool, pick: Box<dyn Fn(&mut NewAgent)>| {
        let form = form.clone();
        Pill::new(SharedString::from(id), SharedString::from(text))
            .small()
            .variant(if on {
                PillVariant::Primary
            } else {
                PillVariant::Grey
            })
            .on_press(move |_, cx| {
                form.update(cx, |form, cx| {
                    pick(form);
                    cx.notify();
                })
            })
            .into_any_element()
    };
    let row = |children: Vec<AnyElement>| {
        div()
            .flex()
            .flex_wrap()
            .gap(r(theme.space.s6))
            .children(children)
    };
    let mut roles = vec![
        ProjectRole::Developer,
        ProjectRole::Reviewer,
        ProjectRole::Tester,
    ];
    if !state.has_lead() {
        roles.insert(0, ProjectRole::Lead);
    }
    let roles = roles
        .into_iter()
        .map(|role| {
            let word = role_word(role);
            choice(
                format!("new_agent.role.{}", word.to_lowercase()),
                word.to_owned(),
                state.role == role,
                Box::new(move |form| form.role = role),
            )
        })
        .collect();
    let providers = [
        (Provider::Claude, "Claude"),
        (Provider::Codex, "Codex"),
        (Provider::Antigravity, "Antigravity"),
        (Provider::OpenCode, "OpenCode"),
    ]
    .into_iter()
    .map(|(provider, word)| {
        choice(
            format!("new_agent.provider.{}", word.to_lowercase()),
            word.to_owned(),
            state.provider == provider,
            Box::new(move |form| {
                form.provider = provider;
                form.model = None;
                form.account = None;
            }),
        )
    })
    .collect();
    let model = state.chosen_model();
    let models = state
        .models
        .get(&state.provider)
        .cloned()
        .unwrap_or_default()
        .into_iter()
        .map(|info| {
            let id = info.id.clone();
            choice(
                format!("new_agent.model.{}", info.id),
                info.label.trim_start_matches("Claude ").to_owned(),
                model.as_deref() == Some(info.id.as_str()),
                Box::new(move |form| form.model = Some(id.clone())),
            )
        })
        .collect();
    let account = state.chosen_account(cx);
    let accounts: Vec<AnyElement> = state
        .accounts(cx)
        .into_iter()
        .map(|info| {
            let id = info.id.clone();
            choice(
                format!("new_agent.account.{}", info.id),
                info.label.clone(),
                account.as_deref() == Some(info.id.as_str()),
                Box::new(move |form| form.account = Some(id.clone())),
            )
        })
        .collect();
    div()
        .flex()
        .flex_col()
        .child(label("Name"))
        .child(TextField::new("new_agent.name", "Name", &state.name))
        .child(label("Role"))
        .child(row(roles))
        .child(label("Provider"))
        .child(row(providers))
        .child(label("Model"))
        .child(row(models))
        .child(label("Account"))
        .child(if accounts.is_empty() {
            div()
                .type_style(&theme.typography.desktop.small)
                .text_color(hsla(colors.text.secondary))
                .child("This project has no account for this provider.")
                .into_any_element()
        } else {
            row(accounts).into_any_element()
        })
        .child(label("Description"))
        .child(TextField::new(
            "new_agent.description",
            "Description",
            &state.description,
        ))
        .child(label("Instructions"))
        .child(TextArea::new(
            "new_agent.instructions",
            "Instructions",
            &state.instructions,
        ))
        .into_any_element()
}

fn role_word(role: ProjectRole) -> &'static str {
    match role {
        ProjectRole::Lead => "Lead",
        ProjectRole::Developer => "Developer",
        ProjectRole::Reviewer => "Reviewer",
        ProjectRole::Tester => "Tester",
    }
}

/// A colour for the new agent, from how many agents there are, so a team's agents differ.
fn colour(count: usize) -> BotColor {
    const COLOURS: [BotColor; 4] = [
        BotColor::Orange,
        BotColor::Teal,
        BotColor::Purple,
        BotColor::Green,
    ];
    COLOURS
        .get(count % COLOURS.len())
        .copied()
        .unwrap_or(BotColor::Blue)
}

/// Makes the agent (once), describes it (once), then adds it to the team; stops at the first step that fails.
fn save(
    form: Entity<NewAgent>,
    done: Rc<dyn Fn(&mut App)>,
    handle: gpui::AnyWindowHandle,
    cx: &mut App,
) {
    let state = form.read(cx);
    if state.busy {
        return;
    }
    let name = state.name.read(cx).value().trim().to_owned();
    let description = state.description.read(cx).value().trim().to_owned();
    let instructions = state.instructions.read(cx).value().to_string();
    let (Some(model), Some(account)) = (state.chosen_model(), state.chosen_account(cx)) else {
        form.update(cx, |form, cx| {
            form.problem = Some("Choose a model and an account.".into());
            cx.notify();
        });
        return;
    };
    if name.is_empty() {
        form.update(cx, |form, cx| {
            form.problem = Some("Give the agent a name.".into());
            cx.notify();
        });
        return;
    }
    // The daemon keeps descriptions to 140 characters: say so before anything is made.
    if description.chars().count() > 140 {
        form.update(cx, |form, cx| {
            form.problem = Some("A description is at most 140 characters.".into());
            cx.notify();
        });
        return;
    }
    let input = BotInput {
        name,
        color: colour(store::state(cx).bots.len()),
        shape: BotShape::Circle,
        instructions,
        provider: state.provider,
        model,
        account_id: Some(Some(account)),
        autonomy: None,
        project_folder: None,
        browser: None,
        can_message: None,
    };
    let (made, described, role, project, draft) = (
        state.made.clone(),
        state.described,
        state.role,
        state.project.clone(),
        state.draft.clone(),
    );
    form.update(cx, |form, cx| {
        form.busy = true;
        form.problem = None;
        cx.notify();
    });
    let create = made
        .is_none()
        .then(|| store::request::<method::BotsCreate>(cx, input));
    let form_task = form.clone();
    cx.spawn(async move |cx| {
        guarded_async("save the new agent", async move {
            let failed = |form: &Entity<NewAgent>, why: String, cx: &mut gpui::AsyncApp| {
                cx.update(|cx| {
                    form.update(cx, |form, cx| {
                        form.busy = false;
                        form.problem = Some(why.into());
                        cx.notify();
                    })
                })
            };
            // 1. The agent.
            let bot_id = match (made, create) {
                (Some(id), _) => id,
                (None, Some(create)) => match create.await {
                    Ok(bot) => {
                        let id = bot.id.clone();
                        cx.update(|cx| {
                            form_task.update(cx, |form, _| form.made = Some(id.clone()))
                        });
                        id
                    }
                    Err(error) => {
                        failed(&form_task, error_text(&error), cx);
                        return;
                    }
                },
                (None, None) => return,
            };
            // 2. Its description.
            if !described && !description.is_empty() {
                let call = cx.update(|cx| {
                    store::request::<method::BotsSetDescription>(
                        cx,
                        SetDescription {
                            bot_id: bot_id.clone(),
                            text: description.clone(),
                        },
                    )
                });
                if let Err(error) = call.await {
                    failed(
                        &form_task,
                        format!(
                            "The agent is saved, but its description didn't work: {}. Save again to try once more.",
                            error_text(&error).trim_end_matches('.')
                        ),
                        cx,
                    );
                    return;
                }
                cx.update(|cx| form_task.update(cx, |form, _| form.described = true));
            }
            // 3. The team, as it is now: another window may have changed it since the form opened.
            let read = cx.update(|cx| {
                store::request::<method::ProjectsGet>(
                    cx,
                    protocol::wire::Id {
                        id: project.id.clone(),
                    },
                )
            });
            let current = match read.await {
                Ok(current) => current,
                Err(error) => {
                    failed(
                        &form_task,
                        format!(
                            "The agent is saved, but adding it to the team didn't work: {}. Save again to try once more.",
                            error_text(&error).trim_end_matches('.')
                        ),
                        cx,
                    );
                    return;
                }
            };
            let mut members = current.input.members.clone();
            if !members.iter().any(|member| member.bot_id == bot_id) {
                members.push(ProjectMember {
                    bot_id: bot_id.clone(),
                    roles: vec![role],
                    instructions: String::new(),
                });
            }
            let call = cx.update(|cx| {
                store::request::<method::ProjectsUpdate>(
                    cx,
                    ProjectsUpdate {
                        id: current.id.clone(),
                        expected_revision: current.revision,
                        patch: ProjectPatch {
                            members: Some(members),
                            ..ProjectPatch::default()
                        },
                    },
                )
            });
            match call.await {
                Ok(_) => {
                    // A draft becomes saved as this agent. If that fails the agent stands; the card then says its
                    // name is taken, and Discard clears it.
                    if let Some(id) = draft {
                        let call = cx.update(|cx| {
                            store::request::<method::ProjectsSaveDraft>(
                                cx,
                                SaveDraft {
                                    id,
                                    bot_id: bot_id.clone(),
                                },
                            )
                        });
                        let _ = call.await;
                    }
                    cx.update(|cx| {
                        done(cx);
                        let _ = handle.update(cx, |_, window, cx| window.close_dialog(cx));
                    });
                }
                Err(error) => failed(
                    &form_task,
                    format!(
                        "The agent is saved, but adding it to the team didn't work: {}. Save again to try once more.",
                        error_text(&error).trim_end_matches('.')
                    ),
                    cx,
                ),
            }
        })
        .await;
    })
    .detach();
}
