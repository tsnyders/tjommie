import { makeBot, setState, lookAt, bringAlive, COLORS } from '../shared/bots.js';
import { initDownloads, detectOS, release } from '../shared/downloads.js';
import { Route } from './route.js';
import { JOBS, customJob } from './jobs.js';

const $=(s,r=document)=>r.querySelector(s), $$=(s,r=document)=>[...r.querySelectorAll(s)];
const NS='http://www.w3.org/2000/svg', INK='#191A1C';
const still=matchMedia('(prefers-reduced-motion: reduce)').matches;
const clamp=(v,a,b)=>v<a?a:v>b?b:v;
const root=document.documentElement; root.classList.add('js'); if(still) root.classList.add('no-sim');
gsap.registerPlugin(ScrollTrigger,MotionPathPlugin,CustomEase);
const OUT=CustomEase.create('out','.23,1,.32,1'), MOVE=CustomEase.create('move','.45,0,.15,1');

/* ---------- downloads: lead with the visitor's own platform ---------- */
const OS=detectOS();
if(OS==='ios'){ const a=$('#main-dl'); delete a.dataset.dl; a.href='#downloads'; $('#main-dl-text').textContent='See the downloads'; a.nextElementSibling.hidden=true; $('#main-dl-note').textContent='There is no iPhone app yet. Open this page on your Windows PC or Mac.'; }
if(OS==='mac'||OS==='android'){
  const n=OS==='mac'?'Mac':'Android', a=$('#main-dl');
  a.dataset.dl=OS; $('#main-dl-text').textContent=`Download for ${n}`;
  a.nextElementSibling.textContent=OS==='mac'?'Windows and Android too':'Get it for your computer';
  $('#main-dl-note').innerHTML=`<span data-size="${OS}">${release.files[OS].size}</span>. ${OS==='mac'?'Apple silicon, macOS 15 or later. Tjommie is South African for a mate.':'Your agents run on your PC or Mac, so put Tjommie there too.'}`;
}
initDownloads();

/* ---------- characters ---------- */
// Lowest point and half width of each body, in its 40 unit box: where it stands, and where a capsule touches it.
const FOOT={blob:35,hexagon:37.6,triangle:35,droplet:37}, HALF={blob:15,hexagon:15.5,triangle:16.5,droplet:12.5};
const TEAM={Scout:['blob','teal'],Forge:['hexagon','blue'],Atlas:['triangle','green'],Quill:['droplet','purple']};
const bots=[];
function stand(host,shape,color,state='idle'){
  const rig=document.createElement('div'); rig.className='rig';
  const b=makeBot({shape,color,size:40,state}); b.style.width=b.style.height='100%';
  b.style.transform=`translateY(${(40-(FOOT[shape]||38))/40*100}%)`;
  rig.append(b); host.append(rig); bots.push(b); return {rig,bot:b,shape,q:0,qv:0,qt:0,r:0,rv:0,rt:0,y:0,yv:0,ex:0,ey:0,shown:''};
}
const chip=(host,shape,color,fill)=>{ const b=makeBot({shape,color,fill,size:40}); b.style.width=b.style.height='100%'; host.replaceChildren(b); return b; };
$$('.mark-bot').forEach(m=>bots.push(chip(m,'shield',null,'#2B2C2F')));
chip($('.ap-bot'),'hexagon','blue'); chip($('.from-bot'),'droplet','purple');
const shield=chip($('.loop-mark'),'shield',null,'#2B2C2F'); bots.push(shield);
const ledge=Object.values(TEAM).map(([s,c])=>stand($('.ledge'),s,c));
const home=Object.values(TEAM).map(([s,c])=>stand($('.dev-pc .home'),s,c,still?'idle':'asleep'));
// the Mac has a crew of its own
home.push(...[['cloud','pink'],['circle','gray'],['square','amber']].map(([s,c])=>stand($('.home-mac'),s,c,still?'idle':'asleep')));
const perches=$$('.perch').map(p=>{ const k=stand(p,p.dataset.shape,p.dataset.color); k.rig.style.width=k.rig.style.height='100%'; k.host=p; k.name=p.dataset.name; k.color=COLORS[p.dataset.color]; k.sec=p.closest('section'); k.bot._look.style.transition='none'; return k; });
bringAlive(bots);

/* ---------- the job ---------- */
const field=$('#job'); let job=JOBS.dates;
const el=(t,c,x)=>{ const n=document.createElement(t); if(c) n.className=c; if(x!==undefined) n.textContent=x; return n; };
function fill(){
  $$('[data-job]').forEach(n=>n.textContent=job.text);
  const f=k=>$(`[data-fill="${k}"]`);
  f('scout').replaceChildren(...job.scout.map(([n,t,hit],i)=>{ const d=el('div','settle'+(hit?' hit':'')); d.style.setProperty('--n',i); d.append(el('span','',n),el('span','',t)); return d; }));
  f('note').textContent=job.note; f('file').textContent=job.file; f('stat').textContent=job.stat;
  f('forge').replaceChildren(...job.forge.map(([n,t],i)=>{ const d=el('div','settle'+(n==='+'?' plus':n==='-'?' minus':'')); d.style.setProperty('--n',i); d.append(el('span','',n),el('span','',t)); return d; }));
  f('cmd').textContent=job.cmd;
  f('checks').replaceChildren(...job.checks.map(([a,b])=>{ const l=el('li'); l.append(el('b','',a),el('span','',b)); return l; }));
  f('room').replaceChildren(...job.room.map(([who,t],i)=>{ const q=who==='quill', m=el('div','msg settle'+(q?'':' right')); m.style.setProperty('--n',i*3); const b=makeBot({shape:q?'droplet':'hexagon',color:q?'purple':'blue',size:36,label:q?'Quill':'Forge'}); m.append(b,el('p','',t)); return m; }));
  f('done').textContent=job.done;
  f('rows').replaceChildren(...job.rows.map(r=>{ const tr=el('tr'); r.forEach(c=>tr.append(el('td','',c))); return tr; }));
}
fill();

