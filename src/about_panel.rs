//! 自定义 About 面板：上方应用图标、名称与版本（版本前 GitHub 图标可点击），
//! 下方可滚动展示 `VERSIONLOG.md` 中当前版本的更新内容。

use std::cell::RefCell;

use crate::i18n::{tr, Lang};
use objc2::msg_send;
use objc2::rc::Retained;
use objc2::runtime::AnyObject;
use objc2::{define_class, AnyThread, MainThreadMarker, MainThreadOnly};
use objc2_app_kit::{
    NSApplication, NSBackingStoreType, NSBorderType, NSButton, NSButtonType, NSColor,
    NSFocusRingType, NSFont, NSFontAttributeName, NSForegroundColorAttributeName, NSImage,
    NSImageView, NSImageScaling, NSLineBreakMode, NSMutableParagraphStyle, NSScrollerStyle,
    NSParagraphStyleAttributeName, NSScrollView, NSTextAlignment, NSTextField, NSTextView, NSView,
    NSWindow, NSWindowStyleMask, NSWindowTitleVisibility,
};
use objc2_foundation::{
    NSAttributedString, NSData, NSDictionary, NSMutableAttributedString, NSMutableDictionary,
    NSLocale, NSPoint, NSRange, NSRect, NSSize, NSString,
};

const GITHUB_URL: &str = "https://github.com/youmikuang/SizeUpRust";
/// 当前版本的更新内容，About 窗口直接展示
const VERSIONLOG: &str = include_str!("../VERSIONLOG.md");

/// 保存最近一次打开的 About 窗口（主线程持有；再次打开时替换并释放旧窗口）
struct AboutUi {
    window: Retained<NSWindow>,
}

thread_local! {
    static ABOUT_UI: RefCell<Option<AboutUi>> = const { RefCell::new(None) };
}

define_class!(
    #[unsafe(super(NSButton))]
    #[thread_kind = MainThreadOnly]
    #[name = "AboutGitHubButton"]
    pub struct AboutGitHubButton;

    impl AboutGitHubButton {
        /// 点击版本前的 GitHub 图标：用系统默认浏览器打开项目地址
        #[unsafe(method(openGitHub:))]
        fn open_github(&self, _sender: &NSButton) {
            let _ = std::process::Command::new("open").arg(GITHUB_URL).spawn();
        }
    }
);

fn place(view: &NSView, frame: NSRect) {
    view.setFrame(frame);
}

fn label(mtm: MainThreadMarker, text: &str, size: f64, bold: bool, frame: NSRect) -> Retained<NSTextField> {
    let l = NSTextField::labelWithString(&NSString::from_str(text), mtm);
    let font = if bold {
        NSFont::boldSystemFontOfSize(size)
    } else {
        NSFont::systemFontOfSize(size)
    };
    l.setFont(Some(&font));
    l.setAlignment(NSTextAlignment::Center);
    l.setBezeled(false);
    l.setDrawsBackground(false);
    l.setTextColor(Some(&NSColor::labelColor()));
    place(&l, frame);
    l
}

/// 从双语的 VERSIONLOG.md 中取出指定语言的分节。
///
/// 文件格式为 `## 中文` / `## English` 两个二级标题，各标题下是该语言的条目。
/// 若找不到对应分节，回退到整份内容，保证 About 窗口永远不会空白。
fn release_notes_for_lang(lang: Lang) -> String {
    let heading = match lang {
        Lang::Chinese => "## 中文",
        Lang::English => "## English",
        Lang::System => {
            // 跟随系统时，按 macOS 当前首选语言判断；判断不出来默认英文
            let zh = NSLocale::preferredLanguages()
                .firstObject()
                .map(|s| s.to_string().to_lowercase().starts_with("zh"))
                .unwrap_or(false);
            if zh { "## 中文" } else { "## English" }
        }
    };
    let mut out = String::new();
    let mut in_section = false;
    for line in VERSIONLOG.lines() {
        let t = line.trim();
        if t.starts_with("## ") {
            in_section = t == heading;
            continue;
        }
        if in_section {
            out.push_str(line);
            out.push('\n');
        }
    }
    if out.trim().is_empty() { VERSIONLOG.to_string() } else { out }
}

