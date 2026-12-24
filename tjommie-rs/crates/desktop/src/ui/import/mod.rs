//! Import agents from a folder (plan 2026-12-09-mac-m3 §4.4, 0.8.1 without "Import from a PC"): a copied Tjommie data
//! folder, from Windows or another Mac. The first run asks once (Start fresh · Import from a folder) and Settings,
//! Agents keeps "Import agents". Both show the same flow: the folder picker, the preview, the progress with Cancel,
//! and the result with what to do next. One flow per app, a global, so the first run can keep its result on screen
//! after the imported agents arrive. Only on the computer that runs the agents: the daemon refuses a paired device.

use std::path::Path;
use std::sync::{Arc, Mutex, PoisonError};

use futures::StreamExt as _;
use gpui::{
    AnyElement, App, Global, IntoElement as _, ParentElement as _, PathPromptOptions, Role,
    SharedString, StatefulInteractiveElement as _, Styled as _, Task, Window, div, relative,
};
use protocol::migration::{
    ImportAgent, ImportAgentStatus, ImportChoice, ImportChoose, ImportFolder, ImportPreview,
    ImportRun, ImportSummary,
};
use protocol::model::Provider;
use protocol::wire::{Empty, method};

use crate::guard::guarded_async;
use crate::model::format::file_size;
use crate::model::labels::{UNKNOWN_PROVIDER_MESSAGE, error_text};
use crate::model::setup::provider_name;
use crate::semantic::SemanticExt as _;
use crate::ui::fields::problem;
use crate::ui::primitives::button::{Pill, PillVariant};
use crate::ui::primitives::settings_row::SettingsRow;
use crate::ui::primitives::toggle::Toggle;
use crate::ui::shell::{Chrome, pair_pc};
use crate::ui::store;
use crate::ui::style::{TypeExt as _, hsla, palette, r, theme};

#[cfg(all(test, target_os = "macos"))]
mod tests;

/// What a cancelled import says: the daemon deletes the stage, so nothing changed.
pub(crate) const CANCELLED: &str = "Import cancelled. Nothing changed.";

/// The import, one per app.
#[derive(Default)]
struct Flow {
    /// `import.state` has been asked this run.
    asked: bool,
    /// Its answer's choice once it came: `Some(None)` is a computer that hasn't chosen yet. `None` while unknown or
    /// when the daemon can't answer (an older one): then the first run stays as it was.
    choice: Option<Option<ImportChoice>>,
    /// Where the import started: the first run keeps its screen until the result is closed.
    from_first_run: bool,
    stage: Stage,
    problem: Option<SharedString>,
    /// Bumped by each run, so a late answer to an earlier one changes nothing.
    run: u64,
    /// The `import.progress` feed while a run is on.
    progress: Option<Task<()>>,
}

impl Global for Flow {}

#[derive(Clone, Default)]
enum Stage {
    #[default]
    Idle,
    /// The folder is being read (`import.preview`).
    Reading,
    Preview(Box<Picked>),
    Running {
        done: u64,
        total: u64,
        cancelling: bool,
    },
    Done(Box<ImportSummary>),
}

/// The preview and what the user picked in it.
#[derive(Clone)]
struct Picked {
    folder: String,
    preview: ImportPreview,
    agents: Vec<String>,
    history: bool,
    routines: bool,
    files: bool,
}

impl Picked {
    /// Every agent that can come in is picked, and every switch is on.
    fn new(folder: String, preview: ImportPreview) -> Self {
        let agents = preview
            .agents
            .iter()
            .filter(|agent| {
                agent.status != ImportAgentStatus::AlreadyHere
                    && agent.provider != Provider::Unknown
            })
            .map(|agent| agent.id.clone())
            .collect();
        Picked {
            folder,
            preview,
            agents,
            history: true,
            routines: true,
            files: true,
        }
    }

