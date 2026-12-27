//! This PC's bots' browsers, as the panel drives them (Phase 3 plan T3.2–T3.5 seen from T3.7). The engine lives on the UI
//! thread with the app's window as its parent. Its WebView2 callbacks only push typed messages, which a task here applies
//! in order (the bridge rule, GPUI limit 5); what it tells the app (`Notification`) reaches the panel through this global.
//! Win32 calls made from a draw or a handler are queued with `defer`.

use std::collections::HashMap;
use std::path::Path;
use std::rc::Rc;
use std::time::{Duration, Instant};

use desktop_host::browser::Bounds as PageBounds;
use desktop_host::browser::engine::{
    Actor, Engine, EngineConfig, EngineError, HostEvent, LOCAL, Notification, Panel,
};
use desktop_host::browser::keyboard::{Chord, FocusDirection};
use desktop_host::browser::{BotIdentity, ParentWindow};
use desktop_host::identity::Identity;
use futures::future::LocalBoxFuture;
use gpui::{AnyWindowHandle, App, Bounds, Global, Keystroke, Pixels, Window};
use protocol::browser::{BrowserControl, BrowserState};
use protocol::model::Bot;
use protocol::native_browser::NativeBrowserUiCommand;
#[cfg(windows)]
use windows::Win32::Foundation::HWND;

#[cfg(target_os = "macos")]
use super::chrome;
#[cfg(target_os = "macos")]
use super::mac_panel::{MacPanel, Shown};
use super::{BrowserCommand, BrowserView, SignIn};
use crate::guard::{guarded, guarded_async};
use crate::keymap;
#[cfg(target_os = "macos")]
use crate::model::browser_geometry::sign_in_addresses;

/// How often the engine's timers are looked at (the 10 min idle close, the 30 s low-memory target).
// ponytail: a fixed 1 s tick; a timer per `next_deadline` if the wakeups ever show in an idle CPU profile.
const TICK: Duration = Duration::from_secs(1);

pub struct LocalBrowser {
    engine: Rc<Engine>,
    /// Each bot's newest browser state, from the engine's replies and notifications.
    states: HashMap<String, BrowserState>,
    /// The bots whose pages the panel has opened, as the engine knows them.
    identities: HashMap<String, BotIdentity>,
    /// What went wrong for a bot, or what the engine says to the person about it.
    errors: HashMap<String, String>,
    /// The bots whose person signs in through an ordinary Chrome window now (macOS), and how far that is.
    signing: HashMap<String, SignIn>,
    /// The app chords the pages give back, with the keystroke each dispatches.
    chords: Vec<(Chord, Keystroke)>,
    /// Where the keyboard goes when it leaves a page: set by the panel as it draws its controls.
    pub focus_return: Option<FocusReturn>,
    /// macOS: the panel's live page (plan B3).
    #[cfg(target_os = "macos")]
    mac: MacPanel,
}

/// Puts the keyboard where it goes when it leaves a page, by the direction it left in.
pub type FocusReturn = Rc<dyn Fn(FocusDirection, &mut Window, &mut App)>;

impl Global for LocalBrowser {}

/// A chord as the engine matches it, for an app keystroke (`ctrl-=` is `Ctrl+=`, `escape` is `Escape`).
pub fn chord(keystroke: &Keystroke) -> Option<Chord> {
    let mut text = String::new();
    for (held, name) in [
        (keystroke.modifiers.control, "Ctrl+"),
        (keystroke.modifiers.shift, "Shift+"),
        (keystroke.modifiers.alt, "Alt+"),
    ] {
        if held {
            text.push_str(name);
        }
    }
    text.push_str(&keystroke.key);
    Chord::parse(&text)
}

/// The engine's name for a bot, from the daemon's.
pub fn identity(bot: &Bot) -> BotIdentity {
    BotIdentity {
        id: bot.id.clone(),
        name: bot.name.clone(),
        home_folder: bot.home_folder.clone(),
        project_folder: bot.project_folder.clone(),
    }
}

