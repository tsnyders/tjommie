//! Showcase scenes (test-driver builds only): `--scenario show-<scene>` opens one of the recent screens on invented data —
//! no daemon, no network, no real names, accounts or keys — opens its dialog when it has one, waits `--seconds`, and quits,
//! so the screen can be captured. A child module of `scenario`, whose helpers it uses.

use gpui::{AnyWindowHandle, App, AsyncApp};
use protocol::bot_details::{BotDetails, Effort};
use protocol::live::LiveWork;
use protocol::model::{BotColor, BotShape, BotState, Provider, Room};
use protocol::project_chat::{BotDescription, PaseoProfile};
use protocol::turns::TurnLine;
use protocol::wire::{Empty, Notes, method};
use serde_json::json;

use super::{bot, click, sleep};
use crate::model::state::{AppState, Connection};
use crate::model::testing::FakeRpc;
use crate::ui::shell::data::{self, ShellData};
use crate::ui::shell::route::{Navigate as _, Route, Section};

/// The scenes: name, where it opens, and what is pressed there.
const SCENES: [(&str, &[&str]); 14] = [
    ("show-live", &[]),
    ("show-agents", &[]),
    ("show-import-all", &["agents.import_all"]),
    ("show-duplicates", &["agents.duplicates"]),
    ("show-agent-form", &["bot_form.effort"]),
    ("show-turn-limit", &[]),
    ("show-accounts", &[]),
    ("show-paseo", &["settings.accounts.a2.paseo"]),
    ("show-linear-add", &["scroll-down", "settings.linear.add"]),
    ("show-accounts-linear", &["scroll-down"]),
    ("show-projects", &[]),
    ("show-project", &["projects.team.project"]),
    (
        "show-project-connect",
        &["projects.team.project", "project_linear.change"],
    ),
    ("show-chat-waiting", &[]),
];

pub fn is_scene(name: &str) -> bool {
    SCENES.iter().any(|(scene, _)| *scene == name)
}

fn route(name: &str) -> Route {
    match name {
        "show-live" => Route::Live,
        "show-agent-form" => Route::BotSettings("forge".into()),
        "show-turn-limit" => Route::Settings(Section::Bots),
        "show-accounts" | "show-paseo" | "show-linear-add" | "show-accounts-linear" => {
            Route::Settings(Section::Accounts)
        }
        "show-project" | "show-project-connect" | "show-projects" => Route::Projects,
        "show-chat-waiting" => Route::Chat("ledger".into()),
        _ => Route::Agents,
    }
}

fn account(
    id: &str,
    provider: &str,
    label: &str,
    default: bool,
    minutes: f64,
    used: f64,
) -> serde_json::Value {
    json!({
        "id": id, "provider": provider, "label": label, "kind": "subscription", "isDefault": default,
        "isFallback": false, "spendingCapUsd": null, "createdAt": "2026-12-01T00:00:00Z",
        "hasCredential": true, "setup": null, "signIn": null,
        "limits": if used > 0.0 { json!([{ "accountId": id, "limitId": format!("{id}-l"), "windowKey": "window",
            "durationMinutes": minutes, "usedPercent": used, "resetsAt": null, "state": "ok",
            "observedAt": "2026-12-08T08:00:00.000Z" }]) } else { json!([]) },
        "spending": { "knownUsd": 0.0, "unknownRows": 0, "capUsd": null, "blocked": false }
    })
}

fn work(bot_id: &str, doing: &str) -> LiveWork {
    LiveWork {
        bot_id: bot_id.into(),
        working: true,
        place: None,
        started_at: Some(
            (jiff::Timestamp::now() - jiff::SignedDuration::from_mins(12)).to_string(),
        ),
        doing: doing.into(),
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
        ..work(bot_id, "")
    }
}

fn profile(
    id: &str,
    name: &str,
    provider: &str,
    model: &str,
    thinking: &str,
    notes: &str,
) -> PaseoProfile {
    PaseoProfile {
        id: id.into(),
        name: name.into(),
        provider: provider.into(),
        model: model.into(),
        notes: notes.into(),
        mode: "auto".into(),
        thinking: thinking.into(),
    }
}

