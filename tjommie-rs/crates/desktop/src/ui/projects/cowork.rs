//! A team's CoWork card (`cowork-card.tsx`): what a friend's Tjommie shares about their work in the same repository.
//! The host PC's daemon does the Git work, so the card is the same there and on a device paired with it (a Mac).

use std::collections::HashSet;

use client::RpcError;
use futures::StreamExt as _;
use futures::future::BoxFuture;
use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, AnyWindowHandle, App, AppContext as _, Context, Entity, IntoElement,
    ParentElement as _, Render, Role, SharedString, StatefulInteractiveElement as _, Styled as _,
    Task, Window, div, svg,
};
use gpui_kit::component::input::InputState;
use protocol::ErrorCode;
use protocol::cowork::{
    CoworkBranch, CoworkConfigure, CoworkFriend, CoworkFriendChange, CoworkFriendState,
    CoworkSetFriend, CoworkView, CoworkWork,
};
use protocol::projects::ProjectId;
use protocol::wire::method;

use super::editors::{field, finish, footer, note};
use super::{line, pill};
use crate::guard::{guarded, guarded_async};
use crate::model::connection::RequestError;
use crate::model::format::time_ago;
use crate::model::labels::error_text;
use crate::model::state::Connection;
use crate::semantic::SemanticExt as _;
use crate::ui::fields::{TextField, problem};
use crate::ui::primitives::dialog::{open_dialog, opened, title};
use crate::ui::store;
use crate::ui::style::{TypeExt as _, hsla, palette, r, theme};

const MAX_FILES: usize = 6;
/// What the card says when the PC's Tjommie is from before CoWork.
const UNSUPPORTED: &str = "Update Tjommie on that PC to use CoWork.";

type Answer = Result<CoworkView, RequestError>;

/// `project`'s card, kept while the page shows that team on that PC.
pub(super) fn card(project: &str, window: &mut Window, cx: &mut App) -> AnyElement {
    let host = store::state(cx).host.clone().unwrap_or_default();
    let key = SharedString::from(format!("projects.cowork.{host}.{project}"));
    let project = project.to_owned();
    window
        .use_keyed_state(key, cx, move |_, cx| CoworkCard::new(project, cx))
        .into_any_element()
}

pub(super) struct CoworkCard {
    project_id: String,
    view: Option<CoworkView>,
    unsupported: bool,
    problem: Option<SharedString>,
    busy: bool,
    /// Each call's number: the newest one's answer is shown, whatever order they come back in.
    calls: u64,
    was_ready: bool,
    _refresh: Task<()>,
}

