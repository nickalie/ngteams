#!/usr/bin/env bash
# The emulator e2e tests of the Android app (mobile/android, src/androidTest) on the team host:
#
# 1. Takes the host lock (flock on /tmp/ngteams-android-e2e.lock), so one run on the host at a time.
# 2. Builds the qa APK and its test APK (scripts/build-android.sh) and the harness
#    (crates/teams-mobile/examples/android_e2e_harness.rs), unless --no-build.
# 3. Needs 3 GB of available RAM, else it stops with a plain message.
# 4. Creates the AVD ngteams-phone in its own AVD home if it is absent. It boots it headless, with no audio, no
#    snapshot and its data wiped, on its own console port.
# 5. Starts the harness (two own servers behind TLS with a test certificate authority, one of them with no
#    administrator, the mock chat service, and a made-up Entra behind TLS for the Microsoft 365 sign-in, all with
#    made-up data on loopback) and maps its ports into the emulator with `adb reverse`.
#    Its control port is mapped too: through it, a test makes the made-up peer send a message or a picture, or type.
# 6. Installs the qa APKs and runs each test class in an instrumentation run of its own, in a fixed order
#    (each class goes on from the app data of the class before it).
# 7. On exit, also on a failure, an interrupt or the timeout, stops the harness, its port maps and the emulator that
#    it started. It never touches another AVD or emulator.
#
# The logs, the instrumentation output and the shots of the tests (qa-shots/) go to target/android-e2e/ (a screenshot
# and logcat too after a failure or the timeout, if the emulator runs).
#
# Usage: scripts/android-e2e.sh [--no-build] [--timeout SECONDS] [--class NAME]...
#   --no-build  use the APKs and the harness of the last build
#   --timeout   the limit of the whole run (default 1800)
#   --class     run only this class, in the fixed order (more than one is permitted); give it the classes whose app
#               data it needs too
#
# Environment: ANDROID_HOME (default ~/Android/Sdk); NGTEAMS_AVD_HOME (default ~/.local/share/ngteams-android/avd);
# NGTEAMS_E2E_PORT (the console port of the emulator, even, default 5580).
set -euo pipefail

usage() {
  echo "usage: scripts/android-e2e.sh [--no-build] [--timeout SECONDS] [--class NAME]..." >&2
  exit 2
}

