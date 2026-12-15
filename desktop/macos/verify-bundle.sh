#!/usr/bin/env bash
# Verify a packaged macOS toothpaste.app bundle (and optional .dmg).
# Usage:
#   desktop/macos/verify-bundle.sh <path/to/toothpaste.app> [path/to/toothpaste.dmg] \
#     [--tarball <path/to/toothpaste.app.tar.gz>] [--expected-version <ver>] [--expected-arch <arch>]
set -euo pipefail

APP_DIR=""
DMG_PATH=""
TARBALL_PATH=""
EXPECTED_VERSION=""
EXPECTED_ARCH=""
STRUCTURE_ONLY=0

while [ $# -gt 0 ]; do
  case "$1" in
    --tarball)
      TARBALL_PATH="${2:?--tarball requires a value}"
      shift 2
      ;;
    --expected-version)
      EXPECTED_VERSION="${2:?--expected-version requires a value}"
      shift 2
      ;;
    --expected-arch)
      EXPECTED_ARCH="${2:?--expected-arch requires a value}"
      shift 2
      ;;
    --structure-only)
      STRUCTURE_ONLY=1
      shift
      ;;
    -h|--help)
      sed -n '2,5p' "$0"
      exit 0
      ;;
    -*)
      echo "Unknown option: $1" >&2
      exit 2
      ;;
    *)
      if [ -z "$APP_DIR" ]; then
        APP_DIR="$1"
      elif [ -z "$DMG_PATH" ]; then
        DMG_PATH="$1"
      else
        echo "Unexpected extra argument: $1" >&2
        exit 2
      fi
      shift
      ;;
  esac
done

if [ -z "$APP_DIR" ]; then
  echo "Usage: verify-bundle.sh <path/to/toothpaste.app> [path/to/toothpaste.dmg] [--expected-version <ver>] [--expected-arch <arch>]" >&2
  exit 2
fi

PLIST="$APP_DIR/Contents/Info.plist"
BIN="$APP_DIR/Contents/MacOS/tp-desktop"
ICNS="$APP_DIR/Contents/Resources/AppIcon.icns"

if [ ! -d "$APP_DIR" ]; then
  echo "App bundle directory not found: $APP_DIR" >&2
  exit 1
fi
if [ ! -f "$PLIST" ]; then
  echo "Missing Info.plist: $PLIST" >&2
  exit 1
fi
if [ ! -x "$BIN" ]; then
  echo "Missing or non-executable binary: $BIN" >&2
  exit 1
fi
if [ ! -s "$ICNS" ]; then
  echo "Missing or empty AppIcon.icns: $ICNS" >&2
  exit 1
fi

if command -v plutil >/dev/null 2>&1; then
  plutil -lint "$PLIST"
fi

python3 - "$PLIST" "$ICNS" "$EXPECTED_VERSION" <<'PY'
import plistlib, sys

plist_path, icns_path, expected_version = sys.argv[1], sys.argv[2], sys.argv[3]

with open(plist_path, "rb") as f:
    plist = plistlib.load(f)

expected_fields = {
    "CFBundleExecutable": "tp-desktop",
    "CFBundleIdentifier": "dev.toothpaste.desktop",
    "CFBundleIconFile": "AppIcon",
    "CFBundlePackageType": "APPL",
    "CFBundleName": "toothpaste",
    "CFBundleDisplayName": "toothpaste",
}
for key, want in expected_fields.items():
    got = plist.get(key)
    if got != want:
        raise SystemExit(f"Info.plist {key}: expected {want!r}, got {got!r}")

if plist.get("NSHighResolutionCapable") is not True:
    raise SystemExit("Info.plist NSHighResolutionCapable must be true")

short_ver = str(plist.get("CFBundleShortVersionString") or "").strip()
bundle_ver = str(plist.get("CFBundleVersion") or "").strip()
if not short_ver or not bundle_ver:
    raise SystemExit("Info.plist CFBundleShortVersionString and CFBundleVersion must be non-empty")

if expected_version:
    want_ver = expected_version.removeprefix("v")
    if short_ver != want_ver:
        raise SystemExit(f"Info.plist CFBundleShortVersionString: expected {want_ver!r}, got {short_ver!r}")
    if bundle_ver != want_ver:
        raise SystemExit(f"Info.plist CFBundleVersion: expected {want_ver!r}, got {bundle_ver!r}")

with open(icns_path, "rb") as f:
    magic = f.read(4)
if magic != b"icns":
    raise SystemExit(f"AppIcon.icns invalid header: expected b'icns', got {magic!r}")
PY

if [ "$STRUCTURE_ONLY" -eq 0 ] && [ "$(uname -s)" = "Darwin" ]; then
  codesign --verify --deep --strict "$APP_DIR"
  if [ -n "$EXPECTED_ARCH" ]; then
    ARCHS="$(lipo -archs "$BIN")"
    case " $ARCHS " in
      *" $EXPECTED_ARCH "*) ;;
      *)
        echo "Binary architecture mismatch: expected '$EXPECTED_ARCH', got '$ARCHS'" >&2
        exit 1
        ;;
    esac
  fi
fi

if [ -n "$DMG_PATH" ]; then
  if [ ! -s "$DMG_PATH" ]; then
    echo "DMG file missing or empty: $DMG_PATH" >&2
    exit 1
  fi
  if [ "$STRUCTURE_ONLY" -eq 0 ] && [ "$(uname -s)" = "Darwin" ]; then
    hdiutil verify "$DMG_PATH"
    MNT_DIR="$(mktemp -d "${TMPDIR:-/tmp}/tp-dmg-verify.XXXXXX")"
    cleanup_mnt() {
      hdiutil detach "$MNT_DIR" -force >/dev/null 2>&1 || true
      rm -rf "$MNT_DIR"
    }
    trap cleanup_mnt EXIT

    hdiutil attach -nobrowse -readonly -mountpoint "$MNT_DIR" "$DMG_PATH" >/dev/null
    test -x "$MNT_DIR/toothpaste.app/Contents/MacOS/tp-desktop"
    test -f "$MNT_DIR/toothpaste.app/Contents/Info.plist"
    test -s "$MNT_DIR/toothpaste.app/Contents/Resources/AppIcon.icns"
    test -L "$MNT_DIR/Applications"
    LINK_TARGET="$(readlink "$MNT_DIR/Applications")"
    if [ "$LINK_TARGET" != "/Applications" ]; then
      echo "DMG Applications symlink points to '$LINK_TARGET', expected '/Applications'" >&2
      exit 1
    fi
    cleanup_mnt
    trap - EXIT
  fi
fi

if [ -n "$TARBALL_PATH" ]; then
  if [ ! -s "$TARBALL_PATH" ]; then
    echo "App tarball missing or empty: $TARBALL_PATH" >&2
    exit 1
  fi
  TAR_LIST="$(tar -tzf "$TARBALL_PATH")"
  for expected_entry in \
    "toothpaste.app/Contents/MacOS/tp-desktop" \
    "toothpaste.app/Contents/Info.plist" \
    "toothpaste.app/Contents/Resources/AppIcon.icns"; do
    if ! printf '%s\n' "$TAR_LIST" | grep -qx "$expected_entry"; then
      echo "App tarball missing expected entry '$expected_entry': $TARBALL_PATH" >&2
      exit 1
    fi
  done
fi

echo "Verified macOS bundle: $APP_DIR${DMG_PATH:+ and $DMG_PATH}${TARBALL_PATH:+ and $TARBALL_PATH}"
