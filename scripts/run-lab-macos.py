#!/usr/bin/env python3
"""The macOS lab runner: the Mac's logged-in console is the macOS port's GUI place, as the win11 VM's console is
Windows' (AGENTS.md's sandbox rule). Lab-marked builds only, one alias per run, short runs.

    scripts/run-lab-macos.py --build-only [--server]   lab-marked build of ngteams and ngteams-webview in target/lab
                                                       (--server: ngteams-server and ngteamsctl too, for a srv alias)
    scripts/run-lab-macos.py <alias> [--timeout 600]   run `ngteams --lab <alias>` until it quits or the deadline
    scripts/run-lab-macos.py <alias> --app <ngteams.app>   the same from a packaged lab build's bundle, on its own
                                                       GStreamer runtime (`scripts/package-macos.sh` over target/lab);
                                                       only a lab bundle (id com.nickalie.ngteams.lab, no URL scheme),
                                                       taken out of LaunchServices again after the run
    scripts/run-lab-macos.py <alias> --shot <name>     each of the run's windows to <run>/shots/<name>-<n>.png
    scripts/run-lab-macos.py <alias> --status          whether the run is up
    scripts/run-lab-macos.py <alias> --stop            stop the run (TERM, then KILL after 10 s)

The run starts the alias's credential broker (`ngteams secrets --lab <alias>`) and the app, each with its end of one
private socket pair, as `ui-sandbox-run serve` does on Linux; the app's window is allowed on macOS only with the
runner's marker (`NGTEAMS_MACOS_CONSOLE_RUNNER`). The alias's files are `~/Library/Application Support/ngteams-lab/
<alias>/`; the run's logs and shots are in its `.runs/<alias>/` beside them. The app serves `ngteamsctl`'s control
socket where `ngteamsctl --lab <alias>` looks for it (`<alias>/ctl.sock` there). Builds need GStreamer's runtime
(`scripts/macos-gstreamer.sh`): `NGTEAMS_GSTREAMER` names its prefix (default `~/ngteams-agent/gstreamer`);
`NGTEAMS_LAB_TARGET` the target dir (default `target/lab`). A build or run refuses a program that isn't a Mach-O
executable of a sane size: a link or strip cut short by a full disk leaves a small broken file that cargo still counts
as built, so the build removes it to be linked again once there is room.

srv-<x> aliases (srv-a, srv-b, srv-c, or any other srv-*) are synthetic users (srv-a@srv.lab.test, ...) on an own
server (ngteams-server) that the runner starts on loopback, with SQLite, files and its own CA in `.srv-server/` beside
the aliases. The runner creates the users, keeps their passwords 0600 there and signs the alias in before its window
opens (`ngteams sign-in --lab <alias>`, the password on standard input): no password is typed. No Microsoft tenant is
reached, so the lab-contact check is local: the srv users on that server. A srv run needs `--build-only --server`
first. The server stops when the last srv alias stops; its data stays for the next run.

A run from a bundle turns `AppKit`'s window animations off for the lab bundle's id while it runs: on a locked console
a window's close animation never ends, and the window server keeps listing a closed window as on screen
(CGWindowList), so the run's window checks would see windows the app has closed.

The alias's credentials are the lab keychain's items (`ngteams-lab.keychain-db` beside the aliases), which
`proto-lab login`/`auth` provision (docs/development.md, "macOS host runner"). Never type credentials into a lab
window from a script. Screenshots need the Screen Recording permission for the
process that runs this script (System Settings > Privacy & Security > Screen Recording).
"""

from __future__ import annotations

import argparse
import contextlib
import fcntl
import os
import plistlib
import shutil
import signal
import secrets
import socket
import ssl
import subprocess
import sys
import time
import urllib.request
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
LAB_HOME = Path.home() / "Library" / "Application Support" / "ngteams-lab"
MARKER = "NGTEAMS_MACOS_CONSOLE_RUNNER"
LAB_BUNDLE_ID = "com.nickalie.ngteams.lab"
# the first four bytes of an arm64 (64-bit, little-endian) Mach-O and of a universal one
MACHO_MAGICS = (b"\xcf\xfa\xed\xfe", b"\xca\xfe\xba\xbe")
# far smaller than any program the lab build makes (ngteams-webview, the smaller one, is a few MB), far larger than
# what a link or strip cut short leaves (a few KB)
MIN_PROGRAM = 256 << 10
PROGRAMS = ("ngteams", "ngteams-webview")
SERVER_PROGRAMS = ("ngteams-server", "ngteamsctl")
SRV_DOMAIN = "srv.lab.test"
SRV_USERS = ("srv-a", "srv-b", "srv-c")
ANIMATIONS = "NSAutomaticWindowAnimationsEnabled"
LSREGISTER = ("/System/Library/Frameworks/CoreServices.framework/Frameworks/LaunchServices.framework/Support/"
              "lsregister")
