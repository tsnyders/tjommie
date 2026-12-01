#!/bin/sh
# Fetches cargo-about for the Mac app's third-party notices (macOS plan M1.10), the twin of
# installer/fetch-cargo-about.ps1: cargo-about-<version>-aarch64-apple-darwin.tar.gz from the project's release page,
# checked by SHA-256, then the cargo-about inside it, checked by SHA-256 while still inside the archive. Only when both
# match is anything extracted, into a new, empty temporary folder that is removed afterwards, and copied into the
# destination folder. Any mismatch fails with nothing written there. It never runs the tool and installs nothing. On
# success it prints the tool's full path. Plain POSIX sh, on a Mac.
#
#   installer/macos/fetch-cargo-about.sh "$RUNNER_TEMP/cargo-about"      # leaves .../cargo-about/cargo-about
#
# VERSION, ARCHIVE_SHA256, SHA256 and URL are the cargo-about-mac-arm64 entry of installer/tool-hashes.json, and
# scripts/third-party-notices.test.ts holds them together: change them together.

set -eu

VERSION='0.9.3'
ARCHIVE_SHA256='45520df8680978a6e7c4023ace0e3f311c73efc208cd68e5a7f4ed4822fa0349'
SHA256='d43f3ad43c48c36eb6c7a5abb2c7104396bea6117273cf0e6b74ad58add27af6'
URL='https://github.com/EmbarkStudios/cargo-about/releases/download/0.9.3/cargo-about-0.9.3-aarch64-apple-darwin.tar.gz'

destination=${1:?a destination folder}

# The SHA-256 of standard input, as lowercase hex.
sha256() {
    shasum -a 256 | cut -d ' ' -f 1
}

fail() {
    printf '%s\n' "$*" >&2
    exit 1
}

if [ -d "$destination" ] && [ -n "$(ls -A -- "$destination")" ]; then
    fail "The folder $destination is not empty; cargo-about is never fetched into a folder that has files in it."
fi

scratch=$(mktemp -d "${TMPDIR:-/tmp}/tjommie-cargo-about.XXXXXX")
trap 'rm -rf "$scratch"' EXIT
trap 'exit 1' HUP INT TERM

archive="$scratch/cargo-about.tar.gz"
inside="cargo-about-$VERSION-aarch64-apple-darwin/cargo-about"
curl -fsSL --proto '=https' --tlsv1.2 --retry 3 --retry-all-errors --retry-delay 5 -o "$archive" "$URL"
actual=$(sha256 <"$archive")
[ "$actual" = "$ARCHIVE_SHA256" ] ||
    fail "The cargo-about archive has SHA-256 $actual, not the pinned $ARCHIVE_SHA256. Nothing was extracted."
# Read out of the archive, not extracted: nothing reaches the disk until this matches too.
actual=$(tar -xzOf "$archive" "$inside" | sha256)
[ "$actual" = "$SHA256" ] || fail "$inside has SHA-256 $actual, not the pinned $SHA256. Nothing was extracted."

tar -xzf "$archive" -C "$scratch" "$inside"
# The bytes extracted are the bytes hashed.
actual=$(sha256 <"$scratch/$inside")
[ "$actual" = "$SHA256" ] || fail "The extracted $inside has SHA-256 $actual, not the pinned $SHA256."

mkdir -p -- "$destination"
cp -- "$scratch/$inside" "$destination/cargo-about"
printf '%s\n' "$(CDPATH='' cd -- "$destination" && pwd)/cargo-about"
