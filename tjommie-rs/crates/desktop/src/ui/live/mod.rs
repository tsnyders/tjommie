//! Live work (live work plan, task 3): every agent at work and in line — what it works on and in which repository, how
//! far along, how long, its tokens and memory, and how much of its account's limit is left.

use std::time::Duration;

use gpui::{
    AnyElement, App, InteractiveElement as _, IntoElement as _, ParentElement as _, Role,
    SharedString, StatefulInteractiveElement as _, Styled as _, Window, div, relative,
};
use protocol::live::LiveWork;
use protocol::model::Bot;

use crate::model::accounts::{account_for, limit_label};
use crate::model::labels::waiting_label;
use crate::semantic::SemanticExt as _;
use crate::ui::primitives::avatar::BotAvatar;
use crate::ui::primitives::scroll::{follow_focus, scroll_handle};
use crate::ui::shell::route::{Navigate as _, Route};
use crate::ui::store;
use crate::ui::style::{TypeExt as _, hsla, palette, r, theme};

/// How often the screen redraws while it shows, so how long each turn has run stays true.
const TICK: Duration = Duration::from_secs(15);

/// "Live work · 2 of 3 working · 1 waiting", and " · across 2 repositories" when the working agents are in several.
pub fn summary(work: &[LiveWork], limit: u32) -> String {
    let working = work.iter().filter(|each| each.working).count();
    let waiting = work.len() - working;
    let mut repositories: Vec<&str> = work
        .iter()
        .filter(|each| each.working)
        .filter_map(|each| each.repository.as_deref())
        .collect();
    repositories.sort_unstable();
    repositories.dedup();
    let across = if repositories.len() > 1 {
        format!(" · across {} repositories", repositories.len())
    } else {
        String::new()
    };
    format!("Live work · {working} of {limit} working · {waiting} waiting{across}")
}

/// "18.2k", "950", "1.2M".
pub fn tokens(count: u64) -> String {
    let count = count as f64;
    if count >= 1_000_000.0 {
        format!("{:.1}M", count / 1_000_000.0)
    } else if count >= 1_000.0 {
        format!("{:.1}k", count / 1_000.0)
    } else {
        format!("{count}")
    }
}

/// How long since `started_at`: "12s", "4m", "1h 5m".
pub fn elapsed(started_at: &str, now: jiff::Timestamp) -> String {
    let Ok(start) = started_at.parse::<jiff::Timestamp>() else {
        return String::new();
    };
    let seconds = now.as_second().saturating_sub(start.as_second()).max(0);
    if seconds < 60 {
        format!("{seconds}s")
    } else if seconds < 3600 {
        format!("{}m", seconds / 60)
    } else {
        format!("{}h {}m", seconds / 3600, (seconds % 3600) / 60)
    }
}

/// "2 of 3 steps · Run the tests", or "4 tool calls", or "Just started".
pub fn progress(work: &LiveWork) -> String {
    if work.steps_total > 0 {
        let step = work
            .step
            .as_deref()
            .map(|step| format!(" · {step}"))
            .unwrap_or_default();
        return format!("{} of {} steps{step}", work.steps_done, work.steps_total);
    }
    match work.tools {
        0 => "Just started".to_owned(),
        1 => "1 tool call".to_owned(),
        count => format!("{count} tool calls"),
    }
}

/// "Claude Kuumba · 8% of weekly limit used", from the account's fullest limit; the label alone when none is known.
pub fn account_line(bot: &Bot, accounts: &[protocol::accounts::AccountInfo]) -> Option<String> {
    let account = account_for(bot, accounts)?;
    let fullest = account
        .limits
        .iter()
        .filter(|window| window.used_percent.is_some())
        .max_by(|a, b| {
            a.used_percent
                .unwrap_or(0.0)
                .total_cmp(&b.used_percent.unwrap_or(0.0))
        });
    Some(match fullest {
        Some(window) => format!(
            "{} · {}% of {} used",
            account.label,
            window.used_percent.unwrap_or(0.0).round(),
            limit_label(window).to_lowercase()
        ),
        None => account.label.clone(),
    })
}

/// Redraws the screen every few seconds while it shows.
struct Clock {
    _tick: gpui::Task<()>,
}

