import { existsSync, readdirSync, readFileSync, statSync, writeFileSync } from "node:fs";
import { dirname, join, relative, resolve, sep } from "node:path";
import { fileURLToPath } from "node:url";

// Which npm packages are in the phone app's interface, read from the bundler itself. The Android packaging builds the UI with
// TJOMMIE_UI_SOURCE_MAPS=1 (packages/ui/next.config.ts): Turbopack then writes a source map beside every script and stylesheet chunk, naming each file the chunk
// was made from (input source maps off, so the names are the files on disk, not a package's own sources). Every file under node_modules
// belongs to one package: the folder right under its last node_modules, or a package vendored inside that one (next's own copy of React is
// next/dist/compiled/react), which is the nearest folder with a package.json and a licence file of its own.
//
//   node scripts/web-bundle-packages.ts --ui-out <packages/ui/out> --out <list.json>
//
// The list is the package folders, relative to the repository, for make-third-party-notices.ts --android --npm. It fails on a map that
// names a file it cannot place, so nothing in the bundle goes unlisted.

const PROJECT = "turbopack:///[project]/";
// Turbopack's own runtime, which next ships (and next is listed as a package from its own files).
const RUNTIME = "turbopack:///[turbopack]/";
export const LICENCE_FILE = /^(?:licen[cs]e|copying|notice)(?:[.-][^/]*)?$/i;

const isLicenceFile = (folder: string, name: string): boolean => LICENCE_FILE.test(name) && statSync(join(folder, name)).isFile();
export const licenceFiles = (folder: string): string[] => readdirSync(folder).filter((name) => isLicenceFile(folder, name)).sort();

function mapSources(file: string): string[] {
  const map = JSON.parse(readFileSync(file, "utf8")) as { sources?: string[]; sections?: { map: { sources?: string[] } }[] };
  return [...(map.sources ?? []), ...(map.sections ?? []).flatMap((section) => section.map.sources ?? [])];
}

// The package folder a bundled file belongs to (relative to the repository, with forward slashes), or undefined for Tjommie's own files.
export function packageOf(repo: string, path: string): string | undefined {
  const at = path.lastIndexOf("node_modules/");
  if (at < 0) return undefined;
  const rest = path.slice(at + "node_modules/".length).split("/");
  const rootLength = rest[0].startsWith("@") ? 2 : 1;
  if (rest.length <= rootLength) throw new Error(`Not a file inside a package: ${path}`);
  const root = [path.slice(0, at + "node_modules/".length - 1), ...rest.slice(0, rootLength)].join("/");
  // The deepest folder between the file and the package's root that is a package of its own: a package.json and a licence beside it.
  let folder = dirname(path);
  while (folder.length > root.length) {
    const absolute = join(repo, folder);
    if (existsSync(join(absolute, "package.json")) && licenceFiles(absolute).length > 0) return folder;
    folder = dirname(folder);
  }
  return root;
}

export function listWebBundlePackages(uiOut: string, repo: string): string[] {
  const maps = (readdirSync(uiOut, { recursive: true }) as string[]).filter((name) => name.endsWith(".map")).map((name) => join(uiOut, name));
  if (maps.length === 0) throw new Error(`No source maps in ${uiOut}: build the UI with TJOMMIE_UI_SOURCE_MAPS=1.`);
  const packages = new Set<string>();
  for (const map of maps) {
    for (const source of mapSources(map)) {
      if (source.startsWith(RUNTIME)) continue;
      if (!source.startsWith(PROJECT)) throw new Error(`${map} names a file outside the project: ${source}`);
      const path = source.slice(PROJECT.length);
      if (path.split("/").includes("..") || !existsSync(join(repo, path))) throw new Error(`${map} names a file that is not in the project: ${path}`);
      const folder = packageOf(repo, path);
      if (folder) packages.add(folder);
    }
  }
  if (packages.size === 0) throw new Error(`The source maps in ${uiOut} name no npm package.`);
  return [...packages].sort();
}

function argument(args: string[], name: string): string | undefined {
  const index = args.indexOf(name);
  return index >= 0 ? args[index + 1] : undefined;
}

if (process.argv[1] && resolve(process.argv[1]) === fileURLToPath(import.meta.url)) {
  try {
    const args = process.argv.slice(2);
    const uiOut = argument(args, "--ui-out"), out = argument(args, "--out");
    if (!uiOut || !out) throw new Error("Use --ui-out <the UI's out folder> --out <list.json>.");
    const repo = resolve(import.meta.dirname, "..");
    const list = listWebBundlePackages(resolve(uiOut), repo);
    writeFileSync(out, `${JSON.stringify(list, null, 2)}\n`);
    console.log(`Wrote ${out}: ${list.length} packages in the web bundle (${relative(repo, resolve(uiOut)).split(sep).join("/")}).`);
  } catch (error: unknown) {
    console.error(error instanceof Error ? error.message : "Could not list the web bundle's packages.");
    process.exitCode = 1;
  }
}
