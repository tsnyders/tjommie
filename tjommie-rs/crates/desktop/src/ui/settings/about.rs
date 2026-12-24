//! About in Settings (Phase 3 plan T5.5; `settings/diagnostics-section.tsx`'s `AboutSection`): this device's version
//! as against the host's and its daemon's, the release, source and license links, and the third-party notices in a
//! dialog. The notices are `third-party-notices.txt` where the release puts them: beside the app's exe on Windows, in
//! the bundle's `Contents/Resources` on a Mac. Without the file the dialog says they are unavailable, as the
//! TypeScript does when its notices can't be read.

use std::path::{Path, PathBuf};

use gpui::{
    AnyElement, App, AppContext as _, Entity, IntoElement, ParentElement as _, Role,
    StatefulInteractiveElement as _, Styled as _, Window, div,
};
use serde_json::Value;

use super::diagnostics::{APP_VERSION, system_info, value};
use crate::guard::guarded_async;
use crate::model::diagnostics::diagnostic_version;
use crate::semantic::SemanticExt as _;
use crate::ui::fields::{Link, problem};
use crate::ui::primitives::button::Pill;
use crate::ui::primitives::dialog::{open_dialog, title};
use crate::ui::primitives::settings_row::SettingsRow;
use crate::ui::shell::Chrome;
use crate::ui::store;
use crate::ui::style::{TypeExt as _, hsla, palette, r, theme};

const RELEASES: &str = "https://github.com/tsnyders/tjommie/releases/latest";
const PROJECT: &str = "https://github.com/tsnyders/tjommie";
const LICENSE: &str = "https://github.com/tsnyders/tjommie/blob/main/LICENSE";
/// Plan 0.7.U1: on a Mac, General checks GitHub Releases for a newer `.dmg`; Windows keeps its
/// automatic updater wording. Plan M3 U3: with the app's controls a Mac shows the updater's state here, in General's
/// words, so About, General and Check for Updates… agree; this is the fallback without them.
const UPDATES_MAC: &str = "Tjommie checks for a newer version on GitHub; see Settings, General.";
const UPDATES_WINDOWS: &str =
    "This device's automatic update state is in General. Update the host on that PC.";

/// The notices' largest size: 4 MiB. The release generates them (the crates, pdfium's licences, whisper, the fonts and
/// the icons: about 400 KiB) and checks they stay under this; the TypeScript's 256 KiB held only its own list.
const NOTICES_LIMIT: u64 = 4 * 1024 * 1024;

/// Opens a link in the default browser; one that can't open is only logged, as the TypeScript's did nothing.
pub(super) fn open(url: &str) {
    if let Err(why) = desktop_host::links::open_external(url) {
        log::warn!("Settings: a link did not open ({why})");
    }
}

/// A version from the host's facts, or "Unknown".
fn version_of(value: Option<&String>) -> String {
    diagnostic_version(value.map(|version| Value::from(version.as_str())).as_ref())
        .unwrap_or_else(|| "Unknown".to_owned())
}

