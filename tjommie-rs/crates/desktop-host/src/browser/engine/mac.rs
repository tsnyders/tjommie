//! The Mac engine (plan B1): each bot's pages live in the WebKit browser helper, driven through
//! [`webkit::client::Client`]. B1 gives the tool path: opening a bot's browser, a tool's tab with DevTools-shaped calls
//! (`TabHandle::call` and `cdp`, the same shape as on Windows), navigation, closing and deleting, plus the helper's crash
//! restart and recycle. B2 adds who controls the browser, the bot's and the person's page commands (navigation, history,
//! tabs, dialogs), the automation session the tools run in, private interactions and vault fills. The panel (B3) and the
//! live stream (B5) answer [`NOT_YET`] until their slices land.
//!
//! The engine starts with the WebKit helper, and the helper's start-up check picks the run's engine
//! ([`engine_select`]): WebKit, degraded WebKit with a panel notice, or each bot's own installed Google Chrome over CDP
//! ([`ChromeBackend`], plan B4) when the check fails. `TJOMMIE_BROWSER_ENGINE=webkit|chrome` forces one.

use std::cell::{Cell, RefCell};
use std::collections::{HashMap, VecDeque};
use std::future::Future;
use std::path::PathBuf;
use std::rc::{Rc, Weak};
use std::sync::Arc;
use std::time::{Duration, Instant};

use futures::future::{Either, LocalBoxFuture};
use protocol::browser::{
    BrowserControl, BrowserDialog, BrowserState, BrowserTab, HistoryAction, TabAction,
};
use protocol::native_browser::mirror::NativeBrowserMirrorAction;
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
use crate::browser::chrome::backend::{self as chrome_backend, Chromes as ChromeBackend};
use crate::browser::engine_select::{self, Forced, Selected};
use crate::browser::keyboard::Chord;
use crate::browser::policy;
use crate::browser::webkit::client::{self, Client, Event, Setup};
use crate::browser::webkit::stores::Stores;
use crate::browser::webkit::wire::{
    FromHelper, HelperStats, MirrorOp, Nav, PageNeed, PersonInput, ToHelper, Viewport,
};
use crate::browser::{BotIdentity, ComError};
use crate::vault::fill::{self, FillError, LoginFields};
use crate::vault::storage::VaultSecret;

/// What a part of the engine that later slices bring answers meanwhile.
pub const NOT_YET: &str = "This part of the agent browser is not on the Mac yet.";
/// Picks the engine: `webkit` starts the WebKit helper; `chrome` runs each bot's pages in the installed Google Chrome.
pub use crate::browser::engine_select::ENGINE_ENV;
/// What forcing Chrome says when it is not installed.
pub const NO_CHROME: &str = "The agent browser was set to run on Google Chrome, but Google Chrome is not installed, and Tjommie never downloads it.";
/// With no open bot for this long, the helper is shut down (it costs about 50 MB of shared WebKit processes).
const IDLE_SHUTDOWN: Duration = Duration::from_secs(10 * 60);
/// More stray WebContent processes than this, and no tool running: the helper is replaced (plan B1 recycle rule).
const STRAY_LIMIT: usize = 8;
/// How long a closed page's WebContent process gets to exit before it counts as a stray.
const STRAY_SETTLE: Duration = Duration::from_secs(10);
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

/// The engine behind the bots' pages: the WebKit helper, or (B4) each bot's own Google Chrome.
#[derive(Clone)]
enum Backend {
    WebKit(Rc<Client>),
    Chrome(Rc<ChromeBackend>),
}

impl Backend {
    async fn request(&self, body: ToHelper) -> Result<client::Answer, String> {
        match self {
            Self::WebKit(client) => client.request(body).await,
            Self::Chrome(chrome) => chrome.request(body).await,
        }
    }

    fn running(&self) -> bool {
        match self {
            Self::WebKit(client) => client.running(),
            Self::Chrome(chrome) => chrome.running(),
        }
    }

    fn pid(&self) -> Option<u32> {
        match self {
            Self::WebKit(client) => client.pid(),
            Self::Chrome(chrome) => chrome.pid(),
        }
    }

    async fn shutdown(&self) {
        match self {
            Self::WebKit(client) => client.shutdown().await,
            Self::Chrome(chrome) => chrome.shutdown().await,
        }
    }
}

/// Which backend `new` starts, from `TJOMMIE_BROWSER_ENGINE` and the installed Chrome.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Start {
    WebKit,
    Chrome(PathBuf),
}

/// The backend `new` starts: WebKit unless Chrome is forced, and forced Chrome only when it is installed (it is never
/// downloaded). Unforced, the helper's start-up check may still move the run to Chrome ([`moves_to`]).
fn start_for(forced: Option<Forced>, chrome: Option<PathBuf>) -> Result<Start, EngineError> {
    match (forced, chrome) {
        (None | Some(Forced::WebKit), _) => Ok(Start::WebKit),
        (Some(Forced::Chrome), Some(path)) => Ok(Start::Chrome(path)),
        (Some(Forced::Chrome), None) => Err(EngineError::refused(NO_CHROME)),
    }
}

