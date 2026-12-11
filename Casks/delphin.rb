cask "delphin" do
  version "0.1.0"
  sha256 "0b2e7bdec2286dd271d7c62025e39f65e918c66a611ce7d2ff2193775fcef2f5"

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
