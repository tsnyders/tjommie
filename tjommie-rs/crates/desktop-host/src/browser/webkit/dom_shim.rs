//! The DevTools methods B2 adds on WebKit (plan §2 table, B2 list): DOM nodes and boxes, the accessibility tree,
//! network bodies, dialogs, file choosers, frames, emulation and HTML5 drop. Page facts come from `dom.js`; Rust
//! gives them Chrome's shapes, so the tools read them as on Windows.
//!
//! Gaps, answered plainly: subresource bodies other than fetch and XHR, `prefers-reduced-motion`, `forced-colors`
//! and `prefers-contrast` emulation, and `Runtime.terminateExecution` (WebKit cannot stop a running script).

use base64::Engine as _;
use serde::Deserialize;
use serde_json::{Value, json};

use super::super::page::{DOM_JS, LARGEST};
use super::super::wire::Viewport;
use super::{ARGS, EMPTY, LocalBoxFuture, PRELUDE, Page, ShimError, ShimMethod, parse};

/// The most a drop or a script-set file input carries, as the upload tool allows (`tools/files.rs`).
const FILE_LIMIT: u64 = 20 * 1024 * 1024;
/// The accessibility tree stops at this many nodes; a page bigger than that is cut, not refused.
const AX_LIMIT: u32 = 20_000;

/// Runs `script` with `dom` (the `dom.js` API), `__tj` and `__tjA` (the parameters) in scope; it returns JSON text.
/// A thrown error becomes the method's error message, as Chrome's would be.
async fn dom_run(page: &Page, script: &str, params: &str) -> Result<Value, ShimError> {
    let body = format!(
        "{DOM_JS}\n{PRELUDE}const dom = globalThis[Symbol.for('tjommie.dom')];\ntry {{\n{script}\n}} catch (error) {{\n  return JSON.stringify({{__tjError: String(error && error.message || error)}});\n}}"
    );
    let text = page.call_js(&body, &[(ARGS, params)]).await?;
    let value: Value = serde_json::from_str(text.as_deref().unwrap_or("null"))
        .map_err(|_| ShimError::Failed("The page gave an unreadable answer".to_owned()))?;
    if let Some(error) = value.get("__tjError").and_then(Value::as_str) {
        return Err(ShimError::Failed(error.to_owned()));
    }
    Ok(value)
}

/// The node a method names, by `objectId` or `backendNodeId`.
const TARGET: &str = "const n = __tjA.objectId ? __tj.get(__tjA.objectId) : dom.node(__tjA.backendNodeId);\nif (!(n instanceof Node)) throw new Error(\"Object id doesn't reference a Node\");\n";

shim!(DomEnable, "DOM.enable", |_page, _params| {
    Ok(EMPTY.to_owned())
});
shim!(DomDisable, "DOM.disable", |_page, _params| {
    Ok(EMPTY.to_owned())
});
shim!(
    AccessibilityEnable,
    "Accessibility.enable",
    |_page, _params| { Ok(EMPTY.to_owned()) }
);
shim!(
    AccessibilityDisable,
    "Accessibility.disable",
    |_page, _params| { Ok(EMPTY.to_owned()) }
);

shim!(DomResolveNode, "DOM.resolveNode", |page, params| {
    let value = dom_run(
        page,
        "return JSON.stringify({object: __tj.remote(dom.node(__tjA.backendNodeId), false, __tjA.objectGroup)});",
        params,
    )
    .await?;
    Ok(value.to_string())
});

shim!(DomDescribeNode, "DOM.describeNode", |page, params| {
    let script = format!(
        "{TARGET}return JSON.stringify({{node: {{nodeId: 0, backendNodeId: dom.id(n), nodeType: n.nodeType, nodeName: n.nodeName, localName: n.localName || '', nodeValue: ''}}}});"
    );
    Ok(dom_run(page, &script, params).await?.to_string())
});

shim!(DomGetBoxModel, "DOM.getBoxModel", |page, params| {
    let script = format!(
        "{TARGET}const q = n.nodeType === 1 ? dom.box(n) : null;\nif (!q) throw new Error('Could not compute box model.');\nreturn JSON.stringify({{model: {{content: q, padding: q, border: q, margin: q, width: q[2] - q[0], height: q[5] - q[1]}}}});"
    );
    Ok(dom_run(page, &script, params).await?.to_string())
});

