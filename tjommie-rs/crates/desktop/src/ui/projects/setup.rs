//! A new project, set up in four steps (agent-led projects, stage 1): its repositories (cloned from GitHub or chosen
//! folders, the first one main), the subscription accounts its agents may use, its lead agent (and any others), then
//! Create. The project can't start work without its lead. Editing an existing team stays in `editors.rs`.

use std::collections::HashMap;

use gpui::{
    AnyElement, AnyWindowHandle, App, AppContext as _, Entity, IntoElement as _,
    ParentElement as _, PathPromptOptions, Role, SharedString, StatefulInteractiveElement as _,
    Styled as _, Window, div, px,
};
use gpui_kit::component::WindowExt as _;
use gpui_kit::component::input::InputState;
use protocol::accounts::AccountInfo;
use protocol::model::Provider;
use protocol::project_setup::{GuidedProject, ProjectRepositorySettings};
use protocol::projects::{
    Project, ProjectInput, ProjectMember, ProjectRepository, ProjectRole, RepositoryPath,
};
use protocol::wire::{Empty, ProviderParams, method};

use super::ProjectsScreen;
use super::editors::{finish, note};
use super::github::{GithubPicker, OnCloned, picker_for};
use crate::guard::{guarded, guarded_async};
use crate::model::labels::error_text;
use crate::semantic::SemanticExt as _;
use crate::ui::fields::{TextField, label, problem};
use crate::ui::primitives::button::{Pill, PillVariant};
use crate::ui::primitives::dialog::{open_dialog, opened, title};
use crate::ui::primitives::toggle::Toggle;
use crate::ui::store;
use crate::ui::style::{TypeExt as _, hsla, palette, r, theme};

const STEPS: [&str; 4] = ["Repositories", "Subscriptions", "Lead agent", "Start"];

pub(super) struct SetupForm {
    step: usize,
    name: Entity<InputState>,
    /// The chosen repositories, main first, each with its branch.
    repositories: Vec<ProjectRepository>,
    branches: HashMap<String, Entity<InputState>>,
    github: Option<Entity<GithubPicker>>,
    /// Settings, Accounts; `None` while read.
    accounts: Option<Vec<AccountInfo>>,
    account_ids: Vec<String>,
    lead: Option<String>,
    /// Other agents on the team, as developers.
    crew: Vec<String>,
    lead_may_create: bool,
    agent_name: Entity<InputState>,
    busy: bool,
    problem: Option<SharedString>,
    window: AnyWindowHandle,
    dialog: u64,
}

impl SetupForm {
    /// Whether this step's Continue (or Create, on the last) can be pressed.
    fn ready(&self, cx: &App) -> bool {
        !self.busy
            && match self.step {
                0 => !self.repositories.is_empty() && !self.name.read(cx).value().trim().is_empty(),
                1 => !self.account_ids.is_empty(),
                _ => self.lead.is_some(),
            }
    }

    /// A repository chosen in step 1: added once, with branch `main`; the first one names the project if it has no name.
    fn add_repository(&mut self, repository: ProjectRepository, window: &mut Window, cx: &mut App) {
        if self
            .repositories
            .iter()
            .any(|known| known.id == repository.id)
        {
            return;
        }
        if self.name.read(cx).value().trim().is_empty() {
            let name = repository.name.clone();
            self.name
                .update(cx, |field, cx| field.set_value(name, window, cx));
        }
        let branch = cx.new(|cx| InputState::new(window, cx).default_value("main"));
        self.branches.insert(repository.id.clone(), branch);
        self.repositories.push(repository);
    }

    fn branch(&self, repository_id: &str, cx: &App) -> String {
        let named = self
            .branches
            .get(repository_id)
            .map(|field| field.read(cx).value().trim().to_owned())
            .unwrap_or_default();
        format!(
            "refs/heads/{}",
            if named.is_empty() { "main" } else { &named }
        )
    }