WINDOWS = """
import CoreGraphics
let wanted = Set(CommandLine.arguments.dropFirst().compactMap { Int32($0) })
let windows = CGWindowListCopyWindowInfo([.optionOnScreenOnly], kCGNullWindowID) as? [[String: Any]] ?? []
for window in windows {
    guard let pid = window[kCGWindowOwnerPID as String] as? Int32, wanted.contains(pid),
          (window[kCGWindowLayer as String] as? Int) == 0,
          let id = window[kCGWindowNumber as String] as? Int else { continue }
    print(id)
}
"""


def alias_ok(alias: str) -> bool:
    return bool(alias) and all(c.isascii() and (c.isalnum() or c in "_-") for c in alias)


def run_dir(alias: str) -> Path:
    path = LAB_HOME / ".runs" / alias
    path.mkdir(parents=True, exist_ok=True, mode=0o700)
    return path


def ctl_socket(alias: str) -> Path:
    """Where the app serves `ngteamsctl`'s control socket: the path `ngteamsctl --lab <alias>` looks for on macOS
    (`teams_ctl::Mode::Lab` under `~/Library/Application Support`: the alias's own directory), as `scripts/run-lab.sh`
    hands its app the Linux one."""
    path = LAB_HOME / alias / "ctl.sock"
    path.parent.mkdir(parents=True, exist_ok=True, mode=0o700)
    return path


def lab_target() -> Path:
    return Path(os.environ.get("NGTEAMS_LAB_TARGET", str(ROOT / "target" / "lab")))


def target() -> Path:
    return lab_target() / "debug"


def gstreamer() -> Path:
    return Path(os.environ.get("NGTEAMS_GSTREAMER", str(Path.home() / "ngteams-agent" / "gstreamer")))


def broken_program(path: Path) -> str | None:
    """Why `path` isn't a program to start, or None when it is: an executable Mach-O of at least `MIN_PROGRAM` bytes."""
    try:
        size = path.stat().st_size
        with open(path, "rb") as file:
            magic = file.read(4)
    except OSError:
        return f"{path} is missing"
    if magic not in MACHO_MAGICS:
        return f"{path} is not a Mach-O executable ({size} bytes)"
    if size < MIN_PROGRAM:
        return f"{path} is too small for a built program ({size} bytes)"
    if not os.access(path, os.X_OK):
        return f"{path} is not executable"
    return None


def remove_built(programs: Path, name: str) -> None:
    """Removes program `name` and its linked copies in `deps/`, so the next build links it again (cargo counts a
    broken output as built)."""
    for path in [programs / name, *(programs / "deps").glob(f"{name.replace('-', '_')}-*")]:
        if path.is_dir() and not path.is_symlink():
            shutil.rmtree(path, ignore_errors=True)
        else:
            path.unlink(missing_ok=True)


