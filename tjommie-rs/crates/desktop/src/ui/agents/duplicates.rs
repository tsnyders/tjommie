//! Remove duplicates, on the Agents tab (many-agents plan, task 6): agents with the same account, provider, model and
//! instructions; the oldest of each set stays and the rest are listed ticked to remove.

use std::collections::BTreeMap;

use protocol::model::Bot;

/// Sets of two or more agents on the same account (their own, else their provider's default), provider and model with
/// the same instructions, each oldest first: the first stays. Agents with no instructions are never duplicates.
pub fn duplicates(bots: &[Bot]) -> Vec<Vec<&Bot>> {
    let mut sets: BTreeMap<(Option<String>, u8, String, String), Vec<&Bot>> = BTreeMap::new();
    for bot in bots {
        let instructions = bot.instructions.trim();
        if instructions.is_empty() {
            continue;
        }
        let account = bot
            .effective_account_id
            .clone()
            .flatten()
            .or_else(|| bot.account_id.clone().flatten());
        sets.entry((
            account,
            bot.provider as u8,
            bot.model.clone(),
            instructions.to_owned(),
        ))
        .or_default()
        .push(bot);
    }
    let mut found: Vec<Vec<&Bot>> = sets
        .into_values()
        .filter(|set| set.len() > 1)
        .map(|mut set| {
            set.sort_by(|a, b| {
                a.created_at
                    .cmp(&b.created_at)
                    .then_with(|| a.id.cmp(&b.id))
            });
            set
        })
        .collect();
    found.sort_by_key(|set| {
        set.first()
            .map(|kept| (kept.created_at.clone(), kept.id.clone()))
    });
    found
}

// ---- the dialog ----

use gpui::{
    App, AppContext as _, Entity, IntoElement as _, ParentElement as _, SharedString,
    StatefulInteractiveElement as _, Styled as _, Window, div,
};
use gpui_kit::component::WindowExt as _;
use protocol::wire::{Id, method};

use crate::guard::guarded_async;
use crate::model::labels::error_text;
use crate::semantic::SemanticExt as _;
use crate::ui::fields::problem;
use crate::ui::primitives::button::{Pill, PillVariant};
use crate::ui::primitives::dialog::{self, title};
use crate::ui::store;
use crate::ui::style::{TypeExt as _, hsla, palette, r, theme};

struct Removing {
    /// The agents ticked to remove.
    chosen: Vec<String>,
    busy: bool,
    problem: Option<SharedString>,
}

/// Opens Remove duplicates with every agent but the oldest of each set ticked.
pub fn open(window: &mut Window, cx: &mut App) {
    let bots = store::state(cx).bots.clone();
    let chosen = duplicates(&bots)
        .iter()
        .flat_map(|set| set.iter().skip(1).map(|bot| bot.id.clone()))
        .collect();
    let form = cx.new(|_| Removing {
        chosen,
        busy: false,
        problem: None,
    });
    let handle = window.window_handle();
    dialog::open_dialog(window, cx, move |surface, window, cx| {
        let theme = theme(cx);
        let colors = palette(cx);
        let bots = store::state(cx).bots.clone();
        let sets = duplicates(&bots);
        let state = form.read(cx);
        let (count, busy, failed) = (state.chosen.len(), state.busy, state.problem.clone());
        let note = |id: String, text: String| {
            div()
                .semantic(id, gpui::Role::Paragraph)
                .aria_label(SharedString::from(text.clone()))
                .type_style(&theme.typography.desktop.small)
                .text_color(hsla(colors.text.secondary))
                .child(text)
        };
        let body = if sets.is_empty() {
            note("duplicates.none".into(), "No duplicate agents.".into()).into_any_element()
        } else {
            let groups = sets.iter().filter_map(|set| {
                let (kept, rest) = set.split_first()?;
                let heading = format!("Keeping {}", kept.name);
                let toggles = rest.iter().map(|bot| {
                    let (form, id) = (form.clone(), bot.id.clone());
                    let on = state.chosen.contains(&bot.id);
                    Pill::new(format!("duplicates.bot.{}", bot.id), bot.name.clone())
                        .small()
                        .icon(if on { "check" } else { "plus" })
                        .variant(if on {
                            PillVariant::Danger
                        } else {
                            PillVariant::Grey
                        })
                        .on_press(move |_, cx| {
                            form.update(cx, |form, cx| {
                                if let Some(at) = form.chosen.iter().position(|each| *each == id) {
                                    form.chosen.remove(at);
                                } else {
                                    form.chosen.push(id.clone());
                                }
                                cx.notify();
                            })
                        })
                        .into_any_element()
                });
                Some(
                    div()
                        .flex()
                        .flex_col()
                        .gap(r(theme.space.s6))
                        .child(
                            div()
                                .semantic(
                                    format!("duplicates.group.{}", kept.id),
                                    gpui::Role::Heading,
                                )
                                .aria_label(SharedString::from(heading.clone()))
                                .pt(r(theme.space.s8))
                                .type_style(&theme.typography.desktop.label)
                                .text_color(hsla(colors.text.tertiary))
                                .child(heading),
                        )
                        .child(
                            div()
                                .flex()
                                .flex_wrap()
                                .gap(r(theme.space.s6))
                                .children(toggles),
                        ),
                )
            });
            div()
                .flex()
                .flex_col()
                .gap(r(theme.space.s8))
                .child(note(
                    "duplicates.intro".into(),
                    "These agents have the same account, model and instructions. The oldest of each stays; \
                     the ticked ones are removed."
                        .into(),
                ))
                .children(groups)
                .child(note("duplicates.note".into(), "Their chats are deleted with them.".into()))
                .into_any_element()
        };
        let go = {
            let form = form.clone();
            Pill::new(
                "duplicates.go",
                if count == 1 {
                    "Remove 1 agent".to_owned()
                } else {
                    format!("Remove {count} agents")
                },
            )
            .variant(PillVariant::Danger)
            .disabled(busy || count == 0)
            .on_press(move |_, cx| remove(form.clone(), handle, cx))
        };
        surface
            .w(window.rem_size() * 30.)
            .title(title("Remove duplicate agents", cx))
            .on_ok(|_, _, _| false)
            .child(body)
            .problem(failed.map(|why| problem("duplicates.problem", why, cx)))
            .footer(
                div()
                    .flex()
                    .justify_end()
                    .gap(r(theme.space.s8))
                    .child(
                        Pill::new("dialog.cancel", "Cancel")
                            .on_press(|window, cx| window.close_dialog(cx)),
                    )
                    .children((!sets.is_empty()).then_some(go)),
            )
    });
}

