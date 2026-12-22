//! 配置文件模块：`~/.config/sizeup-rust/config.toml`
//!
//! - 首次启动若配置文件不存在，自动创建目录并写入默认配置
//! - 结构体字段与默认 `config.toml` 的字段名和层级完全一致
//! - 偏好设置窗口中的改动会立即生效并写回文件（见 `main.rs::save_config`）

use std::fs;
use std::path::{Path, PathBuf};

use serde::Deserialize;

/// 默认配置文件内容（与仓库根目录的 `config.toml` 完全一致，编译期内嵌）
pub const DEFAULT_CONFIG: &str = include_str!("../config.toml");

/// 配置文件路径：`~/.config/sizeup-rust/config.toml`
pub fn config_path() -> PathBuf {
    let home = std::env::var("HOME").unwrap_or_else(|_| ".".to_string());
    Path::new(&home)
        .join(".config")
        .join("sizeup-rust")
        .join("config.toml")
}

/// 顶层配置
#[derive(Debug, Clone, Deserialize)]
#[serde(default)]
pub struct Config {
    pub general: GeneralConfig,
    pub behavior: BehaviorConfig,
    pub margins: MarginsConfig,
    pub partitions: PartitionsConfig,
    pub shortcuts: ShortcutsConfig,
}

/// Center 动作的尺寸模式
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum CenterResizeMode {
    /// 保持窗口原有尺寸
    Keep,
    /// 调整为固定像素尺寸（`center_width` × `center_height`）
    Absolute,
    /// 按屏幕可用区域比例缩放（`center_width_ratio` × `center_height_ratio`）
    Relative,
}

impl std::str::FromStr for CenterResizeMode {
    type Err = String;
    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s.trim().to_ascii_lowercase().as_str() {
            "keep" => Ok(Self::Keep),
            "absolute" => Ok(Self::Absolute),
            "relative" => Ok(Self::Relative),
            other => Err(format!("未知的 center_resize_mode: {other}（可选 keep / absolute / relative）")),
        }
    }
}

/// `[general]` 段
#[derive(Debug, Clone, Deserialize)]
#[serde(default)]
pub struct GeneralConfig {
    /// 连续按同一方向键时，是否在 1/2 -> 1/3 -> 2/3 之间循环
    pub enable_thirds_cycling: bool,
    /// Center 动作的尺寸模式
    pub center_resize_mode: CenterResizeMode,
    /// Center 动作 absolute 模式下的像素宽度
    pub center_width: f64,
    /// Center 动作 absolute 模式下的像素高度
    pub center_height: f64,
    /// Center 动作 relative 模式下的宽度比例
    pub center_width_ratio: f64,
    /// Center 动作 relative 模式下的高度比例
    pub center_height_ratio: f64,
    /// 启动时是否打开偏好设置（本复刻版暂无独立偏好窗口，字段仅为兼容原版配置）
    pub show_preferences_on_launch: bool,
    /// 是否在菜单栏显示图标（对应原版「Show SizeUp in Menu Bar」）
    pub show_in_menu_bar: bool,
    /// 执行动作时是否显示半透明高亮框（对应原版「Show Visual Action Overlay」）
    pub show_action_overlay: bool,
    /// 偏好设置中是否显示工具提示
    pub show_tooltips: bool,
    /// 是否自动检查更新
    pub check_updates: bool,
    /// 界面语言：`system`（跟随系统）/ `en` / `zh`
    pub language: String,
}

impl Default for GeneralConfig {
    fn default() -> Self {
        Self {
            enable_thirds_cycling: true,
            center_resize_mode: CenterResizeMode::Relative,
            center_width: 800.0,
            center_height: 600.0,
            center_width_ratio: 0.70,
            center_height_ratio: 0.75,
            show_preferences_on_launch: false,
            show_in_menu_bar: true,
            show_action_overlay: true,
            show_tooltips: true,
            check_updates: false,
            language: "zh".into(),
        }
    }
}

/// `[behavior]` 段（对应原版 SizeUp「Advanced」面板）
#[derive(Debug, Clone, Deserialize)]
#[serde(default)]
pub struct BehaviorConfig {
    /// 若应用拒绝把窗口缩放到目标尺寸，按实际尺寸重新居中
    pub center_if_not_fully_resized: bool,
    /// 布局后若窗口超出屏幕可见区域，尽量拉回屏幕内
    pub keep_in_bounds: bool,
    /// 调整尺寸时把窗口的侧边抽屉（AXDrawer）考虑在内
    pub account_for_drawers: bool,
    /// 移动到其他显示器时按屏幕比例缩放窗口（对应原版「Resize Windows Proportionally」）
    pub resize_proportionally: bool,
}

