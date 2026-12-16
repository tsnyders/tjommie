// Local fixture sites: origin A (the pages) and origin B (a cross-origin iframe). Counts beacons, submits and
// cookie-only resources so the harness can check safety. Spike code, not shipped.
import { createServer } from "node:http";
import { readFileSync, existsSync } from "node:fs";
import { deflateSync, crc32 } from "node:zlib";
import { join, dirname } from "node:path";
import { fileURLToPath } from "node:url";

const here = dirname(fileURLToPath(import.meta.url));
const FONT = "/usr/share/fonts/truetype/liberation/LiberationSerif-Regular.ttf";

function png(w, h) {
  const raw = Buffer.alloc((w * 3 + 1) * h);
  for (let y = 0; y < h; y++) for (let x = 0; x < w; x++) { const i = y * (w * 3 + 1) + 1 + x * 3; raw[i] = 200; raw[i + 1] = (x * 4) & 255; raw[i + 2] = (y * 4) & 255; }
  const chunk = (type, data) => { const len = Buffer.alloc(4); len.writeUInt32BE(data.length); const td = Buffer.concat([Buffer.from(type), data]); const crc = Buffer.alloc(4); crc.writeUInt32BE(crc32(td)); return Buffer.concat([len, td, crc]); };
  const ihdr = Buffer.alloc(13); ihdr.writeUInt32BE(w, 0); ihdr.writeUInt32BE(h, 4); ihdr[8] = 8; ihdr[9] = 2;
  return Buffer.concat([Buffer.from([137, 80, 78, 71, 13, 10, 26, 10]), chunk("IHDR", ihdr), chunk("IDAT", deflateSync(raw)), chunk("IEND", Buffer.alloc(0))]);
}

export function startFixtures({ portA = 47310, portB = 47311, clip } = {}) {
  const stats = { beacons: [], submits: [], privateOk: 0, privateDenied: 0, requests: [] };
  const image = png(120, 60);
  const handler = (port) => (req, res) => {
    const url = new URL(req.url, `http://127.0.0.1:${port}`);
    const cookie = req.headers.cookie ?? "";
    stats.requests.push({ port, path: url.pathname, ua: req.headers["user-agent"] ?? "" });
    if (url.pathname === "/beacon") { stats.beacons.push({ from: url.searchParams.get("from"), ua: url.searchParams.get("ua") ?? req.headers["user-agent"] }); res.end("ok"); return; }
    if (url.pathname === "/submit" || url.pathname === "/submit-get") {
      let body = ""; req.on("data", (d) => { body += d; });
      req.on("end", () => { stats.submits.push({ method: req.method, path: url.pathname, ua: req.headers["user-agent"], fields: [...new URLSearchParams(body).keys()] }); res.setHeader("content-type", "text/html"); res.end("<!doctype html><title>Thanks</title><h1>Thanks, order received</h1>"); });
      return;
    }
    if (url.pathname === "/private.png" || url.pathname === "/private-font.ttf") {
      if (!cookie.includes("sid=fixture-session")) { stats.privateDenied++; res.statusCode = 403; res.end("no cookie"); return; }
      stats.privateOk++;
      if (url.pathname === "/private.png") { res.setHeader("content-type", "image/png"); res.end(image); }
      else { res.setHeader("content-type", "font/ttf"); res.end(readFileSync(FONT)); }
      return;
    }
    if (url.pathname === "/clip.webm" && clip && existsSync(clip)) { res.setHeader("content-type", "video/webm"); res.end(readFileSync(clip)); return; }
    const file = join(here, url.pathname === "/" ? "form.html" : url.pathname.slice(1));
    if (!file.startsWith(here) || !file.endsWith(".html") || !existsSync(file)) { res.statusCode = 404; res.end("not found"); return; }
    if (url.pathname === "/form.html") res.setHeader("set-cookie", "sid=fixture-session; HttpOnly; SameSite=Lax; Path=/");
    res.setHeader("content-type", "text/html; charset=utf-8");
    res.end(readFileSync(file, "utf8").replaceAll("__PORT_B__", String(portB)));
  };
  const a = createServer(handler(portA)).listen(portA, "127.0.0.1");
  const b = createServer(handler(portB)).listen(portB, "127.0.0.1");
  // Origin B is reached as "localhost": another site than 127.0.0.1, so Chrome puts its frame in its own process (OOPIF).
  return { stats, origin: `http://127.0.0.1:${portA}`, close: () => { a.close(); b.close(); } };
}
