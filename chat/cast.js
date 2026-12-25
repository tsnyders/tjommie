// The cast: one body per agent for the whole page. Scenes only offer places to stand; each agent springs
// from wherever it is now to its place in the next scene, so a change of mind mid-flight just bends the path.
import { BODIES, EYES, COLORS, CREW, makeBot, setState } from '../shared/bots.js';

const SIZE = 160;
const clamp = (v, a, b) => Math.min(b, Math.max(a, v));

/** Where an element rests inside `root`, ignoring transforms that are still playing. */
export function rest(el, root) {
  let x = 0, y = 0, n = el;
  while (n && n !== root) { x += n.offsetLeft; y += n.offsetTop; const p = n.offsetParent; if (p && p !== root) { x += p.clientLeft; y += p.clientTop; } n = p; }
  return { x, y, w: el.offsetWidth, h: el.offsetHeight };
}

export class Cast {
  constructor(root, layer) {
    this.root = root; this.layer = layer; this.actors = new Map(); this.raf = 0; this.last = 0; this.extra = null;
    CREW.forEach(c => this.add(c.name, c.shape, c.color));
  }
  add(id, shape, color) {
    const el = document.createElement('div'), inner = document.createElement('div');
    el.className = 'actor'; inner.className = 'actor-in'; el.style.opacity = '0';
    const bot = makeBot({ shape, color, size: SIZE });
    inner.append(bot); el.append(inner); this.layer.append(el);
    const a = { id, shape, color, el, inner, bot, x: 0, y: 0, s: 40, vx: 0, vy: 0, vs: 0, tx: 0, ty: 0, ts: 40, hold: 0, tilt: 0, shown: false, placed: false, moving: false, gx: 0, gy: 0 };
    this.actors.set(id, a); return a;
  }
  get(id) { return this.actors.get(id); }

  /** place: {x,y,size,z,show} in window coordinates (centre). */
  send(id, place, { snap = false, delay = 0 } = {}) {
    const a = this.get(id); if (!a) return;
    if (!place) { a.shown = false; a.el.style.opacity = '0'; return; }
    a.next = place;
    if (snap || !a.placed) {
      Object.assign(a, { x: place.x, y: place.y, s: place.size, tx: place.x, ty: place.y, ts: place.size, vx: 0, vy: 0, vs: 0, hold: 0, moving: false, placed: true });
      a.el.style.zIndex = place.z; a.shown = true; a.el.style.opacity = '1'; this.paint(a); return;
    }
    if (!a.shown) { a.x = place.x; a.y = place.y + 10; a.s = place.size; a.vx = a.vy = a.vs = 0; a.shown = true; a.el.style.opacity = '1'; }
    a.hold = performance.now() + delay; a.moving = true; a.el.style.willChange = 'transform';
    this.wake();
  }
  wake() { if (!this.raf && !document.hidden) { this.last = performance.now(); this.raf = requestAnimationFrame(t => this.tick(t)); } }
  tick(now) {
    this.raf = 0; const dt = clamp((now - this.last) / 1000, 0, .032); this.last = now; let busy = false;
    for (const a of this.actors.values()) {
      if (!a.moving) continue; busy = true;
      if (now >= a.hold && a.next) { a.tx = a.next.x; a.ty = a.next.y; a.ts = a.next.size; a.el.style.zIndex = a.next.z; a.next = null; }
      // two springs with slightly different pull: the path bows instead of running on rails
      const n = 4, h = dt / n;
      for (let i = 0; i < n; i++) {
        a.vx += (-150 * (a.x - a.tx) - 21 * a.vx) * h; a.x += a.vx * h;
        a.vy += (-205 * (a.y - a.ty) - 24 * a.vy) * h; a.y += a.vy * h;
        a.vs += (-190 * (a.s - a.ts) - 24 * a.vs) * h; a.s += a.vs * h;
      }
      a.tilt += (clamp(a.vx * .011, -16, 16) - a.tilt) * Math.min(1, dt * 14);
      if (!a.next && Math.abs(a.x - a.tx) < .15 && Math.abs(a.y - a.ty) < .15 && Math.abs(a.s - a.ts) < .1 && Math.hypot(a.vx, a.vy) < 4 && Math.abs(a.tilt) < .1) {
        a.x = a.tx; a.y = a.ty; a.s = a.ts; a.vx = a.vy = a.vs = a.tilt = 0; a.moving = false; a.el.style.willChange = '';
      }
      this.paint(a);
    }
    if (busy) this.raf = requestAnimationFrame(t => this.tick(t));
  }
  paint(a) { a.el.style.transform = `translate(${a.x.toFixed(2)}px,${a.y.toFixed(2)}px) rotate(${a.tilt.toFixed(2)}deg) scale(${(a.s / SIZE).toFixed(4)})`; }

