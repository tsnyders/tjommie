//! The side panel's Project pane, for an agent in an active project: the project's repositories, open tasks and
//! accounts, how full the agent's memory is, and the team. Each agent's pane keeps its data here, read when its chat
//! first shows and read again (the gauge, the drafts, the tasks) whenever a reply in that chat finishes.

use std::collections::HashMap;

use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, App, AppContext as _, Context, Entity, Global, InteractiveElement as _,
    IntoElement, ParentElement as _, Render, Role, SharedString, StatefulInteractiveElement as _,
    Styled as _, Window, div, px,
};
use protocol::model::{Bot, MessageStatus};
use protocol::project_chat::{AgentDraft, BotDescription, ChatContext};
use protocol::project_setup::ProjectSetup;
use protocol::projects::{
    Project, ProjectId, ProjectRepository, ProjectRole, ProjectState, TaskState,
};
use protocol::wire::{Empty, Id, method};

use crate::guard::guarded_async;
use crate::model::labels::model_label;
use crate::semantic::SemanticExt as _;
use crate::ui::shell::route::{Navigate as _, Route};
use crate::ui::store;
use crate::ui::style::{TypeExt as _, hsla, palette, r, theme};

/// What Ask the lead starts the lead's draft with.
pub const ASK_LEAD: &str = "Draft an agent for this project: ";

/// Above this share of its window, the memory is nearly full.
const NEARLY_FULL: f64 = 0.8;
pub const NEARLY_FULL_TEXT: &str =
    "Memory nearly full — the agent will start forgetting the start of the chat";

/// One agent's pane data.
pub struct ProjectPanel {
    bot_id: String,
    /// The bot's active project, once read; `None` while reading or when it is in none.
    project: Option<Project>,
    setup: Option<ProjectSetup>,
    repositories: Vec<ProjectRepository>,
    open_tasks: usize,
    /// The open tasks' titles, newest first (Describe it to AI shows them).
    open_titles: Vec<String>,
    descriptions: HashMap<String, String>,
    context: Option<ChatContext>,
    pub(crate) drafts: Vec<AgentDraft>,
    /// The bot's last finished reply the data was read after.
    seen: Option<String>,
    started: bool,
}

/// Every agent's pane data, kept while the app runs.
#[derive(Default)]
struct Panels(HashMap<String, Entity<ProjectPanel>>);

impl Global for Panels {}

/// The pane data for `bot_id`, made (and read) the first time its chat shows.
pub fn ensure(bot_id: &str, cx: &mut App) -> Entity<ProjectPanel> {
    if let Some(panel) = cx.default_global::<Panels>().0.get(bot_id) {
        return panel.clone();
    }
    let panel = cx.new(|_| ProjectPanel {
        bot_id: bot_id.to_owned(),
        project: None,
        setup: None,
        repositories: Vec::new(),
        open_tasks: 0,
        open_titles: Vec::new(),
        descriptions: HashMap::new(),
        context: None,
        drafts: Vec::new(),
        seen: None,
        started: false,
    });
    cx.default_global::<Panels>()
        .0
        .insert(bot_id.to_owned(), panel.clone());
    panel.update(cx, |panel, cx| panel.start(cx));
    panel
}

/// The chat with `bot_id` opened again: its pane data, if any, is read afresh (membership, setup, descriptions).
pub fn reopened(bot_id: &str, cx: &mut App) {
    let pane = cx
        .try_global::<Panels>()
        .and_then(|panels| panels.0.get(bot_id))
        .cloned();
    if let Some(pane) = pane {
        pane.update(cx, |pane, cx| pane.reload(cx));
    }
}

/// The chat with `bot_id` drew: after a reply its pane hasn't seen, the gauge, tasks and drafts are read again, whether
/// or not the side panel shows the pane (the draft cards sit above the message box).
pub fn follow(bot_id: &str, cx: &mut App) {
    let pane = cx
        .try_global::<Panels>()
        .and_then(|panels| panels.0.get(bot_id))
        .cloned();
    if let Some(pane) = pane {
        pane.update(cx, |pane, cx| pane.follow_replies(cx));
    }
}

/// Whether `bot_id` is known to be in an active project (its pane data has been read).
pub fn in_project(bot_id: &str, cx: &App) -> bool {
    cx.try_global::<Panels>()
        .and_then(|panels| panels.0.get(bot_id))
        .is_some_and(|panel| panel.read(cx).project.is_some())
}

