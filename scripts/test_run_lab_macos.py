#!/usr/bin/env python3
"""The macOS lab runner's guards, offline: synthetic bundles and programs only, nothing is started or built."""

import importlib.util
import io
import os
from pathlib import Path
import plistlib
import signal
import tempfile
import unittest
from unittest import mock


SPEC = importlib.util.spec_from_file_location("run_lab_macos", Path(__file__).with_name("run-lab-macos.py"))
RUNNER = importlib.util.module_from_spec(SPEC)
SPEC.loader.exec_module(RUNNER)


def program(path, magic=b"\xcf\xfa\xed\xfe", size=RUNNER.MIN_PROGRAM):
    """A synthetic program: `magic`, then zeros to `size` bytes (sparse), executable."""
    path.parent.mkdir(parents=True, exist_ok=True)
    with open(path, "wb") as file:
        file.write(magic)
        file.truncate(size)
    path.chmod(0o755)
    return path


class LabBundleTests(unittest.TestCase):
    def setUp(self):
        self.directory = tempfile.TemporaryDirectory()
        self.addCleanup(self.directory.cleanup)
        self.root = Path(self.directory.name)

    def bundle(self, info):
        bundle = self.root / "ngteams.app"
        (bundle / "Contents" / "MacOS").mkdir(parents=True, exist_ok=True)
        if info is not None:
            with open(bundle / "Contents" / "Info.plist", "wb") as file:
                plistlib.dump(info, file)
        return bundle

    def test_a_lab_bundle_has_its_own_id_and_no_url_scheme(self):
        self.assertIsNone(RUNNER.lab_bundle(self.bundle({"CFBundleIdentifier": "com.nickalie.ngteams.lab"})))

    def test_the_personal_id_a_url_scheme_or_no_info_is_refused(self):
        msteams = [{"CFBundleURLSchemes": ["msteams"]}]
        for info, reason in [
            ({"CFBundleIdentifier": "com.nickalie.ngteams", "CFBundleURLTypes": msteams}, "not a lab bundle"),
            ({"CFBundleIdentifier": "com.nickalie.ngteams"}, "not a lab bundle"),
            ({"CFBundleIdentifier": "com.nickalie.ngteams.lab", "CFBundleURLTypes": msteams}, "URL scheme"),
            (None, "no readable"),
        ]:
            with self.subTest(info=info):
                (self.root / "ngteams.app" / "Contents" / "Info.plist").unlink(missing_ok=True)
                self.assertIn(reason, RUNNER.lab_bundle(self.bundle(info)))

    def test_a_run_from_a_personal_bundle_starts_nothing(self):
        bundle = self.bundle({"CFBundleIdentifier": "com.nickalie.ngteams"})
        with mock.patch.object(RUNNER, "LAB_HOME", self.root / "lab"), \
                mock.patch.object(RUNNER.subprocess, "Popen") as popen:
            self.assertEqual(RUNNER.serve("synthetic", 1, bundle), 1)
        popen.assert_not_called()

    def test_the_app_serves_its_control_socket_where_ngteamsctl_looks(self):
        programs = self.bundle({"CFBundleIdentifier": "com.nickalie.ngteams.lab"}) / "Contents" / "MacOS"
        for name in RUNNER.PROGRAMS:
            program(programs / name)
        ended = mock.Mock(**{"poll.return_value": 0, "returncode": 0})
        with mock.patch.object(RUNNER, "LAB_HOME", self.root / "lab"), \
                mock.patch.object(RUNNER.subprocess, "Popen", return_value=ended) as popen, \
                mock.patch.object(RUNNER.subprocess, "run") as run:
            self.assertEqual(RUNNER.serve("synthetic", 1, self.root / "ngteams.app"), 0)
        app = popen.call_args_list[1].args[0]
        # teams_ctl's macOS lab path: ~/Library/Application Support/ngteams-lab/<alias>/ctl.sock
        socket = self.root / "lab" / "synthetic" / "ctl.sock"
        self.assertEqual(app[app.index("--ctl-socket") + 1], str(socket))
        self.assertEqual(socket.parent.stat().st_mode & 0o777, 0o700)
        broker = popen.call_args_list[0].args[0]
        self.assertNotIn("--ctl-socket", broker)
        # the lab bundle's window animations off for the run (a locked console's window list), its setting back after
        commands = [call.args[0] for call in run.call_args_list]
        self.assertEqual(commands[0], ["defaults", "write", "com.nickalie.ngteams.lab",
                                       "NSAutomaticWindowAnimationsEnabled", "-bool", "false"])
        self.assertIn(["defaults", "delete", "com.nickalie.ngteams.lab", "NSAutomaticWindowAnimationsEnabled"],
                      commands[1:])

    def test_a_second_run_of_a_held_bundle_alias_leaves_the_first_run_s_bundle_state(self):
        programs = self.bundle({"CFBundleIdentifier": "com.nickalie.ngteams.lab"}) / "Contents" / "MacOS"
        for name in RUNNER.PROGRAMS:
            program(programs / name)
        with mock.patch.object(RUNNER, "LAB_HOME", self.root / "lab"):
            RUNNER.run_dir("synthetic").joinpath("holder.pid").write_text(f"{os.getpid()} 4242 4243\n")
            with mock.patch.object(RUNNER.subprocess, "Popen") as popen, \
                    mock.patch.object(RUNNER.subprocess, "run") as run, \
                    mock.patch.object(RUNNER.sys, "stderr", new_callable=io.StringIO):
                self.assertEqual(RUNNER.serve("synthetic", 1, self.root / "ngteams.app"), 1)
        popen.assert_not_called()
        run.assert_not_called()

    def test_a_broken_program_in_the_bundle_starts_nothing(self):
        programs = self.bundle({"CFBundleIdentifier": "com.nickalie.ngteams.lab"}) / "Contents" / "MacOS"
        program(programs / "ngteams", magic=b"!<ar")
        program(programs / "ngteams-webview")
        with mock.patch.object(RUNNER, "LAB_HOME", self.root / "lab"), \
                mock.patch.object(RUNNER.subprocess, "Popen") as popen, \
                mock.patch.object(RUNNER.subprocess, "run") as run:
            self.assertEqual(RUNNER.serve("synthetic", 1, self.root / "ngteams.app"), 1)
        popen.assert_not_called()
        run.assert_not_called()


