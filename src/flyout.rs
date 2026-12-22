//! Windows 11 Fluent tray flyout and non-focus-stealing OSD popup.
//! Supports per-monitor brightness, optional DDC/CI contrast & volume sub-sliders,
//! linked levels, turn off displays, refresh, and opening Settings.

use crate::config::AppConfig;
use crate::gfx::{Canvas, Theme, colorref, ui_font};
use crate::monitor::{CommMethod, DisplayInfo, VCP_CONTRAST, VCP_VOLUME};
use std::mem::size_of;
use windows::core::PCWSTR;
use windows::Win32::Foundation::{HWND, RECT};
use windows::Win32::Graphics::Gdi::{
    BI_RGB, BITMAPINFO, BITMAPINFOHEADER, BitBlt, CreateCompatibleDC, CreateDIBSection,
    DIB_RGB_COLORS, DT_CENTER, DT_END_ELLIPSIS, DT_LEFT, DT_NOPREFIX, DT_RIGHT, DT_SINGLELINE,
    DT_VCENTER, DeleteDC, DeleteObject, DrawTextW, HFONT, HGDIOBJ, SelectObject, SetBkMode,
    SetTextColor, SRCCOPY, TRANSPARENT,
};

pub const FLYOUT_WIDTH: f32 = 384.0;
const PAD_X: f32 = 18.0;
const PAD_TOP: f32 = 14.0;
const ROW_H: f32 = 58.0;
const SUB_ROW_H: f32 = 34.0;
const FOOTER_H: f32 = 44.0;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SliderKind {
    Brightness,
    Contrast,
    Volume,
}

