//! A tool at work on a page: the typed DevTools calls, element lookup by ref or CSS target, the actionability checks
//! (visible, enabled, stable, not covered), and the input a tool sends (`native-browser-automation.ts`: `evaluate`,
//! `element`, `box`, `actionable`, `key`, `click`, `fill`, `select`). WebView2 has no `sendInputEvent`, so input is
//! injected through the DevTools protocol, as the engine does for the person's own.

use std::rc::Rc;
use std::time::{Duration, Instant};

use protocol::browser::{BrowserControl, KeyAction};
use serde::de::DeserializeOwned;

use super::args::Button;
use super::page::Page;
use super::protocol::{
    ArgValue, CallArgument, CallFunctionOn, CallFunctionOnParams, DomDescribeNode, DomGetBoxModel,
    DomGetNodeForLocation, DomResolveNode, Evaluate, EvaluateParams, EvaluateReply,
    NodeForLocationParams, ObjectIdParams, PageGetLayoutMetrics, Readiness, RemoteObject,
    RemoteObjectRef, ResolveNodeParams, Scalar,
};
use super::reply::{ToolError, bounded};
use super::session::{ACTION, Context};
use crate::browser::cdp::{
    DispatchMouseParams, InputDispatchKeyEvent, InputDispatchMouseEvent, InputInsertText,
    InsertTextParams, Method, MouseEventType, NoParams, PointerButton,
};
use crate::browser::engine::TabHandle;
use crate::browser::{BotIdentity, keys};

/// The group the page objects of a tool call are kept in, and released together.
pub const GROUP: &str = "tjommie-tools";

