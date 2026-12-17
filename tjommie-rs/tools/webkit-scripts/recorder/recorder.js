// The phone page mirror's recorder, injected by the Mac WebKit helper at document start into every frame (page
// world). It stays idle until the helper calls the hook's start(); the helper replaces __HOOK__ with a random name.
// The top frame posts batches of rrweb events to the `tjMirror` handler; a cross-origin child frame's rrweb passes its
// events to the top frame (recordCrossOriginIframes); same-origin child frames are recorded by their parent.
// Everything posted is untrusted to the helper: the page can call the same handler.
import { record } from "@rrweb/record";
import { Batcher, MASK_TEXT_SELECTOR, maskValue } from "./recorder-core.ts";

const HOOK = "__HOOK__";
const top = window === window.top;
let crossChild = false;
if (!top) {
  try {
    void window.parent.document;
  } catch {
    crossChild = true;
  }
}
// Taken now, before the page's own scripts run, so a page that later replaces window.webkit cannot redirect it.
const handler = window.webkit?.messageHandlers?.tjMirror;
if (handler && (top || crossChild) && !Object.prototype.hasOwnProperty.call(window, HOOK)) install(handler);

function install(handler) {
  const post = (message) => {
    try {
      handler.postMessage(message);
    } catch {
      // the helper closed the page
    }
  };
  const seen = new WeakSet();
  const batcher = top
    ? new Batcher({ post, later: (run, ms) => setTimeout(run, ms), fallback: (reason) => post(JSON.stringify({ t: "fallback", reason })) })
    : null;
  let stop = null;
  let wanted = false;

  function begin(canvas) {
    stop =
      record({
        emit: (event) => batcher?.add(event.type, JSON.stringify(event)),
        recordCrossOriginIframes: true,
        recordAfter: "DOMContentLoaded",
        // Every field goes through maskValue, which masks secrets in the page before an event is built.
        maskInputOptions: {
          input: true, text: true, password: true, email: true, tel: true, number: true, search: true, url: true, date: true,
          month: true, week: true, time: true, "datetime-local": true, color: true, range: true, hidden: true, textarea: true,
          select: true,
        },
        maskInputFn: (value, element) => maskValue(value, element, seen),
        maskTextSelector: MASK_TEXT_SELECTOR,
        recordCanvas: canvas,
        // No `input` sampling: "last" only records on blur and live typing needs every change (SP8 bug 2).
        sampling: { canvas: 2, scroll: 50, mousemove: false, mouseInteraction: false, media: 400 },
        dataURLOptions: { type: "image/webp", quality: 0.5 },
        slimDOMOptions: {
          script: true, comment: true, headFavicon: true, headWhitespace: true, headMetaSocial: true, headMetaRobots: true,
          headMetaHttpEquiv: true, headMetaAuthorship: true, headMetaVerification: true,
        },
      }) ?? null;
  }

  function start() {
    if (document.readyState === "loading") {
      wanted = true; // started once the document is parsed, so a failure below is caught here
      return;
    }
    if (stop) {
      snap();
      return;
    }
    try {
      begin(true);
    } catch {
      // Trusted Types pages refuse rrweb's canvas worker: record again without canvas (SP8 bug 6).
      try {
        begin(false);
      } catch {
        stop = null;
        if (top) post(JSON.stringify({ t: "fallback", reason: "recorder" }));
      }
    }
  }

  function snap() {
    // In a cross-origin child this snapshot goes to the top frame; the top frame's own snapshot does not include
    // cross-origin frames, so the helper asks each one (SP8 bug 3).
    if (stop) record.takeFullSnapshot(true);
  }

  if (top) {
    // rrweb's scroll throttle loses where a scroll came to rest; send the element at the viewport top and how far
    // through it the viewport is, 80 ms after the last scroll (SP8 bug 4). The phone lays out at another width.
    let trailing = 0;
    let last = 0;
    const anchor = () => {
      last = Date.now();
      if (!stop) return;
      let element = document.elementFromPoint(Math.round(window.innerWidth / 3), 4);
      for (let guard = 0; element && guard < 20; guard++) {
        const position = getComputedStyle(element).position;
        if (position !== "fixed" && position !== "sticky") break;
        element = element.parentElement;
      }
      if (!element) return;
      const box = element.getBoundingClientRect();
      const id = record.mirror.getId(element);
      if (id < 0) return;
      record.addCustomEvent("anchor", { id, frac: box.height > 0 ? -box.top / box.height : 0, x: window.scrollX, y: window.scrollY });
    };
    window.addEventListener(
      "scroll",
      (event) => {
        if (event.target !== document) return; // the page's own scroll only
        clearTimeout(trailing);
        trailing = setTimeout(anchor, 80);
        if (Date.now() - last >= 60) anchor();
      },
      { passive: true, capture: true },
    );
  }

  Object.defineProperty(window, HOOK, {
    value: Object.freeze({
      start,
      snap,
      stop() {
        wanted = false;
        const ending = stop;
        stop = null;
        ending?.();
        batcher?.flush();
      },
    }),
  });

  document.addEventListener("DOMContentLoaded", () => {
    post('{"t":"hello"}');
    if (wanted) {
      wanted = false;
      start();
    }
  });
  if (document.readyState !== "loading") post('{"t":"hello"}');
}
