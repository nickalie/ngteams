"""Protect the target inventory and exact-commit release gate."""

import contextlib
import importlib.util
import io
import json
import os
from pathlib import Path
import subprocess
import shutil
import sys
import tempfile
import types
import unittest
from unittest.mock import patch


ROOT = Path(__file__).resolve().parent.parent


def load(name, relative):
    spec = importlib.util.spec_from_file_location(name, ROOT / relative)
    module = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(module)
    return module


TARGETS = load("ci_targets", ".github/ci/targets.py")
RELEASE = load("release_coverage", "scripts/release-coverage.py")


class EnvironmentTests(unittest.TestCase):
    def test_vendor_checkout_times_are_stable_only_behind_a_content_key(self):
        workflow = (ROOT / ".github/workflows/coverage.yml").read_text()
        key = next(line for line in workflow.splitlines() if "key: coverage-build-v1-" in line)
        self.assertIn("'vendor/**'", key)
        restore = workflow.split("      - name: Restore instrumented dependencies", 1)[1].split("      - name:", 1)[0]
        self.assertNotIn("restore-keys:", restore)
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            source = root / "vendor/example/src/lib.rs"
            source.parent.mkdir(parents=True)
            source.write_text("synthetic vendored source\n")
            workspace = root / "workspace.rs"
            workspace.write_text("synthetic workspace source\n")
            before = workspace.stat().st_mtime_ns
            subprocess.run(["bash", str(ROOT / ".github/ci/vendor-times.sh")], cwd=root, check=True)
            self.assertEqual(source.stat().st_mtime_ns, 0)
            self.assertEqual(source.read_text(), "synthetic vendored source\n")
            self.assertEqual(workspace.stat().st_mtime_ns, before)

    def test_only_main_or_an_explicit_request_saves_the_dependency_cache(self):
        workflow = (ROOT / ".github/workflows/coverage.yml").read_text()
        prepare = workflow.split("      - name: Prepare bounded dependency cache", 1)[1].split("        run:", 1)[0]
        self.assertIn("steps.dependencies.outputs.cache-hit != 'true'", prepare)
        self.assertIn("(github.ref == 'refs/heads/main' || inputs.save-dependency-cache)", prepare)
        save = workflow.split("      - uses: actions/cache/save@", 1)[1].split("        with:", 1)[0]
        self.assertIn("if: steps.prepared-cache.outputs.ready == 'true'", save)
        request = workflow.split("      save-dependency-cache:\n", 1)[1].split("\npermissions:", 1)[0]
        self.assertIn("default: false", request)

    def test_every_run_keeps_a_downloaded_sdk_for_its_own_cache(self):
        workflow = (ROOT / ".github/workflows/coverage.yml").read_text()
        before, after = workflow.split("      - name: Keep a downloaded libwebrtc SDK for its cache\n", 1)
        self.assertNotIn("bundle.sh cache", before)
        self.assertEqual(after.splitlines()[0].strip(), "run: .github/ci/bundle.sh sdk")
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            script = ["bash", str(ROOT / ".github/ci/bundle.sh"), "sdk"]
            (root / "target/coverage-continuous-build").mkdir(parents=True)
            subprocess.run(script, cwd=root, check=True)
            self.assertFalse((root / ".ci-cache").exists())
            sdk = root / "target/coverage-continuous-build/debug/livekit_webrtc/linux-x64-release"
            for name in ("lib/libwebrtc.a", "include/api.h"):
                (sdk / name).parent.mkdir(parents=True)
                (sdk / name).write_text("downloaded\n")
            subprocess.run(script, cwd=root, check=True)
            for name in ("lib/libwebrtc.a", "include/api.h"):
                self.assertEqual((root / ".ci-cache/webrtc" / name).read_text(), "downloaded\n")
            (sdk / "include/api.h").write_text("another download\n")
            subprocess.run(script, cwd=root, check=True)
            self.assertEqual((root / ".ci-cache/webrtc/include/api.h").read_text(), "downloaded\n")

    def test_config_covers_every_large_call_scene_in_the_rust_source(self):
        source = (ROOT / "crates/ngteams/tests/support/linux/large_call_window.rs").read_text()
        weights = json.loads((ROOT / ".github/ci/test-times.json").read_text())["seconds"]
        TARGETS.validate_large_steps(source, weights)

    def test_the_workflow_runs_and_uploads_every_shard_of_the_split(self):
        workflow = (ROOT / ".github/workflows/coverage.yml").read_text()
        shards = list(range(TARGETS.SHARDS))
        self.assertIn(f"shard: {shards}", workflow)
        build = workflow.split("\n  build:\n", 1)[1].split("\n  shards:\n", 1)[0]
        uploads = sorted(int(line.split("-")[-1]) for line in build.splitlines()
                         if line.strip().startswith("name: coverage-shard-"))
        self.assertEqual(uploads, shards)

    def test_native_dependencies_are_required_and_live_settings_are_removed(self):
        keys = ["PROTO_LAB_REQUIRE_CHROME", "GPUI_SMOKE_REQUIRE", "WGPU_BACKEND", "PROTO_LAB_LIVE",
                "TEAMS_MEDIA_TURN_SERVER", "TEAMS_MEDIA_TURN_USER", "TEAMS_MEDIA_TURN_PASSWORD"]
        environment = dict(os.environ, **dict.fromkeys(keys[3:], "synthetic"))
        result = subprocess.run([
            "bash", "-c", 'source "$1"; exec python3 -c "$2"', "test",
            str(ROOT / ".github/ci/environment.sh"),
            f"import os,json; print(json.dumps([os.environ.get(key) for key in {keys!r}]))",
        ], env=environment, capture_output=True, text=True, check=True)
        self.assertEqual(json.loads(result.stdout), ["1", "1", "vulkan", None, None, None, None])

    def test_the_linker_drops_symbol_tables_that_would_fill_the_build_disk(self):
        keys = ["CARGO_PROFILE_DEV_STRIP", "CARGO_PROFILE_TEST_STRIP", "CARGO_PROFILE_TEST_DEBUG"]
        result = subprocess.run([
            "bash", "-c", 'source "$1"; exec python3 -c "$2"', "test",
            str(ROOT / ".github/ci/environment.sh"),
            f"import os,json; print(json.dumps([os.environ.get(key) for key in {keys!r}]))",
        ], capture_output=True, text=True, check=True)
        self.assertEqual(json.loads(result.stdout), ["symbols", "symbols", "0"])

    def test_every_shard_runs_beside_the_server_services_and_cannot_skip_them(self):
        workflow = (ROOT / ".github/workflows/coverage.yml").read_text()
        shards = workflow.split("\n  shards:\n", 1)[1].split("\n  coverage:\n", 1)[0]
        services = shards.split("    services:\n", 1)[1].split("    steps:\n", 1)[0]
        self.assertIn("image: postgres:17", services)
        self.assertIn("image: redis:7", services)
        self.assertIn("image: rustfs/rustfs:", services)
        # a namespaces test's 4 nodes × pool 16, on each of the 4 test threads, outgrow Postgres' default 100
        connections = shards.split("      - name: Let Postgres take every test node's connections", 1)[1]
        connections = connections.split("      - name: Run every assigned target", 1)[0]
        self.assertIn("ALTER SYSTEM SET max_connections = 300", connections)
        self.assertIn('docker restart "$POSTGRES"', connections)
        step = shards.split("      - name: Run every assigned target, retaining failures", 1)[1].split("      - ", 1)[0]
        self.assertIn("NGTEAMS_SERVER_PG_URL: postgres://postgres:ngts@host.docker.internal:5432/postgres", step)
        self.assertIn("NGTEAMS_SERVER_REDIS_URL: redis://host.docker.internal:6379", step)
        self.assertIn("NGTEAMS_SERVER_S3_URL: http://ngtsaccess:ngtssecret@host.docker.internal:9000/ngts-test", step)
        self.assertIn("NGTEAMS_SERVER_BOT_IMAGES: teams,agents", step)
        self.assertIn(".github/ci/docker.sh test", step)
        images = shards.split("      - name: Build the SDK bot images", 1)[1].split("      - ", 1)[0]
        self.assertIn("packaging/server/bots/build.sh", images)
        self.assertIn("NGTEAMS_SERVER_BOT_IMAGES: teams,agents", images)
        urls = {"NGTEAMS_SERVER_PG_URL": "synthetic-postgres", "NGTEAMS_SERVER_REDIS_URL": "synthetic-redis",
                "NGTEAMS_SERVER_S3_URL": "synthetic-s3", "NGTEAMS_SERVER_BOT_IMAGES": "teams,agents"}
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            docker = root / "bin/docker"
            docker.parent.mkdir()
            docker.write_text('#!/usr/bin/env bash\nprintf "%s\\n" "$@" > arguments\n')
            docker.chmod(0o755)
            base = {key: value for key, value in os.environ.items() if key not in urls}
            base["PATH"] = f"{docker.parent}:{base['PATH']}"
            for environment, forwarded in ((base, []), (dict(base, **urls), [*urls])):
                subprocess.run(["bash", str(ROOT / ".github/ci/docker.sh"), "test", "0"], cwd=root, env=environment,
                               check=True)
                arguments = (root / "arguments").read_text().splitlines()
                self.assertIn("--add-host=host.docker.internal:host-gateway", arguments)
                self.assertEqual([name for name in urls if name in arguments], forwarded)
                # the bot images run on the runner's Docker, in the measuring container's network
                bots = ["/var/run/docker.sock:/docker.sock", "DOCKER_HOST=unix:///docker.sock",
                        "NGTEAMS_SERVER_BOT_NETWORK=container:ngteams-coverage-tests"]
                self.assertEqual([part for part in bots if part in arguments], bots if forwarded else [])
            for missing in urls:
                environment = dict(base, **urls)
                del environment[missing]
                result = subprocess.run(["bash", str(ROOT / ".github/ci/run.sh"), "test", "0"], cwd=ROOT,
                                        env=environment, capture_output=True, text=True, check=False)
                self.assertNotEqual(result.returncode, 0)
                self.assertIn(missing, result.stderr)


