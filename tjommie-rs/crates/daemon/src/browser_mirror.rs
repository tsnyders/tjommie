//! The phone page mirror's DOM lane (a Mac daemon only). The desktop posts the page as batches of rrweb events; this
//! keeps, per bot, the last full snapshot (the base) and the deltas since (the tail), numbers each batch, and hands
//! them to the connections watching in order. A watcher that falls more than [`LAG_EVENTS`] events or [`LAG_BYTES`]
//! behind stops getting deltas; once it has acknowledged everything it was sent, it gets the base and tail again. A tail
//! past [`TAIL_EVENTS`] or [`TAIL_BYTES`] asks the desktop for a fresh snapshot, and past twice that is dropped until
//! one comes. Region pictures (what rrweb cannot copy) go like stream frames: at most [`MAX_UNACKED_REGION`] unacked per
//! region and watcher, the newest waiting one replacing older ones. Everything here is bounded and holds no I/O: the
//! caller sends what each call returns, in order.
//!
//! What the phone may do is fenced by what the page sent: [`Mirror::allows`] is the set of resource URLs the DOM
//! referenced, [`Mirror::knows`] the node ids it named (plus the regions' nodes).

use std::collections::{HashMap, HashSet, VecDeque};
use std::sync::Arc;

use protocol::Event;
use protocol::browser::mirror::{BrowserDomEvent, BrowserRegionFrame, DomEvent, RegionRect};
use serde_json::Value;

/// Unacknowledged events past which a watcher stops getting deltas.
pub const LAG_EVENTS: usize = 2_000;
/// Unacknowledged bytes past which a watcher stops getting deltas.
pub const LAG_BYTES: usize = 4 * 1024 * 1024;
/// A tail this long asks the desktop for a snapshot; twice this is dropped.
pub const TAIL_EVENTS: usize = 8_000;
pub const TAIL_BYTES: usize = 16 * 1024 * 1024;
/// Region pictures a watcher may hold unacknowledged, per region.
pub const MAX_UNACKED_REGION: usize = 2;
pub const MAX_REGIONS: usize = 64;
pub const MAX_URLS: usize = 20_000;
pub const MAX_URL_BYTES: usize = 8_192;
pub const MAX_NODES: usize = 500_000;
/// JSON nesting walked for URLs and node ids (serde_json parses at most 128).
const MAX_DEPTH: usize = 256;

/// Connection id, then the event to send it, in order.
pub type Out = Vec<(String, Arc<Event>)>;

struct Batch {
    seq: u64,
    event: Arc<Event>,
    bytes: usize,
    events: usize,
}

#[derive(Default)]
struct RegionWatch {
    unacked: Vec<u64>,
    waiting: Option<(u64, Arc<Event>)>,
}

#[derive(Default)]
struct Watcher {
    /// Sent and not acknowledged, oldest first: seq, bytes, events.
    sent: VecDeque<(u64, usize, usize)>,
    bytes: usize,
    events: usize,
    /// Behind: gets no deltas until it has acknowledged everything, then the base and tail again.
    lagging: bool,
    regions: HashMap<String, RegionWatch>,
}

impl Watcher {
    fn push(&mut self, connection: &str, batch: &Batch, out: &mut Out) {
        self.sent.push_back((batch.seq, batch.bytes, batch.events));
        self.bytes += batch.bytes;
        self.events += batch.events;
        out.push((connection.to_owned(), batch.event.clone()));
    }

    /// Room for `batch`; an empty watcher always has room, so one large batch cannot stall it.
    fn has_room(&self, batch: &Batch) -> bool {
        self.sent.is_empty()
            || (self.events + batch.events <= LAG_EVENTS && self.bytes + batch.bytes <= LAG_BYTES)
    }
}

struct Lane {
    stream_id: String,
    next_seq: u64,
    base: Option<Batch>,
    tail: VecDeque<Batch>,
    tail_bytes: usize,
    tail_events: usize,
    asked: bool,
    urls: HashSet<String>,
    nodes: HashSet<u32>,
    anchors: HashSet<u32>,
    /// Region id, then the replica node it covers.
    regions: HashMap<String, u32>,
    watchers: HashMap<String, Watcher>,
}

