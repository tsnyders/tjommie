import { BODIES, COLORS, CREW, makeBot, setState, lookAt, bringAlive } from '../shared/bots.js';
import { initDownloads, release, detectOS } from '../shared/downloads.js';
import { Cast, rest, outline } from './cast.js';
import { createChat, PLATFORM, EASE, icon, face } from './chat.js';

const $ = (s, r = document) => r.querySelector(s), $$ = (s, r = document) => [...r.querySelectorAll(s)];
const root = document.documentElement, win = $('#window'), stage = $('#stage'), layer = $('#cast');
const clamp = (v, a, b) => Math.min(b, Math.max(a, v)), lerp = (a, b, t) => a + (b - a) * t;
const reduced = matchMedia('(prefers-reduced-motion: reduce)').matches;
const phone = () => innerWidth < 960;
let pinned = root.classList.contains('pinned');
if (window.gsap && window.MorphSVGPlugin) gsap.registerPlugin(MorphSVGPlugin);

/* ================= who is who ================= */
const you = { made: false, name: 'Boet', shape: 'pill', color: 'red', awake: false };
const YOU = 'you';
const who = n => n === YOU ? { name: you.name, mini: makeBot({ shape: you.shape, color: you.color, size: 20 }) } : { name: n, mini: face(n), job: CREW.find(c => c.name === n)?.job };
const cast = new Cast(win, layer);
cast.add(YOU, you.shape, you.color); setState(cast.get(YOU).bot, 'asleep');
const ids = () => [...cast.actors.keys()];
root.classList.add('cast-on');
bringAlive([...cast.actors.values()].map(a => a.bot));

// small live faces in the sidebar
const homes = () => $$('[data-home]');
$$('.home[data-bot]').forEach(h => { const c = CREW.find(c => c.name === h.dataset.bot); h.replaceChildren(makeBot({ shape: c.shape, color: c.color, size: 20 })); });
bringAlive($$('.home .bot'));

/* ================= story: where the page is ================= */
const STORY = [['chat', .55, [0]], ['agents', .7, [0]], ['make', .7, [0]], ['rooms', .95, [0, .26, .62]], ['projects', 1.1, [0, .24, .48, .74]], ['routines', .95, [0, .6]]];
const DWELL = .34, TOTAL = STORY.reduce((s, x) => s + x[1], 0);
let vh = 0, scene = 'chat', beat = 0, local = 0, folded = false, skipMotion = false;
const sceneEl = id => $(`.scene[data-scene="${id}"]`);
const startOf = id => { let s = 0; for (const x of STORY) { if (x[0] === id) return s; s += x[1]; } return TOTAL; };

function layout() {
  if (!pinned) return;
  root.style.setProperty('--run', TOTAL + DWELL);
  vh = stage.offsetHeight;
  const w = $('#deskwrap'); w.style.marginTop = `${-(1 + DWELL) * vh}px`; $('#dwell').style.height = `${DWELL * vh}px`; $('#downloads').style.cssText = 'position:sticky;top:0';
}
function read() {
  const p = scrollY / vh; let s = 0;
  if (p >= TOTAL - .02) return { id: 'routines', b: 1, t: 1, f: true };
  for (const [id, len, beats] of STORY) { if (p < s + len) { const t = clamp((p - s) / len, 0, 1); let b = 0; beats.forEach((x, i) => { if (t >= x) b = i; }); return { id, b, t, f: false }; } s += len; }
}
let ticking = false;
function onScroll() { if (!ticking) { ticking = true; requestAnimationFrame(() => { ticking = false; sync(); }); } }
function sync(force) {
  if (!pinned) return;
  const r = read(), changed = r.id !== scene, stepped = r.b !== beat; local = r.t;
  if (changed || stepped || force) {
    scene = r.id; beat = r.b; win.dataset.now = scene;
    $$('.scene').forEach(el => { const on = el.dataset.scene === scene; el.classList.toggle('on', on); if (on) for (let i = 0; i < 4; i++) el.classList.toggle('b' + i, i <= beat); });
    if (scene === 'chat' && !started) begin();
    moods(); place({ stagger: changed }); beats(changed);
  }
  if (scene === 'routines') clock(Math.floor(clamp(local / .6, 0, 1) * 8));
  if (r.f !== folded) fold(r.f);
  nav();
}

