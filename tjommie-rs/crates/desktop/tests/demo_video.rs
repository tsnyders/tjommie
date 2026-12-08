//! The demo video's take (`docs/superpowers/specs/2026-11-27-demo-video-design.md`). The e2e app on the provider fixtures
//! daemon, with an invented team made through the UI, plays the storyboard at a watchable pace while ffmpeg records the
//! app's own window: Windows.Graphics.Capture (`gfxcapture`) on the window handle of the process this test started, never a
//! screen, an exe name or a title, so no other window, and not an installed Tjommie, can be in it. It writes
//! `target/demo-video/<wide|tall>/raw.mp4` and `timeline.json`: the marked spans the edit keeps, and the time and place of
//! each click that took effect (the driver moves no mouse, so the edit draws them). `scripts/demo-video.ts` edits it.
//!
//! Ignored, and not named `e2e_*`, so CI never runs it. Run it through `scripts/demo-video-record.ps1`, which runs it as the
//! Windows user "Demo" with TEMP and TMP outside the profile: the sidebar shows the account's first letter, and every path
//! the app shows is under the data root, under TEMP. It refuses to start otherwise.
#![cfg(feature = "test-driver")]
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

mod common;

use std::fs::File;
use std::io::{BufRead as _, BufReader, Write as _};
use std::path::{Path, PathBuf};
use std::process::{Child, Stdio};
use std::sync::mpsc;
use std::thread::sleep;
use std::time::{Duration, Instant};

use common::{activate, chat_bot, click_until, focused, ids_like, open, open_chat, until};
use desktop::test_driver::{Client, Predicate, UiBounds};
use desktop_host::{identity, owner_safety, shell::animation::animations_on};
use serde_json::{Value, json};

// ---------------------------------------------------------------------------------------------------------------------
// The team and its recorded turns

/// What an agent is made with.
struct Agent {
    name: &'static str,
    instructions: &'static str,
    /// Never `amber` or `orange`: ochre means "waiting for you".
    color: &'static str,
    shape: &'static str,
    /// Always ask, not Own folder.
    ask: bool,
    can_message: &'static [&'static str],
}

const TEAM: [Agent; 4] = [
    Agent {
        name: "Quill",
        instructions: "Keeps the notes folder tidy and writes the weekly cleanup report.",
        color: "green",
        shape: "blob",
        ask: false,
        can_message: &[],
    },
    Agent {
        name: "Atlas",
        instructions: "Checks repositories and reports what changed. Asks before running anything.",
        color: "purple",
        shape: "cloud",
        ask: true,
        can_message: &[],
    },
    Agent {
        name: "Scout",
        instructions: "Reviews changes and runs the test suite. Asks before running anything.",
        color: "teal",
        shape: "droplet",
        ask: true,
        can_message: &[],
    },
    // Made last, so the others exist for its Can message list.
    Agent {
        name: "Forge",
        instructions: "Builds and fixes the Orders app, and explains what it changed.",
        color: "blue",
        shape: "hexagon",
        ask: false,
        can_message: &["Scout"],
    },
];

/// Reply text streamed a word at a time, then ended.
fn words(text: &str) -> Vec<Value> {
    let mut events: Vec<Value> = text
        .split(' ')
        .enumerate()
        .map(|(at, word)| {
            let delta = if at == 0 {
                word.to_owned()
            } else {
                format!(" {word}")
            };
            json!({ "type": "text", "delta": delta })
        })
        .collect();
    events.push(json!({ "type": "text_end" }));
    events
}

/// One turn, its events 60 ms apart.
fn turn(expect: &str, events: Vec<Value>) -> Value {
    json!({ "expect": expect, "delay_ms": 60, "events": events })
}

fn fixture(turns: Vec<Value>) -> String {
    json!({ "version": 1, "turns": turns }).to_string()
}

