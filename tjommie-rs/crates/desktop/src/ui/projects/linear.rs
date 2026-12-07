//! A project's Linear card (Linear per project, task 6): connect a Linear account and team, optionally only some Linear
//! projects or labels, change or disconnect it, and see what it watches. The host PC's daemon reads Linear.

use std::time::Duration;

use client::RpcError;
use gpui::{
    AnyElement, App, AppContext as _, Context, Entity, IntoElement, ParentElement as _, Render,
    Role, SharedString, StatefulInteractiveElement as _, Styled as _, Task, Window, div,
};
use gpui_kit::component::WindowExt as _;
use protocol::ErrorCode;
use protocol::linear::{
    LinearAccount, LinearAccountId, LinearTeam, LinearTeamFilters, LinearTeamParams,
    ProjectLinearLink, ProjectLinearState, SetProjectLinear,
};
use protocol::projects::ProjectId;
use protocol::wire::{Empty, method};

use super::{line, pill};
use crate::guard::guarded_async;
use crate::model::connection::RequestError;
use crate::model::format::time_ago;
use crate::model::labels::error_text;
use crate::semantic::SemanticExt as _;
use crate::ui::fields::problem;
use crate::ui::primitives::button::{Pill, PillVariant};
use crate::ui::primitives::dialog::{open_confirm, open_dialog, title};
use crate::ui::store;
use crate::ui::style::{TypeExt as _, hsla, palette, r, theme};

/// `project`'s card, kept while the page shows that project on that PC.
pub(super) fn card(project: &str, window: &mut Window, cx: &mut App) -> AnyElement {
    let host = store::state(cx).host.clone().unwrap_or_default();
    let key = SharedString::from(format!("projects.linear.{host}.{project}"));
    let project = project.to_owned();
    window
        .use_keyed_state(key, cx, move |_, cx| LinearCard::new(project, cx))
        .into_any_element()
}

pub(super) struct LinearCard {
    project_id: String,
    /// `None` until first read.
    state: Option<ProjectLinearState>,
    unsupported: bool,
    problem: Option<SharedString>,
    busy: bool,
    /// Reads the link again every minute while the card shows, so a refresh the daemon did in the background appears.
    _poll: Task<()>,
}

/// How often a showing card reads its project's Linear state again.
const POLL: Duration = Duration::from_secs(60);

impl LinearCard {
    fn new(project_id: String, cx: &mut Context<Self>) -> Self {
        let poll = cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(POLL).await;
                if this.update(cx, |this, cx| this.reload(cx)).is_err() {
                    break;
                }
            }
        });
        let mut card = LinearCard {
            project_id,
            state: None,
            unsupported: false,
            problem: None,
            busy: false,
            _poll: poll,
        };
        card.reload(cx);
        card
    }

    fn reload(&mut self, cx: &mut Context<Self>) {
        let call = store::request::<method::ProjectsLinear>(
            cx,
            ProjectId {
                project_id: self.project_id.clone(),
            },
        );
        cx.spawn(async move |this, cx| {
            guarded_async("read a project's Linear link", async move {
                let read = call.await;
                let _ = this.update(cx, |this, cx| {
                    this.take(read);
                    cx.notify();
                });
            })
            .await;
        })
        .detach();
    }

    fn take(&mut self, answer: Result<ProjectLinearState, RequestError>) {
        match answer {
            Ok(state) => {
                self.state = Some(state);
                self.problem = None;
            }
            Err(RequestError::Rpc(RpcError::Daemon {
                code: ErrorCode::UnknownMethod,
                ..
            })) => self.unsupported = true,
            Err(error) => self.problem = Some(error_text(&error).into()),
        }
    }

    /// Keeps `link` (or disconnects with `None`); the answer is the card's new state.
    fn set(&mut self, link: Option<ProjectLinearLink>, cx: &mut Context<Self>) {
        if self.busy {
            return;
        }
        self.busy = true;
        let call = store::request::<method::ProjectsSetLinear>(
            cx,
            SetProjectLinear {
                project_id: self.project_id.clone(),
                link,
            },
        );
        cx.spawn(async move |this, cx| {
            guarded_async("change a project's Linear link", async move {
                let answer = call.await;
                let _ = this.update(cx, |this, cx| {
                    this.busy = false;
                    this.take(answer);
                    cx.notify();
                });
            })
            .await;
        })
        .detach();
    }

    fn said(&self) -> String {
        if self.unsupported {
            return "Update Tjommie on that PC to use Linear.".to_owned();
        }
        let Some(state) = &self.state else {
            return "Reading…".to_owned();
        };
        let Some(linear) = &state.linear else {
            return "Not connected.".to_owned();
        };
        let team = format!("{} ({})", linear.team_key, linear.team_name);
        if let Some(problem) = &linear.problem {
            return format!("{team}: {problem}");
        }
        let tickets = if linear.watching == 1 {
            "ticket"
        } else {
            "tickets"
        };
        let read = linear
            .read_at
            .as_deref()
            .map(|at| format!(" · read {}", time_ago(at, &jiff::Zoned::now())))
            .unwrap_or_default();
        format!(
            "Watching {} open {tickets} in {team}{read}",
            linear.watching
        )
    }
}