def build(server: bool) -> int:
    env = dict(os.environ)
    env.pop("TEAMS_PERSONAL_INSTALL", None)
    env["TEAMS_LAB_BUILD"] = "1"
    env["PKG_CONFIG_PATH"] = str(gstreamer() / "lib" / "pkgconfig")
    cargo = ["cargo", "build", "--locked", "--target-dir", str(lab_target())]
    app = [*cargo, "-p", "ngteams", "--bin", "ngteams"]
    if server:
        app += ["-p", "ngteams-server", "-p", "teams-ctl", "--bin", "ngteams-server", "--bin", "ngteamsctl"]
    # the worker on its own: in one build with ngteams, Cargo turns on the calls of teams-core for it too, and the
    # linker keeps GStreamer for code it then strips
    worker = [*cargo, "-p", "teams-signin", "--bin", "ngteams-webview"]
    for command in (app, worker):
        subprocess.run(command, cwd=ROOT, env=env, check=True, timeout=3600)
    names = PROGRAMS + SERVER_PROGRAMS if server else PROGRAMS
    broken = broken_programs(target(), names)
    for name, why in broken:
        print(f"the lab build is broken: {why}", file=sys.stderr)
        remove_built(target(), name)
    if broken:
        print("removed for a new link: build again (a lab build needs ~7.5 GB of free disk at its peak)",
              file=sys.stderr)
        return 1
    if linked := worker_gstreamer(target()):
        print(f"the lab build is broken: {linked}; the worker's own build put it there, so a new build links it "
              "again: keep the calls features out of teams-signin's dependencies", file=sys.stderr)
        return 1
    return 0


def gstreamer_links(program: Path) -> list[str]:
    """The GStreamer libraries `program` names (otool's tab-indented library lines)."""
    listed = subprocess.run(["otool", "-L", str(program)], check=True, capture_output=True, text=True, timeout=60)
    return [line.strip() for line in listed.stdout.splitlines() if line.startswith("\t") and "libgst" in line]


def broken_programs(programs: Path, names: tuple[str, ...]) -> list[tuple[str, str]]:
    return [(name, why) for name in names if (why := broken_program(programs / name))]


def worker_gstreamer(programs: Path) -> str | None:
    """Why a development worker can't run when it links GStreamer: the app starts it without DYLD_*, and only a bundle
    gives it an rpath to GStreamer."""
    if linked := gstreamer_links(programs / "ngteams-webview"):
        return f"the sign-in worker links GStreamer, which it cannot load without DYLD_*: {', '.join(linked)}"
    return None


def unusable_programs(programs: Path, names: tuple[str, ...], development: bool) -> list[str]:
    """Why the programs `names` in `programs` can't run, if they can't."""
    if unusable := [why for _, why in broken_programs(programs, names)]:
        return unusable
    return [linked] if development and (linked := worker_gstreamer(programs)) else []


# --- srv aliases: synthetic users on an own server on loopback (see the module docs) ---

def srv_alias(alias: str) -> bool:
    return alias.startswith("srv-")


def srv_dir() -> Path:
    path = LAB_HOME / ".srv-server"
    path.mkdir(parents=True, exist_ok=True, mode=0o700)
    return path


def srv_lock():
    """The server's lock, held while a run starts or stops it: the caller keeps the returned file open."""
    locks = LAB_HOME / ".runs" / ".locks"
    locks.mkdir(parents=True, exist_ok=True, mode=0o700)
    lock = open(locks / "srv-server.lock", "w")
    fcntl.flock(lock, fcntl.LOCK_EX)
    return lock


def srv_pid() -> int | None:
    """The PID of the runner's server while it runs: any checkout's `ngteams-server` that serves `.srv-server`'s
    config, as all checkouts share that directory (a reused PID is another program's)."""
    try:
        pid = int((srv_dir() / "server.pid").read_text().split()[0])
    except (OSError, ValueError, IndexError):
        return None
    shown = subprocess.run(["ps", "-p", str(pid), "-o", "command="], capture_output=True, text=True, check=False,
                           timeout=60)
    serving = f"/ngteams-server --config {srv_dir() / 'server.toml'} serve"
    return pid if shown.stdout.rstrip("\n").endswith(serving) else None


