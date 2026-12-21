//! Global hotkey registration (unlimited entries) and tray-icon mouse-wheel scroll hook.

use crate::config::HotkeyEntry;
use std::cell::Cell;
use std::mem::size_of;
use windows::core::GUID;
use windows::Win32::Foundation::{HINSTANCE, HWND, LPARAM, LRESULT, RECT, WPARAM};
use windows::Win32::System::SystemInformation::GetTickCount64;
use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetAsyncKeyState, HOT_KEY_MODIFIERS, MOD_ALT, MOD_CONTROL, MOD_SHIFT, MOD_WIN, RegisterHotKey,
    UnregisterHotKey, VK_CONTROL, VK_LCONTROL, VK_LMENU, VK_LSHIFT, VK_LWIN, VK_MENU, VK_RCONTROL,
    VK_RMENU, VK_RSHIFT, VK_RWIN, VK_SHIFT,
};
use windows::Win32::UI::Shell::{NOTIFYICONIDENTIFIER, Shell_NotifyIconGetRect};
use windows::Win32::UI::WindowsAndMessaging::{
    CallNextHookEx, HC_ACTION, HHOOK, MSLLHOOKSTRUCT, PostMessageW, SetWindowsHookExW,
    UnhookWindowsHookEx, WH_MOUSE_LL, WHEEL_DELTA, WM_MOUSEWHEEL,
};

pub const HK_BASE_ID: i32 = 100;

/// Registers all configured hotkeys. Returns a Vec<bool> indicating whether each entry succeeded.
pub fn register_all_hotkeys(hwnd: HWND, entries: &[HotkeyEntry]) -> Vec<bool> {
    unregister_all_hotkeys(hwnd, 64);
    let mut statuses = Vec::with_capacity(entries.len());
    for (i, hk) in entries.iter().enumerate() {
        if hk.vk == 0 {
            statuses.push(true);
            continue;
        }
        let ok = unsafe {
            RegisterHotKey(Some(hwnd), HK_BASE_ID + i as i32, HOT_KEY_MODIFIERS(hk.modifiers), hk.vk)
                .is_ok()
        };
        statuses.push(ok);
    }
    statuses
}

pub fn unregister_all_hotkeys(hwnd: HWND, max_count: usize) {
    unsafe {
        for i in 0..max_count {
            let _ = UnregisterHotKey(Some(hwnd), HK_BASE_ID + i as i32);
        }
    }
}

pub fn is_modifier_vk(vk: u32) -> bool {
    let v = vk as u16;
    v == VK_SHIFT.0
        || v == VK_LSHIFT.0
        || v == VK_RSHIFT.0
        || v == VK_CONTROL.0
        || v == VK_LCONTROL.0
        || v == VK_RCONTROL.0
        || v == VK_MENU.0
        || v == VK_LMENU.0
        || v == VK_RMENU.0
        || v == VK_LWIN.0
        || v == VK_RWIN.0
}

pub fn current_modifiers() -> u32 {
    let mut mods = 0u32;
    unsafe {
        if (GetAsyncKeyState(VK_CONTROL.0 as i32) as u16 & 0x8000) != 0 {
            mods |= MOD_CONTROL.0;
        }
        if (GetAsyncKeyState(VK_MENU.0 as i32) as u16 & 0x8000) != 0 {
            mods |= MOD_ALT.0;
        }
        if (GetAsyncKeyState(VK_SHIFT.0 as i32) as u16 & 0x8000) != 0 {
            mods |= MOD_SHIFT.0;
        }
        if (GetAsyncKeyState(VK_LWIN.0 as i32) as u16 & 0x8000) != 0
            || (GetAsyncKeyState(VK_RWIN.0 as i32) as u16 & 0x8000) != 0
        {
            mods |= MOD_WIN.0;
        }
    }
    mods
}

// --- Tray Icon Scroll Wheel Hook ---

struct ScrollHookCtx {
    target_hwnd: HWND,
    notify_msg: u32,
    tray_id: NOTIFYICONIDENTIFIER,
    cached_rect: RECT,
    last_query_ms: u64,
}

impl ScrollHookCtx {
    fn tray_rect(&mut self) -> RECT {
        let now = unsafe { GetTickCount64() };
        if now.saturating_sub(self.last_query_ms) > 800 {
            if let Ok(r) = unsafe { Shell_NotifyIconGetRect(&self.tray_id) } {
                self.cached_rect = r;
            }
            self.last_query_ms = now;
        }
        self.cached_rect
    }
}

thread_local! {
    static SCROLL_CTX: Cell<Option<ScrollHookCtx>> = const { Cell::new(None) };
}

pub struct TrayScrollHook {
    hook: Option<HHOOK>,
}

impl TrayScrollHook {
    pub fn new() -> Self {
        Self { hook: None }
    }

    pub fn set_enabled(
        &mut self,
        enabled: bool,
        tray_hwnd: HWND,
        tray_uid: u32,
        tray_guid: Option<GUID>,
        notify_msg: u32,
    ) {
        if enabled {
            let tray_id = NOTIFYICONIDENTIFIER {
                cbSize: size_of::<NOTIFYICONIDENTIFIER>() as u32,
                hWnd: tray_hwnd,
                uID: if tray_guid.is_some() { 0 } else { tray_uid },
                guidItem: tray_guid.unwrap_or_else(GUID::zeroed),
            };
            SCROLL_CTX.set(Some(ScrollHookCtx {
                target_hwnd: tray_hwnd,
                notify_msg,
                tray_id,
                cached_rect: RECT::default(),
                last_query_ms: 0,
            }));
            if self.hook.is_none() {
                if let Ok(h) = unsafe {
                    SetWindowsHookExW(
                        WH_MOUSE_LL,
                        Some(low_level_mouse_proc),
                        Some(HINSTANCE::default()),
                        0,
                    )
                } {
                    self.hook = Some(h);
                }
            }
        } else {
            self.disable();
        }
    }

    pub fn disable(&mut self) {
        if let Some(h) = self.hook.take() {
            unsafe {
                let _ = UnhookWindowsHookEx(h);
            }
            SCROLL_CTX.set(None);
        }
    }
}

impl Drop for TrayScrollHook {
    fn drop(&mut self) {
        self.disable();
    }
}

unsafe extern "system" fn low_level_mouse_proc(
    code: i32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    if code == HC_ACTION as i32 && wparam.0 as u32 == WM_MOUSEWHEEL {
        let ev = unsafe { *(lparam.0 as *const MSLLHOOKSTRUCT) };
        if let Some(mut ctx) = SCROLL_CTX.take() {
            let r = ctx.tray_rect();
            let inside =
                ev.pt.x >= r.left && ev.pt.x <= r.right && ev.pt.y >= r.top && ev.pt.y <= r.bottom;
            if inside && (r.right > r.left) {
                let raw_delta = (ev.mouseData >> 16) as i16 as i32;
                let notches = if raw_delta > 0 {
                    (raw_delta + WHEEL_DELTA as i32 / 2) / WHEEL_DELTA as i32
                } else {
                    (raw_delta - WHEEL_DELTA as i32 / 2) / WHEEL_DELTA as i32
                };
                if notches != 0 {
                    unsafe {
                        let _ = PostMessageW(
                            Some(ctx.target_hwnd),
                            ctx.notify_msg,
                            WPARAM(notches as isize as usize),
                            LPARAM(0),
                        );
                    }
                }
            }
            SCROLL_CTX.set(Some(ctx));
        }
    }
    unsafe { CallNextHookEx(None, code, wparam, lparam) }
}
