"""Tests for macOS & Windows desktop packaging scripts, manifests, and CI wiring (TOOTHPASTE-377, TOOTHPASTE-378)."""
from __future__ import annotations

import os
import plistlib
import shutil
import stat
import struct
import subprocess
import sys
import tempfile
import unittest
import xml.etree.ElementTree as ET
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
MACOS_DIR = ROOT / "desktop" / "macos"
WINDOWS_DIR = ROOT / "desktop" / "windows"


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
        self.assertNotIn("librsvg", staging_yml)
        self.assertNotIn("rsvg-convert", staging_yml)
        for needle in (
            "staging-desktop-macos:",
            "desktop/macos/package-macos.sh",
            "desktop/macos/verify-bundle.sh",
            "staging-desktop-macos-dmg",
        ):
            self.assertIn(needle, staging_yml)

    def test_macos_icon_script_uses_png_asset_with_sips_and_iconutil_only(self):
        icon_png = ROOT / "web" / "public" / "icon-512.png"
        self.assertTrue(icon_png.is_file(), "web/public/icon-512.png must exist")
        header = icon_png.read_bytes()[:24]
        self.assertEqual(header[:8], b"\x89PNG\r\n\x1a\n")
        width, height = struct.unpack(">II", header[16:24])
        self.assertEqual((width, height), (512, 512))

        build_icon = (MACOS_DIR / "build-icon.sh").read_text(encoding="utf-8")
        package_macos = (MACOS_DIR / "package-macos.sh").read_text(encoding="utf-8")
        self.assertIn("web/public/icon-512.png", package_macos)
        self.assertIn("web/public/icon-512.png", build_icon)
        self.assertIn("sips", build_icon)
        self.assertIn("iconutil", build_icon)
        for forbidden in ("rsvg-convert", "librsvg", "resvg", "qlmanage"):
            self.assertNotIn(forbidden, build_icon)
            self.assertNotIn(forbidden, package_macos)

    @unittest.skipUnless(sys.platform == "darwin", "sips, iconutil, and hdiutil require macOS")
    def test_package_macos_builds_valid_icns_app_and_dmg_without_rsvg(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp).resolve()
            dummy_bin = root / "tp-desktop"
            dummy_bin.write_bytes(b"#!/bin/sh\nexit 0\n")
            os.chmod(dummy_bin, 0o755)
            out_dir = root / "dist"
            env = {
                **os.environ,
                "PATH": "/usr/bin:/bin:/usr/sbin:/sbin",
            }
            pkg = subprocess.run(
                [
                    str(MACOS_DIR / "package-macos.sh"),
                    "--version",
                    "v0.1.0",
                    "--binary",
                    str(dummy_bin),
                    "--out-dir",
                    str(out_dir),
                    "--skip-sign",
                ],
                env=env,
                capture_output=True,
                text=True,
                timeout=60,
            )
            self.assertEqual(pkg.returncode, 0, f"package-macos.sh failed: {pkg.stdout}\n{pkg.stderr}")
            app = out_dir / "toothpaste.app"
            dmg = out_dir / "toothpaste-v0.1.0-macos-arm64.dmg"
            verify = subprocess.run(
                [
                    str(MACOS_DIR / "verify-bundle.sh"),
                    str(app),
                    str(dmg),
                    "--expected-version",
                    "v0.1.0",
                    "--structure-only",
                ],
                env=env,
                capture_output=True,
                text=True,
                timeout=30,
            )
            self.assertEqual(verify.returncode, 0, f"verify-bundle.sh failed: {verify.stdout}\n{verify.stderr}")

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
            tarball = root / "toothpaste-0.1.0-macos-arm64.app.tar.gz"
            subprocess.run(
                ["tar", "-C", str(root), "-czf", str(tarball), "toothpaste.app"],
                check=True,
                capture_output=True,
                timeout=30,
            )

            ok = subprocess.run(
                [
                    verify,
                    str(app),
                    str(dmg),
                    "--tarball",
                    str(tarball),
                    "--expected-version",
                    "v0.1.0",
                    "--structure-only",
                ],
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


class TestDesktopWindowsPackaging(unittest.TestCase):
    def test_wxs_manifest_is_valid_xml_with_per_user_msi_metadata(self):
        wxs_path = WINDOWS_DIR / "toothpaste.wxs"
        self.assertTrue(wxs_path.is_file(), "desktop/windows/toothpaste.wxs must exist")
        tree = ET.parse(wxs_path)
        root = tree.getroot()
        ns = {"w": "http://schemas.microsoft.com/wix/2006/wi"}
        self.assertEqual(root.tag, f"{{{ns['w']}}}Wix")

        product = root.find("w:Product", ns)
        self.assertIsNotNone(product)
        assert product is not None
        self.assertEqual(product.attrib["Name"], "toothpaste")
        self.assertEqual(product.attrib["Manufacturer"], "toothpaste")
        self.assertEqual(product.attrib["Version"], "$(var.ProductVersion)")
        self.assertTrue(product.attrib["UpgradeCode"].strip())

        package = product.find("w:Package", ns)
        self.assertIsNotNone(package)
        assert package is not None
        self.assertEqual(package.attrib["InstallScope"], "perUser")
        self.assertEqual(package.attrib["Compressed"], "yes")
        self.assertNotIn("Platform", package.attrib)

        self.assertIsNotNone(product.find("w:MajorUpgrade", ns))
        self.assertIsNotNone(product.find("w:MediaTemplate", ns))
        icon = product.find("w:Icon", ns)
        self.assertIsNotNone(icon)
        assert icon is not None
        self.assertEqual(icon.attrib["Id"], "AppIcon.ico")

        files = [el.attrib.get("Name") for el in product.findall(".//w:File", ns)]
        self.assertIn("tp-desktop.exe", files)
        self.assertIn("LICENSE", files)

        shortcuts = product.findall(".//w:Shortcut", ns)
        self.assertTrue(any(s.attrib.get("Name") == "toothpaste" for s in shortcuts))

        # Per-user MSI components must use HKCU RegistryValue KeyPath (ICE38) and RemoveFolder (ICE64).
        reg_keys = product.findall(".//w:RegistryValue[@KeyPath='yes']", ns)
        self.assertGreaterEqual(len(reg_keys), 2)
        for reg in reg_keys:
            self.assertEqual(reg.attrib.get("Root"), "HKCU")
        self.assertGreaterEqual(len(product.findall(".//w:RemoveFolder[@On='uninstall']", ns)), 3)

    def test_windows_packaging_and_verify_scripts_exist_with_expected_controls(self):
        pkg = (WINDOWS_DIR / "package-windows.ps1").read_text(encoding="utf-8")
        verify = (WINDOWS_DIR / "verify-package.ps1").read_text(encoding="utf-8")

        for needle in (
            "x86_64-pc-windows-msvc",
            "TP_APP_VERSION",
            "TP_WRITE_ICON_PATH",
            "Compress-Archive",
            "candle.exe",
            "light.exe",
            "toothpaste.wxs",
            "[switch]$SkipMsi",
            "[switch]$SkipZip",
        ):
            self.assertIn(needle, pkg)

        for needle in (
            "toothpaste/tp-desktop.exe",
            "toothpaste/LICENSE",
            "ExpectedSubsystem",
            "FileVersionInfo",
            "WindowsInstaller.Installer",
            "ProductName",
            "ProductVersion",
        ):
            self.assertIn(needle, verify)

    def test_tp_desktop_configures_windows_subsystem_and_build_rs(self):
        main_rs = (ROOT / "desktop" / "crates" / "tp-desktop" / "src" / "main.rs").read_text(encoding="utf-8")
        self.assertIn('#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]', main_rs)

        build_rs = (ROOT / "desktop" / "crates" / "tp-desktop" / "build.rs").read_text(encoding="utf-8")
        for needle in (
            "web/public/icon.svg",
            "TP_APP_VERSION",
            "winresource::WindowsResource",
            "ProductName",
            "FileVersion",
            "ProductVersion",
        ):
            self.assertIn(needle, build_rs)

    def test_staging_ci_tests_and_packages_windows_desktop(self):
        staging_yml = (ROOT / ".github" / "workflows" / "staging-ci.yml").read_text(encoding="utf-8")
        self.assertNotIn("cargo check --workspace --target x86_64-pc-windows-msvc", staging_yml)
        self.assertNotIn("cargo check --workspace --target aarch64-apple-darwin", staging_yml)
        for needle in (
            "staging-desktop-windows:",
            "runs-on: windows-latest",
            "cargo test --workspace --target x86_64-pc-windows-msvc",
            "desktop/windows/package-windows.ps1",
            "desktop/windows/verify-package.ps1",
            "staging-desktop-windows-packages",
        ):
            self.assertIn(needle, staging_yml)


if __name__ == "__main__":
    unittest.main()