/* ---------- where everyone stands ---------- */
function slotFor(id) {
  if (scene === 'chat') {
    if (chat && chat.talker === id) return $('#head-slot');
    const rest = ids().filter(x => x !== chat.talker && (x !== YOU || you.made)); const i = rest.indexOf(id);
    return i < 0 ? null : $(`.crowd [data-crowd="${i}"]`);
  }
  if (id === YOU && !you.made && scene !== 'make') return null;
  return $$(`.slot[data-a="${id}"]`, sceneEl(scene)).filter(s => (+s.dataset.from || 0) <= beat && beat <= (s.dataset.to === undefined ? 9 : +s.dataset.to)).pop() || null;
}
function place({ snap = skipMotion, stagger = false } = {}) {
  if (!pinned) return;
  let i = 0;
  for (const id of ids()) {
    let s = slotFor(id), home = false;
    if (!s || !s.offsetWidth) { s = phone() ? null : $(`[data-home="${id}"]`); home = true; }
    if (!s || !s.offsetWidth) { cast.send(id, null); continue; }
    const r = rest(s, win), z = +getComputedStyle(s).zIndex || 4;
    cast.send(id, { x: r.x + r.w / 2, y: r.y + r.h / 2, size: r.w, z: home ? 2 : z }, { snap, delay: stagger ? i++ * 28 : 0 });
  }
  const g = $(`.ghost[data-g="${scene === 'projects' ? beat : 0}"]`), m = $('#mover'), b = rest(g, $('.board'));
  if (snap || !m._put) { m.style.transition = 'none'; } else m.style.transition = `transform var(--spring-calm)`;
  m.style.width = b.w + 'px'; m.style.height = b.h + 'px'; m.style.transform = `translate(${b.x}px,${b.y}px)`; m._put = true;
}
const DOING = {
  ask: { Forge: ['waiting', 'Wants to run npm test'], Scout: ['working', 'Reading the docs'], Quill: ['waiting', 'Wants to edit notes.md'], Ledger: ['idle', 'Nothing on right now'], Pixel: ['working', 'Looking at the settings page'], Atlas: ['waiting', 'Wants to run the checks'], Nova: ['idle', 'Waiting for a first job'] },
  folder: { Forge: ['working', 'Building in its own folder'], Scout: ['working', 'Reading the docs'], Quill: ['working', 'Editing notes.md'], Ledger: ['waiting', 'Wants a file from outside'], Pixel: ['working', 'Redrawing an icon'], Atlas: ['working', 'Running the checks'], Nova: ['idle', 'Waiting for a first job'] },
  full: { Forge: ['working', 'Building'], Scout: ['working', 'Reading the docs'], Quill: ['working', 'Editing notes.md'], Ledger: ['working', 'Adding things up'], Pixel: ['working', 'Redrawing an icon'], Atlas: ['working', 'Running the checks'], Nova: ['working', 'Finding a first job'] },
};
const paused = new Set(); let autonomy = 'ask';
function moods() {
  if (!pinned) return;
  for (const id of ids()) {
    let s = 'idle';
    if (scene === 'chat') s = id === chat.talker ? chat.state || 'idle' : 'idle';
    else if (scene === 'agents') s = paused.has(id) ? 'asleep' : DOING[autonomy][id]?.[0] || 'idle';
    else if (scene === 'projects') s = beat && id === ['', 'Forge', 'Quill', tester()][beat] ? (beat === 3 ? 'idle' : 'working') : 'idle';
    else if (scene === 'routines') s = id === 'Ledger' || id === 'Atlas' || (id === 'Quill' && !beat) ? 'asleep' : 'idle';
    if (id === YOU && scene === 'make') s = you.awake || you.made ? 'idle' : 'asleep';
    if (folded) s = 'idle';
    cast.state(id, s);
  }
}
const tester = () => you.made ? YOU : 'Atlas';
let beatTimer = 0;
function beats(changed) {
  clearTimeout(beatTimer);
  if (scene === 'rooms') {
    const f = cast.get('Forge'), s = cast.get('Scout');
    const face2 = () => { if (scene !== 'rooms') return; if (beat) { cast.look(f, f.tx + 900, f.ty + 40, 3.4); cast.look(s, s.tx - 900, s.ty + 40, 3.4); } };
    if (beat === 1) beatTimer = setTimeout(() => { face2(); cast.nudge('Forge', 1); cast.nudge('Scout', -1); }, 360); else beatTimer = setTimeout(face2, 200);
  }
  if (scene === 'projects') {
    $$('.ticker p').forEach(p => p.classList.toggle('on', +p.dataset.t === beat));
    $$('.mm').forEach(p => p.classList.toggle('on', +p.dataset.m === beat));
    $('.tbar i').style.transform = `scaleX(${[.02, .4, .72, 1][beat]})`;
    const id = ['Scout', 'Forge', 'Quill', tester()][beat]; if (beat) beatTimer = setTimeout(() => cast.hop(id, beat === 3 ? 1.1 : .7), 430);
  }
  if (scene === 'routines') setState(still, beat ? 'idle' : 'asleep');
  if (scene === 'routines' && beat === 1) beatTimer = setTimeout(() => cast.hop('Quill', 1.1), 260);
}

