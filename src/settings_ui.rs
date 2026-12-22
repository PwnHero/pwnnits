//! Full 5-tab native Windows 11 Fluent dark/light Settings window.
//! Rendered directly with our pure-Rust SDF Canvas into a DIB section (zero browser/WebView overhead).

use crate::config::{
    AppConfig, BrightnessProfile, HotkeyAction, HotkeyEntry, OverlayMode, ScheduleTrigger,
    SunEvent, ThemeMode, TimeRule, TurnOffMode, is_autostart_enabled, set_autostart_enabled,
    to_wide,
};
use crate::gfx::{Canvas, Theme, colorref, ui_font};
use crate::monitor::DisplayInfo;
use crate::sun::{format_minutes, local_now, sun_event_minutes};
use std::ffi::c_void;
use std::mem::size_of;
use windows::core::{BOOL, PCWSTR, w};
use windows::Win32::Foundation::{HINSTANCE, HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows::Win32::Graphics::Dwm::{
    DWMWA_USE_IMMERSIVE_DARK_MODE, DWMWA_WINDOW_CORNER_PREFERENCE, DWMWCP_ROUND,
    DwmSetWindowAttribute,
};
use windows::Win32::Graphics::Gdi::{
    BI_RGB, BITMAPINFO, BITMAPINFOHEADER, BitBlt, CreateCompatibleDC, CreateDIBSection,
    DIB_RGB_COLORS, DT_CENTER, DT_END_ELLIPSIS, DT_LEFT, DT_NOPREFIX, DT_RIGHT, DT_SINGLELINE,
    DT_VCENTER, DT_WORDBREAK, DeleteDC, DeleteObject, DrawTextW, GetMonitorInfoW, HFONT, HGDIOBJ,
    InvalidateRect, MONITOR_DEFAULTTONEAREST, MONITORINFO, MonitorFromPoint, MonitorFromWindow,
    SelectObject, SetBkMode, SetTextColor, SRCCOPY, TRANSPARENT, UpdateWindow,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::HiDpi::{
    GetDpiForMonitor, GetDpiForSystem, GetDpiForWindow, MDT_EFFECTIVE_DPI,
};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    EnableWindow, ReleaseCapture, SetCapture, SetFocus, TME_LEAVE, TRACKMOUSEEVENT,
    TrackMouseEvent, VK_DOWN, VK_END, VK_ESCAPE, VK_HOME, VK_NEXT, VK_PRIOR, VK_RETURN, VK_UP,
};
use windows::Win32::UI::WindowsAndMessaging::{
    BS_DEFPUSHBUTTON, BS_PUSHBUTTON, CS_HREDRAW, CS_VREDRAW, CreateWindowExW, DefWindowProcW,
    DestroyWindow, DispatchMessageW, ES_AUTOHSCROLL, GWLP_USERDATA, GetClientRect, GetCursorPos,
    GetMessageW, GetSystemMetrics, GetWindowLongPtrW, GetWindowRect, GetWindowTextW, HICON, HMENU,
    IDC_ARROW, ICON_BIG, ICON_SMALL, IsWindowVisible, LoadCursorW, MB_ICONINFORMATION, MB_OK,
    MINMAXINFO, MSG, MessageBoxW, PostMessageW, RegisterClassExW, SM_CXSCREEN, SM_CYSCREEN,
    SW_HIDE, SW_SHOW, SWP_NOACTIVATE, SWP_NOZORDER, SendMessageW, SetForegroundWindow,
    SetWindowLongPtrW, SetWindowPos, ShowWindow, TranslateMessage, WINDOW_EX_STYLE, WINDOW_STYLE,
    WM_CAPTURECHANGED, WM_CLOSE, WM_COMMAND, WM_DPICHANGED, WM_ENTERSIZEMOVE, WM_ERASEBKGND,
    WM_EXITSIZEMOVE, WM_GETMINMAXINFO, WM_KEYDOWN, WM_LBUTTONDOWN, WM_LBUTTONUP, WM_MOUSEMOVE,
    WM_MOUSEWHEEL, WM_PAINT, WM_SETFONT, WM_SETICON, WM_SIZE, WM_SYSKEYDOWN, WNDCLASSEXW,
    WS_BORDER, WS_CAPTION, WS_CHILD, WS_OVERLAPPED, WS_OVERLAPPEDWINDOW, WS_SYSMENU, WS_TABSTOP,
    WS_VISIBLE,
};

const WM_MOUSELEAVE: u32 = 0x02A3;
static IN_SIZEMOVE: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

const SETTINGS_CLASS: PCWSTR = w!("PwnNits.SettingsWindow");
const INPUT_DLG_CLASS: PCWSTR = w!("PwnNits.InputDialog");

const SIDEBAR_W: f32 = 205.0;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Tab {
    General,
    Monitors,
    DdcCi,
    Time,
    Hotkeys,
    Experimental,
}

impl Tab {
    const ALL: [Tab; 6] = [
        Tab::General,
        Tab::Monitors,
        Tab::DdcCi,
        Tab::Time,
        Tab::Hotkeys,
        Tab::Experimental,
    ];

    fn title(self) -> &'static str {
        match self {
            Tab::General => "General",
            Tab::Monitors => "Monitor Settings",
            Tab::DdcCi => "DDC/CI Features",
            Tab::Time => "Time Adjustments",
            Tab::Hotkeys => "Hotkeys & Shortcuts",
            Tab::Experimental => "Experimental",
        }
    }
}

pub struct ExperimentalStatus {
    pub night_light_on: Option<bool>,
    pub ambient_text: String,
    pub mqtt_text: String,
}

#[derive(Debug, Clone)]
enum HitAction {
    SelectTab(Tab),
    ToggleAutostart,
    ToggleApplyStartup,
    ToggleDisableLock,
    CycleTheme,
    SetTrayStyle(u8),
    ToggleDetectDdc,
    ToggleDetectWmi,
    ToggleDetectSdr,
    ToggleDetectSoft,
    CycleOverlayMode,
    ToggleAutoApply,
    ToggleThemeDetect,
    TogglePowerDetect,
    GenerateReport,
    ResetSettings,
    // Monitor settings
    CycleUpdateRate,
    ToggleHideInactiveInternal,
    ToggleSdrReplaces,
    RenameMonitor(String),
    MoveMonitor(String, i32),
    ToggleHideMonitor(String),
    ToggleSkipAutoApply(String),
    AdjustNormMin(String, i32),
    AdjustNormMax(String, i32),
    // DDC/CI
    ToggleContrast(String),
    ToggleVolume(String),
    ToggleCheckCurrent,
    CyclePowerSignal,
    // Time & Idle
    AddTimeRule,
    ToggleTimeRule(usize),
    ToggleRuleTriggerType(usize),
    EditRuleTimeOrSun(usize),
    AdjustRuleBrightness(usize, i32),
    DeleteTimeRule(usize),
    EditLatitude,
    EditLongitude,
    ToggleSchedulePerDisplay,
    ToggleAnimateTimes,
    CycleTransitionSpeed,
    ToggleCheckScheduleStartup,
    ToggleIdleEnabled,
    AdjustIdleMinutes(i32),
    AdjustIdleSeconds(i32),
    AdjustIdleDim(i32),
    ToggleIdleBlockFullscreen,
    ToggleIdleBlockMedia,
    // Hotkeys
    RecordHotkey(usize),
    ClearHotkey(usize),
    DeleteHotkey(usize),
    CycleHotkeyAction(usize),
    AdjustHotkeyAmount(usize, i32),
    EditHotkeyAmount(usize),
    CycleHotkeyTarget(usize),
    AddHotkey,
    ToggleHotkeysBreakLinked,
    ToggleTrayScroll,
    AdjustTrayScrollAmount(i32),
    ToggleTrayScrollInvert,
    ToggleTurnOffMode,
    // Experimental
    ToggleExpProfiles,
    SaveCurrentAsProfile,
    ApplyProfile(usize),
    RenameProfile(usize),
    DeleteProfile(usize),
    ToggleExpBelowZero,
    AdjustBelowZeroMax(i32),
    ToggleExpInputSwitch,
    SwitchInputNow(String, u32),
    SwitchInputCustom(String),
    ToggleExpHdrNightLight,
    ActionToggleHdr,
    ActionToggleNightLight,
    ToggleExpAmbient,
    AdjustAmbientMin(i32),
    AdjustAmbientMax(i32),
    ToggleExpWmiSync,
    ToggleExpCli,
    ToggleExpMqtt,
    EditMqttBroker,
    EditMqttTopic,
    EditMqttUser,
    EditMqttPass,
}

#[derive(Clone)]
struct HitBox {
    x0: f32,
    y0: f32,
    x1: f32,
    y1: f32,
    action: HitAction,
}

struct DrawTextCmd {
    text: String,
    x0: f32,
    y0: f32,
    x1: f32,
    y1: f32,
    color: u32,
    font_kind: u8, // 0=normal, 1=bold, 2=title, 3=small
    flags: u32,
}

pub enum SettingsEvent {
    ConfigChanged { need_rehook: bool, need_refresh: bool },
    GenerateReport,
    ResetConfig,
    PauseHotkeys(bool),
    ApplyProfile(usize),
    SwitchInput { key: String, vcp_val: u32 },
    ToggleHdr(Option<String>),
    ToggleNightLight,
}

pub struct SettingsWindow {
    pub hwnd: HWND,
    pub tab: Tab,
    pub scroll_y: f32,
    pub max_scroll: f32,
    pub dpi: u32,
    pub recording_hotkey: Option<usize>,
    pub hotkey_ok: Vec<bool>,
    hits: Vec<HitBox>,
    hover_idx: Option<usize>,
    dragging_scroll: bool,
    scroll_grab_y: f32,
    scroll_track_h: f32,
    scroll_bar_y: f32,
    scroll_bar_h: f32,
    last_client_w: f32,
    last_client_h: f32,
    fonts: Option<(u32, HFONT, HFONT, HFONT, HFONT)>,
    pending_events: Vec<SettingsEvent>,
}

impl SettingsWindow {
    pub fn create(owner: HWND, big_icon: HICON, small_icon: HICON, dark: bool) -> Option<Self> {
        unsafe {
            let hinst = HINSTANCE::from(GetModuleHandleW(None).ok()?);
            let wc = WNDCLASSEXW {
                cbSize: size_of::<WNDCLASSEXW>() as u32,
                style: CS_HREDRAW | CS_VREDRAW,
                lpfnWndProc: Some(settings_wnd_proc),
                hInstance: hinst,
                hIcon: big_icon,
                hIconSm: small_icon,
                hCursor: LoadCursorW(None, IDC_ARROW).unwrap_or_default(),
                lpszClassName: SETTINGS_CLASS,
                ..Default::default()
            };
            RegisterClassExW(&wc);

            // Scale initial logical size (980x700 DIPs) to the target monitor's actual DPI
            // and center inside its work area so text is never cramped on High-DPI screens.
            let mut pt = POINT::default();
            let _ = GetCursorPos(&mut pt);
            let hm = MonitorFromPoint(pt, MONITOR_DEFAULTTONEAREST);
            let mut mi = MONITORINFO {
                cbSize: size_of::<MONITORINFO>() as u32,
                ..Default::default()
            };
            let has_mi = GetMonitorInfoW(hm, &mut mi).as_bool();
            let (mut dx, mut dy) = (96u32, 96u32);
            let target_dpi = if GetDpiForMonitor(hm, MDT_EFFECTIVE_DPI, &mut dx, &mut dy).is_ok() {
                dx.max(96)
            } else {
                GetDpiForSystem().max(96)
            };
            let s = target_dpi as f32 / 96.0;
            let (work_l, work_t, work_w, work_h) = if has_mi {
                (
                    mi.rcWork.left,
                    mi.rcWork.top,
                    mi.rcWork.right - mi.rcWork.left,
                    mi.rcWork.bottom - mi.rcWork.top,
                )
            } else {
                (0, 0, GetSystemMetrics(SM_CXSCREEN), GetSystemMetrics(SM_CYSCREEN))
            };
            let w = ((980.0 * s).round() as i32).min((work_w - 24).max(640));
            let h = ((700.0 * s).round() as i32).min((work_h - 24).max(460));
            let x = work_l + ((work_w - w) / 2).max(0);
            let y = work_t + ((work_h - h) / 2).max(0);

            let hwnd = CreateWindowExW(
                WINDOW_EX_STYLE(0),
                SETTINGS_CLASS,
                w!("PwnNits Settings"),
                WS_OVERLAPPEDWINDOW,
                x,
                y,
                w,
                h,
                None,
                None,
                Some(hinst),
                None,
            )
            .ok()?;

            SetWindowLongPtrW(hwnd, GWLP_USERDATA, owner.0 as isize);
            let _ = SendMessageW(hwnd, WM_SETICON, Some(WPARAM(ICON_BIG as usize)), Some(LPARAM(big_icon.0 as isize)));
            let _ = SendMessageW(hwnd, WM_SETICON, Some(WPARAM(ICON_SMALL as usize)), Some(LPARAM(small_icon.0 as isize)));

            let corner = DWMWCP_ROUND;
            let _ = DwmSetWindowAttribute(
                hwnd,
                DWMWA_WINDOW_CORNER_PREFERENCE,
                &corner as *const _ as *const c_void,
                4,
            );
            let d = BOOL::from(dark);
            let _ = DwmSetWindowAttribute(
                hwnd,
                DWMWA_USE_IMMERSIVE_DARK_MODE,
                &d as *const _ as *const c_void,
                4,
            );

            let dpi = GetDpiForWindow(hwnd).max(96);
            Some(Self {
                hwnd,
                tab: Tab::General,
                scroll_y: 0.0,
                max_scroll: 0.0,
                dpi,
                recording_hotkey: None,
                hotkey_ok: Vec::new(),
                hits: Vec::new(),
                hover_idx: None,
                dragging_scroll: false,
                scroll_grab_y: 0.0,
                scroll_track_h: 0.0,
                scroll_bar_y: 0.0,
                scroll_bar_h: 0.0,
                last_client_w: w as f32,
                last_client_h: h as f32,
                fonts: None,
                pending_events: Vec::new(),
            })
        }
    }

    pub fn set_dark_chrome(&self, dark: bool) {
        unsafe {
            let d = BOOL::from(dark);
            let _ = DwmSetWindowAttribute(
                self.hwnd,
                DWMWA_USE_IMMERSIVE_DARK_MODE,
                &d as *const _ as *const c_void,
                4,
            );
        }
    }

    pub fn show(&mut self) {
        unsafe {
            self.dpi = GetDpiForWindow(self.hwnd).max(96);
            let _ = ShowWindow(self.hwnd, SW_SHOW);
            let _ = SetForegroundWindow(self.hwnd);
            self.invalidate();
        }
    }

    pub fn hide(&mut self) {
        if self.recording_hotkey.take().is_some() {
            self.pending_events.push(SettingsEvent::PauseHotkeys(false));
        }
        unsafe {
            let _ = ShowWindow(self.hwnd, SW_HIDE);
        }
    }

    pub fn visible(&self) -> bool {
        unsafe { IsWindowVisible(self.hwnd).as_bool() }
    }

    pub fn invalidate(&self) {
        unsafe {
            let _ = InvalidateRect(Some(self.hwnd), None, false);
        }
    }

    pub fn drain_events(&mut self) -> Vec<SettingsEvent> {
        std::mem::take(&mut self.pending_events)
    }

    fn scale(&self) -> f32 {
        self.dpi as f32 / 96.0
    }

    pub fn on_wheel(&mut self, delta: i32) {
        let step = -(delta as f32 / 120.0) * 48.0;
        self.scroll_y = (self.scroll_y + step).clamp(0.0, self.max_scroll);
        self.invalidate();
    }

    pub fn on_mouse_move(&mut self, x: f32, y: f32) {
        if self.dragging_scroll && self.max_scroll > 1.0 && self.scroll_track_h > 1.0 {
            let s = self.scale();
            let top_pad = 6.0 * s;
            let thumb_top = (y - self.scroll_grab_y - top_pad).clamp(0.0, self.scroll_track_h);
            self.scroll_y = (thumb_top / self.scroll_track_h) * self.max_scroll;
            self.invalidate();
            return;
        }
        let hit = self
            .hits
            .iter()
            .position(|b| x >= b.x0 && x <= b.x1 && y >= b.y0 && y <= b.y1);
        if hit != self.hover_idx {
            self.hover_idx = hit;
            self.invalidate();
        }
    }

    pub fn on_mouse_up(&mut self) {
        if self.dragging_scroll {
            self.dragging_scroll = false;
            unsafe {
                let _ = ReleaseCapture();
            }
            self.invalidate();
        }
    }

    pub fn on_mouse_leave(&mut self) {
        if self.hover_idx.take().is_some() {
            self.invalidate();
        }
    }

    pub fn on_key_capture(&mut self, vk: u32, cfg: &mut AppConfig) -> bool {
        let Some(idx) = self.recording_hotkey else {
            if self.max_scroll > 1.0 {
                let page = (self.last_client_h / self.scale() - 60.0).max(120.0);
                let next = match vk as u16 {
                    x if x == VK_DOWN.0 => Some(self.scroll_y + 48.0),
                    x if x == VK_UP.0 => Some(self.scroll_y - 48.0),
                    x if x == VK_NEXT.0 => Some(self.scroll_y + page),
                    x if x == VK_PRIOR.0 => Some(self.scroll_y - page),
                    x if x == VK_HOME.0 => Some(0.0),
                    x if x == VK_END.0 => Some(self.max_scroll),
                    _ => None,
                };
                if let Some(target) = next {
                    self.scroll_y = target.clamp(0.0, self.max_scroll);
                    self.invalidate();
                    return true;
                }
            }
            return false;
        };
        if vk == VK_ESCAPE.0 as u32 {
            self.recording_hotkey = None;
            self.pending_events.push(SettingsEvent::PauseHotkeys(false));
            self.invalidate();
            return true;
        }
        if crate::hooks::is_modifier_vk(vk) {
            return true;
        }
        let mods = crate::hooks::current_modifiers();
        if let Some(entry) = cfg.hotkeys.get_mut(idx) {
            entry.modifiers = mods;
            entry.vk = vk;
        }
        self.recording_hotkey = None;
        self.pending_events.push(SettingsEvent::PauseHotkeys(false));
        self.pending_events.push(SettingsEvent::ConfigChanged {
            need_rehook: true,
            need_refresh: false,
        });
        self.invalidate();
        true
    }

