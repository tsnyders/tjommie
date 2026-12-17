//! The DevTools methods B1 answers on WebKit (plan §2 table, B1 list). Each is a [`ShimMethod`]; the desktop sends
//! the same method names and JSON as to WebView2 and gets the same shapes back. Anything else answers
//! "not supported on this Mac yet".
//!
//! Scripts run through `callAsyncJavaScript` in the page world. A small runtime (`globalThis[Symbol.for('tjommie')]`)
//! keeps the page objects handed out as `objectId`s and builds `RemoteObject`s and `exceptionDetails` as Chrome does.
//! Its names start with `__tj`, so an expression that uses a page global of another name sees the page's own.

use std::time::Duration;

use base64::Engine as _;
use futures::future::{Either, LocalBoxFuture, select};
use serde::Deserialize;

use super::page::{JsError, Page};
use super::{input, rt};

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum ShimError {
    Unsupported(String),
    Failed(String),
}

impl std::fmt::Display for ShimError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Unsupported(method) => write!(f, "{method} is not supported on this Mac yet"),
            Self::Failed(message) => f.write_str(message),
        }
    }
}

impl From<String> for ShimError {
    fn from(message: String) -> Self {
        Self::Failed(message)
    }
}

impl From<JsError> for ShimError {
    fn from(error: JsError) -> Self {
        Self::Failed(error.message)
    }
}

/// One DevTools method on WebKit (the plan's interface; the lifetimes are spelled out).
pub(super) trait ShimMethod {
    const NAME: &'static str;
    fn run<'a>(page: &'a Page, params: &'a str) -> LocalBoxFuture<'a, Result<String, ShimError>>;
}

macro_rules! shim {
    ($(#[$doc:meta])* $name:ident, $wire:literal, |$page:pat_param, $params:pat_param| $body:block) => {
        $(#[$doc])*
        struct $name;
        impl ShimMethod for $name {
            const NAME: &'static str = $wire;
            fn run<'a>(
                $page: &'a Page,
                $params: &'a str,
            ) -> LocalBoxFuture<'a, Result<String, ShimError>> {
                Box::pin(async move $body)
            }
        }
    };
}

macro_rules! route {
    ($method:expr, $page:expr, $params:expr, [$($shim:ty),* $(,)?]) => {{
        $(
            if $method == <$shim>::NAME {
                return <$shim>::run($page, $params).await.map_err(|error| error.to_string());
            }
        )*
        Err(ShimError::Unsupported($method.to_owned()).to_string())
    }};
}

/// Runs one DevTools method on a page.
pub(super) async fn dispatch(page: &Page, method: &str, params: &str) -> Result<String, String> {
    route!(
        method,
        page,
        params,
        [
            RuntimeEnable,
            RuntimeDisable,
            PageEnable,
            RuntimeEvaluate,
            RuntimeCallFunctionOn,
            RuntimeReleaseObjectGroup,
            RuntimeReleaseObject,
            RuntimeAddBinding,
            PageAddScript,
            PageRemoveScript,
            PageCaptureScreenshot,
            PageGetLayoutMetrics,
            InputDispatchMouseEvent,
            InputDispatchKeyEvent,
            InputInsertText,
            InputImeSetComposition,
        ]
    )
}

fn parse<T: for<'de> Deserialize<'de>>(params: &str) -> Result<T, ShimError> {
    let params = if params.trim().is_empty() {
        "{}"
    } else {
        params
    };
    serde_json::from_str(params)
        .map_err(|error| ShimError::Failed(format!("bad parameters: {error}")))
}

const EMPTY: &str = "{}";

shim!(RuntimeEnable, "Runtime.enable", |_page, _params| {
    Ok(EMPTY.to_owned())
});
shim!(RuntimeDisable, "Runtime.disable", |_page, _params| {
    Ok(EMPTY.to_owned())
});
shim!(PageEnable, "Page.enable", |_page, _params| {
    Ok(EMPTY.to_owned())
});

