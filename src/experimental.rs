//! Opt-in Experimental features (all disabled by default; zero threads, timers,
//! COM objects, or network sockets exist until explicitly enabled by the user):
//!
//! 1. Windows Night Light native toggle (CloudStore registry state)
//! 2. Windows Ambient Light Sensor (lazy `ISensorManager` COM reader)
//! 3. Pure-Rust stdlib MQTT 3.1.1 bridge (Home Assistant / local automation)

use std::io::{Read, Write};
use std::net::{TcpStream, ToSocketAddrs};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};
use windows::core::{PCWSTR, w};
use windows::Win32::Devices::Sensors::{
    ISensor, ISensorManager, SENSOR_DATA_TYPE_LIGHT_LEVEL_LUX, SENSOR_STATE_ACCESS_DENIED,
    SENSOR_STATE_READY, SENSOR_TYPE_AMBIENT_LIGHT, SensorManager,
};
use windows::Win32::Foundation::{HWND, LPARAM, WPARAM};
use windows::Win32::System::Com::{
    CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED, CoCreateInstance, CoInitializeEx,
    CoUninitialize,
};
use windows::Win32::System::Registry::{
    HKEY, HKEY_CURRENT_USER, KEY_READ, KEY_WRITE, REG_BINARY, RRF_RT_REG_BINARY, RegCloseKey,
    RegGetValueW, RegOpenKeyExW, RegSetValueExW,
};
use windows::Win32::System::Diagnostics::Debug::MessageBeep;
use windows::Win32::UI::WindowsAndMessaging::{MB_ICONWARNING, PostMessageW};

// ============================================================================
// 1. Windows Night Light (native CloudStore registry state)
// ============================================================================

const NIGHT_LIGHT_KEY: PCWSTR = w!(
    "Software\\Microsoft\\Windows\\CurrentVersion\\CloudStore\\Store\\DefaultAccount\\Current\\default$windows.data.bluelightreduction.bluelightreductionstate\\windows.data.bluelightreduction.bluelightreductionstate"
);
const NIGHT_LIGHT_VAL: PCWSTR = w!("Data");
const NIGHT_LIGHT_MIN_LEN: usize = 25;

fn read_night_light_blob() -> Option<Vec<u8>> {
    unsafe {
        let mut size = 0u32;
        if RegGetValueW(
            HKEY_CURRENT_USER,
            NIGHT_LIGHT_KEY,
            NIGHT_LIGHT_VAL,
            RRF_RT_REG_BINARY,
            None,
            None,
            Some(&mut size),
        )
        .is_err()
            || (size as usize) < NIGHT_LIGHT_MIN_LEN
            || size > 256
        {
            return None;
        }
        let mut buf = vec![0u8; size as usize];
        if RegGetValueW(
            HKEY_CURRENT_USER,
            NIGHT_LIGHT_KEY,
            NIGHT_LIGHT_VAL,
            RRF_RT_REG_BINARY,
            None,
            Some(buf.as_mut_ptr() as *mut _),
            Some(&mut size),
        )
        .is_err()
        {
            return None;
        }
        buf.truncate(size as usize);
        Some(buf)
    }
}

/// Validates the known manual CloudStore blob layout before we touch it:
/// `43 42 01 00` magic, a 5-byte varint timestamp at bytes 10..15
/// (continuation bit set on bytes 10..14, clear on byte 14), and a known
/// payload length/state marker at bytes 18 and 23..25 (so scheduled or
/// unrecognized layouts are never corrupted).
fn blob_layout_ok(data: &[u8]) -> bool {
    if data.len() < NIGHT_LIGHT_MIN_LEN
        || data[0] != 0x43
        || data[1] != 0x42
        || data[2] != 0x01
        || data[3] != 0x00
        || !data[10..14].iter().all(|b| b & 0x80 != 0)
        || data[14] & 0x80 != 0
    {
        return false;
    }
    let has_on_marker = data[23] == 0x10 && data[24] == 0x00;
    (data[18] == 0x15 && has_on_marker) || (data[18] == 0x13 && !has_on_marker)
}

