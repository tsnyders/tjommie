//! The Mac engine's browser (0.9.0 plan B4): each bot's pages live in that bot's own Google Chrome, driven over
//! `--remote-debugging-pipe` ([`super::pipe`], [`super::launch`]). It answers the engine's requests
//! ([`Request`]) and tells it what its pages do ([`PageEvent`]). The tools' DevTools calls go straight through.
//!
//! Pipe calls block, so each runs on a short-lived thread and the UI thread awaits its answer; a Chrome is closed on a
//! thread too (closing waits up to 5 s). Each Chrome's events come through a thread into a UI task.

use std::cell::{Cell, RefCell};
use std::collections::{HashMap, VecDeque};
use std::path::{Path, PathBuf};
use std::rc::{Rc, Weak};
use std::sync::Arc;
use std::sync::mpsc::Receiver;
use std::time::{Duration, Instant};

use base64::Engine as _;
use futures::channel::oneshot;
use futures::future::{Either, LocalBoxFuture, select};
use serde_json::{Value, json};

use super::launch::{self, Chrome};
use super::pipe::PipeEvent;
use super::wire::{Answer, Event, Nav, PageEvent, Request};
use crate::browser::downloads;

/// How long a navigation may take before `navigate` answers with the page's loading state. Real sites never stop
/// loading (ads, trackers, long polls), so a navigation finishes on the load event, or [`LOAD_GRACE`] after the
/// document is parsed; this bound leaves the tool time to snapshot the page within its 30 seconds.
const NAVIGATION_WAIT: Duration = Duration::from_secs(15);
/// How long a parsed document's late load event is waited for before the page counts as loaded.
const LOAD_GRACE: Duration = Duration::from_secs(3);
/// How long a page that stopped loading is given to say its title (a dialog holds the page's scripts).
const TITLE_WAIT: Duration = Duration::from_secs(2);
/// Chrome exits within this window count towards the stop.
const CRASH_WINDOW: Duration = Duration::from_secs(60);
/// More exits than this within [`CRASH_WINDOW`], and the backend stays down.
const CRASH_LIMIT: usize = 3;
/// A snapshot reads at most this many frames, this many deep, giving each this long to answer, and all of them this
/// long together (inside the tools' 10 seconds for one call). Of a page's frames (a page of ads has many) it looks at
/// this many.
const FRAME_LIMIT: usize = 8;
const FRAME_DEPTH: u32 = 3;
const FRAME_WAIT: Duration = Duration::from_millis(1500);
const FRAMES_WAIT: Duration = Duration::from_secs(6);
const FRAME_CANDIDATES: usize = 32;
/// Node ids made up for the nodes of frames in other processes start here, above any id Chrome gives.
const FRAMED_ID: u64 = 1 << 40;
/// A ref to a node of a frame that is gone, or of another snapshot.
const STALE: &str = "This element ref is stale or belongs to another tab. Take a fresh snapshot.";
/// Run on an `<iframe>` with a point `x`, `y` of its frame: the same point in the `<iframe>`'s own viewport (its
/// content box's corner added), and whether something else is on top of the `<iframe>` there. An `<iframe>` out of
/// sight is scrolled into view first.
const OWNER_POINT: &str = r#"function(x, y) {
  const at = () => {
    const box = this.getBoundingClientRect(), style = getComputedStyle(this);
    return {x: box.left + this.clientLeft + parseFloat(style.paddingLeft) + x, y: box.top + this.clientTop + parseFloat(style.paddingTop) + y};
  };
  let point = at();
  if (point.x < 0 || point.y < 0 || point.x >= innerWidth || point.y >= innerHeight) { this.scrollIntoView({block: 'center', inline: 'center'}); point = at(); }
  let hit = document.elementFromPoint(point.x, point.y);
  while (hit && hit.shadowRoot) { const inner = hit.shadowRoot.elementFromPoint(point.x, point.y); if (!inner || inner === hit) break; hit = inner; }
  if (hit === this) return {x: point.x, y: point.y, covered: false};
  const by = hit ? hit.localName + (hit.id ? '#' + hit.id : '') : 'the edge of the window';
  return {x: point.x, y: point.y, covered: true, by};
}"#;

type Listener = Rc<dyn Fn(Event)>;

/// What the engine gives the backend.
pub struct Setup {
    /// The Chrome executable (`own::executable`).
    pub chrome: PathBuf,
    /// The folder `browser-profiles` goes in (one Chrome profile per bot).
    pub data_root: PathBuf,
    pub sleep: Rc<dyn Fn(Duration) -> LocalBoxFuture<'static, ()>>,
    pub clock: Rc<dyn Fn() -> Instant>,
    pub spawn: Rc<dyn Fn(LocalBoxFuture<'static, ()>)>,
}

/// One bot's running Chrome.
struct Running {
    chrome: Arc<Chrome>,
    generation: u64,
    /// Chrome's own first tab, taken by the bot's first page.
    spare: Option<String>,
    router: Router,
}

pub struct Chromes {
    weak: Weak<Self>,
    setup: Setup,
    bots: RefCell<HashMap<String, Running>>,
    /// Page id → bot id.
    pages: RefCell<HashMap<String, String>>,
    /// Navigations waiting for their page to stop loading.
    waiters: RefCell<HashMap<String, Vec<oneshot::Sender<()>>>>,
    listener: RefCell<Option<Listener>>,
    generation: Cell<u64>,
    crashes: RefCell<Vec<Instant>>,
    stopped: RefCell<Option<String>>,
    /// One Chrome starts at a time, so two pages of a new bot never start two.
    launching: tokio::sync::Mutex<()>,
}

/// Records an exit at `now` and answers how many fell within [`CRASH_WINDOW`] (older ones are dropped).
fn count_crash(earlier: &mut Vec<Instant>, now: Instant) -> usize {
    earlier.retain(|at| now.saturating_duration_since(*at) < CRASH_WINDOW);
    earlier.push(now);
    earlier.len()
}

/// A page's picture is a PNG or a JPEG.
fn picture_format(format: Option<&str>) -> Result<(), String> {
    match format {
        None | Some("png" | "jpeg") => Ok(()),
        Some(_) => {
            Err("WebP screenshots are not available on this Mac; use png or jpeg".to_owned())
        }
    }
}

/// Runs blocking work on a thread of its own and awaits its result.
pub(crate) async fn off_thread<T: Send + 'static>(
    work: impl FnOnce() -> T + Send + 'static,
) -> Result<T, String> {
    let (sender, answer) = oneshot::channel();
    std::thread::Builder::new()
        .name("chrome-call".into())
        .spawn(move || {
            let _ = sender.send(work());
        })
        .map_err(|error| format!("could not start a Chrome call: {error}"))?;
    answer
        .await
        .map_err(|_| "a Chrome call ended without an answer".to_owned())
}

async fn call(
    chrome: Arc<Chrome>,
    method: &str,
    params: Value,
    session: Option<String>,
) -> Result<Value, String> {
    let method = method.to_owned();
    off_thread(move || {
        chrome
            .pipe()
            .call(&method, &params, session.as_deref())
            .map_err(|error| error.to_string())
    })
    .await?
}

/// The work of [`ChromeBackend::clipboard`] in its blank tab `target`.
async fn scratch_clipboard(
    chrome: &Arc<Chrome>,
    target: &str,
    write: Option<String>,
) -> Result<String, String> {
    let (attach, target) = (chrome.clone(), target.to_owned());
    let session =
        off_thread(move || attach.pipe().attach(&target).map_err(|e| e.to_string())).await??;
    let run = |method: &'static str, params: Value| {
        call(chrome.clone(), method, params, Some(session.clone()))
    };
    run(
        "Emulation.setFocusEmulationEnabled",
        json!({ "enabled": true }),
    )
    .await?;
    let evaluate = |expression: String| {
        run(
            "Runtime.evaluate",
            json!({ "expression": expression, "returnByValue": true, "userGesture": true }),
        )
    };
    let value = Value::String(write.clone().unwrap_or_default());
    let filled = evaluate(format!(
        "(() => {{ const box = document.body.appendChild(document.createElement('textarea')); box.value = {value}; box.focus(); box.select(); return {}; }})()",
        if write.is_some() {
            "document.execCommand('copy')"
        } else {
            "true"
        }
    ))
    .await?;
    if filled.pointer("/result/value") != Some(&Value::Bool(true)) {
        return Err("Chrome did not take the text for its clipboard".to_owned());
    }
    if write.is_some() {
        return Ok(String::new());
    }
    run(
        "Input.dispatchKeyEvent",
        json!({
            "type": "rawKeyDown", "modifiers": 4, "key": "v", "code": "KeyV",
            "windowsVirtualKeyCode": 86, "commands": ["paste"],
        }),
    )
    .await?;
    let read = evaluate("document.querySelector('textarea').value".to_owned()).await?;
    Ok(text(&read, "/result/value"))
}

/// A call to a frame's session, given [`FRAME_WAIT`] at most and nothing past `deadline`.
async fn within(
    chrome: &Arc<Chrome>,
    method: &'static str,
    params: Value,
    session: &str,
    deadline: Instant,
) -> Result<Value, String> {
    let wait = deadline
        .saturating_duration_since(Instant::now())
        .min(FRAME_WAIT);
    if wait.is_zero() {
        return Err(format!("{method}: out of time"));
    }
    let (chrome, session) = (chrome.clone(), session.to_owned());
    off_thread(move || {
        chrome
            .pipe()
            .call_within(method, &params, Some(&session), wait)
            .map_err(|error| error.to_string())
    })
    .await?
}

/// The `<iframe>` holding frame `frame` in the document reached in `session`, if it shows (a frame out of sight or
/// smaller than 10 by 10, an ad's or a tracker's, is left out).
async fn frame_owner(
    chrome: &Arc<Chrome>,
    session: &str,
    frame: &str,
    deadline: Instant,
) -> Option<u64> {
    let owner = within(
        chrome,
        "DOM.getFrameOwner",
        json!({ "frameId": frame }),
        session,
        deadline,
    )
    .await
    .ok()?
    .get("backendNodeId")?
    .as_u64()?;
    let model = within(
        chrome,
        "DOM.getBoxModel",
        json!({ "backendNodeId": owner }),
        session,
        deadline,
    )
    .await
    .ok()?;
    let width = model.pointer("/model/width")?.as_f64()?;
    let height = model.pointer("/model/height")?.as_f64()?;
    (width * height >= 100.0).then_some(owner)
}