    /// What Create sends: the main repository on the project, the rest beside it; the lead, then the crew as developers.
    fn guided(&self, cx: &App) -> Option<GuidedProject> {
        let (main, extra) = self.repositories.split_first()?;
        let lead = self.lead.clone()?;
        let mut members = vec![ProjectMember {
            bot_id: lead.clone(),
            roles: vec![ProjectRole::Lead],
            instructions: String::new(),
        }];
        members.extend(
            self.crew
                .iter()
                .filter(|id| **id != lead)
                .map(|id| ProjectMember {
                    bot_id: id.clone(),
                    roles: vec![ProjectRole::Developer],
                    instructions: String::new(),
                }),
        );
        let branch = self.branch(&main.id, cx);
        Some(GuidedProject {
            input: ProjectInput {
                name: self.name.read(cx).value().trim().to_owned(),
                repository_id: main.id.clone(),
                base_ref: branch.clone(),
                target_ref: branch,
                room_id: None,
                members,
                checks: vec![],
            },
            repositories: extra
                .iter()
                .map(|repository| {
                    let branch = self.branch(&repository.id, cx);
                    ProjectRepositorySettings {
                        repository_id: repository.id.clone(),
                        base_ref: branch.clone(),
                        target_ref: branch,
                        checks: vec![],
                    }
                })
                .collect(),
            account_ids: self.account_ids.clone(),
            lead_may_create: self.lead_may_create,
        })
    }
}

/// Opens the setup steps for a new project.
pub(super) fn open_setup(screen: Entity<ProjectsScreen>, window: &mut Window, cx: &mut App) {
    let name = cx.new(|cx| InputState::new(window, cx));
    let agent_name = cx.new(|cx| InputState::new(window, cx));
    let form = cx.new(|_| SetupForm {
        step: 0,
        name: name.clone(),
        repositories: Vec::new(),
        branches: HashMap::new(),
        github: None,
        accounts: None,
        account_ids: Vec::new(),
        lead: None,
        crew: Vec::new(),
        lead_may_create: false,
        agent_name,
        busy: false,
        problem: None,
        window: window.window_handle(),
        dialog: 0,
    });
    let cloned_into = form.clone();
    let on_cloned: OnCloned = std::rc::Rc::new(move |repository, window, cx| {
        cloned_into.update(cx, |form, cx| {
            form.add_repository(repository, window, cx);
            cx.notify();
        });
    });
    let github = picker_for(on_cloned, window, cx);
    form.update(cx, |form, _| form.github = Some(github));
    read_accounts(&form, cx);
    open_dialog(window, cx, move |dialog, window, cx| {
        let body = body(&form, window, cx);
        let footer = footer(&form, &screen, cx);
        let failed = form.read(cx).problem.clone();
        dialog
            .w(window.rem_size() * 37.5)
            .title(title("New project", cx))
            // unguarded: returns a constant, nothing in it can panic
            .on_ok(|_, _, _| false)
            .child(body)
            .problem(failed.map(|text| problem("project_setup.problem", text, cx)))
            .footer(footer)
    });
    window.defer(cx, move |window, cx| {
        guarded("focus the project's name", || {
            name.update(cx, |name, cx| name.focus(window, cx))
        });
    });
}

fn read_accounts(form: &Entity<SetupForm>, cx: &mut App) {
    let call = store::request::<method::AccountsList>(cx, Empty {});
    let form = form.clone();
    cx.spawn(async move |cx| {
        guarded_async("read the accounts for a new project", async move {
            let read = call.await;
            cx.update(|cx| {
                form.update(cx, |form, cx| {
                    match read {
                        Ok(accounts) => form.accounts = Some(accounts),
                        Err(error) => {
                            form.accounts = Some(Vec::new());
                            form.problem = Some(error_text(&error).into());
                        }
                    }
                    cx.notify();
                })
            });
        })
        .await;
    })
    .detach();
}

fn provider_name(provider: Provider) -> &'static str {
    match provider {
        Provider::Claude => "Claude",
        Provider::Codex => "Codex",
        Provider::Antigravity => "Antigravity",
        Provider::OpenCode => "OpenCode",
    }
}

fn body(form: &Entity<SetupForm>, window: &mut Window, cx: &mut App) -> AnyElement {
    let step = form.read(cx).step;
    let heading = format!(
        "{} of 4 · {}",
        step + 1,
        STEPS.get(step).copied().unwrap_or("Start")
    );
    let content = match step {
        0 => repositories_step(form, cx),
        1 => accounts_step(form, cx),
        2 => lead_step(form, window, cx),
        _ => start_step(form, cx),
    };
    let theme = theme(cx);
    div()
        .mt(r(theme.space.s16))
        .flex()
        .flex_col()
        .gap(r(theme.space.s16))
        .child(
            div()
                .semantic("project_setup.step", Role::Heading)
                .aria_label(heading.clone())
                .type_style(&theme.typography.desktop.ui_strong)
                .text_color(hsla(palette(cx).text.primary))
                .child(heading),
        )
        .child(content)
        .into_any_element()
}

