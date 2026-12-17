//! The Mac engine (plan B1): each bot's pages live in the WebKit browser helper, driven through
//! [`webkit::client::Client`]. B1 gives the tool path: opening a bot's browser, a tool's tab with DevTools-shaped calls
//! (`TabHandle::call` and `cdp`, the same shape as on Windows), navigation, closing and deleting, plus the helper's crash
//! restart and recycle. The panel (B3), the live stream (B5), the person's own browsing commands, private interactions
//! and vault fills (B2) answer [`NOT_YET`] until their slices land.
//!
//! The engine starts only when `TJOMMIE_BROWSER_ENGINE=webkit` is set, so a Mac build keeps the refusal it had until the
//! panel can show these pages.

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::future::Future;
use std::path::PathBuf;
use std::rc::{Rc, Weak};
use std::time::{Duration, Instant};

use futures::future::LocalBoxFuture;
use protocol::browser::{BrowserControl, BrowserState};
use protocol::native_browser::{
    NativeBrowserCommand, NativeBrowserRemoteCommand, NativeBrowserUiCommand,
};
use protocol::vault::{LoginOrigin, VaultFillTarget};

use super::{
    Actor, BotEvent, BotSnapshot, Check, DeleteOutcome, EngineConfig, EngineError, HostEvent,
    Notification, Panel, PruneReport, Reply, Shield, ToolView, VaultFinish, png_size,
};
use crate::browser::cdp::{self, CdpError, Method};
use crate::browser::keyboard::Chord;
use crate::browser::webkit::client::{self, Client, Event, Setup};
use crate::browser::webkit::spi::{self, Choice};
use crate::browser::webkit::stores::Stores;
use crate::browser::webkit::wire::{
    FromHelper, HelperStats, Nav, PageNeed, PersonInput, ToHelper, Viewport,
};
use crate::browser::{BotIdentity, ComError};
use crate::vault::storage::VaultSecret;

/// What a Mac says when the engine is not switched on.
pub const REFUSAL: &str = "The local browser on this Mac is not switched on yet (TJOMMIE_BROWSER_ENGINE=webkit starts it).";
/// What a part of the engine that later slices bring answers meanwhile.
pub const NOT_YET: &str = "This part of the agent browser is not on the Mac yet.";
/// Picks the engine: `webkit` starts the WebKit helper. B4 adds `chrome`.
pub const ENGINE_ENV: &str = "TJOMMIE_BROWSER_ENGINE";
/// With no open bot for this long, the helper is shut down (it costs about 50 MB of shared WebKit processes).
const IDLE_SHUTDOWN: Duration = Duration::from_secs(10 * 60);
/// More stray WebContent processes than this, and no tool running: the helper is replaced (plan B1 recycle rule).
const STRAY_LIMIT: usize = 8;
/// How long a closed page's WebContent process gets to exit before it counts as a stray.
const STRAY_SETTLE: Duration = Duration::from_secs(10);
/// The width of a preview picture, in points.
const PREVIEW_WIDTH: u32 = 640;

/// The engine behind the bots' pages. B4 adds `Chrome`, for Macs whose WebKit fails the start-up SPI check.
enum Backend {
    WebKit(Rc<Client>),
}

