//! A team's Setup card (agent-led projects, stage 1): its repositories (main and extra, each with its branch), the
//! subscription accounts its agents may use, whether its lead may create agents without asking, and a one-step move of
//! a provider's agents to another of those accounts. Every change saves at once. A PC from before project setup says so
//! and the rest of the page works as before.

use client::RpcError;
use futures::StreamExt as _;
use futures::future::BoxFuture;
use gpui::{
    AnyElement, App, AppContext as _, Context, Entity, IntoElement, ParentElement as _, Render,
    Role, SharedString, StatefulInteractiveElement as _, Styled as _, Task, Window, div,
};
use gpui_kit::component::input::{InputState, TextareaState};
use protocol::ErrorCode;
use protocol::accounts::AccountInfo;
use protocol::model::{BotPatch, Provider};
use protocol::project_setup::{ProjectRepositorySettings, ProjectSetup, ProjectSetupInput};
use protocol::projects::{Project, ProjectCheck, ProjectId, ProjectRepository};
use protocol::wire::{BotsUpdate, Empty, method};

use super::editors::note;
use super::github::{GithubPicker, OnCloned, picker_for};
use super::line;
use crate::guard::guarded_async;
use crate::model::connection::RequestError;
use crate::model::labels::error_text;
use crate::model::state::Connection;
use crate::semantic::SemanticExt as _;
use crate::ui::fields::{TextArea, TextField, label, problem};
use crate::ui::primitives::button::Pill;
use crate::ui::primitives::toggle::Toggle;
use crate::ui::store;
use crate::ui::style::{TypeExt as _, hsla, palette, r, theme};

const UNSUPPORTED: &str = "Update Tjommie on that PC to use project setup.";

/// The project's Setup card, kept while the page shows that team on that PC.
pub(super) fn card(
    project: &Project,
    repositories: &[ProjectRepository],
    window: &mut Window,
    cx: &mut App,
) -> AnyElement {
    let host = store::state(cx).host.clone().unwrap_or_default();
    let key = SharedString::from(format!("projects.setup.{host}.{}", project.id));
    let (seed, known) = (project.clone(), repositories.to_vec());
    let card = window.use_keyed_state(key, cx, move |window, cx| SetupCard::new(seed, window, cx));
    // The page's latest project and repository names, read each frame (no redraw of its own).
    card.update(cx, |card, _| {
        card.project = project.clone();
        card.known = known;
    });
    card.into_any_element()
}

/// An extra repository being edited: its id, base and target branch, and checks (a JSON array, as the team editor's).
#[derive(Clone)]
struct Editing {
    id: String,
    base: Entity<InputState>,
    target: Entity<InputState>,
    checks: Entity<TextareaState>,
}

pub(super) struct SetupCard {
    project: Project,
    known: Vec<ProjectRepository>,
    setup: Option<ProjectSetup>,
    accounts: Vec<AccountInfo>,
    unsupported: bool,
    busy: bool,
    problem: Option<SharedString>,
    /// Adding a repository: the GitHub picker and the branch it gets.
    adding: Option<Entity<GithubPicker>>,
    branch: Entity<InputState>,
    editing: Option<Editing>,
    /// Account switches not saved yet: they're saved together, since a project whose agents use two providers needs
    /// both providers' accounts in its list at once.
    draft: Option<Vec<String>>,
    was_ready: bool,
    _refresh: Task<()>,
}

fn ready(cx: &App) -> bool {
    store::state(cx).connection == Connection::Ready
}

fn provider_name(provider: Provider) -> &'static str {
    match provider {
        Provider::Claude => "Claude",
        Provider::Codex => "Codex",
        Provider::Antigravity => "Antigravity",
        Provider::OpenCode => "OpenCode",
    }
}

impl SetupCard {
    fn new(project: Project, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let wanted = project.id.clone();
        let mut feed = store::events(
            cx,
            move |event| matches!(event, protocol::Event::ProjectUpdated(updated) if updated.id == wanted),
        );
        let refresh = cx.spawn(async move |this, cx| {
            guarded_async("follow a project's setup", async move {
                while feed.arrivals.next().await.is_some() {
                    while feed.arrivals.try_recv().is_ok() {}
                    if this.update(cx, |this, cx| this.reload(cx)).is_err() {
                        break;
                    }
                }
            })
            .await;
        });
        let branch = cx.new(|cx| InputState::new(window, cx).default_value("main"));
        let mut card = SetupCard {
            project,
            known: Vec::new(),
            setup: None,
            accounts: Vec::new(),
            unsupported: false,
            busy: false,
            problem: None,
            adding: None,
            branch,
            editing: None,
            draft: None,
            was_ready: ready(cx),
            _refresh: refresh,
        };
        card.reload(cx);
        card
    }

