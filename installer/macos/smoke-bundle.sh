#!/bin/sh
# Proves the Mac app's bundler end to end without the real app (macOS plan M1.8): a stand-in binary and daemon, the pinned
# libpdfium.dylib (tools/fetch-pdfium.sh), and installer/macos/bundle-app.sh with the real sips, iconutil, codesign and
# ditto; then the bundle, its zip and its disk image are checked, and a production app without third-party notices is
# shown to be refused. About a minute, no Rust build: ci.yml's rust-macos-client runs it on
# every pull request, mac-dev.yml on every mac/** push. On a Mac only.
#
#   installer/macos/smoke-bundle.sh <an empty scratch folder>

set -euo pipefail

fail() {
    printf '%s\n' "$*" >&2
    exit 1
}

scratch=${1:?a scratch folder}
here=$(CDPATH='' cd -- "$(dirname -- "$0")" && pwd)
repo=$(CDPATH='' cd -- "$here/../.." && pwd)
mkdir -p -- "$scratch"

printf 'int main(void) { return 0; }\n' >"$scratch/stub.c"
cc -o "$scratch/tjommie-desktop" "$scratch/stub.c"
cc -o "$scratch/tjommie-daemon" "$scratch/stub.c"
cc -o "$scratch/tjommie-browser-helper" "$scratch/stub.c"
"$repo/tjommie-rs/tools/fetch-pdfium.sh" "$scratch/pdfium/libpdfium.dylib" "$scratch/pdfium/licenses" >/dev/null
version=$(python3 -I -c 'import json, sys; print(json.load(open(sys.argv[1]))["version"])' "$repo/package.json")

# The production app is the public download: without its third-party notices the bundler refuses, and writes nothing.
if refused=$("$here/bundle-app.sh" --identity production --version "$version" --binary "$scratch/tjommie-desktop" \
    --pdfium "$scratch/pdfium/libpdfium.dylib" --pdfium-licenses "$scratch/pdfium/licenses" \
    --icon "$repo/assets/icon-256.png" --out "$scratch/refused" 2>&1); then
    fail 'bundle-app.sh made a production app without third-party notices.'
fi
case $refused in
    *'--notices is required'*) ;;
    *) fail "bundle-app.sh refused the production app for another reason: $refused" ;;
esac
[ ! -e "$scratch/refused" ] || fail 'The refused production run wrote something.'

printf 'Tjommie - third-party notices (a stand-in)\n' >"$scratch/notices.txt"
"$here/bundle-app.sh" --identity dev --version "$version" --binary "$scratch/tjommie-desktop" \
    --pdfium "$scratch/pdfium/libpdfium.dylib" --pdfium-licenses "$scratch/pdfium/licenses" \
    --icon "$repo/assets/icon-256.png" --out "$scratch/out" --notices "$scratch/notices.txt" \
    --daemon "$scratch/tjommie-daemon" --browser-helper "$scratch/tjommie-browser-helper"

app="$scratch/out/Tjommie RS.app"
plist() {
    /usr/libexec/PlistBuddy -c "Print :$1" "$app/Contents/Info.plist"
}
for pair in CFBundleIdentifier=dev.tjommie.app.dev CFBundleExecutable=TjommieRS 'CFBundleName=Tjommie RS' \
    "CFBundleShortVersionString=$version" LSMinimumSystemVersion=15.0 CFBundleIconFile=AppIcon; do
    key=${pair%%=*}
    [ "$(plist "$key")" = "${pair#*=}" ] || fail "Info.plist $key is '$(plist "$key")', not '${pair#*=}'."
done
# macOS 15 asks before an app uses the local network and shows this reason; without it the phone can't pair over Wi-Fi.
case $(plist NSLocalNetworkUsageDescription) in
*phone*) ;;
*) fail 'Info.plist has no NSLocalNetworkUsageDescription that names the phone.' ;;
esac
[ -x "$app/Contents/MacOS/TjommieRS" ] || fail 'The executable is not executable.'
file "$app/Contents/Resources/AppIcon.icns"
iconutil -c iconset "$app/Contents/Resources/AppIcon.icns" -o "$scratch/check.iconset"
ls "$scratch/check.iconset"
# The app loads only the pinned dylib: what fetch-pdfium.sh checked is what the bundle holds, byte for byte.
cmp "$scratch/pdfium/libpdfium.dylib" "$app/Contents/Frameworks/libpdfium.dylib"
[ -f "$app/Contents/Resources/pdfium-licenses/LICENSE" ] || fail "pdfium's LICENSE is missing."
# Where the About screen reads them on a Mac (notices_path in crates/desktop/src/ui/settings/about.rs).
cmp "$scratch/notices.txt" "$app/Contents/Resources/third-party-notices.txt"
codesign --verify --deep --strict --verbose=2 "$app"
# The daemon is where the app looks for it (mac_bundled_daemon_path, M3 L1), signed on its own and then sealed.
daemon="$app/Contents/Resources/daemon/tjommie-daemon"
[ -x "$daemon" ] || fail 'The bundled daemon is missing or not executable.'
codesign -v --strict --verbose=2 "$daemon"
signed=$(codesign -dv "$daemon" 2>&1)
case $signed in
    *'Identifier=dev.tjommie.app.dev.daemon'*) ;;
    *) fail "The daemon is not signed under the dev identity: $signed" ;;
