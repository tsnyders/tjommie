// Builds the Glass theme wireframes in this folder: `node design/macos/glass/build.mjs`.
// Writes index.html and direction-1..3.html: static pages, CSS inline, no JavaScript.
// Icons and agent avatars are read from tjommie-rs/design/icons and inlined as an SVG sprite.

import { readFileSync, writeFileSync, readdirSync } from 'node:fs';
import { liquidTokens } from '../liquid/recipes.mjs';
import { dirname, join } from 'node:path';
import { fileURLToPath } from 'node:url';

const here = dirname(fileURLToPath(import.meta.url));
const repo = join(here, '..', '..', '..');
const ICON_DIR = join(repo, 'tjommie-rs/design/icons/i/175');
const BOT_DIR = join(repo, 'tjommie-rs/design/icons/bot');
const FONTS = '../../../tjommie-rs/design/fonts/';

// ---------- icons and avatars ----------

const ICONS = Object.fromEntries(
  readdirSync(ICON_DIR)
    .filter((f) => f.endsWith('.svg'))
    .map((f) => {
      const inner = readFileSync(join(ICON_DIR, f), 'utf8')
        .replace(/^[\s\S]*?<svg[^>]*>/, '')
        .replace(/<\/svg>\s*$/, '')
        .replace(/#000/g, 'currentColor');
      return [f.slice(0, -4), inner];
    }),
);
const used = new Set();
const ic = (name, cls = '') => {
  if (!ICONS[name]) throw new Error(`no icon ${name}`);
  used.add(name);
  return `<svg class="ic ${cls}" aria-hidden="true"><use href="#i-${name}"/></svg>`;
};
const sprite = () =>
  `<svg width="0" height="0" style="position:absolute" aria-hidden="true">${[...used]
    .map((n) => `<symbol id="i-${n}" viewBox="0 0 24 24">${ICONS[n]}</symbol>`)
    .join('')}</svg>`;

const shape = (s) => {
  const d = (f) => readFileSync(join(BOT_DIR, s, f), 'utf8').match(/ d="([^"]+)"/)[1];
  const eyes = d('eyes.svg');
  const ys = eyes.match(/[\d.]+/g).map(Number).filter((_, i) => i % 2);
  return { body: d('body.svg'), eyes, cy: (Math.min(...ys) + Math.max(...ys)) / 2 };
};
// The README's agents in the Aegis colours and shapes, as on the Aegis Mac canvas.
const BOTS = {
  Forge: { c: '#3C75E5', ...shape('hexagon') },
  Scout: { c: '#159187', ...shape('blob') },
  Quill: { c: '#8252D7', ...shape('droplet') },
  Atlas: { c: '#2E944E', ...shape('triangle') },
};
// Poses are static, so a still frame reads: working eyes narrow about their own centre and look aside, "needs you" eyes look up.
const pose = (b, p) =>
  p === 'work' ? ` transform="translate(1.5 ${(b.cy * 0.45).toFixed(2)}) scale(1 .55)"` : p === 'need' ? ' transform="translate(0 -2.5)"' : '';
const av = (name, size, p = '') => {
  const b = BOTS[name];
  return `<svg class="av" width="${size}" height="${size}" viewBox="0 0 40 40" role="img" aria-label="${name}"><path d="${b.body}" fill="${b.c}"/><path d="${b.eyes}"${pose(b, p)} fill="none" stroke="#fff" stroke-width="3" stroke-linecap="round"/></svg>`;
};

// ---------- shared content (the README fixtures) ----------

const ib = (name, cls = '') => `<span class="ib ${cls}">${ic(name)}</span>`;
const tl = `<div class="tl" aria-label="Close, minimise, zoom"><i class="c"></i><i class="m"></i><i class="z"></i></div>`;
const caps = `<div class="caps" aria-label="Minimise, maximise, close"><span>${ic('minus')}</span><span>${ic('square', 'max')}</span><span class="x">${ic('x')}</span></div>`;

const NAV = [
  ['bot', 'Agents'],
  ['messages-square', 'Rooms'],
  ['folder-git-2', 'Projects'],
  ['calendar-clock', 'Routines'],
  ['settings', 'Settings'],
];
const nav = (on) =>
  NAV.map(([i, t]) => `<div class="row${t === on ? ' on' : ''}">${ic(i)}<span>${t}</span></div>`).join('');

const RECENTS = ['Quill', 'Atlas', 'Scout', 'Forge', 'Everyone', 'Release crew'];
const recents = (on, size, scene) =>
  RECENTS.map((n) => {
    const pose = n === 'Atlas' ? 'need' : n === 'Scout' || (n === 'Quill' && scene === 'main') ? 'work' : '';
    const lead = BOTS[n] ? av(n, size, pose) : ic('messages-square');
    const tail = n === 'Atlas' ? '<i class="dot" aria-label="Needs you"></i>' : '';
    return `<div class="row${n === on ? ' on' : ''}">${lead}<span>${n}</span>${tail}</div>`;
  }).join('');

const SECTIONS = [
  ['sliders-horizontal', 'General'],
  ['palette', 'Appearance'],
  ['bell', 'Notifications'],
  ['file', 'Files'],
  ['mic', 'Voice'],
  ['key-round', 'Logins'],
  ['bot', 'Agents'],
  ['user-round', 'Accounts'],
  ['chart-column', 'Usage'],
  ['smartphone', 'Devices'],
  ['stethoscope', 'Diagnostics'],
  ['info', 'About'],
];
const sectionRows = () =>
  SECTIONS.map(([i, t]) => `<div class="row${t === 'Appearance' ? ' on' : ''}">${ic(i)}<span>${t}</span></div>`).join('');

const you = (time, text) =>
  `<div class="msg you"><div class="meta"><b>You</b><time>${time}</time></div><div class="bubble">${text}</div></div>`;
const tool = (icon, name, arg, state) =>
  `<div class="tool ${state}">${ic(state === 'run' ? 'loader-circle' : icon)}<span>${name}</span><code>${arg}</code>${state === 'done' ? ic('check', 'ok') : ''}</div>`;
const botMsg = (name, time, body, avs, pose = '') =>
  `<div class="msg bot"><div class="meta">${av(name, avs, pose)}<b>${name}</b><time>${time}</time></div>${body}</div>`;

const threadQuill = (avs, earlier = false) =>
  (earlier
    ? `<div class="day">Today 10:31</div>${you('10:31', 'Start the Orders app and keep it running.')}${botMsg('Quill', '10:31', tool('terminal', 'Ran', 'npm start', 'done') + '<p>Started. The Orders page is served on 127.0.0.1:59749.</p>', avs)}${you('10:36', 'Is the repository clean?')}${botMsg('Quill', '10:36', tool('git-branch', 'Ran', 'git status', 'done') + '<p>Yes. It is on main with one commit, and nothing has changed.</p>', avs)}`
    : '') +
  `<div class="day">Today 10:42</div>` +
  you('10:42', 'Open the Orders page and summarise it.') +
  botMsg(
    'Quill',
    '10:42',
    tool('globe', 'browser_navigate', '127.0.0.1:59749', 'done') +
      tool('eye', 'browser_snapshot', 'Example Orders', 'done') +
      '<p>The Orders page is open. It lists three orders: 1041 for Harbour Books at $128.00, 1042 for Lantern Cafe at $64.50, and 1043 for North Pier Tackle at $212.25.</p>',
    avs,
  ) +
  you('10:44', 'Which one is the largest, and what do they come to together?') +
  botMsg(
    'Quill',
    '10:44',
    tool('eye', 'browser_snapshot', 'Total column', 'run') +
      '<p>1043 for North Pier Tackle is the largest, at $212.25. Together the three orders come to<span class="caret"></span></p>',
    avs,
    'work',
  );

const needChip = `<span class="chip need">Needs you</span>`;
const approval = (kbd = '⌘↩') =>
  `<div class="appr"><div class="ah"><b>Run git status</b><span class="sp"></span><span class="mono mut">Autonomy: Ask</span>${needChip}</div>` +
  `<div class="ab"><div class="cmd">${ic('terminal')}<code>git status</code></div><span class="u">Deny</span><span class="u">Always allow</span><span class="pri">Approve<kbd>${kbd}</kbd></span></div>` +
  `<div class="af">Always allow saves <code>Bash(git status:*)</code>, for Atlas only</div></div>`;

const threadAtlas = (avs, earlier = false, card = true) =>
  (earlier
    ? `<div class="day">Today 10:47</div>${you('10:47', 'Which branch is the Orders app on?')}${botMsg('Atlas', '10:47', '<p>It is on main, with one commit. Nothing is waiting to be pushed.</p>', avs)}`
    : '') +
  `<div class="day">Today 10:51</div>` +
  you('10:51', 'Please check the repository status') +
  botMsg('Atlas', '10:51', `<p>I will look at the repository first.</p>${card ? approval() : ''}`, avs, 'need');

const composer = (bot, { wait = false, stop = false } = {}) =>
  `<div class="comp">${wait ? `<div class="hint"><i class="dot"></i>${bot} is waiting for your approval</div>` : ''}<div class="ph">Message ${bot}</div>` +
  `<div class="ctl"><span class="cb">${ic('plus')}</span><span class="cb">${ic('at-sign')}</span><span class="model"><span>Claude</span><b>Sonnet (latest)</b>${ic('chevron-down', 'sm')}</span><span class="sp"></span><span class="cb">${ic('mic')}</span><span class="send${stop ? ' stop' : ''}">${ic(stop ? 'square' : 'arrow-up')}</span></div></div>`;

const browserInner = () =>
  `<div class="ptabs"><span class="ptab">${ic('globe')}<span>Example Orders</span>${ic('x', 'sm')}</span><span class="padd">${ic('plus')}</span></div>` +
  `<div class="addr">${ib('arrow-left')}${ib('arrow-right')}${ib('rotate-cw')}<div class="url">${ic('lock', 'sm')}<span>http://127.0.0.1:59749/</span></div>${ib('key-round')}</div>` +
  `<div class="using">${av('Quill', 20, 'work')}<span>Quill is using this browser</span><span class="sp"></span><span class="live"><i></i>Live</span><span class="b2">Take control</span></div>` +
  `<div class="page"><h1>Example Orders</h1><table><tr><th>Order</th><th>Customer</th><th>Total</th></tr><tr><td>1041</td><td>Harbour Books</td><td>$128.00</td></tr><tr><td>1042</td><td>Lantern Cafe</td><td>$64.50</td></tr><tr><td>1043</td><td>North Pier Tackle</td><td>$212.25</td></tr></table></div>`;

const detailsInner = (size) =>
  `<div class="dh">${av('Atlas', size, 'need')}<div><b>Atlas</b><span>Claude Code</span></div></div><div class="kv">` +
  [
    ['Provider', 'Claude'],
    ['Model', 'Sonnet (latest)'],
    ['Autonomy', 'Always ask'],
    ['Routine', 'No routine'],
    ['Rooms', 'Everyone, Release crew'],
  ]
    .map(([k, v]) => `<div><span>${k}</span><b>${v}</b></div>`)
    .join('') +
  `<div class="acc"><span>Waiting for you</span><b>Run git status</b></div></div>`;

const seg = (items, on) => `<div class="seg">${items.map((t) => `<span${t === on ? ' class="on"' : ''}>${t}</span>`).join('')}</div>`;
const srow = (label, help, control) =>
  `<div class="srow"><div class="lbl"><b>${label}</b>${help ? `<small>${help}</small>` : ''}</div>${control}</div>`;
const slider = (pct) =>
  `<div class="slider"><span>Less</span><div class="track"><i style="width:${pct}%"></i><b style="left:${pct}%"></b></div><span>More</span></div>`;
const toggle = `<span class="toggle" role="switch" aria-checked="true"></span>`;
const tiles = (dir) =>
  `<div class="tiles"><div class="tile"><div class="mini aegis"><i class="w"><i class="m1"></i><i class="m2"></i></i></div><span>Aegis</span></div>` +
  `<div class="tile on"><div class="mini glass ${dir}"><i class="w"><i class="m1"></i><i class="m2"></i><i class="m3"></i></i></div><span>${ic('check', 'sm')}Glass</span></div></div>`;

const settingsGroups = (dir, glassRows) =>
  `<div class="grp">${srow('Theme', 'Glass is frosted on macOS and Mica on Windows 11. Aegis stays solid stone.', tiles(dir))}` +
  srow('Mode', 'System follows macOS.', seg(['Light', 'Dark', 'System'], 'System')) +
  glassRows +
  `</div><div class="grp">` +
  srow('Text size', 'System follows your device’s default text size. Larger choices also give controls more room.', seg(['System', 'Large', 'Larger'], 'System')) +
  srow('Spacing', 'Compact brings cards and settings rows closer together. Phone touch targets keep their size.', seg(['Comfortable', 'Compact'], dir === 'd1' ? 'Compact' : 'Comfortable')) +
  `</div>`;

// ---------- direction 1: Vellum ----------

const d1Side = (pc, on, scene) =>
  `<aside class="side">${pc ? '' : tl}<div class="wm">Tjommie</div><nav>${nav(on)}</nav><div class="sec">Recents</div>${recents(scene === 'main' ? 'Quill' : scene === 'appr' ? 'Atlas' : '', 18, scene)}<div class="row more"><span>View all</span>${ic('chevron-right', 'sm')}</div>` +
  `<div class="foot"><div class="host">${ic('monitor')}<span>This PC</span>${ic('chevron-down', 'sm')}</div><span class="sp"></span><div class="new">${ic('plus')}New agent</div></div></aside>`;

const d1 = (mode, scene, pc = false) => {
  if (scene === 'set') {
    return `<div class="win d1 ${mode}">${pc ? caps : ''}<aside class="side">${pc ? '' : tl}<div class="back">${ic('chevron-left')}<span>Settings</span></div><div class="search">${ic('search')}<span>Search settings</span></div>${sectionRows()}</aside>` +
      `<section class="main"><header class="tb"><div class="left">${ib('chevron-left')}${ib('chevron-right', 'off')}<b class="title">Appearance</b></div></header>` +
      `<div class="scroll"><div class="setcol">${settingsGroups('d1', srow('Sidebar glass', 'How much of the desktop shows through the sidebar. With Reduce transparency on in macOS, the sidebar turns solid.', slider(58)))}</div></div></section></div>`;
  }
  const main = scene === 'main';
  const who = main
    ? `${av('Quill', 26, 'work')}<div class="who"><b>Quill</b><span>Claude · Sonnet (latest)</span></div><span class="chip work">Working</span>`
    : `${av('Atlas', 26, 'need')}<div class="who"><b>Atlas</b><span>Claude · Sonnet (latest)</span></div>${needChip}`;
  return `<div class="win d1 ${mode}">${pc ? caps : ''}${d1Side(pc, '', scene)}<section class="main">` +
    `<header class="tb"><div class="left">${who}<span class="sp"></span>${ib('pause')}${ib('sliders-horizontal')}${ib('ellipsis')}</div>` +
    `<div class="right">${seg(['Details', 'Browser'], main ? 'Browser' : 'Details')}<span class="sp"></span>${ib('maximize-2')}${ib('panel-right', 'on')}</div></header>` +
    `<div class="body"><div class="chat"><div class="thread">${main ? threadQuill(18) : threadAtlas(18)}</div>${main ? composer('Quill', { stop: true }) : composer('Atlas', { wait: true, stop: true })}</div>` +
    `<div class="insp${main ? '' : ' details'}">${main ? browserInner() : detailsInner(44)}</div></div></section></div>`;
};

// ---------- direction 2: Kiln (the owner's choice, refined to the Aegis Mac decisions) ----------

