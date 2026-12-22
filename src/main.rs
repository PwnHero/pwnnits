#![windows_subsystem = "windows"]

mod automation;
mod config;
mod cpu;
mod dim;
mod experimental;
mod flyout;
mod gfx;
mod hooks;
mod monitor;
mod settings_ui;
mod sun;

use automation::{AutomationEngine, is_fullscreen_d3d_game};
use config::{
    AppConfig, HotkeyAction, OverlayMode, TurnOffMode, is_autostart_enabled, set_autostart_enabled,
};
use cpu::CpuPinInfo;
use dim::DimManager;
use experimental::{
    AmbientSensor, MqttBridge, SensorStatus, is_night_light_on, toggle_night_light_with_feedback,
};
use flyout::{FlyoutHit, FlyoutView, FooterBtn, SliderKind};
use gfx::{Theme, make_tray_icon, pick_font_face, set_menu_dark_mode};
use hooks::{HK_BASE_ID, TrayScrollHook, register_all_hotkeys, unregister_all_hotkeys};
use monitor::{
    CommMethod, DisplayInfo, VCP_CONTRAST, WorkerCmd, WorkerOptions, WorkerReply, spawn_worker,
};
use settings_ui::{
    ExperimentalStatus, SettingsEvent, SettingsWindow, Tab, WM_SETTINGS_CLICK, WM_SETTINGS_DPI,
    WM_SETTINGS_HIDE, WM_SETTINGS_KEY, WM_SETTINGS_LEAVE, WM_SETTINGS_MOVE, WM_SETTINGS_PAINT,
    WM_SETTINGS_UP, WM_SETTINGS_WHEEL, show_info_box,
};
use std::collections::HashMap;
use std::ffi::c_void;
use std::mem::size_of;
use std::path::PathBuf;
use std::sync::atomic::{AtomicPtr, Ordering};
use std::sync::mpsc::Sender;
use windows::core::{BOOL, GUID, PCWSTR, w};
use windows::Win32::Foundation::{
    ERROR_ALREADY_EXISTS, GetLastError, HANDLE, HINSTANCE, HWND, LPARAM, LRESULT, POINT,
    WPARAM,
};
use windows::Win32::Graphics::Dwm::{
    DWMWA_USE_IMMERSIVE_DARK_MODE, DWMWA_WINDOW_CORNER_PREFERENCE, DWMWCP_ROUND,
    DwmSetWindowAttribute,
};
use windows::Win32::Graphics::Gdi::{
    GetMonitorInfoW, InvalidateRect, MONITOR_DEFAULTTONEAREST, MONITORINFO, MonitorFromPoint,
    ScreenToClient,
};
use windows::Win32::System::DataExchange::COPYDATASTRUCT;
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Power::{
    HPOWERNOTIFY, POWERBROADCAST_SETTING, RegisterPowerSettingNotification,
    UnregisterPowerSettingNotification,
};
use windows::Win32::System::RemoteDesktop::{
    NOTIFY_FOR_THIS_SESSION, WTSRegisterSessionNotification, WTSUnRegisterSessionNotification,
};
use windows::Win32::System::SystemInformation::GetTickCount;
use windows::Win32::System::SystemServices::GUID_SESSION_DISPLAY_STATUS;
use windows::Win32::System::Threading::{
    CreateMutexW, GetCurrentProcess, PROCESS_POWER_THROTTLING_CURRENT_VERSION,
    PROCESS_POWER_THROTTLING_EXECUTION_SPEED, PROCESS_POWER_THROTTLING_STATE,
    ProcessPowerThrottling, SetProcessInformation, SetProcessWorkingSetSize,
};
use windows::Win32::UI::HiDpi::{
    DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, GetDpiForMonitor, GetDpiForSystem,
    GetSystemMetricsForDpi, MDT_EFFECTIVE_DPI, SetProcessDpiAwarenessContext,
};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetKeyState, ReleaseCapture, SetCapture, TME_LEAVE, TRACKMOUSEEVENT, TrackMouseEvent, VK_DOWN,
    VK_END, VK_ESCAPE, VK_HOME, VK_LEFT, VK_NEXT, VK_PRIOR, VK_RIGHT, VK_SHIFT, VK_TAB, VK_UP,
    VIRTUAL_KEY,
};
use windows::Win32::UI::Shell::{
    NIF_GUID, NIF_ICON, NIF_MESSAGE, NIF_TIP, NIM_ADD, NIM_DELETE, NIM_MODIFY, NOTIFY_ICON_MESSAGE,
    NOTIFYICONDATAW, Shell_NotifyIconW,
};
use windows::Win32::UI::WindowsAndMessaging::{
    ASFW_ANY, AllowSetForegroundWindow, AppendMenuW, CreatePopupMenu, CreateWindowExW,
    DefWindowProcW, DestroyIcon, DestroyMenu, DestroyWindow, DispatchMessageW, FindWindowW,
    GetCursorPos, GetMessageW, HICON, HWND_TOPMOST, IDC_ARROW, IMAGE_ICON,
    IsWindowVisible, KillTimer, LR_SHARED, LoadCursorW, LoadImageW, MA_NOACTIVATE, MF_CHECKED,
    MF_GRAYED, MF_POPUP, MF_SEPARATOR, MF_STRING, MF_UNCHECKED, MSG, PBT_APMRESUMEAUTOMATIC,
    PBT_APMRESUMESUSPEND, PBT_APMSUSPEND, PBT_POWERSETTINGCHANGE,
    PostMessageW, PostQuitMessage, RegisterClassExW, RegisterWindowMessageW, SET_WINDOW_POS_FLAGS,
    SM_CXICON, SM_CXSMICON, SM_CYICON, SM_CYSMICON, SW_HIDE, SWP_NOACTIVATE, SWP_SHOWWINDOW,
    SendMessageW, SetForegroundWindow, SetTimer, SetWindowPos, ShowWindow, TPM_BOTTOMALIGN,
    TPM_RETURNCMD, TPM_RIGHTBUTTON, TrackPopupMenu, TranslateMessage, WA_INACTIVE, WHEEL_DELTA,
    WM_ACTIVATE, WM_APP, WM_CAPTURECHANGED, WM_CLOSE, WM_COPYDATA, WM_DESTROY, WM_DISPLAYCHANGE,
    WM_DPICHANGED, WM_ERASEBKGND, WM_HOTKEY, WM_KEYDOWN, WM_LBUTTONDOWN, WM_LBUTTONUP,
    WM_MOUSEACTIVATE, WM_MOUSEMOVE, WM_MOUSEWHEEL, WM_NULL, WM_PAINT, WM_POWERBROADCAST,
    WM_RBUTTONUP, WM_SETTINGCHANGE, WM_TIMER, WM_WTSSESSION_CHANGE, WNDCLASSEXW,
    WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_POPUP,
};

const FLYOUT_CLASS: PCWSTR = w!("PwnNits.Flyout");
const MUTEX_NAME: PCWSTR = w!("Local\\PwnNits.SingleInstance.v1");

const WM_TRAY: u32 = WM_APP + 1;
const WM_WORKER_REPLY: u32 = WM_APP + 2;
const WM_SHOW_FLYOUT: u32 = WM_APP + 3;
const WM_SHOW_SETTINGS: u32 = WM_APP + 4;
const WM_TRAY_SCROLL: u32 = WM_APP + 5;
const WM_MQTT_CMD: u32 = WM_APP + 6;
const WM_MOUSELEAVE: u32 = 0x02A3;
const COPYDATA_CLI_TAG: usize = 0x5057_4E4E;

const TRAY_UID: u32 = 1;
/// Stable unique GUID so Windows 11 remembers the user's pinned system tray position across restarts.
const TRAY_GUID: GUID = GUID::from_u128(0x9A4E_7B21_5C83_4F10_A8E2_6D19_5077_6E4E);

const TIMER_TRAY_RETRY: usize = 1;
const TIMER_OSD_HIDE: usize = 2;
const TIMER_RELEASE_HANDLES: usize = 3;
const TIMER_AUTOMATION: usize = 4;
const TIMER_TRANSITION: usize = 5;
const TIMER_WAKE_REAPPLY: usize = 6;
const TIMER_COLD_BOOT_RETRY: usize = 7;
const TIMER_EXPERIMENTAL: usize = 8;

const OSD_MS: u32 = 1600;
const RELEASE_MS: u32 = 3500;
const AUTOMATION_IDLE_MS: u32 = 2000;
const AUTOMATION_SCHED_MS: u32 = 15000;
const EXPERIMENTAL_POLL_MS: u32 = 3000;

const IDM_OPEN: usize = 1;
const IDM_LINK: usize = 2;
const IDM_TURNOFF: usize = 3;
const IDM_REFRESH: usize = 4;
const IDM_SETTINGS: usize = 5;
const IDM_AUTOSTART: usize = 6;
const IDM_EXIT: usize = 7;
const IDM_TOGGLE_HDR: usize = 8;
const IDM_TOGGLE_NIGHT_LIGHT: usize = 9;
const IDM_PROFILE_BASE: usize = 1000;
const IDM_INPUT_BASE: usize = 2000;

const WTS_CONSOLE_CONNECT: usize = 0x1;
const WTS_CONSOLE_DISCONNECT: usize = 0x2;
const WTS_SESSION_LOCK: usize = 0x7;
const WTS_SESSION_UNLOCK: usize = 0x8;
const DEVICE_NOTIFY_WINDOW_HANDLE: u32 = 0;

static APP_PTR: AtomicPtr<App> = AtomicPtr::new(std::ptr::null_mut());

struct App {
    hwnd: HWND,
    tx: Sender<WorkerCmd>,
    cfg: AppConfig,
    cpu_info: CpuPinInfo,
    theme: Theme,
    face: PCWSTR,
    tray_icon: HICON,
    displays: Vec<DisplayInfo>,
    flyout: FlyoutView,
    dims: DimManager,
    settings: Option<SettingsWindow>,
    last_settings_tab: Tab,
    scroll_hook: TrayScrollHook,
    automation: AutomationEngine,
    power_notify: Option<HPOWERNOTIFY>,
    first_power_event: bool,
    session_locked: bool,
    console_disconnected: bool,
    displays_powered_off: bool,
    startup_applied: bool,
    tracking_mouse: bool,
    wheel_accum: i32,
    hidden_at: u32,
    anchor: (i32, i32, bool),
    taskbar_created: u32,
    tray_retries: u32,
    use_tray_guid: bool,
    cold_boot_retries: u32,
    reapply_after_refresh: bool,
    hotkey_ok: Vec<bool>,
    /// Smooth transition targets (key -> target brightness)
    transition_targets: HashMap<String, u32>,
    /// Experimental: below-0% extra software dimming per monitor key (0..=below_zero_max_dark)
    extra_dim: HashMap<String, u32>,
    /// Experimental: last applied profile index for CycleProfile hotkey
    profile_cursor: usize,
    /// Experimental: lazy Ambient Light Sensor (never initializes COM unless enabled)
    ambient_sensor: AmbientSensor,
    /// Experimental: optional local MQTT bridge (None = 0 threads / 0 sockets)
    mqtt: Option<MqttBridge>,
    /// Guards against dropping `self.settings` while a modal prompt inside `on_click` is active
    in_settings_click: bool,
    destroying: bool,
}

