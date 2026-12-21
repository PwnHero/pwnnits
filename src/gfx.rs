//! Pure-Rust SDF anti-aliased 2D rasterizer, Windows 11 Fluent theme loader, and icon builder.
//! Renders crisp rounded cards, toggles, sliders, and glyphs into 32-bit DIB sections with zero GPU overhead.

use crate::config::ThemeMode;
use std::f32::consts::{FRAC_PI_2, FRAC_PI_4, PI};
use std::ffi::c_void;
use std::mem::size_of;
use windows::core::{PCSTR, PCWSTR, w};
use windows::Win32::Foundation::{COLORREF, TRUE};
use windows::Win32::Graphics::Gdi::{
    BI_RGB, BITMAPINFO, BITMAPINFOHEADER, CLEARTYPE_QUALITY, CLIP_DEFAULT_PRECIS, CreateBitmap,
    CreateCompatibleDC, CreateDIBSection, CreateFontW, DEFAULT_CHARSET, DIB_RGB_COLORS, DeleteDC,
    DeleteObject, FW_NORMAL, FW_SEMIBOLD, GetTextFaceW, HFONT, HGDIOBJ, OUT_DEFAULT_PRECIS,
    SelectObject,
};
use windows::Win32::System::LibraryLoader::{GetProcAddress, LoadLibraryW};
use windows::Win32::System::Registry::{
    HKEY_CURRENT_USER, RRF_RT_REG_BINARY, RRF_RT_REG_DWORD, RegGetValueW,
};
use windows::Win32::UI::WindowsAndMessaging::{CreateIconIndirect, HICON, ICONINFO};

#[derive(Debug, Clone, Copy)]
pub struct Theme {
    pub dark: bool,
    pub bg: u32,
    pub sidebar: u32,
    pub card: u32,
    pub card_hover: u32,
    pub card_border: u32,
    pub input_bg: u32,
    pub text: u32,
    pub sub: u32,
    pub track: u32,
    pub thumb: u32,
    pub thumb_edge: u32,
    pub accent: u32,
    pub accent_text: u32,
    pub danger: u32,
    pub success: u32,
}

impl Theme {
    pub fn load(mode: ThemeMode) -> Self {
        let dark = match mode {
            ThemeMode::Dark => true,
            ThemeMode::Light => false,
            ThemeMode::System => {
                reg_dword(
                    w!("Software\\Microsoft\\Windows\\CurrentVersion\\Themes\\Personalize"),
                    w!("SystemUsesLightTheme"),
                ) == Some(0)
            }
        };

        let mut pal = [0u8; 32];
        let accent = if reg_binary(
            w!("Software\\Microsoft\\Windows\\CurrentVersion\\Explorer\\Accent"),
            w!("AccentPalette"),
            &mut pal,
        ) {
            let i = if dark { 4 } else { 16 };
            ((pal[i] as u32) << 16) | ((pal[i + 1] as u32) << 8) | (pal[i + 2] as u32)
        } else if dark {
            0x3B82F6
        } else {
            0x2563EB
        };

        if dark {
            // Harmonized with PwnHero dark design system (crisp obsidian + high-contrast surfaces)
            Self {
                dark: true,
                bg: 0x111111,
                sidebar: 0x0A0A0A,
                card: 0x181818,
                card_hover: 0x222222,
                card_border: 0x262626,
                input_bg: 0x141414,
                text: 0xFAFAFA,
                sub: 0xA1A1A1,
                track: 0x525252,
                thumb: 0x2A2A2A,
                thumb_edge: 0x454545,
                accent,
                accent_text: 0x0A0A0A,
                danger: 0xEF4444,
                success: 0x22C55E,
            }
        } else {
            // Harmonized with PwnHero light design system
            Self {
                dark: false,
                bg: 0xFAFAFA,
                sidebar: 0xF0F0F0,
                card: 0xFFFFFF,
                card_hover: 0xF5F5F5,
                card_border: 0xDDDDDD,
                input_bg: 0xF8F8F8,
                text: 0x1A1A1A,
                sub: 0x4A4A4A,
                track: 0xA3A3A3,
                thumb: 0xFFFFFF,
                thumb_edge: 0xCCCCCC,
                accent,
                accent_text: 0xFFFFFF,
                danger: 0xDC2626,
                success: 0x15803D,
            }
        }
    }
}

