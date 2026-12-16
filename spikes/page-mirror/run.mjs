// SP8 measurement harness. `node run.mjs [phase ...]`; phases: clip traffic latency typing scroll pinch safety layout sites.
// Results go to out/<phase>.json (and screenshots to out/). Spike code, not shipped.
import { existsSync, writeFileSync, mkdirSync } from "node:fs";
import { gzipSync } from "node:zlib";
import { rig, sleep, writeJson } from "./lib/rig.mjs";

const OUT = "out";
const SHOTS = "../../docs/superpowers/spikes/2026-12-16-sp8-page-mirror";
const CLIP = `${OUT}/clip.webm`;
const phases = process.argv.slice(2).length ? process.argv.slice(2) : ["clip", "traffic", "latency", "typing", "scroll", "pinch", "safety", "layout", "sites"];
const q = (xs, p) => { const s = [...xs].sort((a, b) => a - b); return s.length ? +s[Math.min(s.length - 1, Math.floor(p * s.length))].toFixed(1) : null; };
const summary = (xs) => ({ n: xs.length, median: q(xs, 0.5), p95: q(xs, 0.95), max: xs.length ? +Math.max(...xs).toFixed(1) : null });

mkdirSync(OUT, { recursive: true });
const r = await rig({ out: OUT, clip: CLIP, log: () => {} });
const { relay } = r;
const origin = r.fixtures.origin;
const results = {};

async function wheelMac(dy, n = 1) { for (let i = 0; i < n; i++) { await r.page.send("Input.dispatchMouseEvent", { type: "mouseWheel", x: 640, y: 400, deltaX: 0, deltaY: dy }); await sleep(120); } }
async function clickMac(sel) {
  const p = await r.evalMac(`(()=>{const e=document.querySelector(${JSON.stringify(sel)}); if(!e) return null; e.scrollIntoView({block:'center'}); const b=e.getBoundingClientRect(); return {x:b.left+b.width/2,y:b.top+b.height/2}})()`);
  if (!p) return;
  for (const type of ["mousePressed", "mouseReleased"]) await r.page.send("Input.dispatchMouseEvent", { type, x: p.x, y: p.y, button: "left", clickCount: 1 });
}
// Raw touch input (Input.synthesize*Gesture does nothing in headless Chrome; dispatched touches scroll and zoom).
async function dragPhone(x, y0, y1, steps = 20) {
  await r.phone.send("Input.dispatchTouchEvent", { type: "touchStart", touchPoints: [{ x, y: y0 }] });
  for (let i = 1; i <= steps; i++) { await r.phone.send("Input.dispatchTouchEvent", { type: "touchMove", touchPoints: [{ x, y: y0 + ((y1 - y0) * i) / steps }] }); await sleep(16); }
  await r.phone.send("Input.dispatchTouchEvent", { type: "touchEnd", touchPoints: [] });
}
async function pinchPhone(x, y, d0, d1, steps = 20) {
  const two = (d) => [{ x: x - d, y, id: 1 }, { x: x + d, y, id: 2 }];
  await r.phone.send("Input.dispatchTouchEvent", { type: "touchStart", touchPoints: two(d0) });
  for (let i = 1; i <= steps; i++) { await r.phone.send("Input.dispatchTouchEvent", { type: "touchMove", touchPoints: two(d0 + ((d1 - d0) * i) / steps) }); await sleep(16); }
  await r.phone.send("Input.dispatchTouchEvent", { type: "touchEnd", touchPoints: [] });
}
// Bytes the relay sent the phone in a window, raw and as one gzip stream (what permessage-deflate would approach).
async function window_(ms, work) {
  relay.resetStats(); relay.stats.keep = true;
  const t0 = Date.now();
  const done = work ? work() : sleep(ms);
  await Promise.all([done, sleep(ms)]);
  const secs = (Date.now() - t0) / 1000;
  relay.stats.keep = false;
  const all = relay.stats.payloads.join("\n");
  return { secs: +secs.toFixed(1), events: relay.stats.payloads.length, rawBps: Math.round(Buffer.byteLength(all) / secs), gzipBps: Math.round(gzipSync(all).length / secs) };
}
async function snapshotSize() {
  relay.resetStats();
  await relay.snap();
  await sleep(600);
  const s = relay.stats.fullSnapshots.at(-1);
  return s ? { raw: s.raw, gzip: s.gzip } : null;
}

