import { existsSync, mkdirSync, readFileSync, statSync, writeFileSync } from "node:fs";
import { dirname, join, relative, resolve } from "node:path";
import { fileURLToPath } from "node:url";
import { PDF_WORKER_MODIFICATION } from "./pdfjs-worker.ts";
import { licenceFiles } from "./web-bundle-packages.ts";

// Writes third-party-notices.txt, the file the installer puts beside Tjommie.exe and the About screen shows. It is one file with five parts:
//
//   1. the Rust crates in the Windows binaries, from cargo-about (installer/about.toml and about.hbs; the release workflow runs it)
//   2. pdfium, with its own licence; the texts of what is inside it ship as files in resources\pdfium-licenses
//   3. the speech runtime: whisper.cpp, ggml, OpenAI Whisper and the model notice, from the verified speech bundle
//   4. the fonts, Archivo and JetBrains Mono (SIL Open Font License, tjommie-rs/design/fonts/OFL.txt)
//   5. the icon set, Lucide (ISC, with the MIT text for the icons derived from Feather; installer/third-party/LUCIDE-LICENSE.txt)
//
//   node scripts/make-third-party-notices.ts --version <x.y.z> --crates <cargo-about's output> --speech <the speech bundle folder>
//        --out <third-party-notices.txt> [--pdfium-licenses <the folder fetch-pdfium.ps1 -Licenses wrote>] [--strict]
//
// --mac writes the Mac app's (macOS plan M1.10) instead: the crates from cargo-about's aarch64-apple-darwin run, no
// speech runtime (the Mac app ships none, so it takes no --speech), and pdfium's licence folder inside Tjommie.app.
// installer/macos/bundle-app.sh puts the file in Contents/Resources, where the About screen reads it on a Mac.
//
// --android writes the phone app's: it is the UI's web bundle (packages/ui), not the Rust app, so it lists the npm packages in that bundle
// (--npm, the list scripts/web-bundle-packages.ts reads from the build's source maps), each with its name, version, licence and the texts of
// its licence and notice files, and the bundle's font, Newsreader. A package whose licence is not on installer/about.toml's accepted list,
// or that has no licence text, fails it, as cargo-about --fail does for a crate. packages/mobile/scripts/package.ts runs both before the APK
// is made and puts the file in the UI's out folder, the APK's web assets, where Settings → Third-party notices reads /third-party-notices.txt.
// It also lists the native libraries in the APK (--native, what the Gradle task tjommieNativeLicences in packages/mobile/android/app/
// native-licences.gradle writes): the open-source ones with each licence's text once, and Google's (Play services, ML Kit, some Firebase
// parts) in their own part, by the terms their POMs name. A POM licence not named below fails it, as an npm licence does.
//
//   node scripts/make-third-party-notices.ts --android --version <x.y.z> --npm <list.json> --native <native.json> --out <third-party-notices.txt>
//
// --strict is what a release passes: pdfium's licences are then required (a dry run on a branch that has no pdfium yet may leave them out, and
// the file says so). Everything else is always required: a part that is missing is an error, never a quietly shorter file. It reads files and
// writes one file; it fetches nothing.

export type Parts = {
  version: string;
  // The Mac app's notices: no speech runtime, and pdfium's licences inside the app.
  mac?: boolean;
  crates: string;
  pdfium: { release: string; source: string; license: string } | undefined;
  speech: { name: string; text: string }[];
  fonts: string;
  lucide: string;
  // The Mac app's web browser (0.9.0): the page scripts it puts into the pages it opens, each with its licence text.
  browser?: { name: string; text: string }[];
};

// The page scripts the Mac app's web browser puts into pages, and their licences under installer/third-party/mac.
export const MAC_BROWSER_FILES = [
  { name: "rrweb 2.4.0 (MIT)", file: "RRWEB-LICENSE.txt" },
  { name: "dom-accessibility-api 0.7.1 (MIT)", file: "DOM-ACCESSIBILITY-API-LICENSE.txt" },
] as const;

