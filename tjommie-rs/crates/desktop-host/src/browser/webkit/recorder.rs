//! The phone page mirror's recorder (plan B5a). rrweb's record build (`scripts/recorder.js`, built from
//! `tools/webkit-scripts/recorder`) runs at document start in every frame of an agent page, in the page world. The top
//! frame batches events and posts them to the `tjMirror` handler; a cross-origin child frame's rrweb hands its events
//! to its parent, and only says hello itself, so the helper can start it and ask it for snapshots (SP8 bug 3).
//!
//! Everything a page posts is untrusted: the page can call the handler and the recorder's hook itself. The helper
//! takes a batch only from the main frame and only while the mirror is on, checks its size and shape, and lets the
//! desktop fetch (`/res`) only addresses the checked events named.

use std::cell::RefCell;
use std::collections::{HashMap, HashSet, VecDeque};
use std::ptr::NonNull;
use std::rc::Rc;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use block2::RcBlock;
use futures::future::{Either, select};
use objc2::rc::Retained;
use objc2::runtime::{NSObject, ProtocolObject};
use objc2::{DefinedClass as _, MainThreadMarker, MainThreadOnly, define_class, msg_send};
use objc2_foundation::{
    NSArray, NSData, NSError, NSHTTPCookie, NSHTTPURLResponse, NSMutableURLRequest,
    NSObjectProtocol, NSOperationQueue, NSString, NSURL, NSURLResponse, NSURLSession,
    NSURLSessionConfiguration,
};
use objc2_web_kit::{
    WKContentWorld, WKFrameInfo, WKScriptMessage, WKScriptMessageHandler, WKUserContentController,
    WKUserScript, WKUserScriptInjectionTime, WKWebView,
};
use serde::Deserialize;
use serde_json::{Map, Value};

use super::page::Page;
use super::rt;
use super::wire::{FromHelper, MirrorOp};

/// The built recorder; `__HOOK__` is replaced by a name made fresh for each helper run.
const SOURCE: &str = include_str!("scripts/recorder.js");
/// The script message handler the recorder posts to.
const HANDLER: &str = "tjMirror";
/// The most one message may hold (the script splits a bigger batch into parts of at most this).
const MESSAGE_BYTES: usize = 1_000_000;
/// The most parts one batch may come in, and the most a batch may hold once joined.
const MAX_PARTS: usize = 32;
const BATCH_BYTES: usize = 8 * 1024 * 1024;
const MAX_EVENTS: usize = 10_000;
/// The child frames the helper remembers per page (oldest dropped first).
const MAX_FRAMES: usize = 64;
/// The addresses a page's events named that `/res` may fetch (oldest dropped first), and the longest address.
const MAX_URLS: usize = 20_000;
const MAX_URL_BYTES: usize = 8192;
/// The largest resource `/res` passes on (the daemon's post limit is 8 MB of base64 and JSON).
const RESOURCE_BYTES: usize = 6_000_000;
/// The resource cache: by store and address, at most this many entries and bytes of reply.
const CACHE_ENTRIES: usize = 32;
const CACHE_BYTES: usize = 24 * 1024 * 1024;
/// How long one fetch may take, how often its size is checked, and how long the cookie store may take.
const FETCH_WAIT: Duration = Duration::from_secs(30);
const FETCH_POLL: Duration = Duration::from_millis(50);
const COOKIE_WAIT: Duration = Duration::from_secs(5);
/// rrweb's event types this code reads.
const FULL_SNAPSHOT: u64 = 2;
const CUSTOM: u64 = 5;
const META: u64 = 4;
const LAST_TYPE: u64 = 6;

thread_local! {
    static HOOK: String = format!("__tj{}", uuid::Uuid::new_v4().simple());
    static SCRIPT: String = HOOK.with(|hook| SOURCE.replace("__HOOK__", hook));
    static STATES: RefCell<HashMap<String, State>> = RefCell::new(HashMap::new());
    static CACHE: RefCell<Cache> = RefCell::new(Cache::default());
}

/// One page's recorder, as the helper sees it.
#[derive(Default)]
struct State {
    store: String,
    /// The desktop asked for the mirror.
    on: bool,
    /// The main frame's recorder has sent a batch in this document: child frames may start.
    started: bool,
    frames: VecDeque<Retained<WKFrameInfo>>,
    parts: Option<Parts>,
    urls: Urls,
    agent: Option<String>,
}