class SrvAliasTests(unittest.TestCase):
    def setUp(self):
        self.directory = tempfile.TemporaryDirectory()
        self.addCleanup(self.directory.cleanup)
        self.root = Path(self.directory.name)
        patched = mock.patch.object(RUNNER, "LAB_HOME", self.root / "lab")
        patched.start()
        self.addCleanup(patched.stop)

    def test_only_srv_names_are_srv_aliases(self):
        self.assertTrue(RUNNER.srv_alias("srv-a"))
        self.assertFalse(RUNNER.srv_alias("a"))
        self.assertFalse(RUNNER.srv_alias("macsynthetic"))

    def test_a_srv_alias_does_not_run_from_a_bundle(self):
        bundle = self.root / "ngteams.app"
        (bundle / "Contents" / "MacOS").mkdir(parents=True)
        with open(bundle / "Contents" / "Info.plist", "wb") as file:
            plistlib.dump({"CFBundleIdentifier": RUNNER.LAB_BUNDLE_ID}, file)
        for name in RUNNER.PROGRAMS + RUNNER.SERVER_PROGRAMS:
            program(bundle / "Contents" / "MacOS" / name)
        with mock.patch.object(RUNNER.subprocess, "Popen") as popen, \
                mock.patch.object(RUNNER.subprocess, "run") as run, \
                mock.patch.object(RUNNER.sys, "stderr", new_callable=io.StringIO) as stderr:
            self.assertEqual(RUNNER.serve("srv-a", 1, bundle), 1)
        self.assertIn("a srv alias runs only from target/lab", stderr.getvalue())
        popen.assert_not_called()
        run.assert_not_called()

    def srv_build(self):
        debug = self.root / "target" / "debug"
        for name in RUNNER.PROGRAMS + RUNNER.SERVER_PROGRAMS:
            program(debug / name)
        target = mock.patch.dict(os.environ, {"NGTEAMS_LAB_TARGET": str(self.root / "target")})
        target.start()
        self.addCleanup(target.stop)
        no_gstreamer = mock.patch.object(RUNNER, "worker_gstreamer", return_value=None)
        no_gstreamer.start()
        self.addCleanup(no_gstreamer.stop)

    def test_an_ended_or_failed_srv_preparation_stops_the_server_and_starts_nothing(self):
        self.srv_build()
        for failure in (RUNNER.RunEnded, SystemExit("no server"), OSError("no disk")):
            with self.subTest(failure=failure), \
                    mock.patch.object(RUNNER, "srv_prepare", side_effect=failure), \
                    mock.patch.object(RUNNER, "srv_stop_unused") as stop_unused, \
                    mock.patch.object(RUNNER.subprocess, "Popen") as popen:
                if failure is RUNNER.RunEnded:
                    self.assertEqual(RUNNER.serve("srv-a", 1), 1)
                else:
                    self.assertRaises(type(failure), RUNNER.serve, "srv-a", 1)
                stop_unused.assert_called_once()
                popen.assert_not_called()
                self.assertFalse((self.root / "lab" / ".runs" / "srv-a" / "holder.pid").exists())

    def test_a_signal_in_the_srv_lock_wait_or_preparation_ends_the_run_and_restores_the_handlers(self):
        self.srv_build()
        before = {ending: signal.getsignal(ending) for ending in RUNNER.ENDINGS}
        terminated = lambda *_: os.kill(os.getpid(), signal.SIGTERM)
        for waiting in ("srv_lock", "srv_prepare"):
            with self.subTest(waiting=waiting), \
                    mock.patch.object(RUNNER, "srv_prepare"), \
                    mock.patch.object(RUNNER, waiting, side_effect=terminated), \
                    mock.patch.object(RUNNER, "srv_stop_unused") as stop_unused, \
                    mock.patch.object(RUNNER.subprocess, "Popen") as popen, \
                    mock.patch.object(RUNNER.sys, "stderr", new_callable=io.StringIO) as stderr:
                self.assertEqual(RUNNER.serve("srv-a", 60), 1)
                self.assertIn("stopped before its app started", stderr.getvalue())
                # a run that ended before it claimed the alias leaves the server to the run that holds the lock
                self.assertEqual(stop_unused.call_count, 0 if waiting == "srv_lock" else 1)
                popen.assert_not_called()
                self.assertEqual({ending: signal.getsignal(ending) for ending in RUNNER.ENDINGS}, before)
                self.assertEqual(signal.alarm(0), 0)

    def test_an_app_that_fails_to_start_stops_the_started_broker(self):
        self.srv_build()
        broker = mock.Mock(pid=4242, **{"poll.return_value": None})
        with mock.patch.object(RUNNER, "srv_prepare"), \
                mock.patch.object(RUNNER, "srv_stop_unused"), \
                mock.patch.object(RUNNER, "descendants", return_value=[]), \
                mock.patch.object(RUNNER.subprocess, "Popen", side_effect=[broker, OSError("no app")]):
            self.assertRaises(OSError, RUNNER.serve, "srv-a", 60)
        broker.terminate.assert_called_once()
        self.assertFalse((self.root / "lab" / ".runs" / "srv-a" / "holder.pid").exists())

    def test_a_second_run_of_a_held_alias_starts_nothing_and_leaves_the_first_run_s_record(self):
        self.srv_build()
        record = RUNNER.run_dir("srv-a") / "holder.pid"
        record.write_text(f"{os.getpid()} 4242 4243\n")
        with mock.patch.object(RUNNER, "srv_prepare") as prepare, \
                mock.patch.object(RUNNER, "srv_stop_unused") as stop_unused, \
                mock.patch.object(RUNNER.subprocess, "Popen") as popen, \
                mock.patch.object(RUNNER.sys, "stderr", new_callable=io.StringIO) as stderr:
            self.assertEqual(RUNNER.serve("srv-a", 60), 1)
        self.assertIn("already running", stderr.getvalue())
        prepare.assert_not_called()
        stop_unused.assert_not_called()
        popen.assert_not_called()
        self.assertEqual(record.read_text(), f"{os.getpid()} 4242 4243\n")

    def test_the_server_stops_only_when_no_other_srv_alias_holds_a_run(self):
        RUNNER.run_dir("srv-a")
        real_kill = os.kill
        for other, stops in [(None, True), (os.getpid(), False), (2 ** 22 + 1, True)]:
            if other is not None:
                (RUNNER.run_dir("srv-b") / "holder.pid").write_text(f"{other}\n")
            with self.subTest(other=other), \
                    mock.patch.object(RUNNER, "srv_pid", side_effect=[4242, None]), \
                    mock.patch.object(RUNNER.os, "kill",
                                      side_effect=lambda pid, sent: pid == 4242 or real_kill(pid, sent)) as kill:
                RUNNER.srv_stop_unused()
                self.assertEqual(mock.call(4242, signal.SIGTERM) in kill.call_args_list, stops)

    def test_a_held_srv_lock_does_not_hold_the_run_s_end_past_its_wait(self):
        with RUNNER.srv_lock() as held:
            self.assertTrue(held)
            with RUNNER.srv_lock(wait=0) as second:
                self.assertFalse(second)
            with mock.patch.object(RUNNER, "srv_pid") as srv_pid, \
                    mock.patch.object(RUNNER.time, "monotonic", side_effect=[0, 60, 121]), \
                    mock.patch.object(RUNNER.time, "sleep") as slept, \
                    mock.patch.object(RUNNER.sys, "stderr", new_callable=io.StringIO) as stderr:
                RUNNER.srv_stop_unused()
            srv_pid.assert_not_called()
            slept.assert_called_once()
            self.assertIn("lock stayed held", stderr.getvalue())

    def test_the_server_of_any_checkout_on_the_shared_srv_data_is_the_runner_s(self):
        config = RUNNER.srv_dir() / "server.toml"
        for command, known in [
            (f"/other/checkout/target/lab/debug/ngteams-server --config {config} serve", True),
            (f"{RUNNER.target() / 'ngteams-server'} --config {config} serve", True),
            ("/other/checkout/target/lab/debug/ngteams-server --config /elsewhere/server.toml serve", False),
            ("/usr/bin/some-other-program", False),
        ]:
            listed = f"    1 /sbin/launchd\n 4242 {command}\n"
            with self.subTest(command=command), \
                    mock.patch.object(RUNNER.subprocess, "run", return_value=mock.Mock(stdout=listed)):
                self.assertEqual(RUNNER.srv_pid(), 4242 if known else None)

    def test_a_srv_alias_without_the_server_build_starts_nothing(self):
        debug = self.root / "target" / "debug"
        for name in RUNNER.PROGRAMS:
            program(debug / name)
        with mock.patch.dict(os.environ, {"NGTEAMS_LAB_TARGET": str(self.root / "target")}), \
                mock.patch.object(RUNNER.subprocess, "Popen") as popen, \
                mock.patch.object(RUNNER.subprocess, "run") as run:
            self.assertEqual(RUNNER.serve("srv-a", 1), 1)
        popen.assert_not_called()
        run.assert_not_called()

    def test_the_account_names_the_server_and_its_ca_and_stays_until_the_server_changes(self):
        ca = self.root / "ca.pem"
        RUNNER.srv_account("srv-a", "https://127.0.0.1:4433", ca, fresh=True)
        file = self.root / "lab" / "srv-a" / "accounts.toml"
        self.assertEqual(file.read_text(), '[[account]]\nupn = "srv-a@srv.lab.test"\n'
                                           f'server = "https://127.0.0.1:4433"\nca_file = \'{ca}\'\n')
        self.assertEqual(file.stat().st_mode & 0o777, 0o600)
        file.write_text(file.read_text() + "# kept\n")
        RUNNER.srv_account("srv-a", "https://127.0.0.1:4433", ca, fresh=False)
        self.assertIn("# kept", file.read_text())
        RUNNER.srv_account("srv-a", "https://127.0.0.1:5544", ca, fresh=False)
        self.assertNotIn("# kept", file.read_text())
        self.assertIn('server = "https://127.0.0.1:5544"', file.read_text())