impl Lane {
    /// Sends the base and tail to a watcher that starts over.
    fn replay(&mut self, connection: &str, out: &mut Out) {
        let Some(watcher) = self.watchers.get_mut(connection) else {
            return;
        };
        let Some(base) = &self.base else {
            return;
        };
        watcher.lagging = false;
        watcher.push(connection, base, out);
        for batch in &self.tail {
            watcher.push(connection, batch, out);
        }
    }

    fn forget_page(&mut self) {
        self.base = None;
        self.tail.clear();
        self.tail_bytes = 0;
        self.tail_events = 0;
        self.urls.clear();
        self.nodes.clear();
        self.anchors.clear();
    }

    fn learn(&mut self, value: &Value, depth: usize) {
        if depth > MAX_DEPTH {
            return;
        }
        match value {
            Value::Object(map) => {
                let id = map
                    .get("id")
                    .and_then(Value::as_u64)
                    .and_then(|id| u32::try_from(id).ok());
                let tag_a = map
                    .get("tagName")
                    .and_then(Value::as_str)
                    .is_some_and(|tag| tag.eq_ignore_ascii_case("a"));
                if let Some(id) = id {
                    if self.nodes.len() < MAX_NODES {
                        self.nodes.insert(id);
                    }
                    if tag_a && self.anchors.len() < MAX_NODES {
                        self.anchors.insert(id);
                    }
                }
                if let Some(Value::Object(attributes)) = map.get("attributes") {
                    let anchor = tag_a || id.is_some_and(|id| self.anchors.contains(&id));
                    for (name, value) in attributes {
                        let Some(text) = value.as_str() else { continue };
                        match name.as_str() {
                            "src" | "poster" | "data" | "xlink:href" => self.allow(text),
                            "href" if !anchor => self.allow(text),
                            "srcset" => {
                                for item in text.split(',') {
                                    if let Some(url) = item.split_whitespace().next() {
                                        self.allow(url);
                                    }
                                }
                            }
                            _ => {}
                        }
                    }
                }
                for value in map.values() {
                    self.learn(value, depth + 1);
                }
            }
            Value::Array(items) => {
                for item in items {
                    self.learn(item, depth + 1);
                }
            }
            Value::String(text) => {
                for url in css_urls(text) {
                    self.allow(url);
                }
            }
            _ => {}
        }
    }

    fn allow(&mut self, raw: &str) {
        if self.urls.len() >= MAX_URLS {
            return;
        }
        if let Some(url) = normalize(raw) {
            self.urls.insert(url);
        }
    }
}

/// An `http(s)` URL as the allow-list keeps it: trimmed, a scheme-relative one as `https:`. None for anything else.
pub fn normalize(raw: &str) -> Option<String> {
    let raw = raw.trim();
    let url = match raw.strip_prefix("//") {
        Some(rest) => format!("https://{rest}"),
        None => raw.to_owned(),
    };
    let lower = url.get(..8).unwrap_or(&url).to_ascii_lowercase();
    let web = lower.starts_with("http://") || lower.starts_with("https://");
    (web && url.len() <= MAX_URL_BYTES && !url.chars().any(char::is_whitespace)).then_some(url)
}

/// The targets of CSS `url(...)` in a string, quotes removed.
fn css_urls(text: &str) -> Vec<&str> {
    let lower = text.to_ascii_lowercase();
    let mut urls = Vec::new();
    let mut from = 0;
    while let Some(start) = lower.get(from..).and_then(|rest| rest.find("url(")) {
        let open = from + start + 4;
        let Some(close) = lower.get(open..).and_then(|rest| rest.find(')')) else {
            break;
        };
        if let Some(inner) = text.get(open..open + close) {
            let inner = inner.trim().trim_matches(|c| c == '"' || c == '\'').trim();
            if !inner.is_empty() {
                urls.push(inner);
            }
        }
        from = open + close + 1;
    }
    urls
}

/// What a desktop batch did: the events to send, and whether to ask the desktop for a snapshot.
#[derive(Default)]
pub struct Posted {
    pub out: Out,
    pub snapshot: bool,
}

#[derive(Default)]
pub struct Mirror {
    lanes: HashMap<String, Lane>,
    streams: u64,
}

