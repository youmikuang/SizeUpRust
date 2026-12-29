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

/// 「关于」窗口展示的双语顺序：跟随系统时，系统首选语言排在前面，另一种排后面。
///
/// 返回 `(第一语言, 第二语言)`。VERSIONLOG.md 固定为 `## 中文` / `## English` 两节，
/// About 窗口两节都展示（与 GitHub Release 说明一致），只是按用户语言调整先后。
fn release_notes_lang_order(lang: Lang) -> (Lang, Lang) {
    match lang {
        Lang::Chinese => (Lang::Chinese, Lang::English),
        Lang::English => (Lang::English, Lang::Chinese),
        Lang::System => {
            let zh = NSLocale::preferredLanguages()
                .firstObject()
                .map(|s| s.to_string().to_lowercase().starts_with("zh"))
                .unwrap_or(false);
            if zh { (Lang::Chinese, Lang::English) } else { (Lang::English, Lang::Chinese) }
        }
    }
}

/// 从双语的 VERSIONLOG.md 中取出指定语言的分节（含 `## 标题` 行）。
/// 保留标题是为了让渲染器把它画成小标题，两种语言之间自然分隔。
fn release_notes_section(lang: Lang) -> Option<String> {
    let heading = match lang {
        Lang::Chinese => "## 中文",
        Lang::English => "## English",
        Lang::System => return None,
    };
    let mut out = String::new();
    let mut in_section = false;
    for line in VERSIONLOG.lines() {
        let t = line.trim();
        if t.starts_with("## ") {
            in_section = t == heading;
            if in_section {
                out.push_str(heading);
                out.push('\n');
            }
            continue;
        }
        if in_section {
            out.push_str(line);
            out.push('\n');
        }
    }
    if out.trim().is_empty() { None } else { Some(out) }
}

/// 「关于」窗口实际展示的更新内容：两种语言按用户语言顺序拼接。
/// 某一节缺失时只展示另一节；两节都没有时回退整份文件，保证窗口不会空白。
fn release_notes_for_lang(lang: Lang) -> String {
    let (first, second) = release_notes_lang_order(lang);
    match (release_notes_section(first), release_notes_section(second)) {
        (Some(a), Some(b)) => format!("{a}\n{b}"),
        (Some(a), None) | (None, Some(a)) => a,
        (None, None) => VERSIONLOG.to_string(),
    }
}

#[cfg(test)]
mod notes_tests {
    use super::*;

    /// 单节提取：中文节只含中文、英文节只含英文（用 CJK 字符判断，与具体文案解耦）
    #[test]
    fn section_contains_only_its_language() {
        let has_cjk = |s: &str| s.chars().any(|c| ('\u{4e00}'..='\u{9fff}').contains(&c));
        let zh = release_notes_section(Lang::Chinese).expect("应有中文节");
        let en = release_notes_section(Lang::English).expect("应有英文节");
        assert!(zh.lines().any(|l| l.trim_start().starts_with("- ")), "{zh}");
        assert!(en.lines().any(|l| l.trim_start().starts_with("- ")), "{en}");
        assert!(has_cjk(&zh) && !has_cjk(&en), "中文节不应混入英文，反之亦然");
        assert!(release_notes_section(Lang::System).is_none(), "System 不是具体分节");
    }

    /// About 窗口两种语言都展示，且用户语言排在前面
    #[test]
    fn about_shows_both_languages_user_first() {
        let has_cjk = |s: &str| s.chars().any(|c| ('\u{4e00}'..='\u{9fff}').contains(&c));
        for (lang, zh_first) in [(Lang::Chinese, true), (Lang::English, false)] {
            let body = release_notes_for_lang(lang);
            assert!(has_cjk(&body), "应包含中文: {body}");
            // 英文节：存在不含 CJK 的非空行
            assert!(body.lines().any(|l| !l.trim().is_empty() && !has_cjk(l)), "应包含英文: {body}");
            let first_zh = body.lines().find(|l| !l.trim().is_empty()).map(has_cjk).unwrap_or(false);
            assert_eq!(first_zh, zh_first, "{lang:?} 的语言顺序错误:\n{body}");
        }
    }

    /// 两节各带一个标题行，作为视觉分隔；标题行是「## 中文」/「## English」
    #[test]
    fn each_section_keeps_exactly_one_heading() {
        let body = release_notes_for_lang(Lang::Chinese);
        assert_eq!(body.lines().filter(|l| *l == "## 中文").count(), 1, "{body}");
        assert_eq!(body.lines().filter(|l| *l == "## English").count(), 1, "{body}");
    }
}

/// 把双语更新内容转成带层级样式的富文本（`## ` 标题 → 15pt 粗体小标题）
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
