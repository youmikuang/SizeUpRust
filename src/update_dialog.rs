//! 统一的「软件更新」弹窗（样式对照原版 SizeUp 的 Software Update 窗口）：
//!
//! - 左侧应用图标；右侧加粗状态文字 + 细进度条（检测更新时为不确定进度条，左右滑动）
//! - 正在下载时切换为确定进度条，并显示 `已下载 / 总大小 (百分比)`
//! - 右下角按钮随状态切换（取消 / 下载并安装 / 安装并重启 / 好）
//!
//! 该窗口只负责显示与收集按钮点击；状态切换与网络/下载逻辑都在 `main.rs`。

#![allow(deprecated)]

use std::cell::RefCell;

use objc2::rc::Retained;
use objc2::{define_class, msg_send, AnyThread, MainThreadMarker, MainThreadOnly};
use objc2_app_kit::{
    NSApplication, NSBackingStoreType, NSBezelStyle, NSButton, NSButtonType, NSColor, NSControlSize,
    NSFont, NSImageScaling, NSImageView, NSLineBreakMode, NSProgressIndicator, NSProgressIndicatorStyle,
    NSTextAlignment, NSTextField, NSView, NSWindow, NSWindowStyleMask,
};
use objc2_foundation::{NSData, NSObject, NSPoint, NSRect, NSSize, NSString};

/// 弹窗右下角按钮
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum DialogButton {
    Primary,
    Secondary,
}

/// 弹窗内容区状态
#[derive(Debug, Clone)]
pub(crate) enum DialogContent {
    /// 不确定进度条（左右来回滑动），如「正在检查更新…」
    Indeterminate { status: String, detail: String },
    /// 确定进度条，`fraction` 为 0.0–1.0
    Progress { status: String, detail: String, fraction: f64 },
    /// 不显示进度条，仅显示文字（发现新版本 / 下载完成 / 已是最新 / 出错）
    Message { status: String, detail: String },
}

/// 一次弹窗状态
#[derive(Debug, Clone)]
pub(crate) struct DialogState {
    pub title: String,
    pub content: DialogContent,
    pub primary: Option<String>,
    pub secondary: Option<String>,
}

define_class!(
    #[unsafe(super(NSObject))]
    #[thread_kind = MainThreadOnly]
    #[name = "SizeUpUpdateDialogController"]
    struct UpdateDialogController;

    impl UpdateDialogController {
        #[unsafe(method(primaryClicked:))]
        fn primary_clicked(&self, _sender: &NSButton) {
            fire(DialogButton::Primary);
        }

        #[unsafe(method(secondaryClicked:))]
        fn secondary_clicked(&self, _sender: &NSButton) {
            fire(DialogButton::Secondary);
        }
    }
);

struct DialogUi {
    window: Retained<NSWindow>,
    status: Retained<NSTextField>,
    detail: Retained<NSTextField>,
    bar: Retained<NSProgressIndicator>,
    primary: Retained<NSButton>,
    secondary: Retained<NSButton>,
    #[allow(dead_code)]
    controller: Retained<UpdateDialogController>,
    on_button: Box<dyn Fn(DialogButton)>,
}

thread_local! {
    static DIALOG: RefCell<Option<DialogUi>> = const { RefCell::new(None) };
}

const W: f64 = 440.0;
const H: f64 = 140.0;
const RIGHT_W: f64 = 320.0;
const BAR_Y: f64 = 74.0;
const DETAIL_Y: f64 = 54.0;
/// 无进度条时详情文字紧跟在状态文字下方（避免中间留出一大块空白）
const DETAIL_Y_MESSAGE: f64 = 80.0;
const BUTTON_Y: f64 = 12.0;
const BUTTON_H: f64 = 26.0;
const BUTTON_MIN_W: f64 = 72.0;

fn fire(button: DialogButton) {
    DIALOG.with(|slot| {
        if let Some(ui) = slot.borrow().as_ref() {
            (ui.on_button)(button);
        }
    });
}

fn button(mtm: MainThreadMarker, title: &str, action: objc2::runtime::Sel, target: &objc2::runtime::AnyObject) -> Retained<NSButton> {
    let b = NSButton::new(mtm);
    b.setButtonType(NSButtonType::MomentaryPushIn);
    b.setBezelStyle(NSBezelStyle::Rounded);
    b.setTitle(&NSString::from_str(title));
    b.setFont(Some(&NSFont::systemFontOfSize(13.0)));
    unsafe {
        b.setTarget(Some(target));
        b.setAction(Some(action));
    }
    b
}