/* ---------- laying the line ---------- */
const run=$('#run'), svg=$('.track'), tone=$('.tone path'), cap=$('.capsule'), capIn=$('.cap-in'), sockets=$$('.cap-in s').reverse(), capIcon=$('.cap-icon');
const icon=n=>`url(shared/icons/${n}.svg)`;
sockets.forEach((s,i)=>s.style.setProperty('--c',perches[i].color));
const mk=(cls,color)=>{ const p=document.createElementNS(NS,'path'); p.setAttribute('stroke',color); if(cls) p.setAttribute('class',cls); return p; };
let G=null; // geometry, rebuilt on every layout change
const tip=document.createElementNS(NS,'circle');
const startRing=ring(), rings=[], alsoRings=[ring(),ring(),ring()], junction=ring();
for(let i=0;i<3;i++) rings.push(ring());
function ring(){ const s=document.createElementNS(NS,'svg'); s.setAttribute('viewBox','0 0 46 46'); s.setAttribute('class','ring'); s.setAttribute('aria-hidden','true'); s.innerHTML='<circle cx="23" cy="23" r="17"/><path d="M15.5 23.5l5 5 10-11"/>'; run.append(s); return s; }
startRing.querySelector('circle').style.stroke=junction.querySelector('circle').style.stroke=INK;
startRing.querySelector('path').remove(); junction.querySelector('path').remove(); alsoRings.forEach(r=>{ r.classList.add('late'); r.querySelector('path').remove(); r.style.setProperty('--c',INK); });
rings.forEach(r=>r.style.setProperty('--c',perches[2].color));
const place=(n,p)=>{ n.style.transform=`translate(${p.x}px,${p.y}px)`; };
const pulses=[el('i','pulse'),el('i','pulse')]; pulses.forEach(p=>run.append(p));