fn main() {
    unsafe {
        let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
        let cpu_info = cpu::configure_low_impact_cpu();

        let args: Vec<String> = std::env::args().skip(1).collect();
        let open_settings = args.iter().any(|a| a == "--settings");
        let start_background = args.iter().any(|a| a == "--background");
        let cli_args: Vec<String> = args
            .iter()
            .filter(|a| a.as_str() != "--settings" && a.as_str() != "--background")
            .cloned()
            .collect();

        let _mutex = CreateMutexW(None, true, MUTEX_NAME);
        if GetLastError() == ERROR_ALREADY_EXISTS {
            if let Ok(existing) = FindWindowW(FLYOUT_CLASS, None) {
                if !cli_args.is_empty() {
                    let payload = cli_args.join("\n");
                    let cds = COPYDATASTRUCT {
                        dwData: COPYDATA_CLI_TAG,
                        cbData: payload.len() as u32,
                        lpData: payload.as_ptr() as *mut c_void,
                    };
                    let _ = SendMessageW(
                        existing,
                        WM_COPYDATA,
                        Some(WPARAM(0)),
                        Some(LPARAM(&cds as *const _ as isize)),
                    );
                } else {
                    let _ = AllowSetForegroundWindow(ASFW_ANY);
                    let msg = if open_settings {
                        WM_SHOW_SETTINGS
                    } else {
                        WM_SHOW_FLYOUT
                    };
                    let _ = PostMessageW(Some(existing), msg, WPARAM(0), LPARAM(0));
                }
            }
            return;
        }

        let hinst = HINSTANCE::from(GetModuleHandleW(None).unwrap_or_default());
        let wc = WNDCLASSEXW {
            cbSize: size_of::<WNDCLASSEXW>() as u32,
            lpfnWndProc: Some(flyout_wnd_proc),
            hInstance: hinst,
            hCursor: LoadCursorW(None, IDC_ARROW).unwrap_or_default(),
            lpszClassName: FLYOUT_CLASS,
            ..Default::default()
        };
        RegisterClassExW(&wc);

        let Ok(hwnd) = CreateWindowExW(
            WS_EX_TOOLWINDOW | WS_EX_TOPMOST,
            FLYOUT_CLASS,
            w!("PwnNits"),
            WS_POPUP,
            0,
            0,
            0,
            0,
            None,
            None,
            Some(hinst),
            None,
        ) else {
            return;
        };

        let corner = DWMWCP_ROUND;
        let _ = DwmSetWindowAttribute(
            hwnd,
            DWMWA_WINDOW_CORNER_PREFERENCE,
            &corner as *const _ as *const c_void,
            4,
        );

        let cfg = AppConfig::load();
        let theme = Theme::load(cfg.theme);
        let opts = WorkerOptions::from_config(&cfg);
        let tx = spawn_worker(hwnd, WM_WORKER_REPLY, opts);
        let face = pick_font_face();

        let power_notify = RegisterPowerSettingNotification(
            HANDLE(hwnd.0),
            &GUID_SESSION_DISPLAY_STATUS,
            windows::Win32::UI::WindowsAndMessaging::REGISTER_NOTIFICATION_FLAGS(
                DEVICE_NOTIFY_WINDOW_HANDLE,
            ),
        )
        .ok();
        let _ = WTSRegisterSessionNotification(hwnd, NOTIFY_FOR_THIS_SESSION);

        let app = Box::new(App {
            hwnd,
            tx,
            cfg,
            cpu_info,
            theme,
            face,
            tray_icon: HICON::default(),
            displays: Vec::new(),
            flyout: FlyoutView::new(),
            dims: DimManager::new(),
            settings: None,
            last_settings_tab: Tab::General,
            scroll_hook: TrayScrollHook::new(),
            automation: AutomationEngine::new(),
            power_notify,
            first_power_event: true,
            session_locked: false,
            console_disconnected: false,
            displays_powered_off: false,
            startup_applied: false,
            tracking_mouse: false,
            wheel_accum: 0,
            hidden_at: 0,
            anchor: (0, 0, true),
            taskbar_created: RegisterWindowMessageW(w!("TaskbarCreated")),
            tray_retries: 0,
            use_tray_guid: true,
            cold_boot_retries: 0,
            reapply_after_refresh: false,
            hotkey_ok: Vec::new(),
            transition_targets: HashMap::new(),
            extra_dim: HashMap::new(),
            profile_cursor: 0,
            ambient_sensor: AmbientSensor::new(),
            mqtt: None,
            in_settings_click: false,
            destroying: false,
        });
        let raw = Box::into_raw(app);
        APP_PTR.store(raw, Ordering::Relaxed);
        let app = &mut *raw;

        app.rebuild_tray_icon();
        if !app.tray_add_with_fallback() {
            SetTimer(Some(hwnd), TIMER_TRAY_RETRY, 2000, None);
        }
        if is_autostart_enabled() {
            set_autostart_enabled(true);
        }

        app.apply_hooks();
        app.sync_automation_timer();
        app.sync_experimental_services();
        let _ = app.tx.send(WorkerCmd::Refresh);

        if open_settings {
            app.open_settings();
        } else if start_background {
            set_eco_qos(true);
            SetTimer(Some(hwnd), TIMER_RELEASE_HANDLES, RELEASE_MS, None);
        } else {
            app.open_flyout(true);
        }

        let mut msg = MSG::default();
        while GetMessageW(&mut msg, None, 0, 0).as_bool() {
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }

        // Cleanup
        let app = Box::from_raw(raw);
        APP_PTR.store(std::ptr::null_mut(), Ordering::Relaxed);
        drop(app);
    }
}

unsafe extern "system" fn flyout_wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    let p = APP_PTR.load(Ordering::Relaxed);
    if p.is_null() {
        return unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) };
    }
    let app = unsafe { &mut *p };
    app.handle(msg, wparam, lparam)
        .unwrap_or_else(|| unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) })
}

fn loword(v: usize) -> u32 {
    (v & 0xFFFF) as u32
}

fn mouse_xy(l: LPARAM) -> (f32, f32) {
    ((l.0 & 0xFFFF) as i16 as f32, ((l.0 >> 16) & 0xFFFF) as i16 as f32)
}