export const SPEECH_FILES = ["WHISPER-LICENSE.txt", "GGML-LICENSE.txt", "OPENAI-WHISPER-LICENSE.txt", "MODEL-NOTICE.txt"] as const;
const VERSION = /^\d+\.\d+\.\d+(?:[-+][0-9A-Za-z.-]+)?$/;
const RULE = "*".repeat(80);

// LF, whatever the source had: the crates' licence files come with both, and the About screen shows the text as it is.
const lf = (text: string): string => text.replaceAll("\r\n", "\n").replaceAll("\r", "\n").trim();

export function renderNotices(parts: Parts): string {
  const heading = (number: number, title: string): string => `${RULE}\n${number}. ${title}\n${RULE}\n\n`;
  const folder = parts.mac
    ? "are inside the app, as files, in the folder\nTjommie.app/Contents/Resources/pdfium-licenses"
    : "are installed beside this app, as files, in the folder\nresources\\pdfium-licenses";
  const pdfium = parts.pdfium
    ? `pdfium, the PDF engine behind the PDF viewer, release ${parts.pdfium.release} of the pdfium-binaries project (${parts.pdfium.source}).\n\n` +
      `pdfium's own licence follows. The licences of the libraries inside pdfium ${folder}.\n\n` +
      lf(parts.pdfium.license)
    : "pdfium is not part of this build, so its licences are not included.";
  // Each part: its line in the contents, its heading, and its text. The Mac app ships no speech runtime, so its notices
  // have no part for one, and the parts after it move up a number.
  const sections: [string, string, string][] = [
    [
      parts.mac
        ? "Rust crates (the app is written in Rust, and these are linked into it)"
        : "Rust crates (the app and its daemon are written in Rust, and these are linked into them)",
      "Rust crates",
      lf(parts.crates),
    ],
    ["pdfium (the PDF viewer)", "pdfium", pdfium],
    ...(parts.mac
      ? []
      : [[
          "Speech recognition (whisper.cpp, ggml, OpenAI Whisper and the speech model)",
          "Speech recognition (whisper.cpp, ggml, OpenAI Whisper, the model)",
          parts.speech.map((file) => `---- ${file.name} ----\n\n${lf(file.text)}`).join("\n\n"),
        ] satisfies [string, string, string]]),
    ["Fonts (Archivo and JetBrains Mono)", "Fonts (Archivo and JetBrains Mono)", lf(parts.fonts)],
    [
      "Icons (Lucide)",
      "Icons (Lucide, https://lucide.dev)",
      "The icons in the app are from the Lucide icon set, used under the ISC licence (and, for the icons derived from Feather, the MIT licence).\n\n" +
        lf(parts.lucide),
    ],
    ...(parts.mac
      ? [[
          "Web browser (rrweb, dom-accessibility-api and objc2-web-kit)",
          "Web browser (rrweb, dom-accessibility-api, objc2-web-kit)",
          "The web browser runs on the system's WebKit through the objc2-web-kit crate (Zlib OR Apache-2.0 OR MIT), listed with the " +
            "Rust crates above. It puts the page scripts below into the pages it opens.\n\n" +
            (parts.browser ?? []).map((file) => `---- ${file.name} ----\n\n${lf(file.text)}`).join("\n\n"),
        ] satisfies [string, string, string]]
      : []),
  ];
  return [
    `Tjommie ${parts.version} - third-party notices`,
    "",
    "Tjommie is made with the software below. Each part is used under its own licence, reproduced here or in the folder named.",
    "",
    ...sections.map(([line], index) => `  ${index + 1}. ${line}`),
    "",
    ...sections.flatMap(([, title, text], index) => [heading(index + 1, title) + text, ""]),
  ].join("\n");
}

function argument(args: string[], name: string): string | undefined {
  const index = args.indexOf(name);
  return index >= 0 ? args[index + 1] : undefined;
}

function read(file: string, what: string): string {
  if (!existsSync(file) || !statSync(file).isFile()) throw new Error(`${what} is missing: ${file}`);
  const text = readFileSync(file, "utf8");
  if (text.trim().length === 0) throw new Error(`${what} is empty: ${file}`);
  return text;
}

