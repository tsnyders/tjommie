# Mac agent browser for 0.9.0 (M3.5): implementation plan

Date: 2026-12-17. Replaces §3 S4 (B1–B3, Chrome over CDP) of `docs/superpowers/plans/2026-12-09-mac-m3.md`.

Inputs: SP7 (`docs/superpowers/spikes/2026-12-15-sp7-mac-browser.md`, branch `mac/sp7-browser-spike`), SP7b
(`docs/superpowers/spikes/2026-12-16-sp7b-webkit.md` and `examples/sp7b_webkit.rs`, branch `mac/sp7b-webkit-spike`, three
Duet rounds), SP8 (`docs/superpowers/spikes/2026-12-16-sp8-page-mirror.md`, branch `mac/sp8-page-mirror-spike`).

## 1. Decisions this plan builds on (final)

- Engine on macOS: **WKWebView**, in a separate background **helper process** (accessory activation policy, never
  activated). Agent windows there can be key (hover needs it) without taking keyboard focus from Tjommie, and the
  app-wide `pressedMouseButtons` swizzle stays out of Tjommie's UI.
- Full speed in the background: each agent page sits in an on-screen window with alpha 0, `ignoresMouseEvents`,
  `sharingType none`, and window occlusion detection off (`_setWindowOcclusionDetectionEnabled:`, private). Checked at
  start-up, with a fallback.
- Input: hover via `_simulateMouseMove:` (private); click, type and pointer drag via the view's responder methods;
  `MouseEvent.buttons` during a drag via the swizzle. HTML5 drag and drop via a script fallback (untrusted events);
  B1 checks WebKit's private drag call and adopts it if it works.
- Stores: a stable `dataStoreForIdentifier:` store per agent; clearing an agent clears its data; unused stores are
  deleted at the next helper launch (removal never works in-process: SP7b r2, r3).
- **Mac panel: the live page, inside the panel** (owner Q1, 2026-12-17), like a Windows PC's WebView2 child window.
  The helper shares its web view's layer tree through a remote layer context (`CAContext`, private QuartzCore) and
  sends the context id over the socket; Tjommie draws it with a `CALayerHost` in a native view placed over the panel's
  rectangle. The window server composites it: live, no copies, same frame rate as the page. This is how WebKit shows
  its own WebContent process and how Chrome shows its GPU process on macOS. Mouse, wheel and keys on that view go to
  the helper over the socket. "Open in window" stays as an escape hatch (input methods, passkeys, file drags).
- **Chrome over CDP is the backup engine**, used only when the private calls are missing. Installed Chrome preferred.
- Phone: a live DOM copy (rrweb), the Mac browser is the only real one; phone taps, typing and scroll run on the Mac.
  Layout: reflow to phone width by default, with a desktop-layout switch. Pictures only for regions rrweb cannot copy.
- **Windows stays byte-identical.** Every new line of Rust that Windows would compile is behind
  `#[cfg(target_os = "macos")]`. That includes the daemon's DOM lane: a Windows daemon keeps answering
  `unknown_method`, so phones watching a Windows PC keep today's picture stream.

## 2. How a browser tool call travels today (dev, bfa78011)

| Step | Where | What happens |
|---|---|---|
| 1 | Agent → `daemon/src/native_browser_mcp.rs` | `/mcp/browser`: token check, args validated against `tjommie-rs/protocol/browser-tools.json`, one call at a time per bot |
| 2 | `daemon/src/native_browser_broker.rs` | queued as a `NativeBrowserHostCommand::Tool` on `/browser-host` (normal lane; urgent lane for cancel/control) |
| 3 | `desktop-host/src/browser/host_bridge.rs` | desktop long-polls with its host token, hands the job to an `Executor` |
| 4 | `desktop-host/src/browser/host.rs` (`JobQueue`) | job crosses to the UI thread |
| 5 | `browser/engine.rs` (`cfg(windows)`) → `begin_tool` → `ToolGuard` → `TabHandle` | the bot's page |
| 6 | `browser/tools/*` (`Automation`, `run.rs`, `snapshot.rs`, `page.rs` …) | every tool is typed CDP calls: `TabHandle::cdp::<M>()` / `call(method, params)` |
| 7 | `browser/com.rs` | WebView2 `CallDevToolsProtocolMethod` |
| Stream | `engine/stream.rs` → `host_bridge` post → `daemon/src/browser_stream.rs` → `browser.streamFrame` | screencast JPEGs, ≤ 2 unacked per watcher, newest wins; `StreamEnd::Private` on a private interaction |
| Phone | `packages/ui/lib/browser-session.ts`, `components/chat/browser-panel.tsx` | draws frames, sends `BrowserInput` (`mouse`/`wheel`/`key`/`text`) |
| Mac today | `browser/engine/unsupported.rs` (`cfg(not(windows))`) | the same public shape, every type uninhabited; `Engine::new` refuses |

