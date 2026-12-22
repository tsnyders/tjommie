//! T3.3: the 26 browser tools over CDP, against the real WebView2 runtime, on loopback fixtures and a temp root. A bot's
//! tool call goes in as the daemon sends it (`{name, args}`) and comes out as the model reads it (text, images, an error
//! flag). The cases are those of `native-browser-automation.test.ts` and of `native-browser.real.test.ts` that are about
//! the tools.

// WebView2 on Windows; the WebKit helper on the Mac (plan B2), where a known gap is skipped with its reason.
#![cfg(any(windows, target_os = "macos"))]
// Test helpers may panic: a failure here is the test failing (the deny lints guard shipped code).
#![allow(
    clippy::expect_used,
    clippy::unwrap_used,
    clippy::panic,
    clippy::indexing_slicing
)]

#[cfg_attr(target_os = "macos", path = "common_mac/mod.rs")]
mod common;

use std::cell::RefCell;
use std::rc::Rc;
use std::time::Duration;

use common::Rig;
use desktop_host::browser::tools::{Automation, ToolContent, ToolReply};
use protocol::native_browser::NativeBrowserToolCommand;
use serde_json::{Value, json};

struct Tools {
    rig: Rig,
    automation: Rc<Automation>,
}

impl Tools {
    fn new() -> Tools {
        let rig = Rig::new();
        let automation = Automation::new(rig.engine.clone());
        Tools { rig, automation }
    }

    /// The page, loaded and awake only while a tool runs on it, as in production.
    fn on_tools_page() -> Tools {
        let mut tools = Tools::new();
        tools.rig.open("alpha");
        tools.rig.load("alpha", "tools.html");
        tools
    }

    fn call(&mut self, name: &str, args: Value) -> ToolReply {
        let command: NativeBrowserToolCommand =
            serde_json::from_value(json!({ "name": name, "args": args }))
                .expect("a tool command the protocol accepts");
        let (automation, bot) = (self.automation.clone(), self.rig.bot("alpha"));
        self.rig
            .ui
            .run(async move { automation.run(&bot, &command).await })
    }

    /// A tool that must succeed; its words.
    fn ok(&mut self, name: &str, args: Value) -> String {
        let reply = self.call(name, args.clone());
        assert!(!reply.is_error, "{name} {args} failed: {}", reply.words());
        reply.words()
    }

    /// A tool that must fail; its words.
    fn refused(&mut self, name: &str, args: Value) -> String {
        let reply = self.call(name, args);
        assert!(
            reply.is_error,
            "{name} should have failed, but said: {}",
            reply.words()
        );
        reply.words()
    }

    /// The page's own words about itself.
    fn page(&mut self, expression: &str) -> String {
        self.rig.eval("alpha", expression)
    }

    /// The ref of the first snapshot line naming `label`.
    fn ref_of(&mut self, label: &str) -> String {
        let snapshot = self.ok("browser_snapshot", json!({}));
        let line = snapshot
            .lines()
            .find(|line| line.contains(&format!("\"{label}\"")))
            .unwrap_or_else(|| panic!("no {label:?} in:\n{snapshot}"));
        let after = line.split("[ref=").nth(1).expect("a ref");
        after.split(']').next().expect("a ref end").to_string()
    }

    /// Starts a tool and leaves it running: its answer comes through [`Tools::finish`].
    fn start(&mut self, name: &str, args: Value) -> Rc<RefCell<Option<ToolReply>>> {
        let command: NativeBrowserToolCommand =
            serde_json::from_value(json!({ "name": name, "args": args }))
                .expect("a tool command the protocol accepts");
        let answer = Rc::new(RefCell::new(None));
        let (automation, bot, slot) = (
            self.automation.clone(),
            self.rig.bot("alpha"),
            answer.clone(),
        );
        self.rig.ui.spawn(async move {
            let reply = automation.run(&bot, &command).await;
            *slot.borrow_mut() = Some(reply);
        });
        answer
    }

    /// The daemon's `cancel_tools` for the bot.
    fn cancel(&mut self) {
        let automation = self.automation.clone();
        self.rig.ui.run(async move { automation.cancel("alpha") });
    }

    /// The answer of a tool started with [`Tools::start`], once it has come.
    fn finish(&mut self, answer: &Rc<RefCell<Option<ToolReply>>>) -> ToolReply {
        let watching = answer.clone();
        self.rig
            .ui
            .wait_until("the tool to answer", Duration::from_secs(30), move || {
                watching.borrow().is_some()
            });
        answer.borrow_mut().take().expect("an answer")
    }

    fn wait_page(&mut self, what: &str, expression: &str, expected: &str) {
        let (mut waited, deadline) = (Duration::ZERO, Duration::from_secs(15));
        while self.page(expression) != expected {
            assert!(
                waited < deadline,
                "timed out waiting for {what}: the page says {:?}",
                self.page(expression)
            );
            self.rig.ui.settle(Duration::from_millis(200));
            waited += Duration::from_millis(200);
        }
    }
}

#[test]
fn a_snapshot_lists_the_page_with_stable_refs_and_never_a_protected_value() {
    if common::skip() {
        return;
    }
    let mut tools = Tools::on_tools_page();
    let first = tools.ok("browser_snapshot", json!({}));
    assert!(
        first.contains("URL: ") && first.contains("Title: \"Tools fixture\""),
        "{first}"
    );
    assert!(first.contains("button \"Save\""), "{first}");
    assert!(
        !first.contains("NEVER-EXPOSE"),
        "a password's value must never be shown"
    );
    let save = first
        .lines()
        .find(|l| l.contains("\"Save\""))
        .expect("save line");
    assert!(save.contains("[ref=n"), "{save}");
    // The same element keeps its ref across snapshots of the same document.
    let again = tools.ok("browser_snapshot", json!({}));
    let reference = save
        .split("[ref=")
        .nth(1)
        .and_then(|r| r.split(']').next())
        .expect("ref")
        .to_string();
    assert!(
        again.contains(&reference),
        "{reference} should be stable in:\n{again}"
    );
    // Narrowed to one element, and with its box.
    let narrow = tools.ok(
        "browser_snapshot",
        json!({ "ref": reference, "boxes": true }),
    );
    assert!(
        narrow.contains("\"Save\"") && narrow.contains("[box="),
        "{narrow}"
    );
    assert!(
        !narrow.contains("\"Name\""),
        "a target narrows the snapshot: {narrow}"
    );
}

#[test]
fn a_click_by_ref_or_css_target_acts_and_a_ref_goes_stale_after_navigation() {
    if common::skip() {
        return;
    }
    let mut tools = Tools::on_tools_page();
    let save = tools.ref_of("Save");
    let answer = tools.ok("browser_click", json!({ "ref": save }));
    assert!(
        answer.contains("button \"Save\""),
        "a click answers with a fresh snapshot: {answer}"
    );
    assert_eq!(tools.page("document.getElementById('clicks').value"), "1");
    tools.ok("browser_click", json!({ "target": "#save" }));
    assert_eq!(tools.page("document.getElementById('clicks').value"), "2");
    tools.ok(
        "browser_click",
        json!({ "target": "#save", "doubleClick": true }),
    );
    assert_eq!(tools.page("document.getElementById('clicks').value"), "4");
    tools.ok(
        "browser_click",
        json!({ "target": "#menu", "button": "right" }),
    );
    assert_eq!(
        tools.page("document.getElementById('last').value"),
        "context"
    );
    // The old document's refs are stale once the page navigates.
    tools.ok(
        "browser_navigate",
        json!({ "url": tools.rig.server.url("tools2.html") }),
    );
    let stale = tools.refused("browser_click", json!({ "ref": save }));
    assert!(
        stale.contains("stale") || stale.contains("another tab"),
        "{stale}"
    );
    assert!(
        tools
            .refused("browser_click", json!({ "target": "#save" }))
            .contains("exactly one"),
        "no such element on the new page"
    );
    assert!(
        tools
            .refused("browser_click", json!({}))
            .contains("required")
    );
}