/// A batch arriving in parts.
struct Parts {
    id: String,
    got: Vec<Option<String>>,
    bytes: usize,
}

#[derive(Default)]
struct Urls {
    set: HashSet<String>,
    order: VecDeque<String>,
}

impl Urls {
    fn add(&mut self, url: String) {
        if self.set.insert(url.clone()) {
            self.order.push_back(url);
        }
        while self.order.len() > MAX_URLS {
            if let Some(old) = self.order.pop_front() {
                self.set.remove(&old);
            }
        }
    }

    fn clear(&mut self) {
        self.set.clear();
        self.order.clear();
    }
}

fn with_state<T>(page: &str, action: impl FnOnce(&mut State) -> T) -> Option<T> {
    STATES.with_borrow_mut(|states| states.get_mut(page).map(action))
}

/// Adds the recorder to a new page: its message handler and its user script. Keep the handler as long as the page.
pub(super) fn attach(
    mtm: MainThreadMarker,
    controller: &WKUserContentController,
    page: &str,
    store: &str,
) -> Retained<MirrorHandler> {
    let handler = MirrorHandler::new(mtm, page);
    // SAFETY: main-thread WebKit set-up; the handler is retained by the page.
    unsafe {
        controller.addScriptMessageHandler_contentWorld_name(
            ProtocolObject::from_ref(&*handler),
            &WKContentWorld::pageWorld(mtm),
            &NSString::from_str(HANDLER),
        );
    }
    install(mtm, controller);
    STATES.with_borrow_mut(|states| {
        states.insert(
            page.to_owned(),
            State {
                store: store.to_owned(),
                ..State::default()
            },
        )
    });
    handler
}

/// Adds the recorder's user script (again, after `removeAllUserScripts`).
pub(super) fn install(mtm: MainThreadMarker, controller: &WKUserContentController) {
    SCRIPT.with(|source| {
        // SAFETY: main-thread WebKit set-up.
        unsafe {
            let script = WKUserScript::initWithSource_injectionTime_forMainFrameOnly(
                WKUserScript::alloc(mtm),
                &NSString::from_str(source),
                WKUserScriptInjectionTime::AtDocumentStart,
                false,
            );
            controller.addUserScript(&script);
        }
    });
}

pub(super) fn forget(page: &str) {
    STATES.with_borrow_mut(|states| states.remove(page));
}

/// Drops cached resources of a store whose data is cleared.
pub(super) fn forget_store(store: &str) {
    CACHE.with_borrow_mut(|cache| cache.drop_store(store));
}

/// A new main-frame document: its frames, parts and addresses are gone.
pub(super) fn committed(page: &str) {
    with_state(page, |state| {
        state.started = false;
        state.frames.clear();
        state.parts = None;
        state.urls.clear();
    });
}

/// Starts, stops or re-snapshots the recorder in the main frame, then in each child frame it knows.
pub(super) fn mirror(page: &Page, op: MirrorOp) -> Result<String, String> {
    let (on, started, children) = with_state(&page.id, |state| {
        match op {
            MirrorOp::Start => state.on = true,
            MirrorOp::Stop => {
                state.on = false;
                state.started = false;
            }
            MirrorOp::Snapshot => {}
        }
        let children: Vec<Retained<WKFrameInfo>> = state.frames.iter().cloned().collect();
        (state.on, state.started, children)
    })
    .ok_or_else(|| "the page has no recorder".to_owned())?;
    let call = match op {
        MirrorOp::Start => "start",
        MirrorOp::Stop => "stop",
        MirrorOp::Snapshot if on => "snap",
        MirrorOp::Snapshot => return Err("the page mirror is off".to_owned()),
    };
    run(&page.view, None, call);
    // Before the main frame's first batch, child frames start when it arrives (their events go through it).
    if op != MirrorOp::Start || started {
        for frame in &children {
            run(&page.view, Some(&**frame), call);
        }
    }
    Ok("true".to_owned())
}

/// Calls the recorder's hook in one frame (the main frame for `None`), in the page world.
fn run(view: &WKWebView, frame: Option<&WKFrameInfo>, call: &str) {
    let mtm = MainThreadMarker::from(view);
    let script = HOOK.with(|hook| {
        format!(
            "(() => {{ const hook = window[{hook:?}]; if (hook) hook.{call}(); return true; }})()"
        )
    });
    // SAFETY: main-thread WebKit call with no completion handler.
    unsafe {
        view.evaluateJavaScript_inFrame_inContentWorld_completionHandler(
            &NSString::from_str(&script),
            frame,
            &WKContentWorld::pageWorld(mtm),
            None,
        );
    }
}

