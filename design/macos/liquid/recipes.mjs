// Kiln's Liquid Glass recipes: what GPUI draws, per mode. ONE source for the design page (build.mjs here), for
// kiln-tokens.json (../glass/build.mjs writes them under "liquid") and, through scripts/aegis-theme.ts, for the app's
// kiln.json. Change a value here, then run both builds from the repo root:
//   node design/macos/glass/build.mjs && node design/macos/liquid/build.mjs
// fill: [top, bottom] of linear_gradient(180., ...); border: border_1() colour; inset/drop: BoxShadow lists
// [x, y, blur, spread, colour]; hover/pressed: the fill's stops in that state. Kiln's dark glass is tinted with its own
// warm highlight (#FFF0D7), not pure white.
export const W = (a) => `rgba(255,255,255,${a})`;
export const WARM = (a) => `rgba(255,240,215,${a})`;
export const INK = (a) => `rgba(70,50,26,${a})`;
export const SH_L = (a) => `rgba(60,44,20,${a})`;
export const BLK = (a) => `rgba(0,0,0,${a})`;
export const RECIPES = {
  // Dark hover's top stop is 17 %, not 18 %: at 18 % the search capsule's magnifier (icon.muted) on the hovered fill
  // is 2.98:1 over a white wallpaper (0.7.2, LG0).
  glass: {
    name: "Glass control (round buttons, capsule group, search, composer field)",
    light: { fill: [W(0.7), W(0.44)], border: INK(0.12), inset: [[0, 1, 0, 0, W(0.9)], [0, -1, 0, 0, W(0.3)]],
      drop: [[0, 1, 2, 0, SH_L(0.1)], [0, 4, 12, -4, SH_L(0.16)]], hover: [W(0.84), W(0.58)], pressed: [W(0.48), W(0.32)],
      pressedDrop: [[0, 1, 1, 0, SH_L(0.08)]] },
    dark: { fill: [WARM(0.13), WARM(0.07)], border: WARM(0.1), inset: [[0, 1, 0, 0, WARM(0.26)], [0, -1, 0, 0, WARM(0.08)]],
      drop: [[0, 1, 2, 0, BLK(0.28)], [0, 4, 12, -4, BLK(0.4)]], hover: [WARM(0.17), WARM(0.11)], pressed: [WARM(0.09), WARM(0.05)],
      pressedDrop: [[0, 1, 1, 0, BLK(0.24)]] },
  },
  // Over scrolling content nothing is blurred under the control, so the floating button is denser than the rest.
  float: {
    name: "Floating glass (scroll to newest, over the thread)",
    light: { fill: [W(0.92), W(0.8)], border: INK(0.14), inset: [[0, 1, 0, 0, W(1)], [0, -1, 0, 0, W(0.4)]],
      drop: [[0, 1, 2, 0, SH_L(0.12)], [0, 6, 16, -4, SH_L(0.22)]], hover: [W(0.98), W(0.88)], pressed: [W(0.8), W(0.68)],
      pressedDrop: [[0, 1, 1, 0, SH_L(0.1)]] },
    dark: { fill: ["rgba(66,58,46,0.94)", "rgba(54,47,37,0.94)"], border: WARM(0.12), inset: [[0, 1, 0, 0, WARM(0.24)], [0, -1, 0, 0, WARM(0.06)]],
      drop: [[0, 1, 2, 0, BLK(0.35)], [0, 6, 16, -4, BLK(0.5)]], hover: ["rgba(74,65,52,0.94)", "rgba(61,53,42,0.94)"],
      pressed: ["rgba(56,49,39,0.94)", "rgba(46,40,31,0.94)"], pressedDrop: [[0, 1, 1, 0, BLK(0.3)]] },
  },
  track: {
    name: "Segmented track",
    light: { fill: [INK(0.09), INK(0.05)], border: "transparent", inset: [[0, 1, 2, 0, INK(0.1)], [0, -1, 0, 0, W(0.55)]], drop: [],
      hover: [INK(0.09), INK(0.05)], pressed: [INK(0.09), INK(0.05)], pressedDrop: [] },
    dark: { fill: [WARM(0.1), WARM(0.06)], border: WARM(0.08), inset: [[0, 1, 0, 0, WARM(0.18)], [0, -1, 0, 0, BLK(0.2)]], drop: [],
      hover: [WARM(0.1), WARM(0.06)], pressed: [WARM(0.1), WARM(0.06)], pressedDrop: [] },
  },
  on: {
    name: "Selected segment (the light pill)",
    light: { fill: ["#FFFFFF", "#FAF6EE"], border: INK(0.1), inset: [[0, 1, 0, 0, W(1)]], drop: [[0, 1, 2, 0, SH_L(0.12)], [0, 2, 6, -1, SH_L(0.14)]],
      hover: ["#FFFFFF", "#FAF6EE"], pressed: ["#F6F1E8", "#F0EADF"], pressedDrop: [[0, 1, 1, 0, SH_L(0.1)]] },
    dark: { fill: ["#EFE8DC", "#DED5C6"], border: "transparent", inset: [[0, 1, 0, 0, W(0.6)]], drop: [[0, 1, 2, 0, BLK(0.35)], [0, 2, 6, -1, BLK(0.3)]],
      hover: ["#EFE8DC", "#DED5C6"], pressed: ["#E2DACD", "#D2C9B9"], pressedDrop: [[0, 1, 1, 0, BLK(0.3)]] },
  },
  chip: {
    name: "Model chip inside the composer field",
    light: { fill: [INK(0.07), INK(0.07)], border: "transparent", inset: [], drop: [], hover: [INK(0.11), INK(0.11)], pressed: [INK(0.14), INK(0.14)], pressedDrop: [] },
    dark: { fill: [BLK(0.22), BLK(0.22)], border: "transparent", inset: [], drop: [], hover: [BLK(0.3), BLK(0.3)], pressed: [BLK(0.36), BLK(0.36)], pressedDrop: [] },
  },
  accent: {
    name: "Round filled button, ochre (accent.base)",
    light: { fill: ["#BD8226", "#A9711A"], border: "rgba(90,55,8,0.3)", inset: [[0, 1, 0, 0, W(0.35)]], drop: [[0, 1, 2, 0, "rgba(120,70,10,0.25)"], [0, 4, 10, -3, "rgba(120,70,10,0.35)"]],
      // Hover deepens: a lighter ochre would take the white glyph under 3:1.
      hover: ["#B47A20", "#A06A16"], pressed: ["#A26C18", "#956314"], pressedDrop: [[0, 1, 1, 0, "rgba(120,70,10,0.25)"]] },
    dark: { fill: ["#E5B062", "#D49A46"], border: "rgba(255,240,215,0.2)", inset: [[0, 1, 0, 0, W(0.45)]], drop: [[0, 1, 2, 0, BLK(0.35)], [0, 4, 10, -3, BLK(0.45)]],
      hover: ["#EAB86C", "#DAA24F"], pressed: ["#D39C4C", "#C38B3B"], pressedDrop: [[0, 1, 1, 0, BLK(0.3)]] },
  },
  ink: {
    name: "Round filled button, ink (action.primary)",
    light: { fill: ["#2A2B2E", "#141517"], border: "transparent", inset: [[0, 1, 0, 0, W(0.18)]], drop: [[0, 1, 2, 0, SH_L(0.2)], [0, 4, 10, -3, SH_L(0.3)]],
      hover: ["#36373B", "#1E1F22"], pressed: ["#141517", "#0C0D0E"], pressedDrop: [[0, 1, 1, 0, SH_L(0.2)]] },
    dark: { fill: ["#FBF7F0", "#E8E1D5"], border: "transparent", inset: [[0, 1, 0, 0, W(0.8)]], drop: [[0, 1, 2, 0, BLK(0.35)], [0, 4, 10, -3, BLK(0.45)]],
      hover: ["#FFFFFF", "#EFE9DE"], pressed: ["#E6DFD2", "#D6CEC0"], pressedDrop: [[0, 1, 1, 0, BLK(0.3)]] },
  },
};

