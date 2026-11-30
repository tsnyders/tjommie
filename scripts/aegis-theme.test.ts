import { spawnSync } from "node:child_process";
import { mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { fileURLToPath } from "node:url";
import { expect, it } from "vitest";
import { aegisTheme, themes, themeTexts } from "./aegis-theme.ts";

const script = fileURLToPath(new URL("./aegis-theme.ts", import.meta.url));
const run = (args: string[]) => spawnSync(process.execPath, [script, ...args], { encoding: "utf8", windowsHide: true });
const tokens: unknown = JSON.parse(readFileSync(new URL("../design/claude-design/aegis/tokens.json", import.meta.url), "utf8"));
const kilnTokens: unknown = JSON.parse(readFileSync(new URL("../design/macos/glass/kiln-tokens.json", import.meta.url), "utf8"));

// A design token is an object with a $value (W3C design tokens format); counted here independently of the converter.
const countTokens = (node: unknown): number =>
  typeof node !== "object" || node === null || Array.isArray(node) ? 0
    : "$value" in node ? 1
      : Object.values(node).reduce((sum: number, child: unknown) => sum + countTokens(child), 0);

const at = (node: unknown, path: string): unknown =>
  path.split(".").reduce((value: unknown, key) => typeof value === "object" && value !== null ? (value as Record<string, unknown>)[key] : undefined, node);

it("gives every Aegis token exactly one semantic key", () => {
  const { theme, keys } = aegisTheme(tokens);
  expect(countTokens(tokens)).toBe(221);
  expect(keys).toHaveLength(countTokens(tokens));
  expect(new Set(keys).size).toBe(keys.length);
  for (const key of keys) expect(at(theme, key), key).toBeDefined();
});

it("names colours by role, not by the Aegis palette", () => {
  const { keys } = aegisTheme(tokens);
  expect(keys).toContain("color.light.surface.paper");
  expect(keys).toContain("color.dark.surface.card");
  expect(keys.filter((key) => /stone|white/.test(key))).toEqual([]);
});

it("keeps the calm spring as stiffness and damping ratio", () => {
  expect(at(aegisTheme(tokens).theme, "motion.spring.calm")).toEqual({ stiffness: 260, dampingRatio: 1 });
});

// Every leaf path, as the desktop's theme_keys test reads them.
const leaves = (node: unknown, path = ""): string[] =>
  typeof node === "object" && node !== null && !Array.isArray(node)
    ? Object.entries(node).flatMap(([key, child]) => leaves(child, path ? `${path}.${key}` : key))
    : [path];

it("makes Kiln from its own colours and Aegis's everything else", () => {
  const { aegis, kiln } = themes(tokens, kilnTokens);
  expect(leaves(kiln).sort()).toEqual(leaves(aegis).sort());
  expect(at(kiln, "color.light.surface.paper")).toBe("#FCF9F3CC");
  expect(at(kiln, "color.dark.glass.needGlow")).toBe("#DDA35161");
  expect(at(kiln, "reduceTransparency.dark.glass.frameNeed")).toBe("#33230D");
  expect(at(kiln, "font")).toEqual(at(aegis, "font"));
  expect(at(kiln, "motion")).toEqual(at(aegis, "motion"));
});

it("gives Aegis the glass roles and solid fills from colours it already has, so it looks the same", () => {
  const aegis = themes(tokens, kilnTokens).aegis;
  for (const mode of ["light", "dark"]) {
    expect(at(aegis, `color.${mode}.glass.selection`)).toBe(at(aegis, `color.${mode}.surface.raised`));
    expect(at(aegis, `color.${mode}.glass.frameNeed`)).toBe(at(aegis, `color.${mode}.surface.frame`));
    expect(at(aegis, `color.${mode}.glass.edge`)).toBe(at(aegis, `color.${mode}.surface.raisedClear`));
    for (const role of ["background", "paper", "card", "frame", "panel", "raised"]) {
      expect(at(aegis, `reduceTransparency.${mode}.surface.${role}`)).toBe(at(aegis, `color.${mode}.surface.${role}`));
    }
  }
  // Every Aegis token is still where it was.
  const { theme, keys } = aegisTheme(tokens);
  for (const key of keys) expect(at(aegis, key), key).toEqual(at(theme, key));
});

it("refuses Kiln colours that aren't Aegis's roles or aren't colours, and solid fills that aren't solid", () => {
  const edited = (path: string, value: string | undefined) => {
    const copy = structuredClone(kilnTokens) as Record<string, unknown>;
    const names = path.split("."), last = names.pop() ?? "";
    const parent = names.reduce((node: unknown, key) => (node as Record<string, unknown>)[key], copy) as Record<string, unknown>;
    if (value === undefined) delete parent[last]; else parent[last] = value;
    return copy;
  };
  expect(() => themes(tokens, edited("color.light.surface.paper", "#FCF9F"))).toThrow(/color\.light\.surface\.paper/);
  expect(() => themes(tokens, edited("color.dark.ink.base", undefined))).toThrow(/color\.dark\.ink\.base/);
  expect(() => themes(tokens, edited("color.light.surface.glow", "#FFFFFF"))).toThrow(/color\.light\.surface\.glow/);
  expect(() => themes(tokens, edited("reduceTransparency.light.surface.paper", "#FCF9F3CC"))).toThrow(/reduceTransparency\.light\.surface\.paper/);
  expect(() => themes(tokens, edited("reduceTransparency.dark.glass.edge", "#000000"))).toThrow(/reduceTransparency\.dark\.glass\.edge/);
});

it("fails --check on a stale theme and passes on fresh ones", () => {
  const dir = mkdtempSync(join(tmpdir(), "aegis-theme-")), texts = themeTexts(tokens, kilnTokens);
  try {
    writeFileSync(join(dir, "aegis.json"), texts.aegis);
    writeFileSync(join(dir, "kiln.json"), "{}\n");
    expect(run(["--check", dir]).status).toBe(1);
    writeFileSync(join(dir, "kiln.json"), texts.kiln);
    expect(run(["--check", dir]).status).toBe(0);
    writeFileSync(join(dir, "aegis.json"), "{}\n");
    expect(run(["--check", dir]).status).toBe(1);
  } finally { rmSync(dir, { recursive: true, force: true }); }
});
