//! The desktop's side of the browser helper (plan B1 §3): starts it with a socket pair on fd 3, numbers requests and
//! matches replies, and hands the helper's events to one listener on the UI thread. When the helper dies the client
//! fails every waiting request with [`RESTARTED`], starts it again after 1 s, then 2 s, and tells the listener so it
//! can reopen its pages; a third crash within a minute stops it for good ([`Client::stopped`]).

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::io;
use std::os::fd::AsRawFd as _;
use std::os::unix::net::UnixStream;
use std::os::unix::process::CommandExt as _;
use std::path::{Path, PathBuf};
use std::process::{Child, Stdio};
use std::rc::Rc;
use std::time::{Duration, Instant};

use futures::channel::oneshot;
use futures::future::LocalBoxFuture;

use super::wire::{
    self, Frame, FromHelper, Request, SpiReport, ToHelper, WIRE_VERSION, read_frame,
};

/// What a request waiting on a dead helper gets.
pub const RESTARTED: &str = "browser restarted, try again";
/// The helper's path when it is not beside the desktop's executable (like `TJOMMIE_DAEMON_EXE`).
pub const EXE_ENV: &str = "TJOMMIE_BROWSER_HELPER_EXE";
pub const EXE_NAME: &str = "tjommie-browser-helper";
/// The helper's own app inside the Mac app (`installer/macos/bundle-app.sh --browser-helper`): `LSUIElement`, so it
/// never shows in the Dock, and its own bundle id, so WebKit keeps its stores apart from the app's.
pub const BUNDLE: &str = "Tjommie Browser.app";
/// Crashes within this window count towards the stop.
const CRASH_WINDOW: Duration = Duration::from_secs(60);
/// The crash that stops the helper for good.
const CRASH_LIMIT: usize = 3;
/// How long the helper has to answer `Hello`.
const HELLO_WAIT: Duration = Duration::from_secs(15);
/// How long a `Shutdown` may take before the helper is killed.
const SHUTDOWN_WAIT: Duration = Duration::from_secs(3);

/// The wait before restart number `crashes` (1-based) within [`CRASH_WINDOW`]: 1 s, 2 s, 4 s.
pub fn backoff(crashes: usize) -> Duration {
    let step = u32::try_from(crashes.saturating_sub(1))
        .unwrap_or(u32::MAX)
        .min(2);
    Duration::from_secs(1 << step)
}

/// Records a crash at `now` and returns how many fell within [`CRASH_WINDOW`] (older ones are dropped).
pub fn count_crash(earlier: &mut Vec<Instant>, now: Instant) -> usize {
    earlier.retain(|at| now.saturating_duration_since(*at) < CRASH_WINDOW);
    earlier.push(now);
    earlier.len()
}

/// A request's answer: JSON text, or the bytes of a bulk frame.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Answer {
    Text(String),
    Bytes(Vec<u8>),
}

impl Answer {
    pub fn text(self) -> Result<String, String> {
        match self {
            Self::Text(text) => Ok(text),
            Self::Bytes(_) => Err("the browser sent bytes where text was due".to_owned()),
        }
    }

    pub fn bytes(self) -> Result<Vec<u8>, String> {
        match self {
            Self::Bytes(bytes) => Ok(bytes),
            Self::Text(_) => Err("the browser sent text where a picture was due".to_owned()),
        }
    }
}

/// What the client tells its listener.
#[derive(Debug, Clone, PartialEq)]
pub enum Event {
    /// One of the helper's own events (`CdpEvent`, `NewDocument`, `Navigated`, `PageCrashed`).
    Helper(FromHelper),
    /// A new helper is up after a crash or a recycle: every page is gone and must be reopened.
    Restarted,
    /// The helper crashed too often and stays down; the text says so.
    Stopped(String),
}

