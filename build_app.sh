#!/bin/bash
#
# build_app.sh — 构建 SizeUpRust.app
#
# 功能：
#   1. 执行 cargo build --release
#   2. 创建标准 .app 目录结构 SizeUpRust.app/Contents/MacOS/
#   3. 生成包含 LSUIElement = true 的 Info.plist（无 Dock 图标）
#   4. 对 .app 进行本地自签名（codesign --force --deep --sign -）
#
# 为什么需要打包成 .app：
#   macOS 的「辅助功能（Accessibility）」权限按代码签名/路径识别应用。
#   裸二进制每次重新编译后签名信息变化，会导致已授权的权限失效。
#   打包为固定 Bundle ID 的 .app 并自签名后，权限可持久保留。
#
# 用法：
#   ./build_app.sh           # 构建到 ./target/SizeUpRust.app
#   ./build_app.sh --open    # 构建后自动打开 .app

set -euo pipefail

# cargo 安装在 ~/.cargo/bin/，确保在 PATH 里（无论从 Finder/IDE 还是终端启动都能找到）
export PATH="$HOME/.cargo/bin:$PATH"

APP_NAME="SizeUpRust"
BUNDLE_ID="com.sizeup-rust.app"
SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
cd "$SCRIPT_DIR"

APP_DIR="target/${APP_NAME}.app"
CONTENTS_DIR="${APP_DIR}/Contents"
MACOS_DIR="${CONTENTS_DIR}/MacOS"
RESOURCES_DIR="${CONTENTS_DIR}/Resources"

echo "==> [1/5] cargo build --release"
cargo build --release

echo "==> [2/5] 创建 .app 目录结构"
rm -rf "$APP_DIR"
mkdir -p "$MACOS_DIR" "$RESOURCES_DIR"
cp "target/release/sizeup-rust" "${MACOS_DIR}/${APP_NAME}"
chmod +x "${MACOS_DIR}/${APP_NAME}"

echo "==> [3/5] 生成应用图标 AppIcon.icns"
# 图标由 Rust 代码在编译期用 SDF 渲染（src/app_icon.rs），不依赖任何外部图片文件。
# 用二进制自身的 --dump-icon 子命令输出 iconutil 兼容的 .iconset，再打包成 .icns。
ICONSET_DIR="$(mktemp -d)/AppIcon.iconset"
"target/release/sizeup-rust" --dump-icon "$ICONSET_DIR" >/dev/null
iconutil -c icns "$ICONSET_DIR" -o "${RESOURCES_DIR}/AppIcon.icns"
rm -rf "$(dirname "$ICONSET_DIR")"

echo "==> [4/5] 生成 Info.plist"
# 标准 About 面板从主 bundle 的 Credits.rtf 读取说明文字（GitHub 图标 + 项目地址）
cp "assets/about/Credits.rtf" "${RESOURCES_DIR}/Credits.rtf"
# 8K 超高清主图（Finder/预览用；.icns 仍保持系统支持的 1024pt 上限）
cp "assets/app/icon_8192x8192.png" "${RESOURCES_DIR}/AppIcon-8k.png"
cat > "${CONTENTS_DIR}/Info.plist" <<PLIST
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
    <key>CFBundleName</key>
    <string>${APP_NAME}</string>
    <key>CFBundleDisplayName</key>
    <string>SizeUpRust</string>
    <key>CFBundleIdentifier</key>
    <string>${BUNDLE_ID}</string>
    <key>CFBundleVersion</key>
    <string>0.1.0</string>
    <key>CFBundleShortVersionString</key>
    <string>0.1.0</string>
    <key>CFBundlePackageType</key>
    <string>APPL</string>
    <key>CFBundleExecutable</key>
    <string>${APP_NAME}</string>
    <key>CFBundleIconFile</key>
    <string>AppIcon</string>
    <key>LSMinimumSystemVersion</key>
    <string>12.0</string>
    <!-- LSUIElement = true：仅显示菜单栏图标，不在 Dock 中显示 -->
    <key>LSUIElement</key>
    <true/>
    <key>NSHighResolutionCapable</key>
    <true/>
</dict>
</plist>
PLIST

echo "==> [5/5] 代码签名"
# 关键：辅助功能（TCC）授权按「签名身份」识别应用。ad-hoc 签名每次重新编译 CDHash 都会变，
# 导致旧授权失效（表现为"明明授权了还是不能用"）。所以优先用本地自签证书：
#   identity 固定 → 重新编译后 TCC 仍认得这个应用，授权一次长期有效。
# 首次创建证书的步骤见脚本末尾说明；没有证书时退回 ad-hoc。
SIGN_IDENTITY="SizeUp Rust Local Signing"
if security find-identity -v -p codesigning 2>/dev/null | grep -q "\"${SIGN_IDENTITY}\""; then
    echo "    使用本地签名证书: ${SIGN_IDENTITY}"
    codesign --force --deep --sign "${SIGN_IDENTITY}" --identifier "$BUNDLE_ID" "$APP_DIR"
else
    echo "    ⚠️  未找到本地签名证书，退回 ad-hoc 签名（每次重新编译后需重新授权辅助功能）"
    codesign --force --deep --sign - --identifier "$BUNDLE_ID" "$APP_DIR"
fi

# --install：把 .app 复制到 /Applications，方便在 Finder / 启动台中找到，
# 也避免 cargo clean 误删。复制后需对 /Applications 中的副本重新签名（路径变了）。
INSTALL_DIR="/Applications/${APP_NAME}.app"
if [[ "${1:-}" == "--install" || "${1:-}" == "-i" ]]; then
    echo "==> 安装到 ${INSTALL_DIR}"
    pkill -f "${APP_NAME}.app/Contents/MacOS/${APP_NAME}" 2>/dev/null || true
    rm -rf "$INSTALL_DIR"
    cp -R "$APP_DIR" "$INSTALL_DIR"
    if security find-identity -v -p codesigning 2>/dev/null | grep -q "\"${SIGN_IDENTITY}\""; then
        codesign --force --deep --sign "${SIGN_IDENTITY}" --identifier "$BUNDLE_ID" "$INSTALL_DIR"
    else
        codesign --force --deep --sign - --identifier "$BUNDLE_ID" "$INSTALL_DIR"
    fi
    echo "✅ 已安装: ${INSTALL_DIR}"
    echo "   请从 /Applications 启动 SizeUpRust.app"
fi

echo ""
echo "✅ 构建完成: ${SCRIPT_DIR}/${APP_DIR}"
echo ""
echo "用法："
echo "  ./build_app.sh            # 仅构建到 target/"
echo "  ./build_app.sh --install  # 构建并安装到 /Applications（推荐）"
echo "  ./build_app.sh --open     # 构建后直接启动"
echo ""
echo "首次运行："
echo "  在「系统设置 → 隐私与安全性 → 辅助功能」中授权 SizeUpRust"
echo "  （也可在菜单栏图标的「设置」中点击「授权辅助功能权限…」）"
echo ""
echo "首次使用建议创建本地签名证书（一次性，之后重新编译无需再授权）："
echo "  1. 钥匙串访问 → 证书助理 → 创建证书 → 名称填 'SizeUp Rust Local Signing'，类型「代码签名」"
echo "  2. 在钥匙串里把该证书的「代码签名」信任设为「始终信任」"
echo "  3. 重开终端后重新运行本脚本"
echo ""
echo "若授权状态异常，重置后重新授权："
echo "  tccutil reset Accessibility ${BUNDLE_ID}"

if [[ "${1:-}" == "--open" ]]; then
    open "$APP_DIR"
fi
