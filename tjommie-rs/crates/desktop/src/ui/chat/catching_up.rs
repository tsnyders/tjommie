//! "Catching up on the conversation…": after this app hands a chat over to another agent, or changes an agent's provider
//! or account (a fresh session), the agent's chat says so until its next reply finishes. Kept while the app runs.

use std::collections::HashMap;

use gpui::{App, Global};

/// Each agent catching up, with the reply it had when it started.
#[derive(Default)]
struct CatchingUp(HashMap<String, Option<String>>);

impl Global for CatchingUp {}

pub const TEXT: &str = "Catching up on the conversation…";

/// `bot_id` starts catching up: until a reply newer than its last one finishes.
pub fn start(bot_id: &str, cx: &mut App) {
    let last = super::project_panel::last_reply(bot_id, cx);
    cx.default_global::<CatchingUp>()
        .0
        .insert(bot_id.to_owned(), last);
}

/// Whether `bot_id` is catching up.
pub fn is(bot_id: &str, cx: &App) -> bool {
    cx.try_global::<CatchingUp>()
        .is_some_and(|catching| catching.0.contains_key(bot_id))
}

/// Ends `bot_id`'s catching up once a newer reply has finished; whether it is still catching up.
pub fn follow(bot_id: &str, cx: &mut App) -> bool {
    let Some(started) = cx
        .try_global::<CatchingUp>()
        .and_then(|catching| catching.0.get(bot_id).cloned())
    else {
        return false;
    };
    let now = super::project_panel::last_reply(bot_id, cx);
    if now.is_some() && now != started {
        cx.default_global::<CatchingUp>().0.remove(bot_id);
        return false;
    }
    true
}