/// Each agent's turns, played one per message in the order the take sends them.
fn fixtures() -> Vec<(&'static str, String)> {
    let forge = fixture(vec![
        turn(
            "failing test",
            [
                vec![
                    json!({ "type": "tool", "id": "t1", "name": "Editing a file", "summary": "src/orders.rs" }),
                    json!({ "type": "tool_done", "id": "t1", "ok": true }),
                ],
                words("The test fails because dates print as 11/3/26. I fixed the format."),
                vec![json!({ "type": "approval", "id": "push", "tool": "Bash", "summary": "Run git push",
                    "detail": "{ \"command\": \"git push origin order-search\" }",
                    // A rule, so the card offers Always allow.
                    "rule": "Bash(git push:*)",
                    "then": { "once": words("Pushed. All tests pass.") } })],
            ]
            .concat(),
        ),
        turn(
            "ask Scout",
            [
                vec![json!({ "type": "mcp", "id": "m1", "tool": "message_bot",
                    "arguments": { "bot": "Scout", "message": "Is the order search change safe to merge?" } })],
                words("I asked Scout to review it."),
            ]
            .concat(),
        ),
        turn("safe to merge", words("Scout says it is safe to merge.")),
    ]);
    let scout = fixture(vec![turn(
        "safe to merge",
        words("I read the change. It is safe to merge: the tests pass."),
    )]);
    // Waits for an answer nobody gives: Atlas stays "Needs you".
    let atlas = fixture(vec![turn(
        "repository status",
        [
            words("I will look at the repository first."),
            vec![json!({ "type": "approval", "id": "status", "tool": "Bash", "summary": "Run git status",
                "detail": "{ \"command\": \"git status\" }" })],
        ]
        .concat(),
    )]);
    // Slow: a minute before each event, so Quill is working for the whole take.
    let quill = fixture(vec![
        json!({ "expect": "tidy the notes", "delay_ms": 60_000, "events": [
        { "type": "text", "delta": "Sorting the notes by project. " },
        { "type": "text", "delta": "Merging the duplicates. " },
        { "type": "text", "delta": "Archiving last month. " },
        { "type": "text", "delta": "Writing the report. " },
        { "type": "text", "delta": "Done." },
        { "type": "text_end" },
    ] }),
    ]);
    vec![
        ("Forge.json", forge),
        ("Scout.json", scout),
        ("Atlas.json", atlas),
        ("Quill.json", quill),
        ("default.json", common::QUIET.to_owned()),
    ]
}

// ---------------------------------------------------------------------------------------------------------------------
// Guards

/// Refuses a run that could show the real account: the user name must be the neutral "Demo", and the temp folder (where
/// the data root and so every path the app shows lives) must be outside the Windows profile, however its case is spelled.
fn check_env(username: &str, temp: &Path, profile: &Path) -> Result<(), String> {
    if username != "Demo" {
        return Err("USERNAME must be Demo: run scripts/demo-video-record.ps1".into());
    }
    let parts = |path: &Path| -> Vec<String> {
        path.components()
            .map(|part| part.as_os_str().to_string_lossy().to_lowercase())
            .collect()
    };
    if parts(temp).starts_with(&parts(profile)) {
        return Err("TEMP is inside the Windows profile: run scripts/demo-video-record.ps1".into());
    }
    Ok(())
}

// ---------------------------------------------------------------------------------------------------------------------
// The recording

/// ffmpeg recording the app's window, and the take's timeline. Time zero is the first frame ffmpeg reports.
struct Recorder {
    ffmpeg: Child,
    zero: Instant,
    marks: Vec<Value>,
    clicks: Vec<Value>,
    /// The time of each key typed on camera, for its sound.
    keys: Vec<u64>,
    /// What the camera should follow: a named rectangle, from when it comes on screen.
    focus: Vec<Value>,
}

