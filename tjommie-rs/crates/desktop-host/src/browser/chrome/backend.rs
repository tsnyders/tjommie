//! The Chrome backend of the Mac engine (plan B4): each bot's pages live in that bot's own Google Chrome, driven over
//! `--remote-debugging-pipe` ([`super::pipe`], [`super::launch`]). It answers the engine's helper requests
//! ([`ToHelper`]) and raises the helper's events ([`FromHelper`]), so the engine, its tools and its commands run
//! unchanged on Chrome: the tools' DevTools calls go straight through, since Chrome speaks CDP natively.
//!
//! Pipe calls block, so each runs on a short-lived thread and the UI thread awaits its answer; a Chrome is closed on a
//! thread too (closing waits up to 5 s). Each Chrome's events come through a thread into a UI task.

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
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
use crate::browser::downloads;
use crate::browser::webkit::client::{self, Answer, Event};
use crate::browser::webkit::shim;
use crate::browser::webkit::wire::{FromHelper, Nav, ToHelper};

/// What the phone's page mirror says when the bot's pages are in Chrome.
pub const NO_MIRROR: &str = "The phone's page mirror needs the WebKit browser; this Mac runs the agent browser on Google Chrome.";
/// How long a navigation may take before `navigate` answers with the page's loading state. Real sites never stop
/// loading (ads, trackers, long polls), so a navigation finishes on the load event, or [`LOAD_GRACE`] after the
/// document is parsed; this bound leaves the tool time to snapshot the page within its 30 seconds.
const NAVIGATION_WAIT: Duration = Duration::from_secs(15);
/// How long a parsed document's late load event is waited for before the page counts as loaded.
const LOAD_GRACE: Duration = Duration::from_secs(3);
/// How long a page that stopped loading is given to say its title (a dialog holds the page's scripts).
const TITLE_WAIT: Duration = Duration::from_secs(2);
/// More Chrome exits than this within the crash window, and the backend stays down.
const CRASH_LIMIT: usize = 3;

type Listener = Rc<dyn Fn(Event)>;

/// What the engine gives the backend.
pub struct Setup {
    /// The Chrome executable (`engine_select::installed_chrome`).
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
    in_flight: Cell<usize>,
    generation: Cell<u64>,
    crashes: RefCell<Vec<Instant>>,
    stopped: RefCell<Option<String>>,
    /// One Chrome starts at a time, so two pages of a new bot never start two.
    launching: futures::lock::Mutex<()>,
}

/// Runs blocking work on a thread of its own and awaits its result.
async fn off_thread<T: Send + 'static>(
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