    /// What this run needs, as the daemon counts it: the picked agents not already here, their folders if Files is on
    /// and their shared files if History is on too. Not `total_bytes`, which is the whole folder.
    fn needed(&self) -> u64 {
        if !self.files {
            return 0;
        }
        self.preview
            .agents
            .iter()
            .filter(|agent| {
                agent.status != ImportAgentStatus::AlreadyHere && self.agents.contains(&agent.id)
            })
            .map(|agent| agent.bytes + if self.history { agent.file_bytes } else { 0 })
            .sum()
    }

    /// Free space must be at least twice what comes in (plan §4.8): the stage, then the agents' folders. Unknown free
    /// space doesn't hold the import back; the daemon checks it the same way.
    fn short(&self) -> bool {
        self.preview
            .free_bytes
            .is_some_and(|free| free < self.needed().saturating_mul(2))
    }
}

fn change(cx: &mut App, edit: impl FnOnce(&mut Flow)) {
    edit(cx.default_global::<Flow>());
    cx.refresh_windows();
}

fn stage(cx: &App) -> Stage {
    cx.try_global::<Flow>()
        .map(|flow| flow.stage.clone())
        .unwrap_or_default()
}

fn said(cx: &App) -> Option<SharedString> {
    cx.try_global::<Flow>()
        .and_then(|flow| flow.problem.clone())
}

/// Whether the window's daemon is this computer's own: import reads a folder on this computer, and the daemon refuses
/// a paired device. Mac only for now: Windows' first run and Settings stay as they were.
pub(crate) fn here(cx: &App) -> bool {
    cfg!(target_os = "macos") && store::state(cx).host.is_none() && !pair_pc::remote_only(cx)
}

/// "this Mac" or "this PC".
fn this_computer(cx: &App) -> &'static str {
    if Chrome::of(cx) == Chrome::Mac {
        "this Mac"
    } else {
        "this PC"
    }
}

/// Whether the first run is showing an import: it stays until the result is closed, even once agents exist.
pub(crate) fn holds_first_run(cx: &App) -> bool {
    cx.try_global::<Flow>()
        .is_some_and(|flow| flow.from_first_run && !matches!(flow.stage, Stage::Idle))
}

/// The first run's import: the choice while this computer hasn't made one, or the import started from it. `None`
/// leaves the first run as it was: a paired device, an older daemon, or a choice made. Existing users have agents, so
/// they never get here.
pub(crate) fn first_run(window: &mut Window, cx: &mut App) -> Option<AnyElement> {
    if !here(cx) {
        return None;
    }
    ask_state(cx);
    if holds_first_run(cx) {
        return Some(page(flow_body(window, cx), cx));
    }
    let unchosen = cx
        .try_global::<Flow>()
        .is_some_and(|flow| flow.choice == Some(None));
    unchosen.then(|| choice(cx))
}

/// `import.state`, once per run, once the daemon is connected.
fn ask_state(cx: &mut App) {
    if cx.try_global::<Flow>().is_some_and(|flow| flow.asked)
        || store::state(cx).connection != crate::model::state::Connection::Ready
    {
        return;
    }
    cx.default_global::<Flow>().asked = true;
    let call = store::request::<method::ImportState>(cx, Empty {});
    cx.spawn(async move |cx| {
        guarded_async("read the import state", async move {
            // An older daemon doesn't know the method: the first run stays as it was.
            if let Ok(state) = call.await {
                cx.update(|cx| change(cx, |flow| flow.choice = Some(state.choice)));
            }
        })
        .await;
    })
    .detach();
}

/// The first run's frame: as wide as Set up Tjommie.
fn page(body: AnyElement, cx: &App) -> AnyElement {
    div()
        .mx_auto()
        .w_full()
        .max_w(r(808.))
        .pt(r(theme(cx).space.s24))
        .flex()
        .flex_col()
        .child(body)
        .into_any_element()
}

fn title(id: &'static str, text: String, cx: &App) -> AnyElement {
    let theme = theme(cx);
    div()
        .semantic(id, Role::Heading)
        .aria_label(text.clone())
        .type_style(&theme.typography.desktop.display_m)
        .text_color(hsla(palette(cx).text.primary))
        .child(text)
        .into_any_element()
}

