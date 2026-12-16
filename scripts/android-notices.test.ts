import { copyFileSync, mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { dirname, join, resolve } from "node:path";
import { afterEach, describe, expect, it } from "vitest";
import { acceptedLicences, licenceAccepted, makeThirdPartyNotices } from "./make-third-party-notices.ts";
import { listWebBundlePackages } from "./web-bundle-packages.ts";

// The Android app's third-party notices: scripts/web-bundle-packages.ts reads the npm packages in the UI's web bundle from the build's
// source maps, and make-third-party-notices.ts --android writes their names, versions, licences and licence texts. These tests build a
// stand-in repository (node_modules, an out folder with a map, the real accepted list) in a temporary folder.

const repo = resolve(import.meta.dirname, "..");
const folders: string[] = [];
afterEach(() => { for (const folder of folders.splice(0)) rmSync(folder, { recursive: true, force: true }); });

const MIT = "MIT License\n\nPermission is hereby granted, free of charge, to any person obtaining a copy\nof this software.\n";
function write(root: string, path: string, text: string): void {
  mkdirSync(dirname(join(root, path)), { recursive: true });
  writeFileSync(join(root, path), text);
}
function fixture(): { root: string; out: string } {
  const root = mkdtempSync(join(tmpdir(), "tjommie-android-notices-test-"));
  folders.push(root);
  write(root, "installer/about.toml", "");
  copyFileSync(join(repo, "installer", "about.toml"), join(root, "installer", "about.toml"));
  write(root, "packages/ui/public/fonts/Newsreader-OFL.txt", "SIL Open Font License, Version 1.1 (stand-in)\n");
  write(root, "packages/ui/app/page.tsx", "export {};\n");
  const pkg = (folder: string, manifest: object, files: Record<string, string>): void => {
    write(root, `${folder}/package.json`, JSON.stringify(manifest));
    for (const [name, text] of Object.entries(files)) write(root, `${folder}/${name}`, text);
  };
  pkg("node_modules/alpha", { name: "alpha", version: "1.2.3", license: "MIT" }, { "index.js": "", LICENSE: `${MIT}\r\n` });
  pkg("node_modules/@scope/beta", { name: "@scope/beta", version: "2.0.0", license: "Apache-2.0" }, { "dist/x.js": "", "LICENSE.txt": "Apache License 2.0 text", NOTICE: "Beta notice: made by the beta authors." });
  // A sub-path stub with a package.json but no licence is part of its package, not one of its own.
  pkg("node_modules/@scope/beta/sub", { main: "../dist/x.js" }, {});
  pkg("node_modules/alpha/node_modules/gamma", { name: "gamma", version: "0.1.0", license: "(MIT OR GPL-3.0)" }, { "g.js": "", "license.md": "gamma MIT text" });
  pkg("node_modules/next", { name: "next", version: "16.0.0", license: "MIT" }, { "dist/client/a.js": "", "license.md": "next MIT text" });
  pkg("node_modules/next/dist/compiled/react", { name: "react-builtin" }, { "cjs/react.production.js": "", LICENSE: MIT });
  pkg("node_modules/pdfjs-dist", { name: "pdfjs-dist", version: "6.5.438", license: "Apache-2.0" }, { "web/pdf_viewer.css": "", LICENSE: "pdf.js Apache text" });
  const out = join(root, "packages/ui/out");
  const map = (sources: string[]): string => JSON.stringify({ version: 3, sources });
  write(out, "_next/static/chunks/a.js.map", map([
    "turbopack:///[project]/node_modules/alpha/index.js",
    "turbopack:///[project]/node_modules/@scope/beta/dist/x.js",
    "turbopack:///[project]/node_modules/alpha/node_modules/gamma/g.js",
    "turbopack:///[project]/node_modules/next/dist/client/a.js",
    "turbopack:///[project]/node_modules/next/dist/compiled/react/cjs/react.production.js",
    "turbopack:///[project]/packages/ui/app/page.tsx",
    "turbopack:///[turbopack]/browser/runtime/base.ts",
  ]));
  write(out, "_next/static/chunks/b.css.map", JSON.stringify({ version: 3, sections: [{ offset: { line: 0, column: 0 }, map: { sources: ["turbopack:///[project]/node_modules/pdfjs-dist/web/pdf_viewer.css"] } }] }));
  return { root, out };
}
const generate = (root: string, list: string[], more: string[] = []): { text: string; message: string } => {
  const npm = join(root, "list.json"), out = join(root, "notices.txt");
  writeFileSync(npm, JSON.stringify(list));
  const message = makeThirdPartyNotices(["--android", "--version", "0.9.0", "--npm", npm, "--out", out, ...more], root);
  return { text: readFileSync(out, "utf8"), message };
};

describe("the Android third-party notices", () => {
  it("list every npm package the bundle's source maps name, scripts and stylesheets, and nothing of Tjommie's own", () => {
    const { root, out } = fixture();
    expect(listWebBundlePackages(out, root)).toEqual([
      "node_modules/@scope/beta",
      "node_modules/alpha",
      "node_modules/alpha/node_modules/gamma",
      "node_modules/next",
      "node_modules/next/dist/compiled/react",
      "node_modules/pdfjs-dist",
    ]);
  });

  it("refuse a build without maps, and a map naming a file they cannot place", () => {
    const { root, out } = fixture();
    expect(() => listWebBundlePackages(join(root, "packages/ui/app"), root)).toThrow(/No source maps/);
    write(out, "_next/static/chunks/c.js.map", JSON.stringify({ version: 3, sources: ["turbopack:///[project]/node_modules/alpha/missing.js"] }));
    expect(() => listWebBundlePackages(out, root)).toThrow(/not in the project/);
    write(out, "_next/static/chunks/c.js.map", JSON.stringify({ version: 3, sources: ["webpack://elsewhere/x.js"] }));
    expect(() => listWebBundlePackages(out, root)).toThrow(/outside the project/);
  });

  it("give each package its name, version, licence and every licence and notice file, with React named inside next", () => {
    const { root, out } = fixture();
    const { text, message } = generate(root, listWebBundlePackages(out, root));
    expect(message).toContain("6 npm packages");
    expect(text.startsWith("Tjommie 0.9.0 for Android - third-party notices\n")).toBe(true);
    expect(text).toContain("  1. JavaScript packages (the 6 npm packages built into the app's screens)");
    expect(text).toContain("---- alpha 1.2.3 (MIT) ----\n\nMIT License");
    expect(text).not.toContain("\r");
    expect(text).toContain("---- @scope/beta 2.0.0 (Apache-2.0) ----\n\n[LICENSE.txt]\n\nApache License 2.0 text\n\n[NOTICE]\n\nBeta notice: made by the beta authors.");
    expect(text).toContain("---- gamma 0.1.0 ((MIT OR GPL-3.0)) ----");
    expect(text).toContain("---- react (the copy inside next 16.0.0) (MIT) ----");
    expect(text).toMatch(/---- pdfjs-dist 6\.5\.438 \(Apache-2\.0\) ----\n\nTjommie modifies PDF\.js/);
    expect(text).toContain("2. Fonts (Newsreader)\n********************************************************************************\n\nSIL Open Font License");
    // Sorted by name, scoped packages first, as the list was.
    expect(text.indexOf("---- @scope/beta")).toBeLessThan(text.indexOf("---- alpha"));
  });

  it("fail on a licence that is not on the accepted list, a package with no licence text, and a vendored copy whose licence is not MIT", () => {
    const { root } = fixture();
    write(root, "node_modules/copyleft/package.json", JSON.stringify({ name: "copyleft", version: "1.0.0", license: "GPL-3.0-only" }));
    write(root, "node_modules/copyleft/LICENSE", "GPL text");
    expect(() => generate(root, ["node_modules/copyleft"])).toThrow(/'GPL-3\.0-only', which is not on the accepted list/);
    write(root, "node_modules/bare/package.json", JSON.stringify({ name: "bare", version: "1.0.0", license: "MIT" }));
    expect(() => generate(root, ["node_modules/bare"])).toThrow(/has no licence text/);
    write(root, "node_modules/next/dist/compiled/odd/package.json", JSON.stringify({ name: "odd-builtin" }));
    write(root, "node_modules/next/dist/compiled/odd/LICENSE", "Some other licence");
    expect(() => generate(root, ["node_modules/next/dist/compiled/odd"])).toThrow(/is not MIT's/);
    expect(() => generate(root, ["../outside/node_modules/x"])).toThrow(/Not a package folder/);
    expect(() => generate(root, ["node_modules/alpha"], ["--crates", "x"])).toThrow(/takes no --crates/);
  });

  it("read the accepted licences from installer/about.toml and apply SPDX OR and AND", () => {
    const accepted = acceptedLicences(repo);
    expect([...accepted]).toEqual(expect.arrayContaining(["MIT", "Apache-2.0", "ISC", "BSD-3-Clause"]));
    expect(licenceAccepted("MIT", accepted)).toBe(true);
    expect(licenceAccepted("(MIT OR GPL-3.0)", accepted)).toBe(true);
    expect(licenceAccepted("MIT AND GPL-3.0", accepted)).toBe(false);
    expect(licenceAccepted("GPL-3.0", accepted)).toBe(false);
    expect(licenceAccepted("SEE LICENSE IN LICENSE", accepted)).toBe(false);
  });
});
