//! A new team's repository from GitHub (the owner's 0.7.x experiment): sign in to a GitHub account, search its
//! repositories, and clone one onto this computer, where it becomes the team's repository. The host keeps each login in
//! a folder of its own, so several accounts never mix, and only lists and clones with them.

use std::rc::Rc;
use std::time::Duration;

use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, AnyWindowHandle, App, AppContext as _, Context, Entity, IntoElement,
    ParentElement as _, Render, Role, SharedString, StatefulInteractiveElement as _, Styled as _,
    Subscription, Task, Window, div,
};
use gpui_kit::component::input::{InputEvent, InputState};
use protocol::github::{GithubClone, GithubLogin, GithubRepo, GithubSignIn, GithubSignInState};
use protocol::projects::ProjectRepository;
use protocol::wire::{Empty, Id, method};

use super::editors::{note, picker};
use super::line;
use crate::guard::{guarded, guarded_async};
use crate::model::labels::error_text;
use crate::semantic::SemanticExt as _;
use crate::ui::fields::{TextField, label, problem};
use crate::ui::primitives::button::{Pill, PillVariant};
use crate::ui::store;
use crate::ui::style::{TypeExt as _, hsla, palette, r, theme};

/// How many matching repositories the list shows at once; the search narrows the rest.
const SHOWN: usize = 8;
const POLL: Duration = Duration::from_secs(2);

/// What the team's form is told when a repository is cloned and registered.
pub(super) type OnCloned = Rc<dyn Fn(ProjectRepository, &mut Window, &mut App)>;

pub(super) struct GithubPicker {
    /// The signed-in logins; `None` while they are read.
    accounts: Option<Vec<String>>,
    login: Option<String>,
    /// The sign-in waiting for the owner: its code.
    signing: Option<GithubSignIn>,
    /// The chosen login's repositories; `None` while they are read.
    repos: Option<Vec<GithubRepo>>,
    search: Entity<InputState>,
    /// The repository being cloned, `owner/name`.
    cloning: Option<String>,
    problem: Option<SharedString>,
    window: AnyWindowHandle,
    on_cloned: OnCloned,
    _poll: Option<Task<()>>,
    _search: Subscription,
}

pub(super) fn picker_for(
    on_cloned: OnCloned,
    window: &mut Window,
    cx: &mut App,
) -> Entity<GithubPicker> {
    let search = cx.new(|cx| InputState::new(window, cx));
    let handle = window.window_handle();
    let picker = cx.new(|cx| GithubPicker {
        accounts: None,
        login: None,
        signing: None,
        repos: None,
        _search: cx.subscribe(&search, |_, _, event: &InputEvent, cx| {
            guarded("search GitHub repositories", || {
                if matches!(event, InputEvent::Change) {
                    cx.notify();
                }
            });
        }),
        search,
        cloning: None,
        problem: None,
        window: handle,
        on_cloned,
        _poll: None,
    });
    picker.update(cx, |picker, cx| picker.read_accounts(None, cx));
    picker
}

impl GithubPicker {
    /// Reads the logins, then chooses `chosen` (a login just signed in), else the one in use, else the first.
    fn read_accounts(&mut self, chosen: Option<String>, cx: &mut Context<Self>) {
        let call = store::request::<method::GithubAccounts>(cx, Empty {});
        cx.spawn(async move |this, cx| {
            guarded_async("read the GitHub accounts", async move {
                let read = call.await;
                let _ = this.update(cx, |this, cx| {
                    match read {
                        Ok(accounts) => {
                            let logins: Vec<String> =
                                accounts.into_iter().map(|account| account.login).collect();
                            let next = chosen
                                .filter(|login| logins.contains(login))
                                .or_else(|| {
                                    this.login.clone().filter(|login| logins.contains(login))
                                })
                                .or_else(|| logins.first().cloned());
                            this.accounts = Some(logins);
                            if next != this.login || this.repos.is_none() {
                                this.choose(next, cx);
                            }
                        }
                        Err(error) => {
                            this.accounts = Some(Vec::new());
                            this.problem = Some(error_text(&error).into());
                        }
                    }
                    cx.notify();
                });
            })
            .await;
        })
        .detach();
    }

    fn choose(&mut self, login: Option<String>, cx: &mut Context<Self>) {
        self.login = login.clone();
        self.repos = None;
        let Some(login) = login else { return };
        let call = store::request::<method::GithubRepos>(
            cx,
            GithubLogin {
                login: login.clone(),
            },
        );
        cx.spawn(async move |this, cx| {
            guarded_async("list a GitHub account's repositories", async move {
                let read = call.await;
                let _ = this.update(cx, |this, cx| {
                    if this.login.as_deref() != Some(login.as_str()) {
                        return;
                    }
                    match read {
                        Ok(repos) => this.repos = Some(repos),
                        Err(error) => {
                            this.repos = Some(Vec::new());
                            this.problem = Some(error_text(&error).into());
                        }
                    }
                    cx.notify();
                });
            })
            .await;
        })
        .detach();
    }

