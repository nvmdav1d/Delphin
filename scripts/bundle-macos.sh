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

echo "Built $APP"