pub fn colorref(rgb: u32) -> COLORREF {
    COLORREF(((rgb & 0xFF) << 16) | (rgb & 0xFF00) | ((rgb >> 16) & 0xFF))
}

pub struct Canvas<'a> {
    pub w: i32,
    pub h: i32,
    pub px: &'a mut [u32],
}

#[inline]
fn cov(d: f32) -> f32 {
    (0.5 - d).clamp(0.0, 1.0)
}

impl Canvas<'_> {
    pub fn clear(&mut self, c: u32) {
        self.px.fill(c);
    }

    #[inline]
    fn blend(&mut self, i: usize, c: u32, a: f32) {
        if a <= 0.0 {
            return;
        }
        if a >= 1.0 {
            self.px[i] = c;
            return;
        }
        let a = (a * 256.0) as u32;
        let d = self.px[i];
        let mix = |s: u32| ((((c >> s) & 255) * a + ((d >> s) & 255) * (256 - a)) >> 8) << s;
        self.px[i] = mix(16) | mix(8) | mix(0);
    }

    fn shade(&mut self, cx: f32, cy: f32, hx: f32, hy: f32, c: u32, sd: impl Fn(f32, f32) -> f32) {
        let x0 = ((cx - hx - 1.5).floor() as i32).max(0);
        let x1 = ((cx + hx + 1.5).ceil() as i32).min(self.w);
        let y0 = ((cy - hy - 1.5).floor() as i32).max(0);
        let y1 = ((cy + hy + 1.5).ceil() as i32).min(self.h);
        for y in y0..y1 {
            let row = (y * self.w) as usize;
            let py = y as f32 + 0.5 - cy;
            for x in x0..x1 {
                let a = cov(sd(x as f32 + 0.5 - cx, py));
                if a > 0.0 {
                    self.blend(row + x as usize, c, a);
                }
            }
        }
    }

    pub fn rect(&mut self, x0: i32, y0: i32, x1: i32, y1: i32, c: u32) {
        let x0 = x0.max(0).min(self.w);
        let x1 = x1.max(0).min(self.w);
        let y0 = y0.max(0).min(self.h);
        let y1 = y1.max(0).min(self.h);
        for y in y0..y1 {
            let row = (y * self.w) as usize;
            self.px[row + x0 as usize..row + x1 as usize].fill(c);
        }
    }

    pub fn rrect(&mut self, x0: f32, y0: f32, x1: f32, y1: f32, r: f32, c: u32) {
        let (hx, hy) = ((x1 - x0) * 0.5, (y1 - y0) * 0.5);
        if hx <= 0.0 || hy <= 0.0 {
            return;
        }
        let r = r.min(hx).min(hy);
        self.shade(x0 + hx, y0 + hy, hx, hy, c, |x, y| sd_rbox(x, y, hx, hy, r));
    }

    pub fn rrect_border(
        &mut self,
        x0: f32,
        y0: f32,
        x1: f32,
        y1: f32,
        r: f32,
        fill: u32,
        border: u32,
        thickness: f32,
    ) {
        self.rrect(x0, y0, x1, y1, r, border);
        self.rrect(
            x0 + thickness,
            y0 + thickness,
            x1 - thickness,
            y1 - thickness,
            (r - thickness).max(0.0),
            fill,
        );
    }

    pub fn circle(&mut self, cx: f32, cy: f32, r: f32, c: u32) {
        self.shade(cx, cy, r, r, c, |x, y| x.hypot(y) - r);
    }

    pub fn ring(&mut self, cx: f32, cy: f32, r: f32, half_thick: f32, c: u32) {
        self.shade(cx, cy, r + half_thick, r + half_thick, c, |x, y| {
            (x.hypot(y) - r).abs() - half_thick
        });
    }

    pub fn segment(&mut self, ax: f32, ay: f32, bx: f32, by: f32, r: f32, c: u32) {
        let cx = (ax + bx) * 0.5;
        let cy = (ay + by) * 0.5;
        let hx = (ax - bx).abs() * 0.5 + r;
        let hy = (ay - by).abs() * 0.5 + r;
        self.shade(cx, cy, hx, hy, c, |x, y| {
            sd_segment(x, y, ax - cx, ay - cy, bx - cx, by - cy, r)
        });
    }

    /// Fluent Windows 11 toggle switch
    pub fn toggle(&mut self, x: f32, y: f32, w: f32, h: f32, on: bool, t: &Theme) {
        let r = h * 0.5;
        if on {
            self.rrect(x, y, x + w, y + h, r, t.accent);
            self.circle(x + w - r, y + r, r - 3.5, t.accent_text);
        } else {
            self.rrect_border(x, y, x + w, y + h, r, t.card, t.track, 1.5);
            self.circle(x + r, y + r, r - 4.0, t.sub);
        }
    }

    /// Fluent Windows 11 horizontal slider
    pub fn slider(
        &mut self,
        x0: f32,
        x1: f32,
        cy: f32,
        scale: f32,
        pct: f32,
        hovered: bool,
        dragging: bool,
        t: &Theme,
    ) {
        let v = pct.clamp(0.0, 1.0);
        let tx = x0 + (x1 - x0) * v;
        let (ty0, ty1) = (cy - 2.0 * scale, cy + 2.0 * scale);
        self.rrect(x0, ty0, x1, ty1, 2.0 * scale, t.track);
        if tx > x0 + 1.0 {
            self.rrect(x0, ty0, tx, ty1, 2.0 * scale, t.accent);
        }
        self.circle(tx, cy, 9.5 * scale, t.thumb_edge);
        self.circle(tx, cy, 8.5 * scale, t.thumb);
        let inner = if dragging {
            4.5
        } else if hovered {
            6.5
        } else {
            5.5
        };
        self.circle(tx, cy, inner * scale, t.accent);
    }

    pub fn sun(&mut self, cx: f32, cy: f32, size: f32, rays: f32, style: u8, c: u32) {
        let h = size * 0.5;
        self.shade(cx, cy, h, h, c, |x, y| sun_sd(x, y, size, rays, style));
    }

    /// Signature PwnNits squircle emblem with PwnHero obsidian & amber-gold split-eclipse mark
    pub fn brand_badge(&mut self, x: f32, y: f32, size: f32, _t: &Theme) {
        let r = size * 0.24;
        self.rrect_border(x, y, x + size, y + size, r, 0x0D0E12, 0x2E323D, 1.2);
        let cx = x + size * 0.5;
        let cy = y + size * 0.5;
        self.sun(cx, cy, size * 0.78, 1.0, 0, 0xF59E0B);
    }

    /// Small power icon (circle with top notch + vertical stem)
    pub fn power_icon(&mut self, cx: f32, cy: f32, r: f32, c: u32) {
        let thick = (r * 0.16).max(1.0);
        self.shade(cx, cy, r + thick, r + thick, c, |x, y| {
            let ang = y.atan2(x); // -PI..PI, top is -PI/2
            let d_ring = if (ang + FRAC_PI_2).abs() < 0.55 {
                100.0
            } else {
                (x.hypot(y) - r * 0.72).abs() - thick
            };
            let d_stem = sd_segment(x, y, 0.0, -r * 0.95, 0.0, -r * 0.15, thick);
            d_ring.min(d_stem)
        });
    }

    /// Small gear icon
    pub fn gear_icon(&mut self, cx: f32, cy: f32, r: f32, c: u32) {
        let thick = (r * 0.16).max(1.0);
        self.ring(cx, cy, r * 0.45, thick, c);
        for k in 0..8 {
            let (sn, cs) = (k as f32 * FRAC_PI_4).sin_cos();
            self.segment(
                cx + cs * r * 0.62,
                cy + sn * r * 0.62,
                cx + cs * r * 0.88,
                cy + sn * r * 0.88,
                thick * 0.95,
                c,
            );
        }
    }

    /// Small chain/link icon
    pub fn link_icon(&mut self, cx: f32, cy: f32, r: f32, c: u32) {
        let thick = (r * 0.15).max(1.0);
        self.ring(cx - r * 0.28, cy, r * 0.34, thick, c);
        self.ring(cx + r * 0.28, cy, r * 0.34, thick, c);
    }

    /// Small refresh arrow ring icon
    pub fn refresh_icon(&mut self, cx: f32, cy: f32, r: f32, c: u32) {
        let thick = (r * 0.15).max(1.0);
        self.shade(cx, cy, r + thick, r + thick, c, |x, y| {
            let ang = y.atan2(x);
            if ang > -0.6 && ang < 0.3 {
                100.0
            } else {
                (x.hypot(y) - r * 0.65).abs() - thick
            }
        });
        // Arrow head
        self.segment(
            cx + r * 0.32,
            cy - r * 0.62,
            cx + r * 0.68,
            cy - r * 0.32,
            thick,
            c,
        );
        self.segment(
            cx + r * 0.68,
            cy - r * 0.32,
            cx + r * 0.72,
            cy - r * 0.75,
            thick,
            c,
        );
    }
}

