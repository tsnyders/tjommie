//! The Mac engine: each bot's pages run in a Chrome of its own ([`own`], never the person's), driven over CDP ([`ChromeBackend`], plans B4
//! and B9), invisibly. The panel paints the page's screencast and sends the person's input back, and the phone gets the
//! same frames. Without Chrome the browser stays off with [`NEED_CHROME`].
//!
//! This file has the tool path (opening a bot's browser, a tool's tab with DevTools-shaped calls: `TabHandle::call` and
//! `cdp`, the same shape as on Windows), who controls the browser, the bot's and the person's page commands (navigation,
//! history, tabs, dialogs), the automation session the tools run in, private interactions and vault fills. The panel and
//! the live stream are in [`live`].

use std::cell::{Cell, RefCell};
use std::collections::{HashMap, HashSet};
use std::future::Future;
use std::path::PathBuf;
use std::rc::{Rc, Weak};
use std::sync::Arc;
use std::time::{Duration, Instant};

use futures::channel::oneshot;
use futures::future::{Either, LocalBoxFuture};
use protocol::browser::{
    BrowserControl, BrowserDialog, BrowserState, BrowserTab, HistoryAction, TabAction,
};
use protocol::native_browser::{
    NativeBrowserCommand, NativeBrowserHostCommand, NativeBrowserRemoteCommand,
    NativeBrowserStreamMessage, NativeBrowserUiCommand,
};
use protocol::vault::{LoginOrigin, VaultFillTarget};
use serde::Deserialize;
use tokio::sync::{Mutex as QueueMutex, OwnedMutexGuard};

use super::{
    Actor, BotEvent, BotSnapshot, Check, DeleteOutcome, EngineConfig, EngineError, HostEvent,
    LOCAL, Notification, Panel, PruneReport, Reply, Shield, ToolView, VaultFinish, png_size,
};
use crate::browser::access::{Access, Ticket};
use crate::browser::cdp::{self, CdpError, Method};
use crate::browser::chrome::backend::{
    self as chrome_backend, Chromes as ChromeBackend, off_thread,
};
use crate::browser::chrome::own;
use crate::browser::chrome::stores::Stores;
use crate::browser::chrome::wire::{Answer, Event, Nav, PageEvent, PersonInput, Request};
use crate::browser::keyboard::Chord;
use crate::browser::policy;
use crate::browser::{BotIdentity, ComError};
use crate::vault::fill::{self, FillError, LoginFields};
use crate::vault::storage::VaultSecret;

mod live;
mod sign_in;

/// What a part of the engine that later slices bring answers meanwhile.
pub const NOT_YET: &str = "This part of the agent browser is not on the Mac yet.";
/// What asking for the page mirror says: only the Windows browser records its page.
const NO_MIRROR: &str =
    "This Mac has no page mirror of its agent browser; watch its picture stream instead.";
/// A bot's browser closes this long after the bot stopped working, and so does what is left of Chrome without a bot.
const IDLE_CLOSE: Duration = Duration::from_secs(60);
/// The same while the person has control: they may have left something half done.
const IDLE_CLOSE_HELD: Duration = Duration::from_secs(10 * 60);
/// The width of a preview picture, in points.
const PREVIEW_WIDTH: u32 = 640;
/// A browser may have this many tabs open at once.
const TAB_LIMIT: usize = 30;
/// The state's addresses and titles are cut to these lengths, as on Windows.
const URL_CHARS: usize = 8192;
const TITLE_CHARS: usize = 1024;
/// A dialog's message and default text are cut to this length.
const DIALOG_CHARS: usize = 10_000;
/// Each step of entering a private interaction must answer within this.
const PRIVATE_LIMIT: Duration = Duration::from_secs(1);

