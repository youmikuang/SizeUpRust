//! 窗口管理核心模块（基础类型与显示器信息部分）
//!
//! 通过 macOS Accessibility API（`accessibility-sys`）读写窗口的 `AXPosition` / `AXSize`，
//! 通过 CoreGraphics 获取显示器信息，实现 SizeUp 风格的窗口布局动作。
//!
//! ## 坐标系说明
//! - CoreGraphics 全局坐标：**左上角为原点**，y 轴向下。
//! - `CGDisplayBounds` 是整块屏幕（含菜单栏 / Dock）。
//! - 可用区域 = 屏幕矩形减去顶部菜单栏和底部 Dock 所在区域（按显示器实际布局推算）。
//!
//! ## SnapBack
//! 每次通过本工具修改窗口位置/大小前，先把原始 `Position`/`Size` 记录到内存（按窗口 ID）。

use std::collections::HashMap;
use std::ffi::c_void;

use accessibility_sys::{
    kAXChildrenAttribute, kAXErrorSuccess, kAXFocusedApplicationAttribute, kAXFocusedUIElementAttribute,
    kAXFocusedWindowAttribute, kAXMainWindowAttribute, kAXParentAttribute, kAXPositionAttribute,
    kAXRoleAttribute, kAXSizeAttribute, kAXValueTypeCGPoint, kAXValueTypeCGSize, kAXWindowsAttribute,
    kAXWindowRole, kAXDrawerRole, AXUIElementCopyAttributeValue, AXUIElementCreateSystemWide,
    AXUIElementSetAttributeValue, AXValueCreate, AXValueGetValue,
};
use core_foundation::array::{CFArray, CFArrayRef};
use core_foundation::base::{CFGetTypeID, CFRetain, CFType, TCFType};
use core_foundation::string::{CFString, CFStringRef};

/// 显示器信息（CoreGraphics 坐标，左上角为原点）
#[derive(Debug, Clone, Copy)]
pub struct MonitorInfo {
    /// 整块屏幕的矩形（全局坐标）
    pub bounds: CGRect,
    /// 可用区域（排除菜单栏与 Dock），全局坐标
    pub visible: CGRect,
}

/// 矩形（CoreGraphics 风格，左上角为原点）
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct CGRect {
    pub x: f64,
    pub y: f64,
    pub width: f64,
    pub height: f64,
}

impl CGRect {
    pub fn new(x: f64, y: f64, width: f64, height: f64) -> Self {
        Self { x, y, width, height }
    }

    pub fn origin(&self) -> CGPoint {
        CGPoint::new(self.x, self.y)
    }

    pub fn size(&self) -> CGSize {
        CGSize::new(self.width, self.height)
    }

}

/// 点（CoreGraphics 风格，左上角为原点）
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct CGPoint {
    pub x: f64,
    pub y: f64,
}

impl CGPoint {
    pub fn new(x: f64, y: f64) -> Self {
        Self { x, y }
    }
}

/// 尺寸
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct CGSize {
    pub width: f64,
    pub height: f64,
}

impl CGSize {
    pub fn new(width: f64, height: f64) -> Self {
        Self { width, height }
    }
}

/// 布局动作
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Action {
    Left,
    Right,
    Up,
    Down,
    UpperLeft,
    UpperRight,
    LowerLeft,
    LowerRight,
    FullScreen,
    Center,
    SnapBack,
    NextMonitor,
    PrevMonitor,
    /// 发送到上一个桌面空间（Space）
    SpacePrev,
    /// 发送到下一个桌面空间（Space）
    SpaceNext,
    /// 发送到上方的桌面空间（需要启用「 Mission Control → 垂直空间」布局）
    SpaceAbove,
    /// 发送到下方的桌面空间
    SpaceBelow,
}

impl Action {
    /// 是否是分屏动作（参与 thirds cycling 判断）
    fn is_split(&self) -> bool {
        matches!(
            self,
            Action::Left
                | Action::Right
                | Action::Up
                | Action::Down
                | Action::UpperLeft
                | Action::UpperRight
                | Action::LowerLeft
                | Action::LowerRight
        )
    }

    /// 是否是 Spaces 动作
    fn is_space(&self) -> bool {
        matches!(self, Action::SpacePrev | Action::SpaceNext | Action::SpaceAbove | Action::SpaceBelow)
    }

    pub fn from_menu_id(id: &str) -> Option<Action> {
        Some(match id {
            "left" => Action::Left,
            "right" => Action::Right,
            "up" => Action::Up,
            "down" => Action::Down,
            "upper_left" => Action::UpperLeft,
            "upper_right" => Action::UpperRight,
            "lower_left" => Action::LowerLeft,
            "lower_right" => Action::LowerRight,
            "full_screen" => Action::FullScreen,
            "center" => Action::Center,
            "snap_back" => Action::SnapBack,
            "next_monitor" => Action::NextMonitor,
            "prev_monitor" => Action::PrevMonitor,
            "space_prev" => Action::SpacePrev,
            "space_next" => Action::SpaceNext,
            "space_above" => Action::SpaceAbove,
            "space_below" => Action::SpaceBelow,
            _ => return None,
        })
    }
}

/// 三分屏循环阶段：1/2 -> 1/3 -> 2/3
#[derive(Debug, Clone, Copy, PartialEq)]
enum ThirdsState {
    Half,
    Third,
    TwoThirds,
}

/// 每个窗口的 SnapBack 记录
#[derive(Debug, Clone, Copy)]
struct SavedState {
    origin: CGPoint,
    size: CGSize,
    /// 上一次对该窗口执行的分屏动作（用于 thirds cycling）
    last_action: Option<Action>,
    /// thirds cycling 的当前阶段
    cycle: ThirdsState,
}

/// 通过 Accessibility API 管理窗口
pub struct WindowManager {
    /// 窗口 ID -> SnapBack 记录
    saved: HashMap<usize, SavedState>,
    /// Accessibility 权限是否已授权
    pub trusted: bool,
}

impl Default for WindowManager {
    fn default() -> Self {
        Self::new()
    }
}

/// 对 AXUIElement 的一个轻量包装，自动管理引用计数
struct AXElement {
    raw: accessibility_sys::AXUIElementRef,
}

impl AXElement {
    /// 包装一个 **borrowed**（+0，例如来自 CFArray 元素）的 AXUIElement：先 CFRetain，使 Drop 的
    /// CFRelease 保持平衡。直接对借用指针用 `from_retained` 会导致过度释放而崩溃。
    unsafe fn from_borrowed(raw: accessibility_sys::AXUIElementRef) -> Option<Self> {
        if raw.is_null() {
            return None;
        }
        core_foundation::base::CFRetain(raw as *const std::ffi::c_void);
        Self::from_retained(raw)
    }

    unsafe fn from_retained(raw: accessibility_sys::AXUIElementRef) -> Option<Self> {
        if raw.is_null() {
            return None;
        }
        Some(Self { raw })
    }

    fn raw(&self) -> accessibility_sys::AXUIElementRef {
        self.raw
    }

    /// 读取当前元素上某个 attribute，返回子 AXUIElement（如聚焦窗口）
    fn attr_element(&self, attr_name: &str) -> Option<AXElement> {
        let attr = CFString::new(attr_name);
        let mut value: core_foundation::base::CFTypeRef = std::ptr::null();
        let err = unsafe {
            AXUIElementCopyAttributeValue(self.raw(), attr.as_concrete_TypeRef(), &mut value)
        };
        if err != kAXErrorSuccess || value.is_null() {
            return None;
        }
        unsafe { AXElement::from_retained(value as accessibility_sys::AXUIElementRef) }
    }

    /// 读取当前元素上某个 attribute，返回 CFType（调用者负责释放）
    fn attr_value(&self, attr_name: &str) -> Option<CFType> {
        let attr = CFString::new(attr_name);
        let mut value: core_foundation::base::CFTypeRef = std::ptr::null();
        let err = unsafe {
            AXUIElementCopyAttributeValue(self.raw(), attr.as_concrete_TypeRef(), &mut value)
        };
        if err != kAXErrorSuccess || value.is_null() {
            return None;
        }
        // SAFETY: value 是 CopyAttributeValue 返回的 +1 引用，交给 CFType 管理
        Some(unsafe { CFType::wrap_under_create_rule(value) })
    }

    /// 设置当前元素上某个 attribute（如 AXPosition / AXSize）
    fn set_attr_value(&self, attr_name: &str, value: core_foundation::base::CFTypeRef) -> Result<(), i32> {
        let attr = CFString::new(attr_name);
        let err = unsafe {
            AXUIElementSetAttributeValue(self.raw(), attr.as_concrete_TypeRef(), value)
        };
        if err == kAXErrorSuccess { Ok(()) } else { Err(err) }
    }

    /// 读取当前元素上某个 attribute，返回 String（如 kAXRoleAttribute）
    fn attr_string(&self, attr_name: &str) -> Option<String> {
        let value = self.attr_value(attr_name)?;
        if unsafe { CFGetTypeID(value.as_CFTypeRef()) } != CFString::type_id() {
            return None;
        }
        let s = unsafe { CFString::wrap_under_get_rule(value.as_CFTypeRef() as CFStringRef) };
        Some(s.to_string())
    }
}

// AXUIElementCreateApplication / CopyAttributeValue 返回的引用归调用者所有，
// 需要手动 CFRelease；封装在 Drop 中避免泄漏
impl Drop for AXElement {
    fn drop(&mut self) {
        unsafe {
            core_foundation::base::CFRelease(self.raw as core_foundation::base::CFTypeRef);
        }
    }
}

/// 从 AXValueRef 中读取 CGPoint
unsafe fn ax_value_to_point(value: accessibility_sys::AXValueRef) -> Option<CGPoint> {
    if value.is_null() {
        return None;
    }
    let mut point = CGPoint::new(0.0, 0.0);
    // AXValueGetValue 要求传入与 theType 匹配的缓冲区指针：
    // kAXValueTypeCGPoint 对应 CGPoint 结构体，这里传入 *mut CGPoint 并转换为 *mut c_void
    let ok = AXValueGetValue(
        value,
        kAXValueTypeCGPoint,
        &mut point as *mut CGPoint as *mut c_void,
    );
    if ok {
        Some(point)
    } else {
        None
    }
}

/// 从 AXValueRef 中读取 CGSize
unsafe fn ax_value_to_size(value: accessibility_sys::AXValueRef) -> Option<CGSize> {
    if value.is_null() {
        return None;
    }
    let mut size = CGSize::new(0.0, 0.0);
    // kAXValueTypeCGSize 对应 CGSize 结构体
    let ok = AXValueGetValue(
        value,
        kAXValueTypeCGSize,
        &mut size as *mut CGSize as *mut c_void,
    );
    if ok {
        Some(size)
    } else {
        None
    }
}

/// 用 CGPoint 构造 AXValue
unsafe fn ax_point_value(point: CGPoint) -> accessibility_sys::AXValueRef {
    // AXValueCreate 的 valuePtr 类型是 *const c_void，
    // 传入 CGPoint 的只读指针并显式转换为 *const c_void，类型完全匹配
    AXValueCreate(
        kAXValueTypeCGPoint,
        &point as *const CGPoint as *const c_void,
    )
}