impl Default for BehaviorConfig {
    fn default() -> Self {
        Self {
            center_if_not_fully_resized: true,
            keep_in_bounds: true,
            account_for_drawers: true,
            resize_proportionally: false,
        }
    }
}

/// `[margins]` 段
#[derive(Debug, Clone, Deserialize)]
#[serde(default)]
pub struct MarginsConfig {
    pub screen_top: f64,
    pub screen_bottom: f64,
    pub screen_left: f64,
    pub screen_right: f64,
    /// 相邻窗口之间的间距（像素，对应原版「Partition (Between Window) Margins」）
    pub window_gap: f64,
    /// 是否启用屏幕边缘边距
    pub screen_enabled: bool,
    /// 是否启用窗口间距
    pub partition_enabled: bool,
}

impl Default for MarginsConfig {
    fn default() -> Self {
        Self {
            screen_top: 8.0,
            screen_bottom: 8.0,
            screen_left: 8.0,
            screen_right: 8.0,
            window_gap: 8.0,
            screen_enabled: true,
            partition_enabled: true,
        }
    }
}

/// `[partitions]` 段：各分屏比例（百分数，对应原版「Partitions」面板）
#[derive(Debug, Clone, Deserialize)]
#[serde(default)]
pub struct PartitionsConfig {
    /// 二分屏：左右区域分界线（水平方向）的百分比，即「左」窗口宽度占屏幕可用宽度的比例
    pub split_vertical: f64,
    /// 二分屏：上下区域分界线的百分比，即「上」窗口高度占比
    pub split_horizontal: f64,
    /// 四分屏：左右分界线百分比
    pub quarter_vertical: f64,
    /// 四分屏：上下分界线百分比
    pub quarter_horizontal: f64,
}

impl Default for PartitionsConfig {
    fn default() -> Self {
        Self { split_vertical: 50.0, split_horizontal: 50.0, quarter_vertical: 50.0, quarter_horizontal: 50.0 }
    }
}

/// `[shortcuts]` 段。每个字段都是 `config.toml` 中的字符串形式（如 `"Ctrl+Alt+Cmd+Left"`）。
/// 空字符串 `""` 表示不绑定快捷键（菜单项仍显示）。
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(default)]
pub struct ShortcutsConfig {
    /// 全局快捷键总开关（对应原版「Enable Shortcuts」）
    pub enabled: bool,
    /// 不在菜单栏菜单中显示的动作（动作 id，如 "left"、"space_above"）
    pub hidden: Vec<String>,
    // --- 二分屏 (Split Screen) ---
    pub left: String,
    pub right: String,
    pub up: String,
    pub down: String,
    // --- 四分屏 (Quarter Screen / Quadrants) ---
    pub upper_left: String,
    pub upper_right: String,
    pub lower_right: String,
    pub lower_left: String,
    // --- Spaces 动作 ---
    pub space_prev: String,
    pub space_next: String,
    pub space_above: String,
    pub space_below: String,
    // --- 常用窗口动作 ---
    pub full_screen: String,
    pub center: String,
    pub snap_back: String,
    // --- 跨显示器移动 ---
    pub next_monitor: String,
    pub prev_monitor: String,
}

impl Default for ShortcutsConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            hidden: Vec::new(),
            left: "Ctrl+Alt+Cmd+Left".into(),
            right: "Ctrl+Alt+Cmd+Right".into(),
            up: "Ctrl+Alt+Cmd+Up".into(),
            down: "Ctrl+Alt+Cmd+Down".into(),
            upper_left: "Shift+Ctrl+Alt+Left".into(),
            upper_right: "Shift+Ctrl+Alt+Up".into(),
            lower_right: "Shift+Ctrl+Alt+Right".into(),
            lower_left: "Shift+Ctrl+Alt+Down".into(),
            space_prev: "Ctrl+Cmd+Left".into(),
            space_next: "Ctrl+Cmd+Right".into(),
            space_above: "Ctrl+Cmd+Up".into(),
            space_below: "Ctrl+Cmd+Down".into(),
            full_screen: "Ctrl+Alt+Cmd+M".into(),
            center: "Ctrl+Alt+Cmd+C".into(),
            snap_back: "Ctrl+Alt+Cmd+Slash".into(),
            next_monitor: "Ctrl+Alt+Right".into(),
            prev_monitor: "Ctrl+Alt+Left".into(),
        }
    }
}

impl Default for Config {
    fn default() -> Self {
        Self {
            general: GeneralConfig::default(),
            behavior: BehaviorConfig::default(),
            margins: MarginsConfig::default(),
            partitions: PartitionsConfig::default(),
            shortcuts: ShortcutsConfig::default(),
        }
    }
}

