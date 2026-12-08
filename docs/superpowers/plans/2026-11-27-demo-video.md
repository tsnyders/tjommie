# Tjommie Demo Video Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Record the Tjommie desktop app running a scripted demo and edit it into a 16:9 and a 9:16 video of about 30 seconds.

**Architecture:** An ignored Rust test drives the e2e app on the provider fixtures daemon, starts ffmpeg on that app's own
window, plays the storyboard and writes a timeline of segments and clicks. A Node script cuts the raw take by the
timeline, adds captions, click highlights and an end card, and scans the result for private strings.

**Tech Stack:** Rust (the existing test driver), ffmpeg 8.1 (`gfxcapture`), PowerShell 7, Node with TypeScript, vitest.

**Spec:** `docs/superpowers/specs/2026-11-27-demo-video-design.md`

## Global Constraints

- Capture only the demo app's window, by the window handle of **its own process id**. Never select by exe name or title
  (an installed Tjommie with real chats could match). Never `ddagrab`, `gdigrab` or `monitor_idx`. `capture_cursor=0`,
  no audio.
- The demo run has `USERNAME=Demo`, and `TEMP` and `TMP` set to `C:\TjommieDemo\temp`.
- e2e identity and provider fixtures daemon only. No installer is built or run.
- Nothing recorded shows Settings or the routine editor. Setup that needs the editor happens before recording starts.
- Agent colours avoid `amber` and `orange`: ochre means "waiting for you".
- Windows "Animation effects" is on while recording.
- No video, frame or personal string (user name, computer name, profile path) is committed. The repository is public.
- Never use `any` as a TypeScript type. Run cargo from `tjommie-rs`.
- No `CHANGELOG.md` line: nothing user-visible changes.
- Work on branch `feat/demo-video`. Commit steps run only if the owner has asked for commits, and go through the ops agent.

## Review Focus

1. The installed Tjommie, or any other window, is open or on top of the demo during a take: only the demo window is
   recorded (Task 1, step 3).
2. The test is run without the record script: it refuses before the app starts (Task 3, `demo_refuses_the_real_account`).
3. The window is minimised or capture stalls, so the video is shorter than the timeline: the edit fails (Task 4).
4. A segment runs far longer or shorter than its slot: the edit fails and names it (Task 4).
5. The privacy scan runs with nothing to search for, or the string is stored as UTF-16: it fails, or finds it (Task 4).

---

### Task 1: Prove window capture (go or no-go)

**Files:** none committed. Output under `C:\TjommieDemo\temp\spike\`.

**Interfaces:** Produces the working ffmpeg capture arguments that Task 3 uses.

- [ ] **Step 1: Confirm the demo leaves nothing behind, then build**

Read `crates/desktop-host/src/identity.rs` and `crates/daemon/src/remote_identity.rs` and confirm that the e2e
identity's saved-credential names differ from production's. (Already seen: e2e has `login_item: false` and keeps
notifications in memory.) Do not enumerate Credential Manager. Then, in `tjommie-rs`, with `$env:TJOMMIE_IDENTITY='e2e'` and `$env:CARGO_PROFILE_DEV_OPT_LEVEL='2'` (smooth animation; debug
assertions stay on, which fixtures require):

```powershell
cargo build -p daemon --bin tjommie-daemon --features provider-fixtures --locked
cargo build -p desktop --bin tjommie-desktop --features test-driver --locked
```

- [ ] **Step 2: Launch the demo app on an empty root**

```powershell
$root = 'C:\TjommieDemo\temp\spike'
New-Item -ItemType Directory -Force "$root\home","$root\fixtures" | Out-Null
'{ "version": 1, "turns": [ { "events": [ { "type": "text", "delta": "Nothing to do." }, { "type": "text_end" } ] } ] }' |
  Set-Content "$root\fixtures\default.json"
