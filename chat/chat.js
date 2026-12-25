// The chat. Every line here is written by hand and says so on screen; nothing pretends to be a live model.
import { release } from '../shared/downloads.js';

const CALM = 'linear(0, 0.022, 0.0759, 0.1479, 0.2286, 0.3115, 0.3923, 0.4687, 0.5389, 0.6025, 0.6592, 0.7092, 0.753, 0.7909, 0.8236, 0.8516, 0.8755, 0.8958, 0.913, 0.9274, 0.9396, 0.9499, 0.9584, 0.9656, 0.9715, 0.9765, 0.9806, 0.984, 0.9868, 0.9892, 0.9911, 0.9927, 0.994, 0.9951, 0.996, 0.9967, 0.9973, 0.9978, 0.9982, 0.9985, 1)';
const PLAY = 'linear(0, 0.0275, 0.0973, 0.1935, 0.3033, 0.417, 0.5275, 0.6301, 0.7217, 0.8009, 0.8671, 0.9207, 0.9628, 0.9943, 1.017, 1.032, 1.041, 1.0452, 1.0459, 1.0439, 1.0403, 1.0356, 1.0305, 1.0253, 1.0203, 1.0157, 1.0116, 1.0082, 1.0053, 1.003, 1.0012, 0.9999, 0.999, 0.9984, 0.998, 0.9979, 0.9979, 0.998, 0.9982, 0.9984, 1)';
const OUT = 'cubic-bezier(.23,1,.32,1)';
export const EASE = { CALM, PLAY, OUT };
const $ = (s, r = document) => r.querySelector(s);
export const icon = (n, c = '') => `<svg class="i ${c}" aria-hidden="true"><use href="#i-${n}"/></svg>`;
export const face = n => `<svg class="bot" viewBox="0 0 40 40" aria-hidden="true"><use href="#b-${n}"/></svg>`;

export const PLATFORM = {
  windows: { file: 'windows', label: 'Download for Windows', machine: 'This PC', found: 'Windows', title: 'Forge wants to install Tjommie on this PC', note: 'Approve starts the real download.', fine: 'Windows 11.' },
  mac: { file: 'mac', label: 'Download for Mac', machine: 'This Mac', found: 'a Mac', title: 'Forge wants to install Tjommie on this Mac', note: 'Approve starts the real download.', fine: 'Apple silicon, macOS 15 or later.' },
  android: { file: 'android', label: 'Download for Android', machine: 'This phone', found: 'Android', title: 'Forge wants to put Tjommie on this phone', note: 'Your agents run on your PC or Mac, so put it there too.', fine: 'Connects to your PC or Mac.' },
  ios: { file: null, label: 'See the downloads', machine: 'This phone', found: 'an Apple phone', title: 'Forge wants to get this link to your computer', note: 'There is no iPhone app. Approve copies this page’s link so you can open it on your PC or Mac.', fine: 'For Windows, Mac and Android.' },
  other: { file: 'windows', label: 'Download for Windows', machine: 'This machine', found: 'not Windows', title: 'Forge wants to install Tjommie on your Windows PC', note: 'Approve starts the Windows download. There is one for Mac further down.', fine: 'Windows 11.' },
};