fn paragraph(id: impl Into<SharedString>, text: String, cx: &App) -> AnyElement {
    let theme = theme(cx);
    div()
        .semantic(id, Role::Paragraph)
        .aria_label(text.clone())
        .mt(r(theme.space.s8))
        .type_style(&theme.typography.desktop.ui)
        .text_color(hsla(palette(cx).text.secondary))
        .child(text)
        .into_any_element()
}

/// "Set up this Mac's agents": Start fresh · Import from a folder.
fn choice(cx: &App) -> AnyElement {
    let theme = theme(cx);
    let computer = this_computer(cx);
    page(
        div()
            .flex()
            .flex_col()
            .child(title(
                "import.choice.title",
                format!("Set up {computer}'s agents"),
                cx,
            ))
            .child(paragraph(
                "import.choice.intro",
                "Start with no agents, or bring agents from a copied Tjommie folder, from Windows or another Mac."
                    .to_owned(),
                cx,
            ))
            .child(
                div()
                    .mt(r(theme.space.s32))
                    .flex()
                    .flex_wrap()
                    .gap(r(theme.space.s12))
                    .child(
                        Pill::new("import.choice.fresh", "Start fresh")
                            .variant(PillVariant::Primary)
                            .on_press(|_, cx| start_fresh(cx)),
                    )
                    .child(
                        Pill::new("import.choice.folder", "Import from a folder")
                            .on_press(|_, cx| choose_folder(true, cx)),
                    ),
            )
            .children(said(cx).map(|text| problem("import.problem", text, cx)))
            .into_any_element(),
        cx,
    )
}

fn start_fresh(cx: &mut App) {
    let call = store::request::<method::ImportChoose>(
        cx,
        ImportChoose {
            choice: ImportChoice::Fresh,
        },
    );
    cx.spawn(async move |cx| {
        guarded_async("start fresh", async move {
            let done = call.await;
            cx.update(|cx| {
                change(cx, |flow| match done {
                    Ok(_) => {
                        flow.choice = Some(Some(ImportChoice::Fresh));
                        flow.problem = None;
                    }
                    Err(error) => flow.problem = Some(error_text(&error).into()),
                })
            });
        })
        .await;
    })
    .detach();
}

/// The system's folder picker, then the preview of the folder chosen.
fn choose_folder(from_first_run: bool, cx: &mut App) {
    let picked = crate::ui::prompt_for_paths(
        PathPromptOptions {
            files: false,
            directories: true,
            multiple: false,
            prompt: None,
        },
        cx,
    );
    cx.spawn(async move |cx| {
        guarded_async("choose a folder to import", async move {
            let Ok(Ok(Some(paths))) = picked.await else {
                return;
            };
            let Some(folder) = paths.first() else {
                return;
            };
            let folder = folder.to_string_lossy().into_owned();
            let call = cx.update(|cx| {
                change(cx, |flow| {
                    flow.from_first_run = from_first_run;
                    flow.stage = Stage::Reading;
                    flow.problem = None;
                });
                store::request::<method::ImportPreview>(
                    cx,
                    ImportFolder {
                        folder: folder.clone(),
                    },
                )
            });
            let read = call.await;
            cx.update(|cx| {
                change(cx, |flow| {
                    // Back out while it was read: nothing to show.
                    if !matches!(flow.stage, Stage::Reading) {
                        return;
                    }
                    match read {
                        Ok(preview) => {
                            flow.stage = Stage::Preview(Box::new(Picked::new(folder, preview)))
                        }
                        Err(error) => {
                            flow.stage = Stage::Idle;
                            flow.problem = Some(error_text(&error).into());
                        }
                    }
                })
            });
        })
        .await;
    })
    .detach();
}