/// What the recorder posts (or a joined set of parts).
#[derive(Deserialize)]
#[serde(tag = "t", rename_all = "lowercase")]
enum Message {
    Hello,
    Batch { events: Vec<Value> },
    Fallback { reason: String },
}

fn heard(page: &str, text: String, frame: Retained<WKFrameInfo>, main: bool) {
    if text.len() > MESSAGE_BYTES {
        return;
    }
    let body = match text.strip_prefix("part:") {
        Some(rest) if main => match with_state(page, |state| join_part(&mut state.parts, rest)) {
            Some(Some(body)) => body,
            _ => return,
        },
        Some(_) => return,
        None => text,
    };
    let Ok(message) = serde_json::from_str::<Message>(&body) else {
        return;
    };
    match message {
        Message::Hello => hello(page, frame, main),
        Message::Batch { events } if main => batch(page, events),
        Message::Fallback { reason }
            if main && with_state(page, |state| state.on) == Some(true) =>
        {
            rt::emit(&FromHelper::Recorder {
                page: page.to_owned(),
                snapshot: false,
                events: vec![fallback_event(&reason, now_ms())],
            });
        }
        _ => {}
    }
}

fn hello(page: &str, frame: Retained<WKFrameInfo>, main: bool) {
    let start = with_state(page, |state| {
        if main {
            return state.on;
        }
        state.frames.push_back(frame.clone());
        while state.frames.len() > MAX_FRAMES {
            state.frames.pop_front();
        }
        state.on && state.started
    });
    if start == Some(true)
        && let Some(open) = super::page::get(page)
    {
        run(&open.view, (!main).then_some(&*frame), "start");
    }
}

fn batch(page: &str, events: Vec<Value>) {
    let Ok((snapshot, events)) = validate_batch(events) else {
        return;
    };
    let children = with_state(page, |state| {
        if !state.on {
            return None;
        }
        for event in &events {
            for value in event.values() {
                collect(value, &mut state.urls);
            }
        }
        let first = !state.started;
        state.started = true;
        let children: Vec<Retained<WKFrameInfo>> = if first {
            state.frames.iter().cloned().collect()
        } else {
            Vec::new()
        };
        Some(children)
    });
    let Some(Some(children)) = children else {
        return;
    };
    rt::emit(&FromHelper::Recorder {
        page: page.to_owned(),
        snapshot,
        events,
    });
    if let Some(open) = super::page::get(page) {
        for frame in &children {
            run(&open.view, Some(&**frame), "start");
        }
    }
}

/// Adds one part (`<id>:<index>:<count>:<slice>`); answers the joined batch once every part is in. A bad part drops
/// the batch.
fn join_part(parts: &mut Option<Parts>, rest: &str) -> Option<String> {
    let mut fields = rest.splitn(4, ':');
    let id = fields.next()?;
    let index: Option<usize> = fields.next().and_then(|index| index.parse().ok());
    let count: Option<usize> = fields.next().and_then(|count| count.parse().ok());
    let (Some(index), Some(count), Some(slice)) = (index, count, fields.next()) else {
        *parts = None;
        return None;
    };
    if id.is_empty() || id.len() > 32 || count == 0 || count > MAX_PARTS || index >= count {
        *parts = None;
        return None;
    }
    let fresh = index == 0
        || parts
            .as_ref()
            .is_none_or(|current| current.id != id || current.got.len() != count);
    if fresh {
        *parts = Some(Parts {
            id: id.to_owned(),
            got: vec![None; count],
            bytes: 0,
        });
    }
    let current = parts.as_mut()?;
    let bytes = current.bytes + slice.len();
    let fits = bytes <= BATCH_BYTES;
    match current.got.get_mut(index) {
        Some(slot) if fits && slot.is_none() => *slot = Some(slice.to_owned()),
        _ => {
            *parts = None;
            return None;
        }
    }
    current.bytes = bytes;
    if !current.got.iter().all(Option::is_some) {
        return None;
    }
    parts
        .take()
        .map(|done| done.got.into_iter().flatten().collect())
}

/// A checked batch: whether it starts with a snapshot, and its events.
type CheckedBatch = (bool, Vec<Map<String, Value>>);

