//! Devices in Settings (Phase 3 plan T5.5; `devices/devices-section.tsx`, `pair-dialog.tsx`, `relay-row.tsx`,
//! `use-devices.ts`, `pairing.ts`; row 15): the phones and other PCs paired with this one, Pair a device, Rename and
//! Revoke, and — in this PC's own window, and on a Mac paired with it — the relay and the firewall note. The list is read
//! when the section opens and again on `devices.changed`. A pairing code exists only in its dialog: closing the dialog by
//! any route cancels it.
//!
//! A Mac paired with the PC (plan 0.7.S1) is not at the PC: it speaks of "your PC", marks and warns about its own row,
//! asks before a relay change that could cut it off, and turns its controls off while the PC can't be reached, or until it
//! has read the PC again. A link that closes before an answer proves nothing: the connection that follows settles it. A
//! Windows window, paired or not, is as it was.

use std::sync::Arc;
use std::time::Duration;

use client::RpcError;
use desktop_host::remote_hosts::HostStore as _;
use futures::StreamExt as _;
use gpui::{
    AnyElement, App, AppContext as _, AsyncApp, Bounds, ClipboardItem, Context, Entity,
    InteractiveElement as _, IntoElement, ParentElement as _, Role, SharedString,
    StatefulInteractiveElement as _, Styled as _, Task, WeakEntity, Window, canvas, div, point, px,
    size, svg,
};
use gpui_kit::component::WindowExt as _;
use gpui_kit::component::input::InputState;
use protocol::model::SettingsPatch;
use protocol::relay::DEFAULT_RELAY_URL;
use protocol::remote::{
    Device, DevicesRename, PairingStart, RelayState, RelayStatus, RelayUrl, RemoteName,
    RemoteStatus,
};
use protocol::wire::{Empty, Id, method};
use qrcodegen::{QrCode, QrCodeEcc};

use super::diagnostics::value;
use crate::guard::{guarded, guarded_async};
use crate::live::DeviceFile;
use crate::model::connection::RequestError;
use crate::model::format::{stamp, time_ago};
use crate::model::labels::error_text;
use crate::model::logins::LiveState as _;
use crate::model::state::Connection;
use crate::semantic::SemanticExt as _;
use crate::ui::fields::{TextField, label, problem};
use crate::ui::primitives::button::{Pill, PillVariant};
use crate::ui::primitives::dialog::{self, open_dialog, title};
use crate::ui::shell::Chrome;
use crate::ui::store;
use crate::ui::style::{TypeExt as _, hsla, palette, r, theme};

const NOTE: &str = "Every paired device has full control of Tjommie, including pairing and revoking devices. Phones and \
                    other PCs can connect over Wi-Fi or, through the relay, from anywhere. This PC has to be awake. This \
                    PC's own window always works.";
const FIREWALL: &str =
    "On the same Wi-Fi, Windows Firewall asks once. If you say no, the relay still works.";
const NOT_LISTENING: &str = "This PC isn't accepting devices right now.";
const HOW_TO_PAIR: &str = "Open Tjommie on the phone or other PC, and scan this code or paste it there. It works once \
                           and lasts ten minutes. Pairing works on the same Wi-Fi as this PC, or over mobile data when \
                           the relay is on.";
const REVOKE_NOTE: &str = "It is cut off at once and can't connect again unless you pair it again. Your other devices \
                           aren't affected.";

// What This Mac says: the Mac's own Tjommie, which is the host (plan M3, L2).
const THIS_MAC_NOTE: &str = "Every paired device has full control of Tjommie, including pairing and revoking devices. \
                             Phones and other computers can connect over Wi-Fi or, through the relay, from anywhere. \
                             This Mac has to be awake. This Mac's own window always works.";
const THIS_MAC_FIREWALL: &str = "On the same Wi-Fi, macOS may ask once to allow incoming connections. If you say no, \
                                 the relay still works.";
const THIS_MAC_NOT_LISTENING: &str = "This Mac isn't accepting devices right now.";
const THIS_MAC_HOW_TO_PAIR: &str = "Open Tjommie on the phone or other computer, and scan this code or paste it \
                                    there. It works once and lasts ten minutes. Pairing works on the same Wi-Fi as \
                                    this Mac, or over mobile data when the relay is on.";

// What a Mac paired with the PC says instead.
const MAC_NOTE: &str = "Every paired device has full control of Tjommie, including pairing and revoking devices. Phones \
                        and other computers can connect over Wi-Fi or, through the relay, from anywhere. Your PC has to \
                        be awake. Tjommie's own window on your PC always works.";
const MAC_FIREWALL: &str = "On the same Wi-Fi, the host PC's Windows Firewall asks once, on that PC's screen. If you \
                            say no there, the relay still works.";
const MAC_NOT_LISTENING: &str = "Your PC isn't accepting devices right now.";
const MAC_HOW_TO_PAIR: &str = "Open Tjommie on the phone or other computer, and scan this code or paste it there. It \
                               works once and lasts ten minutes. Pairing works on the same Wi-Fi as your PC, or over \
                               mobile data when the relay is on.";
const MAC_REVOKE_NOTE: &str = "This Mac is disconnected from your PC at once. When Tjommie here next reaches your PC, \
                               it says the PC removed this device. To use it again, you must pair this Mac again with a \
                               new pairing code for your PC.";
const MAC_REVOKE_WAITING: &str = "The connection closed before your PC answered. Waiting to hear from it whether this \
                                  Mac was revoked.";
const MAC_STILL_PAIRED: &str = "This Mac is still paired with your PC. Try again.";
const MAC_REVOKED: &str = "Your PC revoked it.";
const MAC_REMOVED: &str = "Your PC removed this Mac.";
const MAC_AWAY: &str = "Tjommie isn't connected to your PC, so nothing here can be changed. What you see may be out of \
                        date.";
const MAC_RELAY_WARNING: &str = "Changing or turning off the relay address can disconnect this Mac if you are not on \
                                 the same Wi-Fi as your PC.";
const MAC_RELAY_UNANSWERED: &str =
    "The connection closed before your PC answered. The address may or may not have changed.";

/// How often a paired Mac looks at the connection while a closed link leaves a call unanswered.
const LOOK_AGAIN: Duration = Duration::from_millis(500);

/// What the connection that follows a closed link says.
enum After {
    /// The PC refused this device: it removed it.
    Removed,
    /// The PC answered something asked since, which only a new link can carry: this Mac is still paired.
    Answered,
}

/// Waits for the connection that follows a link closed on an unanswered call, for as long as `waiting` says the outcome is
/// still wanted (`None` once it isn't). While the connection reads ready it asks the PC for its devices: ready alone may
/// still be said of the link that closed, which can't answer, and a PC answers nothing from a device it removed. `pc` is
/// the PC the call was sent to: while the window is on another, its connection says nothing.
async fn after_the_cut(
    pc: Option<String>,
    waiting: impl Fn(&mut App) -> bool,
    cx: &mut AsyncApp,
) -> Option<After> {
    loop {
        cx.background_executor().timer(LOOK_AGAIN).await;
        let (on, connection) = cx.update(|cx| {
            waiting(cx).then(|| {
                let state = store::state(cx);
                (state.host.clone(), state.connection.clone())
            })
        })?;
        if on != pc {
            continue;
        }
        match connection {
            Connection::Removed => return Some(After::Removed),
            Connection::Ready => {
                let asked = cx.update(|cx| store::request::<method::DevicesList>(cx, Empty {}));
                // Any answer proves a new link, the PC's error too: a link that closed carries neither.
                if matches!(
                    asked.await,
                    Ok(_) | Err(RequestError::Rpc(RpcError::Daemon { .. }))
                ) {
                    return cx.update(|cx| waiting(cx)).then_some(After::Answered);
                }
            }
            _ => {}
        }
    }
}

/// Whether this is a Mac paired with the PC. A Windows window can be paired with another PC too and stays as it was, so a
/// saved host alone doesn't say.
fn paired_mac(cx: &App) -> bool {
    Chrome::of(cx) == Chrome::Mac && store::state(cx).host.is_some()
}

/// The id the PC this window is on knows this device by: what pairing, and each connection since, saved in
/// `desktop-ui.json`.
fn own_device(cx: &App) -> Option<String> {
    let host = store::state(cx).host.as_deref()?;
    cx.try_global::<DeviceFile>()?
        .0
        .hosts()
        .into_iter()
        .find(|saved| saved.id == host)?
        .device_id
}

/// "9:41" while there is time, "Expired" once there is none (`countdown`). The code works once and for ten minutes.
pub fn countdown(expires: &str, now_ms: i64) -> (String, bool) {
    let end = expires
        .parse::<jiff::Timestamp>()
        .map_or(0, |at| at.as_millisecond());
    let left = (end - now_ms).max(0);
    if left == 0 {
        return ("Expired".to_owned(), true);
    }
    let seconds = (left + 999) / 1000;
    (format!("{}:{:02}", seconds / 60, seconds % 60), false)
}

/// How the relay is doing, as the PC last said (`RelayRow`): its state, and whether push works through it once it is
/// connected.
pub fn relay_line(relay: &RelayStatus) -> String {
    let state = match relay.state {
        RelayState::Online => "Connected",
        RelayState::Connecting => "Connecting",
        RelayState::Error => "Can't reach the relay",
        RelayState::Off => "Off",
    };
    match (relay.state, relay.push) {
        (RelayState::Online, true) => format!("{state} · Push: available"),
        (RelayState::Online, false) => format!("{state} · Push: not set up on this relay"),
        _ => state.to_owned(),
    }
}

/// What a typed relay address saves as (`saveRelayUrl`'s check): none to turn the relay off, or an https address.
pub fn relay_address(typed: &str) -> Result<Option<RelayUrl>, &'static str> {
    let trimmed = typed.trim();
    if trimmed.is_empty() {
        return Ok(None);
    }
    match RelayUrl::new(trimmed) {
        Ok(url) if url.as_str().starts_with("https://") => Ok(Some(url)),
        _ => Err("Use an https:// address."),
    }
}

fn devices_event(event: &protocol::Event) -> bool {
    matches!(event, protocol::Event::DevicesChanged(_))
}

/// The paired devices and what the host is doing (`useDevices`), read when the section opens and again whenever the
/// host says its devices changed.
struct Devices {
    list: Option<Vec<Device>>,
    status: Option<RemoteStatus>,
    error: Option<SharedString>,
    /// The link, by its number, and the `tick` of the last read. Only a paired Mac's reads name a link.
    read_for: Option<(Option<u64>, u64)>,
    tick: u64,
    /// Whether the PC has answered a read, well or not. A paired Mac forgets it when its link goes.
    answered: bool,
    /// The links a paired Mac has lost: a read asked before the last one answers nothing.
    cuts: u64,
    _events: Task<()>,
}

impl Devices {
    fn new(cx: &mut Context<Self>) -> Self {
        let mut feed = store::events(cx, devices_event);
        let events = cx.spawn(async move |this, cx| {
            guarded_async("follow the devices' changes", async move {
                while feed.arrivals.next().await.is_some() {
                    while let Ok(()) = feed.arrivals.try_recv() {}
                    let reloaded = this.update(cx, |devices, cx| {
                        devices.tick += 1;
                        cx.notify();
                    });
                    if reloaded.is_err() {
                        break;
                    }
                }
            })
            .await;
        });
        Devices {
            list: None,
            status: None,
            error: None,
            read_for: None,
            tick: 0,
            answered: false,
            cuts: 0,
            _events: events,
        }
    }

    fn reload(&mut self, cx: &mut Context<Self>) {
        self.tick += 1;
        cx.notify();
    }
}

/// Reads the list and the status when what they were read for changed.
fn read(devices: &Entity<Devices>, cx: &mut App) {
    let ready = store::state(cx).connection == Connection::Ready;
    let mac = paired_mac(cx);
    // A paired Mac reads over one link, known by its number: a window nobody drew while one was lost and the next made
    // never saw "not ready". `None` without a link, and in every other window, which reads again only when `tick` moves.
    let link = (mac && ready)
        .then(|| store::live_state(cx).daemon_generation())
        .flatten();
    if devices.read(cx).read_for.is_some_and(|(on, _)| on != link) {
        // What was read, or is still awaited, belongs to a link that is gone, and nothing was heard of changes since.
        devices.update(cx, |devices, _| {
            devices.read_for = None;
            devices.answered = false;
            devices.error = None;
            devices.cuts += 1;
        });
    }
    let wanted = (link, devices.read(cx).tick);
    if !ready || (mac && link.is_none()) || devices.read(cx).read_for == Some(wanted) {
        return;
    }
    devices.update(cx, |devices, _| devices.read_for = Some(wanted));
    let cuts = devices.read(cx).cuts;
    let (list, status) = (
        store::request::<method::DevicesList>(cx, Empty {}),
        store::request::<method::RemoteStatus>(cx, Empty {}),
    );
    let devices = devices.downgrade();
    cx.spawn(async move |cx| {
        guarded_async("read the paired devices", async move {
            let read = match (list.await, status.await) {
                (Ok(list), Ok(status)) => Ok((list, status)),
                (Err(error), _) | (_, Err(error)) => Err(error_text(&error)),
            };
            let _ = cx.update(|cx| {
                devices.update(cx, |devices, cx| {
                    if devices.cuts != cuts {
                        return;
                    }
                    devices.answered = true;
                    match read {
                        Ok((list, status)) => {
                            devices.list = Some(list);
                            devices.status = Some(status);
                            devices.error = None;
                        }
                        Err(error) => devices.error = Some(error.into()),
                    }
                    cx.notify();
                })
            });
        })
        .await;
    })
    .detach();
}

/// A device's line: when it was paired, and whether it is on the line or when it was last seen.
fn device_line(device: &Device, connected: bool, now: &jiff::Zoned) -> String {
    let seen = if connected {
        "Connected now".to_owned()
    } else {
        match &device.last_seen_at {
            Some(seen) => format!("Last seen {}", time_ago(seen, now)),
            None => "Not seen yet".to_owned(),
        }
    };
    format!("Paired {} · {seen}", stamp(&device.paired_at, now))
}

/// The section's line under its title, drawn as `frame` draws one but here, where a view test can read what is on screen.
/// A paired Mac's has a node of its own. Elsewhere the app's tree is `frame`'s and the node exists only under test: the
/// Windows pins hold the words and their style, which both branches below share, not that a release build draws them
/// (`frame` gives no handle to a note of its own).
fn section_note(mac: bool, cx: &App) -> AnyElement {
    let text = if mac {
        MAC_NOTE
    } else if crate::ui::this_mac::this_mac(cx) {
        THIS_MAC_NOTE
    } else {
        NOTE
    };
    let theme = theme(cx);
    let line = div()
        .mt(r(theme.space.s8))
        .type_style(&theme.typography.desktop.ui)
        .text_color(hsla(palette(cx).text.secondary))
        .child(text);
    if mac || cfg!(test) {
        line.semantic("settings.devices.note", Role::Paragraph)
            .aria_label(text)
            .into_any_element()
    } else {
        line.into_any_element()
    }
}