def srv_certificates(here: Path) -> None:
    """The server's own CA and a leaf for 127.0.0.1 that it signs."""
    leaf_ext = here / "leaf.ext"
    leaf_ext.write_text("basicConstraints=critical,CA:FALSE\nkeyUsage=critical,digitalSignature\n"
                        "extendedKeyUsage=serverAuth\nsubjectAltName=IP:127.0.0.1\n")
    commands = [
        ["openssl", "req", "-x509", "-newkey", "ec", "-pkeyopt", "ec_paramgen_curve:P-256", "-nodes",
         "-keyout", "ca.key", "-out", "ca.pem", "-days", "3650", "-subj", "/CN=ngteams lab srv CA",
         "-addext", "basicConstraints=critical,CA:TRUE", "-addext", "keyUsage=critical,keyCertSign,cRLSign"],
        ["openssl", "req", "-new", "-newkey", "ec", "-pkeyopt", "ec_paramgen_curve:P-256", "-nodes",
         "-keyout", "key.pem", "-subj", "/CN=127.0.0.1", "-out", "leaf.csr"],
        ["openssl", "x509", "-req", "-in", "leaf.csr", "-CA", "ca.pem", "-CAkey", "ca.key", "-CAcreateserial",
         "-days", "825", "-extfile", "leaf.ext", "-out", "cert.pem"],
    ]
    with open(here / "setup.log", "ab") as log:
        for command in commands:
            subprocess.run(command, cwd=here, check=True, stdout=log, stderr=log, timeout=60)
    for name in ("leaf.csr", "leaf.ext", "ca.srl"):
        (here / name).unlink(missing_ok=True)
    for name in ("ca.key", "key.pem"):
        (here / name).chmod(0o600)


def free_port() -> int:
    with socket.socket(socket.AF_INET, socket.SOCK_STREAM) as probe:
        probe.bind(("127.0.0.1", 0))
        return probe.getsockname()[1]


def srv_server() -> tuple[str, Path, Path, bool]:
    """The runner's own server, started unless it runs: its origin, CA, config, and if its database is new."""
    here = srv_dir()
    (here / "files").mkdir(exist_ok=True, mode=0o700)
    ca, config = here / "ca.pem", here / "server.toml"
    if not (ca.stat().st_size if ca.exists() else 0) or not (here / "cert.pem").exists():
        srv_certificates(here)
    port_file = here / "port"
    if not port_file.exists():
        port_file.write_text(f"{free_port()}\n")
    port = int(port_file.read_text())
    origin = f"https://127.0.0.1:{port}"
    fresh = not (here / "server.sqlite").exists()
    config.write_text(f'listen = "127.0.0.1:{port}"\npublic_origin = "{origin}"\n'
                      f'database_url = "sqlite://{here}/server.sqlite"\nstorage_url = "file://{here}/files"\n\n'
                      f'[tls]\ncert = "{here}/cert.pem"\nkey = "{here}/key.pem"\n\n'
                      '[mixer]\nudp_listen = "127.0.0.1:0"\n')
    if srv_pid() is not None:
        return origin, ca, config, fresh
    server = str(target() / "ngteams-server")
    with open(here / "server.log", "ab") as log:
        subprocess.run([server, "--config", str(config), "migrate"], check=True, stdout=log, stderr=log, timeout=300)
        # a session of its own: it outlives this run, until the last srv alias stops
        with ends_held():
            started = subprocess.Popen([server, "--config", str(config), "serve"], cwd=here,
                                       stdin=subprocess.DEVNULL, stdout=log, stderr=log, start_new_session=True,
                                       preexec_fn=ends_unheld)
            (here / "server.pid").write_text(f"{started.pid}\n")
    trusted = ssl.create_default_context(cafile=str(ca))
    for _ in range(300):
        try:
            with urllib.request.urlopen(f"{origin}/health/ready", context=trusted, timeout=2):
                return origin, ca, config, fresh
        except OSError:
            if started.poll() is not None:
                break
            time.sleep(0.1)
    raise SystemExit(f"the srv server did not become ready: {here / 'server.log'}")


def srv_users(alias: str, config: Path) -> None:
    """srv-a, srv-b, srv-c and this alias, each with a password of its own kept 0600 beside the server."""
    here = srv_dir()
    passwords = here / "passwords"
    passwords.mkdir(exist_ok=True, mode=0o700)
    server = [str(target() / "ngteams-server"), "--config", str(config), "user"]
    with open(here / "setup.log", "ab") as log:
        listed = subprocess.run([*server, "list"], check=True, capture_output=True, text=True, timeout=120).stdout
        known = {line.split("\t", 1)[0] for line in listed.splitlines()}
        for user in dict.fromkeys((*SRV_USERS, alias)):
            upn = f"{user}@{SRV_DOMAIN}"
            file = passwords / user
            made = not file.exists() or not file.stat().st_size
            if made:
                file.touch(mode=0o600)
                file.write_text(secrets.token_urlsafe(24) + "\n")
            if upn not in known:
                change = ["add", upn, "--name", f"Srv {user.removeprefix('srv-').upper()}"]
            elif made:
                change = ["reset-password", upn]
            else:
                continue
            with open(file, "rb") as password:
                subprocess.run([*server, *change], check=True, stdin=password, stdout=subprocess.DEVNULL,
                               stderr=log, timeout=120)