/* ---------- the highlight in the sidebar ---------- */
const hl = $('.nav-hl');
function nav() {
  const key = folded ? 'downloads' : scene === 'make' ? 'agents' : scene;
  const el = key === 'chat' ? $(`.recent[data-chat="${chat.talker}"]`) : $(`.nav-row[data-go="${key}"]`);
  if (nav.el === el) return; nav.el = el;
  $$('.nav .is-cur').forEach(n => { n.classList.remove('is-cur'); n.removeAttribute('aria-current'); });
  if (!el) return; el.classList.add('is-cur'); el.setAttribute('aria-current', 'true');
  const r = rest(el, $('.nav')); hl.style.height = r.h + 'px'; hl.style.transform = `translateY(${r.y}px)`; hl.style.opacity = 1;
}

// stacked (reduced motion, very short windows): the highlight follows the section under the middle of the screen
const spot = new IntersectionObserver(es => { if (pinned) return; const e = es.filter(x => x.isIntersecting).pop(); if (!e) return; scene = e.target.dataset.scene; nav(); }, { rootMargin: '-45% 0px -54% 0px' });
$$('.scene').forEach(s => spot.observe(s));

/* ---------- going somewhere: the page jumps, the window animates ---------- */
function go(id, e) {
  closeDrawer(); const key = !!e && e.detail === 0 && e.isTrusted;
  if (!pinned) { const t = $('#' + id); t?.scrollIntoView({ behavior: reduced ? 'auto' : 'smooth' }); }
  else {
    const i = STORY.findIndex(x => x[0] === id), y = i < 0 ? (TOTAL + .02) * vh : i === 0 ? 0 : (startOf(id) + .04) * vh;
    if (key) { skipMotion = true; root.classList.add('instant'); }
    scrollTo({ top: Math.ceil(y), behavior: 'instant' }); sync();
    if (key) requestAnimationFrame(() => requestAnimationFrame(() => { skipMotion = false; root.classList.remove('instant'); }));
  }
  if (key) { const h = id === 'chat' ? $('#field') : $(`#${id} [tabindex="-1"]`); setTimeout(() => h?.focus({ preventScroll: true }), 30); }
}
document.addEventListener('click', e => {
  const g = e.target.closest('[data-go]'), c = e.target.closest('[data-chat]');
  if (g) { e.preventDefault(); go(g.dataset.go, e); }
  else if (c) { e.preventDefault(); const same = chat.talker === c.dataset.chat; if (!same) chat.open(c.dataset.chat); started = true; go('chat', e); if (scene === 'chat') { moods(); place(); nav(); } }
});

/* ================= the chat ================= */
const osRaw = detectOS(), os = PLATFORM[osRaw] ? osRaw : 'other', P = PLATFORM[os];
const toasts = $('#toasts');
function toast(text, ic = 'check') {
  const el = document.createElement('div'); el.className = 'toast'; el.innerHTML = icon(ic); el.append(text); toasts.replaceChildren(el);
  if (!reduced) el.animate([{ transform: 'translateY(-18px)', opacity: 0 }, { opacity: 1, offset: .3 }, { transform: 'none', opacity: 1 }], { duration: 510, easing: EASE.PLAY });
  clearTimeout(toast.t); toast.t = setTimeout(() => { const a = el.animate([{ opacity: 1 }, { opacity: 0, transform: reduced ? 'none' : 'translateY(-8px)' }], { duration: 200, easing: EASE.OUT, fill: 'forwards' }); a.onfinish = () => el.remove(); }, 3600);
}
let hold = 0; // while set, the crew looks at one spot instead of the pointer
function attend(x, y, ms) { hold = performance.now() + ms; if (scene === 'chat') cast.lookAll(x, y); }
let started = false, chat = { talker: 'Forge', state: '' };
chat = createChat({
  cast, reduced, os, who, toast, attend,
  hop: (n, p) => { if (scene === 'chat' && pinned) cast.hop(n, p); },
  onState: (t, s) => { if (scene === 'chat' && !folded) cast.state(t, s); $$('.recent .state').forEach(n => n.replaceChildren()); if (s === 'waiting') { const d = document.createElement('span'); d.className = 'dot'; const x = document.createElement('span'); x.className = 'sr'; x.textContent = 'Needs you'; $(`.recent[data-chat="${t}"] .state`)?.append(d, x); } },
  onApprove: p => { toast(p.file ? 'Approved. Your download is starting.' : 'Link copied.'); ids().forEach((id, i) => { if (id !== 'Forge') setTimeout(() => { if (scene === 'chat' && pinned) cast.hop(id, .8); }, 260 + i * 70); }); },
});
function begin() { started = true; if (reduced) chat.adopt(); else setTimeout(() => chat.open('Forge'), 350); }