#[derive(Debug, Clone)]
pub struct FlyoutSlider {
    pub monitor_key: String,
    pub title: String,
    pub badge: String,
    pub kind: SliderKind,
    /// Visual slider value: 0..=100 normally, or -max_dark..=100 when Experimental Below-0% dimming is enabled
    pub value: i32,
    pub min_val: i32,
    pub top_dip: f32,
    pub height_dip: f32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FooterBtn {
    Link,
    PowerOff,
    Refresh,
    Settings,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FlyoutHit {
    Slider(usize),
    Footer(FooterBtn),
}

pub struct FlyoutView {
    pub sliders: Vec<FlyoutSlider>,
    pub loaded: bool,
    pub osd_mode: bool,
    pub dpi: u32,
    pub hover: Option<FlyoutHit>,
    pub pressed_footer: Option<FooterBtn>,
    pub drag: Option<usize>,
    pub focus: usize,
    fonts: Option<(u32, HFONT, HFONT, HFONT)>,
}

impl FlyoutView {
    pub fn new() -> Self {
        Self {
            sliders: Vec::new(),
            loaded: false,
            osd_mode: false,
            dpi: 96,
            hover: None,
            pressed_footer: None,
            drag: None,
            focus: 0,
            fonts: None,
        }
    }

    pub fn scale(&self) -> f32 {
        self.dpi as f32 / 96.0
    }

    pub fn px(&self, v: f32) -> i32 {
        (v * self.scale()).round() as i32
    }

    /// Rebuilds visible slider rows from detected displays and user configuration.
    pub fn rebuild(
        &mut self,
        displays: &[DisplayInfo],
        cfg: &AppConfig,
        extra_dim: &std::collections::HashMap<String, u32>,
    ) {
        let mut ordered: Vec<&DisplayInfo> = displays
            .iter()
            .filter(|d| {
                let mc = cfg.monitor_cfg(&d.key);
                if mc.hidden {
                    return false;
                }
                if cfg.hide_inactive_internal && d.is_internal && d.method == CommMethod::None {
                    return false;
                }
                d.method != CommMethod::None
            })
            .collect();

        ordered.sort_by_key(|d| cfg.monitor_cfg(&d.key).order);

        let mut rows = Vec::new();
        let mut y = PAD_TOP;
        for d in ordered {
            let mc = cfg.monitor_cfg(&d.key);
            let title = mc
                .custom_name
                .clone()
                .filter(|s| !s.trim().is_empty())
                .unwrap_or_else(|| d.name.clone());
            let allow_below_zero = cfg.experimental.below_zero_dim
                && d.method != CommMethod::Software
                && d.method != CommMethod::None;
            let min_val = if allow_below_zero {
                -(cfg.experimental.below_zero_max_dark.clamp(10, 80) as i32)
            } else {
                0
            };
            let extra = if allow_below_zero {
                extra_dim.get(&d.key).copied().unwrap_or(0) as i32
            } else {
                0
            };
            let disp_val = if extra > 0 { -extra } else { d.brightness as i32 };
            let badge = if extra > 0 {
                "Ultra-Dark".to_string()
            } else if d.method == CommMethod::Software {
                "Software".to_string()
            } else {
                d.method.label().to_string()
            };
            rows.push(FlyoutSlider {
                monitor_key: d.key.clone(),
                title,
                badge,
                kind: SliderKind::Brightness,
                value: disp_val,
                min_val,
                top_dip: y,
                height_dip: ROW_H,
            });
            y += ROW_H;

            if !self.osd_mode && d.supports_ddc_features {
                if mc.show_contrast {
                    rows.push(FlyoutSlider {
                        monitor_key: d.key.clone(),
                        title: "Contrast".into(),
                        badge: String::new(),
                        kind: SliderKind::Contrast,
                        value: d.contrast.unwrap_or(50) as i32,
                        min_val: 0,
                        top_dip: y,
                        height_dip: SUB_ROW_H,
                    });
                    y += SUB_ROW_H;
                }
                if mc.show_volume {
                    rows.push(FlyoutSlider {
                        monitor_key: d.key.clone(),
                        title: "Volume".into(),
                        badge: String::new(),
                        kind: SliderKind::Volume,
                        value: d.volume.unwrap_or(50) as i32,
                        min_val: 0,
                        top_dip: y,
                        height_dip: SUB_ROW_H,
                    });
                    y += SUB_ROW_H;
                }
            }
        }
        self.sliders = rows;
        if self.focus >= self.sliders.len() {
            self.focus = self.sliders.len().saturating_sub(1);
        }
    }

    pub fn size(&self) -> (i32, i32) {
        let content_h = if self.sliders.is_empty() {
            PAD_TOP + ROW_H + 8.0
        } else {
            let last = self.sliders.last().unwrap();
            last.top_dip + last.height_dip + 8.0
        };
        let total_h = if self.osd_mode {
            content_h
        } else {
            content_h + FOOTER_H
        };
        (self.px(FLYOUT_WIDTH), self.px(total_h))
    }

    pub fn slider_track_x(&self) -> (f32, f32) {
        let s = self.scale();
        ((PAD_X + 36.0) * s, (FLYOUT_WIDTH - PAD_X - 44.0) * s)
    }

    pub fn slider_cy(&self, idx: usize) -> f32 {
        let r = &self.sliders[idx];
        let s = self.scale();
        match r.kind {
            SliderKind::Brightness => (r.top_dip + 36.0) * s,
            SliderKind::Contrast | SliderKind::Volume => (r.top_dip + 17.0) * s,
        }
    }

    pub fn brightness_count(&self) -> usize {
        self.sliders
            .iter()
            .filter(|r| r.kind == SliderKind::Brightness)
            .count()
    }

    pub fn hover_hint(&self, cfg: &AppConfig) -> Option<&'static str> {
        match self.hover {
            Some(FlyoutHit::Footer(FooterBtn::Link)) => Some(if cfg.linked_levels {
                "Unlink monitor sliders"
            } else {
                "Sync all monitors"
            }),
            Some(FlyoutHit::Footer(FooterBtn::PowerOff)) => Some("Turn off displays"),
            Some(FlyoutHit::Footer(FooterBtn::Refresh)) => Some("Refresh displays"),
            Some(FlyoutHit::Footer(FooterBtn::Settings)) => Some("Open Settings"),
            _ => None,
        }
    }

    fn footer_rects(&self) -> Vec<(FooterBtn, f32, f32, f32, f32)> {
        let (_, total_h) = self.size();
        let s = self.scale();
        let fy = total_h as f32 - FOOTER_H * s + 6.0 * s;
        let fh = 32.0 * s;
        let bw = 34.0 * s;
        let gap = 6.0 * s;
        let right = (FLYOUT_WIDTH - PAD_X) * s;
        let mut out = Vec::with_capacity(4);
        if self.brightness_count() >= 2 {
            out.push((FooterBtn::Link, PAD_X * s, fy, PAD_X * s + 74.0 * s, fy + fh));
        }
        out.push((
            FooterBtn::PowerOff,
            right - bw * 3.0 - gap * 2.0,
            fy,
            right - bw * 2.0 - gap * 2.0,
            fy + fh,
        ));
        out.push((
            FooterBtn::Refresh,
            right - bw * 2.0 - gap,
            fy,
            right - bw - gap,
            fy + fh,
        ));
        out.push((FooterBtn::Settings, right - bw, fy, right, fy + fh));
        out
    }

    pub fn hit(&self, x: f32, y: f32) -> Option<FlyoutHit> {
        let s = self.scale();
        let (x0, x1) = self.slider_track_x();
        for (i, r) in self.sliders.iter().enumerate() {
            let top = r.top_dip * s;
            let bot = (r.top_dip + r.height_dip) * s;
            if y >= top && y <= bot && x >= x0 - 14.0 * s && x <= x1 + 14.0 * s {
                return Some(FlyoutHit::Slider(i));
            }
        }
        if !self.osd_mode {
            for (btn, bx0, by0, bx1, by1) in self.footer_rects() {
                if x >= bx0 && x <= bx1 && y >= by0 && y <= by1 {
                    return Some(FlyoutHit::Footer(btn));
                }
            }
        }
        None
    }

    pub fn slider_at_y(&self, y: f32) -> Option<usize> {
        let s = self.scale();
        self.sliders.iter().position(|r| {
            let top = r.top_dip * s;
            let bot = (r.top_dip + r.height_dip) * s;
            y >= top && y <= bot
        })
    }

    pub fn value_from_x(&self, idx: usize, x: f32) -> i32 {
        let (x0, x1) = self.slider_track_x();
        let t = ((x - x0) / (x1 - x0)).clamp(0.0, 1.0);
        let min_v = self.sliders.get(idx).map(|r| r.min_val).unwrap_or(0);
        let span = (100 - min_v).max(1) as f32;
        (min_v as f32 + t * span).round() as i32
    }

    fn ensure_fonts(&mut self, face: PCWSTR) -> (HFONT, HFONT, HFONT) {
        if let Some((dpi, small, med, badge)) = self.fonts {
            if dpi == self.dpi {
                return (small, med, badge);
            }
            unsafe {
                let _ = DeleteObject(HGDIOBJ(small.0));
                let _ = DeleteObject(HGDIOBJ(med.0));
                let _ = DeleteObject(HGDIOBJ(badge.0));
            }
        }
        let s = self.scale();
        let small = ui_font((12.5 * s).round() as i32, face, false);
        let med = ui_font((14.5 * s).round() as i32, face, true);
        let badge = ui_font((10.5 * s).round() as i32, face, false);
        self.fonts = Some((self.dpi, small, med, badge));
        (small, med, badge)
    }

    pub fn paint(&mut self, hwnd: HWND, theme: &Theme, cfg: &AppConfig, face: PCWSTR) {
        let (f_small, f_med, f_badge) = self.ensure_fonts(face);
        unsafe {
            let mut ps = windows::Win32::Graphics::Gdi::PAINTSTRUCT::default();
            let hdc = windows::Win32::Graphics::Gdi::BeginPaint(hwnd, &mut ps);
            let mut rc = RECT::default();
            let _ = windows::Win32::UI::WindowsAndMessaging::GetClientRect(hwnd, &mut rc);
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
                    self.draw_shapes(&mut cv, theme, cfg);
                    self.draw_text(mdc, w, h, theme, cfg, f_small, f_med, f_badge);
                    let _ = BitBlt(hdc, 0, 0, w, h, Some(mdc), 0, 0, SRCCOPY);
                    SelectObject(mdc, old);
                    let _ = DeleteObject(HGDIOBJ(bmp.0));
                }
                let _ = DeleteDC(mdc);
            }
            let _ = windows::Win32::Graphics::Gdi::EndPaint(hwnd, &ps);
        }
    }

    fn draw_shapes(&self, cv: &mut Canvas, t: &Theme, cfg: &AppConfig) {
        let s = self.scale();
        cv.clear(t.bg);
        // Subtle top accent hairline and crisp 1px outer frame for distinct visual polish
        cv.rect(0, 0, cv.w, (2.0 * s).round().max(2.0) as i32, t.accent);
        cv.rect(0, 0, 1, cv.h, t.card_border);
        cv.rect(cv.w - 1, 0, cv.w, cv.h, t.card_border);
        cv.rect(0, cv.h - 1, cv.w, cv.h, t.card_border);
        let (x0, x1) = self.slider_track_x();

        for (i, r) in self.sliders.iter().enumerate() {
            let cy = self.slider_cy(i);
            let span = (100 - r.min_val).max(1) as f32;
            let pct = ((r.value - r.min_val) as f32 / span).clamp(0.0, 1.0);
            let hovered = self.hover == Some(FlyoutHit::Slider(i));
            let dragging = self.drag == Some(i);

            match r.kind {
                SliderKind::Brightness => {
                    cv.sun((PAD_X + 12.0) * s, cy, 20.0 * s, pct, cfg.tray_icon_style, t.text);
                }
                SliderKind::Contrast => {
                    cv.ring((PAD_X + 12.0) * s, cy, 6.5 * s, 1.3 * s, t.sub);
                }
                SliderKind::Volume => {
                    cv.circle((PAD_X + 12.0) * s, cy, 4.5 * s, t.sub);
                }
            }
            cv.slider(x0, x1, cy, s, pct, hovered, dragging, t);
        }

        if !self.osd_mode {
            let sep_y = (cv.h as f32 - FOOTER_H * s) as i32;
            cv.rect(0, sep_y, cv.w, sep_y + 1, t.card_border);

            for (btn, bx0, by0, bx1, by1) in self.footer_rects() {
                let hovered = self.hover == Some(FlyoutHit::Footer(btn));
                let pressed = self.pressed_footer == Some(btn);
                let active = btn == FooterBtn::Link && cfg.linked_levels;
                if active {
                    cv.rrect(bx0, by0, bx1, by1, 6.0 * s, t.accent);
                } else if pressed {
                    cv.rrect(bx0, by0, bx1, by1, 6.0 * s, t.card_border);
                } else if hovered {
                    cv.rrect(bx0, by0, bx1, by1, 6.0 * s, t.card_hover);
                }
                let cx = (bx0 + bx1) * 0.5;
                let cy = (by0 + by1) * 0.5;
                let col = if active { t.accent_text } else { t.text };
                match btn {
                    FooterBtn::Link => cv.link_icon(bx0 + 16.0 * s, cy, 8.0 * s, col),
                    FooterBtn::PowerOff => cv.power_icon(cx, cy, 8.0 * s, col),
                    FooterBtn::Refresh => cv.refresh_icon(cx, cy, 8.0 * s, col),
                    FooterBtn::Settings => cv.gear_icon(cx, cy, 8.5 * s, col),
                }
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn draw_text(
        &self,
        dc: windows::Win32::Graphics::Gdi::HDC,
        w: i32,
        h: i32,
        t: &Theme,
        cfg: &AppConfig,
        f_small: HFONT,
        f_med: HFONT,
        f_badge: HFONT,
    ) {
        let s = self.scale();
        let right = w - self.px(PAD_X);
        let (_, x1) = self.slider_track_x();
        unsafe {
            SetBkMode(dc, TRANSPARENT);
            if self.sliders.is_empty() {
                let msg = if self.loaded {
                    "No adjustable displays detected"
                } else {
                    "Detecting displays..."
                };
                let mut text: Vec<u16> = msg.encode_utf16().collect();
                let area_h = if self.osd_mode { h } else { h - self.px(FOOTER_H) };
                let mut rc = RECT {
                    left: 0,
                    top: 0,
                    right: w,
                    bottom: area_h,
                };
                SelectObject(dc, HGDIOBJ(f_small.0));
                SetTextColor(dc, colorref(t.sub));
                DrawTextW(
                    dc,
                    &mut text,
                    &mut rc,
                    DT_CENTER | DT_VCENTER | DT_SINGLELINE | DT_NOPREFIX,
                );
            } else {
                for (i, r) in self.sliders.iter().enumerate() {
                    let cy = self.slider_cy(i);
                    if r.kind == SliderKind::Brightness {
                        let label = if r.badge.is_empty() {
                            r.title.clone()
                        } else {
                            format!("{}  ·  {}", r.title, r.badge)
                        };
                        let mut name_w: Vec<u16> = label.encode_utf16().collect();
                        let mut rc = RECT {
                            left: self.px(PAD_X),
                            top: (r.top_dip * s) as i32,
                            right,
                            bottom: ((r.top_dip + 20.0) * s) as i32,
                        };
                        SelectObject(dc, HGDIOBJ(f_small.0));
                        SetTextColor(dc, colorref(t.sub));
                        DrawTextW(
                            dc,
                            &mut name_w,
                            &mut rc,
                            DT_LEFT | DT_VCENTER | DT_SINGLELINE | DT_NOPREFIX | DT_END_ELLIPSIS,
                        );
                    } else {
                        let mut sub_w: Vec<u16> = r.title.encode_utf16().collect();
                        let mut rc = RECT {
                            left: self.px(PAD_X + 26.0),
                            top: (r.top_dip * s) as i32,
                            right: self.px(PAD_X + 95.0),
                            bottom: ((r.top_dip + 14.0) * s) as i32,
                        };
                        SelectObject(dc, HGDIOBJ(f_badge.0));
                        SetTextColor(dc, colorref(t.sub));
                        DrawTextW(
                            dc,
                            &mut sub_w,
                            &mut rc,
                            DT_LEFT | DT_VCENTER | DT_SINGLELINE | DT_NOPREFIX,
                        );
                    }

                    let mut val_w: Vec<u16> = r.value.to_string().encode_utf16().collect();
                    let mut vrc = RECT {
                        left: (x1 + 8.0 * s) as i32,
                        top: (cy - 12.0 * s) as i32,
                        right,
                        bottom: (cy + 12.0 * s) as i32,
                    };
                    SelectObject(dc, HGDIOBJ(f_med.0));
                    SetTextColor(dc, colorref(t.text));
                    DrawTextW(
                        dc,
                        &mut val_w,
                        &mut vrc,
                        DT_RIGHT | DT_VCENTER | DT_SINGLELINE | DT_NOPREFIX,
                    );
                }
            }

            if !self.osd_mode {
                let rects = self.footer_rects();
                let mut hint_left = self.px(PAD_X);
                let mut hint_top = h - self.px(FOOTER_H) + self.px(6.0);
                let mut hint_bot = hint_top + self.px(32.0);
                let mut hint_right = right;

                for &(btn, bx0, by0, bx1, by1) in &rects {
                    if btn == FooterBtn::Link {
                        let mut txt: Vec<u16> = "Link".encode_utf16().collect();
                        let mut lrc = RECT {
                            left: (bx0 + 28.0 * s) as i32,
                            top: by0 as i32,
                            right: bx1 as i32,
                            bottom: by1 as i32,
                        };
                        SelectObject(dc, HGDIOBJ(f_small.0));
                        SetTextColor(
                            dc,
                            colorref(if cfg.linked_levels {
                                t.accent_text
                            } else {
                                t.text
                            }),
                        );
                        DrawTextW(
                            dc,
                            &mut txt,
                            &mut lrc,
                            DT_LEFT | DT_VCENTER | DT_SINGLELINE | DT_NOPREFIX,
                        );
                        hint_left = (bx1 + 8.0 * s) as i32;
                    } else if btn == FooterBtn::PowerOff {
                        hint_right = (bx0 - 8.0 * s) as i32;
                        hint_top = by0 as i32;
                        hint_bot = by1 as i32;
                    }
                }

                if let Some(hint) = self.hover_hint(cfg) {
                    if hint_right > hint_left + self.px(20.0) {
                        let mut htxt: Vec<u16> = hint.encode_utf16().collect();
                        let mut hrc = RECT {
                            left: hint_left,
                            top: hint_top,
                            right: hint_right,
                            bottom: hint_bot,
                        };
                        SelectObject(dc, HGDIOBJ(f_badge.0));
                        SetTextColor(dc, colorref(t.sub));
                        DrawTextW(
                            dc,
                            &mut htxt,
                            &mut hrc,
                            DT_LEFT | DT_VCENTER | DT_SINGLELINE | DT_END_ELLIPSIS | DT_NOPREFIX,
                        );
                    }
                }
            }
        }
    }

    pub fn vcp_code(kind: SliderKind) -> Option<u8> {
        match kind {
            SliderKind::Brightness => None,
            SliderKind::Contrast => Some(VCP_CONTRAST),
            SliderKind::Volume => Some(VCP_VOLUME),
        }
    }
}

impl Drop for FlyoutView {
    fn drop(&mut self) {
        if let Some((_, a, b, c)) = self.fonts.take() {
            unsafe {
                let _ = DeleteObject(HGDIOBJ(a.0));
                let _ = DeleteObject(HGDIOBJ(b.0));
                let _ = DeleteObject(HGDIOBJ(c.0));
            }
        }
    }
}