/// What `Target.setAutoAttach` asks of a page or frame session: attach to its frames that run in processes of their
/// own (nothing else), not paused.
fn auto_attach() -> Value {
    json!({
        "autoAttach": true,
        "waitForDebuggerOnStart": false,
        "flatten": true,
        "filter": [{ "type": "iframe" }],
    })
}

/// The nodes of an accessibility tree reply.
fn nodes_of(reply: &mut Value) -> Vec<Value> {
    match reply.get_mut("nodes").map(Value::take) {
        Some(Value::Array(nodes)) => nodes,
        _ => Vec::new(),
    }
}

/// The frame of frame tree `tree` with id `id`.
fn find_frame<'a>(tree: &'a Value, id: &str) -> Option<&'a Value> {
    if text(tree, "/frame/id") == id {
        return Some(tree);
    }
    tree.get("childFrames")?
        .as_array()?
        .iter()
        .find_map(|child| find_frame(child, id))
}

fn frame_ids(tree: &Value, ids: &mut Vec<String>) {
    ids.push(text(tree, "/frame/id"));
    for child in tree
        .get("childFrames")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
    {
        frame_ids(child, ids);
    }
}

/// The child frames of frame `frame` (`None`: the session's main frame) of the document reached in `session`, whose
/// frame tree is `tree`, each with the session its nodes are reached in: frames in that process first, then those in
/// processes of their own (`remote`: child session, parent session, frame id). The main frame also gets the session's
/// remote frames the tree does not list.
fn child_frames(
    tree: &Value,
    frame: Option<&str>,
    session: &str,
    remote: &[(String, String, String)],
) -> Vec<(String, String)> {
    let own = |id: &str| {
        remote
            .iter()
            .find(|(_, parent, frame)| parent == session && frame == id)
            .map(|(child, _, _)| child.clone())
    };
    let node = match frame {
        None => Some(tree),
        Some(id) => find_frame(tree, id),
    };
    let mut children: Vec<(String, String)> = node
        .and_then(|node| node.get("childFrames"))
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .map(|child| text(child, "/frame/id"))
        .filter(|id| !id.is_empty())
        .map(|id| (own(&id).unwrap_or_else(|| session.to_owned()), id))
        .collect();
    if frame.is_none() {
        let mut listed = Vec::new();
        frame_ids(tree, &mut listed);
        children.extend(
            remote
                .iter()
                .filter(|(_, parent, id)| parent == session && !listed.contains(id))
                .map(|(child, _, id)| (child.clone(), id.clone())),
        );
    }
    children.sort_by_key(|(child, _)| child != session);
    children
}

/// Closes a Chrome without blocking the UI thread.
async fn close(chrome: Arc<Chrome>) {
    let _ = off_thread(move || chrome.close()).await;
}

fn done() -> Answer {
    Answer::Text(String::new())
}

fn text(value: &Value, pointer: &str) -> String {
    value
        .pointer(pointer)
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_owned()
}

impl Chromes {
    pub fn new(setup: Setup) -> Rc<Self> {
        Rc::new_cyclic(|weak| Self {
            weak: weak.clone(),
            setup,
            bots: RefCell::new(HashMap::new()),
            pages: RefCell::new(HashMap::new()),
            waiters: RefCell::new(HashMap::new()),
            listener: RefCell::new(None),
            generation: Cell::new(0),
            crashes: RefCell::new(Vec::new()),
            stopped: RefCell::new(None),
            launching: tokio::sync::Mutex::new(()),
        })
    }

    pub fn listen(&self, listener: Listener) {
        *self.listener.borrow_mut() = Some(listener);
    }

    fn tell(&self, event: Event) {
        let listener = self.listener.borrow().clone();
        if let Some(listener) = listener {
            listener(event);
        }
    }

    /// Whether any bot's Chrome runs.
    pub fn running(&self) -> bool {
        !self.bots.borrow().is_empty()
    }

    /// Whether a file is still coming in to the bot's Chrome.
    pub fn downloading(&self, bot: &str) -> bool {
        let bots = self.bots.borrow();
        bots.get(bot)
            .is_some_and(|running| !running.router.downloads.is_empty())
    }

    /// Closes every Chrome.
    pub async fn shutdown(self: &Rc<Self>) {
        let running: Vec<Running> = self.bots.borrow_mut().drain().map(|(_, r)| r).collect();
        self.pages.borrow_mut().clear();
        self.waiters.borrow_mut().clear();
        let _launching = self.launching.lock().await;
        for running in running {
            close(running.chrome).await;
        }
    }

    /// Closes the bot's Chrome and its pages. A Chrome that is starting or closing is waited for, so none is left when
    /// this returns.
    pub async fn close_bot(&self, bot: &str) {
        let _launching = self.launching.lock().await;
        let running = self.bots.borrow_mut().remove(bot);
        if let Some(running) = running {
            self.close_running(running).await;
        }
    }

    async fn close_running(&self, running: Running) {
        for page in running.router.pages.iter().map(|p| &p.page) {
            self.pages.borrow_mut().remove(page);
            self.waiters.borrow_mut().remove(page);
        }
        close(running.chrome).await;
    }

