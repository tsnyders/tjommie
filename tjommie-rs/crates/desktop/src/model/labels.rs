//! Port of `packages/ui/lib/labels.ts`: names and one-line descriptions of bots, models, states and errors. The
//! TypeScript `STATE_TEXT` (Tailwind class names) is a styling choice and is left to the screens (M5).

use client::RpcError;
use jiff::tz::TimeZone;
use protocol::ErrorCode;
use protocol::bot_details::Effort;
use protocol::model::{Autonomy, Bot, BotState, Provider};

use super::format::clock;

pub const DELETED_BOT: &str = "A deleted agent";

/// The bot's name, or [`DELETED_BOT`] when `id` is no longer in `bots`.
pub fn bot_name<'a>(bots: &'a [Bot], id: &str) -> &'a str {
    bots.iter()
        .find(|bot| bot.id == id)
        .map_or(DELETED_BOT, |bot| bot.name.as_str())
}

/// The bot summary's autonomy line.
pub fn autonomy_line(autonomy: Autonomy) -> &'static str {
    match autonomy {
        Autonomy::Ask => "Always ask: asks before every change",
        Autonomy::Folder => "Own folder: works freely in its folder, asks before anything else",
        Autonomy::Full => "Full auto: never asks",
    }
}

/// The empty chat's second sentence.
pub fn autonomy_hint(autonomy: Autonomy) -> &'static str {
    match autonomy {
        Autonomy::Ask => "It asks before every change.",
        Autonomy::Folder => "It works in its own folder and asks before touching anything else.",
        Autonomy::Full => "It works without asking first.",
    }
}

/// The chat bar's chip: "Claude · Work account · Opus (latest)", with " (fallback)" after the account while the agent
/// runs on its fallback. Without the account in `accounts` (an older PC, accounts not loaded) it is [`model_label`].
pub fn chip_label(bot: &Bot, accounts: Option<&[protocol::accounts::AccountInfo]>) -> String {
    let model = model_label(bot.provider, &bot.model);
    let account = bot
        .effective_account_id
        .as_ref()
        .and_then(Option::as_deref)
        .and_then(|id| accounts?.iter().find(|account| account.id == id));
    let Some(account) = account else {
        return model;
    };
    let fallback = if bot.using_fallback == Some(true) {
        " (fallback)"
    } else {
        ""
    };
    match model.split_once(" · ") {
        Some((provider, name)) => format!("{provider} · {}{fallback} · {name}", account.label),
        None => format!("{} · {}{fallback}", model, account.label),
    }
}

/// "Claude · Sonnet (latest)", "Codex · gpt-6-astra".
pub fn model_label(provider: Provider, model: &str) -> String {
    match provider {
        Provider::Claude => {
            let name = match model {
                "sonnet" => "Sonnet (latest)",
                "opus" => "Opus (latest)",
                "haiku" => "Haiku (latest)",
                "claude-fable-5-2" => "Fable 5.2",
                "claude-opus-5-5" => "Opus 5.5",
                "claude-sonnet-5-5" => "Sonnet 5.5",
                "claude-haiku-5-5" => "Haiku 5.5",
                other => other,
            };
            format!("Claude · {name}")
        }
        Provider::Codex => format!("Codex · {model}"),
        Provider::Antigravity => format!("Antigravity · {model}"),
        Provider::OpenCode => format!("OpenCode · {model}"),
    }
}

/// "Working", "Waiting for you", "Limited until 3:45 PM"...
pub fn state_label(state: BotState, limited_until: Option<&str>, zone: &TimeZone) -> String {
    match state {
        BotState::Working => "Working".to_owned(),
        BotState::Waiting => "Waiting for you".to_owned(),
        BotState::Paused => "Paused".to_owned(),
        BotState::Limited => match limited_until {
            Some(until) => format!("Limited until {}", clock(until, zone)),
            None => "Limited".to_owned(),
        },
        BotState::NeedsSetup => "Needs setup".to_owned(),
        BotState::Idle => "Idle".to_owned(),
    }
}

/// The thinking levels a provider's CLI takes (many-agents plan, task 4): Claude Code and Antigravity Low to Max,
/// Codex Low to Extra high, OpenCode none.
pub fn efforts_for(provider: Provider) -> &'static [Effort] {
    use Effort::{High, Low, Max, Medium, Xhigh};
    match provider {
        Provider::Claude | Provider::Antigravity => &[Low, Medium, High, Xhigh, Max],
        Provider::Codex => &[Low, Medium, High, Xhigh],
        Provider::OpenCode => &[],
    }
}

