//! The connection screen, the status pill and the failed-load row (Phase 3 plan T2.1; `connection-screen.tsx`,
//! `app-shell.tsx`'s `StatusPill`, `failed-load.tsx`). A device that reaches only saved PCs (a Mac until the macOS plan's
//! M3) with none saved shows "Pair with your PC" here, with the pairing form (`pair_pc`).

use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, App, Div, InteractiveElement as _, IntoElement, ParentElement as _, Role,
    SharedString, StatefulInteractiveElement as _, Styled as _, Transformation, Window, div,
    percentage, px, svg,
};

use super::data::{Command, Connection, OfflineReason, SavedHost, ShellData};
use super::pair_pc;
use crate::guard::guarded;
use crate::motion::{clock, reduced};
use crate::semantic::SemanticExt as _;
use crate::ui::primitives::button::{Pill, PillVariant};
use crate::ui::primitives::scroll::{follow_focus, scroll_handle};
use crate::ui::style::{TypeExt as _, hsla, palette, r, shadows, theme};

/// What the connection screen says and offers.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Words {
    pub title: SharedString,
    pub body: Option<SharedString>,
    pub spinner: bool,
    pub offers: Vec<Offer>,
}

/// A button on the connection screen and what it asks of the store.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Offer {
    pub id: &'static str,
    pub label: &'static str,
    pub command: Command,
    pub primary: bool,
}

/// The connection screen's words (`ConnectionScreen`, `RemovedScreen`), or `None` while the connection doesn't block.
/// `host` is the saved PC this window is on, `None` for This PC; another PC is named, since it isn't this PC's own
/// Tjommie that is starting or failing. `remote_only`: this device reaches only saved PCs, so with none it pairs.
pub(super) fn words(
    connection: &Connection,
    host: Option<&str>,
    saved: &[SavedHost],
    remote_only: bool,
) -> Option<Words> {
    let pc = host.map(|host| {
        saved
            .iter()
            .find(|each| each.id == host)
            .map_or_else(|| "the other PC".into(), |each| each.name.clone())
    });
    let words = |title: SharedString, body: Option<&'static str>| Words {
        title,
        body: body.map(SharedString::from),
        spinner: false,
        offers: Vec::new(),
    };
    Some(match connection {
        Connection::Ready | Connection::Reconnecting | Connection::Offline { .. } => return None,
        Connection::Connecting => Words {
            spinner: true,
            ..words(
                pc.map_or_else(
                    || "Starting Tjommie".into(),
                    |pc| format!("Connecting to {pc}").into(),
                ),
                None,
            )
        },
        Connection::Failed { reason } => Words {
            body: Some(reason.clone()),
            offers: vec![Offer {
                id: "connection.retry",
                label: "Try again",
                command: Command::Retry,
                primary: true,
            }],
            ..words(
                pc.map_or_else(
                    || "Tjommie's background service didn't start".into(),
                    |pc| format!("Can't connect to {pc}").into(),
                ),
                None,
            )
        },
        Connection::Update => words(
            "Update Tjommie on this device".into(),
            Some(
                "This window and Tjommie's background service are different versions. Install the latest \
                 Tjommie, then open it again.",
            ),
        ),
        Connection::Outside if remote_only => {
            words("Pair with your PC".into(), Some(pair_pc::INSTRUCTIONS))
        }
        Connection::Outside => words(
            "Open Tjommie from the desktop app".into(),
            Some(
                "This page talks to Tjommie's background service, which only the desktop app can reach.",
            ),
        ),
        Connection::Removed => Words {
            offers: std::iter::once(Offer {
                id: "connection.pair",
                label: "Pair again",
                command: Command::PairAgain,
                primary: true,
            })
            .chain(host.map(|host| Offer {
                id: "connection.forget",
                label: "Forget",
                command: Command::Forget(host.to_owned().into()),
                primary: false,
            }))
            .collect(),
            ..words(
                "This PC removed this device".into(),
                Some("To use it again, pair again with a new code from that PC."),
            )
        },
    })
}