/// What the desktop gives the client: where things run and how time passes, as with the engine's own config.
pub struct Setup {
    pub exe: PathBuf,
    pub sleep: Rc<dyn Fn(Duration) -> LocalBoxFuture<'static, ()>>,
    pub clock: Rc<dyn Fn() -> Instant>,
    pub spawn: Rc<dyn Fn(LocalBoxFuture<'static, ()>)>,
    /// The data stores still in use, asked at every start (the helper removes the others).
    pub live_stores: Rc<dyn Fn() -> Vec<String>>,
}

/// Where the helper is by default: in the app's `Contents/Helpers` when the app is bundled, else beside the running
/// executable (a run from source).
pub fn default_exe() -> io::Result<PathBuf> {
    if let Some(path) = std::env::var_os(EXE_ENV) {
        return Ok(PathBuf::from(path));
    }
    let current = std::env::current_exe()?;
    let bundled = bundled_exe(&current);
    if bundled.is_file() {
        return Ok(bundled);
    }
    Ok(current.with_file_name(EXE_NAME))
}

/// The bundled helper for an app executable at `<app>/Contents/MacOS/<exe>`:
/// `<app>/Contents/Helpers/Tjommie Browser.app/Contents/MacOS/tjommie-browser-helper`.
pub fn bundled_exe(current: &Path) -> PathBuf {
    let macos = current.parent().unwrap_or(current);
    macos
        .parent()
        .unwrap_or(macos)
        .join("Helpers")
        .join(BUNDLE)
        .join("Contents")
        .join("MacOS")
        .join(EXE_NAME)
}

enum Incoming {
    Message(FromHelper),
    Bulk { id: u64, data: Vec<u8> },
    Closed,
}

/// One running helper.
struct Conn {
    out: RefCell<UnixStream>,
    child: RefCell<Child>,
    pending: RefCell<HashMap<u64, oneshot::Sender<Result<Answer, String>>>>,
    hello: RefCell<Option<oneshot::Sender<SpiReport>>>,
    /// Set by `shutdown`: the helper's end is expected and starts nothing.
    leaving: Cell<bool>,
}

/// The engine's handler for the helper's events.
type Listener = Rc<dyn Fn(Event)>;

pub struct Client {
    setup: Setup,
    conn: RefCell<Option<Rc<Conn>>>,
    starting: Cell<bool>,
    next_id: Cell<u64>,
    crashes: RefCell<Vec<Instant>>,
    stopped: RefCell<Option<String>>,
    spi: Cell<Option<SpiReport>>,
    listener: RefCell<Option<Listener>>,
}

impl Client {
    pub fn new(setup: Setup) -> Rc<Self> {
        Rc::new(Self {
            setup,
            conn: RefCell::new(None),
            starting: Cell::new(false),
            next_id: Cell::new(1),
            crashes: RefCell::new(Vec::new()),
            stopped: RefCell::new(None),
            spi: Cell::new(None),
            listener: RefCell::new(None),
        })
    }

    /// The one listener for the helper's events (the engine).
    pub fn listen(&self, listener: Listener) {
        *self.listener.borrow_mut() = Some(listener);
    }

    /// The start-up SPI check of the running helper, once it said hello.
    pub fn spi(&self) -> Option<SpiReport> {
        self.spi.get()
    }

    /// Why the helper stays down, after too many crashes.
    pub fn stopped(&self) -> Option<String> {
        self.stopped.borrow().clone()
    }

    /// Whether a helper is running.
    pub fn running(&self) -> bool {
        self.conn.borrow().is_some()
    }

    /// Whether a request to the running helper still waits for its answer.
    pub fn busy(&self) -> bool {
        self.conn
            .borrow()
            .as_ref()
            .is_some_and(|conn| !conn.pending.borrow().is_empty())
    }

    /// The helper's process id, while it runs.
    pub fn pid(&self) -> Option<u32> {
        self.conn
            .borrow()
            .as_ref()
            .map(|conn| conn.child.borrow().id())
    }

    fn tell(&self, event: Event) {
        let listener = self.listener.borrow().clone();
        if let Some(listener) = listener {
            listener(event);
        }
    }

    /// Sends one request, starting the helper first if it is not running.
    pub async fn request(self: &Rc<Self>, body: ToHelper) -> Result<Answer, String> {
        let conn = self.connection().await?;
        let id = self.next_id.get();
        self.next_id.set(id + 1);
        let (sender, receiver) = oneshot::channel();
        conn.pending.borrow_mut().insert(id, sender);
        let written = wire::write_control(&mut *conn.out.borrow_mut(), &Request { id, body });
        if let Err(error) = written {
            conn.pending.borrow_mut().remove(&id);
            return Err(format!("could not reach the browser: {error}"));
        }
        receiver.await.unwrap_or_else(|_| Err(RESTARTED.to_owned()))
    }

    /// The running helper, started if need be. Callers that arrive while it starts wait for that start.
    async fn connection(self: &Rc<Self>) -> Result<Rc<Conn>, String> {
        loop {
            if let Some(why) = self.stopped() {
                return Err(why);
            }
            if let Some(conn) = self.conn.borrow().clone() {
                return Ok(conn);
            }
            if !self.starting.get() {
                break;
            }
            (self.setup.sleep)(Duration::from_millis(20)).await;
        }
        self.starting.set(true);
        let started = self.launch().await;
        self.starting.set(false);
        started
    }