/// `effort` within what `provider` takes: the highest offered at or below it, else none.
pub fn clamp_effort(effort: Option<Effort>, provider: Provider) -> Option<Effort> {
    let effort = effort?;
    efforts_for(provider)
        .iter()
        .copied()
        .filter(|offered| *offered <= effort)
        .max()
}

/// "Default", "Low" … "Extra high", "Max".
pub fn effort_label(effort: Option<Effort>) -> &'static str {
    match effort {
        None => "Default",
        Some(Effort::Low) => "Low",
        Some(Effort::Medium) => "Medium",
        Some(Effort::High) => "High",
        Some(Effort::Xhigh) => "Extra high",
        Some(Effort::Max) => "Max",
    }
}

/// An agent's place in the turn line, first is 1; `None` when it isn't waiting.
pub fn line_place(line: &protocol::turns::TurnLine, bot_id: &str) -> Option<usize> {
    line.waiting
        .iter()
        .position(|waiting| waiting == bot_id)
        .map(|index| index + 1)
}

/// "Waiting for a turn (2nd in line)".
pub fn waiting_label(place: usize) -> String {
    let suffix = match (place % 10, place % 100) {
        (_, 11..=13) => "th",
        (1, _) => "st",
        (2, _) => "nd",
        (3, _) => "rd",
        _ => "th",
    };
    format!("Waiting for a turn ({place}{suffix} in line)")
}

/// What an idle agent waiting for its turn says instead of Idle; `None` otherwise.
pub fn waiting_words(bot: &Bot, line: Option<&protocol::turns::TurnLine>) -> Option<String> {
    (bot.state == BotState::Idle)
        .then_some(line)
        .flatten()
        .and_then(|line| line_place(line, &bot.id))
        .map(waiting_label)
}

/// The short state, for tight rows (the mention popover, the Agents overview's chips).
pub fn short_state(state: BotState) -> &'static str {
    match state {
        BotState::Idle => "Idle",
        BotState::Working => "Working",
        BotState::Waiting => "Waiting",
        BotState::Paused => "Paused",
        BotState::Limited => "Limited",
        BotState::NeedsSetup => "Needs setup",
    }
}

/// A daemon error as a sentence. The client's errors start with their code ("bad_params: ...").
pub fn error_text(error: &impl std::fmt::Display) -> String {
    let text = error.to_string();
    match text.split_once(": ") {
        Some((code, rest))
            if !code.is_empty() && code.bytes().all(|b| b.is_ascii_lowercase() || b == b'_') =>
        {
            rest.to_owned()
        }
        _ => text,
    }
}

/// What a setting says when the PC is too old for it. It names the Mac and nothing here checks the platform (a Windows
/// desktop paired to another PC gets the same errors), so the caller shows it only under `Chrome::Mac`.
pub const UPDATE_PC_FOR_SETTING: &str =
    "Update Tjommie on your PC to use this setting from your Mac.";

/// What 0.7.2 added to a call. An older PC refuses the two differently, so the caller says which it is making.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AddedIn072 {
    /// The method itself. An older PC answers `UnknownMethod` before it reads any params, so a `BadParams` here comes
    /// from a PC that has the method, and is about what was sent. This assumes a current PC never answers
    /// `UnknownMethod` for that method: one that also used it to turn a caller away would need a check of its own.
    Method,
    /// A parameter of an older method whose params schema in `protocol/manifest.json` is closed
    /// (`additionalProperties: false`): an older PC refuses the key as `BadParams`. A current PC answers that for any
    /// bad value too, so the caller must already have checked everything else it sends.
    ///
    /// Not for an open schema (`settings.set`, `devices.rename`): an older PC accepts the call and ignores the new key,
    /// so no error ever arrives. Compare the value it answers with instead.
    ClosedSchemaParameter,
}

/// Whether `code`, answering a call that uses `added`, means the PC needs updating. Never ask this of a call with
/// nothing new in it.
pub fn pc_needs_update(code: ErrorCode, added: AddedIn072) -> bool {
    match added {
        AddedIn072::Method => code == ErrorCode::UnknownMethod,
        AddedIn072::ClosedSchemaParameter => {
            matches!(code, ErrorCode::UnknownMethod | ErrorCode::BadParams)
        }
    }
}

/// The error of a call that uses `added` as a sentence: `update_sentence` ([`UPDATE_PC_FOR_SETTING`], or the caller's
/// own) when the PC needs updating ([`pc_needs_update`]), else [`error_text`].
pub fn pc_update_error_text(error: &RpcError, added: AddedIn072, update_sentence: &str) -> String {
    match error {
        RpcError::Daemon { code, .. } if pc_needs_update(*code, added) => {
            update_sentence.to_owned()
        }
        _ => error_text(error),
    }
}