/// 0.7.2: whether Settings stays open where the connection blocks every other screen: on a device that reaches only
/// saved PCs, while its PC can't be reached. Connecting too, since "Try again" leads there.
pub(super) fn keeps_settings(connection: &Connection, remote_only: bool) -> bool {
    remote_only
        && matches!(
            connection,
            Connection::Connecting | Connection::Failed { .. }
        )
}

/// What stands in for one of the PC's settings sections meanwhile: the connection screen's words and offers, without
/// its spinner. `None` while the section can show. Settings is drawn under a blocking connection only where the shell
/// let it ([`keeps_settings`]).
pub(crate) fn in_place_of_a_section(window: &mut Window, cx: &mut App) -> Option<AnyElement> {
    let data = cx.try_global::<ShellData>().cloned().unwrap_or_default();
    let remote_only = pair_pc::remote_only(cx);
    let words = words(
        &data.connection,
        data.host.as_deref(),
        &data.saved,
        remote_only,
    )?;
    let keychain = keychain(&data.connection, window, cx);
    let theme = theme(cx);
    let colors = palette(cx);
    Some(
        div()
            .mt(r(theme.space.s20))
            .flex()
            .flex_col()
            .items_start()
            .gap(r(theme.space.s12))
            .type_style(&theme.typography.desktop.ui)
            .child(
                div()
                    .semantic("settings.offline.title", Role::Heading)
                    .aria_label(words.title.clone())
                    .text_color(hsla(colors.text.primary))
                    .child(words.title),
            )
            .when_some(words.body, |note, body| {
                note.child(
                    div()
                        .semantic("settings.offline.body", Role::Paragraph)
                        .aria_label(body.clone())
                        .text_color(hsla(colors.text.secondary))
                        .child(body),
                )
            })
            .children(keychain)
            .children(words.offers.into_iter().map(button))
            .into_any_element(),
    )
}

/// A connection that reads a PC's key may wait on the Keychain's dialog (a new ad-hoc build asks once): say so.
fn keychain(connection: &Connection, window: &mut Window, cx: &mut App) -> Option<AnyElement> {
    if *connection != Connection::Connecting {
        return None;
    }
    pair_pc::look_again_soon(window, cx);
    pair_pc::keychain_note(cx)
}

fn button(offer: Offer) -> Pill {
    let command = offer.command;
    Pill::new(offer.id, offer.label)
        .variant(if offer.primary {
            PillVariant::Primary
        } else {
            PillVariant::Grey
        })
        .on_press(move |window, cx| ShellData::command(command.clone(), window, cx))
}