/// The active project `bot_id` is in, with the account ids it allows (empty allows any), once its pane has read it.
pub fn project_of(bot_id: &str, cx: &App) -> Option<(Project, Vec<String>)> {
    let pane = cx.try_global::<Panels>()?.0.get(bot_id)?.read(cx);
    let project = pane.project.clone()?;
    let allowed = pane
        .setup
        .as_ref()
        .map(|setup| setup.account_ids.clone())
        .unwrap_or_default();
    Some((project, allowed))
}

/// What Describe it to AI shows the AI will read: the repositories, the team and the open tasks, as the pane has them.
pub fn context_lines(bot_id: &str, cx: &App) -> Vec<String> {
    let Some(pane) = cx
        .try_global::<Panels>()
        .and_then(|panels| panels.0.get(bot_id))
    else {
        return Vec::new();
    };
    let pane = pane.read(cx);
    let Some(project) = &pane.project else {
        return Vec::new();
    };
    let name_of = |id: &str| {
        pane.repositories
            .iter()
            .find(|repository| repository.id == id)
            .map_or_else(|| id.to_owned(), |repository| repository.name.clone())
    };
    let mut lines = vec![format!(
        "{} · {} → {}",
        name_of(&project.input.repository_id),
        short_ref(&project.input.base_ref),
        short_ref(&project.input.target_ref)
    )];
    if let Some(setup) = &pane.setup {
        lines.extend(setup.repositories.iter().map(|extra| {
            format!(
                "{} · {} → {}",
                name_of(&extra.repository_id),
                short_ref(&extra.base_ref),
                short_ref(&extra.target_ref)
            )
        }));
    }
    let bots = &store::state(cx).bots;
    let team: Vec<String> = project
        .input
        .members
        .iter()
        .map(|member| {
            let name = bots
                .iter()
                .find(|bot| bot.id == member.bot_id)
                .map_or_else(|| member.bot_id.clone(), |bot| bot.name.clone());
            let roles: Vec<&str> = member.roles.iter().map(role_word).collect();
            format!("{name} ({})", roles.join(", "))
        })
        .collect();
    lines.push(format!("Team: {}", team.join(", ")));
    lines.push(match pane.open_titles.as_slice() {
        [] => "No open tasks".to_owned(),
        titles => {
            let named: Vec<&str> = titles.iter().take(5).map(String::as_str).collect();
            let more = titles.len().saturating_sub(5);
            let more = if more > 0 {
                format!(" and {more} more")
            } else {
                String::new()
            };
            format!("Open tasks: {}{more}", named.join("; "))
        }
    });
    lines
}

/// The pane for `bot`, as the side panel draws it.
pub fn view(bot: &Bot, cx: &mut App) -> AnyElement {
    ensure(&bot.id, cx).into_any_element()
}

/// The bot's last finished reply: what a new reading follows.
pub(crate) fn last_reply(bot_id: &str, cx: &App) -> Option<String> {
    store::state(cx)
        .conversations
        .get(bot_id)?
        .messages
        .iter()
        .rev()
        .find(|message| message.author == bot_id)
        .filter(|message| message.status == MessageStatus::Done)
        .map(|message| message.id.clone())
}

impl ProjectPanel {
    fn start(&mut self, cx: &mut Context<Self>) {
        if self.started {
            return;
        }
        self.started = true;
        self.seen = last_reply(&self.bot_id, cx);
        let projects = store::request::<method::ProjectsList>(cx, Empty {});
        let repositories = store::request::<method::ProjectsRepositories>(cx, Empty {});
        let descriptions = store::request::<method::BotsDescriptions>(cx, Empty {});
        let bot_id = self.bot_id.clone();
        cx.spawn(async move |this, cx| {
            guarded_async("read the project pane", async move {
                // An older PC lacks the newer methods: what it can't answer stays empty.
                let Ok(projects) = projects.await else { return };
                let project = projects.into_iter().find(|project| {
                    project.state == ProjectState::Active
                        && project
                            .input
                            .members
                            .iter()
                            .any(|member| member.bot_id == bot_id)
                });
                let repositories = repositories.await.unwrap_or_default();
                let descriptions: Vec<BotDescription> = descriptions.await.unwrap_or_default();
                let _ = this.update(cx, |this, cx| {
                    this.project = project;
                    this.repositories = repositories;
                    this.descriptions = descriptions
                        .into_iter()
                        .map(|description| (description.bot_id, description.text))
                        .collect();
                    if this.project.is_some() {
                        this.read_setup(cx);
                        this.refresh(cx);
                    }
                    cx.notify();
                });
            })
            .await;
        })
        .detach();
    }