/// The page-side runtime; every body below starts with it.
const PRELUDE: &str = r#"
const __tj = globalThis[Symbol.for('tjommie')] ??= (() => {
  const handles = new Map();
  const groups = new Map();
  let next = 1;
  const keep = (value, group) => {
    const id = 'tj.' + next++;
    handles.set(id, value);
    if (group) {
      if (!groups.has(group)) groups.set(group, []);
      groups.get(group).push(id);
    }
    return id;
  };
  const name = (value) => {
    try {
      if (value instanceof Error) return value.name + ': ' + value.message + (value.stack ? '\n' + value.stack : '');
      if (typeof Element !== 'undefined' && value instanceof Element) return value.localName + (value.id ? '#' + value.id : '');
      if (Array.isArray(value)) return 'Array(' + value.length + ')';
      if (typeof value === 'function') return String(value);
      return Object.prototype.toString.call(value).slice(8, -1);
    } catch (_) {
      return 'Object';
    }
  };
  const remote = (value, byValue, group) => {
    const type = typeof value;
    if (value === undefined) return {type: 'undefined'};
    if (value === null) return {type: 'object', subtype: 'null', value: null};
    if (type === 'number') {
      if (Object.is(value, -0)) return {type, unserializableValue: '-0', description: '-0'};
      if (!Number.isFinite(value)) return {type, unserializableValue: String(value), description: String(value)};
      return {type, value, description: String(value)};
    }
    if (type === 'bigint') return {type, unserializableValue: value + 'n', description: value + 'n'};
    if (type === 'string' || type === 'boolean') return {type, value, description: String(value)};
    if (byValue && type !== 'symbol') {
      let json;
      try { json = JSON.stringify(value); } catch (_) {}
      return json === undefined ? {type} : {type, value: JSON.parse(json)};
    }
    const out = {type, className: name(value), description: name(value), objectId: keep(value, group)};
    if (type === 'object') {
      if (typeof Node !== 'undefined' && value instanceof Node) out.subtype = 'node';
      else if (Array.isArray(value)) out.subtype = 'array';
      else if (value instanceof Error) out.subtype = 'error';
      else if (value instanceof Promise) out.subtype = 'promise';
    }
    return out;
  };
  const thrown = (error, group) => ({
    result: remote(error, false, group),
    exceptionDetails: {
      exceptionId: 1, text: 'Uncaught', lineNumber: 0, columnNumber: 0,
      exception: {type: typeof error, className: name(error), description: error instanceof Error ? name(error) : String(error)},
    },
  });
  const get = (id) => {
    if (!handles.has(id)) throw new Error('Could not find object with given id');
    return handles.get(id);
  };
  const unserializable = (text) => text === '-0' ? -0 : text === 'NaN' ? NaN : text === 'Infinity' ? Infinity
    : text === '-Infinity' ? -Infinity : BigInt(text.slice(0, -1));
  const arg = (a) => 'objectId' in a ? get(a.objectId) : 'unserializableValue' in a ? unserializable(a.unserializableValue) : a.value;
  const release = (group) => {
    for (const id of groups.get(group) || []) handles.delete(id);
    groups.delete(group);
  };
  const drop = (id) => { handles.delete(id); };
  return {remote, thrown, get, arg, release, drop};
})();
const __tjA = JSON.parse(__tjArgs);
"#;

const ARGS: &str = "__tjArgs";

/// The end of an evaluation: wait for a promise if asked, and answer the result or what was thrown.
const FINISH: &str = r#"
  if (__tjA.awaitPromise) __tjV = await __tjV;
} catch (error) {
  return JSON.stringify(__tj.thrown(error, __tjA.objectGroup));
}
return JSON.stringify({result: __tj.remote(__tjV, __tjA.returnByValue, __tjA.objectGroup)});
"#;

