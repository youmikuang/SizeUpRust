//! 动作可视化覆盖层（Visual Action Overlay）
//!
//! 执行布局动作时，在窗口目标位置**中央**短暂显示一个圆角卡片：
//! - 面板尺寸 208×214pt（圆角 14），不铺满整个目标区域
//! - 半透明中性灰背景（rgba(96,100,104,0.78)）+ 白色动作图标 + 动作名称（中英文跟随界面语言）
//! - 停留约 0.66 秒后淡出关闭，不抢焦点、不挡鼠标
//!
//! 坐标：CoreGraphics 左上原点 → AppKit 左下原点：
//! `appkit_y = 主屏高度 - y - height`（主屏高度是全局翻转基准，多显示器下也成立）。

use std::cell::RefCell;

use crate::i18n::{tr, Lang};
use crate::window_manager::{primary_screen_height, Action, CGRect};
use objc2::rc::Retained;
use objc2::{msg_send, AnyThread, MainThreadMarker, MainThreadOnly};
use objc2_app_kit::{
    NSAnimationContext, NSBackingStoreType, NSColor, NSFont, NSImage, NSImageView, NSImageScaling,
    NSPanel, NSPopUpMenuWindowLevel, NSTextAlignment, NSTextField, NSWindowCollectionBehavior,
    NSWindowStyleMask,
};
use objc2_foundation::{NSData, NSPoint, NSRect, NSSize, NSString};

/// 高亮卡片样式（对照效果图：208×214，圆角 14，原版 SizeUp 覆盖层图标）
/// 原版图标是横向圆角矩形（@2x 为 340×280），这里按 128×106 等比显示。
const PANEL_W: f64 = 208.0;
const PANEL_H: f64 = 214.0;
const CORNER_RADIUS: f64 = 14.0;
const ICON_W: f64 = 128.0;
const ICON_H: f64 = 106.0;
const LABEL_H: f64 = 34.0;
const LABEL_FONT: f64 = 28.0;
const GAP: f64 = 20.0;
const PAD_TOP: f64 = 24.0;
const PAD_BOTTOM: f64 = 20.0;
const PAD_X: f64 = 16.0;
const CONTENT_Y_OFFSET: f64 = -2.0;

thread_local! {
    /// 当前正在显示的高亮面板：显示新图标前必须先隐藏上一个，避免多个图标重叠
    static ACTIVE_OVERLAY: RefCell<Option<Retained<NSPanel>>> = const { RefCell::new(None) };
}

