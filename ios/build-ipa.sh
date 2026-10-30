#!/usr/bin/env bash
# Builds an unsigned .ipa on macOS without an Xcode project:
#   Rust static lib (aarch64-apple-ios) + Objective-C shell -> Payload/mcrs.app -> mcrs.ipa
# SideStore re-signs the app on install. Run from the repository root.
set -euo pipefail

TARGET=aarch64-apple-ios
MIN_IOS=15.0
OUT=build/ios
APP="$OUT/Payload/mcrs.app"
export IPHONEOS_DEPLOYMENT_TARGET=$MIN_IOS

cargo build --release --locked -p mc-ffi --target "$TARGET"
LIB="${CARGO_TARGET_DIR:-target}/$TARGET/release/libmcclient.a"

rm -rf "$OUT"
mkdir -p "$APP"
SDK=$(xcrun --sdk iphoneos --show-sdk-path)
xcrun --sdk iphoneos clang \
    -target "arm64-apple-ios$MIN_IOS" -isysroot "$SDK" \
    -fobjc-arc -O2 -Iios \
    ios/main.m "$LIB" \
    -framework UIKit -framework Foundation -framework Security -framework SystemConfiguration \
    -framework Metal -framework QuartzCore -framework CoreGraphics -framework UniformTypeIdentifiers -framework GameController \
    -lobjc -lresolv -o "$APP/mcrs"
cp ios/Info.plist "$APP/Info.plist"
plutil -lint "$APP/Info.plist"
# Ad-hoc signature only; harmless for SideStore, which re-signs with the user's certificate.
codesign --force --sign - --timestamp=none "$APP"

(cd "$OUT" && zip -qry mcrs.ipa Payload)
ls -l "$OUT/mcrs.ipa"