impl Mirror {
    /// A connection watches a bot's page mirror; it gets the base and tail at once if there is one.
    pub fn watch(&mut self, bot: &str, connection: &str) -> Out {
        if !self.lanes.contains_key(bot) {
            self.streams += 1;
            let lane = Lane {
                stream_id: format!("dom-{}", self.streams),
                next_seq: 0,
                base: None,
                tail: VecDeque::new(),
                tail_bytes: 0,
                tail_events: 0,
                asked: false,
                urls: HashSet::new(),
                nodes: HashSet::new(),
                anchors: HashSet::new(),
                regions: HashMap::new(),
                watchers: HashMap::new(),
            };
            self.lanes.insert(bot.to_owned(), lane);
        }
        let mut out = Out::new();
        if let Some(lane) = self.lanes.get_mut(bot)
            && !lane.watchers.contains_key(connection)
        {
            lane.watchers
                .insert(connection.to_owned(), Watcher::default());
            lane.replay(connection, &mut out);
        }
        out
    }

    pub fn watching(&self, bot: &str, connection: &str) -> bool {
        self.lanes
            .get(bot)
            .is_some_and(|lane| lane.watchers.contains_key(connection))
    }

    /// A connection stops watching. True when it was the bot's last watcher: the lane is gone and the desktop may stop.
    pub fn unwatch(&mut self, bot: &str, connection: &str) -> bool {
        let Some(lane) = self.lanes.get_mut(bot) else {
            return false;
        };
        if lane.watchers.remove(connection).is_none() || !lane.watchers.is_empty() {
            return false;
        }
        self.lanes.remove(bot);
        true
    }

    /// A connection ended: it watches nothing.
    pub fn forget(&mut self, connection: &str) {
        self.lanes.retain(|_, lane| {
            lane.watchers.remove(connection);
            !lane.watchers.is_empty()
        });
    }

    /// The mirror of a bot is over (a private interaction, the browser closed). Answers who was watching.
    pub fn end(&mut self, bot: &str) -> Vec<String> {
        self.lanes
            .remove(bot)
            .map(|lane| lane.watchers.into_keys().collect())
            .unwrap_or_default()
    }

    /// A batch from the desktop. None when nobody watches the bot (the desktop should stop).
    pub fn batch(&mut self, bot: &str, snapshot: bool, events: Vec<DomEvent>) -> Option<Posted> {
        let lane = self.lanes.get_mut(bot)?;
        let mut posted = Posted::default();
        if !snapshot && lane.base.is_none() {
            // Deltas without a base mean nothing to a replica: wait for the snapshot.
            posted.snapshot = !lane.asked;
            lane.asked = true;
            return Some(posted);
        }
        if snapshot {
            lane.forget_page();
            lane.asked = false;
        }
        for event in &events {
            for value in event.values() {
                lane.learn(value, 0);
            }
        }
        let bytes = serde_json::to_vec(&events).map_or(0, |json| json.len());
        let count = events.len();
        let seq = lane.next_seq;
        lane.next_seq += 1;
        let batch = Batch {
            seq,
            event: Arc::new(Event::BrowserDomEvent(BrowserDomEvent {
                bot_id: bot.to_owned(),
                stream_id: lane.stream_id.clone(),
                seq,
                snapshot,
                events,
            })),
            bytes,
            events: count,
        };
        for (connection, watcher) in &mut lane.watchers {
            if snapshot {
                // A snapshot starts everyone over who has room for it; the rest get it once they catch up.
                if watcher.has_room(&batch) {
                    watcher.lagging = false;
                    watcher.push(connection, &batch, &mut posted.out);
                } else {
                    watcher.lagging = true;
                }
            } else if !watcher.lagging {
                if watcher.has_room(&batch) {
                    watcher.push(connection, &batch, &mut posted.out);
                } else {
                    watcher.lagging = true;
                }
            }
        }
        if snapshot {
            lane.base = Some(batch);
        } else {
            lane.tail_bytes += batch.bytes;
            lane.tail_events += batch.events;
            lane.tail.push_back(batch);
            let over = |lane: &Lane, factor: usize| {
                lane.tail_events > TAIL_EVENTS * factor || lane.tail_bytes > TAIL_BYTES * factor
            };
            if over(lane, 1) && !lane.asked {
                lane.asked = true;
                posted.snapshot = true;
            }
            if over(lane, 2) {
                // Too long to replay: a joiner or a lagging watcher waits for the snapshot asked for above.
                lane.base = None;
                lane.tail.clear();
                lane.tail_bytes = 0;
                lane.tail_events = 0;
            }
        }
        Some(posted)
    }

