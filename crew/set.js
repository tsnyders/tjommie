// The studio set: seven soft toys, stone plinths, one camera that frames whatever empty slot the page gives it.
import * as THREE from 'three';
import { RoundedBoxGeometry } from 'three/addons/geometries/RoundedBoxGeometry.js';
import { RoomEnvironment } from 'three/addons/environments/RoomEnvironment.js';
import { BODIES, EYES, COLORS, CREW } from '../shared/bots.js';
import { makeToy, makeEyes, U } from './toy.js';
import { WIDE, NARROW, KEYS, RELAY } from './poses.js';

const clamp = (v, a = 0, b = 1) => Math.min(b, Math.max(a, v));
const mix = (a, b, t) => a + (b - a) * t;
const span = (v, a, b) => clamp((v - a) / (b - a));
const soft = t => t * t * (3 - 2 * t);
const outBack = t => 1 + 2.2 * (t - 1) ** 3 + 1.2 * (t - 1) ** 2;
const bump = t => Math.sin(Math.PI * clamp(t));
const TAU = Math.PI * 2, FOV = 22, TAN = Math.tan(FOV / 2 * Math.PI / 180);

/* Contact-hardening shadows: find the blocker, then blur by how far away it is. */
function softShadows(low) {
  const fn = /* glsl */`
  #if defined( USE_SHADOWMAP ) && NUM_DIR_LIGHT_SHADOWS > 0
  float setNoise( vec2 p ) { return fract( 52.9829189 * fract( dot( p, vec2( 0.06711056, 0.00583715 ) ) ) ); }
  vec2 setDisk( int i, float n, float phi ) { float r = sqrt( ( float( i ) + 0.5 ) / n ), a = float( i ) * 2.399963 + phi; return vec2( cos( a ), sin( a ) ) * r; }
  float softShadow( sampler2D map, vec2 size, float intensity, float bias, float spread, vec4 c ) {
    c.xyz /= c.w; float z = c.z + bias;
    if ( c.x < 0.0 || c.x > 1.0 || c.y < 0.0 || c.y > 1.0 || z > 1.0 ) return 1.0;
    float phi = setNoise( gl_FragCoord.xy ) * 6.2831853, sum = 0.0, hits = 0.0;
    for ( int i = 0; i < ${low ? 14 : 24}; i ++ ) {
      float d = texture2D( map, c.xy + setDisk( i, ${low ? '14.0' : '24.0'}, phi ) * 0.026 ).r;
      if ( d < z ) { sum += d; hits += 1.0; }
    }
    if ( hits < 0.5 ) { // a miss next to a thin contact edge: look again, close by
      for ( int i = 0; i < 8; i ++ ) { float d = texture2D( map, c.xy + setDisk( i, 8.0, phi ) * 0.0042 ).r; if ( d < z ) { sum += d; hits += 1.0; } }
      if ( hits < 0.5 ) return 1.0;
    }
    float r = clamp( ( z - sum / hits ) * spread, 0.0042, 0.026 ), lit = 0.0;
    for ( int i = 0; i < ${low ? 20 : 40}; i ++ ) lit += step( z, texture2D( map, c.xy + setDisk( i, ${low ? '20.0' : '40.0'}, phi ) * r ).r );
    return mix( 1.0, lit / ${low ? '20.0' : '40.0'}, intensity );
  }
  #endif`;
  const C = THREE.ShaderChunk;
  if (C.shadowmap_pars_fragment.includes('softShadow')) return;
  C.shadowmap_pars_fragment += fn;
  for (const k of ['lights_fragment_begin', 'shadowmask_pars_fragment']) C[k] = C[k].replaceAll('getShadow( directionalShadowMap', 'softShadow( directionalShadowMap');
}

/* A blurred rounded footprint right under each thing, so it sits instead of floats. */
const contactMaterial = () => new THREE.ShaderMaterial({
  transparent: true, depthWrite: false, polygonOffset: true, polygonOffsetFactor: -2, polygonOffsetUnits: -2,
  uniforms: { half2: { value: new THREE.Vector2(.3, .2) }, s: { value: .12 }, a: { value: .5 }, q: { value: new THREE.Vector2(1, 1) } },
  vertexShader: 'varying vec2 p; uniform vec2 q; void main(){ p = position.xy * q; gl_Position = projectionMatrix * modelViewMatrix * vec4( position.xy * q, 0.0, 1.0 ); }',
  fragmentShader: `varying vec2 p; uniform vec2 half2; uniform float s, a;
    float e( float x ){ return tanh( 1.2 * x ); }
    void main(){ vec2 k = vec2( e( ( p.x + half2.x ) / s ) - e( ( p.x - half2.x ) / s ), e( ( p.y + half2.y ) / s ) - e( ( p.y - half2.y ) / s ) ) * 0.5;
      gl_FragColor = vec4( vec3( 0.16, 0.15, 0.13 ), a * k.x * k.y ); }`,
});