fn blob_is_on(data: &[u8]) -> bool {
    data[18] == 0x15 && data[23] == 0x10 && data[24] == 0x00
}

/// Increments the little-endian base-128 varint timestamp in bytes 10..15 by one,
/// carrying properly and preserving continuation bits so the encoding stays valid.
fn bump_varint_timestamp(out: &mut [u8]) {
    for b in out.iter_mut().take(15).skip(10) {
        let cont = *b & 0x80;
        let low = *b & 0x7F;
        if low < 0x7F {
            *b = cont | (low + 1);
            return;
        }
        *b = cont; // carry into the next 7-bit group
    }
}

/// Returns `Some(true)` if Windows Night Light is currently active, `Some(false)` if off,
/// or `None` if Windows hasn't initialized the Night Light state blob yet.
pub fn is_night_light_on() -> Option<bool> {
    let data = read_night_light_blob()?;
    if !blob_layout_ok(&data) {
        return None;
    }
    Some(blob_is_on(&data))
}

/// Safely toggles Windows 10/11 Night Light via the native CloudStore state blob.
/// Returns the new state (`Some(true)` = On, `Some(false)` = Off) on success, or `None`
/// if the blob is missing / has an unrecognized layout (never writes in that case).
pub fn toggle_night_light() -> Option<bool> {
    let data = read_night_light_blob()?;
    if !blob_layout_ok(&data) {
        return None;
    }
    let currently_on = blob_is_on(&data);
    let new_on = !currently_on;

    let mut out = if new_on {
        // Turning ON: insert [0x10, 0x00] at byte 23 and set header byte 18 to 0x15
        let mut v = Vec::with_capacity(data.len() + 2);
        v.extend_from_slice(&data[..23]);
        v.push(0x10);
        v.push(0x00);
        v.extend_from_slice(&data[23..]);
        v[18] = 0x15;
        v
    } else {
        // Turning OFF: remove [0x10, 0x00] at bytes 23..25 and set header byte 18 to 0x13
        let mut v = Vec::with_capacity(data.len() - 2);
        v.extend_from_slice(&data[..23]);
        v.extend_from_slice(&data[25..]);
        v[18] = 0x13;
        v
    };

    // Advance the CloudStore timestamp so Windows Shell picks up the change immediately
    bump_varint_timestamp(&mut out);

    unsafe {
        let mut hkey = HKEY::default();
        if RegOpenKeyExW(
            HKEY_CURRENT_USER,
            NIGHT_LIGHT_KEY,
            Some(0),
            KEY_READ | KEY_WRITE,
            &mut hkey,
        )
        .is_err()
        {
            return None;
        }
        let ok = RegSetValueExW(hkey, NIGHT_LIGHT_VAL, Some(0), REG_BINARY, Some(&out)).is_ok();
        let _ = RegCloseKey(hkey);
        if ok { Some(new_on) } else { None }
    }
}

/// Toggles Night Light and gives audible feedback (warning beep) if it failed.
pub fn toggle_night_light_with_feedback() -> Option<bool> {
    let r = toggle_night_light();
    if r.is_none() {
        unsafe {
            let _ = MessageBeep(MB_ICONWARNING);
        }
    }
    r
}

// ============================================================================
// 2. Windows Ambient Light Sensor (Lazy COM ISensorManager)
// ============================================================================

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum SensorStatus {
    Unknown,
    NotFound,
    AccessDenied,
    NotReady,
    Ok,
}

/// How often to re-enumerate sensors when none was found (avoids per-tick COM work).
const SENSOR_RESCAN: Duration = Duration::from_secs(30);