impl Recorder {
    fn start(pid: u32, dir: &Path) -> Recorder {
        let hwnd = window_of(pid);
        let log = File::create(dir.join("ffmpeg.log")).unwrap();
        let source = format!("gfxcapture=hwnd={hwnd}:capture_cursor=0:max_framerate=30");
        let mut ffmpeg = desktop_host::spawn::command("ffmpeg")
            .args(["-y", "-hide_banner", "-f", "lavfi", "-i", &source])
            .args(["-vf", "hwdownload,format=bgra,fps=30", "-an"])
            // zerolatency: a frame is reported as soon as it is encoded, so time zero is not late by the encoder's delay.
            .args([
                "-c:v",
                "libx264",
                "-preset",
                "ultrafast",
                "-tune",
                "zerolatency",
                "-crf",
                "12",
            ])
            .args(["-pix_fmt", "yuv420p"])
            .args(["-progress", "pipe:1", "-stats_period", "0.1"])
            .arg(dir.join("raw.mp4"))
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(log)
            .spawn()
            .expect("ffmpeg must be on PATH");
        let progress = ffmpeg.stdout.take().unwrap();
        let (first, frame) = mpsc::channel();
        std::thread::spawn(move || {
            let mut told = false;
            for line in BufReader::new(progress).lines().map_while(Result::ok) {
                let frames = line
                    .strip_prefix("frame=")
                    .and_then(|n| n.trim().parse::<u64>().ok());
                if !told && frames.is_some_and(|n| n > 0) {
                    let _ = first.send(Instant::now());
                    told = true;
                }
            }
        });
        let zero = frame
            .recv_timeout(Duration::from_secs(20))
            .expect("ffmpeg recorded no frame of the window: see ffmpeg.log");
        println!("recording window {hwnd} of process {pid}");
        Recorder {
            ffmpeg,
            zero,
            marks: Vec::new(),
            clicks: Vec::new(),
            keys: Vec::new(),
            focus: Vec::new(),
        }
    }

    /// Logs focus `name`: the union of the parts of `ids` that show, inside the window. A missing node fails the take.
    fn look(&mut self, app: &mut Client, name: &str, ids: &[&str]) {
        let snapshot = app.snapshot().unwrap();
        let frame = snapshot.viewport;
        let (mut left, mut top, mut right, mut bottom) = (f32::MAX, f32::MAX, f32::MIN, f32::MIN);
        for id in ids {
            let node = snapshot
                .node(id)
                .unwrap_or_else(|| panic!("focus {name}: {id} is not on screen"));
            let shown = node
                .visible
                .unwrap_or_else(|| panic!("focus {name}: {id} is out of view"));
            let window = frame.unwrap_or(shown);
            left = left.min(shown.x.max(window.x));
            top = top.min(shown.y.max(window.y));
            right = right.max((shown.x + shown.width).min(window.x + window.width));
            bottom = bottom.max((shown.y + shown.height).min(window.y + window.height));
        }
        assert!(
            right > left && bottom > top,
            "focus {name}: nothing of {ids:?} shows in the window"
        );
        let t_ms = self.ms();
        self.focus.push(json!({ "name": name, "t_ms": t_ms,
            "x": left, "y": top, "width": right - left, "height": bottom - top }));
    }

    fn ms(&self) -> u64 {
        u64::try_from(self.zero.elapsed().as_millis()).unwrap()
    }

    /// Waits until `ms` after `from`.
    fn hold(&self, from: u64, ms: u64) {
        while self.ms() < from + ms {
            sleep(Duration::from_millis(10));
        }
    }

    fn mark(&mut self, name: &str, start_ms: u64) {
        let end_ms = self.ms();
        println!(
            "mark {name}: {start_ms}..{end_ms} ({} ms)",
            end_ms - start_ms
        );
        self.marks
            .push(json!({ "name": name, "start_ms": start_ms, "end_ms": end_ms }));
    }

    /// Clicks `id` until `took` holds, and logs the click that took (a retry is not highlighted twice) at the point the
    /// driver clicks: the middle of the part of it that shows.
    fn tap(&mut self, app: &mut Client, id: &str, mut took: impl FnMut(&mut Client) -> bool) {
        for _ in 0..3 {
            let snapshot = app.snapshot().unwrap();
            let node = snapshot
                .node(id)
                .unwrap_or_else(|| panic!("{id} is not on screen"));
            let shown = node
                .visible
                .unwrap_or_else(|| panic!("{id} is out of view"));
            let (x, y) = middle(shown, snapshot.viewport);
            let at = self.ms();
            app.click(id).unwrap();
            let waited = Instant::now();
            while waited.elapsed() < Duration::from_secs(5) {
                if took(app) {
                    self.clicks.push(json!({ "t_ms": at, "x": x, "y": y }));
                    return;
                }
                sleep(Duration::from_millis(30));
            }
        }
        panic!("clicking {id} did nothing");
    }

