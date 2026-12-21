//! Time-of-day brightness scheduling (fixed time & solar events), smooth transitions,
//! and idle dimming with fullscreen + WASAPI active audio detection.

use crate::config::{AppConfig, ScheduleTrigger, TransitionSpeed};
use crate::sun::{local_now, sun_event_minutes};
use std::collections::HashMap;
use std::mem::size_of;
use std::sync::Once;
use windows::Win32::Foundation::RECT;
use windows::Win32::Graphics::Gdi::{
    GetMonitorInfoW, MONITOR_DEFAULTTONEAREST, MONITORINFO, MonitorFromWindow,
};
use windows::Win32::Media::Audio::{
    AudioSessionStateActive, IAudioSessionControl, IAudioSessionManager2, IMMDeviceEnumerator,
    MMDeviceEnumerator, eMultimedia, eRender,
};
use windows::Win32::System::Com::{CLSCTX_ALL, COINIT_APARTMENTTHREADED, CoCreateInstance, CoInitializeEx};
use windows::Win32::System::SystemInformation::GetTickCount;
use windows::Win32::UI::Input::KeyboardAndMouse::{GetLastInputInfo, LASTINPUTINFO};
use windows::Win32::UI::Shell::{QUNS_RUNNING_D3D_FULL_SCREEN, SHQueryUserNotificationState};
use windows::Win32::UI::WindowsAndMessaging::{
    GetDesktopWindow, GetForegroundWindow, GetShellWindow, GetWindowRect,
};

pub struct AutomationResult {
    /// Target brightness per monitor key, or global target (`None` key means apply to all)
    pub global_target: Option<u32>,
    pub per_monitor_targets: HashMap<String, u32>,
    pub entered_idle: bool,
    pub exited_idle: bool,
}

pub struct AutomationEngine {
    last_applied_rule_idx: Option<usize>,
    last_applied_minute_bucket: i32,
    pub is_idle_dimmed: bool,
    idle_enter_input_tick: u32,
    saved_before_idle: HashMap<String, u32>,
    last_animated_val: Option<u32>,
}

impl AutomationEngine {
    pub fn new() -> Self {
        Self {
            last_applied_rule_idx: None,
            last_applied_minute_bucket: -1,
            is_idle_dimmed: false,
            idle_enter_input_tick: 0,
            saved_before_idle: HashMap::new(),
            last_animated_val: None,
        }
    }

    /// Resets cached schedule markers after system sleep/hibernation so the
    /// currently applicable time rule is always re-evaluated on wake.
    pub fn on_system_wake(&mut self) {
        self.last_applied_rule_idx = None;
        self.last_applied_minute_bucket = -1;
        self.last_animated_val = None;
    }

    /// Evaluates idle dimming and time-of-day schedules. Called on a 1s–2s timer only when needed.
    pub fn tick(
        &mut self,
        cfg: &AppConfig,
        current_levels: &HashMap<String, u32>,
        force_schedule_check: bool,
    ) -> AutomationResult {
        let mut res = AutomationResult {
            global_target: None,
            per_monitor_targets: HashMap::new(),
            entered_idle: false,
            exited_idle: false,
        };

        // 1. Idle Detection (avoid fullscreen/WASAPI checks until actually at idle threshold)
        if cfg.idle.enabled {
            let threshold_ms = (cfg.idle.minutes * 60 + cfg.idle.seconds).max(5) * 1000;
            let (idle_ms, input_tick) = get_idle_info();

            if !self.is_idle_dimmed {
                if idle_ms >= threshold_ms {
                    let blocked = (cfg.idle.block_fullscreen && is_fullscreen_active())
                        || (cfg.idle.block_media && is_media_playing());
                    if !blocked {
                        self.is_idle_dimmed = true;
                        self.idle_enter_input_tick = input_tick;
                        self.saved_before_idle = current_levels.clone();
                        res.entered_idle = true;
                        res.global_target = Some(cfg.idle.dim_brightness.min(100));
                        return res;
                    }
                }
            } else {
                // Compare exact LASTINPUTINFO.dwTime so even brief mouse moves between
                // 2-second timer ticks always restore brightness immediately.
                let user_moved = input_tick != self.idle_enter_input_tick || idle_ms < 2000;
                let blocked = user_moved
                    || (cfg.idle.block_fullscreen && is_fullscreen_active())
                    || (cfg.idle.block_media && is_media_playing());
                if blocked {
                    self.is_idle_dimmed = false;
                    res.exited_idle = true;
                    res.per_monitor_targets = self.saved_before_idle.clone();
                    self.saved_before_idle.clear();
                    return res;
                }
                // Stay dimmed while idle
                return res;
            }
        } else if self.is_idle_dimmed {
            self.is_idle_dimmed = false;
            res.exited_idle = true;
            res.per_monitor_targets = self.saved_before_idle.clone();
            self.saved_before_idle.clear();
            return res;
        }

        // 2. Time-of-Day Adjustments
        let now = local_now();
        let mut resolved: Vec<(usize, f64, u32, &HashMap<String, u32>)> = cfg
            .time_rules
            .iter()
            .enumerate()
            .filter(|(_, r)| r.enabled)
            .map(|(idx, r)| {
                let mins = match r.trigger {
                    ScheduleTrigger::FixedTime { hour, minute } => {
                        hour as f64 * 60.0 + minute as f64
                    }
                    ScheduleTrigger::Sun(ev) => {
                        sun_event_minutes(now, cfg.latitude, cfg.longitude, ev)
                    }
                };
                (idx, mins, r.brightness.min(100), &r.per_monitor)
            })
            .collect();

        if resolved.is_empty() {
            return res;
        }
        resolved.sort_by(|a, b| a.1.partial_cmp(&b.1).unwrap_or(std::cmp::Ordering::Equal));

        // Find the most recent rule <= now (wrapping around midnight to the last rule of yesterday)
        let cur_m = now.minutes_of_day;
        let active_pos = resolved
            .iter()
            .rposition(|r| r.1 <= cur_m)
            .unwrap_or(resolved.len() - 1);

        if cfg.animate_between_times && resolved.len() >= 2 {
            let next_pos = (active_pos + 1) % resolved.len();
            let (_, t0, b0, _) = resolved[active_pos];
            let (_, t1, b1, _) = resolved[next_pos];
            let span = (t1 - t0).rem_euclid(1440.0).max(1.0);
            let elapsed = (cur_m - t0).rem_euclid(1440.0);
            let frac = (elapsed / span).clamp(0.0, 1.0);
            let interp = (b0 as f64 + (b1 as f64 - b0 as f64) * frac).round() as u32;
            let interp = interp.min(100);
            if force_schedule_check || self.last_animated_val != Some(interp) {
                self.last_animated_val = Some(interp);
                res.global_target = Some(interp);
            }
            return res;
        }

        let (rule_idx, rule_mins, bri, per_mon) = resolved[active_pos];
        let minute_bucket = (now.hour * 60 + now.minute) as i32;
        let rule_changed = self.last_applied_rule_idx != Some(rule_idx);
        let crossed_trigger = (cur_m - rule_mins).abs() < 1.0 && self.last_applied_minute_bucket != minute_bucket;

        if force_schedule_check || rule_changed || crossed_trigger {
            self.last_applied_rule_idx = Some(rule_idx);
            self.last_applied_minute_bucket = minute_bucket;
            if cfg.schedule_per_display && !per_mon.is_empty() {
                res.per_monitor_targets = per_mon.clone();
            } else {
                res.global_target = Some(bri);
            }
        }

        res
    }