    /// The connection applied every batch up to `seq`. A lagging watcher that has caught up starts over from the base.
    pub fn ack(&mut self, bot: &str, connection: &str, seq: u64) -> Out {
        let mut out = Out::new();
        let Some(lane) = self.lanes.get_mut(bot) else {
            return out;
        };
        let Some(watcher) = lane.watchers.get_mut(connection) else {
            return out;
        };
        while let Some(&(sent, bytes, events)) = watcher.sent.front() {
            if sent > seq {
                break;
            }
            watcher.sent.pop_front();
            watcher.bytes -= bytes;
            watcher.events -= events;
        }
        if watcher.lagging && watcher.sent.is_empty() {
            lane.replay(connection, &mut out);
        }
        out
    }

    /// The newest picture of a region, or its removal (`jpeg: None`). None when nobody watches the bot.
    #[allow(clippy::too_many_arguments)]
    pub fn region(
        &mut self,
        bot: &str,
        region_id: String,
        node_id: u32,
        seq: u64,
        rect: RegionRect,
        width: u32,
        height: u32,
        jpeg: Option<String>,
    ) -> Option<Out> {
        let lane = self.lanes.get_mut(bot)?;
        let mut out = Out::new();
        let removed = jpeg.is_none();
        if removed {
            lane.regions.remove(&region_id);
        } else if lane.regions.len() < MAX_REGIONS || lane.regions.contains_key(&region_id) {
            lane.regions.insert(region_id.clone(), node_id);
        } else {
            return Some(out);
        }
        let event = Arc::new(Event::BrowserRegionFrame(BrowserRegionFrame {
            bot_id: bot.to_owned(),
            stream_id: lane.stream_id.clone(),
            region_id: region_id.clone(),
            node_id,
            seq,
            rect,
            width,
            height,
            jpeg,
        }));
        for (connection, watcher) in &mut lane.watchers {
            if removed {
                // A removal always goes out, and nothing older for that region is left waiting.
                watcher.regions.remove(&region_id);
                out.push((connection.clone(), event.clone()));
                continue;
            }
            let region = watcher.regions.entry(region_id.clone()).or_default();
            if region.unacked.len() < MAX_UNACKED_REGION {
                region.unacked.push(seq);
                out.push((connection.clone(), event.clone()));
            } else {
                region.waiting = Some((seq, event.clone()));
            }
        }
        Some(out)
    }

    /// The connection drew a region's pictures up to `seq`; one that waited for room goes out now.
    pub fn ack_region(&mut self, bot: &str, connection: &str, region_id: &str, seq: u64) -> Out {
        let mut out = Out::new();
        let Some(region) = self
            .lanes
            .get_mut(bot)
            .and_then(|lane| lane.watchers.get_mut(connection))
            .and_then(|watcher| watcher.regions.get_mut(region_id))
        else {
            return out;
        };
        region.unacked.retain(|sent| *sent > seq);
        if region.unacked.len() < MAX_UNACKED_REGION
            && let Some((sent, event)) = region.waiting.take()
        {
            region.unacked.push(sent);
            out.push((connection.to_owned(), event));
        }
        out
    }

    /// The page referenced this URL (after [`normalize`]), so the phone may fetch it through the desktop.
    pub fn allows(&self, bot: &str, url: &str) -> bool {
        normalize(url).is_some_and(|url| {
            self.lanes
                .get(bot)
                .is_some_and(|lane| lane.urls.contains(&url))
        })
    }