    /// Stops ffmpeg as a person would (`q`), and writes the timeline beside the video.
    fn finish(mut self, dir: &Path, viewport: UiBounds) {
        let mut stdin = self.ffmpeg.stdin.take().unwrap();
        stdin.write_all(b"q").unwrap();
        drop(stdin);
        let status = self.ffmpeg.wait().unwrap();
        assert!(status.success(), "ffmpeg failed: see ffmpeg.log");
        let timeline = json!({
            "viewport": { "width": viewport.width, "height": viewport.height },
            "marks": self.marks,
            "clicks": self.clicks,
            "keys": self.keys,
            "focus": self.focus,
        });
        std::fs::write(
            dir.join("timeline.json"),
            serde_json::to_string_pretty(&timeline).unwrap(),
        )
        .unwrap();
    }
}

impl Drop for Recorder {
    /// A take that failed part way leaves no ffmpeg behind (after `finish` it has exited, and this does nothing).
    fn drop(&mut self) {
        // Asked to stop first, so the video of a failed take can be watched.
        if let Some(mut stdin) = self.ffmpeg.stdin.take() {
            let _ = stdin.write_all(b"q");
            drop(stdin);
            let asked = Instant::now();
            while asked.elapsed() < Duration::from_secs(10) {
                if matches!(self.ffmpeg.try_wait(), Ok(Some(_))) {
                    return;
                }
                sleep(Duration::from_millis(100));
            }
        }
        let _ = self.ffmpeg.kill();
        let _ = self.ffmpeg.wait();
    }
}

/// The middle of `shown` inside the window, where the driver's click lands.
fn middle(shown: UiBounds, viewport: Option<UiBounds>) -> (f32, f32) {
    let frame = viewport.unwrap_or(shown);
    let left = shown.x.max(frame.x);
    let top = shown.y.max(frame.y);
    let right = (shown.x + shown.width).min(frame.x + frame.width);
    let bottom = (shown.y + shown.height).min(frame.y + frame.height);
    ((left + right) / 2., (top + bottom) / 2.)
}

/// The main window of process `pid`: the app this test started, never one found by name.
fn window_of(pid: u32) -> u64 {
    let command = format!("(Get-Process -Id {pid}).MainWindowHandle.ToInt64()");
    let output = desktop_host::spawn::command("powershell")
        .args(["-NoProfile", "-NonInteractive", "-Command", &command])
        .output()
        .unwrap();
    let hwnd: u64 = String::from_utf8_lossy(&output.stdout)
        .trim()
        .parse()
        .expect("no window handle for the app");
    assert_ne!(hwnd, 0, "the app has no main window");
    hwnd
}

// ---------------------------------------------------------------------------------------------------------------------
// Setup, before the recording starts

/// Chooses a radio (a colour, a shape, an autonomy level) by clicking it, and checks it is chosen. A radio below the fold
/// is brought into view first by tabbing to its group's chosen one (a group is one Tab stop).
fn choose_radio(app: &mut Client, id: &str) {
    let in_view = |app: &mut Client| {
        app.snapshot()
            .unwrap()
            .node(id)
            .and_then(|node| node.visible.map(|shown| (shown, node.bounds)))
            .is_some_and(|(shown, bounds)| shown.height >= bounds.height - 0.5)
    };
    if !in_view(app) {
        let (group, _) = id.rsplit_once('.').unwrap();
        let chosen = app
            .snapshot()
            .unwrap()
            .nodes
            .into_iter()
            .find(|node| {
                node.id
                    .strip_prefix(group)
                    .and_then(|rest| rest.strip_prefix('.'))
                    .is_some_and(|key| !key.contains('.'))
                    && (node.toggled || node.selected)
            })
            .unwrap_or_else(|| panic!("no chosen radio in {group}"))
            .id;
        common::tab_to(app, &chosen);
    }
    for _ in 0..3 {
        app.click(id).unwrap();
        let started = Instant::now();
        while started.elapsed() < Duration::from_secs(3) {
            if app
                .snapshot()
                .unwrap()
                .node(id)
                .is_some_and(|node| node.toggled || node.selected)
            {
                return;
            }
            sleep(Duration::from_millis(50));
        }
    }
    panic!("{id} was not chosen");
}

