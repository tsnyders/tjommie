// Builds index.html: Aegis on macOS, light and dark. Static output, no JavaScript in the page.
// Run from the repo root: node design/macos/aegis/build.mjs
// Icons and bot shapes are read from tjommie-rs/design/icons, so the page always draws the shipped artwork.
import { readFileSync, writeFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";

const here = dirname(fileURLToPath(import.meta.url));
const design = join(here, "../../../tjommie-rs/design");
const FONTS = "../../../tjommie-rs/design/fonts/";
const inner = (svg) => svg.replace(/^[\s\S]*?<svg[^>]*>/, "").replace(/<\/svg>\s*$/, "").replace(/#000/g, "currentColor");

// ---------- artwork ----------
const ICONS = ["bot", "messages-square", "folder-git-2", "calendar-clock", "settings", "search", "plus", "at-sign", "mic", "arrow-up",
  "pause", "sliders-horizontal", "panel-right", "ellipsis", "globe", "arrow-left", "arrow-right", "rotate-cw", "lock", "key-round", "x",
  "check", "file", "terminal", "palette", "bell", "smartphone", "monitor", "chevron-right", "square", "maximize-2", "user-round", "wifi",
  "battery-full", "loader-circle", "chart-column", "stethoscope", "info"];
const SHAPES = ["blob", "droplet", "hexagon", "triangle"];
const EYE_CY = {};
const defs = [
  ...ICONS.map((n) => `<symbol id="i-${n}" viewBox="0 0 24 24">${inner(readFileSync(join(design, "icons/i/175", `${n}.svg`), "utf8"))}</symbol>`),
  ...SHAPES.flatMap((s) => {
    const eyes = inner(readFileSync(join(design, "icons/bot", s, "eyes.svg"), "utf8"));
    const ys = eyes.match(/d="([^"]+)"/)[1].match(/[\d.]+/g).map(Number).filter((_, i) => i % 2);
    EYE_CY[s] = (Math.min(...ys) + Math.max(...ys)) / 2;
    return [
      `<symbol id="b-${s}" viewBox="0 0 40 40">${inner(readFileSync(join(design, "icons/bot", s, "body.svg"), "utf8"))}</symbol>`,
      `<symbol id="e-${s}" viewBox="0 0 40 40">${eyes}</symbol>`,
    ];
  }),
].join("");

const SHIELD = "M20 3 C25.5 3 31 4.6 34.6 6.6 C35.5 7.1 36 8 36 9 V19.5 C36 28.2 29.4 34.4 21.3 37.2 C20.5 37.5 19.5 37.5 18.7 37.2 C10.6 34.4 4 28.2 4 19.5 V9 C4 8 4.5 7.1 5.4 6.6 C9 4.6 14.5 3 20 3 Z";
const BOTS = {
  Quill: { shape: "droplet", color: "var(--bot-purple)" },
  Atlas: { shape: "triangle", color: "var(--bot-green)" },
  Scout: { shape: "blob", color: "var(--bot-teal)" },
  Forge: { shape: "hexagon", color: "var(--bot-blue)" },
};

const I = (n, s = 16, cls = "") =>
  `<svg class="i ${cls}" width="${s}" height="${s}" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.75" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><use href="#i-${n}"/></svg>`;

// Static eye poses (the motion system animates between them): working narrows and looks along, waiting looks up.
function av(name, size, pose = "idle") {
  const { shape, color } = BOTS[name];
  const cy = EYE_CY[shape];
  const squash = (s, dx = 0) => `translate(${dx} ${(cy * (1 - s)).toFixed(2)}) scale(1 ${s})`;
  const t = { idle: "", working: squash(0.55, 1.5), waiting: "translate(0 -2.5)" }[pose];
  return `<svg class="av" width="${size}" height="${size}" viewBox="0 0 40 40" role="img" aria-label="${name}"><use href="#b-${shape}" style="color:${color}"/><g style="color:#fff" transform="${t}"><use href="#e-${shape}"/></g></svg>`;
}
const mark = (s, cls = "") =>
  `<svg class="mark ${cls}" width="${s}" height="${s}" viewBox="0 0 40 40" aria-hidden="true"><path d="${SHIELD}" fill="none" stroke="currentColor" stroke-width="3.2"/><path d="M17 15 L16 21 M24.5 15 L23.5 21" stroke="currentColor" stroke-width="3.2" stroke-linecap="round"/></svg>`;

const lights = (cls = "") => `<div class="lights ${cls}" aria-hidden="true"><i></i><i></i><i></i></div>`;
const ib = (n, cls = "") => `<span class="ib ${cls}">${I(n, 17)}</span>`;

// ---------- main window ----------
const RECENTS = [["Quill", "bot"], ["Atlas", "bot"], ["Scout", "bot"], ["Forge", "bot"], ["Everyone", "room"], ["Orders app", "room"]];

function sidebar(selected, poses) {
  const nav = [["bot", "Agents"], ["messages-square", "Rooms"], ["folder-git-2", "Projects"], ["calendar-clock", "Routines"]]
    .map(([i, t]) => `<div class="row">${I(i)}<span>${t}</span></div>`).join("");
  const recents = RECENTS.map(([n, k]) =>
    `<div class="row${n === selected ? " on" : ""}">${k === "bot" ? av(n, 20, poses[n]) : I("messages-square")}<span>${n}</span>${n === "Atlas" ? '<span class="state"><i class="dot"></i></span>' : ""}</div>`).join("");
  return `<aside class="sb">
  ${lights()}
  <span class="ib sb-toggle">${I("panel-right", 17, "flip")}</span>
  <div class="brand"><span class="wordmark">Tjommie</span>${ib("search")}</div>
  <nav class="nav">${nav}</nav>
  <div class="sec">Recents</div>
  <div class="recents">${recents}</div>
  <div class="view-all">View all ${I("chevron-right", 14)}</div>
  <div class="sb-foot">
    <div class="host"><span class="me">${I("monitor", 15)}</span><span class="lines"><b>This Mac</b><small>Local</small></span></div>
    <span class="ib gear" title="Settings ⌘,">${I("settings", 17)}</span>
    <span class="btn primary">${I("plus", 15)}New agent</span>
  </div>
</aside>`;
}

function composer(bot, { hint = "", busy = false } = {}) {
  return `<div class="composer">
    ${hint ? `<div class="hint"><i class="dot"></i>${hint}</div>` : ""}
    <div class="field">Message ${bot}</div>
    <div class="controls">
      <span class="cb">${I("plus")}</span><span class="cb">${I("at-sign")}</span>
      <span class="model">Claude <b>Sonnet (latest)</b></span>
      <span class="cb push">${I("mic")}</span>
      ${busy ? `<span class="cb primary" title="Stop ⌘.">${I("square", 14)}</span>` : `<span class="cb primary dim">${I("arrow-up")}</span>`}
    </div>
  </div>`;
}

const quillChat = `<section class="pane chat">
  <div class="tb">${av("Quill", 28, "working")}<div class="ttl"><span class="name">Quill</span><span class="meta">Claude · Sonnet (latest)</span></div>
    <div class="acts">${ib("pause")}${ib("sliders-horizontal")}${ib("ellipsis")}${ib("panel-right", "on")}</div></div>
  <div class="thread"><div class="col">
    <div class="divider">Today 10:41</div>
    <div class="you"><div class="who"><b>You</b>10:41</div><div class="bubble">Open the Orders page and tell me what it lists.</div></div>
    <div class="turn"><div class="who">${av("Quill", 20)}<b>Quill</b>10:41</div>
      <div class="tool">${I("globe")}<span>browser_navigate</span><span class="obj">127.0.0.1:59749</span><span class="res">${I("check", 14)}</span></div>
      <p class="prose">The Orders page is open. It lists three orders: 1041 for Harbour Books, 1042 for Lantern Cafe and 1043 for North Pier Tackle, $404.75 in all.</p></div>
    <div class="you"><div class="who"><b>You</b>10:42</div><div class="bubble">Which customer placed the largest order?</div></div>
    <div class="turn"><div class="who">${av("Quill", 20, "working")}<b>Quill</b>10:42</div>
      <div class="tool">${I("loader-circle")}<span>Reading the page</span><span class="obj">Example Orders</span><span class="res">live</span></div></div>
  </div></div>
  ${composer("Quill", { busy: true })}
</section>`;

const browserPane = `<section class="pane browser">
  <div class="tb"><span class="seg"><span>Details</span><span class="on">Browser</span></span>
    <div class="acts">${ib("maximize-2")}${ib("settings")}${ib("x")}</div></div>
  <div class="tabs"><span class="tab on">${I("globe", 14)}Example Orders<span class="x">${I("x", 13)}</span></span><span class="ib sm">${I("plus", 15)}</span></div>
  <div class="addr">${ib("arrow-left")}${ib("arrow-right")}${ib("rotate-cw")}<span class="url">${I("lock", 13)}<span class="host">127.0.0.1</span>:59749/</span>${ib("key-round")}</div>
  <div class="ctl">${av("Quill", 20, "working")}<span class="who-uses">Quill is using this browser</span><span class="live"><i class="dot ink"></i>Live</span><span class="btn raised">Take control</span></div>
  <div class="page"><h1>Example Orders</h1><table><tr><th>Order</th><th>Customer</th><th>Total</th></tr><tr><td>1041</td><td>Harbour Books</td><td>$128.00</td></tr><tr><td>1042</td><td>Lantern Cafe</td><td>$64.50</td></tr><tr><td>1043</td><td>North Pier Tackle</td><td>$212.25</td></tr></table></div>
</section>`;

const atlasChat = `<section class="pane chat">
  <div class="tb">${av("Atlas", 28, "waiting")}<div class="ttl"><span class="name">Atlas <span class="needs">Needs you</span></span><span class="meta">Claude · Sonnet (latest)</span></div>
    <div class="acts">${ib("pause")}${ib("sliders-horizontal")}${ib("ellipsis")}${ib("panel-right")}</div></div>
  <div class="thread"><div class="col">
    <div class="divider">Today 10:44</div>
    <div class="you"><div class="who"><b>You</b>10:44</div><div class="bubble">Please check the repository status</div></div>
    <div class="turn"><div class="who">${av("Atlas", 20, "waiting")}<b>Atlas</b>10:44</div><p class="prose">I will look at the repository first.</p></div>
    <div class="approval">
      <div class="ah"><span class="title">Run git status</span><span class="end"><span class="auto">Autonomy: Ask</span><span class="needs">Needs you</span></span></div>
      <div class="arow"><span class="cmd">${I("terminal", 15)}git status</span>
        <span class="act"><span class="link">Deny</span><kbd>⌘⌫</kbd></span>
        <span class="act"><span class="link">Always allow</span><kbd>⌥⌘↩</kbd></span>
        <span class="btn primary lg">Approve<kbd>⌘↩</kbd></span></div>
      <div class="anote">Always allow saves Bash(git status:*), for Atlas only.</div>
    </div>
  </div></div>
  ${composer("Atlas", { hint: "Atlas is waiting for your approval", busy: true })}
</section>`;

const POSES1 = { Quill: "working", Atlas: "waiting", Scout: "working", Forge: "idle" };
const POSES2 = { Quill: "idle", Atlas: "waiting", Scout: "working", Forge: "idle" };
const mainWindow = (which, cls = "") => which === "quill"
  ? `<div class="win ${cls}">${sidebar("Quill", POSES1)}<div class="panes">${quillChat}${browserPane}</div></div>`
  : `<div class="win ${cls}">${sidebar("Atlas", POSES2)}<div class="panes">${atlasChat}</div></div>`;

// ---------- settings window ----------
const SECTIONS = [["sliders-horizontal", "General"], ["palette", "Appearance"], ["bell", "Notifications"], ["file", "Files"], ["mic", "Voice"],
  ["key-round", "Logins"], ["bot", "Agents"], ["user-round", "Accounts"], ["chart-column", "Usage"], ["smartphone", "Devices"],
  ["stethoscope", "Diagnostics"], ["info", "About"]];
const thumb = (kind) => `<div class="thumb ${kind}"><i class="t-sb"><b></b><b></b><b></b><b></b></i><i class="t-pane"><b></b><b class="s"></b><b class="c"></b></i></div>`;
const settingsWindow = `<div class="win settings">
  <aside class="sb">${lights("nozoom")}
    <div class="srows">${SECTIONS.map(([i, t]) => `<div class="row${t === "Appearance" ? " on" : ""}">${I(i)}<span>${t}</span></div>`).join("")}</div>
  </aside>
  <div class="panes"><section class="pane">
    <div class="tb"><span class="name">Appearance</span></div>
    <div class="sbody">
      <div class="glabel">Theme</div>
      <div class="themes">
        <div class="theme on">${thumb("aegis")}<div class="tn">Aegis<span class="tick">${I("check", 12)}</span></div><div class="td">Solid stone and paper. The default.</div></div>
        <div class="theme">${thumb("glass")}<div class="tn">Glass</div><div class="td">The desktop shows through the window.</div></div>
      </div>
      <div class="glabel">Light and dark</div>
      <div class="form">
        <div class="frow"><div><div class="fl">Appearance</div><div class="fs">Match system follows the Mac as it changes.</div></div><span class="seg push"><span class="on">Match system</span><span>Light</span><span>Dark</span></span></div>
        <div class="frow"><div><div class="fl">Motion</div><div class="fs">Tjommie follows Reduce motion in System Settings.</div></div><span class="btn raised push">Open Accessibility</span></div>
      </div>
      <p class="fnote">Glass blurs the desktop behind the window. Aegis stays solid.</p>
    </div>
  </section></div>
</div>`;

// ---------- menu bar ----------
const menuItem = ([t, k = "", c = ""]) => t === "-" ? '<div class="sep"></div>' : `<div class="it ${c}"><span>${t}</span>${k ? `<span class="k">${k}</span>` : ""}</div>`;
const AGENT_MENU = [["New Agent…", "⌘N"], ["New Room…", "⇧⌘N"], ["-"], ["Approve", "⌘↩", "hi"], ["Deny", "⌘⌫"], ["Always Allow", "⌥⌘↩"], ["-"],
  ["Pause Atlas", "⇧⌘P"], ["Show Browser", "⇧⌘B"], ["Agent Settings…", "⌘I"], ["-"], ["Quill", "⌘1"], ["Atlas", "⌘2"], ["Scout", "⌘3"], ["Forge", "⌘4"]];
const APP_MENU = [["About Tjommie"], ["Check for Updates…"], ["-"], ["Settings…", "⌘,", "hi"], ["-"], ["Pair a Device…"], ["Switch PC", "›"], ["-"],
  ["Services", "›"], ["-"], ["Hide Tjommie", "⌘H"], ["Hide Others", "⌥⌘H"], ["Show All", "", "dis"], ["-"], ["Quit Tjommie", "⌘Q"]];
const MENUS = ["Tjommie", "File", "Edit", "View", "Agent", "Chat", "Window", "Help"];
const clock = "Sun 29 Nov&nbsp;&nbsp;10:44";
function menubar(open, items = MENUS, cls = "") {
  const left = items.map((m, i) => {
    const menu = m === open ? `<div class="menu">${(m === "Agent" ? AGENT_MENU : APP_MENU).map(menuItem).join("")}</div>` : "";
    return `<span class="mi${i === 0 ? " app" : ""}${m === open ? " open" : ""}">${m}${menu}</span>`;
  }).join("");
  return `<div class="menubar ${cls}"><span class="mi sys" aria-hidden="true"><i></i></span>${left}
    <span class="mb-right"><span class="status">${mark(16)}</span>${I("wifi", 15)}${I("battery-full", 17)}${I("search", 14)}<span>${clock}</span></span></div>`;
}

// ---------- notch ----------
// Shape: a black body under the camera with concave shoulders (rt) and a bottom radius (rb) that grows with the size.
function notchPath(w, h, rt, rb, closed = true) {
  const W = w + 2 * rt;
  const d = `M0 0 A${rt} ${rt} 0 0 1 ${rt} ${rt} V${h - rb} A${rb} ${rb} 0 0 0 ${rt + rb} ${h} H${W - rt - rb} A${rb} ${rb} 0 0 0 ${W - rt} ${h - rb} V${rt} A${rt} ${rt} 0 0 1 ${W} 0`;
  return closed ? `${d} Z` : d;
}
const HW = { w: 180, h: 32, rt: 6, rb: 9 }; // the hardware notch at 1440 by 900
function shell(w, h, rb, content, cls = "") {
  const rt = 6, W = w + 2 * rt;
  return `<div class="notch ${cls}" data-theme="dark" style="width:${W}px;height:${h}px;left:${720 - W / 2}px">
    <i class="nshadow" style="left:${rt}px;right:${rt}px;border-radius:0 0 ${rb}px ${rb}px"></i>
    <svg width="${W}" height="${h}" viewBox="0 0 ${W} ${h}" aria-hidden="true"><path d="${notchPath(w, h, rt, rb)}" fill="#000"/><path class="hair" d="${notchPath(w, h, rt, rb, false)}" fill="none"/></svg>
    <div class="nin" style="left:${rt}px;right:${rt}px">${content}</div></div>`;
}
const hardware = shell(HW.w, HW.h, HW.rb, "", "hw");
const compact = shell(268, 32, 10, `<span class="ear l">${av("Scout", 20, "working")}</span><span class="ear r"><span class="count">+1</span></span>`);
const doneEv = shell(400, 116, 24, `<div class="ev">${av("Scout", 36)}<div class="evt"><b>Scout is done</b><span>The release notes are drafted and wait for your review.</span></div><span class="npill">Open</span><span class="npill">Reply</span></div>`);
const approvalEv = shell(420, 180, 24, `<div class="ncard ring">
  <div class="nh">${av("Atlas", 24, "waiting")}<b>Atlas needs approval</b><span class="nm">Bash</span></div>
  <span class="cmd">${I("terminal", 14)}git status</span>
  <div class="na"><span class="link">Deny</span><span class="npill light">Approve</span></div></div>`);
const agentRow = (n, pose, state, action) => `<div class="nrow">${av(n, 24, pose)}<b>${n}</b><span class="nm">${state}</span>${action}</div>`;
const expanded = shell(480, 357, 28, `
  <span class="ear l wide"><i class="dot ink"></i>This Mac</span><span class="ear r wide">${I("maximize-2", 15)}</span>
  <div class="nx">
    <div class="nl accent">Needs you</div>
    <div class="ncard ring inline">${av("Atlas", 24, "waiting")}<div class="evt"><b>Atlas</b><span class="mono">git status</span></div><span class="link">Deny</span><span class="npill light">Approve</span></div>
    <div class="nl">Agents</div>
    ${agentRow("Quill", "working", "Working", `<span class="npill">${I("square", 11)}Stop</span>`)}
    ${agentRow("Scout", "working", "Working", `<span class="npill">${I("square", 11)}Stop</span>`)}
    ${agentRow("Forge", "idle", "Idle", '<span class="npill">Open</span>')}
    <div class="reply">${av("Quill", 20, "working")}<span>Reply to Quill</span><span class="send">${I("arrow-up", 15)}</span></div>
  </div>`);
// The pill has no camera to continue, so it follows the theme (the notch stays black).
const pill = `<div class="fpill">${av("Scout", 20, "working")}<b>Scout</b><span class="nm">Working</span><i class="vsep"></i><span class="count">+1</span></div>`;

// ---------- Dock ----------
// The app icon is the repo's own (packages/desktop/assets/icon.svg), drawn on the Mac icon grid: body at 80% of the tile.
const appIcon = readFileSync(join(here, "../../../packages/desktop/assets/icon.svg"), "utf8").replace("<svg ", '<svg class="appicon" aria-label="Tjommie" ');
const slot = (cls = "") => `<span class="dk ${cls}"><i></i></span>`;
const dock = `<div class="dock">
  ${slot("a")}${slot("b")}${slot("c")}${slot("d")}
  <span class="dk tj"><span class="tip">Tjommie</span>${appIcon}<span class="badge" aria-label="1 approval waiting">1</span><i class="run"></i></span>
  ${slot("b")}<i class="dsep"></i>${slot("e")}</div>`;

// ---------- Mac type scale ----------
// Same roles, fonts, weights and tracking as type.desktop in aegis.json; only size and line height change.
// Written to mac-type-scale.json and drawn as the canvas table, so the two cannot disagree.
const aegis = JSON.parse(readFileSync(join(design, "themes/aegis.json"), "utf8"));
const MAC_TYPE = [
  ["displayL", 30, 30, "Agents and Rooms page titles (not drawn here)"],
  ["displayM", 22, 22, "Section titles (not drawn here)"],
  ["displayS", 16, 18, "Toolbar names, the Settings pane title"],
  ["wordmark", 22, 24, "Sidebar wordmark"],
  ["body", 14, 21, "Messages, the composer"],
  ["bodyStrong", 14, 21, "Approval title"],
  ["ui", 13, 18, "Model pill, browser bar, tool rows"],
  ["uiStrong", 13, 18, "Names in the thread, This Mac"],
  ["nav", 13.5, 18, "Sidebar rows"],
  ["button", 13, 16, "Buttons and pills"],
  ["small", 12.5, 18, "Hints, notes, setting descriptions"],
  ["label", 11.5, 16, "Recents, Settings group labels"],
  ["meta", 11.5, 16, "Times, the provider line"],
  ["code", 13, 20, "Commands and code (unchanged)"],
  ["figure", 26, 26, "Usage numbers (not drawn here)"],
];
const macScale = Object.fromEntries(MAC_TYPE.map(([role, size, lineHeight]) => [role, { ...aegis.type.desktop[role], size, lineHeight }]));
const typeTable = `<table class="metrics type"><tr><th>Role</th><th>Font</th><th>Weight</th><th>Windows</th><th>macOS</th><th>Used for</th></tr>${MAC_TYPE.map(([role, size, lh, use]) => {
  const w = aegis.type.desktop[role];
  const font = { display: "Archivo Expanded", text: "Archivo", mono: "JetBrains Mono" }[w.font];
  const changed = w.size !== size || w.lineHeight !== lh;
  return `<tr><td>${role}</td><td>${font}</td><td>${w.weight}</td><td>${w.size} / ${w.lineHeight}</td><td${changed ? ' class="chg"' : ""}>${size} / ${lh}</td><td>${use}</td></tr>`;
}).join("")}</table>`;

const ghost = `<div class="ghost">${lights("off")}<i class="gl" style="top:70px;width:46%"></i><i class="gl" style="top:104px;width:62%"></i><i class="gl" style="top:138px;width:38%"></i></div>`;
const OTHER = ["Editor", "File", "Edit", "View", "Window", "Help"];
const notchScreen = (state, h = 900) => `<div class="screen notchy" style="height:${h}px">${menubar(null, OTHER, "tall")}${ghost}${hardware}${state}</div>`;

// ---------- page ----------
const pair = (id, build, size) => `<div class="pair">${["light", "dark"].map((t) =>
  `<figure><figcaption>${t === "light" ? "Light" : "Dark"}</figcaption><div class="tile ${size}" id="${id}-${t}" data-theme="${t}">${build(t)}</div></figure>`).join("")}</div>`;
const note = (native, conventions) => `<div class="note"><div><h4>Native and premium</h4><ul>${native.map((x) => `<li>${x}</li>`).join("")}</ul></div><div><h4>Mac conventions</h4><ul>${conventions.map((x) => `<li>${x}</li>`).join("")}</ul></div></div>`;

const frames = [
  `<section class="frame"><h2><span>1</span>Main window: Quill mid-turn, browser panel open</h2>
  ${pair("01-main", () => mainWindow("quill"), "desk")}
  ${note([
    "No title bar. The traffic lights sit in the stone sidebar on the toolbar's centre line (y 32), so the window reads as one object, like Mail or Notes.",
    "Chat and browser are paper panes inset 6 px in the stone frame, radius 10 inside the 16 px window corner: the corners are concentric.",
    "Mac density instead of Windows density: 13 to 14 px text, 30 px sidebar rows, 28 to 32 px controls, 16 px icons. The reading column stops at 720 px.",
    "Quill's eyes narrow while it works (sidebar, toolbar, browser bar), so state reads without a spinner. Colour comes only from the agents.",
    "Agents keep their Aegis colours and shapes: Forge a blue hexagon, Scout a teal blob, Quill a purple droplet, Atlas a green triangle. The Windows app should match later; its shipped screenshots still draw four blue blobs.",
  ], [
    "Sidebar plus a unified toolbar inside each pane. The empty toolbar drags the window; a double-click zooms (system setting).",
    "Sidebar toggle beside the traffic lights (⌃⌘S). Search sits by the wordmark (⌘F).",
    "Settings opens from the Tjommie menu with ⌘, as its own window, the Mac way. A small gear in the sidebar foot, next to This Mac, opens the same window, so people coming from Windows find it too.",
    "Details and Browser are a segmented control. Window corner, shadow and dark-mode edge are drawn by macOS. GPUI: TitlebarOptions with appears_transparent and traffic_light_position.",
  ])}</section>`,

  `<section class="frame"><h2><span>2</span>Approval waiting: Atlas needs you</h2>
  ${pair("02-approval", () => mainWindow("atlas"), "desk")}
  ${note([
    "Ochre appears only where something waits on you: the toolbar badge, Atlas's sidebar dot, the card and the composer hint.",
    "The approval card shows its keys: Approve ⌘↩, Deny ⌘⌫, Always allow ⌥⌘↩. The Agent menu lists the same keys, so the menu teaches them.",
    "With the browser closed the thread stays a centred 720 px column instead of stretching across 1170 px.",
    "Approve stamps on the playful spring as on Windows; pressed by keyboard it snaps, per the motion rules.",
  ], [
    "Return confirms and Delete refuses, each with ⌘, so typing in the composer can never trigger them.",
    "When Tjommie is in the background the same approval reaches a system notification, the notch (frame 5) and the Dock badge (frame 6).",
    "Buttons keep their verbs (Approve, Deny), never OK or Cancel.",
  ])}</section>`,

  `<section class="frame"><h2><span>3</span>Settings, Appearance: Aegis or Glass</h2>
  ${pair("03-settings", () => mainWindow("atlas", "inactive") + settingsWindow, "desk")}
  ${note([
    "Settings is its own window, opened with ⌘, from the Tjommie menu or with the gear by This Mac, titled by its pane and not resizable (the zoom button is off).",
    "Theme is a choice of two preview cards; light or dark is a separate three-way control that defaults to Match system and follows the Mac live.",
    "Grouped rows on raised cards, label left and control right, as in System Settings, in Aegis materials and type.",
    "Reduce motion is not duplicated: Tjommie reads the system setting and links to it.",
  ], [
    "Behind it the main window is inactive, so macOS greys its traffic lights.",
    "The Glass card is a placeholder thumbnail; its look comes from the Glass design. Choosing it would switch the window to WindowBackgroundAppearance::Blurred, which blurs only the desktop behind the whole window.",
    "Same sidebar and pane structure as the main window, at 28 px rows, so the app has one layout grammar.",
  ])}</section>`,

  `<section class="frame"><h2><span>4</span>Menu bar: the Agent menu open</h2>
  ${pair("04-menu-bar", () => `<div class="screen">${menubar("Agent")}${mainWindow("atlas", "under-menu")}</div>`, "screen")}
  <h3 class="sub">The Tjommie menu</h3>
  ${pair("04b-app-menu", () => `<div class="screen crop">${menubar("Tjommie")}${mainWindow("atlas", "under-menu")}</div>`, "crop")}
  ${note([
    "A full menu bar: Tjommie, File, Edit, View, Agent, Chat, Window, Help. Every command has a home and shows its key.",
    "Menus are real NSMenus (GPUI cx.set_menus): macOS draws them in its own font, material and accent highlight, in both appearances. Aegis restyles nothing here, which is what makes them feel native.",
    "The status item is the stone shield as a monochrome template image, so the system tints it for light, dark and a highlighted bar.",
  ], [
    "Standard keys keep their standard meanings: ⌘N new, ⌘, settings, ⌘H hide, ⌘Q quit, ⌘. stop a turn (Chat menu), ⌃⌘S sidebar, ⌘W close.",
    "Tjommie keys: ⌘↩ and ⌘⌫ approve and deny, ⌘1 to ⌘4 open the recents (as browsers do for tabs), ⇧⌘B shows the browser.",
    "An ellipsis marks commands that open a window or dialog (New Agent…, Settings…). Submenus for Switch PC and Services. Registered as the Help menu, Help carries the system's menu search.",
  ])}</section>`,

  `<section class="frame"><h2><span>5</span>Tjommie Notch</h2>
  <h3 class="sub">Expanded: hover for 180 ms, click, drag a file over it, or ⇧⌘J</h3>
  ${pair("05-notch-expanded", () => notchScreen(expanded), "screen")}
  <h3 class="sub">Idle: all agents idle or paused. Tjommie draws nothing and asks for no frames</h3>
  ${pair("05-notch-idle", () => notchScreen(""), "strip")}
  <h3 class="sub">Compact: Scout and one more working. Avatar in the left ear, count in the right</h3>
  ${pair("05-notch-compact", () => notchScreen(compact), "strip")}
  <h3 class="sub">Event, done: blooms down for 5 s, then folds back to compact</h3>
  ${pair("05-notch-done", () => notchScreen(doneEv), "strip")}
  <h3 class="sub">Event, approval: stays until answered</h3>
  ${pair("05-notch-approval", () => notchScreen(approvalEv, 260), "strip tall")}
  <h3 class="sub">Floating pill: a display without a notch, 6 pt under the menu bar, in the theme's own surfaces</h3>
  ${pair("05-notch-pill", () => `<div class="screen" style="height:240px">${menubar(null, OTHER)}${ghost}${pill}</div>`, "strip")}
  ${note([
    "Black is the material: the shell is #000, so it continues the camera housing; Aegis dark surfaces, type and agents live inside it. It stays black in both themes, like the hardware.",
    "One shape that grows: concave 6 px shoulders where it meets the bezel, and a bottom radius that grows with size (10, 24, 28). The inner cards are concentric with it (radius 16 at 8 px inset).",
    "Over a dark menu bar a 1 px hairline (white at 10%) traces the sides and bottom so the edge holds; over a light bar the shadow does that job.",
    "Expand and collapse ride spring.calm and keep their velocity when the pointer leaves mid-flight; events bloom on spring.playful; keyboard and Reduce motion snap.",
  ], [
    "Behaves like the menu bar it sits in: never takes focus from the app in front, joins every Space and full-screen app, and is hidden from screen sharing.",
    "Click-through outside the painted shape; Escape folds it, Tab walks its buttons, VoiceOver announces each event.",
    "On displays without a notch the same content becomes a pill under the menu bar, with room for the name. With no camera housing to continue, the pill follows the theme: a raised white pill in light, graphite in dark.",
    "Buildable: one transparent PopUp window at the largest size, the shape painted with paint_path, box shadows on the body. No blur anywhere.",
  ])}</section>`,

  `<section class="frame"><h2><span>6</span>Dock: the badge counts approvals waiting</h2>
  ${pair("06-dock-badge", () => `<div class="screen dockshot">${dock}</div>`, "dockshot")}
  ${note([
    "The badge is the Mac's own: macOS draws the red disc and the number in its font. Tjommie only sets the label (NSDockTile badgeLabel) to the count of approvals waiting, here 1 for Atlas.",
    "It counts approvals only, the one thing that stops an agent until you answer, so the number means what ochre means inside the app: something needs you.",
    "The icon is the current app icon, drawn on the Mac icon grid (the body at 80% of the tile) so it sits level with its neighbours.",
  ], [
    "The badge clears when the last approval is answered, wherever it was answered: the window, the notch or the phone.",
    "Done and failed turns go to notifications and the notch, never the badge. The icon does not bounce; the badge, a notification and the notch are enough.",
    "The Dock, the hover label and the running dot are system chrome and follow light and dark by themselves; the icon and the red badge stay the same.",
  ])}</section>`,
];

const css = `
@font-face { font-family: "Archivo"; src: url("${FONTS}Archivo-Regular.ttf") format("truetype"); font-weight: 400; }
@font-face { font-family: "Archivo"; src: url("${FONTS}Archivo-Medium.ttf") format("truetype"); font-weight: 500; }
@font-face { font-family: "Archivo"; src: url("${FONTS}Archivo-SemiBold.ttf") format("truetype"); font-weight: 600; }
@font-face { font-family: "Archivo Expanded"; src: url("${FONTS}ArchivoExpandedTight-ExtraBold.ttf") format("truetype"); font-weight: 800; }
@font-face { font-family: "JetBrains Mono"; src: url("${FONTS}JetBrainsMono-Regular.ttf") format("truetype"); font-weight: 400; }
@font-face { font-family: "JetBrains Mono"; src: url("${FONTS}JetBrainsMono-Medium.ttf") format("truetype"); font-weight: 500; }
@font-face { font-family: "JetBrains Mono"; src: url("${FONTS}JetBrainsMono-SemiBold.ttf") format("truetype"); font-weight: 600; }

:root {
  --font-text: "Archivo", -apple-system, BlinkMacSystemFont, "Segoe UI", system-ui, sans-serif;
  --font-display: "Archivo Expanded", "Archivo", -apple-system, BlinkMacSystemFont, "Segoe UI", system-ui, sans-serif;
  --font-mono: "JetBrains Mono", ui-monospace, Menlo, Consolas, monospace;
  --font-system: -apple-system, BlinkMacSystemFont, "Helvetica Neue", "Segoe UI", system-ui, sans-serif;
  --bot-purple: #8252D7; --bot-green: #2E944E; --bot-teal: #159187; --bot-blue: #3C75E5;
  --tl-close: #FF5F57; --tl-min: #FEBC2E; --tl-zoom: #28C840;
}
/* Aegis tokens (tjommie-rs/design/themes/aegis.json), then the Mac additions: desktop, menu bar, system menus, window edge. */
[data-theme="light"] {
  color-scheme: light;
  --frame: #E6E6E3; --paper: #F2F2EF; --raised: #FFFFFF; --sunk: #E6E6E3; --panel: #F2F2EF;
  --text: #191A1C; --text-2: #4A4C50; --text-3: #5F6164; --icon: #4A4C50; --icon-muted: #6B6D70;
  --line: #D6D6D1; --line-soft: #C4C4BF; --line-field: #838588;
  --accent: #B57A1F; --accent-text: #895709; --accent-tint: #F5E8D2; --marker: #AC711F;
  --primary: #191A1C; --on-primary: #F2F2EF; --hover: #191A1C0D; --highlight: #FFFFFFCC; --focus: #191A1C;
  --shadow-card: 0 1px 2px #3C3C3A0F, 0 6px 18px -8px #3C3C3A1F;
  --shadow-raised: 0 10px 28px -6px #3C3C3A24, 0 2px 6px #3C3C3A0F;
  --desk: linear-gradient(160deg, #DBDBD7 0%, #CACAC5 55%, #BABAB4 100%);
  --win-shadow: 0 0 0 0.5px #00000038, 0 28px 80px #00000047, 0 6px 20px #0000001F; --win-hair: transparent;
  --tl-off: #D2D2CD;
  --menubar: #F6F6F4B8; --menubar-text: #1D1D1F; --menubar-open: #0000001A;
  --menu-bg: #F2F2F0F5; --menu-line: #0000001F; --menu-sep: #0000001A; --menu-key: #00000080; --menu-dim: #00000047; --menu-hi: #007AFF;
  --ghost: #FBFBFA; --ghost-line: #E6E6E3; --notch-hair: transparent;
  --pill-edge: #191A1C1F; --pill-shadow: 0 10px 28px #3C3C3A33, 0 2px 6px #3C3C3A14;
  --dock: #FFFFFF73; --dock-edge: #FFFFFF99; --dock-sep: #00000026; --dock-tip: #F2F2F0F2; --dock-tip-text: #1D1D1F; --run: #1D1D1F99;
}
[data-theme="dark"] {
  color-scheme: dark;
  --frame: #141412; --paper: #1D1C1A; --raised: #272724; --sunk: #141412; --panel: #1D1C1A;
  --text: #EEEEEB; --text-2: #C1C1BD; --text-3: #9F9E9A; --icon: #C1C1BD; --icon-muted: #9F9E9A;
  --line: #363533; --line-soft: #4A4945; --line-field: #757571;
  --accent: #DDA351; --accent-text: #DDA351; --accent-tint: #3B2C17; --marker: #DDA351;
  --primary: #EEEEEB; --on-primary: #141412; --hover: #EEEEEB0F; --highlight: #FFFFFF14; --focus: #EEEEEB;
  --shadow-card: 0 1px 2px #00000052, 0 8px 20px -8px #00000066;
  --shadow-raised: 0 12px 32px -6px #00000080, 0 2px 6px #00000052;
  --desk: linear-gradient(160deg, #2E2E2B 0%, #1F1F1D 55%, #121210 100%);
  --win-shadow: 0 0 0 0.5px #000000CC, 0 28px 80px #0000008C, 0 6px 20px #00000059; --win-hair: #FFFFFF24;
  --tl-off: #4A4945;
  --menubar: #1A1A18A6; --menubar-text: #F5F5F3; --menubar-open: #FFFFFF2E;
  --menu-bg: #2C2C2AF7; --menu-line: #FFFFFF26; --menu-sep: #FFFFFF1F; --menu-key: #FFFFFF8C; --menu-dim: #FFFFFF47; --menu-hi: #0A84FF;
  --ghost: #262624; --ghost-line: #363533; --notch-hair: #FFFFFF1A;
  --pill-edge: #FFFFFF1F; --pill-shadow: 0 10px 28px #00000080, 0 2px 6px #00000052;
  --dock: #1E1E1C8C; --dock-edge: #FFFFFF26; --dock-sep: #FFFFFF2E; --dock-tip: #2C2C2AF2; --dock-tip-text: #F5F5F3; --run: #F5F5F3B3;
}

* { box-sizing: border-box; margin: 0; padding: 0; }
body { background: #E9E9E6; color: #191A1C; font-family: var(--font-text); -webkit-font-smoothing: antialiased; }
.i { display: block; flex: none; }
.flip { transform: scaleX(-1); }

/* ---------- canvas ---------- */
.page { padding: 64px 72px 120px; }
.intro { max-width: 1180px; }
.intro h1 { font: 800 40px/44px var(--font-display); }
.intro p { font: 400 17px/27px var(--font-text); color: #4A4C50; margin-top: 16px; }
.facts { display: grid; grid-template-columns: 1fr 1fr; gap: 28px; margin-top: 28px; }
.facts h4, .note h4 { font: 500 12px/16px var(--font-mono); color: #5F6164; margin-bottom: 10px; }
.metrics { width: 100%; border-collapse: collapse; font: 400 14px/20px var(--font-text); }
.metrics th { text-align: left; font: 500 12px/16px var(--font-mono); color: #5F6164; padding: 0 12px 8px 0; }
.metrics td { padding: 7px 12px 7px 0; border-top: 1px solid #D6D6D1; vertical-align: top; }
.metrics td:first-child { font-weight: 600; }
.facts ul, .note ul { list-style: none; display: flex; flex-direction: column; gap: 10px; }
.facts li, .note li { font: 400 15px/23px var(--font-text); color: #2E3033; padding-left: 16px; position: relative; }
.facts li::before, .note li::before { content: ""; position: absolute; left: 0; top: 10px; width: 6px; height: 2px; background: #B57A1F; }
.frame { margin-top: 96px; }
.frame h2 { font: 800 26px/30px var(--font-display); display: flex; align-items: center; gap: 14px; margin-bottom: 22px; }
.frame h2 span { font: 500 13px/1 var(--font-mono); width: 30px; height: 30px; border-radius: 50%; background: #191A1C; color: #F2F2EF; display: inline-grid; place-items: center; }
.sub { font: 600 16px/22px var(--font-text); margin: 34px 0 14px; color: #2E3033; }
.pair { display: flex; gap: 40px; align-items: flex-start; width: max-content; }
figure figcaption { font: 500 28px/34px var(--font-mono); color: #5F6164; margin-bottom: 14px; }
.tile { position: relative; overflow: hidden; border-radius: 12px; background: var(--desk); color: var(--text); }
.tile.desk { width: 1520px; height: 980px; padding: 40px; }
.tile.screen { width: 1440px; height: 900px; }
.tile.crop { width: 720px; height: 520px; }
.tile.strip { width: 1440px; height: 240px; }
.tile.strip.tall { height: 260px; }
.tile.dockshot, .screen.dockshot { width: 900px; height: 220px; }
.note { display: grid; grid-template-columns: 1fr 1fr; gap: 40px; max-width: 2200px; margin-top: 28px; }
/* Fit the side-by-side pair to narrower previews without JavaScript. */
@media (max-width: 3223px) { .pair { zoom: 0.9; } }
@media (max-width: 2915px) { .pair { zoom: 0.8; } }
@media (max-width: 2607px) { .pair { zoom: 0.7; } }
@media (max-width: 2299px) { .pair { zoom: 0.6; } }
@media (max-width: 1991px) { .pair { zoom: 0.5; } }
@media (max-width: 1683px) { .pair { zoom: 0.43; } }
@media (max-width: 1483px) { .pair { zoom: 0.37; } .page { padding: 40px 32px 80px; } .note, .facts { grid-template-columns: 1fr; } }
@media (max-width: 1199px) { .pair { zoom: 0.29; } }

/* ---------- window ---------- */
.win { position: relative; width: 1440px; height: 900px; border-radius: 16px; background: var(--frame); display: flex; overflow: hidden; box-shadow: var(--win-shadow); }
.win::after { content: ""; position: absolute; inset: 0; border-radius: 16px; box-shadow: inset 0 0 0 0.5px var(--win-hair); pointer-events: none; z-index: 20; }
.lights { position: absolute; left: 20px; top: 26px; display: flex; gap: 8px; z-index: 30; }
.lights i { width: 12px; height: 12px; border-radius: 50%; background: var(--c); box-shadow: inset 0 0 0 0.5px #00000029; }
.lights i:nth-child(1) { --c: var(--tl-close); } .lights i:nth-child(2) { --c: var(--tl-min); } .lights i:nth-child(3) { --c: var(--tl-zoom); }
.lights.nozoom i:nth-child(3), .inactive .lights i, .lights.off i { --c: var(--tl-off); }
.lights.nozoom i:nth-child(3) { background: transparent; box-shadow: inset 0 0 0 1px var(--tl-off); }

.ib { width: 30px; height: 30px; border-radius: 8px; display: inline-grid; place-items: center; color: var(--icon); flex: none; }
.ib.on { background: var(--hover); color: var(--text); }
.ib.sm { width: 26px; height: 26px; }
.dot { display: inline-block; width: 7px; height: 7px; border-radius: 50%; background: var(--marker); flex: none; }
.dot.ink { background: var(--text); width: 6px; height: 6px; }
.btn { display: inline-flex; align-items: center; gap: 6px; height: 30px; padding: 0 14px; border-radius: 999px; font: 500 13px/1 var(--font-text); white-space: nowrap; flex: none; }
.btn.primary { background: var(--primary); color: var(--on-primary); padding-left: 10px; }
.btn.raised { background: var(--raised); color: var(--text); box-shadow: var(--shadow-card); }
.btn.lg { height: 34px; padding: 0 14px 0 18px; font-size: 13.5px; }
kbd { font: 400 12px/1 var(--font-system); color: var(--text-3); margin-left: 6px; letter-spacing: 0.04em; }
.btn.primary kbd { color: var(--on-primary); opacity: 0.62; margin-left: 8px; }
.link { font: 500 13.5px/18px var(--font-text); color: var(--text); border-bottom: 1px solid currentColor; }
.push { margin-left: auto; }

/* sidebar */
.sb { width: 264px; flex: none; display: flex; flex-direction: column; padding: 58px 12px 14px; position: relative; }
.sb-toggle { position: absolute; top: 17px; left: 222px; }
.brand { display: flex; align-items: center; justify-content: space-between; padding: 6px 0 0 10px; }
.wordmark { font: 800 22px/24px var(--font-display); }
.nav { margin-top: 16px; display: flex; flex-direction: column; gap: 2px; }
.row { display: flex; align-items: center; gap: 10px; height: 30px; padding: 0 10px; border-radius: 8px; font: 500 13.5px/18px var(--font-text); white-space: nowrap; }
.row .i { color: var(--icon); width: 17px; height: 17px; }
.row .av { flex: none; }
.row.on { background: var(--raised); box-shadow: var(--shadow-card); font-weight: 600; }
.row .state { margin-left: auto; display: inline-flex; }
.sec { font: 500 11.5px/16px var(--font-mono); color: var(--text-3); padding: 22px 10px 6px; }
.recents { display: flex; flex-direction: column; gap: 2px; }
.view-all { display: inline-flex; align-items: center; gap: 4px; height: 28px; padding: 0 10px; font: 400 13px/1 var(--font-text); color: var(--text-2); }
.sb-foot { margin-top: auto; display: flex; align-items: center; gap: 4px; }
.sb-foot .gear { width: 28px; height: 28px; }
.sb-foot .btn { margin-left: auto; padding: 0 12px 0 9px; }
.host { display: flex; align-items: center; gap: 8px; white-space: nowrap; flex: none; }
.me { width: 30px; height: 30px; border-radius: 50%; background: var(--raised); box-shadow: var(--shadow-card); display: grid; place-items: center; color: var(--icon); }
.host .lines { display: flex; flex-direction: column; }
.host b { font: 600 13px/18px var(--font-text); }
.host small { font: 400 11.5px/16px var(--font-mono); color: var(--text-3); }

/* panes */
.panes { flex: 1; min-width: 0; display: flex; gap: 6px; padding: 6px 6px 6px 0; }
.pane { position: relative; display: flex; flex-direction: column; min-width: 0; overflow: hidden; background: var(--paper); border-radius: 10px; border-top: 1px solid var(--highlight); box-shadow: var(--shadow-card); }
.chat { flex: 1; }
.browser { width: 660px; flex: none; }
.tb { height: 52px; flex: none; display: flex; align-items: center; gap: 10px; padding: 0 10px 0 18px; }
.tb .ttl { display: flex; flex-direction: column; gap: 2px; min-width: 0; }
.tb .name { font: 800 16px/18px var(--font-display); display: flex; align-items: center; gap: 10px; }
.tb .meta { font: 400 11.5px/16px var(--font-mono); color: var(--text-3); }
.acts { margin-left: auto; display: flex; gap: 2px; }
.needs { display: inline-flex; align-items: center; gap: 6px; height: 22px; padding: 0 9px; border-radius: 999px; background: var(--accent-tint); color: var(--accent-text); font: 500 11.5px/1 var(--font-mono); white-space: nowrap; }
.needs::before { content: ""; width: 6px; height: 6px; border-radius: 50%; background: var(--marker); }

.thread { flex: 1; min-height: 0; display: flex; flex-direction: column; justify-content: flex-end; padding: 8px 24px 16px; overflow: hidden; }
.col { width: 100%; max-width: 720px; margin: 0 auto; display: flex; flex-direction: column; gap: 14px; }
.divider { align-self: center; font: 400 11.5px/16px var(--font-mono); color: var(--text-3); }
.who { display: flex; align-items: center; gap: 8px; font: 400 11.5px/16px var(--font-mono); color: var(--text-3); }
.who b { font: 600 13px/18px var(--font-text); color: var(--text); }
.you { align-self: flex-end; display: flex; flex-direction: column; align-items: flex-end; gap: 5px; max-width: 85%; }
.bubble { background: var(--sunk); border-radius: 18px 18px 6px 18px; padding: 8px 14px; font: 400 14px/21px var(--font-text); }
.turn { display: flex; flex-direction: column; gap: 6px; }
.prose { font: 400 14px/21px var(--font-text); }
.tool { display: flex; align-items: center; gap: 10px; height: 26px; font: 400 13px/1 var(--font-text); color: var(--text-2); }
.tool > .i { color: var(--icon-muted); }
.tool .obj { font: 400 12px/1 var(--font-mono); color: var(--text); }
.tool .res { margin-left: auto; font: 400 11.5px/1 var(--font-mono); color: var(--text-3); }
.tool .res .i { color: var(--text); }

.approval { background: var(--raised); border-radius: 16px; border-top: 1px solid var(--highlight); box-shadow: var(--shadow-raised); padding: 14px 16px; display: flex; flex-direction: column; gap: 10px; }
.ah { display: flex; align-items: center; gap: 10px; }
.ah .title { font: 600 14px/21px var(--font-text); }
.ah .end { margin-left: auto; display: flex; align-items: center; gap: 10px; }
.auto { font: 400 11.5px/1 var(--font-mono); color: var(--text-3); }
.arow { display: flex; align-items: center; gap: 18px; }
.cmd { flex: 1; display: flex; align-items: center; gap: 10px; background: var(--panel); border-radius: 10px; padding: 0 12px; height: 36px; font: 400 13px/1 var(--font-mono); color: var(--text); min-width: 0; }
.cmd .i { color: var(--icon-muted); }
.act { display: inline-flex; align-items: baseline; white-space: nowrap; }
.anote { font: 400 12.5px/18px var(--font-text); color: var(--text-3); }

.composer { flex: none; width: calc(100% - 32px); max-width: 752px; margin: 0 auto 16px; background: var(--raised); border-radius: 18px; border-top: 1px solid var(--highlight); box-shadow: var(--shadow-raised); padding: 10px; display: flex; flex-direction: column; gap: 2px; }
.composer .hint { display: flex; align-items: center; gap: 8px; padding: 2px 6px 0; font: 400 12.5px/18px var(--font-text); color: var(--text-2); }
.composer .field { padding: 6px 6px 10px; font: 400 14px/21px var(--font-text); color: var(--text-3); }
.controls { display: flex; align-items: center; gap: 6px; }
.cb { width: 32px; height: 32px; border-radius: 50%; background: var(--panel); color: var(--icon); display: grid; place-items: center; flex: none; }
.cb.primary { background: var(--primary); color: var(--on-primary); }
.cb.dim { opacity: 0.38; }
.cb.push { margin-left: auto; }
.model { height: 32px; padding: 0 12px; border-radius: 999px; background: var(--panel); display: inline-flex; align-items: center; gap: 6px; font: 400 13px/1 var(--font-text); color: var(--text-2); white-space: nowrap; }
.model b { font-weight: 500; color: var(--text); }

/* browser */
.seg { display: inline-flex; padding: 2px; border-radius: 9px; background: var(--sunk); flex: none; }
.seg > span { height: 26px; padding: 0 12px; border-radius: 7px; display: flex; align-items: center; font: 500 12.5px/1 var(--font-text); color: var(--text-2); white-space: nowrap; }
.seg > span.on { background: var(--raised); color: var(--text); box-shadow: var(--shadow-card); }
.tabs { height: 36px; flex: none; display: flex; align-items: center; gap: 4px; padding: 0 10px; }
.tab { height: 28px; display: inline-flex; align-items: center; gap: 8px; padding: 0 6px 0 10px; border-radius: 8px; font: 400 12.5px/1 var(--font-text); color: var(--text-2); }
.tab.on { background: var(--raised); color: var(--text); box-shadow: var(--shadow-card); }
.tab .x { color: var(--icon-muted); margin-left: 6px; }
.addr { height: 42px; flex: none; display: flex; align-items: center; gap: 2px; padding: 4px 10px 0; }
.url { flex: 1; height: 30px; border-radius: 999px; background: var(--raised); display: flex; align-items: center; gap: 8px; padding: 0 12px; margin: 0 4px; font: 400 12.5px/1 var(--font-text); color: var(--text-2); box-shadow: var(--shadow-card); }
.url .host { color: var(--text); margin-right: -8px; }
.url .i { color: var(--icon-muted); }
.ctl { flex: none; display: flex; align-items: center; gap: 10px; margin: 8px 10px 0; padding: 6px 6px 6px 10px; border-radius: 12px; background: var(--sunk); font: 400 13px/1 var(--font-text); }
.live { margin-left: auto; display: inline-flex; align-items: center; gap: 6px; font: 400 11.5px/1 var(--font-mono); color: var(--text-2); }
.page { flex: 1; margin: 8px 10px 10px; border-radius: 8px; background: #FFFFFF; color: #222222; padding: 36px 40px; font-family: "Helvetica Neue", Arial, sans-serif; }
.page h1 { font: 700 30px/36px "Helvetica Neue", Arial, sans-serif; margin-bottom: 22px; }
.page table { border-collapse: collapse; font-size: 17px; }
.page th { background: #EEEEEE; text-align: left; padding: 10px 14px; }
.page td { padding: 10px 14px; }

/* inactive window: macOS greys the traffic lights; Tjommie quiets the selection. */
.inactive .row.on { box-shadow: none; background: var(--hover); }
.under-menu { position: absolute; left: 0; top: 24px; height: 876px; }

/* ---------- settings window ---------- */
.desk { position: relative; }
.win.settings { position: absolute; left: 380px; top: 230px; width: 760px; height: 510px; z-index: 5; }
.win.settings .sb { width: 196px; padding-top: 62px; }
.srows { display: flex; flex-direction: column; gap: 1px; }
.srows .row { height: 28px; font-size: 13px; }
.srows .row .i { width: 16px; height: 16px; }
.sbody { padding: 4px 22px 22px; display: flex; flex-direction: column; }
.glabel { font: 500 11.5px/16px var(--font-mono); color: var(--text-3); margin: 12px 4px 8px; }
.themes { display: grid; grid-template-columns: 1fr 1fr; gap: 12px; }
.theme { background: var(--raised); border-radius: 12px; box-shadow: var(--shadow-card); padding: 8px 8px 12px; }
.theme.on { box-shadow: 0 0 0 2px var(--focus), var(--shadow-card); }
.tn { display: flex; align-items: center; gap: 8px; margin: 10px 4px 2px; font: 600 13.5px/18px var(--font-text); }
.tick { width: 18px; height: 18px; border-radius: 50%; background: var(--primary); color: var(--on-primary); display: grid; place-items: center; margin-left: auto; }
.td { margin: 0 4px; font: 400 12.5px/18px var(--font-text); color: var(--text-2); }
.thumb { height: 118px; border-radius: 8px; display: flex; gap: 6px; padding: 8px; overflow: hidden; }
.thumb i { display: flex; flex-direction: column; gap: 6px; border-radius: 5px; }
.thumb b { display: block; height: 5px; border-radius: 3px; }
.t-sb { width: 30%; padding: 14px 4px 0; }
.t-pane { flex: 1; padding: 10px; justify-content: flex-end; }
.thumb.aegis { background: var(--frame); }
.thumb.aegis .t-sb b { background: var(--line-soft); }
.thumb.aegis .t-pane { background: var(--paper); box-shadow: var(--shadow-card); }
.thumb.aegis .t-pane b { background: var(--line); width: 70%; }
.thumb.aegis .t-pane b.s { width: 46%; align-self: flex-end; }
.thumb.aegis .t-pane b.c { width: 100%; height: 18px; border-radius: 6px; background: var(--raised); box-shadow: var(--shadow-card); }
[data-theme="light"] .thumb.glass { background: linear-gradient(135deg, #DCCBA8 0%, #A7B0B6 100%); }
[data-theme="dark"] .thumb.glass { background: linear-gradient(135deg, #5B4A33 0%, #283037 100%); }
.thumb.glass .t-sb b, .thumb.glass .t-pane b { background: #FFFFFF59; width: 70%; }
.thumb.glass .t-pane b.s { width: 46%; align-self: flex-end; }
.thumb.glass .t-pane { background: #FFFFFF38; border-top: 1px solid #FFFFFF80; }
.thumb.glass .t-pane b.c { width: 100%; height: 18px; border-radius: 6px; background: #FFFFFF73; }
[data-theme="dark"] .thumb.glass .t-pane { background: #00000040; border-top-color: #FFFFFF26; }
.form { background: var(--raised); border-radius: 12px; box-shadow: var(--shadow-card); padding: 0 14px; }
.frow { display: flex; align-items: center; gap: 16px; min-height: 58px; }
.frow + .frow { border-top: 1px solid var(--line); }
.fl { font: 500 13.5px/18px var(--font-text); }
.fs { font: 400 12.5px/18px var(--font-text); color: var(--text-2); margin-top: 1px; }
.form .seg > span { height: 24px; font-size: 12px; padding: 0 10px; }
.fnote { font: 400 12.5px/18px var(--font-text); color: var(--text-3); margin: 12px 4px 0; }

/* ---------- menu bar and system menus (drawn by macOS: system font, material, accent) ---------- */
.screen { position: relative; width: 1440px; height: 900px; overflow: hidden; background: var(--desk); }
.screen.crop { width: 720px; height: 520px; }
.menubar { position: absolute; left: 0; right: 0; top: 0; height: 24px; z-index: 40; display: flex; align-items: center; padding: 0 8px; background: var(--menubar); color: var(--menubar-text); font: 400 13px/1 var(--font-system); }
.menubar.tall { height: 32px; }
.mi { position: relative; height: 22px; padding: 0 9px; border-radius: 5px; display: flex; align-items: center; white-space: nowrap; }
.mi.app { font-weight: 700; }
.mi.open { background: var(--menubar-open); }
.mi.sys i { width: 13px; height: 13px; border-radius: 4px; border: 1.5px solid currentColor; opacity: 0.75; }
.mb-right { margin-left: auto; display: flex; align-items: center; gap: 16px; padding-right: 8px; white-space: nowrap; }
.status { display: grid; place-items: center; }
.menu { position: absolute; left: 0; top: 24px; min-width: 248px; padding: 5px; border-radius: 10px; background: var(--menu-bg); box-shadow: 0 0 0 0.5px var(--menu-line), 0 14px 36px #00000040, 0 2px 8px #0000001F; font-weight: 400; z-index: 50; }
.it { height: 22px; display: flex; align-items: center; padding: 0 12px 0 20px; border-radius: 5px; }
.it .k { margin-left: auto; padding-left: 32px; color: var(--menu-key); letter-spacing: 0.06em; }
.it.hi { background: var(--menu-hi); color: #FFFFFF; }
.it.hi .k { color: #FFFFFFD9; }
.it.dis { color: var(--menu-dim); }
.sep { height: 1px; margin: 5px 12px; background: var(--menu-sep); }

/* ---------- notch ---------- */
.ghost { position: absolute; left: 160px; top: 100px; width: 1120px; height: 720px; border-radius: 16px; background: var(--ghost); box-shadow: var(--win-shadow); }
.ghost .lights { top: 20px; }
.ghost .gl { position: absolute; left: 40px; height: 10px; border-radius: 5px; background: var(--ghost-line); }
.notch { position: absolute; top: 0; z-index: 60; color: var(--text); }
.notch > svg { position: absolute; inset: 0; display: block; }
.notch .hair { stroke: var(--notch-hair); stroke-width: 1; }
.notch.hw .hair { stroke: none; }
.nshadow { position: absolute; top: 0; bottom: 0; box-shadow: 0 16px 40px #00000059, 0 3px 10px #00000033; }
.notch.hw .nshadow { display: none; }
.nin { position: absolute; top: 0; bottom: 0; }
.ear { position: absolute; top: 0; height: 32px; width: 44px; display: grid; place-items: center; }
.ear.l { left: 0; } .ear.r { right: 0; }
.ear.wide { width: 150px; display: flex; align-items: center; gap: 8px; padding: 0 18px; font: 400 11.5px/1 var(--font-mono); color: var(--text-2); }
.ear.r.wide { justify-content: flex-end; color: var(--icon); }
.count { font: 500 12px/1 var(--font-mono); color: var(--text); }
.ev { position: absolute; left: 20px; right: 20px; top: 46px; display: flex; align-items: center; gap: 12px; }
.evt { flex: 1; min-width: 0; display: flex; flex-direction: column; gap: 3px; }
.evt b { font: 600 14px/18px var(--font-text); }
.evt span { font: 400 12.5px/17px var(--font-text); color: var(--text-2); white-space: nowrap; overflow: hidden; text-overflow: ellipsis; }
.evt .mono { font: 400 12px/16px var(--font-mono); }
.npill { height: 28px; padding: 0 12px; border-radius: 999px; background: var(--raised); display: inline-flex; align-items: center; gap: 6px; font: 500 12.5px/1 var(--font-text); color: var(--text); flex: none; }
.npill.light { background: var(--primary); color: var(--on-primary); }
.ncard { background: var(--paper); border-radius: 16px; padding: 12px; display: flex; flex-direction: column; gap: 10px; }
.ncard.ring { box-shadow: inset 0 0 0 1.5px var(--accent); }
.notch > .nin > .ncard { position: absolute; left: 8px; right: 8px; top: 40px; }
.ncard.inline { flex-direction: row; align-items: center; gap: 12px; padding: 10px 10px 10px 12px; }
.nh { display: flex; align-items: center; gap: 10px; }
.nh b { font: 600 14px/18px var(--font-text); }
.nm { font: 400 11.5px/1 var(--font-mono); color: var(--text-3); }
.nh .nm { margin-left: auto; }
.ncard .cmd { flex: none; height: 34px; background: var(--raised); }
.na { display: flex; align-items: center; justify-content: flex-end; gap: 18px; }
.nx { position: absolute; left: 8px; right: 8px; top: 38px; display: flex; flex-direction: column; gap: 6px; }
.nl { font: 500 11.5px/16px var(--font-mono); color: var(--text-3); padding: 6px 6px 2px; }
.nl.accent { color: var(--accent-text); }
.nrow { height: 40px; display: flex; align-items: center; gap: 12px; padding: 0 6px 0 8px; }
.nrow b { font: 600 13.5px/1 var(--font-text); }
.nrow .npill { margin-left: auto; }
.reply { margin-top: 6px; height: 44px; border-radius: 20px; background: var(--paper); display: flex; align-items: center; gap: 10px; padding: 0 6px 0 12px; font: 400 13.5px/1 var(--font-text); color: var(--text-3); }
.send { margin-left: auto; width: 32px; height: 32px; border-radius: 50%; background: var(--primary); color: var(--on-primary); opacity: 0.38; display: grid; place-items: center; }
.fpill { position: absolute; top: 30px; left: 50%; transform: translateX(-50%); height: 34px; padding: 0 14px 0 8px; border-radius: 17px; background: var(--raised); color: var(--text); display: flex; align-items: center; gap: 8px; box-shadow: inset 0 0 0 0.5px var(--pill-edge), var(--pill-shadow); z-index: 60; }
.fpill b { font: 600 13px/1 var(--font-text); }
.vsep { width: 1px; height: 14px; background: var(--line-soft); margin: 0 2px; }

/* ---------- Dock (system chrome; only the icon and the badge label are Tjommie's) ---------- */
.dock { position: absolute; left: 50%; bottom: 6px; transform: translateX(-50%); height: 80px; padding: 8px 10px; border-radius: 24px; background: var(--dock); box-shadow: inset 0 0 0 0.5px var(--dock-edge), 0 10px 30px #00000033; display: flex; align-items: center; gap: 6px; }
.dk { position: relative; width: 64px; height: 64px; display: grid; place-items: center; flex: none; }
.dk > i { width: 52px; height: 52px; border-radius: 12px; background: var(--c); box-shadow: 0 2px 4px #0000001F; }
.dk.a { --c: linear-gradient(160deg, #C9CED4, #9AA1A9); }
.dk.b { --c: linear-gradient(160deg, #D9D3C7, #B3AA99); }
.dk.c { --c: linear-gradient(160deg, #A7B3AE, #7E8C86); }
.dk.d { --c: linear-gradient(160deg, #C7C0CF, #9C93A8); }
.dk.e { --c: linear-gradient(160deg, #CFCFCB, #A9A9A4); }
.appicon { width: 52px; height: 52px; display: block; border-radius: 12px; box-shadow: 0 2px 4px #0000001F; }
.badge { position: absolute; top: 1px; right: 0; min-width: 22px; height: 22px; padding: 0 6px; border-radius: 11px; background: #FF3B30; color: #FFFFFF; font: 600 13px/22px var(--font-system); text-align: center; box-shadow: 0 1px 3px #00000040; }
.dk > i.run { position: absolute; bottom: -6px; left: 50%; width: 4px; height: 4px; margin-left: -2px; border-radius: 50%; background: var(--run); }
.dsep { width: 1px; height: 48px; background: var(--dock-sep); margin: 0 4px; }
.tip { position: absolute; bottom: calc(100% + 18px); left: 50%; transform: translateX(-50%); padding: 4px 10px; border-radius: 7px; background: var(--dock-tip); color: var(--dock-tip-text); font: 400 13px/16px var(--font-system); white-space: nowrap; box-shadow: 0 0 0 0.5px var(--menu-line), 0 6px 16px #00000033; }

/* ---------- type scale table ---------- */
.typescale { margin-top: 36px; max-width: 1180px; }
.typescale h4 { font: 500 12px/16px var(--font-mono); color: #5F6164; margin-bottom: 10px; }
.typescale p { font: 400 14px/21px var(--font-text); color: #4A4C50; margin-top: 12px; }
.metrics td.chg { font-weight: 600; }
`;

const html = `<!doctype html>
<html lang="en">
<head>
<meta charset="utf-8">
<meta name="viewport" content="width=device-width, initial-scale=1">
<title>Tjommie on macOS: Aegis wireframes</title>
<style>${css}</style>
</head>
<body>
<svg width="0" height="0" style="position:absolute" aria-hidden="true"><defs>${defs}</defs></svg>
<main class="page">
<header class="intro">
  <h1>Tjommie on macOS: Aegis</h1>
  <p>High-fidelity wireframes. Aegis stays the default theme and moves into native Mac chrome. Each window is 1440 by 900, light on the left and dark on the right. Static HTML with no JavaScript; the fonts load from tjommie-rs/design/fonts and the icons and agents are the shipped SVGs. Generated by build.mjs in this folder.</p>
  <div class="facts">
    <div><h4>Mac metrics (proposed overrides of aegis.json)</h4>
      <table class="metrics"><tr><th></th><th>Windows, shipped</th><th>macOS</th></tr>
      <tr><td>Title bar</td><td>32 px strip, 46 px caption buttons on the right</td><td>None; traffic lights in the sidebar at x 20, y 26</td></tr>
      <tr><td>Panes</td><td>Inset 12, radius 28</td><td>Inset 6, radius 10, concentric with the 16 px window</td></tr>
      <tr><td>Sidebar</td><td>272 wide; rows 40 and 36</td><td>264 wide, room for This Mac, the Settings gear and New agent; rows 30 (Settings 28)</td></tr>
      <tr><td>Text</td><td>ui 14, body 14.5, nav 15</td><td>ui 13, body 14, nav 13.5, labels 11.5; the full scale is below</td></tr>
      <tr><td>Controls</td><td>36 to 40, icons 20</td><td>28 to 32, icons 16 to 17</td></tr>
      <tr><td>Composer</td><td>Radius 24</td><td>Radius 18, max 752 wide</td></tr></table></div>
    <div><h4>Who draws what</h4><ul>
      <li>GPUI draws every pixel inside the window: panes, cards, type, agents and the traffic lights' position (TitlebarOptions). All solid fills, borders and box shadows, as on Windows.</li>
      <li>macOS draws the window corner and shadow, the traffic lights, the menu bar, every menu, the status item's tint, notifications and the Dock.</li>
      <li>No blur inside the window. GPUI on the Mac can only blur the desktop behind the whole window; that is the Glass theme's job, not Aegis's.</li>
      <li>The notch is a second, transparent GPUI window; its shape is a painted path.</li>
    </ul></div>
  </div>
  <div class="typescale"><h4>Mac type scale (proposed; the same data is in mac-type-scale.json)</h4>
    ${typeTable}
    <p>Size and line height in px at 1x (points on the Mac). Fonts, weights, tracking and widths stay as in aegis.json; bold cells change. The roles marked not drawn here follow the phone's display sizes, which are already tuned for a denser screen. aegis.json is not edited; the plan covers that change.</p></div>
</header>
${frames.join("\n")}
</main>
</body>
</html>
`;

writeFileSync(join(here, "index.html"), html);
writeFileSync(join(here, "mac-type-scale.json"), `${JSON.stringify({
  $description: "Proposed macOS type scale for the Aegis theme. Same roles, fonts, weights, tracking and widths as type.desktop in tjommie-rs/design/themes/aegis.json; only size and lineHeight change (px at 1x, points on the Mac). Generated by design/macos/aegis/build.mjs. Not yet applied to aegis.json; the macOS plan covers that change.",
  type: { mac: macScale },
}, null, 2)}\n`);
console.log(`index.html: ${(html.length / 1024).toFixed(0)} KB; mac-type-scale.json: ${MAC_TYPE.length} roles`);
