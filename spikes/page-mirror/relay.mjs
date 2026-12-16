// Stand-in for the daemon hub: injects the recorder into the agent's page over CDP, forwards recorder events to the
// phone over a WebSocket, carries the phone's taps, typing and scrolling back to the page as trusted CDP input, and
// serves the page's images and fonts to the phone through the agent's browser (its cookies). Spike code, not shipped.
import { createServer } from "node:http";
import { readFileSync } from "node:fs";
import { randomBytes } from "node:crypto";
import { gzipSync } from "node:zlib";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";
import { WebSocketServer } from "ws";

const here = dirname(fileURLToPath(import.meta.url));
const UMD = readFileSync(join(here, "node_modules/rrweb/dist/rrweb.umd.min.cjs"), "utf8").replace(/\n\/\/# sourceMappingURL=[^\n]*\s*$/, "\n");
const STYLE = readFileSync(join(here, "node_modules/rrweb/dist/style.min.css"), "utf8");

const URL_ATTRS = new Set(["src", "srcset", "poster", "href", "xlink:href", "data"]);
const CSS_URL = /url\(\s*(['"]?)([^'")]+)\1\s*\)/g;

export async function startRelay({ cdp, page, port = 47320, log = () => {} }) {
  const binding = "__tj_" + randomBytes(6).toString("hex");
  const hook = "__tjh_" + randomBytes(6).toString("hex");
  const recorder = readFileSync(join(here, "lib/recorder.js"), "utf8")
    .replace("__RRWEB_UMD__", () => UMD).replaceAll("__BINDING__", binding).replaceAll("__HOOK__", hook);
  const state = { rtt: 0, mode: "desktop" };
  const allowed = new Set(); // URLs the phone may fetch: only those the recorded page itself referenced
  const responses = new Map(); // url -> { requestId, sessionId }
  const stats = { keep: false, payloads: [], inBytes: 0, outBytes: 0, events: 0, fullSnapshots: [], timeline: [], res: { ok: 0, fail: 0, denied: 0, bytes: 0, fromCache: 0, fromLoad: 0, failures: [] }, input: [] };
  const sockets = new Set();
  let mainFrameId = null;
  let lastHref = null;

  // --- the agent's page: inject into every frame, including out-of-process iframes ----------------------------------
  const prepare = async (send, isTop) => {
    await send("Page.enable");
    await send("Runtime.enable");
    await send("Network.enable", { maxTotalBufferSize: 64 * 1024 * 1024, maxResourceBufferSize: 16 * 1024 * 1024 });
    if (isTop) await send("Runtime.addBinding", { name: binding });
    await send("Page.addScriptToEvaluateOnNewDocument", { source: recorder, runImmediately: true });
    await send("Target.setAutoAttach", { autoAttach: true, waitForDebuggerOnStart: true, flatten: true });
  };
  const children = new Set(); // cross-origin frame sessions: rrweb's top-frame snapshot does not reach into them
  cdp.on("Target.attachedToTarget", async (p, parent) => {
    if (p.targetInfo.type !== "iframe") { cdp.send("Runtime.runIfWaitingForDebugger", {}, p.sessionId).catch(() => {}); return; }
    const send = (m, x) => cdp.send(m, x, p.sessionId);
    try { await prepare(send, false); } catch (e) { log("oopif prepare", e.message); }
    send("Runtime.runIfWaitingForDebugger").catch(() => {});
    children.add(p.sessionId);
    log("oopif attached", p.targetInfo.url, "parent", parent === page.sessionId ? "top" : parent);
  });
  cdp.on("Target.detachedFromTarget", (p) => children.delete(p.sessionId));
  cdp.on("Network.responseReceived", (p, sessionId) => { responses.set(p.response.url, { requestId: p.requestId, sessionId, type: p.response.mimeType || null }); });
  cdp.on("Runtime.bindingCalled", (p, sessionId) => {
    if (sessionId !== page.sessionId || p.name !== binding) return;
    onRecorderEvent(p.payload);
  });

  const evaluate = async (expr) => {
    const r = await page.send("Runtime.evaluate", { expression: `window[${JSON.stringify(hook)}] && ${expr}`, returnByValue: true });
    return r.result.value;
  };
  const callHook = (fn, ...args) => evaluate(`window[${JSON.stringify(hook)}].${fn}(${args.map((a) => JSON.stringify(a)).join(",")})`);
  // A full snapshot of the top frame, then of each cross-origin frame (they post theirs to the parent's recorder).
  const snapAll = async () => {
    await callHook("snap");
    for (const s of children) await cdp.send("Runtime.evaluate", { expression: `window[${JSON.stringify(hook)}] && window[${JSON.stringify(hook)}].snap()` }, s).catch(() => {});
  };

  // --- URL rewriting: the phone fetches every subresource through /res -----------------------------------------------
  const origin = `http://127.0.0.1:${port}`;
  const proxied = (u) => {
    if (u.startsWith("//")) u = "https:" + u; // protocol-relative (Wikipedia images)
    if (!/^https?:\/\//i.test(u)) return u;
    allowed.add(u);
    return `${origin}/res?u=${encodeURIComponent(u)}`;
  };
  const css = (text) => text.replace(CSS_URL, (m, q, u) => (/^(https?:)?\/\//i.test(u) ? `url(${q}${proxied(u)}${q})` : m));
  const srcset = (v) => v.split(",").map((part) => { const [u, ...rest] = part.trim().split(/\s+/); return [proxied(u), ...rest].join(" "); }).join(", ");
  const rewriteAttrs = (tag, attrs) => {
    for (const [k, v] of Object.entries(attrs)) {
      if (typeof v !== "string") continue;
      if (k === "_cssText" || k === "style") attrs[k] = css(v);
      else if (k === "srcset") attrs[k] = srcset(v);
      else if (URL_ATTRS.has(k) && !(k === "href" && tag === "a")) attrs[k] = proxied(v);
    }
  };
  const rewriteNode = (n) => {
    if (!n) return;
    if (n.type === 2) rewriteAttrs(n.tagName, n.attributes ?? {});
    if (n.type === 3 && n.isStyle && typeof n.textContent === "string") n.textContent = css(n.textContent);
    for (const c of n.childNodes ?? []) rewriteNode(c);
  };
  const rewrite = (e) => {
    if (e.type === 2) rewriteNode(e.data.node);
    if (e.type === 3) {
      const d = e.data;
      if (d.source === 0) {
        for (const a of d.adds ?? []) rewriteNode(a.node);
        for (const a of d.attributes ?? []) rewriteAttrs(a.tagName ?? "", a.attributes ?? {});
        for (const t of d.texts ?? []) if (typeof t.value === "string" && t.value.includes("url(")) t.value = css(t.value);
      }
      if (d.source === 8) for (const a of d.adds ?? []) if (a.rule) a.rule = css(a.rule);
    }
    return e;
  };

  // --- recorder -> phone -----------------------------------------------------------------------------------------------
  function onRecorderEvent(payload) {
    const raw = Buffer.byteLength(payload);
    stats.inBytes += raw;
    stats.events++;
    let e;
    try { e = JSON.parse(payload); } catch { return; }
    if (typeof e !== "object" || e === null || typeof e.type !== "number") return; // the page can call the binding too
    if (e.type === 2) stats.fullSnapshots.push({ t: Date.now(), raw, gzip: gzipSync(payload).length, href: lastHref });
    if (e.type === 4) lastHref = e.data?.href;
    const out = JSON.stringify({ t: "e", e: rewrite(e) });
    stats.outBytes += Buffer.byteLength(out);
    stats.timeline.push({ t: Date.now(), type: e.type, source: e.data?.source, raw });
    if (stats.keep) stats.payloads.push(out);
    later(state.rtt / 2, () => { for (const ws of sockets) ws.send(out); });
  }
  const later = (ms, fn) => (ms > 0 ? setTimeout(fn, ms) : fn());

  // --- phone -> page ---------------------------------------------------------------------------------------------------
  const mouse = async (x, y) => {
    await page.send("Input.dispatchMouseEvent", { type: "mouseMoved", x, y });
    await page.send("Input.dispatchMouseEvent", { type: "mousePressed", x, y, button: "left", clickCount: 1 });
    await page.send("Input.dispatchMouseEvent", { type: "mouseReleased", x, y, button: "left", clickCount: 1 });
  };
  const KEYS = { Enter: { code: "Enter", vk: 13, text: "\r" }, Backspace: { code: "Backspace", vk: 8 }, Tab: { code: "Tab", vk: 9 } };
  const key = async (name) => {
    const k = KEYS[name];
    if (!k) return;
    await page.send("Input.dispatchKeyEvent", { type: k.text ? "keyDown" : "rawKeyDown", key: name, code: k.code, windowsVirtualKeyCode: k.vk, text: k.text });
    await page.send("Input.dispatchKeyEvent", { type: "keyUp", key: name, code: k.code, windowsVirtualKeyCode: k.vk });
  };
  async function onPhoneMessage(m) {
    const t = Date.now();
    switch (m.t) {
      case "tap": {
        let pt = null;
        if (m.frame) {
          const r = await callHook("rect", m.frame.id);
          if (r) pt = { x: r.x + m.frame.x * (r.w / m.frame.w), y: r.y + m.frame.y * (r.h / m.frame.h), tag: "in-iframe" };
        } else pt = await callHook("point", m.id, m.fx, m.fy);
        if (pt) await mouse(pt.x, pt.y);
        stats.input.push({ t, kind: "tap", ok: !!pt, tag: pt?.tag });
        break;
      }
      case "edit": {
        // Select what the phone replaced, then type over it with a trusted insert (or Backspace for a pure delete).
        await page.send("Runtime.evaluate", { expression: `(function(){var a=document.activeElement;while(a&&a.shadowRoot&&a.shadowRoot.activeElement)a=a.shadowRoot.activeElement;if(a&&a.setSelectionRange){try{a.setSelectionRange(${m.start|0},${m.end|0})}catch(e){}}})()` });
        if (m.text) await page.send("Input.insertText", { text: m.text });
        else if (m.end > m.start) await key("Backspace");
        stats.input.push({ t, kind: "edit", len: m.text.length });
        break;
      }
      case "key": await key(m.key); stats.input.push({ t, kind: "key", key: m.key }); break;
      case "scroll": await callHook("scrollTo", m.id ?? null, m.x, m.y); stats.input.push({ t, kind: "scroll" }); break;
      case "anchor": await callHook("scrollAnchor", m.id, m.frac); stats.input.push({ t, kind: "anchor" }); break;
      case "select": await callHook("setValue", m.id, m.value); stats.input.push({ t, kind: "select" }); break;
      case "snap": await snapAll(); break;
    }
  }

  // --- resources through the agent's browser ---------------------------------------------------------------------------
  async function fetchThroughBrowser(u) {
    const hit = responses.get(u);
    if (hit) {
      try {
        const b = await cdp.send("Network.getResponseBody", { requestId: hit.requestId }, hit.sessionId);
        stats.res.fromCache++;
        return { body: Buffer.from(b.body, b.base64Encoded ? "base64" : "utf8"), type: hit.type };
      } catch {}
    }
    const r = await page.send("Network.loadNetworkResource", { frameId: mainFrameId, url: u, options: { disableCache: false, includeCredentials: true } });
    if (!r.resource.success) throw new Error(`load failed ${r.resource.httpStatusCode ?? r.resource.netErrorName}`);
    const chunks = [];
    for (;;) {
      const c = await page.send("IO.read", { handle: r.resource.stream, size: 1 << 20 });
      chunks.push(Buffer.from(c.data, c.base64Encoded ? "base64" : "utf8"));
      if (c.eof) break;
    }
    await page.send("IO.close", { handle: r.resource.stream });
    stats.res.fromLoad++;
    const headers = r.resource.headers ?? {};
    const type = Object.entries(headers).find(([k]) => k.toLowerCase() === "content-type")?.[1] ?? null;
    return { body: Buffer.concat(chunks), type };
  }
  const guessType = (u) => (/\.png/i.test(u) ? "image/png" : /\.jpe?g/i.test(u) ? "image/jpeg" : /\.svg/i.test(u) ? "image/svg+xml" : /\.webp/i.test(u) ? "image/webp" : /\.woff2/i.test(u) ? "font/woff2" : /\.woff/i.test(u) ? "font/woff" : /\.ttf/i.test(u) ? "font/ttf" : /\.webm/i.test(u) ? "video/webm" : /\.css/i.test(u) ? "text/css" : /\.gif/i.test(u) ? "image/gif" : "application/octet-stream");

  // Inject only now: recorder events can arrive as soon as this runs.
  await prepare(page.send, true);
  const tree = await page.send("Page.getFrameTree");
  mainFrameId = tree.frameTree.frame.id;
  cdp.on("Page.frameNavigated", (p, s) => { if (s === page.sessionId && !p.frame.parentId) mainFrameId = p.frame.id; });

  // --- the phone's HTTP and WebSocket endpoints ------------------------------------------------------------------------
  const CSP = `default-src 'none'; script-src 'self'; style-src 'self' 'unsafe-inline'; img-src 'self' data: blob:; font-src 'self' data:; media-src 'self' blob:; connect-src 'self' ws://127.0.0.1:${port}; frame-src 'self'; base-uri 'none'; form-action 'none'`;
  const server = createServer(async (req, res) => {
    const url = new URL(req.url, origin);
    const file = { "/phone.html": ["phone/phone.html", "text/html"], "/phone.js": ["phone/phone.js", "text/javascript"] }[url.pathname];
    if (file) { res.setHeader("content-type", file[1]); res.setHeader("content-security-policy", CSP); res.end(readFileSync(join(here, file[0]))); return; }
    if (url.pathname === "/rrweb.js") { res.setHeader("content-type", "text/javascript"); res.end(UMD); return; }
    if (url.pathname === "/rrweb.css") { res.setHeader("content-type", "text/css"); res.end(STYLE); return; }
    if (url.pathname === "/res") {
      const u = url.searchParams.get("u") ?? "";
      await new Promise((r) => later(state.rtt, r));
      if (!allowed.has(u)) { stats.res.denied++; res.statusCode = 403; res.end(); return; }
      try {
        const { body, type } = await fetchThroughBrowser(u);
        stats.res.ok++; stats.res.bytes += body.length;
        res.setHeader("content-type", type ?? guessType(u));
        res.setHeader("cache-control", "private, max-age=300");
        res.end(body);
      } catch (e) { stats.res.fail++; stats.res.failures.push({ u: u.slice(0, 120), err: e.message }); res.statusCode = 502; res.end(); }
      return;
    }
    res.statusCode = 404; res.end();
  });
  const wss = new WebSocketServer({ server, path: "/ws" });
  wss.on("connection", (ws) => {
    sockets.add(ws);
    ws.on("close", () => sockets.delete(ws));
    ws.on("message", (data) => {
      let m; try { m = JSON.parse(String(data)); } catch { return; }
      later(state.rtt / 2, () => onPhoneMessage(m).catch((e) => log("input error", e.message)));
    });
    snapAll().catch(() => {});
  });
  await new Promise((r) => server.listen(port, "127.0.0.1", r));
  return {
    stats, state, origin, binding, hook,
    phoneUrl: (mode = "desktop") => `${origin}/phone.html?mode=${mode}`,
    snap: snapAll,
    callHook,
    resetStats: () => { stats.inBytes = 0; stats.outBytes = 0; stats.events = 0; stats.timeline = []; stats.payloads = []; stats.input = []; stats.fullSnapshots = []; stats.res = { ok: 0, fail: 0, denied: 0, bytes: 0, fromCache: 0, fromLoad: 0, failures: [] }; },
    close: () => { wss.close(); server.close(); },
  };
}
