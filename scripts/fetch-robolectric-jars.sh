#!/usr/bin/env bash
# Put the Robolectric android-all-instrumented jars into the local Maven repository before the JVM tests start.
#
# Robolectric downloads each jar from Maven Central when a test needs it, with no retry. Maven Central can answer
# HTTP 429 (rate limit). This script fetches the jar, its pom and their .sha512 files with curl, which retries with
# back-off and obeys Retry-After. It checks the jar against its SHA-512. It skips a version that is already present.
# Robolectric then finds each jar in the local repository and downloads nothing.
#
# Usage: scripts/fetch-robolectric-jars.sh VERSION...   (for example 16-robolectric-13921718-i7)
# Environment: ROBOLECTRIC_REPO (default ~/.m2/repository, where Robolectric looks), MAVEN_URL (default Maven Central).
set -euo pipefail

(($# >= 1)) || {
  echo "usage: scripts/fetch-robolectric-jars.sh VERSION..." >&2
  exit 2
}
REPO="${ROBOLECTRIC_REPO:-$HOME/.m2/repository}"
MAVEN_URL="${MAVEN_URL:-https://repo1.maven.org/maven2}"
ARTIFACT=org/robolectric/android-all-instrumented

fetch() {
  # --retry-max-time does not stop a stalled transfer; --max-time and the speed limit do
  curl --fail --silent --show-error --location --retry 8 --retry-max-time 600 \
    --connect-timeout 30 --max-time 600 --speed-limit 1024 --speed-time 60 --output "$2" "$1"
}

for version in "$@"; do
  dir="$REPO/$ARTIFACT/$version"
  name="android-all-instrumented-$version"
  if [[ -f "$dir/$name.jar" ]]; then
    echo "present: $version"
    continue
  fi
  mkdir -p "$dir"
  # the staging directory is on the file system of the repository, so that each mv is a rename
  staging="$(mktemp -d "$REPO/$ARTIFACT/.staging.XXXXXX")"
  trap 'rm -rf "$staging"' EXIT
  for file in "$name.jar" "$name.jar.sha512" "$name.pom" "$name.pom.sha512"; do
    fetch "$MAVEN_URL/$ARTIFACT/$version/$file" "$staging/$file"
  done
  for file in "$name.jar" "$name.pom"; do
    echo "$(tr -d '[:space:]' <"$staging/$file.sha512")  $staging/$file" | sha512sum --check --quiet
  done
  # the jar comes last: Robolectric takes a version as present when its jar exists
  mv "$staging/$name.jar.sha512" "$staging/$name.pom" "$staging/$name.pom.sha512" "$dir/"
  mv "$staging/$name.jar" "$dir/"
  rmdir "$staging"
  trap - EXIT
  echo "fetched: $version"
done