// ---------------------------------------------------------------------------------------------------------------------
async function clip() {
  if (existsSync(CLIP)) return;
  await r.navigateMac("about:blank", 200);
  const b64 = await r.evalMac(`new Promise((res) => { const c = document.createElement('canvas'); c.width = 320; c.height = 180; const g = c.getContext('2d'); let t = 0;
    const iv = setInterval(() => { t++; g.fillStyle = 'hsl(' + (t * 7 % 360) + ',70%,50%)'; g.fillRect(0, 0, 320, 180); g.fillStyle = '#fff'; g.font = '40px sans-serif'; g.fillText('clip ' + t, 20, 100); }, 40);
    const rec = new MediaRecorder(c.captureStream(25), { mimeType: 'video/webm;codecs=vp8' }); const parts = [];
    rec.ondataavailable = (e) => parts.push(e.data); rec.onstop = async () => { clearInterval(iv); const buf = new Uint8Array(await new Blob(parts).arrayBuffer()); let s = ''; for (const x of buf) s += String.fromCharCode(x); res(btoa(s)); };
    rec.start(); setTimeout(() => rec.stop(), 3000); })`);
  writeFileSync(CLIP, Buffer.from(b64, "base64"));
}

const WORK = {
  "form.html": async () => { for (let i = 0; i < 5; i++) { await clickMac("#inc"); await sleep(300); } await clickMac("#name"); for (const ch of "Agent Smith") { await r.page.send("Input.insertText", { text: ch }); await sleep(120); } await wheelMac(300, 4); await wheelMac(-300, 4); },
  "login.html": async () => { await clickMac("#pw"); for (const ch of "agent-secret-42") { await r.page.send("Input.insertText", { text: ch }); await sleep(100); } await clickMac("#otp"); await r.page.send("Input.insertText", { text: "123456" }); await sleep(2000); },
  "spa.html": async () => { for (const v of ["list", "about", "home"]) { await clickMac(`nav a[data-view=${v}]`); await sleep(800); } for (let i = 0; i < 4; i++) { await clickMac("#more"); await sleep(400); } await wheelMac(400, 5); },
  "frames.html": async () => { await wheelMac(200, 3); await sleep(500); await wheelMac(-200, 3); await sleep(3000); },
  "canvas.html": async () => { await sleep(6000); },
  "video.html": async () => { await sleep(6000); },
  "article.html": async () => { await wheelMac(400, 15); await wheelMac(-400, 15); },
};
async function traffic() {
  const out = {};
  await r.openPhone("desktop");
  for (const page of Object.keys(WORK)) {
    await r.navigateMac(`${origin}/${page}`, 2000);
    await sleep(1500);
    const snap = await snapshotSize();
    const idle = await window_(10000);
    const working = await window_(10000, WORK[page]);
    await sleep(1000);
    const fidelity = await r.evalPhone(`JSON.stringify({ title: __phone.doc() && __phone.doc().title, text: __phone.doc() && __phone.doc().body ? __phone.doc().body.innerText.length : 0, canvasFrames: __m.canvasFrames || 0, csp: __m.csp.length })`);
    const macText = await r.evalMac("document.body.innerText.length");
    await r.shot(r.phone, `${OUT}/fixture-${page}-phone.jpg`); await r.shot(r.page, `${OUT}/fixture-${page}-mac.jpg`);
    out[page] = { snapshot: snap, idle, working, fidelity: JSON.parse(fidelity), macText, res: { ...relay.stats.res } };
    console.log(page, JSON.stringify(out[page]));
  }
  results.traffic = out;
}

