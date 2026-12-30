// Copies the native plugins into the generated Android project and makes the few settings changes this app needs. Safe to run again.
// Run after `cap add android` or `cap sync android`:  node scripts/apply-native.mjs
import { cpSync, existsSync, mkdirSync, readFileSync, readdirSync, rmSync, statSync, writeFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";
import { patchFirebaseDependency, patchFirebaseVersion } from "./firebase-dependency.ts";

const here = dirname(fileURLToPath(import.meta.url));
const mobile = join(here, "..");
const android = join(mobile, "android");
const versionCodes = new Map([["0.3.0", 3], ["0.3.1", 4], ["0.3.2", 5], ["0.4.0", 6], ["0.4.1", 7], ["0.4.2", 8], ["0.5.0", 9], ["0.5.1", 10], ["0.6.0", 11], ["0.6.1", 12], ["0.7.0", 13], ["0.7.1", 14], ["0.7.2", 15], ["0.8.0", 16], ["0.8.1", 17], ["0.8.2", 18], ["0.9.0", 19], ["0.9.1", 20], ["0.9.2", 21], ["0.10.0", 22], ["0.10.1", 23]]);
if (process.argv[2] === "--check") {
  const requestedVersion = process.argv[3];
  if (process.argv.length !== 4 || !versionCodes.has(requestedVersion)) {
    throw new Error("Android versionCode needs a release-version rule for " + (requestedVersion ?? "a missing version") + ".");
  }
  console.log("Android versionCode mapping found for " + requestedVersion + ".");
  process.exit(0);
}
if (!existsSync(android)) throw new Error("There is no android/ project yet: run `npm run android:add -w @tjommie/mobile` first.");

const app = join(android, "app");
const firebase = process.env.TJOMMIE_GOOGLE_SERVICES_JSON;
if (firebase) {
  if (!existsSync(firebase) || !statSync(firebase).isFile()) throw new Error("TJOMMIE_GOOGLE_SERVICES_JSON must name a file.");
  cpSync(firebase, join(app, "google-services.json"));
}
const res = join(app, "src", "main", "res");
const icon = join(mobile, "..", "..", "assets", "icon-256.png");
mkdirSync(join(res, "drawable"), { recursive: true });
cpSync(icon, join(res, "drawable", "tjommie_logo.png"));
for (const density of readdirSync(res).filter((name) => /^mipmap-(?:m|h|xh|xxh|xxxh)dpi$/.test(name))) {
  cpSync(icon, join(res, density, "ic_launcher.png"));
  cpSync(icon, join(res, density, "ic_launcher_round.png"));
}
for (const name of ["ic_launcher.xml", "ic_launcher_round.xml"]) {
  writeFileSync(join(res, "mipmap-anydpi-v26", name), '<?xml version="1.0" encoding="utf-8"?><adaptive-icon xmlns:android="http://schemas.android.com/apk/res/android"><background android:drawable="@color/ic_launcher_background"/><foreground><inset android:drawable="@drawable/tjommie_logo" android:inset="12%"/></foreground></adaptive-icon>');
}
writeFileSync(join(res, "values", "ic_launcher_background.xml"), '<?xml version="1.0" encoding="utf-8"?><resources><color name="ic_launcher_background">#111111</color></resources>');
const javaDir = join(app, "src", "main", "java", "dev", "tjommie", "app");
cpSync(join(mobile, "native", "java", "dev", "tjommie", "app"), javaDir, { recursive: true, force: true });
// Remove only the retired app-owned save service; ordinary generated files are preserved.
rmSync(join(javaDir, "AttachmentSaveService.java"), { force: true });
cpSync(join(mobile, "native", "java-test", "dev", "tjommie", "app"), join(app, "src", "test", "java", "dev", "tjommie", "app"), { recursive: true, force: true });

function patch(file, change) {
  const before = readFileSync(file, "utf8");
  const after = change(before);
  if (after !== before) writeFileSync(file, after);
}
const must = (text, needle, what) => {
  if (!text.includes(needle)) throw new Error(`Could not find ${what} in the generated project; the template may have changed.`);
};

patch(join(android, "variables.gradle"), (gradle) => patchFirebaseVersion(gradle, "25.0.1"));

// The manifest: nothing in the app is backed up, and nothing travels over cleartext HTTP (the socket plugin is raw TCP, which this doesn't govern).
patch(join(app, "src", "main", "AndroidManifest.xml"), (xml) => {
  must(xml, "<application", "the <application> element");
  let out = xml;
  out = out.replaceAll('android:label="@string/app_name"', 'android:label="${appLabel}"').replaceAll('android:label="@string/title_activity_main"', 'android:label="${appLabel}"');
  if (!/android:allowBackup="false"/.test(out)) out = /android:allowBackup="[^"]*"/.test(out) ? out.replace(/android:allowBackup="[^"]*"/, 'android:allowBackup="false"') : out.replace("<application", '<application\n        android:allowBackup="false"');
  if (!/android:usesCleartextTraffic=/.test(out)) out = out.replace("<application", '<application\n        android:usesCleartextTraffic="false"');
  if (!/android:windowSoftInputMode=/.test(out)) out = out.replace("<activity", '<activity\n            android:windowSoftInputMode="adjustResize"');
  out = out.replace(/\s*<service\b[^>]*android:name="\.AttachmentSaveService"[^>]*\/\s*>/g, "");
  out = out.replace(/\s*<uses-permission\b[^>]*android:name="android\.permission\.FOREGROUND_SERVICE(?:_DATA_SYNC)?"[^>]*\/\s*>/g, "");
  for (const permission of ["android.permission.ACCESS_NETWORK_STATE", "android.permission.POST_NOTIFICATIONS", "android.permission.RECORD_AUDIO"]) {
    if (!out.includes(permission)) out = out.replace("</manifest>", `    <uses-permission android:name="${permission}" />\n</manifest>`);
  }
  if (!out.includes("android.speech.RecognitionService")) {
    const intent = '        <intent><action android:name="android.speech.RecognitionService" /></intent>\n';
    out = out.includes("</queries>") ? out.replace("</queries>", `${intent}    </queries>`) : out.replace("<application", `    <queries>\n${intent}    </queries>\n    <application`);
  }
  return out;
});