**The seam.** The tools only see `TabHandle` and the CDP method types. So the Mac engine replaces `unsupported.rs`
with a real `engine/mac.rs` of the same public shape whose `TabHandle` forwards CDP calls to a **backend**: the WebKit
helper (which answers a fixed CDP subset, the "shim") or a Chrome pipe. `tools/` compiles unchanged and Windows code is
untouched. Linux keeps `unsupported.rs` (`cfg(all(not(windows), not(target_os = "macos")))`).

CDP methods the tools and engine use today, and the WebKit answer:

| CDP method(s) | WebKit shim in the helper | Status |
|---|---|---|
| `Runtime.evaluate`, `callFunctionOn`, `releaseObjectGroup` | `evaluateJavaScript:inFrame:inContentWorld:` in an isolated world `tjommie`; object ids are keys in a per-group handle table held in that world | full |
| `Runtime.addBinding` / `bindingCalled`, `Page.addScriptToEvaluateOnNewDocument` | `WKScriptMessageHandler` / `WKUserScript` (isolated world for tools, page world for rrweb only) | full |
| `Runtime.consoleAPICalled`, `exceptionThrown`, `discardConsoleEntries` | a user script wraps `console.*` and `onerror` | script-level |
| `Runtime.terminateExecution` | none; a cancel times out the evaluate, then reloads the page | partial |
| `DOM.getBoxModel`, `getNodeForLocation`, `describeNode`, `resolveNode`, `enable`, `documentUpdated` | JS: `getBoundingClientRect`, `elementFromPoint`, a node-id ↔ `WeakRef` map in the isolated world; `documentUpdated` from navigation | full |
| `Accessibility.getFullAXTree` | JS accessibility tree (roles + accessible names, `dom-accessibility-api`, MIT) returned in the same `AxNode` shape; passwords marked protected | full, close match |
| `Input.dispatchMouseEvent`, `dispatchKeyEvent`, `insertText` | view responder `NSEvent`s; hover `_simulateMouseMove:`; drag with the swizzle; Cmd shortcuts → `selectAll:`/`copy:`/`paste:`/`cut:`/`undo:`; IME via `setMarkedText`/`insertText` | full |
| `Input.dispatchDragEvent` | private drag call if B1 proves it, else JS `DragEvent` + `DataTransfer` (untrusted) | partial |
| `Page.captureScreenshot`, `getLayoutMetrics` | `takeSnapshotWithConfiguration:` (2–5 ms); metrics via JS | full |
| `Page.startScreencast` / `screencastFrame` / ack | snapshot timer in the helper, JPEG via ImageIO | full |
| `Page.setInterceptFileChooserDialog`, `fileChooserOpened`, `DOM.setFileInputFiles` | `WKUIDelegate runOpenPanelWithParameters:` answered with the chosen files | full |
| `Network.enable`/`disable`, `requestWillBeSent`, `responseReceived`, `getResponseBody` | main document from `WKNavigationDelegate`; `fetch`/XHR from a wrapping user script; no images/CSS/workers, no subresource headers | **gap (owner Q3)** |
| `Emulation.setDeviceMetricsOverride` / `clear…` | resize the view inside its window | full |
| `Emulation.setEmulatedMedia` | colour scheme via the view's `NSAppearance`; reduced motion: none | partial |
| dialogs (engine, not CDP) | `WKUIDelegate` alert/confirm/prompt | full |
| downloads (`downloads.rs`) | `WKDownload` | full |

## 3. The helper process

**Binary and bundle.** New bin `tjommie-browser-helper` in `desktop-host` (`src/bin/tjommie-browser-helper.rs`; on
non-macOS `main` prints "macOS only" and exits 2). Bundled as `Contents/Helpers/Tjommie Browser.app` with
`LSUIElement = 1` (no Dock icon, no flash), bundle id `<app id>.browser` from `identity.rs`, signed ad hoc before the
outer app. Its own bundle id gives WebKit its own store root, apart from Tjommie's media viewer (M3.6). From source,
the desktop runs `target/debug/tjommie-browser-helper` or the path in `TJOMMIE_BROWSER_HELPER_EXE` (like
`TJOMMIE_DAEMON_EXE`) and the helper sets the accessory policy itself.

**Launch and lifetime.**
- Started lazily by the desktop on the first bot browser open, through `spawn::command` (the one allowed
  `Command::new`). A `socketpair(AF_UNIX, SOCK_STREAM)` end is passed as fd 3 (same pattern SP7 planned for Chrome's
  pipe); no socket file, no port, nothing another process can reach.
