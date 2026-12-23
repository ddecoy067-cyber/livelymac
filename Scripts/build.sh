#!/bin/bash
# Build the Rust app and the Objective-C screen saver into one .app bundle.
# Run this on macOS 13 or later, with Xcode Command Line Tools installed and
# Rust installed from https://rustup.rs (add ~/.cargo/bin to PATH).

set -euo pipefail

if [ "$(uname -s)" != "Darwin" ]; then
    echo "LiveMac builds on macOS 13 or later. This machine is not macOS." >&2
    exit 1
fi

ROOT="$(cd "$(dirname "$0")/.." && pwd)"
APP="$ROOT/dist/LiveMac.app"
SAVER_BUILD="$ROOT/build/LiveMac.saver"
SAVER="$APP/Contents/Resources/LiveMac.saver"

export PATH="$HOME/.cargo/bin:$PATH"
if ! command -v cargo >/dev/null 2>&1; then
    echo "LiveMac needs Rust. Install it from https://rustup.rs." >&2
    exit 1
fi

echo "== Rust app =="
cargo build --release --manifest-path "$ROOT/Cargo.toml" --workspace

echo "== screen saver (Objective-C) =="
rm -rf "$SAVER_BUILD"
mkdir -p "$SAVER_BUILD/Contents/MacOS"
cp "$ROOT/Saver/Info.plist" "$SAVER_BUILD/Contents/Info.plist"
xcrun clang -bundle -fobjc-arc -fmodules -mmacosx-version-min=13.0 \
    -framework Cocoa -framework ScreenSaver -framework AVFoundation \
    -framework WebKit -framework QuartzCore \
    "$ROOT/Saver/LivelySaverView.m" \
    -o "$SAVER_BUILD/Contents/MacOS/LivelySaver"
codesign --force --sign - "$SAVER_BUILD" >/dev/null 2>&1 || true

echo "== app bundle =="
rm -rf "$APP"
mkdir -p "$APP/Contents/MacOS" "$APP/Contents/Resources"
mkdir -p "$APP/Contents/Resources/ui"

# The icon comes from one 1024 px picture, so the build needs no extra tool.
ICON_RULE=""
if [ -f "$ROOT/Assets/LiveMac-1024.png" ] && command -v sips >/dev/null \
    && command -v iconutil >/dev/null; then
    echo "== icon =="
    ICONSET="$ROOT/build/LiveMac.iconset"
    rm -rf "$ICONSET"
    mkdir -p "$ICONSET"
    for size in 16 32 128 256 512; do
        sips -z "$size" "$size" "$ROOT/Assets/LiveMac-1024.png" \
            --out "$ICONSET/icon_${size}x${size}.png" >/dev/null
        sips -z "$((size * 2))" "$((size * 2))" "$ROOT/Assets/LiveMac-1024.png" \
            --out "$ICONSET/icon_${size}x${size}@2x.png" >/dev/null
    done
    iconutil -c icns "$ICONSET" -o "$APP/Contents/Resources/LiveMac.icns"
    ICON_RULE="    <key>CFBundleIconFile</key>
    <string>LiveMac.icns</string>"
fi

cp "$ROOT/target/release/livelymac" "$APP/Contents/MacOS/LiveMac"
chmod +x "$APP/Contents/MacOS/LiveMac"
cp "$ROOT/App/ui/index.html" "$ROOT/App/ui/app.js" "$ROOT/App/ui/style.css" \
   "$ROOT/App/ui/logo.png" "$APP/Contents/Resources/ui/"
cp -R "$SAVER_BUILD" "$SAVER"

cat > "$APP/Contents/Info.plist" <<PLIST
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
    <key>CFBundleName</key>
    <string>LiveMac</string>
    <key>CFBundleDisplayName</key>
    <string>LiveMac</string>
    <key>CFBundleIdentifier</key>
    <string>com.livelymac.app</string>
    <key>CFBundleExecutable</key>
    <string>LiveMac</string>
    <key>CFBundlePackageType</key>
    <string>APPL</string>
    <key>CFBundleShortVersionString</key>
    <string>1.2.0</string>
    <key>CFBundleVersion</key>
    <string>3</string>
$ICON_RULE
    <key>NSHumanReadableCopyright</key>
    <string>Copyright © 2026 ddecoy067-cyber</string>
    <key>LSMinimumSystemVersion</key>
    <string>13.0</string>
    <key>NSHighResolutionCapable</key>
    <true/>
    <key>NSPrincipalClass</key>
    <string>NSApplication</string>
    <key>NSCameraUsageDescription</key>
    <string>A web wallpaper asked for the camera. Allow it only for a page you trust.</string>
    <key>NSMicrophoneUsageDescription</key>
    <string>A web wallpaper asked for the microphone. Allow it only for a page you trust.</string>
</dict>
</plist>
PLIST

echo "== sign =="
codesign --force --deep --sign - "$APP" >/dev/null 2>&1 || true

echo "== MacPaws app =="
if [ -x "$ROOT/macpaws/scripts/make-app.sh" ]; then
    (cd "$ROOT/macpaws" && bash scripts/make-app.sh)
fi

echo "Built: $APP"
echo "Open it with: open $APP"