/// Runs a body; a body WebKit cannot parse is tried again as `fallback` (which reads the source through `eval`).
async fn run_body(
    page: &Page,
    body: String,
    fallback: String,
    args: &str,
    timeout: Option<f64>,
) -> Result<String, ShimError> {
    let run = async {
        match page.call_js(&body, &[(ARGS, args)]).await {
            Err(error) if error.syntax => page.call_js(&fallback, &[(ARGS, args)]).await,
            other => other,
        }
    };
    let result = match timeout {
        Some(ms) if ms > 0.0 => {
            match select(
                Box::pin(run),
                rt::sleep(Duration::from_secs_f64(ms / 1000.0)),
            )
            .await
            {
                Either::Left((result, _)) => result,
                Either::Right(_) => {
                    return Err(ShimError::Failed("Execution was terminated".to_owned()));
                }
            }
        }
        _ => run.await,
    };
    Ok(result?.unwrap_or_else(|| EMPTY.to_owned()))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct EvaluateParams {
    expression: String,
    #[serde(default)]
    timeout: Option<f64>,
}

shim!(
    /// `Runtime.evaluate`: the expression runs at global scope, as in Chrome's console.
    RuntimeEvaluate,
    "Runtime.evaluate",
    |page, params| {
        let parsed: EvaluateParams = parse(params)?;
        let body = format!(
            "{PRELUDE}let __tjV;\ntry {{\n  __tjV = (\n{}\n);\n{FINISH}",
            parsed.expression
        );
        let fallback = format!("{PRELUDE}let __tjV;\ntry {{\n  __tjV = (0, eval)(__tjA.expression);\n{FINISH}");
        run_body(page, body, fallback, params, parsed.timeout).await
    }
);

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct CallFunctionParams {
    function_declaration: String,
}

shim!(
    /// `Runtime.callFunctionOn`: `this` is the object `objectId` names; arguments are values, objects or
    /// unserializable numbers.
    RuntimeCallFunctionOn,
    "Runtime.callFunctionOn",
    |page, params| {
        let parsed: CallFunctionParams = parse(params)?;
        let call = "  const __tjThis = __tjA.objectId ? __tj.get(__tjA.objectId) : undefined;\n  __tjV = __tjF.apply(__tjThis, (__tjA.arguments || []).map(__tj.arg));\n";
        let body = format!(
            "{PRELUDE}let __tjV;\ntry {{\n  const __tjF = (\n{}\n);\n{call}{FINISH}",
            parsed.function_declaration
        );
        let fallback = format!(
            "{PRELUDE}let __tjV;\ntry {{\n  const __tjF = (0, eval)('(' + __tjA.functionDeclaration + '\\n)');\n{call}{FINISH}"
        );
        run_body(page, body, fallback, params, None).await
    }
);

shim!(
    RuntimeReleaseObjectGroup,
    "Runtime.releaseObjectGroup",
    |page, params| {
        let body = format!("{PRELUDE}__tj.release(__tjA.objectGroup);\nreturn '{{}}';");
        page.call_js(&body, &[(ARGS, params)]).await?;
        Ok(EMPTY.to_owned())
    }
);

shim!(
    RuntimeReleaseObject,
    "Runtime.releaseObject",
    |page, params| {
        let body = format!("{PRELUDE}__tj.drop(__tjA.objectId);\nreturn '{{}}';");
        page.call_js(&body, &[(ARGS, params)]).await?;
        Ok(EMPTY.to_owned())
    }
);

#[derive(Deserialize)]
struct BindingParams {
    name: String,
}

/// A global function that posts its argument to the helper, which raises `Runtime.bindingCalled`.
fn binding_script(name: &str) -> Result<String, ShimError> {
    let name = serde_json::to_string(name).map_err(|error| ShimError::Failed(error.to_string()))?;
    Ok(format!(
        r#"(() => {{
  const name = {name};
  const handler = globalThis.webkit && webkit.messageHandlers && webkit.messageHandlers.tjBinding;
  if (!handler || typeof globalThis[name] === 'function') return;
  Object.defineProperty(globalThis, name, {{
    value: (payload) => handler.postMessage(JSON.stringify({{name, payload: String(payload)}})),
    configurable: true, writable: true,
  }});
}})();"#
    ))
}