pub(super) fn section(window: &mut Window, cx: &mut App) -> AnyElement {
    let devices = window.use_keyed_state("settings.devices.state", cx, |_, cx| Devices::new(cx));
    read(&devices, cx);
    let own_window = store::state(cx).host.is_none();
    let mac = paired_mac(cx);
    let ready = store::state(cx).connection == Connection::Ready;
    let away = mac && !ready;
    let own = mac.then(|| own_device(cx)).flatten();
    let saved_relay = store::state(cx).settings.as_ref().and_then(|settings| {
        settings
            .relay_url
            .as_ref()
            .map(|url| url.as_str().to_owned())
    });
    let (list, status, error) = {
        let devices = devices.read(cx);
        (
            devices.list.clone(),
            devices.status.clone(),
            devices.error.clone(),
        )
    };
    let answered = devices.read(cx).answered;
    // On a paired Mac that can't reach its PC, hasn't read it since it could, or couldn't, the devices' controls are off
    // and what was read earlier about the connections isn't shown as news.
    let off = mac && (!answered || error.is_some());
    // The relay's address is the PC's setting: a paired Mac changes it only while it can reach the PC and has read it.
    let relay_usable = !mac || (answered && store::state(cx).settings.is_some());
    let relay_status = status
        .as_ref()
        .filter(|_| !off)
        .map(|status| status.relay.clone());
    let relay = (own_window || mac)
        .then(|| relay_row(saved_relay, relay_status, mac, relay_usable, window, cx));
    let now = jiff::Zoned::now();
    let theme = theme(cx);
    let colors = palette(cx);
    let active: Vec<Device> = list
        .iter()
        .flatten()
        .filter(|device| device.revoked_at.is_none())
        .cloned()
        .collect();
    let rows: Vec<AnyElement> = active
        .iter()
        .map(|device| {
            let connected = !off
                && status
                    .as_ref()
                    .is_some_and(|status| status.connected_device_ids.contains(&device.id));
            let id = &device.id;
            let this_mac = own.as_ref() == Some(id);
            let name = div()
                .truncate()
                .type_style(&theme.typography.desktop.ui_strong)
                .text_color(hsla(colors.text.primary))
                .child(device.name.as_str().to_owned());
            let name: AnyElement = if this_mac {
                div()
                    .flex()
                    .items_center()
                    .gap(r(theme.space.s8))
                    .child(name.min_w_0())
                    .child(
                        div()
                            .semantic(format!("settings.devices.{id}.this"), Role::Paragraph)
                            .aria_label("This device")
                            .flex_none()
                            .h(r(22.))
                            .flex()
                            .items_center()
                            .px(r(theme.space.s8))
                            .rounded_full()
                            .bg(hsla(colors.surface.sunk))
                            .type_style(&theme.typography.desktop.meta)
                            .text_color(hsla(colors.text.primary))
                            .child("This device"),
                    )
                    .into_any_element()
            } else {
                name.into_any_element()
            };
            let (renaming, revoking) = (
                (device.clone(), devices.clone()),
                (device.clone(), devices.clone()),
            );
            div()
                .semantic(format!("settings.devices.{id}"), Role::ListItem)
                .aria_label(device.name.as_str().to_owned())
                .flex()
                .flex_wrap()
                .items_center()
                .gap(r(theme.space.s12))
                .p(r(theme.space.s16))
                .rounded(r(theme.radius.field))
                .bg(hsla(colors.surface.raised))
                .child(
                    svg()
                        .path("icons/i/175/smartphone.svg")
                        .size(r(20.))
                        .flex_none()
                        .text_color(hsla(colors.icon.base)),
                )
                .child(div().flex_1().min_w_0().child(name).child(value(
                    format!("settings.devices.{id}.line"),
                    device_line(device, connected, &now),
                    cx,
                )))
                .child(
                    div()
                        .flex()
                        .gap(r(theme.space.s8))
                        .child(
                            Pill::new(format!("settings.devices.{id}.rename"), "Rename")
                                .name(format!("Rename {}", device.name.as_str()))
                                .small()
                                .disabled(off)
                                .on_press(move |window, cx| {
                                    open_rename(renaming.0.clone(), renaming.1.clone(), window, cx)
                                }),
                        )
                        .child(
                            Pill::new(format!("settings.devices.{id}.revoke"), "Revoke")
                                .name(format!("Revoke {}", device.name.as_str()))
                                .small()
                                .variant(PillVariant::Danger)
                                .disabled(off)
                                .on_press(move |window, cx| {
                                    let (device, devices) = revoking.clone();
                                    open_revoke(device, devices, this_mac, window, cx)
                                }),
                        ),
                )
                .into_any_element()
        })
        .collect();
    let body: AnyElement = match &list {
        None if error.is_none() && !away => {
            value("settings.devices.loading", "Loading devices", cx)
        }
        None => div().into_any_element(),
        Some(_) if active.is_empty() => {
            value("settings.devices.none", "No devices paired yet.", cx)
        }
        Some(_) => div()
            .semantic("settings.devices.list", Role::List)
            .aria_label("Paired devices")
            .flex()
            .flex_col()
            .gap(r(theme.space.s12))
            .children(rows)
            .into_any_element(),
    };
    super::frame("devices", "Devices", "", cx)
        .child(section_note(mac, cx))
        .children(away.then(|| {
            div()
                .mt(r(theme.space.s12))
                .child(value("settings.devices.offline", MAC_AWAY, cx))
        }))
        .child(
            div().mt(r(theme.space.s16)).child(
                Pill::new("settings.devices.pair", "Pair a device")
                    .variant(PillVariant::Primary)
                    .small()
                    .disabled(off)
                    .on_press(open_pair),
            ),
        )
        .children(
            status
                .as_ref()
                .filter(|status| !off && !status.listening)
                .map(|_| {
                    div().mt(r(theme.space.s12)).child(value(
                        "settings.devices.not_listening",
                        if mac {
                            MAC_NOT_LISTENING
                        } else if crate::ui::this_mac::this_mac(cx) {
                            THIS_MAC_NOT_LISTENING
                        } else {
                            NOT_LISTENING
                        },
                        cx,
                    ))
                }),
        )
        .children((mac && ready && error.is_some()).then(|| {
            let devices = devices.clone();
            div().mt(r(theme.space.s12)).flex().child(
                Pill::new("settings.devices.retry", "Try again")
                    .small()
                    .on_press(move |_, cx| devices.update(cx, |devices, cx| devices.reload(cx))),
            )
        }))
        .children(error.map(|error| problem("settings.devices.problem", error, cx)))
        .child(div().mt(r(theme.space.s24)).child(body))
        .children(relay.map(|relay| {
            div()
                .mt(r(theme.space.s24))
                .flex()
                .flex_col()
                .gap(r(theme.space.s12))
                .child(relay)
                .child(value(
                    "settings.devices.firewall",
                    if mac {
                        MAC_FIREWALL
                    } else if crate::ui::this_mac::this_mac(cx) {
                        THIS_MAC_FIREWALL
                    } else {
                        FIREWALL
                    },
                    cx,
                ))
        }))
        .into_any_element()
}

// The relay (`RelayRow`).

struct Relay {
    draft: Entity<InputState>,
    busy: bool,
    problem: Option<SharedString>,
}

fn save_relay(relay: &Entity<Relay>, typed: String, cx: &mut App) {
    let url = match relay_address(&typed) {
        Ok(url) => url,
        Err(said) => {
            relay.update(cx, |relay, cx| {
                relay.problem = Some(said.into());
                cx.notify();
            });
            return;
        }
    };
    relay.update(cx, |relay, cx| {
        relay.busy = true;
        relay.problem = None;
        cx.notify();
    });
    let mac = paired_mac(cx);
    let call = store::request::<method::SettingsSet>(
        cx,
        SettingsPatch {
            chain_limit: None,
            relay_url: Some(url),
        },
    );
    let relay = relay.downgrade();
    let pc = store::state(cx).host.clone();
    cx.spawn(async move |cx| {
        guarded_async("save the relay's address", async move {
            let saved = call.await;
            // The change itself can take this Mac's link with it before the PC answers.
            let unanswered = mac && matches!(saved, Err(RequestError::Rpc(RpcError::Closed(_))));
            let _ = cx.update(|cx| {
                relay.update(cx, |relay, cx| {
                    relay.busy = false;
                    relay.problem = if unanswered {
                        Some(MAC_RELAY_UNANSWERED.into())
                    } else {
                        saved.err().map(|error| error_text(&error).into())
                    };
                    cx.notify();
                })
            });
            if !unanswered {
                return;
            }
            // The line stands until the PC answers a new link, which has read its address; another may replace it first.
            let waiting = |cx: &mut App| {
                relay.upgrade().is_some_and(|relay| {
                    relay.read(cx).problem.as_deref() == Some(MAC_RELAY_UNANSWERED)
                })
            };
            if let Some(After::Answered) = after_the_cut(pc, waiting, cx).await {
                let _ = cx.update(|cx| {
                    relay.update(cx, |relay, cx| {
                        relay.problem = None;
                        cx.notify();
                    })
                });
            }
        })
        .await;
    })
    .detach();
}

/// What a relay button does. On a paired Mac (`ask`) a change can take away the Mac's own way to the PC, so it is asked
/// about first; an address the PC would refuse is said in place and never asked about.
fn change_relay(
    relay: &Entity<Relay>,
    typed: String,
    action: &'static str,
    ask: bool,
    window: &mut Window,
    cx: &mut App,
) {
    match relay_address(&typed) {
        Ok(url) if ask => {
            relay.update(cx, |relay, cx| {
                relay.problem = None;
                cx.notify();
            });
            ask_relay(relay.clone(), typed, url.is_none(), action, window, cx);
        }
        _ => save_relay(relay, typed, cx),
    }
}

/// The paired Mac's question before the relay's address changes. Cancel sends nothing and leaves what was typed.
fn ask_relay(
    relay: Entity<Relay>,
    typed: String,
    off: bool,
    action: &'static str,
    window: &mut Window,
    cx: &mut App,
) {
    open_dialog(window, cx, move |dialog, window, cx| {
        let theme = theme(cx);
        let confirm = {
            let (relay, typed) = (relay.clone(), typed.clone());
            Pill::new("dialog.confirm", if off { "Turn off" } else { action })
                .variant(PillVariant::Danger)
                .on_press(move |window, cx| {
                    window.close_dialog(cx);
                    save_relay(&relay, typed.clone(), cx);
                })
        };
        dialog
            .w(window.rem_size() * 20.0)
            .title(title(
                if off {
                    "Turn off the relay?"
                } else {
                    "Change the relay address?"
                },
                cx,
            ))
            // unguarded: returns a constant, nothing in it can panic
            .on_ok(|_, _, _| false)
            .child(div().mt(r(theme.space.s16)).child(value(
                "settings.devices.relay.confirm_note",
                MAC_RELAY_WARNING,
                cx,
            )))
            .footer(
                div()
                    .flex()
                    .justify_end()
                    .gap(r(theme.space.s8))
                    .child(
                        Pill::new("dialog.cancel", "Cancel")
                            .on_press(|window, cx| window.close_dialog(cx)),
                    )
                    .child(confirm),
            )
    });
}

fn relay_row(
    saved: Option<String>,
    state: Option<RelayStatus>,
    mac: bool,
    usable: bool,
    window: &mut Window,
    cx: &mut App,
) -> AnyElement {
    let start = saved.clone().unwrap_or_default();
    let relay = window.use_keyed_state(
        SharedString::from(format!("settings.devices.relay.{start}")),
        cx,
        move |window, cx| Relay {
            draft: cx.new(|cx| {
                InputState::new(window, cx)
                    .placeholder("https://")
                    .default_value(start.clone())
            }),
            busy: false,
            problem: None,
        },
    );
    let (draft, busy, failed) = {
        let relay = relay.read(cx);
        (relay.draft.clone(), relay.busy, relay.problem.clone())
    };
    let typed = draft.read(cx).value().to_string();
    let changed = typed.trim() != saved.as_deref().unwrap_or("");
    let locked = busy || !usable;
    let theme = theme(cx);
    let save = {
        let (relay, draft) = (relay.clone(), draft.clone());
        Pill::new("settings.devices.relay.save", "Save")
            .variant(PillVariant::Primary)
            .small()
            .disabled(locked || !changed)
            .on_press(move |window, cx| {
                let typed = draft.read(cx).value().to_string();
                change_relay(&relay, typed, "Save", mac, window, cx)
            })
    };
    let public = DEFAULT_RELAY_URL
        .filter(|public| saved.as_deref() != Some(*public))
        .map(|public| {
            let relay = relay.clone();
            let words = if mac {
                "Reset to the public relay"
            } else {
                "Use the public relay"
            };
            Pill::new("settings.devices.relay.public", words)
                .small()
                .disabled(locked)
                .on_press(move |window, cx| {
                    change_relay(&relay, public.to_owned(), "Reset", mac, window, cx)
                })
        });
    // A paired Mac's own actions: Reset beside Turn off (an emptied address saved does the same).
    let (public, actions) = if mac {
        let off = saved.is_some().then(|| {
            let relay = relay.clone();
            Pill::new("settings.devices.relay.off", "Turn off")
                .small()
                .disabled(locked)
                .on_press(move |window, cx| {
                    change_relay(&relay, String::new(), "Turn off", mac, window, cx)
                })
        });
        let actions = div()
            .flex()
            .flex_wrap()
            .gap(r(theme.space.s8))
            .children(public)
            .children(off);
        (None, Some(actions))
    } else {
        (public, None)
    };
    let line = state.map(|relay| value("settings.devices.relay.state", relay_line(&relay), cx));
    super::card(cx)
        .py(r(theme.space.s16))
        .gap(r(theme.space.s12))
        .child(
            div()
                .flex()
                .flex_wrap()
                .items_center()
                .justify_between()
                .gap(r(theme.space.s12))
                .child(
                    div()
                        .type_style(&theme.typography.desktop.ui_strong)
                        .text_color(hsla(palette(cx).text.primary))
                        .child("Relay"),
                )
                .children(line),
        )
        .child(
            div().flex().flex_col().child(label("Address", cx)).child(
                div()
                    .flex()
                    .gap(r(theme.space.s8))
                    .child(div().flex_1().min_w_0().child(TextField::new(
                        "settings.devices.relay.address",
                        "Address",
                        &draft,
                    )))
                    .child(save),
            ),
        )
        .children(failed.map(|said| problem("settings.devices.relay.problem", said, cx)))
        .children(public)
        .children(actions)
        .into_any_element()
}

