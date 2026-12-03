//! Pairing this device with a PC (macOS plan M1.7): the code a PC shows under Settings, Devices, Pair a device, and this
//! device's name for it, sent through the live connection (`live::Live::pair_remote`), which saves the PC and connects to
//! it. On a device that reaches only saved PCs (a Mac until M3) the form is the first screen, "Pair with your PC"
//! ([`screen_form`]); anywhere, "Pair with another PC…" and "Pair again" open it as a dialog ([`open_dialog`]).
//!
//! Forgetting a saved PC from the host list ([`open_forget`]) is a dialog too: asked first, busy while it runs, and if it
//! fails (the Keychain refused, say) it says why and stays.
//!
//! The Mac's Keychain can wait on its owner (it asks once per new ad-hoc build), so while a pairing, a forget or a
//! connection has waited on it for over a second, the screen says so ([`keychain_note`]). Windows' Credential Manager
//! never waits on its owner, so Windows never says it.

use std::rc::Rc;
use std::time::Duration;

use desktop_host::device_keys::credential_wait;
use desktop_host::remote_hosts::HostError;
use futures::future::LocalBoxFuture;
use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, AnyWindowHandle, App, AppContext as _, Context, Entity, Focusable as _, Global,
    IntoElement, ParentElement as _, Render, Role, SharedString, StatefulInteractiveElement as _,
    Styled as _, Subscription, Window, div, px,
};
use gpui_kit::component::WindowExt as _;
use gpui_kit::component::input::{Input, InputEvent, InputState};

use crate::guard::{guarded, guarded_async};
use crate::semantic::{SemanticExt as _, SemanticFocus as _};
use crate::ui::fields::{TextField, label, problem};
use crate::ui::primitives::button::{Pill, PillVariant};
use crate::ui::primitives::dialog::{self, title};
use crate::ui::shell::Chrome;
use crate::ui::style::{TypeExt as _, focus_ring, focus_visible, hsla, palette, r, theme};

/// What the first screen asks of the person, on their PC.
pub const INSTRUCTIONS: &str = "On your Windows PC, open Tjommie \u{2192} Settings \u{2192} Devices \u{2192} Pair a \
     device, then copy the pairing code.";
/// What the screen says once the key store has kept a pairing or a connection waiting for [`KEYCHAIN_AFTER`].
pub const KEYCHAIN: &str = "Waiting for Keychain permission\u{2026}";
const KEYCHAIN_AFTER: Duration = Duration::from_secs(1);
/// How often a screen that waits on the key store looks at it again.
const LOOK_AGAIN: Duration = Duration::from_millis(250);
/// A device name, as the PC takes one (`RemoteName`): 1 to 80 characters once trimmed.
const NAME_CHARS: usize = 80;
const NOT_READY: &str = "Tjommie is still starting. Try again in a moment.";

/// Pairs with the PC a code names, as a name for this device; `Err` says why not, in words for the person.
pub type PairFn = Rc<dyn Fn(String, String) -> LocalBoxFuture<'static, Result<(), String>>>;
/// Forgets a saved PC by its id: its key and its place in the list go. `Err` says why not, in words for the person.
pub type ForgetFn = Rc<dyn Fn(String) -> LocalBoxFuture<'static, Result<(), String>>>;

/// How this window pairs with a PC, and whether it may connect to anything else. `live` sets it once the connection is
/// wired; until then nothing can pair.
#[derive(Clone, Default)]
pub struct Pairing {
    /// This device reaches only saved PCs (`live::remote_only`): with none it shows the pair screen, and the host list
    /// has no This PC.
    pub remote_only: bool,
    /// What the name field starts with: this device's own name ([`default_device_name`]).
    pub device_name: SharedString,
    pub pair: Option<PairFn>,
    pub forget: Option<ForgetFn>,
}

impl Global for Pairing {}

/// Whether this window's device reaches only saved PCs.
pub fn remote_only(cx: &App) -> bool {
    cx.try_global::<Pairing>()
        .is_some_and(|pairing| pairing.remote_only)
}

/// This device's name to offer a PC: the Mac's host name (without `.local`), Windows' computer name, or a plain one.
pub fn default_device_name() -> String {
    device_name_from(system_name().as_deref())
}

fn device_name_from(found: Option<&str>) -> String {
    let fallback = if cfg!(windows) { "My PC" } else { "My Mac" };
    found
        .map(|name| name.trim().trim_end_matches(".local").trim())
        .filter(|name| !name.is_empty() && !name.chars().any(char::is_control))
        .map_or_else(
            || fallback.to_owned(),
            |name| name.chars().take(NAME_CHARS).collect(),
        )
}

#[cfg(unix)]
fn system_name() -> Option<String> {
    let mut buffer = [0u8; 256];
    // SAFETY: gethostname writes at most the buffer's length into the buffer, which outlives the call.
    let failed = unsafe { libc::gethostname(buffer.as_mut_ptr().cast(), buffer.len()) } != 0;
    if failed {
        return None;
    }
    let end = buffer.iter().position(|&byte| byte == 0)?;
    String::from_utf8(buffer.get(..end)?.to_vec()).ok()
}

#[cfg(windows)]
fn system_name() -> Option<String> {
    std::env::var("COMPUTERNAME").ok()
}

/// The field a problem is about, which gets the problem edge.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Field {
    Code,
    Name,
}

/// Why the form can't go as it is, before anything leaves this device; the PC checks again. `now` is milliseconds since
/// the Unix epoch, for the code's expiry.
fn check(code: &str, name: &str, now: i64) -> Result<(), (Field, String)> {
    let code = code.trim();
    if code.is_empty() {
        return Err((
            Field::Code,
            "Paste the pairing code from your PC.".to_owned(),
        ));
    }
    protocol::remote::parse_pairing_code(code, now)
        .map_err(|invalid| (Field::Code, invalid.to_string()))?;
    let name = name.trim();
    if name.is_empty() || name.chars().count() > NAME_CHARS || name.chars().any(char::is_control) {
        return Err((Field::Name, HostError::BadName.to_string()));
    }
    Ok(())
}

/// The pairing form: the code, this device's name, and what went wrong. The pair screen keeps one; each dialog has its own.
pub struct PairForm {
    code: Entity<InputState>,
    name: Entity<InputState>,
    busy: bool,
    problem: Option<SharedString>,
    bad: Option<Field>,
    /// The dialog the form is in (`dialog::opened` once it opened), `None` on the pair screen. A pairing that works closes
    /// only that dialog, if it is still the one in front.
    dialog: Option<u64>,
    window: AnyWindowHandle,
    _enter: [Subscription; 2],
}

