"""Tests for macOS .app/.dmg desktop packaging scripts, Info.plist, and CI wiring (TOOTHPASTE-377)."""
from __future__ import annotations

import os
import plistlib
import shutil
import stat
import subprocess
import tempfile
import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
MACOS_DIR = ROOT / "desktop" / "macos"


class TestDesktopMacosPackaging(unittest.TestCase):
    def test_info_plist_has_required_bundle_metadata(self):
        plist_path = MACOS_DIR / "Info.plist"
        self.assertTrue(plist_path.is_file(), "desktop/macos/Info.plist must exist")
        with plist_path.open("rb") as f:
            plist = plistlib.load(f)
        self.assertEqual(plist["CFBundleExecutable"], "tp-desktop")
        self.assertEqual(plist["CFBundleIdentifier"], "dev.toothpaste.desktop")
        self.assertEqual(plist["CFBundleIconFile"], "AppIcon")
        self.assertEqual(plist["CFBundlePackageType"], "APPL")
        self.assertEqual(plist["CFBundleName"], "toothpaste")
        self.assertEqual(plist["CFBundleDisplayName"], "toothpaste")
        self.assertTrue(plist["NSHighResolutionCapable"])
        self.assertTrue(str(plist["CFBundleShortVersionString"]).strip())
        self.assertTrue(str(plist["CFBundleVersion"]).strip())
        self.assertTrue(str(plist["LSMinimumSystemVersion"]).strip())

    def test_packaging_scripts_are_executable_and_valid_bash(self):
        for name in ("build-icon.sh", "package-macos.sh", "verify-bundle.sh"):
            script = MACOS_DIR / name
            self.assertTrue(script.is_file(), f"missing {script}")
            mode = script.stat().st_mode
            self.assertTrue(mode & stat.S_IXUSR, f"{script} must be executable")
            res = subprocess.run(["bash", "-n", str(script)], capture_output=True, text=True, timeout=15)
            self.assertEqual(res.returncode, 0, f"bash -n failed for {name}: {res.stderr}")

    def test_staging_ci_packages_and_verifies_macos_bundle(self):
        staging_yml = (ROOT / ".github" / "workflows" / "staging-ci.yml").read_text(encoding="utf-8")
        for needle in (
            "staging-desktop-macos:",
            "desktop/macos/package-macos.sh",
            "desktop/macos/verify-bundle.sh",
            "staging-desktop-macos-dmg",
        ):
            self.assertIn(needle, staging_yml)

    def test_verify_bundle_validates_structure_and_rejects_broken_bundles(self):
        verify = str(MACOS_DIR / "verify-bundle.sh")
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp).resolve()
            app = root / "toothpaste.app"
            macos = app / "Contents" / "MacOS"
            resources = app / "Contents" / "Resources"
            macos.mkdir(parents=True)
            resources.mkdir(parents=True)

            shutil.copy2(MACOS_DIR / "Info.plist", app / "Contents" / "Info.plist")
            binary = macos / "tp-desktop"
            binary.write_bytes(b"#!/bin/sh\nexit 0\n")
            os.chmod(binary, 0o755)
            icns = resources / "AppIcon.icns"
            icns.write_bytes(b"icns\x00\x00\x00\x08")
            dmg = root / "toothpaste-0.1.0-macos-arm64.dmg"
            dmg.write_bytes(b"dummy-dmg-content")

            ok = subprocess.run(
                [verify, str(app), str(dmg), "--expected-version", "v0.1.0", "--structure-only"],
                capture_output=True,
                text=True,
                timeout=30,
            )
            self.assertEqual(ok.returncode, 0, f"expected valid bundle to pass: {ok.stdout}\n{ok.stderr}")

            bad_ver = subprocess.run(
                [verify, str(app), "--expected-version", "v9.9.9", "--structure-only"],
                capture_output=True,
                text=True,
                timeout=30,
            )
            self.assertNotEqual(bad_ver.returncode, 0)
            self.assertIn("CFBundleShortVersionString", bad_ver.stderr)

            icns.write_bytes(b"PNG!")
            bad_icns = subprocess.run(
                [verify, str(app), "--structure-only"],
                capture_output=True,
                text=True,
                timeout=30,
            )
            self.assertNotEqual(bad_icns.returncode, 0)
            self.assertIn("AppIcon.icns", bad_icns.stderr)

            icns.write_bytes(b"icns\x00\x00\x00\x08")
            os.chmod(binary, 0o644)
            bad_exec = subprocess.run(
                [verify, str(app), "--structure-only"],
                capture_output=True,
                text=True,
                timeout=30,
            )
            self.assertNotEqual(bad_exec.returncode, 0)
            self.assertIn("non-executable", bad_exec.stderr)


if __name__ == "__main__":
    unittest.main()