    fn read_setup(&mut self, cx: &mut Context<Self>) {
        let Some(project) = &self.project else { return };
        let setup = store::request::<method::ProjectsSetup>(
            cx,
            ProjectId {
                project_id: project.id.clone(),
            },
        );
        cx.spawn(async move |this, cx| {
            guarded_async("read the project's setup", async move {
                let setup = setup.await.ok();
                let _ = this.update(cx, |this, cx| {
                    this.setup = setup;
                    cx.notify();
                });
            })
            .await;
        })
        .detach();
    }

    /// Reads what a reply changes: the gauge, the open tasks and the lead's drafts.
    fn refresh(&mut self, cx: &mut Context<Self>) {
        let Some(project) = &self.project else { return };
        let context = store::request::<method::ChatContext>(
            cx,
            Id {
                id: self.bot_id.clone(),
            },
        );
        let tasks = store::request::<method::TasksList>(
            cx,
            ProjectId {
                project_id: project.id.clone(),
            },
        );
        let drafts = store::request::<method::ProjectsDrafts>(
            cx,
            Id {
                id: project.id.clone(),
            },
        );
        cx.spawn(async move |this, cx| {
            guarded_async("read the project chat's gauge", async move {
                let context = context.await.ok();
                let open = tasks.await.ok().map(|tasks| {
                    let mut open: Vec<_> = tasks
                        .into_iter()
                        .filter(|task| {
                            !matches!(task.state, TaskState::Done | TaskState::Cancelled)
                        })
                        .collect();
                    open.sort_by(|a, b| b.created_at.cmp(&a.created_at));
                    open.into_iter()
                        .map(|task| task.input.title)
                        .collect::<Vec<_>>()
                });
                let drafts = drafts.await.unwrap_or_default();
                let _ = this.update(cx, |this, cx| {
                    this.context = context;
                    if let Some(open) = open {
                        this.open_tasks = open.len();
                        this.open_titles = open;
                    }
                    this.drafts = drafts;
                    cx.notify();
                });
            })
            .await;
        })
        .detach();
    }

    /// Reads everything again: after the team changes here (New agent, a saved draft).
    pub fn reload(&mut self, cx: &mut Context<Self>) {
        self.started = false;
        self.start(cx);
    }

    /// Reads again after a reply this pane hasn't seen.
    fn follow_replies(&mut self, cx: &mut Context<Self>) {
        let reply = last_reply(&self.bot_id, cx);
        if reply.is_some() && reply != self.seen {
            self.seen = reply;
            self.refresh(cx);
        }
    }
}

/// "42k", "1.2M".
fn tokens(count: u64) -> String {
    if count >= 1_000_000 {
        let millions = count as f64 / 1_000_000.;
        let text = format!("{millions:.1}");
        format!("{}M", text.trim_end_matches(".0"))
    } else {
        format!("{}k", (count as f64 / 1000.).round() as u64)
    }
}

/// The gauge's line and how full it is (0 to 1), when the window is known.
pub fn gauge_text(context: Option<&ChatContext>) -> (String, Option<f64>) {
    match context.and_then(|context| context.used.map(|used| (used, context.window))) {
        None => ("Memory: not known yet".to_owned(), None),
        Some((used, Some(window))) if window > 0 => (
            format!("Memory {} of {}", tokens(used), tokens(window)),
            Some((used as f64 / window as f64).clamp(0., 1.)),
        ),
        Some((used, _)) => (format!("Memory {} used", tokens(used)), None),
    }
}

fn role_word(role: &ProjectRole) -> &'static str {
    match role {
        ProjectRole::Lead => "Lead",
        ProjectRole::Developer => "Developer",
        ProjectRole::Reviewer => "Reviewer",
        ProjectRole::Tester => "Tester",
    }
}

