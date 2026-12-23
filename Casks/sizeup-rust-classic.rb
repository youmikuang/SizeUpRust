cask "sizeup-rust-classic" do
  version :latest
  sha256 :no_check

  on_arm do
    url "https://github.com/youmikuang/SizeUpRust/releases/latest/download/SizeUpRust-Classic-arm64.dmg"
  end
  on_intel do
    url "https://github.com/youmikuang/SizeUpRust/releases/latest/download/SizeUpRust-Classic-intel.dmg"
  end

  name "SizeUpRust (Classic)"
  desc "Classic SizeUp-style build of SizeUpRust"
  homepage "https://github.com/youmikuang/SizeUpRust"

  auto_updates true
  depends_on macos: ">= :monterey"
  conflicts_with cask: "sizeup-rust"

  app "SizeUpRust.app"

  caveats <<~EOS
    Classic 与标准版共用同一个 Bundle ID 和辅助功能授权，二者不能同时安装。
  EOS

  zap trash: [
    "~/.config/sizeup-rust",
  ]
end
