#!/usr/bin/env bash
# The CPU cost of the own camera with background blur, in a group video call of 9 on the own server, per thread.
#
# Usage:
#   scripts/bench-camera-call.sh [--clients <2-9>] [--warmup <seconds>] [--window <seconds>] [--timeout <seconds>]
#                                [--min-free-mib <MiB>] [--keep]
#
# The run reaches only an own server on loopback and its synthetic users: scripts/run-lab.sh starts that server for
# the srv-cam1 ... srv-cam9 aliases, in a temporary state, data and config home, with a coturn in podman
# (docker.io/coturn/coturn:4.19, host network, loopback only) as its relay. No Microsoft account takes part.
#
#   1. builds the optimized lab build (NGTEAMS_LAB_RELEASE=1: ngteams, ui-sandbox-run, ngteams-server, ngteamsctl),
#      before the run's deadline starts;
#   2. starts srv-cam1, the measured client, with a 1280x720 MJPEG camera at 30 frames a second and
#      video_effect = "blur", then srv-cam2 ... with the sandbox's default camera (I420 640x360, 15 frames a second),
#      each in a UI sandbox of its own; a client starts only while MemAvailable stays above --min-free-mib (1500);
#   3. srv-cam1 makes a group chat of all and calls it; the others answer; every camera goes on;
#   4. after --warmup seconds (60), samples /proc/<pid>/task/*/stat of srv-cam1's app over --window seconds (30) and
#      prints the CPU of each thread group (100% = one core), the host's load, and the GPU of the segmentation;
#   5. stops every client, the server and coturn, also on a failure or at --timeout (1800); --keep keeps the
#      temporary homes (logs, the call window's screenshot) instead of deleting them.
#
# The results also go to <temporary dir>/result.txt (printed at the end; kept with --keep).
set -euo pipefail

root="$(cd "$(dirname "$0")/.." && pwd -P)"
lab="$root/scripts/run-lab.sh"
clients=9
warmup=60
window=30
deadline=1800
min_free=1500
keep=no
options=("$@")

die() {
    echo "bench-camera-call: $*" >&2
    exit 1
}

usage() { awk 'NR > 1 && /^#/ { sub(/^# ?/, ""); print; next } NR > 1 { exit }' "$0"; }

number() { [[ "$2" =~ ^[1-9][0-9]*$ ]] || die "$1 needs a positive whole number"; }

while (($#)); do
    case "$1" in
    -h | --help) usage; exit 0 ;;
    --keep) keep=yes; shift; continue ;;
    --clients | --warmup | --window | --timeout | --min-free-mib) [[ $# -ge 2 ]] || die "$1 needs a value" ;;
    *) die "unknown option $1 (see --help)" ;;
    esac
    number "$1" "$2"
    case "$1" in
    --clients) clients="$2" ;;
    --warmup) warmup="$2" ;;
    --window) window="$2" ;;
    --timeout) deadline="$2" ;;
    --min-free-mib) min_free="$2" ;;
    esac
    shift 2
done
((clients >= 2 && clients <= 9)) || die "--clients is 2 to 9"

# the build first, outside the run's deadline; then the whole run under it, TERM running the cleanup below
if [[ -z "${NGCAM_UNDER_TIMEOUT:-}" ]]; then
    NGTEAMS_LAB_RELEASE=1 "$lab" --build-only --server || die "the lab build failed"
    exec timeout --foreground --kill-after=180 "$deadline" env NGCAM_UNDER_TIMEOUT=1 "$0" "${options[@]}"
fi

command -v podman >/dev/null || die "podman is needed for the coturn relay"
unset NGTEAMS_LAB_SERVER NGTEAMS_LAB_SERVER_CA NGTEAMS_LAB_SERVER_CONFIG NGTEAMS_LAB_SERVER_PORT
export NGTEAMS_LAB_RELEASE=1
# podman keeps its image store in the user's own data and config homes, not in the temporary ones: so the image is
# pulled once, and the temporary homes hold no container files
host_data="${XDG_DATA_HOME:-$HOME/.local/share}" host_config="${XDG_CONFIG_HOME:-$HOME/.config}"
podman=(env XDG_DATA_HOME="$host_data" XDG_CONFIG_HOME="$host_config" podman)
# a short path: the sandboxes' sockets live under it
work="$(mktemp -d /tmp/ngcam.XXXXXX)"
export XDG_STATE_HOME="$work/state" XDG_DATA_HOME="$work/data" XDG_CONFIG_HOME="$work/config"
install -d -m 0700 "$XDG_STATE_HOME" "$XDG_DATA_HOME" "$XDG_CONFIG_HOME"
ctl="$root/target/lab/release/ngteamsctl"
teams="$root/target/lab/release/ngteams"
result="$work/result.txt"
coturn="ngcam-coturn-$$"
started=()
answers=()
coturn_up=no
child=

