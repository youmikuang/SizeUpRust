//! 品牌常量——由编译期 feature 控制。
//!
//! | feature `classic` | 忠实复刻版 | 原版 SizeUp 外观 |
//! | 无 feature（默认）| 个性化版   | 自定义品牌       |

#![allow(dead_code)]

/// 应用名称（菜单栏、About 面板、托盘 tooltip）
#[cfg(feature = "classic")]
pub const APP_NAME: &str = "SizeUpRust";
#[cfg(not(feature = "classic"))]
pub const APP_NAME: &str = "SizeUpRust";

/// macOS Bundle Identifier
#[cfg(feature = "classic")]
pub const BUNDLE_ID: &str = "com.sizeup-rust.app";
#[cfg(not(feature = "classic"))]
pub const BUNDLE_ID: &str = "com.sizeuprust-personal.app";

/// Info.plist 的 CFBundleDisplayName
#[cfg(feature = "classic")]
pub const BUNDLE_DISPLAY_NAME: &str = "SizeUpRust";
#[cfg(not(feature = "classic"))]
pub const BUNDLE_DISPLAY_NAME: &str = "SizeUpRust";

/// 本地代码签名证书名称（build_app.sh 使用相同名称）
#[cfg(feature = "classic")]
pub const SIGN_IDENTITY: &str = "SizeUp Rust Local Signing";
#[cfg(not(feature = "classic"))]
pub const SIGN_IDENTITY: &str = "SizeUp Rust Personal Signing";