#[test]
fn a_click_scrolls_a_far_element_into_view_and_lands_on_it() {
    if common::skip() {
        return;
    }
    let mut tools = Tools::on_tools_page();
    assert_eq!(tools.page("scrollY"), "0");
    tools.ok("browser_click", json!({ "target": "#far" }));
    assert_eq!(
        tools.page("document.getElementById('last').value"),
        "far",
        "the click reached the element"
    );
    assert!(
        tools.page("scrollY").parse::<f64>().expect("a number") > 500.0,
        "the page scrolled to it"
    );
    // And back up: an element above the scrolled-to region is reached the same way.
    tools.ok("browser_click", json!({ "target": "#save" }));
    assert_eq!(tools.page("document.getElementById('clicks').value"), "1");
}

#[test]
fn a_tool_refuses_while_the_person_holds_the_browser_and_sends_nothing() {
    if common::skip() {
        return;
    }
    let mut tools = Tools::on_tools_page();
    tools
        .rig
        .exec_state("alpha", json!({ "kind": "control", "control": "human" }));
    let words = tools.refused("browser_snapshot", json!({}));
    assert!(
        words.contains("person") || words.contains("control"),
        "{words}"
    );
    assert_eq!(tools.page("document.getElementById('clicks').value"), "0");
}

#[test]
fn typing_fills_clears_types_slowly_and_submits() {
    if common::skip() {
        return;
    }
    let mut tools = Tools::on_tools_page();
    tools.ok(
        "browser_type",
        json!({ "target": "#name", "text": "hello" }),
    );
    assert_eq!(tools.page("document.getElementById('name').value"), "hello");
    // Filling replaces what was there; an empty text clears it.
    tools.ok(
        "browser_type",
        json!({ "target": "#name", "text": "again" }),
    );
    assert_eq!(tools.page("document.getElementById('name').value"), "again");
    tools.ok("browser_type", json!({ "target": "#name", "text": "" }));
    assert_eq!(tools.page("document.getElementById('name').value"), "");
    // Slowly: key by key, then Enter.
    tools.ok(
        "browser_type",
        json!({ "target": "#name", "text": "ab c", "slowly": true, "submit": true }),
    );
    assert_eq!(tools.page("document.getElementById('name').value"), "ab c");
    assert_eq!(
        tools.page("document.getElementById('status').textContent"),
        "submitted:ab c"
    );
    assert!(
        tools
            .refused("browser_type", json!({ "target": "#save", "text": "x" }))
            .contains("not editable")
    );
    assert!(
        tools
            .refused(
                "browser_type",
                json!({ "target": "#name", "text": "x".repeat(2001), "slowly": true })
            )
            .contains("2000")
    );
}

#[test]
fn pressing_keys_sends_chords_including_a_plus_and_releases_them() {
    if common::skip() {
        return;
    }
    let mut tools = Tools::on_tools_page();
    tools.ok("browser_click", json!({ "target": "#notes" }));
    tools.ok("browser_press_key", json!({ "key": "a" }));
    assert_eq!(tools.page("document.getElementById('notes').value"), "a");
    tools.ok("browser_press_key", json!({ "key": "+" }));
    assert_eq!(tools.page("document.getElementById('notes').value"), "a+");
    tools.ok("browser_press_key", json!({ "key": "Control+A" }));
    assert_eq!(
        tools.page("document.getElementById('last').value"),
        "key:Ctrl+A"
    );
    tools.ok("browser_press_key", json!({ "key": "Backspace" }));
    assert_eq!(
        tools.page("document.getElementById('last').value"),
        "key:Backspace"
    );
    assert!(
        tools
            .refused("browser_press_key", json!({ "key": "Hyper+A" }))
            .contains("modifier")
    );
}

#[test]
fn select_fill_form_and_hover_work_on_native_controls() {
    if common::skip() {
        return;
    }
    let mut tools = Tools::on_tools_page();
    tools.ok(
        "browser_select_option",
        json!({ "target": "#size", "values": ["medium"] }),
    );
    assert_eq!(
        tools.page("document.getElementById('size').value"),
        "medium"
    );
    assert!(
        tools
            .refused(
                "browser_select_option",
                json!({ "target": "#size", "values": ["huge"] })
            )
            .contains("missing")
    );
    assert!(
        tools
            .refused(
                "browser_select_option",
                json!({ "target": "#name", "values": ["x"] })
            )
            .contains("native select")
    );
    tools.ok(
        "browser_fill_form",
        json!({ "fields": [
            { "name": "Name", "type": "textbox", "target": "#name", "value": "Synthetic" },
            { "name": "Agree", "type": "checkbox", "target": "#agree", "value": "true" },
            { "name": "Plan", "type": "radio", "target": "#small", "value": "true" },
            { "name": "Size", "type": "combobox", "target": "#size", "value": "Large" },
            { "name": "Range", "type": "slider", "target": "#range", "value": "5" },
        ] }),
    );
    let state = tools.page("pageState()");
    for part in [
        "\"name\":\"Synthetic\"",
        "\"agree\":true",
        "\"small\":true",
        "\"size\":\"large\"",
        "\"range\":\"5\"",
    ] {
        assert!(state.contains(part), "{part} in {state}");
    }
    assert!(tools.refused("browser_fill_form", json!({ "fields": [{ "name": "R", "type": "slider", "target": "#range", "value": "99" }] })).contains("outside its range"));
    tools.ok("browser_hover", json!({ "target": "#save" }));
    assert_eq!(
        tools.page("document.getElementById('status').textContent"),
        "hovered"
    );
}

#[test]
fn drag_moves_a_held_button_between_elements_and_drop_delivers_data_and_files() {
    if common::skip() {
        return;
    }
    let mut tools = Tools::on_tools_page();
    tools.ok(
        "browser_drag",
        json!({ "startTarget": "#from", "endTarget": "#to" }),
    );
    assert_eq!(
        tools.page("document.getElementById('dragged').value"),
        "up-on:to"
    );
    // Drop text data, and a file from the bot's own folder.
    let upload = tools
        .rig
        .root
        .path()
        .join("bots")
        .join("alpha")
        .join("dropped.txt");
    std::fs::create_dir_all(upload.parent().unwrap()).unwrap();
    std::fs::write(&upload, "local").unwrap();
    tools.ok("browser_drop", json!({ "target": "#zone", "data": { "text/plain": "local data" }, "paths": [upload.to_string_lossy()] }));
    assert_eq!(
        tools.page("document.getElementById('dropped').value"),
        "text=local data;files=dropped.txt"
    );
    let outside = tools.rig.root.path().join("outside.txt");
    std::fs::write(&outside, "secret").unwrap();
    assert!(
        tools
            .refused(
                "browser_drop",
                json!({ "target": "#zone", "paths": [outside.to_string_lossy()] })
            )
            .contains("inside this agent's folders")
    );
    assert!(
        tools
            .refused("browser_drop", json!({ "target": "#zone" }))
            .contains("Supply paths or MIME data")
    );
}

#[test]
fn evaluate_runs_page_javascript_with_or_without_an_element_and_can_save_its_output() {
    if common::skip() {
        return;
    }
    let mut tools = Tools::on_tools_page();
    assert_eq!(
        tools.ok("browser_evaluate", json!({ "function": "() => 6 * 7" })),
        "42"
    );
    assert_eq!(
        tools
            .ok(
                "browser_evaluate",
                json!({ "function": "async () => ({ a: [1, 2] })" })
            )
            .replace(char::is_whitespace, ""),
        r#"{"a":[1,2]}"#
    );
    assert_eq!(
        tools.ok(
            "browser_evaluate",
            json!({ "target": "#save", "function": "(element) => element.textContent" })
        ),
        "\"Save\""
    );
    assert_eq!(
        tools.ok("browser_evaluate", json!({ "function": "() => undefined" })),
        "null"
    );
    assert!(
        tools
            .refused(
                "browser_evaluate",
                json!({ "function": "() => { throw new Error('boom'); }" })
            )
            .contains("boom")
    );
    let saved = tools.ok(
        "browser_evaluate",
        json!({ "function": "() => 'to a file'", "filename": "out.txt" }),
    );
    assert!(
        saved.starts_with("Saved browser output: ") && saved.ends_with("out.txt"),
        "{saved}"
    );
    assert_eq!(
        std::fs::read_to_string(
            tools
                .rig
                .root
                .path()
                .join("bots")
                .join("alpha")
                .join("browser-files")
                .join("out.txt")
        )
        .unwrap(),
        "\"to a file\""
    );
    // No Node or desktop API is in the page.
    assert_eq!(
        tools.ok(
            "browser_evaluate",
            json!({ "function": "() => typeof require + typeof process" })
        ),
        "\"undefinedundefined\""
    );
}