#[cfg(test)]
mod tests {
    use client::CloseReason;

    use super::*;

    #[test]
    fn waiting_label_counts_places() {
        for (place, said) in [
            (1, "1st"),
            (2, "2nd"),
            (3, "3rd"),
            (4, "4th"),
            (11, "11th"),
            (12, "12th"),
            (13, "13th"),
            (21, "21st"),
            (22, "22nd"),
        ] {
            assert_eq!(
                waiting_label(place),
                format!("Waiting for a turn ({said} in line)")
            );
        }
        let line = protocol::turns::TurnLine {
            limit: 1,
            running: vec!["b1".into()],
            waiting: vec!["b3".into(), "b2".into()],
        };
        assert_eq!(line_place(&line, "b2"), Some(2));
        assert_eq!(line_place(&line, "b1"), None);
    }

    fn account(id: &str, label: &str) -> protocol::accounts::AccountInfo {
        serde_json::from_value(serde_json::json!({
            "id": id, "provider": "claude", "label": label, "kind": "subscription", "isDefault": true,
            "isFallback": false, "spendingCapUsd": null, "createdAt": "2026-12-01T00:00:00Z",
            "hasCredential": true, "setup": null, "limits": [], "signIn": null,
            "spending": { "knownUsd": 0.0, "unknownRows": 0, "capUsd": null, "blocked": false }
        }))
        .unwrap()
    }

    fn on_account(model: &str, account: &str, fallback: bool) -> Bot {
        let mut bot = bot("b1", "Lead dev");
        bot.model = model.into();
        bot.effective_account_id = Some(Some(account.into()));
        bot.using_fallback = Some(fallback);
        bot
    }

    #[test]
    fn pinned_models_have_short_labels() {
        assert_eq!(
            model_label(Provider::Claude, "claude-fable-5-2"),
            "Claude · Fable 5.2"
        );
        assert_eq!(
            model_label(Provider::Claude, "claude-opus-5-5"),
            "Claude · Opus 5.5"
        );
        assert_eq!(
            model_label(Provider::Claude, "claude-sonnet-5-5"),
            "Claude · Sonnet 5.5"
        );
        assert_eq!(
            model_label(Provider::Claude, "claude-haiku-5-5"),
            "Claude · Haiku 5.5"
        );
        // Any other id reads as typed.
        assert_eq!(
            model_label(Provider::Claude, "claude-opus-4-1"),
            "Claude · claude-opus-4-1"
        );
    }

    #[test]
    fn chip_shows_the_account() {
        let accounts = [account("a1", "Work account")];
        assert_eq!(
            chip_label(&on_account("opus", "a1", false), Some(&accounts)),
            "Claude · Work account · Opus (latest)"
        );
    }

    #[test]
    fn chip_marks_a_fallback() {
        let accounts = [account("a1", "Work account")];
        assert_eq!(
            chip_label(&on_account("opus", "a1", true), Some(&accounts)),
            "Claude · Work account (fallback) · Opus (latest)"
        );
    }

    #[test]
    fn chip_without_accounts_is_unchanged() {
        assert_eq!(
            chip_label(&on_account("opus", "a1", false), None),
            "Claude · Opus (latest)"
        );
        // An account the list doesn't hold (an older PC's) leaves it unchanged too.
        let accounts = [account("a2", "Other")];
        assert_eq!(
            chip_label(&on_account("opus", "a1", false), Some(&accounts)),
            "Claude · Opus (latest)"
        );
    }

    fn bot(id: &str, name: &str) -> Bot {
        serde_json::from_value(serde_json::json!({
            "id": id, "name": name, "color": "orange", "shape": "circle", "instructions": "",
            "provider": "claude", "model": "sonnet", "autonomy": "ask", "homeFolder": "C:/b",
            "projectFolder": null, "browser": false, "paused": false, "canMessage": [],
            "state": "idle", "setupReason": null, "limitedUntil": null, "createdAt": "2026-09-27T00:00:00Z"
        }))
        .unwrap()
    }