fn apply(state: &DialogState, ui: &DialogUi) {
    ui.status.setStringValue(&NSString::from_str(match &state.content {
        DialogContent::Indeterminate { status, .. } => status,
        DialogContent::Progress { status, .. } => status,
        DialogContent::Message { status, .. } => status,
    }));
    let detail = match &state.content {
        DialogContent::Indeterminate { detail, .. } => detail.as_str(),
        DialogContent::Progress { detail, .. } => detail.as_str(),
        DialogContent::Message { detail, .. } => detail.as_str(),
    };
    ui.detail.setStringValue(&NSString::from_str(detail));
    ui.detail.setHidden(detail.is_empty());

    match &state.content {
        DialogContent::Indeterminate { .. } => {
            ui.bar.setHidden(false);
            ui.detail.setFrame(NSRect::new(NSPoint::new(100.0, DETAIL_Y), NSSize::new(RIGHT_W, 16.0)));
            unsafe {
                ui.bar.stopAnimation(None);
                ui.bar.setIndeterminate(true);
                ui.bar.startAnimation(None);
            }
        }
        DialogContent::Progress { fraction, .. } => {
            ui.bar.setHidden(false);
            ui.detail.setFrame(NSRect::new(NSPoint::new(100.0, DETAIL_Y), NSSize::new(RIGHT_W, 16.0)));
            unsafe {
                ui.bar.stopAnimation(None);
            }
            ui.bar.setIndeterminate(false);
            let f = if fraction.is_finite() { fraction.clamp(0.0, 1.0) } else { 0.0 };
            ui.bar.setDoubleValue(f);
        }
        DialogContent::Message { .. } => {
            unsafe {
                ui.bar.stopAnimation(None);
            }
            ui.bar.setHidden(true);
            ui.detail.setFrame(NSRect::new(NSPoint::new(100.0, DETAIL_Y_MESSAGE), NSSize::new(RIGHT_W, 16.0)));
        }
    }

    ui.primary.setKeyEquivalent(&NSString::from_str("\r"));
    match &state.primary {
        Some(title) => {
            ui.primary.setTitle(&NSString::from_str(title));
            ui.primary.setHidden(false);
        }
        None => {
            ui.primary.setTitle(&NSString::from_str(""));
            ui.primary.setHidden(true);
        }
    }
    match &state.secondary {
        Some(title) => {
            ui.secondary.setTitle(&NSString::from_str(title));
            ui.secondary.setHidden(false);
        }
        None => {
            ui.secondary.setTitle(&NSString::from_str(""));
            ui.secondary.setHidden(true);
        }
    }
    // 按文字长度自适应按钮宽度，避免「好」这种单字按钮被拉得过宽
    let fit_width = |b: &NSButton| -> f64 {
        b.sizeToFit();
        b.frame().size.width.max(BUTTON_MIN_W)
    };
    let mut right = W - 16.0;
    if !ui.primary.isHidden() {
        let w = fit_width(&ui.primary);
        ui.primary.setFrame(NSRect::new(NSPoint::new(right - w, BUTTON_Y), NSSize::new(w, BUTTON_H)));
        right -= w + 8.0;
    }
    if !ui.secondary.isHidden() {
        let w = fit_width(&ui.secondary);
        ui.secondary.setFrame(NSRect::new(NSPoint::new(right - w, BUTTON_Y), NSSize::new(w, BUTTON_H)));
    }
}