// ---------------------------------------------------------------------------------------------------------------------
async function latency() {
  const out = {};
  for (const page of ["form.html", "frames.html"]) {
    await r.navigateMac(`${origin}/${page}`, 1500);
    for (const rtt of [0, 100, 250]) {
      relay.state.rtt = rtt;
      await r.openPhone("desktop");
      await r.evalPhone("__m.taps = []");
      const sel = page === "form.html" ? "#inc" : null;
      for (let i = 0; i < 15; i++) {
        let p;
        if (sel) p = await r.evalPhone(`__phone.rect('${sel}')`);
        else {
          // the cross-origin frame's button: tap its frame at the button's position inside it
          p = await r.evalPhone(`(()=>{const f=__phone.doc().querySelector('#cross'); const d=f.contentDocument; const b=d&&d.querySelector('#tap'); if(!b) return null; const fr=f.getBoundingClientRect(), br=b.getBoundingClientRect(), i=document.querySelector('iframe').getBoundingClientRect(), s=innerWidth/1280; return {x:i.left+(fr.left+f.clientLeft+br.left+br.width/2)*s, y:i.top+(fr.top+f.clientTop+br.top+br.height/2)*s}})()`);
        }
        if (!p) { console.log("no target", page); break; }
        await r.tapPhone(p.x, p.y);
        await sleep(rtt + 400);
      }
      await sleep(800);
      const taps = JSON.parse(await r.evalPhone("JSON.stringify(__m.taps)"));
      const lat = taps.filter((t) => t.shown).map((t) => t.shown - t.at);
      // Time on the "Mac": tap carried out -> next recorder event.
      const macSide = relay.stats.input.filter((x) => x.kind === "tap").map((x) => { const e = relay.stats.timeline.find((ev) => ev.t >= x.t && ev.type === 3); return e ? e.t - x.t : null; }).filter((x) => x !== null);
      const counter = page === "form.html" ? await r.evalMac("document.getElementById('count').textContent") : await r.evalPhone("__phone.doc().querySelector('#cross').contentDocument.querySelector('#taps').textContent + ' (replica, cross-origin frame)'");
      out[`${page} rtt=${rtt}`] = { taps: taps.length, shown: summary(lat), macSide: summary(macSide), missed: taps.length - lat.length, counter };
      console.log(page, rtt, JSON.stringify(out[`${page} rtt=${rtt}`]));
      relay.resetStats();
    }
  }
  relay.state.rtt = 0;
  results.latency = out;
}