/* ---------- the visitor's own platform leads ---------- */
function lead() {
  $('[data-dl-label]').textContent = P.label; $('[data-dl-note]').textContent = P.fine; $('[data-machine]').textContent = P.machine;
  const main = $('#dl-main'), ms = $('#main-size');
  if (P.file) { main.dataset.dl = P.file; ms.dataset.size = P.file; $$('[data-dl-mine]').forEach(a => { a.dataset.dl = P.file; }); }
  else { [main, ...$$('[data-dl-mine]')].forEach(a => { delete a.dataset.dl; a.href = '#downloads'; a.dataset.go = 'downloads'; }); ms.hidden = true; $('.cta .link').hidden = true; $('.pitch-copy .fine').textContent = 'No iPhone app yet. Open this page on your Windows PC or Mac.'; }
  if (os === 'mac') { $('.cta .link').textContent = 'Windows and Android'; $('.dl-grid').classList.add('mac'); }
  if (os === 'android') $('.cta .link').textContent = 'Get it for your computer';
}
function names() {
  $$('[data-file-of]').forEach(n => { n.textContent = decodeURIComponent(release.files[n.dataset.fileOf].url.split('/').pop()); });
  chat.refreshFile();
}
lead(); initDownloads().then(names); names();
$$('a[data-dl]').forEach(a => a.addEventListener('click', () => { if (a.closest('.approval')) return; toast(`Download started: ${{ windows: 'Windows', mac: 'Mac', android: 'Android' }[a.dataset.dl]}`, 'download'); if (scene === 'chat' && !folded) { chat.settleFromOutside(); ids().forEach((id, i) => setTimeout(() => cast.hop(id, .8), i * 60)); } }));

/* ================= agents ================= */
const LINES = { ask: 'Checks with you before every change. A good place to start.', folder: 'Works freely in its own folder. Asks before anything else.', full: 'Never asks. Tjommie makes you confirm before you turn it on.' };
const PILLS = { waiting: '<span class="pill pill-needs"><span class="dot"></span>Needs you</span>', working: '<span class="pill pill-working">Working</span>', idle: '<span class="pill pill-idle">Idle</span>', asleep: `<span class="pill pill-quiet">${icon('pause')}Paused</span>` };
function cards(animate) {
  $$('.agent').forEach((c, i) => {
    const n = c.dataset.agent, [s, t] = DOING[autonomy][n], p = paused.has(n), st = $('.cstate', c), key = p ? 'asleep' : s;
    $('.cdoing', c).textContent = p ? 'Paused by you' : t;
    if (st.dataset.k !== key) { st.dataset.k = key; st.innerHTML = PILLS[key]; if (animate && !reduced) st.firstChild.animate([{ opacity: 0, transform: 'translateY(4px)' }, { opacity: 1, transform: 'none' }], { duration: 280, delay: i * 30, easing: EASE.OUT, fill: 'backwards' }); }
  });
}
function segmented() { const l = $('#autonomy input:checked').parentElement, h = $('.seg-hl'); if (!l.offsetWidth) return; h.style.width = l.offsetWidth + 'px'; h.style.transform = `translateX(${l.offsetLeft}px)`; }
$('#autonomy').addEventListener('change', e => { autonomy = e.target.value; $('#autoline').textContent = LINES[autonomy]; if (!reduced) $('#autoline').animate([{ opacity: 0 }, { opacity: 1 }], { duration: 280, easing: EASE.OUT }); segmented(); cards(true); moods(); });
$$('[data-pause]').forEach(b => b.addEventListener('click', () => { const n = b.closest('.agent').dataset.agent, p = !paused.has(n); p ? paused.add(n) : paused.delete(n); b.setAttribute('aria-pressed', p); b.setAttribute('aria-label', `${p ? 'Resume' : 'Pause'} ${n}`); b.innerHTML = icon(p ? 'play' : 'pause'); cards(true); moods(); if (!p) cast.hop(n, .8); }));
cards();