/// The Live work screen.
pub fn screen(window: &mut Window, cx: &mut App) -> AnyElement {
    window.use_keyed_state("live.clock", cx, |_, cx| Clock {
        _tick: cx.spawn(async move |_, cx| {
            loop {
                cx.background_executor().timer(TICK).await;
                // The task ends with the screen's state, so this stops when Live work closes.
                cx.update(|cx| cx.refresh_windows());
            }
        }),
    });
    let state = store::snapshot(cx);
    let work = state.live.clone().unwrap_or_default();
    let limit = state.turn_line.as_ref().map_or(3, |line| line.limit);
    let accounts = state.accounts.clone().unwrap_or_default();
    let now = jiff::Timestamp::now();
    let scroll = scroll_handle("live.scroll", window, cx);
    let theme = theme(cx);
    let colors = palette(cx);
    let chrome = crate::ui::shell::Chrome::of(cx);
    let said = summary(&work, limit);
    let rows: Vec<AnyElement> = work
        .iter()
        .filter_map(|each| {
            let bot = state.bots.iter().find(|bot| bot.id == each.bot_id)?;
            Some(row(each, bot, &accounts, now, cx))
        })
        .collect();
    let empty = work.is_empty().then(|| {
        div()
            .semantic("live.none", Role::Paragraph)
            .aria_label("Nobody is working right now.")
            .type_style(&theme.typography.desktop.ui)
            .text_color(hsla(colors.text.secondary))
            .child("Nobody is working right now.")
    });
    div()
        .flex_1()
        .min_h_0()
        .flex()
        .flex_col()
        .gap(r(theme.space.s24))
        .pt(r(theme.space.s32))
        .px(r(theme.space.s32))
        .child(
            crate::ui::shell::drags_the_window(div(), chrome, "live.drag")
                .child(
                    div()
                        .semantic("screen.live", Role::Heading)
                        .aria_label("Live")
                        .type_style(&theme.typography.desktop.display_l)
                        .text_color(hsla(colors.text.primary))
                        .child("Live"),
                )
                .child(
                    div()
                        .semantic("live.summary", Role::Paragraph)
                        .aria_label(SharedString::from(said.clone()))
                        .mt(r(theme.space.s10))
                        .type_style(&theme.typography.desktop.ui)
                        .text_color(hsla(colors.text.secondary))
                        .child(said),
                ),
        )
        .child(follow_focus(
            &scroll,
            div()
                .id("live.scroll")
                .track_scroll(&scroll)
                .flex_1()
                .min_h_0()
                .overflow_y_scroll()
                .pb(r(theme.space.s28))
                .flex()
                .flex_col()
                .gap(r(theme.space.s12))
                .children(rows)
                .children(empty),
        ))
        .into_any_element()
}

/// A thin bar for a share, 0 to 1.
fn bar(id: String, label: &str, share: f64, cx: &App) -> AnyElement {
    let colors = palette(cx);
    let percent = (share.clamp(0.0, 1.0) * 100.0).round();
    div()
        .semantic(id, Role::Meter)
        .aria_label(SharedString::from(label.to_owned()))
        .aria_numeric_value(percent)
        .aria_min_numeric_value(0.0)
        .aria_max_numeric_value(100.0)
        .h(r(4.))
        .w_full()
        .overflow_hidden()
        .rounded_full()
        .bg(hsla(colors.surface.sunk))
        .child(
            div()
                .h_full()
                .w(relative(share.clamp(0.0, 1.0) as f32))
                .rounded_full()
                .bg(hsla(if share >= 0.8 {
                    colors.accent.meter
                } else {
                    colors.ink.mid
                })),
        )
        .into_any_element()
}

