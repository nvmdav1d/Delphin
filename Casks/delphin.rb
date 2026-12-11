cask "delphin" do
  version "0.1.0"
  sha256 "4fbf2e306cb79545faa1d5f843c946f63aa1aec9e7df6a975176de04a13b08dc"

  url "https://github.com/nvmdav1d/Delphin/releases/download/latest/Delphin-macos-arm64.dmg"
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