impl PairForm {
    fn new(dialog: Option<u64>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let device = cx
            .try_global::<Pairing>()
            .map(|pairing| pairing.device_name.clone())
            .unwrap_or_default();
        let code = cx.new(|cx| InputState::new(window, cx).placeholder("tjommie://pair#\u{2026}"));
        let name = cx.new(|cx| InputState::new(window, cx).default_value(device));
        // Enter in either field pairs, as the form's submit.
        let code_enter = cx.subscribe_in(&code, window, |form, _, event: &InputEvent, _, cx| {
            guarded("pair from the code's Enter", || {
                if matches!(event, InputEvent::PressEnter { .. }) {
                    form.submit(cx);
                }
            });
        });
        let name_enter = cx.subscribe_in(&name, window, |form, _, event: &InputEvent, _, cx| {
            guarded("pair from the name's Enter", || {
                if matches!(event, InputEvent::PressEnter { .. }) {
                    form.submit(cx);
                }
            });
        });
        PairForm {
            code,
            name,
            busy: false,
            problem: None,
            bad: None,
            dialog,
            window: window.window_handle(),
            _enter: [code_enter, name_enter],
        }
    }

    /// Checks the form and pairs: the answer arrives on the UI thread, and the form looks at the key store every quarter
    /// second while it waits (the Keychain may be asking the owner).
    fn submit(&mut self, cx: &mut Context<Self>) {
        if self.busy {
            return;
        }
        let code = self.code.read(cx).value().trim().to_owned();
        let name = self.name.read(cx).value().trim().to_owned();
        if let Err((field, why)) = check(&code, &name, jiff::Timestamp::now().as_millisecond()) {
            self.problem = Some(why.into());
            self.bad = Some(field);
            cx.notify();
            return;
        }
        let Some(pair) = cx
            .try_global::<Pairing>()
            .and_then(|pairing| pairing.pair.clone())
        else {
            self.problem = Some(NOT_READY.into());
            self.bad = None;
            cx.notify();
            return;
        };
        self.busy = true;
        self.problem = None;
        self.bad = None;
        cx.notify();
        let pending = pair(code, name);
        cx.spawn(async move |form, cx| {
            guarded_async("pair with a PC", async move {
                let paired = pending.await;
                let _ = form.update(cx, |form, cx| form.finish(paired, cx));
            })
            .await;
        })
        .detach();
        cx.spawn(async move |form, cx| {
            guarded_async("watch a pairing wait", async move {
                loop {
                    cx.background_executor().timer(LOOK_AGAIN).await;
                    let waiting = form.update(cx, |form, cx| {
                        cx.notify();
                        form.busy
                    });
                    if !matches!(waiting, Ok(true)) {
                        break;
                    }
                }
            })
            .await;
        })
        .detach();
    }

    /// The pairing's answer. Paired: the code is used up, and a dialog closes (the window is connecting to the PC). Not
    /// paired: why, and the form stays as it was.
    fn finish(&mut self, paired: Result<(), String>, cx: &mut Context<Self>) {
        self.busy = false;
        match paired {
            Ok(()) => {
                self.problem = None;
                let (code, dialog) = (self.code.clone(), self.dialog);
                let _ = self.window.update(cx, |_, window, cx| {
                    code.update(cx, |code, cx| code.set_value("", window, cx));
                    if let Some(opened) = dialog
                        && window.has_active_dialog(cx)
                        && dialog::opened(cx) == opened
                    {
                        window.close_dialog(cx);
                    }
                });
            }
            Err(why) => self.problem = Some(why.into()),
        }
        cx.notify();
    }

    /// Whether the Keychain has kept this pairing waiting long enough to say so.
    fn waiting_on_keychain(&self) -> bool {
        self.busy && keychain_waiting()
    }
}

impl Render for PairForm {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let inline = self.dialog.is_none();
        // In a dialog the problem and the actions are pinned under its body (`open_dialog`); on the screen they follow.
        let actions = if inline {
            let waiting = self.waiting_on_keychain();
            Some(actions(cx.entity(), self.busy, waiting, false, window, cx))
        } else {
            None
        };
        let problem_line = inline
            .then(|| self.problem.clone())
            .flatten()
            .map(|why| problem("pair_pc.problem", why, cx));
        let theme = theme(cx);
        let fields = div()
            .flex()
            .flex_col()
            .gap(r(theme.space.s16))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .child(label("Pairing code", cx))
                    .child(code_field(
                        &self.code,
                        self.bad == Some(Field::Code),
                        window,
                        cx,
                    )),
            )
            .child(
                div()
                    .flex()
                    .flex_col()
                    .child(label("Device name", cx))
                    .child(
                        TextField::new("pair_pc.name", "Device name", &self.name)
                            .bad(self.bad == Some(Field::Name)),
                    ),
            );
        div()
            .flex()
            .flex_col()
            .gap(r(theme.space.s16))
            .w_full()
            .child(fields)
            .children(problem_line)
            .children(actions)
    }
}

/// The pairing code's field: a one-line field (`fields::TextField`'s frame) in the mono face, as codes are shown.
fn code_field(state: &Entity<InputState>, bad: bool, window: &Window, cx: &App) -> AnyElement {
    let theme = theme(cx);
    let colors = palette(cx);
    let focus = state.focus_handle(cx);
    let ring = focus_visible(&focus, window);
    div()
        .semantic("pair_pc.code", Role::TextInput)
        .aria_label("Pairing code")
        .semantic_focus(&focus)
        .relative()
        .flex()
        .items_center()
        .min_h(r(40.))
        .px(r(theme.space.s12))
        .rounded(r(theme.radius.field))
        .border(px(if bad { 2. } else { 1. }))
        .border_color(hsla(if bad {
            colors.text.primary
        } else {
            colors.line.field
        }))
        .bg(hsla(colors.surface.raised))
        .type_style(&theme.typography.desktop.code)
        .text_color(hsla(colors.text.primary))
        .when(ring, |frame| {
            frame.child(focus_ring(theme.radius.field, cx))
        })
        .child(
            Input::new(state)
                .appearance(false)
                .aria_label("Pairing code"),
        )
        .into_any_element()
}

