#!/bin/sh
# Assembles the Mac app from a built tjommie-desktop and signs it ad hoc (macOS plan M1.8). It runs on GitHub's Mac
# runners only: nothing is packaged on a developer's machine for release (AGENTS.md).
#
#   installer/macos/bundle-app.sh --identity dev --version 0.6.0 --binary target/release/tjommie-desktop \
#       --pdfium <libpdfium.dylib> --pdfium-licenses <folder> --icon <a square PNG, 256 px or more> --out <folder> \
#       [--notices <third-party-notices.txt>] [--daemon target/release/tjommie-daemon] \
#       [--browser-helper target/release/tjommie-browser-helper]
#
# It writes <out>/<product>.app, <out>/Tjommie-macos-arm64.zip (made with ditto, which keeps the signature and the
# executable's mode) and <out>/Tjommie-macos-arm64.dmg, the installer: the app beside a link to Applications, to drag it
# onto, in a styled Finder window (installer/macos/dmg: dmgbuild, pinned by hash in a throwaway venv, so python3 3.11 or
# later is needed). Neither is notarised (no Apple Developer ID yet), so the README tells users to choose Open Anyway. The bundle:
#   Contents/Info.plist                     the identity's bundle id, product and executable; the version; macOS 15.0
#   Contents/MacOS/<executable>             the binary
#   Contents/Frameworks/libpdfium.dylib     the pinned pdfium, checked here against the pin before and after signing
#   Contents/Resources/AppIcon.icns         made here with sips and iconutil from the PNG
#   Contents/Resources/pdfium-licenses/     pdfium's licence texts (Frameworks may hold code only, or codesign fails)
#   Contents/Resources/third-party-notices.txt
#                                           the notices (scripts/make-third-party-notices.ts --mac) the About screen
#                                           reads; required for --identity production, which is public
#   Contents/Resources/daemon/tjommie-daemon
#                                           with --daemon: the daemon the app runs (mac_bundled_daemon_path in
#                                           crates/desktop-host/src/daemon_process.rs); without it the app is a remote
#                                           client only
#   Contents/Helpers/Tjommie Browser.app/   with --browser-helper: the Mac agent browser's helper (Mac browser plan §3),
#                                           its own app with LSUIElement (no Dock icon, never in Cmd+Tab) and the bundle
#                                           id <app id>.browser, so WebKit keeps its stores apart from the app's; the app
#                                           finds it there (bundled_exe in crates/desktop-host/src/browser/webkit/client.rs)
# The names per identity are crates/desktop-host/src/identity.rs's macOS ones; scripts/workflows.test.ts compares them,
# and pins this script's guards. The dylib's pin is tjommie-rs/tools/fetch-pdfium.sh's DYLIB_SHA256, which
# scripts/tool-hashes.test.ts holds to pdf.rs and installer/tool-hashes.json. POSIX sh (pipefail is POSIX since 2024).

set -euo pipefail

fail() {
    printf '%s\n' "$*" >&2
    exit 1
}

# The SHA-256 of a file, as lowercase hex.
sha256() {
    hash=$(shasum -a 256 <"$1")
    printf '%s\n' "${hash%% *}"
}

here=$(CDPATH='' cd -- "$(dirname -- "$0")" && pwd)
pins="$here/../../tjommie-rs/tools/fetch-pdfium.sh"
pinned=$(sed -n "s/^DYLIB_SHA256='\([0-9a-f]\{64\}\)'\$/\1/p" "$pins")
[ -n "$pinned" ] || fail "No DYLIB_SHA256 in $pins."

identity='' version='' binary='' pdfium='' licenses='' icon='' out='' notices='' daemon='' helper=''
while [ "$#" -gt 0 ]; do
    [ "$#" -ge 2 ] || fail "$1 needs a value."
    case $1 in
        --identity) identity=$2 ;;
        --notices) notices=$2 ;;
        --daemon) daemon=$2 ;;
        --browser-helper) helper=$2 ;;
        --version) version=$2 ;;
        --binary) binary=$2 ;;
        --pdfium) pdfium=$2 ;;
        --pdfium-licenses) licenses=$2 ;;
        --icon) icon=$2 ;;
        --out) out=$2 ;;
        *) fail "Unknown argument: $1" ;;
    esac
    shift 2
done

case $identity in
    dev) product='Tjommie RS' executable='TjommieRS' identifier='dev.tjommie.app.dev' ;;
    production) product='Tjommie' executable='Tjommie' identifier='dev.tjommie.app' ;;
    updatetest) product='Tjommie Update Test' executable='Tjommie Update Test' identifier='dev.tjommie.app.updatetest' ;;
    *) fail "--identity is dev, production or updatetest, not '$identity'." ;;
