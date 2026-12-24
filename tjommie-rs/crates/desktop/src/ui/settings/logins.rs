//! Logins in Settings (Phase 3 plan T5.5; `settings/logins-section.tsx`; row 15). The selected host's saved-login
//! metadata, through the app's logins client (`ui::logins`): the vault's state with Refresh, Unlock on host and Lock
//! Logins; a new login for an agent, entered in the host's own native Logins window; and each saved login with Edit and
//! Delete on the host. Usernames and passwords never reach this screen. Another PC or connection starts again with a
//! new client, and cancels what the last one had pending.
//!
//! Left out: the cancel when the window is hidden (`visibilitychange`; a desktop window gets no such event here), and
//! the agents' pictures inside the agent menu (its rows have no picture; the button shows the chosen agent's).

use std::sync::Arc;

use gpui::{
    AnyElement, App, Context, Entity, FocusHandle, InteractiveElement as _, IntoElement,
    ParentElement as _, Role, SharedString, StatefulInteractiveElement as _, Styled as _, Window,
    div, px, svg,
};
use protocol::model::Bot;
use protocol::vault::{
    DeleteStatus, EntryStatus, EntryVersion, FillStatus, FinishStatus, LoginEntry, VaultEntry,
    VaultHostAction, VaultList, VaultState, VaultStatus,
};

use super::accounts::{pill, remote_mac};
use crate::guard::{guarded, guarded_async};
use crate::model::logins::{LOGINS_PROBLEM, LoginsError, VaultReply};
use crate::semantic::{SemanticDisabled as _, SemanticExt as _};
use crate::ui::fields::problem;
use crate::ui::logins::{self, AppLogins};
use crate::ui::primitives::avatar::BotAvatar;
use crate::ui::primitives::focus_handle;
use crate::ui::primitives::menu::{Menu, MenuItem};
use crate::ui::primitives::settings_row::SettingsRow;
use crate::ui::projects::line;
use crate::ui::store;
use crate::ui::style::{TypeExt as _, focus_ring, focus_visible, hsla, palette, r, theme};

const NOTE: &str = "Saved login metadata belongs to the selected host. Enter usernames and passwords only in its \
                    dedicated native Logins window; this screen never receives them.";
/// What Logins says on a Mac's own Tjommie: its vault needs the Windows worker account, which a Mac host doesn't have.
const MAC_HOST: &str = "Logins isn't available on a Mac yet.";
/// What a Mac paired with a PC says up front: where the vault's windows open (plan 0.7.S1).
const HOST_NOTICE: &str = "Unlocking, adding, editing or deleting a login opens a native window on the host PC's \
                           screen. That PC must be unlocked with Tjommie running.";
/// A paired Mac's `LOGINS_PROBLEM` for an action that needs the host's window: the daemon answers every failure alike
/// (a window nobody could see, no desktop to open it), so this names what to check.
const WINDOW_FAILED: &str = "The host PC didn't complete this in its Logins window. It may not have been able to show \
                             the window, or no one answered it in time. Make sure that PC is unlocked with Tjommie \
                             running, then try again. Any private browser remains private until its fields are cleared \
                             or it is closed.";
/// A paired Mac's answer when the host reports its window cancelled, which it also does for one nobody answered in
/// time. The Mac's own Cancel says "Cancelled." without asking the host.
const WINDOW_UNANSWERED: &str = "Nothing changed. The Logins window on the host PC was cancelled or wasn't answered in \
                                 time. That PC must be unlocked with Tjommie running.";
/// The most saved logins a list may hold (`LoginEntry.array().max(1000)`).
const MOST: usize = 1000;

/// One host's Logins (`HostLogins`): its client, what it last read, and what's under way.
struct HostLogins {
    client: Arc<AppLogins>,
    status: Option<VaultStatus>,
    entries: Vec<LoginEntry>,
    /// The agent chosen for a new login.
    bot: Option<String>,
    busy: bool,
    note: Option<String>,
    failed: bool,
    /// The failure was an action's that needed the host's window, on a paired Mac (`WINDOW_FAILED`).
    window_failed: bool,
    /// Goes up with each action and cancel: an answer for an older one changes nothing.
    revision: u64,
    /// Goes up with each read: only the newest read's answer shows.
    reads: u64,
}

impl HostLogins {
    fn new(cx: &mut Context<Self>) -> Self {
        let client = logins::create(cx);
        // Leaving this host or connection cancels what was pending with it.
        cx.on_release(|logins, cx| {
            guarded("cancel the host's pending logins", || {
                let client = Arc::clone(&logins.client);
                cx.spawn(async move |_| {
                    guarded_async("cancel the host's pending logins", async move {
                        client.cancel().await
                    })
                    .await;
                })
                .detach();
            });
        })
        .detach();
        let mut logins = HostLogins {
            client,
            status: None,
            entries: Vec::new(),
            bot: None,
            busy: false,
            note: None,
            failed: false,
            window_failed: false,
            revision: 0,
            reads: 0,
        };
        logins.refresh(cx);
        logins
    }

