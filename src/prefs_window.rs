//! 原生 Preferences 窗口（按原版 SizeUp 偏好面板 1:1 复刻）
//!
//! - 工具栏分页：General / Shortcuts / Margins / Partitions / Advanced（各分页窗口尺寸与原版一致）
//! - 所有改动即时生效并写回配置文件（通过 [`Callbacks::on_change`] 通知 main.rs）
//! - 界面文案走 `crate::i18n`，切换语言后整窗重建
//!
//! objc2 0.6 约束：`define_class!` 的 ivar 类型必须实现 `Encode`，`Retained<AppKit 对象>` 不满足，
//! 因此 ivar 只放一个指向堆状态的裸指针，所有对象都放在 `PrefsHandle` 持有的 `Box<PrefsState>` 里。

#![allow(deprecated)]

use std::cell::{Cell, RefCell};

use objc2::rc::Retained;
use objc2::{define_class, msg_send, AnyThread, DefinedClass, MainThreadMarker, MainThreadOnly, Message};
use objc2_app_kit::*;
use objc2_foundation::{NSArray, NSData, NSDictionary, NSObject, NSObjectProtocol, NSPoint, NSRect, NSSize, NSString};
use objc2_quartz_core::CALayer;

use crate::config::{CenterResizeMode, Config};
use crate::i18n::{self, tr, Lang};

/// 分页标识（工具栏 item identifier，固定英文；显示文案走 i18n）
const TAB_IDS: &[&str] = &["General", "Shortcuts", "Margins", "Partitions", "Advanced"];
const TAB_KEYS: &[&str] = &["tab.general", "tab.shortcuts", "tab.margins", "tab.partitions", "tab.advanced"];

/// 分页图标（原版 pref-*@2x.png）
const TAB_ICONS: &[&[u8]] = &[
    include_bytes!("../assets/prefs_hd/general.png"),
    include_bytes!("../assets/prefs_hd/shortcuts.png"),
    include_bytes!("../assets/prefs_hd/margins.png"),
    include_bytes!("../assets/prefs_hd/partitions.png"),
    include_bytes!("../assets/prefs_hd/advanced.png"),
];

/// 每个分页的内容区尺寸（宽, 高），由原版截图按 2 倍屏换算而来
const PAGE_SIZES: &[(f64, f64)] =
    &[(377.0, 318.0), (815.0, 480.0), (614.0, 258.0), (614.0, 258.0), (460.0, 245.0)];

/// 自绘顶部栏（居中标题 + 分页标签）的高度。
/// 用 FullSizeContentView 让 contentView 覆盖整个窗口，顶部栏高度固定，页面占剩余空间。
const TAB_BAR_H: f64 = 80.0;

pub type ChangeFn = Box<dyn Fn(Config) + Send + 'static>;
pub type VoidFn = Box<dyn Fn() + Send + 'static>;

/// 回调集合
pub struct Callbacks {
    pub on_change: ChangeFn,
    pub on_quit: VoidFn,
    pub on_about: VoidFn,
    pub on_check_updates: VoidFn,
    /// 设置「登录时启动」（系统登录项，由 main.rs 实现）
    pub toggle_login: Box<dyn Fn(bool) + Send + 'static>,
    pub login_enabled: Box<dyn Fn() -> bool + Send + 'static>,
    /// 录制快捷键期间临时注销全局热键（否则录 "Ctrl+Alt+Left" 会同时触发分屏动作）
    pub suspend_shortcuts: Box<dyn Fn(bool) + Send + 'static>,
}

// =====================================================================
// 动作行：Shortcuts 页每一行（图标开关 + 名称 + 快捷键录制器）
// =====================================================================

macro_rules! row {
    ($id:literal, $key:literal, $field:ident) => {
        Row {
            id: $id,
            key: $key,
            icon: include_bytes!(concat!("../assets/icons/", $id, ".png")),
            dim: include_bytes!(concat!("../assets/icons/dim/", $id, ".png")),
            get: |c| c.shortcuts.$field.clone(),
            set: |c, v| c.shortcuts.$field = v,
        }
    };
}

struct Row {
    id: &'static str,
    key: &'static str,
    icon: &'static [u8],
    dim: &'static [u8],
    get: fn(&Config) -> String,
    set: fn(&mut Config, String),
}

const ROWS: &[Row] = &[
    row!("left", "sc.left", left),
    row!("right", "sc.right", right),
    row!("up", "sc.up", up),
    row!("down", "sc.down", down),
    row!("upper_left", "sc.upper_left", upper_left),
    row!("upper_right", "sc.upper_right", upper_right),
    row!("lower_left", "sc.lower_left", lower_left),
    row!("lower_right", "sc.lower_right", lower_right),
    row!("space_prev", "sc.space_prev", space_prev),
    row!("space_next", "sc.space_next", space_next),
    row!("space_above", "sc.space_above", space_above),
    row!("space_below", "sc.space_below", space_below),
    row!("snap_back", "sc.snapback", snap_back),
    row!("full_screen", "sc.full_screen", full_screen),
    row!("center", "sc.center", center),
    row!("prev_monitor", "sc.prev_monitor", prev_monitor),
    row!("next_monitor", "sc.next_monitor", next_monitor),
];

fn row_index(id: &str) -> Option<usize> {
    ROWS.iter().position(|r| r.id == id)
}

/// 控件 tag（NSControl.tag）
const T_PREFS_LAUNCH: isize = 2;
const T_MENU_BAR: isize = 3;
const T_TOOLTIPS: isize = 4;
const T_OVERLAY: isize = 5;
const T_UPDATES: isize = 6;
const T_CENTER_WIDTH: isize = 31;
const T_CENTER_HEIGHT: isize = 32;
const T_CENTER_W_RATIO: isize = 33;
const T_CENTER_H_RATIO: isize = 34;
const T_MARGIN_TOP: isize = 20;
const T_MARGIN_BOTTOM: isize = 21;
const T_MARGIN_LEFT: isize = 22;
const T_MARGIN_RIGHT: isize = 23;
const T_MARGIN_GAP: isize = 24;
const T_SLIDER_SPLIT_V: isize = 50;
const T_SLIDER_SPLIT_H: isize = 51;
const T_SLIDER_QUARTER_V: isize = 52;
const T_SLIDER_QUARTER_H: isize = 53;
const T_RESET_SPLIT: isize = 70;
const T_RESET_QUARTER: isize = 71;
const T_BEHAVIOR_CENTER: isize = 80;
const T_BEHAVIOR_BOUNDS: isize = 81;

// =====================================================================
// 快捷键录制控件
// =====================================================================

struct RecorderIvars {
    state: *mut RecorderState,
}

// SAFETY: 仅在主线程访问；堆状态由视图独占（视图不释放它，重建次数极少）
unsafe impl Send for RecorderIvars {}
unsafe impl Sync for RecorderIvars {}

struct RecorderState {
    /// 对应 ROWS 中的行号
    tag: isize,
    /// 当前快捷键（配置字符串，空 = 未绑定）
    value: String,
    /// 是否处于等待按键状态
    recording: Cell<bool>,
    /// 录制过程中已按下的修饰键位（用于即时显示）
    mods: Cell<u8>,
    /// 目标控制器（强引用，在 `configureWithTarget:tag:` 中设置）
    target: Option<Retained<PrefsController>>,
    label: Retained<NSTextField>,
    clear: Retained<NSButton>,
}

define_class!(
    #[unsafe(super(NSView))]
    #[thread_kind = MainThreadOnly]
    #[name = "SizeUpHotkeyRecorder"]
    #[ivars = RecorderIvars]
    struct HotkeyRecorder;

    impl HotkeyRecorder {
        #[unsafe(method_id(initWithFrame:))]
        fn init_with_frame(this: objc2::rc::Allocated<Self>, frame: NSRect) -> Option<Retained<Self>> {
            let mtm = MainThreadMarker::new().expect("录制控件必须在主线程创建");
            let label = plain_label(mtm, "", 13.0, false);
            label.setAlignment(NSTextAlignment::Center);
            // NSTextField 的文字在 frame 内是顶对齐的，这里把 frame 收到单行文字高度再垂直居中，
            // 否则快捷键符号看起来会贴着输入框上沿。
            let line_h = 16.0;
            label.setFrame(NSRect::new(
                NSPoint::new(6.0, ((frame.size.height - line_h) / 2.0).round()),
                NSSize::new(frame.size.width - 30.0, line_h),
            ));
            label.setAutoresizingMask(NSAutoresizingMaskOptions::ViewWidthSizable);
            let clear = NSButton::new(mtm);
            clear.setButtonType(NSButtonType::MomentaryPushIn);
            clear.setBezelStyle(NSBezelStyle::Circular);
            clear.setControlSize(NSControlSize::Small);
            clear.setTitle(&NSString::from_str("✕"));
            clear.setFont(Some(&NSFont::boldSystemFontOfSize(9.0)));
            clear.setFrame(NSRect::new(
                NSPoint::new(frame.size.width - 18.0, (frame.size.height - 15.0) / 2.0),
                NSSize::new(15.0, 15.0),
            ));
            clear.setAutoresizingMask(NSAutoresizingMaskOptions::ViewMinXMargin);
            let state = Box::new(RecorderState {
                tag: 0,
                value: String::new(),
                recording: Cell::new(false),
                mods: Cell::new(0),
                target: None,
                label,
                clear,
            });
            let this = this.set_ivars(RecorderIvars { state: Box::into_raw(state) });
            match unsafe { msg_send![super(this), initWithFrame: frame] } {
                Option::Some(this) => {
                    this.setWantsLayer(true);
                    this.addSubview(this.label());
                    this.addSubview(this.clear());
                    this.update_layer();
                    Option::Some(this)
                }
                Option::None => Option::None,
            }
        }

        /// 创建后绑定：目标控制器 + 行号
        #[unsafe(method(configureWithTarget:tag:))]
        fn configure_with_target_tag(&self, target: &PrefsController, tag: isize) {
            let st = self.state_mut();
            st.tag = tag;
            // 控制器由 PrefsHandle 持有，录制器随偏好窗口一起存活
            st.target = Some(target.retain());
            let self_obj: &objc2::runtime::AnyObject = self;
            unsafe { self.clear().setTarget(Some(self_obj)) };
            unsafe { self.clear().setAction(Some(objc2::sel!(clearShortcut:))) };
            self.refresh_text();
        }

        /// 接受第一响应者，才能收到 keyDown
        #[unsafe(method(acceptsFirstResponder))]
        fn accepts_first_responder(&self) -> bool {
            true
        }

        /// 行号（覆盖 NSResponder 的 tag，供控制器识别是哪一行）
        #[unsafe(method(tag))]
        fn tag(&self) -> isize {
            self.state().tag
        }

        #[unsafe(method(mouseDown:))]
        fn mouse_down(&self, _event: &NSEvent) {
            if let Some(w) = self.window() {
                w.makeFirstResponder(Some(self));
            }
            self.state().recording.set(true);
            self.state().mods.set(0);
            self.notify_recording(true);
            self.refresh_text();
            self.update_layer();
        }

        #[unsafe(method(resignFirstResponder))]
        fn resign_first_responder(&self) -> bool {
            if self.state().recording.get() {
                self.state().recording.set(false);
                self.notify_recording(false);
            }
            self.state().mods.set(0);
            self.refresh_text();
            self.update_layer();
            unsafe { msg_send![super(self), resignFirstResponder] }
        }

        #[unsafe(method(flagsChanged:))]
        fn flags_changed(&self, event: &NSEvent) {
            if self.state().recording.get() {
                self.state().mods.set(mods_bits(event.modifierFlags()));
                self.refresh_text();
            }
        }

        /// 录制中拦下 ⌘W / ⌘Q 等菜单快捷键，否则按 ⌘ 键组合会直接触发关闭/退出
        #[unsafe(method(performKeyEquivalent:))]
        fn perform_key_equivalent(&self, event: &NSEvent) -> objc2::runtime::Bool {
            if self.state().recording.get() {
                let _: () = unsafe { msg_send![self, keyDown: event] };
                return objc2::runtime::Bool::new(true);
            }
            false.into()
        }

        #[unsafe(method(keyDown:))]
        fn key_down(&self, event: &NSEvent) {
            // Esc：取消录制
            if event.keyCode() == 53 {
                if let Some(w) = self.window() {
                    w.makeFirstResponder(None);
                }
                return;
            }
            let code = event.keyCode();
            // 修饰键本身不构成快捷键（flagsChanged 已负责显示）
            if (54..=63).contains(&code) {
                return;
            }
            let flags = event.modifierFlags();
            let Some(key_name) = key_name(code) else {
                return;
            };
            // 只接受带修饰键的组合，避免单个字母 / 数字被全局占用
            let mods = mods_bits(flags);
            if mods == 0 {
                NSBeep();
                return;
            }
            let mut spec = String::new();
            if mods & 1 != 0 {
                spec.push_str("Ctrl+");
            }
            if mods & 2 != 0 {
                spec.push_str("Alt+");
            }
            if mods & 4 != 0 {
                spec.push_str("Shift+");
            }
            if mods & 8 != 0 {
                spec.push_str("Cmd+");
            }
            spec.push_str(&key_name);

            let was_recording = self.state().recording.replace(false);
            self.state().mods.set(0);
            if was_recording {
                self.notify_recording(false);
            }
            let target = self.state().target.clone().expect("未初始化 target");
            let value = NSString::from_str(&spec);
            let accepted: bool = unsafe { msg_send![&*target, recorderSubmitted: self, value: &*value] };
            if accepted {
                self.state_mut().value = spec;
            }
            self.refresh_text();
            self.update_layer();
            if let Some(w) = self.window() {
                w.makeFirstResponder(None);
            }
        }

        #[unsafe(method(clearShortcut:))]
        fn clear_shortcut(&self, _sender: &NSButton) {
            self.state_mut().value.clear();
            self.refresh_text();
            self.update_layer();
            if let Some(target) = self.state().target.as_ref() {
                let _: () = unsafe { msg_send![target, recorderCleared: self] };
            }
        }

        /// 取消本次录制：不改动快捷键配置，恢复显示原先的按键值
        #[unsafe(method(cancelRecording))]
        fn cancel_recording(&self) {
            let was = self.state().recording.replace(false);
            self.state().mods.set(0);
            if was {
                self.notify_recording(false);
            }
            self.refresh_text();
            self.update_layer();
            if let Some(w) = self.window() {
                w.makeFirstResponder(None);
            }
        }
    }
);

