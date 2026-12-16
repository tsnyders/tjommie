// Minimal Chrome launcher and CDP client (flattened sessions). Spike code, not shipped.
import { spawn } from "node:child_process";
import { mkdtempSync, readFileSync, existsSync, rmSync } from "node:fs";
import { tmpdir, homedir } from "node:os";
import { join } from "node:path";

export function findChrome() {
  if (process.env.SP8_CHROME) return process.env.SP8_CHROME;
  const candidates = [
    join(homedir(), ".cache/ms-playwright/chromium-1234/chrome-linux64/chrome"),
  ];
  const hit = candidates.find((c) => existsSync(c));
  if (!hit) throw new Error("No Chrome found: set SP8_CHROME");
  return hit;
}

export async function launchChrome({ name, width = 1280, height = 800, extraArgs = [] }) {
  const profile = mkdtempSync(join(tmpdir(), `sp8-${name}-`));
  const args = [
    `--user-data-dir=${profile}`, "--remote-debugging-port=0", "--headless=new",
    "--no-first-run", "--no-default-browser-check", "--disable-background-timer-throttling",
    "--disable-backgrounding-occluded-windows", "--disable-renderer-backgrounding",
    `--window-size=${width},${height}`, "--autoplay-policy=no-user-gesture-required",
    "--site-per-process", "--no-sandbox", ...extraArgs, "about:blank",
  ];
  const proc = spawn(findChrome(), args, { stdio: ["ignore", "ignore", "pipe"] });
  proc.stderr.on("data", () => {});
  const portFile = join(profile, "DevToolsActivePort");
  for (let i = 0; i < 200 && !existsSync(portFile); i++) await new Promise((r) => setTimeout(r, 25));
  const [port, path] = readFileSync(portFile, "utf8").trim().split("\n");
  const cdp = await Cdp.connect(`ws://127.0.0.1:${port}${path}`);
  return { proc, cdp, close: async () => { try { await cdp.send("Browser.close"); } catch {} proc.kill(); rmSync(profile, { recursive: true, force: true }); } };
}

export class Cdp {
  #ws; #id = 0; #pending = new Map(); #listeners = new Map();
  static connect(url) {
    return new Promise((resolve, reject) => {
      const ws = new WebSocket(url);
      ws.onopen = () => resolve(new Cdp(ws));
      ws.onerror = (e) => reject(e);
    });
  }
  constructor(ws) {
    this.#ws = ws;
    ws.onmessage = (m) => {
      const msg = JSON.parse(m.data);
      if (msg.id !== undefined) {
        const p = this.#pending.get(msg.id);
        this.#pending.delete(msg.id);
        if (!p) return;
        if (msg.error) p.reject(new Error(`${p.method}: ${msg.error.message}`)); else p.resolve(msg.result);
      } else {
        for (const fn of this.#listeners.get(msg.method) ?? []) fn(msg.params, msg.sessionId);
        for (const fn of this.#listeners.get("*") ?? []) fn(msg.method, msg.params, msg.sessionId);
      }
    };
  }
  send(method, params = {}, sessionId) {
    const id = ++this.#id;
    this.#ws.send(JSON.stringify({ id, method, params, ...(sessionId ? { sessionId } : {}) }));
    return new Promise((resolve, reject) => this.#pending.set(id, { resolve, reject, method }));
  }
  on(method, fn) {
    if (!this.#listeners.has(method)) this.#listeners.set(method, []);
    this.#listeners.get(method).push(fn);
    return () => { const l = this.#listeners.get(method); l.splice(l.indexOf(fn), 1); };
  }
  once(method, pred = () => true, timeout = 15000) {
    return new Promise((resolve, reject) => {
      const t = setTimeout(() => { off(); reject(new Error(`timeout waiting for ${method}`)); }, timeout);
      const off = this.on(method, (p, s) => { if (pred(p, s)) { clearTimeout(t); off(); resolve(p); } });
    });
  }
}

// Open a page target and attach to it with a flattened session.
export async function openPage(cdp, url = "about:blank") {
  const { targetId } = await cdp.send("Target.createTarget", { url });
  const { sessionId } = await cdp.send("Target.attachToTarget", { targetId, flatten: true });
  return { targetId, sessionId, send: (m, p) => cdp.send(m, p, sessionId) };
}