esac
# CFBundleShortVersionString is numbers and dots only.
case $version in
    '' | *[!0-9.]* | .* | *. | *..*) fail "--version is like 0.6.0, not '$version'." ;;
esac
# The production app is the public download, so it never ships without the licences of what it is made with.
if [ -n "$notices" ]; then
    [ -s "$notices" ] || fail "Missing or empty: '$notices' (the third-party notices)."
    # The About screen refuses notices over 4 MiB (NOTICES_LIMIT in crates/desktop/src/ui/settings/about.rs).
    bytes=$(wc -c <"$notices" | tr -d ' ')
    [ "$bytes" -le 4194304 ] || fail "'$notices' is $bytes bytes, more than the 4 MiB the About screen will show."
elif [ "$identity" = production ]; then
    fail "--notices is required for --identity production: the public app ships its third-party notices."
fi
for file in "$binary" "$pdfium" "$icon"; do
    [ -f "$file" ] || fail "Missing: '$file'."
done
[ -z "$daemon" ] || [ -f "$daemon" ] || fail "Missing: '$daemon' (the daemon)."
[ -z "$helper" ] || [ -f "$helper" ] || fail "Missing: '$helper' (the browser helper)."
[ -f "$licenses/LICENSE" ] || fail "Missing: '$licenses/LICENSE' (fetch-pdfium.sh's licences folder)."
# The app loads only the pinned build, so a bundle with any other would ship with PDF previews broken: refused here.
[ "$(sha256 "$pdfium")" = "$pinned" ] || fail "'$pdfium' is not the pinned libpdfium.dylib ($pinned)."
[ -n "$out" ] || fail "--out is required."
size=$(sips -g pixelWidth "$icon" | awk '/pixelWidth/ { print $2 }')
[ "${size:-0}" -ge 256 ] || fail "The icon is ${size:-?} px wide; it needs 256 or more."

app="$out/$product.app"
contents="$app/Contents"
zip="$out/Tjommie-macos-arm64.zip"
dmg="$out/Tjommie-macos-arm64.dmg"
iconset="$out/AppIcon.iconset"
venv=$(mktemp -d "${TMPDIR:-/tmp}/tjommie-dmgbuild.XXXXXX")
# Nothing of an earlier run survives a failed one, and neither scratch folder outlives this one.
rm -rf -- "$app" "$zip" "$dmg"
trap 'rm -rf -- "$iconset" "$venv"' EXIT
mkdir -p -- "$contents/MacOS" "$contents/Frameworks" "$contents/Resources/pdfium-licenses"