    /// Opens the bot's profile (its browser must be closed) in an ordinary Chrome window. The answer comes when that
    /// Chrome quits.
    pub async fn open_window(
        &self,
        bot: &str,
        urls: &[String],
    ) -> Result<LocalBoxFuture<'static, Result<(), String>>, String> {
        let _launching = self.launching.lock().await;
        let (chrome, data_root) = (self.setup.chrome.clone(), self.setup.data_root.clone());
        let (bot, urls) = (bot.to_owned(), urls.to_owned());
        let mut window = off_thread(move || launch::open_window(&chrome, &data_root, &bot, &urls))
            .await?
            .map_err(|error| error.to_string())?;
        Ok(Box::pin(async move {
            match off_thread(move || window.wait()).await? {
                Ok(status) if status.success() => Ok(()),
                _ => Err("Google Chrome did not open.".to_owned()),
            }
        }))
    }

    /// Quits the Chrome of [`Self::open_window`]. One that is starting is waited for.
    pub async fn end_window(&self, bot: &str) -> Result<(), String> {
        let _launching = self.launching.lock().await;
        let profile = launch::profile_dir(&self.setup.data_root, bot).map_err(|e| e.to_string())?;
        off_thread(move || launch::end_window(&profile)).await
    }

    /// Removes the bot's Chrome profile (its browser must be closed). A sign-in window that outlived a Tjommie that
    /// crashed is still open on it, so that one is quit first.
    pub async fn remove_profile(&self, bot: &str) -> Result<(), String> {
        let _launching = self.launching.lock().await;
        let profile = launch::profile_dir(&self.setup.data_root, bot).map_err(|e| e.to_string())?;
        off_thread(move || {
            launch::end_window(&profile);
            match std::fs::remove_dir_all(&profile) {
                Err(error) if error.kind() != std::io::ErrorKind::NotFound => {
                    Err(error.to_string())
                }
                _ => Ok(()),
            }
        })
        .await?
    }

    /// One request, answered by Chrome.
    pub async fn request(self: &Rc<Self>, body: Request) -> Result<Answer, String> {
        if let Some(why) = self.stopped.borrow().clone() {
            return Err(why);
        }
        self.answer(body).await
    }

    async fn answer(self: &Rc<Self>, body: Request) -> Result<Answer, String> {
        match body {
            Request::OpenPage { page, bot, url } => {
                self.open_page(page, bot, &url).await.map(|()| done())
            }
            Request::ClosePage { page } => self.close_page(&page).await.map(|()| done()),
            Request::Cdp {
                page,
                method,
                params,
            } => self.cdp(&page, &method, &params).await.map(Answer::Text),
            Request::Ui { page, nav } => self.ui(&page, nav).await.map(Answer::Text),
            Request::Snapshot { page, width } => {
                self.snapshot(&page, width).await.map(Answer::Bytes)
            }
        }
    }

    /// The bot's Chrome, started if need be.
    async fn ensure_chrome(self: &Rc<Self>, bot: &str) -> Result<Arc<Chrome>, String> {
        let _launching = self.launching.lock().await;
        if let Some(running) = self.bots.borrow().get(bot) {
            return Ok(running.chrome.clone());
        }
        let (path, root, id) = (
            self.setup.chrome.clone(),
            self.setup.data_root.clone(),
            bot.to_owned(),
        );
        let (chrome, events) =
            off_thread(move || launch::launch(&path, &root, &id).map_err(|e| e.to_string()))
                .await??;
        let chrome = Arc::new(chrome);
        log::info!("browser engine: started Google Chrome ({})", chrome.product);
        let started = async {
            call(
                chrome.clone(),
                "Target.setDiscoverTargets",
                json!({ "discover": true }),
                None,
            )
            .await?;
            call(chrome.clone(), "Target.getTargets", json!({}), None).await
        };
        let targets = match started.await {
            Ok(targets) => targets,
            Err(error) => {
                close(chrome).await;
                return Err(error);
            }
        };
        let spare = targets
            .get("targetInfos")
            .and_then(Value::as_array)
            .and_then(|infos| {
                infos
                    .iter()
                    .find(|info| info.get("type").and_then(Value::as_str) == Some("page"))
            })
            .map(|info| text(info, "/targetId"));
        let generation = self.generation.get() + 1;
        self.generation.set(generation);
        self.bots.borrow_mut().insert(
            bot.to_owned(),
            Running {
                chrome: chrome.clone(),
                generation,
                spare,
                router: Router::default(),
            },
        );
        self.pump(bot.to_owned(), generation, events);
        Ok(chrome)
    }

    /// Carries a Chrome's events to the UI thread until it exits.
    fn pump(&self, bot: String, generation: u64, events: Receiver<PipeEvent>) {
        let (sender, receiver) = async_channel::unbounded::<Option<PipeEvent>>();
        let spawned = std::thread::Builder::new()
            .name("chrome-events".into())
            .spawn(move || {
                for event in events {
                    if sender.send_blocking(Some(event)).is_err() {
                        return;
                    }
                }
                let _ = sender.send_blocking(None);
            });
        if let Err(error) = spawned {
            log::error!("could not follow Chrome's events: {error}");
            return;
        }
        let weak = self.weak.clone();
        (self.setup.spawn)(Box::pin(async move {
            while let Ok(item) = receiver.recv().await {
                let Some(chromes) = weak.upgrade() else {
                    return;
                };
                match item {
                    Some(event) => chromes.heard(&bot, generation, &event),
                    None => {
                        chromes.exited(&bot, generation).await;
                        return;
                    }
                }
            }
        }));
    }

    fn heard(&self, bot: &str, generation: u64, event: &PipeEvent) {
        let steps = {
            let mut bots = self.bots.borrow_mut();
            let Some(running) = bots.get_mut(bot).filter(|r| r.generation == generation) else {
                return;
            };
            running.router.route(event)
        };
        for step in steps {
            self.take_step(bot, step);
        }
    }

    fn take_step(&self, bot: &str, step: Step) {
        match step {
            Step::Tell(event) => self.tell(Event::Page(event)),
            Step::Loaded(page) => {
                if let Some(chromes) = self.weak.upgrade() {
                    (self.setup.spawn)(Box::pin(async move { chromes.loaded(&page).await }));
                }
            }
            Step::Grace { page, document } => {
                if let Some(chromes) = self.weak.upgrade() {
                    (self.setup.spawn)(Box::pin(
                        async move { chromes.grace(&page, document).await },
                    ));
                }
            }
            Step::Call {
                method,
                params,
                session,
            } => {
                let Some(chrome) = self.bots.borrow().get(bot).map(|r| r.chrome.clone()) else {
                    return;
                };
                (self.setup.spawn)(Box::pin(async move {
                    if let Err(error) = call(chrome, method, params, session).await {
                        log::warn!("Chrome refused {method}: {error}");
                    }
                }));
            }
            Step::Saved { guid, name, page } => {
                let home = self
                    .bots
                    .borrow()
                    .get(bot)
                    .and_then(|r| r.router.home.clone());
                let message = match home.map(|home| save_download(&home, &guid, &name)) {
                    Some(Ok(())) => {
                        format!("Downloaded {name} to the agent's browser-files folder.")
                    }
                    Some(Err(error)) => format!("Download failed: {error}"),
                    None => "Download failed: this browser has no folder for files".to_owned(),
                };
                self.tell(Event::Page(notice(&page, &message)));
            }
        }
    }

    /// The page stopped loading: the engine hears its address and title, then navigations waiting on it finish. The
    /// title is read from the page, since Chrome's own title for the tab is still its address at this point.
    async fn loaded(&self, page: &str) {
        let read = std::pin::pin!(self.page_call(
            page,
            "Runtime.evaluate",
            json!({ "expression": "document.title", "returnByValue": true }),
        ));
        let title = match select(read, (self.setup.sleep)(TITLE_WAIT)).await {
            Either::Left((Ok(reply), _)) => reply
                .pointer("/result/value")
                .and_then(Value::as_str)
                .map(str::to_owned),
            _ => None,
        };
        let told = {
            let bot = self.pages.borrow().get(page).cloned();
            let mut bots = self.bots.borrow_mut();
            bot.and_then(|bot| bots.get_mut(&bot))
                .and_then(|running| running.router.page_mut(page))
                .map(|routed| {
                    if let Some(title) = title {
                        routed.title = title;
                    }
                    navigated(routed)
                })
        };
        if let Some(Step::Tell(event)) = told {
            self.tell(Event::Page(event));
        }
        let waiters = self.waiters.borrow_mut().remove(page).unwrap_or_default();
        for waiter in waiters {
            let _ = waiter.send(());
        }
    }

    /// The page's document was parsed: if it is the same document and still loading after [`LOAD_GRACE`], it counts
    /// as loaded (its late resources load on).
    async fn grace(&self, page: &str, document: u64) {
        (self.setup.sleep)(LOAD_GRACE).await;
        let late = {
            let bot = self.pages.borrow().get(page).cloned();
            let mut bots = self.bots.borrow_mut();
            bot.and_then(|bot| bots.get_mut(&bot))
                .and_then(|running| running.router.page_mut(page))
                .is_some_and(|routed| routed.late(document))
        };
        if late {
            self.loaded(page).await;
        }
    }

    /// A Chrome exited on its own: its pages are gone. The engine reopens them (`Restarted`), unless Chrome keeps
    /// exiting.
    async fn exited(&self, bot: &str, generation: u64) {
        let running = {
            let mut bots = self.bots.borrow_mut();
            if bots.get(bot).is_none_or(|r| r.generation != generation) {
                return;
            }
            bots.remove(bot)
        };
        let Some(running) = running else {
            return;
        };
        {
            let _launching = self.launching.lock().await;
            self.close_running(running).await;
        }
        let crashes = count_crash(&mut self.crashes.borrow_mut(), (self.setup.clock)());
        if crashes > CRASH_LIMIT {
            let why = "Google Chrome keeps closing, so the agent browser stays off until Tjommie restarts.";
            *self.stopped.borrow_mut() = Some(why.to_owned());
            self.tell(Event::Stopped(why.to_owned()));
        } else {
            log::warn!("a bot's Google Chrome closed; its pages reopen");
            self.tell(Event::Restarted);
        }
    }

    /// The page's Chrome and session.
    fn page_of(&self, page: &str) -> Result<(Arc<Chrome>, String), String> {
        let bot = self
            .pages
            .borrow()
            .get(page)
            .cloned()
            .ok_or_else(|| "That browser tab is closed.".to_owned())?;
        let bots = self.bots.borrow();
        let running = bots
            .get(&bot)
            .ok_or_else(|| "That browser tab is closed.".to_owned())?;
        let routed = running
            .router
            .page(page)
            .ok_or_else(|| "That browser tab is closed.".to_owned())?;
        Ok((running.chrome.clone(), routed.session.clone()))
    }

    async fn page_call(&self, page: &str, method: &str, params: Value) -> Result<Value, String> {
        let (chrome, session) = self.page_of(page)?;
        call(chrome, method, params, Some(session)).await
    }

    /// Opens `page` for `bot` in a tab of the bot's Chrome (a page already open stays as it is).
    async fn open_page(
        self: &Rc<Self>,
        page: String,
        bot: String,
        url: &str,
    ) -> Result<(), String> {
        if self.pages.borrow().contains_key(&page) {
            return Ok(());
        }
        let chrome = self.ensure_chrome(&bot).await?;
        let spare = self
            .bots
            .borrow_mut()
            .get_mut(&bot)
            .and_then(|r| r.spare.take());
        let target = match spare {
            Some(target) => target,
            None => {
                let created = call(
                    chrome.clone(),
                    "Target.createTarget",
                    json!({ "url": "about:blank" }),
                    None,
                )
                .await?;
                text(&created, "/targetId")
            }
        };
        let attach = chrome.clone();
        let attach_target = target.clone();
        let session = off_thread(move || {
            attach
                .pipe()
                .attach(&attach_target)
                .map_err(|e| e.to_string())
        })
        .await??;
        {
            let mut bots = self.bots.borrow_mut();
            let running = bots
                .get_mut(&bot)
                .ok_or_else(|| "Google Chrome closed.".to_owned())?;
            running.router.pages.push(RoutedPage {
                page: page.clone(),
                target,
                session: session.clone(),
                url: "about:blank".to_owned(),
                title: String::new(),
                loading: false,
                document: 0,
                frames: Frames::default(),
            });
        }
        self.pages.borrow_mut().insert(page.clone(), bot);
        call(
            chrome.clone(),
            "Page.enable",
            json!({}),
            Some(session.clone()),
        )
        .await?;
        // Input and focus events work while Chrome's window is behind the app.
        call(
            chrome.clone(),
            "Emulation.setFocusEmulationEnabled",
            json!({ "enabled": true }),
            Some(session.clone()),
        )
        .await?;
        // A link to another app leaves the page as it was, and the person is told. The profile's preferences are what
        // stop the link (`launch::write_preferences`); without this, Chrome's error page would take the page's place.
        call(
            chrome.clone(),
            "Runtime.enable",
            json!({}),
            Some(session.clone()),
        )
        .await?;
        bind_app_link(chrome.clone(), session.clone()).await?;
        call(
            chrome.clone(),
            "Page.addScriptToEvaluateOnNewDocument",
            json!({ "source": APP_LINK_GUARD, "worldName": APP_LINK }),
            Some(session.clone()),
        )
        .await?;
        // Frames of other sites run in processes of their own: Chrome attaches to each, so snapshots reach into them.
        if let Err(error) = call(
            chrome.clone(),
            "Target.setAutoAttach",
            auto_attach(),
            Some(session.clone()),
        )
        .await
        {
            log::warn!("Chrome will not attach to the page's frames: {error}");
        }
        if url != "about:blank" {
            call(
                chrome,
                "Page.navigate",
                json!({ "url": url }),
                Some(session),
            )
            .await?;
        }
        Ok(())
    }

    /// Closes the page's tab; the bot's last page closes its Chrome.
    async fn close_page(&self, page: &str) -> Result<(), String> {
        let Some(bot) = self.pages.borrow_mut().remove(page) else {
            return Ok(());
        };
        self.waiters.borrow_mut().remove(page);
        let (routed, last) = {
            let mut bots = self.bots.borrow_mut();
            let Some(running) = bots.get_mut(&bot) else {
                return Ok(());
            };
            let routed = running.router.remove(page);
            let last = running.router.pages.is_empty();
            // Gone at once: a tab that waits to open must start a Chrome of its own.
            (routed, last.then(|| bots.remove(&bot)).flatten())
        };
        if let Some(running) = last {
            let _launching = self.launching.lock().await;
            self.close_running(running).await;
            return Ok(());
        }
        let (Some(routed), Some(chrome)) = (
            routed,
            self.bots.borrow().get(&bot).map(|r| r.chrome.clone()),
        ) else {
            return Ok(());
        };
        call(
            chrome,
            "Target.closeTarget",
            json!({ "targetId": routed.target }),
            None,
        )
        .await
        .map(|_| ())
    }

    /// A DevTools call from a tool. The engine's own `Tj.` methods are done here.
    async fn cdp(&self, page: &str, method: &str, params: &str) -> Result<String, String> {
        let params: Value = if params.trim().is_empty() {
            json!({})
        } else {
            serde_json::from_str(params).map_err(|error| format!("{method}: {error}"))?
        };
        // Chrome refuses a `null` for a parameter left out (the tools send `"promptText": null`, for one).
        let params = match params {
            Value::Object(mut fields) => {
                fields.retain(|_, value| !value.is_null());
                Value::Object(fields)
            }
            other => other,
        };
        // Enter as a real keystroke, so a form submits on it.
        let params = if method == "Input.dispatchKeyEvent" {
            real_enter(params)
        } else {
            params
        };
        if method == "Page.captureScreenshot" {
            picture_format(params.get("format").and_then(Value::as_str))?;
        }
        if method == "Tj.setDownloadFolder" {
            return self
                .set_download_folder(page, &text(&params, "/home"))
                .await;
        }
        if method == "Tj.framePoint" {
            return self.frame_point(page, &params).await;
        }
        if method == "Tj.readClipboard" {
            return self.clipboard(page, None).await;
        }
        if method == "Tj.writeClipboard" {
            return self.clipboard(page, Some(text(&params, "/text"))).await;
        }
        if method.starts_with("Tj.") {
            return Err(format!("{method} is not supported on Google Chrome"));
        }
        if method == "Accessibility.getFullAXTree" && params.get("frameId").is_none() {
            return self.framed_tree(page, params).await;
        }
        if method == "Runtime.releaseObjectGroup" {
            self.release_framed(page, &params).await;
        }
        // A node or object of a frame in another process is reached in that frame's session.
        let mut params = params;
        let (session, frame) = self
            .frames(page, |frames, main, _| frames.route(main, &mut params))
            .ok_or_else(|| "That browser tab is closed.".to_owned())?
            .map_err(str::to_owned)?;
        let (chrome, main) = self.page_of(page)?;
        let framed = session != main;
        let mut reply = match call(chrome.clone(), method, params, Some(session.clone())).await {
            Ok(reply) => reply,
            Err(_)
                if framed
                    && self.frames(page, |_, _, sessions| sessions.contains_key(&session))
                        != Some(true) =>
            {
                return Err(STALE.to_owned());
            }
            Err(error) => return Err(error),
        };
        // A private interaction turned the domain off, and the binding went with it.
        if method == "Runtime.enable" {
            bind_app_link(chrome, main).await?;
        }
        self.frames(page, |frames, main, _| {
            frames.answered(method, frame, main, &mut reply)
        });
        Ok(reply.to_string())
    }

    /// Works on the page's frames, with its own session and the bot's frame sessions.
    fn frames<T>(
        &self,
        page: &str,
        work: impl FnOnce(&mut Frames, &str, &HashMap<String, (String, String)>) -> T,
    ) -> Option<T> {
        let bot = self.pages.borrow().get(page).cloned()?;
        let mut bots = self.bots.borrow_mut();
        let Router {
            pages,
            frame_sessions,
            ..
        } = &mut bots.get_mut(&bot)?.router;
        let routed = pages.iter_mut().find(|p| p.page == page)?;
        Some(work(&mut routed.frames, &routed.session, frame_sessions))
    }

    /// The page's accessibility tree with its frames' trees hung under their `<iframe>`s: frames in the page's process
    /// first, then those in processes of their own, at most [`FRAME_LIMIT`] of them, [`FRAME_DEPTH`] deep. A frame that
    /// does not answer in time stays an empty `<iframe>`.
    async fn framed_tree(&self, page: &str, params: Value) -> Result<String, String> {
        let (chrome, main) = self.page_of(page)?;
        let mut tree = call(
            chrome.clone(),
            "Accessibility.getFullAXTree",
            params.clone(),
            Some(main.clone()),
        )
        .await?;
        let mut merged = nodes_of(&mut tree);
        let remote: Vec<(String, String, String)> = self
            .frames(page, |frames, _, sessions| {
                frames.rebuild();
                sessions
                    .iter()
                    .map(|(child, (parent, frame))| (child.clone(), parent.clone(), frame.clone()))
                    .collect()
            })
            .unwrap_or_default();
        let deadline = Instant::now() + FRAMES_WAIT;
        let mut trees: HashMap<String, Value> = HashMap::new();
        let mut queue = VecDeque::from([(main, None::<String>, 0u32)]);
        let (mut looked, mut read) = (0usize, 0usize);
        while let Some((session, frame_id, level)) = queue.pop_front() {
            if level >= FRAME_DEPTH || read >= FRAME_LIMIT {
                continue;
            }
            if !trees.contains_key(&session) {
                let tree = within(&chrome, "Page.getFrameTree", json!({}), &session, deadline)
                    .await
                    .ok()
                    .and_then(|reply| reply.get("frameTree").cloned())
                    .unwrap_or(Value::Null);
                trees.insert(session.clone(), tree);
            }
            let candidates = child_frames(
                trees.get(&session).unwrap_or(&Value::Null),
                frame_id.as_deref(),
                &session,
                &remote,
            );
            for (frame_session, child) in candidates {
                if looked >= FRAME_CANDIDATES || read >= FRAME_LIMIT || Instant::now() >= deadline {
                    break;
                }
                looked += 1;
                let Some(owner) = frame_owner(&chrome, &session, &child, deadline).await else {
                    continue;
                };
                let in_process = frame_session == session;
                let mut frame_params = params.clone();
                if in_process && let Some(fields) = frame_params.as_object_mut() {
                    fields.insert("frameId".to_string(), json!(child));
                }
                let Ok(mut reply) = within(
                    &chrome,
                    "Accessibility.getFullAXTree",
                    frame_params,
                    &frame_session,
                    deadline,
                )
                .await
                else {
                    continue;
                };
                let frame = Frame {
                    session: frame_session.clone(),
                    owner_session: session.clone(),
                    owner,
                    parent: None,
                };
                let nodes = nodes_of(&mut reply);
                if self.frames(page, |frames, main, _| {
                    frames.graft(&mut merged, nodes, main, frame)
                }) == Some(true)
                {
                    read += 1;
                    queue.push_back(if in_process {
                        (session.clone(), Some(child), level + 1)
                    } else {
                        (frame_session, None, level + 1)
                    });
                }
            }
        }
        Ok(json!({ "nodes": merged }).to_string())
    }

    /// Releasing the tool call's objects releases those in frames' sessions too.
    async fn release_framed(&self, page: &str, params: &Value) {
        let Ok((chrome, _)) = self.page_of(page) else {
            return;
        };
        let sessions = self
            .frames(page, |frames, main, _| {
                let objects = std::mem::take(&mut frames.objects);
                let mut sessions: Vec<String> = objects
                    .into_values()
                    .filter_map(|index| frames.list.get(index))
                    .map(|frame| frame.session.clone())
                    .filter(|session| session != main)
                    .collect();
                sessions.sort();
                sessions.dedup();
                sessions
            })
            .unwrap_or_default();
        for session in sessions {
            let _ = call(
                chrome.clone(),
                "Runtime.releaseObjectGroup",
                params.clone(),
                Some(session),
            )
            .await;
        }
    }

    /// `Tj.framePoint`: the point `x`, `y` of the frame the element `objectId` is in, as a point of the page's
    /// viewport, found going out through each `<iframe>` (each checked for something on top of it there).
    async fn frame_point(&self, page: &str, params: &Value) -> Result<String, String> {
        let (chrome, _) = self.page_of(page)?;
        let (mut x, mut y) = (
            params.get("x").and_then(Value::as_f64).unwrap_or_default(),
            params.get("y").and_then(Value::as_f64).unwrap_or_default(),
        );
        let object = text(params, "/objectId");
        let mut at = self
            .frames(page, |frames, _, _| frames.objects.get(&object).copied())
            .flatten();
        for _ in 0..=FRAME_LIMIT {
            let Some(index) = at else {
                return Ok(json!({ "x": x, "y": y, "covered": false }).to_string());
            };
            let frame = self
                .frames(page, |frames, _, _| frames.list.get(index).cloned())
                .flatten()
                .ok_or_else(|| STALE.to_owned())?;
            let session = Some(frame.owner_session.clone());
            let owner = call(
                chrome.clone(),
                "DOM.resolveNode",
                json!({ "backendNodeId": frame.owner }),
                session.clone(),
            )
            .await
            .map_err(|_| STALE.to_owned())?;
            let owner = text(&owner, "/object/objectId");
            let point = call(
                chrome.clone(),
                "Runtime.callFunctionOn",
                json!({
                    "objectId": owner,
                    "functionDeclaration": OWNER_POINT,
                    "arguments": [{ "value": x }, { "value": y }],
                    "returnByValue": true,
                }),
                session.clone(),
            )
            .await;
            let _ = call(
                chrome.clone(),
                "Runtime.releaseObject",
                json!({ "objectId": owner }),
                session,
            )
            .await;
            let point = point?
                .pointer("/result/value")
                .cloned()
                .unwrap_or(Value::Null);
            if point.get("covered").and_then(Value::as_bool) != Some(false) {
                let by = text(&point, "/by");
                return Ok(json!({ "x": x, "y": y, "covered": true, "by": by }).to_string());
            }
            x = point.get("x").and_then(Value::as_f64).unwrap_or(x);
            y = point.get("y").and_then(Value::as_f64).unwrap_or(y);
            at = frame.parent;
        }
        Err(STALE.to_owned())
    }

    /// Writes `write` to the clipboard of the page's Chrome, or answers with the text on it. An invisible Chrome has a
    /// clipboard of its own, apart from the Mac's, and no DevTools call reaches it: a blank tab, opened for this alone,
    /// copies or pastes the text. The page sees none of it, and what its own copy handlers or frames copied counts.
    async fn clipboard(&self, page: &str, write: Option<String>) -> Result<String, String> {
        let (chrome, _) = self.page_of(page)?;
        let created = call(
            chrome.clone(),
            "Target.createTarget",
            json!({ "url": "about:blank", "newWindow": true, "background": true }),
            None,
        )
        .await?;
        let target = text(&created, "/targetId");
        let done = scratch_clipboard(&chrome, &target, write).await;
        let closed = call(
            chrome,
            "Target.closeTarget",
            json!({ "targetId": target }),
            None,
        )
        .await;
        if let Err(error) = closed {
            log::warn!("the clipboard's tab did not close: {error}");
        }
        done
    }

    /// Downloads go to the bot's `browser-files` folder, under Chrome's own name (the download's id) until they finish.
    async fn set_download_folder(&self, page: &str, home: &str) -> Result<String, String> {
        let (chrome, _) = self.page_of(page)?;
        let home = PathBuf::from(home);
        let folder =
            downloads::contained_folder(&home, "browser-files").map_err(|e| e.to_string())?;
        if let Some(bot) = self.pages.borrow().get(page)
            && let Some(running) = self.bots.borrow_mut().get_mut(bot)
        {
            running.router.home = Some(home);
        }
        let params = json!({
            "behavior": "allowAndName",
            "downloadPath": folder.to_string_lossy(),
            "eventsEnabled": true,
        });
        call(chrome, "Browser.setDownloadBehavior", params, None).await?;
        Ok("{}".to_owned())
    }

    /// The person's and the bot's navigation: `"true"` once a navigation finished.
    async fn ui(&self, page: &str, nav: Nav) -> Result<String, String> {
        match nav {
            Nav::Navigate { url } => {
                let (sender, loaded) = oneshot::channel();
                self.waiters
                    .borrow_mut()
                    .entry(page.to_owned())
                    .or_default()
                    .push(sender);
                let reply = self
                    .page_call(page, "Page.navigate", json!({ "url": url }))
                    .await?;
                if !text(&reply, "/errorText").is_empty() {
                    return Ok("false".to_owned());
                }
                if reply.get("loaderId").is_none() {
                    // A move within the document: nothing loads.
                    return Ok("true".to_owned());
                }
                let finished = match select(loaded, (self.setup.sleep)(NAVIGATION_WAIT)).await {
                    Either::Left((loaded, _)) => loaded.is_ok(),
                    Either::Right(_) => !self.loading(page),
                };
                Ok(finished.to_string())
            }
            Nav::Back => self.history(page, -1).await,
            Nav::Forward => self.history(page, 1).await,
            Nav::Reload => {
                self.page_call(page, "Page.reload", json!({})).await?;
                Ok("true".to_owned())
            }
            Nav::Stop => {
                self.page_call(page, "Page.stopLoading", json!({})).await?;
                Ok("true".to_owned())
            }
        }
    }

    /// One step back (`-1`) or forward (`1`) in the page's history: `"false"` if there is none.
    async fn history(&self, page: &str, step: i64) -> Result<String, String> {
        let history = self
            .page_call(page, "Page.getNavigationHistory", json!({}))
            .await?;
        let entry = history
            .get("currentIndex")
            .and_then(Value::as_i64)
            .and_then(|at| usize::try_from(at + step).ok())
            .and_then(|at| history.pointer(&format!("/entries/{at}/id")).cloned());
        let Some(entry) = entry else {
            return Ok("false".to_owned());
        };
        self.page_call(
            page,
            "Page.navigateToHistoryEntry",
            json!({ "entryId": entry }),
        )
        .await?;
        Ok("true".to_owned())
    }

    fn loading(&self, page: &str) -> bool {
        let Some(bot) = self.pages.borrow().get(page).cloned() else {
            return false;
        };
        self.bots
            .borrow()
            .get(&bot)
            .and_then(|r| r.router.page(page).map(|p| p.loading))
            .unwrap_or(false)
    }

    /// A PNG of what the page shows, `width` pixels wide.
    async fn snapshot(&self, page: &str, width: u32) -> Result<Vec<u8>, String> {
        let metrics = self
            .page_call(page, "Page.getLayoutMetrics", json!({}))
            .await?;
        let number = |name: &str| {
            metrics
                .pointer(&format!("/cssVisualViewport/{name}"))
                .and_then(Value::as_f64)
                .unwrap_or(0.0)
        };
        let (shown_width, shown_height) = (number("clientWidth"), number("clientHeight"));
        let scale = if shown_width > 0.0 {
            f64::from(width) / shown_width
        } else {
            1.0
        };
        let shot = self
            .page_call(
                page,
                "Page.captureScreenshot",
                json!({
                    "format": "png",
                    "clip": {
                        "x": number("pageX"),
                        "y": number("pageY"),
                        "width": shown_width,
                        "height": shown_height,
                        "scale": scale,
                    },
                }),
            )
            .await?;
        base64::engine::general_purpose::STANDARD
            .decode(text(&shot, "/data"))
            .map_err(|error| format!("Chrome's picture is unreadable: {error}"))
    }
}

