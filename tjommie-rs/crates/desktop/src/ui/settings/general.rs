//! General in Settings (Phase 3 plan T5.5; `settings/device-settings.tsx (GeneralSection)` and
//! `components/general/desktop-app.tsx`).
//!
//! Mac-only behaviour (plan 0.7.C1, 0.7.L1, 0.7.U1) is gated consistently on `Chrome::of(cx) == Chrome::Mac` so tests
//! can exercise both the Mac and Windows paths on any OS. Windows keeps its 0.7.0 tray wording, login switch and
//! automatic updater path byte-identically. This device's own app controls come through `app_controls`; where there are
//! none, the row says they're unavailable, as the TypeScript does for a desktop without them.

use std::sync::Arc;

use desktop_host::device_settings::CloseBehavior;
use desktop_host::links::SettingsPane;
use desktop_host::shell::login_item::{LoginItemStatus, drifted};
use desktop_host::updater::UpdateState;
use gpui::{
    AnyElement, App, AppContext as _, Context, Entity, IntoElement, ParentElement as _, Role,
    SharedString, StatefulInteractiveElement as _, Styled as _, Subscription, Window, div,
};

use super::accounts::remote_mac;
use crate::app_controls::{self, DesktopApp};
use crate::guard::{guarded, guarded_async};
use crate::semantic::SemanticExt as _;
use crate::ui::fields::{Look, RadioGroup, problem};
use crate::ui::primitives::button::{Pill, PillVariant};
use crate::ui::primitives::settings_row::SettingsRow;
use crate::ui::primitives::toggle::Toggle;
use crate::ui::shell::Chrome;
use crate::ui::style::{TypeExt as _, hsla, palette, r, theme};

const LOGIN_MAC: &str = "Start Tjommie when you log in to this Mac";
const LOGIN_WINDOWS: &str = "Start Tjommie when you sign in to Windows";
const CLOSING_WINDOWS: &str =
    "Tjommie keeps running in this device's tray. Choose Quit from the tray to stop it.";
/// Plan 0.7.C1: what closing the window does on a Mac.
const CLOSING_MAC_DESCRIPTION: &str = "Keep running hides the window; Tjommie stays in the menu bar \
    and the Dock, and notifications keep arriving. Command-Q quits.";
const CLOSE_CHOICES: [(CloseBehavior, &str, &str); 2] = [
    (CloseBehavior::KeepRunning, "keep_running", "Keep running"),
    (CloseBehavior::Quit, "quit", "Quit"),
];
/// Plan 0.7.L1: description shown when macOS holds the login item for approval.
const REQUIRES_APPROVAL: &str = "macOS needs your approval in System Settings, Login Items.";
/// Plan 0.7.L1: inline notice when an ad-hoc update's CDHash change turned off start at login.
const DRIFT_NOTICE: &str =
    "macOS turned off starting at login after this update. Turn it on again, or open Login Items.";
/// Plan 0.7.U1: ad-hoc signing note shown on a Mac when an update is available to download.
const MAC_UPDATE_NOTE: &str = "Install by replacing Tjommie in Applications. Because this build is \
    ad-hoc signed, macOS Keychain asks 'Always Allow' once after each update.";

/// Consistent Mac gate for General (plan 0.7.C1, 0.7.L1, 0.7.U1): defaults to the host OS, settable in tests.
fn is_mac(cx: &App) -> bool {
    Chrome::of(cx) == Chrome::Mac
}

/// How General opens a web link or a System Settings pane; production calls `desktop_host::links`, and a view test
/// installs this global so clicking Download or Open Login Items never launches a real browser or System Settings.
#[cfg(test)]
type UrlOpener = Arc<dyn Fn(&str) -> Result<(), String> + Send + Sync>;
#[cfg(test)]
type PaneOpener = Arc<dyn Fn(SettingsPane) -> Result<(), String> + Send + Sync>;

#[cfg(test)]
struct TestOpeners {
    external: UrlOpener,
    system_settings: PaneOpener,
}

#[cfg(test)]
impl gpui::Global for TestOpeners {}

fn open_url(url: &str, cx: &App) -> Result<(), String> {
    #[cfg(test)]
    if let Some(openers) = cx.try_global::<TestOpeners>() {
        return (openers.external)(url);
    }
    let _ = cx;
    desktop_host::links::open_external(url)
}

fn open_pane(pane: SettingsPane, cx: &App) -> Result<(), String> {
    #[cfg(test)]
    if let Some(openers) = cx.try_global::<TestOpeners>() {
        return (openers.system_settings)(pane);
    }
    let _ = cx;
    desktop_host::links::open_system_settings(pane)
}

/// The Mac close-window choice (plan 0.7.C1): kept in memory immediately while the background write runs, and flags
/// whether the last write failed.
#[derive(Default)]
struct CloseState {
    chosen: Option<CloseBehavior>,
    unsaved: bool,
}

/// The start-at-sign-in switch's line that says why the last change failed (Windows). The switch itself is read from
/// the app each time General draws, so a change made outside the app (Task Manager's Startup tab) shows without a
/// restart.
#[derive(Default)]
struct LoginState {
    problem: Option<SharedString>,
}

/// App-level Mac start-at-login state (plan 0.7.L1): kept in a GPUI global so leaving Settings → General
/// mid-toggle keeps the pending guard, cached status, desired choice, and problem line alive across navigation.
struct MacLoginGlobal(Entity<MacLoginState>);

impl gpui::Global for MacLoginGlobal {}

fn mac_login_state(cx: &mut App) -> Entity<MacLoginState> {
    if let Some(global) = cx.try_global::<MacLoginGlobal>() {
        return global.0.clone();
    }
    let entity = cx.new(|_| MacLoginState::default());
    cx.set_global(MacLoginGlobal(entity.clone()));
    entity
}

/// What lasts only while a window shows General: it refreshes the app-level state when General is opened and when
/// the window regains focus (after a trip to System Settings → Login Items), and redraws General when that state
/// changes.
struct MacLoginWindow {
    was_active: bool,
    _activation: Subscription,
    _changes: Subscription,
}

impl MacLoginWindow {
    fn new(
        login: Entity<MacLoginState>,
        app: Arc<dyn DesktopApp>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        login.update(cx, |state, cx| state.refresh(app, cx));
        let refresh_login = login.clone();
        let activation = cx.observe_window_activation(window, move |this, window, cx| {
            guarded("refresh macOS login item status on focus", || {
                let active = window.is_window_active();
                if active
                    && !this.was_active
                    && is_mac(cx)
                    && let Some(app) = app_controls::controls(cx)
                {
                    refresh_login.update(cx, |state, cx| state.refresh(app, cx));
                }
                this.was_active = active;
            });
        });
        let changes = cx.observe(&login, |_, _, cx| {
            guarded("redraw macOS login item", || cx.notify());
        });
        Self {
            was_active: window.is_window_active(),
            _activation: activation,
            _changes: changes,
        }
    }
}

/// Cached Mac start-at-login state (plan 0.7.L1): read off the UI thread when General is opened, again when the
/// window regains focus (after a trip to System Settings → Login Items), and after each toggle. `set_login_item`
/// runs off the UI thread while `pending` keeps the switch and drift retry non-pressable.
#[derive(Default)]
struct MacLoginState {
    status: Option<LoginItemStatus>,
    problem: Option<SharedString>,
    desired: Option<bool>,
    pending: bool,
    reads: u64,
}

impl MacLoginState {
    /// Reads the status again, unless a toggle is running: the toggle reads it itself when it finishes.
    fn refresh(&mut self, app: Arc<dyn DesktopApp>, cx: &mut Context<Self>) {
        if self.pending {
            return;
        }
        self.reads += 1;
        let read = self.reads;
        let answer = cx.background_spawn(async move {
            guarded("read macOS login item status", move || {
                app.login_item_status()
            })
        });
        cx.spawn(async move |this, cx| {
            guarded_async("read macOS login item status", async move {
                let Some(status) = answer.fallible().await.flatten() else {
                    return;
                };
                let mut changed = false;
                let _ = this.update(cx, |this, cx| {
                    if this.reads == read {
                        changed = this.status.as_ref() != Some(&status);
                        this.status = Some(status);
                        if changed {
                            cx.notify();
                        }
                    }
                });
                if changed {
                    cx.update(|cx| cx.refresh_windows());
                }
            })
            .await;
        })
        .detach();
    }

    fn toggle(&mut self, app: Arc<dyn DesktopApp>, on: bool, cx: &mut Context<Self>) {
        if self.pending {
            return;
        }
        self.pending = true;
        // A read started before this toggle would answer with the old status: discard it.
        self.reads += 1;
        cx.notify();
        let file = cx
            .try_global::<crate::live::DeviceFile>()
            .map(|file| Arc::clone(&file.0));
        let work = cx.background_spawn(async move {
            guarded("change macOS login item", move || {
                let outcome = app.set_login_item(on);
                let save_outcome = if outcome.is_ok() {
                    file.map(|file| {
                        file.try_update(|stored| {
                            stored.start_at_login = Some(on);
                        })
                        .map_err(|error| error.to_string())
                    })
                } else {
                    None
                };
                let refreshed = app.login_item_status();
                (outcome, save_outcome, refreshed)
            })
        });
        cx.spawn(async move |this, cx| {
            guarded_async("change macOS login item", async move {
                let result = work.fallible().await.flatten();
                let mut status_changed = false;
                let _ = this.update(cx, |this, cx| {
                    this.pending = false;
                    if let Some((outcome, save_outcome, refreshed)) = result {
                        status_changed = this.status.as_ref() != Some(&refreshed);
                        this.status = Some(refreshed);
                        match outcome {
                            Ok(()) => {
                                this.desired = Some(on);
                                this.problem = match save_outcome {
                                    Some(Err(error)) => Some(SharedString::from(format!(
                                        "Couldn't change this setting: {error}"
                                    ))),
                                    _ => None,
                                };
                            }
                            Err(text) => {
                                this.problem = Some(SharedString::from(format!(
                                    "Couldn't change this setting: {text}"
                                )));
                            }
                        }
                    }
                    cx.notify();
                });
                if status_changed {
                    cx.update(|cx| cx.refresh_windows());
                }
            })
            .await;
        })
        .detach();
    }
}