class BuiltProgramTests(unittest.TestCase):
    def setUp(self):
        self.directory = tempfile.TemporaryDirectory()
        self.addCleanup(self.directory.cleanup)
        self.root = Path(self.directory.name)

    def test_only_an_executable_mach_o_of_a_sane_size_is_a_program(self):
        self.assertIsNone(RUNNER.broken_program(program(self.root / "thin")))
        self.assertIsNone(RUNNER.broken_program(program(self.root / "universal", magic=b"\xca\xfe\xba\xbe")))
        # what a strip cut short by a full disk left: 2.5 KB, not a Mach-O
        self.assertIn("not a Mach-O", RUNNER.broken_program(program(self.root / "cut", b"\x00" * 4, 2560)))
        self.assertIn("too small", RUNNER.broken_program(program(self.root / "small", size=2560)))
        self.assertIn("missing", RUNNER.broken_program(self.root / "none"))
        plain = program(self.root / "plain")
        plain.chmod(0o644)
        self.assertIn("not executable", RUNNER.broken_program(plain))

    def built(self, broken, server=False, worker_links="\t/usr/lib/libSystem.B.dylib (compatibility version 1.0.0)\n"):
        debug = self.root / "lab" / "debug"
        for name in RUNNER.PROGRAMS:
            if name == broken:
                program(debug / name, b"\x00" * 4, 2560)
            else:
                program(debug / name)
            program(debug / "deps" / f"{name.replace('-', '_')}-0123456789abcdef")
            (debug / "deps" / f"{name.replace('-', '_')}-0123456789abcdef.dSYM").mkdir()
        program(debug / "deps" / "ngteamsctl-0123456789abcdef")
        if server:
            for name in RUNNER.SERVER_PROGRAMS:
                program(debug / name)
        listed = mock.Mock(stdout=f"{debug / 'ngteams-webview'}:\n{worker_links}")
        with mock.patch.dict(os.environ, {"NGTEAMS_LAB_TARGET": str(self.root / "lab")}), \
                mock.patch.object(RUNNER.subprocess, "run", return_value=listed) as run:
            code = RUNNER.build(server)
        self.commands = [call.args[0] for call in run.call_args_list]
        return code, debug

    def test_the_worker_is_built_apart_from_the_app(self):
        self.built(None)
        app, worker, otool = self.commands
        self.assertIn("ngteams", app)
        self.assertNotIn("teams-signin", app)
        self.assertEqual(worker[worker.index("-p") + 1:], ["teams-signin", "--bin", "ngteams-webview"])
        self.assertEqual(otool[:2], ["otool", "-L"])

    def test_a_server_build_adds_the_server_and_its_control_client_to_the_app(self):
        code, _ = self.built(None, server=True)
        self.assertEqual(code, 0)
        self.assertIn("ngteams-server", self.commands[0])
        self.assertIn("ngteamsctl", self.commands[0])
        self.assertNotIn("ngteams-server", self.commands[1])

    def test_a_server_build_without_the_server_program_fails(self):
        code, _ = self.built(None)
        self.assertEqual(code, 0)
        with mock.patch.dict(os.environ, {"NGTEAMS_LAB_TARGET": str(self.root / "lab")}), \
                mock.patch.object(RUNNER.subprocess, "run"):
            self.assertEqual(RUNNER.build(True), 1)

    def test_a_worker_that_links_gstreamer_fails_the_build_without_a_rebuild(self):
        with mock.patch.object(RUNNER.sys, "stderr", new_callable=io.StringIO) as stderr:
            code, debug = self.built(
                None, worker_links="\t@rpath/libgstapp-1.0.0.dylib (compatibility version 2809.0.0)\n")
        self.assertEqual(code, 1)
        self.assertIn("links it again", stderr.getvalue())
        self.assertNotIn("build again", stderr.getvalue())
        self.assertIsNone(RUNNER.broken_program(debug / "ngteams-webview"))

    def test_a_build_that_left_a_broken_program_fails_and_removes_it_for_a_new_link(self):
        code, debug = self.built("ngteams")
        self.assertEqual(code, 1)
        self.assertEqual(len(self.commands), 2)
        self.assertFalse((debug / "ngteams").exists())
        self.assertEqual(sorted(path.name for path in (debug / "deps").iterdir()),
                         ["ngteams_webview-0123456789abcdef", "ngteams_webview-0123456789abcdef.dSYM",
                          "ngteamsctl-0123456789abcdef"])
        self.assertIsNone(RUNNER.broken_program(debug / "ngteams-webview"))

    def test_a_development_worker_that_links_gstreamer_does_not_run(self):
        debug = self.root / "lab" / "debug"
        for name in RUNNER.PROGRAMS:
            program(debug / name)
        linked = mock.Mock(stdout="\t@rpath/libgstapp-1.0.0.dylib (compatibility version 2809.0.0)\n")
        with mock.patch.dict(os.environ, {"NGTEAMS_LAB_TARGET": str(self.root / "lab")}), \
                mock.patch.object(RUNNER, "LAB_HOME", self.root / "home"), \
                mock.patch.object(RUNNER.subprocess, "run", return_value=linked), \
                mock.patch.object(RUNNER.subprocess, "Popen") as popen, \
                mock.patch.object(RUNNER.sys, "stderr", new_callable=io.StringIO) as stderr:
            self.assertEqual(RUNNER.serve("macsynthetic", 1), 1)
        self.assertIn("links GStreamer", stderr.getvalue())
        popen.assert_not_called()

    def test_a_whole_build_passes(self):
        code, debug = self.built(None)
        self.assertEqual(code, 0)
        self.assertEqual(len(list((debug / "deps").iterdir())), 5)


if __name__ == "__main__":
    unittest.main()
