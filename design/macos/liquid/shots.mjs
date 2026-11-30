// Takes the preview's screenshots into shots/, full page, in Chrome. Playwright is found through NODE_PATH:
//   NODE_PATH=<folder holding the playwright package> node design/macos/liquid/shots.mjs
import { createRequire } from "node:module";
import { dirname, join } from "node:path";
import { fileURLToPath, pathToFileURL } from "node:url";

const here = dirname(fileURLToPath(import.meta.url));
const { chromium } = createRequire(import.meta.url)("playwright");
const page = pathToFileURL(join(here, "index.html")).href;
const SHOTS = [
  ...["light", "dark"].flatMap((theme) => [[1440, 900], [2880, 1800]].map(([w, h]) => [`${w}x${h}-${theme}`, w, h, `theme=${theme}`])),
  // The alternatives the owner judges: ink filled buttons and the time inside the bubble.
  ["2880x1800-dark-ink-time-inside", 2880, 1800, "theme=dark&accent=ink&bubbles=inside"],
  ["2880x1800-light-ink-time-inside", 2880, 1800, "theme=light&accent=ink&bubbles=inside"],
];

const browser = await chromium.launch({ channel: "chrome" });
for (const [name, width, height, hash] of SHOTS) {
  const tab = await browser.newPage({ viewport: { width, height } });
  await tab.goto(`${page}#${hash}`);
  await tab.evaluate(() => document.fonts.ready);
  await tab.waitForTimeout(300);
  await tab.screenshot({ path: join(here, "shots", `${name}.png`), fullPage: true });
  await tab.close();
  console.log(`shots/${name}.png`);
}
await browser.close();