/// Why opening the update download link failed, if the last press of Download returned an error (plan 0.7.U1).
#[derive(Default)]
struct UpdateProblemState {
    problem: Option<SharedString>,
}

pub(super) fn section(window: &mut Window, cx: &mut App) -> AnyElement {
    let mac = is_mac(cx);
    let card = super::card(cx)
        .child(closing_row(window, mac, cx))
        .child(keep_awake_row(window, cx));
    let card = match app_controls::controls(cx) {
        Some(app) => card
            .child(login_item(window, Arc::clone(&app), mac, cx))
            .child(updates(window, app, mac, cx)),
        None => card.child(unavailable()),
    };
    let this_mac = crate::ui::this_mac::this_mac(cx);
    let host_row = host_settings(remote_mac(cx), this_mac);
    // This Mac's agents run under the Mac account; Settings keeps that as a quiet row (plan M3, L2).
    let isolation =
        this_mac.then(|| crate::ui::this_mac::isolation_row("settings.general.isolation"));
    super::frame(
        "general",
        "General",
        if mac {
            "These app controls belong to the device you are using, even when you connect to another computer."
        } else {
            "These app controls belong to the device you are using, even when you connect to another PC."
        },
        cx,
    )
    .child(card.child(host_row).children(isolation))
    .into_any_element()
}

/// The sections that belong to the host. A paired Mac's row names them all (plan 0.7.S1).
fn host_settings_text(remote: bool) -> &'static str {
    if remote {
        "Logins, Agents, Accounts, Usage and Devices belong to the selected host PC, and Diagnostics checks it too. \
         Switching PCs changes those sections."
    } else {
        "Agents, Accounts, Usage and Devices refer to the selected host PC. Switching PCs changes those sections."
    }
}

/// What the row says on This Mac, which has no host PC of its own to name.
const HOST_SETTINGS_THIS_MAC: &str = "Agents, Accounts, Usage and Devices refer to the selected host. Switching hosts changes those sections.";

/// Which sections belong to the host. A paired Mac's row is read as an element of its own.
fn host_settings(remote: bool, this_mac: bool) -> AnyElement {
    let title = "Connected host settings";
    let said = if this_mac {
        HOST_SETTINGS_THIS_MAC
    } else {
        host_settings_text(remote)
    };
    let row = SettingsRow::new(title).description(said).ruled();
    if !remote {
        return row.into_any_element();
    }
    div()
        .semantic("settings.general.host_settings", Role::Group)
        .aria_label(format!("{title}. {said}"))
        .child(row)
        .into_any_element()
}

/// Closing the window: Windows keeps its static tray sentence; a Mac chooses Keep running (default) or Quit and saves
/// to `desktop-ui.json` off the UI thread (plan 0.7.C1).
fn closing_row(window: &mut Window, mac: bool, cx: &mut App) -> AnyElement {
    if !mac {
        return SettingsRow::new("Closing the desktop window")
            .description(CLOSING_WINDOWS)
            .into_any_element();
    }
    let state = window.use_keyed_state("settings.general.close_behavior", cx, |_, _| {
        CloseState::default()
    });
    let stored = cx
        .try_global::<crate::live::DeviceFile>()
        .map(|file| file.0.read().close_behavior)
        .unwrap_or_default();
    let value = state.read(cx).chosen.unwrap_or(stored);
    let unsaved = state.read(cx).unsaved;
    let change = state.clone();
    let radio = CLOSE_CHOICES
        .iter()
        .fold(
            RadioGroup::new(
                "settings.general.close_behavior",
                "When you close the window",
                value,
            )
            .look(Look::Segmented),
            |group, (choice, key, text)| group.choice(*choice, *key, *text),
        )
        .on_choose(move |next, _, cx| choose_close_behavior(&change, next, cx));
    div()
        .flex()
        .flex_col()
        .child(
            SettingsRow::new("When you close the window")
                .description(CLOSING_MAC_DESCRIPTION)
                .control(radio),
        )
        .children(unsaved.then(|| {
            problem(
                "settings.general.close_problem",
                "This device could not save the close-window choice.",
                cx,
            )
        }))
        .into_any_element()
}

/// Shows the new close-window choice at once and saves it to `desktop-ui.json` off the UI thread (plan 0.7.C1). A
/// failed write keeps the choice for this run and says so under the row, as Appearance does.
fn choose_close_behavior(state: &Entity<CloseState>, next: CloseBehavior, cx: &mut App) {
    state.update(cx, |state, cx| {
        state.chosen = Some(next);
        state.unsaved = false;
        cx.notify();
    });
    if let Some(file) = cx.try_global::<crate::live::DeviceFile>() {
        let file = Arc::clone(&file.0);
        let write = cx.background_spawn(async move {
            file.try_update(|stored| {
                stored.close_behavior = next;
            })
        });
        let saving = state.downgrade();
        cx.spawn(async move |cx| {
            guarded_async("save the close-window choice", async move {
                let failed = write.await.is_err();
                cx.update(|cx| {
                    let _ = saving.update(cx, |state, cx| {
                        state.unsaved = failed;
                        cx.notify();
                    });
                    cx.refresh_windows();
                });
            })
            .await;
        })
        .detach();
    }
}

const KEEP_AWAKE: &str = "Keep this computer awake while agents work";

/// The switch for holding the computer awake (0.10.0): saved off the UI thread, then applied to the hold itself.
fn keep_awake_row(window: &mut Window, cx: &mut App) -> AnyElement {
    let unsaved = window.use_keyed_state("settings.general.keep_awake_state", cx, |_, _| false);
    let on = cx
        .try_global::<crate::live::DeviceFile>()
        .is_some_and(|file| file.0.read().keep_awake);
    let failed = *unsaved.read(cx);
    let switch =
        Toggle::new("settings.general.keep_awake", KEEP_AWAKE, on).on_toggle(move |next, _, cx| {
            guarded("change keeping the computer awake", || {
                set_keep_awake(&unsaved, next, cx)
            });
        });
    div()
        .flex()
        .flex_col()
        .child(
            SettingsRow::new(KEEP_AWAKE)
                .description(
                    "The screen can still turn off, and closing a laptop still puts it to sleep.",
                )
                .control(switch)
                .ruled(),
        )
        .children(failed.then(|| {
            problem(
                "settings.general.keep_awake_problem",
                "This device could not save the keep-awake choice.",
                cx,
            )
        }))
        .into_any_element()
}

fn set_keep_awake(unsaved: &Entity<bool>, next: bool, cx: &mut App) {
    let Some(file) = cx.try_global::<crate::live::DeviceFile>() else {
        return;
    };
    let file = Arc::clone(&file.0);
    let write = cx.background_spawn(async move {
        file.try_update(|stored| {
            stored.keep_awake = next;
        })
    });
    let saving = unsaved.downgrade();
    cx.spawn(async move |cx| {
        guarded_async("save the keep-awake choice", async move {
            let failed = write.await.is_err();
            cx.update(|cx| {
                let _ = saving.update(cx, |unsaved, cx| {
                    *unsaved = failed;
                    cx.notify();
                });
                crate::hosts::keep_awake(cx);
                cx.refresh_windows();
            });
        })
        .await;
    })
    .detach();
}

/// Without the app's controls: the row says they aren't available in this app version.
fn unavailable() -> AnyElement {
    div()
        .semantic("settings.general.updates", Role::Group)
        .aria_label("Unavailable in this app version.")
        .child(
            SettingsRow::new("Startup and update controls")
                .description("Unavailable in this app version.")
                .ruled(),
        )
        .into_any_element()
}

/// Start at sign-in. Windows keeps its synchronous 0.7.0 on/off switch; a Mac caches the `SMAppService` status off the
/// UI thread, refreshes when General is opened, on focus and after each toggle, runs register/unregister off the UI thread with a pending row,
/// offers Open Login Items when approval is needed, disables the switch when unavailable, stores `start_at_login`, and
/// shows the post-update drift notice (plan 0.7.L1).
fn login_item(
    window: &mut Window,
    app: Arc<dyn DesktopApp>,
    mac: bool,
    cx: &mut App,
) -> AnyElement {
    if !mac {
        return login_item_windows(window, app, cx);
    }
    login_item_mac(window, app, cx)
}

/// Windows' start-at-sign-in row, byte-identical to 0.7.0.
fn login_item_windows(window: &mut Window, app: Arc<dyn DesktopApp>, cx: &mut App) -> AnyElement {
    let login = window.use_keyed_state("settings.general.login", cx, |_, _| LoginState::default());
    let on = app.login_item();
    let said = login.read(cx).problem.clone();
    let change = login.clone();
    let switch = Toggle::new("settings.general.login_item", LOGIN_WINDOWS, on).on_toggle(
        move |next, _, cx| {
            guarded("change starting at sign-in", || {
                set_login(&change, app.as_ref(), next, cx)
            });
        },
    );
    div()
        .flex()
        .flex_col()
        .child(SettingsRow::new(LOGIN_WINDOWS).control(switch).ruled())
        .children(said.map(|said| problem("settings.general.login_problem", said, cx)))
        .into_any_element()
}

