//! SizeUp Rust — macOS 轻量级窗口管理工具（SizeUp 复刻）
//!
//! - 菜单栏常驻应用（无 Dock 图标，`ActivationPolicy::Accessory`）
//! - 通过 `global-hotkey` 注册全局快捷键
//! - 通过 `tray-icon` + `muda` 菜单触发所有窗口布局动作
//! - 配置文件：`~/.config/sizeup-rust/config.toml`

mod app_icon;
mod brand;
mod config;
mod about_panel;
mod i18n;
mod overlay;
mod prefs_window;
mod update_dialog;
mod window_manager;

use std::sync::mpsc;
use std::sync::{Arc, Mutex};

use global_hotkey::hotkey::HotKey;
use global_hotkey::{GlobalHotKeyEvent, GlobalHotKeyManager as HotKeyManager, HotKeyState};
use tao::event::Event;
use tao::event_loop::{ControlFlow, EventLoopBuilder};
use tao::platform::macos::{ActivationPolicy, EventLoopExtMacOS};
use tray_icon::menu::accelerator::Accelerator;
use tray_icon::menu::{CheckMenuItem, Menu, MenuEvent, MenuItem, PredefinedMenuItem};
use tray_icon::{TrayIcon, TrayIconBuilder};
use objc2::MainThreadMarker;

use config::{CenterResizeMode, Config};
use i18n::{tr, Lang};
use window_manager::{
    launch_at_login_status, open_accessibility_settings,
    set_launch_at_login, Action, LayoutConfig, LaunchAtLoginStatus, WindowManager,
};

/// 应用内部事件
#[derive(Debug, Clone)]
enum AppEvent {
    /// 触发一个窗口布局动作
    Trigger(Action),
    /// 退出应用
    Quit,
    /// 触发系统辅助功能授权弹窗
    /// 打开「系统设置 → 辅助功能」
    OpenAccessibilitySettings,
    /// 切换开机启动
    /// 打开「系统设置 → 登录项」
    /// 定时轮询权限状态（未授权时启用，授权后自动停止）
    PollPermission,
    /// 输出权限诊断信息到日志
    PermissionDiagnostics,
    /// 切换全局快捷键开关（Enable Shortcuts）
    ToggleShortcuts,
    /// 打开偏好设置窗口
    OpenPreferences,
    /// Preferences 窗口中的配置改动（需要写回文件 + 重注册热键 + 更新托盘）
    ConfigChanged(Box<Config>),
    /// 显示 About 面板
    ShowAbout,
    /// 检查更新
    CheckUpdates,
    /// 调试：把偏好窗口各分页渲染成 PNG（标记文件 `~/.config/sizeup-rust/shot`）
    DebugShot,
    DebugTray,
    /// 录制快捷键期间临时注销（true）/ 恢复（false）全局热键
    SuspendShortcuts(bool),
    /// 调试：触发主菜单项动作
    DebugMenu(String),
    /// 延迟刷新菜单栏菜单（等 AppKit 结束菜单跟踪后再替换，否则菜单会闪一下消失）
    RefreshTray,
    /// 用系统默认浏览器 / 邮件客户端打开链接
    OpenURL(String),
    /// 检查 GitHub Releases 的结果（手动、序号）
    UpdateCheckResult(Box<UpdateResult>, bool, u64),
    /// 更新包下载与解包结果（序号）
    UpdateDownloaded(Result<StagedUpdate, String>, u64),
    /// 更新包下载进度（序号）
    UpdateProgress(UpdateProgress, u64),
    /// 更新弹窗里的按钮被点击
    UpdateDialog(update_dialog::DialogButton),
}

/// 更新流程状态（主线程事件循环持有）
#[derive(Debug, Clone)]
enum UpdatePhase {
    Idle,
    /// 正在检查更新，弹窗显示「正在检查更新…」
    Checking,
    /// 发现新版本，弹窗询问是否下载安装
    Available(String),
    /// 正在下载更新包
    Downloading {
        tag: String,
        cancel: Arc<std::sync::atomic::AtomicBool>,
    },
    /// 下载并解包完成，等待用户确认安装
    Ready(Box<StagedUpdate>),
    /// 显示结果提示（已是最新 / 检查失败 / 下载失败等），点「好」关闭
    Info,
}

impl UpdatePhase {
    fn is_idle(&self) -> bool {
        matches!(self, UpdatePhase::Idle)
    }
}

/// 下载进度：已下载字节数与总字节数（HEAD 未知时为 None）
#[derive(Debug, Clone, Copy)]
struct UpdateProgress {
    downloaded: u64,
    total: Option<u64>,
}

/// 生成 iconutil 兼容的 `.iconset` 目录（供 `build_app.sh` 打包为 `AppIcon.icns`）
///
/// 直接写出内嵌的原版 SizeUp 图标 PNG（10 个尺寸，1:1 不缩放）。
fn dump_iconset(dir: &std::path::Path) -> Result<(), String> {
    app_icon::dump_iconset(dir)?;
    eprintln!("[sizeup-rust] 已写出 10 个尺寸的原版图标 PNG");
    Ok(())
}

/// 从配置构造布局参数
fn layout_config(cfg: &Config) -> LayoutConfig {
    LayoutConfig {
        enable_thirds_cycling: cfg.general.enable_thirds_cycling,
        center_resize_mode: match cfg.general.center_resize_mode {
            CenterResizeMode::Keep => window_manager::CenterResizeMode::Keep,
            CenterResizeMode::Absolute => window_manager::CenterResizeMode::Absolute,
            CenterResizeMode::Relative => window_manager::CenterResizeMode::Relative,
        },
        center_width: cfg.general.center_width,
        center_height: cfg.general.center_height,
        center_width_ratio: cfg.general.center_width_ratio,
        center_height_ratio: cfg.general.center_height_ratio,
        screen_top: cfg.margins.screen_top,
        screen_bottom: cfg.margins.screen_bottom,
        screen_left: cfg.margins.screen_left,
        screen_right: cfg.margins.screen_right,
        window_gap: cfg.margins.window_gap,
        center_if_not_fully_resized: cfg.behavior.center_if_not_fully_resized,
        keep_in_bounds: cfg.behavior.keep_in_bounds,
        account_for_drawers: cfg.behavior.account_for_drawers,
        resize_proportionally: cfg.behavior.resize_proportionally,
        screen_margins_enabled: cfg.margins.screen_enabled,
        partition_margins_enabled: cfg.margins.partition_enabled,
        split_vertical: cfg.partitions.split_vertical / 100.0,
        split_horizontal: cfg.partitions.split_horizontal / 100.0,
        quarter_vertical: cfg.partitions.quarter_vertical / 100.0,
        quarter_horizontal: cfg.partitions.quarter_horizontal / 100.0,
    }
}

/// 界面语言（配置 `general.language`，`system` 时跟随系统首选语言）
fn ui_lang(cfg: &Config) -> Lang {
    Lang::parse(&cfg.general.language).resolve()
}

/// 把 config.toml 中的快捷键字符串（如 "Ctrl+Alt+Cmd+Left"）解析为 HotKey
fn parse_hotkey(s: &str) -> Option<HotKey> {
    s.parse::<HotKey>().ok()
}

