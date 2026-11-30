// Builds index.html: the 0.7.P0 Mac spacing preview. Today (what mac/m1 30293b99 draws on a Mac, with the sidebar foot
// fix from mac/m1-fixes e3782886 that ships in 0.7.0), Mac Comfortable and
// Mac Compact side by side, in Aegis dark and light. The panel edits Mac Comfortable live and prints the chosen values.
// Run from the repo root: node design/macos/spacing/build.mjs
// Icons and bot shapes are read from tjommie-rs/design/icons (as design/macos/aegis/build.mjs does), so the page draws
// the shipped artwork. 1 CSS px = 1 Mac pt.
import { readFileSync, writeFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";

const here = dirname(fileURLToPath(import.meta.url));
const design = join(here, "../../../tjommie-rs/design");
const FONTS = "../../../tjommie-rs/design/fonts/";
const inner = (svg) => svg.replace(/^[\s\S]*?<svg[^>]*>/, "").replace(/<\/svg>\s*$/, "").replace(/#000/g, "currentColor");
const read = (...p) => inner(readFileSync(join(design, "icons", ...p), "utf8"));

const ICONS = ["clock", "globe", "terminal", "workflow", "pause", "sliders-horizontal", "ellipsis", "panel-right", "plus",
  "at-sign", "mic", "arrow-up", "monitor", "bot", "messages-square", "folder-git-2", "calendar-clock", "settings", "chevron-right"];
const SHAPES = ["blob", "droplet", "hexagon", "triangle"];
const sprite = [
  ...ICONS.map((n) => `<symbol id="i-${n}" viewBox="0 0 24 24">${read("i/175", `${n}.svg`)}</symbol>`),
  // Tool results draw the heavier check (rows.rs: icons/i/220/check.svg).
  `<symbol id="i-check" viewBox="0 0 24 24">${read("i/220", "check.svg")}</symbol>`,
  ...SHAPES.flatMap((s) => [
    `<symbol id="b-${s}" viewBox="0 0 40 40">${read("bot", s, "body.svg")}</symbol>`,
    `<symbol id="e-${s}" viewBox="0 0 40 40">${read("bot", s, "eyes.svg")}</symbol>`,
  ]),
].join("");

// ---------- the page's script (runs in the browser; passed as source, so it shares nothing with this file) ----------
function app() {
  // Type roles [size, line height]: type.desktop in aegis.json (what a Mac draws today) and type.mac from
  // design/macos/aegis/mac-type-scale.json. Body comes from the values, so the panel can change it.
  const TYPE = {
    desktop: { ds: [18, 20], wm: [28, 28], ui: [14, 20], nav: [15, 20], btn: [14, 20], small: [13, 18], meta: [12, 16], label: [12, 16] },
    mac: { ds: [16, 18], wm: [22, 24], ui: [13, 18], nav: [13.5, 18], btn: [13, 16], small: [12.5, 18], meta: [11.5, 16], label: [11.5, 16] },
  };
  // [key, group, label, min, max, step, kind]
  const KEYS = [
    ["hdrH", "Chat header", "Height", 44, 72, 1],
    ["hdrLine", "Chat header", "Bottom hairline", 0, 1, 1, "bool"],
    ["hdrPr", "Chat header", "Right padding", 8, 32, 1],
    ["top", "Thread", "Top clearance, first row", 0, 40, 1],
    ["stampPy", "Thread", "Date line padding, top and bottom", 0, 24, 1],
    ["side", "Thread", "Side padding", 12, 48, 1],
    ["bottom", "Thread", "Bottom padding, above the composer", 0, 40, 1],
    ["gapSame", "Thread", "Row gap, same turn", 0, 32, 1],
    ["gapTurn", "Thread", "Row gap, new turn or date line", 0, 48, 1],
    ["hug", "Thread", "Routine label stays with its run", 0, 1, 1, "bool"],
    ["metaGap", "Thread", "Name line to message", 0, 20, 1],
    ["bubPx", "Your bubble", "Side padding", 8, 32, 1],
    ["bubPy", "Your bubble", "Top and bottom padding", 4, 24, 1],
    ["bubMax", "Your bubble", "Max width, % of the thread", 50, 100, 1, "%"],
    // The bubble is the narrower of the two, so a long message wraps in a wide window too.
    ["bubCap", "Your bubble", "Max width cap", 320, 900, 10],
    ["toolH", "Tool rows", "Row height", 20, 44, 1],
    ["toolGap", "Tool rows", "Gap between rows", 0, 16, 1],
    ["toolPy", "Tool rows", "Block inset, top and bottom", 0, 16, 1],
    ["paraGap", "Reply text", "Paragraph gap", 0, 32, 1],
    ["listGap", "Reply text", "List item gap", 0, 16, 0.5],
    ["bodySize", "Reply text", "Body size", 12, 17, 0.5],
    ["bodyLh", "Reply text", "Body line height", 16, 30, 1],
    ["cmpPx", "Composer", "Outer sides", 0, 40, 1],
    ["cmpPt", "Composer", "Outer top", 0, 24, 1],
    ["cmpPb", "Composer", "Outer bottom", 0, 32, 1],
    ["cardPx", "Composer", "Card sides", 4, 28, 1],
    ["cardPt", "Composer", "Card top", 4, 28, 1],
    ["cardPb", "Composer", "Card bottom", 4, 28, 1],
    ["barGap", "Composer", "Text to buttons", 0, 24, 1],
    ["navH", "Sidebar", "Section rows, height", 28, 48, 1],
    ["navGap", "Sidebar", "Section rows, gap", 0, 12, 1],
    ["divMy", "Sidebar", "Divider, space above and below", 4, 32, 1],
    ["recH", "Sidebar", "Recents rows, height", 26, 48, 1],
    ["recGap", "Sidebar", "Recents rows, gap", 0, 12, 1],
    ["footPt", "Sidebar", "Foot, top padding", 0, 24, 1],
    ["footGap", "Sidebar", "Foot, gap", 0, 20, 1],
    ["footPb", "Sidebar", "Foot, bottom padding", 0, 32, 1],
  ];
  // Today: read from origin/mac/m1 30293b99 (chat/header.rs, thread.rs, notices.rs, message_view.rs, bubbles.rs,
  // rows.rs, composer.rs, shell/sidebar.rs; Markdown spacing is gpui-kit's TextView default: paragraph gap 0.75 rem,
  // list items 0.25 x the body size apart).
  const TODAY = { hdrH: 52, hdrLine: 0, hdrPr: 16, top: 10, stampPy: 8, side: 28, bottom: 12, gapSame: 10, gapTurn: 10, hug: 0,
    metaGap: 6, bubPx: 16, bubPy: 8, bubMax: 90, bubCap: 0, toolH: 28, toolGap: 0, toolPy: 0, paraGap: 12, listGap: 3.6, bodySize: 14.5,
    bodyLh: 22, cmpPx: 16, cmpPt: 0, cmpPb: 16, cardPx: 12, cardPt: 12, cardPb: 10, barGap: 10, navH: 40, navGap: 2, divMy: 16,
    recH: 36, recGap: 1, footPt: 8, footGap: 8, footPb: 16 };
  // The plan's §5 table, except where noted in NOTE.
  const COMFORTABLE = { hdrH: 52, hdrLine: 1, hdrPr: 18, top: 20, stampPy: 12, side: 32, bottom: 20, gapSame: 12, gapTurn: 22, hug: 1,
    metaGap: 8, bubPx: 18, bubPy: 12, bubMax: 76, bubCap: 520, toolH: 32, toolGap: 4, toolPy: 4, paraGap: 14, listGap: 6, bodySize: 14,
    bodyLh: 22, cmpPx: 24, cmpPt: 6, cmpPb: 16, cardPx: 16, cardPt: 14, cardPb: 14, barGap: 10, navH: 40, navGap: 4, divMy: 18,
    recH: 38, recGap: 3, footPt: 14, footGap: 10, footPb: 16 };
  const COMPACT = { hdrH: 52, hdrLine: 1, hdrPr: 16, top: 12, stampPy: 8, side: 24, bottom: 12, gapSame: 8, gapTurn: 14, hug: 1,
    metaGap: 6, bubPx: 16, bubPy: 9, bubMax: 82, bubCap: 520, toolH: 28, toolGap: 2, toolPy: 2, paraGap: 8, listGap: 4, bodySize: 14,
    bodyLh: 20, cmpPx: 20, cmpPt: 4, cmpPb: 12, cardPx: 14, cardPt: 10, cardPb: 10, barGap: 8, navH: 36, navGap: 2, divMy: 12,
    recH: 34, recGap: 1, footPt: 10, footGap: 8, footPb: 12 };
  // The owner's decisions of 2026-11-30 are in COMFORTABLE and COMPACT; the notes say where a value came from.
  const NOTE = {
    hdrH: "owner, 30 Nov: 52, level with the traffic lights; the hairline and top clearance separate",
    bubCap: "owner, 30 Nov: long messages wrap",
    hug: "owner, 30 Nov: the row after a routine label takes the same-turn gap",
    paraGap: "plan said 12, which is what Today already draws",
  };
  const NAMES = { short: "Studio PC", long: "The studio workstation upstairs" };
  // v2: the defaults changed with the owner's decisions, so earlier edits don't carry over.
  const STORE = "tjommie.spacing.0.7.P0.comfortable.v2";
  const saved = (() => { try { return JSON.parse(localStorage.getItem(STORE)) || {}; } catch { return {}; } })();
  const COLS = [
    { id: "today", title: "Today (0.7.0)", sub: "mac/m1 as it draws on a Mac", type: "desktop", v: TODAY },
    { id: "comfortable", title: "Mac Comfortable (proposed)", sub: "With the owner's 30 Nov decisions; the panel edits this column", type: "mac", v: { ...COMFORTABLE, ...saved } },
    { id: "compact", title: "Mac Compact (proposed)", sub: "With the owner's 30 Nov decisions", type: "mac", v: COMPACT },
  ];
  const S = { theme: "dark", layout: "", show: "comfortable", h: "fit", pc: "short", w: "800" };
  for (const [k, v] of new URLSearchParams(location.hash.slice(1))) if (k in S) S[k] = v;

  // ---------- one window: the same words in every column ----------
  const I = (n, s = 16, sw = 1.75) => `<svg class="i" width="${s}" height="${s}" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="${sw}" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><use href="#i-${n}"/></svg>`;
  const BOTS = { Scout: ["blob", "#159187"], Quill: ["droplet", "#8252D7"], Atlas: ["triangle", "#2E944E"], Forge: ["hexagon", "#3C75E5"] };
  const av = (n, s) => `<svg class="av" width="${s}" height="${s}" viewBox="0 0 40 40" role="img" aria-label="${n}"><use href="#b-${BOTS[n][0]}" style="color:${BOTS[n][1]}"/><use href="#e-${BOTS[n][0]}" style="color:#fff"/></svg>`;
  const TOOLS = [["globe", "Browse github.com/example/orders-app/pulls"], ["globe", "Browse status.example.com"],
    ["terminal", "cd orders-app &amp;&amp; git log --oneline -5"], ["workflow", "Request review from Forge"]]
    .map(([i, t]) => `<div class="tool">${I(i, 16)}<span class="ts">${t}</span>${I("check", 14, 2.2)}</div>`).join("");
  const PROSE = `<p>Three pull requests changed overnight, and the status page shows no incidents.</p>
    <p><b>Two need your review</b> before the release branch is cut at noon:</p>
    <ul><li><b>Orders export</b> adds a <code>--since</code> flag to the CSV export; tests pass on Windows and macOS.</li>
    <li><b>Checkout retry</b> wraps <code>submit_order()</code> in one retry after a timeout.</li>
    <li><b>Docs</b> fixes a typo in <code>README.md</code>.</li></ul>
    <p>I'll check again at 1 PM and post anything new to Everyone.</p>`;
  const NAV = [["bot", "Agents"], ["messages-square", "Rooms"], ["folder-git-2", "Projects"], ["calendar-clock", "Routines"], ["settings", "Settings"]];
  const RECENTS = [["Scout", "on"], ["Quill"], ["Atlas", "", "dot"], ["Forge"], ["Everyone", "", "", "room"], ["Orders app", "", "", "room"]];
  const win = (pc) => `<div class="lights" aria-hidden="true"><i></i><i></i><i></i></div>
  <aside class="sb">
    <div class="wm">Tjommie</div>
    <nav class="nav">${NAV.map(([i, t]) => `<div class="nav-row">${I(i, 20)}<span>${t}</span></div>`).join("")}</nav>
    <div class="rule"></div>
    <div class="sec">Recents</div>
    <div class="recents">${RECENTS.map(([n, on, dot, room]) => `<div class="rec ${on || ""}">${room ? `<span class="room">${I("messages-square", 16)}</span>` : av(n, 20)}<span class="rn">${n}</span>${dot ? '<i class="dot"></i>' : ""}</div>`).join("")}</div>
    <div class="all">View all ${I("chevron-right", 15)}</div>
    <div class="foot"><div class="host"><span class="face">${I("monitor", 16)}</span><span class="hn">${pc}</span></div><span class="ib dark" title="New agent">${I("plus", 20)}</span></div>
  </aside>
  <section class="pane">
    <header class="hdr">${av("Scout", 40)}<div class="ttl"><div class="nm">Scout</div><div class="mdl">Claude · Sonnet (latest)</div></div>${["pause", "sliders-horizontal", "ellipsis", "panel-right"].map((n) => `<span class="ib">${I(n, 20)}</span>`).join("")}</header>
    <div class="thread"><div class="rows">
      <div class="row first turn"><div class="stamp">Today 9:05 AM</div></div>
      <div class="row turn"><div class="routine">${I("clock", 14)}Routine: Morning digest</div></div>
      <div class="row turn after-label"><div class="msg"><div class="meta">${av("Scout", 20)}<b>Scout</b>9:05 AM</div><div class="tools">${TOOLS}</div></div></div>
      <div class="row"><div class="msg"><div class="prose">${PROSE}</div></div></div>
      <div class="row turn"><div class="msg you"><div class="meta"><b>You</b>9:12 AM</div><div class="bubble">Thanks. Merge the docs fix.</div></div></div>
      <div class="row last"><div class="msg you"><div class="bubble">Hold the checkout retry until Forge has reviewed the timeout handling, then merge it today.</div></div></div>
    </div></div>
    <div class="cmp"><div class="card"><div class="field">Message Scout</div><div class="bar"><span class="cb">${I("plus", 20)}</span><span class="cb">${I("at-sign", 20)}</span><span class="model">Claude <b>Sonnet (latest)</b></span><span class="sp"></span><span class="cb">${I("mic", 20)}</span><span class="cb dim">${I("arrow-up", 20)}</span></div></div></div>
  </section>`;

  // ---------- rendering ----------
  const $ = (s) => document.querySelector(s);
  const cols = $("#cols"), stage = $("#stage"), ctl = $("#ctl"), out = $("#out");
  const unit = (k) => (k === "bubMax" ? "%" : "px");
  // A cap of 0 is no cap (Today).
  const cssValue = (k, v) => (k === "bubCap" && !v ? "100000px" : `${v}${unit(k)}`);
  const fmt = (k, v) => (KEYS.find((x) => x[0] === k)[6] === "bool" ? (v ? "on" : "off")
    : k === "bubCap" && !v ? "none" : `${v}${k === "bubMax" ? "%" : ""}`);
  const winOf = (c) => cols.querySelector(`[data-col="${c.id}"] .win`);
  const width = () => Math.min(1600, Math.max(720, Number(S.w) || 800));
  const sideFits = () => innerWidth >= 3 * width() + 2 * 20 + 320 + 24 + 48;

  function apply(c) {
    const el = winOf(c);
    el.style.setProperty("--W", `${width()}px`);
    for (const [k] of KEYS) el.style.setProperty(`--${k}`, cssValue(k, c.v[k]));
    for (const [role, [fs, lh]] of Object.entries(TYPE[c.type])) {
      el.style.setProperty(`--${role}-fs`, `${fs}px`);
      el.style.setProperty(`--${role}-lh`, `${lh}px`);
    }
    el.classList.toggle("hug", !!c.v.hug);
  }

  function measure() {
    requestAnimationFrame(() => {
      const h = Object.fromEntries(COLS.map((c) => [c.id, winOf(c).querySelector(".pane").offsetHeight]));
      for (const c of COLS) {
        const d = Math.round((h[c.id] / h.today - 1) * 100);
        cols.querySelector(`[data-col="${c.id}"] .hgt`).textContent = S.h !== "fit" ? "" :
          `Chat pane ${h[c.id]} pt tall${c.id === "today" ? "" : `, ${d >= 0 ? "+" : ""}${d}% vs Today`}`;
      }
    });
  }

  function render() {
    // No layout chosen: side by side when three windows and the panel fit the browser.
    const shown = { ...S, layout: S.layout || (sideFits() ? "side" : "single") };
    document.documentElement.dataset.theme = S.theme;
    stage.classList.toggle("single", shown.layout === "single");
    stage.classList.toggle("scrolled", S.h === "scrolled");
    cols.innerHTML = COLS.map((c) => `<figure class="col${c.id === S.show ? " shown" : ""}" data-col="${c.id}">
      <figcaption><b>${c.title}</b><span>${c.sub}</span><span class="hgt"></span></figcaption><div class="win">${win(NAMES[S.pc] || NAMES.short)}</div></figure>`).join("");
    COLS.forEach(apply);
    for (const b of document.querySelectorAll(".seg button")) b.classList.toggle("on", shown[b.parentNode.dataset.k] === b.dataset.v);
    $("#show").hidden = !stage.classList.contains("single");
    $("#w").value = width();
    history.replaceState(null, "", `#${new URLSearchParams(S)}`);
    measure();
  }

  // ---------- the panel: edits Mac Comfortable ----------
  const comfortable = COLS[1];
  function panel() {
    let html = "", group = "";
    for (const [k, g, label, min, max, step, kind] of KEYS) {
      if (g !== group) html += `${group ? "</section>" : ""}<section><h4>${(group = g)}</h4>`;
      const hint = `Today ${fmt(k, TODAY[k])} · proposed ${fmt(k, COMFORTABLE[k])}${NOTE[k] ? ` (${NOTE[k]})` : ""}`;
      const v = comfortable.v[k];
      html += kind === "bool"
        ? `<label class="ctl bool" data-k="${k}"><span class="lab">${label}</span><input type="checkbox"${v ? " checked" : ""}><small>${hint}</small></label>`
        : `<label class="ctl" data-k="${k}"><span class="lab">${label}</span><input type="range" min="${min}" max="${max}" step="${step}" value="${v}"><input type="number" min="${min}" max="${max}" step="${step}" value="${v}"><small>${hint}</small></label>`;
    }
    ctl.innerHTML = `${html}</section>`;
    changed();
  }
  function changed() {
    for (const row of ctl.querySelectorAll(".ctl")) row.classList.toggle("changed", comfortable.v[row.dataset.k] !== COMFORTABLE[row.dataset.k]);
    const rows = KEYS.map(([k, g, label]) => {
      const mine = comfortable.v[k] !== COMFORTABLE[k] ? "*" : "";
      return `| ${g}: ${label} | ${fmt(k, TODAY[k])} | ${fmt(k, comfortable.v[k])}${mine} | ${fmt(k, COMFORTABLE[k])} | ${fmt(k, COMPACT[k])} |`;
    });
    out.value = ["Mac spacing chosen in the 0.7.P0 preview (pt; * = changed from the proposal). Today = mac/m1 30293b99 + the foot fix (mac/m1-fixes e3782886).",
      "Today uses type.desktop; both Mac columns use type.mac (mac-type-scale.json) with the body shown here.",
      "Owner's decisions, 2026-11-30: header 52 + hairline; your bubble min(76% | 82%, 520 pt); a routine label stays with its run.", "",
      "| Value | Today (0.7.0) | Mac Comfortable, chosen | Mac Comfortable, proposed | Mac Compact, proposed |",
      "|---|---|---|---|---|", ...rows].join("\n");
    try { localStorage.setItem(STORE, JSON.stringify(Object.fromEntries(KEYS.map(([k]) => [k, comfortable.v[k]]).filter(([k, v]) => v !== COMFORTABLE[k])))); } catch {}
  }
  ctl.addEventListener("input", (e) => {
    const row = e.target.closest(".ctl");
    if (!row) return;
    const k = row.dataset.k;
    const v = e.target.type === "checkbox" ? (e.target.checked ? 1 : 0) : Number(e.target.value);
    if (Number.isNaN(v)) return;
    comfortable.v[k] = v;
    for (const input of row.querySelectorAll("input:not([type=checkbox])")) if (input !== e.target) input.value = v;
    apply(comfortable);
    changed();
    measure();
  });
  $("#reset").addEventListener("click", () => {
    comfortable.v = { ...COMFORTABLE };
    panel();
    apply(comfortable);
    measure();
  });
  $("#copy").addEventListener("click", () => {
    const done = () => { $("#copy").textContent = "Copied"; setTimeout(() => ($("#copy").textContent = "Copy values"), 1400); };
    const fallback = () => { out.select(); document.execCommand("copy"); done(); };
    if (navigator.clipboard) navigator.clipboard.writeText(out.value).then(done, fallback); else fallback();
  });
  document.addEventListener("click", (e) => {
    const b = e.target.closest(".seg button");
    if (!b) return;
    S[b.parentNode.dataset.k] = b.dataset.v;
    render();
  });
  $("#w").addEventListener("change", (e) => { S.w = String(e.target.value); render(); });
  addEventListener("resize", () => { if (!S.layout) render(); });

  panel();
  render();
  document.fonts.ready.then(measure);
}

// ---------- styles ----------
const css = `
@font-face { font-family: "Archivo"; src: url("${FONTS}Archivo-Regular.ttf") format("truetype"); font-weight: 400; }
@font-face { font-family: "Archivo"; src: url("${FONTS}Archivo-Medium.ttf") format("truetype"); font-weight: 500; }
@font-face { font-family: "Archivo"; src: url("${FONTS}Archivo-SemiBold.ttf") format("truetype"); font-weight: 600; }
@font-face { font-family: "Archivo Expanded"; src: url("${FONTS}ArchivoExpandedTight-ExtraBold.ttf") format("truetype"); font-weight: 800; }
@font-face { font-family: "JetBrains Mono"; src: url("${FONTS}JetBrainsMono-Regular.ttf") format("truetype"); font-weight: 400; }
@font-face { font-family: "JetBrains Mono"; src: url("${FONTS}JetBrainsMono-Medium.ttf") format("truetype"); font-weight: 500; }

:root {
  --font-text: "Archivo", -apple-system, BlinkMacSystemFont, "Segoe UI", system-ui, sans-serif;
  --font-display: "Archivo Expanded", "Archivo", -apple-system, BlinkMacSystemFont, "Segoe UI", system-ui, sans-serif;
  --font-mono: "JetBrains Mono", ui-monospace, Menlo, Consolas, monospace;
  --tl-close: #FF5F57; --tl-min: #FEBC2E; --tl-zoom: #28C840;
}
/* Aegis tokens (tjommie-rs/design/themes/aegis.json) plus the Mac window edge, as in design/macos/aegis. */
[data-theme="light"] {
  color-scheme: light;
  --frame: #E6E6E3; --paper: #F2F2EF; --raised: #FFFFFF; --sunk: #E6E6E3; --panel: #F2F2EF;
  --text: #191A1C; --text-2: #4A4C50; --text-3: #5F6164; --icon: #4A4C50; --icon-muted: #6B6D70;
  --line: #D6D6D1; --accent: #B57A1F; --accent-text: #895709; --accent-tint: #F5E8D2; --marker: #AC711F;
  --primary: #191A1C; --on-primary: #F2F2EF; --hover: #191A1C0D; --highlight: #FFFFFFCC;
  --shadow-card: 0 1px 2px #3C3C3A0F, 0 6px 18px -8px #3C3C3A1F;
  --shadow-raised: 0 10px 28px -6px #3C3C3A24, 0 2px 6px #3C3C3A0F;
  --desk: linear-gradient(160deg, #DBDBD7 0%, #CACAC5 55%, #BABAB4 100%);
  --win-shadow: 0 0 0 0.5px #00000038, 0 28px 80px #00000047, 0 6px 20px #0000001F; --win-hair: transparent;
}
[data-theme="dark"] {
  color-scheme: dark;
  --frame: #141412; --paper: #1D1C1A; --raised: #272724; --sunk: #141412; --panel: #1D1C1A;
  --text: #EEEEEB; --text-2: #C1C1BD; --text-3: #9F9E9A; --icon: #C1C1BD; --icon-muted: #9F9E9A;
  --line: #363533; --accent: #DDA351; --accent-text: #DDA351; --accent-tint: #3B2C17; --marker: #DDA351;
  --primary: #EEEEEB; --on-primary: #141412; --hover: #EEEEEB0F; --highlight: #FFFFFF14;
  --shadow-card: 0 1px 2px #00000052, 0 8px 20px -8px #00000066;
  --shadow-raised: 0 12px 32px -6px #00000080, 0 2px 6px #00000052;
  --desk: linear-gradient(160deg, #2E2E2B 0%, #1F1F1D 55%, #121210 100%);
  --win-shadow: 0 0 0 0.5px #000000CC, 0 28px 80px #0000008C, 0 6px 20px #00000059; --win-hair: #FFFFFF24;
}
* { box-sizing: border-box; margin: 0; padding: 0; }
html { min-height: 100%; background: var(--desk); }
body { color: var(--text); font: 400 13px/18px var(--font-text); -webkit-font-smoothing: antialiased; }
.i, .av { display: block; flex: none; }

/* ---------- page ---------- */
.top { display: flex; align-items: center; flex-wrap: wrap; gap: 12px 18px; padding: 20px 24px 18px; }
.top h1 { font: 800 20px/24px var(--font-display); letter-spacing: -0.02em; margin-right: 4px; }
.top p { flex-basis: 100%; color: var(--text-2); }
.seg { display: inline-flex; padding: 2px; border-radius: 9px; background: var(--sunk); }
.seg button { height: 26px; padding: 0 11px; border: 0; border-radius: 7px; background: none; color: var(--text-2); font: 500 12.5px/1 var(--font-text); cursor: pointer; white-space: nowrap; }
.seg button.on { background: var(--raised); color: var(--text); box-shadow: var(--shadow-card); }
.wl { display: inline-flex; align-items: center; gap: 8px; color: var(--text-2); font-weight: 500; }
.wl input { width: 72px; }
input[type=number] { height: 26px; padding: 0 6px; border: 1px solid var(--line); border-radius: 6px; background: var(--paper); color: var(--text); font: 400 12px/1 var(--font-mono); }
.stage { display: flex; align-items: flex-start; gap: 24px; padding: 0 24px 48px; }
.cols { display: flex; align-items: flex-start; gap: 20px; flex: none; }
.single .col:not(.shown) { position: absolute; left: -100000px; visibility: hidden; }
.col figcaption { display: flex; flex-direction: column; gap: 2px; margin: 0 0 14px 2px; }
.col figcaption b { font: 800 16px/20px var(--font-display); letter-spacing: -0.02em; }
.col figcaption span { font: 400 12px/16px var(--font-mono); color: var(--text-3); }
.col figcaption .hgt { color: var(--text-2); }

.panel { position: sticky; top: 16px; width: 320px; flex: none; max-height: calc(100vh - 32px); overflow: auto; padding: 16px 16px 18px; border-radius: 16px; background: var(--raised); border-top: 1px solid var(--highlight); box-shadow: var(--shadow-raised); }
.ph { display: flex; align-items: center; justify-content: space-between; gap: 8px; }
.ph b { font: 800 15px/20px var(--font-display); letter-spacing: -0.02em; }
.panel .lead { margin-top: 4px; color: var(--text-2); font-size: 12.5px; }
.btn { height: 28px; padding: 0 12px; border: 0; border-radius: 999px; background: var(--sunk); color: var(--text); font: 500 12.5px/1 var(--font-text); cursor: pointer; white-space: nowrap; }
.btn.primary { background: var(--primary); color: var(--on-primary); }
.panel section { margin-top: 14px; }
.panel h4 { font: 500 11.5px/16px var(--font-mono); color: var(--text-3); margin-bottom: 4px; }
.ctl { display: grid; grid-template-columns: 1fr 92px 54px; align-items: center; gap: 2px 8px; padding: 5px 0; border-top: 1px solid var(--line); }
.ctl .lab { font-weight: 500; }
.ctl small { grid-column: 1 / -1; font: 400 11px/15px var(--font-mono); color: var(--text-3); }
.ctl.bool { grid-template-columns: 1fr auto; }
.ctl.changed .lab { color: var(--accent-text); }
.ctl.changed .lab::after { content: " · changed"; font: 400 11px/1 var(--font-mono); }
.ctl input[type=range] { width: 92px; accent-color: var(--accent); }
.ctl input[type=checkbox] { width: 16px; height: 16px; accent-color: var(--accent); justify-self: end; }
.panel textarea { display: block; width: 100%; height: 180px; margin-top: 8px; padding: 8px; border: 1px solid var(--line); border-radius: 8px; background: var(--paper); color: var(--text); font: 400 10.5px/15px var(--font-mono); resize: vertical; white-space: pre; }
.copyrow { display: flex; gap: 8px; margin-top: 8px; }

/* ---------- the Mac window (mac/m1: ui::shell::Chrome::Mac) ---------- */
.win { position: relative; width: var(--W); display: flex; align-items: stretch; overflow: hidden; border-radius: 16px; background: var(--frame); box-shadow: var(--win-shadow); color: var(--text); }
.win::after { content: ""; position: absolute; inset: 0; border-radius: 16px; box-shadow: inset 0 0 0 0.5px var(--win-hair); pointer-events: none; z-index: 3; }
/* Short enough that every column's thread overflows and scrolls, as a real conversation does. */
.scrolled .win { height: 640px; }
/* TRAFFIC_LIGHTS: frame at (20, 24), 14 pt lights at a 23 pt pitch (the owner's macOS). */
.lights { position: absolute; left: 20px; top: 24px; display: flex; gap: 9px; z-index: 2; }
.lights i { width: 14px; height: 14px; border-radius: 50%; background: var(--c); box-shadow: inset 0 0 0 0.5px #00000029; }
.lights i:nth-child(1) { --c: var(--tl-close); } .lights i:nth-child(2) { --c: var(--tl-min); } .lights i:nth-child(3) { --c: var(--tl-zoom); }

/* sidebar: 264 pt, its content from y 64 (sidebar_top), 16 pt sides */
.sb { width: 264px; flex: none; display: flex; flex-direction: column; padding: 64px 16px var(--footPb); }
.wm { padding: 0 8px 0 12px; font: 800 var(--wm-fs)/var(--wm-lh) var(--font-display); letter-spacing: -0.02em; }
.nav { margin-top: 28px; display: flex; flex-direction: column; gap: var(--navGap); }
.nav-row, .rec { flex: none; display: flex; align-items: center; gap: 12px; padding: 0 12px; border-radius: 12px; white-space: nowrap; }
.nav-row { height: var(--navH); font: 500 var(--nav-fs)/var(--nav-lh) var(--font-text); }
.nav-row .i { color: var(--icon); }
.rule { flex: none; height: 1px; margin: var(--divMy) 12px; background: var(--line); }
.sec { padding: 0 12px 6px; font: 500 var(--label-fs)/var(--label-lh) var(--font-mono); color: var(--text-3); }
.recents { display: flex; flex-direction: column; gap: var(--recGap); }
.rec { height: var(--recH); font: 400 var(--ui-fs)/var(--ui-lh) var(--font-text); }
.rec.on { background: var(--raised); box-shadow: var(--shadow-card); font-weight: 600; }
.rec .rn { flex: 1; min-width: 0; overflow: hidden; text-overflow: ellipsis; }
.rec .room { width: 20px; height: 20px; flex: none; display: grid; place-items: center; color: var(--icon); }
.rec .dot { width: 8px; height: 8px; flex: none; border-radius: 50%; background: var(--marker); }
.all { flex: none; align-self: flex-start; display: flex; align-items: center; gap: 4px; height: 32px; padding: 0 12px; font: 400 var(--ui-fs)/var(--ui-lh) var(--font-text); color: var(--text-2); }
/* The foot with lane C's fix (mac/m1-fixes e3782886): on a Mac New agent is the 36 pt dark icon button and the host
   button has no right padding, so the PC's name shows whole where it fits and ends with an ellipsis only when it doesn't. */
.foot { margin-top: auto; display: flex; align-items: center; gap: var(--footGap); padding: var(--footPt) 0 0 4px; }
.host { flex: 1; min-width: 0; display: flex; align-items: center; gap: 10px; padding: 4px 0 4px 4px; }
.face { width: 36px; height: 36px; flex: none; display: grid; place-items: center; border-radius: 50%; background: var(--raised); box-shadow: var(--shadow-card); color: var(--icon); }
.hn { min-width: 0; overflow: hidden; white-space: nowrap; text-overflow: ellipsis; font: 600 var(--ui-fs)/var(--ui-lh) var(--font-text); }
.ib.dark { background: var(--primary); color: var(--on-primary); }

/* the chat pane: 6 pt in from the window edge, 10 pt corners */
.pane { flex: 1; min-width: 0; display: flex; flex-direction: column; overflow: hidden; margin: 6px 6px 6px 0; border-radius: 10px; background: var(--paper); border-top: 1px solid var(--highlight); box-shadow: var(--shadow-card); }
.hdr { flex: none; height: var(--hdrH); display: flex; align-items: center; gap: 12px; padding: 0 var(--hdrPr) 0 24px; border-bottom: var(--hdrLine) solid var(--line); }
.ttl { flex: 1; min-width: 0; display: flex; flex-direction: column; }
.ttl .nm { font: 800 var(--ds-fs)/var(--ds-lh) var(--font-display); letter-spacing: -0.02em; white-space: nowrap; overflow: hidden; text-overflow: ellipsis; }
.ttl .mdl { margin-top: 3px; font: 400 var(--meta-fs)/var(--meta-lh) var(--font-mono); color: var(--text-3); white-space: nowrap; overflow: hidden; text-overflow: ellipsis; }
.ib { width: 36px; height: 36px; flex: none; display: grid; place-items: center; border-radius: 50%; color: var(--icon); }

.thread { flex: none; display: flex; flex-direction: column; }
/* A full window: the list is anchored to the bottom and clips at its top edge, under the header. */
.scrolled .thread { flex: 1; min-height: 0; overflow: hidden; justify-content: flex-end; }
.row { padding: var(--gapSame) var(--side) 0; }
.row.turn { padding-top: var(--gapTurn); }
.hug .row.after-label { padding-top: var(--gapSame); }
.row.first { padding-top: var(--top); }
.row.last { padding-bottom: var(--bottom); }
.stamp { padding: var(--stampPy) 0; text-align: center; font: 400 var(--meta-fs)/var(--meta-lh) var(--font-mono); color: var(--text-3); }
.routine { display: flex; align-items: center; gap: 8px; padding: 4px 0; font: 400 var(--small-fs)/var(--small-lh) var(--font-text); color: var(--text-3); }
.routine .i { color: var(--text); }
.msg { display: flex; flex-direction: column; gap: var(--metaGap); }
.msg.you { align-items: flex-end; }
.meta { display: flex; align-items: center; gap: 8px; font: 400 var(--meta-fs)/var(--meta-lh) var(--font-mono); color: var(--text-3); white-space: nowrap; }
.meta b { font: 600 var(--ui-fs)/var(--ui-lh) var(--font-text); color: var(--text); }
.tools { max-width: 600px; display: flex; flex-direction: column; gap: var(--toolGap); padding: var(--toolPy) 0; }
.tool { height: var(--toolH); display: flex; align-items: center; gap: 10px; font: 400 var(--small-fs)/var(--small-lh) var(--font-text); color: var(--text-2); }
.tool .i:first-child { color: var(--icon-muted); }
.tool .i:last-child { color: var(--text); }
.tool .ts { flex: 1; min-width: 0; overflow: hidden; white-space: nowrap; text-overflow: ellipsis; }
.prose { max-width: 600px; font: 400 var(--bodySize)/var(--bodyLh) var(--font-text); }
.prose > * + * { margin-top: var(--paraGap); }
.prose b { font-weight: 600; }
.prose ul { list-style: none; }
.prose li { position: relative; padding-left: 1.4em; }
.prose li + li { margin-top: var(--listGap); }
.prose li::before { content: "•"; position: absolute; left: 0; width: 0.98em; text-align: right; color: var(--text-2); }
.prose code { padding: 1px 5px; border-radius: 6px; background: var(--sunk); font-family: var(--font-mono); font-size: 0.9em; font-variant-ligatures: none; }
.bubble { max-width: min(var(--bubMax), var(--bubCap)); padding: var(--bubPy) var(--bubPx); border-radius: 20px 20px 6px 20px; background: var(--sunk); font: 400 var(--bodySize)/var(--bodyLh) var(--font-text); }

.cmp { flex: none; padding: var(--cmpPt) var(--cmpPx) var(--cmpPb); }
.card { padding: var(--cardPt) var(--cardPx) var(--cardPb); border-radius: 24px; background: var(--raised); border-top: 1px solid var(--highlight); box-shadow: var(--shadow-raised); }
.field { padding: 6px 6px 0; font: 400 var(--bodySize)/var(--bodyLh) var(--font-text); color: var(--text-3); }
.bar { display: flex; align-items: center; gap: 8px; margin-top: var(--barGap); }
.cb { width: 36px; height: 36px; flex: none; display: grid; place-items: center; border-radius: 50%; background: var(--sunk); color: var(--text); }
.cb.dim { opacity: 0.38; }
.model { height: 36px; display: inline-flex; align-items: center; gap: 8px; padding: 0 14px; border-radius: 999px; background: var(--panel); font: 400 var(--ui-fs)/var(--ui-lh) var(--font-text); color: var(--text-2); white-space: nowrap; }
.model b { font-weight: 500; color: var(--text); }
.sp { flex: 1; }
`;

const seg = (k, opts) => `<div class="seg" data-k="${k}">${opts.map(([v, t]) => `<button type="button" data-v="${v}">${t}</button>`).join("")}</div>`;
const html = `<!doctype html>
<html lang="en" data-theme="dark">
<head>
<meta charset="utf-8">
<meta name="viewport" content="width=device-width, initial-scale=1">
<title>Tjommie 0.7.P0: Mac spacing preview</title>
<style>${css}</style>
</head>
<body>
<svg width="0" height="0" style="position:absolute" aria-hidden="true">${sprite}</svg>
<div class="top">
  <h1>Mac spacing preview</h1>
  ${seg("theme", [["dark", "Dark"], ["light", "Light"]])}
  ${seg("layout", [["side", "Side by side"], ["single", "One at a time"]])}
  <span id="show">${seg("show", [["today", "Today"], ["comfortable", "Comfortable"], ["compact", "Compact"]])}</span>
  ${seg("h", [["fit", "Whole thread"], ["scrolled", "Scrolled, 640 pt window"]])}
  ${seg("pc", [["short", "Short PC name"], ["long", "Long PC name"]])}
  <label class="wl">Window width <input id="w" type="number" min="720" max="1600" step="10"></label>
  <p>Tjommie 0.7.P0, Aegis. 1 CSS px = 1 Mac pt. The same words in every column: only spacing and the Mac type scale differ. Today is mac/m1 30293b99 as it draws on a Mac, with the 0.7.0 sidebar foot fix (mac/m1-fixes e3782886).</p>
</div>
<main class="stage" id="stage">
  <div class="cols" id="cols"></div>
  <aside class="panel">
    <div class="ph"><b>Mac Comfortable</b><button type="button" class="btn" id="reset">Reset to proposed</button></div>
    <p class="lead">Changes show at once in the Comfortable column. Ochre marks a value you changed.</p>
    <div id="ctl"></div>
    <section><h4>Copy values</h4>
      <textarea id="out" readonly spellcheck="false"></textarea>
      <div class="copyrow"><button type="button" class="btn primary" id="copy">Copy values</button></div>
    </section>
  </aside>
</main>
<script>(${app.toString()})();</script>
</body>
</html>
`;
writeFileSync(join(here, "index.html"), html);
console.log(`index.html: ${html.length} bytes`);
