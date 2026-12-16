#!/usr/bin/env bash
# Generate macOS AppIcon.icns from a PNG source (default: web/public/icon-512.png)
# using built-in macOS tools (sips and iconutil) without external rasterizers.
# Usage: desktop/macos/build-icon.sh [input.png] [output.icns]
set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "$0")" && pwd)"
ROOT="$(cd "$SCRIPT_DIR/../.." && pwd)"

PNG_PATH="${1:-$ROOT/web/public/icon-512.png}"
OUT_ICNS="${2:-$ROOT/desktop/dist/AppIcon.icns}"

if [ "$(uname -s)" != "Darwin" ]; then
  echo "build-icon.sh requires macOS (sips and iconutil)." >&2
  exit 1
fi

if [ ! -f "$PNG_PATH" ]; then
  echo "PNG icon not found: $PNG_PATH" >&2
  exit 1
fi

for tool in sips iconutil; do
  if ! command -v "$tool" >/dev/null 2>&1; then
    echo "Required macOS tool not found: $tool" >&2
    exit 1
  fi
done

TMP_DIR="$(mktemp -d "${TMPDIR:-/tmp}/tp-icon.XXXXXX")"
trap 'rm -rf "$TMP_DIR"' EXIT

ICONSET_DIR="$TMP_DIR/AppIcon.iconset"
mkdir -p "$ICONSET_DIR" "$(dirname "$OUT_ICNS")"

resize_icon() {
  local px="$1"
  local name="$2"
  sips -s format png -z "$px" "$px" "$PNG_PATH" --out "$ICONSET_DIR/$name" >/dev/null
}

resize_icon 16   "icon_16x16.png"
resize_icon 32   "icon_16x16@2x.png"
resize_icon 32   "icon_32x32.png"
resize_icon 64   "icon_32x32@2x.png"
resize_icon 128  "icon_128x128.png"
resize_icon 256  "icon_128x128@2x.png"
resize_icon 256  "icon_256x256.png"
resize_icon 512  "icon_256x256@2x.png"
resize_icon 512  "icon_512x512.png"
resize_icon 1024 "icon_512x512@2x.png"

iconutil -c icns "$ICONSET_DIR" -o "$OUT_ICNS"

if [ ! -s "$OUT_ICNS" ]; then
  echo "iconutil failed to create $OUT_ICNS" >&2
  exit 1
fi

echo "Built icon: $OUT_ICNS"
