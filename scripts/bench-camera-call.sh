#!/usr/bin/env bash
# The CPU cost of the own camera with background blur, in a group video call of 9 on the own server, per thread.
#
# Usage:
#   scripts/bench-camera-call.sh [--clients <2-9>] [--warmup <seconds>] [--window <seconds>] [--timeout <seconds>]
#                                [--min-free-mib <MiB>] [--keep]
#
# The run reaches only an own server on loopback and its synthetic users: scripts/run-lab.sh starts that server for
# the srv-cam1 ... srv-cam9 aliases, in a temporary state, data and config home, with a coturn in podman
# (docker.io/coturn/coturn, host network, loopback only) as its relay. No Microsoft account takes part.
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

root="$(cd "$(dirname "$0")/.." && pwd)"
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
    NGTEAMS_LAB_RELEASE=1 timeout 5400 "$lab" --build-only --server || die "the lab build failed"
    exec timeout --foreground --kill-after=180 "$deadline" env NGCAM_UNDER_TIMEOUT=1 "$0" "${options[@]}"
fi

command -v podman >/dev/null || die "podman is needed for the coturn relay"
unset NGTEAMS_LAB_SERVER NGTEAMS_LAB_SERVER_CA NGTEAMS_LAB_SERVER_CONFIG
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
coturn_up=no

cleanup() {
    local status=$? alias pid
    trap - EXIT INT TERM
    for alias in "${started[@]}"; do
        timeout 90 "$lab" "$alias" --stop >/dev/null 2>&1 || echo "bench-camera-call: $alias didn't stop" >&2
    done
    # a server whose first alias never started stays up: stop it too
    if [[ -f "$XDG_STATE_HOME/ngteams-lab/.srv-server/server.pid" ]]; then
        read -r pid <"$XDG_STATE_HOME/ngteams-lab/.srv-server/server.pid" || pid=
        if [[ "$pid" =~ ^[1-9][0-9]*$ ]] && [[ "$(readlink "/proc/$pid/exe" 2>/dev/null)" == */ngteams-server ]]; then
            kill -TERM "$pid" 2>/dev/null || true
        fi
    fi
    [[ "$coturn_up" != yes ]] || timeout 60 "${podman[@]}" stop -t 5 "$coturn" >/dev/null 2>&1 || true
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
    timeout 600 "${podman[@]}" run -d --rm --name "$coturn" --network host docker.io/coturn/coturn -n \
        --listening-ip=127.0.0.1 --listening-port="$port" --relay-ip=127.0.0.1 --use-auth-secret \
        --static-auth-secret="$secret" --realm=rtcmedia --allow-loopback-peers --cli-password="$cli" \
        --no-tls >/dev/null || die "coturn didn't start"
    coturn_up=yes
    export NGTEAMS_LAB_SERVER_TURN="127.0.0.1:$port" NGTEAMS_LAB_SERVER_TURN_SECRET="$secret"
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
        args=(--pipewire --timeout "$deadline")
        [[ "$index" != 1 ]] || args=(--camera 1280x720@30/mjpeg --timeout "$deadline")
        started+=("$alias")
        timeout 2400 "$lab" "$alias" "${args[@]}" >"$work/start-$alias.log" 2>&1 ||
            die "$alias didn't start: $(tail -5 "$work/start-$alias.log")"
        say "started $alias (MemAvailable $(free_mib) MiB)"
    done
    ((${#started[@]} >= 2)) || die "fewer than two clients: no call"
}

lab_ctl() {
    local alias="$1"
    shift
    timeout 60 "$ctl" --lab "$alias" "$@"
}

# a ctl command again until it answers, for at most `tries` seconds
retry() {
    local tries="$1"
    shift
    for ((try = 0; try < tries; try++)); do
        "$@" >>"$work/ctl.log" 2>&1 && return 0
        sleep 1
    done
    return 1
}

make_call() {
    local people=() alias
    for alias in "${started[@]:1}"; do people+=("$alias@srv.lab.test"); done
    # a 1:1 chat takes no topic: its title is the other user's name, as scripts/run-lab.sh gives it
    local topic="Camera bench" topic_args=(--topic "Camera bench")
    if ((${#people[@]} == 1)); then
        topic="Srv CAM2"
        topic_args=()
    fi
    retry 120 lab_ctl srv-cam1 new-chat "${people[@]}" "${topic_args[@]}" --wait || die "no chat: $work/ctl.log"
    retry 60 lab_ctl srv-cam1 call "$topic" || die "srv-cam1 couldn't call: $work/ctl.log"
    for alias in "${started[@]:1}"; do
        retry 60 lab_ctl "$alias" answer || die "$alias didn't answer: $work/ctl.log"
    done
    for alias in "${started[@]}"; do
        retry 30 lab_ctl "$alias" camera on || die "$alias's camera didn't go on: $work/ctl.log"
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
        python3 -I - "$pid" "$window" <<'EOF'
import os, re, sys, time

pid, window = int(sys.argv[1]), float(sys.argv[2])
tick = os.sysconf("SC_CLK_TCK")


def threads():
    found = {}
    for tid in os.listdir(f"/proc/{pid}/task"):
        try:
            with open(f"/proc/{pid}/task/{tid}/stat") as stat:
                text = stat.read()
        except OSError:
            continue
        name = text[text.index("(") + 1:text.rindex(")")]
        fields = text[text.rindex(")") + 2:].split()
        found[tid] = (name, int(fields[11]) + int(fields[12]))
    return found


def host():
    with open("/proc/stat") as stat:
        values = [int(value) for value in stat.readline().split()[1:]]
    return sum(values), values[3] + values[4]


before, host_before, start = threads(), host(), time.monotonic()
time.sleep(window)
after, host_after, elapsed = threads(), host(), time.monotonic() - start
groups = {}
for tid, (name, ticks) in after.items():
    used = ticks - before.get(tid, (name, 0))[1]
    key = re.sub(r"\d+", "N", name)
    count, total = groups.get(key, (0, 0))
    groups[key] = (count + 1, total + used)
total_ticks = sum(total for _, total in groups.values())
print(f"{'thread':<24}{'count':>6}{'CPU %':>9}")
for key, (count, used) in sorted(groups.items(), key=lambda item: -item[1][1]):
    share = 100 * used / tick / elapsed
    if share >= 0.5:
        print(f"{key:<24}{count:>6}{share:>9.1f}")
print(f"{'whole process':<24}{len(after):>6}{100 * total_ticks / tick / elapsed:>9.1f}")
all_ticks, idle = host_after[0] - host_before[0], host_after[1] - host_before[1]
with open("/proc/loadavg") as load:
    loadavg = " ".join(load.read().split()[:3])
print(f"host: {100 * (all_ticks - idle) / max(all_ticks, 1):.0f}% of {os.cpu_count()} CPUs busy in the window, "
      f"load {loadavg}")
EOF
        gpu="$(grep -rhoa 'the person segmentation runs on the [^"]*' "$XDG_DATA_HOME/ngteams-lab/srv-cam1/logs" \
            "$XDG_STATE_HOME/ngteams-lab/srv-cam1/app.log" 2>/dev/null | tail -1)" || true
        echo "segmentation: ${gpu:-no line in the log}"
        echo "MemAvailable after: $(free_mib) MiB"
    } >"$result"
}

say "lab-contact check: only srv-cam1..srv-cam$clients (and the runner's srv-a/b/c users) on a server on 127.0.0.1"
say "temporary homes: $work"
start_coturn
blur_settings
start_clients
make_call
say "warming up for $warmup s"
# in the background, so a TERM is taken at once
sleep "$warmup" &
wait $!
measure