// 偏好设置里的按钮 / 勾选框：窗口不是 key window（例如刚从托盘菜单打开、App 尚未激活）时，
// 第一次点击也直接触发控件本身，而不是只用来激活窗口（默认 NSButton 需要点两下才生效）。
define_class!(
    #[unsafe(super(NSButton))]
    #[thread_kind = MainThreadOnly]
    #[name = "SizeUpFirstMouseButton"]
    struct FirstMouseButton;

    impl FirstMouseButton {
        #[unsafe(method(acceptsFirstMouse:))]
        fn accepts_first_mouse(&self, _event: Option<&NSEvent>) -> bool {
            true
        }
    }
);

fn first_mouse_button(mtm: MainThreadMarker) -> Retained<NSButton> {
    let b: Retained<FirstMouseButton> = unsafe { msg_send![FirstMouseButton::alloc(mtm), init] };
    unsafe { Retained::from_raw(Retained::into_raw(b) as *mut NSButton).expect("创建按钮失败") }
}

/// 强制激活应用。Accessory 应用的 `NSApp.activate()` 在新系统上是协作式的，可能无效，
/// 导致偏好窗口虽然显示在前台但不是 key window，控件需要点两下才生效。
fn activate_app(mtm: MainThreadMarker) {
    let app = NSApplication::sharedApplication(mtm);
    let _: () = unsafe { msg_send![&*app, activateIgnoringOtherApps: true] };
}

// 偏好设置窗口：点击录制框以外的地方或窗口失去焦点时，自动取消录制并恢复原快捷键显示。
define_class!(
    #[unsafe(super(NSWindow))]
    #[thread_kind = MainThreadOnly]
    #[name = "SizeUpPrefsWindow"]
    struct PrefsWindow;

    impl PrefsWindow {
        #[unsafe(method(sendEvent:))]
        fn send_event(&self, event: &NSEvent) {
            if event.r#type() == NSEventType::LeftMouseDown {
                cancel_recorder_if_outside(self, Some(event));
            }
            let _: () = unsafe { msg_send![super(self), sendEvent: event] };
        }

        #[unsafe(method(resignKeyWindow))]
        fn resign_key_window(&self) {
            cancel_recorder_if_outside(self, None);
            let _: () = unsafe { msg_send![super(self), resignKeyWindow] };
        }
    }
);

/// 当前第一响应者是录制控件、且（给定点击事件时）点击位置落在控件外，就取消录制恢复原值。
fn cancel_recorder_if_outside(window: &NSWindow, event: Option<&NSEvent>) {
    let Some(fr) = window.firstResponder() else { return };
    let responds: bool = unsafe { msg_send![&*fr, respondsToSelector: objc2::sel!(cancelRecording)] };
    if !responds {
        return;
    }
    if let Some(ev) = event {
        // 已确认它是 HotkeyRecorder（NSView 子类），可直接转成 NSView 做坐标判断
        let view: &NSView = unsafe { &*(&*fr as *const NSResponder as *const NSView) };
        let p = view.convertPoint_fromView(ev.locationInWindow(), None);
        let b = view.bounds();
        let inside = p.x >= b.origin.x
            && p.x <= b.origin.x + b.size.width
            && p.y >= b.origin.y
            && p.y <= b.origin.y + b.size.height;
        if inside {
            return;
        }
    }
    let _: () = unsafe { msg_send![&*fr, cancelRecording] };
}

impl HotkeyRecorder {
    /// 通知控制器录制开始 / 结束
    fn notify_recording(&self, started: bool) {
        if let Some(target) = self.state().target.as_ref() {
            let _: () = unsafe { msg_send![target, recorderRecording: self, started: started] };
        }
    }

    fn take_state_box(&self) -> Box<RecorderState> {
        let ptr = self.ivars().state;
        // SAFETY: 每个录制控件只在 build_pages 中调用一次，随后由 Controls 持有所有权，
        // 控件本身不会释放该指针（原实现的 Box 泄漏由 Controls 的 Drop 修复）。
        unsafe { Box::from_raw(ptr) }
    }

    /// 行号（define_class 内的 `tag` 方法对外不可见，用这个访问）
    fn row(&self) -> usize {
        self.state().tag as usize
    }
    fn state(&self) -> &RecorderState {
        unsafe { &*self.ivars().state }
    }
    fn state_mut(&self) -> &mut RecorderState {
        unsafe { &mut *self.ivars().state }
    }
    fn label(&self) -> &NSTextField {
        &self.state().label
    }
    fn clear(&self) -> &NSButton {
        &self.state().clear
    }

    /// 外部同步快捷键值（refresh 时）
    fn set_value(&self, spec: &str) {
        self.state_mut().value = spec.to_string();
        self.refresh_text();
        self.update_layer();
    }

    fn refresh_text(&self) {
        let st = self.state();
        let empty = st.value.is_empty() && !st.recording.get();
        let lang = st.target.as_ref()
            .map(|t| unsafe { (*t.ivars().state).lang })
            .unwrap_or(Lang::English);
        let text = if st.recording.get() {
            pending_glyphs(st.mods.get())
        } else if empty {
            tr(lang, "sc.record_hint").to_string()
        } else {
            i18n::hotkey_glyphs(&st.value)
        };
        st.label.setStringValue(&NSString::from_str(&text));
        let color = if empty { NSColor::placeholderTextColor() } else { NSColor::textColor() };
        st.label.setTextColor(Some(&color));
        st.clear.setHidden(st.value.is_empty() || st.recording.get());
    }

    fn update_layer(&self) {
        let recording = self.state().recording.get();
        let filled = !self.state().value.is_empty() || recording;
        let Some(layer) = self.layer() else { return };
        layer.setCornerRadius(5.0);
        if filled {
            layer.setBackgroundColor(Some(&NSColor::whiteColor().CGColor()));
            layer.setBorderWidth(1.0);
            let border = if recording {
                NSColor::controlAccentColor()
            } else {
                NSColor::colorWithWhite_alpha(0.0, 0.25)
            };
            layer.setBorderColor(Some(&border.CGColor()));
        } else {
            let bg = NSColor::colorWithWhite_alpha(1.0, 0.45);
            layer.setBackgroundColor(Some(&bg.CGColor()));
            layer.setBorderWidth(0.0);
            layer.setBorderColor(Some(&NSColor::clearColor().CGColor()));
        }
    }
}

/// 修饰键位：bit0 Ctrl, bit1 Alt, bit2 Shift, bit3 Cmd
fn mods_bits(flags: NSEventModifierFlags) -> u8 {
    let mut m = 0;
    if flags.contains(NSEventModifierFlags::Control) {
        m |= 1;
    }
    if flags.contains(NSEventModifierFlags::Option) {
        m |= 2;
    }
    if flags.contains(NSEventModifierFlags::Shift) {
        m |= 4;
    }
    if flags.contains(NSEventModifierFlags::Command) {
        m |= 8;
    }
    m
}

fn pending_glyphs(mods: u8) -> String {
    let mut s = String::new();
    if mods & 1 != 0 {
        s.push('⌃');
    }
    if mods & 2 != 0 {
        s.push('⌥');
    }
    if mods & 4 != 0 {
        s.push('⇧');
    }
    if mods & 8 != 0 {
        s.push('⌘');
    }
    s
}

/// 按键 → 配置字符串里的键名（均为 global-hotkey 可解析的名称；ANSI 虚拟键码）
fn key_name(code: u16) -> Option<String> {
    // ANSI 虚拟键码（Carbon Events.h）
    const KEYS: &[(u16, &str)] = &[
        (0, "A"), (1, "S"), (2, "D"), (3, "F"), (4, "H"), (5, "G"), (6, "Z"), (7, "X"),
        (8, "C"), (9, "V"), (11, "B"), (12, "Q"), (13, "W"), (14, "E"), (15, "R"),
        (16, "Y"), (17, "T"), (31, "O"), (32, "U"), (34, "I"), (35, "P"), (37, "L"),
        (38, "J"), (40, "K"), (45, "N"), (46, "M"),
        (18, "1"), (19, "2"), (20, "3"), (21, "4"), (22, "6"), (23, "5"), (25, "9"),
        (26, "7"), (28, "8"), (29, "0"),
        (27, "Minus"), (24, "Equal"), (33, "BracketLeft"), (30, "BracketRight"),
        (42, "Backslash"), (41, "Semicolon"), (39, "Quote"), (50, "Backquote"),
        (43, "Comma"), (44, "Slash"), (47, "Period"),
        (123, "Left"), (124, "Right"), (125, "Up"), (126, "Down"),
        (49, "Space"), (36, "Return"), (48, "Tab"), (51, "Backspace"), (117, "Delete"),
        (115, "Home"), (119, "End"), (116, "PageUp"), (121, "PageDown"),
        (122, "F1"), (120, "F2"), (99, "F3"), (118, "F4"), (96, "F5"), (97, "F6"),
        (98, "F7"), (100, "F8"), (101, "F9"), (109, "F10"), (103, "F11"), (111, "F12"),
    ];
    KEYS.iter().find(|(c, _)| *c == code).map(|(_, n)| n.to_string())
}

// =====================================================================
// 控制器：工具栏委托 + 全部控件动作
// =====================================================================

/// 当前窗口里所有需要同步状态的控件（切换语言时整体重建）
struct Controls {
    general: Vec<Retained<NSButton>>,
    popup_lang: Retained<NSPopUpButton>,
    chk_enable: Retained<NSButton>,
    icon_btns: Vec<Retained<NSButton>>,
    recorders: Vec<Retained<HotkeyRecorder>>,
    /// 录制控件的堆状态，由这里统一持有并在重建时释放
    _recorder_states: Vec<Box<RecorderState>>,
    chk_prop: Retained<NSButton>,
    chk_resize: Retained<NSButton>,
    radios: [Retained<NSButton>; 2],
    center_fields: Vec<Retained<NSTextField>>,
    btn_restore: Retained<NSButton>,
    margin_fields: Vec<Retained<NSTextField>>,
    margin_enabled: [Retained<NSButton>; 2],
    sliders: Vec<Retained<NSSlider>>,
    part_fields: Vec<Retained<NSTextField>>,
    split_lines: [Retained<CALayer>; 2],
    quarter_lines: [Retained<CALayer>; 2],
    adv: Vec<Retained<NSButton>>,
}

/// 顶部栏单个分页标签（背景 + 文字；点击由覆盖其上的透明按钮处理）
struct TabCell {
    bg: Retained<NSView>,
    label: Retained<NSTextField>,
}

