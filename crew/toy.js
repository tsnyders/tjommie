// Turns a flat Tjommie body path into a soft vinyl toy: an exact rounded extrusion of the
// outline (signed distance field, meshed with surface nets), so the silhouette is the app's own.
import * as THREE from 'three';

export const U = 1 / 40; // one world unit = the 40 px box the shapes are drawn in

function outline(d, per = 22) {
  const t = d.match(/[A-Za-z]|-?\d*\.?\d+/g), pts = [];
  let i = 0, x = 0, y = 0, c = '';
  const n = () => parseFloat(t[i++]);
  while (i < t.length) {
    if (/[A-Za-z]/.test(t[i])) c = t[i++];
    if (c === 'M') { x = n(); y = n(); c = 'L'; pts.push([x, y]); }
    else if (c === 'L') { x = n(); y = n(); pts.push([x, y]); }
    else if (c === 'H') { x = n(); pts.push([x, y]); }
    else if (c === 'V') { y = n(); pts.push([x, y]); }
    else if (c === 'C') {
      const [a, b, e, f, g, h] = [n(), n(), n(), n(), n(), n()];
      for (let k = 1; k <= per; k++) {
        const s = k / per, r = 1 - s;
        pts.push([r * r * r * x + 3 * r * r * s * a + 3 * r * s * s * e + s * s * s * g,
                  r * r * r * y + 3 * r * r * s * b + 3 * r * s * s * f + s * s * s * h]);
      }
      x = g; y = h;
    } else if (c === 'Z' || c === 'z') { /* closed below */ }
  }
  return pts;
}