// Kiln's colours, [hex, alpha]: one source for the CSS, the contrast check and kiln-tokens.json.
// Role names match tjommie-rs/design/themes/aegis.json; `glass` holds the roles only Kiln has.
// The warmed frame keeps its colour and is as opaque as the inactive frame (0.86, not the resting frame's 0.78): the
// app draws the Recents label, a PC's via line, hovered rows and the needs-you dot straight on it, and at 0.78 a
// black or white wallpaper pulled them under AA (0.7.1, K0.2). Dark selection is 0.1 so the dot clears 3:1 on a
// selected row.
// A meter (a usage or spending bar) fills with `ink.mid`, which nothing else draws with, and with `accent.meter` once
// it is near full. The needs-you dot's `accent.marker` could not do both: in light the dot must be dark to show on the
// frame, and a bar that dark is 1.55:1 from a normal one. The two fills are 3:1 apart and 3:1 from the track (0.7.1).
const K = {
  light: {
    surface: { background: ['#EDE2CD', 0.78], paper: ['#FCF9F3', 0.8], card: ['#FFFFFF', 0.96], raisedClear: ['#FFFFFF', 0], frame: ['#EDE2CD', 0.78], panel: ['#FCF9F3', 0.8], raised: ['#FFFFFF', 0.96], sunk: ['#5A4628', 0.08] },
    ink: { base: '#1F1B15', mid: '#2A251D', muted: '#5C5449', hover: '#2E2820' },
    line: { base: ['#46321A', 0.14], soft: ['#46321A', 0.22], field: '#857C70' },
    accent: { base: '#B57A1F', text: '#895709', tint: '#F5E8D2', marker: '#774D13', meter: '#A0691A' },
    text: { tertiary: '#443D34', primary: '#1F1B15', secondary: '#40392F' },
    on: { ink: '#F2F2EF', accent: '#FFFFFF', primary: '#F2F2EF' },
    state: { hover: ['#1F1B15', 0.05], sunkHover: ['#5A4628', 0.12], panelHover: ['#FFFFFF', 0.5], pressed: ['#1F1B15', 0.09], focus: '#1F1B15' },
    overlay: { scrim: ['#1F1B15', 0.38], highlight: ['#FFFFFF', 0.95] },
    avatar: { eye: '#FFFFFF', sweep: '#FFFFFF' },
    brand: { markStart: '#5A5C60', markEnd: '#191A1C', markEye: '#F2F2EF' },
    icon: { base: '#4A4339', muted: '#6B6357' },
    action: { primary: '#191A1C' },
    danger: { text: '#A62B25' },
    glass: { frameNeed: ['#F0CF96', 0.86], frameInactive: ['#EDE2CD', 0.86], selection: ['#FFFFFF', 0.8], edge: ['#FFFFFF', 0.95], needGlow: ['#B57A1F', 0.55] },
  },
  dark: {
    surface: { background: ['#1C160E', 0.78], paper: ['#2A241B', 0.74], card: ['#3A3227', 0.96], raisedClear: ['#3A3227', 0], frame: ['#1C160E', 0.78], panel: ['#2A241B', 0.74], raised: ['#3A3227', 0.96], sunk: ['#000000', 0.22] },
    ink: { base: '#F2EDE4', mid: '#DAD2C5', muted: '#B5AB9C', hover: '#E2DBD0' },
    line: { base: ['#FFECC8', 0.1], soft: ['#FFECC8', 0.16], field: '#8A8175' },
    accent: { base: '#DDA351', text: '#DDA351', tint: '#3B2C17', marker: '#DDA351', meter: '#A0691A' },
    text: { tertiary: '#CFC7BA', primary: '#F2EDE4', secondary: '#DAD2C5' },
    on: { ink: '#141412', accent: '#141412', primary: '#141412' },
    state: { hover: ['#F2EDE4', 0.06], sunkHover: ['#000000', 0.3], panelHover: ['#FFF0D7', 0.06], pressed: ['#F2EDE4', 0.1], focus: '#F2EDE4' },
    overlay: { scrim: ['#000000', 0.55], highlight: ['#FFF0D7', 0.16] },
    avatar: { eye: '#FFFFFF', sweep: '#FFFFFF' },
    brand: { markStart: '#F5F5F3', markEnd: '#ABABA7', markEye: '#141412' },
    icon: { base: '#D3CABC', muted: '#A89E90' },
    action: { primary: '#F2EDE4' },
    danger: { text: '#E8807C' },
    glass: { frameNeed: ['#3A270D', 0.86], frameInactive: ['#1C160E', 0.86], selection: ['#FFF0D7', 0.1], edge: ['#FFF0D7', 0.16], needGlow: ['#DDA351', 0.38] },
  },
};
// The first Kiln, for the before-and-after: its frame, warmed frame and the grey it used for labels on the frame.
const K_BEFORE = { light: { frame: ['#E2D3B8', 0.52], frameNeed: ['#ECC480', 0.6], label: '#6F675B' }, dark: { frame: ['#1A140C', 0.56], frameNeed: ['#40280A', 0.64], label: '#A99F91' } };

const cv = (v) => (Array.isArray(v) ? v : [v, 1]);
const hx = (h) => [1, 3, 5].map((i) => parseInt(h.slice(i, i + 2), 16) / 255);
const toHex = (rgb) => '#' + rgb.map((c) => Math.round(c * 255).toString(16).padStart(2, '0')).join('').toUpperCase();
const cssColor = (v) => {
  const [h, a] = cv(v);
  return a === 1 ? h : `rgba(${hx(h).map((c) => Math.round(c * 255)).join(',')},${a})`;
};
const tokenHex = (v) => {
  const [h, a] = cv(v);
  return a === 1 ? h : h + Math.round(a * 255).toString(16).padStart(2, '0').toUpperCase();
};
const pct = (v) => `${Math.round(cv(v)[1] * 100)} %`;
// Fills blend in sRGB, as the browser draws this page.
const blend = (top, under) => {
  const [h, a] = cv(top);
  return hx(h).map((c, i) => a * c + (1 - a) * under[i]);
};
const lin = (c) => (c <= 0.04045 ? c / 12.92 : ((c + 0.055) / 1.055) ** 2.4);
const lum = (rgb) => 0.2126 * lin(rgb[0]) + 0.7152 * lin(rgb[1]) + 0.0722 * lin(rgb[2]);
const ratio = (a, b) => {
  const [x, y] = [lum(a), lum(b)].sort((p, q) => q - p);
  return (x + 0.05) / (y + 0.05);
};
// The worst contrast of a text colour on a stack of fills (bottom first) over any backdrop. Every wallpaper, once
// blurred, lies between pure black and pure white, and every fill here is lighter or darker than its text, so those
// two backdrops bound the result.
const worstOn = (text, stack) =>
  Math.min(...[[0, 0, 0], [1, 1, 1]].map((b) => ratio(hx(text), stack.reduce((under, fill) => blend(fill, under), b))));

// Reduce transparency: the same colours, opaque. The warmed frame keeps its look by blending once onto the frame.
const solidOf = (mode) => {
  const t = K[mode];
  const s = (v) => cv(v)[0];
  return {
    surface: { background: s(t.surface.background), paper: s(t.surface.paper), card: s(t.surface.card), frame: s(t.surface.frame), panel: s(t.surface.panel), raised: s(t.surface.raised) },
    glass: { frameNeed: toHex(blend(t.glass.frameNeed, hx(s(t.surface.frame)))), frameInactive: s(t.surface.frame) },
  };
};
const at = (obj, path) => path.split('.').reduce((o, k) => (o == null ? undefined : o[k]), obj);
const resolve = (mode, path, solid = false) => (solid ? at(solidOf(mode), path) : undefined) ?? at(K[mode], path);

const CHECKS = [
  ['Sidebar names and rows', 'text.primary', ['surface.frame'], 4.5],
  ['Recents label, View all, Local', 'text.secondary', ['surface.frame'], 4.5],
  ['Sidebar icons', 'icon.base', ['surface.frame'], 3],
  ['Selected sidebar row', 'text.primary', ['surface.frame', 'glass.selection'], 4.5],
  ['Sidebar labels, warmed frame', 'text.secondary', ['glass.frameNeed'], 4.5],
  ['Sidebar icons, warmed frame', 'icon.base', ['glass.frameNeed'], 3],
  ['Messages on a panel', 'text.primary', ['surface.frame', 'surface.paper'], 4.5],
  ['Tool rows on a panel', 'text.secondary', ['surface.frame', 'surface.paper'], 4.5],
  ['Times and the model line', 'text.tertiary', ['surface.frame', 'surface.paper'], 4.5],
  ['Times, panel on the warmed frame', 'text.tertiary', ['glass.frameNeed', 'surface.paper'], 4.5],
  ['Tool and toolbar icons', 'icon.muted', ['surface.frame', 'surface.paper'], 3],
  ['Needs-you dot', 'accent.marker', ['surface.frame', 'surface.paper'], 3],
  ['Your message bubble', 'text.primary', ['surface.frame', 'surface.paper', 'surface.sunk'], 4.5],
  ['Address bar, command field', 'text.secondary', ['surface.frame', 'surface.paper', 'surface.sunk'], 4.5],
  ['Notes on cards and the composer', 'text.tertiary', ['surface.frame', 'surface.paper', 'surface.raised'], 4.5],
  ['Needs you chip', 'accent.text', ['surface.frame', 'surface.paper', 'accent.tint'], 4.5],
  // 0.7.1, K0.2: what the app draws straight on the warmed frame, on the inactive frame and on the selected row.
  ['Recents label and the via line, warmed frame', 'text.tertiary', ['glass.frameNeed'], 4.5],
  ['The via line, hovered, warmed frame', 'text.tertiary', ['glass.frameNeed', 'state.hover'], 4.5],
  ['View all, hovered, warmed frame', 'text.secondary', ['glass.frameNeed', 'state.hover'], 4.5],
  ['Sidebar icons, hovered, warmed frame', 'icon.base', ['glass.frameNeed', 'state.hover'], 3],
  ['Needs-you dot, warmed frame', 'accent.marker', ['glass.frameNeed'], 3],
  ['Needs-you dot on a hovered row, warmed frame', 'accent.marker', ['glass.frameNeed', 'state.hover'], 3],
  ['Needs-you dot on the selected row, warmed frame', 'accent.marker', ['glass.frameNeed', 'glass.selection'], 3],
  ['A mention in your own post, warmed frame', 'accent.text', ['glass.frameNeed', 'surface.panel', 'surface.sunk'], 4.5],
  ['Needs-you dot on the selected row', 'accent.marker', ['surface.frame', 'glass.selection'], 3],
  ['Recents label and the via line, inactive window', 'text.tertiary', ['glass.frameInactive'], 4.5],
  ['View all, hovered, inactive window', 'text.secondary', ['glass.frameInactive', 'state.hover'], 4.5],
  ['Sidebar icons, inactive window', 'icon.base', ['glass.frameInactive'], 3],
  ['Needs-you dot, inactive window', 'accent.marker', ['glass.frameInactive'], 3],
  ['Needs-you dot on the selected row, inactive window', 'accent.marker', ['glass.frameInactive', 'glass.selection'], 3],
  // 0.7.1: a meter's two fills on its track, on a card and on the panel.
  ['Near-full meter on its track, on a card', 'accent.meter', ['surface.frame', 'surface.paper', 'surface.raised', 'surface.sunk'], 3],
  ['Meter on its track, on a card', 'ink.mid', ['surface.frame', 'surface.paper', 'surface.raised', 'surface.sunk'], 3],
  ['Near-full meter on its track, on the panel', 'accent.meter', ['surface.frame', 'surface.paper', 'surface.sunk'], 3],
];
const CONTRAST = CHECKS.map(([label, text, stack, min]) => {
  const v = (mode, solid) => worstOn(cv(resolve(mode, text, solid))[0], stack.map((p) => resolve(mode, p, solid)));
  return { label, text, on: stack, min, light: v('light', false), dark: v('dark', false), lightSolid: v('light', true), darkSolid: v('dark', true) };
});
// The one check this file keeps: a Kiln colour that falls below AA stops the build.
const FAILS = CONTRAST.filter((r) => Math.min(r.light, r.dark, r.lightSolid, r.darkSolid) < r.min);
if (FAILS.length) throw new Error(`Kiln fails WCAG AA: ${FAILS.map((r) => r.label).join('; ')}`);
// Two fills that must tell apart, opaque both: a near-full meter beside a normal one.
const PAIRS = [['Near-full meter against a normal one', 'accent.meter', 'ink.mid', 3]].map(([label, a, b, min]) => {
  const v = (mode) => ratio(hx(cv(resolve(mode, a))[0]), hx(cv(resolve(mode, b))[0]));
  return { label, a, b, min, light: v('light'), dark: v('dark') };
});
const PAIR_FAILS = PAIRS.filter((r) => Math.min(r.light, r.dark) < r.min);
if (PAIR_FAILS.length) throw new Error(`Kiln's fills are too alike: ${PAIR_FAILS.map((r) => r.label).join('; ')}`);
const BEFORE = {
  light: worstOn(K_BEFORE.light.label, [K_BEFORE.light.frame]),
  dark: worstOn(K_BEFORE.dark.label, [K_BEFORE.dark.frame]),
};
const r2 = (x) => `${x.toFixed(2)}:1`;

// ---- markup ----
const K_RECENTS = ['Quill', 'Atlas', 'Scout', 'Forge', 'Everyone', 'Orders app'];
const kRecents = (on, scene) =>
  K_RECENTS.map((n) => {
    const pose = n === 'Atlas' ? 'need' : n === 'Scout' || (n === 'Quill' && scene === 'main') ? 'work' : '';
    const lead = BOTS[n] ? av(n, 20, pose) : ic('messages-square');
    return `<div class="row${n === on ? ' on' : ''}">${lead}<span>${n}</span>${n === 'Atlas' ? '<i class="dot" aria-label="Needs you"></i>' : ''}</div>`;
  }).join('');

// On the Mac, Settings leaves the sidebar for the Tjommie menu (⌘,) and the gear by This Mac. Windows has no app menu,
// so its sidebar keeps the Settings row.
const kSide = (pc, scene) =>
  `<aside class="side">${pc ? '' : `${tl}<span class="ib sbt" title="Hide sidebar ⌃⌘S">${ic('panel-right', 'flip')}</span>`}` +
  `<div class="brand"><span class="wm">Tjommie</span>${ib('search')}</div>` +
  `<nav>${(pc ? NAV : NAV.slice(0, 4)).map(([i, t]) => `<div class="row">${ic(i)}<span>${t}</span></div>`).join('')}</nav>` +
  `<div class="sec">Recents</div>${kRecents(scene === 'main' ? 'Quill' : 'Atlas', scene)}<div class="row more"><span>View all</span>${ic('chevron-right', 'sm')}</div>` +
  `<div class="foot"><div class="host"><span class="me">${ic('monitor')}</span><span class="lines"><b>${pc ? 'This PC' : 'This Mac'}</b><small>Local</small></span></div>` +
  (pc ? '' : `<span class="ib gear" title="Settings ⌘,">${ic('settings')}</span>`) +
  `<span class="new">${ic('plus')}New agent</span></div></aside>`;

const kApproval =
  `<div class="appr"><div class="ah"><b>Run git status</b><span class="sp"></span><span class="mono mut">Autonomy: Ask</span>${needChip}</div>` +
  `<div class="ab"><div class="cmd">${ic('terminal')}<code>git status</code></div><span class="act"><span class="u">Deny</span><kbd>⌘⌫</kbd></span><span class="act"><span class="u">Always allow</span><kbd>⌥⌘↩</kbd></span><span class="pri">Approve<kbd>⌘↩</kbd></span></div>` +
  `<div class="af">Always allow saves <code>Bash(git status:*)</code>, for Atlas only.</div></div>`;

const kChat = (main) =>
  `<section class="slab chat"><header class="ch">${main ? av('Quill', 28, 'work') : av('Atlas', 28, 'need')}` +
  `<div class="ttl"><div class="nm"><b>${main ? 'Quill' : 'Atlas'}</b>${main ? '<span class="chip work">Working</span>' : needChip}</div><span>Claude · Sonnet (latest)</span></div>` +
  `<span class="sp"></span>${ib('pause')}${ib('sliders-horizontal')}${ib('ellipsis')}${ib('panel-right', main ? 'on' : '')}</header>` +
  `<div class="thread"><div class="col">${main ? threadQuill(20) : threadAtlas(20, false, false) + kApproval}</div></div>` +
  `${main ? composer('Quill', { stop: true }) : composer('Atlas', { wait: true, stop: true })}</section>`;

const kInsp = `<section class="slab insp"><div class="itop">${seg(['Details', 'Browser'], 'Browser')}<span class="sp"></span>${ib('maximize-2')}${ib('settings')}${ib('x')}</div>${browserInner()}</section>`;

// scene: main (Quill with its browser) or appr (Atlas waiting). cls adds window states: inactive, solid.
const kWin = (mode, scene, { pc = false, cls = '' } = {}) => {
  const main = scene !== 'appr' && scene !== 'set';
  return `<div class="win d2 ${mode}${main ? '' : ' need'}${cls}">${pc ? caps : ''}${kSide(pc, main ? 'main' : 'appr')}${kChat(main)}${main ? kInsp : ''}</div>`;
};

