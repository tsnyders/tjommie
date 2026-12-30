#!/usr/bin/env bash
# Builds the Mac app on Codemagic: starts a workflow of codemagic.yaml there, waits for it and unpacks its mac-build.zip into a folder.
#   CODEMAGIC_API_TOKEN=... scripts/codemagic-build.sh <workflow> <tag|branch> <name of the tag or branch> <commit> <folder>
# DRY_RUN, when it is set, goes along to the build. The build has to be of <commit>: a branch can move after the GitHub run began.
set -euo pipefail

workflow=$1 kind=$2 ref=$3 commit=$4 out=$5
fail() { echo "::error::$*"; exit 1; }
[ -n "${CODEMAGIC_API_TOKEN:-}" ] || fail "The repository secret CODEMAGIC_API_TOKEN is missing, so the Mac app cannot be built."

# The token goes in through a file descriptor, so it is on no command line.
api() {
  curl --proto '=https' -sS --fail-with-body --max-time 60 \
    --config <(printf 'header = "x-auth-token: %s"\n' "$CODEMAGIC_API_TOKEN") "$@"
}
url=https://codemagic.io/api/v3

apps=$(api "$url/user/apps?page_size=100") || fail "Codemagic did not list its apps: $apps"
app=$(jq -r '[.data[] | select((.name | ascii_downcase) == "tjommie" and (.archived | not)) | .id] | if length == 1 then .[0] else "" end' <<< "$apps")
[ -n "$app" ] || fail "Codemagic has no app named tjommie for this token, or more than one."

body=$(jq -n --arg workflow "$workflow" --arg kind "$kind" --arg ref "$ref" --arg dry "${DRY_RUN:-true}" \
  '{workflow_id: $workflow, ($kind): $ref, environment: {variables: {DRY_RUN: $dry}}}')
started=$(api -H 'content-type: application/json' --data "$body" "$url/apps/$app/builds") || fail "Codemagic did not start the build: $started"
build=$(jq -er '.data.id' <<< "$started") || fail "Codemagic did not name the build it started: $started"

# A run that stops early, or is cancelled, stops its build too: the free minutes are few.
status=
trap '[ "$status" = finished ] || api -X POST "$url/builds/$build/cancel" > /dev/null 2>&1 || true' EXIT
trap 'exit 130' INT TERM
echo "Building on Codemagic: https://codemagic.io/app/$app/build/$build"

# An annotated tag has an id of its own, and Codemagic names that one instead of the commit's. It counts when the tag stands on <commit>.
annotated=
[ "$kind" != tag ] || annotated=$(git ls-remote origin "refs/tags/$ref" "refs/tags/$ref^{}" |
  awk -v commit="$commit" '{ id[NR] = $1 } END { if (NR == 2 && id[2] == commit) print id[1] }') || true

misses=0
while [ "$status" != finished ]; do
  sleep 15 & wait $!
  # A build is not found for a moment after it starts, and one failed read is no failed build.
  if ! answer=$(api "$url/builds/$build" 2>&1); then
    misses=$((misses + 1))
    [ "$misses" -lt 20 ] || fail "Codemagic stopped answering about the build: $answer"
    continue
  fi
  misses=0
  now=$(jq -r '.data.status' <<< "$answer")
  [ "$now" = "$status" ] || echo "Codemagic: $now"
  status=$now
  built=$(jq -r '.data.commit.hash // ""' <<< "$answer")
  [[ $commit == "$built"* || $built == "$annotated" ]] || { status=wrong; fail "Codemagic is building $built, not $commit."; }
  case $status in
    failed | canceled | timeout | skipped) fail "The Codemagic build ended as $status: $(jq -r '.data.failure_message // "see its page"' <<< "$answer")" ;;
  esac
done
[ -n "$built" ] || fail "Codemagic did not say which commit it built."

link=$(jq -r '[.data.artifacts[] | select(.name == "mac-build.zip") | .short_lived_download_url] | .[0] // ""' <<< "$answer")
[ -n "$link" ] || fail "The Codemagic build has no mac-build.zip."
zip=$(mktemp)
curl --proto '=https' -fsSL --retry 3 --max-time 600 -o "$zip" "$link" || fail "mac-build.zip did not download."
mkdir -p "$out"
unzip -jq "$zip" -d "$out"
ls -l "$out"
