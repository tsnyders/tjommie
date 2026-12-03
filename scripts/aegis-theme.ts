import { mkdirSync, readFileSync, writeFileSync } from "node:fs";
import { join, resolve } from "node:path";
import { fileURLToPath } from "node:url";

// Converts the Aegis design tokens (design/claude-design/aegis/tokens.json, W3C design tokens) into the desktop theme
// file tjommie-rs/design/themes/aegis.json: one theme-neutral semantic key per token, with lengths in px and times in
// ms as plain numbers. Every other theme fills the same keys (spec Phase 0), which crates/desktop/tests/theme_keys.rs
// checks: Kiln (macOS only, plan Track K) is Aegis with the colours of design/macos/glass/kiln-tokens.json, written to
// tjommie-rs/design/themes/kiln.json. After changing either: npm run theme:aegis.

type Json = string | number | boolean | null | Json[] | { [key: string]: Json };
type JsonObject = { [key: string]: Json };

// The per-mode colours by role, so another theme can fill the same keys. Every Aegis colour has a line; a new colour
// without one fails the conversion.
const COLOR_ROLES: Record<string, string> = {
  bg: "surface.background", paper: "surface.paper", white: "surface.card", frame: "surface.frame",
  panel: "surface.panel", raised: "surface.raised", "raised-clear": "surface.raisedClear", sunk: "surface.sunk",
  text: "text.primary", "text-2": "text.secondary", "text-3": "text.tertiary",
  ink: "ink.base", "ink-mid": "ink.mid", "ink-muted": "ink.muted", "ink-hover": "ink.hover",
  icon: "icon.base", "icon-muted": "icon.muted",
  line: "line.base", "line-soft": "line.soft", "line-field": "line.field",
  accent: "accent.base", "accent-text": "accent.text", "accent-tint": "accent.tint", marker: "accent.marker",
  primary: "action.primary", "on-primary": "on.primary", "on-ink": "on.ink", "on-accent": "on.accent",
  hover: "state.hover", "sunk-hover": "state.sunkHover", "panel-hover": "state.panelHover",
  pressed: "state.pressed", focus: "state.focus",
  "danger-text": "danger.text",
  scrim: "overlay.scrim", highlight: "overlay.highlight",
  "avatar-eye": "avatar.eye", sweep: "avatar.sweep",
  // The Tjommie mark: a body gradient from start to end, with eyes.
  "stone-1": "brand.markStart", "stone-2": "brand.markEnd", "stone-eye": "brand.markEye",
};

// The roles only Kiln draws with. Aegis fills them from roles it already has, so it looks the same: its frame stays the
// frame when an agent needs you or the window is inactive, its selected row stays raised, and the edge and glow are clear.
const AEGIS_GLASS: Record<string, string> = {
  frameNeed: "surface.frame", frameInactive: "surface.frame", selection: "surface.raised",
  edge: "surface.raisedClear", needGlow: "surface.raisedClear",
};
// A role Kiln colours apart from the one Aegis draws with. Aegis passes its own through, so it looks the same: a meter
// near full keeps the marker's colour. (In Kiln the needs-you dot must be dark to show on the frame, and a bar that dark
// is 1.55:1 from a normal one; plan 0.7.1.)
const AEGIS_PASSED: Record<string, string> = { "accent.meter": "accent.marker" };
// Kiln's Liquid Glass controls (plan 0.7.LG0; design/macos/liquid/index.html): a recipe is what GPUI draws for one kind
// of control. `fill`, `hover` and `pressed` are the [top, bottom] stops of a 180 degree gradient, `border` the 1 px
// border, `content` the icon or label on it, and `inset`, `drop` and `pressedDrop` box shadows. Kiln's come from
// kiln-tokens.json. Aegis fills the same keys from the control it draws today (a plain icon button, a raised card, the
// segmented control's track and chosen option, the model pill, the near-black button), flat and with its card shadow
// where today's has one. Only Kiln on a Mac draws with them, so Aegis and Windows look as they did.
const AEGIS_LIQUID: Record<string, { fill: string; hover: string; content: string; card?: true }> = {
  glass: { fill: "surface.raisedClear", hover: "state.hover", content: "icon.base" },
  float: { fill: "surface.raised", hover: "surface.raised", content: "icon.base", card: true },
  track: { fill: "surface.sunk", hover: "surface.sunk", content: "text.secondary" },
  on: { fill: "surface.raised", hover: "surface.raised", content: "text.primary", card: true },
  chip: { fill: "surface.panel", hover: "state.panelHover", content: "text.secondary" },
  ink: { fill: "action.primary", hover: "ink.hover", content: "on.primary" },
};
const RECIPE_STOPS = ["fill", "hover", "pressed"];
const RECIPE_COLOURS = ["border", "content"];
const RECIPE_SHADOWS = ["inset", "drop", "pressedDrop"];
const RECIPE_KEYS = ["fill", "hover", "pressed", "border", "content", "inset", "drop", "pressedDrop"];
const SHADOW_KEYS = ["x", "y", "blur", "spread", "color"];
// The fills that turn solid when macOS asks for less transparency (Reduce transparency or Increase contrast). Kiln gives
// each a solid colour; Aegis's are solid already, so it passes its own through.
const SOLID_ROLES = ["surface.background", "surface.paper", "surface.card", "surface.frame", "surface.panel", "surface.raised", "glass.frameNeed", "glass.frameInactive"];
const MODES = ["light", "dark"];
const COLOR = /^#[0-9A-F]{6}([0-9A-F]{2})?$/i;
const SOLID = /^#[0-9A-F]{6}(FF)?$/i;