export type NpmPackage = { name: string; version: string; licence: string; texts: { name: string; text: string }[]; note?: string };

// A Maven library in the APK: group:artifact:version, and its licence (an SPDX id for an open-source one, the POM's name for Google's terms).
export type NativeLibrary = { id: string; licence: string; url?: string };
export type NativeLibraries = {
  // The Gradle projects that are npm packages (Capacitor's Android code), each with its licence texts, as the npm packages are.
  projects: NpmPackage[];
  openSource: NativeLibrary[];
  // Each distinct open-source licence's text, once.
  texts: { licence: string; text: string }[];
  google: NativeLibrary[];
};

export function renderAndroidNotices(parts: { version: string; packages: NpmPackage[]; native: NativeLibraries; fonts: string }): string {
  const heading = (number: number, title: string): string => `${RULE}\n${number}. ${title}\n${RULE}\n\n`;
  const { native } = parts;
  const entry = (item: NpmPackage): string =>
    [
      `---- ${item.name} ${item.version} (${item.licence}) ----`,
      ...(item.note ? [item.note] : []),
      ...item.texts.map((file) => (item.texts.length > 1 ? `[${file.name}]\n\n${lf(file.text)}` : lf(file.text))),
    ].join("\n\n");
  return [
    `Tjommie ${parts.version} for Android - third-party notices`,
    "",
    "Tjommie is made with the software below. Each part is used under its own licence, reproduced here.",
    "",
    `  1. JavaScript packages (the ${parts.packages.length} npm packages built into the app's screens)`,
    `  2. Android libraries, open source (the ${native.projects.length + native.openSource.length} native libraries in the app under an open-source licence)`,
    `  3. Android libraries under Google's terms (the ${native.google.length} native libraries from Google Play services, Firebase and ML Kit that are not open source)`,
    "  4. Fonts (Newsreader)",
    "",
    heading(1, "JavaScript packages") + parts.packages.map(entry).join("\n\n"),
    "",
    heading(2, "Android libraries, open source") +
      [
        "The app's Android code is built with these libraries. Capacitor's Android code comes first, with its licence; then each library, as group:artifact:version, with the licence its Maven POM names; then the full text of each of those licences, once.",
        ...native.projects.map(entry),
        native.openSource.map((library) => `${library.id} (${library.licence})`).join("\n"),
        ...native.texts.map((item) => `---- Licence: ${item.licence} ----\n\n${lf(item.text)}`),
      ].join("\n\n"),
    "",
    heading(3, "Android libraries under Google's terms") +
      [
        "These libraries are Google's and are not open source: each is used under the terms its Maven POM names, which can be read at the address given. They are listed as group:artifact:version, then the terms and their address.",
        native.google.length > 0 ? native.google.map((library) => `${library.id} - ${library.licence}, ${library.url ?? ""}`).join("\n") : "None.",
      ].join("\n\n"),
    "",
    heading(4, "Fonts (Newsreader)") + lf(parts.fonts),
    "",
  ].join("\n");
}

// The licences a native library's POM may name, by their exact names. An open-source one maps to its SPDX id, which must also be on
// installer/about.toml's accepted list, and has its text in installer/third-party/android. A name not here fails the notices: someone has to
// read the licence and add it on purpose, as for the accepted list.
export const NATIVE_OPEN_SOURCE: Record<string, string> = {
  "The Apache Software License, Version 2.0": "Apache-2.0",
  "The Apache License, Version 2.0": "Apache-2.0",
  "Apache License, Version 2.0": "Apache-2.0",
  "Apache 2.0": "Apache-2.0",
  "Apache-2.0": "Apache-2.0",
  "BSD-3-Clause": "BSD-3-Clause",
};
// Each licence's text. A BSD text carries its copyright holder, so it covers only the libraries named; another library under it fails until
// its own text is added.
const NATIVE_TEXTS: Record<string, { file: string; only?: string[] }> = {
  "Apache-2.0": { file: "Apache-2.0.txt" },
  "BSD-3-Clause": { file: "BSD-3-Clause-protobuf.txt", only: ["androidx.datastore:datastore-preferences-external-protobuf"] },
};
// Google's terms, by the exact names the POMs give. The owner approved listing libraries under these (2026-12-16), for the Android app's
// native libraries only: they are not on installer/about.toml's accepted list, which the Windows and Mac apps keep to.
export const GOOGLE_TERMS: ReadonlySet<string> = new Set(["Android Software Development Kit License", "ML Kit Terms of Service"]);

