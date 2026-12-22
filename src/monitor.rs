//! Multi-backend Windows monitor discovery and brightness/VCP engine.
//!
//! Backends supported:
//! 1. DDC/CI (VCP 0x10 Brightness, 0x12 Contrast, 0x62 Volume, 0xD6 Power) + High-level dxva2 fallback
//! 2. WMI (`ROOT\WMI` `WmiMonitorBrightnessMethods`) for internal laptop displays
//! 3. Windows HDR SDR Content Brightness (`DisplayConfigSetDeviceInfo` SDR white level)
//! 4. Software Dimming fallback (coordinated with `dim.rs` on the UI thread)

use crate::config::{AppConfig, PowerSignal};
use std::collections::{HashMap, HashSet};
use std::mem::size_of;
use std::sync::mpsc::{Receiver, Sender, channel};
use std::thread;
use std::time::{Duration, Instant};
use windows::core::{BOOL, BSTR, PCWSTR, w};
use windows::Win32::System::Variant::VARIANT;
use windows::Win32::Devices::Display::{
    DISPLAYCONFIG_DEVICE_INFO_GET_ADVANCED_COLOR_INFO, DISPLAYCONFIG_DEVICE_INFO_GET_SDR_WHITE_LEVEL,
    DISPLAYCONFIG_DEVICE_INFO_GET_SOURCE_NAME, DISPLAYCONFIG_DEVICE_INFO_GET_TARGET_NAME,
    DISPLAYCONFIG_DEVICE_INFO_HEADER, DISPLAYCONFIG_DEVICE_INFO_SET_ADVANCED_COLOR_STATE,
    DISPLAYCONFIG_DEVICE_INFO_TYPE, DISPLAYCONFIG_GET_ADVANCED_COLOR_INFO,
    DISPLAYCONFIG_MODE_INFO, DISPLAYCONFIG_OUTPUT_TECHNOLOGY_DISPLAYPORT_EMBEDDED,
    DISPLAYCONFIG_OUTPUT_TECHNOLOGY_INTERNAL, DISPLAYCONFIG_OUTPUT_TECHNOLOGY_LVDS,
    DISPLAYCONFIG_OUTPUT_TECHNOLOGY_UDI_EMBEDDED, DISPLAYCONFIG_PATH_INFO,
    DISPLAYCONFIG_SDR_WHITE_LEVEL, DISPLAYCONFIG_SET_ADVANCED_COLOR_STATE,
    DISPLAYCONFIG_SOURCE_DEVICE_NAME, DISPLAYCONFIG_TARGET_DEVICE_NAME, DestroyPhysicalMonitor,
    DisplayConfigGetDeviceInfo, DisplayConfigSetDeviceInfo, GetDisplayConfigBufferSizes,
    GetMonitorBrightness, GetNumberOfPhysicalMonitorsFromHMONITOR,
    GetPhysicalMonitorsFromHMONITOR, GetVCPFeatureAndVCPFeatureReply, PHYSICAL_MONITOR,
    QDC_ONLY_ACTIVE_PATHS, QueryDisplayConfig, SetMonitorBrightness, SetVCPFeature,
};
use windows::Win32::Foundation::{HANDLE, HWND, LPARAM, LUID, RECT, TRUE, WPARAM};
use windows::Win32::Graphics::Gdi::{
    EnumDisplayMonitors, GetMonitorInfoW, HDC, HMONITOR, MONITORINFO, MONITORINFOEXW,
};
use windows::Win32::System::Com::{
    CLSCTX_INPROC_SERVER, COINIT_MULTITHREADED, CoCreateInstance, CoFreeUnusedLibraries,
    CoInitializeEx, CoInitializeSecurity, CoSetProxyBlanket, EOAC_NONE, RPC_C_AUTHN_LEVEL_CALL,
    RPC_C_AUTHN_LEVEL_DEFAULT, RPC_C_IMP_LEVEL_IMPERSONATE,
};
use windows::Win32::System::Threading::{GetCurrentProcess, SetProcessWorkingSetSize};
use windows::Win32::System::Wmi::{
    IWbemClassObject, IWbemLocator, IWbemServices, WBEM_FLAG_FORWARD_ONLY,
    WBEM_FLAG_RETURN_IMMEDIATELY, WBEM_GENERIC_FLAG_TYPE, WBEM_INFINITE, WbemLocator,
};
use windows::Win32::UI::WindowsAndMessaging::{
    PostMessageW, SC_MONITORPOWER, SendNotifyMessageW, WM_SYSCOMMAND,
};

pub const VCP_BRIGHTNESS: u8 = 0x10;
pub const VCP_CONTRAST: u8 = 0x12;
pub const VCP_BACKLIGHT: u8 = 0x13;
pub const VCP_INPUT_SOURCE: u8 = 0x60;
pub const VCP_VOLUME: u8 = 0x62;
pub const VCP_POWER_MODE: u8 = 0xD6;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CommMethod {
    DdcCi,
    Wmi,
    HdrSdr,
    Software,
    None,
}

impl CommMethod {
    pub fn label(self) -> &'static str {
        match self {
            CommMethod::DdcCi => "DDC/CI",
            CommMethod::Wmi => "WMI",
            CommMethod::HdrSdr => "HDR/SDR",
            CommMethod::Software => "Software",
            CommMethod::None => "None",
        }
    }
}

#[derive(Debug, Clone)]
pub struct DisplayInfo {
    /// Stable identifier (e.g., monitorDevicePath or GDI name)
    pub key: String,
    /// Display name from EDID/Windows (e.g., "LG HDR QHD")
    pub name: String,
    /// Internal hardware ID (e.g., "GSM5B96")
    pub internal_id: String,
    /// GDI device name (e.g., "\\.\DISPLAY1")
    pub gdi_name: String,
    pub is_internal: bool,
    pub method: CommMethod,
    /// Logical normalized brightness 0..=100
    pub brightness: u32,
    pub max_brightness: u32,
    pub hdr_supported: bool,
    pub hdr_active: bool,
    pub contrast: Option<u32>,
    pub volume: Option<u32>,
    pub supports_ddc_features: bool,
}

#[derive(Debug, Clone)]
pub struct WorkerOptions {
    pub enable_ddcci: bool,
    pub enable_wmi: bool,
    pub enable_sdr: bool,
    pub enable_software: bool,
    pub sdr_replaces_primary: bool,
    pub update_rate_ms: u32,
    pub norm_ranges: HashMap<String, (u32, u32)>,
}

impl WorkerOptions {
    pub fn from_config(cfg: &AppConfig) -> Self {
        let norm_ranges = cfg
            .monitors
            .iter()
            .map(|(k, v)| (k.clone(), (v.norm_min.min(99), v.norm_max.clamp(1, 100))))
            .collect();
        Self {
            enable_ddcci: cfg.enable_ddcci,
            enable_wmi: cfg.enable_wmi,
            enable_sdr: cfg.enable_sdr,
            enable_software: cfg.enable_software,
            sdr_replaces_primary: cfg.sdr_replaces_primary,
            update_rate_ms: cfg.update_rate_ms,
            norm_ranges,
        }
    }
}

