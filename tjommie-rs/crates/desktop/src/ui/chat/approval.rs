//! The approval card (Phase 3 plan T4.2; chat-cards.html `.approval`, `.answered`; `approval-card.tsx`). The one
//! raised card in a thread: what the agent wants, the exact command, its autonomy, and the answers. Approve is the
//! near-black pill and Deny an underlined text action, so the safe answer is never the loud one by accident. When the
//! request names a rule, Always allow saves it for this agent; a routine proposal is added or dismissed. The answers
//! lock after one press.
//!
//! The Approve motion (aegis/README.md, signature moment 2): the card stamps down on the playful spring while its edge
//! flashes ochre and settles to ink; after a 260 ms beat it closes into its one-line record, whose check draws on.
//! Deny lets go quietly, with no stamp. A key (Ctrl+Enter in the card, or Enter on Approve) snaps: the record shows at
//! once, as under reduced motion. An answer the daemon refuses undoes the motion from wherever it is.
//!
//! The keyboard is never dropped (M4 review A4): the answers stay in place while one is sent, and when the record takes
//! the card's place, the keyboard that answered goes on to the composer's field, or stays on the record in a room.

use std::collections::HashMap;

use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, App, AppContext as _, Entity, FocusHandle, Global, Hsla, InteractiveElement as _,
    IntoElement, ParentElement as _, Role, SharedString, StatefulInteractiveElement as _,
    Styled as _, Window, div, px, svg,
};
use protocol::model::{
    ApprovalData, ApprovalDecision, ApprovalStatus, Autonomy, Bot, Message, MessageData,
    MessageKind, message_data,
};
use protocol::wire::{ApprovalsRespond, method};

use super::rows::tool_icon;
use crate::guard::{guarded, guarded_async};
use crate::keymap::{self, Approve, Deny};
use crate::model::approval::{approval_detail, approval_rule};
use crate::model::labels::error_text;
use crate::motion::check::{DrawOn, check};
use crate::motion::keyboard::Trigger;
use crate::motion::spring::Spring;
use crate::motion::{clock, reduced};
use crate::semantic::SemanticExt as _;
use crate::theme;
use crate::ui::fields::Link;
use crate::ui::primitives::button::{Pill, PillVariant};
use crate::ui::primitives::focus_by_id;
use crate::ui::shell::route::{self, Route};
use crate::ui::store;
use crate::ui::style::{TypeExt as _, focus_ring, focus_visible, hsla, palette, r, shadows, theme};

/// The beat between the stamp and the close.
const BEAT: f32 = 0.26;
/// The stamp's kick, in px per second: on the playful spring (380, 0.7) the card dips about 3 px.
const STAMP_KICK: f32 = 128.;

/// Answers given in this window, so an answered card can say "Always allowed".
#[derive(Default)]
struct Decided(HashMap<String, ApprovalDecision>);

impl Global for Decided {}

/// The card last answered from inside it (its answers have the focus, or it has): its record keeps the card's focus,
/// and the first time the record shows, the keyboard goes on from it.
#[derive(Default)]
struct HandOff {
    /// The card's message.
    id: String,
    /// The record hasn't shown yet.
    due: bool,
}

impl Global for HandOff {}

/// Each card's answer state by its message's id, as the card last drew it. An answer from outside the card (the Agent
/// menu) goes through it, so the card still locks its buttons and shows its motion.
#[derive(Default)]
struct CardAnswers(HashMap<String, Entity<Answer>>);

impl Global for CardAnswers {}

/// The Approve motion, as plain state: the time comes in, so it is tested without a window.
pub struct Approving {
    started: f32,
    stamp: Spring,
    snapped: bool,
    undone: bool,
    check: DrawOn,
    /// The record's arrival where the card was, in percent on the calm spring (the spring rests within a quarter of a
    /// unit, so a 0-1 range would stop short).
    arrival: Spring,
}

impl Approving {
    /// The motion from `now`. `snapped`: a key or reduced motion, so it is already closed.
    pub fn start(now: f32, snapped: bool, motion: &theme::Motion) -> Self {
        let mut stamp = Spring::new(0., &motion.spring.playful);
        let mut check = DrawOn::new(&motion.spring.calm);
        let arrival = Spring::new(if snapped { 100. } else { 0. }, &motion.spring.calm);
        if snapped {
            check.draw(true);
        } else {
            stamp.velocity = STAMP_KICK;
        }
        Approving {
            started: now,
            stamp,
            snapped,
            undone: false,
            check,
            arrival,
        }
    }

    /// Advances by `dt` seconds at `now`. Returns whether anything still moves.
    pub fn step(&mut self, now: f32, dt: f32) -> bool {
        let stamping = self.stamp.step(dt);
        if self.closed(now) {
            self.check.draw(false);
            self.arrival.set_target(100.);
        }
        let drawing = self.check.step(dt);
        let arriving = self.arrival.step(dt);
        stamping
            || drawing
            || arriving
            || (!self.undone && !self.snapped && now - self.started < BEAT)
    }

    /// How far down the card is, in px.
    pub fn offset(&self) -> f32 {
        self.stamp.value
    }

    /// The ochre edge's strength: 1 at the press, settled to ink by the end of the beat, an undo included.
    pub fn flash(&self, now: f32) -> f32 {
        if self.snapped {
            return 0.;
        }
        (1. - (now - self.started) / BEAT).clamp(0., 1.)
    }

    /// Whether the card has closed into its record.
    pub fn closed(&self, now: f32) -> bool {
        !self.undone && (self.snapped || now - self.started >= BEAT)
    }

    /// The check's drawn fraction.
    pub fn check_progress(&self) -> f32 {
        self.check.progress()
    }