/// Makes an agent through the New agent screen and returns its id; its chat is open after.
fn new_agent(app: &mut Client, agent: &Agent, others: &[(&str, String)]) -> String {
    open(app, "sidebar.nav.agents", "screen.agents");
    app.wait("agents.new", Predicate::Exists, 10_000).unwrap();
    click_until(app, "agents.new", "screen.agents", "screen.new");
    common::tab_to(app, "bot_form.name");
    app.text(agent.name).unwrap();
    common::tab_to(app, "bot_form.instructions");
    app.text(agent.instructions).unwrap();
    choose_radio(app, &format!("bot_form.color.{}", agent.color));
    choose_radio(app, &format!("bot_form.shape.{}", agent.shape));
    if agent.ask {
        choose_radio(app, "bot_form.autonomy.levels.ask");
    }
    if !agent.can_message.is_empty() {
        activate(app, "bot_form.can_message");
        for name in agent.can_message {
            let id = &others.iter().find(|(known, _)| known == name).unwrap().1;
            activate(app, &format!("bot_form.can_message.{id}"));
        }
    }
    click_until(app, "new_bot.create", "screen.new", "screen.chat");
    chat_bot(app)
}

/// Types `text` in the open chat's composer and sends it with Enter (setup only: nothing typed by key is on camera but the
/// request in the chat scene).
fn say(app: &mut Client, text: &str) {
    let field = format!("composer.{}.field", chat_bot(app));
    if focused(app).as_deref() != Some(field.as_str()) {
        common::tab_to(app, &field);
    }
    app.text(text).unwrap();
    app.key("enter").unwrap();
}

/// How many of the agent's replies the open chat shows (`prose.<message id>`; the reply's own parts have longer ids). A
/// reply's text is not in the snapshot, so this is how a test sees one arrive.
fn replies(app: &mut Client) -> usize {
    ids_like(app, "prose.", "")
        .iter()
        .filter(|id| id.matches('.').count() == 1)
        .count()
}

/// Waits until agent `bot`'s chat shows at least `wanted` replies and its turn is over (the composer's Stop is Send
/// again), and has stayed so for a second: a new reply can show a frame before its turn reads as running. A timeout says
/// what the chat shows instead.
fn turn_over(app: &mut Client, bot: &str, wanted: usize) {
    let round = format!("composer.{bot}.round");
    let started = Instant::now();
    let mut since: Option<Instant> = None;
    loop {
        let snapshot = app.snapshot().unwrap();
        let shown = snapshot
            .nodes
            .iter()
            .filter(|node| node.id.starts_with("prose.") && node.id.matches('.').count() == 1)
            .count();
        let state = snapshot.node(&round).map(|node| node.text.clone());
        if shown >= wanted
            && state
                .as_deref()
                .is_some_and(|text| text.starts_with("Send"))
        {
            if since.get_or_insert_with(Instant::now).elapsed() >= Duration::from_secs(1) {
                return;
            }
        } else {
            since = None;
        }
        if started.elapsed() > Duration::from_secs(60) {
            let cards: Vec<String> = snapshot
                .nodes
                .iter()
                .filter(|node| node.id.starts_with("approval.") || node.id.starts_with("tools."))
                .map(|node| format!("{} {:?}", node.id, node.text))
                .collect();
            panic!(
                "{bot}'s turn is not over: {shown} replies of {wanted}, the round button says {state:?}; cards {cards:?}"
            );
        }
        sleep(Duration::from_millis(100));
    }
}

/// Two routines, made in the editor before the recording starts (the editor shows the time zone, so it is never filmed).
fn routines(app: &mut Client, ids: &[(&str, String)]) {
    open(app, "sidebar.nav.routines", "screen.routines");
    // A new routine starts on weekdays at 09:00. Days are numbered from Sunday (0), so Monday is 1 and Friday 5.
    for (agent, name, prompt, days, time) in [
        (
            "Forge",
            "Morning summary",
            "Summarise what changed in the Orders app overnight.",
            &[1, 2, 3, 4, 5][..],
            "08:00",
        ),
        (
            "Quill",
            "Weekly cleanup",
            "Tidy the notes folder and write the weekly cleanup report.",
            &[5][..],
            "16:00",
        ),
    ] {
        let id = &ids.iter().find(|(known, _)| *known == agent).unwrap().1;
        activate(app, &format!("routines.{id}.add"));
        app.wait("routine.name", Predicate::Exists, 10_000).unwrap();
        common::tab_to(app, "routine.name");
        app.text(name).unwrap();
        common::tab_to(app, "routine.prompt");
        app.text(prompt).unwrap();
        for day in 0..=6 {
            let id = format!("routine.day.{day}");
            let on = app
                .snapshot()
                .unwrap()
                .node(&id)
                .is_some_and(|node| node.toggled);
            if on != days.contains(&day) {
                activate(app, &id);
            }
        }
        // The 09:00 it starts with goes, and the time wanted is typed into the field Add time opens.
        activate(app, "routine.time.0.remove");
        activate(app, "routine.add_time");
        app.wait("routine.new_time", Predicate::Exists, 10_000)
            .unwrap();
        app.text(time).unwrap();
        app.key("enter").unwrap();
        activate(app, "routine.save");
        until(app, "the routine editor didn't close", |app| {
            app.snapshot().unwrap().node("routine.name").is_none()
        });
    }
}