const kThumb = (kind) => `<div class="thumb ${kind}"><i class="t-sb"><b></b><b></b><b></b><b></b></i><i class="t-pane"><b></b><b class="k1"></b><b class="k2"></b></i></div>`;
const kSettings = (mode) =>
  `<div class="win d2 ${mode} setwin"><div class="tl nozoom" aria-label="Close, minimise"><i class="c"></i><i class="m"></i><i class="z"></i></div>` +
  `<aside class="side">${SECTIONS.map(([i, t]) => `<div class="row${t === 'Appearance' ? ' on' : ''}">${ic(i)}<span>${t}</span></div>`).join('')}</aside>` +
  `<section class="slab pane"><header class="ch"><b class="title">Appearance</b></header><div class="sbody">` +
  `<div class="glabel">Theme</div><div class="themes">` +
  `<div class="theme">${kThumb('aegis')}<div class="tn">Aegis</div><div class="td">Solid stone and paper. The default.</div></div>` +
  `<div class="theme on">${kThumb('glass')}<div class="tn">Glass<span class="tick">${ic('check', 'sm')}</span></div><div class="td">The desktop shows through the window.</div></div></div>` +
  `<div class="glabel">Light and dark</div><div class="form">` +
  `<div class="frow"><div><div class="fl">Appearance</div><div class="fs">Match system follows the Mac as it changes.</div></div>${seg(['Match system', 'Light', 'Dark'], 'Match system')}</div>` +
  `<div class="frow"><div><div class="fl">Motion and transparency</div><div class="fs">Tjommie follows Reduce motion and Reduce transparency in System Settings.</div></div><span class="b2">Open Accessibility</span></div></div>` +
  `<p class="fnote">Glass blurs the desktop behind the window and warms it. Aegis stays solid.</p></div></section></div>`;

// Screens for the notch pill: the menu bar, the wallpaper and the other app are macOS's; only the pill is Tjommie's.
const SHIELD = 'M20 3 C25.5 3 31 4.6 34.6 6.6 C35.5 7.1 36 8 36 9 V19.5 C36 28.2 29.4 34.4 21.3 37.2 C20.5 37.5 19.5 37.5 18.7 37.2 C10.6 34.4 4 28.2 4 19.5 V9 C4 8 4.5 7.1 5.4 6.6 C9 4.6 14.5 3 20 3 Z';
const menubar =
  `<div class="menubar"><span class="mi sys"><i></i></span>${['Editor', 'File', 'Edit', 'View', 'Window', 'Help'].map((m, i) => `<span class="mi${i ? '' : ' app'}">${m}</span>`).join('')}` +
  `<span class="mb-right"><svg class="mk" width="16" height="16" viewBox="0 0 40 40" aria-label="Tjommie"><path d="${SHIELD}" fill="none" stroke="currentColor" stroke-width="3.2"/><path d="M17 15 L16 21 M24.5 15 L23.5 21" fill="none" stroke="currentColor" stroke-width="3.2" stroke-linecap="round"/></svg>${ic('wifi')}${ic('battery-full')}${ic('search')}<span>Sun 29 Nov&nbsp;&nbsp;10:44</span></span></div>`;
const ghost = `<div class="ghost"><div class="tl off"><i></i><i></i><i></i></div><i class="gline" style="top:70px;width:46%"></i><i class="gline" style="top:104px;width:62%"></i><i class="gline" style="top:138px;width:38%"></i></div>`;
const strip = (mode, inner, tall = false) =>
  `<div class="desk strip${tall ? ' tall' : ''} ${mode}"><i class="s s1"></i><i class="s s2"></i><i class="s s3"></i><i class="s s4"></i><i class="s s5"></i>${menubar}${ghost}${inner}</div>`;
const kPill = (mode) => `<div class="d2 ${mode} kpill">${av('Scout', 20, 'work')}<b>Scout</b><span class="nm">Working</span><i class="vsep"></i><span class="count">+1</span></div>`;
const kPillEvent = (mode) =>
  `<div class="d2 ${mode} kcard"><div class="nh">${av('Atlas', 24, 'need')}<b>Atlas needs approval</b><span class="nm">Bash</span></div>` +
  `<div class="cmd">${ic('terminal')}<code>git status</code></div><div class="na"><span class="u">Deny</span><span class="pri">Approve</span></div></div>`;

// A busy, high-contrast wallpaper: hard bands wider than the blur, saturated stripes, a checkerboard. Light puts a
// black band under the sidebar; dark inverts it, so the worst spot for each mode sits under the sidebar's text.
const worstDesk = (mode, inner) => `<div class="desk mac worst ${mode}"><i class="w1"></i><i class="w2"></i><i class="w3"></i>${inner}</div>`;

// ---- CSS from the tokens ----
const kVars = (mode, solid) => {
  const r = (p) => cssColor(resolve(mode, p, solid));
  const o = (p) => cv(resolve(mode, p, solid))[0];
  return [
    `--frame:${r('surface.frame')}`, `--frameNeed:${r('glass.frameNeed')}`, `--frameIn:${r('glass.frameInactive')}`,
    `--slab:${r('surface.paper')}`, `--raised:${r('surface.raised')}`, `--card:${r('surface.card')}`, `--compBg:${r('surface.raised')}`,
    `--sunk:${r('surface.sunk')}`, `--chip:${r('surface.sunk')}`, `--bub:${r('surface.sunk')}`, `--cbBg:${r('surface.sunk')}`,
    `--field:${o('surface.raised')}`, `--pillBg:${o('surface.paper')}`,
    `--ink:${r('text.primary')}`, `--ink2:${r('text.secondary')}`, `--ink3:${r('text.tertiary')}`, `--icon:${r('icon.base')}`, `--icon2:${r('icon.muted')}`,
    `--line:${r('line.base')}`, `--line2:${r('line.soft')}`, `--acc:${r('accent.base')}`, `--acct:${r('accent.text')}`, `--tint:${r('accent.tint')}`, `--mark:${r('accent.marker')}`,
    `--pri:${r('action.primary')}`, `--onpri:${r('on.primary')}`, `--hover:${r('state.hover')}`, `--sel:${r('glass.selection')}`, `--edge:${r('glass.edge')}`, `--glow:${r('glass.needGlow')}`,
  ].join(';');
};
const kilnCss = () => `
/* ===== Direction 2: Kiln. Colours come from K in build.mjs (kiln-tokens.json); layout follows the Aegis Mac canvas. ===== */
.d2{--fs:14px;--fsm:11.5px;--gap:14px;--cardR:16px;--fieldR:10px;--priR:999px;--compR:18px;--cb:32px;--pageR:8px;--segR:9px;--bubR:18px 18px 6px 18px;--bubP:8px 14px;--insp:620px;--sys:-apple-system,BlinkMacSystemFont,"Helvetica Neue","Segoe UI",system-ui,sans-serif}
.d2.light{${kVars('light', false)}}
.d2.dark{${kVars('dark', false)}}
.d2.light.solid{${kVars('light', true)}}
.d2.dark.solid{${kVars('dark', true)}}
.d2.light{--slabSh:0 14px 34px rgba(70,45,10,.10),0 1px 3px rgba(70,45,10,.06);--compSh:0 18px 44px rgba(60,45,20,.16),0 2px 6px rgba(60,45,20,.06);--grpSh:0 1px 2px rgba(60,40,10,.06),0 6px 18px -8px rgba(60,40,10,.16);--selSh:0 1px 2px rgba(60,40,10,.10);--pillSh:0 10px 28px rgba(60,45,20,.24),0 2px 6px rgba(60,45,20,.10);--segSh:0 1px 3px rgba(60,40,10,.14);--fieldSh:0 1px 2px rgba(60,40,10,.12);--tlOff:#D2CBBE}
.d2.dark{--slabSh:0 14px 36px rgba(0,0,0,.36);--compSh:0 18px 44px rgba(0,0,0,.45);--grpSh:0 8px 22px -8px rgba(0,0,0,.5);--selSh:none;--pillSh:0 10px 28px rgba(0,0,0,.5),0 2px 6px rgba(0,0,0,.32);--segSh:0 1px 3px rgba(0,0,0,.4);--fieldSh:none;--tlOff:#4A4540}
.d2{--needSh:0 14px 32px -10px var(--glow)}
.mac .win.d2{border-radius:16px}
.d2.win{display:flex;gap:8px;padding:8px 8px 8px 0;background:var(--frame)}
.d2.win.need{background:var(--frameNeed)}
.d2.win.inactive{background:var(--frameIn)}
.mac .win.d2.solid{backdrop-filter:none;-webkit-backdrop-filter:none}
.d2 .tl{top:26px}
.d2.inactive .tl i{background:var(--tlOff);box-shadow:none}
.d2 .tl.nozoom .z{background:transparent;box-shadow:inset 0 0 0 1px var(--tlOff)}
.flip{transform:scaleX(-1)}
.d2 .ib{width:30px;height:30px;border-radius:8px;color:var(--icon)}
.d2 .ib .ic{width:17px;height:17px}
.d2 .ib.on{background:var(--hover);color:var(--ink)}
.d2 .side{width:264px;flex:none;padding:58px 12px 14px;display:flex;flex-direction:column;position:relative}
.d2 .sbt{position:absolute;top:17px;left:222px}
.d2 .brand{display:flex;align-items:center;justify-content:space-between;padding:6px 0 0 10px}
.d2 .wm{font:800 22px/24px var(--disp);letter-spacing:-.02em}
.d2 nav{margin-top:16px;display:flex;flex-direction:column;gap:2px}
.d2 .row{height:30px;gap:10px;padding:0 10px;border-radius:8px;font:500 13.5px/18px var(--sans)}
.d2 .row .ic{width:17px;height:17px;color:var(--icon)}
.d2 .row.on{background:var(--sel);box-shadow:var(--selSh);font-weight:600}
.d2.inactive .row.on{box-shadow:none;background:var(--hover)}
.d2 .side>.row{margin-bottom:2px}
.d2 .sec{font:500 11.5px/16px var(--mono);color:var(--ink2);padding:22px 10px 6px}
.d2 .row.more{font-weight:400;font-size:13px;color:var(--ink2);gap:4px;height:28px}
.d2 .foot{margin-top:auto;display:flex;align-items:center;gap:4px;white-space:nowrap}
.d2 .host{display:flex;align-items:center;gap:8px;margin-right:2px}
.d2 .me{width:30px;height:30px;border-radius:50%;background:var(--sel);box-shadow:var(--selSh);display:grid;place-items:center;color:var(--icon)}
.d2 .lines{display:flex;flex-direction:column}
.d2 .lines b{font:600 13px/18px var(--sans)}
.d2 .lines small{font:11.5px/16px var(--mono);color:var(--ink2)}
.d2 .gear{width:28px;height:28px}
.d2 .new{margin-left:auto;display:inline-flex;align-items:center;gap:6px;height:30px;padding:0 12px 0 9px;border-radius:999px;background:var(--pri);color:var(--onpri);font:500 13px/1 var(--sans)}
.d2 .new .ic{width:15px;height:15px}
.d2 .slab{background:var(--slab);border-radius:10px;border-top:1px solid var(--edge);box-shadow:var(--slabSh);min-width:0;display:flex;flex-direction:column;overflow:hidden}
.d2 .chat{flex:1}
.d2 .ch{height:52px;flex:none;display:flex;align-items:center;gap:10px;padding:0 10px 0 18px}
.d2 .ttl{display:flex;flex-direction:column;gap:2px;min-width:0}
.d2 .ttl .nm{display:flex;align-items:center;gap:10px}
.d2 .ttl b{font:800 16px/18px var(--disp);letter-spacing:-.02em}
.d2 .ttl>span{font:11.5px/16px var(--mono);color:var(--ink3);white-space:nowrap}
.d2 .thread{flex:1;min-height:0;padding:8px 24px 16px;overflow:hidden}
.d2 .col{width:100%;max-width:720px;margin:0 auto;display:flex;flex-direction:column;gap:var(--gap)}
.d2 .msg .meta{font-size:13px}
.d2 .tool{font-size:13px}
.d2 .tool .ic{color:var(--icon2)}
.d2 .comp{flex:none;width:calc(100% - 32px);max-width:752px;margin:0 auto 16px;border-top:1px solid var(--edge);box-shadow:var(--compSh);padding:10px}
.d2 .comp .hint{padding:2px 6px 0}
.d2 .comp .ph{padding:6px 6px 10px}
.d2 .comp .ctl{margin-top:0;gap:6px}
.d2 .insp{width:var(--insp);flex:none;gap:8px;padding:8px 10px 10px}
.d2 .itop{height:36px;display:flex;align-items:center;gap:2px}
.d2 .insp .page{box-shadow:0 1px 3px rgba(0,0,0,.08)}
.d2 .appr{background:var(--raised);border-radius:16px;border-top:1px solid var(--edge);box-shadow:0 0 0 1.5px var(--acc),var(--needSh);padding:14px 16px;margin:0}
.d2 .appr .ab{gap:18px}
.d2 .appr .act{display:inline-flex;align-items:baseline;white-space:nowrap}
.d2 .appr kbd{font:400 12px/1 var(--sys);color:var(--ink3);opacity:1;margin-left:6px;letter-spacing:.04em}
.d2 .appr .pri{height:34px;padding:0 14px 0 18px}
.d2 .appr .pri kbd{color:var(--onpri);opacity:.62;margin-left:8px}
.d2 .appr .af{font-size:12.5px}
/* Settings: its own window, over the inactive main window */
.mac .win.setwin{left:440px;top:280px;width:760px;height:510px;z-index:5}
.d2.setwin .side{width:196px;padding-top:62px}
.d2.setwin .side .row{height:28px;font-size:13px;margin-bottom:1px}
.d2.setwin .side .row .ic{width:16px;height:16px}
.d2 .pane{flex:1}
.d2 .pane .title{font:800 16px/18px var(--disp);letter-spacing:-.02em}
.d2 .sbody{padding:4px 22px 22px;display:flex;flex-direction:column}
.d2 .glabel{font:500 11.5px/16px var(--mono);color:var(--ink3);margin:12px 4px 8px}
.d2 .themes{display:grid;grid-template-columns:1fr 1fr;gap:12px}
.d2 .theme{background:var(--raised);border-radius:12px;box-shadow:var(--grpSh);padding:8px 8px 12px}
.d2 .theme.on{box-shadow:0 0 0 2px var(--ink),var(--grpSh)}
.d2 .tn{display:flex;align-items:center;gap:8px;margin:10px 4px 2px;font:600 13.5px/18px var(--sans)}
.d2 .tick{width:18px;height:18px;border-radius:50%;background:var(--pri);color:var(--onpri);display:grid;place-items:center;margin-left:auto}
.d2 .td{margin:0 4px;font:12.5px/18px var(--sans);color:var(--ink2)}
.d2 .thumb{height:118px;border-radius:8px;display:flex;gap:6px;padding:8px;overflow:hidden}
.d2 .thumb i{display:flex;flex-direction:column;gap:6px;border-radius:5px}
.d2 .thumb b{display:block;height:5px;border-radius:3px}
.d2 .t-sb{width:30%;padding:14px 4px 0}
.d2 .t-pane{flex:1;padding:10px;justify-content:flex-end}
.d2 .t-pane b{width:70%}
.d2 .t-pane b.k1{width:46%;align-self:flex-end}
.d2 .t-pane b.k2{width:100%;height:18px;border-radius:6px}
.d2.light .thumb.aegis{background:#E6E6E3}.d2.dark .thumb.aegis{background:#141412}
.d2.light .thumb.aegis .t-sb b{background:#C4C4BF}.d2.dark .thumb.aegis .t-sb b{background:#4A4945}
.d2.light .thumb.aegis .t-pane{background:#F2F2EF;box-shadow:0 1px 3px rgba(0,0,0,.08)}.d2.dark .thumb.aegis .t-pane{background:#1D1C1A}
.d2.light .thumb.aegis .t-pane b{background:#D6D6D1}.d2.dark .thumb.aegis .t-pane b{background:#363533}
.d2.light .thumb.aegis .t-pane b.k2{background:#FFF}.d2.dark .thumb.aegis .t-pane b.k2{background:#272724}
.d2.light .thumb.glass{background:linear-gradient(var(--frame),var(--frame)),linear-gradient(135deg,#F3A45F,#8EC5D1 55%,#A99BDA)}
.d2.dark .thumb.glass{background:linear-gradient(var(--frame),var(--frame)),linear-gradient(135deg,#B35A2A,#1C5566 55%,#3F2E77)}
.d2 .thumb.glass .t-sb b{background:var(--ink2);opacity:.35}
.d2 .thumb.glass .t-pane{background:var(--slab);border-top:1px solid var(--edge)}
.d2 .thumb.glass .t-pane b{background:var(--line2)}
.d2 .thumb.glass .t-pane b.k2{background:var(--raised)}
.d2 .form{background:var(--raised);border-radius:12px;box-shadow:var(--grpSh);padding:0 14px}
.d2 .frow{display:flex;align-items:center;gap:16px;min-height:58px}
.d2 .frow+.frow{border-top:.5px solid var(--line)}
.d2 .frow>:last-child{margin-left:auto;flex:none;white-space:nowrap}
.d2 .fl{font:500 13.5px/18px var(--sans)}
.d2 .fs{font:12.5px/18px var(--sans);color:var(--ink2);margin-top:1px}
.d2 .form .seg span{height:24px;font-size:12px;padding:0 10px;border-radius:7px}
.d2 .seg{border-radius:9px}
.d2 .seg span{border-radius:7px}
.d2 .fnote{font:12.5px/18px var(--sans);color:var(--ink3);margin:12px 4px 0}
/* Windows 11 */
.pc .d2{--insp:400px}
.pc .d2.win{padding-top:40px}
.pc .d2 .side{width:232px;padding-top:4px}
.pc .d2 .thread{padding:8px 20px 16px}
/* the worst-case wallpaper */
.desk.worst.light{background:linear-gradient(90deg,#000 0 420px,#FFF 420px 700px,#000 700px 760px,#FFF 760px 900px,#000 900px 1180px,#FFF 1180px)}
.desk.worst.dark{background:linear-gradient(90deg,#FFF 0 420px,#000 420px 700px,#FFF 700px 760px,#000 760px 900px,#FFF 900px 1180px,#000 1180px)}
.desk.worst>i{position:absolute;display:block}
.desk.worst .w1{left:900px;width:280px;top:0;bottom:0;background:repeating-linear-gradient(45deg,#E0201B 0 10px,#FFE600 10px 20px,#1040FF 20px 30px,#000 30px 40px)}
.desk.worst .w2{left:420px;width:280px;top:0;height:420px;background:repeating-conic-gradient(#000 0 25%,#FFF 0 50%) 0 0/48px 48px}
.desk.worst .w3{left:1180px;right:0;top:560px;bottom:0;background:repeating-linear-gradient(0deg,#000 0 6px,#FFF 6px 12px)}
/* screens for the notch pill (menu bar, wallpaper and the other app are drawn by macOS) */
.desk.strip{width:1440px;height:240px}
.desk.strip.tall{height:300px}
.desk.light{--mb:rgba(246,246,244,.72);--mbText:#1D1D1F;--ghost:#FBFBFA;--ghostLine:#E6E6E3;--ghostTl:#D2D2CD}
.desk.dark{--mb:rgba(26,26,24,.65);--mbText:#F5F5F3;--ghost:#262624;--ghostLine:#363533;--ghostTl:#4A4945}
.menubar{position:absolute;left:0;right:0;top:0;height:24px;z-index:40;display:flex;align-items:center;padding:0 8px;background:var(--mb);backdrop-filter:blur(30px);-webkit-backdrop-filter:blur(30px);color:var(--mbText);font:400 13px/1 -apple-system,BlinkMacSystemFont,"Helvetica Neue","Segoe UI",system-ui,sans-serif}
.menubar .mi{height:22px;padding:0 9px;display:flex;align-items:center;white-space:nowrap}
.menubar .app{font-weight:700}
.menubar .sys i{display:block;width:13px;height:13px;border-radius:4px;border:1.5px solid currentColor;opacity:.75}
.menubar .mb-right{margin-left:auto;display:flex;align-items:center;gap:16px;padding-right:8px;white-space:nowrap}
.menubar .mk{display:block}
.ghost{position:absolute;left:160px;top:100px;width:1120px;height:720px;border-radius:16px;background:var(--ghost);box-shadow:0 0 0 .5px rgba(0,0,0,.3),0 28px 80px rgba(0,0,0,.3)}
.ghost .tl i{background:var(--ghostTl);box-shadow:none}
.ghost .gline{position:absolute;left:40px;height:10px;border-radius:5px;background:var(--ghostLine)}
.kpill{position:absolute;top:30px;left:50%;transform:translateX(-50%);height:34px;padding:0 14px 0 8px;border-radius:17px;background:var(--pillBg);border-top:1px solid var(--edge);box-shadow:0 0 0 .5px var(--line2),var(--pillSh);color:var(--ink);display:flex;align-items:center;gap:8px;z-index:60;font:13px/1 var(--sans);white-space:nowrap}
.kpill b{font-weight:600}
.kpill .nm,.kcard .nm{font:11.5px/1 var(--mono);color:var(--ink3)}
.kpill .vsep{width:1px;height:14px;background:var(--line2);margin:0 2px}
.kpill .count{font:500 12px/1 var(--mono)}
.kcard{position:absolute;top:30px;left:50%;transform:translateX(-50%);width:420px;padding:12px;border-radius:20px;background:var(--pillBg);border-top:1px solid var(--edge);box-shadow:0 0 0 1.5px var(--acc),var(--needSh),var(--pillSh);color:var(--ink);display:flex;flex-direction:column;gap:10px;z-index:60;font:13px/1.4 var(--sans)}
.kcard .nh{display:flex;align-items:center;gap:10px}
.kcard .nh b{font:600 14px/18px var(--sans)}
.kcard .nh .nm{margin-left:auto}
.kcard .cmd{display:flex;align-items:center;gap:10px;height:34px;padding:0 12px;border-radius:10px;background:var(--sunk);font:13px/1 var(--mono)}
.kcard .cmd .ic{color:var(--icon2)}
.kcard .na{display:flex;align-items:center;justify-content:flex-end;gap:18px}
.kcard .u{font-weight:500;text-decoration:underline;text-underline-offset:4px;text-decoration-thickness:1px}
.kcard .pri{display:inline-flex;align-items:center;height:30px;padding:0 14px;border-radius:999px;background:var(--pri);color:var(--onpri);font-weight:600}
`;