#[cfg(test)]
mod notes_tests {
    use super::*;

    /// 中文条目只含「## 中文」分节下的内容，不混入英文（反之亦然）。
    /// 断言「含 CJK 字符」而不是具体句子，避免每次改 VERSIONLOG 都要改测试。
    #[test]
    fn picks_only_the_matching_language_section() {
        let has_cjk = |s: &str| s.chars().any(|c| ('\u{4e00}'..='\u{9fff}').contains(&c));
        let zh = release_notes_for_lang(Lang::Chinese);
        let en = release_notes_for_lang(Lang::English);
        assert!(zh.lines().any(|l| l.trim_start().starts_with("- ")), "中文分节应有条目: {zh}");
        assert!(en.lines().any(|l| l.trim_start().starts_with("- ")), "英文分节应有条目: {en}");
        assert!(has_cjk(&zh), "中文分节应含中文: {zh}");
        assert!(!has_cjk(&en), "英文分节不应含中文: {en}");
        assert_ne!(zh, en, "两种语言不应取到同一分节");
    }

    /// 分节标题不在条目正文中出现
    #[test]
    fn section_headings_are_not_rendered() {
        for lang in [Lang::Chinese, Lang::English] {
            let body = release_notes_for_lang(lang);
            assert!(!body.contains("## 中文") && !body.contains("## English"), "{body}");
        }
    }
}

/// 把 VERSIONLOG.md 中当前语言的条目转成带层级样式的富文本
fn build_release_notes(lang: Lang) -> Retained<NSMutableAttributedString> {
    let out = NSMutableAttributedString::initWithString(
        NSMutableAttributedString::alloc(),
        &NSString::from_str(""),
    );
    let notes = release_notes_for_lang(lang);
    for raw in notes.lines() {
        let line = raw.trim_end();
        if line.is_empty() {
            continue;
        }
        // (文本, 字号, 粗体, 颜色, 段前, 段后, 悬挂缩进)
        let (text, size, bold, color, before, after, indent): (String, f64, bool, Retained<NSColor>, f64, f64, f64) =
            if let Some(t) = line.strip_prefix("## ") {
                (t.to_string(), 15.0, true, NSColor::labelColor(), 12.0, 6.0, 0.0)
            } else if let Some(t) = line.strip_prefix("### ") {
                (t.to_string(), 13.0, true, NSColor::secondaryLabelColor(), 9.0, 4.0, 0.0)
            } else if let Some(t) = line.strip_prefix("- ") {
                (format!("•  {t}"), 14.0, false, NSColor::labelColor(), 0.0, 6.0, 18.0)
            } else if line.starts_with("# ") {
                continue;
            } else {
                (line.to_string(), 14.0, false, NSColor::labelColor(), 0.0, 6.0, 0.0)
            };

        let font = if bold {
            NSFont::boldSystemFontOfSize(size)
        } else {
            NSFont::systemFontOfSize(size)
        };
        let style = NSMutableParagraphStyle::new();
        style.setParagraphSpacingBefore(before);
        style.setParagraphSpacing(after);
        style.setLineSpacing(4.0);
        style.setHeadIndent(indent);
        style.setFirstLineHeadIndent(0.0);
        style.setLineBreakMode(NSLineBreakMode::ByWordWrapping);

        let attrs: Retained<NSMutableDictionary<NSString, AnyObject>> = NSMutableDictionary::new();
        unsafe {
            let _: () = msg_send![&*attrs, setObject: &*font as &AnyObject, forKey: &**NSFontAttributeName];
            let _: () = msg_send![&*attrs, setObject: &*color as &AnyObject, forKey: &**NSForegroundColorAttributeName];
            let _: () = msg_send![&*attrs, setObject: &*style as &AnyObject, forKey: &**NSParagraphStyleAttributeName];
        }
        let dict: Retained<NSDictionary<NSString, AnyObject>> =
            NSDictionary::dictionaryWithDictionary(&attrs);
        let line_str = format!("{text}\n");
        let piece = unsafe {
            NSAttributedString::initWithString_attributes(
                NSAttributedString::alloc(),
                &NSString::from_str(&line_str),
                Some(&dict),
            )
        };
        out.appendAttributedString(&piece);
    }
    out
}

