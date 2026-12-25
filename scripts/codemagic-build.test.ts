import { spawnSync } from "node:child_process";
import { chmodSync, existsSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { delimiter, join, resolve } from "node:path";
import { afterEach, describe, expect, it } from "vitest";

// scripts/codemagic-build.sh against a stand-in curl that answers as Codemagic's API does (and a sleep that does not wait). It runs on
// GitHub's Linux runners alone, so it is checked where bash, jq and unzip are.
const script = resolve(import.meta.dirname, "codemagic-build.sh");
const commit = "a".repeat(40);
const tagObject = "c".repeat(40);
const token = "stand-in-token";
const scratch: string[] = [];
afterEach(() => { for (const path of scratch.splice(0)) rmSync(path, { recursive: true, force: true }); });

type Build = { status: string; hash?: string | null; message?: string };

function run(builds: (Build | "not found")[], extra: Record<string, string> = {}) {
  const dir = mkdtempSync(join(tmpdir(), "tjommie-codemagic-"));
  scratch.push(dir);
  const tool = (name: string, text: string): void => { writeFileSync(join(dir, name), `#!/usr/bin/env bash\n${text}`); chmodSync(join(dir, name), 0o755); };
  tool("sleep", "exit 0\n");
  // Each call's arguments are recorded, then the call is answered by its address; a poll takes the next file, and the last one again.
  tool("curl", `printf '%s\\n' "$*" >> "$STAND_IN/calls"
case "$*" in
  *"/cancel"*) exit 0 ;;
  *"/user/apps"*) echo '{"data":[{"id":"other","name":"else","archived":false},{"id":"app1","name":"Tjommie","archived":false}]}' ;;
  *"/apps/app1/builds"*) echo '{"data":{"id":"build1"}}' ;;
  *"/builds/build1"*)
    n=$(cat "$STAND_IN/n" 2>/dev/null || echo 0); [ -e "$STAND_IN/poll$((n + 1))" ] && echo $((n + 1)) > "$STAND_IN/n"
    cat "$STAND_IN/poll$n"; ! grep -q 'not found' "$STAND_IN/poll$n" ;;
  *"https://files.example.test/zip"*) while [ "$1" != -o ]; do shift; done; cp "$STAND_IN/mac-build.zip" "$2" ;;
  *) exit 9 ;;
esac
`);
  // GitHub's answer about the tag: an annotated one has an id of its own and, on a second line, the commit it stands on.
  tool("git", `[ "$*" = "ls-remote origin refs/tags/0.9.2-dev.1 refs/tags/0.9.2-dev.1^{}" ] || exit 9
printf '%s\\trefs/tags/0.9.2-dev.1\\n%s\\trefs/tags/0.9.2-dev.1^{}\\n' ${tagObject} "\${TAGGED:-${commit}}"
`);
  builds.forEach((build, index) => writeFileSync(join(dir, `poll${index}`), build === "not found" ? "not found" : JSON.stringify({
    data: { status: build.status, commit: { hash: build.hash === undefined ? commit : build.hash }, failure_message: build.message ?? null, artifacts: [{ name: "mac-build.zip", short_lived_download_url: "https://files.example.test/zip" }] },
  })));
  writeFileSync(join(dir, "Tjommie-macos-arm64.dmg"), "image");
  spawnSync("zip", ["-qj0", join(dir, "mac-build.zip"), join(dir, "Tjommie-macos-arm64.dmg")]);
  const result = spawnSync("bash", [script, "mac-dev", "tag", "0.9.2-dev.1", commit, join(dir, "out")], {
    encoding: "utf8",
    env: { ...process.env, PATH: `${dir}${delimiter}${process.env.PATH}`, STAND_IN: dir, CODEMAGIC_API_TOKEN: token, ...extra },
  });
  const calls = existsSync(join(dir, "calls")) ? readFileSync(join(dir, "calls"), "utf8") : "";
  return { status: result.status, output: `${result.stdout}${result.stderr}`, calls, image: join(dir, "out", "Tjommie-macos-arm64.dmg") };
}

describe.skipIf(process.platform !== "linux")("codemagic-build.sh", () => {
  it("starts the build of the tag, waits for it and unpacks what it made, without showing the token", () => {
    const built = run(["not found", { status: "queued", hash: null }, { status: "building" }, { status: "finished" }]);
    expect(built.output).toContain("https://codemagic.io/app/app1/build/build1");
    expect(built.status, built.output).toBe(0);
    expect(readFileSync(built.image, "utf8")).toBe("image");
    expect(built.calls.replace(/\s+/g, "")).toContain('{"workflow_id":"mac-dev","tag":"0.9.2-dev.1","environment":{"variables":{"DRY_RUN":"true"}}}');
    expect(built.calls).not.toContain("/cancel");
    expect(built.output + built.calls).not.toContain(token);
  });

  it("takes the id of an annotated tag for the commit it stands on, and for no other", () => {
    const build: Build[] = [{ status: "building", hash: tagObject }, { status: "finished", hash: tagObject }];
    const built = run(build);
    expect(built.status, built.output).toBe(0);
    const moved = run(build, { TAGGED: "b".repeat(40) });
    expect(moved.status).toBe(1);
    expect(moved.output).toContain("not aaaa");
  });

  it.each([
    ["a build that failed", [{ status: "failed", message: "cargo stopped" }], "cargo stopped"],
    ["a build of another commit", [{ status: "building", hash: "b".repeat(40) }], "not aaaa"],
    ["a build that names no commit", [{ status: "finished", hash: null }], "which commit"],
    ["a service that stops answering", ["not found"], "stopped answering"],
  ] as [string, (Build | "not found")[], string][])("fails on %s", (_, builds, message) => {
    const built = run(builds);
    expect(built.status).toBe(1);
    expect(built.output).toContain("::error::");
    expect(built.output).toContain(message);
    expect(existsSync(built.image)).toBe(false);
  });

  it("stops the build it can no longer follow, and says so when the token is missing", () => {
    expect(run([{ status: "building", hash: "b".repeat(40) }]).calls).toContain("/builds/build1/cancel");
    const without = run([{ status: "finished" }], { CODEMAGIC_API_TOKEN: "" });
    expect(without.status).toBe(1);
    expect(without.output).toContain("CODEMAGIC_API_TOKEN is missing");
    expect(without.calls).toBe("");
  });
});
