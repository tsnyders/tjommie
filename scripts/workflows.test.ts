import { spawnSync } from "node:child_process";
import { mkdtempSync, readdirSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join, resolve } from "node:path";
import { afterEach, describe, expect, it } from "vitest";

// GitHub rejects a workflow that is not valid YAML before any job starts, so nothing runs and there is no log to read (run
// 43641926017 was an unquoted ": " in a name). Every workflow file is parsed here with a real YAML parser (scripts/parse-yaml.mjs,
// js-yaml), and checked for the shape GitHub needs: a name, a trigger, and jobs that each have a runner and steps.

const repo = resolve(import.meta.dirname, "..");
const folder = join(repo, ".github", "workflows");
const parser = join(import.meta.dirname, "parse-yaml.mjs");

type Parsed = { status: number | null; json: unknown; error: string };

function parse(file: string): Parsed {
  const run = spawnSync(process.execPath, [parser, file], { encoding: "utf8", windowsHide: true });
  return { status: run.status, json: run.status === 0 ? (JSON.parse(run.stdout) as unknown) : null, error: run.stderr };
}

const isRecord = (value: unknown): value is Record<string, unknown> => typeof value === "object" && value !== null && !Array.isArray(value);

const workflows = readdirSync(folder).filter((name) => /\.ya?ml$/.test(name)).sort();
const scratch: string[] = [];
afterEach(() => { for (const path of scratch.splice(0)) rmSync(path, { recursive: true, force: true }); });