def srv_account(alias: str, origin: str, ca: Path, fresh: bool) -> None:
    """The alias's one account, on that server: written again when it names another server or the server is new."""
    directory = LAB_HOME / alias
    directory.mkdir(parents=True, exist_ok=True, mode=0o700)
    file = directory / "accounts.toml"
    server = f'server = "{origin}"'
    if not fresh and file.exists() and server in file.read_text().splitlines():
        return
    new = file.with_suffix(".toml.new")
    new.touch(mode=0o600)
    new.write_text(f'[[account]]\nupn = "{alias}@{SRV_DOMAIN}"\n{server}\nca_file = \'{ca}\'\n')
    new.replace(file)


def srv_prepare(alias: str) -> None:
    """The server up, its users made and the alias signed in, before its window opens. The caller holds
    `srv_lock` until its holder is recorded, so a srv alias that stops meanwhile keeps the server."""
    origin, ca, config, fresh = srv_server()
    srv_users(alias, config)
    srv_account(alias, origin, ca, fresh)
    env = dict(os.environ, DYLD_FALLBACK_LIBRARY_PATH=str(gstreamer() / "lib"))
    with open(srv_dir() / "passwords" / alias, "rb") as password:
        signed = subprocess.run([str(target() / "ngteams"), "sign-in", "--lab", alias], stdin=password, env=env,
                                capture_output=True, text=True, check=False, timeout=300)
    if signed.returncode != 0:
        raise SystemExit(f"{alias} could not sign in on {origin}: {signed.stderr.strip()}")
    print(signed.stdout.strip())


def srv_stop_unused() -> None:
    """After a srv alias stops: the runner's own server stops once no srv alias runs."""
    with srv_lock():
        if any(holder(other.name) is not None for other in (LAB_HOME / ".runs").glob("srv-*")):
            return
        if (pid := srv_pid()) is not None:
            os.kill(pid, signal.SIGTERM)
            for _ in range(300):
                if srv_pid() is None:
                    break
                time.sleep(0.1)
            else:
                os.kill(pid, signal.SIGKILL)
            print(f"stopped the srv server (its data kept in {srv_dir()})")
        (srv_dir() / "server.pid").unlink(missing_ok=True)


def window_animations(on: bool) -> None:
    """`AppKit`'s window animations for the lab bundle's id: off for a run (see the module docs), its own setting
    again after."""
    change = ["delete", LAB_BUNDLE_ID, ANIMATIONS] if on else ["write", LAB_BUNDLE_ID, ANIMATIONS, "-bool", "false"]
    subprocess.run(["defaults", *change], check=False, capture_output=True, timeout=60)


def lab_bundle(bundle: Path) -> str | None:
    """Why `bundle` isn't a lab bundle LaunchServices keeps apart from the personal app, or None when it is."""
    try:
        with open(bundle / "Contents" / "Info.plist", "rb") as file:
            info = plistlib.load(file)
    except (OSError, plistlib.InvalidFileException):
        return f"{bundle} has no readable Contents/Info.plist"
    if info.get("CFBundleIdentifier") != LAB_BUNDLE_ID:
        return f"{bundle} is not a lab bundle (id {info.get('CFBundleIdentifier')}, not {LAB_BUNDLE_ID})"
    if "CFBundleURLTypes" in info:
        return f"{bundle} claims a URL scheme: a lab bundle must not"
    return None


def holder(alias: str) -> int | None:
    try:
        pid = int((run_dir(alias) / "holder.pid").read_text().split()[0])
    except (OSError, ValueError, IndexError):
        return None
    try:
        os.kill(pid, 0)
    except OSError:
        return None
    return pid


def pids(alias: str) -> list[int]:
    try:
        return [int(field) for field in (run_dir(alias) / "holder.pid").read_text().split()[1:]]
    except (OSError, ValueError):
        return []