fn repositories_step(form: &Entity<SetupForm>, cx: &mut App) -> AnyElement {
    let state = form.read(cx);
    let theme = theme(cx);
    let rows: Vec<AnyElement> = state
        .repositories
        .iter()
        .enumerate()
        .map(|(index, repository)| {
            let (removing, id) = (form.clone(), repository.id.clone());
            let branch = state.branches.get(&repository.id).cloned();
            div()
                .semantic(
                    format!("project_setup.repo.{}", repository.id),
                    Role::ListItem,
                )
                .aria_label(repository.name.clone())
                .flex()
                .items_end()
                .gap(r(theme.space.s8))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .flex()
                        .flex_col()
                        .child(label(
                            if index == 0 {
                                format!("{} · main repository", repository.name)
                            } else {
                                repository.name.clone()
                            },
                            cx,
                        ))
                        .children(branch.map(|branch| {
                            TextField::new(
                                format!("project_setup.repo.{}.branch", repository.id),
                                "Branch",
                                &branch,
                            )
                        })),
                )
                .child(
                    Pill::new(
                        format!("project_setup.repo.{}.remove", repository.id),
                        "Remove",
                    )
                    .small()
                    .on_press(move |_, cx| {
                        removing.update(cx, |form, cx| {
                            form.repositories.retain(|known| known.id != id);
                            form.branches.remove(&id);
                            cx.notify();
                        })
                    }),
                )
                .into_any_element()
        })
        .collect();
    let registering = form.clone();
    let folder = Pill::new("project_setup.folder", "Choose a repository folder")
        .disabled(state.busy)
        .on_press(move |_, cx| register_folder(&registering, cx));
    div()
        .flex()
        .flex_col()
        .gap(r(theme.space.s12))
        .child(super::editors::field(
            "Project name",
            TextField::new("project_setup.name", "Project name", &state.name),
            cx,
        ))
        .children(state.github.clone())
        .child(div().child(folder))
        .child(note(
            "The first repository is the project's main one. A task works in one repository; agents say when work \
             needs another.",
            cx,
        ))
        .children(rows)
        .into_any_element()
}

/// Choose a folder: this computer's folder picker, then the host registers it.
fn register_folder(form: &Entity<SetupForm>, cx: &mut App) {
    let picked = crate::ui::prompt_for_paths(
        PathPromptOptions {
            files: false,
            directories: true,
            multiple: false,
            prompt: None,
        },
        cx,
    );
    let form = form.clone();
    cx.spawn(async move |cx| {
        guarded_async("register a repository folder", async move {
            let path = match picked.await {
                Ok(Ok(Some(paths))) => paths
                    .first()
                    .map(|path| path.to_string_lossy().into_owned()),
                _ => None,
            };
            let Some(path) = path else { return };
            let call = cx.update(|cx| {
                store::request::<method::ProjectsRegisterRepository>(cx, RepositoryPath { path })
            });
            let saved = call.await;
            cx.update(|cx| {
                let window = form.read(cx).window;
                let _ = window.update(cx, |_, window, cx| {
                    form.update(cx, |form, cx| {
                        match saved {
                            Ok(repository) => form.add_repository(repository, window, cx),
                            Err(error) => form.problem = Some(error_text(&error).into()),
                        }
                        cx.notify();
                    })
                });
            });
        })
        .await;
    })
    .detach();
}