// kiln-tokens.json: Kiln's colour roles with alpha, light and dark, plus each window's backdrop.
const kilnTokens = () => {
  const aegis = JSON.parse(readFileSync(join(repo, 'tjommie-rs/design/themes/aegis.json'), 'utf8'));
  const hexTree = (o) => Object.fromEntries(Object.entries(o).map(([k, v]) => [k, typeof v === 'string' || Array.isArray(v) ? tokenHex(v) : hexTree(v)]));
  return {
    $description:
      'Kiln, the Glass theme the owner chose (design/macos/glass/direction-2.html). Colour roles match tjommie-rs/design/themes/aegis.json; colours are #RRGGBB, or #RRGGBBAA where a fill is translucent. "glass" holds the roles only Kiln has. Generated by design/macos/glass/build.mjs; edit K there, not this file.',
    color: { light: hexTree(K.light), dark: hexTree(K.dark), bot: aegis.color.bot },
    reduceTransparency: {
      $description: 'Used when macOS Reduce transparency (or Increase contrast) is on, or Windows Transparency effects is off. These roles replace their translucent versions; every other role is unchanged.',
      light: hexTree(solidOf('light')),
      dark: hexTree(solidOf('dark')),
    },
    liquid: {
      $description: "Kiln's Liquid Glass controls (0.7.2), drawn by GPUI: design/macos/liquid/index.html. Per recipe: fill, hover and pressed are the [top, bottom] stops of a 180 degree gradient; border is the 1 px border; content is the icon or label on it; inset, drop and pressedDrop are box shadows (px). Edit design/macos/liquid/recipes.mjs, not this file.",
      light: liquidTokens('light', (path) => tokenHex(resolve('light', path))),
      dark: liquidTokens('dark', (path) => tokenHex(resolve('dark', path))),
    },
    backdrop: {
      $description: 'gpui::WindowBackgroundAppearance per window. The fills above are painted over this backdrop.',
      main: { macos: 'Blurred', windows: 'MicaAltBackdrop' },
      settings: { macos: 'Blurred', windows: 'none: on Windows, Settings opens inside the main window' },
      notchPill: { macos: 'Transparent: the pill is painted opaque with color.*.surface.paper at alpha 1, no blur', windows: 'none: macOS only' },
      reduceTransparency: { macos: 'Opaque', windows: 'Opaque' },
    },
    contrast: {
      $description: 'WCAG 2 contrast of each text role on its fills, worst case over a pure black and a pure white backdrop (every blurred wallpaper lies between them), sRGB blending. glass = translucent fills; solid = reduceTransparency.',
      rows: CONTRAST.map((r) => ({ label: r.label, text: r.text, on: r.on, min: r.min, light: +r.light.toFixed(2), dark: +r.dark.toFixed(2), lightSolid: +r.lightSolid.toFixed(2), darkSolid: +r.darkSolid.toFixed(2) })),
      pairs: PAIRS.map((r) => ({ label: r.label, a: r.a, b: r.b, min: r.min, light: +r.light.toFixed(2), dark: +r.dark.toFixed(2) })),
    },
  };
};

const contrastTable = () =>
  `<div class="macd ctab"><h3>Contrast in the worst spot: pure black or pure white behind the window (WCAG AA)</h3><table><tr><th>Text or mark</th><th>Needs</th><th>Light</th><th>Dark</th><th>Light, solid</th><th>Dark, solid</th></tr>` +
  CONTRAST.map((r) => `<tr><td>${r.label}</td><td>${r.min}:1</td><td>${r2(r.light)}</td><td>${r2(r.dark)}</td><td>${r2(r.lightSolid)}</td><td>${r2(r.darkSolid)}</td></tr>`).join('') +
  `</table><p>Every row passes. Computed by build.mjs from the same colours as kiln-tokens.json; the build stops if a row falls below its minimum. The first Kiln failed here: its grey labels on the frame reached ${r2(BEFORE.light)} in light (frame ${pct(K_BEFORE.light.frame)} over black) and ${r2(BEFORE.dark)} in dark (${pct(K_BEFORE.dark.frame)} over white).</p></div>`;

const both = (f) => ({ light: f('light'), dark: f('dark') });
const kHex = (mode, path) => cv(resolve(mode, path))[0];
const kPct = (mode, path) => pct(resolve(mode, path));

// ---------- direction 3: Lens ----------

const d3Side = (pc, on, scene) =>
  `<aside class="side gl">${pc ? '' : tl}<div class="search">${ic('search')}<span>Search</span><kbd>${pc ? 'Ctrl K' : '⌘K'}</kbd></div><nav>${nav(on)}</nav><div class="sec">Recents</div>${recents(scene === 'main' ? 'Quill' : scene === 'appr' ? 'Atlas' : '', 20, scene)}<div class="row more"><span>View all</span>${ic('chevron-right', 'sm')}</div>` +
  `<div class="foot"><div class="host">${ic('monitor')}<span>This PC</span></div><span class="sp"></span><div class="new">${ic('plus')}</div></div></aside>`;

const d3 = (mode, scene, pc = false) => {
  if (scene === 'set') {
    const strip = SECTIONS.map(([i, t]) => (t === 'Appearance' ? `<span class="pill on">${ic(i)}<b>${t}</b></span>` : `<span class="pill" title="${t}">${ic(i)}</span>`)).join('');
    return `<div class="win d3 ${mode} noinsp">${pc ? caps : ''}${d3Side(pc, 'Settings', scene)}<section class="stage">` +
      `<div class="scroll"><div class="setcol"><h1>Appearance</h1><p class="lede">Saved on this device. Switching PCs keeps your appearance choices.</p>${settingsGroups('d3', srow('Glass', 'How much of the desktop shows through.', slider(52)) + srow('Glass over content', 'Live blurs the conversation under the toolbar and composer. Solid saves battery.', seg(['Live', 'Solid'], 'Live')))}</div></div>` +
      `<div class="fadeT"></div><div class="bar center"><div class="cap gl blur strip">${strip}</div></div></section></div>`;
  }
  const main = scene === 'main';
  const who = main
    ? `<div class="cap gl blur who">${av('Quill', 24, 'work')}<b>Quill</b><span>Claude · Sonnet (latest)</span><span class="chip work">Working</span></div>`
    : `<div class="cap gl blur who">${av('Atlas', 24, 'need')}<b>Atlas</b><span>Claude · Sonnet (latest)</span>${needChip}</div>`;
  const bar = `<div class="bar">${who}<span class="sp"></span><div class="cap gl blur icons">${ib('pause')}${ib('sliders-horizontal')}${ib('ellipsis')}</div><div class="cap gl blur round">${ib('panel-right')}</div></div>`;
  const thread = main ? threadQuill(20, true) : threadAtlas(20, true, false);
  const appr = main ? '' : `<div class="apsheet gl blur">${approval()}</div>`;
  return `<div class="win d3 ${mode}${main ? '' : ' waiting'}">${pc ? caps : ''}${d3Side(pc, '', scene)}<section class="stage"><div class="thread">${thread}</div><div class="fadeT"></div>${bar}${appr}` +
    `<div class="compwrap gl blur">${main ? composer('Quill', { stop: true }) : composer('Atlas', { wait: true, stop: true })}</div></section>` +
    `<aside class="insp gl${main ? '' : ' details'}"><div class="itop">${seg(['Details', 'Browser'], main ? 'Browser' : 'Details')}<span class="sp"></span>${ib('maximize-2')}${ib('x')}</div>${main ? browserInner() : detailsInner(52)}</aside></div>`;
};

const BUILD = { d1, d2: (m, sc, pc = false) => kWin(m, sc, { pc }), d3 };

// ---------- CSS ----------

const fontCss = `
@font-face{font-family:"Archivo";src:url("${FONTS}Archivo-Regular.ttf") format("truetype");font-weight:400}
@font-face{font-family:"Archivo";src:url("${FONTS}Archivo-Medium.ttf") format("truetype");font-weight:500}
@font-face{font-family:"Archivo";src:url("${FONTS}Archivo-SemiBold.ttf") format("truetype");font-weight:600}
@font-face{font-family:"Archivo Expanded";src:url("${FONTS}ArchivoExpandedTight-ExtraBold.ttf") format("truetype");font-weight:800}
@font-face{font-family:"JetBrains Mono";src:url("${FONTS}JetBrainsMono-Regular.ttf") format("truetype");font-weight:400}
@font-face{font-family:"JetBrains Mono";src:url("${FONTS}JetBrainsMono-Medium.ttf") format("truetype");font-weight:500}
@font-face{font-family:"JetBrains Mono";src:url("${FONTS}JetBrainsMono-SemiBold.ttf") format("truetype");font-weight:600}`;

