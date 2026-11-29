"""The APK check of the Android app (16 KB pages, size budget) on synthetic APKs, with no Android build."""

from __future__ import annotations

import os
from pathlib import Path
import struct
import subprocess
import tempfile
import unittest
import zipfile

REPO = Path(__file__).resolve().parent.parent
CHECK = REPO / "scripts/check-android-apk.sh"
SDK = Path(os.environ.get("ANDROID_HOME") or Path.home() / "Android/Sdk")
PT_LOAD = 1
MIB = 1024 * 1024


def newest(paths: list[Path]) -> Path | None:
    """The path with the highest version, as `sort -V` in the script picks it."""
    return max(paths, key=lambda path: [int(part) for part in path.name.split(".") if part.isdigit()], default=None)


BUILD_TOOLS = newest([tools for tools in SDK.glob("build-tools/*") if (tools / "zipalign").exists()])
ZIPALIGN = BUILD_TOOLS / "zipalign" if BUILD_TOOLS else None
NDK = Path(os.environ["ANDROID_NDK_HOME"]) if os.environ.get("ANDROID_NDK_HOME") else newest(list(SDK.glob("ndk/*")))
READELF = next(iter(NDK.glob("toolchains/llvm/prebuilt/*/bin/llvm-readelf")), None) if NDK else None


def elf(alignments: list[int], size: int = 0) -> bytes:
    """A 64-bit shared object header with one PT_LOAD for each alignment; `size` pads it with zeros."""
    count = len(alignments)
    header = struct.pack(
        "<4sBBBBB7xHHIQQQIHHHHHH",
        b"\x7fELF", 2, 1, 1, 0, 0,  # ELF64, little endian, version 1, System V
        3, 183, 1, 0, 64, 0, 0,  # ET_DYN, EM_AARCH64, version, entry, phoff, shoff, flags
        64, 56, count, 64, 0, 0,  # ehsize, phentsize, phnum, shentsize, shnum, shstrndx
    )
    phdrs = b"".join(struct.pack("<IIQQQQQQ", PT_LOAD, 5, 0, 0, 0, 64, 64, align) for align in alignments)
    body = header + phdrs
    return body + bytes(max(0, size - len(body)))


def run_check(apk: Path, **env: str) -> subprocess.CompletedProcess:
    environ = {**os.environ, "ANDROID_HOME": str(SDK), "ANDROID_NDK_HOME": str(NDK), **env}
    return subprocess.run([str(CHECK), str(apk)], text=True, capture_output=True, env=environ, check=False)