def descendants(pid: int) -> list[int]:
    found = subprocess.run(["pgrep", "-P", str(pid)], capture_output=True, text=True, check=False).stdout.split()
    children = [int(child) for child in found]
    return children + [grandchild for child in children for grandchild in descendants(child)]


def stopped(process: subprocess.Popen, grace: float) -> None:
    if process.poll() is not None:
        return
    process.terminate()
    try:
        process.wait(timeout=grace)
    except subprocess.TimeoutExpired:
        process.kill()
        process.wait()


def serve(alias: str, timeout: int, bundle: Path | None = None) -> int:
    if holder(alias) is not None:
        print(f"lab alias {alias} is already running: --stop it first", file=sys.stderr)
        return 1
    if bundle and (refused := lab_bundle(bundle)):
        print(f"{refused}: package target/lab with scripts/package-macos.sh", file=sys.stderr)
        return 1
    srv = srv_alias(alias)
    if srv and bundle:
        print("a srv alias runs only from target/lab, not from a bundle", file=sys.stderr)
        return 1
    programs = bundle / "Contents" / "MacOS" if bundle else target()
    names = PROGRAMS + SERVER_PROGRAMS if srv else PROGRAMS
    if unusable := unusable_programs(programs, names, development=bundle is None):
        server = " --server" if srv else ""
        print(f"no usable lab build ({'; '.join(unusable)}): run scripts/run-lab-macos.py "
              f"--build-only{server}", file=sys.stderr)
        return 1
    # TERM, INT and the deadline end the run at any point, its wait for the srv lock and preparation too; the run's
    # end stops what it started
    handlers = {ending: signal.signal(ending, end_run) for ending in ENDINGS}
    signal.alarm(max(timeout, 1))
    started: list[subprocess.Popen] = []
    srv_held = None
    try:
        with contextlib.suppress(RunEnded):
            if srv:
                srv_held = srv_lock()
                srv_prepare(alias)
            child = start(alias, programs / "ngteams", bundle, started)
            if srv_held:
                srv_held.close()
                srv_held = None
            child.wait()
    finally:
        for ending in (signal.SIGTERM, signal.SIGINT):
            signal.signal(ending, signal.SIG_IGN)
        signal.alarm(0)
        if srv_held:
            srv_held.close()
        stop_started(bundle, started)
        (run_dir(alias) / "holder.pid").unlink(missing_ok=True)
        if srv:
            srv_stop_unused()
        for ending, handler in handlers.items():
            signal.signal(ending, handler)
    if len(started) < 2:
        print(f"lab alias {alias} stopped before its app started; logs in {run_dir(alias)}", file=sys.stderr)
        return 1
    print(f"lab alias {alias} stopped (app exit {started[1].returncode}); logs in {run_dir(alias)}")
    return 0


ENDINGS = (signal.SIGTERM, signal.SIGINT, signal.SIGALRM)


class RunEnded(Exception):
    """TERM, INT or the run's deadline."""


def end_run(*_) -> None:
    raise RunEnded


@contextlib.contextmanager
def ends_held():
    """TERM, INT and the deadline wait while a process starts until it is recorded: one that ends the run between the
    fork and the record would leave the process unknown to the run's end."""
    signal.pthread_sigmask(signal.SIG_BLOCK, ENDINGS)
    try:
        yield
    finally:
        signal.pthread_sigmask(signal.SIG_UNBLOCK, ENDINGS)


def ends_unheld() -> None:
    """A child inherits the signal mask: the started process takes TERM and INT again."""
    signal.pthread_sigmask(signal.SIG_UNBLOCK, ENDINGS)