const pageCss = String.raw`
:root{--sans:"Archivo",-apple-system,BlinkMacSystemFont,"Segoe UI",system-ui,sans-serif;--disp:"Archivo Expanded","Archivo",-apple-system,"Segoe UI",system-ui,sans-serif;--mono:"JetBrains Mono",ui-monospace,SFMono-Regular,Menlo,Consolas,monospace}
*{box-sizing:border-box}
html,body{margin:0}
body{background:#E6E6E3;color:#191A1C;font:15px/1.55 var(--sans);-webkit-font-smoothing:antialiased}
a{color:inherit}
.sr{position:absolute;opacity:0;pointer-events:none}
main{padding:28px 40px 80px}
.top{display:flex;align-items:center;gap:22px;font:500 13px var(--mono);color:#4A4C50;margin-bottom:34px;flex-wrap:wrap}
.top .brand{font:800 20px var(--disp);color:#191A1C;margin-right:8px}
.top a{text-decoration:none;padding-bottom:2px}
.top a.on{color:#191A1C;border-bottom:1.5px solid #191A1C}
.top .zoom{margin-left:auto;cursor:pointer;display:inline-flex;align-items:center;gap:8px;height:34px;padding:0 14px;border-radius:17px;background:#FFF;box-shadow:0 1px 2px #3C3C3A1A;color:#191A1C}
.top .zoom::before{content:"";width:14px;height:14px;border-radius:4px;border:1.5px solid #191A1C}
#actual:checked ~ main .top .zoom::before{background:#191A1C;box-shadow:inset 0 0 0 2px #FFF}
#actual:focus-visible ~ main .top .zoom{outline:2px solid #191A1C;outline-offset:2px}
.intro{max-width:980px;margin-bottom:28px}
.intro .kicker{font:500 12px var(--mono);color:#6B6D70;letter-spacing:.04em;text-transform:uppercase}
.intro h1{font:800 44px/1.05 var(--disp);letter-spacing:-.02em;margin:6px 0 14px}
.intro .pitch{font-size:19px;color:#191A1C;margin:0 0 12px}
.intro p{margin:0 0 12px;color:#4A4C50}
.legend{display:flex;gap:14px;flex-wrap:wrap;align-items:center;font-size:13px;color:#4A4C50;margin-top:6px}
.lab{display:inline-flex;align-items:center;gap:5px;height:20px;padding:0 8px;border-radius:10px;font:600 10.5px/1 var(--mono);letter-spacing:.03em;text-transform:uppercase;white-space:nowrap;vertical-align:1px}
.lab.ship{background:#191A1C;color:#F2F2EF}
.lab.rend{background:#FFF;color:#B02F29;box-shadow:inset 0 0 0 1.5px #B02F29}
.lab.chosen{background:#B57A1F;color:#FFF}
.ctab table{border-collapse:collapse;width:100%;font-size:13.5px;margin:6px 0 10px}
.ctab th{text-align:left;font:600 11px var(--mono);text-transform:uppercase;letter-spacing:.04em;color:#4A4C50;padding:6px 12px 6px 0}
.ctab td{padding:6px 12px 6px 0;border-top:1px solid #D6D6D1;font-variant-numeric:tabular-nums}
.ctab td:not(:first-child){font-family:var(--mono);font-size:12.5px}
.ctab p{margin:0;font-size:13.5px;color:#2E3033}
.scene{margin-top:56px}
.scene h2{font:800 24px/1.1 var(--disp);letter-spacing:-.02em;margin:0 0 6px}
.scene .lede{margin:0 0 18px;color:#4A4C50;max-width:980px}
.pair{display:flex;gap:28px;flex-wrap:wrap;align-items:flex-start}
figure{margin:0;width:min-content}
figcaption{font:600 12px var(--mono);color:#4A4C50;text-transform:uppercase;letter-spacing:.05em;margin:0 0 8px}
.fz{zoom:.46}
#actual:checked ~ main .fz{zoom:1}
.notes{list-style:none;margin:14px 0 0;padding:0;font-size:13.5px;line-height:1.5;color:#2E3033;min-width:300px}
.notes li{padding:7px 0;border-top:1px solid #D6D6D1}
.notes li .lab{margin-right:6px}
.macd{margin-top:20px;max-width:1460px;background:#F2F2EF;border-radius:16px;padding:18px 22px}
.macd h3{font:600 12px var(--mono);text-transform:uppercase;letter-spacing:.05em;color:#4A4C50;margin:0 0 6px}
.macd ul{margin:0;padding-left:18px;columns:2;column-gap:40px;font-size:13.5px;color:#2E3033}
.macd li{break-inside:avoid;padding:4px 0}
kbd{font-family:var(--mono)}

/* desktops: abstract wallpaper, gradients and hard-edged shapes so the blur has something to show */
.desk{position:relative;overflow:hidden;border-radius:14px;flex:none}
.desk.mac{width:1560px;height:1000px}
.desk.pc{width:1240px;height:800px}
.desk.light{background:radial-gradient(42% 60% at 12% 18%,#8EC5D1 0,transparent 70%),radial-gradient(40% 55% at 88% 12%,#F0B48C 0,transparent 70%),radial-gradient(45% 60% at 78% 92%,#A99BDA 0,transparent 70%),radial-gradient(35% 45% at 22% 88%,#EBD9A6 0,transparent 70%),linear-gradient(155deg,#D9E2E6,#ECE3D9)}
.desk.dark{background:radial-gradient(42% 60% at 12% 18%,#1C5566 0,transparent 70%),radial-gradient(40% 55% at 88% 12%,#7A3B22 0,transparent 70%),radial-gradient(45% 60% at 78% 92%,#3F2E77 0,transparent 70%),radial-gradient(35% 45% at 22% 88%,#5A4A1E 0,transparent 70%),linear-gradient(155deg,#0D1318,#16121A)}
.desk .s{position:absolute;display:block}
.desk .s1{width:36%;aspect-ratio:1;border-radius:50%;left:-7%;top:-15%}
.desk .s2{width:125%;height:15%;left:-12%;top:44%;transform:rotate(-14deg)}
.desk .s3{width:27%;aspect-ratio:1;border-radius:50%;right:-4%;bottom:-14%;border:56px solid}
.desk .s4{width:17%;aspect-ratio:1;border-radius:50%;left:47%;top:-5%}
.desk .s5{width:9%;height:44%;left:30%;top:62%;border-radius:999px;transform:rotate(28deg)}
.desk.light .s1{background:#F3A45F}.desk.light .s2{background:linear-gradient(90deg,#4FA3B5,#7C6BD0 55%,#E07A8C)}.desk.light .s3{border-color:#5BB08A}.desk.light .s4{background:#F6D36B}.desk.light .s5{background:#3E7FC4}
.desk.dark .s1{background:#B35A2A}.desk.dark .s2{background:linear-gradient(90deg,#1E6F80,#4A3C9A 55%,#93405A)}.desk.dark .s3{border-color:#2E7357}.desk.dark .s4{background:#A88A2E}.desk.dark .s5{background:#24508A}

/* the window: the macOS frame blurs the desktop behind the whole window (GPUI Blurred: blur only, no tint, no saturation) */
.win{position:absolute;overflow:hidden;color:var(--ink);font:var(--fs)/1.45 var(--sans);-webkit-font-smoothing:antialiased;isolation:isolate}
.mac .win{left:60px;top:50px;width:1440px;height:900px;border-radius:18px;backdrop-filter:blur(44px);-webkit-backdrop-filter:blur(44px);box-shadow:0 0 0 .5px rgba(0,0,0,.35),0 36px 90px rgba(0,0,0,.30),0 12px 30px rgba(0,0,0,.16)}
.mac .win.dark::after{content:"";position:absolute;inset:0;border-radius:inherit;box-shadow:inset 0 0 0 1px rgba(255,255,255,.14);pointer-events:none;z-index:90}
/* Windows 11 Mica: the wallpaper's colour only, very soft, under a system tint */
.pc .win{left:50px;top:40px;width:1140px;height:720px;border-radius:8px;backdrop-filter:blur(140px) saturate(1.3);-webkit-backdrop-filter:blur(140px) saturate(1.3);box-shadow:0 0 0 1px rgba(0,0,0,.28),0 32px 64px rgba(0,0,0,.30)}
.pc .win::before{content:"";position:absolute;inset:0;z-index:-1;background:var(--mica)}
.pc .win.light{--mica:rgba(243,243,243,.80)}
.pc .win.dark{--mica:rgba(32,32,32,.84)}
.pc .win.d2.light{--mica:rgba(238,234,228,.66)}
.pc .win.d2.dark{--mica:rgba(30,27,24,.72)}
.tl{position:absolute;left:20px;top:20px;display:flex;gap:8px;z-index:80}
.tl i{width:12px;height:12px;border-radius:50%;box-shadow:inset 0 0 0 .5px rgba(0,0,0,.2)}
.tl .c{background:#FF5F57}.tl .m{background:#FEBC2E}.tl .z{background:#28C840}
.caps{position:absolute;top:0;right:0;display:flex;z-index:80;color:var(--ink2)}
.caps span{width:46px;height:32px;display:grid;place-items:center}
.caps .ic{width:15px;height:15px;stroke-width:1.25}
.caps .max{width:12px;height:12px}

/* shared parts inside a window; each direction sets the variables */
.win .sp{flex:1}
.win .mono,.win code,.win kbd{font-family:var(--mono)}
.ic{width:16px;height:16px;fill:none;stroke:currentColor;stroke-width:1.75;stroke-linecap:round;stroke-linejoin:round;flex:none;display:block}
.ic.sm{width:12px;height:12px}
.av{flex:none;display:block}
.dot{width:7px;height:7px;border-radius:50%;background:var(--mark);flex:none;display:inline-block}
.ib{display:grid;place-items:center;color:var(--ink2);flex:none}
.ib.off{opacity:.38}
.row{display:flex;align-items:center;white-space:nowrap}
.row .dot{margin-left:auto}
.row.more{color:var(--ink3)}
.chip{display:inline-flex;align-items:center;gap:6px;height:22px;padding:0 9px;border-radius:11px;font:500 11.5px/1 var(--mono);white-space:nowrap}
.chip.need{background:var(--tint);color:var(--acct)}
.chip.need::before,.chip.work::before{content:"";width:6px;height:6px;border-radius:50%;background:var(--mark)}
.chip.work{background:var(--chip);color:var(--ink2)}
.chip.work::before{background:#2E944E}
.thread{display:flex;flex-direction:column;justify-content:flex-end;gap:var(--gap)}
.day{text-align:center;font:var(--fsm)/1 var(--mono);color:var(--ink3);margin:4px 0}
.msg{line-height:1.5}
.msg .meta{display:flex;align-items:center;gap:8px;margin-bottom:4px}
.msg .meta b{font-weight:600}
.msg .meta time{font:var(--fsm) var(--mono);color:var(--ink3)}
.msg.you{align-self:flex-end;max-width:78%;display:flex;flex-direction:column;align-items:flex-end}
.msg.you .bubble{background:var(--bub);padding:var(--bubP);border-radius:var(--bubR)}
.msg p{margin:6px 0 0}
.tool{display:flex;align-items:center;gap:9px;min-height:27px;color:var(--ink2)}
.tool code{font-size:var(--fsm);color:var(--ink3)}
.tool .ok{margin-left:auto;color:var(--ink3)}
.caret{display:inline-block;width:2px;height:1.1em;background:var(--ink);vertical-align:-3px;margin-left:4px;border-radius:1px}
.mut{color:var(--ink3)}
.appr{background:var(--card);border-radius:var(--cardR);padding:14px 16px;margin-top:12px}
.appr .ah{display:flex;align-items:center;gap:10px;margin-bottom:12px}
.appr .ah b{font-weight:600}
.appr .ah .mono{font-size:var(--fsm)}
.appr .ab{display:flex;align-items:center;gap:16px}
.appr .cmd{flex:1;display:flex;align-items:center;gap:8px;height:36px;padding:0 12px;border-radius:var(--fieldR);background:var(--sunk);color:var(--ink2)}
.appr .cmd code{color:var(--ink)}
.appr .u{text-decoration:underline;text-underline-offset:4px;text-decoration-thickness:1px;font-weight:500;white-space:nowrap}
.appr .pri{display:inline-flex;align-items:center;gap:9px;height:36px;padding:0 16px;border-radius:var(--priR);background:var(--pri);color:var(--onpri);font-weight:600;white-space:nowrap}
.appr kbd{font-size:11px;font-weight:500;opacity:.6}
.appr .af{margin-top:10px;font-size:12px;color:var(--ink3)}
.appr .af code{font-size:11.5px;color:var(--ink2)}
.comp{background:var(--compBg);border-radius:var(--compR)}
.comp .hint{display:flex;align-items:center;gap:8px;font-size:12.5px;color:var(--ink2);margin-bottom:6px}
.comp .ph{color:var(--ink3)}
.comp .ctl{display:flex;align-items:center;gap:8px;margin-top:10px}
.comp .cb{width:var(--cb);height:var(--cb);border-radius:50%;display:grid;place-items:center;color:var(--ink2);background:var(--cbBg)}
.comp .model{display:flex;align-items:center;gap:7px;height:var(--cb);padding:0 12px;border-radius:999px;background:var(--cbBg);font-size:calc(var(--fs) - 1px);color:var(--ink2);white-space:nowrap}
.comp .model b{font-weight:500;color:var(--ink)}
.comp .send{width:var(--cb);height:var(--cb);border-radius:50%;display:grid;place-items:center;background:var(--pri);color:var(--onpri)}
.comp .send .ic{width:11px;height:11px;fill:currentColor;stroke-width:2.5}
.ptabs{display:flex;align-items:center;gap:6px;flex:none}
.ptab{display:flex;align-items:center;gap:7px;height:30px;padding:0 8px 0 10px;border-radius:var(--fieldR);background:var(--field);font-size:12.5px;box-shadow:var(--fieldSh)}
.ptab .sm{color:var(--ink3);margin-left:4px}
.padd{width:28px;height:28px;display:grid;place-items:center;color:var(--ink2)}
.addr{display:flex;align-items:center;gap:2px;flex:none}
.addr .ib{width:30px;height:30px;border-radius:8px}
.url{flex:1;display:flex;align-items:center;gap:8px;height:30px;padding:0 12px;border-radius:15px;background:var(--sunk);font:12px var(--mono);color:var(--ink2);margin:0 6px;min-width:0}
.using{display:flex;align-items:center;gap:9px;height:40px;padding:0 6px 0 12px;border-radius:var(--fieldR);background:var(--sunk);font-size:12.5px;flex:none}
.live{display:flex;align-items:center;gap:6px;font:11.5px var(--mono);color:var(--ink3)}
.live i{width:6px;height:6px;border-radius:50%;background:#2E944E}
.b2{display:inline-flex;align-items:center;height:28px;padding:0 12px;border-radius:14px;background:var(--field);font-weight:500;font-size:12.5px;box-shadow:var(--fieldSh)}
.page{flex:1;min-height:0;background:#FFF;color:#1B1B1B;border-radius:var(--pageR);padding:30px 34px;font-family:-apple-system,"Segoe UI","Helvetica Neue",Arial,sans-serif;overflow:hidden;font-size:16px}
.page h1{font-size:30px;font-weight:700;margin:0 0 20px;letter-spacing:-.01em}
.page table{border-collapse:collapse;font-size:17px}
.page th{background:#EDEDED;text-align:left;padding:9px 24px 9px 10px;font-weight:700}
.page td{padding:11px 24px 11px 10px;white-space:nowrap}
.pc .page{padding:24px 26px}
.pc .page th,.pc .page td{padding-right:18px}
.dh{display:flex;align-items:center;gap:12px;padding:8px 4px 16px}
.dh b{display:block;font-weight:600;font-size:16px}
.dh span{font:12px var(--mono);color:var(--ink3)}
.kv>div{display:flex;justify-content:space-between;gap:12px;padding:11px 4px;border-top:.5px solid var(--line)}
.kv span{color:var(--ink3)}
.kv b{font-weight:500}
.kv .acc b{color:var(--acct)}
.seg{display:inline-flex;padding:2px;border-radius:var(--segR);background:var(--sunk);flex:none}
.seg span{display:flex;align-items:center;padding:0 12px;height:24px;border-radius:var(--segR);font-weight:500;font-size:12.5px;color:var(--ink2);white-space:nowrap}
.seg .on{background:var(--field);color:var(--ink);box-shadow:var(--segSh)}
.grp{background:var(--card);border-radius:var(--cardR);box-shadow:var(--grpSh);margin-bottom:18px}
.srow{display:flex;align-items:center;gap:28px;padding:14px 16px}
.srow+.srow{border-top:.5px solid var(--line)}
.srow .lbl{flex:1;min-width:0}
.srow .lbl b{display:block;font-weight:500}
.srow .lbl small{display:block;color:var(--ink3);font-size:12px;margin-top:3px;line-height:1.45}
.tiles{display:flex;gap:16px}
.tile{display:flex;flex-direction:column;align-items:center;gap:8px;font-size:12.5px;color:var(--ink2)}
.tile span{display:flex;align-items:center;gap:5px}
.tile.on span{color:var(--ink);font-weight:600}
.mini{width:132px;height:84px;border-radius:9px;position:relative;overflow:hidden;box-shadow:0 0 0 .5px var(--line)}
.tile.on .mini{outline:2px solid var(--ink);outline-offset:3px}
.mini i{position:absolute;display:block}
.light .mini{background:radial-gradient(60% 80% at 10% 10%,#F3A45F,transparent 70%),radial-gradient(60% 80% at 90% 100%,#A99BDA,transparent 70%),linear-gradient(150deg,#8EC5D1,#ECE3D9)}
.dark .mini{background:radial-gradient(60% 80% at 10% 10%,#B35A2A,transparent 70%),radial-gradient(60% 80% at 90% 100%,#3F2E77,transparent 70%),linear-gradient(150deg,#1C5566,#16121A)}
.mini .w{position:absolute;inset:10px 12px;border-radius:5px;overflow:hidden;box-shadow:0 0 0 .5px rgba(0,0,0,.2),0 3px 8px rgba(0,0,0,.2)}
.light .mini.aegis .w{background:#E6E6E3}.dark .mini.aegis .w{background:#141412}
.mini.aegis .m1{left:6px;top:9px;width:16px;height:3px;border-radius:2px;background:var(--ink3);opacity:.6;box-shadow:0 8px 0 var(--ink3),0 16px 0 var(--ink3)}
.light .mini.aegis .m2{left:28px;top:5px;right:5px;bottom:5px;border-radius:5px;background:#F2F2EF;box-shadow:0 1px 3px rgba(0,0,0,.1)}
.dark .mini.aegis .m2{left:28px;top:5px;right:5px;bottom:5px;border-radius:5px;background:#1D1C1A}
.slider{display:flex;align-items:center;gap:10px;font-size:12px;color:var(--ink3);flex:none}
.track{width:170px;height:4px;border-radius:2px;background:var(--sunk);position:relative}
.track i{position:absolute;left:0;top:0;bottom:0;border-radius:2px;background:var(--ink2)}
.track b{position:absolute;top:50%;width:18px;height:18px;margin:-9px 0 0 -9px;border-radius:50%;background:#FFF;box-shadow:0 0 0 .5px rgba(0,0,0,.22),0 1px 3px rgba(0,0,0,.25)}
.toggle{width:40px;height:24px;border-radius:12px;background:var(--pri);position:relative;flex:none}
.toggle::after{content:"";position:absolute;right:3px;top:3px;width:18px;height:18px;border-radius:50%;background:var(--onpri)}
`;