/// Mac's start-at-login row (plan 0.7.L1).
fn login_item_mac(window: &mut Window, app: Arc<dyn DesktopApp>, cx: &mut App) -> AnyElement {
    let login = mac_login_state(cx);
    window.use_keyed_state("settings.general.login_mac_window", cx, {
        let login = login.clone();
        let app = Arc::clone(&app);
        move |window, cx| MacLoginWindow::new(login, app, window, cx)
    });
    let stored = cx
        .try_global::<crate::live::DeviceFile>()
        .map(|file| file.0.read().start_at_login)
        .unwrap_or(None);
    let state = login.read(cx);
    let status = state.status.clone();
    let pending = state.pending;
    let desired = state.desired.or(stored);
    let said = state.problem.clone();

    let (on, unavailable, description, needs_approval) = match &status {
        Some(LoginItemStatus::Enabled) => (true, false, None, false),
        Some(LoginItemStatus::Disabled) => (false, false, None, false),
        // Registered, waiting for macOS's approval: on, so it can be turned off again (Truthsayer finding 5).
        Some(LoginItemStatus::RequiresApproval) => {
            (true, false, Some(REQUIRES_APPROVAL.to_owned()), true)
        }
        Some(LoginItemStatus::Unavailable(reason)) => (false, true, Some(reason.clone()), false),
        None => (false, true, None, false),
    };
    let disabled = pending || unavailable;

    let toggle = Toggle::new("settings.general.login_item", LOGIN_MAC, on);
    let switch: AnyElement = if disabled {
        // `Toggle` has no disabled prop yet; omitting `on_toggle` ignores presses and dimming matches `accounts.rs`.
        div().opacity(0.38).child(toggle).into_any_element()
    } else {
        let change = login.clone();
        let app_toggle = Arc::clone(&app);
        toggle
            .on_toggle(move |next, _, cx| {
                guarded("change starting at login", || {
                    set_login_mac(&change, Arc::clone(&app_toggle), next, cx);
                });
            })
            .into_any_element()
    };

    let theme = theme(cx);
    let colors = palette(cx);
    let control: AnyElement = if needs_approval {
        let open_state = login.clone();
        div()
            .flex()
            .items_center()
            .gap(r(theme.space.s8))
            .child(
                Pill::new("settings.general.open_login_items", "Open Login Items")
                    .small()
                    .on_press(move |_, cx| {
                        guarded("open macOS Login Items", || {
                            open_login_items(&open_state, cx);
                        });
                    }),
            )
            .child(switch)
            .into_any_element()
    } else {
        switch
    };

    let status_label = description.clone().unwrap_or_else(|| LOGIN_MAC.to_owned());
    let row = match description {
        Some(text) => SettingsRow::new(LOGIN_MAC).description(text),
        None => SettingsRow::new(LOGIN_MAC),
    };

    // Waiting for approval has its own Open Login Items in the row; the notice is for a login item macOS dropped
    // (an update changes an ad-hoc build's code hash), not for one it hasn't approved yet (Truthsayer finding 5).
    let drift = status
        .as_ref()
        .is_some_and(|status| {
            drifted(desired, status) && *status != LoginItemStatus::RequiresApproval
        })
        .then(|| {
            let retry_state = login.clone();
            let retry_app = Arc::clone(&app);
            let open_state = login.clone();
            div()
                .semantic("settings.general.login_drift", Role::Group)
                .aria_label(DRIFT_NOTICE)
                .flex()
                .flex_col()
                .gap(r(theme.space.s8))
                .mb(r(theme.space.s12))
                .p(r(theme.space.s12))
                .rounded(r(theme.radius.md))
                .bg(hsla(colors.surface.sunk))
                .child(
                    div()
                        .type_style(&theme.typography.desktop.small)
                        .text_color(hsla(colors.text.primary))
                        .child(DRIFT_NOTICE),
                )
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(r(theme.space.s8))
                        .child(
                            Pill::new("settings.general.login_drift.turn_on", "Turn on again")
                                .small()
                                .variant(PillVariant::Primary)
                                .disabled(pending)
                                .on_press(move |_, cx| {
                                    guarded("turn start at login on again", || {
                                        set_login_mac(
                                            &retry_state,
                                            Arc::clone(&retry_app),
                                            true,
                                            cx,
                                        );
                                    });
                                }),
                        )
                        .child(
                            Pill::new("settings.general.login_drift.open", "Open Login Items")
                                .small()
                                .on_press(move |_, cx| {
                                    guarded("open macOS Login Items", || {
                                        open_login_items(&open_state, cx);
                                    });
                                }),
                        ),
                )
        });

    div()
        .flex()
        .flex_col()
        .child(
            div()
                .semantic("settings.general.login_status", Role::Group)
                .aria_label(status_label)
                .child(row.control(control).ruled()),
        )
        .children(drift)
        .children(said.map(|said| problem("settings.general.login_problem", said, cx)))
        .into_any_element()
}

/// Turns starting at sign-in on or off through the app (Windows). A refused change leaves the switch where the app has
/// it, and says why.
fn set_login(login: &Entity<LoginState>, app: &dyn DesktopApp, on: bool, cx: &mut App) {
    let outcome = app.set_login_item(on);
    login.update(cx, |login, cx| {
        login.problem = outcome
            .err()
            .map(|text| SharedString::from(format!("Couldn't change this setting: {text}")));
        cx.notify();
    });
}

/// Turns starting at login on or off on a Mac off the UI thread, saves `start_at_login: Some(on)` on success via
/// `try_update`, and refreshes the cached status when done (plan 0.7.L1).
fn set_login_mac(login: &Entity<MacLoginState>, app: Arc<dyn DesktopApp>, on: bool, cx: &mut App) {
    login.update(cx, |login, cx| login.toggle(app, on, cx));
}

/// Opens macOS System Settings → Login Items; any refusal shows under the Start at login row (plan 0.7.L1).
fn open_login_items(login: &Entity<MacLoginState>, cx: &mut App) {
    let outcome = open_pane(SettingsPane::LoginItems, cx);
    login.update(cx, |login, cx| {
        login.problem = outcome
            .err()
            .map(|text| SharedString::from(format!("Couldn't open Login Items: {text}")));
        cx.notify();
    });
}

/// The updater's state, read each time General draws (the app redraws the window when the updater reports a change),
/// and the control it offers: Restart once a Windows update is ready, Download when a Mac release `.dmg` is available
/// (plan 0.7.U1), Check now otherwise, none where the build can't update itself.
fn updates(window: &mut Window, app: Arc<dyn DesktopApp>, mac: bool, cx: &mut App) -> AnyElement {
    if !mac {
        return updates_windows(app);
    }
    updates_mac(window, app, cx)
}

/// Windows' updates row, byte-identical to 0.7.0 (no outer wrapper div and no Mac-only children).
fn updates_windows(app: Arc<dyn DesktopApp>) -> AnyElement {
    let update = app.update_state();
    let text = update_text(&update);
    let busy = matches!(
        update,
        UpdateState::Checking | UpdateState::Downloading { .. }
    );
    let row = SettingsRow::new("Updates")
        .description(text.clone())
        .ruled();
    let row = match update {
        UpdateState::Ready { .. } => row.control(
            Pill::new("settings.general.restart", "Restart")
                .variant(PillVariant::Primary)
                .on_press(move |_, _| {
                    guarded("restart to update", || app.restart_to_update());
                }),
        ),
        UpdateState::Unsupported => row,
        _ => row.control(
            Pill::new("settings.general.check", "Check now")
                .disabled(busy)
                .on_press(move |_, _| {
                    guarded("check for updates", || app.check_for_updates());
                }),
        ),
    };
    div()
        .semantic("settings.general.update_status", Role::Group)
        .aria_label(text)
        .child(row)
        .into_any_element()
}

/// Mac's updates row with Download pill, ad-hoc signing note, and link-opener problem line (plan 0.7.U1).
fn updates_mac(window: &mut Window, app: Arc<dyn DesktopApp>, cx: &mut App) -> AnyElement {
    let problem_state = window.use_keyed_state("settings.general.update_problem", cx, |_, _| {
        UpdateProblemState::default()
    });
    let update = app.update_state();
    let text = update_text(&update);
    let is_available = matches!(update, UpdateState::Available { .. });
    let busy = matches!(
        update,
        UpdateState::Checking | UpdateState::Downloading { .. }
    );
    let said = problem_state.read(cx).problem.clone();
    let row = SettingsRow::new("Updates")
        .description(text.clone())
        .ruled();
    let row = match update {
        UpdateState::Ready { .. } => row.control(
            Pill::new("settings.general.restart", "Restart")
                .variant(PillVariant::Primary)
                .on_press(move |_, _| {
                    guarded("restart to update", || app.restart_to_update());
                }),
        ),
        UpdateState::Available { download_url, .. } => {
            let err_state = problem_state.clone();
            row.control(
                Pill::new("settings.general.download", "Download")
                    .variant(PillVariant::Primary)
                    .on_press(move |_, cx| {
                        guarded("open update download", || {
                            let outcome = open_url(&download_url, cx);
                            err_state.update(cx, |state, cx| {
                                state.problem = outcome.err().map(|why| {
                                    SharedString::from(format!("Couldn't open the download: {why}"))
                                });
                                cx.notify();
                            });
                        });
                    }),
            )
        }
        UpdateState::Unsupported => row,
        _ => row.control(
            Pill::new("settings.general.check", "Check now")
                .disabled(busy)
                .on_press(move |_, _| {
                    guarded("check for updates", || app.check_for_updates());
                }),
        ),
    };
    let theme = theme(cx);
    let colors = palette(cx);
    let mac_note = is_available.then(|| {
        div()
            .semantic("settings.general.update_note", Role::Label)
            .aria_label(MAC_UPDATE_NOTE)
            .pb(r(theme.space.s12))
            .type_style(&theme.typography.desktop.small)
            .text_color(hsla(colors.text.secondary))
            .child(MAC_UPDATE_NOTE)
    });
    div()
        .flex()
        .flex_col()
        .child(
            div()
                .semantic("settings.general.update_status", Role::Group)
                .aria_label(text)
                .child(row),
        )
        .children(mac_note)
        .children(said.map(|said| problem("settings.general.update_problem", said, cx)))
        .into_any_element()
}