// ---------------------------------------------------------------------------------------------------------------------
async function typing() {
  const out = {};
  const word = "Hello from the phone";
  for (const rtt of [0, 100, 250]) {
    relay.state.rtt = rtt;
    await r.navigateMac(`${origin}/form.html`, 1500);
    await r.openPhone("desktop");
    await r.evalPhone("__m.echoes = []; __m.edits = []; __m.dropped.input = 0");
    const p = await r.evalPhone("__phone.rect('#name')");
    await r.tapPhone(p.x, p.y);
    await sleep(rtt + 500);
    const samples = []; // replica value after each keystroke: never anything but a prefix of what was typed
    for (const ch of word) { await r.phone.send("Input.insertText", { text: ch }); samples.push(await r.evalPhone("__phone.value('#name')")); await sleep(90); }
    await sleep(rtt + 1500);
    const m = JSON.parse(await r.evalPhone("JSON.stringify({ echoes: __m.echoes, dropped: __m.dropped.input, edits: __m.edits.length })"));
    const replica = await r.evalPhone("__phone.value('#name')");
    const mac = await r.evalMac("document.getElementById('name').value");
    const echoText = await r.evalPhone("__phone.text('#echo')");
    const regressions = samples.filter((s, i) => s !== word.slice(0, i + 1)).length;
    // A delete in the middle, then an Enter (must not submit the replica's form).
    out[`rtt=${rtt}`] = { keystrokes: word.length, localEchoRegressions: regressions, remoteEcho: summary(m.echoes), droppedStaleEchoes: m.dropped, replica, mac, pageEcho: echoText, match: replica === word && mac === word };
    console.log("typing", rtt, JSON.stringify(out[`rtt=${rtt}`]));
  }
  relay.state.rtt = 0;
  // Mid-text edit: select-all replace and a backspace in the middle.
  await r.navigateMac(`${origin}/form.html`, 1500);
  await r.openPhone("desktop");
  const p = await r.evalPhone("__phone.rect('#notes')");
  await r.tapPhone(p.x, p.y); await sleep(400);
  await r.phone.send("Input.insertText", { text: "abcdef" }); await sleep(300);
  await r.evalPhone("(()=>{const t=__phone.doc().querySelector('#notes'); t.setSelectionRange(3,3); })()");
  await r.phone.send("Input.dispatchKeyEvent", { type: "rawKeyDown", key: "Backspace", code: "Backspace", windowsVirtualKeyCode: 8 });
  await r.phone.send("Input.dispatchKeyEvent", { type: "keyUp", key: "Backspace", code: "Backspace", windowsVirtualKeyCode: 8 });
  await sleep(300);
  await r.phone.send("Input.insertText", { text: "X" }); await sleep(800);
  out.midEdit = { replica: await r.evalPhone("__phone.value('#notes')"), mac: await r.evalMac("document.getElementById('notes').value") };
  // IME-like composition (Android keyboards): a composition that commits a word.
  const pn = await r.evalPhone("__phone.rect('#email')");
  await r.tapPhone(pn.x, pn.y); await sleep(400);
  await r.phone.send("Input.imeSetComposition", { text: "hel", selectionStart: 3, selectionEnd: 3 }); await sleep(100);
  await r.phone.send("Input.imeSetComposition", { text: "hello", selectionStart: 5, selectionEnd: 5 }); await sleep(100);
  await r.phone.send("Input.insertText", { text: "hello" }); await sleep(800);
  out.composition = { replica: await r.evalPhone("__phone.value('#email')"), mac: await r.evalMac("document.getElementById('email').value") };
  console.log("typing extra", JSON.stringify({ midEdit: out.midEdit, composition: out.composition }));
  results.typing = out;
}

// ---------------------------------------------------------------------------------------------------------------------
const topOf = (which) => `(()=>{const d=${which}; const e=[...d.querySelectorAll('main h1,main h2,main p,article h1,article h2,article p')].find(e=>e.getBoundingClientRect().bottom>2); return e ? e.textContent.slice(0,40) : null})()`;
async function scroll() {
  const out = {};
  for (const mode of ["desktop", "reflow"]) {
    for (const rtt of [0, 250]) {
      relay.state.rtt = rtt;
      await r.navigateMac(`${origin}/article.html`, 1500);
      await r.openPhone(mode);
      await r.evalPhone("__m.scrollLog = []; __m.dropped.scroll = 0; __m.remoteScrolls = 0");
      // 1. The phone flings down.
      await dragPhone(200, 750, 150);
      await sleep(rtt + 1500);
      const log = JSON.parse(await r.evalPhone("JSON.stringify(__m.scrollLog)"));
      let reversals = 0; for (let i = 1; i < log.length; i++) if (log[i].y < log[i - 1].y - 1) reversals++;
      const phoneTop = await r.evalPhone(topOf("__phone.doc()")), macTop = await r.evalMac(topOf("document"));
      const phoneY = await r.evalPhone("__phone.scrollY()"), macY = await r.evalMac("scrollY");
      // 2. The agent scrolls on the Mac.
      await r.evalPhone("__m.scrollLog = []");
      const t0 = Date.now();
      await wheelMac(300, 4);
      let follow = null;
      for (let i = 0; i < 160; i++) { await sleep(25); const pt = await r.evalPhone(topOf("__phone.doc()")); const mt = await r.evalMac(topOf("document")); if (pt && pt === mt || mode === "desktop" && Math.abs((await r.evalPhone("__phone.scrollY()")) - (await r.evalMac("scrollY"))) < 2) { follow = Date.now() - t0; break; } }
      await sleep(rtt + 800);
      const phoneTop2 = await r.evalPhone(topOf("__phone.doc()")), macTop2 = await r.evalMac(topOf("document"));
      await sleep(2000);
      // Desktop mode: same pixel offset (the phone shows ~3.5x more page height, so near the bottom it clamps earlier).
      const settled = mode === "desktop" ? Math.abs((await r.evalPhone("Math.min(__phone.scrollY(), 1e9)")) - Math.min(await r.evalMac("scrollY"), await r.evalPhone("(()=>{const d=__phone.doc(); return d.scrollingElement.scrollHeight - d.defaultView.innerHeight})()"))) < 2 : (await r.evalPhone(topOf("__phone.doc()"))) === (await r.evalMac(topOf("document")));
      const m = JSON.parse(await r.evalPhone("JSON.stringify({ dropped: __m.dropped.scroll, remote: __m.remoteScrolls, sent: __m.scrollSent, heldApplied: __m.heldApplied || 0, settled: " + settled + " })"));
      out[`${mode} rtt=${rtt}`] = { phoneScroll: { reversalsDuringFling: reversals, samples: log.length, phoneY, macY, sameTopContent: phoneTop === macTop, phoneTop, macTop }, macScroll: { sameTopContent: phoneTop2 === macTop2, phoneTop: phoneTop2, macTop: macTop2, followMs: follow }, ...m };
      console.log("scroll", mode, rtt, JSON.stringify(out[`${mode} rtt=${rtt}`]));
    }
  }
  relay.state.rtt = 0;
  results.scroll = out;
}