/// The connection screen in the main column (`ConnectionScreen`). The removed screen takes the focus to its heading
/// when it appears, so the removal is read out and the keyboard starts there.
pub(super) fn screen(
    data: &ShellData,
    words: Words,
    window: &mut Window,
    cx: &mut App,
) -> AnyElement {
    let heading = window
        .use_keyed_state("connection.heading", cx, |_, cx| cx.focus_handle())
        .read(cx)
        .clone();
    if data.connection == Connection::Removed {
        let moved = window.use_keyed_state("connection.removed.focused", cx, |_, _| false);
        if !*moved.read(cx) {
            moved.update(cx, |moved, _| *moved = true);
            let heading = heading.clone();
            window.defer(cx, move |window, cx| {
                guarded("focus the removed screen's heading", || {
                    heading.focus(window, cx)
                });
            });
        }
    }
    let spinner = words.spinner.then(|| spinner(20., window, cx));
    let keychain = keychain(&data.connection, window, cx);
    // No PC yet on a device that reaches only saved PCs: the pairing form, on the stone card of a form.
    let pairs = data.connection == Connection::Outside && pair_pc::remote_only(cx);
    // 0.7.1 follow-up: where a Mac's window leaves the form's card less than its button needs, the screen and the card
    // keep 8 at their sides (0.7.1's 32 and 20 where there is room), so the form has the width.
    let cramped = pairs && pair_pc::cramped(window, cx);
    let pairing = pairs.then(|| {
        let theme = theme(cx);
        let side = if cramped {
            theme.space.s8
        } else {
            theme.space.s20
        };
        div()
            .w_full()
            .max_w(r(440.))
            .mt(r(theme.space.s8))
            .py(r(theme.space.s20))
            .px(r(side))
            .rounded(r(theme.radius.card))
            .bg(hsla(palette(cx).surface.raised))
            .shadow(shadows(&theme.shadow.light.card))
            .child(pair_pc::screen_form(window, cx))
    });
    let chrome = crate::ui::shell::Chrome::of(cx);
    // Only a Mac's screen scrolls (below).
    let scroll =
        (chrome == crate::ui::shell::Chrome::Mac).then(|| scroll_handle("connection", window, cx));
    let theme = theme(cx);
    let colors = palette(cx);
    let problem = (data.connection == Connection::Removed)
        .then(|| data.problem.clone())
        .flatten();
    let fill = |body: Div| {
        body.flex()
            .flex_col()
            .items_center()
            .gap(r(theme.space.s12))
            .px(r(if cramped {
                theme.space.s8
            } else {
                theme.space.s32
            }))
            .children(spinner)
            .child(
                div()
                    .semantic("connection.title", Role::Heading)
                    .aria_label(words.title.clone())
                    .track_focus(&heading)
                    .type_style(&theme.typography.desktop.display_s)
                    .text_color(hsla(colors.text.primary))
                    .text_center()
                    .child(words.title),
            )
            .when_some(words.body, |screen, body| {
                screen.child(
                    div()
                        .semantic("connection.body", Role::Paragraph)
                        .aria_label(body.clone())
                        .max_w(r(440.))
                        .type_style(&theme.typography.desktop.ui)
                        .text_color(hsla(colors.text.secondary))
                        .text_center()
                        .child(body),
                )
            })
            .children(keychain)
            .children(pairing)
            .when_some(problem, |screen, problem| {
                screen.child(
                    div()
                        .semantic("connection.problem", Role::Alert)
                        .aria_label(problem.clone())
                        .max_w(r(440.))
                        .type_style(&theme.typography.desktop.ui)
                        .text_color(hsla(colors.danger.text))
                        .text_center()
                        .child(problem),
                )
            })
            .when(!words.offers.is_empty(), |screen| {
                let row = div()
                    .flex()
                    .gap(r(theme.space.s8))
                    // On a Mac at its narrowest and largest, "Forget" goes under "Pair again" and neither is cut.
                    .when(chrome == crate::ui::shell::Chrome::Mac, |row| {
                        row.max_w_full().flex_wrap().justify_center()
                    });
                screen.child(row.children(words.offers.into_iter().map(button)))
            })
    };
    let Some(scroll) = scroll else {
        return fill(
            div()
                .flex_1()
                .justify_center()
                .pb(r(theme.size.titlebar_height)),
        )
        .into_any_element();
    };
    // plan 0.7.K0.4: on a Mac the connection screen's top band moves the window. The band is a strip of its own and the
    // content scrolls below it, so no input, link or button ever sits under or inside it, and a short or zoomed window
    // cuts nothing off for good. Content that fits stays where 0.7.0 centred it: the 52 pt under it balances the strip.
    div()
        .flex_1()
        .min_h_0()
        .flex()
        .flex_col()
        .child(crate::ui::shell::drags_the_window(
            div().w_full().h(px(52.)).flex_none(),
            chrome,
            "connection.drag",
        ))
        .child(follow_focus(
            &scroll,
            div()
                .id("connection.scroll")
                .track_scroll(&scroll)
                .flex_1()
                .min_h_0()
                .overflow_y_scroll()
                .child(
                    div()
                        .min_h_full()
                        .flex()
                        .flex_col()
                        .justify_center()
                        .pb(px(52.))
                        .child(fill(
                            div().w_full().flex_none().pb(r(theme.size.titlebar_height)),
                        )),
                ),
        ))
        .into_any_element()
}