impl App {
    fn handle(&mut self, msg: u32, w: WPARAM, l: LPARAM) -> Option<LRESULT> {
        unsafe {
            match msg {
                WM_TRAY => match loword(l.0 as usize) {
                    WM_LBUTTONUP => self.toggle_flyout(),
                    WM_RBUTTONUP => self.show_tray_menu(),
                    _ => {}
                },
                WM_SHOW_FLYOUT => self.open_flyout(true),
                WM_SHOW_SETTINGS => self.open_settings(),
                WM_TRAY_SCROLL => {
                    if self.cfg.tray_scroll_enabled && !self.is_blocked_by_lock() {
                        let notches = w.0 as isize as i32;
                        let dir = if self.cfg.tray_scroll_invert {
                            -notches
                        } else {
                            notches
                        };
                        let delta = dir * self.cfg.tray_scroll_amount as i32;
                        self.trigger_nudge(None, delta);
                    }
                }
                WM_MQTT_CMD => {
                    let cmd = *Box::from_raw(l.0 as *mut String);
                    if self.cfg.experimental.mqtt_enabled {
                        self.handle_mqtt_command(&cmd);
                    }
                }
                WM_COPYDATA => {
                    if self.cfg.experimental.cli_enabled && l.0 != 0 {
                        let cds = &*(l.0 as *const COPYDATASTRUCT);
                        if cds.dwData == COPYDATA_CLI_TAG && !cds.lpData.is_null() && cds.cbData > 0 {
                            let bytes = std::slice::from_raw_parts(
                                cds.lpData as *const u8,
                                cds.cbData as usize,
                            );
                            if let Ok(text) = std::str::from_utf8(bytes) {
                                let args: Vec<&str> = text.split('\n').collect();
                                self.handle_cli_command(&args);
                            }
                        }
                    }
                    return Some(LRESULT(1));
                }
                WM_WORKER_REPLY => {
                    let reply = *Box::from_raw(l.0 as *mut WorkerReply);
                    self.on_worker_reply(reply);
                }
                WM_HOTKEY => {
                    let idx = (w.0 as i32) - HK_BASE_ID;
                    if idx >= 0 {
                        self.on_hotkey(idx as usize);
                    }
                }
                WM_MOUSEACTIVATE => {
                    // Never steal focus from fullscreen games or active apps when showing OSD
                    if self.flyout.osd_mode {
                        return Some(LRESULT(MA_NOACTIVATE as isize));
                    }
                    return None;
                }
                WM_ACTIVATE if loword(w.0) == WA_INACTIVE => self.hide_flyout(),
                WM_ACTIVATE => {
                    if self.flyout.osd_mode {
                        self.flyout.osd_mode = false;
                        let _ = KillTimer(Some(self.hwnd), TIMER_OSD_HIDE);
                        self.flyout.rebuild(&self.displays, &self.cfg, &self.extra_dim);
                        self.place_flyout(SWP_NOACTIVATE);
                    }
                    return None;
                }
                WM_PAINT => {
                    self.flyout.paint(self.hwnd, &self.theme, &self.cfg, self.face);
                }
                WM_ERASEBKGND => return Some(LRESULT(1)),
                WM_LBUTTONDOWN => {
                    let (x, y) = mouse_xy(l);
                    match self.flyout.hit(x, y) {
                        Some(FlyoutHit::Slider(i)) => {
                            self.flyout.drag = Some(i);
                            self.flyout.focus = i;
                            SetCapture(self.hwnd);
                            let val = self.flyout.value_from_x(i, x);
                            self.apply_slider_value(i, val);
                        }
                        Some(FlyoutHit::Footer(btn)) => {
                            self.flyout.pressed_footer = Some(btn);
                            SetCapture(self.hwnd);
                            self.invalidate_flyout();
                        }
                        None => {}
                    }
                }
                WM_MOUSEMOVE => {
                    let (x, y) = mouse_xy(l);
                    if let Some(i) = self.flyout.drag {
                        let val = self.flyout.value_from_x(i, x);
                        self.apply_slider_value(i, val);
                    } else {
                        let h = self.flyout.hit(x, y);
                        if h != self.flyout.hover {
                            self.flyout.hover = h;
                            self.invalidate_flyout();
                        }
                        if !self.tracking_mouse {
                            let mut t = TRACKMOUSEEVENT {
                                cbSize: size_of::<TRACKMOUSEEVENT>() as u32,
                                dwFlags: TME_LEAVE,
                                hwndTrack: self.hwnd,
                                dwHoverTime: 0,
                            };
                            self.tracking_mouse = TrackMouseEvent(&mut t).is_ok();
                        }
                    }
                }
                WM_MOUSELEAVE => {
                    self.tracking_mouse = false;
                    if self.flyout.hover.take().is_some() {
                        self.invalidate_flyout();
                    }
                }
                WM_LBUTTONUP => {
                    let (x, y) = mouse_xy(l);
                    let pressed = self.flyout.pressed_footer.take();
                    let _ = ReleaseCapture();
                    if let Some(btn) = pressed {
                        self.invalidate_flyout();
                        if self.flyout.hit(x, y) == Some(FlyoutHit::Footer(btn)) {
                            self.on_footer_click(btn);
                        }
                    }
                }
                WM_CAPTURECHANGED => {
                    let mut dirty = false;
                    if self.flyout.drag.take().is_some() {
                        self.cfg.save();
                        dirty = true;
                    }
                    if self.flyout.pressed_footer.take().is_some() {
                        dirty = true;
                    }
                    if dirty {
                        self.invalidate_flyout();
                    }
                }
                WM_MOUSEWHEEL => {
                    let mut pt = POINT {
                        x: (l.0 & 0xFFFF) as i16 as i32,
                        y: ((l.0 >> 16) & 0xFFFF) as i16 as i32,
                    };
                    let _ = ScreenToClient(self.hwnd, &mut pt);
                    let idx = self.flyout.slider_at_y(pt.y as f32).unwrap_or(self.flyout.focus);
                    self.wheel_accum += ((w.0 >> 16) & 0xFFFF) as i16 as i32;
                    let steps = self.wheel_accum / WHEEL_DELTA as i32;
                    self.wheel_accum %= WHEEL_DELTA as i32;
                    if steps != 0 {
                        self.nudge_slider(idx, steps * 2);
                    }
                }
                WM_KEYDOWN => {
                    let i = self.flyout.focus;
                    match VIRTUAL_KEY(w.0 as u16) {
                        VK_ESCAPE => self.hide_flyout(),
                        VK_RIGHT | VK_UP => self.nudge_slider(i, 2),
                        VK_LEFT | VK_DOWN => self.nudge_slider(i, -2),
                        VK_PRIOR => self.nudge_slider(i, 10),
                        VK_NEXT => self.nudge_slider(i, -10),
                        VK_HOME => self.nudge_slider(i, -100),
                        VK_END => self.nudge_slider(i, 100),
                        VK_TAB if !self.flyout.sliders.is_empty() => {
                            let n = self.flyout.sliders.len();
                            let back = GetKeyState(VK_SHIFT.0 as i32) < 0;
                            self.flyout.focus = if back { (i + n - 1) % n } else { (i + 1) % n };
                            self.invalidate_flyout();
                        }
                        _ => {}
                    }
                }
                WM_DPICHANGED => {
                    self.flyout.dpi = loword(w.0);
                    self.invalidate_flyout();
                }
                WM_SETTINGCHANGE => {
                    if self.cfg.theme_update_detection
                        && l.0 != 0
                        && PCWSTR(l.0 as *const u16)
                            .to_string()
                            .is_ok_and(|s| s == "ImmersiveColorSet")
                    {
                        self.reload_theme();
                    }
                }
                WM_DISPLAYCHANGE => {
                    self.dims.sync_geometry();
                    if !self.is_blocked_by_lock() {
                        if self.cfg.auto_apply_brightness {
                            SetTimer(Some(self.hwnd), TIMER_WAKE_REAPPLY, 1800, None);
                        } else {
                            let _ = self.tx.send(WorkerCmd::Refresh);
                        }
                    }
                }
                WM_WTSSESSION_CHANGE => {
                    match w.0 {
                        WTS_SESSION_LOCK => self.session_locked = true,
                        WTS_CONSOLE_DISCONNECT => self.console_disconnected = true,
                        WTS_SESSION_UNLOCK | WTS_CONSOLE_CONNECT => {
                            if w.0 == WTS_SESSION_UNLOCK {
                                self.session_locked = false;
                            } else {
                                self.console_disconnected = false;
                            }
                            self.displays_powered_off = false;
                            self.apply_hooks();
                            self.sync_automation_timer();
                            if self.cfg.auto_apply_brightness {
                                SetTimer(Some(self.hwnd), TIMER_WAKE_REAPPLY, 1500, None);
                            }
                        }
                        _ => {}
                    }
                }
                WM_POWERBROADCAST => {
                    if self.cfg.power_state_detection {
                        match w.0 as u32 {
                            PBT_APMSUSPEND => {
                                // Stop all background DDC/CI traffic while entering sleep/hibernation
                                self.displays_powered_off = true;
                                self.transition_targets.clear();
                                let _ = KillTimer(Some(self.hwnd), TIMER_TRANSITION);
                            }
                            PBT_APMRESUMEAUTOMATIC | PBT_APMRESUMESUSPEND => {
                                self.displays_powered_off = false;
                                self.automation.on_system_wake();
                                self.apply_hooks();
                                self.sync_automation_timer();
                                if !self.is_blocked_by_lock() {
                                    SetTimer(Some(self.hwnd), TIMER_WAKE_REAPPLY, 2200, None);
                                }
                            }
                            PBT_POWERSETTINGCHANGE => {
                                let data = &*(l.0 as *const POWERBROADCAST_SETTING);
                                if data.PowerSetting == GUID_SESSION_DISPLAY_STATUS {
                                    if self.first_power_event {
                                        self.first_power_event = false;
                                    } else if data.Data[0] == 0 {
                                        // Displays powered OFF — suppress DDC/CI writes so monitors never lock up black
                                        self.displays_powered_off = true;
                                        self.transition_targets.clear();
                                        let _ = KillTimer(Some(self.hwnd), TIMER_TRANSITION);
                                    } else if data.Data[0] == 1 {
                                        // Monitor turned back ON — wait ~2s for DisplayPort DDC/CI bus init
                                        self.displays_powered_off = false;
                                        self.automation.on_system_wake();
                                        self.sync_automation_timer();
                                        if self.cfg.auto_apply_brightness
                                            || self.cfg.time_rules.iter().any(|r| r.enabled)
                                        {
                                            SetTimer(Some(self.hwnd), TIMER_WAKE_REAPPLY, 2000, None);
                                        }
                                    }
                                }
                            }
                            _ => {}
                        }
                    }
                    return Some(LRESULT(1));
                }
                WM_TIMER => self.on_timer(w.0),
                // Forwarded events from SettingsWindow
                WM_SETTINGS_PAINT => {
                    let exp_st = self.experimental_status();
                    if let Some(s) = &mut self.settings {
                        let cpu_summary = self.cpu_info.summary_line();
                        s.paint(
                            &self.theme,
                            &self.cfg,
                            &self.displays,
                            &cpu_summary,
                            &exp_st,
                            self.face,
                        );
                    }
                }
                WM_SETTINGS_CLICK => {
                    if self.in_settings_click || self.destroying {
                        return Some(LRESULT(0));
                    }
                    let (x, y) = mouse_xy(l);
                    // Clone displays so a worker reply during a modal prompt can't invalidate the slice.
                    let displays = self.displays.clone();
                    self.in_settings_click = true;
                    if let Some(s) = &mut self.settings {
                        s.on_click(x, y, &mut self.cfg, &displays);
                    }
                    self.in_settings_click = false;
                    if self.destroying {
                        self.settings = None;
                    } else {
                        self.process_settings_events();
                    }
                }
                WM_SETTINGS_MOVE => {
                    let (x, y) = mouse_xy(l);
                    if let Some(s) = &mut self.settings {
                        s.on_mouse_move(x, y);
                    }
                }
                WM_SETTINGS_UP => {
                    if let Some(s) = &mut self.settings {
                        s.on_mouse_up();
                    }
                }
                WM_SETTINGS_LEAVE => {
                    if let Some(s) = &mut self.settings {
                        s.on_mouse_leave();
                    }
                }
                WM_SETTINGS_DPI => {
                    if let Some(s) = &mut self.settings {
                        s.dpi = (w.0 as u32).max(96);
                        s.invalidate();
                    }
                }
                WM_SETTINGS_WHEEL => {
                    let delta = ((w.0 >> 16) & 0xFFFF) as i16 as i32;
                    if let Some(s) = &mut self.settings {
                        s.on_wheel(delta);
                    }
                }
                WM_SETTINGS_KEY => {
                    let handled = if let Some(s) = &mut self.settings {
                        s.on_key_capture(w.0 as u32, &mut self.cfg)
                    } else {
                        false
                    };
                    self.process_settings_events();
                    return Some(LRESULT(if handled { 1 } else { 0 }));
                }
                WM_SETTINGS_HIDE => {
                    if self.in_settings_click {
                        return Some(LRESULT(0));
                    }
                    if let Some(s) = &mut self.settings {
                        self.last_settings_tab = s.tab;
                        s.hide();
                    }
                    self.process_settings_events();
                    // Destroy Settings window on close so idle memory & GDI handles drop to zero
                    if let Some(s) = self.settings.take() {
                        let _ = DestroyWindow(s.hwnd);
                    }
                    self.schedule_idle_trim();
                }
                WM_CLOSE => self.hide_flyout(),
                WM_DESTROY => {
                    self.destroying = true;
                    unregister_all_hotkeys(self.hwnd, 64);
                    self.scroll_hook.disable();
                    if let Some(m) = self.mqtt.take() {
                        m.stop();
                    }
                    // Free any MQTT command strings still queued for this window.
                    let mut msg = MSG::default();
                    while windows::Win32::UI::WindowsAndMessaging::PeekMessageW(
                        &mut msg,
                        Some(self.hwnd),
                        WM_MQTT_CMD,
                        WM_MQTT_CMD,
                        windows::Win32::UI::WindowsAndMessaging::PM_REMOVE,
                    )
                        .as_bool()
                    {
                        if msg.lParam.0 != 0 {
                            drop(Box::from_raw(msg.lParam.0 as *mut String));
                        }
                    }
                    self.ambient_sensor.release();
                    self.dims.destroy_all();
                    self.tray_cmd(NIM_DELETE);
                    if let Some(pn) = self.power_notify.take() {
                        let _ = UnregisterPowerSettingNotification(pn);
                    }
                    let _ = WTSUnRegisterSessionNotification(self.hwnd);
                    if self.in_settings_click {
                        // Destroy HWND (unblocks any modal child dialog) but defer dropping SettingsWindow
                        // until `on_click` unwinds so we never UAF the active `&mut SettingsWindow`.
                        if let Some(s) = &self.settings {
                            let _ = DestroyWindow(s.hwnd);
                        }
                    } else if let Some(s) = self.settings.take() {
                        let _ = DestroyWindow(s.hwnd);
                    }
                    let _ = self.tx.send(WorkerCmd::Shutdown);
                    if !self.tray_icon.is_invalid() {
                        let _ = DestroyIcon(self.tray_icon);
                    }
                    PostQuitMessage(0);
                }
                m if m == self.taskbar_created && m != 0 => {
                    self.rebuild_tray_icon();
                    self.tray_add_with_fallback();
                    self.apply_hooks();
                }
                _ => return None,
            }
        }
        Some(LRESULT(0))
    }