fn accounts_step(form: &Entity<SetupForm>, cx: &mut App) -> AnyElement {
    let state = form.read(cx);
    let theme = theme(cx);
    let Some(accounts) = state.accounts.clone() else {
        return note("Reading your accounts…", cx);
    };
    if accounts.is_empty() {
        return note(
            "No accounts yet. Add a Claude or Codex subscription in Settings, Accounts.",
            cx,
        );
    }
    let mut rows: Vec<AnyElement> = Vec::new();
    for provider in [Provider::Claude, Provider::Codex] {
        let here: Vec<&AccountInfo> = accounts
            .iter()
            .filter(|account| account.provider == provider)
            .collect();
        if here.is_empty() {
            continue;
        }
        rows.push(label(provider_name(provider), cx));
        for account in here {
            let on = state.account_ids.contains(&account.id);
            let (choosing, id) = (form.clone(), account.id.clone());
            rows.push(
                div()
                    .min_h(r(44.))
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap(r(theme.space.s12))
                    .type_style(&theme.typography.desktop.ui)
                    .text_color(hsla(palette(cx).text.primary))
                    .child(account.label.clone())
                    .child(
                        Toggle::new(
                            format!("project_setup.account.{}", account.id),
                            account.label.clone(),
                            on,
                        )
                        .on_toggle(move |on, _, cx| {
                            choosing.update(cx, |form, cx| {
                                form.account_ids.retain(|known| *known != id);
                                if on {
                                    form.account_ids.push(id.clone());
                                }
                                cx.notify();
                            })
                        }),
                    )
                    .into_any_element(),
            );
        }
    }
    div()
        .flex()
        .flex_col()
        .gap(r(theme.space.s4))
        .child(note(
            "The project's agents use only these accounts. You can move them to another later.",
            cx,
        ))
        .children(rows)
        .into_any_element()
}

fn lead_step(form: &Entity<SetupForm>, window: &mut Window, cx: &mut App) -> AnyElement {
    let _ = window;
    let state = form.read(cx);
    let theme = theme(cx);
    let bots = store::state(cx).bots.clone();
    let rows: Vec<AnyElement> = bots
        .iter()
        .map(|bot| {
            let is_lead = state.lead.as_deref() == Some(bot.id.as_str());
            let on_team = state.crew.contains(&bot.id);
            let (leading, joining, id, id2) =
                (form.clone(), form.clone(), bot.id.clone(), bot.id.clone());
            div()
                .min_h(r(44.))
                .flex()
                .items_center()
                .justify_between()
                .gap(r(theme.space.s12))
                .type_style(&theme.typography.desktop.ui)
                .text_color(hsla(palette(cx).text.primary))
                .child(div().min_w_0().truncate().child(bot.name.clone()))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(r(theme.space.s16))
                        .child(
                            Toggle::new(
                                format!("project_setup.lead.{}", bot.id),
                                format!("{}: lead", bot.name),
                                is_lead,
                            )
                            .on_toggle(move |on, _, cx| {
                                leading.update(cx, |form, cx| {
                                    form.lead = on.then(|| id.clone());
                                    form.crew.retain(|known| *known != id);
                                    cx.notify();
                                })
                            }),
                        )
                        .child(
                            Toggle::new(
                                format!("project_setup.member.{}", bot.id),
                                format!("{}: on the team", bot.name),
                                on_team || is_lead,
                            )
                            .on_toggle(move |on, _, cx| {
                                joining.update(cx, |form, cx| {
                                    form.crew.retain(|known| *known != id2);
                                    if on && form.lead.as_deref() != Some(id2.as_str()) {
                                        form.crew.push(id2.clone());
                                    }
                                    cx.notify();
                                })
                            }),
                        ),
                )
                .into_any_element()
        })
        .collect();
    let providers: Vec<Provider> = [Provider::Claude, Provider::Codex]
        .into_iter()
        .filter(|provider| {
            state.accounts.iter().flatten().any(|account| {
                account.provider == *provider && state.account_ids.contains(&account.id)
            })
        })
        .collect();
    let buttons: Vec<AnyElement> = providers
        .into_iter()
        .map(|provider| {
            let making = form.clone();
            Pill::new(
                format!(
                    "project_setup.agent.{}",
                    provider_name(provider).to_lowercase()
                ),
                format!("Add a {} agent", provider_name(provider)),
            )
            .disabled(state.busy)
            .on_press(move |_, cx| make_agent(&making, provider, cx))
            .into_any_element()
        })
        .collect();
    let toggling = form.clone();
    div()
        .flex()
        .flex_col()
        .gap(r(theme.space.s8))
        .child(note(
            "Every project starts with a lead. The lead plans the work and, later, can add agents for specific jobs.",
            cx,
        ))
        .child(
            div()
                .flex()
                .flex_wrap()
                .items_end()
                .gap(r(theme.space.s8))
                .child(div().flex_1().min_w(px(160.)).child(super::editors::field(
                    "New agent",
                    TextField::new("project_setup.agent.name", "New agent's name", &state.agent_name),
                    cx,
                )))
                .children(buttons),
        )
        .children(rows)
        .child(
            div()
                .min_h(r(44.))
                .flex()
                .items_center()
                .justify_between()
                .gap(r(theme.space.s12))
                .type_style(&theme.typography.desktop.small)
                .text_color(hsla(palette(cx).text.secondary))
                .child("Lead may create agents without asking")
                .child(
                    Toggle::new(
                        "project_setup.lead_may_create",
                        "Lead may create agents without asking",
                        state.lead_may_create,
                    )
                    .on_toggle(move |on, _, cx| {
                        toggling.update(cx, |form, cx| {
                            form.lead_may_create = on;
                            cx.notify();
                        })
                    }),
                ),
        )
        .into_any_element()
}