const fail = (path: string, why: string): never => { throw new Error(`${path}: ${why}`); };
const isObject = (value: unknown): value is Record<string, unknown> => typeof value === "object" && value !== null && !Array.isArray(value);
const camel = (key: string) => key.replace(/-(\w)/g, (_, letter: string) => letter.toUpperCase());

// The macOS point scale (M2.M1, plan 0.7.P1): the same roles and shape as type.desktop, folded verbatim into BOTH
// themes so Chrome::Mac can read it. Its body is 14/21 here; style.rs swaps the line height to 22/20 by density.
const MAC_TYPE_SCALE: unknown = JSON.parse(readFileSync(new URL("../design/macos/aegis/mac-type-scale.json", import.meta.url), "utf8"));
const TEXT_FIELDS = ["font", "weight", "size", "lineHeight", "letterSpacingEm", "widthPercent"] as const;

// type.mac must stay in lockstep with type.desktop (theme lockstep, plan §2 rule 4): the same roles, each with the
// same six fields. Emit its values verbatim; a role or field drift would break theme.rs's TypeScale.
function macTypeScale(tokens: unknown, desktop: Record<string, unknown>): Json {
  const source = isObject(tokens) ? tokens.type : undefined;
  const mac = isObject(source) ? source.mac : undefined;
  if (!isObject(mac)) return fail("mac-type-scale.json", "expected a type.mac object");
  const roles = Object.keys(desktop);
  for (const role of Object.keys(mac)) {
    if (!roles.includes(role)) fail(`type.mac.${role}`, "is not a role type.desktop has");
    const style = mac[role];
    if (!isObject(style)) return fail(`type.mac.${role}`, "expected a type style");
    const fields = Object.keys(style);
    if (fields.length !== TEXT_FIELDS.length || TEXT_FIELDS.some((field) => !(field in style))) {
      fail(`type.mac.${role}`, `expected exactly ${TEXT_FIELDS.join(", ")}`);
    }
    if (typeof style.font !== "string") fail(`type.mac.${role}.font`, "expected a font role");
    for (const field of TEXT_FIELDS.slice(1)) {
      if (typeof style[field] !== "number" || !Number.isFinite(style[field] as number)) {
        fail(`type.mac.${role}.${field}`, "expected a number");
      }
    }
  }
  for (const role of roles) if (!(role in mac)) fail(`type.mac.${role}`, "missing role");
  return structuredClone(mac as Json);
}

function num(path: string, value: unknown): number {
  return typeof value === "number" && Number.isFinite(value) ? value : fail(path, `expected a number, got ${JSON.stringify(value)}`);
}