describe("the GitHub workflows", () => {
  it("includes the ones this repository relies on", () => {
    expect(workflows).toEqual(expect.arrayContaining(["ci.yml", "release.yml", "desktop-acceptance.yml"]));
  });

  it.each(workflows)("%s is valid YAML with a name, a trigger and jobs that have a runner and steps", (name) => {
    const parsed = parse(join(folder, name));
    expect(parsed.status, `${name} is not valid YAML: ${parsed.error}`).toBe(0);
    const workflow = parsed.json;
    if (!isRecord(workflow)) throw new Error(`${name} is not a mapping.`);
    expect(typeof workflow.name, `${name}: name`).toBe("string");
    expect(workflow.on, `${name}: on`).toBeDefined();
    const jobs = workflow.jobs;
    if (!isRecord(jobs)) throw new Error(`${name}: jobs is not a mapping.`);
    expect(Object.keys(jobs).length, `${name}: jobs`).toBeGreaterThan(0);
    for (const [id, job] of Object.entries(jobs)) {
      if (!isRecord(job)) throw new Error(`${name}: job ${id} is not a mapping.`);
      // A job that calls a reusable workflow has `uses`; every other job has a runner and steps.
      if (job.uses !== undefined) continue;
      expect(job["runs-on"], `${name}: ${id} runs-on`).toBeDefined();
      const steps = job.steps;
      if (!Array.isArray(steps) || steps.length === 0) throw new Error(`${name}: job ${id} has no steps.`);
      steps.forEach((step: unknown, index) => {
        if (!isRecord(step)) throw new Error(`${name}: ${id} step ${index} is not a mapping.`);
        expect(["run", "uses"].filter((key) => step[key] !== undefined), `${name}: ${id} step ${index} needs run or uses`).toHaveLength(1);
      });
    }
  });

  // The Mac app (macOS plan M1.8). ci.yml's rust-macos-client is a pull-request job of its own, never allowed to fail; rust-dev.yml's
  // dev-macos builds the ad-hoc signed app with installer/macos/bundle-app.sh and uploads only its zip.
  describe("the Mac app", () => {
    type Step = { uses?: string; run?: string; with?: Record<string, unknown>; if?: string };
    type Job = { "runs-on": string; "continue-on-error"?: unknown; env?: Record<string, string>; steps: Step[] };
    type Workflow = { on: Record<string, unknown>; permissions?: Record<string, string>; jobs: Record<string, Job> };
    const workflow = (name: string): Workflow => parse(join(folder, name)).json as Workflow;
    const pinned = (job: Job): void => {
      for (const step of job.steps) {
        if (step.uses) expect(step.uses).toMatch(/^[\w.-]+\/[\w.-]+@[0-9a-f]{40}( |$)/);
        if (step.uses?.startsWith("actions/checkout@")) expect(step.with?.["persist-credentials"]).toBe(false);
      }
    };

    it("checks the client crates on macOS 15 for every pull request, and may not fail", () => {
      const ci = workflow("ci.yml");
      expect(Object.keys(ci.on)).toEqual(expect.arrayContaining(["pull_request", "push"]));
      expect(ci.permissions).toEqual({ contents: "read" });
      const job = ci.jobs["rust-macos-client"];
      expect(job["runs-on"]).toBe("macos-15");
      expect(job["continue-on-error"]).toBeUndefined();
      expect(job.env?.MACOSX_DEPLOYMENT_TARGET).toBe("15.0");
      // Staged until Wave 3: what builds and passes today, and nothing less.
      for (const crate of ["protocol", "transport", "client", "credman", "desktop-host"]) expect(job.env?.CLIPPY).toContain(`-p ${crate}`);
      for (const crate of ["protocol", "transport", "credman"]) expect(job.env?.TEST).toContain(`-p ${crate}`);
      const runs = job.steps.map((step) => step.run ?? "").join("\n");
      for (const command of ["cargo fmt --all --check", "cargo clippy --locked $CLIPPY --all-targets -- -D warnings", "cargo test --locked --no-fail-fast $TEST", "cargo test -p client --lib --locked", "./tools/fetch-pdfium.sh"]) {
        expect(runs).toContain(command);
      }
      pinned(job);
    });

    it("builds the dev app on a Mac, signed ad hoc, and uploads its zip", () => {
      const dev = workflow("rust-dev.yml");
      expect(Object.keys(dev.on)).toEqual(expect.arrayContaining(["push", "workflow_dispatch"]));
      expect(dev.permissions).toEqual({ contents: "read" });
      const job = dev.jobs["dev-macos"];
      expect(job["runs-on"]).toMatch(/^macos-/);
      expect(job.env?.MACOSX_DEPLOYMENT_TARGET).toBe("15.0");
      const runs = job.steps.map((step) => step.run ?? "").join("\n");
      expect(runs).toContain("cargo build --release --locked -p desktop");
      expect(runs).toContain("./tools/fetch-pdfium.sh");
      expect(runs).toMatch(/bundle-app\.sh --identity dev /);
      const upload = job.steps.find((step) => step.uses?.startsWith("actions/upload-artifact@"));
      expect(upload?.with).toMatchObject({ name: "Tjommie-macos-arm64", "if-no-files-found": "error" });
      expect(String(upload?.with?.path)).toMatch(/Tjommie-macos-arm64\.zip$/);
      pinned(job);
    });

    it("proves the bundler on every mac/** push with a stand-in app, and may not fail", () => {
      const mac = workflow("mac-dev.yml");
      const job = mac.jobs["bundle-smoke"];
      expect(job["runs-on"]).toMatch(/^macos-/);
      expect(job["continue-on-error"]).toBeUndefined();
      const runs = job.steps.map((step) => step.run ?? "").join("\n");
      for (const command of ["installer/macos/bundle-app.sh --identity dev", "tools/fetch-pdfium.sh", "codesign --verify --deep --strict", "ditto -x -k", "cmp "]) {
        expect(runs).toContain(command);
      }
      pinned(job);
    });

    // The bundle's names are the app's own: identity.rs's macOS bundle id, product and executable for each identity it bundles.
    it("names each bundle as crates/desktop-host/src/identity.rs names that identity on macOS", () => {
      const script = readFileSync(join(repo, "installer", "macos", "bundle-app.sh"), "utf8");
      const identity = readFileSync(join(repo, "tjommie-rs", "crates", "desktop-host", "src", "identity.rs"), "utf8");
      for (const [kind, constant] of [["dev", "DEV"], ["production", "PRODUCTION"]]) {
        const block = new RegExp(`pub const ${constant}: Identity = Identity \\{([\\s\\S]*?)\\n\\};`).exec(identity)?.[1] ?? "";
        const mac = (field: string): string | undefined => new RegExp(`${field}: per_os\\("[^"]*", "([^"]*)"\\)`).exec(block)?.[1];
        const product = /product: "([^"]*)"/.exec(block)?.[1];
        const line = new RegExp(`^\\s*${kind}\\) product='([^']*)' executable='([^']*)' identifier='([^']*)' ;;$`, "m").exec(script);
        expect(line?.slice(1), kind).toEqual([product, mac("exe"), mac("app_id")]);
      }
    });
  });

  // The check has teeth: the very line GitHub rejected is refused by the parser, and its quoted form is not.
  it("refuses an unquoted ': ' in a name, as GitHub does, and accepts it quoted", () => {
    const dir = mkdtempSync(join(tmpdir(), "tjommie-workflow-test-"));
    scratch.push(dir);
    const write = (name: string, text: string): string => { const file = join(dir, name); writeFileSync(file, text); return file; };
    const tail = "\non:\n  push:\n    branches: [main]\njobs:\n  a:\n    runs-on: windows-latest\n    steps:\n      - run: echo hi\n";
    const broken = parse(write("broken.yml", `name: Desktop acceptance (Phase 3: the installer, over R1)${tail}`));
    expect(broken.status).toBe(1);
    expect(broken.error).not.toBe("");
    const quoted = parse(write("quoted.yml", `name: "Desktop acceptance (Phase 3: the installer, over R1)"${tail}`));
    expect(quoted.status).toBe(0);
    expect(quoted.json).toMatchObject({ name: "Desktop acceptance (Phase 3: the installer, over R1)" });
  });
});