function layout(){
  const o=run.getBoundingClientRect(), W=run.clientWidth;
  const box=q=>{ const r=(typeof q==='string'?$(q):q).getBoundingClientRect(); return {l:r.left-o.left,r:r.right-o.left,t:r.top-o.top,b:r.bottom-o.top,w:r.width,h:r.height,cx:(r.left+r.right)/2-o.left,cy:(r.top+r.bottom)/2-o.top}; };
  const cs=getComputedStyle(root), px=n=>parseFloat(cs.getPropertyValue(n));
  const lw=px('--lw'), R=px('--bend'), capW=px('--cap-w'), capH=px('--cap-h');
  const XL=box('.probe-l').l, XR=box('.probe-r').l, XG=box('.probe-g').l, phone=innerWidth<=960;
  const end=q=>box(q).b, y0=end('.hero'), yS=end('#scout'), yF=end('#forge'), yA=end('#atlas'), yQ=end('#quill'), yB=end('#back');
  const send=box('.send'), x0=send.cx, trunk=W/2, loopR=phone?Math.max(62,R*1.45):132, cx=trunk+loopR;
  const rc=box('.receipt'), rail=[[x0,y0],[XL,y0],[XL,yS],[XR,yS],[XR,yF],[XG,yF],[XG,yA],[XR,yA],[XR,yQ],[XL,yQ],[XL,yB]];
  // the ground: the page changes tone along the same edge the line follows
  tone.setAttribute('d',new Route().through([[W+60,y0],...rail.slice(1),[W+60,yB]],R).slice()+'Z');
  const A=new Route().through([...rail,[cx,yB]],R).arc(cx,yB-loopR,loopR,Math.PI/2,-Math.PI);
  const loopFrom=A.length-loopR*Math.PI*1.5;
  A.line(trunk,yB-loopR,trunk,rc.t+capH/2);
  const L1=A.length;
  // agents and their throws
  const hops=perches.map(k=>{
    const b=box(k.host), y=k.sec===perches[0].sec?yS:k.sec===perches[1].sec?yF:k.sec===perches[2].sec?yA:yQ, dir=k.sec.classList.contains('ltr')?1:-1;
    const touch=HALF[k.shape]/40*b.w+capW/2-3, on=x=>A.find(p=>Math.abs(p.y-y)<1&&Math.abs(p.x-x)<1.6);
    const mid=on(b.cx);
    k.x=b.cx; k.yy=y; k.size=b.w; k.dir=dir;
    return {k,a:mid-touch,b:mid+touch+(phone?20:58),mid,H:b.w*.92+(phone?26:64),y};
  });
  const gy=box('.gate-axis').t, gateAt=A.find(p=>Math.abs(p.x-XG)<1&&p.y>=gy-capW/2-(phone?9:13),hops[1].b);
  const from=[0,...hops.map(h=>h.mid),loopFrom+loopR*Math.PI], colors=[INK,...perches.map(k=>k.color),perches[3].color];
  // after the result: ink again, down to the yard
  const j=box('.junction-at'), alsoB=box('#also'), pc=box('.dev-pc .screen'), mac=box('.dev-mac .screen'), ph=box('.dev-phone .screen');
  const B=new Route(), yOut=rc.b-4;
  if(phone){ const y1=rc.b+64, y2=box('.downloads .dl-lede').b+44; B.through([[trunk,yOut],[trunk,y1],[XL,y1],[XL,y2],[trunk,y2],[trunk,j.t]],R); }
  else B.line(trunk,yOut,trunk,j.t);
  const S=new Route().line(trunk,j.t,trunk,pc.t+3);
  const r2=phone?R:70, side=(d)=>{ const v=d<0?mac:ph;
    return phone ? new Route().through([[trunk,j.t],[d<0?XL-6:W-XL+6,j.t],[d<0?XL-6:W-XL+6,v.cy],[d<0?v.l+3:v.r-3,v.cy]],Math.min(R,(v.cy-j.t)/2))
                 : new Route().through([[trunk,j.t],[v.cx,j.t],[v.cx,v.t+3]],r2); };
  const back=(d)=>{ const v=d<0?mac:ph;
    if(!phone){ const y=(Math.max(v.t,pc.t)+Math.min(v.b,pc.b))/2+18; return new Route().line(d<0?v.r-3:v.l+3,y,d<0?pc.l+3:pc.r-3,y); }
    const xx=clamp(v.cx,pc.l+38,pc.r-38), yy=pc.b-34, out=d<0?pc.l:pc.r; // up from the remote, into the side of the PC
    return Math.abs(v.cx-out)>26&&(d<0?v.cx<out:v.cx>out) ? new Route().through([[v.cx,v.t+3],[v.cx,yy],[out-d*3,yy]],R) : new Route().line(xx,v.t+3,xx,pc.b-3); };
  const branches=[S,side(-1),side(1)], returns=[back(-1),back(1)], LB=Math.max(...branches.map(b=>b.length)), LR=Math.max(...returns.map(b=>b.length));

  // build the drawing
  svg.replaceChildren(); const legs=[];
  const leg=(route,a,b,color,o={})=>{ const p=mk(o.cls,color); p.setAttribute('d',route.slice(a,b)); const len=Math.min(b,route.length)-a; if(o.w) p.style.strokeWidth=o.w; p.style.visibility='hidden'; svg.append(p); legs.push({p,a:o.at??a,len,scale:o.scale||1,shown:-1}); };
  from.forEach((a,i)=>{ const b=from[i+1]??L1; if(i===5){ const c=A.find(p=>p.y>=yB-lw/2-1&&Math.abs(p.x-trunk)<1,loopFrom+loopR*Math.PI); leg(A,c,c+lw+2,'#EBEBE8',{w:lw+18}); } leg(A,i?a-.6:a,b,colors[i]); });
  svg.append(tip); tip.setAttribute('r',lw/2);
  const L2=L1+B.length, L3=L2+LB, L4=L3+LR;
  leg(B,0,B.length,INK,{at:L1});
  branches.forEach(b=>leg(b,0,b.length,INK,{at:L2,scale:b.length/LB}));
  returns.forEach(b=>leg(b,0,b.length,INK,{at:L3,scale:b.length/LR}));
  const ringAt=(r,p)=>{ place(r,p); return p; };
  const tickL=$$('.ticks li').map((li,i)=>{ const b=box(li), l=phone?A.find(p=>Math.abs(p.x-XG)<1&&p.y>=b.t+14,gateAt):A.find(p=>Math.abs(p.y-yA)<1&&p.x>=b.l+23,hops[2].b-120); ringAt(rings[i],A.at(l)); rings[i].style.setProperty('--d',phone?`${420+i*240}ms`:'0ms'); return phone?hops[2].a:l; });
  const alsoL=$$('.also-item').map((d,i)=>{ const y=box(d).t+13, l=B.find(p=>p.y>=y&&(!phone||Math.abs(p.x-XL)<1)); ringAt(alsoRings[i],B.at(l)); return L1+l; });
  ringAt(startRing,{x:x0,y:y0}); ringAt(junction,{x:trunk,y:j.t});
  $('.you-tag').style.cssText=`visibility:visible;left:${x0-13}px;top:${y0+34}px`;
  const lm=$('.loop-mark'), bk=box('#back'); lm.style.transform=`translate(${cx}px,${yB-loopR-bk.t}px)`;
  const yd=box('.yard');
  $$('.remote-tag').forEach((t,i)=>{ const r=returns[i], m=r.at(phone?0:r.length/2); t.style.visibility=phone?'hidden':'visible'; t.style.left=m.x-yd.l+'px'; t.style.top=m.y-yd.t-lw/2-22+'px'; t.style.transform='translateX(-50%)'; });

  // scroll to distance: the capsule always stays in a comfortable band of the window
  const vh=innerHeight, maxS=root.scrollHeight-vh, top=scrollY+o.top, cost=[0];
  const all=l=>l<=L1?A.at(l):l<=L2?B.at(l-L1):l<=L3?S.at((l-L2)/LB*S.length):{x:0,y:pc.cy+(l-L3)*.2};
  const STEP=12; let prev=all(0); for(let l=STEP;l<=L4+STEP;l+=STEP){ const p=all(Math.min(l,L4)); cost.push(cost.at(-1)+Math.abs(p.y-prev.y)+Math.min(400,Math.abs(p.x-prev.x))*.5+.01); prev=p; }
  const costAt=l=>{ const i=l/STEP, k=Math.floor(i); return cost[k]+((cost[k+1]??cost[k])-cost[k])*(i-k); };
  const inv=c=>{ let lo=0,hi=cost.length-1; while(hi-lo>1){ const m=(lo+hi)>>1; if(cost[m]<=c) lo=m; else hi=m; } return (lo+(c-cost[lo])/((cost[hi]-cost[lo])||1))*STEP; };
  const wait=phone?x0-XL-R-70:x0-XL-R-150, at=(y,f)=>Math.max(0,top+y-vh*f);
  const keysFor=approved=>{
    const k=[[0,wait]], add=(s,l)=>k.push([Math.max(s,k.at(-1)[0]),l]);
    hops.forEach((h,i)=>{ add(at(h.y,.86),h.a); add(at(h.y,.6),h.a); add(at(h.y,.6),h.b); if(i===1){ add(at(gy,.62),gateAt); if(!approved) add(at(gy,.4),gateAt); } });
    add(at(rc.t,.66),L1); add(at(rc.b,.82),L1); add(at(j.t,.66),L2);
    add(at(pc.t,.5),L3); add(at(pc.t,.5)+140,L4);
    const last=k.at(-1)[0]; if(last>maxS-30){ const s0=k.at(-5)[0], f=(maxS-30-s0)/(last-s0); if(f>0) k.forEach(q=>{ if(q[0]>s0) q[0]=s0+(q[0]-s0)*f; }); }
    return k;
  };
  const goal=(s,keys)=>{ for(let i=keys.length-1;i>=0;i--) if(s>=keys[i][0]){ const a=keys[i], b=keys[i+1]; if(!b||b[0]===a[0]) return a[1]; const c0=costAt(a[1]), c1=costAt(b[1]); return clamp(inv(c0+(c1-c0)*(s-a[0])/(b[0]-a[0])),a[1],b[1]); } return keys[0][1]; };
  G={A,B,pos:all,L1,L2,L3,L4,hops,legs,gateAt,gateLift:at(gy,.4),tickL,alsoL,goal,keys:keysFor(false),keysOpen:keysFor(true),lw,capW,capH,phone,y0,x0,colors,from,loop:{x:cx,y:yB-loopR},back0:A.find(p=>p.x===XL&&p.y>yQ+R,hops[3].b)||0,
     intro:A.find(p=>p.y>Math.min(yS-R-24,Math.max(y0+120,innerHeight+40)),0),send,vh,returns,pcTop:pc.t,composer:box('.composer')};
  pulseLoops();
}

