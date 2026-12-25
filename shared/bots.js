// The real Tjommie agent shapes (exact paths from the app). All live in a 40x40 box.
export const BODIES = {
  circle:'M20 2 C29.94 2 38 10.06 38 20 C38 29.94 29.94 38 20 38 C10.06 38 2 29.94 2 20 C2 10.06 10.06 2 20 2 Z',
  blob:'M4 22 C4 12 11.5 6 21 6 C30.5 6 37 12.5 37 21 C37 29.5 30.5 35 21 35 C11 35 4 30.5 4 22 Z',
  square:'M11 4 H29 C32.9 4 36 7.1 36 11 V29 C36 32.9 32.9 36 29 36 H11 C7.1 36 4 32.9 4 29 V11 C4 7.1 7.1 4 11 4 Z',
  pill:'M12 10 H28 C33.5 10 38 14.5 38 20 C38 25.5 33.5 30 28 30 H12 C6.5 30 2 25.5 2 20 C2 14.5 6.5 10 12 10 Z',
  triangle:'M20 4 C21.6 4 22.8 4.8 23.7 6.3 L37 29.8 C38.6 32.6 36.6 35 33.5 35 H6.5 C3.4 35 1.4 32.6 3 29.8 L16.3 6.3 C17.2 4.8 18.4 4 20 4 Z',
  hexagon:'M17 3.2 C18.9 2.1 21.1 2.1 23 3.2 L33.5 9.3 C35.4 10.4 36.5 12.4 36.5 14.6 V25.4 C36.5 27.6 35.4 29.6 33.5 30.7 L23 36.8 C21.1 37.9 18.9 37.9 17 36.8 L6.5 30.7 C4.6 29.6 3.5 27.6 3.5 25.4 V14.6 C3.5 12.4 4.6 10.4 6.5 9.3 Z',
  cloud:'M11 34 C5 34 2 29.5 3.5 25 C2 19 7.5 15 12.5 16.5 C14 10 21 7 26 11 C32 9.5 37 14 35.5 20 C39 23.5 37 32 30.5 34 Z',
  droplet:'M20 3 C20 3 33 16 33 25 C33 32.2 27.2 37 20 37 C12.8 37 7 32.2 7 25 C7 16 20 3 20 3 Z',
  shield:'M20 3 C25.5 3 31 4.6 34.6 6.6 C35.5 7.1 36 8 36 9 V19.5 C36 28.2 29.4 34.4 21.3 37.2 C20.5 37.5 19.5 37.5 18.7 37.2 C10.6 34.4 4 28.2 4 19.5 V9 C4 8 4.5 7.1 5.4 6.6 C9 4.6 14.5 3 20 3 Z',
};
// Two round-capped strokes, width 3. [x1,y1,x2,y2] per eye.
export const EYES = {
  circle:[[17,14,16,20],[24.5,14,23.5,20]], blob:[[18,15,17,21],[25.5,15,24.5,21]],
  square:[[17,14,16,20],[24.5,14,23.5,20]], pill:[[18,15.5,17.3,21.5],[24.5,15.5,23.8,21.5]],
  triangle:[[17.8,20,17.1,26],[23.8,20,23.1,26]], hexagon:[[17,15,16,21],[24.5,15,23.5,21]],
  cloud:[[17.5,19,16.7,25],[24.5,19,23.7,25]], droplet:[[17.5,21,16.8,27],[24,21,23.3,27]],
  shield:[[17,15,16,21],[24.5,15,23.5,21]],
};
export const COLORS = { brown:'#875F3F', red:'#D03D37', orange:'#CE6225', amber:'#E2A72E', green:'#2E944E', teal:'#159187', blue:'#3C75E5', purple:'#8252D7', pink:'#D54888', gray:'#81807E' };
// The team, as in the app's own design files.
export const CREW = [
  { name:'Forge',  shape:'hexagon',  color:'blue',   job:'Writes the code' },
  { name:'Scout',  shape:'blob',     color:'teal',   job:'Does the research' },
  { name:'Quill',  shape:'droplet',  color:'purple', job:'Reviews and writes' },
  { name:'Ledger', shape:'square',   color:'amber',  job:'Keeps the numbers' },
  { name:'Pixel',  shape:'cloud',    color:'pink',   job:'Handles design' },
  { name:'Atlas',  shape:'triangle', color:'green',  job:'Runs the checks' },
  { name:'Nova',   shape:'circle',   color:'gray',   job:'New on the team' },
];
const NS='http://www.w3.org/2000/svg';
const reduced = () => matchMedia('(prefers-reduced-motion: reduce)').matches;

