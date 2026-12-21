use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::ffi::c_void;
use std::fs;
use std::path::PathBuf;
use windows::core::{PCWSTR, w};
use windows::Win32::System::LibraryLoader::GetModuleFileNameW;
use windows::Win32::System::Registry::{
    HKEY_CURRENT_USER, REG_SZ, RRF_RT_REG_SZ, RegDeleteKeyValueW, RegGetValueW, RegSetKeyValueW,
};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    MOD_ALT, MOD_CONTROL, MOD_SHIFT, MOD_WIN, VK_ADD, VK_BACK, VK_DELETE, VK_DIVIDE, VK_DOWN,
    VK_END, VK_F1, VK_F7, VK_F8, VK_F24, VK_HOME, VK_INSERT, VK_LEFT, VK_MULTIPLY, VK_NEXT,
    VK_NUMPAD0, VK_NUMPAD9, VK_OEM_COMMA, VK_OEM_MINUS, VK_OEM_PERIOD, VK_OEM_PLUS, VK_PRIOR,
    VK_RIGHT, VK_SPACE, VK_SUBTRACT, VK_TAB, VK_UP,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum ThemeMode {
    System,
    Dark,
    Light,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum OverlayMode {
    Always,
    ExceptGames,
    Never,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum PowerSignal {
    PowerOff5,
    Standby4,
    Suspend3,
    DpmOff2,
}

impl PowerSignal {
    pub fn vcp_value(self) -> u32 {
        match self {
            PowerSignal::DpmOff2 => 2,
            PowerSignal::Suspend3 => 3,
            PowerSignal::Standby4 => 4,
            PowerSignal::PowerOff5 => 5,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            PowerSignal::PowerOff5 => "Power off (5)",
            PowerSignal::Standby4 => "Standby (4)",
            PowerSignal::Suspend3 => "Suspend (3)",
            PowerSignal::DpmOff2 => "DPM Off (2)",
        }
    }

    pub fn next(self) -> Self {
        match self {
            PowerSignal::PowerOff5 => PowerSignal::Standby4,
            PowerSignal::Standby4 => PowerSignal::Suspend3,
            PowerSignal::Suspend3 => PowerSignal::DpmOff2,
            PowerSignal::DpmOff2 => PowerSignal::PowerOff5,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum TurnOffMode {
    Software,
    Hardware,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum TransitionSpeed {
    Instant,
    Fast,
    Normal,
    Slow,
}

impl TransitionSpeed {
    pub fn label(self) -> &'static str {
        match self {
            TransitionSpeed::Instant => "Instant",
            TransitionSpeed::Fast => "Fast",
            TransitionSpeed::Normal => "Normal",
            TransitionSpeed::Slow => "Slow",
        }
    }

    pub fn next(self) -> Self {
        match self {
            TransitionSpeed::Instant => TransitionSpeed::Fast,
            TransitionSpeed::Fast => TransitionSpeed::Normal,
            TransitionSpeed::Normal => TransitionSpeed::Slow,
            TransitionSpeed::Slow => TransitionSpeed::Instant,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum SunEvent {
    Dawn,
    Sunrise,
    SolarNoon,
    Sunset,
    Dusk,
}

impl SunEvent {
    pub fn label(self) -> &'static str {
        match self {
            SunEvent::Dawn => "Dawn",
            SunEvent::Sunrise => "Sunrise",
            SunEvent::SolarNoon => "Solar Noon",
            SunEvent::Sunset => "Sunset",
            SunEvent::Dusk => "Dusk",
        }
    }

    pub fn next(self) -> Self {
        match self {
            SunEvent::Dawn => SunEvent::Sunrise,
            SunEvent::Sunrise => SunEvent::SolarNoon,
            SunEvent::SolarNoon => SunEvent::Sunset,
            SunEvent::Sunset => SunEvent::Dusk,
            SunEvent::Dusk => SunEvent::Dawn,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub enum ScheduleTrigger {
    FixedTime { hour: u8, minute: u8 },
    Sun(SunEvent),
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TimeRule {
    pub enabled: bool,
    pub trigger: ScheduleTrigger,
    pub brightness: u32,
    #[serde(default)]
    pub per_monitor: HashMap<String, u32>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct IdleConfig {
    pub enabled: bool,
    pub minutes: u32,
    pub seconds: u32,
    pub dim_brightness: u32,
    pub block_fullscreen: bool,
    pub block_media: bool,
}

impl Default for IdleConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            minutes: 5,
            seconds: 0,
            dim_brightness: 10,
            block_fullscreen: true,
            block_media: true,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum HotkeyAction {
    BrightnessUp,
    BrightnessDown,
    SetBrightness,
    ContrastUp,
    ContrastDown,
    CycleProfile,
    ToggleHdr,
    TurnOffDisplays,
}

impl HotkeyAction {
    pub fn label(self) -> &'static str {
        match self {
            HotkeyAction::BrightnessUp => "Increase",
            HotkeyAction::BrightnessDown => "Decrease",
            HotkeyAction::SetBrightness => "Set to %",
            HotkeyAction::ContrastUp => "Contrast +",
            HotkeyAction::ContrastDown => "Contrast -",
            HotkeyAction::CycleProfile => "Next Profile",
            HotkeyAction::ToggleHdr => "Toggle HDR",
            HotkeyAction::TurnOffDisplays => "Turn Off",
        }
    }

    pub fn next(self) -> Self {
        match self {
            HotkeyAction::BrightnessUp => HotkeyAction::BrightnessDown,
            HotkeyAction::BrightnessDown => HotkeyAction::SetBrightness,
            HotkeyAction::SetBrightness => HotkeyAction::ContrastUp,
            HotkeyAction::ContrastUp => HotkeyAction::ContrastDown,
            HotkeyAction::ContrastDown => HotkeyAction::CycleProfile,
            HotkeyAction::CycleProfile => HotkeyAction::ToggleHdr,
            HotkeyAction::ToggleHdr => HotkeyAction::TurnOffDisplays,
            HotkeyAction::TurnOffDisplays => HotkeyAction::BrightnessUp,
        }
    }

    pub fn uses_amount(self) -> bool {
        !matches!(
            self,
            HotkeyAction::TurnOffDisplays | HotkeyAction::CycleProfile | HotkeyAction::ToggleHdr
        )
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct HotkeyEntry {
    pub modifiers: u32,
    pub vk: u32,
    pub action: HotkeyAction,
    /// Delta (for Up/Down) or target % (for SetBrightness)
    pub amount: u32,
    /// None = All displays, Some(monitor_key) = single monitor
    pub target_monitor: Option<String>,
}

impl HotkeyEntry {
    pub fn format_combo(&self) -> String {
        if self.vk == 0 {
            return "None".to_string();
        }
        let mut parts = Vec::new();
        if (self.modifiers & MOD_CONTROL.0) != 0 {
            parts.push("Ctrl".to_string());
        }
        if (self.modifiers & MOD_ALT.0) != 0 {
            parts.push("Alt".to_string());
        }
        if (self.modifiers & MOD_SHIFT.0) != 0 {
            parts.push("Shift".to_string());
        }
        if (self.modifiers & MOD_WIN.0) != 0 {
            parts.push("Win".to_string());
        }
        parts.push(vk_to_name(self.vk));
        parts.join(" + ")
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MonitorUserConfig {
    pub custom_name: Option<String>,
    pub hidden: bool,
    pub order: i32,
    pub skip_auto_apply: bool,
    pub norm_min: u32,
    pub norm_max: u32,
    pub show_contrast: bool,
    pub show_volume: bool,
    pub show_power: bool,
    pub last_brightness: Option<u32>,
    #[serde(default)]
    pub last_hdr_brightness: Option<u32>,
}

impl Default for MonitorUserConfig {
    fn default() -> Self {
        Self {
            custom_name: None,
            hidden: false,
            order: 0,
            skip_auto_apply: false,
            norm_min: 0,
            norm_max: 100,
            show_contrast: false,
            show_volume: false,
            show_power: false,
            last_brightness: None,
            last_hdr_brightness: None,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BrightnessProfile {
    pub name: String,
    pub brightness: u32,
    #[serde(default)]
    pub per_monitor: HashMap<String, u32>,
    #[serde(default)]
    pub per_monitor_contrast: HashMap<String, u32>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct ExperimentalConfig {
    /// DDC/CI VCP 0x60 Input Source quick switcher
    pub input_switch: bool,
    /// Saved brightness/contrast profiles (presets)
    pub profiles_enabled: bool,
    pub profiles: Vec<BrightnessProfile>,
    /// Allow dimming below hardware 0% using capture-excluded software overlay
    pub below_zero_dim: bool,
    /// Maximum extra darkness below 0% (10..=80)
    pub below_zero_max_dark: u32,
    /// Windows HDR toggle & Windows Night Light quick controls
    pub hdr_night_light: bool,
    /// Ambient light sensor auto-brightness (laptops/2-in-1s with ALS)
    pub ambient_sensor: bool,
    pub ambient_min: u32,
    pub ambient_max: u32,
    /// Mirror built-in laptop (WMI) brightness key changes to external DDC/CI displays
    pub wmi_sync: bool,
    /// Command-line automation flags (--set, --offset, --profile, --input, --hdr, etc.)
    pub cli_enabled: bool,
    /// Local MQTT 3.1.1 bridge (Home Assistant / smart home; 100% disabled & offline by default)
    pub mqtt_enabled: bool,
    pub mqtt_broker: String,
    pub mqtt_topic: String,
    pub mqtt_user: String,
    /// Stored encrypted on disk with Windows DPAPI (current-user scope).
    #[serde(with = "dpapi_str")]
    pub mqtt_pass: String,
}

impl Default for ExperimentalConfig {
    fn default() -> Self {
        Self {
            input_switch: false,
            profiles_enabled: false,
            profiles: vec![
                BrightnessProfile {
                    name: "Daylight".into(),
                    brightness: 85,
                    per_monitor: HashMap::new(),
                    per_monitor_contrast: HashMap::new(),
                },
                BrightnessProfile {
                    name: "Gaming".into(),
                    brightness: 100,
                    per_monitor: HashMap::new(),
                    per_monitor_contrast: HashMap::new(),
                },
                BrightnessProfile {
                    name: "Night".into(),
                    brightness: 25,
                    per_monitor: HashMap::new(),
                    per_monitor_contrast: HashMap::new(),
                },
            ],
            below_zero_dim: false,
            below_zero_max_dark: 60,
            hdr_night_light: false,
            ambient_sensor: false,
            ambient_min: 15,
            ambient_max: 100,
            wmi_sync: false,
            cli_enabled: false,
            mqtt_enabled: false,
            mqtt_broker: "127.0.0.1:1883".into(),
            mqtt_topic: "pwnnits".into(),
            mqtt_user: String::new(),
            mqtt_pass: String::new(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct AppConfig {
    // General
    pub apply_at_startup: bool,
    pub disable_on_lock_screen: bool,
    pub theme: ThemeMode,
    /// 0 = Split Eclipse, 1 = Halo Sun, 2 = Solar Disc
    pub tray_icon_style: u8,
    pub enable_ddcci: bool,
    pub enable_wmi: bool,
    pub enable_sdr: bool,
    pub enable_software: bool,
    pub overlay_mode: OverlayMode,
    pub auto_apply_brightness: bool,
    pub theme_update_detection: bool,
    pub power_state_detection: bool,

    // Monitor Settings
    pub update_rate_ms: u32,
    pub hide_inactive_internal: bool,
    pub sdr_replaces_primary: bool,
    pub linked_levels: bool,
    pub monitors: HashMap<String, MonitorUserConfig>,

    // DDC/CI Features
    pub check_current_values: bool,
    pub power_signal: PowerSignal,

    // Time Adjustments & Idle
    pub time_rules: Vec<TimeRule>,
    pub latitude: f64,
    pub longitude: f64,
    pub schedule_per_display: bool,
    pub animate_between_times: bool,
    pub transition_speed: TransitionSpeed,
    pub check_schedule_at_startup: bool,
    pub idle: IdleConfig,

    // Hotkeys & Shortcuts
    pub hotkeys: Vec<HotkeyEntry>,
    pub hotkeys_break_linked: bool,
    pub tray_scroll_enabled: bool,
    pub tray_scroll_amount: u32,
    pub tray_scroll_invert: bool,
    pub turn_off_mode: TurnOffMode,

    // Experimental (all disabled by default for zero overhead)
    pub experimental: ExperimentalConfig,
}

impl Default for AppConfig {
    fn default() -> Self {
        Self {
            apply_at_startup: true,
            disable_on_lock_screen: false,
            theme: ThemeMode::System,
            tray_icon_style: 1,
            enable_ddcci: true,
            enable_wmi: true,
            enable_sdr: true,
            enable_software: true,
            overlay_mode: OverlayMode::ExceptGames,
            auto_apply_brightness: true,
            theme_update_detection: true,
            power_state_detection: true,

            update_rate_ms: 150,
            hide_inactive_internal: false,
            sdr_replaces_primary: true,
            linked_levels: false,
            monitors: HashMap::new(),

            check_current_values: false,
            power_signal: PowerSignal::PowerOff5,

            time_rules: Vec::new(),
            latitude: 40.7128,
            longitude: -74.0060,
            schedule_per_display: false,
            animate_between_times: false,
            transition_speed: TransitionSpeed::Normal,
            check_schedule_at_startup: true,
            idle: IdleConfig::default(),

            hotkeys: vec![
                HotkeyEntry {
                    modifiers: 0,
                    vk: VK_F8.0 as u32,
                    action: HotkeyAction::BrightnessUp,
                    amount: 5,
                    target_monitor: None,
                },
                HotkeyEntry {
                    modifiers: 0,
                    vk: VK_F7.0 as u32,
                    action: HotkeyAction::BrightnessDown,
                    amount: 5,
                    target_monitor: None,
                },
            ],
            hotkeys_break_linked: true,
            tray_scroll_enabled: true,
            tray_scroll_amount: 2,
            tray_scroll_invert: false,
            turn_off_mode: TurnOffMode::Software,
            experimental: ExperimentalConfig::default(),
        }
    }
}

impl AppConfig {
    pub fn config_path() -> PathBuf {
        let base = std::env::var_os("APPDATA")
            .map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from("."));
        base.join("PwnNits").join("config.json")
    }

    pub fn load() -> Self {
        let path = Self::config_path();
        if let Ok(data) = fs::read_to_string(&path) {
            if let Ok(cfg) = serde_json::from_str::<AppConfig>(&data) {
                return cfg;
            }
        }
        Self::default()
    }

    pub fn save(&self) {
        let path = Self::config_path();
        if let Some(parent) = path.parent() {
            let _ = fs::create_dir_all(parent);
        }
        if let Ok(json) = serde_json::to_string_pretty(self) {
            let _ = fs::write(path, json);
        }
    }

    pub fn monitor_cfg(&self, key: &str) -> MonitorUserConfig {
        self.monitors.get(key).cloned().unwrap_or_default()
    }

    pub fn monitor_cfg_mut(&mut self, key: &str) -> &mut MonitorUserConfig {
        self.monitors.entry(key.to_string()).or_default()
    }
}

pub fn vk_to_name(vk: u32) -> String {
    let v = vk as u16;
    match v {
        x if x == VK_UP.0 => "Up".into(),
        x if x == VK_DOWN.0 => "Down".into(),
        x if x == VK_LEFT.0 => "Left".into(),
        x if x == VK_RIGHT.0 => "Right".into(),
        x if x == VK_PRIOR.0 => "PageUp".into(),
        x if x == VK_NEXT.0 => "PageDown".into(),
        x if x == VK_HOME.0 => "Home".into(),
        x if x == VK_END.0 => "End".into(),
        x if x == VK_INSERT.0 => "Insert".into(),
        x if x == VK_DELETE.0 => "Delete".into(),
        x if x == VK_BACK.0 => "Backspace".into(),
        x if x == VK_TAB.0 => "Tab".into(),
        x if x == VK_SPACE.0 => "Space".into(),
        x if x == VK_OEM_PLUS.0 => "=".into(),
        x if x == VK_OEM_MINUS.0 => "-".into(),
        x if x == VK_OEM_COMMA.0 => ",".into(),
        x if x == VK_OEM_PERIOD.0 => ".".into(),
        x if x == VK_ADD.0 => "Num+".into(),
        x if x == VK_SUBTRACT.0 => "Num-".into(),
        x if x == VK_MULTIPLY.0 => "Num*".into(),
        x if x == VK_DIVIDE.0 => "Num/".into(),
        x if (VK_F1.0..=VK_F24.0).contains(&x) => format!("F{}", x - VK_F1.0 + 1),
        x if (VK_NUMPAD0.0..=VK_NUMPAD9.0).contains(&x) => format!("Num{}", x - VK_NUMPAD0.0),
        x if (b'0' as u16..=b'9' as u16).contains(&x) => ((x as u8) as char).to_string(),
        x if (b'A' as u16..=b'Z' as u16).contains(&x) => ((x as u8) as char).to_string(),
        0xBA => ";".into(),
        0xBF => "/".into(),
        0xC0 => "`".into(),
        0xDB => "[".into(),
        0xDC => "\\".into(),
        0xDD => "]".into(),
        0xDE => "'".into(),
        0x13 => "Pause".into(),
        0x91 => "ScrollLock".into(),
        _ => format!("Key(0x{vk:02X})"),
    }
}

pub fn to_wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

const RUN_KEY: PCWSTR = w!("Software\\Microsoft\\Windows\\CurrentVersion\\Run");
const RUN_NAME: PCWSTR = w!("PwnNits");

pub fn is_autostart_enabled() -> bool {
    unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            RUN_KEY,
            RUN_NAME,
            RRF_RT_REG_SZ,
            None,
            None,
            None,
        )
        .is_ok()
    }
}

pub fn set_autostart_enabled(on: bool) {
    unsafe {
        if !on {
            let _ = RegDeleteKeyValueW(HKEY_CURRENT_USER, RUN_KEY, RUN_NAME);
            return;
        }
        let mut buf = [0u16; 1024];
        let n = GetModuleFileNameW(None, &mut buf) as usize;
        if n == 0 {
            return;
        }
        let exe = String::from_utf16_lossy(&buf[..n]);
        let cmd = format!("\"{exe}\" --background");
        let wide = to_wide(&cmd);
        let _ = RegSetKeyValueW(
            HKEY_CURRENT_USER,
            RUN_KEY,
            RUN_NAME,
            REG_SZ.0,
            Some(wide.as_ptr() as *const c_void),
            (wide.len() * 2) as u32,
        );
    }
}

/// Serde helper: encrypts secrets with Windows DPAPI (CurrentUser scope) when saving
/// and decrypts on load. Legacy plaintext values are read transparently and re-encrypted
/// on the next save.
mod dpapi_str {
    use serde::{Deserialize, Deserializer, Serializer};
    use windows::Win32::Foundation::{HLOCAL, LocalFree};
    use windows::Win32::Security::Cryptography::{
        CRYPT_INTEGER_BLOB, CRYPTPROTECT_UI_FORBIDDEN, CryptProtectData, CryptUnprotectData,
    };
    use windows::core::PCWSTR;

    const PREFIX: &str = "dpapi:";

    pub fn serialize<S: Serializer>(v: &str, s: S) -> Result<S::Ok, S::Error> {
        if v.is_empty() {
            return s.serialize_str("");
        }
        match protect(v.as_bytes()) {
            Some(enc) => s.serialize_str(&format!("{PREFIX}{}", to_hex(&enc))),
            // Never persist the secret in plaintext; user will need to re-enter it.
            None => s.serialize_str(""),
        }
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(d: D) -> Result<String, D::Error> {
        let raw = String::deserialize(d)?;
        Ok(match raw.strip_prefix(PREFIX) {
            Some(hex) => from_hex(hex)
                .and_then(|b| unprotect(&b))
                .and_then(|b| String::from_utf8(b).ok())
                .unwrap_or_default(),
            None => raw,
        })
    }

    unsafe fn take_blob(out: &CRYPT_INTEGER_BLOB) -> Vec<u8> {
        unsafe {
            let v = if out.pbData.is_null() {
                Vec::new()
            } else {
                std::slice::from_raw_parts(out.pbData, out.cbData as usize).to_vec()
            };
            if !out.pbData.is_null() {
                let _ = LocalFree(Some(HLOCAL(out.pbData as _)));
            }
            v
        }
    }

    fn protect(data: &[u8]) -> Option<Vec<u8>> {
        unsafe {
            let input = CRYPT_INTEGER_BLOB {
                cbData: data.len() as u32,
                pbData: data.as_ptr() as *mut u8,
            };
            let mut out = CRYPT_INTEGER_BLOB::default();
            CryptProtectData(
                &input,
                PCWSTR::null(),
                None,
                None,
                None,
                CRYPTPROTECT_UI_FORBIDDEN,
                &mut out,
            )
            .ok()?;
            Some(take_blob(&out))
        }
    }

    fn unprotect(data: &[u8]) -> Option<Vec<u8>> {
        unsafe {
            let input = CRYPT_INTEGER_BLOB {
                cbData: data.len() as u32,
                pbData: data.as_ptr() as *mut u8,
            };
            let mut out = CRYPT_INTEGER_BLOB::default();
            CryptUnprotectData(
                &input,
                None,
                None,
                None,
                None,
                CRYPTPROTECT_UI_FORBIDDEN,
                &mut out,
            )
            .ok()?;
            Some(take_blob(&out))
        }
    }

    fn to_hex(b: &[u8]) -> String {
        b.iter().map(|x| format!("{x:02x}")).collect()
    }

    fn from_hex(s: &str) -> Option<Vec<u8>> {
        if s.len() % 2 != 0 {
            return None;
        }
        (0..s.len())
            .step_by(2)
            .map(|i| u8::from_str_radix(s.get(i..i + 2)?, 16).ok())
            .collect()
    }
}