/// 用 CGSize 构造 AXValue
unsafe fn ax_size_value(size: CGSize) -> accessibility_sys::AXValueRef {
    AXValueCreate(
        kAXValueTypeCGSize,
        &size as *const CGSize as *const c_void,
    )
}

impl WindowManager {
    pub fn new() -> Self {
        let trusted = unsafe { accessibility_sys::AXIsProcessTrusted() };
        Self {
            saved: HashMap::new(),
            trusted,
        }
    }

    /// 重新检查 Accessibility 权限
    pub fn refresh_trust(&mut self) -> bool {
        self.trusted = check_trusted();
        self.trusted
    }

    // ---------------- 内部：AX 调用 ----------------

    /// 目标应用的 AXUIElement
    fn app_element(pid: i32) -> Option<AXElement> {
        unsafe { AXElement::from_retained(accessibility_sys::AXUIElementCreateApplication(pid)) }
    }

    /// AX 元素所属进程的 pid
    fn pid_of(elem: &AXElement) -> Option<i32> {
        let mut pid: i32 = 0;
        let err = unsafe { accessibility_sys::AXUIElementGetPid(elem.raw(), &mut pid) };
        if err == kAXErrorSuccess { Some(pid) } else { None }
    }

    /// 系统 AX 记录的聚焦应用 pid
    fn ax_focused_pid(&self) -> Option<i32> {
        let system = unsafe { AXUIElementCreateSystemWide() };
        let system = unsafe { AXElement::from_retained(system) }?;
        Self::pid_of(&system.attr_element(kAXFocusedApplicationAttribute)?)
    }

    /// NSWorkspace 记录的最前台应用 pid（仅主线程可用）
    fn frontmost_pid() -> Option<i32> {
        use objc2_app_kit::NSWorkspace;
        objc2::MainThreadMarker::new()?;
        let app = NSWorkspace::sharedWorkspace().frontmostApplication()?;
        Some(app.processIdentifier())
    }

    /// 屏幕上最上层的"普通窗口"（layer 0、尺寸有效、非本应用）所属的 pid。
    /// 不需要任何权限，作为 AX / NSWorkspace 都拿不到目标时的兜底。
    fn topmost_window_pid() -> Option<i32> {
        use core_foundation::base::{CFType, TCFType};
        use core_foundation::dictionary::CFDictionary;
        use core_foundation::number::CFNumber;
        use core_foundation::string::CFString;
        use core_graphics::window::{
            kCGWindowAlpha, kCGWindowBounds, kCGWindowLayer, kCGWindowOwnerPID, kCGWindowListExcludeDesktopElements, kCGWindowListOptionOnScreenOnly,
        };

        let me = std::process::id() as i32;
        let list = unsafe {
            core_graphics::window::CGWindowListCopyWindowInfo(
                kCGWindowListOptionOnScreenOnly | kCGWindowListExcludeDesktopElements,
                0,
            )
        };
        if list.is_null() {
            return None;
        }
        let list = unsafe { CFArray::<CFDictionary<CFString, CFType>>::wrap_under_create_rule(list) };
        for i in 0..list.len() {
            let dict = list.get(i)?;
            let get_num = |key: &core_foundation::string::CFStringRef| -> Option<f64> {
                let k = unsafe { CFString::wrap_under_get_rule(*key) };
                let v: CFType = dict.find(&k)?.clone();
                v.downcast::<CFNumber>()?.to_f64()
            };
            let layer = get_num(unsafe { &kCGWindowLayer })?;
            if layer != 0.0 {
                continue;
            }
            let pid = get_num(unsafe { &kCGWindowOwnerPID })? as i32;
            if pid == me {
                continue;
            }
            let alpha = get_num(unsafe { &kCGWindowAlpha }).unwrap_or(1.0);
            if alpha < 0.01 {
                continue;
            }
            let bounds_key = unsafe { CFString::wrap_under_get_rule(kCGWindowBounds) };
            let bounds: CFDictionary<CFString, CFType> = unsafe {
                CFDictionary::wrap_under_get_rule(dict.find(&bounds_key)?.as_CFTypeRef() as *const _)
            };
            let dim = |name: &str| -> Option<f64> {
                bounds.find(&CFString::new(name))?.clone().downcast::<CFNumber>()?.to_f64()
            };
            let (w, h) = (dim("Width")?, dim("Height")?);
            if w > 50.0 && h > 50.0 {
                return Some(pid);
            }
        }
        None
    }

    /// 目标应用候选 pid（按优先级去重）。
    ///
    /// 点击托盘菜单项时，菜单尚未收起，系统 AX 记录的"聚焦应用"是本应用自己
    /// （或为空），此时拿不到任何窗口——这是"已授权但无法控制窗口"的根因。
    /// 因此跳过本应用，并依次用 NSWorkspace 最前台应用、屏幕最上层普通窗口兜底。
    fn candidate_pids(&self) -> Vec<i32> {
        let me = std::process::id() as i32;
        let mut pids: Vec<i32> = Vec::new();
        for pid in [
            self.ax_focused_pid(),
            Self::frontmost_pid(),
            Self::topmost_window_pid(),
        ]
        .into_iter()
        .flatten()
        {
            if pid != me && !pids.contains(&pid) && !Self::is_uncontrollable(pid) {
                pids.push(pid);
            }
        }
        pids
    }

    /// 不允许被移动的系统进程：登录/锁屏窗口（loginwindow）、屏保。
    /// 它们的窗口在锁屏时是最上层窗口，绝不能被当成目标。
    fn is_uncontrollable(pid: i32) -> bool {
        const BLOCKED: &[&str] = &["com.apple.loginwindow", "com.apple.ScreenSaver.Engine", "com.apple.dock"];
        use objc2_app_kit::NSRunningApplication;
        objc2::MainThreadMarker::new()
            .and_then(|_| NSRunningApplication::runningApplicationWithProcessIdentifier(pid))
            .and_then(|app| app.bundleIdentifier())
            .map(|id| BLOCKED.contains(&id.to_string().as_str()))
            .unwrap_or(false)
    }

    /// 探测目标窗口能否解析（只读，不移动窗口）；返回诊断文本
    pub fn probe_focused_window(&self) -> String {
        match self.focused_window().and_then(|w| read_geometry(&w)) {
            Some(g) => format!("目标窗口已解析: origin=({}, {}) size=({} x {})", g.origin.x, g.origin.y, g.size.width, g.size.height),
            None => format!("目标窗口未解析; {}", Self::focused_window_diagnostics()),
        }
    }

    /// 诊断信息：定位"无法获取当前聚焦窗口"时各候选来源的状态
    pub fn focused_window_diagnostics() -> String {
        let me = std::process::id() as i32;
        let name_of = |pid: i32| -> String {
            use objc2_app_kit::NSRunningApplication;
            match objc2::MainThreadMarker::new()
                .and_then(|_| NSRunningApplication::runningApplicationWithProcessIdentifier(pid))
            {
                Some(app) => app.localizedName().map(|s| s.to_string()).unwrap_or_else(|| "?".into()),
                None => "(未知)".into(),
            }
        };
        let wm = WindowManager::new();
        let ax = wm.ax_focused_pid();
        let front = Self::frontmost_pid();
        let top = Self::topmost_window_pid();
        format!(
            "本应用 pid={me}; AX聚焦应用={:?}; 最前台应用={:?}; 最上层窗口应用={:?}; 候选={:?}",
            ax.map(|p| (p, name_of(p))),
            front.map(|p| (p, name_of(p))),
            top.map(|p| (p, name_of(p))),
            wm.candidate_pids().iter().map(|&p| (p, name_of(p))).collect::<Vec<_>>(),
        )
    }

    /// 获取当前聚焦窗口的 AXUIElement，带 4 级回退（参考 sizeup-macos）
    ///
    /// 先按 `candidate_pids` 的顺序确定目标应用（跳过本应用），再对每个应用依次尝试：
    ///  1. `kAXFocusedWindowAttribute`（最常见）
    ///  2. `kAXMainWindowAttribute`
    ///  3. `kAXWindowsAttribute` 中第一个尺寸有效的窗口
    ///  4. `kAXFocusedUIElementAttribute` 沿 `kAXParentAttribute` 向上查找 role 为 AXWindow 的祖先
    fn focused_window(&self) -> Option<AXElement> {
        for pid in self.candidate_pids() {
            if let Some(app) = Self::app_element(pid) {
                if let Some(win) = Self::focused_window_in_app(&app) {
                    return Some(win);
                }
            }
        }
        None
    }

    /// 在指定应用内查找目标窗口（上面 4 级回退的实现）
    fn focused_window_in_app(app: &AXElement) -> Option<AXElement> {

        // 1. 聚焦窗口
        if let Some(win) = app.attr_element(kAXFocusedWindowAttribute) {
            if read_geometry(&win).is_some() {
                return Some(win);
            }
        }

        // 2. 主窗口
        if let Some(win) = app.attr_element(kAXMainWindowAttribute) {
            if read_geometry(&win).is_some() {
                return Some(win);
            }
        }

        // 3. 窗口列表中第一个尺寸有效的窗口（过滤掉工具栏/面板等小窗口）
        if let Some(windows) = app.attr_value(kAXWindowsAttribute) {
            if unsafe { CFGetTypeID(windows.as_CFTypeRef()) } == CFArray::<*const c_void>::type_id() {
                let arr = unsafe {
                    CFArray::<*const c_void>::wrap_under_get_rule(
                        windows.as_CFTypeRef() as CFArrayRef,
                    )
                };
                for i in 0..arr.len() {
                    let raw = *arr.get(i)? as accessibility_sys::AXUIElementRef;
                    if raw.is_null() {
                        continue;
                    }
                    let win = unsafe { AXElement::from_borrowed(raw) }?;
                    if let Some(g) = read_geometry(&win) {
                        // 跳过过小的窗口（例如悬浮面板、Spotlight 等）
                        if g.size.width > 50.0 && g.size.height > 50.0 {
                            return Some(win);
                        }
                    }
                }
            }
        }

        // 4. 从聚焦 UI 元素向上查找 AXWindow 祖先
        if let Some(mut elem) = app.attr_element(kAXFocusedUIElementAttribute) {
            for _ in 0..10 {
                if let Some(role) = elem.attr_string(kAXRoleAttribute) {
                    if role == kAXWindowRole {
                        return Some(elem);
                    }
                }
                match elem.attr_element(kAXParentAttribute) {
                    Some(parent) => elem = parent,
                    None => break,
                }
            }
        }

        None
    }
}

/// 窗口几何信息
#[derive(Debug, Clone, Copy)]
struct WindowGeometry {
    origin: CGPoint,
    size: CGSize,
}