/// What a tool needs to know about an element before it sends input to it.
const PROBE: &str = r#"function(editable) {
  if (!this.isConnected) return {error:'The element detached; take a fresh snapshot.'};
  if (this.disabled || this.getAttribute('aria-disabled') === 'true' || this.closest('[inert]')) return {error:'The element is disabled.'};
  if (editable && (this.readOnly || !(this instanceof HTMLInputElement || this instanceof HTMLTextAreaElement || this.isContentEditable))) return {error:'The element is not editable.'};
  const style = getComputedStyle(this); const rect = this.getBoundingClientRect();
  if (style.visibility === 'hidden' || style.display === 'none' || !rect.width || !rect.height) return {error:'The element is not visible.'};
  this.scrollIntoView({block:'center',inline:'center',behavior:'instant'});
  return {ok:true};
}"#;
const CONTAINS: &str = "function(hit) { return this === hit || this.contains(hit) || (hit && hit.getRootNode && hit.getRootNode().host === this); }";
/// Where input to the element lands, worked out in the page on the element itself (`this`, no other page object, so
/// nothing crosses into another frame's JavaScript world): the middle of the first of its line boxes that shows in the
/// viewport (a link that wraps onto two lines has two), and whether something else is on top there. The hit test goes
/// down through open shadow roots, and a hit inside the element (its svg icon, its shadow tree, a slotted child) counts
/// as the element. No visible box gives `null`; no hit at the point gives `covered: false`, and the click goes there.
/// An element in a frame says so (`framed`): its point is the frame's, and the browser turns it into the page's.
/// A hit on a link of the target's own card is no cover (`card`, the link's name or `null`): the hit is, or is in, a
/// link or button that is in no dialog, banner, aside or fixed or sticky layer, and the nearest element it and the
/// target share is no `body`, `html` or `main` and at most 8 steps up from each (or the link has the target's name or
/// address). A person's click there lands on that link too, so the click goes there and says which link.
#[cfg(target_os = "macos")]
const AIM: &str = r#"function(text) {
  const card = (self, hit) => {
    const up = (node) => node.assignedSlot || node.parentElement || (node.parentNode && node.parentNode.host) || null;
    const words = (element) => (element.getAttribute('aria-label') || element.innerText || element.textContent || '').trim().replace(/\s+/g, ' ');
    let link = null;
    for (let at = hit; at && at.nodeType === 1; at = up(at)) {
      if (at.matches('dialog, [role=dialog], [role=alertdialog], [aria-modal=true], [role=banner], [role=complementary], aside')) return null;
      if (['fixed', 'sticky'].includes(getComputedStyle(at).position)) return null;
      if (!link && at.matches('a[href], button, [role=link], [role=button]')) link = at;
    }
    if (!link) return null;
    const steps = (start) => { const list = []; for (let at = start; at && list.length <= 8; at = up(at)) list.push(at); return list; };
    const theirs = steps(hit);
    const common = steps(self).find((at) => theirs.includes(at));
    const near = common && !['body', 'html', 'main'].includes(common.localName) && common.getAttribute('role') !== 'main';
    const own = self.closest('a[href]');
    const name = words(link);
    const same = (name && (name === words(self) || (own && name === words(own)))) || (own && link.href && link.href === own.href);
    if (!near && !same) return null;
    return name.slice(0, 60) || link.getAttribute('href') || link.localName;
  };
  const width = innerWidth, height = innerHeight, framed = window !== window.top;
  const fits = (box) => {
    const left = Math.max(box.left, 0), right = Math.min(box.right, width), top = Math.max(box.top, 0), bottom = Math.min(box.bottom, height);
    return right - left >= 1 && bottom - top >= 1 ? {x: (left + right) / 2, y: (top + bottom) / 2} : null;
  };
  const first = (boxes) => { for (const box of boxes) { const point = fits(box); if (point) return point; } return null; };
  let point = null;
  if (text) { const range = document.createRange(); range.selectNodeContents(text); point = first(range.getClientRects()); }
  if (!point) point = first(this.getClientRects());
  if (!point) { for (const inner of [...this.querySelectorAll('*')].slice(0, 50)) { point = first(inner.getClientRects()); if (point) break; } }
  if (!point) return null;
  let hit = document.elementFromPoint(point.x, point.y);
  while (hit && hit.shadowRoot) { const inner = hit.shadowRoot.elementFromPoint(point.x, point.y); if (!inner || inner === hit) break; hit = inner; }
  if (!hit) return {x: point.x, y: point.y, covered: false, framed};
  for (let node = hit; node; node = node.assignedSlot || node.parentNode || node.host || null) {
    if (node === this || (this.control && node === this.control)) return {x: point.x, y: point.y, covered: false, framed};
  }
  const link = card(this, hit);
  if (link) return {x: point.x, y: point.y, covered: false, framed, landed: link};
  const name = hit.localName + (hit.id ? '#' + hit.id : '') + (typeof hit.className === 'string' && hit.className.trim() ? '.' + hit.className.trim().split(/\s+/).slice(0, 2).join('.') : '');
  return {x: point.x, y: point.y, covered: true, by: name};
}"#;
/// What [`AIM`] answers.
#[cfg(target_os = "macos")]
#[derive(Debug, serde::Deserialize)]
pub struct Aim {
    x: f64,
    y: f64,
    covered: bool,
    by: Option<String>,
    #[serde(default)]
    framed: bool,
    /// The name of the card's own link the click lands on, not the target itself.
    #[serde(default)]
    landed: Option<String>,
}
/// What covers an element (`this`) at its point `x`, `y`: of what is on top there (through open shadow roots), the
/// outermost container of the hit that is a dialog, a banner, an aside or a fixed or sticky overlay, else the hit. A
/// plain backdrop (no text, no role, as big as the window) gives way to the open dialog it shades: of the dialogs that
/// show and are stacked at or above it (the top layer, a higher `z-index` where their stacking first parts, or later
/// in the page at an equal one), the topmost. A dialog under the backdrop is never named; with none above, the
/// backdrop is.
#[cfg(target_os = "macos")]
const COVER: &str = r#"function(x, y) {
  const top = document.documentElement, body = document.body, self = this;
  const deep = (hit, px, py) => { while (hit && hit.shadowRoot) { const inner = hit.shadowRoot.elementFromPoint(px, py); if (!inner || inner === hit) break; hit = inner; } return hit; };
  const up = (node) => node.assignedSlot || node.parentElement || (node.parentNode && node.parentNode.host) || null;
  const dialog = 'dialog, [role=dialog], [role=alertdialog], [aria-modal=true]';
  const meaningful = (at) => at.matches(dialog + ', [role=banner], [role=complementary], aside') || ['fixed', 'sticky'].includes(getComputedStyle(at).position);
  const container = (hit) => { let found = null; for (let at = hit; at && at !== body && at !== top; at = up(at)) { if (at.nodeType === 1 && meaningful(at)) found = at; } return found || hit; };
  const words = (element) => (element.innerText || element.textContent || '').trim();
  const backdrop = (element) => {
    if (words(element) || element.getAttribute('role') || element.localName === 'iframe' || element.querySelector('iframe')) return false;
    const box = element.getBoundingClientRect();
    return box.width >= 0.9 * innerWidth && box.height >= 0.9 * innerHeight;
  };
  const under = (px, py) => document.elementsFromPoint(px, py).map((hit) => deep(hit, px, py))
    .filter((hit) => hit && hit !== top && hit !== body && !hit.contains(self) && !self.contains(hit));
  const list = under(x, y);
  if (!list.length) return null;
  const cover = container(list[0]);
  if (!backdrop(cover)) return cover;
  const modal = (element) => { try { return element.matches(':modal') ? 1 : 0; } catch (error) { return 0; } };
  const layers = (element) => {
    const list = [];
    for (let at = element; at && at.nodeType === 1; at = up(at)) {
      const style = getComputedStyle(at);
      if (style.zIndex !== 'auto' && (style.position !== 'static' || /flex|grid/.test(style.display))) list.unshift({at, z: Number(style.zIndex) || 0});
    }
    return list;
  };
  const above = (a, b) => {
    const layer = modal(a) - modal(b);
    if (layer) return layer;
    const left = layers(a), right = layers(b);
    for (let at = 0; at < Math.max(left.length, right.length); at++) {
      if (left[at] && right[at] && left[at].at === right[at].at) continue;
      const step = (left[at] ? left[at].z : 0) - (right[at] ? right[at].z : 0);
      if (step) return step;
      break;
    }
    if (a.contains(b) || b.contains(a)) return 0;
    return b.compareDocumentPosition(a) & Node.DOCUMENT_POSITION_FOLLOWING ? 1 : -1;
  };
  const shows = (element) => {
    const box = element.getBoundingClientRect();
    if (box.width < 1 || box.height < 1) return false;
    return element.checkVisibility ? element.checkVisibility({opacityProperty: true, visibilityProperty: true}) : getComputedStyle(element).visibility !== 'hidden';
  };
  const shaded = [...document.querySelectorAll('dialog[open], [role=dialog], [role=alertdialog], [aria-modal=true]')]
    .filter((element) => !element.contains(self) && shows(element) && above(element, cover) >= 0)
    .sort((a, b) => above(b, a));
  return shaded.length ? shaded[0] : cover;
}"#;
/// What [`COVER`] found (`this`), in words.
#[cfg(target_os = "macos")]
const ABOUT: &str = r#"function() {
  const tag = this.localName + (this.id ? '#' + this.id : '');
  const role = this.getAttribute('role') || '';
  const classes = typeof this.className === 'string' ? this.className.trim().split(/\s+/).filter(Boolean).slice(0, 2).join('.') : '';
  const frame = this.localName === 'iframe' || this.localName === 'frame' ? this : this.querySelector('iframe, frame');
  const label = this.getAttribute('aria-label') || this.getAttribute('title') || this.innerText || this.textContent || (frame && frame.title) || '';
  const name = label.trim().replace(/\s+/g, ' ').slice(0, 40);
  let kind = '';
  if (this.matches('dialog, [role=dialog], [role=alertdialog], [aria-modal=true]')) kind = 'a dialog';
  else if (frame === this) kind = 'a frame';
  else {
    const position = getComputedStyle(this).position, box = this.getBoundingClientRect();
    const layer = position === 'fixed' || position === 'sticky';
    if (layer && !name && !role && box.width >= 0.9 * innerWidth && box.height >= 0.9 * innerHeight) kind = 'an overlay';
    else if (layer || ['banner', 'complementary'].includes(role) || this.localName === 'aside') kind = 'a banner';
  }
  if (frame && frame !== this) kind = kind ? kind + ' holding a frame' : 'holding a frame';
  return {tag, role, name, kind, classes};
}"#;
/// The refusal for a cover a person would dismiss first, named by `cover`.
#[cfg(target_os = "macos")]
fn dismiss(cover: &str) -> String {
    format!(
        "Another element ({cover}) covers the target; input was not sent. Dismiss or answer it first, then retry."
    )
}
/// What [`ABOUT`] answers.
#[cfg(target_os = "macos")]
#[derive(Debug, serde::Deserialize)]
struct Cover {
    tag: String,
    role: String,
    name: String,
    kind: String,
    classes: String,
}
/// A point of the frame an element is in, as a point of the page's viewport (Google Chrome's backend answers it).
#[cfg(target_os = "macos")]
#[derive(Debug, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct FramePointParams {
    object_id: String,
    x: f64,
    y: f64,
}
#[cfg(target_os = "macos")]
crate::browser::cdp::method!(TjFramePoint, "Tj.framePoint", FramePointParams, Aim);
/// The element a node stands for: an element itself, a text node its parent element (or shadow host).
#[cfg(target_os = "macos")]
const HOST: &str = "function() { if (this.nodeType === 1) return this; const parent = this.parentElement || (this.parentNode && this.parentNode.host); if (!parent) throw new Error('That text has no element to act on; take a fresh snapshot.'); return parent; }";
/// Whether a node is a text node.
#[cfg(target_os = "macos")]
const IS_TEXT: &str = "function() { return this.nodeType === 3; }";
/// What a click on a checkbox or radio (`this`) that does not show (no size, transparent, clipped, hidden) does:
/// `'label'` if a label of it shows (a click goes there), `'clicked'` if none does (the input is clicked in the page),
/// `''` for anything else.
#[cfg(target_os = "macos")]
const TOGGLE: &str = r#"function() {
  if (!(this instanceof HTMLInputElement) || !['checkbox', 'radio'].includes(this.type)) return '';
  const shows = (element) => {
    const box = element.getBoundingClientRect();
    if (box.width < 2 || box.height < 2) return false;
    for (let at = element; at && at.nodeType === 1; at = at.parentElement || (at.parentNode && at.parentNode.host)) {
      const style = getComputedStyle(at);
      if (style.display === 'none' || style.visibility === 'hidden' || Number(style.opacity) === 0) return false;
      if (at === element && ((style.clip && style.clip !== 'auto') || (style.clipPath && style.clipPath !== 'none'))) return false;
    }
    return true;
  };
  if (shows(this)) return '';
  if ([...(this.labels || [])].some(shows)) return 'label';
  this.click();
  return 'clicked';
}"#;
/// The first label of a checkbox or radio (`this`) that shows.
#[cfg(target_os = "macos")]
const LABEL: &str = r#"function() {
  return [...(this.labels || [])].find((label) => { const box = label.getBoundingClientRect(); return box.width >= 2 && box.height >= 2 && Number(getComputedStyle(label).opacity) !== 0; }) || null;
}"#;
const FOCUS: &str = r#"function(clear) {
  this.focus(); if (!clear) return;
  if (this instanceof HTMLInputElement || this instanceof HTMLTextAreaElement) { this.select(); }
  else { const range = document.createRange(); range.selectNodeContents(this); const selection = window.getSelection(); selection.removeAllRanges(); selection.addRange(range); }
}"#;
const SELECT: &str = r#"function(values, byLabel) {
  if (!(this instanceof HTMLSelectElement)) throw new Error('Target is not a native select element. Use click/type for a custom combobox.');
  const chosen = Array.from(this.options).filter(option => values.includes(byLabel ? option.label : option.value));
  if (chosen.length !== values.length || (!this.multiple && chosen.length !== 1) || chosen.some(option => option.disabled)) throw new Error('Requested options are missing, disabled or incompatible.');
  for (const option of this.options) option.selected = chosen.includes(option);
  this.dispatchEvent(new Event('input', {bubbles:true})); this.dispatchEvent(new Event('change', {bubbles:true}));
}"#;
const CHECKED: &str = "function() { if (!(this instanceof HTMLInputElement) || !['checkbox','radio'].includes(this.type)) throw new Error('Target is not a checkbox or radio input.'); return this.checked; }";