    /// How far the record has arrived, 0 to 1: its opacity where the card was.
    pub fn arrival(&self) -> f32 {
        (self.arrival.value / 100.).clamp(0., 1.)
    }

    /// The daemon refused the answer: the card comes back from wherever it is (the stamp keeps its velocity).
    pub fn undo(&mut self) {
        self.undone = true;
    }
}

/// What a card's answer is doing: locked while it is sent, what went wrong with it, and its motion.
#[derive(Default)]
struct Answer {
    busy: bool,
    problem: Option<SharedString>,
    decision: Option<ApprovalDecision>,
    approving: Option<Approving>,
}

/// The fields both kinds of card share.
struct Card<'a> {
    approval_id: &'a str,
    tool: &'a str,
    detail: &'a str,
    status: ApprovalStatus,
    rule: Option<&'a str>,
    routine: bool,
}

impl<'a> Card<'a> {
    fn of(data: &'a ApprovalData) -> Card<'a> {
        match data {
            ApprovalData::Tool(tool) => Card {
                approval_id: &tool.approval_id,
                tool: &tool.tool,
                detail: &tool.detail,
                status: tool.status,
                // A tool request can come without one (Codex asks to change files before it says which): then the
                // card offers only Approve and Deny.
                rule: tool.rule.as_deref().filter(|rule| !rule.is_empty()),
                routine: false,
            },
            ApprovalData::Routine(routine) => Card {
                approval_id: &routine.approval_id,
                tool: &routine.tool,
                detail: &routine.detail,
                status: routine.status,
                rule: None,
                routine: true,
            },
        }
    }
}

/// The autonomy chip's word.
pub fn autonomy_word(autonomy: Autonomy) -> &'static str {
    match autonomy {
        Autonomy::Ask => "Ask",
        Autonomy::Folder => "Folder",
        Autonomy::Full => "Full",
    }
}

/// The answered card's record: what happened, then what it was about.
pub fn record(summary: &str, data: &ApprovalData, decision: Option<ApprovalDecision>) -> String {
    let card = Card::of(data);
    record_of(
        summary,
        card.routine,
        card.status == ApprovalStatus::Allowed,
        decision,
    )
}

fn record_of(
    summary: &str,
    routine: bool,
    allowed: bool,
    decision: Option<ApprovalDecision>,
) -> String {
    let label = match (routine, allowed, decision) {
        (true, true, _) => "Routine added",
        (true, false, _) => "Dismissed",
        (false, false, _) => "Denied",
        (false, true, Some(ApprovalDecision::Always)) => "Always allowed",
        (false, true, _) => "Approved",
    };
    // A routine card's summary is the daemon's proposal ("Add a routine: Morning digest, ..."); once answered, the
    // label says what happened to it.
    let subject = if routine {
        summary.strip_prefix("Add a routine: ").unwrap_or(summary)
    } else {
        summary
    };
    format!("{label}: {subject}")
}

/// An approval message: the card while it waits, its record once answered.
pub fn card(
    message: &Message,
    data: &ApprovalData,
    bot: Option<&Bot>,
    window: &mut Window,
    cx: &mut App,
) -> AnyElement {
    let fields = Card::of(data);
    if fields.status != ApprovalStatus::Pending {
        cx.default_global::<CardAnswers>().0.remove(&message.id);
        let decision = cx
            .try_global::<Decided>()
            .and_then(|decided| decided.0.get(fields.approval_id).copied());
        let text = record(&message.body, data, decision);
        // The daemon's record takes over the focus of a card answered from inside it.
        let focus = handed_off(&message.id, cx).then(|| card_focus(&message.id, window, cx));
        if let Some(focus) = &focus {
            pass_on(focus, bot, window, cx);
        }
        return answered(
            &message.id,
            &text,
            fields.status == ApprovalStatus::Allowed,
            None,
            focus.as_ref(),
            cx,
        );
    }
    pending(message, &fields, bot, window, cx)
}

/// The answer state of `id`'s card: the one the card draws and the Agent menu's answer goes through, made on first need.
fn card_answer(id: &str, cx: &mut App) -> Entity<Answer> {
    let known = cx.default_global::<CardAnswers>().0.get(id).cloned();
    known.unwrap_or_else(|| {
        let answer = cx.new(|_| Answer::default());
        cx.default_global::<CardAnswers>()
            .0
            .insert(id.to_owned(), answer.clone());
        answer
    })
}

/// The card's focus, kept under its message while the card shows, and while its record keeps it.
fn card_focus(id: &str, window: &mut Window, cx: &mut App) -> FocusHandle {
    window
        .use_keyed_state(
            SharedString::from(format!("approval.{id}.focus")),
            cx,
            |_, cx| cx.focus_handle(),
        )
        .read(cx)
        .clone()
}

/// Whether `id`'s card is the one last answered from inside it: its record keeps the card's focus.
fn handed_off(id: &str, cx: &App) -> bool {
    cx.try_global::<HandOff>()
        .is_some_and(|hand_off| hand_off.id == id)
}

/// The first time the record of a card answered from inside it shows, the keyboard (if it is still in the card) goes on
/// to the composer's field, the next thing to do; where there is none (a room) the record keeps it. It moves after this
/// frame, once the card's controls are gone.
fn pass_on(focus: &FocusHandle, bot: Option<&Bot>, window: &mut Window, cx: &mut App) {
    let due = std::mem::take(&mut cx.default_global::<HandOff>().due);
    if !due || !focus.contains_focused(window, cx) {
        return;
    }
    let field = bot.map(|bot| format!("composer.{}.field", bot.id));
    let record = focus.clone();
    window.defer(cx, move |window, cx| {
        guarded("pass the keyboard on from an answered card", || {
            if !field.is_some_and(|field| focus_by_id(&field, window, cx)) {
                window.focus(&record, cx);
            }
        });
    });
}