// The colour role of what sits on each recipe (an icon or a label), per mode where the two differ: the selected
// segment is a light pill in both modes, so its label is dark in both.
export const CONTENT_ROLE = {
  glass: "icon.base", float: "icon.base", track: "text.secondary", on: { light: "text.primary", dark: "on.primary" },
  chip: "text.secondary", ink: "on.primary",
};
// The recipes the app draws. The ochre button stays on the page for comparison only: the owner chose ink (2026-11-30).
export const TOKEN_RECIPES = ["glass", "float", "track", "on", "chip", "ink"];

// "rgba(r,g,b,a)", "#RRGGBB" or "transparent" as a token colour: #RRGGBB, or #RRGGBBAA when translucent.
const hex2 = (n) => Math.round(n).toString(16).padStart(2, "0").toUpperCase();
export const tokenColour = (c) => {
  if (c === "transparent") return "#00000000";
  const m = c.match(/^rgba\(([^)]+)\)$/);
  if (!m) return c.toUpperCase();
  const [r, g, b, a] = m[1].split(",").map(Number);
  return `#${hex2(r)}${hex2(g)}${hex2(b)}${a === 1 ? "" : hex2(a * 255)}`;
};
const tokenShadows = (list) => list.map(([x, y, blur, spread, color]) => ({ x, y, blur, spread, color: tokenColour(color) }));
// One mode's recipes for kiln-tokens.json. `role(path)` gives that mode's colour for a role ("icon.base").
export const liquidTokens = (mode, role) => Object.fromEntries(TOKEN_RECIPES.map((name) => {
  const v = RECIPES[name][mode], content = CONTENT_ROLE[name];
  return [name, {
    fill: v.fill.map(tokenColour), hover: v.hover.map(tokenColour), pressed: v.pressed.map(tokenColour),
    border: tokenColour(v.border), content: role(typeof content === "string" ? content : content[mode]),
    inset: tokenShadows(v.inset), drop: tokenShadows(v.drop), pressedDrop: tokenShadows(v.pressedDrop),
  }];
}));
