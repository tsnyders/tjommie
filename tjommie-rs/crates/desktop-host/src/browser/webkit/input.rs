//! `Input.*` on WebKit (plan §2 table): real `NSEvent`s handed straight to the page view's responder methods, so the
//! page sees trusted events and the window never has to be key for real. Hover goes through the private
//! `_simulateMouseMove:`; a drag holds the swizzled `pressedMouseButtons`. Cmd (or Ctrl, as the tools send on Windows)
//! with A, C, V, X, Z, Y are the editing actions, as a person's menu would send them. A wheel is a script fallback.
//!
//! A person's own input on the desktop panel (plan B3, [`person`]) comes as the native event it was and is handed to
//! the page the same way; their wheel keeps its `CGEvent`, so trackpad phases and momentum survive.

use std::ffi::CStr;
use std::time::Duration;

use block2::RcBlock;

use objc2::MainThreadMarker;
use objc2::msg_send;
use objc2::rc::Retained;
use objc2::runtime::{AnyObject, MessageReceiver as _, Sel};
use objc2_app_kit::{NSEvent, NSEventModifierFlags, NSEventType, NSScreen};
use objc2_core_foundation::{CFData, CGPoint};
use objc2_core_graphics::{CGEvent, CGEventField};
use objc2_foundation::{NSNotFound, NSPoint, NSProcessInfo, NSRange, NSString};
use serde::Deserialize;

use super::page::Page;
use super::wire::{MouseEvent, PersonInput};
use super::{rt, spi};