/// Settings, Agents: "Import agents", and the flow under it when it started here.
pub(crate) fn settings_card(window: &mut Window, cx: &mut App) -> Option<AnyElement> {
    if !here(cx) {
        return None;
    }
    let busy = !matches!(stage(cx), Stage::Idle | Stage::Done(_));
    let from_first_run = cx
        .try_global::<Flow>()
        .is_some_and(|flow| flow.from_first_run);
    let row = SettingsRow::new("Import agents")
        .description(
            "Bring agents, their chats and routines from a copied Tjommie folder, from Windows or another Mac. \
             Agents already here stay as they are.",
        )
        .control(
            Pill::new("settings.import.choose", "Choose folder…")
                .disabled(busy)
                .on_press(|_, cx| choose_folder(false, cx)),
        );
    let body = (!from_first_run).then(|| flow_body(window, cx));
    Some(
        div()
            .flex()
            .flex_col()
            .child(crate::ui::settings::heading("Import", cx))
            .child(crate::ui::settings::card(cx).child(row))
            .children(body)
            .into_any_element(),
    )
}

/// The flow's screen for its stage, and the last problem under it.
fn flow_body(window: &mut Window, cx: &mut App) -> AnyElement {
    let shown = match stage(cx) {
        Stage::Idle => None,
        Stage::Reading => Some(reading(cx)),
        Stage::Preview(picked) => Some(preview(&picked, window, cx)),
        Stage::Running {
            done,
            total,
            cancelling,
        } => Some(running(done, total, cancelling, cx)),
        Stage::Done(summary) => Some(result(&summary, cx)),
    };
    div()
        .mt(r(theme(cx).space.s16))
        .flex()
        .flex_col()
        .children(shown)
        .children(said(cx).map(|text| problem("import.problem", text, cx)))
        .into_any_element()
}

/// "Reading the folder…" with Cancel: back to where it started; the preview's late answer is then dropped.
fn reading(cx: &App) -> AnyElement {
    div()
        .flex()
        .flex_col()
        .child(status(
            "import.reading",
            "Reading the folder…".to_owned(),
            cx,
        ))
        .child(div().mt(r(theme(cx).space.s16)).flex().child(back()))
        .into_any_element()
}

/// Cancel before anything runs: back to Idle, nothing changed.
fn back() -> Pill {
    Pill::new("import.back", "Cancel").on_press(|_, cx| {
        change(cx, |flow| {
            flow.stage = Stage::Idle;
            flow.problem = None;
        })
    })
}

fn status(id: &'static str, text: String, cx: &App) -> AnyElement {
    let theme = theme(cx);
    div()
        .semantic(id, Role::Status)
        .aria_label(text.clone())
        .mt(r(theme.space.s8))
        .type_style(&theme.typography.desktop.ui)
        .text_color(hsla(palette(cx).text.secondary))
        .child(text)
        .into_any_element()
}

/// "512 bytes" … "1.5 MB", then GB: free space is rarely under a gigabyte.
pub(crate) fn size(bytes: u64) -> String {
    const GB: u64 = 1024 * 1024 * 1024;
    if bytes < GB {
        return file_size(bytes);
    }
    let tenths = (u128::from(bytes) * 10 + u128::from(GB / 2)) / u128::from(GB);
    format!("{}.{} GB", tenths / 10, tenths % 10)
}

/// One agent's line: provider, model, messages and size, then what happens to it.
pub(crate) fn agent_line(agent: &ImportAgent) -> String {
    let messages = if agent.messages == 1 {
        "1 message".to_owned()
    } else {
        format!("{} messages", agent.messages)
    };
    let status = match &agent.status {
        ImportAgentStatus::New => "New".to_owned(),
        ImportAgentStatus::AlreadyHere => "Already here, left as it is".to_owned(),
        ImportAgentStatus::Renamed { to } => format!("Will be renamed to {to}"),
    };
    if agent.provider == Provider::Unknown {
        return format!(
            "{UNKNOWN_PROVIDER_MESSAGE} · {messages} · {} · {status}",
            size(agent.bytes)
        );
    }
    format!(
        "{} · {} · {messages} · {} · {status}",
        provider_name(agent.provider),
        agent.model,
        size(agent.bytes)
    )
}

fn edit_picked(cx: &mut App, edit: impl FnOnce(&mut Picked)) {
    change(cx, |flow| {
        if let Stage::Preview(picked) = &mut flow.stage {
            edit(picked);
        }
    });
}

