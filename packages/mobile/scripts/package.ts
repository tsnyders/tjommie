import { execFileSync, execSync } from "node:child_process";
import { createHash } from "node:crypto";
import { cpSync, existsSync, mkdirSync, mkdtempSync, readdirSync, readFileSync, rmSync, statSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join, resolve } from "node:path";
import { buildInputHash } from "./build-inputs.ts";

const repo = resolve(import.meta.dirname, "../../..");
const digest = (file: string) => createHash("sha256").update(readFileSync(file)).digest("hex");
if (process.platform !== "win32") throw new Error("This packaging script currently verifies Android artifacts on Windows.");
const args = process.argv.slice(2);
if (args.length > 1 || (args.length === 1 && args[0] !== "--release")) throw new Error("Use package:android with optional --release only.");
const release = args[0] === "--release";
const acceptance = process.env.TJOMMIE_ANDROID_TEST_APP === "1";
const signingVariables = ["TJOMMIE_ANDROID_KEYSTORE", "TJOMMIE_ANDROID_KEYSTORE_PASSWORD", "TJOMMIE_ANDROID_KEY_ALIAS", "TJOMMIE_ANDROID_KEY_PASSWORD"] as const;
if (acceptance && (release || process.env.GITHUB_ACTIONS !== "true" || signingVariables.some((name) => process.env[name]) || process.env.TJOMMIE_GOOGLE_SERVICES_JSON || existsSync(join(repo, "packages/mobile/android/app/google-services.json")))) {
  throw new Error("The isolated Android test app requires a secret-free GitHub Actions debug build.");
}
if (release) {
  if (signingVariables.some((name) => !process.env[name]) || !existsSync(process.env.TJOMMIE_ANDROID_KEYSTORE ?? "") || !statSync(process.env.TJOMMIE_ANDROID_KEYSTORE ?? "").isFile()) {
    throw new Error("Release signing requires all four TJOMMIE_ANDROID_* variables and a keystore file.");
  }
}
// The third-party notices the phone app shows (Settings → Third-party notices). The UI is built with source maps, the npm packages in the
// bundle are read from them (scripts/web-bundle-packages.ts), and the maps are deleted: the APK does not carry them. After cap sync, the
// Gradle task tjommieNativeLicences (android/app/native-licences.gradle) lists the native libraries in the release APK with their POMs.
// make-third-party-notices.ts --android then writes the notices into the UI's out folder and the synced web assets, which the APK is made
// from. A licence it does not accept, or a package with no licence text, fails the build.
execSync("npm run build", { cwd: repo, stdio: "inherit", windowsHide: true, env: { ...process.env, TJOMMIE_UI_SOURCE_MAPS: "1" } });
const ui = join(repo, "packages/ui/out");
const version = (JSON.parse(readFileSync(join(repo, "packages/mobile/package.json"), "utf8")) as { version: string }).version;
const scratch = mkdtempSync(join(tmpdir(), "tjommie-android-notices-"));
try {
  const npmList = join(scratch, "web-bundle-packages.json");
  const nativeList = join(scratch, "native-libraries.json");
  execFileSync(process.execPath, [join(repo, "scripts/web-bundle-packages.ts"), "--ui-out", ui, "--out", npmList], { cwd: repo, stdio: "inherit", windowsHide: true });
  for (const file of readdirSync(ui, { recursive: true, withFileTypes: true })) if (file.isFile() && file.name.endsWith(".map")) rmSync(join(file.parentPath, file.name));
  execSync("npm run android:sync -w @tjommie/mobile", { cwd: repo, stdio: "inherit", windowsHide: true });
  execSync(`"${join(repo, "packages/mobile/android/gradlew.bat")}" :app:tjommieNativeLicences "-PtjommieNativeLicencesOut=${nativeList}"`, { cwd: join(repo, "packages/mobile/android"), stdio: "inherit", windowsHide: true });
  const notices = join(ui, "third-party-notices.txt");
  execFileSync(process.execPath, [join(repo, "scripts/make-third-party-notices.ts"), "--android", "--version", version, "--npm", npmList, "--native", nativeList, "--out", notices], { cwd: repo, stdio: "inherit", windowsHide: true });
  cpSync(notices, join(repo, "packages/mobile/android/app/src/main/assets/public/third-party-notices.txt"));
} finally {
  rmSync(scratch, { recursive: true, force: true });
}
const inputsSha256 = buildInputHash(repo);
const firebaseFile = join(repo, "packages/mobile/android/app/google-services.json");
const firebaseConfigSha256 = existsSync(firebaseFile) ? digest(firebaseFile) : null;
const apk = join(repo, `packages/mobile/android/app/build/outputs/apk/${release ? "release/app-release.apk" : "debug/app-debug.apk"}`);
if (release) {
  rmSync(apk, { force: true });
  execFileSync(process.execPath, [join(repo, "packages/mobile/scripts/build-debug-apk.mjs"), "--release"], { cwd: repo, stdio: "inherit", windowsHide: true });
} else {
  execSync("npm run android:debug -w @tjommie/mobile", { cwd: repo, stdio: "inherit", windowsHide: true });
}