impl Drop for Chromes {
    fn drop(&mut self) {
        let running: Vec<Arc<Chrome>> =
            self.bots.get_mut().drain().map(|(_, r)| r.chrome).collect();
        if !running.is_empty() {
            let _ = std::thread::Builder::new()
                .name("chrome-close".into())
                .spawn(move || drop(running));
        }
    }
}

/// Moves a finished download from Chrome's name (its id) to the name the page gave it, made safe.
fn save_download(home: &Path, guid: &str, name: &str) -> std::io::Result<()> {
    let folder = downloads::contained_folder(home, "browser-files")?;
    let from = folder.join(downloads::safe_name(guid));
    std::fs::rename(from, downloads::target(home, name)?)
}

/// The tools send Enter as a key without text (`rawKeyDown`), which Chrome does not take as a submit: it goes down as
/// a key that types a carriage return, with its key codes, as a keyboard would send it.
fn real_enter(mut params: Value) -> Value {
    let modified = params.get("modifiers").and_then(Value::as_u64).unwrap_or(0) & (1 | 2 | 4) != 0;
    if params.get("key").and_then(Value::as_str) != Some("Enter") {
        return params;
    }
    let Value::Object(fields) = &mut params else {
        return params;
    };
    fields.insert("code".to_owned(), json!("Enter"));
    fields.insert("windowsVirtualKeyCode".to_owned(), json!(13));
    fields.insert("nativeVirtualKeyCode".to_owned(), json!(13));
    let down = fields.get("type").and_then(Value::as_str) != Some("keyUp");
    if down && !modified {
        fields.insert("type".to_owned(), json!("keyDown"));
        fields.insert("text".to_owned(), json!("\r"));
        fields.insert("unmodifiedText".to_owned(), json!("\r"));
    }
    params
}