/// The updater's state in words (`updateText`). A failed check shows the first line of its message, trimmed, at most
/// 120 characters.
pub(super) fn update_text(update: &UpdateState) -> String {
    match update {
        UpdateState::Idle => "Not checked yet".to_owned(),
        UpdateState::Checking => "Checking".to_owned(),
        UpdateState::None => "Up to date".to_owned(),
        UpdateState::Downloading { percent } => format!("Downloading {}%", percent.round()),
        UpdateState::Ready { version } => format!("Ready: Restart to update to v{version}"),
        UpdateState::Available { version, .. } => format!("Update available: v{version}"),
        UpdateState::Error { message } => {
            let first = message
                .trim()
                .split(['\r', '\n'])
                .next()
                .unwrap_or_default();
            format!(
                "Couldn't check: {}",
                first.chars().take(120).collect::<String>()
            )
        }
        UpdateState::Unsupported => "This build doesn't update itself.".to_owned(),
    }
}

#[cfg(test)]
mod tests {
    use std::sync::{Arc, Mutex};

    use desktop_host::device_settings::CloseBehavior;
    use desktop_host::links::SettingsPane;
    use desktop_host::shell::login_item::LoginItemStatus;
    use desktop_host::updater::UpdateState;
    use gpui::{TestAppContext, VisualTestContext};

    use super::{
        CLOSING_WINDOWS, DRIFT_NOTICE, LOGIN_MAC, MAC_UPDATE_NOTE, MacLoginGlobal,
        REQUIRES_APPROVAL, TestOpeners,
    };
    use crate::app_controls::{AppControls, DesktopApp};
    use crate::model::testing::FakeRpc;
    use crate::ui::shell::Chrome;
    use crate::ui::shell::route::{Navigate as _, Route, Section};
    use crate::ui::testing::{app, click, draw, ids, node, state, text};

    const CLOSING: &str = "settings.general.closing";
    const CLOSE_GROUP: &str = "settings.general.close_behavior";
    const CLOSE_KEEP: &str = "settings.general.close_behavior.keep_running";
    const CLOSE_QUIT: &str = "settings.general.close_behavior.quit";
    const CLOSE_PROBLEM: &str = "settings.general.close_problem";
    const SWITCH: &str = "settings.general.login_item";
    const LOGIN_STATUS: &str = "settings.general.login_status";
    const OPEN_LOGIN_ITEMS: &str = "settings.general.open_login_items";
    const DRIFT: &str = "settings.general.login_drift";
    const DRIFT_TURN_ON: &str = "settings.general.login_drift.turn_on";
    const DRIFT_OPEN: &str = "settings.general.login_drift.open";
    const PROBLEM: &str = "settings.general.login_problem";
    const STATUS: &str = "settings.general.update_status";
    const UPDATE_NOTE: &str = "settings.general.update_note";
    const UPDATE_PROBLEM: &str = "settings.general.update_problem";
    const CHECK: &str = "settings.general.check";
    const DOWNLOAD: &str = "settings.general.download";
    const RESTART: &str = "settings.general.restart";

    /// A call the fake desktop app was asked to make.
    #[derive(Clone, Debug, PartialEq)]
    enum Call {
        SetLoginItem(bool),
        CheckForUpdates,
        RestartToUpdate,
    }

    /// The desktop app as a test sets it: the login item and the updater answer from fields the test changes, a change
    /// the app refuses is in `refuses`, and every call is recorded.
    struct FakeApp {
        login: Mutex<bool>,
        login_status: Mutex<Option<LoginItemStatus>>,
        status_queries: Mutex<usize>,
        refuses: Mutex<Option<String>>,
        panic_on_set: Mutex<bool>,
        /// How many times General has drawn its updates row, which asks for the updater's state once a draw.
        draws: Mutex<usize>,
        update: Mutex<UpdateState>,
        calls: Mutex<Vec<Call>>,
    }

    impl FakeApp {
        fn new(login: bool, update: UpdateState) -> Arc<Self> {
            Arc::new(Self {
                login: Mutex::new(login),
                login_status: Mutex::new(None),
                status_queries: Mutex::new(0),
                refuses: Mutex::new(None),
                panic_on_set: Mutex::new(false),
                draws: Mutex::new(0),
                update: Mutex::new(update),
                calls: Mutex::new(Vec::new()),
            })
        }

        fn set_status(&self, status: LoginItemStatus) {
            *self.login_status.lock().unwrap() = Some(status);
        }

        fn set_panic_on_set(&self, panic: bool) {
            *self.panic_on_set.lock().unwrap() = panic;
        }

        fn draws(&self) -> usize {
            *self.draws.lock().unwrap()
        }

        fn status_queries(&self) -> usize {
            *self.status_queries.lock().unwrap()
        }

        fn calls(&self) -> Vec<Call> {
            self.calls.lock().unwrap().clone()
        }

        fn record(&self, call: Call) {
            self.calls.lock().unwrap().push(call);
        }
    }

    impl DesktopApp for FakeApp {
        fn login_item(&self) -> bool {
            *self.login.lock().unwrap()
        }

        fn set_login_item(&self, on: bool) -> Result<(), String> {
            self.record(Call::SetLoginItem(on));
            if *self.panic_on_set.lock().unwrap() {
                panic!("simulated login item panic");
            }
            if let Some(refusal) = self.refuses.lock().unwrap().clone() {
                return Err(refusal);
            }
            *self.login.lock().unwrap() = on;
            let mut status = self.login_status.lock().unwrap();
            if status.is_some() {
                *status = Some(if on {
                    LoginItemStatus::Enabled
                } else {
                    LoginItemStatus::Disabled
                });
            }
            Ok(())
        }

        fn login_item_status(&self) -> LoginItemStatus {
            *self.status_queries.lock().unwrap() += 1;
            if let Some(status) = self.login_status.lock().unwrap().clone() {
                return status;
            }
            if *self.login.lock().unwrap() {
                LoginItemStatus::Enabled
            } else {
                LoginItemStatus::Disabled
            }
        }

        fn update_state(&self) -> UpdateState {
            *self.draws.lock().unwrap() += 1;
            self.update.lock().unwrap().clone()
        }

        fn check_for_updates(&self) {
            self.record(Call::CheckForUpdates);
        }

        fn restart_to_update(&self) {
            self.record(Call::RestartToUpdate);
        }
    }

    /// General in the app's window with `chrome` pinned before the first draw.
    fn general_with_chrome(
        cx: &mut TestAppContext,
        desktop: Option<Arc<FakeApp>>,
        chrome: Chrome,
    ) -> &mut VisualTestContext {
        cx.update(|cx| cx.set_global(chrome));
        general(cx, desktop)
    }

    /// General in the app's window, with `desktop` as the app's controls (none when `None`).
    fn general(cx: &mut TestAppContext, desktop: Option<Arc<FakeApp>>) -> &mut VisualTestContext {
        if let Some(desktop) = desktop {
            cx.update(|cx| cx.set_global(AppControls(desktop)));
        }
        app(
            cx,
            Route::Settings(Section::General),
            state(vec![], vec![], vec![]),
            FakeRpc::new(),
        )
        .0
    }

    /// Switches the window's platform chrome and redraws so Mac and Windows paths are both verified on any OS.
    fn set_chrome(cx: &mut VisualTestContext, chrome: Chrome) {
        cx.update(|_, cx| {
            cx.set_global(chrome);
            cx.refresh_windows();
        });
        draw(cx);
    }

    /// Simulates returning to the window from another app (such as System Settings → Login Items).
    fn refocus(cx: &mut VisualTestContext) {
        cx.deactivate_window();
        cx.update(|window, _| window.activate_window());
        draw(cx);
    }

    /// Dispatches a click directly on the UI thread without running background tasks, so tests can
    /// verify synchronous vs background execution and inspect pending UI state before completion.
    fn click_on_ui_thread(cx: &mut VisualTestContext, id: &'static str) {
        let position = cx
            .debug_bounds(id)
            .unwrap_or_else(|| panic!("{id} is not on screen"))
            .center();
        cx.update(|window, cx| {
            let modifiers = gpui::Modifiers::default();
            let button = gpui::MouseButton::Left;
            window.dispatch_event(
                gpui::PlatformInput::MouseMove(gpui::MouseMoveEvent {
                    position,
                    pressed_button: None,
                    modifiers,
                }),
                cx,
            );
            window.dispatch_event(
                gpui::PlatformInput::MouseDown(gpui::MouseDownEvent {
                    button,
                    position,
                    modifiers,
                    click_count: 1,
                    first_mouse: false,
                }),
                cx,
            );
            window.dispatch_event(
                gpui::PlatformInput::MouseUp(gpui::MouseUpEvent {
                    button,
                    position,
                    modifiers,
                    click_count: 1,
                }),
                cx,
            );
        });
    }

    /// What the fake openers recorded: the web addresses and the System Settings panes.
    type Opened = (Arc<Mutex<Vec<String>>>, Arc<Mutex<Vec<SettingsPane>>>);

