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
    expect(workflows).toEqual(expect.arrayContaining(["ci.yml", "release.yml"]));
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

  // The Mac app (macOS plan M1.8). ci.yml's rust-macos-client is a pull-request job of its own that nothing may switch off or let
  // fail; it also runs the bundler on a stand-in app. rust-dev.yml's dev-macos builds the ad-hoc signed app with
  // installer/macos/bundle-app.sh and uploads only its disk image, the Mac installer.
  describe("the Mac app", () => {
    type Step = { name?: string; uses?: string; run?: string; with?: Record<string, unknown>; if?: string; env?: Record<string, unknown>; "continue-on-error"?: unknown };
    type Job = Record<string, unknown> & { "runs-on": string; env?: Record<string, string>; steps: Step[] };
    type Workflow = { on: Record<string, unknown>; permissions?: Record<string, string>; env?: Record<string, string>; jobs: Record<string, Job> };
    const workflow = (name: string): Workflow => parse(join(folder, name)).json as Workflow;
    const pinned = (job: Job): void => {
      for (const step of job.steps) {
        if (step.uses) expect(step.uses).toMatch(/^[\w.-]+\/[\w.-]+@[0-9a-f]{40}( |$)/);
        if (step.uses?.startsWith("actions/checkout@")) expect(step.with?.["persist-credentials"]).toBe(false);
      }
    };
    // Everything that lets a job report success without having run, or fail without failing the check.
    const alwaysRuns = (job: Job, mayHaveIf: Record<string, string> = {}): void => {
      for (const key of ["if", "continue-on-error", "strategy", "needs", "permissions"]) expect(job, `job-level ${key}`).not.toHaveProperty(key);
      for (const step of job.steps) {
        const label = step.name ?? step.run ?? step.uses ?? "";
        expect(step, `${label}: continue-on-error`).not.toHaveProperty("continue-on-error");
        if (step.if !== undefined) expect(step.if, `${label}: if`).toBe(mayHaveIf[step.name ?? ""]);
      }
    };
    // The crates of a `-p a -p b` list: nothing but `-p <crate>` pairs.
    const crates = (flags: string | undefined): string[] => {
      const words = (flags ?? "").split(/\s+/).filter(Boolean);
      expect(words.filter((_, index) => index % 2 === 0).every((word) => word === "-p"), flags).toBe(true);
      expect(words.length % 2, flags).toBe(0);
      return words.filter((_, index) => index % 2 === 1);
    };

    it("checks the client crates on macOS 15 for every pull request, and nothing can switch it off", () => {
      const ci = workflow("ci.yml");
      expect(ci.on).toHaveProperty("pull_request", null);
      expect(ci.on).toHaveProperty("push");
      expect(ci.permissions).toEqual({ contents: "read" });
      const job = ci.jobs["rust-macos-client"];
      expect(job["runs-on"]).toBe("macos-15");
      expect(job.env?.MACOSX_DEPLOYMENT_TARGET).toBe("15.0");
      alwaysRuns(job, { "The dev desktop build has no update feed": "env.DESKTOP == 'true'", "Restore the login keychain": "always()" });
      for (const run of [
        "cargo fmt --all --check",
        // The whole workspace, the daemon included, since Mac M3a (CI-1, after A7), and the daemon's provider-fixtures pass.
        "npm ci",
        "cargo clippy --locked --workspace --all-targets -- -D warnings",
        "cargo clippy --locked -p daemon --all-targets --features provider-fixtures -- -D warnings",
        "cargo build --locked -p daemon --bin tjommie-daemon",
        "cargo test --locked --no-fail-fast --workspace",
        "cargo test --locked --no-fail-fast -p daemon --features provider-fixtures",
        'installer/macos/smoke-bundle.sh "$RUNNER_TEMP/smoke"',
      ]) {
        expect(job.steps.filter((step) => step.run === run), run).toHaveLength(1);
      }
      for (const name of ["An ephemeral keychain for the Keychain tests", "Fetch the pinned libpdfium.dylib", "The dev desktop build has no update feed"]) {
        expect(job.steps.filter((step) => step.name === name), name).toHaveLength(1);
      }
      // A grep of a missing binary finds no feed either, so the binary's presence is checked first.
      const noFeed = job.steps.find((step) => step.name === "The dev desktop build has no update feed")?.run ?? "";
      const present = noFeed.indexOf("test -f target/debug/tjommie-desktop");
      expect(present).toBeGreaterThan(-1);
      expect(present).toBeLessThan(noFeed.indexOf("grep -qaF"));
      pinned(job);
    });

    it("lints and tests the whole workspace, with the daemon's tests on the hosted settings", () => {
      const job = workflow("ci.yml").jobs["rust-macos-client"];
      expect(job.env?.DESKTOP).toBe("true");
      expect(job.env).not.toHaveProperty("CLIPPY");
      expect(job.env).not.toHaveProperty("TEST");
      for (const run of ["cargo test --locked --no-fail-fast --workspace", "cargo test --locked --no-fail-fast -p daemon --features provider-fixtures"]) {
        expect(job.steps.find((step) => step.run === run)?.env?.TJOMMIE_CI_HOSTED, run).toBe("1");
      }
      // The daemon is built before the tests that look for it.
      const runs = job.steps.map((step) => step.run);
      expect(runs.indexOf("cargo build --locked -p daemon --bin tjommie-daemon")).toBeLessThan(runs.indexOf("cargo test --locked --no-fail-fast --workspace"));
    });

    it("tests the daemon with the client crates on the newer macOS too", () => {
      const env = workflow("mac-dev.yml").jobs["client-crates"].env;
      expect(crates(env?.CRATES)).toEqual(["protocol", "transport", "client", "credman", "desktop-host", "desktop", "daemon"]);
    });

    it("builds the dev app on a Mac, signed ad hoc, and uploads its disk image", () => {
      const dev = workflow("rust-dev.yml");
      expect(Object.keys(dev.on)).toEqual(expect.arrayContaining(["push", "workflow_dispatch"]));
      expect(dev.permissions).toEqual({ contents: "read" });
      const job = dev.jobs["dev-macos"];
      expect(job["runs-on"]).toBe("macos-15");
      expect(job.env?.MACOSX_DEPLOYMENT_TARGET).toBe("15.0");
      alwaysRuns(job);
      const runs = job.steps.map((step) => step.run ?? "").join("\n");
      expect(runs).toContain("cargo build --release --locked -p desktop");
      // The release build is checked as the Windows dev build is: no test driver, no update feed.
      for (const needle of ["tjommie-ui-", "tjommie-test-path-answer", "tsnyders/tjommie/releases/latest/download"]) expect(runs).toContain(needle);
      expect(runs).toContain("./tools/fetch-pdfium.sh");
      expect(runs).toMatch(/bundle-app\.sh --identity dev /);
      const upload = job.steps.find((step) => step.uses?.startsWith("actions/upload-artifact@"));
      expect(upload?.with).toEqual({
        name: "Tjommie-macos-arm64",
        path: "${{ runner.temp }}/app/Tjommie-macos-arm64.dmg",
        "if-no-files-found": "error",
        "retention-days": 14,
      });
      pinned(job);
    });

    it("proves the bundler on every mac/** push too, with the same script", () => {
      const job = workflow("mac-dev.yml").jobs["bundle-smoke"];
      expect(job["runs-on"]).toMatch(/^macos-/);
      alwaysRuns(job);
      expect(job.steps.filter((step) => step.run === 'installer/macos/smoke-bundle.sh "$RUNNER_TEMP/smoke"')).toHaveLength(1);
      pinned(job);
    });

    // K0.6: M1.8 moved the client-crate gate into ci.yml and left this job's continue-on-error behind, so a broken mac/**
    // push reported green. Nothing may let any part of the job fail silently again.
    it("fails Mac dev when the M1 client crates fail, rather than reporting green", () => {
      const job = workflow("mac-dev.yml").jobs["client-crates"];
      expect(job).not.toHaveProperty("continue-on-error");
      for (const step of job.steps) {
        const label = step.name ?? step.run ?? step.uses ?? "";
        expect(step, `${label}: continue-on-error`).not.toHaveProperty("continue-on-error");
      }
      // The parsed job is what GitHub runs, but the text check also catches a key nested somewhere the types above miss.
      expect(readFileSync(join(folder, "mac-dev.yml"), "utf8")).not.toContain("continue-on-error: true");
    });

    // K0.7: the .dmg the owner tests must be built where the released one is. release.yml's macos job and ci.yml's gate both
    // run on macos-15, and dev-macos joins them, so owner-tested builds link the shipping SDK (plan K0.7).
    // mac-dev.yml's client-crates and bundle-smoke stay on macos-latest on purpose: they are the newer-macOS test signal,
    // which relies on their tests pinning each OS capability rather than reading the runner's live version (plan §2 rule 8).
    // Its daemon job is the exception, below: the daemon ships beside the app, so it is built on macos-15.
    it("builds the owner-tested Mac app where the release is built, and keeps mac-dev on the newer macOS", () => {
      const release = workflow("release.yml").jobs["macos"];
      expect(release["runs-on"]).toBe("macos-15");
      const dev = workflow("rust-dev.yml").jobs["dev-macos"];
      expect(dev["runs-on"]).toBe("macos-15");
      expect(dev["runs-on"]).toBe(release["runs-on"]);
      const mac = workflow("mac-dev.yml");
      for (const id of ["client-crates", "bundle-smoke"]) expect(mac.jobs[id]["runs-on"], id).toBe("macos-latest");
    });

    // Mac M3a plan §5.1 (CI-2). M3a puts the daemon's Windows-only code behind cfg, and this job is the feedback loop for
    // that work on a Mac. It is expected to be red until A6 lands, so it is not a gate — but, as with the client crates
    // above (K0.6), nothing may let it report green without having run: no continue-on-error, and every conditional step
    // is one of the two guards this test names.
    it("lints, builds and tests the daemon on macOS 15 for every mac/** push", () => {
      const workflowFile = workflow("mac-dev.yml");
      expect(workflowFile.env?.MACOSX_DEPLOYMENT_TARGET).toBe("15.0");
      const job = workflowFile.jobs["daemon"];
      // The daemon ships beside the app, so it is built where the app is.
      expect(job["runs-on"]).toBe("macos-15");
      expect(job).not.toHaveProperty("continue-on-error");
      const reportsFailure = "${{ !cancelled() && steps.toolchain.outcome == 'success' }}";
      for (const step of job.steps) {
        const label = step.name ?? step.run ?? step.uses ?? "";
        expect(step, `${label}: continue-on-error`).not.toHaveProperty("continue-on-error");
        if (step.if !== undefined) expect([reportsFailure, "always()"], `${label}: if`).toContain(step.if);
      }
      for (const run of [
        "cargo clippy --locked -p daemon --all-targets -- -D warnings",
        "cargo clippy --locked -p daemon --all-targets --features provider-fixtures -- -D warnings",
        "cargo build --locked -p daemon --bin tjommie-daemon",
        "cargo test --locked --no-fail-fast -p daemon",
        "cargo test --locked --no-fail-fast -p daemon --features provider-fixtures",
      ]) {
        expect(job.steps.filter((step) => step.run === run), run).toHaveLength(1);
      }
      // The daemon shares credman's Keychain store, so its tests get the same keychain of their own as the client crates.
      const keychain = job.steps.find((step) => step.name === "An ephemeral keychain for the Keychain tests")?.run ?? "";
      expect(keychain).toContain("security create-keychain");
      expect(keychain).toContain('security default-keychain -d user -s "$kc"');
      expect(job.steps.filter((step) => step.name === "Restore the login keychain"), "restore").toHaveLength(1);
      for (const run of ["cargo test --locked --no-fail-fast -p daemon", "cargo test --locked --no-fail-fast -p daemon --features provider-fixtures"]) {
        expect(job.steps.find((step) => step.run === run)?.env?.TJOMMIE_CI_HOSTED, run).toBe("1");
      }
      pinned(job);
    });

    // The bundler's guards, read from its text, since only a Mac runs it: a pull request that weakens one fails here on any OS.
    it("keeps the bundler's guards: pipefail, the pinned dylib before and after signing, the outer bundle signed alone, ditto's zip", () => {
      const script = readFileSync(join(repo, "installer", "macos", "bundle-app.sh"), "utf8");
      const lines = script.split("\n").map((line) => line.trim());
      const at = (line: string): number => {
        const index = lines.indexOf(line);
        expect(index, line).toBeGreaterThan(-1);
        return index;
      };
      at("set -euo pipefail");
      // The pin is fetch-pdfium.sh's, which tool-hashes.test.ts holds to pdf.rs and tool-hashes.json.
      at('pins="$here/../../tjommie-rs/tools/fetch-pdfium.sh"');
      expect(script).toContain("s/^DYLIB_SHA256=");
      const before = at(`[ "$(sha256 "$pdfium")" = "$pinned" ] || fail "'$pdfium' is not the pinned libpdfium.dylib ($pinned)."`);
      const copy = at('cp -- "$pdfium" "$contents/Frameworks/libpdfium.dylib"');
      expect(before).toBeLessThan(copy);
      // Only the outer bundle is signed: --deep would re-sign the dylib and break its pin.
      expect(lines.filter((line) => /^codesign\b.*--sign\b/.test(line))).toEqual(['codesign --force --sign - "$app"']);
      expect(lines.some((line) => /^codesign\b.*--deep\b.*--sign\b|^codesign\b.*--sign\b.*--deep\b/.test(line))).toBe(false);
      const sign = at('codesign --force --sign - "$app"');
      expect(at('codesign --verify --deep --strict --verbose=2 "$app"')).toBeGreaterThan(sign);
      expect(at('[ "$(sha256 "$contents/Frameworks/libpdfium.dylib")" = "$pinned" ] ||')).toBeGreaterThan(sign);
      expect(at('ditto -c -k --keepParent "$app" "$zip"')).toBeGreaterThan(sign);
      // The disk image is made from the signed app by dmgbuild, pinned by hash, beside the link users drag it onto.
      const install = at('"$venv/bin/python" -I -m pip install --quiet --disable-pip-version-check --no-deps --only-binary=:all: \\');
      expect(lines[install + 1]).toBe('--require-hashes -r "$here/dmg/requirements.txt"');
      // hdiutil (under dmgbuild) is flaky on GitHub's Mac runners: it is retried, a bounded number of times, and then fails the bundle.
      const build = at(
        'until "$venv/bin/python" -I -m dmgbuild -s "$here/dmg/settings.py" -D "app=$app" -D "background=$here/dmg/background.png" "$product" "$dmg"; do',
      );
      expect(build).toBeGreaterThan(sign);
      expect(build).toBeGreaterThan(install);
      at('[ "$tries" -lt 3 ] || fail "dmgbuild failed $tries times."');
      // Every requirement is pinned to a version and a hash, and the settings keep the app beside the Applications link.
      const requirements = readFileSync(join(repo, "installer", "macos", "dmg", "requirements.txt"), "utf8");
      const pins = requirements.split("\n").filter((line) => /^[A-Za-z]/.test(line));
      expect(pins.map((line) => line.split(" ")[0])).toEqual(["dmgbuild==2.0.0", "ds_store==1.3.4", "mac_alias==2.2.4"]);
      expect(requirements.match(/--hash=sha256:[0-9a-f]{64}$/gm)).toHaveLength(pins.length);
      const settings = readFileSync(join(repo, "installer", "macos", "dmg", "settings.py"), "utf8");
      expect(settings).toContain('symlinks = {"Applications": "/Applications"}');
      expect(settings).toContain('format = "UDZO"');
      expect(settings).toContain("icon_size = 128");
      expect(script).toMatch(/<key>LSMinimumSystemVersion<\/key>\s*<string>15\.0<\/string>/);
    });

    // M1.10: the public app never ships without the licences of what it is made with. The guard is read from the script
    // here, and smoke-bundle.sh runs it on a Mac: a production bundle without --notices is refused and writes nothing.
    it("refuses a production bundle without its third-party notices, and seals them where the About screen reads them", () => {
      const script = readFileSync(join(repo, "installer", "macos", "bundle-app.sh"), "utf8");
      const lines = script.split("\n").map((line) => line.trim());
      const at = (line: string): number => {
        const index = lines.indexOf(line);
        expect(index, line).toBeGreaterThan(-1);
        return index;
      };
      const required = at('fail "--notices is required for --identity production: the public app ships its third-party notices."');
      expect(lines[required - 1]).toBe('elif [ "$identity" = production ]; then');
      // Checked before anything is written: the bundle's folders are made after it.
      expect(required).toBeLessThan(at('rm -rf -- "$app" "$zip" "$dmg"'));
      at(`[ -s "$notices" ] || fail "Missing or empty: '$notices' (the third-party notices)."`);
      // The About screen's limit (NOTICES_LIMIT) is the bundler's.
      at(`[ "$bytes" -le 4194304 ] || fail "'$notices' is $bytes bytes, more than the 4 MiB the About screen will show."`);
      const about = readFileSync(join(repo, "tjommie-rs", "crates", "desktop", "src", "ui", "settings", "about.rs"), "utf8");
      expect(about).toContain("const NOTICES_LIMIT: u64 = 4 * 1024 * 1024;");
      // Copied in before the bundle is signed, so the seal covers them.
      const copy = at('[ -z "$notices" ] || cp -- "$notices" "$contents/Resources/third-party-notices.txt"');
      expect(copy).toBeLessThan(at('codesign --force --sign - "$app"'));
      const smoke = readFileSync(join(repo, "installer", "macos", "smoke-bundle.sh"), "utf8");
      expect(smoke).toContain('if refused=$("$here/bundle-app.sh" --identity production --version "$version"');
      expect(smoke).toContain("*'--notices is required'*) ;;");
      expect(smoke).toContain('[ ! -e "$scratch/refused" ] || fail');
      expect(smoke).toContain('cmp "$scratch/notices.txt" "$app/Contents/Resources/third-party-notices.txt"');
      expect(smoke).toContain('cmp "$scratch/notices.txt" "$mounted/Tjommie RS.app/Contents/Resources/third-party-notices.txt"');
    });

    // The bundle's names are the app's own: identity.rs's macOS bundle id, product and executable for each identity it bundles.
    it("names each bundle as crates/desktop-host/src/identity.rs names that identity on macOS", () => {
      const script = readFileSync(join(repo, "installer", "macos", "bundle-app.sh"), "utf8");
      const identity = readFileSync(join(repo, "tjommie-rs", "crates", "desktop-host", "src", "identity.rs"), "utf8");
      for (const [kind, constant] of [["dev", "DEV"], ["production", "PRODUCTION"], ["updatetest", "UPDATE_TEST"]]) {
        const block = new RegExp(`pub const ${constant}: Identity = Identity \\{([\\s\\S]*?)\\n\\};`).exec(identity)?.[1] ?? "";
        const mac = (field: string): string | undefined => new RegExp(`${field}: per_os\\(\\s*"[^"]*",\\s*"([^"]*)",?\\s*\\)`).exec(block)?.[1];
        const product = /product: "([^"]*)"/.exec(block)?.[1];
        const line = new RegExp(`^\\s*${kind}\\) product='([^']*)' executable='([^']*)' identifier='([^']*)' ;;$`, "m").exec(script);
        expect(line?.slice(1), kind).toEqual([product, mac("exe"), mac("app_id")]);
      }
    });

    // M3 CI-5: the daemon goes where the app looks for it (desktop-host's mac_bundled_daemon_path), signed before the app,
    // and the Drive build bundles a release daemon that is not the provider-fixtures build.
    it("bundles the daemon where the app runs it, signed inside out, and the Drive build ships a real one", () => {
      const host = readFileSync(join(repo, "tjommie-rs", "crates", "desktop-host", "src", "daemon_process.rs"), "utf8");
      expect(host).toMatch(/fn mac_bundled_daemon_path[\s\S]*?\.join\("Resources"\)\s*\.join\("daemon"\)\s*\.join\(DAEMON_BIN\)/);
      expect(host).toMatch(/#\[cfg\(not\(windows\)\)\]\r?\npub const DAEMON_BIN: &str = "tjommie-daemon";/);
      const script = readFileSync(join(repo, "installer", "macos", "bundle-app.sh"), "utf8");
      const lines = script.split("\n").map((line) => line.trim());
      const at = (line: string): number => {
        const index = lines.indexOf(line);
        expect(index, line).toBeGreaterThan(-1);
        return index;
      };
      const copy = at('cp -- "$daemon" "$contents/Resources/daemon/tjommie-daemon"');
      const sign = at('[ -z "$daemon" ] || codesign --force --sign - --identifier "$identifier.daemon" "$contents/Resources/daemon/tjommie-daemon"');
      expect(copy).toBeLessThan(sign);
      expect(sign).toBeLessThan(at('codesign --force --sign - "$app"'));
      expect(at(`[ -z "$daemon" ] || [ -f "$daemon" ] || fail "Missing: '$daemon' (the daemon)."`)).toBeLessThan(at('rm -rf -- "$app" "$zip" "$dmg"'));
      const smoke = readFileSync(join(repo, "installer", "macos", "smoke-bundle.sh"), "utf8");
      expect(smoke).toContain('--daemon "$scratch/tjommie-daemon"');
      expect(smoke).toContain('codesign -v --strict --verbose=2 "$daemon"');

      const job = workflow("dev-drive-builds.yml").jobs.mac;
      const runs = job.steps.map((step) => step.run ?? "").join("\n");
      expect(runs).toContain("cargo build --release --locked -p desktop -p daemon");
      expect(runs).toContain("--daemon target/release/tjommie-daemon");
      const fixtures = readFileSync(join(repo, "tjommie-rs", "crates", "daemon", "src", "provider_fixtures.rs"), "utf8");
      const marker = /pub const BUILD_MARKER: &str = "([^"]+)";/.exec(fixtures)?.[1];
      expect(marker).toBeDefined();
      const check = job.steps.find((step) => step.name === "The daemon is not the provider-fixtures build")?.run ?? "";
      expect(check).toContain(`marker=${marker}`);
      expect(check).toContain('grep -qaF "$marker" "$RUNNER_TEMP/planted.bin"');
      expect(check).toContain('if grep -qaF "$marker" target/release/tjommie-daemon; then');
    });

    // The 0.9.0 Mac browser (CI-10): the WebKit helper is its own app in Contents/Helpers, LSUIElement so it never shows in the
    // Dock, under the bundle id <app id>.browser, signed before the app; every Mac build that bundles the app builds and ships it.
    it("bundles the browser helper as its own app where the app looks for it, signed inside out, in every Mac build", () => {
      const host = readFileSync(join(repo, "tjommie-rs", "crates", "desktop-host", "src", "browser", "webkit", "client.rs"), "utf8");
      expect(host).toContain('pub const EXE_NAME: &str = "tjommie-browser-helper";');
      expect(host).toContain('pub const BUNDLE: &str = "Tjommie Browser.app";');
      expect(host).toMatch(/\.join\("Helpers"\)\s*\.join\(BUNDLE\)\s*\.join\("Contents"\)\s*\.join\("MacOS"\)\s*\.join\(EXE_NAME\)/);
      const script = readFileSync(join(repo, "installer", "macos", "bundle-app.sh"), "utf8");
      const lines = script.split("\n").map((line) => line.trim());
      const at = (line: string): number => {
        const index = lines.indexOf(line);
        expect(index, line).toBeGreaterThan(-1);
        return index;
      };
      expect(at(`[ -z "$helper" ] || [ -f "$helper" ] || fail "Missing: '$helper' (the browser helper)."`)).toBeLessThan(at('rm -rf -- "$app" "$zip" "$dmg"'));
      const copy = at('cp -- "$helper" "$helper_app/Contents/MacOS/tjommie-browser-helper"');
      expect(at('helper_app="$contents/Helpers/Tjommie Browser.app"')).toBeLessThan(copy);
      const sign = at('[ -z "$helper" ] || codesign --force --sign - "$contents/Helpers/Tjommie Browser.app"');
      expect(copy).toBeLessThan(sign);
      expect(sign).toBeLessThan(at('codesign --force --sign - "$app"'));
      const plist = script.slice(script.indexOf('cat >"$helper_app/Contents/Info.plist"'));
      expect(plist).toMatch(/<key>LSUIElement<\/key>\s*<true\/>/);
      expect(plist).toMatch(/<key>CFBundleIdentifier<\/key>\s*<string>\$identifier\.browser<\/string>/);
      const smoke = readFileSync(join(repo, "installer", "macos", "smoke-bundle.sh"), "utf8");
      expect(smoke).toContain('--browser-helper "$scratch/tjommie-browser-helper"');
      expect(smoke).toContain('codesign --verify --deep --strict --verbose=2 "$helper"');
      expect(smoke).toContain("LSUIElement=true");

      const builds: [string, string, string, string][] = [
        ["rust-dev.yml", "dev-macos", "cargo build --release --locked -p desktop -p desktop-host", "--browser-helper target/release/tjommie-browser-helper"],
        ["dev-drive-builds.yml", "mac", "cargo build --release --locked -p desktop -p daemon -p desktop-host", "--browser-helper target/release/tjommie-browser-helper"],
        ["release.yml", "macos", "cargo build --release --locked -p daemon -p desktop -p desktop-host", "--browser-helper tjommie-rs/target/release/tjommie-browser-helper"],
      ];
      for (const [file, id, build, flag] of builds) {
        const steps = workflow(file).jobs[id].steps;
        expect(steps.filter((step) => step.run === build), `${file}: ${build}`).toHaveLength(1);
        expect(steps.filter((step) => /bundle-app\.sh/.test(step.run ?? "") && (step.run ?? "").includes(flag)), `${file}: ${flag}`).toHaveLength(1);
      }
    });

    // B1's integration tests skip unless TJOMMIE_WEBKIT_IT=1, so the client crates run them skipped; this job runs them for real.
    it("runs the WebKit helper's integration tests for real on macOS 15 for every mac/** push", () => {
      const job = workflow("mac-dev.yml").jobs["webkit-helper"];
      expect(job["runs-on"]).toBe("macos-15");
      expect(job).not.toHaveProperty("continue-on-error");
      const reportsFailure = "${{ !cancelled() && steps.toolchain.outcome == 'success' }}";
      for (const step of job.steps) {
        const label = step.name ?? step.run ?? step.uses ?? "";
        expect(step, `${label}: continue-on-error`).not.toHaveProperty("continue-on-error");
        if (step.if !== undefined) expect(step.if, `${label}: if`).toBe(reportsFailure);
      }
      const run = job.steps.filter((step) => step.run === "cargo test --locked -p desktop-host --test webkit_helper -- --test-threads=1 --nocapture");
      expect(run).toHaveLength(1);
      expect(run[0].env?.TJOMMIE_WEBKIT_IT).toBe("1");
      const test = readFileSync(join(repo, "tjommie-rs", "crates", "desktop-host", "tests", "webkit_helper.rs"), "utf8");
      expect(test).toContain('std::env::var("TJOMMIE_WEBKIT_IT")');
      pinned(job);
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