/// Whether `state` is no older than `shown` (`native-browser-session.ts` `#accept`): another generation, or a revision
/// at least as new.
pub fn newer(shown: Option<&BrowserState>, state: &BrowserState) -> bool {
    match shown {
        Some(shown) if shown.generation == state.generation => {
            match (shown.revision, state.revision) {
                (Some(shown), Some(state)) => state >= shown,
                _ => true,
            }
        }
        _ => true,
    }
}

/// Logical bounds to physical pixels in the window's client area, each edge rounded the way the compositor rounds it,
/// so neighbouring edges stay together (spike `physical`).
pub fn physical(bounds: Bounds<Pixels>, scale: f32) -> PageBounds {
    let edge = |value: Pixels| (f32::from(value) * scale).round() as i32;
    PageBounds {
        left: edge(bounds.origin.x),
        top: edge(bounds.origin.y),
        right: edge(bounds.origin.x + bounds.size.width),
        bottom: edge(bounds.origin.y + bounds.size.height),
    }
}

/// The part of the page window inside the panel, in the page window's own coordinates (spike `panel_bounds_clip`).
pub fn clip_to(page: &PageBounds, panel: &PageBounds) -> PageBounds {
    PageBounds {
        left: (panel.left - page.left).max(0),
        top: (panel.top - page.top).max(0),
        right: (panel.right - page.left).min(page.right - page.left),
        bottom: (panel.bottom - page.top).min(page.bottom - page.top),
    }
}

/// The engine's settings: the app's window as its pages' parent, its waits on GPUI's timer (M3b L7), and its tasks on
/// the UI thread.
fn engine_config(parent: ParentWindow, root: &Path, identity: Identity, cx: &App) -> EngineConfig {
    let mut config = EngineConfig::new(parent, root.join("data").join("webview2"), identity);
    let timers = cx.background_executor().clone();
    config.sleep = Rc::new(move |duration| Box::pin(timers.timer(duration)));
    let executor = cx.foreground_executor().clone();
    config.spawn = Some(Rc::new(move |task: LocalBoxFuture<'static, ()>| {
        let task = guarded_async("a browser task", task);
        // unguarded: a future, not a closure; guarded_async wraps it on the line above
        executor.spawn(task).detach();
    }));
    #[cfg(target_os = "macos")]
    {
        config.on_stream = Some(Rc::new(|message| {
            Box::pin(async move {
                let Some(sender) = STREAM.with_borrow(Clone::clone) else {
                    return false;
                };
                sender.send(&message).await
            })
        }));
    }
    config
}

#[cfg(target_os = "macos")]
thread_local! {
    /// The running daemon's bridge, where the engine posts the phone page mirror's batches; none between daemons.
    static STREAM: std::cell::RefCell<Option<desktop_host::browser::host_bridge::StreamSender>> =
        const { std::cell::RefCell::new(None) };
}

/// macOS: the daemon the engine's page mirror goes to (`None` while no daemon's clients run). UI thread only.
#[cfg(target_os = "macos")]
pub(crate) fn set_stream(sender: Option<desktop_host::browser::host_bridge::StreamSender>) {
    STREAM.set(sender);
}

#[cfg(windows)]
pub(crate) fn window_hwnd(window: &Window) -> Option<HWND> {
    match raw_window_handle::HasWindowHandle::window_handle(window)
        .ok()?
        .as_raw()
    {
        raw_window_handle::RawWindowHandle::Win32(handle) => {
            Some(HWND(handle.hwnd.get() as *mut _))
        }
        _ => None,
    }
}

/// The app's window as the parent of the engine's pages: its Win32 handle.
#[cfg(windows)]
pub(crate) fn parent_of(window: &Window) -> Option<ParentWindow> {
    window_hwnd(window)
}

/// macOS: the parent is only a marker: the pages live in the bots' own Chrome and the panel paints them. The remote PC's
/// browsers are drawn by `remote.rs`, which needs none.
#[cfg(not(windows))]
pub(crate) fn parent_of(_window: &Window) -> Option<ParentWindow> {
    Some(ParentWindow)
}