fn state() -> AppState {
    let on = |id: &str,
              name: &str,
              color: BotColor,
              shape: BotShape,
              state: BotState,
              account: &str,
              provider: Provider,
              model: &str,
              rules: &str| {
        let mut made = bot(id, name, color, shape, state);
        made.account_id = Some(Some(account.into()));
        made.effective_account_id = Some(Some(account.into()));
        made.provider = provider;
        made.model = model.into();
        made.instructions = rules.into();
        made
    };
    let bots = vec![
        on(
            "forge",
            "Forge",
            BotColor::Blue,
            BotShape::Hexagon,
            BotState::Working,
            "a1",
            Provider::Claude,
            "claude-opus-5-5",
            "Fix what the tickets ask, test it, and say what changed.",
        ),
        on(
            "scout",
            "Scout",
            BotColor::Teal,
            BotShape::Blob,
            BotState::Working,
            "a2",
            Provider::Claude,
            "claude-sonnet-5-5",
            "Review each pull request for correctness and security.",
        ),
        on(
            "quill",
            "Quill",
            BotColor::Purple,
            BotShape::Droplet,
            BotState::Working,
            "c1",
            Provider::Codex,
            "gpt-6.1-sol",
            "Write and run the tests a change needs.",
        ),
        on(
            "ledger",
            "Ledger",
            BotColor::Amber,
            BotShape::RoundedSquare,
            BotState::Idle,
            "g1",
            Provider::Antigravity,
            "gemini-4-neon",
            "Keep the release notes.",
        ),
        on(
            "pixel",
            "Pixel",
            BotColor::Pink,
            BotShape::Cloud,
            BotState::Idle,
            "a1",
            Provider::Claude,
            "claude-haiku-5-5",
            "Check the screens on a phone-sized window.",
        ),
        on(
            "helper",
            "Helper",
            BotColor::Green,
            BotShape::Triangle,
            BotState::Idle,
            "a1",
            Provider::Claude,
            "claude-sonnet-5-5",
            "Answer questions about the codebase.",
        ),
        on(
            "helper-2",
            "Helper (Claude Kuumba)",
            BotColor::Orange,
            BotShape::Circle,
            BotState::Idle,
            "a1",
            Provider::Claude,
            "claude-sonnet-5-5",
            "Answer questions about the codebase.",
        ),
    ];
    let accounts = [
        account("a1", "claude", "Claude Kuumba", true, 10_080.0, 8.0),
        account("a2", "claude", "Claude Shelftech", false, 300.0, 42.0),
        account("c1", "codex", "Codex", true, 10_080.0, 23.0),
        account("g1", "antigravity", "Antigravity", true, 0.0, 0.0),
        account("o1", "opencode", "OpenCode", true, 0.0, 0.0),
    ]
    .into_iter()
    .map(|value| serde_json::from_value(value).expect("an invented account"))
    .collect();
    let live = vec![
        LiveWork {
            project: Some("POS".into()),
            repository: Some("till-app".into()),
            steps_done: 4,
            steps_total: 7,
            step: Some("Run the till tests".into()),
            tools: 12,
            turn_tokens: 18_200,
            context_used: Some(82_000),
            context_window: Some(200_000),
            ..work("forge", "Fix the double print on the till")
        },
        LiveWork {
            project: Some("Store Brain".into()),
            repository: Some("store-brain".into()),
            steps_done: 2,
            steps_total: 3,
            step: Some("Check the migration".into()),
            tools: 7,
            turn_tokens: 6_400,
            context_used: Some(41_000),
            context_window: Some(200_000),
            ..work("scout", "Review pull request 88")
        },
        LiveWork {
            tools: 3,
            turn_tokens: 2_300,
            context_used: Some(15_000),
            context_window: Some(272_000),
            ..work("quill", "Its chat")
        },
        waiting("ledger", 1),
        waiting("pixel", 2),
    ];
    let descriptions = [
        ("forge", "Ships the till fixes"),
        ("scout", "Reviews pull requests"),
        ("quill", "Writes and runs tests"),
        ("ledger", "Keeps the release notes"),
        ("pixel", "Checks small screens"),
    ]
    .into_iter()
    .map(|(bot_id, text)| BotDescription {
        bot_id: bot_id.into(),
        text: text.into(),
    })
    .collect();
    AppState {
        connection: Connection::Ready,
        bots,
        rooms: vec![Room {
            id: "everyone".into(),
            name: "Everyone".into(),
            bot_ids: Vec::new(),
            everyone: true,
            created_at: Some("2026-11-02T09:00:00.000Z".into()),
        }],
        accounts: Some(accounts),
        turn_line: Some(TurnLine {
            limit: 3,
            running: vec!["forge".into(), "scout".into(), "quill".into()],
            waiting: vec!["ledger".into(), "pixel".into()],
        }),
        live: Some(live),
        bot_descriptions: Some(descriptions),
        bot_details: Some(vec![BotDetails {
            bot_id: "forge".into(),
            effort: Some(Effort::High),
            paseo_id: Some("k-dev".into()),
        }]),
        ..AppState::default()
    }
}

