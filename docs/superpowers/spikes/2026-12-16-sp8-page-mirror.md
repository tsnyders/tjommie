# SP8 — Page mirror: the agent's browser on the phone as a live DOM copy

Date: 2026-12-16. Spike code: `spikes/page-mirror/` (self-contained, own `package.json`, not in the workspaces or CI).
Screenshots: `docs/superpowers/spikes/2026-12-16-sp8-page-mirror/`.

## Verdict

**It works.** A live DOM copy is smaller, sharper and more responsive than the picture stream on ordinary pages
(articles, docs, search, code hosting, news, forms, SPAs, cross-origin iframes), and the phone's own scrolling and pinch
stay at 60 fps because they never leave the phone. Pixel content (canvas, WebGL maps, MSE video) still needs pictures.

**Recommendation:** build it as a *mode* of the existing browser panel, with the picture stream kept as the per-element
and per-page fallback. Rough effort: **3–4 weeks** for one engineer (table at the end).

## What was built

| Piece | Stand-in for | What it does |
|---|---|---|
| Desktop Chrome for Testing 151 (headless, no sudo, `--no-sandbox`) | the agent's browser | runs the real page |
| `lib/recorder.js` (rrweb 2.4.0 `record`) | — | injected over CDP with `Page.addScriptToEvaluateOnNewDocument` into every frame (OOPIFs through `Target.setAutoAttach`); posts a full snapshot then DOM changes to a `Runtime.addBinding` binding |
| `relay.mjs` (node, `ws`) | the daemon | gzips and forwards events, rewrites every subresource URL to `/res?u=…`, fetches those through the agent's browser (cookies included), turns phone input into CDP `Input.*` calls |
| `phone/phone.html` + `phone.js` (rrweb `Replayer`) | the phone app | rebuilds the page in an `<iframe sandbox="allow-same-origin">` under a strict CSP (no `allow-scripts`); local scroll/pinch; taps and typing go back |
| Mobile-emulated Chrome (412×915, touch, DPR 2.625) | the phone | |
| `run.mjs` | — | every measurement below; raw JSON in `spikes/page-mirror/out/` (gitignored) |

Network delay was added in the relay (half the RTT each way, non-blocking).

## Numbers

### 1. Traffic per page (fixtures)

| Page | Snapshot raw / gzip | Idle gzip B/s | Agent working raw / gzip B/s |
|---|---|---|---|
| form | 5.9 KB / 1.5 KB | 0 | 688 / 75 |
| password (login) | 2.3 KB / 0.7 KB | 0 | 184 / 21 |
| SPA (ticking clock, route changes) | 5.1 KB / 1.0 KB | 28 | 2,636 / 235 |
| cross-origin iframe | 1.6 KB / 0.5 KB | 0 | 0 / 0 |
| canvas (animated) | 9.8 KB / 6.6 KB | 10,017 | 16,135 / 10,536 |
| video | 2.1 KB / 0.7 KB | 21 | 115 / 22 |
| long article | 38 KB / 2.1 KB | 0 | 714 / 68 |

Public pages (snapshot, then 8 s idle, then 8 s of the agent scrolling down and up):

| Page | Snapshot raw / gzip | Working raw / gzip B/s |
|---|---|---|
| Wikipedia article | 1.51 MB / 189 KB | 663 / 98 |
| GitHub repo | 3.58 MB / 464 KB | 371 / 46 |
| BBC News | 0.40 MB / 54 KB | 12,445 / 4,209 (ads, carousels) |
| OpenStreetMap | 0.58 MB / 80 KB | 24,302 / 1,577 (tile `<img>` churn) |
| YouTube watch page | 6.61 MB / 781 KB | 44,729 / 3,537 |
| MDN docs | 0.57 MB / 64 KB | 621 / 61 |
| Excalidraw | 0.36 MB / 64 KB | 0 / 0 |
| DuckDuckGo results | 1.52 MB / 253 KB | 612 / 104 |

