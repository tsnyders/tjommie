//! The bounded accessibility snapshot with document-scoped refs (`snapshot` in `native-browser-automation.ts`), and the
//! search over it (`browser_find`). A password's value is never in a snapshot: the accessibility tree marks the node
//! protected and the line leaves its value out.

use std::collections::{BTreeSet, HashMap, HashSet};

#[cfg(target_os = "macos")]
use super::protocol::ArgValue;
use super::protocol::{AccessibilityGetFullAxTree, AxNode, AxValue, GetFullAxTreeParams, Scalar};
use super::reply::{TEXT_LIMIT, ToolError, bounded, simple_regex};
#[cfg(target_os = "macos")]
use super::run::by_value;
use super::run::{Run, js_round};

/// Nodes a snapshot lists at most.
const NODE_LIMIT: usize = 800;
/// Boxes are measured for the first this many listed nodes only.
const BOX_LIMIT: usize = 80;
/// How long the page may take to tell its address and title before the browser's last word on them is used.
#[cfg(target_os = "macos")]
const HEADER_WAIT: std::time::Duration = std::time::Duration::from_millis(1500);
/// How much of the tree a listing takes: nodes, and characters of lines.
#[derive(Debug, Clone, Copy)]
struct Bounds {
    nodes: usize,
    text: usize,
}
const SNAPSHOT: Bounds = Bounds {
    nodes: NODE_LIMIT,
    text: TEXT_LIMIT - 3000,
};
/// `browser_find` searches the whole tree, as far as this goes, for [`SEARCH_TIME`] at most.
#[cfg(target_os = "macos")]
const SEARCH: Bounds = Bounds {
    nodes: 300_000,
    text: 40_000_000,
};
/// How long `browser_find` reads the tree before it answers with what it has.
#[cfg(target_os = "macos")]
const SEARCH_TIME: std::time::Duration = std::time::Duration::from_secs(5);
/// A moved-up dialog's own nodes are looked through as far as this, for the ones it lists.
#[cfg(target_os = "macos")]
const MOVED_LOOK: usize = 20_000;
/// Dialogs and overlays moved up to the top of a cut snapshot, at most.
#[cfg(target_os = "macos")]
const MOVED_ROOTS: usize = 3;
/// The roles of the controls a moved-up dialog lists after its buttons and links (and before its other named nodes).
#[cfg(target_os = "macos")]
const CONTROLS: [&str; 15] = [
    "checkbox",
    "radio",
    "switch",
    "textbox",
    "combobox",
    "searchbox",
    "listbox",
    "menuitem",
    "menuitemcheckbox",
    "menuitemradio",
    "tab",
    "option",
    "slider",
    "spinbutton",
    "PopUpButton",
];
/// The labels without text of their own whose checkbox or radio has a name: the label and its input, by turns, twenty
/// pairs at most. A snapshot names such a label after its input.
#[cfg(target_os = "macos")]
const LABELS: &str = r#"(() => {
  const found = [];
  for (const label of document.querySelectorAll('label')) {
    if (found.length >= 40) break;
    const input = label.control;
    if (!input || !['checkbox', 'radio'].includes(input.type) || (label.innerText || '').trim()) continue;
    found.push(label, input);
  }
  return found;
})()"#;
/// A dialog or overlay moved up to the top of a cut snapshot lists this much of itself at most.
#[cfg(target_os = "macos")]
const MOVED: Bounds = Bounds {
    nodes: 150,
    text: 6000,
};
/// The overlays on the page a cut snapshot lists first: open modal dialogs, and fixed or sticky elements near the top
/// of the document that cover much of the window (a cookie banner, a consent wall), outermost only, four at most. One
/// that holds most of the page (an app's fixed frame) is the page, not an overlay.
#[cfg(target_os = "macos")]
const OVERLAYS: &str = r#"(() => {
  const width = innerWidth, height = innerHeight, all = document.getElementsByTagName('*').length, found = [];
  const shown = (box) => Math.max(0, Math.min(box.right, width) - Math.max(box.left, 0)) * Math.max(0, Math.min(box.bottom, height) - Math.max(box.top, 0));
  const candidates = [...document.querySelectorAll('dialog'), ...document.querySelectorAll('body > *, body > * > *, body > * > * > *')];
  for (const element of candidates) {
    if (found.length >= 4) break;
    if (found.some((other) => other === element || other.contains(element))) continue;
    let modal = false;
    try { modal = element.matches(':modal'); } catch (error) {}
    if (!modal) {
      const style = getComputedStyle(element);
      if (style.display === 'none' || style.visibility === 'hidden' || Number(style.opacity) === 0) continue;
      const box = element.getBoundingClientRect(), area = shown(box), wide = Math.min(box.right, width) - Math.max(box.left, 0);
      const large = style.position === 'fixed' ? area >= 0.15 * width * height || (wide >= 0.8 * width && box.height >= 100)
        : style.position === 'sticky' && area >= 0.3 * width * height;
      if (!large || element.getElementsByTagName('*').length > all / 2) continue;
    }
    found.push(element);
  }
  return found;
})()"#;
/// What `browser_find` answers when nothing matched.
#[cfg(target_os = "macos")]
const MISS: &str = "No matches in the accessibility tree.";
#[cfg(not(target_os = "macos"))]
const MISS: &str = "No matches in the bounded snapshot.";
/// Text that stays the same this long, after a navigation, is the page settled.
#[cfg(target_os = "macos")]
const QUIET: &str = r#"new Promise((done) => {
  let timer = 0, cap = 0;
  const finish = () => { observer.disconnect(); clearTimeout(timer); clearTimeout(cap); done(true); };
  const observer = new MutationObserver(() => { clearTimeout(timer); timer = setTimeout(finish, 300); });
  observer.observe(document, {subtree: true, childList: true, characterData: true});
  timer = setTimeout(finish, 300);
  cap = setTimeout(finish, 2000);
})"#;
/// A listing: its lines, and the nodes it took.
#[derive(Default)]
struct Listing<'n> {
    lines: Vec<String>,
    seen: HashSet<&'n str>,
    length: usize,
}
/// The page as lines, with how many nodes its tree had, how many the lines list, and how many dialogs or overlays
/// were moved up to the top.
struct Listed {
    lines: Vec<String>,
    total: usize,
    listed: usize,
    moved: usize,
}
impl Listed {
    fn note(note: String) -> Self {
        Self {
            lines: vec![note],
            total: 0,
            listed: 0,
            moved: 0,
        }
    }
}
/// The properties a line shows.
const SHOWN: [&str; 6] = [
    "checked", "disabled", "expanded", "selected", "readonly", "required",
];