/* ================= make your own ================= */
const mk = { name: $('#mk-name'), tag: $('#mk-tag'), go: $('#mk-go'), label: $('#mk-label') };
function options(holder, name, items, cls, make) { const w = document.createElement('div'); w.className = 'opts'; items.forEach(k => { const l = document.createElement('label'); l.className = 'opt'; const i = document.createElement('input'); i.type = 'radio'; i.name = name; i.value = k; i.setAttribute('aria-label', k); i.checked = you[name] === k; const s = document.createElement('span'); s.className = cls; make(s, k); l.append(i, s); w.append(l); }); holder.append(w); }
options($('#mk-colors'), 'color', Object.keys(COLORS), 'sw', (s, k) => s.style.setProperty('--c', COLORS[k]));
options($('#mk-shapes'), 'shape', Object.keys(BODIES).filter(k => k !== 'shield'), 'shp', (s, k) => s.append(makeBot({ shape: k, color: you.color, size: 22 })));
const stackedYou = () => { const s = $('.make-view .slot'); if (!pinned) { s.replaceChildren(makeBot({ shape: you.shape, color: you.color, size: 200, state: you.awake || you.made ? 'idle' : 'asleep' })); } };
function dress(anim = true) {
  cast.reshape(YOU, you.shape, you.color, anim && !reduced); $$('#mk-shapes .bot-body').forEach(p => p.setAttribute('fill', COLORS[you.color])); mk.tag.textContent = you.name; stackedYou();
  if (!you.made) return;
  $$('[data-you]').forEach(n => { n.textContent = you.name; }); $('#room-you').replaceChildren(who(YOU).mini);
  const r = $('.recent[data-chat="you"]'); if (r) { $('.home', r).replaceChildren(makeBot({ shape: you.shape, color: you.color, size: 20 })); $('.nm', r).textContent = you.name; }
  $$('.is-tester b').forEach(n => { n.textContent = you.name; }); $('[data-t="3"]').textContent = `${you.name} runs the checks. You bring in the exact commit that passed.`; peek();
}
function wake(on) { if (you.awake === on) return; you.awake = on; if (!you.made) { cast.state(YOU, on ? 'idle' : 'asleep'); if (on) cast.hop(YOU, .6); stackedYou(); } }
$('#maker').addEventListener('change', e => { if (e.target.type !== 'radio') return; you[e.target.name] = e.target.value; dress(); if (pinned) cast.hop(YOU, .55); });
mk.name.addEventListener('input', () => { const v = mk.name.value.trim(); you.name = v || 'Boet'; wake(!!v); dress(false); if (pinned) { const r = mk.name.getBoundingClientRect(); hold = performance.now() + 1200; cast.look(cast.get(YOU), r.left + 20 + v.length * 9, r.top + 20); } });
$('#maker').addEventListener('submit', e => {
  e.preventDefault(); const first = !you.made;
  if (!first) { go('rooms'); return; }
  you.made = you.awake = true; root.classList.add('has-you'); document.activeElement?.blur?.();
  const a = document.createElement('a'); a.className = 'recent'; a.href = '#chat'; a.dataset.chat = YOU; a.innerHTML = '<span class="home" data-home="you"></span><span class="nm truncate"></span><span class="state"></span>'; $('.recents').prepend(a);
  if (!reduced) { $$('.recent').forEach(r => { if (r !== a) r.animate([{ transform: 'translateY(-37px)' }, { transform: 'none' }], { duration: 560, easing: EASE.CALM }); }); a.animate([{ opacity: 0 }, { opacity: 1 }], { duration: 420, easing: EASE.OUT, delay: 140, fill: 'backwards' }); }
  $$('.s-projects .slot[data-a="Atlas"]').forEach(s => { s.dataset.a = YOU; s.replaceChildren(makeBot({ shape: you.shape, color: you.color, size: 40 })); s.closest('.role')?.classList.add('is-tester'); });
  dress(false); mk.label.textContent = 'Meet the crew'; $('#mk-note').textContent = `${you.name} is on the team. Keep scrolling and you’ll run into each other.`;
  toast(`${you.name} joined the crew`); cast.state(YOU, 'idle'); cast.hop(YOU, 1.2); setTimeout(() => { cast.hop(YOU, .7); }, 640);
  // the row icons slide with their rows; the big actors underneath jump to the new spots unseen
  if (pinned) { const rest = [...cast.actors.values()].filter(x => x.id !== YOU); rest.forEach(x => { x.el.style.visibility = 'hidden'; }); place({ snap: true }); setTimeout(() => rest.forEach(x => { x.el.style.visibility = ''; }), 620); }
  nav.el = null; nav(); if (!pinned) stackedYou(); mk.go.focus({ preventScroll: true });
});