/// Checks a batch: 1 to 10 000 objects, each with a known rrweb `type` and a numeric `timestamp`. Answers whether it
/// starts with a snapshot (a Meta or full snapshot event) and the events.
fn validate_batch(events: Vec<Value>) -> Result<CheckedBatch, &'static str> {
    if events.is_empty() || events.len() > MAX_EVENTS {
        return Err("a batch holds 1 to 10 000 events");
    }
    let mut checked = Vec::with_capacity(events.len());
    for event in events {
        let Value::Object(event) = event else {
            return Err("an event is not an object");
        };
        if !event
            .get("type")
            .and_then(Value::as_u64)
            .is_some_and(|kind| kind <= LAST_TYPE)
        {
            return Err("an event has no known type");
        }
        if !event.get("timestamp").is_some_and(Value::is_number) {
            return Err("an event has no timestamp");
        }
        checked.push(event);
    }
    let snapshot = checked
        .first()
        .and_then(|event| event.get("type"))
        .and_then(Value::as_u64)
        .is_some_and(|kind| kind == META || kind == FULL_SNAPSHOT);
    Ok((snapshot, checked))
}

/// The custom event that tells the phone to show pictures instead (`tj-fallback`). The page chose the reason, so only
/// a short lowercase word passes; anything else becomes `recorder`.
fn fallback_event(reason: &str, timestamp: u64) -> Map<String, Value> {
    let fine = !reason.is_empty()
        && reason.len() <= 64
        && reason
            .bytes()
            .all(|byte| byte.is_ascii_lowercase() || byte == b'-');
    let reason = if fine { reason } else { "recorder" };
    match serde_json::json!({
        "type": CUSTOM,
        "timestamp": timestamp,
        "data": { "tag": "tj-fallback", "payload": { "reason": reason } },
    }) {
        Value::Object(event) => event,
        _ => Map::new(),
    }
}

fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|since| u64::try_from(since.as_millis()).unwrap_or(u64::MAX))
        .unwrap_or(0)
}

fn collect(value: &Value, urls: &mut Urls) {
    match value {
        Value::String(text) => {
            for url in urls_in(text) {
                urls.add(url);
            }
        }
        Value::Array(items) => items.iter().for_each(|item| collect(item, urls)),
        Value::Object(map) => map.values().for_each(|item| collect(item, urls)),
        _ => {}
    }
}

/// The web addresses a string of an event names: a whole address, each entry of a `srcset` list, and each CSS
/// `url(...)`. rrweb makes them absolute when it records.
fn urls_in(text: &str) -> Vec<String> {
    let mut found = Vec::new();
    for entry in text.split(',') {
        if let Some(url) = entry.split_whitespace().next().and_then(normalize) {
            found.push(url);
        }
    }
    let mut rest = text;
    while let Some(at) = rest.find("url(") {
        let after = rest.get(at + 4..).unwrap_or_default();
        let end = after.find(')').unwrap_or(after.len());
        let inner = after
            .get(..end)
            .unwrap_or_default()
            .trim()
            .trim_matches(|c| c == '"' || c == '\'');
        if let Some(url) = normalize(inner) {
            found.push(url);
        }
        rest = after.get(end..).unwrap_or_default();
    }
    found
}

/// An address the mirror may fetch: http or https (a protocol-relative `//host/...` becomes https, SP8 bug 7), with
/// no fragment, at most 8 KB.
fn normalize(text: &str) -> Option<String> {
    let text = text.trim();
    if text.len() > MAX_URL_BYTES {
        return None;
    }
    let full = if text.starts_with("//") {
        format!("https:{text}")
    } else {
        let lower = text.get(..8).unwrap_or(text).to_ascii_lowercase();
        if !(lower.starts_with("http://") || lower.starts_with("https://")) {
            return None;
        }
        text.to_owned()
    };
    let mut url = url::Url::parse(&full).ok()?;
    if !matches!(url.scheme(), "http" | "https") || url.host_str().is_none() {
        return None;
    }
    url.set_fragment(None);
    let url = String::from(url);
    (url.len() <= MAX_URL_BYTES).then_some(url)
}

/// The Referer a browser sends for `target` from `page` (strict-origin-when-cross-origin): the page's address on the
/// same origin, its origin across origins, nothing from https to http.
fn referer(page: &str, target: &str) -> Option<String> {
    let mut page = url::Url::parse(page).ok()?;
    let target = url::Url::parse(target).ok()?;
    if !matches!(page.scheme(), "http" | "https")
        || (page.scheme() == "https" && target.scheme() == "http")
    {
        return None;
    }
    if page.origin() == target.origin() {
        page.set_fragment(None);
        let _ = page.set_username("");
        let _ = page.set_password(None);
        Some(page.into())
    } else {
        Some(format!("{}/", page.origin().ascii_serialization()))
    }
}

