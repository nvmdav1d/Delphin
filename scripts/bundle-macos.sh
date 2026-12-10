#!/bin/sh
set -eu

APP="target/release/Delphin.app"
rm -rf "$APP"
mkdir -p "$APP/Contents/MacOS" "$APP/Contents/Resources"

cp target/release/delphin "$APP/Contents/MacOS/delphin"
cp target/release/delphin-notify "$APP/Contents/MacOS/delphin-notify"
cp bundle/Info.plist "$APP/Contents/Info.plist"
cp bundle/icon.icns "$APP/Contents/Resources/icon.icns"

# Build Finder Sync Extension (adds right-click menu on blank space & items in Finder)
APPEX="$APP/Contents/PlugIns/DelphinFinder.appex"
if command -v clang >/dev/null 2>&1 && [ -f bundle/FinderSync/FinderSync.m ]; then
    mkdir -p "$APPEX/Contents/MacOS"
    cp bundle/FinderSync/Info.plist "$APPEX/Contents/Info.plist"
    clang -fobjc-arc -fmodules -mmacosx-version-min=13.0 \
        -e _NSExtensionMain \
        -framework Foundation -framework AppKit -framework FinderSync \
        bundle/FinderSync/FinderSync.m \
        -o "$APPEX/Contents/MacOS/DelphinFinder"
fi

if command -v xattr >/dev/null 2>&1; then
    xattr -cr "$APP" >/dev/null 2>&1 || true
fi

if command -v codesign >/dev/null 2>&1; then
    codesign --force --sign - "$APP/Contents/MacOS/delphin-notify"
    if [ -d "$APPEX" ]; then
        codesign --force --sign - --entitlements bundle/FinderSync/FinderSync.entitlements "$APPEX"
    fi
    codesign --force --sign - "$APP"
fi

# Register with macOS Launch Services, PlugInKit, and pbs so Finder integration activates immediately.
LSREG="/System/Library/Frameworks/CoreServices.framework/Frameworks/LaunchServices.framework/Support/lsregister"
if [ -x "$LSREG" ]; then
    "$LSREG" -f "$APP" >/dev/null 2>&1 || true
fi
if [ -d "$APPEX" ] && command -v pluginkit >/dev/null 2>&1; then
    pluginkit -a "$APPEX" >/dev/null 2>&1 || true
    pluginkit -e use -i dev.delphin.app.FinderSync >/dev/null 2>&1 || true
fi
if [ -x "/System/Library/CoreServices/pbs" ]; then
    /System/Library/CoreServices/pbs -flush >/dev/null 2>&1 || true
    /System/Library/CoreServices/pbs -update >/dev/null 2>&1 || true
fi

echo "Built $APP"
