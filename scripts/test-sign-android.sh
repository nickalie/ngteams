#!/usr/bin/env bash
# The dry run of the Android release signing (scripts/sign-android.sh) with throwaway keys. No real key is used.
#
#   scripts/test-sign-android.sh UNSIGNED_APK UNSIGNED_AAB
#
# 1. A throwaway key signs the APK and the bundle against its own certificate file. `apksigner verify --print-certs`
#    must show that certificate, and the signed APK must pass scripts/check-android-apk.sh.
# 2. A second throwaway key is refused before it signs, and no output is left.
# 3. The placeholder certificate file and a file in another form are refused.
# 4. A run that fails after the APK is signed (a jarsigner that fails) deletes the outputs that did not verify,
#    also an earlier v4 signature (APK.idsig). A run that passes leaves no v4 signature.
# The keys, their passwords and all outputs are in a private temporary directory, removed on exit.
set -euo pipefail

(($# == 2)) || {
  echo "usage: scripts/test-sign-android.sh UNSIGNED_APK UNSIGNED_AAB" >&2
  exit 2
}
ROOT="$(cd "$(dirname "$0")/.." && pwd)"
APK="$1"
AAB="$2"
SIGN="$ROOT/scripts/sign-android.sh"
SDK="${ANDROID_HOME:-$HOME/Android/Sdk}"
APKSIGNER="$(find "$SDK/build-tools" -mindepth 2 -maxdepth 2 -name apksigner 2>/dev/null | sort -V | tail -n 1)"
[[ -x "$APKSIGNER" ]] || {
  echo "no apksigner under $SDK/build-tools" >&2
  exit 2
}

WORK="$(umask 077 && mktemp -d)"
trap 'rm -rf "${WORK:?}"' EXIT

fail() {
  echo "FAIL: $*" >&2
  exit 1
}

# a throwaway key in $WORK/<name>.p12; prints its certificate SHA-256
throwaway_key() {
  local name="$1"
  keytool -genkeypair -storetype PKCS12 -keystore "$WORK/$name.p12" -alias throwaway -keyalg RSA -keysize 2048 \
    -validity 1 -dname "CN=ngteams throwaway $name" -storepass:env SIGN_KEYSTORE_PASSWORD \
    -keypass:env SIGN_KEY_PASSWORD >/dev/null 2>&1
  keytool -list -v -storetype PKCS12 -keystore "$WORK/$name.p12" -alias throwaway \
    -storepass:env SIGN_KEYSTORE_PASSWORD | sed -n 's/^[[:space:]]*SHA256: //p' | sed -n 1p |
    tr -d ':[:space:]' | tr '[:upper:]' '[:lower:]'
}

SIGN_KEYSTORE_PASSWORD="$(openssl rand -hex 24)"
SIGN_KEY_PASSWORD="$SIGN_KEYSTORE_PASSWORD"
SIGN_KEY_ALIAS=throwaway
export SIGN_KEYSTORE_PASSWORD SIGN_KEY_PASSWORD SIGN_KEY_ALIAS

right="$(throwaway_key right)"
wrong="$(throwaway_key wrong)"
[[ "$right" =~ ^[0-9a-f]{64}$ && "$wrong" =~ ^[0-9a-f]{64}$ ]] || fail "could not make the throwaway keys"
printf '# a throwaway certificate of the dry run\n%s\n' "$right" >"$WORK/right.sha256"
printf '# the placeholder\nno-key-yet\n' >"$WORK/placeholder.sha256"
printf 'not-a-digest\n' >"$WORK/malformed.sha256"

echo "1. sign with the key of the committed certificate"
SIGN_KEYSTORE="$(base64 -w0 "$WORK/right.p12")" APK_CERTIFICATE_FILE="$WORK/right.sha256" \
  "$SIGN" sign "$APK" "$WORK/signed.apk" "$AAB" "$WORK/signed.aab"
printed="$("$APKSIGNER" verify --print-certs "$WORK/signed.apk" |
  sed -En 's/^(Signer #[0-9]+|V[0-9.]+ Signer( #[0-9]+)?):? certificate SHA-256 digest: //p' | sort -u)"
