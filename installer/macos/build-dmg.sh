#!/usr/bin/env bash
set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
REPO_ROOT="$(cd "$SCRIPT_DIR/../.." && pwd)"
cd "$REPO_ROOT"

DIST_MAC="$REPO_ROOT/dist/macos"
DIST_INST="$REPO_ROOT/dist/installer"
APP_DIR="$DIST_MAC/SlimeDisplay.app"
FRAMEWORK_DIR="$REPO_ROOT/SlimeDisplay-mac-core/build/ServerFramework"

rm -rf "$APP_DIR"
mkdir -p "$APP_DIR/Contents/MacOS" "$APP_DIR/Contents/Frameworks" "$APP_DIR/Contents/Resources" "$DIST_INST"

echo "[1/4] Building SlimeDisplay_mac_core.framework..."
xcodebuild \
  -project SlimeDisplay-mac-core/SlimeDisplay-mac-core.xcodeproj \
  -scheme SlimeDisplay-mac-core \
  -configuration Release \
  -derivedDataPath SlimeDisplay-mac-core/build/ServerDerivedData \
  CONFIGURATION_BUILD_DIR="$FRAMEWORK_DIR" \
  build CODE_SIGNING_ALLOWED=NO

echo "[2/4] Building slime-display-server..."
SLIMEDISPLAY_LIB_DIR="$FRAMEWORK_DIR" \
SLIMEDISPLAY_FRAMEWORK_NAME="SlimeDisplay_mac_core" \
cargo build --manifest-path SlimeDisplay-server/Cargo.toml --release --features native

echo "[3/4] Building slime-display-starter..."
cargo build --manifest-path SlimeDisplay-starter/Cargo.toml --release

echo "[4/4] Assembling SlimeDisplay.app and DMG..."
cp "$REPO_ROOT/SlimeDisplay-starter/target/release/slime-display-starter" "$APP_DIR/Contents/MacOS/slime-display-starter"
cp "$REPO_ROOT/SlimeDisplay-server/target/release/slime-display-server" "$APP_DIR/Contents/MacOS/slime-display-server"
cp -R "$FRAMEWORK_DIR/SlimeDisplay_mac_core.framework" "$APP_DIR/Contents/Frameworks/"
cp "$SCRIPT_DIR/Info.plist" "$APP_DIR/Contents/Info.plist"

install_name_tool -add_rpath "@executable_path/../Frameworks" "$APP_DIR/Contents/MacOS/slime-display-server" 2>/dev/null || true

DMG_STAGE="$DIST_MAC/dmg-stage"
rm -rf "$DMG_STAGE"
mkdir -p "$DMG_STAGE"
cp -R "$APP_DIR" "$DMG_STAGE/"
ln -s /Applications "$DMG_STAGE/Applications"

DMG_PATH="$DIST_INST/SlimeDisplay-macos.dmg"
rm -f "$DMG_PATH"
hdiutil create -volname "SlimeDisplay" -srcfolder "$DMG_STAGE" -ov -format UDZO "$DMG_PATH"

TAR_PATH="$DIST_INST/SlimeDisplay-macos.tar.gz"
tar -C "$DIST_MAC" -czf "$TAR_PATH" SlimeDisplay.app

echo "Created: $DMG_PATH"
echo "Created: $TAR_PATH"