// ---------------------------------------------------------------------------------------------------------------------
async function pinch() {
  // Scroll/zoom smoothness on the phone while the page streams changes (SPA adding cards), and pinch-zoom staying local.
  await r.navigateMac(`${origin}/spa.html`, 1500);
  await r.openPhone("desktop");
  const before = relay.stats.input.length;
  await r.evalPhone(`window.__frames = []; (function f(t){ __frames.push(t); if (__frames.length < 100000) requestAnimationFrame(f); })(performance.now())`);
  const busy = (async () => { for (let i = 0; i < 20; i++) { await clickMac("#more"); await sleep(150); } })();
  await pinchPhone(200, 400, 40, 120);
  const scale = await r.evalPhone("visualViewport.scale");
  const afterPinch = relay.stats.input.length;
  await pinchPhone(200, 400, 120, 30); // zoom back out, then scroll while the page keeps changing
  await dragPhone(200, 750, 150); await dragPhone(200, 750, 150);
  await busy;
  const frames = JSON.parse(await r.evalPhone("JSON.stringify(__frames)"));
  const gaps = frames.slice(1).map((t, i) => t - frames[i]);
  const apply = JSON.parse(await r.evalPhone("JSON.stringify(__m.applyMs)"));
  results.pinch = { visualViewportScale: scale, inputSentDuringPinch: afterPinch - before, inputSentDuringScroll: relay.stats.input.slice(afterPinch).map((x) => x.kind).join(","), frameGapMs: summary(gaps), longFrames: gaps.filter((g) => g > 50).length, applyEventMs: summary(apply) };
  console.log("pinch", JSON.stringify(results.pinch));
}