/** Returns { geometry, front(x,y) } with the origin at the middle of the foot. */
export function makeToy(path, { depth = 0.27, round = 0.2, dome = 0.055, res = 76 } = {}) {
  const raw = outline(path);
  const maxY = Math.max(...raw.map(p => p[1]));
  const P = raw.map(([x, y]) => [(x - 20) * U, (maxY - y) * U]);
  const xs = P.map(p => p[0]), ys = P.map(p => p[1]);
  const x0 = Math.min(...xs) - 0.05, x1 = Math.max(...xs) + 0.05, y0 = -0.05, y1 = Math.max(...ys) + 0.05;
  const cell = Math.max(x1 - x0, y1 - y0) / res;
  const nx = Math.ceil((x1 - x0) / cell) + 1, ny = Math.ceil((y1 - y0) / cell) + 1;
  const zm = depth + dome + 0.04, nz = Math.ceil(2 * zm / cell) + 1;
  // 2D signed distance to the outline
  let D = new Float32Array(nx * ny);
  for (let j = 0; j < ny; j++) for (let i = 0; i < nx; i++) {
    const px = x0 + i * cell, py = y0 + j * cell;
    let best = 1e9, inside = false;
    for (let a = 0, b = P.length - 1; a < P.length; b = a++) {
      const ax = P[a][0], ay = P[a][1], bx = P[b][0], by = P[b][1];
      const ex = bx - ax, ey = by - ay, wx = px - ax, wy = py - ay, l = ex * ex + ey * ey;
      const t = l ? Math.min(1, Math.max(0, (wx * ex + wy * ey) / l)) : 0;
      const dx = wx - ex * t, dy = wy - ey * t, q = dx * dx + dy * dy;
      if (q < best) best = q;
      if ((ay > py) !== (by > py) && px < ((bx - ax) * (py - ay)) / (by - ay) + ax) inside = !inside;
    }
    D[j * nx + i] = (inside ? -1 : 1) * Math.sqrt(best);
  }
  // soften the creases on the inside only, the rim stays exact
  let S = D;
  for (let k = 0; k < 10; k++) {
    const N = new Float32Array(S);
    for (let j = 1; j < ny - 1; j++) for (let i = 1; i < nx - 1; i++) {
      const o = j * nx + i;
      N[o] = (S[o] * 2 + S[o - 1] + S[o + 1] + S[o - nx] + S[o + nx]) / 6;
    }
    S = N;
  }
  for (let o = 0; o < D.length; o++) {
    const t = Math.min(1, Math.max(0, (-D[o] - 0.02) / 0.1));
    D[o] += (S[o] - D[o]) * t * t * (3 - 2 * t);
  }
  const d2 = (x, y) => {
    const u = Math.min(nx - 1.001, Math.max(0, (x - x0) / cell)), v = Math.min(ny - 1.001, Math.max(0, (y - y0) / cell));
    const i = u | 0, j = v | 0, a = u - i, b = v - j, o = j * nx + i;
    return (D[o] * (1 - a) + D[o + 1] * a) * (1 - b) + (D[o + nx] * (1 - a) + D[o + nx + 1] * a) * b;
  };
  const cy = y1 / 2;
  const half = (x, y) => depth + dome * Math.max(0, 1 - (x * x + (y - cy) * (y - cy)) / 0.25);
  const f = (x, y, z) => {
    const a = d2(x, y) + round, b = Math.abs(z) - half(x, y) + round;
    return Math.min(Math.max(a, b), 0) + Math.hypot(Math.max(a, 0), Math.max(b, 0)) - round;
  };
  // surface nets
  const V = new Float32Array(nx * ny * nz), id = (i, j, k) => (k * ny + j) * nx + i;
  for (let k = 0; k < nz; k++) for (let j = 0; j < ny; j++) for (let i = 0; i < nx; i++)
    V[id(i, j, k)] = f(x0 + i * cell, y0 + j * cell, -zm + k * cell);
  const pos = [], idx = [], vert = new Int32Array(nx * ny * nz).fill(-1);
  const C = [[0,0,0],[1,0,0],[0,1,0],[1,1,0],[0,0,1],[1,0,1],[0,1,1],[1,1,1]];
  const E = [[0,1],[2,3],[4,5],[6,7],[0,2],[1,3],[4,6],[5,7],[0,4],[1,5],[2,6],[3,7]];
  const val = new Float32Array(8);
  for (let k = 0; k < nz - 1; k++) for (let j = 0; j < ny - 1; j++) for (let i = 0; i < nx - 1; i++) {
    let m = 0;
    for (let c = 0; c < 8; c++) { val[c] = V[id(i + C[c][0], j + C[c][1], k + C[c][2])]; if (val[c] < 0) m |= 1 << c; }
    if (m === 0 || m === 255) continue;
    let x = 0, y = 0, z = 0, n = 0;
    for (const [a, b] of E) if ((val[a] < 0) !== (val[b] < 0)) {
      const t = val[a] / (val[a] - val[b]);
      x += C[a][0] + (C[b][0] - C[a][0]) * t; y += C[a][1] + (C[b][1] - C[a][1]) * t; z += C[a][2] + (C[b][2] - C[a][2]) * t; n++;
    }
    vert[id(i, j, k)] = pos.length / 3;
    pos.push(x0 + (i + x / n) * cell, y0 + (j + y / n) * cell, -zm + (k + z / n) * cell);
  }
  const quad = (a, b, c, d, flip) => flip ? idx.push(a, c, b, a, d, c) : idx.push(a, b, c, a, c, d);
  for (let k = 1; k < nz - 1; k++) for (let j = 1; j < ny - 1; j++) for (let i = 1; i < nx - 1; i++) {
    const s = V[id(i, j, k)] < 0;
    if (s !== V[id(i + 1, j, k)] < 0) quad(vert[id(i, j - 1, k - 1)], vert[id(i, j, k - 1)], vert[id(i, j, k)], vert[id(i, j - 1, k)], !s);
    if (s !== V[id(i, j + 1, k)] < 0) quad(vert[id(i - 1, j, k - 1)], vert[id(i - 1, j, k)], vert[id(i, j, k)], vert[id(i, j, k - 1)], !s);
    if (s !== V[id(i, j, k + 1)] < 0) quad(vert[id(i - 1, j - 1, k)], vert[id(i, j - 1, k)], vert[id(i, j, k)], vert[id(i - 1, j, k)], !s);
  }
  const nrm = new Float32Array(pos.length), h = cell * 1.3;
  for (let o = 0; o < pos.length; o += 3) {
    let gx, gy, gz;
    for (let it = 0; it < 3; it++) { // pull each vertex onto the true surface
      const x = pos[o], y = pos[o + 1], z = pos[o + 2];
      gx = f(x + h, y, z) - f(x - h, y, z); gy = f(x, y + h, z) - f(x, y - h, z); gz = f(x, y, z + h) - f(x, y, z - h);
      const l = Math.hypot(gx, gy, gz) || 1; gx /= l; gy /= l; gz /= l;
      if (it === 2) break;
      const e = f(x, y, z); pos[o] -= gx * e; pos[o + 1] -= gy * e; pos[o + 2] -= gz * e;
    }
    nrm[o] = gx; nrm[o + 1] = gy; nrm[o + 2] = gz;
  }
  const geometry = new THREE.BufferGeometry();
  geometry.setAttribute('position', new THREE.Float32BufferAttribute(pos, 3));
  geometry.setAttribute('normal', new THREE.BufferAttribute(nrm, 3));
  geometry.setIndex(idx);
  geometry.computeBoundingSphere();
  return { geometry, front: half, maxY, height: y1 - 0.05 };
}

/** Two slanted, round-capped strokes in the toy's own space. The group scales in y to blink. */
export function makeEyes(eyes, toy, material) {
  const lid = new THREE.Group(), r = 1.5 * U;
  let mx = 0, my = 0;
  for (const [ax, ay, bx, by] of eyes) { mx += (ax + bx) / 4; my += (ay + by) / 4; }
  const c = new THREE.Vector2((mx - 20) * U, (toy.maxY - my) * U);
  for (const [ax, ay, bx, by] of eyes) {
    const len = Math.hypot(bx - ax, by - ay) * U;
    const g = new THREE.CapsuleGeometry(r, len, 10, 22); g.scale(1, 1, 0.62);
    const m = new THREE.Mesh(g, material);
    m.position.set(((ax + bx) / 2 - 20) * U - c.x, (toy.maxY - (ay + by) / 2) * U - c.y, 0);
    m.rotation.z = Math.atan2(ax - bx, by - ay) * -1;
    m.receiveShadow = false;
    lid.add(m);
  }
  return { lid, x: c.x, y: c.y };
}