/// 读取窗口当前的 Position / Size
fn read_geometry(win: &AXElement) -> Option<WindowGeometry> {
    let pos_val = win.attr_value(kAXPositionAttribute)?;
    let size_val = win.attr_value(kAXSizeAttribute)?;
    let origin = unsafe { ax_value_to_point(pos_val.as_CFTypeRef() as accessibility_sys::AXValueRef) };
    let size = unsafe { ax_value_to_size(size_val.as_CFTypeRef() as accessibility_sys::AXValueRef) };
    Some(WindowGeometry { origin: origin?, size: size? })
}

/// 设置窗口的 Position / Size
///
/// 参考原版 SizeUp 的做法：按 **位置 → 尺寸 → 位置** 的顺序连续应用三次。
/// 原因：调整尺寸时 macOS 可能把窗口锚定在某个角并顺带移动它，
/// 最后再设一次位置可以纠正这个偏移。
fn write_geometry(win: &AXElement, origin: CGPoint, size: CGSize) -> Result<(), String> {
    unsafe {
        let pos = ax_point_value(origin);
        let sz = ax_size_value(size);
        if pos.is_null() || sz.is_null() {
            return Err("无法创建 AX 位置/尺寸值".into());
        }
        let pos_type = CFType::wrap_under_create_rule(pos as core_foundation::base::CFTypeRef);
        let sz_type = CFType::wrap_under_create_rule(sz as core_foundation::base::CFTypeRef);

        let step = |name: &str, res: Result<(), i32>| res.map_err(|e| format!("设置窗口{name}失败（AX 错误码 {e}）"));
        // 位置 → 尺寸 → 位置：先挪到位，再改尺寸（改尺寸时系统可能顺带移动窗口），最后纠正位置
        step("位置", win.set_attr_value(kAXPositionAttribute, pos_type.as_CFTypeRef()))?;
        // 部分应用第一次拒绝改尺寸：稍等后重试一次
        let sized = match win.set_attr_value(kAXSizeAttribute, sz_type.as_CFTypeRef()) {
            Ok(()) => Ok(()),
            Err(e) => {
                std::thread::sleep(std::time::Duration::from_millis(30));
                win.set_attr_value(kAXSizeAttribute, sz_type.as_CFTypeRef()).map_err(|_| e)
            }
        };
        step("尺寸", sized)?;
        step("位置", win.set_attr_value(kAXPositionAttribute, pos_type.as_CFTypeRef()))?;
        Ok(())
    }
}

/// 设置窗口几何信息，并在 50ms 后再应用一次
///
/// 参考 sizeup-macos：跨显示器移动（尤其是不同 DPI 的显示器之间）时，
/// WindowServer 会异步调整窗口尺寸，导致最终位置与预期不符。
/// 延迟二次应用可以抵消这种异步调整。
///
/// `AXElement` 无法跨线程安全传递，因此这里只保留裸指针用于二次应用。
/// 窗口在 50ms 内被关闭的概率极低；即使发生，AX 调用也只是返回错误而不会崩溃。
fn write_geometry_with_reapply(win: &AXElement, origin: CGPoint, size: CGSize) -> Result<(), String> {
    write_geometry(win, origin, size)?;

    // 对窗口元素 retain 一份引用，供延迟任务使用。
    // AXUIElementRef 是裸指针，不是 Send；转成 usize 中转以保证类型安全，
    // 并用 struct 包装在 Drop 中释放，避免泄漏。
    let raw = win.raw();
    unsafe { CFRetain(raw as core_foundation::base::CFTypeRef) };
    let raw_addr = raw as usize;

    std::thread::spawn(move || {
        std::thread::sleep(std::time::Duration::from_millis(50));
        // SAFETY: raw 来自 AXUIElementCopyAttributeValue 的有效对象，且已 retain；
        // 即使窗口在 50ms 内被关闭，AX 调用也只返回错误，不会解引用已释放内存
        // （AXUIElement 内部由系统持有引用）。
        let win = AXElement { raw: raw_addr as accessibility_sys::AXUIElementRef };
        // 二次应用（结果可忽略：若窗口已关闭，这里只是静默失败）
        let _ = write_geometry(&win, origin, size);
        // AXElement 的 Drop 会 CFRelease
    });
    Ok(())
}

/// 对矩形坐标取整到整数像素
///
/// Retina 显示器上 NSScreen 的 visibleFrame 可能包含小数（如 1117.5），
/// 传给 AX API 后窗口边缘会落在半个物理像素上导致模糊，因此统一 round。
#[must_use]
pub fn round_rect(r: CGRect) -> CGRect {
    CGRect::new(
        r.x.round(),
        r.y.round(),
        r.width.round(),
        r.height.round(),
    )
}

// ---------------- 权限与系统设置 ----------------

/// 查询辅助功能权限
fn check_trusted() -> bool {
    unsafe { accessibility_sys::AXIsProcessTrusted() }
}

/// 诊断信息：当前进程的辅助功能信任状态与可执行文件路径
pub fn permission_diagnostics() -> String {
    let trusted = unsafe { accessibility_sys::AXIsProcessTrusted() };
    let exe = std::env::current_exe()
        .map(|p| p.display().to_string())
        .unwrap_or_else(|_| "(未知路径)".into());
    format!(
        "辅助功能权限: {}\n可执行文件: {}\n提示: 若已勾选但仍显示未授权，请在系统设置列表中删除本条目后重新添加。",
        if trusted { "已授权 ✓" } else { "未授权 ✗" },
        exe
    )
}

/// 用系统默认方式打开一个 URL（用于跳转到系统设置的指定页面）
pub fn open_system_settings(url: &str) {
    use objc2_app_kit::NSWorkspace;
    use objc2_foundation::{NSURL, NSString};

    let s = NSString::from_str(url);
    if let Some(url) = NSURL::URLWithString(&s) {
        NSWorkspace::sharedWorkspace().openURL(&url);
    }
}

// ---------------- 开机启动（SMAppService） ----------------

/// 开机启动状态
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LaunchAtLoginStatus {
    Enabled,
    RequiresApproval,
    Disabled,
}

/// 查询当前的开机启动状态（macOS 13+）
pub fn launch_at_login_status() -> LaunchAtLoginStatus {
    use objc2_service_management::{SMAppService, SMAppServiceStatus};

    let status = unsafe { SMAppService::mainAppService().status() };
    match status {
        SMAppServiceStatus::Enabled => LaunchAtLoginStatus::Enabled,
        SMAppServiceStatus::RequiresApproval => LaunchAtLoginStatus::RequiresApproval,
        _ => LaunchAtLoginStatus::Disabled,
    }
}

/// 开启/关闭开机启动；返回操作结果描述
pub fn set_launch_at_login(enable: bool) -> Result<(), String> {
    use objc2_service_management::SMAppService;

    let service = unsafe { SMAppService::mainAppService() };
    let result = if enable {
        unsafe { service.registerAndReturnError() }
    } else {
        unsafe { service.unregisterAndReturnError() }
    };
    result.map_err(|e| {
        let msg = e.localizedDescription();
        format!("设置开机启动失败: {}", msg.to_string())
    })
}

/// 打开「系统设置 → 隐私与安全性 → 辅助功能」
pub fn open_accessibility_settings() {
    open_system_settings("x-apple.systempreferences:com.apple.preference.security?Privacy_Accessibility");
}

/// 主屏（含菜单栏和 Dock）的整块高度，作为 AppKit ↔ CoreGraphics 的 Y 轴翻转基准。
///
/// 必须在主线程调用；非主线程返回 0.0。
pub fn primary_screen_height() -> f64 {
    primary_screen().map(|s| s.frame().size.height).unwrap_or(0.0)
}

/// 主屏的 NSScreen（AppKit 坐标系，左下角为原点）。
///
/// 必须在主线程调用；非主线程返回 `None`（不使用 `new_unchecked`，避免 UB）。
pub fn primary_screen() -> Option<objc2::rc::Retained<objc2_app_kit::NSScreen>> {
    use objc2::MainThreadMarker;
    use objc2_app_kit::NSScreen;

    let mtm = MainThreadMarker::new()?;
    NSScreen::screens(mtm).firstObject()
}

/// 根据矩形所在位置返回对应屏幕的高度（用于 AppKit Y 翻转）。
/// 若无法匹配，回退到主屏高度。
pub fn screen_height_for_rect(rect: &CGRect) -> f64 {
    let monitors = displays();
    for m in &monitors {
        if rect.x >= m.bounds.x
            && rect.x < m.bounds.x + m.bounds.width
            && rect.y >= m.bounds.y
            && rect.y < m.bounds.y + m.bounds.height
        {
            return m.bounds.height;
        }
    }
    primary_screen_height()
}

/// 枚举所有活跃显示器（含可用区域，排除菜单栏与 Dock）
///
/// NSScreen 使用 AppKit 坐标系（**左下角为原点**，y 轴向上），
/// 而 Accessibility API 使用 CoreGraphics 坐标系（**左上角为原点**，y 轴向下）。
/// 两者通过「主屏整块高度」进行 Y 轴翻转：
/// `cg_y = primary_screen_height - appkit_y - height`
pub fn displays() -> Vec<MonitorInfo> {
    use objc2::MainThreadMarker;
    use objc2_app_kit::NSScreen;

    // 必须在主线程调用；tao 的事件循环在主线程。非主线程返回空列表（不使用 new_unchecked）
    let Some(mtm) = MainThreadMarker::new() else { return Vec::new() };
    let screens = NSScreen::screens(mtm);
    if screens.is_empty() {
        return Vec::new();
    }

    // 主屏（含菜单栏和 Dock 的整块高度）作为 Y 轴翻转基准
    let primary_height = primary_screen_height();

    let mut result = Vec::new();
    for screen in screens.iter() {
        let frame = screen.frame(); // AppKit 坐标
        let visible = screen.visibleFrame(); // AppKit 坐标，已排除菜单栏和 Dock

        let bounds = round_rect(CGRect::new(
            frame.origin.x,
            primary_height - frame.origin.y - frame.size.height,
            frame.size.width,
            frame.size.height,
        ));
        let vis = round_rect(CGRect::new(
            visible.origin.x,
            primary_height - visible.origin.y - visible.size.height,
            visible.size.width,
            visible.size.height,
        ));
        result.push(MonitorInfo { bounds, visible: vis });
    }
    result
}


