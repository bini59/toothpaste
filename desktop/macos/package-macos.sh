#!/usr/bin/env bash
# Package desktop/ as a macOS .app bundle and .dmg disk image.
# Usage:
#   desktop/macos/package-macos.sh [options]
#     --version <ver>     App/release version (e.g. v1.2.3 or 0.1.0)
#     --target <triple>   Rust target triple (default: aarch64-apple-darwin)
#     --profile <name>    Cargo profile: release (default) or dev
#     --binary <path>     Use a prebuilt tp-desktop binary instead of cargo build
#     --out-dir <dir>     Output directory (default: desktop/dist)
#     --skip-dmg          Build toothpaste.app only, skip .dmg creation
#     --skip-tar          Skip .app.tar.gz creation (used for in-app updates)
#     --skip-sign         Skip ad-hoc codesign
set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "$0")" && pwd)"
ROOT="$(cd "$SCRIPT_DIR/../.." && pwd)"

VERSION=""
TARGET="aarch64-apple-darwin"
PROFILE="release"
BINARY_PATH=""
OUT_DIR="$ROOT/desktop/dist"
SKIP_DMG=0
SKIP_TAR=0
SKIP_SIGN=0

while [ $# -gt 0 ]; do
  case "$1" in
    --version)
      VERSION="${2:?--version requires a value}"
      shift 2
      ;;
    --target)
      TARGET="${2:?--target requires a value}"
      shift 2
      ;;
    --profile)
      PROFILE="${2:?--profile requires a value}"
      shift 2
      ;;
    --binary)
      BINARY_PATH="${2:?--binary requires a value}"
      shift 2
      ;;
    --out-dir)
      OUT_DIR="${2:?--out-dir requires a value}"
      shift 2
      ;;
    --skip-dmg)
      SKIP_DMG=1
      shift
      ;;
    --skip-tar)
      SKIP_TAR=1
      shift
      ;;
    --skip-sign)
      SKIP_SIGN=1
      shift
      ;;
    -h|--help)
      sed -n '2,12p' "$0"
      exit 0
      ;;
    *)
      echo "Unknown argument: $1" >&2
      exit 2
      ;;
  esac
done

if [ "$(uname -s)" != "Darwin" ]; then
  echo "package-macos.sh requires macOS." >&2
  exit 1
fi

if [ "$PROFILE" != "release" ] && [ "$PROFILE" != "dev" ]; then
  echo "Unsupported --profile: $PROFILE (expected 'release' or 'dev')" >&2
  exit 2
fi

if [ -z "$VERSION" ]; then
  VERSION="$(python3 - "$ROOT/desktop/Cargo.toml" <<'PY'
import re, sys
text = open(sys.argv[1], encoding="utf-8").read()
m = re.search(r'(?ms)^\[workspace\.package\]\s*(?:^[^\[]*?\n)*?^version\s*=\s*"([^"]+)"', text)
if not m:
    raise SystemExit("Could not find [workspace.package] version in desktop/Cargo.toml")
print(m.group(1))
PY
)"
fi

BUNDLE_VERSION="${VERSION#v}"
if [ -z "$BUNDLE_VERSION" ]; then
  echo "Invalid --version: '$VERSION'" >&2
  exit 2
fi

case "$TARGET" in
  aarch64-apple-darwin) ARCH_LABEL="arm64" ;;
  x86_64-apple-darwin)  ARCH_LABEL="x64" ;;
  *)                    ARCH_LABEL="$TARGET" ;;
esac

if [ -z "$BINARY_PATH" ]; then
  echo "Building tp-desktop ($PROFILE, target=$TARGET, TP_RELEASE_VERSION=$VERSION)..."
  CARGO_ARGS=(build --manifest-path "$ROOT/desktop/Cargo.toml" -p tp-desktop --target "$TARGET")
  if [ "$PROFILE" = "release" ]; then
    CARGO_ARGS+=(--release)
    BIN_SUBDIR="release"
  else
    BIN_SUBDIR="debug"
  fi
  TP_RELEASE_VERSION="$VERSION" TP_APP_VERSION="$VERSION" cargo "${CARGO_ARGS[@]}"
  BINARY_PATH="$ROOT/desktop/target/$TARGET/$BIN_SUBDIR/tp-desktop"
fi

if [ ! -x "$BINARY_PATH" ]; then
  echo "Built binary not found or not executable: $BINARY_PATH" >&2
  exit 1
fi

mkdir -p "$OUT_DIR"
APP_DIR="$OUT_DIR/toothpaste.app"
rm -rf "$APP_DIR"
mkdir -p "$APP_DIR/Contents/MacOS" "$APP_DIR/Contents/Resources"

cp "$BINARY_PATH" "$APP_DIR/Contents/MacOS/tp-desktop"
chmod 0755 "$APP_DIR/Contents/MacOS/tp-desktop"

"$SCRIPT_DIR/build-icon.sh" "$ROOT/web/public/icon-512.png" "$APP_DIR/Contents/Resources/AppIcon.icns"

python3 - "$SCRIPT_DIR/Info.plist" "$APP_DIR/Contents/Info.plist" "$BUNDLE_VERSION" <<'PY'
import plistlib, sys
src, dst, ver = sys.argv[1], sys.argv[2], sys.argv[3]
with open(src, "rb") as f:
    plist = plistlib.load(f)
plist["CFBundleShortVersionString"] = ver
plist["CFBundleVersion"] = ver
with open(dst, "wb") as f:
    plistlib.dump(plist, f, fmt=plistlib.FMT_XML, sort_keys=True)
PY

if [ "$SKIP_SIGN" -eq 0 ]; then
  codesign --force --deep --sign - "$APP_DIR"
fi

echo "Packaged app bundle: $APP_DIR"

if [ "$SKIP_TAR" -eq 0 ]; then
  TARBALL_PATH="$OUT_DIR/toothpaste-${VERSION}-macos-${ARCH_LABEL}.app.tar.gz"
  rm -f "$TARBALL_PATH"
  COPYFILE_DISABLE=1 tar -C "$OUT_DIR" -czf "$TARBALL_PATH" toothpaste.app
  echo "Packaged app tarball: $TARBALL_PATH"
fi

if [ "$SKIP_DMG" -eq 0 ]; then
  DMG_PATH="$OUT_DIR/toothpaste-${VERSION}-macos-${ARCH_LABEL}.dmg"
  STAGE_DIR="$(mktemp -d "${TMPDIR:-/tmp}/tp-dmg-stage.XXXXXX")"
  trap 'rm -rf "$STAGE_DIR"' EXIT

  ditto "$APP_DIR" "$STAGE_DIR/toothpaste.app"
  ln -s /Applications "$STAGE_DIR/Applications"

  rm -f "$DMG_PATH"
  hdiutil create \
    -volname "toothpaste" \
    -srcfolder "$STAGE_DIR" \
    -ov \
    -format UDZO \
    "$DMG_PATH"

  echo "Packaged DMG: $DMG_PATH"
fi