/// 堆上的全部状态（Rust 侧持有所有 Retained<ObjC 对象>）
struct PrefsState {
    cfg: Config,
    lang: Lang,
    /// 当前已应用到控件上的 tooltip 开关值（用于判断是否需要重建页面）
    tooltips_applied: bool,
    cbs: Callbacks,
    window: RefCell<Option<Retained<NSWindow>>>,
    selected: Cell<usize>,
    pages: RefCell<Vec<Retained<NSView>>>,
    controls: RefCell<Option<Controls>>,
    tab_cells: RefCell<Vec<TabCell>>,
    tab_title: RefCell<Option<Retained<NSTextField>>>,
}

/// ivars：仅一个裸指针
struct Ivars {
    state: *mut PrefsState,
}

// SAFETY: PrefsState 只在主线程访问；裸指针的有效期由 PrefsHandle 保证
unsafe impl Send for Ivars {}
unsafe impl Sync for Ivars {}

define_class!(
    #[unsafe(super(NSObject))]
    #[thread_kind = MainThreadOnly]
    #[name = "SizeUpPrefsController"]
    #[ivars = Ivars]
    struct PrefsController;

    impl PrefsController {
        // ---- General ----

        #[unsafe(method(loginClicked:))]
        fn login_clicked(&self, sender: &NSButton) {
            let on = sender.state() == NSControlStateValueOn;
            let cbs = unsafe { &(*self.ivars().state).cbs };
            (cbs.toggle_login)(on);
            let enabled = (cbs.login_enabled)();
            sender.setState(if enabled { NSControlStateValueOn } else { NSControlStateValueOff });
        }

        /// General 页各复选框（按 tag 区分）
        #[unsafe(method(generalToggled:))]
        fn general_toggled(&self, sender: &NSButton) {
            let on = sender.state() == NSControlStateValueOn;
            match sender.tag() {
                T_PREFS_LAUNCH => self.update(|c| c.general.show_preferences_on_launch = on),
                T_MENU_BAR => self.update(|c| c.general.show_in_menu_bar = on),
                T_TOOLTIPS => self.update(|c| c.general.show_tooltips = on),
                T_OVERLAY => self.update(|c| c.general.show_action_overlay = on),
                T_UPDATES => self.update(|c| c.general.check_updates = on),
                _ => {}
            }
        }

        #[unsafe(method(langChanged:))]
        fn lang_changed(&self, sender: &NSPopUpButton) {
            let lang = match sender.indexOfSelectedItem() {
                1 => "en",
                2 => "zh",
                _ => "system",
            };
            self.update(|c| c.general.language = lang.to_string());
        }

        #[unsafe(method(checkUpdates:))]
        fn check_updates(&self, _sender: &NSButton) {
            (unsafe { &(*self.ivars().state).cbs }.on_check_updates)();
        }

        #[unsafe(method(aboutClicked:))]
        fn about_clicked(&self, _sender: &objc2::runtime::AnyObject) {
            (unsafe { &(*self.ivars().state).cbs }.on_about)();
        }

        #[unsafe(method(quitClicked:))]
        fn quit_clicked(&self, _sender: &objc2::runtime::AnyObject) {
            (unsafe { &(*self.ivars().state).cbs }.on_quit)();
        }

        /// 主菜单 Window → Close（⌘W）
        #[unsafe(method(closePreferences:))]
        fn close_preferences(&self, _sender: &objc2::runtime::AnyObject) {
            if let Some(w) = self.state().window.borrow().as_ref() {
                w.close();
                // 某些系统版本 close 后窗口仍留在层级里，兜底强制隐藏
                if w.isVisible() {
                    w.orderOut(None);
                }
            }
        }

        // ---- Shortcuts ----

        /// 行首图标：在菜单中显示 / 隐藏该动作
        #[unsafe(method(iconToggled:))]
        fn icon_toggled(&self, sender: &NSButton) {
            let idx = sender.tag() as usize;
            let Some(row) = ROWS.get(idx) else { return };
            let id = row.id;
            let visible = sender.state() == NSControlStateValueOn;
            self.update(|c| {
                c.shortcuts.hidden.retain(|h| h != id);
                if !visible {
                    c.shortcuts.hidden.push(id.to_string());
                }
            });
        }

        #[unsafe(method(recorderSubmitted:value:))]
        fn recorder_submitted(&self, sender: &HotkeyRecorder, value: &NSString) -> bool {
            let spec = value.to_string();
            self.apply_shortcut(sender.row(), &spec)
        }

        #[unsafe(method(recorderCleared:))]
        fn recorder_cleared(&self, sender: &HotkeyRecorder) {
            self.apply_shortcut(sender.row(), "");
        }

        #[unsafe(method(recorderRecording:started:))]
        fn recorder_recording(&self, _sender: &HotkeyRecorder, started: bool) {
            (self.state().cbs.suspend_shortcuts)(started);
        }

        #[unsafe(method(enableShortcuts:))]
        fn enable_shortcuts(&self, sender: &NSButton) {
            let on = sender.state() == NSControlStateValueOn;
            self.update(|c| c.shortcuts.enabled = on);
        }

        #[unsafe(method(proportionalToggled:))]
        fn proportional_toggled(&self, sender: &NSButton) {
            let on = sender.state() == NSControlStateValueOn;
            self.update(|c| c.behavior.resize_proportionally = on);
        }

        /// Center「And Resize To...」复选框：取消 = Keep，勾上 = 恢复 Relative/Absolute
        #[unsafe(method(resizeEnabled:))]
        fn resize_enabled(&self, sender: &NSButton) {
            if sender.state() == NSControlStateValueOn {
                let previous = self.state().cfg.general.center_resize_mode;
                let mode = if previous == CenterResizeMode::Keep { CenterResizeMode::Relative } else { previous };
                self.update(|c| c.general.center_resize_mode = mode);
            } else {
                self.update(|c| c.general.center_resize_mode = CenterResizeMode::Keep);
            }
        }

        /// Center「And Resize To...」下方的两个单选项（tag 0=Absolute, 1=Relative）
        #[unsafe(method(resizeMode:))]
        fn resize_mode(&self, sender: &NSButton) {
            let mode = match sender.tag() {
                0 => CenterResizeMode::Absolute,
                _ => CenterResizeMode::Relative,
            };
            self.update(|c| c.general.center_resize_mode = mode);
        }

        #[unsafe(method(restoreDefaults:))]
        fn restore_defaults(&self, _sender: &NSButton) {
            self.update(|c| c.shortcuts = crate::config::ShortcutsConfig::default());
            self.sync_values();
        }

        // ---- Margins ----

        /// 数值输入框（Center 尺寸 / 边距 / 分区比例，按 tag 区分）
        #[unsafe(method(numberChanged:))]
        fn number_changed(&self, sender: &NSTextField) {
            let tag = sender.tag();
            let raw = sender.stringValue().to_string();
            let raw = raw.trim();
            let value = raw
                .trim_end_matches(['%', 'w', 'h', ' '])
                .parse::<f64>()
                .ok()
                .filter(|v| v.is_finite());
            let Some(v) = value else {
                NSBeep();
                self.sync_values();
                return;
            };
            let (ok, f): (bool, Box<dyn FnOnce(&mut Config)>) = match tag {
                T_CENTER_WIDTH => (v >= 100.0 && v <= 10000.0, Box::new(move |c| c.general.center_width = v)),
                T_CENTER_HEIGHT => (v >= 100.0 && v <= 10000.0, Box::new(move |c| c.general.center_height = v)),
                T_CENTER_W_RATIO => (v >= 5.0 && v <= 100.0, Box::new(move |c| c.general.center_width_ratio = v / 100.0)),
                T_CENTER_H_RATIO => (v >= 5.0 && v <= 100.0, Box::new(move |c| c.general.center_height_ratio = v / 100.0)),
                T_MARGIN_TOP => (v >= 0.0 && v <= 1000.0, Box::new(move |c| c.margins.screen_top = v)),
                T_MARGIN_BOTTOM => (v >= 0.0 && v <= 1000.0, Box::new(move |c| c.margins.screen_bottom = v)),
                T_MARGIN_LEFT => (v >= 0.0 && v <= 1000.0, Box::new(move |c| c.margins.screen_left = v)),
                T_MARGIN_RIGHT => (v >= 0.0 && v <= 1000.0, Box::new(move |c| c.margins.screen_right = v)),
                T_MARGIN_GAP => (v >= 0.0 && v <= 100.0, Box::new(move |c| c.margins.window_gap = v)),
                T_SLIDER_SPLIT_V => (v >= 10.0 && v <= 90.0, Box::new(move |c| c.partitions.split_vertical = v)),
                T_SLIDER_SPLIT_H => (v >= 10.0 && v <= 90.0, Box::new(move |c| c.partitions.split_horizontal = v)),
                T_SLIDER_QUARTER_V => (v >= 10.0 && v <= 90.0, Box::new(move |c| c.partitions.quarter_vertical = v)),
                T_SLIDER_QUARTER_H => (v >= 10.0 && v <= 90.0, Box::new(move |c| c.partitions.quarter_horizontal = v)),
                _ => (true, Box::new(|_| {})),
            };
            if ok {
                self.update(move |c| f(c));
            } else {
                NSBeep();
            }
            self.sync_values();
        }

        #[unsafe(method(marginScreenEnabled:))]
        fn margin_screen_enabled(&self, sender: &NSButton) {
            let on = sender.state() == NSControlStateValueOn;
            self.update(|c| c.margins.screen_enabled = on);
        }

        #[unsafe(method(marginPartitionEnabled:))]
        fn margin_partition_enabled(&self, sender: &NSButton) {
            let on = sender.state() == NSControlStateValueOn;
            self.update(|c| c.margins.partition_enabled = on);
        }

        // ---- Partitions ----

        #[unsafe(method(sliderChanged:))]
        fn slider_changed(&self, sender: &NSSlider) {
            let v = sender.doubleValue();
            let tag = sender.tag();
            self.update(move |c| match tag {
                T_SLIDER_SPLIT_V => c.partitions.split_vertical = v,
                T_SLIDER_SPLIT_H => c.partitions.split_horizontal = v,
                T_SLIDER_QUARTER_V => c.partitions.quarter_vertical = v,
                _ => c.partitions.quarter_horizontal = v,
            });
            self.sync_values();
        }

        #[unsafe(method(resetPartitions:))]
        fn reset_partitions(&self, sender: &NSButton) {
            let quarter = sender.tag() == T_RESET_QUARTER;
            self.update(move |c| {
                if quarter {
                    c.partitions.quarter_vertical = 50.0;
                    c.partitions.quarter_horizontal = 50.0;
                } else {
                    c.partitions.split_vertical = 50.0;
                    c.partitions.split_horizontal = 50.0;
                }
            });
            self.sync_values();
        }

        // ---- Advanced ----

        #[unsafe(method(behaviorToggled:))]
        fn behavior_toggled(&self, sender: &NSButton) {
            let on = sender.state() == NSControlStateValueOn;
            match sender.tag() {
                T_BEHAVIOR_CENTER => self.update(|c| c.behavior.center_if_not_fully_resized = on),
                T_BEHAVIOR_BOUNDS => self.update(|c| c.behavior.keep_in_bounds = on),
                _ => self.update(|c| c.behavior.account_for_drawers = on),
            }
        }

        // ---- 顶部栏分页 ----

        #[unsafe(method(tabClicked:))]
        fn tab_clicked(&self, sender: &NSButton) {
            let idx = sender.tag() as usize;
            if idx < TAB_IDS.len() {
                self.select_tab(idx);
            }
        }
    }

    unsafe impl NSObjectProtocol for PrefsController {}
);

impl PrefsController {
    fn state(&self) -> &PrefsState {
        unsafe { &*self.ivars().state }
    }

    /// 修改配置并立即生效（通知 main.rs），随后刷新依赖项的显示
    fn update(&self, f: impl FnOnce(&mut Config)) {
        let ptr = self.ivars().state;
        let mut cfg = unsafe { (*ptr).cfg.clone() };
        f(&mut cfg);
        unsafe { (*ptr).cfg = cfg.clone() };
        (unsafe { &(*ptr).cbs }.on_change)(cfg);
        self.sync_dynamic();
    }