const d1Css = String.raw`
/* ===== Direction 1: Vellum. Glass only in the sidebar; everything you read is on an opaque sheet. ===== */
.d1{--fs:13px;--fsm:11px;--gap:16px;--cardR:10px;--fieldR:7px;--priR:7px;--compR:12px;--cb:26px;--pageR:6px;--segR:6px;--bubR:14px 14px 4px 14px;--bubP:6px 12px;--side:252px;--insp:520px}
.d1.light{--glass:rgba(236,236,233,.60);--sheet:#FBFBFA;--panel:#F4F4F2;--ink:#191A1C;--ink2:#4A4C50;--ink3:#6B6D70;--line:rgba(25,26,28,.11);--sel:rgba(25,26,28,.08);--card:#FFF;--field:#FFF;--sunk:rgba(25,26,28,.055);--chip:rgba(25,26,28,.06);--bub:#ECECE9;--acc:#B57A1F;--mark:#AC711F;--acct:#895709;--tint:#F5E8D2;--pri:#191A1C;--onpri:#F2F2EF;--compBg:#FFF;--cbBg:transparent;--fieldSh:0 0 0 .5px rgba(25,26,28,.16),0 1px 1px rgba(0,0,0,.04);--segSh:0 1px 2px rgba(0,0,0,.12),0 0 0 .5px rgba(0,0,0,.06);--grpSh:0 0 0 .5px rgba(25,26,28,.13)}
.d1.dark{--glass:rgba(28,28,26,.50);--sheet:#1E1E1C;--panel:#191917;--ink:#EEEEEB;--ink2:#C1C1BD;--ink3:#9F9E9A;--line:rgba(255,255,255,.085);--sel:rgba(255,255,255,.10);--card:#272724;--field:#30302D;--sunk:rgba(255,255,255,.06);--chip:rgba(255,255,255,.07);--bub:#2C2C29;--acc:#DDA351;--mark:#DDA351;--acct:#DDA351;--tint:#3B2C17;--pri:#EEEEEB;--onpri:#141412;--compBg:#252523;--cbBg:transparent;--fieldSh:0 0 0 .5px rgba(255,255,255,.11);--segSh:0 1px 2px rgba(0,0,0,.4);--grpSh:0 0 0 .5px rgba(255,255,255,.09)}
.d1.win{display:flex}
.d1 .side{width:var(--side);flex:none;background:var(--glass);display:flex;flex-direction:column;padding:54px 10px 0}
.d1 .wm{font:800 19px/1 var(--disp);padding:0 10px 18px}
.d1 .row{height:28px;gap:9px;padding:0 10px;border-radius:7px;font-weight:500}
.d1 .row .ic{color:var(--ink2)}
.d1 .row.on{background:var(--sel)}
.d1 .row.more{font-weight:400;gap:4px}
.d1 .sec{font:600 11px/1 var(--sans);color:var(--ink3);padding:20px 10px 8px}
.d1 .foot{margin:auto -10px 0;height:50px;display:flex;align-items:center;gap:8px;white-space:nowrap;border-top:.5px solid var(--line);padding:0 12px 0 20px}
.d1 .host{display:flex;align-items:center;gap:7px;font-weight:500}
.d1 .host .ic{color:var(--ink2)}
.d1 .new{display:flex;align-items:center;gap:5px;height:26px;padding:0 10px 0 8px;border-radius:7px;background:var(--chip);font-weight:500}
.d1 .main{flex:1;display:flex;flex-direction:column;background:var(--sheet);border-left:.5px solid var(--line);min-width:0}
.d1 .tb{height:52px;display:flex;align-items:stretch;border-bottom:.5px solid var(--line);flex:none}
.d1 .tb .left{flex:1;display:flex;align-items:center;gap:10px;padding:0 10px 0 18px;min-width:0}
.d1 .tb .right{width:var(--insp);display:flex;align-items:center;gap:2px;padding:0 10px 0 12px;border-left:.5px solid var(--line)}
.d1 .tb .title{font-weight:600;font-size:15px;margin-left:6px}
.d1 .who b{display:block;font-weight:600;font-size:14px;line-height:1.15}
.d1 .who span{font:11px/1.3 var(--mono);color:var(--ink3)}
.d1 .ib{width:28px;height:28px;border-radius:7px}
.d1 .ib.on{background:var(--sel);color:var(--ink)}
.d1 .body{flex:1;display:flex;min-height:0}
.d1 .chat{flex:1;display:flex;flex-direction:column;min-width:0}
.d1 .thread{flex:1;padding:20px 36px 14px;max-width:720px;width:100%;margin:0 auto;overflow:hidden}
.d1 .comp{margin:0 auto 16px;width:calc(100% - 64px);max-width:690px;padding:10px 12px 8px 14px;box-shadow:0 0 0 .5px var(--line),0 0 0 .5px rgba(0,0,0,.04),0 2px 8px rgba(0,0,0,.05)}
.d1 .comp .model{background:var(--chip);height:24px}
.d1 .insp{width:var(--insp);flex:none;border-left:.5px solid var(--line);background:var(--panel);display:flex;flex-direction:column;gap:8px;padding:10px 12px 12px}
.d1 .insp.details{padding:18px 20px}
.d1 .insp .page{box-shadow:0 0 0 .5px var(--line)}
.d1 .appr{box-shadow:0 0 0 1px var(--acc),0 6px 18px -6px rgba(0,0,0,.14)}
.d1 .appr .pri{height:28px;border-radius:7px;padding:0 12px}
.d1 .appr .cmd{height:30px}
.d1 .back{display:flex;align-items:center;gap:6px;height:28px;padding:0 6px;font-weight:600;font-size:14px;margin-bottom:10px}
.d1 .search{display:flex;align-items:center;gap:7px;height:28px;padding:0 9px;border-radius:7px;background:var(--sel);color:var(--ink3);margin-bottom:12px}
.d1 .scroll{flex:1;overflow:hidden;padding:28px 0}
.d1 .setcol{max-width:660px;margin:0 auto}
.d1 .mini.glass .m1{left:0;top:0;bottom:0;width:28px;background:var(--glass)}
.d1 .mini.glass .m2{left:28px;top:0;right:0;bottom:0;background:var(--sheet);border-left:.5px solid var(--line)}
.pc .d1{--side:240px;--insp:420px}
.pc .d1 .side{background:transparent;padding-top:20px}
.pc .d1 .main{margin-top:40px;border-radius:8px 0 0 0;border-top:.5px solid var(--line)}
.pc .d1.light .main{background:rgba(251,251,250,.97)}
`;

const d2Css = kilnCss();

const d3Css = String.raw`
/* ===== Direction 3: Lens. Content runs edge to edge; the chrome floats over it as glass. ===== */
.d3{--fs:14px;--fsm:11.5px;--gap:16px;--cardR:18px;--fieldR:10px;--priR:999px;--compR:26px;--cb:32px;--pageR:10px;--segR:999px;--bubR:18px 18px 6px 18px;--bubP:8px 14px;--insp:548px}
.d3.light{--base:rgba(244,245,247,.74);--float:rgba(255,255,255,.52);--rim:rgba(255,255,255,.95);--hair:rgba(20,24,30,.10);--ink:#121417;--ink2:#41454C;--ink3:#676B72;--line:rgba(20,24,30,.08);--sel:rgba(20,24,30,.07);--sunk:rgba(20,24,30,.055);--bub:rgba(20,24,30,.065);--chip:rgba(20,24,30,.06);--card:rgba(255,255,255,.66);--acc:#B57A1F;--mark:#AC711F;--acct:#895709;--tint:#F5E8D2;--pri:#121417;--onpri:#F4F5F7;--compBg:transparent;--cbBg:rgba(20,24,30,.06);--field:rgba(255,255,255,.92);--fieldSh:0 0 0 .5px rgba(20,24,30,.10),0 1px 2px rgba(20,24,30,.06);--segSh:0 1px 3px rgba(20,24,30,.14);--floatSh:0 10px 30px rgba(20,24,40,.13),0 1px 2px rgba(20,24,40,.08);--sheen:linear-gradient(180deg,rgba(255,255,255,.60),rgba(255,255,255,0) 46%);--rimG:linear-gradient(140deg,rgba(255,255,255,1),rgba(255,255,255,.15) 42%,rgba(255,255,255,.05) 60%,rgba(255,255,255,.7));--fadeC:rgba(244,245,247,.9);--grpSh:0 0 0 .5px rgba(20,24,30,.08),0 4px 14px rgba(20,24,40,.06)}
.d3.dark{--base:rgba(16,17,19,.74);--float:rgba(46,48,54,.52);--rim:rgba(255,255,255,.16);--hair:rgba(0,0,0,.55);--ink:#F1F2F4;--ink2:#C6C8CD;--ink3:#9A9DA3;--line:rgba(255,255,255,.08);--sel:rgba(255,255,255,.10);--sunk:rgba(255,255,255,.065);--bub:rgba(255,255,255,.085);--chip:rgba(255,255,255,.08);--card:rgba(52,54,60,.56);--acc:#DDA351;--mark:#DDA351;--acct:#DDA351;--tint:#3B2C17;--pri:#F1F2F4;--onpri:#111214;--compBg:transparent;--cbBg:rgba(255,255,255,.08);--field:rgba(74,76,82,.85);--fieldSh:none;--segSh:0 1px 3px rgba(0,0,0,.45);--floatSh:0 12px 34px rgba(0,0,0,.45),0 1px 2px rgba(0,0,0,.4);--sheen:linear-gradient(180deg,rgba(255,255,255,.10),rgba(255,255,255,0) 40%);--rimG:linear-gradient(140deg,rgba(255,255,255,.55),rgba(255,255,255,.06) 42%,rgba(255,255,255,.02) 60%,rgba(255,255,255,.30));--fadeC:rgba(16,17,19,.85);--grpSh:0 0 0 .5px rgba(255,255,255,.06),0 8px 22px rgba(0,0,0,.35)}
.d3.win{background:var(--base)}
.d3 .gl{background:var(--float);box-shadow:0 0 0 .5px var(--hair),var(--floatSh)}
.d3 .gl::before{content:"";position:absolute;inset:0;border-radius:inherit;background:var(--sheen);pointer-events:none}
.d3 .gl::after{content:"";position:absolute;inset:0;border-radius:inherit;padding:1px;background:var(--rimG);-webkit-mask:linear-gradient(#000 0 0) content-box,linear-gradient(#000 0 0);-webkit-mask-composite:xor;mask-composite:exclude;pointer-events:none}
.d3 .gl>*{position:relative;z-index:1}
.d3 .gl>.tl{position:absolute;left:12px;top:12px}
.d3 .blur{backdrop-filter:blur(22px) saturate(1.6);-webkit-backdrop-filter:blur(22px) saturate(1.6)}
.d3 .side{position:absolute;left:8px;top:8px;bottom:8px;width:244px;border-radius:12px;padding:46px 8px 8px;display:flex;flex-direction:column;z-index:5}
.d3 .search{display:flex;align-items:center;gap:8px;height:32px;padding:0 6px 0 11px;border-radius:16px;background:var(--sunk);color:var(--ink3);margin:0 2px 12px}
.d3 .search kbd{margin-left:auto;font-size:11px;padding:2px 6px;border-radius:5px;background:var(--sel);color:var(--ink2)}
.d3 .row{height:30px;gap:10px;padding:0 10px;border-radius:9px;font-weight:500;font-size:13.5px}
.d3 .row .ic{color:var(--ink2)}
.d3 .row.on{background:var(--sel)}
.d3 .row.more{font-weight:400;gap:4px}
.d3 .sec{font:600 11px/1 var(--sans);color:var(--ink3);padding:18px 10px 8px}
.d3 .foot{margin-top:auto;display:flex;align-items:center;gap:8px;padding:6px 4px 2px 10px}
.d3 .host{display:flex;align-items:center;gap:8px;font-weight:500}
.d3 .new{width:32px;height:32px;border-radius:50%;display:grid;place-items:center;background:var(--pri);color:var(--onpri)}
.d3 .stage{position:absolute;left:252px;right:calc(var(--insp) + 16px);top:0;bottom:0;overflow:hidden}
.d3.noinsp .stage{right:0}
.d3 .thread{position:absolute;inset:0;padding:0 44px 132px;max-width:780px;margin:0 auto;overflow:hidden}
.d3.waiting .thread{padding-bottom:318px}
.d3 .fadeT{position:absolute;left:0;right:0;top:0;height:76px;background:linear-gradient(var(--fadeC),transparent);pointer-events:none}
.d3 .bar{position:absolute;left:16px;right:16px;top:12px;display:flex;align-items:center;gap:8px;z-index:4}
.d3 .bar.center{justify-content:center}
.d3 .cap{position:relative;height:40px;border-radius:20px;display:flex;align-items:center}
.d3 .cap.who{gap:9px;padding:0 12px 0 8px;white-space:nowrap}
.d3 .cap.who b{font-weight:600}
.d3 .cap.who>span:not(.chip){font:11.5px var(--mono);color:var(--ink3);margin-right:4px}
.d3 .cap .ib{width:34px;height:34px;border-radius:50%}
.d3 .cap.icons{padding:0 3px}
.d3 .cap.round{width:40px;justify-content:center}
.d3 .cap.strip{padding:0 4px;gap:0}
.d3 .pill{display:flex;align-items:center;gap:7px;height:32px;padding:0 9px;border-radius:16px;color:var(--ink2)}
.d3 .pill.on{background:var(--pri);color:var(--onpri);padding:0 13px 0 11px}
.d3 .pill.on b{font-weight:600;font-size:13px}
.d3 .compwrap{position:absolute;left:24px;right:24px;bottom:16px;border-radius:26px;padding:14px 14px 10px 18px;z-index:4;max-width:760px;margin:0 auto}
.d3 .apsheet{position:absolute;left:24px;right:24px;bottom:142px;border-radius:24px;z-index:4;max-width:760px;margin:0 auto;padding:4px}
.d3 .apsheet .appr{background:transparent;margin:0}
.d3 .appr .pri{height:36px}
.d3 .insp{position:absolute;right:8px;top:8px;bottom:8px;width:var(--insp);border-radius:12px;padding:10px 12px 12px;display:flex;flex-direction:column;gap:8px;z-index:5}
.d3 .insp.details{padding:10px 18px 18px}
.d3 .itop{display:flex;align-items:center;gap:2px;margin-bottom:2px}
.d3 .itop .ib{width:32px;height:32px;border-radius:50%}
.d3 .itop .seg span{height:28px;padding:0 14px}
.d3 .insp .page{box-shadow:0 0 0 .5px var(--hair)}
.d3 .scroll{position:absolute;inset:0;overflow:hidden;padding:84px 0 40px}
.d3 .setcol{max-width:680px;margin:0 auto}
.d3 .setcol h1{font:800 28px/1 var(--disp);letter-spacing:-.02em;margin:0 0 8px}
.d3 .setcol .lede{margin:0 0 20px;color:var(--ink3)}
.d3 .grp{backdrop-filter:none}
.d3 .mini.glass .m1{inset:0;background:var(--base)}
.d3 .mini.glass .m2{left:3px;top:3px;bottom:3px;width:24px;border-radius:4px;background:var(--float);box-shadow:0 0 0 .5px var(--hair),0 2px 5px rgba(0,0,0,.14)}
.d3 .mini.glass .m3{left:38px;right:10px;bottom:5px;height:10px;border-radius:5px;background:var(--float);box-shadow:0 0 0 .5px var(--hair),0 2px 5px rgba(0,0,0,.14)}
.pc .d3{--insp:420px}
.pc .d3 .cap.who>span:not(.chip){display:none}
.pc .d3 .thread{padding:0 30px 132px}
.pc .d3 .side{width:224px;padding-top:12px}
.pc .d3 .stage{left:232px;top:32px}
.pc .d3 .insp{top:40px}
`;

const CSS = { d1: d1Css, d2: d2Css, d3: d3Css };

// ---------- pages ----------