    fn reload(&mut self, cx: &mut Context<Self>) {
        if !ready(cx) {
            return;
        }
        let read = store::request::<method::ProjectsSetup>(
            cx,
            ProjectId {
                project_id: self.project.id.clone(),
            },
        );
        self.follow(read, cx);
        let accounts = store::request::<method::AccountsList>(cx, Empty {});
        cx.spawn(async move |this, cx| {
            guarded_async("read the accounts for a project", async move {
                let read = accounts.await;
                let _ = this.update(cx, |this, cx| {
                    if let Ok(accounts) = read {
                        this.accounts = accounts;
                        cx.notify();
                    }
                });
            })
            .await;
        })
        .detach();
    }

    fn follow(
        &mut self,
        call: BoxFuture<'static, Result<ProjectSetup, RequestError>>,
        cx: &mut Context<Self>,
    ) {
        cx.spawn(async move |this, cx| {
            guarded_async("read a project's setup", async move {
                let answer = call.await;
                let _ = this.update(cx, |this, cx| {
                    this.busy = false;
                    match answer {
                        Ok(setup) => {
                            this.setup = Some(setup);
                            this.unsupported = false;
                            this.problem = None;
                        }
                        Err(RequestError::Rpc(RpcError::Daemon {
                            code: ErrorCode::UnknownMethod,
                            ..
                        })) => this.unsupported = true,
                        Err(error) => this.problem = Some(error_text(&error).into()),
                    }
                    cx.notify();
                });
            })
            .await;
        })
        .detach();
    }

    /// Saves the setup with `change` made to it; while a save runs the controls wait.
    fn save(&mut self, change: impl FnOnce(&mut ProjectSetupInput), cx: &mut Context<Self>) {
        let Some(setup) = &self.setup else { return };
        if self.busy {
            return;
        }
        let mut input = ProjectSetupInput {
            project_id: setup.project_id.clone(),
            repositories: setup.repositories.clone(),
            account_ids: setup.account_ids.clone(),
            lead_may_create: setup.lead_may_create,
        };
        change(&mut input);
        self.busy = true;
        self.problem = None;
        let call = store::request::<method::ProjectsSetSetup>(cx, input);
        self.follow(call, cx);
        cx.notify();
    }

    fn add_repository(&mut self, repository: ProjectRepository, cx: &mut Context<Self>) {
        let named = self.branch.read(cx).value().trim().to_owned();
        let branch = format!(
            "refs/heads/{}",
            if named.is_empty() { "main" } else { &named }
        );
        self.adding = None;
        if !self.known.iter().any(|known| known.id == repository.id) {
            self.known.push(repository.clone());
        }
        self.save(
            move |input| {
                if !input
                    .repositories
                    .iter()
                    .any(|extra| extra.repository_id == repository.id)
                {
                    input.repositories.push(ProjectRepositorySettings {
                        repository_id: repository.id,
                        base_ref: branch.clone(),
                        target_ref: branch,
                        checks: vec![],
                    });
                }
            },
            cx,
        );
    }

    /// Re-pins each member of `provider` that isn't on `account` yet, one agent update each.
    fn move_agents(&mut self, provider: Provider, account: String, cx: &mut Context<Self>) {
        let bots = store::state(cx).bots.clone();
        let moving: Vec<String> = self
            .project
            .input
            .members
            .iter()
            .filter_map(|member| bots.iter().find(|bot| bot.id == member.bot_id))
            .filter(|bot| bot.provider == provider)
            .filter(|bot| bot.account_id.clone().flatten().as_deref() != Some(account.as_str()))
            .map(|bot| bot.id.clone())
            .collect();
        for id in moving {
            let call = store::request::<method::BotsUpdate>(
                cx,
                BotsUpdate {
                    id,
                    patch: BotPatch {
                        account_id: Some(Some(account.clone())),
                        ..BotPatch::default()
                    },
                },
            );
            cx.spawn(async move |this, cx| {
                guarded_async("move an agent to another account", async move {
                    if let Err(error) = call.await {
                        let _ = this.update(cx, |this, cx| {
                            this.problem = Some(error_text(&error).into());
                            cx.notify();
                        });
                    }
                })
                .await;
            })
            .detach();
        }
    }