    /// Installs a fake opener so clicking Download or Open Login Items records what would have opened instead of
    /// launching a real browser or System Settings.
    fn install_openers(
        cx: &mut VisualTestContext,
        external_result: Result<(), String>,
        settings_result: Result<(), String>,
    ) -> Opened {
        let urls = Arc::new(Mutex::new(Vec::new()));
        let panes = Arc::new(Mutex::new(Vec::new()));
        let urls_capture = Arc::clone(&urls);
        let panes_capture = Arc::clone(&panes);
        cx.update(|_, cx| {
            cx.set_global(TestOpeners {
                external: Arc::new(move |url| {
                    urls_capture.lock().unwrap().push(url.to_owned());
                    external_result.clone()
                }),
                system_settings: Arc::new(move |pane| {
                    panes_capture.lock().unwrap().push(pane);
                    settings_result.clone()
                }),
            });
        });
        (urls, panes)
    }

    /// The updater reports a change: its state moves, and the app redraws its windows, as it does in production.
    fn report(cx: &mut VisualTestContext, desktop: &FakeApp, update: UpdateState) {
        *desktop.update.lock().unwrap() = update;
        cx.update(|_, cx| cx.refresh_windows());
        draw(cx);
    }

    #[gpui::test]
    fn without_the_app_controls_the_row_says_they_are_unavailable(cx: &mut TestAppContext) {
        general(cx, None);
        assert_eq!(
            text("settings.general.updates"),
            "Unavailable in this app version."
        );
        assert!(node(SWITCH).is_none());
        assert!(node(STATUS).is_none());
    }

    /// The switch shows the app's value when General opens on Windows, and each flip goes through the app synchronously.
    #[gpui::test]
    fn the_switch_shows_the_app_value_and_flips_it_through_the_app(cx: &mut TestAppContext) {
        let desktop = FakeApp::new(true, UpdateState::Idle);
        let cx = general_with_chrome(cx, Some(Arc::clone(&desktop)), Chrome::Windows);
        let switch = node(SWITCH).expect("the switch is on screen");
        assert_eq!(switch.text, "Start Tjommie when you sign in to Windows");
        assert!(switch.toggled, "on, as the app says");
        click(cx, SWITCH);
        assert_eq!(desktop.calls(), [Call::SetLoginItem(false)]);
        assert!(!node(SWITCH).unwrap().toggled);
        click(cx, SWITCH);
        assert_eq!(
            desktop.calls(),
            [Call::SetLoginItem(false), Call::SetLoginItem(true)]
        );
        assert!(node(SWITCH).unwrap().toggled);
    }

    /// Re-review Nit 4: a change made outside the app (Task Manager's Startup tab on Windows) shows the next time
    /// General draws.
    #[gpui::test]
    fn the_switch_follows_a_change_made_outside_the_app(cx: &mut TestAppContext) {
        let desktop = FakeApp::new(true, UpdateState::Idle);
        let cx = general_with_chrome(cx, Some(Arc::clone(&desktop)), Chrome::Windows);
        assert!(node(SWITCH).unwrap().toggled);
        *desktop.login.lock().unwrap() = false;
        cx.update(|_, cx| cx.refresh_windows());
        draw(cx);
        assert!(
            !node(SWITCH).unwrap().toggled,
            "the switch kept the value it read when General first drew"
        );
    }

    /// A change the app refuses says why, under the row, and the switch keeps what the app confirmed. The line goes once
    /// a change works.
    #[gpui::test]
    fn a_refused_change_says_why_and_the_switch_keeps_what_the_app_confirmed(
        cx: &mut TestAppContext,
    ) {
        let desktop = FakeApp::new(true, UpdateState::Idle);
        *desktop.refuses.lock().unwrap() = Some("Access is denied.".to_owned());
        let cx = general_with_chrome(cx, Some(Arc::clone(&desktop)), Chrome::Windows);
        click(cx, SWITCH);
        assert_eq!(
            text(PROBLEM),
            "Couldn't change this setting: Access is denied."
        );
        assert!(
            node(SWITCH).unwrap().toggled,
            "still on: the app refused the change"
        );
        *desktop.refuses.lock().unwrap() = None;
        click(cx, SWITCH);
        assert!(
            node(PROBLEM).is_none(),
            "a change that works clears the line"
        );
        assert!(!node(SWITCH).unwrap().toggled);
    }

    /// Each of the updater's states, in its words.
    #[gpui::test]
    fn the_updater_says_where_it_stands_in_each_state(cx: &mut TestAppContext) {
        let desktop = FakeApp::new(true, UpdateState::Idle);
        let cx = general(cx, Some(Arc::clone(&desktop)));
        let cases = [
            (UpdateState::Idle, "Not checked yet".to_owned()),
            (UpdateState::Checking, "Checking".to_owned()),
            (UpdateState::None, "Up to date".to_owned()),
            (
                UpdateState::Downloading { percent: 42.4 },
                "Downloading 42%".to_owned(),
            ),
            (
                UpdateState::Ready {
                    version: "1.2.3".to_owned(),
                },
                "Ready: Restart to update to v1.2.3".to_owned(),
            ),
            (
                UpdateState::Available {
                    version: "1.3.0".to_owned(),
                    download_url:
                        "https://github.com/tsnyders/tjommie/releases/download/v1.3.0/Tjommie.dmg"
                            .to_owned(),
                },
                "Update available: v1.3.0".to_owned(),
            ),
            (
                UpdateState::Error {
                    message: "Network is down.".to_owned(),
                },
                "Couldn't check: Network is down.".to_owned(),
            ),
            (
                UpdateState::Unsupported,
                "This build doesn't update itself.".to_owned(),
            ),
        ];
        for (update, said) in cases {
            report(cx, &desktop, update);
            assert_eq!(text(STATUS), said);
        }
    }

    /// A failed check shows only the first line of its message, trimmed, at most 120 characters.
    #[gpui::test]
    fn a_failed_check_shows_its_first_line_at_most_120_characters(cx: &mut TestAppContext) {
        let desktop = FakeApp::new(true, UpdateState::Idle);
        let cx = general(cx, Some(Arc::clone(&desktop)));
        let detail = format!("HTTP 404: {}", "x".repeat(140));
        report(
            cx,
            &desktop,
            UpdateState::Error {
                message: format!("  {detail}\r\nHeaders: secret  "),
            },
        );
        assert_eq!(
            text(STATUS),
            format!(
                "Couldn't check: {}",
                detail.chars().take(120).collect::<String>()
            )
        );
    }

    /// Restart shows only once an update is ready, and restarts through the app.
    #[gpui::test]
    fn restart_shows_only_once_an_update_is_ready(cx: &mut TestAppContext) {
        let desktop = FakeApp::new(
            true,
            UpdateState::Ready {
                version: "1.2.3".to_owned(),
            },
        );
        let cx = general(cx, Some(Arc::clone(&desktop)));
        assert_eq!(text(STATUS), "Ready: Restart to update to v1.2.3");
        assert!(
            node(CHECK).is_none(),
            "Restart takes the place of Check now"
        );
        click(cx, RESTART);
        assert_eq!(desktop.calls(), [Call::RestartToUpdate]);
        report(cx, &desktop, UpdateState::None);
        assert!(node(RESTART).is_none());
        assert!(node(CHECK).is_some());
    }

    /// Check now starts a check, and is unavailable while one runs.
    #[gpui::test]
    fn check_now_runs_a_check_unless_one_is_under_way(cx: &mut TestAppContext) {
        let desktop = FakeApp::new(true, UpdateState::Idle);
        let cx = general(cx, Some(Arc::clone(&desktop)));
        click(cx, CHECK);
        assert_eq!(desktop.calls(), [Call::CheckForUpdates]);
        for busy in [
            UpdateState::Checking,
            UpdateState::Downloading { percent: 10.0 },
        ] {
            report(cx, &desktop, busy);
            assert!(!node(CHECK).unwrap().enabled, "unavailable while it runs");
            click(cx, CHECK);
        }
        assert_eq!(
            desktop.calls(),
            [Call::CheckForUpdates],
            "a pressed unavailable button does nothing"
        );
    }

    /// A build that can't update itself says so, and offers no control.
    #[gpui::test]
    fn a_build_that_cannot_update_offers_no_control(cx: &mut TestAppContext) {
        let desktop = FakeApp::new(true, UpdateState::Unsupported);
        general(cx, Some(desktop));
        assert_eq!(text(STATUS), "This build doesn't update itself.");
        assert!(node(CHECK).is_none());
        assert!(node(RESTART).is_none());
        assert!(node(DOWNLOAD).is_none());
    }

    /// Plan 0.7.C1: on a Mac, Keep running is selected by default and choosing Quit saves to `desktop-ui.json`;
    /// Windows keeps today's tray sentence with no radio group.
    #[gpui::test]
    fn mac_close_behavior_defaults_to_keep_running_and_saves_quit_while_windows_keeps_tray_copy(
        cx: &mut TestAppContext,
    ) {
        let root = desktop_host::owner_safety::test_root().unwrap();
        let desktop = FakeApp::new(false, UpdateState::Idle);
        let cx = general(cx, Some(desktop));
        cx.update(|_, cx| {
            cx.set_global(crate::live::DeviceFile(Arc::new(
                crate::live::LocalSettings::load(root.path()),
            )));
        });
        set_chrome(cx, Chrome::Mac);

        assert!(node(CLOSE_GROUP).is_some());
        assert!(
            node(CLOSE_KEEP).unwrap().toggled,
            "Keep running is selected by default"
        );
        assert!(!node(CLOSE_QUIT).unwrap().toggled);
        assert!(node(CLOSING).is_none());

        click(cx, CLOSE_QUIT);
        cx.run_until_parked();
        assert!(node(CLOSE_QUIT).unwrap().toggled);
        assert!(!node(CLOSE_KEEP).unwrap().toggled);
        assert_eq!(
            desktop_host::device_settings::load_or_import(root.path()).close_behavior,
            CloseBehavior::Quit
        );
        assert!(node(CLOSE_PROBLEM).is_none());

        set_chrome(cx, Chrome::Windows);
        assert!(node(CLOSE_GROUP).is_none(), "Windows has no radio group");
        assert!(
            node(CLOSING).is_none(),
            "Windows has no settings.general.closing group"
        );
        assert_eq!(
            CLOSING_WINDOWS,
            "Tjommie keeps running in this device's tray. Choose Quit from the tray to stop it."
        );
    }