const GREET = {
  Scout: 'Scout here. I do the reading so you don’t have to. Ask me what you need to get going.',
  Quill: 'Quill. I review what the others write. Nicely, mostly.',
  Ledger: 'Ledger. I count things. Ask me what this costs, I dare you.',
  Pixel: 'Hey, Pixel. I do the looks. And yes, I am a cloud.',
  Atlas: 'Atlas. I run the checks before anybody says done.',
  Nova: 'Nova. New here. I know roughly as much as you do.',
  you: 'You made me about a minute ago. So far, so good.',
};
const QA = [
  { q: 'What are you?', who: 'Forge', re: /what (are|is) (you|tjommie|this)|who are you|about/i, a: 'An agent in Tjommie, a free app for agents that run on your own computer. We chat, do real work, talk to each other and run routines. I’m only a demo, though. In the app you make your own.' },
  { q: 'Do I get you lot?', who: 'Pixel', re: /you lot|come with|\bdemo\b|\breal\b|fake|(my|your) own agent|(make|create|build) (an?|my|your)/i, a: 'No, we’re demo agents. You make your own: any name, colour, shape and job, on whichever AI you like. Scroll down and try one.' },
  { q: 'Is it free?', who: 'Ledger', re: /free|cost|price|pay|money|licen[cs]e|open.?source/i, a: 'Free, and open source under Apache-2.0. You bring your own AI account, and whatever that costs is between you and them.' },
  { q: 'Does it work on Mac?', who: 'Scout', re: /\bmac|macos|apple|laptop/i, a: 'Yes, and it runs your agents by itself. No Windows PC needed. You want Apple silicon and macOS 15 or later. Saved logins, project reviews and dictation are still Windows only.' },
  { q: 'Will you break my computer?', who: 'Atlas', re: /break|safe|secur|trust|danger|risk|delete|virus|harm|ask first|permission/i, a: 'Not without asking. On Always ask, every change comes to you first as a card with the exact command. You can also give an agent its own folder, or go Full auto. Maybe don’t start with Full auto.' },
  { q: 'What do I need?', who: 'Scout', re: /need|require|claude|codex|opencode|antigravity|openrouter|gemini|account|sign.?in|model|\bai\b/i, a: 'A Windows 11 PC or a Mac with Apple silicon, and an account with Claude, Codex, OpenCode, Antigravity or OpenRouter. One is enough.' },
  { q: 'Do you see my passwords?', who: 'Quill', re: /password|login|privacy|private|data/i, a: 'No. On Windows, saved logins get filled into the page for the agent, and the password never shows up in a chat.' },
  { q: 'What does Tjommie mean?', who: 'Nova', re: /mean|name|pronounce|afrikaans|slang|tjommie\?/i, a: 'It’s South African slang for a mate, a buddy. Say it like “chommie”.' },
  { q: 'Can I connect my computers?', who: 'Atlas', re: /relay|connect|pair|sync|away|remote|wi-?fi|both|another (pc|computer|mac)/i, a: 'Any mix. PC to Mac, Mac to PC, phone to either. Pair them with a code. On the same Wi-Fi they talk directly. Away from home they use a relay that can’t read your messages, and you can host your own.' },
  { q: 'And on my phone?', who: 'Pixel', re: /phone|android|iphone|ios|mobile/i, a: 'There’s an Android app. It connects to the agents on your PC or Mac, so you can approve things from the couch. No iPhone app yet.' },
  { who: 'Forge', re: /room|each other|team|together|project|git|repo/i, a: 'We hand each other work in rooms, and you can read every exchange. A project puts a team on one Git repo, with each task in its own worktree. Scroll down, it’s all there.' },
  { who: 'Quill', re: /routine|schedule|every (day|morning)|cron|remind/i, a: 'That’s a routine. You write a prompt, pick days and a time, and an agent runs it on schedule.' },
  { who: 'Scout', re: /browser|website|internet|web/i, a: 'Each agent can have its own browser. On a Mac it uses the Chrome you already have. You see the same tabs, and you can take control whenever you like.' },
  { who: 'Atlas', re: /linux|ubuntu|windows 10/i, a: 'Agents run on Windows 11, or on a Mac with Apple silicon. The code is open, if you’re the curious type.' },
  { who: 'Forge', re: /^(hi|hey|hello|howzit|yo|sup|good (morning|evening)|hallo|aweh)\b/i, a: 'Howzit. Ask me something, or press Approve and we can do this properly.' },
  { who: 'Forge', re: /thank|dankie|cool|nice|love|lekker/i, a: 'Lekker. Any time.' },
];
const WANT = /install|download|approve|get it|yes|ask (me )?again|changed my mind|do it/i;