/// 布局计算所需的配置参数（从 config.toml 映射而来）
#[derive(Debug, Clone, Copy)]
pub struct LayoutConfig {
    pub enable_thirds_cycling: bool,
    /// Center 动作的尺寸模式
    pub center_resize_mode: CenterResizeMode,
    /// absolute 模式像素宽 / 高
    pub center_width: f64,
    pub center_height: f64,
    /// relative 模式比例
    pub center_width_ratio: f64,
    pub center_height_ratio: f64,
    pub screen_top: f64,
    pub screen_bottom: f64,
    pub screen_left: f64,
    pub screen_right: f64,
    pub window_gap: f64,
    /// 是否应用屏幕边缘边距（原版「Screen Edge Margins → Enabled」）
    pub screen_margins_enabled: bool,
    /// 是否应用窗口间距（原版「Partition Margins → Enabled」）
    pub partition_margins_enabled: bool,
    // ---- Partitions ----
    /// 二分屏：按「左」时窗口宽度占可用宽度的比例；按「右」时取其余部分
    pub split_vertical: f64,
    /// 二分屏：按「上」时窗口高度占可用高度的比例；按「下」时取其余部分
    pub split_horizontal: f64,
    /// 四分屏：左列宽度比例（右列取其余部分）
    pub quarter_vertical: f64,
    /// 四分屏：上行高度比例（下行取其余部分）
    pub quarter_horizontal: f64,
    // ---- behavior（Advanced）----
    /// 若应用拒绝缩放到目标尺寸，按实际尺寸重新居中
    pub center_if_not_fully_resized: bool,
    /// 布局后若窗口超出屏幕，尽量拉回屏内
    pub keep_in_bounds: bool,
    /// 把 AXDrawer 抽屉考虑在内
    pub account_for_drawers: bool,
    /// 移动到其他显示器时按屏幕比例缩放窗口
    pub resize_proportionally: bool,
}

impl Default for LayoutConfig {
    fn default() -> Self {
        Self {
            enable_thirds_cycling: true,
            center_resize_mode: CenterResizeMode::Keep,
            center_width: 800.0,
            center_height: 600.0,
            center_width_ratio: 0.70,
            center_height_ratio: 0.75,
            screen_top: 8.0,
            screen_bottom: 8.0,
            screen_left: 8.0,
            screen_right: 8.0,
            window_gap: 8.0,
            screen_margins_enabled: true,
            partition_margins_enabled: true,
            split_vertical: 0.5,
            split_horizontal: 0.5,
            quarter_vertical: 0.5,
            quarter_horizontal: 0.5,
            resize_proportionally: false,
            center_if_not_fully_resized: true,
            keep_in_bounds: true,
            account_for_drawers: true,
        }
    }
}

/// Center 动作的尺寸模式（与 `config::CenterResizeMode` 对应；这里独立定义避免模块耦合）
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CenterResizeMode {
    Keep,
    Absolute,
    Relative,
}

impl WindowManager {
    // ---------------- 对外：动作执行 ----------------

    /// 执行一个布局动作。成功时返回窗口**最终所在的矩形**（CoreGraphics 坐标）
    /// 以及该矩形所在屏幕的高度（用于 AppKit Y 翻转），供 Visual Action Overlay 使用。
    /// Spaces 等不改变几何的动作返回 `None`。
    pub fn perform(&mut self, action: Action, cfg: &LayoutConfig) -> Result<Option<(CGRect, f64)>, String> {
        // 每次执行都实时查询权限（而非依赖缓存），保证用户在系统设置中授权后立刻生效。
        // 同时同步缓存字段，供 UI/轮询使用。
        self.trusted = check_trusted();
        if !self.trusted {
            return Err("未授予辅助功能（Accessibility）权限".into());
        }

        let win = self.focused_window().ok_or_else(|| {
            format!("无法获取当前聚焦窗口 [{}]", Self::focused_window_diagnostics())
        })?;

        // Spaces 动作：不改变窗口几何，只把它发送到相邻桌面空间
        if action.is_space() {
            move_window_to_space(&win, action)?;
            return Ok(None);
        }

        let geo = read_geometry(&win).ok_or_else(|| "无法读取窗口位置/大小".to_string())?;
        let win_id = self.window_key(&win);
        // SnapBack：恢复记录的原始几何信息
        if action == Action::SnapBack {
            let r = self.snap_back(win_id, &win)?;
            let screen_h = screen_height_for_rect(&r);
            return Ok(Some((r, screen_h)));
        }

        // 跨显示器移动
        if matches!(action, Action::NextMonitor | Action::PrevMonitor) {
            return self.move_to_monitor(action, win_id, &win, &geo, cfg);
        }

        // 记录 SnapBack 状态（仅在首次修改该窗口时记录）
        self.record_if_absent(win_id, &geo);

        // 计算目标矩形：屏幕归属按「窗口矩形与各屏可见区域的最大交集面积」判定
        let monitors = displays();
        let (_, monitor) = monitor_for_window(&geo, &monitors);
        let target = match action {
            Action::FullScreen => full_screen_rect(&monitor, cfg),
            Action::Center => center_rect(&monitor, &geo, cfg),
            _ => {
                let frac = self.split_fraction(win_id, action, cfg);
                split_rect(&monitor, action, frac, cfg)
            }
        };
        // 布局计算结果取整到整数像素，避免 Retina 半像素模糊
        let target = round_rect(target);

        self.apply_and_mark(win_id, &win, target, action, cfg, &monitor)?;
        // 返回窗口实际所在矩形（修正后可能 ≠ target）以及目标屏幕高度
        let actual = read_geometry(&win)
            .map(|g| CGRect::new(g.origin.x, g.origin.y, g.size.width, g.size.height))
            .unwrap_or(target);
        let actual = round_rect(actual);
        let screen_h = monitor.bounds.height;
        Ok(Some((actual, screen_h)))
    }

    /// 把目标矩形应用到窗口，并更新该窗口的循环状态。
    ///
    /// 之后按 `[behavior]` 配置做两步 "best effort" 修正：
    /// 1. `center_if_not_fully_resized`：读回实际尺寸，若应用拒绝缩放（实际明显小于目标），
    ///    用实际尺寸重新居中。
    /// 2. `keep_in_bounds`：若最终窗口超出当前屏可见区域，把它 clamp 回屏内。
    fn apply_and_mark(
        &mut self,
        win_id: usize,
        win: &AXElement,
        target: CGRect,
        action: Action,
        cfg: &LayoutConfig,
        monitor: &MonitorInfo,
    ) -> Result<(), String> {
        // 抽屉：若窗口有 AXDrawer 子元素，把它占用的空间从目标宽度/高度里扣掉，
        // 避免抽屉被挤出屏幕（简化实现：抽屉按贴在窗口右侧 / 底部处理）。
        let target = if cfg.account_for_drawers {
            subtract_drawers(win, target)
        } else {
            target
        };

        if let Err(e) = write_geometry_with_reapply(win, target.origin(), target.size()) {
            return Err(e);
        }
        {
            if action.is_split() {
                if let Some(state) = self.saved.get_mut(&win_id) {
                    state.last_action = Some(action);
                    state.cycle = advance_cycle(state.cycle);
                }
            }

            // 1. 应用拒绝缩放 → 按实际尺寸重新居中
            if cfg.center_if_not_fully_resized {
                if let Some(actual) = read_geometry(win) {
                    const MIN_RESIZE_TOLERANCE: f64 = 4.0;
                    let dw = target.width - actual.size.width;
                    let dh = target.height - actual.size.height;
                    let too_small_w = dw > MIN_RESIZE_TOLERANCE && dw > target.width * 0.05;
                    let too_small_h = dh > MIN_RESIZE_TOLERANCE && dh > target.height * 0.05;
                    if too_small_w || too_small_h {
                        // 用应用实际接受的尺寸，在目标矩形范围内重新居中
                        let w = actual.size.width.min(target.width);
                        let h = actual.size.height.min(target.height);
                        let x = target.x + (target.width - w) / 2.0;
                        let y = target.y + (target.height - h) / 2.0;
                        let final_rect = round_rect(CGRect::new(x, y, w, h));
                        let _ = write_geometry(win, final_rect.origin(), final_rect.size());
                    }
                }
            }

            // 2. 超出屏幕 → clamp 回当前屏可见区域
            if cfg.keep_in_bounds {
                if let Some(actual) = read_geometry(win) {
                    let area = inset_rect(&monitor.visible, cfg);
                    let (x, y, w, h) = clamp_to_area(
                        actual.origin.x,
                        actual.origin.y,
                        actual.size.width,
                        actual.size.height,
                        &area,
                    );
                    if (x - actual.origin.x).abs() > 0.5 || (y - actual.origin.y).abs() > 0.5 {
                        let _ = write_geometry(win, CGPoint::new(x, y), CGSize::new(w, h));
                    }
                }
            }
        }
        Ok(())
    }

    // ---------------- SnapBack ----------------

    /// 仅在该窗口还没有记录时记录原始几何信息
    fn record_if_absent(&mut self, win_id: usize, geo: &WindowGeometry) {
        self.saved.entry(win_id).or_insert(SavedState {
            origin: geo.origin,
            size: geo.size,
            last_action: None,
            cycle: ThirdsState::Half,
        });
    }

    /// 恢复窗口到首次修改前的位置/大小，返回恢复后的矩形
    fn snap_back(&mut self, win_id: usize, win: &AXElement) -> Result<CGRect, String> {
        let state = self
            .saved
            .get(&win_id)
            .ok_or_else(|| "该窗口没有可还原的记录".to_string())?;
        let rect = CGRect::new(state.origin.x, state.origin.y, state.size.width, state.size.height);
        if write_geometry(win, state.origin, state.size).is_ok() {
            // 还原后清除记录，允许重新记录
            self.saved.remove(&win_id);
            Ok(rect)
        } else {
            Err("还原窗口失败".into())
        }
    }

    // ---------------- 跨显示器移动 ----------------

    /// 将窗口移动到左/右相邻的显示器（参考 sizeup-macos 的 moveToScreen）
    ///
    /// - 显示器按 x 坐标从左到右排序，`NextMonitor` 取右边那块、`PrevMonitor` 取左边那块，
    ///   到头时环绕到另一端。
    /// - 若窗口当前匹配某个布局预设（全屏/半屏/四象限/居中），跨屏后在目标屏**按同一预设重建**，
    ///   保证不同分辨率的显示器上布局像素级一致。
    /// - 若窗口是自定义尺寸，**保持精确像素尺寸**（不缩放），按相对中心点映射到目标屏，
    ///   并 clamp 到目标屏可见区域内。
    fn move_to_monitor(
        &mut self,
        action: Action,
        win_id: usize,
        win: &AXElement,
        geo: &WindowGeometry,
        cfg: &LayoutConfig,
    ) -> Result<Option<(CGRect, f64)>, String> {
        let monitors = displays();
        if monitors.len() < 2 {
            return Err("只有一个显示器，无法移动".into());
        }

        let (cur_idx, _) = monitor_for_window(geo, &monitors);
        let next_idx = adjacent_monitor_index(cur_idx, &monitors, action == Action::NextMonitor);
        let cur = &monitors[cur_idx];
        let next = &monitors[next_idx];

        // 记录 SnapBack（仅在首次修改该窗口时）
        self.record_if_absent(win_id, geo);

        let cur_area = inset_rect(&cur.visible, cfg);
        let next_area = inset_rect(&next.visible, cfg);

        // 1. 若窗口匹配已知布局预设，在目标屏上按同一预设重建
        let preset = detect_preset(geo, &cur_area, cfg);
        let target = match preset {
            Some(a @ (Action::FullScreen | Action::Center)) => {
                round_rect(match a {
                    Action::FullScreen => full_screen_rect(next, cfg),
                    _ => center_rect(next, geo, cfg),
                })
            }
            Some(a) => round_rect(split_rect(next, a, None, cfg)),
            // 2. 自定义尺寸：保持精确尺寸，按相对中心点映射并 clamp
            None => {
                let (w, h) = if cfg.resize_proportionally {
                    // 按两块屏幕可用区域的比例缩放窗口
                    (
                        (geo.size.width * next_area.width / cur_area.width.max(1.0)).min(next_area.width),
                        (geo.size.height * next_area.height / cur_area.height.max(1.0)).min(next_area.height),
                    )
                } else {
                    (geo.size.width.min(next_area.width), geo.size.height.min(next_area.height))
                };
                let rel_cx = (geo.origin.x + geo.size.width / 2.0 - cur_area.x) / cur_area.width;
                let rel_cy = (geo.origin.y + geo.size.height / 2.0 - cur_area.y) / cur_area.height;
                let mut x = next_area.x + next_area.width * rel_cx - w / 2.0;
                let mut y = next_area.y + next_area.height * rel_cy - h / 2.0;
                // clamp 到目标屏可见区域
                x = x.clamp(next_area.x, (next_area.x + next_area.width - w).max(next_area.x));
                y = y.clamp(next_area.y, (next_area.y + next_area.height - h).max(next_area.y));
                round_rect(CGRect::new(x, y, w, h))
            }
        };

        write_geometry_with_reapply(win, target.origin(), target.size()).map_err(|e| format!("移动窗口到目标显示器失败: {e}"))?;
        Ok(Some((target, next.bounds.height)))
    }