/// A new agent for the project: the provider's default model, the first chosen account of that provider. The first one
/// made is the lead if none is chosen yet; the rest join as developers.
fn make_agent(form: &Entity<SetupForm>, provider: Provider, cx: &mut App) {
    if form.read(cx).busy {
        return;
    }
    let field = form.read(cx).agent_name.clone();
    let name = field.read(cx).value().trim().to_owned();
    if let Some(said) = crate::model::bot_form::name_problem(&name, &store::state(cx).bots, None) {
        form.update(cx, |form, cx| {
            form.problem = Some(said.into());
            cx.notify();
        });
        return;
    }
    let account = {
        let state = form.read(cx);
        state
            .accounts
            .iter()
            .flatten()
            .filter(|account| account.provider == provider)
            .map(|account| account.id.clone())
            .find(|id| state.account_ids.contains(id))
    };
    form.update(cx, |form, cx| {
        form.busy = true;
        form.problem = None;
        cx.notify();
    });
    let models = store::request::<method::ModelsList>(cx, ProviderParams { provider });
    let form = form.clone();
    cx.spawn(async move |cx| {
        guarded_async("make an agent for a new project", async move {
            let model = models.await.ok().and_then(|models| {
                models
                    .iter()
                    .find(|model| model.is_default)
                    .or_else(|| models.first())
                    .map(|model| model.id.clone())
            });
            let Some(model) = model else {
                cx.update(|cx| {
                    form.update(cx, |form, cx| {
                        form.busy = false;
                        form.problem = Some(
                            format!(
                                "Sign in to {} in Settings, Accounts first.",
                                provider_name(provider)
                            )
                            .into(),
                        );
                        cx.notify();
                    })
                });
                return;
            };
            let mut agent = crate::model::bot_form::new_bot();
            agent.name = name;
            agent.provider = provider;
            agent.model = model;
            agent.account_id = account;
            let input = crate::model::bot_form::create_input(&agent);
            let call = cx.update(|cx| store::request::<method::BotsCreate>(cx, input));
            let made = call.await;
            cx.update(|cx| {
                let window = form.read(cx).window;
                let _ = window.update(cx, |_, window, cx| {
                    form.update(cx, |form, cx| {
                        form.busy = false;
                        match made {
                            Ok(bot) => {
                                if form.lead.is_none() {
                                    form.lead = Some(bot.id);
                                } else if !form.crew.contains(&bot.id) {
                                    form.crew.push(bot.id);
                                }
                                form.agent_name
                                    .update(cx, |field, cx| field.set_value("", window, cx));
                            }
                            Err(error) => form.problem = Some(error_text(&error).into()),
                        }
                        cx.notify();
                    })
                });
            });
        })
        .await;
    })
    .detach();
}