export function createChat({ cast, reduced, os, onState, attend, hop, who, toast, onApprove }) {
  const P = PLATFORM[os] || PLATFORM.other;
  const thread = $('#thread'), inner = $('#inner'), field = $('#field'), send = $('#send'), form = $('#composer'), hint = $('#hint'), live = $('#live'), chips = $('#chips');
  let run = 0, talker = 'Forge', stick = true, glideAnim = null, card = null, approved = false, denied = false, used = new Set(), instant = false;
  const cut = Symbol('cut');
  const wait = (ms, my) => new Promise((ok, no) => setTimeout(() => my === run ? ok() : no(cut), reduced ? 0 : ms));
  const guard = p => p.catch(e => { if (e !== cut) throw e; });
  const file = () => P.file ? decodeURIComponent(release.files[P.file].url.split('/').pop()) : location.host + location.pathname;
  const name = n => who(n);
  const mini = n => { const s = document.createElement('span'); s.className = 'mini'; s.append(typeof (n = name(n)).mini === 'string' ? document.createRange().createContextualFragment(n.mini) : n.mini); return s; };

  thread.addEventListener('scroll', () => { if (!glideAnim || glideAnim.playState !== 'running') stick = thread.scrollHeight - thread.scrollTop - thread.clientHeight < 48; }, { passive: true });

  new ResizeObserver(() => { if (stick) thread.scrollTop = thread.scrollHeight; }).observe(thread);
  // The thread hangs from its bottom edge: when it grows, everything already said glides up to make room.
  function mutate(fn) {
    const h = inner.offsetHeight, r = fn(), d = inner.offsetHeight - h;
    if (!stick) return r;
    const cur = new DOMMatrixReadOnly(getComputedStyle(inner).transform).m42 || 0;
    glideAnim?.cancel(); thread.scrollTop = thread.scrollHeight;
    if (d && !reduced && !instant) { glideAnim = inner.animate([{ transform: `translateY(${cur + d}px)` }, { transform: 'none' }], { duration: 560, easing: CALM }); glideAnim.onfinish = () => { thread.scrollTop = thread.scrollHeight; }; }
    return r;
  }
  const put = el => mutate(() => { card ? inner.insertBefore(el, card) : inner.append(el); return el; });
  const fade = (el, ms = 280, delay = 0) => { if (!reduced) el.animate([{ opacity: 0 }, { opacity: 1 }], { duration: ms, delay, easing: OUT, fill: 'backwards' }); };
  const settle = () => inner.querySelectorAll('.msg').forEach(m => m.classList.add('settled'));

  function say(n, text, { via } = {}) {
    const w = name(n), el = document.createElement('div'); el.className = 'msg';
    const meta = document.createElement('div'); meta.className = 'meta'; meta.append(mini(n));
    const nm = document.createElement('span'); nm.className = 'who'; nm.textContent = w.name; meta.append(nm);
    if (via) { const v = document.createElement('span'); v.textContent = via; meta.append(v); }
    const p = document.createElement('p'); p.className = 'prose';
    const words = text.split(' ');
    words.forEach((t, i) => { const s = document.createElement('span'); s.className = 'word'; s.style.setProperty('--w', i); s.textContent = t; p.append(s, i < words.length - 1 ? ' ' : ''); });
    el.append(meta, p); put(el); fade(meta); hop(n, .7);
    const l = document.createElement('p'); l.textContent = `${w.name}: ${text}`; live.append(l); while (live.children.length > 6) live.firstChild.remove();
    return words.length * 30 + 120;
  }
  function tool(ic, verb, obj, wrap) {
    const el = document.createElement('div'); el.className = 'tool';
    el.innerHTML = `${icon(ic)}<span>${verb}</span><span class="obj truncate"></span><span class="res">${icon('loader-circle', 'i-spin')}</span>`;
    $('.obj', el).textContent = obj; mutate(() => wrap.append(el)); fade(el);
    return res => { const r = $('.res', el); r.innerHTML = `${res ? `<span>${res}</span>` : ''}${icon('check')}`; draw($('svg', r)); };
  }
  function draw(svg, delay = 0) { if (reduced || !svg) return; svg.animate([{ strokeDasharray: '26', strokeDashoffset: '26' }, { strokeDasharray: '26', strokeDashoffset: '0' }], { duration: 280, delay, easing: OUT, fill: 'backwards' }); }
  function toolbox() { const w = document.createElement('div'); w.className = 'tools'; return card ? inner.insertBefore(w, card) : (inner.append(w), w); }

  const PILL = { waiting: '<span class="pill pill-needs"><span class="dot"></span>Needs you</span>', working: '<span class="pill pill-working">Working</span>', idle: '<span class="pill pill-idle">Idle</span>' };
  let state = '';
  function setState(s) {
    if (s === state) return; state = s;
    const el = $('#chat-state'); el.innerHTML = PILL[s]; fade(el.firstChild, 200);
    hint.hidden = s !== 'waiting'; onState(talker, s);
  }

  /* ---------- the approval card ---------- */
  function present() {
    if (card) return;
    const el = document.createElement('div'); el.className = 'approval'; el.id = 'approval';
    el.innerHTML = `<div class="row g12"><h3 class="title grow"></h3><span class="autonomy">Autonomy: Ask</span></div><div class="ask-row"><div class="cmd">${icon(P.file ? 'download' : 'copy')}<span class="truncate" data-file></span></div><div class="actions"><button class="link" type="button" data-deny>Deny</button><a class="btn btn-primary" data-approve>Approve</a></div></div><p class="ap-note"></p>`;
    $('.title', el).textContent = P.title; $('.ap-note', el).textContent = P.note; $('[data-file]', el).textContent = file();
    const a = $('[data-approve]', el);
    if (P.file) { a.dataset.dl = P.file; a.href = release.files[P.file].url; } else { a.href = location.href; a.setAttribute('role', 'button'); }
    mutate(() => inner.append(el)); card = el; bind(el);
    if (!reduced) el.animate([{ transform: 'translateY(16px)', opacity: 0 }, { opacity: 1, offset: .3 }, { transform: 'none', opacity: 1 }], { duration: 510, easing: PLAY });
    const l = document.createElement('p'); l.textContent = `${P.title}. File: ${file()}. ${P.note} Approve or Deny.`; live.append(l);
    setState('waiting');
    requestAnimationFrame(() => { const r = el.getBoundingClientRect(); attend(r.left + r.width * .8, r.top + r.height / 2, 1600); });
  }
  function bind(el) {
    $('[data-approve]', el).addEventListener('click', e => { if (!P.file) { e.preventDefault(); navigator.clipboard?.writeText(location.href).catch(() => {}); } resolve(true, e); });
    $('[data-deny]', el).addEventListener('click', e => resolve(false, e));
  }
  function record(ok) { const d = document.createElement('div'); d.className = 'record'; d.innerHTML = `<span class="answered">${icon(ok ? 'check' : 'x')}<span class="truncate"></span></span>`; $('.truncate', d).textContent = `${ok ? 'Approved' : 'Denied'}: ${file()}`; return d; }

  // Approve: the card presses down, its edge flashes ochre and cools to ink, then it closes into a one-line record.
  function stamp(el, ok) {
    const rec = record(ok), check = $('svg', rec);
    card = null;
    if (reduced || instant) { el.replaceWith(rec); return 0; }
    const beat = ok ? 300 : 0;
    if (ok) {
      const ring = document.createElement('span'), ink = document.createElement('span'); ring.className = 'ring'; ink.className = 'ring ink'; el.append(ring, ink);
      el.animate([{ transform: 'none' }, { transform: 'translateY(5px) scale(.985)', offset: .16, easing: PLAY }, { transform: 'none' }], { duration: 520, easing: OUT });
      ring.animate([{ opacity: 0 }, { opacity: 1, offset: .2 }, { opacity: 1, offset: .55 }, { opacity: 0 }], { duration: 300, easing: 'linear' });
      ink.animate([{ opacity: 0 }, { opacity: 0, offset: .36 }, { opacity: .9, offset: .7 }, { opacity: 0 }], { duration: 440, easing: 'linear' });
    }
    setTimeout(() => {
      if (!el.isConnected) return;
      const h = el.offsetHeight, w = el.offsetWidth;
      mutate(() => { el.replaceWith(rec); });
      const pill = $('.answered', rec), pw = pill.offsetWidth, ph = pill.offsetHeight;
      // the old surface stays on top for a moment and its edges close in to the record's outline
      rec.style.position = 'relative'; el.classList.add('ghostcard'); el.style.top = '0'; el.inert = true; el.removeAttribute('id'); el.setAttribute('aria-hidden', 'true'); rec.append(el);
      [...el.children].forEach(k => k.classList.contains('ring') || k.animate([{ opacity: 1 }, { opacity: 0 }], { duration: 140, fill: 'forwards' }));
      const a = el.animate([{ clipPath: 'inset(0px 0px 0px 0px round 20px)' }, { clipPath: `inset(0px ${w - pw}px ${h - ph}px 0px round ${ph / 2}px)` }], { duration: 560, easing: CALM, fill: 'forwards' });
      el.animate([{ opacity: 1 }, { opacity: 1, offset: .3 }, { opacity: 0, offset: .66 }, { opacity: 0 }], { duration: 560, fill: 'forwards' });
      pill.animate([{ opacity: 0 }, { opacity: 0, offset: .28 }, { opacity: 1 }], { duration: 420 });
      draw(check, 260); a.finished.then(() => { el.remove(); rec.style.position = ''; }).catch(() => {});
    }, beat);
    return beat + 420;
  }
  function resolve(ok, e) {
    const el = card; if (!el) return;
    instant = !!e && e.detail === 0 && e.isTrusted; settle();
    const my = ++run, d = stamp(el, ok), was = instant; instant = false;
    if (was) thread.focus({ preventScroll: true });
    if (!ok) {
      denied = true; setState('idle');
      guard((async () => {
        await wait(d + 320, my);
        const t = say('Forge', 'Fair enough. That’s how it works in the app too: you say no, and I don’t. I’ll be over here, not installing anything.');
        await wait(t, my); refill();
      })());
      return;
    }
    approved = true; denied = false; onApprove(P); setState('working');
    guard((async () => {
      await wait(d + 200, my);
      const w = toolbox(), done = P.file ? tool('download', 'Sent', file(), w) : tool('copy', 'Copied', 'the link', w);
      await wait(700, my); done(P.file ? 'to your browser' : 'open it on your computer'); 
      await wait(260, my);
      const next = { windows: 'Lekker. Windows may say “unknown publisher” the first time you open it. Choose More info, then Run anyway. See you on the inside.', mac: 'Lekker. macOS blocks it the first time. Go to System Settings, Privacy & Security, then Open Anyway. See you on the inside.', android: 'Lekker. Android will ask you to allow installs from outside the Play Store. Then pair it with Tjommie on your PC or Mac, because that’s where the agents live.' };
      const t = say('Forge', os === 'other' ? next.windows : next[P.file] || 'Lekker. Open that link on your PC or Mac and I’ll be there.');
      await wait(t, my); setState('idle');
    })());
  }

  /* ---------- scripts ---------- */
  function clear() { glideAnim?.cancel(); inner.replaceChildren(); card = null; stick = true; }
  async function forge(my) {
    setState('working'); await wait(260, my);
    let t = say('Forge', 'Howzit. I’m Forge, a demo agent from an app called Tjommie. That’s South African for mate. In the app you make your own. Let me see what fits your machine.');
    await wait(t - 180, my);
    const w = toolbox(); let done = tool('monitor', 'Checked', 'your machine', w); await wait(340, my); done(P.found);
    await wait(90, my); done = tool('search', 'Found', file(), w); await wait(400, my); done(P.file ? release.files[P.file].size : 'this page');
    await wait(90, my); done = tool('file-text', 'Read', 'the price tag', w); await wait(340, my); done('free');
    await wait(260, my); present();
  }
  function open(n, { quiet } = {}) {
    const my = ++run; talker = n; denied = false; used = new Set(); clear(); state = '';
    const w = name(n); $('#chat-name').textContent = w.name; $('#in-job').textContent = w.job || 'Whatever you say'; field.placeholder = `Message ${w.name}`; thread.setAttribute('aria-label', `Chat with ${w.name}`); refill();
    if (n === 'Forge' && !approved) return guard(forge(my));
    setState('idle'); guard((async () => { await wait(quiet ? 60 : 420, my); say(n, n === 'Forge' ? 'Back again. Tjommie should be in your downloads by now.' : GREET[n]); })());
  }
  function answer(text, from, e) {
    settle(); const pending = !!card, my = ++run; instant = !!e?.key;
    const you = document.createElement('div'); you.className = 'you'; you.innerHTML = '<div class="meta"><span class="who">You</span></div><p class="bubble"></p>';
    const bub = $('.bubble', you); bub.textContent = text; stick = true; put(you);
    if (from && !reduced && !instant) { const b = bub.getBoundingClientRect(), cur = new DOMMatrixReadOnly(getComputedStyle(inner).transform).m42 || 0; bub.animate([{ transform: `translate(${from.left - b.left}px,${from.top - b.top}px)` }, { transform: 'none' }], { duration: 560, easing: CALM }); fade(you.firstChild, 280, 200); }
    instant = false;
    const want = WANT.test(text), hit = QA.find(x => x.q === text) || (!want && QA.find(x => x.re.test(text)));
    guard((async () => {
      const w = hit ? hit.who : talker === 'you' ? 'you' : talker; if (!pending) setState('working'); cast.state(w, 'working');
      await wait(620, my); if (!pending) setState('idle'); cast.state(w, w === talker && pending ? 'waiting' : 'idle');
      if (!hit && want) { if (approved && !pending) { say(talker, 'Already on its way. If it didn’t start, the Download button does the same thing.'); return; } say(talker, pending ? 'Card’s right there. Your call.' : 'Good choice. Here it is again.'); if (!pending) { await wait(500, my); denied = false; present(); refill(); } return; }
      const t = say(w, hit ? hit.a : 'I only know a handful of lines. I’m a script on a website, and the real one is in the app. Try one of the questions below.', { via: hit && w !== talker ? 'jumping in' : '' });
      if (hit && w !== talker) hop(w, 1);
      await wait(t, my); if (!card && !approved && !denied && talker === 'Forge') present();
    })());
  }

  /* ---------- suggestions and composer ---------- */
  function refill() {
    const qs = QA.filter(x => x.q && !used.has(x.q)).map(x => x.q).slice(0, 4); if (denied && !approved && !card) qs.unshift('Ask me again');
    chips.replaceChildren(...qs.map(q => { const b = document.createElement('button'); b.type = 'button'; b.className = 'chip'; b.textContent = q; b.addEventListener('click', e => { if (q !== 'Ask me again') used.add(q); const r = b.getBoundingClientRect(), i = [...chips.children].indexOf(b); answer(q, { left: r.left + 14 - 16, top: r.top - 2 }, e.detail === 0 ? { key: 1 } : null); refill(); if (e.detail === 0) chips.children[Math.min(i, chips.children.length - 1)]?.focus(); }); return b; }));
    chips.scrollLeft = 0;
  }
  let had = false;
  const refresh = () => { const has = !!field.value.trim(); send.classList.toggle('send-off', !has); send.setAttribute('aria-disabled', String(!has)); if (has && !had && !reduced) send.animate([{ transform: 'scale(.82)' }, { transform: 'none' }], { duration: 360, easing: PLAY }); had = has; };
  field.addEventListener('input', () => { refresh(); const r = field.getBoundingClientRect(); attend(r.left + 40 + field.value.length * 6, r.top + 10, 1200); });
  field.addEventListener('keydown', e => { if (e.key === 'Enter' && !e.shiftKey && !e.isComposing) { e.preventDefault(); submit(e); } });
  form.addEventListener('submit', e => { e.preventDefault(); submit(null); });
  function submit(e) { const t = field.value.trim(); if (!t) { field.focus(); return; } const r = field.getBoundingClientRect(); field.value = ''; refresh(); answer(t, { left: r.left - 10, top: r.top }, e); }
  $('#replay').addEventListener('click', () => { approved = false; open(talker); });

  return {
    P, open, refill, get talker() { return talker; }, get state() { return state; }, file,
    adopt() { card = $('#approval'); if (card) { $('.title', card).textContent = P.title; $('.ap-note', card).textContent = P.note; bind(card); const f = $('[data-found]'), z = $('[data-found-size]'); if (f) f.textContent = P.found; if (z) { if (P.file) { z.dataset.size = P.file; z.textContent = release.files[P.file].size; } else { delete z.dataset.size; z.textContent = 'this page'; } } } state = 'waiting'; refill(); },
    /** a download started from any other button settles the card too */
    settleFromOutside() { if (card) { settle(); const my = ++run; stamp(card, true); setState('idle'); approved = true; } },
    refreshFile() { document.querySelectorAll('#inner [data-file]').forEach(n => { n.textContent = file(); }); const a = $('[data-approve]'); if (a && P.file) a.href = release.files[P.file].url; },
  };
}