/* ---------- state ---------- */
const C={l:0,v:0,z:0,spin:0,sx:1,sy:1,mode:'off'}; // off | fold | ride | hop | in (delivered)
let approved=false, wasOpen=false, releaseAt=0, holdUntil=0, introLen=still?1e6:0, tl=null, awake=false, last=0;
const boom={q:0,v:0,t:0,el:$('.boom'),shown:''}, gateSec=$('#gate'), card=$('.approval'), holder=$('.holder'), holdBot=$('.holder-bot'), holdState=$('.holder-state');
let sent=still;

function wake(){ if(still||awake) return; awake=true; last=performance.now(); requestAnimationFrame(tick); }
const spring=(o,p,v,t,k,d,dt)=>{ o[v]+=((o[t]-o[p])*k-o[v]*d)*dt; o[p]+=o[v]*dt; return Math.abs(o[v])>.004||Math.abs(o[t]-o[p])>.0006; };

function tick(now){
  const dt=Math.min(.034,(now-last)/1000)||.016; last=now;
  let busy=false; const s=scrollY;
  if(!sent&&s>70) send(true);
  const keys=approved?G.keysOpen:G.keys, T=G.goal(s,keys);
  // barrier
  const open=approved||s>=G.gateLift||C.l>G.gateAt+4;
  if(open!==wasOpen){ wasOpen=open; gateSec.classList.toggle('open',open); boom.t=open?-68:0; if(open) releaseAt=now+190; if(!approved) setApproval(open?'waved':'waiting'); }
  if(boom.q>-.01&&boom.t===0&&boom.q>7) boom.v*=-.4;
  if(spring(boom,'q','v','t',150,12,dt)) busy=true;
  // left behind by a fast scroll: pick the story up again at the edge of the window
  if(C.mode==='ride'||C.mode==='hop'){
    const y=G.pos(C.l).y-s, dir=y<56&&T>C.l+1?1:y>G.vh+30&&T<C.l-1?-1:0;
    if(dir){
      let l=C.l; while((T-l)*dir>0&&(dir>0?G.pos(l).y-s<90:G.pos(l).y-s>G.vh-20)) l+=dir*8;
      l=(T-l)*dir>0?l:T; for(const h of G.hops) if(l>h.a&&l<h.b) l=dir>0?h.a:h.b;
      tl?.kill(); tl=null; for(const k of perches) k.qt=0; C.mode='ride'; C.l=l; C.v=0; C.z=C.spin=0; C.sx=C.sy=1; busy=true;
    }
  }
  // capsule
  if(C.mode==='ride'){
    let goal=T, hop=null;
    if(T>=C.l){
      if(C.l<=G.gateAt+.5&&goal>G.gateAt&&(!open||now<releaseAt)) goal=G.gateAt;
      for(const h of G.hops) if(C.l<=h.a+.5&&goal>h.a+.5){ goal=h.a; hop=[h,1]; break; }
    } else for(const h of [...G.hops].reverse()) if(C.l>=h.b-.5&&goal<h.b-.5){ goal=h.b; hop=[h,-1]; break; }
    const stop=G.hops.find(h=>Math.abs(goal-h.a)<1&&C.l<h.a-.5), wall=!stop&&Math.abs(goal-G.gateAt)<1&&C.l<goal-.5;
    const aim=stop||wall?goal+70:goal, w=2/.2, d=C.l-aim, tmp=(C.v+w*d)*dt, e=1/(1+w*dt+.48*(w*dt)**2+.235*(w*dt)**3);
    C.v=(C.v-w*tmp)*e; let n=aim+(d+tmp)*e;
    if((stop||wall)&&n>=goal){ const hit=clamp(C.v/900,.35,1.2); n=goal; C.v=0;
      if(stop) caught(stop.k,hit,now); else { boom.v+=70*hit; squash(.2*hit); } }
    if(Math.abs(goal-n)<.15&&Math.abs(C.v)<3){ n=goal; C.v=0; } else busy=true;
    C.l=n;
    if(hop){ busy=true; if(Math.abs(C.l-goal)<1&&now>holdUntil) toss(...hop); }
    if(T>C.l+.5) busy=true;
  } else if(C.mode!=='off') busy=true;
  if(!sent&&introLen<G.intro) busy=true;
  // agents
  const p=G.A.at(Math.min(C.l,G.L1)), px=p.x, py=p.y-C.z;
  for(const k of perches){
    const dx=px-k.x, dy=py-(k.yy-k.size*.5), near=C.mode!=='off'&&Math.abs(k.yy-s-G.vh*.5)<G.vh;
    if(!near&&!k.busy){ if(k.shown==='rest') continue; }
    const want=near&&Math.abs(dy)<k.size*1.6?clamp(dx/420,-1,1)*Math.exp(-((Math.abs(dx)/720)**2))*13:0; k.rt=want;
    const a=spring(k,'q','qv','qt',420,17,dt), b=spring(k,'r','rv','rt',150,15,dt), g=k.y>0||k.yv>0; if(g){ k.yv-=2600*dt; k.y+=k.yv*dt; if(k.y<=0){ k.qv+=Math.min(3,-k.yv/260); k.y=0; k.yv=0; } }
    k.busy=a||b||g; if(k.busy) busy=true;
    const t=`translate3d(0,${(-k.y).toFixed(2)}px,0) rotate(${k.r.toFixed(3)}deg) scale(${(1+k.q*.62).toFixed(4)},${(1-k.q).toFixed(4)})`;
    if(t!==k.shown){ k.shown=t; k.rig.style.transform=t; }
    if(k.bot.dataset.state==='idle'){ const m=Math.hypot(dx,dy)||1, f=near?Math.min(1,m/120)*3.6:0, tx=dx/m*f, ty=dy/m*f*.9, r=1-Math.exp(-dt*13); k.ex+=(tx-k.ex)*r; k.ey+=(ty-k.ey)*r; if(Math.abs(tx-k.ex)+Math.abs(ty-k.ey)>.02) busy=true; k.bot._look.style.transform=`translate(${k.ex.toFixed(2)}px,${k.ey.toFixed(2)}px)`; }
    if(!near&&!k.busy) k.shown='rest';
  }
  const lx=px-G.loop.x, ly=py-G.loop.y, lm=Math.hypot(lx,ly)||1; if(lm<G.vh) shield._look.style.transform=`translate(${lx/lm*4}px,${ly/lm*3.4}px)`;
  paint();
  if(busy) requestAnimationFrame(tick); else awake=false;
}

