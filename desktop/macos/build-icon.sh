#!/usr/bin/env bash
# Generate macOS AppIcon.icns from web/public/icon.svg.
# Usage: desktop/macos/build-icon.sh [input.svg] [output.icns]
set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "$0")" && pwd)"
ROOT="$(cd "$SCRIPT_DIR/../.." && pwd)"

SVG_PATH="${1:-$ROOT/web/public/icon.svg}"
OUT_ICNS="${2:-$ROOT/desktop/dist/AppIcon.icns}"

if [ "$(uname -s)" != "Darwin" ]; then
  echo "build-icon.sh requires macOS (sips and iconutil)." >&2
  exit 1
fi

if [ ! -f "$SVG_PATH" ]; then
  echo "SVG icon not found: $SVG_PATH" >&2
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

BASE_PNG="$TMP_DIR/icon-1024.png"
ICONSET_DIR="$TMP_DIR/AppIcon.iconset"
mkdir -p "$ICONSET_DIR" "$(dirname "$OUT_ICNS")"

if command -v rsvg-convert >/dev/null 2>&1; then
  rsvg-convert -w 1024 -h 1024 "$SVG_PATH" -o "$BASE_PNG"
elif command -v resvg >/dev/null 2>&1; then
  resvg -w 1024 -h 1024 "$SVG_PATH" "$BASE_PNG"
elif command -v magick >/dev/null 2>&1; then
  magick -background none -density 1024 "$SVG_PATH" -resize 1024x1024 "$BASE_PNG"
elif command -v qlmanage >/dev/null 2>&1; then
  qlmanage -t -s 1024 -o "$TMP_DIR" "$SVG_PATH" >/dev/null 2>&1
  QL_PNG="$TMP_DIR/$(basename "$SVG_PATH").png"
  if [ ! -f "$QL_PNG" ]; then
    echo "qlmanage did not produce a PNG for $SVG_PATH; install librsvg (brew install librsvg)." >&2
    exit 1
  fi
  cp "$QL_PNG" "$BASE_PNG"
else
  echo "No SVG rasterizer found. Install librsvg (brew install librsvg) or resvg." >&2
  exit 1
fi

if [ ! -s "$BASE_PNG" ]; then
  echo "Failed to rasterize $SVG_PATH to PNG." >&2
  exit 1
fi

resize_icon() {
  local px="$1"
  local name="$2"
  sips -z "$px" "$px" "$BASE_PNG" --out "$ICONSET_DIR/$name" >/dev/null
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