/// The one-line record. `check` is the drawn fraction of an approval's check while it draws on; `focus`, the card's
/// focus when the record keeps it.
fn answered(
    id: &str,
    text: &str,
    allowed: bool,
    check_progress: Option<f32>,
    focus: Option<&FocusHandle>,
    cx: &App,
) -> AnyElement {
    let theme = theme(cx);
    let colors = palette(cx);
    let text = SharedString::from(text.to_owned());
    let mark = match (allowed, check_progress) {
        (true, Some(progress)) => {
            check(progress, 14., hsla(colors.text.primary)).into_any_element()
        }
        _ => svg()
            .path(format!(
                "icons/i/200/{}.svg",
                if allowed { "check" } else { "x" }
            ))
            .size(r(14.))
            .flex_none()
            .text_color(hsla(colors.text.primary))
            .into_any_element(),
    };
    div()
        .semantic(format!("approval.{id}"), Role::Status)
        .aria_label(text.clone())
        .when_some(focus, |record, focus| record.track_focus(focus))
        .max_w_full()
        .flex()
        .items_center()
        .gap(r(theme.space.s8))
        .px(r(theme.space.s12))
        .py(r(theme.space.s6))
        .rounded_full()
        .border_1()
        .border_color(hsla(colors.line.base))
        .type_style(&theme.typography.desktop.small)
        .text_color(hsla(colors.text.secondary))
        .child(mark)
        .child(div().min_w_0().truncate().child(text))
        .into_any_element()
}

/// The ochre edge, `strength` of the way from ink.
fn edge(strength: f32, cx: &App) -> Hsla {
    let colors = palette(cx);
    let (ochre, ink) = (hsla(colors.accent.base), hsla(colors.ink.base));
    let mix = |a: f32, b: f32| a * strength + b * (1. - strength);
    Hsla {
        h: if strength > 0.5 { ochre.h } else { ink.h },
        s: mix(ochre.s, ink.s),
        l: mix(ochre.l, ink.l),
        a: strength,
    }
}

