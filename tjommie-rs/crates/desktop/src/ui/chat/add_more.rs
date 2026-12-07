//! Add more…, from the chat bar's picker: make an agent yourself (New agent), or describe it to the AI. A description
//! goes to the project's lead as one message, with your rules and (by default) an ask to read the project first; the
//! lead drafts the agent with `draft_agent`, and its card follows in the lead's chat.

use std::rc::Rc;

use gpui::{
    App, AppContext as _, Entity, ParentElement as _, Role, SharedString,
    StatefulInteractiveElement as _, Styled as _, Window, div,
};
use gpui_kit::component::WindowExt as _;
use gpui_kit::component::input::TextareaState;
use protocol::projects::{Project, ProjectRole};
use protocol::wire::{ChatSend, method};

use crate::guard::guarded_async;
use crate::model::labels::error_text;
use crate::semantic::SemanticExt as _;
use crate::ui::fields::{TextArea, problem};
use crate::ui::primitives::button::{Pill, PillVariant};
use crate::ui::primitives::dialog::{self, title};
use crate::ui::shell::route::{Navigate as _, Route};
use crate::ui::store;
use crate::ui::style::{TypeExt as _, hsla, palette, r, theme};

/// The dialog while it is open.
struct AddMore {
    describing: bool,
    what: Entity<TextareaState>,
    rules: Entity<TextareaState>,
    read_project: bool,
    busy: bool,
    problem: Option<SharedString>,
}

/// The message Describe it to AI sends the lead.
pub fn ask(what: &str, rules: &[String], read_project: bool) -> String {
    let mut lines = vec![
        "Draft an agent for this project.".to_owned(),
        format!("What it should do: {}", what.trim()),
    ];
    if !rules.is_empty() {
        lines.push("Rules from me:".to_owned());
        lines.extend(rules.iter().map(|rule| format!("- {rule}")));
    }
    lines.push(if read_project {
        "Read the project first, and add any rules it needs; put all the rules in its instructions."
            .to_owned()
    } else {
        "Add any rules it needs; put all the rules in its instructions.".to_owned()
    });
    lines.join("\n")
}