/// The form's actions: while it pairs, the spinner and, once the key store has kept it waiting, why; Cancel in a dialog;
/// and Pair & Connect.
///
/// On a Mac's pair screen the row wraps (0.7.1 follow-up): what the card has no room for goes to the next line, the
/// progress first and the button under it, and a button wider than the card narrows to it and takes two lines. With
/// room it is 0.7.1's row. Windows and the dialog keep that row at every width.
fn actions(
    form: Entity<PairForm>,
    busy: bool,
    waiting: bool,
    in_dialog: bool,
    window: &mut Window,
    cx: &mut App,
) -> AnyElement {
    let spinner = busy.then(|| crate::ui::shell::connection::spinner(16., window, cx));
    let wraps = !in_dialog && Chrome::of(cx) == Chrome::Mac;
    let theme = theme(cx);
    let colors = palette(cx);
    let progress = spinner.map(|spinner| {
        div()
            .flex()
            .items_center()
            .gap(r(theme.space.s8))
            .child(spinner)
            .when(waiting, |progress| {
                progress.child(
                    div()
                        .semantic("pair_pc.keychain", Role::Status)
                        .aria_label(KEYCHAIN)
                        // Only a Mac shows this (`keychain_shows`). It wraps where its row is shorter than it is,
                        // and never runs under the buttons.
                        .min_w_0()
                        .type_style(&theme.typography.desktop.small)
                        .text_color(hsla(colors.text.secondary))
                        .child(KEYCHAIN),
                )
            })
    });
    div()
        .flex()
        .items_center()
        .gap(r(theme.space.s8))
        .map(|row| {
            if wraps {
                // The progress is as wide as what it says, so the button goes under it when both don't fit.
                row.flex_wrap()
                    .justify_end()
                    .children(progress.map(|progress| div().flex_auto().min_w_0().child(progress)))
            } else {
                row.child(div().flex_1().min_w_0().children(progress))
            }
        })
        .when(in_dialog, |row| {
            row.child(
                Pill::new("pair_pc.cancel", "Cancel")
                    .variant(PillVariant::Grey)
                    .on_press(|window, cx| window.close_dialog(cx)),
            )
        })
        .child(
            Pill::new(
                "pair_pc.submit",
                if busy {
                    "Pairing\u{2026}"
                } else {
                    "Pair & Connect"
                },
            )
            .variant(PillVariant::Primary)
            .wraps(wraps)
            .disabled(busy)
            .on_press(move |_, cx| form.update(cx, |form, cx| form.submit(cx))),
        )
        .into_any_element()
}

/// Below this content width, in design px, a Mac's pair screen is cramped: at 0.7.1's padding (32 at the screen's sides
/// and 20 inside the card) the card would have under 160 inside, and Pair & Connect takes about 140.
const ROOMY: f32 = 2. * (32. + 20.) + 160.;

/// Whether the pair screen gives up padding for room (`connection::screen`): only on a Mac, whose narrowest window
/// leaves the card less than its button needs once the text is large or zoomed. Windows keeps 0.7.1's screen.
pub(super) fn cramped(window: &Window, cx: &App) -> bool {
    cramped_at(Chrome::of(cx), crate::ui::shell::room(window, cx))
}

fn cramped_at(chrome: Chrome, room: f32) -> bool {
    chrome == Chrome::Mac && room < ROOMY
}

/// The pair screen's form, kept for as long as the screen shows (`Pair with your PC`, `ui::shell::connection`).
pub fn screen_form(window: &mut Window, cx: &mut App) -> AnyElement {
    window
        .use_keyed_state("pair_pc.screen", cx, |window, cx| {
            PairForm::new(None, window, cx)
        })
        .into_any_element()
}

/// "Pair with a PC" as a dialog: "Pair with another PC…" in the host list and "Pair again" on the removed screen. It
/// closes once the pairing works, and the window goes to that PC.
pub fn open_dialog(window: &mut Window, cx: &mut App) {
    let form = cx.new(|cx| PairForm::new(Some(0), window, cx));
    let code = form.read(cx).code.clone();
    let shown = form.clone();
    dialog::open_dialog(window, cx, move |surface, window, cx| {
        let theme = theme(cx);
        let colors = palette(cx);
        let state = shown.read(cx);
        let failed = state.problem.clone();
        let (busy, waiting) = (state.busy, state.waiting_on_keychain());
        surface
            .w(window.rem_size() * 28.)
            .title(title("Pair with a PC", cx))
            // Enter in a field pairs (the form's own submit): the dialog's Confirm never closes it unpaired.
            // unguarded: returns a constant, nothing in it can panic
            .on_ok(|_, _, _| false)
            .child(
                div()
                    .mt(r(theme.space.s8))
                    .mb(r(theme.space.s16))
                    .type_style(&theme.typography.desktop.body)
                    .text_color(hsla(colors.text.secondary))
                    .child(INSTRUCTIONS),
            )
            .child(shown.clone())
            .problem(failed.map(|why| problem("pair_pc.problem", why, cx)))
            .footer(actions(shown.clone(), busy, waiting, true, window, cx))
    });
    // The form knows its dialog now, so a pairing that works closes this one and no other.
    let opened = dialog::opened(cx);
    form.update(cx, |form, _| form.dialog = Some(opened));
    window.defer(cx, move |window, cx| {
        guarded("focus the pairing code", || {
            code.update(cx, |code, cx| code.focus(window, cx))
        });
    });
}

/// Whether to say the Keychain is waiting: a Mac's key store has kept this device's calls waiting [`KEYCHAIN_AFTER`] or
/// more (it waits on its owner's answer).
fn keychain_waiting() -> bool {
    #[cfg(test)]
    if let Some(waited) = tests::KEY_STORE_WAITED.get() {
        return keychain_shows(true, waited);
    }
    keychain_shows(cfg!(target_os = "macos"), credential_wait())
}

/// `keychain_waiting`'s rule: on a Mac, once a store call has waited long enough. Credential Manager never waits on its
/// owner, so Windows never says it (M1.7 review M1).
fn keychain_shows(mac: bool, waited: Option<Duration>) -> bool {
    mac && waited.is_some_and(|waited| waited >= KEYCHAIN_AFTER)
}

/// Forget's dialog while it is open: whether the forget is running, and why the last one failed.
struct Forgetting {
    busy: bool,
    problem: Option<SharedString>,
}

