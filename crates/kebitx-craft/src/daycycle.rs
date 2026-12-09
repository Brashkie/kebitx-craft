//! Day/night cycle: sun position, sky light level and sky colours.
//!
//! `time` is in days, fraction 0..1: 0.0 sunrise, 0.25 noon, 0.5 sunset,
//! 0.75 midnight.

use kbx_math::Vec3;
use kbx_render::lerp_rgb;

/// Real seconds per in-game day.
pub const DAY_SECONDS: f32 = 600.0;

pub struct Sky {
    /// Multiplier for sky light, 0..=1.
    pub daylight: f32,
    pub zenith: u32,
    pub horizon: u32,
    /// Unit vector towards the sun (the moon is opposite).
    pub sun_dir: Vec3,
    /// Sun height above the horizon, -1..=1.
    pub sun_height: f32,
}

fn smoothstep(e0: f32, e1: f32, x: f32) -> f32 {
    let t = ((x - e0) / (e1 - e0)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

pub fn sky_at(time: f32) -> Sky {
    let angle = time.rem_euclid(1.0) * std::f32::consts::TAU;
    // The sun crosses the sky from east (+X) to west, tilted towards +Z.
    let sun_dir = Vec3::new(angle.cos(), angle.sin(), 0.3).normalize();
    let h = sun_dir.y;

    let day = smoothstep(-0.18, 0.25, h);
    // Moonlight keeps nights playable.
    let daylight = 0.14 + 0.86 * day;

    let zenith = lerp_rgb(0x03050C, 0x4A84D4, day);
    let mut horizon = lerp_rgb(0x0B0F1A, 0xA8C8EC, day);
    // Warm glow while the sun is close to the horizon (peaks just above it).
    let glow = (1.0 - (h - 0.03).abs() / 0.3).clamp(0.0, 1.0);
    let glow = glow * glow * (3.0 - 2.0 * glow);
    horizon = lerp_rgb(horizon, 0xF07A3C, glow * 0.85);
    let zenith = lerp_rgb(zenith, 0x3A4C8C, glow * 0.35);

    Sky { daylight, zenith, horizon, sun_dir, sun_height: h }
}

/// "HH:MM" for a time of day (sunrise = 06:00).
pub fn clock(time: f32) -> String {
    let minutes = ((time.rem_euclid(1.0) * 24.0 + 6.0) % 24.0 * 60.0) as u32;
    format!("{:02}:{:02}", minutes / 60, minutes % 60)
}
