#!/bin/bash
# Builds MacPaws.app from the Rust binary. Run on macOS only.
set -euo pipefail
cd "$(dirname "$0")/.."

cargo build --release
APP="MacPaws.app"
VERSION="$(sed -n 's/^version *= *"\(.*\)"/\1/p' Cargo.toml | head -n1)"
[ -n "$VERSION" ] || { echo "could not read the version from Cargo.toml" >&2; exit 1; }

rm -rf "$APP"
mkdir -p "$APP/Contents/MacOS" "$APP/Contents/Resources"
BIN="target/release/macpaws"
[ -f "$BIN" ] || BIN="../target/release/macpaws"
cp "$BIN" "$APP/Contents/MacOS/MacPaws"
cp Info.plist "$APP/Contents/Info.plist"
# LiveMac library page, so the wallpaper window can load.
if [ -d "../../App/ui" ]; then
    mkdir -p "$APP/Contents/Resources/ui"
    cp -R ../../App/ui/* "$APP/Contents/Resources/ui/"
fi
# One version number: the bundle takes it from Cargo.toml.
/usr/libexec/PlistBuddy -c "Set :CFBundleShortVersionString $VERSION" \
    -c "Set :CFBundleVersion $VERSION" "$APP/Contents/Info.plist"

# Ad-hoc signature so the bundle is self-consistent. Replace "-" with a
# Developer ID to sign properly.
codesign --force --sign - "$APP" >/dev/null 2>&1 || \
    echo "note: ad-hoc codesign skipped"

echo "Built $PWD/$APP"
echo "Open it with: open \"$PWD/$APP\""
