//! The helper's single-threaded runtime: AppKit owns the main thread, so every WebKit call and every task runs there.
//! Tasks are futures on a `LocalPool` that the event loop in `helper_main` drives between AppKit events; timers are a
//! list the loop fires. Output to the desktop is written from this thread only.

use std::cell::{Cell, RefCell};
use std::future::Future;
use std::os::unix::net::UnixStream;
use std::pin::Pin;
use std::task::{Context, Poll, Waker};
use std::time::{Duration, Instant};

use futures::channel::oneshot;
use futures::executor::LocalSpawner;
use futures::task::LocalSpawnExt as _;

use super::wire::{self, BulkHeader, FromHelper};

thread_local! {
    static TIMERS: RefCell<Vec<(Instant, Waker)>> = const { RefCell::new(Vec::new()) };
    static SPAWNER: RefCell<Option<LocalSpawner>> = const { RefCell::new(None) };
    static INFLIGHT: Cell<usize> = const { Cell::new(0) };
    static OUT: RefCell<Option<UnixStream>> = const { RefCell::new(None) };
    static QUIT: Cell<bool> = const { Cell::new(false) };
}

pub(super) fn set_spawner(spawner: LocalSpawner) {
    SPAWNER.set(Some(spawner));
}

pub(super) fn set_out(out: UnixStream) {
    OUT.set(Some(out));
}

/// Runs `task` on the main thread's pool.
pub(super) fn spawn(task: impl Future<Output = ()> + 'static) {
    INFLIGHT.set(INFLIGHT.get() + 1);
    let counted = async move {
        task.await;
        INFLIGHT.set(INFLIGHT.get().saturating_sub(1));
    };
    SPAWNER.with_borrow(|spawner| {
        if let Some(spawner) = spawner
            && spawner.spawn_local(counted).is_err()
        {
            INFLIGHT.set(INFLIGHT.get().saturating_sub(1));
        }
    });
}

/// Whether a task is waiting on WebKit (the loop then polls AppKit more often).
pub(super) fn busy() -> bool {
    INFLIGHT.get() > 0
}

pub(super) fn quit() {
    QUIT.set(true);
}

pub(super) fn quitting() -> bool {
    QUIT.get()
}

/// A timer the event loop fires.
pub(super) struct Sleep {
    until: Instant,
}

impl Future for Sleep {
    type Output = ();

    fn poll(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<()> {
        if Instant::now() >= self.until {
            return Poll::Ready(());
        }
        let entry = (self.until, cx.waker().clone());
        TIMERS.with_borrow_mut(|timers| timers.push(entry));
        Poll::Pending
    }
}

pub(super) fn sleep(duration: Duration) -> Sleep {
    Sleep {
        until: Instant::now() + duration,
    }
}

/// Wakes every timer that is due; returns when the next one is.
pub(super) fn fire_timers() -> Option<Instant> {
    let now = Instant::now();
    let due: Vec<Waker> = TIMERS.with_borrow_mut(|timers| {
        let (due, later): (Vec<_>, Vec<_>) = timers.drain(..).partition(|(at, _)| *at <= now);
        *timers = later;
        due.into_iter().map(|(_, waker)| waker).collect()
    });
    for waker in due {
        waker.wake();
    }
    TIMERS.with_borrow(|timers| timers.iter().map(|(at, _)| *at).min())
}

/// A completion handler for a WebKit block (which may be called more than once in theory) and the receiver of its
/// first value.
pub(super) fn completion<T: 'static>() -> (impl Fn(T) + 'static, oneshot::Receiver<T>) {
    let (sender, receiver) = oneshot::channel();
    let sender = RefCell::new(Some(sender));
    let handler = move |value: T| {
        if let Some(sender) = sender.borrow_mut().take() {
            let _ = sender.send(value);
        }
    };
    (handler, receiver)
}

/// Sends one message to the desktop. A broken socket means the desktop is gone: the helper quits.
pub(super) fn emit(message: &FromHelper) {
    let sent = OUT.with_borrow_mut(|out| {
        out.as_mut()
            .is_some_and(|out| wire::write_control(out, message).is_ok())
    });
    if !sent {
        quit();
    }
}

pub(super) fn reply(id: u64, result: Result<String, String>) {
    emit(&FromHelper::Reply { id, result });
}

pub(super) fn emit_bulk(id: u64, data: &[u8]) {
    let sent = OUT.with_borrow_mut(|out| {
        out.as_mut()
            .is_some_and(|out| wire::write_bulk(out, &BulkHeader { id }, data).is_ok())
    });
    if !sent {
        quit();
    }
}

/// `work`'s output, or `None` once `limit` passes first.
pub(super) async fn within<T>(limit: Duration, work: impl Future<Output = T>) -> Option<T> {
    let work = std::pin::pin!(work);
    match futures::future::select(work, sleep(limit)).await {
        futures::future::Either::Left((value, _)) => Some(value),
        futures::future::Either::Right(_) => None,
    }
}