pub struct AmbientSensor {
    com_tried: bool,
    /// True only if *our* CoInitializeEx call succeeded (S_OK/S_FALSE) and must be balanced.
    com_owned: bool,
    mgr: Option<ISensorManager>,
    sensor: Option<ISensor>,
    next_scan: Option<Instant>,
    pub status: SensorStatus,
    pub last_lux: Option<f32>,
    pub last_target_pct: Option<u32>,
}

impl AmbientSensor {
    pub fn new() -> Self {
        Self {
            com_tried: false,
            com_owned: false,
            mgr: None,
            sensor: None,
            next_scan: None,
            status: SensorStatus::Unknown,
            last_lux: None,
            last_target_pct: None,
        }
    }

    pub fn release(&mut self) {
        // COM objects must be released before balancing CoInitializeEx.
        self.sensor = None;
        self.mgr = None;
        if self.com_owned {
            unsafe { CoUninitialize() };
            self.com_owned = false;
        }
        self.com_tried = false;
        self.next_scan = None;
        self.status = SensorStatus::Unknown;
        self.last_lux = None;
        self.last_target_pct = None;
    }

    fn fail(&mut self, status: SensorStatus) -> Option<f32> {
        self.status = status;
        self.last_lux = None;
        None
    }

    /// Reads current ambient light level in Lux from Windows Sensor API.
    /// Lazily initializes COM and ISensorManager ONLY when first called, and caches
    /// the sensor object so subsequent ticks are a single `GetData` call.
    pub fn read_lux(&mut self) -> Option<f32> {
        unsafe {
            if !self.com_tried {
                self.com_tried = true;
                self.com_owned = CoInitializeEx(None, COINIT_APARTMENTTHREADED).is_ok();
            }
            if self.mgr.is_none() {
                self.mgr = CoCreateInstance(&SensorManager, None, CLSCTX_INPROC_SERVER).ok();
                if self.mgr.is_none() {
                    return self.fail(SensorStatus::NotFound);
                }
            }
            if self.sensor.is_none() {
                if self.next_scan.is_some_and(|t| Instant::now() < t) {
                    return self.fail(self.status);
                }
                self.next_scan = Some(Instant::now() + SENSOR_RESCAN);
                let mgr = self.mgr.as_ref()?;
                let found = mgr
                    .GetSensorsByType(&SENSOR_TYPE_AMBIENT_LIGHT)
                    .ok()
                    .and_then(|c| match c.GetCount() {
                        Ok(n) if n > 0 => c.GetAt(0).ok(),
                        _ => None,
                    });
                match found {
                    Some(s) => self.sensor = Some(s),
                    None => return self.fail(SensorStatus::NotFound),
                }
            }
            let sensor = self.sensor.clone()?;
            match sensor.GetState() {
                Ok(st) if st == SENSOR_STATE_READY => {}
                Ok(st) if st == SENSOR_STATE_ACCESS_DENIED => {
                    return self.fail(SensorStatus::AccessDenied);
                }
                Ok(_) => return self.fail(SensorStatus::NotReady),
                Err(_) => {
                    // Sensor probably removed; re-enumerate on next scan window.
                    self.sensor = None;
                    return self.fail(SensorStatus::NotFound);
                }
            }
            let Ok(report) = sensor.GetData() else {
                return self.fail(SensorStatus::NotReady);
            };
            let Ok(val) = report.GetSensorValue(&SENSOR_DATA_TYPE_LIGHT_LEVEL_LUX) else {
                return self.fail(SensorStatus::NotReady);
            };
            let inner = &val.Anonymous.Anonymous;
            let lux = match inner.vt.0 {
                4 => inner.Anonymous.fltVal,        // VT_R4
                5 => inner.Anonymous.dblVal as f32, // VT_R8
                3 => inner.Anonymous.lVal as f32,   // VT_I4
                19 => inner.Anonymous.ulVal as f32, // VT_UI4
                _ => return self.fail(SensorStatus::NotReady),
            };
            if lux.is_finite() && lux >= 0.0 {
                self.status = SensorStatus::Ok;
                self.last_lux = Some(lux);
                Some(lux)
            } else {
                self.fail(SensorStatus::NotReady)
            }
        }
    }

