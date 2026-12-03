"""The Robolectric fetch must put a jar where Robolectric looks only after both SHA-512 checks pass."""

import hashlib
import os
from pathlib import Path
import subprocess
import tempfile
import unittest


SCRIPT = Path(__file__).with_name("fetch-robolectric-jars.sh")
ARTIFACT = "org/robolectric/android-all-instrumented"
VERSION = "0-synthetic-test"
NAME = f"android-all-instrumented-{VERSION}"


class FetchRobolectricJarsTests(unittest.TestCase):
    def setUp(self):
        self.directory = tempfile.TemporaryDirectory()
        root = Path(self.directory.name)
        self.remote = root / "remote"
        self.local = root / "local"
        self.published = self.remote / ARTIFACT / VERSION
        self.published.mkdir(parents=True)
        for suffix, body in [(".jar", b"synthetic jar"), (".pom", b"synthetic pom")]:
            (self.published / f"{NAME}{suffix}").write_bytes(body)
            digest = hashlib.sha512(body).hexdigest()
            (self.published / f"{NAME}{suffix}.sha512").write_text(digest + "\n")

    def tearDown(self):
        self.directory.cleanup()

    def run_script(self):
        env = dict(os.environ, ROBOLECTRIC_REPO=str(self.local), MAVEN_URL=self.remote.as_uri())
        return subprocess.run(["bash", str(SCRIPT), VERSION], env=env, capture_output=True, text=True, check=False)

    def installed(self):
        return self.local / ARTIFACT / VERSION

    def staging_left(self):
        return list((self.local / ARTIFACT).glob(".staging.*"))

    def test_good_files_land_with_the_jar(self):
        result = self.run_script()
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertEqual(sorted(p.name for p in self.installed().iterdir()),
                         sorted([f"{NAME}.jar", f"{NAME}.jar.sha512", f"{NAME}.pom", f"{NAME}.pom.sha512"]))
        self.assertEqual(self.staging_left(), [])
        self.assertIn("present", self.run_script().stdout)

    def test_bad_jar_digest_leaves_no_jar(self):
        (self.published / f"{NAME}.jar.sha512").write_text("0" * 128 + "\n")
        self.assertNotEqual(self.run_script().returncode, 0)
        self.assertFalse((self.installed() / f"{NAME}.jar").exists())
        self.assertEqual(self.staging_left(), [])

    def test_bad_pom_digest_leaves_no_jar(self):
        (self.published / f"{NAME}.pom.sha512").write_text("0" * 128 + "\n")
        self.assertNotEqual(self.run_script().returncode, 0)
        self.assertFalse((self.installed() / f"{NAME}.jar").exists())
        self.assertEqual(self.staging_left(), [])

    def test_missing_file_leaves_no_jar(self):
        (self.published / f"{NAME}.pom").unlink()
        self.assertNotEqual(self.run_script().returncode, 0)
        self.assertFalse((self.installed() / f"{NAME}.jar").exists())
        self.assertEqual(self.staging_left(), [])


if __name__ == "__main__":
    unittest.main()
