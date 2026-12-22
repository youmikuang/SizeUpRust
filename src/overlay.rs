//! 动作可视化覆盖层（Visual Action Overlay）
//!
//! 执行布局动作时，在窗口**目标位置**显示一个短暂的高亮框：
//! - 外层：圆角半透明灰色面板（复刻原版 SizeUp 的 Visual Action Overlay），不抢焦点、不挡鼠标
//! - 中央：白色粗描边大图标 + 动作名称（中英文跟随界面语言）
//! - 停留约 0.66 秒后淡出关闭
//!
//! 坐标：CoreGraphics 左上原点 → AppKit 左下原点：`appkit_y = screen_height - y - height`。
//! `screen_height` 必须是目标窗口所在屏幕的高度（而非全局主屏），否则多显示器下会偏移。

use crate::i18n::{tr, Lang};
use crate::window_manager::{Action, CGRect};
use objc2::rc::Retained;
use objc2::{AnyThread, MainThreadMarker, MainThreadOnly};
use objc2_app_kit::{
    NSBackingStoreType, NSColor, NSFont, NSImage, NSImageView, NSImageScaling,
    NSPanel, NSPopUpMenuWindowLevel, NSTextAlignment, NSTextField, NSWindowCollectionBehavior,
    NSWindowStyleMask,
};
use objc2_foundation::{NSData, NSPoint, NSRect, NSSize, NSString};

/// 显示一个覆盖层：在 `rect`（CoreGraphics 坐标）处画高亮框。
/// `screen_height` 是目标窗口所在屏幕的高度（AppKit 坐标系的 Y 翻转基准）。
/// 必须在主线程调用。
pub fn show(action: Action, rect: CGRect, screen_height: f64, lang: Lang) {
    let Some(mtm) = MainThreadMarker::new() else { return };
    if screen_height <= 0.0 {
        return;
    }
    unsafe { show_panel(mtm, action, rect, lang, screen_height) };
}

fn action_label_key(action: Action) -> &'static str {
    match action {
        Action::Left => "action.left",
        Action::Right => "action.right",
        Action::Up => "action.up",
        Action::Down => "action.down",
        Action::UpperLeft => "action.upper_left",
        Action::UpperRight => "action.upper_right",
        Action::LowerLeft => "action.lower_left",
        Action::LowerRight => "action.lower_right",
        Action::FullScreen => "action.full_screen",
        Action::Center => "action.center",
        Action::SnapBack => "action.snap_back",
        Action::NextMonitor => "action.next_monitor",
        Action::PrevMonitor => "action.prev_monitor",
        Action::SpacePrev => "action.space_prev",
        Action::SpaceNext => "action.space_next",
        Action::SpaceAbove => "action.space_above",
        Action::SpaceBelow => "action.space_below",
    }
}

fn action_icon(action: Action) -> &'static [u8] {
    match action {
        Action::Left => include_bytes!("../assets/overlay/left.png"),
        Action::Right => include_bytes!("../assets/overlay/right.png"),
        Action::Up => include_bytes!("../assets/overlay/up.png"),
        Action::Down => include_bytes!("../assets/overlay/down.png"),
        Action::UpperLeft => include_bytes!("../assets/overlay/upper_left.png"),
        Action::UpperRight => include_bytes!("../assets/overlay/upper_right.png"),
        Action::LowerLeft => include_bytes!("../assets/overlay/lower_left.png"),
        Action::LowerRight => include_bytes!("../assets/overlay/lower_right.png"),
        Action::FullScreen => include_bytes!("../assets/overlay/full_screen.png"),
        Action::Center => include_bytes!("../assets/overlay/center.png"),
        Action::SnapBack => include_bytes!("../assets/overlay/snap_back.png"),
        Action::NextMonitor => include_bytes!("../assets/overlay/next_monitor.png"),
        Action::PrevMonitor => include_bytes!("../assets/overlay/prev_monitor.png"),
        Action::SpacePrev => include_bytes!("../assets/overlay/space_prev.png"),
        Action::SpaceNext => include_bytes!("../assets/overlay/space_next.png"),
        Action::SpaceAbove => include_bytes!("../assets/overlay/space_above.png"),
        Action::SpaceBelow => include_bytes!("../assets/overlay/space_below.png"),
    }
}