#[test]
fn a_hung_evaluation_times_out_and_is_ended_and_a_dialog_interrupts_one() {
    if common::skip()
        || cfg!(target_os = "macos")
            && common::gap("WebKit has no Runtime.terminateExecution: a hung script holds its page")
    {
        return;
    }
    let mut tools = Tools::on_tools_page();
    let started = std::time::Instant::now();
    let words = tools.refused(
        "browser_evaluate",
        json!({ "function": "() => slowForever()" }),
    );
    assert!(words.contains("timed out"), "{words}");
    assert!(
        started.elapsed() < Duration::from_secs(20),
        "bounded to about 10 s, took {:?}",
        started.elapsed()
    );
    // The page is usable again afterwards.
    assert_eq!(
        tools.ok("browser_evaluate", json!({ "function": "() => 1 + 1" })),
        "2"
    );
    // A dialog opened by the page ends a waiting tool and names the way out.
    let words = tools.refused(
        "browser_evaluate",
        json!({ "function": "() => { alert('stop'); return 1; }" }),
    );
    assert!(words.contains("dialog"), "{words}");
    let dialog = tools.ok("browser_handle_dialog", json!({ "accept": true }));
    // The answer is the page after the dialog: it no longer lists a dialog to handle.
    assert!(
        !dialog.is_empty() && !dialog.contains("Page dialog"),
        "the dialog is closed: {dialog}"
    );
    assert_eq!(
        tools.ok("browser_evaluate", json!({ "function": "() => 1 + 2" })),
        "3"
    );
}

#[test]
fn navigation_tools_load_go_back_and_forward_reload_and_manage_tabs() {
    if common::skip() {
        return;
    }
    let mut tools = Tools::on_tools_page();
    let second = tools.rig.server.url("tools2.html");
    let loaded = tools.ok("browser_navigate", json!({ "url": second }));
    assert!(
        loaded.contains("Title: \"Second page\""),
        "a navigation answers with the new page: {loaded}"
    );
    assert!(
        tools
            .refused(
                "browser_navigate",
                json!({ "url": "file:///C:/Windows/win.ini" })
            )
            .contains("only supports HTTP")
    );
    assert!(
        tools
            .ok("browser_navigate_back", json!({}))
            .contains("Title: \"Tools fixture\"")
    );
    assert!(
        tools
            .ok("browser_navigate_forward", json!({}))
            .contains("Title: \"Second page\"")
    );
    assert!(
        tools
            .ok("browser_reload", json!({}))
            .contains("Title: \"Second page\"")
    );
    // Tabs: list, open one at an address, switch, close.
    let listed = tools.ok("browser_tabs", json!({ "action": "list" }));
    assert!(listed.contains("0: (current) \"Second page\""), "{listed}");
    let first = tools.rig.server.url("tools.html");
    let opened = tools.ok("browser_tabs", json!({ "action": "new", "url": first }));
    assert!(opened.contains("Title: \"Tools fixture\""), "{opened}");
    let listed = tools.ok("browser_tabs", json!({ "action": "list" }));
    assert!(listed.contains("1: (current)"), "{listed}");
    let selected = tools.ok("browser_tabs", json!({ "action": "select", "index": 0 }));
    assert!(selected.contains("0: (current)"), "{selected}");
    assert!(
        tools
            .refused("browser_tabs", json!({ "action": "select" }))
            .contains("tab index")
    );
    assert!(
        tools
            .refused("browser_tabs", json!({ "action": "close", "index": 9 }))
            .contains("existing tab")
    );
    tools.ok("browser_tabs", json!({ "action": "close", "index": 1 }));
    assert!(
        !tools
            .ok("browser_tabs", json!({ "action": "list" }))
            .contains("- 1:")
    );
    let closed = tools.ok("browser_close", json!({}));
    assert!(closed.contains("No open tabs"), "{closed}");
}

#[test]
fn a_dialog_is_reported_in_snapshots_and_handled_by_browser_handle_dialog() {
    if common::skip() {
        return;
    }
    let mut tools = Tools::on_tools_page();
    tools.ok("browser_click", json!({ "target": "#alert" }));
    tools.rig.ui.settle(Duration::from_millis(500));
    let snapshot = tools.ok("browser_snapshot", json!({}));
    assert!(
        snapshot.contains("Page dialog (alert): a dialog")
            && snapshot.contains("browser_handle_dialog"),
        "{snapshot}"
    );
    tools.ok("browser_handle_dialog", json!({ "accept": true }));
    assert!(
        tools
            .refused("browser_handle_dialog", json!({ "accept": true }))
            .contains("No page dialog")
    );
    assert!(
        tools
            .ok("browser_snapshot", json!({}))
            .contains("Tools fixture")
    );
}

#[test]
fn the_person_gets_the_native_file_picker_back_when_they_take_control() {
    if common::skip() {
        return;
    }
    let mut tools = Tools::on_tools_page();
    let intercepting = |tools: &mut Tools| {
        let guard = tools.rig.begin("alpha");
        let on = guard.tab().expect("a tab").intercepts_file_chooser();
        guard.end();
        on
    };
    assert!(
        !intercepting(&mut tools),
        "nothing is intercepted before a tool runs"
    );
    tools.ok("browser_snapshot", json!({}));
    assert!(
        intercepting(&mut tools),
        "a bot's tool has file choosers report to it"
    );
    tools
        .rig
        .exec_state("alpha", json!({ "kind": "control", "control": "human" }));
    assert!(
        !intercepting(&mut tools),
        "the person's click opens the native picker again"
    );
    tools
        .rig
        .exec_state("alpha", json!({ "kind": "control", "control": "bot" }));
    tools.ok("browser_snapshot", json!({}));
    assert!(
        intercepting(&mut tools),
        "and the bot's next tool turns it back on"
    );
}

#[test]
fn a_dialog_that_opens_while_the_answering_snapshot_waits_is_reported_not_a_failure() {
    if common::skip() {
        return;
    }
    let mut tools = Tools::on_tools_page();
    // The page is busy for 300 ms and then opens a dialog: the snapshot that answers the click is already waiting on it.
    let words = tools.ok("browser_click", json!({ "target": "#busyalert" }));
    assert!(
        words.contains("Page dialog (alert): late dialog")
            && words.contains("browser_handle_dialog"),
        "{words}"
    );
    tools.ok("browser_handle_dialog", json!({ "accept": true }));
}

#[test]
fn a_click_that_blocks_the_page_on_a_dialog_still_succeeds_and_reports_it() {
    if common::skip() {
        return;
    }
    let mut tools = Tools::on_tools_page();
    // The handler opens the dialog while the click is still being delivered: the page answers nothing until it is closed.
    let words = tools.ok("browser_click", json!({ "target": "#alertnow" }));
    assert!(
        words.contains("Page dialog (alert): sync dialog")
            && words.contains("browser_handle_dialog"),
        "{words}"
    );
    // Tools that need the page say so, and name the way out.
    assert!(
        tools
            .refused("browser_click", json!({ "target": "#save" }))
            .contains("dialog")
    );
    tools.ok("browser_handle_dialog", json!({ "accept": true }));
    tools.ok("browser_click", json!({ "target": "#save" }));
    assert_eq!(tools.page("document.getElementById('clicks').value"), "1");
}

