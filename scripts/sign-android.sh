#!/usr/bin/env bash
# Sign the Android release packages with the ngteams APK key, and refuse any other key.
#
#   scripts/sign-android.sh certificate
#       prints the committed certificate SHA-256 (packaging/android/apk-certificate.sha256), or nothing while the file
#       holds the placeholder "no-key-yet". A file in another form fails.
#   scripts/sign-android.sh sign APK_IN APK_OUT AAB_IN AAB_OUT
#       signs the unsigned APK with apksigner (after `zipalign -P 16`) and the unsigned bundle with jarsigner. The key
#       comes from SIGN_KEYSTORE (the PKCS12 keystore, base64), SIGN_KEYSTORE_PASSWORD, SIGN_KEY_ALIAS and
#       SIGN_KEY_PASSWORD. Before it signs, the certificate of the key must be the committed one. After it signs,
#       each output must verify with the committed certificate, else both outputs are deleted.
#
# Environment: ANDROID_HOME (default ~/Android/Sdk); APK_CERTIFICATE_FILE (default: the committed file; the dry run
# gives its own). The keystore goes to a 0600 file in a private temporary directory that is removed on exit. The
# passwords stay in the environment and reach keytool, apksigner and jarsigner through their env forms, never a
# command line or a log.
set -euo pipefail

ROOT="$(cd "$(dirname "$0")/.." && pwd)"
CERTIFICATE_FILE="${APK_CERTIFICATE_FILE:-$ROOT/packaging/android/apk-certificate.sha256}"
PLACEHOLDER=no-key-yet
VERIFIED=0

die() {
  echo "sign-android.sh: $*" >&2
  exit 1
}
usage() {
  die "usage: scripts/sign-android.sh certificate | sign APK_IN APK_OUT AAB_IN AAB_OUT"
}

# the committed digest, or nothing for the placeholder
committed() {
  [[ -f "$CERTIFICATE_FILE" ]] || die "no certificate file at $CERTIFICATE_FILE"
  local lines
  lines="$(grep -v -e '^[[:space:]]*#' -e '^[[:space:]]*$' "$CERTIFICATE_FILE" | tr -d '[:space:]' || true)"
  if [[ "$lines" == "$PLACEHOLDER" ]]; then
    return 0
  fi
  [[ "$lines" =~ ^[0-9a-f]{64}$ ]] ||
    die "$CERTIFICATE_FILE must hold one SHA-256 (64 lowercase hex digits) or the placeholder $PLACEHOLDER"
  echo "$lines"
}

# "AB:CD:..." from keytool to "abcd..."
plain_digest() {
  tr -d ':[:space:]' | tr '[:upper:]' '[:lower:]'
}

# the SHA-256 of the one signer certificate of an APK
apk_certificate() {
  local digests
  # "Signer #1 certificate ..." in older build tools, "V3.0 Signer: certificate ..." in newer ones, one line per scheme
  digests="$("$APKSIGNER" verify --print-certs "$1" |
    sed -En 's/^(Signer #[0-9]+|V[0-9.]+ Signer( #[0-9]+)?):? certificate SHA-256 digest: //p' | sort -u)"
  [[ -n "$digests" && "$(wc -l <<<"$digests")" == 1 ]] || die "$(basename "$1") has not exactly one signer"
  plain_digest <<<"$digests"
}

# the SHA-256 of the one signer certificate of a jar-signed bundle
aab_certificate() {
  # not -strict: it refuses each self-signed certificate, and an app signing key is self-signed
  "$JARSIGNER" -verify "$1" | grep -x 'jar verified\.' >/dev/null || die "$(basename "$1") does not verify (jarsigner -verify)"
  local digests
  digests="$("$KEYTOOL" -printcert -jarfile "$1" | sed -n 's/^[[:space:]]*SHA256: //p' | sort -u)"
  [[ -n "$digests" && "$(wc -l <<<"$digests")" == 1 ]] || die "$(basename "$1") has not exactly one signer"
  plain_digest <<<"$digests"
}