    /// Plan 0.7.C1: a close-window choice that can't be written to disk still shows for this run and says so.
    #[gpui::test]
    fn mac_close_behavior_says_when_the_save_fails(cx: &mut TestAppContext) {
        let root = desktop_host::owner_safety::test_root().unwrap();
        let blocked = root.path().join("not-a-folder");
        std::fs::write(&blocked, b"").unwrap();
        let desktop = FakeApp::new(false, UpdateState::Idle);
        let cx = general(cx, Some(desktop));
        cx.update(|_, cx| {
            cx.set_global(crate::live::DeviceFile(Arc::new(
                crate::live::LocalSettings::load(&blocked),
            )));
        });
        set_chrome(cx, Chrome::Mac);

        click(cx, CLOSE_QUIT);
        draw(cx);
        assert!(node(CLOSE_QUIT).unwrap().toggled, "kept for this run");
        assert_eq!(
            text(CLOSE_PROBLEM),
            "This device could not save the close-window choice."
        );
    }

    /// Plan 0.7.L1: each `LoginItemStatus` renders on a Mac as specified, Open Login Items reaches the opener for
    /// RequiresApproval, and Unavailable disables the switch with the reason.
    #[gpui::test]
    fn mac_login_item_renders_each_status_and_opens_login_items_on_approval(
        cx: &mut TestAppContext,
    ) {
        let desktop = FakeApp::new(false, UpdateState::Idle);
        let cx = general_with_chrome(cx, Some(Arc::clone(&desktop)), Chrome::Mac);
        let (_urls, panes) = install_openers(cx, Ok(()), Ok(()));
        draw(cx);

        desktop.set_status(LoginItemStatus::Enabled);
        refocus(cx);
        assert!(node(SWITCH).unwrap().toggled);
        assert_eq!(text(LOGIN_STATUS), LOGIN_MAC);
        assert!(node(OPEN_LOGIN_ITEMS).is_none());

        desktop.set_status(LoginItemStatus::Disabled);
        refocus(cx);
        assert!(!node(SWITCH).unwrap().toggled);
        assert_eq!(text(LOGIN_STATUS), LOGIN_MAC);
        assert!(node(OPEN_LOGIN_ITEMS).is_none());

        // Registered and waiting for macOS's approval: the switch is on, so the person can turn it off again
        // (Truthsayer finding 5).
        desktop.set_status(LoginItemStatus::RequiresApproval);
        refocus(cx);
        assert!(node(SWITCH).unwrap().toggled);
        assert_eq!(text(LOGIN_STATUS), REQUIRES_APPROVAL);
        assert!(node(OPEN_LOGIN_ITEMS).is_some());
        click(cx, OPEN_LOGIN_ITEMS);
        assert_eq!(*panes.lock().unwrap(), [SettingsPane::LoginItems]);

        let reason = "Move Tjommie to Applications first, then turn this on.";
        desktop.set_status(LoginItemStatus::Unavailable(reason.to_owned()));
        refocus(cx);
        assert!(!node(SWITCH).unwrap().toggled);
        assert_eq!(text(LOGIN_STATUS), reason);
        assert!(node(OPEN_LOGIN_ITEMS).is_none());
        click(cx, SWITCH);
        assert!(
            desktop.calls().is_empty(),
            "disabled switch ignores presses"
        );
    }

    /// Plan 0.7.L1: toggling on a Mac saves `start_at_login` to `desktop-ui.json`, and drift shows the inline notice
    /// only when stored is `Some(true)` and macOS dropped the login item (Disabled); waiting for approval has the row's
    /// own Open Login Items instead.
    #[gpui::test]
    fn mac_login_item_stores_choice_and_shows_drift_notice_only_when_drifted(
        cx: &mut TestAppContext,
    ) {
        let root = desktop_host::owner_safety::test_root().unwrap();
        let desktop = FakeApp::new(false, UpdateState::Idle);
        cx.update(|cx| {
            cx.set_global(crate::live::DeviceFile(Arc::new(
                crate::live::LocalSettings::load(root.path()),
            )));
        });
        let cx = general_with_chrome(cx, Some(Arc::clone(&desktop)), Chrome::Mac);
        let (_urls, panes) = install_openers(cx, Ok(()), Ok(()));
        draw(cx);

        // No stored preference yet -> no drift notice.
        assert!(node(DRIFT).is_none());

        // Toggling on saves `start_at_login: Some(true)` and leaves no drift notice while Enabled.
        click(cx, SWITCH);
        cx.run_until_parked();
        assert_eq!(desktop.calls(), [Call::SetLoginItem(true)]);
        assert_eq!(
            desktop_host::device_settings::load_or_import(root.path()).start_at_login,
            Some(true)
        );
        assert!(node(DRIFT).is_none());

        // macOS drops the registration after an update -> drift notice appears with both pills.
        desktop.set_status(LoginItemStatus::Disabled);
        refocus(cx);
        assert_eq!(text(DRIFT), DRIFT_NOTICE);
        assert!(node(DRIFT_TURN_ON).is_some());
        assert!(node(DRIFT_OPEN).is_some());

        click(cx, DRIFT_OPEN);
        assert_eq!(*panes.lock().unwrap(), [SettingsPane::LoginItems]);

        // Turning it on again calls `set_login_item(true)` and clears the drift notice.
        click(cx, DRIFT_TURN_ON);
        cx.run_until_parked();
        assert_eq!(
            desktop.calls(),
            [Call::SetLoginItem(true), Call::SetLoginItem(true)]
        );
        assert!(node(DRIFT).is_none());

        // Turned on in this session and macOS asks for approval: the row's own Open Login Items says so, with no
        // "after this update" notice and no second button (Truthsayer finding 5).
        desktop.set_status(LoginItemStatus::RequiresApproval);
        refocus(cx);
        assert!(node(DRIFT).is_none(), "approval is not drift");
        assert_eq!(ids("settings.general.open_login_items").len(), 1);

        // Toggling off stores `Some(false)` and never shows the drift notice.
        desktop.set_status(LoginItemStatus::Enabled);
        refocus(cx);
        click(cx, SWITCH);
        cx.run_until_parked();
        assert_eq!(
            desktop_host::device_settings::load_or_import(root.path()).start_at_login,
            Some(false)
        );
        assert!(node(DRIFT).is_none());
    }

    /// Plan 0.7.U1: `Available` shows the version, the primary Download pill (reaching the injectable opener) and the
    /// Mac ad-hoc signing note; an opener error shows under the row; `None` and `Checking` keep Check now.
    #[gpui::test]
    fn mac_update_available_shows_download_and_note_and_reports_opener_errors(
        cx: &mut TestAppContext,
    ) {
        let url = "https://github.com/tsnyders/tjommie/releases/download/v0.7.2/Tjommie-0.7.2.dmg";
        let desktop = FakeApp::new(
            false,
            UpdateState::Available {
                version: "0.7.2".to_owned(),
                download_url: url.to_owned(),
            },
        );
        let cx = general(cx, Some(Arc::clone(&desktop)));
        let (urls, _panes) = install_openers(cx, Ok(()), Ok(()));
        set_chrome(cx, Chrome::Mac);

        assert_eq!(text(STATUS), "Update available: v0.7.2");
        assert!(node(DOWNLOAD).is_some());
        assert!(node(CHECK).is_none());
        assert!(node(RESTART).is_none());
        assert_eq!(text(UPDATE_NOTE), MAC_UPDATE_NOTE);

        click(cx, DOWNLOAD);
        assert_eq!(*urls.lock().unwrap(), [url]);
        assert!(node(UPDATE_PROBLEM).is_none());

        // Opener failure shows under the row.
        let _ = install_openers(cx, Err("macOS could not open that.".to_owned()), Ok(()));
        click(cx, DOWNLOAD);
        assert_eq!(
            text(UPDATE_PROBLEM),
            "Couldn't open the download: macOS could not open that."
        );

        // `None` shows enabled Check now; `Checking` disables it; neither shows the Mac download note.
        report(cx, &desktop, UpdateState::None);
        assert!(node(CHECK).unwrap().enabled);
        assert!(node(DOWNLOAD).is_none());
        assert!(node(UPDATE_NOTE).is_none());

        report(cx, &desktop, UpdateState::Checking);
        assert!(!node(CHECK).unwrap().enabled);

        // Windows never shows the Mac update note.
        set_chrome(cx, Chrome::Windows);
        report(
            cx,
            &desktop,
            UpdateState::Ready {
                version: "0.7.2".to_owned(),
            },
        );
        assert!(node(RESTART).is_some());
        assert!(node(UPDATE_NOTE).is_none());
    }