/// Opens Add more… for `project`, from the chat with `from_bot`.
pub fn open(
    project: Project,
    allowed: Vec<String>,
    from_bot: String,
    window: &mut Window,
    cx: &mut App,
) {
    let what = cx.new(|cx| TextareaState::new(window, cx));
    let rules = cx.new(|cx| TextareaState::new(window, cx));
    let form = cx.new(|_| AddMore {
        describing: false,
        what,
        rules,
        read_project: true,
        busy: false,
        problem: None,
    });
    let lead = project
        .input
        .members
        .iter()
        .find(|member| member.roles.contains(&ProjectRole::Lead))
        .map(|member| member.bot_id.clone());
    let context = super::project_panel::context_lines(&from_bot, cx);
    let handle = window.window_handle();
    dialog::open_dialog(window, cx, move |surface, window, cx| {
        let theme = theme(cx);
        let colors = palette(cx);
        let state = form.read(cx);
        let (describing, busy, failed, read_project) = (
            state.describing,
            state.busy,
            state.problem.clone(),
            state.read_project,
        );
        let note = |id: &'static str, text: String| {
            div()
                .semantic(id, Role::Paragraph)
                .aria_label(SharedString::from(text.clone()))
                .type_style(&theme.typography.desktop.small)
                .text_color(hsla(colors.text.secondary))
                .child(text)
        };
        let label = |text: &'static str| {
            div()
                .pt(r(theme.space.s12))
                .pb(r(theme.space.s4))
                .type_style(&theme.typography.desktop.label)
                .text_color(hsla(colors.text.tertiary))
                .child(text)
        };
        let create = {
            let (project, allowed, from_bot) = (project.clone(), allowed.clone(), from_bot.clone());
            Pill::new("add_more.create", "Create agent")
                .variant(if describing {
                    PillVariant::Grey
                } else {
                    PillVariant::Primary
                })
                .on_press(move |window, cx| {
                    window.close_dialog(cx);
                    let from_bot = from_bot.clone();
                    let done: Rc<dyn Fn(&mut App)> = Rc::new(move |cx: &mut App| {
                        super::project_panel::reopened(&from_bot, cx);
                    });
                    super::new_agent::open(
                        project.clone(),
                        allowed.clone(),
                        None,
                        done,
                        window,
                        cx,
                    );
                })
        };
        let choices = div()
            .flex()
            .flex_wrap()
            .gap(r(theme.space.s8))
            .child(create);
        let choices = match &lead {
            Some(_) => {
                let form = form.clone();
                choices.child(
                    Pill::new("add_more.describe", "Describe it to AI")
                        .variant(if describing {
                            PillVariant::Primary
                        } else {
                            PillVariant::Grey
                        })
                        .on_press(move |_, cx| {
                            form.update(cx, |form, cx| {
                                form.describing = true;
                                cx.notify();
                            })
                        }),
                )
            }
            None => choices,
        };
        let mut body = div()
            .flex()
            .flex_col()
            .gap(r(theme.space.s4))
            .child(choices);
        if lead.is_none() {
            body = body.child(note(
                "add_more.no_lead",
                "This team has no lead to ask.".to_owned(),
            ));
        }
        let send = (describing && lead.is_some()).then(|| {
            let (form, lead) = (form.clone(), lead.clone().unwrap_or_default());
            Pill::new("add_more.send", "Send to the lead")
                .variant(PillVariant::Primary)
                .disabled(busy)
                .on_press(move |_, cx| send(form.clone(), lead.clone(), handle, cx))
        });
        if describing {
            let toggle = {
                let form = form.clone();
                Pill::new(
                    "add_more.read_project",
                    if read_project {
                        "Ask it to read the project first: On"
                    } else {
                        "Ask it to read the project first: Off"
                    },
                )
                .small()
                .on_press(move |_, cx| {
                    form.update(cx, |form, cx| {
                        form.read_project = !form.read_project;
                        cx.notify();
                    })
                })
            };
            body = body
                .child(label("What should the agent do?"))
                .child(TextArea::new(
                    "add_more.what",
                    "What should the agent do?",
                    &state.what,
                ))
                .child(label("Rules (one per line)"))
                .child(TextArea::new("add_more.rules", "Rules", &state.rules))
                .child(label("Project context"))
                .child(note("add_more.context", context.join("\n")))
                .child(div().pt(r(theme.space.s8)).child(toggle));
        }
        surface
            .w(window.rem_size() * 30.)
            .title(title("Add more", cx))
            .on_ok(|_, _, _| false)
            .child(body)
            .problem(failed.map(|why| problem("add_more.problem", why, cx)))
            .footer(
                div()
                    .flex()
                    .justify_end()
                    .gap(r(theme.space.s8))
                    .child(
                        Pill::new("dialog.cancel", "Cancel")
                            .on_press(|window, cx| window.close_dialog(cx)),
                    )
                    .children(send),
            )
    });
}

/// Sends the description to the lead and opens the lead's chat; a refusal stays in the dialog.
fn send(form: Entity<AddMore>, lead: String, handle: gpui::AnyWindowHandle, cx: &mut App) {
    let state = form.read(cx);
    let what = state.what.read(cx).value().to_string();
    if what.trim().is_empty() {
        form.update(cx, |form, cx| {
            form.problem = Some("Say what the agent should do.".into());
            cx.notify();
        });
        return;
    }
    let rules: Vec<String> = state
        .rules
        .read(cx)
        .value()
        .lines()
        .map(str::trim)
        .filter(|rule| !rule.is_empty())
        .map(str::to_owned)
        .collect();
    let text = ask(&what, &rules, state.read_project);
    form.update(cx, |form, cx| {
        form.busy = true;
        form.problem = None;
        cx.notify();
    });
    let call = store::request::<method::ChatSend>(
        cx,
        ChatSend {
            bot_id: lead.clone(),
            text,
            files: Vec::new(),
            attachment_ids: Vec::new(),
        },
    );
    cx.spawn(async move |cx| {
        guarded_async("send the description to the lead", async move {
            let sent = call.await;
            cx.update(|cx| match sent {
                Ok(_) => {
                    let _ = handle.update(cx, |_, window, cx| window.close_dialog(cx));
                    cx.navigate(Route::Chat(lead.clone()));
                }
                Err(error) => form.update(cx, |form, cx| {
                    form.busy = false;
                    form.problem = Some(error_text(&error).into());
                    cx.notify();
                }),
            });
        })
        .await;
    })
    .detach();
}
