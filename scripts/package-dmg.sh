#!/bin/sh
set -eu

APP_PATH="target/release/Delphin.app"
BG_IMAGE="bundle/dmg-background.png"
VOL_NAME="Delphin"
OUT_DMG="${1:-Delphin-macos-arm64.dmg}"

if [ ! -d "$APP_PATH" ]; then
    echo "error: $APP_PATH not found. Run scripts/bundle-macos.sh first." >&2
    exit 1
fi

WORK_DIR="$(mktemp -d)"
STAGING="$WORK_DIR/staging"
RW_DMG="$WORK_DIR/rw.dmg"
MOUNT_DIR=""

cleanup() {
    if [ -n "$MOUNT_DIR" ] && [ -d "$MOUNT_DIR" ]; then
        hdiutil detach "$MOUNT_DIR" -quiet >/dev/null 2>&1 || hdiutil detach "$MOUNT_DIR" -force -quiet >/dev/null 2>&1 || true
    fi
    rm -rf "$WORK_DIR"
}
trap cleanup EXIT

mkdir -p "$STAGING/.background"
cp -R "$APP_PATH" "$STAGING/Delphin.app"
ln -s /Applications "$STAGING/Applications"
if [ -f "$BG_IMAGE" ]; then
    cp "$BG_IMAGE" "$STAGING/.background/dmg-background.png"
fi
if [ -f "bundle/icon.icns" ]; then
    cp "bundle/icon.icns" "$STAGING/.VolumeIcon.icns"
fi

rm -f "$OUT_DMG"
hdiutil create \
    -volname "$VOL_NAME" \
    -srcfolder "$STAGING" \
    -ov \
    -format UDRW \
    "$RW_DMG" >/dev/null

ATTACH_OUT="$(hdiutil attach -readwrite -noverify -noautoopen "$RW_DMG")"
MOUNT_DIR="$(printf '%s\n' "$ATTACH_OUT" | awk -F'\t' '/\/Volumes\// {print $NF; exit}')"

if [ -n "$MOUNT_DIR" ] && [ -d "$MOUNT_DIR" ]; then
    if command -v SetFile >/dev/null 2>&1 && [ -f "$MOUNT_DIR/.VolumeIcon.icns" ]; then
        SetFile -a C "$MOUNT_DIR" >/dev/null 2>&1 || true
    fi

    # Write Finder icon layout & background picture directly into .DS_Store (works in headless CI too).
    python3 scripts/gen_dmg_dsstore.py "$MOUNT_DIR/.DS_Store" "$MOUNT_DIR"

    sync
    hdiutil detach "$MOUNT_DIR" -quiet || hdiutil detach "$MOUNT_DIR" -force -quiet
    MOUNT_DIR=""
fi

hdiutil convert "$RW_DMG" \
    -format UDZO \
    -imagekey zlib-level=9 \
    -ov \
    -o "$OUT_DMG" >/dev/null

echo "Built $OUT_DMG ($(du -sh "$OUT_DMG" | awk '{print $1}'))"