@unittest.skipUnless(ZIPALIGN and READELF, "the APK check needs zipalign (Android SDK) and llvm-readelf (NDK)")
class CheckAndroidApk(unittest.TestCase):
    def setUp(self) -> None:
        directory = tempfile.TemporaryDirectory()
        self.addCleanup(directory.cleanup)
        self.temp = Path(directory.name)

    def apk(self, entries: dict[str, bytes], *, align: bool = True) -> Path:
        raw = self.temp / "raw.apk"
        with zipfile.ZipFile(raw, "w") as archive:
            for name, data in entries.items():
                archive.writestr(name, data, compress_type=zipfile.ZIP_STORED)
        if not align:
            return raw
        out = self.temp / "app.apk"
        out.unlink(missing_ok=True)
        result = subprocess.run([str(ZIPALIGN), "-P", "16", "4", str(raw), str(out)], capture_output=True, text=True, check=False)
        self.assertEqual(result.returncode, 0, result.stderr)
        return out

    def good_libs(self) -> dict[str, bytes]:
        return {
            "AndroidManifest.xml": b"<manifest/>",
            "lib/arm64-v8a/libteams_mobile.so": elf([0x4000, 0x4000]),
            "lib/x86_64/libteams_mobile.so": elf([0x4000, 0x10000]),
        }

    def test_an_aligned_apk_in_the_budget_passes(self) -> None:
        result = run_check(self.apk(self.good_libs()))
        self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
        self.assertIn("lib/arm64-v8a/libteams_mobile.so has 16 KB LOAD segments", result.stdout)
        self.assertIn("lib/x86_64/libteams_mobile.so has 16 KB LOAD segments", result.stdout)

    def test_a_library_with_4_kb_pages_fails_and_is_named(self) -> None:
        result = run_check(self.apk({**self.good_libs(), "lib/arm64-v8a/libold.so": elf([0x4000, 0x1000])}))
        self.assertEqual(result.returncode, 1)
        self.assertIn("FAIL: lib/arm64-v8a/libold.so: LOAD segments aligned below 16 KB (0x1000 )", result.stderr)
        self.assertNotIn("libteams_mobile.so: LOAD", result.stderr)

    def test_a_library_that_is_not_elf_fails_and_is_named(self) -> None:
        result = run_check(self.apk({**self.good_libs(), "lib/arm64-v8a/libjunk.so": b"not an ELF file"}))
        self.assertEqual(result.returncode, 1)
        self.assertIn("FAIL: lib/arm64-v8a/libjunk.so: not a readable ELF file", result.stderr)
        self.assertNotIn("libjunk.so has 16 KB", result.stdout)

    def test_a_library_with_no_load_segment_fails_and_is_named(self) -> None:
        result = run_check(self.apk({**self.good_libs(), "lib/arm64-v8a/libempty.so": elf([])}))
        self.assertEqual(result.returncode, 1)
        self.assertIn("FAIL: lib/arm64-v8a/libempty.so: no LOAD segment", result.stderr)

    def test_a_library_that_is_not_zip_aligned_fails(self) -> None:
        entries = {"lib/arm64-v8a/libteams_mobile.so": elf([0x4000])}
        result = run_check(self.apk(entries, align=False))
        self.assertEqual(result.returncode, 1)
        self.assertIn("FAIL: zipalign -c -P 16 4: these entries are not aligned", result.stderr)
        self.assertIn("lib/arm64-v8a/libteams_mobile.so (BAD", result.stderr)

    def test_another_entry_that_is_not_aligned_is_named_and_not_called_a_library(self) -> None:
        # the stored manifest starts at byte 49 (a 30-byte local header and its 19-byte name), not on 4 bytes
        result = run_check(self.apk({"AndroidManifest.xml": b"<manifest/>"}, align=False))
        self.assertEqual(result.returncode, 1)
        self.assertIn("AndroidManifest.xml (BAD - 1)", result.stderr)
        self.assertNotIn("native libraries in the APK are not", result.stderr)

    def test_a_file_that_is_not_a_zip_is_a_usage_error_with_one_message(self) -> None:
        apk = self.temp / "notzip.apk"
        apk.write_bytes(b"not a zip")
        result = run_check(apk)
        self.assertEqual(result.returncode, 2)
        self.assertEqual(result.stderr, f"not an APK (not a zip): {apk}\n")
        self.assertEqual(result.stdout, "")

    def test_an_apk_over_its_budget_fails(self) -> None:
        result = run_check(self.apk({**self.good_libs(), "assets/pad.bin": os.urandom(2 * MIB)}), APK_BUDGET_MB="1")
        self.assertEqual(result.returncode, 1)
        self.assertIn("FAIL: the APK is over its budget of 1 MiB", result.stderr)

    def test_a_library_over_its_budget_fails_and_is_named(self) -> None:
        entries = {**self.good_libs(), "lib/x86_64/libteams_mobile.so": elf([0x4000], size=2 * MIB)}
        result = run_check(self.apk(entries), LIB_BUDGET_MB="1")
        self.assertEqual(result.returncode, 1)
        self.assertIn("FAIL: lib/x86_64/libteams_mobile.so is over its budget of 1 MiB", result.stderr)
        self.assertNotIn("arm64-v8a/libteams_mobile.so is over", result.stderr)

    def test_an_apk_with_no_library_fails(self) -> None:
        result = run_check(self.apk({"AndroidManifest.xml": b"<manifest/>"}))
        self.assertEqual(result.returncode, 1)
        self.assertIn("FAIL: the APK holds no native library", result.stderr)

    def test_a_missing_apk_is_a_usage_error(self) -> None:
        result = run_check(self.temp / "none.apk")
        self.assertEqual(result.returncode, 2)
        self.assertIn("no APK at", result.stderr)


if __name__ == "__main__":
    unittest.main()