pub enum WorkerCmd {
    UpdateOptions(WorkerOptions),
    Refresh,
    SetBrightness { key: String, value: u32 },
    Nudge { target_key: Option<String>, delta: i32 },
    SetVcp { key: String, code: u8, percent: u32 },
    NudgeVcp { target_key: Option<String>, code: u8, delta: i32 },
    SetInput { key: String, vcp_val: u32 },
    ToggleHdr { key: Option<String>, state: Option<bool> },
    PollWmiSync,
    TurnOffDisplays { hardware: bool, signal: PowerSignal },
    Release,
    Shutdown,
}

pub struct WorkerReply {
    pub displays: Vec<DisplayInfo>,
    /// Non-zero when triggered by a nudge so UI can apply delta to software-dimmed displays too
    pub soft_nudge: Option<(Option<String>, i32)>,
    /// Populated only when Experimental WMI Sync detects an external laptop brightness-key change
    pub wmi_external_brightness: Option<u32>,
}

pub fn spawn_worker(hwnd: HWND, reply_msg: u32, initial_opts: WorkerOptions) -> Sender<WorkerCmd> {
    let (tx, rx) = channel();
    let hwnd_raw = hwnd.0 as isize;
    thread::Builder::new()
        .name("monitor-worker".into())
        .stack_size(256 * 1024)
        .spawn(move || worker_loop(rx, HWND(hwnd_raw as _), reply_msg, initial_opts))
        .expect("spawn monitor worker");
    tx
}

fn post_reply(hwnd: HWND, msg: u32, reply: WorkerReply) {
    unsafe {
        let boxed = Box::into_raw(Box::new(reply));
        if PostMessageW(Some(hwnd), msg, WPARAM(0), LPARAM(boxed as isize)).is_err() {
            drop(Box::from_raw(boxed));
        }
    }
}

fn worker_loop(rx: Receiver<WorkerCmd>, hwnd: HWND, reply_msg: u32, opts: WorkerOptions) {
    let mut engine = Engine::new(opts);
    let mut pending_bri: HashMap<String, u32> = HashMap::new();
    let mut pending_vcp: HashMap<(String, u8), u32> = HashMap::new();
    let mut last_flush = Instant::now() - Duration::from_secs(10);

    while let Ok(first_cmd) = rx.recv() {
        let mut cmds = vec![first_cmd];
        while let Ok(c) = rx.try_recv() {
            cmds.push(c);
        }

        let mut need_refresh = false;
        let mut need_release = false;
        let mut need_wmi_poll = false;
        let mut should_exit = false;
        let mut nudge_batch: Option<(Option<String>, i32)> = None;
        let mut vcp_nudges: Vec<(Option<String>, u8, i32)> = Vec::new();
        let mut input_cmds: Vec<(String, u32)> = Vec::new();
        let mut hdr_cmds: Vec<(Option<String>, Option<bool>)> = Vec::new();

        for cmd in cmds {
            match cmd {
                WorkerCmd::UpdateOptions(o) => engine.opts = o,
                WorkerCmd::Refresh => {
                    engine.ddc_failed.clear();
                    need_refresh = true;
                }
                WorkerCmd::SetBrightness { key, value } => {
                    pending_bri.insert(key, value.min(100));
                }
                WorkerCmd::Nudge { target_key, delta } => {
                    match &mut nudge_batch {
                        Some((tk, d)) if *tk == target_key => *d += delta,
                        Some((tk, d)) => {
                            let (prev_k, prev_d) = (tk.clone(), *d);
                            engine.nudge(prev_k.as_deref(), prev_d);
                            *tk = target_key;
                            *d = delta;
                        }
                        None => nudge_batch = Some((target_key, delta)),
                    }
                }
                WorkerCmd::SetVcp { key, code, percent } => {
                    pending_vcp.insert((key, code), percent.min(100));
                }
                WorkerCmd::NudgeVcp {
                    target_key,
                    code,
                    delta,
                } => {
                    if let Some(last) = vcp_nudges
                        .iter_mut()
                        .find(|(tk, c, _)| *tk == target_key && *c == code)
                    {
                        last.2 += delta;
                    } else {
                        vcp_nudges.push((target_key, code, delta));
                    }
                }
                WorkerCmd::SetInput { key, vcp_val } => {
                    input_cmds.push((key, vcp_val));
                }
                WorkerCmd::ToggleHdr { key, state } => {
                    hdr_cmds.push((key, state));
                }
                WorkerCmd::PollWmiSync => {
                    need_wmi_poll = true;
                }
                WorkerCmd::TurnOffDisplays { hardware, signal } => {
                    engine.turn_off_displays(hwnd, hardware, signal);
                }
                WorkerCmd::Release => need_release = true,
                WorkerCmd::Shutdown => {
                    should_exit = true;
                    break;
                }
            }
        }

        if should_exit {
            break;
        }

        // Always execute Refresh BEFORE pending writes so wake/flyout refreshes never
        // overwrite a newer user brightness change or write to stale monitor handles.
        if need_refresh {
            engine.refresh();
            if pending_bri.is_empty()
                && pending_vcp.is_empty()
                && nudge_batch.is_none()
                && vcp_nudges.is_empty()
                && hdr_cmds.is_empty()
            {
                post_reply(
                    hwnd,
                    reply_msg,
                    WorkerReply {
                        displays: engine.snapshot(),
                        soft_nudge: None,
                        wmi_external_brightness: None,
                    },
                );
            }
        }

        // Throttle rapid hardware writes (min 40ms gap for I2C/DDC stability)
        if !pending_bri.is_empty() || !pending_vcp.is_empty() {
            let min_gap = Duration::from_millis(engine.opts.update_rate_ms.clamp(40, 500) as u64);
            let elapsed = last_flush.elapsed();
            if elapsed < min_gap && !need_release {
                thread::sleep(min_gap - elapsed);
                // Drain any newer values that arrived during the throttle pause
                while let Ok(c) = rx.try_recv() {
                    match c {
                        WorkerCmd::SetBrightness { key, value } => {
                            pending_bri.insert(key, value.min(100));
                        }
                        WorkerCmd::SetVcp { key, code, percent } => {
                            pending_vcp.insert((key, code), percent.min(100));
                        }
                        WorkerCmd::UpdateOptions(o) => engine.opts = o,
                        WorkerCmd::Refresh => {
                            engine.ddc_failed.clear();
                            engine.refresh();
                            need_refresh = true;
                        }
                        WorkerCmd::Release => need_release = true,
                        WorkerCmd::Shutdown => {
                            engine.release();
                            return;
                        }
                        // Never drop other commands that arrive during the throttle pause
                        WorkerCmd::Nudge { target_key, delta } => match &mut nudge_batch {
                            Some((tk, d)) if *tk == target_key => *d += delta,
                            Some((tk, d)) => {
                                let (prev_k, prev_d) = (tk.clone(), *d);
                                engine.nudge(prev_k.as_deref(), prev_d);
                                *tk = target_key;
                                *d = delta;
                            }
                            None => nudge_batch = Some((target_key, delta)),
                        },
                        WorkerCmd::NudgeVcp {
                            target_key,
                            code,
                            delta,
                        } => {
                            if let Some(last) = vcp_nudges
                                .iter_mut()
                                .find(|(tk, c, _)| *tk == target_key && *c == code)
                            {
                                last.2 += delta;
                            } else {
                                vcp_nudges.push((target_key, code, delta));
                            }
                        }
                        WorkerCmd::SetInput { key, vcp_val } => input_cmds.push((key, vcp_val)),
                        WorkerCmd::ToggleHdr { key, state } => hdr_cmds.push((key, state)),
                        WorkerCmd::PollWmiSync => need_wmi_poll = true,
                        WorkerCmd::TurnOffDisplays { hardware, signal } => {
                            engine.turn_off_displays(hwnd, hardware, signal);
                        }
                    }
                }
            }

            if engine.mons.is_empty() {
                engine.refresh();
            }
            for (k, v) in pending_bri.drain() {
                engine.set_brightness(&k, v);
            }
            for ((k, code), v) in pending_vcp.drain() {
                engine.set_vcp(&k, code, v);
            }
            last_flush = Instant::now();
            if need_refresh && nudge_batch.is_none() && vcp_nudges.is_empty() {
                post_reply(
                    hwnd,
                    reply_msg,
                    WorkerReply {
                        displays: engine.snapshot(),
                        soft_nudge: None,
                        wmi_external_brightness: None,
                    },
                );
            }
        }

        if let Some((target_key, delta)) = nudge_batch.take() {
            engine.nudge(target_key.as_deref(), delta);
            post_reply(
                hwnd,
                reply_msg,
                WorkerReply {
                    displays: engine.snapshot(),
                    soft_nudge: Some((target_key, delta)),
                    wmi_external_brightness: None,
                },
            );
        }

        if !vcp_nudges.is_empty() {
            for (target_key, code, delta) in vcp_nudges.drain(..) {
                engine.nudge_vcp(target_key.as_deref(), code, delta);
            }
            post_reply(
                hwnd,
                reply_msg,
                WorkerReply {
                    displays: engine.snapshot(),
                    soft_nudge: None,
                    wmi_external_brightness: None,
                },
            );
        }

        if !input_cmds.is_empty() {
            for (k, val) in input_cmds.drain(..) {
                engine.set_raw_vcp(&k, VCP_INPUT_SOURCE, val);
            }
        }

        if !hdr_cmds.is_empty() {
            let mut toggled = false;
            for (k, state) in hdr_cmds.drain(..) {
                if engine.toggle_hdr(k.as_deref(), state) {
                    toggled = true;
                }
            }
            if toggled {
                thread::sleep(Duration::from_millis(350));
                engine.refresh();
                post_reply(
                    hwnd,
                    reply_msg,
                    WorkerReply {
                        displays: engine.snapshot(),
                        soft_nudge: None,
                        wmi_external_brightness: None,
                    },
                );
            }
        }

        if need_wmi_poll {
            if let Some(ext_val) = engine.poll_wmi_external_change() {
                post_reply(
                    hwnd,
                    reply_msg,
                    WorkerReply {
                        displays: engine.snapshot(),
                        soft_nudge: None,
                        wmi_external_brightness: Some(ext_val),
                    },
                );
            }
        }

        if need_release {
            engine.release();
            unsafe {
                if engine.com_ready {
                    CoFreeUnusedLibraries();
                }
                let _ = SetProcessWorkingSetSize(GetCurrentProcess(), usize::MAX, usize::MAX);
            }
        }
    }

    engine.release();
}

