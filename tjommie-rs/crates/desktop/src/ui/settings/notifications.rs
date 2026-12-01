//! Notifications in Settings (Phase 3 plan T5.5; `settings/device-settings.tsx (NotificationsSection)`; plan 0.7.N1).
//! On Windows, Windows controls notification permission and sound; Tjommie's own window shows the notices. On a Mac,
//! this section shows the live macOS Notification Center permission, opens System Settings → Notifications, and saves
//! this Mac's master switch, sound choice, and five per-kind banner switches to `desktop-ui.json`.

#[cfg(target_os = "macos")]
use std::sync::Arc;

#[cfg(target_os = "macos")]
use desktop_host::device_settings::NotificationPrefs;
#[cfg(target_os = "macos")]
use desktop_host::links::{SettingsPane, open_system_settings};
#[cfg(target_os = "macos")]
use desktop_host::shell::notify::{Authorization, authorization_status};
use gpui::{AnyElement, App, IntoElement, ParentElement as _, Window};
#[cfg(target_os = "macos")]
use gpui::{
    AppContext as _, Context, Global, InteractiveElement as _, Role, SharedString,
    StatefulInteractiveElement as _, Styled as _, Subscription, Toggled, div, px,
};

#[cfg(target_os = "macos")]
use crate::guard::{guarded, guarded_async};
#[cfg(target_os = "macos")]
use crate::semantic::{SemanticDisabled as _, SemanticExt as _};
#[cfg(target_os = "macos")]
use crate::ui::fields::problem;
#[cfg(target_os = "macos")]
use crate::ui::primitives::button::Pill;
#[cfg(target_os = "macos")]
use crate::ui::primitives::focus_handle;
use crate::ui::primitives::settings_row::SettingsRow;
#[cfg(target_os = "macos")]
use crate::ui::primitives::toggle::Toggle;
#[cfg(target_os = "macos")]
use crate::ui::style::{TypeExt as _, hsla, palette, r, theme};

/// How this Mac's notification permission is read (plan 0.7.N1). Production calls
/// `desktop_host::shell::notify::authorization_status` off the UI thread; a test sets this global so it can check each
/// `Authorization` state without talking to the real `UNUserNotificationCenter`.
#[cfg(target_os = "macos")]
struct PermissionQuery(Arc<dyn Fn() -> Authorization + Send + Sync>);

#[cfg(target_os = "macos")]
impl Global for PermissionQuery {}

/// Whether the last notification preference change could not be written to `desktop-ui.json`.
#[cfg(target_os = "macos")]
#[derive(Default)]
struct Unsaved(bool);

#[cfg(target_os = "macos")]
impl Global for Unsaved {}

/// The live macOS notification permission readout, queried off the UI thread when the section opens and again whenever
/// the window regains focus (after a trip to System Settings → Notifications).
#[cfg(target_os = "macos")]
struct Permission {
    status: Option<Authorization>,
    was_active: bool,
    reads: u64,
    _activation: Subscription,
}

#[cfg(target_os = "macos")]
impl Permission {
    fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let activation = cx.observe_window_activation(window, |this, window, cx| {
            guarded("refresh macOS notification permission on focus", || {
                let active = window.is_window_active();
                if active && !this.was_active {
                    this.refresh(cx);
                }
                this.was_active = active;
            });
        });
        let mut permission = Self {
            status: None,
            was_active: window.is_window_active(),
            reads: 0,
            _activation: activation,
        };
        permission.refresh(cx);
        permission
    }

    fn refresh(&mut self, cx: &mut Context<Self>) {
        self.reads += 1;
        let read = self.reads;
        let query = cx
            .try_global::<PermissionQuery>()
            .map(|query| Arc::clone(&query.0))
            .unwrap_or_else(|| Arc::new(authorization_status));
        let answer = cx.background_spawn(async move { query() });
        cx.spawn(async move |this, cx| {
            guarded_async("read macOS notification permission", async move {
                let status = answer.await;
                let _ = this.update(cx, |this, cx| {
                    if this.reads == read {
                        this.status = Some(status);
                        cx.notify();
                    }
                });
            })
            .await;
        })
        .detach();
    }
}

#[cfg(target_os = "macos")]
fn permission_words(status: Option<Authorization>) -> &'static str {
    match status {
        Some(Authorization::Authorized) => "Allowed",
        Some(Authorization::Denied) => "Turned off in System Settings",
        Some(Authorization::NotDetermined) => "Not asked yet",
        Some(Authorization::NotBundled) => "Available in the installed app",
        None => "Checking…",
    }
}