esac
# The browser helper's own app (Mac browser plan §3): where the app looks for it (bundled_exe), LSUIElement so it never
# shows in the Dock or Cmd+Tab, its own bundle id, and signed on its own before the app sealed it.
helper="$app/Contents/Helpers/Tjommie Browser.app"
[ -x "$helper/Contents/MacOS/tjommie-browser-helper" ] || fail 'The browser helper is missing or not executable.'
helper_plist() {
    /usr/libexec/PlistBuddy -c "Print :$1" "$helper/Contents/Info.plist"
}
for pair in CFBundleIdentifier=dev.tjommie.app.dev.browser CFBundleExecutable=tjommie-browser-helper LSUIElement=true \
    CFBundlePackageType=APPL "CFBundleShortVersionString=$version" LSMinimumSystemVersion=15.0; do
    key=${pair%%=*}
    [ "$(helper_plist "$key")" = "${pair#*=}" ] || fail "The helper's Info.plist $key is '$(helper_plist "$key")', not '${pair#*=}'."
done
codesign --verify --deep --strict --verbose=2 "$helper"
signed=$(codesign -dv "$helper" 2>&1)
case $signed in
    *'Identifier=dev.tjommie.app.dev.browser'*) ;;
    *) fail "The browser helper is not signed under its own bundle id: $signed" ;;
esac
codesign -dv --verbose=4 "$app" 2>&1 | grep -E '^(Identifier|Format|CDHash|Signature|CodeDirectory)'
# Ad hoc, so Gatekeeper refuses it until the owner chooses Open Anyway: shown, not required.
spctl --assess --type execute -vv "$app" 2>&1 || true

# The zip keeps the executable bit and the signature.
ditto -x -k "$scratch/out/Tjommie-macos-arm64.zip" "$scratch/unzipped"
unzipped="$scratch/unzipped/Tjommie RS.app"
[ -x "$unzipped/Contents/MacOS/TjommieRS" ] || fail 'The unzipped executable is not executable.'
codesign --verify --deep --strict "$unzipped"
codesign -v --strict "$unzipped/Contents/Resources/daemon/tjommie-daemon"
codesign --verify --deep --strict "$unzipped/Contents/Helpers/Tjommie Browser.app"
"$unzipped/Contents/MacOS/TjommieRS"

# The disk image holds the same signed app beside a link to Applications.
mounted="$scratch/mount"
mkdir -p -- "$mounted"
hdiutil attach -nobrowse -readonly -noautoopen -mountpoint "$mounted" "$scratch/out/Tjommie-macos-arm64.dmg" >/dev/null
trap 'hdiutil detach "$mounted" >/dev/null 2>&1 || true' EXIT
ls "$mounted"
[ "$(readlink "$mounted/Applications")" = /Applications ] || fail 'The disk image has no link to Applications.'
[ -x "$mounted/Tjommie RS.app/Contents/MacOS/TjommieRS" ] || fail 'The disk image has no executable app.'
codesign --verify --deep --strict "$mounted/Tjommie RS.app"
[ -x "$mounted/Tjommie RS.app/Contents/Resources/daemon/tjommie-daemon" ] || fail 'The disk image has no daemon.'
[ -x "$mounted/Tjommie RS.app/Contents/Helpers/Tjommie Browser.app/Contents/MacOS/tjommie-browser-helper" ] ||
    fail 'The disk image has no browser helper.'
cmp "$scratch/pdfium/libpdfium.dylib" "$mounted/Tjommie RS.app/Contents/Frameworks/libpdfium.dylib"
cmp "$scratch/notices.txt" "$mounted/Tjommie RS.app/Contents/Resources/third-party-notices.txt"
# The styled Finder window (installer/macos/dmg): dmgbuild's background (both sizes in one TIFF) and the .DS_Store that
# places the two icons either side of its arrow, read back with the same pinned ds_store.
[ -s "$mounted/.background.tiff" ] || fail 'The disk image has no background picture.'
[ -s "$mounted/.DS_Store" ] || fail 'The disk image has no .DS_Store, so Finder shows no layout.'
python3 -I -m venv "$scratch/venv"
"$scratch/venv/bin/python" -I -m pip install --quiet --disable-pip-version-check --no-deps --only-binary=:all: \
    --require-hashes -r "$here/dmg/requirements.txt"
"$scratch/venv/bin/python" -I - "$mounted/.DS_Store" 'Tjommie RS.app' <<'PY' || fail 'The disk image window is not laid out.'
import sys
from ds_store import DSStore

with DSStore.open(sys.argv[1], "r") as store:
    app = tuple(store[sys.argv[2]]["Iloc"])
    applications = tuple(store["Applications"]["Iloc"])
    view = store["."]["icvp"]
    window = store["."]["bwsp"]
problems = []
if app != (165, 190):
    problems.append(f"the app is at {app}, not (165, 190)")
if applications != (495, 190):
    problems.append(f"Applications is at {applications}, not (495, 190)")
if view.get("iconSize") != 128.0:
    problems.append(f"the icons are {view.get('iconSize')} px, not 128")
if view.get("backgroundType") != 2:
    problems.append("the window has no background picture")
if window.get("ShowToolbar") or window.get("ShowSidebar"):
    problems.append("the window shows a toolbar or sidebar")
print("\n".join(problems) or f"Laid out: app {app}, Applications {applications}, window {window.get('WindowBounds')}")
sys.exit(bool(problems))
PY
echo 'The bundle is whole and signed, its daemon and browser helper too, its zip and disk image keep it so, the disk image is laid out, and its executable runs.'