fn start_step(form: &Entity<SetupForm>, cx: &mut App) -> AnyElement {
    let state = form.read(cx);
    let theme = theme(cx);
    let bots = store::state(cx).bots.clone();
    let named = |id: &str| {
        bots.iter()
            .find(|bot| bot.id == id)
            .map_or_else(|| "a new agent".to_owned(), |bot| bot.name.clone())
    };
    let accounts: Vec<String> = state
        .accounts
        .iter()
        .flatten()
        .filter(|account| state.account_ids.contains(&account.id))
        .map(|account| account.label.clone())
        .collect();
    let lines = [
        (
            "project_setup.summary.repositories",
            format!(
                "Repositories: {}",
                state
                    .repositories
                    .iter()
                    .map(|repository| repository.name.clone())
                    .collect::<Vec<_>>()
                    .join(", ")
            ),
        ),
        (
            "project_setup.summary.accounts",
            format!("Accounts: {}", accounts.join(", ")),
        ),
        (
            "project_setup.summary.lead",
            format!(
                "Lead: {}",
                state
                    .lead
                    .as_deref()
                    .map_or_else(|| "none yet".to_owned(), named)
            ),
        ),
        (
            "project_setup.summary.crew",
            if state.crew.is_empty() {
                "No other agents yet".to_owned()
            } else {
                format!(
                    "Also on the team: {}",
                    state
                        .crew
                        .iter()
                        .map(|id| named(id))
                        .collect::<Vec<_>>()
                        .join(", ")
                )
            },
        ),
    ];
    div()
        .flex()
        .flex_col()
        .gap(r(theme.space.s8))
        .children(
            lines
                .into_iter()
                .map(|(id, text)| super::line(id, Role::Paragraph, text, cx)),
        )
        .child(note(
            "Creating the project starts no work. Start tasks from its page.",
            cx,
        ))
        .into_any_element()
}

fn footer(form: &Entity<SetupForm>, screen: &Entity<ProjectsScreen>, cx: &App) -> AnyElement {
    let state = form.read(cx);
    let theme = theme(cx);
    let (back_form, next_form) = (form.clone(), form.clone());
    let back = if state.step == 0 {
        Pill::new("project_setup.cancel", "Cancel")
            .variant(PillVariant::Grey)
            .on_press(|window, cx| window.close_dialog(cx))
    } else {
        Pill::new("project_setup.back", "Back")
            .variant(PillVariant::Grey)
            .disabled(state.busy)
            .on_press(move |_, cx| {
                back_form.update(cx, |form, cx| {
                    form.step = form.step.saturating_sub(1);
                    form.problem = None;
                    cx.notify();
                })
            })
    };
    let next: AnyElement = if state.step < 3 {
        Pill::new("project_setup.continue", "Continue")
            .variant(PillVariant::Primary)
            .disabled(!state.ready(cx))
            .on_press(move |_, cx| {
                next_form.update(cx, |form, cx| {
                    if form.ready(cx) {
                        form.step += 1;
                        form.problem = None;
                    }
                    cx.notify();
                })
            })
            .into_any_element()
    } else {
        let screen = screen.clone();
        Pill::new(
            "project_setup.create",
            if state.busy {
                "Creating…"
            } else {
                "Create project"
            },
        )
        .variant(PillVariant::Primary)
        .disabled(!state.ready(cx))
        .on_press(move |_, cx| create(&next_form, &screen, cx))
        .into_any_element()
    };
    div()
        .flex()
        .justify_between()
        .gap(r(theme.space.s8))
        .child(back)
        .child(next)
        .into_any_element()
}

fn create(form: &Entity<SetupForm>, screen: &Entity<ProjectsScreen>, cx: &mut App) {
    let Some(guided) = form.read(cx).guided(cx).filter(|_| form.read(cx).ready(cx)) else {
        return;
    };
    form.update(cx, |form, cx| {
        form.busy = true;
        form.problem = None;
        form.dialog = opened(cx);
        cx.notify();
    });
    let call = store::request::<method::ProjectsCreateGuided>(cx, guided);
    let (form, screen) = (form.clone(), screen.clone());
    cx.spawn(async move |cx| {
        guarded_async("create a project", async move {
            let saved = call.await;
            cx.update(|cx| {
                let opened = (form.read(cx).window, form.read(cx).dialog);
                finish(
                    opened,
                    saved,
                    cx,
                    move |saved: Project, _, cx| {
                        screen.update(cx, |this, cx| this.select_project(saved.id, cx))
                    },
                    move |said, cx| {
                        form.update(cx, |form, cx| {
                            form.busy = false;
                            form.problem = Some(said);
                            cx.notify();
                        })
                    },
                )
            });
        })
        .await;
    })
    .detach();
}