// "24px" -> 24; a bare "0" is a length too (CSS).
function measure(path: string, value: unknown, unit: "px" | "ms" | "em" | "%"): number {
  const match = typeof value === "string" ? /^(-?\d*\.?\d+)(px|ms|em|%)?$/.exec(value) : null;
  const ok = match !== null && (match[2] === unit || (match[2] === undefined && unit === "px" && Number(match[1]) === 0));
  return ok ? Number(match[1]) : fail(path, `expected ${unit}, got ${JSON.stringify(value)}`);
}

// "0 10px 28px -6px #3C3C3A24, 0 2px 6px #3C3C3A0F" -> one { x, y, blur, spread, color } per layer.
function shadow(path: string, value: unknown): Json {
  if (typeof value !== "string") return fail(path, "expected a shadow string");
  return value.split(",").map((layer) => {
    const parts = layer.trim().split(/\s+/), color = parts.pop() ?? "";
    const [x, y, blur = "0", spread = "0", ...rest] = parts;
    if (!COLOR.test(color) || rest.length > 0) fail(path, `unreadable shadow layer "${layer}"`);
    return { x: measure(path, x, "px"), y: measure(path, y, "px"), blur: measure(path, blur, "px"), spread: measure(path, spread, "px"), color };
  });
}

function typography(path: string, value: unknown): Json {
  if (!isObject(value)) return fail(path, "expected a typography object");
  const font = /^\{font\.(\w+)\}$/.exec(String(value.fontFamily))?.[1] ?? fail(path, "fontFamily must reference font.*");
  return {
    font, weight: num(path, value.fontWeight), size: measure(path, value.fontSize, "px"),
    lineHeight: measure(path, value.lineHeight, "px"), letterSpacingEm: measure(path, value.letterSpacing, "em"),
    widthPercent: measure(path, value.fontWidth, "%"),
  };
}

function convert(path: string, token: Record<string, unknown>): Json {
  const value = token.$value;
  switch (token.$type) {
    case "color": return typeof value === "string" && COLOR.test(value) ? value : fail(path, "expected #rrggbb or #rrggbbaa");
    case "fontFamily": return Array.isArray(value) && value.every((family) => typeof family === "string") ? value : fail(path, "expected font family names");
    case "typography": return typography(path, value);
    case "dimension": return measure(path, value, "px");
    case "duration": return measure(path, value, "ms");
    case "number": return num(path, value);
    case "shadow": return shadow(path, value);
    case "cubicBezier": return Array.isArray(value) && value.length === 4 ? value.map((point) => num(path, point)) : fail(path, "expected four numbers");
    // The spring keeps what the motion runtime reads; mass is 1, and damping and settleMs follow from these.
    case "spring": return isObject(value) ? { stiffness: num(path, value.stiffness), dampingRatio: num(path, value.dampingRatio) } : fail(path, "expected a spring");
    case "object": return isObject(value) ? Object.fromEntries(Object.entries(value).map(([key, field]) => [key, num(path, field)])) : fail(path, "expected an object");
    default: return fail(path, `unknown token type ${JSON.stringify(token.$type)}`);
  }
}

function semanticKey(path: string[]): string {
  const [group, mode, name = ""] = path;
  if (group === "color" && (mode === "light" || mode === "dark")) return `color.${mode}.${COLOR_ROLES[name] ?? fail(path.join("."), "no semantic role; add it to COLOR_ROLES")}`;
  if (group === "space") return `space.s${mode}`;
  return path.map(camel).join(".");
}

function set(theme: JsonObject, key: string, value: Json): void {
  const names = key.split("."), last = names.pop() ?? "";
  let node = theme;
  for (const name of names) {
    const next = node[name] ?? (node[name] = {});
    node = isObject(next) ? next as JsonObject : fail(key, "collides with another key");
  }
  if (last in node) fail(key, "two tokens map to this key");
  node[last] = value;
}

