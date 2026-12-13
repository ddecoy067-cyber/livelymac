#!/bin/bash
# Build the Python app and the Objective-C screen saver into one .app bundle.
# Run this on macOS 13 or later, with Xcode Command Line Tools installed.

set -euo pipefail

if [ "$(uname -s)" != "Darwin" ]; then
    echo "LiveMac builds on macOS 13 or later. This machine is not macOS." >&2
    exit 1
fi

ROOT="$(cd "$(dirname "$0")/.." && pwd)"
APP="$ROOT/dist/LiveMac.app"
SAVER_BUILD="$ROOT/build/LiveMac.saver"
SAVER="$APP/Contents/Resources/LiveMac.saver"
SKIP_VENV="${1:-}"
# The venv holds the Python that built it.  Rebuild the app on a new machine.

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
mkdir -p "$APP/Contents/Resources/lively"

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
cp "$ROOT"/App/lively/*.py "$APP/Contents/Resources/lively/"
mkdir -p "$APP/Contents/Resources/ui"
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
    <string>1.1</string>
    <key>CFBundleVersion</key>
    <string>2</string>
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

cat > "$APP/Contents/MacOS/LiveMac" <<'LAUNCHER'
#!/bin/sh
HERE="$(cd "$(dirname "$0")/../Resources" && pwd)"
PY="$HERE/venv/bin/python3"
[ -x "$PY" ] || PY="$(command -v python3)"
if ! "$PY" -c "import objc" >/dev/null 2>&1; then
    echo "LiveMac cannot start: its Python packages are missing." >&2
    echo "Run Scripts/build.sh again." >&2
    osascript -e 'display dialog "LiveMac needs its Python packages. Run Scripts/build.sh again." buttons {"OK"}' >/dev/null 2>&1 || true
    exit 1
fi
export PYTHONPATH="$HERE"
export LIVEMAC_RESOURCES="$HERE"
exec "$PY" -m lively.main
LAUNCHER
chmod +x "$APP/Contents/MacOS/LiveMac"

if [ "$SKIP_VENV" != "--skip-venv" ]; then
    echo "== Python packages =="
    python3 -m venv --copies "$APP/Contents/Resources/venv"
    "$APP/Contents/Resources/venv/bin/pip" install --quiet --upgrade pip
    # Wheels only: a source package runs its own build code.  On Python 3.12
    # the wheel hashes are checked too, so a changed file is refused.
    HASHED="$ROOT/requirements-macos-py312.txt"
    VENV_PY="$APP/Contents/Resources/venv/bin/python3"
    if [ -f "$HASHED" ] \
        && [ "$("$VENV_PY" -c 'import sys; print("%d%d" % sys.version_info[:2])')" = "312" ]; then
        echo "   (wheels checked against requirements-macos-py312.txt)"
        "$APP/Contents/Resources/venv/bin/pip" install --quiet --only-binary :all: \
            --require-hashes -r "$HASHED"
    else
        "$APP/Contents/Resources/venv/bin/pip" install --quiet --only-binary :all: \
            -r "$ROOT/requirements.txt"
    fi
fi

echo "== sign =="
codesign --force --deep --sign - "$APP" >/dev/null 2>&1 || true

echo "Built: $APP"
echo "Open it with: open \"$APP\""