shim!(
    /// `DOM.getNodeForLocation`: the deepest element at a page point, through open shadow roots.
    DomGetNodeForLocation,
    "DOM.getNodeForLocation",
    |page, params| {
        let value = dom_run(
            page,
            "const found = dom.hit(__tjA.x, __tjA.y);\nif (!found) throw new Error('No node found at given location');\nreturn JSON.stringify({backendNodeId: found});",
            params,
        )
        .await?;
        let mut value = value;
        if let Some(fields) = value.as_object_mut() {
            fields.insert("frameId".to_owned(), page.frame_id().into());
        }
        Ok(value.to_string())
    }
);

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct FileInputParams {
    #[serde(default)]
    files: Vec<String>,
}

/// Each file's name, type and base64 bytes, for a script-made `File`; at most [`FILE_LIMIT`] together.
fn read_files(paths: &[String]) -> Result<Vec<Value>, ShimError> {
    let mut total = 0u64;
    let mut out = Vec::with_capacity(paths.len());
    for path in paths {
        let path = std::path::Path::new(path);
        let bytes = std::fs::read(path)
            .map_err(|_| ShimError::Failed("A file to upload could not be read".to_owned()))?;
        total = total.saturating_add(bytes.len() as u64);
        if total > FILE_LIMIT {
            return Err(ShimError::Failed(
                "Uploads are limited to 20 MiB combined".to_owned(),
            ));
        }
        let name = path
            .file_name()
            .map(|name| name.to_string_lossy().into_owned())
            .unwrap_or_default();
        out.push(json!({
            "name": name,
            "type": mime_of(&name),
            "data": base64::engine::general_purpose::STANDARD.encode(bytes),
        }));
    }
    Ok(out)
}

/// A MIME type for a file name, for the few types pages check on upload; everything else is untyped.
fn mime_of(name: &str) -> &'static str {
    let extension = name
        .rsplit_once('.')
        .map(|(_, ext)| ext.to_ascii_lowercase());
    match extension.as_deref() {
        Some("png") => "image/png",
        Some("jpg" | "jpeg") => "image/jpeg",
        Some("gif") => "image/gif",
        Some("webp") => "image/webp",
        Some("svg") => "image/svg+xml",
        Some("pdf") => "application/pdf",
        Some("txt") => "text/plain",
        Some("csv") => "text/csv",
        Some("json") => "application/json",
        Some("html" | "htm") => "text/html",
        Some("zip") => "application/zip",
        _ => "",
    }
}

const SET_FILES: &str = r#"
const input = __tjA.objectId ? __tj.get(__tjA.objectId) : dom.node(__tjA.backendNodeId);
if (!(input instanceof HTMLInputElement) || input.type !== 'file') throw new Error('Node is not a file input element');
const carried = new DataTransfer();
for (const file of __tjA.read) {
  const bytes = Uint8Array.from(atob(file.data), (c) => c.charCodeAt(0));
  carried.items.add(new File([bytes], file.name, {type: file.type}));
}
input.files = carried.files;
input.dispatchEvent(new Event('input', {bubbles: true, composed: true}));
input.dispatchEvent(new Event('change', {bubbles: true}));
return '{}';
"#;

shim!(
    /// `DOM.setFileInputFiles`: completes the file chooser the page opened (the files the page sees are real), or,
    /// with none open, sets the input's files from a script (the page sees untrusted `input` and `change`).
    DomSetFileInputFiles,
    "DOM.setFileInputFiles",
    |page, params| {
        let parsed: FileInputParams = parse(params)?;
        if page.has_chooser() {
            page.choose_files(&parsed.files);
            return Ok(EMPTY.to_owned());
        }
        let mut args: Value = serde_json::from_str(params)
            .map_err(|_| ShimError::Failed("bad parameters".to_owned()))?;
        let read = Value::Array(read_files(&parsed.files)?);
        if let Some(fields) = args.as_object_mut() {
            fields.insert("read".to_owned(), read);
        }
        dom_run(page, SET_FILES, &args.to_string()).await?;
        Ok(EMPTY.to_owned())
    }
);

#[derive(Deserialize)]
struct AxParams {
    #[serde(default)]
    depth: Option<u32>,
}