    /// Saves the repository being edited: branches as typed (`main` when empty), checks parsed as the team editor's are.
    fn save_edit(&mut self, cx: &mut Context<Self>) {
        let Some(Editing {
            id,
            base,
            target,
            checks,
        }) = self.editing.clone()
        else {
            return;
        };
        let branch = |field: &Entity<InputState>| {
            let named = field.read(cx).value().trim().to_owned();
            format!(
                "refs/heads/{}",
                if named.is_empty() { "main" } else { &named }
            )
        };
        let (base, target) = (branch(&base), branch(&target));
        let checks = match serde_json::from_str::<Vec<ProjectCheck>>(&checks.read(cx).value()) {
            Ok(checks) if checks.len() <= 20 => checks,
            Ok(_) => {
                self.problem = Some("A repository can hold at most 20 checks.".into());
                cx.notify();
                return;
            }
            Err(error) => {
                self.problem =
                    Some(format!("Checks must be a JSON array of checks: {error}").into());
                cx.notify();
                return;
            }
        };
        self.editing = None;
        self.save(
            move |input| {
                if let Some(extra) = input
                    .repositories
                    .iter_mut()
                    .find(|extra| extra.repository_id == id)
                {
                    extra.base_ref = base;
                    extra.target_ref = target;
                    extra.checks = checks;
                }
            },
            cx,
        );
    }

    fn name_of(&self, repository_id: &str) -> String {
        self.known
            .iter()
            .find(|known| known.id == repository_id)
            .map_or_else(|| "A repository".to_owned(), |known| known.name.clone())
    }
}