    async fn launch(self: &Rc<Self>) -> Result<Rc<Conn>, String> {
        let (ours, theirs) = UnixStream::pair()
            .map_err(|error| format!("could not make the browser's socket: {error}"))?;
        let theirs_fd = theirs.as_raw_fd();
        let mut command = crate::spawn::command(&self.setup.exe);
        command
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::inherit());
        // SAFETY: the closure runs in the forked child before exec and only calls async-signal-safe dup2 and fcntl.
        unsafe {
            command.pre_exec(move || {
                if theirs_fd == 3 {
                    if libc::fcntl(3, libc::F_SETFD, 0) < 0 {
                        return Err(io::Error::last_os_error());
                    }
                } else if libc::dup2(theirs_fd, 3) < 0 {
                    return Err(io::Error::last_os_error());
                }
                Ok(())
            });
        }
        let child = command.spawn().map_err(|error| {
            format!(
                "could not start the browser helper {}: {error}",
                self.setup.exe.display()
            )
        })?;
        drop(theirs);
        let input = ours
            .try_clone()
            .map_err(|error| format!("could not read the browser's socket: {error}"))?;
        let (hello, hello_reply) = oneshot::channel();
        let conn = Rc::new(Conn {
            out: RefCell::new(ours),
            child: RefCell::new(child),
            pending: RefCell::new(HashMap::new()),
            hello: RefCell::new(Some(hello)),
            leaving: Cell::new(false),
        });
        let incoming = read_incoming(input);
        let pump = self.clone().pump(conn.clone(), incoming);
        (self.setup.spawn)(pump);
        let greeting = ToHelper::Hello {
            wire_version: WIRE_VERSION,
            live_stores: (self.setup.live_stores)(),
        };
        let sent = wire::write_control(
            &mut *conn.out.borrow_mut(),
            &Request {
                id: 0,
                body: greeting,
            },
        );
        let answered = match sent {
            Ok(()) => {
                let timeout = (self.setup.sleep)(HELLO_WAIT);
                match futures::future::select(hello_reply, timeout).await {
                    futures::future::Either::Left((Ok(spi), _)) => Some(spi),
                    _ => None,
                }
            }
            Err(_) => None,
        };
        let Some(spi) = answered else {
            conn.leaving.set(true);
            let _ = conn.child.borrow_mut().kill();
            return Err("the browser helper did not start".to_owned());
        };
        self.spi.set(Some(spi));
        *self.conn.borrow_mut() = Some(conn.clone());
        Ok(conn)
    }

    /// Routes the helper's messages until it ends, then restarts it unless that end was asked for.
    /// Boxed: a restart starts the next pump from inside this one's future.
    fn pump(
        self: Rc<Self>,
        conn: Rc<Conn>,
        incoming: async_channel::Receiver<Incoming>,
    ) -> LocalBoxFuture<'static, ()> {
        Box::pin(async move {
            while let Ok(message) = incoming.recv().await {
                match message {
                    Incoming::Message(FromHelper::HelloReply {
                        wire_version, spi, ..
                    }) => {
                        if wire_version == WIRE_VERSION
                            && let Some(hello) = conn.hello.borrow_mut().take()
                        {
                            let _ = hello.send(spi);
                        }
                    }
                    Incoming::Message(FromHelper::Reply { id, result }) => {
                        if let Some(sender) = conn.pending.borrow_mut().remove(&id) {
                            let _ = sender.send(result.map(Answer::Text));
                        }
                    }
                    Incoming::Bulk { id, data } => {
                        if let Some(sender) = conn.pending.borrow_mut().remove(&id) {
                            let _ = sender.send(Ok(Answer::Bytes(data)));
                        }
                    }
                    Incoming::Message(event) => self.tell(Event::Helper(event)),
                    Incoming::Closed => break,
                }
            }
            self.ended(&conn).await;
        })
    }

    async fn ended(self: &Rc<Self>, conn: &Rc<Conn>) {
        let current = self
            .conn
            .borrow()
            .as_ref()
            .is_some_and(|running| Rc::ptr_eq(running, conn));
        if current {
            *self.conn.borrow_mut() = None;
        }
        for (_, sender) in conn.pending.borrow_mut().drain() {
            let _ = sender.send(Err(RESTARTED.to_owned()));
        }
        reap(conn);
        if conn.leaving.get() || !current {
            return;
        }
        let now = (self.setup.clock)();
        let crashes = count_crash(&mut self.crashes.borrow_mut(), now);
        if crashes >= CRASH_LIMIT {
            let why = format!(
                "The browser crashed {crashes} times within a minute and stays off until Tjommie restarts."
            );
            *self.stopped.borrow_mut() = Some(why.clone());
            self.tell(Event::Stopped(why));
            return;
        }
        log::warn!("the browser helper ended; starting it again (crash {crashes})");
        (self.setup.sleep)(backoff(crashes)).await;
        match self.connection().await {
            Ok(_) => self.tell(Event::Restarted),
            Err(error) => log::error!("the browser helper did not come back: {error}"),
        }
    }

    /// Asks the helper to quit and waits up to 3 s before killing it. Nothing restarts it until the next request.
    pub async fn shutdown(self: &Rc<Self>) {
        let Some(conn) = self.conn.borrow_mut().take() else {
            return;
        };
        conn.leaving.set(true);
        let id = self.next_id.get();
        self.next_id.set(id + 1);
        let sent = wire::write_control(
            &mut *conn.out.borrow_mut(),
            &Request {
                id,
                body: ToHelper::Shutdown,
            },
        );
        if sent.is_ok() {
            let deadline = (self.setup.clock)() + SHUTDOWN_WAIT;
            while (self.setup.clock)() < deadline {
                if matches!(conn.child.borrow_mut().try_wait(), Ok(Some(_))) {
                    return;
                }
                (self.setup.sleep)(Duration::from_millis(50)).await;
            }
        }
        reap(&conn);
    }

    /// Replaces the helper with a fresh one (plan B1 recycle rule: closed pages left their processes behind). The
    /// listener hears `Restarted` and reopens its pages.
    pub async fn recycle(self: &Rc<Self>) -> Result<(), String> {
        self.shutdown().await;
        self.connection().await?;
        self.tell(Event::Restarted);
        Ok(())
    }
}

