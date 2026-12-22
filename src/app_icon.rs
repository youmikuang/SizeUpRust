//! 应用图标（.icns）资源：**直接使用原版 SizeUp 的图标 PNG**（1:1，不做任何重绘或缩放）。
//!
//! `assets/app/` 下是 `iconutil` 规范命名的 10 个尺寸（16 → 1024），运行时由
//! `sizeup-rust --dump-icon <dir>` 原样写出，再由 `iconutil -c icns` 打包成 `AppIcon.icns`。
//!
//! 之前尝试过用 SDF 手绘复刻，但像素级 1:1 太难调；直接用原图是最忠实的做法。

use std::path::Path;

/// iconutil 规范的 iconset 文件名 → 内嵌的 PNG 字节
const ICONSET: &[(&str, &[u8])] = &[
    ("icon_16x16.png", include_bytes!("../assets/app/icon_16x16.png")),
    ("icon_16x16@2x.png", include_bytes!("../assets/app/icon_16x16@2x.png")),
    ("icon_32x32.png", include_bytes!("../assets/app/icon_32x32.png")),
    ("icon_32x32@2x.png", include_bytes!("../assets/app/icon_32x32@2x.png")),
    ("icon_128x128.png", include_bytes!("../assets/app/icon_128x128.png")),
    ("icon_128x128@2x.png", include_bytes!("../assets/app/icon_128x128@2x.png")),
    ("icon_256x256.png", include_bytes!("../assets/app/icon_256x256.png")),
    ("icon_256x256@2x.png", include_bytes!("../assets/app/icon_256x256@2x.png")),
    ("icon_512x512.png", include_bytes!("../assets/app/icon_512x512.png")),
    ("icon_512x512@2x.png", include_bytes!("../assets/app/icon_512x512@2x.png")),
];

/// 把全部 iconset PNG 写到 `dir`（原样写出，不解码不缩放）
pub fn dump_iconset(dir: &Path) -> Result<(), String> {
    std::fs::create_dir_all(dir).map_err(|e| format!("创建 {} 失败: {e}", dir.display()))?;
    for (name, bytes) in ICONSET {
        let path = dir.join(name);
        std::fs::write(&path, bytes).map_err(|e| format!("写入 {} 失败: {e}", path.display()))?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn iconset_has_all_ten_sizes() {
        assert_eq!(ICONSET.len(), 10);
        for (name, bytes) in ICONSET {
            // PNG 魔数
            assert_eq!(&bytes[..8], b"\x89PNG\r\n\x1a\n", "{name} 不是 PNG");
            assert!(bytes.len() > 100, "{name} 过小");
        }
    }

    #[test]
    fn dump_iconset_writes_files() {
        let dir = std::env::temp_dir().join(format!("sizeup-icon-test-{}", std::process::id()));
        dump_iconset(&dir).unwrap();
        for (name, _) in ICONSET {
            assert!(dir.join(name).exists(), "{name} 未写出");
        }
        let _ = std::fs::remove_dir_all(&dir);
    }
}