const ALT: u32 = 1;
const CTRL: u32 = 2;
const META: u32 = 4;
const SHIFT: u32 = 8;

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct MouseParams {
    #[serde(rename = "type")]
    kind: String,
    x: f64,
    y: f64,
    #[serde(default)]
    modifiers: u32,
    #[serde(default)]
    button: Option<String>,
    #[serde(default)]
    buttons: Option<usize>,
    #[serde(default)]
    click_count: Option<isize>,
    #[serde(default)]
    delta_x: f64,
    #[serde(default)]
    delta_y: f64,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct KeyParams {
    #[serde(rename = "type")]
    kind: String,
    #[serde(default)]
    modifiers: u32,
    #[serde(default)]
    key: String,
    #[serde(default)]
    text: Option<String>,
}

#[derive(Deserialize)]
struct TextParams {
    text: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct CompositionParams {
    text: String,
    selection_start: usize,
    selection_end: usize,
}

fn parse<T: for<'de> Deserialize<'de>>(params: &str) -> Result<T, String> {
    serde_json::from_str(params).map_err(|error| format!("bad parameters: {error}"))
}

fn flags(modifiers: u32) -> NSEventModifierFlags {
    let mut flags = NSEventModifierFlags::empty();
    if modifiers & ALT != 0 {
        flags |= NSEventModifierFlags::Option;
    }
    if modifiers & CTRL != 0 {
        flags |= NSEventModifierFlags::Control;
    }
    if modifiers & META != 0 {
        flags |= NSEventModifierFlags::Command;
    }
    if modifiers & SHIFT != 0 {
        flags |= NSEventModifierFlags::Shift;
    }
    flags
}

fn uptime() -> f64 {
    NSProcessInfo::processInfo().systemUptime()
}

fn window_number(page: &Page) -> isize {
    page.view.window().map_or(0, |window| window.windowNumber())
}

/// A page point (CSS pixels from the top left) in the window's coordinates (points from the bottom left). The view's
/// own height, since the panel sizes the page (B3).
fn point(page: &Page, x: f64, y: f64) -> NSPoint {
    NSPoint::new(x, page.view.frame().size.height - y)
}

fn mouse_event(
    page: &Page,
    kind: NSEventType,
    at: NSPoint,
    modifiers: u32,
    clicks: isize,
) -> Result<Retained<NSEvent>, String> {
    NSEvent::mouseEventWithType_location_modifierFlags_timestamp_windowNumber_context_eventNumber_clickCount_pressure(
        kind,
        at,
        flags(modifiers),
        uptime(),
        window_number(page),
        None,
        0,
        clicks,
        1.0,
    )
    .ok_or_else(|| "AppKit made no mouse event".to_owned())
}

fn bit(button: Option<&str>) -> usize {
    match button {
        Some("left") => 1,
        Some("right") => 2,
        Some("middle") => 4,
        _ => 0,
    }
}

/// `Input.dispatchMouseEvent`.
pub(super) async fn mouse(page: &Page, params: &str) -> Result<String, String> {
    let params: MouseParams = parse(params)?;
    let at = point(page, params.x, params.y);
    let (_, _, held) = page.mouse.get();
    let button = bit(params.button.as_deref());
    let clicks = params.click_count.unwrap_or(1).max(1);
    let view = &page.view;
    match params.kind.as_str() {
        "mouseMoved" => {
            let buttons = params.buttons.unwrap_or(held);
            spi::set_pressed(buttons);
            if buttons & 1 != 0 {
                let event =
                    mouse_event(page, NSEventType::LeftMouseDragged, at, params.modifiers, 1)?;
                view.mouseDragged(&event);
                pointer_drag(page, "move", params.x, params.y).await;
            } else {
                let event = mouse_event(page, NSEventType::MouseMoved, at, params.modifiers, 0)?;
                let object: &AnyObject = view;
                if spi::responds(object, spi::HOVER) {
                    // SAFETY: the view answers `_simulateMouseMove:(NSEvent *)`.
                    let () = unsafe { msg_send![object, _simulateMouseMove: &*event] };
                } else {
                    view.mouseMoved(&event);
                }
            }
            page.mouse.set((params.x, params.y, buttons));
        }
        "mousePressed" => {
            let buttons = params.buttons.unwrap_or(held | button) | button;
            spi::set_pressed(buttons);
            page.mouse.set((params.x, params.y, buttons));
            match button {
                2 => {
                    let event = mouse_event(
                        page,
                        NSEventType::RightMouseDown,
                        at,
                        params.modifiers,
                        clicks,
                    )?;
                    view.rightMouseDown(&event);
                }
                4 => {
                    let event = mouse_event(
                        page,
                        NSEventType::OtherMouseDown,
                        at,
                        params.modifiers,
                        clicks,
                    )?;
                    view.otherMouseDown(&event);
                }
                _ => {
                    let event = mouse_event(
                        page,
                        NSEventType::LeftMouseDown,
                        at,
                        params.modifiers,
                        clicks,
                    )?;
                    view.mouseDown(&event);
                    pointer_drag(page, "down", params.x, params.y).await;
                }
            }
        }
        "mouseReleased" => {
            let buttons = held & !button;
            // WebKit reads the held buttons while it handles the release: they must already be up, or the page gets
            // no `pointerup` and keeps the pointer pressed.
            spi::set_pressed(buttons);
            match button {
                2 => {
                    let event = mouse_event(
                        page,
                        NSEventType::RightMouseUp,
                        at,
                        params.modifiers,
                        clicks,
                    )?;
                    view.rightMouseUp(&event);
                }
                4 => {
                    let event = mouse_event(
                        page,
                        NSEventType::OtherMouseUp,
                        at,
                        params.modifiers,
                        clicks,
                    )?;
                    view.otherMouseUp(&event);
                }
                _ => {
                    let event =
                        mouse_event(page, NSEventType::LeftMouseUp, at, params.modifiers, clicks)?;
                    view.mouseUp(&event);
                    pointer_drag(page, "up", params.x, params.y).await;
                }
            }
            page.mouse.set((params.x, params.y, buttons));
        }
        "mouseWheel" => {
            let args = serde_json::json!({
                "x": params.x, "y": params.y, "dx": params.delta_x, "dy": params.delta_y,
            });
            page.call_js(WHEEL, &[("args", &args.to_string())])
                .await
                .map_err(|error| error.message)?;
        }
        other => return Err(format!("unknown mouse event type {other}")),
    }
    handled(page).await;
    Ok("{}".to_owned())
}

/// HTML5 drag and drop for a left-button drag: WebKit's own drag session is blocked in the helper, so `dom.js` fires
/// the drag events (untrusted) along the pointer's path. A page that only listens to mouse or pointer events is
/// unaffected; a page without the script (it failed to load) just sees no drag events.
async fn pointer_drag(page: &Page, phase: &str, x: f64, y: f64) {
    let args = serde_json::json!({ "phase": phase, "x": x, "y": y });
    let _ = page
        .call_js(POINTER_DRAG, &[("args", &args.to_string())])
        .await;
}

const POINTER_DRAG: &str = r#"
const {phase, x, y} = JSON.parse(args);
const dom = globalThis[Symbol.for('tjommie.dom')];
return JSON.stringify(dom ? dom.pointerDrag(phase, x, y) : false);
"#;

/// The longest a mouse call waits for WebKit to handle its event.
const MOUSE_WAIT: Duration = Duration::from_secs(2);

/// WebKit queues a page's mouse events and handles them later; a mouse call answers once its event is handled, as
/// CDP's does, so the next call (a script reading `:hover`, say) sees it.
async fn handled(page: &Page) {
    let object: &AnyObject = &page.view;
    if !spi::responds(object, spi::MOUSE_DONE) {
        return;
    }
    let (done, finished) = rt::completion::<()>();
    let block = RcBlock::new(move || done(()));
    // SAFETY: the view answers `_doAfterProcessingAllPendingMouseEvents:(dispatch_block_t)`; WebKit copies the block.
    let () = unsafe { msg_send![object, _doAfterProcessingAllPendingMouseEvents: &*block] };
    let _ = rt::within(MOUSE_WAIT, finished).await;
}

/// A synthetic wheel: the page's listeners see an (untrusted) `wheel`, and the nearest scroller moves unless one of
/// them cancelled it.
const WHEEL: &str = r#"
const {x, y, dx, dy} = JSON.parse(args);
let target = document.elementFromPoint(x, y) || document.scrollingElement || document.documentElement;
const wheel = new WheelEvent('wheel', {deltaX: dx, deltaY: dy, clientX: x, clientY: y, bubbles: true, cancelable: true});
if (!target.dispatchEvent(wheel)) return null;
for (let node = target; node; node = node.parentElement) {
  const style = getComputedStyle(node);
  const scrolls = /(auto|scroll|overlay)/.test(style.overflowY + style.overflowX);
  if (scrolls && (node.scrollHeight > node.clientHeight || node.scrollWidth > node.clientWidth)) {
    node.scrollBy(dx, dy);
    return null;
  }
}
window.scrollBy(dx, dy);
return null;
"#;

/// The macOS virtual key code of a key (`kVK_*`), for pages that read `keyCode`.
fn key_code(key: &str) -> u16 {
    match key {
        "Enter" => 36,
        "Tab" => 48,
        " " => 49,
        "Backspace" => 51,
        "Escape" => 53,
        "Delete" => 117,
        "Home" => 115,
        "End" => 119,
        "PageUp" => 116,
        "PageDown" => 121,
        "ArrowLeft" => 123,
        "ArrowRight" => 124,
        "ArrowDown" => 125,
        "ArrowUp" => 126,
        _ => {
            let mut chars = key.chars();
            match (chars.next().map(|c| c.to_ascii_lowercase()), chars.next()) {
                (Some(letter), None) => letter_code(letter),
                _ => 0,
            }
        }
    }
}

fn letter_code(letter: char) -> u16 {
    match letter {
        'a' => 0,
        's' => 1,
        'd' => 2,
        'f' => 3,
        'h' => 4,
        'g' => 5,
        'z' => 6,
        'x' => 7,
        'c' => 8,
        'v' => 9,
        'b' => 11,
        'q' => 12,
        'w' => 13,
        'e' => 14,
        'r' => 15,
        'y' => 16,
        't' => 17,
        'o' => 31,
        'u' => 32,
        'i' => 34,
        'p' => 35,
        'l' => 37,
        'j' => 38,
        'k' => 40,
        'n' => 45,
        'm' => 46,
        _ => 0,
    }
}

/// The characters AppKit puts in a key event for a named key (function keys use the private-use area).
fn key_chars(key: &str, text: Option<&str>) -> String {
    let special = match key {
        "Enter" => Some('\r'),
        "Tab" => Some('\t'),
        "Backspace" => Some('\u{7f}'),
        "Escape" => Some('\u{1b}'),
        "ArrowUp" => Some('\u{f700}'),
        "ArrowDown" => Some('\u{f701}'),
        "ArrowLeft" => Some('\u{f702}'),
        "ArrowRight" => Some('\u{f703}'),
        "Delete" => Some('\u{f728}'),
        "Home" => Some('\u{f729}'),
        "End" => Some('\u{f72b}'),
        "PageUp" => Some('\u{f72c}'),
        "PageDown" => Some('\u{f72d}'),
        _ => None,
    };
    match (special, text) {
        (Some(special), _) => special.to_string(),
        (None, Some(text)) if !text.is_empty() => text.to_owned(),
        (None, _) if key.chars().count() == 1 => key.to_owned(),
        _ => String::new(),
    }
}

/// The editing action a shortcut stands for: `selectAll:`, `copy:` ...
fn shortcut(modifiers: u32, key: &str) -> Option<&'static CStr> {
    if modifiers & (META | CTRL) == 0 {
        return None;
    }
    let shift = modifiers & SHIFT != 0;
    match (key.to_ascii_lowercase().as_str(), shift) {
        ("a", _) => Some(c"selectAll:"),
        ("c", _) => Some(c"copy:"),
        ("v", _) => Some(c"paste:"),
        ("x", _) => Some(c"cut:"),
        ("z", false) => Some(c"undo:"),
        ("z", true) | ("y", _) => Some(c"redo:"),
        _ => None,
    }
}

fn send_action(view: &AnyObject, action: &CStr) -> Result<(), String> {
    if !spi::responds(view, action) {
        return Err(format!("the page cannot {}", action.to_string_lossy()));
    }
    let selector = Sel::register(action);
    // SAFETY: an action method, `-(void)name:(id)sender`, with no sender.
    unsafe { view.send_message::<(*const AnyObject,), ()>(selector, (std::ptr::null(),)) };
    Ok(())
}

/// `Input.dispatchKeyEvent`.
pub(super) fn key(page: &Page, params: &str) -> Result<String, String> {
    let params: KeyParams = parse(params)?;
    let view = &page.view;
    let object: &AnyObject = view;
    if params.kind == "char" {
        insert(object, params.text.as_deref().unwrap_or(&params.key));
        return Ok("{}".to_owned());
    }
    let down = matches!(params.kind.as_str(), "keyDown" | "rawKeyDown");
    if !down && params.kind != "keyUp" {
        return Err(format!("unknown key event type {}", params.kind));
    }
    let text = if params.kind == "rawKeyDown" {
        None
    } else {
        params.text.as_deref()
    };
    let chars = NSString::from_str(&key_chars(&params.key, text));
    let (x, y, _) = page.mouse.get();
    let kind = if down {
        NSEventType::KeyDown
    } else {
        NSEventType::KeyUp
    };
    let event = NSEvent::keyEventWithType_location_modifierFlags_timestamp_windowNumber_context_characters_charactersIgnoringModifiers_isARepeat_keyCode(
        kind,
        point(page, x, y),
        flags(params.modifiers),
        uptime(),
        window_number(page),
        None,
        &chars,
        &chars,
        false,
        key_code(&params.key),
    )
    .ok_or("AppKit made no key event")?;
    // The page always sees the key itself, a shortcut included; a shortcut's editing
    // action follows it, since AppKit only runs those through the menu bar.
    if down {
        view.keyDown(&event);
        if let Some(action) = shortcut(params.modifiers, &params.key) {
            send_action(object, action)?;
        }
    } else {
        view.keyUp(&event);
    }
    Ok("{}".to_owned())
}

fn not_found() -> NSRange {
    NSRange::new(NSNotFound as usize, 0)
}

fn insert(view: &AnyObject, text: &str) {
    let text = NSString::from_str(text);
    // SAFETY: WKWebView is an `NSTextInputClient`: `insertText:(id)string replacementRange:(NSRange)`.
    let () = unsafe { msg_send![view, insertText: &*text, replacementRange: not_found()] };
}

/// `Input.insertText`: text as an input method commits it.
pub(super) fn insert_text(page: &Page, params: &str) -> Result<String, String> {
    let params: TextParams = parse(params)?;
    insert(&page.view, &params.text);
    Ok("{}".to_owned())
}

/// `Input.imeSetComposition`: marked (uncommitted) text, as an input method shows it while composing.
pub(super) fn set_composition(page: &Page, params: &str) -> Result<String, String> {
    let params: CompositionParams = parse(params)?;
    let text = NSString::from_str(&params.text);
    let selected = NSRange::new(
        params.selection_start,
        params.selection_end.saturating_sub(params.selection_start),
    );
    let view: &AnyObject = &page.view;
    // SAFETY: `NSTextInputClient`'s `setMarkedText:(id) selectedRange:(NSRange) replacementRange:(NSRange)`.
    let () = unsafe {
        msg_send![view, setMarkedText: &*text, selectedRange: selected, replacementRange: not_found()]
    };
    Ok("{}".to_owned())
}

/// A person's own input on the panel's page (plan B3): mouse and keys as `NSEvent`s on the page view, the wheel as
/// the person's `CGEvent` moved onto the page's window.
pub(super) fn person(page: &Page, input: &PersonInput) -> Result<String, String> {
    match input {
        PersonInput::Mouse {
            event,
            x,
            y,
            clicks,
            mods,
        } => person_mouse(page, *event, point(page, *x, *y), *clicks, *mods),
        // Without its `CGEvent` there is nothing WebKit can replay.
        PersonInput::Wheel { cg, .. } if cg.is_empty() => Ok(()),
        PersonInput::Wheel { x, y, cg, .. } => person_wheel(page, point(page, *x, *y), cg),
        PersonInput::Key {
            down,
            chars,
            chars_ign,
            code,
            mods,
            repeat,
        } => person_key(page, *down, chars, chars_ign, *code, *mods, *repeat),
    }?;
    Ok("{}".to_owned())
}

fn native_flags(mods: u64) -> NSEventModifierFlags {
    NSEventModifierFlags::from_bits_retain(usize::try_from(mods).unwrap_or(0))
}

fn person_mouse(
    page: &Page,
    event: MouseEvent,
    at: NSPoint,
    clicks: i64,
    mods: u64,
) -> Result<(), String> {
    let kind = match event {
        MouseEvent::Down => NSEventType::LeftMouseDown,
        MouseEvent::Up => NSEventType::LeftMouseUp,
        MouseEvent::Dragged => NSEventType::LeftMouseDragged,
        MouseEvent::Moved => NSEventType::MouseMoved,
        MouseEvent::RightDown => NSEventType::RightMouseDown,
        MouseEvent::RightUp => NSEventType::RightMouseUp,
    };
    let pressure = if matches!(event, MouseEvent::Down | MouseEvent::Dragged) {
        1.0
    } else {
        0.0
    };
    let native = NSEvent::mouseEventWithType_location_modifierFlags_timestamp_windowNumber_context_eventNumber_clickCount_pressure(
        kind,
        at,
        native_flags(mods),
        uptime(),
        window_number(page),
        None,
        0,
        isize::try_from(clicks).unwrap_or(1),
        pressure,
    )
    .ok_or("AppKit made no mouse event")?;
    let view = &page.view;
    match event {
        MouseEvent::Down => {
            spi::set_pressed(1);
            view.mouseDown(&native);
        }
        MouseEvent::Up => {
            // Up before WebKit handles the release, or the page gets no `pointerup` (as in `mouse`).
            spi::set_pressed(0);
            view.mouseUp(&native);
        }
        MouseEvent::Dragged => view.mouseDragged(&native),
        MouseEvent::RightDown => view.rightMouseDown(&native),
        MouseEvent::RightUp => view.rightMouseUp(&native),
        MouseEvent::Moved => {
            let object: &AnyObject = view;
            if spi::responds(object, spi::HOVER) {
                // SAFETY: `-_simulateMouseMove:(NSEvent *)`, checked to exist.
                let _: () = unsafe { msg_send![object, _simulateMouseMove: &*native] };
            } else {
                view.mouseMoved(&native);
            }
        }
    }
    Ok(())
}

/// Cocoa global points (origin at the bottom left of the main display) to Quartz's (origin at its top left).
fn to_quartz(mtm: MainThreadMarker, at: NSPoint) -> CGPoint {
    let height = NSScreen::screens(mtm)
        .firstObject()
        .map_or(0.0, |screen| screen.frame().size.height);
    CGPoint::new(at.x, height - at.y)
}

fn person_wheel(page: &Page, at: NSPoint, cg: &[u8]) -> Result<(), String> {
    let window = page.view.window().ok_or("the page has no window")?;
    let mtm = MainThreadMarker::from(&*window);
    let data = CFData::from_bytes(cg);
    let event = CGEvent::from_data(None, Some(&data)).ok_or("not a wheel event")?;
    CGEvent::set_location(
        Some(&event),
        to_quartz(mtm, window.convertPointToScreen(at)),
    );
    let number = i64::try_from(window.windowNumber()).unwrap_or(0);
    for field in [
        CGEventField::MouseEventWindowUnderMousePointer,
        CGEventField::MouseEventWindowUnderMousePointerThatCanHandleThisEvent,
    ] {
        CGEvent::set_integer_value_field(Some(&event), field, number);
    }
    let native = NSEvent::eventWithCGEvent(&event).ok_or("AppKit made no wheel event")?;
    page.view.scrollWheel(&native);
    Ok(())
}

fn person_key(
    page: &Page,
    down: bool,
    chars: &str,
    chars_ign: &str,
    code: u16,
    mods: u64,
    repeat: bool,
) -> Result<(), String> {
    let flags = native_flags(mods);
    let view = &page.view;
    // Cmd+C, Cmd+V ... are the page's editing actions, as the helper has no menu to turn them into actions.
    if down && flags.contains(NSEventModifierFlags::Command) {
        let shift = if flags.contains(NSEventModifierFlags::Shift) {
            SHIFT
        } else {
            0
        };
        if let Some(action) = shortcut(META | shift, chars_ign) {
            return send_action(view, action);
        }
    }
    let kind = if down {
        NSEventType::KeyDown
    } else {
        NSEventType::KeyUp
    };
    let native = NSEvent::keyEventWithType_location_modifierFlags_timestamp_windowNumber_context_characters_charactersIgnoringModifiers_isARepeat_keyCode(
        kind,
        NSPoint::new(0.0, 0.0),
        flags,
        uptime(),
        window_number(page),
        None,
        &NSString::from_str(chars),
        &NSString::from_str(chars_ign),
        repeat,
        code,
    )
    .ok_or("AppKit made no key event")?;
    if down {
        view.keyDown(&native);
    } else {
        view.keyUp(&native);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shortcuts_map_to_editing_actions_with_cmd_or_ctrl_only() {
        assert_eq!(shortcut(META, "a"), Some(c"selectAll:"));
        assert_eq!(shortcut(CTRL, "v"), Some(c"paste:"));
        assert_eq!(shortcut(META | SHIFT, "z"), Some(c"redo:"));
        assert_eq!(shortcut(0, "a"), None);
        assert_eq!(shortcut(SHIFT, "c"), None);
    }

    #[test]
    fn named_keys_carry_appkit_characters_and_codes() {
        assert_eq!(key_chars("Enter", Some("\r")), "\r");
        assert_eq!(key_chars("ArrowLeft", None), "\u{f702}");
        assert_eq!(key_chars("a", Some("A")), "A");
        assert_eq!(key_chars("Shift", None), "");
        assert_eq!(key_code("Enter"), 36);
        assert_eq!(key_code("K"), 40);
    }
}