pub fn show(mtm: MainThreadMarker, lang: Lang) {
    let (w, h) = (420.0, 420.0);
    let window = unsafe {
        NSWindow::initWithContentRect_styleMask_backing_defer(
            NSWindow::alloc(mtm),
            NSRect::new(NSPoint::new(0.0, 0.0), NSSize::new(w, h)),
            NSWindowStyleMask::Titled | NSWindowStyleMask::Closable | NSWindowStyleMask::FullSizeContentView,
            NSBackingStoreType::Buffered,
            false,
        )
    };
    window.setTitle(&NSString::from_str(tr(lang, "menu.about")));
    window.setTitleVisibility(NSWindowTitleVisibility::Hidden);
    window.setTitlebarAppearsTransparent(true);
    window.setMovableByWindowBackground(true);
    unsafe { window.setReleasedWhenClosed(false) };
    window.setBackgroundColor(Some(&NSColor::windowBackgroundColor()));

    let Some(content) = window.contentView() else { return };

    // 应用图标
    let app_icon_data = NSData::with_bytes(include_bytes!("../assets/app/icon_512x512@2x.png"));
    if let Some(image) = NSImage::initWithData(NSImage::alloc(), &app_icon_data) {
        image.setSize(NSSize::new(64.0, 64.0));
        let iv = NSImageView::new(mtm);
        iv.setImage(Some(&image));
        iv.setImageScaling(NSImageScaling::ScaleProportionallyUpOrDown);
        place(&iv, NSRect::new(NSPoint::new((w - 64.0) / 2.0, h - 16.0 - 64.0), NSSize::new(64.0, 64.0)));
        content.addSubview(&iv);
    }

    // 应用名
    content.addSubview(&label(
        mtm,
        "SizeUpRust",
        20.0,
        true,
        NSRect::new(NSPoint::new(0.0, h - 16.0 - 64.0 - 8.0 - 26.0), NSSize::new(w, 26.0)),
    ));

    // Version 行：GitHub 图标在文字前面，可点击打开项目地址。
    // 图标资源本身四周自带留白，直接按 16pt 画出来会偏小且视觉偏左；这里放大到 20pt
    // 并把图标和文字按垂直中心对齐，整行（图标可见部分 + 间距 + 文字）相对窗口居中。
    let version_text = format!("Version {}", env!("CARGO_PKG_VERSION"));
    let version = label(
        mtm,
        &version_text,
        13.0,
        false,
        NSRect::new(NSPoint::new(0.0, 0.0), NSSize::new(200.0, 18.0)),
    );
    version.setAlignment(NSTextAlignment::Left);
    version.setTextColor(Some(&NSColor::secondaryLabelColor()));
    version.sizeToFit();
    let vw = version.frame().size.width.ceil();
    let vh = version.frame().size.height;
    let icon_side = 20.0;
    let gap = 4.0;
    let row_w = icon_side + gap + vw;
    let row_x = ((w - row_w) / 2.0).round();
    let row_y = h - 16.0 - 64.0 - 8.0 - 26.0 - 6.0 - 18.0;
    let row_center_y = row_y + 9.0;

    let github_data = NSData::with_bytes(include_bytes!("../assets/about/github-mark-32.png"));
    if let Some(image) = NSImage::initWithData(NSImage::alloc(), &github_data) {
        image.setSize(NSSize::new(icon_side, icon_side));
        let button: Retained<AboutGitHubButton> = unsafe { msg_send![AboutGitHubButton::alloc(mtm), init] };
        button.setImage(Some(&image));
        button.setImageScaling(NSImageScaling::ScaleNone);
        button.setBordered(false);
        button.setFocusRingType(NSFocusRingType::None);
        button.setButtonType(NSButtonType::MomentaryPushIn);
        unsafe {
            button.setTarget(Some(&button as &objc2::runtime::AnyObject));
            button.setAction(Some(objc2::sel!(openGitHub:)));
        }
        place(
            &button,
            NSRect::new(
                NSPoint::new(row_x, (row_center_y - icon_side / 2.0).round()),
                NSSize::new(icon_side, icon_side),
            ),
        );
        content.addSubview(&button);
    }
    version.setFrame(NSRect::new(
        NSPoint::new(row_x + icon_side + gap, (row_center_y - vh / 2.0).round()),
        NSSize::new(vw, vh),
    ));
    content.addSubview(&version);

    // 分隔线
    let sep_y = row_y - 14.0;
    let sep = NSView::initWithFrame(
        NSView::alloc(mtm),
        NSRect::new(NSPoint::new(0.0, sep_y), NSSize::new(w, 1.0)),
    );
    sep.setWantsLayer(true);
    if let Some(layer) = sep.layer() {
        layer.setBackgroundColor(Some(&NSColor::colorWithWhite_alpha(0.0, 0.12).CGColor()));
    }
    content.addSubview(&sep);

    // 更新内容滚动区
    let scroll_h = sep_y;
    let scroll = NSScrollView::new(mtm);
    scroll.setFrame(NSRect::new(NSPoint::new(0.0, 0.0), NSSize::new(w, scroll_h)));
    scroll.setBorderType(NSBorderType::NoBorder);
    scroll.setDrawsBackground(false);
    scroll.setHasVerticalScroller(true);
    // 强制使用细的叠加式滚动条（否则系统「始终显示滚动条」会把老式粗滚动条画出来）
    scroll.setScrollerStyle(NSScrollerStyle::Overlay);
    scroll.setAutohidesScrollers(true);

    let text_view = NSTextView::initWithFrame(
        NSTextView::alloc(mtm),
        NSRect::new(NSPoint::new(0.0, 0.0), NSSize::new(w, scroll_h)),
    );
    text_view.setEditable(false);
    text_view.setSelectable(true);
    text_view.setRichText(true);
    text_view.setDrawsBackground(false);
    text_view.setTextContainerInset(NSSize::new(18.0, 12.0));
    text_view.setVerticallyResizable(true);
    text_view.setHorizontallyResizable(false);
    text_view.setAutoresizingMask(objc2_app_kit::NSAutoresizingMaskOptions::ViewWidthSizable);
    unsafe {
        if let Some(tc) = text_view.textContainer() {
            tc.setWidthTracksTextView(true);
            tc.setContainerSize(NSSize::new(w, 1_000_000.0));
        }
    }
    let notes = build_release_notes(lang);
    unsafe {
        if let Some(storage) = text_view.textStorage() {
            storage.setAttributedString(&notes);
        }
    }
    text_view.scrollRangeToVisible(NSRange::new(0, 0));
    scroll.setDocumentView(Some(&text_view));
    content.addSubview(&scroll);

    window.center();
    window.makeKeyAndOrderFront(None);
    NSApplication::sharedApplication(mtm).activate();
    // 必须在 activate 之后再次 orderFront，否则前一个偏好窗口会抢回焦点，⌘W 就关不到 About；
    // 同时 orderFrontRegardless 保证偶发 activate 无效时 About 也一定显示到前台。
    window.orderFrontRegardless();
    window.makeKeyAndOrderFront(None);

    // 窗口需要比本次调用活得更久；由主线程 thread-local 持有，
    // 再次打开时关闭并释放旧窗口，避免每次打开 About 都泄漏整棵视图树。
    ABOUT_UI.with(|slot| {
        let old = slot.borrow_mut().take();
        if let Some(old) = old {
            old.window.close();
        }
        *slot.borrow_mut() = Some(AboutUi { window });
    });
}