/// One node's raw facts from `dom.js` `ax()`.
#[derive(Debug, Default, Deserialize)]
#[serde(default)]
struct Fact {
    id: u64,
    tag: String,
    name: String,
    children: Vec<u64>,
    role: Option<String>,
    #[serde(rename = "type")]
    kind: Option<String>,
    href: bool,
    level: Option<f64>,
    multiple: bool,
    size: u32,
    value: Option<String>,
    password: bool,
    editable: bool,
    checked: Option<Value>,
    disabled: bool,
    expanded: Option<bool>,
    selected: Option<bool>,
    readonly: bool,
    required: bool,
}

/// The role Chrome gives an element with no `role` attribute (`None`: an ignored, generic node).
fn implicit_role(fact: &Fact) -> Option<&'static str> {
    let role = match fact.tag.as_str() {
        "#document" => "RootWebArea",
        "#text" => "StaticText",
        "a" if fact.href => "link",
        "button" | "summary" => "button",
        "input" => match fact.kind.as_deref().unwrap_or("text") {
            "button" | "submit" | "reset" | "image" | "file" => "button",
            "checkbox" => "checkbox",
            "radio" => "radio",
            "range" => "slider",
            "number" => "spinbutton",
            "search" => "searchbox",
            _ => "textbox",
        },
        "textarea" => "textbox",
        "select" if fact.multiple || fact.size > 1 => "listbox",
        "select" => "combobox",
        "option" => "option",
        "h1" | "h2" | "h3" | "h4" | "h5" | "h6" => "heading",
        "img" => "image",
        "ul" | "ol" | "menu" => "list",
        "li" => "listitem",
        "nav" => "navigation",
        "main" => "main",
        "header" => "banner",
        "footer" => "contentinfo",
        "aside" => "complementary",
        "form" => "form",
        "section" => "region",
        "article" => "article",
        "table" => "table",
        "tr" => "row",
        "td" => "cell",
        "th" => "columnheader",
        "p" => "paragraph",
        "label" => "LabelText",
        "fieldset" => "group",
        "dialog" => "dialog",
        "details" => "group",
        "progress" => "progressbar",
        "hr" => "separator",
        "blockquote" => "blockquote",
        "figure" => "figure",
        "dl" => "list",
        "dt" | "dd" => "listitem",
        "iframe" => "Iframe",
        _ if fact.editable => "textbox",
        _ => return None,
    };
    Some(role)
}

fn text_value(value: impl Into<Value>) -> Value {
    json!({ "type": "string", "value": value.into() })
}

fn property(name: &str, value: impl Into<Value>) -> Value {
    json!({ "name": name, "value": { "type": "boolean", "value": value.into() } })
}

/// One fact as a Chrome `AXNode`. A password field is marked `protected` and never carries a value.
fn ax_node(fact: &Fact) -> Value {
    let explicit = fact
        .role
        .as_deref()
        .filter(|role| !matches!(*role, "none" | "presentation") || fact.tag == "#document");
    let role = explicit.or_else(|| implicit_role(fact));
    let ignored = role.is_none()
        || matches!(fact.role.as_deref(), Some("none" | "presentation"))
        || (role == Some("StaticText") && fact.name.is_empty());
    let mut node = json!({
        "nodeId": fact.id.to_string(),
        "ignored": ignored,
        "role": { "type": "role", "value": role.unwrap_or("generic") },
        "name": { "type": "computedString", "value": fact.name },
        "backendDOMNodeId": fact.id,
        "childIds": fact.children.iter().map(u64::to_string).collect::<Vec<_>>(),
    });
    let mut properties = Vec::new();
    if fact.password {
        properties.push(property("protected", true));
    } else if let Some(value) = &fact.value {
        if let Some(fields) = node.as_object_mut() {
            fields.insert("value".to_owned(), text_value(value.as_str()));
        }
    }
    if let Some(level) = fact
        .level
        .filter(|level| level.is_finite() && *level >= 1.0)
    {
        properties.push(
            json!({ "name": "level", "value": { "type": "integer", "value": level as i64 } }),
        );
    }
    match &fact.checked {
        Some(Value::Bool(checked)) => {
            properties.push(json!({ "name": "checked", "value": { "type": "tristate", "value": if *checked { "true" } else { "false" } } }));
        }
        Some(Value::String(mixed)) if mixed == "mixed" => {
            properties.push(
                json!({ "name": "checked", "value": { "type": "tristate", "value": "mixed" } }),
            );
        }
        _ => {}
    }
    if fact.disabled {
        properties.push(property("disabled", true));
    }
    if let Some(expanded) = fact.expanded {
        properties.push(property("expanded", expanded));
    }
    if let Some(selected) = fact.selected {
        properties.push(property("selected", selected));
    }
    if fact.readonly {
        properties.push(property("readonly", true));
    }
    if fact.required {
        properties.push(property("required", true));
    }
    if fact.editable {
        properties
            .push(json!({ "name": "editable", "value": { "type": "token", "value": "richtext" } }));
    }
    if let Some(fields) = node.as_object_mut() {
        fields.insert("properties".to_owned(), Value::Array(properties));
    }
    node
}