/** The theme and its keys, one per token, in token order. */
export function aegisTheme(tokens: unknown): { theme: JsonObject; keys: string[] } {
  const theme: JsonObject = {}, keys: string[] = [];
  const walk = (node: unknown, path: string[]): void => {
    if (!isObject(node)) return;
    if ("$value" in node) {
      const key = semanticKey(path);
      set(theme, key, convert(path.join("."), node));
      keys.push(key);
      return;
    }
    for (const [name, child] of Object.entries(node)) if (!name.startsWith("$")) walk(child, [...path, name]);
  };
  walk(tokens, []);
  return { theme, keys };
}

const at = (node: Json | undefined, path: string): Json | undefined =>
  path.split(".").reduce((value: Json | undefined, key) => isObject(value) ? (value as JsonObject)[key] : undefined, node);

function role(theme: JsonObject, mode: string, name: string): Json {
  return at(theme, `color.${mode}.${name}`) ?? fail(`color.${mode}.${name}`, "Aegis has no such role");
}

// `kiln` filled out as `shape`: each of its leaves a colour (an opaque one when `solid`), in its order, and nothing else.
function colours(path: string, shape: Json, kiln: unknown, solid: boolean): Json {
  if (!isObject(shape)) {
    return typeof kiln === "string" && (solid ? SOLID : COLOR).test(kiln) ? kiln
      : fail(path, solid ? "expected a solid #rrggbb" : "expected #rrggbb or #rrggbbaa");
  }
  if (!isObject(kiln)) return fail(path, "missing");
  for (const key of Object.keys(kiln)) if (!key.startsWith("$") && !(key in shape)) fail(`${path}.${key}`, "is not a role Aegis has");
  return Object.fromEntries(Object.entries(shape).map(([key, child]) => [key, colours(`${path}.${key}`, child, kiln[key], solid)]));
}

// One of Kiln's Liquid recipes, checked: exactly a recipe's keys, two gradient stops per state, colours where colours
// go and box shadows with numbers. Emitted in the one key order.
function recipe(path: string, value: unknown): Json {
  if (!isObject(value)) return fail(path, "missing");
  for (const key of Object.keys(value)) if (!RECIPE_KEYS.includes(key)) fail(`${path}.${key}`, "is not a recipe key");
  const colour = (at: string, candidate: unknown): string =>
    typeof candidate === "string" && COLOR.test(candidate) ? candidate : fail(at, "expected #rrggbb or #rrggbbaa");
  const out: JsonObject = {};
  for (const key of RECIPE_KEYS) {
    const field = value[key], at = `${path}.${key}`;
    if (RECIPE_STOPS.includes(key)) {
      out[key] = Array.isArray(field) && field.length === 2 ? field.map((stop) => colour(at, stop)) : fail(at, "expected two gradient stops");
    } else if (RECIPE_COLOURS.includes(key)) {
      out[key] = colour(at, field);
    } else if (RECIPE_SHADOWS.includes(key)) {
      out[key] = Array.isArray(field) ? field.map((layer: unknown) => {
        if (!isObject(layer) || Object.keys(layer).length !== SHADOW_KEYS.length || SHADOW_KEYS.some((name) => !(name in layer))) {
          return fail(at, `expected shadows of ${SHADOW_KEYS.join(", ")}`);
        }
        return { x: num(at, layer.x), y: num(at, layer.y), blur: num(at, layer.blur), spread: num(at, layer.spread), color: colour(at, layer.color) };
      }) : fail(at, "expected a list of shadows");
    }
  }
  return out;
}

// Kiln's Liquid recipes: each mode has exactly the recipes Aegis has, in its order.
function liquid(shape: Json | undefined, kiln: unknown): Json {
  if (!isObject(kiln)) return fail("liquid", "missing");
  return Object.fromEntries(MODES.map((mode) => {
    const names = Object.keys(isObject(shape) && isObject(shape[mode]) ? shape[mode] : fail(`liquid.${mode}`, "Aegis has no recipes"));
    const recipes = kiln[mode];
    if (!isObject(recipes)) return fail(`liquid.${mode}`, "missing");
    for (const name of Object.keys(recipes)) if (!names.includes(name)) fail(`liquid.${mode}.${name}`, "is not a recipe Aegis has");
    return [mode, Object.fromEntries(names.map((name) => [name, recipe(`liquid.${mode}.${name}`, recipes[name])]))];
  }));
}

