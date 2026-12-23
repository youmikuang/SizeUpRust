//! 品牌常量。

#![allow(dead_code)]

/// 应用名称（菜单栏、About 面板、托盘 tooltip）
pub const APP_NAME: &str = "SizeUpRust";

/// macOS Bundle Identifier
pub const BUNDLE_ID: &str = "com.sizeup-rust.app";

/// Info.plist 的 CFBundleDisplayName
pub const BUNDLE_DISPLAY_NAME: &str = "SizeUpRust";

/// 代码签名证书名称（build_app.sh 与 CI 使用相同名称，TCC 辅助功能授权才能保持一致）
pub const SIGN_IDENTITY: &str = "SizeUp Rust Signing";