enum ControlBackend {
    Ddc {
        handle: HANDLE,
        min: u32,
        max: u32,
        use_high_level: bool,
        vcp_bri_code: u8,
        contrast_max: u32,
        volume_max: u32,
    },
    Wmi,
    HdrSdr {
        adapter_id: LUID,
        target_id: u32,
    },
    Software,
    None,
}

struct ManagedMon {
    info: DisplayInfo,
    backend: ControlBackend,
}

struct KnownDdc {
    min: u32,
    max: u32,
    value: u32,
    use_high_level: bool,
    vcp_bri_code: u8,
}

struct Engine {
    opts: WorkerOptions,
    mons: Vec<ManagedMon>,
    wmi: Option<Wmi>,
    com_ready: bool,
    known_ddc: HashMap<String, KnownDdc>,
    /// Monitors that failed DDC/CI probing (e.g. DP-to-VGA/virtual displays); cleared on manual Refresh
    ddc_failed: HashSet<String>,
    last_self_heal: Instant,
    last_wmi_seen: Option<u32>,
}

impl Engine {
    fn new(opts: WorkerOptions) -> Self {
        Self {
            opts,
            mons: Vec::new(),
            wmi: None,
            com_ready: false,
            known_ddc: HashMap::new(),
            ddc_failed: HashSet::new(),
            last_self_heal: Instant::now() - Duration::from_secs(10),
            last_wmi_seen: None,
        }
    }

    /// Lazily initializes COM only when a built-in laptop panel actually requires WMI.
    /// Desktop systems with external displays avoid loading WMI/COM DLLs and RPC thread pools entirely.
    fn ensure_com(&mut self) {
        if !self.com_ready {
            self.com_ready = true;
            unsafe {
                let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
                let _ = CoInitializeSecurity(
                    None,
                    -1,
                    None,
                    None,
                    RPC_C_AUTHN_LEVEL_DEFAULT,
                    RPC_C_IMP_LEVEL_IMPERSONATE,
                    None,
                    EOAC_NONE,
                    None,
                );
            }
        }
    }

    fn release(&mut self) {
        for m in self.mons.drain(..) {
            if let ControlBackend::Ddc { handle, .. } = m.backend {
                unsafe {
                    let _ = DestroyPhysicalMonitor(handle);
                }
            }
        }
        self.wmi = None;
    }

    fn snapshot(&self) -> Vec<DisplayInfo> {
        self.mons.iter().map(|m| m.info.clone()).collect()
    }

    fn map_norm(&self, key: &str, logical_pct: u32) -> u32 {
        let p = logical_pct.min(100);
        if let Some(&(lo, hi)) = self.opts.norm_ranges.get(key) {
            if hi > lo && (lo > 0 || hi < 100) {
                return lo + ((hi - lo) * p + 50) / 100;
            }
        }
        p
    }

    fn unmap_norm(&self, key: &str, hw_pct: u32) -> u32 {
        let p = hw_pct.min(100);
        if let Some(&(lo, hi)) = self.opts.norm_ranges.get(key) {
            if hi > lo && (lo > 0 || hi < 100) {
                if p <= lo {
                    return 0;
                }
                if p >= hi {
                    return 100;
                }
                return ((p - lo) * 100 + (hi - lo) / 2) / (hi - lo);
            }
        }
        p
    }