/** Aegis, with the roles only Kiln draws with passed through from its own; and Kiln, Aegis in Kiln's colours. */
export function themes(aegisTokens: unknown, kilnTokens: unknown, macTokens: unknown = MAC_TYPE_SCALE): { aegis: JsonObject; kiln: JsonObject } {
  const aegis = aegisTheme(aegisTokens).theme;
  // Fold type.mac into Aegis first: Kiln is cloned from it below, so both themes carry the same Mac scale.
  const type = isObject(aegis.type) ? aegis.type : fail("aegis.json", "no type object");
  const desktop = isObject(type.desktop) ? type.desktop : fail("aegis.json", "no type.desktop");
  type.mac = macTypeScale(macTokens, desktop);
  for (const mode of MODES) {
    for (const [name, from] of Object.entries(AEGIS_GLASS)) set(aegis, `color.${mode}.glass.${name}`, role(aegis, mode, from));
    for (const [name, from] of Object.entries(AEGIS_PASSED)) set(aegis, `color.${mode}.${name}`, role(aegis, mode, from));
    for (const name of SOLID_ROLES) set(aegis, `reduceTransparency.${mode}.${name}`, role(aegis, mode, name));
  }
  // After everything else, so no existing key moves in aegis.json.
  for (const mode of MODES) {
    const clear = role(aegis, mode, "surface.raisedClear");
    for (const [name, from] of Object.entries(AEGIS_LIQUID)) {
      const fill = role(aegis, mode, from.fill), hover = role(aegis, mode, from.hover);
      const shadow = (): Json => from.card ? structuredClone(at(aegis, `shadow.${mode}.card`) ?? fail(`shadow.${mode}.card`, "Aegis has no such shadow")) : [];
      set(aegis, `liquid.${mode}.${name}`, {
        fill: [fill, fill], hover: [hover, hover], pressed: [hover, hover], border: clear, content: role(aegis, mode, from.content),
        inset: [], drop: shadow(), pressedDrop: shadow(),
      });
    }
  }
  const kiln: JsonObject = structuredClone(aegis);
  const tokens = isObject(kilnTokens) ? kilnTokens : fail("kiln-tokens.json", "expected an object");
  kiln.color = colours("color", aegis.color ?? {}, tokens.color, false);
  kiln.reduceTransparency = colours("reduceTransparency", aegis.reduceTransparency ?? {}, tokens.reduceTransparency, true);
  kiln.liquid = liquid(aegis.liquid, tokens.liquid);
  return { aegis, kiln };
}

export function themeTexts(aegisTokens: unknown, kilnTokens: unknown, macTokens: unknown = MAC_TYPE_SCALE): { aegis: string; kiln: string } {
  const { aegis, kiln } = themes(aegisTokens, kilnTokens, macTokens);
  return { aegis: `${JSON.stringify(aegis, null, 2)}\n`, kiln: `${JSON.stringify(kiln, null, 2)}\n` };
}

if (process.argv[1] && resolve(process.argv[1]) === fileURLToPath(import.meta.url)) {
  const args = process.argv.slice(2);
  const check = args[0] === "--check";
  const dir = resolve(args[check ? 1 : 0] ?? fileURLToPath(new URL("../tjommie-rs/design/themes", import.meta.url)));
  const read = (path: string): unknown => JSON.parse(readFileSync(new URL(path, import.meta.url), "utf8"));
  const texts = themeTexts(read("../design/claude-design/aegis/tokens.json"), read("../design/macos/glass/kiln-tokens.json"));
  if (!check) mkdirSync(dir, { recursive: true });
  for (const [name, text] of Object.entries(texts)) {
    const file = join(dir, `${name}.json`);
    if (!check) {
      writeFileSync(file, text);
      continue;
    }
    let current = "";
    try { current = readFileSync(file, "utf8").replaceAll("\r\n", "\n"); } catch { /* A missing file is stale. */ }
    if (current !== text) {
      console.error(`${file} is stale. Run npm run theme:aegis and commit the result.`);
      process.exitCode = 1;
    }
  }
}