type Sink = Rc<dyn Fn(&'static str, String)>;

/// What the desktop knows of one page: its address (to reopen it after a restart) and who listens to it.
struct TabState {
    url: RefCell<String>,
    title: RefCell<String>,
    loading: Cell<bool>,
    file_chooser: Cell<bool>,
    sinks: RefCell<Vec<(Vec<&'static str>, Sink)>>,
    new_document: RefCell<Vec<Box<dyn FnMut()>>>,
}

impl TabState {
    fn new(url: &str) -> Rc<Self> {
        Rc::new(Self {
            url: RefCell::new(url.to_owned()),
            title: RefCell::new(String::new()),
            loading: Cell::new(true),
            file_chooser: Cell::new(false),
            sinks: RefCell::new(Vec::new()),
            new_document: RefCell::new(Vec::new()),
        })
    }

    fn heard(&self, method: &str, params: String) {
        let sinks: Vec<(&'static str, Sink)> = self
            .sinks
            .borrow()
            .iter()
            .filter_map(|(names, sink)| {
                names
                    .iter()
                    .find(|name| **name == method)
                    .map(|name| (*name, sink.clone()))
            })
            .collect();
        for (name, sink) in sinks {
            sink(name, params.clone());
        }
    }

    fn new_document(&self) {
        self.loading.set(true);
        let mut callbacks = std::mem::take(&mut *self.new_document.borrow_mut());
        for callback in &mut callbacks {
            callback();
        }
        let mut kept = self.new_document.borrow_mut();
        callbacks.append(&mut kept);
        *kept = callbacks;
    }
}

struct Tab {
    page: String,
    state: Rc<TabState>,
}

struct Bot {
    store: String,
    /// The bot's home folder: its downloads go to `browser-files` there.
    home: String,
    tabs: Vec<Tab>,
    active: usize,
    /// A new id each time the bot's browser opens: commands aimed at an older one are refused.
    generation: String,
    access: Access,
    revision: u64,
    viewport_revision: u64,
    /// Commands running or queued (`busy` in the state).
    busy: u32,
    /// A hand-over of control is in progress.
    handover: u32,
    dialog: Option<BrowserDialog>,
    /// The private login interaction in progress, if any (the vault's fill).
    login: Option<LoginState>,
    /// A bot's commands run one at a time, in the order they arrived.
    queue: Arc<QueueMutex<()>>,
    /// The panel shows this bot's page (plan B3): its frames keep coming.
    shown: bool,
    /// The page's screencast, its watchers and the input held on it (Chrome).
    live: live::Live,
    /// When something last needed this browser ([`Engine::idle_bot`]).
    used: Instant,
}

/// What a private login interaction holds between its steps.
struct LoginState {
    fields: LoginFields,
    private_epoch: u64,
    control_epoch: u64,
    page_id: String,
}

pub struct Engine {
    weak: Weak<Self>,
    config: EngineConfig,
    /// Shared with the tabs' handles.
    backend: Rc<ChromeBackend>,
    spawn: Rc<dyn Fn(LocalBoxFuture<'static, ()>)>,
    stores: RefCell<Stores>,
    bots: RefCell<HashMap<String, Bot>>,
    /// Page id → (bot id, page state), for the backend's events.
    pages: RefCell<HashMap<String, (String, Rc<TabState>)>>,
    last_used: Cell<Instant>,
    /// Each remote controller that spoke to this engine, and until when it is refused after disconnecting.
    remotes: RefCell<HashMap<String, Option<Instant>>>,
    /// The bots whose person signs in through an ordinary Chrome window, with what tells it they are done (used once).
    signing: RefCell<HashMap<String, Option<oneshot::Sender<()>>>>,
    /// The browser every bot runs in ([`own::executable`]), there or not.
    browser: PathBuf,
    /// While the browser is being downloaded: the bots that asked for it.
    fetching: RefCell<Option<HashSet<String>>>,
    /// The bots at work, whose browsers stay open.
    working: RefCell<HashSet<String>>,
    /// The addresses and the active one of each browser that closed because its bot was idle, for its next opening.
    closed: RefCell<HashMap<String, (Vec<String>, usize)>>,
    /// Held while an idle browser closes, so it does not open again on a profile still in use.
    closing: QueueMutex<()>,
    _events: async_channel::Sender<HostEvent>,
    notify: async_channel::Sender<Notification>,
}

fn not_yet() -> EngineError {
    EngineError::refused(NOT_YET)
}

fn kept(error: std::io::Error) -> EngineError {
    EngineError::Window(format!("Could not keep the bot's browser data: {error}"))
}

fn run_check(check: Option<Check<'_>>) -> Result<(), EngineError> {
    check.map_or(Ok(()), |check| check())
}

fn closed_tab() -> EngineError {
    EngineError::refused("That browser tab is closed.")
}

fn fill_refused(error: FillError) -> EngineError {
    EngineError::Refused(error.to_string())
}

fn fill_changed(error: EngineError) -> FillError {
    FillError::Changed(error.to_string())
}

fn cut(text: &str, chars: usize) -> String {
    text.chars().take(chars).collect()
}

/// What Chrome says when a page opens a JavaScript dialog.
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct DialogOpening {
    #[serde(rename = "type")]
    kind: String,
    message: String,
    #[serde(default)]
    default_prompt: String,
}

#[derive(Deserialize)]
struct WindowOpen {
    url: String,
}

#[derive(Deserialize)]
struct PageNotice {
    message: String,
}

impl Engine {
    /// Starts the engine (not Chrome: it starts with the first page). Refused for a root the build may not use, and
    /// without a UI task runner.
    pub fn new(
        config: EngineConfig,
        events: async_channel::Sender<HostEvent>,
        notify: async_channel::Sender<Notification>,
    ) -> Result<Rc<Self>, EngineError> {
        crate::owner_safety::assert_root_allowed(&config.user_data_folder, &config.identity)
            .map_err(|refused| EngineError::Refused(refused.0))?;
        let spawn = config
            .spawn
            .clone()
            .ok_or_else(|| EngineError::refused("The Mac browser needs the app's task runner."))?;
        let browser = own::executable(&stores_folder(&config));
        log::info!("browser engine: Chrome, using {}", browser.display());
        let stores = Stores::load(&stores_folder(&config));
        let now = (config.clock)();
        let backend = ChromeBackend::new(chrome_backend::Setup {
            chrome: browser.clone(),
            data_root: stores_folder(&config),
            sleep: config.sleep.clone(),
            clock: config.clock.clone(),
            spawn: spawn.clone(),
        });
        Ok(Rc::new_cyclic(|weak: &Weak<Self>| {
            backend.listen(listener_of(weak));
            Self {
                weak: weak.clone(),
                config,
                backend,
                spawn,
                stores: RefCell::new(stores),
                bots: RefCell::new(HashMap::new()),
                pages: RefCell::new(HashMap::new()),
                last_used: Cell::new(now),
                remotes: RefCell::new(HashMap::new()),
                signing: RefCell::new(HashMap::new()),
                browser,
                fetching: RefCell::new(None),
                working: RefCell::new(HashSet::new()),
                closed: RefCell::new(HashMap::new()),
                closing: QueueMutex::new(()),
                _events: events,
                notify,
            }
        }))
    }

    fn now(&self) -> Instant {
        (self.config.clock)()
    }

    fn touch(&self) {
        self.last_used.set(self.now());
    }

    fn heard(&self, event: Event) {
        match event {
            Event::Page(PageEvent::Cdp {
                page,
                method,
                params,
            }) => {
                self.page_event(&page, &method, &params);
                if let Some(state) = self.state_of(&page) {
                    state.heard(&method, params);
                }
            }
            Event::Page(PageEvent::NewDocument { page }) => {
                if let Some(state) = self.state_of(&page) {
                    state.new_document();
                }
            }
            Event::Page(PageEvent::Navigated { page, url, title }) => {
                if let Some(state) = self.state_of(&page) {
                    *state.url.borrow_mut() = url;
                    *state.title.borrow_mut() = title;
                    state.loading.set(false);
                }
                if let Some(bot) = self.bot_of_page(&page) {
                    self.changed(&bot);
                }
            }
            Event::Page(PageEvent::Crashed { page }) => {
                log::warn!("a bot's page crashed and is reloading ({page})");
            }
            Event::Restarted => {
                if let Some(engine) = self.weak.upgrade() {
                    (self.spawn)(Box::pin(async move { engine.reopen().await }));
                }
            }
            Event::Stopped(why) => log::error!("{why}"),
        }
    }

    fn bot_of_page(&self, page: &str) -> Option<String> {
        self.pages.borrow().get(page).map(|(bot, _)| bot.clone())
    }

    /// The page's own events: a dialog, a notice, a page that opens or closes a window.
    fn page_event(&self, page: &str, method: &str, params: &str) {
        let Some(bot) = self.bot_of_page(page) else {
            return;
        };
        match method {
            "Page.screencastFrame" => self.screencast_frame(&bot, page, params),
            "Page.javascriptDialogOpening" => {
                let Ok(opening) = serde_json::from_str::<DialogOpening>(params) else {
                    return;
                };
                if let Some(open) = self.bots.borrow_mut().get_mut(&bot) {
                    open.dialog = Some(BrowserDialog {
                        page_id: page.to_owned(),
                        kind: opening.kind,
                        message: cut(&opening.message, DIALOG_CHARS),
                        default_value: cut(&opening.default_prompt, DIALOG_CHARS),
                    });
                }
                self.changed(&bot);
            }
            // Chrome says when a dialog closes, also when the person answers it in Chrome's own window.
            "Page.javascriptDialogClosed" => {
                let closed = self.bots.borrow_mut().get_mut(&bot).is_some_and(|open| {
                    let ours = open
                        .dialog
                        .as_ref()
                        .is_some_and(|dialog| dialog.page_id == page);
                    if ours {
                        open.dialog = None;
                    }
                    ours
                });
                if closed {
                    self.changed(&bot);
                }
            }
            "Tj.notice" => {
                if let Ok(notice) = serde_json::from_str::<PageNotice>(params) {
                    self.notice_bot(&bot, &notice.message);
                }
            }
            "Tj.windowOpen" => {
                let Ok(open) = serde_json::from_str::<WindowOpen>(params) else {
                    return;
                };
                if let Some(engine) = self.weak.upgrade() {
                    (self.spawn)(Box::pin(async move {
                        engine.window_open(&bot, &open.url).await
                    }));
                }
            }
            "Tj.windowClose" => {
                if let Some(engine) = self.weak.upgrade() {
                    let page = page.to_owned();
                    (self.spawn)(Box::pin(async move {
                        engine.destroy_tab(&bot, &page).await;
                        engine.changed(&bot);
                    }));
                }
            }
            _ => {}
        }
    }

    /// `window.open` or a `target=_blank` link: the address opens in a new tab of the bot.
    async fn window_open(&self, bot: &str, url: &str) {
        // Nothing opens on its own while the person is in a private interaction.
        if self
            .bots
            .borrow()
            .get(bot)
            .is_none_or(|open| open.access.private_active())
        {
            return;
        }
        let url = match policy::native_browser_url(url) {
            Ok(url) => url,
            Err(error) => {
                self.notice_bot(bot, &error.to_string());
                return;
            }
        };
        match self.add_tab(bot, &url).await {
            Ok(_) => self.changed(bot),
            Err(error) => self.notice_bot(
                bot,
                &format!("The browser could not open a new tab: {error}"),
            ),
        }
    }

    fn state_of(&self, page: &str) -> Option<Rc<TabState>> {
        self.pages
            .borrow()
            .get(page)
            .map(|(_, state)| state.clone())
    }

    async fn request(&self, body: Request) -> Result<Answer, ComError> {
        self.touch();
        self.backend.request(body).await.map_err(ComError)
    }

    /// Opens a page in its bot's Chrome and tells it the bot's download folder.
    async fn open_page(&self, page: &str, url: &str) -> Result<(), ComError> {
        let bot = self.bot_of_page(page).unwrap_or_default();
        let home = self
            .bots
            .borrow()
            .get(&bot)
            .map(|open| open.home.clone())
            .unwrap_or_default();
        self.request(Request::OpenPage {
            page: page.to_owned(),
            bot,
            url: url.to_owned(),
        })
        .await?;
        if home.is_empty() {
            return Ok(());
        }
        self.request(Request::Cdp {
            page: page.to_owned(),
            method: "Tj.setDownloadFolder".to_owned(),
            params: serde_json::json!({ "home": home }).to_string(),
        })
        .await
        .map(|_| ())
    }

    /// After a crash: every bot's pages again, at their last addresses, in their profiles (so still signed in). A tool
    /// that was running got "browser restarted, try again".
    async fn reopen(self: Rc<Self>) {
        let pages: Vec<(String, String)> = self
            .bots
            .borrow()
            .values()
            .flat_map(|bot| &bot.tabs)
            .map(|tab| (tab.page.clone(), tab.state.url.borrow().clone()))
            .collect();
        for (page, url) in pages {
            if let Err(error) = self.open_page(&page, &url).await {
                log::error!("could not reopen a bot's page after the browser restarted: {error}");
            }
        }
    }

    fn active_page(&self, bot: &str) -> Option<(String, Rc<TabState>)> {
        let bots = self.bots.borrow();
        let bot = bots.get(bot)?;
        let tab = bot.tabs.get(bot.active)?;
        Some((tab.page.clone(), tab.state.clone()))
    }

    fn handle(&self, page: String, state: Rc<TabState>) -> TabHandle {
        TabHandle {
            backend: self.backend.clone(),
            page,
            state,
        }
    }

    fn tab_of(&self, bot: &str, id: &str) -> Result<TabHandle, EngineError> {
        let bots = self.bots.borrow();
        let tab = bots
            .get(bot)
            .and_then(|bot| bot.tabs.iter().find(|tab| tab.page == id))
            .ok_or(EngineError::NotOpen)?;
        Ok(self.handle(tab.page.clone(), tab.state.clone()))
    }

    /// The bot's active page, opening its browser at the start address first if it is not open.
    async fn ensure_open(&self, bot: &BotIdentity) -> Result<String, EngineError> {
        if self.signing.borrow().contains_key(&bot.id) {
            return Err(EngineError::refused(sign_in::SIGNING_IN));
        }
        if !self.bots.borrow().contains_key(&bot.id) {
            drop(self.closing.lock().await);
        }
        if let Some(open) = self.bots.borrow_mut().get_mut(&bot.id) {
            open.used = self.now();
        }
        if let Some((page, _)) = self.active_page(&bot.id) {
            return Ok(page);
        }
        if self.bots.borrow().contains_key(&bot.id) {
            // Its last tab was closed: a new one at the start address.
            let url = self.config.start_url.clone();
            return self.add_tab(&bot.id, &url).await;
        }
        let (urls, active) = self.pages_to_open(&bot.id);
        let page = self.open_at(bot, &urls, active).await?;
        self.closed.borrow_mut().remove(&bot.id);
        Ok(page)
    }

    /// The addresses a closed browser opens with, and which of them is in front: what it had when it closed idle.
    fn pages_to_open(&self, id: &str) -> (Vec<String>, usize) {
        let closed = self.closed.borrow().get(id).cloned();
        closed
            .filter(|(urls, active)| *active < urls.len())
            .unwrap_or_else(|| (vec![self.config.start_url.clone()], 0))
    }

    /// Refuses while the browser is not there, and starts its download. Each bot refused hears how that ended.
    fn browser_ready(&self, id: &str) -> Result<(), EngineError> {
        if self.browser.is_file() {
            return Ok(());
        }
        let started = self.fetching.borrow().is_some();
        self.fetching
            .borrow_mut()
            .get_or_insert_default()
            .insert(id.to_owned());
        if !started {
            let (engine, root) = (self.weak.clone(), stores_folder(&self.config));
            (self.spawn)(Box::pin(async move {
                let installed = off_thread(move || own::install(&root)).await;
                let message = match installed {
                    Ok(Ok(())) => own::READY,
                    Ok(Err(message)) => message,
                    Err(error) => {
                        log::error!("could not fetch the agent browser: {error}");
                        own::NOT_INSTALLED
                    }
                };
                if let Some(engine) = engine.upgrade() {
                    for id in engine.fetching.take().unwrap_or_default() {
                        engine.notice_bot(&id, message);
                    }
                }
            }));
        }
        Err(EngineError::refused(own::DOWNLOADING))
    }

    /// Opens the bot's browser, which is closed, with a page at each of `urls` and the `active` one in front.
    async fn open_at(
        &self,
        bot: &BotIdentity,
        urls: &[String],
        active: usize,
    ) -> Result<String, EngineError> {
        self.browser_ready(&bot.id)?;
        let pages = self.add_bot(bot, urls, active)?;
        let opened = match pages.iter().zip(urls).nth(active) {
            Some((page, url)) => {
                let opened = self.open_page(page, url).await;
                opened.map(|()| page.clone()).map_err(EngineError::Com)
            }
            None => Err(EngineError::refused("There is no page to open.")),
        };
        let front = match opened {
            Ok(front) => front,
            Err(error) => {
                let mut bots = self.bots.borrow_mut();
                // Closed and opened again meanwhile, the record is the newer browser's.
                let ours = |open: &Bot| open.tabs.iter().any(|tab| pages.contains(&tab.page));
                if bots.get(&bot.id).is_some_and(ours) {
                    bots.remove(&bot.id);
                }
                for page in &pages {
                    self.pages.borrow_mut().remove(page);
                }
                return Err(error);
            }
        };
        for (index, (page, url)) in pages.iter().zip(urls).enumerate() {
            if index != active
                && let Err(error) = self.open_page(page, url).await
            {
                log::warn!("could not open a tab again: {error}");
                self.destroy_tab(&bot.id, page).await;
            }
        }
        Ok(front)
    }

    /// Records the bot's browser as open with a page at each of `urls`, and returns the pages' ids.
    fn add_bot(
        &self,
        bot: &BotIdentity,
        urls: &[String],
        active: usize,
    ) -> Result<Vec<String>, EngineError> {
        let store = self.stores.borrow_mut().store_for(&bot.id).map_err(kept)?;
        let tab = |url: &String| Tab {
            page: uuid::Uuid::new_v4().to_string(),
            state: TabState::new(url),
        };
        let tabs: Vec<Tab> = urls.iter().map(tab).collect();
        let ids: Vec<String> = tabs.iter().map(|tab| tab.page.clone()).collect();
        self.pages.borrow_mut().extend(
            tabs.iter()
                .map(|tab| (tab.page.clone(), (bot.id.clone(), tab.state.clone()))),
        );
        self.bots.borrow_mut().insert(
            bot.id.clone(),
            Bot {
                store,
                home: bot.home_folder.clone(),
                tabs,
                active,
                generation: uuid::Uuid::new_v4().to_string(),
                access: Access::default(),
                revision: 0,
                viewport_revision: 0,
                busy: 0,
                handover: 0,
                dialog: None,
                login: None,
                queue: Arc::new(QueueMutex::new(())),
                shown: false,
                live: live::Live::default(),
                used: self.now(),
            },
        );
        Ok(ids)
    }

    pub fn profile_root(&self) -> PathBuf {
        stores_folder(&self.config)
    }

    /// The bots that have a data store.
    pub fn profile_folders(&self) -> Result<Vec<String>, EngineError> {
        Ok(self.stores.borrow().bots())
    }

    pub async fn open(self: &Rc<Self>, bot: &BotIdentity) -> Result<(), EngineError> {
        self.ensure_open(bot).await.map(|_| ())
    }

    /// Opens the bot's browser if need be, for a tool.
    pub async fn begin_tool(self: &Rc<Self>, bot: &BotIdentity) -> Result<ToolGuard, EngineError> {
        self.ensure_open(bot).await?;
        Ok(ToolGuard {
            engine: self.clone(),
            bot: bot.id.clone(),
        })
    }

    pub fn set_streaming(&self, _id: &str, _on: bool) -> Result<(), EngineError> {
        Err(not_yet())
    }

    /// Closes the bot's browser and removes its Chrome profile folder.
    pub async fn delete_profile(self: &Rc<Self>, id: &str) -> Result<DeleteOutcome, EngineError> {
        self.close_bot(id).await?;
        if let Err(error) = self.backend.remove_profile(id).await {
            // Its store stays listed, so the next start tries again (`prune_profiles`).
            log::error!("could not remove a deleted bot's Chrome profile: {error}");
            return Ok(DeleteOutcome::Remains);
        }
        self.stores.borrow_mut().kill(id).map_err(kept)?;
        Ok(DeleteOutcome::Removed)
    }

    pub fn snapshot(&self, _id: &str) -> Option<BotSnapshot> {
        None
    }

    pub fn clock(&self) -> Instant {
        self.now()
    }

    pub fn allow_bot(&self, _id: &str) {}

    pub fn occlude_bot(&self, _id: &str) {}

    pub fn set_occluded(&self, _value: bool) {}

    /// Opens the bot's browser for the panel. The panel then says its size (`fit_panel`).
    // ponytail: the state is the tabs only (control stays the bot's); B2 brings control, takeover and private.
    pub async fn mount(
        self: &Rc<Self>,
        bot: &BotIdentity,
        panel: Option<Panel>,
    ) -> Result<BrowserState, EngineError> {
        self.ensure_open(bot).await?;
        self.set_panel(&bot.id, panel)?;
        self.tabs_state(&bot.id).ok_or(EngineError::NotOpen)
    }

    fn tabs_state(&self, bot_id: &str) -> Option<BrowserState> {
        let bots = self.bots.borrow();
        let bot = bots.get(bot_id)?;
        let tabs = bot
            .tabs
            .iter()
            .map(|tab| protocol::browser::BrowserTab {
                id: tab.page.clone(),
                url: tab.state.url.borrow().clone(),
                title: tab.state.title.borrow().clone(),
            })
            .collect();
        Some(BrowserState {
            bot_id: bot_id.to_owned(),
            generation: bot.store.clone(),
            control: BrowserControl::Bot,
            control_epoch: None,
            private_epoch: None,
            private_active: None,
            can_control: None,
            revision: None,
            viewport_revision: None,
            busy: None,
            active_page_id: bot.tabs.get(bot.active).map(|tab| tab.page.clone()),
            tabs,
            dialog: None,
        })
    }

    /// The panel shows the bot's page (`Some`, even under an overlay: its frames keep coming) or not. Its size comes
    /// from `fit_panel`.
    pub fn set_panel(&self, id: &str, panel: Option<Panel>) -> Result<(), EngineError> {
        {
            let mut bots = self.bots.borrow_mut();
            let bot = bots.get_mut(id).ok_or(EngineError::NotOpen)?;
            let shown = panel.is_some();
            if bot.shown == shown {
                return Ok(());
            }
            bot.shown = shown;
            if !shown {
                bot.live.sized = None;
                bot.live.panel_frame = None;
                bot.live.panel_pending = false;
            }
        }
        self.kick_stream(id);
        Ok(())
    }

    pub async fn hide_bot(self: &Rc<Self>, id: &str) {
        let _ = self.set_panel(id, None);
    }

    pub fn set_window_visible(&self, _visible: bool) {}

    pub async fn apply_event(self: &Rc<Self>, _event: HostEvent) {}

    /// The bots at work now: their browsers stay open, the others close once idle.
    pub fn set_working(&self, ids: HashSet<String>) {
        self.working.replace(ids);
    }

    /// Closes the browsers of idle bots, and what is left of Chrome once no bot has been open for [`IDLE_CLOSE`].
    pub async fn tick(self: &Rc<Self>, now: Instant) {
        self.forget_remotes(now);
        let _closing = self.closing.lock().await;
        while let Some((id, pages)) = self.idle_bot(now) {
            self.closed.borrow_mut().insert(id.clone(), pages);
            if let Err(error) = self.close_pages(&id).await {
                log::warn!("could not close an idle bot's browser: {error}");
            }
        }
        if self.bots.borrow().is_empty()
            && self.backend.running()
            && now >= self.last_used.get() + IDLE_CLOSE
        {
            self.backend.shutdown().await;
        }
    }

    /// A bot whose browser nothing has needed for a while, with its addresses and the active one.
    fn idle_bot(&self, now: Instant) -> Option<(String, (Vec<String>, usize))> {
        let working = self.working.borrow();
        self.bots.borrow_mut().iter_mut().find_map(|(id, bot)| {
            let needed = working.contains(id)
                || bot.shown
                || !bot.live.controllers.is_empty()
                || bot.busy > 0
                || bot.handover > 0
                || bot.login.is_some()
                || bot.access.private_active()
                || self.backend.downloading(id);
            if needed {
                bot.used = now;
                return None;
            }
            let held = matches!(bot.access.control(), BrowserControl::Human);
            let grace = if held { IDLE_CLOSE_HELD } else { IDLE_CLOSE };
            if now.saturating_duration_since(bot.used) < grace {
                return None;
            }
            let urls = bot.tabs.iter().map(|tab| tab.state.url.borrow().clone());
            Some((id.clone(), (urls.collect(), bot.active)))
        })
    }

    /// A picture of the page as it was, for the app to draw over it.
    pub async fn raise_shield(self: &Rc<Self>, id: &str) -> Shield {
        let png = self.capture_preview(id).await.unwrap_or_default();
        let (width, height) = png_size(&png).unwrap_or((0, 0));
        Shield { png, width, height }
    }

    pub fn lower_shield(&self, _id: &str) {}

    /// A PNG of the bot's active page, 640 points wide.
    pub async fn capture_preview(&self, id: &str) -> Result<Vec<u8>, EngineError> {
        let (page, _) = self.active_page(id).ok_or(EngineError::NotOpen)?;
        self.request(Request::Snapshot {
            page,
            width: PREVIEW_WIDTH,
        })
        .await
        .and_then(|answer| answer.bytes().map_err(ComError))
        .map_err(EngineError::Com)
    }

    pub fn focus_app(&self) {}

    pub fn set_forwarded_chords(&self, _chords: Vec<Chord>) {}

    pub fn dpi_changed(&self) {}

    pub fn bot_is_off(&self, _id: &str) -> bool {
        false
    }

    /// A bot that is deleted or loses its browser closes it, with the sign-in its person has open. A deleted bot's data
    /// goes too: something may have opened its browser again since the daemon had it removed.
    pub async fn on_bot_event(self: &Rc<Self>, event: BotEvent) {
        let closed = match event {
            BotEvent::Deleted { id } => self.delete_profile(&id).await.map(|_| ()),
            BotEvent::Updated { id, browser: false }
                if self.bots.borrow().contains_key(&id)
                    || self.signing.borrow().contains_key(&id) =>
            {
                self.close_bot(&id).await
            }
            BotEvent::Updated { .. } => return,
        };
        if let Err(error) = closed {
            log::warn!("could not close a bot's browser: {error}");
        }
    }

    pub async fn on_bot_list(self: &Rc<Self>, _listed: &[(String, bool)]) {}

    /// The daemon restarted: its viewers are gone, and a remote controller's hold on a browser ends.
    pub async fn daemon_restarted(self: &Rc<Self>) {
        self.forget_watchers().await;
    }

    /// Closes the bot's browser, and the window its person signs in with.
    pub async fn close_bot(self: &Rc<Self>, id: &str) -> Result<(), EngineError> {
        if self.signing.borrow_mut().remove(id).is_some() {
            self.backend
                .end_window(id)
                .await
                .map_err(EngineError::Refused)?;
        }
        self.closed.borrow_mut().remove(id);
        self.close_pages(id).await
    }

    /// Closes every page of the bot, and its Chrome.
    async fn close_pages(self: &Rc<Self>, id: &str) -> Result<(), EngineError> {
        let bot = self.bots.borrow_mut().remove(id);
        if let Some(bot) = bot {
            for tab in &bot.tabs {
                self.pages.borrow_mut().remove(&tab.page);
            }
            if !bot.live.controllers.is_empty() {
                self.stream_end(id, protocol::native_browser::StreamEnd::Closed)
                    .await;
            }
        }
        self.backend.close_bot(id).await;
        Ok(())
    }

    pub async fn close_all(self: &Rc<Self>) -> Result<(), EngineError> {
        // A bot whose person is signing in has no browser open, only the window for that.
        let mut ids: Vec<String> = self.bots.borrow().keys().cloned().collect();
        ids.extend(self.signing.borrow().keys().cloned());
        for id in ids {
            self.close_bot(&id).await?;
        }
        Ok(())
    }

    /// Deletes the data of every bot not in `valid_ids`.
    pub async fn prune_profiles(
        self: &Rc<Self>,
        valid_ids: &[String],
    ) -> Result<PruneReport, EngineError> {
        let mut report = PruneReport::default();
        let gone: Vec<String> = self
            .stores
            .borrow()
            .bots()
            .into_iter()
            .filter(|bot| !valid_ids.contains(bot))
            .collect();
        for bot in gone {
            match self.delete_profile(&bot).await? {
                DeleteOutcome::Removed => report.removed.push(bot),
                DeleteOutcome::ClearedButLocked => report.locked.push(bot),
                DeleteOutcome::Remains => report.remains.push(bot),
            }
        }
        Ok(report)
    }

    pub fn tab_ids(&self, bot_id: &str) -> Vec<String> {
        self.bots
            .borrow()
            .get(bot_id)
            .map(|bot| bot.tabs.iter().map(|tab| tab.page.clone()).collect())
            .unwrap_or_default()
    }

    pub fn sleep(&self, duration: Duration) -> LocalBoxFuture<'static, ()> {
        (self.config.sleep)(duration)
    }
}

// ---- control, commands and private interactions (plan B2) ----------------------------------------------------------

impl Engine {
    /// The browser's state as `owner` sees it (`can_control` is about them). During a private interaction nothing of
    /// the page shows: every tab is `about:blank`, and no dialog.
    fn browser_state(&self, id: &str, owner: &str) -> Result<BrowserState, EngineError> {
        let bots = self.bots.borrow();
        let bot = bots.get(id).ok_or(EngineError::NotOpen)?;
        let private = bot.access.private_active();
        let tabs = bot
            .tabs
            .iter()
            .map(|tab| BrowserTab {
                id: tab.page.clone(),
                url: {
                    let url = tab.state.url.borrow();
                    if private || url.is_empty() {
                        "about:blank".to_owned()
                    } else {
                        cut(&url, URL_CHARS)
                    }
                },
                title: if private {
                    "Private interaction".to_owned()
                } else {
                    cut(&tab.state.title.borrow(), TITLE_CHARS)
                },
            })
            .collect();
        Ok(BrowserState {
            bot_id: id.to_owned(),
            generation: bot.generation.clone(),
            control: bot.access.control(),
            control_epoch: Some(bot.access.control_epoch()),
            private_epoch: Some(bot.access.private_epoch()),
            private_active: Some(private),
            can_control: Some(bot.access.owner() == Some(owner)),
            revision: Some(bot.revision),
            viewport_revision: Some(bot.viewport_revision),
            busy: Some(bot.busy > 0 || bot.handover > 0),
            active_page_id: bot.tabs.get(bot.active).map(|tab| tab.page.clone()),
            tabs,
            dialog: if private { None } else { bot.dialog.clone() },
        })
    }

    /// Something about the browser changed: a new revision, and a state for the host.
    fn changed(&self, id: &str) {
        if let Some(bot) = self.bots.borrow_mut().get_mut(id) {
            bot.revision += 1;
        }
        if let Ok(state) = self.browser_state(id, LOCAL) {
            let _ = self.notify.try_send(Notification::State(Box::new(state)));
        }
        self.kick_stream(id);
    }

    /// A notice for the person, unless a private interaction is on (nothing leaks out of it).
    fn notice_bot(&self, id: &str, message: &str) {
        let private = self
            .bots
            .borrow()
            .get(id)
            .is_some_and(|bot| bot.access.private_active());
        if private {
            return;
        }
        let _ = self.notify.try_send(Notification::Notice {
            bot_id: id.to_owned(),
            message: cut(message, 2000),
        });
    }

    fn with_bot<T>(&self, id: &str, work: impl FnOnce(&mut Bot) -> T) -> Result<T, EngineError> {
        self.bots
            .borrow_mut()
            .get_mut(id)
            .map(work)
            .ok_or(EngineError::NotOpen)
    }

    fn check_generation(&self, id: &str, generation: &str) -> Result<(), EngineError> {
        if self.with_bot(id, |bot| bot.generation == generation)? {
            Ok(())
        } else {
            Err(EngineError::refused(
                "The browser session changed; refresh its state.",
            ))
        }
    }

    fn require_control(&self, id: &str, actor: Actor) -> Result<(), EngineError> {
        let wrong = self.with_bot(id, |bot| match actor {
            Actor::Bot => {
                bot.access.control() != BrowserControl::Bot
                    || bot.handover > 0
                    || bot.access.private_active()
            }
            Actor::Human => bot.access.control() != BrowserControl::Human || bot.handover > 0,
        })?;
        if !wrong {
            return Ok(());
        }
        Err(EngineError::refused(match actor {
            Actor::Bot => "The person is controlling this browser. Wait until they return control.",
            Actor::Human => "Take control of the browser first.",
        }))
    }

    /// The bot's tab `page`, or its active one.
    fn page_of(&self, id: &str, page: Option<&str>) -> Result<TabHandle, EngineError> {
        let bots = self.bots.borrow();
        let bot = bots.get(id).ok_or(EngineError::NotOpen)?;
        let tab = match page {
            Some(page) => bot.tabs.iter().find(|tab| tab.page == page),
            None => bot.tabs.get(bot.active),
        }
        .ok_or_else(closed_tab)?;
        Ok(self.handle(tab.page.clone(), tab.state.clone()))
    }

    fn handles(&self, id: &str) -> Vec<TabHandle> {
        self.bots
            .borrow()
            .get(id)
            .map(|bot| {
                bot.tabs
                    .iter()
                    .map(|tab| self.handle(tab.page.clone(), tab.state.clone()))
                    .collect()
            })
            .unwrap_or_default()
    }

    /// `work`, or `None` if it takes longer than `limit`.
    async fn within<T>(&self, limit: Duration, work: impl Future<Output = T>) -> Option<T> {
        let timer = self.sleep(limit);
        futures::pin_mut!(work);
        match futures::future::select(work, timer).await {
            Either::Left((value, _)) => Some(value),
            Either::Right(_) => None,
        }
    }

    /// Opens another tab for the bot at `url` and makes it the active one.
    async fn add_tab(&self, id: &str, url: &str) -> Result<String, EngineError> {
        let page = uuid::Uuid::new_v4().to_string();
        let state = TabState::new(url);
        self.with_bot(id, |bot| {
            if bot.tabs.len() >= TAB_LIMIT {
                return Err(EngineError::refused("The browser tab limit is 30."));
            }
            bot.tabs.push(Tab {
                page: page.clone(),
                state: state.clone(),
            });
            Ok(())
        })??;
        self.pages
            .borrow_mut()
            .insert(page.clone(), (id.to_owned(), state));
        if let Err(error) = self.open_page(&page, url).await {
            self.pages.borrow_mut().remove(&page);
            let _ = self.with_bot(id, |bot| bot.tabs.retain(|tab| tab.page != page));
            return Err(EngineError::Com(error));
        }
        self.with_bot(id, |bot| {
            if let Some(index) = bot.tabs.iter().position(|tab| tab.page == page) {
                bot.active = index;
            }
        })?;
        Ok(page)
    }

    /// Closes one tab: a dialog it holds is declined first.
    async fn destroy_tab(&self, id: &str, page: &str) {
        let had_dialog = self
            .with_bot(id, |bot| {
                bot.dialog
                    .as_ref()
                    .is_some_and(|dialog| dialog.page_id == page)
            })
            .unwrap_or(false);
        if had_dialog {
            self.dismiss(id).await;
        }
        let Some((_, state)) = self.pages.borrow_mut().remove(page) else {
            return;
        };
        drop(state);
        let _ = self.with_bot(id, |bot| {
            let active = bot.tabs.get(bot.active).map(|tab| tab.page.clone());
            bot.tabs.retain(|tab| tab.page != page);
            bot.active = active
                .and_then(|active| bot.tabs.iter().position(|tab| tab.page == active))
                .unwrap_or_else(|| bot.tabs.len().saturating_sub(1));
        });
        if self.backend.running()
            && let Err(error) = self
                .request(Request::ClosePage {
                    page: page.to_owned(),
                })
                .await
        {
            log::warn!("could not close a bot's page: {error}");
        }
    }

    /// Declines the dialog a bot's page is blocked on, if any.
    async fn dismiss(&self, id: &str) {
        let page = self
            .with_bot(id, |bot| bot.dialog.take().map(|dialog| dialog.page_id))
            .ok()
            .flatten();
        if let Some(page) = page
            && let Ok(tab) = self.page_of(id, Some(&page))
        {
            let _ = tab
                .call("Page.handleJavaScriptDialog", r#"{"accept":false}"#)
                .await;
        }
    }

    /// The browser's state as `owner` sees it.
    pub fn state(&self, bot_id: &str, owner: &str) -> Result<BrowserState, EngineError> {
        self.browser_state(bot_id, owner)
    }

    /// A bot's control state, read without touching the page.
    pub fn tool_view(&self, bot_id: &str) -> Result<ToolView, EngineError> {
        self.with_bot(bot_id, |bot| ToolView {
            control: bot.access.control(),
            control_epoch: bot.access.control_epoch(),
            private_epoch: bot.access.private_epoch(),
            private_active: bot.access.private_active(),
            viewport_revision: bot.viewport_revision,
            dialog: bot.dialog.clone(),
        })
    }

    /// What `/browser-host` hands the desktop for a bot, except tools and the live view.
    pub async fn execute(
        self: &Rc<Self>,
        bot: &BotIdentity,
        command: NativeBrowserCommand,
    ) -> Result<Reply, EngineError> {
        match command {
            NativeBrowserCommand::Host(NativeBrowserHostCommand::Close) => {
                self.close_bot(&bot.id).await?;
                Ok(Reply::empty())
            }
            NativeBrowserCommand::Host(NativeBrowserHostCommand::DeleteProfile) => {
                match self.delete_profile(&bot.id).await? {
                    DeleteOutcome::Removed | DeleteOutcome::ClearedButLocked => Ok(Reply::empty()),
                    DeleteOutcome::Remains => Err(EngineError::refused(
                        "This agent's browser profile could not be cleared, so its sign-in and storage remain.",
                    )),
                }
            }
            NativeBrowserCommand::Host(NativeBrowserHostCommand::CancelTools) => {
                Err(EngineError::refused(
                    "Tool cancellation belongs to the private desktop host bridge.",
                ))
            }
            NativeBrowserCommand::Host(NativeBrowserHostCommand::Tool(_)) => Err(
                EngineError::refused("Native browser automation is unavailable."),
            ),
            NativeBrowserCommand::Host(NativeBrowserHostCommand::Remote(remote)) => {
                self.remote(bot, &remote).await
            }
            NativeBrowserCommand::Host(NativeBrowserHostCommand::Mirror(_)) => {
                Err(EngineError::refused(NO_MIRROR))
            }
            NativeBrowserCommand::Ui(ui) => Ok(Reply::state(
                self.act(bot, &ui, Actor::Human, None, LOCAL).await?,
            )),
        }
    }

    /// A page action for the person's click or the bot's tool. `check` is run before every step and fails the command
    /// the moment its caller's authority goes.
    pub async fn act(
        self: &Rc<Self>,
        bot: &BotIdentity,
        command: &NativeBrowserUiCommand,
        actor: Actor,
        check: Option<Check<'_>>,
        owner: &str,
    ) -> Result<BrowserState, EngineError> {
        run_check(check)?;
        if matches!(
            command,
            NativeBrowserUiCommand::Open | NativeBrowserUiCommand::State
        ) {
            self.open(bot).await?;
            run_check(check)?;
            return self.state(&bot.id, owner);
        }
        let guard = self.begin_tool(bot).await?;
        let result = self.act_open(&bot.id, command, actor, check, owner).await;
        guard.end();
        result
    }

    async fn act_open(
        self: &Rc<Self>,
        id: &str,
        command: &NativeBrowserUiCommand,
        actor: Actor,
        check: Option<Check<'_>>,
        owner: &str,
    ) -> Result<BrowserState, EngineError> {
        run_check(check)?;
        if let NativeBrowserUiCommand::Control { control } = command {
            return self.control_open(id, *control, owner, true, check).await;
        }
        let ticket = self.with_bot(id, |bot| bot.access.ticket())?;
        let authorized = || -> Result<(), EngineError> {
            run_check(check)?;
            self.with_bot(id, |bot| match actor {
                Actor::Human => bot.access.require(owner, ticket.control_epoch),
                Actor::Bot => bot.access.check(ticket, true),
            })??;
            Ok(())
        };
        authorized()?;
        let generation = match command {
            NativeBrowserUiCommand::Navigate { generation, .. }
            | NativeBrowserUiCommand::History { generation, .. }
            | NativeBrowserUiCommand::Tab { generation, .. }
            | NativeBrowserUiCommand::Dialog { generation, .. } => generation,
            _ => return self.state(id, owner),
        };
        self.check_generation(id, generation)?;
        // Answering a dialog unblocks the page, so it never waits behind a command stuck on that same dialog.
        if let NativeBrowserUiCommand::Dialog {
            page_id,
            accept,
            prompt_text,
            ..
        } = command
        {
            authorized()?;
            let tab = self.page_of(id, Some(page_id))?;
            let open = self.with_bot(id, |bot| {
                bot.dialog
                    .as_ref()
                    .is_some_and(|dialog| dialog.page_id == tab.page)
            })?;
            let none = || EngineError::refused("There is no dialog in that tab.");
            if !open {
                return Err(none());
            }
            let answer = serde_json::json!({ "accept": accept, "promptText": prompt_text });
            tab.call("Page.handleJavaScriptDialog", &answer.to_string())
                .await
                .map_err(|_| none())?;
            self.with_bot(id, |bot| bot.dialog = None)?;
            self.changed(id);
            authorized()?;
            return self.browser_state(id, owner);
        }
        let queue = self.with_bot(id, |bot| bot.queue.clone())?;
        let _turn = queue.lock_owned().await;
        self.with_bot(id, |bot| bot.busy += 1)?;
        self.changed(id);
        let result = self
            .run_command(id, command, actor, check, owner, &authorized, generation)
            .await;
        if self
            .with_bot(id, |bot| bot.busy = bot.busy.saturating_sub(1))
            .is_ok()
        {
            self.changed(id);
        }
        result?;
        self.browser_state(id, owner)
    }

    /// One queued page command: tabs, navigation or history.
    #[allow(clippy::too_many_arguments)]
    async fn run_command(
        &self,
        id: &str,
        command: &NativeBrowserUiCommand,
        actor: Actor,
        check: Option<Check<'_>>,
        owner: &str,
        authorized: &dyn Fn() -> Result<(), EngineError>,
        generation: &str,
    ) -> Result<(), EngineError> {
        authorized()?;
        self.require_control(id, actor)?;
        self.check_generation(id, generation)?;
        match command {
            NativeBrowserUiCommand::Tab {
                action, page_id, ..
            } => {
                match action {
                    TabAction::New => {
                        let url = self.config.start_url.clone();
                        self.add_tab(id, &url).await?;
                        if actor == Actor::Bot {
                            run_check(check)?;
                        } else {
                            let still = self.with_bot(id, |bot| {
                                bot.access.owner() == Some(owner) && !bot.access.private_active()
                            })?;
                            if !still {
                                return Err(EngineError::refused(
                                    "Browser control changed while opening the tab.",
                                ));
                            }
                        }
                    }
                    TabAction::Close => {
                        let tab = self.page_of(id, page_id.as_deref())?;
                        self.destroy_tab(id, &tab.page).await;
                    }
                    TabAction::Select => {
                        let tab = self.page_of(id, page_id.as_deref())?;
                        self.with_bot(id, |bot| {
                            if let Some(index) = bot.tabs.iter().position(|t| t.page == tab.page) {
                                bot.active = index;
                            }
                        })?;
                    }
                }
                self.with_bot(id, |bot| {
                    if bot.access.owner().is_some() {
                        bot.access.changed_page();
                    }
                })?;
                self.changed(id);
            }
            NativeBrowserUiCommand::Navigate { page_id, url, .. } => {
                let tab = self.page_of(id, Some(page_id))?;
                run_check(check)?;
                let url = policy::native_browser_url(url)?;
                tab.state.loading.set(true);
                if let Err(error) = tab.navigate(&url).await {
                    tab.state.loading.set(false);
                    self.notice_bot(id, &error.to_string());
                }
                self.changed(id);
            }
            NativeBrowserUiCommand::History {
                page_id, action, ..
            } => {
                let tab = self.page_of(id, Some(page_id))?;
                run_check(check)?;
                let nav = match action {
                    HistoryAction::Back => Nav::Back,
                    HistoryAction::Forward => Nav::Forward,
                    HistoryAction::Reload => Nav::Reload,
                };
                if let Err(error) = self
                    .request(Request::Ui {
                        page: tab.page.clone(),
                        nav,
                    })
                    .await
                {
                    self.notice_bot(id, &error.to_string());
                }
                self.changed(id);
            }
            _ => {}
        }
        Ok(())
    }

    /// The person takes the browser, or hands it back to the bot. `explicit` is a request from the person, not a side
    /// effect of closing the panel; it is refused where a side effect would just be skipped.
    pub async fn control(
        self: &Rc<Self>,
        bot: &BotIdentity,
        control: BrowserControl,
        owner: &str,
        explicit: bool,
        check: Option<Check<'_>>,
    ) -> Result<BrowserState, EngineError> {
        let guard = self.begin_tool(bot).await?;
        let result = self
            .control_open(&bot.id, control, owner, explicit, check)
            .await;
        guard.end();
        result
    }

    async fn control_open(
        self: &Rc<Self>,
        id: &str,
        control: BrowserControl,
        owner: &str,
        explicit: bool,
        check: Option<Check<'_>>,
    ) -> Result<BrowserState, EngineError> {
        run_check(check)?;
        let handover = self.with_bot(id, |bot| -> Result<Option<u32>, EngineError> {
            match control {
                BrowserControl::Human => bot.access.take(owner)?,
                BrowserControl::Bot => {
                    if bot.access.private_active() && explicit {
                        return Err(EngineError::refused(
                            "Finish the private interaction before explicitly resuming the agent.",
                        ));
                    }
                    if !bot.access.release(owner) {
                        if explicit && bot.access.owner().is_some() {
                            return Err(EngineError::refused(
                                "Another device is controlling this browser.",
                            ));
                        }
                        return Ok(None);
                    }
                }
            }
            bot.handover += 1;
            // The agent may have copied something since: the person's next paste asks the Mac again.
            bot.live.clipboard = None;
            Ok(Some(bot.handover))
        })??;
        let Some(handover) = handover else {
            return self.browser_state(id, owner);
        };
        self.changed(id);
        if control == BrowserControl::Bot {
            self.dismiss(id).await;
        } else {
            // The tools had file choosers report to them; the person's click opens the native picker.
            for tab in self.handles(id) {
                if tab.state.file_chooser.replace(false) {
                    let off =
                        tab.call("Page.setInterceptFileChooserDialog", r#"{"enabled":false}"#);
                    let _ = self.within(Duration::from_millis(500), off).await;
                }
            }
        }
        self.with_bot(id, |bot| {
            if bot.handover == handover {
                bot.handover = 0;
            }
        })?;
        self.changed(id);
        self.browser_state(id, owner)
    }

    /// Fixes the bot's page at `width` by `height` CSS pixels, unless the panel shows it (it follows the panel's size).
    pub async fn resize(
        self: &Rc<Self>,
        bot: &BotIdentity,
        width: u32,
        height: u32,
        check: Option<Check<'_>>,
    ) -> Result<BrowserState, EngineError> {
        run_check(check)?;
        if !(240..=2560).contains(&width) || !(180..=1600).contains(&height) {
            return Err(EngineError::refused(
                "Browser dimensions must be 240\u{2013}2560 by 180\u{2013}1600.",
            ));
        }
        let guard = self.begin_tool(bot).await?;
        let queue = self.with_bot(&bot.id, |open| open.queue.clone())?;
        let _turn = queue.lock_owned().await;
        run_check(check)?;
        self.require_control(&bot.id, Actor::Bot)?;
        if self.with_bot(&bot.id, |open| open.shown)? {
            return Err(EngineError::refused(
                "The visible browser follows its panel size. Resize the Tjommie panel, or hide it before requesting a fixed agent viewport.",
            ));
        }
        let tab = guard.tab()?;
        let size = serde_json::json!({
            "width": width,
            "height": height,
            "deviceScaleFactor": 0,
            "mobile": false,
        });
        tab.call("Emulation.setDeviceMetricsOverride", &size.to_string())
            .await?;
        run_check(check)?;
        self.with_bot(&bot.id, |open| open.viewport_revision += 1)?;
        self.changed(&bot.id);
        self.browser_state(&bot.id, LOCAL)
    }

    /// Starts a tool on a bot's page: the bot must be under its own control, the tool takes the bot's turn (one command
    /// at a time), and the page is kept awake first.
    pub async fn automation(
        self: &Rc<Self>,
        bot: &BotIdentity,
    ) -> Result<AutomationSession, EngineError> {
        let guard = self.begin_tool(bot).await?;
        self.require_control(&bot.id, Actor::Bot)?;
        let (ticket, queue) =
            self.with_bot(&bot.id, |open| (open.access.ticket(), open.queue.clone()))?;
        let turn = queue.lock_owned().await;
        self.with_bot(&bot.id, |open| open.access.check(ticket, true))??;
        self.require_control(&bot.id, Actor::Bot)?;
        let tab = guard.tab()?;
        self.with_bot(&bot.id, |open| open.busy += 1)?;
        self.changed(&bot.id);
        Ok(AutomationSession {
            engine: self.clone(),
            bot: bot.id.clone(),
            guard: Some(guard),
            turn: Some(turn),
            ticket,
            tab,
        })
    }

    /// The person begins a private interaction: the bot loses the page, scripts the page runs for the tools stop, and
    /// nothing of the page is reported until it ends.
    pub async fn begin_private(
        self: &Rc<Self>,
        bot: &BotIdentity,
        owner: &str,
        control_epoch: u64,
    ) -> Result<u64, EngineError> {
        let guard = self.begin_tool(bot).await?;
        let epoch = self.with_bot(&bot.id, |open| {
            open.access.begin_private(owner, control_epoch)
        })??;
        let unsafe_to_enter =
            || EngineError::refused("The browser could not enter private mode safely.");
        for tab in self.handles(&bot.id) {
            for method in [
                "Runtime.terminateExecution",
                "Network.disable",
                "Runtime.disable",
            ] {
                self.within(PRIVATE_LIMIT, tab.call(method, "{}"))
                    .await
                    .ok_or_else(unsafe_to_enter)??;
            }
        }
        self.changed(&bot.id);
        guard.end();
        Ok(epoch)
    }

    /// A private interaction ends. `safe_to_resume` first verifies, in the page, that the fields were cleared; the bot
    /// gets the browser back only if it says so.
    pub async fn end_private(
        self: &Rc<Self>,
        bot: &BotIdentity,
        owner: &str,
        private_epoch: u64,
        safe_to_resume: impl Future<Output = Result<(), EngineError>>,
    ) -> Result<BrowserState, EngineError> {
        self.with_bot(&bot.id, |_| ())?;
        safe_to_resume.await?;
        self.with_bot(&bot.id, |open| {
            open.access.end_private(owner, private_epoch)
        })??;
        self.changed(&bot.id);
        self.browser_state(&bot.id, owner)
    }

    /// The HTTPS origin of the page a fill is aimed at, if the aim is still true: the target's generation and control
    /// epoch are current, no private interaction is on, the page is the active one, and its address is an ordinary
    /// HTTPS one.
    pub fn vault_destination(
        &self,
        bot: &BotIdentity,
        target: &VaultFillTarget,
        owner: &str,
    ) -> Result<LoginOrigin, EngineError> {
        self.check_generation(&bot.id, &target.generation)?;
        let aimed = self.with_bot(&bot.id, |open| -> Result<bool, EngineError> {
            open.access.require(owner, target.control_epoch)?;
            let active = open.tabs.get(open.active).map(|tab| tab.page.as_str());
            Ok(!open.access.private_active()
                && active == Some(target.page_id.as_str())
                && target.bot_id == bot.id)
        })??;
        if !aimed {
            return Err(EngineError::refused(
                "The login destination changed. Refresh the browser before filling.",
            ));
        }
        let url = self.page_of(&bot.id, Some(&target.page_id))?.source()?;
        let origin = url::Url::parse(&url)
            .ok()
            .filter(|url| {
                url.scheme() == "https" && url.username().is_empty() && url.password().is_none()
            })
            .map(|url| url.origin().ascii_serialization())
            .unwrap_or_default();
        LoginOrigin::new(origin).map_err(|error| EngineError::Refused(error.to_string()))
    }

    /// Begins a private fill of the page `target` names, for a login that belongs to `origin`: the person at the host
    /// takes the browser, the private interaction starts, and the form's fields are found in the page's private world.
    /// Returns the private epoch the following steps must name.
    pub async fn begin_vault(
        self: &Rc<Self>,
        bot: &BotIdentity,
        target: &VaultFillTarget,
        owner: &str,
        origin: &LoginOrigin,
        check: Check<'_>,
    ) -> Result<u64, EngineError> {
        check()?;
        if self.vault_destination(bot, target, owner)?.as_str() != origin.as_str() {
            return Err(EngineError::refused(
                "This login belongs to a different HTTPS origin.",
            ));
        }
        if owner != LOCAL {
            // A host-native confirmation transfers remote control to the person at the host.
            self.with_bot(&bot.id, |open| {
                open.access.release(owner);
                open.access.take(LOCAL)
            })??;
        }
        let control_epoch = self.with_bot(&bot.id, |open| open.access.control_epoch())?;
        let epoch = self.begin_private(bot, LOCAL, control_epoch).await?;
        let control_epoch = self.with_bot(&bot.id, |open| open.access.control_epoch())?;
        let page_id = target.page_id.clone();
        let current = || -> Result<(), EngineError> {
            check()?;
            let same = self.with_bot(&bot.id, |open| {
                open.access.private_epoch() == epoch
                    && open.access.private_active()
                    && open.access.owner() == Some(LOCAL)
                    && open.access.control_epoch() == control_epoch
                    && open.tabs.get(open.active).map(|tab| tab.page.as_str())
                        == Some(page_id.as_str())
            });
            if same.unwrap_or(false) {
                Ok(())
            } else {
                Err(EngineError::refused(
                    "The private login destination changed.",
                ))
            }
        };
        let tab = self.page_of(&bot.id, Some(&target.page_id))?;
        current()?;
        let fields = fill::prepare(&tab, origin.as_str(), &|| current().map_err(fill_changed))
            .await
            .map_err(fill_refused)?;
        current()?;
        self.with_bot(&bot.id, |open| {
            open.login = Some(LoginState {
                fields,
                private_epoch: epoch,
                control_epoch,
                page_id: target.page_id.clone(),
            });
        })?;
        Ok(epoch)
    }

    /// Types `secret` into the form that `begin_vault` found, if the interaction is still the one that began.
    pub async fn write_vault(
        self: &Rc<Self>,
        bot: &BotIdentity,
        epoch: u64,
        secret: &VaultSecret,
        check: Check<'_>,
    ) -> Result<(), EngineError> {
        let login = self.with_bot(&bot.id, |open| {
            open.login
                .as_ref()
                .filter(|login| login.private_epoch == epoch)
                .map(|login| {
                    (
                        login.fields.clone(),
                        login.control_epoch,
                        login.page_id.clone(),
                    )
                })
        })?;
        let Some((fields, control_epoch, page_id)) = login else {
            return Err(EngineError::refused(
                "The private login interaction changed.",
            ));
        };
        let current = || -> Result<(), EngineError> {
            check()?;
            let same = self.with_bot(&bot.id, |open| {
                open.access.private_active()
                    && open.access.private_epoch() == epoch
                    && open.access.owner() == Some(LOCAL)
                    && open.access.control_epoch() == control_epoch
                    && open.tabs.get(open.active).map(|tab| tab.page.as_str())
                        == Some(page_id.as_str())
            });
            if same.unwrap_or(false) {
                Ok(())
            } else {
                Err(EngineError::refused(
                    "The private login destination changed.",
                ))
            }
        };
        current()?;
        let tab = self.page_of(&bot.id, Some(&page_id))?;
        fill::fill(&tab, &fields, secret, &|| current().map_err(fill_changed))
            .await
            .map_err(fill_refused)?;
        current()
    }

    /// Ends a private login: the fields are cleared and verified so the person may resume, or the browser is closed.
    pub async fn finish_vault(
        self: &Rc<Self>,
        bot: &BotIdentity,
        generation: &str,
        epoch: u64,
        mode: VaultFinish,
        check: Check<'_>,
    ) -> Result<(), EngineError> {
        self.check_generation(&bot.id, generation)?;
        check()?;
        let same = self.with_bot(&bot.id, |open| {
            open.access.private_active() && open.access.private_epoch() == epoch
        })?;
        if !same {
            return Err(EngineError::refused(
                "The private login interaction changed.",
            ));
        }
        if mode == VaultFinish::Close {
            return self.close_bot(&bot.id).await;
        }
        let login = self.with_bot(&bot.id, |open| {
            open.login
                .as_ref()
                .filter(|login| login.private_epoch == epoch)
                .map(|login| (login.fields.clone(), login.page_id.clone()))
        })?;
        let Some((fields, page_id)) = login else {
            return Err(EngineError::refused(
                "Close this private browser before resuming; its fields cannot be verified.",
            ));
        };
        self.with_bot(&bot.id, |open| open.access.take(LOCAL))??;
        let current = || -> Result<(), EngineError> {
            check()?;
            let same = self.with_bot(&bot.id, |open| {
                open.access.private_active() && open.access.private_epoch() == epoch
            });
            if same.unwrap_or(false) {
                Ok(())
            } else {
                Err(EngineError::refused(
                    "The private login interaction changed.",
                ))
            }
        };
        let tab = self.page_of(&bot.id, Some(&page_id))?;
        self.end_private(bot, LOCAL, epoch, async {
            fill::clear(&tab, &fields, &|| current().map_err(fill_changed))
                .await
                .map_err(fill_refused)
        })
        .await?;
        self.with_bot(&bot.id, |open| open.login = None)?;
        // The person still explicitly returns browser control after reviewing the cleared page.
        Ok(())
    }
}

/// `<root>/data`: the data store map sits beside the Windows engine's `webview2` folder.
fn stores_folder(config: &EngineConfig) -> PathBuf {
    config
        .user_data_folder
        .parent()
        .map_or_else(|| config.user_data_folder.clone(), PathBuf::from)
}

/// The engine's handler for its backend's events.
fn listener_of(weak: &Weak<Engine>) -> Rc<dyn Fn(Event)> {
    let weak = weak.clone();
    Rc::new(move |event| {
        if let Some(engine) = weak.upgrade() {
            engine.heard(event);
        }
    })
}

/// One page, for a tool: DevTools-shaped calls go to its bot's Chrome.
#[derive(Clone)]
pub struct TabHandle {
    backend: Rc<ChromeBackend>,
    page: String,
    state: Rc<TabState>,
}

impl TabHandle {
    pub fn id(&self) -> &str {
        &self.page
    }

    /// One DevTools-shaped call, `params` and the reply as JSON text, as `ICoreWebView2::CallDevToolsProtocolMethod`.
    pub async fn call(&self, method: &str, params: &str) -> Result<String, ComError> {
        self.backend
            .request(Request::Cdp {
                page: self.page.clone(),
                method: method.to_owned(),
                params: params.to_owned(),
            })
            .await
            .and_then(Answer::text)
            .map_err(ComError)
    }

    pub async fn navigate(&self, url: &str) -> Result<bool, ComError> {
        let answer = self
            .backend
            .request(Request::Ui {
                page: self.page.clone(),
                nav: Nav::Navigate {
                    url: url.to_owned(),
                },
            })
            .await
            .and_then(Answer::text)
            .map_err(ComError)?;
        Ok(answer.trim() == "true")
    }

    /// The page's address, as of its last finished navigation.
    pub fn source(&self) -> Result<String, ComError> {
        Ok(self.state.url.borrow().clone())
    }

    pub fn title(&self) -> Result<String, ComError> {
        Ok(self.state.title.borrow().clone())
    }

    /// A typed DevTools call, decoded the way the Windows engine's `cdp::call` does.
    pub async fn cdp<M: Method>(&self, params: &M::Params) -> Result<M::Reply, CdpError> {
        let encoded = cdp::encode(params)
            .map_err(|error| CdpError::Shape(format!("{}: {error}", M::NAME)))?;
        let encoded = std::str::from_utf8(&encoded)
            .map_err(|error| CdpError::Shape(format!("{}: {error}", M::NAME)))?;
        let reply = self.call(M::NAME, encoded).await?;
        let reply = if reply.trim().is_empty() {
            "{}"
        } else {
            reply.as_str()
        };
        serde_json::from_str(reply).map_err(|error| {
            CdpError::Shape(format!("{} returned an unexpected reply: {error}", M::NAME))
        })
    }

    pub fn is_loading(&self) -> bool {
        self.state.loading.get()
    }

    pub fn intercepts_file_chooser(&self) -> bool {
        self.state.file_chooser.get()
    }

    pub fn note_file_chooser_interception(&self, on: bool) {
        self.state.file_chooser.set(on);
    }

    /// Hands every event named in `events` that the page raises to `sink`.
    pub fn subscribe(
        &self,
        events: &[&'static str],
        sink: Rc<dyn Fn(&'static str, String)>,
    ) -> Result<(), ComError> {
        self.state.sinks.borrow_mut().push((events.to_vec(), sink));
        Ok(())
    }

    /// Calls `on_content` each time a main-frame document begins loading.
    pub fn on_new_document(&self, on_content: impl FnMut() + 'static) -> Result<(), ComError> {
        self.state
            .new_document
            .borrow_mut()
            .push(Box::new(on_content));
        Ok(())
    }
}

/// A tool call's hold on a bot's browser: its tabs, for calls made while it runs.
pub struct ToolGuard {
    engine: Rc<Engine>,
    bot: String,
}

impl ToolGuard {
    pub fn tab(&self) -> Result<TabHandle, EngineError> {
        let (page, state) = self
            .engine
            .active_page(&self.bot)
            .ok_or(EngineError::NotOpen)?;
        Ok(self.engine.handle(page, state))
    }

    pub fn tab_by_id(&self, id: &str) -> Result<TabHandle, EngineError> {
        self.engine.tab_of(&self.bot, id)
    }

    pub fn end(self) {}
}

/// A tool at work on a bot's active page. While it lives the page is awake, no other command of the bot runs, and the
/// engine reports the bot busy. End it with [`finish`](Self::finish) to check that nothing changed under it; dropping it
/// only lets go.
pub struct AutomationSession {
    engine: Rc<Engine>,
    bot: String,
    guard: Option<ToolGuard>,
    turn: Option<OwnedMutexGuard<()>>,
    ticket: Ticket,
    tab: TabHandle,
}

impl AutomationSession {
    pub fn tab(&self) -> &TabHandle {
        &self.tab
    }

    /// A tab of the bot by id (a tool's target), for the rest of this session.
    pub fn tab_by_id(&self, id: &str) -> Result<TabHandle, EngineError> {
        self.guard
            .as_ref()
            .ok_or_else(|| EngineError::refused("The agent browser is closing."))?
            .tab_by_id(id)
    }

    /// Ends the session: refused if control or privacy changed while it ran, so its result is discarded.
    pub fn finish(mut self) -> Result<(), EngineError> {
        let checked = self
            .engine
            .with_bot(&self.bot, |open| open.access.check(self.ticket, true))
            .map_err(|_| EngineError::refused("The agent browser is closing."));
        self.release();
        checked?.map_err(EngineError::from)
    }

    fn release(&mut self) {
        if let Some(turn) = self.turn.take() {
            if self
                .engine
                .with_bot(&self.bot, |open| open.busy = open.busy.saturating_sub(1))
                .is_ok()
            {
                self.engine.changed(&self.bot);
            }
            drop(turn);
        }
        if let Some(guard) = self.guard.take() {
            guard.end();
        }
    }
}

impl Drop for AutomationSession {
    fn drop(&mut self) {
        if self.turn.is_none() {
            return;
        }
        // Dropped without `finish` (a cancelled task): let go without waiting on anything.
        if let Ok(mut bots) = self.engine.bots.try_borrow_mut()
            && let Some(open) = bots.get_mut(&self.bot)
        {
            open.busy = open.busy.saturating_sub(1);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    use crate::browser::ParentWindow;

    /// An engine on a new folder, with a clock the test moves. Its browser is not there and nothing starts it.
    fn engine() -> (Rc<Engine>, Rc<Cell<Instant>>, tempfile::TempDir) {
        engine_spawning(Rc::new(drop))
    }

    /// [`engine`], with `spawn` for the tasks it starts.
    fn engine_spawning(
        spawn: Rc<dyn Fn(LocalBoxFuture<'static, ()>)>,
    ) -> (Rc<Engine>, Rc<Cell<Instant>>, tempfile::TempDir) {
        let root = crate::owner_safety::test_root().unwrap();
        let folder = root.path().join("data").join("webview2");
        let mut config = EngineConfig::new(ParentWindow, folder, crate::identity::E2E);
        let time = Rc::new(Cell::new(Instant::now()));
        let clock = time.clone();
        config.clock = Rc::new(move || clock.get());
        config.spawn = Some(spawn);
        let (events, _) = async_channel::unbounded();
        let (notify, _) = async_channel::unbounded();
        (Engine::new(config, events, notify).unwrap(), time, root)
    }

    fn bot(id: &str) -> BotIdentity {
        BotIdentity {
            id: id.to_owned(),
            name: id.to_owned(),
            home_folder: "/tmp".to_owned(),
            project_folder: None,
        }
    }

    /// Lets `seconds` pass with a tick each, as the app does.
    fn pass(engine: &Rc<Engine>, time: &Cell<Instant>, seconds: u64) {
        for _ in 0..seconds {
            time.set(time.get() + Duration::from_secs(1));
            futures::executor::block_on(engine.tick(time.get()));
        }
    }

    fn is_open(engine: &Engine, id: &str) -> bool {
        engine.bots.borrow().contains_key(id)
    }

    #[test]
    fn the_browser_is_tjommies_own_and_never_the_persons_google_chrome() {
        let (engine, _, root) = engine();
        assert!(engine.browser.starts_with(root.path()));
        assert!(
            !engine
                .browser
                .to_string_lossy()
                .contains("Google Chrome.app")
        );
        // Not downloaded yet: the bot is told so, and no browser counts as open.
        let refused = futures::executor::block_on(engine.open(&bot("a"))).unwrap_err();
        assert_eq!(refused.to_string(), own::DOWNLOADING);
        assert!(!is_open(&engine, "a"));
    }

    #[test]
    fn a_finished_agents_browser_closes_after_a_minute_and_its_pages_are_remembered() {
        let (engine, time, _root) = engine();
        let urls = [
            "https://one.example/".to_owned(),
            "https://two.example/".to_owned(),
        ];
        engine.add_bot(&bot("a"), &urls, 1).unwrap();
        engine.set_working(HashSet::from(["a".to_owned()]));
        pass(&engine, &time, 300);
        assert!(is_open(&engine, "a"), "closed under a working agent");

        engine.set_working(HashSet::new());
        pass(&engine, &time, 59);
        assert!(is_open(&engine, "a"), "closed within the minute");
        pass(&engine, &time, 1);
        assert!(!is_open(&engine, "a"), "left open after the minute");
        assert!(engine.pages.borrow().is_empty());
        assert_eq!(engine.pages_to_open("a"), (urls.to_vec(), 1));

        // Closed by the person or deleted, it starts afresh.
        futures::executor::block_on(engine.close_bot("a")).unwrap();
        let start = (vec![engine.config.start_url.clone()], 0);
        assert_eq!(engine.pages_to_open("a"), start);

        // Its last page was already closed: the start page, never no page at all.
        engine.add_bot(&bot("a"), &urls, 1).unwrap();
        engine.with_bot("a", |bot| bot.tabs.clear()).unwrap();
        pass(&engine, &time, 60);
        assert!(!is_open(&engine, "a"));
        assert_eq!(engine.pages_to_open("a"), start);
    }

    #[test]
    fn a_browser_the_person_watches_stays_and_one_they_control_waits_longer() {
        let (engine, time, _root) = engine();
        let urls = ["https://one.example/".to_owned()];
        for id in ["shown", "held"] {
            engine.add_bot(&bot(id), &urls, 0).unwrap();
        }
        engine.with_bot("shown", |bot| bot.shown = true).unwrap();
        let taken = engine.control_open("held", BrowserControl::Human, LOCAL, true, None);
        futures::executor::block_on(taken).unwrap();
        pass(&engine, &time, 599);
        assert!(is_open(&engine, "held"), "closed under the person");
        pass(&engine, &time, 1);
        assert!(!is_open(&engine, "held"));
        assert!(is_open(&engine, "shown"));
    }

    #[test]
    fn the_store_map_sits_beside_the_webview2_folder() {
        let root = std::env::temp_dir().join("tjommie-stores-folder");
        let config = EngineConfig::new(
            ParentWindow,
            root.join("data").join("webview2"),
            crate::identity::E2E,
        );
        assert_eq!(stores_folder(&config), root.join("data"));
    }

    #[test]
    fn a_page_tells_only_the_sinks_that_asked_for_the_event() {
        let state = TabState::new("about:blank");
        let heard = Rc::new(RefCell::new(Vec::new()));
        let into = heard.clone();
        state.sinks.borrow_mut().push((
            vec!["Runtime.bindingCalled"],
            Rc::new(move |name, params| into.borrow_mut().push((name, params))),
        ));
        state.heard("Page.frameNavigated", "{}".into());
        state.heard("Runtime.bindingCalled", "{\"name\":\"x\"}".into());
        assert_eq!(
            *heard.borrow(),
            vec![("Runtime.bindingCalled", "{\"name\":\"x\"}".to_owned())]
        );
        let documents = Rc::new(Cell::new(0));
        let count = documents.clone();
        state
            .new_document
            .borrow_mut()
            .push(Box::new(move || count.set(count.get() + 1)));
        state.new_document();
        state.new_document();
        assert_eq!(documents.get(), 2);
        assert!(state.loading.get());
    }

    /// Stands in for Chrome: it takes a moment to start, answers DevTools calls on its pipe, and writes to its profile as
    /// it quits, which makes a removed folder again.
    const CHROME: &str = r#"#!/bin/bash
for argument in "$@"; do
  case "$argument" in --user-data-dir=*) profile="${argument#*=}" ;; esac
done
while IFS= read -r -d '' call <&3; do
  id="${call#*\"id\":}"
  id="${id%%[,\}]*}"
  reply='{}'
  case "$call" in
    *Browser.getVersion*) touch "$profile/Starting"; sleep 0.3; reply='{"product":"Chrome/1"}' ;;
    *Target.getTargets*) reply='{"targetInfos":[{"targetId":"T","type":"page"}]}' ;;
    *Target.attachToTarget*) reply='{"sessionId":"S"}' ;;
    *Test.neverAnswered*) continue ;;
    *Test.quits*) exec 3<&- 4>&-; break ;;
    *Browser.close*) break ;;
  esac
  printf '{"id":%s,"result":%s}\0' "$id" "$reply" >&4
done
sleep 0.2
mkdir -p "$profile"
echo cookies > "$profile/Cookies"
"#;

    /// [`engine`] with a browser that starts, and the profile folder of bot `a`.
    fn engine_with_chrome() -> (Rc<Engine>, PathBuf, tempfile::TempDir) {
        with_chrome(engine())
    }

    fn with_chrome(
        (engine, _, root): (Rc<Engine>, Rc<Cell<Instant>>, tempfile::TempDir),
    ) -> (Rc<Engine>, PathBuf, tempfile::TempDir) {
        use std::os::unix::fs::PermissionsExt;
        std::fs::create_dir_all(engine.browser.parent().unwrap()).unwrap();
        std::fs::write(&engine.browser, CHROME).unwrap();
        std::fs::set_permissions(&engine.browser, PermissionsExt::from_mode(0o700)).unwrap();
        let profile = crate::browser::chrome::launch::profile_dir(&engine.profile_root(), "a");
        (engine, profile.unwrap(), root)
    }

    fn nap() -> bool {
        std::thread::sleep(Duration::from_millis(10));
        false
    }

    /// Waits until the bot's browser is in the middle of its start.
    async fn starting(engine: &Engine, id: &str) {
        let profile = crate::browser::chrome::launch::profile_dir(&engine.profile_root(), id);
        let starting = profile.unwrap().join("Starting");
        let up = move || (0..500).any(|_| starting.exists() || nap());
        assert!(off_thread(up).await.unwrap(), "no browser started");
    }

    #[test]
    fn deleting_a_bot_while_its_browser_starts_leaves_no_browser_and_no_data() {
        let (engine, profile, _root) = engine_with_chrome();
        let delete = async {
            starting(&engine, "a").await;
            engine.delete_profile("a").await
        };
        let a = bot("a");
        let both = futures::future::join(engine.open(&a), delete);
        let (opened, deleted) = futures::executor::block_on(both);
        assert!(opened.is_err());
        assert_eq!(deleted.unwrap(), DeleteOutcome::Removed);
        assert!(!engine.backend.running(), "its browser still runs");
        assert!(!profile.exists(), "its data is still there");
        assert!(engine.profile_folders().unwrap().is_empty());
    }

    #[test]
    fn deleting_a_bot_ends_a_browser_left_open_by_a_tjommie_that_crashed() {
        let (engine, profile, _root) = engine_with_chrome();
        std::fs::create_dir_all(&profile).unwrap();
        let mut left = crate::spawn::command("/bin/bash")
            .args(["-c", r#"ln -s "host-$$" SingletonLock; read -r _; exit"#])
            .arg("chrome")
            .arg(format!("--user-data-dir={}", profile.display()))
            .current_dir(&profile)
            .stdin(std::process::Stdio::piped())
            .spawn()
            .unwrap();
        let lock = profile.join("SingletonLock");
        assert!((0..500).any(|_| lock.is_symlink() || nap()));
        let deleted = futures::executor::block_on(engine.delete_profile("a")).unwrap();
        let ended = (0..100).any(|_| left.try_wait().unwrap().is_some() || nap());
        left.kill().unwrap();
        left.wait().unwrap();
        assert!(ended, "it still runs");
        assert_eq!(deleted, DeleteOutcome::Removed);
        assert!(!profile.exists());
    }

    #[test]
    fn deleting_a_bot_ends_a_call_its_browser_never_answers_and_leaves_no_data() {
        let (engine, profile, _root) = engine_with_chrome();
        let page = futures::executor::block_on(engine.ensure_open(&bot("a"))).unwrap();
        assert!(profile.exists());
        let waiting = engine.request(Request::Cdp {
            page,
            method: "Test.neverAnswered".to_owned(),
            params: String::new(),
        });
        let both = futures::future::join(waiting, engine.delete_profile("a"));
        let (answered, deleted) = futures::executor::block_on(both);
        assert!(answered.is_err());
        assert_eq!(deleted.unwrap(), DeleteOutcome::Removed);
        assert!(!profile.exists(), "its data came back");
    }

    #[test]
    fn deleting_a_bot_waits_for_its_browser_that_is_already_closing() {
        let closers: [fn(Rc<Engine>) -> LocalBoxFuture<'static, ()>; 2] = [
            |engine| Box::pin(async move { engine.close_bot("a").await.unwrap() }),
            |engine| Box::pin(async move { engine.backend.shutdown().await }),
        ];
        for close in closers {
            let (engine, profile, _root) = engine_with_chrome();
            futures::executor::block_on(engine.open(&bot("a"))).unwrap();
            let both = futures::future::join(close(engine.clone()), engine.delete_profile("a"));
            let (_, deleted) = futures::executor::block_on(both);
            assert_eq!(deleted.unwrap(), DeleteOutcome::Removed);
            assert!(!profile.exists(), "its data came back");
        }
    }

    #[test]
    fn deleting_a_bot_waits_for_its_browser_that_is_quitting_by_itself() {
        use futures::task::LocalSpawnExt;
        let mut tasks = futures::executor::LocalPool::new();
        let spawner = tasks.spawner();
        let spawn = Rc::new(move |task| spawner.spawn_local(task).unwrap());
        let (engine, profile, _root) = with_chrome(engine_spawning(spawn));
        let page = tasks.run_until(engine.ensure_open(&bot("a"))).unwrap();
        let quits = engine.request(Request::Cdp {
            page,
            method: "Test.quits".to_owned(),
            params: String::new(),
        });
        assert!(tasks.run_until(quits).is_err());
        let gone = |_| {
            tasks.run_until_stalled();
            !engine.backend.running() || nap()
        };
        assert!((0..500).any(gone), "it did not quit");
        let deleted = tasks.run_until(engine.delete_profile("a"));
        assert_eq!(deleted.unwrap(), DeleteOutcome::Removed);
        tasks.run();
        assert!(!profile.exists(), "its data came back");
    }

    #[test]
    fn a_browser_opened_again_while_its_first_start_fails_still_closes() {
        let (engine, _, _root) = engine_with_chrome();
        let a = bot("a");
        let again = async {
            starting(&engine, "a").await;
            futures::future::join(engine.close_bot("a"), engine.open(&a)).await
        };
        let both = futures::future::join(engine.open(&a), again);
        let (first, (closed, second)) = futures::executor::block_on(both);
        assert!(first.is_err());
        closed.unwrap();
        second.unwrap();
        futures::executor::block_on(engine.on_bot_event(BotEvent::Updated {
            id: "a".to_owned(),
            browser: false,
        }));
        assert!(!engine.backend.running(), "still runs, switched off");
    }

    #[test]
    fn closing_the_last_tab_leaves_one_that_was_opened_before_it() {
        let (engine, _, _root) = engine_with_chrome();
        let last = futures::executor::block_on(engine.ensure_open(&bot("a"))).unwrap();
        let b = bot("b");
        // Another bot's browser is starting, so both wait their turn.
        let tabs = async {
            starting(&engine, "b").await;
            let open = engine.request(Request::OpenPage {
                page: "new".to_owned(),
                bot: "a".to_owned(),
                url: "about:blank".to_owned(),
            });
            let close = engine.request(Request::ClosePage { page: last });
            futures::future::join(open, close).await
        };
        let both = futures::future::join(engine.open(&b), tabs);
        let (other, (opened, closed)) = futures::executor::block_on(both);
        other.unwrap();
        closed.unwrap();
        opened.unwrap();
    }

    #[test]
    fn a_browser_that_is_open_when_its_bot_is_gone_or_loses_it_closes() {
        let (engine, profile, _root) = engine_with_chrome();
        let hear = |event| futures::executor::block_on(engine.on_bot_event(event));
        let id = || "a".to_owned();
        futures::executor::block_on(engine.open(&bot("a"))).unwrap();
        hear(BotEvent::Updated {
            id: id(),
            browser: true,
        });
        assert!(engine.backend.running(), "closed under its bot");
        hear(BotEvent::Updated {
            id: id(),
            browser: false,
        });
        assert!(!engine.backend.running(), "still runs, switched off");
        assert!(profile.exists(), "only a deleted bot loses its data");

        futures::executor::block_on(engine.open(&bot("a"))).unwrap();
        hear(BotEvent::Deleted { id: id() });
        assert!(!engine.backend.running(), "still runs, its bot deleted");
        assert!(!profile.exists(), "its data is still there");
    }

    #[test]
    fn a_profile_that_could_not_be_removed_is_tried_again_at_the_next_start() {
        let (engine, profile, _root) = engine_with_chrome();
        engine.add_bot(&bot("a"), &[], 0).unwrap();
        // A file in the folder's place cannot be removed as a folder.
        std::fs::create_dir_all(profile.parent().unwrap()).unwrap();
        std::fs::write(&profile, "").unwrap();
        let delete = || futures::executor::block_on(engine.delete_profile("a")).unwrap();
        assert_eq!(delete(), DeleteOutcome::Remains);
        assert_eq!(engine.profile_folders().unwrap(), ["a"]);
        std::fs::remove_file(&profile).unwrap();
        let report = futures::executor::block_on(engine.prune_profiles(&[])).unwrap();
        assert_eq!(report.removed, ["a"]);
        assert!(engine.profile_folders().unwrap().is_empty());
    }
}