    fn is_blocked_by_lock(&self) -> bool {
        self.console_disconnected || (self.cfg.disable_on_lock_screen && self.session_locked)
    }

    fn is_background_io_paused(&self) -> bool {
        self.is_blocked_by_lock() || self.displays_powered_off
    }

    fn on_timer(&mut self, id: usize) {
        unsafe {
            match id {
                TIMER_TRAY_RETRY => {
                    self.tray_retries += 1;
                    if self.tray_add_with_fallback() || self.tray_retries >= 60 {
                        let _ = KillTimer(Some(self.hwnd), TIMER_TRAY_RETRY);
                    }
                }
                TIMER_OSD_HIDE => {
                    if self.flyout.hover.is_some() || self.flyout.drag.is_some() {
                        SetTimer(Some(self.hwnd), TIMER_OSD_HIDE, OSD_MS, None);
                    } else {
                        self.hide_flyout();
                    }
                }
                TIMER_RELEASE_HANDLES => {
                    let _ = KillTimer(Some(self.hwnd), TIMER_RELEASE_HANDLES);
                    let settings_vis = self.settings.as_ref().is_some_and(|s| s.visible());
                    if !self.flyout_visible() && !settings_vis {
                        let _ = self.tx.send(WorkerCmd::Release);
                        set_eco_qos(true);
                        let _ = SetProcessWorkingSetSize(GetCurrentProcess(), usize::MAX, usize::MAX);
                    }
                }
                TIMER_AUTOMATION => {
                    if !self.is_background_io_paused() && !self.displays.is_empty() {
                        self.run_automation(false);
                    }
                }
                TIMER_TRANSITION => {
                    if !self.is_background_io_paused() {
                        self.step_transition();
                    }
                }
                TIMER_WAKE_REAPPLY => {
                    let _ = KillTimer(Some(self.hwnd), TIMER_WAKE_REAPPLY);
                    if !self.is_background_io_paused() {
                        // Refresh handles first, then re-apply saved brightness / schedules in on_worker_reply
                        self.reapply_after_refresh = true;
                        let _ = self.tx.send(WorkerCmd::Refresh);
                    }
                }
                TIMER_COLD_BOOT_RETRY => {
                    let _ = KillTimer(Some(self.hwnd), TIMER_COLD_BOOT_RETRY);
                    let _ = self.tx.send(WorkerCmd::Refresh);
                }
                TIMER_EXPERIMENTAL => {
                    if !self.is_background_io_paused() {
                        self.tick_experimental();
                    }
                }
                _ => {}
            }
        }
    }

    // --- Worker sync & Display Brightness ---

    fn on_worker_reply(&mut self, mut reply: WorkerReply) {
        // Experimental WMI Sync: laptop brightness-key change -> mirror onto external DDC/CI displays
        if let Some(wmi_val) = reply.wmi_external_brightness {
            if self.cfg.experimental.wmi_sync {
                let ext_keys: Vec<String> = self
                    .displays
                    .iter()
                    .filter(|d| !d.is_internal && d.method != CommMethod::None)
                    .map(|d| d.key.clone())
                    .collect();
                for k in ext_keys {
                    self.set_monitor_signed_brightness(&k, wmi_val as i32);
                }
                self.flyout.rebuild(&self.displays, &self.cfg, &self.extra_dim);
                if self.flyout_visible() {
                    self.invalidate_flyout();
                }
                self.tray_cmd(NIM_MODIFY);
                return;
            }
        }

        // Hydrate software-dimmed displays with their active DimManager level
        for d in &mut reply.displays {
            if d.method == CommMethod::Software {
                d.brightness = self.dims.value_for(&d.gdi_name);
            }
        }

        // Apply software nudge if this reply came from a hotkey/scroll nudge
        if let Some((ref target_key, delta)) = reply.soft_nudge {
            if !is_fullscreen_d3d_game() {
                let keep_above = self.top_windows();
                for d in &mut reply.displays {
                    if d.method == CommMethod::Software
                        && target_key.as_ref().is_none_or(|k| k == &d.key)
                    {
                        let next = (d.brightness as i32 + delta).clamp(0, 100) as u32;
                        d.brightness = next;
                        self.dims.set(&d.gdi_name, next, &keep_above);
                        self.cfg.monitor_cfg_mut(&d.key).last_brightness = Some(next);
                    }
                }
            }
        }

        // Persist last known brightness for hardware displays on nudge (separating SDR vs HDR)
        // and publish updated state over MQTT if connected.
        if reply.soft_nudge.is_some() {
            let mut mqtt_val: Option<i32> = None;
            for d in &reply.displays {
                if d.method != CommMethod::None {
                    if mqtt_val.is_none() {
                        mqtt_val = Some(d.brightness as i32);
                    }
                    if d.method != CommMethod::Software {
                        self.save_monitor_brightness_slot(&d.key, d.method, d.brightness);
                    }
                }
            }
            if let (Some(m), Some(v)) = (&self.mqtt, mqtt_val) {
                m.publish_state(v);
            }
        }

        self.displays = reply.displays;
        self.flyout.loaded = true;

        // Cold-boot / slow-monitor retry: if no adjustable displays answered on startup, retry shortly
        let has_adjustable = self.displays.iter().any(|d| d.method != CommMethod::None);
        if !has_adjustable && self.cold_boot_retries < 3 {
            self.cold_boot_retries += 1;
            unsafe {
                SetTimer(Some(self.hwnd), TIMER_COLD_BOOT_RETRY, 2500, None);
            }
        }

        // Startup actions (run once after initial display enumeration)
        if !self.startup_applied && has_adjustable {
            self.startup_applied = true;
            if self.cfg.apply_at_startup {
                self.reapply_known_brightness();
            }
            if self.cfg.check_schedule_at_startup && !self.cfg.time_rules.is_empty() {
                self.run_automation(true);
            }
        } else if self.reapply_after_refresh && has_adjustable {
            self.reapply_after_refresh = false;
            if self.cfg.auto_apply_brightness {
                self.reapply_known_brightness();
            }
            if self.cfg.time_rules.iter().any(|r| r.enabled) {
                self.run_automation(true);
            }
        }

        self.flyout.rebuild(&self.displays, &self.cfg, &self.extra_dim);
        if self.flyout_visible() {
            self.place_flyout(SWP_NOACTIVATE);
        }
        if let Some(s) = &self.settings {
            if s.visible() {
                s.invalidate();
            }
        }
        self.tray_cmd(NIM_MODIFY);
    }

    fn save_monitor_brightness_slot(&mut self, key: &str, method: CommMethod, val: u32) {
        let mc = self.cfg.monitor_cfg_mut(key);
        if method == CommMethod::HdrSdr {
            mc.last_hdr_brightness = Some(val);
        } else {
            mc.last_brightness = Some(val);
        }
    }

    fn reapply_known_brightness(&mut self) {
        let keep_above = self.top_windows();
        for d in &mut self.displays {
            let mc = self.cfg.monitor_cfg(&d.key);
            if mc.skip_auto_apply {
                continue;
            }
            let saved = if d.method == CommMethod::HdrSdr {
                mc.last_hdr_brightness
            } else {
                mc.last_brightness
            };
            if let Some(saved) = saved {
                d.brightness = saved;
                if d.method == CommMethod::Software {
                    self.dims.set(&d.gdi_name, saved, &keep_above);
                } else if d.method != CommMethod::None {
                    let _ = self.tx.send(WorkerCmd::SetBrightness {
                        key: d.key.clone(),
                        value: saved,
                    });
                }
            }
        }
    }

    fn set_monitor_brightness(&mut self, key: &str, value: u32) {
        let v = value.min(100);
        let keep_above = self.top_windows();
        let mut method_found = None;
        if let Some(d) = self.displays.iter_mut().find(|d| d.key == key) {
            d.brightness = v;
            method_found = Some(d.method);
            match d.method {
                CommMethod::Software => self.dims.set(&d.gdi_name, v, &keep_above),
                CommMethod::None => {}
                _ => {
                    let _ = self.tx.send(WorkerCmd::SetBrightness {
                        key: key.to_string(),
                        value: v,
                    });
                }
            }
        }
        if let Some(method) = method_found {
            self.save_monitor_brightness_slot(key, method, v);
        }
    }

    fn set_monitor_signed_brightness(&mut self, key: &str, signed_val: i32) {
        let allow_below = self.cfg.experimental.below_zero_dim;
        let min_v = if allow_below {
            -(self.cfg.experimental.below_zero_max_dark.clamp(10, 80) as i32)
        } else {
            0
        };
        let clamped = signed_val.clamp(min_v, 100);
        let keep_above = self.top_windows();
        let info = self
            .displays
            .iter()
            .find(|d| d.key == key)
            .map(|d| (d.method, d.gdi_name.clone()));
        let Some((method, gdi_name)) = info else {
            return;
        };

        if allow_below && method != CommMethod::Software && method != CommMethod::None {
            if clamped < 0 {
                let extra = (-clamped) as u32;
                self.extra_dim.insert(key.to_string(), extra);
                self.set_monitor_brightness(key, 0);
                // Overlay opacity corresponds to 100 - extra (so extra=40 -> 60% dim level)
                self.dims.set(&gdi_name, 100u32.saturating_sub(extra), &keep_above);
                if let Some(m) = &self.mqtt {
                    m.publish_state(clamped);
                }
                return;
            } else if self.extra_dim.remove(key).is_some() {
                self.dims.set(&gdi_name, 100, &keep_above);
            }
        }
        self.set_monitor_brightness(key, clamped.max(0) as u32);
        if let Some(m) = &self.mqtt {
            m.publish_state(clamped.max(0));
        }
    }