/// The window sizes and their zoom (presses of Ctrl+=, from 100%: one is 110%, two 125%), for larger text on phones.
/// Setup runs at 100%. Wide is 125%. Tall stays at 100%: any window that fits a 9:16 frame leaves the Agents screen too
/// little width at a larger zoom, and its title wraps ("Agen / ts" at 110%, a letter a line at 125%; seen at 1040 and 760
/// wide), while the camera there can zoom only a little without cutting through the sidebar. At 1040 the exchange lies
/// over part of the room (`ui::shell::overlaid`: beside it only from 1000 design px of content).
const WIDE: (f32, f32, usize) = (1600., 900., 2);
const TALL: (f32, f32, usize) = (1040., 1000., 0);

/// Zooms in `steps` steps and checks it took: the sidebar's Agents link is taller by the zoom.
fn zoom_in(app: &mut Client, steps: usize) {
    let height = |app: &mut Client| {
        app.snapshot()
            .unwrap()
            .node("sidebar.nav.agents")
            .map(|node| node.bounds.height)
            .expect("the sidebar's Agents link")
    };
    if steps == 0 {
        return;
    }
    let before = height(app);
    for _ in 0..steps {
        app.key("ctrl-=").unwrap();
        sleep(Duration::from_millis(300));
    }
    sleep(Duration::from_millis(1_000));
    let after = height(app);
    println!("zoom: the Agents link went from {before} to {after} px tall");
    assert!(
        after >= before * 1.05,
        "the zoom did not take: {before} to {after} px"
    );
}

/// Those of `ids` that show, at least in part, inside the window. None of them is a failure.
fn in_view(app: &mut Client, ids: &[String]) -> Vec<String> {
    let snapshot = app.snapshot().unwrap();
    let shown: Vec<String> = ids
        .iter()
        .filter(|id| {
            snapshot
                .node(id)
                .and_then(|node| node.visible)
                .is_some_and(|part| {
                    snapshot.viewport.is_none_or(|window| {
                        part.y < window.y + window.height && part.y + part.height > window.y
                    })
                })
        })
        .cloned()
        .collect();
    assert!(!shown.is_empty(), "none of {ids:?} is on screen");
    shown
}

// ---------------------------------------------------------------------------------------------------------------------
// The take