    /// `refresh`: the status and the list together, shown only if nothing newer started meanwhile.
    fn refresh(&mut self, cx: &mut Context<Self>) {
        self.reads += 1;
        let (expected, read, client) = (self.revision, self.reads, Arc::clone(&self.client));
        cx.spawn(async move |this, cx| {
            guarded_async("read the host's logins", async move {
                let both = futures::join!(
                    client.send(VaultHostAction::Status),
                    client.send(VaultHostAction::List(VaultList { bot_id: None }))
                );
                let current = client.current();
                let _ = this.update(cx, |logins, cx| {
                    if logins.revision != expected || logins.reads != read {
                        return;
                    }
                    match both {
                        (Ok(VaultReply::Status(status)), Ok(VaultReply::List(entries)))
                            if entries.len() <= MOST =>
                        {
                            if current {
                                logins.status = Some(status);
                                logins.entries = entries;
                                logins.failed = false;
                            }
                        }
                        _ => {
                            logins.failed = true;
                            logins.window_failed = false;
                        }
                    }
                    cx.notify();
                });
            })
            .await;
        })
        .detach();
    }

    /// `run`: an action on the host, which may open its trusted Logins window; the list is read again after.
    fn run(&mut self, action: VaultHostAction, cx: &mut Context<Self>) {
        self.revision += 1;
        let (expected, client) = (self.revision, Arc::clone(&self.client));
        self.busy = true;
        self.failed = false;
        let unlock = matches!(action, VaultHostAction::Unlock);
        let on_host_screen = remote_mac(cx)
            && matches!(
                action,
                VaultHostAction::Unlock | VaultHostAction::Entry(_) | VaultHostAction::Delete(_)
            );
        let waiting = if matches!(action, VaultHostAction::Lock) {
            "Locking Logins…"
        } else {
            "Continue in Tjommie's trusted Logins window on the host."
        };
        self.note = Some(waiting.to_owned());
        let done = match action {
            VaultHostAction::Entry(_) => "Login saved on the host.",
            VaultHostAction::Delete(_) => {
                "Deletion confirmed. Any pending protected-storage cleanup is shown below."
            }
            _ => "Logins updated.",
        };
        cx.notify();
        cx.spawn(async move |this, cx| {
            guarded_async("run a logins action", async move {
                let reply = client.send(action).await;
                let current = client.current();
                let _ = this.update(cx, |logins, cx| {
                    if !current || logins.revision != expected {
                        return;
                    }
                    logins.busy = false;
                    match reply {
                        Ok(reply) => {
                            let said = if on_host_screen && left_undone(unlock, &reply) {
                                WINDOW_UNANSWERED
                            } else if cancelled(&reply) {
                                "Cancelled."
                            } else {
                                done
                            };
                            logins.note = Some(said.to_owned());
                            logins.refresh(cx);
                        }
                        Err(LoginsError::Cancelled) => logins.note = Some("Cancelled.".to_owned()),
                        Err(LoginsError::Problem) => {
                            logins.failed = true;
                            logins.window_failed = on_host_screen;
                            logins.note = None;
                        }
                    }
                    cx.notify();
                });
            })
            .await;
        })
        .detach();
    }

    /// `cancel`: stops waiting at once, and asks the host to cancel what it has open.
    fn cancel(&mut self, cx: &mut Context<Self>) {
        self.revision += 1;
        self.busy = false;
        self.note = Some("Cancelled.".to_owned());
        cx.notify();
        let client = Arc::clone(&self.client);
        cx.spawn(async move |_, _| {
            guarded_async(
                "cancel a logins action",
                async move { client.cancel().await },
            )
            .await;
        })
        .detach();
    }
}

/// Whether the host answered that the person cancelled (`result.status === "cancelled"`).
fn cancelled(reply: &VaultReply) -> bool {
    match reply {
        VaultReply::Entry(result) => result.status == EntryStatus::Cancelled,
        VaultReply::Delete(result) => result.status == DeleteStatus::Cancelled,
        VaultReply::Fill(result) => result.status == FillStatus::Cancelled,
        VaultReply::Finish(result) => result.status == FinishStatus::Cancelled,
        VaultReply::Status(_) | VaultReply::List(_) | VaultReply::Done => false,
    }
}

/// Whether a window action's answer changed nothing: cancelled, or an unlock that left Logins locked.
fn left_undone(unlock: bool, reply: &VaultReply) -> bool {
    cancelled(reply)
        || (unlock
            && matches!(reply, VaultReply::Status(status) if status.state == VaultState::Locked))
}

/// The paired Mac's notice above the vault (`HOST_NOTICE`).
fn host_notice(cx: &App) -> AnyElement {
    let theme = theme(cx);
    let colors = palette(cx);
    super::card(cx)
        .py(r(theme.space.s12))
        .semantic("settings.logins.host_notice", Role::Note)
        .aria_label(HOST_NOTICE)
        .child(
            div()
                .flex()
                .items_center()
                .gap(r(theme.space.s10))
                .type_style(&theme.typography.desktop.small)
                .text_color(hsla(colors.text.primary))
                .child(
                    svg()
                        .path("icons/i/175/info.svg")
                        .size(r(15.))
                        .flex_none()
                        .text_color(hsla(colors.text.primary)),
                )
                .child(div().flex_1().min_w_0().child(HOST_NOTICE)),
        )
        .into_any_element()
}