/// An element's box in CSS pixels.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Rect {
    pub x: f64,
    pub y: f64,
    pub width: f64,
    pub height: f64,
}

/// An element ready for input: its page object and the point to send it to.
pub struct Actionable {
    pub object_id: String,
    pub x: f64,
    pub y: f64,
}

/// One tool's view of a page: the call's context, the tab (awake and parked for as long as the call's session lives)
/// and what is remembered of the tab between calls.
pub struct Run<'a> {
    pub ctx: &'a Context,
    pub tab: TabHandle,
    pub page: Rc<Page>,
    pub bot: &'a BotIdentity,
}

/// `Math.round`: halves go up, also below zero.
pub fn js_round(value: f64) -> i64 {
    (value + 0.5).floor() as i64
}

/// The one element a call names: a target, a ref, or both if they agree.
pub fn target_of<'t>(
    target: Option<&'t str>,
    reference: Option<&'t str>,
) -> Result<&'t str, ToolError> {
    if let (Some(target), Some(reference)) = (target, reference)
        && target != reference
    {
        return Err(ToolError::new(
            "Use one target or matching ref, not conflicting targets.",
        ));
    }
    target
        .or(reference)
        .ok_or_else(|| ToolError::new("An exact snapshot ref or unique CSS target is required."))
}