    /// 写入某一行快捷键；与其他动作冲突时提示并拒绝
    fn apply_shortcut(&self, idx: usize, spec: &str) -> bool {
        let Some(row) = ROWS.get(idx) else { return false };
        if !spec.is_empty() {
            if let Some(other) = ROWS.iter().find(|r| r.id != row.id && (r.get)(&self.state().cfg) == spec) {
                let lang = self.state().lang;
                let msg = tr(lang, "alert.occupied").replace("{action}", tr(lang, other.key));
                NSBeep();
                show_alert("SizeUpRust", &msg);
                return false;
            }
        }
        self.update(|c| (row.set)(c, spec.to_string()));
        true
    }

    /// 切换分页：按该分页的尺寸调整窗口（顶边保持不动），并切换显示的页面
    fn select_tab(&self, idx: usize) {
        let Some(&(cw, ch)) = PAGE_SIZES.get(idx) else { return };
        self.state().selected.set(idx);
        let Some(w) = self.state().window.borrow().as_ref().cloned() else { return };
        let lang = self.state().lang;
        let pages = self.state().pages.borrow();
        // 动画期间禁止页面的自动布局（掉帧的根源：每帧都触发大页面重排）。
        // 页面直接放到目标尺寸：窗口变宽时内容被裁剪逐步揭示，变窄时右侧先空出来。
        for (i, p) in pages.iter().enumerate() {
            p.setHidden(i != idx);
            p.setAutoresizingMask(NSAutoresizingMaskOptions::empty());
            p.setFrame(NSRect::new(NSPoint::new(0.0, 0.0), NSSize::new(cw, ch)));
        }
        drop(pages);
        self.sync_tab_bar();
        w.setTitle(&NSString::from_str(tr(lang, TAB_KEYS[idx])));

        // 目标尺寸与当前一致（边距 ↔ 分区）就不需要动画
        let current = w.frame().size;
        let target = NSSize::new(cw, ch + TAB_BAR_H);
        if (current.width - target.width).abs() < 0.5 && (current.height - target.height).abs() < 0.5 {
            return;
        }

        // 高度立即到位：tab 切换只做左右（宽度）动画，上下不参与动画
        if (current.height - target.height).abs() >= 0.5 {
            let mut f = w.frame();
            f.origin.y += f.size.height - target.height;
            f.size.height = target.height;
            w.setFrame_display(f, true);
        }

        // 宽度平滑动画：左边框保持原位、宽度不足时只向右扩展；顶边固定。
        // 用窗口 animator 代理 + NSAnimationContext 做插值（不经过逐帧重排，避免卡顿）。
        if (current.width - target.width).abs() >= 0.5 {
            let mut frame = w.frame();
            frame.size.width = target.width;
            use objc2_app_kit::NSAnimationContext;
            use objc2_quartz_core::CAMediaTimingFunction;
            NSAnimationContext::beginGrouping();
            let ctx = NSAnimationContext::currentContext();
            ctx.setDuration(0.30);
            ctx.setTimingFunction(Some(&CAMediaTimingFunction::functionWithName(&NSString::from_str("easeInEaseOut"))));
            let animator: Retained<objc2::runtime::AnyObject> = unsafe { msg_send![&*w, animator] };
            let _: () = unsafe { msg_send![&*animator, setFrame: frame, display: true] };
            NSAnimationContext::endGrouping();
        }
    }

    /// 同步顶部栏：居中标题 + 分页标签选中态（整块圆角背景、文字变蓝）
    fn sync_tab_bar(&self) {
        let idx = self.state().selected.get();
        let lang = self.state().lang;
        if let Some(title) = self.state().tab_title.borrow().as_ref() {
            title.setStringValue(&NSString::from_str(tr(lang, TAB_KEYS[idx])));
        }
        for (i, cell) in self.state().tab_cells.borrow().iter().enumerate() {
            let on = i == idx;
            cell.bg.setHidden(!on);
            let color = if on { NSColor::systemBlueColor() } else { NSColor::labelColor() };
            cell.label.setTextColor(Some(&color));
        }
    }

    /// 把所有控件的显示状态同步为当前配置
    fn sync_values(&self) {
        let st = self.state();
        let controls = st.controls.borrow();
        let Some(c) = controls.as_ref() else { return };
        let cfg = &st.cfg;
        let g = &cfg.general;

        let on = |b: bool| if b { NSControlStateValueOn } else { NSControlStateValueOff };
        // General：[登录, 启动打开, 菜单栏, 工具提示, 高亮框, 自动更新, 检查更新]
        if c.general.len() >= 7 {
            c.general[0].setState(on((st.cbs.login_enabled)()));
            c.general[1].setState(on(g.show_preferences_on_launch));
            c.general[2].setState(on(g.show_in_menu_bar));
            c.general[3].setState(on(g.show_tooltips));
            c.general[4].setState(on(g.show_action_overlay));
            c.general[5].setState(on(g.check_updates));
        }
        c.popup_lang.selectItemAtIndex(match Lang::parse(&g.language) {
            Lang::English => 1,
            Lang::Chinese => 2,
            _ => 0,
        });

        // Shortcuts
        c.chk_enable.setState(on(cfg.shortcuts.enabled));
        c.chk_prop.setState(on(cfg.behavior.resize_proportionally));
        for (i, row) in ROWS.iter().enumerate() {
            if let Some(b) = c.icon_btns.get(i) {
                b.setState(on(!cfg.shortcuts.hidden.iter().any(|h| h == row.id)));
            }
            if let Some(r) = c.recorders.get(i) {
                r.set_value(&(row.get)(cfg));
            }
        }
        c.chk_resize.setState(on(g.center_resize_mode != CenterResizeMode::Keep));
        for (i, r) in c.radios.iter().enumerate() {
            r.setState(on(matches!(
                (g.center_resize_mode, i),
                (CenterResizeMode::Absolute, 0) | (CenterResizeMode::Relative, 1)
            )));
        }
        let center = [
            fmt(g.center_width),
            fmt(g.center_height),
            format!("{}%", fmt(g.center_width_ratio * 100.0)),
            format!("{}%", fmt(g.center_height_ratio * 100.0)),
        ];
        for (f, v) in c.center_fields.iter().zip(center) {
            f.setStringValue(&NSString::from_str(&v));
        }

        // Margins
        let m = &cfg.margins;
        for (f, v) in c.margin_fields.iter().zip([m.screen_top, m.screen_bottom, m.screen_left, m.screen_right, m.window_gap]) {
            f.setStringValue(&NSString::from_str(&fmt(v)));
        }
        c.margin_enabled[0].setState(on(m.screen_enabled));
        c.margin_enabled[1].setState(on(m.partition_enabled));

        // Partitions
        let p = &cfg.partitions;
        let parts = [p.split_vertical, p.split_horizontal, p.quarter_vertical, p.quarter_horizontal];
        for (s, v) in c.sliders.iter().zip(parts) {
            s.setDoubleValue(v);
        }
        for (f, v) in c.part_fields.iter().zip(parts) {
            f.setStringValue(&NSString::from_str(&format!("{}%", fmt(v))));
        }

        // Advanced
        let b = &cfg.behavior;
        for (chk, v) in c.adv.iter().zip([b.center_if_not_fully_resized, b.keep_in_bounds, b.account_for_drawers]) {
            chk.setState(on(v));
        }

        self.sync_dynamic();
    }

    /// 只刷新"随配置联动"的状态：输入框可用性、恢复默认按钮、分区指示线
    fn sync_dynamic(&self) {
        let st = self.state();
        let controls = st.controls.borrow();
        let Some(c) = controls.as_ref() else { return };

        // Restore Defaults：仅当有任意快捷键配置偏离默认值时可用
        let defaults = crate::config::Config::default();
        let dirty = st.cfg.shortcuts != defaults.shortcuts;
        c.btn_restore.setEnabled(dirty);

        // Center 尺寸输入框：仅在对应模式下可编辑
        let (abs, rel) = match st.cfg.general.center_resize_mode {
            CenterResizeMode::Keep => (false, false),
            CenterResizeMode::Absolute => (true, false),
            CenterResizeMode::Relative => (false, true),
        };
        for (i, f) in c.center_fields.iter().enumerate() {
            f.setEnabled(if i < 2 { abs } else { rel });
        }

        // 边距输入框：仅在 Enabled 时可编辑
        let m = &st.cfg.margins;
        for (i, f) in c.margin_fields.iter().enumerate() {
            f.setEnabled(if i < 4 { m.screen_enabled } else { m.partition_enabled });
        }

        // Partitions：数值框 + 指示线跟随滑块
        let parts = parts_of(&st.cfg);
        for (f, v) in c.part_fields.iter().zip(parts) {
            f.setStringValue(&NSString::from_str(&format!("{}%", fmt(v))));
        }
        let split = &st.cfg.partitions;
        c.split_lines[0].setFrame(line_v(0.0, split.split_vertical));
        c.split_lines[1].setFrame(line_h(0.0, split.split_horizontal));
        c.quarter_lines[0].setFrame(line_v(291.0, split.quarter_vertical));
        c.quarter_lines[1].setFrame(line_h(291.0, split.quarter_horizontal));
    }
}

fn parts_of(cfg: &Config) -> [f64; 4] {
    let p = &cfg.partitions;
    [p.split_vertical, p.split_horizontal, p.quarter_vertical, p.quarter_horizontal]
}

/// Partitions 页图片区域：左侧 (109, 42, 156, 97)，右侧整体右移 291pt
const PART_PIC: (f64, f64, f64, f64) = (109.0, 42.0, 156.0, 97.0);
/// Partitions 页高度，取自 `PAGE_SIZES[3]`（曾写死 230，与页面实际高度 258 不符导致红线整体偏移）
fn part_page_h() -> f64 {
    PAGE_SIZES[3].1
}

/// 竖向分界线（跟随左右比例）
fn line_v(dx: f64, v: f64) -> NSRect {
    let page_h = part_page_h();
    let x = PART_PIC.0 + dx + PART_PIC.2 * v / 100.0 - 1.0;
    NSRect::new(NSPoint::new(x, page_h - PART_PIC.1 - PART_PIC.3), NSSize::new(2.0, PART_PIC.3))
}

/// 横向分界线（跟随上下比例）
fn line_h(dx: f64, v: f64) -> NSRect {
    let page_h = part_page_h();
    let y = page_h - PART_PIC.1 - PART_PIC.3 * v / 100.0 - 1.0;
    NSRect::new(NSPoint::new(PART_PIC.0 + dx, y), NSSize::new(PART_PIC.2, 2.0))
}

fn fmt(v: f64) -> String {
    if (v - v.round()).abs() < 1e-9 { format!("{}", v.round() as i64) } else { format!("{v:.1}") }
}

// =====================================================================
// 窗口句柄（由 main.rs 持有）
// =====================================================================

pub struct PrefsHandle {
    controller: Retained<PrefsController>,
    state: Box<PrefsState>,
}

impl PrefsHandle {
    pub fn new(mtm: MainThreadMarker) -> Self {
        let state = Box::new(PrefsState {
            cfg: Config::default(),
            lang: Lang::English,
            tooltips_applied: Config::default().general.show_tooltips,
            cbs: Callbacks {
                on_change: Box::new(|_| {}),
                on_quit: Box::new(|| {}),
                on_about: Box::new(|| {}),
                on_check_updates: Box::new(|| {}),
                toggle_login: Box::new(|_| {}),
                login_enabled: Box::new(|| false),
                suspend_shortcuts: Box::new(|_| {}),
            },
            window: RefCell::new(None),
            selected: Cell::new(0),
            pages: RefCell::new(Vec::new()),
            controls: RefCell::new(None),
            tab_cells: RefCell::new(Vec::new()),
            tab_title: RefCell::new(None),
        });
        let ptr = Box::into_raw(state);
        let controller: Retained<PrefsController> = unsafe {
            let this = PrefsController::alloc(mtm).set_ivars(Ivars { state: ptr });
            msg_send![super(this), init]
        };
        // 把 Box 收回来由 PrefsHandle 持有（指针不变）
        let state = unsafe { Box::from_raw(ptr) };
        Self { controller, state }
    }