impl Backend {
    fn client(&self) -> &Rc<Client> {
        match self {
            Self::WebKit(client) => client,
        }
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
    tabs: Vec<Tab>,
    active: usize,
    /// Tool calls running on this bot.
    tools: usize,
    /// The panel shows this bot's page (plan B3): it stays awake at full speed.
    shown: bool,
    /// Where the panel's page is on screen, in Cocoa global points (x, y, width, height), as last sent to the helper.
    placed: Option<[f64; 4]>,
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
    backend: Backend,
    spawn: Rc<dyn Fn(LocalBoxFuture<'static, ()>)>,
    stores: RefCell<Stores>,
    bots: RefCell<HashMap<String, Bot>>,
    /// Page id → (bot id, page state), for the helper's events.
    pages: RefCell<HashMap<String, (String, Rc<TabState>)>>,
    last_used: Cell<Instant>,
    choice: Cell<Option<Choice>>,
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

impl Engine {
    /// Starts the engine (not the helper: that starts with the first page). Refused unless `TJOMMIE_BROWSER_ENGINE` is
    /// `webkit`, for a root the build may not use, and without a UI task runner.
    pub fn new(
        config: EngineConfig,
        events: async_channel::Sender<HostEvent>,
        notify: async_channel::Sender<Notification>,
    ) -> Result<Rc<Self>, EngineError> {
        match std::env::var(ENGINE_ENV).as_deref() {
            Ok("webkit") => {}
            Ok(other) => {
                return Err(EngineError::Refused(format!(
                    "{ENGINE_ENV}={other} is not an engine this Mac build has (it has webkit)."
                )));
            }
            Err(_) => return Err(EngineError::refused(REFUSAL)),
        }
        crate::owner_safety::assert_root_allowed(&config.user_data_folder, &config.identity)
            .map_err(|refused| EngineError::Refused(refused.0))?;
        let spawn = config
            .spawn
            .clone()
            .ok_or_else(|| EngineError::refused("The Mac browser needs the app's task runner."))?;
        let exe = client::default_exe().map_err(|error| {
            EngineError::Window(format!("Could not find the browser helper: {error}"))
        })?;
        let stores = Stores::load(&stores_folder(&config));
        let now = (config.clock)();
        Ok(Rc::new_cyclic(|weak: &Weak<Self>| {
            let live = weak.clone();
            let client = Client::new(Setup {
                exe,
                sleep: config.sleep.clone(),
                clock: config.clock.clone(),
                spawn: spawn.clone(),
                live_stores: Rc::new(move || {
                    live.upgrade()
                        .map(|engine| engine.stores.borrow().live())
                        .unwrap_or_default()
                }),
            });
            let listener = weak.clone();
            client.listen(Rc::new(move |event| {
                if let Some(engine) = listener.upgrade() {
                    engine.heard(event);
                }
            }));
            Self {
                weak: weak.clone(),
                config,
                backend: Backend::WebKit(client),
                spawn,
                stores: RefCell::new(stores),
                bots: RefCell::new(HashMap::new()),
                pages: RefCell::new(HashMap::new()),
                last_used: Cell::new(now),
                choice: Cell::new(None),
                _events: events,
                notify,
            }
        }))
    }

    fn client(&self) -> &Rc<Client> {
        self.backend.client()
    }

    fn now(&self) -> Instant {
        (self.config.clock)()
    }

    fn touch(&self) {
        self.last_used.set(self.now());
    }

    /// The engine the helper's start-up check picked (plan B1 "Engine switch"), once the helper has started.
    pub fn choice(&self) -> Option<Choice> {
        self.choice.get()
    }

    fn heard(&self, event: Event) {
        match event {
            Event::Helper(FromHelper::CdpEvent {
                page,
                method,
                params,
            }) => {
                if let Some(state) = self.state_of(&page) {
                    state.heard(&method, params);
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
            }
            Event::Helper(FromHelper::PageCrashed { page }) => {
                log::warn!("a bot's page crashed in the browser helper and is reloading ({page})");
            }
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
        let answer = self.client().request(body).await.map_err(ComError);
        if self.choice.get().is_none()
            && let Some(report) = self.client().spi()
        {
            let choice = spi::choose(&report);
            log::info!("browser engine: {choice:?} (start-up check {report:?})");
            self.choice.set(Some(choice));
        }
        answer
    }

    async fn open_page(&self, page: &str, store: &str, url: &str) -> Result<(), ComError> {
        let bot = self
            .pages
            .borrow()
            .get(page)
            .map(|(bot, _)| bot.clone())
            .unwrap_or_default();
        self.request(ToHelper::OpenPage {
            page: page.to_owned(),
            bot,
            store: store.to_owned(),
            viewport: Viewport::default(),
            url: url.to_owned(),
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
            client: self.client().clone(),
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
                tabs: vec![Tab {
                    page: page.clone(),
                    state,
                }],
                active: 0,
                tools: 0,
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
        (self.bots.borrow().is_empty() && self.client().running())
            .then(|| self.last_used.get() + IDLE_SHUTDOWN)
    }

    /// Closes the bot's browser and clears every kind of website data from its store.
    pub async fn delete_profile(self: &Rc<Self>, id: &str) -> Result<DeleteOutcome, EngineError> {
        self.close_bot(id).await?;
        let Some(store) = self.stores.borrow_mut().kill(id).map_err(kept)? else {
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

    pub async fn control(
        self: &Rc<Self>,
        _bot: &BotIdentity,
        _control: BrowserControl,
        _owner: &str,
        _explicit: bool,
        _check: Option<Check<'_>>,
    ) -> Result<BrowserState, EngineError> {
        Err(not_yet())
    }

    pub async fn remote(
        self: &Rc<Self>,
        _bot: &BotIdentity,
        _command: &NativeBrowserRemoteCommand,
    ) -> Result<Reply, EngineError> {
        Err(not_yet())
    }

    pub fn occlude_bot(&self, _id: &str) {}

    pub fn set_occluded(&self, _value: bool) {}

    pub async fn begin_private(
        self: &Rc<Self>,
        _bot: &BotIdentity,
        _owner: &str,
        _control_epoch: u64,
    ) -> Result<u64, EngineError> {
        Err(not_yet())
    }

    pub async fn end_private(
        self: &Rc<Self>,
        _bot: &BotIdentity,
        _owner: &str,
        _private_epoch: u64,
        _safe_to_resume: impl Future<Output = Result<(), EngineError>>,
    ) -> Result<BrowserState, EngineError> {
        Err(not_yet())
    }

    pub fn state(&self, _bot_id: &str, _owner: &str) -> Result<BrowserState, EngineError> {
        Err(not_yet())
    }

    pub async fn execute(
        self: &Rc<Self>,
        _bot: &BotIdentity,
        _command: NativeBrowserCommand,
    ) -> Result<Reply, EngineError> {
        Err(not_yet())
    }

    pub async fn act(
        self: &Rc<Self>,
        _bot: &BotIdentity,
        _command: &NativeBrowserUiCommand,
        _actor: Actor,
        _check: Option<Check<'_>>,
        _owner: &str,
    ) -> Result<BrowserState, EngineError> {
        Err(not_yet())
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
        self.choice.get() == Some(Choice::WebKit)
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

    pub async fn resize(
        self: &Rc<Self>,
        _bot: &BotIdentity,
        _width: u32,
        _height: u32,
        _check: Option<Check<'_>>,
    ) -> Result<BrowserState, EngineError> {
        Err(not_yet())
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
            && self.client().running()
            && now >= self.last_used.get() + IDLE_SHUTDOWN
        {
            self.client().shutdown().await;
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
            if self.client().running() {
                let closed = self.request(ToHelper::ClosePage { page: tab.page }).await;
                if let Err(error) = closed {
                    log::warn!("could not close a bot's page: {error}");
                }
            }
        }
        let engine = self.clone();
        (self.spawn)(Box::pin(async move {
            engine.sleep(STRAY_SETTLE).await;
            engine.recycle_if_strays().await;
        }));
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
        let busy = self.bots.borrow().values().any(|bot| bot.tools > 0);
        if busy || !self.client().running() {
            return;
        }
        let Ok(stats) = self.helper_stats().await else {
            return;
        };
        if stats.strays.len() > STRAY_LIMIT {
            log::info!(
                "{} closed pages left their processes behind; restarting the browser helper",
                stats.strays.len()
            );
            if let Err(error) = self.client().recycle().await {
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

    pub fn tool_view(&self, _bot_id: &str) -> Result<ToolView, EngineError> {
        Err(not_yet())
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

    pub async fn automation(
        self: &Rc<Self>,
        _bot: &BotIdentity,
    ) -> Result<AutomationSession, EngineError> {
        Err(not_yet())
    }

    pub fn vault_destination(
        &self,
        _bot: &BotIdentity,
        _target: &VaultFillTarget,
        _owner: &str,
    ) -> Result<LoginOrigin, EngineError> {
        Err(not_yet())
    }

    pub async fn begin_vault(
        self: &Rc<Self>,
        _bot: &BotIdentity,
        _target: &VaultFillTarget,
        _owner: &str,
        _origin: &LoginOrigin,
        _check: Check<'_>,
    ) -> Result<u64, EngineError> {
        Err(not_yet())
    }

    pub async fn write_vault(
        self: &Rc<Self>,
        _bot: &BotIdentity,
        _epoch: u64,
        _secret: &VaultSecret,
        _check: Check<'_>,
    ) -> Result<(), EngineError> {
        Err(not_yet())
    }

    pub async fn finish_vault(
        self: &Rc<Self>,
        _bot: &BotIdentity,
        _generation: &str,
        _epoch: u64,
        _mode: VaultFinish,
        _check: Check<'_>,
    ) -> Result<(), EngineError> {
        Err(not_yet())
    }

    /// The helper's process id while it runs (the crash check kills it).
    pub fn helper_pid(&self) -> Option<u32> {
        self.client().pid()
    }
}

/// `<root>/data`: the data store map sits beside the Windows engine's `webview2` folder.
fn stores_folder(config: &EngineConfig) -> PathBuf {
    config
        .user_data_folder
        .parent()
        .map_or_else(|| config.user_data_folder.clone(), PathBuf::from)
}

/// One page, for a tool: DevTools-shaped calls go to the helper's shim (plan B1).
#[derive(Clone)]
pub struct TabHandle {
    client: Rc<Client>,
    page: String,
    state: Rc<TabState>,
}

impl TabHandle {
    pub fn id(&self) -> &str {
        &self.page
    }

    /// One DevTools-shaped call, `params` and the reply as JSON text, as `ICoreWebView2::CallDevToolsProtocolMethod`.
    pub async fn call(&self, method: &str, params: &str) -> Result<String, ComError> {
        self.client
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
        let answer = self
            .client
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

/// A person's automation session (B2 brings it to the Mac); [`Engine::automation`] refuses until then.
pub struct AutomationSession {
    tab: TabHandle,
}

impl AutomationSession {
    pub fn tab(&self) -> &TabHandle {
        &self.tab
    }

    pub fn tab_by_id(&self, _id: &str) -> Result<TabHandle, EngineError> {
        Err(not_yet())
    }

    pub fn finish(self) -> Result<(), EngineError> {
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::browser::ParentWindow;

    #[test]
    fn a_mac_engine_refuses_to_start_unless_webkit_is_switched_on() {
        if std::env::var_os(ENGINE_ENV).is_some() {
            return;
        }
        let root = std::env::temp_dir().join("tjommie-engine-refusal");
        let config = EngineConfig::new(ParentWindow, root, crate::identity::E2E);
        let (events, _) = async_channel::unbounded();
        let (notify, _) = async_channel::unbounded();
        let refused = Engine::new(config, events, notify)
            .err()
            .map(|error| error.to_string());
        assert_eq!(refused.as_deref(), Some(REFUSAL));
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
