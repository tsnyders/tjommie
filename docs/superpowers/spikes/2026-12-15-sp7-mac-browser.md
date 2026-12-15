# SP7 — the agent browser on the Mac (0.9.0, plan S4)

Question: can an agent on the Mac drive a real Chrome that the user watches, and takes over, inside the app?

Status: **proven on Linux, Mac run pending.** The CDP side was measured with a throwaway probe outside the repo
(Rust, tokio-tungstenite, Chrome for Testing 151 on Linux). The GPUI side is the example
`tjommie-rs/crates/desktop/examples/sp7_browser.rs` on branch `mac/sp7-browser-spike` (macOS only, compiled by
mac-dev.yml, not for merging). The Mac numbers come from one Claude Duet run of that example.

## 1. Launch and the Chrome 136+ profile rule

Flags the spike uses:

```
--user-data-dir=<one folder per agent>   (required: see below)
--remote-debugging-pipe                  (recommended; or --remote-debugging-port=0)
--no-first-run --no-default-browser-check
--disable-background-timer-throttling --disable-backgrounding-occluded-windows --disable-renderer-backgrounding
--window-size=1280,800
```

- Since Chrome 136, branded Chrome ignores `--remote-debugging-port`/`-pipe` with the default profile folder. One
  folder per agent (plan B2) already satisfies this; the user's own Chrome profile is never used. Chrome for Testing
  151 still allows the default folder (checked on Linux), so CfT does not tell us how branded Chrome behaves:
  the Duet run checks branded Chrome on the Mac.
- Linux: DevToolsActivePort after 110–135 ms, connected and attached after 240–300 ms.

## 2. Screencast into a panel

Linux, 1280×657 CSS px, dpr 1, full-page canvas animation (worst case), software GL:

| | headless | headful (Xvfb) |
|---|---|---|
| frames | 60.2 fps | 60.2 fps |
| JPEG q60 | ~11 KiB/frame | ~11 KiB/frame |
| Chrome CPU | ~98% of one core | ~102% of one core |
| client CPU (no decode) | 1.8% | 1.6% |
| key → next frame | median 12.7 ms, p95 14.5 ms | median 12.9 ms, p95 13.4 ms |
| click → next frame | median 12.7 ms, p95 14.5 ms | median 12.6 ms, p95 13.6 ms |

- Chrome sends a frame only after the previous one is acknowledged, so the viewer paces the stream (same as the
  remote panel today).
- **Waits on the Mac:** JPEG decode plus GPUI paint (the example measures input → painted frame), Chrome's CPU with
  GPU compositing, and frame size at dpr 2 (a 1100×700 panel is 2200×1400 device px, still inside `SCREENCAST`'s
  2560×1600).

## 3. Input, focus, IME and shortcuts

- Mouse and keys go through `Input.dispatchMouseEvent`/`dispatchKeyEvent`; `keys::key_event` builds the key events
  as is. Clicking a page button moves the page's focus to it, as in a normal browser.
- IME: `Input.imeSetComposition` shows the composition ("にほ"), `Input.insertText` commits it ("日本"). In GPUI the
  panel implements `EntityInputHandler`: macOS hands printable keys to the IME first when one is active, so marked
  text becomes `imeSetComposition` and committed text `insertText`.
- Shortcuts: a synthetic Cmd+key does nothing on its own on macOS, so the key event must name the editing command
  (`commands: ["selectAll"|"copy"|"paste"|"cut"|"undo"|"redo"]`). With it, Meta+A selects and Meta+C then Meta+V
  round-trips through the clipboard ("hello worldhello world"). `DispatchKeyParams` has no `commands` field yet.
- **Waits on the Mac:** typed text arriving once (not twice), a Japanese IME session, Cmd+A/C/V/X/Z, and whether the
  app's Edit menu takes Cmd+C/V before the panel does (the example has no menu; the real app does).

## 4. Pop out to Chrome

The agent's Chrome is a normal, headful Chrome kept minimized. Pop out: clear the device-metrics override,
`Browser.setWindowBounds` to normal, `Target.activateTarget` and `Page.bringToFront`. Back to panel: minimize and set
the override again. The stream keeps running while popped out, so the panel mirrors what the user does in Chrome.

- Linux: minimized, normal and off-screen windows all keep 60 fps with the three backgrounding flags.
- **Waits on the Mac:** that a minimized (and an occluded) window keeps streaming, that Chrome comes to the front, and
  that login and cookies made in the popped-out window are there back in the panel (same profile, so they should be).
