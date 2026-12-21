#!/bin/bash
# Build, sign and package Diktant for macOS (Apple silicon).
# Output in target/macos, both containing "Diktant.app":
#   Diktant-<version>-macos.dmg   first download, opens next to a link to Applications
#   Diktant-<version>-macos.zip   used by in-app updates
#
# Optional signing (all set together):
#   MACOS_SIGN_IDENTITY   "Developer ID Application: …" in the keychain
#   APPLE_ID, APPLE_TEAM_ID, APPLE_APP_PASSWORD   for notarization
# Without them the app is ad-hoc signed for local testing.
set -euo pipefail
cd "$(dirname "$0")/.."

VERSION=$(sed -n 's/.*"version": *"\([^"]*\)".*/\1/p' version.json)
BUILD=$(sed -n 's/.*"build": *\([0-9]*\).*/\1/p' version.json)
TARGET=aarch64-apple-darwin
OUT=target/macos
APP="$OUT/Diktant.app"
rm -rf "$OUT"; mkdir -p "$OUT/gen" "$APP/Contents/MacOS" "$APP/Contents/Resources"

# Extract only the standalone ARM64 runtime from Microsoft's pinned macOS wheel.
RUNTIME="$APP/Contents/Frameworks/libonnxruntime.dylib"
mkdir -p "$APP/Contents/Frameworks"
curl -fLsS --retry 3 'https://files.pythonhosted.org/packages/6f/a4/480cd367bc135dd9951c89d461cc6af6be9302cd2ce91e231f6cb0e7ee1b/onnxruntime-1.32.0-cp312-cp312-macosx_14_0_arm64.whl' -o "$OUT/gen/runtime.zip"
echo "d52510bbbcc880c13b826f7d75cdf33ac5cf0bb864d960000fc29ce73f0cb83e  $OUT/gen/runtime.zip" | shasum -a 256 -c -
unzip -p "$OUT/gen/runtime.zip" onnxruntime/capi/libonnxruntime.1.32.0.dylib > "$RUNTIME"
unzip -p "$OUT/gen/runtime.zip" onnxruntime/LICENSE > "$APP/Contents/Resources/ONNXRuntime-LICENSE"
chmod 755 "$RUNTIME"

# Keep symbols for UniFFI metadata; the final executable is stripped below.
export CARGO_PROFILE_RELEASE_STRIP=false MACOSX_DEPLOYMENT_TARGET=14.0
cargo build --release --target $TARGET -p diktant-core
cargo run -q -p uniffi-bindgen -- generate --library target/$TARGET/release/libdiktant_core.dylib \
    --language swift --no-format --out-dir "$OUT/gen"

swiftc -O -wmo -swift-version 5 -target arm64-apple-macos14.0 -module-name Diktant \
    -Xcc -fmodule-map-file="$OUT/gen/diktant_coreFFI.modulemap" -I "$OUT/gen" \
    "$OUT/gen/diktant_core.swift" macos/Sources/*.swift \
    target/$TARGET/release/libdiktant_core.a \
    -framework AppKit -framework AVFoundation -framework Carbon -framework Security -framework SystemConfiguration \
    -Xlinker -dead_strip -o "$APP/Contents/MacOS/Diktant"
strip -x "$APP/Contents/MacOS/Diktant"

sed -e 's/$(EXECUTABLE_NAME)/Diktant/' -e 's/$(PRODUCT_BUNDLE_IDENTIFIER)/app.diktant/' \
    -e 's/$(PRODUCT_NAME)/Diktant/' -e "s/\$(MARKETING_VERSION)/$VERSION/" \
    -e "s/\$(CURRENT_PROJECT_VERSION)/$BUILD/" -e 's/$(MACOSX_DEPLOYMENT_TARGET)/14.0/' \
    macos/Info.plist > "$APP/Contents/Info.plist"
plutil -lint "$APP/Contents/Info.plist"
cp macos/Diktant.icns "$APP/Contents/Resources/"

if [ -n "${MACOS_SIGN_IDENTITY:-}" ]; then
    codesign --force --timestamp --options runtime --sign "$MACOS_SIGN_IDENTITY" "$RUNTIME"
    codesign --force --timestamp --options runtime --entitlements macos/Diktant.entitlements \
        --sign "$MACOS_SIGN_IDENTITY" "$APP"
else
    codesign --force --options runtime --sign - "$RUNTIME"
    codesign --force --options runtime --entitlements macos/Diktant.entitlements --sign - "$APP"
fi
codesign --verify --deep --strict "$APP"

ZIP="$OUT/Diktant-$VERSION-macos.zip"
ditto -c -k --keepParent "$APP" "$ZIP"
if [ -n "${APPLE_ID:-}" ] && [ -n "${MACOS_SIGN_IDENTITY:-}" ]; then
    xcrun notarytool submit "$ZIP" --apple-id "$APPLE_ID" --team-id "$APPLE_TEAM_ID" --password "$APPLE_APP_PASSWORD" --wait
    xcrun stapler staple "$APP"
    rm "$ZIP"; ditto -c -k --keepParent "$APP" "$ZIP"
fi
# Built last, so it contains the stapled app.
DMG="$OUT/Diktant-$VERSION-macos.dmg"
STAGE="$OUT/dmg"
mkdir "$STAGE"
ditto "$APP" "$STAGE/Diktant.app"
ln -s /Applications "$STAGE/Applications"
# macOS sometimes still holds the volume on the first try.
for attempt in 1 2 3; do
    hdiutil create -volname Diktant -srcfolder "$STAGE" -fs HFS+ -format UDZO -ov "$DMG" && break
    [ "$attempt" -lt 3 ] || exit 1
    sleep 5
done
rm -rf "$STAGE"
if [ -n "${MACOS_SIGN_IDENTITY:-}" ]; then
    codesign --force --timestamp --sign "$MACOS_SIGN_IDENTITY" "$DMG"
    if [ -n "${APPLE_ID:-}" ]; then
        xcrun notarytool submit "$DMG" --apple-id "$APPLE_ID" --team-id "$APPLE_TEAM_ID" --password "$APPLE_APP_PASSWORD" --wait
        xcrun stapler staple "$DMG"
    fi
fi
hdiutil verify "$DMG"
ls -l "$ZIP" "$DMG"
