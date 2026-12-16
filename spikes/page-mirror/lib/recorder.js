// Injected into every frame of the agent's page with Page.addScriptToEvaluateOnNewDocument.
// The relay fills in the rrweb bundle, the binding name and the hook name (placeholders below). Spike code, not shipped.
(function () {
  "use strict";
  if (window["__HOOK__"]) return;
  var top = window === window.top;
  var binding = window["__BINDING__"];
  var crossChild = false;
  if (!top) { try { void window.parent.document; } catch (e) { crossChild = true; } }
  // Same-origin child frames are recorded by the top frame's recorder; only cross-origin children run their own.
  try { delete window["__BINDING__"]; } catch (e) {}
  if (!top && !crossChild) return;
  var holder = {};
  (function () { var exports, module, define; __RRWEB_UMD__ }).call(holder);
  var rrweb = holder.rrweb;
  var send = top ? binding : null;
  var stop = null;
  var lastAnchor = 0;
  function anchor() {
    // The element at the top of the viewport, and how far through it the viewport top is: lets a replica laid out at
    // another width scroll to the same content.
    var x = Math.round(window.innerWidth / 3), el = document.elementFromPoint(x, 4), guard = 0;
    while (el && guard++ < 20) {
      var cs = getComputedStyle(el);
      if (cs.position !== "fixed" && cs.position !== "sticky") break;
      el = el.parentElement;
    }
    if (!el) return null;
    var r = el.getBoundingClientRect();
    return { id: rrweb.record.mirror.getId(el), frac: r.height > 0 ? -r.top / r.height : 0, x: window.scrollX, y: window.scrollY };
  }
  var startError = null;
  function start() {
    // Trusted Types pages (YouTube) refuse rrweb's canvas worker URL; record again without canvas.
    try { record(true); } catch (e) { startError = String(e && e.message || e).slice(0, 300); try { record(false); } catch (e2) { startError += " | " + e2; } }
  }
  function record(canvas) {
    stop = rrweb.record({
      emit: function (e) { if (send) send(JSON.stringify(e)); },
      recordCrossOriginIframes: true,
      recordAfter: "DOMContentLoaded",
      // Every text-like field goes through maskInputFn, which hides passwords, card numbers and one-time codes.
      maskInputOptions: { password: true, text: true, email: true, tel: true, number: true, search: true, url: true, textarea: true },
      maskInputFn: function (text, el) {
        var ac = (el && el.getAttribute && el.getAttribute("autocomplete") || "").toLowerCase();
        if (el && (el.type === "password" || /cc-|one-time-code|current-password|new-password/.test(ac) || el.hasAttribute("data-tj-mask"))) return "*".repeat(text.length);
        return text;
      },
      maskTextSelector: "[data-tj-mask]",
      recordCanvas: canvas,
      sampling: { canvas: 2, scroll: 50, mousemove: false, mouseInteraction: false, media: 400 },
      dataURLOptions: { type: "image/webp", quality: 0.5 },
      slimDOMOptions: { script: true, comment: true, headFavicon: true, headWhitespace: true, headMetaSocial: true, headMetaRobots: true, headMetaHttpEquiv: true, headMetaAuthorship: true, headMetaVerification: true },
    });
  }
  if (top) {
    var trailing = null;
    var emitAnchor = function () { lastAnchor = Date.now(); var a = anchor(); if (a) rrweb.record.addCustomEvent("anchor", a); };
    window.addEventListener("scroll", function (e) {
      if (e.target !== document) return; // the page's own scroll only
      clearTimeout(trailing);
      trailing = setTimeout(emitAnchor, 80); // always send where the scroll came to rest
      if (Date.now() - lastAnchor >= 60) emitAnchor();
    }, { passive: true, capture: true });
  }
  // The relay's handle: hidden behind a random name, not enumerable.
  Object.defineProperty(window, "__HOOK__", { value: {
    snap: function () { rrweb.record.takeFullSnapshot(true); },
    error: function () { return startError; },
    // Where to tap for replica node `id`: a point at fractions fx, fy of its box, in the top frame's viewport.
    point: function (id, fx, fy) {
      var n = rrweb.record.mirror.getNode(id);
      if (!n) return null;
      var el = n.nodeType === 1 ? n : n.parentElement;
      if (!el) return null;
      var r = el.getBoundingClientRect();
      var vw = el.ownerDocument.defaultView;
      if (r.bottom < 0 || r.top > vw.innerHeight || r.right < 0 || r.left > vw.innerWidth) {
        el.scrollIntoView({ block: "center", inline: "nearest" });
        r = el.getBoundingClientRect();
      }
      var x = r.left + Math.min(Math.max(fx, 0.05), 0.95) * r.width, y = r.top + Math.min(Math.max(fy, 0.05), 0.95) * r.height;
      var w = vw;
      while (w !== window && w.frameElement) { var fr = w.frameElement.getBoundingClientRect(); x += fr.left + w.frameElement.clientLeft; y += fr.top + w.frameElement.clientTop; w = w.parent; }
      return { x: x, y: y, tag: el.tagName };
    },
    rect: function (id) {
      var n = rrweb.record.mirror.getNode(id);
      if (!n || n.nodeType !== 1) return null;
      var r = n.getBoundingClientRect();
      return { x: r.left + n.clientLeft, y: r.top + n.clientTop, w: n.clientWidth, h: n.clientHeight };
    },
    scrollTo: function (id, x, y) {
      var n = id ? rrweb.record.mirror.getNode(id) : null;
      if (!n || n.nodeType === 9) window.scrollTo(x, y); else n.scrollTo(x, y);
    },
    scrollAnchor: function (id, frac) {
      var n = rrweb.record.mirror.getNode(id);
      if (!n || n.nodeType !== 1) return false;
      var r = n.getBoundingClientRect();
      window.scrollTo(window.scrollX, window.scrollY + r.top + frac * r.height);
      return true;
    },
    setValue: function (id, value) {
      var n = rrweb.record.mirror.getNode(id);
      if (!n) return false;
      n.value = value;
      n.dispatchEvent(new Event("input", { bubbles: true }));
      n.dispatchEvent(new Event("change", { bubbles: true }));
      return true;
    },
  } });
  if (document.readyState === "loading") document.addEventListener("DOMContentLoaded", start); else start();
})();