// The dialogs.

fn closer(form: gpui::AnyWindowHandle, cx: &mut App) {
    let _ = form.update(cx, |_, window, cx| window.close_dialog(cx));
}

/// Rename device (`RenameBody`): starts with the name; Save is off until it changes.
struct Rename {
    device: Device,
    name: Entity<InputState>,
    busy: bool,
    problem: Option<SharedString>,
}

fn open_rename(device: Device, devices: Entity<Devices>, window: &mut Window, cx: &mut App) {
    let start = device.name.as_str().to_owned();
    let name = cx.new(|cx| InputState::new(window, cx).default_value(start));
    let form = cx.new(|_| Rename {
        device,
        name: name.clone(),
        busy: false,
        problem: None,
    });
    let handle = window.window_handle();
    open_dialog(window, cx, move |dialog, window, cx| {
        let state = form.read(cx);
        let typed = state.name.read(cx).value().trim().to_owned();
        let changed = !typed.is_empty() && typed != state.device.name.as_str();
        let ready = changed && !state.busy;
        let failed = state.problem.clone();
        let theme = theme(cx);
        let save = {
            let (form, devices) = (form.clone(), devices.clone());
            Pill::new("device_form.save", "Save")
                .variant(PillVariant::Primary)
                .disabled(!ready)
                .on_press(move |_, cx| rename(&form, &devices, handle, cx))
        };
        dialog
            .w(window.rem_size() * 20.0)
            .title(title("Rename device", cx))
            // unguarded: returns a constant, nothing in it can panic
            .on_ok(|_, _, _| false)
            .child(
                div()
                    .mt(r(theme.space.s16))
                    .flex()
                    .flex_col()
                    .child(label("Name", cx))
                    .child(TextField::new("device_form.name", "Name", &state.name)),
            )
            .problem(failed.map(|said| problem("device_form.problem", said, cx)))
            .footer(
                div()
                    .flex()
                    .justify_end()
                    .gap(r(theme.space.s8))
                    .child(
                        Pill::new("device_form.cancel", "Cancel")
                            .on_press(|window, cx| window.close_dialog(cx)),
                    )
                    .child(save),
            )
    });
    window.defer(cx, move |window, cx| {
        guarded("focus the device's name", || {
            name.update(cx, |name, cx| name.focus(window, cx))
        });
    });
}

fn rename(
    form: &Entity<Rename>,
    devices: &Entity<Devices>,
    window: gpui::AnyWindowHandle,
    cx: &mut App,
) {
    let (id, typed) = {
        let state = form.read(cx);
        (
            state.device.id.clone(),
            state.name.read(cx).value().trim().to_owned(),
        )
    };
    let name = match RemoteName::new(&typed) {
        Ok(name) => name,
        Err(invalid) => {
            form.update(cx, |form, cx| {
                form.problem = Some(invalid.0.into());
                cx.notify();
            });
            return;
        }
    };
    form.update(cx, |form, cx| {
        form.busy = true;
        form.problem = None;
        cx.notify();
    });
    let call = store::request::<method::DevicesRename>(cx, DevicesRename { id, name });
    let (form, devices) = (form.downgrade(), devices.downgrade());
    cx.spawn(async move |cx| {
        guarded_async("rename a device", async move {
            let renamed = call.await;
            cx.update(|cx| match renamed {
                Ok(_) => {
                    let _ = devices.update(cx, |devices, cx| devices.reload(cx));
                    closer(window, cx);
                }
                Err(error) => {
                    let _ = form.update(cx, |form, cx| {
                        form.busy = false;
                        form.problem = Some(error_text(&error).into());
                        cx.notify();
                    });
                }
            });
        })
        .await;
    })
    .detach();
}

/// Revoke (`RevokeDevice`): asks, and says why a refusal happened without closing.
struct Revoke {
    busy: bool,
    problem: Option<SharedString>,
    /// The paired Mac's own revoke ended in a closed link, and the connection hasn't said what became of it.
    unanswered: bool,
    /// How a paired Mac's revoke ended, where its dialog couldn't be closed for it (`finish_revoke`).
    ended: Option<&'static str>,
}

/// `this_mac`: the row is the paired Mac asking, which the PC cuts off.
fn open_revoke(
    device: Device,
    devices: Entity<Devices>,
    this_mac: bool,
    window: &mut Window,
    cx: &mut App,
) {
    let form = cx.new(|_| Revoke {
        busy: false,
        problem: None,
        unanswered: false,
        ended: None,
    });
    let handle = window.window_handle();
    let name = device.name.as_str().to_owned();
    open_dialog(window, cx, move |dialog, window, cx| {
        let state = form.read(cx);
        let (busy, unanswered, failed) = (state.busy, state.unanswered, state.problem.clone());
        let ended = state.ended;
        let theme = theme(cx);
        let revoke = {
            let (form, devices, id) = (form.clone(), devices.clone(), device.id.clone());
            let words = match (busy, this_mac) {
                _ if unanswered => "Waiting…",
                (true, _) => "Revoking…",
                (false, true) => "Revoke this Mac",
                (false, false) => "Revoke",
            };
            Pill::new("dialog.confirm", words)
                .variant(PillVariant::Danger)
                .disabled(busy)
                .on_press(move |_, cx| revoke(&form, &devices, id.clone(), this_mac, handle, cx))
        };
        dialog
            .w(window.rem_size() * 20.0)
            .title(title(
                if this_mac {
                    "Revoke this Mac?".to_owned()
                } else {
                    format!("Revoke {name}?")
                },
                cx,
            ))
            // unguarded: returns a constant, nothing in it can panic
            .on_ok(|_, _, _| false)
            .child(div().flex().flex_col().gap(r(theme.space.s16)).child(value(
                "settings.devices.revoke_note",
                if this_mac {
                    MAC_REVOKE_NOTE
                } else {
                    REVOKE_NOTE
                },
                cx,
            )))
            .problem(if let Some(how) = ended {
                Some(value("settings.devices.revoke_done", how, cx))
            } else if unanswered {
                Some(value(
                    "settings.devices.revoke_waiting",
                    MAC_REVOKE_WAITING,
                    cx,
                ))
            } else {
                failed.map(|said| problem("settings.devices.revoke_problem", said, cx))
            })
            .footer(
                div()
                    .flex()
                    .justify_end()
                    .gap(r(theme.space.s8))
                    .child(
                        Pill::new(
                            "dialog.cancel",
                            if unanswered || ended.is_some() {
                                "Close"
                            } else {
                                "Cancel"
                            },
                        )
                        .on_press(|window, cx| window.close_dialog(cx)),
                    )
                    .children(ended.is_none().then_some(revoke)),
            )
    });
}

/// The revoke is over, and its dialog goes. `own` is the paired Mac's: that dialog's number. Another may have been opened
/// since, after it was closed or over it ("Pair with another PC…" opens from the menu), and closing would take that one:
/// the revoke's own, if it is still there, says instead how it ended.
fn finish_revoke(
    form: &WeakEntity<Revoke>,
    window: gpui::AnyWindowHandle,
    own: Option<u64>,
    how: &'static str,
    cx: &mut App,
) {
    if own.is_none_or(|own| dialog::opened(cx) == own) {
        closer(window, cx);
    } else {
        let _ = form.update(cx, |form, cx| {
            form.ended = Some(how);
            cx.notify();
        });
    }
}

fn revoke(
    form: &Entity<Revoke>,
    devices: &Entity<Devices>,
    id: String,
    this_mac: bool,
    window: gpui::AnyWindowHandle,
    cx: &mut App,
) {
    form.update(cx, |form, cx| {
        form.busy = true;
        form.problem = None;
        cx.notify();
    });
    let own = paired_mac(cx).then(|| dialog::opened(cx));
    let pc = store::state(cx).host.clone();
    let call = store::request::<method::DevicesRevoke>(cx, Id { id });
    let (form, devices) = (form.downgrade(), devices.downgrade());
    cx.spawn(async move |cx| {
        guarded_async("revoke a device", async move {
            let revoked = call.await;
            if this_mac && matches!(revoked, Err(RequestError::Rpc(RpcError::Closed(_)))) {
                settle_own_revoke(form, window, own, pc, cx).await;
                return;
            }
            cx.update(|cx| match revoked {
                Ok(_) => {
                    let _ = devices.update(cx, |devices, cx| devices.reload(cx));
                    finish_revoke(&form, window, own, MAC_REVOKED, cx);
                }
                Err(error) => {
                    let _ = form.update(cx, |form, cx| {
                        form.busy = false;
                        form.problem = Some(error_text(&error).into());
                        cx.notify();
                    });
                }
            });
        })
        .await;
    })
    .detach();
}

/// The paired Mac's own revoke ended in a closed link, which proves nothing: the PC cuts a device off before it can answer
/// that device's own revoke, and a dropped network closes the link just the same. The dialog claims neither until the
/// connection that follows says, however long that takes while it stays open. Removed: it ends (`finish_revoke`), and the
/// app's own screen says so. Answered: the Mac is still paired, and the person can try again.
async fn settle_own_revoke(
    form: WeakEntity<Revoke>,
    window: gpui::AnyWindowHandle,
    own: Option<u64>,
    pc: Option<String>,
    cx: &mut AsyncApp,
) {
    let marked = cx.update(|cx| {
        form.update(cx, |form, cx| {
            form.unanswered = true;
            cx.notify();
        })
    });
    if marked.is_err() {
        return;
    }
    // The dialog holds the form: it lives as long as the dialog is open, whatever opens over it.
    let waiting = |_: &mut App| form.upgrade().is_some();
    match after_the_cut(pc, waiting, cx).await {
        Some(After::Removed) => cx.update(|cx| finish_revoke(&form, window, own, MAC_REMOVED, cx)),
        Some(After::Answered) => cx.update(|cx| {
            let _ = form.update(cx, |form, cx| {
                form.unanswered = false;
                form.busy = false;
                form.problem = Some(MAC_STILL_PAIRED.into());
                cx.notify();
            });
        }),
        None => {}
    }
}

/// Pair a device (`PairBody`): nothing is made until Show pairing code; the code lives only in this dialog.
struct Pairing {
    made: Option<PairingStart>,
    busy: bool,
    problem: Option<SharedString>,
    copied: bool,
    /// False once the dialog is gone: a code that arrives after that is cancelled at once, never shown.
    open: bool,
    _ticks: Option<Task<()>>,
}

/// Sends `pairing.cancel` for `id` and doesn't wait for the answer, as the TypeScript's `.catch(() => {})`.
fn cancel_code(id: String, cx: &mut App) {
    let call = store::request::<method::PairingCancel>(cx, Id { id });
    cx.spawn(async move |_| {
        guarded_async("cancel a pairing code", async move {
            let _ = call.await;
        })
        .await;
    })
    .detach();
}

/// Cancels the code, if one was made, and forgets it.
fn cancel_pairing(pairing: &Entity<Pairing>, cx: &mut App) {
    let made = pairing.update(cx, |pairing, _| {
        pairing.open = false;
        pairing.made.take()
    });
    if let Some(made) = made {
        cancel_code(made.id, cx);
    }
}

fn show_code(pairing: &Entity<Pairing>, cx: &mut App) {
    pairing.update(cx, |pairing, cx| {
        pairing.busy = true;
        pairing.problem = None;
        pairing.copied = false;
        cx.notify();
    });
    let call = store::request::<method::PairingCreate>(cx, Empty {});
    let weak = pairing.downgrade();
    cx.spawn(async move |cx| {
        guarded_async("make a pairing code", async move {
            let made = call.await;
            cx.update(|cx| {
                let open = weak.upgrade().is_some_and(|pairing| pairing.read(cx).open);
                match made {
                    // The dialog went while the code was on its way: it is cancelled, never shown.
                    Ok(made) if !open => cancel_code(made.id, cx),
                    Ok(made) => {
                        let _ = weak.update(cx, |pairing, cx| {
                            pairing.made = Some(made);
                            pairing.busy = false;
                            // The countdown, each second.
                            pairing._ticks = Some(cx.spawn(async move |this, cx| {
                                guarded_async("count the pairing code down", async move {
                                    loop {
                                        cx.background_executor()
                                            .timer(std::time::Duration::from_secs(1))
                                            .await;
                                        if this.update(cx, |_, cx| cx.notify()).is_err() {
                                            break;
                                        }
                                    }
                                })
                                .await;
                            }));
                            cx.notify();
                        });
                    }
                    Err(error) => {
                        let _ = weak.update(cx, |pairing, cx| {
                            pairing.busy = false;
                            pairing.problem = Some(error_text(&error).into());
                            cx.notify();
                        });
                    }
                }
            });
        })
        .await;
    })
    .detach();
}

/// The QR code, black on white whatever the theme: a code must be to scan (the one place raw colours are right, as the
/// TypeScript says).
fn qr(uri: &str) -> AnyElement {
    let Ok(code) = QrCode::encode_text(uri, QrCodeEcc::Medium) else {
        return div().into_any_element();
    };
    let code = Arc::new(code);
    div()
        .semantic("settings.devices.pair.qr", Role::Image)
        .aria_label("Pairing QR code")
        .mx_auto()
        .p(px(12.))
        .rounded(px(12.))
        .bg(gpui::white())
        .child(
            canvas(
                |_, _, _| {},
                move |bounds, _, window, _| {
                    let modules = code.size();
                    let module = bounds.size.width / modules.max(1) as f32;
                    for y in 0..modules {
                        for x in 0..modules {
                            if code.get_module(x, y) {
                                let at = point(
                                    bounds.origin.x + module * x as f32,
                                    bounds.origin.y + module * y as f32,
                                );
                                window.paint_quad(gpui::fill(
                                    Bounds::new(at, size(module, module)),
                                    gpui::black(),
                                ));
                            }
                        }
                    }
                },
            )
            .size(px(192.)),
        )
        .into_any_element()
}