const desk = (kind, mode, inner) =>
  `<div class="desk ${kind} ${mode}"><i class="s s1"></i><i class="s s2"></i><i class="s s3"></i><i class="s s4"></i><i class="s s5"></i>${inner}</div>`;
const lab = (l) => (l === 'ship' ? '<span class="lab ship">Ships as drawn</span>' : l === 'rend' ? '<span class="lab rend">Needs renderer work</span>' : '');
const notes = (items, mode) =>
  `<ul class="notes">${items.map((n) => `<li>${lab(n.l)}${typeof n.t === 'string' ? n.t : n.t[mode]}</li>`).join('')}</ul>`;

const DIRS = [
  {
    id: 'd1',
    n: 1,
    name: 'Vellum',
    pitch: 'Glass only where the Mac puts it: a frosted sidebar beside an opaque reading sheet.',
    ships: 'ship',
    idea:
      'Vellum takes the Mac’s own grammar and stops there. Only the source-list sidebar is glass: the desktop shows through it, blurred, under a clear neutral tint, while everything you read sits on an opaque paper sheet with one unified toolbar across the chat and the inspector. It uses Mac density (13 px text, 28 px rows), graphite selection, and keeps ochre for the one thing that needs you. It trades spectacle for calm: it is the least glassy of the three and will feel familiar rather than new, but legibility never depends on the wallpaper, it costs nothing extra to draw, and every effect ships with today’s GPUI.',
    scenes: [
      {
        key: 'main',
        title: '1 · Main window',
        lede: 'Quill mid-conversation, reading the Orders page in its browser. The browser is the inspector on the right; the toolbar runs across both.',
        effects: [
          { l: 'ship', t: 'Desktop blur behind the whole window: GPUI’s <code>Blurred</code> mode, an NSVisualEffectView whose tint and saturation GPUI strips, so the blur is all that comes from macOS.' },
          { l: 'ship', t: { light: 'Sidebar tint: #ECECE9 at 60 %, a plain fill over the blur. This is the only glass in the window.', dark: 'Sidebar tint: #1C1C1A at 50 %, a plain fill over the blur. This is the only glass in the window.' } },
          { l: 'ship', t: { light: 'Sheet #FBFBFA and inspector #F4F4F2 are opaque, so nothing inside the window ever needs to blur what is behind it.', dark: 'Sheet #1E1E1C and inspector #191917 are opaque, so nothing inside the window ever needs to blur what is behind it.' } },
          { l: 'ship', t: 'Hairlines at 0.5 px (one device pixel on Retina) between sidebar, sheet, toolbar and inspector.' },
          { l: 'ship', t: 'Window shadow and rounded corners come from macOS; GPUI keeps the shadow in blurred mode (it avoids a fully clear background for that reason).' },
        ],
        mac: [
          'Traffic lights sit in the glass sidebar, inset 20 px, on the wordmark’s left edge. No title text: the toolbar is unified with the content, as in Mail and Notes.',
          '13 px text and 28 px rows, the density of Finder and Mail. Archivo stays for the brand; JetBrains Mono carries metadata and times.',
          'One toolbar spans chat and inspector, and the inspector’s Details/Browser control lives in the toolbar above it, as in Xcode and Keynote.',
          'Selection is a quiet graphite fill. Ochre appears only for “needs you”.',
          'Toggle sidebar ⌃⌘S and inspector ⌥⌘I, the macOS defaults; the empty toolbar drags the window and a double-click zooms it.',
          'When the window is inactive the sidebar tint deepens to 80 % and selection turns grey, as native sidebars do. GPUI keeps the blur active, so we change our fill on deactivate (ships).',
        ],
      },
      {
        key: 'appr',
        title: '2 · An approval waiting',
        lede: 'Atlas asks to run git status. The inspector shows Atlas’s details; the approval card sits in the thread.',
        effects: [
          { l: 'ship', t: { light: 'Approval card: opaque white, a 1 px #B57A1F edge and a soft drop shadow.', dark: 'Approval card: opaque #272724, a 1 px #DDA351 edge and a soft drop shadow.' } },
          { l: 'ship', t: 'Ochre marker in Recents and the “Needs you” chip in the toolbar title: plain fills.' },
          { l: 'ship', t: 'Sidebar glass unchanged; the approval never sits on glass, so its contrast never depends on the wallpaper.' },
        ],
        mac: [
          'Approve is the default button: ⌘↩ approves from anywhere in the chat. Deny and Always allow stay text actions.',
          'The Dock icon carries a badge with the number waiting (NSDockTile, a platform call, not renderer work).',
          'When Tjommie is in the background, a macOS notification offers Approve and Deny as notification actions.',
          'The composer says why it is held: “Atlas is waiting for your approval”.',
        ],
      },
      {
        key: 'set',
        title: '3 · Settings, Appearance',
        lede: 'Settings works like System Settings: the glass sidebar becomes the list of sections, with a way back.',
        effects: [
          { l: 'ship', t: 'Grouped rows on opaque boxes inside the sheet; the sidebar keeps the same glass.' },
          { l: 'ship', t: 'Sidebar glass slider: it only changes the sidebar fill’s alpha (40 % to 90 %).' },
          { l: 'ship', t: 'Reduce transparency (macOS accessibility) makes the sidebar solid. Reading the setting is a small platform call, not renderer work.' },
        ],
        mac: [
          'Settings also opens with ⌘, from the Tjommie menu; ⌘[ goes back.',
          'Back and forward chevrons and the section title sit in the toolbar, as in System Settings.',
          'A search field tops the sections list.',
          'The theme tiles preview each theme in the current mode; the chosen one has a graphite ring and a check.',
        ],
      },
    ],
    pc: {
      lede: 'The same direction on Windows 11: the sidebar sits on Mica, and the content is a solid layer with a rounded top-left corner, the Windows 11 pattern used by Settings and File Explorer.',
      effects: [
        { l: 'ship', t: 'Mica (<code>MicaBackdrop</code>, DWMSBT_MAINWINDOW) under the sidebar and title bar. Mica shows the wallpaper’s colour only, never the windows behind.' },
        { l: 'ship', t: 'Content layer: an opaque fill with an 8 px top-left corner and a hairline.' },
        { l: 'ship', t: 'Caption buttons 46 × 32 px drawn by us; Windows turns Mica solid when the window is inactive.' },
      ],
    },
  },
  {
    id: 'd2',
    n: 2,
    name: 'Kiln',
    chosen: true,
    pitch: 'The whole window is warm, smoked glass; chat and browser float on it as frosted panels.',
    ships: 'ship',
    idea:
      'Kiln reinterprets Aegis as fired glass. The stone frame of Aegis becomes warm smoked glass, a low-chroma ochre over the blurred desktop, and the chat and the browser are panels laid on it, with gutters where the frosted desktop shows. The panels are thicker layers of the same glass, side by side, so none ever sits over other content, which is why all of it ships. When an agent needs you, the glass itself warms. This refinement brings Kiln in line with the Aegis Mac canvas (a 264 px sidebar, Settings as its own window, This Mac, the Aegis agents and the Mac type scale) and sets its opacities so text passes WCAG AA over any wallpaper: the frame is now 78 % in both modes, up from 52 % and 56 %, so text also passes under a hovered control.',
    scenes: [
      {
        key: 'main',
        title: '1 · Main window',
        lede: 'Quill mid-conversation, reading the Orders page in its browser. The sidebar lies directly on the warm glass; chat and browser are panels on it.',
        render: (m) => desk('mac', m, kWin(m, 'main')),
        effects: [
          { l: 'ship', t: 'Desktop blur behind the whole window: GPUI’s <code>Blurred</code> mode, an NSVisualEffectView whose tint and saturation GPUI strips, so the blur is all that comes from macOS.' },
          { l: 'ship', t: both((m) => `Warm frame: ${kHex(m, 'surface.frame')} at ${kPct(m, 'surface.frame')} over the blur (it was ${pct(K_BEFORE[m].frame)}; raised so sidebar text passes AA on any wallpaper, frame 5).`) },
          { l: 'ship', t: both((m) => `Panels: ${kHex(m, 'surface.paper')} at ${kPct(m, 'surface.paper')} on the frame. They sit side by side and never over other content; the 8 px gutters show the frosted desktop.`) },
          { l: 'ship', t: both((m) => `Glass top edge: a 1 px ${tokenHex(resolve(m, 'glass.edge'))} border on each panel’s top (<code>border_t_1</code>).`) },
          { l: 'ship', t: both((m) => `Composer and cards: ${kHex(m, 'surface.raised')} at ${kPct(m, 'surface.raised')} with a warm drop shadow.`) },
        ],
        mac: [
          'Matches the Aegis Mac canvas: a 264 px sidebar, the sidebar toggle beside the traffic lights (⌃⌘S), search by the wordmark (⌘F), and This Mac, a Settings gear and New agent in the foot.',
          'Settings is not a sidebar row on the Mac: it opens as its own window from the Tjommie menu with ⌘, or from the gear by This Mac (frame 3).',
          'Mac density from the Aegis Mac type scale: 14 px messages, 13.5 px sidebar rows 30 px tall, 16 px display names in the toolbar, 11.5 px mono for times.',
          'Agents keep their Aegis colours and shapes: Forge a blue hexagon, Scout a teal blob, Quill a purple droplet, Atlas a green triangle.',
          'Concentric corners: window 16, panels 10 at an 8 px inset.',
          'Text on the frame uses only the primary and secondary inks; the tertiary grey lives on panels and cards, where the fill is thick enough for it.',
        ],
      },
      {
        key: 'appr',
        title: '2 · An approval waiting',
        lede: 'Atlas asks to run git status. The browser is closed, so the thread is a centred column, and the whole frame warms toward ochre until you answer.',
        render: (m) => desk('mac', m, kWin(m, 'appr')),
        effects: [
          { l: 'ship', t: both((m) => `The glass warms: the frame moves to ${kHex(m, 'glass.frameNeed')} at ${kPct(m, 'glass.frameNeed')} over 420 ms on the calm curve, and back when nothing waits. It is only a fill change.`) },
          { l: 'ship', t: 'Approval card: a 1.5 px ochre ring and an ochre glow (a drop shadow) on the raised fill.' },
          { l: 'ship', t: 'The ochre dot in Recents and the Needs you chip: fills.' },
        ],
        mac: [
          'The card shows its keys, as on the Aegis Mac canvas: Approve ⌘↩, Deny ⌘⌫, Always allow ⌥⌘↩. The Agent menu lists the same keys.',
          'Warming is reserved for “needs you”: it is the one moment the glass changes colour. Under Reduce motion it snaps instead of easing.',
          'With the browser closed the thread stays a centred 720 px column.',
          'When Tjommie is in the background the same approval reaches a notification, the notch or the pill (frame 7) and the Dock badge.',
        ],
      },
      {
        key: 'set',
        title: '3 · Settings, Appearance',
        lede: 'Settings is its own window, opened with ⌘, from the Tjommie menu or with the gear by This Mac. Same layout as the Aegis Settings window, in Kiln’s materials, with Glass chosen.',
        render: (m) => desk('mac', m, kWin(m, 'appr', { cls: ' inactive' }) + kSettings(m)),
        effects: [
          { l: 'ship', t: 'The Settings window is a second <code>Blurred</code> window: it frosts whatever is behind it, here the main window and the desktop, under the same warm frame and panel.' },
          { l: 'ship', t: both((m) => `The main window behind is inactive: its frame thickens to ${kPct(m, 'glass.frameInactive')} and its selection quiets. GPUI keeps the blur active when a window is inactive, so Tjommie changes its own fill on deactivate; macOS greys the traffic lights.`) },
          { l: 'ship', t: 'Theme cards and the form: raised fills with drop shadows; the chosen card has a 2 px ink ring and a tick.' },
        ],
        mac: [
          'Titled by its pane, 760 × 510 and not resizable, so the zoom button is off.',
          'Theme is two preview cards, Aegis or Glass; light or dark is a separate three-way control, Match system by default, following the Mac live.',
          'No transparency slider: Kiln’s opacities are fixed at values that pass AA on any wallpaper (frame 5), and Reduce transparency is the off switch (frame 6).',
          'The Motion and transparency row links to Accessibility in System Settings instead of copying its switches.',
        ],
      },
      {
        key: 'windows',
        title: '4 · Windows 11 with Mica Alt',
        lede: 'Windows has no app menu, so Settings keeps its own way in: a Settings row in the sidebar that opens Settings inside the main window, as it does today, and Ctrl+, does the same. The foot says This PC and has no gear.',
        caption: (m) => `Windows 11 · ${m === 'light' ? 'Light' : 'Dark'} · 1140 × 720`,
        render: (m) => desk('pc', m, kWin(m, 'main', { pc: true })),
        effects: [
          { l: 'ship', t: both((m) => `Mica Alt (<code>MicaAltBackdrop</code>, DWMSBT_TABBEDWINDOW) under the warm frame at the same ${kPct(m, 'surface.frame')}.`) },
          { l: 'ship', t: 'Panels, edges and shadows as on the Mac, below a 40 px caption strip.' },
          { l: 'ship', t: 'Caption buttons 46 × 32 px drawn by Tjommie. Windows turns Mica solid when the window is inactive, so the warmth dims with it.' },
        ],
        macTitle: 'Windows notes',
        mac: [
          'Settings stays a sidebar row on Windows: there is no app menu to hold it, and that is where Windows users look today.',
          'The agents use the Aegis shapes here too; the shipped Windows screenshots still draw four blue blobs.',
          'Transparency effects off in Windows settings turns Kiln solid, as frame 6 shows for the Mac.',
        ],
      },
      {
        key: 'worst',
        title: '5 · Worst-case wallpaper',
        lede: 'Kiln over a busy, high-contrast wallpaper: hard black and white bands wider than the blur, saturated stripes and a checkerboard. In light a black band sits under the sidebar; in dark the same wallpaper is inverted, so a white band sits there. Over a band that wide the blurred backdrop is pure black or pure white, so passing here means passing on any wallpaper.',
        render: (m) => worstDesk(m, kWin(m, 'main')),
        effects: [
          { l: 'ship', t: both((m) => `Worst spot: the sidebar over pure ${m === 'light' ? 'black' : 'white'}. Frame ${kPct(m, 'surface.frame')}: names ${r2(CONTRAST[0][m])}, labels ${r2(CONTRAST[1][m])} (both need 4.5), icons ${r2(CONTRAST[2][m])} (needs 3).`) },
          { l: 'ship', t: both((m) => `Panels at ${kPct(m, 'surface.paper')} on that frame: times and the model line ${r2(CONTRAST[8][m])}, messages ${r2(CONTRAST[6][m])}.`) },
          { l: 'ship', t: both((m) => `Warmed frame at ${kPct(m, 'glass.frameNeed')}: labels ${r2(CONTRAST[4][m])}.`) },
        ],
        after: contrastTable(),
        macTitle: 'Final opacities',
        mac: [
          `Frame: ${pct(K.light.surface.frame)} light (was ${pct(K_BEFORE.light.frame)}), ${pct(K.dark.surface.frame)} dark (was ${pct(K_BEFORE.dark.frame)}).`,
          `Warmed frame: ${pct(K.light.glass.frameNeed)} light (was ${pct(K_BEFORE.light.frameNeed)}), ${pct(K.dark.glass.frameNeed)} dark (was ${pct(K_BEFORE.dark.frameNeed)}).`,
          `Inactive frame: ${pct(K.light.glass.frameInactive)} in both modes. The warmed frame matches it: the app draws labels, hovered rows and the needs-you dot straight on the warmed frame, and at the resting frame's ${pct(K.light.surface.frame)} they fell under AA.`,
          `Panels: ${pct(K.light.surface.paper)} light, ${pct(K.dark.surface.paper)} dark (unchanged). They pass because they sit on the frame.`,
          `Cards and the composer: ${pct(K.light.surface.raised)}. Selection on the frame: white at ${pct(K.light.glass.selection)} in light, warm white at ${pct(K.dark.glass.selection)} in dark.`,
          'Two ink changes, no new fill: frame text uses only the primary and secondary inks (the secondary darkened in light and lightened in dark), and the tertiary grey moved off the frame.',
        ],
      },
      {
        key: 'solid',
        title: '6 · Reduce transparency',
        lede: 'With Reduce transparency on in macOS (or Transparency effects off in Windows), Kiln turns solid: the same warm colours as opaque fills, and no blur.',
        render: (m) => desk('mac', m, kWin(m, 'main', { cls: ' solid' })),
        effects: [
          { l: 'ship', t: 'The window’s backdrop switches to <code>Opaque</code> on macOS and to no Mica on Windows, at runtime with <code>set_background_appearance</code>.' },
          { l: 'ship', t: both((m) => `Frame ${kHex(m, 'surface.frame')}, panels ${kHex(m, 'surface.paper')}, cards ${kHex(m, 'surface.raised')}: Kiln’s colours at full opacity. Waiting still warms the frame, to ${resolve(m, 'glass.frameNeed', true)}.`) },
          { l: 'ship', t: 'Edges, shadows and the gutters stay, so the layout reads the same; only the desktop stops showing through.' },
        ],
        mac: [
          'Tjommie must follow the system setting, live: on macOS <code>NSWorkspace.accessibilityDisplayShouldReduceTransparency</code> and its change notification; on Windows <code>UISettings.AdvancedEffectsEnabled</code> and its changed event. GPUI reads neither today, so each is a small platform call, not renderer work.',
          'Increase contrast in macOS also turns on Reduce transparency, so Kiln goes solid there too.',
          'There is no switch for this in Tjommie: the system setting is the only one, linked from Settings (frame 3).',
          'The approval card, the notch pill and the composer were already near-opaque and do not change.',
        ],
      },
      {
        key: 'pill-compact',
        title: '7 · The notch pill: compact',
        lede: 'On a Mac with a notch, the notch stays black whatever the theme (Aegis canvas, frame 5). On a display without one, the same content becomes a pill 6 pt under the menu bar, and the pill follows the theme: here Kiln’s warm panel with its glass edge and a warm shadow. Scout is working and one more agent is busy.',
        caption: (m) => `macOS · ${m === 'light' ? 'Light' : 'Dark'} · top of a display without a notch`,
        render: (m) => strip(m, kPill(m)),
      },
      {
        key: 'pill-event',
        title: '7 · The notch pill: an event',
        lede: 'An approval blooms the pill into a card that stays until answered. It carries the ochre ring and glow of the card in the window.',
        caption: (m) => `macOS · ${m === 'light' ? 'Light' : 'Dark'} · Atlas needs approval`,
        render: (m) => strip(m, kPillEvent(m), true),
        effects: [
          { l: 'ship', t: both((m) => `The pill is its own transparent PopUp window, painted with Kiln’s panel colour at full opacity (${kHex(m, 'surface.paper')}); the edge, the ring and the shadows are drawn shapes.`) },
          { l: '', t: 'Not drawn: a frosted pill. GPUI’s blur view fills the whole rectangle of the pill’s window, so a rounded frosted pill would need GPUI to clip that view to the pill’s shape.' },
          { l: '', t: 'Drawn by macOS: the menu bar, the wallpaper and the app in front.' },
        ],
        mac: [
          'Compact shows the agent at work, its state, and how many more are busy (+1); a click opens Tjommie on that agent.',
          'Like the notch, the pill never takes focus, joins every Space and full-screen app, and is hidden from screen sharing.',
          'The event blooms on the playful spring and folds back on the calm one; keyboard and Reduce motion snap.',
          'Reduce transparency changes nothing here: the pill is already solid.',
        ],
      },
    ],
  },
  {
    id: 'd3',
    n: 3,
    name: 'Lens',
    pitch: 'Content runs edge to edge under floating glass controls, the macOS 26 look. Needs a GPUI backdrop-blur primitive.',
    ships: 'rend',
    idea:
      'Lens is the bold one. Content runs edge to edge and the chrome floats over it: a sidebar inset from the window edge with the traffic lights inside it, capsule toolbars, a floating composer, the browser as a glass sheet, and approvals that rise out of the composer. Where those pieces float over the conversation they blur it, and their edges catch the light. It is the newest Mac look and the most striking of the three, but GPUI cannot draw it yet: it needs a backdrop blur inside the window (render what is below to a texture, blur it, sample it under a rounded mask) on Metal and on DirectX, paid on every scroll frame, plus gradient borders for the rim. Until that lands, Lens can ship in a solid fallback where the floating pieces are 94 % opaque, which keeps the layout but loses the glass.',
    scenes: [
      {
        key: 'main',
        title: '1 · Main window',
        lede: 'Quill mid-conversation. Earlier messages have scrolled up under the floating toolbar; the browser is a glass sheet on the right.',
        effects: [
          { l: 'ship', t: { light: 'Desktop blur behind the window, under a base of #F4F5F7 at 74 %.', dark: 'Desktop blur behind the window, under a base of #101113 at 74 %.' } },
          { l: 'rend', t: 'Toolbar capsules and the composer blur the conversation that scrolls under them: an in-window backdrop blur GPUI does not have.' },
          { l: 'ship', t: 'Sidebar and browser sheet: nothing scrolls under them, so their glass is a tint over the base (52 %) with a drop shadow.' },
          { l: 'rend', t: 'The rim that is bright at the top left and fades round the edge is a gradient border; GPUI borders are one colour. A uniform 1 px light rim ships today.' },
          { l: 'ship', t: 'The sheen (a white-to-clear gradient on the top half) and the scroll-edge fade under the toolbar are plain linear gradients.' },
          { l: 'rend', t: 'Not drawn: the refraction of Liquid Glass, where content bends at a capsule’s edge. It would need a displacement pass on top of the blur.' },
        ],
        mac: [
          'A floating sidebar inset 8 px with the traffic lights inside it, and corners concentric with the window’s.',
          'Search lives in a capsule at the top of the sidebar, with ⌘K.',
          'Toolbar controls are 40 px capsules, grouped by purpose, as in macOS 26 toolbars.',
          'The send button and New agent are the only filled controls.',
          'Solid fallback until the renderer work lands: capsules, composer and sheets at 94 % with no blur. Same layout, ships today.',
        ],
      },
      {
        key: 'appr',
        title: '2 · An approval waiting',
        lede: 'The approval rises out of the composer as a glass sheet, so the decision sits where your hands already are.',
        effects: [
          { l: 'rend', t: 'Approval sheet over the thread: it blurs whatever scrolls behind it. As a solid sheet (94 %) it ships today.' },
          { l: 'ship', t: 'Ochre marker, chip and the composer’s waiting line: fills.' },
          { l: 'ship', t: 'Details sheet on the right: a tint over the base, as in the main window.' },
        ],
        mac: [
          '⌘↩ approves; the sheet collapses back into the composer as a one-line record.',
          'Dock badge and an actionable notification when Tjommie is in the background.',
          'The thread keeps its last message above the sheet, so the request is always in view.',
        ],
      },
      {
        key: 'set',
        title: '3 · Settings, Appearance',
        lede: 'Sections become an icon toolbar in one floating capsule, a nod to the classic Mac preferences window; the chosen section shows its name.',
        effects: [
          { l: 'rend', t: 'The section capsule blurs the settings scrolling under it.' },
          { l: 'ship', t: 'Grouped cards on the base: tints and shadows only.' },
          { l: 'ship', t: '“Glass over content: Solid” turns every floating piece opaque, the same as the fallback, to save battery and for Reduce transparency.' },
        ],
        mac: [
          'Settings also opens with ⌘, from the Tjommie menu; ⌘1 to ⌘9 jump between the first sections.',
          'Hovering an icon in the capsule shows its name as a tooltip.',
          'The theme tiles preview Aegis and Lens in the current mode.',
        ],
      },
    ],
    pc: {
      lede: 'On Windows 11, Lens floats the same pieces over a Mica base. The in-window blur needs the same new primitive on DirectX.',
      effects: [
        { l: 'ship', t: 'Mica (<code>MicaBackdrop</code>) under the base tint.' },
        { l: 'rend', t: 'Capsules and composer blurring the thread: the same backdrop-blur primitive, written again for GPUI’s DirectX renderer.' },
        { l: 'ship', t: 'Caption buttons stay at the window’s top-right edge, where Snap layouts expect them; the browser sheet starts below them.' },
      ],
    },
  },
];