pub(super) fn section(window: &mut Window, cx: &mut App) -> AnyElement {
    let info = system_info(window, cx);
    let paired = store::state(cx).host.is_some();
    let (host_version, daemon_version) = {
        let host = info.read(cx).host.as_ref();
        // The host reports its app's version only from a `build-info.json` beside its exe, which no build writes, so it
        // never does. On this computer the host is this app's own daemon, so its app is this one; a paired PC's is
        // unknown from here, and says so.
        let own = (!paired).then(|| APP_VERSION.to_owned());
        (
            version_of(
                host.and_then(|host| host.app_version.as_ref())
                    .or(own.as_ref()),
            ),
            version_of(host.and_then(|host| host.daemon_version.as_ref())),
        )
    };
    let device_version = diagnostic_version(Some(&Value::from(APP_VERSION)))
        .unwrap_or_else(|| "Unknown in this app".to_owned());
    let theme = theme(cx);
    let updates_row = |note| {
        SettingsRow::new("Updates")
            .description(note)
            .control(
                Link::new("settings.about.releases", "Latest release")
                    .on_press(|_, _| open(RELEASES)),
            )
            .ruled()
    };
    let updates: AnyElement = if Chrome::of(cx) == Chrome::Mac {
        let note = crate::app_controls::controls(cx).map_or_else(
            || UPDATES_MAC.to_owned(),
            |app| super::general::update_text(&app.update_state()),
        );
        div()
            .semantic("settings.about.updates", Role::Group)
            .aria_label(note.clone())
            .child(updates_row(note))
            .into_any_element()
    } else {
        updates_row(UPDATES_WINDOWS.to_owned()).into_any_element()
    };
    super::frame(
        "about",
        "About",
        "Tjommie connects this device to agents running on the selected host PC.",
        cx,
    )
    .child(
        super::card(cx)
            .child(SettingsRow::new("This device's app version").control(value(
                "settings.about.device_version",
                device_version,
                cx,
            )))
            .child(
                SettingsRow::new("Connected host's app version")
                    .description(if paired {
                        "The paired PC, which may have a different version."
                    } else {
                        "The host running on this device."
                    })
                    .control(value("settings.about.host_version", host_version, cx))
                    .ruled(),
            )
            .child(
                SettingsRow::new("Host daemon version")
                    .control(value("settings.about.daemon_version", daemon_version, cx))
                    .ruled(),
            )
            .child(updates)
            .child(
                SettingsRow::new("Source code")
                    .control(
                        Link::new("settings.about.source", "GitHub project")
                            .on_press(|_, _| open(PROJECT)),
                    )
                    .ruled(),
            )
            .child(
                SettingsRow::new("License")
                    .control(
                        Link::new("settings.about.license", "Apache License 2.0")
                            .on_press(|_, _| open(LICENSE)),
                    )
                    .ruled(),
            ),
    )
    .child(
        div().mt(r(theme.space.s16)).child(
            Pill::new("settings.about.notices", "Third-party notices").on_press(open_notices),
        ),
    )
    .into_any_element()
}

/// The notices as read: `None` while reading, then their text or `Err` when unavailable.
type Notices = Option<Result<String, ()>>;

/// Where the release puts the notices for the app at `exe`: beside it on Windows (installer/assemble-payload.ps1); on
/// a Mac in the bundle's `Contents/Resources` (installer/macos/bundle-app.sh), as `Contents/MacOS` may hold only code.
fn notices_path(exe: &Path, mac: bool) -> Option<PathBuf> {
    const NAME: &str = "third-party-notices.txt";
    if mac {
        Some(exe.parent()?.parent()?.join("Resources").join(NAME))
    } else {
        Some(exe.with_file_name(NAME))
    }
}

/// Reads the notices, off the UI thread.
fn read_notices() -> Result<String, ()> {
    let exe = std::env::current_exe().map_err(|_| ())?;
    let path = notices_path(&exe, cfg!(target_os = "macos")).ok_or(())?;
    let size = std::fs::metadata(&path).map_err(|_| ())?.len();
    if size > NOTICES_LIMIT {
        return Err(());
    }
    std::fs::read_to_string(&path).map_err(|_| ())
}

/// The third-party notices, in the app (`ThirdPartyNotices`): loading, unavailable, or their text.
fn open_notices(window: &mut Window, cx: &mut App) {
    show_notices(read_notices, window, cx);
}