impl LocalBrowser {
    /// Starts the engine for `window`, with the browsers' data under `<root>/data/webview2`. Nothing of WebView2 starts
    /// until a bot's page is first shown. Without it (no window handle, a refused root) the panel says so.
    pub fn start(window: &mut Window, identity: Identity, cx: &mut App) {
        let started = Self::create(window, identity, cx);
        // macOS: the panel says why the browser is off (Google Chrome is not installed).
        #[cfg(target_os = "macos")]
        cx.set_global(BrowserOff(started.as_ref().err().cloned()));
        if let Err(error) = started {
            log::error!("The bots' browsers are off: {error}");
        }
    }

    fn create(window: &mut Window, identity: Identity, cx: &mut App) -> Result<(), String> {
        let parent = parent_of(window).ok_or("the window has no Win32 handle")?;
        let root = identity.data_root()?;
        let (events, inbox) = async_channel::unbounded::<HostEvent>();
        let (notify, notices) = async_channel::unbounded::<Notification>();
        let config = engine_config(parent, &root, identity, cx);
        let engine = Engine::new(config, events, notify).map_err(|error| error.to_string())?;
        let chords = keymap::page_forwarded()
            .into_iter()
            .filter_map(|keystroke| Some((chord(&keystroke)?, keystroke)))
            .collect::<Vec<_>>();
        engine.set_forwarded_chords(chords.iter().map(|(chord, _)| *chord).collect());
        cx.set_global(LocalBrowser {
            engine: engine.clone(),
            states: HashMap::new(),
            identities: HashMap::new(),
            errors: HashMap::new(),
            signing: HashMap::new(),
            chords,
            focus_return: None,
            #[cfg(target_os = "macos")]
            mac: MacPanel::default(),
        });
        let applying = engine.clone();
        cx.spawn(async move |_| {
            guarded_async("apply the browsers' events", async move {
                while let Ok(event) = inbox.recv().await {
                    applying.apply_event(event).await;
                }
            })
            .await
        })
        .detach();
        let handle = window.window_handle();
        cx.spawn(async move |cx| {
            guarded_async("hear the browsers", async move {
                while let Ok(notification) = notices.recv().await {
                    cx.update(|cx| hear(notification, handle, cx));
                }
            })
            .await
        })
        .detach();
        let ticking = engine.clone();
        cx.spawn(async move |cx| {
            guarded_async("tick the browsers", async move {
                loop {
                    cx.background_executor().timer(TICK).await;
                    ticking.tick(Instant::now()).await;
                }
            })
            .await
        })
        .detach();
        // A hidden or minimized window shows no page; a stream or a tool still keeps its page awake.
        let visible = engine.clone();
        window
            .observe_window_visibility(move |visibility, _, _| {
                guarded("follow the window's visibility", || {
                    visible.set_window_visible(visibility.is_visible())
                });
            })
            .detach();
        Ok(())
    }

    /// The engine, for what drives it besides the panel once wired: the `/browser-host` bridge (T3.2) and a clean quit.
    /// The bridge also calls `Engine::daemon_restarted` when the daemon restarts (M3b L4; nothing calls it yet).
    pub fn engine(cx: &App) -> Option<Rc<Engine>> {
        cx.try_global::<LocalBrowser>()
            .map(|local| local.engine.clone())
    }

    /// What the panel shows of a bot's browser: its state and what went wrong; the page itself is WebView2's.
    pub fn view(bot_id: &str, cx: &App) -> BrowserView {
        let Some(local) = cx.try_global::<LocalBrowser>() else {
            // macOS: why the browser is off (Google Chrome is not installed), instead of a host that is not there.
            #[cfg(target_os = "macos")]
            if let Some(off) = cx.try_global::<BrowserOff>().and_then(|off| off.0.clone()) {
                return BrowserView {
                    error: Some(off),
                    ..BrowserView::default()
                };
            }
            return BrowserView {
                error: Some(
                    "The browser host is offline. Reconnect to watch or take control.".into(),
                ),
                ..BrowserView::default()
            };
        };
        if let Some(&sign_in) = local.signing.get(bot_id) {
            return BrowserView {
                sign_in,
                ..BrowserView::default()
            };
        }
        let state = local.states.get(bot_id).cloned();
        let error = local.errors.get(bot_id).cloned();
        // macOS: the panel paints the page's newest screencast frame.
        #[cfg(target_os = "macos")]
        let frame = local.engine.panel_frame(bot_id);
        #[cfg(not(target_os = "macos"))]
        let frame = None;
        BrowserView {
            state,
            frame,
            error,
            busy: false,
            sign_in: if cfg!(target_os = "macos") {
                SignIn::Offered
            } else {
                SignIn::Off
            },
        }
    }