/* ================= routines ================= */
const ticks = $('#ticks'); for (let i = 0; i < 12; i++) { const p = document.createElementNS('http://www.w3.org/2000/svg', 'path'); p.setAttribute('d', `M100 ${i % 3 ? 14 : 12}V${i % 3 ? 20 : 24}`); p.setAttribute('transform', `rotate(${i * 30} 100 100)`); if (!(i % 3)) p.setAttribute('class', 'q'); ticks.append(p); }
const digits = $$('#digits span'); let minute = -1;
$$('.hand').forEach(h => { h.style.transition = 'transform var(--spring-snappy)'; });
function clock(m) {
  if (m === minute) return; const was = minute, up = m > was; minute = m;
  $('#hand-h').style.transform = `rotate(${(7 + (52 + m) / 60) * 30}deg)`; $('#hand-m').style.transform = `rotate(${(52 + m) * 6}deg)`;
  const s = m >= 8 ? '8:00' : `7:${52 + m}`;
  digits.forEach((d, i) => {
    const old = d.dataset.v ?? d.textContent, ch = s[i]; d.dataset.v = ch; if (old === ch && d.dataset.set) return; d.dataset.set = 1;
    if (was < 0 || reduced) { d.textContent = ch; return; }
    d.innerHTML = up ? `<em>${old}</em><em>${ch}</em>` : `<em>${ch}</em><em>${old}</em>`;
    const k = [{ transform: 'translateY(0)' }, { transform: 'translateY(-100%)' }]; if (!up) k.reverse();
    let last; $$('em', d).forEach(e => { last = e.animate(k, { duration: 360, easing: EASE.OUT, fill: 'both' }); }); last.onfinish = () => { if (d.dataset.v === ch) d.textContent = ch; };
  });
}
clock(pinned ? 0 : 8);
const still = makeBot({ shape: 'droplet', color: 'purple', size: 52, state: pinned ? 'asleep' : 'idle' }); $('#still-quill').replaceChildren(still);

/* ================= the window folds into its icon ================= */
const F = { p: 0, v: 0, t: 0, raf: 0, last: 0, box: null }, tb = $('#taskbar'), tbIcon = $('#tb-icon');
function fold(on) {
  folded = on; root.classList.toggle('folded', on); F.t = on ? 1 : 0; root.classList.remove('gone'); root.classList.add('folding'); moods();
  if (skipMotion) { F.p = F.t; F.v = 0; if (on) popped(); return foldEnd(); }
  const i = rest(tbIcon, tb); F.box = { x: tb.offsetLeft - tb.offsetWidth / 2 + i.x, y: tb.offsetTop + i.y, s: 46, w: win.offsetWidth, h: win.offsetHeight };
  if (!F.raf) { F.last = performance.now(); F.raf = requestAnimationFrame(foldTick); }
}
const smooth = x => x * x * (3 - 2 * x);
function foldTick(now) {
  F.raf = 0; const dt = clamp((now - F.last) / 1000, 0, .032); F.last = now; const was = F.p;
  for (let i = 0; i < 4; i++) { const h = dt / 4; F.v += (-120 * (F.p - F.t) - 21.5 * F.v) * h; F.p += F.v * h; }
  if (was < .9 && F.p >= .9 && F.t === 1) popped();
  if (Math.abs(F.p - F.t) < .002 && Math.abs(F.v) < .03) { F.p = F.t; F.v = 0; return foldEnd(); }
  const b = F.box, p = clamp(F.p, 0, 1), q = smooth(p);
  // the lower edge gets there first and drags the rest through a narrowing neck
  const top = lerp(0, b.y, Math.pow(p, 2.1)), bottom = lerp(b.h, b.y + b.s, smooth(Math.min(1, p * 1.5)));
  const wTop = lerp(b.w, b.s, Math.pow(p, 1.5)), wBot = lerp(b.w, b.s, smooth(Math.min(1, p * 1.7))), cx = lerp(b.w / 2, b.x + b.s / 2, smooth(Math.min(1, p * 1.7))), cTop = lerp(b.w / 2, b.x + b.s / 2, q);
  const sx = wTop / b.w, sy = (bottom - top) / b.h, tx = cTop - wTop / 2;
  win.style.transform = `translate(${tx}px,${top}px) scale(${sx},${sy})`;
  let L = '', R = ''; const N = 14;
  for (let k = 0; k <= N; k++) { const v = k / N, e = smooth(v), w = lerp(wTop, wBot, e), c = lerp(cTop, cx, e), l = (c - w / 2 - tx) / sx, r = (c + w / 2 - tx) / sx, y = (v * b.h).toFixed(1); L += `${l.toFixed(1)}px ${y}px,`; R = `${r.toFixed(1)}px ${y}px,` + R; }
  win.style.clipPath = `polygon(${L}${R.slice(0, -1)})`;
  win.style.opacity = p > .86 ? ((1 - p) / .14).toFixed(3) : 1;
  F.raf = requestAnimationFrame(foldTick);
}
function foldEnd() { win.style.transform = win.style.clipPath = win.style.opacity = ''; root.classList.remove('folding'); root.classList.toggle('gone', F.t === 1); if (!F.t) root.classList.remove('popped'); }
function popped() {
  root.classList.add('popped');
  if (reduced || skipMotion) return;
  $('.appicon').animate([{ transform: 'none' }, { transform: 'scale(1.16,.86)', offset: .2 }, { transform: 'translateY(-12px) scale(.95,1.06)', offset: .48 }, { transform: 'scale(1.05,.95)', offset: .76 }, { transform: 'none' }], { duration: 620, easing: EASE.OUT });
  $$('.ib>g').forEach((g, i) => g.animate([{ transform: 'none' }, { transform: 'translateY(-22%) rotate(-6deg)' }, { transform: 'none' }], { duration: 420, delay: 160 + i * 70, easing: EASE.OUT }));
  const pk = $('#peek').getBoundingClientRect(); if (pk.bottom < 0 || pk.top > innerHeight) return;
  $$('#peek .bot').forEach((b, i) => b.animate([{ transform: 'translateY(100%)' }, { transform: 'none' }], { duration: 510, delay: 40 + i * 60, easing: EASE.PLAY, fill: 'backwards' }));
}
tbIcon.addEventListener('click', e => go('chat', e));
$('#cap-max').addEventListener('click', () => { document.fullscreenElement ? document.exitFullscreen() : root.requestFullscreen?.().catch(() => {}); });