function caught(k,hit,now){ k.qv+=4.6*hit; k.rv+=k.dir*150*hit; squash(.22*hit); holdUntil=now+(Math.abs(G.goal(scrollY,G.keys)-C.l)>2200?60:330); clearTimeout(k.t); k.t=setTimeout(()=>{ const y=k.yy-scrollY; if(C.mode==='ride'&&Math.abs(C.l-G.hops.find(h=>h.k===k).a)<1&&y>0&&y<G.vh+k.size*.8) setState(k.bot,'working'); },420); }
function squash(a){ gsap.killTweensOf(C,'sx,sy'); gsap.timeline().to(C,{sx:1-a,sy:1+a*.8,duration:.07,ease:'power2.out'}).to(C,{sx:1,sy:1,duration:.6,ease:'elastic.out(1,.42)'}); wake(); }
function toss(h,dir){
  const k=h.k, from=dir>0?h.a:h.b, to=dir>0?h.b:h.a, hurry=Math.abs(G.goal(scrollY,G.keys)-C.l)>2200?1.7:1;
  C.mode='hop'; clearTimeout(k.t); setState(k.bot,'idle'); k.ex=k.ey=0; k.bot._look.style.transition='none';
  const o={u:0}; tl=gsap.timeline({onComplete(){ tl=null; C.z=0; C.spin=0; C.l=to; C.v=dir*620; C.mode='ride'; squash(-.16); wake(); }});
  tl.timeScale(hurry)
    .add(()=>{ k.qt=.2; k.rt=0; })                               // crouch
    .to(C,{z:-3,duration:.17,ease:'power2.out'},0)
    .add(()=>{ k.qt=0; k.qv-=6.4; k.yv=330; k.y=.1; k.rv+=dir*k.dir*60; },.17) // spring up, scoop it over
    .to(o,{u:1,duration:.62,ease:'none',onUpdate(){ const u=o.u; C.l=from+(to-from)*(.5-Math.cos(Math.PI*u)/2); C.z=h.H*Math.sin(Math.PI*u); C.spin=dir*360*(u*u*(3-2*u)); }},.17);
}