/// The isolated world of [`APP_LINK_GUARD`], and the function it calls there: the page's own scripts see neither.
const APP_LINK: &str = "tjommieAppLink";

/// Stops a page's navigation to an address the browser does not load (`mailto:`, another app's scheme), and says so.
const APP_LINK_GUARD: &str = r"globalThis.navigation?.addEventListener('navigate', (event) => {
  if (!/^(https?|about|blob|data|file|filesystem|javascript|chrome[a-z-]*):/i.test(event.destination.url)) {
    event.preventDefault();
    globalThis.tjommieAppLink?.('');
  }
});";

/// Gives [`APP_LINK_GUARD`] its function. Chrome keeps it only while the session's Runtime domain is on.
async fn bind_app_link(chrome: Arc<Chrome>, session: String) -> Result<(), String> {
    call(
        chrome,
        "Runtime.addBinding",
        json!({ "name": APP_LINK, "executionContextName": APP_LINK }),
        Some(session),
    )
    .await
    .map(|_| ())
}

fn notice(page: &str, message: &str) -> PageEvent {
    PageEvent::Cdp {
        page: page.to_owned(),
        method: "Tj.notice".to_owned(),
        params: json!({ "message": message }).to_string(),
    }
}

// ---- routing Chrome's events (pure, so it is tested without Chrome) ------------------------------------------------

/// One of the bot's pages in its Chrome.
#[derive(Debug, Clone, PartialEq)]
struct RoutedPage {
    page: String,
    target: String,
    session: String,
    url: String,
    title: String,
    loading: bool,
    /// Counts the main frame's documents, so a late grace belongs to the document it was set for.
    document: u64,
    /// The frames in the last snapshot of the document.
    frames: Frames,
}

/// A frame whose accessibility tree is in the page's last snapshot.
#[derive(Debug, Clone, PartialEq)]
struct Frame {
    /// The session the frame's nodes are reached in (the page's own, for a frame in the page's process).
    session: String,
    /// The session of the document holding the frame's `<iframe>`, and that element's node id there.
    owner_session: String,
    owner: u64,
    /// The frame holding that `<iframe>` (`None`: the page's main frame).
    parent: Option<usize>,
}

/// The frames of a page's last snapshot, and which node and page object is in which.
#[derive(Debug, Clone, Default, PartialEq)]
struct Frames {
    list: Vec<Frame>,
    /// The node id the tools have → the frame the node is in, and its id there.
    nodes: HashMap<u64, (usize, u64)>,
    /// A node of a frame in another process (its session and id there) → the id made up for the tools. Kept for the
    /// document, so a node keeps its ref from one snapshot to the next.
    ids: HashMap<(String, u64), u64>,
    next: u64,
    /// A page object of a framed node → its frame.
    objects: HashMap<String, usize>,
}

impl Frames {
    /// A new document: everything goes (ids made up are never used again).
    fn reset(&mut self) {
        *self = Frames {
            next: self.next,
            ..Frames::default()
        };
    }

    /// A new snapshot: the frames are read again; nodes keep their ids.
    fn rebuild(&mut self) {
        self.list.clear();
        self.nodes.clear();
        self.objects.clear();
    }

    /// The id the tools have for node `id` of the document reached in `session`.
    fn tool_id(&mut self, main: &str, session: &str, id: u64) -> u64 {
        if session == main {
            return id;
        }
        if let Some(known) = self.ids.get(&(session.to_owned(), id)) {
            return *known;
        }
        let made = FRAMED_ID + self.next;
        self.next += 1;
        self.ids.insert((session.to_owned(), id), made);
        made
    }

    /// Hangs a frame's accessibility tree (`child`, its document first) under its `<iframe>`'s node in `merged`. The
    /// child's node ids get a prefix of their own (ids repeat across documents), and its nodes the ids the tools have.
    /// False, and nothing added, if the `<iframe>` is not in the tree or the frame's document already is.
    fn graft(
        &mut self,
        merged: &mut Vec<Value>,
        child: Vec<Value>,
        main: &str,
        mut frame: Frame,
    ) -> bool {
        let backend = |node: &Value| node.get("backendDOMNodeId").and_then(Value::as_u64);
        let owner = if frame.owner_session == main {
            Some(frame.owner)
        } else {
            self.ids
                .get(&(frame.owner_session.clone(), frame.owner))
                .copied()
        };
        let Some(at) =
            owner.and_then(|owner| merged.iter().position(|node| backend(node) == Some(owner)))
        else {
            return false;
        };
        let Some(root) = child.first() else {
            return false;
        };
        if frame.session == main
            && let Some(id) = backend(root)
            && merged.iter().any(|node| backend(node) == Some(id))
        {
            return false;
        }
        let index = self.list.len();
        let prefix = format!("f{index}:");
        let root = format!("{prefix}{}", text(root, "/nodeId"));
        frame.parent = owner
            .and_then(|owner| self.nodes.get(&owner))
            .map(|(parent, _)| *parent);
        for mut node in child {
            let Some(fields) = node.as_object_mut() else {
                continue;
            };
            for key in ["nodeId", "parentId"] {
                if let Some(Value::String(id)) = fields.get_mut(key) {
                    *id = format!("{prefix}{id}");
                }
            }
            if let Some(Value::Array(ids)) = fields.get_mut("childIds") {
                for id in ids.iter_mut() {
                    if let Value::String(id) = id {
                        *id = format!("{prefix}{id}");
                    }
                }
            }
            if let Some(real) = fields.get("backendDOMNodeId").and_then(Value::as_u64) {
                let tool = self.tool_id(main, &frame.session, real);
                self.nodes.insert(tool, (index, real));
                fields.insert("backendDOMNodeId".to_owned(), json!(tool));
            }
            merged.push(node);
        }
        if let Some(Value::Object(owner)) = merged.get_mut(at) {
            match owner.get_mut("childIds") {
                Some(Value::Array(ids)) => ids.push(json!(root)),
                _ => {
                    owner.insert("childIds".to_owned(), json!([root]));
                }
            }
        }
        self.list.push(frame);
        true
    }

