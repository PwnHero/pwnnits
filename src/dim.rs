//! Click-through per-monitor software dimming overlays for displays without DDC/CI or WMI.
//! Uses WDA_EXCLUDEFROMCAPTURE so screenshots and screen shares remain undimmed.

use crate::monitor::enum_hmonitors;
use std::mem::size_of;
use windows::core::{PCWSTR, w};
use windows::Win32::Foundation::{COLORREF, HINSTANCE, HWND, LPARAM, LRESULT, WPARAM};
use windows::Win32::Graphics::Gdi::{BLACK_BRUSH, GetStockObject, HBRUSH};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, HWND_TOPMOST, LWA_ALPHA, RegisterClassExW,
    SW_SHOWNOACTIVATE, SWP_NOACTIVATE, SetLayeredWindowAttributes, SetWindowDisplayAffinity,
    SetWindowPos, ShowWindow, WINDOW_DISPLAY_AFFINITY, WM_NCHITTEST, WNDCLASSEXW, WS_EX_LAYERED,
    WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_EX_TRANSPARENT, WS_POPUP,
};

const DIM_CLASS: PCWSTR = w!("PwnNits.DimOverlay");
/// Cap opacity at ~86% black at 0% brightness so the user is never locked out of a pitch-black screen.
const DIM_MAX_ALPHA: u32 = 220;

struct DimWindow {
    gdi_name: String,
    hwnd: HWND,
    value: u32,
}

pub struct DimManager {
    registered: bool,
    windows: Vec<DimWindow>,
}

impl DimManager {
    pub fn new() -> Self {
        Self {
            registered: false,
            windows: Vec::new(),
        }
    }

    fn ensure_class(&mut self) {
        if self.registered {
            return;
        }
        unsafe {
            let hinst = GetModuleHandleW(None).unwrap_or_default();
            let wc = WNDCLASSEXW {
                cbSize: size_of::<WNDCLASSEXW>() as u32,
                lpfnWndProc: Some(dim_wnd_proc),
                hInstance: HINSTANCE::from(hinst),
                hbrBackground: HBRUSH(GetStockObject(BLACK_BRUSH).0),
                lpszClassName: DIM_CLASS,
                ..Default::default()
            };
            RegisterClassExW(&wc);
            self.registered = true;
        }
    }

    pub fn value_for(&self, gdi_name: &str) -> u32 {
        self.windows
            .iter()
            .find(|d| d.gdi_name == gdi_name)
            .map_or(100, |d| d.value)
    }

    pub fn set(&mut self, gdi_name: &str, value: u32, keep_above: &[HWND]) {
        let value = value.min(100);
        let pos = self.windows.iter().position(|d| d.gdi_name == gdi_name);
        unsafe {
            if value >= 100 {
                if let Some(idx) = pos {
                    let _ = DestroyWindow(self.windows.remove(idx).hwnd);
                }
                return;
            }
            self.ensure_class();
            let idx = match pos {
                Some(i) => i,
                None => {
                    let Some((_, _, rc)) = enum_hmonitors().into_iter().find(|m| m.1 == gdi_name)
                    else {
                        return;
                    };
                    let hinst = GetModuleHandleW(None).unwrap_or_default();
                    let Ok(h) = CreateWindowExW(
                        WS_EX_LAYERED
                            | WS_EX_TRANSPARENT
                            | WS_EX_TOPMOST
                            | WS_EX_TOOLWINDOW
                            | WS_EX_NOACTIVATE,
                        DIM_CLASS,
                        w!(""),
                        WS_POPUP,
                        rc.left,
                        rc.top,
                        rc.right - rc.left,
                        rc.bottom - rc.top,
                        None,
                        None,
                        Some(HINSTANCE::from(hinst)),
                        None,
                    ) else {
                        return;
                    };
                    // Exclude dimming overlay from screen capture / screenshots (WDA_EXCLUDEFROMCAPTURE = 0x11)
                    let _ = SetWindowDisplayAffinity(h, WINDOW_DISPLAY_AFFINITY(0x11));
                    self.windows.push(DimWindow {
                        gdi_name: gdi_name.to_string(),
                        hwnd: h,
                        value: 100,
                    });
                    self.windows.len() - 1
                }
            };

            let d = &mut self.windows[idx];
            d.value = value;
            let alpha = ((100 - value) * DIM_MAX_ALPHA / 100) as u8;
            let _ = SetLayeredWindowAttributes(d.hwnd, COLORREF(0), alpha, LWA_ALPHA);
            let _ = ShowWindow(d.hwnd, SW_SHOWNOACTIVATE);

            for &top in keep_above {
                if !top.0.is_null() {
                    let _ = SetWindowPos(
                        top,
                        Some(HWND_TOPMOST),
                        0,
                        0,
                        0,
                        0,
                        windows::Win32::UI::WindowsAndMessaging::SWP_NOMOVE
                            | windows::Win32::UI::WindowsAndMessaging::SWP_NOSIZE
                            | SWP_NOACTIVATE,
                    );
                }
            }
        }
    }

    pub fn sync_geometry(&mut self) {
        let mons = enum_hmonitors();
        self.windows.retain(|d| unsafe {
            match mons.iter().find(|m| m.1 == d.gdi_name) {
                Some((_, _, rc)) => {
                    let _ = SetWindowPos(
                        d.hwnd,
                        Some(HWND_TOPMOST),
                        rc.left,
                        rc.top,
                        rc.right - rc.left,
                        rc.bottom - rc.top,
                        SWP_NOACTIVATE,
                    );
                    true
                }
                None => {
                    let _ = DestroyWindow(d.hwnd);
                    false
                }
            }
        });
    }

    pub fn destroy_all(&mut self) {
        for d in self.windows.drain(..) {
            unsafe {
                let _ = DestroyWindow(d.hwnd);
            }
        }
    }
}

unsafe extern "system" fn dim_wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    if msg == WM_NCHITTEST {
        return LRESULT(-1); // HTTRANSPARENT
    }
    unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
}
