//! The browser helper process (plan B1): a background AppKit app with no Dock icon that owns every agent page. The
//! desktop starts it with one end of a socket pair on fd 3 and talks [`super::wire`] over it. A reader thread turns
//! frames into requests; the main thread runs AppKit and the request tasks in turns of a few milliseconds.

use std::os::fd::FromRawFd as _;
use std::os::unix::net::UnixStream;
use std::ptr::NonNull;
use std::sync::mpsc;
use std::time::Duration;

use block2::RcBlock;
use futures::executor::LocalPool;
use objc2::MainThreadMarker;
use objc2::rc::autoreleasepool;
use objc2_app_kit::{NSApplication, NSApplicationActivationPolicy, NSEventMask};
use objc2_foundation::{
    NSArray, NSDate, NSDefaultRunLoopMode, NSError, NSPoint, NSProcessInfo, NSRect, NSSize,
    NSString, NSUUID,
};
use objc2_web_kit::WKWebsiteDataStore;

use super::wire::{
    self, Frame, FromHelper, HelperStats, MouseEvent, Nav, PagePid, PersonInput, Request, ToHelper,
    WIRE_VERSION,
};
use super::{input, page, probe, recorder, rt, shim, spi};

/// The socket the desktop hands over.
const DESKTOP_FD: i32 = 3;
/// How long AppKit may sleep in one turn while a request waits on WebKit, and while nothing does.
const BUSY_TURN: f64 = 0.005;
const IDLE_TURN: f64 = 0.010;
/// The longest a data store call may take before the helper moves on.
const STORE_WAIT: Duration = Duration::from_secs(10);

/// The helper's `main`; returns the exit code.
pub fn run() -> u8 {
    let Some(mtm) = MainThreadMarker::new() else {
        eprintln!("the browser helper must run on the main thread");
        return 2;
    };
    if std::env::args().any(|arg| arg == "--probe") {
        return probe::run(mtm);
    }
    // SAFETY: F_GETFD only reads the descriptor's flags; it fails when fd 3 is not open.
    if unsafe { libc::fcntl(DESKTOP_FD, libc::F_GETFD) } < 0 {
        eprintln!("the browser helper is started by Tjommie, with its socket on fd 3");
        return 2;
    }
    // SAFETY: fd 3 is open (checked above) and nothing else in this process owns it. CLOEXEC keeps it out of any
    // process WebKit starts.
    let socket = unsafe {
        libc::fcntl(DESKTOP_FD, libc::F_SETFD, libc::FD_CLOEXEC);
        UnixStream::from_raw_fd(DESKTOP_FD)
    };
    let input = match socket.try_clone() {
        Ok(input) => input,
        Err(error) => {
            eprintln!("the browser helper could not read its socket: {error}");
            return 2;
        }
    };
    rt::set_out(socket);
    let requests = read_requests(input);

    let app = NSApplication::sharedApplication(mtm);
    let _ = app.setActivationPolicy(NSApplicationActivationPolicy::Accessory);
    app.finishLaunching();
    spi::block_native_drags();
    let mut pool = LocalPool::new();
    rt::set_spawner(pool.spawner());

    while !rt::quitting() {
        autoreleasepool(|_| pump(&app, if rt::busy() { BUSY_TURN } else { IDLE_TURN }));
        loop {
            match requests.try_recv() {
                Ok(Ok(request)) => rt::spawn(handle(mtm, request)),
                Ok(Err(why)) => {
                    eprintln!("the browser helper is stopping: {why}");
                    rt::quit();
                }
                Err(mpsc::TryRecvError::Empty) => break,
                Err(mpsc::TryRecvError::Disconnected) => {
                    rt::quit();
                    break;
                }
            }
        }
        rt::fire_timers();
        pool.run_until_stalled();
    }
    for open in page::all() {
        let _ = page::remove(&open.id);
        open.close();
    }
    0
}