/// Recent `/res` replies, by store and address.
#[derive(Default)]
struct Cache {
    entries: VecDeque<(String, String, String)>,
    bytes: usize,
}

impl Cache {
    fn get(&mut self, store: &str, url: &str) -> Option<String> {
        let at = self
            .entries
            .iter()
            .position(|(at_store, at_url, _)| at_store == store && at_url == url)?;
        let entry = self.entries.remove(at)?;
        let reply = entry.2.clone();
        self.entries.push_back(entry);
        Some(reply)
    }

    fn put(&mut self, store: &str, url: &str, reply: &str) {
        if reply.len() > CACHE_BYTES || self.get(store, url).is_some() {
            return;
        }
        self.bytes += reply.len();
        self.entries
            .push_back((store.to_owned(), url.to_owned(), reply.to_owned()));
        while self.entries.len() > CACHE_ENTRIES || self.bytes > CACHE_BYTES {
            let Some((_, _, old)) = self.entries.pop_front() else {
                break;
            };
            self.bytes = self.bytes.saturating_sub(old.len());
        }
    }

    fn drop_store(&mut self, store: &str) {
        self.entries.retain(|(at_store, _, _)| at_store != store);
        self.bytes = self.entries.iter().map(|(_, _, reply)| reply.len()).sum();
    }
}

/// `/res` (SP8 bug 8): fetches an address the page's events named, with the store's cookies, the page's User-Agent and
/// Referer; answers the JSON of `{contentType, data}` with the server's content type and the bytes in base64.
pub(super) async fn resource(page: &Rc<Page>, url: &str) -> Result<String, String> {
    let url = normalize(url).ok_or("that is not a web address")?;
    let (store, allowed, agent) = with_state(&page.id, |state| {
        (
            state.store.clone(),
            state.urls.set.contains(&url),
            state.agent.clone(),
        )
    })
    .ok_or("the page has no recorder")?;
    if !allowed {
        return Err("the page mirror does not use that address".to_owned());
    }
    if let Some(reply) = CACHE.with_borrow_mut(|cache| cache.get(&store, &url)) {
        return Ok(reply);
    }
    let agent = match agent {
        Some(agent) => agent,
        None => {
            let agent = page
                .call_js("return navigator.userAgent", &[])
                .await
                .ok()
                .flatten()
                .unwrap_or_default();
            with_state(&page.id, |state| state.agent = Some(agent.clone()));
            agent
        }
    };
    let referer = referer(&page.url(), &url);
    let cookies = cookies(&page.view).await;
    let (content_type, data) = fetch(&url, &agent, referer.as_deref(), &cookies).await?;
    let reply = serde_json::json!({ "contentType": content_type, "data": STANDARD.encode(data) })
        .to_string();
    CACHE.with_borrow_mut(|cache| cache.put(&store, &url, &reply));
    Ok(reply)
}

/// Every cookie of the page's data store.
async fn cookies(view: &WKWebView) -> Vec<Retained<NSHTTPCookie>> {
    let (done, receiver) = rt::completion::<Vec<Retained<NSHTTPCookie>>>();
    let block = RcBlock::new(move |cookies: NonNull<NSArray<NSHTTPCookie>>| {
        // SAFETY: WebKit passes a valid array that lives for the call.
        done(unsafe { cookies.as_ref() }.to_vec());
    });
    // SAFETY: main-thread WebKit calls; the block lives until WebKit drops it.
    unsafe {
        view.configuration()
            .websiteDataStore()
            .httpCookieStore()
            .getAllCookies(&block);
    }
    rt::within(COOKIE_WAIT, receiver)
        .await
        .and_then(Result::ok)
        .unwrap_or_default()
}