/// The installed Chrome an unforced run moves to when the helper's start-up check picked it; a forced engine stays.
fn moves_to(forced: Option<Forced>, selected: &Selected) -> Option<PathBuf> {
    match (forced, selected) {
        (None, Selected::Chrome(chrome)) => Some(chrome.clone()),
        _ => None,
    }
}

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
    /// Tool calls running on this bot.
    tools: usize,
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
    /// The panel shows this bot's page (plan B3): it stays awake at full speed.
    shown: bool,
    /// Where the panel's page is on screen, in Cocoa global points (x, y, width, height), as last sent to the helper.
    placed: Option<[f64; 4]>,
}

/// What a private login interaction holds between its steps.
struct LoginState {
    fields: LoginFields,
    private_epoch: u64,
    control_epoch: u64,
    page_id: String,
}

/// What the Mac engine tells the panel about its live page (plan B3).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MacNotice {
    /// The page's layer is exported under this context id: the panel's `CALayerHost` shows it.
    LayerContext(u32),
    /// The pointer over the page wants this CSS cursor.
    Cursor(String),
    /// The person closed the page's "Open in window" window: the page is back in the panel.
    WindowClosed,
}

pub struct Engine {
    weak: Weak<Self>,
    config: EngineConfig,
    /// Shared with the tabs' handles: an unforced run's first helper start may move it to Chrome (`request`).
    backend: Rc<RefCell<Backend>>,
    forced: Option<Forced>,
    spawn: Rc<dyn Fn(LocalBoxFuture<'static, ()>)>,
    stores: RefCell<Stores>,
    bots: RefCell<HashMap<String, Bot>>,
    /// Page id → (bot id, page state), for the helper's events.
    pages: RefCell<HashMap<String, (String, Rc<TabState>)>>,
    last_used: Cell<Instant>,
    choice: RefCell<Option<Selected>>,
    /// Bots whose phone page mirror is on (plan B5a), each with the page it records: the tab the phone shows.
    dom: RefCell<HashMap<String, String>>,
    /// Mirror batches waiting for the daemon, sent one at a time so they stay in order.
    dom_queue: RefCell<VecDeque<(String, NativeBrowserStreamMessage)>>,
    dom_sending: Cell<bool>,
    _events: async_channel::Sender<HostEvent>,
    notify: async_channel::Sender<Notification>,
}

/// What the bot's active page needs from the helper beyond sleeping: a tool's full speed or the panel's.
fn need_of(bot: &Bot) -> Option<PageNeed> {
    if bot.tools > 0 {
        Some(PageNeed::Tool)
    } else if bot.shown {
        Some(PageNeed::Shown)
    } else {
        None
    }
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

/// What the helper says when a page opens a JavaScript dialog.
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
    /// Starts the engine (not the helper or Chrome: they start with the first page), on WebKit unless
    /// `TJOMMIE_BROWSER_ENGINE` forces Chrome. Refused for an unknown `TJOMMIE_BROWSER_ENGINE`, forced Chrome that is not
    /// installed, a root the build may not use, and without a UI task runner.
    pub fn new(
        config: EngineConfig,
        events: async_channel::Sender<HostEvent>,
        notify: async_channel::Sender<Notification>,
    ) -> Result<Rc<Self>, EngineError> {
        let forced = match std::env::var(ENGINE_ENV) {
            Ok(value) => Some(Forced::parse(&value).map_err(EngineError::Refused)?),
            Err(_) => None,
        };
        let chrome = match forced {
            Some(Forced::Chrome) => engine_select::installed_chrome(),
            _ => None,
        };
        if let Some(forced) = forced {
            log::info!("browser engine: {forced:?} forced by {ENGINE_ENV} (Chrome: {chrome:?})");
        }
        let start = start_for(forced, chrome)?;
        crate::owner_safety::assert_root_allowed(&config.user_data_folder, &config.identity)
            .map_err(|refused| EngineError::Refused(refused.0))?;
        let spawn = config
            .spawn
            .clone()
            .ok_or_else(|| EngineError::refused("The Mac browser needs the app's task runner."))?;
        let exe = match start {
            Start::WebKit => Some(client::default_exe().map_err(|error| {
                EngineError::Window(format!("Could not find the browser helper: {error}"))
            })?),
            Start::Chrome(_) => None,
        };
        let stores = Stores::load(&stores_folder(&config));
        let now = (config.clock)();
        Ok(Rc::new_cyclic(|weak: &Weak<Self>| {
            let listener = listener_of(weak);
            let (backend, choice) = match (start, exe) {
                (Start::Chrome(chrome), _) => {
                    log::info!("browser engine: Chrome forced, using {}", chrome.display());
                    let backend = chrome_of(&config, &spawn, chrome.clone(), listener);
                    (Backend::Chrome(backend), Some(Selected::Chrome(chrome)))
                }
                (Start::WebKit, exe) => {
                    let live = weak.clone();
                    let client = Client::new(Setup {
                        exe: exe.unwrap_or_default(),
                        sleep: config.sleep.clone(),
                        clock: config.clock.clone(),
                        spawn: spawn.clone(),
                        live_stores: Rc::new(move || {
                            live.upgrade()
                                .map(|engine| engine.stores.borrow().live())
                                .unwrap_or_default()
                        }),
                    });
                    client.listen(listener);
                    (Backend::WebKit(client), None)
                }
            };
            Self {
                weak: weak.clone(),
                config,
                backend: Rc::new(RefCell::new(backend)),
                forced,
                spawn,
                stores: RefCell::new(stores),
                bots: RefCell::new(HashMap::new()),
                pages: RefCell::new(HashMap::new()),
                last_used: Cell::new(now),
                choice: RefCell::new(choice),
                dom: RefCell::new(HashMap::new()),
                dom_queue: RefCell::new(VecDeque::new()),
                dom_sending: Cell::new(false),
                _events: events,
                notify,
            }
        }))
    }

    fn now(&self) -> Instant {
        (self.config.clock)()
    }

    /// The backend the run uses now.
    fn backend(&self) -> Backend {
        self.backend.borrow().clone()
    }

    fn touch(&self) {
        self.last_used.set(self.now());
    }

    /// The engine picked for this run (plan "Engine switch", B4), once the helper has started.
    pub fn choice(&self) -> Option<Selected> {
        self.choice.borrow().clone()
    }

    /// The panel's notice for this run's engine: degraded WebKit has one (owner Q2).
    pub fn notice(&self) -> Option<&'static str> {
        self.choice.borrow().as_ref().and_then(Selected::notice)
    }