/// Hands AppKit every event that is waiting, sleeping at most `wait` seconds for the first.
pub(super) fn pump(app: &NSApplication, wait: f64) {
    let mut until = NSDate::dateWithTimeIntervalSinceNow(wait);
    // SAFETY: NSDefaultRunLoopMode is an immutable AppKit constant.
    let mode = unsafe { NSDefaultRunLoopMode };
    while let Some(event) = app.nextEventMatchingMask_untilDate_inMode_dequeue(
        NSEventMask::Any,
        Some(&until),
        mode,
        true,
    ) {
        app.sendEvent(&event);
        until = NSDate::distantPast();
    }
}

/// A thread that decodes the desktop's frames; an error (or the desktop going away) is the last message.
fn read_requests(mut input: UnixStream) -> mpsc::Receiver<Result<Request, String>> {
    let (sender, receiver) = mpsc::channel();
    std::thread::spawn(move || {
        loop {
            let message = match wire::read_frame(&mut input) {
                Ok(Some(Frame::Control(body))) => {
                    wire::decode::<Request>(&body).map_err(|error| error.to_string())
                }
                Ok(Some(Frame::Bulk { .. })) => Err("the desktop sent a bulk frame".to_owned()),
                Ok(None) => Err("the desktop closed the connection".to_owned()),
                Err(error) => Err(error.to_string()),
            };
            let last = message.is_err();
            if sender.send(message).is_err() || last {
                break;
            }
        }
    });
    receiver
}

fn no_page(id: &str) -> String {
    format!("there is no page {id}")
}

async fn handle(mtm: MainThreadMarker, request: Request) {
    let id = request.id;
    let result = match request.body {
        ToHelper::Hello {
            wire_version,
            live_stores,
        } => {
            hello(mtm, wire_version, &live_stores).await;
            return;
        }
        ToHelper::OpenPage {
            page: page_id,
            bot: _,
            store,
            viewport,
            url,
        } => open_page(mtm, &page_id, &store, viewport, url).await,
        ToHelper::ClosePage { page: page_id } => {
            if let Some(open) = page::remove(&page_id) {
                open.close();
            }
            Ok("{}".to_owned())
        }
        ToHelper::SetNeed {
            page: page_id,
            need,
        } => page::get(&page_id)
            .map(|open| {
                open.set_need(need);
                "{}".to_owned()
            })
            .ok_or_else(|| no_page(&page_id)),
        ToHelper::Cdp {
            page: page_id,
            method,
            params,
        } => match page::get(&page_id) {
            Some(open) => shim::dispatch(&open, &method, &params).await,
            None => Err(no_page(&page_id)),
        },
        ToHelper::Ui { page: page_id, nav } => match page::get(&page_id) {
            Some(open) => open.navigate(&nav).await.map(|ok| ok.to_string()),
            None => Err(no_page(&page_id)),
        },
        ToHelper::Snapshot {
            page: page_id,
            width,
        } => {
            let picture = match page::get(&page_id) {
                Some(open) => open.picture(width, false).await,
                None => Err(no_page(&page_id)),
            };
            match picture {
                Ok(png) => {
                    rt::emit_bulk(id, &png);
                    return;
                }
                Err(error) => Err(error),
            }
        }
        ToHelper::Mirror { page: page_id, op } => match page::get(&page_id) {
            Some(open) => recorder::mirror(&open, op),
            None => Err(no_page(&page_id)),
        },
        ToHelper::Resource { page: page_id, url } => match page::get(&page_id) {
            Some(open) => recorder::resource(&open, &url).await,
            None => Err(no_page(&page_id)),
        },
        ToHelper::ClearStore { store } => {
            recorder::forget_store(&store);
            clear_store(mtm, &store).await
        }
        ToHelper::Place {
            page: page_id,
            x,
            y,
            width,
            height,
        } => match page::get(&page_id) {
            Some(open) => {
                let rect = NSRect::new(NSPoint::new(x, y), NSSize::new(width, height));
                let context = open.place(rect);
                if let Some(context_id) = context {
                    rt::emit(&FromHelper::LayerContext {
                        page: page_id,
                        context_id,
                    });
                }
                Ok(serde_json::json!({ "contextId": context }).to_string())
            }
            None => Err(no_page(&page_id)),
        },
        ToHelper::ShowWindow {
            page: page_id,
            show,
        } => page::get(&page_id)
            .map(|open| {
                open.show_window(show);
                "{}".to_owned()
            })
            .ok_or_else(|| no_page(&page_id)),
        ToHelper::Person {
            page: page_id,
            input: person,
        } => {
            let Some(open) = page::get(&page_id) else {
                rt::reply(id, Err(no_page(&page_id)));
                return;
            };
            rt::reply(id, input::person(&open, &person));
            if let PersonInput::Mouse {
                event: MouseEvent::Moved,
                x,
                y,
                ..
            } = person
            {
                follow_cursor(&open, x, y).await;
            }
            return;
        }
        ToHelper::Stats => serde_json::to_string(&stats()).map_err(|error| error.to_string()),
        ToHelper::Shutdown => {
            rt::reply(id, Ok("{}".to_owned()));
            rt::quit();
            return;
        }
    };
    rt::reply(id, result);
}

