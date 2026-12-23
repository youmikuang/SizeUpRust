cask "sizeup-rust" do
  version :latest
  sha256 :no_check

  on_arm do
    url "https://github.com/youmikuang/SizeUpRust/releases/latest/download/SizeUpRust-arm64.dmg"
  end
  on_intel do
    url "https://github.com/youmikuang/SizeUpRust/releases/latest/download/SizeUpRust-intel.dmg"
  end

  name "SizeUpRust"
  desc "Menu bar window manager inspired by SizeUp"
  homepage "https://github.com/youmikuang/SizeUpRust"

  auto_updates true
  depends_on macos: ">= :monterey"
  conflicts_with cask: "sizeup-rust-classic"

  app "SizeUpRust.app"

  zap trash: [
    "~/.config/sizeup-rust",
  ]
end