/// Whether `value` is shaped like a ref a snapshot hands out: `n`, eight hex digits, `_`, a number.
fn looks_like_ref(value: &str) -> bool {
    let Some(rest) = value.strip_prefix('n') else {
        return false;
    };
    let Some((document, number)) = rest.split_once('_') else {
        return false;
    };
    document.len() == 8
        && document
            .chars()
            .all(|c| c.is_ascii_hexdigit() && !c.is_ascii_uppercase())
        && !number.is_empty()
        && number.chars().all(|c| c.is_ascii_digit())
}

/// What a failed page script says, bounded: the thrown error's text, or the exception's.
pub fn remote<T>(reply: EvaluateReply<T>) -> Result<RemoteObject<T>, ToolError> {
    match reply.exception_details {
        None => Ok(reply.result),
        Some(details) => {
            let message = details
                .exception
                .and_then(|exception| exception.description)
                .filter(|text| !text.is_empty())
                .or_else(|| Some(details.text).filter(|text| !text.is_empty()))
                .unwrap_or_else(|| "Page JavaScript failed.".to_string());
            Err(ToolError(bounded(&message, 2000)))
        }
    }
}

pub fn by_value(value: ArgValue) -> CallArgument {
    CallArgument::Value { value }
}

/// A modifier name as the tools take it, as a DevTools bit (alt 1, control 2, meta 4, shift 8). Control-or-meta is
/// control on Windows.
pub fn modifier(name: &str) -> Result<u32, ToolError> {
    match name {
        "Alt" => Ok(1),
        "Control" | "ControlOrMeta" => Ok(2),
        "Meta" => Ok(4),
        "Shift" => Ok(8),
        _ => Err(ToolError::new("Unknown key modifier.")),
    }
}

fn pointer_button(button: Button) -> (PointerButton, u32) {
    match button {
        Button::Left => (PointerButton::Left, 1),
        Button::Right => (PointerButton::Right, 2),
        Button::Middle => (PointerButton::Middle, 4),
    }
}

pub fn mouse_event(kind: MouseEventType, x: f64, y: f64) -> DispatchMouseParams {
    DispatchMouseParams {
        kind,
        x,
        y,
        modifiers: 0,
        button: PointerButton::None,
        buttons: 0,
        click_count: 0,
        delta_x: None,
        delta_y: None,
    }
}

/// A left-button event of a drag: a press holds the button, a move keeps holding it, a release lets go.
pub fn left_button(kind: MouseEventType, x: f64, y: f64) -> DispatchMouseParams {
    DispatchMouseParams {
        button: PointerButton::Left,
        buttons: u32::from(kind != MouseEventType::MouseReleased),
        click_count: u32::from(kind != MouseEventType::MouseMoved),
        ..mouse_event(kind, x, y)
    }
}

