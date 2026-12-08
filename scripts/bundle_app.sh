#!/bin/zsh
# Builds target/release/Velox.app: browser, agent MCP (velox-mcp) and review MCP binaries + Info.plist (camera/mic usage strings,
# http/https handler) + ad/tracker blocklist, ad-hoc signed so macOS shows proper permission prompts.
set -euo pipefail
cd "$(dirname "$0")/.."
case "${1:-}" in
  ""|--no-install) ;;
  *) echo "Usage: $0 [--no-install]" >&2; exit 2 ;;
esac
cargo build --release -p velox-browser -p velox-mcp
APP=target/release/Velox.app
rm -rf "$APP"
mkdir -p "$APP/Contents/MacOS" "$APP/Contents/Resources"
cp target/release/velox-browser "$APP/Contents/MacOS/Velox"
cp target/release/VeloxReviewMCP "$APP/Contents/MacOS/VeloxReviewMCP"
# T3 agents connect to Velox (workspaces, tabs, pages) through this one
cp target/release/velox-mcp "$APP/Contents/MacOS/velox-mcp"
cp velox-browser/assets/blocklist.json "$APP/Contents/Resources/" 2>/dev/null || true
cp velox-browser/assets/AppIcon.icns "$APP/Contents/Resources/AppIcon.icns"
cat > "$APP/Contents/Info.plist" <<PLIST
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0"><dict>
  <key>CFBundleName</key><string>Velox</string>
  <key>CFBundleDisplayName</key><string>Velox</string>
  <key>CFBundleIdentifier</key><string>dev.velox.browser</string>
  <key>CFBundleExecutable</key><string>Velox</string>
  <key>CFBundlePackageType</key><string>APPL</string>
  <key>CFBundleIconFile</key><string>AppIcon</string>
  <key>CFBundleShortVersionString</key><string>0.2.0</string>
  <key>CFBundleVersion</key><string>2</string>
  <key>LSMinimumSystemVersion</key><string>14.0</string>
  <key>NSHighResolutionCapable</key><true/>
  <key>NSSupportsAutomaticGraphicsSwitching</key><true/>
  <key>NSCameraUsageDescription</key><string>Websites you allow can use the camera for video calls.</string>
  <key>NSMicrophoneUsageDescription</key><string>Websites you allow can use the microphone for calls.</string>
  <key>CFBundleURLTypes</key><array><dict>
    <key>CFBundleURLName</key><string>Web site URL</string>
    <key>CFBundleURLSchemes</key><array><string>http</string><string>https</string><string>velox</string></array>
  </dict></array>
</dict></plist>
PLIST
codesign --force --deep --sign - "$APP" >/dev/null 2>&1 || true
echo "Built $APP"
if [[ "${1:-}" == "--no-install" ]]; then
  exit 0
fi
# Keep the copy in /Applications current (Spotlight, Launchpad, Dock) — skipped while it's running
if ! pgrep -f "/Applications/Velox.app/Contents/MacOS/Velox" >/dev/null; then
  rm -rf /Applications/Velox.app && ditto "$APP" /Applications/Velox.app && echo "Installed /Applications/Velox.app"
else
  echo "Velox is running — /Applications copy updates next build after you quit"
fi