$env:TEMP = $env:TMP = 'C:\TjommieDemo\temp'; $env:USERNAME = 'Demo'
$env:TJOMMIE_HOME = "$root\home"
$env:TJOMMIE_DAEMON_EXE = (Resolve-Path 'target\debug\tjommie-daemon.exe').Path
$env:TJOMMIE_PROVIDER_FIXTURES = "$root\fixtures"
$app = Start-Process 'target\debug\tjommie-desktop.exe' -PassThru
Start-Sleep 8; $app.Refresh(); $hwnd = $app.MainWindowHandle
```

- [ ] **Step 3: Record 10 seconds with another window covering the app**

Open Notepad over the demo window, then:

```powershell
ffmpeg -y -f lavfi -i "gfxcapture=hwnd=$($hwnd):capture_cursor=0:max_framerate=30:width=-2:height=-2" `
  -vf "hwdownload,format=bgra,fps=30" -t 10 -c:v libx264 -crf 16 -pix_fmt yuv420p "$root\spike.mp4"
ffmpeg -i "$root\spike.mp4" -vf fps=1 "$root\frame-%02d.png"
Stop-Process -Id $app.Id
```

Expected: every frame shows the demo app, none is black, Notepad appears in none, the sidebar's host button reads `D`,
and the avatars' blinks play smoothly.

- [ ] **Step 4: Decide**

Pass: note the final arguments and go on. Fail: try frames of the window only (`PrintWindow`, as `common::picture` in
`tjommie-rs/crates/desktop/tests/common/mod.rs` does). If that is not smooth either, **stop and ask the owner**.

---

### Task 2: Share the screenshot test's helpers

**Files:**
- Modify: `tjommie-rs/crates/desktop/tests/common/mod.rs`
- Modify: `tjommie-rs/crates/desktop/tests/e2e_readme_shots.rs`

**Interfaces:** Produces in `common`, all `pub`, bodies moved unchanged:
`focused`, `ids_like`, `activate`, `until`, `chat_bot`, `click_until`, `open_chat`, `open`.

- [ ] **Step 1:** Move those eight functions from `e2e_readme_shots.rs` into `common/mod.rs` (it already has an identical
  private `focused`; keep one) and call them as `common::…`.
- [ ] **Step 2: Verify**

Run: `cargo test -p desktop --features test-driver --test e2e_readme_shots --locked --no-run` and
`cargo clippy -p desktop --features test-driver --tests --locked -- -D warnings`
Expected: both succeed.

- [ ] **Step 3: Commit** `test: share the desktop driver helpers`

---

### Task 3: The scripted take

