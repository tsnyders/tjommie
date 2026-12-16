// The phone's replica: rebuilds the agent's page from recorder events in a sandboxed iframe (no scripts, no forms,
// no popups) and sends taps, typing and scrolling back to the relay. Spike code, not shipped.
(function () {
  "use strict";
  var mode = new URLSearchParams(location.search).get("mode") || "desktop"; // "desktop" (scaled) | "reflow"
  var stage = document.getElementById("stage");
  var T0 = Date.now();
  var replayer = null, mirror = null, doc = null, viewport = { w: 1280, h: 800 };
  var M = window.__m = { mode: mode, taps: [], edits: [], echoes: [], applyMs: [], events: 0, dropped: { scroll: 0, input: 0 }, scrollSent: 0, remoteScrolls: 0, csp: [], scrollLog: [], rebuilt: 0 };
  var ws = new WebSocket("ws://" + location.host + "/ws");
  var queue = [];
  ws.onopen = function () { queue.forEach(function (m) { ws.send(m); }); queue = []; };
  function send(m) { var s = JSON.stringify(m); if (ws.readyState === 1) ws.send(s); else queue.push(s); }

  // --- layout ---------------------------------------------------------------------------------------------------
  function layout() {
    if (!replayer) return;
    var iframe = replayer.iframe, wrapper = replayer.wrapper, W = innerWidth, H = innerHeight;
    if (mode === "reflow") {
      iframe.width = String(W); iframe.height = String(H); wrapper.style.transform = "none";
    } else {
      var s = W / viewport.w;
      iframe.width = String(viewport.w); iframe.height = String(Math.round(H / s)); wrapper.style.transform = "scale(" + s + ")";
    }
    iframe.style.width = iframe.width + "px"; iframe.style.height = iframe.height + "px";
  }
  addEventListener("resize", layout);

  // --- local ownership of scroll and typing ---------------------------------------------------------------------
  var localScrollUntil = 0, typing = {}; // id -> { until, value }
  function now() { return performance.now(); }

  // --- incoming events --------------------------------------------------------------------------------------------
  function create() {
    replayer = new rrweb.Replayer([], { root: stage, liveMode: true, mouseTail: false, showWarning: false, showDebug: false, UNSAFE_replayCanvas: false, triggerFocus: false, useVirtualDom: false }); // live events arrive "in the past" and take the sync path; with the virtual DOM on, that path never reaches the real DOM
    replayer.on("fullsnapshot-rebuilded", function () { M.rebuilt++; attachAll(); layout(); });
    replayer.on("resize", function (d) { viewport = { w: d.width, h: d.height }; layout(); });
    replayer.enableInteract();
    replayer.startLive(T0);
    mirror = replayer.getMirror(); window.__rp = replayer;
  }
  function onEvent(e) {
    M.events++;
    e.timestamp = T0; // apply now: the stream is live, not a recording
    if (!replayer) { if (e.type !== 4 && e.type !== 2) return; create(); }
    if (e.type === 4) viewport = { w: e.data.width, h: e.data.height };
    if (e.type === 5 && e.data && e.data.tag === "anchor") { applyAnchor(e.data.payload); return; }
    if (e.type === 3) {
      var d = e.data;
      if (d.source === 3) { // scroll
        if (now() < localScrollUntil) { M.dropped.scroll++; holdRemote(function () { onEvent(e); }); return; }
        var target = mirror.getNode(d.id);
        if (target && target.nodeType === 9) { // the document: apply ourselves, instantly, in desktop mode only
          if (mode === "desktop") { M.remoteScrolls++; target.defaultView.scrollTo(d.x, d.y); }
          return;
        }
      }
      if (d.source === 5) { // input value from the page
        var t = typing[d.id];
        if (t) {
          var masked = typeof d.text === "string" && /^\*+$/.test(d.text) && d.text.length === t.value.length;
          if (d.text === t.value || masked) { M.echoes.push(now() - t.at); delete typing[d.id]; }
          if (now() < t.until) { M.dropped.input++; return; }
        }
      }
      if (d.source === 9) { drawCanvas(d); return; }
    }
    var t0 = now();
    replayer.addEvent(e);
    M.applyMs.push(now() - t0);
  }
  ws.onmessage = function (m) { var msg = JSON.parse(m.data); if (msg.t === "e") onEvent(msg.e); };

  // Canvas frames (the recorder samples canvases to webp): drawn from here, since the replica runs no scripts.
  function drawCanvas(d) {
    var c = mirror.getNode(d.id);
    if (!c || !c.getContext) return;
    var cmds = d.commands || [d];
    cmds.forEach(function (cmd) {
      if (cmd.property !== "drawImage") return;
      var blob = findBlob(cmd.args && cmd.args[0]);
      if (!blob) return;
      // A document without scripts renders <canvas> as its fallback content (no box), so the frame is shown as the
      // element's background instead, on a box the size the page gave it.
      var url = URL.createObjectURL(blob), old = c.__tjUrl;
      c.__tjUrl = url;
      if (!c.style.display) { c.style.display = "inline-block"; var w = c.ownerDocument.defaultView, cs = w.getComputedStyle(c); if (cs.width === "auto" || parseFloat(cs.width) < 4) { c.style.width = c.width + "px"; c.style.height = c.height + "px"; } }
      c.style.background = "url(" + url + ") center / 100% 100% no-repeat";
      if (old) setTimeout(function () { URL.revokeObjectURL(old); }, 500);
      M.canvasFrames = (M.canvasFrames || 0) + 1;
    });
  }
  function findBlob(a) {
    if (!a || typeof a !== "object") return null;
    if (a.rr_type === "Blob") { var parts = (a.data || []).map(function (p) { return Uint8Array.from(atob(p.base64), function (ch) { return ch.charCodeAt(0); }); }); return new Blob(parts, { type: a.type }); }
    var args = a.args || [];
    for (var i = 0; i < args.length; i++) { var b = findBlob(args[i]); if (b) return b; }
    return null;
  }

  // --- the replica's documents: listen for taps, typing, scrolling --------------------------------------------------
  var attached = new WeakSet();
  function attachAll() {
    doc = replayer.iframe.contentDocument;
    attach(doc);
  }
  setInterval(function () { if (doc) doc.querySelectorAll("iframe").forEach(function (f) { if (f.contentDocument) attach(f.contentDocument); }); }, 300);
  function attach(d) {
    if (!d || attached.has(d)) return;
    attached.add(d);
    var win = d.defaultView;
    d.addEventListener("securitypolicyviolation", function (ev) { M.csp.push(ev.blockedURI.slice(0, 100)); });
    d.addEventListener("click", function (ev) {
      ev.preventDefault(); // the replica never acts on its own: links, labels, checkboxes and submit buttons all go to the page
      var el = ev.target.nodeType === 1 ? ev.target : ev.target.parentElement;
      var tap = { at: now(), shown: null };
      M.taps.push(tap);
      // Latency probe: the first change the page makes in this document after the tap, once painted.
      var mo = new MutationObserver(function () { mo.disconnect(); requestAnimationFrame(function () { tap.shown = now(); }); });
      mo.observe(d, { subtree: true, childList: true, characterData: true, attributes: true });
      setTimeout(function () { mo.disconnect(); }, 5000);
      if (d !== doc) {
        var fe = win.frameElement;
        send({ t: "tap", frame: { id: mirror.getId(fe), x: ev.clientX, y: ev.clientY, w: fe.clientWidth, h: fe.clientHeight } });
      } else {
        var r = el.getBoundingClientRect();
        send({ t: "tap", id: mirror.getId(el), fx: (ev.clientX - r.left) / (r.width || 1), fy: (ev.clientY - r.top) / (r.height || 1) });
      }
    }, true);
    d.addEventListener("keydown", function (ev) {
      if (ev.key === "Enter" && ev.target.tagName !== "TEXTAREA") { ev.preventDefault(); send({ t: "key", key: "Enter" }); }
      if (ev.key === "Tab") { ev.preventDefault(); send({ t: "key", key: "Tab" }); }
    }, true);
    // Typing: the replica's field echoes locally; the change goes to the page as "replace [start,end) with text".
    var before = new WeakMap();
    d.addEventListener("beforeinput", function (ev) { var el = ev.target; if ("value" in el) before.set(el, el.value); }, true);
    d.addEventListener("input", function (ev) {
      var el = ev.target;
      if (!("value" in el)) return;
      var id = mirror.getId(el), old = before.has(el) ? before.get(el) : "", val = el.value;
      if (el.tagName === "SELECT" || el.type === "checkbox" || el.type === "radio") { send({ t: "select", id: id, value: val }); return; }
      var p = 0; while (p < old.length && p < val.length && old[p] === val[p]) p++;
      var s = 0; while (s < old.length - p && s < val.length - p && old[old.length - 1 - s] === val[val.length - 1 - s]) s++;
      typing[id] = { until: now() + 800, value: val, at: now() };
      M.edits.push({ at: now(), id: id });
      send({ t: "edit", id: id, start: p, end: old.length - s, text: val.slice(p, val.length - s) });
    }, true);
    // Scrolling is local; it is sent to the page, and the page's scroll comes back only when the phone is not scrolling.
    ["touchstart", "touchmove", "wheel"].forEach(function (k) { d.addEventListener(k, function () { localScrollUntil = now() + 500; }, { passive: true, capture: true }); });
    var lastSent = 0, trailing = null;
    win.addEventListener("scroll", function () {
      M.scrollLog.push({ at: now(), y: win.scrollY, local: now() < localScrollUntil });
      if (now() >= localScrollUntil) return;
      localScrollUntil = now() + 500;
      var go = function () {
        lastSent = now(); M.scrollSent++;
        if (mode === "reflow") { var a = anchorOf(d); if (a) send({ t: "anchor", id: a.id, frac: a.frac }); }
        else send({ t: "scroll", id: d === doc ? null : mirror.getId(win.frameElement), x: win.scrollX, y: win.scrollY });
      };
      clearTimeout(trailing);
      if (now() - lastSent > 50) go(); else trailing = setTimeout(go, 60);
    }, { passive: true });
  }
  // The page's latest scroll, held while the phone owns scrolling and applied once it lets go, so the two never stay apart.
  var held = null, heldTimer = null;
  function holdRemote(apply) {
    held = apply; clearTimeout(heldTimer);
    (function wait() { heldTimer = setTimeout(function () { if (now() < localScrollUntil) return wait(); var h = held; held = null; if (h) { M.heldApplied = (M.heldApplied || 0) + 1; h(); } }, Math.max(20, localScrollUntil - now() + 5)); })();
  }
  function anchorOf(d) {
    var w = d.defaultView, el = d.elementFromPoint(Math.round(w.innerWidth / 3), 4), guard = 0;
    while (el && guard++ < 20) { var cs = w.getComputedStyle(el); if (cs.position !== "fixed" && cs.position !== "sticky") break; el = el.parentElement; }
    if (!el) return null;
    var r = el.getBoundingClientRect();
    return { id: mirror.getId(el), frac: r.height > 0 ? -r.top / r.height : 0 };
  }
  function applyAnchor(a) {
    if (!doc) return;
    if (now() < localScrollUntil) { M.dropped.scroll++; holdRemote(function () { applyAnchor(a); }); return; }
    if (mode === "desktop") { if (doc.defaultView.scrollY !== a.y || doc.defaultView.scrollX !== a.x) { M.remoteScrolls++; doc.defaultView.scrollTo(a.x, a.y); } return; }
    var el = mirror.getNode(a.id);
    if (!el || el.nodeType !== 1) return;
    var w = doc.defaultView, r = el.getBoundingClientRect();
    M.remoteScrolls++;
    w.scrollTo(0, w.scrollY + r.top + a.frac * r.height);
  }
  // Harness helpers.
  window.__phone = {
    setMode: function (m) { mode = m; M.mode = m; layout(); },
    rect: function (sel) { if (!doc) return null; var el = doc.querySelector(sel); if (!el) return null; var r = el.getBoundingClientRect(), f = replayer.iframe.getBoundingClientRect(), s = mode === "reflow" ? 1 : innerWidth / viewport.w; return { x: f.left + (r.left + r.width / 2) * s, y: f.top + (r.top + r.height / 2) * s }; },
    text: function (sel) { var el = doc && doc.querySelector(sel); return el ? el.textContent : null; },
    value: function (sel) { var el = doc && doc.querySelector(sel); return el ? el.value : null; },
    scrollY: function () { return doc ? doc.defaultView.scrollY : null; },
    doc: function () { return doc; },
    ready: function () { return !!doc && !!doc.body; },
  };
})();
