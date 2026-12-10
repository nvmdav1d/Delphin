#!/bin/sh
set -eu

APP="target/release/Delphin.app"
rm -rf "$APP"
mkdir -p "$APP/Contents/MacOS" "$APP/Contents/Resources"

cp target/release/delphin "$APP/Contents/MacOS/delphin"
cp target/release/delphin-notify "$APP/Contents/MacOS/delphin-notify"
cp bundle/Info.plist "$APP/Contents/Info.plist"
cp bundle/icon.icns "$APP/Contents/Resources/icon.icns"

if command -v codesign >/dev/null 2>&1; then
    codesign --force --deep --sign - "$APP"
fi

# Register with macOS Launch Services so Finder right-click Services ("Open in Delphin") appear immediately.
LSREG="/System/Library/Frameworks/CoreServices.framework/Frameworks/LaunchServices.framework/Support/lsregister"
if [ -x "$LSREG" ]; then
    "$LSREG" -f "$APP" >/dev/null 2>&1 || true
fi
if [ -x "/System/Library/CoreServices/pbs" ]; then
    /System/Library/CoreServices/pbs -flush >/dev/null 2>&1 || true
    /System/Library/CoreServices/pbs -update >/dev/null 2>&1 || true
fi

echo "Built $APP"