#[test]
fn console_and_network_observations_are_bounded_redacted_and_only_from_the_bots_turn() {
    if common::skip() {
        return;
    }
    let mut tools = Tools::on_tools_page();
    tools.ok("browser_snapshot", json!({})); // the first tool turns observation on
    tools.ok("browser_click", json!({ "target": "#log" }));
    tools.ok("browser_click", json!({ "target": "#fetch" }));
    tools.wait_page(
        "the fetch",
        "document.getElementById('status').textContent",
        "fetched",
    );
    let console = tools.ok("browser_console_messages", json!({ "level": "debug" }));
    assert!(
        console.contains("[log] logged-message") && console.contains("[error] error-message"),
        "{console}"
    );
    let only_errors = tools.ok("browser_console_messages", json!({ "level": "error" }));
    assert!(
        only_errors.contains("error-message") && !only_errors.contains("logged-message"),
        "{only_errors}"
    );
    let requests = tools.ok("browser_network_requests", json!({}));
    assert!(
        requests.contains("GET") && requests.contains("fetched=1") && requests.contains("=> 200"),
        "{requests}"
    );
    let index: u32 = requests
        .lines()
        .find(|line| line.contains("fetched=1"))
        .and_then(|line| line.split('.').next())
        .and_then(|number| number.trim().parse().ok())
        .expect("the fetch's index");
    let detail = tools.ok("browser_network_request", json!({ "index": index }));
    assert!(
        detail.contains("[redacted]")
            && detail.contains("text/html")
            && !detail.contains("SECRET-TOKEN"),
        "{detail}"
    );
    let body = tools.ok(
        "browser_network_request",
        json!({ "index": index, "part": "response-body" }),
    );
    // A fetch's body is kept on the Mac too; only other subresources' bodies are not (WebKit gap, plan §2).
    assert!(body.contains("Second page"), "{body}");
    assert!(
        tools
            .ok(
                "browser_network_request",
                json!({ "index": index, "part": "request-body" })
            )
            .contains("not retained")
    );
    assert!(
        tools
            .ok("browser_network_requests", json!({ "filter": "/nomatch/" }))
            .contains("No matching")
    );
    assert!(
        tools
            .refused("browser_network_requests", json!({ "filter": "(a)(b)" }))
            .contains("simple regular expression")
    );
    assert!(
        tools
            .refused("browser_network_request", json!({ "index": 9999 }))
            .contains("no longer in the bounded")
    );
    // Console output while the person held the browser is not kept for the bot.
    tools
        .rig
        .exec_state("alpha", json!({ "kind": "control", "control": "human" }));
    tools.page("console.log('human-secret'); 'ok'");
    tools
        .rig
        .exec_state("alpha", json!({ "kind": "control", "control": "bot" }));
    let after = tools.ok(
        "browser_console_messages",
        json!({ "level": "debug", "all": true }),
    );
    assert!(!after.contains("human-secret"), "{after}");
}

#[test]
fn a_file_chooser_the_bot_opened_takes_files_from_its_own_folders_only() {
    if common::skip() {
        return;
    }
    let mut tools = Tools::on_tools_page();
    let home = tools.rig.root.path().join("bots").join("alpha");
    std::fs::create_dir_all(&home).unwrap();
    let allowed = home.join("upload.txt");
    std::fs::write(&allowed, "local").unwrap();
    let denied = tools.rig.root.path().join("secret.txt");
    std::fs::write(&denied, "outside").unwrap();
    assert!(
        tools
            .refused(
                "browser_file_upload",
                json!({ "paths": [allowed.to_string_lossy()] })
            )
            .contains("No bot-opened file chooser")
    );
    tools.ok("browser_click", json!({ "target": "#upload" }));
    tools.rig.ui.settle(Duration::from_millis(500));
    assert!(
        tools
            .refused(
                "browser_file_upload",
                json!({ "paths": [denied.to_string_lossy()] })
            )
            .contains("inside this agent's folders")
    );
    tools.ok(
        "browser_file_upload",
        json!({ "paths": [allowed.to_string_lossy()] }),
    );
    assert_eq!(
        tools.page("document.getElementById('uploaded').value"),
        "upload.txt:5"
    );
    assert!(
        tools
            .refused(
                "browser_file_upload",
                json!({ "paths": [allowed.to_string_lossy()] })
            )
            .contains("No bot-opened"),
        "the chooser is used up"
    );
    // Cancelling: no paths.
    tools.ok("browser_click", json!({ "target": "#upload" }));
    tools.rig.ui.settle(Duration::from_millis(500));
    tools.ok("browser_file_upload", json!({}));
}

#[test]
fn waiting_and_finding_use_the_page_and_its_snapshot() {
    if common::skip() {
        return;
    }
    let mut tools = Tools::on_tools_page();
    tools.ok("browser_click", json!({ "target": "#later" }));
    tools.ok("browser_wait_for", json!({ "text": "later-arrived" }));
    tools.ok(
        "browser_wait_for",
        json!({ "textGone": "no such text anywhere" }),
    );
    let started = std::time::Instant::now();
    tools.ok("browser_wait_for", json!({ "time": 0.3 }));
    assert!(started.elapsed() >= Duration::from_millis(300));
    assert!(
        tools
            .refused("browser_wait_for", json!({ "text": "never shows up" }))
            .contains("did not become true")
    );
    let found = tools.ok("browser_find", json!({ "text": "SAVE" }));
    assert!(found.contains("button \"Save\""), "{found}");
    let regex = tools.ok("browser_find", json!({ "regex": "/Dou.le/i" }));
    assert!(regex.contains("Double"), "{regex}");
    assert!(
        tools
            .ok("browser_find", json!({ "text": "nothing like this" }))
            .contains("No matches")
    );
    assert!(
        tools
            .refused("browser_find", json!({ "regex": "(a)" }))
            .contains("simple regular expression")
    );
}

fn image_of(reply: &ToolReply) -> String {
    reply
        .content
        .iter()
        .find_map(|item| match item {
            ToolContent::Image { data, .. } => Some(data.clone()),
            ToolContent::Text { .. } => None,
        })
        .unwrap_or_else(|| panic!("an image in the reply, which said: {}", reply.words()))
}

#[test]
fn screenshots_are_bounded_typed_and_saved_only_as_new_plain_files() {
    if common::skip() {
        return;
    }
    let mut tools = Tools::on_tools_page();
    let reply = tools.call("browser_take_screenshot", json!({}));
    assert!(!reply.is_error, "{}", reply.words());
    assert!(image_of(&reply).starts_with("iVBOR"), "a PNG by default");
    let kinds: &[(&str, &str)] = if cfg!(target_os = "macos") {
        // WebKit takes PNG or JPEG pictures only; WebP is refused in words.
        assert!(
            tools
                .refused("browser_take_screenshot", json!({ "type": "webp" }))
                .contains("WebP")
        );
        &[("jpeg", "/9j/")]
    } else {
        &[("jpeg", "/9j/"), ("webp", "UklGR")]
    };
    for &(kind, magic) in kinds {
        let reply = tools.call("browser_take_screenshot", json!({ "type": kind }));
        assert!(!reply.is_error, "{kind}: {}", reply.words());
        let data = image_of(&reply);
        assert!(
            data.starts_with(magic),
            "{kind}: {}",
            data.chars().take(8).collect::<String>()
        );
    }
    let save = tools.ref_of("Save");
    tools.ok("browser_take_screenshot", json!({ "ref": save }));
    tools.ok(
        "browser_take_screenshot",
        json!({ "fullPage": true, "type": "jpeg", "filename": "page.jpg" }),
    );
    let saved = tools
        .rig
        .root
        .path()
        .join("bots")
        .join("alpha")
        .join("browser-files")
        .join("page.jpg");
    assert!(std::fs::metadata(&saved).unwrap().len() > 100);
    assert!(
        tools
            .refused(
                "browser_take_screenshot",
                json!({ "filename": "../escape.png" })
            )
            .contains("plain filename")
    );
    assert!(
        tools
            .refused("browser_take_screenshot", json!({ "filename": "page.jpg" }))
            .contains("Could not save"),
        "an existing file is never overwritten"
    );
    assert!(
        tools
            .refused(
                "browser_take_screenshot",
                json!({ "fullPage": true, "target": "#save" })
            )
            .contains("not both")
    );
}