/// Forget for a saved PC (the host list's "Forget <PC>…"), asked first. While the forget runs the dialog is busy and says
/// when the Keychain is waiting; if it fails it says why and stays; it closes once the PC is forgotten (M1.7 review I2).
pub fn open_forget(id: SharedString, name: SharedString, window: &mut Window, cx: &mut App) {
    let form = cx.new(|_| Forgetting {
        busy: false,
        problem: None,
    });
    let handle = window.window_handle();
    let body: SharedString = format!(
        "This device stops connecting to {name} and deletes its key for it. To use it again, pair again with a new code \
         from that PC."
    )
    .into();
    dialog::open_dialog(window, cx, move |surface, window, cx| {
        let state = form.read(cx);
        let (busy, failed) = (state.busy, state.problem.clone());
        let confirm = {
            let (form, id) = (form.clone(), id.clone());
            Pill::new(
                "dialog.confirm",
                if busy { "Forgetting\u{2026}" } else { "Forget" },
            )
            .variant(PillVariant::Danger)
            .disabled(busy)
            .on_press(move |_, cx| forget(&form, id.to_string(), handle, cx))
        };
        let spinner = busy.then(|| crate::ui::shell::connection::spinner(16., window, cx));
        let waiting = busy && keychain_waiting();
        let theme = theme(cx);
        let colors = palette(cx);
        let progress = spinner.map(|spinner| {
            div()
                .flex()
                .items_center()
                .gap(r(theme.space.s8))
                .child(spinner)
                .when(waiting, |progress| {
                    progress.child(
                        div()
                            .semantic("pair_pc.keychain", Role::Status)
                            .aria_label(KEYCHAIN)
                            .type_style(&theme.typography.desktop.small)
                            .text_color(hsla(colors.text.secondary))
                            .child(KEYCHAIN),
                    )
                })
        });
        surface
            .w(window.rem_size() * 22.)
            .title(title(format!("Forget {name}?"), cx))
            // unguarded: returns a constant, nothing in it can panic
            .on_ok(|_, _, _| false)
            .child(
                div()
                    .semantic("pair_pc.forget_note", Role::Paragraph)
                    .aria_label(body.clone())
                    .type_style(&theme.typography.desktop.body)
                    .text_color(hsla(colors.text.secondary))
                    .child(body.clone()),
            )
            .problem(failed.map(|why| problem("pair_pc.forget_problem", why, cx)))
            .footer(
                div()
                    .flex()
                    .items_center()
                    .gap(r(theme.space.s8))
                    .child(div().flex_1().min_w_0().children(progress))
                    .child(
                        Pill::new("dialog.cancel", "Cancel")
                            .variant(PillVariant::Grey)
                            .on_press(|window, cx| window.close_dialog(cx)),
                    )
                    .child(confirm),
            )
    });
}

/// Runs the forget for Forget's dialog: busy until it answers, then closed if it worked (and this dialog is still the one
/// in front), or why it didn't.
fn forget(form: &Entity<Forgetting>, id: String, window: AnyWindowHandle, cx: &mut App) {
    if form.read(cx).busy {
        return;
    }
    let Some(forget) = cx
        .try_global::<Pairing>()
        .and_then(|pairing| pairing.forget.clone())
    else {
        form.update(cx, |form, cx| {
            form.problem = Some(NOT_READY.into());
            cx.notify();
        });
        return;
    };
    form.update(cx, |form, cx| {
        form.busy = true;
        form.problem = None;
        cx.notify();
    });
    let opened = dialog::opened(cx);
    let pending = forget(id);
    let answered = form.downgrade();
    cx.spawn(async move |cx| {
        guarded_async("forget a PC", async move {
            let forgotten = pending.await;
            cx.update(|cx| match forgotten {
                Ok(()) => {
                    let _ = window.update(cx, |_, window, cx| {
                        if window.has_active_dialog(cx) && dialog::opened(cx) == opened {
                            window.close_dialog(cx);
                        }
                    });
                }
                Err(why) => {
                    let _ = answered.update(cx, |form, cx| {
                        form.busy = false;
                        form.problem = Some(why.into());
                        cx.notify();
                    });
                }
            });
        })
        .await;
    })
    .detach();
    // While it waits, a look every quarter second: the Keychain may be asking the owner.
    let watched = form.downgrade();
    cx.spawn(async move |cx| {
        guarded_async("watch a forget wait", async move {
            loop {
                cx.background_executor().timer(LOOK_AGAIN).await;
                let waiting = watched.update(cx, |form, cx| {
                    cx.notify();
                    form.busy
                });
                if !matches!(waiting, Ok(true)) {
                    break;
                }
            }
        })
        .await;
    })
    .detach();
}

/// "Waiting for Keychain permission…", while the Keychain has kept this device's calls waiting a second or more (a
/// connection that reads a PC's key, on a new ad-hoc build). The caller asks again soon ([`look_again_soon`]).
pub fn keychain_note(cx: &App) -> Option<AnyElement> {
    keychain_waiting().then(|| {
        let theme = theme(cx);
        div()
            .semantic("connection.keychain", Role::Status)
            .aria_label(KEYCHAIN)
            .type_style(&theme.typography.desktop.ui)
            .text_color(hsla(palette(cx).text.secondary))
            .text_center()
            .child(KEYCHAIN)
            .into_any_element()
    })
}