const xmlText = (text: string): string =>
  text.trim().replaceAll("&lt;", "<").replaceAll("&gt;", ">").replaceAll("&quot;", '"').replaceAll("&apos;", "'").replaceAll("&amp;", "&");

// The licences a POM names: each <license>'s <name> and <url>, in the order given. None if it has no <licenses>.
export function pomLicences(xml: string): { name: string; url: string }[] {
  const block = /<licenses>([\s\S]*?)<\/licenses>/.exec(xml.replace(/<!--[\s\S]*?-->/g, ""))?.[1] ?? "";
  return [...block.matchAll(/<license>([\s\S]*?)<\/license>/g)].map((match) => ({
    name: xmlText(/<name>([\s\S]*?)<\/name>/.exec(match[1])?.[1] ?? ""),
    url: xmlText(/<url>([\s\S]*?)<\/url>/.exec(match[1])?.[1] ?? ""),
  }));
}

type NativeList = { modules: { group: string; name: string; version: string; poms: string[] }[]; projects: string[] };

function nativeList(value: unknown, file: string): NativeList {
  const isStrings = (list: unknown): list is string[] => Array.isArray(list) && list.every((item) => typeof item === "string");
  const ok = typeof value === "object" && value !== null && "modules" in value && "projects" in value && Array.isArray(value.modules) && isStrings(value.projects) &&
    value.modules.length > 0 &&
    value.modules.every((item: unknown) => typeof item === "object" && item !== null && "group" in item && "name" in item && "version" in item && "poms" in item &&
      typeof item.group === "string" && typeof item.name === "string" && typeof item.version === "string" && isStrings(item.poms) && item.poms.length > 0);
  if (!ok) throw new Error(`The native library list is not what tjommieNativeLicences writes: ${file}`);
  return value as NativeList;
}