/* ---------- painting: everything below is a pure function of C.l ---------- */
let was={};
const once=(key,v,fn)=>{ if(was[key]!==v){ was[key]=v; fn(v); } };
function paint(){
  const l=C.l, on=sent&&C.mode!=='fold';
  for(const g of G.legs){ let d=clamp((l-g.a)*g.scale,0,g.len); if(g===G.legs[0]&&!still) d=Math.max(d,Math.min(introLen,G.intro,g.len)); d=Math.round(d*10)/10;
    if(d!==g.shown){ g.shown=d; g.p.style.visibility=d>4?'visible':'hidden'; g.p.style.strokeDasharray=d>=g.len-.2?'none':`${d} ${g.len+50}`; } }
  const showTip=on&&l>2&&(l<G.L1||(l>G.L1+G.lw&&l<G.L2)), tp=showTip?G.pos(l):null;
  once('tip',showTip,v=>tip.style.visibility=v?'visible':'hidden');
  if(tp){ tip.setAttribute('cx',tp.x); tip.setAttribute('cy',tp.y); let c=l>G.L1?0:G.from.findLastIndex(f=>l>=f); once('tipc',c,()=>tip.setAttribute('fill',G.colors[c])); }
  if(on||C.mode==='fold'){ const p=G.A.at(Math.min(l,G.L1)), a=p.a*180/Math.PI+C.spin; cap.style.transform=`translate3d(${p.x.toFixed(2)}px,${(p.y-C.z).toFixed(2)}px,0) rotate(${a.toFixed(2)}deg) scale(${C.sx.toFixed(3)},${C.sy.toFixed(3)})`; capIcon.style.transform=`rotate(${(-p.a*180/Math.PI).toFixed(1)}deg)`; }
  const home1=l>=G.L1-2; once('cap',on&&!home1,v=>cap.style.visibility=v?'visible':(C.mode==='fold'&&was.fall?'visible':'hidden'));
  G.hops.forEach((h,i)=>{ const got=on&&l>=h.a-1; once('st'+i,got,v=>{ h.k.sec.classList.toggle('is-done',v); sockets[i].classList.toggle('on',v); if(!v){ clearTimeout(h.k.t); setState(h.k.bot,'idle'); h.k.bot._look.style.transition='none'; } }); });
  G.hops.forEach((h,i)=>once('wk'+i,l>h.a+2,()=>{ if(h.k.bot.dataset.state==='working'){ setState(h.k.bot,'idle'); h.k.bot._look.style.transition='none'; } }));
  const n=G.hops.filter(h=>on&&l>=h.a-1).length;
  once('icon',n,v=>capIcon.style.setProperty('--i',icon(['message-circle','file-text','file-code','shield-check','file-pen'][v])));
  G.tickL.forEach((t,i)=>once('tk'+i,on&&l>=t-4,v=>{ rings[i].classList.toggle('on',v); const li=$$('.ticks li')[i]; li.style.setProperty('--d',rings[i].style.getPropertyValue('--d')); li.classList.toggle('on',v); }));
  G.alsoL.forEach((t,i)=>once('al'+i,on&&l>=t-2,v=>alsoRings[i].classList.toggle('on',v)));
  once('done',on&&home1,v=>$('#done').classList.toggle('is-done',v));
  once('junc',on&&l>=G.L2-6,v=>junction.style.visibility=v?'visible':'hidden');
  once('pc',on&&l>=G.L2+(G.L3-G.L2)*.72,v=>{ if(still) return; home.forEach((k,i)=>{ setState(k.bot,v?'idle':'asleep'); if(v) gsap.timeline({delay:i*.07}).to(k.rig,{scaleY:.84,scaleX:1.1,duration:.12,ease:'power2.out'}).to(k.rig,{scaleY:1,scaleX:1,duration:.8,ease:'elastic.out(1,.4)'}); }); });
  once('remote',on&&l>=G.L4-4,v=>{ pulses.forEach(p=>p.style.visibility=v&&!still?'visible':'hidden'); pulseTl?.paused(!v||!yardSeen); });
  const waits=C.mode==='ride'&&!wasOpen&&Math.abs(l-G.gateAt)<2;
  once('who',!on?'':waits?'wait':n===0?'you':l>=G.L1-2?'done':String(n-1),v=>{
    holder.classList.toggle('waits',v==='wait'); const k=v===''?null:v==='you'?null:v==='wait'?perches[1]:v==='done'?null:perches[+v];
    if(v==='') return; holdState.textContent=v==='wait'?'Needs you':v==='done'?'Done':v==='you'?'On its way':`${k.name} has it`;
    if(k) chip(holdBot,k.host.dataset.shape,k.host.dataset.color); else chip(holdBot,'shield',null,'#2B2C2F'); });
  once('hold',scrollY>G.y0*.8,v=>$('.bar').classList.toggle('show',v));
  const b=`rotate(${boom.q.toFixed(2)}deg)`; if(!still&&b!==boom.shown){ boom.shown=b; boom.el.style.transform=b; }
}

