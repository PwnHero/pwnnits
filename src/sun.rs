//! Pure-Rust local time and NOAA solar event calculator (Dawn, Sunrise, Solar Noon, Sunset, Dusk).

use crate::config::SunEvent;
use windows::Win32::Foundation::SYSTEMTIME;
use windows::Win32::System::SystemInformation::GetLocalTime;
use windows::Win32::System::Time::{GetTimeZoneInformation, TIME_ZONE_INFORMATION};

#[derive(Debug, Clone, Copy)]
pub struct LocalNow {
    pub year: i32,
    pub month: u32,
    pub day: u32,
    pub hour: u32,
    pub minute: u32,
    /// Minutes since local midnight (0..1440)
    pub minutes_of_day: f64,
    /// UTC offset in minutes (e.g., UTC+4 = +240, UTC-5 = -300)
    pub tz_offset_minutes: i32,
}

pub fn local_now() -> LocalNow {
    unsafe {
        let st: SYSTEMTIME = GetLocalTime();
        let mut tzi = TIME_ZONE_INFORMATION::default();
        let tz_id = GetTimeZoneInformation(&mut tzi);
        // Bias is UTC = local + bias, so local offset = -(Bias + extra)
        let extra = match tz_id {
            1 => tzi.StandardBias,
            2 => tzi.DaylightBias,
            _ => 0,
        };
        let tz_offset_minutes = -(tzi.Bias + extra);
        let minutes_of_day =
            st.wHour as f64 * 60.0 + st.wMinute as f64 + st.wSecond as f64 / 60.0;
        LocalNow {
            year: st.wYear as i32,
            month: st.wMonth as u32,
            day: st.wDay as u32,
            hour: st.wHour as u32,
            minute: st.wMinute as u32,
            minutes_of_day,
            tz_offset_minutes,
        }
    }
}

fn day_of_year(year: i32, month: u32, day: u32) -> i32 {
    let leap = (year % 4 == 0 && year % 100 != 0) || (year % 400 == 0);
    let mdays = [
        31,
        if leap { 29 } else { 28 },
        31,
        30,
        31,
        30,
        31,
        31,
        30,
        31,
        30,
        31,
    ];
    let mut sum = 0i32;
    for m in 0..(month.saturating_sub(1).min(11) as usize) {
        sum += mdays[m];
    }
    sum + day as i32
}

/// Computes local minutes since midnight (0.0..1440.0) for a given solar event
/// using the NOAA solar equations.
pub fn sun_event_minutes(now: LocalNow, lat: f64, lon: f64, event: SunEvent) -> f64 {
    let doy = day_of_year(now.year, now.month, now.day) as f64;
    let gamma = 2.0 * std::f64::consts::PI / 365.0 * (doy - 1.0);

    // Equation of time (minutes)
    let eqtime = 229.18
        * (0.000075
            + 0.001868 * gamma.cos()
            - 0.032077 * gamma.sin()
            - 0.014615 * (2.0 * gamma).cos()
            - 0.040849 * (2.0 * gamma).sin());

    // Solar declination angle (radians)
    let decl = 0.006918
        - 0.399912 * gamma.cos()
        + 0.070257 * gamma.sin()
        - 0.006758 * (2.0 * gamma).cos()
        + 0.000907 * (2.0 * gamma).sin()
        - 0.002697 * (3.0 * gamma).cos()
        + 0.00148 * (3.0 * gamma).sin();

    // Solar noon in local minutes
    let snoon = 720.0 - 4.0 * lon - eqtime + now.tz_offset_minutes as f64;
    if event == SunEvent::SolarNoon {
        return snoon.rem_euclid(1440.0);
    }

    let zenith_deg = match event {
        SunEvent::Sunrise | SunEvent::Sunset => 90.833_f64,
        SunEvent::Dawn | SunEvent::Dusk => 96.0_f64, // Civil twilight
        SunEvent::SolarNoon => 90.0,
    };

    let lat_rad = lat.clamp(-89.0, 89.0).to_radians();
    let cos_ha = (zenith_deg.to_radians().cos() / (lat_rad.cos() * decl.cos()))
        - lat_rad.tan() * decl.tan();
    let ha_deg = cos_ha.clamp(-1.0, 1.0).acos().to_degrees();

    let mins = match event {
        SunEvent::Dawn | SunEvent::Sunrise => snoon - 4.0 * ha_deg,
        SunEvent::Sunset | SunEvent::Dusk => snoon + 4.0 * ha_deg,
        SunEvent::SolarNoon => snoon,
    };
    mins.rem_euclid(1440.0)
}

pub fn format_minutes(mins: f64) -> String {
    let total = (mins.round() as i32).rem_euclid(1440);
    format!("{:02}:{:02}", total / 60, total % 60)
}