    fn apply_slider_value(&mut self, idx: usize, val: i32) {
        let Some(row) = self.flyout.sliders.get(idx).cloned() else {
            return;
        };
        let v = val.clamp(row.min_val, 100);
        if row.value == v {
            return;
        }
        match row.kind {
            SliderKind::Brightness => {
                if self.cfg.linked_levels {
                    let keys: Vec<String> = self.displays.iter().map(|d| d.key.clone()).collect();
                    for k in keys {
                        self.set_monitor_signed_brightness(&k, v);
                    }
                    for r in &mut self.flyout.sliders {
                        if r.kind == SliderKind::Brightness {
                            r.value = v.clamp(r.min_val, 100);
                        }
                    }
                } else {
                    self.set_monitor_signed_brightness(&row.monitor_key, v);
                    if let Some(r) = self.flyout.sliders.get_mut(idx) {
                        r.value = v;
                    }
                }
            }
            SliderKind::Contrast | SliderKind::Volume => {
                let pv = v.clamp(0, 100) as u32;
                if let Some(code) = FlyoutView::vcp_code(row.kind) {
                    if let Some(r) = self.flyout.sliders.get_mut(idx) {
                        r.value = pv as i32;
                    }
                    if let Some(d) = self.displays.iter_mut().find(|d| d.key == row.monitor_key) {
                        if row.kind == SliderKind::Contrast {
                            d.contrast = Some(pv);
                        } else {
                            d.volume = Some(pv);
                        }
                    }
                    let _ = self.tx.send(WorkerCmd::SetVcp {
                        key: row.monitor_key,
                        code,
                        percent: pv,
                    });
                }
            }
        }
        self.invalidate_flyout();
        self.tray_cmd(NIM_MODIFY);
    }

    fn nudge_slider(&mut self, idx: usize, delta: i32) {
        if let Some(r) = self.flyout.sliders.get(idx) {
            let next = (r.value + delta).clamp(r.min_val, 100);
            self.apply_slider_value(idx, next);
        }
    }

    // --- Hotkeys & Scroll ---

    fn on_hotkey(&mut self, idx: usize) {
        if self.is_blocked_by_lock() {
            return;
        }
        let Some(hk) = self.cfg.hotkeys.get(idx).cloned() else {
            return;
        };
        if hk.target_monitor.is_some() && self.cfg.hotkeys_break_linked && self.cfg.linked_levels {
            self.cfg.linked_levels = false;
            self.cfg.save();
        }
        match hk.action {
            HotkeyAction::BrightnessUp => {
                self.trigger_nudge(hk.target_monitor, hk.amount as i32);
            }
            HotkeyAction::BrightnessDown => {
                self.trigger_nudge(hk.target_monitor, -(hk.amount as i32));
            }
            HotkeyAction::SetBrightness => {
                let target = hk.amount.min(100) as i32;
                if let Some(k) = hk.target_monitor {
                    self.set_monitor_signed_brightness(&k, target);
                } else {
                    let keys: Vec<String> = self.displays.iter().map(|d| d.key.clone()).collect();
                    for k in keys {
                        self.set_monitor_signed_brightness(&k, target);
                    }
                }
                self.cfg.save();
                self.flyout.rebuild(&self.displays, &self.cfg, &self.extra_dim);
                self.flash_osd();
            }
            HotkeyAction::ContrastUp => {
                let _ = self.tx.send(WorkerCmd::NudgeVcp {
                    target_key: hk.target_monitor,
                    code: VCP_CONTRAST,
                    delta: hk.amount as i32,
                });
                self.flash_osd();
            }
            HotkeyAction::ContrastDown => {
                let _ = self.tx.send(WorkerCmd::NudgeVcp {
                    target_key: hk.target_monitor,
                    code: VCP_CONTRAST,
                    delta: -(hk.amount as i32),
                });
                self.flash_osd();
            }
            HotkeyAction::CycleProfile => {
                if self.cfg.experimental.profiles_enabled && !self.cfg.experimental.profiles.is_empty() {
                    let idx = self.profile_cursor % self.cfg.experimental.profiles.len();
                    self.profile_cursor = (idx + 1) % self.cfg.experimental.profiles.len();
                    self.apply_profile(idx);
                    self.flash_osd();
                }
            }
            HotkeyAction::ToggleHdr => {
                if self.cfg.experimental.hdr_night_light {
                    let _ = self.tx.send(WorkerCmd::ToggleHdr {
                        key: hk.target_monitor,
                        state: None,
                    });
                }
            }
            HotkeyAction::TurnOffDisplays => {
                self.trigger_turn_off_displays();
            }
        }
    }

    fn trigger_nudge(&mut self, target_key: Option<String>, delta: i32) {
        if self.cfg.experimental.below_zero_dim && !self.displays.is_empty() {
            let targets: Vec<(String, i32)> = self
                .displays
                .iter()
                .filter(|d| {
                    d.method != CommMethod::None
                        && target_key.as_ref().is_none_or(|k| k == &d.key)
                })
                .map(|d| {
                    let extra = self.extra_dim.get(&d.key).copied().unwrap_or(0) as i32;
                    let cur = if extra > 0 { -extra } else { d.brightness as i32 };
                    (d.key.clone(), cur + delta)
                })
                .collect();
            for (k, next) in targets {
                self.set_monitor_signed_brightness(&k, next);
            }
            self.flyout.rebuild(&self.displays, &self.cfg, &self.extra_dim);
            self.flash_osd();
            return;
        }
        let _ = self.tx.send(WorkerCmd::Nudge { target_key, delta });
        self.flash_osd();
    }

    fn flash_osd(&mut self) {
        let allow = match self.cfg.overlay_mode {
            OverlayMode::Always => true,
            OverlayMode::Never => false,
            OverlayMode::ExceptGames => !is_fullscreen_d3d_game(),
        };
        unsafe {
            if self.flyout_visible() {
                if self.flyout.osd_mode {
                    SetTimer(Some(self.hwnd), TIMER_OSD_HIDE, OSD_MS, None);
                }
                self.invalidate_flyout();
            } else if allow {
                self.open_flyout(false);
                SetTimer(Some(self.hwnd), TIMER_OSD_HIDE, OSD_MS, None);
            } else {
                SetTimer(Some(self.hwnd), TIMER_RELEASE_HANDLES, RELEASE_MS, None);
            }
        }
    }

    fn trigger_turn_off_displays(&self) {
        let hardware = self.cfg.turn_off_mode == TurnOffMode::Hardware;
        let _ = self.tx.send(WorkerCmd::TurnOffDisplays {
            hardware,
            signal: self.cfg.power_signal,
        });
    }

    // --- Automation (Time Schedules & Idle Dimming) ---

    fn sync_automation_timer(&self) {
        let has_idle = self.cfg.idle.enabled;
        let has_sched = self.cfg.time_rules.iter().any(|r| r.enabled);
        unsafe {
            if has_idle {
                SetTimer(Some(self.hwnd), TIMER_AUTOMATION, AUTOMATION_IDLE_MS, None);
            } else if has_sched {
                SetTimer(Some(self.hwnd), TIMER_AUTOMATION, AUTOMATION_SCHED_MS, None);
            } else {
                let _ = KillTimer(Some(self.hwnd), TIMER_AUTOMATION);
            }
        }
    }

    fn run_automation(&mut self, force: bool) {
        let cur: HashMap<String, u32> = self
            .displays
            .iter()
            .map(|d| (d.key.clone(), d.brightness))
            .collect();
        let res = self.automation.tick(&self.cfg, &cur, force);

        let mut targets: HashMap<String, u32> = HashMap::new();
        if let Some(g) = res.global_target {
            for d in &self.displays {
                let mc = self.cfg.monitor_cfg(&d.key);
                if !(res.entered_idle && mc.skip_auto_apply) && d.method != CommMethod::None {
                    targets.insert(d.key.clone(), g);
                }
            }
        }
        for (k, v) in res.per_monitor_targets {
            targets.insert(k, v);
        }

        if targets.is_empty() {
            return;
        }

        let step_ms = AutomationEngine::transition_step_ms(self.cfg.transition_speed);
        if step_ms == 0 || res.entered_idle || res.exited_idle || self.cfg.animate_between_times {
            for (k, v) in targets {
                self.set_monitor_brightness(&k, v);
            }
            self.flyout.rebuild(&self.displays, &self.cfg, &self.extra_dim);
            if self.flyout_visible() {
                self.invalidate_flyout();
            }
            self.tray_cmd(NIM_MODIFY);
        } else {
            self.transition_targets = targets;
            unsafe {
                SetTimer(Some(self.hwnd), TIMER_TRANSITION, step_ms, None);
            }
        }
    }

    fn step_transition(&mut self) {
        if self.transition_targets.is_empty() {
            unsafe {
                let _ = KillTimer(Some(self.hwnd), TIMER_TRANSITION);
            }
            return;
        }
        let mut updates = Vec::new();
        let mut done_keys = Vec::new();
        for (k, &target) in &self.transition_targets {
            if let Some(d) = self.displays.iter().find(|d| &d.key == k) {
                let diff = target as i32 - d.brightness as i32;
                if diff.abs() <= 2 {
                    updates.push((k.clone(), target));
                    done_keys.push(k.clone());
                } else {
                    let step = (diff / 4).clamp(-6, 6);
                    let step = if step == 0 { diff.signum() } else { step };
                    updates.push((k.clone(), (d.brightness as i32 + step).clamp(0, 100) as u32));
                }
            } else {
                done_keys.push(k.clone());
            }
        }
        for (k, v) in updates {
            self.set_monitor_brightness(&k, v);
        }
        for k in done_keys {
            self.transition_targets.remove(&k);
        }
        self.flyout.rebuild(&self.displays, &self.cfg, &self.extra_dim);
        if self.flyout_visible() {
            self.invalidate_flyout();
        }
        if self.transition_targets.is_empty() {
            unsafe {
                let _ = KillTimer(Some(self.hwnd), TIMER_TRANSITION);
            }
        }
    }

    // --- Flyout & Settings Window ---

    fn top_windows(&self) -> Vec<HWND> {
        let mut out = Vec::new();
        if self.flyout_visible() {
            out.push(self.hwnd);
        }
        if let Some(s) = &self.settings {
            if s.visible() {
                out.push(s.hwnd);
            }
        }
        out
    }

    fn flyout_visible(&self) -> bool {
        unsafe { IsWindowVisible(self.hwnd).as_bool() }
    }

    fn invalidate_flyout(&self) {
        unsafe {
            let _ = InvalidateRect(Some(self.hwnd), None, false);
        }
    }

    fn toggle_flyout(&mut self) {
        let since_hide = unsafe { GetTickCount() }.wrapping_sub(self.hidden_at);
        if self.flyout_visible() && self.flyout.osd_mode {
            self.flyout.osd_mode = false;
            unsafe {
                let _ = KillTimer(Some(self.hwnd), TIMER_OSD_HIDE);
                let _ = SetForegroundWindow(self.hwnd);
            }
            self.flyout.rebuild(&self.displays, &self.cfg, &self.extra_dim);
            self.place_flyout(SWP_NOACTIVATE);
        } else if self.flyout_visible() {
            self.hide_flyout();
        } else if since_hide > 280 {
            self.open_flyout(true);
        }
    }