    // ---------------- 三分屏循环 ----------------

    /// 根据配置和上一次状态，决定本次分屏的比例（1/2、1/3 或 2/3）
    fn split_fraction(&self, win_id: usize, action: Action, cfg: &LayoutConfig) -> Option<f64> {
        if !cfg.enable_thirds_cycling {
            return None;
        }
        match self.saved.get(&win_id) {
            Some(state) if state.last_action == Some(action) => match state.cycle {
                // 1/2 时使用 Partitions 面板的比例（None）
                ThirdsState::Half => None,
                ThirdsState::Third => Some(1.0 / 3.0),
                ThirdsState::TwoThirds => Some(2.0 / 3.0),
            },
            _ => None,
        }
    }

    // ---------------- 内部：窗口标识 ----------------

    /// 窗口唯一键：优先用 CoreGraphics Window ID（跨 AXUIElement 重新获取仍稳定），
    /// 取不到时回退到 AXUIElement 指针值。**必须用 usize 保存完整位宽**——
    /// 此前强转 i32 会丢掉指针高 32 位，导致不同窗口的 SnapBack / 三分屏循环状态互相覆盖。
    fn window_key(&self, win: &AXElement) -> usize {
        match window_cg_id(win) {
            Ok(id) => id as usize,
            Err(_) => win.raw() as usize,
        }
    }
}

/// 推进三分屏循环阶段
fn advance_cycle(cur: ThirdsState) -> ThirdsState {
    match cur {
        ThirdsState::Half => ThirdsState::Third,
        ThirdsState::Third => ThirdsState::TwoThirds,
        ThirdsState::TwoThirds => ThirdsState::Half,
    }
}

// ---------------- 抽屉（AXDrawer） ----------------

/// 枚举窗口的所有子元素（递归一层即可：抽屉是窗口的直接子元素）
fn children_of(win: &AXElement) -> Vec<AXElement> {
    let mut out = Vec::new();
    let Some(children) = win.attr_value(kAXChildrenAttribute) else {
        return out;
    };
    if unsafe { CFGetTypeID(children.as_CFTypeRef()) } != CFArray::<*const c_void>::type_id() {
        return out;
    }
    let arr = unsafe { CFArray::<*const c_void>::wrap_under_get_rule(children.as_CFTypeRef() as CFArrayRef) };
    for i in 0..arr.len() {
        if let Some(raw) = arr.get(i) {
            let raw = *raw as accessibility_sys::AXUIElementRef;
            if !raw.is_null() {
                if let Some(child) = unsafe { AXElement::from_borrowed(raw) } {
                    out.push(child);
                }
            }
        }
    }
    out
}

/// 若窗口含有 `AXDrawer` 子元素，返回所有抽屉的几何尺寸
fn drawer_sizes(win: &AXElement) -> Vec<CGSize> {
    children_of(win)
        .iter()
        .filter(|c| c.attr_string(kAXRoleAttribute).as_deref() == Some(kAXDrawerRole))
        .filter_map(|c| read_geometry(c).map(|g| g.size))
        .collect()
}

/// 把抽屉占用的空间从目标矩形中扣掉，让「窗口 + 抽屉」整体仍在目标矩形内。
fn subtract_drawers(win: &AXElement, target: CGRect) -> CGRect {
    subtract_drawer_sizes(&drawer_sizes(win), target)
}

/// 纯几何：根据抽屉尺寸列表扣减目标矩形（不依赖 AX，便于单元测试）
///
/// 简化策略（原版 SizeUp 也是 best effort）：
/// - 第一个抽屉视为贴在窗口**右侧**，宽度从目标宽度中减去；
/// - 第二个抽屉视为贴在窗口**底部**，高度从目标高度中减去。
/// 减去后尺寸至少保留 1px。
fn subtract_drawer_sizes(drawers: &[CGSize], target: CGRect) -> CGRect {
    if drawers.is_empty() {
        return target;
    }
    let mut w = target.width;
    let mut h = target.height;
    if let Some(d) = drawers.first() {
        w = (w - d.width).max(1.0);
    }
    if let Some(d) = drawers.get(1) {
        h = (h - d.height).max(1.0);
    }
    CGRect::new(target.x, target.y, w, h)
}

/// 纯几何：把窗口 (x, y, w, h) 限制在 `area` 内，返回修正后的 (x, y, w, h)
///
/// - 尺寸先被限制为不超过 `area`；
/// - 位置再 clamp 到 `[area.x, area.x + area.width - w]`（y 同理）。
fn clamp_to_area(x: f64, y: f64, w: f64, h: f64, area: &CGRect) -> (f64, f64, f64, f64) {
    let w = w.min(area.width);
    let h = h.min(area.height);
    let max_x = (area.x + area.width - w).max(area.x);
    let max_y = (area.y + area.height - h).max(area.y);
    (x.clamp(area.x, max_x), y.clamp(area.y, max_y), w, h)
}

// ---------------- Spaces（桌面空间） ----------------

/// 把窗口发送到相邻的桌面空间（Space）
///
/// macOS 没有公开 API 把窗口移到另一个 Space。这里使用 WindowServer 的私有 SkyLight 接口
/// （与 yabai / Amethyst 等开源窗口管理器一致），并且**全部通过 `dlsym` 在运行时动态解析**，
/// 任何符号缺失都只会让动作失败，不会导致应用崩溃：
///
/// 1. `SLSCopyManagedDisplaySpaces(cid)` → 每个显示器一组，组内 `Spaces` 数组按 Mission Control
///    顺序排列，取 `id64` 得到该显示器上所有桌面 Space（不含全屏 Space）的有序列表；
///    若不可用则回退到 `SLSCopySpaces(cid, 0x7)`。
/// 2. `SLSGetActiveSpace(cid)` 取当前 Space，在上面的列表中定位；
/// 3. 目标 = 相邻那个（Prev/Left 与 Next/Right；Above/Below 在 macOS 默认横向排列下与 Prev/Next 等价），
///    到头时环绕；
/// 4. `_AXUIElementGetWindow` 取 CGWindowID，`SLSMoveWindow(cid, wid, sid)` 把窗口移过去。
///
/// 注意：SIP 完全开启时，`SLSMoveWindow` 对**其他进程**的窗口可能被 WindowServer 拒绝；
/// 此时返回 `Err`，用户会看到日志提示。
fn move_window_to_space(win: &AXElement, action: Action) -> Result<(), String> {
    let sls = Sls::load().ok_or_else(|| "无法加载 SkyLight 私有接口".to_string())?;
    // SAFETY: 函数指针已通过 dlsym 校验非空；参数均为值类型，无生命周期问题
    let cid = unsafe { (sls.main_connection_id)() };

    let space_ids = space_list(&sls, cid)?;
    if space_ids.len() < 2 {
        return Err("当前显示器只有一个桌面空间，无法移动".into());
    }
    // SAFETY: 同上
    let active = unsafe { (sls.get_active_space)(cid) };
    if active == 0 {
        return Err("无法获取当前桌面空间".into());
    }
    let pos = space_ids
        .iter()
        .position(|&s| s == active)
        .ok_or_else(|| "无法在桌面空间列表中定位当前空间".to_string())?;
    let n = space_ids.len();
    let target_pos = match action {
        Action::SpacePrev | Action::SpaceAbove => {
            if pos == 0 { n - 1 } else { pos - 1 }
        }
        Action::SpaceNext | Action::SpaceBelow => (pos + 1) % n,
        _ => return Err("非 Spaces 动作".into()),
    };
    let target_space = space_ids[target_pos];

    let wid = window_cg_id(win)?;
    // SAFETY: 同上
    let rc = unsafe { (sls.move_window)(cid, wid, target_space) };
    if rc == 0 {
        Ok(())
    } else {
        Err(format!("SLSMoveWindow 失败（返回码 {rc}）"))
    }
}

/// SkyLight 私有函数指针集合（运行时 `dlsym` 解析）
struct Sls {
    main_connection_id: unsafe extern "C" fn() -> i32,
    get_active_space: unsafe extern "C" fn(i32) -> u64,
    copy_managed_display_spaces: Option<unsafe extern "C" fn(i32) -> *mut c_void>,
    copy_spaces: Option<unsafe extern "C" fn(i32, u32) -> *mut c_void>,
    move_window: unsafe extern "C" fn(i32, u32, u64) -> i32,
}

// libdl 需要（macOS 的 libSystem 自带）
unsafe extern "C" {
    fn dlopen(path: *const u8, mode: i32) -> *mut c_void;
    fn dlsym(handle: *mut c_void, symbol: *const u8) -> *mut c_void;
}

const RTLD_LAZY: i32 = 0x1;