    /// Maps ambient Lux (0..=1500+) to a smooth perceptual brightness percentage
    /// within `[min_pct, max_pct]` using a logarithmic curve.
    pub fn lux_to_pct(lux: f32, min_pct: u32, max_pct: u32) -> u32 {
        let lo = min_pct.min(95) as f32;
        let hi = max_pct.clamp(min_pct.min(95) + 5, 100) as f32;
        // log10(lux + 1) maps 0 lux -> 0.0, 10 lux -> ~1.04, 100 lux -> ~2.0, 1000 lux -> ~3.0
        let norm = ((lux.max(0.0) + 1.0).log10() / 3.0).clamp(0.0, 1.0);
        (lo + (hi - lo) * norm).round().clamp(0.0, 100.0) as u32
    }
}

// ============================================================================
// 3. Minimal Pure-Rust MQTT 3.1.1 Client (Stdlib TcpStream, Zero Crates)
// ============================================================================
//
// All socket I/O happens on the bridge thread only. The UI thread merely drops the
// latest brightness into a coalescing slot (`publish_state`), so it can never block
// on the network and slider drags don't flood the broker.

const MQTT_POLL: Duration = Duration::from_millis(200);
const MQTT_IO_TIMEOUT: Duration = Duration::from_secs(3);
const MQTT_KEEPALIVE_SECS: u16 = 30;
const MQTT_PING_EVERY: Duration = Duration::from_secs(20);
const MQTT_MAX_BACKOFF_MS: u64 = 30_000;

/// Normalizes a user-provided topic prefix (no leading/trailing '/', never empty).
pub fn normalize_topic_prefix(p: &str) -> String {
    let t = p.trim().trim_matches('/');
    if t.is_empty() { "pwnnits".to_string() } else { t.to_string() }
}

/// Unique-per-machine client ID (MQTT 3.1.1 brokers must accept up to 23 chars of [0-9a-zA-Z]).
fn client_id() -> String {
    // Cap hostname to 12 chars so "pwnnits" (7) + host (<=12) + 4-digit pid <= 23 never chops PID.
    let host: String = std::env::var("COMPUTERNAME")
        .unwrap_or_default()
        .chars()
        .filter(|c| c.is_ascii_alphanumeric())
        .take(12)
        .collect();
    format!("pwnnits{host}{:04}", std::process::id() % 10_000)
}

struct Shared {
    stop: AtomicBool,
    pending_state: Mutex<Option<i32>>,
    status: Mutex<String>,
}

impl Shared {
    fn set_status(&self, msg: &str) {
        if let Ok(mut g) = self.status.lock() {
            *g = msg.to_string();
        }
    }
    fn stopped(&self) -> bool {
        self.stop.load(Ordering::Relaxed)
    }
    /// Sleeps up to `ms`, returning early (true) if stop was requested.
    fn sleep(&self, ms: u64) -> bool {
        let end = Instant::now() + Duration::from_millis(ms);
        while Instant::now() < end {
            if self.stopped() {
                return true;
            }
            thread::sleep(Duration::from_millis(100));
        }
        self.stopped()
    }
}

pub struct MqttBridge {
    shared: Arc<Shared>,
    topic_prefix: String,
    broker: String,
    user: String,
    pass: String,
}

