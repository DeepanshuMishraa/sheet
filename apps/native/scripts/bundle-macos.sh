#!/usr/bin/env bash
# Packs the release binaries into Sheet.app and a DMG.
# Usage: native/scripts/bundle-macos.sh <version> [target-dir]
# Expects `cargo build --release -p sheet -p sheet-server` to have run.
set -euo pipefail

version="${1:?usage: bundle-macos.sh <version> [target-dir]}"
here="$(cd "$(dirname "$0")/.." && pwd)"
target="${2:-$here/target/release}"
out="$here/target/bundle"
app="$out/Sheet.app"

rm -rf "$out"
mkdir -p "$app/Contents/MacOS" "$app/Contents/Resources"
cp "$target/sheet" "$app/Contents/MacOS/Sheet"
cp "$target/sheet-mcp" "$app/Contents/MacOS/sheet-mcp"
cp "$here/apps/sheet/icons/icon.icns" "$app/Contents/Resources/icon.icns"
cp "$here/crates/sheet-shaders/data/LICENSE-paper-shaders" "$app/Contents/Resources/"
cat > "$app/Contents/Info.plist" <<PLIST
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
  <key>CFBundleName</key><string>Sheet</string>
  <key>CFBundleDisplayName</key><string>Sheet</string>
  <key>CFBundleIdentifier</key><string>design.sheet.desktop</string>
  <key>CFBundleExecutable</key><string>Sheet</string>
  <key>CFBundleIconFile</key><string>icon</string>
  <key>CFBundlePackageType</key><string>APPL</string>
  <key>CFBundleShortVersionString</key><string>$version</string>
  <key>CFBundleVersion</key><string>$version</string>
  <key>LSMinimumSystemVersion</key><string>13.0</string>
  <key>NSHighResolutionCapable</key><true/>
</dict>
</plist>
PLIST
# Ad-hoc signed, not notarized.
codesign --force --deep --sign - "$app"
hdiutil create -volname Sheet -srcfolder "$app" -ov -format UDZO "$out/Sheet-macos-arm64.dmg"
echo "$out/Sheet-macos-arm64.dmg"