// the crew behind the Windows card
let unpeek = () => {}, peekers = [];
function peek() { unpeek(); peekers = [...CREW.map(c => makeBot({ shape: c.shape, color: c.color, size: 72 })), ...(you.made ? [makeBot({ shape: you.shape, color: you.color, size: 72 })] : [])]; $('#peek').replaceChildren(...peekers); unpeek = bringAlive(peekers); }
peek();

/* ================= lights ================= */
let flooding = null;
function lights(e) {
  const next = root.dataset.theme === 'dark' ? 'light' : 'dark';
  const set = () => { root.dataset.theme = next; $$('.lights').forEach(b => b.setAttribute('aria-checked', next === 'light')); $('meta[name="theme-color"]').content = next === 'dark' ? '#141412' : '#E6E6E3'; try { localStorage.setItem('tj-theme', next); } catch {} };
  const key = e.detail === 0 && e.isTrusted;
  if (reduced || key || !document.startViewTransition) return set();
  flooding?.skipTransition(); root.classList.add('vt');
  const b = e.currentTarget.getBoundingClientRect(), x = b.left + b.width / 2, y = b.top + b.height / 2, far = Math.hypot(Math.max(x, innerWidth - x), Math.max(y, innerHeight - y));
  const shape = folded ? 'pill' : cast.get(scene === 'make' ? YOU : chat.talker).shape;
  const t = flooding = document.startViewTransition(set);
  t.ready.then(() => { root.animate({ clipPath: [`path("${outline(shape, x, y, .3)}")`, `path("${outline(shape, x, y, far / 8)}")`] }, { duration: 720, easing: 'cubic-bezier(.6,0,.2,1)', pseudoElement: '::view-transition-new(root)', fill: 'both' }); }).catch(() => {});
  t.finished.finally(() => { if (flooding === t) { flooding = null; root.classList.remove('vt'); cast.blinkAll(); } });
}
$$('.lights').forEach(b => { b.addEventListener('click', lights); b.setAttribute('aria-checked', root.dataset.theme === 'light'); });