const head = (title, extraCss) =>
  `<!doctype html><html lang="en"><head><meta charset="utf-8"><meta name="viewport" content="width=device-width,initial-scale=1"><title>${title}</title><style>${fontCss}${pageCss}${extraCss}</style></head><body>`;
const topNav = (on) =>
  `<nav class="top"><span class="brand">Glass</span><a href="index.html"${on === 0 ? ' class="on"' : ''}>Overview</a>${DIRS.map(
    (d) => `<a href="direction-${d.n}.html"${on === d.n ? ' class="on"' : ''}>${d.n} · ${d.name}${d.chosen ? ' (chosen)' : ''}</a>`,
  ).join('')}${on ? '<label class="zoom" for="actual">Actual size, 1440 × 900</label>' : ''}</nav>`;

const cap = (m) => (m === 'light' ? 'Light' : 'Dark');
// Each figure carries its screenshot's name, so shots/ keeps stable names whatever the order.
const figure = (shot, caption, deskHtml, notesHtml) =>
  `<figure><figcaption>${caption}</figcaption><div class="fz" data-shot="${shot}">${deskHtml}</div>${notesHtml}</figure>`;

const directionPage = (d) => {
  const build = BUILD[d.id];
  const scenes = d.scenes
    .map(
      (s) =>
        `<section class="scene" id="${s.key}"><h2>${s.title}</h2><p class="lede">${s.lede}</p><div class="pair">` +
        ['light', 'dark']
          .map((m) =>
            figure(
              `direction-${d.n}-${s.key}-${m}`,
              s.caption ? s.caption(m) : `macOS · ${cap(m)}`,
              s.render ? s.render(m) : desk('mac', m, build(m, s.key)),
              s.effects ? notes(s.effects, m) : '',
            ),
          )
          .join('') +
        `</div>${s.after ?? ''}${s.mac ? `<div class="macd"><h3>${s.macTitle ?? 'Premium Mac details'}</h3><ul>${s.mac.map((t) => `<li>${t}</li>`).join('')}</ul></div>` : ''}</section>`,
    )
    .join('');
  const pc = d.pc
    ? `<section class="scene" id="windows"><h2>4 · Windows 11 with Mica</h2><p class="lede">${d.pc.lede}</p><div class="pair">` +
      ['light', 'dark']
        .map((m) => figure(`direction-${d.n}-windows-${m}`, `Windows 11 · ${cap(m)} · 1140 × 720`, desk('pc', m, build(m, 'main', true)), notes(d.pc.effects, m)))
        .join('') +
      `</div></section>`
    : '';
  const chosen = d.chosen ? `<div class="legend"><span class="lab chosen">Chosen</span><span>The owner chose Kiln for Glass on 30 November 2026. Colours: <a href="kiln-tokens.json">kiln-tokens.json</a>.</span></div>` : '';
  const body =
    `<input type="checkbox" id="actual" class="sr"><main>${topNav(d.n)}<header class="intro"><div class="kicker">Glass theme · Direction ${d.n}</div><h1>${d.name}</h1><p class="pitch">${d.pitch}</p><p>${d.idea}</p>` +
    chosen +
    `<div class="legend">${lab(d.ships)}<span>${d.ships === 'ship' ? 'Every effect in this direction ships with today’s GPUI.' : 'Its signature effect needs new GPUI renderer work; a solid fallback ships today.'}</span></div>` +
    `<div class="legend">Labels used below: ${lab('ship')} drawable with today’s GPUI (whole-window blur on macOS, Mica on Windows 11, fills, gradients, borders, shadows, corners). ${lab('rend')} needs a new GPUI primitive.</div></header>` +
    scenes +
    pc +
    `</main>`;
  return head(`Glass · Direction ${d.n}: ${d.name}`, CSS[d.id]) + sprite() + body + `</body></html>`;
};

const indexPage = () => {
  const cards = DIRS.map((d) => {
    const build = BUILD[d.id];
    const open = d.chosen
      ? `Open ${d.name}: main window, approval, Settings, Windows 11, the worst-case wallpaper, Reduce transparency and the notch pill →`
      : `Open ${d.name}: main window, approval, Settings and Windows 11 →`;
    return `<article class="dir${d.chosen ? ' chosen' : ''}"><a class="minis" href="direction-${d.n}.html" aria-label="Open ${d.name}">${['light', 'dark']
      .map((m) => `<div class="mstage">${desk('mac', m, build(m, 'main'))}</div>`)
      .join('')}</a><div class="dtext"><div class="kicker">Direction ${d.n}${d.chosen ? ' <span class="lab chosen">Chosen</span>' : ' · kept as a record'}</div><h2>${d.name}</h2><p class="pitch">${d.pitch}</p><p>${d.idea}</p><div class="legend">${lab(d.ships)}</div><a class="open" href="direction-${d.n}.html">${open}</a></div></article>`;
  }).join('');
  const css = d1Css + d2Css + d3Css + String.raw`
.dir{display:flex;gap:36px;align-items:flex-start;padding:34px 0;border-top:1px solid #D6D6D1;flex-wrap:wrap}
.dir.chosen{border-top:3px solid #B57A1F}
.minis{display:flex;flex-direction:column;gap:10px;flex:none;text-decoration:none}
.mstage{zoom:.3}
.dtext{flex:1;min-width:340px;max-width:720px}
.dtext h2{font:800 34px/1 var(--disp);letter-spacing:-.02em;margin:4px 0 10px}
.dtext .kicker{font:500 12px var(--mono);color:#6B6D70;text-transform:uppercase;letter-spacing:.04em;display:flex;align-items:center;gap:10px}
.dtext .pitch{font-size:18px;margin:0 0 10px}
.dtext p{color:#4A4C50;margin:0 0 12px}
.open{display:inline-block;margin-top:14px;font-weight:600;text-underline-offset:4px}
.facts{background:#F2F2EF;border-radius:16px;padding:18px 22px;max-width:980px;margin:6px 0 30px}
.facts h3{font:600 12px var(--mono);text-transform:uppercase;letter-spacing:.05em;color:#4A4C50;margin:0 0 6px}
.facts ul{margin:0;padding-left:18px;font-size:14px;color:#2E3033}
.facts li{padding:3px 0}
.verdict{display:flex;align-items:center;gap:14px;max-width:980px;margin:0 0 24px;padding:16px 20px;border-radius:16px;background:#FFF;box-shadow:inset 0 0 0 1.5px #B57A1F;font-size:16px}`;
  const body =
    `<main>${topNav(0)}<header class="intro"><div class="kicker">Tjommie · Glass theme</div><h1>Three directions for Glass</h1>` +
    `<p class="pitch">A second, switchable theme beside Aegis (Settings, Appearance), in light and dark, frosted on macOS and Mica on Windows 11. The aim: feel like a premium macOS application while staying recognisably Aegis.</p>` +
    `<p>Each direction page shows the main window, an approval, Settings and a Windows 11 frame, light and dark side by side on an abstract desktop, with every glass effect labelled.</p></header>` +
    `<div class="verdict"><span class="lab chosen">Chosen</span><span>The owner chose <a href="direction-2.html"><b>Kiln</b></a> (direction 2), now refined to the Aegis Mac decisions with AA contrast on any wallpaper; its colours are in <a href="kiln-tokens.json">kiln-tokens.json</a>. Vellum and Lens stay below as a record.</span></div>` +
    `<div class="facts"><h3>What GPUI can draw today (checked in the pinned GPUI source)</h3><ul>` +
    `<li>macOS: <code>WindowBackgroundAppearance::Blurred</code> puts an NSVisualEffectView (UnderWindowBackground, behind window, always active) under the whole window, then strips its tint and its saturation boost. Only the blur comes from macOS; every tint you see is a fill we paint.</li>` +
    `<li>Windows 11: <code>MicaBackdrop</code> and <code>MicaAltBackdrop</code> through DWM. Mica carries the wallpaper’s colour, not the windows behind, and turns solid when the window is inactive.</li>` +
    `<li>Inside the window: translucent fills, linear gradients, one-colour borders, drop shadows and rounded corners. No backdrop blur, no refraction, no gradient borders.</li>` +
    `</ul><div class="legend" style="margin-top:10px">${lab('ship')} drawable today · ${lab('rend')} needs a new GPUI primitive</div></div>` +
    cards +
    `</main>`;
  return head('Glass · Three directions', css) + sprite() + body + `</body></html>`;
};

// Pages first (they fill the sprite), then write.
const pages = DIRS.map((d) => [`direction-${d.n}.html`, directionPage(d)]);
pages.push(['index.html', indexPage()]);
pages.push(['kiln-tokens.json', `${JSON.stringify(kilnTokens(), null, 2)}\n`]);
for (const [file, text] of pages) writeFileSync(join(here, file), text);
console.log(pages.map(([f, h]) => `${f} ${(h.length / 1024).toFixed(0)} KB`).join('\n'));
console.log(CONTRAST.map((r) => `${r.label}: light ${r2(r.light)}, dark ${r2(r.dark)}, solid ${r2(r.lightSolid)} / ${r2(r.darkSolid)} (needs ${r.min})`).join('\n'));