impl MqttBridge {
    pub fn start(
        broker: String,
        topic_prefix: String,
        user: String,
        pass: String,
        hwnd: HWND,
        cmd_msg: u32,
    ) -> Self {
        let shared = Arc::new(Shared {
            stop: AtomicBool::new(false),
            pending_state: Mutex::new(None),
            status: Mutex::new("Connecting...".to_string()),
        });
        let topic = normalize_topic_prefix(&topic_prefix);

        let shared_c = Arc::clone(&shared);
        let broker_c = broker.trim().to_string();
        let topic_c = topic.clone();
        let user_c = user.clone();
        let pass_c = pass.clone();
        let hwnd_raw = hwnd.0 as isize;

        let _ = thread::Builder::new()
            .name("pwnnits-mqtt".into())
            .stack_size(256 * 1024)
            .spawn(move || {
                mqtt_loop(
                    &shared_c,
                    &broker_c,
                    &topic_c,
                    &user_c,
                    &pass_c,
                    HWND(hwnd_raw as _),
                    cmd_msg,
                );
            });

        Self {
            shared,
            topic_prefix: topic,
            broker,
            user,
            pass,
        }
    }

    /// True if the running bridge already uses exactly these settings (incl. credentials).
    pub fn matches(&self, broker: &str, topic: &str, user: &str, pass: &str) -> bool {
        self.broker == broker
            && self.topic_prefix == normalize_topic_prefix(topic)
            && self.user == user
            && self.pass == pass
    }

    pub fn status_text(&self) -> String {
        self.shared
            .status
            .lock()
            .map(|s| s.clone())
            .unwrap_or_else(|_| "Offline".into())
    }

    /// Non-blocking: stores the latest value; the bridge thread publishes it (coalesced).
    pub fn publish_state(&self, brightness: i32) {
        if let Ok(mut g) = self.shared.pending_state.lock() {
            *g = Some(brightness);
        }
    }

    pub fn stop(&self) {
        self.shared.stop.store(true, Ordering::Relaxed);
    }
}

impl Drop for MqttBridge {
    fn drop(&mut self) {
        self.stop();
    }
}

fn connect_broker(shared: &Shared, broker: &str) -> Option<TcpStream> {
    let addr = if let Some(rest) = broker.strip_prefix('[') {
        // Bracketed IPv6: "[::1]:1883" or "[::1]"
        if rest.contains("]:") {
            broker.to_string()
        } else {
            format!("{broker}:1883")
        }
    } else if broker.matches(':').count() > 1 {
        // Bare IPv6 literal without brackets, e.g. "::1"
        format!("[{broker}]:1883")
    } else if broker
        .rsplit_once(':')
        .is_some_and(|(_, p)| p.parse::<u16>().is_ok())
    {
        broker.to_string()
    } else {
        format!("{broker}:1883")
    };
    for a in addr.to_socket_addrs().ok()? {
        if shared.stopped() {
            return None;
        }
        if let Ok(s) = TcpStream::connect_timeout(&a, MQTT_IO_TIMEOUT) {
            return Some(s);
        }
    }
    None
}

fn mqtt_loop(
    shared: &Shared,
    broker: &str,
    topic_prefix: &str,
    user: &str,
    pass: &str,
    hwnd: HWND,
    cmd_msg: u32,
) {
    let cid = client_id();
    let mut backoff_ms = 1_000u64;
    while !shared.stopped() {
        shared.set_status(&format!("Connecting to {broker}..."));
        let mut connected = false;
        let res = mqtt_session(
            shared, broker, topic_prefix, &cid, user, pass, hwnd, cmd_msg, &mut connected,
        );
        if shared.stopped() {
            break;
        }
        if connected {
            backoff_ms = 1_000;
        }
        let reason = res.err().unwrap_or_else(|| "Disconnected".into());
        shared.set_status(&format!("{reason} · retrying in {}s", backoff_ms / 1000));
        if shared.sleep(backoff_ms) {
            break;
        }
        backoff_ms = (backoff_ms * 2).min(MQTT_MAX_BACKOFF_MS);
    }
    shared.set_status("Disconnected");
}