BUILD=1
LIMIT=1800
ONLY=()
while (($#)); do
  case "$1" in
    --no-build)
      BUILD=0
      shift
      ;;
    --timeout)
      (($# >= 2)) && [[ "$2" =~ ^[1-9][0-9]*$ ]] || usage
      LIMIT="$2"
      shift 2
      ;;
    --class)
      (($# >= 2)) && [[ "$2" =~ ^[A-Za-z0-9]+$ ]] || usage
      ONLY+=("$2")
      shift 2
      ;;
    *) usage ;;
  esac
done

ROOT="$(cd "$(dirname "$0")/.." && pwd -P)"
cd "$ROOT"

export ANDROID_HOME="${ANDROID_HOME:-$HOME/Android/Sdk}"
export ANDROID_AVD_HOME="${NGTEAMS_AVD_HOME:-$HOME/.local/share/ngteams-android/avd}"
ADB="$ANDROID_HOME/platform-tools/adb"
EMULATOR="$ANDROID_HOME/emulator/emulator"
AVDMANAGER="$(find "$ANDROID_HOME/cmdline-tools" -path '*/bin/avdmanager' 2>/dev/null | sort -V | tail -n 1)"
AVD=ngteams-phone
IMAGE="system-images;android-36;google_apis;x86_64"
PORT="${NGTEAMS_E2E_PORT:-5580}"
SERIAL="emulator-$PORT"
NEED_KB=$((3 * 1024 * 1024))
TARGET="${CARGO_TARGET_DIR:-$ROOT/target}"
HARNESS="$TARGET/debug/examples/android_e2e_harness"
APKS="$ROOT/mobile/android/app/build/outputs/apk"
APP_APK="$APKS/github/qa/app-github-qa.apk"
TEST_APK="$APKS/androidTest/github/qa/app-github-qa-androidTest.apk"
APP_ID=com.nickalie.ngteams.qa
RUNNER="$APP_ID.test/androidx.test.runner.AndroidJUnitRunner"
# The order matters: each class goes on from the app data that the class before it left.
CLASSES=(FirstRunE2eTest SignInFormE2eTest RotationFirstE2eTest SignInErrorsE2eTest TwoAccountsE2eTest RelaunchE2eTest
  LaterSignInE2eTest RotationLaterE2eTest FirstAdminE2eTest NewPasswordE2eTest SignOutE2eTest LostKeyE2eTest
  ChatsE2eTest ChatScenariosE2eTest ChatsRestartE2eTest ChannelsE2eTest TeamsScenariosE2eTest TeamsRestartE2eTest
  ComposerE2eTest ComposerScenariosE2eTest ComposerToolsE2eTest ComposerDraftsE2eTest QueuedSendE2eTest
  QueuedSendRestartE2eTest MicrosoftSignInE2eTest MicrosoftSignInScenariosE2eTest MicrosoftSignInRestartE2eTest
  MicrosoftChatsFailedE2eTest HarnessReachE2eTest MicrosoftSignInCertificateE2eTest)
OUT="$TARGET/android-e2e"
RUN="$OUT/run"
if ((${#ONLY[@]})); then
  for name in "${ONLY[@]}"; do
    [[ " ${CLASSES[*]} " == *" $name "* ]] || { echo "android-e2e: no test class $name" >&2; exit 2; }
  done
  kept=()
  for class in "${CLASSES[@]}"; do
    [[ " ${ONLY[*]} " != *" $class "* ]] || kept+=("$class")
  done
  CLASSES=("${kept[@]}")
fi

fail() {
  echo "android-e2e: $*" >&2
  exit 1
}

[[ "$PORT" =~ ^[0-9]+$ ]] && ((PORT >= 5554 && PORT <= 5682 && PORT % 2 == 0)) ||
  fail "NGTEAMS_E2E_PORT must be an even port from 5554 to 5682"
for tool in "$ADB" "$EMULATOR" "$AVDMANAGER"; do
  [[ -x "$tool" ]] || fail "no $tool: install the Android SDK tools under $ANDROID_HOME"
done
[[ -d "$ANDROID_HOME/system-images/android-36/google_apis/x86_64" ]] ||
  fail "no system image $IMAGE: install it with sdkmanager \"$IMAGE\""
[[ -r /dev/kvm && -w /dev/kvm ]] || fail "the emulator needs read and write access to /dev/kvm"

mkdir -p "$ANDROID_AVD_HOME" "$OUT"
# The console port and the adb server are the same for each user and each AVD home, so the lock is too. It opens for
# read only, because the file of another user in /tmp does not open for write.
LOCK=/tmp/ngteams-android-e2e.lock
# a umask of 077 must not stop the other users before the clear message of flock
[[ -e "$LOCK" ]] || { : >>"$LOCK" && chmod a+r "$LOCK"; }
exec 9<"$LOCK"
flock -n 9 || fail "another run holds $LOCK: one e2e run on the host at a time"
rm -f "$OUT"/*.txt "$OUT"/failure.png "$OUT"/emulator.log "$OUT"/harness.log
rm -rf "${OUT:?}"/qa-shots

HARNESS_PID=""
EMULATOR_PID=""
WATCHDOG_PID=""
CHILD_PID=""
ADB_STARTED=0
STATUS=1

# The pids, other than this shell, whose stdout or stderr is the log of the emulator of this run: the emulator and the
# crashpad_handler that it starts in a session of its own.
log_holders() {
  local fd pid
  for fd in /proc/[0-9]*/fd/[12]; do
    [[ "$(readlink "$fd" 2>/dev/null)" == "$OUT/emulator.log" ]] || continue
    pid="${fd#/proc/}"
    pid="${pid%%/*}"
    ((pid != $$)) && echo "$pid"
  done | sort -u
}

# Runs a long command in the background and waits for it. A signal interrupts `wait` at once, but the shell runs a trap
# only after a command in the foreground ends. The command gets none of the private fds 7 to 9: a process that stays
# (a Gradle or adb daemon) must not keep the lock.
run() {
  local status=0
  "$@" 7>&- 8>&- 9>&- &
  CHILD_PID=$!
  wait "$CHILD_PID" || status=$?
  CHILD_PID=""
  return "$status"
}

# Waits up to $2 seconds for the process $1 to end.
wait_gone() {
  local deadline=$((SECONDS + $2))
  while kill -0 "$1" 2>/dev/null && ((SECONDS < deadline)); do sleep 1; done
  ! kill -0 "$1" 2>/dev/null
}

# The state of the device after a failure or the timeout, while the emulator runs. Not after an interrupt: the user
# wants the run to stop.
keep_failure_state() {
  ((STATUS != 0 && STATUS != 130)) && [[ -n "$EMULATOR_PID" ]] && kill -0 "$EMULATOR_PID" 2>/dev/null || return 0
  timeout 30 "$ADB" -s "$SERIAL" exec-out screencap -p >"$OUT/failure.png" 2>/dev/null
  timeout 60 "$ADB" -s "$SERIAL" logcat -d >"$OUT/logcat.txt" 2>/dev/null
  [[ -s "$OUT/failure.png" ]] || rm -f "$OUT/failure.png"
  [[ -s "$OUT/logcat.txt" ]] || rm -f "$OUT/logcat.txt"
}

cleanup() {
  set +e
  # a trap runs with the redirections of the command that it interrupts
  exec >&7 2>&8
  # a second interrupt must not stop the cleanup
  trap - EXIT
  trap '' INT TERM
  if [[ -n "$WATCHDOG_PID" ]]; then
    pkill -P "$WATCHDOG_PID" 2>/dev/null
    kill "$WATCHDOG_PID" 2>/dev/null
  fi
  if [[ -n "$CHILD_PID" ]] && kill -0 "$CHILD_PID" 2>/dev/null; then
    kill -TERM "$CHILD_PID" 2>/dev/null
    # `timeout` leads a process group of its own: KILL its group, so that no child of the command stays
    wait_gone "$CHILD_PID" 30 || kill -KILL -- "-$CHILD_PID" 2>/dev/null || kill -KILL "$CHILD_PID" 2>/dev/null
    wait "$CHILD_PID" 2>/dev/null
  fi
  keep_failure_state
  if [[ -n "$HARNESS_PID" ]]; then
    touch "$RUN/stop"
    wait_gone "$HARNESS_PID" 20 || kill -KILL "$HARNESS_PID" 2>/dev/null
    wait "$HARNESS_PID" 2>/dev/null
  fi
  if [[ -n "$EMULATOR_PID" ]]; then
    timeout 10 "$ADB" -s "$SERIAL" reverse --remove-all >/dev/null 2>&1
    timeout 20 "$ADB" -s "$SERIAL" emu kill >/dev/null 2>&1
    wait_gone "$EMULATOR_PID" 60 || kill -KILL "$EMULATOR_PID" 2>/dev/null
    wait "$EMULATOR_PID" 2>/dev/null
    local left
    left="$(log_holders)"
    # shellcheck disable=SC2086 # one pid for each word
    [[ -z "$left" ]] || kill -KILL $left 2>/dev/null
  fi
  # an adb server that this run started stops, unless another device uses it now
  if ((ADB_STARTED)) && [[ -z "$(timeout 10 "$ADB" devices | sed -n '2,$p' | grep -v "^$SERIAL" | grep .)" ]]; then
    timeout 10 "$ADB" kill-server >/dev/null 2>&1
  fi
  [[ ! -d "$RUN/tmp" ]] || rm -rf "${RUN:?}/tmp"
  if ((STATUS == 0)); then
    echo "android-e2e: pass (${SECONDS} s)"
  else
    echo "android-e2e: FAIL (${SECONDS} s): read $OUT" >&2
  fi
  exit "$STATUS"
}
exec 7>&1 8>&2
trap cleanup EXIT
trap 'STATUS=130; exit 130' INT
trap 'STATUS=143; exit 143' TERM

# The limit of the whole run: TERM starts the cleanup at once, because each long command runs through `run`. The
# cleanup stops the command of `run`. Its stderr is closed, so the shell prints no "Terminated" when the cleanup stops
# its sleep.
(
  sleep "$LIMIT"
  echo "android-e2e: the run took more than $LIMIT s" >&8
  kill -TERM $$
) 2>/dev/null 7>&- 9>&- &
WATCHDOG_PID=$!

if ((BUILD)); then
  echo "android-e2e: build the qa APKs and the harness"
  export CARGO_INCREMENTAL="${CARGO_INCREMENTAL:-0}" CARGO_BUILD_JOBS="${CARGO_BUILD_JOBS:-2}"
  export CARGO_PROFILE_DEV_DEBUG="${CARGO_PROFILE_DEV_DEBUG:-line-tables-only}"
  run timeout 3600 nice cargo build -p teams-mobile --example android_e2e_harness >"$OUT/build-harness.log" 2>&1 ||
    fail "the harness build failed: read $OUT/build-harness.log"
  run timeout 3600 nice scripts/build-android.sh --no-daemon --max-workers=2 \
    :app:assembleGithubQa :app:assembleGithubQaAndroidTest >"$OUT/build-apk.log" 2>&1 ||
    fail "the APK build failed: read $OUT/build-apk.log"
fi
for file in "$HARNESS" "$APP_APK" "$TEST_APK"; do
  [[ -f "$file" ]] || fail "no $file: run without --no-build"
done

available_kb="$(awk '/^MemAvailable:/ { print $2 }' /proc/meminfo)"
((available_kb >= NEED_KB)) ||
  fail "the emulator needs 3 GB of available RAM, but only $((available_kb / 1024)) MB are available; stop other work and run again"

if timeout 10 "$ADB" start-server 2>&1 7>&- 8>&- 9>&- | grep -q "daemon started"; then ADB_STARTED=1; fi
if timeout 10 "$ADB" devices | grep -q "^$SERIAL\b"; then
  name="$(timeout 10 "$ADB" -s "$SERIAL" emu avd name 2>/dev/null | head -n 1 | tr -d '\r')"
  [[ "$name" == "$AVD" ]] || fail "port $PORT is in use by the emulator of AVD '$name': set NGTEAMS_E2E_PORT"
  # the lock is ours, so this emulator is one that an earlier run left (a killed run): stop it
  echo "android-e2e: stop the $AVD emulator that an earlier run left on $SERIAL"
  timeout 20 "$ADB" -s "$SERIAL" emu kill >/dev/null 2>&1 || true
  sleep 5
fi
if ss -ltnH "( sport = :$PORT or sport = :$((PORT + 1)) )" | grep -q .; then
  fail "the ports $PORT and $((PORT + 1)) must be free for the emulator console and adb: set NGTEAMS_E2E_PORT"
fi

if [[ ! -f "$ANDROID_AVD_HOME/$AVD.ini" ]]; then
  echo "android-e2e: create the AVD $AVD in $ANDROID_AVD_HOME"
  # a job in the background reads /dev/null, so the answer "no" goes through a pipe in the job
  run timeout 120 sh -c 'echo no | "$@"' sh "$AVDMANAGER" create avd -n "$AVD" -k "$IMAGE" -d pixel_6 \
    -p "$ANDROID_AVD_HOME/$AVD.avd" >"$OUT/avdmanager.log" 2>&1 || fail "avdmanager failed: read $OUT/avdmanager.log"
  cat >>"$ANDROID_AVD_HOME/$AVD.avd/config.ini" <<'EOF'
hw.ramSize=2048
hw.cpu.ncore=2
disk.dataPartition.size=2G
hw.audioInput=no
hw.audioOutput=no
hw.keyboard=yes
EOF
fi

[[ ! -d "$RUN" ]] || rm -rf "${RUN:?}"
mkdir -p "$RUN/tmp"

echo "android-e2e: start the harness"
TMPDIR="$RUN/tmp" "$HARNESS" "$RUN/ready" "$RUN/stop" >"$OUT/harness.log" 2>&1 7>&- 8>&- 9>&- &
HARNESS_PID=$!

echo "android-e2e: boot $AVD on $SERIAL"
"$EMULATOR" -avd "$AVD" -port "$PORT" -no-window -no-audio -no-boot-anim -no-snapshot -wipe-data \
  -memory 2048 -cores 2 -gpu swiftshader_indirect -no-metrics >"$OUT/emulator.log" 2>&1 7>&- 8>&- 9>&- &
EMULATOR_PID=$!

deadline=$((SECONDS + 120))
until [[ -f "$RUN/ready" ]]; do
  kill -0 "$HARNESS_PID" 2>/dev/null || fail "the harness stopped: read $OUT/harness.log"
  ((SECONDS < deadline)) || fail "the harness was not ready after 120 s: read $OUT/harness.log"
  sleep 1
done
ready() { sed -n "s/^$1=//p" "$RUN/ready"; }
OWN_ORIGIN="$(ready own_origin)"
MOCK_ORIGIN="$(ready mock_origin)"
TROUTER_ORIGIN="$(ready trouter_origin)"
CA_PEM="$(base64 -w0 "$(ready ca_file)")"
NEW_ORIGIN="$(ready new_origin)"
NEW_CA_PEM="$(base64 -w0 "$(ready new_ca_file)")"
ENTRA_ORIGIN="$(ready entra_origin)"
ENTRA_CA_PEM="$(base64 -w0 "$(ready entra_ca_file)")"

boot_start=$SECONDS
deadline=$((SECONDS + 420))
until [[ "$(timeout 10 "$ADB" -s "$SERIAL" shell getprop sys.boot_completed 2>/dev/null | tr -d '\r')" == 1 ]]; do
  kill -0 "$EMULATOR_PID" 2>/dev/null || fail "the emulator stopped: read $OUT/emulator.log"
  ((SECONDS < deadline)) || fail "$AVD did not boot in 420 s: read $OUT/emulator.log"
  sleep 3
done
echo "android-e2e: booted in $((SECONDS - boot_start)) s"

device() { run timeout 120 "$ADB" -s "$SERIAL" "$@"; }
for scale in window_animation_scale transition_animation_scale animator_duration_scale; do
  device shell settings put global "$scale" 0
done
device shell svc power stayon true
# a system ANR dialog of a loaded host takes the focus, and so the back key of the tests
device shell settings put global hide_error_dialogs 1
device shell wm dismiss-keyguard || true

for origin in "$OWN_ORIGIN" "$NEW_ORIGIN" "$MOCK_ORIGIN" "$TROUTER_ORIGIN" "control:$(ready control_port)" \
  "$ENTRA_ORIGIN" "decoy:$(ready entra_decoy_port)"; do
  port="${origin##*:}"
  device reverse "tcp:$port" "tcp:$port" >/dev/null
done

device install -r -t "$APP_APK" >"$OUT/install.txt"
device install -r -t "$TEST_APK" >>"$OUT/install.txt"

failed=0
for class in "${CLASSES[@]}"; do
  echo "android-e2e: run $class"
  run timeout 300 "$ADB" -s "$SERIAL" shell am instrument -w -r \
    -e class "com.nickalie.ngteams.e2e.$class" \
    -e ownOrigin "$OWN_ORIGIN" -e mockOrigin "$MOCK_ORIGIN" -e caPem "$CA_PEM" \
    -e newOrigin "$NEW_ORIGIN" -e newCaPem "$NEW_CA_PEM" -e setupCode "$(ready setup_code)" \
    -e user "$(ready user)" -e peer "$(ready peer)" -e changeUser "$(ready change_user)" \
    -e passwordBase64 "$(ready password | tr -d "\n" | base64 -w0)" \
    -e historyTopicBase64 "$(ready history_topic | tr -d "\n" | base64 -w0)" -e controlPort "$(ready control_port)" \
    -e entraOrigin "$ENTRA_ORIGIN" -e entraCaPem "$ENTRA_CA_PEM" -e entraDecoyPort "$(ready entra_decoy_port)" \
    -e msUser "$(ready ms_user)" \
    "$RUNNER" >"$OUT/$class.txt" 2>&1 || true
  device pull "/sdcard/Android/data/$APP_ID/files/qa-shots" "$OUT/" >/dev/null 2>&1 || true
  # am instrument exits 0 also when a test fails: its output says how the run ended
  if grep -q "^INSTRUMENTATION_CODE: -1" "$OUT/$class.txt" && grep -q "^OK (" "$OUT/$class.txt" &&
    ! grep -q "FAILURES!!!\|INSTRUMENTATION_FAILED\|Process crashed" "$OUT/$class.txt"; then
    echo "android-e2e: $class pass"
  else
    echo "android-e2e: $class FAIL: read $OUT/$class.txt" >&2
    failed=1
    break
  fi
done
((!failed)) || exit 1
STATUS=0