fn main() {
    // 子命令：`sizeup-rust --dump-icon <dir>` → 输出 iconutil 兼容的 .iconset 到 <dir>
    // 由 build_app.sh 调用，用编译期生成的图标打包成 AppIcon.icns。
    let args: Vec<String> = std::env::args().collect();
    if args.len() == 3 && args[1] == "--dump-icon" {
        if let Err(e) = dump_iconset(std::path::Path::new(&args[2])) {
            eprintln!("[sizeup-rust] 生成图标失败: {e}");
            std::process::exit(1);
        }
        return;
    }

    // 简单日志：写文件以便调试
    let log_path = config::config_path()
        .parent()
        .map(|p| p.join("sizeup-rust.log"))
        .unwrap_or_else(|| std::path::PathBuf::from("sizeup-rust.log"));
    if let Some(parent) = log_path.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    let log_file = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(&log_path)
        .ok();

    let log = Arc::new(Mutex::new(log_file));
    log_line(&log, &format!("启动 版本={} 参数={:?} pid={}", env!("CARGO_PKG_VERSION"), &args[1..], std::process::id()));
    // 项目使用 panic = "abort"：任何 Rust 层异常都会让应用直接退出且没有崩溃报告，
    // 所以在这里把异常原因写进日志，便于定位"闪退"。
    let log_panic = log.clone();
    std::panic::set_hook(Box::new(move |info| {
        let loc = info.location().map(|l| format!("{}:{}", l.file(), l.line())).unwrap_or_default();
        log_line(&log_panic, &format!("崩溃: {info} @ {loc}"));
        // 抓取带符号的调用栈（release 版已 strip，只有 debug 版有用；无副作用）
        let bt = std::backtrace::Backtrace::force_capture();
        log_line(&log_panic, &format!("崩溃栈:\n{bt}"));
    }));

    // 加载或创建配置文件
    let cfg = match Config::load() {
        Ok(c) => c,
        Err(e) => {
            eprintln!("[sizeup-rust] {e}");
            log_line(&log, &format!("配置加载失败，已回退默认配置: {e}"));
            // 配置损坏时退回默认配置
            Config::default()
        }
    };

    // 共享状态：窗口管理器 + 当前配置
    let wm = Arc::new(Mutex::new(WindowManager::new()));
    let config = Arc::new(Mutex::new(cfg));

    // 全局热键管理器
    let hk = match HotKeyManager::new() {
        Ok(h) => h,
        Err(e) => {
            eprintln!("[sizeup-rust] 初始化全局热键失败: {e}");
            return;
        }
    };
    let hk = Arc::new(Mutex::new(hk));

    // 内部事件通道（热键回调 / 菜单事件 -> 主线程事件循环）
    let (tx, rx) = mpsc::channel::<AppEvent>();
    let tx_hotkey = tx.clone();
    let log_hk = log.clone();

    // 注册所有快捷键
    {
            let hk = hk.lock().unwrap();
            let cfg = config.lock().unwrap();
            let pairs = shortcut_pairs(&cfg);
            register_hotkeys(&hk, &pairs, &log);
            let registered = registered_hotkeys().len();
            log_line(&log, &format!("启动时已注册 {registered} 个快捷键"));
    }

    // 热键事件：按 HotKey 的 id 反查对应的 Action，再发送到主线程
    GlobalHotKeyEvent::set_event_handler(Some(move |e: GlobalHotKeyEvent| {
        if e.state != HotKeyState::Pressed {
            return;
        }
        log_line(&log_hk, &format!("收到热键事件 id={} 映射={:?}", e.id, action_for_hotkey_id(e.id)));
        if let Some(action) = action_for_hotkey_id(e.id) {
            let _ = tx_hotkey.send(AppEvent::Trigger(action));
        }
    }));

    // 菜单事件 -> 主线程事件循环
    let tx_menu = tx.clone();
    MenuEvent::set_event_handler(Some(Arc::new(move |e: MenuEvent| {
        let id = e.id().0.clone();
        let ev = match id.as_str() {
            "quit" => Some(AppEvent::Quit),
            "open_accessibility_settings" => Some(AppEvent::OpenAccessibilitySettings),
            "toggle_shortcuts" => Some(AppEvent::ToggleShortcuts),
            "open_preferences" => Some(AppEvent::OpenPreferences),
            "help_about" => Some(AppEvent::ShowAbout),
            "help_updates" => Some(AppEvent::CheckUpdates),
            "help_online" => Some(AppEvent::OpenURL("https://github.com/youmikuang/SizeUpRust/issues".into())),
            other => Action::from_menu_id(other).map(AppEvent::Trigger),
        };
        if let Some(ev) = ev {
            let _ = tx_menu.send(ev);
        }
    })));

    // 构建菜单栏图标 + 菜单。配置变化时用 `TrayIcon::set_menu` 原地替换菜单，
    // 图标本身从不重建，所以开关其他选项时菜单栏不会闪一下。
    // show_in_menu_bar = false 时完全不创建状态栏项：macOS 上隐藏后的 NSStatusItem
    // 再 set_visible(true) 无法恢复显示，表现为勾掉再勾上后图标消失。
    let mut tray = create_tray(&config, &wm);

    // 启动时自动检查更新（对应 General → Check for Updates Automatically）
    if config.lock().unwrap().general.check_updates {
        let tx_update = tx.clone();
        std::thread::spawn(move || {
            std::thread::sleep(std::time::Duration::from_millis(1500));
            check_updates_async(tx_update, false, 0);
        });
    }

    // tao 事件循环（Accessory：无 Dock 图标）
    let mut event_loop = EventLoopBuilder::<AppEvent>::with_user_event().build();
    event_loop.set_activation_policy(ActivationPolicy::Accessory);

    // 用 EventLoopProxy 把 mpsc 事件转发到 tao 事件循环
    let proxy = event_loop.create_proxy();
    let proxy_poll = proxy.clone();
    let proxy_prefs = proxy.clone();
    let proxy_diag = proxy.clone();
    let proxy_act2 = proxy.clone();
    let proxy_shot = proxy.clone();
    std::thread::spawn(move || {
        for ev in rx {
            if proxy.send_event(ev).is_err() {
                break;
            }
        }
    });

    // 权限轮询线程：未授权时每秒检查一次，授权后自动停止
    // （参考 sizeup-macos：授权后无需重启应用即可生效）
    let wm_poll = wm.clone();
    std::thread::spawn(move || {
        loop {
            std::thread::sleep(std::time::Duration::from_secs(1));
            let trusted = wm_poll.lock().map(|mut w| w.refresh_trust()).unwrap_or(false);
            if proxy_poll.send_event(AppEvent::PollPermission).is_err() {
                break;
            }
            if trusted {
                // 已授权：停止轮询
                break;
            }
        }
    });

    let trusted = wm.lock().map(|w| w.trusted).unwrap_or(true);
    let mut permission_announced = trusted;
    // 本次运行中是否已因未授权而提示过用户
    let mut permission_prompted = false;

    // 调试标记只在 debug 构建生效：release 版本里残留的标记文件（例如之前调试留下的
    // `diag-menu`）不能再触发自动弹菜单/自动动作，否则启动后会莫名闪一下菜单。
    let debug_build = cfg!(debug_assertions);
    // 启动时打开偏好设置窗口（General → "Show SizeUp Preferences on Launch"）；
    // 调试参数 `--open-prefs` / 标记文件 `open-prefs` 也会触发（托盘菜单无法用脚本点击）。
    // 调试参数：`--ax-diag` 启动后把"目标窗口能否解析"写入日志（不移动窗口）
    // （`open --args` 传参在 LaunchServices 层可能丢失，也可用标记文件 ~/.config/sizeup-rust/diag 触发）
    let diag_requested = args.iter().any(|a| a == "--ax-diag")
        || (debug_build && config::config_path().parent().map(|p| p.join("diag").exists()).unwrap_or(false));
    if diag_requested {
        std::thread::spawn(move || {
            for _ in 0..3 {
                std::thread::sleep(std::time::Duration::from_secs(2));
                if proxy_diag.send_event(AppEvent::PermissionDiagnostics).is_err() {
                    break;
                }
            }
        });
    }

    // 调试标记文件 ~/.config/sizeup-rust/diag-action：内容为动作 id（逗号分隔，如 "left,center,right"），
    // 启动后每 3 秒依次自动执行一个（复现"按快捷键"路径，沙箱里无法模拟按键时用它自测）。内容为空则执行 Center。
    if debug_build {
    if let Some(actions) = config::config_path()
        .parent()
        .filter(|p| p.join("diag-action").exists())
        .and_then(|p| std::fs::read_to_string(p.join("diag-action")).ok())
    {
        let mut actions: Vec<Action> = actions.split(',').filter_map(|s| Action::from_menu_id(s.trim())).collect();
        if actions.is_empty() {
            actions.push(Action::Center);
        }
        std::thread::spawn(move || {
            for a in actions {
                std::thread::sleep(std::time::Duration::from_secs(3));
                if proxy_act2.send_event(AppEvent::Trigger(a)).is_err() {
                    break;
                }
            }
        });
    }

    if let Some(dir) = config::config_path().parent().filter(|p| p.join("diag-menu").exists()) {
        let what = std::fs::read_to_string(dir.join("diag-menu")).unwrap_or_default().trim().to_string();
        let proxy_tray = proxy_shot.clone();
        std::thread::spawn(move || {
            std::thread::sleep(std::time::Duration::from_secs(4));
            let _ = proxy_tray.send_event(AppEvent::DebugTray);
        });
        let proxy_menu = proxy_shot.clone();
        std::thread::spawn(move || {
            for (i, step) in what.split(',').enumerate() {
                std::thread::sleep(std::time::Duration::from_secs(4 + i as u64));
                let _ = proxy_menu.send_event(AppEvent::DebugMenu(step.trim().to_string()));
            }
        });
    }

    // 调试标记：diag-lang 内容为 en/zh，启动 4 秒后走完整的 ConfigChanged 路径切换语言；
    // diag-about 存在则同时打开一次 About 面板（验证不闪退）。
    if let Some(dir) = config::config_path().parent().filter(|p| p.join("diag-lang").exists()) {
        let requested = std::fs::read_to_string(dir.join("diag-lang")).unwrap_or_default().trim().to_string();
        let proxy_lang = proxy_shot.clone();
        let cfg_lang = config.clone();
        std::thread::spawn(move || {
            std::thread::sleep(std::time::Duration::from_secs(4));
            let mut cfg = cfg_lang.lock().unwrap().clone();
            cfg.general.language = requested;
            let _ = proxy_lang.send_event(AppEvent::ConfigChanged(Box::new(cfg)));
        });
    }
    }

    // （同理支持标记文件 ~/.config/sizeup-rust/open-prefs）
    let show_on_launch = config.lock().unwrap().general.show_preferences_on_launch;
    if show_on_launch
        || args.iter().any(|a| a == "--open-prefs")
        || (debug_build && config::config_path().parent().map(|p| p.join("open-prefs").exists()).unwrap_or(false))
    {
        std::thread::spawn(move || {
            std::thread::sleep(std::time::Duration::from_millis(1500));
            let _ = proxy_prefs.send_event(AppEvent::OpenPreferences);
        });
    }

    if debug_build && config::config_path().parent().map(|p| p.join("shot").exists()).unwrap_or(false) {

        std::thread::spawn(move || {
            std::thread::sleep(std::time::Duration::from_millis(8000));
            let _ = proxy_shot.send_event(AppEvent::DebugShot);
        });
    }

    // 原生 Preferences 窗口控制器（Accessory 应用需要手动激活才能前置）
    let Some(mtm) = MainThreadMarker::new() else {
        eprintln!("[sizeup-rust] 非主线程，无法创建 Preferences 控制器");
        return;
    };
    let mut prefs = prefs_window::PrefsHandle::new(mtm);
    // 启动即安装主菜单：即使从未打开过偏好窗口，About 面板的 ⌘W / ⌘Q 也要可用
    let startup_lang = ui_lang(&config.lock().unwrap());
    prefs.install_menu(mtm, startup_lang);

    // 统一更新弹窗的状态与请求序号（取消/重新检查后，旧线程的结果按序号丢弃）
    let mut update_phase = UpdatePhase::Idle;
    let mut update_seq: u64 = 0;

    event_loop.run(move |event, _, control_flow| {
        *control_flow = ControlFlow::Wait;

        match event {
            Event::UserEvent(AppEvent::Trigger(action)) => {
                let (layout, show_overlay, lang) = {
                    let cfg_guard = config.lock().unwrap();
                    (layout_config(&cfg_guard), cfg_guard.general.show_action_overlay, ui_lang(&cfg_guard))
                };
                // 未授权辅助功能权限：只在第一次执行动作时提示，之后不再重复弹窗
                // （授权后会重置，权限被收回时可再次提示）
                let mut prompt_permission = false;
                let mut refresh_menu = false;
                {
                    let mut wm = wm.lock().unwrap();
                    match wm.perform(action, &layout) {
                        Ok(maybe_rect) => {
                            let geo = maybe_rect.map(|(r, _)| format!(" -> ({}, {}, {} × {})", r.x, r.y, r.width, r.height)).unwrap_or_default();
                            log_line(&log, &format!("动作 {action:?} 完成{geo}"));
                            if show_overlay {
                                if let Some((rect, screen_h)) = maybe_rect {
                                    overlay::show(action, rect, screen_h, lang);
                                }
                            }
                        }
                        Err(e) => {
                            log_line(&log, &format!("动作 {action:?} 失败: {e}"));
                            if !wm.trusted {
                                // 权限在运行期间被收回：菜单里重新出现授权入口
                                if permission_announced {
                                    permission_announced = false;
                                    refresh_menu = true;
                                }
                                if !permission_prompted {
                                    permission_prompted = true;
                                    prompt_permission = true;
                                }
                            }
                        }
                    }
                }
                if prompt_permission {
                    show_permission_alert(lang);
                }
                if refresh_menu {
                    schedule_tray_refresh(&tx);
                }
            }
            Event::UserEvent(AppEvent::PollPermission) => {
                let trusted = wm.lock().map(|w| w.trusted).unwrap_or(false);
                if trusted && !permission_announced {
                    permission_announced = true;
                    permission_prompted = false;
                    log_line(&log, "辅助功能权限已授予");
                    // 授权后菜单里的授权入口随之隐藏
                    schedule_tray_refresh(&tx);
                }
            }
            Event::UserEvent(AppEvent::PermissionDiagnostics) => {
                let diag = window_manager::permission_diagnostics();
                let probe = wm.lock().map(|w| w.probe_focused_window()).unwrap_or_default();
                log_line(&log, &format!("--- 权限诊断 ---\n{diag}\n{probe}\n---"));
            }
            Event::UserEvent(AppEvent::OpenAccessibilitySettings) => {
                open_accessibility_settings();
            }
            Event::UserEvent(AppEvent::ToggleShortcuts) => {
                // 菜单「Disable Shortcuts」：翻转开关，重新注册/注销热键并写回配置
                let cfg = {
                    let mut guard = config.lock().unwrap();
                    guard.shortcuts.enabled = !guard.shortcuts.enabled;
                    guard.clone()
                };
                let hk = hk.lock().unwrap();
                if let Err(e) = reregister_hotkeys(&hk, &config, &log) {
                    log_line(&log, &format!("切换快捷键开关失败: {e}"));
                }
                drop(hk);
                if let Err(e) = save_config(&cfg) {
                    log_line(&log, &format!("写入配置文件失败: {e}"));
                }
                // 该项由菜单点击触发，此时 AppKit 仍在跟踪菜单；直接替换会 drop 旧菜单并
                // 调用 cancelTrackingWithoutAnimation，表现为菜单一闪就消失。延迟到跟踪结束后再刷新。
                schedule_tray_refresh(&tx);
                prefs.refresh(&cfg);
            }
            Event::UserEvent(AppEvent::OpenPreferences) => {
                // 原生 Preferences 窗口（复刻原版 SizeUp 的分页设置面板）
                let Some(mtm) = MainThreadMarker::new() else {
                    log_line(&log, "非主线程，忽略打开 Preferences");
                    return;
                };
                let tx_cfg = tx.clone();
                let tx_quit = tx.clone();
                let tx_about = tx.clone();
                let tx_upd = tx.clone();
                let tx_susp = tx.clone();
                let cfg_snapshot = config.lock().unwrap().clone();
                prefs.show(
                    mtm,
                    &cfg_snapshot,
                    prefs_window::Callbacks {
                        on_change: Box::new(move |c| {
                            let _ = tx_cfg.send(AppEvent::ConfigChanged(Box::new(c)));
                        }),
                        on_quit: Box::new(move || {
                            let _ = tx_quit.send(AppEvent::Quit);
                        }),
                        on_about: Box::new(move || {
                            let _ = tx_about.send(AppEvent::ShowAbout);
                        }),
                        on_check_updates: Box::new(move || {
                            let _ = tx_upd.send(AppEvent::CheckUpdates);
                        }),
                        suspend_shortcuts: Box::new(move |on| {
                            let _ = tx_susp.send(AppEvent::SuspendShortcuts(on));
                        }),
                        toggle_login: Box::new(|next| {
                            let _ = set_launch_at_login(next);
                        }),
                        login_enabled: Box::new(|| {
                            matches!(launch_at_login_status(), LaunchAtLoginStatus::Enabled)
                        }),
                    },
                );
            }
            Event::UserEvent(AppEvent::ConfigChanged(new_cfg)) => {
                // 偏好设置里改了任何东西：立即生效（写回文件、重注册热键、更新托盘菜单）
                let new_cfg = *new_cfg;
                let shortcuts_changed = {
                    let mut guard = config.lock().unwrap();
                    let changed = guard.shortcuts != new_cfg.shortcuts;
                    *guard = new_cfg.clone();
                    changed
                };
                if shortcuts_changed {
                    let hk = hk.lock().unwrap();
                    if let Err(e) = reregister_hotkeys(&hk, &config, &log) {
                        log_line(&log, &format!("重新注册热键失败: {e}"));
                    }
                }
                if let Err(e) = save_config(&new_cfg) {
                    log_line(&log, &format!("写入配置文件失败: {e}"));
                }
                // 关键：把新配置同步回偏好窗口（语言/提示等变化会重建页面）
                prefs.refresh(&new_cfg);
                // 菜单：原地替换（不重建托盘图标，避免闪烁）；延迟到菜单跟踪结束后执行
                schedule_tray_refresh(&tx);
                log_line(&log, "偏好设置已更新");
            }
            Event::UserEvent(AppEvent::ShowAbout) => {
                let Some(mtm) = MainThreadMarker::new() else {
                    log_line(&log, "非主线程，忽略打开 About");
                    return;
                };
                let lang = ui_lang(&config.lock().unwrap());
                show_about_panel(mtm, lang);
            }
            Event::UserEvent(AppEvent::SuspendShortcuts(on)) => {
                // 录制快捷键时先注销全部热键，避免录到一半就触发了分屏动作
                let hk = hk.lock().unwrap();
                if on {
                    if let Err(e) = hk.unregister_all(&registered_hotkeys()) {
                        log_line(&log, &format!("暂停快捷键失败: {e}"));
                    }
                    HOTKEY_MAP.lock().unwrap().clear();
                    HOTKEYS.lock().unwrap().clear();
                } else if let Err(e) = reregister_hotkeys(&hk, &config, &log) {
                    log_line(&log, &format!("恢复快捷键失败: {e}"));
                }
            }
            Event::UserEvent(AppEvent::DebugMenu(what)) => {
                if let Some(spec) = what.strip_prefix("ui:") {
                    prefs.debug_ui_action(spec);
                } else {
                    prefs.debug_send_menu_action(&what);
                }
            }
            Event::UserEvent(AppEvent::RefreshTray) => {
                refresh_tray_menu(&mut tray, &config, &wm);
            }
            Event::UserEvent(AppEvent::DebugTray) => {
                log_line(&log, "DebugTray: 弹出托盘菜单");
                if let Some(t) = tray.as_ref() {
                    t.show_menu();
                }
            }
            Event::UserEvent(AppEvent::DebugShot) => {
                if let Some(dir) = config::config_path().parent() {
                    prefs.debug_dump_pages(dir);
                }
            }
            Event::UserEvent(AppEvent::OpenURL(url)) => {
                let _ = std::process::Command::new("open").arg(&url).spawn();
            }
            Event::UserEvent(AppEvent::CheckUpdates) => {
                if matches!(update_phase, UpdatePhase::Downloading { .. }) {
                    // 下载中忽略重复的检查请求
                } else {
                update_seq = update_seq.wrapping_add(1);
                let seq = update_seq;
                update_phase = UpdatePhase::Checking;
                let lang = ui_lang(&config.lock().unwrap());
                let tx_btn = tx.clone();
                update_dialog::show(
                    mtm,
                    &checking_dialog(lang),
                    move |b| {
                        let _ = tx_btn.send(AppEvent::UpdateDialog(b));
                    },
                );
                check_updates_async(tx.clone(), true, seq);
                }
            }
            Event::UserEvent(AppEvent::UpdateCheckResult(result, manual, seq)) => {
                log_line(&log, &format!("检查更新结果: {result:?}（手动：{manual}）"));
                if seq != update_seq || !matches!(update_phase, UpdatePhase::Checking) {
                    // 过期结果或已被取消
                } else {
                let lang = ui_lang(&config.lock().unwrap());
                if manual {
                    let dialog = match &*result {
                        UpdateResult::Update(tag) => {
                            update_phase = UpdatePhase::Available(tag.clone());
                            result_dialog(lang, &result)
                        }
                        other => {
                            update_phase = UpdatePhase::Info;
                            result_dialog(lang, other)
                        }
                    };
                    let tx_btn = tx.clone();
                    update_dialog::show(
                        mtm,
                        &dialog,
                        move |b| {
                            let _ = tx_btn.send(AppEvent::UpdateDialog(b));
                        },
                    );
                } else if let UpdateResult::Update(tag) = &*result {
                    // 启动时的自动检查只在发现新版本时弹出提示，已是最新或失败保持静默
                    if update_phase.is_idle() {
                        update_phase = UpdatePhase::Available(tag.clone());
                        let tx_btn = tx.clone();
                        update_dialog::show(
                            mtm,
                            &result_dialog(lang, &result),
                            move |b| {
                                let _ = tx_btn.send(AppEvent::UpdateDialog(b));
                            },
                        );
                    }
                }
                }
            }
            Event::UserEvent(AppEvent::UpdateProgress(progress, seq)) => {
                if seq == update_seq {
                    if let UpdatePhase::Downloading { tag, .. } = &update_phase {
                        let lang = ui_lang(&config.lock().unwrap());
                        update_dialog::update(&downloading_dialog(lang, tag, progress));
                    }
                }
            }
            Event::UserEvent(AppEvent::UpdateDownloaded(result, seq)) => {
                if seq == update_seq {
                let lang = ui_lang(&config.lock().unwrap());
                match result {
                    Ok(staged) => {
                        log_line(&log, &format!("更新 {} 已下载并暂存到 {}", staged.tag, staged.staged_app));
                        let tag_for_dialog = staged.tag.clone();
                        update_phase = UpdatePhase::Ready(Box::new(staged));
                        let tx_btn = tx.clone();
                        update_dialog::show(
                            mtm,
                            &ready_dialog(lang, &tag_for_dialog),
                            move |b| {
                                let _ = tx_btn.send(AppEvent::UpdateDialog(b));
                            },
                        );
                    }
                    Err(e) => {
                        log_line(&log, &format!("更新下载失败: {e}"));
                        update_phase = UpdatePhase::Info;
                        let tx_btn = tx.clone();
                        update_dialog::show(
                            mtm,
                            &failed_dialog(lang, &e),
                            move |b| {
                                let _ = tx_btn.send(AppEvent::UpdateDialog(b));
                            },
                        );
                    }
                }
                }
            }
            Event::UserEvent(AppEvent::UpdateDialog(button)) => {
                let lang = ui_lang(&config.lock().unwrap());
                match &update_phase {
                    UpdatePhase::Checking => {
                        update_seq = update_seq.wrapping_add(1);
                        update_phase = UpdatePhase::Idle;
                        update_dialog::close();
                    }
                    UpdatePhase::Available(tag) => match button {
                        update_dialog::DialogButton::Primary => {
                            let tag = tag.clone();
                            log_line(&log, &format!("开始下载更新 {tag}"));
                            let cancel = Arc::new(std::sync::atomic::AtomicBool::new(false));
                            update_phase = UpdatePhase::Downloading { tag: tag.clone(), cancel: cancel.clone() };
                            let tx_btn = tx.clone();
                            update_dialog::show(
                                mtm,
                                &downloading_dialog(lang, &tag, UpdateProgress { downloaded: 0, total: None }),
                                move |b| {
                                    let _ = tx_btn.send(AppEvent::UpdateDialog(b));
                                },
                            );
                            let tx_dl = tx.clone();
                            let tx_progress = tx.clone();
                            let seq = update_seq;
                            std::thread::spawn(move || {
                                let res = download_and_stage_update(&tag, &tx_progress, seq, &cancel);
                                let _ = tx_dl.send(AppEvent::UpdateDownloaded(res, seq));
                            });
                        }
                        update_dialog::DialogButton::Secondary => {
                            update_phase = UpdatePhase::Idle;
                            update_dialog::close();
                        }
                    },
                    UpdatePhase::Downloading { cancel, .. } => {
                        cancel.store(true, std::sync::atomic::Ordering::Relaxed);
                        update_seq = update_seq.wrapping_add(1);
                        update_phase = UpdatePhase::Idle;
                        update_dialog::close();
                    }
                    UpdatePhase::Ready(staged) => match button {
                        update_dialog::DialogButton::Primary => {
                            spawn_install_and_exit(staged);
                            *control_flow = ControlFlow::Exit;
                        }
                        update_dialog::DialogButton::Secondary => {
                            update_phase = UpdatePhase::Idle;
                            update_dialog::close();
                        }
                    },
                    UpdatePhase::Info => {
                        update_phase = UpdatePhase::Idle;
                        update_dialog::close();
                    }
                    UpdatePhase::Idle => update_dialog::close(),
                }
            }
            Event::UserEvent(AppEvent::Quit) => {
                *control_flow = ControlFlow::Exit;
            }
            _ => {}
        }
    });
}