#[test]
fn an_element_screenshot_is_taken_where_the_element_is_after_it_scrolls_into_view() {
    if common::skip() {
        return;
    }
    let mut tools = Tools::on_tools_page();
    tools.page("scrollTo(0, 0); 'top'");
    // The element is far below the fold: taking it scrolls it into view first.
    let first = image_of(&tools.call("browser_take_screenshot", json!({ "target": "#far" })));
    assert!(
        tools.page("scrollY").parse::<f64>().expect("a number") > 500.0,
        "the element was scrolled into view"
    );
    // Already in view, the same element is the same picture; a clip measured before the scroll would differ.
    let second = image_of(&tools.call("browser_take_screenshot", json!({ "target": "#far" })));
    assert_eq!(first, second);
}

#[test]
fn resize_and_emulated_media_hold_across_calls_and_reset_with_null() {
    if common::skip() {
        return;
    }
    let mut tools = Tools::on_tools_page();
    let words = tools.ok("browser_resize", json!({ "width": 800, "height": 600 }));
    assert!(
        words.contains("Tools fixture") || words.contains("(current)"),
        "{words}"
    );
    assert_eq!(tools.page("innerWidth + 'x' + innerHeight"), "800x600");
    if cfg!(target_os = "macos") && common::gap("WebKit cannot emulate reduced motion") {
        return;
    }
    let dark = "matchMedia('(prefers-color-scheme: dark)').matches";
    let both = "matchMedia('(prefers-color-scheme: dark)').matches + '|' + matchMedia('(prefers-reduced-motion: reduce)').matches";
    // What the PC itself prefers is the baseline a reset goes back to (it may well be dark).
    let own = tools.page(dark);
    tools.ok(
        "browser_emulate_media",
        json!({ "colorScheme": "dark", "reducedMotion": "reduce" }),
    );
    assert_eq!(tools.page(both), "true|true");
    tools.ok("browser_emulate_media", json!({ "colorScheme": "light" }));
    assert_eq!(
        tools.page(both),
        "false|true",
        "a later call that sets one keeps the other"
    );
    // null resets one override to the PC's own preference and still keeps the other.
    tools.ok("browser_emulate_media", json!({ "colorScheme": null }));
    assert_eq!(tools.page(both), format!("{own}|true"));
    tools.ok("browser_emulate_media", json!({ "media": "print" }));
    assert_eq!(tools.page("matchMedia('print').matches"), "true");
    tools.ok(
        "browser_emulate_media",
        json!({ "media": null, "reducedMotion": null }),
    );
    assert_eq!(tools.page("matchMedia('print').matches"), "false");
}

#[test]
fn an_element_that_is_covered_is_refused_instead_of_clicked_through() {
    if common::skip() {
        return;
    }
    let mut tools = Tools::on_tools_page();
    tools.page("cover(true); 'covered'");
    let words = tools.refused("browser_click", json!({ "target": "#save" }));
    assert!(words.contains("covers"), "{words}");
    assert_eq!(
        tools.page("document.getElementById('clicks').value"),
        "0",
        "nothing was clicked"
    );
    tools.page("cover(false); 'open'");
    tools.ok("browser_click", json!({ "target": "#save" }));
    assert_eq!(tools.page("document.getElementById('clicks').value"), "1");
}

#[test]
fn cancelling_a_running_tool_stops_it_before_its_next_step() {
    if common::skip() {
        return;
    }
    let mut tools = Tools::on_tools_page();
    let waiting = tools.start("browser_wait_for", json!({ "time": 15 }));
    tools.rig.ui.settle(Duration::from_millis(600));
    assert!(waiting.borrow().is_none(), "the tool is still waiting");
    tools.cancel();
    let reply = tools.finish(&waiting);
    assert!(
        reply.is_error && reply.words().contains("cancelled"),
        "{}",
        reply.words()
    );
    // The shared page is untouched, and the next tool works.
    assert!(!tools.call("browser_snapshot", json!({})).is_error);
}

#[test]
fn cancelling_leaves_an_open_dialog_for_handle_dialog() {
    if common::skip() {
        return;
    }
    let mut tools = Tools::on_tools_page();
    tools.ok("browser_click", json!({ "target": "#alert" }));
    tools.rig.ui.settle(Duration::from_millis(500));
    let waiting = tools.start("browser_wait_for", json!({ "time": 15 }));
    tools.rig.ui.settle(Duration::from_millis(300));
    tools.cancel();
    assert!(tools.finish(&waiting).words().contains("cancelled"));
    assert!(
        tools
            .ok("browser_snapshot", json!({}))
            .contains("Page dialog (alert)"),
        "the dialog is still open"
    );
    tools.ok("browser_handle_dialog", json!({ "accept": true }));
}

#[test]
fn a_queued_navigation_is_cancelled_before_it_runs() {
    if common::skip() {
        return;
    }
    let mut tools = Tools::on_tools_page();
    let other = tools.rig.server.url("tools2.html");
    // The first tool holds the bot's turn; the navigation waits behind it.
    let holding = tools.start("browser_wait_for", json!({ "time": 15 }));
    tools.rig.ui.settle(Duration::from_millis(300));
    let queued = tools.start("browser_navigate", json!({ "url": other }));
    tools.rig.ui.settle(Duration::from_millis(300));
    assert!(queued.borrow().is_none(), "the navigation is queued");
    tools.cancel();
    let navigation = tools.finish(&queued);
    assert!(
        navigation.is_error && navigation.words().contains("cancelled"),
        "{}",
        navigation.words()
    );
    tools.finish(&holding);
    assert!(
        tools.page("location.pathname").ends_with("tools.html"),
        "the page never navigated: {}",
        tools.page("location.href")
    );
}

#[test]
fn a_drag_in_progress_releases_the_button_when_the_person_takes_control() {
    if common::skip() {
        return;
    }
    let mut tools = Tools::on_tools_page();
    let drag = tools.start(
        "browser_drag",
        json!({ "startTarget": "#from", "endTarget": "#to" }),
    );
    // Wait until the button is down and the pointer moving, then take the browser.
    let mut waited = Duration::ZERO;
    while !tools
        .page("document.getElementById('dragged').value")
        .starts_with("move:")
    {
        assert!(waited < Duration::from_secs(10), "the drag never began");
        tools.rig.ui.settle(Duration::from_millis(5));
        waited += Duration::from_millis(5);
    }
    tools
        .rig
        .exec_state("alpha", json!({ "kind": "control", "control": "human" }));
    tools.finish(&drag);
    let seen = tools.page("document.getElementById('dragged').value");
    assert!(
        seen.starts_with("up-on:"),
        "the page saw the button go up, not stay held: {seen}"
    );
}

#[test]
fn a_person_taking_control_discards_what_the_bot_knew_of_the_page() {
    if common::skip() {
        return;
    }
    let mut tools = Tools::on_tools_page();
    let save = tools.ref_of("Save");
    tools
        .rig
        .exec_state("alpha", json!({ "kind": "control", "control": "human" }));
    tools
        .rig
        .exec_state("alpha", json!({ "kind": "control", "control": "bot" }));
    let words = tools.refused("browser_click", json!({ "ref": save }));
    assert!(
        words.contains("stale") || words.contains("another tab"),
        "refs do not survive a person's turn: {words}"
    );
}

#[test]
fn an_unknown_tool_or_bad_arguments_are_refused_in_words() {
    if common::skip() {
        return;
    }
    let mut tools = Tools::on_tools_page();
    assert!(
        tools
            .refused("browser_run_code", json!({}))
            .contains("Unsupported")
    );
    assert!(
        tools
            .refused("browser_click", json!({ "ref": "x", "shell": "bad" }))
            .contains("Invalid arguments")
    );
}