    fn refresh(&mut self) {
        self.release();
        let targets = query_display_targets();
        let mut hmons = enum_hmonitors();
        hmons.sort_by_key(|m| m.2.left);

        // Prepare WMI only if enabled AND at least one internal laptop panel is present
        let has_internal = targets.iter().any(|t| t.internal);
        let wmi_conn = if self.opts.enable_wmi && has_internal {
            self.ensure_com();
            Wmi::connect()
        } else {
            None
        };
        let wmi_val = wmi_conn.as_ref().and_then(|w| w.get());
        let mut wmi_used = false;

        for (idx, (hm, gdi, _rc)) in hmons.into_iter().enumerate() {
            let target = targets.iter().find(|t| t.gdi == gdi);
            let is_internal = target.is_some_and(|t| t.internal);
            let is_virtual_indirect = target.is_some_and(|t| t.virtual_indirect);
            let hdr_supported = target.is_some_and(|t| t.hdr_supported);
            let hdr_active = target.is_some_and(|t| t.hdr_active);
            let friendly = target
                .map(|t| t.name.clone())
                .filter(|n| !n.is_empty())
                .unwrap_or_else(|| {
                    if is_internal {
                        "Built-in Display".to_string()
                    } else {
                        format!("Display {}", idx + 1)
                    }
                });
            let internal_id = target
                .map(|t| t.internal_id.clone())
                .filter(|s| !s.is_empty())
                .unwrap_or_else(|| gdi.clone());
            let key = target
                .map(|t| t.device_path.clone())
                .filter(|s| !s.is_empty())
                .unwrap_or_else(|| gdi.clone());

            // 1. HDR SDR white level override if HDR is active & configured
            if self.opts.enable_sdr && self.opts.sdr_replaces_primary && hdr_active {
                if let Some(t) = target {
                    if let Some(sdr_pct) = get_sdr_brightness(t.adapter_id, t.target_id) {
                        let norm_pct = self.unmap_norm(&key, sdr_pct);
                        self.mons.push(ManagedMon {
                            info: DisplayInfo {
                                key,
                                name: friendly,
                                internal_id,
                                gdi_name: gdi,
                                is_internal,
                                method: CommMethod::HdrSdr,
                                brightness: norm_pct,
                                max_brightness: 100,
                                hdr_supported,
                                hdr_active,
                                contrast: None,
                                volume: None,
                                supports_ddc_features: false,
                            },
                            backend: ControlBackend::HdrSdr {
                                adapter_id: t.adapter_id,
                                target_id: t.target_id,
                            },
                        });
                        continue;
                    }
                }
            }

            // 2. Internal panel via WMI
            if is_internal && self.opts.enable_wmi && !wmi_used {
                if let Some(val) = wmi_val {
                    wmi_used = true;
                    let norm_pct = self.unmap_norm(&key, val);
                    self.mons.push(ManagedMon {
                        info: DisplayInfo {
                            key,
                            name: friendly,
                            internal_id,
                            gdi_name: gdi,
                            is_internal: true,
                            method: CommMethod::Wmi,
                            brightness: norm_pct,
                            max_brightness: 100,
                            hdr_supported,
                            hdr_active,
                            contrast: None,
                            volume: None,
                            supports_ddc_features: false,
                        },
                        backend: ControlBackend::Wmi,
                    });
                    continue;
                }
            }

            // 3. External DDC/CI (also tried if a GPU driver misreports an HDMI/DP screen as LVDS/internal,
            //    but skipped on virtual/indirect/Miracast drivers like Spacedesk to prevent driver hangs)
            if self.opts.enable_ddcci && !is_virtual_indirect && !self.ddc_failed.contains(&key) {
                if let Some(ddc) = try_open_ddc(hm, &key, &mut self.known_ddc) {
                    let norm_pct = self.unmap_norm(&key, ddc.pct);
                    self.mons.push(ManagedMon {
                        info: DisplayInfo {
                            key,
                            name: friendly,
                            internal_id,
                            gdi_name: gdi,
                            is_internal,
                            method: CommMethod::DdcCi,
                            brightness: norm_pct,
                            max_brightness: ddc.max,
                            hdr_supported,
                            hdr_active,
                            contrast: ddc.contrast,
                            volume: ddc.volume,
                            supports_ddc_features: true,
                        },
                        backend: ControlBackend::Ddc {
                            handle: ddc.handle,
                            min: ddc.min,
                            max: ddc.max,
                            use_high_level: ddc.use_high_level,
                            vcp_bri_code: ddc.vcp_bri_code,
                            contrast_max: ddc.contrast_max,
                            volume_max: ddc.volume_max,
                        },
                    });
                    continue;
                } else if !self.known_ddc.contains_key(&key) {
                    // Cache non-DDC displays (e.g. DP-to-VGA or virtual monitors) so we don't stall on them
                    self.ddc_failed.insert(key.clone());
                }
            }

            // 4. Fallback: Software dimming or None
            let (method, backend) = if self.opts.enable_software {
                (CommMethod::Software, ControlBackend::Software)
            } else {
                (CommMethod::None, ControlBackend::None)
            };
            self.mons.push(ManagedMon {
                info: DisplayInfo {
                    key,
                    name: friendly,
                    internal_id,
                    gdi_name: gdi,
                    is_internal,
                    method,
                    brightness: 100,
                    max_brightness: 100,
                    hdr_supported,
                    hdr_active,
                    contrast: None,
                    volume: None,
                    supports_ddc_features: false,
                },
                backend,
            });
        }

        if wmi_used {
            self.last_wmi_seen = wmi_val;
            self.wmi = wmi_conn;
        }
    }

    fn set_brightness(&mut self, key: &str, logical_pct: u32) {
        self.set_brightness_inner(key, logical_pct, true);
    }

    fn set_brightness_inner(&mut self, key: &str, logical_pct: u32, allow_heal: bool) {
        let mapped = self.map_norm(key, logical_pct);
        let Some(m) = self.mons.iter_mut().find(|m| m.info.key == key) else {
            return;
        };
        m.info.brightness = logical_pct.min(100);
        match &m.backend {
            ControlBackend::Ddc {
                handle,
                min,
                max,
                use_high_level,
                vcp_bri_code,
                ..
            } => {
                let raw = if *max > *min {
                    *min + ((*max - *min) * mapped + 50) / 100
                } else {
                    mapped
                };
                let vcp = *vcp_bri_code;
                let ok = if *use_high_level {
                    retry_n(2, || unsafe { SetMonitorBrightness(*handle, raw) != 0 })
                        || retry_n(2, || unsafe { SetVCPFeature(*handle, vcp, raw) != 0 })
                } else {
                    retry_n(2, || unsafe { SetVCPFeature(*handle, vcp, raw) != 0 })
                        || (vcp == VCP_BRIGHTNESS
                            && retry_n(2, || unsafe { SetMonitorBrightness(*handle, raw) != 0 }))
                };
                if ok {
                    if let Some(k) = self.known_ddc.get_mut(key) {
                        k.value = mapped;
                    }
                } else if allow_heal && self.last_self_heal.elapsed() > Duration::from_secs(3) {
                    // Self-heal stale physical monitor handles (e.g. after monitor standby or GPU reset)
                    self.last_self_heal = Instant::now();
                    self.refresh();
                    self.set_brightness_inner(key, logical_pct, false);
                }
            }
            ControlBackend::Wmi => {
                if let Some(w) = &self.wmi {
                    w.set(mapped);
                    self.last_wmi_seen = Some(mapped);
                }
            }
            ControlBackend::HdrSdr {
                adapter_id,
                target_id,
            } => {
                let _ = set_sdr_brightness(*adapter_id, *target_id, mapped);
            }
            ControlBackend::Software | ControlBackend::None => {}
        }
    }

