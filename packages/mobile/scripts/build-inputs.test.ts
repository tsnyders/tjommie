import { execFileSync } from "node:child_process";
import { lstatSync, mkdirSync, mkdtempSync, renameSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { dirname, join, resolve } from "node:path";
import { afterEach, expect, it } from "vitest";
import { buildInputHash } from "./build-inputs.ts";

const roots: string[] = [];
function put(repo: string, path: string, content = "original"): void {
  mkdirSync(dirname(join(repo, path)), { recursive: true });
  writeFileSync(join(repo, path), content);
}
function git(repo: string, args: string[]): void {
  execFileSync("git", args, { cwd: repo, windowsHide: true, stdio: "pipe" });
}
function fixture(): string {
  const repo = mkdtempSync(join(tmpdir(), "tjommie-build-inputs-"));
  roots.push(repo);
  git(repo, ["init", "--quiet"]);
  put(repo, ".gitignore", "node_modules/\n.next/\nout/\n*.tsbuildinfo\nnext-env.d.ts\n");
  for (const path of ["package.json", "package-lock.json", "tsconfig.json", "vitest.config.ts", "packages/mobile/src/main.ts", "packages/mobile/assets/icon.png"]) put(repo, path);
  git(repo, ["add", "."]);
  return repo;
}
afterEach(() => {
  for (const repo of roots.splice(0)) {
    const target = resolve(repo);
    if (dirname(target) !== resolve(tmpdir()) || !target.startsWith(join(resolve(tmpdir()), "tjommie-build-inputs-")) || lstatSync(target).isSymbolicLink()) {
      throw new Error("Refusing to remove a non-disposable build-inputs fixture.");
    }
    rmSync(target, { recursive: true, force: true, maxRetries: 5, retryDelay: 100 });
  }
});

it("hashes worktree content consistently before and after staging an untracked source", () => {
  const repo = fixture();
  const original = buildInputHash(repo);
  put(repo, "packages/mobile/src/new source.ts", "new code");
  const withUntracked = buildInputHash(repo);
  expect(withUntracked).not.toBe(original);
  git(repo, ["add", "packages/mobile/src/new source.ts"]);
  expect(buildInputHash(repo)).toBe(withUntracked);
});

it.each(["package.json", "package-lock.json", "tsconfig.json", "vitest.config.ts", "packages/mobile/src/main.ts", "packages/mobile/assets/icon.png", "packages/mobile/scripts/package.ts", "packages/ui/next.config.ts", "packages/ui/app/page.tsx", "scripts/prepare-ui.ts", "tjommie-rs/Cargo.lock", "tjommie-rs/crates/daemon/src/main.rs", "tjommie-rs/crates/daemon/tests/fixtures/fixture.db"])("detects changed or added build input %s", (path) => {
  const repo = fixture();
  const original = buildInputHash(repo);
  put(repo, path, "changed");
  expect(buildInputHash(repo)).not.toBe(original);
});

it("detects deletions and renames even when the file content is unchanged", () => {
  const repo = fixture();
  const original = buildInputHash(repo);
  const source = join(repo, "packages/mobile/src/main.ts");
  renameSync(source, join(repo, "packages/mobile/src/renamed.ts"));
  expect(buildInputHash(repo)).not.toBe(original);
  rmSync(join(repo, "packages/mobile/src/renamed.ts"));
  expect(buildInputHash(repo)).not.toBe(original);
});

it("ignores documentation and generated files, including accidentally tracked generated output", () => {
  const repo = fixture();
  const original = buildInputHash(repo);
  for (const path of ["README.md", "docs/plan.md", "packages/ui/AGENTS.md", "packages/ui/docs/readme.md", "packages/ui/out/index.html", "packages/ui/.next/build.js", "packages/ui/next-env.d.ts", "packages/ui/tsconfig.tsbuildinfo", "packages/mobile/node_modules/dependency.js", "tjommie-rs/SPEC.md", "tjommie-rs/crates/daemon/notes.md", "tjommie-rs/target/release/tjommie-daemon.exe", "tjommie-rs/target/debug/deps/daemon.d"]) put(repo, path, "generated or docs");
  git(repo, ["add", "--force", "packages/ui/out/index.html"]);
  expect(buildInputHash(repo)).toBe(original);
});

it("refuses to hash without the package manifests", () => {
  const repo = fixture();
  rmSync(join(repo, "package-lock.json"));
  expect(() => buildInputHash(repo)).toThrow("Missing packaging input: package-lock.json");
});