shim!(RuntimeAddBinding, "Runtime.addBinding", |page, params| {
    let parsed: BindingParams = parse(params)?;
    let script = binding_script(&parsed.name)?;
    page.add_script(&script);
    page.call_js(&script, &[]).await?;
    Ok(EMPTY.to_owned())
});

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct AddScriptParams {
    source: String,
    #[serde(default)]
    run_immediately: bool,
}

shim!(
    PageAddScript,
    "Page.addScriptToEvaluateOnNewDocument",
    |page, params| {
        let parsed: AddScriptParams = parse(params)?;
        let identifier = page.add_script(&parsed.source);
        if parsed.run_immediately {
            page.call_js(&parsed.source, &[]).await?;
        }
        Ok(serde_json::json!({ "identifier": identifier }).to_string())
    }
);

#[derive(Deserialize)]
struct RemoveScriptParams {
    identifier: String,
}

shim!(
    PageRemoveScript,
    "Page.removeScriptToEvaluateOnNewDocument",
    |page, params| {
        let parsed: RemoveScriptParams = parse(params)?;
        page.remove_script(&parsed.identifier);
        Ok(EMPTY.to_owned())
    }
);

#[derive(Deserialize)]
struct ScreenshotParams {
    #[serde(default)]
    format: Option<String>,
}

shim!(
    /// `Page.captureScreenshot` of the viewport (B1 has no `clip`).
    PageCaptureScreenshot,
    "Page.captureScreenshot",
    |page, params| {
        let parsed: ScreenshotParams = parse(params)?;
        let jpeg = parsed.format.as_deref() == Some("jpeg");
        let bytes = page.picture(0, jpeg).await?;
        let data = base64::engine::general_purpose::STANDARD.encode(bytes);
        Ok(serde_json::json!({ "data": data }).to_string())
    }
);

const LAYOUT: &str = r#"
const v = window.visualViewport;
const d = document.documentElement;
const b = document.body;
const visual = {
  offsetX: v ? v.offsetLeft : 0, offsetY: v ? v.offsetTop : 0,
  pageX: v ? v.pageLeft : scrollX, pageY: v ? v.pageTop : scrollY,
  clientWidth: v ? v.width : innerWidth, clientHeight: v ? v.height : innerHeight,
  scale: v ? v.scale : 1, zoom: 1,
};
const layout = {pageX: Math.round(scrollX), pageY: Math.round(scrollY), clientWidth: d.clientWidth, clientHeight: d.clientHeight};
const content = {x: 0, y: 0, width: Math.max(d.scrollWidth, b ? b.scrollWidth : 0), height: Math.max(d.scrollHeight, b ? b.scrollHeight : 0)};
return JSON.stringify({
  layoutViewport: layout, visualViewport: visual, contentSize: content,
  cssLayoutViewport: layout, cssVisualViewport: visual, cssContentSize: content,
});
"#;

shim!(
    PageGetLayoutMetrics,
    "Page.getLayoutMetrics",
    |page, _params| {
        Ok(page
            .call_js(LAYOUT, &[])
            .await?
            .unwrap_or_else(|| EMPTY.to_owned()))
    }
);

shim!(
    InputDispatchMouseEvent,
    "Input.dispatchMouseEvent",
    |page, params| { Ok(input::mouse(page, params).await?) }
);

shim!(
    InputDispatchKeyEvent,
    "Input.dispatchKeyEvent",
    |page, params| { Ok(input::key(page, params)?) }
);

shim!(InputInsertText, "Input.insertText", |page, params| {
    Ok(input::insert_text(page, params)?)
});

shim!(
    InputImeSetComposition,
    "Input.imeSetComposition",
    |page, params| { Ok(input::set_composition(page, params)?) }
);

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unsupported_methods_say_so_plainly() {
        assert_eq!(
            ShimError::Unsupported("Network.enable".into()).to_string(),
            "Network.enable is not supported on this Mac yet"
        );
    }

    #[test]
    fn a_binding_name_is_quoted_into_its_script() {
        let script = binding_script("tj\"x").unwrap();
        assert!(script.contains(r#"const name = "tj\"x";"#));
    }
}