    /// Opens the bot's browser into the panel at `panel` (opening it first if needed), taking the panel from any other bot.
    pub fn mount(bot: &Bot, panel: Panel, cx: &mut App) {
        let Some(local) = local_mut(cx) else {
            return;
        };
        let identity = identity(bot);
        local.identities.insert(bot.id.clone(), identity.clone());
        let engine = local.engine.clone();
        cx.spawn(async move |cx| {
            guarded_async("open a bot's browser", async move {
                let result = engine.mount(&identity, Some(panel)).await;
                cx.update(|cx| accept(&identity.id, result, cx));
            })
            .await
        })
        .detach();
    }

    /// Puts the open page where the panel's page area is this frame. Win32 work, so after the draw.
    pub fn place(bot_id: &str, panel: Option<Panel>, window: &Window, cx: &mut App) {
        #[cfg(target_os = "macos")]
        place_live(bot_id, panel, window, cx);
        let Some(engine) = Self::engine(cx) else {
            return;
        };
        let bot_id = bot_id.to_owned();
        window.defer(cx, move |_, _| {
            guarded("place a bot's page", || {
                // Not open yet (its mount is on its way): nothing to place.
                let _ = engine.set_panel(&bot_id, panel);
            });
        });
    }

    /// The panel left the bot's page: a page dialog the person left open is dismissed, the page goes, and the browser
    /// goes back to the bot (`native-browser-session.ts` `#handBack`).
    pub fn hide(bot_id: &str, cx: &mut App) {
        #[cfg(target_os = "macos")]
        if let Some(local) = local_mut(cx) {
            local.mac.hide(bot_id);
        }
        let Some(local) = cx.try_global::<LocalBrowser>() else {
            return;
        };
        let engine = local.engine.clone();
        let dismiss = local.states.get(bot_id).and_then(|state| {
            let dialog = state
                .dialog
                .as_ref()
                .filter(|_| state.control == BrowserControl::Human)?;
            let identity = local.identities.get(bot_id)?.clone();
            Some((
                identity,
                NativeBrowserUiCommand::Dialog {
                    generation: state.generation.clone(),
                    page_id: dialog.page_id.clone(),
                    accept: false,
                    prompt_text: None,
                },
            ))
        });
        let bot_id = bot_id.to_owned();
        cx.spawn(async move |_| {
            guarded_async("hand a bot's browser back", async move {
                if let Some((identity, dialog)) = dismiss {
                    let _ = engine
                        .act(&identity, &dialog, Actor::Human, None, LOCAL)
                        .await;
                }
                engine.hide_bot(&bot_id).await;
            })
            .await
        })
        .detach();
    }