#[cfg(target_os = "macos")]
fn current_prefs(cx: &App) -> NotificationPrefs {
    cx.try_global::<crate::live::DeviceFile>()
        .map(|file| file.0.read().notifications)
        .unwrap_or_default()
}

/// Saves a notification preference change on this Mac, off the UI thread. As in `appearance::choose`, a failed save
/// keeps the in-memory change for this run and shows an inline problem line.
#[cfg(target_os = "macos")]
fn update_prefs(change: impl FnOnce(&mut NotificationPrefs) + Send + 'static, cx: &mut App) {
    let Some(file) = cx.try_global::<crate::live::DeviceFile>() else {
        return;
    };
    let file = Arc::clone(&file.0);
    let write = cx.background_spawn(async move {
        file.try_update(|stored| {
            change(&mut stored.notifications);
        })
    });
    cx.spawn(async move |cx| {
        guarded_async(
            "say whether the notification choice was saved",
            async move {
                let failed = write.await.is_err();
                cx.update(|cx| {
                    cx.set_global(Unsaved(failed));
                    cx.refresh_windows();
                });
            },
        )
        .await;
    })
    .detach();
}

/// A switch row that can be disabled while the master **Notifications** switch is off: when disabled, it still shows
/// its saved on/off value, dims to 0.38, leaves the Tab order, and ignores clicks and keys (plan 0.7.N1).
#[cfg(target_os = "macos")]
fn switch_control(
    id: &'static str,
    label: &'static str,
    on: bool,
    enabled: bool,
    set: fn(&mut NotificationPrefs, bool),
    window: &mut Window,
    cx: &mut App,
) -> AnyElement {
    if enabled {
        return Toggle::new(id, label, on)
            .on_toggle(move |next, _, cx| {
                update_prefs(move |prefs| set(prefs, next), cx);
            })
            .into_any_element();
    }
    let focus = focus_handle(id, window, cx).tab_stop(false);
    let colors = palette(cx);
    let (track, edge, color) = if on {
        (
            colors.action.primary,
            colors.action.primary,
            colors.on.primary,
        )
    } else {
        (
            colors.surface.raised,
            colors.line.field,
            colors.text.secondary,
        )
    };
    let (knob, left, top) = if on { (16., 19., 2.5) } else { (14., 4., 3.5) };
    div()
        .semantic(id, Role::Switch)
        .aria_label(SharedString::from(format!("{label}, unavailable")))
        .aria_toggled(if on { Toggled::True } else { Toggled::False })
        .semantic_disabled(true)
        .track_focus(&focus)
        .relative()
        .flex_none()
        .w(r(40.))
        .h(r(24.))
        .rounded_full()
        .border(px(1.5))
        .border_color(hsla(edge))
        .bg(hsla(track))
        .opacity(0.38)
        .cursor_default()
        .child(
            div()
                .debug_selector(move || format!("{id}.knob"))
                .absolute()
                .left(r(left))
                .top(r(top))
                .size(r(knob))
                .rounded_full()
                .bg(hsla(color)),
        )
        .into_any_element()
}