    fn heard(&self, event: Event) {
        match event {
            Event::Helper(FromHelper::CdpEvent {
                page,
                method,
                params,
            }) => {
                self.page_event(&page, &method, &params);
                if let Some(state) = self.state_of(&page) {
                    state.heard(&method, params);
                }
            }
            Event::Helper(FromHelper::Loading { page }) => {
                if let Some(state) = self.state_of(&page) {
                    state.loading.set(true);
                }
            }
            Event::Helper(FromHelper::NewDocument { page }) => {
                if let Some(state) = self.state_of(&page) {
                    state.new_document();
                }
            }
            Event::Helper(FromHelper::Navigated { page, url, title }) => {
                if let Some(state) = self.state_of(&page) {
                    *state.url.borrow_mut() = url;
                    *state.title.borrow_mut() = title;
                    state.loading.set(false);
                }
                if let Some(bot) = self.bot_of_page(&page) {
                    self.changed(&bot);
                }
            }
            Event::Helper(FromHelper::PageCrashed { page }) => {
                log::warn!("a bot's page crashed in the browser helper and is reloading ({page})");
            }
            Event::Helper(FromHelper::Recorder {
                page,
                snapshot,
                events,
            }) => self.recorded(&page, snapshot, events),
            Event::Helper(FromHelper::LayerContext { page, context_id }) => {
                self.tell(&page, MacNotice::LayerContext(context_id));
            }
            Event::Helper(FromHelper::Cursor { page, cursor }) => {
                self.tell(&page, MacNotice::Cursor(cursor));
            }
            Event::Helper(FromHelper::WindowClosed { page }) => {
                self.tell(&page, MacNotice::WindowClosed);
            }
            Event::Helper(_) => {}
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

    /// The helper's own page events: a dialog, a notice, a page that opens or closes a window.
    fn page_event(&self, page: &str, method: &str, params: &str) {
        let Some(bot) = self.bot_of_page(page) else {
            return;
        };
        match method {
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

    /// Tells the panel about the bot's active page (another tab's layer is not the panel's).
    fn tell(&self, page: &str, notice: MacNotice) {
        let Some(bot_id) = self.pages.borrow().get(page).map(|(bot, _)| bot.clone()) else {
            return;
        };
        if self
            .active_page(&bot_id)
            .is_some_and(|(active, _)| active == page)
        {
            let _ = self.notify.try_send(Notification::Mac { bot_id, notice });
        }
    }

    fn state_of(&self, page: &str) -> Option<Rc<TabState>> {
        self.pages
            .borrow()
            .get(page)
            .map(|(_, state)| state.clone())
    }

    async fn request(&self, body: ToHelper) -> Result<client::Answer, ComError> {
        self.touch();
        let backend = self.backend();
        // Until the run's engine is picked, an unforced run may still move to Chrome: the request then goes there too.
        let again = (self.forced.is_none() && self.choice.borrow().is_none()).then(|| body.clone());
        let answer = backend.request(body).await.map_err(ComError);
        if self.choice.borrow().is_none()
            && let Backend::WebKit(client) = &backend
            && let Some(report) = client.spi()
        {
            let chrome = engine_select::installed_chrome();
            let selected = engine_select::select(self.forced, &report, chrome.clone());
            log::info!(
                "{}",
                engine_select::log_line(&selected, self.forced, &report, chrome.as_deref())
            );
            let moved = moves_to(self.forced, &selected);
            *self.choice.borrow_mut() = Some(selected);
            if let Some(chrome) = moved {
                // Once per run, before any bot's store is used for long: the helper goes, Chrome takes its pages.
                let chrome = chrome_of(&self.config, &self.spawn, chrome, listener_of(&self.weak));
                *self.backend.borrow_mut() = Backend::Chrome(chrome);
                client.shutdown().await;
            }
        }
        match (again, &backend, self.backend()) {
            (Some(body), Backend::WebKit(_), now @ Backend::Chrome(_)) => {
                now.request(body).await.map_err(ComError)
            }
            _ => answer,
        }
    }

    /// Opens a page in the helper and tells it the bot's download folder.
    async fn open_page(&self, page: &str, store: &str, url: &str) -> Result<(), ComError> {
        let bot = self.bot_of_page(page).unwrap_or_default();
        let home = self
            .bots
            .borrow()
            .get(&bot)
            .map(|open| open.home.clone())
            .unwrap_or_default();
        self.request(ToHelper::OpenPage {
            page: page.to_owned(),
            bot,
            store: store.to_owned(),
            viewport: Viewport::default(),
            url: url.to_owned(),
        })
        .await?;
        if home.is_empty() {
            return Ok(());
        }
        self.request(ToHelper::Cdp {
            page: page.to_owned(),
            method: "Tj.setDownloadFolder".to_owned(),
            params: serde_json::json!({ "home": home }).to_string(),
        })
        .await
        .map(|_| ())
    }

    /// After a crash or a recycle: every bot's pages again, at their last addresses, in their stores (so still signed
    /// in). A tool that was running got "browser restarted, try again".
    async fn reopen(self: Rc<Self>) {
        type Reopen = (
            String,
            String,
            String,
            bool,
            Option<PageNeed>,
            Option<[f64; 4]>,
        );
        let pages: Vec<Reopen> = self
            .bots
            .borrow()
            .values()
            .flat_map(|bot| {
                bot.tabs.iter().enumerate().map(|(at, tab)| {
                    let active = at == bot.active;
                    (
                        tab.page.clone(),
                        bot.store.clone(),
                        tab.state.url.borrow().clone(),
                        active,
                        need_of(bot),
                        bot.placed,
                    )
                })
            })
            .collect();
        for (page, store, url, active, need, placed) in pages {
            if let Err(error) = self.open_page(&page, &store, &url).await {
                log::error!("could not reopen a bot's page after the browser restarted: {error}");
                continue;
            }
            if !active {
                continue;
            }
            // The panel's page comes back where it was, with a fresh layer context (its `LayerContext` reaches the panel).
            if let Some([x, y, width, height]) = placed {
                let _ = self
                    .request(ToHelper::Place {
                        page: page.clone(),
                        x,
                        y,
                        width,
                        height,
                    })
                    .await;
            }
            if let Some(need) = need {
                let _ = self.set_need(&page, need).await;
            }
        }
    }

    async fn set_need(&self, page: &str, need: PageNeed) -> Result<(), ComError> {
        self.request(ToHelper::SetNeed {
            page: page.to_owned(),
            need,
        })
        .await
        .map(|_| ())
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
        if let Some((page, _)) = self.active_page(&bot.id) {
            return Ok(page);
        }
        if self.bots.borrow().contains_key(&bot.id) {
            // Its last tab was closed: a new one at the start address.
            let url = self.config.start_url.clone();
            return self.add_tab(&bot.id, &url).await;
        }
        let store = self.stores.borrow_mut().store_for(&bot.id).map_err(kept)?;
        let page = uuid::Uuid::new_v4().to_string();
        let url = self.config.start_url.clone();
        let state = TabState::new(&url);
        self.pages
            .borrow_mut()
            .insert(page.clone(), (bot.id.clone(), state.clone()));
        self.bots.borrow_mut().insert(
            bot.id.clone(),
            Bot {
                store: store.clone(),
                home: bot.home_folder.clone(),
                tabs: vec![Tab {
                    page: page.clone(),
                    state,
                }],
                active: 0,
                tools: 0,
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
                placed: None,
            },
        );
        if let Err(error) = self.open_page(&page, &store, &url).await {
            self.bots.borrow_mut().remove(&bot.id);
            self.pages.borrow_mut().remove(&page);
            return Err(EngineError::Com(error));
        }
        Ok(page)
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

    /// Opens the bot's browser if need be and keeps its page awake at full speed until the guard ends.
    pub async fn begin_tool(self: &Rc<Self>, bot: &BotIdentity) -> Result<ToolGuard, EngineError> {
        let page = self.ensure_open(bot).await?;
        if let Some(open) = self.bots.borrow_mut().get_mut(&bot.id) {
            open.tools += 1;
        }
        let guard = ToolGuard {
            engine: self.clone(),
            bot: bot.id.clone(),
        };
        self.set_need(&page, PageNeed::Tool)
            .await
            .map_err(EngineError::Com)?;
        Ok(guard)
    }

    fn end_tool(&self, bot: &str) {
        let idle_page = {
            let mut bots = self.bots.borrow_mut();
            let Some(open) = bots.get_mut(bot) else {
                return;
            };
            open.tools = open.tools.saturating_sub(1);
            (open.tools == 0)
                .then(|| open.tabs.get(open.active).map(|tab| tab.page.clone()))
                .flatten()
                .map(|page| (page, need_of(open).unwrap_or(PageNeed::None)))
        };
        if let Some((page, need)) = idle_page {
            self.send_need(page, need);
        }
    }

    pub fn set_streaming(&self, _id: &str, _on: bool) -> Result<(), EngineError> {
        Err(not_yet())
    }

    /// When the idle helper is due to shut down.
    pub fn next_deadline(&self, _now: Instant) -> Option<Instant> {
        (self.bots.borrow().is_empty() && self.backend().running())
            .then(|| self.last_used.get() + IDLE_SHUTDOWN)
    }

    /// Closes the bot's browser and clears every kind of website data from its store.
    pub async fn delete_profile(self: &Rc<Self>, id: &str) -> Result<DeleteOutcome, EngineError> {
        self.close_bot(id).await?;
        let store = self.stores.borrow_mut().kill(id).map_err(kept)?;
        if let Backend::Chrome(chrome) = &self.backend() {
            // The bot's Chrome closed with its last page; its profile folder goes now.
            return Ok(match chrome.remove_profile(id).await {
                Ok(()) => DeleteOutcome::Removed,
                Err(error) => {
                    log::error!("could not remove a deleted bot's Chrome profile: {error}");
                    DeleteOutcome::Remains
                }
            });
        }
        let Some(store) = store else {
            return Ok(DeleteOutcome::Removed);
        };
        match self.request(ToHelper::ClearStore { store }).await {
            Ok(_) => Ok(DeleteOutcome::Removed),
            Err(error) => {
                log::error!("could not clear a deleted bot's browser data: {error}");
                Ok(DeleteOutcome::Remains)
            }
        }
    }

    pub fn snapshot(&self, _id: &str) -> Option<BotSnapshot> {
        None
    }

    pub fn clock(&self) -> Instant {
        self.now()
    }

    pub fn allow_bot(&self, _id: &str) {}

    pub async fn remote(
        self: &Rc<Self>,
        _bot: &BotIdentity,
        _command: &NativeBrowserRemoteCommand,
    ) -> Result<Reply, EngineError> {
        Err(not_yet())
    }

    pub fn occlude_bot(&self, _id: &str) {}

    pub fn set_occluded(&self, _value: bool) {}

    /// The phone page mirror's commands (plan B5a).
    async fn mirror(
        self: &Rc<Self>,
        bot: &BotIdentity,
        mirror: protocol::native_browser::mirror::NativeBrowserMirrorCommand,
    ) -> Result<Reply, EngineError> {
        let (page, _) = self.active_page(&bot.id).ok_or(EngineError::NotOpen)?;
        let op = match mirror.action {
            NativeBrowserMirrorAction::Resource { url } => {
                let text = self
                    .request(ToHelper::Resource { page, url })
                    .await?
                    .text()
                    .map_err(ComError)?;
                let resource = serde_json::from_str(&text).map_err(|error| {
                    ComError(format!("a bad resource from the browser: {error}"))
                })?;
                return Ok(Reply::Resource(Box::new(resource)));
            }
            NativeBrowserMirrorAction::Snapshot => MirrorOp::Snapshot,
            NativeBrowserMirrorAction::Dom { on: true } => {
                self.dom.borrow_mut().insert(bot.id.clone(), page.clone());
                MirrorOp::Start
            }
            NativeBrowserMirrorAction::Dom { on: false } => {
                self.dom.borrow_mut().remove(&bot.id);
                MirrorOp::Stop
            }
        };
        self.request(ToHelper::Mirror { page, op }).await?;
        Ok(Reply::empty())
    }

    /// A batch of the recorder's events from a page: passed on, in order, if its bot's mirror is on and the page is
    /// the one the phone sees.
    fn recorded(
        &self,
        page: &str,
        snapshot: bool,
        events: Vec<serde_json::Map<String, serde_json::Value>>,
    ) {
        let Some(bot) = self.pages.borrow().get(page).map(|(bot, _)| bot.clone()) else {
            return;
        };
        let active = self.active_page(&bot).map(|(active, _)| active);
        let mirrored = self.dom.borrow().get(&bot).cloned();
        if !forwards_dom(mirrored.as_deref(), active.as_deref(), page) {
            return;
        }
        let message = NativeBrowserStreamMessage::DomBatch {
            bot_id: bot.clone(),
            snapshot,
            events,
        };
        self.dom_queue.borrow_mut().push_back((bot, message));
        if self.dom_sending.replace(true) {
            return;
        }
        if let Some(engine) = self.weak.upgrade() {
            (self.spawn)(Box::pin(async move { engine.send_dom().await }));
        } else {
            self.dom_sending.set(false);
        }
    }

    /// The phone mirrors the tab it shows: when the bot's active tab changes, the old page's recorder stops and the new
    /// one starts, which sends the phone a fresh snapshot.
    fn follow_dom(&self, id: &str) {
        let Some(old) = self.dom.borrow().get(id).cloned() else {
            return;
        };
        let Some((new, _)) = self.active_page(id).filter(|(new, _)| *new != old) else {
            return;
        };
        self.dom.borrow_mut().insert(id.to_owned(), new.clone());
        let Some(engine) = self.weak.upgrade() else {
            return;
        };
        (self.spawn)(Box::pin(async move {
            // The old tab may be closed already; it has nothing left to stop then.
            let _ = engine
                .request(ToHelper::Mirror {
                    page: old,
                    op: MirrorOp::Stop,
                })
                .await;
            if let Err(error) = engine
                .request(ToHelper::Mirror {
                    page: new,
                    op: MirrorOp::Start,
                })
                .await
            {
                log::warn!("the page mirror could not follow the new tab: {error}");
            }
        }));
    }

    async fn send_dom(self: Rc<Self>) {
        loop {
            let Some((bot, message)) = self.dom_queue.borrow_mut().pop_front() else {
                break;
            };
            if !self.dom.borrow().contains_key(&bot) {
                continue;
            }
            let Some(on_stream) = self.config.on_stream.clone() else {
                self.dom.borrow_mut().clear();
                self.dom_queue.borrow_mut().clear();
                break;
            };
            if !on_stream(message).await {
                // Nobody watches this bot's mirror any more: the recorder stops.
                self.dom.borrow_mut().remove(&bot);
                self.dom_queue
                    .borrow_mut()
                    .retain(|(queued, _)| *queued != bot);
                if let Some((page, _)) = self.active_page(&bot) {
                    let _ = self
                        .request(ToHelper::Mirror {
                            page,
                            op: MirrorOp::Stop,
                        })
                        .await;
                }
            }
        }
        self.dom_sending.set(false);
    }

    /// Opens the bot's browser for the panel. The panel places and hosts its page itself (`place_page`, `MacNotice`).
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

    /// Whether the panel shows the page live through a `CALayerHost` (the start-up check passed). Otherwise it shows
    /// the picture stream, as for another PC's browser.
    pub fn live_panel(&self) -> bool {
        matches!(*self.choice.borrow(), Some(Selected::WebKit))
    }

    /// Puts the panel's page at `rect` (Cocoa global points: x, y, width, height): the helper sizes the page to it
    /// and exports its layer (plan B3). Sent only when it moved or changed size.
    pub fn place_page(&self, id: &str, rect: [f64; 4]) {
        let page = {
            let mut bots = self.bots.borrow_mut();
            let Some(bot) = bots.get_mut(id) else {
                return;
            };
            if bot.placed == Some(rect) {
                return;
            }
            bot.placed = Some(rect);
            bot.tabs.get(bot.active).map(|tab| tab.page.clone())
        };
        let [x, y, width, height] = rect;
        if let Some(page) = page {
            self.send(ToHelper::Place {
                page,
                x,
                y,
                width,
                height,
            });
        }
    }

    /// The person's own mouse, wheel or key on the panel's page.
    pub fn person_input(&self, id: &str, input: PersonInput) {
        if let Some((page, _)) = self.active_page(id) {
            self.send(ToHelper::Person { page, input });
        }
    }

    /// "Open in window": the bot's page in a window of its own (`true`), or back in the panel.
    pub fn open_in_window(&self, id: &str, show: bool) {
        if let Some((page, _)) = self.active_page(id) {
            self.send(ToHelper::ShowWindow { page, show });
        }
    }

    /// A request whose answer nobody waits for.
    fn send(&self, body: ToHelper) {
        if let Some(engine) = self.weak.upgrade() {
            (self.spawn)(Box::pin(async move {
                if let Err(error) = engine.request(body).await {
                    log::warn!("the browser helper refused a panel request: {error}");
                }
            }));
        }
    }

    fn send_need(&self, page: String, need: PageNeed) {
        self.send(ToHelper::SetNeed { page, need });
    }

    /// The panel shows the bot's page (`Some`, even under an overlay: it stays awake) or not. Its place on screen comes
    /// from `place_page`.
    pub fn set_panel(&self, id: &str, panel: Option<Panel>) -> Result<(), EngineError> {
        let change = {
            let mut bots = self.bots.borrow_mut();
            let bot = bots.get_mut(id).ok_or(EngineError::NotOpen)?;
            let shown = panel.is_some();
            if bot.shown == shown {
                return Ok(());
            }
            bot.shown = shown;
            if !shown {
                bot.placed = None;
            }
            bot.tabs
                .get(bot.active)
                .map(|tab| (tab.page.clone(), need_of(bot).unwrap_or(PageNeed::None)))
        };
        if let Some((page, need)) = change {
            self.send_need(page, need);
        }
        Ok(())
    }

    pub async fn hide_bot(self: &Rc<Self>, id: &str) {
        let _ = self.set_panel(id, None);
    }

    pub fn set_window_visible(&self, _visible: bool) {}

    pub async fn apply_event(self: &Rc<Self>, _event: HostEvent) {}

    /// Shuts the helper down once no bot has been open for [`IDLE_SHUTDOWN`].
    pub async fn tick(&self, now: Instant) {
        if self.bots.borrow().is_empty()
            && self.backend().running()
            && now >= self.last_used.get() + IDLE_SHUTDOWN
        {
            self.backend().shutdown().await;
        }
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
        self.request(ToHelper::Snapshot {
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

    pub async fn on_bot_event(self: &Rc<Self>, _event: BotEvent) {}

    pub async fn on_bot_list(self: &Rc<Self>, _listed: &[(String, bool)]) {}

    pub async fn daemon_restarted(self: &Rc<Self>) {}

    /// Closes every page of the bot. If closed pages leave their WebContent processes behind, the helper is
    /// recycled once they have had [`STRAY_SETTLE`] to exit (plan B1 "Process check").
    pub async fn close_bot(self: &Rc<Self>, id: &str) -> Result<(), EngineError> {
        let Some(bot) = self.bots.borrow_mut().remove(id) else {
            return Ok(());
        };
        for tab in bot.tabs {
            self.pages.borrow_mut().remove(&tab.page);
            if self.backend().running() {
                let closed = self.request(ToHelper::ClosePage { page: tab.page }).await;
                if let Err(error) = closed {
                    log::warn!("could not close a bot's page: {error}");
                }
            }
        }
        if matches!(self.backend(), Backend::WebKit(_)) {
            let engine = self.clone();
            (self.spawn)(Box::pin(async move {
                engine.sleep(STRAY_SETTLE).await;
                engine.recycle_if_strays().await;
            }));
        }
        Ok(())
    }

    /// The helper's processes and memory.
    pub async fn helper_stats(&self) -> Result<HelperStats, EngineError> {
        let text = self
            .request(ToHelper::Stats)
            .await
            .and_then(|answer| answer.text().map_err(ComError))
            .map_err(EngineError::Com)?;
        serde_json::from_str(&text).map_err(|error| {
            EngineError::Window(format!("The browser's stats are unreadable: {error}"))
        })
    }

    async fn recycle_if_strays(&self) {
        let backend = self.backend();
        let Backend::WebKit(client) = &backend else {
            return;
        };
        let busy = self.bots.borrow().values().any(|bot| bot.tools > 0);
        if busy || !client.running() {
            return;
        }
        let Ok(stats) = self.helper_stats().await else {
            return;
        };
        // Not while another request waits (a page opening): the recycle would fail it with "browser restarted".
        // Nothing awaits between this check and the recycle's shutdown, so no request slips in.
        if stats.strays.len() > STRAY_LIMIT && !client.busy() {
            log::info!(
                "{} closed pages left their processes behind; restarting the browser helper",
                stats.strays.len()
            );
            if let Err(error) = client.recycle().await {
                log::error!("could not restart the browser helper: {error}");
            }
        }
    }

    pub async fn close_all(self: &Rc<Self>) -> Result<(), EngineError> {
        let ids: Vec<String> = self.bots.borrow().keys().cloned().collect();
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

    /// The helper's process id while it runs (the crash check kills it).
    pub fn helper_pid(&self) -> Option<u32> {
        self.backend().pid()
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
        self.follow_dom(id);
        if let Ok(state) = self.browser_state(id, LOCAL) {
            let _ = self.notify.try_send(Notification::State(Box::new(state)));
        }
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
        let store = self.with_bot(id, |bot| {
            if bot.tabs.len() >= TAB_LIMIT {
                return Err(EngineError::refused("The browser tab limit is 30."));
            }
            bot.tabs.push(Tab {
                page: page.clone(),
                state: state.clone(),
            });
            Ok(bot.store.clone())
        })??;
        self.pages
            .borrow_mut()
            .insert(page.clone(), (id.to_owned(), state));
        if let Err(error) = self.open_page(&page, &store, url).await {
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
        if self.backend().running()
            && let Err(error) = self
                .request(ToHelper::ClosePage {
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
            NativeBrowserCommand::Host(NativeBrowserHostCommand::Mirror(mirror)) => {
                self.mirror(bot, mirror).await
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
                    .request(ToHelper::Ui {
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

/// The bots' own Google Chrome at `chrome`, listened to by the engine (plan B4).
fn chrome_of(
    config: &EngineConfig,
    spawn: &Rc<dyn Fn(LocalBoxFuture<'static, ()>)>,
    chrome: PathBuf,
    listener: Rc<dyn Fn(Event)>,
) -> Rc<ChromeBackend> {
    let backend = ChromeBackend::new(chrome_backend::Setup {
        chrome,
        data_root: stores_folder(config),
        sleep: config.sleep.clone(),
        clock: config.clock.clone(),
        spawn: spawn.clone(),
    });
    backend.listen(listener);
    backend
}

/// One page, for a tool: DevTools-shaped calls go to the helper's shim (plan B1).
#[derive(Clone)]
pub struct TabHandle {
    /// The engine's: a run that moves to Chrome takes its tabs' calls along.
    backend: Rc<RefCell<Backend>>,
    page: String,
    state: Rc<TabState>,
}

impl TabHandle {
    pub fn id(&self) -> &str {
        &self.page
    }

    /// One DevTools-shaped call, `params` and the reply as JSON text, as `ICoreWebView2::CallDevToolsProtocolMethod`.
    pub async fn call(&self, method: &str, params: &str) -> Result<String, ComError> {
        let backend = self.backend.borrow().clone();
        backend
            .request(ToHelper::Cdp {
                page: self.page.clone(),
                method: method.to_owned(),
                params: params.to_owned(),
            })
            .await
            .and_then(client::Answer::text)
            .map_err(ComError)
    }

    pub async fn navigate(&self, url: &str) -> Result<bool, ComError> {
        let backend = self.backend.borrow().clone();
        let answer = backend
            .request(ToHelper::Ui {
                page: self.page.clone(),
                nav: Nav::Navigate {
                    url: url.to_owned(),
                },
            })
            .await
            .and_then(client::Answer::text)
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

/// A tool call's hold on a bot's browser: its page stays awake at full speed until the guard ends or drops.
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

impl Drop for ToolGuard {
    fn drop(&mut self) {
        self.engine.end_tool(&self.bot);
    }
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

/// A recorder batch goes to the daemon only from the page the bot's mirror records, while it is still the tab shown.
fn forwards_dom(mirrored: Option<&str>, active: Option<&str>, page: &str) -> bool {
    mirrored == Some(page) && active == Some(page)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dom_batches_come_only_from_the_shown_mirrored_tab() {
        assert!(forwards_dom(Some("p1"), Some("p1"), "p1"));
        // The phone shows another tab now: the old page's late batches are dropped.
        assert!(!forwards_dom(Some("p1"), Some("p2"), "p1"));
        assert!(!forwards_dom(Some("p2"), Some("p2"), "p1"));
        // The mirror is off, or the bot has no tab.
        assert!(!forwards_dom(None, Some("p1"), "p1"));
        assert!(!forwards_dom(Some("p1"), None, "p1"));
    }
    use crate::browser::ParentWindow;

    #[test]
    fn with_no_engine_forced_the_engine_starts_and_selection_decides() {
        if std::env::var_os(ENGINE_ENV).is_some() {
            return;
        }
        let root = std::env::temp_dir().join("tjommie-engine-default");
        let mut config = EngineConfig::new(ParentWindow, root, crate::identity::E2E);
        config.spawn = Some(Rc::new(|_| {}));
        let (events, _) = async_channel::unbounded();
        let (notify, _) = async_channel::unbounded();
        let engine = Engine::new(config, events, notify).map_err(|error| error.to_string());
        // Nothing is picked until the helper's start-up check: the first page starts it.
        assert_eq!(engine.map(|engine| engine.choice()), Ok(None));
        // The check then picks: Chrome only when it failed and Chrome is installed, and only an unforced run moves.
        let chrome = PathBuf::from("/Applications/Google Chrome.app/Contents/MacOS/Google Chrome");
        assert_eq!(
            start_for(None, Some(chrome.clone())).ok(),
            Some(Start::WebKit)
        );
        assert_eq!(
            moves_to(None, &Selected::Chrome(chrome.clone())),
            Some(chrome.clone())
        );
        assert_eq!(moves_to(None, &Selected::WebKit), None);
        assert_eq!(moves_to(None, &Selected::Degraded), None);
        assert_eq!(
            moves_to(Some(Forced::WebKit), &Selected::Chrome(chrome)),
            None
        );
    }

    #[test]
    fn forcing_an_engine_picks_its_backend() {
        let chrome = PathBuf::from("/Applications/Google Chrome.app/Contents/MacOS/Google Chrome");
        assert_eq!(
            start_for(Some(Forced::WebKit), None).ok(),
            Some(Start::WebKit)
        );
        assert_eq!(
            start_for(Some(Forced::WebKit), Some(chrome.clone())).ok(),
            Some(Start::WebKit)
        );
        assert_eq!(
            start_for(Some(Forced::Chrome), Some(chrome.clone())).ok(),
            Some(Start::Chrome(chrome))
        );
        // Chrome is never downloaded: forcing it without one installed is refused.
        let refused = start_for(Some(Forced::Chrome), None)
            .err()
            .map(|error| error.to_string());
        assert_eq!(refused.as_deref(), Some(NO_CHROME));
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
}
