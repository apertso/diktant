#!/bin/bash
# Build, sign and package Diktant Lite for macOS (Apple silicon).
# Output: lite/target/macos/DiktantLite-<version>-macos.zip containing "Diktant Lite.app".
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
APP="$OUT/Diktant Lite.app"
rm -rf "$OUT"; mkdir -p "$OUT/gen" "$APP/Contents/MacOS" "$APP/Contents/Resources"

# Keep symbols for UniFFI metadata; the final executable is stripped below.
export CARGO_PROFILE_RELEASE_STRIP=false MACOSX_DEPLOYMENT_TARGET=14.0
cargo build --release --target $TARGET -p diktant-core
cargo run -q -p uniffi-bindgen -- generate --library target/$TARGET/release/libdiktant_core.dylib \
    --language swift --no-format --out-dir "$OUT/gen"

swiftc -O -wmo -swift-version 5 -target arm64-apple-macos14.0 -module-name DiktantLite \
    -Xcc -fmodule-map-file="$OUT/gen/diktant_coreFFI.modulemap" -I "$OUT/gen" \
    "$OUT/gen/diktant_core.swift" macos/Sources/*.swift \
    target/$TARGET/release/libdiktant_core.a \
    -framework AppKit -framework AVFoundation -framework Carbon -framework Security -framework SystemConfiguration \
    -Xlinker -dead_strip -o "$APP/Contents/MacOS/Diktant Lite"
strip -x "$APP/Contents/MacOS/Diktant Lite"

sed -e 's/$(EXECUTABLE_NAME)/Diktant Lite/' -e 's/$(PRODUCT_BUNDLE_IDENTIFIER)/app.diktant.lite/' \
    -e 's/$(PRODUCT_NAME)/Diktant Lite/' -e "s/\$(MARKETING_VERSION)/$VERSION/" \
    -e "s/\$(CURRENT_PROJECT_VERSION)/$BUILD/" -e 's/$(MACOSX_DEPLOYMENT_TARGET)/14.0/' \
    macos/Info.plist > "$APP/Contents/Info.plist"
if [ -n "${DIKTANT_RELAY_URL:-}" ]; then
    /usr/libexec/PlistBuddy -c "Add :DiktantRelay string $DIKTANT_RELAY_URL" "$APP/Contents/Info.plist"
fi
plutil -lint "$APP/Contents/Info.plist"

if [ -n "${MACOS_SIGN_IDENTITY:-}" ]; then
    codesign --force --timestamp --options runtime --entitlements macos/DiktantLite.entitlements \
        --sign "$MACOS_SIGN_IDENTITY" "$APP"
else
    codesign --force --options runtime --entitlements macos/DiktantLite.entitlements --sign - "$APP"
fi
codesign --verify --deep --strict "$APP"

ZIP="$OUT/DiktantLite-$VERSION-macos.zip"
ditto -c -k --keepParent "$APP" "$ZIP"
if [ -n "${APPLE_ID:-}" ] && [ -n "${MACOS_SIGN_IDENTITY:-}" ]; then
    xcrun notarytool submit "$ZIP" --apple-id "$APPLE_ID" --team-id "$APPLE_TEAM_ID" --password "$APPLE_APP_PASSWORD" --wait
    xcrun stapler staple "$APP"
    rm "$ZIP"; ditto -c -k --keepParent "$APP" "$ZIP"
fi
ls -l "$ZIP"