    /// 显示（或前置）偏好设置窗口
    pub fn show(&mut self, mtm: MainThreadMarker, cfg: &Config, cbs: Callbacks) {
        let lang = Lang::parse(&cfg.general.language).resolve();
        self.state.cfg = cfg.clone();
        self.state.cbs = cbs;
        let rebuild = self.state.lang != lang
            || self.state.tooltips_applied != cfg.general.show_tooltips;
        self.state.lang = lang;
        // 每次打开都从「通用」页开始，不记住上次关闭时的分页
        self.state.selected.set(0);

        let existing = self.state.window.borrow().as_ref().cloned();
        if let Some(w) = existing {
            self.controller.select_tab(0);
            w.makeKeyAndOrderFront(None);
            if rebuild {
                self.rebuild_pages(mtm);
            } else {
                self.controller.sync_values();
            }
            // 偶发打不开的两个根因：
            // 1) 窗口上次关闭时停在别的 Space，makeKeyAndOrderFront 在原 Space 显示 → 看不到；
            //    MoveToActiveSpace 让窗口显示时自动移到当前 Space。
            //    注意：不能与 CanJoinAllSpaces 同时设置——NSWindow 会断言
            //    "window behavior cannot be both ..." 并抛异常闪退（曾经的崩溃根因）。
            // 2) Accessory 应用 activate() 偶发无效，窗口被压在其他应用后面。
            w.setCollectionBehavior(objc2_app_kit::NSWindowCollectionBehavior::MoveToActiveSpace);
            activate_app(mtm);
            w.orderFrontRegardless();
            w.makeKeyAndOrderFront(None);
            return;
        }

        Self::install_main_menu(mtm, lang, &*self.controller);

        // 创建窗口：FullSizeContentView 让 contentView 覆盖整个窗口，顶部栏完全自绘，
        // 这样标题能居中、分页标签靠左、选中项整块圆角高亮，不受系统工具栏样式影响。
        let (cw, ch) = PAGE_SIZES[0];
        let window: Retained<NSWindow> = unsafe {
            let cls = <PrefsWindow as objc2::ClassType>::class();
            let allocated: *mut objc2::runtime::AnyObject = msg_send![cls, alloc];
            let created: *mut NSWindow = msg_send![
                allocated,
                initWithContentRect: NSRect::new(NSPoint::new(0.0, 0.0), NSSize::new(cw, ch + TAB_BAR_H)),
                styleMask: NSWindowStyleMask::Titled
                    | NSWindowStyleMask::Closable
                    | NSWindowStyleMask::Miniaturizable
                    | NSWindowStyleMask::FullSizeContentView,
                backing: NSBackingStoreType::Buffered,
                defer: false
            ];
            Retained::from_raw(created).expect("创建偏好窗口失败")
        };
        window.setTitleVisibility(NSWindowTitleVisibility::Hidden);
        window.setTitlebarAppearsTransparent(true);
        unsafe { window.setReleasedWhenClosed(false) };

        *self.state.window.borrow_mut() = Some(window.clone());
        self.rebuild_pages(mtm);

        // 让窗口显示时自动移到当前 Space（否则在别的 Space 关闭后，下次"打不开"）。
        // 不能与 CanJoinAllSpaces 并用：NSWindow 会断言并抛异常（闪退根因）。
        window.setCollectionBehavior(objc2_app_kit::NSWindowCollectionBehavior::MoveToActiveSpace);
        window.center();
        activate_app(mtm);
        window.makeKeyAndOrderFront(None);
        window.orderFrontRegardless();
    }

    /// 应用主菜单：让偏好窗口支持 ⌘W 关闭、⌘Q 退出，以及输入框里的 ⌘C/⌘V/⌘A。
    /// 应用是 Accessory 模式，只有在偏好窗口激活时这套菜单才生效。
    fn install_main_menu(mtm: MainThreadMarker, lang: Lang, ctrl: &PrefsController) {
        let target: &objc2::runtime::AnyObject = ctrl;
        let item = |title: &str, action: Option<objc2::runtime::Sel>, key: &str, target: Option<&objc2::runtime::AnyObject>| -> Retained<NSMenuItem> {
            // SAFETY: NSMenuItem 构造与 setter 在主线程调用
            let it = NSMenuItem::new(mtm);
            unsafe {
                it.setTitle(&NSString::from_str(title));
                it.setTarget(target);
                it.setAction(action);
                it.setKeyEquivalent(&NSString::from_str(key));
                if !key.is_empty() {
                    it.setKeyEquivalentModifierMask(NSEventModifierFlags::Command);
                }
            }
            it
        };
        let submenu = |items: Vec<Retained<NSMenuItem>>| -> Retained<NSMenu> {
            let m = NSMenu::new(mtm);
            for i in items {
                m.addItem(&i);
            }
            m
        };
        let sep = || NSMenuItem::separatorItem(mtm);
        // 注意：应用主菜单（菜单栏点击应用名弹出的菜单）不加图标——原版 SizeUp 的
        // 参考截图中只有托盘菜单有图标（About/Updates/Contact/Online/Quit），主菜单保持系统默认。
        let about_item = item(tr(lang, "gen.about"), Some(objc2::sel!(aboutClicked:)), "", Some(target));
        let quit_item = item(tr(lang, "gen.quit"), Some(objc2::sel!(quitClicked:)), "q", Some(target));
        let app = submenu(vec![about_item, sep(), quit_item]);
        let edit = submenu(vec![
            item("Undo", Some(objc2::sel!(undo:)), "z", None),
            item("Redo", Some(objc2::sel!(redo:)), "Z", None),
            sep(),
            item("Cut", Some(objc2::sel!(cut:)), "x", None),
            item("Copy", Some(objc2::sel!(copy:)), "c", None),
            item("Paste", Some(objc2::sel!(paste:)), "v", None),
            item("Select All", Some(objc2::sel!(selectAll:)), "a", None),
        ]);
        let window = submenu(vec![
            // target = nil：让响应链处理，偏好窗口和 About 窗口都能用 ⌘W 关闭
            item(tr(lang, "menu.close"), Some(objc2::sel!(performClose:)), "w", None),
        ]);
        let main = NSMenu::new(mtm);
        let bar = |title: &str, sub: &NSMenu| -> Retained<NSMenuItem> {
            let it = NSMenuItem::new(mtm);
            it.setTitle(&NSString::from_str(title));
            it.setSubmenu(Some(sub));
            it
        };
        main.addItem(&bar("SizeUpRust", &app));
        main.addItem(&bar("Edit", &edit));
        main.addItem(&bar("Window", &window));
        NSApplication::sharedApplication(mtm).setMainMenu(Some(&main));
    }

    /// 调试：`toolbar:N` / `popup:N` 模拟点击工具栏分页或语言下拉框
    pub fn debug_ui_action(&self, spec: &str) {
        let Some(mtm) = MainThreadMarker::new() else { return };
        let app = NSApplication::sharedApplication(mtm);
        let (kind, idx) = match spec.split_once(':') {
            Some((k, v)) => (k, v.parse::<isize>().unwrap_or(0)),
            None => return,
        };
        match kind {
            "toolbar" => {
                if idx >= 0 && (idx as usize) < TAB_IDS.len() {
                    self.controller.select_tab(idx as usize);
                    debug_line(&format!("debug toolbar {idx}: selected"));
                }
            }
            "popup" => {
                let controls = self.state.controls.borrow();
                let Some(popup) = controls.as_ref().map(|c| &c.popup_lang) else { return };
                popup.selectItemAtIndex(idx);
                let target = popup.target();
                if let (Some(action), Some(target)) = (popup.action(), target) {
                    let ok = unsafe { app.sendAction_to_from(action, Some(&target), Some(popup)) };
                    debug_line(&format!("debug popup {idx}: action={action:?} sent={ok}"));
                }
            }
            _ => {}
        }
    }

    /// 调试：从主菜单里找到指定菜单项并真正发送 action（验证 ⌘W/⌘Q/关于 的接线）
    pub fn debug_send_menu_action(&self, key: &str) {
        let Some(mtm) = MainThreadMarker::new() else { return };
        let app = NSApplication::sharedApplication(mtm);
        let Some(menu) = app.mainMenu() else { debug_line("debug menu: no main menu"); return };
        for i in 0..menu.numberOfItems() {
            let Some(top) = menu.itemAtIndex(i) else { continue };
            let Some(sub) = top.submenu() else { continue };
            for j in 0..sub.numberOfItems() {
                let Some(item) = sub.itemAtIndex(j) else { continue };
                let shortcut = item.keyEquivalent().to_string();
                let action = item.action();
                let hit = match key {
                    "close" => shortcut == "w",
                    "quit" => shortcut == "q",
                    "about" => action == Some(objc2::sel!(aboutClicked:)),
                    _ => false,
                };
                if hit {
                    if let Some(action) = action {
                        let target = item.target();
                        let ok = unsafe {
                            app.sendAction_to_from(action, target.as_deref(), Some(&*self.controller))
                        };
                        debug_line(&format!("debug menu {key}: action={:?} sent={ok} target={:?}", action, target.is_some()));
                    }
                    return;
                }
            }
        }
        debug_line(&format!("debug menu {key}: item not found"));
    }

    /// 调试：把每个分页渲染成 PNG 写到 `dir/shot-<tab>.png`。
    /// 沙箱里 `screencapture` / ScreenCaptureKit 不可用，进程内 `cacheDisplay` 不需要任何权限。
    pub fn debug_dump_pages(&self, dir: &std::path::Path) {
        let mut info = String::new();
        {
            let labels: Vec<String> = self.state.tab_cells.borrow().iter().map(|c| c.label.stringValue().to_string()).collect();
            info.push_str(&format!("tabs: {:?}\n", labels));
            let title = self.state.tab_title.borrow().as_ref().map(|t| t.stringValue().to_string());
            info.push_str(&format!("title: {:?}\n", title));
        }
        if let Some(w) = self.state.window.borrow().as_ref() {
            let f = w.frame();
            let c = w.contentView().map(|v| v.frame());
            info.push_str(&format!(
                "window={:?} content={:?} contentRect={:?}\n",
                (f.size.width, f.size.height),
                c.map(|r| (r.size.width, r.size.height)),
                { let r = w.contentRectForFrameRect(f); (r.size.width, r.size.height) }
            ));
        }
        for idx in 0..TAB_IDS.len() {
            self.controller.select_tab(idx);
            let page = self.state.pages.borrow()[idx].clone();
            let pf = page.frame();
            info.push_str(&format!("{} page={:?}\n", TAB_IDS[idx], (pf.size.width, pf.size.height)));
            page.layoutSubtreeIfNeeded();
            // 页面本身透明，文字是黑色 → 先垫一层窗口底色，否则 PNG 里看不见
            page.setWantsLayer(true);
            let had_layer = page.layer().is_some();
            let old_bg = page.layer().and_then(|l| l.backgroundColor());
            if let Some(l) = page.layer() {
                let bg = NSColor::colorWithWhite_alpha(236.0 / 255.0, 1.0);
                l.setBackgroundColor(Some(&bg.CGColor()));
            }
            let bounds = page.bounds();
            let Some(rep) = page.bitmapImageRepForCachingDisplayInRect(bounds) else { continue };
            page.cacheDisplayInRect_toBitmapImageRep(bounds, &rep);
            let empty: Retained<NSDictionary<NSString, objc2::runtime::AnyObject>> = NSDictionary::new();
            let data = unsafe { rep.representationUsingType_properties(NSBitmapImageFileType::PNG, &empty) };
            if let (Some(l), Some(c)) = (page.layer(), old_bg) {
                l.setBackgroundColor(Some(&c));
            } else if !had_layer {
                page.setWantsLayer(false);
            }
            if let Some(d) = data {
                let path = dir.join(format!("shot-{}.png", TAB_IDS[idx]));
                let _ = d.writeToFile_atomically(&NSString::from_str(&path.to_string_lossy()), true);
            }
        }
        let _ = std::fs::write(dir.join("shot-info.txt"), info);
        self.controller.select_tab(self.state.selected.get());
    }

    /// 配置变化（来自 main.rs）：语言/工具提示变化时重建页面，否则只同步控件状态
    pub fn refresh(&mut self, cfg: &Config) {
        let tooltips_changed = self.state.tooltips_applied != cfg.general.show_tooltips;
        self.state.cfg = cfg.clone();
        let lang = Lang::parse(&cfg.general.language).resolve();
        let lang_changed = lang != self.state.lang;
        if lang_changed {
            if let Some(mtm) = MainThreadMarker::new() {
                Self::install_main_menu(mtm, lang, &*self.controller);
            }
            self.state.lang = lang;
        }
        if self.state.window.borrow().is_none() {
            return;
        }
        if lang_changed || tooltips_changed {
            let mtm = MainThreadMarker::new().expect("refresh 必须在主线程");
            self.state.lang = lang;
            self.rebuild_pages(mtm);
        } else {
            self.controller.sync_values();
        }
    }

    /// 启动时安装应用主菜单（使 About 等窗口在未打开偏好设置前也支持 ⌘W / ⌘Q）
    pub fn install_menu(&self, mtm: MainThreadMarker, lang: Lang) {
        Self::install_main_menu(mtm, lang, &*self.controller);
    }