impl CoworkCard {
    fn new(project_id: String, cx: &mut Context<Self>) -> Self {
        let wanted = project_id.clone();
        let mut feed = store::events(
            cx,
            move |event| matches!(event, protocol::Event::ProjectUpdated(project) if project.id == wanted),
        );
        let refresh = cx.spawn(async move |this, cx| {
            guarded_async("follow CoWork", async move {
                while feed.arrivals.next().await.is_some() {
                    while feed.arrivals.try_recv().is_ok() {}
                    if this.update(cx, |this, cx| this.reload(cx)).is_err() {
                        break;
                    }
                }
            })
            .await;
        });
        let mut card = CoworkCard {
            project_id,
            view: None,
            unsupported: false,
            problem: None,
            busy: false,
            calls: 0,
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
        let params = ProjectId {
            project_id: self.project_id.clone(),
        };
        let call = store::request::<method::CoworkGet>(cx, params);
        self.follow(call, false, cx);
    }

    /// One of the card's actions; while one runs the others wait.
    fn act(&mut self, call: BoxFuture<'static, Answer>, cx: &mut Context<Self>) {
        if self.busy {
            return;
        }
        self.busy = true;
        self.follow(call, true, cx);
        cx.notify();
    }

    fn follow(&mut self, call: BoxFuture<'static, Answer>, action: bool, cx: &mut Context<Self>) {
        self.calls += 1;
        let number = self.calls;
        cx.spawn(async move |this, cx| {
            guarded_async("read CoWork", async move {
                let answer = call.await;
                let _ = this.update(cx, |this, cx| {
                    if action {
                        this.busy = false;
                    }
                    // A failed action is always said, even when a newer read is on its way.
                    if number == this.calls || (action && answer.is_err()) {
                        this.take(answer);
                    }
                    cx.notify();
                });
            })
            .await;
        })
        .detach();
    }

    fn take(&mut self, answer: Answer) {
        match answer {
            Ok(view) => {
                self.view = Some(view);
                self.unsupported = false;
                self.problem = None;
            }
            Err(RequestError::Rpc(RpcError::Daemon {
                code: ErrorCode::UnknownMethod,
                ..
            })) => self.unsupported = true,
            Err(error) => self.problem = Some(error_text(&error).into()),
        }
    }

    fn sync(&mut self, cx: &mut Context<Self>) {
        let params = ProjectId {
            project_id: self.project_id.clone(),
        };
        let call = store::request::<method::CoworkSync>(cx, params);
        self.act(call, cx);
    }

    fn set_friend(&mut self, friend_id: String, state: CoworkFriendChange, cx: &mut Context<Self>) {
        let params = CoworkSetFriend {
            project_id: self.project_id.clone(),
            friend_id,
            state,
        };
        let call = store::request::<method::CoworkSetFriend>(cx, params);
        self.act(call, cx);
    }

    fn turn_off(&mut self, cx: &mut Context<Self>) {
        let Some(settings) = self.view.as_ref().and_then(|view| view.settings.clone()) else {
            return;
        };
        let params = CoworkConfigure {
            project_id: self.project_id.clone(),
            enabled: false,
            name: settings.name,
            remote: settings.remote,
        };
        let call = store::request::<method::CoworkConfigure>(cx, params);
        self.act(call, cx);
    }
}

fn ready(cx: &App) -> bool {
    store::state(cx).connection == Connection::Ready
}

// The settings dialog.

struct CoworkForm {
    name: Entity<InputState>,
    remote: Entity<InputState>,
    busy: bool,
    problem: Option<SharedString>,
    window: AnyWindowHandle,
    /// The dialog in front when Save was pressed: a late answer closes only that one.
    dialog: u64,
}

fn open_settings(card: Entity<CoworkCard>, window: &mut Window, cx: &mut App) {
    let settings = card
        .read(cx)
        .view
        .as_ref()
        .and_then(|view| view.settings.clone());
    let (name, remote) = settings.map_or_else(
        || (String::new(), "origin".to_owned()),
        |settings| (settings.name, settings.remote),
    );
    let name = cx.new(|cx| InputState::new(window, cx).default_value(name));
    let remote = cx.new(|cx| InputState::new(window, cx).default_value(remote));
    let first = name.clone();
    let form = cx.new(|_| CoworkForm {
        name,
        remote,
        busy: false,
        problem: None,
        window: window.window_handle(),
        dialog: 0,
    });
    open_dialog(window, cx, move |dialog, window, cx| {
        let state = form.read(cx);
        let failed = state.problem.clone();
        let remote = state.remote.read(cx).value().trim().to_owned();
        let ready =
            !state.busy && !state.name.read(cx).value().trim().is_empty() && !remote.is_empty();
        let body = div()
            .mt(r(theme(cx).space.s16))
            .flex()
            .flex_col()
            .gap(r(theme(cx).space.s16))
            .child(field(
                "Your name",
                TextField::new("cowork_form.name", "Your name", &state.name),
                cx,
            ))
            .child(field(
                "Git remote",
                TextField::new("cowork_form.remote", "Git remote", &state.remote),
                cx,
            ))
            .child(line(
                "cowork_form.notice",
                Role::Paragraph,
                format!(
                    "Your task titles, branch names and changed file paths are pushed to {remote}, where anyone with \
                     access to the repository can read them."
                ),
                cx,
            ));
        let (saving, card) = (form.clone(), card.clone());
        let footer = footer(
            "cowork_form",
            "Save and turn on",
            state.busy,
            ready,
            move |_, cx| save(&saving, &card, cx),
            cx,
        );
        dialog
            .w(window.rem_size() * 28.)
            .title(title("CoWork", cx))
            // Enter in a field never closes the form through the dialog's Confirm.
            // unguarded: returns a constant, nothing in it can panic
            .on_ok(|_, _, _| false)
            .child(body)
            .problem(failed.map(|text| problem("cowork_form.problem", text, cx)))
            .footer(footer)
    });
    window.defer(cx, move |window, cx| {
        guarded("focus the CoWork name", || {
            first.update(cx, |name, cx| name.focus(window, cx))
        });
    });
}

fn save(form: &Entity<CoworkForm>, card: &Entity<CoworkCard>, cx: &mut App) {
    let state = form.read(cx);
    if state.busy {
        return;
    }
    let params = CoworkConfigure {
        project_id: card.read(cx).project_id.clone(),
        enabled: true,
        name: state.name.read(cx).value().trim().to_owned(),
        remote: state.remote.read(cx).value().trim().to_owned(),
    };
    form.update(cx, |form, cx| {
        form.busy = true;
        form.problem = None;
        form.dialog = opened(cx);
        cx.notify();
    });
    let call = store::request::<method::CoworkConfigure>(cx, params);
    let (form, card) = (form.clone(), card.clone());
    cx.spawn(async move |cx| {
        guarded_async("save CoWork's settings", async move {
            let saved = call.await;
            cx.update(|cx| {
                // The card takes the answer even when the dialog was closed meanwhile.
                if let Ok(view) = &saved {
                    card.update(cx, |card, cx| {
                        card.calls += 1;
                        card.take(Ok(view.clone()));
                        cx.notify();
                    });
                }
                let dialog = (form.read(cx).window, form.read(cx).dialog);
                finish(
                    dialog,
                    saved,
                    cx,
                    |_, _, _| {},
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

// Drawing.

/// Up to six files, each marked when someone else changes it too, and how many more there are.
fn files(id: &str, files: &[String], shared: &HashSet<&str>, cx: &App) -> AnyElement {
    if files.is_empty() {
        return note("No changed files yet", cx);
    }
    let theme = theme(cx);
    let colors = palette(cx);
    let rows = files
        .iter()
        .take(MAX_FILES)
        .enumerate()
        .map(|(index, file)| {
            let both = shared.contains(file.as_str());
            div()
                .semantic(format!("{id}.file.{index}"), Role::ListItem)
                .aria_label(if both {
                    format!("{file}, both of you")
                } else {
                    file.clone()
                })
                .flex()
                .items_center()
                .gap(r(theme.space.s6))
                .type_style(&theme.typography.desktop.meta)
                .text_color(hsla(if both {
                    colors.text.primary
                } else {
                    colors.text.secondary
                }))
                .child(div().min_w_0().truncate().child(file.clone()))
                .when(both, |row| {
                    row.child(
                        div()
                            .flex_none()
                            .px(r(theme.space.s6))
                            .rounded_full()
                            .bg(hsla(colors.accent.tint))
                            .text_color(hsla(colors.accent.text))
                            .child("both"),
                    )
                })
        });
    div()
        .flex()
        .flex_col()
        .min_w_0()
        .children(rows)
        .when(files.len() > MAX_FILES, |list| {
            list.child(note(format!("and {} more", files.len() - MAX_FILES), cx))
        })
        .into_any_element()
}

fn work_item(
    id: &str,
    work: &CoworkWork,
    place: &str,
    shared: &HashSet<&str>,
    cx: &App,
) -> AnyElement {
    div()
        .flex()
        .flex_col()
        .min_w_0()
        .child(
            div()
                .semantic(id.to_owned(), Role::Paragraph)
                .aria_label(work.task.clone())
                .type_style(&theme(cx).typography.desktop.ui_strong)
                .text_color(hsla(palette(cx).text.primary))
                .child(work.task.clone()),
        )
        .child(note(format!("Task branch {place}"), cx))
        .child(files(id, &work.files, shared, cx))
        .into_any_element()
}

fn branch_item(id: &str, branch: &CoworkBranch, shared: &HashSet<&str>, cx: &App) -> AnyElement {
    let count = branch.files.len();
    let text = format!(
        "GitHub {} · {count} {}",
        branch.name,
        if count == 1 { "file" } else { "files" }
    );
    div()
        .flex()
        .flex_col()
        .min_w_0()
        .child(
            div()
                .flex()
                .items_center()
                .gap(r(theme(cx).space.s6))
                .child(
                    svg()
                        .path("icons/i/175/git-branch.svg")
                        .size(r(14.))
                        .flex_none()
                        .text_color(hsla(palette(cx).text.secondary)),
                )
                .child(
                    div()
                        .min_w_0()
                        .child(line(id.to_owned(), Role::Paragraph, text, cx)),
                ),
        )
        .child(files(id, &branch.files, shared, cx))
        .into_any_element()
}

/// One person's column.
fn column(
    id: &str,
    heading: String,
    items: Vec<AnyElement>,
    empty: &'static str,
    remove: Option<AnyElement>,
    cx: &App,
) -> AnyElement {
    let theme = theme(cx);
    let colors = palette(cx);
    div()
        .semantic(id.to_owned(), Role::Group)
        .aria_label(heading.clone())
        .min_w_0()
        .p(r(theme.space.s12))
        .rounded(r(theme.radius.card))
        .bg(hsla(colors.surface.raised))
        .flex()
        .flex_col()
        .gap(r(theme.space.s12))
        .child(
            div()
                .flex()
                .items_center()
                .justify_between()
                .gap(r(theme.space.s8))
                .child(
                    div()
                        .min_w_0()
                        .truncate()
                        .type_style(&theme.typography.desktop.ui_strong)
                        .text_color(hsla(colors.text.primary))
                        .child(heading),
                )
                .children(remove),
        )
        .when(items.is_empty(), |column| column.child(note(empty, cx)))
        .children(items)
        .into_any_element()
}

fn friend_heading(friend: &CoworkFriend, now: &jiff::Zoned) -> String {
    let state = match &friend.updated_at {
        _ if friend.idle => "idle".to_owned(),
        Some(at) => format!("active {}", time_ago(at, now)),
        None => "no status yet".to_owned(),
    };
    format!("{} · {state}", friend.name)
}

/// "You and Sam are both changing a.rs, b.rs, c.rs and 2 more."
fn overlap_notice(friend: &CoworkFriend, cx: &App) -> AnyElement {
    let named = friend.overlap.iter().take(3).cloned().collect::<Vec<_>>();
    let more = match friend.overlap.len().saturating_sub(3) {
        0 => String::new(),
        more => format!(" and {more} more"),
    };
    let said = format!(
        "You and {} are both changing {}{more}. Your agents are told when they work on it.",
        friend.name,
        named.join(", ")
    );
    let theme = theme(cx);
    let colors = palette(cx);
    div()
        .semantic(format!("cowork.overlap.{}", friend.id), Role::Status)
        .aria_label(said.clone())
        .px(r(theme.space.s12))
        .py(r(theme.space.s8))
        .rounded(r(theme.radius.card))
        .bg(hsla(colors.accent.tint))
        .type_style(&theme.typography.desktop.small)
        .text_color(hsla(colors.accent.text))
        .child(said)
        .into_any_element()
}

impl CoworkCard {
    /// What the card shows while CoWork is on.
    fn people(
        &self,
        view: &CoworkView,
        can: bool,
        narrow: bool,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let card = cx.entity();
        let now = jiff::Zoned::now();
        let in_state = |state| {
            view.friends
                .iter()
                .filter(move |friend| friend.state == state)
                .collect::<Vec<_>>()
        };
        let friends = in_state(CoworkFriendState::Friend);
        let asking = in_state(CoworkFriendState::Pending);
        let change = |id: &str, key: &str, label: &'static str, primary, to| {
            let (card, friend) = (card.clone(), id.to_owned());
            pill(
                format!("cowork.friend.{id}.{key}"),
                label,
                primary,
                can,
                move |_, cx| card.update(cx, |card, cx| card.set_friend(friend.clone(), to, cx)),
            )
        };
        let mut body: Vec<AnyElement> = friends
            .iter()
            .filter(|friend| !friend.overlap.is_empty())
            .map(|friend| overlap_notice(friend, cx))
            .collect();
        for friend in &asking {
            let space = theme(cx).space.s8;
            body.push(
                div()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .justify_between()
                    .gap(r(space))
                    .child(line(
                        format!("cowork.asks.{}", friend.id),
                        Role::Paragraph,
                        format!("Add {} as a friend?", friend.name),
                        cx,
                    ))
                    .child(
                        div()
                            .flex()
                            .gap(r(space))
                            .child(change(
                                &friend.id,
                                "add",
                                "Add",
                                true,
                                CoworkFriendChange::Friend,
                            ))
                            .child(change(
                                &friend.id,
                                "ignore",
                                "Ignore",
                                false,
                                CoworkFriendChange::Ignored,
                            )),
                    )
                    .into_any_element(),
            );
        }
        let shared: HashSet<&str> = friends
            .iter()
            .flat_map(|friend| friend.overlap.iter().map(String::as_str))
            .collect();
        // On a paired device the work is on the PC it shows, not on the device itself.
        let place = if store::state(cx).host.is_some() {
            "on your PC"
        } else {
            "on this PC"
        };
        let mut mine: Vec<AnyElement> = Vec::new();
        let mut name = "";
        if let Some(me) = &view.me {
            name = &me.name;
            for (index, work) in me.work.iter().enumerate() {
                let id = format!("cowork.me.work.{index}");
                mine.push(work_item(&id, work, place, &shared, cx));
            }
            for (index, branch) in me.branches.iter().enumerate() {
                let id = format!("cowork.me.branch.{index}");
                mine.push(branch_item(&id, branch, &shared, cx));
            }
        }
        let mut columns = vec![column(
            "cowork.me",
            format!("You · {name}"),
            mine,
            "Nothing shared yet. Running tasks and branches you push appear here.",
            None,
            cx,
        )];
        for friend in &friends {
            let theirs: HashSet<&str> = friend.overlap.iter().map(String::as_str).collect();
            let id = format!("cowork.friend.{}", friend.id);
            let mut items: Vec<AnyElement> = Vec::new();
            let work = if friend.idle { &[][..] } else { &friend.work };
            for (index, work) in work.iter().enumerate() {
                let id = format!("{id}.work.{index}");
                items.push(work_item(&id, work, "on their PC", &theirs, cx));
            }
            for (index, branch) in friend.branches.iter().enumerate() {
                let id = format!("{id}.branch.{index}");
                items.push(branch_item(&id, branch, &theirs, cx));
            }
            columns.push(column(
                &id,
                friend_heading(friend, &now),
                items,
                "Not working on anything right now.",
                Some(change(
                    &friend.id,
                    "remove",
                    "Remove",
                    false,
                    CoworkFriendChange::Removed,
                )),
                cx,
            ));
        }
        if friends.is_empty() {
            let text = if asking.is_empty() {
                "No friends yet. When a friend turns on CoWork for the same repository, they appear here after the \
                 next sync."
            } else {
                "Add your friend to see what they are working on."
            };
            columns.push(line("cowork.none", Role::Paragraph, text, cx));
        }
        body.push(
            div()
                .grid()
                .grid_cols(if narrow { 1 } else { 2 })
                .gap(r(theme(cx).space.s12))
                .children(columns)
                .into_any_element(),
        );
        body
    }
}

impl Render for CoworkCard {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        // Read again when the connection comes back.
        let connected = ready(cx);
        if connected && !self.was_ready {
            self.reload(cx);
        }
        self.was_ready = connected;
        let narrow = crate::ui::shell::narrow(window);
        let card = cx.entity();
        let can = connected && !self.busy && !self.unsupported;
        let on = self
            .view
            .as_ref()
            .filter(|view| {
                view.settings
                    .as_ref()
                    .is_some_and(|settings| settings.enabled)
            })
            .cloned();

        let mut actions: Vec<AnyElement> = Vec::new();
        let subtitle = if self.unsupported {
            UNSUPPORTED.to_owned()
        } else if let Some(view) = &on {
            let (sync, edit, off) = (card.clone(), card.clone(), card.clone());
            actions.push(pill("cowork.sync", "Sync now", false, can, move |_, cx| {
                sync.update(cx, |card, cx| card.sync(cx))
            }));
            actions.push(pill(
                "cowork.edit",
                "Edit",
                false,
                can,
                move |window, cx| open_settings(edit.clone(), window, cx),
            ));
            actions.push(pill("cowork.off", "Turn off", false, can, move |_, cx| {
                off.update(cx, |card, cx| card.turn_off(cx))
            }));
            let name = view.settings.as_ref().map_or("", |settings| &settings.name);
            match &view.last_sync_at {
                Some(at) => format!("As {name} · synced {}", time_ago(at, &jiff::Zoned::now())),
                None => format!("As {name}"),
            }
        } else {
            let can = can && self.view.is_some();
            actions.push(pill(
                "cowork.on",
                "Turn on CoWork",
                true,
                can,
                move |window, cx| open_settings(card.clone(), window, cx),
            ));
            "Work alongside a friend on this repository.".to_owned()
        };

        // An action's own failure, else what the last sync said.
        let failed = self.problem.clone().or_else(|| {
            let said = on.as_ref()?.problem.as_ref()?;
            Some(format!("Couldn't sync: {said}").into())
        });
        let body = match &on {
            Some(view) if !self.unsupported => self.people(view, can, narrow, cx),
            _ => Vec::new(),
        };

        let theme = theme(cx);
        let colors = palette(cx);
        div()
            .semantic("cowork", Role::Group)
            .aria_label("CoWork")
            .p(r(theme.space.s16))
            .rounded(r(theme.radius.card))
            .bg(hsla(colors.surface.sunk))
            .flex()
            .flex_col()
            .gap(r(theme.space.s12))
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
                            .child(
                                div()
                                    .type_style(&theme.typography.desktop.ui_strong)
                                    .text_color(hsla(colors.text.primary))
                                    .child("CoWork"),
                            )
                            .child(line("cowork.state", Role::Status, subtitle, cx)),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_wrap()
                            .gap(r(theme.space.s8))
                            .children(actions),
                    ),
            )
            .children(failed.map(|text| problem("cowork.problem", text, cx)))
            .children(body)
    }
}