/// `open_notices`, with the notices read by `read` (a view test hands in its own text).
fn show_notices(read: fn() -> Result<String, ()>, window: &mut Window, cx: &mut App) {
    let notices: Entity<Notices> = cx.new(|_| None);
    let reading = notices.downgrade();
    cx.spawn(async move |cx| {
        guarded_async("read the third-party notices", async move {
            let read = cx.background_spawn(async move { read() }).await;
            let _ = cx.update(|cx| {
                reading.update(cx, |notices, cx| {
                    *notices = Some(read);
                    cx.notify();
                })
            });
        })
        .await;
    })
    .detach();
    open_dialog(window, cx, move |dialog, window, cx| {
        let theme = theme(cx);
        let body: AnyElement = match notices.read(cx) {
            None => value("settings.about.notices.loading", "Loading notices…", cx),
            Some(Err(())) => problem(
                "settings.about.notices.problem",
                "Notices are unavailable in this app build.",
                cx,
            ),
            Some(Ok(text)) => div()
                .semantic("settings.about.notices.text", Role::Code)
                .aria_label("Third-party license texts")
                .mt(r(theme.space.s12))
                .type_style(&theme.typography.desktop.meta)
                .font_family(crate::assets::MONO_FAMILY)
                .text_color(hsla(palette(cx).text.secondary))
                .child(text.clone())
                .into_any_element(),
        };
        // diagnostics-section.tsx's 960 px, as rems.
        dialog
            .w(window.rem_size() * 60.0)
            .title(title("Third-party notices", cx))
            .child(body)
    });
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use gpui::TestAppContext;
    use protocol::diagnostics::HostDiagnostics;
    use protocol::wire::method;
    use serde_json::json;

    use super::APP_VERSION;
    use crate::model::testing::FakeRpc;
    use crate::ui::shell::route::{Route, Section};
    use crate::ui::testing::{app, click, dialog_fits, draw, node, state, text};

    /// diagnostics-section.test.tsx (About's half of "distinguishes the current device version from the selected
    /// host"): this device's version, the host's and its daemon's, and the notices button.
    #[gpui::test]
    fn tells_this_devices_version_from_the_hosts(cx: &mut TestAppContext) {
        let host: HostDiagnostics = serde_json::from_value(json!({
            "appVersion": "0.3.2", "daemonVersion": "0.3.3", "providers": [], "relay": "off", "storage": "ok"
        }))
        .unwrap();
        let rpc = FakeRpc::new().on::<method::DiagnosticsGet>(move |_| Ok(host.clone()));
        let (_, _) = app(
            cx,
            Route::Settings(Section::About),
            state(vec![], vec![], vec![]),
            rpc,
        );
        assert_eq!(text("settings.about.device_version"), APP_VERSION);
        assert_eq!(text("settings.about.host_version"), "0.3.2");
        assert_eq!(text("settings.about.daemon_version"), "0.3.3");
        assert!(node("settings.about.notices").is_some());
        assert!(node("settings.about.license").is_some());
    }

    /// The host leaves its app's version out (nothing writes the file it reads it from): this computer's host is this
    /// app's own daemon, so About shows this app's version; a paired PC's can't be known, so it says "Unknown".
    #[gpui::test]
    fn a_host_that_reports_no_app_version_is_this_app_on_this_computer_and_unknown_when_paired(
        cx: &mut TestAppContext,
    ) {
        let silent = || {
            let host: HostDiagnostics = serde_json::from_value(json!({
                "appVersion": null, "daemonVersion": "0.3.3", "providers": [], "relay": "off", "storage": "ok"
            }))
            .unwrap();
            FakeRpc::new().on::<method::DiagnosticsGet>(move |_| Ok(host.clone()))
        };
        let (_, _) = app(
            cx,
            Route::Settings(Section::About),
            state(vec![], vec![], vec![]),
            silent(),
        );
        assert_eq!(text("settings.about.host_version"), APP_VERSION);
        assert_eq!(text("settings.about.daemon_version"), "0.3.3");
    }

    #[gpui::test]
    fn a_paired_pcs_unreported_app_version_stays_unknown(cx: &mut TestAppContext) {
        let host: HostDiagnostics = serde_json::from_value(json!({
            "appVersion": null, "daemonVersion": "0.3.3", "providers": [], "relay": "off", "storage": "ok"
        }))
        .unwrap();
        let rpc = FakeRpc::new().on::<method::DiagnosticsGet>(move |_| Ok(host.clone()));
        let paired = crate::model::state::AppState {
            host: Some("selected-host".into()),
            ..state(vec![], vec![], vec![])
        };
        let (_, _) = app(cx, Route::Settings(Section::About), paired, rpc);
        assert_eq!(text("settings.about.host_version"), "Unknown");
    }

    /// diagnostics-section.test.tsx: "opens bundled notices inside the app without a blocked new window" — the test
    /// runner has no notices beside it, so the dialog says they are unavailable.
    #[gpui::test]
    fn the_notices_open_in_the_app(cx: &mut TestAppContext) {
        let rpc = FakeRpc::new().on::<method::DiagnosticsGet>(|_| {
            Err(client::RpcError::Daemon {
                code: protocol::ErrorCode::Internal,
                message: "not now".into(),
            })
        });
        let (cx, _) = app(
            cx,
            Route::Settings(Section::About),
            state(vec![], vec![], vec![]),
            rpc,
        );
        click(cx, "settings.about.notices");
        draw(cx);
        assert_eq!(text("dialog.title"), "Third-party notices");
        assert_eq!(
            text("settings.about.notices.problem"),
            "Notices are unavailable in this app build."
        );
    }

    /// The notices are read where the release puts them: beside the exe on Windows, and in `Contents/Resources` of the
    /// Mac bundle, which is where bundle-app.sh copies them (scripts/workflows.test.ts pins that side).
    #[test]
    fn the_notices_are_read_where_the_release_puts_them() {
        use std::path::Path;
        assert_eq!(
            super::notices_path(
                Path::new("/Applications/Tjommie.app/Contents/MacOS/Tjommie"),
                true
            ),
            Some(
                Path::new("/Applications/Tjommie.app/Contents/Resources/third-party-notices.txt")
                    .to_path_buf()
            )
        );
        assert_eq!(
            super::notices_path(Path::new("C:/Apps/Tjommie/Tjommie.exe"), false),
            Some(Path::new("C:/Apps/Tjommie/third-party-notices.txt").to_path_buf())
        );
    }

    /// The dialog fit (every dialog's check): the notices have no actions; their title stays in the window at 1000 x 600
    /// and at 360 x 600.
    #[gpui::test]
    fn dialog_fits_the_notices(cx: &mut TestAppContext) {
        let (cx, _) = app(
            cx,
            Route::Settings(Section::About),
            state(vec![], vec![], vec![]),
            FakeRpc::new(),
        );
        click(cx, "settings.about.notices");
        draw(cx);
        dialog_fits(cx, &[]);
    }

    /// The notices scroll in the dialog's body, not in a second scroll area of their own (release review nit): their
    /// text runs on past what the body shows, and the title stays in the window at every size.
    #[gpui::test]
    fn the_notices_scroll_in_the_dialogs_body(cx: &mut TestAppContext) {
        let (cx, _) = app(
            cx,
            Route::Settings(Section::About),
            state(vec![], vec![], vec![]),
            FakeRpc::new(),
        );
        cx.update(|window, cx| {
            super::show_notices(
                || {
                    Ok(
                        "Sample License\n\nPermission is granted to use this sample.\n\n"
                            .repeat(300),
                    )
                },
                window,
                cx,
            )
        });
        draw(cx);
        dialog_fits(cx, &[]);
        cx.simulate_resize(gpui::size(gpui::px(1000.), gpui::px(600.)));
        draw(cx);
        let text = node("settings.about.notices.text").expect("the notices show");
        let shown = text.visible.expect("their start shows");
        assert!(
            text.bounds.height > shown.height,
            "the dialog's body scrolls them: {shown:?} of {:?}",
            text.bounds
        );
    }

    /// A desktop app whose update is ready.
    struct Updating;

    impl crate::app_controls::DesktopApp for Updating {
        fn login_item(&self) -> bool {
            false
        }
        fn set_login_item(&self, _: bool) -> Result<(), String> {
            Ok(())
        }
        fn update_state(&self) -> desktop_host::updater::UpdateState {
            desktop_host::updater::UpdateState::Ready {
                version: "0.9.1".into(),
            }
        }
        fn check_for_updates(&self) {}
        fn restart_to_update(&self) {}
    }

    /// Plan 0.7.U1: on a Mac the Updates row points to General's GitHub check; Windows keeps its 0.7.0 wording.
    #[gpui::test]
    fn updates_description_points_to_general_on_mac_and_keeps_windows_unchanged(
        cx: &mut TestAppContext,
    ) {
        let (cx, _) = app(
            cx,
            Route::Settings(Section::About),
            state(vec![], vec![], vec![]),
            FakeRpc::new(),
        );
        cx.update(|_, cx| {
            cx.set_global(crate::ui::shell::Chrome::Mac);
            cx.refresh_windows();
        });
        draw(cx);
        assert_eq!(text("settings.about.updates"), super::UPDATES_MAC);

        // Plan M3 U3: with the app's controls, About shows the updater's state in General's words.
        cx.update(|_, cx| {
            cx.set_global(crate::app_controls::AppControls(Arc::new(Updating)));
            cx.refresh_windows();
        });
        draw(cx);
        assert_eq!(
            text("settings.about.updates"),
            "Ready: Restart to update to v0.9.1"
        );

        cx.update(|_, cx| {
            cx.set_global(crate::ui::shell::Chrome::Windows);
            cx.refresh_windows();
        });
        draw(cx);
        assert!(
            node("settings.about.updates").is_none(),
            "Windows keeps 0.7.0's Updates row with no extra semantic group"
        );
        assert!(
            node("settings.about.releases").is_some(),
            "the Updates row's Latest release link still renders on Windows"
        );
        assert_eq!(
            super::UPDATES_WINDOWS,
            "This device's automatic update state is in General. Update the host on that PC."
        );
    }
}