/* ---------- sending ---------- */
const fold=$('.fold');
function send(quick){
  if(!quick){ approved=false; setApproval('waiting'); }
  sent=true; tl?.kill(); gsap.killTweensOf(C); was.cap=undefined; C.z=0; C.spin=0; C.sx=C.sy=1; C.v=0; C.l=0;
  if(quick||still){ C.mode='ride'; if(still) finish(); wake(); return; }
  C.mode='fold'; was.fall=false; cap.style.visibility='hidden';
  const f=field.getBoundingClientRect(), o=run.getBoundingClientRect(), w=f.width+34, hh=f.height+22, x=f.left-o.left-22, y=f.top-o.top-11;
  const sx=G.x0, sy=G.send.cy, px=clamp(sx-x,G.capW/2,w-G.capW/2), py=hh/2, t=(w-px-G.capW/2), l=px-G.capW/2, v=(hh-G.capH)/2;
  fold.replaceChildren(el('span','',job.text)); gsap.set(fold,{x,y,width:w,height:hh,fontSize:getComputedStyle(field).fontSize,visibility:'visible',opacity:1,clipPath:'inset(0px 0px 0px 0px round 22px)'}); field.style.opacity=.001;
  C.z=G.y0-sy; const drop=G.y0-sy;
  tl=gsap.timeline({onComplete(){ tl=null; C.mode='ride'; C.v=60; wake(); }})
    .to(fold.firstChild,{opacity:0,duration:.16,ease:'none'},.1)
    .fromTo(fold,{clipPath:'inset(0px 0px 0px 0px round 22px)'},{clipPath:`inset(${v}px ${t}px ${v}px ${l}px round ${G.capH/2}px)`,duration:.34,ease:MOVE,immediateRender:false},.12)
    .to(fold,{x:x+(sx-(x+px)),y:sy-py,duration:.34,ease:MOVE},.12)
    .add(()=>{ was.fall=true; cap.style.visibility='visible'; gsap.to(fold,{opacity:0,duration:.1,onComplete:()=>gsap.set(fold,{visibility:'hidden'})}); gsap.to(field,{opacity:1,duration:.3,delay:.5}); },.46)
    .to(C,{z:drop+26,duration:.18,ease:'power2.out'},.48)
    .to(C,{z:0,duration:.34,ease:'power2.in'},.66)
    .add(()=>squash(-.26),1);
  ledge.forEach((k,i)=>gsap.timeline({delay:.5+i*.05}).to(k.rig,{scaleY:.86,scaleX:1.09,duration:.12,ease:'power2.out'}).to(k.rig,{scaleY:1.05,scaleX:.97,y:-20,duration:.2,ease:'power2.out'}).to(k.rig,{y:0,duration:.18,ease:'power2.in'}).to(k.rig,{scaleY:1,scaleX:1,duration:.7,ease:'elastic.out(1,.4)'}));
  setTimeout(()=>ledge.forEach(k=>{ const r=$('.send').getBoundingClientRect(); lookAt(k.bot,r.left+20,r.top+400,3.4); }),560);
  wake();
}
function pick(){ const v=field.value.trim(); const hit=Object.values(JOBS).find(j=>j.text===v); job=hit||(v?customJob(v):JOBS.dates); fill(); was={}; if(!v) field.value=job.text; }
$('#composer').addEventListener('submit',e=>{ e.preventDefault(); pick(); layout(); send(false); });
field.addEventListener('keydown',e=>{ if(e.key==='Enter'&&!e.shiftKey){ e.preventDefault(); $('#composer').requestSubmit(); } });
field.addEventListener('input',()=>{ $$('.chip').forEach(c=>c.setAttribute('aria-pressed','false')); glance(); });
field.addEventListener('change',()=>{ pick(); layout(); wake(); });
$$('.chip').forEach(c=>c.addEventListener('click',()=>{ $$('.chip').forEach(o=>o.setAttribute('aria-pressed',String(o===c))); field.value=JOBS[c.dataset.preset].text; pick(); layout(); if(still) finish(); else { wake(); glance(); } }));
const glance=()=>{ const r=field.getBoundingClientRect(); ledge.forEach(k=>lookAt(k.bot,r.left+Math.min(r.width,field.value.length*9),r.top+20,3)); };

// the crew on the ledge watch the pointer
let ptr=null; if(!still&&matchMedia('(hover:hover) and (pointer:fine)').matches) $('.hero').addEventListener('pointermove',e=>{ if(C.mode==='fold') return; if(!ptr) requestAnimationFrame(()=>{ ledge.forEach(k=>lookAt(k.bot,ptr.x,ptr.y,3)); ptr=null; }); ptr={x:e.clientX,y:e.clientY}; });

