#!/bin/bash
# Builds spotyrust.app, a DMG and a ZIP from universal (or single-arch) Mach-O
# binaries. Run on macOS (locally or in GitHub Actions).
set -euo pipefail

ROOT="$(cd "$(dirname "$0")/.." && pwd)"
VERSION="${VERSION:-$(grep '^version = "' "$ROOT/Cargo.toml" | head -1 | cut -d'"' -f2)}"
ARCH="${ARCH:-universal}"
BIN="${1:-$ROOT/dist/mac/spotyrust}"
CLI="${2:-$ROOT/dist/mac/rustify-cli}"
OUT="${OUT:-$ROOT/dist/macos}"

test -f "$BIN" || { echo "missing binary: $BIN"; exit 1; }
test -f "$CLI" || { echo "missing CLI: $CLI"; exit 1; }
mkdir -p "$OUT"

APP="$OUT/spotyrust.app"
rm -rf "$APP" "$OUT/dmg-stage"
mkdir -p "$APP/Contents/MacOS" "$APP/Contents/Resources"

install -m 755 "$BIN" "$APP/Contents/MacOS/spotyrust"
install -m 755 "$CLI" "$APP/Contents/MacOS/rustify-cli"
if [[ -n "${STUDIO_BIN:-}" ]]; then
    install -m 755 "$STUDIO_BIN" "$APP/Contents/MacOS/spotyrust-studio"
    install -m 644 "$STUDIO_ROOT/LICENSE" "$APP/Contents/Resources/Rustify-LICENSE"
    install -m 644 "$STUDIO_ROOT/crates/rustify-core/src/readings/data/NOTICE.md" "$APP/Contents/Resources/Reading-NOTICE.md"
    install -m 644 "$ROOT/STUDIO.md" "$APP/Contents/Resources/STUDIO.md"
fi
install -m 644 "$ROOT/crates/rustify/src/align.py" "$APP/Contents/Resources/align.py"
install -m 644 "$ROOT/assets/spotyrust.icns" "$APP/Contents/Resources/spotyrust.icns"
install -m 644 "$ROOT/README.md" "$APP/Contents/Resources/README.md" 2>/dev/null || true

cp "$ROOT/LICENSE" "$APP/Contents/Resources/LICENSE"
cp "$ROOT/crates/rustify-core/src/playplay/data/NOTICE.md" "$APP/Contents/Resources/NOTICE.md"
cat > "$APP/Contents/Info.plist" <<EOF
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
    <key>CFBundleDevelopmentRegion</key>
    <string>en</string>
    <key>CFBundleDisplayName</key>
    <string>spotyrust</string>
    <key>CFBundleExecutable</key>
    <string>spotyrust</string>
    <key>CFBundleIconFile</key>
    <string>spotyrust.icns</string>
    <key>CFBundleIdentifier</key>
    <string>local.spotyrust.player</string>
    <key>CFBundleInfoDictionaryVersion</key>
    <string>6.0</string>
    <key>CFBundleName</key>
    <string>spotyrust</string>
    <key>CFBundlePackageType</key>
    <string>APPL</string>
    <key>CFBundleShortVersionString</key>
    <string>${VERSION}</string>
    <key>CFBundleVersion</key>
    <string>${VERSION}</string>
    <key>LSApplicationCategoryType</key>
    <string>public.app-category.music</string>
    <key>LSMinimumSystemVersion</key>
    <string>12.0</string>
    <key>NSHighResolutionCapable</key>
    <true/>
    <key>NSPrincipalClass</key>
    <string>NSApplication</string>
</dict>
</plist>
EOF

for key in CFBundleShortVersionString CFBundleVersion; do
    actual="$(/usr/libexec/PlistBuddy -c "Print :$key" "$APP/Contents/Info.plist")"
    [[ "$actual" == "$VERSION" ]] || { echo "unexpected $key: $actual"; exit 1; }
done
echo "Verified spotyrust.app version $VERSION"

if command -v codesign >/dev/null 2>&1; then
    # Ad-hoc signature so Apple Silicon can run the app locally without a
    # Developer ID. For public distribution without Gatekeeper warnings,
    # sign with a Developer ID and notarize the DMG.
    codesign --force --sign - --timestamp=none "$APP/Contents/MacOS/rustify-cli"
    if [[ -n "${STUDIO_BIN:-}" ]]; then codesign --force --sign - --timestamp=none "$APP/Contents/MacOS/spotyrust-studio"; fi
    codesign --force --sign - --timestamp=none "$APP"
fi

codesign --verify --deep --strict "$APP"
if [[ "${APP_ONLY:-0}" == 1 ]]; then
    echo "$APP"
    exit 0
fi
DMG="$OUT/spotyrust-${VERSION}-macos-${ARCH}.dmg"
ZIP="$OUT/spotyrust-${VERSION}-macos-${ARCH}.zip"
rm -f "$DMG" "$ZIP"
mkdir -p "$OUT/dmg-stage"
cp -R "$APP" "$OUT/dmg-stage/"
if [[ "$ARCH" == arm64 ]]; then
    install -m 644 "$ROOT/scripts/Lyrics-3.2.txt" "$OUT/dmg-stage/Lyrics 3.2.txt"
    install -m 755 "$ROOT/scripts/install-alignment.command" "$OUT/dmg-stage/Install Lyrics 3.2.command"
fi
ln -s /Applications "$OUT/dmg-stage/Applications"
# CI disk images can remain transiently busy while macOS finishes mounting.
# Retry only contention. Surface every other failure immediately.
for attempt in 1 2 3 4; do
    if detail=$(hdiutil create -fs HFS+ -volname "spotyrust ${VERSION}" -srcfolder "$OUT/dmg-stage" -ov -format UDZO "$DMG" 2>&1); then
        break
    fi
    printf '%s\n' "$detail" >&2
    if [[ "$detail" != *"Resource busy"* || "$attempt" == 4 ]]; then
        exit 1
    fi
    sleep "$((attempt * 3))"
done
hdiutil verify "$DMG" >/dev/null
rm -rf "$OUT/dmg-stage"
ditto -c -k --sequesterRsrc --keepParent "$APP" "$ZIP"
echo "Created:"
ls -lh "$DMG" "$ZIP"