/// The cursor the page shows at a person's pointer, as CSS names it, with `auto` worked out the way a browser does.
const CURSOR_JS: &str = "const e=document.elementFromPoint(Number(x),Number(y));if(!e)return 'default';\
let c=getComputedStyle(e).cursor;if(c&&c!=='auto')return c.split(',').pop().trim();\
if(e.closest('a[href],button,[role=button],select,summary,label'))return 'pointer';\
if(e.isContentEditable||/^(INPUT|TEXTAREA)$/.test(e.tagName))return 'text';return 'default';";

/// Tells the desktop when the cursor under a person's pointer changes; one question at a time per page.
async fn follow_cursor(open: &page::Page, x: f64, y: f64) {
    if open.cursor_asking.replace(true) {
        return;
    }
    let (x, y) = (x.to_string(), y.to_string());
    let asked = open.call_js(CURSOR_JS, &[("x", &x), ("y", &y)]).await;
    open.cursor_asking.set(false);
    let Ok(Some(cursor)) = asked else {
        return;
    };
    if *open.cursor.borrow() != cursor {
        open.cursor.replace(cursor.clone());
        rt::emit(&FromHelper::Cursor {
            page: open.id.clone(),
            cursor,
        });
    }
}

async fn hello(mtm: MainThreadMarker, wire_version: u32, live_stores: &[String]) {
    if wire_version != WIRE_VERSION {
        eprintln!("the desktop speaks wire version {wire_version}, the helper {WIRE_VERSION}");
        rt::quit();
        return;
    }
    let spi = spi::report();
    if spi.stores {
        remove_stray_stores(mtm, live_stores).await;
    }
    rt::emit(&FromHelper::HelloReply {
        wire_version: WIRE_VERSION,
        helper_version: env!("CARGO_PKG_VERSION").to_owned(),
        macos: NSProcessInfo::processInfo()
            .operatingSystemVersionString()
            .to_string(),
        spi,
    });
}

async fn open_page(
    mtm: MainThreadMarker,
    page_id: &str,
    store: &str,
    viewport: wire::Viewport,
    url: String,
) -> Result<String, String> {
    if page::get(page_id).is_some() {
        return Err(format!("page {page_id} is already open"));
    }
    let open = page::Page::open(mtm, page_id, store, viewport)?;
    let loaded = open.navigate(&Nav::Navigate { url }).await.unwrap_or(false);
    Ok(serde_json::json!({ "pid": open.pid(), "loaded": loaded }).to_string())
}

fn uuid(store: &str) -> Result<objc2::rc::Retained<NSUUID>, String> {
    NSUUID::from_string(&NSString::from_str(store))
        .ok_or_else(|| format!("{store} is not a data store id"))
}