    /// Runs the person's command on a bot's browser, on the page and generation they saw.
    pub fn command(bot: &Bot, command: BrowserCommand, cx: &mut App) {
        #[cfg(target_os = "macos")]
        match command {
            BrowserCommand::SignIn => return sign_in(bot, cx),
            BrowserCommand::SignedIn => return signed_in(&bot.id, cx),
            _ => {}
        }
        let Some(local) = cx.try_global::<LocalBrowser>() else {
            return;
        };
        let state = local.states.get(&bot.id);
        let generation = state.map(|state| state.generation.clone());
        let page = state.and_then(|state| state.active_page_id.clone());
        let ui = match command {
            BrowserCommand::SetControl(control) => {
                Some(NativeBrowserUiCommand::Control { control })
            }
            BrowserCommand::Retry => Some(NativeBrowserUiCommand::Open),
            BrowserCommand::Navigate(url) => {
                generation
                    .zip(page)
                    .map(|(generation, page_id)| NativeBrowserUiCommand::Navigate {
                        generation,
                        page_id,
                        url,
                    })
            }
            BrowserCommand::History(action) => {
                generation
                    .zip(page)
                    .map(|(generation, page_id)| NativeBrowserUiCommand::History {
                        generation,
                        page_id,
                        action,
                    })
            }
            BrowserCommand::Tab { action, page_id } => {
                generation.map(|generation| NativeBrowserUiCommand::Tab {
                    generation,
                    action,
                    page_id,
                })
            }
            // The dialog open, on the page it belongs to (which may not be the page in front).
            BrowserCommand::Dialog {
                accept,
                prompt_text,
            } => state.and_then(|state| {
                let dialog = state.dialog.as_ref()?;
                Some(NativeBrowserUiCommand::Dialog {
                    generation: state.generation.clone(),
                    page_id: dialog.page_id.clone(),
                    accept,
                    prompt_text,
                })
            }),
            // This PC's page is WebView2's own, and a Mac's Chrome frames need no answer: nothing to tell the engine.
            BrowserCommand::Drawn(_) => None,
            // The panel places and hides this PC's page itself (`mount`, `place`, `hide`).
            BrowserCommand::Show | BrowserCommand::Hide => None,
            // Only a Mac offers them, and they are done above.
            BrowserCommand::SignIn | BrowserCommand::SignedIn => None,
        };
        let Some(ui) = ui else {
            return;
        };
        let engine = local.engine.clone();
        let identity = identity(bot);
        cx.spawn(async move |cx| {
            guarded_async("run a browser command", async move {
                let result = engine.act(&identity, &ui, Actor::Human, None, LOCAL).await;
                cx.update(|cx| accept(&identity.id, result, cx));
            })
            .await
        })
        .detach();
    }

    /// A PNG of what the bot's page shows now, for the snapshot variant and the shield; the page must be visible.
    pub fn capture(
        bot_id: &str,
        cx: &App,
    ) -> Option<impl Future<Output = Result<Vec<u8>, EngineError>> + use<>> {
        let engine = Self::engine(cx)?;
        let bot_id = bot_id.to_owned();
        Some(async move { engine.capture_preview(&bot_id).await })
    }

    /// Raises the shield over the bot's page: a picture of it, then its window out of the way.
    pub fn raise_shield(bot_id: &str, cx: &App) -> Option<impl Future<Output = Vec<u8>> + use<>> {
        let engine = Self::engine(cx)?;
        let bot_id = bot_id.to_owned();
        Some(async move { engine.raise_shield(&bot_id).await.png })
    }

    /// Lowers the shield: the live page comes back.
    pub fn lower_shield(bot_id: &str, window: &Window, cx: &mut App) {
        let Some(engine) = Self::engine(cx) else {
            return;
        };
        let bot_id = bot_id.to_owned();
        window.defer(cx, move |_, _| {
            guarded("lower the browser shield", || engine.lower_shield(&bot_id));
        });
    }

    /// The keyboard belongs to the app: a click landed outside the page.
    pub fn focus_app(window: &Window, cx: &mut App) {
        #[cfg(target_os = "macos")]
        if let Some(local) = cx.try_global::<LocalBrowser>() {
            local.mac.focus_app();
        }
        let Some(engine) = Self::engine(cx) else {
            return;
        };
        window.defer(cx, move |_, _| {
            guarded("take the keyboard back", || engine.focus_app());
        });
    }

    /// The display scale or the app zoom changed: every page is placed again.
    pub fn rescaled(window: &Window, cx: &mut App) {
        let Some(engine) = Self::engine(cx) else {
            return;
        };
        window.defer(cx, move |_, _| {
            guarded("place the pages again", || engine.dpi_changed());
        });
    }
}

/// macOS: why this PC's agent browser is off, if it is (Google Chrome is not installed): the panel says so.
#[cfg(target_os = "macos")]
struct BrowserOff(Option<String>);

#[cfg(target_os = "macos")]
impl Global for BrowserOff {}