/// 显示弹窗；若已存在则直接更新内容并替换按钮回调
pub(crate) fn show(mtm: MainThreadMarker, state: &DialogState, on_button: impl Fn(DialogButton) + 'static) {
    close();

    let window = unsafe {
        NSWindow::initWithContentRect_styleMask_backing_defer(
            NSWindow::alloc(mtm),
            NSRect::new(NSPoint::new(0.0, 0.0), NSSize::new(W, H)),
            NSWindowStyleMask::Titled,
            NSBackingStoreType::Buffered,
            false,
        )
    };
    window.setTitle(&NSString::from_str(&state.title));
    unsafe { window.setReleasedWhenClosed(false) };
    window.setBackgroundColor(Some(&NSColor::windowBackgroundColor()));

    let controller: Retained<UpdateDialogController> =
        unsafe { msg_send![UpdateDialogController::alloc(mtm), init] };

    let status = NSTextField::labelWithString(&NSString::from_str(""), mtm);
    status.setFont(Some(&NSFont::boldSystemFontOfSize(15.0)));
    status.setAlignment(NSTextAlignment::Left);
    status.setLineBreakMode(NSLineBreakMode::ByTruncatingTail);
    status.setFrame(NSRect::new(NSPoint::new(100.0, H - 16.0 - 22.0), NSSize::new(RIGHT_W, 22.0)));

    let bar: Retained<NSProgressIndicator> = unsafe {
        msg_send![
            NSProgressIndicator::alloc(mtm),
            initWithFrame: NSRect::new(NSPoint::new(100.0, BAR_Y), NSSize::new(RIGHT_W, 10.0))
        ]
    };
    bar.setStyle(NSProgressIndicatorStyle::Bar);
    bar.setControlSize(NSControlSize::Small);
    bar.setMinValue(0.0);
    bar.setMaxValue(1.0);
    bar.setDoubleValue(0.0);
    unsafe { bar.setUsesThreadedAnimation(true) };

    let detail = NSTextField::labelWithString(&NSString::from_str(""), mtm);
    detail.setFont(Some(&NSFont::systemFontOfSize(11.0)));
    detail.setAlignment(NSTextAlignment::Left);
    detail.setTextColor(Some(&NSColor::secondaryLabelColor()));
    detail.setLineBreakMode(NSLineBreakMode::ByTruncatingMiddle);
    detail.setFrame(NSRect::new(NSPoint::new(100.0, DETAIL_Y), NSSize::new(RIGHT_W, 16.0)));

    let primary = button(mtm, "", objc2::sel!(primaryClicked:), &controller);
    let secondary = button(mtm, "", objc2::sel!(secondaryClicked:), &controller);

    if let Some(content) = window.contentView() {
        // 左侧圆角应用图标底座
        let icon_bg = NSView::initWithFrame(
            NSView::alloc(mtm),
            NSRect::new(NSPoint::new(20.0, H - 18.0 - 64.0), NSSize::new(64.0, 64.0)),
        );
        icon_bg.setWantsLayer(true);
        if let Some(layer) = icon_bg.layer() {
            layer.setCornerRadius(14.0);
            layer.setBackgroundColor(Some(&NSColor::colorWithWhite_alpha(0.93, 1.0).CGColor()));
        }
        let icon_data = NSData::with_bytes(include_bytes!("../assets/app/icon_128x128.png"));
        if let Some(image) = objc2_app_kit::NSImage::initWithData(objc2_app_kit::NSImage::alloc(), &icon_data) {
            image.setSize(NSSize::new(48.0, 48.0));
            let iv = NSImageView::new(mtm);
            iv.setImage(Some(&image));
            iv.setImageScaling(NSImageScaling::ScaleProportionallyUpOrDown);
            iv.setFrame(NSRect::new(NSPoint::new(8.0, 8.0), NSSize::new(48.0, 48.0)));
            icon_bg.addSubview(&iv);
        }
        content.addSubview(&icon_bg);
        content.addSubview(&status);
        content.addSubview(&bar);
        content.addSubview(&detail);
        content.addSubview(&secondary);
        content.addSubview(&primary);
    }

    let ui = DialogUi {
        window,
        status,
        detail,
        bar,
        primary,
        secondary,
        controller,
        on_button: Box::new(on_button),
    };
    apply(state, &ui);

    ui.window.center();
    ui.window.makeKeyAndOrderFront(None);
    NSApplication::sharedApplication(mtm).activate();
    ui.window.orderFrontRegardless();

    DIALOG.with(|slot| {
        *slot.borrow_mut() = Some(ui);
    });
}

/// 更新已打开弹窗的内容（未打开时忽略）
pub(crate) fn update(state: &DialogState) {
    DIALOG.with(|slot| {
        if let Some(ui) = slot.borrow().as_ref() {
            apply(state, ui);
        }
    });
}

/// 关闭弹窗
pub(crate) fn close() {
    DIALOG.with(|slot| {
        if let Some(ui) = slot.borrow_mut().take() {
            ui.window.orderOut(None);
            ui.window.close();
        }
    });
}

