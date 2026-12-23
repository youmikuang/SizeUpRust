//! 多语言：界面文案中英文对照表
//!
//! - `Lang::System` 跟随系统语言（首选语言以 `zh` 开头 → 中文，否则英文）
//! - 文案表为 `(key, 英文, 中文)` 三元组；未命中的 key 原样返回
//! - 新增文案直接在 [`STRINGS`] 末尾追加一行即可

use objc2_foundation::NSLocale;
use serde::Deserialize;

/// 界面语言
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Lang {
    /// 跟随系统
    System,
    English,
    Chinese,
}

impl Lang {
    /// 解析配置中的 `language` 字段
    pub fn parse(s: &str) -> Self {
        match s.trim().to_ascii_lowercase().as_str() {
            "zh" | "chinese" | "中文" => Self::Chinese,
            "en" | "english" => Self::English,
            _ => Self::System,
        }
    }

    /// `System` → 按系统首选语言决定；其余原样返回
    pub fn resolve(self) -> Self {
        match self {
            Self::System => {
                let sys_lang = preferred_language();
                if sys_lang.starts_with("zh") {
                    Self::Chinese
                } else {
                    Self::English
                }
            }
            other => other,
        }
    }

    /// 下拉菜单里的显示名称（各语言用自身文字书写，不随界面语言变化）
    pub fn display_name(self) -> &'static str {
        match self {
            Self::System => "🌐 跟随系统",
            Self::English => "🇺🇸 English",
            Self::Chinese => "🇨🇳 简体中文",
        }
    }

    pub fn is_chinese(self) -> bool {
        matches!(self, Self::Chinese)
    }
}

/// 系统首选语言的小写语言标签（如 "zh-hans-cn"）；无法读取时看 `LANG` 环境变量
fn preferred_language() -> String {
    let langs = NSLocale::preferredLanguages();
    if let Some(first) = langs.firstObject() {
        return first.to_string().to_ascii_lowercase();
    }
    std::env::var("LANG").unwrap_or_default().to_ascii_lowercase()
}