/// The Duet run's end-to-end session on real sites (plan B2): the Duet agent plays the model. Each tool call is one JSON
/// line (`{"name": "browser_snapshot", "args": {}}`) appended to `<dir>/steps.jsonl`; its answer goes to `<dir>/<n>.txt`
/// with how long it took. A line `"done"` ends the session (so does 30 minutes). Only with `TJOMMIE_WEBKIT_DRIVE=<dir>`.
#[cfg(target_os = "macos")]
#[test]
fn a_session_driven_step_by_step_for_the_duet_run() {
    let Some(dir) = std::env::var_os("TJOMMIE_WEBKIT_DRIVE").map(std::path::PathBuf::from) else {
        return;
    };
    if common::skip() {
        return;
    }
    let mut tools = Tools::new();
    tools.rig.open("alpha");
    let steps = dir.join("steps.jsonl");
    let deadline = std::time::Instant::now() + Duration::from_secs(30 * 60);
    let mut done = 0usize;
    while std::time::Instant::now() < deadline {
        let text = std::fs::read_to_string(&steps).unwrap_or_default();
        let Some(line) = text
            .lines()
            .filter(|line| !line.trim().is_empty())
            .nth(done)
        else {
            tools.rig.ui.settle(Duration::from_millis(200));
            continue;
        };
        if line.trim().trim_matches('"') == "done" {
            return;
        }
        done += 1;
        let started = std::time::Instant::now();
        let (error, words) = match serde_json::from_str::<NativeBrowserToolCommand>(line) {
            Ok(command) => {
                let (automation, bot) = (tools.automation.clone(), tools.rig.bot("alpha"));
                let reply = tools
                    .rig
                    .ui
                    .run(async move { automation.run(&bot, &command).await });
                let images = reply
                    .content
                    .iter()
                    .filter(|item| matches!(item, ToolContent::Image { .. }))
                    .count();
                (
                    reply.is_error,
                    format!("images: {images}\n\n{}", reply.words()),
                )
            }
            Err(error) => (true, format!("not a tool call: {error}")),
        };
        let took = started.elapsed().as_millis();
        std::fs::write(
            dir.join(format!("{done}.txt")),
            format!("ms: {took}\nerror: {error}\n{words}\n"),
        )
        .expect("write the answer");
    }
}

#[cfg(target_os = "macos")]
#[test]
fn a_page_whose_last_resource_never_loads_still_navigates_with_its_snapshot() {
    if common::skip() {
        return;
    }
    let mut tools = Tools::on_tools_page();
    let slow = tools.rig.server.url("slow-load.html");
    let began = std::time::Instant::now();
    let loaded = tools.ok("browser_navigate", json!({ "url": slow }));
    assert!(
        began.elapsed() < Duration::from_secs(15),
        "the navigation ended on the parsed document, not the hanging picture: {:?}",
        began.elapsed()
    );
    assert!(loaded.contains("Title: \"Slow page\""), "{loaded}");
    assert!(
        loaded.contains("Slow page"),
        "the page's words are in the answer: {loaded}"
    );
}

#[cfg(target_os = "macos")]
#[test]
fn a_click_that_opens_a_slow_page_answers_with_the_new_page_in_good_time() {
    if common::skip() {
        return;
    }
    let mut tools = Tools::on_tools_page();
    let results = tools.rig.server.url("results.html");
    tools.ok("browser_navigate", json!({ "url": results }));
    // The article's server takes a second to answer and its picture never comes, as on a news site.
    let began = std::time::Instant::now();
    let opened = tools.ok("browser_click", json!({ "target": "#first" }));
    let took = began.elapsed();
    assert!(
        took < Duration::from_secs(10),
        "the click ended on the parsed article, not its hanging picture: {took:?}"
    );
    assert!(
        opened.contains("Title: \"Late article\"") && opened.contains("The article's words"),
        "the answer is the page the click opened, not the results: {opened}"
    );
}

#[cfg(target_os = "macos")]
#[test]
fn the_snapshot_header_is_the_pages_own_address_and_title() {
    if common::skip() {
        return;
    }
    let mut tools = Tools::on_tools_page();
    // A page that is still loading (its picture never comes): the header already names it.
    let slow = tools.rig.server.url("slow-load.html");
    tools.page(&format!("location.href = {}; 'going'", json!(slow)));
    tools.wait_page("the slow page", "location.pathname", "/slow-load.html");
    let snapshot = tools.ok("browser_snapshot", json!({}));
    assert!(snapshot.contains("slow-load.html"), "{snapshot}");
    assert!(snapshot.contains("Title: \"Slow page\""), "{snapshot}");
    // A move within the document and a title set by script show at once.
    tools.page(
        "history.pushState({}, '', 'moved-within.html'); document.title = 'Renamed page'; 'moved'",
    );
    let snapshot = tools.ok("browser_snapshot", json!({}));
    assert!(snapshot.contains("moved-within.html"), "{snapshot}");
    assert!(snapshot.contains("Title: \"Renamed page\""), "{snapshot}");
}

#[cfg(target_os = "macos")]
#[test]
fn clicks_land_on_icons_wrapped_links_shadow_buttons_and_far_links_and_a_frame_on_top_is_a_cover() {
    if common::skip() {
        return;
    }
    let mut tools = Tools::on_tools_page();
    tools.rig.load("alpha", "aim.html");
    // A button whose middle is its svg icon.
    tools.ok("browser_click", json!({ "target": "#icon" }));
    // A link that wraps: the middle of its box is between its lines, on neither.
    tools.ok("browser_click", json!({ "target": "#wrap" }));
    // A button inside an open shadow root, by its ref.
    let shadow = tools.ref_of("Shadow button");
    tools.ok("browser_click", json!({ "target": shadow }));
    // A link far down, scrolled to below the sticky bar.
    tools.ok("browser_click", json!({ "target": "#far" }));
    assert_eq!(
        tools.page("document.getElementById('log').value"),
        "icon wrap shadow far ",
        "every click reached its element"
    );
    // A same-origin frame on top: its document is another JavaScript world, and it is a cover, not a failure.
    let words = tools.refused("browser_click", json!({ "target": "#under" }));
    assert!(words.contains("covers"), "{words}");
    assert!(!words.contains("JavaScript world"), "{words}");
    assert_eq!(
        tools.page("document.getElementById('log').value"),
        "icon wrap shadow far ",
        "nothing was clicked through the frame"
    );
}

#[cfg(target_os = "macos")]
#[test]
fn enter_in_a_form_without_a_submit_button_sends_the_form() {
    if common::skip() {
        return;
    }
    let mut tools = Tools::on_tools_page();
    tools.rig.load("alpha", "implicit-submit.html");
    tools.ok(
        "browser_type",
        json!({ "target": "#query", "text": "plain words", "submit": true }),
    );
    tools.wait_page(
        "the form to be sent",
        "location.pathname",
        "/submitted.html",
    );
    assert_eq!(tools.page("location.search"), "?query=plain+words");
}

/// The ref on the first line of `text` that names `label`.
#[cfg(target_os = "macos")]
fn ref_in(text: &str, label: &str) -> String {
    let line = text
        .lines()
        .find(|line| line.contains(&format!("\"{label}\"")))
        .unwrap_or_else(|| panic!("no {label:?} in:\n{text}"));
    let after = line.split("[ref=").nth(1).expect("a ref");
    after.split(']').next().expect("a ref end").to_string()
}