    fn set_vcp(&mut self, key: &str, code: u8, percent: u32) {
        self.set_vcp_inner(key, code, percent, true);
    }

    fn set_vcp_inner(&mut self, key: &str, code: u8, percent: u32, allow_heal: bool) {
        let p = percent.min(100);
        let Some(m) = self.mons.iter_mut().find(|m| m.info.key == key) else {
            return;
        };
        if let ControlBackend::Ddc {
            handle,
            contrast_max,
            volume_max,
            ..
        } = &m.backend
        {
            let max = match code {
                VCP_CONTRAST => (*contrast_max).max(1),
                VCP_VOLUME => (*volume_max).max(1),
                _ => 100,
            };
            let raw = (p * max + 50) / 100;
            let ok = retry_n(2, || unsafe { SetVCPFeature(*handle, code, raw) != 0 });
            if ok {
                match code {
                    VCP_CONTRAST => m.info.contrast = Some(p),
                    VCP_VOLUME => m.info.volume = Some(p),
                    _ => {}
                }
            } else if allow_heal && self.last_self_heal.elapsed() > Duration::from_secs(3) {
                self.last_self_heal = Instant::now();
                self.refresh();
                self.set_vcp_inner(key, code, percent, false);
            }
        }
    }

    fn nudge_vcp(&mut self, target_key: Option<&str>, code: u8, delta: i32) {
        if self.mons.is_empty() {
            self.refresh();
        }
        let targets: Vec<(String, u32)> = self
            .mons
            .iter()
            .filter(|m| {
                matches!(m.backend, ControlBackend::Ddc { .. })
                    && target_key.is_none_or(|k| m.info.key == k)
            })
            .filter_map(|m| {
                let cur = match code {
                    VCP_CONTRAST => m.info.contrast,
                    VCP_VOLUME => m.info.volume,
                    _ => None,
                }?;
                let next = (cur as i32 + delta).clamp(0, 100) as u32;
                Some((m.info.key.clone(), next))
            })
            .collect();
        for (k, next) in targets {
            self.set_vcp(&k, code, next);
        }
    }

    fn set_raw_vcp(&mut self, key: &str, code: u8, raw_val: u32) {
        if self.mons.is_empty() {
            self.refresh();
        }
        let handle = self.mons.iter().find_map(|m| {
            if m.info.key == key {
                if let ControlBackend::Ddc { handle, .. } = m.backend {
                    return Some(handle);
                }
            }
            None
        });
        let Some(h) = handle else {
            return;
        };
        let ok = retry_n(2, || unsafe { SetVCPFeature(h, code, raw_val) != 0 });
        if !ok && self.last_self_heal.elapsed() > Duration::from_secs(3) {
            self.last_self_heal = Instant::now();
            self.refresh();
            if let Some(ControlBackend::Ddc { handle: h2, .. }) = self
                .mons
                .iter()
                .find(|m| m.info.key == key)
                .map(|m| &m.backend)
            {
                let _ = retry_n(2, || unsafe { SetVCPFeature(*h2, code, raw_val) != 0 });
            }
        }
    }

    fn toggle_hdr(&mut self, key: Option<&str>, desired: Option<bool>) -> bool {
        let targets = query_display_targets();
        let mut changed = false;
        for t in targets {
            if !t.hdr_supported {
                continue;
            }
            let tkey = if !t.device_path.is_empty() {
                t.device_path.as_str()
            } else {
                t.gdi.as_str()
            };
            if key.is_some_and(|k| k != tkey) {
                continue;
            }
            let enable = desired.unwrap_or(!t.hdr_active);
            if set_hdr_state(t.adapter_id, t.target_id, enable) {
                changed = true;
            }
        }
        changed
    }

    fn poll_wmi_external_change(&mut self) -> Option<u32> {
        // Lazily check WMI only if an internal panel exists (avoid spawning WMI on desktops)
        let has_internal = self.mons.iter().any(|m| m.info.is_internal);
        if !has_internal && self.wmi.is_none() {
            return None;
        }
        if self.wmi.is_none() {
            self.ensure_com();
            self.wmi = Wmi::connect();
        }
        let val = self.wmi.as_ref()?.get()?;
        if self.last_wmi_seen == Some(val) {
            return None;
        }
        self.last_wmi_seen = Some(val);
        for m in &mut self.mons {
            if matches!(m.backend, ControlBackend::Wmi) {
                m.info.brightness = val;
            }
        }
        Some(val)
    }

    fn nudge(&mut self, target_key: Option<&str>, delta: i32) {
        if self.mons.is_empty() {
            self.refresh();
        }
        let targets: Vec<(String, u32)> = self
            .mons
            .iter()
            .filter(|m| {
                !matches!(m.backend, ControlBackend::Software | ControlBackend::None)
                    && target_key.is_none_or(|k| m.info.key == k)
            })
            .map(|m| {
                let next = (m.info.brightness as i32 + delta).clamp(0, 100) as u32;
                (m.info.key.clone(), next)
            })
            .collect();
        for (k, next) in targets {
            self.set_brightness(&k, next);
        }
    }

    fn turn_off_displays(&mut self, owner_hwnd: HWND, hardware: bool, signal: PowerSignal) {
        if hardware {
            if self.mons.is_empty() {
                self.refresh();
            }
            let val = signal.vcp_value();
            let mut sent_any = false;
            for m in &self.mons {
                if let ControlBackend::Ddc { handle, .. } = &m.backend {
                    if unsafe { SetVCPFeature(*handle, VCP_POWER_MODE, val) != 0 } {
                        sent_any = true;
                    }
                }
            }
            if sent_any {
                return;
            }
        }
        // Wait briefly for the mouse button release or hotkey key-up to finish;
        // otherwise Windows immediately wakes the display on the release event.
        thread::sleep(Duration::from_millis(500));
        // Send SC_MONITORPOWER strictly to our own window (NEVER HWND_BROADCAST, which
        // can disrupt unrelated system utilities and hardware monitors).
        unsafe {
            let _ = SendNotifyMessageW(
                owner_hwnd,
                WM_SYSCOMMAND,
                WPARAM(SC_MONITORPOWER as usize),
                LPARAM(2),
            );
        }
    }
}

struct OpenedDdc {
    handle: HANDLE,
    min: u32,
    max: u32,
    pct: u32,
    use_high_level: bool,
    vcp_bri_code: u8,
    contrast: Option<u32>,
    contrast_max: u32,
    volume: Option<u32>,
    volume_max: u32,
}

