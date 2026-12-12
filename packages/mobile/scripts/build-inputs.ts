import { execFileSync } from "node:child_process";
import { createHash } from "node:crypto";
import { lstatSync, readFileSync, type Stats } from "node:fs";
import { basename, join } from "node:path";

// The hash of every file a packaged build is made from. The Android packaging takes it before the UI build and checks it again
// after, so a source that changed in between fails the build. It began in the retired Electron app's packaged-provenance.ts.
const generated = new Set(["node_modules", ".next", "out", "dist", "dist-desktop", "coverage", ".cache", ".turbo", "test-results", "playwright-report"]);

function isBuildInput(path: string): boolean {
  const parts = path.split("/");
  if (parts.some((part) => generated.has(part)) || path.endsWith(".tsbuildinfo") || basename(path) === "next-env.d.ts") return false;
  if (parts[0] === "packages") {
    // Package instructions and documentation do not feed the build. Source assets of all types do.
    return !parts.includes("docs") && !(parts.length === 3 && path.endsWith(".md"));
  }
  if (parts[0] === "scripts") return true;
  // The shipped daemon is built from these sources, so a change to one makes an older package stale. Cargo's output and
  // the documents beside the code feed nothing.
  if (parts[0] === "tjommie-rs") return !parts.includes("target") && !path.endsWith(".md");
  return parts.length === 1 && (path === "package.json" || path === "package-lock.json" || path === ".npmrc" ||
    /^tsconfig(?:\.[^/]+)?\.json$/.test(path) || /^[^/]+\.config\.[^/]+$/.test(path));
}

function digest(content: Buffer | string): string {
  return createHash("sha256").update(content).digest("hex");
}

// Hash actual worktree bytes, including untracked inputs. Git HEAD, index contents and mtimes are irrelevant.
export function buildInputHash(repo: string): string {
  const listing = execFileSync("git", ["ls-files", "--cached", "--others", "--exclude-standard", "-z"], {
    cwd: repo, encoding: "utf8", windowsHide: true, maxBuffer: 16 * 1024 * 1024,
  });
  const entries: [string, string][] = [];
  for (const path of [...new Set(listing.split("\0").filter((path) => path && isBuildInput(path)))].sort()) {
    if (path.split("/").some((part) => part === ".." || part === ".") || path.startsWith("/")) throw new Error("Invalid packaging input path.");
    const file = join(repo, path);
    let stat: Stats;
    try { stat = lstatSync(file); }
    catch (error) {
      // `git ls-files --cached` includes tracked files deleted in the worktree. Their absence changes the hash.
      if (error && typeof error === "object" && "code" in error && error.code === "ENOENT") continue;
      throw error;
    }
    if (!stat.isFile() || stat.isSymbolicLink()) throw new Error(`Packaging input must be a regular file: ${path}`);
    entries.push([path, digest(readFileSync(file))]);
  }
  for (const required of ["package.json", "package-lock.json"]) {
    if (!entries.some(([path]) => path === required)) throw new Error(`Missing packaging input: ${required}`);
  }
  return digest(JSON.stringify(["tjommie-packaging-inputs-v1", entries]));
}

