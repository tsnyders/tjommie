import { existsSync, mkdirSync, readFileSync, statSync, writeFileSync } from "node:fs";
import { dirname, join, resolve } from "node:path";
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
//
//   node scripts/make-third-party-notices.ts --android --version <x.y.z> --npm <list.json> --out <third-party-notices.txt>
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
};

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

export function renderAndroidNotices(parts: { version: string; packages: NpmPackage[]; fonts: string }): string {
  const heading = (number: number, title: string): string => `${RULE}\n${number}. ${title}\n${RULE}\n\n`;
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
    "  2. Fonts (Newsreader)",
    "",
    heading(1, "JavaScript packages") + parts.packages.map(entry).join("\n\n"),
    "",
    heading(2, "Fonts (Newsreader)") + lf(parts.fonts),
    "",
  ].join("\n");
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
  const out = argument(args, "--out");
  for (const other of ["--mac", "--crates", "--speech", "--pdfium-licenses"]) {
    if (args.includes(other)) throw new Error(`The Android app is the web bundle and no Rust app, so --android takes no ${other}.`);
  }
  if (!version) throw new Error("--version is required.");
  if (!list) throw new Error("--npm is required (the list scripts/web-bundle-packages.ts writes).");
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
  const text = renderAndroidNotices({
    version,
    packages,
    fonts: read(join(repo, "packages", "ui", "public", "fonts", "Newsreader-OFL.txt"), "Newsreader's licence (Newsreader-OFL.txt)"),
  });
  mkdirSync(dirname(resolve(out)), { recursive: true });
  writeFileSync(out, text);
  return `Wrote ${out}: ${Buffer.byteLength(text)} bytes, ${packages.length} npm packages`;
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