// The native libraries from tjommieNativeLicences' list: each Maven module by the first POM in its chain that names a licence, and each Gradle
// project that is an npm package (Capacitor's) as that package. A project inside packages/mobile/android is Tjommie's own (the app, and the
// cordova plugins project cap sync makes). Every problem is reported at once, so one failed build names every licence to read.
export function readNativeLibraries(repo: string, file: string, accepted: Set<string>): NativeLibraries {
  const list = nativeList(JSON.parse(read(file, "The native library list")), file);
  const problems: string[] = [];
  const projects: NpmPackage[] = [];
  for (const folder of list.projects) {
    const path = relative(repo, folder).replaceAll("\\", "/");
    if (path === "packages/mobile/android" || path.startsWith("packages/mobile/android/")) continue;
    const at = path.lastIndexOf("node_modules/");
    const rest = at < 0 ? [] : path.slice(at + "node_modules/".length).split("/");
    if (at < 0 || path.startsWith("../") || rest.length < (rest[0]?.startsWith("@") ? 2 : 1)) {
      problems.push(`The Gradle project in ${folder} is neither Tjommie's nor an npm package's.`);
      continue;
    }
    try {
      projects.push(readNpmPackage(repo, path.slice(0, at + "node_modules/".length) + rest.slice(0, rest[0].startsWith("@") ? 2 : 1).join("/"), accepted));
    } catch (error: unknown) {
      problems.push(error instanceof Error ? error.message : String(error));
    }
  }
  const openSource: NativeLibrary[] = [];
  const google: NativeLibrary[] = [];
  const used = new Set<string>();
  for (const module of list.modules) {
    const id = `${module.group}:${module.name}:${module.version}`;
    const licences = module.poms.map((pom) => pomLicences(read(pom, `The POM of ${id}`))).find((found) => found.length > 0) ?? [];
    const open = licences.map((licence) => NATIVE_OPEN_SOURCE[licence.name]).find((spdx) => spdx !== undefined && accepted.has(spdx));
    if (open) {
      const only = NATIVE_TEXTS[open]?.only;
      if (!NATIVE_TEXTS[open] || (only && !only.includes(`${module.group}:${module.name}`))) {
        problems.push(`${id} is under ${open}, and installer/third-party/android has no ${open} text for it (its copyright holder is part of the text).`);
        continue;
      }
      used.add(open);
      openSource.push({ id, licence: open });
    } else if (licences.length > 0 && licences.every((licence) => GOOGLE_TERMS.has(licence.name))) {
      google.push({ id, licence: licences.map((licence) => licence.name).join(" / "), url: licences.map((licence) => licence.url).join(" , ") });
    } else {
      const names = licences.map((licence) => `'${licence.name}'`).join(", ");
      problems.push(licences.length === 0 ? `${id}'s POM names no licence.` : `${id} is under ${names}, which the Android notices do not know. Read the licence before adding it.`);
    }
  }
  if (problems.length > 0) throw new Error(`The native libraries in the APK cannot all be listed:\n  ${problems.join("\n  ")}`);
  const byId = (a: { id: string }, b: { id: string }): number => a.id.localeCompare(b.id, "en");
  const unique = <T extends { id: string }>(items: T[]): T[] => [...new Map(items.map((item) => [item.id, item])).values()].sort(byId);
  return {
    projects: [...new Map(projects.map((item) => [`${item.name}@${item.version}`, item])).values()].sort((a, b) => a.name.localeCompare(b.name, "en")),
    openSource: unique(openSource),
    texts: [...used].sort().map((licence) => ({ licence, text: read(join(repo, "installer", "third-party", "android", NATIVE_TEXTS[licence].file), `The ${licence} text`) })),
    google: unique(google),
  };
}