#[cfg(target_os = "macos")]
pub(super) fn section(window: &mut Window, cx: &mut App) -> AnyElement {
    let permission =
        window.use_keyed_state("settings.notifications.permission", cx, |window, cx| {
            Permission::new(window, cx)
        });
    let status = permission.read(cx).status;
    let status_text = permission_words(status);
    let prefs = current_prefs(cx);
    let unsaved = cx
        .try_global::<Unsaved>()
        .is_some_and(|unsaved| unsaved.0)
        .then(|| {
            problem(
                "settings.notifications.problem",
                "This device could not save the notification choice.",
                cx,
            )
        });
    let open_settings = Pill::new(
        "settings.notifications.open_settings",
        "Open macOS Notification Settings",
    )
    .small()
    .on_press(|_, cx| {
        cx.background_spawn(async move {
            if let Err(why) = open_system_settings(SettingsPane::Notifications) {
                log::warn!("Settings: macOS Notification Settings did not open ({why})");
            }
        })
        .detach();
    });
    let master = switch_control(
        "settings.notifications.enabled",
        "Notifications",
        prefs.enabled,
        true,
        |prefs, on| prefs.enabled = on,
        window,
        cx,
    );
    let sound = switch_control(
        "settings.notifications.sound",
        "Play sound",
        prefs.sound,
        true,
        |prefs, on| prefs.sound = on,
        window,
        cx,
    );
    let approval = switch_control(
        "settings.notifications.approval",
        "Approvals",
        prefs.approval,
        prefs.enabled,
        |prefs, on| prefs.approval = on,
        window,
        cx,
    );
    let limit = switch_control(
        "settings.notifications.limit",
        "Limits",
        prefs.limit,
        prefs.enabled,
        |prefs, on| prefs.limit = on,
        window,
        cx,
    );
    let routine_failed = switch_control(
        "settings.notifications.routine_failed",
        "Routine failures",
        prefs.routine_failed,
        prefs.enabled,
        |prefs, on| prefs.routine_failed = on,
        window,
        cx,
    );
    let done = switch_control(
        "settings.notifications.done",
        "Finished replies",
        prefs.done,
        prefs.enabled,
        |prefs, on| prefs.done = on,
        window,
        cx,
    );
    let failed = switch_control(
        "settings.notifications.failed",
        "Failed turns",
        prefs.failed,
        prefs.enabled,
        |prefs, on| prefs.failed = on,
        window,
        cx,
    );
    let theme = theme(cx);
    let colors = palette(cx);
    let note = "In-app badges and approval requests always stay visible inside Tjommie.";
    super::frame(
        "notifications",
        "Notifications",
        "Notification choices belong to this Mac. Tjommie shows banners when its window is not focused.",
        cx,
    )
    .child(
        super::card(cx)
            .child(
                div()
                    .semantic("settings.notifications.permission", Role::Group)
                    .aria_label(status_text)
                    .child(
                        SettingsRow::new("macOS notification permission")
                            .description(status_text)
                            .control(open_settings),
                    ),
            )
            .child(
                SettingsRow::new("Notifications")
                    .description("Show macOS notification banners when Tjommie is in the background.")
                    .control(master)
                    .ruled(),
            )
            .child(
                SettingsRow::new("Play sound")
                    .description("Play the default notification sound with each banner.")
                    .control(sound)
                    .ruled(),
            ),
    )
    .child(
        super::card(cx)
            .child(
                SettingsRow::new("Approvals")
                    .description("When an agent pauses and needs your approval.")
                    .control(approval),
            )
            .child(
                SettingsRow::new("Limits")
                    .description("When an account reaches a usage or spending limit.")
                    .control(limit)
                    .ruled(),
            )
            .child(
                SettingsRow::new("Routine failures")
                    .description("Muting this here doesn't mark the failure as seen on your PC or phone.")
                    .control(routine_failed)
                    .ruled(),
            )
            .child(
                SettingsRow::new("Finished replies")
                    .description("When an agent finishes a reply while you are away.")
                    .control(done)
                    .ruled(),
            )
            .child(
                SettingsRow::new("Failed turns")
                    .description("When an agent's turn stops with an error.")
                    .control(failed)
                    .ruled(),
            ),
    )
    .child(
        div()
            .semantic("settings.notifications.note", Role::Paragraph)
            .aria_label(note)
            .mt(r(theme.space.s12))
            .type_style(&theme.typography.desktop.small)
            .text_color(hsla(colors.text.secondary))
            .child(note),
    )
    .children(unsaved)
    .into_any_element()
}

/// The non-Mac (Windows) Notifications section copy, preserved unchanged from v0.7.0 (`2b6db08`).
#[cfg(any(not(target_os = "macos"), test))]
const WINDOWS_TITLE: &str = "Notifications";
#[cfg(any(not(target_os = "macos"), test))]
const WINDOWS_DESCRIPTION: &str = "Notification choices belong to this device. Approval requests remain available inside Tjommie.";
#[cfg(any(not(target_os = "macos"), test))]
const WINDOWS_ROW_LABEL: &str = "Desktop notifications";
#[cfg(any(not(target_os = "macos"), test))]
const WINDOWS_ROW_DESCRIPTION: &str = "Windows controls desktop notification permission and sound. Tjommie shows notifications when its window is not focused.";

#[cfg(any(not(target_os = "macos"), test))]
fn windows_section(cx: &App) -> AnyElement {
    super::frame("notifications", WINDOWS_TITLE, WINDOWS_DESCRIPTION, cx)
        .child(
            super::card(cx)
                .child(SettingsRow::new(WINDOWS_ROW_LABEL).description(WINDOWS_ROW_DESCRIPTION)),
        )
        .into_any_element()
}

#[cfg(not(target_os = "macos"))]
pub(super) fn section(_window: &mut Window, cx: &mut App) -> AnyElement {
    windows_section(cx)
}

#[cfg(test)]
mod tests {
    #[cfg(target_os = "macos")]
    use std::sync::Arc;