def start(alias: str, app: Path, bundle: Path | None, started: list[subprocess.Popen]) -> subprocess.Popen:
    """The alias's credential broker and app, added to `started` as each starts; the app is returned."""
    if bundle:
        window_animations(on=False)
    here = run_dir(alias)
    # GStreamer's libraries are named `@rpath/...`; a development binary has no rpath to the private prefix, a bundle
    # finds its own
    libraries = {} if bundle else {"DYLD_FALLBACK_LIBRARY_PATH": str(gstreamer() / "lib")}
    broker_end, app_end = socket.socketpair(socket.AF_UNIX, socket.SOCK_STREAM)
    with broker_end, app_end, open(here / "broker.log", "wb") as broker_log, open(here / "app.log", "wb") as app_log, \
            ends_held():
        started.append(subprocess.Popen(
            [str(app), "secrets", "--lab", alias, "--fd", str(broker_end.fileno())],
            pass_fds=[broker_end.fileno()], env=dict(os.environ, **libraries), stdin=subprocess.DEVNULL,
            stdout=broker_log, stderr=broker_log, preexec_fn=ends_unheld))
        env = dict(os.environ, **libraries, **{MARKER: "1"})
        started.append(subprocess.Popen(
            [str(app), "--lab", alias, "--secrets-fd", str(app_end.fileno()),
             "--ctl-socket", str(ctl_socket(alias))],
            pass_fds=[app_end.fileno()], env=env, stdin=subprocess.DEVNULL, stdout=app_log, stderr=app_log,
            preexec_fn=ends_unheld))
        broker, child = started
        (here / "holder.pid").write_text(f"{os.getpid()} {child.pid} {broker.pid}\n")
    return child


def stop_started(bundle: Path | None, started: list[subprocess.Popen]) -> None:
    """The app (and anything it started; its sign-in worker ends with it), then the broker."""
    for process in reversed(started):
        leftovers = descendants(process.pid) if process.poll() is None else []
        stopped(process, 10)
        for pid in leftovers:
            with contextlib.suppress(OSError):
                os.kill(pid, signal.SIGKILL)
    if bundle:
        window_animations(on=True)
        # running from a bundle registers it with LaunchServices; take it out again
        subprocess.run([LSREGISTER, "-u", str(bundle)], check=False, capture_output=True, timeout=60)


def shot(alias: str, name: str) -> int:
    if holder(alias) is None:
        print(f"lab alias {alias} isn't running", file=sys.stderr)
        return 1
    running = pids(alias)[:1]
    owners = running + [pid for app in running for pid in descendants(app)]
    listed = subprocess.run(["xcrun", "swift", "-e", WINDOWS, *map(str, owners)], capture_output=True, text=True,
                            check=False, timeout=120)
    windows = listed.stdout.split()
    if not windows:
        print(f"no window of the run is on screen {listed.stderr.strip()}", file=sys.stderr)
        return 1
    shots = run_dir(alias) / "shots"
    shots.mkdir(exist_ok=True, mode=0o700)
    for index, window in enumerate(windows):
        path = shots / f"{name}-{index}.png"
        subprocess.run(["screencapture", "-x", "-o", f"-l{window}", str(path)], check=True, timeout=30)
        print(path)
    return 0


def stop(alias: str) -> int:
    pid = holder(alias)
    if pid is None:
        print(f"lab alias {alias} isn't running")
        return 0
    os.kill(pid, signal.SIGTERM)
    for _ in range(150):
        if holder(alias) is None:
            print(f"lab alias {alias} stopped")
            return 0
        time.sleep(0.2)
    print(f"lab alias {alias} didn't stop within 30 s (holder {pid})", file=sys.stderr)
    return 1


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("alias", nargs="?")
    parser.add_argument("--build-only", action="store_true")
    parser.add_argument("--server", action="store_true", help="with --build-only: ngteams-server and ngteamsctl too")
    parser.add_argument("--timeout", type=int, default=600)
    parser.add_argument("--shot")
    parser.add_argument("--status", action="store_true")
    parser.add_argument("--stop", action="store_true")
    parser.add_argument("--app", type=Path, help="a packaged lab build's ngteams.app to run instead of target/lab")
    args = parser.parse_args()
    if sys.platform != "darwin":
        parser.error("this runner is the macOS one: use scripts/run-lab.sh (Linux) or scripts/run-lab.ps1 (Windows)")
    if args.build_only:
        return build(args.server)
    if not args.alias or not alias_ok(args.alias):
        parser.error("give a lab alias: ASCII letters, digits, '_' and '-'")
    if args.stop:
        return stop(args.alias)
    if args.status:
        up = holder(args.alias) is not None
        print(f"lab alias {args.alias} is {'running' if up else 'stopped'}")
        return 0 if up else 1
    if args.shot:
        return shot(args.alias, args.shot)
    return serve(args.alias, args.timeout, args.app.resolve() if args.app else None)


if __name__ == "__main__":
    sys.exit(main())