[[ "$printed" == "$right" ]] || fail "apksigner shows $printed, not the throwaway certificate $right"
echo "   apksigner verify --print-certs: $printed"
[[ ! -e "$WORK/signed.apk.idsig" ]] || fail "the signing left a v4 signature (signed.apk.idsig)"
"$ROOT/scripts/check-android-apk.sh" "$WORK/signed.apk" >/dev/null || fail "the signed APK fails scripts/check-android-apk.sh"
echo "   the signed APK passes scripts/check-android-apk.sh (16 KB pages, size)"

echo "2. refuse a key whose certificate is not the committed one"
rm -f "$WORK/signed.apk" "$WORK/signed.aab"
if SIGN_KEYSTORE="$(base64 -w0 "$WORK/wrong.p12")" APK_CERTIFICATE_FILE="$WORK/right.sha256" \
  "$SIGN" sign "$APK" "$WORK/signed.apk" "$AAB" "$WORK/signed.aab" 2>"$WORK/wrong.err"; then
  fail "the wrong key signed"
fi
grep -q "the key's certificate is $wrong, not the committed $right" "$WORK/wrong.err" ||
  fail "the refusal is not the check before the signing"
[[ ! -e "$WORK/signed.apk" && ! -e "$WORK/signed.aab" ]] || fail "the refused key left an output"
echo "   refused: $(cat "$WORK/wrong.err")"

echo "3. refuse the placeholder and a malformed certificate file"
[[ -z "$(APK_CERTIFICATE_FILE="$WORK/placeholder.sha256" "$SIGN" certificate)" ]] ||
  fail "the placeholder reads as a certificate"
if SIGN_KEYSTORE="$(base64 -w0 "$WORK/right.p12")" APK_CERTIFICATE_FILE="$WORK/placeholder.sha256" \
  "$SIGN" sign "$APK" "$WORK/signed.apk" "$AAB" "$WORK/signed.aab" 2>/dev/null; then
  fail "the placeholder signed"
fi
if APK_CERTIFICATE_FILE="$WORK/malformed.sha256" "$SIGN" certificate 2>/dev/null; then
  fail "a malformed certificate file passed"
fi
[[ ! -e "$WORK/signed.apk" ]] || fail "the placeholder left an output"

echo "4. delete the outputs when a step after the signing fails"
# a jarsigner that fails once apksigner has written the signed APK
mkdir "$WORK/jdk" "$WORK/jdk/bin"
ln -s "$(command -v keytool)" "$WORK/jdk/bin/keytool"
cat >"$WORK/jdk/bin/jarsigner" <<SHIM
#!/usr/bin/env bash
[[ -s "$WORK/signed.apk" ]] && touch "$WORK/apk-was-written"
echo partial >"$WORK/signed.aab"
exit 1
SHIM
chmod +x "$WORK/jdk/bin/jarsigner"
echo stale >"$WORK/signed.apk.idsig"
if JAVA_HOME="$WORK/jdk" SIGN_KEYSTORE="$(base64 -w0 "$WORK/right.p12")" APK_CERTIFICATE_FILE="$WORK/right.sha256" \
  "$SIGN" sign "$APK" "$WORK/signed.apk" "$AAB" "$WORK/signed.aab" 2>/dev/null; then
  fail "a failed jarsigner signed"
fi
[[ -e "$WORK/apk-was-written" ]] || fail "the run stopped before apksigner wrote the APK"
[[ ! -e "$WORK/signed.apk" && ! -e "$WORK/signed.apk.idsig" && ! -e "$WORK/signed.aab" ]] ||
  fail "a failure after the signing left an output"
echo "   the signed APK was written, then deleted with the failure"

echo "the dry run passed; the throwaway keys are deleted on exit"