#[test]
#[ignore = "records the demo video; run scripts/demo-video-record.ps1"]
fn demo_take() {
    assert_eq!(
        identity::CURRENT.name,
        "e2e",
        "build the e2e app: TJOMMIE_IDENTITY=e2e"
    );
    let profile = std::env::var_os("USERPROFILE")
        .map(PathBuf::from)
        .expect("USERPROFILE is unset");
    check_env(
        &std::env::var("USERNAME").unwrap_or_default(),
        &std::env::temp_dir(),
        &profile,
    )
    .unwrap_or_else(|why| panic!("{why}"));
    assert!(
        animations_on(),
        "Windows' Animation effects is off: the app would hold still. Turn it on and run again."
    );
    let (size, window) = match std::env::var("TJOMMIE_DEMO_SIZE").as_deref() {
        Ok("wide") => ("wide", WIDE),
        Ok("tall") => ("tall", TALL),
        _ => panic!("TJOMMIE_DEMO_SIZE must be wide or tall"),
    };
    let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../target/demo-video")
        .join(size);
    std::fs::create_dir_all(&dir).unwrap();
    for stale in ["raw.mp4", "timeline.json", "ffmpeg.log"] {
        let _ = std::fs::remove_file(dir.join(stale));
    }

    let root = owner_safety::test_root().unwrap();
    let files = fixtures();
    let mut app = common::launch(
        root.path(),
        &files
            .iter()
            .map(|(name, text)| (*name, text.as_str()))
            .collect::<Vec<_>>(),
    );
    // The take's size from the start: a window resized again later can be captured at the wrong size.
    app.resize(window.0, window.1).unwrap();

    // The team, its routines, and two agents left busy: Atlas waits on an approval, Quill works.
    let mut ids: Vec<(&str, String)> = Vec::new();
    for agent in &TEAM {
        let id = new_agent(&mut app, agent, &ids);
        ids.push((agent.name, id));
    }
    routines(&mut app, &ids);
    open_chat(&mut app, "Atlas");
    say(&mut app, "Please check the repository status");
    until(&mut app, "no approval card came for Atlas", |app| {
        !ids_like(app, "approval.", ".approve").is_empty()
    });
    open_chat(&mut app, "Quill");
    say(&mut app, "Please tidy the notes");
    open(&mut app, "sidebar.nav.agents", "screen.agents");
    common::wait_for_text(&mut app, "Needs you", Duration::from_secs(30));
    zoom_in(&mut app, window.2);
    common::wait_for_text(&mut app, "Needs you", Duration::from_secs(30));
    sleep(Duration::from_secs(2));
    // A narrow window has the compact sidebar, which has no Recents: Forge's chat is opened from its card instead.
    let narrow = app.snapshot().unwrap().node("sidebar.compact").is_some();
    let id_of = |name: &str| {
        ids.iter()
            .find(|(known, _)| *known == name)
            .unwrap()
            .1
            .clone()
    };
    let (forge, quill, atlas) = (id_of("Forge"), id_of("Quill"), id_of("Atlas"));

    let mut rec = Recorder::start(app.pid(), &dir);
    sleep(Duration::from_millis(800));

    // Agents: one working, one waiting.
    let start = rec.ms();
    // The pair that tells it: Quill working, Atlas waiting. (Not the screen's title: at the tall size it wraps.)
    let cards = [
        format!("agents.card.{quill}"),
        format!("agents.card.{atlas}"),
    ];
    let shown = in_view(&mut app, &cards);
    rec.look(
        &mut app,
        "agents",
        &shown.iter().map(String::as_str).collect::<Vec<_>>(),
    );
    rec.hold(start, 7_000);
    rec.mark("overview", start);

    // A request to Forge, typed; its reply streams; the approval card; Approve; the result.
    let header = format!("chat.{forge}.name");
    let opener = if narrow {
        // Off camera, between the marks: Forge's card scrolled into view.
        let open = format!("agents.card.{forge}.open");
        common::tab_to(&mut app, &open);
        sleep(Duration::from_millis(600));
        open
    } else {
        common::recent(&mut app, "Forge")
    };
    let start = rec.ms();
    rec.tap(&mut app, &opener, |app| {
        app.snapshot().unwrap().node(&header).is_some()
    });
    sleep(Duration::from_millis(1_000));
    let field = format!("composer.{forge}.field");
    if focused(&mut app).as_deref() != Some(field.as_str()) {
        rec.tap(&mut app, &field, |app| {
            app.snapshot()
                .unwrap()
                .node(&field)
                .is_some_and(|node| node.focused)
        });
    }
    let send = format!("composer.{forge}.round");
    rec.look(&mut app, "composer", &[field.as_str(), send.as_str()]);
    for letter in "Fix the failing test, then push the branch".chars() {
        rec.keys.push(rec.ms());
        app.text(&letter.to_string()).unwrap();
        sleep(Duration::from_millis(45));
    }
    sleep(Duration::from_millis(400));
    rec.tap(&mut app, &send, |app| {
        app.snapshot()
            .unwrap()
            .node(&send)
            .is_some_and(|node| node.text.starts_with("Stop"))
            || !ids_like(app, "approval.", ".approve").is_empty()
    });
    until(&mut app, "no approval card came for Forge", |app| {
        !ids_like(app, "approval.", ".approve").is_empty()
    });
    let approve = ids_like(&mut app, "approval.", ".approve").pop().unwrap();
    let card = approve.trim_end_matches(".approve").to_owned();
    rec.look(&mut app, "approval", &[card.as_str()]);
    sleep(Duration::from_millis(2_200));
    rec.tap(&mut app, &approve, |app| {
        ids_like(app, "approval.", ".approve").is_empty()
    });
    // "Pushed. All tests pass." is the turn's last words: the turn is over when Stop is Send again.
    let before = replies(&mut app);
    turn_over(&mut app, &forge, before);
    // The whole reply: its text, the answered card, and "Pushed".
    let mut reply: Vec<String> = ids_like(&mut app, "prose.", "")
        .into_iter()
        .filter(|id| id.matches('.').count() == 1)
        .collect();
    reply.push(card.clone());
    let reply = in_view(&mut app, &reply);
    rec.look(
        &mut app,
        "reply",
        &reply.iter().map(String::as_str).collect::<Vec<_>>(),
    );
    sleep(Duration::from_millis(1_500));
    rec.mark("chat", start);

    // Off camera: Forge asks Scout, and Scout's answer comes back to Forge, who replies to it: two more replies.
    let before = replies(&mut app);
    say(&mut app, "Now ask Scout whether it is safe to merge");
    turn_over(&mut app, &forge, before + 2);

    // Everyone: the exchange between them, opened.
    let start = rec.ms();
    rec.tap(&mut app, "sidebar.nav.rooms", |app| {
        app.snapshot().unwrap().node("screen.rooms").is_some()
    });
    sleep(Duration::from_millis(500));
    rec.tap(&mut app, "rooms.room.team.open", |app| {
        app.snapshot().unwrap().node("screen.room").is_some()
    });
    until(&mut app, "no Open exchange link in Everyone", |app| {
        !ids_like(app, "room.post.", ".exchange").is_empty()
    });
    sleep(Duration::from_millis(700));
    let exchange = ids_like(&mut app, "room.post.", ".exchange").pop().unwrap();
    rec.tap(&mut app, &exchange, |app| {
        !ids_like(app, "exchange.", ".view").is_empty()
    });
    let view = ids_like(&mut app, "exchange.", ".view").pop().unwrap();
    rec.look(&mut app, "exchange", &[view.as_str()]);
    rec.hold(start, 5_500);
    rec.mark("exchange", start);

    // Routines.
    let start = rec.ms();
    rec.tap(&mut app, "sidebar.nav.routines", |app| {
        app.snapshot().unwrap().node("screen.routines").is_some()
    });
    sleep(Duration::from_millis(500));
    let groups = ids_like(&mut app, "routines.", ".group");
    let groups = in_view(&mut app, &groups);
    rec.look(
        &mut app,
        "routines",
        &groups.iter().map(String::as_str).collect::<Vec<_>>(),
    );
    rec.hold(start, 3_500);
    rec.mark("routines", start);

    // Windows sends a frame only when the window repaints: back to Agents, where Quill is working, so frames land after the
    // last mark and the video is not cut short at a still screen.
    open(&mut app, "sidebar.nav.agents", "screen.agents");
    sleep(Duration::from_millis(1_500));
    let viewport = app.snapshot().unwrap().viewport.unwrap_or(UiBounds {
        x: 0.,
        y: 0.,
        width: window.0,
        height: window.1,
    });
    rec.finish(&dir, viewport);
    drop(app);
    println!("take written to {}", dir.display());
}

#[test]
fn demo_refuses_the_real_account() {
    let profile = Path::new(r"C:\Users\someone");
    let neutral = Path::new(r"C:\TjommieDemo\temp");
    assert!(check_env("Demo", neutral, profile).is_ok());
    assert!(check_env("someone", neutral, profile).is_err());
    assert!(
        check_env(
            "Demo",
            Path::new(r"c:\users\SOMEONE\AppData\Local\Temp"),
            profile
        )
        .is_err()
    );
}

#[test]
fn the_push_approval_offers_always_allow() {
    let forge = fixtures()
        .into_iter()
        .find(|(name, _)| *name == "Forge.json")
        .unwrap()
        .1;
    assert!(forge.contains(r#""rule":"Bash(git push:*)""#));
}

#[test]
fn words_stream_one_delta_each() {
    let events = words("a b c");
    let said: String = events.iter().filter_map(|e| e["delta"].as_str()).collect();
    assert_eq!((events.len(), said.as_str()), (4, "a b c"));
    assert_eq!(events[3]["type"], "text_end");
}