/// macOS: the page's size and its input view follow the page area, after the draw (AppKit work).
#[cfg(target_os = "macos")]
fn place_live(bot_id: &str, panel: Option<Panel>, window: &Window, cx: &mut App) {
    let Some(panel) = panel else {
        return;
    };
    let bot_id = bot_id.to_owned();
    window.defer(cx, move |window, cx| {
        guarded("place the panel's live page", || {
            let Some(local) = local_mut(cx) else {
                return;
            };
            let state = local.states.get(&bot_id);
            let shown = Shown {
                human: chrome::human(state),
                private: chrome::private(state),
            };
            let engine = local.engine.clone();
            local.mac.place(&engine, &bot_id, &panel, shown, window);
            // The person clicked into the page: GPUI's own focus (the address bar) lets go, so Cmd+A reaches the page.
            if local.mac.page_has_keyboard() && window.focused(cx).is_some() {
                window.blur(cx);
            }
        });
    });
}

fn local_mut(cx: &mut App) -> Option<&mut LocalBrowser> {
    if cx.has_global::<LocalBrowser>() {
        Some(cx.global_mut::<LocalBrowser>())
    } else {
        None
    }
}

/// Signs in through an ordinary Chrome window on the bot's profile: the person takes control, the bot's browser closes for
/// it, and its tabs come back when they are done.
#[cfg(target_os = "macos")]
fn sign_in(bot: &Bot, cx: &mut App) {
    let Some(local) = local_mut(cx) else {
        return;
    };
    if local.signing.contains_key(&bot.id) {
        return;
    }
    let urls = local
        .states
        .get(&bot.id)
        .map(sign_in_addresses)
        .unwrap_or_default();
    local.signing.insert(bot.id.clone(), SignIn::Waiting);
    let engine = local.engine.clone();
    let identity = identity(bot);
    cx.refresh_windows();
    cx.spawn(async move |cx| {
        guarded_async("sign in with Chrome", async move {
            let control = NativeBrowserUiCommand::Control {
                control: BrowserControl::Human,
            };
            let taken = engine
                .act(&identity, &control, Actor::Human, None, LOCAL)
                .await;
            let result = match taken {
                Ok(_) => engine.sign_in(&identity, urls).await,
                Err(error) => Err(error),
            };
            cx.update(|cx| {
                if let Some(local) = local_mut(cx) {
                    local.signing.remove(&identity.id);
                    // Nothing came back: without the old tabs, the panel offers to open the browser again.
                    if local.engine.state(&identity.id, LOCAL).is_err() {
                        local.states.remove(&identity.id);
                    }
                }
                accept(&identity.id, result, cx);
            });
        })
        .await
    })
    .detach();
}

/// The person is done in the window of [`sign_in`].
#[cfg(target_os = "macos")]
fn signed_in(bot_id: &str, cx: &mut App) {
    if let Some(local) = local_mut(cx)
        && let Some(sign_in) = local.signing.get_mut(bot_id)
        && local.engine.signed_in(bot_id)
    {
        *sign_in = SignIn::Saving;
        cx.refresh_windows();
    }
}

/// A command's answer: its state shown unless something newer was, or what went wrong.
fn accept(bot_id: &str, result: Result<BrowserState, EngineError>, cx: &mut App) {
    let Some(local) = local_mut(cx) else {
        return;
    };
    match result {
        Ok(state) => {
            local.errors.remove(bot_id);
            if newer(local.states.get(bot_id), &state) {
                local.states.insert(bot_id.to_owned(), state);
            }
        }
        Err(error) => {
            local.errors.insert(bot_id.to_owned(), error.to_string());
        }
    }
    cx.refresh_windows();
}