fn preview(picked: &Picked, _window: &mut Window, cx: &mut App) -> AnyElement {
    let theme = theme(cx);
    let computer = this_computer(cx);
    let source = if picked.preview.source.is_empty() {
        Path::new(&picked.folder)
            .file_name()
            .map(|name| name.to_string_lossy().into_owned())
            .unwrap_or_else(|| picked.folder.clone())
    } else {
        picked.preview.source.clone()
    };
    let count = picked.preview.agents.len();
    let lead = if count == 1 {
        format!("1 agent in {source}.")
    } else {
        format!("{count} agents in {source}.")
    };
    let mut agents = crate::ui::settings::card(cx);
    for (index, agent) in picked.preview.agents.iter().enumerate() {
        let mut row = SettingsRow::new(agent.name.clone()).description(agent_line(agent));
        if agent.status != ImportAgentStatus::AlreadyHere && agent.provider != Provider::Unknown {
            let id = agent.id.clone();
            row = row.control(
                Toggle::new(
                    format!("import.agent.{index}"),
                    format!("Import {}", agent.name),
                    picked.agents.contains(&agent.id),
                )
                .on_toggle(move |on, _, cx| {
                    let id = id.clone();
                    edit_picked(cx, |picked| {
                        picked.agents.retain(|each| *each != id);
                        if on {
                            picked.agents.push(id);
                        }
                    })
                }),
            );
        }
        if index > 0 {
            row = row.ruled();
        }
        agents = agents.child(
            div()
                .semantic(format!("import.agent_row.{index}"), Role::Group)
                .aria_label(format!("{}. {}", agent.name, agent_line(agent)))
                .child(row),
        );
    }
    let routines = picked.preview.routines;
    let switch = |id: &'static str,
                  label: &'static str,
                  description: String,
                  on: bool,
                  set: fn(&mut Picked, bool)| {
        SettingsRow::new(label).description(description).control(
            Toggle::new(id, label, on)
                .on_toggle(move |on, _, cx| edit_picked(cx, |picked| set(picked, on))),
        )
    };
    let switches = crate::ui::settings::card(cx)
        .child(switch(
            "import.history",
            "History",
            "Each agent's chats and messages.".to_owned(),
            picked.history,
            |picked, on| picked.history = on,
        ))
        .child(
            switch(
                "import.routines",
                "Routines",
                format!(
                    "{routines} {}. They come in paused.",
                    if routines == 1 { "routine" } else { "routines" }
                ),
                picked.routines,
                |picked, on| picked.routines = on,
            )
            .ruled(),
        )
        .child(
            switch(
                "import.files",
                "Files",
                "Each agent's own folder and attachments.".to_owned(),
                picked.files,
                |picked, on| picked.files = on,
            )
            .ruled(),
        );
    let short = picked.short();
    let needs = format!("Needs about {}.", size(picked.needed()));
    let space = match picked.preview.free_bytes {
        Some(free) => format!("{needs} {} has {} free.", capital(computer), size(free)),
        None => needs,
    };
    let none = picked.agents.is_empty();
    let run = Pill::new("import.run", "Import")
        .variant(PillVariant::Primary)
        .disabled(short || none)
        .on_press(|_, cx| run(cx));
    div()
        .flex()
        .flex_col()
        .child(title("import.preview.title", "Import agents".to_owned(), cx))
        .child(paragraph("import.preview.lead", lead, cx))
        .child(agents)
        .child(switches)
        .child(status("import.space", space, cx))
        .children(short.then(|| {
            problem(
                "import.space_short",
                format!("There isn't enough free space on {computer}. Free some up, or import fewer agents."),
                cx,
            )
        }))
        .child(
            div()
                .mt(r(theme.space.s24))
                .flex()
                .gap(r(theme.space.s12))
                .child(run)
                .child(back()),
        )
        .into_any_element()
}