class TargetTests(unittest.TestCase):
    @staticmethod
    def artifact(name, package="example"):
        return {"reason": "compiler-artifact", "executable": f"/workspace/target/{name}",
                "manifest_path": f"/workspace/{package}/Cargo.toml", "profile": {"test": True},
                "target": {"kind": ["test"], "name": name}}

    def test_all_targets_once_and_long_target_alone(self):
        messages = [self.artifact(f"test{i}") for i in range(20)]
        shards = TARGETS.partition(messages, {"/workspace/example/Cargo.toml": "example"},
                                   {"example/test0": 1000})
        self.assertEqual(len(shards), TARGETS.SHARDS)
        self.assertEqual([test["target"] for test in shards[0]], ["test0"])
        self.assertEqual(sorted(test["target"] for shard in shards for test in shard),
                         sorted(f"test{i}" for i in range(20)))

    def test_missing_package_or_duplicate_target_fails(self):
        packages = {"/workspace/example/Cargo.toml": "example", "/workspace/other/Cargo.toml": "other"}
        with self.assertRaisesRegex(ValueError, "every runtime package"):
            TARGETS.partition([self.artifact("one")], packages, {})
        with self.assertRaisesRegex(ValueError, "duplicate test target"):
            TARGETS.partition([self.artifact("one")] * 2, packages, {})

    def test_each_declared_large_call_scene_runs_once_with_its_existing_filter(self):
        source = ('fn scenarios() {\n let steps: [(&str, Step); 2] = '
                  '[("one", first), ("two", second)];\n if wanted("meet-now") {}\n}\n')
        weights = {f"{TARGETS.LARGE_TARGET}/{name}": seconds
                   for name, seconds in [("one", 10), ("two", 20), ("meet-now", 5)]}
        TARGETS.validate_large_steps(source, weights)
        packages = {"/workspace/ngteams/Cargo.toml": "ngteams"}
        messages = [self.artifact("large_call_window", "ngteams"), self.artifact("normal", "ngteams")]
        shards = TARGETS.partition(messages, packages, weights)
        scenes = [test for shard in shards for test in shard if "environment" in test]
        self.assertEqual(len(scenes), 3)
        self.assertEqual({test["environment"]["LARGE_CALL_STEPS"] for test in scenes}, {"one", "two", "meet-now"})
        self.assertEqual(len({test["executable"] for test in scenes}), 1)
        self.assertEqual(len({test["id"] for test in scenes}), 3)
        self.assertEqual(sum(len(shard) for shard in shards), 4)
        for changed in [dict(weights, unknown=1), {key: value for key, value in weights.items() if not key.endswith("one")}]:
            if "unknown" in changed:
                changed[f"{TARGETS.LARGE_TARGET}/unknown"] = changed.pop("unknown")
            with self.assertRaisesRegex(ValueError, "large-call"):
                TARGETS.validate_large_steps(source, changed)
        with self.assertRaisesRegex(ValueError, "large-call"):
            TARGETS.validate_large_steps(source.replace('("one", first)', '(DYNAMIC_NAME, first)'), weights)
        with self.assertRaisesRegex(ValueError, "duplicate test target"):
            TARGETS.partition([messages[0], messages[0]], packages, weights)

    def test_leave_and_one_to_one_keep_their_existing_sequence_without_repeating_a_scene(self):
        weights = {f"{TARGETS.LARGE_TARGET}/{name}": seconds
                   for name, seconds in [("leave", 35), ("one-to-one", 19), ("toolbar", 359)]}
        messages = [self.artifact("large_call_window", "ngteams")]
        shards = TARGETS.partition(messages, {"/workspace/ngteams/Cargo.toml": "ngteams"}, weights)
        cases = [test for shard in shards for test in shard]
        self.assertEqual(len(cases), 2)
        combined = next(test for test in cases if test["environment"]["LARGE_CALL_STEPS"] == "leave,one-to-one")
        self.assertEqual(combined["seconds"], 54)
        steps = [step for test in cases for step in test["environment"]["LARGE_CALL_STEPS"].split(",")]
        self.assertCountEqual(steps, ["leave", "one-to-one", "toolbar"])
        for missing in ["leave", "one-to-one"]:
            with self.assertRaisesRegex(ValueError, "must stay together"):
                TARGETS.partition(messages, {"/workspace/ngteams/Cargo.toml": "ngteams"},
                                  {key: value for key, value in weights.items() if not key.endswith("/" + missing)})

    def test_refreshed_weights_take_the_slowest_complete_run_and_split_the_large_call_sequence(self):
        combined = f"{TARGETS.LARGE_TARGET}/leave,one-to-one"
        previous = {f"{TARGETS.LARGE_TARGET}/leave": 30, f"{TARGETS.LARGE_TARGET}/one-to-one": 10}
        with tempfile.TemporaryDirectory() as directory:
            runs = []
            for name, first, second, scene in [("a", 10.2, 0.1, 80), ("b", 7, 3.5, 40)]:
                run = Path(directory) / name
                run.mkdir()
                (run / "test-shards.json").write_text(json.dumps(
                    [[{"id": "x/test/one"}, {"id": combined}], [{"id": "x/test/two"}]]))
                (run / "shard-0.json").write_text(json.dumps(
                    [{"id": "x/test/one", "seconds": first, "status": 0},
                     {"id": combined, "seconds": scene, "status": 0}]))
                (run / "shard-1.json").write_text(json.dumps([{"id": "x/test/two", "seconds": second, "status": 0}]))
                runs.append(run)
            self.assertEqual(TARGETS.measured_weights(runs, previous), {
                f"{TARGETS.LARGE_TARGET}/leave": 60, f"{TARGETS.LARGE_TARGET}/one-to-one": 20,
                "x/test/one": 11, "x/test/two": 4})
            (runs[1] / "shard-1.json").write_text("[]")
            with self.assertRaisesRegex(ValueError, "no time for"):
                TARGETS.measured_weights(runs, previous)
            (runs[1] / "shard-1.json").write_text(json.dumps([{"id": "x/test/two", "seconds": 0.2, "status": 101}]))
            with self.assertRaisesRegex(ValueError, "x/test/two failed with exit 101"):
                TARGETS.measured_weights(runs, previous)
            (runs[1] / "shard-1.json").unlink()
            with self.assertRaisesRegex(ValueError, "no shard-1.json"):
                TARGETS.measured_weights(runs, previous)

    def test_refresh_stops_before_it_writes_weights_without_the_declared_large_call_scenes(self):
        with tempfile.TemporaryDirectory() as directory:
            weights = Path(directory) / "test-times.json"
            weights.write_text(json.dumps({"seconds": {}}))
            with patch.object(TARGETS, "WEIGHTS", weights), patch.object(TARGETS, "download"), \
                    patch.object(TARGETS, "LARGE_SOURCE", str(ROOT / TARGETS.LARGE_SOURCE)), \
                    patch.object(TARGETS, "measured_weights", return_value={"x/test/one": 5}), \
                    self.assertRaisesRegex(ValueError, "large-call scenes changed"):
                TARGETS.refresh([1])
            self.assertEqual(json.loads(weights.read_text()), {"seconds": {}})

    def test_runner_preserves_failure_and_runs_remaining_targets(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            (root / "target").mkdir()
            manifest = root / "shards.json"
            tests = [{"id": name, "package": "example", "target": name, "executable": name,
                      "directory": directory} for name in ["first", "second"]]
            for test, scene in zip(tests, ["one", "two"]):
                test.update(executable="same-binary", environment={"LARGE_CALL_STEPS": scene})
            manifest.write_text(json.dumps([tests]))
            with contextlib.chdir(root), patch.object(TARGETS.subprocess, "run") as run, \
                    patch.dict(os.environ, {"LLVM_PROFILE_FILE": str(root / "%p-%m%c.profraw")}), \
                    contextlib.redirect_stdout(io.StringIO()):
                run.side_effect = [types.SimpleNamespace(returncode=1), types.SimpleNamespace(returncode=0)]
                self.assertEqual(TARGETS.run(manifest, 0), 1)
                self.assertEqual(run.call_count, 2)
                self.assertEqual(run.call_args.kwargs["env"]["CARGO_MANIFEST_DIR"], directory)
                environments = [call.kwargs["env"] for call in run.call_args_list]
                self.assertEqual([env["LARGE_CALL_STEPS"] for env in environments], ["one", "two"])
                self.assertEqual(len({env["LLVM_PROFILE_FILE"] for env in environments}), 2)
                results = json.loads((root / "target/shard-0.json").read_text())
                self.assertEqual([result["status"] for result in results], [1, 0])

    def test_runner_runs_only_the_parallel_safe_targets_on_several_threads(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            (root / "target").mkdir()
            manifest = root / "shards.json"
            ids = ["ngteams-server/test/e2e", "ngteams-server/lib/ngteams_server", "ngteams/test/ui_tour"]
            manifest.write_text(json.dumps([[{"id": name, "package": name.partition("/")[0], "target": name,
                                              "executable": name, "directory": directory} for name in ids]]))
            with contextlib.chdir(root), patch.object(TARGETS.subprocess, "run") as run, \
                    contextlib.redirect_stdout(io.StringIO()):
                run.return_value = types.SimpleNamespace(returncode=0)
                self.assertEqual(TARGETS.run(manifest, 0), 0)
            self.assertEqual([call.args[0][1:] for call in run.call_args_list],
                             [["--test-threads", "4"], ["--test-threads", "1"], ["--test-threads", "1"]])

    @unittest.skipUnless(shutil.which("zstd"), "zstd unavailable")
    def test_dependency_cache_preserves_timestamp_precision_and_excludes_profiles(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            stamp = root / "target/coverage-continuous-build/debug/.fingerprint/example-123/invoked.timestamp"
            stamp.parent.mkdir(parents=True)
            stamp.write_text("synthetic compiler stamp\n")
            instant = 1_700_000_000_123_456_789
            os.utime(stamp, ns=(instant, instant))
            instant = stamp.stat().st_mtime_ns
            profile = root / "target/coverage-continuous-build/current.profraw"
            profile.write_text("synthetic profile\n")
            dependencies = root / "target/coverage-continuous-build/debug/deps"
            dependencies.mkdir()
            names = [f"lib{crate}-123.{kind}" for crate in "abc" for kind in ("rlib", "rmeta")]
            for name in names[::2] + names[1::2]:
                (dependencies / name).write_text("synthetic dependency\n")
            environment = root / ".github/ci/environment.sh"
            environment.parent.mkdir(parents=True)
            shutil.copyfile(ROOT / ".github/ci/environment.sh", environment)
            tools = root / "tools"
            tools.mkdir()
            cargo = tools / "cargo"
            cargo.write_text("#!/bin/sh\nexit 0\n")
            cargo.chmod(0o755)
            subprocess.run(["bash", str(ROOT / ".github/ci/bundle.sh"), "cache"], cwd=root,
                           env=dict(os.environ, PATH=f"{tools}{os.pathsep}{os.environ['PATH']}"),
                           capture_output=True, text=True, check=True)
            self.assertFalse(profile.exists())
            listing = subprocess.run(["tar", "-I", "zstd --long=30", "-tf", ".ci-cache/build/dependencies.tar.zst"],
                                     cwd=root, capture_output=True, text=True, check=True).stdout
            self.assertEqual([Path(line).name for line in listing.splitlines() if "/deps/lib" in line], names)
            stamp.unlink()
            subprocess.run(["bash", str(ROOT / ".github/ci/unpack.sh"), ".ci-cache/build"], cwd=root,
                           capture_output=True, text=True, check=True)
            self.assertEqual(stamp.stat().st_mtime_ns, instant)
            self.assertFalse(profile.exists())

    @unittest.skipUnless(shutil.which("zstd"), "zstd unavailable")
    def test_bundles_contain_each_test_once_and_share_runtime_helpers(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            paths = ["target/coverage-continuous-build/debug/deps/first-123",
                     "target/coverage-continuous-build/debug/deps/second-456",
                     "target/coverage-continuous-build/debug/helper",
                     "target/coverage-continuous-build/debug/deps/library.so",
                     "target/ci-bootstrap-build/debug/proto-lab"]
            for name in paths:
                path = root / name
                path.parent.mkdir(parents=True, exist_ok=True)
                path.write_text("synthetic executable\n")
                path.chmod(0o755)
            excluded = root / "target/coverage-continuous-build/debug/deps/library.rlib"
            excluded.write_text("synthetic dependency\n")
            fingerprint = "target/coverage-continuous-build/debug/.fingerprint/example-123/test-first.json"
            metadata = root / fingerprint
            metadata.parent.mkdir(parents=True)
            metadata.write_text(json.dumps({"features": json.dumps(["test-support"])}))
            manifest = [[{"executable": f"/workspace/{path}"}] for path in paths[:2]]
            manifest[1].append(manifest[0][0])
            (root / "target/test-shards.json").write_text(json.dumps(manifest))
            subprocess.run(["bash", str(ROOT / ".github/ci/bundle.sh"), "pack"],
                           cwd=root, capture_output=True, text=True, check=True)

            def files(name):
                result = subprocess.run(["tar", "-I", "zstd --long=30", "-tf", f"target/coverage-{name}.tar.zst"],
                                        cwd=root, capture_output=True, text=True, check=True)
                return set(result.stdout.splitlines())

            self.assertEqual(files("shard-0"), set())
            self.assertEqual(files("shard-1"), {paths[1]})
            self.assertEqual(files("common"), {paths[0], *paths[2:], "target/test-shards.json", fingerprint})
            self.assertFalse((root / paths[1]).exists())
            self.assertTrue(excluded.exists())
            for name in [paths[0], *paths[2:], fingerprint]:
                self.assertTrue((root / name).exists())
            metadata.unlink()
            subprocess.run(["tar", "-I", "zstd --long=30", "-xf", "target/coverage-common.tar.zst",
                            fingerprint], cwd=root, capture_output=True, text=True, check=True)
            self.assertEqual(json.loads(json.loads(metadata.read_text())["features"]), ["test-support"])

            for name in [*paths, fingerprint, "target/test-shards.json"]:
                (root / name).unlink(missing_ok=True)
            unpack = ["bash", str(ROOT / ".github/ci/unpack.sh"), "target"]
            subprocess.run(unpack, cwd=root, capture_output=True, text=True, check=True)
            for name in paths:
                self.assertEqual((root / name).read_text(), "synthetic executable\n")
            self.assertEqual(json.loads(json.loads(metadata.read_text())["features"]), ["test-support"])
            tools = root / "tools"
            tools.mkdir()
            tar = tools / "tar"
            tar.write_text('#!/bin/sh\ncase "$*" in *coverage-shard-1.tar.zst*) exit 78;; esac\n'
                           f'exec "{shutil.which("tar")}" "$@"\n')
            tar.chmod(0o755)
            result = subprocess.run(["bash", str(ROOT / ".github/ci/bundle.sh"), "pack"], cwd=root,
                                    env=dict(os.environ, PATH=f"{tools}{os.pathsep}{os.environ['PATH']}"),
                                    capture_output=True, text=True)
            self.assertEqual(result.returncode, 78)
            self.assertTrue((root / paths[1]).exists())
            (root / "target/corrupt.tar.zst").write_text("synthetic corrupt archive\n")
            self.assertNotEqual(subprocess.run(unpack, cwd=root, capture_output=True).returncode, 0)
            for path in (root / "target").glob("*.tar.zst"):
                path.unlink()
            self.assertNotEqual(subprocess.run(unpack, cwd=root, capture_output=True).returncode, 0)

    @unittest.skipUnless(shutil.which("zstd") and shutil.which("objcopy"), "zstd or objcopy unavailable")
    def test_report_inputs_unpack_one_bundle_at_a_time_and_keep_other_files(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            inputs = root / "target/coverage-inputs"
            inputs.mkdir(parents=True)
            script = root / "target/coverage-continuous-build/debug/helper"
            script.parent.mkdir(parents=True)
            script.write_text("synthetic executable\n")
            script.chmod(0o755)
            native = root / "target/coverage-continuous-build/debug/native"
            shutil.copyfile(shutil.which("true"), native)
            (root / "covmap").write_bytes(b"synthetic coverage map")
            subprocess.run(["objcopy", "--add-section", "__llvm_covmap=covmap", str(native)], cwd=root, check=True)
            native.chmod(0o755)
            linked = root / "target/coverage-continuous-build/debug/deps/native"
            linked.parent.mkdir()
            linked.hardlink_to(native)
            profile = root / "target/coverage-continuous-build/shard-0-1-2.profraw"
            profile.write_text("synthetic profile\n")
            expected = {path: path.read_bytes() for path in [script, profile]}
            native_size = native.stat().st_size

            def pack(name, *paths):
                subprocess.run(["tar", "-I", "zstd --long=30", "-cf", f"target/coverage-inputs/{name}.tar.zst",
                                *[str(path.relative_to(root)) for path in paths]], cwd=root, check=True)

            pack("coverage-common", script)
            pack("coverage-shard-0", native, linked)
            pack("profiles-0", profile)
            (inputs / "shard-0.json").write_text("{}\n")
            for path in [*expected, native, linked]:
                path.unlink()
            tools = root / "tools"
            tools.mkdir()
            log = root / "tools.log"
            tar = tools / "tar"
            tar.write_text(f'#!/bin/sh\necho "tar $* :: $(ls target/coverage-inputs)" >> "{log}"\n'
                           f'exec "{shutil.which("tar")}" "$@"\n')
            objcopy = tools / "objcopy"
            objcopy.write_text(f'#!/bin/sh\nfor last; do :; done\necho "objcopy $(stat -c %i -- "$last")" >> "{log}"\n'
                               f'exec "{shutil.which("objcopy")}" "$@"\n')
            for tool in [tar, objcopy]:
                tool.chmod(0o755)
            env = dict(os.environ, PATH=f"{tools}{os.pathsep}{os.environ['PATH']}")
            collect = ["bash", str(ROOT / ".github/ci/collect.sh"), "target/coverage-inputs"]
            subprocess.run(collect, cwd=root, env=env, capture_output=True, text=True, check=True)
            for path, content in expected.items():
                self.assertEqual(path.read_bytes(), content)
            self.assertTrue(native.samefile(linked))
            self.assertLess(native.stat().st_size, native_size)
            sections = subprocess.run(["readelf", "-SW", str(native)], capture_output=True, text=True).stdout
            self.assertIn(" __llvm_covmap ", sections)
            self.assertNotIn(" .text ", sections)
            self.assertEqual([path.name for path in inputs.iterdir()], ["shard-0.json"])
            calls = log.read_text().splitlines()
            unpacks = [line for line in calls if "coverage-shard-0.tar.zst ::" in line]
            self.assertEqual(len(unpacks), 1)
            self.assertNotIn("coverage-common.tar.zst", unpacks[0].split(" :: ")[1])
            self.assertEqual([line for line in calls if line.startswith("objcopy")],
                             [f"objcopy {native.stat().st_ino}"])
            self.assertNotEqual(subprocess.run(collect, cwd=root, capture_output=True).returncode, 0)
            (inputs / "coverage-shard-1.tar.zst").write_text("synthetic corrupt archive\n")
            self.assertNotEqual(subprocess.run(collect, cwd=root, capture_output=True).returncode, 0)

    @unittest.skipUnless(shutil.which("cargo"), "Cargo unavailable")
    def test_shared_executables_merge_to_the_same_coverage_as_cargo(self):
        available = subprocess.run(["cargo", "llvm-cov", "--version"], capture_output=True, check=False)
        if available.returncode:
            self.skipTest("cargo-llvm-cov unavailable")
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            (root / "src").mkdir()
            (root / "tests").mkdir()
            (root / "Cargo.toml").write_text(
                '[package]\nname="example"\nversion="0.1.0"\nedition="2021"\n')
            (root / "src/lib.rs").write_text(
                'pub fn value(flag: bool) -> u32 {\n if flag { 1 } else { 2 }\n}\n')
            for name, flag, expected in [("first", "true", 1), ("second", "false", 2)]:
                (root / f"tests/{name}.rs").write_text(
                    f'#[test] fn {name}() {{ assert_eq!(example::value({flag}), {expected}); }}\n')
            environment = dict(os.environ)
            for key in ["RUSTFLAGS", "CARGO_ENCODED_RUSTFLAGS", "CARGO_TARGET_DIR"]:
                environment.pop(key, None)
            environment.update(CARGO_LLVM_COV_TARGET_DIR=str(root / "target/build"),
                               CARGO_TARGET_DIR=str(root / "target/build"),
                               RUSTFLAGS="-C llvm-args=-runtime-counter-relocation",
                               LLVM_PROFILE_FILE_NAME="%p-%m%c.profraw")

            def command(*arguments, env=environment):
                result = subprocess.run(arguments, cwd=root, env=env, capture_output=True, text=True, check=False)
                self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
                return result.stdout

            command("cargo", "generate-lockfile", "--offline")
            messages = command("bash", "-c", 'eval "$(cargo llvm-cov show-env --sh)"; '
                               'cargo test --locked --tests --no-run --message-format=json')
            shards = TARGETS.partition([json.loads(line) for line in messages.splitlines()],
                                       {str(root / "Cargo.toml"): "example"}, {}, count=2)
            manifest = root / "shards.json"
            manifest.write_text(json.dumps(shards))
            for index in range(2):
                child = dict(environment, LLVM_PROFILE_FILE_NAME=f"shard-{index}-%p-%m%c.profraw")
                command("bash", "-c", 'eval "$(cargo llvm-cov show-env --sh)"; '
                        'exec python3 "$1" run "$2" "$3"', "test", str(Path(TARGETS.__file__)),
                        str(manifest), str(index), env=child)

            def counts(output):
                data = json.loads(output)
                return next(entry["summary"] for unit in data["data"] for entry in unit["files"]
                            if entry["filename"] == str(root / "src/lib.rs"))

            full = json.loads(command("cargo", "llvm-cov", "report", "--json"))
            compact = json.loads(command("cargo", "llvm-cov", "report", "--json", "--summary-only"))
            def summaries(data):
                return {entry["filename"]: entry["summary"]
                        for unit in data["data"] for entry in unit["files"]}

            self.assertEqual(summaries(full), summaries(compact))
            self.assertEqual([unit["totals"] for unit in full["data"]],
                             [unit["totals"] for unit in compact["data"]])
            merged = counts(json.dumps(compact))
            if sys.platform == "linux":
                def sections():
                    return [set(command("readelf", "-SW", test["executable"]).split())
                            for shard in shards for test in shard]

                for names in sections():
                    self.assertIn(".symtab", names)
                settings = command("bash", "-c", 'source "$1"; env', "test", str(ROOT / ".github/ci/environment.sh"))
                strip = dict(line.split("=", 1) for line in settings.splitlines()
                             if line.startswith("CARGO_PROFILE_") and "_STRIP=" in line)
                self.assertEqual(set(strip), {"CARGO_PROFILE_DEV_STRIP", "CARGO_PROFILE_TEST_STRIP"})
                environment.update(strip)
                for path in [*(root / "target/build").rglob("*.profraw"),
                             *{Path(test["executable"]) for shard in shards for test in shard}]:
                    path.unlink()
                messages = command("bash", "-c", 'eval "$(cargo llvm-cov show-env --sh)"; '
                                   'cargo test --locked --tests --no-run --message-format=json')
                shards = TARGETS.partition([json.loads(line) for line in messages.splitlines()],
                                           {str(root / "Cargo.toml"): "example"}, {}, count=2)
                manifest.write_text(json.dumps(shards))
                for names in sections():
                    self.assertNotIn(".symtab", names)
                    self.assertLessEqual({"__llvm_covmap", "__llvm_covfun"}, names)
                for index in range(2):
                    child = dict(environment, LLVM_PROFILE_FILE_NAME=f"stripped-{index}-%p-%m%c.profraw")
                    command("bash", "-c", 'eval "$(cargo llvm-cov show-env --sh)"; '
                            'exec python3 "$1" run "$2" "$3"', "test", str(Path(TARGETS.__file__)),
                            str(manifest), str(index), env=child)
                stripped = json.loads(command("cargo", "llvm-cov", "report", "--json", "--summary-only"))
                self.assertEqual(summaries(compact), summaries(stripped))
                self.assertEqual([unit["totals"] for unit in compact["data"]],
                                 [unit["totals"] for unit in stripped["data"]])
                executables = sorted({str(Path(test["executable"]).relative_to(root))
                                      for shard in shards for test in shard})
                # Cargo hard-links an uplifted executable to its deps/ copy; tar keeps the link
                (root / "target/build/linked").hardlink_to(root / executables[0])
                executables.append("target/build/linked")
                profiles = sorted(str(path.relative_to(root)) for path in (root / "target/build").rglob("*.profraw"))
                (root / "inputs").mkdir()
                # the serial run below executes these again
                originals = {name: Path(shutil.copy2(root / name, root / f"original-{index}"))
                             for index, name in enumerate(executables)}
                command("tar", "-I", "zstd --long=30", "-cf", "inputs/coverage-shard-0.tar.zst", *executables)
                command("tar", "-I", "zstd --long=30", "-cf", "inputs/profiles-0.tar.zst", *profiles)
                for name in [*executables, *profiles]:
                    (root / name).unlink()
                command("bash", str(ROOT / ".github/ci/collect.sh"), "inputs")
                self.assertEqual(list((root / "inputs").iterdir()), [])
                for name in executables:
                    self.assertLess((root / name).stat().st_size, 65536)
                self.assertTrue((root / executables[0]).samefile(root / "target/build/linked"))
                collected = json.loads(command("cargo", "llvm-cov", "report", "--json", "--summary-only"))
                self.assertEqual(summaries(compact), summaries(collected))
                self.assertEqual([unit["totals"] for unit in compact["data"]],
                                 [unit["totals"] for unit in collected["data"]])
                for name, original in originals.items():
                    original.replace(root / name)
                (root / "target/build/linked").unlink()
            for path in (root / "target/build").rglob("*.profraw"):
                path.unlink()
            serial = counts(command("cargo", "llvm-cov", "--no-clean", "--json"))
            self.assertEqual(merged, serial)
            self.assertEqual(merged["regions"]["percent"], 100)


class ReleaseGateTests(unittest.TestCase):
    @staticmethod
    def workflow_run(number=1, conclusion="success", **fields):
        return {"head_sha": "abc", "head_branch": "main", "head_repository": {"full_name": "owner/repo"},
                "event": "push", "run_number": number, "run_attempt": 1, "status": "completed",
                "conclusion": conclusion, "html_url": "https://github.com/owner/repo/actions/runs/1", **fields}

    def check_runs(self, runs, timeout=0):
        response = types.SimpleNamespace(stdout=json.dumps([{"workflow_runs": runs}]))
        with patch.object(RELEASE.subprocess, "run", return_value=response), \
                contextlib.redirect_stdout(io.StringIO()):
            return RELEASE.wait_for_coverage("owner/repo", "abc", "main", timeout)

    def test_exact_sha_branch_repository_and_standalone_event_required(self):
        for fields in [{"head_sha": "wrong"}, {"head_branch": "other"}, {"event": "pull_request"},
                       {"head_repository": {"full_name": "fork/repo"}}]:
            with self.subTest(fields=fields), self.assertRaisesRegex(ValueError, "timeout"):
                self.check_runs([self.workflow_run(**fields)])

    def test_success_reused_but_newer_failure_or_cancellation_blocks(self):
        self.check_runs([self.workflow_run()])
        for conclusion in ["failure", "cancelled", "skipped", "timed_out", "action_required"]:
            with self.subTest(conclusion=conclusion), self.assertRaisesRegex(ValueError, "did not pass"):
                self.check_runs([self.workflow_run(), self.workflow_run(2, conclusion)])

    def test_newest_rerun_attempt_is_authoritative(self):
        with self.assertRaisesRegex(ValueError, "did not pass"):
            self.check_runs([self.workflow_run(), self.workflow_run(conclusion="failure", run_attempt=2)])

    def test_pending_run_is_polled_until_success(self):
        pages = [[{"workflow_runs": [self.workflow_run(status="in_progress", conclusion=None)]}],
                 [{"workflow_runs": [self.workflow_run()]}]]
        with patch.object(RELEASE.subprocess, "run", side_effect=[
                types.SimpleNamespace(stdout=json.dumps(page)) for page in pages]), \
                patch.object(RELEASE.time, "sleep") as sleep, contextlib.redirect_stdout(io.StringIO()):
            RELEASE.wait_for_coverage("owner/repo", "abc", "main", 30)
            sleep.assert_called_once()

    def test_a_later_main_push_cannot_cancel_the_run_a_release_waits_for(self):
        workflow = (ROOT / ".github/workflows/coverage.yml").read_text()
        group = next(line for line in workflow.splitlines() if line.startswith("  group: "))
        self.assertIn("${{ github.ref }}-${{ github.event_name == 'pull_request' && 'pr' || github.sha }}", group)

    def test_a_run_of_the_same_commit_on_another_branch_cannot_cancel_the_run_a_release_waits_for(self):
        workflow = (ROOT / ".github/workflows/coverage.yml").read_text()
        group = next(line for line in workflow.splitlines() if line.startswith("  group: "))
        key = group.split("${{ github.workflow }}-", 1)[1]
        self.assertTrue(key.startswith("${{ github.ref }}-"), key)

    def test_default_wait_outlasts_coverage_and_fits_the_gate_job(self):
        release = (ROOT / ".github/workflows/release.yml").read_text()
        job = release.split("    name: Coverage commit gate\n", 1)[1].split("    steps:", 1)[0]
        minutes = int(next(line for line in job.splitlines() if "timeout-minutes:" in line).split(":")[1])
        with patch.object(RELEASE, "wait_for_coverage") as wait, \
                patch.object(RELEASE.sys, "argv", ["release-coverage.py", "--repository", "owner/repo",
                                                    "--sha", "abc", "--branch", "main"]):
            RELEASE.main()
        seconds = wait.call_args.args[3]
        self.assertGreaterEqual(seconds, 4 * 3600)
        self.assertLess(seconds, minutes * 60)
        self.assertLessEqual(minutes, 360)

    def test_api_error_fails_closed(self):
        with patch.object(RELEASE.subprocess, "run", side_effect=subprocess.CalledProcessError(1, "gh")), \
                self.assertRaises(subprocess.CalledProcessError):
            RELEASE.wait_for_coverage("owner/repo", "abc", "main", 0)

    def test_a_failed_query_is_retried_while_coverage_runs(self):
        pending = [{"workflow_runs": [self.workflow_run(status="in_progress", conclusion=None)]}]
        with patch.object(RELEASE.subprocess, "run", side_effect=[
                types.SimpleNamespace(stdout=json.dumps(pending)),
                subprocess.CalledProcessError(1, "gh", stderr="HTTP 502"),
                types.SimpleNamespace(stdout="not json"),
                types.SimpleNamespace(stdout=json.dumps([{"workflow_runs": [self.workflow_run()]}]))]), \
                patch.object(RELEASE.time, "sleep") as sleep, contextlib.redirect_stdout(io.StringIO()) as out:
            RELEASE.wait_for_coverage("owner/repo", "abc", "main", 300)
        self.assertEqual(sleep.call_count, 3)
        self.assertIn("HTTP 502", out.getvalue())

    def test_repeated_query_errors_fail_closed(self):
        with patch.object(RELEASE.subprocess, "run", side_effect=subprocess.CalledProcessError(1, "gh")) as run, \
                patch.object(RELEASE.time, "sleep"), contextlib.redirect_stdout(io.StringIO()), \
                self.assertRaises(subprocess.CalledProcessError):
            RELEASE.wait_for_coverage("owner/repo", "abc", "main", 3600, max_query_errors=3)
        self.assertEqual(run.call_count, 3)


    def test_a_query_error_does_not_extend_the_deadline(self):
        clock = [0.0]
        pending = [{"workflow_runs": [self.workflow_run(status="in_progress", conclusion=None)]}]
        with patch.object(RELEASE.subprocess, "run", side_effect=[
                types.SimpleNamespace(stdout=json.dumps(pending)),
                *[subprocess.CalledProcessError(1, "gh")] * 10]) as run, \
                patch.object(RELEASE.time, "monotonic", side_effect=lambda: clock[0]), \
                patch.object(RELEASE.time, "sleep", side_effect=lambda seconds: clock.__setitem__(0, clock[0] + seconds)), \
                contextlib.redirect_stdout(io.StringIO()), self.assertRaises(subprocess.CalledProcessError):
            RELEASE.wait_for_coverage("owner/repo", "abc", "main", 60)
        self.assertEqual(run.call_count, 3)
        self.assertEqual(clock[0], 60)

    def test_the_publish_recheck_can_retry_a_failed_query(self):
        release = (ROOT / ".github/workflows/release.yml").read_text()
        step = release.split("      - name: Recheck Coverage immediately before publishing\n", 1)[1].split("      - ", 1)[0]
        seconds = int(step.split("release-coverage.py --timeout ", 1)[1].split()[0])
        self.assertGreaterEqual(seconds, 60)
        self.assertLessEqual(seconds, 300)

if __name__ == "__main__":
    unittest.main()