    pub fn transition_step_ms(speed: TransitionSpeed) -> u32 {
        match speed {
            TransitionSpeed::Instant => 0,
            TransitionSpeed::Fast => 40,
            TransitionSpeed::Normal => 90,
            TransitionSpeed::Slow => 180,
        }
    }
}

/// Returns `(elapsed_idle_ms, raw_last_input_tick)` from `GetLastInputInfo`.
pub fn get_idle_info() -> (u32, u32) {
    unsafe {
        let mut lii = LASTINPUTINFO {
            cbSize: size_of::<LASTINPUTINFO>() as u32,
            dwTime: 0,
        };
        if GetLastInputInfo(&mut lii).as_bool() {
            (GetTickCount().wrapping_sub(lii.dwTime), lii.dwTime)
        } else {
            (0, 0)
        }
    }
}

/// True when an exclusive D3D fullscreen game is running.
pub fn is_fullscreen_d3d_game() -> bool {
    unsafe {
        SHQueryUserNotificationState().is_ok_and(|s| s == QUNS_RUNNING_D3D_FULL_SCREEN)
    }
}

/// True when either a D3D fullscreen game OR a borderless fullscreen app covers its monitor.
pub fn is_fullscreen_active() -> bool {
    if is_fullscreen_d3d_game() {
        return true;
    }
    unsafe {
        let fg = GetForegroundWindow();
        if fg.0.is_null() || fg == GetDesktopWindow() || fg == GetShellWindow() {
            return false;
        }
        let mut wr = RECT::default();
        if GetWindowRect(fg, &mut wr).is_err() {
            return false;
        }
        let hm = MonitorFromWindow(fg, MONITOR_DEFAULTTONEAREST);
        let mut mi = MONITORINFO {
            cbSize: size_of::<MONITORINFO>() as u32,
            ..Default::default()
        };
        if !GetMonitorInfoW(hm, &mut mi).as_bool() {
            return false;
        }
        let mr = mi.rcMonitor;
        wr.left <= mr.left && wr.top <= mr.top && wr.right >= mr.right && wr.bottom >= mr.bottom
    }
}

/// Checks WASAPI default render audio sessions to detect if any app is actively playing audio/media.
pub fn is_media_playing() -> bool {
    static COM_INIT: Once = Once::new();
    COM_INIT.call_once(|| unsafe {
        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
    });
    unsafe {
        let Ok(enumerator): windows::core::Result<IMMDeviceEnumerator> =
            CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL)
        else {
            return false;
        };
        let Ok(device) = enumerator.GetDefaultAudioEndpoint(eRender, eMultimedia) else {
            return false;
        };
        let Ok(mgr): windows::core::Result<IAudioSessionManager2> =
            device.Activate(CLSCTX_ALL, None)
        else {
            return false;
        };
        let Ok(sessions) = mgr.GetSessionEnumerator() else {
            return false;
        };
        let Ok(count) = sessions.GetCount() else {
            return false;
        };
        for i in 0..count {
            if let Ok(ctrl) = sessions.GetSession(i) {
                let ctrl: IAudioSessionControl = ctrl;
                if let Ok(state) = ctrl.GetState() {
                    if state == AudioSessionStateActive {
                        return true;
                    }
                }
            }
        }
        false
    }
}