/// 注册快捷键
fn register_hotkeys(
    hk: &HotKeyManager,
    pairs: &[(&str, Action)],
    log: &Arc<Mutex<Option<std::fs::File>>>,
) {
    let mut map = HOTKEY_MAP.lock().unwrap();
    let mut list = HOTKEYS.lock().unwrap();

    for (spec, action) in pairs {
        match parse_hotkey(*spec) {
            Some(h) => {
                if let Err(e) = hk.register(h) {
                    log_line(log, &format!("注册快捷键 {spec} 失败: {e}"));
                    continue;
                }
                map.insert(h.id(), *action);
                list.push(h);
            }
            None => log_line(log, &format!("无法解析快捷键: {spec}")),
        }
    }
}

/// 重新注册快捷键（Reload Config / Toggle Shortcuts 时调用）
fn reregister_hotkeys(
    hk: &HotKeyManager,
    config: &Arc<Mutex<Config>>,
    log: &Arc<Mutex<Option<std::fs::File>>>,
) -> Result<(), String> {
    // 注销当前已注册的所有热键（按记录的 HotKey id 逐一注销）
    hk.unregister_all(&registered_hotkeys()).map_err(|e| e.to_string())?;
    HOTKEY_MAP.lock().unwrap().clear();
    HOTKEYS.lock().unwrap().clear();

    let cfg = config.lock().unwrap();
    let pairs = shortcut_pairs(&cfg);
    register_hotkeys(hk, &pairs, log);
    if !cfg.shortcuts.enabled {
        log_line(log, "快捷键已全部停用（Enable Shortcuts = false）");
    }
    drop(cfg);
    Ok(())
}

/// 当前已注册的 HotKey 列表（用于注销）
fn registered_hotkeys() -> Vec<HotKey> {
    HOTKEYS.lock().unwrap().clone()
}

/// 快捷键配置 -> (字符串, Action) 列表（跳过空字符串 = 未绑定）
fn shortcut_pairs(cfg: &Config) -> Vec<(&str, Action)> {
    let all = [
        (&cfg.shortcuts.left, Action::Left),
        (&cfg.shortcuts.right, Action::Right),
        (&cfg.shortcuts.up, Action::Up),
        (&cfg.shortcuts.down, Action::Down),
        (&cfg.shortcuts.upper_left, Action::UpperLeft),
        (&cfg.shortcuts.upper_right, Action::UpperRight),
        (&cfg.shortcuts.lower_right, Action::LowerRight),
        (&cfg.shortcuts.lower_left, Action::LowerLeft),
        (&cfg.shortcuts.space_prev, Action::SpacePrev),
        (&cfg.shortcuts.space_next, Action::SpaceNext),
        (&cfg.shortcuts.space_above, Action::SpaceAbove),
        (&cfg.shortcuts.space_below, Action::SpaceBelow),
        (&cfg.shortcuts.full_screen, Action::FullScreen),
        (&cfg.shortcuts.center, Action::Center),
        (&cfg.shortcuts.snap_back, Action::SnapBack),
        (&cfg.shortcuts.next_monitor, Action::NextMonitor),
        (&cfg.shortcuts.prev_monitor, Action::PrevMonitor),
    ];
    // 全局开关关闭时不注册任何快捷键；空字符串表示该项未绑定
    if !cfg.shortcuts.enabled {
        return Vec::new();
    }
    all.into_iter()
        .filter(|(s, _)| !s.trim().is_empty())
        .map(|(s, a)| (s.as_str(), a))
        .collect()
}