fn rpc() -> FakeRpc {
    let stamp = "2026-12-01T09:00:00.000Z";
    let project: protocol::projects::Project = serde_json::from_value(json!({
        "id": "project", "name": "Till app", "repositoryId": "repo", "roomId": null,
        "baseRef": "refs/heads/main", "targetRef": "refs/heads/release", "members": [], "checks": [],
        "state": "active", "revision": 3, "createdAt": stamp, "updatedAt": stamp
    }))
    .expect("an invented project");
    let linked = protocol::linear::ProjectLinearState {
        linear: Some(protocol::linear::ProjectLinear {
            project_id: "project".into(),
            link: protocol::linear::ProjectLinearLink {
                account_id: "u1".into(),
                team_id: "t1".into(),
                project_ids: vec!["lp1".into()],
                label_ids: vec![],
            },
            team_key: "TIL".into(),
            team_name: "Till".into(),
            watching: 14,
            read_at: Some(
                (jiff::Timestamp::now() - jiff::SignedDuration::from_mins(3)).to_string(),
            ),
            problem: None,
        }),
    };
    let profiles = vec![
        profile(
            "k-lead",
            "Kuumba Lead",
            "claude",
            "claude-opus-5-5",
            "high",
            "Plans the work and hands it out.",
        ),
        profile(
            "k-dev",
            "Kuumba - Medium Worker — Sonnet 5.5",
            "claude",
            "claude-sonnet-5-5",
            "medium",
            "Ordinary features and fixes.",
        ),
        profile(
            "k-small",
            "Kuumba - Small Worker — Haiku",
            "claude",
            "claude-haiku-5-5",
            "low",
            "Small, clear edits.",
        ),
        profile(
            "k-review",
            "Kuumba - Completion Reviewer — Sonnet",
            "claude",
            "claude-sonnet-5-5",
            "medium",
            "Checks finished work and scores it.",
        ),
        profile(
            "s-lead",
            "ShelfTech Lead",
            "claude-shelftech",
            "claude-opus-5-5",
            "high",
            "Plans the work and hands it out.",
        ),
        profile(
            "s-dev",
            "ShelfTech - Medium Worker — Sonnet 5.5",
            "claude-shelftech",
            "claude-sonnet-5-5",
            "medium",
            "Ordinary features and fixes.",
        ),
        profile(
            "s-security",
            "ShelfTech - Security Engineer",
            "claude-shelftech",
            "claude-opus-5-5",
            "high",
            "Reviews anything touching keys or payments.",
        ),
        profile(
            "s-review",
            "ShelfTech - Code Quality Reviewer — Opus",
            "claude-shelftech",
            "claude-opus-5-5",
            "xhigh",
            "Finds defects before merge.",
        ),
        profile(
            "x-lead",
            "Lead Developer",
            "codex",
            "gpt-6.1-sol",
            "high",
            "Plans and reviews.",
        ),
        profile(
            "g-small",
            "General - Small Worker — Gemini",
            "antigravity",
            "gemini-4-hydrogen",
            "low",
            "Small, clear edits.",
        ),
    ];
    let listed = project.clone();
    FakeRpc::new()
        .on::<method::UsageQuery>(|_| {
            Err(client::RpcError::Daemon {
                code: protocol::ErrorCode::Unavailable,
                message: "No usage in the showcase".into(),
            })
        })
        .on::<method::BotsNotes>(|_| {
            Ok(Notes {
                text: String::new(),
            })
        })
        .on::<method::ModelsList>(|_| Ok(vec![]))
        .on::<method::PaseoProfiles>(move |_| Ok(profiles.clone()))
        .on::<method::LinearAccounts>(|_| {
            Ok(vec![protocol::linear::LinearAccount {
                id: "u1".into(),
                name: "Robin Example".into(),
                email: "robin@example.com".into(),
            }])
        })
        .on::<method::LinearTeams>(|_| {
            Ok(vec![
                protocol::linear::LinearTeam {
                    id: "t1".into(),
                    key: "TIL".into(),
                    name: "Till".into(),
                },
                protocol::linear::LinearTeam {
                    id: "t2".into(),
                    key: "OPS".into(),
                    name: "Operations".into(),
                },
            ])
        })
        .on::<method::LinearTeamFilters>(|_| {
            Ok(protocol::linear::LinearTeamFilters {
                projects: vec![
                    protocol::linear::LinearChoice {
                        id: "lp1".into(),
                        name: "Till 2.0".into(),
                    },
                    protocol::linear::LinearChoice {
                        id: "lp2".into(),
                        name: "Printing".into(),
                    },
                ],
                labels: vec![
                    protocol::linear::LinearChoice {
                        id: "lb1".into(),
                        name: "Bug".into(),
                    },
                    protocol::linear::LinearChoice {
                        id: "lb2".into(),
                        name: "Customer".into(),
                    },
                ],
            })
        })
        .on::<method::ProjectsLinear>(move |_| Ok(linked.clone()))
        .on::<method::ProjectsList>(move |_| Ok(vec![listed.clone()]))
        .on::<method::ProjectsRepositories>(|_| Ok(vec![]))
        .on::<method::TasksList>(|_| Ok(vec![]))
        .on::<method::ProjectsHeads>(|_| {
            Ok(serde_json::from_value(
                json!({ "baseSha": "b".repeat(40), "targetSha": "c".repeat(40) }),
            )
            .expect("invented heads"))
        })
        .on::<method::TurnsLine>(|_| {
            Ok(TurnLine {
                limit: 3,
                running: vec![],
                waiting: vec![],
            })
        })
        .on::<method::BotsDescriptions>(|_| Ok(vec![]))
        .on::<method::LiveList>(|_| Ok(vec![]))
        .on::<method::TurnsSetLimit>(|params| {
            Ok(TurnLine {
                limit: params["limit"].as_u64().unwrap_or(3) as u32,
                running: vec![],
                waiting: vec![],
            })
        })
        .on::<method::BotsDetails>(|_| Ok(Vec::<BotDetails>::new()))
        .on::<method::BotsSetDetails>(|_| Ok(Empty {}))
}