fn short_ref(reference: &str) -> &str {
    reference.strip_prefix("refs/heads/").unwrap_or(reference)
}

/// The saved description, or the first line of the instructions (at most 140 characters).
fn description(saved: Option<&String>, bot: &Bot) -> String {
    saved.cloned().unwrap_or_else(|| {
        bot.instructions
            .lines()
            .map(str::trim)
            .find(|line| !line.is_empty())
            .unwrap_or_default()
            .chars()
            .take(140)
            .collect()
    })
}

impl Render for ProjectPanel {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.follow_replies(cx);
        let Some(project) = self.project.clone() else {
            return div().into_any_element();
        };
        let theme = theme(cx);
        let colors = palette(cx);
        let state = store::state(cx);
        let heading = |id: &'static str, text: &'static str| {
            div()
                .semantic(id, Role::Heading)
                .aria_label(text)
                .pt(r(theme.space.s12))
                .type_style(&theme.typography.desktop.label)
                .text_color(hsla(colors.text.tertiary))
                .child(text)
        };
        let line = |id: String, text: String| {
            div()
                .semantic(SharedString::from(id), Role::Paragraph)
                .aria_label(SharedString::from(text.clone()))
                .type_style(&theme.typography.desktop.small)
                .text_color(hsla(colors.text.secondary))
                .child(text)
        };
        // The repositories: the project's own, then its extra ones.
        let mut repositories = vec![(
            project.input.repository_id.clone(),
            project.input.base_ref.clone(),
            project.input.target_ref.clone(),
        )];
        if let Some(setup) = &self.setup {
            repositories.extend(setup.repositories.iter().map(|extra| {
                (
                    extra.repository_id.clone(),
                    extra.base_ref.clone(),
                    extra.target_ref.clone(),
                )
            }));
        }
        let repository_lines = repositories.into_iter().map(|(id, base, target)| {
            let name = self
                .repositories
                .iter()
                .find(|repository| repository.id == id)
                .map_or_else(|| id.clone(), |repository| repository.name.clone());
            line(
                format!("project_panel.repo.{id}"),
                format!("{name} · {} → {}", short_ref(&base), short_ref(&target)),
            )
        });
        let tasks = match self.open_tasks {
            1 => "1 open task".to_owned(),
            count => format!("{count} open tasks"),
        };
        let accounts = match self
            .setup
            .as_ref()
            .map_or(0, |setup| setup.account_ids.len())
        {
            0 => "any account".to_owned(),
            1 => "1 account".to_owned(),
            count => format!("{count} accounts"),
        };
        let new_agent = {
            let (pane, project, allowed) = (
                cx.entity(),
                project.clone(),
                self.setup
                    .as_ref()
                    .map(|setup| setup.account_ids.clone())
                    .unwrap_or_default(),
            );
            crate::ui::primitives::button::Pill::new("project_panel.new_agent", "New agent")
                .small()
                .on_press(move |window, cx| {
                    let pane = pane.clone();
                    let done: std::rc::Rc<dyn Fn(&mut App)> =
                        std::rc::Rc::new(move |cx: &mut App| {
                            pane.update(cx, |pane, cx| pane.reload(cx));
                        });
                    super::new_agent::open(project.clone(), allowed.clone(), None, done, window, cx)
                })
        };
        // Ask the lead: only in the lead's own chat, where its reply drafts the agent.
        let leads = project.input.members.iter().any(|member| {
            member.bot_id == self.bot_id && member.roles.contains(&ProjectRole::Lead)
        });
        let ask_lead = leads.then(|| {
            let bot_id = self.bot_id.clone();
            crate::ui::primitives::button::Pill::new("project_panel.ask_lead", "Ask the lead")
                .small()
                .on_press(move |_, cx| {
                    super::composer::start_with(&bot_id, ASK_LEAD, cx);
                })
        });
        let drafts: Vec<AnyElement> = self
            .drafts
            .iter()
            .map(|draft| draft_card("project_panel.draft", cx.entity(), draft, cx))
            .collect();
        let (gauge, share) = gauge_text(self.context.as_ref());
        let full = share.is_some_and(|share| share > NEARLY_FULL);
        let bar = share.map(|share| {
            div()
                .h(px(6.))
                .w_full()
                .rounded_full()
                .bg(hsla(colors.surface.sunk))
                .child(
                    div()
                        .h_full()
                        .w(gpui::relative(share as f32))
                        .rounded_full()
                        .bg(hsla(if full {
                            colors.danger.text
                        } else {
                            colors.accent.meter
                        })),
                )
        });
        let members = project.input.members.iter().map(|member| {
            let bot = state.bots.iter().find(|bot| bot.id == member.bot_id);
            let name = bot.map_or_else(|| member.bot_id.clone(), |bot| bot.name.clone());
            let roles: Vec<&str> = member.roles.iter().map(role_word).collect();
            let model = bot
                .map(|bot| {
                    let label = model_label(bot.provider, &bot.model);
                    label
                        .split_once(" · ")
                        .map_or(label.clone(), |(_, model)| model.to_owned())
                })
                .unwrap_or_default();
            let account = bot
                .and_then(|bot| bot.effective_account_id.clone().flatten())
                .and_then(|id| {
                    state
                        .accounts
                        .as_ref()?
                        .iter()
                        .find(|account| account.id == id)
                        .map(|account| account.label.clone())
                });
            let about = bot
                .map(|bot| description(self.descriptions.get(&bot.id), bot))
                .unwrap_or_default();
            let parts: Vec<String> = [
                Some(name.clone()),
                Some(roles.join(", ")),
                Some(model.clone()),
                account.clone(),
                (!about.is_empty()).then(|| about.clone()),
            ]
            .into_iter()
            .flatten()
            .filter(|part| !part.is_empty())
            .collect();
            let target = member.bot_id.clone();
            div()
                .id(SharedString::from(format!(
                    "project_panel.member.{}.row",
                    member.bot_id
                )))
                .semantic(
                    SharedString::from(format!("project_panel.member.{}", member.bot_id)),
                    Role::Button,
                )
                .aria_label(SharedString::from(parts.join(" · ")))
                .py(r(theme.space.s6))
                .cursor_pointer()
                .on_click(move |_, _, cx| cx.navigate(Route::Chat(target.clone())))
                .child(
                    div()
                        .type_style(&theme.typography.desktop.ui)
                        .text_color(hsla(colors.text.primary))
                        .child(format!("{name} · {}", roles.join(", "))),
                )
                .child(
                    div()
                        .type_style(&theme.typography.desktop.small)
                        .text_color(hsla(colors.text.secondary))
                        .child(
                            [Some(model), account]
                                .into_iter()
                                .flatten()
                                .filter(|part| !part.is_empty())
                                .collect::<Vec<_>>()
                                .join(" · "),
                        ),
                )
                .when(!about.is_empty(), |row| {
                    row.child(
                        div()
                            .type_style(&theme.typography.desktop.small)
                            .text_color(hsla(colors.text.tertiary))
                            .child(about),
                    )
                })
        });
        div()
            .semantic("project_panel", Role::Group)
            .aria_label("Project")
            .flex()
            .flex_col()
            .gap(r(theme.space.s4))
            .p(r(theme.space.s16))
            .child(
                div()
                    .semantic("project_panel.title", Role::Heading)
                    .aria_label(SharedString::from(project.input.name.clone()))
                    .type_style(&theme.typography.desktop.display_s)
                    .text_color(hsla(colors.text.primary))
                    .child(project.input.name.clone()),
            )
            .child(heading("project_panel.context", "Project context"))
            .children(repository_lines)
            .child(line(
                "project_panel.counts".to_owned(),
                format!("{tasks} · {accounts}"),
            ))
            .child(line("project_panel.gauge".to_owned(), gauge))
            .children(bar)
            .when(full, |panel| {
                panel.child(line(
                    "project_panel.gauge.warning".to_owned(),
                    NEARLY_FULL_TEXT.to_owned(),
                ))
            })
            .child(heading("project_panel.team", "Team"))
            .children(drafts)
            .children(members)
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .gap(r(theme.space.s8))
                    .pt(r(theme.space.s12))
                    .child(new_agent)
                    .children(ask_lead),
            )
            .into_any_element()
    }
}