fn open_pair(window: &mut Window, cx: &mut App) {
    let pairing = cx.new(|_| Pairing {
        made: None,
        busy: false,
        problem: None,
        copied: false,
        open: true,
        _ticks: None,
    });
    let closing = pairing.clone();
    let how = if paired_mac(cx) {
        MAC_HOW_TO_PAIR
    } else if crate::ui::this_mac::this_mac(cx) {
        THIS_MAC_HOW_TO_PAIR
    } else {
        HOW_TO_PAIR
    };
    open_dialog(window, cx, move |dialog, window, cx| {
        let state = pairing.read(cx);
        let now = jiff::Timestamp::now().as_millisecond();
        let left = state
            .made
            .as_ref()
            .map(|made| countdown(&made.expires, now));
        let theme = theme(cx);
        let colors = palette(cx);
        let showing = state
            .made
            .as_ref()
            .filter(|_| left.as_ref().is_some_and(|(_, expired)| !expired));
        let shown: AnyElement = match showing {
            Some(made) => {
                let copy = {
                    let (pairing, code) = (pairing.clone(), made.code.clone());
                    Pill::new(
                        "settings.devices.pair.copy",
                        if state.copied { "Copied" } else { "Copy code" },
                    )
                    .small()
                    .icon("copy")
                    .on_press(move |_, cx| {
                        cx.write_to_clipboard(ClipboardItem::new_string(code.clone()));
                        pairing.update(cx, |pairing, cx| {
                            pairing.copied = true;
                            cx.notify();
                        });
                    })
                };
                div()
                    .flex()
                    .flex_col()
                    .gap(r(theme.space.s12))
                    .child(qr(&made.uri))
                    .child(div().flex().justify_center().child(value(
                        "settings.devices.pair.left",
                        format!(
                            "Expires in {}",
                            left.as_ref().map_or("", |(text, _)| text.as_str())
                        ),
                        cx,
                    )))
                    .child(value("settings.devices.pair.or", "Or paste this code", cx))
                    .child(
                        div()
                            .semantic("settings.devices.pair.code", Role::Code)
                            .aria_label(made.code.clone())
                            .id("settings.devices.pair.code.scroll")
                            .max_h(r(96.))
                            .overflow_y_scroll()
                            .p(r(theme.space.s8))
                            .rounded(r(theme.radius.field))
                            .border_1()
                            .border_color(hsla(colors.line.field))
                            .type_style(&theme.typography.desktop.meta)
                            .font_family(crate::assets::MONO_FAMILY)
                            .text_color(hsla(colors.text.primary))
                            .child(made.code.clone()),
                    )
                    .child(div().flex().justify_end().child(copy))
                    .into_any_element()
            }
            None => {
                let expired = left.as_ref().is_some_and(|(_, expired)| *expired);
                let busy = state.busy;
                let make = {
                    let pill = Pill::new(
                        "settings.devices.pair.show",
                        if expired {
                            "Make a new code"
                        } else {
                            "Show pairing code"
                        },
                    )
                    .variant(PillVariant::Primary)
                    .small()
                    .disabled(busy);
                    let pairing = pairing.clone();
                    pill.on_press(move |_, cx| show_code(&pairing, cx))
                };
                div()
                    .flex()
                    .flex_col()
                    .gap(r(theme.space.s12))
                    .children(expired.then(|| {
                        value(
                            "settings.devices.pair.expired",
                            "That code expired. Make a new one.",
                            cx,
                        )
                    }))
                    .child(div().flex().justify_end().child(make))
                    .into_any_element()
            }
        };
        let close = {
            let pairing = pairing.clone();
            Pill::new(
                "settings.devices.pair.close",
                if state.made.is_some() {
                    "Cancel pairing"
                } else {
                    "Close"
                },
            )
            .on_press(move |window, cx| {
                cancel_pairing(&pairing, cx);
                window.close_dialog(cx);
            })
        };
        let failed = state.problem.clone();
        let closing = closing.clone();
        // pair-dialog.tsx's 420 px, as rems.
        dialog
            .w(window.rem_size() * 26.25)
            .title(title("Pair a device", cx))
            // unguarded: returns a constant, nothing in it can panic
            .on_ok(|_, _, _| false)
            // Closing it by any route cancels the code.
            .on_close(move |_, _, cx| {
                guarded("cancel the pairing code", || cancel_pairing(&closing, cx));
            })
            .child(
                div()
                    .mt(r(theme.space.s12))
                    .flex()
                    .flex_col()
                    .gap(r(theme.space.s16))
                    .child(value("settings.devices.pair.how", how, cx))
                    .child(shown),
            )
            .problem(failed.map(|said| problem("settings.devices.pair.problem", said, cx)))
            .footer(div().flex().justify_end().child(close))
    });
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::time::Duration;

    use gpui::{AppContext as _, TestAppContext};
    use protocol::remote::{Device, PairingStart, RelayState, RelayStatus, RemoteStatus};
    use protocol::wire::method;
    use serde_json::{Value, json};

    use super::{countdown, relay_address, relay_line};
    use crate::model::state::{AppState, Connection, OfflineReason};
    use crate::model::testing::FakeRpc;
    use crate::ui::primitives::dialog::open_confirm;
    use crate::ui::shell::Chrome;
    use crate::ui::shell::route::{Route, Section};
    use crate::ui::testing::{
        app, click, dialog_fits, dialog_fits_with_problem, draw, node, state, text,
    };

    fn device(id: &str, name: &str, seen: Option<&str>) -> Device {
        serde_json::from_value(json!({
            "id": id, "name": name, "publicKey": "A".repeat(43), "pairedAt": "2026-11-01T09:00:00.000Z",
            "lastSeenAt": seen, "revokedAt": null
        }))
        .unwrap()
    }

    fn status(connected: &[&str], listening: bool) -> RemoteStatus {
        serde_json::from_value(json!({
            "hostId": "host-1", "hostName": "Workshop PC", "listening": listening, "port": 47201,
            "connectedDeviceIds": connected, "relay": { "url": null, "state": "off", "push": false }
        }))
        .unwrap()
    }

    fn rpc(devices: Vec<Device>, remote: RemoteStatus) -> FakeRpc {
        FakeRpc::new()
            .on::<method::DevicesList>(move |_| Ok(devices.clone()))
            .on::<method::RemoteStatus>(move |_| Ok(remote.clone()))
            .on::<method::PairingCreate>(|_| {
                Ok(PairingStart {
                    id: "pair-1".into(),
                    code: "SAMPLE-PAIRING-CODE".into(),
                    uri: "tjommie://pair?code=SAMPLE".into(),
                    expires: "2099-01-01T00:00:00.000Z".into(),
                })
            })
            .on::<method::PairingCancel>(|_| Ok(protocol::wire::Empty {}))
            .on::<method::DevicesRename>(|params| {
                let mut renamed = serde_json::from_value::<Value>(params).unwrap();
                renamed["publicKey"] = json!("A".repeat(43));
                renamed["pairedAt"] = json!("2026-11-01T09:00:00.000Z");
                renamed["lastSeenAt"] = Value::Null;
                renamed["revokedAt"] = Value::Null;
                Ok(serde_json::from_value(renamed).unwrap())
            })
    }

    fn calls(calls: &[(&'static str, Value)], method: &str) -> Vec<Value> {
        calls
            .iter()
            .filter(|(name, _)| *name == method)
            .map(|(_, params)| params.clone())
            .collect()
    }

    /// pairing.test.ts: "counts down in minutes and seconds, and says Expired at zero".
    #[test]
    fn counts_down_in_minutes_and_seconds_and_says_expired_at_zero() {
        let expires = "2026-11-02T10:10:00.000Z";
        let at = |text: &str| text.parse::<jiff::Timestamp>().unwrap().as_millisecond();
        assert_eq!(
            countdown(expires, at("2026-11-02T10:00:00.000Z")),
            ("10:00".to_owned(), false)
        );
        assert_eq!(
            countdown(expires, at("2026-11-02T10:08:19.200Z")),
            ("1:41".to_owned(), false)
        );
        assert_eq!(
            countdown(expires, at("2026-11-02T10:10:00.000Z")),
            ("Expired".to_owned(), true)
        );
    }

    /// relay-row.test.tsx: "says how the relay is doing", "says whether push works through it once it's connected",
    /// "refuses anything but an https address", "turns the relay off when the address is cleared".
    #[test]
    fn the_relay_line_and_the_address_check() {
        let relay = |state, push| RelayStatus {
            url: None,
            state,
            push,
        };
        assert_eq!(
            relay_line(&relay(RelayState::Online, true)),
            "Connected · Push: available"
        );
        assert_eq!(
            relay_line(&relay(RelayState::Online, false)),
            "Connected · Push: not set up on this relay"
        );
        assert_eq!(
            relay_line(&relay(RelayState::Connecting, true)),
            "Connecting"
        );
        assert_eq!(
            relay_line(&relay(RelayState::Error, false)),
            "Can't reach the relay"
        );
        assert_eq!(relay_line(&relay(RelayState::Off, false)), "Off");
        assert_eq!(relay_address("  ").unwrap(), None);
        assert_eq!(
            relay_address(" https://relay.example.com ")
                .unwrap()
                .unwrap()
                .as_str(),
            "https://relay.example.com"
        );
        assert!(relay_address("http://relay.example.com").is_err());
        assert!(relay_address("not a url").is_err());
    }

    /// devices.test.tsx: "says what pairing means, honestly", "has the Relay row and keeps the Windows Firewall note",
    /// "has Pair a device as an explicit button, and makes no code on its own".
    #[gpui::test]
    fn says_what_pairing_means_and_makes_no_code_on_its_own(cx: &mut TestAppContext) {
        // A Windows PC's words: a Mac's own window is This Mac (its words are pinned in their own tests).
        cx.update(|cx| cx.set_global(Chrome::Windows));
        let (_, calls_made) = app(
            cx,
            Route::Settings(Section::Devices),
            state(vec![], vec![], vec![]),
            rpc(vec![], status(&[], true)),
        );
        assert!(node("settings.devices.pair").is_some());
        assert!(text("settings.devices.firewall").contains("Windows Firewall asks once"));
        assert!(node("settings.devices.relay.address").is_some());
        assert_eq!(text("settings.devices.none"), "No devices paired yet.");
        assert!(calls(&calls_made.calls(), "pairing.create").is_empty());
    }

    /// devices.test.tsx: "shows the name, when it was paired and last seen, and Rename and Revoke by name", and "says
    /// Connected now for a device on the line, and Not seen yet for one that never connected".
    #[gpui::test]
    fn shows_each_device_with_when_it_was_seen(cx: &mut TestAppContext) {
        // A Windows PC's words: a Mac's own window is This Mac (its words are pinned in their own tests).
        cx.update(|cx| cx.set_global(Chrome::Windows));
        let devices = vec![
            device("d1", "Sample Phone", None),
            device("d2", "Spare Laptop", Some("2026-11-01T10:00:00.000Z")),
        ];
        let (_, _) = app(
            cx,
            Route::Settings(Section::Devices),
            state(vec![], vec![], vec![]),
            rpc(devices, status(&["d1"], false)),
        );
        assert!(
            node("settings.devices.d1.rename").is_some()
                && node("settings.devices.d2.revoke").is_some()
        );
        assert!(text("settings.devices.d1.line").ends_with("Connected now"));
        assert!(text("settings.devices.d2.line").contains("Last seen"));
        assert_eq!(text("settings.devices.d1"), "Sample Phone");
        assert_eq!(
            text("settings.devices.not_listening"),
            "This PC isn't accepting devices right now."
        );
    }

    /// devices.test.tsx: "makes nothing until Show pairing code is pressed: no QR, no code"; closing cancels the code.
    #[gpui::test]
    fn makes_a_code_only_on_show_and_cancels_it_on_close(cx: &mut TestAppContext) {
        let (cx, calls_made) = app(
            cx,
            Route::Settings(Section::Devices),
            state(vec![], vec![], vec![]),
            rpc(vec![], status(&[], true)),
        );
        click(cx, "settings.devices.pair");
        assert!(node("settings.devices.pair.qr").is_none());
        assert!(node("settings.devices.pair.code").is_none());
        assert!(calls(&calls_made.calls(), "pairing.create").is_empty());
        click(cx, "settings.devices.pair.show");
        draw(cx);
        assert!(node("settings.devices.pair.qr").is_some());
        assert_eq!(text("settings.devices.pair.code"), "SAMPLE-PAIRING-CODE");
        assert!(text("settings.devices.pair.left").starts_with("Expires in"));
        click(cx, "settings.devices.pair.close");
        assert_eq!(
            calls(&calls_made.calls(), "pairing.cancel"),
            [json!({ "id": "pair-1" })]
        );
    }

    /// devices.test.tsx: "starts with the device's name and keeps Save off until it changes".
    #[gpui::test]
    fn rename_starts_with_the_name_and_saves_a_change(cx: &mut TestAppContext) {
        let (cx, calls_made) = app(
            cx,
            Route::Settings(Section::Devices),
            state(vec![], vec![], vec![]),
            rpc(vec![device("d1", "Sample Phone", None)], status(&[], true)),
        );
        click(cx, "settings.devices.d1.rename");
        assert_eq!(text("dialog.title"), "Rename device");
        click(cx, "device_form.save");
        assert!(
            calls(&calls_made.calls(), "devices.rename").is_empty(),
            "off until it changes"
        );
        click(cx, "device_form.name");
        cx.simulate_input(" 2");
        draw(cx);
        click(cx, "device_form.save");
        draw(cx);
        assert_eq!(
            calls(&calls_made.calls(), "devices.rename"),
            [json!({ "id": "d1", "name": "Sample Phone 2" })]
        );
        assert!(
            node("device_form.save").is_none(),
            "saved: the dialog closed"
        );
    }

    /// M5 review M8: the keyboard e2e can't pair a phone, so Rename device and Revoke are covered here, opened by keys
    /// with a device in the list. Tab stays in each dialog and reaches only what's available, Escape closes it with
    /// nothing sent, and Enter presses the focused button.
    #[gpui::test]
    fn the_device_dialogs_work_from_the_keyboard(cx: &mut TestAppContext) {
        let rpc = rpc(vec![device("d1", "Sample Phone", None)], status(&[], true))
            .on::<method::DevicesRevoke>(|_| Ok(device("d1", "Sample Phone", None)));
        let (cx, calls_made) = app(
            cx,
            Route::Settings(Section::Devices),
            state(vec![], vec![], vec![]),
            rpc,
        );
        let focused = || {
            crate::test_driver::nodes()
                .into_iter()
                .find(|node| node.focused)
                .map(|node| node.id)
        };
        let press = |cx: &mut gpui::VisualTestContext, keys: &str| {
            cx.simulate_keystrokes(keys);
            draw(cx);
        };
        let tab_to = |cx: &mut gpui::VisualTestContext, id: &str| {
            for _ in 0..60 {
                if focused().as_deref() == Some(id) {
                    return;
                }
                press(cx, "tab");
            }
            panic!("no Tab reaches {id}");
        };
        // Tabs twice around the open dialog: what the focus visits, which must all be the dialog's.
        let round = |cx: &mut gpui::VisualTestContext, inside: &[&str]| {
            let mut seen = Vec::new();
            for _ in 0..12 {
                press(cx, "tab");
                // A stop with no semantic node of its own (the e2e's sweep allows them too).
                let Some(now) = focused() else {
                    continue;
                };
                assert!(
                    inside.iter().any(|prefix| now.starts_with(prefix)),
                    "Tab left the dialog for {now:?}"
                );
                if !seen.contains(&now) {
                    seen.push(now);
                }
            }
            seen
        };

        // Rename: Save is no stop until the name changes; Escape closes with no call.
        tab_to(cx, "settings.devices.d1.rename");
        press(cx, "enter");
        assert_eq!(text("dialog.title"), "Rename device");
        let seen = round(cx, &["device_form.", "dialog."]);
        assert!(
            seen.iter().any(|id| id == "device_form.name")
                && seen.iter().any(|id| id == "device_form.cancel")
        );
        assert!(
            !seen.iter().any(|id| id == "device_form.save"),
            "Save is unavailable until the name changes"
        );
        press(cx, "escape");
        assert!(node("device_form.name").is_none(), "Escape closed it");
        assert!(calls(&calls_made.calls(), "devices.rename").is_empty());
        // Enter on Save, once the name has changed, renames.
        tab_to(cx, "settings.devices.d1.rename");
        press(cx, "enter");
        tab_to(cx, "device_form.name");
        press(cx, "end");
        cx.simulate_input(" 2");
        draw(cx);
        tab_to(cx, "device_form.save");
        press(cx, "enter");
        assert_eq!(
            calls(&calls_made.calls(), "devices.rename"),
            [json!({ "id": "d1", "name": "Sample Phone 2" })]
        );

        // Revoke: Escape closes with no call; Enter on Revoke revokes.
        tab_to(cx, "settings.devices.d1.revoke");
        press(cx, "enter");
        let seen = round(cx, &["dialog."]);
        assert!(
            seen.iter().any(|id| id == "dialog.confirm")
                && seen.iter().any(|id| id == "dialog.cancel")
        );
        press(cx, "escape");
        assert!(node("dialog.confirm").is_none(), "Escape closed it");
        assert!(calls(&calls_made.calls(), "devices.revoke").is_empty());
        tab_to(cx, "settings.devices.d1.revoke");
        press(cx, "enter");
        tab_to(cx, "dialog.confirm");
        press(cx, "enter");
        assert_eq!(
            calls(&calls_made.calls(), "devices.revoke"),
            [json!({ "id": "d1" })]
        );
    }

    /// relay-row.test.tsx: "keeps Save off until the address is changed", "saves a typed https address, trimmed", and
    /// "saves the public relay's address with Use the public relay".
    #[gpui::test]
    fn the_relay_saves_a_changed_https_address(cx: &mut TestAppContext) {
        let rpc = rpc(vec![], status(&[], true)).on::<method::SettingsSet>(|_| {
            Ok(serde_json::from_value(json!({ "chainLimit": 5, "relayUrl": null })).unwrap())
        });
        let (cx, calls_made) = app(
            cx,
            Route::Settings(Section::Devices),
            state(vec![], vec![], vec![]),
            rpc,
        );
        click(cx, "settings.devices.relay.save");
        assert!(
            calls(&calls_made.calls(), "settings.set").is_empty(),
            "off until changed"
        );
        click(cx, "settings.devices.relay.address");
        cx.simulate_input("https://relay.example.com ");
        draw(cx);
        click(cx, "settings.devices.relay.save");
        draw(cx);
        assert_eq!(
            calls(&calls_made.calls(), "settings.set"),
            [json!({ "relayUrl": "https://relay.example.com" })]
        );
        if node("settings.devices.relay.public").is_some() {
            click(cx, "settings.devices.relay.public");
            draw(cx);
            assert_eq!(calls(&calls_made.calls(), "settings.set").len(), 2);
        }
    }

    /// The list reads again when the host says its devices changed.
    #[gpui::test]
    fn reads_again_when_the_devices_change(cx: &mut TestAppContext) {
        let (cx, calls_made) = app(
            cx,
            Route::Settings(Section::Devices),
            state(vec![], vec![], vec![]),
            rpc(vec![], status(&[], true)),
        );
        assert_eq!(calls(&calls_made.calls(), "devices.list").len(), 1);
        cx.update(|_, cx| {
            crate::ui::store::fake_event(
                cx,
                &protocol::Event::DevicesChanged(protocol::wire::Empty {}),
            )
        });
        draw(cx);
        draw(cx);
        assert_eq!(calls(&calls_made.calls(), "devices.list").len(), 2);
    }

    /// M5 review Minor 25: a device's Rename and Revoke say whose they are, as the TypeScript's did.
    #[gpui::test]
    fn rename_and_revoke_say_whose_they_are(cx: &mut TestAppContext) {
        let rpc = rpc(vec![device("d1", "Sample Phone", None)], status(&[], true));
        let (_, _) = app(
            cx,
            Route::Settings(Section::Devices),
            state(vec![], vec![], vec![]),
            rpc,
        );
        assert_eq!(text("settings.devices.d1.rename"), "Rename Sample Phone");
        assert_eq!(text("settings.devices.d1.revoke"), "Revoke Sample Phone");
    }

    /// The dialog fit (every dialog's check): Rename, Revoke, and Pair a device before its code and with it, and after a
    /// failed save of each, why above the actions.
    #[gpui::test]
    fn dialog_fits_every_device_dialog(cx: &mut TestAppContext) {
        use std::sync::atomic::{AtomicUsize, Ordering};
        let refused = || client::RpcError::Daemon {
            code: protocol::ErrorCode::Internal,
            message: "The host said no.".into(),
        };
        // Rename is refused; the first pairing code is too, and the second comes. The fake has no devices.revoke.
        let tries = AtomicUsize::new(0);
        let rpc = rpc(vec![device("d1", "Sample Phone", None)], status(&[], true))
            .on::<method::DevicesRename>(move |_| Err(refused()))
            .on::<method::PairingCreate>(move |_| {
                if tries.fetch_add(1, Ordering::SeqCst) == 0 {
                    Err(refused())
                } else {
                    Ok(PairingStart {
                        id: "pair-1".into(),
                        code: "SAMPLE-PAIRING-CODE".into(),
                        uri: "tjommie://pair?code=SAMPLE".into(),
                        expires: "2099-01-01T00:00:00.000Z".into(),
                    })
                }
            });
        let (cx, _) = app(
            cx,
            Route::Settings(Section::Devices),
            state(vec![], vec![], vec![]),
            rpc,
        );
        let rename = ["device_form.cancel", "device_form.save"];
        click(cx, "settings.devices.d1.rename");
        dialog_fits(cx, &rename);
        click(cx, "device_form.name");
        cx.simulate_input(" 2");
        draw(cx);
        click(cx, "device_form.save");
        dialog_fits_with_problem(cx, "device_form.problem", &rename);
        click(cx, "device_form.cancel");
        let confirm = ["dialog.cancel", "dialog.confirm"];
        click(cx, "settings.devices.d1.revoke");
        dialog_fits(cx, &confirm);
        click(cx, "dialog.confirm");
        dialog_fits_with_problem(cx, "settings.devices.revoke_problem", &confirm);
        click(cx, "dialog.cancel");
        let close = ["settings.devices.pair.close"];
        click(cx, "settings.devices.pair");
        dialog_fits(cx, &close);
        click(cx, "settings.devices.pair.show");
        dialog_fits_with_problem(cx, "settings.devices.pair.problem", &close);
        click(cx, "settings.devices.pair.show");
        assert!(node("settings.devices.pair.qr").is_some(), "the code shows");
        dialog_fits(cx, &close);
    }

    // A Mac paired with a PC (plan 0.7.S1), and what must not move: Windows, and a window on its own computer. The
    // chrome is pinned in each, so they run the same on any OS.

    /// The PC the window is paired with, and another this device is also paired with. Invented.
    const PC: &str = "11111111-1111-4111-8111-111111111111";
    const OTHER_PC: &str = "22222222-2222-4222-8222-222222222222";
    const CUSTOM: &str = "https://a.test";
    const WARNING: &str = "Changing or turning off the relay address can disconnect this Mac if you are not on the \
                           same Wi-Fi as your PC.";
    // What Windows says, as origin/main (c29756e) has it.
    const NOTE_071: &str = "Every paired device has full control of Tjommie, including pairing and revoking devices. \
                            Phones and other PCs can connect over Wi-Fi or, through the relay, from anywhere. This PC \
                            has to be awake. This PC's own window always works.";
    const FIREWALL_071: &str =
        "On the same Wi-Fi, Windows Firewall asks once. If you say no, the relay still works.";
    const HOW_071: &str = "Open Tjommie on the phone or other PC, and scan this code or paste it there. It works once \
                           and lasts ten minutes. Pairing works on the same Wi-Fi as this PC, or over mobile data when \
                           the relay is on.";
    const NOT_LISTENING_071: &str = "This PC isn't accepting devices right now.";
    const REVOKE_NOTE_071: &str = "It is cut off at once and can't connect again unless you pair it again. Your other \
                                   devices aren't affected.";

    fn with_relay(mut state: AppState, relay: Option<&str>) -> AppState {
        state.settings =
            Some(serde_json::from_value(json!({ "chainLimit": 5, "relayUrl": relay })).unwrap());
        state
    }

    /// A window paired with `PC`, whose relay address is `relay`.
    fn paired(relay: Option<&str>) -> AppState {
        let mut state = with_relay(state(vec![], vec![], vec![]), relay);
        state.host = Some(PC.into());
        state
    }

    /// A window on its own computer, whose relay address is `relay`.
    fn own(relay: Option<&str>) -> AppState {
        with_relay(state(vec![], vec![], vec![]), relay)
    }

    fn chrome(cx: &mut TestAppContext, chrome: Chrome) {
        cx.update(|cx| cx.set_global(chrome));
    }

    /// This device's settings file: `PC` knows it as `device`, and `OTHER_PC` as `d1`. The folder lives as long as what
    /// this returns.
    fn device_file(cx: &mut TestAppContext, device: &str) -> impl Drop + use<> {
        use desktop_host::remote_hosts::{HostStore as _, RemoteHost};
        let root = desktop_host::owner_safety::test_root().unwrap();
        let file = crate::live::LocalSettings::load(root.path());
        let saved = |id: &str, device: &str| RemoteHost {
            id: id.into(),
            name: protocol::remote::RemoteName::new("Studio PC").unwrap(),
            device_id: Some(device.into()),
            host_key: protocol::remote::RemoteKey::new(format!("AQ{}", "A".repeat(41))).unwrap(),
            lan: Vec::new(),
            relay: None,
        };
        file.set_hosts(vec![saved(OTHER_PC, "d1"), saved(PC, device)]);
        cx.update(|cx| cx.set_global(crate::live::DeviceFile(std::sync::Arc::new(file))));
        root
    }

    fn two_devices() -> Vec<Device> {
        vec![
            device("d1", "Sample Phone", None),
            device("d2", "Studio Mac", None),
        ]
    }

    fn saves_settings(rpc: FakeRpc) -> FakeRpc {
        rpc.on::<method::SettingsSet>(|_| {
            Ok(serde_json::from_value(json!({ "chainLimit": 5, "relayUrl": null })).unwrap())
        })
    }

    fn closed() -> client::RpcError {
        client::RpcError::Closed(client::CloseReason {
            code: 1006,
            reason: String::new(),
            opened: true,
        })
    }

    fn connection(cx: &mut gpui::VisualTestContext, to: Connection) {
        cx.update(|_, cx| {
            crate::ui::store::update(cx, |state| {
                state.connection = to;
                true
            })
        });
        draw(cx);
        draw(cx);
    }

    fn offline() -> Connection {
        Connection::Offline {
            reason: OfflineReason::Unreachable,
        }
    }

    fn enabled(id: &str) -> bool {
        node(id)
            .unwrap_or_else(|| panic!("{id} is not on screen"))
            .enabled
    }

    fn type_address(cx: &mut gpui::VisualTestContext, typed: &str) {
        click(cx, "settings.devices.relay.address");
        cx.simulate_input(typed);
        draw(cx);
    }

    #[gpui::test]
    fn a_paired_mac_sees_the_relay_status_and_its_address_controls(cx: &mut TestAppContext) {
        chrome(cx, Chrome::Mac);
        let mut remote = status(&[], true);
        remote.relay = RelayStatus {
            url: None,
            state: RelayState::Online,
            push: true,
        };
        let (_, _) = app(
            cx,
            Route::Settings(Section::Devices),
            paired(Some(CUSTOM)),
            rpc(vec![], remote),
        );
        assert_eq!(
            text("settings.devices.relay.state"),
            "Connected · Push: available"
        );
        assert!(node("settings.devices.relay.address").is_some());
        assert!(node("settings.devices.relay.save").is_some());
        assert_eq!(
            text("settings.devices.relay.public"),
            "Reset to the public relay"
        );
        assert_eq!(text("settings.devices.relay.off"), "Turn off");
        assert!(enabled("settings.devices.relay.off"));
    }

    #[gpui::test]
    fn a_paired_mac_asks_before_saving_the_relay_and_cancel_keeps_what_was_typed(
        cx: &mut TestAppContext,
    ) {
        chrome(cx, Chrome::Mac);
        let (cx, calls_made) = app(
            cx,
            Route::Settings(Section::Devices),
            paired(None),
            saves_settings(rpc(vec![], status(&[], true))),
        );
        let sent = || calls(&calls_made.calls(), "settings.set");
        type_address(cx, "https://relay.example.test");
        click(cx, "settings.devices.relay.save");
        assert_eq!(text("dialog.title"), "Change the relay address?");
        assert_eq!(text("settings.devices.relay.confirm_note"), WARNING);
        assert_eq!(text("dialog.confirm"), "Save");
        assert!(sent().is_empty(), "nothing before it is confirmed");
        click(cx, "dialog.cancel");
        assert!(node("dialog.confirm").is_none());
        assert!(sent().is_empty(), "Cancel sends nothing");
        // Escape too.
        click(cx, "settings.devices.relay.save");
        cx.simulate_keystrokes("escape");
        draw(cx);
        assert!(node("dialog.confirm").is_none());
        assert!(sent().is_empty(), "Escape sends nothing");
        // What was typed is still there: confirming now saves it.
        click(cx, "settings.devices.relay.save");
        click(cx, "dialog.confirm");
        draw(cx);
        assert!(node("dialog.confirm").is_none(), "the dialog closed");
        assert_eq!(
            sent(),
            [json!({ "relayUrl": "https://relay.example.test" })]
        );
    }

    #[gpui::test]
    fn a_paired_mac_asks_before_reset_turn_off_and_an_emptied_address(cx: &mut TestAppContext) {
        chrome(cx, Chrome::Mac);
        let (cx, calls_made) = app(
            cx,
            Route::Settings(Section::Devices),
            paired(Some(CUSTOM)),
            saves_settings(rpc(vec![], status(&[], true))),
        );
        let sent = || calls(&calls_made.calls(), "settings.set");
        for (button, title, confirm) in [
            (
                "settings.devices.relay.public",
                "Change the relay address?",
                "Reset",
            ),
            (
                "settings.devices.relay.off",
                "Turn off the relay?",
                "Turn off",
            ),
        ] {
            click(cx, button);
            assert_eq!(text("dialog.title"), title);
            assert_eq!(text("settings.devices.relay.confirm_note"), WARNING);
            assert_eq!(text("dialog.confirm"), confirm);
            click(cx, "dialog.cancel");
            assert!(sent().is_empty(), "{button}: nothing without a yes");
        }
        click(cx, "settings.devices.relay.public");
        click(cx, "dialog.confirm");
        draw(cx);
        click(cx, "settings.devices.relay.off");
        click(cx, "dialog.confirm");
        draw(cx);
        // Saving an emptied address turns it off, and asks as that.
        click(cx, "settings.devices.relay.address");
        cx.simulate_keystrokes("end");
        for _ in 0..CUSTOM.len() {
            cx.simulate_keystrokes("backspace");
        }
        draw(cx);
        click(cx, "settings.devices.relay.save");
        assert_eq!(text("dialog.title"), "Turn off the relay?");
        assert_eq!(sent().len(), 2, "not yet");
        click(cx, "dialog.confirm");
        draw(cx);
        assert_eq!(
            sent(),
            [
                json!({ "relayUrl": protocol::relay::DEFAULT_RELAY_URL }),
                json!({ "relayUrl": null }),
                json!({ "relayUrl": null }),
            ]
        );
    }

    #[gpui::test]
    fn a_paired_mac_refuses_a_bad_relay_address_in_place(cx: &mut TestAppContext) {
        chrome(cx, Chrome::Mac);
        let (cx, calls_made) = app(
            cx,
            Route::Settings(Section::Devices),
            paired(None),
            saves_settings(rpc(vec![], status(&[], true))),
        );
        type_address(cx, "http://relay.example.test");
        click(cx, "settings.devices.relay.save");
        assert_eq!(
            text("settings.devices.relay.problem"),
            "Use an https:// address."
        );
        assert!(node("dialog.confirm").is_none(), "nothing to confirm");
        assert!(calls(&calls_made.calls(), "settings.set").is_empty());
    }

    /// The relay going may well take the Mac's own link with it before the PC answers.
    #[gpui::test]
    fn a_paired_mac_says_when_the_link_closed_before_the_relay_was_answered(
        cx: &mut TestAppContext,
    ) {
        chrome(cx, Chrome::Mac);
        let rpc = rpc(vec![], status(&[], true)).on::<method::SettingsSet>(|_| Err(closed()));
        let (cx, _) = app(
            cx,
            Route::Settings(Section::Devices),
            paired(Some(CUSTOM)),
            rpc,
        );
        click(cx, "settings.devices.relay.off");
        click(cx, "dialog.confirm");
        draw(cx);
        assert_eq!(
            text("settings.devices.relay.problem"),
            "The connection closed before your PC answered. The address may or may not have changed."
        );
    }

    const UNANSWERED: &str =
        "The connection closed before your PC answered. The address may or may not have changed.";

    /// A relay change whose link closes: `devices.list` answers only while the flag is up, and the first `settings.set`
    /// takes it down. A second one is refused.
    fn cut_on_relay_change() -> (FakeRpc, Arc<AtomicBool>) {
        let up = Arc::new(AtomicBool::new(true));
        let (listed, set) = (up.clone(), up.clone());
        let rpc = rpc(vec![], status(&[], true))
            .on::<method::DevicesList>(move |_| {
                if listed.load(Ordering::SeqCst) {
                    Ok(vec![])
                } else {
                    Err(closed())
                }
            })
            .on::<method::SettingsSet>(move |_| {
                if set.swap(false, Ordering::SeqCst) {
                    Err(closed())
                } else {
                    Err(client::RpcError::Daemon {
                        code: protocol::ErrorCode::Internal,
                        message: "The host said no.".into(),
                    })
                }
            });
        (rpc, up)
    }

    #[gpui::test]
    fn a_paired_macs_unanswered_relay_line_goes_once_the_pc_is_read_again(cx: &mut TestAppContext) {
        chrome(cx, Chrome::Mac);
        let (rpc, up) = cut_on_relay_change();
        let (cx, _) = app(
            cx,
            Route::Settings(Section::Devices),
            paired(Some(CUSTOM)),
            rpc,
        );
        click(cx, "settings.devices.relay.off");
        click(cx, "dialog.confirm");
        draw(cx);
        a_while(cx);
        assert_eq!(text("settings.devices.relay.problem"), UNANSWERED);
        connection(cx, Connection::Reconnecting);
        a_while(cx);
        assert_eq!(text("settings.devices.relay.problem"), UNANSWERED);
        up.store(true, Ordering::SeqCst);
        connection(cx, Connection::Ready);
        a_while(cx);
        assert!(node("settings.devices.relay.problem").is_none());
    }

    #[gpui::test]
    fn a_paired_macs_later_refusal_outlives_the_earlier_wait(cx: &mut TestAppContext) {
        chrome(cx, Chrome::Mac);
        let (rpc, up) = cut_on_relay_change();
        let (cx, _) = app(
            cx,
            Route::Settings(Section::Devices),
            paired(Some(CUSTOM)),
            rpc,
        );
        for _ in 0..2 {
            click(cx, "settings.devices.relay.off");
            click(cx, "dialog.confirm");
            draw(cx);
        }
        assert_eq!(text("settings.devices.relay.problem"), "The host said no.");
        up.store(true, Ordering::SeqCst);
        a_while(cx);
        assert_eq!(text("settings.devices.relay.problem"), "The host said no.");
    }

    /// The controls that need a link.
    const LINKED: [&str; 4] = [
        "settings.devices.pair",
        "settings.devices.d1.rename",
        "settings.devices.d1.revoke",
        "settings.devices.relay.off",
    ];

    /// The link changes under a state that reads as before, and the window draws, with nothing else run.
    fn link_before_any_answer(cx: &mut gpui::VisualTestContext, link: Option<u64>) {
        cx.update(|window, cx| {
            crate::ui::store::set_link(cx, link);
            window.draw(cx).clear(cx);
        });
    }

    /// The connection changes and the window draws, with nothing else run: what was asked for hasn't answered yet.
    fn connection_before_any_answer(cx: &mut gpui::VisualTestContext, to: &[Connection]) {
        cx.update(|window, cx| {
            for to in to {
                crate::ui::store::update(cx, |state| {
                    state.connection = to.clone();
                    true
                });
                window.draw(cx).clear(cx);
            }
        });
    }

    #[gpui::test]
    fn a_paired_macs_controls_stay_off_until_the_new_connection_is_read(cx: &mut TestAppContext) {
        chrome(cx, Chrome::Mac);
        let (cx, calls_made) = app(
            cx,
            Route::Settings(Section::Devices),
            paired(Some(CUSTOM)),
            rpc(two_devices(), status(&[], true)),
        );
        let controls = [
            "settings.devices.pair",
            "settings.devices.d1.rename",
            "settings.devices.d1.revoke",
            "settings.devices.relay.off",
        ];
        connection(cx, offline());
        connection_before_any_answer(cx, &[Connection::Ready]);
        for id in controls {
            assert!(!enabled(id), "{id} waits for the read");
        }
        draw(cx);
        assert!(controls.iter().all(|id| enabled(id)));
        // A read still on its way when the link drops is not the next link's.
        connection(cx, offline());
        connection_before_any_answer(cx, &[Connection::Ready, offline()]);
        draw(cx);
        connection_before_any_answer(cx, &[Connection::Ready]);
        for id in controls {
            assert!(!enabled(id), "{id} waits for this link's read");
        }
        draw(cx);
        assert!(controls.iter().all(|id| enabled(id)));
        assert_eq!(calls(&calls_made.calls(), "devices.list").len(), 4);
    }

    /// What the last link's read failed with isn't news about the next one.
    #[gpui::test]
    fn a_paired_macs_failed_read_is_forgotten_with_its_link(cx: &mut TestAppContext) {
        chrome(cx, Chrome::Mac);
        let rpc = rpc(vec![], status(&[], true)).on::<method::DevicesList>(|_| {
            Err(client::RpcError::Daemon {
                code: protocol::ErrorCode::Internal,
                message: "The host said no.".into(),
            })
        });
        let (cx, _) = app(
            cx,
            Route::Settings(Section::Devices),
            paired(Some(CUSTOM)),
            rpc,
        );
        assert_eq!(text("settings.devices.problem"), "The host said no.");
        connection(cx, offline());
        connection_before_any_answer(cx, &[Connection::Ready]);
        assert!(node("settings.devices.problem").is_none());
        assert!(node("settings.devices.retry").is_none());
    }

    /// A window nobody drew while one link was lost and the next made never saw "not ready": only the number says so.
    #[gpui::test]
    fn a_paired_macs_new_link_is_read_though_the_old_one_never_looked_gone(
        cx: &mut TestAppContext,
    ) {
        chrome(cx, Chrome::Mac);
        let (cx, calls_made) = app(
            cx,
            Route::Settings(Section::Devices),
            paired(Some(CUSTOM)),
            rpc(two_devices(), status(&[], true)),
        );
        link_before_any_answer(cx, Some(1));
        for id in LINKED {
            assert!(!enabled(id), "{id} waits for this link's read");
        }
        draw(cx);
        assert!(LINKED.iter().all(|id| enabled(id)));
        assert_eq!(calls(&calls_made.calls(), "devices.list").len(), 2);
    }

    /// The state can still read ready for a link that has gone: nothing is asked of it, and nothing here is live.
    #[gpui::test]
    fn a_paired_mac_with_no_link_asks_nothing_though_the_state_reads_ready(
        cx: &mut TestAppContext,
    ) {
        chrome(cx, Chrome::Mac);
        let (cx, calls_made) = app(
            cx,
            Route::Settings(Section::Devices),
            paired(Some(CUSTOM)),
            rpc(two_devices(), status(&[], true)),
        );
        link_before_any_answer(cx, None);
        draw(cx);
        for id in LINKED {
            assert!(!enabled(id), "{id} has no link");
        }
        assert_eq!(calls(&calls_made.calls(), "devices.list").len(), 1);
        connection(cx, offline());
        assert!(!enabled("settings.devices.relay.off"));
        cx.update(|_, cx| crate::ui::store::set_link(cx, Some(1)));
        connection(cx, Connection::Ready);
        assert!(LINKED.iter().all(|id| enabled(id)));
        assert_eq!(calls(&calls_made.calls(), "devices.list").len(), 2);
    }

    /// c29756e reads when the devices change, not when the link does.
    #[gpui::test]
    fn a_paired_windows_window_reads_nothing_for_a_new_link(cx: &mut TestAppContext) {
        chrome(cx, Chrome::Windows);
        let (cx, calls_made) = app(
            cx,
            Route::Settings(Section::Devices),
            paired(None),
            rpc(two_devices(), status(&[], true)),
        );
        link_before_any_answer(cx, Some(1));
        draw(cx);
        connection(cx, offline());
        connection(cx, Connection::Ready);
        assert_eq!(calls(&calls_made.calls(), "devices.list").len(), 1);
    }

    /// The titles of the dialogs on screen, the front one last.
    fn titles() -> Vec<String> {
        crate::test_driver::nodes()
            .into_iter()
            .filter(|node| node.id == "dialog.title")
            .map(|node| node.text)
            .collect()
    }

    /// Another dialog over the revoke's, as "Pair with another PC…" opens from the menu.
    fn cover(window: &mut gpui::Window, cx: &mut gpui::App) {
        open_confirm(
            window,
            cx,
            "Another question?",
            "Body",
            "Yes",
            false,
            |_, _| {},
        );
    }

    /// A paired Mac revokes itself, the link closes, and another dialog opens over the waiting one.
    fn covered_wait(cx: &mut TestAppContext) -> (&mut gpui::VisualTestContext, Arc<AtomicBool>) {
        chrome(cx, Chrome::Mac);
        let (rpc, up) = cut_on_revoke();
        let (cx, _) = app(cx, Route::Settings(Section::Devices), paired(None), rpc);
        click(cx, "settings.devices.d2.revoke");
        click(cx, "dialog.confirm");
        draw(cx);
        still_waiting();
        cx.update(cover);
        draw(cx);
        (cx, up)
    }

    #[gpui::test]
    fn a_paired_macs_covered_wait_still_hears_that_it_is_paired(cx: &mut TestAppContext) {
        let _file = device_file(cx, "d2");
        let (cx, up) = covered_wait(cx);
        up.store(true, Ordering::SeqCst);
        a_while(cx);
        assert_eq!(titles(), ["Revoke this Mac?", "Another question?"]);
        click(cx, "dialog.cancel");
        draw(cx);
        assert_eq!(titles(), ["Revoke this Mac?"]);
        assert!(node("settings.devices.revoke_waiting").is_none());
        assert_eq!(text("settings.devices.revoke_problem"), STILL_PAIRED);
        assert!(enabled("dialog.confirm"));
    }

    /// The revoke's dialog once it has ended under another: it says how, and offers only to close.
    fn ended(cx: &mut gpui::VisualTestContext, revoke: &str, how: &str) {
        assert_eq!(titles(), [revoke, "Another question?"], "both left open");
        click(cx, "dialog.cancel");
        draw(cx);
        assert_eq!(titles(), [revoke]);
        assert_eq!(text("settings.devices.revoke_done"), how);
        assert!(node("settings.devices.revoke_waiting").is_none());
        assert!(node("dialog.confirm").is_none());
        assert_eq!(text("dialog.cancel"), "Close");
        dialog_fits_with_problem(cx, "settings.devices.revoke_done", &["dialog.cancel"]);
        click(cx, "dialog.cancel");
        draw(cx);
        assert!(node("dialog.title").is_none());
    }

    #[gpui::test]
    fn a_paired_macs_covered_wait_says_the_pc_removed_it(cx: &mut TestAppContext) {
        let _file = device_file(cx, "d2");
        let (cx, _) = covered_wait(cx);
        connection(cx, Connection::Removed);
        a_while(cx);
        ended(cx, "Revoke this Mac?", "Your PC removed this Mac.");
    }

    /// Another device's revoke answered once a dialog has opened over its own.
    #[gpui::test]
    fn a_paired_macs_covered_revoke_says_it_was_done(cx: &mut TestAppContext) {
        chrome(cx, Chrome::Mac);
        let _file = device_file(cx, "d2");
        let rpc = rpc(two_devices(), status(&[], true))
            .on::<method::DevicesRevoke>(|_| Ok(device("d1", "Sample Phone", None)));
        let (cx, _) = app(cx, Route::Settings(Section::Devices), paired(None), rpc);
        click(cx, "settings.devices.d1.revoke");
        let at = cx
            .debug_bounds("dialog.confirm")
            .expect("the revoke's button")
            .center();
        // Pressed and covered before anything else runs, so the answer arrives under the other dialog.
        cx.update(|window, cx| {
            let down = gpui::MouseDownEvent {
                position: at,
                button: gpui::MouseButton::Left,
                click_count: 1,
                ..Default::default()
            };
            window.dispatch_event(gpui::PlatformInput::MouseDown(down), cx);
            window.draw(cx).clear(cx);
            let up = gpui::MouseUpEvent {
                position: at,
                button: gpui::MouseButton::Left,
                click_count: 1,
                ..Default::default()
            };
            window.dispatch_event(gpui::PlatformInput::MouseUp(up), cx);
            cover(window, cx);
        });
        draw(cx);
        draw(cx);
        ended(cx, "Revoke Sample Phone?", "Your PC revoked it.");
    }

    /// A PC that answers with an error has answered: only a new link carries it.
    #[gpui::test]
    fn a_paired_macs_wait_takes_the_pcs_error_for_an_answer(cx: &mut TestAppContext) {
        chrome(cx, Chrome::Mac);
        let _file = device_file(cx, "d2");
        let cut = Arc::new(AtomicBool::new(false));
        let (listed, revoked) = (cut.clone(), cut.clone());
        let rpc = rpc(two_devices(), status(&[], true))
            .on::<method::DevicesList>(move |_| {
                if listed.load(Ordering::SeqCst) {
                    Err(client::RpcError::Daemon {
                        code: protocol::ErrorCode::Internal,
                        message: "The host said no.".into(),
                    })
                } else {
                    Ok(two_devices())
                }
            })
            .on::<method::DevicesRevoke>(move |_| {
                revoked.store(true, Ordering::SeqCst);
                Err(closed())
            });
        let (cx, _) = app(cx, Route::Settings(Section::Devices), paired(None), rpc);
        click(cx, "settings.devices.d2.revoke");
        click(cx, "dialog.confirm");
        draw(cx);
        still_waiting();
        a_while(cx);
        assert!(node("settings.devices.revoke_waiting").is_none());
        assert_eq!(text("settings.devices.revoke_problem"), STILL_PAIRED);
    }

    /// The PC goes while a question is on screen: the yes sends nothing, and says why.
    fn the_pc_goes(cx: &mut gpui::VisualTestContext) {
        connection(cx, offline());
        cx.update(|_, cx| crate::ui::store::unwire(cx));
    }

    #[gpui::test]
    fn a_paired_macs_relay_yes_after_the_pc_went_sends_nothing_and_says_so(
        cx: &mut TestAppContext,
    ) {
        chrome(cx, Chrome::Mac);
        let (cx, calls_made) = app(
            cx,
            Route::Settings(Section::Devices),
            paired(Some(CUSTOM)),
            saves_settings(rpc(vec![], status(&[], true))),
        );
        click(cx, "settings.devices.relay.off");
        the_pc_goes(cx);
        click(cx, "dialog.confirm");
        draw(cx);
        assert_eq!(
            text("settings.devices.relay.problem"),
            "Tjommie isn't connected right now."
        );
        assert!(calls(&calls_made.calls(), "settings.set").is_empty());
    }

    #[gpui::test]
    fn a_paired_macs_self_revoke_yes_after_the_pc_went_sends_nothing_and_says_so(
        cx: &mut TestAppContext,
    ) {
        chrome(cx, Chrome::Mac);
        let _file = device_file(cx, "d2");
        let (rpc, _) = cut_on_revoke();
        let (cx, calls_made) = app(cx, Route::Settings(Section::Devices), paired(None), rpc);
        click(cx, "settings.devices.d2.revoke");
        the_pc_goes(cx);
        click(cx, "dialog.confirm");
        draw(cx);
        assert_eq!(
            text("settings.devices.revoke_problem"),
            "Tjommie isn't connected right now."
        );
        assert!(node("settings.devices.revoke_waiting").is_none());
        assert!(calls(&calls_made.calls(), "devices.revoke").is_empty());
    }

    #[gpui::test]
    fn a_paired_mac_speaks_of_your_pc_not_this_one(cx: &mut TestAppContext) {
        chrome(cx, Chrome::Mac);
        let (cx, _) = app(
            cx,
            Route::Settings(Section::Devices),
            paired(None),
            rpc(vec![], status(&[], false)),
        );
        assert_eq!(
            text("settings.devices.note"),
            "Every paired device has full control of Tjommie, including pairing and revoking devices. Phones and other \
             computers can connect over Wi-Fi or, through the relay, from anywhere. Your PC has to be awake. \
             Tjommie's own window on your PC always works."
        );
        assert_eq!(
            text("settings.devices.firewall"),
            "On the same Wi-Fi, the host PC's Windows Firewall asks once, on that PC's screen. If you say no there, \
             the relay still works."
        );
        assert_eq!(
            text("settings.devices.not_listening"),
            "Your PC isn't accepting devices right now."
        );
        click(cx, "settings.devices.pair");
        assert_eq!(
            text("settings.devices.pair.how"),
            "Open Tjommie on the phone or other computer, and scan this code or paste it there. It works once and \
             lasts ten minutes. Pairing works on the same Wi-Fi as your PC, or over mobile data when the relay is on."
        );
    }

    #[gpui::test]
    fn a_paired_mac_marks_its_own_row_and_no_other(cx: &mut TestAppContext) {
        chrome(cx, Chrome::Mac);
        let _file = device_file(cx, "d2");
        let (_, _) = app(
            cx,
            Route::Settings(Section::Devices),
            paired(None),
            rpc(two_devices(), status(&[], true)),
        );
        assert_eq!(text("settings.devices.d2.this"), "This device");
        assert!(
            node("settings.devices.d1.this").is_none(),
            "d1 is this device's name on another PC only"
        );
        assert_eq!(text("settings.devices.d2"), "Studio Mac");
    }

    #[gpui::test]
    fn a_paired_mac_asks_distinctly_before_revoking_itself(cx: &mut TestAppContext) {
        chrome(cx, Chrome::Mac);
        let _file = device_file(cx, "d2");
        let rpc =
            rpc(two_devices(), status(&[], true)).on::<method::DevicesRevoke>(|_| Err(closed()));
        let (cx, calls_made) = app(cx, Route::Settings(Section::Devices), paired(None), rpc);
        let sent = || calls(&calls_made.calls(), "devices.revoke");
        click(cx, "settings.devices.d2.revoke");
        assert_eq!(text("dialog.title"), "Revoke this Mac?");
        assert_eq!(
            text("settings.devices.revoke_note"),
            "This Mac is disconnected from your PC at once. When Tjommie here next reaches your PC, it says the PC \
             removed this device. To use it again, you must pair this Mac again with a new pairing code for your PC."
        );
        assert_eq!(text("dialog.confirm"), "Revoke this Mac");
        assert!(sent().is_empty());
        click(cx, "dialog.cancel");
        assert!(sent().is_empty(), "Cancel sends nothing");
        // Another device's revoke is the usual question, and a link that closes says so there.
        click(cx, "settings.devices.d1.revoke");
        assert_eq!(text("dialog.title"), "Revoke Sample Phone?");
        assert_eq!(text("settings.devices.revoke_note"), REVOKE_NOTE_071);
        click(cx, "dialog.confirm");
        draw(cx);
        assert!(node("settings.devices.revoke_problem").is_some());
        assert!(node("settings.devices.revoke_waiting").is_none());
        assert_eq!(sent(), [json!({ "id": "d1" })]);
    }

    const WAITING: &str = "The connection closed before your PC answered. Waiting to hear from it whether this Mac was \
                           revoked.";
    const STILL_PAIRED: &str = "This Mac is still paired with your PC. Try again.";

    /// A paired Mac whose link closes on `devices.revoke` of itself. The flag is whether the PC can be reached: the
    /// revoke takes it down, and `devices.list` answers only while it is up.
    fn cut_on_revoke() -> (FakeRpc, Arc<AtomicBool>) {
        let up = Arc::new(AtomicBool::new(true));
        let (listed, revoked) = (up.clone(), up.clone());
        let rpc = rpc(two_devices(), status(&[], true))
            .on::<method::DevicesList>(move |_| {
                if listed.load(Ordering::SeqCst) {
                    Ok(two_devices())
                } else {
                    Err(closed())
                }
            })
            .on::<method::DevicesRevoke>(move |_| {
                revoked.store(false, Ordering::SeqCst);
                Err(closed())
            });
        (rpc, up)
    }

    /// Lets the clock run past the next look at the connection.
    fn a_while(cx: &mut gpui::VisualTestContext) {
        cx.executor().advance_clock(Duration::from_millis(600));
        draw(cx);
        draw(cx);
    }

    /// The revoke's dialog while nothing is known yet: it claims neither.
    fn still_waiting() {
        assert_eq!(text("settings.devices.revoke_waiting"), WAITING);
        assert!(node("settings.devices.revoke_problem").is_none());
        assert!(!enabled("dialog.confirm"));
        assert_eq!(text("dialog.cancel"), "Close");
    }

    #[gpui::test]
    fn a_paired_macs_cut_off_revoke_closes_once_the_pc_has_removed_it(cx: &mut TestAppContext) {
        chrome(cx, Chrome::Mac);
        let _file = device_file(cx, "d2");
        let (rpc, _) = cut_on_revoke();
        let (cx, _) = app(cx, Route::Settings(Section::Devices), paired(None), rpc);
        click(cx, "settings.devices.d2.revoke");
        click(cx, "dialog.confirm");
        draw(cx);
        still_waiting();
        dialog_fits_with_problem(
            cx,
            "settings.devices.revoke_waiting",
            &["dialog.cancel", "dialog.confirm"],
        );
        connection(cx, Connection::Reconnecting);
        a_while(cx);
        still_waiting();
        connection(cx, Connection::Removed);
        a_while(cx);
        assert!(node("dialog.confirm").is_none(), "the app says it now");
    }

    #[gpui::test]
    fn a_paired_macs_revoke_the_pc_never_got_says_it_is_still_paired(cx: &mut TestAppContext) {
        chrome(cx, Chrome::Mac);
        let _file = device_file(cx, "d2");
        let (rpc, up) = cut_on_revoke();
        let (cx, calls_made) = app(cx, Route::Settings(Section::Devices), paired(None), rpc);
        click(cx, "settings.devices.d2.revoke");
        click(cx, "dialog.confirm");
        draw(cx);
        // The state may still read ready for the link that just closed: that is not "connected again".
        a_while(cx);
        still_waiting();
        connection(cx, Connection::Reconnecting);
        a_while(cx);
        still_waiting();
        connection(cx, offline());
        a_while(cx);
        still_waiting();
        up.store(true, Ordering::SeqCst);
        connection(cx, Connection::Ready);
        a_while(cx);
        assert_eq!(text("settings.devices.revoke_problem"), STILL_PAIRED);
        assert!(node("settings.devices.revoke_waiting").is_none());
        assert_eq!(text("dialog.confirm"), "Revoke this Mac");
        assert_eq!(text("dialog.cancel"), "Cancel");
        dialog_fits_with_problem(
            cx,
            "settings.devices.revoke_problem",
            &["dialog.cancel", "dialog.confirm"],
        );
        click(cx, "dialog.confirm");
        draw(cx);
        assert_eq!(
            calls(&calls_made.calls(), "devices.revoke").len(),
            2,
            "tried again"
        );
        still_waiting();
    }

    /// What another PC's connection does says nothing about this one's revoke.
    #[gpui::test]
    fn a_paired_macs_wait_takes_no_word_from_another_pc(cx: &mut TestAppContext) {
        chrome(cx, Chrome::Mac);
        let _file = device_file(cx, "d2");
        let (rpc, up) = cut_on_revoke();
        let (cx, _) = app(cx, Route::Settings(Section::Devices), paired(None), rpc);
        click(cx, "settings.devices.d2.revoke");
        click(cx, "dialog.confirm");
        draw(cx);
        let on = |cx: &mut gpui::VisualTestContext, pc: &str| {
            cx.update(|_, cx| {
                crate::ui::store::update(cx, |state| {
                    state.host = Some(pc.into());
                    true
                })
            });
            draw(cx);
        };
        up.store(true, Ordering::SeqCst);
        on(cx, OTHER_PC);
        a_while(cx);
        still_waiting();
        connection(cx, Connection::Removed);
        a_while(cx);
        still_waiting();
        on(cx, PC);
        a_while(cx);
        assert!(node("dialog.confirm").is_none(), "its own PC removed it");
    }

    /// The window may have moved to another PC before the old link's end came back: that PC settles nothing.
    #[gpui::test]
    fn a_paired_macs_revoke_is_settled_only_by_the_pc_it_was_sent_to(cx: &mut TestAppContext) {
        chrome(cx, Chrome::Mac);
        let _file = device_file(cx, "d2");
        let (rpc, up) = cut_on_revoke();
        let (cx, _) = app(cx, Route::Settings(Section::Devices), paired(None), rpc);
        let form = cx.update(|window, cx| {
            let form = cx.new(|_| super::Revoke {
                busy: false,
                problem: None,
                unanswered: false,
                ended: None,
            });
            let devices = cx.new(super::Devices::new);
            super::revoke(
                &form,
                &devices,
                "d2".into(),
                true,
                window.window_handle(),
                cx,
            );
            crate::ui::store::update(cx, |state| {
                state.host = Some(OTHER_PC.into());
                true
            });
            form
        });
        draw(cx);
        up.store(true, Ordering::SeqCst);
        a_while(cx);
        cx.update(|_, cx| {
            let form = form.read(cx);
            assert!(form.unanswered, "another PC's word was taken");
            assert!(form.problem.is_none());
        });
    }

    /// Closing the waiting dialog ends the wait: nothing asks the PC any more, and what the connection does next leaves
    /// another dialog alone.
    #[gpui::test]
    fn a_paired_macs_closed_wait_leaves_the_next_dialog_alone(cx: &mut TestAppContext) {
        chrome(cx, Chrome::Mac);
        let _file = device_file(cx, "d2");
        let (rpc, _) = cut_on_revoke();
        let (cx, calls_made) = app(cx, Route::Settings(Section::Devices), paired(None), rpc);
        click(cx, "settings.devices.d2.revoke");
        click(cx, "dialog.confirm");
        draw(cx);
        click(cx, "dialog.cancel");
        click(cx, "settings.devices.d1.rename");
        let asked = calls(&calls_made.calls(), "devices.list").len();
        a_while(cx);
        a_while(cx);
        assert_eq!(calls(&calls_made.calls(), "devices.list").len(), asked);
        connection(cx, Connection::Removed);
        a_while(cx);
        assert_eq!(text("dialog.title"), "Rename device");
    }

    /// A revoke whose answer arrives once another dialog is in front.
    fn late_answer(cx: &mut TestAppContext, on: Chrome) -> &mut gpui::VisualTestContext {
        chrome(cx, on);
        let rpc = rpc(two_devices(), status(&[], true))
            .on::<method::DevicesRevoke>(|_| Ok(device("d1", "Sample Phone", None)));
        let (cx, _) = app(cx, Route::Settings(Section::Devices), paired(None), rpc);
        cx.update(|window, cx| {
            let form = cx.new(|_| super::Revoke {
                busy: false,
                problem: None,
                unanswered: false,
                ended: None,
            });
            let devices = cx.new(super::Devices::new);
            super::revoke(
                &form,
                &devices,
                "d1".into(),
                false,
                window.window_handle(),
                cx,
            );
            open_confirm(
                window,
                cx,
                "Another question?",
                "Body",
                "Yes",
                false,
                |_, _| {},
            );
        });
        draw(cx);
        draw(cx);
        cx
    }

    #[gpui::test]
    fn a_paired_macs_late_revoke_answer_leaves_a_newer_dialog_alone(cx: &mut TestAppContext) {
        late_answer(cx, Chrome::Mac);
        assert_eq!(text("dialog.title"), "Another question?");
    }

    /// c29756e closes whichever dialog is in front.
    #[gpui::test]
    fn a_windows_late_revoke_answer_is_unchanged(cx: &mut TestAppContext) {
        late_answer(cx, Chrome::Windows);
        assert!(node("dialog.title").is_none());
    }

    #[gpui::test]
    fn a_paired_macs_new_dialogs_fit_and_a_refused_self_revoke_says_why(cx: &mut TestAppContext) {
        chrome(cx, Chrome::Mac);
        let _file = device_file(cx, "d2");
        let rpc = rpc(two_devices(), status(&[], true)).on::<method::DevicesRevoke>(|_| {
            Err(client::RpcError::Daemon {
                code: protocol::ErrorCode::Internal,
                message: "The host said no.".into(),
            })
        });
        let (cx, _) = app(
            cx,
            Route::Settings(Section::Devices),
            paired(Some(CUSTOM)),
            rpc,
        );
        let confirm = ["dialog.cancel", "dialog.confirm"];
        click(cx, "settings.devices.relay.off");
        dialog_fits(cx, &confirm);
        click(cx, "dialog.cancel");
        click(cx, "settings.devices.d2.revoke");
        dialog_fits(cx, &confirm);
        click(cx, "dialog.confirm");
        dialog_fits_with_problem(cx, "settings.devices.revoke_problem", &confirm);
    }

    #[gpui::test]
    fn a_paired_macs_controls_are_off_while_the_pc_is_away(cx: &mut TestAppContext) {
        chrome(cx, Chrome::Mac);
        let mut remote = status(&["d1"], false);
        remote.relay.state = RelayState::Online;
        let (cx, calls_made) = app(
            cx,
            Route::Settings(Section::Devices),
            paired(Some(CUSTOM)),
            saves_settings(rpc(two_devices(), remote)),
        );
        let controls = [
            "settings.devices.pair",
            "settings.devices.d1.rename",
            "settings.devices.d1.revoke",
            "settings.devices.relay.public",
            "settings.devices.relay.off",
        ];
        assert!(controls.iter().all(|id| enabled(id)));
        assert!(node("settings.devices.offline").is_none());
        // A typed change would have turned Save on.
        type_address(cx, "x");
        assert!(enabled("settings.devices.relay.save"));
        connection(cx, offline());
        assert_eq!(
            text("settings.devices.offline"),
            "Tjommie isn't connected to your PC, so nothing here can be changed. What you see may be out of date."
        );
        for id in controls.iter().chain(&["settings.devices.relay.save"]) {
            assert!(!enabled(id), "{id} is off");
        }
        for id in [
            "settings.devices.pair",
            "settings.devices.d1.revoke",
            "settings.devices.relay.off",
            "settings.devices.relay.save",
        ] {
            click(cx, id);
            assert!(node("dialog.title").is_none(), "{id} opens nothing");
        }
        assert!(calls(&calls_made.calls(), "settings.set").is_empty());
        // What was read earlier is no longer news.
        assert!(node("settings.devices.relay.state").is_none());
        assert!(node("settings.devices.not_listening").is_none());
        assert!(!text("settings.devices.d1.line").contains("Connected now"));
        // Back again: read afresh, since nothing told of changes meanwhile.
        assert_eq!(calls(&calls_made.calls(), "devices.list").len(), 1);
        connection(cx, Connection::Ready);
        assert_eq!(calls(&calls_made.calls(), "devices.list").len(), 2);
        assert!(node("settings.devices.offline").is_none());
        assert!(controls.iter().all(|id| enabled(id)));
        assert!(text("settings.devices.d1.line").ends_with("Connected now"));
    }

    #[gpui::test]
    fn a_paired_mac_with_nothing_read_while_offline_does_not_say_it_is_loading(
        cx: &mut TestAppContext,
    ) {
        chrome(cx, Chrome::Mac);
        let mut away = paired(None);
        away.connection = offline();
        away.settings = None;
        let (_, calls_made) = app(
            cx,
            Route::Settings(Section::Devices),
            away,
            rpc(vec![], status(&[], true)),
        );
        assert!(node("settings.devices.offline").is_some());
        assert!(node("settings.devices.loading").is_none());
        assert!(!enabled("settings.devices.pair"));
        assert!(!enabled("settings.devices.relay.public"));
        assert!(calls(&calls_made.calls(), "devices.list").is_empty());
    }

    #[gpui::test]
    fn a_paired_mac_leaves_the_relay_alone_until_its_address_is_read(cx: &mut TestAppContext) {
        chrome(cx, Chrome::Mac);
        let mut unread = paired(None);
        unread.settings = None;
        let (cx, _) = app(
            cx,
            Route::Settings(Section::Devices),
            unread,
            rpc(vec![], status(&[], true)),
        );
        type_address(cx, "https://relay.example.test");
        assert!(!enabled("settings.devices.relay.save"));
        assert!(!enabled("settings.devices.relay.public"));
        assert!(enabled("settings.devices.pair"), "the list was read");
    }

    #[gpui::test]
    fn a_paired_mac_whose_read_failed_says_so_and_offers_to_try_again(cx: &mut TestAppContext) {
        use std::sync::atomic::{AtomicUsize, Ordering};
        chrome(cx, Chrome::Mac);
        let tries = AtomicUsize::new(0);
        let rpc = rpc(vec![], status(&[], true)).on::<method::DevicesList>(move |_| {
            if tries.fetch_add(1, Ordering::SeqCst) == 0 {
                Err(client::RpcError::Daemon {
                    code: protocol::ErrorCode::Internal,
                    message: "The host said no.".into(),
                })
            } else {
                Ok(vec![])
            }
        });
        let (cx, _) = app(
            cx,
            Route::Settings(Section::Devices),
            paired(Some(CUSTOM)),
            rpc,
        );
        assert_eq!(text("settings.devices.problem"), "The host said no.");
        assert!(!enabled("settings.devices.pair"));
        assert!(node("settings.devices.relay.state").is_none());
        click(cx, "settings.devices.retry");
        draw(cx);
        draw(cx);
        assert!(node("settings.devices.problem").is_none());
        assert!(node("settings.devices.retry").is_none());
        assert!(enabled("settings.devices.pair"));
        assert!(node("settings.devices.relay.state").is_some());
    }

    /// A Windows window paired with another PC is as origin/main (c29756e) has it: no relay, no firewall note, no row
    /// marked as itself, its own revoke asked as any other's, and nothing turned off while the PC is away.
    #[gpui::test]
    fn a_paired_windows_window_is_unchanged(cx: &mut TestAppContext) {
        chrome(cx, Chrome::Windows);
        let _file = device_file(cx, "d2");
        let rpc = rpc(two_devices(), status(&["d1"], false))
            .on::<method::DevicesRevoke>(|_| Err(closed()));
        let (cx, calls_made) = app(
            cx,
            Route::Settings(Section::Devices),
            paired(Some(CUSTOM)),
            rpc,
        );
        assert_eq!(text("settings.devices.note"), NOTE_071);
        for absent in [
            "settings.devices.relay.address",
            "settings.devices.relay.state",
            "settings.devices.relay.off",
            "settings.devices.relay.public",
            "settings.devices.firewall",
            "settings.devices.d2.this",
        ] {
            assert!(node(absent).is_none(), "{absent}");
        }
        assert_eq!(text("settings.devices.not_listening"), NOT_LISTENING_071);
        click(cx, "settings.devices.d2.revoke");
        assert_eq!(text("dialog.title"), "Revoke Studio Mac?");
        assert_eq!(text("settings.devices.revoke_note"), REVOKE_NOTE_071);
        assert_eq!(text("dialog.confirm"), "Revoke");
        click(cx, "dialog.confirm");
        draw(cx);
        assert!(
            node("settings.devices.revoke_problem").is_some(),
            "a closed link is said in the dialog"
        );
        click(cx, "dialog.cancel");
        click(cx, "settings.devices.pair");
        assert_eq!(text("settings.devices.pair.how"), HOW_071);
        click(cx, "settings.devices.pair.close");
        connection(cx, offline());
        assert!(node("settings.devices.offline").is_none());
        assert!(enabled("settings.devices.pair"));
        assert!(enabled("settings.devices.d1.revoke"));
        assert!(text("settings.devices.d1.line").ends_with("Connected now"));
        connection(cx, Connection::Ready);
        assert_eq!(calls(&calls_made.calls(), "devices.list").len(), 1);
    }

    /// Failures on Windows read as origin/main (c29756e) has them: a failed read adds no Try again and turns nothing off,
    /// and a relay save whose link closed says the client's own reason.
    #[gpui::test]
    fn a_windows_windows_failures_are_unchanged(cx: &mut TestAppContext) {
        chrome(cx, Chrome::Windows);
        let rpc = rpc(vec![], status(&[], true))
            .on::<method::DevicesList>(|_| {
                Err(client::RpcError::Daemon {
                    code: protocol::ErrorCode::Internal,
                    message: "The host said no.".into(),
                })
            })
            .on::<method::SettingsSet>(|_| Err(closed()));
        let (cx, _) = app(
            cx,
            Route::Settings(Section::Devices),
            own(Some(CUSTOM)),
            rpc,
        );
        assert_eq!(text("settings.devices.problem"), "The host said no.");
        assert!(node("settings.devices.retry").is_none());
        assert!(enabled("settings.devices.pair"));
        click(cx, "settings.devices.relay.public");
        draw(cx);
        assert_eq!(
            text("settings.devices.relay.problem"),
            crate::model::labels::error_text(&closed())
        );
    }

    /// A window on its own computer, on Windows or a Mac, is as origin/main (c29756e) has it: the relay saves at once,
    /// with no question and no Turn off, in `words`.
    fn own_window_is_unchanged(cx: &mut TestAppContext, on: Chrome, words: [&str; 4]) {
        let [note, firewall, not_listening, how] = words;
        chrome(cx, on);
        let _file = device_file(cx, "d2");
        let (cx, calls_made) = app(
            cx,
            Route::Settings(Section::Devices),
            own(Some(CUSTOM)),
            saves_settings(rpc(two_devices(), status(&[], false))),
        );
        assert_eq!(text("settings.devices.note"), note);
        assert!(node("settings.devices.d2.this").is_none());
        assert!(node("settings.devices.relay.off").is_none());
        assert_eq!(text("settings.devices.firewall"), firewall);
        assert_eq!(text("settings.devices.not_listening"), not_listening);
        assert_eq!(
            text("settings.devices.relay.public"),
            "Use the public relay"
        );
        click(cx, "settings.devices.relay.public");
        draw(cx);
        assert!(node("dialog.title").is_none(), "no question");
        assert_eq!(
            calls(&calls_made.calls(), "settings.set"),
            [json!({ "relayUrl": protocol::relay::DEFAULT_RELAY_URL })]
        );
        type_address(cx, "x");
        click(cx, "settings.devices.relay.save");
        draw(cx);
        assert!(node("dialog.title").is_none(), "no question");
        assert_eq!(calls(&calls_made.calls(), "settings.set").len(), 2);
        click(cx, "settings.devices.pair");
        assert_eq!(text("settings.devices.pair.how"), how);
    }

    #[gpui::test]
    fn a_windows_own_window_is_unchanged(cx: &mut TestAppContext) {
        own_window_is_unchanged(
            cx,
            Chrome::Windows,
            [NOTE_071, FIREWALL_071, NOT_LISTENING_071, HOW_071],
        );
    }

    /// This Mac (plan M3, L2) is a host of its own: its words name this Mac, never a PC or Windows; the relay behaves
    /// as on Windows.
    #[gpui::test]
    fn this_macs_own_window_says_this_mac_and_behaves_as_windows(cx: &mut TestAppContext) {
        own_window_is_unchanged(
            cx,
            Chrome::Mac,
            [
                super::THIS_MAC_NOTE,
                super::THIS_MAC_FIREWALL,
                super::THIS_MAC_NOT_LISTENING,
                super::THIS_MAC_HOW_TO_PAIR,
            ],
        );
    }

    /// None of This Mac's Devices words is a PC's or Windows'.
    #[test]
    fn this_macs_devices_words_name_no_pc_or_windows() {
        for words in [
            super::THIS_MAC_NOTE,
            super::THIS_MAC_FIREWALL,
            super::THIS_MAC_NOT_LISTENING,
            super::THIS_MAC_HOW_TO_PAIR,
        ] {
            for pc_only in ["PC", "Windows"] {
                assert!(!words.contains(pc_only), "{pc_only} in {words}");
            }
        }
    }
}