/// The scene's data and its first screen.
pub fn install(name: &str, cx: &mut App) {
    let state = state();
    cx.set_global(ShellData {
        connection: data::Connection::Ready,
        recents: super::recents(&state),
        ..ShellData::default()
    });
    crate::ui::browser::feed(&state, cx);
    crate::ui::store::fake(cx, state, rpc());
    cx.navigate(route(name));
}

/// Waits `ms`, redrawing as it goes: a window not in front draws only when asked, and the screens read their data
/// after the first frame.
async fn settle(cx: &mut AsyncApp, ms: u64) {
    for _ in 0..(ms / 250).max(1) {
        cx.update(|cx| cx.refresh_windows());
        sleep(cx, 250).await;
    }
}

/// Presses what the scene opens, then holds the screen for `seconds` to be captured.
pub async fn act(
    name: &str,
    window: AnyWindowHandle,
    seconds: f32,
    cx: &mut AsyncApp,
) -> Result<bool, String> {
    // In front, so the window server takes its frames (a window off screen keeps its first frame).
    super::act(window, cx, |window, cx| {
        cx.activate(true);
        window.activate_window();
    })?;
    settle(cx, 1500).await;
    let presses = SCENES
        .iter()
        .find(|(scene, _)| *scene == name)
        .map_or(&[][..], |(_, presses)| *presses);
    for id in presses {
        if *id == "scroll-down" {
            // The wheel, down the page, as far as it goes.
            for _ in 0..30 {
                super::act(window, cx, |window, cx| {
                    let size = window.viewport_size();
                    window.dispatch_event(
                        gpui::PlatformInput::Scroll(gpui::ScrollEvent {
                            position: gpui::point(size.width * 0.6, size.height * 0.5),
                            delta: gpui::ScrollDelta::Pixels(gpui::point(
                                gpui::px(0.),
                                gpui::px(-120.),
                            )),
                            modifiers: gpui::Modifiers::none(),
                            touch_phase: gpui::TouchPhase::Moved,
                            source: gpui::ScrollSource::Pointer,
                        }),
                        cx,
                    );
                })?;
                cx.update(|cx| cx.refresh_windows());
                sleep(cx, 30).await;
            }
            settle(cx, 1000).await;
            continue;
        }
        click(window, id, cx)?;
        settle(cx, 1500).await;
    }
    settle(cx, (seconds * 1000.0) as u64).await;
    Ok(true)
}