fn pending(
    message: &Message,
    card: &Card,
    bot: Option<&Bot>,
    window: &mut Window,
    cx: &mut App,
) -> AnyElement {
    let id = message.id.clone();
    let answer = card_answer(&id, cx);
    let focus = card_focus(&id, window, cx);

    // The motion's frame.
    let now = clock::now(cx);
    let dt = clock::dt(cx);
    let moving = answer.update(cx, |answer, _| {
        answer
            .approving
            .as_mut()
            .is_some_and(|approving| approving.step(now, dt))
    });
    if moving {
        clock::keep_moving(window, cx);
    }
    let (busy, problem, decision, offset, flash, closed, progress, arrival) = {
        let answer = answer.read(cx);
        let approving = answer.approving.as_ref();
        (
            answer.busy,
            answer.problem.clone(),
            answer.decision,
            approving.map_or(0., Approving::offset),
            approving.map_or(0., |approving| approving.flash(now)),
            approving.is_some_and(|approving| approving.closed(now)),
            approving.map(Approving::check_progress),
            approving.map_or(1., Approving::arrival),
        )
    };
    // Closed before the daemon has recorded the answer: the record says what was answered, arriving on the calm spring.
    if closed && let Some(decision) = decision {
        let allowed = decision != ApprovalDecision::Deny;
        let text = record_of(&message.body, card.routine, allowed, Some(decision));
        let keeps = handed_off(&id, cx);
        if keeps {
            pass_on(&focus, bot, window, cx);
        }
        let record = answered(&id, &text, allowed, progress, keeps.then_some(&focus), cx);
        return div().opacity(arrival).child(record).into_any_element();
    }

    let theme = theme(cx);
    let colors = palette(cx);
    let detail = if card.routine {
        format!("It will: {}", card.detail)
    } else {
        approval_detail(card.detail)
    };
    let answer_with = |decision: ApprovalDecision| {
        let answer = answer.clone();
        let approval_id = card.approval_id.to_owned();
        let id = id.clone();
        move |window: &mut Window, cx: &mut App| {
            if !answer.read(cx).busy {
                // Pressed or keyed inside the card: its record passes the keyboard on.
                cx.set_global(HandOff {
                    id: id.clone(),
                    due: true,
                });
                respond(&answer, &approval_id, decision, Trigger::of(window), cx);
            }
        }
    };
    let (yes, no) = if card.routine {
        ("Add routine", "Dismiss")
    } else {
        ("Approve", "Deny")
    };
    let rule_line = match (card.routine, card.rule, bot) {
        (false, Some(rule), Some(bot)) => Some(format!(
            "Always allow saves: {}, for {} only",
            approval_rule(rule),
            bot.name
        )),
        (false, None, _) => Some("Always allow isn't available for this request yet.".to_owned()),
        _ => None,
    };
    let title = SharedString::from(message.body.clone());
    let ring = focus_visible(&focus, window);
    let on_key = answer_with(ApprovalDecision::Once);
    let on_deny_key = answer_with(ApprovalDecision::Deny);
    div()
        .semantic(format!("approval.{id}"), Role::Group)
        .aria_label("Needs you")
        .key_context(keymap::APPROVAL)
        .track_focus(&focus)
        .on_action(move |_: &Approve, window, cx| {
            guarded("approve by key", || on_key(window, cx));
        })
        .on_action(move |_: &Deny, window, cx| {
            guarded("deny by key", || on_deny_key(window, cx));
        })
        .relative()
        .top(px(offset))
        .w_full()
        .max_w(r(600.))
        .flex()
        .flex_col()
        .gap(r(theme.space.s10))
        .px(r(theme.space.s16))
        .py(r(theme.space.s14))
        .bg(hsla(colors.surface.raised))
        .rounded(r(theme.radius.slot))
        .border_t_1()
        .border_color(hsla(colors.overlay.highlight))
        .shadow(shadows(&theme.shadow.light.raised))
        .when(flash > 0., |card| {
            card.border_1().border_color(edge(flash, cx))
        })
        .when(ring, |card| card.child(focus_ring(theme.radius.slot, cx)))
        .child(
            div()
                .flex()
                .items_center()
                .gap(r(theme.space.s12))
                .child(
                    div()
                        .semantic(format!("approval.{id}.title"), Role::Heading)
                        .aria_label(title.clone())
                        .flex_1()
                        .min_w_0()
                        .type_style(&theme.typography.desktop.body_strong)
                        .text_color(hsla(colors.text.primary))
                        .child(title),
                )
                .when_some(bot, |row, bot| {
                    row.child(
                        div()
                            .flex_none()
                            .type_style(&theme.typography.desktop.meta)
                            .text_color(hsla(colors.text.tertiary))
                            .child(format!("Autonomy: {}", autonomy_word(bot.autonomy))),
                    )
                })
                .child(needs_you(cx)),
        )
        .child(
            div()
                .flex()
                .items_center()
                .gap(r(theme.space.s16))
                .child(
                    div()
                        .semantic(format!("approval.{id}.detail"), Role::Label)
                        .aria_label(SharedString::from(detail.clone()))
                        .flex_1()
                        .min_w_0()
                        .flex()
                        .items_center()
                        .gap(r(theme.space.s10))
                        .px(r(theme.space.s12))
                        .py(r(theme.space.s10))
                        .bg(hsla(colors.surface.panel))
                        .rounded(r(theme.radius.field))
                        .type_style(&theme.typography.desktop.code)
                        .text_color(hsla(colors.text.primary))
                        .child(
                            svg()
                                .path(format!(
                                    "icons/i/175/{}.svg",
                                    if card.routine {
                                        "calendar-clock"
                                    } else {
                                        tool_icon(card.tool)
                                    }
                                ))
                                .size(r(15.))
                                .flex_none()
                                .text_color(hsla(colors.icon.muted)),
                        )
                        .child(div().min_w_0().truncate().child(SharedString::from(detail))),
                )
                // While an answer goes, the answers stay where they are (Approve dimmed), so the one with the keyboard
                // keeps it; a press does nothing until the daemon has the answer or refuses it.
                .child(
                    Link::new(format!("approval.{id}.deny"), no)
                        .disabled(busy)
                        .on_press(answer_with(ApprovalDecision::Deny)),
                )
                .when(card.rule.is_some(), |row| {
                    row.child(
                        Link::new(format!("approval.{id}.always"), "Always allow")
                            .disabled(busy)
                            .on_press(answer_with(ApprovalDecision::Always)),
                    )
                })
                .child(
                    Pill::new(format!("approval.{id}.approve"), yes)
                        .variant(PillVariant::Primary)
                        .disabled(busy)
                        .on_press(answer_with(ApprovalDecision::Once)),
                ),
        )
        .when_some(rule_line, |card, line| {
            card.child(
                div()
                    .type_style(&theme.typography.desktop.small)
                    .text_color(hsla(colors.text.tertiary))
                    .child(line),
            )
        })
        .when_some(problem, |card, problem| {
            card.child(
                div()
                    .semantic(format!("approval.{id}.problem"), Role::Alert)
                    .aria_label(problem.clone())
                    .type_style(&theme.typography.desktop.small)
                    .text_color(hsla(theme.color.bot.red))
                    .child(problem),
            )
        })
        .into_any_element()
}

/// The ochre "Needs you" pill: something is waiting for you.
pub(super) fn needs_you(cx: &App) -> AnyElement {
    let theme = theme(cx);
    let colors = palette(cx);
    div()
        .flex_none()
        .h(r(24.))
        .px(r(theme.space.s10))
        .flex()
        .items_center()
        .gap(r(theme.space.s6))
        .rounded_full()
        .bg(hsla(colors.accent.tint))
        .type_style(&theme.typography.desktop.label)
        .text_color(hsla(colors.accent.text))
        .child(
            div()
                .size(r(7.))
                .rounded_full()
                .bg(hsla(colors.accent.marker)),
        )
        .child("Needs you")
        .into_any_element()
}

/// The oldest approval still waiting among `messages`: its message's id and its approval's id.
fn oldest_waiting(messages: &[Message]) -> Option<(String, String)> {
    messages.iter().find_map(|message| {
        if message.kind != MessageKind::Approval {
            return None;
        }
        let Ok(MessageData::Approval(data)) = message_data(message) else {
            return None;
        };
        let card = Card::of(&data);
        (card.status == ApprovalStatus::Pending)
            .then(|| (message.id.clone(), card.approval_id.to_owned()))
    })
}

/// Answers the oldest approval still waiting in the chat or room on screen, as the Agent menu's Approve and Deny do
/// when the keyboard isn't on a card. Returns `false`, and does nothing, when no approval waits there.
pub fn answer_open_chat(decision: ApprovalDecision, window: &mut Window, cx: &mut App) -> bool {
    let (Route::Chat(conversation) | Route::Room(conversation)) = route::current(cx) else {
        return false;
    };
    let waiting = store::state(cx)
        .conversations
        .get(&conversation)
        .and_then(|conversation| oldest_waiting(&conversation.messages));
    let Some((message_id, approval_id)) = waiting else {
        return false;
    };
    let answer = card_answer(&message_id, cx);
    // One answer at a time: a second press while it goes is the first one's.
    if !answer.read(cx).busy {
        respond(&answer, &approval_id, decision, Trigger::of(window), cx);
    }
    true
}