    #[cfg(target_os = "macos")]
    use desktop_host::device_settings::{NotificationPrefs, load_or_import};
    #[cfg(target_os = "macos")]
    use desktop_host::shell::notify::Authorization;
    use gpui::TestAppContext;

    #[cfg(target_os = "macos")]
    use crate::model::testing::FakeRpc;
    #[cfg(target_os = "macos")]
    use crate::ui::shell::route::{Route, Section};
    #[cfg(target_os = "macos")]
    use crate::ui::testing::{app, click, state, text};
    use crate::ui::testing::{draw, node};

    #[cfg(target_os = "macos")]
    use super::{PermissionQuery, permission_words};

    #[cfg(target_os = "macos")]
    const KINDS: [&str; 5] = [
        "settings.notifications.approval",
        "settings.notifications.limit",
        "settings.notifications.routine_failed",
        "settings.notifications.done",
        "settings.notifications.failed",
    ];

    /// Plan 0.7.N1: on a Mac, all seven notification switches start on by default, each toggle flips its field in
    /// `desktop-ui.json` (read back with `load_or_import`), and turning the master switch off disables the five
    /// per-kind switches while still showing their values.
    #[cfg(target_os = "macos")]
    #[gpui::test]
    fn each_toggle_saves_its_field_and_master_off_disables_the_five_kinds(cx: &mut TestAppContext) {
        let root = desktop_host::owner_safety::test_root().unwrap();
        cx.update(|cx| {
            cx.set_global(PermissionQuery(Arc::new(|| Authorization::Authorized)));
            cx.set_global(crate::live::DeviceFile(Arc::new(
                crate::live::LocalSettings::load(root.path()),
            )));
        });
        let (cx, _) = app(
            cx,
            Route::Settings(Section::Notifications),
            state(vec![], vec![], vec![]),
            FakeRpc::new(),
        );
        draw(cx);

        for id in [
            "settings.notifications.enabled",
            "settings.notifications.sound",
            "settings.notifications.approval",
            "settings.notifications.limit",
            "settings.notifications.routine_failed",
            "settings.notifications.done",
            "settings.notifications.failed",
        ] {
            let switch = node(id).unwrap_or_else(|| panic!("{id} is on screen"));
            assert!(switch.toggled, "{id} defaults to on");
            assert!(switch.enabled, "{id} starts enabled");
        }
        assert_eq!(
            text("settings.notifications.note"),
            "In-app badges and approval requests always stay visible inside Tjommie."
        );

        let saved = || load_or_import(root.path()).notifications;
        assert_eq!(saved(), NotificationPrefs::default());

        type Read = fn(&NotificationPrefs) -> bool;
        let cases: [(&'static str, Read); 6] = [
            ("settings.notifications.sound", |p| p.sound),
            ("settings.notifications.approval", |p| p.approval),
            ("settings.notifications.limit", |p| p.limit),
            ("settings.notifications.routine_failed", |p| {
                p.routine_failed
            }),
            ("settings.notifications.done", |p| p.done),
            ("settings.notifications.failed", |p| p.failed),
        ];
        for (id, field) in cases {
            click(cx, id);
            cx.run_until_parked();
            assert!(!node(id).unwrap().toggled, "{id} turned off");
            assert!(!field(&saved()), "{id} saved false to disk");

            click(cx, id);
            cx.run_until_parked();
            assert!(node(id).unwrap().toggled, "{id} turned back on");
            assert!(field(&saved()), "{id} saved true to disk");
        }

        // Turn one kind off first so we can verify disabled switches still show their own values (both on and off).
        click(cx, "settings.notifications.routine_failed");
        cx.run_until_parked();
        assert!(!saved().routine_failed);

        // Master off: saves `enabled = false` and disables the five per-kind switches while keeping their values.
        click(cx, "settings.notifications.enabled");
        cx.run_until_parked();
        assert!(!node("settings.notifications.enabled").unwrap().toggled);
        assert!(!saved().enabled);
        assert!(
            node("settings.notifications.sound").unwrap().enabled,
            "Play sound stays independent"
        );
        for id in KINDS {
            let switch = node(id).unwrap();
            assert!(!switch.enabled, "{id} is disabled while master is off");
            let expected_on = id != "settings.notifications.routine_failed";
            assert_eq!(
                switch.toggled, expected_on,
                "{id} still shows its saved value while disabled"
            );
        }
        // Clicking a disabled per-kind switch does not flip its saved value.
        click(cx, "settings.notifications.approval");
        cx.run_until_parked();
        assert!(saved().approval, "disabled switch does not change prefs");

        // Master back on: re-enables all five per-kind switches.
        click(cx, "settings.notifications.enabled");
        cx.run_until_parked();
        assert!(saved().enabled);
        for id in KINDS {
            assert!(node(id).unwrap().enabled, "{id} re-enabled");
        }
    }

    /// Plan 0.7.N1: the permission row renders the expected wording for every `Authorization` variant without touching
    /// the real notification center, and includes the **Open macOS Notification Settings** pill.
    #[cfg(target_os = "macos")]
    #[gpui::test]
    fn the_permission_row_renders_each_authorization_status(cx: &mut TestAppContext) {
        cx.update(|cx| {
            cx.set_global(PermissionQuery(Arc::new(|| Authorization::Authorized)));
        });
        let (cx, _) = app(
            cx,
            Route::Settings(Section::Notifications),
            state(vec![], vec![], vec![]),
            FakeRpc::new(),
        );
        draw(cx);
        assert_eq!(
            node("settings.notifications.open_settings").unwrap().text,
            "Open macOS Notification Settings"
        );
        // The row shows what the (injected) query answered, read off the UI thread.
        cx.run_until_parked();
        draw(cx);
        assert_eq!(text("settings.notifications.permission"), "Allowed");

        // Each answer in words, and the words while the first answer is on its way.
        let cases = [
            (Some(Authorization::Authorized), "Allowed"),
            (Some(Authorization::Denied), "Turned off in System Settings"),
            (Some(Authorization::NotDetermined), "Not asked yet"),
            (
                Some(Authorization::NotBundled),
                "Available in the installed app",
            ),
            (None, "Checking…"),
        ];
        for (status, expected) in cases {
            assert_eq!(permission_words(status), expected);
        }
    }

    /// Plan 0.7.N1: a choice that cannot be saved to `desktop-ui.json` still updates for this run and shows the problem
    /// line.
    #[cfg(target_os = "macos")]
    #[gpui::test]
    fn a_notification_choice_that_cannot_be_saved_says_so(cx: &mut TestAppContext) {
        let root = desktop_host::owner_safety::test_root().unwrap();
        let blocked = root.path().join("not-a-folder");
        std::fs::write(&blocked, b"").unwrap();
        cx.update(|cx| {
            cx.set_global(PermissionQuery(Arc::new(|| Authorization::NotBundled)));
            cx.set_global(crate::live::DeviceFile(Arc::new(
                crate::live::LocalSettings::load(&blocked),
            )));
        });
        let (cx, _) = app(
            cx,
            Route::Settings(Section::Notifications),
            state(vec![], vec![], vec![]),
            FakeRpc::new(),
        );
        draw(cx);
        assert!(node("settings.notifications.problem").is_none());
        click(cx, "settings.notifications.sound");
        draw(cx);
        assert!(!node("settings.notifications.sound").unwrap().toggled);
        assert_eq!(
            text("settings.notifications.problem"),
            "This device could not save the notification choice."
        );
    }

    /// Plan 0.7.N1: Windows (`cfg(not(target_os = "macos"))`) keeps its exact unchanged Notifications section, copy,
    /// and semantic tree from v0.7.0 (`2b6db08`). Runs on every platform by rendering `windows_section` under
    /// `Chrome::Windows`.
    #[gpui::test]
    fn windows_notifications_section_is_unchanged(cx: &mut TestAppContext) {
        assert_eq!(super::WINDOWS_TITLE, "Notifications");
        assert_eq!(
            super::WINDOWS_DESCRIPTION,
            "Notification choices belong to this device. Approval requests remain available inside Tjommie."
        );
        assert_eq!(super::WINDOWS_ROW_LABEL, "Desktop notifications");
        assert_eq!(
            super::WINDOWS_ROW_DESCRIPTION,
            "Windows controls desktop notification permission and sound. Tjommie shows notifications when its window is not focused."
        );

        cx.update(|cx| cx.set_global(crate::ui::shell::Chrome::Windows));
        let cx = crate::ui::primitives::test_window(cx, |_, cx| super::windows_section(cx));
        draw(cx);

        let all_ids: Vec<String> = crate::test_driver::nodes()
            .into_iter()
            .map(|node| node.id)
            .collect();
        assert_eq!(all_ids, vec!["settings.notifications.title".to_owned()]);
        assert_eq!(
            node("settings.notifications.title").unwrap().text,
            "Notifications"
        );
        assert!(node("settings.notifications.enabled").is_none());
        assert!(node("settings.notifications.permission").is_none());
    }
}