/// Removes every data store on disk the desktop no longer knows (a bot deleted while the helper was not running).
async fn remove_stray_stores(mtm: MainThreadMarker, live: &[String]) {
    let (done, found) = rt::completion::<Vec<String>>();
    let block = RcBlock::new(move |ids: NonNull<NSArray<NSUUID>>| {
        // SAFETY: WebKit passes a valid array that lives for the call.
        let ids = unsafe { ids.as_ref() };
        done(
            (0..ids.count())
                .map(|index| ids.objectAtIndex(index).UUIDString().to_string())
                .collect(),
        );
    });
    // `fetchAllDataStoreIdentifiers:` does not start WebKit itself: as the process's first WebKit call its answer is
    // sent to a main run loop WebKit has not set up yet, and the helper crashes. `defaultDataStore` starts WebKit.
    // SAFETY: main-thread WebKit call.
    let _ = unsafe { WKWebsiteDataStore::defaultDataStore(mtm) };
    // SAFETY: main-thread WebKit call; the block is retained by WebKit until it runs.
    unsafe { WKWebsiteDataStore::fetchAllDataStoreIdentifiers(&block, mtm) };
    let Some(Ok(on_disk)) = rt::within(STORE_WAIT, found).await else {
        eprintln!("WebKit did not list its data stores");
        return;
    };
    for store in on_disk
        .iter()
        .filter(|store| !live.iter().any(|kept| kept.eq_ignore_ascii_case(store)))
    {
        if let Err(error) = remove_store(mtm, store).await {
            eprintln!("could not remove data store {store}: {error}");
        }
    }
}

async fn remove_store(mtm: MainThreadMarker, store: &str) -> Result<(), String> {
    let id = uuid(store)?;
    let (done, removed) = rt::completion::<Option<String>>();
    let block = RcBlock::new(move |error: *mut NSError| {
        // SAFETY: WebKit passes null or a valid error that lives for the call.
        done(unsafe { error.as_ref() }.map(|error| error.localizedDescription().to_string()));
    });
    // SAFETY: main-thread WebKit call; the block is retained by WebKit until it runs.
    unsafe { WKWebsiteDataStore::removeDataStoreForIdentifier_completionHandler(&id, &block, mtm) };
    match rt::within(STORE_WAIT, removed).await {
        Some(Ok(None)) => Ok(()),
        Some(Ok(Some(error))) => Err(error),
        _ => Err("WebKit did not answer".to_owned()),
    }
}

/// Wipes a deleted bot's store: every kind of website data, then the store itself (which WebKit refuses while the
/// process still holds it; the next start-up's stray sweep then removes it).
async fn clear_store(mtm: MainThreadMarker, store: &str) -> Result<String, String> {
    let id = uuid(store)?;
    let (done, cleared) = rt::completion::<()>();
    let block = RcBlock::new(move || done(()));
    // SAFETY: main-thread WebKit calls on a store made from a valid id; the block is retained until it runs.
    unsafe {
        let data = WKWebsiteDataStore::dataStoreForIdentifier(&id, mtm);
        data.removeDataOfTypes_modifiedSince_completionHandler(
            &WKWebsiteDataStore::allWebsiteDataTypes(mtm),
            &NSDate::distantPast(),
            &block,
        );
    }
    if rt::within(STORE_WAIT, cleared).await.is_none() {
        return Err("WebKit did not clear the store".to_owned());
    }
    if let Err(error) = remove_store(mtm, store).await {
        eprintln!("data store {store} stays until the next start: {error}");
    }
    Ok("{}".to_owned())
}

fn stats() -> HelperStats {
    HelperStats {
        pids: page::all()
            .iter()
            .filter_map(|open| {
                open.pid().map(|pid| PagePid {
                    page: open.id.clone(),
                    pid,
                })
            })
            .collect(),
        strays: page::strays(),
        footprint: footprint(),
    }
}

/// Peak resident memory in bytes (`ru_maxrss` is in bytes on macOS).
fn footprint() -> u64 {
    let mut usage = std::mem::MaybeUninit::<libc::rusage>::zeroed();
    // SAFETY: getrusage fills the struct it is given; it is read only when the call succeeds.
    if unsafe { libc::getrusage(libc::RUSAGE_SELF, usage.as_mut_ptr()) } != 0 {
        return 0;
    }
    // SAFETY: initialised by the successful call above.
    let usage = unsafe { usage.assume_init() };
    u64::try_from(usage.ru_maxrss).unwrap_or(0)
}