    /// Starts a sign-in on the host: GitHub's page opens in its browser with the code on its clipboard, and this asks
    /// every two seconds until the owner approved it there or it failed.
    fn sign_in(&mut self, cx: &mut Context<Self>) {
        if self.signing.is_some() {
            return;
        }
        self.problem = None;
        let call = store::request::<method::GithubSignIn>(cx, Empty {});
        self._poll = Some(cx.spawn(async move |this, cx| {
            guarded_async("sign in to GitHub", async move {
                let started = call.await;
                let id = match started {
                    Ok(signing) => {
                        let id = signing.id.clone();
                        if this
                            .update(cx, |this, cx| {
                                this.signing = Some(signing);
                                cx.notify();
                            })
                            .is_err()
                        {
                            return;
                        }
                        id
                    }
                    Err(error) => {
                        let _ = this.update(cx, |this, cx| {
                            this.problem = Some(error_text(&error).into());
                            cx.notify();
                        });
                        return;
                    }
                };
                loop {
                    cx.background_executor().timer(POLL).await;
                    let Ok(call) = this.update(cx, |_, cx| {
                        store::request::<method::GithubSignInStatus>(cx, Id { id: id.clone() })
                    }) else {
                        return;
                    };
                    let status = call.await;
                    let done = this.update(cx, |this, cx| {
                        let finished = match status {
                            Ok(status) => match status.state {
                                GithubSignInState::Pending => false,
                                GithubSignInState::Done => {
                                    this.read_accounts(status.login, cx);
                                    true
                                }
                                GithubSignInState::Failed => {
                                    this.problem = status.message.map(SharedString::from);
                                    true
                                }
                            },
                            Err(error) => {
                                this.problem = Some(error_text(&error).into());
                                true
                            }
                        };
                        if finished {
                            this.signing = None;
                            cx.notify();
                        }
                        finished
                    });
                    if done.unwrap_or(true) {
                        return;
                    }
                }
            })
            .await;
        }));
        cx.notify();
    }

    fn clone_repo(&mut self, repo: String, cx: &mut Context<Self>) {
        let Some(login) = self.login.clone() else {
            return;
        };
        if self.cloning.is_some() {
            return;
        }
        self.cloning = Some(repo.clone());
        self.problem = None;
        let call = store::request::<method::GithubClone>(cx, GithubClone { login, repo });
        cx.spawn(async move |this, cx| {
            guarded_async("clone a GitHub repository", async move {
                let cloned = call.await;
                let _ = this.update(cx, |this, cx| {
                    this.cloning = None;
                    match cloned {
                        Ok(repository) => {
                            let (window, on_cloned) = (this.window, this.on_cloned.clone());
                            cx.defer(move |cx| {
                                let _ = window.update(cx, |_, window, cx| {
                                    guarded("choose the cloned repository", || {
                                        on_cloned(repository, window, cx)
                                    });
                                });
                            });
                        }
                        Err(error) => this.problem = Some(error_text(&error).into()),
                    }
                    cx.notify();
                });
            })
            .await;
        })
        .detach();
    }
}

/// The repositories whose name holds every word of `search`, ignoring case, most recently updated first (GitHub's
/// order), and how many more match than are shown.
pub(super) fn matching<'a>(repos: &'a [GithubRepo], search: &str) -> (Vec<&'a GithubRepo>, usize) {
    let words: Vec<String> = search.split_whitespace().map(str::to_lowercase).collect();
    let all: Vec<&GithubRepo> = repos
        .iter()
        .filter(|repo| {
            let name = repo.full_name.to_lowercase();
            words.iter().all(|word| name.contains(word))
        })
        .collect();
    let more = all.len().saturating_sub(SHOWN);
    (all.into_iter().take(SHOWN).collect(), more)
}