impl Run<'_> {
    pub async fn cdp<M: Method>(&self, params: &M::Params) -> Result<M::Reply, ToolError> {
        self.ctx.cdp::<M>(&self.tab, params).await
    }

    /// Applies what the page reported since the last look to what the tool remembers of it.
    pub fn refresh(&self) -> Result<(), ToolError> {
        let view = self.ctx.engine.tool_view(&self.bot.id)?;
        self.page
            .drain(view.control == BrowserControl::Bot && !view.private_active);
        Ok(())
    }

    /// A page expression's value (awaited if a promise), by value; `None` for `undefined`.
    pub async fn eval<T: DeserializeOwned>(
        &self,
        expression: &str,
    ) -> Result<Option<T>, ToolError> {
        let reply = self
            .cdp::<Evaluate<T>>(&EvaluateParams {
                expression: expression.to_string(),
                await_promise: Some(true),
                return_by_value: Some(true),
                timeout: Some(u32::try_from(ACTION.as_millis()).unwrap_or(10_000)),
                user_gesture: Some(true),
                object_group: None,
            })
            .await?;
        Ok(remote(reply)?.value)
    }

    /// A page function called on `object_id` as `this`, with the value it returns.
    #[cfg(not(target_os = "macos"))]
    pub async fn call<T: DeserializeOwned>(
        &self,
        object_id: &str,
        declaration: &str,
        arguments: Vec<CallArgument>,
    ) -> Result<Option<T>, ToolError> {
        let reply = self
            .cdp::<CallFunctionOn<T>>(&CallFunctionOnParams {
                object_id: object_id.to_string(),
                function_declaration: declaration.to_string(),
                arguments,
                await_promise: Some(true),
                return_by_value: Some(true),
                user_gesture: Some(true),
            })
            .await?;
        Ok(remote(reply)?.value)
    }

    /// A tool's own page function called on `object_id` as `this`, with the value it returns. What it throws on purpose
    /// (`new Error(...)`) is said as it is; any other failure is logged and said plainly.
    #[cfg(target_os = "macos")]
    pub async fn call<T: DeserializeOwned>(
        &self,
        object_id: &str,
        declaration: &str,
        arguments: Vec<CallArgument>,
    ) -> Result<Option<T>, ToolError> {
        let reply = self
            .cdp::<CallFunctionOn<T>>(&CallFunctionOnParams {
                object_id: object_id.to_string(),
                function_declaration: declaration.to_string(),
                arguments,
                await_promise: Some(true),
                return_by_value: Some(true),
                user_gesture: Some(true),
            })
            .await?;
        Ok(remote(reply).map_err(helper_error)?.value)
    }

    /// A page function called on `object_id` as `this`, with the value it returns and the page's own words if it
    /// throws (for the person's script).
    #[cfg(target_os = "macos")]
    pub async fn call_raw<T: DeserializeOwned>(
        &self,
        object_id: &str,
        declaration: &str,
        arguments: Vec<CallArgument>,
    ) -> Result<Option<T>, ToolError> {
        let reply = self
            .cdp::<CallFunctionOn<T>>(&CallFunctionOnParams {
                object_id: object_id.to_string(),
                function_declaration: declaration.to_string(),
                arguments,
                await_promise: Some(true),
                return_by_value: Some(true),
                user_gesture: Some(true),
            })
            .await?;
        Ok(remote(reply)?.value)
    }

    /// A page expression's value as a page object (in the tools' group); `None` for a primitive.
    #[cfg(target_os = "macos")]
    pub async fn eval_object(&self, expression: &str) -> Result<Option<String>, ToolError> {
        let reply = self
            .cdp::<Evaluate<Scalar>>(&EvaluateParams {
                expression: expression.to_string(),
                await_promise: None,
                return_by_value: Some(false),
                timeout: Some(u32::try_from(ACTION.as_millis()).unwrap_or(10_000)),
                user_gesture: None,
                object_group: Some(GROUP.to_string()),
            })
            .await?;
        Ok(remote(reply)?.object_id)
    }

    /// A page function called on `object_id` as `this`, with what it returns as a page object; `None` for a primitive.
    #[cfg(target_os = "macos")]
    pub async fn call_object(
        &self,
        object_id: &str,
        declaration: &str,
        arguments: Vec<CallArgument>,
    ) -> Result<Option<String>, ToolError> {
        let reply = self
            .cdp::<CallFunctionOn<Scalar>>(&CallFunctionOnParams {
                object_id: object_id.to_string(),
                function_declaration: declaration.to_string(),
                arguments,
                await_promise: None,
                return_by_value: Some(false),
                user_gesture: None,
            })
            .await?;
        Ok(remote(reply).map_err(helper_error)?.object_id)
    }

    /// The refusal for an element covered at its point `x`, `y` (of its own frame): the covering element's tag, name
    /// or role, what it is (a dialog, a banner, an overlay, a frame) and a ref a click takes. Something that is none of
    /// those (part of the page's own layout) has nothing to dismiss, and the refusal says so. `by` is what the aim
    /// saw, for a page that cannot say more.
    #[cfg(target_os = "macos")]
    async fn cover(&self, object_id: &str, x: f64, y: f64, by: String) -> String {
        let point = vec![by_value(ArgValue::Number(x)), by_value(ArgValue::Number(y))];
        let about = match self.call_object(object_id, COVER, point).await {
            Ok(Some(cover)) => match self.call::<Cover>(&cover, ABOUT, Vec::new()).await {
                Ok(Some(about)) => Some((cover, about)),
                _ => None,
            },
            _ => None,
        };
        let Some((cover, about)) = about else {
            return dismiss(&by);
        };
        let reference = match self.backend_node(&cover).await {
            Ok(backend) => self.reference(backend),
            Err(_) => String::new(),
        };
        let reference = if reference.is_empty() {
            reference
        } else {
            format!(" [ref={reference}]")
        };
        let name = serde_json::to_string(&about.name).unwrap_or_default();
        if about.kind.is_empty() {
            let what = match (about.name.is_empty(), about.classes.is_empty()) {
                (false, _) => name,
                (true, false) => format!(".{}", about.classes),
                (true, true) if !about.role.is_empty() => format!("role={}", about.role),
                (true, true) => "no name".to_string(),
            };
            return format!(
                "Something non-interactive sits over the target ({}, {what}{reference}); try its own ref or scroll the target elsewhere.",
                about.tag
            );
        }
        let mut text = about.tag;
        match (about.name.is_empty(), about.role.is_empty()) {
            (false, _) => text.push_str(&format!(" {name}")),
            (true, false) => text.push_str(&format!(" role={}", about.role)),
            (true, true) => {}
        }
        text.push_str(&format!(", {}{reference}", about.kind));
        dismiss(&text)
    }

    /// The page object of an element named by a ref of the last snapshot, or by a CSS target that matches exactly one.
    pub async fn element(&self, value: &str) -> Result<String, ToolError> {
        self.refresh()?;
        let backend = self.page.state.borrow().refs.get(value).copied();
        if backend.is_none() && looks_like_ref(value) {
            return Err(ToolError::new(
                "This element ref is stale or belongs to another tab. Take a fresh snapshot.",
            ));
        }
        let object = match backend {
            Some(backend_node_id) => {
                self.cdp::<DomResolveNode>(&ResolveNodeParams {
                    backend_node_id,
                    object_group: GROUP.to_string(),
                })
                .await?
                .object
            }
            None => {
                let quoted = serde_json::to_string(value).unwrap_or_default();
                let expression = format!(
                    "(() => {{ const nodes = document.querySelectorAll({quoted}); if (nodes.length !== 1) throw new Error('Target must match exactly one element; take a fresh snapshot.'); return nodes[0]; }})()"
                );
                let reply = self
                    .cdp::<Evaluate<Scalar>>(&EvaluateParams {
                        expression,
                        await_promise: None,
                        return_by_value: Some(false),
                        timeout: Some(u32::try_from(ACTION.as_millis()).unwrap_or(10_000)),
                        user_gesture: None,
                        object_group: Some(GROUP.to_string()),
                    })
                    .await?;
                RemoteObjectRef {
                    object_id: remote(reply)?.object_id,
                }
            }
        };
        // A ref to text (a snapshot's StaticText) acts on the element the text is in.
        #[cfg(target_os = "macos")]
        let object = match (backend, object.object_id) {
            (Some(_), Some(node)) => RemoteObjectRef {
                object_id: self
                    .call_object(&node, HOST, Vec::new())
                    .await?
                    .or(Some(node)),
            },
            (_, object_id) => RemoteObjectRef { object_id },
        };
        object.object_id.ok_or_else(|| {
            ToolError::new("The element is no longer available. Take a fresh snapshot.")
        })
    }

    /// The text node a ref of the last snapshot names, if it names text (a click aims at the text's own line box).
    #[cfg(target_os = "macos")]
    async fn text_node(&self, value: &str) -> Option<String> {
        let backend_node_id = self.page.state.borrow().refs.get(value).copied()?;
        let node = self
            .cdp::<DomResolveNode>(&ResolveNodeParams {
                backend_node_id,
                object_group: GROUP.to_string(),
            })
            .await
            .ok()?
            .object
            .object_id?;
        let text = self.call::<bool>(&node, IS_TEXT, Vec::new()).await.ok()??;
        text.then_some(node)
    }

    /// An element's box (the bounds of its content quad).
    pub async fn rect(&self, object_id: &str) -> Result<Rect, ToolError> {
        let model = self
            .cdp::<DomGetBoxModel>(&ObjectIdParams {
                object_id: object_id.to_string(),
            })
            .await?
            .model;
        let [x0, y0, x1, y1, x2, y2, x3, y3] = model.content.as_slice() else {
            return Err(ToolError::new("The element has no visible box."));
        };
        let xs = [*x0, *x1, *x2, *x3];
        let ys = [*y0, *y1, *y2, *y3];
        if xs.iter().chain(ys.iter()).any(|value| !value.is_finite()) {
            return Err(ToolError::new("The element has no visible box."));
        }
        let (left, right) = xs
            .iter()
            .fold((f64::MAX, f64::MIN), |(lo, hi), v| (lo.min(*v), hi.max(*v)));
        let (top, bottom) = ys
            .iter()
            .fold((f64::MAX, f64::MIN), |(lo, hi), v| (lo.min(*v), hi.max(*v)));
        Ok(Rect {
            x: left,
            y: top,
            width: right - left,
            height: bottom - top,
        })
    }

    /// An element that is visible, enabled (and editable, if asked), standing still and not covered, scrolled into view,
    /// with the point to send input to. Retries for three seconds, then says what was wrong.
    pub async fn actionable(&self, value: &str, editable: bool) -> Result<Actionable, ToolError> {
        let deadline = Instant::now() + Duration::from_secs(3);
        let mut message = "The element is not ready for input.".to_string();
        #[cfg(target_os = "macos")]
        let text: Vec<CallArgument> = self
            .text_node(value)
            .await
            .map(|object_id| vec![CallArgument::Object { object_id }])
            .unwrap_or_default();
        while Instant::now() < deadline {
            let object_id = self.element(value).await?;
            let readiness: Option<Readiness> = self
                .call(&object_id, PROBE, vec![by_value(ArgValue::Bool(editable))])
                .await?;
            let readiness = readiness.unwrap_or(Readiness {
                ok: None,
                error: None,
            });
            if readiness.ok == Some(true) {
                let first = self.rect(&object_id).await?;
                self.ctx.delay(30).await?;
                let last = self.rect(&object_id).await?;
                let moved = (first.x - last.x).abs()
                    + (first.y - last.y).abs()
                    + (first.width - last.width).abs()
                    + (first.height - last.height).abs();
                // The page aims, on the element itself; one without a visible line box is aimed at as before.
                #[cfg(target_os = "macos")]
                {
                    let aim = if moved < 1.0 {
                        self.call::<Aim>(&object_id, AIM, text.clone()).await?
                    } else {
                        None
                    };
                    if let Some(mut aim) = aim {
                        let landed = aim.landed.take();
                        // A frame's point is lifted into the page; covered then, it is covered above the frame.
                        let lifted = !aim.covered && aim.framed;
                        if lifted {
                            aim = self
                                .cdp::<TjFramePoint>(&FramePointParams {
                                    object_id: object_id.clone(),
                                    x: aim.x,
                                    y: aim.y,
                                })
                                .await?;
                        }
                        if !aim.covered {
                            let (x, y) = (aim.x, aim.y);
                            self.page.state.borrow_mut().landed = landed;
                            return Ok(Actionable { object_id, x, y });
                        }
                        let by = aim.by.unwrap_or_default();
                        // Covered in a document above the frame: what covers it is named only.
                        message = if lifted {
                            dismiss(&by)
                        } else {
                            self.cover(&object_id, aim.x, aim.y, by).await
                        };
                        self.ctx.delay(70).await?;
                        continue;
                    }
                    // No point of it shows in the window: the page's own hit test found nothing to aim at.
                    if moved < 1.0 {
                        message =
                            "The element has no visible point in the window; input was not sent."
                                .to_string();
                        self.ctx.delay(70).await?;
                        continue;
                    }
                }
                if moved < 1.0 {
                    let (x, y) = (last.x + last.width / 2.0, last.y + last.height / 2.0);
                    // `DOM.getNodeForLocation` takes a point of the page, not of the window: where the page is scrolled to
                    // is added (a point above that is out of sight and finds nothing).
                    let view = self
                        .cdp::<PageGetLayoutMetrics>(&NoParams {})
                        .await?
                        .css_visual_viewport;
                    if self
                        .is_topmost(&object_id, x + view.page_x, y + view.page_y)
                        .await?
                    {
                        return Ok(Actionable { object_id, x, y });
                    }
                    message = "Another element covers the target; input was not sent.".to_string();
                } else {
                    message = "The element is moving; input was not sent.".to_string();
                }
            } else if let Some(error) = readiness.error.filter(|error| !error.is_empty()) {
                message = error;
            }
            self.ctx.delay(70).await?;
        }
        Err(ToolError(message))
    }

    /// Whether the element (or something inside it) is what a click at the page point `x`, `y` would reach.
    async fn is_topmost(&self, object_id: &str, x: f64, y: f64) -> Result<bool, ToolError> {
        let hit = self
            .cdp::<DomGetNodeForLocation>(&NodeForLocationParams {
                x: js_round(x) as i32,
                y: js_round(y) as i32,
                include_user_agent_shadow_dom: true,
            })
            .await?;
        let Some(backend_node_id) = hit.backend_node_id else {
            return Ok(false);
        };
        let hit_object = self
            .cdp::<DomResolveNode>(&ResolveNodeParams {
                backend_node_id,
                object_group: GROUP.to_string(),
            })
            .await?
            .object
            .object_id;
        let Some(hit_object) = hit_object else {
            return Ok(false);
        };
        let reply = self
            .cdp::<CallFunctionOn<Scalar>>(&CallFunctionOnParams {
                object_id: object_id.to_string(),
                function_declaration: CONTAINS.to_string(),
                arguments: vec![CallArgument::Object {
                    object_id: hit_object,
                }],
                await_promise: None,
                return_by_value: Some(true),
                user_gesture: None,
            })
            .await?;
        Ok(remote(reply)?.value == Some(Scalar::Bool(true)))
    }

    /// The backend node an element stands for (to find it in the accessibility tree).
    pub async fn backend_node(&self, object_id: &str) -> Result<Option<i64>, ToolError> {
        Ok(self
            .cdp::<DomDescribeNode>(&ObjectIdParams {
                object_id: object_id.to_string(),
            })
            .await?
            .node
            .backend_node_id)
    }

    // ---- input -----------------------------------------------------------------------------------------------

    /// What an input command's failure means. Input that blocks the page on a dialog (an `alert` in a click handler)
    /// did arrive: the call that follows reports the dialog. Anything else is the tool's failure.
    fn input_done<T>(&self, result: Result<T, ToolError>) -> Result<(), ToolError> {
        match result {
            Ok(_) => Ok(()),
            Err(_) if self.ctx.dialog_open() && self.ctx.guard().is_ok() => Ok(()),
            Err(error) => Err(error),
        }
    }

    pub async fn mouse(&self, event: DispatchMouseParams) -> Result<(), ToolError> {
        let result = self.cdp::<InputDispatchMouseEvent>(&event).await;
        self.input_done(result)
    }

    /// A press and release of `button` at `x`, `y`, `times` times over (a double click is two, counted). The release
    /// is sent however the press went, so no button stays held.
    pub async fn click_at(
        &self,
        x: f64,
        y: f64,
        button: Button,
        times: u32,
        modifiers: u32,
    ) -> Result<(), ToolError> {
        let (pointer, bit) = pointer_button(button);
        let (x, y) = (js_round(x) as f64, js_round(y) as f64);
        self.ctx.guard()?;
        self.mouse(DispatchMouseParams {
            modifiers,
            ..mouse_event(MouseEventType::MouseMoved, x, y)
        })
        .await?;
        for count in 1..=times {
            let pressed = self
                .mouse(DispatchMouseParams {
                    modifiers,
                    button: pointer,
                    buttons: bit,
                    click_count: count,
                    ..mouse_event(MouseEventType::MousePressed, x, y)
                })
                .await;
            self.release(DispatchMouseParams {
                modifiers,
                button: pointer,
                click_count: count,
                ..mouse_event(MouseEventType::MouseReleased, x, y)
            })
            .await;
            pressed?;
        }
        self.ctx.delay(40).await
    }

    /// An event sent in a `finally`: bounded, and its failure does not matter.
    pub async fn release(&self, event: DispatchMouseParams) {
        self.ctx
            .cleanup::<InputDispatchMouseEvent>(&self.tab, &event)
            .await;
    }

    pub async fn click(
        &self,
        value: &str,
        button: Button,
        times: u32,
        modifiers: u32,
    ) -> Result<(), ToolError> {
        // A checkbox or radio that does not show is clicked through a label that does, or else in the page.
        #[cfg(target_os = "macos")]
        if button == Button::Left && times == 1 {
            let object_id = self.element(value).await?;
            match self
                .call::<String>(&object_id, TOGGLE, Vec::new())
                .await?
                .as_deref()
            {
                Some("clicked") => return self.ctx.delay(40).await,
                Some("label") => {
                    let label = self.call_object(&object_id, LABEL, Vec::new()).await?;
                    let reference = match label {
                        Some(label) => self.reference(self.backend_node(&label).await?),
                        None => String::new(),
                    };
                    if !reference.is_empty() {
                        let point = self.actionable(&reference, false).await?;
                        return self
                            .click_at(point.x, point.y, button, times, modifiers)
                            .await;
                    }
                }
                _ => {}
            }
        }
        let point = self.actionable(value, false).await?;
        self.click_at(point.x, point.y, button, times, modifiers)
            .await
    }

    /// Text typed into the focused element in one piece.
    pub async fn insert_text(&self, text: &str) -> Result<(), ToolError> {
        self.ctx.guard()?;
        self.cdp::<InputInsertText>(&InsertTextParams {
            text: text.to_string(),
        })
        .await?;
        self.ctx.guard()
    }

    /// One key or chord (`Enter`, `ArrowLeft`, `Control+A`, a lone `+`).
    pub async fn key(&self, value: &str) -> Result<(), ToolError> {
        self.ctx.guard()?;
        let mut parts: Vec<&str> = if value == "+" {
            vec!["+"]
        } else if let Some(head) = value.strip_suffix("++") {
            let mut parts: Vec<&str> = head.split('+').collect();
            parts.push("+");
            parts
        } else {
            value.split('+').collect()
        };
        let name = parts.pop().unwrap_or_default();
        let mut modifiers = 0;
        for part in &parts {
            modifiers |= modifier(part)?;
        }
        if name.is_empty() {
            return Err(ToolError::new(
                "Use a key or modifier combination such as Control+A.",
            ));
        }
        let name = if name == "Space" { " " } else { name };
        // One character that needs two UTF-16 units is text, not a key.
        if name.chars().count() == 1 && name.encode_utf16().count() > 1 && modifiers == 0 {
            return self.insert_text(name).await;
        }
        let down = self
            .cdp::<InputDispatchKeyEvent>(&keys::key_event(name, KeyAction::Down, modifiers))
            .await;
        self.ctx
            .cleanup::<InputDispatchKeyEvent>(
                &self.tab,
                &keys::key_event(name, KeyAction::Up, modifiers),
            )
            .await;
        self.input_done(down)
    }

    /// Fills an editable element, replacing what is there (`text` empty clears it), or types it key by key.
    pub async fn fill(&self, value: &str, text: &str, slowly: bool) -> Result<(), ToolError> {
        let element = self.actionable(value, true).await?;
        self.call::<Scalar>(
            &element.object_id,
            FOCUS,
            vec![by_value(ArgValue::Bool(!slowly))],
        )
        .await?;
        if slowly {
            for character in text.chars() {
                self.key(&character.to_string()).await?;
            }
        } else if text.is_empty() {
            self.key("Backspace").await?;
        } else {
            self.insert_text(text).await?;
        }
        self.ctx.guard()
    }

    /// Chooses existing options of a native select, by value or by label.
    pub async fn select(
        &self,
        value: &str,
        values: &[String],
        by_label: bool,
    ) -> Result<(), ToolError> {
        let element = self.actionable(value, false).await?;
        self.call::<Scalar>(
            &element.object_id,
            SELECT,
            vec![
                by_value(ArgValue::Texts(values.to_vec())),
                by_value(ArgValue::Bool(by_label)),
            ],
        )
        .await?;
        Ok(())
    }

    /// Sets a checkbox or radio to `checked` by clicking it, if it is not already.
    #[cfg(not(target_os = "macos"))]
    pub async fn check(&self, value: &str, checked: bool) -> Result<(), ToolError> {
        let element = self.actionable(value, false).await?;
        let current: Option<Scalar> = self.call(&element.object_id, CHECKED, Vec::new()).await?;
        if current != Some(Scalar::Bool(checked)) {
            self.click(value, Button::Left, 1, 0).await?;
        }
        Ok(())
    }

    /// Sets a checkbox or radio to `checked` by clicking it, if it is not already (one that does not show is clicked
    /// through its label).
    #[cfg(target_os = "macos")]
    pub async fn check(&self, value: &str, checked: bool) -> Result<(), ToolError> {
        let object_id = self.element(value).await?;
        let current: Option<Scalar> = self.call(&object_id, CHECKED, Vec::new()).await?;
        if current != Some(Scalar::Bool(checked)) {
            self.click(value, Button::Left, 1, 0).await?;
        }
        Ok(())
    }
}