export async function createSet({ canvas, slots, pokeLayer, reduced, small, onReady }) {
  softShadows(small);
  const renderer = new THREE.WebGLRenderer({ canvas, antialias: true, alpha: true, powerPreference: 'high-performance' });
  renderer.toneMapping = THREE.NoToneMapping;
  renderer.shadowMap.enabled = true;
  renderer.shadowMap.type = THREE.BasicShadowMap;
  renderer.localClippingEnabled = true;
  const scene = new THREE.Scene();
  const camera = new THREE.PerspectiveCamera(FOV, 1, .5, 60);
  const pmrem = new THREE.PMREMGenerator(renderer), room = new RoomEnvironment();
  const env = pmrem.fromScene(room, .035).texture;
  scene.environment = env; scene.environmentIntensity = .16;
  room.dispose?.(); pmrem.dispose();

  const hemi = new THREE.HemisphereLight('#ffffff', '#d6d3cc', 1.3);
  const key = new THREE.DirectionalLight('#fffdf9', 2.12);
  key.castShadow = true;
  key.shadow.mapSize.setScalar(small ? 1536 : 2048);
  Object.assign(key.shadow.camera, { left: -7, right: 7, top: 7, bottom: -7, near: 1, far: 25 });
  key.shadow.radius = .34; key.shadow.bias = -.0009; key.shadow.normalBias = .02;
  scene.add(hemi, key, key.target);

  const floorClip = [new THREE.Plane(new THREE.Vector3(0, 1, 0), .001)];
  const floor = new THREE.Mesh(new THREE.PlaneGeometry(60, 40), new THREE.ShadowMaterial({ color: '#2b2822', opacity: .34 }));
  floor.rotation.x = -Math.PI / 2; floor.receiveShadow = true; scene.add(floor);

  const stone = new THREE.MeshStandardMaterial({ color: '#d6d5d0', roughness: .95, clippingPlanes: floorClip, clipShadows: true });
  const ochre = new THREE.Color('#B57A1F'), stoneC = new THREE.Color('#d6d5d0');
  const discMat = new THREE.MeshStandardMaterial({ color: ochre.clone(), roughness: .8, clippingPlanes: floorClip, clipShadows: true });
  const tileMat = new THREE.MeshPhysicalMaterial({ color: '#0f0f0f', roughness: .8, specularIntensity: .3, clippingPlanes: floorClip, clipShadows: true });
  const eyeMat = new THREE.MeshStandardMaterial({ color: '#ffffff', roughness: .55, emissive: '#ffffff', emissiveIntensity: .12 });

  const contactGeo = new THREE.PlaneGeometry(2, 2); contactGeo.rotateX(0);
  const contact = () => { const m = new THREE.Mesh(contactGeo, contactMaterial()); m.rotation.x = -Math.PI / 2; m.renderOrder = 1; m.frustumCulled = false; scene.add(m); return m; };
  const setContact = (m, x, y, z, hx, hz, lift, strength) => {
    const s = .12 + lift * .42, a = strength * Math.exp(-lift * 2.6), u = m.material.uniforms;
    m.visible = a > .01; if (!m.visible) return;
    m.position.set(x, y + .002, z); u.half2.value.set(hx, hz); u.s.value = s; u.a.value = a; u.q.value.set(hx + s * 2.6, hz + s * 2.6);
  };

  /* ---- the crew ---- */
  const tileSpot = { Nova: { fx: 45 - 45 + 19, fy: 29.8, c: '#8C5BF3' }, Pixel: { fx: 45, fy: 29.4, c: '#EC712E' }, Ledger: { fx: 32, fy: 54.6, c: '#5BC57A' } };
  const TILE = 64 / 24, TU = TILE / 64;
  const figs = [];
  for (const c of CREW) {
    await new Promise(r => setTimeout(r)); // keep the main thread free between toys
    const toy = makeToy(BODIES[c.shape], { res: small ? 62 : 78 });
    const color = new THREE.Color(COLORS[c.color]);
    const mat = new THREE.MeshPhysicalMaterial({ color: color.clone(), roughness: .62, sheen: .35, sheenRoughness: .5, sheenColor: color.clone().lerp(new THREE.Color('#fff'), .5) });
    const root = new THREE.Group(), body = new THREE.Mesh(toy.geometry, mat);
    body.castShadow = body.receiveShadow = true;
    const eyes = makeEyes(EYES[c.shape], toy, eyeMat);
    root.add(body, eyes.lid); scene.add(root);
    const spot = tileSpot[c.name];
    figs.push({
      name: c.name, toy, color, mat, root, eyes, spot, reach: { Atlas: .045, Quill: .045, Pixel: .08 }[c.name] ?? .085, stag: 0, foot: toy.height > .87 ? .13 : .3,
      tileColor: spot && new THREE.Color(spot.c),
      tileLocal: spot && new THREE.Vector3((spot.fx - 32) * TU, (32 - spot.fy) * TU, .3),
      pos: new THREE.Vector3(), yaw: 0, yawV: 0, lx: 0, lxV: 0, ly: 0, lyV: 0, rx: 0, rxV: 0, rz: 0, rzV: 0, sq: 0, sqV: 0, press: 0,
      hopY: 0, hopV: 0, free: null, lid: 1, blink: -1, nextBlink: 1 + Math.random() * 4, glance: null, nextGlance: 0, mood: null,
      shadow: contact(), landed: false,
    });
  }
  const by = Object.fromEntries(figs.map(f => [f.name, f]));
  ['Forge', 'Pixel', 'Scout', 'Atlas', 'Nova', 'Quill', 'Ledger'].forEach((n, i) => { by[n].stag = i / 6; by[n].lane = (i % 2 ? 1 : -1) * (.2 + .12 * i); });

  /* ---- props ---- */
  const PH = 2.4, plinthGeo = {};
  const plinthFor = (w, d) => plinthGeo[w + '/' + d] ??= new RoundedBoxGeometry(w, PH, d, 4, .045);
  const plinths = figs.map(() => { const m = new THREE.Mesh(plinthFor(1.14, 1), stone); m.castShadow = m.receiveShadow = true; scene.add(m); return { m, c: contact(), top: 0, x: 0, z: 0, w: 1, d: 1 }; });
  const dr = .66, db = .045, prof = [[0, -.3], [dr, -.3]].map(p => new THREE.Vector2(...p));
  for (let k = 0; k <= 8; k++) { const a = k / 8 * Math.PI / 2; prof.push(new THREE.Vector2(dr - db + Math.cos(a) * db, .2 - db + Math.sin(a) * db)); }
  prof.push(new THREE.Vector2(0, .2));
  const disc = new THREE.Mesh(new THREE.LatheGeometry(prof, 96), discMat); disc.castShadow = disc.receiveShadow = true;
  scene.add(disc);
  const discC = contact();
  const B = .36, block = new THREE.Group();
  const blockMesh = new THREE.Mesh(new RoundedBoxGeometry(B, B, B, 5, .06), new THREE.MeshStandardMaterial({ color: '#c6c5bf', roughness: .92, clippingPlanes: floorClip, clipShadows: true }));
  blockMesh.castShadow = blockMesh.receiveShadow = true; block.add(blockMesh); scene.add(block);
  const blockC = contact();
  const dots = RELAY.map((n, i) => {
    const g = new THREE.SphereGeometry(.043, 20, 12); g.scale(1, 1, .5);
    const m = new THREE.Mesh(g, new THREE.MeshStandardMaterial({ color: by[n].color, roughness: .6, clippingPlanes: floorClip }));
    m.position.set((i % 2 ? .068 : -.068), (i < 2 ? .068 : -.068), B / 2); block.add(m); return m;
  });
  const stand = new THREE.Mesh(new RoundedBoxGeometry(3.3, 3, 1.5, 4, .06), stone); stand.castShadow = stand.receiveShadow = true;
  const standC = contact();
  const tile = new THREE.Group();
  const r = 14 * TU, h = TILE / 2, sh = new THREE.Shape();
  sh.moveTo(-h + r, -h).lineTo(h - r, -h).absarc(h - r, -h + r, r, -Math.PI / 2, 0).lineTo(h, h - r).absarc(h - r, h - r, r, 0, Math.PI / 2).lineTo(-h + r, h).absarc(-h + r, h - r, r, Math.PI / 2, Math.PI).lineTo(-h, -h + r).absarc(-h + r, -h + r, r, Math.PI, Math.PI * 1.5);
  const tg = new THREE.ExtrudeGeometry(sh, { depth: .2, bevelEnabled: true, bevelThickness: .06, bevelSize: .06, bevelOffset: -.06, bevelSegments: 6, curveSegments: 24 }); tg.translate(0, h, -.2);
  const tileMesh = new THREE.Mesh(tg, tileMat); tileMesh.castShadow = tileMesh.receiveShadow = true; tile.add(tileMesh);
  scene.add(stand, tile);

  /* ---- state ---- */
  let VW = 1, VH = 1, T = 0, target = 0, first = true, layouts = null, drop = 0, asked = 0, askedTo = 0, time = 0, tileKick = 0, tileKickV = 0, intro = reduced ? 9 : 0, holder = -1, frameNo = 0;
  const mouse = { x: 0, y: 0, t: -99 }, ray = new THREE.Vector3(), tmp = new THREE.Vector3(), tmp2 = new THREE.Vector3(), q1 = new THREE.Quaternion(), q2 = new THREE.Quaternion(), eul = new THREE.Euler();
  const api = { onHolder: null, onSettle: null };

  let cap = 2, slow = 16, since = 0;
  function pace(ms) { // if this machine can't hold the frame rate, soften the picture before dropping frames
    if (ms > 200) return; slow += (ms - slow) * .05;
    if (++since > 90 && slow > 22 && renderer.getPixelRatio() > 1) { cap = Math.max(1, renderer.getPixelRatio() - .25); since = 0; slow = 16; resize(); }
  }

  function resize() {
    const dpr = Math.min(devicePixelRatio || 1, small ? 1.5 : 2, cap);
    VW = canvas.clientWidth; VH = canvas.clientHeight;
    renderer.setPixelRatio(dpr); renderer.setSize(VW, VH, false); camera.aspect = VW / VH;
    layouts = KEYS.map(k => { const b = slots[k].getBoundingClientRect(); return (b.width / Math.max(1, b.height) > 1.45 ? WIDE : NARROW)[k]; });
    // ask/app/dl pick by width, their slots are odd shapes
    if (VW >= 900) { layouts[4] = WIDE.ask; } layouts[5] = (VW >= 700 ? WIDE : NARROW).app;
  }

  const view = i => {
    const f = layouts[i].frame, b = slots[KEYS[i]].getBoundingClientRect();
    const ppu = Math.min(b.width / f.w, b.height / f.h) || 1;
    return { d: Math.log(VH / (2 * TAN * ppu)), ox: b.left + b.width / 2 - VW / 2, oy: b.top + b.height / 2 - VH / 2, c: f.c, p: f.pitch };
  };
  function shoot(t) {
    const k = Math.min(KEYS.length - 2, Math.floor(t)), u = soft(span(t - k, .08, .92)), a = view(k), b = u > 0 ? view(k + 1) : a;
    const d = Math.exp(mix(a.d, b.d, u)), p = mix(a.p, b.p, u);
    tmp.set(mix(a.c[0], b.c[0], u), mix(a.c[1], b.c[1], u), mix(a.c[2], b.c[2], u));
    camera.position.set(tmp.x, tmp.y + d * Math.sin(p), tmp.z + d * Math.cos(p)); camera.lookAt(tmp);
    camera.near = Math.max(.5, d - 14); camera.far = d + 26;
    camera.setViewOffset(VW, VH, -mix(a.ox, b.ox, u), -mix(a.oy, b.oy, u), VW, VH);
    camera.updateMatrixWorld();
    key.target.position.set(tmp.x, 0, tmp.z * .5); key.position.set(tmp.x - 4.2, 9.2, tmp.z * .5 + 7.2);
    api.pitch = p;
  }
  /** px on screen -> world point on the plane z = zp */
  function toPlane(px, py, zp, out) {
    ray.set(px / VW * 2 - 1, 1 - py / VH * 2, .5).unproject(camera).sub(camera.position);
    return out.copy(camera.position).addScaledVector(ray, (zp - camera.position.z) / ray.z);
  }
  const project = (v, out) => { out.copy(v).project(camera); out.x = (out.x + 1) / 2 * VW; out.y = (1 - out.y) / 2 * VH; return out; };

  /** Pure function of scroll: where figure i is, mid-hop or standing. */
  function pose(i, t, o) {
    const k = Math.min(KEYS.length - 2, Math.floor(t)), u = t - k, A = layouts[k].figs[i], Z = layouts[k + 1].figs[i];
    const dx = Z.x - A.x, dz = Z.z - A.z, dist = Math.hypot(dx, dz);
    o.sq = 0; o.air = 0; o.lean = 0; o.walk = 0;
    if (dist < .02 && Math.abs(Z.y - A.y) < .02 || u <= 0) { const s = u > .5 ? Z : A; o.x = s.x; o.y = s.y; o.z = s.z; o.yaw = s.yaw; o.ground = s.y; return o; }
    const st = A.y > 0 ? .02 : .04 + figs[i].stag * .2, en = Z.y > 0 ? .98 : st + .72;
    const v = span(u, st, en), n = clamp(Math.round(dist / 1.15), 1, 4), w = v * n, j = Math.min(n - 1, Math.floor(w)), f = w - j;
    const L0 = j === 0 ? A.y : 0, L1 = j === n - 1 ? Z.y : 0, a = clamp((f - .17) / .66), g = (j + a) / n;
    o.x = mix(A.x, Z.x, g); o.z = mix(A.z, Z.z, g);
    o.air = 4 * a * (1 - a) * (.3 + .1 * dist / n + Math.abs(L1 - L0) * .4);
    o.y = mix(L0, L1, soft(a)) + o.air; o.ground = a < .5 ? L0 : L1;
    o.sq = f < .17 ? -.15 * bump(f / .17) : f > .83 ? -.17 * bump((f - .83) / .17) : .07 * bump(a);
    if (v <= 0 || v >= 1) o.sq = 0;
    o.walk = bump(v); o.z += o.walk * figs[i].lane; o.lean = -Math.sign(dx) * Math.min(1, Math.abs(dx)) * .13 * bump(a);
    o.yaw = mix(A.yaw, Z.yaw, soft(v)) + clamp(dx * .5, -.75, .75) * o.walk;
    return o;
  }
  const tossStart = j => .17 + .27 * j, TOSS = .16;
  const blockAt = (i, out) => { const f = layouts[2].figs[figs.indexOf(by[RELAY[i]])]; return out.set(f.x + (f.x < 0 ? .1 : -.1), f.y, f.z + .56); };

  function runBlock(t) {
    const rise = soft(span(t, 1.62, 1.94)) * (1 - soft(span(t, 3.12, 3.34)));
    block.visible = rise > .001; let now = -1; api.toss = null;
    if (block.visible) {
      const r = clamp(t - 2);
      let seg = 0; for (let j = 0; j < 3; j++) if (r >= tossStart(j) + TOSS / 2) seg = j + 1;
      now = seg;
      let done = false;
      for (let j = 0; j < 3; j++) {
        const w = span(r, tossStart(j), tossStart(j) + TOSS);
        if (w > 0 && w < 1) {
          blockAt(j, tmp); blockAt(j + 1, tmp2); const dir = Math.sign(tmp2.x - tmp.x) || (tmp2.x < 0 ? 1 : -1);
          const lift = 4 * w * (1 - w) * (.62 + .1 * Math.abs(tmp2.x - tmp.x));
          block.position.lerpVectors(tmp, tmp2, w); block.position.y += B / 2 + lift; block.position.z += bump(w) * .15; block.rotation.set(0, 0, -dir * TAU * soft(w)); done = true; api.toss = { j, w };
          setContact(blockC, block.position.x, w < .5 ? tmp.y : tmp2.y, block.position.z, B * .4, B * .4, lift, .5);
        }
      }
      if (!done) { blockAt(seg, tmp); block.position.copy(tmp); block.position.y += B / 2 - (1 - rise) * (B + .05); block.rotation.set(0, 0, 0); setContact(blockC, tmp.x, tmp.y, tmp.z, B * .42, B * .42, 0, .55 * rise); }
      dots.forEach((d, j) => { const e = soft(span(r, tossStart(j) - .1, tossStart(j) - .03)); d.position.z = B / 2 - .03 + e * .032; d.visible = e > 0; });
    } else blockC.visible = false;
    if (t < 1.5 || t > 3.5) now = -1;
    if (now !== holder) { holder = now; api.onHolder?.(now); }
  }

  function runPlinths(t) {
    const k = Math.min(KEYS.length - 2, Math.floor(t)), u = t - k;
    figs.forEach((f, i) => {
      const P = plinths[i], A = layouts[k].figs[i], Z = layouts[k + 1].figs[i], same = Math.hypot(A.x - Z.x, A.z - Z.z) < .02;
      const skipA = k === 4 && f.name === 'Forge' || k >= 5 || KEYS[k] === 'ask' && f.name === 'Forge', skipZ = k === 3 && f.name === 'Forge' || k >= 4;
      let s, top;
      if (same) { s = A; top = skipA ? 0 : A.y; }
      else if (u < .45) { s = A; top = skipA ? 0 : A.y * (1 - soft(span(u, .16, .44))); }
      else { s = Z; top = skipZ ? 0 : Z.y * soft(span(u, .46, .76)); }
      P.top = Math.max(0, top); P.x = s.x; P.z = s.z + (s.d > 1.2 ? .3 : 0); P.w = s.w; P.d = s.d;
      P.m.visible = P.top > .004; P.m.geometry = plinthFor(s.w, s.d); P.m.position.set(P.x, P.top - PH / 2, P.z);
      setContact(P.c, P.x, 0, P.z, s.w / 2, s.d / 2, 0, .34 * span(P.top, 0, .2));
    });
    const up = soft(span(t, 3.4, 3.72)) * (1 - soft(span(t, 4.14, 4.4))), F = layouts[4].figs[0];
    disc.visible = up > .002; disc.position.set(F.x, F.y * up - .2, F.z); setContact(discC, F.x, 0, F.z, .56, .56, 0, .4 * up);
    discMat.color.copy(ochre).lerp(stoneC, asked);
    const s = soft(span(t, 5.1, 5.72));
    stand.visible = tile.visible = s > .001;
    const base = (1 - s) * -4.3; stand.position.set(0, base + 1.02 - 1.5, -.55); setContact(standC, 0, 0, -.55, 1.6, .7, 0, .34 * s);
    const settle = outBack(span(drop, .66, .98));
    tile.position.set(0, base + 1.02, -.42 + (1 - settle) * .2);
    tile.rotation.set(mix(-.5, -api.pitch, settle) + tileKick, api.tilt * settle, 0);
    tile.updateMatrixWorld();
  }

  const O = {}, dt0 = 1 / 60;
  const spring = (f, k, to, K, C, dt) => { const v = k + 'V'; f[v] += ((to - f[k]) * K - f[v] * C) * dt; f[k] += f[v] * dt; };
  const support = (x, y, z) => { let s = 0; for (const p of plinths) if (p.top > s && Math.abs(x - p.x) < p.w / 2 + .1 && Math.abs(z - p.z) < p.d / 2 + .1 && y > p.top - .22) s = p.top; return s; };

  function gaze(f, i, o, out) { // what is this one looking at? returns a world point
    if (T > 1.7 && T < 3.15 && block.visible) return out.copy(block.position);
    if (T > 3.4 && T < 4.5) { if (f.name === 'Forge') return out.copy(camera.position).setY(camera.position.y + 2.6); if (time - mouse.t > 1.2) return by.Forge.pos && out.copy(by.Forge.pos).setY(1); }
    if (f.spot && drop > .5 && time - mouse.t > 4) return out.copy(f.pos).add(tmp2.set(0, f.eyes.y, 9));
    if (api.star && api.star !== f && time < api.starUntil) return out.copy(api.star.pos).add(tmp2.set(0, .5, .7));
    if (time - mouse.t < 5) return toPlane(mouse.x, mouse.y, f.pos.z + 2.4, out);
    if (time > f.nextGlance) { f.nextGlance = time + 1.4 + Math.random() * 3.2; f.glance = Math.random() < .68 ? null : figs[Math.random() * 7 | 0]; if (f.glance === f) f.glance = null; }
    return f.glance ? out.copy(f.glance.pos).add(tmp2.set(0, .5, 1.6)) : out.copy(camera.position).setY(f.pos.y + 1);
  }

  function step(dt) {
    time += dt; intro += dt; asked += (askedTo - asked) * (1 - Math.exp(-dt * 7));
    tileKickV += (-tileKick * 210 - tileKickV * 13) * dt; tileKick += tileKickV * dt;
    api.tiltTo = T > 5.8 && time - mouse.t < 5 ? clamp((mouse.x - VW / 2) / VW, -.5, .5) * .22 : 0; api.tilt += (api.tiltTo - api.tilt) * (1 - Math.exp(-dt * 5));
    runPlinths(T); runBlock(T);
    figs.forEach((f, i) => {
      const o = pose(i, T, O), inTile = f.spot && drop > 0;
      // entrance: a short, staggered drop on to the set
      if (intro < 1.6) { const w = intro - .05 - f.stag * .42; if (w < .3) { const a = clamp(w / .3); o.y += (1 - a * a) * .5; o.sq += .06; } else if (!f.arrived) { f.arrived = true; f.sqV -= 3.1; f.rzV += (f.stag - .5) * 2; } }
      let x = o.x, y = o.y, z = o.z, ground = o.ground, walk = o.walk;
      if (f.free) { const p = fly(f, o, dt); x = p.x; y = p.y; z = p.z; ground = support(x, y + .1, z); walk = 1; }
      if (f.hopY > 0 || f.hopV > 0) { f.hopV -= 13 * dt; f.hopY += f.hopV * dt; if (f.hopY <= 0) { f.hopY = 0; f.sqV -= Math.min(4, -f.hopV * 1.1); f.hopV = f.hopV < -2.4 ? -f.hopV * .28 : 0; } }
      y += f.hopY;
      // relay choreography
      if (api.toss) { const { j, w } = api.toss; if (f.name === RELAY[j]) { o.sq += -.12 * bump(w * 4) + .1 * bump((w - .2) * 3); y += .12 * bump(w * 2.6); } if (f.name === RELAY[j + 1]) o.sq += -.13 * bump((w - .8) * 5) * (w > .8 ? 1 : 0); }
      f.pos.set(x, y, z);

      gaze(f, i, o, tmp);
      const ex = tmp.x - x, ey = tmp.y - (y + f.eyes.y), ez = Math.max(.35, tmp.z - z), yawT = clamp(Math.atan2(ex, ez), -1.25, 1.25), pitT = clamp(Math.atan2(ey, Math.hypot(ex, ez)), -.9, .9);
      const star = f.name === 'Forge' && T > 3.6 && T < 4.4, m = f.mood && time < f.mood.until ? f.mood : null;
      spring(f, 'yaw', o.yaw + clamp(yawT * .4, -.42, .42) * (1 - walk), 52, 10.5, dt);
      const lxT = clamp(Math.sin(yawT - f.yaw) * .14, -f.reach, f.reach), lyT = m ? m.ly : star && !askedTo ? .1 : clamp(Math.sin(pitT) * .15, -.075, .085);
      spring(f, 'lx', m?.lx ?? lxT, 300, 27, dt); spring(f, 'ly', lyT, 300, 27, dt);
      spring(f, 'rx', (star && !askedTo ? -.17 : m?.rx ?? -pitT * .1) * (1 - walk), 130, 9, dt);
      spring(f, 'rz', o.lean + (m?.rz ?? 0), 130, 7.5, dt);
      spring(f, 'sq', f.press ? -.2 : 0, 330, f.press ? 26 : 11, dt); f.sq = clamp(f.sq, -.42, .3);

      // eyes
      if (time > f.nextBlink) { f.blink = 0; f.nextBlink = time + (Math.random() < .2 ? .24 : 2.6 + Math.random() * 3.8); }
      if (f.blink >= 0) { f.blink += dt; if (f.blink > .18) f.blink = -1; }
      const working = T >= 1.95 && T <= 3.05 && holder >= 0 && RELAY[holder] === f.name && !api.toss;
      const open = f.press ? .16 : m?.lid ?? (working ? .62 : 1);
      f.lid += (open - f.lid) * (1 - Math.exp(-dt * 24));
      const bl = f.blink < 0 ? 1 : f.blink < .07 ? 1 - f.blink / .07 * .92 : .08 + (f.blink - .07) / .11 * .92;
      const scan = working ? Math.sin(time * 3.5) * .045 : 0;
      place(f, x, y, z, ground, o.sq, scan, f.lid * bl, inTile);
    });
    collide();
  }

  function place(f, x, y, z, ground, sq0, scan, lid, inTile) {
    const root = f.root, s = clamp(sq0 + f.sq, -.45, .32);
    root.position.set(x, y, z); eul.set(f.rx, f.yaw, f.rz, 'YXZ'); root.quaternion.setFromEuler(eul);
    let shadow = 1;
    if (inTile) {
      const n = f.name === 'Nova' ? 0 : f.name === 'Pixel' ? 1 : 2, w = span(drop, .05 + n * .16, .4 + n * .16);
      if (w > 0) {
        const e = clamp((w - .1) / .9), g = e;
        tmp.copy(f.tileLocal).setY(f.tileLocal.y + TILE / 2).applyMatrix4(tile.matrixWorld); tmp2.copy(root.position);
        root.position.lerpVectors(tmp2, tmp, g); root.position.y += 4 * g * (1 - g) * 1.15; root.position.z += bump(g) * .9;
        q1.setFromEuler(eul.set(0, soft(g) * TAU, 0)); q2.copy(root.quaternion).slerp(tile.getWorldQuaternion(new THREE.Quaternion()), soft(span(g, .45, 1))); root.quaternion.copy(q2).multiply(q1);
        f.mat.color.copy(f.color).lerp(f.tileColor, soft(span(g, .3, .62))); shadow = 1 - span(g, 0, .3);
        if (w >= 1 && !f.landed) { f.landed = true; if (!reduced) { f.sqV -= 4.2; tileKickV -= .9; } }
        if (w < 1) f.landed = false;
      } else { f.mat.color.copy(f.color); f.landed = false; }
    } else if (f.spot) { f.mat.color.copy(f.color); f.landed = false; }
    root.scale.set(1 - s * .48, 1 + s, 1 - s * .48);
    const ex = f.eyes.x + f.lx + scan, ey = f.eyes.y + f.ly;
    f.eyes.lid.position.set(ex, ey, f.toy.front(ex, ey) - .004); f.eyes.lid.scale.y = Math.max(.08, lid);
    f.eyes.lid.rotation.y = ex * .35;
    setContact(f.shadow, root.position.x, ground, z, f.foot * (1 - s), .13, Math.max(0, y - ground), .78 * shadow * (layoutHasFloor() ? 1 : 0));
  }
  const layoutHasFloor = () => T < 4.7 || T > 5.2;

  /* fling physics: free flight, bounce, then one clean hop home */
  function fly(f, home, dt) {
    const s = f.free;
    if (s.held) {
      toPlane(s.px, s.py, s.z, tmp); const tx = tmp.x - s.gx, ty = Math.max(support(s.p.x, s.p.y + .3, s.z) + .1, tmp.y - s.gy);
      s.v.x += ((tx - s.p.x) * 260 - s.v.x * 24) * dt; s.v.y += ((ty - s.p.y) * 260 - s.v.y * 24) * dt; s.v.z = 0; s.p.addScaledVector(s.v, dt);
      f.rzV += (clamp(-s.v.x * .09, -.6, .6) - f.rz) * 160 * dt; f.sqV += clamp(s.v.y * .02, -.1, .14) * 200 * dt;
      return s.p;
    }
    if (s.back >= 0) {
      s.back += dt / s.tf; const a = clamp(s.back); tmp2.set(home.x, home.y, home.z);
      s.p.lerpVectors(s.from, tmp2, a); s.p.y += 4 * a * (1 - a) * s.H;
      if (a >= 1) { f.free = null; f.sqV -= 3.2; f.rzV += (Math.random() - .5) * 3; }
      return s.p;
    }
    s.v.y -= 15 * dt; s.p.addScaledVector(s.v, dt);
    if (Math.abs(s.p.x) > s.lim) { s.p.x = Math.sign(s.p.x) * s.lim; s.v.x *= -.45; f.rzV += s.v.x; }
    const g = support(s.p.x, s.p.y + .1, s.p.z);
    if (s.p.y <= g) { s.p.y = g; const hit = -s.v.y; if (hit > .6) { f.sqV -= Math.min(6.5, hit * 1.15); f.rzV -= s.v.x * .9; } s.v.y = hit > 1.3 ? hit * .42 : 0; s.v.x *= hit > .6 ? .62 : Math.exp(-dt * 9); s.v.z *= .6; }
    if (s.p.y <= g + .01 && Math.hypot(s.v.x, s.v.z) < .25 && Math.abs(s.v.y) < .2) s.rest += dt;
    if (s.rest > .32 || Math.abs(T - s.T) > .12) goHome(f, home);
    return s.p;
  }
  function goHome(f, home) {
    const s = f.free, d = Math.hypot(home.x - s.p.x, home.z - s.p.z); s.from = s.p.clone(); s.back = 0; s.tf = .36 + .09 * d; s.H = .3 + .12 * d + Math.abs(home.y - s.p.y) * .4; f.sqV -= 1.5;
  }
  function collide() {
    for (const a of figs) if (a.free) for (const b of figs) if (b !== a) {
      const dx = b.pos.x - a.pos.x, dz = b.pos.z - a.pos.z, d = Math.hypot(dx, dz);
      if (d < .78 && Math.abs(b.pos.y - a.pos.y) < .66 && d > .001) {
        const dir = Math.sign(dx) || 1; if (!a.free.held && a.free.back < 0) a.free.p.x -= dir * (.78 - d) * .12;
        const hit = Math.min(3, Math.abs(a.free.v.x) + .4);
        if (time - (b.bumped || -9) > .22) { b.bumped = time; b.rzV -= dir * hit * 1.5; b.sqV -= hit * .7; b.hopV = Math.max(b.hopV, hit * .55); b.nextBlink = time; if (!a.free.held) { a.free.v.x = -dir * hit * .45; a.rzV += dir * hit; } }
      }
    }
  }

  /* ---- pokes: real buttons that sit exactly over each toy ---- */
  const pokes = figs.map(f => {
    const b = document.createElement('button'); b.type = 'button'; b.setAttribute('aria-label', `Poke ${f.name}`); pokeLayer.append(b);
    let id = null, sx = 0, sy = 0, moved = false, hist = [];
    b.addEventListener('pointerdown', e => {
      if (id !== null || e.button > 0) return; id = e.pointerId; sx = e.clientX; sy = e.clientY; moved = false; hist = [[e.clientX, e.clientY, performance.now()]];
      if (!reduced) { f.press = 1; api.star = f; api.starUntil = time + 2; } wake();
    });
    b.addEventListener('pointerenter', e => { if (e.pointerType === 'mouse' && !reduced && !f.free && id === null) { f.sqV -= .9; f.nextBlink = time; } });
    b.addEventListener('pointermove', e => {
      if (e.pointerId !== id || reduced) return; const x = e.clientX, y = e.clientY;
      if (!moved && Math.hypot(x - sx, y - sy) > 7) {
        moved = true; b.setPointerCapture(id); f.press = 0; toPlane(sx, sy, f.pos.z, tmp);
        f.free = { held: true, p: f.pos.clone(), v: new THREE.Vector3(), z: f.pos.z, gx: tmp.x - f.pos.x, gy: tmp.y - f.pos.y, px: x, py: y, back: -1, rest: 0, T, lim: layouts[Math.round(T)].frame.w / 2 - .4 }; f.hopY = f.hopV = 0;
      }
      if (moved && f.free) { f.free.px = x; f.free.py = y; hist.push([x, y, performance.now()]); if (hist.length > 6) hist.shift(); }
    });
    const up = e => {
      if (e.pointerId !== id) return; id = null; f.press = 0; api.starUntil = time + 1.4;
      if (moved && f.free) {
        const [x0, y0, t0] = hist[0], [x1, y1, t1] = hist.at(-1), s = f.free; s.held = false; s.T = T; b.dataset.dragged = '1'; setTimeout(() => delete b.dataset.dragged);
        if (performance.now() - t1 < 90 && t1 > t0) { toPlane(x0, y0, s.z, tmp); toPlane(x1, y1, s.z, tmp2); const k = 1000 / (t1 - t0); s.v.set(clamp((tmp2.x - tmp.x) * k, -9, 9), clamp((tmp2.y - tmp.y) * k, -6, 7), 0); f.rzV -= s.v.x * .8; }
      }
    };
    b.addEventListener('pointerup', up); b.addEventListener('pointercancel', up);
    b.addEventListener('click', e => { if (!b.dataset.dragged) poke(f, e.detail ? e.clientX : null); });
    return b;
  });
  function poke(f, px) {
    if (reduced) return; api.star = f; api.starUntil = time + 1.6; f.nextBlink = time;
    let side = Math.random() - .5; if (px !== null) { project(f.pos, tmp); side = clamp((tmp.x - px) / 60, -1, 1); }
    f.sqV -= 1.2; f.hopV = Math.max(f.hopV, 2.5); f.rzV -= side * 5; f.yawV += side * 6; wake();
  }
  function layPokes(on) {
    if (!on) return;
    figs.forEach((f, i) => {
      const b = pokes[i]; project(tmp2.copy(f.pos), tmp); const y0 = tmp.y, x = tmp.x; project(tmp2.set(f.pos.x, f.pos.y + f.toy.height, f.pos.z), tmp);
      const h = Math.max(44, y0 - tmp.y), w = Math.max(44, h * (f.name === 'Pixel' ? 1.45 : f.name === 'Scout' ? 1.15 : 1));
      if (Math.abs((b._h || 0) - h) > 2) { b._h = h; b.style.width = w + 'px'; b.style.height = h + 'px'; }
      b.style.transform = `translate(${(x - w / 2).toFixed(1)}px,${(y0 - h).toFixed(1)}px)`; b.style.zIndex = Math.round(f.pos.z * 10) + 30;
    });
  }

  /* ---- loop ---- */
  let raf = 0, last = 0, visible = true, pokesOn = true, disposed = false;
  function tick(now) {
    raf = 0; if (disposed || document.hidden || !visible) return;
    if (last && !reduced) pace(now - last);
    const dt = Math.min(1 / 24, last ? (now - last) / 1000 : dt0); last = now;
    if (reduced) { T = target; intro = 9; drop = T > 5.5 ? 1 : 0; for (let i = 0; i < 90; i++) { shoot(T); step(1 / 60); } }
    else {
      // the scenes play at their own pace, so nobody is ever left hanging mid-hop when scrolling stops
      const gap = target - T, far = Math.abs(gap), relay = T >= 2 && T <= 3 && target >= 2 && target <= 3;
      const pace = relay ? .33 * (1 + Math.max(0, far - .3) * 5) : .8 * (1 + Math.max(0, far - 1) * 1.7);
      T = far <= pace * dt ? target : T + Math.sign(gap) * pace * dt;
      if (first) T = target; shoot(T); step(dt / 2); step(dt / 2);
    }
    layPokes(pokesOn); renderer.render(scene, camera); frameNo++;
    if (first) { first = false; onReady?.(); }
    if (!reduced) raf = requestAnimationFrame(tick);
  }
  function wake() { if (!raf && !disposed && visible && !document.hidden) { last = 0; raf = requestAnimationFrame(tick); } }
  const onMove = e => { if (e.pointerType === 'touch') return; mouse.x = e.clientX; mouse.y = e.clientY; mouse.t = time; };
  const onVis = () => wake(), onSize = () => { resize(); wake(); };
  if (!reduced) addEventListener('pointermove', onMove, { passive: true });
  document.addEventListener('visibilitychange', onVis);
  api.tilt = 0; api.pitch = .1;

  Object.assign(api, {
    resize: onSize, wake,
    setTarget(t) {
      target = clamp(t, 0, 5.9999);
      if (!reduced && !first && Math.abs(target - T) > 2.2) { // a jump link, not a scroll: cut to the scene and fade it up
        T = target; figs.forEach(f => { f.free = null; });
        canvas.style.transition = 'none'; canvas.style.opacity = 0; canvas.offsetWidth; canvas.style.transition = ''; canvas.style.opacity = '';
      }
      wake();
    },
    setPokes(on) { pokesOn = on; },
    setVisible(v) { if (v === visible) return; visible = v; if (v) T = target; canvas.style.visibility = v ? '' : 'hidden'; canvas.dataset.active = v; wake(); },
    info: renderer.info,
    hop(name, v = 2.9) { const f = by[name]; if (f && !reduced) { f.hopV = v; f.sqV -= 1.6; } },
    answer(kind) { // the approval card talking back to Forge
      const f = by.Forge; askedTo = kind === 'again' ? 0 : 1; f.mood = null;
      if (reduced) { asked = askedTo; return wake(); }
      if (kind === 'deny') { f.mood = { until: time + 1.9, ly: -.07, lx: .03, rx: .1, rz: -.05, lid: .5 }; f.sqV -= 1.6; }
      else if (kind !== 'again') { f.hopV = 3.6; f.sqV -= 2.4; f.yawV += 5; ['Scout', 'Atlas', 'Quill', 'Nova', 'Pixel', 'Ledger'].forEach((n, i) => setTimeout(() => api.hop(n, 1.9), 260 + i * 70)); }
      else f.sqV -= 1.4;
    },
    /** resting screen spots under each named figure, for the HTML labels */
    spots(k, names) {
      const keep = T; shoot(k); const out = names.map(n => { const p = layouts[k].figs[figs.indexOf(by[n])]; const cx = project(tmp2.set(p.x, p.y, p.z), tmp).x; project(tmp2.set(p.x, p.y, p.z + (p.d > 1.2 && p.y > 0 ? 1.12 : k === 2 ? .92 : .42)), tmp); return { x: cx, y: tmp.y }; });
      shoot(keep); return out;
    },
    dispose() {
      disposed = true; cancelAnimationFrame(raf); removeEventListener('pointermove', onMove); document.removeEventListener('visibilitychange', onVis);
      scene.traverse(o => { o.geometry?.dispose(); o.material?.dispose?.(); }); env.dispose(); key.shadow.map?.dispose(); renderer.dispose(); pokeLayer.replaceChildren();
    },
  });
  Object.defineProperties(api, { drop: { get: () => drop, set: v => { drop = v; wake(); } }, T: { get: () => T }, frames: { get: () => frameNo } });
  canvas.addEventListener('webglcontextlost', e => { e.preventDefault(); api.onLost?.(); }, { once: true });
  resize();
  return api;
}