unsafe fn show_panel(
    mtm: MainThreadMarker,
    action: Action,
    rect: CGRect,
    lang: Lang,
    screen_height: f64,
) {
    let appkit_y = screen_height - rect.y - rect.height;

    let frame = NSRect::new(
        NSPoint::new(rect.x, appkit_y),
        NSSize::new(rect.width, rect.height),
    );

    let panel = NSPanel::initWithContentRect_styleMask_backing_defer(
        NSPanel::alloc(mtm),
        frame,
        NSWindowStyleMask::Borderless,
        NSBackingStoreType::Buffered,
        false,
    );

    panel.setLevel(NSPopUpMenuWindowLevel);
    panel.setOpaque(false);
    panel.setBackgroundColor(Some(&NSColor::clearColor()));
    panel.setHasShadow(true);
    panel.setIgnoresMouseEvents(true);
    panel.setCollectionBehavior(
        NSWindowCollectionBehavior::Transient
            | NSWindowCollectionBehavior::IgnoresCycle
            | NSWindowCollectionBehavior::FullScreenAuxiliary
            | NSWindowCollectionBehavior::Stationary,
    );
    panel.setAlphaValue(0.0);

    let w = frame.size.width;
    let h = frame.size.height;

    if let Some(content) = panel.contentView() {
        content.setWantsLayer(true);
        if let Some(layer) = content.layer() {
            use objc2_quartz_core::CALayer;
            let layer: &CALayer = &*layer;
            let radius = (h / 2.0).min(12.0);
            layer.setCornerRadius(radius);
            layer.setMasksToBounds(true);
            // 原版的 Visual Action Overlay：半透明中性灰圆角面板，无描边
            layer.setBackgroundColor(Some(&NSColor::colorWithWhite_alpha(0.0, 0.38).CGColor()));
        }

        // 图标 + 动作名，整体垂直居中
        let show_label = h >= 140.0 && w >= 160.0;
        let large = w >= 320.0 && h >= 240.0;
        let icon_size: f64 = if large { 104.0 } else if show_label { 72.0 } else { 56.0 };
        let label_h: f64 = if large { 30.0 } else { 24.0 };
        let label_font: f64 = if large { 22.0 } else { 17.0 };
        let gap: f64 = if large { 16.0 } else { 12.0 };
        let group_h = if show_label { icon_size + gap + label_h } else { icon_size };
        let icon_x = ((w - icon_size) / 2.0).round();
        let icon_y = (h / 2.0 - group_h / 2.0 + if show_label { label_h + gap } else { 0.0 }).round();

        let icon_data = NSData::with_bytes(action_icon(action));
        if let Some(image) = NSImage::initWithData(NSImage::alloc(), &icon_data) {
            image.setSize(NSSize::new(icon_size, icon_size));
            let iv = NSImageView::new(mtm);
            iv.setImage(Some(&image));
            iv.setImageScaling(NSImageScaling::ScaleProportionallyUpOrDown);
            iv.setFrame(NSRect::new(
                NSPoint::new(icon_x, icon_y),
                NSSize::new(icon_size, icon_size),
            ));
            content.addSubview(&iv);
        }

        if show_label {
            let label_y = icon_y - gap - label_h;
            let label = NSTextField::labelWithString(
                &NSString::from_str(tr(lang, action_label_key(action))),
                mtm,
            );
            label.setFont(Some(&NSFont::boldSystemFontOfSize(label_font)));
            label.setAlignment(NSTextAlignment::Center);
            label.setBezeled(false);
            label.setDrawsBackground(false);
            label.setTextColor(Some(&NSColor::colorWithWhite_alpha(1.0, 0.98)));
            label.setFrame(NSRect::new(
                NSPoint::new(12.0, label_y),
                NSSize::new((w - 24.0).max(0.0), label_h),
            ));
            content.addSubview(&label);
        }
    }

    panel.orderFront(None);

    panel.setAlphaValue(1.0);

    // 停留后淡出，再关闭。NSPanel 是 MainThreadOnly：用 Send 包装携带 +1 引用的裸指针，
    // 解引用只在主线程的 dispatch 闭包里进行。
    let raw1 = RawPanel(Retained::into_raw(panel.clone()));
    let raw2 = RawPanel(Retained::into_raw(panel.clone()));
    std::thread::spawn(move || {
        std::thread::sleep(std::time::Duration::from_millis(660));
        let r1 = raw1;
        dispatch_to_main(move || {
            let r = r1;
            if let Some(p) = unsafe { Retained::from_raw(r.0) } {
                p.setAlphaValue(0.0);
            }
        });
        std::thread::sleep(std::time::Duration::from_millis(320));
        let r2 = raw2;
        dispatch_to_main(move || {
            let r = r2;
            if let Some(p) = unsafe { Retained::from_raw(r.0) } {
                p.orderOut(None);
            }
        });
    });
}

/// 携带 NSPanel 裸指针跨线程的 Send 包装（解引用仅在主线程进行）
struct RawPanel(*mut NSPanel);
unsafe impl Send for RawPanel {}

/// 把闭包派发到主线程（GCD main queue）
fn dispatch_to_main(f: impl FnOnce() + Send + 'static) {
    let boxed: Box<Box<dyn FnOnce() + Send>> = Box::new(Box::new(f));
    let ptr = Box::into_raw(boxed);
    unsafe {
        dispatch_async_f(
            &dispatch_main_q as *const _ as *mut std::ffi::c_void,
            ptr as *mut std::ffi::c_void,
            run,
        );
    }

    extern "C" fn run(ctx: *mut std::ffi::c_void) {
        let boxed = unsafe { Box::from_raw(ctx as *mut Box<dyn FnOnce() + Send>) };
        (boxed)();
    }
}

#[link(name = "System", kind = "framework")]
extern "C" {
    #[link_name = "_dispatch_main_q"]
    static dispatch_main_q: std::ffi::c_void;
    fn dispatch_async_f(
        queue: *mut std::ffi::c_void,
        context: *mut std::ffi::c_void,
        work: extern "C" fn(*mut std::ffi::c_void),
    );
}