    /// Where a tool's call goes: the session of the frame its node or object is in (the node given its id there), and
    /// that frame. A made-up id of no frame in the snapshot is a stale ref.
    fn route(
        &self,
        main: &str,
        params: &mut Value,
    ) -> Result<(String, Option<usize>), &'static str> {
        if let Some(id) = params.get("backendNodeId").and_then(Value::as_u64) {
            if let Some((index, real)) = self.nodes.get(&id).copied()
                && let Some(frame) = self.list.get(index)
            {
                params["backendNodeId"] = json!(real);
                return Ok((frame.session.clone(), Some(index)));
            }
            if id >= FRAMED_ID {
                return Err(STALE);
            }
        }
        let object = params.get("objectId").and_then(Value::as_str);
        if let Some(index) = object.and_then(|object| self.objects.get(object)).copied()
            && let Some(frame) = self.list.get(index)
        {
            return Ok((frame.session.clone(), Some(index)));
        }
        Ok((main.to_owned(), None))
    }

    /// Notes what a call to frame `frame` answered: the page object a node became is that frame's, and a node
    /// described gets the id the tools have.
    fn answered(&mut self, method: &str, frame: Option<usize>, main: &str, reply: &mut Value) {
        let Some(index) = frame else {
            return;
        };
        match method {
            "DOM.resolveNode" | "Runtime.callFunctionOn" => {
                let object = reply
                    .pointer("/object/objectId")
                    .or_else(|| reply.pointer("/result/objectId"))
                    .and_then(Value::as_str);
                if let Some(object) = object {
                    self.objects.insert(object.to_owned(), index);
                }
            }
            "DOM.describeNode" => {
                let session = self.list.get(index).map(|frame| frame.session.clone());
                if let (Some(session), Some(real)) = (
                    session,
                    reply.pointer("/node/backendNodeId").and_then(Value::as_u64),
                ) {
                    let tool = self.tool_id(main, &session, real);
                    if let Some(id) = reply.pointer_mut("/node/backendNodeId") {
                        *id = json!(tool);
                    }
                }
            }
            _ => {}
        }
    }
}

impl RoutedPage {
    /// Whether `document` is still this page's and still loading: if so it counts as loaded from now.
    fn late(&mut self, document: u64) -> bool {
        let late = self.loading && self.document == document;
        if late {
            self.loading = false;
        }
        late
    }
}

/// What an event from Chrome makes the backend do.
#[derive(Debug, Clone, PartialEq)]
enum Step {
    /// Tell the engine.
    Tell(PageEvent),
    /// The page stopped loading: the engine hears where it is, and navigations waiting on it finish.
    Loaded(String),
    /// The page's document was parsed: it counts as loaded after a grace, unless it loads first.
    Grace { page: String, document: u64 },
    /// Send Chrome a call (to a page's session, or the browser), answer unused.
    Call {
        method: &'static str,
        params: Value,
        session: Option<String>,
    },
    /// A download finished under its id `guid`; the page called it `name`.
    Saved {
        guid: String,
        name: String,
        page: String,
    },
}

/// What a download in progress is called and which page started it.
#[derive(Debug, Clone, PartialEq)]
struct Download {
    name: String,
    page: String,
    too_big: bool,
}

/// One bot's Chrome as the engine sees it: which target and session is which page, the pages' addresses and titles,
/// popups on their way to becoming tabs, and downloads in flight.
#[derive(Debug, Default)]
struct Router {
    pages: Vec<RoutedPage>,
    /// Popup target → the page that opened it.
    popups: HashMap<String, String>,
    downloads: HashMap<String, Download>,
    /// The bot's home folder (downloads go to its `browser-files`).
    home: Option<PathBuf>,
    /// A frame running in a process of its own: its session → the session it was attached from, and its frame id.
    frame_sessions: HashMap<String, (String, String)>,
}

impl Router {
    fn page(&self, page: &str) -> Option<&RoutedPage> {
        self.pages.iter().find(|p| p.page == page)
    }

    fn page_mut(&mut self, page: &str) -> Option<&mut RoutedPage> {
        self.pages.iter_mut().find(|p| p.page == page)
    }

    fn remove(&mut self, page: &str) -> Option<RoutedPage> {
        let at = self.pages.iter().position(|p| p.page == page)?;
        let routed = self.pages.remove(at);
        self.detached(&routed.session);
        Some(routed)
    }

    fn by_target(&mut self, target: &str) -> Option<&mut RoutedPage> {
        self.pages.iter_mut().find(|p| p.target == target)
    }

    fn route(&mut self, event: &PipeEvent) -> Vec<Step> {
        let params = &event.params;
        match (event.session_id.as_deref(), event.method.as_str()) {
            (Some(parent), "Target.attachedToTarget") => self.attached(parent, params),
            (Some(_), "Target.detachedFromTarget") => {
                self.detached(&text(params, "/sessionId"));
                Vec::new()
            }
            (Some(session), method) => self.page_event(session, method, params),
            (None, method) => self.browser_event(method, params),
        }
    }

    /// Chrome attached a page or frame session to one of its frames that runs in a process of its own: that frame's
    /// session attaches to its own such frames, and is ready for DOM calls and input. Anything else is let go.
    fn attached(&mut self, parent: &str, params: &Value) -> Vec<Step> {
        let child = text(params, "/sessionId");
        if text(params, "/targetInfo/type") != "iframe" {
            return vec![Step::Call {
                method: "Target.detachFromTarget",
                params: json!({ "sessionId": child }),
                session: Some(parent.to_owned()),
            }];
        }
        self.frame_sessions.insert(
            child.clone(),
            (parent.to_owned(), text(params, "/targetInfo/targetId")),
        );
        let on_child = |method: &'static str, params: Value| Step::Call {
            method,
            params,
            session: Some(child.clone()),
        };
        let mut steps = vec![
            on_child("Target.setAutoAttach", auto_attach()),
            on_child("DOM.enable", json!({})),
            on_child(
                "Emulation.setFocusEmulationEnabled",
                json!({ "enabled": true }),
            ),
        ];
        if params.get("waitingForDebugger").and_then(Value::as_bool) == Some(true) {
            steps.push(on_child("Runtime.runIfWaitingForDebugger", json!({})));
        }
        steps
    }

    /// A session ended: so did the frame sessions attached from it.
    fn detached(&mut self, session: &str) {
        let mut gone = vec![session.to_owned()];
        while let Some(session) = gone.pop() {
            self.frame_sessions.remove(&session);
            gone.extend(
                self.frame_sessions
                    .iter()
                    .filter(|(_, (parent, _))| *parent == session)
                    .map(|(child, _)| child.clone()),
            );
        }
    }

    fn page_event(&mut self, session: &str, method: &str, params: &Value) -> Vec<Step> {
        let Some(routed) = self.pages.iter_mut().find(|p| p.session == session) else {
            return Vec::new();
        };
        let page = routed.page.clone();
        let main = text(params, "/frameId") == routed.target;
        let forward = Step::Tell(PageEvent::Cdp {
            page: page.clone(),
            method: method.to_owned(),
            params: params.to_string(),
        });
        match method {
            "Page.frameNavigated" if params.pointer("/frame/parentId").is_none() => {
                routed.url = text(params, "/frame/url") + &text(params, "/frame/urlFragment");
                routed.document += 1;
                routed.frames.reset();
                vec![Step::Tell(PageEvent::NewDocument { page }), forward]
            }
            // A session's own load events are its main frame's.
            "Page.domContentEventFired" if routed.loading => {
                let document = routed.document;
                vec![forward, Step::Grace { page, document }]
            }
            "Page.loadEventFired" if routed.loading => {
                routed.loading = false;
                vec![forward, Step::Loaded(page)]
            }
            "Page.navigatedWithinDocument" if main => {
                routed.url = text(params, "/url");
                vec![forward, navigated(routed)]
            }
            "Page.frameStartedLoading" if main => {
                routed.loading = true;
                vec![forward]
            }
            "Page.frameStoppedLoading" if main => {
                routed.loading = false;
                vec![forward, Step::Loaded(page)]
            }
            "Runtime.bindingCalled" if text(params, "/name") == APP_LINK => {
                vec![Step::Tell(notice(
                    &page,
                    "That page tried to open an unsupported browser address.",
                ))]
            }
            _ => vec![forward],
        }
    }

    fn browser_event(&mut self, method: &str, params: &Value) -> Vec<Step> {
        let target = text(params, "/targetInfo/targetId");
        match method {
            "Target.targetCreated" => {
                let opener = text(params, "/targetInfo/openerId");
                let ours = self
                    .pages
                    .iter()
                    .find(|p| p.target == opener)
                    .map(|p| p.page.clone());
                match ours {
                    Some(opener)
                        if text(params, "/targetInfo/type") == "page"
                            && self.pages.iter().all(|p| p.target != target) =>
                    {
                        self.popups.insert(target.clone(), opener);
                        self.popup_url(&target, &text(params, "/targetInfo/url"))
                    }
                    _ => Vec::new(),
                }
            }
            "Target.targetInfoChanged" => {
                if self.popups.contains_key(&target) {
                    return self.popup_url(&target, &text(params, "/targetInfo/url"));
                }
                let Some(routed) = self.by_target(&target) else {
                    return Vec::new();
                };
                let (url, title) = (
                    text(params, "/targetInfo/url"),
                    text(params, "/targetInfo/title"),
                );
                if routed.url == url && routed.title == title {
                    return Vec::new();
                }
                routed.url = url;
                routed.title = title;
                if routed.loading {
                    Vec::new()
                } else {
                    vec![navigated(routed)]
                }
            }
            "Target.targetDestroyed" => {
                let target = text(params, "/targetId");
                self.popups.remove(&target);
                // The page closed itself (`window.close`) or the person closed its tab in Chrome.
                let Some(at) = self.pages.iter().position(|p| p.target == target) else {
                    return Vec::new();
                };
                let gone = self.pages.remove(at);
                vec![Step::Tell(PageEvent::Cdp {
                    page: gone.page,
                    method: "Tj.windowClose".to_owned(),
                    params: "{}".to_owned(),
                })]
            }
            "Target.targetCrashed" => {
                let target = text(params, "/targetId");
                let Some(routed) = self.by_target(&target) else {
                    return Vec::new();
                };
                vec![
                    Step::Tell(PageEvent::Crashed {
                        page: routed.page.clone(),
                    }),
                    Step::Call {
                        method: "Page.reload",
                        params: json!({}),
                        session: Some(routed.session.clone()),
                    },
                ]
            }
            "Browser.downloadWillBegin" => {
                let frame = text(params, "/frameId");
                let page = self
                    .pages
                    .iter()
                    .find(|p| p.target == frame)
                    .or_else(|| self.pages.first())
                    .map(|p| p.page.clone())
                    .unwrap_or_default();
                self.downloads.insert(
                    text(params, "/guid"),
                    Download {
                        name: text(params, "/suggestedFilename"),
                        page,
                        too_big: false,
                    },
                );
                Vec::new()
            }
            "Browser.downloadProgress" => self.download_progress(params),
            _ => Vec::new(),
        }
    }

    /// A popup of one of the bot's pages becomes a tab of the bot's own once its address is known (the engine checks
    /// the address and opens the tab), and Chrome's popup closes.
    fn popup_url(&mut self, target: &str, url: &str) -> Vec<Step> {
        if url.is_empty() || url == "about:blank" {
            return Vec::new();
        }
        let Some(opener) = self.popups.remove(target) else {
            return Vec::new();
        };
        vec![
            Step::Call {
                method: "Target.closeTarget",
                params: json!({ "targetId": target }),
                session: None,
            },
            Step::Tell(PageEvent::Cdp {
                page: opener,
                method: "Tj.windowOpen".to_owned(),
                params: json!({ "url": url }).to_string(),
            }),
        ]
    }

    fn download_progress(&mut self, params: &Value) -> Vec<Step> {
        let guid = text(params, "/guid");
        let bytes = |name: &str| params.get(name).and_then(Value::as_f64).unwrap_or(0.0);
        let state = text(params, "/state");
        let Some(download) = self.downloads.get_mut(&guid) else {
            return Vec::new();
        };
        #[allow(clippy::cast_precision_loss)] // 100 MB is exact in an f64.
        let limit = downloads::LIMIT_BYTES as f64;
        match state.as_str() {
            "inProgress"
                if !download.too_big && bytes("totalBytes").max(bytes("receivedBytes")) > limit =>
            {
                download.too_big = true;
                vec![Step::Call {
                    method: "Browser.cancelDownload",
                    params: json!({ "guid": guid }),
                    session: None,
                }]
            }
            "completed" => {
                let Some(download) = self.downloads.remove(&guid) else {
                    return Vec::new();
                };
                vec![Step::Saved {
                    guid,
                    name: download.name,
                    page: download.page,
                }]
            }
            "canceled" => {
                let Some(download) = self.downloads.remove(&guid) else {
                    return Vec::new();
                };
                let message = if download.too_big {
                    "Downloads are limited to 100 MB."
                } else {
                    "Download canceled."
                };
                vec![Step::Tell(notice(&download.page, message))]
            }
            _ => Vec::new(),
        }
    }
}

