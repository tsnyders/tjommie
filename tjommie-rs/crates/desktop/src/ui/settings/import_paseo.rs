//! Import from Paseo, on an account's card: Paseo's agent profiles on this computer, for this account's provider,
//! grouped by their flow (leads, workers, specialists, security, review) and filtered by family (Kuumba, ShelfTech,
//! General). The ticked ones become agents on this account, copied as `import_agents` copies (the role as the name, the
//! profile's notes as the instructions).

use gpui::{
    AnyElement, App, AppContext as _, Entity, IntoElement as _, ParentElement as _, SharedString,
    StatefulInteractiveElement as _, Styled as _, Window, div,
};
use gpui_kit::component::WindowExt as _;
use protocol::accounts::AccountInfo;
use protocol::model::{BotColor, BotShape, Provider};
use protocol::project_chat::PaseoProfile;
use protocol::wire::{Empty, method};

use super::import_agents::{copy_input, create_all, taken_names, with_models};
use crate::guard::guarded_async;
use crate::semantic::SemanticExt as _;
use crate::ui::fields::problem;
use crate::ui::primitives::button::{Pill, PillVariant};
use crate::ui::primitives::dialog::{self, title};
use crate::ui::store;
use crate::ui::style::{TypeExt as _, hsla, palette, r, theme};

/// Paseo's provider id as Tjommie's: `claude-<anything>` is another Claude account in Paseo.
pub fn tjommie_provider(paseo: &str) -> Option<Provider> {
    match paseo {
        "claude" => Some(Provider::Claude),
        claude if claude.starts_with("claude-") => Some(Provider::Claude),
        "codex" => Some(Provider::Codex),
        "antigravity" => Some(Provider::Antigravity),
        "opencode" => Some(Provider::OpenCode),
        _ => None,
    }
}

/// The family a profile's name starts with.
pub fn family(name: &str) -> &'static str {
    if name.starts_with("Kuumba - ") || name.starts_with("Kuumba ") {
        "Kuumba"
    } else if name.starts_with("ShelfTech - ") || name.starts_with("ShelfTech ") {
        "ShelfTech"
    } else if name.starts_with("General - ") {
        "General"
    } else {
        "Other"
    }
}

/// The role: the name without its family prefix or a trailing " — <model>".
pub fn role(name: &str) -> String {
    let name = ["Kuumba - ", "ShelfTech - ", "General - "]
        .iter()
        .find_map(|prefix| name.strip_prefix(prefix))
        .unwrap_or(name);
    name.split(" — ").next().unwrap_or(name).trim().to_owned()
}

/// The family an account is named for ("Claude Shelftech" → ShelfTech), which the dialog opens on; else All.
fn own_family(label: &str) -> &'static str {
    let label = label.to_lowercase();
    if label.contains("shelftech") {
        "ShelfTech"
    } else if label.contains("kuumba") {
        "Kuumba"
    } else {
        "All"
    }
}

/// Where a role sits in the flow, in order.
pub const FLOWS: [(&str, &str); 6] = [
    ("leads", "Leads"),
    ("workers", "Workers"),
    ("specialists", "Specialists"),
    ("security", "Security"),
    ("review", "Review"),
    ("other", "Other"),
];

pub fn flow(role: &str) -> &'static str {
    if role.ends_with(" Lead") || role == "Lead Developer" || role == "Prompt Architect" {
        "leads"
    } else if role.ends_with(" Worker") {
        "workers"
    } else if role.starts_with("Security ") {
        "security"
    } else if [
        "Code Quality Reviewer",
        "Independent Reviewer",
        "Completion Reviewer",
        "Fix Hardener",
        "Deep Analyst",
    ]
    .contains(&role)
    {
        "review"
    } else if [
        "Investigator",
        "UI Investigator",
        "Database Engineer",
        "AI & Retrieval Engineer",
        "Frontend & UX Engineer",
        "Mobile UI Engineer",
        "DevOps Engineer",
        "Test & Verification Engineer",
        "Technical Writer",
        "Local CI Runner",
    ]
    .contains(&role)
    {
        "specialists"
    } else {
        "other"
    }
}

const COLOURS: [BotColor; 6] = [
    BotColor::Orange,
    BotColor::Teal,
    BotColor::Purple,
    BotColor::Green,
    BotColor::Blue,
    BotColor::Amber,
];

struct Importing {
    /// `None` while reading Paseo.
    profiles: Option<Vec<PaseoProfile>>,
    family: &'static str,
    chosen: Vec<String>,
    busy: bool,
    problem: Option<SharedString>,
}