shim!(
    /// `Accessibility.getFullAXTree`: the page's tree from DOM facts (WebKit's own tree is not reachable from a
    /// script), with Chrome's roles and the properties the snapshot shows.
    AccessibilityGetFullAxTree,
    "Accessibility.getFullAXTree",
    |page, params| {
        let parsed: AxParams = parse(params)?;
        let args = json!({ "depth": parsed.depth.unwrap_or(u32::MAX).min(10_000), "limit": AX_LIMIT });
        let facts = dom_run(
            page,
            "return JSON.stringify(dom.ax(__tjA.depth, __tjA.limit));",
            &args.to_string(),
        )
        .await?;
        let facts: Vec<Fact> = serde_json::from_value(facts)
            .map_err(|_| ShimError::Failed("The page gave an unreadable tree".to_owned()))?;
        let nodes: Vec<Value> = facts.iter().map(ax_node).collect();
        Ok(json!({ "nodes": nodes }).to_string())
    }
);

shim!(NetworkEnable, "Network.enable", |page, _params| {
    page.network_on.set(true);
    Ok(EMPTY.to_owned())
});
shim!(NetworkDisable, "Network.disable", |page, _params| {
    page.network_on.set(false);
    Ok(EMPTY.to_owned())
});

shim!(
    /// `Network.getResponseBody`: the document's HTML, or a fetch or XHR text body the page read; other bodies are
    /// not kept on this Mac (a gap).
    NetworkGetResponseBody,
    "Network.getResponseBody",
    |page, params| {
        let value = dom_run(
            page,
            "return JSON.stringify({body: dom.body(String(__tjA.requestId)), base64Encoded: false});",
            params,
        )
        .await?;
        Ok(value.to_string())
    }
);

shim!(
    RuntimeDiscardConsoleEntries,
    "Runtime.discardConsoleEntries",
    |_page, _params| { Ok(EMPTY.to_owned()) }
);

shim!(
    /// WebKit cannot stop a running script (a gap); the tools' own time limit still ends the wait.
    RuntimeTerminateExecution,
    "Runtime.terminateExecution",
    |_page, _params| { Ok(EMPTY.to_owned()) }
);

#[derive(Deserialize)]
struct InterceptParams {
    enabled: bool,
}

shim!(
    PageSetInterceptFileChooser,
    "Page.setInterceptFileChooserDialog",
    |page, params| {
        let parsed: InterceptParams = parse(params)?;
        page.intercept.set(parsed.enabled);
        if !parsed.enabled {
            page.choose_files(&[]);
        }
        Ok(EMPTY.to_owned())
    }
);

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct DialogParams {
    accept: bool,
    #[serde(default)]
    prompt_text: Option<String>,
}

shim!(
    PageHandleJavaScriptDialog,
    "Page.handleJavaScriptDialog",
    |page, params| {
        let parsed: DialogParams = parse(params)?;
        page.answer_dialog(parsed.accept, parsed.prompt_text.as_deref())?;
        Ok(EMPTY.to_owned())
    }
);

/// The frame facts, read in the private world so the page's own scripts cannot change what they say.
const FRAMES: &str = "return JSON.stringify({url: location.href, origin: location.origin, frames: window.frames.length});";

#[derive(Deserialize)]
struct FrameFacts {
    url: String,
    origin: String,
    frames: usize,
}

/// `Page.getFrameTree`'s answer for the main frame and its child frames (counted; their own addresses are not read).
fn frame_tree(id: &str, facts: &FrameFacts) -> Value {
    let children: Vec<Value> = (0..facts.frames)
        .map(|index| {
            json!({ "frame": { "id": format!("{id}-{index}"), "parentId": id, "loaderId": "", "url": "", "securityOrigin": "", "mimeType": "text/html" } })
        })
        .collect();
    json!({
        "frameTree": {
            "frame": { "id": id, "loaderId": id, "url": facts.url, "securityOrigin": facts.origin, "mimeType": "text/html" },
            "childFrames": children,
        }
    })
}