#[cfg(target_os = "macos")]
#[test]
fn a_snapshot_lists_frames_and_their_refs_reach_inside_them_wherever_chrome_runs_them() {
    if common::skip() || common::gap("WebKit snapshots leave out frames") {
        return;
    }
    let mut tools = Tools::on_tools_page();
    // The second frame is from another origin: Chrome may run it in a process of its own, or keep it in the page's.
    let other = common::FixtureServer::start();
    tools
        .rig
        .load("alpha", &format!("frames.html?port={}", other.port));
    let mut snapshot = String::new();
    for _ in 0..50 {
        snapshot = tools.ok("browser_snapshot", json!({}));
        if snapshot.contains("\"Accept local\"") && snapshot.contains("\"Password remote\"") {
            break;
        }
        tools.rig.ui.settle(Duration::from_millis(200));
    }
    for name in ["local", "remote"] {
        for label in ["Accept", "Field", "Password"] {
            assert!(
                snapshot.contains(&format!("\"{label} {name}\"")),
                "{label} {name} is listed:\n{snapshot}"
            );
        }
    }
    assert!(
        !snapshot.contains("FRAME-NEVER-EXPOSE"),
        "a password's value is never shown, in a frame either:\n{snapshot}"
    );
    for name in ["local", "remote"] {
        let accept = ref_in(&snapshot, &format!("Accept {name}"));
        let field = ref_in(&snapshot, &format!("Field {name}"));
        tools.ok("browser_hover", json!({ "target": accept }));
        tools.ok("browser_click", json!({ "target": accept }));
        tools.ok(
            "browser_type",
            json!({ "target": field, "text": "plain words" }),
        );
        tools.ok("browser_press_key", json!({ "key": "Enter" }));
        tools.ok(
            "browser_fill_form",
            json!({ "fields": [{ "name": "field", "type": "textbox", "target": field, "value": "form words" }] }),
        );
        let heard = format!(
            "['hovered', 'clicked', 'value plain words', 'enter', 'value form words'].every((what) => said.includes('{name}:' + what))"
        );
        tools.wait_page(
            &format!("the {name} frame to hear its input"),
            &format!("String({heard})"),
            "true",
        );
    }
    let snapshot = tools.ok("browser_snapshot", json!({}));
    assert!(
        !snapshot.contains("FRAME-NEVER-EXPOSE"),
        "the password's value stays hidden:\n{snapshot}"
    );
    // A frame that is gone takes its refs with it; so does a new document.
    let remote = ref_in(&snapshot, "Accept remote");
    let local = ref_in(&snapshot, "Accept local");
    tools.page("document.getElementById('remote').remove(); 'gone'");
    let words = tools.refused("browser_click", json!({ "target": remote }));
    assert!(
        words.contains("stale") || words.contains("detached"),
        "{words}"
    );
    tools
        .rig
        .load("alpha", &format!("frames.html?port={}", other.port));
    let words = tools.refused("browser_click", json!({ "target": local }));
    assert!(words.contains("stale"), "{words}");
}

#[cfg(target_os = "macos")]
#[test]
fn a_cut_snapshot_lists_a_late_dialog_first_and_find_reaches_past_the_cut() {
    if common::skip()
        || common::gap("WebKit is not checked for cut snapshots, named covers and settled answers")
    {
        return;
    }
    let mut tools = Tools::on_tools_page();
    tools.rig.load("alpha", "long-dialog.html");
    let snapshot = tools.ok("browser_snapshot", json!({}));
    let moved = snapshot
        .find("Moved up")
        .unwrap_or_else(|| panic!("the dialog is moved up:\n{snapshot}"));
    let dialog = snapshot.find("dialog \"Consent\"").expect("the dialog");
    let page = snapshot.find("Item 1\"").expect("the page");
    assert!(moved < dialog && dialog < page, "{snapshot}");
    assert!(snapshot.contains("\"Agree\""), "{snapshot}");
    assert!(snapshot.contains("[Snapshot cut: "), "{snapshot}");
    assert!(snapshot.contains("moved up to the top"), "{snapshot}");
    let agree = ref_in(&snapshot, "Agree");
    tools.ok("browser_click", json!({ "target": agree }));
    // Far past the cut: found, and clickable at once.
    let found = tools.ok("browser_find", json!({ "text": "Last item" }));
    let last = ref_in(&found, "Last item");
    tools.ok("browser_click", json!({ "target": last }));
    let found = tools.ok("browser_find", json!({ "text": "Item 5150" }));
    assert!(found.contains("\"Item 5150\""), "{found}");
    assert_eq!(
        tools.page("document.getElementById('log').value"),
        "agree last "
    );
}

#[cfg(target_os = "macos")]
#[test]
fn a_covered_click_names_the_cover_with_a_ref_that_dismisses_it() {
    if common::skip()
        || common::gap("WebKit is not checked for cut snapshots, named covers and settled answers")
    {
        return;
    }
    let mut tools = Tools::on_tools_page();
    tools.rig.load("alpha", "covered.html");
    let words = tools.refused("browser_click", json!({ "target": "#target" }));
    for part in [
        "div#consent",
        "We use cookies",
        "a banner",
        "[ref=",
        "Dismiss or answer it first, then retry.",
    ] {
        assert!(words.contains(part), "{part:?} in: {words}");
    }
    let cover = words
        .split("[ref=")
        .nth(1)
        .and_then(|after| after.split(']').next())
        .expect("the cover's ref")
        .to_string();
    tools.ok("browser_click", json!({ "target": cover }));
    tools.ok("browser_click", json!({ "target": "#target" }));
    assert_eq!(
        tools.page("document.getElementById('log').value"),
        "dismissed read "
    );
}

#[cfg(target_os = "macos")]
#[test]
fn a_click_that_moves_within_the_document_answers_with_the_new_address_title_and_tree() {
    if common::skip()
        || common::gap("WebKit is not checked for cut snapshots, named covers and settled answers")
    {
        return;
    }
    let mut tools = Tools::on_tools_page();
    tools.rig.load("alpha", "push-state.html");
    let answer = tools.ok("browser_click", json!({ "target": "#next" }));
    assert!(answer.contains("push-next.html"), "{answer}");
    assert!(answer.contains("Title: \"Second view\""), "{answer}");
    assert!(answer.contains("Second view heading"), "{answer}");
    assert!(answer.contains("\"Back again\""), "{answer}");
    assert!(!answer.contains("\"Next view\""), "{answer}");
}

/// The ref on the first line of `text` that has all of `parts`.
#[cfg(target_os = "macos")]
fn ref_on(text: &str, parts: &[&str]) -> String {
    let line = text
        .lines()
        .find(|line| parts.iter().all(|part| line.contains(part)) && line.contains("[ref="))
        .unwrap_or_else(|| panic!("no line with {parts:?} in:\n{text}"));
    let after = line.split("[ref=").nth(1).expect("a ref");
    after.split(']').next().expect("a ref end").to_string()
}

#[cfg(target_os = "macos")]
#[test]
fn a_text_ref_acts_on_its_element_and_a_block_in_a_link_takes_a_click() {
    if common::skip()
        || common::gap("WebKit is not checked for cut snapshots, named covers and settled answers")
    {
        return;
    }
    let mut tools = Tools::on_tools_page();
    tools.rig.load("alpha", "polish.html");
    // The text itself (a StaticText line), not its paragraph.
    let found = tools.ok("browser_find", json!({ "text": "Plain words to click" }));
    let text = ref_on(&found, &["StaticText", "\"Plain words to click\""]);
    for (tool, args) in [
        ("browser_hover", json!({ "target": text })),
        ("browser_click", json!({ "target": text })),
    ] {
        let reply = tools.call(tool, args.clone());
        let words = reply.words();
        assert!(!reply.is_error, "{tool} {args}: {words}");
        assert!(!words.contains("TypeError"), "{words}");
    }
    let found = tools.ok("browser_find", json!({ "text": "Block inside a link" }));
    let link = ref_on(&found, &["link", "\"Block inside a link\""]);
    let reply = tools.call("browser_click", json!({ "target": link }));
    let words = reply.words();
    assert!(!reply.is_error, "{words}");
    assert!(!words.contains("(-32000)"), "{words}");
    assert_eq!(
        tools.page("document.getElementById('log').value"),
        "over text wrapped "
    );
}

