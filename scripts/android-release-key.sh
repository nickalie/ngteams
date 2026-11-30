#!/usr/bin/env bash
# Make the ngteams APK signing key, for the user to run one time (docs/ci.md, "Android signing").
#
#   scripts/android-release-key.sh OUT_DIR
#
# It makes OUT_DIR (it must not exist, and must be outside this repository) with:
#   ngteams-apk.p12     the PKCS12 keystore: RSA 4096, alias ngteams, valid 36500 days
#   keystore-password   its random password (PKCS12 has one password for the store and the key)
# Then it prints the certificate SHA-256 to commit in packaging/android/apk-certificate.sha256, and the `gh` commands
# that make the GitHub environment `release` and set its secrets and variable. It runs none of these commands. No
# password goes to the terminal or a command line: the commands read the files.
set -euo pipefail

REPO=nickalie/ngteams
ALIAS=ngteams

die() {
  echo "android-release-key.sh: $*" >&2
  exit 1
}

(($# == 1)) || die "usage: scripts/android-release-key.sh OUT_DIR"
ROOT="$(cd "$(dirname "$0")/.." && pwd -P)"
[[ ! -e "$1" ]] || die "$1 exists: give a new directory, so that no key is overwritten"
command -v keytool >/dev/null || die "no keytool (install a JDK)"
command -v openssl >/dev/null || die "no openssl"

# physical paths, so that a symlink into the repository is refused too
parent="$(cd "$(dirname "$1")" && pwd -P)" || die "the parent of $1 does not exist"
OUT="$parent/$(basename "$1")"
[[ "$OUT/" != "$ROOT/"* ]] || die "$OUT is inside the repository: keep the key outside it"

(umask 077 && mkdir "$OUT")
KEYSTORE="$OUT/ngteams-apk.p12"
PASSWORD_FILE="$OUT/keystore-password"
(umask 077 && openssl rand -base64 33 | tr -d '\n' >"$PASSWORD_FILE")

KEY_PASSWORD="$(cat "$PASSWORD_FILE")"
export KEY_PASSWORD
keytool -genkeypair -storetype PKCS12 -keystore "$KEYSTORE" -alias "$ALIAS" -keyalg RSA -keysize 4096 \
  -validity 36500 -dname "CN=ngteams" -storepass:env KEY_PASSWORD -keypass:env KEY_PASSWORD >/dev/null 2>&1 ||
  die "keytool could not make the key"
chmod 600 "$KEYSTORE"
digest="$(keytool -list -v -storetype PKCS12 -keystore "$KEYSTORE" -alias "$ALIAS" -storepass:env KEY_PASSWORD |
  sed -n 's/^[[:space:]]*SHA256: //p' | sed -n 1p | tr -d ':[:space:]' | tr '[:upper:]' '[:lower:]')"
unset KEY_PASSWORD
[[ "$digest" =~ ^[0-9a-f]{64}$ ]] || die "could not read the certificate SHA-256 of $KEYSTORE"

cat <<EOF
The key is in $OUT (keystore and password, both mode 0600).

1. Back up $OUT before you continue (docs/ci.md, "Android signing"). A lost key cannot sign updates of the app.

2. Make the GitHub environment "release", for main only:

   gh api -X PUT repos/$REPO/environments/release --input - <<<'{"deployment_branch_policy":{"protected_branches":false,"custom_branch_policies":true}}'
   gh api -X POST repos/$REPO/environments/release/deployment-branch-policies -f name=main -f type=branch

3. Set the secrets and the variable of the environment:

   base64 -w0 '$KEYSTORE' | gh secret set ANDROID_APK_KEYSTORE --repo $REPO --env release
   gh secret set ANDROID_APK_KEYSTORE_PASSWORD --repo $REPO --env release < '$PASSWORD_FILE'
   gh secret set ANDROID_APK_KEY_PASSWORD --repo $REPO --env release < '$PASSWORD_FILE'
   gh variable set ANDROID_APK_KEY_ALIAS --repo $REPO --env release --body $ALIAS

4. Commit this line in packaging/android/apk-certificate.sha256 in place of "no-key-yet":

   $digest
EOF