    pub fn on_click(&mut self, x: f32, y: f32, cfg: &mut AppConfig, displays: &[DisplayInfo]) {
        // Interactive scrollbar drag / track jump
        let s = self.scale();
        if self.max_scroll > 1.0 && x >= self.last_client_w - 16.0 * s {
            if y >= self.scroll_bar_y && y <= self.scroll_bar_y + self.scroll_bar_h {
                self.scroll_grab_y = y - self.scroll_bar_y;
            } else {
                self.scroll_grab_y = self.scroll_bar_h * 0.5;
                if self.scroll_track_h > 1.0 {
                    let top_pad = 6.0 * s;
                    let thumb_top = (y - self.scroll_grab_y - top_pad).clamp(0.0, self.scroll_track_h);
                    self.scroll_y = (thumb_top / self.scroll_track_h) * self.max_scroll;
                }
            }
            self.dragging_scroll = true;
            unsafe {
                SetCapture(self.hwnd);
            }
            self.invalidate();
            return;
        }

        let Some(action) = self
            .hits
            .iter()
            .find(|b| x >= b.x0 && x <= b.x1 && y >= b.y0 && y <= b.y1)
            .map(|b| b.action.clone())
        else {
            return;
        };

        // Cancel recording if clicking elsewhere
        if !matches!(action, HitAction::RecordHotkey(_)) && self.recording_hotkey.take().is_some() {
            self.pending_events.push(SettingsEvent::PauseHotkeys(false));
        }

        let mut changed = false;
        let mut need_rehook = false;
        let mut need_refresh = false;

        match action {
            HitAction::SelectTab(t) => {
                self.tab = t;
                self.scroll_y = 0.0;
            }
            HitAction::ToggleAutostart => {
                set_autostart_enabled(!is_autostart_enabled());
            }
            HitAction::ToggleApplyStartup => {
                cfg.apply_at_startup = !cfg.apply_at_startup;
                changed = true;
            }
            HitAction::ToggleDisableLock => {
                cfg.disable_on_lock_screen = !cfg.disable_on_lock_screen;
                changed = true;
            }
            HitAction::CycleTheme => {
                cfg.theme = match cfg.theme {
                    ThemeMode::System => ThemeMode::Dark,
                    ThemeMode::Dark => ThemeMode::Light,
                    ThemeMode::Light => ThemeMode::System,
                };
                changed = true;
            }
            HitAction::SetTrayStyle(st) => {
                cfg.tray_icon_style = st;
                changed = true;
            }
            HitAction::ToggleDetectDdc => {
                cfg.enable_ddcci = !cfg.enable_ddcci;
                changed = true;
                need_refresh = true;
            }
            HitAction::ToggleDetectWmi => {
                cfg.enable_wmi = !cfg.enable_wmi;
                changed = true;
                need_refresh = true;
            }
            HitAction::ToggleDetectSdr => {
                cfg.enable_sdr = !cfg.enable_sdr;
                changed = true;
                need_refresh = true;
            }
            HitAction::ToggleDetectSoft => {
                cfg.enable_software = !cfg.enable_software;
                changed = true;
                need_refresh = true;
            }
            HitAction::CycleOverlayMode => {
                cfg.overlay_mode = match cfg.overlay_mode {
                    OverlayMode::ExceptGames => OverlayMode::Always,
                    OverlayMode::Always => OverlayMode::Never,
                    OverlayMode::Never => OverlayMode::ExceptGames,
                };
                changed = true;
            }
            HitAction::ToggleAutoApply => {
                cfg.auto_apply_brightness = !cfg.auto_apply_brightness;
                changed = true;
            }
            HitAction::ToggleThemeDetect => {
                cfg.theme_update_detection = !cfg.theme_update_detection;
                changed = true;
            }
            HitAction::TogglePowerDetect => {
                cfg.power_state_detection = !cfg.power_state_detection;
                changed = true;
            }
            HitAction::GenerateReport => {
                self.pending_events.push(SettingsEvent::GenerateReport);
            }
            HitAction::ResetSettings => {
                self.pending_events.push(SettingsEvent::ResetConfig);
            }
            // Monitor settings
            HitAction::CycleUpdateRate => {
                cfg.update_rate_ms = match cfg.update_rate_ms {
                    0..=75 => 150,
                    76..=225 => 300,
                    226..=400 => 500,
                    _ => 50,
                };
                changed = true;
            }
            HitAction::ToggleHideInactiveInternal => {
                cfg.hide_inactive_internal = !cfg.hide_inactive_internal;
                changed = true;
            }
            HitAction::ToggleSdrReplaces => {
                cfg.sdr_replaces_primary = !cfg.sdr_replaces_primary;
                changed = true;
                need_refresh = true;
            }
            HitAction::RenameMonitor(key) => {
                let current = cfg
                    .monitor_cfg(&key)
                    .custom_name
                    .unwrap_or_default();
                if let Some(new_name) = prompt_text(
                    self.hwnd,
                    "Rename Monitor",
                    "Custom display name (leave empty to restore default):",
                    &current,
                ) {
                    let trimmed = new_name.trim().to_string();
                    cfg.monitor_cfg_mut(&key).custom_name =
                        if trimmed.is_empty() { None } else { Some(trimmed) };
                    changed = true;
                }
            }
            HitAction::MoveMonitor(key, delta) => {
                // Ensure deterministic order indices first
                let mut keys: Vec<String> = displays.iter().map(|d| d.key.clone()).collect();
                keys.sort_by_key(|k| cfg.monitor_cfg(k).order);
                for (i, k) in keys.iter().enumerate() {
                    cfg.monitor_cfg_mut(k).order = i as i32;
                }
                if let Some(pos) = keys.iter().position(|k| k == &key) {
                    let next = (pos as i32 + delta).clamp(0, keys.len().saturating_sub(1) as i32)
                        as usize;
                    if next != pos {
                        let other_key = keys[next].clone();
                        let o1 = cfg.monitor_cfg(&key).order;
                        let o2 = cfg.monitor_cfg(&other_key).order;
                        cfg.monitor_cfg_mut(&key).order = o2;
                        cfg.monitor_cfg_mut(&other_key).order = o1;
                        changed = true;
                    }
                }
            }
            HitAction::ToggleHideMonitor(key) => {
                let m = cfg.monitor_cfg_mut(&key);
                m.hidden = !m.hidden;
                changed = true;
            }
            HitAction::ToggleSkipAutoApply(key) => {
                let m = cfg.monitor_cfg_mut(&key);
                m.skip_auto_apply = !m.skip_auto_apply;
                changed = true;
            }
            HitAction::AdjustNormMin(key, d) => {
                let m = cfg.monitor_cfg_mut(&key);
                let next = (m.norm_min as i32 + d).clamp(0, (m.norm_max as i32 - 5).max(0)) as u32;
                m.norm_min = next;
                changed = true;
            }
            HitAction::AdjustNormMax(key, d) => {
                let m = cfg.monitor_cfg_mut(&key);
                let next = (m.norm_max as i32 + d).clamp((m.norm_min as i32 + 5).min(100), 100) as u32;
                m.norm_max = next;
                changed = true;
            }
            // DDC/CI
            HitAction::ToggleContrast(key) => {
                let m = cfg.monitor_cfg_mut(&key);
                m.show_contrast = !m.show_contrast;
                changed = true;
            }
            HitAction::ToggleVolume(key) => {
                let m = cfg.monitor_cfg_mut(&key);
                m.show_volume = !m.show_volume;
                changed = true;
            }
            HitAction::ToggleCheckCurrent => {
                cfg.check_current_values = !cfg.check_current_values;
                changed = true;
            }
            HitAction::CyclePowerSignal => {
                cfg.power_signal = cfg.power_signal.next();
                changed = true;
            }
            // Time & Idle
            HitAction::AddTimeRule => {
                cfg.time_rules.push(TimeRule {
                    enabled: true,
                    trigger: ScheduleTrigger::FixedTime {
                        hour: 21,
                        minute: 0,
                    },
                    brightness: 30,
                    per_monitor: Default::default(),
                });
                changed = true;
            }
            HitAction::ToggleTimeRule(idx) => {
                if let Some(r) = cfg.time_rules.get_mut(idx) {
                    r.enabled = !r.enabled;
                    changed = true;
                }
            }
            HitAction::ToggleRuleTriggerType(idx) => {
                if let Some(r) = cfg.time_rules.get_mut(idx) {
                    r.trigger = match r.trigger {
                        ScheduleTrigger::FixedTime { .. } => ScheduleTrigger::Sun(SunEvent::Sunset),
                        ScheduleTrigger::Sun(_) => ScheduleTrigger::FixedTime {
                            hour: 20,
                            minute: 0,
                        },
                    };
                    changed = true;
                }
            }
            HitAction::EditRuleTimeOrSun(idx) => {
                if let Some(r) = cfg.time_rules.get_mut(idx) {
                    match r.trigger {
                        ScheduleTrigger::Sun(ev) => {
                            r.trigger = ScheduleTrigger::Sun(ev.next());
                            changed = true;
                        }
                        ScheduleTrigger::FixedTime { hour, minute } => {
                            let init = format!("{hour:02}:{minute:02}");
                            if let Some(inp) = prompt_text(
                                self.hwnd,
                                "Set Schedule Time",
                                "Enter 24-hour time (HH:MM):",
                                &init,
                            ) {
                                if let Some((h_s, m_s)) = inp.trim().split_once(':') {
                                    if let (Ok(h), Ok(m)) = (h_s.parse::<u8>(), m_s.parse::<u8>()) {
                                        if h < 24 && m < 60 {
                                            r.trigger = ScheduleTrigger::FixedTime {
                                                hour: h,
                                                minute: m,
                                            };
                                            changed = true;
                                        }
                                    }
                                }
                            }
                        }
                    }
                }
            }
            HitAction::AdjustRuleBrightness(idx, d) => {
                if let Some(r) = cfg.time_rules.get_mut(idx) {
                    r.brightness = (r.brightness as i32 + d).clamp(0, 100) as u32;
                    changed = true;
                }
            }
            HitAction::DeleteTimeRule(idx) => {
                if idx < cfg.time_rules.len() {
                    cfg.time_rules.remove(idx);
                    changed = true;
                }
            }
            HitAction::EditLatitude => {
                if let Some(inp) = prompt_text(
                    self.hwnd,
                    "Sun Position Latitude",
                    "Latitude in decimal degrees (e.g. 40.7128):",
                    &format!("{:.4}", cfg.latitude),
                ) {
                    if let Ok(v) = inp.trim().parse::<f64>() {
                        cfg.latitude = v.clamp(-89.9, 89.9);
                        changed = true;
                    }
                }
            }
            HitAction::EditLongitude => {
                if let Some(inp) = prompt_text(
                    self.hwnd,
                    "Sun Position Longitude",
                    "Longitude in decimal degrees (e.g. -74.0060):",
                    &format!("{:.4}", cfg.longitude),
                ) {
                    if let Ok(v) = inp.trim().parse::<f64>() {
                        cfg.longitude = v.clamp(-180.0, 180.0);
                        changed = true;
                    }
                }
            }
            HitAction::ToggleSchedulePerDisplay => {
                cfg.schedule_per_display = !cfg.schedule_per_display;
                changed = true;
            }
            HitAction::ToggleAnimateTimes => {
                cfg.animate_between_times = !cfg.animate_between_times;
                changed = true;
            }
            HitAction::CycleTransitionSpeed => {
                cfg.transition_speed = cfg.transition_speed.next();
                changed = true;
            }
            HitAction::ToggleCheckScheduleStartup => {
                cfg.check_schedule_at_startup = !cfg.check_schedule_at_startup;
                changed = true;
            }
            HitAction::ToggleIdleEnabled => {
                cfg.idle.enabled = !cfg.idle.enabled;
                changed = true;
            }
            HitAction::AdjustIdleMinutes(d) => {
                cfg.idle.minutes = (cfg.idle.minutes as i32 + d).clamp(0, 120) as u32;
                changed = true;
            }
            HitAction::AdjustIdleSeconds(d) => {
                cfg.idle.seconds = (cfg.idle.seconds as i32 + d).clamp(0, 55) as u32;
                changed = true;
            }
            HitAction::AdjustIdleDim(d) => {
                cfg.idle.dim_brightness = (cfg.idle.dim_brightness as i32 + d).clamp(0, 100) as u32;
                changed = true;
            }
            HitAction::ToggleIdleBlockFullscreen => {
                cfg.idle.block_fullscreen = !cfg.idle.block_fullscreen;
                changed = true;
            }
            HitAction::ToggleIdleBlockMedia => {
                cfg.idle.block_media = !cfg.idle.block_media;
                changed = true;
            }
            // Hotkeys
            HitAction::RecordHotkey(idx) => {
                self.recording_hotkey = Some(idx);
                self.pending_events.push(SettingsEvent::PauseHotkeys(true));
            }
            HitAction::ClearHotkey(idx) => {
                if let Some(hk) = cfg.hotkeys.get_mut(idx) {
                    hk.modifiers = 0;
                    hk.vk = 0;
                    changed = true;
                    need_rehook = true;
                }
            }
            HitAction::DeleteHotkey(idx) => {
                if idx < cfg.hotkeys.len() {
                    cfg.hotkeys.remove(idx);
                    changed = true;
                    need_rehook = true;
                }
            }
            HitAction::CycleHotkeyAction(idx) => {
                if let Some(hk) = cfg.hotkeys.get_mut(idx) {
                    hk.action = hk.action.next();
                    changed = true;
                }
            }
            HitAction::AdjustHotkeyAmount(idx, d) => {
                if let Some(hk) = cfg.hotkeys.get_mut(idx) {
                    let max_v = if hk.action == HotkeyAction::SetBrightness {
                        100
                    } else {
                        50
                    };
                    let min_v = if hk.action == HotkeyAction::SetBrightness {
                        0
                    } else {
                        1
                    };
                    hk.amount = (hk.amount as i32 + d).clamp(min_v, max_v) as u32;
                    changed = true;
                }
            }
            HitAction::EditHotkeyAmount(idx) => {
                if let Some(hk) = cfg.hotkeys.get_mut(idx) {
                    let (title, prompt, min_v, max_v) = if hk.action == HotkeyAction::SetBrightness {
                        ("Set Target Brightness", "Enter brightness level (0–100%):", 0u32, 100u32)
                    } else {
                        ("Set Shortcut Step Size", "Enter how many % each keypress changes (1–50):", 1u32, 50u32)
                    };
                    if let Some(inp) = prompt_text(self.hwnd, title, prompt, &hk.amount.to_string()) {
                        if let Ok(v) = inp.trim().trim_end_matches('%').parse::<u32>() {
                            hk.amount = v.clamp(min_v, max_v);
                            changed = true;
                        }
                    }
                }
            }
            HitAction::CycleHotkeyTarget(idx) => {
                if let Some(hk) = cfg.hotkeys.get_mut(idx) {
                    let keys: Vec<Option<String>> = std::iter::once(None)
                        .chain(displays.iter().map(|d| Some(d.key.clone())))
                        .collect();
                    let cur_pos = keys
                        .iter()
                        .position(|k| k == &hk.target_monitor)
                        .unwrap_or(0);
                    hk.target_monitor = keys[(cur_pos + 1) % keys.len()].clone();
                    changed = true;
                }
            }
            HitAction::AddHotkey => {
                cfg.hotkeys.push(HotkeyEntry {
                    modifiers: 0,
                    vk: 0,
                    action: HotkeyAction::BrightnessUp,
                    amount: 5,
                    target_monitor: None,
                });
                changed = true;
                need_rehook = true;
            }
            HitAction::ToggleHotkeysBreakLinked => {
                cfg.hotkeys_break_linked = !cfg.hotkeys_break_linked;
                changed = true;
            }
            HitAction::ToggleTrayScroll => {
                cfg.tray_scroll_enabled = !cfg.tray_scroll_enabled;
                changed = true;
                need_rehook = true;
            }
            HitAction::AdjustTrayScrollAmount(d) => {
                cfg.tray_scroll_amount = (cfg.tray_scroll_amount as i32 + d).clamp(1, 25) as u32;
                changed = true;
            }
            HitAction::ToggleTrayScrollInvert => {
                cfg.tray_scroll_invert = !cfg.tray_scroll_invert;
                changed = true;
            }
            HitAction::ToggleTurnOffMode => {
                cfg.turn_off_mode = match cfg.turn_off_mode {
                    TurnOffMode::Software => TurnOffMode::Hardware,
                    TurnOffMode::Hardware => TurnOffMode::Software,
                };
                changed = true;
            }
            // Experimental features (all opt-in, disabled by default)
            HitAction::ToggleExpProfiles => {
                cfg.experimental.profiles_enabled = !cfg.experimental.profiles_enabled;
                changed = true;
            }
            HitAction::SaveCurrentAsProfile => {
                let default_name = format!("Profile {}", cfg.experimental.profiles.len() + 1);
                if let Some(name) = prompt_text(
                    self.hwnd,
                    "Save Brightness Profile",
                    "Enter a name for this brightness & contrast preset:",
                    &default_name,
                ) {
                    let trimmed = name.trim().to_string();
                    if !trimmed.is_empty() {
                        let mut per_mon = std::collections::HashMap::new();
                        let mut per_con = std::collections::HashMap::new();
                        let mut first_b = 50u32;
                        for (i, d) in displays.iter().enumerate() {
                            if i == 0 {
                                first_b = d.brightness;
                            }
                            per_mon.insert(d.key.clone(), d.brightness);
                            if let Some(c) = d.contrast {
                                per_con.insert(d.key.clone(), c);
                            }
                        }
                        cfg.experimental.profiles.push(BrightnessProfile {
                            name: trimmed,
                            brightness: first_b,
                            per_monitor: per_mon,
                            per_monitor_contrast: per_con,
                        });
                        changed = true;
                    }
                }
            }
            HitAction::ApplyProfile(idx) => {
                self.pending_events.push(SettingsEvent::ApplyProfile(idx));
            }
            HitAction::RenameProfile(idx) => {
                if let Some(p) = cfg.experimental.profiles.get(idx) {
                    if let Some(new_name) = prompt_text(
                        self.hwnd,
                        "Rename Profile",
                        "Profile name:",
                        &p.name,
                    ) {
                        let trimmed = new_name.trim().to_string();
                        if !trimmed.is_empty() {
                            if let Some(p_mut) = cfg.experimental.profiles.get_mut(idx) {
                                p_mut.name = trimmed;
                                changed = true;
                            }
                        }
                    }
                }
            }
            HitAction::DeleteProfile(idx) => {
                if idx < cfg.experimental.profiles.len() {
                    cfg.experimental.profiles.remove(idx);
                    changed = true;
                }
            }
            HitAction::ToggleExpBelowZero => {
                cfg.experimental.below_zero_dim = !cfg.experimental.below_zero_dim;
                changed = true;
            }
            HitAction::AdjustBelowZeroMax(d) => {
                cfg.experimental.below_zero_max_dark =
                    (cfg.experimental.below_zero_max_dark as i32 + d).clamp(10, 80) as u32;
                changed = true;
            }
            HitAction::ToggleExpInputSwitch => {
                cfg.experimental.input_switch = !cfg.experimental.input_switch;
                changed = true;
            }
            HitAction::SwitchInputNow(key, vcp_val) => {
                self.pending_events
                    .push(SettingsEvent::SwitchInput { key, vcp_val });
            }
            HitAction::SwitchInputCustom(key) => {
                if let Some(inp) = prompt_text(
                    self.hwnd,
                    "Custom DDC/CI Input Source (VCP 0x60)",
                    "Enter decimal or 0x hex value (e.g. 15=DP1, 17=HDMI1, 0x90=LG):",
                    "17",
                ) {
                    let s = inp.trim();
                    let parsed = if let Some(hex) = s.strip_prefix("0x").or_else(|| s.strip_prefix("0X")) {
                        u32::from_str_radix(hex, 16).ok()
                    } else {
                        s.parse::<u32>().ok()
                    };
                    if let Some(val) = parsed {
                        self.pending_events
                            .push(SettingsEvent::SwitchInput { key, vcp_val: val });
                    }
                }
            }
            HitAction::ToggleExpHdrNightLight => {
                cfg.experimental.hdr_night_light = !cfg.experimental.hdr_night_light;
                changed = true;
            }
            HitAction::ActionToggleHdr => {
                self.pending_events.push(SettingsEvent::ToggleHdr(None));
            }
            HitAction::ActionToggleNightLight => {
                self.pending_events.push(SettingsEvent::ToggleNightLight);
            }
            HitAction::ToggleExpAmbient => {
                cfg.experimental.ambient_sensor = !cfg.experimental.ambient_sensor;
                changed = true;
            }
            HitAction::AdjustAmbientMin(d) => {
                let hi = cfg.experimental.ambient_max as i32 - 5;
                cfg.experimental.ambient_min =
                    (cfg.experimental.ambient_min as i32 + d).clamp(0, hi.max(0)) as u32;
                changed = true;
            }
            HitAction::AdjustAmbientMax(d) => {
                let lo = cfg.experimental.ambient_min as i32 + 5;
                cfg.experimental.ambient_max =
                    (cfg.experimental.ambient_max as i32 + d).clamp(lo.min(100), 100) as u32;
                changed = true;
            }
            HitAction::ToggleExpWmiSync => {
                cfg.experimental.wmi_sync = !cfg.experimental.wmi_sync;
                changed = true;
            }
            HitAction::ToggleExpCli => {
                cfg.experimental.cli_enabled = !cfg.experimental.cli_enabled;
                changed = true;
            }
            HitAction::ToggleExpMqtt => {
                cfg.experimental.mqtt_enabled = !cfg.experimental.mqtt_enabled;
                changed = true;
            }
            HitAction::EditMqttBroker => {
                if let Some(inp) = prompt_text(
                    self.hwnd,
                    "Local MQTT Broker",
                    "Host:Port (e.g. 127.0.0.1:1883 or 192.168.1.10:1883):",
                    &cfg.experimental.mqtt_broker,
                ) {
                    let t = inp.trim().to_string();
                    if !t.is_empty() {
                        cfg.experimental.mqtt_broker = t;
                        changed = true;
                    }
                }
            }
            HitAction::EditMqttTopic => {
                if let Some(inp) = prompt_text(
                    self.hwnd,
                    "MQTT Topic Prefix",
                    "Prefix (subscribes <prefix>/set, publishes <prefix>/state):",
                    &cfg.experimental.mqtt_topic,
                ) {
                    let t = inp.trim().trim_matches('/').to_string();
                    if !t.is_empty() {
                        cfg.experimental.mqtt_topic = t;
                        changed = true;
                    }
                }
            }
            HitAction::EditMqttUser => {
                if let Some(inp) = prompt_text(
                    self.hwnd,
                    "MQTT Username",
                    "Optional broker username (leave empty for anonymous):",
                    &cfg.experimental.mqtt_user,
                ) {
                    cfg.experimental.mqtt_user = inp.trim().to_string();
                    changed = true;
                }
            }
            HitAction::EditMqttPass => {
                if let Some(inp) = prompt_secret(
                    self.hwnd,
                    "MQTT Password",
                    "Optional broker password (stored encrypted via Windows DPAPI):",
                    &cfg.experimental.mqtt_pass,
                ) {
                    // Passwords are taken verbatim (leading/trailing spaces may be significant)
                    cfg.experimental.mqtt_pass = inp;
                    changed = true;
                }
            }
        }

        if changed {
            self.pending_events.push(SettingsEvent::ConfigChanged {
                need_rehook,
                need_refresh,
            });
        }
        self.invalidate();
    }