async fn fetch(
    url: &str,
    agent: &str,
    referer: Option<&str>,
    cookies: &[Retained<NSHTTPCookie>],
) -> Result<(String, Vec<u8>), String> {
    let target =
        NSURL::URLWithString(&NSString::from_str(url)).ok_or("that is not a web address")?;
    let config = NSURLSessionConfiguration::ephemeralSessionConfiguration();
    config.setTimeoutIntervalForRequest(20.0);
    config.setTimeoutIntervalForResource(FETCH_WAIT.as_secs_f64());
    let request = NSMutableURLRequest::requestWithURL(&target);
    // The Cookie header is set here from the store's cookies that match, as WebKit would send them.
    request.setHTTPShouldHandleCookies(false);
    let header = |name: &str, value: &str| {
        request.setValue_forHTTPHeaderField(
            Some(&NSString::from_str(value)),
            &NSString::from_str(name),
        );
    };
    if let Some(storage) = config.HTTPCookieStorage() {
        for cookie in cookies {
            storage.setCookie(cookie);
        }
        if let Some(matching) = storage.cookiesForURL(&target)
            && matching.count() > 0
        {
            let fields = NSHTTPCookie::requestHeaderFieldsWithCookies(&matching);
            if let Some(value) = fields.objectForKey(&NSString::from_str("Cookie")) {
                header("Cookie", &value.to_string());
            }
        }
    }
    if !agent.is_empty() {
        header("User-Agent", agent);
    }
    header("Accept", "*/*");
    if let Some(referer) = referer {
        header("Referer", referer);
    }
    // SAFETY: the main queue runs the completion handler on the main thread, where the helper's tasks run.
    let session = unsafe {
        NSURLSession::sessionWithConfiguration_delegate_delegateQueue(
            &config,
            None,
            Some(&NSOperationQueue::mainQueue()),
        )
    };
    let (done, mut receiver) = rt::completion::<Result<(String, Vec<u8>), String>>();
    let block = RcBlock::new(
        move |data: *mut NSData, response: *mut NSURLResponse, error: *mut NSError| {
            done(answer(data, response, error));
        },
    );
    // SAFETY: the block only runs on the main queue (above).
    let task = unsafe { session.dataTaskWithRequest_completionHandler(&request, &block) };
    task.resume();
    session.finishTasksAndInvalidate();
    let deadline = Instant::now() + FETCH_WAIT + Duration::from_secs(5);
    let limit = i64::try_from(RESOURCE_BYTES).unwrap_or(i64::MAX);
    loop {
        match select(&mut receiver, rt::sleep(FETCH_POLL)).await {
            Either::Left((answer, _)) => {
                return answer.unwrap_or_else(|_| Err("the fetch went away".to_owned()));
            }
            Either::Right(_) if task.countOfBytesReceived() > limit => {
                task.cancel();
                return Err("the resource is too large for the page mirror".to_owned());
            }
            Either::Right(_) if Instant::now() > deadline => {
                task.cancel();
                return Err("the resource took too long".to_owned());
            }
            Either::Right(_) => {}
        }
    }
}

fn answer(
    data: *mut NSData,
    response: *mut NSURLResponse,
    error: *mut NSError,
) -> Result<(String, Vec<u8>), String> {
    // SAFETY: Foundation passes valid objects or nil.
    let (data, response, error) = unsafe { (data.as_ref(), response.as_ref(), error.as_ref()) };
    if let Some(error) = error {
        return Err(error.localizedDescription().to_string());
    }
    let response = response.ok_or("the server gave no answer")?;
    let http = response.downcast_ref::<NSHTTPURLResponse>();
    if let Some(http) = http {
        let status = http.statusCode();
        if !(200..300).contains(&status) {
            return Err(format!("the server answered {status}"));
        }
    }
    let content_type = http
        .and_then(|http| http.valueForHTTPHeaderField(&NSString::from_str("Content-Type")))
        .or_else(|| response.MIMEType())
        .map(|kind| kind.to_string())
        .filter(|kind| !kind.trim().is_empty() && kind.len() <= 256)
        .unwrap_or_else(|| "application/octet-stream".to_owned());
    let data = data.map(NSData::to_vec).unwrap_or_default();
    if data.len() > RESOURCE_BYTES {
        return Err("the resource is too large for the page mirror".to_owned());
    }
    Ok((content_type, data))
}

define_class!(
    #[unsafe(super(NSObject))]
    #[thread_kind = MainThreadOnly]
    #[name = "TjommieMirrorHandler"]
    #[ivars = String]
    pub(super) struct MirrorHandler;

    unsafe impl NSObjectProtocol for MirrorHandler {}

    unsafe impl WKScriptMessageHandler for MirrorHandler {
        #[unsafe(method(userContentController:didReceiveScriptMessage:))]
        fn did_receive(&self, _controller: &WKUserContentController, message: &WKScriptMessage) {
            // SAFETY: main-thread getters.
            let (body, frame) = unsafe { (message.body(), message.frameInfo()) };
            let Some(text) = body.downcast_ref::<NSString>() else {
                return;
            };
            // A UTF-16 unit is at least one UTF-8 byte: a longer string is over the limit before it is copied.
            if text.length() > MESSAGE_BYTES {
                return;
            }
            // SAFETY: main-thread getter.
            let main = unsafe { frame.isMainFrame() };
            heard(self.ivars(), text.to_string(), frame, main);
        }
    }
);