- Headless would be lighter but cannot pop out; it stays as the fallback for agents with no user watching.

## 5. Shutdown

- `Browser.close`: the main process exits in ~365 ms with status 0; 15 processes before, 0 after.
- **The app crashing or being force-quit:** with `--remote-debugging-port`, all 12 Chrome processes stay alive. With
  `--remote-debugging-pipe`, Chrome sees the pipe close and all 12 exit within 3 s. Pipe mode also opens no TCP port
  any local process could connect to.
- Leftovers from an earlier crash: on start, read the profile's `SingletonLock` (a symlink naming `host-pid`) and kill
  that pid if it is still Chrome.

## 6. Reuse

| Piece | Reuse |
|---|---|
| `desktop-host/src/browser/cdp.rs` typed `Method`s and params | As is. The example sends them over its own transport. Add `commands: Vec<String>` (skipped when empty) to `DispatchKeyParams`. |
| `browser/keys.rs` `key_event`, `modifier_bit` | As is. |
| `browser/stream.rs` `SCREENCAST`, `ScreencastFrame`, `validate`, `Throttle`, `Newest`, ack | As is. |
| `browser/engine/{stream,input,events,commands}.rs` | Rewire: they call `cdp::call(&tab.webview, …)` and subscribe to events through COM (`events.rs`). |
| `desktop/src/ui/browser/stream.rs` `RemotePicture` | As is: the example draws with it. |
| `desktop/src/ui/browser/remote.rs` | Frame plumbing only. **The remote panel forwards no input today**: `BrowserSession::input` exists in the model but no UI calls it. B3's mouse, key and IME forwarding is new UI work, and the remote panel can use it as well. |

## 7. Proposed revision of plan S4 B1–B3

**B1 — CDP transport (risk: medium).**
- `desktop-host/src/browser/cdp.rs`: `trait CdpTransport { async fn call(&self, method, params: Value, session) -> Result<Value>; fn events(&self) -> Receiver<CdpEvent>; }`. `call::<M>` becomes generic over it. WebView2 implements it through `com::call_devtools`/`subscribe_devtools` (cfg windows).
- New `browser/cdp_pipe.rs` (cfg unix): `--remote-debugging-pipe`, fd 3/4, NUL-delimited JSON, a reader thread, flattened sessions (`sessionId` per command). WebSocket only as a debug fallback.
- `DispatchKeyParams.commands`.
- `engine/{stream,input,events,commands}.rs` take `&dyn CdpTransport` instead of a webview; accelerators and move-focus stay Windows-only.
- Risk: the engine's threading assumes the UI thread (COM). The pipe transport is `Send`, so the macOS engine can live on a tokio task instead.

**B2 — Chrome management (risk: medium).**
- `browser/chromium.rs`: find `/Applications/Google Chrome.app` (then `~/Applications`), else offer the pinned Chrome for Testing download (hash in `installer/tool-hashes.json`).
- Profile `app_dirs/browser-profiles/<bot>`; the flags in §1; kill a stale `SingletonLock` pid on start; `Browser.close` then wait up to 5 s, then kill the process group.
- Window: headful, minimized, positioned off-screen when restored by the system.
- Risks: branded Chrome updates itself under us (pin a minimum version and check `Browser.getVersion`); a user-installed Chrome policy (`RemoteDebuggingAllowed=false`) blocks everything, so report it and offer CfT.

**B3 — panel UI (risk: high until the Mac run).**
- `desktop/src/ui/browser/local.rs` (macOS): `RemotePicture` for frames; new `ui/browser/input.rs`, shared with `remote.rs`, for mouse, wheel, key, `EntityInputHandler` (IME) and Cmd shortcuts as editing commands; the panel's size as the device-metrics override at the window's scale.
- "Open in Chrome" and "Back to the panel" buttons (§4); while popped out the panel shows the mirror and a "Taking over in Chrome" note.
- The Edit menu: when the panel has focus, Cmd+C/V/X/A/Z go to the page, not to the app.
- Risks: input-to-paint latency and CPU on older Macs; IME candidate window placement (needs the page's caret rect, e.g. from `DOM.getContentQuads` of the focused element).

## 8. Open questions for the owner

1. Pipe transport instead of the WebSocket port (no open port, no orphans after a crash)?
2. Headful Chrome kept minimized (pop-out works) as the default, headless only when no one watches?
3. Q7: an installed Chrome first, Chrome for Testing only when there is none: still the choice?
4. When the panel has focus, should Cmd+C/V/X/A/Z go to the page instead of the Edit menu?