    fn ensure_fonts(&mut self, face: PCWSTR) -> (HFONT, HFONT, HFONT, HFONT) {
        if let Some((dpi, norm, bold, title, small)) = self.fonts {
            if dpi == self.dpi {
                return (norm, bold, title, small);
            }
            unsafe {
                let _ = DeleteObject(HGDIOBJ(norm.0));
                let _ = DeleteObject(HGDIOBJ(bold.0));
                let _ = DeleteObject(HGDIOBJ(title.0));
                let _ = DeleteObject(HGDIOBJ(small.0));
            }
        }
        let s = self.scale();
        let norm = ui_font((14.0 * s).round() as i32, face, false);
        let bold = ui_font((14.0 * s).round() as i32, face, true);
        let title = ui_font((24.0 * s).round() as i32, face, true);
        let small = ui_font((12.0 * s).round() as i32, face, false);
        self.fonts = Some((self.dpi, norm, bold, title, small));
        (norm, bold, title, small)
    }

    pub fn paint(
        &mut self,
        theme: &Theme,
        cfg: &AppConfig,
        displays: &[DisplayInfo],
        cpu_summary: &str,
        exp_status: &ExperimentalStatus,
        face: PCWSTR,
    ) {
        let (f_norm, f_bold, f_title, f_small) = self.ensure_fonts(face);
        unsafe {
            let mut ps = windows::Win32::Graphics::Gdi::PAINTSTRUCT::default();
            let hdc = windows::Win32::Graphics::Gdi::BeginPaint(self.hwnd, &mut ps);
            let mut rc = RECT::default();
            let _ = GetClientRect(self.hwnd, &mut rc);
            let (w, h) = (rc.right, rc.bottom);
            if w > 0 && h > 0 {
                let mdc = CreateCompatibleDC(Some(hdc));
                let bmi = BITMAPINFO {
                    bmiHeader: BITMAPINFOHEADER {
                        biSize: size_of::<BITMAPINFOHEADER>() as u32,
                        biWidth: w,
                        biHeight: -h,
                        biPlanes: 1,
                        biBitCount: 32,
                        biCompression: BI_RGB.0,
                        ..Default::default()
                    },
                    ..Default::default()
                };
                let mut bits = std::ptr::null_mut();
                if let Ok(bmp) = CreateDIBSection(Some(mdc), &bmi, DIB_RGB_COLORS, &mut bits, None, 0)
                {
                    let old = SelectObject(mdc, HGDIOBJ(bmp.0));
                    let px = std::slice::from_raw_parts_mut(bits as *mut u32, (w * h) as usize);
                    let mut cv = Canvas { w, h, px };
                    let mut texts = Vec::new();
                    self.render_scene(
                        &mut cv,
                        &mut texts,
                        theme,
                        cfg,
                        displays,
                        cpu_summary,
                        exp_status,
                    );

                    SetBkMode(mdc, TRANSPARENT);
                    for cmd in texts {
                        let font = match cmd.font_kind {
                            1 => f_bold,
                            2 => f_title,
                            3 => f_small,
                            _ => f_norm,
                        };
                        SelectObject(mdc, HGDIOBJ(font.0));
                        SetTextColor(mdc, colorref(cmd.color));
                        let mut wide: Vec<u16> = cmd.text.encode_utf16().collect();
                        let mut trc = RECT {
                            left: cmd.x0 as i32,
                            top: cmd.y0 as i32,
                            right: cmd.x1 as i32,
                            bottom: cmd.y1 as i32,
                        };
                        DrawTextW(mdc, &mut wide, &mut trc, windows::Win32::Graphics::Gdi::DRAW_TEXT_FORMAT(cmd.flags));
                    }

                    let _ = BitBlt(hdc, 0, 0, w, h, Some(mdc), 0, 0, SRCCOPY);
                    SelectObject(mdc, old);
                    let _ = DeleteObject(HGDIOBJ(bmp.0));
                }
                let _ = DeleteDC(mdc);
            }
            let _ = windows::Win32::Graphics::Gdi::EndPaint(self.hwnd, &ps);
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn render_scene(
        &mut self,
        cv: &mut Canvas,
        texts: &mut Vec<DrawTextCmd>,
        t: &Theme,
        cfg: &AppConfig,
        displays: &[DisplayInfo],
        cpu_summary: &str,
        exp_status: &ExperimentalStatus,
    ) {
        let s = self.scale();
        let sw = (SIDEBAR_W * s).round();
        let w = cv.w as f32;
        let h = cv.h as f32;

        self.hits.clear();
        cv.clear(t.bg);
        cv.rect(0, 0, sw as i32, cv.h, t.sidebar);
        cv.rect(sw as i32, 0, sw as i32 + 1, cv.h, t.card_border);

        // --- Sidebar Brand Header & Navigation ---
        cv.brand_badge(16.0 * s, 18.0 * s, 32.0 * s, t);
        texts.push(DrawTextCmd {
            text: "PwnNits".into(),
            x0: 56.0 * s,
            y0: 16.0 * s,
            x1: sw - 10.0 * s,
            y1: 35.0 * s,
            color: t.text,
            font_kind: 1,
            flags: DT_LEFT.0 | DT_VCENTER.0 | DT_SINGLELINE.0 | DT_NOPREFIX.0,
        });
        texts.push(DrawTextCmd {
            text: "by PwnHero · v0.2.1".into(),
            x0: 56.0 * s,
            y0: 34.0 * s,
            x1: sw - 10.0 * s,
            y1: 50.0 * s,
            color: t.sub,
            font_kind: 3,
            flags: DT_LEFT.0 | DT_VCENTER.0 | DT_SINGLELINE.0 | DT_NOPREFIX.0,
        });
        cv.rect(
            (14.0 * s) as i32,
            (62.0 * s) as i32,
            (sw - 14.0 * s) as i32,
            (62.0 * s) as i32 + 1,
            t.card_border,
        );

        let mut ny = 74.0 * s;
        for &tab in &Tab::ALL {
            let x0 = 10.0 * s;
            let x1 = sw - 10.0 * s;
            let y1 = ny + 38.0 * s;
            let selected = self.tab == tab;
            let hit_i = self.hits.len();
            self.hits.push(HitBox {
                x0,
                y0: ny,
                x1,
                y1,
                action: HitAction::SelectTab(tab),
            });
            let hovered = self.hover_idx == Some(hit_i);
            if selected {
                cv.rrect(x0, ny, x1, y1, 6.0 * s, t.card);
                cv.rrect(x0 + 2.0 * s, ny + 9.0 * s, x0 + 5.5 * s, y1 - 9.0 * s, 2.0 * s, t.accent);
            } else if hovered {
                cv.rrect(x0, ny, x1, y1, 6.0 * s, t.card_hover);
            }
            texts.push(DrawTextCmd {
                text: tab.title().into(),
                x0: x0 + 16.0 * s,
                y0: ny,
                x1: x1 - 8.0 * s,
                y1,
                color: if selected { t.text } else { t.sub },
                font_kind: if selected { 1 } else { 0 },
                flags: DT_LEFT.0 | DT_VCENTER.0 | DT_SINGLELINE.0 | DT_NOPREFIX.0,
            });
            ny += 44.0 * s;
        }

        // --- Content Panel ---
        let cx0 = sw + 24.0 * s;
        let cx1 = (w - 28.0 * s).max(cx0 + 300.0 * s);
        let mut y = 20.0 * s - self.scroll_y * s;

        let push_title = |title: &str, desc: &str, y: &mut f32, texts: &mut Vec<DrawTextCmd>| {
            texts.push(DrawTextCmd {
                text: title.into(),
                x0: cx0,
                y0: *y,
                x1: cx1,
                y1: *y + 32.0 * s,
                color: t.text,
                font_kind: 2,
                flags: DT_LEFT.0 | DT_VCENTER.0 | DT_SINGLELINE.0 | DT_NOPREFIX.0,
            });
            *y += 34.0 * s;
            if !desc.is_empty() {
                texts.push(DrawTextCmd {
                    text: desc.into(),
                    x0: cx0,
                    y0: *y,
                    x1: cx1,
                    y1: *y + 20.0 * s,
                    color: t.sub,
                    font_kind: 3,
                    flags: DT_LEFT.0 | DT_VCENTER.0 | DT_SINGLELINE.0 | DT_END_ELLIPSIS.0 | DT_NOPREFIX.0,
                });
                *y += 26.0 * s;
            } else {
                *y += 12.0 * s;
            }
        };

        let push_section = |title: &str, y: &mut f32, texts: &mut Vec<DrawTextCmd>| {
            *y += 8.0 * s;
            texts.push(DrawTextCmd {
                text: title.into(),
                x0: cx0,
                y0: *y,
                x1: cx1,
                y1: *y + 26.0 * s,
                color: t.text,
                font_kind: 1,
                flags: DT_LEFT.0 | DT_VCENTER.0 | DT_SINGLELINE.0 | DT_NOPREFIX.0,
            });
            *y += 32.0 * s;
        };

        let draw_toggle_card =
            |cv: &mut Canvas,
             texts: &mut Vec<DrawTextCmd>,
             hits: &mut Vec<HitBox>,
             hover_idx: Option<usize>,
             y: &mut f32,
             title: &str,
             desc: &str,
             on: bool,
             action: HitAction| {
                let ch = if desc.is_empty() { 50.0 * s } else { 64.0 * s };
                if *y + ch > 0.0 && *y < h {
                    let hit_i = hits.len();
                    hits.push(HitBox {
                        x0: cx0,
                        y0: *y,
                        x1: cx1,
                        y1: *y + ch,
                        action,
                    });
                    let fill = if hover_idx == Some(hit_i) {
                        t.card_hover
                    } else {
                        t.card
                    };
                    cv.rrect_border(cx0, *y, cx1, *y + ch, 8.0 * s, fill, t.card_border, 1.0);

                    let tw = 42.0 * s;
                    let th = 22.0 * s;
                    let tx = cx1 - tw - 16.0 * s;
                    let ty = *y + (ch - th) * 0.5;
                    cv.toggle(tx, ty, tw, th, on, t);

                    texts.push(DrawTextCmd {
                        text: if on { "On" } else { "Off" }.into(),
                        x0: tx - 38.0 * s,
                        y0: *y,
                        x1: tx - 8.0 * s,
                        y1: *y + ch,
                        color: t.sub,
                        font_kind: 3,
                        flags: DT_RIGHT.0 | DT_VCENTER.0 | DT_SINGLELINE.0 | DT_NOPREFIX.0,
                    });

                    if desc.is_empty() {
                        texts.push(DrawTextCmd {
                            text: title.into(),
                            x0: cx0 + 16.0 * s,
                            y0: *y,
                            x1: tx - 44.0 * s,
                            y1: *y + ch,
                            color: t.text,
                            font_kind: 0,
                            flags: DT_LEFT.0 | DT_VCENTER.0 | DT_SINGLELINE.0 | DT_NOPREFIX.0,
                        });
                    } else {
                        texts.push(DrawTextCmd {
                            text: title.into(),
                            x0: cx0 + 16.0 * s,
                            y0: *y + 10.0 * s,
                            x1: tx - 44.0 * s,
                            y1: *y + 30.0 * s,
                            color: t.text,
                            font_kind: 0,
                            flags: DT_LEFT.0 | DT_VCENTER.0 | DT_SINGLELINE.0 | DT_NOPREFIX.0,
                        });
                        texts.push(DrawTextCmd {
                            text: desc.into(),
                            x0: cx0 + 16.0 * s,
                            y0: *y + 32.0 * s,
                            x1: tx - 44.0 * s,
                            y1: *y + ch - 8.0 * s,
                            color: t.sub,
                            font_kind: 3,
                            flags: DT_LEFT.0 | DT_SINGLELINE.0 | DT_END_ELLIPSIS.0 | DT_NOPREFIX.0,
                        });
                    }
                }
                *y += ch + 8.0 * s;
            };

        let draw_action_card =
            |cv: &mut Canvas,
             texts: &mut Vec<DrawTextCmd>,
             hits: &mut Vec<HitBox>,
             hover_idx: Option<usize>,
             y: &mut f32,
             title: &str,
             desc: &str,
             btn_label: &str,
             btn_w_dip: f32,
             action: HitAction| {
                let ch = if desc.is_empty() { 52.0 * s } else { 64.0 * s };
                if *y + ch > 0.0 && *y < h {
                    cv.rrect_border(cx0, *y, cx1, *y + ch, 8.0 * s, t.card, t.card_border, 1.0);
                    let bw = btn_w_dip * s;
                    let bh = 30.0 * s;
                    let bx = cx1 - bw - 14.0 * s;
                    let by = *y + (ch - bh) * 0.5;
                    let hit_i = hits.len();
                    hits.push(HitBox {
                        x0: bx,
                        y0: by,
                        x1: bx + bw,
                        y1: by + bh,
                        action,
                    });
                    let bfill = if hover_idx == Some(hit_i) {
                        t.card_hover
                    } else {
                        t.input_bg
                    };
                    cv.rrect_border(bx, by, bx + bw, by + bh, 6.0 * s, bfill, t.card_border, 1.0);
                    texts.push(DrawTextCmd {
                        text: btn_label.into(),
                        x0: bx + 6.0 * s,
                        y0: by,
                        x1: bx + bw - 6.0 * s,
                        y1: by + bh,
                        color: t.text,
                        font_kind: 3,
                        flags: DT_CENTER.0 | DT_VCENTER.0 | DT_SINGLELINE.0 | DT_NOPREFIX.0,
                    });

                    if desc.is_empty() {
                        texts.push(DrawTextCmd {
                            text: title.into(),
                            x0: cx0 + 16.0 * s,
                            y0: *y,
                            x1: bx - 12.0 * s,
                            y1: *y + ch,
                            color: t.text,
                            font_kind: 0,
                            flags: DT_LEFT.0 | DT_VCENTER.0 | DT_SINGLELINE.0 | DT_NOPREFIX.0,
                        });
                    } else {
                        texts.push(DrawTextCmd {
                            text: title.into(),
                            x0: cx0 + 16.0 * s,
                            y0: *y + 10.0 * s,
                            x1: bx - 12.0 * s,
                            y1: *y + 30.0 * s,
                            color: t.text,
                            font_kind: 0,
                            flags: DT_LEFT.0 | DT_VCENTER.0 | DT_SINGLELINE.0 | DT_NOPREFIX.0,
                        });
                        texts.push(DrawTextCmd {
                            text: desc.into(),
                            x0: cx0 + 16.0 * s,
                            y0: *y + 32.0 * s,
                            x1: bx - 12.0 * s,
                            y1: *y + ch - 8.0 * s,
                            color: t.sub,
                            font_kind: 3,
                            flags: DT_LEFT.0 | DT_SINGLELINE.0 | DT_END_ELLIPSIS.0 | DT_NOPREFIX.0,
                        });
                    }
                }
                *y += ch + 8.0 * s;
            };

        let hover_idx = self.hover_idx;
        let rec_hk = self.recording_hotkey;
        let hk_ok = self.hotkey_ok.clone();

        match self.tab {
            Tab::General => {
                push_title(
                    "General",
                    "Startup behavior, theme, taskbar icon style, and how PwnNits talks to your displays.",
                    &mut y,
                    texts,
                );
                draw_toggle_card(
                    cv,
                    texts,
                    &mut self.hits,
                    hover_idx,
                    &mut y,
                    "Launch at startup",
                    "Start PwnNits silently in the taskbar tray when Windows boots.",
                    is_autostart_enabled(),
                    HitAction::ToggleAutostart,
                );
                draw_toggle_card(
                    cv,
                    texts,
                    &mut self.hits,
                    hover_idx,
                    &mut y,
                    "Restore brightness at startup",
                    "Automatically apply each monitor's last saved brightness when PwnNits opens.",
                    cfg.apply_at_startup,
                    HitAction::ToggleApplyStartup,
                );
                draw_toggle_card(
                    cv,
                    texts,
                    &mut self.hits,
                    hover_idx,
                    &mut y,
                    "Pause while PC is locked",
                    "Stop sending brightness commands while Windows is on the lock screen.",
                    cfg.disable_on_lock_screen,
                    HitAction::ToggleDisableLock,
                );
                let theme_lbl = match cfg.theme {
                    ThemeMode::System => "System default",
                    ThemeMode::Dark => "Dark",
                    ThemeMode::Light => "Light",
                };
                draw_action_card(
                    cv,
                    texts,
                    &mut self.hits,
                    hover_idx,
                    &mut y,
                    "Appearance theme",
                    "Match Windows Dark/Light mode or lock PwnNits to a specific theme.",
                    theme_lbl,
                    140.0,
                    HitAction::CycleTheme,
                );

                // Tray icon picker card (3 crisp styles)
                let ch = 66.0 * s;
                if y + ch > 0.0 && y < h {
                    cv.rrect_border(cx0, y, cx1, y + ch, 8.0 * s, t.card, t.card_border, 1.0);
                    texts.push(DrawTextCmd {
                        text: "Taskbar tray icon".into(),
                        x0: cx0 + 16.0 * s,
                        y0: y + 10.0 * s,
                        x1: cx1 - 170.0 * s,
                        y1: y + 30.0 * s,
                        color: t.text,
                        font_kind: 0,
                        flags: DT_LEFT.0 | DT_VCENTER.0 | DT_SINGLELINE.0 | DT_NOPREFIX.0,
                    });
                    texts.push(DrawTextCmd {
                        text: "Pick the brightness icon style shown in your Windows system tray.".into(),
                        x0: cx0 + 16.0 * s,
                        y0: y + 32.0 * s,
                        x1: cx1 - 170.0 * s,
                        y1: y + ch - 8.0 * s,
                        color: t.sub,
                        font_kind: 3,
                        flags: DT_LEFT.0 | DT_SINGLELINE.0 | DT_END_ELLIPSIS.0 | DT_NOPREFIX.0,
                    });
                    for style_i in 0u8..3 {
                        let bw = 42.0 * s;
                        let bh = 38.0 * s;
                        let bx = cx1 - (3 - style_i) as f32 * (bw + 8.0 * s) - 6.0 * s;
                        let by = y + (ch - bh) * 0.5;
                        let hi = self.hits.len();
                        self.hits.push(HitBox {
                            x0: bx,
                            y0: by,
                            x1: bx + bw,
                            y1: by + bh,
                            action: HitAction::SetTrayStyle(style_i),
                        });
                        let active = cfg.tray_icon_style == style_i;
                        let fill = if active {
                            t.accent
                        } else if hover_idx == Some(hi) {
                            t.card_hover
                        } else {
                            t.input_bg
                        };
                        cv.rrect_border(bx, by, bx + bw, by + bh, 6.0 * s, fill, t.card_border, 1.0);
                        cv.sun(
                            bx + bw * 0.5,
                            by + bh * 0.5,
                            20.0 * s,
                            1.0,
                            style_i,
                            if active { t.accent_text } else { t.text },
                        );
                    }
                }
                y += ch + 8.0 * s;

                push_section("Monitor Control Methods", &mut y, texts);
                draw_toggle_card(
                    cv,
                    texts,
                    &mut self.hits,
                    hover_idx,
                    &mut y,
                    "Hardware DDC/CI (External monitors)",
                    "Adjust real backlight on external screens via HDMI, DisplayPort, or USB-C.",
                    cfg.enable_ddcci,
                    HitAction::ToggleDetectDdc,
                );
                draw_toggle_card(
                    cv,
                    texts,
                    &mut self.hits,
                    hover_idx,
                    &mut y,
                    "Built-in laptop backlight (WMI)",
                    "Control internal laptop screens natively through Windows.",
                    cfg.enable_wmi,
                    HitAction::ToggleDetectWmi,
                );
                draw_toggle_card(
                    cv,
                    texts,
                    &mut self.hits,
                    hover_idx,
                    &mut y,
                    "Windows HDR / SDR brightness",
                    "Adjust Windows SDR content brightness slider whenever HDR is turned on.",
                    cfg.enable_sdr,
                    HitAction::ToggleDetectSdr,
                );
                draw_toggle_card(
                    cv,
                    texts,
                    &mut self.hits,
                    hover_idx,
                    &mut y,
                    "Software dimming fallback",
                    "Dim monitors that lack DDC/CI using a smooth overlay (hidden from screenshots).",
                    cfg.enable_software,
                    HitAction::ToggleDetectSoft,
                );

                push_section("Popup & Sync Behavior", &mut y, texts);
                let ov_lbl = match cfg.overlay_mode {
                    OverlayMode::Always => "Always show",
                    OverlayMode::ExceptGames => "Skip fullscreen games",
                    OverlayMode::Never => "Never show",
                };
                draw_action_card(
                    cv,
                    texts,
                    &mut self.hits,
                    hover_idx,
                    &mut y,
                    "On-screen popup on hotkey",
                    "Show a brief brightness bar above the taskbar when pressing a shortcut.",
                    ov_lbl,
                    165.0,
                    HitAction::CycleOverlayMode,
                );
                draw_toggle_card(
                    cv,
                    texts,
                    &mut self.hits,
                    hover_idx,
                    &mut y,
                    "Re-apply brightness after wake",
                    "Restore brightness automatically when monitors wake from sleep or reconnect.",
                    cfg.auto_apply_brightness,
                    HitAction::ToggleAutoApply,
                );
                draw_toggle_card(
                    cv,
                    texts,
                    &mut self.hits,
                    hover_idx,
                    &mut y,
                    "Follow Windows theme changes",
                    "Update tray icon and colors automatically when Windows switches Dark/Light mode.",
                    cfg.theme_update_detection,
                    HitAction::ToggleThemeDetect,
                );
                draw_toggle_card(
                    cv,
                    texts,
                    &mut self.hits,
                    hover_idx,
                    &mut y,
                    "Watch monitor power events",
                    "Detect when displays power off/on so brightness stays synced.",
                    cfg.power_state_detection,
                    HitAction::TogglePowerDetect,
                );

                push_section("Resource & CPU Isolation", &mut y, texts);
                let ch = 64.0 * s;
                if y + ch > 0.0 && y < h {
                    cv.rrect_border(cx0, y, cx1, y + ch, 8.0 * s, t.card, t.card_border, 1.0);
                    texts.push(DrawTextCmd {
                        text: "Automatic single-core pinning (gaming-safe)".into(),
                        x0: cx0 + 16.0 * s,
                        y0: y + 10.0 * s,
                        x1: cx1 - 16.0 * s,
                        y1: y + 30.0 * s,
                        color: t.text,
                        font_kind: 0,
                        flags: DT_LEFT.0 | DT_VCENTER.0 | DT_SINGLELINE.0 | DT_NOPREFIX.0,
                    });
                    texts.push(DrawTextCmd {
                        text: cpu_summary.into(),
                        x0: cx0 + 16.0 * s,
                        y0: y + 32.0 * s,
                        x1: cx1 - 16.0 * s,
                        y1: y + ch - 8.0 * s,
                        color: t.success,
                        font_kind: 3,
                        flags: DT_LEFT.0 | DT_SINGLELINE.0 | DT_END_ELLIPSIS.0 | DT_NOPREFIX.0,
                    });
                }
                y += ch + 8.0 * s;

                push_section("Maintenance", &mut y, texts);
                draw_action_card(
                    cv,
                    texts,
                    &mut self.hits,
                    hover_idx,
                    &mut y,
                    "Save diagnostic report",
                    "Export detected monitors and current config to Desktop for troubleshooting.",
                    "Save Report",
                    130.0,
                    HitAction::GenerateReport,
                );
                draw_action_card(
                    cv,
                    texts,
                    &mut self.hits,
                    hover_idx,
                    &mut y,
                    "Reset all settings",
                    "Restore all preferences, monitor options, and shortcuts back to defaults.",
                    "Reset Defaults",
                    130.0,
                    HitAction::ResetSettings,
                );
            }

            Tab::Monitors => {
                push_title(
                    "Monitor Settings",
                    "Rename displays, reorder or hide sliders, and set safe Min/Max brightness limits.",
                    &mut y,
                    texts,
                );

                if displays.is_empty() {
                    texts.push(DrawTextCmd {
                        text: "No displays detected yet. Click Refresh Monitors in the tray menu.".into(),
                        x0: cx0,
                        y0: y,
                        x1: cx1,
                        y1: y + 26.0 * s,
                        color: t.sub,
                        font_kind: 0,
                        flags: DT_LEFT.0 | DT_VCENTER.0 | DT_SINGLELINE.0 | DT_NOPREFIX.0,
                    });
                    y += 34.0 * s;
                } else {
                    for d in displays {
                        let mc = cfg.monitor_cfg(&d.key);
                        let ch = 222.0 * s;
                        if y + ch > 0.0 && y < h {
                            cv.rrect_border(cx0, y, cx1, y + ch, 8.0 * s, t.card, t.card_border, 1.0);
                            let disp_name = mc
                                .custom_name
                                .as_deref()
                                .filter(|n| !n.is_empty())
                                .unwrap_or(&d.name);

                            // Header: Name + Live status summary
                            texts.push(DrawTextCmd {
                                text: format!("{disp_name}  ({})", d.internal_id),
                                x0: cx0 + 16.0 * s,
                                y0: y + 10.0 * s,
                                x1: cx1 - 220.0 * s,
                                y1: y + 32.0 * s,
                                color: t.text,
                                font_kind: 1,
                                flags: DT_LEFT.0 | DT_VCENTER.0 | DT_SINGLELINE.0 | DT_END_ELLIPSIS.0 | DT_NOPREFIX.0,
                            });
                            let hdr_str = if d.hdr_active {
                                "HDR On"
                            } else if d.hdr_supported {
                                "HDR Off"
                            } else {
                                "SDR"
                            };
                            texts.push(DrawTextCmd {
                                text: format!("{} · {}% · {}", d.method.label(), d.brightness, hdr_str),
                                x0: cx1 - 215.0 * s,
                                y0: y + 10.0 * s,
                                x1: cx1 - 16.0 * s,
                                y1: y + 32.0 * s,
                                color: t.accent,
                                font_kind: 3,
                                flags: DT_RIGHT.0 | DT_VCENTER.0 | DT_SINGLELINE.0 | DT_NOPREFIX.0,
                            });

                            let method_desc = match d.method {
                                crate::monitor::CommMethod::DdcCi => {
                                    "Controlled directly in monitor hardware via DDC/CI (real backlight)."
                                }
                                crate::monitor::CommMethod::Wmi => {
                                    "Controlled via Windows internal laptop backlight (WMI)."
                                }
                                crate::monitor::CommMethod::HdrSdr => {
                                    "Controlled via Windows HDR/SDR content brightness slider."
                                }
                                crate::monitor::CommMethod::Software => {
                                    "Uses capture-safe software dimming (monitor did not answer DDC/CI)."
                                }
                                crate::monitor::CommMethod::None => {
                                    "No control method enabled for this display (check General tab)."
                                }
                            };
                            texts.push(DrawTextCmd {
                                text: method_desc.into(),
                                x0: cx0 + 16.0 * s,
                                y0: y + 32.0 * s,
                                x1: cx1 - 16.0 * s,
                                y1: y + 48.0 * s,
                                color: t.sub,
                                font_kind: 3,
                                flags: DT_LEFT.0 | DT_VCENTER.0 | DT_SINGLELINE.0 | DT_END_ELLIPSIS.0 | DT_NOPREFIX.0,
                            });

                            // Divider under header
                            let div1 = (y + 54.0 * s) as i32;
                            cv.rect((cx0 + 14.0 * s) as i32, div1, (cx1 - 14.0 * s) as i32, div1 + 1, t.card_border);

                            // Sub-row 1: Display name & slider order
                            let r1y = y + 64.0 * s;
                            texts.push(DrawTextCmd {
                                text: "Display name & slider order".into(),
                                x0: cx0 + 16.0 * s,
                                y0: r1y,
                                x1: cx1 - 245.0 * s,
                                y1: r1y + 18.0 * s,
                                color: t.text,
                                font_kind: 0,
                                flags: DT_LEFT.0 | DT_VCENTER.0 | DT_SINGLELINE.0 | DT_NOPREFIX.0,
                            });
                            texts.push(DrawTextCmd {
                                text: "Set a custom label or change order in the tray popup.".into(),
                                x0: cx0 + 16.0 * s,
                                y0: r1y + 20.0 * s,
                                x1: cx1 - 245.0 * s,
                                y1: r1y + 36.0 * s,
                                color: t.sub,
                                font_kind: 3,
                                flags: DT_LEFT.0 | DT_SINGLELINE.0 | DT_END_ELLIPSIS.0 | DT_NOPREFIX.0,
                            });
                            let b1_y = r1y + 4.0 * s;
                            let b1_h = 28.0 * s;
                            let row1_btns: [(&str, f32, HitAction); 3] = [
                                ("Rename", 72.0, HitAction::RenameMonitor(d.key.clone())),
                                ("Move Up", 72.0, HitAction::MoveMonitor(d.key.clone(), -1)),
                                ("Move Down", 84.0, HitAction::MoveMonitor(d.key.clone(), 1)),
                            ];
                            let mut bx = cx1 - (72.0 + 72.0 + 84.0 + 12.0 + 16.0) * s;
                            for (lbl, pw_dip, act) in row1_btns {
                                let pw = pw_dip * s;
                                let hi = self.hits.len();
                                self.hits.push(HitBox {
                                    x0: bx,
                                    y0: b1_y,
                                    x1: bx + pw,
                                    y1: b1_y + b1_h,
                                    action: act,
                                });
                                let fill = if hover_idx == Some(hi) { t.card_hover } else { t.input_bg };
                                cv.rrect_border(bx, b1_y, bx + pw, b1_y + b1_h, 5.0 * s, fill, t.card_border, 1.0);
                                texts.push(DrawTextCmd {
                                    text: lbl.into(),
                                    x0: bx,
                                    y0: b1_y,
                                    x1: bx + pw,
                                    y1: b1_y + b1_h,
                                    color: t.text,
                                    font_kind: 3,
                                    flags: DT_CENTER.0 | DT_VCENTER.0 | DT_SINGLELINE.0 | DT_NOPREFIX.0,
                                });
                                bx += pw + 6.0 * s;
                            }

                            // Sub-row 2: Popup visibility & wake auto-restore
                            let r2y = y + 114.0 * s;
                            texts.push(DrawTextCmd {
                                text: "Tray visibility & wake restore".into(),
                                x0: cx0 + 16.0 * s,
                                y0: r2y,
                                x1: cx1 - 285.0 * s,
                                y1: r2y + 18.0 * s,
                                color: t.text,
                                font_kind: 0,
                                flags: DT_LEFT.0 | DT_VCENTER.0 | DT_SINGLELINE.0 | DT_NOPREFIX.0,
                            });
                            texts.push(DrawTextCmd {
                                text: "Show slider in tray popup and re-apply brightness after sleep.".into(),
                                x0: cx0 + 16.0 * s,
                                y0: r2y + 20.0 * s,
                                x1: cx1 - 285.0 * s,
                                y1: r2y + 36.0 * s,
                                color: t.sub,
                                font_kind: 3,
                                flags: DT_LEFT.0 | DT_SINGLELINE.0 | DT_END_ELLIPSIS.0 | DT_NOPREFIX.0,
                            });
                            let b2_y = r2y + 4.0 * s;
                            let row2_btns: [(&str, f32, bool, HitAction); 2] = [
                                (
                                    if mc.hidden { "Tray: Hidden" } else { "Tray: Shown" },
                                    112.0,
                                    !mc.hidden,
                                    HitAction::ToggleHideMonitor(d.key.clone()),
                                ),
                                (
                                    if mc.skip_auto_apply {
                                        "Wake Restore: Off"
                                    } else {
                                        "Wake Restore: On"
                                    },
                                    142.0,
                                    !mc.skip_auto_apply,
                                    HitAction::ToggleSkipAutoApply(d.key.clone()),
                                ),
                            ];
                            let mut bx2 = cx1 - (112.0 + 142.0 + 6.0 + 16.0) * s;
                            for (lbl, pw_dip, active, act) in row2_btns {
                                let pw = pw_dip * s;
                                let hi = self.hits.len();
                                self.hits.push(HitBox {
                                    x0: bx2,
                                    y0: b2_y,
                                    x1: bx2 + pw,
                                    y1: b2_y + b1_h,
                                    action: act,
                                });
                                let fill = if hover_idx == Some(hi) { t.card_hover } else { t.input_bg };
                                let border = if active { t.accent } else { t.card_border };
                                cv.rrect_border(bx2, b2_y, bx2 + pw, b2_y + b1_h, 5.0 * s, fill, border, 1.0);
                                texts.push(DrawTextCmd {
                                    text: lbl.into(),
                                    x0: bx2,
                                    y0: b2_y,
                                    x1: bx2 + pw,
                                    y1: b2_y + b1_h,
                                    color: if active { t.text } else { t.sub },
                                    font_kind: 3,
                                    flags: DT_CENTER.0 | DT_VCENTER.0 | DT_SINGLELINE.0 | DT_NOPREFIX.0,
                                });
                                bx2 += pw + 6.0 * s;
                            }

                            // Sub-row 3: Brightness range limits (Min / Max)
                            let r3y = y + 164.0 * s;
                            texts.push(DrawTextCmd {
                                text: "Brightness range limits".into(),
                                x0: cx0 + 16.0 * s,
                                y0: r3y,
                                x1: cx1 - 285.0 * s,
                                y1: r3y + 18.0 * s,
                                color: t.text,
                                font_kind: 0,
                                flags: DT_LEFT.0 | DT_VCENTER.0 | DT_SINGLELINE.0 | DT_NOPREFIX.0,
                            });
                            texts.push(DrawTextCmd {
                                text: "Map your 0%–100% slider to a softer hardware Min/Max range.".into(),
                                x0: cx0 + 16.0 * s,
                                y0: r3y + 20.0 * s,
                                x1: cx1 - 285.0 * s,
                                y1: r3y + 36.0 * s,
                                color: t.sub,
                                font_kind: 3,
                                flags: DT_LEFT.0 | DT_SINGLELINE.0 | DT_END_ELLIPSIS.0 | DT_NOPREFIX.0,
                            });

                            let b3_y = r3y + 4.0 * s;
                            let mut nx = cx1 - 274.0 * s;
                            let limit_groups: [(&str, u32, HitAction, HitAction); 2] = [
                                (
                                    "Min",
                                    mc.norm_min,
                                    HitAction::AdjustNormMin(d.key.clone(), -5),
                                    HitAction::AdjustNormMin(d.key.clone(), 5),
                                ),
                                (
                                    "Max",
                                    mc.norm_max,
                                    HitAction::AdjustNormMax(d.key.clone(), -5),
                                    HitAction::AdjustNormMax(d.key.clone(), 5),
                                ),
                            ];
                            for (lbl, val, dec, inc) in limit_groups {
                                texts.push(DrawTextCmd {
                                    text: lbl.into(),
                                    x0: nx,
                                    y0: b3_y,
                                    x1: nx + 28.0 * s,
                                    y1: b3_y + b1_h,
                                    color: t.sub,
                                    font_kind: 3,
                                    flags: DT_LEFT.0 | DT_VCENTER.0 | DT_SINGLELINE.0 | DT_NOPREFIX.0,
                                });
                                nx += 30.0 * s;
                                for (sym, act) in [("-", dec), ("+", inc)] {
                                    let bw = 24.0 * s;
                                    let hi = self.hits.len();
                                    self.hits.push(HitBox {
                                        x0: nx,
                                        y0: b3_y,
                                        x1: nx + bw,
                                        y1: b3_y + b1_h,
                                        action: act,
                                    });
                                    let fill = if hover_idx == Some(hi) { t.card_hover } else { t.input_bg };
                                    cv.rrect_border(nx, b3_y, nx + bw, b3_y + b1_h, 4.0 * s, fill, t.card_border, 1.0);
                                    texts.push(DrawTextCmd {
                                        text: sym.into(),
                                        x0: nx,
                                        y0: b3_y,
                                        x1: nx + bw,
                                        y1: b3_y + b1_h,
                                        color: t.text,
                                        font_kind: 1,
                                        flags: DT_CENTER.0 | DT_VCENTER.0 | DT_SINGLELINE.0 | DT_NOPREFIX.0,
                                    });
                                    nx += bw + 3.0 * s;
                                    if sym == "-" {
                                        texts.push(DrawTextCmd {
                                            text: format!("{val}%"),
                                            x0: nx,
                                            y0: b3_y,
                                            x1: nx + 38.0 * s,
                                            y1: b3_y + b1_h,
                                            color: t.text,
                                            font_kind: 3,
                                            flags: DT_CENTER.0 | DT_VCENTER.0 | DT_SINGLELINE.0 | DT_NOPREFIX.0,
                                        });
                                        nx += 41.0 * s;
                                    }
                                }
                                nx += 10.0 * s;
                            }
                        }
                        y += ch + 10.0 * s;
                    }
                }

                push_section("Global Display Options", &mut y, texts);
                let rate_lbl = format!("{} ms", cfg.update_rate_ms);
                draw_action_card(
                    cv,
                    texts,
                    &mut self.hits,
                    hover_idx,
                    &mut y,
                    "Hardware update delay",
                    "Pause between monitor writes while dragging sliders. Raise to 150–250 ms if screen flickers.",
                    &rate_lbl,
                    110.0,
                    HitAction::CycleUpdateRate,
                );
                draw_toggle_card(
                    cv,
                    texts,
                    &mut self.hits,
                    hover_idx,
                    &mut y,
                    "Hide closed laptop screen",
                    "Automatically hide a built-in laptop panel when the lid is closed or disabled.",
                    cfg.hide_inactive_internal,
                    HitAction::ToggleHideInactiveInternal,
                );
                draw_toggle_card(
                    cv,
                    texts,
                    &mut self.hits,
                    hover_idx,
                    &mut y,
                    "Control HDR content brightness",
                    "When Windows HDR is on, adjust Windows SDR content brightness from the main slider.",
                    cfg.sdr_replaces_primary,
                    HitAction::ToggleSdrReplaces,
                );
            }

            Tab::DdcCi => {
                push_title(
                    "DDC/CI Features",
                    "Extra hardware controls (contrast, speaker volume, hardware sleep) for external DDC/CI monitors.",
                    &mut y,
                    texts,
                );
                for d in displays {
                    let mc = cfg.monitor_cfg(&d.key);
                    let disp_name = mc
                        .custom_name
                        .as_deref()
                        .filter(|n| !n.is_empty())
                        .unwrap_or(&d.name);
                    push_section(disp_name, &mut y, texts);
                    if !d.supports_ddc_features {
                        let ch = 46.0 * s;
                        if y + ch > 0.0 && y < h {
                            cv.rrect_border(cx0, y, cx1, y + ch, 8.0 * s, t.card, t.card_border, 1.0);
                            texts.push(DrawTextCmd {
                                text: format!(
                                    "This monitor does not report DDC/CI features (currently using {}).",
                                    d.method.label()
                                ),
                                x0: cx0 + 16.0 * s,
                                y0: y,
                                x1: cx1 - 16.0 * s,
                                y1: y + ch,
                                color: t.sub,
                                font_kind: 3,
                                flags: DT_LEFT.0 | DT_VCENTER.0 | DT_SINGLELINE.0 | DT_NOPREFIX.0,
                            });
                        }
                        y += ch + 8.0 * s;
                    } else {
                        draw_toggle_card(
                            cv,
                            texts,
                            &mut self.hits,
                            hover_idx,
                            &mut y,
                            "Contrast slider (VCP 0x12)",
                            "Show a Contrast slider under this monitor in the tray flyout.",
                            mc.show_contrast,
                            HitAction::ToggleContrast(d.key.clone()),
                        );
                        draw_toggle_card(
                            cv,
                            texts,
                            &mut self.hits,
                            hover_idx,
                            &mut y,
                            "Speaker Volume slider (VCP 0x62)",
                            "Show a built-in monitor audio slider in the tray flyout.",
                            mc.show_volume,
                            HitAction::ToggleVolume(d.key.clone()),
                        );
                    }
                }

                push_section("DDC/CI Options", &mut y, texts);
                draw_toggle_card(
                    cv,
                    texts,
                    &mut self.hits,
                    hover_idx,
                    &mut y,
                    "Check Current Values",
                    "Always query hardware values when opening the flyout.",
                    cfg.check_current_values,
                    HitAction::ToggleCheckCurrent,
                );
                draw_action_card(
                    cv,
                    texts,
                    &mut self.hits,
                    hover_idx,
                    &mut y,
                    "Power State Signal",
                    "VCP 0xD6 value sent when hardware Turn Off Displays is used.",
                    cfg.power_signal.label(),
                    145.0,
                    HitAction::CyclePowerSignal,
                );
            }

            Tab::Time => {
                push_title(
                    "Time of Day & Idle Dimming",
                    "Automatically adjust brightness by clock time, sunrise/sunset, or when you step away.",
                    &mut y,
                    texts,
                );
                let now = local_now();

                // "+ Add a time" button
                let bw = 130.0 * s;
                let bh = 32.0 * s;
                if y + bh > 0.0 && y < h {
                    let hi = self.hits.len();
                    self.hits.push(HitBox {
                        x0: cx0,
                        y0: y,
                        x1: cx0 + bw,
                        y1: y + bh,
                        action: HitAction::AddTimeRule,
                    });
                    let fill = if hover_idx == Some(hi) {
                        t.card_hover
                    } else {
                        t.card
                    };
                    cv.rrect_border(cx0, y, cx0 + bw, y + bh, 6.0 * s, fill, t.card_border, 1.0);
                    texts.push(DrawTextCmd {
                        text: "+ Add a time".into(),
                        x0: cx0,
                        y0: y,
                        x1: cx0 + bw,
                        y1: y + bh,
                        color: t.text,
                        font_kind: 0,
                        flags: DT_CENTER.0 | DT_VCENTER.0 | DT_SINGLELINE.0 | DT_NOPREFIX.0,
                    });
                }
                y += bh + 12.0 * s;

                for (idx, rule) in cfg.time_rules.iter().enumerate() {
                    let ch = 58.0 * s;
                    if y + ch > 0.0 && y < h {
                        cv.rrect_border(cx0, y, cx1, y + ch, 8.0 * s, t.card, t.card_border, 1.0);
                        let py = y + 14.0 * s;
                        let ph = 30.0 * s;
                        let mut px_c = cx0 + 12.0 * s;

                        // Enable toggle pill
                        let on_lbl = if rule.enabled { "On" } else { "Off" };
                        let _hi = self.hits.len();
                        self.hits.push(HitBox {
                            x0: px_c,
                            y0: py,
                            x1: px_c + 44.0 * s,
                            y1: py + ph,
                            action: HitAction::ToggleTimeRule(idx),
                        });
                        let fill = if rule.enabled { t.accent } else { t.input_bg };
                        cv.rrect_border(px_c, py, px_c + 44.0 * s, py + ph, 5.0 * s, fill, t.card_border, 1.0);
                        texts.push(DrawTextCmd {
                            text: on_lbl.into(),
                            x0: px_c,
                            y0: py,
                            x1: px_c + 44.0 * s,
                            y1: py + ph,
                            color: if rule.enabled { t.accent_text } else { t.sub },
                            font_kind: 3,
                            flags: DT_CENTER.0 | DT_VCENTER.0 | DT_SINGLELINE.0 | DT_NOPREFIX.0,
                        });
                        px_c += 52.0 * s;

                        // Mode toggle: Clock vs Sun
                        let mode_lbl = match rule.trigger {
                            ScheduleTrigger::FixedTime { .. } => "Clock",
                            ScheduleTrigger::Sun(_) => "Sun",
                        };
                        let hi = self.hits.len();
                        self.hits.push(HitBox {
                            x0: px_c,
                            y0: py,
                            x1: px_c + 60.0 * s,
                            y1: py + ph,
                            action: HitAction::ToggleRuleTriggerType(idx),
                        });
                        let fill = if hover_idx == Some(hi) { t.card_hover } else { t.input_bg };
                        cv.rrect_border(px_c, py, px_c + 60.0 * s, py + ph, 5.0 * s, fill, t.card_border, 1.0);
                        texts.push(DrawTextCmd {
                            text: mode_lbl.into(),
                            x0: px_c,
                            y0: py,
                            x1: px_c + 60.0 * s,
                            y1: py + ph,
                            color: t.text,
                            font_kind: 3,
                            flags: DT_CENTER.0 | DT_VCENTER.0 | DT_SINGLELINE.0 | DT_NOPREFIX.0,
                        });
                        px_c += 68.0 * s;

                        // Time / Sun Event button
                        let trig_lbl = match rule.trigger {
                            ScheduleTrigger::FixedTime { hour, minute } => {
                                format!("{hour:02}:{minute:02}")
                            }
                            ScheduleTrigger::Sun(ev) => {
                                let m = sun_event_minutes(now, cfg.latitude, cfg.longitude, ev);
                                format!("{} ({})", ev.label(), format_minutes(m))
                            }
                        };
                        let tw = 155.0 * s;
                        let hi = self.hits.len();
                        self.hits.push(HitBox {
                            x0: px_c,
                            y0: py,
                            x1: px_c + tw,
                            y1: py + ph,
                            action: HitAction::EditRuleTimeOrSun(idx),
                        });
                        let fill = if hover_idx == Some(hi) { t.card_hover } else { t.input_bg };
                        cv.rrect_border(px_c, py, px_c + tw, py + ph, 5.0 * s, fill, t.card_border, 1.0);
                        texts.push(DrawTextCmd {
                            text: trig_lbl,
                            x0: px_c + 4.0 * s,
                            y0: py,
                            x1: px_c + tw - 4.0 * s,
                            y1: py + ph,
                            color: t.text,
                            font_kind: 3,
                            flags: DT_CENTER.0 | DT_VCENTER.0 | DT_SINGLELINE.0 | DT_NOPREFIX.0,
                        });
                        px_c += tw + 10.0 * s;

                        // Brightness - / val / +
                        for (lbl, delta) in [("-", -5), ("+", 5)] {
                            let w_btn = 28.0 * s;
                            let hi = self.hits.len();
                            self.hits.push(HitBox {
                                x0: px_c,
                                y0: py,
                                x1: px_c + w_btn,
                                y1: py + ph,
                                action: HitAction::AdjustRuleBrightness(idx, delta),
                            });
                            let fill = if hover_idx == Some(hi) { t.card_hover } else { t.input_bg };
                            cv.rrect_border(px_c, py, px_c + w_btn, py + ph, 5.0 * s, fill, t.card_border, 1.0);
                            texts.push(DrawTextCmd {
                                text: lbl.into(),
                                x0: px_c,
                                y0: py,
                                x1: px_c + w_btn,
                                y1: py + ph,
                                color: t.text,
                                font_kind: 1,
                                flags: DT_CENTER.0 | DT_VCENTER.0 | DT_SINGLELINE.0 | DT_NOPREFIX.0,
                            });
                            px_c += w_btn + 4.0 * s;
                            if delta < 0 {
                                texts.push(DrawTextCmd {
                                    text: format!("{}%", rule.brightness),
                                    x0: px_c,
                                    y0: py,
                                    x1: px_c + 44.0 * s,
                                    y1: py + ph,
                                    color: t.text,
                                    font_kind: 1,
                                    flags: DT_CENTER.0 | DT_VCENTER.0 | DT_SINGLELINE.0 | DT_NOPREFIX.0,
                                });
                                px_c += 48.0 * s;
                            }
                        }

                        // Delete button on right
                        let dw = 58.0 * s;
                        let dx = cx1 - dw - 12.0 * s;
                        let hi = self.hits.len();
                        self.hits.push(HitBox {
                            x0: dx,
                            y0: py,
                            x1: dx + dw,
                            y1: py + ph,
                            action: HitAction::DeleteTimeRule(idx),
                        });
                        let fill = if hover_idx == Some(hi) { t.card_hover } else { t.input_bg };
                        cv.rrect_border(dx, py, dx + dw, py + ph, 5.0 * s, fill, t.card_border, 1.0);
                        texts.push(DrawTextCmd {
                            text: "Delete".into(),
                            x0: dx,
                            y0: py,
                            x1: dx + dw,
                            y1: py + ph,
                            color: t.danger,
                            font_kind: 3,
                            flags: DT_CENTER.0 | DT_VCENTER.0 | DT_SINGLELINE.0 | DT_NOPREFIX.0,
                        });
                    }
                    y += ch + 8.0 * s;
                }

                draw_action_card(
                    cv,
                    texts,
                    &mut self.hits,
                    hover_idx,
                    &mut y,
                    "Sun position latitude",
                    "Used to calculate Dawn, Sunrise, Sunset, and Dusk locally.",
                    &format!("{:.4}°", cfg.latitude),
                    110.0,
                    HitAction::EditLatitude,
                );
                draw_action_card(
                    cv,
                    texts,
                    &mut self.hits,
                    hover_idx,
                    &mut y,
                    "Sun position longitude",
                    "East is positive, West is negative.",
                    &format!("{:.4}°", cfg.longitude),
                    110.0,
                    HitAction::EditLongitude,
                );
                draw_toggle_card(
                    cv,
                    texts,
                    &mut self.hits,
                    hover_idx,
                    &mut y,
                    "Set brightness for individual displays",
                    "Apply per-display levels instead of one uniform level.",
                    cfg.schedule_per_display,
                    HitAction::ToggleSchedulePerDisplay,
                );
                draw_toggle_card(
                    cv,
                    texts,
                    &mut self.hits,
                    hover_idx,
                    &mut y,
                    "Animate between times",
                    "Continuously interpolate brightness between scheduled times.",
                    cfg.animate_between_times,
                    HitAction::ToggleAnimateTimes,
                );
                draw_action_card(
                    cv,
                    texts,
                    &mut self.hits,
                    hover_idx,
                    &mut y,
                    "Brightness transition speed",
                    "How smoothly brightness transitions when a schedule triggers.",
                    cfg.transition_speed.label(),
                    115.0,
                    HitAction::CycleTransitionSpeed,
                );
                draw_toggle_card(
                    cv,
                    texts,
                    &mut self.hits,
                    hover_idx,
                    &mut y,
                    "Check at app startup",
                    "Apply the most relevant time-of-day rule immediately on launch.",
                    cfg.check_schedule_at_startup,
                    HitAction::ToggleCheckScheduleStartup,
                );

                push_section("Idle Detection", &mut y, texts);
                draw_toggle_card(
                    cv,
                    texts,
                    &mut self.hits,
                    hover_idx,
                    &mut y,
                    "Idle Detection",
                    "Dim displays when no mouse or keyboard input is detected.",
                    cfg.idle.enabled,
                    HitAction::ToggleIdleEnabled,
                );

                // Idle duration & dim target row
                let ch = 82.0 * s;
                if y + ch > 0.0 && y < h {
                    cv.rrect_border(cx0, y, cx1, y + ch, 8.0 * s, t.card, t.card_border, 1.0);
                    texts.push(DrawTextCmd {
                        text: "Wait time with no mouse/keyboard input before dimming (restores instantly when you return).".into(),
                        x0: cx0 + 16.0 * s,
                        y0: y + 10.0 * s,
                        x1: cx1 - 16.0 * s,
                        y1: y + 28.0 * s,
                        color: t.sub,
                        font_kind: 3,
                        flags: DT_LEFT.0 | DT_VCENTER.0 | DT_SINGLELINE.0 | DT_END_ELLIPSIS.0 | DT_NOPREFIX.0,
                    });
                    let py = y + 38.0 * s;
                    let ph = 30.0 * s;
                    let groups: [(&str, String, HitAction, HitAction); 3] = [
                        (
                            "Min:",
                            cfg.idle.minutes.to_string(),
                            HitAction::AdjustIdleMinutes(-1),
                            HitAction::AdjustIdleMinutes(1),
                        ),
                        (
                            "Sec:",
                            cfg.idle.seconds.to_string(),
                            HitAction::AdjustIdleSeconds(-5),
                            HitAction::AdjustIdleSeconds(5),
                        ),
                        (
                            "Dim to:",
                            format!("{}%", cfg.idle.dim_brightness),
                            HitAction::AdjustIdleDim(-5),
                            HitAction::AdjustIdleDim(5),
                        ),
                    ];
                    let mut gx = cx0 + 16.0 * s;
                    for (lbl, val, dec, inc) in groups {
                        texts.push(DrawTextCmd {
                            text: lbl.into(),
                            x0: gx,
                            y0: py,
                            x1: gx + 48.0 * s,
                            y1: py + ph,
                            color: t.sub,
                            font_kind: 3,
                            flags: DT_LEFT.0 | DT_VCENTER.0 | DT_SINGLELINE.0 | DT_NOPREFIX.0,
                        });
                        gx += 50.0 * s;
                        for (sym, act) in [("-", dec), ("+", inc)] {
                            let bw = 26.0 * s;
                            let hi = self.hits.len();
                            self.hits.push(HitBox {
                                x0: gx,
                                y0: py,
                                x1: gx + bw,
                                y1: py + ph,
                                action: act,
                            });
                            let fill = if hover_idx == Some(hi) { t.card_hover } else { t.input_bg };
                            cv.rrect_border(gx, py, gx + bw, py + ph, 4.0 * s, fill, t.card_border, 1.0);
                            texts.push(DrawTextCmd {
                                text: sym.into(),
                                x0: gx,
                                y0: py,
                                x1: gx + bw,
                                y1: py + ph,
                                color: t.text,
                                font_kind: 1,
                                flags: DT_CENTER.0 | DT_VCENTER.0 | DT_SINGLELINE.0 | DT_NOPREFIX.0,
                            });
                            gx += bw + 4.0 * s;
                            if sym == "-" {
                                texts.push(DrawTextCmd {
                                    text: val.clone(),
                                    x0: gx,
                                    y0: py,
                                    x1: gx + 42.0 * s,
                                    y1: py + ph,
                                    color: t.text,
                                    font_kind: 1,
                                    flags: DT_CENTER.0 | DT_VCENTER.0 | DT_SINGLELINE.0 | DT_NOPREFIX.0,
                                });
                                gx += 46.0 * s;
                            }
                        }
                        gx += 16.0 * s;
                    }
                }
                y += ch + 8.0 * s;

                draw_toggle_card(
                    cv,
                    texts,
                    &mut self.hits,
                    hover_idx,
                    &mut y,
                    "Fullscreen apps block idle detection",
                    "Do not dim while a fullscreen game or video window is focused.",
                    cfg.idle.block_fullscreen,
                    HitAction::ToggleIdleBlockFullscreen,
                );
                draw_toggle_card(
                    cv,
                    texts,
                    &mut self.hits,
                    hover_idx,
                    &mut y,
                    "Media blocks idle detection",
                    "Do not dim while audio or video playback is active in Windows.",
                    cfg.idle.block_media,
                    HitAction::ToggleIdleBlockMedia,
                );
            }

            Tab::Hotkeys => {
                push_title(
                    "Hotkeys & Shortcuts",
                    "Click a key box to record a shortcut. Use − / + or click the % to set how many points each press adjusts (default 5%).",
                    &mut y,
                    texts,
                );

                for (idx, hk) in cfg.hotkeys.iter().enumerate() {
                    let ch = 96.0 * s;
                    if y + ch > 0.0 && y < h {
                        cv.rrect_border(cx0, y, cx1, y + ch, 8.0 * s, t.card, t.card_border, 1.0);

                        // Top row: Key: [ Key combo box ] [Clear] [status] ... [Delete]
                        let r1y = y + 12.0 * s;
                        let rh = 30.0 * s;
                        let lbl_w = 56.0 * s;
                        texts.push(DrawTextCmd {
                            text: "Key:".into(),
                            x0: cx0 + 14.0 * s,
                            y0: r1y,
                            x1: cx0 + 14.0 * s + lbl_w,
                            y1: r1y + rh,
                            color: t.sub,
                            font_kind: 3,
                            flags: DT_LEFT.0 | DT_VCENTER.0 | DT_SINGLELINE.0 | DT_NOPREFIX.0,
                        });
                        let is_rec = rec_hk == Some(idx);
                        let key_lbl = if is_rec {
                            "Press shortcut... (Esc to cancel)".to_string()
                        } else if hk.vk == 0 {
                            "Click to record key...".to_string()
                        } else {
                            hk.format_combo()
                        };
                        let kx = cx0 + 14.0 * s + lbl_w;
                        let kw = 210.0 * s;
                        let hi = self.hits.len();
                        self.hits.push(HitBox {
                            x0: kx,
                            y0: r1y,
                            x1: kx + kw,
                            y1: r1y + rh,
                            action: HitAction::RecordHotkey(idx),
                        });
                        let kfill = if is_rec {
                            t.accent
                        } else if hover_idx == Some(hi) {
                            t.card_hover
                        } else {
                            t.input_bg
                        };
                        cv.rrect_border(
                            kx,
                            r1y,
                            kx + kw,
                            r1y + rh,
                            5.0 * s,
                            kfill,
                            if is_rec { t.accent } else { t.card_border },
                            1.0,
                        );
                        texts.push(DrawTextCmd {
                            text: key_lbl,
                            x0: kx + 10.0 * s,
                            y0: r1y,
                            x1: kx + kw - 6.0 * s,
                            y1: r1y + rh,
                            color: if is_rec { t.accent_text } else if hk.vk == 0 { t.sub } else { t.text },
                            font_kind: if is_rec { 1 } else { 0 },
                            flags: DT_LEFT.0 | DT_VCENTER.0 | DT_SINGLELINE.0 | DT_NOPREFIX.0,
                        });

                        // Clear button
                        let cl_x = kx + kw + 8.0 * s;
                        let cl_w = 54.0 * s;
                        let hi = self.hits.len();
                        self.hits.push(HitBox {
                            x0: cl_x,
                            y0: r1y,
                            x1: cl_x + cl_w,
                            y1: r1y + rh,
                            action: HitAction::ClearHotkey(idx),
                        });
                        let fill = if hover_idx == Some(hi) { t.card_hover } else { t.input_bg };
                        cv.rrect_border(cl_x, r1y, cl_x + cl_w, r1y + rh, 5.0 * s, fill, t.card_border, 1.0);
                        texts.push(DrawTextCmd {
                            text: "Clear".into(),
                            x0: cl_x,
                            y0: r1y,
                            x1: cl_x + cl_w,
                            y1: r1y + rh,
                            color: t.text,
                            font_kind: 3,
                            flags: DT_CENTER.0 | DT_VCENTER.0 | DT_SINGLELINE.0 | DT_NOPREFIX.0,
                        });

                        // Registration status badge
                        let ok = hk_ok.get(idx).copied().unwrap_or(true);
                        let st_txt = if hk.vk == 0 {
                            "Unassigned"
                        } else if ok {
                            "Active"
                        } else {
                            "Key in use!"
                        };
                        texts.push(DrawTextCmd {
                            text: st_txt.into(),
                            x0: cl_x + cl_w + 10.0 * s,
                            y0: r1y,
                            x1: cx1 - 84.0 * s,
                            y1: r1y + rh,
                            color: if hk.vk == 0 { t.sub } else if ok { t.success } else { t.danger },
                            font_kind: 3,
                            flags: DT_LEFT.0 | DT_VCENTER.0 | DT_SINGLELINE.0 | DT_NOPREFIX.0,
                        });

                        // Delete button
                        let del_w = 64.0 * s;
                        let del_x = cx1 - del_w - 14.0 * s;
                        let hi = self.hits.len();
                        self.hits.push(HitBox {
                            x0: del_x,
                            y0: r1y,
                            x1: del_x + del_w,
                            y1: r1y + rh,
                            action: HitAction::DeleteHotkey(idx),
                        });
                        let fill = if hover_idx == Some(hi) { t.card_hover } else { t.input_bg };
                        cv.rrect_border(del_x, r1y, del_x + del_w, r1y + rh, 5.0 * s, fill, t.card_border, 1.0);
                        texts.push(DrawTextCmd {
                            text: "Delete".into(),
                            x0: del_x,
                            y0: r1y,
                            x1: del_x + del_w,
                            y1: r1y + rh,
                            color: t.danger,
                            font_kind: 3,
                            flags: DT_CENTER.0 | DT_VCENTER.0 | DT_SINGLELINE.0 | DT_NOPREFIX.0,
                        });

                        // Bottom row: Action: [Increase]  Step: [-] [5%] [+]  [Monitor]
                        let r2y = y + 52.0 * s;
                        let r2h = 28.0 * s;
                        let mut bx = cx0 + 14.0 * s;

                        texts.push(DrawTextCmd {
                            text: "Action:".into(),
                            x0: bx,
                            y0: r2y,
                            x1: bx + lbl_w,
                            y1: r2y + r2h,
                            color: t.sub,
                            font_kind: 3,
                            flags: DT_LEFT.0 | DT_VCENTER.0 | DT_SINGLELINE.0 | DT_NOPREFIX.0,
                        });
                        bx += lbl_w;

                        // Action cycler
                        let aw = 104.0 * s;
                        let hi = self.hits.len();
                        self.hits.push(HitBox {
                            x0: bx,
                            y0: r2y,
                            x1: bx + aw,
                            y1: r2y + r2h,
                            action: HitAction::CycleHotkeyAction(idx),
                        });
                        let fill = if hover_idx == Some(hi) { t.card_hover } else { t.input_bg };
                        cv.rrect_border(bx, r2y, bx + aw, r2y + r2h, 5.0 * s, fill, t.card_border, 1.0);
                        texts.push(DrawTextCmd {
                            text: hk.action.label().into(),
                            x0: bx,
                            y0: r2y,
                            x1: bx + aw,
                            y1: r2y + r2h,
                            color: t.text,
                            font_kind: 3,
                            flags: DT_CENTER.0 | DT_VCENTER.0 | DT_SINGLELINE.0 | DT_NOPREFIX.0,
                        });
                        bx += aw + 12.0 * s;

                        if hk.action.uses_amount() {
                            let step_lbl = if hk.action == HotkeyAction::SetBrightness {
                                "Level:"
                            } else {
                                "Step:"
                            };
                            texts.push(DrawTextCmd {
                                text: step_lbl.into(),
                                x0: bx,
                                y0: r2y,
                                x1: bx + 42.0 * s,
                                y1: r2y + r2h,
                                color: t.sub,
                                font_kind: 3,
                                flags: DT_LEFT.0 | DT_VCENTER.0 | DT_SINGLELINE.0 | DT_NOPREFIX.0,
                            });
                            bx += 42.0 * s;

                            // [-] button (adjusts by 1% for fine control)
                            let sbw = 26.0 * s;
                            let hi = self.hits.len();
                            self.hits.push(HitBox {
                                x0: bx,
                                y0: r2y,
                                x1: bx + sbw,
                                y1: r2y + r2h,
                                action: HitAction::AdjustHotkeyAmount(idx, -1),
                            });
                            let fill = if hover_idx == Some(hi) { t.card_hover } else { t.input_bg };
                            cv.rrect_border(bx, r2y, bx + sbw, r2y + r2h, 4.0 * s, fill, t.card_border, 1.0);
                            texts.push(DrawTextCmd {
                                text: "-".into(),
                                x0: bx,
                                y0: r2y,
                                x1: bx + sbw,
                                y1: r2y + r2h,
                                color: t.text,
                                font_kind: 1,
                                flags: DT_CENTER.0 | DT_VCENTER.0 | DT_SINGLELINE.0 | DT_NOPREFIX.0,
                            });
                            bx += sbw + 4.0 * s;

                            // Clickable % pill (type exact step 1-50 or level 0-100)
                            let vw = 46.0 * s;
                            let hi = self.hits.len();
                            self.hits.push(HitBox {
                                x0: bx,
                                y0: r2y,
                                x1: bx + vw,
                                y1: r2y + r2h,
                                action: HitAction::EditHotkeyAmount(idx),
                            });
                            let fill = if hover_idx == Some(hi) { t.card_hover } else { t.input_bg };
                            cv.rrect_border(bx, r2y, bx + vw, r2y + r2h, 4.0 * s, fill, t.card_border, 1.0);
                            texts.push(DrawTextCmd {
                                text: format!("{}%", hk.amount),
                                x0: bx,
                                y0: r2y,
                                x1: bx + vw,
                                y1: r2y + r2h,
                                color: t.text,
                                font_kind: 1,
                                flags: DT_CENTER.0 | DT_VCENTER.0 | DT_SINGLELINE.0 | DT_NOPREFIX.0,
                            });
                            bx += vw + 4.0 * s;

                            // [+] button (adjusts by 1%)
                            let hi = self.hits.len();
                            self.hits.push(HitBox {
                                x0: bx,
                                y0: r2y,
                                x1: bx + sbw,
                                y1: r2y + r2h,
                                action: HitAction::AdjustHotkeyAmount(idx, 1),
                            });
                            let fill = if hover_idx == Some(hi) { t.card_hover } else { t.input_bg };
                            cv.rrect_border(bx, r2y, bx + sbw, r2y + r2h, 4.0 * s, fill, t.card_border, 1.0);
                            texts.push(DrawTextCmd {
                                text: "+".into(),
                                x0: bx,
                                y0: r2y,
                                x1: bx + sbw,
                                y1: r2y + r2h,
                                color: t.text,
                                font_kind: 1,
                                flags: DT_CENTER.0 | DT_VCENTER.0 | DT_SINGLELINE.0 | DT_NOPREFIX.0,
                            });
                            bx += sbw + 10.0 * s;

                            // Target monitor cycler
                            let target_name = match &hk.target_monitor {
                                None => "Displays: All".to_string(),
                                Some(k) => {
                                    let n = cfg
                                        .monitor_cfg(k)
                                        .custom_name
                                        .or_else(|| {
                                            displays
                                                .iter()
                                                .find(|d| &d.key == k)
                                                .map(|d| d.name.clone())
                                        })
                                        .unwrap_or_else(|| k.clone());
                                    format!("Display: {n}")
                                }
                            };
                            let tw = (cx1 - 14.0 * s - bx).max(115.0 * s);
                            let hi = self.hits.len();
                            self.hits.push(HitBox {
                                x0: bx,
                                y0: r2y,
                                x1: bx + tw,
                                y1: r2y + r2h,
                                action: HitAction::CycleHotkeyTarget(idx),
                            });
                            let fill = if hover_idx == Some(hi) { t.card_hover } else { t.input_bg };
                            cv.rrect_border(bx, r2y, bx + tw, r2y + r2h, 5.0 * s, fill, t.card_border, 1.0);
                            texts.push(DrawTextCmd {
                                text: target_name,
                                x0: bx + 8.0 * s,
                                y0: r2y,
                                x1: bx + tw - 8.0 * s,
                                y1: r2y + r2h,
                                color: t.text,
                                font_kind: 3,
                                flags: DT_LEFT.0 | DT_VCENTER.0 | DT_SINGLELINE.0 | DT_END_ELLIPSIS.0 | DT_NOPREFIX.0,
                            });
                        }
                    }
                    y += ch + 8.0 * s;
                }

                // "+ Add Hotkey" button
                let bw = 130.0 * s;
                let bh = 32.0 * s;
                if y + bh > 0.0 && y < h {
                    let hi = self.hits.len();
                    self.hits.push(HitBox {
                        x0: cx0,
                        y0: y,
                        x1: cx0 + bw,
                        y1: y + bh,
                        action: HitAction::AddHotkey,
                    });
                    let fill = if hover_idx == Some(hi) { t.card_hover } else { t.card };
                    cv.rrect_border(cx0, y, cx0 + bw, y + bh, 6.0 * s, fill, t.card_border, 1.0);
                    texts.push(DrawTextCmd {
                        text: "+ Add Hotkey".into(),
                        x0: cx0,
                        y0: y,
                        x1: cx0 + bw,
                        y1: y + bh,
                        color: t.text,
                        font_kind: 0,
                        flags: DT_CENTER.0 | DT_VCENTER.0 | DT_SINGLELINE.0 | DT_NOPREFIX.0,
                    });
                }
                y += bh + 12.0 * s;

                draw_toggle_card(
                    cv,
                    texts,
                    &mut self.hits,
                    hover_idx,
                    &mut y,
                    "Hotkeys break linked levels",
                    "Using a single-monitor hotkey turns off linked levels automatically.",
                    cfg.hotkeys_break_linked,
                    HitAction::ToggleHotkeysBreakLinked,
                );

                push_section("Tray icon scroll shortcut", &mut y, texts);
                draw_toggle_card(
                    cv,
                    texts,
                    &mut self.hits,
                    hover_idx,
                    &mut y,
                    "Tray icon scroll shortcut",
                    "Adjust brightness of all displays by scrolling over the system tray icon.",
                    cfg.tray_scroll_enabled,
                    HitAction::ToggleTrayScroll,
                );

                // Amount to scroll card
                let ch = 64.0 * s;
                if y + ch > 0.0 && y < h {
                    cv.rrect_border(cx0, y, cx1, y + ch, 8.0 * s, t.card, t.card_border, 1.0);
                    texts.push(DrawTextCmd {
                        text: "Brightness change per scroll notch".into(),
                        x0: cx0 + 16.0 * s,
                        y0: y + 10.0 * s,
                        x1: cx1 - 150.0 * s,
                        y1: y + 30.0 * s,
                        color: t.text,
                        font_kind: 0,
                        flags: DT_LEFT.0 | DT_VCENTER.0 | DT_SINGLELINE.0 | DT_NOPREFIX.0,
                    });
                    texts.push(DrawTextCmd {
                        text: "How many % each wheel notch changes when scrolling over the tray icon.".into(),
                        x0: cx0 + 16.0 * s,
                        y0: y + 32.0 * s,
                        x1: cx1 - 150.0 * s,
                        y1: y + ch - 8.0 * s,
                        color: t.sub,
                        font_kind: 3,
                        flags: DT_LEFT.0 | DT_SINGLELINE.0 | DT_END_ELLIPSIS.0 | DT_NOPREFIX.0,
                    });
                    let mut sx = cx1 - 122.0 * s;
                    let sy = y + 17.0 * s;
                    let sh = 30.0 * s;
                    for (sym, d) in [("-", -1), ("+", 1)] {
                        let sbw = 28.0 * s;
                        let hi = self.hits.len();
                        self.hits.push(HitBox {
                            x0: sx,
                            y0: sy,
                            x1: sx + sbw,
                            y1: sy + sh,
                            action: HitAction::AdjustTrayScrollAmount(d),
                        });
                        let fill = if hover_idx == Some(hi) { t.card_hover } else { t.input_bg };
                        cv.rrect_border(sx, sy, sx + sbw, sy + sh, 5.0 * s, fill, t.card_border, 1.0);
                        texts.push(DrawTextCmd {
                            text: sym.into(),
                            x0: sx,
                            y0: sy,
                            x1: sx + sbw,
                            y1: sy + sh,
                            color: t.text,
                            font_kind: 1,
                            flags: DT_CENTER.0 | DT_VCENTER.0 | DT_SINGLELINE.0 | DT_NOPREFIX.0,
                        });
                        sx += sbw + 4.0 * s;
                        if d < 0 {
                            texts.push(DrawTextCmd {
                                text: format!("{}%", cfg.tray_scroll_amount),
                                x0: sx,
                                y0: sy,
                                x1: sx + 44.0 * s,
                                y1: sy + sh,
                                color: t.text,
                                font_kind: 1,
                                flags: DT_CENTER.0 | DT_VCENTER.0 | DT_SINGLELINE.0 | DT_NOPREFIX.0,
                            });
                            sx += 48.0 * s;
                        }
                    }
                }
                y += ch + 8.0 * s;

                draw_toggle_card(
                    cv,
                    texts,
                    &mut self.hits,
                    hover_idx,
                    &mut y,
                    "Invert scroll",
                    "Reverse direction when scrolling over the tray icon.",
                    cfg.tray_scroll_invert,
                    HitAction::ToggleTrayScrollInvert,
                );

                push_section("Turn Off Displays action", &mut y, texts);
                let to_lbl = match cfg.turn_off_mode {
                    TurnOffMode::Software => "Software signal (default)",
                    TurnOffMode::Hardware => "Hardware DDC/CI signal",
                };
                draw_action_card(
                    cv,
                    texts,
                    &mut self.hits,
                    hover_idx,
                    &mut y,
                    "Turn Off Displays signal",
                    "Software uses Windows monitor sleep; Hardware (VCP 0xD6) may need physical power button to wake.",
                    to_lbl,
                    185.0,
                    HitAction::ToggleTurnOffMode,
                );
            }

            Tab::Experimental => {
                push_title(
                    "Experimental Features",
                    "Optional power-user features—all disabled by default so they consume zero RAM, CPU, or sockets unless turned on.",
                    &mut y,
                    texts,
                );

                // --- 1. Saved Brightness Profiles / Presets ---
                push_section("Saved Brightness Profiles & Presets", &mut y, texts);
                draw_toggle_card(
                    cv,
                    texts,
                    &mut self.hits,
                    hover_idx,
                    &mut y,
                    "Enable saved profiles",
                    "Save multi-monitor brightness & contrast presets and switch them from the tray menu or Next Profile hotkey.",
                    cfg.experimental.profiles_enabled,
                    HitAction::ToggleExpProfiles,
                );
                if cfg.experimental.profiles_enabled {
                    for (idx, prof) in cfg.experimental.profiles.iter().enumerate() {
                        let ch = 54.0 * s;
                        if y + ch > 0.0 && y < h {
                            cv.rrect_border(cx0, y, cx1, y + ch, 8.0 * s, t.card, t.card_border, 1.0);
                            let summary = if prof.per_monitor.is_empty() {
                                format!("{}  ·  All monitors {}%", prof.name, prof.brightness)
                            } else {
                                format!(
                                    "{}  ·  {} display(s) saved",
                                    prof.name,
                                    prof.per_monitor.len()
                                )
                            };
                            texts.push(DrawTextCmd {
                                text: summary,
                                x0: cx0 + 16.0 * s,
                                y0: y,
                                x1: cx1 - 220.0 * s,
                                y1: y + ch,
                                color: t.text,
                                font_kind: 0,
                                flags: DT_LEFT.0 | DT_VCENTER.0 | DT_SINGLELINE.0 | DT_END_ELLIPSIS.0 | DT_NOPREFIX.0,
                            });
                            let py = y + 12.0 * s;
                            let ph = 30.0 * s;
                            let mut bx = cx1 - (64.0 + 68.0 + 62.0 + 12.0 + 14.0) * s;
                            for (lbl, bw_d, col, act) in [
                                ("Apply", 64.0, t.accent, HitAction::ApplyProfile(idx)),
                                ("Rename", 68.0, t.text, HitAction::RenameProfile(idx)),
                                ("Delete", 62.0, t.danger, HitAction::DeleteProfile(idx)),
                            ] {
                                let bw = bw_d * s;
                                let hi = self.hits.len();
                                self.hits.push(HitBox {
                                    x0: bx,
                                    y0: py,
                                    x1: bx + bw,
                                    y1: py + ph,
                                    action: act,
                                });
                                let fill = if hover_idx == Some(hi) { t.card_hover } else { t.input_bg };
                                cv.rrect_border(bx, py, bx + bw, py + ph, 5.0 * s, fill, t.card_border, 1.0);
                                texts.push(DrawTextCmd {
                                    text: lbl.into(),
                                    x0: bx,
                                    y0: py,
                                    x1: bx + bw,
                                    y1: py + ph,
                                    color: col,
                                    font_kind: 3,
                                    flags: DT_CENTER.0 | DT_VCENTER.0 | DT_SINGLELINE.0 | DT_NOPREFIX.0,
                                });
                                bx += bw + 6.0 * s;
                            }
                        }
                        y += ch + 8.0 * s;
                    }
                    let bw = 185.0 * s;
                    let bh = 32.0 * s;
                    if y + bh > 0.0 && y < h {
                        let hi = self.hits.len();
                        self.hits.push(HitBox {
                            x0: cx0,
                            y0: y,
                            x1: cx0 + bw,
                            y1: y + bh,
                            action: HitAction::SaveCurrentAsProfile,
                        });
                        let fill = if hover_idx == Some(hi) { t.card_hover } else { t.card };
                        cv.rrect_border(cx0, y, cx0 + bw, y + bh, 6.0 * s, fill, t.card_border, 1.0);
                        texts.push(DrawTextCmd {
                            text: "+ Save Current as Profile".into(),
                            x0: cx0,
                            y0: y,
                            x1: cx0 + bw,
                            y1: y + bh,
                            color: t.text,
                            font_kind: 0,
                            flags: DT_CENTER.0 | DT_VCENTER.0 | DT_SINGLELINE.0 | DT_NOPREFIX.0,
                        });
                    }
                    y += bh + 10.0 * s;
                }

                // --- 2. Below-0% Combined Ultra-Dark Dimming ---
                push_section("Below-0% Ultra-Dark Dimming", &mut y, texts);
                draw_toggle_card(
                    cv,
                    texts,
                    &mut self.hits,
                    hover_idx,
                    &mut y,
                    "Allow dimming below hardware 0%",
                    "Go below 0% brightness using a capture-excluded dark overlay (0%–100% stays pure hardware).",
                    cfg.experimental.below_zero_dim,
                    HitAction::ToggleExpBelowZero,
                );
                if cfg.experimental.below_zero_dim {
                    let ch = 60.0 * s;
                    if y + ch > 0.0 && y < h {
                        cv.rrect_border(cx0, y, cx1, y + ch, 8.0 * s, t.card, t.card_border, 1.0);
                        texts.push(DrawTextCmd {
                            text: "Maximum extra darkness below 0%".into(),
                            x0: cx0 + 16.0 * s,
                            y0: y + 9.0 * s,
                            x1: cx1 - 160.0 * s,
                            y1: y + 28.0 * s,
                            color: t.text,
                            font_kind: 0,
                            flags: DT_LEFT.0 | DT_VCENTER.0 | DT_SINGLELINE.0 | DT_NOPREFIX.0,
                        });
                        texts.push(DrawTextCmd {
                            text: "How far below 0% you can step (capped at 80% so the screen always stays readable).".into(),
                            x0: cx0 + 16.0 * s,
                            y0: y + 30.0 * s,
                            x1: cx1 - 160.0 * s,
                            y1: y + ch - 6.0 * s,
                            color: t.sub,
                            font_kind: 3,
                            flags: DT_LEFT.0 | DT_SINGLELINE.0 | DT_END_ELLIPSIS.0 | DT_NOPREFIX.0,
                        });
                        let mut sx = cx1 - 128.0 * s;
                        let sy = y + 15.0 * s;
                        let sh = 30.0 * s;
                        for (sym, d) in [("-", -5), ("+", 5)] {
                            let sbw = 28.0 * s;
                            let hi = self.hits.len();
                            self.hits.push(HitBox {
                                x0: sx,
                                y0: sy,
                                x1: sx + sbw,
                                y1: sy + sh,
                                action: HitAction::AdjustBelowZeroMax(d),
                            });
                            let fill = if hover_idx == Some(hi) { t.card_hover } else { t.input_bg };
                            cv.rrect_border(sx, sy, sx + sbw, sy + sh, 5.0 * s, fill, t.card_border, 1.0);
                            texts.push(DrawTextCmd {
                                text: sym.into(),
                                x0: sx,
                                y0: sy,
                                x1: sx + sbw,
                                y1: sy + sh,
                                color: t.text,
                                font_kind: 1,
                                flags: DT_CENTER.0 | DT_VCENTER.0 | DT_SINGLELINE.0 | DT_NOPREFIX.0,
                            });
                            sx += sbw + 4.0 * s;
                            if d < 0 {
                                texts.push(DrawTextCmd {
                                    text: format!("-{}%", cfg.experimental.below_zero_max_dark),
                                    x0: sx,
                                    y0: sy,
                                    x1: sx + 48.0 * s,
                                    y1: sy + sh,
                                    color: t.text,
                                    font_kind: 1,
                                    flags: DT_CENTER.0 | DT_VCENTER.0 | DT_SINGLELINE.0 | DT_NOPREFIX.0,
                                });
                                sx += 52.0 * s;
                            }
                        }
                    }
                    y += ch + 8.0 * s;
                }

                // --- 3. DDC/CI Input Source Switching (VCP 0x60) ---
                push_section("Monitor Input Source Switching (VCP 0x60)", &mut y, texts);
                draw_toggle_card(
                    cv,
                    texts,
                    &mut self.hits,
                    hover_idx,
                    &mut y,
                    "Enable DDC/CI input switching",
                    "Switch HDMI / DisplayPort / USB-C inputs from the tray menu or buttons below.",
                    cfg.experimental.input_switch,
                    HitAction::ToggleExpInputSwitch,
                );
                if cfg.experimental.input_switch {
                    let ddc_mons: Vec<&DisplayInfo> =
                        displays.iter().filter(|d| d.supports_ddc_features).collect();
                    for d in ddc_mons {
                        let ch = 78.0 * s;
                        if y + ch > 0.0 && y < h {
                            cv.rrect_border(cx0, y, cx1, y + ch, 8.0 * s, t.card, t.card_border, 1.0);
                            texts.push(DrawTextCmd {
                                text: format!("{} — Switch input:", d.name),
                                x0: cx0 + 16.0 * s,
                                y0: y + 8.0 * s,
                                x1: cx1 - 16.0 * s,
                                y1: y + 28.0 * s,
                                color: t.text,
                                font_kind: 1,
                                flags: DT_LEFT.0 | DT_VCENTER.0 | DT_SINGLELINE.0 | DT_END_ELLIPSIS.0 | DT_NOPREFIX.0,
                            });
                            let by = y + 36.0 * s;
                            let bh = 30.0 * s;
                            let mut bx = cx0 + 16.0 * s;
                            let inputs: [(&str, Option<u32>, f32); 6] = [
                                ("DP 1", Some(15), 58.0),
                                ("DP 2", Some(16), 58.0),
                                ("HDMI 1", Some(17), 68.0),
                                ("HDMI 2", Some(18), 68.0),
                                ("USB-C", Some(27), 64.0),
                                ("Custom...", None, 82.0),
                            ];
                            for (lbl, code, bw_d) in inputs {
                                let bw = bw_d * s;
                                let hi = self.hits.len();
                                let act = match code {
                                    Some(v) => HitAction::SwitchInputNow(d.key.clone(), v),
                                    None => HitAction::SwitchInputCustom(d.key.clone()),
                                };
                                self.hits.push(HitBox {
                                    x0: bx,
                                    y0: by,
                                    x1: bx + bw,
                                    y1: by + bh,
                                    action: act,
                                });
                                let fill = if hover_idx == Some(hi) { t.card_hover } else { t.input_bg };
                                cv.rrect_border(bx, by, bx + bw, by + bh, 5.0 * s, fill, t.card_border, 1.0);
                                texts.push(DrawTextCmd {
                                    text: lbl.into(),
                                    x0: bx,
                                    y0: by,
                                    x1: bx + bw,
                                    y1: by + bh,
                                    color: t.text,
                                    font_kind: 3,
                                    flags: DT_CENTER.0 | DT_VCENTER.0 | DT_SINGLELINE.0 | DT_NOPREFIX.0,
                                });
                                bx += bw + 6.0 * s;
                            }
                        }
                        y += ch + 8.0 * s;
                    }
                }

                // --- 4. Windows HDR Toggle & Night Light ---
                push_section("Windows HDR & Night Light Quick Controls", &mut y, texts);
                draw_toggle_card(
                    cv,
                    texts,
                    &mut self.hits,
                    hover_idx,
                    &mut y,
                    "Enable HDR & Night Light controls",
                    "Adds 1-click Windows HDR & Night Light toggles to the tray menu and enables the Toggle HDR hotkey.",
                    cfg.experimental.hdr_night_light,
                    HitAction::ToggleExpHdrNightLight,
                );
                if cfg.experimental.hdr_night_light {
                    let any_hdr = displays.iter().any(|d| d.hdr_active);
                    let hdr_btn = if any_hdr { "HDR: On (Toggle)" } else { "HDR: Off (Toggle)" };
                    draw_action_card(
                        cv,
                        texts,
                        &mut self.hits,
                        hover_idx,
                        &mut y,
                        "Windows HDR state",
                        "Toggle Windows HDR on all HDR-capable monitors using native DisplayConfig API.",
                        hdr_btn,
                        150.0,
                        HitAction::ActionToggleHdr,
                    );
                    let nl_btn = match exp_status.night_light_on {
                        Some(true) => "Night Light: On",
                        Some(false) => "Night Light: Off",
                        None => "Toggle Night Light",
                    };
                    draw_action_card(
                        cv,
                        texts,
                        &mut self.hits,
                        hover_idx,
                        &mut y,
                        "Windows Night Light",
                        "Toggle Windows blue-light warm tint natively without opening Windows Settings.",
                        nl_btn,
                        150.0,
                        HitAction::ActionToggleNightLight,
                    );
                }

                // --- 5. Ambient Light Sensor & Laptop WMI Sync ---
                push_section("Sensors & Laptop Sync", &mut y, texts);
                draw_toggle_card(
                    cv,
                    texts,
                    &mut self.hits,
                    hover_idx,
                    &mut y,
                    "Ambient light sensor auto-brightness",
                    &exp_status.ambient_text,
                    cfg.experimental.ambient_sensor,
                    HitAction::ToggleExpAmbient,
                );
                if cfg.experimental.ambient_sensor {
                    let ch = 58.0 * s;
                    if y + ch > 0.0 && y < h {
                        cv.rrect_border(cx0, y, cx1, y + ch, 8.0 * s, t.card, t.card_border, 1.0);
                        texts.push(DrawTextCmd {
                            text: "Auto-brightness target range".into(),
                            x0: cx0 + 16.0 * s,
                            y0: y,
                            x1: cx1 - 280.0 * s,
                            y1: y + ch,
                            color: t.text,
                            font_kind: 0,
                            flags: DT_LEFT.0 | DT_VCENTER.0 | DT_SINGLELINE.0 | DT_NOPREFIX.0,
                        });
                        let py = y + 14.0 * s;
                        let ph = 30.0 * s;
                        let mut nx = cx1 - 274.0 * s;
                        for (lbl, val, dec, inc) in [
                            (
                                "Min",
                                cfg.experimental.ambient_min,
                                HitAction::AdjustAmbientMin(-5),
                                HitAction::AdjustAmbientMin(5),
                            ),
                            (
                                "Max",
                                cfg.experimental.ambient_max,
                                HitAction::AdjustAmbientMax(-5),
                                HitAction::AdjustAmbientMax(5),
                            ),
                        ] {
                            texts.push(DrawTextCmd {
                                text: lbl.into(),
                                x0: nx,
                                y0: py,
                                x1: nx + 28.0 * s,
                                y1: py + ph,
                                color: t.sub,
                                font_kind: 3,
                                flags: DT_LEFT.0 | DT_VCENTER.0 | DT_SINGLELINE.0 | DT_NOPREFIX.0,
                            });
                            nx += 30.0 * s;
                            for (sym, act) in [("-", dec), ("+", inc)] {
                                let bw = 24.0 * s;
                                let hi = self.hits.len();
                                self.hits.push(HitBox {
                                    x0: nx,
                                    y0: py,
                                    x1: nx + bw,
                                    y1: py + ph,
                                    action: act,
                                });
                                let fill = if hover_idx == Some(hi) { t.card_hover } else { t.input_bg };
                                cv.rrect_border(nx, py, nx + bw, py + ph, 4.0 * s, fill, t.card_border, 1.0);
                                texts.push(DrawTextCmd {
                                    text: sym.into(),
                                    x0: nx,
                                    y0: py,
                                    x1: nx + bw,
                                    y1: py + ph,
                                    color: t.text,
                                    font_kind: 1,
                                    flags: DT_CENTER.0 | DT_VCENTER.0 | DT_SINGLELINE.0 | DT_NOPREFIX.0,
                                });
                                nx += bw + 3.0 * s;
                                if sym == "-" {
                                    texts.push(DrawTextCmd {
                                        text: format!("{val}%"),
                                        x0: nx,
                                        y0: py,
                                        x1: nx + 38.0 * s,
                                        y1: py + ph,
                                        color: t.text,
                                        font_kind: 3,
                                        flags: DT_CENTER.0 | DT_VCENTER.0 | DT_SINGLELINE.0 | DT_NOPREFIX.0,
                                    });
                                    nx += 41.0 * s;
                                }
                            }
                            nx += 10.0 * s;
                        }
                    }
                    y += ch + 8.0 * s;
                }

                draw_toggle_card(
                    cv,
                    texts,
                    &mut self.hits,
                    hover_idx,
                    &mut y,
                    "Sync external monitors with laptop brightness keys (WMI)",
                    "Automatically mirror built-in laptop panel brightness changes onto external DDC/CI monitors.",
                    cfg.experimental.wmi_sync,
                    HitAction::ToggleExpWmiSync,
                );

                // --- 6. Command-Line Automation (CLI) ---
                push_section("Automation & Smart Home", &mut y, texts);
                draw_toggle_card(
                    cv,
                    texts,
                    &mut self.hits,
                    hover_idx,
                    &mut y,
                    "Command-line automation (CLI)",
                    "Accept PwnNits.exe --set 50 | --offset +10 | --profile Night | --input 17 | --hdr toggle.",
                    cfg.experimental.cli_enabled,
                    HitAction::ToggleExpCli,
                );

                // --- 7. Local MQTT Bridge (Home Assistant) ---
                draw_toggle_card(
                    cv,
                    texts,
                    &mut self.hits,
                    hover_idx,
                    &mut y,
                    "Local MQTT bridge (Home Assistant)",
                    &exp_status.mqtt_text,
                    cfg.experimental.mqtt_enabled,
                    HitAction::ToggleExpMqtt,
                );
                if cfg.experimental.mqtt_enabled {
                    draw_action_card(
                        cv,
                        texts,
                        &mut self.hits,
                        hover_idx,
                        &mut y,
                        "MQTT broker address",
                        "Local broker host:port (zero network sockets exist while MQTT is Off).",
                        &cfg.experimental.mqtt_broker,
                        165.0,
                        HitAction::EditMqttBroker,
                    );
                    draw_action_card(
                        cv,
                        texts,
                        &mut self.hits,
                        hover_idx,
                        &mut y,
                        "MQTT topic prefix",
                        "Listens on <prefix>/set (0-100, +10, -10, off, hdr:on/off, profile:Name) & publishes <prefix>/state.",
                        &cfg.experimental.mqtt_topic,
                        165.0,
                        HitAction::EditMqttTopic,
                    );
                    let user_lbl = if cfg.experimental.mqtt_user.is_empty() {
                        "(none)"
                    } else {
                        &cfg.experimental.mqtt_user
                    };
                    draw_action_card(
                        cv,
                        texts,
                        &mut self.hits,
                        hover_idx,
                        &mut y,
                        "MQTT username",
                        "Optional username if your local broker requires authentication.",
                        user_lbl,
                        145.0,
                        HitAction::EditMqttUser,
                    );
                    let pass_lbl = if cfg.experimental.mqtt_pass.is_empty() {
                        "(none)"
                    } else {
                        "••••••••"
                    };
                    draw_action_card(
                        cv,
                        texts,
                        &mut self.hits,
                        hover_idx,
                        &mut y,
                        "MQTT password",
                        "Optional password for your local MQTT broker.",
                        pass_lbl,
                        145.0,
                        HitAction::EditMqttPass,
                    );
                }
            }
        }

        // Update scroll bounds & draw sleek scrollbar thumb if needed
        self.last_client_w = w;
        self.last_client_h = h;
        let total_content_dip = (y / s) + self.scroll_y + 20.0;
        let view_h_dip = h / s;
        self.max_scroll = (total_content_dip - view_h_dip).max(0.0);
        if self.scroll_y > self.max_scroll {
            self.scroll_y = self.max_scroll;
            self.invalidate();
        }
        if self.max_scroll > 1.0 {
            let ratio = (view_h_dip / total_content_dip).clamp(0.08, 1.0);
            let bar_h = (h * ratio).max(28.0 * s);
            let track_h = (h - bar_h - 12.0 * s).max(1.0);
            let bar_y = (self.scroll_y / self.max_scroll) * track_h + 6.0 * s;
            self.scroll_track_h = track_h;
            self.scroll_bar_y = bar_y;
            self.scroll_bar_h = bar_h;
            let bar_col = if self.dragging_scroll { t.accent } else { t.track };
            cv.rrect(w - 10.0 * s, bar_y, w - 4.0 * s, bar_y + bar_h, 3.0 * s, bar_col);
        } else {
            self.scroll_track_h = 0.0;
            self.scroll_bar_y = 0.0;
            self.scroll_bar_h = 0.0;
        }
    }
}

impl Drop for SettingsWindow {
    fn drop(&mut self) {
        if let Some((_, a, b, c, d)) = self.fonts.take() {
            unsafe {
                let _ = DeleteObject(HGDIOBJ(a.0));
                let _ = DeleteObject(HGDIOBJ(b.0));
                let _ = DeleteObject(HGDIOBJ(c.0));
                let _ = DeleteObject(HGDIOBJ(d.0));
            }
        }
    }
}

// Forwarding messages back to the main app via custom message IDs
pub const WM_SETTINGS_PAINT: u32 = windows::Win32::UI::WindowsAndMessaging::WM_APP + 20;
pub const WM_SETTINGS_CLICK: u32 = windows::Win32::UI::WindowsAndMessaging::WM_APP + 21;
pub const WM_SETTINGS_MOVE: u32 = windows::Win32::UI::WindowsAndMessaging::WM_APP + 22;
pub const WM_SETTINGS_WHEEL: u32 = windows::Win32::UI::WindowsAndMessaging::WM_APP + 23;
pub const WM_SETTINGS_KEY: u32 = windows::Win32::UI::WindowsAndMessaging::WM_APP + 24;
pub const WM_SETTINGS_HIDE: u32 = windows::Win32::UI::WindowsAndMessaging::WM_APP + 25;
pub const WM_SETTINGS_DPI: u32 = windows::Win32::UI::WindowsAndMessaging::WM_APP + 26;
pub const WM_SETTINGS_UP: u32 = windows::Win32::UI::WindowsAndMessaging::WM_APP + 27;
pub const WM_SETTINGS_LEAVE: u32 = windows::Win32::UI::WindowsAndMessaging::WM_APP + 28;

unsafe extern "system" fn settings_wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    let owner = HWND(unsafe { GetWindowLongPtrW(hwnd, GWLP_USERDATA) } as *mut c_void);
    if owner.0.is_null() {
        return unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) };
    }
    match msg {
        WM_ERASEBKGND => LRESULT(1),
        WM_GETMINMAXINFO => {
            if lparam.0 != 0 {
                let mmi = unsafe { &mut *(lparam.0 as *mut MINMAXINFO) };
                let dpi = unsafe { GetDpiForWindow(hwnd) }.max(96);
                let s = dpi as f32 / 96.0;
                let mut min_w = (760.0 * s).round() as i32;
                let mut min_h = (500.0 * s).round() as i32;
                let hm = unsafe { MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST) };
                let mut mi = MONITORINFO {
                    cbSize: size_of::<MONITORINFO>() as u32,
                    ..Default::default()
                };
                if unsafe { GetMonitorInfoW(hm, &mut mi).as_bool() } {
                    let ww = (mi.rcWork.right - mi.rcWork.left - 32).max(480);
                    let wh = (mi.rcWork.bottom - mi.rcWork.top - 32).max(360);
                    min_w = min_w.min(ww);
                    min_h = min_h.min(wh);
                }
                mmi.ptMinTrackSize.x = min_w;
                mmi.ptMinTrackSize.y = min_h;
            }
            LRESULT(0)
        }
        WM_ENTERSIZEMOVE => {
            IN_SIZEMOVE.store(true, std::sync::atomic::Ordering::Relaxed);
            unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
        }
        WM_EXITSIZEMOVE => {
            IN_SIZEMOVE.store(false, std::sync::atomic::Ordering::Relaxed);
            unsafe {
                let _ = InvalidateRect(Some(hwnd), None, false);
                DefWindowProcW(hwnd, msg, wparam, lparam)
            }
        }
        WM_DPICHANGED => {
            let new_dpi = wparam.0 & 0xFFFF;
            unsafe {
                let _ = PostMessageW(Some(owner), WM_SETTINGS_DPI, WPARAM(new_dpi), LPARAM(0));
                if lparam.0 != 0 {
                    let rc = &*(lparam.0 as *const RECT);
                    let _ = SetWindowPos(
                        hwnd,
                        None,
                        rc.left,
                        rc.top,
                        rc.right - rc.left,
                        rc.bottom - rc.top,
                        SWP_NOZORDER | SWP_NOACTIVATE,
                    );
                }
                let _ = InvalidateRect(Some(hwnd), None, false);
            }
            LRESULT(0)
        }
        WM_PAINT => {
            unsafe { SendMessageW(owner, WM_SETTINGS_PAINT, Some(WPARAM(0)), Some(LPARAM(0))) };
            LRESULT(0)
        }
        WM_SIZE => {
            unsafe {
                let _ = InvalidateRect(Some(hwnd), None, false);
                if IN_SIZEMOVE.load(std::sync::atomic::Ordering::Relaxed) {
                    let _ = UpdateWindow(hwnd);
                }
            }
            LRESULT(0)
        }
        WM_LBUTTONDOWN => {
            unsafe {
                let _ = PostMessageW(Some(owner), WM_SETTINGS_CLICK, wparam, lparam);
            }
            LRESULT(0)
        }
        WM_LBUTTONUP | WM_CAPTURECHANGED => {
            unsafe {
                let _ = PostMessageW(Some(owner), WM_SETTINGS_UP, WPARAM(0), LPARAM(0));
            }
            LRESULT(0)
        }
        WM_MOUSEMOVE => {
            unsafe {
                let mut t = TRACKMOUSEEVENT {
                    cbSize: size_of::<TRACKMOUSEEVENT>() as u32,
                    dwFlags: TME_LEAVE,
                    hwndTrack: hwnd,
                    dwHoverTime: 0,
                };
                let _ = TrackMouseEvent(&mut t);
                let _ = PostMessageW(Some(owner), WM_SETTINGS_MOVE, wparam, lparam);
            }
            LRESULT(0)
        }
        WM_MOUSELEAVE => {
            unsafe {
                let _ = PostMessageW(Some(owner), WM_SETTINGS_LEAVE, WPARAM(0), LPARAM(0));
            }
            LRESULT(0)
        }
        WM_MOUSEWHEEL => {
            unsafe {
                let _ = PostMessageW(Some(owner), WM_SETTINGS_WHEEL, wparam, lparam);
            }
            LRESULT(0)
        }
        WM_KEYDOWN | WM_SYSKEYDOWN => {
            let handled = unsafe { SendMessageW(owner, WM_SETTINGS_KEY, Some(wparam), Some(lparam)) };
            if handled.0 != 0 {
                return LRESULT(0);
            }
            unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
        }
        WM_CLOSE => {
            unsafe {
                let _ = PostMessageW(Some(owner), WM_SETTINGS_HIDE, WPARAM(0), LPARAM(0));
            }
            LRESULT(0)
        }
        _ => unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) },
    }
}