**Files:**
- Create: `tjommie-rs/crates/desktop/tests/demo_video.rs` (no `e2e_` prefix, so CI's e2e filter never picks it up)
- Create: `scripts/demo-video-record.ps1`

**Interfaces:**
- Consumes: Task 1's capture arguments; Task 2's helpers; `common::{launch, tab_to, daemon_exe, QUIET}`;
  `desktop::test_driver::{Client, Predicate}`; `desktop_host::{owner_safety, shell::animation::animations_on}`.
- Produces: `tjommie-rs/target/demo-video/<wide|tall>/raw.mp4` and `timeline.json`:

```json
{ "viewport": { "width": 1600, "height": 900 },
  "marks": [ { "name": "overview", "start_ms": 0, "end_ms": 5500 } ],
  "clicks": [ { "t_ms": 8123, "x": 1203.5, "y": 641.0 } ] }
```

Mark names are `overview`, `chat`, `exchange`, `routines`. Click `x`, `y` are logical pixels in the viewport.

- [ ] **Step 1: Write the failing tests** (file starts with `#![cfg(feature = "test-driver")]`, as the other e2e files do)

```rust
#[test]
fn demo_refuses_the_real_account() {
    let profile = Path::new(r"C:\Users\someone");
    let neutral = Path::new(r"C:\TjommieDemo\temp");
    assert!(check_env("Demo", neutral, profile).is_ok());
    assert!(check_env("someone", neutral, profile).is_err());
    assert!(check_env("Demo", Path::new(r"c:\users\SOMEONE\AppData\Local\Temp"), profile).is_err());
}

#[test]
fn words_stream_one_delta_each() {
    let events = words("a b c");
    let said: String = events.iter().filter_map(|e| e["delta"].as_str()).collect();
    assert_eq!((events.len(), said.as_str()), (4, "a b c"));
    assert_eq!(events[3]["type"], "text_end");
}
```

- [ ] **Step 2:** Run `cargo test -p desktop --features test-driver --test demo_video --locked`. Expected: FAIL, the
  functions are not defined.
- [ ] **Step 3:** Implement `fn check_env(username: &str, temp: &Path, profile: &Path) -> Result<(), String>` and
  `fn words(text: &str) -> Vec<serde_json::Value>`. Run again. Expected: PASS.
- [ ] **Step 4: Write `#[test] #[ignore] fn demo_take()`**

Guards, before launching: identity is `e2e`; `check_env` on `USERNAME`, `std::env::temp_dir()`, `USERPROFILE`;
`animations_on()`; `TJOMMIE_DEMO_SIZE` is `wide` (window 1600 by 900) or `tall` (1000 by 1000).

Agents, made through the New agent screen, with `bot_form.color.<c>` and `bot_form.shape.<s>` chosen by a
`fn choose_radio(app: &mut Client, id: &str)` that asserts the node ends `toggled`:

| Agent | Colour | Shape | Setting |
|---|---|---|---|
| Quill | `green` | `blob` | Own folder |
| Atlas | `purple` | `cloud` | Always ask |
| Scout | `teal` | `droplet` | Always ask |
| Forge | `blue` | `hexagon` | Own folder, can message Scout |

Routines (copy the routine block of `e2e_readme_shots.rs`): Forge "Morning summary" weekdays 08:00, Quill "Weekly
cleanup" Fridays 16:00.

Fixture turns (`delay_ms: 60` unless stated; reply text goes through `words`):

| Agent | `expect` | Events |
|---|---|---|
| Quill | `tidy the notes` | `delay_ms: 60000`, five text deltas, so it stays Working |
| Atlas | `repository status` | text, then an `approval` for `git status`, never answered |
| Forge | `failing test` | `tool` and `tool_done` (`src/orders.rs`), text "The test fails because dates print as 11/3/26. I fixed the format.", `approval` (Bash, "Run git push", command `git push origin order-search`) with `then.once`: "Pushed. All tests pass." |
| Forge | `ask Scout` | `mcp` `message_bot` to Scout, "Is the order search change safe to merge?", then "I asked Scout to review it." |
| Scout | `safe to merge` | "I read the change. It is safe to merge: the tests pass." |
| Forge | `safe to merge` | "Scout says it is safe to merge." |

Setup ends by sending Atlas "Please check the repository status" and Quill "Please tidy the notes", then showing Agents
(one waiting, one working).

Recording: take the handle from `(Get-Process -Id {app.pid()}).MainWindowHandle`, spawn ffmpeg with
`desktop_host::spawn::command`, piped stdin, `-progress pipe:1 -stats_period 0.1`. Time zero is the first progress line
with `frame` above 0. Stop by writing `q` to stdin, wait for exit success, then drop the app.

Storyboard. Only marked spans are used, so waiting happens between marks:

| Mark | Actions inside the mark | Aim |
|---|---|---|
| `overview` | hold on Agents (7 s fits its slot with or without a hook) | 7 s |
| `chat` | open Forge, type "Fix the failing test, then push the branch" one character at a time (45 ms), click `composer.{id}.round`, wait for the card, hold 1.2 s, click `approval.*.approve`, wait for "Pushed", hold 1.5 s | 10-14 s |
| `exchange` | (before the mark: ask "Now ask Scout whether it is safe to merge" and wait for Forge's last reply) open Everyone, click Forge's `room.post.*.exchange`, hold | 5 s |
| `routines` | click `sidebar.nav.routines`, hold | 3.5 s |

Everything on camera is **clicked**, never done by key: keyboard actions do not animate (Aegis README, "Character and
rules"). Log a click's time and its node's centre only for a click that took effect, so a retry is not highlighted twice.

- [ ] **Step 5: Write `scripts/demo-video-record.ps1`**

`param([Parameter(Mandatory)][ValidateSet('wide','tall')][string]$Size)`. In `tjommie-rs`: set `TJOMMIE_IDENTITY=e2e` and
`CARGO_PROFILE_DEV_OPT_LEVEL=2`; fetch pdfium and set `TJOMMIE_PDFIUM_DLL` as `ci.yml`'s e2e job does; build the fixtures
daemon; `cargo test … --test demo_video --no-run`; **then** set `USERNAME`, `TEMP`, `TMP`, `TJOMMIE_DEMO_SIZE`; run
`cargo test -p desktop --features test-driver --test demo_video --locked -- --ignored --nocapture`.
Stop on any non-zero `$LASTEXITCODE`.

- [ ] **Step 6: Verify**

Run: `pwsh scripts/demo-video-record.ps1 -Size wide`
Expected: the test passes; `raw.mp4` is 1600 by 900 and longer than the last mark's `end_ms`; `timeline.json` has the
four marks.

- [ ] **Step 7: Commit** `test: record a scripted demo of the app`

---

### Task 4: Edit and privacy scan

**Files:**
- Create: `scripts/demo-video.ts`
- Test: `scripts/demo-video.test.ts`

**Interfaces:**
- Consumes: Task 3's `timeline.json` and `raw.mp4`.
- Produces:

```ts
export type Mark = { name: "overview" | "chat" | "exchange" | "routines"; start_ms: number; end_ms: number };
export type Click = { t_ms: number; x: number; y: number };
export type Timeline = { viewport: { width: number; height: number }; marks: Mark[]; clicks: Click[] };
export type Cut = { name: Mark["name"]; startMs: number; endMs: number; slotMs: number; speed: number; caption: string };
export function planCuts(timeline: Timeline, rawDurationMs: number, hasHook: boolean): Cut[];
export function highlightsIn(cut: Cut, clicks: Click[], offsetMs: number): Click[];
export function findLeaks(bytes: Uint8Array, needles: string[]): string[];
```

Slots: `overview` 5000 ms (8000 without a hook), `chat` 10000, `exchange` 5000, `routines` 3000. `speed` is span divided
by slot and must lie in 0.8 to 1.6. `highlightsIn` returns the cut's clicks with `t_ms` rewritten to cut-local output time.

CLI: `node scripts/demo-video.ts edit --size wide|tall --take <dir> --out <mp4> --link <text> [--hook <file>] [--offset-ms <n>]`
and `node scripts/demo-video.ts scan <files…>` (needles: `os.userInfo().username`, `os.hostname()`, `USERPROFILE`).

- [ ] **Step 1: Write the failing tests**

```ts
const timeline: Timeline = {
  viewport: { width: 1600, height: 900 },
  marks: [
    { name: "overview", start_ms: 0, end_ms: 5500 },
    { name: "chat", start_ms: 6000, end_ms: 18000 },
    { name: "exchange", start_ms: 25000, end_ms: 30000 },
    { name: "routines", start_ms: 31000, end_ms: 34500 },
  ],
  clicks: [{ t_ms: 12000, x: 10, y: 20 }],
};

it("fits each segment to its slot", () => {
  const chat = planCuts(timeline, 35000, true)[1];
  expect([chat.slotMs, chat.speed]).toEqual([10000, 1.2]);
  expect(highlightsIn(chat, timeline.clicks, 0)).toEqual([{ t_ms: 5000, x: 10, y: 20 }]);
});
it("fails when the video ends before a mark", () => {
  expect(() => planCuts(timeline, 20000, true)).toThrow(/exchange/);
});
it("fails when a segment cannot fit", () => {
  const long = { ...timeline, marks: timeline.marks.map((m) => (m.name === "chat" ? { ...m, end_ms: 24000 } : m)) };
  expect(() => planCuts(long, 35000, true)).toThrow(/chat/);
});
it("finds a name in UTF-8 and UTF-16, whatever its case", () => {
  expect(findLeaks(Buffer.from("xxSomeOnexx"), ["someone"])).toEqual(["someone"]);
  expect(findLeaks(Buffer.from("someone", "utf16le"), ["someone"])).toEqual(["someone"]);
  expect(findLeaks(Buffer.from("clean"), ["someone"])).toEqual([]);
});
it("refuses a scan with nothing to look for", () => {
  expect(() => findLeaks(Buffer.from("x"), [])).toThrow();
  expect(() => findLeaks(Buffer.from("x"), [""])).toThrow();
});
```

- [ ] **Step 2:** Run `npx vitest run scripts/demo-video.test.ts`. Expected: FAIL.
- [ ] **Step 3:** Implement the three functions. Run again. Expected: PASS.
- [ ] **Step 4:** Implement the `edit` and `scan` commands (`ffprobe` for the raw duration, one `ffmpeg` filter graph).

| | `wide` | `tall` |
|---|---|---|
| Canvas | 1920 by 1080 | 1080 by 1920 |
| App, never rescaled | 1600 by 900 at (160, 30) | 1000 by 1000 at (40, 460) |
| Caption | centred at y 1005 | centred at y 300; nothing below y 1520 |

- Background `#141412`, text `#EEEEEB`. Fonts from `tjommie-rs/design/fonts/`: `ArchivoExpandedTight-ExtraBold.ttf`
  (captions, "Tjommie"), `Archivo-Regular.ttf` (end card lines), `JetBrainsMono-Medium.ttf` (link).
- Captions: "Your PC keeps working" (hook, 3 s; without a hook, the first 3 s of `overview`), "A team of AI agents on
  your PC", "You decide what they may do", "They hand work to each other", "Work that runs on a schedule".
- End card, 4 s: "Tjommie", "Free and open source for Windows 11", "Uses your own Claude or Codex account", the `--link`.
- Click highlight: a 28 px radius `#EEEEEB` disc at 35% for 300 ms at
  (appX + x × frameWidth / viewport.width, appY + y × frameHeight / viewport.height).
- A hook is fitted inside the canvas and padded. Output is silent (`-an`), with `-map_metadata -1 -fflags +bitexact`.

- [ ] **Step 5:** Run `npx vitest run scripts` and `npm run check:no-any`. Expected: all pass.
- [ ] **Step 6: Commit** `feat(scripts): edit the demo video and scan it for private strings`

---

### Task 5: Record, check, hand over

**Files:** output only, under `tjommie-rs/target/demo-video/`.

- [ ] **Step 1:** Ask the owner to leave the PC alone for each take and to turn on Animation effects. Record `wide`, then
  `tall`. If the app lays out badly at 1000 by 1000, ask the owner.
- [ ] **Step 2:** Edit both:

```powershell
node scripts/demo-video.ts edit --size wide --take tjommie-rs/target/demo-video/wide --out tjommie-rs/target/demo-video/tjommie-16x9.mp4 --link github.com/tsnyders/tjommie/releases
node scripts/demo-video.ts edit --size tall --take tjommie-rs/target/demo-video/tall --out tjommie-rs/target/demo-video/tjommie-9x16.mp4 --link github.com/tsnyders/tjommie/releases
```

Add `--hook <file>` if the owner supplied the Hook 1 clip. If a highlight lands early or late, set `--offset-ms`.

- [ ] **Step 3: Check frames.** For each output:

```powershell
ffmpeg -i $video -vf fps=1 "$frames\second-%03d.png"
ffmpeg -i $video -vf "select='gt(scene,0.2)'" -fps_mode vfr "$frames\scene-%03d.png"
```

Look at every PNG at full size: only Tjommie and the captions; `D` on the host button; no path, computer name, email or
other app; every caption true of what is on screen.

- [ ] **Step 4: Scan.** Plant a copy first: append your user name to a copy of one output and confirm `scan` reports it.
  Then run `node scripts/demo-video.ts scan` on both videos and both raw takes. Expected: no findings.
- [ ] **Step 5:** Give the owner both files. The owner watches both before anything is posted.