/* ================= phone drawer ================= */
const side = $('#sidebar'), scrim = $('#scrim'), menu = $('#menu');
function openDrawer() { scrim.hidden = false; scrim.offsetWidth; root.classList.add('drawer-open'); menu.setAttribute('aria-expanded', 'true'); $('.mainarea').inert = true; if (document.activeElement === menu) $('.nav-row', side).focus({ preventScroll: true }); }
function closeDrawer() { if (!root.classList.contains('drawer-open')) return; root.classList.remove('drawer-open'); side.style.transform = side.style.transition = ''; menu.setAttribute('aria-expanded', 'false'); $('.mainarea').inert = false; setTimeout(() => { if (!root.classList.contains('drawer-open')) scrim.hidden = true; }, 220); }
menu.addEventListener('click', openDrawer); scrim.addEventListener('click', closeDrawer);
addEventListener('keydown', e => { if (e.key === 'Escape' && root.classList.contains('drawer-open')) { closeDrawer(); menu.focus(); } });
{ // it follows the finger, and a flick decides
  let x0 = 0, y0 = 0, dx = 0, on = false, id = null, lastX = 0, lastT = 0, v = 0;
  side.addEventListener('pointerdown', e => { if (!phone() || id !== null) return; id = e.pointerId; x0 = lastX = e.clientX; y0 = e.clientY; lastT = e.timeStamp; on = false; v = 0; });
  side.addEventListener('pointermove', e => { if (e.pointerId !== id) return; dx = e.clientX - x0; if (!on) { if (Math.abs(dx) < 8 || Math.abs(e.clientY - y0) > Math.abs(dx)) return; on = true; side.setPointerCapture(id); side.style.transition = 'none'; } v = (e.clientX - lastX) / Math.max(1, e.timeStamp - lastT); lastX = e.clientX; lastT = e.timeStamp; side.style.transform = `translateX(${dx > 0 ? dx * .15 : dx}px)`; });
  const up = e => { if (e.pointerId !== id) return; id = null; if (!on) return; side.style.transition = ''; side.offsetWidth; side.style.transform = ''; if (dx < -110 || v < -.4) closeDrawer(); };
  side.addEventListener('pointerup', up); side.addEventListener('pointercancel', up); side.style.touchAction = 'pan-y';
  side.addEventListener('click', e => { if (on) { e.preventDefault(); e.stopPropagation(); on = false; } }, true);
}

/* ================= eyes ================= */
let mx = 0, my = 0, lookQ = false;
addEventListener('pointermove', e => {
  if (e.pointerType === 'touch' || reduced) return; mx = e.clientX; my = e.clientY;
  if (lookQ) return; lookQ = true;
  requestAnimationFrame(() => { lookQ = false; if (performance.now() < hold) return; if (pinned && !folded) { if (scene === 'rooms' && beat) { for (const a of cast.actors.values()) if (a.id !== 'Forge' && a.id !== 'Scout') cast.look(a, mx, my); } else cast.lookAll(mx, my); } else peekers.forEach(b => lookAt(b, mx, my)); });
}, { passive: true });
$$('#dl-main, .dl-main .btn-xl').forEach(b => b.addEventListener('pointerenter', () => { const r = b.getBoundingClientRect(); attend(r.left + r.width / 2, r.top + r.height / 2, 500); }));

/* ================= go ================= */
$$('.words').forEach(p => { const w = p.textContent.trim().split(/\s+/); p.replaceChildren(...w.flatMap((t, i) => { const s = document.createElement('span'); s.className = 'w'; s.style.setProperty('--w', i); s.textContent = t; return i < w.length - 1 ? [s, ' '] : [s]; })); });
function setMode() {
  const want = !reduced && innerHeight >= 600; if (want === pinned) return; pinned = want; root.classList.toggle('pinned', pinned); root.classList.remove('gone', 'folding', 'folded'); folded = false;
  if (!pinned) { $('#deskwrap').style.cssText = $('#downloads').style.cssText = $('#dwell').style.cssText = ''; $('#mover').style.cssText = ''; $('#mover')._put = false; clock(8); stackedYou(); }
}
let lastW = innerWidth, lastH = innerHeight;
addEventListener('resize', () => { if (phone() && innerWidth === lastW && Math.abs(innerHeight - lastH) < 160) return; const keep = pinned ? [scene, local] : null; lastW = innerWidth; lastH = innerHeight; setMode(); layout(); segmented(); nav.el = null; if (keep && pinned && !folded) scrollTo({ top: (startOf(keep[0]) + keep[1] * STORY.find(x => x[0] === keep[0])[1]) * vh, behavior: 'instant' }); if (pinned) { skipMotion = true; sync(true); place({ snap: true }); skipMotion = false; } });
document.addEventListener('visibilitychange', () => { if (!document.hidden) cast.wake(); });
addEventListener('scroll', onScroll, { passive: true });
if (!reduced) $('#inner').replaceChildren();
if (!pinned) { begin(); stackedYou(); }
layout(); segmented();
root.dataset.ready = '1';
if (pinned) {
  skipMotion = true; const h = location.hash.slice(1); if (h && (STORY.some(x => x[0] === h) || h === 'downloads')) go(h); sync(true); skipMotion = false;
  if (scene === 'chat') { // the crew walks in
    let i = 0; for (const a of cast.actors.values()) { if (!a.shown) continue; a.inner.animate([{ transform: 'translateY(46%)', opacity: 0 }, { opacity: 1, offset: .35 }, { transform: 'none', opacity: 1 }], { duration: 640, delay: 80 + i++ * 55, easing: EASE.PLAY, fill: 'backwards' }); }
  }
}
document.fonts?.ready.then(() => { segmented(); nav.el = null; nav(); if (pinned) place({ snap: true }); });
