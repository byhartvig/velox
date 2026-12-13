#!/bin/zsh
# Inspect exactly the read-only disk image that will be shared.
set -euo pipefail
cd "${0:A:h}/.."
mode=${1:---local}
case "$mode" in
  --local) suffix=-local ;;
  --public) suffix="" ;;
  *) echo "Use --local or --public" >&2; exit 2 ;;
esac
version=$(awk -F'"' '/^version = /{print $2; exit}' Cargo.toml)
image="Velox-$version$suffix.dmg"
cd target/dist
[[ "$(cat "$image.sha256")" == "$(shasum -a 256 "$image")" ]]
hdiutil verify -quiet "$image"
mountpoint=$(mktemp -d)
cleanup() {
  if [[ -d "$mountpoint/Velox.app" ]]; then hdiutil detach -quiet "$mountpoint"; fi
  rmdir "$mountpoint" 2>/dev/null || true
}
trap cleanup EXIT
hdiutil attach -readonly -nobrowse -quiet -mountpoint "$mountpoint" "$image"
app="$mountpoint/Velox.app"
[[ "$(readlink "$mountpoint/Applications")" == /Applications ]]
codesign --verify --deep --strict "$app"
[[ "$(plutil -extract CFBundleShortVersionString raw "$app/Contents/Info.plist")" == "$version" ]]
for bin in Velox VeloxBrowserMCP VeloxReviewMCP; do
  [[ -x "$app/Contents/MacOS/$bin" ]]
  lipo "$app/Contents/MacOS/$bin" -verify_arch arm64
done
for item in LICENSE THIRD_PARTY.md Rust-Licenses.txt blocklist.json AppIcon.icns; do
  [[ -s "$app/Contents/Resources/$item" ]]
done
if [[ "$mode" == --public ]]; then
  xcrun stapler validate "$image"
  spctl --assess --type execute --verbose "$app"
  python3 - "$version" "$image" <<'PY'
from pathlib import Path
import sys
import xml.etree.ElementTree as ET
version, image = sys.argv[1:]
url = f'https://github.com/byhartvig/velox/releases/download/v{version}/{image}'
entries = ET.parse('appcast.xml').findall('./channel/item/enclosure')
if not any(e.get('url') == url and e.get('length') == str(Path(image).stat().st_size)
           and e.get('{http://www.andymatuschak.org/xml-namespaces/sparkle}edSignature')
           for e in entries):
    raise SystemExit('Missing matching signed Sparkle enclosure')
PY
fi
echo "Verified $image"
