// Builds index.html: Kiln with Liquid Glass controls (0.7.x). The WINDOW stays Kiln's frosted glass (macOS blurs the
// desktop behind it, under the 78 % frame); the CONTROLS get a Liquid Glass look that the app draws itself in GPUI:
// two-stop linear gradients, one border colour, drop and inset box shadows, rounded corners. Nothing here blurs or
// refracts in-window content, because GPUI can't. Every control is drawn from RECIPES, which also prints the recipe and
// contrast tables, so the page and the tables cannot disagree.
// Run from the repo root: node design/macos/liquid/build.mjs
import { readFileSync, writeFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";

const here = dirname(fileURLToPath(import.meta.url));
const design = join(here, "../../../tjommie-rs/design");
const FONTS = "../../../tjommie-rs/design/fonts/";
const K = JSON.parse(readFileSync(join(here, "../glass/kiln-tokens.json"), "utf8"));
const inner = (svg) => svg.replace(/^[\s\S]*?<svg[^>]*>/, "").replace(/<\/svg>\s*$/, "").replace(/#000/g, "currentColor");
const read = (...p) => inner(readFileSync(join(design, "icons", ...p), "utf8"));

const ICONS = ["clock", "globe", "terminal", "workflow", "pause", "sliders-horizontal", "ellipsis", "panel-right", "plus", "at-sign",
  "mic", "arrow-up", "arrow-left", "monitor", "bot", "messages-square", "folder-git-2", "calendar-clock", "settings", "chevron-right",
  "chevron-left", "chevron-down", "search", "palette", "bell", "file", "key-round", "user-round", "chart-column", "smartphone",
  "stethoscope", "info"];
const SHAPES = ["blob", "droplet", "hexagon", "triangle"];
const sprite = [
  ...ICONS.map((n) => `<symbol id="i-${n}" viewBox="0 0 24 24">${read("i/175", `${n}.svg`)}</symbol>`),
  `<symbol id="i-check" viewBox="0 0 24 24">${read("i/220", "check.svg")}</symbol>`,
  ...SHAPES.flatMap((s) => [
    `<symbol id="b-${s}" viewBox="0 0 40 40">${read("bot", s, "body.svg")}</symbol>`,
    `<symbol id="e-${s}" viewBox="0 0 40 40">${read("bot", s, "eyes.svg")}</symbol>`,
  ]),
].join("");

// ---------- the recipes: what GPUI draws, per mode ----------
// fill: [top, bottom] of linear_gradient(180., ...); border: border_1() colour; inset/drop: BoxShadow lists
// [x, y, blur, spread, colour]; hover/pressed: the fill's stops in that state. Kiln's dark glass is tinted with its own
// warm highlight (#FFF0D7), not pure white.
const W = (a) => `rgba(255,255,255,${a})`;
const WARM = (a) => `rgba(255,240,215,${a})`;
const INK = (a) => `rgba(70,50,26,${a})`;
const SH_L = (a) => `rgba(60,44,20,${a})`;
const BLK = (a) => `rgba(0,0,0,${a})`;
const RECIPES = {
  glass: {
    name: "Glass control (round buttons, capsule group, search, composer field)",
    light: { fill: [W(0.7), W(0.44)], border: INK(0.12), inset: [[0, 1, 0, 0, W(0.9)], [0, -1, 0, 0, W(0.3)]],
      drop: [[0, 1, 2, 0, SH_L(0.1)], [0, 4, 12, -4, SH_L(0.16)]], hover: [W(0.84), W(0.58)], pressed: [W(0.48), W(0.32)],
      pressedDrop: [[0, 1, 1, 0, SH_L(0.08)]] },
    dark: { fill: [WARM(0.13), WARM(0.07)], border: WARM(0.1), inset: [[0, 1, 0, 0, WARM(0.26)], [0, -1, 0, 0, WARM(0.08)]],
      drop: [[0, 1, 2, 0, BLK(0.28)], [0, 4, 12, -4, BLK(0.4)]], hover: [WARM(0.18), WARM(0.11)], pressed: [WARM(0.09), WARM(0.05)],
      pressedDrop: [[0, 1, 1, 0, BLK(0.24)]] },
  },
  // Over scrolling content nothing is blurred under the control, so the floating button is denser than the rest.
  float: {
    name: "Floating glass (scroll to newest, over the thread)",
    light: { fill: [W(0.92), W(0.8)], border: INK(0.14), inset: [[0, 1, 0, 0, W(1)], [0, -1, 0, 0, W(0.4)]],
      drop: [[0, 1, 2, 0, SH_L(0.12)], [0, 6, 16, -4, SH_L(0.22)]], hover: [W(0.98), W(0.88)], pressed: [W(0.8), W(0.68)],
      pressedDrop: [[0, 1, 1, 0, SH_L(0.1)]] },
    dark: { fill: ["rgba(66,58,46,0.94)", "rgba(54,47,37,0.94)"], border: WARM(0.12), inset: [[0, 1, 0, 0, WARM(0.24)], [0, -1, 0, 0, WARM(0.06)]],
      drop: [[0, 1, 2, 0, BLK(0.35)], [0, 6, 16, -4, BLK(0.5)]], hover: ["rgba(74,65,52,0.94)", "rgba(61,53,42,0.94)"],
      pressed: ["rgba(56,49,39,0.94)", "rgba(46,40,31,0.94)"], pressedDrop: [[0, 1, 1, 0, BLK(0.3)]] },
  },
  track: {
    name: "Segmented track",
    light: { fill: [INK(0.09), INK(0.05)], border: "transparent", inset: [[0, 1, 2, 0, INK(0.1)], [0, -1, 0, 0, W(0.55)]], drop: [],
      hover: [INK(0.09), INK(0.05)], pressed: [INK(0.09), INK(0.05)], pressedDrop: [] },
    dark: { fill: [WARM(0.1), WARM(0.06)], border: WARM(0.08), inset: [[0, 1, 0, 0, WARM(0.18)], [0, -1, 0, 0, BLK(0.2)]], drop: [],
      hover: [WARM(0.1), WARM(0.06)], pressed: [WARM(0.1), WARM(0.06)], pressedDrop: [] },
  },
  on: {
    name: "Selected segment (the light pill)",
    light: { fill: ["#FFFFFF", "#FAF6EE"], border: INK(0.1), inset: [[0, 1, 0, 0, W(1)]], drop: [[0, 1, 2, 0, SH_L(0.12)], [0, 2, 6, -1, SH_L(0.14)]],
      hover: ["#FFFFFF", "#FAF6EE"], pressed: ["#F6F1E8", "#F0EADF"], pressedDrop: [[0, 1, 1, 0, SH_L(0.1)]] },
    dark: { fill: ["#EFE8DC", "#DED5C6"], border: "transparent", inset: [[0, 1, 0, 0, W(0.6)]], drop: [[0, 1, 2, 0, BLK(0.35)], [0, 2, 6, -1, BLK(0.3)]],
      hover: ["#EFE8DC", "#DED5C6"], pressed: ["#E2DACD", "#D2C9B9"], pressedDrop: [[0, 1, 1, 0, BLK(0.3)]] },
  },
  chip: {
    name: "Model chip inside the composer field",
    light: { fill: [INK(0.07), INK(0.07)], border: "transparent", inset: [], drop: [], hover: [INK(0.11), INK(0.11)], pressed: [INK(0.14), INK(0.14)], pressedDrop: [] },
    dark: { fill: [BLK(0.22), BLK(0.22)], border: "transparent", inset: [], drop: [], hover: [BLK(0.3), BLK(0.3)], pressed: [BLK(0.36), BLK(0.36)], pressedDrop: [] },
  },
  accent: {
    name: "Round filled button, ochre (accent.base)",
    light: { fill: ["#BD8226", "#A9711A"], border: "rgba(90,55,8,0.3)", inset: [[0, 1, 0, 0, W(0.35)]], drop: [[0, 1, 2, 0, "rgba(120,70,10,0.25)"], [0, 4, 10, -3, "rgba(120,70,10,0.35)"]],
      // Hover deepens: a lighter ochre would take the white glyph under 3:1.
      hover: ["#B47A20", "#A06A16"], pressed: ["#A26C18", "#956314"], pressedDrop: [[0, 1, 1, 0, "rgba(120,70,10,0.25)"]] },
    dark: { fill: ["#E5B062", "#D49A46"], border: "rgba(255,240,215,0.2)", inset: [[0, 1, 0, 0, W(0.45)]], drop: [[0, 1, 2, 0, BLK(0.35)], [0, 4, 10, -3, BLK(0.45)]],
      hover: ["#EAB86C", "#DAA24F"], pressed: ["#D39C4C", "#C38B3B"], pressedDrop: [[0, 1, 1, 0, BLK(0.3)]] },
  },
  ink: {
    name: "Round filled button, ink (action.primary)",
    light: { fill: ["#2A2B2E", "#141517"], border: "transparent", inset: [[0, 1, 0, 0, W(0.18)]], drop: [[0, 1, 2, 0, SH_L(0.2)], [0, 4, 10, -3, SH_L(0.3)]],
      hover: ["#36373B", "#1E1F22"], pressed: ["#141517", "#0C0D0E"], pressedDrop: [[0, 1, 1, 0, SH_L(0.2)]] },
    dark: { fill: ["#FBF7F0", "#E8E1D5"], border: "transparent", inset: [[0, 1, 0, 0, W(0.8)]], drop: [[0, 1, 2, 0, BLK(0.35)], [0, 4, 10, -3, BLK(0.45)]],
      hover: ["#FFFFFF", "#EFE9DE"], pressed: ["#E6DFD2", "#D6CEC0"], pressedDrop: [[0, 1, 1, 0, BLK(0.3)]] },
  },
};
// What sits on each recipe: [role, colour role per mode], for the table and the contrast checks.
const CONTENT = {
  glass: "icons icon.base (18 pt); text text.primary; placeholder text.tertiary",
  float: "icon icon.base (18 pt)",
  track: "labels text.secondary (button type 13/16)",
  on: "label text.primary in light, on.primary in dark",
  chip: "text.secondary + model in text.primary 500",
  accent: "glyph on.accent: white in light, #141412 in dark",
  ink: "glyph on.primary",
};
const SIZES = {
  glass: "36 pt (toolbar, back, search); 40 pt in the composer; capsule radius = height / 2",
  float: "36 pt circle",
  track: "36 pt high (3 pt padding, 2 pt between pills), radius 18",
  on: "30 pt high, 14 pt sides, radius 15",
  chip: "28 pt high, 10 pt sides, radius 14",
  accent: "36 pt circle (sidebar, Agents); 40 pt in the composer",
  ink: "as ochre",
};

// ---------- contrast: Kiln's own method (design/macos/glass/build.mjs worstOn) ----------
const parse = (c) => {
  if (c === "transparent") return [0, 0, 0, 0];
  const m = c.match(/rgba?\(([^)]+)\)/);
  if (m) { const [r, g, b, a = 1] = m[1].split(",").map(Number); return [r / 255, g / 255, b / 255, a]; }
  const h = c.replace("#", "");
  const v = [0, 2, 4, 6].map((i) => (h.length > i ? parseInt(h.slice(i, i + 2), 16) / 255 : 1));
  return v;
};
const blend = (fill, under) => { const [r, g, b, a] = parse(fill); return [r, g, b].map((c, i) => a * c + (1 - a) * under[i]); };
const lin = (c) => (c <= 0.04045 ? c / 12.92 : ((c + 0.055) / 1.055) ** 2.4);
const lum = (rgb) => 0.2126 * lin(rgb[0]) + 0.7152 * lin(rgb[1]) + 0.0722 * lin(rgb[2]);
const ratio = (a, b) => { const [x, y] = [lum(a), lum(b)].sort((p, q) => q - p); return (x + 0.05) / (y + 0.05); };
const token = (mode, path) => path.split(".").reduce((o, k) => o[k], K.color[mode]);
// A layer is a token path or "<recipe>.<fill|hover|pressed>", whose two gradient stops are both tried.
const stops = (mode, layer) => {
  const [name, part] = layer.split(".");
  if (RECIPES[name]) return RECIPES[name][mode][part];
  return [token(mode, layer)];
};
const worst = (mode, text, layers) => {
  let min = Infinity;
  const walk = (i, under) => {
    if (i === layers.length) { min = Math.min(min, ratio(parse(text).slice(0, 3), under)); return; }
    for (const s of stops(mode, layers[i])) walk(i + 1, blend(s, under));
  };
  for (const backdrop of [[0, 0, 0], [1, 1, 1]]) walk(0, backdrop);
  return min;
};
const T = (mode, role) => token(mode, role);
const ON_PANE = ["surface.frame", "surface.paper"];
const CHECKS = [
  ["Header capsule icons", "icon.base", [...ON_PANE, "glass.fill"], 3],
  ["Header capsule icons, hovered", "icon.base", [...ON_PANE, "glass.hover"], 3],
  ["Header capsule icons, pressed", "icon.base", [...ON_PANE, "glass.pressed"], 3],
  ["Round glass buttons: back, +", "icon.base", [...ON_PANE, "glass.fill"], 3],
  ["Search capsule: placeholder", "text.tertiary", [...ON_PANE, "glass.fill"], 4.5],
  ["Search capsule: magnifier", "icon.muted", [...ON_PANE, "glass.fill"], 3],
  ["Composer field: your text", "text.primary", [...ON_PANE, "glass.fill"], 4.5],
  ["Composer field: placeholder", "text.tertiary", [...ON_PANE, "glass.fill"], 4.5],
  ["Composer field: @", "icon.base", [...ON_PANE, "glass.fill"], 3],
  ["Model chip in the field", "text.secondary", [...ON_PANE, "glass.fill", "chip.fill"], 4.5],
  ["Scroll to newest, over the thread", "icon.base", [...ON_PANE, "float.fill"], 3],
  ["Segments: selected label", { light: "text.primary", dark: "on.primary" }, [...ON_PANE, "surface.raised", "track.fill", "on.fill"], 4.5],
  ["Segments: other labels", "text.secondary", [...ON_PANE, "surface.raised", "track.fill"], 4.5],
  ["Sidebar foot glass: PC name beside it", "text.primary", ["surface.frame"], 4.5],
  ["Round ochre button: glyph", "on.accent", ["accent.fill"], 3],
  ["Round ochre button: glyph, hovered", "on.accent", ["accent.hover"], 3],
  ["Round ink button: glyph", "on.primary", ["ink.fill"], 3],
];
const results = CHECKS.map(([label, role, layers, min]) => {
  const r = Object.fromEntries(["light", "dark"].map((m) => {
    const name = typeof role === "string" ? role : role[m];
    return [m, { role: name, value: worst(m, T(m, name), layers) }];
  }));
  return { label, layers, min, ...r };
});

// ---------- CSS from the recipes ----------
const shadowCss = (list, inset = false) => list.map(([x, y, b, s, c]) => `${inset ? "inset " : ""}${x}px ${y}px ${b}px ${s}px ${c}`);
const grad = ([a, b]) => `linear-gradient(180deg, ${a}, ${b})`;
const recipeVars = (mode) => Object.entries(RECIPES).map(([k, r]) => {
  const v = r[mode];
  const shadow = [...shadowCss(v.inset, true), ...shadowCss(v.drop)].join(", ") || "none";
  const pressed = [...shadowCss(v.inset, true), ...shadowCss(v.pressedDrop)].join(", ") || "none";
  return `--${k}-fill: ${grad(v.fill)}; --${k}-hover: ${grad(v.hover)}; --${k}-pressed: ${grad(v.pressed)}; --${k}-border: ${v.border}; --${k}-shadow: ${shadow}; --${k}-shadow-pressed: ${pressed};`;
}).join("\n  ");
const tokenVars = (mode) => {
  const c = K.color[mode], s = (t) => t;
  return [
    `--frame: ${c.surface.frame}; --paper: ${c.surface.paper}; --raised: ${c.surface.raised}; --sunk: ${c.surface.sunk}; --panel: ${c.surface.panel};`,
    `--text: ${c.text.primary}; --text-2: ${c.text.secondary}; --text-3: ${c.text.tertiary}; --icon: ${c.icon.base}; --icon-muted: ${c.icon.muted};`,
    `--line: ${c.line.base}; --line-soft: ${c.line.soft}; --accent: ${c.accent.base}; --accent-text: ${c.accent.text}; --marker: ${c.accent.marker};`,
    `--primary: ${c.action.primary}; --on-primary: ${c.on.primary}; --on-accent: ${c.on.accent}; --hover: ${c.state.hover};`,
    `--highlight: ${c.overlay.highlight}; --focus: ${c.state.focus}; --selection: ${c.glass.selection}; --edge: ${c.glass.edge};`,
    // The thread's top fade ends in the paper's own colour, opaque, then clear.
    `--paper-solid: ${s(c.surface.paper.slice(0, 7))};`,
  ].join("\n  ");
};

// ---------- the page's markup ----------
const I = (n, s = 16, sw = 1.75) => `<svg class="i" width="${s}" height="${s}" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="${sw}" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><use href="#i-${n}"/></svg>`;
const BOTS = { Scout: ["blob", "#159187"], Quill: ["droplet", "#8252D7"], Atlas: ["triangle", "#2E944E"], Forge: ["hexagon", "#3C75E5"] };
const av = (n, s) => `<svg class="av" width="${s}" height="${s}" viewBox="0 0 40 40" role="img" aria-label="${n}"><use href="#b-${BOTS[n][0]}" style="color:${BOTS[n][1]}"/><use href="#e-${BOTS[n][0]}" style="color:#fff"/></svg>`;
const lights = (cls = "") => `<div class="lights ${cls}" aria-hidden="true"><i></i><i></i><i></i></div>`;

const NAV = [["bot", "Agents"], ["messages-square", "Rooms"], ["folder-git-2", "Projects"], ["calendar-clock", "Routines"], ["settings", "Settings"]];
const RECENTS = [["Scout", "on"], ["Quill"], ["Atlas", "", "dot"], ["Forge"], ["Everyone", "", "", "room"], ["Orders app", "", "", "room"]];
const sidebar = (liquid) => `<aside class="sb">
    <div class="wm">Tjommie</div>
    <nav class="nav">${NAV.map(([i, t]) => `<div class="nav-row">${I(i, 20)}<span>${t}</span></div>`).join("")}</nav>
    <div class="rule"></div>
    <div class="sec">Recents</div>
    <div class="recents">${RECENTS.map(([n, on, dot, room]) => `<div class="rec ${on || ""}">${room ? `<span class="room">${I("messages-square", 16)}</span>` : av(n, 20)}<span class="rn">${n}</span>${dot ? '<i class="dot"></i>' : ""}</div>`).join("")}</div>
    <div class="all">View all ${I("chevron-right", 15)}</div>
    <div class="foot"><div class="host"><span class="face">${I("monitor", 16)}</span><span class="hn">Studio PC</span></div>
      ${liquid ? `<span class="lq round fill" title="New agent">${I("plus", 18, 2)}</span>` : `<span class="ib dark" title="New agent">${I("plus", 20)}</span>`}</div>
  </aside>`;

const tools = (rows) => `<div class="tools">${rows.map(([i, t]) => `<div class="tool">${I(i, 16)}<span class="ts">${t}</span>${I("check", 14, 2.2)}</div>`).join("")}</div>`;
// Your messages: Today's bubble under a "You" line, or (optional) the time inside the bubble and a tail on the first.
// The time sits on the last line when it fits: an invisible spacer as wide as the time ends the text (in GPUI, a run
// of non-breaking spaces), and the time is pinned to the bubble's bottom right.
const inside = (text, time, first) => `<div class="msg you inside"><div class="bubble${first ? " first" : ""}">${text}<i class="tsp"></i><span class="tin">${time}</span>${first ? '<i class="tail"></i>' : ""}</div></div>`;
const yours = (time, texts) => `<div class="row turn"><div class="msg you plain"><div class="meta"><b>You</b>${time}</div><div class="bubble">${texts[0]}</div></div>${inside(texts[0], time, true)}</div>
    ${texts.slice(1).map((t) => `<div class="row"><div class="msg you plain"><div class="bubble">${t}</div></div>${inside(t, time, false)}</div>`).join("")}`;
const THREAD = `
    <div class="row turn"><div class="stamp">Yesterday 4:40 PM</div></div>
    ${yours("4:40 PM", ["Can you watch the release branch overnight and tell me what changed?"])}
    <div class="row turn"><div class="msg"><div class="meta">${av("Scout", 20)}<b>Scout</b>4:41 PM</div><div class="prose"><p>Yes. I'll check the pull requests and the status page every morning at 9 and post a digest here.</p></div></div></div>
    <div class="row turn"><div class="stamp">Today 9:05 AM</div></div>
    <div class="row turn"><div class="routine">${I("clock", 14)}Routine: Morning digest</div></div>
    <div class="row turn after-label"><div class="msg"><div class="meta">${av("Scout", 20)}<b>Scout</b>9:05 AM</div>${tools([["globe", "Browse github.com/example/orders-app/pulls"], ["globe", "Browse status.example.com"], ["terminal", "cd orders-app &amp;&amp; git log --oneline -5"], ["workflow", "Request review from Forge"]])}</div></div>
    <div class="row"><div class="msg"><div class="prose"><p>Three pull requests changed overnight, and the status page shows no incidents.</p>
      <p><b>Two need your review</b> before the release branch is cut at noon:</p>
      <ul><li><b>Orders export</b> adds a <code>--since</code> flag to the CSV export; tests pass on Windows and macOS.</li>
      <li><b>Checkout retry</b> wraps <code>submit_order()</code> in one retry after a timeout.</li>
      <li><b>Docs</b> fixes a typo in <code>README.md</code>.</li></ul></div></div></div>
    ${yours("9:12 AM", ["Thanks. Merge the docs fix.", "Hold the checkout retry until Forge has reviewed the timeout handling, then merge it today."])}
    <div class="row turn last"><div class="msg"><div class="meta">${av("Scout", 20)}<b>Scout</b>9:13 AM</div>${tools([["terminal", "gh pr merge 212 --squash"]])}<div class="prose"><p>Merged the docs fix. The checkout retry stays open until Forge has looked at it.</p></div></div></div>`;

const ACTIONS = ["pause", "sliders-horizontal", "ellipsis", "panel-right"];
const composerToday = `<div class="cmp"><div class="card"><div class="field">Message Scout</div><div class="bar"><span class="cb">${I("plus", 20)}</span><span class="cb">${I("at-sign", 20)}</span><span class="model">Claude <b>Sonnet (latest)</b></span><span class="sp"></span><span class="cb">${I("mic", 20)}</span><span class="cb dim">${I("arrow-up", 20)}</span></div></div></div>`;
// WhatsApp's row: a round glass +, one long glass field (@ and the model chip inside, at its right end), and one round
// filled button that is the mic while the field is empty and Send once you type.
const fieldLiquid = (text = "") => `<div class="lq field">${text ? `<span class="typed">${text}</span>` : '<span class="ph">Message Scout</span>'}<span class="ghost" title="Mention">${I("at-sign", 18)}</span><span class="chip">Sonnet (latest)${I("chevron-down", 14)}</span></div>`;
const composerLiquid = `<div class="lcmp"><span class="lq round lg" title="Attach">${I("plus", 20)}</span>${fieldLiquid()}<span class="lq round fill lg" title="Dictate">${I("mic", 20)}</span></div>`;
const chat = (liquid) => `<section class="pane chat">
    <header class="hdr">${av("Scout", 40)}<div class="ttl"><div class="nm">Scout</div><div class="mdl">Claude · Sonnet (latest)</div></div>
      ${liquid ? `<div class="lq cap">${ACTIONS.map((n) => `<span class="slot">${I(n, 18)}</span>`).join("")}</div>` : ACTIONS.map((n) => `<span class="ib">${I(n, 20)}</span>`).join("")}</header>
    <div class="thread${liquid ? " fade" : ""}"><div class="rows">${THREAD}</div>
      ${liquid ? `<span class="lq round float newest" title="Scroll to the newest message">${I("chevron-down", 18)}</span>` : ""}</div>
    ${liquid ? composerLiquid : composerToday}
  </section>`;
const mainWindow = (liquid) => `<div class="win main${liquid ? " liquid" : ""}">${lights()}${sidebar(liquid)}${chat(liquid)}</div>`;

// Settings > Appearance (mac/kiln-glass): Theme cards stay; every other row is a segmented choice.
const seg = (liquid, labels, on) => liquid
  ? `<div class="lq track">${labels.map((l, i) => `<span class="opt${i === on ? " on" : ""}">${l}</span>`).join("")}</div>`
  : `<div class="seg">${labels.map((l, i) => `<span class="opt${i === on ? " on" : ""}">${l}</span>`).join("")}</div>`;
const SECTIONS = [["sliders-horizontal", "General"], ["palette", "Appearance"], ["bell", "Notifications"], ["file", "Files"], ["mic", "Voice"],
  ["key-round", "Logins"], ["bot", "Agents"], ["user-round", "Accounts"], ["chart-column", "Usage"], ["smartphone", "Devices"],
  ["stethoscope", "Diagnostics"], ["info", "About"]];
const picture = (skin) => `<div class="pic ${skin}"><i class="p-sb"><b></b><b></b><b></b></i><i class="p-pane"><b></b><b class="s"></b><b class="c"></b></i></div>`;
const row = (title, note, control) => `<div class="srow"><div class="sl"><b>${title}</b>${note ? `<small>${note}</small>` : ""}</div>${control}</div>`;
const settingsWindow = (liquid) => `<div class="win set">${lights("nozoom")}
  <aside class="sb ssb"><div class="srows">${SECTIONS.map(([i, t]) => `<div class="rec${t === "Appearance" ? " on" : ""}">${I(i, 16)}<span class="rn">${t}</span></div>`).join("")}</div></aside>
  <section class="pane"><div class="stb">Appearance</div>
    <div class="sbody"><p class="lede">Saved on this device. Switching PCs keeps your appearance choices.</p>
      <div class="scard">
        <div class="srow col"><div class="sl"><b>Theme</b><small>Kiln blurs the desktop behind the window and warms it. Aegis stays solid.</small></div>
          <div class="themes"><div class="theme">${picture("aegis")}<b>Aegis</b><small>Solid stone and paper.</small></div><div class="theme on">${picture("kiln")}<b>Kiln</b><small>Frosted glass, warmed.</small></div></div></div>
        ${row("Light and dark", "", seg(liquid, ["Dark", "Light", "System"], 2))}
        ${row("Text size", "System follows your device's default text size.", seg(liquid, ["System", "Large", "Larger"], 0))}
        ${row("Spacing", "Compact brings cards and rows closer together.", seg(liquid, ["Comfortable", "Compact"], 0))}
        ${row("Glass", "Frosted blurs the desktop; Liquid glass is Apple's material.", seg(liquid, ["Frosted", "Liquid glass"], 0))}
      </div></div></section></div>`;

// The Agents page header (agents/mod.rs) and an agent's settings header (bots/mod.rs), as window crops.
const FILTERS = ["All", "Working", "Waiting", "Paused"];
const agentsHeader = (liquid) => `<div class="win crop agents"><section class="pane"><div class="ah">
    <div class="ah-title"><div class="big">Agents</div><div class="sum">4 agents: 2 working, 1 waiting for you</div></div>
    <div class="ah-tools">${seg(liquid, FILTERS, 0)}${liquid
      ? `<span class="lq round fill" title="New agent">${I("plus", 18, 2)}</span>`
      : `<span class="cb" title="Search agents">${I("search", 20)}</span><span class="pill">${I("plus", 18)}New agent</span>`}</div></div>
    ${liquid ? `<div class="lq search">${I("search", 16)}<span>Search agents</span></div>` : ""}
    <div class="cards">${["Scout", "Quill", "Atlas", "Forge"].map((n) => `<div class="acard">${av(n, 28)}<b>${n}</b></div>`).join("")}</div></section></div>`;
const botHeader = (liquid) => `<div class="win crop bot"><section class="pane"><div class="bh">
    ${liquid ? `<span class="lq round" title="Back">${I("chevron-left", 18, 2)}</span>` : `<span class="link">${I("arrow-left", 16)}Back</span>`}
    <div class="bh-mid"><span class="${liquid ? "lq bchip" : "bchip"}">${av("Scout", 24)}<b>Scout</b><small>Idle</small></span></div><span class="bh-end"></span></div></section></div>`;

// The control sheet: every Liquid control in each state, on the chat pane's paper.
const STATES = [["", "Rest"], ["is-hover", "Hover"], ["is-pressed", "Pressed"], ["is-focus", "Keyboard focus"], ["is-disabled", "Disabled"]];
const SHEET = [
  ["Round glass (back, +)", (s) => `<span class="lq round ${s}">${I("chevron-left", 18, 2)}</span>`],
  // A slot hovers, presses and takes focus on its own; the whole group is disabled together.
  ["Capsule group (header actions)", (s) => {
    const whole = s === "is-disabled" ? s : "";
    return `<div class="lq cap ${whole}">${ACTIONS.map((n, i) => `<span class="slot${i === 1 && s && !whole ? ` ${s}` : ""}">${I(n, 18)}</span>`).join("")}</div>`;
  }],
  ["Search capsule", (s) => `<div class="lq search ${s}">${I("search", 16)}<span>Search agents</span></div>`],
  ["Segmented (track + light pill)", (s) => `<div class="lq track"><span class="opt on">Comfortable</span><span class="opt ${s}">Compact</span></div>`],
  ["Composer field (typing)", (s) => `<div class="lq field wide ${s}">${s === "is-disabled" ? '<span class="ph">Message Scout</span>' : '<span class="typed">Merge it after review</span>'}<span class="ghost">${I("at-sign", 18)}</span><span class="chip">Sonnet${I("chevron-down", 14)}</span></div>`],
  ["Round filled: Send (field has text)", (s) => `<span class="lq round fill lg ${s}">${I("arrow-up", 20, 2)}</span>`],
  ["Scroll to newest (floating)", (s) => `<span class="lq round float ${s}">${I("chevron-down", 18)}</span>`],
];
// Two tables (rest, hover, pressed; focus, disabled) that sit side by side when the window is wide and stack when not.
const stateTable = (states) => `<table class="states"><tr><th></th>${states.map(([, l]) => `<th>${l}</th>`).join("")}</tr>
  ${SHEET.map(([name, draw]) => `<tr><td class="cn">${name}</td>${states.map(([s]) => `<td>${draw(s)}</td>`).join("")}</tr>`).join("")}</table>`;
const sheet = `<div class="win crop sheet"><section class="pane">${stateTable(STATES.slice(0, 3))}${stateTable(STATES.slice(3))}</section></div>`;

// ---------- recipe and contrast tables ----------
const sh = (list, inset) => (list.length ? list.map(([x, y, b, s, c]) => `${inset ? "inset " : ""}${x} ${y} ${b} ${s} ${c}`).join("<br>") : "none");
const recipeTable = (mode) => `<table class="recipes"><tr><th>Recipe</th><th>Size, radius</th><th>Fill: linear_gradient(180°, top, bottom)</th><th>border_1()</th><th>Inset shadows (x y blur spread colour)</th><th>Drop shadows</th><th>On it</th><th>Hover fill</th><th>Pressed fill and shadow</th></tr>
  ${Object.entries(RECIPES).map(([k, r]) => { const v = r[mode]; return `<tr><td><b>${r.name}</b></td><td>${SIZES[k]}</td><td>${v.fill.join("<br>")}</td><td>${v.border}</td><td>${sh(v.inset, true)}</td><td>${sh(v.drop)}</td><td>${CONTENT[k]}</td><td>${v.hover.join("<br>")}</td><td>${v.pressed.join("<br>")}<br>${sh(v.pressedDrop)}</td></tr>`; }).join("")}</table>`;
const pass = (v, min) => `<td class="${v >= min ? "ok" : "bad"}">${v.toFixed(2)}</td>`;
const contrastTable = `<table class="recipes contrast"><tr><th>What</th><th>Colour role (light / dark)</th><th>On (bottom first, over the wallpaper)</th><th>Light, worst</th><th>Dark, worst</th><th>Needs</th></tr>
  ${results.map((r) => `<tr><td>${r.label}</td><td>${r.light.role === r.dark.role ? r.light.role : `${r.light.role} / ${r.dark.role}`}</td><td>${r.layers.join(" → ")}</td>${pass(r.light.value, r.min)}${pass(r.dark.value, r.min)}<td>${r.min}:1</td></tr>`).join("")}</table>`;

const LIMITS = [
  ["Refraction and lensing", "Apple's Liquid Glass bends and magnifies what lies under a control. GPUI can't sample what it has already drawn, so the app's glass never refracts.", "Header capsule, composer, segments, sidebar foot: no loss. They sit on flat paper, the card or the frame, where refraction would show nothing. Scroll to newest: it floats over text, so it gets the denser Floating recipe to stay legible over sharp text."],
  ["Blur of in-window content", "No backdrop blur inside the window. A header can't be translucent over the thread the way WhatsApp's is.", "The header stays on the pane's paper with its hairline, and the thread fades out over its top 20 pt (a two-stop gradient of the paper, opaque to clear) instead of running under the header."],
  ["The desktop behind the window", "macOS blurs it (WindowBackgroundAppearance::Blurred under the 78 % frame). That is the frost, and it is real.", "Controls on the frame (the sidebar foot) show the frost through their fill, so they read as glass."],
  ["Gradient rims", "GPUI borders take one colour, so a rim can't run light at the top and dim at the bottom.", "Done with two inset shadows instead: a 1 pt light line inside the top edge and a fainter one inside the bottom, on a uniform 1 pt border."],
  ["Moving highlights", "Liquid Glass catches the light as the pointer moves, and glass shapes merge and split as they come close.", "Highlights are static. Hover and press change the fill's two stops, and press keeps Tjommie's spring scale (press_motion). Shapes don't merge."],
  ["Adaptive tint", "Apple's glass turns lighter or darker with what lies behind it.", "The controls follow the app's mode (Light, Dark, System) only."],
  ["The optional bubble tail and time", "Kiln's bubble fill is translucent, so a tail that overlapped the bubble would draw a darker seam. GPUI has no inline spacer element in text.", "The tail is its own small path (paint_path, or an SVG in the bubble's colour) that only touches the bubble's edge. The time keeps its place on the last line through a run of non-breaking spaces as wide as the time, with the time pinned to the bubble's bottom right."],
];
const limits = `<table class="recipes limits"><tr><th>Apple's Liquid Glass does</th><th>What GPUI can't do</th><th>What this design does, and whether it matters</th></tr>${LIMITS.map(([a, b, c]) => `<tr><td><b>${a}</b></td><td>${b}</td><td>${c}</td></tr>`).join("")}</table>`;
const GPUI_SNIPPET = `div()
    .size(r(36.))
    .rounded_full()
    .bg(linear_gradient(180., linear_color_stop(top, 0.), linear_color_stop(bottom, 1.)))
    .border_1()
    .border_color(border)
    .shadow(vec![
        BoxShadow { inset: true, offset: point(px(0.), px(1.)), blur_radius: px(0.), spread_radius: px(0.), color: top_rim },
        BoxShadow { inset: true, offset: point(px(0.), px(-1.)), blur_radius: px(0.), spread_radius: px(0.), color: bottom_rim },
        BoxShadow { inset: false, offset: point(px(0.), px(1.)), blur_radius: px(2.), spread_radius: px(0.), color: near },
        BoxShadow { inset: false, offset: point(px(0.), px(4.)), blur_radius: px(12.), spread_radius: px(-4.), color: far },
    ])
    .hover(|style| style.bg(linear_gradient(180., hover_top, hover_bottom)))
    .active(|style| style.bg(linear_gradient(180., pressed_top, pressed_bottom)))`;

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
/* Kiln (design/macos/glass/kiln-tokens.json = kiln.json on mac/kiln) and the Liquid recipes (RECIPES in build.mjs). */
[data-theme="light"] {
  color-scheme: light;
  ${tokenVars("light")}
  ${recipeVars("light")}
  --on-text: ${K.color.light.text.primary};
  --shadow-card: 0 1px 2px #3C3C3A0F, 0 6px 18px -8px #3C3C3A1F;
  --shadow-raised: 0 10px 28px -6px #3C3C3A24, 0 2px 6px #3C3C3A0F;
  --page: #ECE6DB; --rule: #D9D1C2; --win-hair: transparent;
  --win-shadow: 0 0 0 .5px rgba(0,0,0,.35), 0 36px 90px rgba(0,0,0,.30), 0 12px 30px rgba(0,0,0,.16);
  --desk: radial-gradient(42% 60% at 12% 18%,#8EC5D1 0,transparent 70%),radial-gradient(40% 55% at 88% 12%,#F0B48C 0,transparent 70%),radial-gradient(45% 60% at 78% 92%,#A99BDA 0,transparent 70%),radial-gradient(35% 45% at 22% 88%,#EBD9A6 0,transparent 70%),linear-gradient(155deg,#D9E2E6,#ECE3D9);
  --s1: #F3A45F; --s2: linear-gradient(90deg,#4FA3B5,#7C6BD0 55%,#E07A8C); --s3: #5BB08A; --s4: #F6D36B;
}
[data-theme="dark"] {
  color-scheme: dark;
  ${tokenVars("dark")}
  ${recipeVars("dark")}
  --on-text: ${K.color.dark.on.primary};
  --shadow-card: 0 1px 2px #00000052, 0 8px 20px -8px #00000066;
  --shadow-raised: 0 12px 32px -6px #00000080, 0 2px 6px #00000052;
  --page: #14110C; --rule: #2E281F; --win-hair: rgba(255,255,255,.14);
  --win-shadow: 0 0 0 .5px rgba(0,0,0,.8), 0 36px 90px rgba(0,0,0,.55), 0 12px 30px rgba(0,0,0,.35);
  --desk: radial-gradient(42% 60% at 12% 18%,#1C5566 0,transparent 70%),radial-gradient(40% 55% at 88% 12%,#7A3B22 0,transparent 70%),radial-gradient(45% 60% at 78% 92%,#3F2E77 0,transparent 70%),radial-gradient(35% 45% at 22% 88%,#5A4A1E 0,transparent 70%),linear-gradient(155deg,#0D1318,#16121A);
  --s1: #B35A2A; --s2: linear-gradient(90deg,#1E6F80,#4A3C9A 55%,#93405A); --s3: #2E7357; --s4: #A88A2E;
}
* { box-sizing: border-box; margin: 0; padding: 0; }
html { background: var(--page); }
body { color: var(--text); font: 400 13px/18px var(--font-text); -webkit-font-smoothing: antialiased; }
.i, .av { display: block; flex: none; }

/* ---------- page ---------- */
.top { display: flex; align-items: center; flex-wrap: wrap; gap: 12px 18px; padding: 22px 32px 6px; }
.top h1 { font: 800 22px/26px var(--font-display); letter-spacing: -0.02em; margin-right: 6px; }
.top p { flex-basis: 100%; color: var(--text-2); max-width: 1400px; }
.toggle { display: inline-flex; padding: 2px; border-radius: 9px; background: var(--sunk); }
.toggle button { height: 26px; padding: 0 11px; border: 0; border-radius: 7px; background: none; color: var(--text-2); font: 500 12.5px/1 var(--font-text); cursor: pointer; white-space: nowrap; }
.toggle button.on { background: var(--raised); color: var(--text); box-shadow: var(--shadow-card); }
.sec { padding: 26px 32px 8px; }
.sec h2 { font: 800 18px/22px var(--font-display); letter-spacing: -0.02em; margin-bottom: 6px; }
.sec > p { color: var(--text-2); max-width: 1400px; margin-bottom: 14px; }
.desk { position: relative; overflow: hidden; display: flex; flex-wrap: wrap; align-items: flex-start; gap: 36px 40px; padding: 36px 40px 40px; border-radius: 16px; background: var(--desk); }
.desk > .s { position: absolute; display: block; }
.desk > .s1 { width: 520px; aspect-ratio: 1; border-radius: 50%; left: -120px; top: -180px; background: var(--s1); }
.desk > .s2 { width: 130%; height: 140px; left: -10%; top: 46%; transform: rotate(-9deg); background: var(--s2); }
.desk > .s3 { width: 380px; aspect-ratio: 1; border-radius: 50%; right: -90px; bottom: -150px; border: 56px solid var(--s3); }
.desk > .s4 { width: 220px; aspect-ratio: 1; border-radius: 50%; left: 47%; top: -60px; background: var(--s4); }
figure { position: relative; z-index: 1; }
figcaption { width: fit-content; display: flex; flex-direction: column; margin: 0 0 12px; padding: 6px 12px 7px; border-radius: 10px; background: rgba(20,16,10,.62); font: 800 15px/20px var(--font-display); letter-spacing: -0.02em; color: #FFF; }
figcaption span { font: 500 11.5px/16px var(--font-mono); letter-spacing: 0; }
.notes { list-style: none; display: grid; grid-template-columns: repeat(auto-fill, minmax(420px, 1fr)); gap: 10px 28px; margin: 16px 0 4px; max-width: 2400px; }
.notes li { position: relative; padding-left: 16px; color: var(--text-2); }
.notes li::before { content: ""; position: absolute; left: 0; top: 8px; width: 7px; height: 2px; background: var(--accent); }
.notes b { color: var(--text); font-weight: 600; }
.opt-tag { display: inline-block; margin-left: 6px; padding: 1px 7px; border-radius: 999px; background: var(--sunk); font: 500 10.5px/16px var(--font-mono); color: var(--text-2); vertical-align: 1px; }
pre.code { margin: 6px 0 16px; padding: 14px 16px; border-radius: 12px; background: var(--raised); box-shadow: var(--shadow-card); font: 400 12px/18px var(--font-mono); overflow-x: auto; }
table.recipes { border-collapse: collapse; width: 100%; max-width: 2600px; margin: 6px 0 18px; font: 400 11.5px/16px var(--font-mono); }
table.recipes th { text-align: left; font: 600 12px/16px var(--font-text); color: var(--text-2); padding: 6px 10px 6px 0; border-bottom: 1px solid var(--rule); vertical-align: bottom; }
table.recipes td { padding: 7px 10px 7px 0; border-bottom: 1px solid var(--rule); vertical-align: top; }
table.recipes td:first-child { font-family: var(--font-text); font-size: 12.5px; min-width: 190px; }
table.recipes.limits td { font: 400 13px/19px var(--font-text); }
table.recipes td.ok { color: var(--text); font-weight: 500; }
table.recipes td.bad { color: #C0392B; font-weight: 600; }
h3.mode { font: 600 14px/18px var(--font-text); margin-top: 8px; }

/* ---------- the Kiln window: macOS blurs the desktop behind it (the frost); the app paints the 78 % frame ---------- */
.win { position: relative; display: flex; align-items: stretch; overflow: hidden; border-radius: 16px; background: var(--frame); box-shadow: var(--win-shadow); color: var(--text); backdrop-filter: blur(44px); -webkit-backdrop-filter: blur(44px); }
.win::after { content: ""; position: absolute; inset: 0; border-radius: 16px; box-shadow: inset 0 0 0 .5px var(--win-hair); pointer-events: none; z-index: 9; }
.win.main { width: 1180px; height: 760px; }
.lights { position: absolute; left: 20px; top: 24px; display: flex; gap: 9px; z-index: 4; }
.lights i { width: 14px; height: 14px; border-radius: 50%; background: var(--c); box-shadow: inset 0 0 0 .5px rgba(0,0,0,.16); }
.lights i:nth-child(1) { --c: var(--tl-close); } .lights i:nth-child(2) { --c: var(--tl-min); } .lights i:nth-child(3) { --c: var(--tl-zoom); }
.lights.nozoom i:nth-child(3) { background: transparent; box-shadow: inset 0 0 0 1px var(--line-soft); }

/* sidebar, Mac Comfortable (0.7.P0): 264 pt, content from y 64 */
.sb { width: 264px; flex: none; display: flex; flex-direction: column; padding: 64px 16px 16px; }
.wm { padding: 0 8px 0 12px; font: 800 22px/24px var(--font-display); letter-spacing: -0.02em; }
.nav { margin-top: 28px; display: flex; flex-direction: column; gap: 4px; }
.nav-row, .rec { flex: none; display: flex; align-items: center; gap: 12px; padding: 0 12px; border-radius: 12px; white-space: nowrap; }
.nav-row { height: 40px; font: 500 13.5px/18px var(--font-text); }
.nav-row .i, .rec .i { color: var(--icon); }
.rule { flex: none; height: 1px; margin: 18px 12px; background: var(--line); }
.sb .sec { padding: 0 12px 6px; font: 500 11.5px/16px var(--font-mono); color: var(--text-2); }
.recents { display: flex; flex-direction: column; gap: 3px; }
.rec { height: 38px; font: 400 13px/18px var(--font-text); }
.rec.on { background: var(--raised); box-shadow: var(--shadow-card); font-weight: 600; }
.rec .rn { flex: 1; min-width: 0; overflow: hidden; text-overflow: ellipsis; }
.rec .room { width: 20px; height: 20px; flex: none; display: grid; place-items: center; }
.rec .dot { width: 8px; height: 8px; flex: none; border-radius: 50%; background: var(--marker); }
.all { flex: none; align-self: flex-start; display: flex; align-items: center; gap: 4px; height: 32px; padding: 0 12px; font: 400 13px/18px var(--font-text); color: var(--text-2); }
.foot { margin-top: auto; display: flex; align-items: center; gap: 10px; padding: 14px 0 0 4px; }
.host { flex: 1; min-width: 0; display: flex; align-items: center; gap: 10px; padding: 4px 0 4px 4px; }
.face { width: 36px; height: 36px; flex: none; display: grid; place-items: center; border-radius: 50%; background: var(--raised); box-shadow: var(--shadow-card); color: var(--icon); }
.hn { min-width: 0; overflow: hidden; white-space: nowrap; text-overflow: ellipsis; font: 600 13px/18px var(--font-text); }

/* the chat pane: paper over the frame, 6 pt in, 10 pt corners */
.pane { flex: 1; min-width: 0; position: relative; display: flex; flex-direction: column; overflow: hidden; margin: 6px 6px 6px 0; border-radius: 10px; background: var(--paper); border-top: 1px solid var(--edge); box-shadow: var(--shadow-card); }
.hdr { flex: none; height: 52px; display: flex; align-items: center; gap: 12px; padding: 0 18px 0 24px; border-bottom: 1px solid var(--line); }
.ttl { flex: 1; min-width: 0; display: flex; flex-direction: column; }
.ttl .nm { font: 800 16px/18px var(--font-display); letter-spacing: -0.02em; }
.ttl .mdl { margin-top: 3px; font: 400 11.5px/16px var(--font-mono); color: var(--text-3); }
.thread { flex: 1; min-height: 0; position: relative; overflow: hidden; display: flex; flex-direction: column; justify-content: flex-end; }
/* Both windows are scrolled up the same 150 pt, so the newest message is out of view. */
.thread .rows { transform: translateY(150px); }
.thread.fade::before { content: ""; position: absolute; left: 0; right: 0; top: 0; height: 20px; z-index: 2; pointer-events: none; background: linear-gradient(180deg, var(--paper), transparent); }
.row { padding: 12px 32px 0; }
.row.turn { padding-top: 22px; }
.row.after-label { padding-top: 12px; }
.row.last { padding-bottom: 20px; }
.stamp { padding: 12px 0; text-align: center; font: 400 11.5px/16px var(--font-mono); color: var(--text-3); }
.routine { display: flex; align-items: center; gap: 8px; padding: 4px 0; font: 400 12.5px/18px var(--font-text); color: var(--text-3); }
.msg { display: flex; flex-direction: column; gap: 8px; }
.msg.you { align-items: flex-end; }
.meta { display: flex; align-items: center; gap: 8px; font: 400 11.5px/16px var(--font-mono); color: var(--text-3); white-space: nowrap; }
.meta b { font: 600 13px/18px var(--font-text); color: var(--text); }
.tools { max-width: 600px; display: flex; flex-direction: column; gap: 4px; padding: 4px 0; }
.tool { height: 32px; display: flex; align-items: center; gap: 10px; font: 400 12.5px/18px var(--font-text); color: var(--text-2); }
.tool .i:first-child { color: var(--icon-muted); }
.tool .ts { flex: 1; min-width: 0; overflow: hidden; white-space: nowrap; text-overflow: ellipsis; }
.prose { max-width: 600px; font: 400 14px/22px var(--font-text); }
.prose > * + * { margin-top: 14px; }
.prose b { font-weight: 600; }
.prose ul { list-style: none; }
.prose li { position: relative; padding-left: 1.4em; }
.prose li + li { margin-top: 6px; }
.prose li::before { content: "•"; position: absolute; left: 0; width: .98em; text-align: right; color: var(--text-2); }
.prose code { padding: 1px 5px; border-radius: 6px; background: var(--sunk); font-family: var(--font-mono); font-size: .9em; font-variant-ligatures: none; }
.bubble { max-width: min(76%, 520px); padding: 12px 18px; border-radius: 20px 20px 6px 20px; background: var(--sunk); font: 400 14px/22px var(--font-text); }
/* Optional: the time inside the bubble, a tail on the first of a run (the tail only touches the bubble's edge). */
.msg.you.inside { display: none; }
[data-bubbles="inside"] .liquid .msg.you.plain { display: none; }
[data-bubbles="inside"] .liquid .msg.you.inside { display: flex; }
.inside .bubble { position: relative; border-radius: 20px; }
.inside .bubble.first { border-top-right-radius: 4px; }
.tsp { display: inline-block; width: 64px; height: 1px; }
.tin { position: absolute; right: 18px; bottom: 15px; font: 400 11px/16px var(--font-mono); color: var(--text-3); }
.tail { position: absolute; top: 0; right: -8px; width: 8px; height: 12px; background: var(--sunk); clip-path: polygon(0 0, 100% 0, 0 100%); }

/* ---------- Today's Kiln controls (mac/kiln d6f0fd2c) ---------- */
.ib { width: 36px; height: 36px; flex: none; display: grid; place-items: center; border-radius: 50%; color: var(--icon); }
.ib.dark { background: var(--primary); color: var(--on-primary); }
.cmp { flex: none; padding: 6px 24px 16px; }
.card { padding: 14px 16px; border-radius: 24px; background: var(--raised); border-top: 1px solid var(--highlight); box-shadow: var(--shadow-raised); }
.field { padding: 6px 6px 0; font: 400 14px/22px var(--font-text); color: var(--text-3); }
.bar { display: flex; align-items: center; gap: 8px; margin-top: 10px; }
.cb { width: 36px; height: 36px; flex: none; display: grid; place-items: center; border-radius: 50%; background: var(--sunk); color: var(--text); }
.cb.dim { opacity: .38; }
.model { height: 36px; display: inline-flex; align-items: center; gap: 8px; padding: 0 14px; border-radius: 999px; background: var(--panel); font: 400 13px/18px var(--font-text); color: var(--text-2); white-space: nowrap; }
.model b { font-weight: 500; color: var(--text); }
.sp { flex: 1; }
.seg { display: inline-flex; align-items: center; gap: 2px; padding: 3px; border-radius: 999px; background: var(--sunk); }
.seg .opt { height: 30px; display: inline-flex; align-items: center; padding: 0 14px; border-radius: 999px; font: 500 13px/16px var(--font-text); color: var(--text-2); white-space: nowrap; }
.seg .opt.on { background: var(--raised); box-shadow: var(--shadow-card); color: var(--text); }
.pill { height: 32px; display: inline-flex; align-items: center; gap: 8px; padding: 0 16px; border-radius: 999px; background: var(--primary); color: var(--on-primary); font: 500 13px/16px var(--font-text); white-space: nowrap; }
.link { display: inline-flex; align-items: center; gap: 6px; padding-bottom: 1px; border-bottom: 1px solid var(--line-soft); font: 500 13px/16px var(--font-text); color: var(--text-2); }
.bchip { height: 40px; display: inline-flex; align-items: center; gap: 8px; padding: 0 14px; border-radius: 999px; background: var(--sunk); font: 600 13px/18px var(--font-text); }
.bchip small { font: 400 11.5px/16px var(--font-mono); color: var(--text-3); }

/* ---------- Liquid controls: only gradients, one border colour, inset and drop shadows, radii ---------- */
.lq { background: var(--glass-fill); border: 1px solid var(--glass-border); box-shadow: var(--glass-shadow); color: var(--icon); }
.lq.round { width: 36px; height: 36px; flex: none; display: grid; place-items: center; border-radius: 50%; }
.lq.round.lg { width: 40px; height: 40px; }
.lq.round:hover, .lq.round.is-hover, .lq.search.is-hover { background: var(--glass-hover); }
.lq.round.is-pressed, .lq.search.is-pressed { background: var(--glass-pressed); box-shadow: var(--glass-shadow-pressed); transform: scale(.97); }
.lq.is-focus, .lq .is-focus { outline: 2px solid var(--focus); outline-offset: 2px; }
.lq.is-disabled, .lq .is-disabled { opacity: .38; }
.lq.float { background: var(--float-fill); border-color: var(--float-border); box-shadow: var(--float-shadow); }
.lq.float.is-hover, .lq.float:hover { background: var(--float-hover); }
.lq.float.is-pressed { background: var(--float-pressed); box-shadow: var(--float-shadow-pressed); }
.lq.fill { background: var(--accent-fill); border-color: var(--accent-border); box-shadow: var(--accent-shadow); color: var(--on-accent); }
.lq.fill.is-hover, .lq.fill:hover { background: var(--accent-hover); }
.lq.fill.is-pressed { background: var(--accent-pressed); box-shadow: var(--accent-shadow-pressed); }
[data-accent="ink"] .lq.fill { background: var(--ink-fill); border-color: var(--ink-border); box-shadow: var(--ink-shadow); color: var(--on-primary); }
[data-accent="ink"] .lq.fill.is-hover, [data-accent="ink"] .lq.fill:hover { background: var(--ink-hover); }
[data-accent="ink"] .lq.fill.is-pressed { background: var(--ink-pressed); box-shadow: var(--ink-shadow-pressed); }
.lq.cap { height: 36px; flex: none; display: inline-flex; align-items: center; border-radius: 18px; }
.lq.cap .slot { width: 36px; height: 34px; display: grid; place-items: center; border-radius: 17px; }
.lq.cap .slot:hover, .lq.cap .slot.is-hover { background: var(--hover); }
.lq.cap .slot.is-pressed { background: var(--hover); box-shadow: inset 0 0 0 100px var(--hover); }
.lq.cap .slot.is-focus { outline-offset: -2px; }
.lq.search { height: 36px; display: flex; align-items: center; gap: 8px; padding: 0 14px 0 12px; border-radius: 18px; color: var(--icon-muted); }
.lq.search span { font: 400 13px/18px var(--font-text); color: var(--text-3); }
.lq.field { flex: 1; min-width: 0; min-height: 40px; display: flex; align-items: center; gap: 4px; padding: 0 5px 0 16px; border-radius: 20px; }
.lq.field.wide { width: 250px; flex: none; }
.lq.field .ph, .lq.field .typed { flex: 1; min-width: 0; font: 400 14px/22px var(--font-text); white-space: nowrap; overflow: hidden; text-overflow: ellipsis; }
.lq.field .ph { color: var(--text-3); }
.lq.field .typed { color: var(--text); }
.lq.field .ghost { width: 28px; height: 28px; flex: none; display: grid; place-items: center; border-radius: 50%; color: var(--icon); }
.lq.field .chip { height: 28px; flex: none; display: inline-flex; align-items: center; gap: 3px; padding: 0 8px 0 10px; border-radius: 14px; background: var(--chip-fill); font: 500 12.5px/16px var(--font-text); color: var(--text); white-space: nowrap; }
.lq.field .chip .i { color: var(--icon-muted); }
.lq.track { height: 36px; flex: none; display: inline-flex; align-items: center; gap: 2px; padding: 2px; border-radius: 18px; background: var(--track-fill); border: 1px solid var(--track-border); box-shadow: var(--track-shadow); }
.lq.track .opt { height: 30px; display: inline-flex; align-items: center; padding: 0 14px; border-radius: 15px; border: 1px solid transparent; font: 500 13px/16px var(--font-text); color: var(--text-2); white-space: nowrap; }
.lq.track .opt.is-hover { background: var(--hover); }
.lq.track .opt.is-pressed { background: var(--hover); box-shadow: inset 0 0 0 100px var(--hover); }
.lq.track .opt.on { background: var(--on-fill); border-color: var(--on-border); box-shadow: var(--on-shadow); color: var(--on-text); }
.lq.bchip { height: 40px; display: inline-flex; align-items: center; gap: 8px; padding: 0 16px 0 10px; border-radius: 20px; font: 600 13px/18px var(--font-text); color: var(--text); }
.lq.bchip small { font: 400 11.5px/16px var(--font-mono); color: var(--text-3); }
.lcmp { flex: none; display: flex; align-items: flex-end; gap: 8px; padding: 6px 24px 16px; }
.newest { position: absolute; right: 32px; bottom: 14px; z-index: 3; }

/* ---------- settings window ---------- */
.win.set { width: 760px; height: 600px; }
.ssb { width: 196px; padding: 62px 10px 16px; }
.srows { display: flex; flex-direction: column; gap: 1px; }
.srows .rec { height: 30px; gap: 10px; font-size: 13px; }
.win.set .pane { margin-left: 0; }
.stb { flex: none; height: 52px; display: flex; align-items: center; padding: 0 24px; border-bottom: 1px solid var(--line); font: 800 16px/18px var(--font-display); letter-spacing: -0.02em; }
.sbody { padding: 14px 22px 22px; overflow: hidden; }
.lede { color: var(--text-2); font-size: 12.5px; margin: 0 4px 12px; }
.scard { padding: 0 16px; border-radius: 16px; background: var(--raised); box-shadow: var(--shadow-card); }
.srow { display: flex; align-items: center; gap: 16px; min-height: 60px; padding: 12px 0; }
.srow + .srow { border-top: 1px solid var(--line); }
.srow.col { flex-direction: column; align-items: stretch; gap: 10px; }
.sl { flex: 1; min-width: 0; display: flex; flex-direction: column; gap: 2px; }
.sl b { font: 600 13px/18px var(--font-text); }
.sl small { font: 400 12.5px/18px var(--font-text); color: var(--text-2); }
.themes { display: grid; grid-template-columns: 1fr 1fr; gap: 12px; }
.theme { display: flex; flex-direction: column; gap: 2px; padding: 8px 8px 10px; border-radius: 14px; background: var(--paper); box-shadow: var(--shadow-card); }
.theme.on { box-shadow: 0 0 0 2px var(--focus), var(--shadow-card); }
.theme b { margin: 8px 4px 0; font: 600 13px/18px var(--font-text); }
.theme small { margin: 0 4px; font: 400 12px/16px var(--font-text); color: var(--text-2); }
.pic { height: 74px; display: flex; gap: 5px; padding: 6px; border-radius: 8px; }
.pic i { display: flex; flex-direction: column; gap: 5px; border-radius: 5px; }
.pic b { display: block; height: 4px; border-radius: 2px; }
.p-sb { width: 30%; padding: 10px 3px 0; }
.p-pane { flex: 1; padding: 8px; justify-content: flex-end; }
.pic.aegis { background: #E6E6E3; } .pic.aegis .p-sb b { background: #C4C4BF; } .pic.aegis .p-pane { background: #F2F2EF; } .pic.aegis .p-pane b { background: #D6D6D1; width: 70%; }
.pic.kiln { background: linear-gradient(135deg, #DCCBA8, #A7B0B6); } .pic.kiln .p-sb b { background: #FFFFFF73; } .pic.kiln .p-pane { background: #FFFFFF59; } .pic.kiln .p-pane b { background: #FFFFFF99; width: 70%; }
.p-pane b.s { width: 46%; align-self: flex-end; } .p-pane b.c { width: 100% !important; height: 14px; border-radius: 5px; }

/* ---------- window crops: the Agents header, an agent's settings header, the control sheet ---------- */
.win.crop .pane { margin: 6px; }
.win.agents { width: 900px; }
.ah { display: flex; align-items: flex-end; gap: 16px; padding: 26px 32px 0; }
.ah-title { flex: 1; min-width: 0; }
.ah .big { font: 800 30px/30px var(--font-display); letter-spacing: -0.02em; }
.ah .sum { margin-top: 10px; font: 400 13px/18px var(--font-text); color: var(--text-2); }
.ah-tools { display: flex; align-items: center; gap: 8px; }
.win.agents .lq.search { margin: 16px 32px 0; }
.cards { display: grid; grid-template-columns: repeat(4, 1fr); gap: 16px; padding: 20px 32px 26px; }
.acard { display: flex; align-items: center; gap: 10px; height: 58px; padding: 0 14px; border-radius: 16px; background: var(--raised); box-shadow: var(--shadow-card); font: 600 13px/18px var(--font-text); }
.win.bot { width: 900px; }
.bh { height: 72px; display: flex; align-items: center; gap: 16px; padding: 8px 40px 0; }
.bh-mid { flex: 1; display: flex; justify-content: center; }
.bh-end { width: 36px; }
.win.sheet { max-width: 100%; }
.win.sheet .pane { flex-direction: row; flex-wrap: wrap; align-items: flex-start; }
table.states { border-collapse: separate; border-spacing: 0; margin: 10px 14px 16px; }
table.states th { font: 500 11.5px/16px var(--font-mono); color: var(--text-3); text-align: left; padding: 10px 18px 8px 0; }
table.states td { padding: 12px 18px 12px 0; vertical-align: middle; }
table.states td.cn { font: 600 12.5px/18px var(--font-text); width: 210px; }
`;

// ---------- the page ----------
const tog = (k, opts) => `<div class="toggle" data-k="${k}">${opts.map(([v, t]) => `<button type="button" data-v="${v}">${t}</button>`).join("")}</div>`;
const desk = (content) => `<div class="desk"><i class="s s1"></i><i class="s s2"></i><i class="s s3"></i><i class="s s4"></i>${content}</div>`;
const fig = (title, sub, content) => `<figure><figcaption>${title}<span>${sub}</span></figcaption>${content}</figure>`;
const TODAY = "Today: Kiln's controls";
const LIQUID = "Liquid: drawn by GPUI";
const html = `<!doctype html>
<html lang="en" data-theme="light" data-accent="ochre" data-bubbles="today">
<head>
<meta charset="utf-8">
<meta name="viewport" content="width=device-width, initial-scale=1">
<title>Tjommie 0.7.x: Kiln with Liquid Glass controls</title>
<style>${css}</style>
</head>
<body>
<svg width="0" height="0" style="position:absolute" aria-hidden="true">${sprite}</svg>
<div class="top">
  <h1>Kiln with Liquid Glass controls</h1>
  ${tog("theme", [["light", "Light"], ["dark", "Dark"]])}
  ${tog("accent", [["ochre", "Filled buttons: ochre"], ["ink", "Filled buttons: ink"]])}
  ${tog("bubbles", [["today", "Your messages: as today"], ["inside", "Time inside the bubble (optional)"]])}
  <p>The window stays Kiln's frosted glass: macOS blurs the desktop behind it, under the 78 % frame. The controls take Liquid Glass's look, drawn by the app in GPUI from two-stop gradients, one border colour, inset and drop shadows and round corners; nothing in the window is blurred or refracted. 1 CSS px = 1 Mac pt. Mac Comfortable spacing (0.7.P0) in every window; Today is mac/kiln d6f0fd2c.</p>
</div>
<section class="sec"><h2>1. The chat window</h2>
  <p>Both threads are scrolled up 150 pt, so the newest reply is out of view.</p>
  ${desk(fig(TODAY, "mac/kiln: Plain header icons, the composer card", mainWindow(false)) + fig(LIQUID, "WhatsApp's pattern in Tjommie's materials", mainWindow(true)))}
  <ul class="notes">
    <li><b>Header actions</b> become one glass capsule: Pause, Agent settings, More, Panel, 36 pt slots. The avatar and the name stay.</li>
    <li><b>Composer</b>: a round glass + (attach), one glass field with @ and the model chip inside at its right end, and one round filled button. It is the mic while the field is empty, Send once you type and Stop while the agent works, so today's separate mic and Send merge (a behaviour change).</li>
    <li><b>Scroll to newest</b>: a round glass button at the thread's bottom right, shown only when you have scrolled up. It floats over text, so it uses the denser Floating recipe.</li>
    <li><b>The header over the thread</b>: GPUI can't blur what scrolls under a header, so the header stays on the pane's paper with its hairline, and the thread fades out over its top 20 pt instead.</li>
    <li><b>New agent</b> in the sidebar foot becomes the round filled +. <b>Ochre or ink</b>: everywhere else in Tjommie ochre means "needs you" (the dot, the warmed frame, the hint). Filled ochre buttons would use it for actions too. The toggle at the top shows ink, Tjommie's primary, which keeps that meaning; I recommend ink unless the owner wants WhatsApp's coloured button.</li>
    <li><b>Your messages</b><span class="opt-tag">optional, for the owner to judge</span>: the toggle at the top puts the time inside the bubble (no "You" line) and a small tail on the first of a run.</li>
  </ul>
</section>
<section class="sec"><h2>2. Lists: the Agents page and an agent's settings</h2>
  <p>WhatsApp's list header in Tjommie's places: round buttons at the top, a full-width search capsule under the title.</p>
  ${desk(fig(TODAY, "agents/mod.rs: filter, search icon, New agent pill", agentsHeader(false)) + fig(LIQUID, "round filled +, Liquid segments, a search capsule", agentsHeader(true)) + fig(TODAY, "bots/mod.rs: the Back link", botHeader(false)) + fig(LIQUID, "a round glass Back; the agent chip in glass", botHeader(true)))}
</section>
<section class="sec"><h2>3. Settings: Appearance</h2>
  <p>The theme cards stay. Every other row is a segmented choice: Liquid pill segments on a glass track, the chosen one a light pill.</p>
  ${desk(fig(TODAY, "fields.rs RadioGroup, Look::Segmented", settingsWindow(false)) + fig(LIQUID, "glass track, light pill", settingsWindow(true)))}
</section>
<section class="sec"><h2>4. Every Liquid control, every state</h2>
  <p>On the chat pane's paper. Hover and press change the fill's two stops; press also keeps Tjommie's spring scale (shown here at 97 %). Keyboard focus is Tjommie's ring, 2 pt ink with a 2 pt gap. Disabled is 38 % opacity, as today.</p>
  ${desk(sheet)}
</section>
<section class="sec"><h2>5. Recipes</h2>
  <p>Each recipe in GPUI: the values below go into this shape (colours as written; shadows as x, y, blur, spread, colour).</p>
  <pre class="code">${GPUI_SNIPPET}</pre>
  <h3 class="mode">Light</h3>${recipeTable("light")}
  <h3 class="mode">Dark</h3>${recipeTable("dark")}
</section>
<section class="sec"><h2>6. Contrast</h2>
  <p>WCAG 2, Kiln's method: every fill blended in sRGB, bottom first, over a pure black and a pure white wallpaper (every blurred wallpaper lies between them); both stops of each gradient tried; the worst result shown. Text needs 4.5:1, icons 3:1.</p>
  ${contrastTable}
</section>
<section class="sec"><h2>7. What GPUI can't draw</h2>${limits}</section>
<script>
(() => {
  const root = document.documentElement;
  const keys = ["theme", "accent", "bubbles"];
  for (const [k, v] of new URLSearchParams(location.hash.slice(1))) if (keys.includes(k)) root.dataset[k] = v;
  const sync = () => {
    for (const b of document.querySelectorAll(".toggle button")) b.classList.toggle("on", root.dataset[b.parentNode.dataset.k] === b.dataset.v);
    history.replaceState(null, "", "#" + new URLSearchParams(Object.fromEntries(keys.map((k) => [k, root.dataset[k]]))));
  };
  document.addEventListener("click", (e) => {
    const b = e.target.closest(".toggle button");
    if (!b) return;
    root.dataset[b.parentNode.dataset.k] = b.dataset.v;
    sync();
  });
  sync();
})();
</script>
</body>
</html>
`;
writeFileSync(join(here, "index.html"), html);
console.log(`index.html: ${html.length} bytes`);
for (const r of results) console.log(`${r.label.padEnd(42)} ${r.light.role.padEnd(15)} light ${r.light.value.toFixed(2).padStart(5)}  dark ${r.dark.value.toFixed(2).padStart(5)}  (${r.dark.role}, needs ${r.min})${r.light.value < r.min || r.dark.value < r.min ? "  FAIL" : ""}`);
