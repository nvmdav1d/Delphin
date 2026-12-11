#!/bin/sh
set -eu

VERSION="${1:-0.1.0}"
DMG_PATH="${2:-Delphin-macos-arm64.dmg}"
TAG="${3:-latest}"
CASK_FILE="Casks/delphin.rb"

if [ ! -f "$DMG_PATH" ]; then
    echo "error: DMG not found at $DMG_PATH" >&2
    exit 1
fi

SHA256="$(shasum -a 256 "$DMG_PATH" | awk '{print $1}')"
URL="https://github.com/nvmdav1d/Delphin/releases/download/${TAG}/Delphin-macos-arm64.dmg"

cat > "$CASK_FILE" <<EOF
cask "delphin" do
  version "$VERSION"
  sha256 "$SHA256"

  url "$URL"
  name "Delphin"
  desc "Native macOS GPU-accelerated terminal built for coding agents"
  homepage "https://nvmdav1d.github.io/Delphin/"

  depends_on arch: :arm64
  depends_on macos: ">= :ventura"

  app "Delphin.app"
  binary "#{appdir}/Delphin.app/Contents/MacOS/delphin-notify"

  zap trash: [
    "~/.config/delphin",
    "~/Library/Preferences/dev.delphin.app.plist",
    "~/Library/Saved Application State/dev.delphin.app.savedState",
  ]

  caveats <<~EOS
    Delphin is currently ad-hoc signed (not Apple Developer notarized).
    If macOS Gatekeeper blocks the first launch, run:
      xattr -cr /Applications/Delphin.app
  EOS
end
EOF

echo "Updated $CASK_FILE (version=$VERSION, tag=$TAG, sha256=$SHA256)"