impl Config {
    /// 从默认配置文件路径加载；不存在则创建并返回默认配置。
    pub fn load() -> Result<Config, String> {
        Config::load_from(&config_path())
    }

    /// 从指定路径加载。文件不存在时自动创建目录并写入默认内容。
    pub fn load_from(path: &Path) -> Result<Config, String> {
        if !path.exists() {
            if let Some(parent) = path.parent() {
                fs::create_dir_all(parent).map_err(|e| format!("创建配置目录失败: {e}"))?;
            }
            write_atomic(path, DEFAULT_CONFIG).map_err(|e| format!("写入默认配置失败: {e}"))?;
        }
        let content = fs::read_to_string(path).map_err(|e| format!("读取配置文件失败: {e}"))?;
        match toml::from_str(&content) {
            Ok(cfg) => Ok(cfg),
            Err(e) => {
                // 解析失败时备份损坏文件，避免后续保存继续覆盖用户仅存的配置内容
                let backup = path.with_extension("toml.broken");
                let _ = fs::write(&backup, &content);
                Err(format!(
                    "解析配置文件失败: {e}（原文件已备份为 {}）",
                    backup.display()
                ))
            }
        }
    }
}

/// 原子写入文件：同目录临时文件 + fsync + rename，避免截断时崩溃/磁盘满留下半截配置。
pub fn write_atomic(path: &Path, content: &str) -> std::io::Result<()> {
    let parent = path.parent().ok_or_else(|| std::io::Error::new(std::io::ErrorKind::InvalidInput, "配置路径无效"))?;
    let file_name = path.file_name().and_then(|n| n.to_str()).unwrap_or("config.toml");
    let tmp = parent.join(format!(".{file_name}.tmp.{}", std::process::id()));
    let result = (|| -> std::io::Result<()> {
        use std::io::Write;
        let mut f = fs::File::create(&tmp)?;
        f.write_all(content.as_bytes())?;
        f.sync_all()?;
        fs::rename(&tmp, path)?;
        Ok(())
    })();
    if let Err(e) = &result {
        let _ = fs::remove_file(&tmp);
        return Err(std::io::Error::new(e.kind(), e.to_string()));
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_config_toml_parses_and_matches_struct_defaults() {
        let parsed: Config = toml::from_str(DEFAULT_CONFIG).expect("默认配置应可解析");
        let d = Config::default();
        assert_eq!(parsed.general.center_resize_mode, d.general.center_resize_mode);
        assert_eq!(parsed.general.center_width, d.general.center_width);
        assert_eq!(parsed.behavior.keep_in_bounds, d.behavior.keep_in_bounds);
        assert_eq!(parsed.shortcuts.enabled, d.shortcuts.enabled);
        assert_eq!(parsed.shortcuts.space_next, d.shortcuts.space_next);
        assert_eq!(parsed.margins.window_gap, d.margins.window_gap);
        assert_eq!(parsed.partitions.split_vertical, 50.0);
        assert!(parsed.shortcuts.hidden.is_empty());
        assert_eq!(parsed.behavior.resize_proportionally, d.behavior.resize_proportionally);
    }

    #[test]
    fn legacy_config_without_new_sections_still_parses() {
        // 旧版（只有 general/margins/shortcuts 部分）配置必须能被加载，缺失字段取默认值
        let legacy = r#"
[general]
enable_thirds_cycling = false

[margins]
screen_top = 10

[shortcuts]
left = "Ctrl+Alt+Left"
"#;
        let c: Config = toml::from_str(legacy).expect("旧配置应可解析");
        assert!(!c.general.enable_thirds_cycling);
        assert_eq!(c.general.center_resize_mode, CenterResizeMode::Relative);
        assert!(c.behavior.center_if_not_fully_resized);
        assert!(c.shortcuts.enabled);
        assert_eq!(c.margins.screen_top, 10.0);
        assert_eq!(c.margins.screen_bottom, 8.0);
        assert_eq!(c.shortcuts.left, "Ctrl+Alt+Left");
        // 未写的快捷键字段取默认值
        assert_eq!(c.shortcuts.right, "Ctrl+Alt+Cmd+Right");
    }

    #[test]
    fn center_resize_mode_accepts_three_values_only() {
        assert_eq!("keep".parse::<CenterResizeMode>().unwrap(), CenterResizeMode::Keep);
        assert_eq!("absolute".parse::<CenterResizeMode>().unwrap(), CenterResizeMode::Absolute);
        assert_eq!("relative".parse::<CenterResizeMode>().unwrap(), CenterResizeMode::Relative);
        assert!("bogus".parse::<CenterResizeMode>().is_err());
    }
}
