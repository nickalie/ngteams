#!/usr/bin/env bash
# Build the Android app (mobile/android) over the Rust facade (crates/teams-mobile):
#
# 1. cargo-ndk builds libteams_mobile.so for the ABIs of ngteams.abis (gradle.properties) at API 29 (the app's minSdk) into
#    mobile/android/core/generated/jniLibs/<abi>/. The libraries link with 16 KB pages. When a Gradle task names the qa
#    build (the e2e tests), it also builds the test-support library for x86_64 (the emulator) into
#    mobile/android/core/generated/jniLibs-qa/x86_64/: only that build can sign in at the harness's made-up Entra, and
#    every other build of the app refuses to run on it.
# 2. The crate's own `uniffi-bindgen` (feature `bindgen`, a host build) reads the host build of the library and
#    writes the Kotlin bindings in library mode into mobile/android/core/generated/uniffi/kotlin/. The JVM tests
#    load the same host library through JNA.
# 3. Gradle runs in mobile/android with the given tasks (default: :app:assembleGithubDebug).
#
# Nothing generated is committed. A Gradle build without the generated files fails and names this script.
#
# Usage: scripts/build-android.sh [--profile android|dev] [--no-gradle] [GRADLE_TASK_OR_OPTION...]
#   --profile    the cargo profile of the Android libraries (default: android, the small release build)
#   --no-gradle  stop after the bindings
#
# Environment: ANDROID_HOME (default ~/Android/Sdk); ANDROID_NDK_HOME (default: the newest NDK under ANDROID_HOME).
set -euo pipefail

usage() {
  echo "usage: scripts/build-android.sh [--profile android|dev] [--no-gradle] [GRADLE_TASK_OR_OPTION...]" >&2
  exit 2
}

PROFILE=android
GRADLE=1
TASKS=()
while (($#)); do
  case "$1" in
    --profile)
      (($# >= 2)) && [[ "$2" == android || "$2" == dev ]] || usage
      PROFILE="$2"
      shift 2
      ;;
    --no-gradle)
      GRADLE=0
      shift
      ;;
    -h | --help) usage ;;
    *)
      TASKS+=("$1")
      shift
      ;;
  esac
done
has_task=0
for task in ${TASKS[@]+"${TASKS[@]}"}; do
  [[ "$task" == -* ]] || has_task=1
done
((has_task)) || TASKS+=(:app:assembleGithubDebug)

ROOT="$(cd "$(dirname "$0")/.." && pwd)"
cd "$ROOT"

export ANDROID_HOME="${ANDROID_HOME:-$HOME/Android/Sdk}"
if [[ -z "${ANDROID_NDK_HOME:-}" ]]; then
  ANDROID_NDK_HOME="$(find "$ANDROID_HOME/ndk" -mindepth 1 -maxdepth 1 -type d 2>/dev/null | sort -V | tail -n 1)"
fi
[[ -n "$ANDROID_NDK_HOME" && -d "$ANDROID_NDK_HOME" ]] || {
  echo "no Android NDK: set ANDROID_NDK_HOME or install one under $ANDROID_HOME/ndk" >&2
  exit 1
}
export ANDROID_NDK_HOME

ANDROID_DIR="$ROOT/mobile/android"
GENERATED="$ANDROID_DIR/core/generated"
JNI_LIBS="$GENERATED/jniLibs"
JNI_LIBS_QA="$GENERATED/jniLibs-qa"
BINDINGS="$GENERATED/uniffi/kotlin"
TARGET="${CARGO_TARGET_DIR:-$ROOT/target}"

# Play wants 16 KB-aligned native libraries for apps that target Android 15 or later; NDK 27 links 4 KB by default
PAGES="-C link-arg=-Wl,-z,max-page-size=16384"
export CARGO_TARGET_AARCH64_LINUX_ANDROID_RUSTFLAGS="${CARGO_TARGET_AARCH64_LINUX_ANDROID_RUSTFLAGS:-} $PAGES"
export CARGO_TARGET_X86_64_LINUX_ANDROID_RUSTFLAGS="${CARGO_TARGET_X86_64_LINUX_ANDROID_RUSTFLAGS:-} $PAGES"

# a RUSTFLAGS of the caller replaces the target flags above, so it gets the page flag too
ndk_env=()
[[ -z "${RUSTFLAGS+set}" ]] || ndk_env=(RUSTFLAGS="$RUSTFLAGS $PAGES")

abi_flags=()
IFS=, read -ra abis <<<"$(sed -n 's/^ngteams\.abis=//p' "$ANDROID_DIR/gradle.properties")"
((${#abis[@]})) || {
  echo "no ngteams.abis in $ANDROID_DIR/gradle.properties" >&2
  exit 1
}
for abi in "${abis[@]}"; do
  abi_flags+=(-t "$abi")
done

rm -rf "${JNI_LIBS:?}"
env ${ndk_env[@]+"${ndk_env[@]}"} cargo ndk "${abi_flags[@]}" -P 29 -o "$JNI_LIBS" build -p teams-mobile \
  --profile "$PROFILE"

qa=0
for task in ${TASKS[@]+"${TASKS[@]}"}; do
  [[ "$task" == -* || "$task" != *Qa* ]] || qa=1
done
if ((qa)); then
  rm -rf "${JNI_LIBS_QA:?}"
  env ${ndk_env[@]+"${ndk_env[@]}"} cargo ndk -t x86_64 -P 29 -o "$JNI_LIBS_QA" build -p teams-mobile \
    --features test-support --profile "$PROFILE"
fi

# Library mode reads the interface from the metadata symbols of a library. The stripped Android libraries have none,
# so the bindgen reads the host library, which has the same interface. It reads uniffi.toml from the crate.
cargo build -p teams-mobile --features bindgen --lib --bin uniffi-bindgen
rm -rf "${BINDINGS:?}"
"$TARGET/debug/uniffi-bindgen" generate --library "$TARGET/debug/libteams_mobile.so" --language kotlin --no-format \
  --out-dir "$BINDINGS"

if ((GRADLE)); then
  (cd "$ANDROID_DIR" && ./gradlew -Pngteams.hostLibDir="$TARGET/debug" "${TASKS[@]}")
fi