fn try_open_ddc(
    hm: HMONITOR,
    key: &str,
    known: &mut HashMap<String, KnownDdc>,
) -> Option<OpenedDdc> {
    unsafe {
        let mut count = 0u32;
        if GetNumberOfPhysicalMonitorsFromHMONITOR(hm, &mut count).is_err() || count == 0 {
            return None;
        }
        let mut pms = vec![PHYSICAL_MONITOR::default(); count as usize];
        if GetPhysicalMonitorsFromHMONITOR(hm, &mut pms).is_err() {
            return None;
        }

        let probe_attempts = if known.contains_key(key) { 3 } else { 2 };
        let preferred_code = known
            .get(key)
            .map(|k| k.vcp_bri_code)
            .unwrap_or(VCP_BRIGHTNESS);

        let mut chosen: Option<OpenedDdc> = None;
        for pm in pms {
            let h = pm.hPhysicalMonitor;
            if chosen.is_some() {
                let _ = DestroyPhysicalMonitor(h);
                continue;
            }

            // 1. Try primary VCP code (0x10 Luminance, or previously verified 0x13 Backlight)
            let (mut cur, mut max) = (0u32, 0u32);
            let ok_vcp = retry_n(probe_attempts, || {
                GetVCPFeatureAndVCPFeatureReply(h, preferred_code, None, &mut cur, Some(&mut max))
                    != 0
            });
            if ok_vcp && max > 0 {
                // Guard against buggy monitor firmware reporting cur > max (e.g. max=50 while cur=75)
                let eff_max = if cur > max { max.max(cur).max(100) } else { max };
                let pct = ((cur * 100 + eff_max / 2) / eff_max).min(100);
                known.insert(
                    key.to_string(),
                    KnownDdc {
                        min: 0,
                        max: eff_max,
                        value: pct,
                        use_high_level: false,
                        vcp_bri_code: preferred_code,
                    },
                );
                thread::sleep(Duration::from_millis(15));
                let (contrast, contrast_max) = read_optional_vcp(h, VCP_CONTRAST);
                thread::sleep(Duration::from_millis(15));
                let (volume, volume_max) = read_optional_vcp(h, VCP_VOLUME);
                chosen = Some(OpenedDdc {
                    handle: h,
                    min: 0,
                    max: eff_max,
                    pct,
                    use_high_level: false,
                    vcp_bri_code: preferred_code,
                    contrast,
                    contrast_max,
                    volume,
                    volume_max,
                });
                continue;
            }

            // 2. Fallback to high-level dxva2 GetMonitorBrightness
            let (mut min_b, mut cur_b, mut max_b) = (0u32, 0u32, 0u32);
            let ok_hi = retry_n(probe_attempts, || {
                GetMonitorBrightness(h, &mut min_b, &mut cur_b, &mut max_b) != 0
            });
            if ok_hi && max_b > min_b {
                let eff_max = if cur_b > max_b { max_b.max(cur_b) } else { max_b };
                let pct = (((cur_b.saturating_sub(min_b)) * 100 + (eff_max - min_b) / 2)
                    / (eff_max - min_b))
                    .min(100);
                known.insert(
                    key.to_string(),
                    KnownDdc {
                        min: min_b,
                        max: eff_max,
                        value: pct,
                        use_high_level: true,
                        vcp_bri_code: VCP_BRIGHTNESS,
                    },
                );
                thread::sleep(Duration::from_millis(15));
                let (contrast, contrast_max) = read_optional_vcp(h, VCP_CONTRAST);
                thread::sleep(Duration::from_millis(15));
                let (volume, volume_max) = read_optional_vcp(h, VCP_VOLUME);
                chosen = Some(OpenedDdc {
                    handle: h,
                    min: min_b,
                    max: eff_max,
                    pct,
                    use_high_level: true,
                    vcp_bri_code: VCP_BRIGHTNESS,
                    contrast,
                    contrast_max,
                    volume,
                    volume_max,
                });
                continue;
            }

            // 3. Fallback to VCP 0x13 (Backlight Control) for monitors that don't expose 0x10
            if preferred_code != VCP_BACKLIGHT {
                let (mut cur13, mut max13) = (0u32, 0u32);
                let ok_13 = GetVCPFeatureAndVCPFeatureReply(
                    h,
                    VCP_BACKLIGHT,
                    None,
                    &mut cur13,
                    Some(&mut max13),
                ) != 0;
                if ok_13 && max13 > 1 {
                    let eff_max = if cur13 > max13 {
                        max13.max(cur13).max(100)
                    } else {
                        max13
                    };
                    let pct = ((cur13 * 100 + eff_max / 2) / eff_max).min(100);
                    known.insert(
                        key.to_string(),
                        KnownDdc {
                            min: 0,
                            max: eff_max,
                            value: pct,
                            use_high_level: false,
                            vcp_bri_code: VCP_BACKLIGHT,
                        },
                    );
                    thread::sleep(Duration::from_millis(15));
                    let (contrast, contrast_max) = read_optional_vcp(h, VCP_CONTRAST);
                    thread::sleep(Duration::from_millis(15));
                    let (volume, volume_max) = read_optional_vcp(h, VCP_VOLUME);
                    chosen = Some(OpenedDdc {
                        handle: h,
                        min: 0,
                        max: eff_max,
                        pct,
                        use_high_level: false,
                        vcp_bri_code: VCP_BACKLIGHT,
                        contrast,
                        contrast_max,
                        volume,
                        volume_max,
                    });
                    continue;
                }
            }

            // 4. If this display answered DDC/CI before, preserve hardware control across transient failures
            if let Some(k) = known.get(key) {
                chosen = Some(OpenedDdc {
                    handle: h,
                    min: k.min,
                    max: k.max,
                    pct: k.value,
                    use_high_level: k.use_high_level,
                    vcp_bri_code: k.vcp_bri_code,
                    contrast: None,
                    contrast_max: 100,
                    volume: None,
                    volume_max: 100,
                });
                continue;
            }

            let _ = DestroyPhysicalMonitor(h);
        }

        chosen
    }
}

fn read_optional_vcp(handle: HANDLE, code: u8) -> (Option<u32>, u32) {
    let (mut cur, mut max) = (0u32, 0u32);
    let ok = unsafe {
        GetVCPFeatureAndVCPFeatureReply(handle, code, None, &mut cur, Some(&mut max)) != 0
    };
    // Reject max <= 1 (e.g. mute-only boolean VCP 0x62 flags) and bogus sentinel values
    if ok && max > 1 && max <= 65535 {
        let eff_max = if cur > max { max.max(cur).max(100) } else { max };
        let pct = ((cur * 100 + eff_max / 2) / eff_max).min(100);
        (Some(pct), eff_max)
    } else {
        (None, 100)
    }
}

fn retry_n(attempts: u32, mut f: impl FnMut() -> bool) -> bool {
    for attempt in 0..attempts {
        if attempt > 0 {
            thread::sleep(Duration::from_millis(30));
        }
        if f() {
            return true;
        }
    }
    false
}

// --- DisplayConfig & HDR/SDR helpers ---

struct DisplayTarget {
    gdi: String,
    name: String,
    device_path: String,
    internal_id: String,
    internal: bool,
    /// True for Miracast / Indirect Wired / Indirect Virtual display drivers (e.g. Spacedesk, Parsec VDD)
    virtual_indirect: bool,
    adapter_id: LUID,
    target_id: u32,
    hdr_supported: bool,
    hdr_active: bool,
}

fn wide_str(buf: &[u16]) -> String {
    let n = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
    String::from_utf16_lossy(&buf[..n])
}