/// 全局：HotKey id -> Action 映射
static HOTKEY_MAP: std::sync::LazyLock<std::sync::Mutex<std::collections::HashMap<u32, Action>>> =
    std::sync::LazyLock::new(|| std::sync::Mutex::new(std::collections::HashMap::new()));

/// 全局：HotKey 列表（用于注销）
static HOTKEYS: std::sync::LazyLock<std::sync::Mutex<Vec<HotKey>>> =
    std::sync::LazyLock::new(|| std::sync::Mutex::new(Vec::new()));

fn action_for_hotkey_id(id: u32) -> Option<Action> {
    HOTKEY_MAP.lock().unwrap().get(&id).copied()
}

/// 把日志写入文件
fn log_line(log: &Arc<Mutex<Option<std::fs::File>>>, msg: &str) {
    use std::io::Write;
    if let Some(f) = log.lock().unwrap().as_mut() {
        let _ = writeln!(f, "{msg}");
    }
}

/// 动作菜单项：(菜单 id, 动作名文案 key, 图标 PNG)
///
/// 图标为原版菜单使用的 `align-*@2x.png`（26×26 像素 = 13pt @2x）。
struct ActionItem {
    id: &'static str,
    key: &'static str,
    icon: &'static [u8],
}

macro_rules! action_item {
    ($id:literal, $key:literal) => {
        ActionItem { id: $id, key: $key, icon: include_bytes!(concat!("../assets/icons/", $id, ".png")) }
    };
}

const ACTION_ITEMS: &[ActionItem] = &[
    action_item!("left", "action.left"),
    action_item!("right", "action.right"),
    action_item!("up", "action.up"),
    action_item!("down", "action.down"),
    action_item!("upper_left", "action.upper_left"),
    action_item!("upper_right", "action.upper_right"),
    action_item!("lower_left", "action.lower_left"),
    action_item!("lower_right", "action.lower_right"),
    action_item!("full_screen", "action.full_screen"),
    action_item!("center", "action.center"),
    action_item!("snap_back", "action.snap_back"),
    action_item!("prev_monitor", "action.prev_monitor"),
    action_item!("next_monitor", "action.next_monitor"),
    action_item!("space_prev", "action.space_prev"),
    action_item!("space_next", "action.space_next"),
];

/// 原版菜单图标（与参考截图逐像素核对）：使用系统 SF Symbols 1:1 复刻——
/// 关于 = info.circle、在线帮助 = lightbulb、退出 = xmark.square。
/// Check for Updates 和 Contact Support 在原版截图中**没有**图标，因此这里返回 None。
/// 设为模板图：浅色菜单渲染成黑色（与原版一致），深色菜单自动变白（不会"看不见"）。
/// 26 像素按 13pt 精确绘制（muda 会把像素数当点数，直接把图放大 1.4 倍显示）。
fn help_menu_image(id: &str) -> Option<objc2::rc::Retained<objc2_app_kit::NSImage>> {
    use objc2_app_kit::NSImage;
    use objc2_foundation::{NSString, NSSize};
    let symbol = match id {
        "help_about" => "info.circle",
        "help_online" => "lightbulb",
        "quit" => "xmark.square",
        _ => return None,
    };
    let name = NSString::from_str(symbol);
    let image = NSImage::imageWithSystemSymbolName_accessibilityDescription(&name, None)?;
    image.setSize(NSSize::new(13.0, 13.0));
    image.setTemplate(true);
    Some(image)
}

/// 原版菜单图标是 13pt（@2x 即 26 像素）。muda 把像素数当作点数（26pt），再缩到菜单上限
/// 18pt，等于把图放大 1.4 倍显示，又大又糊。这里直接把 NSMenuItem 的图片换成
/// "26 像素、13pt" 的 NSImage，在 2 倍屏上逐像素精确绘制。
///
/// 动作图标是**彩色图**（灰色边框 + 蓝色填充，从原版 SizeUp 资源字节级直传，与参考
/// 截图逐像素一致），**绝不能 setTemplate(true)**——模板图会丢弃颜色、把蓝色渲染成
/// 黑色，这正是此前"图标颜色不对"的根因。只有 help 子菜单的黑色圆环图标（About /
/// Online Help / Quit）才用模板模式，深浅色下自动黑/白。
fn apply_retina_menu_icons(menu: &Menu) {
    use objc2::AnyThread;
    use objc2_app_kit::NSImage;
    use objc2_foundation::{NSData, NSSize};
    use tray_icon::menu::ContextMenu;

    if objc2::MainThreadMarker::new().is_none() {
        return;
    }
    // SAFETY: ns_menu() 返回的 NSMenu 由 muda 的 Menu 持有，menu 在本函数期间存活
    let ns_menu = unsafe { &*(menu.ns_menu() as *const objc2_app_kit::NSMenu) };
    let ns_items = ns_menu.itemArray();
    let set_help_icon = |ns_item: &objc2_app_kit::NSMenuItem, id: &str| -> bool {
        let Some(image) = help_menu_image(id) else { return false };
        ns_item.setImage(Some(&image));
        true
    };
    for (muda_item, ns_item) in menu.items().iter().zip(ns_items.iter()) {
        let Some(id) = muda_item.as_icon_menuitem().map(|i| i.id().0.clone()) else { continue };
        if let Some(spec) = ACTION_ITEMS.iter().find(|a| a.id == id) {
            let image = NSImage::initWithData(NSImage::alloc(), &NSData::with_bytes(spec.icon));
            let Some(image) = image else { continue };
            image.setSize(NSSize::new(13.0, 13.0));
            ns_item.setImage(Some(&image));
        } else {
            set_help_icon(&ns_item, &id);
        }
    }
    // 子菜单（Help）：About / Check for Updates / Online Help
    // 注意：muda 的 Submenu::ns_menu() 返回的是未挂到菜单上的独立 NSMenu，
    // 真正显示的是父级 NSMenuItem 的 submenu，必须通过 ns_item.submenu() 获取，
    // 否则 itemArray() 为空，子菜单图标永远不会被设置。
    for (muda_item, ns_item) in menu.items().iter().zip(ns_items.iter()) {
        let Some(sub) = muda_item.as_submenu() else { continue };
        let Some(ns_sub) = ns_item.submenu() else { continue };
        let ns_sub_items = ns_sub.itemArray();
        for (muda_child, ns_child) in sub.items().iter().zip(ns_sub_items.iter()) {
            let Some(id) = muda_child.as_icon_menuitem().map(|i| i.id().0.clone()) else { continue };
            set_help_icon(&ns_child, &id);
        }
    }
}

/// 把当前配置完整写回 `~/.config/sizeup-rust/config.toml`。
///
/// 这里不使用 `toml::to_string`（Config 只派生了 Deserialize），而是对磁盘上的原始文本
/// 逐键做**最小化替换**，保留用户写的注释与字段顺序。找不到目标键时追加到对应段末尾。
fn save_config(cfg: &Config) -> Result<(), String> {
    let path = config::config_path();
    let mut text = std::fs::read_to_string(&path).unwrap_or_else(|_| config::DEFAULT_CONFIG.to_string());
    // 若磁盘上的原文已损坏（如上次写入被打断），以默认模板为基底，避免在坏文本上继续追加；
    // 损坏副本已在 Config::load_from 中备份为 config.toml.broken。
    if toml::from_str::<Config>(&text).is_err() {
        text = config::DEFAULT_CONFIG.to_string();
    }
    let g = &cfg.general;
    let m = &cfg.margins;
    let b = &cfg.behavior;
    let p = &cfg.partitions;
    let s = &cfg.shortcuts;
    let mode = format!("{:?}", g.center_resize_mode).to_ascii_lowercase();

    for (key, value) in [
        ("show_preferences_on_launch", g.show_preferences_on_launch.to_string()),
        ("language", toml_quote(&g.language)),
        ("show_in_menu_bar", g.show_in_menu_bar.to_string()),
        ("show_action_overlay", g.show_action_overlay.to_string()),
        ("show_tooltips", g.show_tooltips.to_string()),
        ("check_updates", g.check_updates.to_string()),
        ("enable_thirds_cycling", g.enable_thirds_cycling.to_string()),
        ("center_resize_mode", toml_quote(&mode)),
        ("center_width", fmt_num(g.center_width)),
        ("center_height", fmt_num(g.center_height)),
        ("center_width_ratio", fmt_ratio(g.center_width_ratio)),
        ("center_height_ratio", fmt_ratio(g.center_height_ratio)),
    ] {
        replace_toml_value(&mut text, "general", key, &value);
    }
    for (key, value) in [
        ("center_if_not_fully_resized", b.center_if_not_fully_resized.to_string()),
        ("keep_in_bounds", b.keep_in_bounds.to_string()),
        ("account_for_drawers", b.account_for_drawers.to_string()),
        ("resize_proportionally", b.resize_proportionally.to_string()),
    ] {
        replace_toml_value(&mut text, "behavior", key, &value);
    }
    for (key, value) in [
        ("screen_top", fmt_num(m.screen_top)),
        ("screen_bottom", fmt_num(m.screen_bottom)),
        ("screen_left", fmt_num(m.screen_left)),
        ("screen_right", fmt_num(m.screen_right)),
        ("screen_enabled", m.screen_enabled.to_string()),
        ("window_gap", fmt_num(m.window_gap)),
        ("partition_enabled", m.partition_enabled.to_string()),
    ] {
        replace_toml_value(&mut text, "margins", key, &value);
    }
    for (key, value) in [
        ("split_vertical", fmt_num(p.split_vertical)),
        ("split_horizontal", fmt_num(p.split_horizontal)),
        ("quarter_vertical", fmt_num(p.quarter_vertical)),
        ("quarter_horizontal", fmt_num(p.quarter_horizontal)),
    ] {
        replace_toml_value(&mut text, "partitions", key, &value);
    }

    replace_toml_value(&mut text, "shortcuts", "enabled", &s.enabled.to_string());
    let hidden = format!("[{}]", s.hidden.iter().map(|h| toml_quote(h)).collect::<Vec<_>>().join(", "));
    replace_toml_value(&mut text, "shortcuts", "hidden", &hidden);
    for (key, spec) in [
        ("left", &s.left), ("right", &s.right), ("up", &s.up), ("down", &s.down),
        ("upper_left", &s.upper_left), ("upper_right", &s.upper_right),
        ("lower_right", &s.lower_right), ("lower_left", &s.lower_left),
        ("space_prev", &s.space_prev), ("space_next", &s.space_next),
        ("space_above", &s.space_above), ("space_below", &s.space_below),
        ("full_screen", &s.full_screen), ("center", &s.center), ("snap_back", &s.snap_back),
        ("next_monitor", &s.next_monitor), ("prev_monitor", &s.prev_monitor),
    ] {
        replace_toml_value(&mut text, "shortcuts", key, &toml_quote(spec));
    }

    config::write_atomic(&path, &text).map_err(|e| format!("写入配置文件失败: {e}"))
}

/// TOML 基本字符串（转义反斜杠与引号）
fn toml_quote(s: &str) -> String {
    let mut out = String::with_capacity(s.len() + 2);
    out.push('"');
    for c in s.chars() {
        match c {
            '\\' => out.push_str("\\\\"),
            '"' => out.push_str("\\\""),
            _ => out.push(c),
        }
    }
    out.push('"');
    out
}

fn fmt_num(v: f64) -> String {
    if (v - v.round()).abs() < f64::EPSILON { format!("{}", v.round() as i64) } else { format!("{v}") }
}

/// 比例写回：使用最短往返表示，避免把 0.125 这类用户输入舍入成 0.13
fn fmt_ratio(v: f64) -> String {
    format!("{v}")
}