#[allow(clippy::too_many_arguments)]
fn mqtt_session(
    shared: &Shared,
    broker: &str,
    topic_prefix: &str,
    client_id: &str,
    user: &str,
    pass: &str,
    hwnd: HWND,
    cmd_msg: u32,
    connected: &mut bool,
) -> Result<(), String> {
    let mut s = connect_broker(shared, broker).ok_or_else(|| format!("Cannot reach {broker}"))?;
    let _ = s.set_nodelay(true);
    let _ = s.set_read_timeout(Some(MQTT_IO_TIMEOUT));
    let _ = s.set_write_timeout(Some(MQTT_IO_TIMEOUT));
    let io = |e: std::io::Error| format!("Connection lost ({e})");

    let avail_topic = format!("{topic_prefix}/availability");
    let state_topic = format!("{topic_prefix}/state");
    let sub_topic = format!("{topic_prefix}/set");

    s.write_all(&encode_connect(
        client_id,
        user,
        pass,
        MQTT_KEEPALIVE_SECS,
        &avail_topic,
        b"offline",
    ))
    .map_err(io)?;
    let mut connack = [0u8; 4];
    s.read_exact(&mut connack).map_err(io)?;
    if connack[0] != 0x20 {
        return Err("Invalid broker response".into());
    }
    match connack[3] {
        0 => {}
        4 | 5 => return Err("Broker rejected credentials".into()),
        2 => return Err("Broker rejected client ID".into()),
        c => return Err(format!("Broker rejected connection (code {c})")),
    }

    s.write_all(&encode_subscribe(1, &sub_topic)).map_err(io)?;
    s.write_all(&encode_publish(&avail_topic, b"online", true)).map_err(io)?;
    *connected = true;
    shared.set_status(&format!("Connected ({sub_topic})"));

    let _ = s.set_read_timeout(Some(MQTT_POLL));
    let mut last_tx = Instant::now();
    let mut ping_sent_at: Option<Instant> = None;
    let mut hdr = [0u8; 1];

    loop {
        if shared.stopped() {
            let _ = s.write_all(&encode_publish(&avail_topic, b"offline", true));
            let _ = s.write_all(&[0xE0, 0x00]); // DISCONNECT (suppresses LWT)
            return Ok(());
        }

        let pending = shared.pending_state.lock().ok().and_then(|mut g| g.take());
        if let Some(v) = pending {
            s.write_all(&encode_publish(&state_topic, v.to_string().as_bytes(), true))
                .map_err(io)?;
            last_tx = Instant::now();
        }

        if let Some(t) = ping_sent_at {
            if t.elapsed() >= MQTT_IO_TIMEOUT * 3 {
                return Err("Keep-alive timeout".into());
            }
        } else if last_tx.elapsed() >= MQTT_PING_EVERY {
            s.write_all(&[0xC0, 0x00]).map_err(io)?; // PINGREQ
            last_tx = Instant::now();
            ping_sent_at = Some(last_tx);
        }

        match s.read(&mut hdr) {
            Ok(0) => return Err("Connection closed by broker".into()),
            Ok(_) => {
                // Rest of the packet should follow promptly; use a longer timeout for it.
                let _ = s.set_read_timeout(Some(MQTT_IO_TIMEOUT));
                let pkt_type = hdr[0] >> 4;
                let rem_len = read_remaining_length(&mut s)
                    .ok_or_else(|| "Malformed packet".to_string())?;
                if rem_len > 8192 {
                    return Err("Packet too large".into());
                }
                let mut body = vec![0u8; rem_len];
                if rem_len > 0 {
                    s.read_exact(&mut body).map_err(io)?;
                }
                let _ = s.set_read_timeout(Some(MQTT_POLL));

                if pkt_type == 13 {
                    // PINGRESP
                    ping_sent_at = None;
                } else if pkt_type == 3 && body.len() >= 2 {
                    // PUBLISH packet
                    let tlen = u16::from_be_bytes([body[0], body[1]]) as usize;
                    let qos = (hdr[0] >> 1) & 0x03;
                    let mut pos = 2 + tlen;
                    if qos > 0 {
                        pos += 2; // packet identifier
                    }
                    if pos <= body.len() {
                        if let Ok(payload) = std::str::from_utf8(&body[pos..]) {
                            post_command(hwnd, cmd_msg, payload.trim());
                        }
                    }
                }
            }
            Err(e)
                if e.kind() == std::io::ErrorKind::WouldBlock
                    || e.kind() == std::io::ErrorKind::TimedOut => {}
            Err(e) => return Err(io(e)),
        }
    }
}