find_tools() {
  local sdk="${ANDROID_HOME:-$HOME/Android/Sdk}"
  APKSIGNER="$(find "$sdk/build-tools" -mindepth 2 -maxdepth 2 -name apksigner 2>/dev/null | sort -V | tail -n 1)"
  ZIPALIGN="$(dirname "${APKSIGNER:-.}")/zipalign"
  [[ -x "$APKSIGNER" && -x "$ZIPALIGN" ]] || die "no apksigner and zipalign under $sdk/build-tools"
  local java_bin="${JAVA_HOME:+$JAVA_HOME/bin/}"
  KEYTOOL="${java_bin}keytool"
  JARSIGNER="${java_bin}jarsigner"
  command -v "$KEYTOOL" >/dev/null || die "no keytool (set JAVA_HOME)"
  command -v "$JARSIGNER" >/dev/null || die "no jarsigner (set JAVA_HOME)"
}

sign() {
  (($# == 4)) || usage
  local apk_in="$1" apk_out="$2" aab_in="$3" aab_out="$4"
  [[ -s "$apk_in" ]] || die "$apk_in is empty or missing"
  [[ -s "$aab_in" ]] || die "$aab_in is empty or missing"
  local expected
  expected="$(committed)"
  [[ -n "$expected" ]] || die "$CERTIFICATE_FILE holds the placeholder: no APK key is committed yet"
  local name
  for name in SIGN_KEYSTORE SIGN_KEYSTORE_PASSWORD SIGN_KEY_ALIAS SIGN_KEY_PASSWORD; do
    [[ -n "${!name:-}" ]] || die "$name is not set"
  done
  find_tools

  local work
  work="$(umask 077 && mktemp -d)"
  # shellcheck disable=SC2064 # the path is fixed now
  trap "rm -rf '${work:?}'" EXIT
  (umask 077 && base64 --decode >"$work/keystore" <<<"$SIGN_KEYSTORE") 2>/dev/null || die "SIGN_KEYSTORE is not base64"

  local key
  key="$("$KEYTOOL" -list -v -keystore "$work/keystore" -storetype PKCS12 -alias "$SIGN_KEY_ALIAS" \
    -storepass:env SIGN_KEYSTORE_PASSWORD 2>/dev/null | sed -n 's/^[[:space:]]*SHA256: //p' | sed -n 1p | plain_digest)" ||
    true
  [[ -n "$key" ]] || die "the keystore does not open with SIGN_KEYSTORE_PASSWORD, or holds no key $SIGN_KEY_ALIAS"
  [[ "$key" == "$expected" ]] ||
    die "the key's certificate is $key, not the committed $expected: the secrets are not the ngteams APK key"

  # until both outputs verify, any exit (a failed tool or verification too) deletes them
  # shellcheck disable=SC2064 # the paths are fixed now
  trap "rm -rf '${work:?}'; ((VERIFIED)) || rm -f $(printf '%q ' "$apk_out" "$apk_out.idsig" "$aab_out")" EXIT
  rm -f "$apk_out" "$apk_out.idsig" "$aab_out"
  "$ZIPALIGN" -P 16 -f 4 "$apk_in" "$work/aligned.apk"
  # no v4 (APK.idsig): only an incremental adb install uses it, and the self-update and the release take the APK only
  "$APKSIGNER" sign --ks "$work/keystore" --ks-type PKCS12 --ks-key-alias "$SIGN_KEY_ALIAS" \
    --ks-pass env:SIGN_KEYSTORE_PASSWORD --key-pass env:SIGN_KEY_PASSWORD --v4-signing-enabled false \
    --out "$apk_out" "$work/aligned.apk"
  "$JARSIGNER" -keystore "$work/keystore" -storetype PKCS12 -storepass:env SIGN_KEYSTORE_PASSWORD \
    -keypass:env SIGN_KEY_PASSWORD -sigalg SHA256withRSA -digestalg SHA-256 -signedjar "$aab_out" "$aab_in" \
    "$SIGN_KEY_ALIAS" >/dev/null
  rm -f "$work/keystore"

  local signed
  for signed in "$apk_out:apk" "$aab_out:aab"; do
    local file="${signed%:*}" kind="${signed##*:}" got
    if [[ "$kind" == apk ]]; then got="$(apk_certificate "$file")"; else got="$(aab_certificate "$file")"; fi
    if [[ "$got" != "$expected" ]]; then
      die "$(basename "$file") is signed by $got, not the committed $expected"
    fi
    echo "$(basename "$file"): signed and verified (certificate SHA-256 $got)"
  done
  VERIFIED=1
}

(($# >= 1)) || usage
command="$1"
shift
case "$command" in
  certificate)
    (($# == 0)) || usage
    committed
    ;;
  sign) sign "$@" ;;
  *) usage ;;
esac