fn state_word(state: VaultState) -> &'static str {
    match state {
        VaultState::Locked => "locked",
        VaultState::Unlocked => "unlocked",
        VaultState::Unavailable => "unavailable",
    }
}

/// A settings row the tests and Windows read by `id`: its title and note, and its buttons.
fn row(
    id: impl Into<SharedString>,
    title: String,
    note: String,
    control: Option<AnyElement>,
    ruled: bool,
) -> AnyElement {
    let spoken = format!("{title}. {note}");
    let row = SettingsRow::new(title).description(note);
    let row = if ruled { row.ruled() } else { row };
    // The buttons go under the text, not beside it: beside it they leave the message a few letters a line.
    div()
        .semantic(id, Role::Group)
        .aria_label(spoken)
        .child(row)
        .children(control.map(|control| div().pb(px(14.)).child(control)))
        .into_any_element()
}

/// A button that runs `action` on the host.
fn act(
    logins: &Entity<HostLogins>,
    action: VaultHostAction,
) -> impl Fn(&mut Window, &mut App) + 'static {
    let logins = logins.clone();
    move |_, cx| {
        let action = action.clone();
        logins.update(cx, |logins, cx| logins.run(action, cx));
    }
}

/// The agent for a new login (`Agent for new login`): the chosen agent's picture and name, or Choose agent.
fn agent_trigger(
    open: bool,
    chosen: Option<&Bot>,
    focus: Option<&FocusHandle>,
    window: &Window,
    cx: &App,
) -> AnyElement {
    let theme = theme(cx);
    let colors = palette(cx);
    let ring = focus.is_some_and(|focus| focus_visible(focus, window));
    let trigger = div()
        .semantic("settings.logins.agent", Role::Button)
        .aria_label(if focus.is_some() {
            "Agent for new login"
        } else {
            "Agent for new login, unavailable"
        })
        .semantic_disabled(focus.is_none())
        .aria_expanded(open)
        .relative()
        .min_w_0()
        .h(r(36.))
        .flex()
        .items_center()
        .gap(r(theme.space.s6))
        .px(r(theme.space.s14))
        .rounded_full()
        .bg(hsla(colors.surface.sunk))
        .type_style(&theme.typography.desktop.button)
        .text_color(hsla(colors.text.primary))
        .children(chosen.map(|bot| BotAvatar::new(bot.color, bot.shape, 18.)))
        .child(
            div()
                .min_w_0()
                .truncate()
                .child(chosen.map_or_else(|| "Choose agent".to_owned(), |bot| bot.name.clone())),
        )
        .child(
            svg()
                .path("icons/i/175/chevron-down.svg")
                .size(r(14.))
                .flex_none()
                .text_color(hsla(colors.icon.base)),
        )
        .children(ring.then(|| focus_ring(theme.radius.pill, cx)));
    match focus {
        Some(focus) => trigger
            .track_focus(focus)
            .cursor_pointer()
            .into_any_element(),
        None => trigger.opacity(0.38).into_any_element(),
    }
}

