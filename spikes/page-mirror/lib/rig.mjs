// Brings up the whole rig: fixtures, the "Mac" Chrome with the agent's page, the relay, and the mobile-emulated
// "phone" Chrome showing the replica. Spike code, not shipped.
import { writeFileSync, mkdirSync } from "node:fs";
import { launchChrome, openPage } from "./cdp.mjs";
import { startFixtures } from "../fixtures/server.mjs";
import { startRelay } from "../relay.mjs";

export const UA = "Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/151.0.0.0 Safari/537.36";
export const PHONE = { width: 412, height: 915, deviceScaleFactor: 2.625, mobile: true };
export const PHONE_UA = "Mozilla/5.0 (Linux; Android 15; Pixel 9) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/151.0.0.0 Mobile Safari/537.36 TjommiePhone";
export const sleep = (ms) => new Promise((r) => setTimeout(r, ms));

export async function rig({ out, clip, log = () => {} }) {
  mkdirSync(out, { recursive: true });
  const fixtures = startFixtures({ clip });
  const mac = await launchChrome({ name: "mac", width: 1280, height: 800 });
  const page = await openPage(mac.cdp);
  await page.send("Network.setUserAgentOverride", { userAgent: UA });
  await page.send("Emulation.setDeviceMetricsOverride", { width: 1280, height: 800, deviceScaleFactor: 1, mobile: false });
  const relay = await startRelay({ cdp: mac.cdp, page, log });

  const phoneBrowser = await launchChrome({ name: "phone", width: 412, height: 915 });
  const phone = await openPage(phoneBrowser.cdp);
  await phone.send("Page.enable");
  await phone.send("Runtime.enable");
  await phone.send("Network.setUserAgentOverride", { userAgent: PHONE_UA });
  await phone.send("Emulation.setDeviceMetricsOverride", PHONE);
  await phone.send("Emulation.setTouchEmulationEnabled", { enabled: true, maxTouchPoints: 5 });

  const evalPhone = async (expr) => (await phone.send("Runtime.evaluate", { expression: expr, returnByValue: true, awaitPromise: true })).result.value;
  const evalMac = async (expr) => (await page.send("Runtime.evaluate", { expression: expr, returnByValue: true, awaitPromise: true })).result.value;

  async function navigateMac(url, waitMs = 2500) {
    const loaded = mac.cdp.once("Page.loadEventFired", (_p, s) => s === page.sessionId, 30000).catch(() => null);
    await page.send("Page.navigate", { url });
    await loaded;
    await sleep(waitMs);
  }
  async function openPhone(mode = "desktop") {
    const loaded = phoneBrowser.cdp.once("Page.loadEventFired", (_p, s) => s === phone.sessionId, 30000).catch(() => null);
    await phone.send("Page.navigate", { url: relay.phoneUrl(mode) });
    await loaded;
    for (let i = 0; i < 100; i++) { if (await evalPhone("window.__phone && __phone.ready()")) break; await sleep(100); }
    await sleep(800);
  }
  async function shot(target, file) {
    const r = await target.send("Page.captureScreenshot", { format: "jpeg", quality: 70 });
    writeFileSync(file, Buffer.from(r.data, "base64"));
  }
  async function tapPhone(x, y) {
    await phone.send("Input.dispatchTouchEvent", { type: "touchStart", touchPoints: [{ x, y }] });
    await phone.send("Input.dispatchTouchEvent", { type: "touchEnd", touchPoints: [] });
  }
  return {
    fixtures, mac, page, relay, phoneBrowser, phone, evalPhone, evalMac, navigateMac, openPhone, shot, tapPhone,
    close: async () => { relay.close(); fixtures.close(); await mac.close(); await phoneBrowser.close(); },
  };
}

export function writeJson(file, v) { writeFileSync(file, JSON.stringify(v, null, 2)); }
