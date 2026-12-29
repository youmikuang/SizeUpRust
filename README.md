# SizeUpRust

**中文** | [English](README.en.md)

SizeUpRust 是一款 macOS 菜单栏窗口管理工具，用 Rust 编写的 [SizeUp](https://www.irradiatedsoftware.com/sizeup/) 复刻版。通过全局快捷键或菜单栏图标，可以把当前窗口快速移动到屏幕的左半边、右半边、四分之一区域，也可以全屏、居中或发送到相邻显示器和桌面空间。

应用只在菜单栏显示一个图标，不占用 Dock 位置。

## 功能

- **窗口布局**：二分屏（左、右、上、下）、四分屏（四个角落）、全屏、居中、还原到移动前的位置。
- **连续按键循环**：连续按同一方向键时，窗口在 1/2、1/3、2/3 宽度或高度之间循环切换。
- **多显示器与桌面空间**：把窗口发送到上一个或下一个显示器，或移动到相邻的桌面空间。
- **全局快捷键**：所有动作都可以自定义快捷键，也可以整体停用；停用时菜单栏图标变为灰色。
- **偏好设置**：通用、快捷键、边距、分区、高级五个分页，所有修改即时生效。
- **中英文界面**：可跟随系统，或固定为 English 或简体中文。
- **动作高亮框**：执行动作时，在窗口的目标位置短暂显示高亮提示。
- **自动检查更新与登录时启动**。

## 安装

### 下载安装

到 [Releases](https://github.com/youmikuang/SizeUpRust/releases) 页面下载 DMG，把 `SizeUpRust.app` 拖到「应用程序」文件夹。

- `SizeUpRust-arm64.dmg` / `SizeUpRust-intel.dmg`：标准版（Apple Silicon / Intel）

### Homebrew

仓库内提供了 Cask：

```bash
brew install --cask ./Casks/sizeup-rust.rb
```

发布版本同时支持 Apple Silicon 和 Intel 芯片的 Mac，系统要求 macOS 12 或更高版本。

### 从源码构建

需要 Rust 工具链和 Xcode 命令行工具。

```bash
git clone https://github.com/youmikuang/SizeUpRust.git
cd SizeUpRust
./build_app.sh            # 构建到 target/SizeUpRust.app
./build_app.sh --install  # 构建并安装到 /Applications
./build_app.sh --open     # 构建后直接启动
```

应用图标在编译时由代码生成，不依赖外部图片文件。

## 首次运行

SizeUpRust 需要辅助功能权限才能移动窗口。第一次启动后，打开「系统设置 → 隐私与安全性 → 辅助功能」，勾选 SizeUpRust。

从源码构建时，建议先创建一个本地代码签名证书，这样重新编译后不需要重新授权：

1. 打开「钥匙串访问」，选择「证书助理 → 创建证书」，名称填 `SizeUp Rust Signing`，类型选「代码签名」。
2. 在钥匙串中把该证书的「代码签名」信任设为「始终信任」。
3. 重新运行构建脚本，脚本会自动使用这个证书签名。

也可以直接运行脚本一次性生成证书、导入钥匙串并导出供 CI 使用的 `.p12`：

```bash
./scripts/setup_signing_cert.sh
```

正式版（GitHub Actions 构建）也使用同一个证书名 `SizeUp Rust Signing` 和同一个 Bundle ID 签名，因此更新正式版或在本机测试版与正式版之间切换时，辅助功能授权不会失效。CI 需要仓库 Secrets 中的 `MACOS_SIGNING_CERT_BASE64`（把证书从钥匙串导出为 `.p12` 后 base64）和 `MACOS_SIGNING_CERT_PASSWORD`；未配置时会回退 ad-hoc 签名。也可以按需设置 `MACOS_SIGN_IDENTITY`。

如果授权状态异常，可以重置后重新授权：

```bash
tccutil reset Accessibility com.sizeup-rust.app
```

## 默认快捷键

| 动作 | 快捷键 |
| --- | --- |
| 左半屏 / 右半屏 / 上半屏 / 下半屏 | `Ctrl+Alt+Cmd+←` / `→` / `↑` / `↓` |
| 左上 / 右上 / 右下 / 左下 | `Shift+Ctrl+Alt+←` / `↑` / `→` / `↓` |
| 全屏 | `Ctrl+Alt+Cmd+M` |
| 居中 | `Ctrl+Alt+Cmd+C` |
| 还原 | `Ctrl+Alt+Cmd+/` |
| 上一个 / 下一个显示器 | `Ctrl+Alt+←` / `Ctrl+Alt+→` |
| 上一个 / 下一个桌面空间 | `Ctrl+Cmd+←` / `Ctrl+Cmd+→` |

所有快捷键都可以在偏好设置的「快捷键」分页中修改，也可以隐藏不需要出现在菜单里的动作。在菜单栏图标中勾选「停用快捷键」可以临时停用全部快捷键，菜单仍可使用。

### 已知限制

- 把窗口移动到其他桌面空间依赖 macOS 的私有接口。在系统完整性保护（SIP）完全开启的默认配置下，这一操作可能被系统拒绝，此时窗口不会移动，其他动作不受影响。
- 部分应用会拒绝调整窗口尺寸，遇到这种情况，窗口会按实际尺寸尽量放置在目标位置。

## 设置项

| 分页 | 内容 |
| --- | --- |
| 通用 | 登录时启动、启动时打开偏好设置、在菜单栏显示图标、动作高亮框、工具提示、自动检查更新、界面语言、居中时的窗口尺寸 |
| 快捷键 | 快捷键总开关、录制和修改各动作的快捷键、隐藏菜单中的动作 |
| 边距 | 屏幕四周边距、相邻窗口之间的间距 |
| 分区 | 二分屏和四分屏的分界线位置 |
| 高级 | 窗口未完全调整尺寸时仍居中、窗口超出屏幕时拉回、调整尺寸时考虑抽屉面板 |

配置保存在 `~/.config/sizeup-rust/config.toml`，也可以直接编辑这个文件。

## 说明

SizeUpRust 是对 SizeUp 的非官方复刻，界面布局与图标参考了原版软件，与 Irradiated Software 没有关联。原版 SizeUp 的相关权利归其作者所有。

## 许可证

[MIT License](LICENSE)