    /// 重新构建全部分页（首次显示 / 切换语言时）
    fn rebuild_pages(&mut self, mtm: MainThreadMarker) {
        let cfg = self.state.cfg.clone();
        let lang = self.state.lang;
        let ctrl = &*self.controller;
        let (pages, controls) = build_pages(mtm, ctrl, &cfg, lang);

        let existing = self.state.window.borrow().as_ref().cloned();
        let Some(window) = existing else { return };
        let content = window.contentView().expect("contentView");
        for v in content.subviews().to_vec() {
            v.removeFromSuperview();
        }
        let selected = self.state.selected.get();
        let (cw, ch) = PAGE_SIZES[selected];
        for p in &pages {
            p.setFrame(NSRect::new(NSPoint::new(0.0, 0.0), NSSize::new(cw, ch)));
            p.setAutoresizingMask(NSAutoresizingMaskOptions::ViewWidthSizable | NSAutoresizingMaskOptions::ViewHeightSizable);
            content.addSubview(p);
        }
        // 顶部自绘栏（标题居中 + 分页标签靠左）
        let content_size = content.frame().size;
        let (bar, title, cells) = build_tab_bar(mtm, ctrl, content_size.width, content_size.height, lang, selected);
        content.addSubview(&bar);
        *self.state.tab_title.borrow_mut() = Some(title);
        *self.state.tab_cells.borrow_mut() = cells;
        *self.state.pages.borrow_mut() = pages;
        *self.state.controls.borrow_mut() = Some(controls);
        self.state.tooltips_applied = cfg.general.show_tooltips;
        self.controller.sync_values();
        self.controller.select_tab(selected);
    }
}

// =====================================================================
// 通用控件
// =====================================================================

fn debug_line(line: &str) {
    use std::io::Write;
    if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open("/tmp/sizeup-prefs-debug.log") {
        let _ = writeln!(f, "{line}");
    }
}

fn png_image(png: &[u8], size: f64) -> Retained<NSImage> {
    let image = NSImage::initWithData(NSImage::alloc(), &NSData::with_bytes(png)).expect("内嵌 PNG 解码失败");
    image.setSize(NSSize::new(size, size));
    image
}

/// 自绘顶部栏：窗口标题居中（与红绿灯同一行），5 个分页标签靠左排列；
/// 选中项是一整块圆角浅灰背景 + 蓝色文字（复刻原版 SizeUp 偏好窗口工具栏）。
fn build_tab_bar(
    mtm: MainThreadMarker,
    ctrl: &PrefsController,
    width: f64,
    content_height: f64,
    lang: Lang,
    selected: usize,
) -> (Retained<NSView>, Retained<NSTextField>, Vec<TabCell>) {
    let bar = NSView::initWithFrame(
        NSView::alloc(mtm),
        NSRect::new(
            NSPoint::new(0.0, content_height - TAB_BAR_H),
            NSSize::new(width, TAB_BAR_H),
        ),
    );
    // 贴在窗口顶部、宽度随窗口变化
    bar.setAutoresizingMask(NSAutoresizingMaskOptions::ViewWidthSizable | NSAutoresizingMaskOptions::ViewMinYMargin);

    // 居中标题
    let title = NSTextField::labelWithString(&NSString::from_str(tr(lang, TAB_KEYS[selected])), mtm);
    title.setFont(Some(&NSFont::boldSystemFontOfSize(15.0)));
    title.setAlignment(NSTextAlignment::Center);
    title.setBezeled(false);
    title.setDrawsBackground(false);
    title.setTextColor(Some(&NSColor::labelColor()));
    title.setFrame(NSRect::new(NSPoint::new(0.0, TAB_BAR_H - 26.0), NSSize::new(width, 20.0)));
    title.setAutoresizingMask(NSAutoresizingMaskOptions::ViewWidthSizable | NSAutoresizingMaskOptions::ViewMinYMargin);
    bar.addSubview(&title);

    // 底部分隔线
    let sep = NSView::initWithFrame(
        NSView::alloc(mtm),
        NSRect::new(NSPoint::new(0.0, 0.0), NSSize::new(width, 1.0)),
    );
    sep.setWantsLayer(true);
    if let Some(layer) = sep.layer() {
        layer.setBackgroundColor(Some(&NSColor::colorWithWhite_alpha(0.0, 0.12).CGColor()));
    }
    sep.setAutoresizingMask(NSAutoresizingMaskOptions::ViewWidthSizable);
    bar.addSubview(&sep);

    // 分页标签行：从左侧开始排，宽度固定，窗口变宽也不会往中间飘
    let margin = 8.0;
    let cell_w = ((width - margin * 2.0) / TAB_IDS.len() as f64).min(76.0);
    let target: &objc2::runtime::AnyObject = ctrl;
    let mut cells = Vec::new();
    for i in 0..TAB_IDS.len() {
        let x = margin + cell_w * i as f64;

        // 选中背景（整块圆角矩形，同时包住图标和文字）
        let bg = NSView::initWithFrame(
            NSView::alloc(mtm),
            NSRect::new(NSPoint::new(x + 2.0, 2.0), NSSize::new(cell_w - 4.0, 48.0)),
        );
        bg.setWantsLayer(true);
        if let Some(layer) = bg.layer() {
            layer.setCornerRadius(7.0);
            layer.setBackgroundColor(Some(&NSColor::colorWithWhite_alpha(0.5, 0.16).CGColor()));
        }
        bg.setHidden(i != selected);
        bar.addSubview(&bg);

        // 分页图标
        let iv = NSImageView::new(mtm);
        iv.setImage(Some(&png_image(TAB_ICONS[i], 32.0)));
        iv.setImageScaling(NSImageScaling::ScaleProportionallyUpOrDown);
        iv.setFrame(NSRect::new(
            NSPoint::new(x + (cell_w - 32.0) / 2.0, 17.0),
            NSSize::new(32.0, 32.0),
        ));
        bar.addSubview(&iv);

        // 分页文字
        let label = NSTextField::labelWithString(&NSString::from_str(tr(lang, TAB_KEYS[i])), mtm);
        label.setFont(Some(&NSFont::systemFontOfSize(11.0)));
        label.setAlignment(NSTextAlignment::Center);
        label.setBezeled(false);
        label.setDrawsBackground(false);
        let label_color = if i == selected {
            NSColor::systemBlueColor()
        } else {
            NSColor::labelColor()
        };
        label.setTextColor(Some(&label_color));
        label.setFrame(NSRect::new(NSPoint::new(x, 2.0), NSSize::new(cell_w, 14.0)));
        bar.addSubview(&label);

        // 透明点击层
        let btn = first_mouse_button(mtm);
        btn.setTitle(&NSString::from_str(""));
        btn.setBordered(false);
        btn.setTransparent(true);
        btn.setButtonType(NSButtonType::MomentaryPushIn);
        btn.setFocusRingType(NSFocusRingType::None);
        wire(&btn, objc2::sel!(tabClicked:), i as isize, target, "");
        btn.setFrame(NSRect::new(NSPoint::new(x, 1.0), NSSize::new(cell_w, 49.0)));
        bar.addSubview(&btn);

        cells.push(TabCell { bg, label });
    }
    (bar, title, cells)
}

/// 以"距页面顶部的距离"计算矩形（页面高度为 H，坐标原点在左下角）
fn page_rect(x: f64, top: f64, w: f64, h: f64, page_h: f64) -> NSRect {
    NSRect::new(NSPoint::new(x, page_h - top - h), NSSize::new(w, h))
}

fn place(parent: &NSView, view: &NSView, frame: NSRect) {
    view.setFrame(frame);
    parent.addSubview(view);
}

fn plain_label(mtm: MainThreadMarker, text: &str, size: f64, bold: bool) -> Retained<NSTextField> {
    let l = NSTextField::labelWithString(&NSString::from_str(text), mtm);
    let font = if bold { NSFont::boldSystemFontOfSize(size) } else { NSFont::systemFontOfSize(size) };
    l.setFont(Some(&font));
    l
}

/// 原版的灰色圆角分组框（填充 #E5E5E5，边线 #DADADA，圆角 5）
fn group_box(mtm: MainThreadMarker, frame: NSRect) -> Retained<NSBox> {
    let b = NSBox::new(mtm);
    b.setFrame(frame);
    b.setBoxType(NSBoxType::Primary);
    b.setTitlePosition(NSTitlePosition::NoTitle);
    b.setTitle(&NSString::from_str(""));
    b.setBorderType(NSBorderType::LineBorder);
    b.setBorderWidth(1.0);
    b.setCornerRadius(5.0);
    b.setBorderColor(&NSColor::colorWithWhite_alpha(218.0 / 255.0, 1.0));
    b.setFillColor(&NSColor::colorWithWhite_alpha(229.0 / 255.0, 1.0));
    b.setContentViewMargins(NSSize::new(0.0, 0.0));
    b
}

fn wire(control: &NSControl, action: objc2::runtime::Sel, tag: isize, target: &objc2::runtime::AnyObject, tooltip: &str) {
    unsafe { control.setTarget(Some(target)) };
    unsafe { control.setAction(Some(action)) };
    control.setTag(tag);
    if !tooltip.is_empty() {
        control.setToolTip(Some(&NSString::from_str(tooltip)));
    }
}

fn checkbox(
    mtm: MainThreadMarker,
    title: &str,
    action: objc2::runtime::Sel,
    tag: isize,
    target: &objc2::runtime::AnyObject,
    tooltip: &str,
) -> Retained<NSButton> {
    let b = first_mouse_button(mtm);
    b.setButtonType(NSButtonType::Switch);
    b.setTitle(&NSString::from_str(title));
    wire(&b, action, tag, target, tooltip);
    b
}

fn radio(
    mtm: MainThreadMarker,
    title: &str,
    tag: isize,
    target: &objc2::runtime::AnyObject,
    tooltip: &str,
) -> Retained<NSButton> {
    let b = first_mouse_button(mtm);
    b.setButtonType(NSButtonType::Radio);
    b.setTitle(&NSString::from_str(title));
    wire(&b, objc2::sel!(resizeMode:), tag, target, tooltip);
    b
}

/// 经典推拉按钮（About / Quit / Restore / Reset）
fn push_button(
    mtm: MainThreadMarker,
    title: &str,
    action: objc2::runtime::Sel,
    tag: isize,
    target: &objc2::runtime::AnyObject,
    enabled: bool,
    tooltip: &str,
) -> Retained<NSButton> {
    let b = first_mouse_button(mtm);
    b.setTitle(&NSString::from_str(title));
    b.setButtonType(NSButtonType::MomentaryPushIn);
    b.setBezelStyle(NSBezelStyle::Rounded);
    wire(&b, action, tag, target, tooltip);
    b.setEnabled(enabled);
    b
}

/// 白底方框数字输入框（回车 / 失焦时触发 `numberChanged:`）
fn number_field(
    mtm: MainThreadMarker,
    page: &NSView,
    frame: NSRect,
    text: &str,
    tag: isize,
    target: &objc2::runtime::AnyObject,
) -> Retained<NSTextField> {
    let f = NSTextField::new(mtm);
    f.setEditable(true);
    f.setSelectable(true);
    f.setBezeled(true);
    f.setDrawsBackground(true);
    f.setBackgroundColor(Some(&NSColor::whiteColor()));
    f.setAlignment(NSTextAlignment::Center);
    f.setFont(Some(&NSFont::systemFontOfSize(11.0)));
    f.setStringValue(&NSString::from_str(text));
    wire(&f, objc2::sel!(numberChanged:), tag, target, "");
    if let Some(cell) = f.cell() {
        cell.setSendsActionOnEndEditing(true);
    }
    place(page, &f, frame);
    f
}

fn picture(mtm: MainThreadMarker, page: &NSView, frame: NSRect) -> Retained<NSImageView> {
    let iv = NSImageView::new(mtm);
    // 图片必须按控件框大小绘制（原版约 154×94pt），否则 NSImage 的默认 100×100pt
    // 会让 312×194 的桌面图被压成近似正方形，明显偏小。
    let image = NSImage::initWithData(NSImage::alloc(), &NSData::with_bytes(include_bytes!("../assets/margins/desktop.png")))
        .expect("桌面示意图解码失败");
    image.setSize(NSSize::new(frame.size.width, frame.size.height));
    iv.setImage(Some(&image));
    iv.setImageScaling(NSImageScaling::ScaleAxesIndependently);
    place(page, &iv, frame);
    iv
}