/// What the engine says: a state to draw, words for the person, the keyboard leaving a page, or an app chord.
fn hear(notification: Notification, handle: AnyWindowHandle, cx: &mut App) {
    match notification {
        Notification::State(state) => {
            if let Some(local) = local_mut(cx)
                // The browser a sign-in opened again counts its revisions from the start.
                && (local.signing.contains_key(&state.bot_id)
                    || newer(local.states.get(&state.bot_id), &state))
            {
                local.states.insert(state.bot_id.clone(), *state);
                cx.refresh_windows();
            }
        }
        Notification::Notice { bot_id, message } => {
            if let Some(local) = local_mut(cx) {
                local.errors.insert(bot_id, message);
                cx.refresh_windows();
            }
        }
        Notification::FocusReturn { direction, .. } => {
            let Some(focus_return) = cx
                .try_global::<LocalBrowser>()
                .and_then(|local| local.focus_return.clone())
            else {
                return;
            };
            let _ = handle.update(cx, |_, window, cx| focus_return(direction, window, cx));
        }
        Notification::Shortcut { chord, .. } => {
            let keystroke = cx.try_global::<LocalBrowser>().and_then(|local| {
                local
                    .chords
                    .iter()
                    .find(|(known, _)| *known == chord)
                    .map(|(_, keystroke)| keystroke.clone())
            });
            if let Some(keystroke) = keystroke {
                let _ = handle.update(cx, |_, window, cx| window.dispatch_keystroke(keystroke, cx));
            }
        }
        #[cfg(target_os = "macos")]
        Notification::PanelFrame => cx.refresh_windows(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui::{point, px, size};

    /// The engine waits on GPUI's timer (M3b L7, review F8), not on a thread of its own: the app's clock ends a wait.
    #[gpui::test]
    async fn the_engine_waits_on_the_apps_timer(cx: &mut gpui::TestAppContext) {
        use std::cell::Cell;

        let root = std::env::temp_dir();
        #[cfg(windows)]
        let parent = HWND::default();
        #[cfg(not(windows))]
        let parent = ParentWindow;
        let config = cx.update(|cx| engine_config(parent, &root, desktop_host::identity::E2E, cx));
        let woke = Rc::new(Cell::new(false));
        let waking = woke.clone();
        let wait = (config.sleep)(Duration::from_secs(30));
        let executor = cx.foreground_executor().clone();
        // unguarded: a test's task, not a UI handler
        let task = executor.spawn(async move {
            wait.await;
            waking.set(true);
        });
        task.detach();
        cx.run_until_parked();
        assert!(!woke.get(), "it waits");
        cx.executor().advance_clock(Duration::from_secs(30));
        cx.run_until_parked();
        assert!(woke.get(), "and the app's clock ends the wait");
    }

    #[test]
    fn every_forwarded_app_chord_has_an_engine_chord() {
        let forwarded = keymap::page_forwarded();
        let chords: Vec<Chord> = forwarded.iter().filter_map(chord).collect();
        assert_eq!(chords.len(), forwarded.len(), "{forwarded:?}");
        assert!(chords.contains(&Chord::parse("Ctrl+B").unwrap()));
        assert!(chords.contains(&Chord::parse("Escape").unwrap()));
        assert!(chords.contains(&Chord::parse("Ctrl+=").unwrap()));
    }

    #[test]
    fn the_page_rect_rounds_each_edge_and_the_clip_keeps_the_part_inside_the_panel() {
        let bounds = Bounds::new(point(px(100.25), px(50.)), size(px(400.), px(300.5)));
        assert_eq!(
            physical(bounds, 1.5),
            PageBounds {
                left: 150,
                top: 75,
                right: 750,
                bottom: 526
            }
        );
        // The page is laid out at its open width; the panel shows only its left 200 px so far.
        let page = PageBounds {
            left: 1000,
            top: 100,
            right: 1600,
            bottom: 900,
        };
        let panel = PageBounds {
            left: 990,
            top: 60,
            right: 1200,
            bottom: 920,
        };
        assert_eq!(
            clip_to(&page, &panel),
            PageBounds {
                left: 0,
                top: 0,
                right: 200,
                bottom: 800
            }
        );
    }

    #[test]
    fn a_reply_older_than_the_shown_state_is_dropped() {
        let state = |generation: &str, revision: Option<u64>| BrowserState {
            bot_id: "b1".into(),
            generation: generation.into(),
            control: BrowserControl::Bot,
            control_epoch: None,
            private_epoch: None,
            private_active: None,
            can_control: None,
            revision,
            viewport_revision: None,
            busy: None,
            active_page_id: None,
            tabs: Vec::new(),
            dialog: None,
        };
        let shown = state("g1", Some(5));
        assert!(!newer(Some(&shown), &state("g1", Some(4))));
        assert!(newer(Some(&shown), &state("g1", Some(5))));
        assert!(
            newer(Some(&shown), &state("g2", Some(1))),
            "a new generation"
        );
        assert!(newer(None, &shown));
    }
}