/// Opens Import from Paseo for `account_id`.
pub fn open(account_id: &str, window: &mut Window, cx: &mut App) {
    let Some(target) = store::state(cx)
        .accounts
        .clone()
        .unwrap_or_default()
        .into_iter()
        .find(|account| account.id == account_id)
    else {
        return;
    };
    let form = cx.new(|_| Importing {
        profiles: None,
        family: own_family(&target.label),
        chosen: Vec::new(),
        busy: false,
        problem: None,
    });
    let read = store::request::<method::PaseoProfiles>(cx, Empty {});
    {
        let form = form.clone();
        cx.spawn(async move |cx| {
            guarded_async("read Paseo's agents", async move {
                let profiles = read.await.unwrap_or_default();
                cx.update(|cx| {
                    form.update(cx, |form, cx| {
                        form.profiles = Some(profiles);
                        cx.notify();
                    })
                });
            })
            .await;
        })
        .detach();
    }
    let handle = window.window_handle();
    dialog::open_dialog(window, cx, move |surface, window, cx| {
        let body = body(&form, &target, cx);
        let state = form.read(cx);
        let (count, busy, failed) = (state.chosen.len(), state.busy, state.problem.clone());
        let go = {
            let (form, target) = (form.clone(), target.clone());
            Pill::new(
                "paseo.go",
                if count == 1 {
                    "Import 1 agent".to_owned()
                } else {
                    format!("Import {count} agents")
                },
            )
            .variant(PillVariant::Primary)
            .disabled(busy || count == 0)
            .on_press(move |_, cx| import(form.clone(), target.clone(), handle, cx))
        };
        let theme = theme(cx);
        surface
            .w(window.rem_size() * 34.)
            .title(title(
                format!("Import from Paseo onto {}", target.label),
                cx,
            ))
            .on_ok(|_, _, _| false)
            .child(body)
            .problem(failed.map(|why| problem("paseo.problem", why, cx)))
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

fn body(form: &Entity<Importing>, target: &AccountInfo, cx: &App) -> AnyElement {
    let theme = theme(cx);
    let colors = palette(cx);
    let state = form.read(cx);
    let note = |id: &'static str, text: String| {
        div()
            .semantic(id, gpui::Role::Paragraph)
            .aria_label(SharedString::from(text.clone()))
            .type_style(&theme.typography.desktop.small)
            .text_color(hsla(colors.text.secondary))
            .child(text)
    };
    let Some(profiles) = &state.profiles else {
        return note("paseo.loading", "Reading Paseo's agents…".to_owned()).into_any_element();
    };
    if profiles.is_empty() {
        return note(
            "paseo.none",
            "No Paseo agents found on this computer.".to_owned(),
        )
        .into_any_element();
    }
    let (mine, others): (Vec<&PaseoProfile>, Vec<&PaseoProfile>) = profiles
        .iter()
        .partition(|profile| tjommie_provider(&profile.provider) == Some(target.provider));
    let families = ["All", "Kuumba", "ShelfTech", "General", "Other"].map(|name| {
        let form = form.clone();
        Pill::new(format!("paseo.family.{}", name.to_lowercase()), name)
            .small()
            .variant(if state.family == name {
                PillVariant::Primary
            } else {
                PillVariant::Grey
            })
            .on_press(move |_, cx| {
                form.update(cx, |form, cx| {
                    form.family = name;
                    cx.notify();
                })
            })
            .into_any_element()
    });
    let shown: Vec<&PaseoProfile> = mine
        .into_iter()
        .filter(|profile| state.family == "All" || family(&profile.name) == state.family)
        .collect();
    let mut groups = div().flex().flex_col().gap(r(theme.space.s4));
    for (key, heading) in FLOWS {
        let in_flow: Vec<&&PaseoProfile> = shown
            .iter()
            .filter(|profile| flow(&role(&profile.name)) == key)
            .collect();
        if in_flow.is_empty() {
            continue;
        }
        // Select all ticks what this group shows; with all ticked it reads Clear and unticks them.
        let group_ids: Vec<String> = in_flow.iter().map(|profile| profile.id.clone()).collect();
        let all_on = group_ids.iter().all(|id| state.chosen.contains(id));
        let select_all = {
            let form = form.clone();
            Pill::new(
                format!("paseo.group.{key}.all"),
                if all_on { "Clear" } else { "Select all" },
            )
            .small()
            .variant(PillVariant::Grey)
            .on_press(move |_, cx| {
                form.update(cx, |form, cx| {
                    form.chosen.retain(|chosen| !group_ids.contains(chosen));
                    if !all_on {
                        form.chosen.extend(group_ids.iter().cloned());
                    }
                    cx.notify();
                })
            })
        };
        let rows = in_flow.into_iter().map(|profile| {
            let (form, id) = (form.clone(), profile.id.clone());
            let on = state.chosen.contains(&profile.id);
            let label = if state.family == "All" {
                format!("{} · {}", role(&profile.name), family(&profile.name))
            } else {
                role(&profile.name)
            };
            Pill::new(format!("paseo.profile.{}", profile.id), label)
                .small()
                .variant(if on {
                    PillVariant::Primary
                } else {
                    PillVariant::Grey
                })
                .on_press(move |_, cx| {
                    form.update(cx, |form, cx| {
                        if let Some(at) = form.chosen.iter().position(|chosen| *chosen == id) {
                            form.chosen.remove(at);
                        } else {
                            form.chosen.push(id.clone());
                        }
                        cx.notify();
                    })
                })
                .into_any_element()
        });
        groups = groups
            .child(
                div()
                    .pt(r(theme.space.s12))
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap(r(theme.space.s8))
                    .child(
                        div()
                            .semantic(format!("paseo.group.{key}"), gpui::Role::Heading)
                            .aria_label(heading)
                            .type_style(&theme.typography.desktop.label)
                            .text_color(hsla(colors.text.tertiary))
                            .child(heading),
                    )
                    .child(select_all),
            )
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .gap(r(theme.space.s6))
                    .children(rows),
            );
    }
    let other_line = (!others.is_empty()).then(|| {
        let count = others.len();
        note(
            "paseo.other",
            format!(
                "{count} agent{} for other providers aren't shown: import them onto an account of their provider.",
                if count == 1 { "" } else { "s" }
            ),
        )
    });
    div()
        .flex()
        .flex_col()
        .gap(r(theme.space.s8))
        .child(
            div()
                .flex()
                .flex_wrap()
                .gap(r(theme.space.s6))
                .children(families),
        )
        .child(if shown.is_empty() {
            note(
                "paseo.empty",
                "None of Paseo's agents here fit this account.".to_owned(),
            )
            .into_any_element()
        } else {
            groups.into_any_element()
        })
        .children(other_line)
        .into_any_element()
}

/// Makes the ticked profiles agents on `target`, then closes; a refusal stays in the dialog.
fn import(
    form: Entity<Importing>,
    target: AccountInfo,
    handle: gpui::AnyWindowHandle,
    cx: &mut App,
) {
    let picked: Vec<PaseoProfile> = {
        let state = form.read(cx);
        state
            .profiles
            .clone()
            .unwrap_or_default()
            .into_iter()
            .filter(|profile| state.chosen.contains(&profile.id))
            .collect()
    };
    form.update(cx, |form, cx| {
        form.busy = true;
        form.problem = None;
        cx.notify();
    });
    with_models(target.provider, cx, move |models, cx| {
        let mut taken = taken_names(cx);
        let inputs = picked
            .iter()
            .enumerate()
            .map(|(place, profile)| {
                let input = copy_input(
                    &role(&profile.name),
                    (
                        COLOURS
                            .get(place % COLOURS.len())
                            .copied()
                            .unwrap_or(BotColor::Blue),
                        BotShape::Circle,
                    ),
                    &profile.notes,
                    (
                        tjommie_provider(&profile.provider).unwrap_or(target.provider),
                        &profile.model,
                    ),
                    &target,
                    &models,
                    &taken,
                );
                // Two picks with one role don't take the same name.
                taken.push(input.name.to_lowercase());
                input
            })
            .collect();
        // What was made before a refusal is unticked, so trying again doesn't make it twice.
        let ids: Vec<String> = picked.iter().map(|each| each.id.clone()).collect();
        create_all(inputs, cx, move |made, failed, cx| match failed {
            None => {
                let _ = handle.update(cx, |_, window, cx| window.close_dialog(cx));
            }
            Some(why) => form.update(cx, |form, cx| {
                form.busy = false;
                form.chosen
                    .retain(|id| !ids.iter().take(made).any(|done| done == id));
                form.problem = Some(why.into());
                cx.notify();
            }),
        });
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_read_as_family_role_and_flow() {
        assert_eq!(family("Kuumba - Small Worker — Gemini"), "Kuumba");
        assert_eq!(role("Kuumba - Small Worker — Gemini"), "Small Worker");
        assert_eq!(role("Kuumba Lead"), "Kuumba Lead");
        assert_eq!(flow("Kuumba Lead"), "leads");
        assert_eq!(flow("Completion Reviewer"), "review");
        assert_eq!(flow("Security Triage"), "security");
        assert_eq!(flow("Mobile UI Engineer"), "specialists");
        assert_eq!(tjommie_provider("claude-shelftech"), Some(Provider::Claude));
        assert_eq!(tjommie_provider("gemini"), None);
    }
}
