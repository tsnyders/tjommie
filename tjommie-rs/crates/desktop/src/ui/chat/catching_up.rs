//! "Catching up on the conversation…": after this app hands a chat over to another agent, or changes an agent's provider
//! or account (a fresh session), the agent's chat says so until it answers. Kept while the app runs.
//!
//! "Answers" means a finished reply written after the switch: an older reply, such as one in history that loads when
//! the chat opens, doesn't end it.

use std::collections::HashMap;

use gpui::{App, Global};
use protocol::model::MessageStatus;

use crate::ui::store;

/// Each agent catching up, with when it started (`toISOString` form, as message times are).
#[derive(Default)]
struct CatchingUp(HashMap<String, String>);

impl Global for CatchingUp {}

pub const TEXT: &str = "Catching up on the conversation…";

fn now() -> String {
    jiff::Timestamp::now()
        .strftime("%Y-%m-%dT%H:%M:%S%.3fZ")
        .to_string()
}

/// `bot_id` starts catching up, until it finishes a reply written from now on.
pub fn start(bot_id: &str, cx: &mut App) {
    cx.default_global::<CatchingUp>()
        .0
        .insert(bot_id.to_owned(), now());
}

/// Whether `bot_id` is catching up.
pub fn is(bot_id: &str, cx: &App) -> bool {
    cx.try_global::<CatchingUp>()
        .is_some_and(|catching| catching.0.contains_key(bot_id))
}

/// Ends `bot_id`'s catching up once it has finished a reply written since it started; whether it is still catching up.
pub fn follow(bot_id: &str, cx: &mut App) -> bool {
    let Some(started) = cx
        .try_global::<CatchingUp>()
        .and_then(|catching| catching.0.get(bot_id).cloned())
    else {
        return false;
    };
    let answered = store::state(cx)
        .conversations
        .get(bot_id)
        .is_some_and(|conversation| {
            conversation.messages.iter().any(|message| {
                message.author == bot_id
                    && message.status == MessageStatus::Done
                    && message.created_at >= started
            })
        });
    if answered {
        cx.default_global::<CatchingUp>().0.remove(bot_id);
        return false;
    }
    true
}