/** makeBot({shape,color|fill,size,label,state}) -> <svg class="bot">. Parts: .bot-body, .bot-look (moves), .bot-lid (blinks).
 *  state: 'idle' | 'working' (narrow eyes scan) | 'waiting' (looks up) | 'asleep' (eyes shut) */
export function makeBot({ shape='circle', color='blue', fill, size=40, label, state='idle', eye='#fff' }={}) {
  const s=document.createElementNS(NS,'svg');
  s.setAttribute('viewBox','0 0 40 40'); s.setAttribute('width',size); s.setAttribute('height',size); s.classList.add('bot'); s.style.overflow='visible';
  if(label){ s.setAttribute('role','img'); s.setAttribute('aria-label',label);} else s.setAttribute('aria-hidden','true');
  const e=EYES[shape], cx=(e[0][0]+e[1][2])/2, cy=(e[0][1]+e[0][3])/2;
  s.innerHTML=`<path class="bot-body" d="${BODIES[shape]}" fill="${fill||COLORS[color]||color}"/><g class="bot-look"><g class="bot-lid" style="transform-origin:${cx}px ${cy}px;transform-box:view-box"><path d="${e.map(a=>`M${a[0]} ${a[1]} L${a[2]} ${a[3]}`).join(' ')}" stroke="${eye}" stroke-width="3" stroke-linecap="round" fill="none"/></g></g>`;
  s._look=s.querySelector('.bot-look'); s._lid=s.querySelector('.bot-lid'); s._look.style.transition='transform 360ms cubic-bezier(.23,1,.32,1)';
  setState(s,state); return s;
}
export function setState(bot,state){
  bot.dataset.state=state; bot._scan?.cancel(); bot._scan=null;
  bot._lid.style.transition='transform 200ms cubic-bezier(.23,1,.32,1)';
  bot._lid.style.transform={working:'scaleY(.6)',asleep:'scaleY(.08)'}[state]||'';
  if(state==='waiting') bot._look.style.transform='translate(0px,-3px)';
  else if(state==='working'&&!reduced()) bot._scan=bot._look.animate([{transform:'translateX(-2.4px)'},{transform:'translateX(2.4px)'},{transform:'translateX(-2.4px)'}],{duration:1800,iterations:Infinity,easing:'cubic-bezier(.37,0,.63,1)'});
  else bot._look.style.transform='';
}
/** Point a bot's eyes at a viewport point. Call at most once per frame. */
export function lookAt(bot,x,y,max=3){
  if(bot.dataset.state==='working'||bot.dataset.state==='asleep') return;
  const r=bot.getBoundingClientRect(), dx=x-(r.left+r.width/2), dy=y-(r.top+r.height/2), d=Math.hypot(dx,dy)||1, k=Math.min(1,d/160)*max;
  bot._look.style.transform=`translate(${dx/d*k}px,${dy/d*k}px)`;
}
/** Gives bots their own blink clocks; stops when offscreen or the tab is hidden. Returns stop(). */
export function bringAlive(bots){
  if(reduced()) return ()=>{};
  const timers=new Map(), vis=new Set();
  const blink=b=>{ if(b.dataset.state!=='asleep'){ const o=b.dataset.state==='working'?'scaleY(.6)':'scaleY(1)'; b._lid.animate([{transform:o},{transform:'scaleY(.08)',offset:.39},{transform:o}],{duration:180,easing:'ease-out',iterations:Math.random()<.2?2:1}); } arm(b); };
  const arm=b=>{ clearTimeout(timers.get(b)); if(vis.has(b)&&!document.hidden) timers.set(b,setTimeout(()=>blink(b),2600+Math.random()*3800)); };
  const io=new IntersectionObserver(es=>es.forEach(e=>{ const b=e.target; if(e.isIntersecting){vis.add(b);b._scan?.play();arm(b);} else {vis.delete(b);b._scan?.pause();clearTimeout(timers.get(b));} }));
  bots.forEach(b=>io.observe(b)); const onv=()=>bots.forEach(arm); document.addEventListener('visibilitychange',onv);
  return ()=>{ io.disconnect(); timers.forEach(clearTimeout); document.removeEventListener('visibilitychange',onv); };
}