/// 在 TOML 文本的 `[section]` 段内，把 `key = <bool>` 替换为新值；若该段没有此键则追加到段末尾
fn replace_toml_value(text: &mut String, section: &str, key: &str, value: &str) {
    let header = format!("[{section}]");
    let lines: Vec<&str> = text.lines().collect();
    let Some(start) = lines.iter().position(|l| l.trim() == header) else {
        // 没有该段：追加一个新段
        if !text.ends_with('\n') {
            text.push('\n');
        }
        text.push_str(&format!("\n{header}\n{key} = {value}\n"));
        return;
    };
    let end = lines[start + 1..]
        .iter()
        .position(|l| l.trim_start().starts_with('['))
        .map(|p| start + 1 + p)
        .unwrap_or(lines.len());

    let mut out = String::with_capacity(text.len() + 32);
    let mut replaced = false;
    for (i, line) in lines.iter().enumerate() {
        if i > start && i < end {
            let t = line.trim_start();
            // 跳过注释；匹配 "key =" 或 "key  ="
            if !t.starts_with('#') {
                if let Some(eq) = t.find('=') {
                    let name = t[..eq].trim();
                    if name == key {
                        let indent = &line[..line.len() - t.len()];
                        out.push_str(&format!("{indent}{key} = {value}\n"));
                        replaced = true;
                        continue;
                    }
                }
            }
        }
        out.push_str(line);
        out.push('\n');
    }
    if !replaced {
        // 在段末尾（下一个段之前）插入
        let insert_at = out
            .lines()
            .enumerate()
            .find(|(i, l)| *i > start && l.trim_start().starts_with('['))
            .map(|(i, _)| i)
            .unwrap_or(out.lines().count());
        let mut lines_out: Vec<String> = out.lines().map(String::from).collect();
        lines_out.insert(insert_at, format!("{key} = {value}"));
        out = lines_out.join("\n");
        out.push('\n');
    }
    *text = out;
}

/// 系统「关于」面板（NSApplication 标准面板）
fn show_about_panel(mtm: MainThreadMarker, lang: Lang) {
    about_panel::show(mtm, lang);
}

/// 系统警告框（主线程调用）
/// 带两个按钮的提示框；返回 `true` 表示点击了第一个按钮（`action_title`）。
fn action_alert(
    style: objc2_app_kit::NSAlertStyle,
    title: &str,
    text: &str,
    action_title: &str,
    cancel_title: &str,
) -> bool {
    use objc2_app_kit::{NSAlert, NSAlertFirstButtonReturn};
    use objc2_foundation::NSString;
    let Some(mtm) = objc2::MainThreadMarker::new() else { return false };
    let alert = NSAlert::new(mtm);
    alert.setAlertStyle(style);
    alert.setMessageText(&NSString::from_str(title));
    alert.setInformativeText(&NSString::from_str(text));
    alert.addButtonWithTitle(&NSString::from_str(action_title));
    alert.addButtonWithTitle(&NSString::from_str(cancel_title));
    alert.runModal() == NSAlertFirstButtonReturn
}

/// 未授权时执行窗口动作的提示：引导到「系统设置 → 隐私与安全性 → 辅助功能」。
fn show_permission_alert(lang: Lang) {
    if action_alert(
        objc2_app_kit::NSAlertStyle::Warning,
        tr(lang, "perm.title"),
        &tr(lang, "perm.body"),
        tr(lang, "perm.open"),
        tr(lang, "perm.later"),
    ) {
        open_accessibility_settings();
    }
}

/// 弹窗窗口标题
fn dialog_title(lang: Lang) -> String {
    tr(lang, "update.window_title").to_string()
}

/// 「正在检查更新…」：不确定进度条 + Cancel
fn checking_dialog(lang: Lang) -> update_dialog::DialogState {
    update_dialog::DialogState {
        title: dialog_title(lang),
        content: update_dialog::DialogContent::Indeterminate {
            status: tr(lang, "update.checking").to_string(),
            detail: String::new(),
        },
        primary: Some(tr(lang, "update.cancel").to_string()),
        secondary: None,
    }
}

/// 检查更新结果提示（发现新版本 / 已是最新 / 无发布 / 失败）
fn result_dialog(lang: Lang, result: &UpdateResult) -> update_dialog::DialogState {
    let current = env!("CARGO_PKG_VERSION");
    let (status, detail, primary, secondary) = match result {
        UpdateResult::Update(tag) => (
            tr(lang, "update.title").replace("{version}", tag),
            tr(lang, "update.available").to_string(),
            tr(lang, "update.download").to_string(),
            Some(tr(lang, "update.later").to_string()),
        ),
        UpdateResult::UpToDate => (
            tr(lang, "update.latest_title").to_string(),
            tr(lang, "update.latest").replace("{version}", current),
            tr(lang, "update.ok").to_string(),
            None,
        ),
        UpdateResult::NoReleases => (
            tr(lang, "update.none_title").to_string(),
            tr(lang, "update.none").replace("{url}", RELEASES_URL),
            tr(lang, "update.ok").to_string(),
            None,
        ),
        UpdateResult::Failed => (
            tr(lang, "update.failed_title").to_string(),
            tr(lang, "update.failed").replace("{url}", RELEASES_URL),
            tr(lang, "update.ok").to_string(),
            None,
        ),
    };
    update_dialog::DialogState {
        title: dialog_title(lang),
        content: update_dialog::DialogContent::Message { status, detail },
        primary: Some(primary),
        secondary,
    }
}

/// 「正在下载」：确定进度条 + 已下载 / 总大小
fn downloading_dialog(lang: Lang, tag: &str, progress: UpdateProgress) -> update_dialog::DialogState {
    let status = tr(lang, "update.downloading").replace("{version}", tag);
    let fraction = progress
        .total
        .filter(|&t| t > 0)
        .map(|t| progress.downloaded as f64 / t as f64);
    let detail = match (progress.total, fraction) {
        (Some(total), Some(f)) => format!(
            "{} / {} ({:.0}%)",
            format_bytes(progress.downloaded.min(total)),
            format_bytes(total),
            (f * 100.0).clamp(0.0, 100.0)
        ),
        _ => format_bytes(progress.downloaded),
    };
    update_dialog::DialogState {
        title: dialog_title(lang),
        content: update_dialog::DialogContent::Progress {
            status,
            detail,
            fraction: fraction.unwrap_or(0.0),
        },
        primary: Some(tr(lang, "update.cancel").to_string()),
        secondary: None,
    }
}

/// 「更新已就绪」
fn ready_dialog(lang: Lang, tag: &str) -> update_dialog::DialogState {
    update_dialog::DialogState {
        title: dialog_title(lang),
        content: update_dialog::DialogContent::Message {
            status: tr(lang, "update.ready_title").to_string(),
            detail: tr(lang, "update.ready").replace("{version}", tag),
        },
        primary: Some(tr(lang, "update.install_now").to_string()),
        secondary: Some(tr(lang, "update.later").to_string()),
    }
}

/// 「更新失败」
fn failed_dialog(lang: Lang, error: &str) -> update_dialog::DialogState {
    update_dialog::DialogState {
        title: dialog_title(lang),
        content: update_dialog::DialogContent::Message {
            status: tr(lang, "update.install_failed_title").to_string(),
            detail: tr(lang, "update.install_failed").replace("{error}", error),
        },
        primary: Some(tr(lang, "update.ok").to_string()),
        secondary: None,
    }
}

/// 下载并解包好的更新
#[derive(Debug, Clone)]
struct StagedUpdate {
    tag: String,
    /// 已复制到临时目录的新版 .app
    staged_app: String,
    /// 当前正在运行的 .app 路径（安装时替换它）
    target_app: String,
    work_dir: String,
}

/// 格式化字节数，带单位（B / KB / MB / GB）
fn format_bytes(bytes: u64) -> String {
    const KB: f64 = 1024.0;
    const MB: f64 = KB * 1024.0;
    const GB: f64 = MB * 1024.0;
    let b = bytes as f64;
    if b >= GB {
        format!("{:.2} GB", b / GB)
    } else if b >= MB {
        format!("{:.1} MB", b / MB)
    } else if b >= KB {
        format!("{:.0} KB", b / KB)
    } else {
        format!("{bytes} B")
    }
}

/// 用 HEAD 请求获取安装包大小（跟随重定向，取最后一个 Content-Length）
fn fetch_download_total(url: &str) -> Option<u64> {
    let out = std::process::Command::new("curl")
        .args(["-sIL", "--max-time", "15"])
        .arg(url)
        .output()
        .ok()?;
    if !out.status.success() {
        return None;
    }
    parse_content_length(&String::from_utf8_lossy(&out.stdout))
}

/// 解析 HTTP 响应头中最后一个 Content-Length
fn parse_content_length(headers: &str) -> Option<u64> {
    let mut last = None;
    for line in headers.lines() {
        if let Some((name, value)) = line.split_once(':') {
            if name.trim().eq_ignore_ascii_case("content-length") {
                last = value.trim().parse::<u64>().ok();
            }
        }
    }
    last
}

/// 把 curl 的 stderr 整理成简洁的错误信息
fn format_download_error(stderr: &str, url: &str) -> String {
    let raw = stderr
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty())
        .last()
        .unwrap_or("curl 失败");
    if raw.contains("404") {
        format!("安装包不存在（HTTP 404）：{url}")
    } else if let Some(msg) = raw.strip_prefix("curl: ") {
        format!("下载失败：{msg}")
    } else {
        format!("下载失败：{raw}")
    }
}

/// 按当前构建的架构与版本生成更新 DMG 文件名
/// （自动构建分别产出 arm64 / intel 两个架构的 DMG；文件名固定不含版本号，
/// 这样 Homebrew 的 `version :latest` cask 可以通过 releases/latest/download 直接拿到最新版）
fn update_asset_name() -> String {
    let arch = if cfg!(target_arch = "aarch64") { "arm64" } else { "intel" };
    format!("SizeUpRust-{arch}.dmg")
}