    /// A node the page named since its last snapshot, or a region's node.
    pub fn knows(&self, bot: &str, node_id: u32) -> bool {
        self.lanes.get(bot).is_some_and(|lane| {
            lane.nodes.contains(&node_id) || lane.regions.values().any(|node| *node == node_id)
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn events(value: Value) -> Vec<DomEvent> {
        serde_json::from_value(value).unwrap()
    }

    fn snapshot() -> Vec<DomEvent> {
        events(json!([
            { "type": 4, "timestamp": 1, "data": { "href": "https://example.test/" } },
            { "type": 2, "timestamp": 2, "data": { "node": { "id": 1, "childNodes": [
                { "id": 2, "tagName": "img", "attributes": { "src": "https://cdn.example.test/a.png", "srcset": "//cdn.example.test/b.png 2x, https://cdn.example.test/c.png 3x" } },
                { "id": 3, "tagName": "a", "attributes": { "href": "https://example.test/next" } },
                { "id": 4, "tagName": "link", "attributes": { "href": "https://example.test/site.css" } },
                { "id": 5, "tagName": "div", "attributes": { "style": "background: URL( 'https://cdn.example.test/bg.jpg' )" } },
                { "id": 6, "tagName": "img", "attributes": { "src": "javascript:alert(1)" } }
            ] } } }
        ]))
    }

    fn delta(id: u64) -> Vec<DomEvent> {
        events(
            json!([{ "type": 3, "timestamp": 3, "data": { "source": 0, "adds": [{ "parentId": 1, "node": { "id": id, "tagName": "p", "attributes": {} } }] } }]),
        )
    }

    fn seqs(out: &Out, connection: &str) -> Vec<(u64, bool)> {
        out.iter()
            .filter(|(to, _)| to == connection)
            .filter_map(|(_, event)| match event.as_ref() {
                Event::BrowserDomEvent(batch) => Some((batch.seq, batch.snapshot)),
                _ => None,
            })
            .collect()
    }

    #[test]
    fn sends_batches_in_order_and_a_joiner_gets_the_base_and_tail() {
        let mut mirror = Mirror::default();
        assert!(mirror.watch("b", "one").is_empty());
        let posted = mirror.batch("b", true, snapshot()).unwrap();
        assert_eq!(seqs(&posted.out, "one"), [(0, true)]);
        for id in 10..13 {
            mirror.batch("b", false, delta(id)).unwrap();
        }
        let joined = mirror.watch("b", "two");
        assert_eq!(
            seqs(&joined, "two"),
            [(0, true), (1, false), (2, false), (3, false)]
        );
        // Watching again changes nothing.
        assert!(mirror.watch("b", "two").is_empty());
        let next = mirror.batch("b", false, delta(13)).unwrap();
        assert_eq!(seqs(&next.out, "one"), [(4, false)]);
        assert_eq!(seqs(&next.out, "two"), [(4, false)]);
    }

    #[test]
    fn nobody_watching_tells_the_desktop_to_stop_and_deltas_before_a_base_ask_for_a_snapshot() {
        let mut mirror = Mirror::default();
        assert!(mirror.batch("b", true, snapshot()).is_none());
        mirror.watch("b", "one");
        let early = mirror.batch("b", false, delta(9)).unwrap();
        assert!(early.out.is_empty() && early.snapshot);
        assert!(!mirror.batch("b", false, delta(9)).unwrap().snapshot);
        assert!(mirror.unwatch("b", "one"));
        assert!(mirror.batch("b", false, delta(9)).is_none());
    }

    #[test]
    fn a_watcher_too_far_behind_gets_no_deltas_then_starts_over_once_caught_up() {
        let mut mirror = Mirror::default();
        mirror.watch("b", "slow");
        mirror.watch("b", "fast");
        mirror.batch("b", true, snapshot());
        mirror.ack("b", "fast", 0);
        let many = |n: usize| {
            events(Value::Array(
                (0..n)
                    .map(|i| json!({ "type": 3, "timestamp": i, "data": {} }))
                    .collect(),
            ))
        };
        // Fills "slow" to the limit; "fast" acknowledges as it goes.
        let first = mirror.batch("b", false, many(LAG_EVENTS - 2)).unwrap();
        assert_eq!(seqs(&first.out, "slow"), [(1, false)]);
        mirror.ack("b", "fast", 1);
        let over = mirror.batch("b", false, many(10)).unwrap();
        assert!(seqs(&over.out, "slow").is_empty());
        assert_eq!(seqs(&over.out, "fast"), [(2, false)]);
        let later = mirror.batch("b", false, many(1)).unwrap();
        assert!(
            seqs(&later.out, "slow").is_empty(),
            "no deltas while lagging"
        );
        // Acknowledging part is not enough; everything is.
        assert!(mirror.ack("b", "slow", 0).is_empty());
        let reset = mirror.ack("b", "slow", 1);
        assert_eq!(
            seqs(&reset, "slow"),
            [(0, true), (1, false), (2, false), (3, false)]
        );
        let after = mirror.batch("b", false, many(1)).unwrap();
        assert!(
            seqs(&after.out, "slow").is_empty(),
            "the replay itself is past the limit"
        );
    }

    #[test]
    fn a_watcher_too_many_bytes_behind_lags_too() {
        let mut mirror = Mirror::default();
        mirror.watch("b", "one");
        mirror.batch("b", true, snapshot());
        let big = |n: usize| {
            events(json!([{ "type": 3, "timestamp": 1, "data": { "text": "x".repeat(n) } }]))
        };
        let first = mirror.batch("b", false, big(LAG_BYTES / 2)).unwrap();
        assert_eq!(seqs(&first.out, "one"), [(1, false)]);
        assert!(
            seqs(
                &mirror.batch("b", false, big(LAG_BYTES / 2)).unwrap().out,
                "one"
            )
            .is_empty()
        );
    }

    #[test]
    fn a_long_tail_asks_for_a_snapshot_once_and_a_snapshot_replaces_the_base() {
        let mut mirror = Mirror::default();
        mirror.watch("b", "one");
        mirror.batch("b", true, snapshot());
        let mut asked = 0;
        for i in 0..(TAIL_EVENTS / 100 + 5) {
            let batch = events(Value::Array(
                (0..100)
                    .map(|j| json!({ "type": 3, "timestamp": i * 100 + j, "data": {} }))
                    .collect(),
            ));
            let posted = mirror.batch("b", false, batch).unwrap();
            asked += usize::from(posted.snapshot);
            mirror.ack("b", "one", u64::MAX);
        }
        assert_eq!(asked, 1);
        let fresh = mirror.batch("b", true, snapshot()).unwrap();
        assert!(!fresh.snapshot);
        let seq = seqs(&fresh.out, "one")[0].0;
        assert_eq!(seqs(&mirror.watch("b", "two"), "two"), [(seq, true)]);
    }

    #[test]
    fn the_allow_list_holds_only_referenced_web_resources_and_clears_with_a_snapshot() {
        let mut mirror = Mirror::default();
        mirror.watch("b", "one");
        mirror.batch("b", true, snapshot());
        for url in [
            "https://cdn.example.test/a.png",
            "https://cdn.example.test/b.png",
            "https://cdn.example.test/c.png",
            "https://example.test/site.css",
            "https://cdn.example.test/bg.jpg",
            "//cdn.example.test/b.png",
        ] {
            assert!(mirror.allows("b", url), "{url}");
        }
        for url in [
            "https://example.test/next",
            "javascript:alert(1)",
            "https://elsewhere.test/x.png",
            "file:///etc/hosts",
        ] {
            assert!(!mirror.allows("b", url), "{url}");
        }
        assert!(!mirror.allows("other", "https://cdn.example.test/a.png"));
        // A link changed later is still a link; an image added later is allowed.
        let changes = events(json!([{ "type": 3, "timestamp": 4, "data": { "source": 0,
            "attributes": [{ "id": 3, "attributes": { "href": "https://example.test/secret" } }],
            "adds": [{ "parentId": 1, "node": { "id": 7, "tagName": "img", "attributes": { "src": "https://cdn.example.test/new.png" } } }] } }]));
        mirror.batch("b", false, changes);
        assert!(!mirror.allows("b", "https://example.test/secret"));
        assert!(mirror.allows("b", "https://cdn.example.test/new.png"));
        mirror.batch(
            "b",
            true,
            events(json!([{ "type": 2, "timestamp": 9, "data": { "node": { "id": 1 } } }])),
        );
        assert!(!mirror.allows("b", "https://cdn.example.test/a.png"));
    }

    #[test]
    fn knows_the_nodes_the_page_named_and_the_regions_nodes() {
        let mut mirror = Mirror::default();
        mirror.watch("b", "one");
        mirror.batch("b", true, snapshot());
        assert!(mirror.knows("b", 2) && mirror.knows("b", 6));
        assert!(!mirror.knows("b", 99) && !mirror.knows("other", 2));
        let rect = RegionRect {
            x: 0.0,
            y: 0.0,
            width: 10.0,
            height: 10.0,
        };
        mirror.region("b", "r1".into(), 99, 0, rect, 10, 10, Some("aGk=".into()));
        assert!(mirror.knows("b", 99));
        mirror.region("b", "r1".into(), 99, 1, rect, 10, 10, None);
        assert!(!mirror.knows("b", 99));
    }

    #[test]
    fn region_pictures_hold_two_unacked_and_the_newest_waits() {
        let mut mirror = Mirror::default();
        mirror.watch("b", "one");
        let rect = RegionRect {
            x: 1.5,
            y: 2.0,
            width: 30.0,
            height: 20.0,
        };
        let picture = |mirror: &mut Mirror, seq| {
            mirror
                .region("b", "r1".into(), 5, seq, rect, 60, 40, Some("aGk=".into()))
                .unwrap()
        };
        assert_eq!(picture(&mut mirror, 0).len(), 1);
        assert_eq!(picture(&mut mirror, 1).len(), 1);
        assert!(picture(&mut mirror, 2).is_empty());
        assert!(picture(&mut mirror, 3).is_empty());
        let next = mirror.ack_region("b", "one", "r1", 0);
        assert!(
            matches!(next.as_slice(), [(_, event)] if matches!(event.as_ref(), Event::BrowserRegionFrame(frame) if frame.seq == 3))
        );
        assert!(mirror.ack_region("b", "one", "r1", 1).is_empty());
        // A removal always goes out.
        picture(&mut mirror, 4);
        let removed = mirror
            .region("b", "r1".into(), 5, 5, rect, 0, 0, None)
            .unwrap();
        assert!(
            matches!(removed.as_slice(), [(_, event)] if matches!(event.as_ref(), Event::BrowserRegionFrame(frame) if frame.jpeg.is_none()))
        );
    }

    #[test]
    fn ending_clears_everything_and_names_the_watchers() {
        let mut mirror = Mirror::default();
        mirror.watch("b", "one");
        mirror.watch("b", "two");
        mirror.batch("b", true, snapshot());
        let mut ended = mirror.end("b");
        ended.sort();
        assert_eq!(ended, ["one", "two"]);
        assert!(!mirror.allows("b", "https://cdn.example.test/a.png"));
        assert!(!mirror.knows("b", 2));
        assert!(mirror.batch("b", false, delta(3)).is_none());
        // Watching again starts a new stream.
        mirror.watch("b", "one");
        let posted = mirror.batch("b", true, snapshot()).unwrap();
        assert!(
            matches!(posted.out[0].1.as_ref(), Event::BrowserDomEvent(batch) if batch.stream_id == "dom-2" && batch.seq == 0)
        );
    }

    #[test]
    fn a_connection_that_ends_stops_watching() {
        let mut mirror = Mirror::default();
        mirror.watch("b", "one");
        mirror.watch("b", "two");
        mirror.forget("one");
        assert!(!mirror.watching("b", "one") && mirror.watching("b", "two"));
        assert!(!mirror.unwatch("b", "one"));
        assert!(mirror.unwatch("b", "two"));
    }

    #[test]
    fn normalizes_only_web_urls() {
        assert_eq!(
            normalize(" //a.test/x ").as_deref(),
            Some("https://a.test/x")
        );
        assert_eq!(
            normalize("HTTP://a.test/").as_deref(),
            Some("HTTP://a.test/")
        );
        assert!(normalize("data:image/png;base64,aGk=").is_none());
        assert!(normalize("/relative.png").is_none());
        assert!(normalize(&format!("https://a.test/{}", "a".repeat(MAX_URL_BYTES))).is_none());
        assert_eq!(
            css_urls(
                r#"a{background:url("https://a.test/1.png")} b{mask:url(https://a.test/2.svg)}"#
            ),
            ["https://a.test/1.png", "https://a.test/2.svg"]
        );
    }
}