fn post_command(hwnd: HWND, cmd_msg: u32, cmd: &str) {
    if cmd.is_empty() {
        return;
    }
    unsafe {
        let boxed = Box::into_raw(Box::new(cmd.to_string()));
        if PostMessageW(Some(hwnd), cmd_msg, WPARAM(0), LPARAM(boxed as isize)).is_err() {
            drop(Box::from_raw(boxed));
        }
    }
}

fn push_utf8(buf: &mut Vec<u8>, s: &str) {
    let b = &s.as_bytes()[..s.len().min(u16::MAX as usize)];
    buf.extend_from_slice(&(b.len() as u16).to_be_bytes());
    buf.extend_from_slice(b);
}

fn encode_remaining_length(mut len: usize, out: &mut Vec<u8>) {
    loop {
        let mut byte = (len % 128) as u8;
        len /= 128;
        if len > 0 {
            byte |= 0x80;
        }
        out.push(byte);
        if len == 0 {
            break;
        }
    }
}

fn read_remaining_length(s: &mut TcpStream) -> Option<usize> {
    let mut mult = 1usize;
    let mut val = 0usize;
    for _ in 0..4 {
        let mut b = [0u8; 1];
        s.read_exact(&mut b).ok()?;
        val += ((b[0] & 0x7F) as usize) * mult;
        if (b[0] & 0x80) == 0 {
            return Some(val);
        }
        mult *= 128;
    }
    None
}

fn encode_connect(
    client_id: &str,
    user: &str,
    pass: &str,
    keep_alive: u16,
    will_topic: &str,
    will_msg: &[u8],
) -> Vec<u8> {
    // Clean Session + Will (QoS 0, retained)
    let mut flags = 0x02u8 | 0x04 | 0x20;
    if !user.is_empty() {
        flags |= 0x80;
        if !pass.is_empty() {
            flags |= 0x40;
        }
    }
    let mut body = Vec::new();
    push_utf8(&mut body, "MQTT");
    body.push(4); // Protocol level 4 (MQTT 3.1.1)
    body.push(flags);
    body.extend_from_slice(&keep_alive.to_be_bytes());
    push_utf8(&mut body, client_id);
    push_utf8(&mut body, will_topic);
    body.extend_from_slice(&(will_msg.len() as u16).to_be_bytes());
    body.extend_from_slice(will_msg);
    if !user.is_empty() {
        push_utf8(&mut body, user);
        if !pass.is_empty() {
            push_utf8(&mut body, pass);
        }
    }
    let mut pkt = vec![0x10];
    encode_remaining_length(body.len(), &mut pkt);
    pkt.extend_from_slice(&body);
    pkt
}

fn encode_subscribe(pkt_id: u16, topic: &str) -> Vec<u8> {
    let mut body = Vec::new();
    body.extend_from_slice(&pkt_id.to_be_bytes());
    push_utf8(&mut body, topic);
    body.push(0); // QoS 0
    let mut pkt = vec![0x82];
    encode_remaining_length(body.len(), &mut pkt);
    pkt.extend_from_slice(&body);
    pkt
}

fn encode_publish(topic: &str, payload: &[u8], retain: bool) -> Vec<u8> {
    let mut body = Vec::new();
    push_utf8(&mut body, topic);
    body.extend_from_slice(payload);
    let mut pkt = vec![0x30 | retain as u8]; // QoS 0
    encode_remaining_length(body.len(), &mut pkt);
    pkt.extend_from_slice(&body);
    pkt
}