fn sd_rbox(x: f32, y: f32, hx: f32, hy: f32, r: f32) -> f32 {
    let qx = x.abs() - hx + r;
    let qy = y.abs() - hy + r;
    qx.max(0.0).hypot(qy.max(0.0)) + qx.max(qy).min(0.0) - r
}

fn sd_segment(x: f32, y: f32, ax: f32, ay: f32, bx: f32, by: f32, r: f32) -> f32 {
    let (px, py, dx, dy) = (x - ax, y - ay, bx - ax, by - ay);
    let denom = (dx * dx + dy * dy).max(1e-6);
    let t = ((px * dx + py * dy) / denom).clamp(0.0, 1.0);
    (px - dx * t).hypot(py - dy * t) - r
}

/// Three crisp, high-DPI brightness tray icon styles:
/// 0 = Split Eclipse (half-lit brightness dial + 8 rays),
/// 1 = Halo Sun (hollow ring + 8 capsule rays, default),
/// 2 = Solar Disc (solid sun core + 8 rays)
fn sun_sd(x: f32, y: f32, size: f32, rays: f32, style: u8) -> f32 {
    let s = size * 0.5;
    // Slightly firmer stroke at 16px-20px so taskbar tray icons stay razor-sharp
    let stroke = (s * 0.115).max(0.75);
    let r0 = s * 0.61;
    let r1 = r0 + s * (0.08 + 0.23 * rays.clamp(0.0, 1.0));
    match style {
        0 => {
            // Signature Split-Eclipse brightness dial + 8 crisp ticks
            let rad = x.hypot(y);
            let ring_r = s * 0.36;
            let d_ring = (rad - ring_r).abs() - stroke * 0.92;
            let d_half = (rad - ring_r).max(x + 0.05);
            let mut d = d_ring.min(d_half);
            for k in 0..8 {
                let (sn, cs) = (k as f32 * FRAC_PI_4).sin_cos();
                d = d.min(sd_segment(
                    x,
                    y,
                    cs * r0,
                    sn * r0,
                    cs * r1,
                    sn * r1,
                    stroke * 0.85,
                ));
            }
            d
        }
        2 => {
            // Solid solar disc + 8 crisp rays
            let mut d = x.hypot(y) - s * 0.37;
            for k in 0..8 {
                let (sn, cs) = (k as f32 * FRAC_PI_4).sin_cos();
                d = d.min(sd_segment(
                    x,
                    y,
                    cs * r0,
                    sn * r0,
                    cs * r1,
                    sn * r1,
                    stroke * 0.90,
                ));
            }
            d
        }
        _ => {
            // Default style 1: Crisp Halo Sun (hollow ring + 8 capsule rays)
            let mut d = (x.hypot(y) - s * 0.36).abs() - stroke * 0.92;
            for k in 0..8 {
                let (sn, cs) = (k as f32 * FRAC_PI_4).sin_cos();
                d = d.min(sd_segment(
                    x,
                    y,
                    cs * r0,
                    sn * r0,
                    cs * r1,
                    sn * r1,
                    stroke * 0.88,
                ));
            }
            let _ = PI;
            d
        }
    }
}