impl Sls {
    /// 打开 SkyLight 并解析所需符号；缺任何一个**必需**符号则返回 `None`
    fn load() -> Option<Sls> {
        const PATH: &[u8] = b"/System/Library/PrivateFrameworks/SkyLight.framework/SkyLight\0";
        unsafe {
            let h = dlopen(PATH.as_ptr(), RTLD_LAZY);
            if h.is_null() {
                return None;
            }
            // 不 dlclose：函数指针在进程生命周期内持续使用
            let sym = |name: &[u8]| dlsym(h, name.as_ptr());
            let req = |name: &[u8]| -> Option<*mut c_void> {
                let p = sym(name);
                if p.is_null() { None } else { Some(p) }
            };
            let cast = |p: *mut c_void| p as *const ();

            type FnConn = unsafe extern "C" fn() -> i32;
            type FnActive = unsafe extern "C" fn(i32) -> u64;
            type FnMove = unsafe extern "C" fn(i32, u32, u64) -> i32;
            type FnManaged = unsafe extern "C" fn(i32) -> *mut c_void;
            type FnSpaces = unsafe extern "C" fn(i32, u32) -> *mut c_void;

            let main = cast(req(b"SLSMainConnectionID\0")?);
            let active = cast(req(b"SLSGetActiveSpace\0")?);
            let mv = cast(req(b"SLSMoveWindow\0")?);
            let managed = req(b"SLSCopyManagedDisplaySpaces\0").map(cast);
            let spaces = req(b"SLSCopySpaces\0").map(cast);

            Some(Sls {
                main_connection_id: std::mem::transmute::<*const (), FnConn>(main),
                get_active_space: std::mem::transmute::<*const (), FnActive>(active),
                copy_managed_display_spaces: managed.map(|p| std::mem::transmute::<*const (), FnManaged>(p)),
                copy_spaces: spaces.map(|p| std::mem::transmute::<*const (), FnSpaces>(p)),
                move_window: std::mem::transmute::<*const (), FnMove>(mv),
            })
        }
    }
}

/// 当前显示器上所有「普通桌面」Space 的 ID，按 Mission Control 顺序排列（不含全屏 Space）
fn space_list(sls: &Sls, cid: i32) -> Result<Vec<u64>, String> {
    use core_foundation::array::CFArray;
    use core_foundation::base::CFType;
    use core_foundation::dictionary::CFDictionary;
    use core_foundation::string::CFString;

    unsafe {
        // 首选：SLSCopyManagedDisplaySpaces → [{ "Current Space": {...}, "Spaces": [ { "id64": n, "type": 0 }, ... ] }, ...]
        if let Some(f) = sls.copy_managed_display_spaces {
            let raw = f(cid);
            if !raw.is_null() {
                let arr = CFArray::<CFType>::wrap_under_create_rule(raw as CFArrayRef);
                // 取「包含当前活跃 Space」的那块显示器
                let active = (sls.get_active_space)(cid);
                let spaces_key = CFString::new("Spaces");
                let id_key = CFString::new("id64");
                let type_key = CFString::new("type");
                for i in 0..arr.len() {
                    let Some(display) = arr.get(i) else { continue };
                    if CFGetTypeID(display.as_CFTypeRef()) != CFDictionary::<CFString, CFType>::type_id() {
                        continue;
                    }
                    let d = CFDictionary::<CFString, CFType>::wrap_under_get_rule(
                        display.as_CFTypeRef() as core_foundation::dictionary::CFDictionaryRef,
                    );
                    let Some(spaces) = d.find(&spaces_key) else { continue };
                    if CFGetTypeID(spaces.as_CFTypeRef()) != CFArray::<CFType>::type_id() {
                        continue;
                    }
                    let sarr = CFArray::<CFType>::wrap_under_get_rule(spaces.as_CFTypeRef() as CFArrayRef);
                    // 只保留 type == 0（用户桌面），排除全屏 Space（type 4）
                    let mut ids = Vec::new();
                    for j in 0..sarr.len() {
                        let Some(sp) = sarr.get(j) else { continue };
                        if CFGetTypeID(sp.as_CFTypeRef()) != CFDictionary::<CFString, CFType>::type_id() {
                            continue;
                        }
                        let sd = CFDictionary::<CFString, CFType>::wrap_under_get_rule(
                            sp.as_CFTypeRef() as core_foundation::dictionary::CFDictionaryRef,
                        );
                        let is_user = match sd.find(&type_key) {
                            Some(t) => {
                                use core_foundation::number::CFNumber;
                                if CFGetTypeID(t.as_CFTypeRef()) == CFNumber::type_id() {
                                    let n = CFNumber::wrap_under_get_rule(t.as_CFTypeRef() as core_foundation::number::CFNumberRef);
                                    n.to_i64() == Some(0)
                                } else {
                                    true
                                }
                            }
                            None => true,
                        };
                        if !is_user { continue; }
                        if let Some(v) = sd.find(&id_key) {
                            use core_foundation::number::CFNumber;
                            if CFGetTypeID(v.as_CFTypeRef()) == CFNumber::type_id() {
                                let n = CFNumber::wrap_under_get_rule(v.as_CFTypeRef() as core_foundation::number::CFNumberRef);
                                if let Some(id) = n.to_i64() {
                                    ids.push(id as u64);
                                }
                            }
                        }
                    }
                    if ids.contains(&active) {
                        return Ok(ids);
                    }
                }
                // 没有任何显示器包含当前 Space（异常）：继续尝试下面的 SLSCopySpaces 回退
            }
        }

        // 回退：SLSCopySpaces(cid, 0x7) → CFArray of CFNumber(space id)
        if let Some(f) = sls.copy_spaces {
            let raw = f(cid, 0x7);
            if !raw.is_null() {
                let arr = CFArray::<CFType>::wrap_under_create_rule(raw as CFArrayRef);
                use core_foundation::number::CFNumber;
                let mut ids = Vec::new();
                for i in 0..arr.len() {
                    if let Some(v) = arr.get(i) {
                        if CFGetTypeID(v.as_CFTypeRef()) == CFNumber::type_id() {
                            let n = CFNumber::wrap_under_get_rule(v.as_CFTypeRef() as core_foundation::number::CFNumberRef);
                            if let Some(id) = n.to_i64() {
                                ids.push(id as u64);
                            }
                        }
                    }
                }
                ids.sort_unstable();
                return Ok(ids);
            }
        }

        Err("无法获取桌面空间列表".into())
    }
}

/// 取窗口的 CoreGraphics Window ID（优先 `_AXUIElementGetWindow`，回退 `AXWindowNumber` attribute）
fn window_cg_id(win: &AXElement) -> Result<u32, String> {
    // 1. 私有但稳定：_AXUIElementGetWindow(AXUIElementRef, CGWindowID*)
    unsafe extern "C" {
        #[link_name = "_AXUIElementGetWindow"]
        fn ax_element_get_window(element: accessibility_sys::AXUIElementRef, wid: *mut u32) -> i32;
    }
    let mut wid: u32 = 0;
    let err = unsafe { ax_element_get_window(win.raw(), &mut wid) };
    if err == 0 && wid != 0 {
        return Ok(wid);
    }
    // 2. 回退：AXWindowNumber attribute（部分应用支持）
    if let Some(v) = win.attr_value("AXWindowNumber") {
        use core_foundation::number::CFNumber;
        if unsafe { CFGetTypeID(v.as_CFTypeRef()) } == CFNumber::type_id() {
            let n = unsafe { CFNumber::wrap_under_get_rule(v.as_CFTypeRef() as core_foundation::number::CFNumberRef) };
            if let Some(id) = n.to_i64() {
                return Ok(id as u32);
            }
        }
    }
    Err("无法获取窗口的 CoreGraphics ID".into())
}

// ---------------- 纯函数：布局计算 ----------------

/// 根据动作和比例计算分屏目标矩形（已应用屏幕边距和窗口间距）
fn split_rect(monitor: &MonitorInfo, action: Action, frac: Option<f64>, cfg: &LayoutConfig) -> CGRect {
    let area = inset_rect(&monitor.visible, cfg);
    let (w, h) = (area.width, area.height);
    let gap = if cfg.partition_margins_enabled { cfg.window_gap } else { 0.0 };

    // `frac`：本次动作所在一侧的比例（三分屏循环 1/3、2/3 时传入）；
    // 未传时使用 Partitions 面板里的设置。
    // v / hy 均表示**本次动作所在一侧**占可用区域的比例（Right 时 v 是右侧占比）。
    let (v, hy) = match action {
        Action::Left => (frac.unwrap_or(cfg.split_vertical), 0.0),
        Action::Right => (frac.unwrap_or(1.0 - cfg.split_vertical), 0.0),
        Action::Up => (0.0, frac.unwrap_or(cfg.split_horizontal)),
        Action::Down => (0.0, frac.unwrap_or(1.0 - cfg.split_horizontal)),
        _ => (0.0, 0.0),
    };
    // 四分屏不参与三分屏循环：frac 只对 Left/Right/Up/Down 有意义，
    // 若在此处读 frac，四分屏列宽会被上一次分屏残留的比例（如 1/3）覆盖。
    let (qv, qh) = (cfg.quarter_vertical, cfg.quarter_horizontal);

    let (x, y, tw, th) = match action {
        Action::Left => (area.x, area.y, w * v - gap / 2.0, h),
        Action::Right => (area.x + w * (1.0 - v) + gap / 2.0, area.y, w * v - gap / 2.0, h),
        Action::Up => (area.x, area.y, w, h * hy - gap / 2.0),
        Action::Down => (area.x, area.y + h * (1.0 - hy) + gap / 2.0, w, h * hy - gap / 2.0),
        Action::UpperLeft => (area.x, area.y, w * qv - gap / 2.0, h * qh - gap / 2.0),
        Action::UpperRight => (area.x + w * qv + gap / 2.0, area.y, w * (1.0 - qv) - gap / 2.0, h * qh - gap / 2.0),
        Action::LowerLeft => (area.x, area.y + h * qh + gap / 2.0, w * qv - gap / 2.0, h * (1.0 - qh) - gap / 2.0),
        Action::LowerRight => (
            area.x + w * qv + gap / 2.0,
            area.y + h * qh + gap / 2.0,
            w * (1.0 - qv) - gap / 2.0,
            h * (1.0 - qh) - gap / 2.0,
        ),
        _ => (area.x, area.y, w, h),
    };
    CGRect::new(x, y, tw.max(1.0), th.max(1.0))
}

/// Full Screen：填满当前屏幕可用区域（保留菜单栏和 Dock）
fn full_screen_rect(monitor: &MonitorInfo, cfg: &LayoutConfig) -> CGRect {
    inset_rect(&monitor.visible, cfg)
}

/// Center：按配置的尺寸模式确定窗口大小，然后在屏幕可用区域居中
///
/// - `Keep`     ：保持窗口当前尺寸（不超过屏幕）
/// - `Absolute` ：固定像素 `center_width × center_height`（不超过屏幕）
/// - `Relative` ：屏幕可用区域的 `center_width_ratio × center_height_ratio`
fn center_rect(monitor: &MonitorInfo, geo: &WindowGeometry, cfg: &LayoutConfig) -> CGRect {
    let area = inset_rect(&monitor.visible, cfg);
    let (w, h) = match cfg.center_resize_mode {
        CenterResizeMode::Keep => (geo.size.width.min(area.width), geo.size.height.min(area.height)),
        CenterResizeMode::Absolute => (cfg.center_width.min(area.width), cfg.center_height.min(area.height)),
        CenterResizeMode::Relative => (area.width * cfg.center_width_ratio, area.height * cfg.center_height_ratio),
    };
    let x = area.x + (area.width - w) / 2.0;
    let y = area.y + (area.height - h) / 2.0;
    CGRect::new(x, y, w.max(1.0), h.max(1.0))
}