/// 取文案
pub fn tr(lang: Lang, key: &'static str) -> &'static str {
    let zh = lang.is_chinese();
    let found: Option<&'static str> = STRINGS
        .iter()
        .find(|(k, _, _)| *k == key)
        .map(|(_, en, zh_cn)| *if zh { zh_cn } else { en });
    if let Some(s) = found { s } else { key }
}

/// 快捷键配置字符串（"Ctrl+Alt+Cmd+Left"）→ 符号显示（"⌃⌥⌘←"）
pub fn hotkey_glyphs(spec: &str) -> String {
    let mut out = String::new();
    for token in spec.split('+') {
        let token = token.trim();
        if token.is_empty() {
            continue;
        }
        match token.to_ascii_lowercase().as_str() {
            "ctrl" | "control" => out.push('⌃'),
            "alt" | "option" => out.push('⌥'),
            "shift" => out.push('⇧'),
            "cmd" | "command" | "super" | "meta" => out.push('⌘'),
            _ => out.push_str(&key_glyph(token)),
        }
    }
    out
}

/// 单个按键名 → 符号（Shift 修饰时标点显示上档字符）
fn key_glyph(name: &str) -> String {
    match name.to_ascii_uppercase().as_str() {
        "LEFT" | "ARROWLEFT" => "←".into(),
        "RIGHT" | "ARROWRIGHT" => "→".into(),
        "UP" | "ARROWUP" => "↑".into(),
        "DOWN" | "ARROWDOWN" => "↓".into(),
        "SPACE" => "␣".into(),
        "RETURN" | "ENTER" => "↩".into(),
        "TAB" => "⇥".into(),
        "DELETE" | "BACKSPACE" => "⌫".into(),
        "ESCAPE" => "⎋".into(),
        "FORWARDDELETE" => "⌦".into(),
        "HOME" => "↖".into(),
        "END" => "↘".into(),
        "PAGEUP" => "⇞".into(),
        "PAGEDOWN" => "⇟".into(),
        "MINUS" => "-".into(),
        "EQUAL" => "=".into(),
        "BRACKETLEFT" => "[".into(),
        "BRACKETRIGHT" => "]".into(),
        "BACKSLASH" => "\\".into(),
        "SEMICOLON" => ";".into(),
        "QUOTE" => "'".into(),
        "BACKQUOTE" => "`".into(),
        "COMMA" => ",".into(),
        "PERIOD" => ".".into(),
        "SLASH" => "/".into(),
        other => other.to_string(),
    }
}

/// (key, English, 简体中文)
static STRINGS: &[(&str, &str, &str)] = &[
    // ---- 分页 ----
    ("tab.general", "General", "通用"),
    ("tab.shortcuts", "Shortcuts", "快捷键"),
    ("tab.margins", "Margins", "边距"),
    ("tab.partitions", "Partitions", "分区"),
    ("tab.advanced", "Advanced", "高级"),
    // ---- 菜单栏菜单 ----
    ("menu.disable_shortcuts", "Disable Shortcuts", "停用快捷键"),
    ("menu.preferences", "Preferences…", "偏好设置…"),
    ("menu.authorize", "Grant Accessibility Permission…", "授权辅助功能权限…"),
    ("menu.quit", "Quit SizeUpRust", "退出 SizeUpRust"),
    ("action.left", "Left", "向左"),
    ("action.right", "Right", "向右"),
    ("action.up", "Up", "向上"),
    ("action.down", "Down", "向下"),
    ("action.upper_left", "Upper Left", "左上"),
    ("action.upper_right", "Upper Right", "右上"),
    ("action.lower_left", "Lower Left", "左下"),
    ("action.lower_right", "Lower Right", "右下"),
    ("action.full_screen", "Full Screen", "全屏"),
    ("action.center", "Center", "居中"),
    ("action.snap_back", "SnapBack", "SnapBack 还原"),
    ("action.prev_monitor", "Prev Monitor", "上一个显示器"),
    ("action.next_monitor", "Next Monitor", "下一个显示器"),
    ("action.space_prev", "Space Prev", "上一个桌面空间"),
    ("action.space_next", "Space Next", "下一个桌面空间"),
    ("action.space_above", "Space Above", "上方桌面空间"),
    ("action.space_below", "Space Below", "下方桌面空间"),
    // ---- General ----
    ("gen.application", "Application", "应用"),
    ("gen.start_login", "Start SizeUpRust Automatically at Login", "登录时自动启动 SizeUpRust"),
    ("gen.show_prefs", "Show SizeUpRust Preferences on Launch", "启动时打开 SizeUpRust 偏好设置"),
    ("gen.appearance", "Appearance", "外观"),
    ("gen.menu_bar", "Show SizeUpRust in Menu Bar", "在菜单栏显示 SizeUpRust"),
    ("gen.tooltips", "Show Tooltips in Preferences", "偏好设置中显示工具提示"),
    ("gen.overlay", "Show Visual Action Overlay", "显示动作高亮框"),
    ("gen.updates", "Updates", "更新"),
    ("gen.auto_update", "Check for Updates Automatically", "自动检查更新"),
    ("gen.check_now", "Check for Updates Now", "立即检查更新"),
    ("gen.about", "About SizeUpRust", "关于 SizeUpRust"),
    ("gen.about_short", "About", "关于"),
    ("gen.quit", "Quit SizeUpRust", "退出 SizeUpRust"),
    ("gen.quit_short", "Quit", "退出"),
    ("gen.language", "Language", "界面语言"),
    ("gen.tt_start_login", "Launch SizeUpRust automatically when you log in", "登录系统时自动启动 SizeUpRust"),
    ("gen.tt_show_prefs", "Open the Preferences window when SizeUpRust starts", "SizeUpRust 启动时自动打开偏好设置窗口"),
    ("gen.tt_menu_bar", "Show the SizeUpRust icon in the menu bar", "在菜单栏显示 SizeUpRust 图标"),
    ("gen.tt_tooltips", "Show tooltips when hovering over controls in Preferences", "鼠标悬停在偏好设置的控件上时显示说明"),
    ("gen.tt_overlay", "Briefly highlight where the window was placed", "窗口移动后短暂显示高亮框"),
    ("gen.tt_auto_update", "Check for new versions automatically", "自动检查新版本"),
    ("gen.tt_check_now", "Check for updates now", "立即检查是否有新版本"),
    // ---- Shortcuts ----
    (
        "sc.intro",
        "Shortcuts perform a SizeUpRust action on the frontmost window in any application. Click the icon next to each action to show/hide that action in the SizeUpRust menu.",
        "快捷键对任意应用的最前端窗口执行 SizeUpRust 动作。点击每个动作旁的图标，可在 SizeUpRust 菜单中显示或隐藏该动作。",
    ),
    ("sc.split", "Split Screen Actions", "二分屏动作"),
    ("sc.quarter", "Quarter Screen (Quadrant) Actions", "四分屏动作"),
    ("sc.monitor", "Multiple Monitor Actions", "多显示器动作"),
    ("sc.spaces", "Spaces Actions", "桌面空间动作"),
    ("sc.snapback_group", "SnapBack Action", "SnapBack 动作"),
    ("sc.other", "Other Actions", "其他动作"),
    ("sc.left", "Send Window Left:", "窗口移至左侧："),
    ("sc.right", "Send Window Right:", "窗口移至右侧："),
    ("sc.up", "Send Window Up:", "窗口移至上方："),
    ("sc.down", "Send Window Down:", "窗口移至下方："),
    ("sc.upper_left", "Send Window Upper Left:", "窗口移至左上角："),
    ("sc.upper_right", "Send Window Upper Right:", "窗口移至右上角："),
    ("sc.lower_left", "Send Window Lower Left:", "窗口移至左下角："),
    ("sc.lower_right", "Send Window Lower Right:", "窗口移至右下角："),
    ("sc.prev_monitor", "Send Window Prev. Monitor:", "窗口移至上一个显示器："),
    ("sc.next_monitor", "Send Window Next Monitor:", "窗口移至下一个显示器："),
    ("sc.proportional", "Resize Windows Proportionally", "按比例调整窗口大小"),
    ("sc.space_prev", "Send Window Space Prev.:", "窗口移至上一个桌面空间："),
    ("sc.space_next", "Send Window Space Next:", "窗口移至下一个桌面空间："),
    ("sc.space_above", "Send Window Space Above:", "窗口移至上方桌面空间："),
    ("sc.space_below", "Send Window Space Below:", "窗口移至下方桌面空间："),
    ("sc.snapback", "SnapBack Window:", "SnapBack 还原窗口："),
    ("sc.full_screen", "Make Window Full Screen:", "窗口全屏："),
    ("sc.center", "Send Window Center:", "窗口居中："),
    ("sc.resize_to", "And Resize To...", "并调整尺寸为…"),
    ("sc.absolute", "Absolute Size", "绝对尺寸"),
    ("sc.relative", "Relative to Screen Size", "相对屏幕尺寸"),
    ("sc.enable", "Enable Shortcuts", "启用快捷键"),
    ("sc.restore", "Restore Defaults", "恢复默认"),
    ("sc.legend", "⇧ = Shift    ⌃ = Control (ctrl)    ⌥ = Option (alt)    ⌘ = Command (Apple)", "⇧ = Shift 上档    ⌃ = Control 控制    ⌥ = Option 选项    ⌘ = Command 命令"),
    ("sc.record_hint", "Click to Record Shortcut", "点击录制快捷键"),
    ("sc.tt_recorder", "Click, then press the key combination. Esc cancels.", "点击后按下组合键；按 Esc 取消录制。"),
    ("sc.tt_visible", "Show this action in the SizeUpRust menu", "在 SizeUpRust 菜单中显示该动作"),
    ("sc.tt_proportional", "Scale the window with the screen when moving to another display", "移动到其他显示器时按屏幕比例缩放窗口"),
    ("sc.tt_restore", "Restore all shortcuts to their defaults", "恢复全部快捷键为默认值"),
    ("sc.w", "w", "宽"),
    ("sc.h", "h", "高"),
    // ---- Margins ----
    ("mg.edge", "Screen Edge Margins", "屏幕边缘边距"),
    ("mg.partition", "Partition (Between Window) Margins", "分区（窗口之间）边距"),
    ("mg.enabled", "Enabled", "启用"),
    ("mg.tt_edge", "Space kept between the screen edges and windows", "窗口与屏幕边缘之间保留的空白"),
    ("mg.tt_partition", "Space kept between adjacent windows", "相邻窗口之间保留的空白"),
    // ---- Partitions ----
    ("pt.split", "Split Screen Partitions", "二分屏分区"),
    ("pt.quarter", "Quarter Screen Partitions", "四分屏分区"),
    ("pt.reset", "Reset", "重置"),
    ("pt.tt_split_v", "Width of the left/right portion", "左右区域的宽度比例"),
    ("pt.tt_split_h", "Height of the top/bottom portion", "上下区域的高度比例"),
    ("pt.tt_quarter_v", "Width of the left/right quarters", "左右四分区域的宽度比例"),
    ("pt.tt_quarter_h", "Height of the top/bottom quarters", "上下四分区域的高度比例"),
    ("pt.tt_reset", "Reset to 50%", "恢复为 50%"),
    // ---- Advanced ----
    ("menu.close", "Close", "关闭窗口"),
    ("menu.help", "Help", "帮助"),
    ("menu.about", "About", "关于"),
    ("menu.check_updates", "Check for Updates...", "检查更新..."),
    ("menu.online_help", "Online Help", "在线帮助"),
    ("adv.behavior", "Behavior", "行为"),
    (
        "adv.text",
        "These options are all \"best effort\", meaning that SizeUpRust will try to do what you want, but some windows simply don't behave well when asked to resize.",
        "这些选项均为“尽力而为”：SizeUpRust 会尽量按你的要求调整，但部分窗口在被要求改变尺寸时表现不佳。",
    ),
    ("adv.center_unresized", "Center Windows That Don't Resize Fully", "未完全调整尺寸的窗口仍居中"),
    ("adv.keep_bounds", "Try To Keep Windows in Bounds", "尽量保持窗口在屏幕范围内"),
    ("adv.drawers", "Take Drawers into Account when Resizing", "调整尺寸时考虑抽屉面板"),
    ("adv.tt_center_unresized", "If a window refuses to resize, center it at its actual size", "应用拒绝调整窗口尺寸时，按实际尺寸居中"),
    ("adv.tt_keep_bounds", "Pull windows back if they end up outside the visible screen", "窗口超出屏幕可见区域时拉回"),
    ("adv.tt_drawers", "Include a window's drawer when measuring its size", "计算窗口尺寸时把抽屉面板计算在内"),
    // ---- 辅助功能权限 ----
    ("perm.title", "Accessibility Permission Required", "需要辅助功能权限"),
    (
        "perm.body",
        "SizeUpRust needs Accessibility access to move and resize windows. Enable SizeUpRust in System Settings → Privacy & Security → Accessibility.",
        "SizeUpRust 需要辅助功能权限才能移动和调整窗口。请在「系统设置 → 隐私与安全性 → 辅助功能」中勾选 SizeUpRust。",
    ),
    ("perm.open", "Open System Settings", "打开系统设置"),
    ("perm.later", "Later", "以后"),
    // ---- 检查更新 ----
    ("update.window_title", "Software Update", "软件更新"),
    ("update.checking", "Checking for updates...", "正在检查更新…"),
    ("update.cancel", "Cancel", "取消"),
    ("update.ok", "OK", "好"),
    (
        "update.title",
        "SizeUpRust {version} is available",
        "发现新版本 {version}",
    ),
    (
        "update.available",
        "You have {current}. Download and install {version} now? The app will restart automatically.",
        "当前版本为 {current}，是否立即下载并安装 {version}？安装完成后会自动重启。",
    ),
    ("update.download", "Download & Install", "下载并安装"),
    ("update.later", "Later", "稍后"),
    ("update.downloading_title", "Downloading Update", "正在下载更新"),
    (
        "update.downloading",
        "Downloading SizeUpRust {version}…",
        "正在下载 SizeUpRust {version}…",
    ),
    ("update.ready_title", "Update Ready", "更新已就绪"),
    (
        "update.ready",
        "SizeUpRust {version} has been downloaded. Quit, install it, and relaunch now?",
        "已下载 SizeUpRust {version}，是否立即退出、安装并重新打开？",
    ),
    ("update.install_now", "Install and Relaunch", "安装并重启"),
    ("update.install_failed_title", "Update Failed", "更新失败"),
    (
        "update.install_failed",
        "Could not download or install the update: {error}",
        "下载或安装更新失败：{error}",
    ),
    ("update.latest_title", "You're Up to Date", "已是最新版本"),
    (
        "update.latest",
        "Version {version} is the latest version.",
        "当前版本 {version} 已是最新版本。",
    ),
    ("update.none_title", "No Releases Yet", "暂无发布版本"),
    (
        "update.none",
        "Try again later, or visit: {url}",
        "请稍后再试，或访问：{url}",
    ),
    ("update.failed_title", "Update Check Failed", "检查更新失败"),
    (
        "update.failed",
        "Check your network connection, or visit: {url}",
        "请检查网络连接，或访问：{url}",
    ),
    ("about.credits", "SizeUpRust — an open-source Rust window manager.\nhttps://github.com/youmikuang/SizeUpRust.git", "SizeUpRust — 开源 Rust 窗口管理工具。\nhttps://github.com/youmikuang/SizeUpRust.git"),
    ("alert.occupied", "This shortcut is already used by “{action}”.", "该快捷键已被“{action}”占用。"),
];

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resolves_language_config_values() {
        assert_eq!(Lang::parse("zh"), Lang::Chinese);
        assert_eq!(Lang::parse("EN"), Lang::English);
        assert_eq!(Lang::parse(""), Lang::System);
        assert_eq!(Lang::parse("system"), Lang::System);
        assert_eq!(Lang::English.resolve(), Lang::English);
        assert_eq!(Lang::Chinese.resolve(), Lang::Chinese);
    }

    #[test]
    fn language_picker_has_flags_and_globe() {
        assert_eq!(Lang::System.display_name(), "🌐 跟随系统");
        assert!(Lang::English.display_name().starts_with("🇺🇸 "));
        assert!(Lang::Chinese.display_name().starts_with("🇨🇳 "));
        assert!(Lang::System.display_name().starts_with("🌐 "));
        assert_eq!(Lang::parse("zh").resolve(), Lang::Chinese);
    }

    #[test]
    fn translates_every_registered_key() {
        for (k, en, zh) in STRINGS {
            assert!(!k.is_empty() && !en.is_empty(), "{k}");
            assert_eq!(tr(Lang::English, k), *en);
            assert_eq!(tr(Lang::Chinese, k), *zh);
        }
        assert_eq!(tr(Lang::English, "nope"), "nope");
    }

    #[test]
    fn every_ui_key_is_translated() {
        // UI 里硬编码引用的 key：漏掉任意一条都会让切换语言后显示成 key 本身
        const UI_KEYS: &[&str] = &[
            "tab.general", "tab.shortcuts", "tab.margins", "tab.partitions", "tab.advanced",
            "gen.about", "gen.quit", "gen.language", "menu.close", "about.credits",
            "sc.record_hint", "alert.occupied",
        ];
        for key in UI_KEYS {
            assert_ne!(tr(Lang::English, key), *key, "英文缺少文案: {key}");
            assert_ne!(tr(Lang::Chinese, key), *key, "中文缺少文案: {key}");
        }
    }

    #[test]
    fn renders_hotkey_glyphs() {
        assert_eq!(hotkey_glyphs("Ctrl+Alt+Cmd+Left"), "⌃⌥⌘←");
        assert_eq!(hotkey_glyphs("Shift+Ctrl+Alt+Up"), "⇧⌃⌥↑");
        assert_eq!(hotkey_glyphs("Ctrl+Alt+Cmd+Slash"), "⌃⌥⌘/");
        assert_eq!(hotkey_glyphs("Ctrl+Cmd+KeyM"), "⌃⌘KEYM");
    }
}