/// Closes a Chrome without blocking the UI thread.
async fn close(chrome: Arc<Chrome>) {
    let _ = off_thread(move || drop(chrome)).await;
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
            in_flight: Cell::new(0),
            generation: Cell::new(0),
            crashes: RefCell::new(Vec::new()),
            stopped: RefCell::new(None),
            launching: futures::lock::Mutex::new(()),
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

    /// Whether a request is in progress.
    pub fn busy(&self) -> bool {
        self.in_flight.get() > 0
    }

    /// A running Chrome's process id.
    pub fn pid(&self) -> Option<u32> {
        self.bots
            .borrow()
            .values()
            .next()
            .map(|running| running.chrome.pid())
    }

    /// Closes every Chrome.
    pub async fn shutdown(self: &Rc<Self>) {
        let running: Vec<Running> = self.bots.borrow_mut().drain().map(|(_, r)| r).collect();
        self.pages.borrow_mut().clear();
        self.waiters.borrow_mut().clear();
        for running in running {
            close(running.chrome).await;
        }
    }

    /// Removes the bot's Chrome profile (its browser must be closed).
    pub async fn remove_profile(&self, bot: &str) -> Result<(), String> {
        let profile = launch::profile_dir(&self.setup.data_root, bot).map_err(|e| e.to_string())?;
        off_thread(move || match std::fs::remove_dir_all(&profile) {
            Err(error) if error.kind() != std::io::ErrorKind::NotFound => Err(error.to_string()),
            _ => Ok(()),
        })
        .await?
    }

    /// One helper request, answered by Chrome.
    pub async fn request(self: &Rc<Self>, body: ToHelper) -> Result<Answer, String> {
        if let Some(why) = self.stopped.borrow().clone() {
            return Err(why);
        }
        self.in_flight.set(self.in_flight.get() + 1);
        let answer = self.answer(body).await;
        self.in_flight.set(self.in_flight.get().saturating_sub(1));
        answer
    }

    async fn answer(self: &Rc<Self>, body: ToHelper) -> Result<Answer, String> {
        match body {
            ToHelper::OpenPage { page, bot, url, .. } => {
                self.open_page(page, bot, &url).await.map(|()| done())
            }
            ToHelper::ClosePage { page } => self.close_page(&page).await.map(|()| done()),
            ToHelper::Cdp {
                page,
                method,
                params,
            } => self.cdp(&page, &method, &params).await.map(Answer::Text),
            ToHelper::Ui { page, nav } => self.ui(&page, nav).await.map(Answer::Text),
            ToHelper::Snapshot { page, width } => {
                self.snapshot(&page, width).await.map(Answer::Bytes)
            }
            ToHelper::Mirror { .. } | ToHelper::Resource { .. } => Err(NO_MIRROR.to_owned()),
            ToHelper::Stats => Err("Chrome has no helper to report on".to_owned()),
            // Chrome shows its own window: there is no layer to place, no input to forward and no sleep to set.
            ToHelper::Hello { .. }
            | ToHelper::SetNeed { .. }
            | ToHelper::ClearStore { .. }
            | ToHelper::Place { .. }
            | ToHelper::Person { .. }
            | ToHelper::ShowWindow { .. }
            | ToHelper::Shutdown => Ok(done()),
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
            Step::Tell(event) => self.tell(Event::Helper(event)),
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
                self.tell(Event::Helper(notice(&page, &message)));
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
            self.tell(Event::Helper(event));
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
        for page in running.router.pages.iter().map(|p| &p.page) {
            self.pages.borrow_mut().remove(page);
            self.waiters.borrow_mut().remove(page);
        }
        close(running.chrome).await;
        let crashes = client::count_crash(&mut self.crashes.borrow_mut(), (self.setup.clock)());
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
            (routed, running.router.pages.is_empty())
        };
        if last {
            let running = self.bots.borrow_mut().remove(&bot);
            if let Some(running) = running {
                close(running.chrome).await;
            }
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

    /// A DevTools call from a tool. The helper's own `Tj.` methods that Chrome needs are done here.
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
        // WebKit's pictures are PNG or JPEG: Chrome refuses the same formats, so a bot sees one browser.
        // Enter as a real keystroke, so a form submits on it.
        let params = if method == "Input.dispatchKeyEvent" {
            real_enter(params)
        } else {
            params
        };
        if method == "Page.captureScreenshot" {
            shim::jpeg_format(params.get("format").and_then(Value::as_str))?;
        }
        if method == "Tj.setDownloadFolder" {
            return self
                .set_download_folder(page, &text(&params, "/home"))
                .await;
        }
        if method.starts_with("Tj.") {
            return Err(format!("{method} is not supported on Google Chrome"));
        }
        self.page_call(page, method, params)
            .await
            .map(|reply| reply.to_string())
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

    /// The person's and the bot's navigation: `"true"` once a navigation finished, as the helper answers.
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

fn notice(page: &str, message: &str) -> FromHelper {
    FromHelper::CdpEvent {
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
    /// Tell the engine, as the helper would.
    Tell(FromHelper),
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
        Some(self.pages.remove(at))
    }

    fn by_target(&mut self, target: &str) -> Option<&mut RoutedPage> {
        self.pages.iter_mut().find(|p| p.target == target)
    }

    fn route(&mut self, event: &PipeEvent) -> Vec<Step> {
        let params = &event.params;
        match event.session_id.as_deref() {
            Some(session) => self.page_event(session, &event.method, params),
            None => self.browser_event(&event.method, params),
        }
    }

    fn page_event(&mut self, session: &str, method: &str, params: &Value) -> Vec<Step> {
        let Some(routed) = self.pages.iter_mut().find(|p| p.session == session) else {
            return Vec::new();
        };
        let page = routed.page.clone();
        let main = text(params, "/frameId") == routed.target;
        let forward = Step::Tell(FromHelper::CdpEvent {
            page: page.clone(),
            method: method.to_owned(),
            params: params.to_string(),
        });
        match method {
            "Page.frameNavigated" if params.pointer("/frame/parentId").is_none() => {
                routed.url = text(params, "/frame/url") + &text(params, "/frame/urlFragment");
                routed.document += 1;
                vec![Step::Tell(FromHelper::NewDocument { page }), forward]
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
                vec![Step::Tell(FromHelper::CdpEvent {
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
                    Step::Tell(FromHelper::PageCrashed {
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
            Step::Tell(FromHelper::CdpEvent {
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
    Step::Tell(FromHelper::Navigated {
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
                Step::Tell(FromHelper::CdpEvent { page, method, .. }) => format!("{page} {method}"),
                Step::Tell(FromHelper::NewDocument { page }) => format!("{page} new document"),
                Step::Tell(FromHelper::Navigated { page, url, title }) => {
                    format!("{page} navigated {url} {title}")
                }
                Step::Tell(FromHelper::PageCrashed { page }) => format!("{page} crashed"),
                Step::Tell(other) => format!("{other:?}"),
                Step::Loaded(page) => format!("{page} loaded"),
                Step::Grace { page, document } => format!("{page} grace {document}"),
                Step::Call { method, .. } => format!("call {method}"),
                Step::Saved { guid, name, page } => format!("{page} saved {guid} as {name}"),
            })
            .collect()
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
            Some(Step::Tell(FromHelper::CdpEvent { params, .. })) if params.contains("https://example.com/next")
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
            Some(Step::Tell(FromHelper::CdpEvent { params, .. })) if params.contains("100 MB")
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