/// What the status pill says over the cached screens while the link is down (`StatusPill`), and whether it spins.
pub(super) fn status(connection: &Connection) -> Option<(&'static str, bool)> {
    match connection {
        Connection::Reconnecting => Some(("Reconnecting\u{2026}", true)),
        Connection::Offline {
            reason: OfflineReason::HostOffline,
        } => Some(("Your PC is offline", false)),
        Connection::Offline {
            reason: OfflineReason::Unreachable,
        } => Some(("Can't reach your PC", false)),
        _ => None,
    }
}

/// The status pill, top centre over the main column. Nothing in it listens for the mouse, so it takes no clicks and
/// the screen under it still works.
pub(super) fn status_pill(
    connection: &Connection,
    window: &mut Window,
    cx: &mut App,
) -> Option<AnyElement> {
    let (text, spins) = status(connection)?;
    let icon = if spins {
        spinner(14., window, cx)
    } else {
        svg()
            .path("icons/i/175/wifi-off.svg")
            .size(r(14.))
            .text_color(hsla(palette(cx).icon.base))
            .into_any_element()
    };
    let theme = theme(cx);
    let colors = palette(cx);
    Some(
        div()
            .absolute()
            .top(r(theme.space.s12))
            .left_0()
            .right_0()
            .flex()
            .justify_center()
            .child(
                div()
                    .semantic("shell.status", Role::Status)
                    .aria_label(text)
                    .flex()
                    .items_center()
                    .gap(r(theme.space.s8))
                    .h(r(28.))
                    .px(r(theme.space.s12))
                    .rounded_full()
                    .bg(hsla(colors.surface.raised))
                    .shadow(shadows(&theme.shadow.light.card))
                    .type_style(&theme.typography.desktop.small)
                    .text_color(hsla(colors.text.secondary))
                    .child(icon)
                    .child(text),
            )
            .into_any_element(),
    )
}

/// A turning loader, for connections (spinners remain only for tools and connections). It turns on the motion clock,
/// stands still under reduced motion, and holds its angle while the window is not in front (the owner's M5 decision):
/// it asks for frames only from a window in front.
pub(crate) fn spinner(size: f32, window: &mut Window, cx: &mut App) -> AnyElement {
    let loader = svg()
        .path("icons/i/175/loader-circle.svg")
        .size(r(size))
        .flex_none()
        .text_color(hsla(palette(cx).icon.base));
    if reduced::is_on(cx) {
        return loader.into_any_element();
    }
    let turned = (clock::now(cx) / (theme(cx).motion.duration.spin / 1000.)).fract();
    if window.is_window_active() {
        clock::keep_moving(window, cx);
    }
    loader
        .with_transformation(Transformation::rotate(percentage(turned)))
        .into_any_element()
}

/// A chat, a room or an exchange whose history didn't load (`failed-load.tsx`). A new connection also loads it again.
pub fn failed_load(
    id: &str,
    text: impl Into<SharedString>,
    on_retry: impl Fn(&mut Window, &mut App) + 'static,
    cx: &App,
) -> AnyElement {
    let theme = theme(cx);
    let text = text.into();
    div()
        .flex_1()
        .flex()
        .flex_col()
        .items_center()
        .justify_center()
        .gap(r(theme.space.s12))
        .px(r(theme.space.s32))
        .child(
            div()
                .semantic(format!("{id}.text"), Role::Paragraph)
                .aria_label(text.clone())
                .type_style(&theme.typography.desktop.body)
                .text_color(hsla(palette(cx).text.primary))
                .text_center()
                .child(text),
        )
        .child(
            Pill::new(format!("{id}.retry"), "Retry")
                .variant(PillVariant::Grey)
                .small()
                .icon("rotate-cw")
                .on_press(on_retry),
        )
        .into_any_element()
}