pub fn make_tray_icon(size: i32, rgb: u32, style: u8) -> HICON {
    unsafe {
        let bmi = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: size,
                biHeight: -size,
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB.0,
                ..Default::default()
            },
            ..Default::default()
        };
        let mut bits = std::ptr::null_mut();
        let Ok(color) = CreateDIBSection(None, &bmi, DIB_RGB_COLORS, &mut bits, None, 0) else {
            return HICON::default();
        };
        let c = size as f32 * 0.5;
        let pixels: Vec<u32> = (0..size * size)
            .map(|i| {
                let (x, y) = ((i % size) as f32 + 0.5 - c, (i / size) as f32 + 0.5 - c);
                let a = cov(sun_sd(x, y, size as f32, 1.0, style));
                (((a * 255.0 + 0.5) as u32) << 24) | rgb
            })
            .collect();
        std::ptr::copy_nonoverlapping(pixels.as_ptr(), bits as *mut u32, pixels.len());
        let mask = CreateBitmap(size, size, 1, 1, None);
        let info = ICONINFO {
            fIcon: TRUE,
            xHotspot: 0,
            yHotspot: 0,
            hbmMask: mask,
            hbmColor: color,
        };
        let icon = CreateIconIndirect(&info).unwrap_or_default();
        let _ = DeleteObject(HGDIOBJ(color.0));
        let _ = DeleteObject(HGDIOBJ(mask.0));
        icon
    }
}

