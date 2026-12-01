import { existsSync, readFileSync, readdirSync, statSync, writeFileSync } from "node:fs";
import { join, resolve } from "node:path";
import { parseArgs } from "node:util";

// Moves every place that carries Tjommie's version to a new one, in one step, so a release is not one forgotten file away from a mismatch:
//
//   node tools/bump-version.ts 0.6.0
//
//   package.json                         the root, and every packages/*/package.json
//   package-lock.json                    the root entry (twice) and the seven workspace packages' entries
//   packages/mobile/android/app/build.gradle   versionName, and versionCode (the next one, from the table below)
//   packages/mobile/scripts/apply-native.mjs   the table of versionCodes gets ["<version>", <next code>] (Android never reuses a code)
//   tjommie-rs/Cargo.toml                [workspace.package] version, which every crate inherits
//   tjommie-rs/crates/*/Cargo.toml       the version in each path dependency on another workspace crate (a pin of 0.5.0 would not accept 0.6.0)
//   tjommie-rs/Cargo.lock                the entries of the workspace's own crates (and no other crate's)
//
// It leaves alone what is not Tjommie's own version: other crates' and packages' versions in the locks, packages/transport/native, and the
// CHANGELOG (renamed at the release step by hand). Every file is read and every replacement counted BEFORE anything is written, so a file that
// has changed shape stops the whole run with nothing changed; line endings and the rest of each file are kept exactly as they are. Running it
// again with the same version changes nothing. It never goes down: a version below the current one is refused.
//
// --root is for the tests (a copy of these files); the default is the repository this script is in.

// The start of a line, which is only after "\n" (a pattern's own "^", used without the m flag, is the start of the file). JavaScript's m flag
// would also start a line after a lone "\r". For the same reason "[^\n]" is used rather than ".", which would stop at the "\r" of a CRLF line.
const LINE = String.raw`(?<![^\n])`;