/// Sends the answer and starts its motion: Approve stamps (or snaps after a key); Deny lets go without one. The buttons
/// lock until the daemon has it; a refusal undoes the motion, unlocks them and says why.
fn respond(
    answer: &Entity<Answer>,
    approval_id: &str,
    decision: ApprovalDecision,
    trigger: Trigger,
    cx: &mut App,
) {
    let snapped = trigger.snaps(cx) || reduced::is_on(cx) || decision == ApprovalDecision::Deny;
    let now = clock::now(cx);
    let motion = theme(cx).motion.clone();
    answer.update(cx, |answer, cx| {
        answer.busy = true;
        answer.problem = None;
        answer.decision = Some(decision);
        answer.approving = Some(Approving::start(now, snapped, &motion));
        cx.notify();
    });
    cx.default_global::<Decided>()
        .0
        .insert(approval_id.to_owned(), decision);
    let call = store::request::<method::ApprovalsRespond>(
        cx,
        ApprovalsRespond {
            approval_id: approval_id.to_owned(),
            decision,
        },
    );
    let answer = answer.clone();
    let approval_id = approval_id.to_owned();
    cx.spawn(async move |cx| {
        guarded_async("answer an approval", async move {
            if let Err(error) = call.await {
                cx.update(|cx| {
                    cx.default_global::<Decided>().0.remove(&approval_id);
                    answer.update(cx, |answer, cx| {
                        answer.busy = false;
                        answer.problem = Some(error_text(&error).into());
                        if let Some(approving) = &mut answer.approving {
                            approving.undo();
                        }
                        cx.notify();
                    });
                });
            }
        })
        .await;
    })
    .detach();
}

#[cfg(test)]
mod tests {
    use super::*;
    use protocol::model::{RoutineApprovalData, RoutineKind, ToolApprovalData};

    fn tool(status: ApprovalStatus) -> ApprovalData {
        ApprovalData::Tool(ToolApprovalData {
            approval_id: "a1".into(),
            tool: "Bash".into(),
            detail: "{\"command\":\"git push\"}".into(),
            status,
            kind: None,
            rule: Some("Bash(git push:*)".into()),
        })
    }

    fn routine(status: ApprovalStatus) -> ApprovalData {
        ApprovalData::Routine(RoutineApprovalData {
            approval_id: "a2".into(),
            tool: "add_routine".into(),
            detail: "Every weekday at 9:00".into(),
            status,
            kind: RoutineKind::Routine,
        })
    }

    fn motion() -> theme::Motion {
        theme::Theme::aegis().unwrap().motion
    }

    #[test]
    fn an_answered_card_says_what_happened() {
        let summary = "Forge wants to run a command";
        assert_eq!(
            record(
                summary,
                &tool(ApprovalStatus::Allowed),
                Some(ApprovalDecision::Always)
            ),
            "Always allowed: Forge wants to run a command"
        );
        assert_eq!(
            record(
                summary,
                &tool(ApprovalStatus::Allowed),
                Some(ApprovalDecision::Once)
            ),
            "Approved: Forge wants to run a command"
        );
        // Answered elsewhere: this window doesn't know how.
        assert_eq!(
            record(summary, &tool(ApprovalStatus::Allowed), None),
            "Approved: Forge wants to run a command"
        );
        assert_eq!(
            record(
                summary,
                &tool(ApprovalStatus::Denied),
                Some(ApprovalDecision::Deny)
            ),
            "Denied: Forge wants to run a command"
        );
        let proposal = "Add a routine: Morning digest, every weekday";
        assert_eq!(
            record(proposal, &routine(ApprovalStatus::Allowed), None),
            "Routine added: Morning digest, every weekday"
        );
        assert_eq!(
            record(proposal, &routine(ApprovalStatus::Denied), None),
            "Dismissed: Morning digest, every weekday"
        );
    }

    #[test]
    fn the_stamp_dips_about_three_px_flashes_and_closes_after_the_beat() {
        let motion = motion();
        let mut approving = Approving::start(0., false, &motion);
        let (mut deepest, mut now) = (0f32, 0f32);
        while now < 1. {
            now += 1. / 60.;
            approving.step(now, 1. / 60.);
            deepest = deepest.max(approving.offset());
            assert_eq!(
                approving.closed(now),
                now >= BEAT,
                "closed only after the beat, at {now}"
            );
        }
        assert!((2.5..=3.5).contains(&deepest), "dipped {deepest} px");
        assert!(approving.offset().abs() < 0.3, "and settled");
        assert_eq!(
            approving.flash(BEAT),
            0.,
            "the edge is ink by the end of the beat"
        );
        assert!(
            (approving.check_progress() - 1.).abs() < 0.01,
            "the check drew on"
        );
        assert!(
            (approving.arrival() - 1.).abs() < 0.01,
            "and the record has arrived"
        );
    }

    #[test]
    fn the_record_arrives_on_the_calm_spring_after_the_beat() {
        let motion = motion();
        let mut approving = Approving::start(0., false, &motion);
        let frame = 1. / 60.;
        let mut now = 0.;
        let mut seen = Vec::new();
        while now < BEAT + 0.2 {
            now += frame;
            approving.step(now, frame);
            seen.push((now, approving.arrival()));
        }
        assert!(
            seen.iter()
                .filter(|(at, _)| *at < BEAT)
                .all(|(_, arrival)| *arrival == 0.),
            "nothing arrives before the beat"
        );
        let after: Vec<f32> = seen
            .iter()
            .filter(|(at, _)| *at >= BEAT)
            .map(|(_, a)| *a)
            .collect();
        assert!(
            after.windows(2).all(|pair| pair[1] >= pair[0]),
            "it only rises"
        );
        assert!(
            after.last().is_some_and(|last| (0.2..1.).contains(last)),
            "still arriving 200 ms on: {after:?}"
        );
    }