fn capital(text: &str) -> String {
    let mut chars = text.chars();
    chars
        .next()
        .map(|first| first.to_uppercase().chain(chars).collect())
        .unwrap_or_default()
}

/// `import.run` with what was picked, following `import.progress` until it answers.
fn run(cx: &mut App) {
    let Stage::Preview(picked) = stage(cx) else {
        return;
    };
    let latest = Arc::new(Mutex::new(None::<(u64, u64)>));
    let seen = Arc::clone(&latest);
    let mut feed = store::events(cx, move |event| match event {
        protocol::Event::ImportProgress(progress) => {
            *seen.lock().unwrap_or_else(PoisonError::into_inner) =
                Some((progress.done_bytes, progress.total_bytes));
            true
        }
        _ => false,
    });
    let following = cx.spawn(async move |cx| {
        guarded_async("follow the import", async move {
            while feed.arrivals.next().await.is_some() {
                let now = *latest.lock().unwrap_or_else(PoisonError::into_inner);
                if let Some((now_done, now_total)) = now {
                    cx.update(|cx| {
                        change(cx, |flow| {
                            if let Stage::Running { done, total, .. } = &mut flow.stage {
                                *done = now_done;
                                *total = now_total;
                            }
                        })
                    });
                }
            }
        })
        .await;
    });
    let call = store::request::<method::ImportRun>(
        cx,
        ImportRun {
            folder: picked.folder.clone(),
            agents: picked.agents.clone(),
            history: picked.history,
            routines: picked.routines,
            files: picked.files,
        },
    );
    let mut this_run = 0;
    change(cx, |flow| {
        flow.run += 1;
        this_run = flow.run;
        flow.stage = Stage::Running {
            done: 0,
            total: picked.needed(),
            cancelling: false,
        };
        flow.problem = None;
        flow.progress = Some(following);
    });
    cx.spawn(async move |cx| {
        guarded_async("import agents", async move {
            let done = call.await;
            cx.update(|cx| {
                change(cx, |flow| {
                    if flow.run != this_run {
                        return;
                    }
                    flow.progress = None;
                    let cancelled = matches!(
                        flow.stage,
                        Stage::Running {
                            cancelling: true,
                            ..
                        }
                    );
                    match done {
                        Ok(summary) => {
                            flow.choice = Some(Some(ImportChoice::Imported));
                            flow.stage = Stage::Done(Box::new(summary));
                        }
                        Err(_) if cancelled => {
                            flow.stage = Stage::Idle;
                            flow.problem = Some(CANCELLED.into());
                        }
                        Err(error) => {
                            flow.stage = Stage::Idle;
                            flow.problem = Some(error_text(&error).into());
                        }
                    }
                })
            });
        })
        .await;
    })
    .detach();
}

fn cancel(cx: &mut App) {
    change(cx, |flow| {
        if let Stage::Running { cancelling, .. } = &mut flow.stage {
            *cancelling = true;
        }
    });
    let call = store::request::<method::ImportCancel>(cx, Empty {});
    cx.spawn(async move |cx| {
        guarded_async("cancel the import", async move {
            // The run's own answer ends the screen; a refused cancel says why and the run goes on.
            if let Err(error) = call.await {
                cx.update(|cx| {
                    change(cx, |flow| {
                        if let Stage::Running { cancelling, .. } = &mut flow.stage {
                            *cancelling = false;
                            flow.problem = Some(error_text(&error).into());
                        }
                    })
                });
            }
        })
        .await;
    })
    .detach();
}