/// The lead's pending drafts as cards above the message box of its chat.
pub fn draft_cards(bot_id: &str, cx: &App) -> Vec<AnyElement> {
    let Some(pane) = cx
        .try_global::<Panels>()
        .and_then(|panels| panels.0.get(bot_id))
        .cloned()
    else {
        return Vec::new();
    };
    let drafts: Vec<AgentDraft> = pane
        .read(cx)
        .drafts
        .iter()
        .filter(|draft| draft.lead_id == bot_id)
        .cloned()
        .collect();
    drafts
        .iter()
        .map(|draft| draft_card("draft", pane.clone(), draft, cx))
        .collect()
}

/// One draft: what the lead proposes, flagged when its name is taken, with Review and save and Discard. `prefix` keeps
/// the chat's cards and the pane's apart (`draft.<id>`, `project_panel.draft.<id>`).
fn draft_card(
    prefix: &str,
    pane: Entity<ProjectPanel>,
    draft: &AgentDraft,
    cx: &App,
) -> AnyElement {
    let theme = theme(cx);
    let colors = palette(cx);
    let fields = &draft.fields;
    let model = {
        let label = model_label(fields.provider, &fields.model);
        label
            .split_once(" · ")
            .map_or(label.clone(), |(_, model)| model.to_owned())
    };
    let account = fields.account_id.as_ref().and_then(|id| {
        store::state(cx)
            .accounts
            .as_ref()?
            .iter()
            .find(|account| &account.id == id)
            .map(|account| account.label.clone())
    });
    let parts: Vec<String> = [
        Some(fields.name.clone()),
        Some(role_word(&fields.role).to_owned()),
        Some(model),
        account,
        (!fields.description.is_empty()).then(|| fields.description.clone()),
        draft.name_taken.then(|| "Name taken".to_owned()),
    ]
    .into_iter()
    .flatten()
    .collect();
    let id = &draft.id;
    let review = {
        let (pane, draft) = (pane.clone(), draft.clone());
        crate::ui::primitives::button::Pill::new(
            SharedString::from(format!("{prefix}.{id}.review")),
            "Review and save",
        )
        .small()
        .variant(crate::ui::primitives::button::PillVariant::Primary)
        .on_press(move |window, cx| {
            let state = pane.read(cx);
            let Some(project) = state.project.clone() else {
                return;
            };
            let allowed = state
                .setup
                .as_ref()
                .map(|setup| setup.account_ids.clone())
                .unwrap_or_default();
            let reload = pane.clone();
            let done: std::rc::Rc<dyn Fn(&mut App)> = std::rc::Rc::new(move |cx: &mut App| {
                reload.update(cx, |pane, cx| pane.reload(cx));
            });
            super::new_agent::open(project, allowed, Some(draft.clone()), done, window, cx);
        })
    };
    let discard = {
        let (pane, draft_id) = (pane.clone(), draft.id.clone());
        crate::ui::primitives::button::Pill::new(
            SharedString::from(format!("{prefix}.{id}.discard")),
            "Discard",
        )
        .small()
        .on_press(move |_, cx| {
            let call = store::request::<method::ProjectsDiscardDraft>(
                cx,
                Id {
                    id: draft_id.clone(),
                },
            );
            let pane = pane.clone();
            cx.spawn(async move |cx| {
                guarded_async("discard a draft", async move {
                    let _ = call.await;
                    cx.update(|cx| pane.update(cx, |pane, cx| pane.refresh(cx)));
                })
                .await;
            })
            .detach();
        })
    };
    div()
        .semantic(
            SharedString::from(format!("{prefix}.{id}.card")),
            Role::Group,
        )
        .aria_label(SharedString::from(parts.join(" · ")))
        .flex()
        .flex_col()
        .gap(r(theme.space.s6))
        .my(r(theme.space.s4))
        .p(r(theme.space.s12))
        .rounded(r(theme.radius.md))
        .bg(hsla(colors.surface.raised))
        .child(
            div()
                .type_style(&theme.typography.desktop.label)
                .text_color(hsla(colors.text.tertiary))
                .child("The lead drafted an agent"),
        )
        .child(
            div()
                .type_style(&theme.typography.desktop.small)
                .text_color(hsla(colors.text.primary))
                .child(parts.join(" · ")),
        )
        .child(
            div()
                .flex()
                .gap(r(theme.space.s8))
                .child(review)
                .child(discard),
        )
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tokens_read_short() {
        assert_eq!(tokens(42_400), "42k");
        assert_eq!(tokens(1_000_000), "1M");
        assert_eq!(tokens(1_250_000), "1.2M");
    }
}