# the child that `waited` runs: TERM to its timeout, which sends it on (a start then stops its own holder)
stop_child() {
    [[ -n "$child" ]] || return 0
    kill -TERM "$child" 2>/dev/null || true
    for _ in {1..300}; do
        kill -0 "$child" 2>/dev/null || break
        sleep 0.1
    done
    if kill -0 "$child" 2>/dev/null; then
        echo "bench-camera-call: a child ($child) didn't stop in 30 s" >&2
    else
        wait "$child" 2>/dev/null || true
    fi
    child=
}

cleanup() {
    local status=$? alias pid stops=()
    trap - EXIT INT TERM
    stop_child
    if ((${#answers[@]})); then
        kill -TERM "${answers[@]}" 2>/dev/null || true
        wait "${answers[@]}" 2>/dev/null || true
    fi
    # coturn and the clients together, so the KILL after --timeout finds little left to stop
    if [[ "$coturn_up" == yes ]]; then
        timeout 60 "${podman[@]}" stop -t 5 "$coturn" >/dev/null 2>&1 &
        stops+=($!)
    fi
    for alias in "${started[@]}"; do
        timeout 90 "$lab" "$alias" --stop >/dev/null 2>&1 || echo "bench-camera-call: $alias didn't stop" >&2 &
        stops+=($!)
    done
    ((${#stops[@]} == 0)) || wait "${stops[@]}" || true
    # a server whose first alias never started stays up: stop it too
    if [[ -f "$XDG_STATE_HOME/ngteams-lab/.srv-server/server.pid" ]]; then
        read -r pid <"$XDG_STATE_HOME/ngteams-lab/.srv-server/server.pid" || pid=
        if [[ "$pid" =~ ^[1-9][0-9]*$ ]] && [[ "$(readlink "/proc/$pid/exe" 2>/dev/null)" == */ngteams-server ]]; then
            kill -TERM "$pid" 2>/dev/null || true
        fi
    fi
    if [[ -s "$result" ]]; then
        cat "$result"
    fi
    if [[ "$keep" == yes ]]; then
        echo "kept: $work"
    else
        # a file that podman's user namespace owns can be deleted only in that namespace
        rm -rf -- "${work:?}" 2>/dev/null || timeout 120 "${podman[@]}" unshare rm -rf -- "${work:?}" ||
            echo "bench-camera-call: $work was not fully deleted" >&2
    fi
    exit "$status"
}
trap cleanup EXIT
trap 'exit 143' TERM
trap 'exit 130' INT

# a child in the background, so a TERM is taken at once and not after the child ends; cleanup stops it
waited() {
    local status=0
    "$@" 0<&0 &
    child=$!
    wait "$child" || status=$?
    child=
    return "$status"
}

say() { echo "bench-camera-call: $*"; }

free_mib() { awk '/^MemAvailable:/ { print int($2 / 1024) }' /proc/meminfo; }

free_udp_port() {
    local port
    for _ in {1..50}; do
        port=$((20000 + RANDOM % 20000))
        if [[ -z "$(ss -Hlun "sport = :$port" 2>/dev/null)" ]]; then
            echo "$port"
            return
        fi
    done
    die "no free UDP port for coturn"
}

# the relay: loopback only, its peers on loopback (the media node) allowed, a secret of this run
start_coturn() {
    local port secret cli
    port="$(free_udp_port)"
    secret="$(head -c 18 /dev/urandom | base64 | tr '+/' '-_')"
    cli="$(head -c 18 /dev/urandom | base64 | tr '+/' '-_')"
    say "starting coturn on 127.0.0.1:$port (podman)"
    # before the start: a TERM during it still stops the container by its name
    coturn_up=yes
    waited timeout 600 "${podman[@]}" run -d --rm --name "$coturn" --network host docker.io/coturn/coturn:4.19 -n \
        --listening-ip=127.0.0.1 --listening-port="$port" --relay-ip=127.0.0.1 --use-auth-secret \
        --static-auth-secret="$secret" --realm=rtcmedia --allow-loopback-peers --cli-password="$cli" \
        --no-tls >/dev/null || die "coturn didn't start"
    export NGTEAMS_LAB_SERVER_TURN="127.0.0.1:$port" NGTEAMS_LAB_SERVER_TURN_SECRET="$secret"
}

# the server on a fixed port: the account ids (origin/upn) stay the same, so each run's tokens replace the last
# run's items in the ngteams-lab keyring and don't pile up
server_port() {
    local port=47731
    if [[ -n "$(ss -Htln "sport = :$port" 2>/dev/null)" ]]; then
        say "port $port is in use: the server takes another, and the lab keyring keeps this run's tokens"
        return
    fi
    export NGTEAMS_LAB_SERVER_PORT="$port"
}

# the measured client's settings before its first start: the camera's background blurred
blur_settings() {
    local dir="$XDG_DATA_HOME/ngteams-lab/srv-cam1"
    install -d -m 0700 "$dir"
    printf 'video_effect = "blur"\n' >"$dir/settings.toml"
}

start_clients() {
    local index alias free args
    for ((index = 1; index <= clients; index++)); do
        alias="srv-cam$index"
        free="$(free_mib)"
        if ((free < min_free)); then
            say "MemAvailable is $free MiB (< $min_free): no more clients, the call has $((index - 1))"
            break
        fi
        args=(--pipewire --host-egl --timeout "$deadline")
        [[ "$index" != 1 ]] || args=(--camera 1280x720@30/mjpeg --host-egl --timeout "$deadline")
        started+=("$alias")
        waited timeout 2400 "$lab" "$alias" "${args[@]}" >"$work/start-$alias.log" 2>&1 ||
            die "$alias didn't start: $(tail -5 "$work/start-$alias.log")"
        say "started $alias (MemAvailable $(free_mib) MiB)"
    done
    ((${#started[@]} >= 2)) || die "fewer than two clients: no call"
}

# ngteamsctl bounds its own wait for each answer; this outer limit is past the longest (new-chat --wait)
lab_ctl() {
    local alias="$1"
    shift
    waited timeout 600 "$ctl" --lab "$alias" "$@"
}

# a write once: sent again only while no app answers on the socket (exit 2), or while the error has `again`
once() {
    local tries="$1" again="$2" out status
    shift 2
    for ((try = 0; try < tries; try++)); do
        status=0
        # to a file, not $(...): ctl stays a `waited` child of this shell, so a TERM is taken at once
        lab_ctl "$@" >"$work/once.out" 2>&1 || status=$?
        out="$(<"$work/once.out")"
        cat "$work/once.out" >>"$work/ctl-$1.log"
        ((status != 0)) || return 0
        ((status == 2)) || [[ -n "$again" && "$out" == *"$again"* ]] || return 1
        sleep 1
    done
    return 1
}

# a client's ctl command again until it answers, for at most `tries` tries
retry() {
    local tries="$1"
    shift
    for ((try = 0; try < tries; try++)); do
        lab_ctl "$@" >>"$work/ctl-$1.log" 2>&1 && return 0
        sleep 1
    done
    return 1
}

# in the message itself: without --keep, cleanup deletes the log
ctl_failed() { die "$2: $(tail -n 5 "$work/ctl-$1.log")"; }

# in a subshell of its own, which stops its ctl child on a TERM from cleanup
answer() {
    trap 'stop_child; exit 143' TERM
    retry 60 "$1" answer
}

# all clients in one pass, for longer than the 123 s after which a client tries a failed registration again
wait_for_calling() {
    local alias last missing try
    for ((try = 0; try < 150; try++)); do
        missing=
        for alias in "${started[@]}"; do
            # a registration counts only on the socket that made it: each new socket registers again
            last="$(grep -E 'calling (registration: |socket (connected|down|stopped))' \
                "$XDG_DATA_HOME/ngteams-lab/$alias/logs/teams-app.log" 2>/dev/null | tail -n 1)" || true
            [[ "$last" == *"calling registration: Registered" ]] || missing+="; $alias: ${last:-nothing in its log}"
        done
        [[ -n "$missing" ]] || return 0
        sleep 1
    done
    die "not registered for calls: ${missing#; }"
}

make_call() {
    local people=() alias index
    for alias in "${started[@]:1}"; do people+=("$alias@srv.lab.test"); done
    # a 1:1 chat takes no topic: its title is the other user's name, as scripts/run-lab.sh gives it
    local topic="Camera bench" topic_args=(--topic "Camera bench")
    if ((${#people[@]} == 1)); then
        topic="Srv CAM2"
        topic_args=()
    fi
    once 120 "" srv-cam1 new-chat "${people[@]}" "${topic_args[@]}" --wait || ctl_failed srv-cam1 "no chat"
    # last before the call: the server rings only the calling endpoints that are connected and registered then
    wait_for_calling
    # the new chat can be missing from the chat list for a moment
    once 60 "unknown_chat" srv-cam1 call "$topic" || ctl_failed srv-cam1 "srv-cam1 couldn't call"
    # together: the ring ends after 30 s
    for alias in "${started[@]:1}"; do
        answer "$alias" &
        answers+=($!)
    done
    for index in "${!answers[@]}"; do
        alias="${started[index + 1]}"
        wait "${answers[index]}" || ctl_failed "$alias" "$alias didn't answer"
        unset "answers[index]"
    done
    for alias in "${started[@]}"; do
        retry 30 "$alias" camera on || ctl_failed "$alias" "$alias's camera didn't go on"
    done
    say "in the call: ${started[*]}, every camera on"
}

# the PID of srv-cam1's app (not its broker): the release ngteams run with --lab srv-cam1 and a --secrets-fd
measured_pid() {
    local proc words
    for proc in /proc/[0-9]*; do
        [[ "$(readlink "$proc/exe" 2>/dev/null)" == "$teams" ]] || continue
        words="$(tr '\0' ' ' <"$proc/cmdline" 2>/dev/null)" || continue
        if [[ " $words " == *" --lab srv-cam1 "* && " $words " == *" --secrets-fd "* ]]; then
            echo "${proc#/proc/}"
            return
        fi
    done
    return 1
}

measure() {
    local pid gpu
    pid="$(measured_pid)" || die "srv-cam1's app isn't running"
    lab_ctl srv-cam1 calls >"$work/calls.json" 2>&1 || true
    timeout 60 "$lab" srv-cam1 --shot bench >/dev/null 2>&1 || true
    say "sampling srv-cam1 (pid $pid) for $window s"
    {
        echo "camera call bench: ${#started[@]} clients, srv-cam1 1280x720 MJPEG 30 fps, blur; window $window s"
        echo "at $(git -C "$root" rev-parse --short HEAD) on $(uname -n), $(nproc) CPUs"
        waited python3 -I - "$pid" "$window" <<'EOF'
import os, re, sys, time

pid, window = int(sys.argv[1]), float(sys.argv[2])
tick = os.sysconf("SC_CLK_TCK")


def stat(path):
    with open(path) as file:
        text = file.read()
    return text[text.index("(") + 1:text.rindex(")")], text[text.rindex(")") + 2:].split()


# keyed on the thread's start time too: a reused TID is another thread
def threads():
    found = {}
    for tid in os.listdir(f"/proc/{pid}/task"):
        try:
            name, fields = stat(f"/proc/{pid}/task/{tid}/stat")
        except OSError:
            continue
        found[(tid, fields[19])] = (name, int(fields[11]) + int(fields[12]))
    return found


# the process's own count holds the threads that ended in the window too
def process():
    fields = stat(f"/proc/{pid}/stat")[1]
    return int(fields[11]) + int(fields[12])


def host():
    with open("/proc/stat") as file:
        values = [int(value) for value in file.readline().split()[1:]]
    # guest and guest_nice are in user and nice already
    return sum(values[:8]), values[3] + values[4]


before, process_before, host_before, start = threads(), process(), host(), time.monotonic()
time.sleep(window)
after, process_after, host_after, elapsed = threads(), process(), host(), time.monotonic() - start
groups = {}
for thread, (name, ticks) in after.items():
    used = ticks - before.get(thread, (name, 0))[1]
    key = re.sub(r"\d+", "N", name)
    count, total = groups.get(key, (0, 0))
    groups[key] = (count + 1, total + used)
ended = process_after - process_before - sum(total for _, total in groups.values())
if ended > 0:
    groups["(ended in the window)"] = (len(set(before) - set(after)), ended)
print(f"{'thread':<24}{'count':>6}{'CPU %':>9}")
for key, (count, used) in sorted(groups.items(), key=lambda item: -item[1][1]):
    share = 100 * used / tick / elapsed
    if share >= 0.5:
        print(f"{key:<24}{count:>6}{share:>9.1f}")
whole = 100 * (process_after - process_before) / tick / elapsed
print(f"{'whole process':<24}{len(after):>6}{whole:>9.1f}")
all_ticks, idle = host_after[0] - host_before[0], host_after[1] - host_before[1]
with open("/proc/loadavg") as load:
    loadavg = " ".join(load.read().split()[:3])
print(f"host: {100 * (all_ticks - idle) / max(all_ticks, 1):.0f}% of {os.cpu_count()} CPUs busy in the window, "
      f"load {loadavg}")
EOF
        # the last line: a GPU that failed in the run gives the CPU
        gpu="$(grep -rhoaE "the person segmentation('s GPU failed, it)? runs on the [^\"]*" \
            "$XDG_DATA_HOME/ngteams-lab/srv-cam1/logs" "$XDG_STATE_HOME/ngteams-lab/srv-cam1/app.log" 2>/dev/null | tail -1)" || true
        echo "segmentation: ${gpu:-no line in the log}"
        echo "MemAvailable after: $(free_mib) MiB"
    } >"$result"
}

say "lab-contact check: only srv-cam1..srv-cam$clients (and the runner's srv-a/b/c users) on a server on 127.0.0.1"
say "temporary homes: $work"
start_coturn
server_port
blur_settings
start_clients
make_call
say "warming up for $warmup s"
waited sleep "$warmup"
measure