#[cfg(target_os = "macos")]
#[test]
fn a_moved_up_dialog_lists_its_buttons_before_its_long_text_and_one_in_a_frame_too() {
    if common::skip()
        || common::gap("WebKit is not checked for cut snapshots, named covers and settled answers")
    {
        return;
    }
    let mut tools = Tools::on_tools_page();
    tools.rig.load("alpha", "long-consent.html");
    let mut snapshot = String::new();
    for _ in 0..50 {
        snapshot = tools.ok("browser_snapshot", json!({}));
        if snapshot.contains("\"Save partners\"") {
            break;
        }
        tools.rig.ui.settle(Duration::from_millis(200));
    }
    let page = snapshot
        .find("\nPage:")
        .unwrap_or_else(|| panic!("the dialogs are moved up:\n{snapshot}"));
    for label in ["\"Accept all\"", "\"Reject all\"", "\"Save partners\""] {
        let at = snapshot
            .find(label)
            .unwrap_or_else(|| panic!("{label} is listed:\n{snapshot}"));
        assert!(at < page, "{label} is listed with its dialog:\n{snapshot}");
    }
    assert!(
        snapshot.find("\"Accept all\"") < snapshot.find("Purpose 1 says"),
        "buttons come before the dialog's text:\n{snapshot}"
    );
    let reject = ref_in(&snapshot, "Reject all");
    tools.ok("browser_click", json!({ "target": reject }));
    let save = ref_in(&snapshot, "Save partners");
    tools.ok("browser_click", json!({ "target": save }));
    assert_eq!(
        tools.page("document.getElementById('log').value"),
        "reject "
    );
    tools.wait_page(
        "the frame's button to take the click",
        "document.getElementById('partners').contentDocument.getElementById('save').textContent",
        "Saved partners",
    );
}

#[cfg(target_os = "macos")]
#[test]
fn a_checkbox_that_does_not_show_is_clicked_through_its_label_or_in_the_page() {
    if common::skip()
        || common::gap("WebKit is not checked for cut snapshots, named covers and settled answers")
    {
        return;
    }
    let mut tools = Tools::on_tools_page();
    tools.rig.load("alpha", "polish.html");
    let snapshot = tools.ok("browser_snapshot", json!({}));
    // A label with no text of its own is named after its input.
    let night = snapshot
        .lines()
        .find(|line| line.contains("\"Night mode\"") && !line.contains("checkbox"))
        .unwrap_or_else(|| panic!("a named label line:\n{snapshot}"));
    assert!(night.contains("[ref="), "{night}");
    let checked = |tools: &mut Tools, id: &str| {
        tools.page(&format!("String(document.getElementById('{id}').checked)"))
    };
    let labelled = ref_on(&snapshot, &["checkbox", "\"Hidden with label\""]);
    tools.ok("browser_click", json!({ "target": labelled }));
    assert_eq!(checked(&mut tools, "with-label"), "true");
    tools.ok(
        "browser_fill_form",
        json!({ "fields": [{ "name": "box", "type": "checkbox", "target": labelled, "value": "false" }] }),
    );
    assert_eq!(checked(&mut tools, "with-label"), "false");
    let switch = ref_on(&snapshot, &["checkbox", "\"Night mode\""]);
    tools.ok("browser_click", json!({ "target": switch }));
    assert_eq!(checked(&mut tools, "switch"), "true");
    let lonely = ref_on(&snapshot, &["checkbox", "\"Lonely box\""]);
    tools.ok("browser_click", json!({ "target": lonely }));
    assert_eq!(checked(&mut tools, "lonely"), "true");
}

#[cfg(target_os = "macos")]
#[test]
fn a_backdrop_cover_is_named_by_its_dialog_with_a_ref_a_click_takes() {
    if common::skip()
        || common::gap("WebKit is not checked for cut snapshots, named covers and settled answers")
    {
        return;
    }
    let mut tools = Tools::on_tools_page();
    tools.rig.load("alpha", "backdrop.html");
    let words = tools.refused("browser_click", json!({ "target": "#under" }));
    for part in ["div#settings", "Cookie settings", "a dialog", "[ref="] {
        assert!(words.contains(part), "{part:?} in: {words}");
    }
    assert!(!words.contains("div#shade"), "{words}");
    let cover = words
        .split("[ref=")
        .nth(1)
        .and_then(|after| after.split(']').next())
        .expect("the cover's ref")
        .to_string();
    tools.ok("browser_click", json!({ "target": cover }));
    let allow = tools.ref_of("Allow");
    tools.ok("browser_click", json!({ "target": allow }));
    tools.ok("browser_click", json!({ "target": "#under" }));
    assert_eq!(
        tools.page("document.getElementById('log').value"),
        "allowed read "
    );
}

/// The ref in a refusal's words.
#[cfg(target_os = "macos")]
fn cover_ref(words: &str) -> String {
    words
        .split("[ref=")
        .nth(1)
        .and_then(|after| after.split(']').next())
        .unwrap_or_else(|| panic!("the cover's ref in: {words}"))
        .to_string()
}

#[cfg(target_os = "macos")]
#[test]
fn a_click_under_a_link_of_its_own_card_lands_on_that_link_and_says_so() {
    if common::skip()
        || common::gap("WebKit is not checked for cut snapshots, named covers and settled answers")
    {
        return;
    }
    let mut tools = Tools::on_tools_page();
    // A link stretched over the card (absolute, then an ::after), and an empty overlay in a slideshow link.
    for (headline, story) in [
        ("First story headline words", "story=first"),
        ("Second story headline words", "story=second"),
    ] {
        tools.rig.load("alpha", "cards.html");
        let found = tools.ok("browser_find", json!({ "text": headline }));
        let text = ref_on(&found, &["StaticText", &format!("\"{headline}\"")]);
        let answer = tools.ok("browser_click", json!({ "target": text }));
        assert!(answer.contains("The click landed on a link ("), "{answer}");
        assert!(answer.contains(story), "{answer}");
    }
    tools.rig.load("alpha", "cards.html");
    let answer = tools.ok("browser_click", json!({ "target": "#headline" }));
    assert!(answer.contains("story=lead"), "{answer}");
    assert!(!answer.contains("covers the target"), "{answer}");
}

#[cfg(target_os = "macos")]
#[test]
fn a_fixed_bar_over_a_link_of_the_same_card_is_still_a_cover_to_dismiss() {
    if common::skip()
        || common::gap("WebKit is not checked for cut snapshots, named covers and settled answers")
    {
        return;
    }
    let mut tools = Tools::on_tools_page();
    tools.rig.load("alpha", "fixed-bar.html");
    let words = tools.refused("browser_click", json!({ "target": "#story" }));
    for part in [
        "a#bar",
        "Support the site",
        "a banner",
        "[ref=",
        "Dismiss or answer it first, then retry.",
    ] {
        assert!(words.contains(part), "{part:?} in: {words}");
    }
}

#[cfg(target_os = "macos")]
#[test]
fn a_backdrop_is_named_by_the_dialog_stacked_above_it_never_one_below() {
    if common::skip()
        || common::gap("WebKit is not checked for cut snapshots, named covers and settled answers")
    {
        return;
    }
    let mut tools = Tools::on_tools_page();
    // Banner 100, backdrop 200, preference dialog 300: the preference dialog is named.
    tools.rig.load("alpha", "shaded.html");
    let words = tools.refused("browser_click", json!({ "target": "#under" }));
    for part in ["div#prefs", "Preference centre", "a dialog", "[ref="] {
        assert!(words.contains(part), "{part:?} in: {words}");
    }
    assert!(!words.contains("div#banner"), "{words}");
    tools.ok("browser_click", json!({ "target": cover_ref(&words) }));
    // Banner 400 above the backdrop, preference dialog 150 below it: the banner is named.
    tools.page("document.getElementById('banner').style.zIndex = '400'; document.getElementById('prefs').style.zIndex = '150'; 'ok'");
    let words = tools.refused("browser_click", json!({ "target": "#under" }));
    for part in ["div#banner", "Site notice", "a dialog", "[ref="] {
        assert!(words.contains(part), "{part:?} in: {words}");
    }
    assert!(!words.contains("Preference centre"), "{words}");
    tools.ok("browser_click", json!({ "target": cover_ref(&words) }));
    // No dialog above the backdrop: the backdrop itself is named, as an overlay.
    tools.page("document.getElementById('banner').style.zIndex = '50'; 'ok'");
    let words = tools.refused("browser_click", json!({ "target": "#under" }));
    for part in [
        "div#shade",
        "an overlay",
        "[ref=",
        "Dismiss or answer it first",
    ] {
        assert!(words.contains(part), "{part:?} in: {words}");
    }
    assert!(
        !tools
            .page("document.getElementById('log').value")
            .contains("read")
    );
}