impl Render for SetupCard {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let connected = ready(cx);
        if connected && !self.was_ready {
            self.reload(cx);
        }
        self.was_ready = connected;
        let me = cx.entity();
        let can = connected && !self.busy;
        let theme = theme(cx);
        let colors = palette(cx);
        let mut body: Vec<AnyElement> = Vec::new();
        let said = if self.unsupported {
            UNSUPPORTED.to_owned()
        } else if self.setup.is_none() {
            "Reading the project's setup…".to_owned()
        } else {
            "Repositories, accounts and the lead's permissions.".to_owned()
        };
        if let Some(setup) = self.setup.clone().filter(|_| !self.unsupported) {
            // Repositories: the main one, then each extra with its branch and Remove.
            body.push(label("Repositories", cx));
            body.push(line(
                "project_setup_card.main",
                Role::Paragraph,
                format!(
                    "{} · main · {}",
                    self.name_of(&self.project.input.repository_id),
                    short(&self.project.input.base_ref)
                ),
                cx,
            ));
            for extra in &setup.repositories {
                let (removing, id) = (me.clone(), extra.repository_id.clone());
                body.push(
                    div()
                        .flex()
                        .items_center()
                        .justify_between()
                        .gap(r(theme.space.s8))
                        .child(line(
                            format!("project_setup_card.repo.{}", extra.repository_id),
                            Role::Paragraph,
                            format!(
                                "{} · {}",
                                self.name_of(&extra.repository_id),
                                short(&extra.base_ref)
                            ),
                            cx,
                        ))
                        .child({
                            let (opening, extra) = (me.clone(), extra.clone());
                            Pill::new(
                                format!("project_setup_card.repo.{}.edit", extra.repository_id),
                                "Edit",
                            )
                            .small()
                            .disabled(!can)
                            .on_press(move |window, cx| {
                                let field = |value: &str, window: &mut Window, cx: &mut App| {
                                    let value = value.to_owned();
                                    cx.new(|cx| InputState::new(window, cx).default_value(value))
                                };
                                let base = field(short(&extra.base_ref), window, cx);
                                let target = field(short(&extra.target_ref), window, cx);
                                let text = serde_json::to_string_pretty(&extra.checks)
                                    .unwrap_or_else(|_| "[]".into());
                                let checks =
                                    cx.new(|cx| TextareaState::new(window, cx).default_value(text));
                                let id = extra.repository_id.clone();
                                opening.update(cx, |card, cx| {
                                    card.editing = Some(Editing {
                                        id,
                                        base,
                                        target,
                                        checks,
                                    });
                                    cx.notify();
                                })
                            })
                        })
                        .child(
                            Pill::new(
                                format!("project_setup_card.repo.{}.remove", extra.repository_id),
                                "Remove",
                            )
                            .small()
                            .disabled(!can)
                            .on_press(move |_, cx| {
                                removing.update(cx, |card, cx| {
                                    card.save(
                                        |input| {
                                            input
                                                .repositories
                                                .retain(|extra| extra.repository_id != id)
                                        },
                                        cx,
                                    )
                                })
                            }),
                        )
                        .into_any_element(),
                );
            }
            if let Some(Editing {
                id,
                base,
                target,
                checks,
            }) = self.editing.clone()
            {
                let (saving, closing) = (me.clone(), me.clone());
                body.push(
                    div()
                        .semantic("project_setup_card.edit", Role::Group)
                        .aria_label(format!("Edit {}", self.name_of(&id)))
                        .flex()
                        .flex_col()
                        .gap(r(theme.space.s8))
                        .child(TextField::new("project_setup_card.edit.base", "Base branch", &base))
                        .child(TextField::new("project_setup_card.edit.target", "Target branch", &target))
                        .child(TextArea::new("project_setup_card.edit.checks", "Accepted checks (JSON array)", &checks))
                        .child(note(
                            "Checks run this repository's code after Evaluate or Integrate, as the team's own do.",
                            cx,
                        ))
                        .child(
                            div()
                                .flex()
                                .gap(r(theme.space.s8))
                                .child(
                                    Pill::new("project_setup_card.edit.save", "Save")
                                        .small()
                                        .disabled(!can)
                                        .on_press(move |_, cx| saving.update(cx, |card, cx| card.save_edit(cx))),
                                )
                                .child(Pill::new("project_setup_card.edit.cancel", "Cancel").small().on_press(
                                    move |_, cx| {
                                        closing.update(cx, |card, cx| {
                                            card.editing = None;
                                            cx.notify();
                                        })
                                    },
                                )),
                        )
                        .into_any_element(),
                );
            }
            match &self.adding {
                Some(picker) => {
                    body.push(
                        TextField::new(
                            "project_setup_card.branch",
                            "Branch of the repository to add",
                            &self.branch,
                        )
                        .into_any_element(),
                    );
                    body.push(picker.clone().into_any_element());
                }
                None => {
                    let opening = me.clone();
                    body.push(
                        div()
                            .child(
                                Pill::new("project_setup_card.add", "Add a repository")
                                    .small()
                                    .disabled(!can)
                                    .on_press(move |window, cx| {
                                        let card = opening.clone();
                                        let on_cloned: OnCloned =
                                            std::rc::Rc::new(move |repository, _, cx| {
                                                card.update(cx, |card, cx| {
                                                    card.add_repository(repository, cx)
                                                })
                                            });
                                        let picker = picker_for(on_cloned, window, cx);
                                        opening.update(cx, |card, cx| {
                                            card.adding = Some(picker);
                                            cx.notify();
                                        });
                                    }),
                            )
                            .into_any_element(),
                    );
                }
            }
            // Accounts, by provider, and moving a provider's agents to one of them.
            body.push(label("Accounts", cx));
            body.push(note(
                "The project's agents use only the accounts switched on. None on means any.",
                cx,
            ));
            let chosen = self
                .draft
                .clone()
                .unwrap_or_else(|| setup.account_ids.clone());
            for account in &self.accounts {
                let on = chosen.contains(&account.id);
                let (choosing, id) = (me.clone(), account.id.clone());
                body.push(
                    div()
                        .min_h(r(36.))
                        .flex()
                        .items_center()
                        .justify_between()
                        .gap(r(theme.space.s8))
                        .type_style(&theme.typography.desktop.small)
                        .text_color(hsla(colors.text.primary))
                        .child(format!(
                            "{} · {}",
                            account.label,
                            provider_name(account.provider)
                        ))
                        .child(
                            Toggle::new(
                                format!("project_setup_card.account.{}", account.id),
                                account.label.clone(),
                                on,
                            )
                            .on_toggle(move |on, _, cx| {
                                choosing.update(cx, |card, cx| {
                                    let saved = card
                                        .setup
                                        .as_ref()
                                        .map(|setup| setup.account_ids.clone())
                                        .unwrap_or_default();
                                    let draft = card.draft.get_or_insert(saved);
                                    draft.retain(|known| *known != id);
                                    if on {
                                        draft.push(id.clone());
                                    }
                                    cx.notify();
                                })
                            }),
                        )
                        .into_any_element(),
                );
            }
            if self
                .draft
                .as_ref()
                .is_some_and(|draft| *draft != setup.account_ids)
            {
                let (saving, dropping) = (me.clone(), me.clone());
                body.push(
                    div()
                        .flex()
                        .gap(r(theme.space.s8))
                        .child(
                            Pill::new("project_setup_card.accounts.save", "Save accounts")
                                .small()
                                .disabled(!can)
                                .on_press(move |_, cx| {
                                    saving.update(cx, |card, cx| {
                                        let Some(draft) = card.draft.take() else {
                                            return;
                                        };
                                        card.save(move |input| input.account_ids = draft, cx)
                                    })
                                }),
                        )
                        .child(
                            Pill::new("project_setup_card.accounts.cancel", "Cancel")
                                .small()
                                .on_press(move |_, cx| {
                                    dropping.update(cx, |card, cx| {
                                        card.draft = None;
                                        cx.notify();
                                    })
                                }),
                        )
                        .into_any_element(),
                );
            }
            for provider in [Provider::Claude, Provider::Codex] {
                let allowed: Vec<&AccountInfo> = self
                    .accounts
                    .iter()
                    .filter(|account| {
                        account.provider == provider && setup.account_ids.contains(&account.id)
                    })
                    .collect();
                if allowed.len() < 2 {
                    continue;
                }
                let pills: Vec<AnyElement> = allowed
                    .into_iter()
                    .map(|account| {
                        let (moving, target) = (me.clone(), account.id.clone());
                        Pill::new(
                            format!(
                                "project_setup_card.move.{}.{}",
                                provider_name(provider).to_lowercase(),
                                account.id
                            ),
                            account.label.clone(),
                        )
                        .small()
                        .disabled(!can)
                        .on_press(move |_, cx| {
                            moving.update(cx, |card, cx| {
                                card.move_agents(provider, target.clone(), cx)
                            })
                        })
                        .into_any_element()
                    })
                    .collect();
                body.push(
                    div()
                        .flex()
                        .flex_wrap()
                        .items_center()
                        .gap(r(theme.space.s8))
                        .child(note(
                            format!("Move {} agents to", provider_name(provider)),
                            cx,
                        ))
                        .children(pills)
                        .into_any_element(),
                );
            }
            // The lead's permission.
            let toggling = me.clone();
            body.push(
                div()
                    .min_h(r(36.))
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap(r(theme.space.s8))
                    .type_style(&theme.typography.desktop.small)
                    .text_color(hsla(colors.text.primary))
                    .child("Lead may create agents without asking")
                    .child(
                        Toggle::new(
                            "project_setup_card.lead_may_create",
                            "Lead may create agents without asking",
                            setup.lead_may_create,
                        )
                        .on_toggle(move |on, _, cx| {
                            toggling.update(cx, |card, cx| {
                                card.save(|input| input.lead_may_create = on, cx)
                            })
                        }),
                    )
                    .into_any_element(),
            );
        }
        div()
            .semantic("project_setup_card", Role::Group)
            .aria_label("Setup")
            .mt(r(theme.space.s16))
            .p(r(theme.space.s16))
            .rounded(r(theme.radius.card))
            .bg(hsla(colors.surface.sunk))
            .flex()
            .flex_col()
            .gap(r(theme.space.s8))
            .child(
                div()
                    .type_style(&theme.typography.desktop.ui_strong)
                    .text_color(hsla(colors.text.primary))
                    .child("Setup"),
            )
            .child(line("project_setup_card.state", Role::Status, said, cx))
            .children(
                self.problem
                    .clone()
                    .map(|text| problem("project_setup_card.problem", text, cx)),
            )
            .children(body)
    }
}

/// `refs/heads/main` as `main`.
fn short(branch: &str) -> &str {
    branch.strip_prefix("refs/heads/").unwrap_or(branch)
}