fn navigated(routed: &RoutedPage) -> Step {
    Step::Tell(PageEvent::Navigated {
        page: routed.page.clone(),
        url: routed.url.clone(),
        title: routed.title.clone(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn router() -> Router {
        Router {
            pages: vec![RoutedPage {
                page: "p1".to_owned(),
                target: "T1".to_owned(),
                session: "S1".to_owned(),
                url: "about:blank".to_owned(),
                title: String::new(),
                loading: false,
                document: 0,
                frames: Frames::default(),
            }],
            ..Router::default()
        }
    }

    fn event(method: &str, session: Option<&str>, params: Value) -> PipeEvent {
        PipeEvent {
            method: method.to_owned(),
            params,
            session_id: session.map(str::to_owned),
        }
    }

    fn told(steps: &[Step]) -> Vec<String> {
        steps
            .iter()
            .map(|step| match step {
                Step::Tell(PageEvent::Cdp { page, method, .. }) => format!("{page} {method}"),
                Step::Tell(PageEvent::NewDocument { page }) => format!("{page} new document"),
                Step::Tell(PageEvent::Navigated { page, url, title }) => {
                    format!("{page} navigated {url} {title}")
                }
                Step::Tell(PageEvent::Crashed { page }) => format!("{page} crashed"),
                Step::Loaded(page) => format!("{page} loaded"),
                Step::Grace { page, document } => format!("{page} grace {document}"),
                Step::Call { method, .. } => format!("call {method}"),
                Step::Saved { guid, name, page } => format!("{page} saved {guid} as {name}"),
            })
            .collect()
    }

    #[test]
    fn a_link_to_another_app_is_told_and_another_binding_is_passed_on() {
        let mut router = router();
        let mut called = |name: &str| {
            router.route(&event(
                "Runtime.bindingCalled",
                Some("S1"),
                json!({ "name": name, "payload": "" }),
            ))
        };
        assert_eq!(told(&called(APP_LINK)), ["p1 Tj.notice"]);
        assert_eq!(told(&called("other")), ["p1 Runtime.bindingCalled"]);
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
    fn a_frame_in_its_own_process_is_followed_and_anything_else_attached_is_let_go() {
        let mut router = router();
        let frame =
            json!({ "sessionId": "F1", "targetInfo": { "type": "iframe", "targetId": "FR1" } });
        let steps = router.route(&event("Target.attachedToTarget", Some("S1"), frame));
        assert_eq!(
            told(&steps),
            [
                "call Target.setAutoAttach",
                "call DOM.enable",
                "call Emulation.setFocusEmulationEnabled"
            ]
        );
        assert!(
            steps
                .iter()
                .all(|step| matches!(step, Step::Call { session: Some(s), .. } if s == "F1"))
        );
        let nested =
            json!({ "sessionId": "F2", "targetInfo": { "type": "iframe", "targetId": "FR2" } });
        router.route(&event("Target.attachedToTarget", Some("F1"), nested));
        assert_eq!(
            router.frame_sessions.get("F2"),
            Some(&("F1".to_owned(), "FR2".to_owned()))
        );
        let worker =
            json!({ "sessionId": "W1", "targetInfo": { "type": "worker", "targetId": "W" } });
        let steps = router.route(&event("Target.attachedToTarget", Some("S1"), worker));
        assert_eq!(told(&steps), ["call Target.detachFromTarget"]);
        assert!(!router.frame_sessions.contains_key("W1"));
        // A frame going takes the frames inside it along.
        router.route(&event(
            "Target.detachedFromTarget",
            Some("S1"),
            json!({ "sessionId": "F1" }),
        ));
        assert!(router.frame_sessions.is_empty());
    }

    fn ax(id: &str, backend: u64, children: &[&str]) -> Value {
        json!({ "nodeId": id, "ignored": false, "backendDOMNodeId": backend, "childIds": children })
    }

    #[test]
    fn a_frames_tree_hangs_under_its_iframe_and_its_nodes_are_reached_in_the_frames_session() {
        let mut frames = Frames::default();
        let mut merged = vec![ax("1", 10, &["2"]), ax("2", 11, &[])];
        let child = vec![ax("1", 5, &["2"]), ax("2", 6, &[])];
        let frame = Frame {
            session: "F1".to_owned(),
            owner_session: "S1".to_owned(),
            owner: 11,
            parent: None,
        };
        assert!(frames.graft(&mut merged, child, "S1", frame));
        assert_eq!(merged.len(), 4);
        assert_eq!(merged[1]["childIds"], json!(["f0:1"]));
        assert_eq!(merged[2]["childIds"], json!(["f0:2"]));
        let button = merged[3]["backendDOMNodeId"].as_u64().unwrap();
        assert!(button >= FRAMED_ID);
        let mut params = json!({ "backendNodeId": button, "objectGroup": "g" });
        assert_eq!(
            frames.route("S1", &mut params),
            Ok(("F1".to_owned(), Some(0)))
        );
        assert_eq!(params["backendNodeId"], json!(6));
        let mut resolved = json!({ "object": { "objectId": "o1" } });
        frames.answered("DOM.resolveNode", Some(0), "S1", &mut resolved);
        assert_eq!(
            frames.route("S1", &mut json!({ "objectId": "o1" })),
            Ok(("F1".to_owned(), Some(0)))
        );
        let mut described = json!({ "node": { "backendNodeId": 6 } });
        frames.answered("DOM.describeNode", Some(0), "S1", &mut described);
        assert_eq!(described["node"]["backendNodeId"], json!(button));
        // The page's own nodes stay in its session; a made-up id of no frame in the snapshot is a stale ref.
        assert_eq!(
            frames.route("S1", &mut json!({ "backendNodeId": 10 })),
            Ok(("S1".to_owned(), None))
        );
        frames.rebuild();
        assert_eq!(
            frames.route("S1", &mut json!({ "backendNodeId": button })),
            Err(STALE)
        );
        // The next snapshot gives the node the same ref.
        let mut merged = vec![ax("1", 10, &["2"]), ax("2", 11, &[])];
        let frame = Frame {
            session: "F1".to_owned(),
            owner_session: "S1".to_owned(),
            owner: 11,
            parent: None,
        };
        assert!(frames.graft(
            &mut merged,
            vec![ax("1", 5, &["2"]), ax("2", 6, &[])],
            "S1",
            frame
        ));
        assert_eq!(merged[3]["backendDOMNodeId"].as_u64(), Some(button));
    }

    #[test]
    fn a_frame_in_the_pages_process_keeps_its_ids_and_is_not_hung_twice() {
        let mut frames = Frames::default();
        let mut merged = vec![ax("1", 10, &["2"]), ax("2", 11, &[])];
        let frame = Frame {
            session: "S1".to_owned(),
            owner_session: "S1".to_owned(),
            owner: 11,
            parent: None,
        };
        assert!(frames.graft(&mut merged, vec![ax("1", 20, &[])], "S1", frame.clone()));
        assert_eq!(merged[2]["backendDOMNodeId"], json!(20));
        assert_eq!(
            frames.route("S1", &mut json!({ "backendNodeId": 20 })),
            Ok(("S1".to_owned(), Some(0)))
        );
        assert!(!frames.graft(&mut merged, vec![ax("1", 20, &[])], "S1", frame));
        let lost = Frame {
            session: "S1".to_owned(),
            owner_session: "S1".to_owned(),
            owner: 99,
            parent: None,
        };
        assert!(!frames.graft(&mut merged, vec![ax("1", 30, &[])], "S1", lost));
        assert_eq!(merged.len(), 3);
    }

    #[test]
    fn a_documents_frames_are_its_own_frames_then_those_in_other_processes() {
        let tree = json!({ "frame": { "id": "M" }, "childFrames": [
            { "frame": { "id": "R" } },
            { "frame": { "id": "L" }, "childFrames": [{ "frame": { "id": "LL" } }] },
        ] });
        let remote = vec![
            ("F1".to_owned(), "S1".to_owned(), "R".to_owned()),
            ("F2".to_owned(), "S1".to_owned(), "U".to_owned()),
            ("F3".to_owned(), "S9".to_owned(), "X".to_owned()),
        ];
        assert_eq!(
            child_frames(&tree, None, "S1", &remote),
            [
                ("S1".to_owned(), "L".to_owned()),
                ("F1".to_owned(), "R".to_owned()),
                ("F2".to_owned(), "U".to_owned()),
            ]
        );
        assert_eq!(
            child_frames(&tree, Some("L"), "S1", &remote),
            [("S1".to_owned(), "LL".to_owned())]
        );
    }

    #[test]
    fn a_page_session_event_goes_to_its_page_and_an_unknown_session_is_dropped() {
        let mut router = router();
        let steps = router.route(&event(
            "Runtime.consoleAPICalled",
            Some("S1"),
            json!({ "type": "log" }),
        ));
        assert_eq!(told(&steps), ["p1 Runtime.consoleAPICalled"]);
        assert!(
            router
                .route(&event("Runtime.consoleAPICalled", Some("S9"), json!({})))
                .is_empty()
        );
    }

    #[test]
    fn a_main_frame_load_tells_new_document_then_loaded_with_the_address_and_title() {
        let mut router = router();
        let navigated = router.route(&event(
            "Page.frameNavigated",
            Some("S1"),
            json!({ "frame": { "id": "T1", "url": "https://example.com/" } }),
        ));
        assert_eq!(
            told(&navigated),
            ["p1 new document", "p1 Page.frameNavigated"]
        );
        router.route(&event(
            "Page.frameStartedLoading",
            Some("S1"),
            json!({ "frameId": "T1" }),
        ));
        let titled = json!({ "targetInfo": { "targetId": "T1", "url": "https://example.com/", "title": "Example" } });
        assert!(
            router
                .route(&event("Target.targetInfoChanged", None, titled))
                .is_empty()
        );
        let stopped = router.route(&event(
            "Page.frameStoppedLoading",
            Some("S1"),
            json!({ "frameId": "T1" }),
        ));
        assert_eq!(told(&stopped), ["p1 Page.frameStoppedLoading", "p1 loaded"]);
        let routed = router.page("p1");
        assert_eq!(
            routed.map(|p| (p.url.as_str(), p.title.as_str(), p.loading)),
            Some(("https://example.com/", "Example", false))
        );
    }

    #[test]
    fn a_page_that_never_goes_idle_loads_on_its_load_event_or_a_grace_after_its_document_is_parsed()
    {
        let mut router = router();
        let start = |router: &mut Router| {
            router.route(&event(
                "Page.frameStartedLoading",
                Some("S1"),
                json!({ "frameId": "T1" }),
            ));
            router.route(&event(
                "Page.frameNavigated",
                Some("S1"),
                json!({ "frame": { "id": "T1", "url": "https://example.com/news" } }),
            ));
        };
        start(&mut router);
        let parsed = router.route(&event("Page.domContentEventFired", Some("S1"), json!({})));
        assert_eq!(
            told(&parsed),
            ["p1 Page.domContentEventFired", "p1 grace 1"]
        );
        let fired = router.route(&event("Page.loadEventFired", Some("S1"), json!({})));
        assert_eq!(told(&fired), ["p1 Page.loadEventFired", "p1 loaded"]);
        // Loaded already: the grace finds nothing late, and a second load event is only forwarded.
        assert!(router.page_mut("p1").is_some_and(|p| !p.late(1)));
        assert_eq!(
            told(&router.route(&event("Page.loadEventFired", Some("S1"), json!({})))),
            ["p1 Page.loadEventFired"]
        );
        // A grace set for an earlier document does not end the next one's load; its own does.
        start(&mut router);
        assert!(router.page_mut("p1").is_some_and(|p| !p.late(1)));
        assert!(router.page_mut("p1").is_some_and(|p| p.late(2)));
        assert_eq!(router.page("p1").map(|p| p.loading), Some(false));
    }

    #[test]
    fn enter_goes_down_as_a_keystroke_that_types_a_carriage_return() {
        let down = real_enter(json!({
            "type": "rawKeyDown", "modifiers": 0, "key": "Enter", "code": "Enter", "windowsVirtualKeyCode": 13
        }));
        assert_eq!(
            down,
            json!({
                "type": "keyDown", "modifiers": 0, "key": "Enter", "code": "Enter", "windowsVirtualKeyCode": 13,
                "nativeVirtualKeyCode": 13, "text": "\r", "unmodifiedText": "\r"
            })
        );
        let up =
            real_enter(json!({ "type": "keyUp", "modifiers": 0, "key": "Enter", "code": "Enter" }));
        assert_eq!(up.get("text"), None);
        assert_eq!(up.get("nativeVirtualKeyCode"), Some(&json!(13)));
        // A shortcut (Control+Enter) types nothing, and other keys are left as they are.
        let chord = real_enter(json!({ "type": "rawKeyDown", "modifiers": 2, "key": "Enter" }));
        assert_eq!(chord.get("type"), Some(&json!("rawKeyDown")));
        let other = json!({ "type": "rawKeyDown", "modifiers": 0, "key": "Tab" });
        assert_eq!(real_enter(other.clone()), other);
    }

    #[test]
    fn a_subframe_does_not_count_as_the_page_loading() {
        let mut router = router();
        let child =
            json!({ "frame": { "id": "F2", "parentId": "T1", "url": "https://ads.example/" } });
        assert_eq!(
            told(&router.route(&event("Page.frameNavigated", Some("S1"), child))),
            ["p1 Page.frameNavigated"]
        );
        let stopped = router.route(&event(
            "Page.frameStoppedLoading",
            Some("S1"),
            json!({ "frameId": "F2" }),
        ));
        assert_eq!(told(&stopped), ["p1 Page.frameStoppedLoading"]);
        assert_eq!(
            router.page("p1").map(|p| p.url.as_str()),
            Some("about:blank")
        );
    }

    #[test]
    fn a_popup_of_a_bot_page_becomes_a_window_open_once_its_address_is_known() {
        let mut router = router();
        let created = json!({ "targetInfo": { "targetId": "T2", "type": "page", "url": "", "openerId": "T1" } });
        assert!(
            router
                .route(&event("Target.targetCreated", None, created))
                .is_empty()
        );
        let blank = json!({ "targetInfo": { "targetId": "T2", "url": "about:blank" } });
        assert!(
            router
                .route(&event("Target.targetInfoChanged", None, blank))
                .is_empty()
        );
        let real = json!({ "targetInfo": { "targetId": "T2", "url": "https://example.com/next" } });
        let steps = router.route(&event("Target.targetInfoChanged", None, real));
        assert_eq!(
            told(&steps),
            ["call Target.closeTarget", "p1 Tj.windowOpen"]
        );
        assert!(matches!(
            steps.get(1),
            Some(Step::Tell(PageEvent::Cdp { params, .. })) if params.contains("https://example.com/next")
        ));
        // A tab the person opens in Chrome is not the bot's.
        let own = json!({ "targetInfo": { "targetId": "T3", "type": "page", "url": "https://example.org/" } });
        assert!(
            router
                .route(&event("Target.targetCreated", None, own))
                .is_empty()
        );
    }

    #[test]
    fn a_page_closing_itself_or_crashing_is_told_to_the_engine() {
        let mut router = router();
        let crashed = router.route(&event(
            "Target.targetCrashed",
            None,
            json!({ "targetId": "T1" }),
        ));
        assert_eq!(told(&crashed), ["p1 crashed", "call Page.reload"]);
        let gone = router.route(&event(
            "Target.targetDestroyed",
            None,
            json!({ "targetId": "T1" }),
        ));
        assert_eq!(told(&gone), ["p1 Tj.windowClose"]);
        assert!(router.pages.is_empty());
    }

    #[test]
    fn a_download_over_the_limit_is_cancelled_and_a_finished_one_is_saved_under_its_name() {
        let mut router = router();
        let begin = |guid: &str| {
            event(
                "Browser.downloadWillBegin",
                None,
                json!({ "frameId": "T1", "guid": guid, "suggestedFilename": "report.pdf" }),
            )
        };
        router.route(&begin("g1"));
        let big = json!({ "guid": "g1", "state": "inProgress", "totalBytes": 200.0 * 1024.0 * 1024.0, "receivedBytes": 1.0 });
        assert_eq!(
            told(&router.route(&event("Browser.downloadProgress", None, big))),
            ["call Browser.cancelDownload"]
        );
        let canceled = router.route(&event(
            "Browser.downloadProgress",
            None,
            json!({ "guid": "g1", "state": "canceled" }),
        ));
        assert!(matches!(
            canceled.first(),
            Some(Step::Tell(PageEvent::Cdp { params, .. })) if params.contains("100 MB")
        ));
        router.route(&begin("g2"));
        let done = router.route(&event(
            "Browser.downloadProgress",
            None,
            json!({ "guid": "g2", "state": "completed" }),
        ));
        assert_eq!(told(&done), ["p1 saved g2 as report.pdf"]);
    }

    #[test]
    fn a_finished_download_lands_in_browser_files_under_a_safe_name() {
        let home =
            std::env::temp_dir().join(format!("tjommie-chrome-download-{}", uuid::Uuid::new_v4()));
        let folder = downloads::contained_folder(&home, "browser-files").unwrap_or_default();
        assert!(std::fs::write(folder.join("guid-1"), b"pdf").is_ok());
        assert!(save_download(&home, "guid-1", "../../evil/report.pdf").is_ok());
        let names: Vec<String> = std::fs::read_dir(&folder)
            .map(|entries| {
                entries
                    .filter_map(Result::ok)
                    .map(|e| e.file_name().to_string_lossy().into_owned())
                    .collect()
            })
            .unwrap_or_default();
        assert_eq!(names.len(), 1);
        assert!(
            names.iter().all(|name| name.ends_with("-report.pdf")),
            "{names:?}"
        );
        let _ = std::fs::remove_dir_all(&home);
    }
}