// installer/about.toml's `accepted` list: the one list of licences a shipped part may be under, for the npm packages too.
export function acceptedLicences(repo: string): Set<string> {
  const toml = read(join(repo, "installer", "about.toml"), "installer/about.toml");
  const list = /^accepted\s*=\s*\[([\s\S]*?)^\]/m.exec(toml)?.[1];
  if (!list) throw new Error("installer/about.toml has no accepted list.");
  return new Set([...list.replace(/#.*$/gm, "").matchAll(/"([^"]+)"/g)].map((match) => match[1]));
}

// An SPDX expression from package.json: "MIT", "(MIT OR Apache-2.0)". Any one choice of an OR is enough; anything with an AND needs every part.
export function licenceAccepted(expression: string, accepted: Set<string>): boolean {
  const ids = expression.replace(/[()]/g, " ").trim().split(/\s+(?:OR|AND)\s+/).map((id) => id.trim());
  if (ids.some((id) => id.length === 0 || /\s/.test(id))) return false;
  return /\sAND\s/.test(expression) ? ids.every((id) => accepted.has(id)) : ids.some((id) => accepted.has(id));
}

const MIT_GRANT = /Permission is hereby granted, free of charge, to any person obtaining a copy/;

// One package folder from the --npm list: its name, version and licence from its package.json, and its licence and notice files. A package
// next vendors (next/dist/compiled/react) has a renamed package.json with no version or licence, so it is named by its folder, versioned as
// the copy inside the package that holds it, and its licence is MIT only if its licence text is MIT's grant; anything else fails.
export function readNpmPackage(repo: string, folder: string, accepted: Set<string>): NpmPackage {
  const at = folder.lastIndexOf("node_modules/");
  if (at < 0 || folder.split("/").includes("..")) throw new Error(`Not a package folder under node_modules: ${folder}`);
  const absolute = join(repo, folder);
  const manifest = JSON.parse(read(join(absolute, "package.json"), `${folder}/package.json`)) as { name?: unknown; version?: unknown; license?: unknown };
  const rest = folder.slice(at + "node_modules/".length).split("/");
  const rootLength = rest[0].startsWith("@") ? 2 : 1;
  const texts = licenceFiles(absolute).map((name) => ({ name, text: read(join(absolute, name), `${folder}/${name}`) }));
  if (texts.length === 0) throw new Error(`${folder} has no licence text (LICENSE, LICENCE, COPYING or NOTICE).`);
  let name: string, version: string, licence: string;
  if (rest.length === rootLength) {
    if (typeof manifest.name !== "string" || typeof manifest.version !== "string") throw new Error(`${folder}/package.json has no name or version.`);
    if (typeof manifest.license !== "string") throw new Error(`${manifest.name} ${manifest.version} does not name its licence in package.json.`);
    [name, version, licence] = [manifest.name, manifest.version, manifest.license];
  } else {
    const holder = JSON.parse(read(join(repo, folder.slice(0, at), "node_modules", ...rest.slice(0, rootLength), "package.json"), "the package.json of the package that holds it")) as { name?: unknown; version?: unknown };
    const parent = rest[rest.length - 2];
    name = parent.startsWith("@") ? `${parent}/${rest[rest.length - 1]}` : rest[rest.length - 1];
    version = `(the copy inside ${String(holder.name)} ${String(holder.version)})`;
    if (typeof manifest.license === "string") licence = manifest.license;
    else if (texts.some((file) => MIT_GRANT.test(file.text.replace(/\s+/g, " ")))) licence = "MIT";
    else throw new Error(`${folder} does not name its licence, and its licence text is not MIT's.`);
  }
  if (!licenceAccepted(licence, accepted)) {
    throw new Error(`${name} ${version} is under '${licence}', which is not on the accepted list in installer/about.toml. Read the licence before adding it.`);
  }
  return { name, version, licence, texts };
}

function makeAndroidNotices(args: string[], repo: string): string {
  const version = argument(args, "--version");
  const list = argument(args, "--npm");
  const nativeFile = argument(args, "--native");
  const out = argument(args, "--out");
  for (const other of ["--mac", "--crates", "--speech", "--pdfium-licenses"]) {
    if (args.includes(other)) throw new Error(`The Android app is the web bundle and no Rust app, so --android takes no ${other}.`);
  }
  if (!version) throw new Error("--version is required.");
  if (!list) throw new Error("--npm is required (the list scripts/web-bundle-packages.ts writes).");
  if (!nativeFile) throw new Error("--native is required (the list the Gradle task tjommieNativeLicences writes).");
  if (!out) throw new Error("--out is required.");
  if (!VERSION.test(version)) throw new Error(`The version must be x.y.z, not '${version}'.`);
  const folders: unknown = JSON.parse(read(list, "The npm package list"));
  if (!Array.isArray(folders) || folders.length === 0 || folders.some((folder) => typeof folder !== "string")) throw new Error(`The npm package list is not a list of package folders: ${list}`);
  const accepted = acceptedLicences(repo);
  const seen = new Map<string, NpmPackage>();
  for (const folder of folders as string[]) {
    const item = readNpmPackage(repo, folder, accepted);
    const key = `${item.name}@${item.version}`;
    // The same release installed twice (one copy nested under a package that pins it) is one entry.
    if (!seen.has(key)) seen.set(key, item);
  }
  const packages = [...seen.values()].sort((a, b) => a.name.localeCompare(b.name, "en") || a.version.localeCompare(b.version, "en"));
  // PDF.js is in the bundle (its viewer's styles) and beside it, in /pdfjs, with one change of Tjommie's to its worker.
  for (const item of packages) {
    if (item.name === "pdfjs-dist") {
      item.note = `${PDF_WORKER_MODIFICATION}\nThe licences of PDF.js's standard fonts are in the app beside them, in pdfjs/standard_fonts.`;
    }
  }
  const native = readNativeLibraries(repo, nativeFile, accepted);
  const text = renderAndroidNotices({
    version,
    packages,
    native,
    fonts: read(join(repo, "packages", "ui", "public", "fonts", "Newsreader-OFL.txt"), "Newsreader's licence (Newsreader-OFL.txt)"),
  });
  mkdirSync(dirname(resolve(out)), { recursive: true });
  writeFileSync(out, text);
  return `Wrote ${out}: ${Buffer.byteLength(text)} bytes, ${packages.length} npm packages, ${native.projects.length + native.openSource.length} open-source native libraries, ${native.google.length} under Google's terms`;
}

export function makeThirdPartyNotices(args: string[], repo = resolve(import.meta.dirname, "..")): string {
  if (args.includes("--android")) return makeAndroidNotices(args, repo);
  const version = argument(args, "--version");
  const cratesFile = argument(args, "--crates");
  const speechDir = argument(args, "--speech");
  const out = argument(args, "--out");
  const pdfiumDir = argument(args, "--pdfium-licenses");
  const strict = args.includes("--strict");
  const mac = args.includes("--mac");
  if (!version) throw new Error("--version is required.");
  if (!cratesFile) throw new Error("--crates is required (the output of cargo-about).");
  if (!mac && !speechDir) throw new Error("--speech is required (the speech bundle folder).");
  if (mac && speechDir) throw new Error("The Mac app ships no speech runtime, so --mac takes no --speech.");
  if (!out) throw new Error("--out is required.");
  if (!VERSION.test(version)) throw new Error(`The version must be x.y.z, not '${version}'.`);

  const crates = read(cratesFile, "The cargo-about output");
  // A file with no crates in it is cargo-about having failed quietly, not a notice: every licence section names who uses it.
  if (!/^Used by:$/m.test(crates.replaceAll("\r\n", "\n"))) throw new Error(`The cargo-about output has no crates in it: ${cratesFile}`);
  // The Mac app's web browser is WebKit through objc2-web-kit: a Mac crate list without it is not the Mac app's.
  if (mac && !/^\s+objc2-web-kit /m.test(crates)) throw new Error(`The Mac app's crates must include objc2-web-kit (its web browser): ${cratesFile}`);

  let pdfium: Parts["pdfium"];
  if (pdfiumDir) {
    const recorded = JSON.parse(readFileSync(join(repo, "installer", "tool-hashes.json"), "utf8")) as { pdfium?: { version?: string | null; source?: string | null } };
    if (!recorded.pdfium?.version || !recorded.pdfium.source) throw new Error("installer/tool-hashes.json does not record pdfium's release and source.");
    pdfium = { release: recorded.pdfium.version, source: recorded.pdfium.source, license: read(join(pdfiumDir, "LICENSE"), "pdfium's LICENSE") };
  } else if (strict) {
    throw new Error("pdfium's licences are required for a release (--pdfium-licenses) and none were given.");
  }

  const parts: Parts = {
    version,
    mac,
    crates,
    pdfium,
    speech: speechDir ? SPEECH_FILES.map((name) => ({ name, text: read(join(speechDir, name), `The speech bundle's ${name}`) })) : [],
    fonts: read(join(repo, "tjommie-rs", "design", "fonts", "OFL.txt"), "The fonts' licence (OFL.txt)"),
    lucide: read(join(repo, "installer", "third-party", "LUCIDE-LICENSE.txt"), "The Lucide licence"),
    browser: mac ? MAC_BROWSER_FILES.map(({ name, file }) => ({ name, text: read(join(repo, "installer", "third-party", "mac", file), `${name}'s licence`) })) : undefined,
  };
  const text = renderNotices(parts);
  mkdirSync(dirname(resolve(out)), { recursive: true });
  writeFileSync(out, text);
  return `Wrote ${out}: ${Buffer.byteLength(text)} bytes${pdfium ? "" : " (without pdfium)"}`;
}

if (process.argv[1] && resolve(process.argv[1]) === fileURLToPath(import.meta.url)) {
  try {
    console.log(makeThirdPartyNotices(process.argv.slice(2)));
  } catch (error: unknown) {
    console.error(error instanceof Error ? error.message : "Could not write the third-party notices.");
    process.exitCode = 1;
  }
}