fn extract_internal_id(device_path: &str) -> String {
    // Typical path: \\?\DISPLAY#GSM5B96#5&184dbdcc&0&UID4353#{...}
    let parts: Vec<&str> = device_path.split('#').collect();
    if parts.len() >= 2 && !parts[1].is_empty() {
        parts[1].to_string()
    } else {
        String::new()
    }
}

fn query_display_targets() -> Vec<DisplayTarget> {
    let mut out = Vec::new();
    unsafe {
        let (mut np, mut nm) = (0u32, 0u32);
        if GetDisplayConfigBufferSizes(QDC_ONLY_ACTIVE_PATHS, &mut np, &mut nm).is_err() {
            return out;
        }
        let mut paths = vec![DISPLAYCONFIG_PATH_INFO::default(); np as usize];
        let mut modes = vec![DISPLAYCONFIG_MODE_INFO::default(); nm as usize];
        if QueryDisplayConfig(
            QDC_ONLY_ACTIVE_PATHS,
            &mut np,
            paths.as_mut_ptr(),
            &mut nm,
            modes.as_mut_ptr(),
            None,
        )
        .is_err()
        {
            return out;
        }

        for p in &paths[..np as usize] {
            let mut src = DISPLAYCONFIG_SOURCE_DEVICE_NAME::default();
            src.header.r#type = DISPLAYCONFIG_DEVICE_INFO_GET_SOURCE_NAME;
            src.header.size = size_of::<DISPLAYCONFIG_SOURCE_DEVICE_NAME>() as u32;
            src.header.adapterId = p.sourceInfo.adapterId;
            src.header.id = p.sourceInfo.id;
            if DisplayConfigGetDeviceInfo(&mut src.header) != 0 {
                continue;
            }

            let mut tgt = DISPLAYCONFIG_TARGET_DEVICE_NAME::default();
            tgt.header.r#type = DISPLAYCONFIG_DEVICE_INFO_GET_TARGET_NAME;
            tgt.header.size = size_of::<DISPLAYCONFIG_TARGET_DEVICE_NAME>() as u32;
            tgt.header.adapterId = p.targetInfo.adapterId;
            tgt.header.id = p.targetInfo.id;
            if DisplayConfigGetDeviceInfo(&mut tgt.header) != 0 {
                continue;
            }

            let (hdr_supported, hdr_active) =
                query_hdr_status(p.targetInfo.adapterId, p.targetInfo.id);

            let tech = tgt.outputTechnology;
            let internal = tech == DISPLAYCONFIG_OUTPUT_TECHNOLOGY_INTERNAL
                || tech == DISPLAYCONFIG_OUTPUT_TECHNOLOGY_DISPLAYPORT_EMBEDDED
                || tech == DISPLAYCONFIG_OUTPUT_TECHNOLOGY_UDI_EMBEDDED
                || tech == DISPLAYCONFIG_OUTPUT_TECHNOLOGY_LVDS;
            // DISPLAYCONFIG_OUTPUT_TECHNOLOGY_MIRACAST (15), INDIRECT_WIRED (16), INDIRECT_VIRTUAL (17)
            let virtual_indirect = matches!(tech.0, 15 | 16 | 17);

            let device_path = wide_str(&tgt.monitorDevicePath);
            let internal_id = extract_internal_id(&device_path);
            out.push(DisplayTarget {
                gdi: wide_str(&src.viewGdiDeviceName),
                name: wide_str(&tgt.monitorFriendlyDeviceName),
                device_path,
                internal_id,
                internal,
                virtual_indirect,
                adapter_id: p.targetInfo.adapterId,
                target_id: p.targetInfo.id,
                hdr_supported,
                hdr_active,
            });
        }
    }
    out
}

/// Windows 11 24H2+ advanced color struct distinguishing true HDR (mode 2) from ACM/WCG (mode 1).
#[repr(C)]
struct GetAdvancedColorInfo2 {
    header: DISPLAYCONFIG_DEVICE_INFO_HEADER,
    value: u32,
    // Field order must match wingdi.h DISPLAYCONFIG_GET_ADVANCED_COLOR_INFO_2:
    // value, colorEncoding, bitsPerColorChannel, activeColorMode.
    color_encoding: i32,
    bits_per_color_channel: u32,
    active_color_mode: u32, // 0 = SDR, 1 = WCG/ACM, 2 = HDR
}

fn query_hdr_status(adapter_id: LUID, target_id: u32) -> (bool, bool) {
    unsafe {
        let mut color2 = GetAdvancedColorInfo2 {
            header: DISPLAYCONFIG_DEVICE_INFO_HEADER {
                r#type: DISPLAYCONFIG_DEVICE_INFO_TYPE(15), // DISPLAYCONFIG_DEVICE_INFO_GET_ADVANCED_COLOR_INFO_2
                size: size_of::<GetAdvancedColorInfo2>() as u32,
                adapterId: adapter_id,
                id: target_id,
            },
            value: 0,
            active_color_mode: 0,
            color_encoding: 0,
            bits_per_color_channel: 0,
        };
        if DisplayConfigGetDeviceInfo(&mut color2.header) == 0 {
            // bit4 = highDynamicRangeSupported (bit0 advancedColorSupported also covers ACM/WCG-only panels)
            let hdr_supported = (color2.value & (1 << 4)) != 0;
            let hdr_active = color2.active_color_mode == 2;
            return (hdr_supported, hdr_active);
        }

        let mut color = DISPLAYCONFIG_GET_ADVANCED_COLOR_INFO::default();
        color.header.r#type = DISPLAYCONFIG_DEVICE_INFO_GET_ADVANCED_COLOR_INFO;
        color.header.size = size_of::<DISPLAYCONFIG_GET_ADVANCED_COLOR_INFO>() as u32;
        color.header.adapterId = adapter_id;
        color.header.id = target_id;
        if DisplayConfigGetDeviceInfo(&mut color.header) == 0 {
            let bits = color.Anonymous.value;
            ((bits & 1) != 0, (bits & 2) != 0)
        } else {
            (false, false)
        }
    }
}

/// Windows 11 24H2+ struct for toggling HDR specifically (separate from ACM/WCG).
#[repr(C)]
struct SetHdrState {
    header: DISPLAYCONFIG_DEVICE_INFO_HEADER,
    value: u32, // bit 0 = enableHdr
}

fn set_hdr_state(adapter_id: LUID, target_id: u32, enable: bool) -> bool {
    unsafe {
        let mut hdr = SetHdrState {
            header: DISPLAYCONFIG_DEVICE_INFO_HEADER {
                r#type: DISPLAYCONFIG_DEVICE_INFO_TYPE(16), // DISPLAYCONFIG_DEVICE_INFO_SET_HDR_STATE
                size: size_of::<SetHdrState>() as u32,
                adapterId: adapter_id,
                id: target_id,
            },
            value: if enable { 1 } else { 0 },
        };
        if DisplayConfigSetDeviceInfo(&mut hdr.header) == 0 {
            return true;
        }

        let mut info = DISPLAYCONFIG_SET_ADVANCED_COLOR_STATE::default();
        info.header.r#type = DISPLAYCONFIG_DEVICE_INFO_SET_ADVANCED_COLOR_STATE;
        info.header.size = size_of::<DISPLAYCONFIG_SET_ADVANCED_COLOR_STATE>() as u32;
        info.header.adapterId = adapter_id;
        info.header.id = target_id;
        info.Anonymous.value = if enable { 1 } else { 0 };
        DisplayConfigSetDeviceInfo(&mut info.header) == 0
    }
}

