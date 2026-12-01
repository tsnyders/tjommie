import { spawnSync } from "node:child_process";
import { cpSync, existsSync, mkdirSync, mkdtempSync, readFileSync, readdirSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { dirname, join, resolve } from "node:path";
import { afterEach, describe, expect, it, vi } from "vitest";

// TEMPORARY, for one commit: proof that tools/bump-version.ts does what tools/bump-version.ps1 did. Both run on copies of the real files, to the
// same target, and every file must come out byte for byte the same with the same exit status. It needs PowerShell, so CI's Windows job runs it.
// Deleted together with the ps1.

vi.setConfig({ testTimeout: 180_000 });

const repo = resolve(import.meta.dirname, "..");
const shell = ["pwsh", "powershell"].find((candidate) => spawnSync(candidate, ["-NoProfile", "-Command", "exit 0"], { windowsHide: true }).status === 0);
const TARGET = "9.9.9";

const folders: string[] = [];
afterEach(() => { for (const folder of folders.splice(0)) rmSync(folder, { recursive: true, force: true }); });

function versionFiles(): string[] {
  const files = ["package.json", "package-lock.json", "packages/mobile/android/app/build.gradle", "packages/mobile/scripts/apply-native.mjs", "tjommie-rs/Cargo.toml", "tjommie-rs/Cargo.lock"];
  for (const entry of readdirSync(join(repo, "packages"), { withFileTypes: true })) if (entry.isDirectory() && existsSync(join(repo, "packages", entry.name, "package.json"))) files.push(`packages/${entry.name}/package.json`);
  for (const entry of readdirSync(join(repo, "tjommie-rs", "crates"), { withFileTypes: true })) if (entry.isDirectory()) files.push(`tjommie-rs/crates/${entry.name}/Cargo.toml`);
  return files;
}

// A copy of the real files with the given line ending, whatever this checkout's own is.
function copyOfRepo(eol: "\n" | "\r\n", edit: (file: string, text: string) => string = (_file, text) => text): string {
  const root = mkdtempSync(join(tmpdir(), "tjommie-bump-equivalence-"));
  folders.push(root);
  for (const file of versionFiles()) {
    mkdirSync(dirname(join(root, file)), { recursive: true });
    cpSync(join(repo, file), join(root, file));
    const unix = readFileSync(join(root, file), "utf8").replaceAll("\r\n", "\n");
    writeFileSync(join(root, file), edit(file, unix).replaceAll("\n", eol));
  }
  return root;
}
const snapshot = (root: string): Record<string, string> => Object.fromEntries(versionFiles().map((file) => [file, readFileSync(join(root, file)).toString("base64")]));

type Run = { status: number | null; stdout: string; output: string };
const run = (command: string, args: string[]): Run => {
  const result = spawnSync(command, args, { encoding: "utf8", windowsHide: true });
  return { status: result.status, stdout: result.stdout.replaceAll("\r\n", "\n").trimEnd(), output: `${result.stdout}${result.stderr}` };
};
const oldScript = (root: string, version: string): Run => run(shell ?? "pwsh", ["-NoProfile", "-NonInteractive", "-ExecutionPolicy", "Bypass", "-File", join(repo, "tools", "bump-version.ps1"), "-Version", version, "-Root", root]);
const newScript = (root: string, version: string): Run => run(process.execPath, [join(repo, "tools", "bump-version.ts"), version, "--root", root]);

describe.skipIf(shell === undefined)("tools/bump-version.ts does what tools/bump-version.ps1 did", () => {
  for (const [name, eol] of [["an LF tree", "\n"], ["a CRLF tree", "\r\n"]] as const) {
    it(`writes the same bytes and says the same on ${name}, the first time and the second`, () => {
      const oldRoot = copyOfRepo(eol);
      const newRoot = copyOfRepo(eol);
      const start = snapshot(newRoot);
      for (const time of ["first", "second"]) {
        const before = oldScript(oldRoot, TARGET);
        const after = newScript(newRoot, TARGET);
        expect(before.status, before.output).toBe(0);
        expect(after.status, after.output).toBe(0);
        expect(after.stdout, time).toBe(before.stdout);
        expect(snapshot(newRoot), time).toEqual(snapshot(oldRoot));
      }
      expect(snapshot(newRoot)).not.toEqual(start);
    });
  }

  it("refuses a tree that has changed shape with the same exit status, both leaving it as it was", () => {
    // The last replacement fails, after every other file has been changed in memory.
    const reshape = (file: string, text: string): string => (file === "tjommie-rs/Cargo.lock" ? text.replace('name = "transport"\n', 'name = "transport-x"\n') : text);
    const oldRoot = copyOfRepo("\n", reshape);
    const newRoot = copyOfRepo("\n", reshape);
    const start = snapshot(newRoot);
    const before = oldScript(oldRoot, TARGET);
    const after = newScript(newRoot, TARGET);
    expect(before.status, before.output).not.toBe(0);
    expect(after.status, after.output).toBe(before.status);
    expect(snapshot(oldRoot)).toEqual(start);
    expect(snapshot(newRoot)).toEqual(start);
  });
});