    #[test]
    fn interrupt_undo_halfway() {
        let motion = motion();
        let mut approving = Approving::start(0., false, &motion);
        let frame = 1. / 60.;
        let (mut now, mut before, mut largest) = (0f32, 0f32, 0f32);
        while now < BEAT / 2. {
            now += frame;
            approving.step(now, frame);
            largest = largest.max((approving.offset() - before).abs());
            before = approving.offset();
        }
        let flash = approving.flash(now);
        // Halfway through the beat the daemon refuses the answer.
        approving.undo();
        now += frame;
        approving.step(now, frame);
        assert!(
            (approving.offset() - before).abs() <= largest + 0.5,
            "the card turns from where it was: {before} -> {}",
            approving.offset()
        );
        assert!(
            approving.flash(now) <= flash,
            "the edge keeps settling, with no jump back to ochre"
        );
        while now < 2. {
            now += frame;
            approving.step(now, frame);
            assert!(!approving.closed(now), "an undone card never closes");
        }
        assert!(approving.offset().abs() < 0.3, "it came back to rest");
    }

    #[test]
    fn a_key_snaps_with_no_frames_in_between() {
        let approving = Approving::start(0., true, &motion());
        assert!(approving.closed(0.), "closed at once");
        assert_eq!(approving.offset(), 0.);
        assert_eq!(approving.flash(0.), 0.);
        assert_eq!(approving.check_progress(), 1., "the check is whole");
        assert_eq!(approving.arrival(), 1., "and the record is there");
    }

    mod views {
        use gpui::{Action as _, TestAppContext};
        use serde_json::json;

        use crate::keymap::Deny;
        use crate::model::testing::FakeRpc;
        use crate::ui::chat::approval::answer_open_chat;
        use crate::ui::chat::tests::{calls_to, chat, message, with};
        use crate::ui::primitives::focus_by_id;
        use crate::ui::shell::route::Route;
        use crate::ui::testing::{app, click, draw, node};
        use protocol::model::{ApprovalDecision, MessageKind};

        fn pending_card() -> protocol::model::Message {
            with(
                MessageKind::Approval,
                json!({ "approvalId": "a1", "tool": "Bash", "detail": "{\"command\":\"git push\"}", "status": "pending", "rule": null }),
                message("m1", "b1", "Forge wants to run a command", 1),
            )
        }

        #[gpui::test]
        fn keyboard_snaps(cx: &mut TestAppContext) {
            // The fake has no answer for approvals.respond, so the daemon refuses the answer.
            let rpc = FakeRpc::new();
            let (cx, calls) = app(
                cx,
                Route::Chat("b1".into()),
                chat(vec![pending_card()], false),
                rpc,
            );
            assert!(node("approval.m1.approve").is_some());
            // Focus the card, then Ctrl+Enter: the answer goes, and the record shows on the very next frame.
            click(cx, "approval.m1.title");
            cx.update(|window, cx| {
                window.dispatch_keystroke(gpui::Keystroke::parse("ctrl-enter").unwrap(), cx);
                window.draw(cx).clear(cx);
            });
            assert_eq!(
                node("approval.m1").map(|node| node.text),
                Some("Approved: Forge wants to run a command".into()),
                "snapped: no stamp, no beat"
            );
            draw(cx);
            let answers = calls_to(&calls, "approvals.respond");
            assert_eq!(answers.len(), 1);
            assert_eq!(answers[0]["decision"], json!(ApprovalDecision::Once));
            // The daemon refused it: the card is back, saying why.
            assert!(node("approval.m1.problem").is_some());
            assert!(node("approval.m1.approve").is_some());
        }

        fn later_card() -> protocol::model::Message {
            with(
                MessageKind::Approval,
                json!({ "approvalId": "a2", "tool": "Bash", "detail": "{\"command\":\"npm test\"}", "status": "pending", "rule": null }),
                message("m2", "b1", "Forge wants to run the tests", 2),
            )
        }

        /// The Deny action, with a card focused, denies through the same answer as the Deny link.
        #[gpui::test]
        fn deny_denies_in_the_focused_card(cx: &mut TestAppContext) {
            let (cx, calls) = app(
                cx,
                Route::Chat("b1".into()),
                chat(vec![pending_card()], false),
                FakeRpc::new(),
            );
            click(cx, "approval.m1.title");
            cx.dispatch_action(Deny);
            draw(cx);
            draw(cx);
            let answers = calls_to(&calls, "approvals.respond");
            assert_eq!(answers.len(), 1);
            assert_eq!(answers[0]["approvalId"], json!("a1"));
            assert_eq!(answers[0]["decision"], json!(ApprovalDecision::Deny));
        }

        /// The Agent menu's answer, with the keyboard in the composer: it goes to the oldest waiting approval.
        #[gpui::test]
        fn answer_open_chat_answers_the_oldest_waiting_approval(cx: &mut TestAppContext) {
            let (cx, calls) = app(
                cx,
                Route::Chat("b1".into()),
                chat(vec![pending_card(), later_card()], false),
                FakeRpc::new(),
            );
            cx.update(|window, cx| assert!(focus_by_id("composer.b1.field", window, cx)));
            draw(cx);
            assert!(node("composer.b1.field").is_some_and(|field| field.focused));
            let handled =
                cx.update(|window, cx| answer_open_chat(ApprovalDecision::Once, window, cx));
            draw(cx);
            assert!(handled);
            let answers = calls_to(&calls, "approvals.respond");
            assert_eq!(answers.len(), 1, "one answer: {answers:?}");
            assert_eq!(answers[0]["approvalId"], json!("a1"), "the oldest");
            assert_eq!(answers[0]["decision"], json!(ApprovalDecision::Once));
        }

