#!/usr/bin/env bash
# Check an APK of the Android app (mobile/android) against the 16 KB page rule of Google Play and the size budget.
#
# - `zipalign -c -P 16 4` checks that each native library in the APK is aligned to 16 KB in the zip, and each other
#   stored entry to 4 bytes. A failure names each entry that is not aligned.
# - `llvm-readelf -lW` checks that each LOAD segment of each native library is aligned to 16 KB (0x4000) or more.
# - The APK is at most APK_BUDGET_MB (default 35: the chats budget of the GitHub APK with two ABIs), and each native
#   library is at most LIB_BUDGET_MB (default 18: the chats budget of one ABI).
#
# Usage: scripts/check-android-apk.sh APK
# Environment: ANDROID_HOME (default ~/Android/Sdk), ANDROID_NDK_HOME (default: the newest NDK under ANDROID_HOME).
set -euo pipefail

(($# == 1)) || {
  echo "usage: scripts/check-android-apk.sh APK" >&2
  exit 2
}
APK="$1"
[[ -f "$APK" ]] || {
  echo "no APK at $APK" >&2
  exit 2
}
python3 -I -c 'import sys, zipfile; sys.exit(not zipfile.is_zipfile(sys.argv[1]))' "$APK" || {
  echo "not an APK (not a zip): $APK" >&2
  exit 2
}
APK_BUDGET_MB="${APK_BUDGET_MB:-35}"
LIB_BUDGET_MB="${LIB_BUDGET_MB:-18}"

ANDROID_HOME="${ANDROID_HOME:-$HOME/Android/Sdk}"
if [[ -z "${ANDROID_NDK_HOME:-}" ]]; then
  ANDROID_NDK_HOME="$(find "$ANDROID_HOME/ndk" -mindepth 1 -maxdepth 1 -type d 2>/dev/null | sort -V | tail -n 1)"
fi
ZIPALIGN="$(find "$ANDROID_HOME/build-tools" -mindepth 2 -maxdepth 2 -name zipalign 2>/dev/null | sort -V | tail -n 1)"
READELF="$(find "$ANDROID_NDK_HOME/toolchains/llvm/prebuilt" -mindepth 3 -maxdepth 3 -name llvm-readelf 2>/dev/null |
  head -n 1)"
[[ -x "$ZIPALIGN" ]] || {
  echo "no zipalign under $ANDROID_HOME/build-tools" >&2
  exit 2
}
[[ -x "$READELF" ]] || {
  echo "no llvm-readelf in the NDK at $ANDROID_NDK_HOME" >&2
  exit 2
}

failed=0
fail() {
  echo "FAIL: $*" >&2
  failed=1
}

if zipalign_report="$("$ZIPALIGN" -c -v -P 16 4 "$APK" 2>&1)"; then
  echo "zip alignment: the native libraries are 16 KB-aligned, the other stored entries 4-byte-aligned"
else
  fail "zipalign -c -P 16 4: these entries are not aligned (a native library to 16 KB, another stored entry to 4 bytes):"
  bad="$(grep -F '(BAD' <<<"$zipalign_report" || true)"
  sed 's/^ */  /' <<<"${bad:-$zipalign_report}" >&2
fi

WORK="$(mktemp -d)"
trap 'rm -rf "${WORK:?}"' EXIT
python3 -I - "$APK" "$WORK" <<'PY'
import sys
import zipfile

with zipfile.ZipFile(sys.argv[1]) as apk:
    for name in apk.namelist():
        if name.startswith("lib/") and name.endswith(".so"):
            apk.extract(name, sys.argv[2])
PY

libs=0
while IFS= read -r -d '' lib; do
  libs=$((libs + 1))
  rel="${lib#"$WORK"/}"
  headers="$("$READELF" -lW "$lib" 2>/dev/null)" || {
    fail "$rel: not a readable ELF file"
    continue
  }
  small=""
  loads=0
  while IFS= read -r align; do
    loads=$((loads + 1))
    ((align >= 16384)) || small+="$align "
  done < <(awk '$1 == "LOAD" { print $NF }' <<<"$headers")
  if ((loads == 0)); then
    fail "$rel: no LOAD segment"
  elif [[ -n "$small" ]]; then
    fail "$rel: LOAD segments aligned below 16 KB ($small)"
  else
    echo "ELF alignment: $rel has 16 KB LOAD segments"
  fi
  bytes="$(stat -c %s "$lib")"
  echo "size: $rel is $((bytes / 1024)) KiB (budget $LIB_BUDGET_MB MiB)"
  ((bytes <= LIB_BUDGET_MB * 1024 * 1024)) || fail "$rel is over its budget of $LIB_BUDGET_MB MiB"
done < <(find "$WORK/lib" -name '*.so' -print0 2>/dev/null)
((libs > 0)) || fail "the APK holds no native library"

bytes="$(stat -c %s "$APK")"
echo "size: the APK is $((bytes / 1024)) KiB (budget $APK_BUDGET_MB MiB)"
((bytes <= APK_BUDGET_MB * 1024 * 1024)) || fail "the APK is over its budget of $APK_BUDGET_MB MiB"

exit "$failed"