/// A tool's own page function failed: what it threw on purpose (`Error: ...`) is said without the stack; anything
/// else (a page that broke the helper) is logged and said plainly.
#[cfg(target_os = "macos")]
fn helper_error(error: ToolError) -> ToolError {
    let first = error.0.lines().next().unwrap_or_default();
    match first.strip_prefix("Error: ") {
        Some(said) if !said.is_empty() => ToolError(said.to_string()),
        _ => {
            log::warn!("browser tool helper failed: {}", error.0);
            ToolError::new(
                "The page did not let that step finish; take a fresh snapshot and retry.",
            )
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn refs_are_recognized_by_their_shape() {
        for good in ["n0123abcd_1", "nffffffff_204"] {
            assert!(looks_like_ref(good), "{good}");
        }
        for bad in [
            "#save",
            "n0123abcd_",
            "n0123abc_1",
            "n0123abcd1",
            "x0123abcd_1",
            "N0123abcd_1",
            "n0123ABCD_1",
            "n0123abcd_1a",
            "",
        ] {
            assert!(!looks_like_ref(bad), "{bad}");
        }
    }

    #[test]
    fn a_target_and_a_ref_must_agree_and_one_must_be_given() {
        assert_eq!(target_of(Some("#a"), None).unwrap(), "#a");
        assert_eq!(target_of(None, Some("n0123abcd_1")).unwrap(), "n0123abcd_1");
        assert_eq!(target_of(Some("#a"), Some("#a")).unwrap(), "#a");
        assert_eq!(
            target_of(Some("#a"), Some("#b")).unwrap_err().0,
            "Use one target or matching ref, not conflicting targets."
        );
        assert_eq!(
            target_of(None, None).unwrap_err().0,
            "An exact snapshot ref or unique CSS target is required."
        );
    }

    #[test]
    fn javascript_rounding_sends_halves_up() {
        assert_eq!(
            [
                js_round(0.5),
                js_round(1.5),
                js_round(-0.5),
                js_round(-1.5),
                js_round(2.4)
            ],
            [1, 2, 0, -1, 2]
        );
    }

    #[test]
    fn modifiers_are_devtools_bits_and_unknown_ones_are_refused() {
        assert_eq!(
            ["Alt", "Control", "ControlOrMeta", "Meta", "Shift"]
                .map(|name| modifier(name).unwrap()),
            [1, 2, 2, 4, 8]
        );
        assert_eq!(modifier("Hyper").unwrap_err().0, "Unknown key modifier.");
    }

    #[test]
    fn a_failed_script_says_what_the_page_said_bounded() {
        let thrown: EvaluateReply<Scalar> = serde_json::from_str(
            r#"{"result":{},"exceptionDetails":{"text":"Uncaught","exception":{"description":"Error: boom\n    at <anonymous>"}}}"#,
        )
        .unwrap();
        assert!(remote(thrown).unwrap_err().0.starts_with("Error: boom"));
        let bare: EvaluateReply<Scalar> =
            serde_json::from_str(r#"{"result":{},"exceptionDetails":{"text":"Uncaught"}}"#)
                .unwrap();
        assert_eq!(remote(bare).unwrap_err().0, "Uncaught");
        let none: EvaluateReply<Scalar> =
            serde_json::from_str(r#"{"result":{},"exceptionDetails":{}}"#).unwrap();
        assert_eq!(remote(none).unwrap_err().0, "Page JavaScript failed.");
        let ok: EvaluateReply<Scalar> = serde_json::from_str(r#"{"result":{"value":4}}"#).unwrap();
        assert_eq!(remote(ok).unwrap().value, Some(Scalar::Number(4.0)));
    }
}
