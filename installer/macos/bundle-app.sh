#!/bin/sh
# Assembles the Mac app from a built tjommie-desktop and signs it ad hoc (macOS plan M1.8). It runs on GitHub's Mac
# runners only: nothing is packaged on a developer's machine for release (AGENTS.md).
#
#   installer/macos/bundle-app.sh --identity dev --version 0.6.0 --binary target/release/tjommie-desktop \
#       --pdfium <libpdfium.dylib> --pdfium-licenses <folder> --icon <a square PNG, 256 px or more> --out <folder>
#
# It writes <out>/<product>.app and <out>/Tjommie-macos-arm64.zip (made with ditto, which keeps the signature and
# the executable's mode). The bundle:
#   Contents/Info.plist                     the identity's bundle id, product and executable; the version; macOS 15.0
#   Contents/MacOS/<executable>             the binary
#   Contents/Frameworks/libpdfium.dylib     the pinned pdfium (tools/fetch-pdfium.sh fetched and checked it), unchanged
#   Contents/Resources/AppIcon.icns         made here with sips and iconutil from the PNG
#   Contents/Resources/pdfium-licenses/     pdfium's licence texts (Frameworks may hold code only, or codesign fails)
# The names per identity are crates/desktop-host/src/identity.rs's macOS ones; scripts/workflows.test.ts compares them.
# Plain POSIX sh.

set -eu

fail() {
    printf '%s\n' "$*" >&2
    exit 1
}

identity='' version='' binary='' pdfium='' licenses='' icon='' out=''
while [ "$#" -gt 0 ]; do
    [ "$#" -ge 2 ] || fail "$1 needs a value."
    case $1 in
        --identity) identity=$2 ;;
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
    *) fail "--identity is dev or production, not '$identity'." ;;
esac
# CFBundleShortVersionString is numbers and dots only.
case $version in
    '' | *[!0-9.]* | .* | *. | *..*) fail "--version is like 0.6.0, not '$version'." ;;
esac
for file in "$binary" "$pdfium" "$icon"; do
    [ -f "$file" ] || fail "Missing: '$file'."
done
[ -f "$licenses/LICENSE" ] || fail "Missing: '$licenses/LICENSE' (fetch-pdfium.sh's licences folder)."
[ -n "$out" ] || fail "--out is required."
size=$(sips -g pixelWidth "$icon" | awk '/pixelWidth/ { print $2 }')
[ "${size:-0}" -ge 256 ] || fail "The icon is ${size:-?} px wide; it needs 256 or more."

app="$out/$product.app"
contents="$app/Contents"
rm -rf -- "$app"
mkdir -p -- "$contents/MacOS" "$contents/Frameworks" "$contents/Resources/pdfium-licenses"

cp -- "$binary" "$contents/MacOS/$executable"
# No `--` here: BSD chmod takes the mode as its first operand, so a `--` after it is a file name.
chmod 755 "$contents/MacOS/$executable"
cp -- "$pdfium" "$contents/Frameworks/libpdfium.dylib"
cp -- "$licenses"/* "$contents/Resources/pdfium-licenses/"

# The icon, at each size the source has pixels for: the 256 px sources stop at 256, and macOS scales above that.
iconset="$out/AppIcon.iconset"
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
printf 'AppIcon.icns from %s, SHA-256 %s\n' "$icon" "$(shasum -a 256 <"$icon" | cut -d ' ' -f 1)"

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
	<string>$product connects to Tjommie on your PC over your local network.</string>
</dict>
</plist>
EOF
plutil -lint "$contents/Info.plist"

# Ad hoc: no Apple Developer ID yet (plan Decision 3), so macOS asks once per build (Open Anyway) and the Keychain asks
# again after each new build. Not --deep: that would re-sign libpdfium.dylib, and the app loads only the dylib whose
# SHA-256 it pins (crates/desktop-host/src/pdf.rs). The dylib keeps the ad-hoc signature it ships with, which the
# bundle's seal records; the check below is deep.
codesign --force --sign - "$app"
codesign --verify --deep --strict --verbose=2 "$app"
cmp -s "$pdfium" "$contents/Frameworks/libpdfium.dylib" ||
    fail "Signing changed libpdfium.dylib, so the app's pin would refuse it."
codesign -dv "$app" 2>&1 | grep -E '^(Identifier|Format|CodeDirectory|Signature)[ =]'

zip="$out/Tjommie-macos-arm64.zip"
rm -f -- "$zip"
ditto -c -k --keepParent "$app" "$zip"
printf '%s\n' "$zip"