- One helper per desktop process. It exits when fd 3 reaches EOF (desktop gone) and also watches the parent pid
  (`kqueue NOTE_EXIT`). On quit the desktop sends `Shutdown`, waits 3 s, then kills. With no pages for 10 min the
  desktop shuts it down (saves the ~50 MB of shared WebKit helpers).

**IPC.** Frames: `u32` length (LE) + `u8` kind + body; max 16 MB. Control bodies are serde JSON of typed Rust enums
(shared module `browser/webkit/wire.rs`, built for macOS only, unit-tested); bulk bodies (JPEG, gzipped rrweb batches)
are raw bytes after a small JSON header. Requests carry ids; events are one-way. Kinds:

| Direction | Messages |
|---|---|
| desktop → helper | `Hello`, `OpenPage{page, bot, store, viewport}`, `ClosePage`, `SetNeed{shown/streaming/tool/none}`, `Cdp{page, method, params}`, `Ui{page, NativeBrowserUiCommand}`, `Input{page, input}`, `Snapshot{page, rect?, width}`, `Regions{page, rate}`, `Resource{page, url}`, `ClearStore{store}`, `Shutdown` |
| helper → desktop | `HelloReply{wire_version, helper_version, macos, spi}`, `Reply{id, result}`, `CdpEvent`, `Recorder{page, frame, seq, gz_bytes}`, `RegionFrame`, `Frame` (picture stream), `Dialog`, `FileChooser`, `Download`, `Navigated`, `PageCrashed{page}`, `Stats{pids, footprint}` |

**Start-up SPI check** (helper, before any page, ~0.5 s, result in `HelloReply.spi`):

| Check | How | Needed for |
|---|---|---|
| `occlusion` | `respondsToSelector:` `_setWindowOcclusionDetectionEnabled:`, then a probe page in a covered invisible window: rAF ≥ 50 over 300 ms | full speed |
| `hover` | `_simulateMouseMove:` exists, and a probe `:hover` matches | hover |
| `buttons` | `+[NSEvent pressedMouseButtons]` swizzle installs and restores | drag on `buttons`-checking pages |
| `drag` | the private drag call B1 picks, probe `drop` fires | native HTML5 drag and drop |
| `stores` | `dataStoreForIdentifier:` + `fetchAllDataStoreIdentifiers` | always true on macOS 15 |

**Engine switch** (`browser/engine_select.rs`, desktop, once per app run, never per bot, so stores do not split):
`occlusion` and `hover` pass → WebKit. Otherwise → Chrome if installed (B4). Otherwise → WebKit degraded (pages slow
when not shown, no hover) with a one-line notice in the panel (owner Q2). `TJOMMIE_BROWSER_ENGINE=webkit|chrome` forces
one, for development and Duet. The choice and the SPI results go into the desktop log.

**Window placement per need** (the Mac rows of `lifecycle.rs`'s table): `tool` or `streaming` or `shown` → on-screen
invisible window (alpha 0, ignores mouse, `sharingType none`, occlusion off, level below normal, collection
`CanJoinAllSpaces | Stationary | IgnoresCycle`), recomputed on `NSApplicationDidChangeScreenParametersNotification`;
`none` → ordered out (WebKit throttles it, which is what an idle agent should cost). The agent window class answers
`canBecomeKeyWindow` true and is made key inside the helper only; the helper never calls `activate`.

**Stores.** `browser/webkit/stores.rs`: bot id → UUID in `browser-stores.json` in the app data folder (the Mac sibling
of `profiles.rs`). Deleting a bot: `removeDataOfTypes:allWebsiteDataTypes modifiedSince:distantPast` on its store, then
the UUID is marked dead. At helper launch, before any view: `fetchAllDataStoreIdentifiers`, remove every UUID not live.

**Crash recovery.**
- One page's WebContent dies (`webViewWebContentProcessDidTerminate:`): the helper reloads that page; the running tool
  call gets "the page crashed and was reloaded"; streams send a fresh frame / fresh DOM snapshot.
- The helper dies: the desktop ends every stream (`StreamEnd::Failed`), fails in-flight tool calls with "browser
  restarted, try again", relaunches with backoff 1/2/4 s, and reopens each bot's tabs at their last URLs (kept in the
  desktop). Cookies survive in the stores. Three crashes within 60 s: stop, show an error in the panel, no auto-retry.
- Stray WebContent processes (r3 saw 30): B1 measures them. If closing a page does not free its process, the desktop
  recycles the helper when no tool is running and strays exceed 8 (a restart frees them all).

## 4. Slices