fn json(text: &str) -> String {
    serde_json::to_string(text).unwrap_or_default()
}

/// A scalar the way JavaScript's `String()` writes it.
fn js_text(value: &Scalar) -> String {
    match value {
        Scalar::Text(text) => text.clone(),
        Scalar::Bool(flag) => flag.to_string(),
        Scalar::Number(number) => number.to_string(),
        Scalar::Other => "null".to_string(),
    }
}

fn text_of(value: &Option<AxValue>) -> String {
    match value.as_ref().and_then(|value| value.value.as_ref()) {
        Some(Scalar::Text(text)) => text.clone(),
        _ => String::new(),
    }
}

impl Run<'_> {
    /// The snapshot's address and title as the page has them now: a load the browser has not reported yet, a move
    /// within the document or a title set by script all show. A page too busy to answer gets the browser's last word.
    #[cfg(target_os = "macos")]
    async fn header(&self) -> Result<(String, String), ToolError> {
        use futures::future::{Either, select};
        let read = self.eval::<(String, String)>("[location.href, document.title]");
        futures::pin_mut!(read);
        let page = match select(read, self.ctx.engine.sleep(HEADER_WAIT)).await {
            Either::Left((Ok(Some(page)), _)) => Some(page),
            _ => None,
        };
        match page {
            Some((url, title)) if !url.is_empty() => Ok((url, title)),
            _ => Ok((self.tab.source()?, self.tab.title()?)),
        }
    }

    /// Waits, after input that may have navigated, for the page to settle: a navigation that started commits and
    /// loads (and gets a short grace), then the document stays unchanged for 300 ms (two seconds at most).
    #[cfg(target_os = "macos")]
    pub async fn settle(&self) -> Result<(), ToolError> {
        use futures::future::select;
        use std::time::{Duration, Instant};
        self.ctx.delay(60).await?;
        let limit = self
            .ctx
            .deadline
            .checked_sub(Duration::from_secs(1))
            .unwrap_or(self.ctx.deadline);
        for _ in 0..2 {
            let until = (Instant::now() + super::session::ACTION).min(limit);
            let mut waited = false;
            while self.tab.is_loading() && Instant::now() < until && !self.ctx.dialog_open() {
                waited = true;
                self.ctx.delay(50).await?;
            }
            if waited {
                self.ctx.delay(100).await?;
            }
            if self.ctx.dialog_open() {
                break;
            }
            let quiet = self.eval::<bool>(QUIET);
            futures::pin_mut!(quiet);
            let _ = select(quiet, self.ctx.engine.sleep(Duration::from_millis(2500))).await;
            if !self.tab.is_loading() {
                break;
            }
        }
        Ok(())
    }

    /// The snapshot of a page that just navigated: a new document whose tree is no more than its root is read again,
    /// for up to three seconds.
    #[cfg(target_os = "macos")]
    pub async fn settled_snapshot(&self) -> Result<String, ToolError> {
        let until = std::time::Instant::now() + std::time::Duration::from_secs(3);
        loop {
            let snapshot = self.snapshot(None, None, false).await?;
            if snapshot.lines().count() > 3
                || std::time::Instant::now() >= until
                || self.ctx.dialog_open()
            {
                return Ok(snapshot);
            }
            self.ctx.delay(200).await?;
        }
    }

    /// The page's accessibility tree, `depth` levels of it.
    async fn ax_tree(&self, depth: u32) -> Result<Vec<AxNode>, ToolError> {
        Ok(self
            .cdp::<AccessibilityGetFullAxTree>(&GetFullAxTreeParams { depth })
            .await?
            .nodes)
    }

    /// The nodes under `root` as lines, `limit` levels down, within `bounds`, into `out`; nodes in `skip` (and what is
    /// under them) are left out.
    #[allow(clippy::too_many_arguments)]
    async fn walk<'n>(
        &self,
        by_id: &HashMap<&'n str, &'n AxNode>,
        root: &'n AxNode,
        limit: u32,
        bounds: Bounds,
        skip: &HashSet<&'n str>,
        boxes: bool,
        out: &mut Listing<'n>,
    ) {
        let mut stack: Vec<(&AxNode, u32)> = vec![(root, 0)];
        #[cfg(target_os = "macos")]
        let started = std::time::Instant::now();
        while let Some((node, level)) = stack.pop() {
            #[cfg(target_os = "macos")]
            if bounds.nodes == SEARCH.nodes && started.elapsed() >= SEARCH_TIME {
                break;
            }
            if out.seen.len() >= bounds.nodes
                || out.length >= bounds.text
                || level > limit
                || out.seen.contains(node.node_id.as_str())
                || skip.contains(node.node_id.as_str())
            {
                continue;
            }
            out.seen.insert(node.node_id.as_str());
            if !node.ignored {
                let reference = self.reference(node.backend_dom_node_id);
                let role = Some(text_of(&node.role))
                    .filter(|role| !role.is_empty())
                    .unwrap_or_else(|| "node".into());
                let mut line = format!(
                    "{}- {} {}",
                    "  ".repeat(level as usize),
                    role,
                    json(&bounded(&text_of(&node.name), 1000))
                );
                if !reference.is_empty() {
                    line.push_str(&format!(" [ref={reference}]"));
                }
                for property in &node.properties {
                    if SHOWN.contains(&property.name.as_str()) {
                        let shown = property
                            .value
                            .value
                            .as_ref()
                            .map_or_else(|| "undefined".to_string(), js_text);
                        line.push_str(&format!(" [{}={shown}]", property.name));
                    }
                }
                let protected = node.properties.iter().any(|property| {
                    property.name == "protected" && property.value.value == Some(Scalar::Bool(true))
                });
                if let (false, Some(value)) = (
                    protected,
                    node.value.as_ref().and_then(|value| value.value.as_ref()),
                ) {
                    line.push_str(&format!(
                        " [value={}]",
                        json(&bounded(&js_text(value), 1000))
                    ));
                }
                if boxes
                    && !reference.is_empty()
                    && out.seen.len() <= BOX_LIMIT
                    && let Ok(object) = self.element(&reference).await
                    // Detached or layout-less accessibility nodes have no box.
                    && let Ok(rect) = self.rect(&object).await
                {
                    let [x, y, width, height] =
                        [rect.x, rect.y, rect.width, rect.height].map(js_round);
                    line.push_str(&format!(" [box={x},{y},{width},{height}]"));
                }
                out.length += line.chars().count();
                out.lines.push(line);
            }
            let next = level + u32::from(!node.ignored);
            for id in node.child_ids.iter().rev() {
                if let Some(child) = by_id.get(id.as_str()) {
                    stack.push((child, next));
                }
            }
        }
    }

    /// The page as lines: its address and title, then its accessibility tree within `bounds`, one line per node,
    /// each with a ref the other tools take. `target` narrows it to one element's subtree. A page dialog is reported
    /// instead of a tree.
    async fn listed(
        &self,
        target: Option<&str>,
        depth: Option<u32>,
        boxes: bool,
        bounds: Bounds,
    ) -> Result<Listed, ToolError> {
        if let Some(note) = self.dialog_note()? {
            return Ok(Listed::note(note));
        }
        self.refresh()?;
        let limit = depth.unwrap_or(12);
        // On a Mac the whole tree is read (a dialog deep in it is listed first if the bounds would drop it), between
        // two reads of the address and title: a tree read while the page moved on is read again.
        #[cfg(target_os = "macos")]
        let (fetch, before) = (30, self.header().await?);
        #[cfg(not(target_os = "macos"))]
        let fetch = (limit + 2).min(30);
        let tree = match self.ax_tree(fetch).await {
            Ok(tree) => tree,
            // The page opened a dialog while the call waited (an action just ended, and its script was still busy): the
            // dialog is the page's state now, and what this snapshot reports.
            Err(error) => {
                return match self.dialog_note() {
                    Ok(Some(note)) if self.ctx.guard().is_ok() => Ok(Listed::note(note)),
                    _ => Err(error),
                };
            }
        };
        #[cfg(target_os = "macos")]
        let ((url, title), nodes) = {
            let after = self.header().await?;
            let nodes = if after == before {
                tree
            } else {
                self.ax_tree(fetch).await.unwrap_or(tree)
            };
            (after, nodes)
        };
        #[cfg(target_os = "macos")]
        let nodes = self.named_labels(nodes).await;
        #[cfg(not(target_os = "macos"))]
        let nodes = tree;
        let by_id: HashMap<&str, &AxNode> = nodes
            .iter()
            .map(|node| (node.node_id.as_str(), node))
            .collect();
        let mut root = nodes.first();
        if let Some(target) = target {
            let object = self.element(target).await?;
            let described = self.backend_node(&object).await?;
            root = described.and_then(|id| {
                nodes
                    .iter()
                    .find(|node| node.backend_dom_node_id == Some(id))
            });
            if root.is_none() {
                return Err(ToolError::new("The target has no accessibility snapshot."));
            }
        }
        #[cfg(not(target_os = "macos"))]
        let url = self.tab.source()?;
        #[cfg(not(target_os = "macos"))]
        let title = self.tab.title()?;
        let mut lines = vec![
            format!("URL: {}", json(&bounded(&url, 8192))),
            format!("Title: {}", json(&bounded(&title, 2000))),
        ];
        let none = HashSet::new();
        let mut body = Listing::default();
        if let Some(root) = root {
            self.walk(&by_id, root, limit, bounds, &none, boxes, &mut body)
                .await;
        }
        #[allow(unused_mut)]
        let mut moved = 0;
        // A cut never drops a dialog, or an overlay that covers much of the window: each is listed first, and the page
        // after it.
        #[cfg(target_os = "macos")]
        if body.seen.len() < nodes.len() && target.is_none() && bounds.nodes == NODE_LIMIT {
            let roots = self.modal_roots(&nodes).await;
            let mut up = Listing::default();
            let mut covered: HashSet<&str> = HashSet::new();
            for root in roots {
                if moved >= MOVED_ROOTS || covered.contains(root.node_id.as_str()) {
                    continue;
                }
                let mut one = Listing::default();
                let mut inside = HashSet::new();
                self.moved_up(&by_id, root, &covered, boxes, &mut inside, &mut one)
                    .await;
                if inside.iter().any(|id| !body.seen.contains(id)) {
                    moved += 1;
                    covered.extend(inside);
                    up.seen.extend(one.seen);
                    up.length += one.length;
                    up.lines.extend(one.lines);
                }
            }
            if moved > 0 {
                lines.push(
                    "Moved up from later in the page (a dialog or overlay the cut would leave out):".into(),
                );
                let rest = Bounds {
                    text: bounds.text.saturating_sub(up.length),
                    ..bounds
                };
                body = Listing::default();
                if let Some(root) = root {
                    self.walk(&by_id, root, limit, rest, &covered, boxes, &mut body)
                        .await;
                }
                lines.extend(up.lines);
                lines.push("Page:".into());
                body.seen.extend(up.seen);
            }
        }
        lines.extend(body.lines);
        Ok(Listed {
            lines,
            total: nodes.len(),
            listed: body.seen.len(),
            moved,
        })
    }

    /// The page as text: [`Self::listed`] within a snapshot's bounds, and a note if they cut it.
    pub async fn snapshot(
        &self,
        target: Option<&str>,
        depth: Option<u32>,
        boxes: bool,
    ) -> Result<String, ToolError> {
        let Listed {
            mut lines,
            total,
            listed,
            moved,
        } = self.listed(target, depth, boxes, SNAPSHOT).await?;
        #[cfg(target_os = "macos")]
        if listed < total {
            let up = match moved {
                0 => String::new(),
                1 => "; a dialog or overlay was moved up to the top".into(),
                count => format!("; {count} dialogs or overlays were moved up to the top"),
            };
            lines.push(format!(
                "[Snapshot cut: {} of {total} accessibility nodes not listed (requested depth, node count or output size){up}. Use a target or browser_find to narrow it.]",
                total - listed
            ));
        }
        #[cfg(not(target_os = "macos"))]
        if listed < total {
            let _ = moved;
            lines.push(
                "[Snapshot bounded by requested depth, node count or output size. Use a target or browser_find to narrow it.]"
                    .to_string(),
            );
        }
        Ok(bounded(&lines.join("\n"), TEXT_LIMIT))
    }

    /// A dialog or overlay moved up to the top, listed for what can be done in it: its own line, then its buttons and
    /// links, its other controls, and its other named nodes, within [`MOVED`]. Its nodes (but those in `skip`) go into
    /// `inside`, listed or not, so the page after it leaves them out.
    #[cfg(target_os = "macos")]
    async fn moved_up<'n>(
        &self,
        by_id: &HashMap<&'n str, &'n AxNode>,
        root: &'n AxNode,
        skip: &HashSet<&'n str>,
        boxes: bool,
        inside: &mut HashSet<&'n str>,
        out: &mut Listing<'n>,
    ) {
        let mut order: Vec<&AxNode> = Vec::new();
        let mut stack = vec![root];
        while let Some(node) = stack.pop() {
            let id = node.node_id.as_str();
            if order.len() >= MOVED_LOOK || skip.contains(id) || !inside.insert(id) {
                continue;
            }
            order.push(node);
            for child in node.child_ids.iter().rev() {
                if let Some(child) = by_id.get(child.as_str()) {
                    stack.push(child);
                }
            }
        }
        let rank = |node: &AxNode| -> u8 {
            let role = text_of(&node.role);
            if node.ignored {
                4
            } else if std::ptr::eq(node, root) {
                0
            } else if role == "button" || role == "link" {
                1
            } else if CONTROLS.contains(&role.as_str()) {
                2
            } else if !text_of(&node.name).trim().is_empty() {
                3
            } else {
                4
            }
        };
        let mut picked: Vec<(u8, &AxNode)> = order
            .into_iter()
            .map(|node| (rank(node), node))
            .filter(|(rank, _)| *rank < 4)
            .collect();
        picked.sort_by_key(|(rank, _)| *rank);
        let none = HashSet::new();
        for (rank, node) in picked {
            if out.seen.len() >= MOVED.nodes || out.length >= MOVED.text {
                break;
            }
            let mut one = Listing::default();
            let boxed = boxes && out.seen.len() < BOX_LIMIT;
            self.walk(by_id, node, 0, MOVED, &none, boxed, &mut one)
                .await;
            out.seen.insert(node.node_id.as_str());
            for line in one.lines {
                let line = if rank == 0 { line } else { format!("  {line}") };
                out.length += line.chars().count();
                out.lines.push(line);
            }
        }
    }

    /// The tree with each label that has no text of its own (a styled checkbox's) named after its checkbox or radio
    /// ([`LABELS`]), so a snapshot says what clicking it does.
    #[cfg(target_os = "macos")]
    async fn named_labels(&self, mut nodes: Vec<AxNode>) -> Vec<AxNode> {
        let Ok(Some(list)) = self.eval_object(LABELS).await else {
            return nodes;
        };
        let count = self
            .call::<u32>(&list, "function() { return this.length; }", Vec::new())
            .await
            .ok()
            .flatten()
            .unwrap_or(0);
        let mut backends = Vec::new();
        for index in 0..count.min(40) {
            let element = self
                .call_object(
                    &list,
                    "function(index) { return this[index]; }",
                    vec![by_value(ArgValue::Number(f64::from(index)))],
                )
                .await;
            backends.push(match element {
                Ok(Some(element)) => self.backend_node(&element).await.ok().flatten(),
                _ => None,
            });
        }
        let at: HashMap<i64, usize> = nodes
            .iter()
            .enumerate()
            .filter_map(|(index, node)| node.backend_dom_node_id.map(|id| (id, index)))
            .collect();
        for pair in backends.chunks(2) {
            let [Some(label), Some(input)] = pair else {
                continue;
            };
            let (Some(&label), Some(&input)) = (at.get(label), at.get(input)) else {
                continue;
            };
            let name = nodes
                .get(input)
                .map(|node| text_of(&node.name))
                .unwrap_or_default();
            if let Some(node) = nodes.get_mut(label)
                && !name.trim().is_empty()
                && text_of(&node.name).trim().is_empty()
            {
                node.name = Some(AxValue {
                    value: Some(Scalar::Text(name)),
                });
                node.ignored = false;
            }
        }
        nodes
    }

    /// The roots of the dialogs and overlays on the page, in document order: dialog roles, modal nodes, and what
    /// [`OVERLAYS`] finds.
    #[cfg(target_os = "macos")]
    async fn modal_roots<'n>(&self, nodes: &'n [AxNode]) -> Vec<&'n AxNode> {
        let overlays = self.overlays().await;
        nodes
            .iter()
            .filter(|node| {
                let role = text_of(&node.role);
                let modal = node.properties.iter().any(|property| {
                    property.name == "modal" && property.value.value == Some(Scalar::Bool(true))
                });
                (!node.ignored && (role == "dialog" || role == "alertdialog" || modal))
                    || node
                        .backend_dom_node_id
                        .is_some_and(|id| overlays.contains(&id))
            })
            .collect()
    }

    /// The backend nodes of what [`OVERLAYS`] finds; none if the page cannot say.
    #[cfg(target_os = "macos")]
    async fn overlays(&self) -> Vec<i64> {
        let Ok(Some(list)) = self.eval_object(OVERLAYS).await else {
            return Vec::new();
        };
        let count = self
            .call::<u32>(&list, "function() { return this.length; }", Vec::new())
            .await
            .ok()
            .flatten()
            .unwrap_or(0);
        let mut ids = Vec::new();
        for index in 0..count.min(4) {
            if let Ok(Some(element)) = self
                .call_object(
                    &list,
                    "function(index) { return this[index]; }",
                    vec![by_value(ArgValue::Number(f64::from(index)))],
                )
                .await
                && let Ok(Some(id)) = self.backend_node(&element).await
            {
                ids.push(id);
            }
        }
        ids
    }

    /// What a snapshot says while the page is blocked on a dialog, if it is.
    fn dialog_note(&self) -> Result<Option<String>, ToolError> {
        let view = self.ctx.engine.tool_view(&self.bot.id)?;
        Ok(view.dialog.map(|dialog| {
            format!(
                "Page dialog ({}): {}\nUse browser_handle_dialog before continuing.",
                dialog.kind,
                bounded(&dialog.message, 4000)
            )
        }))
    }

    /// The ref of a backend node: the one it already has in this document, or the next. Empty for no backing element.
    pub(super) fn reference(&self, backend: Option<i64>) -> String {
        let Some(backend) = backend.filter(|id| *id != 0) else {
            return String::new();
        };
        let mut state = self.page.state.borrow_mut();
        let reference = match state.reverse.get(&backend) {
            Some(known) => known.clone(),
            None => {
                state.next_ref += 1;
                format!("n{}_{}", state.document, state.next_ref)
            }
        };
        state.reverse.insert(backend, reference.clone());
        state.refs.insert(reference.clone(), backend);
        reference
    }

    /// Lines of the snapshot that match plain text (any case) or a simple regular expression, each with the line before
    /// and after it.
    pub async fn find(&self, text: Option<&str>, regex: Option<&str>) -> Result<String, ToolError> {
        if text.is_some() == regex.is_some() {
            return Err(ToolError::new("Supply text or regex, not both."));
        }
        // On a Mac the search covers the whole tree, not only what a snapshot lists, and its refs are as good.
        #[cfg(target_os = "macos")]
        let (snapshot, cut) = {
            let listed = self.listed(None, Some(28), false, SEARCH).await?;
            let cut = (listed.listed < listed.total).then(|| {
                format!(
                    "[Search cut: {} of {} accessibility nodes not searched (depth, size or the 5 s search time).]",
                    listed.total - listed.listed,
                    listed.total
                )
            });
            (listed.lines.join("\n"), cut)
        };
        #[cfg(not(target_os = "macos"))]
        let snapshot = self.snapshot(None, None, false).await?;
        let lines: Vec<&str> = snapshot.split('\n').collect();
        let pattern = regex.map(simple_regex).transpose()?;
        let lowered = text.map(str::to_lowercase);
        let mut hits = BTreeSet::new();
        for (index, line) in lines.iter().enumerate() {
            let matched = match (&pattern, &lowered) {
                (Some(pattern), _) => pattern.is_match(line),
                (None, Some(text)) => line.to_lowercase().contains(text.as_str()),
                (None, None) => false,
            };
            if matched {
                hits.extend(
                    index.saturating_sub(1)..=(index + 1).min(lines.len().saturating_sub(1)),
                );
            }
        }
        let found: Vec<&str> = hits
            .iter()
            .take(100)
            .filter_map(|index| lines.get(*index).copied())
            .collect();
        #[cfg(not(target_os = "macos"))]
        let cut: Option<String> = None;
        let answer = if found.is_empty() {
            MISS.to_string()
        } else {
            bounded(&found.join("\n"), TEXT_LIMIT)
        };
        Ok(match cut {
            Some(cut) => format!("{answer}\n{cut}"),
            None => answer,
        })
    }
}