    /// Plan 0.7.L1: Mac login status is cached in view state; drawing General several times queries it once,
    /// and regaining window focus queries it again.
    #[gpui::test]
    fn mac_login_status_is_cached_across_draws_and_refreshes_on_focus(cx: &mut TestAppContext) {
        let desktop = FakeApp::new(false, UpdateState::Idle);
        let cx = general_with_chrome(cx, Some(Arc::clone(&desktop)), Chrome::Mac);
        draw(cx);
        assert_eq!(
            desktop.status_queries(),
            1,
            "first draw of General queries status once"
        );
        assert!(!node(SWITCH).unwrap().toggled);

        for _ in 0..3 {
            cx.update(|_, cx| cx.refresh_windows());
            draw(cx);
        }
        assert_eq!(
            desktop.status_queries(),
            1,
            "drawing General again must not query the status"
        );

        // External change (e.g. System Settings) is not polled on redraw, only on focus regain.
        desktop.set_status(LoginItemStatus::Enabled);
        cx.update(|_, cx| cx.refresh_windows());
        draw(cx);
        assert_eq!(desktop.status_queries(), 1);
        assert!(!node(SWITCH).unwrap().toggled);

        cx.update(|window, _| window.activate_window());
        draw(cx);
        assert_eq!(
            desktop.status_queries(),
            2,
            "regaining window focus queries the status again"
        );
        assert!(node(SWITCH).unwrap().toggled);

        // Losing focus does not query; regaining focus again does.
        cx.deactivate_window();
        draw(cx);
        assert_eq!(desktop.status_queries(), 2);

        desktop.set_status(LoginItemStatus::Disabled);
        cx.update(|window, _| window.activate_window());
        draw(cx);
        assert_eq!(desktop.status_queries(), 3);
        assert!(!node(SWITCH).unwrap().toggled);
    }

    /// Plan 0.7.L1: Mac toggle and drift retry run `set_login_item` off the UI thread, disable the switch
    /// and "Turn on again" while pending, refresh the cached status afterward, and save `start_at_login`
    /// only on success.
    #[gpui::test]
    fn mac_login_toggle_runs_off_ui_thread_disables_controls_while_pending_and_refreshes_status(
        cx: &mut TestAppContext,
    ) {
        let root = desktop_host::owner_safety::test_root().unwrap();
        let desktop = FakeApp::new(false, UpdateState::Idle);
        cx.update(|cx| {
            cx.set_global(crate::live::DeviceFile(Arc::new(
                crate::live::LocalSettings::load(root.path()),
            )));
        });
        let cx = general_with_chrome(cx, Some(Arc::clone(&desktop)), Chrome::Mac);
        draw(cx);
        assert_eq!(desktop.status_queries(), 1);

        // Toggle on: must not call set_login_item synchronously on the UI thread.
        click_on_ui_thread(cx, SWITCH);
        assert!(
            desktop.calls().is_empty(),
            "set_login_item must not run on the UI thread"
        );
        // Redraw while pending (without running background tasks): a second click does nothing.
        cx.update(|window, cx| window.draw(cx).clear(cx));
        click_on_ui_thread(cx, SWITCH);

        // Settle the background task: only one call ran, status was refreshed, and preference saved.
        draw(cx);
        assert_eq!(desktop.calls(), [Call::SetLoginItem(true)]);
        assert_eq!(
            desktop.status_queries(),
            2,
            "status is read again after toggle finishes"
        );
        assert!(node(SWITCH).unwrap().toggled);
        assert_eq!(
            desktop_host::device_settings::load_or_import(root.path()).start_at_login,
            Some(true)
        );

        // Simulate drift -> refocus -> drift card appears.
        desktop.set_status(LoginItemStatus::Disabled);
        refocus(cx);
        assert_eq!(desktop.status_queries(), 3);
        assert!(node(DRIFT_TURN_ON).unwrap().enabled);

        // Press "Turn on again" without running background tasks.
        click_on_ui_thread(cx, DRIFT_TURN_ON);
        assert_eq!(
            desktop.calls(),
            [Call::SetLoginItem(true)],
            "drift retry must not run on the UI thread"
        );
        cx.update(|window, cx| window.draw(cx).clear(cx));
        assert!(
            !node(DRIFT_TURN_ON).unwrap().enabled,
            "Turn on again is disabled while pending"
        );
        // Neither Turn on again nor the switch can start a second call while pending.
        click_on_ui_thread(cx, DRIFT_TURN_ON);
        click_on_ui_thread(cx, SWITCH);

        draw(cx);
        assert_eq!(
            desktop.calls(),
            [Call::SetLoginItem(true), Call::SetLoginItem(true)]
        );
        assert_eq!(desktop.status_queries(), 4);
        assert!(node(DRIFT).is_none());

        // A failed toggle shows the error, refreshes status, and does NOT overwrite start_at_login.
        *desktop.refuses.lock().unwrap() = Some("Permission denied.".to_owned());
        click(cx, SWITCH);
        assert_eq!(
            text(PROBLEM),
            "Couldn't change this setting: Permission denied."
        );
        assert_eq!(
            desktop_host::device_settings::load_or_import(root.path()).start_at_login,
            Some(true),
            "start_at_login is saved only on success"
        );
        assert_eq!(desktop.status_queries(), 5);
    }

    /// Plan 0.7.L1: a failed save of `start_at_login` is shown through the login problem line.
    #[gpui::test]
    fn mac_login_failed_save_shows_problem_line(cx: &mut TestAppContext) {
        let root = desktop_host::owner_safety::test_root().unwrap();
        let blocked = root.path().join("not-a-folder");
        std::fs::write(&blocked, b"").unwrap();
        let desktop = FakeApp::new(false, UpdateState::Idle);
        cx.update(|cx| {
            cx.set_global(crate::live::DeviceFile(Arc::new(
                crate::live::LocalSettings::load(&blocked),
            )));
        });
        let cx = general_with_chrome(cx, Some(Arc::clone(&desktop)), Chrome::Mac);
        draw(cx);
        assert!(node(PROBLEM).is_none());

        click(cx, SWITCH);
        let problem_text = node(PROBLEM)
            .expect("failed save of start_at_login must show the problem line")
            .text;
        assert!(
            problem_text.starts_with("Couldn't change this setting: "),
            "unexpected problem text: {problem_text}"
        );
    }

    /// Windows keeps v0.7.0's General section: no `settings.general.closing` group, 0.7.0 copy literals,
    /// and a synchronous login switch.
    #[gpui::test]
    fn windows_general_matches_070_with_no_closing_group_and_synchronous_login(
        cx: &mut TestAppContext,
    ) {
        let desktop = FakeApp::new(true, UpdateState::Idle);
        let cx = general_with_chrome(cx, Some(Arc::clone(&desktop)), Chrome::Windows);
        assert!(
            node(CLOSING).is_none(),
            "Windows has no settings.general.closing accessibility group"
        );
        assert!(node(CLOSE_GROUP).is_none());
        assert_eq!(
            CLOSING_WINDOWS,
            "Tjommie keeps running in this device's tray. Choose Quit from the tray to stop it."
        );
        assert_eq!(
            node(SWITCH).unwrap().text,
            "Start Tjommie when you sign in to Windows"
        );
        assert!(node(STATUS).is_some());
        assert!(node(UPDATE_NOTE).is_none());
        assert!(node(UPDATE_PROBLEM).is_none());

        // Windows login row stays synchronous as in 0.7.0.
        click_on_ui_thread(cx, SWITCH);
        assert_eq!(
            desktop.calls(),
            [Call::SetLoginItem(false)],
            "Windows login switch runs synchronously"
        );
    }

    /// Plan 0.7.L1: leaving General mid-toggle and returning keeps pending state (preventing a second
    /// concurrent call) and preserves the updated status when the toggle finishes while away.
    #[gpui::test]
    fn mac_login_leaving_and_returning_to_general_mid_toggle_keeps_pending_and_status(
        cx: &mut TestAppContext,
    ) {
        let root = desktop_host::owner_safety::test_root().unwrap();
        let file = crate::live::LocalSettings::load(root.path());
        file.try_update(|stored| stored.start_at_login = Some(true))
            .unwrap();
        cx.update(|cx| cx.set_global(crate::live::DeviceFile(Arc::new(file))));
        let desktop = FakeApp::new(false, UpdateState::Idle);
        let cx = general_with_chrome(cx, Some(Arc::clone(&desktop)), Chrome::Mac);
        draw(cx);
        assert_eq!(desktop.status_queries(), 1);

        // Start a toggle from the drift card without running background tasks.
        click_on_ui_thread(cx, DRIFT_TURN_ON);

        // Leave General and come back while the toggle is still pending.
        cx.update(|_, cx| cx.navigate(Route::Settings(Section::Appearance)));
        cx.update(|window, cx| window.draw(cx).clear(cx));
        cx.update(|_, cx| cx.navigate(Route::Settings(Section::General)));
        cx.update(|window, cx| window.draw(cx).clear(cx));
        assert!(desktop.calls().is_empty(), "the toggle has not run yet");

        // The first frame back still has the status and still holds the pending toggle.
        assert!(
            !node(DRIFT_TURN_ON)
                .expect("the cached status must survive leaving General")
                .enabled,
            "Turn on again stays disabled while the toggle is pending"
        );
        click_on_ui_thread(cx, DRIFT_TURN_ON);
        click_on_ui_thread(cx, SWITCH);

        // Settle background work: only one call ran, no read for coming back mid-toggle, status is now on.
        draw(cx);
        assert_eq!(
            desktop.calls(),
            [Call::SetLoginItem(true)],
            "returning to General mid-toggle must not allow a second concurrent call"
        );
        assert_eq!(
            desktop.status_queries(),
            2,
            "coming back mid-toggle must not read: the toggle reads when it finishes"
        );
        assert!(node(SWITCH).unwrap().toggled);

        // Toggle off, leave General, let the background toggle finish while away, then return.
        click_on_ui_thread(cx, SWITCH);
        cx.update(|_, cx| cx.navigate(Route::Settings(Section::Appearance)));
        draw(cx);
        cx.update(|_, cx| cx.navigate(Route::Settings(Section::General)));
        draw(cx);
        assert_eq!(
            desktop.calls(),
            [Call::SetLoginItem(true), Call::SetLoginItem(false)]
        );
        assert_eq!(
            desktop.status_queries(),
            4,
            "the toggle's read, then one when General is opened again"
        );
        assert!(
            !node(SWITCH).unwrap().toggled,
            "returning after a toggle finished while away must show the updated status"
        );
    }