    fn open_flyout(&mut self, interactive: bool) {
        unsafe {
            set_eco_qos(false);
            let _ = KillTimer(Some(self.hwnd), TIMER_RELEASE_HANDLES);
            let dark = BOOL::from(self.theme.dark);
            let _ = DwmSetWindowAttribute(
                self.hwnd,
                DWMWA_USE_IMMERSIVE_DARK_MODE,
                &dark as *const _ as *const c_void,
                4,
            );

            let mut pt = POINT::default();
            let _ = GetCursorPos(&mut pt);
            let hm = MonitorFromPoint(pt, MONITOR_DEFAULTTONEAREST);
            let mut mi = MONITORINFO {
                cbSize: size_of::<MONITORINFO>() as u32,
                ..Default::default()
            };
            let _ = GetMonitorInfoW(hm, &mut mi);
            let (mut dx, mut dy) = (96u32, 96u32);
            let _ = GetDpiForMonitor(hm, MDT_EFFECTIVE_DPI, &mut dx, &mut dy);
            self.flyout.dpi = dx.max(96);
            self.flyout.osd_mode = !interactive;
            self.flyout.hover = None;
            self.flyout.rebuild(&self.displays, &self.cfg, &self.extra_dim);

            let margin = self.flyout.px(12.0);
            let (wa, mr) = (mi.rcWork, mi.rcMonitor);
            let (w, _) = self.flyout.size();
            // Respect left-side / RTL Windows 11 tray positions as well as standard bottom-right
            let tray_on_left = wa.left > mr.left || (interactive && pt.x < (mr.left + mr.right) / 2);
            let x = if tray_on_left {
                wa.left + margin
            } else {
                wa.right - w - margin
            };
            // Leave extra bottom clearance when Windows auto-hide taskbar is active (rcWork == rcMonitor)
            let autohide_clearance = if wa.bottom == mr.bottom && wa.top == mr.top {
                self.flyout.px(48.0)
            } else {
                0
            };
            self.anchor = if wa.top > mr.top {
                (x, wa.top + margin, false)
            } else {
                (x, wa.bottom - margin - autohide_clearance, true)
            };

            if interactive {
                self.place_flyout(SWP_SHOWWINDOW);
                let _ = SetForegroundWindow(self.hwnd);
                if self.cfg.check_current_values || self.displays.is_empty() {
                    let _ = self.tx.send(WorkerCmd::Refresh);
                }
            } else {
                self.place_flyout(SWP_SHOWWINDOW | SWP_NOACTIVATE);
            }
        }
    }

    fn place_flyout(&self, flags: SET_WINDOW_POS_FLAGS) {
        let (w, h) = self.flyout.size();
        let (x, y, bottom) = self.anchor;
        let y = if bottom { y - h } else { y };
        unsafe {
            let _ = SetWindowPos(self.hwnd, Some(HWND_TOPMOST), x, y, w, h, flags);
            self.invalidate_flyout();
        }
    }

    fn hide_flyout(&mut self) {
        self.flyout.osd_mode = false;
        unsafe {
            let _ = KillTimer(Some(self.hwnd), TIMER_OSD_HIDE);
        }
        if !self.flyout_visible() {
            return;
        }
        unsafe {
            let _ = ReleaseCapture();
            let _ = ShowWindow(self.hwnd, SW_HIDE);
            self.hidden_at = GetTickCount();
        }
        self.tray_cmd(NIM_MODIFY);
        self.schedule_idle_trim();
    }

    fn schedule_idle_trim(&self) {
        unsafe {
            SetTimer(Some(self.hwnd), TIMER_RELEASE_HANDLES, RELEASE_MS, None);
        }
    }

    fn on_footer_click(&mut self, btn: FooterBtn) {
        match btn {
            FooterBtn::Link => {
                self.cfg.linked_levels = !self.cfg.linked_levels;
                self.cfg.save();
                self.invalidate_flyout();
            }
            FooterBtn::PowerOff => {
                self.hide_flyout();
                self.trigger_turn_off_displays();
            }
            FooterBtn::Refresh => {
                let _ = self.tx.send(WorkerCmd::Refresh);
            }
            FooterBtn::Settings => {
                self.hide_flyout();
                self.open_settings();
            }
        }
    }

    fn open_settings(&mut self) {
        set_eco_qos(false);
        if self.settings.is_none() {
            let (big_icon, small_icon) = unsafe {
                let hinst = HINSTANCE::from(GetModuleHandleW(None).unwrap_or_default());
                let dpi = GetDpiForSystem();
                let big = LoadImageW(
                    Some(hinst),
                    PCWSTR(1 as *const u16),
                    IMAGE_ICON,
                    GetSystemMetricsForDpi(SM_CXICON, dpi),
                    GetSystemMetricsForDpi(SM_CYICON, dpi),
                    LR_SHARED,
                )
                .map(|h| HICON(h.0))
                .unwrap_or_else(|_| {
                    make_tray_icon(GetSystemMetricsForDpi(SM_CXICON, dpi), 0x4CC2FF, self.cfg.tray_icon_style)
                });
                let small = LoadImageW(
                    Some(hinst),
                    PCWSTR(1 as *const u16),
                    IMAGE_ICON,
                    GetSystemMetricsForDpi(SM_CXSMICON, dpi),
                    GetSystemMetricsForDpi(SM_CYSMICON, dpi),
                    LR_SHARED,
                )
                .map(|h| HICON(h.0))
                .unwrap_or(big);
                (big, small)
            };
            self.settings = SettingsWindow::create(self.hwnd, big_icon, small_icon, self.theme.dark);
            if let Some(s) = &mut self.settings {
                s.tab = self.last_settings_tab;
            }
        }
        if let Some(s) = &mut self.settings {
            s.hotkey_ok = self.hotkey_ok.clone();
            s.set_dark_chrome(self.theme.dark);
            s.show();
        }
    }

    fn process_settings_events(&mut self) {
        let events = if let Some(s) = &mut self.settings {
            s.drain_events()
        } else {
            return;
        };

        for ev in events {
            match ev {
                SettingsEvent::PauseHotkeys(pause) => {
                    if pause {
                        unregister_all_hotkeys(self.hwnd, 64);
                    } else {
                        self.apply_hooks();
                    }
                }
                SettingsEvent::ConfigChanged {
                    need_rehook,
                    need_refresh,
                } => {
                    self.cfg.save();
                    self.reload_theme();
                    let _ = self
                        .tx
                        .send(WorkerCmd::UpdateOptions(WorkerOptions::from_config(&self.cfg)));
                    if need_rehook {
                        self.apply_hooks();
                    }
                    if need_refresh {
                        let _ = self.tx.send(WorkerCmd::Refresh);
                    }
                    self.sync_automation_timer();
                    self.sync_experimental_services();
                    self.flyout.rebuild(&self.displays, &self.cfg, &self.extra_dim);
                    if self.flyout_visible() {
                        self.place_flyout(SWP_NOACTIVATE);
                    }
                }
                SettingsEvent::GenerateReport => self.generate_report(),
                SettingsEvent::ResetConfig => {
                    self.cfg = AppConfig::default();
                    self.cfg.save();
                    self.reload_theme();
                    self.apply_hooks();
                    self.sync_automation_timer();
                    self.sync_experimental_services();
                    let _ = self
                        .tx
                        .send(WorkerCmd::UpdateOptions(WorkerOptions::from_config(&self.cfg)));
                    let _ = self.tx.send(WorkerCmd::Refresh);
                    if let Some(s) = &self.settings {
                        show_info_box(s.hwnd, "Reset Settings", "All settings have been restored to defaults.");
                    }
                }
                SettingsEvent::ApplyProfile(idx) => {
                    self.apply_profile(idx);
                    if let Some(s) = &self.settings {
                        s.invalidate();
                    }
                }
                SettingsEvent::SwitchInput { key, vcp_val } => {
                    let _ = self.tx.send(WorkerCmd::SetInput { key, vcp_val });
                }
                SettingsEvent::ToggleHdr(key) => {
                    let _ = self.tx.send(WorkerCmd::ToggleHdr { key, state: None });
                }
                SettingsEvent::ToggleNightLight => {
                    let _ = toggle_night_light_with_feedback();
                    if let Some(s) = &self.settings {
                        s.invalidate();
                    }
                }
            }
        }
    }

    // --- Experimental Services (Zero overhead when disabled) ---

    fn sync_experimental_services(&mut self) {
        let exp = &self.cfg.experimental;

        // Clear any extra-dark overlays if below-0% dimming was disabled
        if !exp.below_zero_dim && !self.extra_dim.is_empty() {
            let keep_above = self.top_windows();
            for (k, _) in self.extra_dim.drain() {
                if let Some(d) = self.displays.iter().find(|d| d.key == k) {
                    self.dims.set(&d.gdi_name, 100, &keep_above);
                }
            }
        }

        // Release Ambient Light Sensor COM object immediately when disabled; otherwise
        // forget the last applied target so changed min/max limits apply on the next tick.
        if !exp.ambient_sensor {
            self.ambient_sensor.release();
        } else {
            self.ambient_sensor.last_target_pct = None;
        }

        // Arm TIMER_EXPERIMENTAL strictly when Ambient Sensor or WMI Sync is enabled
        unsafe {
            if exp.ambient_sensor || exp.wmi_sync {
                SetTimer(Some(self.hwnd), TIMER_EXPERIMENTAL, EXPERIMENTAL_POLL_MS, None);
            } else {
                let _ = KillTimer(Some(self.hwnd), TIMER_EXPERIMENTAL);
            }
        }

        // Start, restart, or stop local MQTT bridge strictly according to toggle
        if exp.mqtt_enabled {
            let need_start = self
                .mqtt
                .as_ref()
                .is_none_or(|m| {
                    !m.matches(&exp.mqtt_broker, &exp.mqtt_topic, &exp.mqtt_user, &exp.mqtt_pass)
                });
            if need_start {
                if let Some(old) = self.mqtt.take() {
                    old.stop();
                }
                self.mqtt = Some(MqttBridge::start(
                    exp.mqtt_broker.clone(),
                    exp.mqtt_topic.clone(),
                    exp.mqtt_user.clone(),
                    exp.mqtt_pass.clone(),
                    self.hwnd,
                    WM_MQTT_CMD,
                ));
            }
        } else if let Some(old) = self.mqtt.take() {
            old.stop();
        }
    }