pub(super) fn section(window: &mut Window, cx: &mut App) -> AnyElement {
    // The host decides, not this app's platform: a Mac paired with a PC keeps every control.
    if crate::ui::this_mac::this_mac(cx) {
        return super::frame("logins", "Logins", MAC_HOST, cx).into_any_element();
    }
    let now = store::state(cx);
    let key = format!(
        "settings.logins.{}.{:?}",
        now.host.clone().unwrap_or_default(),
        now.connection
    );
    let logins = window.use_keyed_state(SharedString::from(key), cx, |_, cx| HostLogins::new(cx));
    let agent = focus_handle("settings.logins.agent", window, cx);
    let cx = &*cx;
    let theme = theme(cx);
    let bots = store::state(cx).bots.clone();
    let host = logins.read(cx);
    let state = host.status.as_ref().map(|status| status.state);
    let (locked, unlocked) = (
        state == Some(VaultState::Locked),
        state == Some(VaultState::Unlocked),
    );
    let free = !host.busy;

    let title = match (&host.status, host.failed) {
        (Some(status), _) => format!("Logins {}", state_word(status.state)),
        (None, true) => "Logins unavailable".to_owned(),
        (None, false) => "Checking Logins…".to_owned(),
    };
    let note = host
        .status
        .as_ref()
        .and_then(|status| status.reason.clone())
        .unwrap_or_else(|| {
            "The host asks for confirmation before unlock, entry changes or filling a login."
                .to_owned()
        });
    let refresh = {
        let logins = logins.clone();
        move |_: &mut Window, cx: &mut App| logins.update(cx, |logins, cx| logins.refresh(cx))
    };
    let controls = div()
        .flex()
        .flex_wrap()
        .gap(r(theme.space.s8))
        .child(pill(
            "settings.logins.refresh".to_owned(),
            "Refresh",
            false,
            free,
            refresh,
        ))
        .child(pill(
            "settings.logins.unlock".to_owned(),
            "Unlock on host",
            false,
            free && locked,
            act(&logins, VaultHostAction::Unlock),
        ))
        .child(pill(
            "settings.logins.lock".to_owned(),
            "Lock Logins",
            false,
            host.client.current(),
            act(&logins, VaultHostAction::Lock),
        ));
    let pending = host
        .status
        .as_ref()
        .map_or(0, |status| status.pending_deletes);
    let state_card = super::card(cx).child(row("settings.logins.state", title, note, Some(controls.into_any_element()), false)).children(
        (pending > 0).then(|| {
            let plural = if pending == 1 { "" } else { "s" };
            row(
                "settings.logins.pending",
                format!("{pending} protected-storage deletion{plural} pending"),
                "Cleanup is retried by the host. An entry removed from this list is not proof that its OS record was deleted."
                    .to_owned(),
                None,
                true,
            )
        }),
    );

    let chosen = host
        .bot
        .as_ref()
        .and_then(|id| bots.iter().find(|bot| &bot.id == id))
        .cloned();
    let agent_menu = if free && !bots.is_empty() {
        let shown = chosen.clone();
        let menu = Menu::new("settings.logins.agent_menu", move |open, window, cx| {
            agent_trigger(open, shown.as_ref(), Some(&agent), window, cx)
        })
        .anchor(gpui::Anchor::TopRight)
        .offset(px(6.));
        bots.iter()
            .fold(menu, |menu, bot| {
                let (logins, id) = (logins.clone(), bot.id.clone());
                let checked = host.bot.as_deref() == Some(bot.id.as_str());
                menu.item(
                    MenuItem::new(
                        format!("settings.logins.agent.{}", bot.id),
                        bot.name.clone(),
                        move |_, cx| {
                            logins.update(cx, |logins, cx| {
                                logins.bot = Some(id.clone());
                                cx.notify();
                            });
                        },
                    )
                    .checked(checked),
                )
            })
            .into_any_element()
    } else {
        agent_trigger(false, chosen.as_ref(), None, window, cx)
    };
    let new_login = match host.bot.clone() {
        Some(bot_id) => {
            let action = VaultHostAction::Entry(VaultEntry {
                bot_id,
                id: None,
                revision: None,
            });
            pill(
                "settings.logins.new".to_owned(),
                "New login on host",
                true,
                free && unlocked,
                act(&logins, action),
            )
        }
        None => pill(
            "settings.logins.new".to_owned(),
            "New login on host",
            true,
            false,
            |_, _| {},
        ),
    };
    let new_card = super::card(cx).child(row(
        "settings.logins.new_row",
        "New saved login".to_owned(),
        "Choose its agent, then enter its name, exact HTTPS origin and secret in the host's native window.".to_owned(),
        Some(div().flex().flex_wrap().gap(r(theme.space.s8)).child(agent_menu).child(new_login).into_any_element()),
        false,
    ));

    let rows: Vec<AnyElement> = if host.entries.is_empty() {
        let none = "Refresh after the host has saved an entry.".to_owned();
        vec![row(
            "settings.logins.none",
            "No saved login metadata".to_owned(),
            none,
            None,
            false,
        )]
    } else {
        host.entries
            .iter()
            .enumerate()
            .map(|(index, entry)| {
                let agent = bots
                    .iter()
                    .find(|bot| bot.id == entry.bot_id)
                    .map_or("Missing agent", |bot| bot.name.as_str());
                let edit = VaultHostAction::Entry(VaultEntry {
                    bot_id: entry.bot_id.clone(),
                    id: Some(entry.id.clone()),
                    revision: Some(entry.revision),
                });
                let delete = VaultHostAction::Delete(EntryVersion {
                    id: entry.id.clone(),
                    revision: entry.revision,
                });
                let controls = div()
                    .flex()
                    .flex_wrap()
                    .gap(r(theme.space.s8))
                    .child(pill(
                        format!("settings.logins.{}.edit", entry.id),
                        "Edit on host",
                        false,
                        free && unlocked,
                        act(&logins, edit),
                    ))
                    .child(pill(
                        format!("settings.logins.{}.delete", entry.id),
                        "Delete on host",
                        false,
                        free,
                        act(&logins, delete),
                    ));
                let note = format!("{} · {agent}", entry.origin.as_str());
                row(
                    format!("settings.logins.{}", entry.id),
                    entry.name.clone(),
                    note,
                    Some(controls.into_any_element()),
                    index > 0,
                )
            })
            .collect()
    };

    let cancel = {
        let logins = logins.clone();
        move |_: &mut Window, cx: &mut App| logins.update(cx, |logins, cx| logins.cancel(cx))
    };
    super::frame("logins", "Logins", NOTE, cx)
        .children(remote_mac(cx).then(|| host_notice(cx)))
        .child(state_card)
        .child(new_card)
        .child(super::card(cx).children(rows))
        .children(host.busy.then(|| {
            div().mt(r(theme.space.s12)).child(pill(
                "settings.logins.cancel".to_owned(),
                "Cancel host interaction",
                false,
                true,
                cancel,
            ))
        }))
        .children(host.note.clone().map(|note| {
            div()
                .mt(r(theme.space.s12))
                .child(line("settings.logins.note", Role::Status, note, cx))
        }))
        .children(host.failed.then(|| {
            let said = if host.window_failed {
                WINDOW_FAILED
            } else {
                LOGINS_PROBLEM
            };
            problem("settings.logins.problem", said, cx)
        }))
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use gpui::{TestAppContext, VisualTestContext};
    use protocol::model::BotState;
    use protocol::wire::method;
    use serde_json::{Value, json};

    use crate::model::logins::LOGINS_PROBLEM;
    use crate::model::state::AppState;
    use crate::model::testing::FakeRpc;
    use crate::ui::shell::Chrome;
    use crate::ui::shell::route::{Route, Section};
    use crate::ui::testing::{app, bot, click, draw, node, state, text};

    const ENTRY_ID: &str = "41f8bac7-358c-48cf-9f48-a3a358804da6";

    /// logins-section.test.tsx's saved login: metadata only.
    fn entry() -> Value {
        json!({ "id": ENTRY_ID, "name": "Synthetic login", "botId": "one", "origin": "https://example.com", "revision": 3,
                "createdAt": "2026-11-03T00:00:00Z", "updatedAt": "2026-11-03T00:00:00Z" })
    }

    /// The host's vault, unlocked, with the one login; an entry is saved as asked.
    fn vault() -> FakeRpc {
        let unlocked = json!({ "state": "unlocked", "reason": null, "pendingDeletes": 0 });
        FakeRpc::new()
            .on::<method::VaultStatus>(move |_| {
                Ok(serde_json::from_value(unlocked.clone()).unwrap())
            })
            .on::<method::VaultList>(|_| Ok(vec![serde_json::from_value(entry()).unwrap()]))
            .on::<method::VaultEntry>(|_| {
                Ok(serde_json::from_value(json!({ "status": "saved", "entry": entry() })).unwrap())
            })
    }

    /// On a selected PC, with agent `one`, Writer.
    fn on_host() -> AppState {
        AppState {
            host: Some("selected-host".into()),
            ..state(vec![bot("one", "Writer", BotState::Idle)], vec![], vec![])
        }
    }

    fn calls(rpc: &FakeRpc, method: &str) -> Vec<Value> {
        rpc.calls()
            .into_iter()
            .filter(|(name, _)| *name == method)
            .map(|(_, params)| params)
            .collect()
    }

    /// logins-section.test.tsx: "shows metadata and invokes native host entry without ordinary secret inputs".
    #[gpui::test]
    fn shows_metadata_and_asks_the_host_for_its_entry_window(cx: &mut TestAppContext) {
        let (cx, calls_made) = app(cx, Route::Settings(Section::Logins), on_host(), vault());
        draw(cx);
        assert!(text("settings.logins.state").starts_with("Logins unlocked."));
        assert_eq!(
            text("settings.logins.41f8bac7-358c-48cf-9f48-a3a358804da6"),
            "Synthetic login. https://example.com · Writer"
        );
        assert!(
            crate::test_driver::nodes()
                .iter()
                .all(|node| node.role != "TextInput"),
            "nothing secret is typed here"
        );
        click(cx, "settings.logins.agent");
        click(cx, "settings.logins.agent.one");
        click(cx, "settings.logins.new");
        draw(cx);
        assert_eq!(
            calls(&calls_made, "vault.entry"),
            [json!({ "botId": "one" })]
        );
        assert_eq!(text("settings.logins.note"), "Login saved on the host.");
        click(
            cx,
            "settings.logins.41f8bac7-358c-48cf-9f48-a3a358804da6.edit",
        );
        draw(cx);
        let edits = calls(&calls_made, "vault.entry");
        assert_eq!(
            edits.get(1),
            Some(&json!({ "botId": "one", "id": ENTRY_ID, "revision": 3 }))
        );
    }

    /// When the host's vault can't be asked (no vault host answers), it says so and why, and guesses no state.
    #[gpui::test]
    fn says_logins_are_unavailable_when_the_host_cannot_be_asked(cx: &mut TestAppContext) {
        let (cx, _) = app(
            cx,
            Route::Settings(Section::Logins),
            on_host(),
            FakeRpc::new(),
        );
        draw(cx);
        assert!(text("settings.logins.state").starts_with("Logins unavailable."));
        assert_eq!(text("settings.logins.problem"), LOGINS_PROBLEM);
        assert!(node("settings.logins.unlock").is_some());
    }

    const HOST_NOTICE: &str = "Unlocking, adding, editing or deleting a login opens a native window on the host PC's \
                               screen. That PC must be unlocked with Tjommie running.";
    const WINDOW_FAILED: &str = "The host PC didn't complete this in its Logins window. It may not have been able to \
                                 show the window, or no one answered it in time. Make sure that PC is unlocked with \
                                 Tjommie running, then try again. Any private browser remains private until its \
                                 fields are cleared or it is closed.";
    const WINDOW_UNANSWERED: &str = "Nothing changed. The Logins window on the host PC was cancelled or wasn't \
                                     answered in time. That PC must be unlocked with Tjommie running.";
    const EDIT: &str = "settings.logins.41f8bac7-358c-48cf-9f48-a3a358804da6.edit";
    const DELETE: &str = "settings.logins.41f8bac7-358c-48cf-9f48-a3a358804da6.delete";

    fn status(state: &'static str) -> protocol::vault::VaultStatus {
        serde_json::from_value(json!({ "state": state, "reason": null, "pendingDeletes": 0 }))
            .unwrap()
    }

    /// A vault in `state` with the one login, where every action the host takes succeeds.
    fn answering(state: &'static str) -> FakeRpc {
        FakeRpc::new()
            .on::<method::VaultStatus>(move |_| Ok(status(state)))
            .on::<method::VaultList>(|_| Ok(vec![serde_json::from_value(entry()).unwrap()]))
            .on::<method::VaultUnlock>(|_| Ok(status("unlocked")))
            .on::<method::VaultLock>(|_| Ok(status("locked")))
            .on::<method::VaultEntry>(|_| {
                Ok(serde_json::from_value(json!({ "status": "saved", "entry": entry() })).unwrap())
            })
            .on::<method::VaultDelete>(|_| {
                Ok(serde_json::from_value(json!({ "status": "deleted" })).unwrap())
            })
    }

    fn refused<T>() -> Result<T, client::RpcError> {
        Err(client::RpcError::Daemon {
            code: protocol::ErrorCode::BadState,
            message: "Logins could not complete the request safely.".into(),
        })
    }

    /// A vault whose every action fails, as the daemon answers when the host's window times out or can't be reached.
    fn refusing(state: &'static str) -> FakeRpc {
        answering(state)
            .on::<method::VaultUnlock>(|_| refused())
            .on::<method::VaultLock>(|_| refused())
            .on::<method::VaultEntry>(|_| refused())
            .on::<method::VaultDelete>(|_| refused())
    }

    /// A vault whose window the host reports as cancelled: what it answers after 120 s with nobody at the window.
    fn cancelling(state: &'static str) -> FakeRpc {
        answering(state)
            .on::<method::VaultUnlock>(|_| Ok(status("locked")))
            .on::<method::VaultEntry>(|_| {
                Ok(
                    serde_json::from_value(json!({ "status": "cancelled", "entry": null }))
                        .unwrap(),
                )
            })
            .on::<method::VaultDelete>(|_| {
                Ok(serde_json::from_value(json!({ "status": "cancelled" })).unwrap())
            })
    }

    fn open(
        cx: &mut TestAppContext,
        chrome: Chrome,
        state: AppState,
        rpc: FakeRpc,
    ) -> (&mut VisualTestContext, Arc<FakeRpc>) {
        cx.update(|cx| cx.set_global(chrome));
        app(cx, Route::Settings(Section::Logins), state, rpc)
    }

    fn on_this_computer() -> AppState {
        AppState {
            host: None,
            ..on_host()
        }
    }

    fn enabled(id: &str) -> bool {
        node(id)
            .unwrap_or_else(|| panic!("{id} is not on screen"))
            .enabled
    }

    fn choose_agent(cx: &mut VisualTestContext) {
        click(cx, "settings.logins.agent");
        click(cx, "settings.logins.agent.one");
    }

    /// Presses `id` and draws, without running what the press started: the action is still waiting for the host.
    fn press_and_wait(cx: &mut VisualTestContext, id: &'static str) {
        let position = cx.debug_bounds(id).unwrap().center();
        cx.update(|window, cx| {
            let (button, modifiers) = (gpui::MouseButton::Left, gpui::Modifiers::default());
            for event in [
                gpui::PlatformInput::MouseMove(gpui::MouseMoveEvent {
                    position,
                    pressed_button: None,
                    modifiers,
                }),
                gpui::PlatformInput::MouseDown(gpui::MouseDownEvent {
                    button,
                    position,
                    modifiers,
                    click_count: 1,
                    first_mouse: false,
                }),
                gpui::PlatformInput::MouseUp(gpui::MouseUpEvent {
                    button,
                    position,
                    modifiers,
                    click_count: 1,
                }),
            ] {
                window.dispatch_event(event, cx);
            }
            window.draw(cx).clear(cx);
        });
    }

    /// Plan 0.7.S1 (Q1 = Option C): on a Mac paired with a PC, Logins says its windows open on that PC's screen, and
    /// every action stays available under the same conditions as before.
    #[gpui::test]
    fn a_mac_remote_says_windows_open_on_the_host_and_keeps_every_action(cx: &mut TestAppContext) {
        let (cx, calls_made) = open(cx, Chrome::Mac, on_host(), answering("unlocked"));
        draw(cx);
        assert_eq!(text("settings.logins.host_notice"), HOST_NOTICE);
        assert!(enabled("settings.logins.refresh"));
        assert!(!enabled("settings.logins.unlock"), "already unlocked");
        assert!(enabled("settings.logins.lock"));
        assert!(!enabled("settings.logins.new"), "no agent chosen yet");
        assert!(enabled(EDIT));
        assert!(enabled(DELETE));
        choose_agent(cx);
        assert!(enabled("settings.logins.new"));
        let reads = calls(&calls_made, "vault.status").len();
        click(cx, "settings.logins.refresh");
        assert_eq!(calls(&calls_made, "vault.status").len(), reads + 1);
        for (id, method) in [
            ("settings.logins.new", "vault.entry"),
            (EDIT, "vault.entry"),
            (DELETE, "vault.delete"),
            ("settings.logins.lock", "vault.lock"),
        ] {
            let before = calls(&calls_made, method).len();
            click(cx, id);
            draw(cx);
            assert_eq!(calls(&calls_made, method).len(), before + 1, "{id}");
        }
        assert!(node("settings.logins.cancel").is_none());
        press_and_wait(cx, DELETE);
        assert!(enabled("settings.logins.cancel"));
        press_and_wait(cx, "settings.logins.cancel");
        assert_eq!(text("settings.logins.note"), "Cancelled.");
        draw(cx);
        // The cancelled action's late answer changes nothing.
        assert_eq!(text("settings.logins.note"), "Cancelled.");
        assert!(node("settings.logins.cancel").is_none());
    }

    /// A Mac's Settings window is at least 720 pt wide (`window.rs`): there the buttons sit under the message, not
    /// beside it, so the message keeps the card's width, and every button stays inside the row.
    #[gpui::test]
    fn the_state_row_stacks_its_buttons_under_the_message(cx: &mut TestAppContext) {
        let (cx, _) = open(cx, Chrome::Mac, on_host(), answering("unlocked"));
        cx.update(|_, cx| {
            crate::ui::settings::window::init(cx);
            crate::ui::settings::window::open_or_focus(Route::Settings(Section::Logins), cx);
        });
        for width in [720., 800., 960.] {
            let handle = cx.update(|_, cx| cx.windows().last().copied().expect("Settings window"));
            cx.simulate_window_resize(handle, gpui::size(gpui::px(width), gpui::px(680.)));
            crate::ui::settings::window::draw_window(cx);
            crate::ui::testing::draw(cx);
            crate::ui::settings::window::draw_window(cx);
            let row = node("settings.logins.state").expect("state row").bounds;
            let refresh = node("settings.logins.refresh").expect("refresh").bounds;
            let lock = node("settings.logins.lock").expect("lock").bounds;
            assert!(
                (refresh.x - row.x).abs() < 1. && refresh.y >= row.y + 60.,
                "{width}: Refresh starts the line under the message: {refresh:?} in {row:?}"
            );
            assert!(
                lock.x + lock.width <= row.x + row.width + 0.5,
                "{width}: the last button is inside the row: {lock:?} in {row:?}"
            );
        }
    }

    /// On a locked vault the Mac can still ask the host to unlock or delete; New and Edit wait for the unlock.
    #[gpui::test]
    fn a_mac_remote_asks_a_locked_host_to_unlock(cx: &mut TestAppContext) {
        let (cx, calls_made) = open(cx, Chrome::Mac, on_host(), answering("locked"));
        draw(cx);
        assert_eq!(text("settings.logins.host_notice"), HOST_NOTICE);
        choose_agent(cx);
        assert!(enabled("settings.logins.unlock"));
        assert!(enabled(DELETE));
        assert!(!enabled("settings.logins.new"));
        assert!(!enabled(EDIT));
        click(cx, "settings.logins.unlock");
        draw(cx);
        assert_eq!(calls(&calls_made, "vault.unlock").len(), 1);
        assert_eq!(text("settings.logins.note"), "Logins updated.");
    }

    /// The notice is the paired Mac's alone: Windows paired with another PC, and a Mac's own Tjommie, draw none.
    #[gpui::test]
    fn a_windows_client_has_no_host_notice(cx: &mut TestAppContext) {
        let (cx, _) = open(cx, Chrome::Windows, on_host(), answering("unlocked"));
        draw(cx);
        assert!(node("settings.logins.refresh").is_some());
        assert!(node("settings.logins.host_notice").is_none());
    }

    #[gpui::test]
    fn a_macs_own_logins_say_they_are_not_available_yet(cx: &mut TestAppContext) {
        let (cx, calls_made) = open(cx, Chrome::Mac, on_this_computer(), answering("unlocked"));
        draw(cx);
        assert!(super::MAC_HOST == "Logins isn't available on a Mac yet.");
        assert_eq!(
            crate::test_driver::nodes()
                .iter()
                .filter(|node| node.id.starts_with("settings.logins."))
                .map(|node| node.id.as_str())
                .collect::<Vec<_>>(),
            ["settings.logins.title"],
            "a heading and no controls, notice or Windows words"
        );
        assert!(
            calls(&calls_made, "vault.status").is_empty(),
            "nothing to ask a Mac host"
        );
    }

    /// The host decides: a Windows app on its own PC, and a Mac paired with a PC, keep the page.
    #[gpui::test]
    fn windows_hosts_keep_logins_whatever_the_app_is(cx: &mut TestAppContext) {
        for (chrome, state) in [
            (Chrome::Windows, on_this_computer()),
            (Chrome::Mac, on_host()),
        ] {
            let (cx, _) = open(cx, chrome, state, answering("unlocked"));
            draw(cx);
            assert!(node("settings.logins.refresh").is_some(), "{chrome:?}");
            assert!(node("settings.logins.host_notice").is_some() == (chrome == Chrome::Mac));
        }
    }

    /// Plan 0.7.S1's locked-PC risk: when the host can't complete a window action, the Mac says what to check.
    #[gpui::test]
    fn a_mac_remote_says_what_to_check_when_a_host_window_fails(cx: &mut TestAppContext) {
        let (cx, _) = open(cx, Chrome::Mac, on_host(), refusing("unlocked"));
        draw(cx);
        choose_agent(cx);
        for id in ["settings.logins.new", EDIT, DELETE] {
            click(cx, id);
            draw(cx);
            assert_eq!(text("settings.logins.problem"), WINDOW_FAILED, "{id}");
        }
        // Lock opens no window: its failure keeps the general sentence, and so does a failed read after it.
        click(cx, "settings.logins.lock");
        draw(cx);
        assert_eq!(text("settings.logins.problem"), LOGINS_PROBLEM);
    }

    #[gpui::test]
    fn a_mac_remote_says_what_to_check_when_an_unlock_fails(cx: &mut TestAppContext) {
        let (cx, _) = open(cx, Chrome::Mac, on_host(), refusing("locked"));
        draw(cx);
        click(cx, "settings.logins.unlock");
        draw(cx);
        assert_eq!(text("settings.logins.problem"), WINDOW_FAILED);
    }

    /// A failed read after a failed window action is a read's failure, not the window's.
    #[gpui::test]
    fn a_mac_remotes_failed_read_does_not_blame_the_window(cx: &mut TestAppContext) {
        let mut reads = 0;
        let rpc = refusing("unlocked").on::<method::VaultStatus>(move |_| {
            reads += 1;
            if reads == 1 {
                Ok(status("unlocked"))
            } else {
                refused()
            }
        });
        let (cx, _) = open(cx, Chrome::Mac, on_host(), rpc);
        draw(cx);
        click(cx, DELETE);
        draw(cx);
        assert_eq!(text("settings.logins.problem"), WINDOW_FAILED);
        click(cx, "settings.logins.refresh");
        draw(cx);
        assert_eq!(text("settings.logins.problem"), LOGINS_PROBLEM);
    }

    /// The host answers a window nobody answered as cancelled (desktop-host `ENTRY_TIMEOUT`): the Mac, which didn't
    /// cancel anything, is told what happened and what to check.
    #[gpui::test]
    fn a_mac_remote_explains_a_window_the_host_reports_cancelled(cx: &mut TestAppContext) {
        let (cx, _) = open(cx, Chrome::Mac, on_host(), cancelling("unlocked"));
        draw(cx);
        choose_agent(cx);
        for id in ["settings.logins.new", EDIT, DELETE] {
            click(cx, id);
            draw(cx);
            assert_eq!(text("settings.logins.note"), WINDOW_UNANSWERED, "{id}");
        }
    }

    #[gpui::test]
    fn a_mac_remote_does_not_call_an_unlock_that_left_logins_locked_an_update(
        cx: &mut TestAppContext,
    ) {
        let (cx, _) = open(cx, Chrome::Mac, on_host(), cancelling("locked"));
        draw(cx);
        click(cx, "settings.logins.unlock");
        draw(cx);
        assert_eq!(text("settings.logins.note"), WINDOW_UNANSWERED);
    }

    /// Windows keeps 0.7.1's words (`c29756e`) for a failed and a cancelled window.
    #[gpui::test]
    fn a_windows_client_keeps_071s_words_for_a_failed_window(cx: &mut TestAppContext) {
        let (cx, _) = open(cx, Chrome::Windows, on_host(), refusing("unlocked"));
        draw(cx);
        click(cx, DELETE);
        draw(cx);
        assert_eq!(
            text("settings.logins.problem"),
            "Logins could not complete the request safely. Check the selected host. Any private browser remains private until its fields are cleared or it is closed."
        );
    }

    #[gpui::test]
    fn a_windows_client_keeps_071s_words_for_a_cancelled_window(cx: &mut TestAppContext) {
        let (cx, _) = open(cx, Chrome::Windows, on_host(), cancelling("locked"));
        draw(cx);
        click(cx, "settings.logins.unlock");
        draw(cx);
        assert_eq!(text("settings.logins.note"), "Logins updated.");
        click(cx, DELETE);
        draw(cx);
        assert_eq!(text("settings.logins.note"), "Cancelled.");
    }
}