/// 红色指示线（CALayer）
fn red_line(page: &NSView, frame: NSRect) -> Retained<CALayer> {
    if !page.wantsLayer() {
        page.setWantsLayer(true);
    }
    let layer = CALayer::new();
    layer.setBackgroundColor(Some(&NSColor::systemRedColor().CGColor()));
    layer.setFrame(frame);
    if let Some(parent) = page.layer() {
        parent.addSublayer(&layer);
    }
    layer
}

fn line_frame(x: f64, top: f64, w: f64, h: f64, page_h: f64) -> NSRect {
    let r = page_rect(x, top, w, h, page_h);
    NSRect::new(r.origin, r.size)
}

/// 纯色背景块（底部工具条的浅色底、分隔线）
fn tinted_view(mtm: MainThreadMarker, page: &NSView, frame: NSRect, white: f64) -> Retained<NSView> {
    let v = NSView::new(mtm);
    v.setWantsLayer(true);
    if let Some(layer) = v.layer() {
        layer.setBackgroundColor(Some(&NSColor::colorWithWhite_alpha(white, 1.0).CGColor()));
    }
    place(page, &v, frame);
    v
}

fn tooltip_for(lang: Lang, cfg: &Config, key: &'static str) -> String {
    if cfg.general.show_tooltips { tr(lang, key).to_string() } else { String::new() }
}

// =====================================================================
// 各分页（坐标按原版截图逐项换算）
// =====================================================================