/// Kills the helper if it still runs and collects its exit, so no zombie stays.
fn reap(conn: &Conn) {
    let mut child = conn.child.borrow_mut();
    if !matches!(child.try_wait(), Ok(Some(_))) {
        let _ = child.kill();
        let _ = child.wait();
    }
}

/// A thread that decodes the helper's frames into the pump's channel; the last message is always `Closed`.
fn read_incoming(mut input: UnixStream) -> async_channel::Receiver<Incoming> {
    let (sender, receiver) = async_channel::unbounded();
    std::thread::spawn(move || {
        loop {
            let message = match read_frame(&mut input) {
                Ok(Some(Frame::Control(body))) => match wire::decode::<FromHelper>(&body) {
                    Ok(message) => Incoming::Message(message),
                    Err(error) => {
                        log::error!("the browser helper sent an unreadable message: {error}");
                        Incoming::Closed
                    }
                },
                Ok(Some(Frame::Bulk { header, data })) => Incoming::Bulk {
                    id: header.id,
                    data,
                },
                Ok(None) | Err(_) => Incoming::Closed,
            };
            let closed = matches!(message, Incoming::Closed);
            if sender.send_blocking(message).is_err() || closed {
                break;
            }
        }
    });
    receiver
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn backoff_doubles_from_one_second_to_four() {
        assert_eq!(backoff(1), Duration::from_secs(1));
        assert_eq!(backoff(2), Duration::from_secs(2));
        assert_eq!(backoff(3), Duration::from_secs(4));
        assert_eq!(backoff(9), Duration::from_secs(4));
    }

    #[test]
    fn only_crashes_within_a_minute_count() {
        let start = Instant::now();
        let mut crashes = Vec::new();
        assert_eq!(count_crash(&mut crashes, start), 1);
        assert_eq!(
            count_crash(&mut crashes, start + Duration::from_secs(30)),
            2
        );
        assert_eq!(
            count_crash(&mut crashes, start + Duration::from_secs(70)),
            2
        );
        assert_eq!(
            count_crash(&mut crashes, start + Duration::from_secs(80)),
            3
        );
    }

    #[test]
    fn the_bundled_helper_is_in_the_apps_helpers_folder() {
        assert_eq!(
            bundled_exe(Path::new(
                "/Applications/Tjommie.app/Contents/MacOS/Tjommie"
            )),
            PathBuf::from(
                "/Applications/Tjommie.app/Contents/Helpers/Tjommie Browser.app/Contents/MacOS/tjommie-browser-helper"
            )
        );
    }

    #[test]
    fn answers_refuse_the_wrong_kind() {
        assert_eq!(Answer::Text("{}".into()).text().unwrap(), "{}");
        assert!(Answer::Text("{}".into()).bytes().is_err());
        assert_eq!(Answer::Bytes(vec![1]).bytes().unwrap(), vec![1]);
        assert!(Answer::Bytes(vec![1]).text().is_err());
    }
}