        /// The daemon takes the answer; its record hasn't come back yet, so the card stays and stays locked.
        fn taking_rpc() -> FakeRpc {
            FakeRpc::new().on::<protocol::wire::method::ApprovalsRespond>(|_| {
                Ok(serde_json::from_value(json!({
                    "id": "a1", "botId": "b1", "kind": "tool", "tool": "Bash", "summary": "Forge wants to run a command",
                    "detail": "{\"command\":\"git push\"}", "rule": null, "payload": null, "status": "allowed",
                    "messageId": "m1", "createdAt": "2026-11-15T08:01:00.000Z"
                }))
                .unwrap())
            })
        }

        /// While the first answer goes, a second press sends nothing, and the card drawn meanwhile is locked.
        #[gpui::test]
        fn a_menu_answer_locks_the_card_and_is_sent_once(cx: &mut TestAppContext) {
            let (cx, calls) = app(
                cx,
                Route::Chat("b1".into()),
                chat(vec![pending_card()], false),
                taking_rpc(),
            );
            assert!(node("approval.m1.approve").unwrap().enabled);
            cx.update(|window, cx| answer_open_chat(ApprovalDecision::Once, window, cx));
            cx.update(|window, cx| answer_open_chat(ApprovalDecision::Once, window, cx));
            draw(cx);
            draw(cx);
            assert_eq!(calls_to(&calls, "approvals.respond").len(), 1, "one answer");
            // The card is still there, locked; it is not a fresh one.
            let approve = node("approval.m1.approve").expect("the card is still drawn");
            assert!(!approve.enabled, "the card shows the answer going");
        }

        /// A room's chat answers too; a screen that is no chat does nothing.
        #[gpui::test]
        fn answer_open_chat_answers_in_a_room_and_not_elsewhere(cx: &mut TestAppContext) {
            use crate::model::state::{Conversation, ConversationStatus};
            use crate::ui::shell::route::Navigate as _;
            let mut waiting = chat(vec![], false);
            for id in ["b1", "r1"] {
                waiting.conversations.insert(
                    id.into(),
                    Conversation {
                        status: ConversationStatus::Ready,
                        messages: vec![pending_card()],
                        has_more: false,
                        pending: Vec::new(),
                    },
                );
            }
            // The room must exist, or its screen sends the route back to the rooms list.
            waiting
                .rooms
                .push(crate::ui::testing::room("r1", "Team", &[]));
            let (cx, calls) = app(cx, Route::Agents, waiting, FakeRpc::new());
            let handled =
                cx.update(|window, cx| answer_open_chat(ApprovalDecision::Once, window, cx));
            assert!(!handled, "Agents is no chat");
            assert!(calls_to(&calls, "approvals.respond").is_empty());
            cx.update(|_, cx| cx.navigate(Route::Room("r1".into())));
            let handled =
                cx.update(|window, cx| answer_open_chat(ApprovalDecision::Deny, window, cx));
            draw(cx);
            assert!(handled, "a room's");
            let answers = calls_to(&calls, "approvals.respond");
            assert_eq!(answers.len(), 1);
            assert_eq!(answers[0]["decision"], json!(ApprovalDecision::Deny));
        }

        /// The Agent menu's Approve and Deny, as the platform sends them: an action dispatched in the window in front,
        /// whose handler runs inside that window's own update.
        fn menu_press(cx: &mut gpui::VisualTestContext, action: impl gpui::Action) {
            cx.update(|window, cx| window.dispatch_action(action.boxed_clone(), cx));
            draw(cx);
        }

        fn with_menus(cx: &mut gpui::VisualTestContext) {
            cx.update(|window, cx| crate::menus::init(window.window_handle(), cx));
        }

        #[gpui::test]
        fn the_menus_approve_answers_with_the_main_window_in_front(cx: &mut TestAppContext) {
            let (cx, calls) = app(
                cx,
                Route::Chat("b1".into()),
                chat(vec![pending_card()], false),
                FakeRpc::new(),
            );
            with_menus(cx);
            menu_press(cx, crate::keymap::Approve);
            let answers = calls_to(&calls, "approvals.respond");
            assert_eq!(answers.len(), 1, "{answers:?}");
            assert_eq!(answers[0]["decision"], json!(ApprovalDecision::Once));
        }

        #[gpui::test]
        fn the_menus_deny_answers_with_the_main_window_in_front(cx: &mut TestAppContext) {
            let (cx, calls) = app(
                cx,
                Route::Chat("b1".into()),
                chat(vec![pending_card()], false),
                FakeRpc::new(),
            );
            with_menus(cx);
            menu_press(cx, crate::keymap::Deny);
            let answers = calls_to(&calls, "approvals.respond");
            assert_eq!(answers.len(), 1, "{answers:?}");
            assert_eq!(answers[0]["decision"], json!(ApprovalDecision::Deny));
        }

        /// Agent ▸ Approve and Deny, picked with the mouse, answer while the composer has the keyboard, which is the usual
        /// state of a chat.
        #[gpui::test]
        fn a_menu_pick_answers_while_the_composer_has_the_keyboard(cx: &mut TestAppContext) {
            for (approve, decision) in [
                (true, ApprovalDecision::Once),
                (false, ApprovalDecision::Deny),
            ] {
                let (cx, calls) = app(
                    cx,
                    Route::Chat("b1".into()),
                    chat(vec![pending_card()], false),
                    FakeRpc::new(),
                );
                with_menus(cx);
                cx.update(|window, cx| assert!(focus_by_id("composer.b1.field", window, cx)));
                draw(cx);
                assert!(node("composer.b1.field").is_some_and(|field| field.focused));
                if approve {
                    menu_press(cx, crate::keymap::Approve);
                } else {
                    menu_press(cx, crate::keymap::Deny);
                }
                let answers = calls_to(&calls, "approvals.respond");
                assert_eq!(answers.len(), 1, "{answers:?}");
                assert_eq!(answers[0]["decision"], json!(decision));
            }
        }