/// One agent's row; pressing it opens its chat.
fn row(
    work: &LiveWork,
    bot: &Bot,
    accounts: &[protocol::accounts::AccountInfo],
    now: jiff::Timestamp,
    cx: &App,
) -> AnyElement {
    let theme = theme(cx);
    let colors = palette(cx);
    let id = &work.bot_id;
    let line = |key: &str, text: String, primary: bool| {
        div()
            .semantic(format!("live.{id}.{key}"), Role::Paragraph)
            .aria_label(SharedString::from(text.clone()))
            .min_w_0()
            .truncate()
            .type_style(&theme.typography.desktop.small)
            .text_color(hsla(if primary {
                colors.text.primary
            } else {
                colors.text.secondary
            }))
            .child(text)
            .into_any_element()
    };
    let mut details: Vec<AnyElement> = Vec::new();
    let doing = if work.working {
        work.doing.clone()
    } else {
        let place = work.place.unwrap_or(1) as usize;
        format!(
            "Waiting · {}",
            waiting_label(place)
                .trim_start_matches("Waiting for a turn (")
                .trim_end_matches(')')
        )
    };
    details.push(line("doing", doing, true));
    if work.working {
        let place = match (&work.repository, &work.project) {
            (Some(repository), Some(project)) => Some(format!("{repository} · {project}")),
            (Some(repository), None) => Some(repository.clone()),
            (None, Some(project)) => Some(project.clone()),
            (None, None) => None,
        };
        details.extend(place.map(|place| line("where", place, false)));
        details.push(line("progress", progress(work), false));
        if work.steps_total > 0 {
            details.push(bar(
                format!("live.{id}.steps_bar"),
                "Steps done",
                f64::from(work.steps_done) / f64::from(work.steps_total),
                cx,
            ));
        }
        let mut facts: Vec<AnyElement> = Vec::new();
        let mut memory: Option<AnyElement> = None;
        if let Some(started) = &work.started_at {
            facts.push(line("elapsed", elapsed(started, now), false));
        }
        if work.turn_tokens > 0 {
            facts.push(line(
                "tokens",
                format!("{} tokens this turn", tokens(work.turn_tokens)),
                false,
            ));
        }
        if let (Some(used), Some(window)) = (
            work.context_used,
            work.context_window.filter(|window| *window > 0),
        ) {
            let share = used as f64 / window as f64;
            facts.push(line(
                "memory",
                format!("Memory {}%", (share * 100.0).round()),
                false,
            ));
            memory = Some(bar(
                format!("live.{id}.memory_bar"),
                "Memory used",
                share,
                cx,
            ));
        }
        details.push(
            div()
                .flex()
                .flex_wrap()
                .gap(r(theme.space.s12))
                .children(facts)
                .into_any_element(),
        );
        details.extend(memory);
        details.extend(account_line(bot, accounts).map(|said| line("account", said, false)));
    }
    let open = id.clone();
    div()
        .semantic(format!("live.row.{id}"), Role::Button)
        .aria_label(SharedString::from(format!("{}: {}", bot.name, work.doing)))
        .cursor_pointer()
        .on_click(move |_, _, cx| cx.navigate(Route::Chat(open.clone())))
        .flex()
        .items_start()
        .gap(r(theme.space.s12))
        .p(r(theme.space.s16))
        .rounded(r(theme.radius.card))
        .bg(hsla(colors.surface.panel))
        .child(BotAvatar::new(bot.color, bot.shape, 32.))
        .child(
            div()
                .flex_1()
                .min_w_0()
                .flex()
                .flex_col()
                .gap(r(theme.space.s6))
                .child(
                    div()
                        .type_style(&theme.typography.desktop.label)
                        .text_color(hsla(colors.text.primary))
                        .child(bot.name.clone()),
                )
                .children(details),
        )
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use gpui::TestAppContext;
    use protocol::live::LiveWork;
    use protocol::model::{Bot, BotState};
    use protocol::turns::TurnLine;

    use crate::model::state::AppState;
    use crate::model::testing::FakeRpc;
    use crate::ui::shell::route::{self, Route};
    use crate::ui::testing::{app, bot, click, node, state, text};

    fn working(bot_id: &str) -> LiveWork {
        LiveWork {
            bot_id: bot_id.into(),
            working: true,
            place: None,
            started_at: Some("2026-12-07T10:00:00.000Z".into()),
            doing: "Its chat".into(),
            project: None,
            repository: None,
            steps_done: 0,
            steps_total: 0,
            step: None,
            tools: 0,
            turn_tokens: 0,
            context_used: None,
            context_window: None,
        }
    }

    fn waiting(bot_id: &str, place: u32) -> LiveWork {
        LiveWork {
            working: false,
            place: Some(place),
            started_at: None,
            doing: "Waiting for a turn".into(),
            ..working(bot_id)
        }
    }

    fn kuumba() -> protocol::accounts::AccountInfo {
        serde_json::from_value(serde_json::json!({
            "id": "a1", "provider": "claude", "label": "Claude Kuumba", "kind": "subscription", "isDefault": true,
            "isFallback": false, "spendingCapUsd": null, "createdAt": "2026-12-01T00:00:00Z",
            "hasCredential": true, "setup": null, "signIn": null,
            "limits": [{ "accountId": "a1", "limitId": "l1", "windowKey": "seven_day", "durationMinutes": 10080.0,
                         "usedPercent": 8.0, "resetsAt": null, "state": "ok", "observedAt": "2026-12-07T10:00:00.000Z" }],
            "spending": { "knownUsd": 0.0, "unknownRows": 0, "capUsd": null, "blocked": false }
        }))
        .unwrap()
    }

    fn bots() -> Vec<Bot> {
        let mut forge = bot("b1", "Forge", BotState::Working);
        forge.effective_account_id = Some(Some("a1".into()));
        vec![
            forge,
            bot("b2", "Scout", BotState::Working),
            bot("b3", "Ledger", BotState::Idle),
        ]
    }

    fn live(work: Vec<LiveWork>) -> AppState {
        AppState {
            live: Some(work),
            turn_line: Some(TurnLine {
                limit: 3,
                running: vec![],
                waiting: vec![],
            }),
            accounts: Some(vec![kuumba()]),
            ..state(bots(), vec![], vec![])
        }
    }

    fn the_till() -> LiveWork {
        LiveWork {
            doing: "Fix the double print".into(),
            project: Some("POS".into()),
            repository: Some("shelfit-pos".into()),
            steps_done: 2,
            steps_total: 3,
            step: Some("Run the tests".into()),
            tools: 4,
            turn_tokens: 18_200,
            context_used: Some(41_000),
            context_window: Some(200_000),
            ..working("b1")
        }
    }

    #[gpui::test]
    fn the_sidebar_opens_live_work(cx: &mut TestAppContext) {
        let (cx, _) = app(cx, Route::Agents, live(vec![]), FakeRpc::new());
        click(cx, "sidebar.nav.live");
        assert!(node("screen.live").is_some());
    }

    #[gpui::test]
    fn a_working_row_says_what_where_and_how_far(cx: &mut TestAppContext) {
        let (_cx, _) = app(cx, Route::Live, live(vec![the_till()]), FakeRpc::new());
        assert_eq!(text("live.b1.doing"), "Fix the double print");
        assert_eq!(text("live.b1.where"), "shelfit-pos · POS");
        assert_eq!(text("live.b1.progress"), "2 of 3 steps · Run the tests");
        assert_eq!(text("live.b1.tokens"), "18.2k tokens this turn");
        assert_eq!(text("live.b1.memory"), "Memory 21%");
        assert!(node("live.b1.memory_bar").is_some(), "memory has its bar");
        assert!(node("live.b1.steps_bar").is_some(), "and the steps theirs");
        assert!(!text("live.b1.elapsed").is_empty());
    }

    #[gpui::test]
    fn without_a_plan_it_counts_tool_calls(cx: &mut TestAppContext) {
        let one = LiveWork {
            tools: 1,
            ..working("b2")
        };
        let (_cx, _) = app(cx, Route::Live, live(vec![one]), FakeRpc::new());
        assert_eq!(text("live.b2.progress"), "1 tool call");
        assert!(node("live.b2.tokens").is_none(), "no tokens yet");
    }

    #[gpui::test]
    fn waiting_agents_show_their_place(cx: &mut TestAppContext) {
        let (_cx, _) = app(
            cx,
            Route::Live,
            live(vec![the_till(), waiting("b3", 2)]),
            FakeRpc::new(),
        );
        assert_eq!(text("live.b3.doing"), "Waiting · 2nd in line");
        assert_eq!(
            text("live.summary"),
            "Live work · 1 of 3 working · 1 waiting"
        );
    }

    #[gpui::test]
    fn nobody_working_says_so(cx: &mut TestAppContext) {
        let (_cx, _) = app(cx, Route::Live, live(vec![]), FakeRpc::new());
        assert_eq!(text("live.none"), "Nobody is working right now.");
    }

    #[gpui::test]
    fn two_repositories_are_counted(cx: &mut TestAppContext) {
        let other = LiveWork {
            repository: Some("shelfit-brain".into()),
            ..working("b2")
        };
        let (_cx, _) = app(
            cx,
            Route::Live,
            live(vec![the_till(), other]),
            FakeRpc::new(),
        );
        assert_eq!(
            text("live.summary"),
            "Live work · 2 of 3 working · 0 waiting · across 2 repositories"
        );
    }

    #[gpui::test]
    fn a_row_opens_the_chat(cx: &mut TestAppContext) {
        let (cx, _) = app(cx, Route::Live, live(vec![the_till()]), FakeRpc::new());
        click(cx, "live.row.b1");
        assert_eq!(
            cx.update(|_, cx| route::current(cx)),
            Route::Chat("b1".into())
        );
    }

    #[gpui::test]
    fn the_account_says_what_is_left(cx: &mut TestAppContext) {
        let (_cx, _) = app(cx, Route::Live, live(vec![the_till()]), FakeRpc::new());
        assert_eq!(
            text("live.b1.account"),
            "Claude Kuumba · 8% of weekly limit used"
        );
    }
}