fn build_pages(mtm: MainThreadMarker, ctrl: &PrefsController, cfg: &Config, lang: Lang) -> (Vec<Retained<NSView>>, Controls) {
    let target: &objc2::runtime::AnyObject = ctrl;
    let tt = |key: &'static str| tooltip_for(lang, cfg, key);

    // ---------------- General ----------------
    let (gw, gh) = PAGE_SIZES[0];
    let page = NSView::new(mtm);
    let r = |x: f64, top: f64, w: f64, h: f64| page_rect(x, top, w, h, gh);
    let g = &cfg.general;
    let mut general = Vec::new();
    let check = |title: &str, action: objc2::runtime::Sel, tag: isize, on: bool, key: &'static str, out: &mut Vec<Retained<NSButton>>| {
        let c = checkbox(mtm, title, action, tag, target, &tt(key));
        c.setState(if on { NSControlStateValueOn } else { NSControlStateValueOff });
        out.push(c);
    };
    place(&page, &plain_label(mtm, tr(lang, "gen.application"), 12.0, true), r(28.0, 10.0, 300.0, 17.0));
    place(&page, &group_box(mtm, r(21.0, 28.0, 335.0, 52.0)), r(21.0, 28.0, 335.0, 52.0));
    check(tr(lang, "gen.start_login"), objc2::sel!(loginClicked:), 0, false, "gen.tt_start_login", &mut general);
    place(&page, &general[0], r(76.0, 35.0, 280.0, 18.0));
    check(tr(lang, "gen.show_prefs"), objc2::sel!(generalToggled:), T_PREFS_LAUNCH, g.show_preferences_on_launch, "gen.tt_show_prefs", &mut general);
    place(&page, &general[1], r(76.0, 55.0, 280.0, 18.0));

    place(&page, &plain_label(mtm, tr(lang, "gen.appearance"), 12.0, true), r(28.0, 88.0, 300.0, 17.0));
    place(&page, &group_box(mtm, r(21.0, 106.0, 335.0, 74.0)), r(21.0, 106.0, 335.0, 74.0));
    check(tr(lang, "gen.menu_bar"), objc2::sel!(generalToggled:), T_MENU_BAR, g.show_in_menu_bar, "gen.tt_menu_bar", &mut general);
    place(&page, &general[2], r(76.0, 114.0, 280.0, 18.0));
    check(tr(lang, "gen.tooltips"), objc2::sel!(generalToggled:), T_TOOLTIPS, g.show_tooltips, "gen.tt_tooltips", &mut general);
    place(&page, &general[3], r(76.0, 134.0, 280.0, 18.0));
    check(tr(lang, "gen.overlay"), objc2::sel!(generalToggled:), T_OVERLAY, g.show_action_overlay, "gen.tt_overlay", &mut general);
    place(&page, &general[4], r(76.0, 154.0, 280.0, 18.0));

    place(&page, &plain_label(mtm, tr(lang, "gen.updates"), 12.0, true), r(28.0, 191.0, 300.0, 17.0));
    place(&page, &group_box(mtm, r(21.0, 206.0, 335.0, 57.0)), r(21.0, 206.0, 335.0, 57.0));
    check(tr(lang, "gen.auto_update"), objc2::sel!(generalToggled:), T_UPDATES, g.check_updates, "gen.tt_auto_update", &mut general);
    place(&page, &general[5], r(76.0, 214.0, 280.0, 18.0));
    let check_now = first_mouse_button(mtm);
    check_now.setTitle(&NSString::from_str(tr(lang, "gen.check_now")));
    check_now.setButtonType(NSButtonType::MomentaryPushIn);
    check_now.setBezelStyle(NSBezelStyle::Push);
    wire(&check_now, objc2::sel!(checkUpdates:), 0, target, &tt("gen.tt_check_now"));
    place(&page, &check_now, r(121.0, 238.0, 136.0, 20.0));
    general.push(check_now);

    // 底部工具条：About | 语言 | Quit
    tinted_view(mtm, &page, r(0.0, 284.0, gw, 1.0), 208.0 / 255.0);
    tinted_view(mtm, &page, r(0.0, 285.0, gw, gh - 285.0), 246.0 / 255.0);
    let about = push_button(mtm, tr(lang, "gen.about_short"), objc2::sel!(aboutClicked:), 0, target, true, "");
    place(&page, &about, r(22.0, 291.0, 92.0, 20.0));
    let quit = push_button(mtm, tr(lang, "gen.quit_short"), objc2::sel!(quitClicked:), 0, target, true, "");
    place(&page, &quit, r(259.0, 291.0, 96.0, 20.0));
    let popup_lang = NSPopUpButton::new(mtm);
    let lang_titles: Vec<Retained<NSString>> = [Lang::System, Lang::English, Lang::Chinese]
        .iter()
        .map(|l| NSString::from_str(l.display_name()))
        .collect();
    let lang_refs: Vec<&NSString> = lang_titles.iter().map(|s| &**s).collect();
    popup_lang.addItemsWithTitles(&NSArray::from_slice(&lang_refs));
    popup_lang.setControlSize(NSControlSize::Small);
    popup_lang.setBezelStyle(NSBezelStyle::Rounded);
    wire(&popup_lang, objc2::sel!(langChanged:), 0, target, &tt("gen.language"));
    popup_lang.setToolTip(Some(&NSString::from_str(tr(lang, "gen.language"))));
    place(&page, &popup_lang, r(126.0, 291.0, 125.0, 20.0));
    let general_page = page;

    // ---------------- Shortcuts ----------------
    let (sw, sh) = PAGE_SIZES[1];
    let page = NSView::new(mtm);
    let r = |x: f64, top: f64, w: f64, h: f64| page_rect(x, top, w, h, sh);
    place(&page, &plain_label(mtm, tr(lang, "sc.intro"), 13.0, false), r(19.0, 17.0, 780.0, 17.0));

    let mut icon_btns: Vec<Option<Retained<NSButton>>> = vec![None; ROWS.len()];
    let mut recorders: Vec<Option<Retained<HotkeyRecorder>>> = vec![None; ROWS.len()];
    let mut recorder_states: Vec<Box<RecorderState>> = Vec::new();
    // 一行：图标开关 + 名称 + 录制器
    let mut add_row = |col_x: f64, top: f64, id: &str, field_w: f64| {
        let idx = row_index(id).unwrap_or(0);
        let row = &ROWS[idx];
        let visible = !cfg.shortcuts.hidden.iter().any(|h| h == id);
        let b = NSButton::new(mtm);
        b.setButtonType(NSButtonType::PushOnPushOff);
        b.setImage(Some(&png_image(row.icon, 16.0)));
        b.setAlternateImage(Some(&png_image(row.dim, 16.0)));
        b.setImagePosition(NSCellImagePosition::ImageOnly);
        b.setImageScaling(NSImageScaling::ScaleNone);
        b.setBordered(false);
        wire(&b, objc2::sel!(iconToggled:), idx as isize, target, &tt("sc.tt_visible"));
        b.setState(if visible { NSControlStateValueOn } else { NSControlStateValueOff });
        place(&page, &b, r(col_x + 13.0, top + 3.0, 16.0, 16.0));
        icon_btns[idx] = Some(b);
        place(&page, &plain_label(mtm, tr(lang, row.key), 13.0, false), r(col_x + 34.0, top + 2.0, 190.0, 18.0));
        let frame = r(col_x + 386.0 - field_w, top, field_w, 22.0);
        let rec: Option<Retained<HotkeyRecorder>> = unsafe { msg_send![HotkeyRecorder::alloc(mtm), initWithFrame: frame] };
        let rec = rec.expect("创建录制控件失败");
        let _: () = unsafe { msg_send![&rec, configureWithTarget: ctrl, tag: idx as isize] };
        recorder_states.push(rec.take_state_box());
        rec.setToolTip(Some(&NSString::from_str(if cfg.general.show_tooltips { tr(lang, "sc.tt_recorder") } else { "" })));
        place(&page, &rec, frame);
        recorders[idx] = Some(rec);
    };
    let header = |page: &NSView, x: f64, top: f64, key: &'static str| {
        place(page, &plain_label(mtm, tr(lang, key), 12.0, true), r(x, top, 300.0, 17.0));
    };

    header(&page, 28.0, 40.0, "sc.split");
    header(&page, 422.0, 40.0, "sc.spaces");
    place(&page, &group_box(mtm, r(21.0, 61.0, 379.0, 113.0)), r(21.0, 61.0, 379.0, 113.0));
    place(&page, &group_box(mtm, r(415.0, 61.0, 379.0, 113.0)), r(415.0, 61.0, 379.0, 113.0));
    for (i, id) in ["left", "right", "up", "down"].iter().enumerate() {
        add_row(21.0, 64.0 + 25.0 * i as f64, id, 146.0);
    }
    for (i, id) in ["space_prev", "space_next", "space_above", "space_below"].iter().enumerate() {
        add_row(415.0, 64.0 + 25.0 * i as f64, id, 146.0);
    }

    header(&page, 28.0, 180.0, "sc.quarter");
    header(&page, 422.0, 180.0, "sc.snapback_group");
    place(&page, &group_box(mtm, r(21.0, 202.0, 379.0, 113.0)), r(21.0, 202.0, 379.0, 113.0));
    place(&page, &group_box(mtm, r(415.0, 200.0, 379.0, 58.0)), r(415.0, 200.0, 379.0, 58.0));
    for (i, id) in ["upper_left", "upper_right", "lower_left", "lower_right"].iter().enumerate() {
        add_row(21.0, 205.0 + 25.0 * i as f64, id, 146.0);
    }
    add_row(415.0, 217.0, "snap_back", 146.0);

    header(&page, 28.0, 322.0, "sc.monitor");
    header(&page, 422.0, 269.0, "sc.other");
    place(&page, &group_box(mtm, r(415.0, 293.0, 379.0, 134.0)), r(415.0, 293.0, 379.0, 134.0));
    add_row(415.0, 296.0, "full_screen", 146.0);
    add_row(415.0, 326.0, "center", 146.0);
    let chk_resize = checkbox(mtm, tr(lang, "sc.resize_to"), objc2::sel!(resizeEnabled:), 0, target, "");
    place(&page, &chk_resize, r(452.0, 348.0, 150.0, 18.0));
    let radios = [
        radio(mtm, tr(lang, "sc.absolute"), 0, target, ""),
        radio(mtm, tr(lang, "sc.relative"), 1, target, ""),
    ];
    place(&page, &radios[0], r(452.0, 373.0, 150.0, 18.0));
    place(&page, &radios[1], r(452.0, 398.0, 200.0, 18.0));
    let mut center_fields = Vec::new();
    for (i, (tag, x, top)) in [
        (T_CENTER_WIDTH, 640.0, 373.0),
        (T_CENTER_HEIGHT, 718.0, 373.0),
        (T_CENTER_W_RATIO, 640.0, 398.0),
        (T_CENTER_H_RATIO, 718.0, 398.0),
    ]
    .into_iter()
    .enumerate()
    {
        let f = number_field(mtm, &page, r(x, top, 53.0, 22.0), "", tag, target);
        place(&page, &plain_label(mtm, tr(lang, if i % 2 == 0 { "sc.w" } else { "sc.h" }), 12.0, false), r(x + 55.0, top + 2.0, 14.0, 18.0));
        center_fields.push(f);
    }

    place(&page, &group_box(mtm, r(21.0, 346.0, 379.0, 81.0)), r(21.0, 346.0, 379.0, 81.0));
    add_row(21.0, 347.0, "prev_monitor", 139.0);
    add_row(21.0, 372.0, "next_monitor", 139.0);
    let chk_prop = checkbox(mtm, tr(lang, "sc.proportional"), objc2::sel!(proportionalToggled:), 0, target, &tt("sc.tt_proportional"));
    place(&page, &chk_prop, r(71.0, 400.0, 300.0, 18.0));

    // 底部工具条：Enable Shortcuts | 修饰键图例 | Restore Defaults
    tinted_view(mtm, &page, r(0.0, 448.0, sw, 1.0), 208.0 / 255.0);
    tinted_view(mtm, &page, r(0.0, 449.0, sw, sh - 449.0), 246.0 / 255.0);
    let chk_enable = checkbox(mtm, tr(lang, "sc.enable"), objc2::sel!(enableShortcuts:), 0, target, "");
    place(&page, &chk_enable, r(21.0, 454.0, 160.0, 18.0));
    let legend = plain_label(mtm, tr(lang, "sc.legend"), 12.0, false);
    legend.setAlignment(NSTextAlignment::Center);
    place(&page, &legend, r(150.0, 454.0, 515.0, 18.0));
    let btn_restore = push_button(mtm, tr(lang, "sc.restore"), objc2::sel!(restoreDefaults:), 0, target, false, &tt("sc.tt_restore"));
    place(&page, &btn_restore, r(680.0, 453.0, 111.0, 20.0));
    let shortcuts_page = page;

    // ---------------- Margins ----------------
    let (_mw, mh) = PAGE_SIZES[2];
    let page = NSView::new(mtm);
    let r = |x: f64, top: f64, w: f64, h: f64| page_rect(x, top, w, h, mh);
    place(&page, &plain_label(mtm, tr(lang, "mg.edge"), 12.0, true), r(28.0, 13.0, 280.0, 17.0));
    place(&page, &plain_label(mtm, tr(lang, "mg.partition"), 12.0, true), r(319.0, 13.0, 290.0, 17.0));
    place(&page, &group_box(mtm, r(21.0, 28.0, 281.0, 176.0)), r(21.0, 28.0, 281.0, 176.0));
    place(&page, &group_box(mtm, r(312.0, 28.0, 281.0, 176.0)), r(312.0, 28.0, 281.0, 176.0));
    let m = &cfg.margins;
    let f_top = number_field(mtm, &page, r(143.0, 36.0, 37.0, 22.0), &fmt(m.screen_top), T_MARGIN_TOP, target);
    let f_left = number_field(mtm, &page, r(36.0, 104.0, 37.0, 22.0), &fmt(m.screen_left), T_MARGIN_LEFT, target);
    let f_right = number_field(mtm, &page, r(250.0, 104.0, 37.0, 22.0), &fmt(m.screen_right), T_MARGIN_RIGHT, target);
    let f_bottom = number_field(mtm, &page, r(143.0, 171.0, 37.0, 22.0), &fmt(m.screen_bottom), T_MARGIN_BOTTOM, target);
    picture(mtm, &page, r(76.0, 58.5, 157.0, 97.5));
    // 边距示意：红色内框
    red_line(&page, line_frame(76.0, 58.5, 157.0, 2.0, mh));
    red_line(&page, line_frame(76.0, 154.0, 157.0, 2.0, mh));
    red_line(&page, line_frame(76.0, 58.5, 2.0, 97.5, mh));
    red_line(&page, line_frame(231.0, 58.5, 2.0, 97.5, mh));
    let chk_screen = checkbox(mtm, tr(lang, "mg.enabled"), objc2::sel!(marginScreenEnabled:), 0, target, &tt("mg.tt_edge"));
    place(&page, &chk_screen, r(35.0, 177.0, 100.0, 18.0));

    let f_gap = number_field(mtm, &page, r(434.0, 36.0, 37.0, 22.0), &fmt(m.window_gap), T_MARGIN_GAP, target);
    picture(mtm, &page, r(360.0, 58.5, 157.0, 97.5));
    // 窗口间距示意：居中十字线
    red_line(&page, line_frame(438.5, 58.5, 2.0, 97.5, mh));
    red_line(&page, line_frame(360.0, 107.25, 157.0, 2.0, mh));
    let chk_partition = checkbox(mtm, tr(lang, "mg.enabled"), objc2::sel!(marginPartitionEnabled:), 0, target, &tt("mg.tt_partition"));
    place(&page, &chk_partition, r(324.0, 177.0, 100.0, 18.0));
    tinted_view(mtm, &page, r(0.0, 224.0, 614.0, 1.0), 208.0 / 255.0);
    tinted_view(mtm, &page, r(0.0, 225.0, 614.0, 33.0), 246.0 / 255.0);
    let margins_page = page;

    // ---------------- Partitions ----------------
    let (_pw, ph) = PAGE_SIZES[3];
    let page = NSView::new(mtm);
    let r = |x: f64, top: f64, w: f64, h: f64| page_rect(x, top, w, h, ph);
    place(&page, &plain_label(mtm, tr(lang, "pt.split"), 12.0, true), r(28.0, 13.0, 280.0, 17.0));
    place(&page, &plain_label(mtm, tr(lang, "pt.quarter"), 12.0, true), r(318.0, 13.0, 290.0, 17.0));
    place(&page, &group_box(mtm, r(21.0, 28.0, 281.0, 176.0)), r(21.0, 28.0, 281.0, 176.0));
    place(&page, &group_box(mtm, r(312.0, 28.0, 281.0, 176.0)), r(312.0, 28.0, 281.0, 176.0));
    let mut sliders = Vec::new();
    let mut part_fields = Vec::new();
    let mut split_lines: Option<[Retained<CALayer>; 2]> = None;
    let mut quarter_lines: Option<[Retained<CALayer>; 2]> = None;
    let p = &cfg.partitions;
    for (i, (dx, v, v_tag, h_tag, reset_tag, tt_v, tt_h, reset_key)) in [
        (0.0, p.split_vertical, T_SLIDER_SPLIT_V, T_SLIDER_SPLIT_H, T_RESET_SPLIT, "pt.tt_split_v", "pt.tt_split_h", "pt.tt_reset"),
        (291.0, p.quarter_vertical, T_SLIDER_QUARTER_V, T_SLIDER_QUARTER_H, T_RESET_QUARTER, "pt.tt_quarter_v", "pt.tt_quarter_h", "pt.tt_reset"),
    ]
    .into_iter()
    .enumerate()
    {
        part_fields.push(number_field(mtm, &page, r(dx + 36.0, 82.0, 40.0, 19.0), &format!("{}%", fmt(v)), v_tag, target));
        let sv = NSSlider::new(mtm);
        sv.setMinValue(10.0);
        sv.setMaxValue(90.0);
        sv.setVertical(true);
        sv.setContinuous(false);
        sv.setNumberOfTickMarks(17);
        wire(&sv, objc2::sel!(sliderChanged:), if i == 0 { T_SLIDER_SPLIT_V } else { T_SLIDER_QUARTER_V }, target, &tt(tt_v));
        place(&page, &sv, r(dx + 84.0, 37.0, 20.0, 109.0));
        sliders.push(sv);
        picture(mtm, &page, r(dx + 109.0, 42.0, 156.0, 97.0));
        let hv = if i == 0 { p.split_horizontal } else { p.quarter_horizontal };
        let lines = [red_line(&page, line_v(dx, v)), red_line(&page, line_h(dx, hv))];
        if i == 0 {
            split_lines = Some(lines);
        } else {
            quarter_lines = Some(lines);
        }
        let sh = NSSlider::new(mtm);
        sh.setMinValue(10.0);
        sh.setMaxValue(90.0);
        sh.setContinuous(false);
        sh.setNumberOfTickMarks(17);
        wire(&sh, objc2::sel!(sliderChanged:), if i == 0 { T_SLIDER_SPLIT_H } else { T_SLIDER_QUARTER_H }, target, &tt(tt_h));
        place(&page, &sh, r(dx + 104.0, 148.0, 164.0, 27.0));
        sliders.push(sh);
        let reset = push_button(mtm, tr(lang, "pt.reset"), objc2::sel!(resetPartitions:), reset_tag, target, true, &tt(reset_key));
        place(&page, &reset, r(dx + 36.0, 174.0, 60.0, 19.0));
        part_fields.push(number_field(mtm, &page, r(dx + 165.0, 173.0, 41.0, 19.0), &format!("{}%", fmt(hv)), h_tag, target));
    }
    tinted_view(mtm, &page, r(0.0, 224.0, 614.0, 1.0), 208.0 / 255.0);
    tinted_view(mtm, &page, r(0.0, 225.0, 614.0, 33.0), 246.0 / 255.0);
    let partitions_page = page;

    // ---------------- Advanced ----------------
    let (aw, ah) = PAGE_SIZES[4];
    let page = NSView::new(mtm);
    let r = |x: f64, top: f64, w: f64, h: f64| page_rect(x, top, w, h, ah);
    place(&page, &plain_label(mtm, tr(lang, "adv.behavior"), 12.0, true), r(28.0, 13.0, 200.0, 17.0));
    place(&page, &group_box(mtm, r(21.0, 28.0, 418.0, 163.0)), r(21.0, 28.0, 418.0, 163.0));
    let adv_text = plain_label(mtm, tr(lang, "adv.text"), 10.0, false);
    // 中文比英文长，允许换成两行（框高 34pt 刚好容纳两行 13pt）
    if let Some(cell) = adv_text.cell() {
        cell.setWraps(true);
        cell.setLineBreakMode(NSLineBreakMode::ByWordWrapping);
    }
    adv_text.setMaximumNumberOfLines(2);
    place(&page, &adv_text, r(34.0, 31.0, 400.0, 38.0));
    tinted_view(mtm, &page, r(37.0, 70.0, 386.0, 1.0), 208.0 / 255.0);
    let b = &cfg.behavior;
    let mut adv = Vec::new();
    for (i, (title, _on, key)) in [
        (tr(lang, "adv.center_unresized"), b.center_if_not_fully_resized, "adv.tt_center_unresized"),
        (tr(lang, "adv.keep_bounds"), b.keep_in_bounds, "adv.tt_keep_bounds"),
        (tr(lang, "adv.drawers"), b.account_for_drawers, "adv.tt_drawers"),
    ]
    .into_iter()
    .enumerate()
    {
        let c = checkbox(mtm, title, objc2::sel!(behaviorToggled:), T_BEHAVIOR_CENTER + i as isize, target, &tt(key));
        place(&page, &c, r(86.0, 90.0 + 32.0 * i as f64, 330.0, 18.0));
        adv.push(c);
    }
    tinted_view(mtm, &page, r(0.0, 213.0, aw, 1.0), 208.0 / 255.0);
    tinted_view(mtm, &page, r(0.0, 214.0, aw, ah - 214.0), 246.0 / 255.0);
    let advanced_page = page;

    fn unwrap_all<T>(v: Vec<Option<T>>) -> Vec<T> {
        v.into_iter().map(|x| x.expect("控件未创建")).collect()
    }
    let controls = Controls {
        general,
        popup_lang,
        chk_enable,
        icon_btns: unwrap_all(icon_btns),
        recorders: unwrap_all(recorders),
        _recorder_states: recorder_states,
        chk_prop,
        chk_resize,
        radios,
        center_fields,
        btn_restore,
        margin_fields: vec![f_top, f_bottom, f_left, f_right, f_gap],
        margin_enabled: [chk_screen, chk_partition],
        sliders,
        part_fields,
        split_lines: split_lines.expect("split_lines"),
        quarter_lines: quarter_lines.expect("quarter_lines"),
        adv,
    };
    (
        vec![general_page, shortcuts_page, margins_page, partitions_page, advanced_page],
        controls,
    )
}

fn show_alert(title: &str, message: &str) {
    let Some(mtm) = MainThreadMarker::new() else { return };
    let alert = NSAlert::new(mtm);
    alert.setMessageText(&NSString::from_str(title));
    alert.setInformativeText(&NSString::from_str(message));
    alert.runModal();
}