        /// A field that leaves ⌘↩ unhandled would let AppKit offer it to the menu's Approve: the window takes the key, and
        /// answers nothing.
        #[gpui::test]
        fn cmd_enter_typed_in_the_composer_is_taken_and_approves_nothing(cx: &mut TestAppContext) {
            let (cx, calls) = app(
                cx,
                Route::Chat("b1".into()),
                chat(vec![pending_card()], false),
                FakeRpc::new(),
            );
            with_menus(cx);
            cx.update(|window, cx| assert!(focus_by_id("composer.b1.field", window, cx)));
            draw(cx);
            // gpui-kit binds ⌘↩ on a Mac and Ctrl+↩ elsewhere, to its own `Enter` action.
            let chord = cx.update(|_, cx| {
                if cx.platform_info().is_mac() {
                    "cmd-enter"
                } else {
                    "ctrl-enter"
                }
            });
            let taken = cx.update(|window, cx| {
                window.dispatch_keystroke(gpui::Keystroke::parse(chord).unwrap(), cx)
            });
            draw(cx);
            assert!(taken, "the window reports the key handled");
            assert!(calls_to(&calls, "approvals.respond").is_empty());
        }

        /// With the Settings window in front, the menu still answers the main window's chat, and brings it forward.
        #[gpui::test]
        fn a_menu_answer_from_the_settings_window_answers_the_main_chat(cx: &mut TestAppContext) {
            use crate::ui::settings::window;
            use crate::ui::shell::route::{Navigate as _, Section};
            let (cx, calls) = app(
                cx,
                Route::Chat("b1".into()),
                chat(vec![pending_card()], false),
                FakeRpc::new(),
            );
            cx.update(|_, cx| {
                cx.set_global(crate::ui::shell::Chrome::Mac);
                window::init(cx);
            });
            with_menus(cx);
            cx.update(|_, cx| cx.navigate(Route::Settings(Section::General)));
            window::in_window(cx, |window, cx| {
                window.dispatch_action(crate::keymap::Approve.boxed_clone(), cx)
            });
            draw(cx);
            assert_eq!(calls_to(&calls, "approvals.respond").len(), 1);
        }

        /// With nothing waiting in the chat, the menu's answer does nothing and says so.
        #[gpui::test]
        fn answer_open_chat_does_nothing_when_no_approval_waits(cx: &mut TestAppContext) {
            let (cx, calls) = app(
                cx,
                Route::Chat("b1".into()),
                chat(vec![message("m1", "you", "Hello", 1)], false),
                FakeRpc::new(),
            );
            let handled =
                cx.update(|window, cx| answer_open_chat(ApprovalDecision::Deny, window, cx));
            draw(cx);
            assert!(!handled);
            assert!(calls_to(&calls, "approvals.respond").is_empty());
        }

        #[gpui::test]
        fn offers_always_allow_only_when_the_daemon_has_a_rule_to_save(cx: &mut TestAppContext) {
            let ruled = with(
                MessageKind::Approval,
                json!({ "approvalId": "a2", "tool": "Bash", "detail": "{\"command\":\"npm test\"}", "status": "pending", "rule": "Bash(npm test:*)" }),
                message("m2", "b1", "Forge wants to run the tests", 2),
            );
            let _ = app(
                cx,
                Route::Chat("b1".into()),
                chat(vec![pending_card(), ruled], false),
                FakeRpc::new(),
            );
            assert!(node("approval.m1.approve").is_some());
            assert!(node("approval.m1.always").is_none(), "no rule to save");
            assert!(node("approval.m2.always").is_some(), "a rule to save");
        }

        /// M4 re-review R9: while an answer goes, Deny and Always allow say they are unavailable, as Approve does.
        #[gpui::test]
        fn while_an_answer_goes_every_answer_says_it_is_unavailable(cx: &mut TestAppContext) {
            let ruled = with(
                MessageKind::Approval,
                json!({ "approvalId": "a2", "tool": "Bash", "detail": "{\"command\":\"npm test\"}", "status": "pending", "rule": "Bash(npm test:*)" }),
                message("m2", "b1", "Forge wants to run the tests", 2),
            );
            let rpc = FakeRpc::new().on::<protocol::wire::method::ApprovalsRespond>(|_| {
                Ok(serde_json::from_value(json!({
                    "id": "a2", "botId": "b1", "kind": "tool", "tool": "Bash", "summary": "Forge wants to run the tests",
                    "detail": "{\"command\":\"npm test\"}", "rule": "Bash(npm test:*)", "payload": null,
                    "status": "allowed", "messageId": "m2", "createdAt": "2026-11-15T08:02:00.000Z"
                }))
                .unwrap())
            });
            let (cx, _) = app(cx, Route::Chat("b1".into()), chat(vec![ruled], false), rpc);
            let answers = [
                "approval.m2.deny",
                "approval.m2.always",
                "approval.m2.approve",
            ];
            for id in answers {
                assert!(node(id).unwrap().enabled, "{id} before");
            }
            click(cx, "approval.m2.approve");
            for id in answers {
                assert!(!node(id).unwrap().enabled, "{id} while the answer goes");
            }
        }
    }
}