shim!(PageGetFrameTree, "Page.getFrameTree", |page, _params| {
    let text = page.call_js_in(FRAMES, &[], true).await?;
    let facts: FrameFacts = serde_json::from_str(text.as_deref().unwrap_or("null"))
        .map_err(|_| ShimError::Failed("The page gave an unreadable frame tree".to_owned()))?;
    Ok(frame_tree(&page.frame_id(), &facts).to_string())
});

/// The execution context id of the private login world (the page's own is 1).
pub(super) const PRIVATE_CONTEXT: i64 = 2;

shim!(
    /// `Page.createIsolatedWorld`: every isolated world here is the one private login world.
    PageCreateIsolatedWorld,
    "Page.createIsolatedWorld",
    |_page, _params| { Ok(json!({ "executionContextId": PRIVATE_CONTEXT }).to_string()) }
);

#[derive(Deserialize)]
struct MediaFeature {
    name: String,
    value: String,
}

#[derive(Deserialize)]
struct MediaParams {
    #[serde(default)]
    media: String,
    #[serde(default)]
    features: Vec<MediaFeature>,
}

/// The colour scheme to emulate (`""`: the system's), or the feature this Mac cannot emulate.
fn media_plan(features: &[MediaFeature]) -> Result<String, String> {
    let mut scheme = String::new();
    for feature in features {
        match feature.name.as_str() {
            "prefers-color-scheme" => scheme = feature.value.clone(),
            other if !feature.value.is_empty() => return Err(other.to_owned()),
            _ => {}
        }
    }
    Ok(scheme)
}

shim!(
    /// `Emulation.setEmulatedMedia`: print or screen, and light or dark. Reduced motion, forced colours and contrast
    /// cannot be emulated on this Mac (a gap) and are refused by name.
    EmulationSetEmulatedMedia,
    "Emulation.setEmulatedMedia",
    |page, params| {
        let parsed: MediaParams = parse(params)?;
        let scheme = media_plan(&parsed.features).map_err(|feature| {
            ShimError::Failed(format!("Emulating {feature} is not available on this Mac"))
        })?;
        page.emulate_media(&parsed.media, &scheme);
        Ok(EMPTY.to_owned())
    }
);

#[derive(Deserialize)]
struct MetricsParams {
    width: f64,
    height: f64,
}

shim!(
    /// `Emulation.setDeviceMetricsOverride`: the page's window takes the size (a width or height of 0 keeps the
    /// current one); scale and mobile are not emulated.
    EmulationSetDeviceMetricsOverride,
    "Emulation.setDeviceMetricsOverride",
    |page, params| {
        let parsed: MetricsParams = parse(params)?;
        let now = page.viewport.get();
        let side = |asked: f64, current: u32| {
            if asked.is_finite() && asked >= 1.0 {
                (asked as u32).min(LARGEST)
            } else {
                current
            }
        };
        page.override_size(Viewport {
            width: side(parsed.width, now.width),
            height: side(parsed.height, now.height),
        });
        Ok(EMPTY.to_owned())
    }
);

shim!(
    EmulationClearDeviceMetricsOverride,
    "Emulation.clearDeviceMetricsOverride",
    |page, _params| {
        page.clear_size();
        Ok(EMPTY.to_owned())
    }
);

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct DragParams {
    #[serde(rename = "type")]
    kind: String,
    x: f64,
    y: f64,
    #[serde(default)]
    data: DragData,
}

#[derive(Deserialize, Default)]
#[serde(default)]
struct DragData {
    items: Vec<Value>,
    files: Vec<String>,
}

shim!(
    /// `Input.dispatchDragEvent`: an HTML5 drop made by script (`dragenter`, `dragover`, `drop`, untrusted), carrying
    /// MIME items and files, read here.
    InputDispatchDragEvent,
    "Input.dispatchDragEvent",
    |page, params| {
        let parsed: DragParams = parse(params)?;
        if !matches!(parsed.kind.as_str(), "dragEnter" | "dragOver" | "drop" | "dragCancel") {
            return Err(ShimError::Failed(format!(
                "unknown drag event type {}",
                parsed.kind
            )));
        }
        if parsed.kind == "dragCancel" {
            return Ok(EMPTY.to_owned());
        }
        // The files are read once, at the start of the gesture; later steps reuse the page's DataTransfer.
        let files = if parsed.kind == "dragEnter" {
            read_files(&parsed.data.files)?
        } else {
            Vec::new()
        };
        let args = json!({
            "type": parsed.kind, "x": parsed.x, "y": parsed.y,
            "items": parsed.data.items, "files": files,
        });
        let done = dom_run(
            page,
            "return JSON.stringify(dom.drag(__tjA.type, __tjA.x, __tjA.y, __tjA.items, __tjA.files));",
            &args.to_string(),
        )
        .await?;
        if done == Value::Bool(false) {
            return Err(ShimError::Failed(
                "No element at the drop point".to_owned(),
            ));
        }
        Ok(EMPTY.to_owned())
    }
);