impl Render for LinearCard {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let card = cx.entity();
        let linked = self.state.as_ref().and_then(|state| state.linear.clone());
        let can = !self.busy && !self.unsupported && self.state.is_some();
        let mut actions: Vec<AnyElement> = Vec::new();
        match &linked {
            None => actions.push(pill(
                "project_linear.connect",
                "Connect Linear",
                true,
                can,
                {
                    let card = card.clone();
                    move |window, cx| open_connect(card.clone(), None, window, cx)
                },
            )),
            Some(linear) => {
                let (change, off, link) = (card.clone(), card.clone(), linear.link.clone());
                actions.push(pill(
                    "project_linear.change",
                    "Change",
                    false,
                    can,
                    move |window, cx| open_connect(change.clone(), Some(link.clone()), window, cx),
                ));
                actions.push(pill("project_linear.off", "Disconnect", false, can, move |window, cx| {
                    let off = off.clone();
                    open_confirm(
                        window,
                        cx,
                        "Stop watching Linear for this project?",
                        "Its agents stop seeing its Linear tickets. The Linear account stays in Settings.",
                        "Disconnect",
                        true,
                        move |_, cx| off.update(cx, |card, cx| card.set(None, cx)),
                    );
                }));
            }
        }
        let theme = theme(cx);
        let colors = palette(cx);
        div()
            .semantic("project_linear", Role::Group)
            .aria_label("Linear")
            .p(r(theme.space.s16))
            .rounded(r(theme.radius.card))
            .bg(hsla(colors.surface.sunk))
            .flex()
            .flex_col()
            .gap(r(theme.space.s8))
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .justify_between()
                    .gap(r(theme.space.s12))
                    .child(
                        div()
                            .min_w_0()
                            .flex()
                            .flex_col()
                            .gap(r(theme.space.s4))
                            .child(
                                div()
                                    .type_style(&theme.typography.desktop.label)
                                    .text_color(hsla(colors.text.primary))
                                    .child("Linear"),
                            )
                            .child(line("project_linear.state", Role::Status, self.said(), cx)),
                    )
                    .child(div().flex().gap(r(theme.space.s8)).children(actions)),
            )
            .children(
                self.problem
                    .clone()
                    .map(|said| problem("project_linear.problem", said, cx)),
            )
    }
}

/// What pressing one of the dialog's choices does.
type Press = Box<dyn Fn(&mut Window, &mut App)>;

/// The Connect (or Change) dialog's choices as they are read and picked.
#[derive(Default)]
struct Connecting {
    accounts: Option<Vec<LinearAccount>>,
    account: Option<String>,
    teams: Option<Vec<LinearTeam>>,
    team: Option<String>,
    filters: Option<LinearTeamFilters>,
    projects: Vec<String>,
    labels: Vec<String>,
    busy: bool,
    problem: Option<SharedString>,
}

fn fail(form: &Entity<Connecting>, error: &RequestError, cx: &mut App) {
    let said: SharedString = error_text(error).into();
    form.update(cx, |form, cx| {
        form.busy = false;
        form.problem = Some(said);
        cx.notify();
    });
}

fn read_teams(form: Entity<Connecting>, account: String, cx: &mut App) {
    let call = store::request::<method::LinearTeams>(
        cx,
        LinearAccountId {
            account_id: account,
        },
    );
    cx.spawn(async move |cx| {
        guarded_async("read Linear teams", async move {
            let read = call.await;
            cx.update(|cx| match read {
                Ok(teams) => {
                    let team = form.read(cx).team.clone();
                    form.update(cx, |form, cx| {
                        form.teams = Some(teams);
                        cx.notify();
                    });
                    if let Some(team) = team {
                        read_filters(form.clone(), team, cx);
                    }
                }
                Err(error) => fail(&form, &error, cx),
            });
        })
        .await;
    })
    .detach();
}