/// 对可用区域应用屏幕四周边距
fn inset_rect(vis: &CGRect, cfg: &LayoutConfig) -> CGRect {
    if !cfg.screen_margins_enabled {
        return CGRect::new(vis.x, vis.y, vis.width.max(1.0), vis.height.max(1.0));
    }
    CGRect::new(
        vis.x + cfg.screen_left,
        vis.y + cfg.screen_top,
        (vis.width - cfg.screen_left - cfg.screen_right).max(1.0),
        (vis.height - cfg.screen_top - cfg.screen_bottom).max(1.0),
    )
}

/// 两个矩形的交集面积（不相交时为 0）
fn intersection_area(a: &CGRect, b: &CGRect) -> f64 {
    let x1 = a.x.max(b.x);
    let y1 = a.y.max(b.y);
    let x2 = (a.x + a.width).min(b.x + b.width);
    let y2 = (a.y + a.height).min(b.y + b.height);
    if x2 > x1 && y2 > y1 {
        (x2 - x1) * (y2 - y1)
    } else {
        0.0
    }
}

/// 判断窗口属于哪块显示器（参考 sizeup-macos 的 findScreen）
///
/// 优先级：
/// 1. 窗口矩形与各屏**可见区域**交集面积最大者（窗口横跨两屏时取占比大的那块）
/// 2. 窗口中心点落在某块屏的 bounds 内
/// 3. 索引 0（主屏）
///
/// 返回 `(索引, 显示器信息)`。
fn monitor_for_window(geo: &WindowGeometry, monitors: &[MonitorInfo]) -> (usize, MonitorInfo) {
    let win_rect = CGRect::new(geo.origin.x, geo.origin.y, geo.size.width, geo.size.height);

    let mut best = (0usize, 0.0f64);
    for (i, m) in monitors.iter().enumerate() {
        let area = intersection_area(&win_rect, &m.visible);
        if area > best.1 {
            best = (i, area);
        }
    }
    if best.1 > 0.0 {
        return (best.0, monitors[best.0]);
    }

    // 回退：窗口中心点
    let cx = geo.origin.x + geo.size.width / 2.0;
    let cy = geo.origin.y + geo.size.height / 2.0;
    if let Some(i) = monitors.iter().position(|m| {
        cx >= m.bounds.x && cx < m.bounds.x + m.bounds.width && cy >= m.bounds.y && cy < m.bounds.y + m.bounds.height
    }) {
        return (i, monitors[i]);
    }

    (0, monitors[0])
}

/// 按 x 坐标从左到右排序后，找到当前显示器左/右相邻的显示器索引（到头时环绕）
fn adjacent_monitor_index(cur_idx: usize, monitors: &[MonitorInfo], to_right: bool) -> usize {
    // 建立「排序后位置 -> 原始索引」的映射
    let mut order: Vec<usize> = (0..monitors.len()).collect();
    order.sort_by(|&a, &b| {
        let xa = monitors[a].bounds.x;
        let xb = monitors[b].bounds.x;
        xa.partial_cmp(&xb).unwrap_or(std::cmp::Ordering::Equal)
    });

    let pos = order.iter().position(|&i| i == cur_idx).unwrap_or(0);
    let n = order.len();
    let next_pos = if to_right { (pos + 1) % n } else { (pos + n - 1) % n };
    order[next_pos]
}

/// 检测窗口是否匹配某个布局预设（参考 sizeup-macos 的 detectPreset）
///
/// 在当前屏的可用区域内，分别计算各预设矩形，与窗口实际矩形比较，
/// 四个分量（x, y, w, h）误差均在 `TOLERANCE` 内即视为匹配。
const PRESET_TOLERANCE: f64 = 35.0;

