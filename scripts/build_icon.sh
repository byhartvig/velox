#!/bin/zsh
# Rebuilds velox-browser/assets/AppIcon.icns from assets/app_icon.svg.
set -euo pipefail
cd "$(dirname "$0")/.."
SET=$(mktemp -d)/AppIcon.iconset
mkdir -p "$SET"
for s in 16 32 128 256 512; do
  swift scripts/render_icon.swift velox-browser/assets/app_icon.svg "$SET/icon_${s}x${s}.png" $s
  swift scripts/render_icon.swift velox-browser/assets/app_icon.svg "$SET/icon_${s}x${s}@2x.png" $((s * 2))
done
iconutil -c icns "$SET" -o velox-browser/assets/AppIcon.icns
echo "Wrote velox-browser/assets/AppIcon.icns"