// ---------------------------------------------------------------------------------------------------------------------
async function safety() {
  const out = {};
  const phoneRequests = [];
  await r.phone.send("Network.enable");
  const off = r.phoneBrowser.cdp.on("Network.requestWillBeSent", (p) => phoneRequests.push(p.request.url));
  r.fixtures.stats.beacons.length = 0; r.fixtures.stats.submits.length = 0;
  relay.resetStats(); relay.stats.keep = true;
  // Passwords: the page's initial value, the agent typing, the phone typing.
  await r.navigateMac(`${origin}/form.html`, 1500);
  await r.openPhone("desktop");
  await clickMac("#pw"); await r.evalMac("document.getElementById('pw').select()");
  await r.page.send("Input.insertText", { text: "agent-typed-secret-7" });
  await clickMac("#card"); await r.page.send("Input.insertText", { text: "4111111111111111" });
  await sleep(800);
  const pw = await r.evalPhone("__phone.rect('#pw')");
  await r.tapPhone(pw.x, pw.y); await sleep(400);
  for (const ch of "phone-typed-secret") { await r.phone.send("Input.insertText", { text: ch }); await sleep(40); }
  await sleep(1000);
  // One tap on "Place order" in the replica.
  const btn = await r.evalPhone("__phone.rect('#submit')");
  await r.tapPhone(btn.x, btn.y);
  await sleep(2500);
  await r.navigateMac(`${origin}/login.html`, 1200);
  await clickMac("#pw"); await r.page.send("Input.insertText", { text: "login-secret-99" });
  await clickMac("#otp"); await r.page.send("Input.insertText", { text: "918273" });
  await sleep(1000);
  relay.stats.keep = false;
  const stream = relay.stats.payloads.join("\n");
  const leaks = ["initial-secret-value", "agent-typed-secret-7", "phone-typed-secret", "4111111111111111", "login-secret-99", "918273"].filter((s) => stream.includes(s));
  const sandbox = await r.evalPhone("document.querySelector('.replayer-wrapper iframe').getAttribute('sandbox')");
  const cspHeader = (await (await fetch(relay.phoneUrl())).headers.get("content-security-policy"));
  const notRelay = phoneRequests.filter((u) => !u.startsWith(relay.origin) && !u.startsWith("data:") && !u.startsWith("blob:") && !u.startsWith("about:"));
  const phoneUa = r.fixtures.stats.requests.filter((x) => x.ua.includes("TjommiePhone"));
  off();
  out.leakedSecrets = leaks;
  out.streamBytes = stream.length;
  out.replicaSandbox = sandbox;
  out.csp = cspHeader;
  out.phoneRequestsNotToRelay = notRelay.slice(0, 20);
  out.fixtureRequestsFromPhone = phoneUa.length;
  out.beacons = r.fixtures.stats.beacons.map((b) => ({ from: b.from, phone: (b.ua ?? "").includes("TjommiePhone") }));
  out.submits = r.fixtures.stats.submits.map((s) => ({ method: s.method, path: s.path, phone: (s.ua ?? "").includes("TjommiePhone") }));
  out.res = { ...relay.stats.res };
  // An agent-chosen URL the page never referenced: the relay refuses to fetch it with the browser's cookies.
  out.unreferencedFetch = (await fetch(`${relay.origin}/res?u=${encodeURIComponent(origin + "/private.png?x=1")}`)).status;
  results.safety = out;
  console.log("safety", JSON.stringify(out, null, 1));
}

// ---------------------------------------------------------------------------------------------------------------------
async function layoutShots(name, url, wait) {
  await r.navigateMac(url, wait);
  const scaled = { format: "jpeg", quality: 60, clip: { x: 0, y: 0, width: 412, height: 915, scale: 0.5 } };
  for (const mode of ["desktop", "reflow"]) {
    await r.openPhone(mode);
    await sleep(1500);
    const s = await r.phone.send("Page.captureScreenshot", scaled);
    writeFileSync(`${SHOTS}/${name}-${mode}.jpg`, Buffer.from(s.data, "base64"));
  }
  // Option C: the agent's browser itself at the phone's width (what the picture stream does today).
  await r.page.send("Emulation.setDeviceMetricsOverride", { width: 412, height: 915, deviceScaleFactor: 1, mobile: true });
  await r.page.send("Page.reload");
  await sleep(wait + 1000);
  await r.openPhone("reflow");
  await sleep(1500);
  const s = await r.phone.send("Page.captureScreenshot", scaled);
  writeFileSync(`${SHOTS}/${name}-macnarrow.jpg`, Buffer.from(s.data, "base64"));
  await r.page.send("Emulation.setDeviceMetricsOverride", { width: 1280, height: 800, deviceScaleFactor: 1, mobile: false });
}
async function layout() {
  mkdirSync(SHOTS, { recursive: true });
  await layoutShots("article-fixture", `${origin}/article.html`, 1500);
  await layoutShots("wikipedia", "https://en.wikipedia.org/wiki/Table_Mountain", 4000);
  await layoutShots("github", "https://github.com/rrweb-io/rrweb", 5000);
  results.layout = "screenshots in " + SHOTS;
}