/// 显示动作高亮：在 `rect`（CoreGraphics 坐标）的目标区域中央显示原版灰色圆角方块 + 图标 + 名称。
/// `screen_height` 仅作无法取得主屏高度时的回退值。必须在主线程调用。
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
    // AppKit 全局坐标以主屏左下角为原点：y 翻转必须用主屏高度（目标屏高度只适用于主屏）
    let flip_h = {
        let h = primary_screen_height();
        if h > 0.0 { h } else { screen_height }
    };

    // 紧凑方块居中放在目标区域中央（rect 为 CoreGraphics 左上原点坐标）
    let center_x = rect.x + rect.width / 2.0;
    let center_y = rect.y + rect.height / 2.0;
    let box_x = center_x - PANEL_W / 2.0;
    let box_top = center_y - PANEL_H / 2.0;
    let appkit_y = flip_h - box_top - PANEL_H;
    let frame = NSRect::new(NSPoint::new(box_x, appkit_y), NSSize::new(PANEL_W, PANEL_H));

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
    // NSPanel 默认 hidesOnDeactivate = YES：App 未激活（例如没打开偏好设置）时面板一显示就会被隐藏，
    // 表现为只有打开设置时才能看到高亮框。这里禁用该行为。
    panel.setHidesOnDeactivate(false);
    panel.setCollectionBehavior(
        NSWindowCollectionBehavior::Transient
            | NSWindowCollectionBehavior::IgnoresCycle
            | NSWindowCollectionBehavior::FullScreenAuxiliary
            | NSWindowCollectionBehavior::Stationary,
    );
    panel.setAlphaValue(0.0);

    if let Some(content) = panel.contentView() {
        content.setWantsLayer(true);
        if let Some(layer) = content.layer() {
            layer.setCornerRadius(CORNER_RADIUS);
            layer.setMasksToBounds(true);
            // 对照效果图：rgba(96, 100, 104, 0.78) 的中性灰圆角卡片
            layer.setBackgroundColor(Some(&NSColor::colorWithCalibratedRed_green_blue_alpha(
                96.0 / 255.0,
                100.0 / 255.0,
                104.0 / 255.0,
                0.78,
            ).CGColor()));
        }

        // 按设计稿 layout_rects()（左上原点）计算，再换算成 AppKit 左下原点坐标：
        // inner_h = 214 - 24 - 20 = 170；block_h = 72 + 16 + 24 = 112
        // start_y(顶) = 24 + (170 - 112)/2 - 2 = 51
        let inner_h = (PANEL_H - PAD_TOP - PAD_BOTTOM).max(0.0);
        let block_h = ICON_H + GAP + LABEL_H;
        let start_y = PAD_TOP + ((inner_h - block_h) * 0.5).max(0.0) + CONTENT_Y_OFFSET;
        let label_top = start_y + ICON_H + GAP;
        let label_y = PANEL_H - label_top - LABEL_H;
        let icon_slot_y = PANEL_H - start_y - ICON_H;
        let icon_x = ((PANEL_W - ICON_W) * 0.5).round();

        let icon_data = NSData::with_bytes(action_icon(action));
        if let Some(image) = NSImage::initWithData(NSImage::alloc(), &icon_data) {
            // 原版图标自带宽高比（约 340×280），等比缩放到 ICON_W×ICON_H 槽位内并居中
            let orig = image.size();
            let (draw_w, draw_h) = if orig.width > 0.0 && orig.height > 0.0 {
                let scale = (ICON_W / orig.width).min(ICON_H / orig.height);
                ((orig.width * scale).round(), (orig.height * scale).round())
            } else {
                (ICON_W, ICON_H)
            };
            image.setSize(NSSize::new(draw_w, draw_h));
            let iv = NSImageView::new(mtm);
            iv.setImage(Some(&image));
            iv.setImageScaling(NSImageScaling::ScaleProportionallyUpOrDown);
            iv.setFrame(NSRect::new(
                NSPoint::new(
                    icon_x + ((ICON_W - draw_w) / 2.0).round(),
                    icon_slot_y + ((ICON_H - draw_h) / 2.0).round(),
                ),
                NSSize::new(draw_w, draw_h),
            ));
            content.addSubview(&iv);
        }

        let label = NSTextField::labelWithString(
            &NSString::from_str(tr(lang, action_label_key(action))),
            mtm,
        );
        // 设计稿：28px、常规字重、纯白 #ffffff
        label.setFont(Some(&NSFont::systemFontOfSize(LABEL_FONT)));
        label.setAlignment(NSTextAlignment::Center);
        label.setBezeled(false);
        label.setDrawsBackground(false);
        label.setTextColor(Some(&NSColor::colorWithWhite_alpha(1.0, 1.0)));
        label.setFrame(NSRect::new(
            NSPoint::new(PAD_X, label_y),
            NSSize::new(PANEL_W - PAD_X * 2.0, LABEL_H),
        ));
        content.addSubview(&label);
    }

    // 先隐藏上一个高亮面板，再显示新的，避免连续动作时多个图标重叠
    ACTIVE_OVERLAY.with(|slot| {
        if let Some(old) = slot.borrow_mut().replace(panel.clone()) {
            old.orderOut(None);
        }
    });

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
                NSAnimationContext::beginGrouping();
                NSAnimationContext::currentContext().setDuration(0.30);
                let animator: Retained<objc2::runtime::AnyObject> = unsafe { msg_send![&*p, animator] };
                let _: () = unsafe { msg_send![&*animator, setAlphaValue: 0.0f64] };
                NSAnimationContext::endGrouping();
            }
        });
        std::thread::sleep(std::time::Duration::from_millis(320));
        let r2 = raw2;
        dispatch_to_main(move || {
            let r = r2;
            if let Some(p) = unsafe { Retained::from_raw(r.0) } {
                p.orderOut(None);
                // 只有自己仍是当前面板时才清空，避免误清掉后来显示的新面板
                let is_current = ACTIVE_OVERLAY.with(|slot| {
                    slot.borrow()
                        .as_ref()
                        .is_some_and(|cur| std::ptr::eq(&**cur, &*p))
                });
                if is_current {
                    ACTIVE_OVERLAY.with(|slot| *slot.borrow_mut() = None);
                }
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