    #[test]
    fn names_bots_models_and_states_and_says_when_a_bot_is_gone() {
        let bots = [bot("b1", "Pnet apply")];
        assert_eq!(bot_name(&bots, "b1"), "Pnet apply");
        assert_eq!(bot_name(&bots, "gone"), "A deleted agent");
        assert_eq!(
            model_label(Provider::Claude, "sonnet"),
            "Claude · Sonnet (latest)"
        );
        assert_eq!(
            model_label(Provider::Codex, "gpt-6-astra"),
            "Codex · gpt-6-astra"
        );
        assert_eq!(
            state_label(
                BotState::Limited,
                Some("2026-09-27T15:45:00Z"),
                &TimeZone::UTC
            ),
            "Limited until 3:45 PM"
        );
        assert_eq!(
            state_label(BotState::Waiting, None, &TimeZone::UTC),
            "Waiting for you"
        );
        let refused = "bad_params: This agent's browser is off";
        assert_eq!(error_text(&refused), "This agent's browser is off");
        assert_eq!(
            error_text(&"busy: Scout is still working"),
            "Scout is still working"
        );
        assert_eq!(error_text(&"No code here"), "No code here");
    }

    /// Every error code, and whether it is how an older PC refuses a method added in 0.7.2, and a parameter added in
    /// 0.7.2 to a method with a closed params schema.
    const TOO_OLD: [(ErrorCode, bool, bool); 14] = [
        (ErrorCode::BadParams, false, true),
        (ErrorCode::NotFound, false, false),
        (ErrorCode::Busy, false, false),
        (ErrorCode::NameTaken, false, false),
        (ErrorCode::AlreadyAnswered, false, false),
        (ErrorCode::BadState, false, false),
        (ErrorCode::NotInstalled, false, false),
        (ErrorCode::NoAccount, false, false),
        (ErrorCode::UnknownMethod, true, true),
        (ErrorCode::Internal, false, false),
        (ErrorCode::Forbidden, false, false),
        (ErrorCode::Unavailable, false, false),
        (ErrorCode::Expired, false, false),
        (ErrorCode::Corrupt, false, false),
    ];

    const BOTH: [AddedIn072; 2] = [AddedIn072::Method, AddedIn072::ClosedSchemaParameter];

    fn refused(code: ErrorCode) -> RpcError {
        RpcError::Daemon {
            code,
            message: "The PC's own words".to_owned(),
        }
    }

    #[test]
    fn a_new_method_means_updating_the_pc_only_when_the_pc_does_not_know_it() {
        assert_eq!(TOO_OLD.map(|(code, ..)| code), ErrorCode::ALL);
        for (code, method, _) in TOO_OLD {
            assert_eq!(
                pc_needs_update(code, AddedIn072::Method),
                method,
                "{code:?}"
            );
        }
    }

    #[test]
    fn a_new_parameter_means_updating_the_pc_when_the_pc_refuses_it_or_the_method() {
        assert_eq!(TOO_OLD.map(|(code, ..)| code), ErrorCode::ALL);
        for (code, _, parameter) in TOO_OLD {
            assert_eq!(
                pc_needs_update(code, AddedIn072::ClosedSchemaParameter),
                parameter,
                "{code:?}"
            );
        }
    }

    #[test]
    fn a_newer_calls_error_says_to_update_the_pc_or_else_reads_as_any_error_does() {
        assert_eq!(
            UPDATE_PC_FOR_SETTING,
            "Update Tjommie on your PC to use this setting from your Mac."
        );
        let own = "Update Tjommie on your PC to add this Mac's Claude account.";
        for (code, method, parameter) in TOO_OLD {
            for (added, too_old) in BOTH.into_iter().zip([method, parameter]) {
                for sentence in [UPDATE_PC_FOR_SETTING, own] {
                    let expected = if too_old {
                        sentence
                    } else {
                        "The PC's own words"
                    };
                    assert_eq!(
                        pc_update_error_text(&refused(code), added, sentence),
                        expected,
                        "{code:?} {added:?}"
                    );
                }
            }
        }
    }

    #[test]
    fn an_error_the_pc_never_answered_with_does_not_blame_its_version() {
        let dropped = RpcError::Closed(CloseReason {
            code: 1006,
            reason: String::new(),
            opened: true,
        });
        // The client's own `BadParams`: the request never left this computer.
        let unsent = RpcError::BadParams("a map key must be a string".to_owned());
        let unread = RpcError::BadResult("missing field `id`".to_owned());
        for added in BOTH {
            let text = |error| pc_update_error_text(error, added, UPDATE_PC_FOR_SETTING);
            assert_eq!(text(&dropped), "WebSocket closed (code 1006, reason: none)");
            assert_eq!(
                text(&unsent),
                "Couldn't write the params: a map key must be a string"
            );
            assert_eq!(
                text(&unread),
                "Couldn't read the result: missing field `id`"
            );
        }
    }
}
