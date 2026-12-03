//! Port of `packages/ui/lib/labels.ts`: names and one-line descriptions of bots, models, states and errors. The
//! TypeScript `STATE_TEXT` (Tailwind class names) is a styling choice and is left to the screens (M5).

use client::RpcError;
use jiff::tz::TimeZone;
use protocol::ErrorCode;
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

/// "Claude · Sonnet (latest)", "Codex · gpt-6-astra".
pub fn model_label(provider: Provider, model: &str) -> String {
    match provider {
        Provider::Claude => {
            let name = match model {
                "sonnet" => "Sonnet (latest)",
                "opus" => "Opus (latest)",
                "haiku" => "Haiku (latest)",
                other => other,
            };
            format!("Claude · {name}")
        }
        Provider::Codex => format!("Codex · {model}"),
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

/// What a setting says when the PC is too old for it.
pub const UPDATE_PC_FOR_SETTING: &str =
    "Update Tjommie on your PC to use this setting from your Mac.";

/// Whether `code` is how a PC from before 0.7.2 answers what it is too old for: it doesn't know the method
/// (`UnknownMethod`), or it refuses the new parameter (`BadParams`). Only ever apply this to calls (methods or
/// parameters) added in 0.7.2: on an older call, `BadParams` is a real mistake with its own message.
pub fn pc_needs_update(code: ErrorCode) -> bool {
    matches!(code, ErrorCode::UnknownMethod | ErrorCode::BadParams)
}

/// The error of a call added in 0.7.2 as a sentence: `update_sentence` ([`UPDATE_PC_FOR_SETTING`], or the caller's own)
/// when the PC needs updating ([`pc_needs_update`], with its limit to 0.7.2 calls), else [`error_text`].
pub fn pc_update_error_text(error: &RpcError, update_sentence: &str) -> String {
    match error {
        RpcError::Daemon { code, .. } if pc_needs_update(*code) => update_sentence.to_owned(),
        _ => error_text(error),
    }
}

#[cfg(test)]
mod tests {
    use client::CloseReason;

    use super::*;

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

    /// Every error code, and whether it is how an older PC answers a call added in 0.7.2.
    const TOO_OLD: [(ErrorCode, bool); 14] = [
        (ErrorCode::BadParams, true),
        (ErrorCode::NotFound, false),
        (ErrorCode::Busy, false),
        (ErrorCode::NameTaken, false),
        (ErrorCode::AlreadyAnswered, false),
        (ErrorCode::BadState, false),
        (ErrorCode::NotInstalled, false),
        (ErrorCode::NoAccount, false),
        (ErrorCode::UnknownMethod, true),
        (ErrorCode::Internal, false),
        (ErrorCode::Forbidden, false),
        (ErrorCode::Unavailable, false),
        (ErrorCode::Expired, false),
        (ErrorCode::Corrupt, false),
    ];

    fn refused(code: ErrorCode) -> RpcError {
        RpcError::Daemon {
            code,
            message: "The PC's own words".to_owned(),
        }
    }

    #[test]
    fn only_an_unknown_method_or_a_refused_parameter_means_the_pc_needs_updating() {
        assert_eq!(TOO_OLD.map(|(code, _)| code), ErrorCode::ALL);
        for (code, too_old) in TOO_OLD {
            assert_eq!(pc_needs_update(code), too_old, "{code:?}");
        }
    }

    #[test]
    fn a_newer_calls_error_says_to_update_the_pc_or_else_reads_as_any_error_does() {
        assert_eq!(
            UPDATE_PC_FOR_SETTING,
            "Update Tjommie on your PC to use this setting from your Mac."
        );
        let own = "Update Tjommie on your PC to add this Mac's Claude account.";
        for (code, too_old) in TOO_OLD {
            for sentence in [UPDATE_PC_FOR_SETTING, own] {
                let expected = if too_old {
                    sentence
                } else {
                    "The PC's own words"
                };
                assert_eq!(
                    pc_update_error_text(&refused(code), sentence),
                    expected,
                    "{code:?}"
                );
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
        assert_eq!(
            pc_update_error_text(&dropped, UPDATE_PC_FOR_SETTING),
            "WebSocket closed (code 1006, reason: none)"
        );
        // The client's own `BadParams`: the request never left this computer.
        let unsent = RpcError::BadParams("a map key must be a string".to_owned());
        assert_eq!(
            pc_update_error_text(&unsent, UPDATE_PC_FOR_SETTING),
            "Couldn't write the params: a map key must be a string"
        );
        let unread = RpcError::BadResult("missing field `id`".to_owned());
        assert_eq!(
            pc_update_error_text(&unread, UPDATE_PC_FOR_SETTING),
            "Couldn't read the result: missing field `id`"
        );
    }
}
