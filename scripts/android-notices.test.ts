import { copyFileSync, mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { dirname, join, resolve } from "node:path";
import { afterEach, describe, expect, it } from "vitest";
import { GOOGLE_TERMS, acceptedLicences, licenceAccepted, makeThirdPartyNotices, pomLicences } from "./make-third-party-notices.ts";
import { listWebBundlePackages } from "./web-bundle-packages.ts";

// The Android app's third-party notices: scripts/web-bundle-packages.ts reads the npm packages in the UI's web bundle from the build's
// source maps, and make-third-party-notices.ts --android writes their names, versions, licences and licence texts, and the native libraries
// the Gradle task tjommieNativeLicences lists with their POMs. These tests build a stand-in repository (node_modules, an out folder with a
// map, POMs, the real accepted list and native licence texts) in a temporary folder.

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
  for (const name of ["Apache-2.0.txt", "BSD-3-Clause-protobuf.txt", "MIT-rrweb.txt"]) write(root, `installer/third-party/android/${name}`, readFileSync(join(repo, "installer", "third-party", "android", name), "utf8"));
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
  pkg("node_modules/@capacitor/android", { name: "@capacitor/android", version: "8.0.0", license: "MIT" }, { "capacitor/build.gradle": "", LICENSE: `${MIT}Capacitor` });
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
// A POM as Maven Central and Google's repository serve them: a namespace, and <licenses> or a <parent> to take them from.
const pom = (licences: [string, string][], parent = ""): string =>
  `<?xml version="1.0" encoding="UTF-8"?>\n<project xmlns="http://maven.apache.org/POM/4.0.0">\n  <modelVersion>4.0.0</modelVersion>${parent}\n` +
  (licences.length > 0 ? `  <licenses>\n${licences.map(([name, url]) => `    <license>\n      <name>${name}</name>\n      <url>${url}</url>\n      <distribution>repo</distribution>\n    </license>\n`).join("")}  </licenses>\n` : "") +
  "</project>\n";
const APACHE: [string, string] = ["The Apache Software License, Version 2.0", "http://www.apache.org/licenses/LICENSE-2.0.txt"];
const SDK: [string, string] = ["Android Software Development Kit License", "https://developer.android.com/studio/terms.html"];
// What tjommieNativeLicences writes for the stand-in: the app and Capacitor's Android code as projects, and Maven modules with their POMs.
function nativeFixture(root: string, modules: { id: string; poms: string[] }[]): string {
  const list = {
    projects: [join(root, "packages/mobile/android/app"), join(root, "node_modules/@capacitor/android/capacitor"), join(root, "packages/mobile/android/capacitor-cordova-android-plugins")],
    modules: modules.map(({ id, poms }, index) => {
      const [group, name, version] = id.split(":");
      return { group, name, version, poms: poms.map((text, depth) => { const file = join(root, "poms", `${index}-${depth}.pom`); write(root, `poms/${index}-${depth}.pom`, text); return file; }) };
    }),
  };
  write(root, "native.json", JSON.stringify(list));
  return join(root, "native.json");
}
const NATIVE = [
  { id: "androidx.core:core:1.17.0", poms: [pom([APACHE])] },
  { id: "org.jspecify:jspecify:1.0.0", poms: [pom([["The Apache License, Version 2.0", "https://www.apache.org/licenses/LICENSE-2.0.txt"]])] },
  // No <licenses> of its own: its parent's are its licences.
  { id: "org.example:child:2.0", poms: [pom([], "\n  <parent><groupId>org.example</groupId><artifactId>parent</artifactId><version>1</version></parent>"), pom([["Apache License, Version 2.0", "https://www.apache.org/licenses/LICENSE-2.0.txt"]])] },
  { id: "androidx.datastore:datastore-preferences-external-protobuf:1.1.7", poms: [pom([["BSD-3-Clause", "https://opensource.org/licenses/BSD-3-Clause"]])] },
  { id: "com.google.android.gms:play-services-basement:18.3.0", poms: [pom([SDK])] },
  { id: "com.google.mlkit:common:18.9.0", poms: [pom([["ML Kit Terms of Service", "https://developers.google.com/ml-kit/terms"]])] },
];
const generate = (root: string, list: string[], more: string[] = [], native = NATIVE): { text: string; message: string } => {
  const npm = join(root, "list.json"), out = join(root, "notices.txt");
  writeFileSync(npm, JSON.stringify(list));
  const message = makeThirdPartyNotices(["--android", "--version", "0.9.0", "--npm", npm, "--native", nativeFixture(root, native), "--out", out, ...more], root);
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
    expect(text).toContain("4. Fonts (Newsreader)\n********************************************************************************\n\nSIL Open Font License");
    // Sorted by name, scoped packages first, as the list was.
    expect(text.indexOf("---- @scope/beta")).toBeLessThan(text.indexOf("---- alpha"));
  });

  it("give rrweb's packages, which publish no licence file, their repository's MIT text", () => {
    const { root } = fixture();
    write(root, "node_modules/@rrweb/types/package.json", JSON.stringify({ name: "@rrweb/types", version: "2.4.0", license: "MIT" }));
    const { text } = generate(root, ["node_modules/@rrweb/types"]);
    expect(text).toMatch(/---- @rrweb\/types 2\.4\.0 \(MIT\) ----\n\nMIT License\n\nCopyright \(c\) 2018 Contributors/);
  });

  it("fail on a licence that is not on the accepted list, a package with no licence text, and a vendored copy whose licence is not MIT", () => {
    const { root } = fixture();
    write(root, "node_modules/copyleft/package.json", JSON.stringify({ name: "copyleft", version: "1.0.0", license: "GPL-3.0-only" }));
    write(root, "node_modules/copyleft/LICENSE", "GPL text");
    expect(() => generate(root, ["node_modules/copyleft"])).toThrow(/'GPL-3\.0-only', which is not on the accepted list/);
    write(root, "node_modules/bare/package.json", JSON.stringify({ name: "bare", version: "1.0.0", license: "MIT" }));
    expect(() => generate(root, ["node_modules/bare"])).toThrow(/has no licence text/);
    write(root, "node_modules/rrweb/package.json", JSON.stringify({ name: "rrweb", version: "2.4.0", license: "Apache-2.0" }));
    expect(() => generate(root, ["node_modules/rrweb"])).toThrow(/has no licence text/); // the kept text is only for the licence it names
    write(root, "node_modules/next/dist/compiled/odd/package.json", JSON.stringify({ name: "odd-builtin" }));
    write(root, "node_modules/next/dist/compiled/odd/LICENSE", "Some other licence");
    expect(() => generate(root, ["node_modules/next/dist/compiled/odd"])).toThrow(/is not MIT's/);
    expect(() => generate(root, ["../outside/node_modules/x"])).toThrow(/Not a package folder/);
    expect(() => generate(root, ["node_modules/alpha"], ["--crates", "x"])).toThrow(/takes no --crates/);
  });

  it("list the native libraries: Capacitor's with its text, open-source ones with each licence's text once, and Google's in their own part", () => {
    const { root } = fixture();
    const { text, message } = generate(root, ["node_modules/alpha"]);
    expect(message).toContain("5 open-source native libraries, 2 under Google's terms");
    expect(text).toContain("  2. Android libraries, open source (the 5 native libraries in the app under an open-source licence)");
    expect(text).toContain("  3. Android libraries under Google's terms (the 2 native libraries from Google Play services, Firebase and ML Kit that are not open source)");
    const open = text.slice(text.indexOf("\n2. Android libraries, open source\n"), text.indexOf("\n3. Android libraries under Google's terms\n"));
    expect(open).toContain("---- @capacitor/android 8.0.0 (MIT) ----\n\nMIT License");
    expect(open).toContain([
      "androidx.core:core:1.17.0 (Apache-2.0)",
      "androidx.datastore:datastore-preferences-external-protobuf:1.1.7 (BSD-3-Clause)",
      "org.example:child:2.0 (Apache-2.0)",
      "org.jspecify:jspecify:1.0.0 (Apache-2.0)",
    ].join("\n"));
    expect(open.split("---- Licence: Apache-2.0 ----").length, "the Apache text once").toBe(2);
    expect(open).toContain("---- Licence: Apache-2.0 ----\n\nApache License\n                           Version 2.0, January 2004");
    expect(open).toContain("---- Licence: BSD-3-Clause ----\n\nCopyright 2008 Google Inc.");
    expect(open, "Tjommie's own projects are not listed").not.toContain("capacitor-cordova-android-plugins");
    const google = text.slice(text.indexOf("\n3. Android libraries under Google's terms\n"), text.indexOf("\n4. Fonts (Newsreader)\n"));
    expect(google).toContain("com.google.android.gms:play-services-basement:18.3.0 - Android Software Development Kit License, https://developer.android.com/studio/terms.html\n" +
      "com.google.mlkit:common:18.9.0 - ML Kit Terms of Service, https://developers.google.com/ml-kit/terms");
    expect(google).not.toContain("Apache-2.0");
    expect([...GOOGLE_TERMS]).toEqual(["Android Software Development Kit License", "ML Kit Terms of Service"]);
  });

  it("fail on every native licence it does not know at once, a POM with none, another BSD library, and a project that is not an npm package", () => {
    const { root } = fixture();
    const run = (native: { id: string; poms: string[] }[]): (() => unknown) => () => generate(root, ["node_modules/alpha"], [], native);
    let message = "";
    try {
      run([
        { id: "org.gpl:lib:1", poms: [pom([["GNU General Public License, version 3", "https://www.gnu.org/licenses/gpl-3.0.txt"]])] },
        { id: "com.google:sdk-and-gpl:1", poms: [pom([SDK, ["GPL", "x"]])] },
        { id: "org.none:lib:1", poms: [pom([])] },
        { id: "org.other:bsd:1", poms: [pom([["BSD-3-Clause", "https://opensource.org/licenses/BSD-3-Clause"]])] },
      ])();
    } catch (error: unknown) {
      message = error instanceof Error ? error.message : "";
    }
    expect(message).toContain("org.gpl:lib:1 is under 'GNU General Public License, version 3', which the Android notices do not know.");
    expect(message).toContain("com.google:sdk-and-gpl:1 is under 'Android Software Development Kit License', 'GPL'");
    expect(message).toContain("org.none:lib:1's POM names no licence.");
    expect(message).toContain("org.other:bsd:1 is under BSD-3-Clause, and installer/third-party/android has no BSD-3-Clause text for it");
    // Google's terms are accepted for the Android native libraries only, never for an npm package or a crate.
    expect(acceptedLicences(repo).has("Android Software Development Kit License")).toBe(false);
    write(root, "node_modules/odd/package.json", JSON.stringify({ name: "odd", version: "1.0.0", license: "Android Software Development Kit License" }));
    write(root, "node_modules/odd/LICENSE", "terms");
    expect(() => generate(root, ["node_modules/odd"])).toThrow(/not on the accepted list/);
    write(root, "native.json", JSON.stringify({ projects: [join(root, "elsewhere/lib")], modules: [{ group: "a", name: "b", version: "1", poms: [join(root, "poms/0-0.pom")] }] }));
    const npm = join(root, "list.json");
    writeFileSync(npm, JSON.stringify(["node_modules/alpha"]));
    expect(() => makeThirdPartyNotices(["--android", "--version", "0.9.0", "--npm", npm, "--native", join(root, "native.json"), "--out", join(root, "n.txt")], root)).toThrow(/neither Tjommie's nor an npm package's/);
    expect(() => makeThirdPartyNotices(["--android", "--version", "0.9.0", "--npm", npm, "--out", join(root, "n.txt")], root)).toThrow(/--native is required/);
    write(root, "native.json", JSON.stringify({ projects: [], modules: [] }));
    expect(() => makeThirdPartyNotices(["--android", "--version", "0.9.0", "--npm", npm, "--native", join(root, "native.json"), "--out", join(root, "n.txt")], root)).toThrow(/not what tjommieNativeLicences writes/);
  });

  it("read a POM's licences, with entities and comments", () => {
    expect(pomLicences(pom([["Apache &amp; more", "u"]]))).toEqual([{ name: "Apache & more", url: "u" }]);
    expect(pomLicences(`<project><!-- <licenses><license><name>x</name></license></licenses> --></project>`)).toEqual([]);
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
