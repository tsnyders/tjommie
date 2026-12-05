//! The Mac's lock (macOS plan M3): Tjommie asks for Touch ID, or the Mac's password, when it opens and again after the
//! owner steps away (the Mac or its screens sleep, or another user takes over). Until then the window shows only the lock.
//! The daemon and its agents keep working while it is locked, and paired devices are not affected: it guards this window.

use gpui::{
    AnyElement, App, BorrowAppContext as _, Global, IntoElement as _, ParentElement as _, Role,
    StatefulInteractiveElement as _, Styled as _, Window, div,
};

#[cfg(target_os = "macos")]
use gpui_kit::component::WindowExt as _;

use crate::semantic::SemanticExt as _;
use crate::ui::primitives::button::{Pill, PillVariant};
use crate::ui::style::{TypeExt as _, hsla, palette, r, theme};

const REASON: &str = "unlock Tjommie";

#[derive(Default)]
struct Lock {
    locked: bool,
    asking: bool,
    /// How many times the window has locked: an answer to an earlier ask never undoes a later lock.
    locks: u64,
    #[cfg(target_os = "macos")]
    _away: Option<desktop_host::shell::unlock::Watcher>,
}

impl Global for Lock {}

impl Lock {
    /// The owner stepped away: lock, and outdate any answer still on its way.
    fn lock(&mut self) {
        self.locked = true;
        self.locks += 1;
    }

    /// macOS answered the ask made at lock number `asked`: it unlocks only a confirmed owner of the current lock.
    fn answered(&mut self, asked: u64, confirmed: bool) {
        self.asking = false;
        if confirmed && asked == self.locks {
            self.locked = false;
        }
    }
}

/// Whether the window shows only the lock.
pub fn locked(cx: &App) -> bool {
    cx.try_global::<Lock>().is_some_and(|lock| lock.locked)
}

/// Locks the window now and asks at once, and locks it again whenever the owner steps away. A Mac only.
#[cfg(target_os = "macos")]
pub fn start(cx: &mut App) {
    use futures::StreamExt as _;
    let (away, mut aways) = futures::channel::mpsc::unbounded::<()>();
    let watcher = desktop_host::shell::unlock::watch_away(move || {
        let _ = away.unbounded_send(());
    });
    cx.set_global(Lock {
        locked: true,
        _away: Some(watcher),
        ..Lock::default()
    });
    cx.spawn(async move |cx| {
        crate::guard::guarded_async("lock when the owner steps away", async move {
            while aways.next().await.is_some() {
                cx.update(|cx| {
                    cx.update_global::<Lock, _>(|lock, _| lock.lock());
                    // An open dialog or sheet draws above the lock: it closes now, not at the next frame.
                    for handle in cx.windows() {
                        let _ = handle.update(cx, |_, window, cx| {
                            window.close_all_dialogs(cx);
                            window.close_sheet(cx);
                        });
                    }
                    cx.refresh_windows();
                });
            }
        })
        .await;
    })
    .detach();
    ask(cx);
}

/// Asks macOS for the owner, once at a time; a confirmed owner unlocks the window.
fn ask(cx: &mut App) {
    #[cfg(target_os = "macos")]
    {
        if !cx
            .try_global::<Lock>()
            .is_some_and(|lock| lock.locked && !lock.asking)
        {
            return;
        }
        let asked = cx.update_global::<Lock, _>(|lock, _| {
            lock.asking = true;
            lock.locks
        });
        let (answer, answered) = futures::channel::oneshot::channel();
        desktop_host::shell::unlock::ask(REASON, move |confirmed| {
            let _ = answer.send(confirmed);
        });
        cx.spawn(async move |cx| {
            crate::guard::guarded_async("unlock Tjommie", async move {
                let confirmed = answered.await.unwrap_or(false);
                cx.update(|cx| {
                    cx.update_global::<Lock, _>(|lock, _| lock.answered(asked, confirmed));
                    cx.refresh_windows();
                });
            })
            .await;
        })
        .detach();
    }
    #[cfg(not(target_os = "macos"))]
    let _ = cx;
}

/// What the locked window shows: what happened, that the agents carry on, and Unlock.
pub fn screen(_window: &mut Window, cx: &mut App) -> AnyElement {
    let theme = theme(cx);
    let colors = palette(cx);
    let asking = cx.try_global::<Lock>().is_some_and(|lock| lock.asking);
    div()
        .semantic("unlock", Role::Group)
        .aria_label("Tjommie is locked")
        .size_full()
        .flex()
        .flex_col()
        .items_center()
        .justify_center()
        .gap(r(theme.space.s12))
        .p(r(theme.space.s24))
        .child(
            div()
                .type_style(&theme.typography.desktop.display_s)
                .text_color(hsla(colors.text.primary))
                .child("Tjommie is locked"),
        )
        .child(
            div()
                .max_w(r(360.))
                .text_center()
                .type_style(&theme.typography.desktop.small)
                .text_color(hsla(colors.text.secondary))
                .child("Unlock with Touch ID or your Mac's password. Your agents keep working while it's locked."),
        )
        .child(
            Pill::new("unlock.button", if asking { "Waiting for macOS…" } else { "Unlock" })
                .variant(PillVariant::Primary)
                .disabled(asking)
                .on_press(|_, cx| ask(cx)),
        )
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use gpui::TestAppContext;

    use super::Lock;
    use crate::model::testing::FakeRpc;
    use crate::ui::shell::route::Route;
    use crate::ui::testing::{app, draw, node, state, text};

    /// An answer unlocks only the lock it was asked for: the owner stepping away while macOS asks keeps it locked.
    #[test]
    fn a_late_answer_never_undoes_a_later_lock() {
        let mut lock = Lock {
            locked: true,
            ..Lock::default()
        };
        lock.asking = true;
        let asked = lock.locks;
        lock.lock();
        lock.answered(asked, true);
        assert!(
            lock.locked && !lock.asking,
            "stepped away while asking: still locked"
        );
        lock.answered(lock.locks, false);
        assert!(lock.locked, "a cancelled ask keeps it locked");
        lock.answered(lock.locks, true);
        assert!(!lock.locked, "the owner, for the current lock");
    }

    /// A locked window shows the lock and nothing of the chats, not even the sidebar; unlocked, the app is back.
    #[gpui::test]
    fn a_locked_window_shows_only_the_lock(cx: &mut TestAppContext) {
        let (cx, _) = app(
            cx,
            Route::Projects,
            state(vec![], vec![], vec![]),
            FakeRpc::new(),
        );
        assert!(node("unlock").is_none());
        assert!(node("sidebar.wordmark").is_some());
        cx.update(|_, cx| {
            cx.set_global(Lock {
                locked: true,
                ..Lock::default()
            })
        });
        draw(cx);
        assert_eq!(text("unlock.button"), "Unlock");
        assert!(node("sidebar.wordmark").is_none(), "the sidebar is hidden");
        assert!(node("screen.projects").is_none(), "the page is hidden");
        // A dialog opened before the lock, or by a shortcut while locked, draws above the shell: it closes.
        cx.update(|window, cx| {
            crate::ui::primitives::dialog::open_dialog(window, cx, |dialog, _, cx| {
                dialog.title(crate::ui::primitives::dialog::title("Delete?", cx))
            })
        });
        draw(cx);
        draw(cx);
        assert!(
            !cx.update(gpui_kit::component::WindowExt::has_active_dialog),
            "no dialog over the lock"
        );
        cx.update(|_, cx| cx.set_global(Lock::default()));
        draw(cx);
        assert!(node("unlock").is_none());
        assert!(node("sidebar.wordmark").is_some());
    }
}