function bumpVersion(args: string[]): string {
  const { values, positionals } = parseArgs({ args, options: { root: { type: "string" } }, allowPositionals: true });
  if (positionals.length > 1) throw new Error("Usage: node tools/bump-version.ts <x.y.z> [--root <dir>]");
  const version = positionals[0] ?? "";
  // Each part has to fit a signed 32-bit integer.
  if (!/^\d+\.\d+\.\d+$/.test(version) || version.split(".").some((part) => Number(part) > 2_147_483_647)) throw new Error(`The version must be x.y.z, not '${version}'.`);
  // An empty value (an unset variable, say) would resolve to the current folder, which may be the real tree.
  if (values.root === "") throw new Error("--root needs a folder.");
  const root = resolve(values.root ?? resolve(import.meta.dirname, ".."));
  const mustExist = (path: string): void => {
    if (!existsSync(path)) throw new Error(`Cannot find path '${path}' because it does not exist.`);
  };
  mustExist(root);

  // Every file, as text, by its path relative to the root, in the order first read. Nothing is written until all of them have been changed in memory.
  const texts = new Map<string, string>();
  const readText = (relative: string): string => {
    const path = join(root, relative);
    if (!statSync(path, { throwIfNoEntry: false })?.isFile()) throw new Error(`${relative} is missing (looked in ${root}).`);
    const known = texts.get(relative);
    if (known !== undefined) return known;
    const bytes = readFileSync(path);
    // This script writes UTF-8 without a byte order mark, so a file that has one is refused rather than quietly changed.
    if (bytes[0] === 0xef && bytes[1] === 0xbb && bytes[2] === 0xbf) throw new Error(`${relative} starts with a byte order mark; this script writes UTF-8 without one.`);
    const text = bytes.toString("utf8");
    texts.set(relative, text);
    return text;
  };

  // Replaces group 2 of every match of `pattern` (group 1 before it and group 3 after it are kept) with `value`, and insists on exactly
  // `expected` matches (`first`: only the first one counts, for a top-level key that a file may also repeat deeper down).
  const setGroup = (relative: string, pattern: string, value: string, expected: number, first = false): void => {
    const text = readText(relative);
    const found = [...text.matchAll(new RegExp(pattern, "g"))].length;
    const changing = first ? Math.min(found, 1) : found;
    if (changing !== expected) throw new Error(`${relative} has ${changing} place(s) matching ${pattern}, expected ${expected}. The file has changed shape: nothing was written.`);
    // A function, so that nothing in `value` is read as a "$1"-style reference.
    texts.set(relative, text.replace(new RegExp(pattern, first ? "" : "g"), (_match: string, before: string, _old: string, after: string) => before + value + after));
  };

  // The folders under `parent` that hold a `manifest`, by name.
  const members = (parent: string, manifest: string): string[] => {
    const folder = join(root, parent);
    mustExist(folder);
    return readdirSync(folder)
      .filter((name) => statSync(join(folder, name), { throwIfNoEntry: false })?.isDirectory() && statSync(join(folder, name, manifest), { throwIfNoEntry: false }) !== undefined)
      .sort((a, b) => a.localeCompare(b, "en", { sensitivity: "base" }));
  };

  // ---- the current version, and the refusal to go down
  const current = new RegExp(String.raw`${LINE}  "version": "(\d+\.\d+\.\d+)"`, "i").exec(readText("package.json"))?.[1];
  if (current === undefined) throw new Error("package.json has no top-level version.");
  const parts = (text: string): number[] => text.split(".").map(Number);
  const was = parts(current);
  const difference = parts(version).map((part, index) => part - was[index]).find((part) => part !== 0) ?? 0;
  if (difference < 0) throw new Error(`${version} is lower than the current version, ${current}; a version only goes up.`);

  // ---- npm: the root and each workspace package
  const packages = members("packages", "package.json");
  if (packages.length === 0) throw new Error(`No packages/*/package.json under ${root}.`);
  const topVersion = String.raw`${LINE}(  "version": ")([^"]+)(")`;
  setGroup("package.json", topVersion, version, 1, true);
  for (const name of packages) setGroup(`packages/${name}/package.json`, topVersion, version, 1, true);
  // package-lock.json: the lockfile's own top, the root workspace entry, and one entry per workspace package (named @tjommie/<x>).
  setGroup("package-lock.json", String.raw`^(\{\r?\n  "name": "[^"]+",\r?\n  "version": ")([^"]+)(")`, version, 1);
  setGroup("package-lock.json", String.raw`("packages": \{\r?\n    "": \{\r?\n      "name": "[^"]+",\r?\n      "version": ")([^"]+)(")`, version, 1);
  setGroup("package-lock.json", String.raw`("name": "@tjommie/[a-z-]+",\r?\n      "version": ")([^"]+)(")`, version, packages.length);

  // ---- Android: versionName, versionCode, and the table the code comes from
  const nativeScript = "packages/mobile/scripts/apply-native.mjs";
  const tablePattern = String.raw`${LINE}(const versionCodes = new Map\(\[)([^\n]*)(\]\);)`;
  const tableBody = new RegExp(tablePattern, "i").exec(readText(nativeScript))?.[2];
  if (tableBody === undefined) throw new Error("apply-native.mjs has no versionCodes table.");
  const entries = [...tableBody.matchAll(/\["(\d+\.\d+\.\d+)", (\d+)\]/g)].map((match) => ({ version: match[1], code: Number(match[2]) }));
  if (entries.length === 0) throw new Error("The versionCodes table in apply-native.mjs has no entries.");
  const known = entries.find((entry) => entry.version === version);
  const code = known?.code ?? Math.max(...entries.map((entry) => entry.code)) + 1;
  if (known === undefined) setGroup(nativeScript, tablePattern, `${tableBody}, ["${version}", ${code}]`, 1);
  const gradle = "packages/mobile/android/app/build.gradle";
  setGroup(gradle, String.raw`${LINE}(\s+versionCode )(\d+)()`, `${code}`, 1);
  setGroup(gradle, String.raw`${LINE}(\s+versionName ")([^"]+)(")`, version, 1);

  // ---- Rust: the workspace version, the pins on workspace crates, and the lock file's entries for them
  setGroup("tjommie-rs/Cargo.toml", String.raw`${LINE}(version = ")([^"]+)(")`, version, 1, true);
  const crates = members("tjommie-rs/crates", "Cargo.toml").map((folder) => `tjommie-rs/crates/${folder}/Cargo.toml`);
  const names = crates.map((relative) => {
    const name = new RegExp(String.raw`${LINE}name = "([^"]+)"`, "i").exec(readText(relative))?.[1];
    if (name === undefined) throw new Error(`${relative} has no package name.`);
    return name;
  });
  const alternation = names.map((name) => name.replace(/[.*+?^${}()|[\]\\]/g, String.raw`\$&`)).join("|");
  for (const relative of crates) {
    // { version = "x", path = "../y" } and { path = "../y", version = "x" }, for a dependency that is one of the workspace's own crates.
    for (const pattern of [
      String.raw`(\b(?:${alternation})\s*=\s*\{\s*version\s*=\s*")([^"]+)(",\s*path\s*=)`,
      String.raw`(\b(?:${alternation})\s*=\s*\{\s*path\s*=\s*"[^"]+",\s*version\s*=\s*")([^"]+)(")`,
    ]) {
      const count = [...readText(relative).matchAll(new RegExp(pattern, "g"))].length;
      if (count > 0) setGroup(relative, pattern, version, count);
    }
  }
  // Cargo.lock: only a package with one of those names and no `source` line (the workspace's own crates are path packages; a crate of the
  // same name from a registry has a source and is somebody else's).
  setGroup("tjommie-rs/Cargo.lock", String.raw`(${LINE}name = "(?:${alternation})"\r?\nversion = ")([^"]+)(")(?=\r?\n(?!source ))`, version, names.length);

  // ---- write everything, byte for byte except the versions
  const changed: string[] = [];
  for (const [relative, text] of texts) {
    const path = join(root, relative);
    if (readFileSync(path, "utf8") !== text) {
      writeFileSync(path, text, "utf8");
      changed.push(relative);
    }
  }
  if (changed.length === 0) return `Already at ${version} (Android versionCode ${code}): nothing to change.`;
  return `Now at ${version} (was ${current}), Android versionCode ${code}. Changed ${changed.length} file(s):\n  ${changed.join("\n  ")}`;
}

try {
  console.log(bumpVersion(process.argv.slice(2)));
} catch (error) {
  console.error(error instanceof Error ? error.message : String(error));
  process.exitCode = 1;
}