Tests: Rust tests run on macOS CI (`mac-dev.yml`, `cargo test --workspace` in `tjommie-rs`) only, never on the Linux
home lab. Tests that need a window server and a real WKWebView are `#[ignore]` unless `TJOMMIE_WEBKIT_IT=1`, which a
dedicated `mac-dev.yml` job sets. TypeScript: vitest. Each user-visible slice adds its `CHANGELOG.md` `## Unreleased`
line. New third-party code: licence recorded in the slice's PR and in the notices.

### B1 — WebKit helper and the Mac engine core

Goal: an agent opens a page in the helper, navigates, evaluates, clicks, types, hovers, drags and takes a screenshot,
at full speed while nothing is shown, and closing it leaves no process behind.

Files:
- New `desktop-host/src/bin/tjommie-browser-helper.rs`; new `desktop-host/src/browser/webkit/{mod,wire,helper_main,
  window,page,input,shim,spi,stores}.rs` (helper side, all `cfg(target_os = "macos")`).
- New `desktop-host/src/browser/webkit/client.rs` (desktop side: spawn, fd 3, request ids, event pump into the UI thread
  like `host.rs`'s `JobQueue`).
- New `desktop-host/src/browser/engine/mac.rs` (the public shape of `unsupported.rs`, real); `engine.rs` and
  `browser/mod.rs` cfg lines so macOS takes `mac.rs` and Linux keeps `unsupported.rs`. No Windows line changes.
- `desktop-host/Cargo.toml`: `objc2-web-kit` 0.3.x (Zlib/Apache-2.0/MIT, already vetted in SP7b) and the needed
  `objc2-app-kit` features as macOS-only dependencies; `[[bin]]` entry.
- `desktop-host/src/spawn.rs` unchanged (reused).

Interfaces:
```rust
// browser/engine/mac.rs
enum Backend { WebKit(Rc<webkit::Client>), Chrome(Rc<chrome::Pipe>) }   // Chrome arrives in B4
impl TabHandle {
    pub async fn call(&self, method: &str, params: &str) -> Result<String, ComError>; // same signature as Windows
    pub async fn cdp<M: cdp::Method>(&self, params: &M::Params) -> Result<M::Reply, cdp::CdpError>;
}
// browser/webkit/shim.rs (helper)
trait ShimMethod { const NAME: &'static str; fn run(page: &Page, params: &str) -> LocalBoxFuture<'_, Result<String, ShimError>>; }
```
B1 shim methods: `Runtime.evaluate`/`callFunctionOn`/`releaseObjectGroup`, `Runtime.addBinding`,
`Page.addScriptToEvaluateOnNewDocument`, `Input.*`, `Page.captureScreenshot`, `Page.getLayoutMetrics`, navigation and
history (`Ui` commands). Anything else answers `CdpError::Call("not supported on this Mac yet")`.

Acceptance:
- `HelloReply.spi` all true on macOS 27; forcing a missing selector (test hook) flips the engine choice.
- A busy page (rAF counter) in a tool-need window keeps rAF ≥ 50 and 10 ms timers ≥ 75/s while Tjommie is frontmost
  and covers it.
- Click, type, IME, Cmd+A/C/V (as selectors), hover (`:hover` matches, trusted `mouseover`), pointer drag with
  `buttons == 1` on a fixture page, all `isTrusted`.
- Tjommie keeps keyboard focus (its text field still receives typing) while an agent window is key in the helper.
- **Process check:** open and close 20 pages; 10 s later no WebContent pid of a closed page is alive (pids from
  `_webProcessIdentifier`). If this fails, the recycle rule in §3 is implemented in B1 and the test checks it instead.
- Private drag call: verdict recorded in the PR (adopted or not), with the probe result.
- Killing the helper (`kill -9`) during a tool call: the call fails cleanly, the helper is back within 5 s, the page is
  at its last URL and still logged in (cookie fixture).

Tests: `wire.rs` round-trip and size-limit units; `stores.rs` (UUID map, dead-store list) units; integration
(`TJOMMIE_WEBKIT_IT`) for open/evaluate/click/type/hover/drag/snapshot, the process check, the crash check.

Duet (Mac): the focus check while typing in Tjommie; hover on a real site menu; Activity Monitor count of
`com.apple.WebKit.WebContent` after closing 5 agents; the helper never shows in the Dock or Cmd+Tab.

### B2 — Agent tools on WebKit

Goal: all 26 browser tools work on the Mac through the shim, with the gaps of §2 answered clearly.

Files: helper `browser/webkit/shim/{dom,ax,network,console,files,dialog,download,emulate,dnd}.rs` (split of `shim.rs`);
a page-world/isolated-world script bundle `desktop-host/src/browser/webkit/scripts/` (built JS checked in, with its
source and a `package.json` under `tjommie-rs/tools/webkit-scripts/`); `tools/files.rs` and `tools/reply.rs` macOS
paths (the original B2's Mac versions: no 8.3 names, no device names, POSIX checks); `engine/mac.rs` vault fill
(credentials cross the socket only inside a private interaction, never logged).

Acceptance:
- `desktop-host/tests/browser_tools.rs`, `browser_input.rs`, `browser_navigate.rs`, `browser_prompts.rs` run on macOS
  against the helper (gated) and pass, except cases marked as known gaps (network bodies of subresources,
  reduced-motion emulation, `terminateExecution`), each skipped with a reason in the test.
- `browser_snapshot` on the form fixture gives the same roles and names as on Windows (fixture comparison), passwords
  never in the output.
- File upload, dialogs, select (type-ahead), find, tabs from `window.open`, downloads into the bot's folder.
- HTML5 drag and drop: fixture drop happens (native if B1 adopted the private call, else script).

Tests: unit tests for the JS-to-`AxNode` mapping and the network log shape (Rust side); vitest for the script bundle
(jsdom) where it has logic (handle table, accessible names via `dom-accessibility-api`).

Duet: one real end-to-end agent run: "open a news site, search, open an article, fill a contact form (do not submit)";
record tool timings and any error text.

### B3 — The Mac desktop panel (live page)

Goal: the person sees the agent's live page inside Tjommie's Browser panel, as on Windows, and can take over.

**B3-0 spike first (1 day, wave 1, lane 4 before the B4 pipe):** a throwaway helper exports one WKWebView through
`+[CAContext contextWithCGSConnection:options:]` (or `remoteContextWithOptions:`), a plain AppKit host app shows it
with `CALayerHost.contextId`. Go if, on the Duet Mac: the page is live while it scrolls and plays video, it still runs
at full speed with its own helper window at alpha 0, it follows a window resize and a Retina/non-Retina display move,
and it survives the host window going full screen and changing Space. No-go → stop and ask the owner (the other
choice is a helper window that tracks the panel's rectangle: lag and z-order problems, the reason it was not picked).

Files: `desktop/src/ui/browser/local.rs` (macOS branch: a `LayerHostView` NSView added to the GPUI window's content
view, kept at the panel's rectangle on every layout, hidden when the panel is hidden or covered by a GPUI overlay),
`desktop/src/ui/browser/mac_layer_host.rs` (new: `CALayerHost` + input capture; mouse, wheel, keys and committed text
sent as `Actor::Person` input through the engine; cursor changes come back from the helper),
`desktop/src/ui/browser/panel.rs` ("Open in window" button on macOS), helper `webkit/layer.rs` (new: one `CAContext`
per page, context id in a `LayerContext{page, context_id}` message, re-sent after a WebContent crash or a resize) and
`webkit/window.rs` (show mode for "Open in window": alpha 1, normal level, accepts mouse, helper activated for this
window only; back to invisible when closed). The view's size and backing scale go to the helper so the page lays out
at the panel's size.

Behaviour: panel shown → Tjommie hosts the page's layer; panel hidden → the host view is removed and the page keeps
running in the helper at full speed. The person's mouse, wheel and keys reach the page (hover via the SPI). Input
methods (marked text) are not forwarded in 0.9.0: committed text only; "Open in window" is the way to type with an
input method. GPUI popovers that overlap the panel hide the host view while open (a native view always draws above
GPUI content). A private interaction (vault fill) hides the page exactly as on Windows.

Acceptance: the page in the panel is live (video plays smoothly, scrolling follows the trackpad); typing in the panel
reaches the page with no lost keys; panel resize re-lays the page out within one frame; "Open in window" and back
keeps the page state; the agent and the person cannot both drive (existing control rules); with no SPI (degraded or
Chrome engine) the panel falls back to the picture stream (`Page.startScreencast`, as `remote.rs` draws it).

Tests: `desktop/src/ui/browser/panel_tests.rs` additions that build on all platforms only where they are pure (no new
Windows code paths); the rest gated macOS.

Duet: watch an agent work in the panel for 2 minutes with a video page and a scrolling page; resize the panel; move
the window to another display and to full screen; take over in the panel and type; log in to a test site in "Open in
window", hand back.

### B4 — Chrome backup engine

Goal: when the SPI check fails and Chrome is installed, the same tools and panel run on Chrome.

Files: new `desktop-host/src/browser/chrome/{pipe,launch}.rs` (macOS): `--remote-debugging-pipe` on fd 3/4,
NUL-delimited JSON, a reader thread, flattened sessions (SP7 §7); one `--user-data-dir` per bot under
`app_dirs/browser-profiles/<bot>` (Chrome 136+ rule), SP7's flags, stale `SingletonLock` pid killed on start,
`Browser.close` then kill the process group after 5 s. New `browser/engine_select.rs`. Finds
`/Applications/Google Chrome.app` and `~/Applications/…`; no download (owner Q2).

Acceptance: with `TJOMMIE_BROWSER_ENGINE=chrome` the B2 tool tests pass on Chrome (CDP is native, so no gaps); closing
the agent leaves no Chrome process (3 s); the panel shows `Page.startScreencast` frames.

Tests: pipe framing units; engine choice table units (SPI result × Chrome found × override); gated integration on the
macOS runner (it has Chrome).

Duet: force Chrome, run the B2 end-to-end task; Activity Monitor after closing.

### B5 — Phone page mirror (rrweb)

Three lanes, one protocol. The protocol lands first (B5b day 1–2) so the others build against it.

**B5a — recorder in the helper.**
Files: helper `webkit/recorder.rs`; the rrweb record build (2.4.0, MIT) in `webkit/scripts/`, injected as a
`WKUserScript` at document start, page world, all frames; batches every 50–100 ms posted to a page-world handler; the
helper validates every batch (size ≤ 1 MB, JSON shape, frame from `WKFrameInfo`) as untrusted. Masking in the page
before an event is built (password, one-time-code, card fields, `data-tj-mask`). Per-frame snapshots on join and on
request (SP8 bug 3). Trusted Types retry without canvas recording (bug 6). `useVirtualDom: false`, `sampling.input`
off, trailing scroll anchor (bugs 1, 2, 4). `/res`: the helper fetches subresources with `NSURLSession` using the
store's cookies (`WKHTTPCookieStore getAllCookies`), the page's User-Agent and Referer, only for URLs the recorded
events referenced; content type preserved (bug 8); protocol-relative URLs fixed (bug 7); a small LRU by URL.

**B5b — daemon DOM lane and protocol** (`cfg(target_os = "macos")` in the daemon).
Files: `daemon/src/browser_stream.rs` (second lane per bot: latest full snapshot + deltas after it; a joining or lagging
watcher gets snapshot + tail; a watcher more than 4 MB or 2,000 events behind is reset with a fresh snapshot; never an
unbounded queue), `daemon/src/native_browser_broker.rs` (desktop posts DOM batches and region frames; `/res` relay with
the referenced-URL allow-list), `daemon/src/native_browser_handlers.rs`; `protocol/src/browser.rs` and
`protocol/src/native_browser.rs` new types in macOS-gated modules; `packages/protocol/src/browser.ts` (additive):
`browser.stream` gets `kind: "frames" | "dom"`; events `browser.domEvent {botId, streamId, seq, events}` and
`browser.regionFrame`; method `browser.domSnapshot`, `browser.resource`; `BrowserInput` gains
`{kind:"tap", nodeId, fx, fy}`, `{kind:"pointer", nodeId, phase, fx, fy}`, `{kind:"scroll", nodeId?, frac?, x, y, seq}`;
`protocol/tests/typescript/browser.rs` updated. A private interaction ends the DOM lane like the picture lane.

**B5c — phone UI.**
Files: new `packages/ui/lib/dom-session.ts` (+ test): the rrweb Replayer (`liveMode`, `useVirtualDom: false`,
`UNSAFE_replayCanvas: false`), ordering by `seq`, resync on gaps, a fresh Replayer at each snapshot (memory), scroll
ownership by `seq`, local echo for typing, fallback to frames on recorder error or snapshot > 8 MB raw.
`packages/ui/components/chat/browser-panel.tsx`: `Viewport` renders the replica `<iframe sandbox="allow-same-origin">`
under the SP8 CSP (no `allow-scripts`, `form-action 'none'`), node taps, the reflow/desktop toggle, the region overlay
layer (B6). The rrweb replay build ships in the phone app; `packages/mobile` third-party notices updated (#100's list).

Acceptance (B5 as a whole): SP8's site table reproduced on a real phone against the Mac: form, SPA, cross-origin iframe,
password (never on the wire), Wikipedia, GitHub, MDN, DuckDuckGo pass; tap → change shown ≈ RTT + 30 ms on LAN;
0 requests from the phone outside the daemon; one POST per submit; an old daemon or a Windows PC → pictures, unchanged.

Tests: daemon lane units (snapshot + tail, reset, limits, private end) on macOS CI; vitest for `dom-session.ts`
(ordering, resync, scroll ownership, typing echo) with recorded event fixtures from SP8; protocol schema tests.

Duet: iPhone and Android phone on the same LAN and on mobile data: scroll, pinch, fling sync, typing with IME, the
layout toggle, on four sites. Record latency and any wrong layout.

### B6 — Picture fallback for regions rrweb cannot copy

See §5. Files: helper `webkit/regions.rs` (capture, crop, encode), the region scanner in the recorder bundle, daemon
`browser_stream.rs` region lane, `packages/ui/lib/dom-session.ts` + `browser-panel.tsx` overlay.

Acceptance: SP8's canvas fixture, a WebGL map and a YouTube watch page: the region shows live on the phone in place,
the rest stays DOM; tapping and dragging on the map pans it on the Mac; a static canvas sends no frames; a password
field over a region never appears in a frame.

Duet: the three pages above on a phone; record frame rate, bytes/s from the daemon log.

### B7 — Real-device and hardening pass

Stylesheet cache by hash on the phone (SP8: halves big snapshots), leaf-block scroll anchors, replayer memory over a
30-min session, `/res` range requests for file video, large-DOM limits. Acceptance: YouTube snapshot builds on a
mid-range Android in < 1.5 s; 30-min session memory flat. Duet: the 30-min soak on both phones.

### CI-10 — packaging (devOps)

`installer/macos/bundle-app.sh --browser-helper <binary>` (nested `Contents/Helpers/Tjommie Browser.app`, Info.plist
with `LSUIElement`, signed inside-out), `smoke-bundle.sh` checks it (`codesign --verify --deep --strict`),
`scripts/workflows.test.ts` pins the new names, `rust-dev.yml`/`mac-dev.yml`/`release.yml` build the bin, the gated
`TJOMMIE_WEBKIT_IT` job, `scripts/make-third-party-notices.ts --mac` adds rrweb, `dom-accessibility-api`,
`objc2-web-kit`. Duet: the dev build from Drive opens a browser on a clean user account (no Dock icon, no prompts).

## 5. Picture fallback design (B6)

**Detect** (in the recorder bundle, page world, every frame): a region is a `<canvas>` (2D or WebGL) or `<video>`
(any; `/res` serves no ranges and MSE/`blob:` cannot be proxied), `<embed>`/`<object>`, an `<iframe>` whose recorder
never said hello within 1 s, or an element marked `data-tj-picture`. Visible area ≥ 32×32 CSS px. Each is keyed by its
rrweb node id (`record.mirror.getId`) and tracked with `IntersectionObserver` + `ResizeObserver`; changes post
`{regionId, nodeId, kind, rect}` (viewport CSS px) at most every 100 ms. The whole page is one region when the recorder
fails, Trusted Types blocks it, or the snapshot exceeds 8 MB raw (then the classic picture stream with today's
`mouse`/`wheel` input).

**Capture** (helper, only while a phone watches in DOM mode and the region is in view): one viewport
`takeSnapshotWithConfiguration:` per tick (2–5 ms, `afterScreenUpdates` off), cropped per region with
`CGImageCreateWithImageInRect`. A cheap hash of a 32×32 downsample skips unchanged regions (no bytes for a static
chart). Masked fields (the recorder reports their rects) that overlap a region are painted out before encoding.

**Encode:** JPEG via ImageIO, quality 0.7. Size: region width × the phone's scale × min(DPR, 2), long side ≤ 1280 px,
frame ≤ 300 KB (quality steps down to 0.5, then the size halves).

**Rate:** canvas 5 fps, video 10 fps, raised to 15 fps for 2 s after the phone touches that region; budget 1.5 MB/s
per watcher across regions (largest-area regions keep their rate, others slow down). Per region at most 2 unacked
frames and newest wins, the rule `browser_stream.rs` already uses.

**Send:** `RegionFrame{botId, regionId, nodeId, seq, rect, width, height, jpeg}` helper → desktop → `/browser-host`
post → daemon region lane → `browser.regionFrame` to DOM-mode watchers; ack with `browser.streamAck{regionId, seq}`.
Region removal is a frame with no picture.

**Place** (phone): an overlay layer outside the sandboxed iframe, one `<img>` per region, positioned each animation
frame from the replica node's box (`replayer.getMirror().getNode(nodeId).getBoundingClientRect()` plus the iframe offset
and zoom). In desktop layout the box matches; in reflow the picture is fitted (`object-fit: contain`) to the replica
box. Pinch and scroll stay local; the overlay follows.

**Input back:** a tap on a picture → `{kind:"tap", nodeId, fx, fy}` (fraction of the image); a drag →
`{kind:"pointer", nodeId, phase, fx, fy}`; two-finger scroll → `{kind:"scroll", nodeId, x, y, seq}`. The helper asks the
recorder for the node's current rect, computes the point, and sends real `NSEvent`s through the view (drag with the
swizzle, wheel as a scroll-wheel event). Typing goes the normal text path. The daemon refuses node ids that are not
current regions or replica nodes.

## 6. Dependency order and lanes

```text
B1 ─┬─ B2 ──────────────┐
    ├─ B3               ├─ B7
    ├─ B5a ─┬─ B6 ──────┘
    └─ CI-10│
B5b(protocol first) ─┤
B5c ─────────────────┘
B4 pipe (independent) ── B4 select (needs B1 Hello)
```

| Wave | Lane 1 | Lane 2 | Lane 3 | Lane 4 |
|---|---|---|---|---|
| 1 | B1 helper + engine core | B5b protocol, then daemon lane | B5c phone UI (against SP8 fixtures) | B3-0 layer-host spike, then B4 Chrome pipe + launch |
| 2 | B2 tools | B5a recorder + `/res` | B3 Mac panel | CI-10 packaging, then B4 engine select |
| 3 | B6 regions (helper + daemon) | B6 phone overlay | B7 hardening | — |

Owner gates between waves: a Duet run on the wave's branch; merge to `dev` only by the owner.

## 7. Effort (one engineer-day units)

| Slice | Low | Likely | High |
|---|---|---|---|
| B1 helper + engine core | 6 | 9 | 14 |
| B2 tools on WebKit | 7 | 10 | 15 |
| B3 Mac panel, live page (incl. 1-day spike) | 7 | 10 | 15 |
| B4 Chrome backup | 4 | 6 | 9 |
| B5a recorder + `/res` | 4 | 5 | 7 |
| B5b daemon lane + protocol | 4 | 5 | 7 |
| B5c phone UI | 5 | 6 | 9 |
| B6 picture regions | 3 | 5 | 7 |
| B7 hardening | 3 | 4 | 6 |
| CI-10 packaging | 1 | 2 | 3 |
| **Total** | **44** | **62** | **92** |

Critical path B1 → B5a → B6 → B7: about 23 likely days; with four lanes, **5–6 weeks** calendar including Duet rounds.

## 8. Risks

| Risk | Impact | Mitigation |
|---|---|---|
| A macOS update removes or changes `_setWindowOcclusionDetectionEnabled:` or `_simulateMouseMove:` | background agents slow, no hover | start-up check with a probe page, Chrome fallback, degraded WebKit notice |
| Closed pages keep their WebContent processes (r3: 30 strays) | memory grows | B1 measures; recycle the helper when idle |
| A key window in an inactive helper steals keys or focus from Tjommie | typing lost | B1 acceptance + Duet; helper never activates outside "Open in window" |
| Busy pages are expensive (3 busy WebKit agents ≈ 1 GB) | memory, battery | `none` need orders idle pages out; shown/streaming only when watched |
| `/res` refetches resources (a second request the site sees; rate limits, one-time URLs) | broken images on some sites | LRU cache; refuse unreferenced URLs; region picture as fallback |
| Network tools are script-level on WebKit | weaker debugging for agents | documented gap; Chrome engine has it (owner Q3) |
| Hostile pages call the recorder handler | fake events | batches validated as untrusted; never turned into input; tools in an isolated world |
| rrweb on real phones (touch in a sandboxed iframe on iOS WKWebView / Android WebView, big snapshots) | janky phone view | B5c Duet early; B7 stylesheet cache; per-page picture fallback |
| Nested helper app and ad-hoc signing (new TCC prompts for Downloads/Documents under the helper's id) | extra prompts | downloads into the bot's folder only; CI-10 Duet on a clean account |
| Remote layer hosting (`CAContext`/`CALayerHost`, private) breaks or misbehaves (full screen, Spaces, display moves) | no live page in the panel | B3-0 spike in wave 1; picture stream as the fallback in the panel; Chrome has relied on it for years |
| Windows changes by accident | Windows regressions | all new Rust under `cfg(target_os = "macos")`; Windows CI unchanged; review checks `git diff` for un-gated lines |

## 9. Owner decisions (2026-12-17)

1. **Mac panel view: the live page inside the panel**, like Windows (not pictures). Built with remote layer hosting
   (§1, B3); B3-0 spike in wave 1 decides go/no-go. "Open in window" stays as an escape hatch.
2. **No private calls and no Chrome installed: degraded WebKit with a notice.** No Chrome download in 0.9.0.
3. **Network tools on WebKit: the gap is accepted for 0.9.0** (main document and `fetch`/XHR only). Full network
   inspection stays available with `TJOMMIE_BROWSER_ENGINE=chrome`.