fn read_filters(form: Entity<Connecting>, team: String, cx: &mut App) {
    let Some(account) = form.read(cx).account.clone() else {
        return;
    };
    let call = store::request::<method::LinearTeamFilters>(
        cx,
        LinearTeamParams {
            account_id: account,
            team_id: team,
        },
    );
    cx.spawn(async move |cx| {
        guarded_async("read a Linear team's projects and labels", async move {
            let read = call.await;
            cx.update(|cx| match read {
                Ok(filters) => form.update(cx, |form, cx| {
                    form.filters = Some(filters);
                    cx.notify();
                }),
                Err(error) => fail(&form, &error, cx),
            });
        })
        .await;
    })
    .detach();
}

fn open_connect(
    card: Entity<LinearCard>,
    current: Option<ProjectLinearLink>,
    window: &mut Window,
    cx: &mut App,
) {
    let form = cx.new(|_| Connecting {
        account: current.as_ref().map(|link| link.account_id.clone()),
        team: current.as_ref().map(|link| link.team_id.clone()),
        projects: current
            .as_ref()
            .map(|link| link.project_ids.clone())
            .unwrap_or_default(),
        labels: current
            .as_ref()
            .map(|link| link.label_ids.clone())
            .unwrap_or_default(),
        ..Connecting::default()
    });
    let call = store::request::<method::LinearAccounts>(cx, Empty {});
    {
        let form = form.clone();
        cx.spawn(async move |cx| {
            guarded_async("read Linear accounts", async move {
                let read = call.await;
                cx.update(|cx| match read {
                    Ok(accounts) => {
                        // The only account, or the one already linked, is chosen.
                        let chosen =
                            form.read(cx)
                                .account
                                .clone()
                                .or_else(|| match accounts.as_slice() {
                                    [only] => Some(only.id.clone()),
                                    _ => None,
                                });
                        form.update(cx, |form, cx| {
                            form.accounts = Some(accounts);
                            form.account = chosen.clone();
                            cx.notify();
                        });
                        if let Some(account) = chosen {
                            read_teams(form.clone(), account, cx);
                        }
                    }
                    Err(error) => fail(&form, &error, cx),
                });
            })
            .await;
        })
        .detach();
    }
    let handle = window.window_handle();
    open_dialog(window, cx, move |surface, window, cx| {
        let theme = theme(cx);
        let colors = palette(cx);
        let state = form.read(cx);
        let heading = |text: &'static str| {
            div()
                .pt(r(theme.space.s8))
                .type_style(&theme.typography.desktop.label)
                .text_color(hsla(colors.text.tertiary))
                .child(text)
        };
        let choice = |id: String, label: String, on: bool, press: Press| {
            Pill::new(id, label)
                .small()
                .variant(if on {
                    PillVariant::Primary
                } else {
                    PillVariant::Grey
                })
                .on_press(move |window, cx| press(window, cx))
                .into_any_element()
        };
        let row = |children: Vec<AnyElement>| {
            div()
                .flex()
                .flex_wrap()
                .gap(r(theme.space.s6))
                .children(children)
        };
        let mut body = div().flex().flex_col().gap(r(theme.space.s6));
        let ready = match &state.accounts {
            None => {
                body = body.child(line(
                    "project_linear.loading",
                    Role::Status,
                    "Reading your Linear accounts…",
                    cx,
                ));
                false
            }
            Some(accounts) if accounts.is_empty() => {
                body = body.child(line(
                    "project_linear.no_account",
                    Role::Paragraph,
                    "Add a Linear account in Settings, Accounts first.",
                    cx,
                ));
                false
            }
            Some(accounts) => {
                let picks = accounts
                    .iter()
                    .map(|account| {
                        let (form, id) = (form.clone(), account.id.clone());
                        choice(
                            format!("project_linear.account.{}", account.id),
                            format!("{} · {}", account.name, account.email),
                            state.account.as_deref() == Some(account.id.as_str()),
                            Box::new(move |_, cx| {
                                form.update(cx, |form, cx| {
                                    form.account = Some(id.clone());
                                    form.teams = None;
                                    form.team = None;
                                    form.filters = None;
                                    form.projects.clear();
                                    form.labels.clear();
                                    cx.notify();
                                });
                                read_teams(form.clone(), id.clone(), cx);
                            }),
                        )
                    })
                    .collect();
                body = body.child(heading("Account")).child(row(picks));
                if let Some(teams) = &state.teams {
                    let picks = teams
                        .iter()
                        .map(|team| {
                            let (form, id) = (form.clone(), team.id.clone());
                            choice(
                                format!("project_linear.team.{}", team.id),
                                format!("{} ({})", team.name, team.key),
                                state.team.as_deref() == Some(team.id.as_str()),
                                Box::new(move |_, cx| {
                                    form.update(cx, |form, cx| {
                                        form.team = Some(id.clone());
                                        form.filters = None;
                                        form.projects.clear();
                                        form.labels.clear();
                                        cx.notify();
                                    });
                                    read_filters(form.clone(), id.clone(), cx);
                                }),
                            )
                        })
                        .collect();
                    body = body.child(heading("Team")).child(row(picks));
                }
                if let Some(filters) = &state.filters {
                    let toggles = |kind: &'static str,
                                   list: &[protocol::linear::LinearChoice],
                                   chosen: &[String]|
                     -> Vec<AnyElement> {
                        list.iter()
                            .map(|each| {
                                let (form, id) = (form.clone(), each.id.clone());
                                choice(
                                    format!("project_linear.{kind}.{}", each.id),
                                    each.name.clone(),
                                    chosen.contains(&each.id),
                                    Box::new(move |_, cx| {
                                        form.update(cx, |form, cx| {
                                            let list = if kind == "project" {
                                                &mut form.projects
                                            } else {
                                                &mut form.labels
                                            };
                                            match list.iter().position(|each| *each == id) {
                                                Some(at) => {
                                                    list.remove(at);
                                                }
                                                None => list.push(id.clone()),
                                            }
                                            cx.notify();
                                        })
                                    }),
                                )
                            })
                            .collect()
                    };
                    if !filters.projects.is_empty() {
                        body = body
                            .child(heading("Only these Linear projects (optional)"))
                            .child(row(toggles("project", &filters.projects, &state.projects)));
                    }
                    if !filters.labels.is_empty() {
                        body = body
                            .child(heading("Only these labels (optional)"))
                            .child(row(toggles("label", &filters.labels, &state.labels)));
                    }
                }
                true
            }
        };
        let can_save = ready && !state.busy && state.account.is_some() && state.team.is_some();
        let save = ready.then(|| {
            let (form, card) = (form.clone(), card.clone());
            Pill::new("project_linear.save", "Save")
                .variant(PillVariant::Primary)
                .disabled(!can_save)
                .on_press(move |_, cx| {
                    let state = form.read(cx);
                    let (Some(account), Some(team)) = (state.account.clone(), state.team.clone())
                    else {
                        return;
                    };
                    let link = ProjectLinearLink {
                        account_id: account,
                        team_id: team,
                        project_ids: state.projects.clone(),
                        label_ids: state.labels.clone(),
                    };
                    let project_id = card.read(cx).project_id.clone();
                    form.update(cx, |form, cx| {
                        form.busy = true;
                        form.problem = None;
                        cx.notify();
                    });
                    let call = store::request::<method::ProjectsSetLinear>(
                        cx,
                        SetProjectLinear {
                            project_id,
                            link: Some(link),
                        },
                    );
                    let (form, card) = (form.clone(), card.clone());
                    cx.spawn(async move |cx| {
                        guarded_async("connect a project to Linear", async move {
                            let answer = call.await;
                            cx.update(|cx| match answer {
                                Ok(state) => {
                                    card.update(cx, |card, cx| {
                                        card.take(Ok(state));
                                        cx.notify();
                                    });
                                    let _ =
                                        handle.update(cx, |_, window, cx| window.close_dialog(cx));
                                }
                                Err(error) => fail(&form, &error, cx),
                            });
                        })
                        .await;
                    })
                    .detach();
                })
        });
        surface
            .w(window.rem_size() * 30.)
            .title(title("Connect Linear", cx))
            .on_ok(|_, _, _| false)
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(r(theme.space.s8))
                    .child(line(
                        "project_linear.intro",
                        Role::Paragraph,
                        "Every agent in this project sees the team's open tickets and can read them in full. Read only.",
                        cx,
                    ))
                    .child(body),
            )
            .problem(state.problem.clone().map(|why| problem("project_linear.form_problem", why, cx)))
            .footer(
                div()
                    .flex()
                    .justify_end()
                    .gap(r(theme.space.s8))
                    .child(Pill::new("project_linear.cancel", "Cancel").on_press(|window, cx| window.close_dialog(cx)))
                    .children(save),
            )
    });
}
