# Tjommie demo video: short design

Status: approved by the owner on 2026-11-27. Size: a small piece of work.

## Intent

A video of about 30 seconds that shows Tjommie working, for X, Instagram and TikTok, so people who already use
Claude Code or Codex download it. (The audience is an assumption the owner has not confirmed.)

## Owner's requirements

- Real recording of the app running a scripted demo.
- No other application can be seen in the video.
- None of the owner's account details appear inside the demo Tjommie.

## Goals, non-goals, anti-goals

- Goals: a 16:9 cut and a 9:16 cut; real typing and motion; repeatable for later releases.
- Non-goals: the Android app (it follows once a phone demo mode exists); voice-over; posting the videos.
- Anti-goals: anything private in a frame or in a file; a caption the footage does not show to be true.

## Approaches

| Approach | Trade-off |
|---|---|
| Animate the README screenshots | Quickest, but a slideshow, and the images are 1000 by 700 |
| **Record a scripted demo (picked)** | Real motion on invented data; needs a script and a capture test |
| Owner records real agents | Authentic, but costs paid turns and can show private things |

## Design

Reuse what `tjommie-rs/crates/desktop/tests/e2e_readme_shots.rs` does: the e2e build, the provider fixtures daemon,
invented agents and the test driver. Add one ignored demo test that plays the storyboard at a watchable pace.

### Nothing else on screen

- Capture the demo window only, with ffmpeg's `gfxcapture`, `capture_cursor=0`. Select it by the window handle of the
  demo app's own process, never by exe name or title, which could match the installed Tjommie. (Tightened while
  planning, 2026-11-27.)
- Never capture a monitor or desktop region (`ddagrab`, `gdigrab desktop`, `monitor_idx`).
- Record no audio.
- `gfxcapture` is untested on this app, so test it first. If it fails, the only fallback is frames of the window
  itself (`PrintWindow`, as `common::picture` does). If neither gives smooth video, stop and ask the owner.

### No account details

| Detail | Handling |
|---|---|
| Sidebar initial (read from `USERNAME`, `ui/shell/data.rs`) | Run the demo with `USERNAME=Demo` |
| Profile folder in paths | Set `TEMP` and `TMP` to a neutral folder outside the profile for the run |
| Computer name (Settings: Devices, About, Diagnostics) | Never open Settings |
| Time zone (routine editor) | Never show the routine editor; routines are made before recording starts |
| Claude and Codex accounts | Not used: fixtures daemon, no provider process starts |
| Real chats and agents | The e2e identity has its own temporary data root |

Before the first run, confirm the e2e app adds nothing to sign-in items or saved credentials. No installer is built
or run.

### Storyboard

| Time | On screen | Caption |
|---|---|---|
| 0-3 s | Opening hook clip, supplied by the owner (open on the app if there is none) | Your PC keeps working |
| 3-8 s | Agents overview: one working, one waiting | A team of AI agents on your PC |
| 8-18 s | A request, the reply streaming, the approval card, Approve | You decide what they may do |
| 18-23 s | One agent asking another, and the answer (a real exchange) | They hand work to each other |
| 23-26 s | Routines | Work that runs on a schedule |
| 26-30 s | End card with the download link | Free and open source for Windows 11. Uses your own Claude or Codex account |

### Look

Follow the Aegis direction in `design/claude-design/aegis/` (README and `tokens.json`).

- Each agent gets its own shape and one of the app's agent colours.
- Captions and end card: Archivo Expanded ExtraBold headlines, JetBrains Mono labels, the dark stone palette.
- Ochre keeps its one meaning, "waiting for you". Do not use it as decoration.
- Show the living eyes (`tjommie-rs/crates/desktop/src/motion/eyes.rs`): blinking, a working agent's scan, and the
  glance while typing. Reduced motion turns them off, so check it is not on for the recording.
- The folder's `motion-clips/` record HTML prototypes. Do not present them as the app.

### Output

- 16:9: a 1600 by 900 window, exported at 1920 by 1080.
- 9:16: a second take in a window about 1000 wide and as tall as the display allows, placed at near native size on a
  1080 by 1920 canvas with captions above and below. (The display is 1920 by 1080 at 100%, so a zoomed crop would be
  soft.) If the app will not lay out well at that size, ask the owner.
- The driver does not move the mouse, so add a click highlight in the edit (the script logs each click's time and place).
- Files go to `tjommie-rs/target/demo-video/`. Do not commit videos: the repository is public.

### Checks before handing over

1. Look at one frame per second and one at every scene change, at full size.
2. Strip metadata, then search the files' bytes for the owner's user name, computer name and profile path. Prove the
   search works on a planted string first.
3. The owner watches both cuts before anything is posted.

## Departure from an existing rule

`docs/screens/SHOTS.md` says README pictures are captured only on a GitHub runner. This video is captured on the
owner's PC (the runner's display is 1024 by 768). Approving this design approves that, for the video only.

## Left to the builder

The demo script's wording and timing, the editing tool, caption placement and animation, and the click highlight's
look.