impl Render for GithubPicker {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let me = cx.entity();
        let space = theme(cx).space.s8;
        let mut body: Vec<AnyElement> = Vec::new();
        match (&self.accounts, &self.signing) {
            (_, Some(signing)) => {
                body.push(line(
                    "project_form.github.code",
                    Role::Status,
                    format!(
                        "Enter the code {} on the GitHub page that opened ({}). It's on your clipboard.",
                        signing.code, signing.url
                    ),
                    cx,
                ));
                body.push(note("Waiting for GitHub…", cx));
            }
            (None, None) => body.push(note("Checking your GitHub accounts…", cx)),
            (Some(accounts), None) => {
                let signing_in = me.clone();
                let sign_in = Pill::new(
                    "project_form.github.sign_in",
                    if accounts.is_empty() {
                        "Sign in to GitHub"
                    } else {
                        "Add a GitHub account"
                    },
                )
                .variant(if accounts.is_empty() {
                    PillVariant::Primary
                } else {
                    PillVariant::Grey
                })
                .on_press(move |_, cx| signing_in.update(cx, |this, cx| this.sign_in(cx)));
                let account: Option<AnyElement> = (!accounts.is_empty()).then(|| {
                    let choosing = me.clone();
                    picker(
                        "project_form.github.account",
                        "GitHub account",
                        self.login.clone().unwrap_or_default(),
                        self.cloning.is_none(),
                        self.login.clone().unwrap_or_default(),
                        accounts
                            .iter()
                            .map(|login| (login.clone(), login.clone()))
                            .collect(),
                        move |chosen, cx| {
                            choosing.update(cx, |this, cx| {
                                this.choose(Some(chosen), cx);
                                cx.notify();
                            })
                        },
                        window,
                        cx,
                    )
                });
                body.push(
                    div()
                        .flex()
                        .flex_wrap()
                        .items_end()
                        .gap(r(space))
                        .children(
                            account.map(|account| div().flex_1().min_w(r(160.)).child(account)),
                        )
                        .child(sign_in)
                        .into_any_element(),
                );
                if accounts.is_empty() {
                    body.push(note(
                        "Sign in to pick a repository from your GitHub account. Tjommie clones it into Tjommie Projects \
                         in your home folder. Tjommie uses this login only to list and clone, and doesn't give it to your agents.",
                        cx,
                    ));
                }
            }
        }
        if self.signing.is_none() && self.login.is_some() {
            body.push(
                TextField::new(
                    "project_form.github.search",
                    "Search repositories",
                    &self.search,
                )
                .into_any_element(),
            );
            match &self.repos {
                None => body.push(note("Loading repositories…", cx)),
                Some(repos) if repos.is_empty() => {
                    body.push(note("No repositories on this account.", cx))
                }
                Some(repos) => {
                    let search = self.search.read(cx).value().to_string();
                    let (shown, more) = matching(repos, &search);
                    if shown.is_empty() {
                        body.push(note("No repository matches that.", cx));
                    }
                    for repo in shown {
                        let theme = theme(cx);
                        let cloning = self.cloning.as_deref() == Some(repo.full_name.as_str());
                        let (cloner, name) = (me.clone(), repo.full_name.clone());
                        let colors = palette(cx);
                        body.push(
                            div()
                                .semantic(
                                    format!("project_form.github.repo.{}", repo.full_name),
                                    Role::ListItem,
                                )
                                .aria_label(repo.full_name.clone())
                                .flex()
                                .items_center()
                                .justify_between()
                                .gap(r(space))
                                .child(
                                    div()
                                        .min_w_0()
                                        .flex()
                                        .flex_col()
                                        .child(
                                            div()
                                                .truncate()
                                                .type_style(&theme.typography.desktop.ui)
                                                .text_color(hsla(colors.text.primary))
                                                .child(repo.full_name.clone()),
                                        )
                                        .when_some(
                                            repo.description
                                                .clone()
                                                .filter(|text| !text.is_empty()),
                                            |column, text| {
                                                column.child(
                                                    div()
                                                        .truncate()
                                                        .type_style(&theme.typography.desktop.meta)
                                                        .text_color(hsla(colors.text.secondary))
                                                        .child(text),
                                                )
                                            },
                                        ),
                                )
                                .child(
                                    div()
                                        .flex()
                                        .flex_none()
                                        .items_center()
                                        .gap(r(space))
                                        .when(repo.private, |row| {
                                            row.child(
                                                div()
                                                    .type_style(&theme.typography.desktop.meta)
                                                    .text_color(hsla(colors.text.secondary))
                                                    .child("Private"),
                                            )
                                        })
                                        .child(
                                            Pill::new(
                                                format!(
                                                    "project_form.github.clone.{}",
                                                    repo.full_name
                                                ),
                                                if cloning { "Cloning…" } else { "Clone" },
                                            )
                                            .small()
                                            .disabled(self.cloning.is_some())
                                            .on_press(
                                                move |_, cx| {
                                                    cloner.update(cx, |this, cx| {
                                                        this.clone_repo(name.clone(), cx)
                                                    })
                                                },
                                            ),
                                        ),
                                )
                                .into_any_element(),
                        );
                    }
                    if more > 0 {
                        body.push(note(format!("{more} more. Search to narrow the list."), cx));
                    }
                }
            }
        }
        div()
            .semantic("project_form.github", Role::Group)
            .aria_label("From GitHub")
            .flex()
            .flex_col()
            .gap(r(space))
            .child(label("From GitHub", cx))
            .children(body)
            .children(
                self.problem
                    .clone()
                    .map(|text| problem("project_form.github.problem", text, cx)),
            )
    }
}