Idle is 0–3 B/s gzip on every public page. A snapshot (54–781 KB gzip) is paid once per page and per joining phone;
after it an idle or lightly-changing page costs almost nothing, where the picture stream keeps sending JPEG frames
(capped at 2 MB each) whenever pixels change. Picture-stream bytes were not measured in this spike. Big snapshots are mostly inlined CSS (GitHub, YouTube); caching stylesheets
by hash on the phone would cut them by more than half (not tried).

### 2. Tap → change shown on the phone

Trusted `Input.dispatchMouseEvent` taps; a counter on the page; "shown" is when the phone's replica shows the new
value. 15 taps per row, 0 missed, counters correct (15 / 30 / 45), the same in the cross-origin iframe.

| RTT | Median | p95 | Mac-side handling (median) |
|---|---|---|---|
| loopback | 32 ms | 37 ms | 18 ms |
| +100 ms | 119 ms | 136 ms | 17 ms |
| +250 ms | 261 ms | 261 ms | 9 ms |

So latency ≈ RTT + ~20 ms. Typing (`Input.insertText`) with local echo: 0 dropped or reordered characters, the
phone's field never jumps back while typing; the Mac's value arrives back RTT + ~5 ms later. A mid-text edit
(`abc|def` → `abXdef`) and an IME composition both end with identical values on both sides.

### 3. Smoothness

- Scroll and pinch run on the phone only. During a two-finger pinch to 5× and back plus two drags, with the page
  adding content 20 times: frame gaps median 16.7 ms, max 16.8 ms, **0 long frames**; applying each DOM change on the
  phone took median 0.2 ms, max 0.7 ms. The pinch sends nothing to the Mac; drags send only scroll positions.
- Two-way scroll sync, both layouts, loopback and +250 ms: phone fling → Mac follows; Mac wheel → phone follows ~80–190 ms
  after the last wheel tick; **0 reversals** during a fling and both sides settle on the same spot. Rule: whoever
  scrolled last owns scrolling for 500 ms; remote scrolls arriving meanwhile are held (latest only) and applied after.

### 4. Cookie-only images and fonts

Every `src`, `srcset`, `poster`, CSS `url()` (attributes, inline styles, stylesheets) is rewritten to the relay, which
answers from the agent's own response cache (`Network.getResponseBody`) or fetches with `Network.loadNetworkResource`
using the agent's cookies. The fixture's cookie-gated image and font both showed on the phone; the phone never
contacted the site (0 requests outside the relay on all 8 public pages). URLs the page never referenced are refused (403).

### 5. Layout

Three options, screenshots for the article fixture, Wikipedia and GitHub:

- **Desktop width, scaled down** (`*-desktop.jpg`): the Mac's 1280-wide layout shrunk to 412 (scale 0.32). Faithful,
  tiny text; needs pinch. Taps map 1:1.
- **Reflowed to phone width** (`*-reflow.jpg`): the replica gets a 412-wide viewport, the site's own responsive CSS
  takes over. Readable, looks like a mobile site. Taps go to the node (by rrweb id, at the same fraction of its box),
  scroll syncs by anchor element, not pixels.
- **Mac browser at phone width**: emulate 412 wide on the agent's browser. For responsive pages this was pixel-identical
  to reflow, but it changes what the agent sees and resizes for every viewer, so reflow is the better default.

Recommendation: reflow by default, a "desktop layout" toggle for sites whose mobile CSS hides things.

### 6. Site table