    fn tick_experimental(&mut self) {
        if self.cfg.experimental.ambient_sensor {
            if let Some(lux) = self.ambient_sensor.read_lux() {
                let target = AmbientSensor::lux_to_pct(
                    lux,
                    self.cfg.experimental.ambient_min,
                    self.cfg.experimental.ambient_max,
                );
                let prev = self.ambient_sensor.last_target_pct;
                // Hysteresis of 5% avoids hunting/flickering under slight light variations
                if prev.is_none_or(|p| (p as i32 - target as i32).abs() >= 5) {
                    self.ambient_sensor.last_target_pct = Some(target);
                    let keys: Vec<String> = self
                        .displays
                        .iter()
                        .filter(|d| d.method != CommMethod::None)
                        .map(|d| d.key.clone())
                        .collect();
                    for k in keys {
                        self.set_monitor_signed_brightness(&k, target as i32);
                    }
                    self.flyout.rebuild(&self.displays, &self.cfg, &self.extra_dim);
                    self.tray_cmd(NIM_MODIFY);
                }
            }
        }
        if self.cfg.experimental.wmi_sync {
            let _ = self.tx.send(WorkerCmd::PollWmiSync);
        }
    }

    fn experimental_status(&self) -> ExperimentalStatus {
        let night_light_on = if self.cfg.experimental.hdr_night_light {
            is_night_light_on()
        } else {
            None
        };
        let ambient_text = if !self.cfg.experimental.ambient_sensor {
            "Automatically adjust brightness from your PC's built-in ambient light sensor (laptops / 2-in-1s).".to_string()
        } else if let Some(lux) = self.ambient_sensor.last_lux {
            format!("Active · Sensor reading: {:.1} lux", lux)
        } else {
            match self.ambient_sensor.status {
                SensorStatus::AccessDenied => "Enabled · Sensor access denied (check Windows privacy settings).",
                SensorStatus::NotReady => "Enabled · Sensor found but not ready / no reading yet.",
                SensorStatus::Unknown => "Enabled · Waiting for first sensor reading...",
                SensorStatus::NotFound | SensorStatus::Ok => "Enabled · No ambient light sensor detected on this PC.",
            }
            .to_string()
        };
        let mqtt_text = if let Some(m) = &self.mqtt {
            format!("Status: {}", m.status_text())
        } else {
            "Connect to your local MQTT broker (100% disabled & zero sockets while Off).".to_string()
        };
        ExperimentalStatus {
            night_light_on,
            ambient_text,
            mqtt_text,
        }
    }

    fn apply_profile(&mut self, idx: usize) {
        let Some(prof) = self.cfg.experimental.profiles.get(idx).cloned() else {
            return;
        };
        let keys: Vec<String> = self.displays.iter().map(|d| d.key.clone()).collect();
        for k in keys {
            let val = prof.per_monitor.get(&k).copied().unwrap_or(prof.brightness);
            self.set_monitor_signed_brightness(&k, val as i32);
            if let Some(&c) = prof.per_monitor_contrast.get(&k) {
                if let Some(d) = self.displays.iter_mut().find(|d| d.key == k) {
                    if d.supports_ddc_features {
                        d.contrast = Some(c);
                        let _ = self.tx.send(WorkerCmd::SetVcp {
                            key: k.clone(),
                            code: VCP_CONTRAST,
                            percent: c,
                        });
                    }
                }
            }
        }
        self.cfg.save();
        self.flyout.rebuild(&self.displays, &self.cfg, &self.extra_dim);
        if self.flyout_visible() {
            self.invalidate_flyout();
        }
        self.tray_cmd(NIM_MODIFY);
    }

    fn handle_cli_command(&mut self, args: &[&str]) {
        let mut target_mon: Option<String> = None;
        let mut i = 0;
        while i < args.len() {
            match args[i] {
                "--monitor" if i + 1 < args.len() => {
                    let sel = args[i + 1];
                    if let Ok(num) = sel.parse::<usize>() {
                        if num >= 1 && num <= self.displays.len() {
                            target_mon = Some(self.displays[num - 1].key.clone());
                        }
                    } else if let Some(d) = self
                        .displays
                        .iter()
                        .find(|d| d.name.to_lowercase().contains(&sel.to_lowercase()))
                    {
                        target_mon = Some(d.key.clone());
                    }
                    i += 2;
                }
                "--set" if i + 1 < args.len() => {
                    if let Ok(v) = args[i + 1].parse::<i32>() {
                        if let Some(k) = &target_mon {
                            self.set_monitor_signed_brightness(k, v);
                        } else {
                            let keys: Vec<String> =
                                self.displays.iter().map(|d| d.key.clone()).collect();
                            for k in keys {
                                self.set_monitor_signed_brightness(&k, v);
                            }
                        }
                        self.flyout.rebuild(&self.displays, &self.cfg, &self.extra_dim);
                        self.flash_osd();
                    }
                    i += 2;
                }
                "--offset" if i + 1 < args.len() => {
                    if let Ok(delta) = args[i + 1].parse::<i32>() {
                        self.trigger_nudge(target_mon.clone(), delta);
                    }
                    i += 2;
                }
                "--profile" if i + 1 < args.len() => {
                    let want = args[i + 1].to_lowercase();
                    if let Some(idx) = self
                        .cfg
                        .experimental
                        .profiles
                        .iter()
                        .position(|p| p.name.to_lowercase() == want)
                    {
                        self.apply_profile(idx);
                        self.flash_osd();
                    }
                    i += 2;
                }
                "--input" if i + 1 < args.len() => {
                    let raw = args[i + 1];
                    let val = if let Some(hex) = raw.strip_prefix("0x").or_else(|| raw.strip_prefix("0X")) {
                        u32::from_str_radix(hex, 16).ok()
                    } else {
                        raw.parse::<u32>().ok()
                    };
                    if let Some(vcp_val) = val {
                        let key = target_mon.clone().or_else(|| {
                            self.displays
                                .iter()
                                .find(|d| d.supports_ddc_features)
                                .map(|d| d.key.clone())
                        });
                        if let Some(k) = key {
                            let _ = self.tx.send(WorkerCmd::SetInput { key: k, vcp_val });
                        }
                    }
                    i += 2;
                }
                "--hdr" if i + 1 < args.len() => {
                    let st = match args[i + 1].to_lowercase().as_str() {
                        "on" | "1" | "true" => Some(true),
                        "off" | "0" | "false" => Some(false),
                        _ => None,
                    };
                    let _ = self.tx.send(WorkerCmd::ToggleHdr {
                        key: target_mon.clone(),
                        state: st,
                    });
                    i += 2;
                }
                "--night-light" => {
                    let _ = toggle_night_light_with_feedback();
                    i += 1;
                }
                "--turn-off" => {
                    self.trigger_turn_off_displays();
                    i += 1;
                }
                "--refresh" => {
                    let _ = self.tx.send(WorkerCmd::Refresh);
                    i += 1;
                }
                _ => i += 1,
            }
        }
    }

    fn handle_mqtt_command(&mut self, payload: &str) {
        let p = payload.trim();
        let lower = p.to_lowercase();
        if lower == "off" || lower == "sleep" {
            self.trigger_turn_off_displays();
        } else if lower == "hdr:on" {
            let _ = self.tx.send(WorkerCmd::ToggleHdr {
                key: None,
                state: Some(true),
            });
        } else if lower == "hdr:off" {
            let _ = self.tx.send(WorkerCmd::ToggleHdr {
                key: None,
                state: Some(false),
            });
        } else if lower == "hdr:toggle" {
            let _ = self.tx.send(WorkerCmd::ToggleHdr {
                key: None,
                state: None,
            });
        } else if lower == "nightlight:toggle" {
            let _ = toggle_night_light_with_feedback();
        } else if let Some(name) = lower.strip_prefix("profile:") {
            if let Some(idx) = self
                .cfg
                .experimental
                .profiles
                .iter()
                .position(|pr| pr.name.to_lowercase() == name.trim())
            {
                self.apply_profile(idx);
            }
        } else if p.starts_with('+') || p.starts_with('-') {
            // Signed payloads are ALWAYS relative nudges, independent of other settings.
            if let Ok(delta) = p.parse::<i32>() {
                self.trigger_nudge(None, delta);
            }
        } else if let Ok(v) = p.strip_prefix('=').unwrap_or(p).trim().parse::<i32>() {
            // Absolute value: "50", or "=-20" for an explicit below-zero target.
            let keys: Vec<String> = self
                .displays
                .iter()
                .filter(|d| d.method != CommMethod::None)
                .map(|d| d.key.clone())
                .collect();
            for k in keys {
                self.set_monitor_signed_brightness(&k, v);
            }
            self.flyout.rebuild(&self.displays, &self.cfg, &self.extra_dim);
            self.tray_cmd(NIM_MODIFY);
        }
    }

    fn generate_report(&self) {
        let mut out = String::new();
        out.push_str("=== PwnNits Diagnostic Report ===\n\n");
        out.push_str(&format!("Config Path: {}\n", AppConfig::config_path().display()));
        out.push_str(&format!("CPU Isolation: {}\n", self.cpu_info.summary_line()));
        out.push_str(&format!(
            "CPU Details: hybrid={}, logical={}, e_cores={}, p_cores={}, pinned_cpu=#{}, cpu_set_id={}, mask=0x{:X}, affinity_ok={}, low_prio_ok={}, low_mem_ok={}\n",
            self.cpu_info.is_hybrid,
            self.cpu_info.total_logical,
            self.cpu_info.e_core_threads,
            self.cpu_info.p_core_threads,
            self.cpu_info.pinned_logical_idx,
            self.cpu_info.pinned_cpu_set_id,
            self.cpu_info.affinity_mask,
            self.cpu_info.affinity_applied,
            self.cpu_info.low_priority_applied,
            self.cpu_info.low_mem_priority_applied,
        ));
        out.push_str(&format!("Detected Displays: {}\n\n", self.displays.len()));
        for (i, d) in self.displays.iter().enumerate() {
            out.push_str(&format!(
                "[Display {}] {}\n  Internal ID: {}\n  GDI: {}\n  Key: {}\n  Method: {}\n  Brightness: {}% (Max: {})\n  HDR Supported: {}, Active: {}\n  DDC Contrast: {:?}, Volume: {:?}\n\n",
                i + 1,
                d.name,
                d.internal_id,
                d.gdi_name,
                d.key,
                d.method.label(),
                d.brightness,
                d.max_brightness,
                d.hdr_supported,
                d.hdr_active,
                d.contrast,
                d.volume,
            ));
        }
        let mut safe_cfg = self.cfg.clone();
        if !safe_cfg.experimental.mqtt_user.is_empty() {
            safe_cfg.experimental.mqtt_user = "<redacted>".into();
        }
        safe_cfg.experimental.mqtt_pass.clear();
        if let Ok(json) = serde_json::to_string_pretty(&safe_cfg) {
            out.push_str("--- Current Config ---\n");
            out.push_str(&json);
            out.push('\n');
        }

        let desktop = std::env::var_os("USERPROFILE")
            .map(|p| PathBuf::from(p).join("Desktop"))
            .unwrap_or_else(|| PathBuf::from("."));
        let path = desktop.join("PwnNits_Report.txt");
        let msg = match std::fs::write(&path, out) {
            Ok(_) => format!("Diagnostic report saved to:\n{}", path.display()),
            Err(e) => format!("Failed to save report: {e}"),
        };
        let parent = self
            .settings
            .as_ref()
            .map(|s| s.hwnd)
            .unwrap_or(self.hwnd);
        show_info_box(parent, "Diagnostic Report", &msg);
    }