/// Draws the window again in a quarter second, once however often it is asked meanwhile: a screen that waits on the key
/// store sees it change even when nothing else moves (reduced motion, a window in the back).
pub fn look_again_soon(window: &mut Window, cx: &mut App) {
    // Only the Mac's Keychain waits on its owner: Windows has nothing to look for.
    if !cfg!(target_os = "macos") {
        return;
    }
    let pending = window.use_keyed_state("pair_pc.look_again", cx, |_, _| false);
    if *pending.read(cx) {
        return;
    }
    pending.update(cx, |pending, _| *pending = true);
    cx.spawn(async move |cx| {
        guarded_async("look at the key store again", async move {
            cx.background_executor().timer(LOOK_AGAIN).await;
            cx.update(|cx| {
                pending.update(cx, |pending, _| *pending = false);
                cx.refresh_windows();
            });
        })
        .await;
    })
    .detach();
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;

    use desktop_host::device_settings::TextSize;
    use gpui::{px, size};

    use super::*;
    use crate::test_driver::{UiBounds, UiNode};
    use crate::ui::primitives::test_window;
    use crate::ui::testing::{click, draw, node, text};

    thread_local! {
        /// A test's word on how long a Mac's key store has kept a call waiting, in place of this machine's store.
        pub(super) static KEY_STORE_WAITED: std::cell::Cell<Option<Option<Duration>>> =
            const { std::cell::Cell::new(None) };
    }

    /// The app on the pair screen (a device that reaches only saved PCs, and has none) under `chrome`. Its pairing
    /// never answers, so a form that was sent stays busy.
    fn pair_screen(cx: &mut gpui::TestAppContext, chrome: Chrome) -> &mut gpui::VisualTestContext {
        use crate::ui::shell::data::{Connection, ShellData};
        cx.update(|cx| cx.set_global(chrome));
        let (cx, _) = crate::ui::testing::app(
            cx,
            crate::ui::shell::route::Route::Agents,
            crate::ui::testing::state(vec![], vec![], vec![]),
            crate::model::testing::FakeRpc::new(),
        );
        cx.update(|_, cx| {
            cx.set_global(ShellData {
                connection: Connection::Outside,
                ..ShellData::default()
            });
            cx.set_global(Pairing {
                remote_only: true,
                device_name: "Studio Mac".into(),
                pair: Some(Rc::new(|_, _| Box::pin(std::future::pending()))),
                forget: None,
            });
            cx.refresh_windows();
        });
        draw(cx);
        cx
    }

    /// Shows the window at a rem a person can reach: a text size (Settings, Appearance) and `steps` of zoom over 100 %.
    fn scale(cx: &mut gpui::VisualTestContext, text: TextSize, steps: usize) {
        cx.update(|_, cx| {
            cx.set_global(crate::ui::style::Appearance {
                text,
                ..crate::ui::style::appearance(cx)
            });
            let zoom = (0..steps).fold(crate::zoom::Zoom::default(), |zoom, _| zoom.zoom_in());
            crate::ui::shell::set_rem(zoom, cx);
            cx.refresh_windows();
        });
        draw(cx);
    }

    /// Says, while it lives, that a Mac's key store has kept a call waiting two seconds.
    struct Waited;

    impl Waited {
        fn two_seconds() -> Self {
            KEY_STORE_WAITED.set(Some(Some(Duration::from_secs(2))));
            Waited
        }
    }

    impl Drop for Waited {
        fn drop(&mut self) {
            KEY_STORE_WAITED.set(None);
        }
    }

    /// Every text size with every zoom from 100 % up: the scales that leave the screen less room.
    fn scales() -> Vec<(TextSize, usize)> {
        [TextSize::System, TextSize::Large, TextSize::Larger]
            .into_iter()
            .flat_map(|text| (0..4).map(move |steps| (text, steps)))
            .collect()
    }

    fn shown(id: &str) -> UiNode {
        node(id).unwrap_or_else(|| panic!("{id} is drawn"))
    }

    fn close(a: f32, b: f32) -> bool {
        (a - b).abs() <= 1.
    }

    /// How many times 16 px the window's rem is.
    fn factor(cx: &mut gpui::VisualTestContext) -> f32 {
        cx.update(|window, _| f32::from(window.rem_size()) / 16.)
    }

    /// All of `id` is drawn, between the sides of the code field (which spans the card's inside).
    fn assert_whole_in_the_card(id: &str, at: &str) {
        let (drawn, code) = (shown(id), shown("pair_pc.code").bounds);
        let b = &drawn.bounds;
        assert!(
            drawn.visible.as_ref().is_some_and(|v| {
                close(v.x, b.x)
                    && close(v.y, b.y)
                    && close(v.width, b.width)
                    && close(v.height, b.height)
            }),
            "{at}: all of {id} shows ({b:?}, visible {:?})",
            drawn.visible
        );
        assert!(
            b.x >= code.x - 0.5 && b.x + b.width <= code.x + code.width + 0.5,
            "{at}: {id} ({b:?}) is inside its card (the code field is {code:?})"
        );
    }

    /// The pair form at one scale in a Mac's narrowest window.
    struct Narrowest {
        at: String,
        /// How many times 16 px the rem is.
        k: f32,
        main: UiBounds,
        code: UiBounds,
        button: UiNode,
        note: Option<UiBounds>,
        /// The button's own width, and the note's: what each has where there is room.
        own: f32,
        own_note: Option<f32>,
    }

    /// Draws the form at this scale in a window with room, for its button's and its note's own widths, and then in a
    /// Mac's narrowest.
    fn narrowest(
        cx: &mut gpui::VisualTestContext,
        state: &str,
        text: TextSize,
        steps: usize,
    ) -> Narrowest {
        cx.simulate_resize(size(px(1000.), px(1600.)));
        scale(cx, text, steps);
        let own = shown("pair_pc.submit").bounds.width;
        let own_note = node("pair_pc.keychain").map(|note| note.bounds.width);
        cx.simulate_resize(size(px(Chrome::Mac.min_width()), px(1600.)));
        scale(cx, text, steps);
        Narrowest {
            at: format!("{state}, {text:?} text, {steps} steps of zoom"),
            k: factor(cx),
            main: shown("main").bounds,
            code: shown("pair_pc.code").bounds,
            button: shown("pair_pc.submit"),
            note: node("pair_pc.keychain").map(|note| note.bounds),
            own,
            own_note,
        }
    }

    /// The button is whole and inside its card. Where the card holds it, it is the button it always was, at the card's
    /// right; where not even the narrow layout does, it is as wide as the card and its words take a second line.
    fn assert_the_button_fits(drawn: &Narrowest) {
        let Narrowest { at, code, own, .. } = drawn;
        assert_whole_in_the_card("pair_pc.submit", at);
        let (b, line) = (&drawn.button.bounds, 40. * drawn.k);
        if *own <= code.width + 0.5 {
            assert!(close(b.width, *own) && close(b.height, line), "{at}: {b:?}");
            assert!(close(b.x + b.width, code.x + code.width), "{at}: {b:?}");
        } else {
            assert!(
                close(b.width, code.width) && b.height > line + 1.,
                "{at}: {b:?}"
            );
        }
    }

    /// 0.7.1 follow-up: at a Mac window's narrowest, Pair & Connect was wider than its card from 125 % zoom and cut off
    /// under Larger text, and the Keychain note ran under it. Now both are whole at every text size and zoom, idle and
    /// while it pairs, with the note on its own line above the button.
    #[gpui::test]
    fn on_a_macs_narrowest_window_the_pair_button_is_whole_at_every_text_size_and_zoom(
        cx: &mut gpui::TestAppContext,
    ) {
        let cx = pair_screen(cx, Chrome::Mac);
        for (text, steps) in scales() {
            let drawn = narrowest(cx, "idle", text, steps);
            let Narrowest {
                at, k, main, code, ..
            } = &drawn;
            assert_eq!(drawn.button.text, "Pair & Connect");
            assert!(drawn.note.is_none(), "{at}: no note");
            assert_the_button_fits(&drawn);
            // Only System text at 100 % and 110 % leaves the button room at 0.7.1's padding, 32 and 20 at each side.
            // Every larger scale keeps 8 and 8.
            let sides = if text == TextSize::System && steps < 2 {
                52.
            } else {
                16.
            };
            assert!(
                close(code.x, main.x + sides * k)
                    && close(code.x + code.width, main.x + main.width - sides * k),
                "{at}: {sides} at each side of {code:?} in {main:?}"
            );
            // The size it was reported at, Larger text at 125 %, keeps one line.
            if (text, steps) == (TextSize::Larger, 2) {
                let b = &drawn.button.bounds;
                assert!(close(b.height, 40. * k), "{at}: one line ({b:?})");
            }
        }
        scale(cx, TextSize::System, 0);
        click(cx, "pair_pc.code");
        cx.simulate_input(&code(jiff::Timestamp::now().as_millisecond()));
        click(cx, "pair_pc.submit");
        for (text, steps) in scales() {
            let drawn = narrowest(cx, "pairing", text, steps);
            assert_eq!(drawn.button.text, "Pairing\u{2026}, unavailable");
            assert!(drawn.note.is_none(), "{}: no note yet", drawn.at);
            assert_the_button_fits(&drawn);
        }
        let _waited = Waited::two_seconds();
        for (text, steps) in scales() {
            let drawn = narrowest(cx, "waiting on the Keychain", text, steps);
            let Narrowest { at, k, code, .. } = &drawn;
            assert_the_button_fits(&drawn);
            assert_whole_in_the_card("pair_pc.keychain", at);
            let (Some(note), Some(own)) = (&drawn.note, drawn.own_note) else {
                panic!("{at}: the note shows, here and where there is room");
            };
            let button = &drawn.button.bounds;
            assert!(
                note.y + note.height <= button.y + 0.5,
                "{at}: the note ({note:?}) is above the button ({button:?})"
            );
            // After the spinner (16) and its gap (8) it is as wide as its words, or as the card lets it be.
            let room = code.width - 24. * k;
            assert!(
                close(note.width, own.min(room)),
                "{at}: the note ({note:?}) has its own {own} or the card's {room}"
            );
        }
    }

    /// Where the button has room, a Mac's pair screen is as 0.7.1 drew it: 32 at the screen's sides and 20 inside the
    /// card (`connection::screen`), the button at the card's right and 40 high, the Keychain note on its row. The
    /// numbers are 0.7.1's, measured before the narrow layout was written.
    #[gpui::test]
    fn where_the_button_has_room_a_macs_pair_screen_is_as_0_7_1_drew_it(
        cx: &mut gpui::TestAppContext,
    ) {
        let cx = pair_screen(cx, Chrome::Mac);
        // The window's width and the zoom, then the code field's x and width and the button's x, y, width and height.
        let drawn: [(f32, usize, [f32; 2], [f32; 4]); 3] = [
            (1000., 0, [429., 400.], [679., 887.5, 150., 40.]),
            (386., 0, [140., 188.], [178., 905.5, 150., 40.]),
            (386., 1, [145., 178.], [158., 926.5, 165., 44.]),
        ];
        for (width, steps, code_at, button_at) in drawn {
            cx.simulate_resize(size(px(width), px(1600.)));
            scale(cx, TextSize::System, steps);
            let (code, button) = (shown("pair_pc.code").bounds, shown("pair_pc.submit").bounds);
            assert_eq!(
                (
                    [code.x, code.width],
                    [button.x, button.y, button.width, button.height]
                ),
                (code_at, button_at),
                "{width} wide, {steps} steps of zoom"
            );
        }
        cx.simulate_resize(size(px(1000.), px(1600.)));
        scale(cx, TextSize::System, 0);
        click(cx, "pair_pc.code");
        cx.simulate_input(&code(jiff::Timestamp::now().as_millisecond()));
        click(cx, "pair_pc.submit");
        let _waited = Waited::two_seconds();
        scale(cx, TextSize::System, 0);
        let (note, button) = (
            shown("pair_pc.keychain").bounds,
            shown("pair_pc.submit").bounds,
        );
        assert_eq!(
            [note.x, note.y, note.width, note.height],
            [453., 898.5, 240., 18.]
        );
        assert_eq!(
            [button.x, button.y, button.width, button.height],
            [726., 887.5, 103., 40.]
        );
    }

    /// Windows chrome keeps 0.7.1's pair screen at every text size and zoom, cut-off button and all (no Windows PC
    /// shows this screen: it has its own Tjommie to talk to). The rule is origin/main's layout: 32 at the screen's sides
    /// and 20 inside the card, and the button, at its own width, after an 8 gap or at the card's right.
    #[gpui::test]
    fn under_windows_chrome_the_pair_screen_is_as_0_7_1_drew_it(cx: &mut gpui::TestAppContext) {
        let cx = pair_screen(cx, Chrome::Windows);
        for (text, steps) in scales() {
            // The button's own width: what it has where there is room.
            cx.simulate_resize(size(px(1000.), px(1600.)));
            scale(cx, text, steps);
            let own = shown("pair_pc.submit").bounds.width;
            cx.simulate_resize(size(px(386.), px(1600.)));
            scale(cx, text, steps);
            let at = format!("{text:?} text, {steps} steps of zoom");
            let k = factor(cx);
            let (main, code, button) = (
                shown("main").bounds,
                shown("pair_pc.code").bounds,
                shown("pair_pc.submit").bounds,
            );
            assert!(
                close(code.x, main.x + 52. * k),
                "{at}: {code:?} in {main:?}"
            );
            assert!(
                close(code.x + code.width, main.x + main.width - 52. * k),
                "{at}: {code:?} in {main:?}"
            );
            assert!(
                close(button.width, own),
                "{at}: {button:?}, its own width {own}"
            );
            assert!(close(button.height, 40. * k), "{at}: {button:?}");
            let x = (code.x + 8. * k).max(code.x + code.width - own);
            assert!(close(button.x, x), "{at}: {button:?} starts at {x}");
        }
        // Two of them by their numbers: System text at 100 %, and Larger text at 150 % (the last scale drawn).
        let (code, button) = (shown("pair_pc.code").bounds, shown("pair_pc.submit"));
        assert_eq!([code.x, code.width], [202.5, 63.5]);
        let b = &button.bounds;
        assert_eq!([b.x, b.y, b.width, b.height], [217.5, 1404., 296., 75.]);
        assert_eq!(button.visible.map(|v| v.width), Some(146.));
        scale(cx, TextSize::System, 0);
        let (code, button) = (shown("pair_pc.code").bounds, shown("pair_pc.submit").bounds);
        assert_eq!([code.x, code.width], [108., 214.]);
        assert_eq!(
            [button.x, button.y, button.width, button.height],
            [164., 922.5, 158., 40.]
        );
    }

    /// Only a Mac's pair screen gives up padding, and only below the width where the button would not fit its card.
    #[test]
    fn only_a_mac_trades_the_pair_screens_padding_for_room() {
        assert!(cramped_at(Chrome::Mac, ROOMY - 0.5));
        assert!(!cramped_at(Chrome::Mac, ROOMY));
        assert!(!cramped_at(Chrome::Windows, ROOMY - 0.5));
        assert!(!cramped_at(Chrome::Windows, 0.));
    }

    /// In the dialog, the Keychain note ran under Cancel on a Mac. Now it wraps before it, and the buttons stay put.
    #[gpui::test]
    fn in_the_dialog_the_keychain_note_wraps_before_cancel(cx: &mut gpui::TestAppContext) {
        cx.update(|cx| {
            cx.set_global(Chrome::Mac);
            cx.set_global(Pairing {
                remote_only: true,
                device_name: "Studio Mac".into(),
                pair: Some(Rc::new(|_, _| Box::pin(std::future::pending()))),
                forget: None,
            });
        });
        let cx = test_window(cx, |_, _| div().into_any_element());
        cx.update(open_dialog);
        draw(cx);
        cx.simulate_input(&code(jiff::Timestamp::now().as_millisecond()));
        click(cx, "pair_pc.submit");
        draw(cx);
        let buttons = |id: &str| {
            let b = shown(id).bounds;
            [b.x + b.width, b.y, b.height]
        };
        let before = (buttons("pair_pc.cancel"), buttons("pair_pc.submit"));
        let _waited = Waited::two_seconds();
        cx.update(|_, cx| cx.refresh_windows());
        draw(cx);
        let (note, cancel) = (shown("pair_pc.keychain"), shown("pair_pc.cancel").bounds);
        let n = &note.bounds;
        assert!(
            n.x + n.width <= cancel.x + 0.5,
            "the note ({n:?}) ends before Cancel ({cancel:?})"
        );
        assert!(n.height > 18. + 1., "on more than one line: {n:?}");
        assert_eq!(
            (buttons("pair_pc.cancel"), buttons("pair_pc.submit")),
            before,
            "the buttons are where they were"
        );
        crate::ui::testing::dialog_fits(cx, &["pair_pc.cancel", "pair_pc.submit"]);
    }

    /// A code as a PC makes one (`encode_pairing_code`), good for ten minutes from `now`. Invented values.
    fn code(now: i64) -> String {
        use protocol::remote::{
            LanEndpoint, PairingCode, RemoteKey, RemoteName, encode_pairing_code,
        };
        let expires = jiff::Timestamp::from_millisecond(now + 600_000)
            .expect("a time")
            .to_string();
        encode_pairing_code(&PairingCode {
            v: 2,
            relay: None,
            pairing_id: "8074dc6f-2eb2-4e53-84d5-6263dfe4c0a2".into(),
            host_id: "5b0e2c8e-6f1a-4c55-9a43-2f0d7b1e9c11".into(),
            host_name: RemoteName::new("Home PC").expect("a name"),
            host_key: RemoteKey::new(format!("AQ{}", "A".repeat(41))).expect("a key"),
            secret: RemoteKey::new(format!("Ag{}", "A".repeat(41))).expect("a secret"),
            lan: vec![LanEndpoint {
                host: "192.168.1.2".into(),
                port: 47101,
            }],
            expires,
        })
        .expect("a pairing code")
    }

    #[test]
    fn only_a_mac_says_the_keychain_is_waiting_and_only_after_a_second() {
        let second = Duration::from_secs(1);
        assert!(keychain_shows(true, Some(second)));
        assert!(keychain_shows(true, Some(Duration::from_secs(30))));
        assert!(!keychain_shows(true, Some(Duration::from_millis(999))));
        assert!(!keychain_shows(true, None));
        assert!(
            !keychain_shows(false, Some(Duration::from_secs(30))),
            "Credential Manager never waits on its owner"
        );
    }

    #[test]
    fn a_device_name_is_the_hosts_without_local_or_a_plain_one() {
        assert_eq!(device_name_from(Some("Studio-Mac.local")), "Studio-Mac");
        assert_eq!(device_name_from(Some("  Desk PC  ")), "Desk PC");
        let plain = if cfg!(windows) { "My PC" } else { "My Mac" };
        assert_eq!(device_name_from(None), plain);
        assert_eq!(device_name_from(Some(".local")), plain);
        assert_eq!(device_name_from(Some("bad\u{7}name")), plain);
        assert_eq!(device_name_from(Some(&"m".repeat(200))).chars().count(), 80);
        assert!(!default_device_name().is_empty());
    }

    #[test]
    fn the_form_says_what_is_wrong_before_anything_is_sent() {
        let now = jiff::Timestamp::now().as_millisecond();
        let good = code(now);
        assert_eq!(check(&good, "Studio Mac", now), Ok(()));
        assert_eq!(
            check(&format!("tjommie://pair#{good}"), "Studio Mac", now),
            Ok(())
        );
        assert_eq!(
            check("  ", "Studio Mac", now),
            Err((
                Field::Code,
                "Paste the pairing code from your PC.".to_owned()
            ))
        );
        assert_eq!(
            check("not a code", "Studio Mac", now),
            Err((
                Field::Code,
                "This pairing code is invalid or expired.".to_owned()
            ))
        );
        // A code that ran out.
        assert!(matches!(
            check(&good, "Studio Mac", now + 700_000),
            Err((Field::Code, _))
        ));
        for bad in ["", "   ", "tab\there", &"m".repeat(81)] {
            assert_eq!(
                check(&good, bad, now),
                Err((Field::Name, HostError::BadName.to_string())),
                "{bad:?}"
            );
        }
    }

    type Asked = Rc<RefCell<Vec<(String, String)>>>;

    /// A window with the pairing form, and a pairing that notes what it was asked and answers `answer`.
    fn form_window(
        cx: &mut gpui::TestAppContext,
        answer: Result<(), String>,
    ) -> (&mut gpui::VisualTestContext, Entity<PairForm>, Asked) {
        let asked: Asked = Rc::default();
        let noted = asked.clone();
        cx.update(|cx| {
            cx.set_global(Pairing {
                remote_only: true,
                device_name: "Studio Mac".into(),
                pair: Some(Rc::new(move |code, name| {
                    noted.borrow_mut().push((code, name));
                    Box::pin(std::future::ready(answer.clone()))
                })),
                forget: None,
            })
        });
        let made: Rc<RefCell<Option<Entity<PairForm>>>> = Rc::default();
        let keep = made.clone();
        let cx = test_window(cx, move |window, cx| {
            let form = keep
                .borrow_mut()
                .get_or_insert_with(|| cx.new(|cx| PairForm::new(None, window, cx)))
                .clone();
            form.into_any_element()
        });
        draw(cx);
        let form = made.borrow().clone().expect("the form");
        (cx, form, asked)
    }

    fn type_code(cx: &mut gpui::VisualTestContext, form: &Entity<PairForm>, value: String) {
        let field = cx.update(|_, cx| form.read(cx).code.clone());
        cx.update(|window, cx| field.update(cx, |field, cx| field.set_value(value, window, cx)));
        draw(cx);
    }

    #[gpui::test]
    fn offers_this_devices_name_and_says_why_a_bad_code_isnt_sent(cx: &mut gpui::TestAppContext) {
        let (cx, form, asked) = form_window(cx, Ok(()));
        let name = cx.update(|_, cx| form.read(cx).name.read(cx).value().to_string());
        assert_eq!(name, "Studio Mac");
        assert!(node("pair_pc.code").is_some() && node("pair_pc.name").is_some());
        type_code(cx, &form, "not a code".into());
        click(cx, "pair_pc.submit");
        assert_eq!(
            text("pair_pc.problem"),
            "This pairing code is invalid or expired."
        );
        assert!(asked.borrow().is_empty(), "nothing was sent");
    }

    #[gpui::test]
    fn sends_the_code_and_name_and_shows_why_the_pc_refused(cx: &mut gpui::TestAppContext) {
        let refusal = "Can't reach your PC. Check that it's awake with Tjommie open.";
        let (cx, form, asked) = form_window(cx, Err(refusal.to_owned()));
        let good = code(jiff::Timestamp::now().as_millisecond());
        type_code(cx, &form, format!("  {good} "));
        click(cx, "pair_pc.submit");
        draw(cx);
        assert_eq!(
            asked.borrow().as_slice(),
            [(good.clone(), "Studio Mac".to_owned())]
        );
        assert_eq!(text("pair_pc.problem"), refusal);
        assert!(!cx.update(|_, cx| form.read(cx).busy), "ready to try again");
    }

    #[gpui::test]
    fn a_pairing_that_works_uses_the_code_up(cx: &mut gpui::TestAppContext) {
        let (cx, form, asked) = form_window(cx, Ok(()));
        let good = code(jiff::Timestamp::now().as_millisecond());
        type_code(cx, &form, good);
        click(cx, "pair_pc.submit");
        draw(cx);
        assert_eq!(asked.borrow().len(), 1);
        assert!(node("pair_pc.problem").is_none());
        let left = cx.update(|_, cx| form.read(cx).code.read(cx).value().to_string());
        assert_eq!(left, "", "the used code is gone");
    }

    #[gpui::test]
    fn says_so_when_nothing_can_pair_yet(cx: &mut gpui::TestAppContext) {
        let (cx, form, _) = form_window(cx, Ok(()));
        cx.update(|_, cx| cx.set_global(Pairing::default()));
        type_code(cx, &form, code(jiff::Timestamp::now().as_millisecond()));
        click(cx, "pair_pc.submit");
        assert_eq!(text("pair_pc.problem"), NOT_READY);
    }

    /// "Pair with another PC…" and "Pair again": the same form in a dialog, which fits a small window and closes once the
    /// pairing works (the window then goes to that PC).
    #[gpui::test]
    fn the_dialog_pairs_and_closes_once_it_works(cx: &mut gpui::TestAppContext) {
        let asked: Asked = Rc::default();
        let noted = asked.clone();
        cx.update(|cx| {
            cx.set_global(Pairing {
                remote_only: false,
                device_name: "Desk PC".into(),
                pair: Some(Rc::new(move |code, name| {
                    noted.borrow_mut().push((code, name));
                    Box::pin(std::future::ready(Ok(())))
                })),
                forget: None,
            })
        });
        let cx = test_window(cx, |_, _| div().into_any_element());
        cx.update(open_dialog);
        draw(cx);
        assert_eq!(text("dialog.title"), "Pair with a PC");
        crate::ui::testing::dialog_fits(cx, &["pair_pc.cancel", "pair_pc.submit"]);
        let field = crate::test_driver::nodes()
            .into_iter()
            .find(|node| node.id == "pair_pc.code")
            .expect("the code field");
        assert!(field.focused, "the code has the keyboard");
        let code_text = code(jiff::Timestamp::now().as_millisecond());
        cx.simulate_input(&code_text);
        click(cx, "pair_pc.submit");
        draw(cx);
        assert_eq!(
            asked.borrow().as_slice(),
            [(code_text, "Desk PC".to_owned())]
        );
        assert!(
            !cx.update(|window, cx| window.has_active_dialog(cx)),
            "paired: the dialog closed"
        );
    }

    /// Where the test answers a forget that is waiting.
    type Answer = Rc<RefCell<Option<futures::channel::oneshot::Sender<Result<(), String>>>>>;

    /// Forget's dialog, with a forget that answers when the test says (`answer`): the ids it was asked for are noted.
    fn forget_window(
        cx: &mut gpui::TestAppContext,
    ) -> (
        &mut gpui::VisualTestContext,
        Rc<RefCell<Vec<String>>>,
        Answer,
    ) {
        let asked: Rc<RefCell<Vec<String>>> = Rc::default();
        let answer: Answer = Rc::default();
        let (noted, answering) = (asked.clone(), answer.clone());
        cx.update(|cx| {
            cx.set_global(Pairing {
                remote_only: true,
                forget: Some(Rc::new(move |id| {
                    noted.borrow_mut().push(id);
                    let (sender, receiver) = futures::channel::oneshot::channel();
                    *answering.borrow_mut() = Some(sender);
                    Box::pin(async move {
                        receiver
                            .await
                            .unwrap_or_else(|_| Err("no answer".to_owned()))
                    })
                })),
                ..Pairing::default()
            })
        });
        let cx = test_window(cx, |_, _| div().into_any_element());
        cx.update(|window, cx| {
            open_forget(
                "5b0e2c8e-6f1a-4c55-9a43-2f0d7b1e9c11".into(),
                "Home PC".into(),
                window,
                cx,
            )
        });
        draw(cx);
        (cx, asked, answer)
    }

    fn reply(cx: &mut gpui::VisualTestContext, answer: &Answer, forgotten: Result<(), String>) {
        let sender = answer.borrow_mut().take().expect("a forget waiting");
        let _ = sender.send(forgotten);
        draw(cx);
        draw(cx);
    }

    /// M1.7 review I2: a forget that fails (the Keychain refused) says why in its dialog, which stays; while it runs the
    /// dialog is busy.
    #[gpui::test]
    fn a_forget_that_fails_says_why_and_the_dialog_stays(cx: &mut gpui::TestAppContext) {
        let (cx, asked, answer) = forget_window(cx);
        assert_eq!(text("dialog.title"), "Forget Home PC?");
        assert!(asked.borrow().is_empty(), "asked first");
        click(cx, "dialog.confirm");
        assert_eq!(
            asked.borrow().as_slice(),
            ["5b0e2c8e-6f1a-4c55-9a43-2f0d7b1e9c11"]
        );
        assert_eq!(
            text("dialog.confirm"),
            "Forgetting\u{2026}, unavailable",
            "busy while it runs, and can't be pressed again"
        );
        reply(
            cx,
            &answer,
            Err("Device key storage is unavailable.".to_owned()),
        );
        assert!(
            cx.update(|window, cx| window.has_active_dialog(cx)),
            "the dialog stays"
        );
        assert_eq!(
            text("pair_pc.forget_problem"),
            "Device key storage is unavailable."
        );
        assert_eq!(text("dialog.confirm"), "Forget", "ready to try again");
    }

    #[gpui::test]
    fn a_forget_that_works_closes_its_dialog(cx: &mut gpui::TestAppContext) {
        let (cx, _, answer) = forget_window(cx);
        click(cx, "dialog.confirm");
        assert!(
            cx.update(|window, cx| window.has_active_dialog(cx)),
            "open while it runs"
        );
        reply(cx, &answer, Ok(()));
        assert!(!cx.update(|window, cx| window.has_active_dialog(cx)));
        assert!(node("pair_pc.forget_problem").is_none());
    }
}