/// Deletes the ticked agents one by one; a refusal stops and stays in the dialog.
fn remove(form: Entity<Removing>, handle: gpui::AnyWindowHandle, cx: &mut App) {
    let chosen = form.read(cx).chosen.clone();
    form.update(cx, |form, cx| {
        form.busy = true;
        form.problem = None;
        cx.notify();
    });
    cx.spawn(async move |cx| {
        guarded_async("remove duplicate agents", async move {
            for id in chosen {
                let call =
                    cx.update(|cx| store::request::<method::BotsDelete>(cx, Id { id: id.clone() }));
                if let Err(error) = call.await {
                    cx.update(|cx| {
                        form.update(cx, |form, cx| {
                            form.busy = false;
                            form.problem = Some(error_text(&error).into());
                            cx.notify();
                        })
                    });
                    return;
                }
                cx.update(|cx| {
                    form.update(cx, |form, cx| {
                        form.chosen.retain(|each| *each != id);
                        cx.notify();
                    })
                });
            }
            cx.update(|cx| {
                let _ = handle.update(cx, |_, window, cx| window.close_dialog(cx));
            });
        })
        .await;
    })
    .detach();
}

#[cfg(test)]
mod tests {
    use protocol::model::{Bot, BotState};

    use super::*;
    use crate::ui::testing::bot;

    fn agent(id: &str, account: &str, model: &str, instructions: &str, made: &str) -> Bot {
        let mut each = bot(id, id, BotState::Idle);
        each.account_id = Some(Some(account.into()));
        each.model = model.into();
        each.instructions = instructions.into();
        each.created_at = made.into();
        each
    }

    fn ids(groups: &[Vec<&Bot>]) -> Vec<Vec<String>> {
        groups
            .iter()
            .map(|group| group.iter().map(|bot| bot.id.clone()).collect())
            .collect()
    }

    #[test]
    fn same_account_model_and_rules_are_duplicates() {
        let bots = [
            agent("b2", "a1", "sonnet", "Review.", "2026-12-02"),
            agent("b1", "a1", "sonnet", " Review. ", "2026-12-01"),
        ];
        assert_eq!(ids(&duplicates(&bots)), [["b1", "b2"]]);
    }

    #[test]
    fn another_account_or_model_is_not() {
        let bots = [
            agent("b1", "a1", "sonnet", "Review.", "2026-12-01"),
            agent("b2", "a2", "sonnet", "Review.", "2026-12-02"),
            agent("b3", "a1", "opus", "Review.", "2026-12-03"),
        ];
        assert!(duplicates(&bots).is_empty());
    }

    #[test]
    fn empty_instructions_are_never_duplicates() {
        let bots = [
            agent("b1", "a1", "sonnet", "  ", "2026-12-01"),
            agent("b2", "a1", "sonnet", "", "2026-12-02"),
        ];
        assert!(duplicates(&bots).is_empty());
    }

    #[test]
    fn the_oldest_is_kept() {
        let bots = [
            agent("b3", "a1", "sonnet", "Review.", "2026-12-03"),
            agent("b1", "a1", "sonnet", "Review.", "2026-12-01"),
            agent("b2", "a1", "sonnet", "Review.", "2026-12-02"),
        ];
        assert_eq!(ids(&duplicates(&bots)), [["b1", "b2", "b3"]]);
    }
}