pub fn ui_font(px: i32, face: PCWSTR, bold: bool) -> HFONT {
    unsafe {
        CreateFontW(
            -px,
            0,
            0,
            0,
            if bold {
                FW_SEMIBOLD.0 as i32
            } else {
                FW_NORMAL.0 as i32
            },
            0,
            0,
            0,
            DEFAULT_CHARSET,
            OUT_DEFAULT_PRECIS,
            CLIP_DEFAULT_PRECIS,
            CLEARTYPE_QUALITY,
            0,
            face,
        )
    }
}

pub fn pick_font_face() -> PCWSTR {
    let want = w!("Segoe UI Variable Text");
    unsafe {
        let font = ui_font(12, want, false);
        let dc = CreateCompatibleDC(None);
        let old = SelectObject(dc, HGDIOBJ(font.0));
        let mut buf = [0u16; 64];
        let n = (GetTextFaceW(dc, Some(&mut buf)) as usize).min(buf.len());
        SelectObject(dc, old);
        let _ = DeleteDC(dc);
        let _ = DeleteObject(HGDIOBJ(font.0));
        let got = String::from_utf16_lossy(&buf[..n]);
        if got.trim_end_matches('\0') == "Segoe UI Variable Text" {
            want
        } else {
            w!("Segoe UI")
        }
    }
}

/// Applies Windows 11 dark/light theme to native popup context menus via uxtheme.dll ordinals 135/136.
pub fn set_menu_dark_mode(dark: bool) {
    unsafe {
        let Ok(ux) = LoadLibraryW(w!("uxtheme.dll")) else {
            return;
        };
        if let Some(f) = GetProcAddress(ux, PCSTR(135 as *const u8)) {
            let set_mode: extern "system" fn(i32) -> i32 = std::mem::transmute(f);
            set_mode(if dark { 2 } else { 3 });
        }
        if let Some(f) = GetProcAddress(ux, PCSTR(136 as *const u8)) {
            let flush: extern "system" fn() = std::mem::transmute(f);
            flush();
        }
    }
}

fn reg_dword(sub: PCWSTR, name: PCWSTR) -> Option<u32> {
    let mut v = 0u32;
    let mut n = 4u32;
    unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            sub,
            name,
            RRF_RT_REG_DWORD,
            None,
            Some(&mut v as *mut _ as *mut c_void),
            Some(&mut n),
        )
        .ok()
        .ok()?;
    }
    Some(v)
}

fn reg_binary(sub: PCWSTR, name: PCWSTR, buf: &mut [u8]) -> bool {
    let mut n = buf.len() as u32;
    unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            sub,
            name,
            RRF_RT_REG_BINARY,
            None,
            Some(buf.as_mut_ptr() as *mut c_void),
            Some(&mut n),
        )
        .is_ok()
            && n as usize == buf.len()
    }
}