#[derive(Deserialize)]
struct FolderParams {
    home: String,
}

shim!(
    /// `Tj.setDownloadFolder`: the bot's home folder; downloads go to its `browser-files` folder.
    TjSetDownloadFolder,
    "Tj.setDownloadFolder",
    |page, params| {
        let parsed: FolderParams = parse(params)?;
        page.home.replace(Some(std::path::PathBuf::from(parsed.home)));
        Ok(EMPTY.to_owned())
    }
);

#[cfg(test)]
mod tests {
    use super::*;

    fn fact(text: &str) -> Fact {
        serde_json::from_str(text).unwrap()
    }

    #[test]
    fn form_controls_get_chromes_roles() {
        let cases = [
            (r#"{"tag":"input","type":"text"}"#, "textbox"),
            (r#"{"tag":"input","type":"email"}"#, "textbox"),
            (
                r#"{"tag":"input","type":"password","password":true}"#,
                "textbox",
            ),
            (r#"{"tag":"input","type":"submit"}"#, "button"),
            (r#"{"tag":"input","type":"file"}"#, "button"),
            (r#"{"tag":"input","type":"checkbox"}"#, "checkbox"),
            (r#"{"tag":"input","type":"radio"}"#, "radio"),
            (r#"{"tag":"input","type":"range"}"#, "slider"),
            (r#"{"tag":"input","type":"number"}"#, "spinbutton"),
            (r#"{"tag":"input","type":"search"}"#, "searchbox"),
            (r#"{"tag":"textarea"}"#, "textbox"),
            (r#"{"tag":"select"}"#, "combobox"),
            (r#"{"tag":"select","multiple":true}"#, "listbox"),
            (r#"{"tag":"select","size":4}"#, "listbox"),
            (r#"{"tag":"a","href":true}"#, "link"),
            (r#"{"tag":"h2","level":2}"#, "heading"),
            (r#"{"tag":"label"}"#, "LabelText"),
            (r##"{"tag":"#document"}"##, "RootWebArea"),
            (r##"{"tag":"#text","name":"Hi"}"##, "StaticText"),
        ];
        for (text, role) in cases {
            let node = ax_node(&fact(text));
            assert_eq!(node["role"]["value"], role, "{text}");
            assert_eq!(node["ignored"], false, "{text}");
        }
    }

    #[test]
    fn an_explicit_role_wins_and_generic_boxes_are_ignored() {
        let node = ax_node(&fact(r#"{"tag":"div","role":"button","name":"Go"}"#));
        assert_eq!(node["role"]["value"], "button");
        assert_eq!(node["name"]["value"], "Go");
        assert_eq!(node["ignored"], false);
        assert_eq!(ax_node(&fact(r#"{"tag":"div"}"#))["ignored"], true);
        assert_eq!(ax_node(&fact(r#"{"tag":"a"}"#))["ignored"], true);
        assert_eq!(
            ax_node(&fact(r#"{"tag":"ul","role":"presentation"}"#))["ignored"],
            true
        );
    }

    #[test]
    fn a_password_is_protected_and_has_no_value() {
        let node = ax_node(&fact(
            r#"{"id":7,"tag":"input","type":"password","password":true,"value":"never"}"#,
        ));
        assert!(node.get("value").is_none());
        let text = node.to_string();
        assert!(!text.contains("never"));
        assert!(text.contains(r#""name":"protected""#));
    }

    #[test]
    fn ids_states_and_children_take_chromes_shape() {
        let node = ax_node(&fact(
            r#"{"id":5,"tag":"input","type":"checkbox","name":"Agree","checked":true,"required":true,"disabled":true,"children":[6,7]}"#,
        ));
        assert_eq!(node["nodeId"], "5");
        assert_eq!(node["backendDOMNodeId"], 5);
        assert_eq!(node["childIds"], json!(["6", "7"]));
        let properties = node["properties"].as_array().unwrap();
        let named = |name: &str| {
            properties
                .iter()
                .find(|p| p["name"] == name)
                .map(|p| p["value"]["value"].clone())
        };
        assert_eq!(named("checked"), Some(json!("true")));
        assert_eq!(named("required"), Some(json!(true)));
        assert_eq!(named("disabled"), Some(json!(true)));
        let mixed = ax_node(&fact(
            r#"{"tag":"input","type":"checkbox","checked":"mixed"}"#,
        ));
        assert_eq!(mixed["properties"][0]["value"]["value"], "mixed");
    }

    #[test]
    fn the_tree_parses_as_the_tools_read_it() {
        let nodes: Vec<Value> = [
            r##"{"id":1,"tag":"#document","name":"Form","children":[2]}"##,
            r#"{"id":2,"tag":"input","type":"text","name":"Email","value":"a@b.c"}"#,
        ]
        .iter()
        .map(|text| ax_node(&fact(text)))
        .collect();
        let reply: crate::browser::tools::protocol::GetFullAxTreeReply =
            serde_json::from_value(json!({ "nodes": nodes })).unwrap();
        assert_eq!(reply.nodes.len(), 2);
        assert_eq!(reply.nodes[0].child_ids, vec!["2".to_owned()]);
        assert_eq!(reply.nodes[1].backend_dom_node_id, Some(2));
    }

    #[test]
    fn only_the_colour_scheme_can_be_emulated() {
        let feature = |name: &str, value: &str| MediaFeature {
            name: name.to_owned(),
            value: value.to_owned(),
        };
        assert_eq!(
            media_plan(&[feature("prefers-color-scheme", "dark")]),
            Ok("dark".to_owned())
        );
        assert_eq!(media_plan(&[]), Ok(String::new()));
        assert_eq!(
            media_plan(&[feature("prefers-reduced-motion", "")]),
            Ok(String::new())
        );
        assert_eq!(
            media_plan(&[feature("prefers-reduced-motion", "reduce")]),
            Err("prefers-reduced-motion".to_owned())
        );
    }

    #[test]
    fn child_frames_are_counted_into_the_tree() {
        let facts = FrameFacts {
            url: "https://example.com/".to_owned(),
            origin: "https://example.com".to_owned(),
            frames: 2,
        };
        let tree = frame_tree("frame-3", &facts);
        assert_eq!(tree["frameTree"]["frame"]["id"], "frame-3");
        assert_eq!(tree["frameTree"]["frame"]["url"], "https://example.com/");
        assert_eq!(
            tree["frameTree"]["childFrames"].as_array().unwrap().len(),
            2
        );
        let none = frame_tree("frame-1", &FrameFacts { frames: 0, ..facts });
        assert!(
            none["frameTree"]["childFrames"]
                .as_array()
                .unwrap()
                .is_empty()
        );
    }

    #[test]
    fn upload_types_follow_the_extension() {
        assert_eq!(mime_of("photo.JPG"), "image/jpeg");
        assert_eq!(mime_of("notes.txt"), "text/plain");
        assert_eq!(mime_of("archive"), "");
    }

    /// The network events dom.js posts, exactly as it shapes them, read as the tools read Chrome's.
    #[test]
    fn the_scripts_network_events_parse_as_chromes() {
        use crate::browser::tools::protocol::{RequestWillBeSent, ResponseReceived};
        let sent: RequestWillBeSent = serde_json::from_str(
            r#"{"requestId":"tj-3","type":"Fetch","request":{"url":"http://127.0.0.1/second.html?fetched=1","method":"GET","headers":{"authorization":"Bearer x"}}}"#,
        )
        .unwrap();
        assert_eq!(sent.request_id, "tj-3");
        assert_eq!(sent.kind.as_deref(), Some("Fetch"));
        assert_eq!(sent.request.method, "GET");
        assert_eq!(sent.request.headers.0.len(), 1);
        let answered: ResponseReceived = serde_json::from_str(
            r#"{"requestId":"tj-3","response":{"status":200,"headers":{"content-type":"text/html"}}}"#,
        )
        .unwrap();
        assert_eq!(answered.response.status, Some(200.0));
        assert_eq!(answered.response.headers.0.len(), 1);
    }
}