// ---------------------------------------------------------------------------------------------------------------------
const SITES = {
  wikipedia: "https://en.wikipedia.org/wiki/Table_Mountain",
  github: "https://github.com/rrweb-io/rrweb",
  news: "https://www.bbc.com/news",
  map: "https://www.openstreetmap.org/#map=13/-33.9600/18.4000",
  video: "https://www.youtube.com/watch?v=aqz-KE-bpKQ",
  docs: "https://developer.mozilla.org/en-US/docs/Web/API/MutationObserver",
  webapp: "https://excalidraw.com/",
  search: "https://duckduckgo.com/?q=table+mountain",
};
async function sites() {
  const out = {};
  await r.phone.send("Network.enable");
  const want = process.env.SP8_SITES ? process.env.SP8_SITES.split(",") : Object.keys(SITES);
  for (const name of want) {
    const url = SITES[name];
    const notRelay = [];
    const off = r.phoneBrowser.cdp.on("Network.requestWillBeSent", (p) => { const u = p.request.url; if (!u.startsWith(relay.origin) && !/^(data|blob|about):/.test(u)) notRelay.push(u); });
    try {
      await r.navigateMac(url, 5000);
      await r.openPhone("desktop");
      await sleep(3000);
      const snap = await snapshotSize();
      await r.evalPhone("__m.csp = []");
      const idle = await window_(8000);
      const working = await window_(8000, async () => { await wheelMac(400, 6); await sleep(1000); await wheelMac(-400, 6); });
      await sleep(1500);
      const ph = JSON.parse(await r.evalPhone(`JSON.stringify({ text: __phone.doc() && __phone.doc().body ? __phone.doc().body.innerText.length : 0, imgs: __phone.doc() ? [...__phone.doc().images].length : 0, imgsBroken: __phone.doc() ? [...__phone.doc().images].filter(i => i.complete && i.naturalWidth === 0 && i.getAttribute('src')).length : 0, canvases: __phone.doc() ? __phone.doc().querySelectorAll('canvas').length : 0, videos: __phone.doc() ? __phone.doc().querySelectorAll('video').length : 0, iframes: __phone.doc() ? __phone.doc().querySelectorAll('iframe').length : 0, csp: __m.csp.length, cspSample: __m.csp.slice(0, 3), canvasFrames: __m.canvasFrames || 0 })`));
      const mac = JSON.parse(await r.evalMac(`JSON.stringify({ text: document.body ? document.body.innerText.length : 0, imgs: document.images.length, canvases: document.querySelectorAll('canvas').length, videos: document.querySelectorAll('video').length, iframes: document.querySelectorAll('iframe').length, href: location.href.slice(0, 120), title: document.title.slice(0, 80) })`));
      await r.evalMac("scrollTo(0,0)"); await sleep(1200);
      const scaled = { format: "jpeg", quality: 55, clip: { x: 0, y: 0, width: 412, height: 915, scale: 0.5 } };
      writeFileSync(`${OUT}/site-${name}-phone.jpg`, Buffer.from((await r.phone.send("Page.captureScreenshot", scaled)).data, "base64"));
      writeFileSync(`${OUT}/site-${name}-mac.jpg`, Buffer.from((await r.page.send("Page.captureScreenshot", { format: "jpeg", quality: 50, clip: { x: 0, y: 0, width: 1280, height: 800, scale: 0.5 } })).data, "base64"));
      out[name] = { url, snapshot: snap, idle, working, phone: ph, mac, res: { ...relay.stats.res, failures: relay.stats.res.failures.slice(0, 5) }, phoneDirectRequests: notRelay.length, directSample: notRelay.slice(0, 5) };
    } catch (e) { out[name] = { url, error: e.message }; }
    off();
    console.log(name, JSON.stringify(out[name]));
  }
  results.sites = out;
}

const PHASES = { clip, traffic, latency, typing, scroll, pinch, safety, layout, sites };
try {
  for (const p of phases) { await PHASES[p](); writeJson(`${OUT}/${p}.json`, results[p] ?? null); }
} finally { await r.close(); }