  state(id, s) { const a = this.get(id); if (a && a.bot.dataset.state !== s) { setState(a.bot, s); a.gx = a.gy = 0; } }
  /** Eyes toward a point in window coordinates. */
  look(a, x, y, max = 3) {
    if (!a.shown || a.bot.dataset.state === 'working' || a.bot.dataset.state === 'asleep') return;
    const dx = x - a.x, dy = y - a.y, d = Math.hypot(dx, dy) || 1, k = Math.min(1, d / 160) * max, gx = dx / d * k, gy = dy / d * k;
    if (Math.abs(gx - a.gx) + Math.abs(gy - a.gy) < .12) return;
    a.gx = gx; a.gy = gy; a.bot._look.style.transform = `translate(${gx.toFixed(2)}px,${gy.toFixed(2)}px)`;
  }
  lookAll(x, y) { for (const a of this.actors.values()) this.look(a, x, y); }
  hop(id, power = 1) {
    const a = this.get(id); if (!a || !a.shown) return; a._hop?.cancel();
    a._hop = a.inner.animate([
      { transform: 'none', easing: 'cubic-bezier(.23,1,.32,1)' },
      { transform: `scale(${1 + .08 * power},${1 - .11 * power})`, offset: .16, easing: 'cubic-bezier(.23,1,.32,1)' },
      { transform: `translateY(${-20 * power}%) scale(${1 - .04 * power},${1 + .06 * power})`, offset: .46, easing: 'cubic-bezier(.45,0,.55,1)' },
      { transform: `scale(${1 + .06 * power},${1 - .08 * power})`, offset: .76, easing: 'cubic-bezier(.23,1,.32,1)' },
      { transform: 'none' }], { duration: 620 });
  }
  /** Two bodies meet: a lean in, a touch, and back. dir is +1 (right) or -1. */
  nudge(id, dir) {
    const a = this.get(id); if (!a) return; a._hop?.cancel();
    a._hop = a.inner.animate([{ transform: 'none' }, { transform: `translateX(${dir * 15}%) rotate(${dir * 7}deg) scale(.96,1.03)`, offset: .38, easing: 'cubic-bezier(.45,0,.15,1)' }, { transform: `translateX(${dir * -3}%) rotate(${dir * -2}deg)`, offset: .72 }, { transform: 'none' }], { duration: 640, easing: 'cubic-bezier(.23,1,.32,1)' });
  }
  blinkAll() { for (const a of this.actors.values()) if (a.shown && a.bot.dataset.state !== 'asleep') a.bot._lid.animate([{ transform: 'scaleY(1)' }, { transform: 'scaleY(.08)', offset: .3 }, { transform: 'scaleY(.08)', offset: .5 }, { transform: 'scaleY(1)' }], { duration: 460, easing: 'cubic-bezier(.23,1,.32,1)' }); }

  /** Change a body in place: the outline morphs, the eyes slide to their new spot. */
  reshape(id, shape, color, animate) {
    const a = this.get(id), body = a.bot.querySelector('.bot-body'), eyes = a.bot._lid.querySelector('path');
    const e = EYES[shape], d = e.map(p => `M${p[0]} ${p[1]} L${p[2]} ${p[3]}`).join(' ');
    const g = window.gsap;
    if (animate && g && window.MorphSVGPlugin) {
      if (shape !== a.shape) { g.to(body, { morphSVG: { shape: BODIES[shape], shapeIndex: 0 }, duration: .52, ease: 'power3.out', overwrite: 'auto' }); g.to(eyes, { attr: { d }, duration: .42, ease: 'power3.out', overwrite: 'auto' }); }
    } else { body.setAttribute('d', BODIES[shape]); eyes.setAttribute('d', d); }
    body.style.transition = 'fill .28s cubic-bezier(.23,1,.32,1)'; body.style.fill = COLORS[color];
    a.bot._lid.style.transformOrigin = `${(e[0][0] + e[1][2]) / 2}px ${(e[0][1] + e[0][3]) / 2}px`;
    a.shape = shape; a.color = color;
  }
}

/** An agent's outline as an absolute path, scaled by k around (cx, cy). Every scale has the same commands, so CSS can tween it. */
export function outline(shape, cx, cy, k) {
  const t = BODIES[shape].match(/[MCLHVZ]|-?[\d.]+/g); let out = '', x = 0, y = 0, c = '', i = 0;
  const X = v => ((v - 20) * k + cx).toFixed(1), Y = v => ((v - 20) * k + cy).toFixed(1), num = () => +t[i++];
  while (i < t.length) {
    if (/[A-Z]/.test(t[i])) c = t[i++];
    if (c === 'Z') { out += 'Z'; continue; }
    if (c === 'M' || c === 'L') { x = num(); y = num(); out += `${c}${X(x)} ${Y(y)} `; }
    else if (c === 'H') { x = num(); out += `L${X(x)} ${Y(y)} `; }
    else if (c === 'V') { y = num(); out += `L${X(x)} ${Y(y)} `; }
    else { const p = [num(), num(), num(), num()]; x = num(); y = num(); out += `C${X(p[0])} ${Y(p[1])} ${X(p[2])} ${Y(p[3])} ${X(x)} ${Y(y)} `; }
  }
  return out;
}