/* ---------- approval ---------- */
const record=$('.ap-record');
const SAY={approve:'Approved by you. Off it goes.',always:'Always allowed, for Forge only.',waved:'Waved through, so you can keep scrolling.',deny:'Denied. In the app, Forge would stop here.'};
const TAG={approve:'Approved',always:'Approved',waved:'Demo',deny:'Denied',waiting:'Needs you'};
function setApproval(s){ card.dataset.state=s; record.textContent=SAY[s]||''; $('.needs-text').textContent=TAG[s]; }
$$('[data-ap]').forEach(b=>b.addEventListener('click',()=>{ const a=b.dataset.ap;
  if(a==='deny'){ setApproval('deny'); boom.v+=60; wake(); return; }
  approved=true; setApproval(a); if(!still) gsap.timeline().to(card,{y:3,duration:.09,ease:'power2.out'}).to(card,{y:0,duration:.5,ease:'elastic.out(1,.5)'}); else gateSec.classList.add('open'); wake(); }));
const NOTE={ask:'Checks with you before every change.',own:'Works freely in its own folder. Asks before anything else.',auto:'Never asks. Tjommie makes you confirm that one.'};
$$('[name=lvl]').forEach(r=>r.addEventListener('change',()=>$('.seg-note').textContent=NOTE[r.value]));

/* ---------- paired devices talking, both ways ---------- */
let pulseTl=null, yardSeen=false;
function pulseLoops(){
  pulseTl?.kill(); if(still) return;
  pulseTl=gsap.timeline({repeat:-1,repeatDelay:.9,paused:true});
  G.returns.forEach((r,i)=>pulseTl.fromTo(pulses[i],{opacity:0},{opacity:1,duration:.12},i*.9).to(pulses[i],{duration:1.1,ease:MOVE,motionPath:{path:r.slice(8,r.length-20),autoRotate:true},immediateRender:false},i*.9).to(pulses[i],{opacity:0,duration:.12},i*.9+.98)
    .fromTo(pulses[i],{opacity:0},{opacity:1,duration:.12,immediateRender:false},2.6+i*.9).to(pulses[i],{duration:1.1,ease:MOVE,motionPath:{path:r.slice(8,r.length-20),autoRotate:true,start:1,end:0},immediateRender:false},2.6+i*.9).to(pulses[i],{opacity:0,duration:.12},2.6+i*.9+.98));
  pulseTl.paused(!was.remote||!yardSeen);
}
new IntersectionObserver(e=>{ yardSeen=e[0].isIntersecting; pulseTl?.paused(!was.remote||!yardSeen); }).observe($('.yard'));

/* ---------- start ---------- */
function finish(){ // reduced motion: the whole journey, already travelled
  C.l=G.L4; C.mode='in'; was={}; paint();
  const p=G.A.at(G.gateAt), a=p.a*180/Math.PI; // the capsule rests where it needs you
  cap.style.cssText=`visibility:visible;transform:translate(${p.x}px,${p.y}px) rotate(${a}deg)`; capIcon.style.transform=`rotate(${-a}deg)`; capIcon.style.setProperty('--i',icon('file-code')); sockets.forEach((s,i)=>s.classList.toggle('on',i<2));
}
function relayout(){ const f=G&&C.mode==='ride'?progress():null; if(tl&&C.mode==='hop'){ tl.progress(1); } layout(); if(f) C.l=restore(f); was={}; if(still) finish(); else { paint(); wake(); } }
// keep the capsule at the same place in the story when the page changes shape
const marks=()=>[0,...G.hops.flatMap((h,i)=>i===1?[h.a,h.b,G.gateAt]:[h.a,h.b]),G.L1,G.L2,G.L3,G.L4];
function progress(){ const m=marks(); let i=m.length-2; while(i>0&&C.l<m[i]) i--; return [i,clamp((C.l-m[i])/((m[i+1]-m[i])||1),0,1)]; }
function restore([i,f]){ const m=marks(); return m[i]+(m[i+1]-m[i])*f; }

document.fonts.ready.then(()=>{
  layout(); if(!still) paint(); else finish();
  if(!still){
    gsap.to({v:0},{v:1,duration:1.5,delay:.15,ease:MOVE,onUpdate(){ introLen=this.ratio*G.intro; if(!awake) paint(); }});
    ledge.forEach((k,i)=>gsap.timeline({delay:.12+i*.07}).fromTo(k.rig,{y:64},{y:-10,duration:.34,ease:OUT}).to(k.rig,{y:0,duration:.16,ease:'power2.in'}).to(k.rig,{scaleY:.9,scaleX:1.06,duration:.08}).to(k.rig,{scaleY:1,scaleX:1,duration:.7,ease:'elastic.out(1,.4)'}));
  }
  addEventListener('scroll',wake,{passive:true});
  let w=innerWidth,h=0,t; new ResizeObserver(()=>{ const r=run.getBoundingClientRect(); if(Math.abs(r.height-h)<1&&innerWidth===w) return; h=r.height; w=innerWidth; clearTimeout(t); t=setTimeout(relayout,60); }).observe(run);
  h=run.getBoundingClientRect().height; wake();
});