cp -- "$binary" "$contents/MacOS/$executable"
# No `--` here: BSD chmod takes the mode as its first operand, so a `--` after it is a file name.
chmod 755 "$contents/MacOS/$executable"
cp -- "$pdfium" "$contents/Frameworks/libpdfium.dylib"
cp -- "$licenses"/* "$contents/Resources/pdfium-licenses/"
[ -z "$notices" ] || cp -- "$notices" "$contents/Resources/third-party-notices.txt"
if [ -n "$daemon" ]; then
    mkdir -p -- "$contents/Resources/daemon"
    cp -- "$daemon" "$contents/Resources/daemon/tjommie-daemon"
    chmod 755 "$contents/Resources/daemon/tjommie-daemon"
fi

if [ -n "$helper" ]; then
    helper_app="$contents/Helpers/Tjommie Browser.app"
    mkdir -p -- "$helper_app/Contents/MacOS"
    cp -- "$helper" "$helper_app/Contents/MacOS/tjommie-browser-helper"
    chmod 755 "$helper_app/Contents/MacOS/tjommie-browser-helper"
    cat >"$helper_app/Contents/Info.plist" <<EOF
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
	<key>CFBundleDevelopmentRegion</key>
	<string>en</string>
	<key>CFBundleExecutable</key>
	<string>tjommie-browser-helper</string>
	<key>CFBundleIdentifier</key>
	<string>$identifier.browser</string>
	<key>CFBundleInfoDictionaryVersion</key>
	<string>6.0</string>
	<key>CFBundleName</key>
	<string>$product Browser</string>
	<key>CFBundlePackageType</key>
	<string>APPL</string>
	<key>CFBundleShortVersionString</key>
	<string>$version</string>
	<key>CFBundleVersion</key>
	<string>$version</string>
	<key>LSMinimumSystemVersion</key>
	<string>15.0</string>
	<key>LSUIElement</key>
	<true/>
	<key>NSHighResolutionCapable</key>
	<true/>
</dict>
</plist>
EOF
    plutil -lint "$helper_app/Contents/Info.plist"
fi

# The icon, at each size the source has pixels for: the 256 px sources stop at 256, and macOS scales above that.
rm -rf -- "$iconset"
mkdir -p -- "$iconset"
for pair in 16:icon_16x16 32:icon_16x16@2x 32:icon_32x32 64:icon_32x32@2x 128:icon_128x128 \
    256:icon_128x128@2x 256:icon_256x256; do
    px=${pair%%:*}
    [ "$px" -le "$size" ] || continue
    sips -z "$px" "$px" "$icon" --out "$iconset/${pair#*:}.png" >/dev/null
done
iconutil -c icns "$iconset" -o "$contents/Resources/AppIcon.icns"
rm -rf -- "$iconset"
printf 'AppIcon.icns from %s, SHA-256 %s\n' "$icon" "$(sha256 "$icon")"

cat >"$contents/Info.plist" <<EOF
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
	<key>CFBundleDevelopmentRegion</key>
	<string>en</string>
	<key>CFBundleDisplayName</key>
	<string>$product</string>
	<key>CFBundleExecutable</key>
	<string>$executable</string>
	<key>CFBundleIconFile</key>
	<string>AppIcon</string>
	<key>CFBundleIdentifier</key>
	<string>$identifier</string>
	<key>CFBundleInfoDictionaryVersion</key>
	<string>6.0</string>
	<key>CFBundleName</key>
	<string>$product</string>
	<key>CFBundlePackageType</key>
	<string>APPL</string>
	<key>CFBundleShortVersionString</key>
	<string>$version</string>
	<key>CFBundleVersion</key>
	<string>$version</string>
	<key>LSMinimumSystemVersion</key>
	<string>15.0</string>
	<key>NSHighResolutionCapable</key>
	<true/>
	<key>NSLocalNetworkUsageDescription</key>
	<string>$product uses your local network to pair with your phone and to reach Tjommie on your other computers.</string>
</dict>
</plist>
EOF
plutil -lint "$contents/Info.plist"

# Ad hoc: no Apple Developer ID yet (plan Decision 3), so macOS asks once per build (Open Anyway) and the Keychain asks
# again after each new build. Not --deep: that would re-sign libpdfium.dylib, and the app loads only the dylib whose
# SHA-256 it pins (crates/desktop-host/src/pdf.rs). The dylib keeps the ad-hoc signature it ships with, which the
# bundle's seal records; the check below is deep. The daemon and the browser helper's app are signed first (inside
# out), so the app's seal records them as signed; the helper's app takes its identifier from its own Info.plist.
[ -z "$daemon" ] || codesign --force --sign - --identifier "$identifier.daemon" "$contents/Resources/daemon/tjommie-daemon"
[ -z "$helper" ] || codesign --force --sign - "$contents/Helpers/Tjommie Browser.app"
codesign --force --sign - "$app"
codesign --verify --deep --strict --verbose=2 "$app"
[ "$(sha256 "$contents/Frameworks/libpdfium.dylib")" = "$pinned" ] ||
    fail "Signing changed libpdfium.dylib, so the app's pin would refuse it."
codesign -dv "$app" 2>&1 | grep -E '^(Identifier|Format|CodeDirectory|Signature)[ =]'

ditto -c -k --keepParent "$app" "$zip"
printf '%s\n' "$zip"

# The disk image's Finder window (installer/macos/dmg/settings.py): the app on the left, Applications on the right, an
# arrow between them. dmgbuild writes the .DS_Store without Finder and copies the signed app in with ditto.
python3 -I -c 'import sys; sys.exit(sys.version_info < (3, 11))' || fail "dmgbuild needs python3 3.11 or later."
python3 -I -m venv "$venv"
"$venv/bin/python" -I -m pip install --quiet --disable-pip-version-check --no-deps --only-binary=:all: \
    --require-hashes -r "$here/dmg/requirements.txt"
# hdiutil now and then fails with "Resource busy" on GitHub's Mac runners (actions/runner-images#7522): three tries.
tries=0
until "$venv/bin/python" -I -m dmgbuild -s "$here/dmg/settings.py" -D "app=$app" -D "background=$here/dmg/background.png" "$product" "$dmg"; do
    tries=$((tries + 1))
    [ "$tries" -lt 3 ] || fail "dmgbuild failed $tries times."
    sleep 5
done
printf '%s\n' "$dmg"
