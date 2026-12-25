import { initDownloads, detectOS } from '../shared/downloads.js';

const $ = (s, r = document) => r.querySelector(s), $$ = (s, r = document) => [...r.querySelectorAll(s)];
const root = document.documentElement, { gsap, ScrollTrigger } = window;
const reduced = matchMedia('(prefers-reduced-motion: reduce)').matches;
initDownloads();

/* ---- lead with the visitor's own platform ---- */
const os = detectOS(), dl = $('[data-hero-dl]'), label = $('[data-hero-label]'), alt = $('[data-hero-alt]'), note = $('[data-hero-note]');
const lead = (kind, text, other, html) => { dl.dataset.dl = kind; dl.href = $(`#downloads [data-dl="${kind}"]`).href; label.textContent = text; alt.textContent = other; note.innerHTML = html; };
if (os === 'mac') lead('mac', 'Download for Mac', 'Windows and Android', 'Your agents run right on your Mac. Apple silicon, macOS 15 or newer. Bring your own AI account.');
else if (os === 'android') lead('android', 'Download for Android', 'Get it for your computer', 'Your agents run on your PC or Mac, so put Tjommie there too.');
else if (os === 'ios') { delete dl.dataset.dl; dl.href = '#downloads'; label.textContent = 'See the downloads'; alt.hidden = true; note.textContent = 'There’s no iPhone app yet. Open this page on your Windows PC or Mac.'; }
if (os === 'mac') { $('[data-machine]').textContent = 'Mac'; $('[data-plat=windows]').before($('[data-plat=mac]')); }

/* ---- the approval card ---- */
const card = $('#approval'), said = { approve: 'Approved. Forge is on it.', deny: 'Denied. No hard feelings.', always: 'Always allowed, for Forge only.' };
let set = null;
card.addEventListener('click', e => {
  const a = e.target.closest('[data-answer]')?.dataset.answer; if (!a) return;
  if (a === 'again') card.dataset.state = 'waiting';
  else { $('[data-answer-text]').textContent = said[a]; card.dataset.state = a; if (a !== 'deny' && !reduced) { card.classList.add('stamp'); setTimeout(() => card.classList.remove('stamp'), 110); } }
  set?.answer(a); $(a === 'again' ? '[data-answer=approve]' : '[data-answer=again]').focus({ preventScroll: true, focusVisible: e.detail === 0 });
});

/* ---- app tabs ---- */
const tabs = $$('[role=tab]'), shot = $('#shot');
const pick = t => {
  if (t.getAttribute('aria-selected') === 'true') return;
  tabs.forEach(x => { const on = x === t; x.setAttribute('aria-selected', on); x.tabIndex = on ? 0 : -1; });
  shot.setAttribute('aria-labelledby', t.id);
  const img = new Image(1002, 701); img.alt = t.dataset.alt; img.className = 'in'; img.src = `shared/screens/${t.dataset.shot}.png`;
  const token = shot._t = {};
  img.decode().catch(() => {}).then(() => { if (shot._t !== token) return; const old = $$('img', shot); shot.append(img); img.offsetWidth; img.classList.remove('in'); setTimeout(() => old.forEach(o => o.remove()), 260); });
  set?.hop(t.dataset.hop);
};
tabs.forEach((t, i) => {
  t.addEventListener('click', () => pick(t));
  t.addEventListener('keydown', e => { const d = { ArrowDown: 1, ArrowRight: 1, ArrowUp: -1, ArrowLeft: -1 }[e.key]; const n = e.key === 'Home' ? tabs[0] : e.key === 'End' ? tabs.at(-1) : d && tabs[(i + d + tabs.length) % tabs.length]; if (n) { e.preventDefault(); n.focus(); pick(n); } });
});

/* ---- the set ---- */
const canGL = () => { try { const c = document.createElement('canvas').getContext('webgl2'); c?.getExtension('WEBGL_lose_context')?.loseContext(); return !!c; } catch { return false; } };
const fallback = () => { root.classList.remove('gl', 'ready'); set = null; ScrollTrigger?.getAll().forEach(t => t.kill()); };

async function start() {
  if (!root.classList.contains('gl')) return;
  if (!gsap || !ScrollTrigger || !canGL()) return fallback();
  gsap.registerPlugin(ScrollTrigger); ScrollTrigger.config({ ignoreMobileResize: true });
  const stage = $('#stage'), panels = $$('.panel'), pokes = $('.pokes'), slots = Object.fromEntries($$('[data-slot]').map(s => [s.dataset.slot, s]));
  const { createSet } = await import('./set.js');
  set = await createSet({ canvas: $('#set'), slots, pokeLayer: pokes, reduced, small: Math.min(innerWidth, innerHeight) < 600, onReady: () => root.classList.add('ready') });
  set.onLost = fallback;

  // scroll (in screens past the top of the stage) picks the scene, the scene then plays itself out
  const rests = [[.4, 0], [1.14, 1], [1.62, 2], [1.96, 2.36], [2.3, 2.63], [2.74, 3], [99, 4]];
  const cuts = [.4, 1.14, 2.74];
  $$('.roll').forEach(u => [...u.children].forEach((li, i) => li.style.setProperty('--n', i)));
  let vh = innerHeight, on = 0, settled = false, tween = null;
  const relay = $$('[data-labels=hand] li');
  set.onHolder = i => relay.forEach((li, j) => li.classList.toggle('now', i < 0 ? j === 0 : j === i));
  set.onHolder(-1);

  const update = () => {
    const s = Math.max(0, scrollY - stage.offsetTop) / vh, app = slots.app.getBoundingClientRect(), d = slots.dl.getBoundingClientRect();
    let t = rests.find(q => s < q[0])[1];
    if (s >= stage.offsetHeight / vh - 1 || app.top < vh) t = d.top < vh * (innerWidth >= 900 ? .38 : .66) || scrollY + vh > root.scrollHeight - 8 ? 5.9999 : app.top < vh * .72 ? 5 : t;
    set.setTarget(t);
    const n = cuts.filter(c => s >= c).length;
    if (n !== on) { on = n; panels.forEach((p, i) => p.classList.toggle('is-on', i === n)); }
    const playable = n < 2; pokes.classList.toggle('is-on', playable); set.setPokes(playable);
    const want = t > 5.9;
    if (want !== settled && !reduced) { settled = want; tween?.kill(); tween = gsap.to(set, { drop: want ? 1 : 0, duration: want ? 2.7 * (1 - set.drop) : .7 * set.drop, ease: 'none', delay: want ? .35 : 0 }); }
    const near = r => r.bottom > -40 && r.top < vh + 40;
    set.setVisible(stage.getBoundingClientRect().bottom > 0 || near(app) || near(d));
  };
  const label = () => {
    vh = innerHeight; set.resize();
    for (const [k, i] of [['team', 1], ['hand', 2]]) {
      const lis = $$(`[data-labels=${k}] li`), off = $('.pin').getBoundingClientRect().top;
      set.spots(i, lis.map(l => l.dataset.bot)).forEach((p, j) => { lis[j].style.transform = `translate(${p.x.toFixed(1)}px,${(p.y - off + 6).toFixed(1)}px)`; });
    }
    update();
  };
  await Promise.race([document.fonts.ready, new Promise(r => setTimeout(r, 1200))]);
  ScrollTrigger.create({ trigger: document.body, start: 0, end: 'max', onUpdate: update, onRefresh: label });
  let w = innerWidth; addEventListener('resize', () => { if (innerWidth !== w || innerWidth >= 900) { w = innerWidth; label(); } });
  label();
}
start().catch(e => { console.error(e); fallback(); });