// Keep the launch/window canvas opaque, rather than AppCompat's default grey.
// Runtime appearance follows the app's own theme via TjommieAppearance.
// Only the window gets the canvas. A theme-level android:background is inherited by every view without one of its own, the system's
// text-selection toolbar included, whose transparent popup then paints a solid band over the page; so it stays @null (and reverts if set).
patch(join(res, "values", "styles.xml"), (xml) => {
  let out = xml.replace('<item name="android:background">@color/tjommie_canvas</item>', '<item name="android:background">@null</item>');
  if (!out.includes('name="android:windowBackground"')) out = out.replace('<item name="windowNoTitle">true</item>', '<item name="windowNoTitle">true</item>\n        <item name="android:windowBackground">@color/tjommie_canvas</item>');
  return out;
});
for (const [qualifier, color] of [["values", "#fcfcfc"], ["values-night", "#070707"]]) {
  mkdirSync(join(res, qualifier), { recursive: true });
  writeFileSync(join(res, qualifier, "tjommie_canvas.xml"), `<?xml version="1.0" encoding="utf-8"?><resources><color name="tjommie_canvas">${color}</color></resources>`);
}

// The scanner and the JVM tests' dependencies.
patch(join(app, "build.gradle"), (gradle) => {
  must(gradle, "dependencies {", "the dependencies block");
  let out = gradle;
  if (!out.includes('manifestPlaceholders = [appLabel: "Tjommie"]')) out = out.replace("defaultConfig {", 'defaultConfig {\n        manifestPlaceholders = [appLabel: "Tjommie"]');
  if (!out.includes('applicationIdSuffix ".phase4test"')) out = out.replace(/(buildTypes\s*\{)/, `$1
        debug {
            if (System.getenv("TJOMMIE_ANDROID_TEST_APP") == "1") {
                applicationIdSuffix ".phase4test"
                manifestPlaceholders = [appLabel: "Tjommie Phase 4 Test"]
            }
        }
`);
  const version = JSON.parse(readFileSync(join(mobile, "package.json"), "utf8")).version;
  // Explicit codes prevent patch releases from reusing an Android versionCode.
  const versionCode = versionCodes.get(version);
  if (versionCode === undefined) throw new Error("Android versionCode needs a release-version rule for this package version.");
  out = out.replace(/versionCode\s+\d+/, `versionCode ${versionCode}`);
  out = out.replace(/versionName\s+"[^"]*"/, `versionName "${version}"`);
  if (!out.includes('buildConfigField "boolean", "PUSH"')) out = out.replace("defaultConfig {", 'defaultConfig {\n        buildConfigField "boolean", "PUSH", file("google-services.json").isFile().toString()');
  if (!out.includes("buildFeatures {")) out = out.replace("    buildTypes {", "    buildFeatures { buildConfig true }\n    buildTypes {");
  if (!out.includes("signingConfigs {")) out = out.replace("    buildTypes {", `    signingConfigs {
        release {
            storeFile System.getenv("TJOMMIE_ANDROID_KEYSTORE") ? file(System.getenv("TJOMMIE_ANDROID_KEYSTORE")) : null
            storePassword System.getenv("TJOMMIE_ANDROID_KEYSTORE_PASSWORD")
            keyAlias System.getenv("TJOMMIE_ANDROID_KEY_ALIAS")
            keyPassword System.getenv("TJOMMIE_ANDROID_KEY_PASSWORD")
        }
    }
    buildTypes {`);
  if (!out.includes("signingConfig signingConfigs.release")) {
    const signed = out.replace(/(buildTypes\s*\{[\s\S]*?\brelease\s*\{)/, "$1\n            signingConfig signingConfigs.release");
    if (signed === out) throw new Error("Could not attach release signing to the Android build type.");
    out = signed;
  }
  if (!out.includes('tasks.register("requireReleaseSigning")')) out += `
tasks.register("requireReleaseSigning") {
    doLast {
        def names = ["TJOMMIE_ANDROID_KEYSTORE", "TJOMMIE_ANDROID_KEYSTORE_PASSWORD", "TJOMMIE_ANDROID_KEY_ALIAS", "TJOMMIE_ANDROID_KEY_PASSWORD"]
        if (names.any { !System.getenv(it) } || !file(System.getenv("TJOMMIE_ANDROID_KEYSTORE") ?: ".").isFile()) {
            throw new GradleException("Release signing requires all four TJOMMIE_ANDROID_* variables and a keystore file.")
        }
    }
}
tasks.matching { it.name in ["packageRelease", "packageReleaseUniversalApk", "signReleaseBundle"] }.configureEach { dependsOn(tasks.named("requireReleaseSigning")) }
`;
  out = out.replace('tasks.matching { it.name == "preReleaseBuild" }.configureEach { dependsOn(tasks.named("requireReleaseSigning")) }', 'tasks.matching { it.name in ["packageRelease", "packageReleaseUniversalApk", "signReleaseBundle"] }.configureEach { dependsOn(tasks.named("requireReleaseSigning")) }');
  if (!out.includes("play-services-code-scanner")) out = out.replace("dependencies {", "dependencies {\n    implementation 'com.google.android.gms:play-services-code-scanner:16.1.0'");
  out = patchFirebaseDependency(out, "$firebaseMessagingVersion");
  if (!/testImplementation\s+['"]junit:junit/.test(out)) out = out.replace("dependencies {", "dependencies {\n    testImplementation 'junit:junit:4.13.2'");
  return out;
});
console.log("Native plugins applied to", android);
