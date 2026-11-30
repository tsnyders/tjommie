// Takes the preview's screenshots into shots/, full page, in Chrome. Playwright is found through NODE_PATH:
//   NODE_PATH=<folder holding the playwright package> node design/macos/spacing/shots.mjs
import { createRequire } from "node:module";
import { dirname, join } from "node:path";
import { fileURLToPath, pathToFileURL } from "node:url";

const here = dirname(fileURLToPath(import.meta.url));
const { chromium } = createRequire(import.meta.url)("playwright");
const page = pathToFileURL(join(here, "index.html")).href;
const SHOTS = [
  ["2880x1800-dark", 2880, 1800, "theme=dark&layout=side"],
  ["2880x1800-light", 2880, 1800, "theme=light&layout=side"],
  // A 640 pt window scrolled to the newest message (the thread clips under the header) and a PC name too long for the foot.
  ["2880x1800-scrolled-640pt-long-pc-name-dark", 2880, 1800, "theme=dark&layout=side&h=scrolled&pc=long"],
  ...["today", "comfortable", "compact"].flatMap((column) => ["dark", "light"].map((theme) =>
    [`1440x900-${column}-${theme}`, 1440, 900, `theme=${theme}&layout=single&show=${column}`])),
  // A full-width 1440 pt window, as on the owner's MacBook: where the 520 pt bubble cap wraps a long message.
  ...["today", "comfortable", "compact"].map((column) =>
    [`1920x1200-${column}-1440pt-window-dark`, 1920, 1200, `theme=dark&layout=single&show=${column}&w=1440`]),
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