    // --- Hooks, Theme & Tray ---

    fn apply_hooks(&mut self) {
        self.hotkey_ok = register_all_hotkeys(self.hwnd, &self.cfg.hotkeys);
        if let Some(s) = &mut self.settings {
            s.hotkey_ok = self.hotkey_ok.clone();
        }
        self.scroll_hook.set_enabled(
            self.cfg.tray_scroll_enabled,
            self.hwnd,
            TRAY_UID,
            if self.use_tray_guid { Some(TRAY_GUID) } else { None },
            WM_TRAY_SCROLL,
        );
    }

    fn reload_theme(&mut self) {
        self.theme = Theme::load(self.cfg.theme);
        self.rebuild_tray_icon();
        self.tray_cmd(NIM_MODIFY);
        if let Some(s) = &self.settings {
            s.set_dark_chrome(self.theme.dark);
            s.invalidate();
        }
        self.invalidate_flyout();
    }

    fn rebuild_tray_icon(&mut self) {
        unsafe {
            let size = GetSystemMetricsForDpi(SM_CXSMICON, GetDpiForSystem());
            let rgb = if self.theme.dark { 0xFFFFFF } else { 0x1A1A1A };
            let old = std::mem::replace(
                &mut self.tray_icon,
                make_tray_icon(size, rgb, self.cfg.tray_icon_style),
            );
            if !old.is_invalid() {
                let _ = DestroyIcon(old);
            }
        }
    }

    fn tray_add_with_fallback(&mut self) -> bool {
        if self.tray_cmd(NIM_ADD) {
            return true;
        }
        // If NIF_GUID registration failed (e.g., portable exe moved to a new path),
        // seamlessly fall back to classic uID so the tray icon always appears.
        if self.use_tray_guid {
            self.use_tray_guid = false;
            return self.tray_cmd(NIM_ADD);
        }
        false
    }

    fn tray_cmd(&self, op: NOTIFY_ICON_MESSAGE) -> bool {
        let mut flags = NIF_ICON | NIF_MESSAGE | NIF_TIP;
        if self.use_tray_guid {
            flags |= NIF_GUID;
        }
        let mut nid = NOTIFYICONDATAW {
            cbSize: size_of::<NOTIFYICONDATAW>() as u32,
            hWnd: self.hwnd,
            uID: if self.use_tray_guid { 0 } else { TRAY_UID },
            uFlags: flags,
            uCallbackMessage: WM_TRAY,
            hIcon: self.tray_icon,
            guidItem: if self.use_tray_guid {
                TRAY_GUID
            } else {
                GUID::zeroed()
            },
            ..Default::default()
        };
        let tip = match self.displays.first() {
            Some(d) => format!("PwnNits · {}: {}%", d.name, d.brightness),
            None => "PwnNits".to_string(),
        };
        for (dst, ch) in nid.szTip.iter_mut().zip(tip.encode_utf16()) {
            *dst = ch;
        }
        unsafe { Shell_NotifyIconW(op, &nid).as_bool() }
    }

    fn show_tray_menu(&mut self) {
        unsafe {
            let Ok(menu) = CreatePopupMenu() else {
                return;
            };
            let header = match self.displays.first() {
                Some(d) => format!("{} ({}): {}%", d.name, d.method.label(), d.brightness),
                None => "No displays detected".to_string(),
            };
            let h_w = config::to_wide(&header);
            let _ = AppendMenuW(menu, MF_STRING | MF_GRAYED, 0, PCWSTR(h_w.as_ptr()));
            let _ = AppendMenuW(menu, MF_SEPARATOR, 0, None);
            let _ = AppendMenuW(menu, MF_STRING, IDM_OPEN, w!("Brightness Sliders"));
            let adjustable_count = self
                .displays
                .iter()
                .filter(|d| d.method != CommMethod::None)
                .count();
            if adjustable_count >= 2 {
                let _ = AppendMenuW(
                    menu,
                    MF_STRING
                        | if self.cfg.linked_levels {
                            MF_CHECKED
                        } else {
                            MF_UNCHECKED
                        },
                    IDM_LINK,
                    w!("Link Brightness Levels"),
                );
            }
            let _ = AppendMenuW(menu, MF_STRING, IDM_TURNOFF, w!("Turn Off Displays"));
            let _ = AppendMenuW(menu, MF_STRING, IDM_REFRESH, w!("Refresh Monitors"));

            // Optional Experimental tray menu entries (only shown when explicitly enabled)
            let mut input_actions: Vec<(String, u32)> = Vec::new();
            let mut submenus = Vec::new();
            if self.cfg.experimental.profiles_enabled && !self.cfg.experimental.profiles.is_empty()
            {
                if let Ok(sub) = CreatePopupMenu() {
                    for (i, prof) in self.cfg.experimental.profiles.iter().enumerate() {
                        let lbl = config::to_wide(&format!("{} ({}%)", prof.name, prof.brightness));
                        let _ = AppendMenuW(
                            sub,
                            MF_STRING,
                            IDM_PROFILE_BASE + i,
                            PCWSTR(lbl.as_ptr()),
                        );
                    }
                    let _ = AppendMenuW(menu, MF_POPUP, sub.0 as usize, w!("Profiles"));
                    submenus.push(sub);
                }
            }
            if self.cfg.experimental.input_switch {
                let ddc_mons: Vec<(String, String)> = self
                    .displays
                    .iter()
                    .filter(|d| d.supports_ddc_features)
                    .map(|d| (d.key.clone(), d.name.clone()))
                    .collect();
                if !ddc_mons.is_empty() {
                    if let Ok(sub) = CreatePopupMenu() {
                        for (key, name) in ddc_mons {
                            for (lbl, vcp_val) in [
                                ("DP 1", 15u32),
                                ("DP 2", 16),
                                ("HDMI 1", 17),
                                ("HDMI 2", 18),
                                ("USB-C", 27),
                            ] {
                                let id = IDM_INPUT_BASE + input_actions.len();
                                input_actions.push((key.clone(), vcp_val));
                                let text = config::to_wide(&format!("{name} → {lbl}"));
                                let _ = AppendMenuW(sub, MF_STRING, id, PCWSTR(text.as_ptr()));
                            }
                        }
                        let _ = AppendMenuW(menu, MF_POPUP, sub.0 as usize, w!("Switch Input"));
                        submenus.push(sub);
                    }
                }
            }
            if self.cfg.experimental.hdr_night_light {
                let _ = AppendMenuW(menu, MF_STRING, IDM_TOGGLE_HDR, w!("Toggle Windows HDR"));
                let _ = AppendMenuW(
                    menu,
                    MF_STRING,
                    IDM_TOGGLE_NIGHT_LIGHT,
                    w!("Toggle Night Light"),
                );
            }

            let _ = AppendMenuW(menu, MF_SEPARATOR, 0, None);
            let _ = AppendMenuW(menu, MF_STRING, IDM_SETTINGS, w!("Settings"));
            let auto = is_autostart_enabled();
            let _ = AppendMenuW(
                menu,
                MF_STRING | if auto { MF_CHECKED } else { MF_UNCHECKED },
                IDM_AUTOSTART,
                w!("Start with Windows"),
            );
            let _ = AppendMenuW(menu, MF_SEPARATOR, 0, None);
            let _ = AppendMenuW(menu, MF_STRING, IDM_EXIT, w!("Exit"));

            set_menu_dark_mode(self.theme.dark);
            let mut pt = POINT::default();
            let _ = GetCursorPos(&mut pt);
            let _ = SetForegroundWindow(self.hwnd);
            let cmd = TrackPopupMenu(
                menu,
                TPM_RETURNCMD | TPM_RIGHTBUTTON | TPM_BOTTOMALIGN,
                pt.x,
                pt.y,
                Some(0),
                self.hwnd,
                None,
            );
            let _ = PostMessageW(Some(self.hwnd), WM_NULL, WPARAM(0), LPARAM(0));
            let _ = DestroyMenu(menu);
            let _ = submenus;

            match cmd.0 as usize {
                IDM_OPEN => self.open_flyout(true),
                IDM_LINK => {
                    self.cfg.linked_levels = !self.cfg.linked_levels;
                    self.cfg.save();
                }
                IDM_TURNOFF => self.trigger_turn_off_displays(),
                IDM_REFRESH => {
                    let _ = self.tx.send(WorkerCmd::Refresh);
                }
                IDM_TOGGLE_HDR => {
                    let _ = self.tx.send(WorkerCmd::ToggleHdr {
                        key: None,
                        state: None,
                    });
                }
                IDM_TOGGLE_NIGHT_LIGHT => {
                    let _ = toggle_night_light_with_feedback();
                }
                IDM_SETTINGS => self.open_settings(),
                IDM_AUTOSTART => set_autostart_enabled(!auto),
                IDM_EXIT => {
                    let _ = DestroyWindow(self.hwnd);
                }
                id if id >= IDM_PROFILE_BASE && id < IDM_INPUT_BASE => {
                    self.apply_profile(id - IDM_PROFILE_BASE);
                }
                id if id >= IDM_INPUT_BASE => {
                    if let Some((key, vcp_val)) = input_actions.get(id - IDM_INPUT_BASE) {
                        let _ = self.tx.send(WorkerCmd::SetInput {
                            key: key.clone(),
                            vcp_val: *vcp_val,
                        });
                    }
                }
                _ => {}
            }
        }
    }
}

fn set_eco_qos(on: bool) {
    let state = PROCESS_POWER_THROTTLING_STATE {
        Version: PROCESS_POWER_THROTTLING_CURRENT_VERSION,
        ControlMask: PROCESS_POWER_THROTTLING_EXECUTION_SPEED,
        StateMask: if on {
            PROCESS_POWER_THROTTLING_EXECUTION_SPEED
        } else {
            0
        },
    };
    unsafe {
        let _ = SetProcessInformation(
            GetCurrentProcess(),
            ProcessPowerThrottling,
            &state as *const _ as *const c_void,
            size_of::<PROCESS_POWER_THROTTLING_STATE>() as u32,
        );
    }
}
