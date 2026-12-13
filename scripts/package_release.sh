#!/bin/zsh
# Never uploads or publishes anything unless explicitly run in public mode.
set -euo pipefail
cd "${0:A:h}/.."
mode=${1:---local}
[[ "$mode" == --local || "$mode" == --public ]] || { echo "Use --local or --public"; exit 2; }
if [[ "$mode" == --public ]]; then
  [[ "$(uname -m)" == arm64 ]] || { echo "Public builds require Apple silicon"; exit 1; }
  : "${VELOX_IDENTITY:?Set VELOX_IDENTITY to your Developer ID Application identity}"
  : "${VELOX_NOTARY_PROFILE:?Set VELOX_NOTARY_PROFILE to your notarytool Keychain profile}"
  [[ "$VELOX_IDENTITY" == "Developer ID Application: "* ]] || { echo "Use a Developer ID Application identity name"; exit 1; }
  security find-identity -v -p codesigning | grep -Fq "\"$VELOX_IDENTITY\"" || { echo "Developer ID Application identity unavailable"; exit 1; }
  xcrun --find notarytool >/dev/null
  xcrun --find stapler >/dev/null
fi
zsh scripts/bundle_app.sh --no-install
version=$(plutil -extract CFBundleShortVersionString raw target/release/Velox.app/Contents/Info.plist)
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
mkdir "$work/volume"
app="$work/volume/Velox.app"
ditto target/release/Velox.app "$app"
ln -s /Applications "$work/volume/Applications"
out="$PWD/target/dist"
name="Velox-$version-local"
if [[ "$mode" == --public ]]; then
  name="Velox-$version"
  sp="$work/sparkle"
  mkdir "$sp"
  curl -fsSL --proto '=https' --proto-redir '=https' https://github.com/sparkle-project/Sparkle/releases/download/2.10.1/Sparkle-2.10.1.tar.xz -o "$sp/source.tar.xz"
  echo "1a856d2a9edb8e628de88121d7be04cf0e2167f8641650b78fca00b14244cf27  $sp/source.tar.xz" | shasum -a 256 -c -
  tar xf "$sp/source.tar.xz" -C "$sp"
  account=dev.velox.browser
  key=$("$sp/bin/generate_keys" --account "$account" -p)
  [[ "$key" == 'MyFt8/J8Zihu4OIUS3AmW0sinkrLWbdgQFIB2fwlfhA=' ]] || { echo "Wrong Velox update signing key"; exit 1; }
  plist="$app/Contents/Info.plist"
  plutil -insert SUPublicEDKey -string "$key" "$plist"
  plutil -insert SUFeedURL -string 'https://github.com/byhartvig/velox/releases/latest/download/appcast.xml' "$plist"
  plutil -insert SUEnableAutomaticChecks -bool YES "$plist"
  plutil -insert SUAutomaticallyUpdate -bool YES "$plist"
  plutil -insert SUAllowsAutomaticUpdates -bool YES "$plist"
  fw="$app/Contents/Frameworks/Sparkle.framework"
  mkdir -p "$app/Contents/Frameworks"
  ditto "$sp/Sparkle.framework" "$fw"
  cp "$sp/LICENSE" "$app/Contents/Resources/Sparkle-LICENSE"

  sign_item() { codesign --force --timestamp --options runtime --sign "$VELOX_IDENTITY" "$1"; }
  for f in "$fw"/Versions/B/XPCServices/*.xpc "$fw/Versions/B/Autoupdate" "$fw/Versions/B/Updater.app" "$fw" "$app"/Contents/MacOS/Velox*MCP "$app"; do sign_item "$f"; done
fi
codesign --verify --deep --strict "$app"
mkdir -p "$out" "$work/feed"
dmg="$work/feed/$name.dmg"
hdiutil create -quiet -volname Velox -srcfolder "$work/volume" -format UDZO -fs HFS+ "$dmg"
if [[ "$mode" == --public ]]; then
  sign_item "$dmg"
  xcrun notarytool submit "$dmg" --keychain-profile "$VELOX_NOTARY_PROFILE" --wait
  xcrun stapler staple "$dmg"
  xcrun stapler validate "$dmg"
  "$sp/bin/generate_appcast" --account "$account" --download-url-prefix "https://github.com/byhartvig/velox/releases/download/v$version/" "$work/feed"
  cp "$work/feed/appcast.xml" "$out/"
fi
hdiutil verify -quiet "$dmg"
mv "$dmg" "$out/"
(cd "$out" && shasum -a 256 "$name.dmg" > "$name.dmg.sha256")
echo "Built $out/$name.dmg"