// --- Tiny native modal text-input dialog for renaming / coordinates / clock times ---

struct InputDlgState {
    edit: HWND,
    result: Option<String>,
    done: bool,
}

fn prompt_text(parent: HWND, title: &str, label: &str, initial: &str) -> Option<String> {
    prompt_text_ex(parent, title, label, initial, false)
}

/// Same as `prompt_text`, but masks the input (ES_PASSWORD) for secrets.
fn prompt_secret(parent: HWND, title: &str, label: &str, initial: &str) -> Option<String> {
    prompt_text_ex(parent, title, label, initial, true)
}

fn prompt_text_ex(
    parent: HWND,
    title: &str,
    label: &str,
    initial: &str,
    secret: bool,
) -> Option<String> {
    unsafe {
        let hinst = HINSTANCE::from(GetModuleHandleW(None).ok()?);
        let wc = WNDCLASSEXW {
            cbSize: size_of::<WNDCLASSEXW>() as u32,
            lpfnWndProc: Some(input_dlg_proc),
            hInstance: hinst,
            hCursor: LoadCursorW(None, IDC_ARROW).unwrap_or_default(),
            hbrBackground: windows::Win32::Graphics::Gdi::HBRUSH(
                (windows::Win32::Graphics::Gdi::COLOR_BTNFACE.0 + 1) as isize as *mut c_void,
            ),
            lpszClassName: INPUT_DLG_CLASS,
            ..Default::default()
        };
        RegisterClassExW(&wc);

        let dpi = GetDpiForWindow(parent).max(96);
        let s = dpi as f32 / 96.0;
        let px = |v: f32| (v * s).round() as i32;

        let w = px(440.0);
        let h = px(164.0);
        let mut prc = RECT::default();
        let (dx, dy) = if GetWindowRect(parent, &mut prc).is_ok() {
            (
                prc.left + (prc.right - prc.left - w) / 2,
                prc.top + (prc.bottom - prc.top - h) / 2,
            )
        } else {
            let sw = GetSystemMetrics(SM_CXSCREEN);
            let sh = GetSystemMetrics(SM_CYSCREEN);
            ((sw - w) / 2, (sh - h) / 2)
        };
        let title_w = to_wide(title);
        let hwnd = CreateWindowExW(
            WINDOW_EX_STYLE(0),
            INPUT_DLG_CLASS,
            PCWSTR(title_w.as_ptr()),
            WS_OVERLAPPED | WS_CAPTION | WS_SYSMENU,
            dx,
            dy,
            w,
            h,
            Some(parent),
            None,
            Some(hinst),
            None,
        )
        .ok()?;

        let font = ui_font(px(14.0), w!("Segoe UI"), false);
        let lbl_w = to_wide(label);
        let st = CreateWindowExW(
            WINDOW_EX_STYLE(0),
            w!("STATIC"),
            PCWSTR(lbl_w.as_ptr()),
            WS_CHILD | WS_VISIBLE,
            px(16.0),
            px(14.0),
            px(395.0),
            px(24.0),
            Some(hwnd),
            None,
            Some(hinst),
            None,
        )
        .ok()?;
        SendMessageW(st, WM_SETFONT, Some(WPARAM(font.0 as usize)), Some(LPARAM(1)));

        let init_w = to_wide(initial);
        let edit = CreateWindowExW(
            WINDOW_EX_STYLE(0),
            w!("EDIT"),
            PCWSTR(init_w.as_ptr()),
            WS_CHILD
                | WS_VISIBLE
                | WS_BORDER
                | WS_TABSTOP
                | WINDOW_STYLE(ES_AUTOHSCROLL as u32)
                | WINDOW_STYLE(if secret { 0x20 } else { 0 }), // ES_PASSWORD
            px(16.0),
            px(44.0),
            px(395.0),
            px(28.0),
            Some(hwnd),
            Some(HMENU(10 as *mut c_void)),
            Some(hinst),
            None,
        )
        .ok()?;
        SendMessageW(edit, WM_SETFONT, Some(WPARAM(font.0 as usize)), Some(LPARAM(1)));

        let ok_btn = CreateWindowExW(
            WINDOW_EX_STYLE(0),
            w!("BUTTON"),
            w!("OK"),
            WS_CHILD | WS_VISIBLE | WS_TABSTOP | WINDOW_STYLE(BS_DEFPUSHBUTTON as u32),
            px(240.0),
            px(86.0),
            px(82.0),
            px(30.0),
            Some(hwnd),
            Some(HMENU(1 as *mut c_void)),
            Some(hinst),
            None,
        )
        .ok()?;
        SendMessageW(ok_btn, WM_SETFONT, Some(WPARAM(font.0 as usize)), Some(LPARAM(1)));

        let cancel_btn = CreateWindowExW(
            WINDOW_EX_STYLE(0),
            w!("BUTTON"),
            w!("Cancel"),
            WS_CHILD | WS_VISIBLE | WS_TABSTOP | WINDOW_STYLE(BS_PUSHBUTTON as u32),
            px(329.0),
            px(86.0),
            px(82.0),
            px(30.0),
            Some(hwnd),
            Some(HMENU(2 as *mut c_void)),
            Some(hinst),
            None,
        )
        .ok()?;
        SendMessageW(cancel_btn, WM_SETFONT, Some(WPARAM(font.0 as usize)), Some(LPARAM(1)));

        let mut dlg_state = InputDlgState {
            edit,
            result: None,
            done: false,
        };
        SetWindowLongPtrW(hwnd, GWLP_USERDATA, &mut dlg_state as *mut _ as isize);

        let _ = EnableWindow(parent, false);
        let _ = ShowWindow(hwnd, SW_SHOW);
        let _ = SetForegroundWindow(hwnd);
        let _ = SetFocus(Some(edit));

        let mut msg = MSG::default();
        use windows::Win32::UI::WindowsAndMessaging::{IsChild, IsWindow, PostQuitMessage};
        while !dlg_state.done {
            // Owner destroyed us (e.g. settings window closed) -> stop waiting forever
            if !IsWindow(Some(hwnd)).as_bool() {
                break;
            }
            let r = GetMessageW(&mut msg, None, 0, 0);
            if r.0 == 0 {
                // Re-post WM_QUIT so the app's main loop still exits
                PostQuitMessage(msg.wParam.0 as i32);
                break;
            }
            if r.0 == -1 {
                break;
            }
            let ours = msg.hwnd == hwnd || IsChild(hwnd, msg.hwnd).as_bool();
            if ours && msg.message == WM_KEYDOWN {
                if msg.wParam.0 as u16 == VK_RETURN.0 {
                    SendMessageW(hwnd, WM_COMMAND, Some(WPARAM(1)), Some(LPARAM(0)));
                    continue;
                } else if msg.wParam.0 as u16 == VK_ESCAPE.0 {
                    SendMessageW(hwnd, WM_COMMAND, Some(WPARAM(2)), Some(LPARAM(0)));
                    continue;
                }
            }
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }

        let _ = EnableWindow(parent, true);
        let _ = DestroyWindow(hwnd);
        let _ = DeleteObject(HGDIOBJ(font.0));
        let _ = SetForegroundWindow(parent);
        let _ = DT_WORDBREAK;
        dlg_state.result
    }
}

unsafe extern "system" fn input_dlg_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    let ptr = unsafe { GetWindowLongPtrW(hwnd, GWLP_USERDATA) } as *mut InputDlgState;
    if ptr.is_null() {
        return unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) };
    }
    let st = unsafe { &mut *ptr };
    match msg {
        WM_COMMAND => {
            let id = wparam.0 & 0xFFFF;
            if id == 1 {
                let mut buf = [0u16; 256];
                let n = unsafe { GetWindowTextW(st.edit, &mut buf) } as usize;
                st.result = Some(String::from_utf16_lossy(&buf[..n]));
                st.done = true;
            } else if id == 2 {
                st.result = None;
                st.done = true;
            }
            LRESULT(0)
        }
        WM_CLOSE => {
            st.result = None;
            st.done = true;
            LRESULT(0)
        }
        _ => unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) },
    }
}

pub fn show_info_box(parent: HWND, title: &str, body: &str) {
    let t = to_wide(title);
    let b = to_wide(body);
    unsafe {
        MessageBoxW(
            Some(parent),
            PCWSTR(b.as_ptr()),
            PCWSTR(t.as_ptr()),
            MB_OK | MB_ICONINFORMATION,
        );
    }
}
