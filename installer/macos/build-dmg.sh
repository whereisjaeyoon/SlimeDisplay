#!/usr/bin/env bash
set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
REPO_ROOT="$(cd "$SCRIPT_DIR/../.." && pwd)"
cd "$REPO_ROOT"

DIST_MAC="$REPO_ROOT/dist/macos"
DIST_INST="$REPO_ROOT/dist/installer"
APP_DIR="$DIST_MAC/SlimeDisplay.app"
FRAMEWORK_DIR="$REPO_ROOT/SlimeDisplay-mac-core/build/ServerFramework"
MAC_CORE_SRC="$REPO_ROOT/SlimeDisplay-mac-core/SlimeDisplay-mac-core"

rm -rf "$APP_DIR"
mkdir -p "$APP_DIR/Contents/MacOS" "$APP_DIR/Contents/Frameworks" "$APP_DIR/Contents/Resources" "$DIST_INST"

echo "[1/4] Building SlimeDisplay_mac_core.framework..."
if [ -f "$REPO_ROOT/SlimeDisplay-mac-core/SlimeDisplay-mac-core.xcodeproj/project.pbxproj" ]; then
  xcodebuild \
    -project SlimeDisplay-mac-core/SlimeDisplay-mac-core.xcodeproj \
    -scheme SlimeDisplay-mac-core \
    -configuration Release \
    -derivedDataPath SlimeDisplay-mac-core/build/ServerDerivedData \
    CONFIGURATION_BUILD_DIR="$FRAMEWORK_DIR" \
    build CODE_SIGNING_ALLOWED=NO
else
  echo "project.pbxproj not found (Xcode 27 .xcproj); building framework with swiftc + clang++..."
  SDK_PATH="$(xcrun --sdk macosx --show-sdk-path)"
  ARCH="$(uname -m)"
  TARGET_TRIPLE="${ARCH}-apple-macosx14.0"
  OBJ_DIR="$REPO_ROOT/SlimeDisplay-mac-core/build/obj"
  FW_ROOT="$FRAMEWORK_DIR/SlimeDisplay_mac_core.framework"
  FW_VER="$FW_ROOT/Versions/A"

  rm -rf "$FW_ROOT" "$OBJ_DIR"
  mkdir -p "$OBJ_DIR" "$FW_VER/Headers" "$FW_VER/Resources"

  xcrun swiftc \
    -O -whole-module-optimization \
    -target "$TARGET_TRIPLE" \
    -sdk "$SDK_PATH" \
    -swift-version 5 \
    -module-name SlimeDisplay_mac_core \
    -emit-object -o "$OBJ_DIR/swift.o" \
    -emit-objc-header -emit-objc-header-path "$OBJ_DIR/SlimeDisplay_mac_core-Swift.h" \
    "$MAC_CORE_SRC/Core/SDConfiguration.swift" \
    "$MAC_CORE_SRC/Core/SDManager.swift" \
    "$MAC_CORE_SRC/Display/VirtualDisplayManager.swift" \
    "$MAC_CORE_SRC/Capture/ScreenCaptureManager.swift" \
    "$MAC_CORE_SRC/Encoder/VideoEncoder.swift"

  xcrun clang++ \
    -O2 -std=gnu++20 -fobjc-arc -fPIC \
    -target "$TARGET_TRIPLE" \
    -isysroot "$SDK_PATH" \
    -I"$OBJ_DIR" \
    -I"$MAC_CORE_SRC/API" \
    -I"$MAC_CORE_SRC/Public" \
    -I"$MAC_CORE_SRC/Adapters" \
    -c "$MAC_CORE_SRC/Adapters/SDVirtualDisplayShim.mm" \
    -o "$OBJ_DIR/SDVirtualDisplayShim.o"

  xcrun clang++ \
    -O2 -std=gnu++20 -fobjc-arc -fPIC \
    -target "$TARGET_TRIPLE" \
    -isysroot "$SDK_PATH" \
    -I"$OBJ_DIR" \
    -I"$MAC_CORE_SRC/API" \
    -I"$MAC_CORE_SRC/Public" \
    -c "$MAC_CORE_SRC/API/SDAPI.mm" \
    -o "$OBJ_DIR/SDAPI.o"

  xcrun clang++ \
    -dynamiclib \
    -target "$TARGET_TRIPLE" \
    -isysroot "$SDK_PATH" \
    -install_name "@rpath/SlimeDisplay_mac_core.framework/Versions/A/SlimeDisplay_mac_core" \
    -o "$FW_VER/SlimeDisplay_mac_core" \
    "$OBJ_DIR/swift.o" "$OBJ_DIR/SDVirtualDisplayShim.o" "$OBJ_DIR/SDAPI.o" \
    -framework Foundation \
    -framework CoreGraphics \
    -framework CoreMedia \
    -framework CoreVideo \
    -framework VideoToolbox \
    -framework ScreenCaptureKit

  cp "$MAC_CORE_SRC/Public/slimedisplay.h" "$FW_VER/Headers/"
  cp "$MAC_CORE_SRC/Public/slimedisplay_types.h" "$FW_VER/Headers/"
  cat > "$FW_VER/Resources/Info.plist" <<'EOF'
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
  <key>CFBundleExecutable</key>
  <string>SlimeDisplay_mac_core</string>
  <key>CFBundleIdentifier</key>
  <string>kcu.SlimeDisplay-mac</string>
  <key>CFBundleInfoDictionaryVersion</key>
  <string>6.0</string>
  <key>CFBundleName</key>
  <string>SlimeDisplay_mac_core</string>
  <key>CFBundlePackageType</key>
  <string>FMWK</string>
  <key>CFBundleShortVersionString</key>
  <string>1.0</string>
  <key>CFBundleVersion</key>
  <string>1</string>
</dict>
</plist>
EOF
  ln -s A "$FW_ROOT/Versions/Current"
  ln -s Versions/Current/SlimeDisplay_mac_core "$FW_ROOT/SlimeDisplay_mac_core"
  ln -s Versions/Current/Headers "$FW_ROOT/Headers"
  ln -s Versions/Current/Resources "$FW_ROOT/Resources"
fi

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

ICONSET="$DIST_MAC/AppIcon.iconset"
rm -rf "$ICONSET"
mkdir -p "$ICONSET"
for size in 16 32 128 256 512; do
  sips -z "$size" "$size" "$REPO_ROOT/SlimeDisplay-starter/assets/logo.png" --out "$ICONSET/icon_${size}x${size}.png" >/dev/null
  double=$((size * 2))
  sips -z "$double" "$double" "$REPO_ROOT/SlimeDisplay-starter/assets/logo.png" --out "$ICONSET/icon_${size}x${size}@2x.png" >/dev/null
done
iconutil -c icns "$ICONSET" -o "$APP_DIR/Contents/Resources/AppIcon.icns"
rm -rf "$ICONSET"

install_name_tool -add_rpath "@executable_path/../Frameworks" "$APP_DIR/Contents/MacOS/slime-display-server" 2>/dev/null || true
codesign --force --sign - "$APP_DIR/Contents/Frameworks/SlimeDisplay_mac_core.framework/Versions/A/SlimeDisplay_mac_core"
codesign --force --sign - "$APP_DIR/Contents/MacOS/slime-display-server"
codesign --force --deep --sign - "$APP_DIR"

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