#[cfg(test)]
mod spinner_tests {
    /// The owner's M5 decision: a spinner in a window that is not in front holds its angle, asking for no frame; in front
    /// it turns.
    #[gpui::test]
    fn an_inactive_window_holds_the_spinner(cx: &mut gpui::TestAppContext) {
        let cx =
            crate::ui::primitives::test_window(cx, |window, cx| super::spinner(14., window, cx));
        let asked = |cx: &mut gpui::VisualTestContext| {
            cx.update(|_, cx| {
                crate::motion::clock::frames(cx)
                    .last()
                    .is_some_and(|frame| frame.moving)
            })
        };
        crate::ui::testing::draw(cx);
        assert!(!asked(cx), "not in front: it holds its angle");
        cx.update(|window, _| window.activate_window());
        crate::ui::testing::draw(cx);
        assert!(asked(cx), "in front: it turns");
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ui::primitives::test_window;

    const HOME: &str = "5b0e2c8e-6f1a-4c55-9a43-2f0d7b1e9c11";

    fn saved() -> Vec<SavedHost> {
        vec![SavedHost {
            id: HOME.into(),
            name: "Home PC".into(),
        }]
    }

    fn on_home(connection: Connection) -> Words {
        words(&connection, Some(HOME), &saved(), false).expect("a blocking connection")
    }

    #[test]
    fn says_the_pc_removed_this_device_and_offers_pair_again_and_forget() {
        let removed = on_home(Connection::Removed);
        assert_eq!(removed.title, "This PC removed this device");
        assert_eq!(
            removed.body.as_deref(),
            Some("To use it again, pair again with a new code from that PC.")
        );
        let labels: Vec<_> = removed.offers.iter().map(|offer| offer.label).collect();
        assert_eq!(labels, ["Pair again", "Forget"]);
    }

    #[test]
    fn forgets_that_pc_on_forget() {
        let removed = on_home(Connection::Removed);
        assert_eq!(removed.offers[1].command, Command::Forget(HOME.into()));
        assert_eq!(removed.offers[0].command, Command::PairAgain);
    }

    #[test]
    fn names_the_other_pc_the_desktop_is_connecting_to() {
        let connecting = on_home(Connection::Connecting);
        assert_eq!(connecting.title, "Connecting to Home PC");
        assert!(connecting.spinner);
    }

    #[test]
    fn says_it_cant_connect_to_the_other_pc_why_and_tries_that_pc_again() {
        let failed = on_home(Connection::Failed {
            reason: "Can't reach your PC. Check that it's awake with Tjommie open.".into(),
        });
        assert_eq!(failed.title, "Can't connect to Home PC");
        assert_eq!(
            failed.body.as_deref(),
            Some("Can't reach your PC. Check that it's awake with Tjommie open.")
        );
        assert!(!failed.title.contains("background service"));
        assert_eq!(failed.offers[0].label, "Try again");
        assert_eq!(failed.offers[0].command, Command::Retry);
    }

    #[test]
    fn keeps_the_desktops_own_words_for_this_pc() {
        let this_pc = |connection| words(&connection, None, &saved(), false).unwrap().title;
        assert_eq!(this_pc(Connection::Connecting), "Starting Tjommie");
        assert_eq!(
            this_pc(Connection::Failed { reason: "x".into() }),
            "Tjommie's background service didn't start"
        );
    }

    #[test]
    fn says_nothing_while_the_connection_is_usable() {
        assert_eq!(words(&Connection::Ready, None, &[], false), None);
        assert_eq!(words(&Connection::Reconnecting, None, &[], true), None);
    }

    /// macOS plan M1.7: a Mac with no PC saved asks to pair; the desktop's own outside words stay the desktop's.
    #[test]
    fn a_device_that_reaches_only_saved_pcs_asks_to_pair_when_it_has_none() {
        let mac = words(&Connection::Outside, None, &[], true).expect("a blocking screen");
        assert_eq!(mac.title, "Pair with your PC");
        assert_eq!(
            mac.body.as_deref(),
            Some(
                "On your Windows PC, open Tjommie \u{2192} Settings \u{2192} Devices \u{2192} Pair a device, then \
                 copy the pairing code."
            )
        );
        assert!(mac.offers.is_empty() && !mac.spinner);
        let desktop = words(&Connection::Outside, None, &[], false).unwrap();
        assert_eq!(desktop.title, "Open Tjommie from the desktop app");
    }

    #[gpui::test]
    fn the_pair_screen_shows_the_form_only_where_it_pairs(cx: &mut gpui::TestAppContext) {
        cx.update(|cx| {
            cx.set_global(ShellData {
                connection: Connection::Outside,
                ..ShellData::default()
            });
            cx.set_global(pair_pc::Pairing {
                remote_only: true,
                ..pair_pc::Pairing::default()
            });
        });
        let cx = test_window(cx, |window, cx| {
            let data = cx.global::<ShellData>().clone();
            let remote_only = pair_pc::remote_only(cx);
            let shown = words(&data.connection, None, &data.saved, remote_only).unwrap();
            screen(&data, shown, window, cx)
        });
        crate::ui::testing::draw(cx);
        assert_eq!(
            crate::ui::testing::text("connection.title"),
            "Pair with your PC"
        );
        assert!(crate::ui::testing::node("pair_pc.code").is_some());
        assert!(crate::ui::testing::node("pair_pc.name").is_some());
        assert!(crate::ui::testing::node("pair_pc.submit").is_some());

        // The desktop, outside (a page outside the app): no form.
        cx.update(|_, cx| cx.set_global(pair_pc::Pairing::default()));
        crate::ui::testing::draw(cx);
        assert_eq!(
            crate::ui::testing::text("connection.title"),
            "Open Tjommie from the desktop app"
        );
        assert!(crate::ui::testing::node("pair_pc.code").is_none());
    }

    #[test]
    fn status_says_reconnecting_with_a_spinner() {
        assert_eq!(
            status(&Connection::Reconnecting),
            Some(("Reconnecting\u{2026}", true))
        );
    }

    #[test]
    fn status_says_offline_or_unreachable_without_a_spinner() {
        let offline = |reason| status(&Connection::Offline { reason });
        assert_eq!(
            offline(OfflineReason::HostOffline),
            Some(("Your PC is offline", false))
        );
        assert_eq!(
            offline(OfflineReason::Unreachable),
            Some(("Can't reach your PC", false))
        );
    }

    #[test]
    fn status_shows_nothing_while_the_connection_is_up() {
        assert_eq!(status(&Connection::Ready), None);
        assert_eq!(status(&Connection::Connecting), None);
    }

    #[gpui::test]
    fn takes_the_focus_to_its_heading_when_it_replaces_the_screen(cx: &mut gpui::TestAppContext) {
        cx.update(|cx| {
            cx.set_global(ShellData {
                connection: Connection::Connecting,
                host: Some(HOME.into()),
                saved: saved(),
                ..ShellData::default()
            })
        });
        let cx = test_window(cx, |window, cx| {
            let data = cx.global::<ShellData>().clone();
            let shown = words(&data.connection, data.host.as_deref(), &data.saved, false).unwrap();
            screen(&data, shown, window, cx)
        });
        cx.run_until_parked();
        assert!(
            cx.update(|window, cx| window.focused(cx)).is_none(),
            "connecting: the focus stays put"
        );

        cx.update(|_, cx| cx.global_mut::<ShellData>().connection = Connection::Removed);
        cx.update(|window, cx| window.draw(cx).clear(cx));
        cx.run_until_parked();
        assert!(
            cx.update(|window, cx| window.focused(cx)).is_some(),
            "removed: the heading takes the focus"
        );
    }

    #[gpui::test]
    fn stays_and_says_why_when_the_pc_cant_be_forgotten(cx: &mut gpui::TestAppContext) {
        cx.update(|cx| {
            cx.set_global(ShellData {
                connection: Connection::Removed,
                host: Some(HOME.into()),
                saved: saved(),
                problem: Some("Windows couldn't delete this PC's key.".into()),
                ..ShellData::default()
            })
        });
        let cx = test_window(cx, |window, cx| {
            let data = cx.global::<ShellData>().clone();
            let shown = words(&data.connection, data.host.as_deref(), &data.saved, false).unwrap();
            screen(&data, shown, window, cx)
        });
        assert!(
            cx.debug_bounds("connection.problem").is_some(),
            "the reason shows"
        );
        assert!(
            cx.debug_bounds("connection.title").is_some(),
            "the screen stays"
        );
    }
}
