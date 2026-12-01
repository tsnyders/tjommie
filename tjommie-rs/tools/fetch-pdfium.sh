#!/bin/sh
# Fetches libpdfium.dylib for the PDF viewer on the Mac (macOS plan M1.5), the twin of fetch-pdfium.ps1:
# pdfium-mac-arm64.tgz from the pinned bblanchon/pdfium-binaries release, checked by SHA-256, then its
# lib/libpdfium.dylib, checked by SHA-256 while still inside the archive. Only when both match is anything extracted,
# into a new, empty temporary folder that is removed afterwards, and copied to the destination (written beside it,
# then renamed into place). Any mismatch fails and leaves the destination as it was. On success it prints the dylib's
# full path. Plain POSIX sh.
#
#   tools/fetch-pdfium.sh                                      # to tjommie-rs/resources/pdfium/libpdfium.dylib
#   tools/fetch-pdfium.sh "$RUNNER_TEMP/pdfium/libpdfium.dylib"
#   tools/fetch-pdfium.sh <the dylib> <a licences folder>      # also pdfium's LICENSE and the 18 texts in licenses/
#
# RELEASE and DYLIB_SHA256 are PDFIUM_RELEASE and the macOS PDFIUM_SHA256 in crates/desktop-host/src/pdf.rs, and the
# pdfium-mac-arm64 entry of installer/tool-hashes.json: change them together.

set -eu

RELEASE='chromium/8125'
ARCHIVE_SHA256='4939bd935ac83ddc09a3a4f038bc43a19cea1660316a3667f26cb07a070e139d'
DYLIB_SHA256='a45c44645523968525c710462691dd974f4efb1013ce1c249919a0939cfb373a'
URL='https://github.com/bblanchon/pdfium-binaries/releases/download/chromium%2F8125/pdfium-mac-arm64.tgz'

here=$(CDPATH='' cd -- "$(dirname -- "$0")" && pwd)
destination=${1:-"$here/../resources/pdfium/libpdfium.dylib"}
licenses=${2:-}

# The SHA-256 of standard input, as lowercase hex.
sha256() {
    if command -v shasum >/dev/null 2>&1; then
        shasum -a 256 | cut -d ' ' -f 1
    else
        sha256sum | cut -d ' ' -f 1
    fi
}

fail() {
    printf '%s\n' "$*" >&2
    exit 1
}

partial=''
scratch=$(mktemp -d "${TMPDIR:-/tmp}/tjommie-pdfium.XXXXXX")
trap 'rm -rf "$scratch"; [ -z "$partial" ] || rm -f "$partial"' EXIT
trap 'exit 1' HUP INT TERM

archive="$scratch/pdfium-mac-arm64.tgz"
curl -fsSL --proto '=https' --tlsv1.2 --retry 3 --retry-all-errors --retry-delay 5 -o "$archive" "$URL"
actual=$(sha256 < "$archive")
[ "$actual" = "$ARCHIVE_SHA256" ] ||
    fail "pdfium-mac-arm64.tgz ($RELEASE) has SHA-256 $actual, not the pinned $ARCHIVE_SHA256."
# Read out of the archive, not extracted: nothing reaches the disk until this matches too.
actual=$(tar -xzOf "$archive" lib/libpdfium.dylib | sha256)
[ "$actual" = "$DYLIB_SHA256" ] ||
    fail "lib/libpdfium.dylib ($RELEASE) has SHA-256 $actual, not the pinned $DYLIB_SHA256."

tar -xzf "$archive" -C "$scratch" lib/libpdfium.dylib
dylib="$scratch/lib/libpdfium.dylib"
# The bytes extracted are the bytes hashed.
actual=$(sha256 < "$dylib")
[ "$actual" = "$DYLIB_SHA256" ] ||
    fail "The extracted lib/libpdfium.dylib has SHA-256 $actual, not the pinned $DYLIB_SHA256."

if [ -n "$licenses" ]; then
    tar -xzf "$archive" -C "$scratch" LICENSE licenses
    mkdir -p "$licenses"
    cp "$scratch/LICENSE" "$scratch"/licenses/* "$licenses/"
fi

folder=$(dirname -- "$destination")
mkdir -p "$folder"
# Beside the destination, then renamed over it, so no one ever reads half a file.
partial="$destination.partial.$$"
cp "$dylib" "$partial"
mv -f "$partial" "$destination"
partial=''
printf '%s\n' "$(CDPATH='' cd -- "$folder" && pwd)/$(basename -- "$destination")"