if (!existsSync(apk)) throw new Error("Android build did not produce the expected signed APK.");
const script = String.raw`
$ErrorActionPreference='Stop'
Add-Type -AssemblyName System.IO.Compression.FileSystem
$inputData=[Console]::In.ReadToEnd() | ConvertFrom-Json
$zip=[System.IO.Compression.ZipFile]::OpenRead($inputData.apk)
try {
 $result=@(foreach($entry in $zip.Entries) {
   if($entry.FullName.StartsWith('assets/public/') -and !$entry.FullName.EndsWith('/')) {
     $stream=$entry.Open(); $hash=[System.Security.Cryptography.SHA256]::Create()
     try { $digest=([BitConverter]::ToString($hash.ComputeHash($stream))).Replace('-','').ToLowerInvariant(); [PSCustomObject]@{path=$entry.FullName.Substring(14);sha256=$digest} }
     finally { $hash.Dispose(); $stream.Dispose() }
   }
 })
 ConvertTo-Json -Compress -Depth 3 -InputObject $result
} finally { $zip.Dispose() }
`;
const output = execFileSync(join(process.env.SystemRoot ?? "C:\\Windows", "System32/WindowsPowerShell/v1.0/powershell.exe"), ["-NoProfile", "-NonInteractive", "-Command", script], { input: JSON.stringify({ apk }), encoding: "utf8", windowsHide: true, maxBuffer: 4 * 1024 * 1024 });
const entries: unknown = JSON.parse(output);
if (!Array.isArray(entries)) throw new Error("Could not verify the APK's bundled UI.");
const hashes = new Map<string, string>();
for (const entry of entries as unknown[]) {
  if (typeof entry !== "object" || entry === null || !("path" in entry) || !("sha256" in entry) || typeof entry.path !== "string" || typeof entry.sha256 !== "string" || hashes.has(entry.path)) throw new Error("Invalid APK asset entry.");
  hashes.set(entry.path, entry.sha256);
}
let assets = 0;
for (const file of readdirSync(ui, { recursive: true, withFileTypes: true })) {
  if (!file.isFile()) continue;
  const absolute = join(file.parentPath, file.name);
  const relative = absolute.slice(ui.length + 1).replace(/\\/g, "/");
  if (hashes.get(relative) !== digest(absolute)) throw new Error(`The APK has stale or missing UI bytes: ${relative}`);
  assets++;
}
if (assets === 0 || buildInputHash(repo) !== inputsSha256 || (existsSync(firebaseFile) ? digest(firebaseFile) : null) !== firebaseConfigSha256) throw new Error("Android inputs changed during packaging. Run npm run package:android again.");
const out = join(repo, "dist-mobile"); mkdirSync(out, { recursive: true });
const artifact = release ? `Tjommie-Android-${version}.apk` : acceptance ? `Tjommie-Phase4-Test-${version}.apk` : `Tjommie Android ${version} debug.apk`;
cpSync(apk, join(out, artifact));
const provenance = { version: 1, inputsSha256, firebaseConfigSha256, artifact, applicationId: acceptance ? "dev.tjommie.app.phase4test" : "dev.tjommie.app", sha256: digest(apk), uiAssetsVerified: assets, signing: release ? "Android release signing" : "Android debug signing; local testing only" };
writeFileSync(join(out, release ? `Tjommie-Android-${version}.provenance.json` : acceptance ? `Tjommie-Phase4-Test-${version}.provenance.json` : "provenance.json"), JSON.stringify(provenance, null, 2));
console.log(`Android package verified: ${assets} UI assets match the current build. ${join(out, artifact)}`);