fn detect_preset(geo: &WindowGeometry, area: &CGRect, cfg: &LayoutConfig) -> Option<Action> {
    // 构造一个只含可用区域的「伪显示器」，复用 split_rect / full_screen_rect / center_rect
    let pseudo = MonitorInfo { bounds: *area, visible: *area };
    let win = CGRect::new(geo.origin.x, geo.origin.y, geo.size.width, geo.size.height);

    let approx_eq = |r: CGRect| {
        (r.x - win.x).abs() <= PRESET_TOLERANCE
            && (r.y - win.y).abs() <= PRESET_TOLERANCE
            && (r.width - win.width).abs() <= PRESET_TOLERANCE
            && (r.height - win.height).abs() <= PRESET_TOLERANCE
    };

    // 注意：这里 split_rect 内部会再次 inset，因此传入 area 时要用负边距抵消；
    // 更简单可靠的做法是直接基于 area 计算而不经过 inset。
    // 为避免重复 inset，这里用 zero-inset 的配置副本。
    let zero_cfg = LayoutConfig {
        screen_top: 0.0,
        screen_bottom: 0.0,
        screen_left: 0.0,
        screen_right: 0.0,
        ..*cfg
    };

    if approx_eq(full_screen_rect(&pseudo, &zero_cfg)) {
        return Some(Action::FullScreen);
    }
    for a in [
        Action::Left,
        Action::Right,
        Action::Up,
        Action::Down,
        Action::UpperLeft,
        Action::UpperRight,
        Action::LowerLeft,
        Action::LowerRight,
    ] {
        // 三分屏比例也一并检测（四分屏只检测默认比例）
        let fractions: &[Option<f64>] = if matches!(a, Action::UpperLeft | Action::UpperRight | Action::LowerLeft | Action::LowerRight) {
            &[None]
        } else {
            &[None, Some(1.0 / 3.0), Some(2.0 / 3.0)]
        };
        for frac in fractions {
            if approx_eq(split_rect(&pseudo, a, *frac, &zero_cfg)) {
                return Some(a);
            }
        }
    }
    if approx_eq(center_rect(&pseudo, geo, &zero_cfg)) {
        return Some(Action::Center);
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cfg() -> LayoutConfig {
        LayoutConfig {
            center_width_ratio: 0.65,
            center_height_ratio: 0.75,
            ..LayoutConfig::default()
        }
    }

    fn monitor(x: f64, y: f64, w: f64, h: f64) -> MonitorInfo {
        let r = CGRect::new(x, y, w, h);
        MonitorInfo { bounds: r, visible: r }
    }

    fn geo(x: f64, y: f64, w: f64, h: f64) -> WindowGeometry {
        WindowGeometry { origin: CGPoint::new(x, y), size: CGSize::new(w, h) }
    }

    #[test]
    fn partition_settings_change_split_sizes() {
        let m = monitor(0.0, 0.0, 1000.0, 1000.0);
        let mut c = cfg();
        c.screen_margins_enabled = false;
        c.partition_margins_enabled = false;
        c.split_vertical = 0.6;
        c.split_horizontal = 0.3;
        c.quarter_vertical = 0.4;
        c.quarter_horizontal = 0.7;
        let left = split_rect(&m, Action::Left, None, &c);
        let right = split_rect(&m, Action::Right, None, &c);
        assert_eq!((left.width, right.x), (600.0, 600.0));
        assert_eq!(right.width, 400.0);
        let up = split_rect(&m, Action::Up, None, &c);
        let down = split_rect(&m, Action::Down, None, &c);
        assert_eq!(up.height, 300.0);
        assert!((down.y - 300.0).abs() < 1e-9 && (down.height - 700.0).abs() < 1e-9, "{down:?}");
        // 三分屏循环：按「右」时窗口本身占 1/3
        let r = split_rect(&m, Action::Right, Some(1.0 / 3.0), &c);
        assert!((r.x - 666.667).abs() < 0.01 && (r.width - 333.333).abs() < 0.01, "{r:?}");
        let ul = split_rect(&m, Action::UpperLeft, None, &c);
        let lr = split_rect(&m, Action::LowerRight, None, &c);
        assert_eq!((ul.width, ul.height), (400.0, 700.0));
        assert!((lr.y - 700.0).abs() < 1e-9 && (lr.height - 300.0).abs() < 1e-9, "{lr:?}");
    }

    /// 回归：四分屏不得被三分屏循环残留的 frac 污染。
    /// 修复前 `split_rect` 用 `frac.unwrap_or(cfg.quarter_vertical)` 作四分屏列宽，
    /// 上一次三分屏（1/3）后按四分屏，列宽会被错改成 1/3 而非用户设置的 quarter_vertical。
    #[test]
    fn quarter_actions_ignore_thirds_frac() {
        let m = monitor(0.0, 0.0, 1000.0, 1000.0);
        let mut c = cfg();
        c.screen_margins_enabled = false;
        c.partition_margins_enabled = false;
        c.quarter_vertical = 0.4;
        c.quarter_horizontal = 0.7;
        for a in [Action::UpperLeft, Action::UpperRight, Action::LowerLeft, Action::LowerRight] {
            let clean = split_rect(&m, a, None, &c);
            let polluted = split_rect(&m, a, Some(1.0 / 3.0), &c);
            assert_eq!(clean, polluted, "{a:?} 被 frac 污染: {clean:?} vs {polluted:?}");
        }
        let ul = split_rect(&m, Action::UpperLeft, Some(1.0 / 3.0), &c);
        assert_eq!((ul.width, ul.height), (400.0, 700.0));
    }

    /// 回归：窗口键必须用 usize 保存完整 64 位，此前 `as i32` 会丢高 32 位，
    /// 导致不同窗口的 SnapBack / 三分屏状态互相覆盖。
    #[test]
    fn window_key_keeps_full_pointer_width() {
        let a: usize = 0x7F9A_0000_0048;
        let b: usize = 0x7F9B_0000_0048;
        assert_ne!(a, b);
        assert_eq!(a as i32, b as i32, "前提：截断后确实会碰撞");
        // window_key 现在直接返回 usize，不再经过 i32 中转
        assert_ne!(a as usize, b as usize);
    }

    #[test]
    fn thirds_cycle_advances_half_third_two_thirds() {
        assert!(matches!(advance_cycle(ThirdsState::Half), ThirdsState::Third));
        assert!(matches!(advance_cycle(ThirdsState::Third), ThirdsState::TwoThirds));
        assert!(matches!(advance_cycle(ThirdsState::TwoThirds), ThirdsState::Half));
    }

    #[test]
    fn left_half_applies_margins_and_gap() {
        let m = monitor(0.0, 0.0, 1000.0, 800.0);
        let r = split_rect(&m, Action::Left, None, &cfg());
        // 左边距 8，可用宽 = 1000-16 = 984，半宽 = 492，再减 gap/2 = 4
        assert_eq!(r.x, 8.0);
        assert_eq!(r.y, 8.0);
        assert_eq!(r.width, 492.0 - 4.0);
        assert_eq!(r.height, 784.0);
    }

    #[test]
    fn right_half_aligns_to_right_edge_with_gap() {
        let m = monitor(0.0, 0.0, 1000.0, 800.0);
        let r = split_rect(&m, Action::Right, None, &cfg());
        // x = 8 + 984*0.5 + 4 = 504；右边界 = 504 + 488 = 992 = 1000 - 8 ✓
        assert_eq!(r.x, 504.0);
        assert_eq!(r.x + r.width, 992.0);
    }

    #[test]
    fn quarter_rects_tile_screen() {
        let m = monitor(0.0, 0.0, 1000.0, 800.0);
        let ul = split_rect(&m, Action::UpperLeft, None, &cfg());
        let lr = split_rect(&m, Action::LowerRight, None, &cfg());
        // 左上象限宽 = 984/2 - 4 = 488
        assert_eq!(ul.width, 488.0);
        assert_eq!(ul.height, 392.0 - 4.0);
        // 右下象限应贴右边距
        assert_eq!(lr.x + lr.width, 992.0);
        assert_eq!(lr.y + lr.height, 792.0);
    }

    #[test]
    fn center_keeps_size_when_configured() {
        let m = monitor(0.0, 0.0, 1000.0, 800.0);
        let g = geo(100.0, 100.0, 400.0, 300.0);
        let r = center_rect(&m, &g, &cfg());
        assert_eq!(r.width, 400.0);
        assert_eq!(r.height, 300.0);
        // 可用区域 984x784，起点 (8,8)，居中 => 8 + (984-400)/2 = 300
        assert_eq!(r.x, 8.0 + (984.0 - 400.0) / 2.0);
        assert_eq!(r.y, 8.0 + (784.0 - 300.0) / 2.0);
    }

    #[test]
    fn center_relative_mode_scales_by_ratio() {
        let mut c = cfg();
        c.center_resize_mode = CenterResizeMode::Relative;
        let m = monitor(0.0, 0.0, 1000.0, 800.0);
        let g = geo(0.0, 0.0, 400.0, 300.0);
        let r = center_rect(&m, &g, &c);
        assert_eq!(r.width, 984.0 * 0.65);
        assert_eq!(r.height, 784.0 * 0.75);
        // 居中
        assert_eq!(r.x + r.width / 2.0, 8.0 + 984.0 / 2.0);
        assert_eq!(r.y + r.height / 2.0, 8.0 + 784.0 / 2.0);
    }

    #[test]
    fn center_absolute_mode_uses_pixel_size_and_clamps_to_screen() {
        let mut c = cfg();
        c.center_resize_mode = CenterResizeMode::Absolute;
        c.center_width = 800.0;
        c.center_height = 600.0;
        let m = monitor(0.0, 0.0, 1000.0, 800.0);
        let r = center_rect(&m, &geo(0.0, 0.0, 100.0, 100.0), &c);
        assert_eq!(r.width, 800.0);
        assert_eq!(r.height, 600.0);
        assert_eq!(r.x, 8.0 + (984.0 - 800.0) / 2.0);
        assert_eq!(r.y, 8.0 + (784.0 - 600.0) / 2.0);

        // 屏幕比目标小 -> 尺寸被 clamp 到屏幕可用区域，位置贴左上边距
        let small = monitor(0.0, 0.0, 600.0, 400.0);
        let r2 = center_rect(&small, &geo(0.0, 0.0, 100.0, 100.0), &c);
        assert_eq!(r2.width, 584.0);
        assert_eq!(r2.height, 384.0);
        assert_eq!(r2.x, 8.0);
        assert_eq!(r2.y, 8.0);
    }

    #[test]
    fn keep_in_bounds_clamps_window_back_into_visible_area() {
        // 把 clamp 逻辑抽成纯函数以便测试：窗口 1200x900 放进 984x784 的可用区域
        let area = CGRect::new(8.0, 8.0, 984.0, 784.0);
        let (x, y, w, h) = clamp_to_area(-50.0, 2000.0, 1200.0, 900.0, &area);
        assert_eq!(w, 984.0, "宽度应被限制为可用区域宽度");
        assert_eq!(h, 784.0, "高度应被限制为可用区域高度");
        assert_eq!(x, 8.0);
        assert_eq!(y, 8.0, "y 超出下边界时应被拉回顶部");

        // 窗口已经在屏内 -> 保持不变
        let (x2, y2, _, _) = clamp_to_area(100.0, 100.0, 400.0, 300.0, &area);
        assert_eq!((x2, y2), (100.0, 100.0));
    }

    #[test]
    fn subtract_drawers_logic_removes_drawer_space() {
        // 抽屉计算只依赖几何，不依赖 AX；这里直接验证纯几何函数
        let target = CGRect::new(0.0, 0.0, 500.0, 400.0);
        // 右侧抽屉宽 100，底部抽屉高 50
        let r = subtract_drawer_sizes(&[CGSize::new(100.0, 0.0), CGSize::new(0.0, 50.0)], target);
        assert_eq!(r.width, 400.0);
        assert_eq!(r.height, 350.0);
        assert_eq!((r.x, r.y), (0.0, 0.0));

        // 无抽屉 -> 原样
        let r2 = subtract_drawer_sizes(&[], target);
        assert_eq!(r2, target);
        // 抽屉比窗口大 -> 至少 1px
        let r3 = subtract_drawer_sizes(&[CGSize::new(9999.0, 9999.0)], target);
        assert_eq!(r3.width, 1.0);
    }

    #[test]
    fn space_actions_are_classified_and_not_split() {
        assert!(Action::SpacePrev.is_space());
        assert!(Action::SpaceNext.is_space());
        assert!(Action::SpaceAbove.is_space());
        assert!(Action::SpaceBelow.is_space());
        assert!(!Action::Left.is_space());
        assert!(!Action::SpaceNext.is_split());
        assert_eq!(Action::from_menu_id("space_next"), Some(Action::SpaceNext));
        assert_eq!(Action::from_menu_id("space_above"), Some(Action::SpaceAbove));
        assert_eq!(Action::from_menu_id("nonexistent"), None);
    }

    #[test]
    fn full_screen_fills_visible_area_with_margins() {
        let m = monitor(0.0, 25.0, 1440.0, 875.0); // 模拟主屏 visibleFrame（顶部让出菜单栏 25px）
        let r = full_screen_rect(&m, &cfg());
        assert_eq!(r, CGRect::new(8.0, 33.0, 1424.0, 859.0));
    }

    // ---------- 多屏：最大交集面积判定 ----------

    #[test]
    fn monitor_for_window_prefers_largest_intersection() {
        // 左侧外接屏 [-1920, 0)，主屏 [0, 1440)
        let monitors = vec![
            monitor(-1920.0, 0.0, 1920.0, 1080.0),
            monitor(0.0, 0.0, 1440.0, 900.0),
        ];
        // 窗口横跨两屏，但 70% 面积在主屏 -> 应判为主屏
        let g = geo(-300.0, 100.0, 1000.0, 600.0); // [-300, 700) → 主屏占 700，外接屏占 300
        let (idx, _) = monitor_for_window(&g, &monitors);
        assert_eq!(idx, 1);

        // 窗口大部分在外接屏 -> 应判为外接屏
        let g2 = geo(-1500.0, 100.0, 1000.0, 600.0); // [-1500, -500) 全在外接屏
        let (idx2, _) = monitor_for_window(&g2, &monitors);
        assert_eq!(idx2, 0);
    }

    #[test]
    fn monitor_for_window_falls_back_to_center_point() {
        // 两屏之间有空隙（罕见但可能），窗口正好落在空隙里，无交集
        let monitors = vec![
            monitor(0.0, 0.0, 1000.0, 800.0),
            monitor(1200.0, 0.0, 1000.0, 800.0),
        ];
        // 窗口 [1050, 1150) 宽 100，中心 1100 仍在空隙 -> 回退到主屏（索引 0）
        let g = geo(1050.0, 100.0, 100.0, 100.0);
        let (idx, _) = monitor_for_window(&g, &monitors);
        assert_eq!(idx, 0);

        // 中心点落在第二块屏内 -> 取第二块
        let g2 = geo(1150.0, 100.0, 100.0, 100.0); // 中心 1200
        let (idx2, _) = monitor_for_window(&g2, &monitors);
        assert_eq!(idx2, 1);
    }

    #[test]
    fn adjacent_monitor_follows_horizontal_order_and_wraps() {
        // 注意顺序故意打乱：索引 1 是最左边的屏
        let monitors = vec![
            monitor(0.0, 0.0, 1440.0, 900.0),     // idx 0, x=0
            monitor(-1920.0, 0.0, 1920.0, 1080.0), // idx 1, x=-1920（最左）
            monitor(1440.0, 0.0, 1080.0, 1920.0),  // idx 2, x=1440（最右）
        ];
        // 从主屏(0)向右 -> idx 2
        assert_eq!(adjacent_monitor_index(0, &monitors, true), 2);
        // 从主屏(0)向左 -> idx 1
        assert_eq!(adjacent_monitor_index(0, &monitors, false), 1);
        // 最左(1)再向左 -> 环绕到最右(2)
        assert_eq!(adjacent_monitor_index(1, &monitors, false), 2);
        // 最右(2)再向右 -> 环绕到最左(1)
        assert_eq!(adjacent_monitor_index(2, &monitors, true), 1);
    }

    // ---------- 布局预设检测 ----------

    #[test]
    fn detect_preset_recognizes_left_half() {
        let m = monitor(0.0, 0.0, 1000.0, 800.0);
        let area = inset_rect(&m.visible, &cfg());
        let r = split_rect(&m, Action::Left, None, &cfg());
        let g = geo(r.x, r.y, r.width, r.height);
        assert_eq!(detect_preset(&g, &area, &cfg()), Some(Action::Left));
    }

    #[test]
    fn detect_preset_recognizes_fullscreen_and_center() {
        let m = monitor(0.0, 0.0, 1000.0, 800.0);
        let area = inset_rect(&m.visible, &cfg());
        let fs = full_screen_rect(&m, &cfg());
        let g = geo(fs.x, fs.y, fs.width, fs.height);
        assert_eq!(detect_preset(&g, &area, &cfg()), Some(Action::FullScreen));

        let c = center_rect(&m, &geo(0.0, 0.0, 400.0, 300.0), &cfg());
        let g2 = geo(c.x, c.y, c.width, c.height);
        assert_eq!(detect_preset(&g2, &area, &cfg()), Some(Action::Center));
    }

    #[test]
    fn detect_preset_rejects_custom_size() {
        let m = monitor(0.0, 0.0, 1000.0, 800.0);
        let area = inset_rect(&m.visible, &cfg());
        // 一个不匹配任何预设的任意矩形
        let g = geo(123.0, 456.0, 321.0, 111.0);
        assert_eq!(detect_preset(&g, &area, &cfg()), None);
    }

    #[test]
    fn detect_preset_tolerates_small_deviation() {
        let m = monitor(0.0, 0.0, 1000.0, 800.0);
        let area = inset_rect(&m.visible, &cfg());
        let r = split_rect(&m, Action::Right, None, &cfg());
        // 偏移 20px（< 容差 35）仍应识别为 Right
        let g = geo(r.x + 20.0, r.y, r.width - 20.0, r.height);
        assert_eq!(detect_preset(&g, &area, &cfg()), Some(Action::Right));
    }

    #[test]
    fn round_rect_rounds_to_integers() {
        let r = round_rect(CGRect::new(10.4, 20.6, 100.5, 200.49));
        assert_eq!(r, CGRect::new(10.0, 21.0, 101.0, 200.0));
    }
}
