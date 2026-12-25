// An exact path of straights and arcs. Every bend is a true fillet, so tangency is perfect at any size,
// and any point along it can be read without asking the DOM.
export class Route {
  constructor(){ this.segs=[]; this.length=0; }
  line(x0,y0,x1,y1){ const len=Math.hypot(x1-x0,y1-y0); if(len>.01){ this.segs.push({x0,y0,x1,y1,len,at:this.length}); this.length+=len; } return this; }
  arc(cx,cy,r,a0,a1){ const len=Math.abs(a1-a0)*r; if(len>.01){ this.segs.push({cx,cy,r,a0,a1,len,at:this.length}); this.length+=len; } return this; }
  /** Right-angled polyline, rounded by radius r wherever there is room for it. */
  through(pts,r){
    let [px,py]=pts[0];
    for(let i=1;i<pts.length;i++){
      const [x,y]=pts[i], n=pts[i+1];
      if(!n){ this.line(px,py,x,y); break; }
      const inL=Math.hypot(x-pts[i-1][0],y-pts[i-1][1]), outL=Math.hypot(n[0]-x,n[1]-y);
      const room=(i===1?inL:inL/2), roomOut=(i===pts.length-2?outL:outL/2), R=Math.min(r,room,roomOut);
      const ux=Math.sign(x-pts[i-1][0]), uy=Math.sign(y-pts[i-1][1]), vx=Math.sign(n[0]-x), vy=Math.sign(n[1]-y);
      const cross=ux*vy-uy*vx;
      if(!cross||R<1){ this.line(px,py,x,y); px=x; py=y; continue; }
      this.line(px,py,x-ux*R,y-uy*R);
      const cx=x-ux*R+vx*R, cy=y-uy*R+vy*R, a0=Math.atan2(-vy,-vx);
      this.arc(cx,cy,R,a0,a0+cross*Math.PI/2);
      px=x+vx*R; py=y+vy*R;
    }
    return this;
  }
  at(l){
    l=Math.max(0,Math.min(this.length,l));
    let lo=0,hi=this.segs.length-1;
    while(lo<hi){ const m=(lo+hi+1)>>1; if(this.segs[m].at<=l) lo=m; else hi=m-1; }
    const s=this.segs[lo], t=(l-s.at)/s.len;
    if(s.r===undefined) return {x:s.x0+(s.x1-s.x0)*t,y:s.y0+(s.y1-s.y0)*t,a:Math.atan2(s.y1-s.y0,s.x1-s.x0)};
    const a=s.a0+(s.a1-s.a0)*t; return {x:s.cx+Math.cos(a)*s.r,y:s.cy+Math.sin(a)*s.r,a:a+Math.sign(s.a1-s.a0)*Math.PI/2};
  }
  /** SVG path for the stretch between two lengths. */
  slice(from=0,to=this.length){
    from=Math.max(0,from); to=Math.min(this.length,to);
    const f=n=>n.toFixed(2), p0=this.at(from); let d=`M${f(p0.x)} ${f(p0.y)}`;
    for(const s of this.segs){
      const a=Math.max(from,s.at), b=Math.min(to,s.at+s.len); if(b-a<.005) continue;
      const e=(b-s.at)/s.len;
      if(s.r===undefined) d+=`L${f(s.x0+(s.x1-s.x0)*e)} ${f(s.y0+(s.y1-s.y0)*e)}`;
      else{ // split so no single arc command passes a half turn
        const t0=(a-s.at)/s.len, n=Math.ceil(Math.abs((s.a1-s.a0)*(e-t0))/2), sw=s.a1>s.a0?1:0;
        for(let i=1;i<=n;i++){ const g=s.a0+(s.a1-s.a0)*(t0+(e-t0)*i/n); d+=`A${f(s.r)} ${f(s.r)} 0 0 ${sw} ${f(s.cx+Math.cos(g)*s.r)} ${f(s.cy+Math.sin(g)*s.r)}`; }
      }
    }
    return d;
  }
  /** Length at which the route first satisfies test(point), at or after `from`. */
  find(test,from=0){ for(let l=from;l<=this.length;l+=2) if(test(this.at(l))) return l; return this.length; }
}