    /// Plan 0.7.L1: a read still in flight when a toggle starts must not overwrite the cached status.
    #[gpui::test]
    fn mac_login_in_flight_refresh_does_not_overwrite_status_after_toggle_starts(
        cx: &mut TestAppContext,
    ) {
        let desktop = FakeApp::new(false, UpdateState::Idle);
        let cx = general_with_chrome(cx, Some(Arc::clone(&desktop)), Chrome::Mac);
        draw(cx);
        assert_eq!(desktop.status_queries(), 1);

        // A read whose answer would show RequiresApproval, queued and not yet run. It is queued directly: the test
        // window delivers its activation only once tasks run, which is after the toggle has started.
        desktop.set_status(LoginItemStatus::RequiresApproval);
        let login = cx.update(|_, cx| cx.global::<MacLoginGlobal>().0.clone());
        let app: Arc<dyn DesktopApp> = desktop.clone();
        login.update(cx, |state, cx| state.refresh(app, cx));
        assert_eq!(desktop.status_queries(), 1, "the read has not run yet");

        // The toggle panics, so it brings no status of its own and only the older read could change it.
        desktop.set_panic_on_set(true);
        click_on_ui_thread(cx, SWITCH);
        draw(cx);

        assert_eq!(desktop.status_queries(), 2, "the older read did run");
        assert_eq!(
            text(LOGIN_STATUS),
            LOGIN_MAC,
            "a read started before a toggle must be discarded"
        );
        assert!(!node(SWITCH).unwrap().toggled);
    }

    /// Plan 0.7.L1: if the background toggle task panics, `pending` clears so the switch can be used again.
    #[gpui::test]
    fn mac_login_pending_clears_when_background_toggle_panics(cx: &mut TestAppContext) {
        let desktop = FakeApp::new(false, UpdateState::Idle);
        let cx = general_with_chrome(cx, Some(Arc::clone(&desktop)), Chrome::Mac);
        draw(cx);

        desktop.set_panic_on_set(true);
        click_on_ui_thread(cx, SWITCH);
        cx.update(|window, cx| window.draw(cx).clear(cx));
        draw(cx);
        assert_eq!(desktop.calls(), [Call::SetLoginItem(true)]);
        assert!(!node(SWITCH).unwrap().toggled);

        // Pending must have cleared: a subsequent toggle succeeds normally.
        desktop.set_panic_on_set(false);
        click(cx, SWITCH);
        assert_eq!(
            desktop.calls(),
            [Call::SetLoginItem(true), Call::SetLoginItem(true)],
            "pending must clear after a panicking background toggle so the switch works again"
        );
        assert!(node(SWITCH).unwrap().toggled);
    }

    /// Plan 0.7.L1: opening General again reads the status again, so a change made in System Settings while another
    /// section was shown (no General to see the window regain focus) is not left stale.
    #[gpui::test]
    fn mac_login_status_is_read_again_when_general_is_opened_again(cx: &mut TestAppContext) {
        let desktop = FakeApp::new(false, UpdateState::Idle);
        let cx = general_with_chrome(cx, Some(Arc::clone(&desktop)), Chrome::Mac);
        draw(cx);
        assert_eq!(desktop.status_queries(), 1);

        cx.update(|_, cx| cx.navigate(Route::Settings(Section::Appearance)));
        draw(cx);
        desktop.set_status(LoginItemStatus::Enabled);
        cx.update(|_, cx| cx.navigate(Route::Settings(Section::General)));
        draw(cx);
        draw(cx);

        assert_eq!(desktop.status_queries(), 2);
        assert!(node(SWITCH).unwrap().toggled);
    }

    /// Plan 0.7.L1: a read that finds the same status redraws nothing; one that finds a change redraws General.
    #[gpui::test]
    fn mac_login_read_redraws_only_when_the_status_changed(cx: &mut TestAppContext) {
        let desktop = FakeApp::new(false, UpdateState::Idle);
        let cx = general_with_chrome(cx, Some(Arc::clone(&desktop)), Chrome::Mac);
        draw(cx);
        let login = cx.update(|_, cx| cx.global::<MacLoginGlobal>().0.clone());
        let read = |cx: &mut VisualTestContext| {
            let app: Arc<dyn DesktopApp> = desktop.clone();
            login.update(cx, |state, cx| state.refresh(app, cx));
            cx.run_until_parked();
        };

        let drawn = desktop.draws();
        read(cx);
        assert_eq!(desktop.status_queries(), 2);
        assert_eq!(desktop.draws(), drawn, "an unchanged status draws nothing");

        desktop.set_status(LoginItemStatus::Enabled);
        read(cx);
        assert!(desktop.draws() > drawn, "a changed status draws General");
        assert!(node(SWITCH).unwrap().toggled);
    }

    fn connected_host_row(
        cx: &mut TestAppContext,
        chrome: Chrome,
        host: Option<&str>,
    ) -> Option<String> {
        cx.update(|cx| cx.set_global(chrome));
        let host = host.map(str::to_owned);
        let state = crate::model::state::AppState {
            host,
            ..state(vec![], vec![], vec![])
        };
        app(cx, Route::Settings(Section::General), state, FakeRpc::new());
        assert!(crate::ui::testing::node("settings.general.title").is_some());
        crate::ui::testing::node("settings.general.host_settings").map(|node| node.text)
    }

    fn isolation_row(
        cx: &mut TestAppContext,
        chrome: Chrome,
        host: Option<&str>,
    ) -> Option<String> {
        connected_host_row(cx, chrome, host);
        node("settings.general.isolation").map(|node| node.text)
    }

    /// The quiet isolation row (plan M3, L2): on This Mac only, never on a PC host or a Windows client.
    #[gpui::test]
    fn the_isolation_row_shows_on_this_mac(cx: &mut TestAppContext) {
        assert_eq!(
            isolation_row(cx, Chrome::Mac, None).as_deref(),
            Some(
                "Worker isolation: not available on macOS yet. Agents on this Mac run under your Mac account, with your files. Isolating them is planned."
            )
        );
    }

    #[gpui::test]
    fn the_isolation_row_is_absent_on_a_mac_paired_with_a_pc(cx: &mut TestAppContext) {
        assert_eq!(isolation_row(cx, Chrome::Mac, Some("pc-1")), None);
    }

    #[gpui::test]
    fn the_isolation_row_is_absent_on_windows(cx: &mut TestAppContext) {
        assert_eq!(isolation_row(cx, Chrome::Windows, None), None);
    }

    #[test]
    fn this_macs_host_row_names_no_host_pc() {
        assert!(!super::HOST_SETTINGS_THIS_MAC.contains("PC"));
        assert!(!super::HOST_SETTINGS_THIS_MAC.contains("Windows"));
    }

    /// Plan 0.7.S1: on a Mac paired with a PC, General names every section the PC owns, Logins included.
    #[gpui::test]
    fn a_mac_remote_lists_every_host_owned_section(cx: &mut TestAppContext) {
        assert_eq!(
            connected_host_row(cx, Chrome::Mac, Some("pc-1")).as_deref(),
            Some(
                "Connected host settings. Logins, Agents, Accounts, Usage and Devices belong to the selected host PC, and Diagnostics checks it too. Switching PCs changes those sections."
            )
        );
    }

    #[gpui::test]
    fn a_windows_client_keeps_071s_host_row(cx: &mut TestAppContext) {
        assert_eq!(connected_host_row(cx, Chrome::Windows, Some("pc-1")), None);
    }

    #[gpui::test]
    fn a_macs_own_general_keeps_071s_host_row(cx: &mut TestAppContext) {
        assert_eq!(connected_host_row(cx, Chrome::Mac, None), None);
    }

    /// The Connected host settings words drawn off a paired Mac are `c29756e`'s; on one they list every host section.
    #[test]
    fn the_host_row_is_071s_off_a_paired_mac_and_lists_every_host_section_on_one() {
        assert_eq!(
            super::host_settings_text(false),
            "Agents, Accounts, Usage and Devices refer to the selected host PC. Switching PCs changes those sections."
        );
        assert_eq!(
            super::host_settings_text(true),
            "Logins, Agents, Accounts, Usage and Devices belong to the selected host PC, and Diagnostics checks it too. Switching PCs changes those sections."
        );
    }

    #[gpui::test]
    fn the_keep_awake_switch_stores_the_choice(cx: &mut gpui::TestAppContext) {
        const AWAKE: &str = "settings.general.keep_awake";
        let root = desktop_host::owner_safety::test_root().unwrap();
        cx.update(|cx| {
            cx.set_global(crate::live::DeviceFile(Arc::new(
                crate::live::LocalSettings::load(root.path()),
            )));
        });
        let cx = general(cx, None);
        assert!(!node(AWAKE).expect("the switch is on screen").toggled);
        for on in [true, false] {
            click(cx, AWAKE);
            cx.run_until_parked();
            draw(cx);
            assert_eq!(node(AWAKE).unwrap().toggled, on);
            assert_eq!(
                desktop_host::device_settings::load_or_import(root.path()).keep_awake,
                on
            );
        }
    }
}