| Page | Result | Why |
|---|---|---|
| Form fixture | pass | taps, typing, select, checkbox, submit all mirrored; one POST only |
| SPA fixture | pass | route changes, a ticking clock, 20 appended items mirror live |
| Cross-origin iframe fixture | pass | needed a re-snapshot per OOPIF when the phone joins late (fixed); taps land inside the frame |
| Canvas fixture | partial | 2 fps WebP frames (10 KB/s); the sandboxed replica cannot draw a `<canvas>`, so frames are shown as a CSS background |
| Video fixture | fail → picture | file `<video>` reaches the phone through `/res` but fails to decode (no range requests); MSE/`blob:` video cannot be proxied at all |
| Password fixture | pass | value masked at the source (`*` per char), never on the wire |
| Wikipedia | pass | text and images identical (needed protocol-relative URL fix) |
| GitHub | pass | 82/83 images (one blocked by GitHub's CSP for `loadNetworkResource`); needed the real content type for SVG badges (fixed) |
| BBC News | pass | ad slots stay blank (ad iframes are script-built); busiest change rate of the plain pages |
| OpenStreetMap | partial | DOM and controls mirror; raster tiles the Mac never loaded (the phone's larger viewport) are refused by the tile server; vector/WebGL maps would need pictures |
| YouTube | partial | page, comments, recommendations mirror (needed a Trusted Types fallback, fixed); the player is MSE video → picture fallback |
| MDN | pass | |
| Excalidraw | partial | UI mirrors; drawing surface is canvas → 2 fps frames or picture |
| DuckDuckGo | pass | |

Text length on the phone equalled the Mac's on every page (Excalidraw differs by 15 characters of hidden UI).

### 7. Safety

- **No site script on the phone:** replica iframe `sandbox="allow-same-origin"` (no `allow-scripts`) and the phone page
  serves `default-src 'none'; script-src 'self'; … form-action 'none'`. rrweb also strips `<script>` and inline handlers.
  0 requests from the phone outside the relay, 0 beacons from the phone (the fixture's inline and `onerror` beacons fired on the
  Mac only).
- **Masking:** password, one-time-code, card fields and anything marked `data-tj-mask` are masked inside the agent's
  browser before an event is built; a scan of the whole stream found none of the fixture's secrets.
- **No double submission:** `form-action 'none'` plus no scripts means the replica cannot submit; a phone tap on Submit
  produced exactly one POST, from the Mac.
- **The binding is reachable by page script.** A hostile page can call the binding and send fake events; the relay must
  treat everything from the page as untrusted (size limits, schema). It never turns page events into input.

## Bugs found and fixed in the spike (all are things production must do too)

1. rrweb `Replayer` in live mode drops changes after the first snapshot unless `useVirtualDom: false`.
2. `sampling.input: "last"` only records on blur; live typing needs it off.
3. rrweb's `takeFullSnapshot` in the top frame does not re-snapshot cross-origin iframes; each OOPIF session must snap.
4. rrweb's scroll throttle loses the final position; the recorder sends a trailing anchor 80 ms after the last scroll.
5. Canvas frames: a script-less replica renders `<canvas>` as its fallback content; frames go in as a CSS background.
6. Trusted Types pages (YouTube) refuse rrweb's canvas worker; the recorder retries without canvas recording.
7. Protocol-relative URLs (`//upload.wikimedia.org/…`) were not proxied; the CSP blocked them (no leak, broken images).
8. Cached responses lost their content type; SVGs served as `application/octet-stream` did not render.
9. Headless Chrome ignores `Input.synthesizeScrollGesture`/`synthesizePinchGesture`; the test uses raw touch events.

## What needs the picture fallback

- `<canvas>` and WebGL (maps, whiteboards, games, charts drawn on canvas): per-element frames at 2 fps cost ~10 KB/s,
  fine for a chart, poor for a map being dragged. Better: per-element screencast crops from the existing picture stream.
- `<video>` with MSE/`blob:` sources (YouTube, most streaming) — cannot be proxied. File video could work with range
  support in `/res` (not built).
- Closed shadow roots, cross-origin iframes the recorder cannot attach to, `<object>`/`<embed>`, PDF viewer.
- Pages that break the recorder (Trusted Types without the retry, very large DOMs): fall back to pictures for the page.
- Anything where exact pixels matter (visual checks, CAPTCHAs, "is this the right button") — pictures remain the
  ground truth; the replica is for reading and driving.

## Integration sketch (no code changed)

- **`tjommie-rs/crates/daemon/src/browser_stream.rs`** — today a hub that hands screencast JPEGs to watchers, at most two
  unacknowledged, dropping older ones. A DOM stream cannot drop: events are deltas. Add a second lane per bot: the
  desktop posts rrweb events (already gzip-sized), the hub keeps the latest full snapshot plus the deltas after it, a
  newly joined or lagging watcher gets snapshot + tail (or asks for a fresh snapshot), and a watcher too far behind is
  reset with a snapshot instead of queuing without bound. A `/res` route (or RPC) fetches subresources through the
  desktop's browser for the referenced-URL allow-list. The `privateEpoch` rule stays: a private interaction ends the DOM
  stream exactly like the picture stream.
- **`packages/protocol/src/browser.ts`** — additive: `browser.stream` gets `kind: "frames" | "dom"`; a new
  `browser.domEvent` event `{ botId, streamId, seq, events: string /* gzip+base64 rrweb batch */ }` and
  `browser.domSnapshot` method; `BrowserInput` gains `{ kind: "tap", nodeId, fx, fy }` and
  `{ kind: "scroll", nodeId?, frac?, x, y, seq }` so the daemon can map phone node ids back. Phone-caused scroll
  echoes should carry `seq` instead of the spike's 500 ms time window. An older daemon answers `unknown_method`; the
  client keeps pictures.
- **`packages/ui/lib/browser-session.ts`** — a `DomSession` beside `BrowserSession`: owns the Replayer
  (`liveMode`, `useVirtualDom: false`, `UNSAFE_replayCanvas: false`), ordering by `seq`, snapshot resync on gaps,
  scroll ownership (`holdRemote`), local echo for typing, and the fallback decision (recorder error, page too large,
  canvas/video regions → picture crops).
- **`packages/ui/components/chat/browser-panel.tsx`** — `Viewport` renders either the `<img>` (today) or the sandboxed
  replica iframe; pointer handlers become node-based taps in DOM mode; a layout toggle (reflow / desktop); picture
  crops are positioned over canvas/video boxes. The `BrowserChrome` (address bar, tabs, control) is unchanged.
- The rrweb bundle (280 KB minified, record + replay, MIT; record-only and replay-only builds are smaller) ships in the desktop host for injection and in the UI for replay.

**Windows:** WebView2 is also driven over CDP (`CallDevToolsProtocolMethod`, `AddScriptToExecuteOnDocumentCreated`),
so the same recorder and input path would work there. Out of scope here; Windows must stay byte-identical until the
owner approves.

## Licences of new third-party code

rrweb, rrdom, rrweb-snapshot, @rrweb/types, @rrweb/utils 2.4.0, postcss, nanoid, mitt, base64-arraybuffer,
@xstate/fsm, @types/css-font-loading-module, ws 8.18.3 — **MIT**. source-map-js — **BSD-3-Clause**.
picocolors (postcss dependency) — **ISC** (MIT-equivalent, but not on the MIT/Apache/BSD list: owner to confirm).

## Open risks

- **Real phones not tested.** The phone was mobile-emulated Chrome on Linux. Touch scroll and pinch inside a sandboxed
  iframe in iOS WKWebView and Android WebView must be checked first in the build.
- Replayer memory: rrweb keeps every event of a session; production needs to restart the replayer at each snapshot.
- Very large snapshots (YouTube 6.6 MB raw) are slow to build on a phone CPU (not measured on a real phone).
  Stylesheet caching by hash would shrink them.
- Reflow scroll anchoring once picked a large container and briefly jumped the Mac mid-fling; anchors should prefer leaf
  block elements.
- `/res` has no range requests (file video) and goes through one CDP session; heavy pages fetch ~100 resources.
- A page can see and call the recorder binding (validated in the relay, but it is an attack surface to keep narrow).
- Chrome for Testing needs `--no-sandbox` on this Linux box (no user namespaces without sudo). The replica's iframe
  sandbox and CSP are unaffected; the shipped app uses the system browser engine.

## Effort (one engineer, rough)

| Work | Estimate |
|---|---|
| Desktop host: recorder injection, OOPIF snapshots, masking rules, `/res` fetch, Trusted Types and error fallback | 4–5 days |
| Daemon: DOM lane in `browser_stream.rs` (snapshot + tail, resync, limits), `/res` route, protocol additions, tests | 4–5 days |
| UI: `DomSession`, replica viewport, node taps, typing echo, scroll ownership with `seq`, layout toggle | 5–6 days |
| Picture fallback per element (canvas/video crops) and per page | 3–4 days |
| Real-device pass (iOS, Android), stylesheet cache, memory | 3–4 days |
| **Total** | **~3–4 weeks** |