impl MirrorHandler {
    fn new(mtm: MainThreadMarker, page: &str) -> Retained<Self> {
        let this = Self::alloc(mtm).set_ivars(page.to_owned());
        // SAFETY: NSObject's `init`.
        unsafe { msg_send![super(this), init] }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn events(value: Value) -> Vec<Value> {
        match value {
            Value::Array(items) => items,
            _ => Vec::new(),
        }
    }

    #[test]
    fn a_good_batch_passes_and_says_if_it_is_a_snapshot() {
        let (snapshot, checked) = validate_batch(events(json!([
            {"type": 4, "timestamp": 1, "data": {"href": "https://a.example/"}},
            {"type": 2, "timestamp": 2.5, "data": {}},
        ])))
        .unwrap();
        assert!(snapshot);
        assert_eq!(checked.len(), 2);
        let (snapshot, _) =
            validate_batch(events(json!([{"type": 3, "timestamp": 1, "data": {}}]))).unwrap();
        assert!(!snapshot);
    }

    #[test]
    fn a_bad_batch_is_refused() {
        for bad in [
            json!([]),
            json!([1]),
            json!([{"timestamp": 1}]),
            json!([{"type": 7, "timestamp": 1}]),
            json!([{"type": -1, "timestamp": 1}]),
            json!([{"type": "3", "timestamp": 1}]),
            json!([{"type": 3}]),
            json!([{"type": 3, "timestamp": "now"}]),
        ] {
            assert!(validate_batch(events(bad.clone())).is_err(), "{bad}");
        }
        let many = vec![json!({"type": 3, "timestamp": 1}); MAX_EVENTS + 1];
        assert!(validate_batch(many).is_err());
    }

    #[test]
    fn only_a_known_message_shape_parses() {
        assert!(matches!(
            serde_json::from_str::<Message>(r#"{"t":"hello"}"#),
            Ok(Message::Hello)
        ));
        assert!(matches!(
            serde_json::from_str::<Message>(r#"{"t":"batch","events":[]}"#),
            Ok(Message::Batch { .. })
        ));
        assert!(serde_json::from_str::<Message>(r#"{"t":"run","code":"x"}"#).is_err());
        assert!(serde_json::from_str::<Message>(r#"{"t":"batch","events":{}}"#).is_err());
    }

    #[test]
    fn parts_join_in_order_and_a_bad_part_drops_the_batch() {
        let mut parts = None;
        assert_eq!(join_part(&mut parts, "1:0:3:ab"), None);
        assert_eq!(join_part(&mut parts, "1:2:3:e:f"), None);
        assert_eq!(
            join_part(&mut parts, "1:1:3:cd").as_deref(),
            Some("abcde:f")
        );
        assert!(parts.is_none());
        // A repeated part, a part of another batch, or a count over the limit drops what came so far.
        assert_eq!(join_part(&mut parts, "2:0:3:x"), None);
        assert_eq!(join_part(&mut parts, "2:1:3:y"), None);
        assert_eq!(join_part(&mut parts, "2:1:3:y"), None);
        assert!(parts.is_none());
        assert_eq!(join_part(&mut parts, "2:2:3:z"), None);
        assert_eq!(join_part(&mut parts, "3:0:2:x"), None);
        assert_eq!(join_part(&mut parts, "4:1:2:y"), None);
        assert!(parts.as_ref().is_some_and(|current| current.id == "4"));
        assert_eq!(join_part(&mut parts, "5:0:99:x"), None);
        assert!(parts.is_none());
        assert_eq!(join_part(&mut parts, "6:x:2:x"), None);
        assert_eq!(join_part(&mut parts, "6:2:2:x"), None);
    }

    #[test]
    fn joined_parts_may_not_pass_the_batch_limit() {
        let mut parts = None;
        let big = "x".repeat(MESSAGE_BYTES);
        let count = MAX_PARTS;
        let mut joined = None;
        for index in 0..count {
            joined = join_part(&mut parts, &format!("7:{index}:{count}:{big}"));
        }
        assert!(joined.is_none());
    }

    #[test]
    fn addresses_are_found_in_attributes_srcset_and_css() {
        let mut urls = Urls::default();
        let event = json!({
            "type": 2,
            "timestamp": 1,
            "data": {"node": {"attributes": {
                "src": "https://a.example/x.png#top",
                "srcset": "https://a.example/1.png 1x, //cdn.example/2.png 2x",
                "style": "background: url(\"https://b.example/bg.jpg\") no-repeat; mask: url(data:image/png;base64,AA)",
                "alt": "not an address",
                "href": "javascript:alert(1)",
            }}}
        });
        collect(&event, &mut urls);
        let mut found: Vec<_> = urls.set.iter().cloned().collect();
        found.sort();
        assert_eq!(
            found,
            [
                "https://a.example/1.png",
                "https://a.example/x.png",
                "https://b.example/bg.jpg",
                "https://cdn.example/2.png",
            ]
        );
    }

    #[test]
    fn normalize_fixes_protocol_relative_and_refuses_other_schemes() {
        assert_eq!(
            normalize("//cdn.example/a.css").as_deref(),
            Some("https://cdn.example/a.css")
        );
        assert_eq!(
            normalize(" HTTP://A.example/b?c=1#d ").as_deref(),
            Some("http://a.example/b?c=1")
        );
        for bad in [
            "file:///etc/hosts",
            "data:text/plain,x",
            "/relative.png",
            "https://",
            "about:blank",
        ] {
            assert_eq!(normalize(bad), None, "{bad}");
        }
        let long = format!("https://a.example/{}", "x".repeat(MAX_URL_BYTES));
        assert_eq!(normalize(&long), None);
    }

    #[test]
    fn the_address_list_drops_its_oldest() {
        let mut urls = Urls::default();
        for index in 0..=MAX_URLS {
            urls.add(format!("https://a.example/{index}"));
        }
        assert_eq!(urls.set.len(), MAX_URLS);
        assert!(!urls.set.contains("https://a.example/0"));
        assert!(urls.set.contains(&format!("https://a.example/{MAX_URLS}")));
    }

    #[test]
    fn referer_follows_strict_origin_when_cross_origin() {
        let page = "https://user:pw@a.example/path/page?q=1#frag";
        assert_eq!(
            referer(page, "https://a.example/x.css").as_deref(),
            Some("https://a.example/path/page?q=1")
        );
        assert_eq!(
            referer(page, "https://cdn.example/x.css").as_deref(),
            Some("https://a.example/")
        );
        assert_eq!(referer(page, "http://a.example/x.css"), None);
        assert_eq!(referer("about:blank", "https://a.example/"), None);
    }

    #[test]
    fn a_fallback_reason_from_the_page_is_cleaned() {
        let event = fallback_event("too-large", 5);
        assert_eq!(event.get("type"), Some(&json!(5)));
        assert_eq!(
            event.get("data"),
            Some(&json!({"tag": "tj-fallback", "payload": {"reason": "too-large"}}))
        );
        let long = "a".repeat(65);
        for bad in ["", "<script>", "Too-Large", long.as_str()] {
            let event = fallback_event(bad, 5);
            assert_eq!(
                event
                    .get("data")
                    .and_then(|data| data.pointer("/payload/reason")),
                Some(&json!("recorder"))
            );
        }
    }

    #[test]
    fn the_cache_keeps_the_newest_by_store_and_address() {
        let mut cache = Cache::default();
        for index in 0..=CACHE_ENTRIES {
            cache.put("s", &format!("u{index}"), "r");
        }
        assert_eq!(cache.get("s", "u0"), None);
        assert_eq!(cache.get("s", "u1").as_deref(), Some("r"));
        assert_eq!(cache.get("other", "u1"), None);
        let big = "x".repeat(CACHE_BYTES / 2 + 1);
        cache.put("s", "big1", &big);
        cache.put("s", "big2", &big);
        assert!(cache.bytes <= CACHE_BYTES);
        assert_eq!(cache.get("s", "big1"), None);
        cache.drop_store("s");
        assert!(cache.entries.is_empty());
        assert_eq!(cache.bytes, 0);
    }

    #[test]
    fn the_built_script_has_the_hook_placeholder() {
        assert!(SOURCE.contains("__HOOK__"));
        SCRIPT.with(|script| assert!(!script.contains("__HOOK__")));
    }
}