/// The bar, how far it is, and Cancel.
fn running(done: u64, total: u64, cancelling: bool, cx: &App) -> AnyElement {
    let theme = theme(cx);
    let colors = palette(cx);
    let fraction = if total == 0 {
        0.
    } else {
        (done.min(total) as f64 / total as f64) as f32
    };
    let percent = (fraction * 100.).round() as u32;
    let words = if cancelling {
        "Cancelling…".to_owned()
    } else {
        format!("Importing… {percent}%")
    };
    div()
        .flex()
        .flex_col()
        .child(title(
            "import.running.title",
            "Importing agents".to_owned(),
            cx,
        ))
        .child(
            div()
                .semantic("import.progress", Role::Status)
                .aria_label(words.clone())
                .mt(r(theme.space.s16))
                .flex()
                .flex_col()
                .gap(r(theme.space.s8))
                .child(
                    div()
                        .h(r(6.))
                        .w_full()
                        .rounded(r(3.))
                        .bg(hsla(colors.line.base))
                        .child(
                            div()
                                .h_full()
                                .w(relative(fraction))
                                .rounded(r(3.))
                                .bg(hsla(colors.action.primary)),
                        ),
                )
                .child(
                    div()
                        .type_style(&theme.typography.desktop.small)
                        .text_color(hsla(colors.text.secondary))
                        .child(words),
                ),
        )
        .child(
            div().mt(r(theme.space.s24)).flex().child(
                Pill::new("import.cancel", "Cancel")
                    .disabled(cancelling)
                    .on_press(|_, cx| cancel(cx)),
            ),
        )
        .into_any_element()
}

/// What's left to do after an import, one line each.
pub(crate) fn checklist(summary: &ImportSummary, computer: &str) -> Vec<String> {
    let mut lines = Vec::new();
    let names: Vec<&str> = summary
        .needs_sign_in
        .iter()
        .filter(|provider| **provider != Provider::Unknown)
        .map(|provider| provider_name(*provider))
        .collect();
    if !names.is_empty() {
        lines.push(format!(
            "Sign in to {} on {computer}, in Settings, Accounts.",
            names.join(" and ")
        ));
    }
    if !summary.needs_folder.is_empty() {
        lines.push(format!(
            "Choose a project folder for {}: their old ones stay on the other computer.",
            summary.needs_folder.join(", ")
        ));
    }
    if summary.routines_paused > 0 {
        let count = summary.routines_paused;
        lines.push(if count == 1 {
            "Turn on the routine when you're ready: it came in paused.".to_owned()
        } else {
            format!("Turn on the {count} routines when you're ready: they came in paused.")
        });
    }
    lines.push(
        "Imported agents start at Always ask. Give each one more freedom in its settings."
            .to_owned(),
    );
    lines
}

/// "Imported N agents", then what to do next, and Done.
fn result(summary: &ImportSummary, cx: &App) -> AnyElement {
    let theme = theme(cx);
    let colors = palette(cx);
    let headline = if summary.imported == 1 {
        "Imported 1 agent".to_owned()
    } else {
        format!("Imported {} agents", summary.imported)
    };
    let skipped = (summary.skipped > 0).then(|| {
        let text = if summary.skipped == 1 {
            "1 was already here and was left as it is.".to_owned()
        } else {
            format!(
                "{} were already here and were left as they are.",
                summary.skipped
            )
        };
        paragraph("import.result.skipped", text, cx)
    });
    let items = checklist(summary, this_computer(cx))
        .into_iter()
        .enumerate()
        .map(|(index, line)| {
            div()
                .semantic(format!("import.result.todo.{index}"), Role::ListItem)
                .aria_label(line.clone())
                .flex()
                .gap(r(theme.space.s8))
                .mt(r(theme.space.s8))
                .type_style(&theme.typography.desktop.ui)
                .text_color(hsla(colors.text.primary))
                .child("•")
                .child(div().flex_1().min_w_0().child(line))
        });
    div()
        .flex()
        .flex_col()
        .child(title("import.result.title", headline, cx))
        .children(skipped)
        .child(
            div()
                .semantic("import.result.todo", Role::List)
                .aria_label("What to do next")
                .mt(r(theme.space.s16))
                .flex()
                .flex_col()
                .children(items),
        )
        .child(
            div().mt(r(theme.space.s24)).flex().child(
                Pill::new("import.done", "Done")
                    .variant(PillVariant::Primary)
                    .on_press(|_, cx| {
                        change(cx, |flow| {
                            flow.stage = Stage::Idle;
                            flow.from_first_run = false;
                            flow.problem = None;
                        })
                    }),
            ),
        )
        .into_any_element()
}