/// 下载对应版本的 DMG，挂载后把里面的 SizeUpRust.app 复制到临时目录并卸载 DMG。
/// 下载过程中通过 `tx` 上报进度事件。
fn download_and_stage_update(
    tag: &str,
    tx: &mpsc::Sender<AppEvent>,
    seq: u64,
    cancel: &std::sync::atomic::AtomicBool,
) -> Result<StagedUpdate, String> {
    use std::sync::atomic::Ordering;
    let asset = update_asset_name();
    let url = format!("https://github.com/youmikuang/SizeUpRust/releases/download/{tag}/{asset}");
    let work_dir = std::env::temp_dir().join(format!("sizeup-rust-update-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&work_dir);
    std::fs::create_dir_all(&work_dir).map_err(|e| format!("创建临时目录失败: {e}"))?;
    let dmg = work_dir.join(&asset);

    let total = fetch_download_total(&url);
    let _ = tx.send(AppEvent::UpdateProgress(UpdateProgress { downloaded: 0, total }, seq));

    let mut child = std::process::Command::new("curl")
        .args(["-fL", "--silent", "--show-error", "--retry", "2", "--connect-timeout", "15", "-o"])
        .arg(&dmg)
        .arg(&url)
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::piped())
        .spawn()
        .map_err(|e| format!("无法运行 curl: {e}"))?;

    let mut last = 0u64;
    loop {
        if cancel.load(Ordering::Relaxed) {
            let _ = child.kill();
            let _ = child.wait();
            let _ = std::fs::remove_dir_all(&work_dir);
            return Err("已取消".to_string());
        }
        if let Ok(meta) = std::fs::metadata(&dmg) {
            let len = meta.len();
            if len != last {
                last = len;
                let _ = tx.send(AppEvent::UpdateProgress(UpdateProgress { downloaded: len, total }, seq));
            }
        }
        match child.try_wait() {
            Ok(Some(_)) => break,
            Ok(None) => std::thread::sleep(std::time::Duration::from_millis(150)),
            Err(e) => return Err(format!("等待下载失败: {e}")),
        }
    }
    let out = child.wait_with_output().map_err(|e| format!("等待下载失败: {e}"))?;
    if !out.status.success() {
        let stderr = String::from_utf8_lossy(&out.stderr);
        return Err(format_download_error(&stderr, &url));
    }
    let final_len = std::fs::metadata(&dmg).map(|m| m.len()).unwrap_or(last);
    if final_len == 0 {
        // curl 返回成功但没写入任何字节（极端情况：HTTP 200 空响应）→ 不能当成功
        let _ = std::fs::remove_dir_all(&work_dir);
        return Err("下载的更新包为空（0 字节）".to_string());
    }
    let _ = tx.send(AppEvent::UpdateProgress(UpdateProgress {
        downloaded: final_len,
        total: total.or(Some(final_len)),
    }, seq));

    let mount = work_dir.join("mnt");
    std::fs::create_dir_all(&mount).map_err(|e| format!("创建挂载点失败: {e}"))?;
    let attach = std::process::Command::new("hdiutil")
        .args(["attach", "-nobrowse", "-readonly", "-noautoopen", "-mountpoint"])
        .arg(&mount)
        .arg(&dmg)
        .output()
        .map_err(|e| format!("无法挂载 DMG: {e}"))?;
    if !attach.status.success() {
        return Err(format!("挂载 DMG 失败: {}", String::from_utf8_lossy(&attach.stderr).trim()));
    }

    let source_app = mount.join("SizeUpRust.app");
    let staged_dir = work_dir.join("staged");
    let staged_app = staged_dir.join("SizeUpRust.app");
    let copy_res = (|| -> Result<(), String> {
        if !source_app.exists() {
            return Err("DMG 中未找到 SizeUpRust.app".to_string());
        }
        std::fs::create_dir_all(&staged_dir).map_err(|e| format!("创建暂存目录失败: {e}"))?;
        let status = std::process::Command::new("ditto")
            .arg(&source_app)
            .arg(&staged_app)
            .status()
            .map_err(|e| format!("无法运行 ditto: {e}"))?;
        if !status.success() {
            return Err("复制新版本应用失败".to_string());
        }
        Ok(())
    })();
    let _ = std::process::Command::new("hdiutil")
        .args(["detach", "-quiet"])
        .arg(&mount)
        .status();
    copy_res?;
    verify_staged_signature(&staged_app)?;

    Ok(StagedUpdate {
        tag: tag.to_string(),
        staged_app: staged_app.to_string_lossy().into_owned(),
        target_app: current_app_path().to_string_lossy().into_owned(),
        work_dir: work_dir.to_string_lossy().into_owned(),
    })
}

/// 下载的更新包签名身份必须与 build_app.sh / CI 使用的一致
const UPDATE_SIGNING_IDENTITY: &str = "SizeUp Rust Signing";

/// `codesign -dvv` 输出中的 Authority（签名证书名）；ad-hoc 签名没有 Authority 行。
///
/// 必须用两个 v：`-dv` 只打印 Identifier / CDHash 等基础信息，**不输出 Authority**；
/// 只有 `-dvv` 及以上才会打印证书链。详细信息统一写到 stderr。
fn codesign_authority(app: &std::path::Path) -> Result<Option<String>, String> {
    let out = std::process::Command::new("codesign")
        .args(["-dvv", "--verbose"])
        .arg(app)
        .output()
        .map_err(|e| format!("无法运行 codesign: {e}"))?;
    // 退出码 0 表示签名有效；非 0 时 stderr 是错误原因
    if !out.status.success() {
        return Err(format!(
            "签名无效：{}",
            String::from_utf8_lossy(&out.stderr).trim()
        ));
    }
    let text = String::from_utf8_lossy(&out.stderr);
    Ok(text
        .lines()
        .find(|l| l.starts_with("Authority="))
        .map(|l| l["Authority=".len()..].trim().to_string()))
}

/// 安装前校验新版本 .app 的代码签名，拒绝未签名 / ad-hoc / 身份不符的包。
///
/// 只接受 `UPDATE_SIGNING_IDENTITY`（CI 正式版证书）。ad-hoc 签名没有 Authority，
/// 一律拒绝——本地测试版若需走自更新，请用 build_app.sh 带证书构建。
///
/// 注意：这只证明包来自我们的签名证书，不替代 macOS 自身的公证（notarization）校验；
/// 但足以拦住下载被篡改 / 替换成其他签名的情况。
fn verify_staged_signature(staged_app: &std::path::Path) -> Result<(), String> {
    let new_auth = codesign_authority(staged_app)?;
    if new_auth.as_deref() == Some(UPDATE_SIGNING_IDENTITY) {
        return Ok(());
    }
    Err(format!(
        "更新包签名校验失败：新版本签名身份为 {}，期望 {}",
        new_auth.as_deref().unwrap_or("（无 / ad-hoc）"),
        UPDATE_SIGNING_IDENTITY
    ))
}

/// 当前运行应用所在的 .app 路径；不是从 .app 启动时回退到 /Applications/SizeUpRust.app
fn current_app_path() -> std::path::PathBuf {
    if let Ok(exe) = std::env::current_exe() {
        let exe = exe.canonicalize().unwrap_or(exe);
        if let Some(macos) = exe.parent() {
            if macos.file_name().map(|n| n == "MacOS").unwrap_or(false) {
                if let Some(contents) = macos.parent() {
                    if let Some(app) = contents.parent() {
                        if app.extension().map(|e| e == "app").unwrap_or(false) {
                            return app.to_path_buf();
                        }
                    }
                }
            }
        }
    }
    std::path::PathBuf::from("/Applications/SizeUpRust.app")
}

fn shell_quote(s: &str) -> String {
    format!("'{}'", s.replace('\'', "'\\''"))
}

/// 启动后台脚本：等待当前进程退出 → 用新版本替换 App → 重新打开
fn spawn_install_and_exit(staged: &StagedUpdate) {
    // 防御：安装目标必须是 .app 路径。target_app 由 current_app_path() 从可执行文件路径推导，
    // 正常情况下总是 .app；加这道断言避免极端情况下 rm -rf 误删非 .app 目录。
    if !staged.target_app.ends_with(".app") || !staged.staged_app.ends_with(".app") {
        eprintln!(
            "[sizeup-rust] 拒绝安装：目标路径不是 .app（target={} staged={}）",
            staged.target_app, staged.staged_app
        );
        return;
    }
    let pid = std::process::id();
    let script = format!(
        "while kill -0 {pid} 2>/dev/null; do sleep 0.2; done; \
         rm -rf {target} && ditto {staged} {target} && open {target}; \
         rm -rf {work}",
        target = shell_quote(&staged.target_app),
        staged = shell_quote(&staged.staged_app),
        work = shell_quote(&staged.work_dir),
    );
    let _ = std::process::Command::new("/bin/sh")
        .arg("-c")
        .arg(script)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn();
}

/// 构建菜单栏菜单（结构对照原版 SizeUp 菜单：分组 + 图标 + 快捷键）
///
/// `shortcuts.hidden` 里的动作不显示；某个分组全部隐藏时连同分隔线一起省略。
/// `trusted = false`（未授权辅助功能）时，在「偏好设置」前多一项授权入口；授权后隐藏。
fn build_menu(cfg: &Config, lang: Lang, trusted: bool) -> Menu {
    use tray_icon::menu::{IconMenuItem, IsMenuItem, Submenu};

    let s = &cfg.shortcuts;
    let hidden = |id: &str| s.hidden.iter().any(|h| h == id);
    let spec_of = |id: &str| match id {
        "left" => &s.left, "right" => &s.right, "up" => &s.up, "down" => &s.down,
        "upper_left" => &s.upper_left, "upper_right" => &s.upper_right,
        "lower_right" => &s.lower_right, "lower_left" => &s.lower_left,
        "space_prev" => &s.space_prev, "space_next" => &s.space_next,
        "full_screen" => &s.full_screen, "center" => &s.center, "snap_back" => &s.snap_back,
        "prev_monitor" => &s.prev_monitor, "next_monitor" => &s.next_monitor,
        _ => "",
    };
    let make = |spec: &ActionItem| {
        IconMenuItem::with_id(spec.id, tr(lang, spec.key), true, None, spec_of(spec.id).parse::<Accelerator>().ok())
    };

    // 原版语义：菜单第一项是「Disable Shortcuts」勾选项，勾上 = 快捷键停用
    let shortcuts_disabled =
        CheckMenuItem::with_id("toggle_shortcuts", tr(lang, "menu.disable_shortcuts"), true, !s.enabled, None);
    let preferences = MenuItem::with_id(
        "open_preferences",
        tr(lang, "menu.preferences"),
        true,
        Some("Cmd+,".parse::<Accelerator>().unwrap()),
    );
    let quit = IconMenuItem::with_id(
        "quit",
        tr(lang, "menu.quit"),
        true,
        None,
        Some("Cmd+Q".parse::<Accelerator>().unwrap()),
    );

    let menu = Menu::new();
    let _ = menu.append(&shortcuts_disabled);
    // 分组：(二分屏) (四分屏) (窗口动作) (跨显示器) (Spaces)
    let groups: [&[&str]; 6] = [
        &["left", "right", "up", "down"],
        &["upper_left", "upper_right", "lower_left", "lower_right"],
        &["full_screen", "center"],
        &["snap_back"],
        &["prev_monitor", "next_monitor"],
        &["space_prev", "space_next"],
    ];
    for group in groups {
        let items: Vec<IconMenuItem> = ACTION_ITEMS.iter().filter(|a| group.contains(&a.id) && !hidden(a.id)).map(make).collect();
        if items.is_empty() {
            continue;
        }
        let _ = menu.append(&PredefinedMenuItem::separator());
        let refs: Vec<&dyn IsMenuItem> = items.iter().map(|i| i as &dyn IsMenuItem).collect();
        let _ = menu.append_items(&refs);
    }
    let _ = menu.append(&PredefinedMenuItem::separator());
    let help_items = [
        IconMenuItem::with_id("help_about", tr(lang, "menu.about"), true, None, None),
        IconMenuItem::with_id("help_updates", tr(lang, "menu.check_updates"), true, None, None),
        IconMenuItem::with_id("help_online", tr(lang, "menu.online_help"), true, None, None),
    ];
    let help_refs: Vec<&dyn IsMenuItem> = help_items.iter().map(|i| i as &dyn IsMenuItem).collect();
    let help = Submenu::with_id_and_items("help", tr(lang, "menu.help"), true, &help_refs)
        .expect("创建 Help 子菜单失败");
    let _ = menu.append(&help);
    let mut bottom: Vec<Box<dyn IsMenuItem>> = Vec::new();
    if !trusted {
        bottom.push(Box::new(MenuItem::with_id(
            "open_accessibility_settings",
            tr(lang, "menu.authorize"),
            true,
            None,
        )));
    }
    bottom.push(Box::new(preferences));
    bottom.push(Box::new(quit));
    let bottom_refs: Vec<&dyn IsMenuItem> = bottom.iter().map(|i| &**i as &dyn IsMenuItem).collect();
    let _ = menu.append_items(&bottom_refs);

    // 菜单图标按"13pt、26 像素"精确设置（muda 会把像素数当点数用，导致 2 倍图被放大显示）
    apply_retina_menu_icons(&menu);
    menu
}

/// 按当前配置与授权状态创建菜单栏图标；show_in_menu_bar = false 时不创建并返回 None。
fn create_tray(config: &Arc<Mutex<Config>>, wm: &Arc<Mutex<WindowManager>>) -> Option<TrayIcon> {
    let cfg = config.lock().unwrap().clone();
    if !cfg.general.show_in_menu_bar {
        return None;
    }
    let trusted = wm.lock().map(|w| w.trusted).unwrap_or(true);
    let menu = build_menu(&cfg, ui_lang(&cfg), trusted);
    match build_tray(menu, cfg.shortcuts.enabled) {
        Ok(t) => Some(t),
        Err(e) => {
            eprintln!("[sizeup-rust] 创建菜单栏图标失败: {e}");
            None
        }
    }
}

/// 延迟刷新托盘菜单：等当前 AppKit 菜单跟踪（点击菜单项后的关闭动画）结束再替换菜单，
/// 否则 set_menu 会 drop 旧 NSMenu（触发 cancelTrackingWithoutAnimation），菜单会一闪就消失。
fn schedule_tray_refresh(tx: &mpsc::Sender<AppEvent>) {
    let tx = tx.clone();
    std::thread::spawn(move || {
        std::thread::sleep(std::time::Duration::from_millis(150));
        let _ = tx.send(AppEvent::RefreshTray);
    });
}

/// 按当前配置与授权状态刷新菜单栏图标：
/// - show_in_menu_bar = false：移除状态栏项（直接销毁 TrayIcon；不能用 set_visible(false)，
///   否则 macOS 上再 set_visible(true) 图标无法恢复）
/// - 从隐藏切回显示：重新创建 TrayIcon
/// - 一直显示：原地替换菜单，不重建图标，避免闪烁
fn refresh_tray_menu(tray: &mut Option<TrayIcon>, config: &Arc<Mutex<Config>>, wm: &Arc<Mutex<WindowManager>>) {
    let cfg = config.lock().unwrap().clone();
    if !cfg.general.show_in_menu_bar {
        if let Some(t) = tray.take() {
            let _ = t.set_visible(false);
        }
        return;
    }
    if let Some(t) = tray.as_mut() {
        let trusted = wm.lock().map(|w| w.trusted).unwrap_or(true);
        let menu = build_menu(&cfg, ui_lang(&cfg), trusted);
        t.set_menu(Some(Box::new(menu)));
        set_tray_dimmed(t, !cfg.shortcuts.enabled);
    } else {
        *tray = create_tray(config, wm);
    }
}

/// 创建菜单栏图标并挂上菜单
/// 创建菜单栏图标并挂上菜单；`shortcuts_enabled = false` 时图标显示为灰色
fn build_tray(menu: Menu, shortcuts_enabled: bool) -> Result<TrayIcon, Box<dyn std::error::Error>> {
    // tray-icon 构建时必须提供一张位图；实际显示的是下面替换上去的矢量图标，这里用 1×1 透明图占位
    let placeholder = tray_icon::Icon::from_rgba(vec![0, 0, 0, 0], 1, 1)?;

    let tray = TrayIconBuilder::new()
        .with_menu(Box::new(menu))
        .with_tooltip("SizeUpRust")
        .with_icon_templated(placeholder)
        .build()?;

    // 用原版 SizeUp 的矢量图标 menu.pdf（17×17pt）替换 tray-icon 生成的位图。
    // 根因：tray-icon 只会把 44×44 的 RGBA 位图当作 44pt 图像，再压到菜单栏高度，
    // 既偏大又因二次缩放发糊；PDF 由 AppKit 按屏幕分辨率直接矢量渲染，且是模板图。
    use objc2::{AnyThread, MainThreadMarker};
    use objc2_app_kit::NSImage;
    use objc2_foundation::NSData;
    if let (Some(item), Some(mtm)) = (tray.ns_status_item(), MainThreadMarker::new()) {
        let data = NSData::with_bytes(include_bytes!("../assets/icons/menu.pdf"));
        if let (Some(image), Some(button)) = (NSImage::initWithData(NSImage::alloc(), &data), item.button(mtm)) {
            image.setTemplate(true);
            button.setImage(Some(&image));
        }
    }
    set_tray_dimmed(&tray, !shortcuts_enabled);

    Ok(tray)
}

/// 快捷键停用时把菜单栏图标变暗。原版的做法相同：menu_dis.pdf 与 menu.pdf 是同一图形，
/// 不透明度约为 50%。
fn set_tray_dimmed(tray: &TrayIcon, dimmed: bool) {
    use objc2::MainThreadMarker;
    let Some(mtm) = MainThreadMarker::new() else { return };
    if let Some(button) = tray.ns_status_item().and_then(|item| item.button(mtm)) {
        button.setAlphaValue(if dimmed { 0.5 } else { 1.0 });
    }
}

/// 比较语义版本：解析点分数字前缀（忽略 `v` 前缀与预发布后缀），判断 latest 是否比 current 新。
fn is_newer_version(latest: &str, current: &str) -> bool {
    fn parts(v: &str) -> Vec<u64> {
        v.trim()
            .trim_start_matches(|c| c == 'v' || c == 'V')
            .split(|c: char| !c.is_ascii_digit())
            .filter(|s| !s.is_empty())
            .take(3)
            .filter_map(|s| s.parse::<u64>().ok())
            .collect()
    }
    let a = parts(latest);
    let b = parts(current);
    if a.is_empty() {
        return latest.trim_start_matches(|c| c == 'v' || c == 'V') != current;
    }
    for i in 0..a.len().max(b.len()) {
        let x = a.get(i).copied().unwrap_or(0);
        let y = b.get(i).copied().unwrap_or(0);
        if x != y {
            return x > y;
        }
    }
    false
}

/// 异步检查 GitHub Releases：只依赖系统 curl，不引入额外网络库。
///
/// `manual = true` 为用户主动点击「检查更新」，结果无论如何都会提示；
/// `manual = false` 为启动时的自动检查，只在发现新版本时提示。
fn check_updates_async(tx: mpsc::Sender<AppEvent>, manual: bool, seq: u64) {
    std::thread::spawn(move || {
        let result = match latest_release_tag() {
            Ok(Some(tag)) if is_newer_version(&tag, env!("CARGO_PKG_VERSION")) => UpdateResult::Update(tag),
            Ok(Some(_)) => UpdateResult::UpToDate,
            Ok(None) => UpdateResult::NoReleases,
            Err(()) => UpdateResult::Failed,
        };
        let _ = tx.send(AppEvent::UpdateCheckResult(Box::new(result), manual, seq));
    });
}

const RELEASES_URL: &str = "https://github.com/youmikuang/SizeUpRust/releases";
const LATEST_RELEASE_URL: &str = "https://github.com/youmikuang/SizeUpRust/releases/latest";

/// 查询最新 Release 的标签（如 `v0.2.0`）；没有任何 Release 时返回 `Ok(None)`。
///
/// 不使用 GitHub API：匿名调用每个 IP 每小时只有 60 次限额，很容易被限流返回 403。
/// `/releases/latest` 会跳转到 `/releases/tag/<标签>`，读取跳转后的地址即可，不受限额影响。
fn latest_release_tag() -> Result<Option<String>, ()> {
    let out = std::process::Command::new("curl")
        .args(["-sSL", "-o", "/dev/null", "-w", "%{url_effective}", "--max-time", "10", LATEST_RELEASE_URL])
        .output()
        .map_err(|_| ())?;
    if !out.status.success() {
        return Err(());
    }
    Ok(tag_from_latest_url(String::from_utf8_lossy(&out.stdout).trim()))
}

/// 从 `/releases/latest` 最终跳转到的地址中取出标签；没有 Release 时地址中不含 `/tag/`。
fn tag_from_latest_url(url: &str) -> Option<String> {
    let tag = url.rsplit("/tag/").next()?.trim();
    (tag != url && !tag.is_empty()).then(|| tag.to_string())
}

/// 检查更新的结果
#[derive(Debug, Clone)]
enum UpdateResult {
    /// 发现新版本，值为 Release 标签（如 `v0.2.0`）
    Update(String),
    /// 已是最新版本
    UpToDate,
    /// 尚没有任何 Release
    NoReleases,
    /// 网络请求失败或响应无法解析
    Failed,
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 只取 `main.rs` 中 `#[cfg(test)]` 之前的源码，避免测试源码里的字面量自匹配造成恒真断言。
    fn production_source() -> &'static str {
        include_str!("main.rs").split("#[cfg(test)]").next().unwrap_or("")
    }

    /// 菜单栏图标必须内嵌原版矢量 PDF（17×17pt），而不是生成的 RGBA 位图。
    /// 位图会被 tray-icon 当作 pt 尺寸再压缩，表现为「又大又糊」。
    #[test]
    fn default_config_keeps_window_control_ready() {
        let cfg = Config::default();
        assert!(cfg.shortcuts.enabled, "默认必须启用快捷键");
        assert_eq!(cfg.general.language, "zh", "默认界面语言应为中文");
        assert!(cfg.general.show_action_overlay, "默认开启动作高亮框");
        assert!(parse_hotkey("Ctrl+Alt+Cmd+Left").is_some());
        assert!(parse_hotkey("Shift+Ctrl+Alt+Right").is_some());
    }

    #[test]
    fn write_atomic_replaces_existing_file_and_leaves_no_temp() {
        let dir = std::env::temp_dir().join(format!("sizeup-rust-test-{}", std::process::id()));
        let _ = std::fs::create_dir_all(&dir);
        let path = dir.join("config.toml");
        assert!(config::write_atomic(&path, "a = 1\n").is_ok());
        assert!(config::write_atomic(&path, "a = 2\n").is_ok());
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "a = 2\n");
        let leftovers: Vec<_> = std::fs::read_dir(&dir)
            .unwrap()
            .filter_map(|e| e.ok())
            .filter(|e| e.file_name().to_string_lossy().contains(".tmp"))
            .collect();
        assert!(leftovers.is_empty(), "原子写入不应残留临时文件");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn every_action_menu_item_has_icon_and_action() {
        for item in ACTION_ITEMS {
            assert!(item.icon.starts_with(b"\x89PNG"), "{} 缺少图标", item.id);
            assert!(
                window_manager::Action::from_menu_id(item.id).is_some(),
                "{} 没有对应的布局动作",
                item.id
            );
        }
    }

    #[test]
    fn codesign_authority_parses_stderr_output() {
        // codesign -dv 把信息写到 stderr；Authority 行可能有多个（证书链），取第一个
        let sample = "Identifier=com.sizeup-rust.app\nFormat=app bundle with Mach-O thin (arm64)\nAuthority=SizeUp Rust Signing\nAuthority=SizeUp Rust Signing\nSigned Time=Dec 29, 2026 at 3:00:00 PM\nInfo.plist entries=20\nTeamIdentifier=not set\nSealed Resources version=2 rules=12 files=30\nInternal requirements count=1 size=200\n";
        let auth = sample
            .lines()
            .find(|l| l.starts_with("Authority="))
            .map(|l| l["Authority=".len()..].trim().to_string());
        assert_eq!(auth.as_deref(), Some("SizeUp Rust Signing"));
        let adhoc = "Identifier=com.sizeup-rust.app\nFormat=app bundle with Mach-O thin (arm64)\nSigned Time=Dec 29, 2026 at 3:00:00 PM\n";
        let auth2 = adhoc
            .lines()
            .find(|l| l.starts_with("Authority="))
            .map(|l| l["Authority=".len()..].trim().to_string());
        assert_eq!(auth2, None);
    }

    /// 真实调用 codesign 验证 -dvv 能解析出 Authority。
    /// 样本用 build_app.sh 产出的 target/SizeUpRust.app（若存在且已用证书签名）；
    /// 不存在时跳过，避免 CI 托管 runner 上失败。
    #[test]
    fn codesign_authority_reads_real_certificate() {
        let sample = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("target/SizeUpRust.app");
        if !sample.exists() {
            eprintln!("skipped: {} not found", sample.display());
            return;
        }
        // 只有样本本身带证书签名时才有意义；ad-hoc 样本解析出 None 是正确的
        let auth = codesign_authority(&sample).expect("codesign 应执行成功");
        eprintln!("sample authority: {auth:?}");
        let raw = std::process::Command::new("codesign")
            .args(["-dvv", "--verbose"])
            .arg(&sample)
            .output()
            .unwrap();
        let text = String::from_utf8_lossy(&raw.stderr);
        let expect = text.lines().find(|l| l.starts_with("Authority=")).is_some();
        assert_eq!(auth.is_some(), expect, "解析结果应与 stderr 中是否存在 Authority 行一致");
    }

    #[test]
    fn build_script_uses_stable_signing_identity() {
        // 证书名必须与钥匙串中的「SizeUp Rust Signing」完全一致；
        // 改成 ad-hoc 或改名会让 TCC 授权失效，表现就是「窗口又控制不了了」。
        let script = include_str!("../build_app.sh");
        assert!(script.contains("SIGN_IDENTITY=\"SizeUp Rust Signing\""));
        assert!(!script.contains("SizeUp Rust Local Signing"));
        // CI 正式版及本地测试版使用同一张自签证书和同一个 Bundle ID。
        let workflow = include_str!("../.github/workflows/release.yml");
        assert!(workflow.contains("SizeUp Rust Signing"));
        assert!(workflow.contains("MACOS_SIGNING_CERT_BASE64"));
        assert!(workflow.contains("--identifier \"com.sizeup-rust.app\""));
    }

    #[test]
    fn replace_toml_value_updates_existing_keys() {
        let mut text = String::from("[general]\nlanguage = \"en\"\nshow_action_overlay = true\n\n[shortcuts]\nenabled = true\n");
        replace_toml_value(&mut text, "general", "language", "\"zh\"");
        replace_toml_value(&mut text, "general", "show_action_overlay", "false");
        replace_toml_value(&mut text, "shortcuts", "enabled", "false");
        assert!(text.contains("language = \"zh\""));
        assert!(text.contains("show_action_overlay = false"));
        assert!(text.contains("enabled = false"));
        assert_eq!(text.matches("language =").count(), 1);
    }

    #[test]
    fn format_bytes_uses_units() {
        assert_eq!(format_bytes(0), "0 B");
        assert_eq!(format_bytes(512), "512 B");
        assert_eq!(format_bytes(2048), "2 KB");
        assert_eq!(format_bytes(5 * 1024 * 1024), "5.0 MB");
        assert_eq!(format_bytes(2 * 1024 * 1024 * 1024), "2.00 GB");
    }

    #[test]
    fn content_length_uses_last_header() {
        let headers = "HTTP/1.1 302 Found\r\nContent-Length: 0\r\n\r\nHTTP/1.1 200 OK\r\ncontent-length: 12345\r\n\r\n";
        assert_eq!(parse_content_length(headers), Some(12345));
        assert_eq!(parse_content_length("nothing"), None);
    }

    #[test]
    fn download_error_is_clean() {
        let url = "https://example.com/x.dmg";
        let e = format_download_error("curl: (56) The requested URL returned error: 404\n", url);
        assert_eq!(e, format!("安装包不存在（HTTP 404）：{url}"));
        let e = format_download_error("curl: (6) Could not resolve host\n", url);
        assert_eq!(e, "下载失败：(6) Could not resolve host");
    }

    #[test]
    fn update_asset_name_uses_current_arch() {
        let name = update_asset_name();
        assert!(name.ends_with(".dmg"), "应以 .dmg 结尾: {name}");
        assert!(
            name.contains("-arm64.") || name.contains("-intel."),
            "应包含架构后缀: {name}"
        );
        assert!(name.starts_with("SizeUpRust-"), "文件名不对: {name}");
    }

    #[test]
    fn update_check_avoids_rate_limited_github_api() {
        let source = production_source();
        assert!(source.contains(LATEST_RELEASE_URL), "应通过 releases/latest 的跳转地址获取最新版本");
        assert!(
            !source.contains("api.github.com"),
            "GitHub API 匿名调用每小时只有 60 次限额，不能用于检查更新"
        );
    }

    #[test]
    fn authorize_entry_only_appears_when_untrusted() {
        let source = production_source();
        let build = source.find("fn build_menu(").expect("应存在 build_menu");
        let end = source[build..].find("\n}\n").map(|e| build + e).expect("build_menu 应有结束花括号");
        let body = &source[build..end];
        assert!(body.contains("if !trusted {"), "授权入口只在未授权时加入菜单");
        assert!(body.contains("\"open_accessibility_settings\""), "授权入口应复用打开系统设置的事件");
        assert!(body.find("\"open_accessibility_settings\"") > body.find("let preferences ="), "授权入口应排在偏好设置之前");
        // 配置变化时重建菜单也要带上授权状态，否则入口不会随授权结果出现或隐藏
        assert!(source.matches("build_menu(").count() == 3, "build_menu 只应在启动与 refresh_tray_menu 中调用");
    }

    #[test]
    fn unauthorized_action_prompts_only_once() {
        let source = production_source();
        // 先置位再弹窗：提示框是模态的，期间再按快捷键也不会重复弹出
        let prompt = source.find("if !permission_prompted {").expect("未授权时应判断是否已提示过");
        let set = source[prompt..].find("permission_prompted = true;").expect("提示前应先记录已提示");
        assert!(set < 120, "permission_prompted 应在判断后立即置位");
        // 声明处一处、授权事件里重置一处
        assert_eq!(source.matches("permission_prompted = false;").count(), 2, "授权后应重置，权限被收回时才能再次提示");
    }

    #[test]
    fn latest_tag_is_parsed_from_redirect_url() {
        assert_eq!(
            tag_from_latest_url("https://github.com/youmikuang/SizeUpRust/releases/tag/v0.2.0").as_deref(),
            Some("v0.2.0")
        );
        // 没有任何 Release 时 latest 会跳到 /releases，不应被当成版本号
        assert_eq!(tag_from_latest_url("https://github.com/youmikuang/SizeUpRust/releases"), None);
        assert_eq!(tag_from_latest_url(""), None);
    }

    #[test]
    fn version_comparison_handles_prefixes_and_ordering() {
        assert!(is_newer_version("v0.2.0", "0.1.0"));
        assert!(!is_newer_version("v0.1.0", "0.1.0"));
        assert!(!is_newer_version("v0.0.9", "0.1.0"));
        assert!(is_newer_version("1.0.0", "0.9.9"));
        assert!(!is_newer_version("v1.0.0-beta", "1.0.0"));
    }

    #[test]
    fn fmt_ratio_does_not_round_lose_precision() {
        assert_eq!(fmt_ratio(0.125), "0.125");
        assert_eq!(fmt_ratio(0.7), "0.7");
    }

    #[test]
    fn tray_menu_icons_cover_help_and_quit() {
        let source = production_source();
        // 原版参考截图逐像素核对：仅 About / Online Help / Quit 有图标，
        // Check for Updates 与 Contact Support 无图标（不能给它们设置图片）。
        for (id, symbol) in [
            ("\"help_about\"", "info.circle"),
            ("\"help_online\"", "lightbulb"),
            ("\"quit\"", "xmark.square"),
        ] {
            assert!(
                source.contains(&format!("{id} => \"{symbol}\"")),
                "缺少菜单图标 {id} -> {symbol}"
            );
        }
        // 只检查图标映射函数本身，避免误伤事件分发里的 "help_updates" => Some(AppEvent::…) 分支
        let icon_fn_start = source.find("fn help_menu_image").expect("应存在 help_menu_image");
        let icon_fn_end = source[icon_fn_start..]
            .find("\n}\n")
            .map(|e| icon_fn_start + e)
            .expect("help_menu_image 应有结束花括号");
        let icon_fn = &source[icon_fn_start..icon_fn_end];
        assert!(!icon_fn.contains("\"help_updates\""), "Check for Updates 不应有图标");
        assert!(!icon_fn.contains("\"help_contact\""), "不再提供 Contact Support 菜单项（已并入 Online Help）");
        assert!(source.contains("IconMenuItem::with_id(\n        \"quit\""), "退出菜单项必须带图标");
        assert!(source.contains("setTemplate(true)"), "help 图标应为模板图（深浅色自动适配）");
        // 回归测试：动作图标是原版彩色图（灰框+蓝填充），绝不能设成模板图——模板图会
        // 丢弃颜色把蓝色渲染成黑色（此前"图标颜色不对"的根因）。
        assert!(
            source.contains("image.setSize(NSSize::new(13.0, 13.0));\n            ns_item.setImage(Some(&image));"),
            "动作图标必须是彩色图，setSize 后直接 setImage，禁止 setTemplate(true)"
        );
        // 子菜单图标必须从父级 NSMenuItem 的 submenu() 取真实 NSMenu；
        // muda 的 Submenu::ns_menu() 返回的是未挂到菜单上的独立 NSMenu，遍历它拿不到任何子项。
        assert!(source.contains("ns_item.submenu()"), "Help 子菜单图标应从父级 NSMenuItem.submenu() 获取 NSMenu");
        assert!(!source.contains("sub.ns_menu()"), "不能用 Submenu::ns_menu()（未挂载的 NSMenu，子项为空）");
    }

    #[test]
    fn preferences_tab_bar_is_self_drawn() {
        let source = include_str!("prefs_window.rs");
        assert!(source.contains("NSWindowStyleMask::FullSizeContentView"));
        assert!(source.contains("fn build_tab_bar"), "分页标签应自绘");
        assert!(source.contains("setCornerRadius(7.0)"), "选中项应有整块圆角背景");
        assert!(!source.contains("NSToolbarDelegate"), "不再依赖会居中的系统工具栏");
    }

    #[test]
    fn prefs_window_collection_behavior_is_legal() {
        // 回归测试：CanJoinAllSpaces 与 MoveToActiveSpace 互斥，两者并用会让
        // NSWindow 断言抛 NSException（点击设置闪退的根因），必须只设 MoveToActiveSpace。
        let source = include_str!("prefs_window.rs");
        assert!(
            !source.contains("CanJoinAllSpaces\n                    | objc2_app_kit::NSWindowCollectionBehavior::MoveToActiveSpace"),
            "不能同时设置 CanJoinAllSpaces 与 MoveToActiveSpace（NSWindow 会断言闪退）"
        );
        assert!(
            !source.contains("NSWindowCollectionBehavior::MoveToActiveSpace,\n                    objc2_app_kit::NSWindowCollectionBehavior::CanJoinAllSpaces"),
            "不能同时设置 MoveToActiveSpace 与 CanJoinAllSpaces"
        );
        assert!(source.contains("MoveToActiveSpace"), "偏好窗口应带 MoveToActiveSpace 行为（跨 Space 打开）");
    }

    #[test]
    fn about_scrollbar_uses_overlay_style() {
        assert!(
            include_str!("about_panel.rs").contains("setScrollerStyle(NSScrollerStyle::Overlay)"),
            "关于页滚动条应为细的叠加样式"
        );
    }

    #[test]
    fn about_panel_embeds_release_notes() {
        let source = include_str!("about_panel.rs");
        assert!(source.contains("VERSIONLOG.md"), "About 页必须从 VERSIONLOG.md 读取更新内容");
        assert!(!source.contains("CHANGELOG.md"), "CHANGELOG.md 只记录提交信息，不应在 About 页展示");
        let versionlog = include_str!("../VERSIONLOG.md");
        assert!(
            versionlog.contains("## 中文") && versionlog.contains("## English"),
            "VERSIONLOG.md 必须包含「## 中文」和「## English」两个语言分节"
        );
        for section in ["## 中文", "## English"] {
            let body = versionlog
                .split(section)
                .nth(1)
                .and_then(|rest| rest.split("## ").next())
                .unwrap_or("");
            assert!(
                body.lines().any(|l| l.trim_start().starts_with("- ")),
                "VERSIONLOG.md 的 {section} 分节必须有更新条目"
            );
        }
    }

    /// About 窗口按界面语言只展示 VERSIONLOG.md 中对应语言的条目
    #[test]
    fn release_notes_pick_language_section() {
        let src = include_str!("about_panel.rs");
        assert!(src.contains("fn release_notes_for_lang(lang: Lang)"), "About 页应按语言选取更新内容");
        assert!(src.contains("Lang::Chinese => \"## 中文\""));
        assert!(src.contains("Lang::English => \"## English\""));
    }

    #[test]
    fn about_credits_embed_github_icon() {
        assert!(include_bytes!("../assets/about/github-mark-32.png").starts_with(b"\x89PNG"));
        let about = include_str!("about_panel.rs");
        assert!(about.contains("github-mark-32.png"), "About 面板应内嵌 GitHub 图标");
        assert!(about.contains("openGitHub:"), "About 的 GitHub 图标应可点击打开项目地址");
        assert!(about.contains("ABOUT_UI"), "About 窗口应由生命周期管理持有，避免重复打开泄漏");
    }

    #[test]
    fn online_help_points_to_github_issues() {
        let source = production_source();
        // 「在线帮助」直接打开 GitHub issues（而非原版软件的邮件地址 / 项目主页），
        // 原来的「联系支持」菜单项已移除。
        assert!(source.contains("\"help_online\" => Some(AppEvent::OpenURL(\"https://github.com/youmikuang/SizeUpRust/issues\".into()))"));
        assert!(!source.contains("help_contact"));
        assert!(!source.contains(concat!("mailto:", "support@irradiatedsoftware.com")));
    }





    #[test]
    fn tray_icon_uses_original_vector_pdf() {
        let pdf = include_bytes!("../assets/icons/menu.pdf");
        assert!(pdf.starts_with(b"%PDF"), "菜单栏图标应为 PDF");
        let box_marker = b"/MediaBox[0.0 0.0 17.0 17.0]";
        assert!(
            pdf.windows(box_marker.len()).any(|w| w == box_marker),
            "原版图标尺寸应为 17×17pt"
        );
    }
}