/// Reads Windows HDR SDR Content Brightness as 0..=100%.
fn get_sdr_brightness(adapter_id: LUID, target_id: u32) -> Option<u32> {
    unsafe {
        let mut info = DISPLAYCONFIG_SDR_WHITE_LEVEL::default();
        info.header.r#type = DISPLAYCONFIG_DEVICE_INFO_GET_SDR_WHITE_LEVEL;
        info.header.size = size_of::<DISPLAYCONFIG_SDR_WHITE_LEVEL>() as u32;
        info.header.adapterId = adapter_id;
        info.header.id = target_id;
        if DisplayConfigGetDeviceInfo(&mut info.header) != 0 {
            return None;
        }
        // SDRWhiteLevel: 1000 = 80 nits (0%), 6000 = 480 nits (100%)
        let clamped = info.SDRWhiteLevel.clamp(1000, 6000);
        Some(((clamped - 1000) * 100 + 2500) / 5000)
    }
}

/// Undocumented Windows 10/11 struct for setting SDR Content Brightness while HDR is active.
#[repr(C)]
struct SetSdrWhiteLevel {
    header: DISPLAYCONFIG_DEVICE_INFO_HEADER,
    sdr_white_level: u32,
    final_value: u8,
    _pad: [u8; 3],
}

fn set_sdr_brightness(adapter_id: LUID, target_id: u32, pct: u32) -> bool {
    // SDRWhiteLevel uses the same units as the GET call (1000 = 80 nits). Map 0..=100% to
    // 1000..=6000 (80..480 nits), the exact inverse of `get_sdr_brightness`.
    let sdr_white_level = 1000 + pct.min(100) * 50;
    let mut packet = SetSdrWhiteLevel {
        header: DISPLAYCONFIG_DEVICE_INFO_HEADER {
            r#type: DISPLAYCONFIG_DEVICE_INFO_TYPE(-18), // DISPLAYCONFIG_DEVICE_INFO_SET_SDR_WHITE_LEVEL
            size: size_of::<SetSdrWhiteLevel>() as u32,
            adapterId: adapter_id,
            id: target_id,
        },
        sdr_white_level,
        final_value: 1,
        _pad: [0; 3],
    };
    unsafe { DisplayConfigSetDeviceInfo(&mut packet.header) == 0 }
}

pub fn enum_hmonitors() -> Vec<(HMONITOR, String, RECT)> {
    unsafe extern "system" fn cb(hm: HMONITOR, _: HDC, _: *mut RECT, lp: LPARAM) -> BOOL {
        let v = unsafe { &mut *(lp.0 as *mut Vec<(HMONITOR, String, RECT)>) };
        let mut mi = MONITORINFOEXW::default();
        mi.monitorInfo.cbSize = size_of::<MONITORINFOEXW>() as u32;
        if unsafe { GetMonitorInfoW(hm, &mut mi as *mut _ as *mut MONITORINFO).as_bool() } {
            v.push((hm, wide_str(&mi.szDevice), mi.monitorInfo.rcMonitor));
        }
        TRUE
    }
    let mut v = Vec::new();
    unsafe {
        let _ = EnumDisplayMonitors(None, None, Some(cb), LPARAM(&mut v as *mut _ as isize));
    }
    v
}

// --- WMI backend for internal laptop screens ---

struct Wmi {
    svc: IWbemServices,
    path: BSTR,
    params: IWbemClassObject,
}

impl Wmi {
    fn connect() -> Option<Self> {
        unsafe {
            let loc: IWbemLocator =
                CoCreateInstance(&WbemLocator, None, CLSCTX_INPROC_SERVER).ok()?;
            let empty = BSTR::new();
            let svc = loc
                .ConnectServer(
                    &BSTR::from("ROOT\\WMI"),
                    &empty,
                    &empty,
                    &empty,
                    0,
                    &empty,
                    None,
                )
                .ok()?;
            CoSetProxyBlanket(
                &svc,
                10, // RPC_C_AUTHN_WINNT
                0,  // RPC_C_AUTHZ_NONE
                PCWSTR::null(),
                RPC_C_AUTHN_LEVEL_CALL,
                RPC_C_IMP_LEVEL_IMPERSONATE,
                None,
                EOAC_NONE,
            )
            .ok()?;

            let inst = wmi_first(
                &svc,
                "SELECT __PATH FROM WmiMonitorBrightnessMethods WHERE Active=TRUE",
            )?;
            let mut v = VARIANT::default();
            inst.Get(w!("__PATH"), 0, &mut v, None, None).ok()?;
            let path = BSTR::try_from(&v).ok()?;

            let mut class = None;
            svc.GetObject(
                &BSTR::from("WmiMonitorBrightnessMethods"),
                WBEM_GENERIC_FLAG_TYPE(0),
                None,
                Some(&mut class),
                None,
            )
            .ok()?;
            let mut sig = None;
            class?
                .GetMethod(w!("WmiSetBrightness"), 0, &mut sig, std::ptr::null_mut())
                .ok()?;
            let params = sig?.SpawnInstance(0).ok()?;
            params.Put(w!("Timeout"), 0, &VARIANT::from(1i32), 0).ok()?;
            Some(Self { svc, path, params })
        }
    }

    fn get(&self) -> Option<u32> {
        unsafe {
            let o = wmi_first(
                &self.svc,
                "SELECT CurrentBrightness FROM WmiMonitorBrightness WHERE Active=TRUE",
            )?;
            let mut v = VARIANT::default();
            o.Get(w!("CurrentBrightness"), 0, &mut v, None, None).ok()?;
            u32::try_from(&v).ok().map(|b| b.min(100))
        }
    }

    fn set(&self, pct: u32) {
        unsafe {
            if self
                .params
                .Put(w!("Brightness"), 0, &VARIANT::from(pct.min(100) as u8), 0)
                .is_ok()
            {
                let _ = self.svc.ExecMethod(
                    &self.path,
                    &BSTR::from("WmiSetBrightness"),
                    WBEM_GENERIC_FLAG_TYPE(0),
                    None,
                    &self.params,
                    None,
                    None,
                );
            }
        }
    }
}

fn wmi_first(svc: &IWbemServices, wql: &str) -> Option<IWbemClassObject> {
    unsafe {
        let e = svc
            .ExecQuery(
                &BSTR::from("WQL"),
                &BSTR::from(wql),
                WBEM_FLAG_FORWARD_ONLY | WBEM_FLAG_RETURN_IMMEDIATELY,
                None,
            )
            .ok()?;
        let mut objs = [None];
        let mut n = 0u32;
        e.Next(WBEM_INFINITE, &mut objs, &mut n).ok().ok()?;
        objs[0].take()
    }
}
