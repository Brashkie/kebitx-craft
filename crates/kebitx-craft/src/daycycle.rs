//! Day/night cycle: sun position, light colours, sky and cloud colours.
//!
//! `time` is in days, fraction 0..1: 0.0 sunrise, 0.25 noon, 0.5 sunset,
//! 0.75 midnight.
//!
//! The Kebitx look comes from coloured light: warm sunlight on lit
//! surfaces, cool skylight in shadows and corners, orange at sunset, blue
//! moonlight at night, and warm amber lamps.

use kbx_math::Vec3;
use kbx_render::vivid::Ambience;
use kbx_render::{Clouds, LightColors, lerp_rgb};

/// Real seconds per in-game day.
pub const DAY_SECONDS: f32 = 600.0;

pub struct Sky {
    pub light: LightColors,
    pub zenith: u32,
    pub horizon: u32,
    pub cloud: u32,
    pub cloud_opacity: f32,
    /// Unit vector towards the sun (the moon is opposite).
    pub sun_dir: Vec3,
    /// Sun height above the horizon, -1..=1.
    pub sun_height: f32,
    /// Directional shade per face for the renderer.
    pub face_shade: [u16; 6],
}

fn smoothstep(e0: f32, e1: f32, x: f32) -> f32 {
    let t = ((x - e0) / (e1 - e0)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

fn mix3(a: [f32; 3], b: [f32; 3], t: f32) -> [f32; 3] {
    std::array::from_fn(|k| a[k] + (b[k] - a[k]) * t)
}

fn to_light(c: [f32; 3]) -> [u32; 3] {
    c.map(|v| v.clamp(0.0, 256.0) as u32)
}

/// `c` with part of its colour gone, and darker: light through clouds.
fn dull(c: u32, rain: f32) -> u32 {
    let grey = ((c >> 16 & 255) * 77 + (c >> 8 & 255) * 150 + (c & 255) * 29) >> 8;
    let grey = (grey * 13 / 16) << 16 | (grey * 14 / 16) << 8 | grey * 15 / 16;
    lerp_rgb(c, lerp_rgb(grey, 0, 0.22), rain * 0.85)
}

/// The sky at a time of day, `rain` (0..1) of it covered.
pub fn sky_at(time: f32, rain: f32) -> Sky {
    let angle = time.rem_euclid(1.0) * std::f32::consts::TAU;
    // The sun crosses the sky from east (+X) to west, tilted towards +Z.
    let sun_dir = Vec3::new(angle.cos(), angle.sin(), 0.3).normalize();
    let h = sun_dir.y;

    let day = smoothstep(-0.18, 0.25, h);
    // Warm glow while the sun is close to the horizon (peaks just above it).
    let glow = (1.0 - (h - 0.03).abs() / 0.3).clamp(0.0, 1.0);
    let glow = glow * glow * (3.0 - 2.0 * glow);

    // Light colours (per channel, 256 = 1.0). Full light = sun + sky.
    let sun_noon = [205.0, 178.0, 132.0];
    let sun_dusk = [250.0, 140.0, 80.0];
    let moon = [34.0, 44.0, 78.0];
    let sky_noon = [46.0, 64.0, 102.0];
    let sky_dusk = [80.0, 62.0, 96.0];
    let sky_night = [14.0, 20.0, 40.0];
    let sun = mix3(moon, mix3(sun_noon, sun_dusk, glow), day);
    let white = (sun[0] + sun[1] + sun[2]) / 3.0;
    let sun = mix3(sun, [white * 0.36, white * 0.38, white * 0.41], rain);
    // What the clouds keep from the sun they scatter, without colour.
    let skyl = mix3(mix3(sky_night, mix3(sky_noon, sky_dusk, glow), day), mix3([14.0, 17.0, 24.0], [84.0, 90.0, 102.0], day), rain);
    let light = LightColors { sun: to_light(sun), sky: to_light(skyl), lamp: [256, 168, 86] };

    let zenith = lerp_rgb(0x03050C, 0x3E7CD0, day);
    let mut horizon = lerp_rgb(0x0B0F1A, 0xA6C9EE, day);
    horizon = lerp_rgb(horizon, 0xF07A3C, glow * 0.85);
    let zenith = lerp_rgb(zenith, 0x3A4C8C, glow * 0.35);

    let mut cloud = lerp_rgb(0x2A3040, 0xF6F8FC, day);
    cloud = lerp_rgb(cloud, 0xF8A878, glow * 0.8);
    let cloud_opacity = 0.55 + 0.35 * day;
    let (zenith, horizon, cloud) = (lerp_rgb(dull(zenith, rain), dull(horizon, rain), rain * 0.5), dull(horizon, rain), dull(cloud, rain));

    // Faces turned towards the light source (sun by day, moon by night)
    // are brighter; the shading turns with the sun over the day.
    let l = if h > -0.05 { sun_dir } else { -sun_dir };
    let normals = [
        Vec3::new(1.0, 0.0, 0.0),
        Vec3::new(-1.0, 0.0, 0.0),
        Vec3::new(0.0, 1.0, 0.0),
        Vec3::new(0.0, -1.0, 0.0),
        Vec3::new(0.0, 0.0, 1.0),
        Vec3::new(0.0, 0.0, -1.0),
    ];
    let face_shade = normals.map(|n| {
        let lambert = n.dot(l).max(0.0);
        // Top faces keep most of the skylight even with a low sun.
        let sky = if n.y > 0.5 { 0.25 } else { 0.0 };
        (150.0 + 106.0 * (lambert + sky).min(1.0) * (1.0 - 0.4 * rain)) as u16
    });

    Sky { light, zenith, horizon, cloud, cloud_opacity, sun_dir, sun_height: h, face_shade }
}

/// The same sky for vivid mode: linear colours, with a much wider range
/// between sun and shadow (the tone curve brings it to the screen).
pub fn ambience_at(time: f32, rain: f32) -> Ambience {
    let sky = sky_at(time, rain);
    let h = sky.sun_height;
    let day = smoothstep(-0.18, 0.25, h);
    let glow = (1.0 - (h - 0.03).abs() / 0.3).clamp(0.0, 1.0);
    let glow = glow * glow * (3.0 - 2.0 * glow);
    // Sun and moon fade at the horizon, so the light changes hands unseen.
    let (sun_dir, sun) = if h > 0.0 {
        let k = smoothstep(0.0, 0.16, h);
        (sky.sun_dir, mix3([1.70, 1.43, 1.04], [2.5, 1.0, 0.34], glow).map(|v| v * k))
    } else {
        let k = smoothstep(0.0, 0.2, -h);
        (-sky.sun_dir, [0.24, 0.33, 0.56].map(|v| v * k))
    };
    let sun = sun.map(|v| v * (1.0 - 0.94 * rain));
    let skyl = mix3([0.055, 0.085, 0.170], mix3([0.24, 0.36, 0.62], [0.27, 0.21, 0.36], glow), day);
    let skyl = mix3(skyl, mix3([0.05, 0.06, 0.085], [0.40, 0.44, 0.52], day), rain);
    let ground = std::array::from_fn(|k| skyl[k] * 0.35 + sun[k] * [0.045, 0.045, 0.03][k]);
    let linear = |c: u32, k: f32| -> [f32; 3] {
        std::array::from_fn(|i| {
            let v = (c >> (16 - 8 * i) & 255) as f32 / 255.0;
            v * v * k
        })
    };
    Ambience {
        sun_dir,
        sun,
        sky: skyl,
        ground,
        lamp: [2.4, 1.25, 0.5],
        horizon: linear(sky.horizon, 0.62),
        zenith: linear(sky.zenith, 0.62),
        glow: if h > 0.0 { mix3([0.55, 0.46, 0.32], [1.5, 0.55, 0.14], glow).map(|v| v * smoothstep(-0.02, 0.1, h)) } else { [0.05, 0.07, 0.12] }.map(|v| v * (1.0 - rain)),
        shafts: 0.30 * smoothstep(0.0, 0.1, h) * (1.0 - 0.6 * smoothstep(0.35, 0.8, h)) * (1.0 - rain),
        exposure: 1.0,
    }
}

/// A tiling cloud layer generated from the Zig fBm kernel.
pub fn cloud_layer(seed: u32) -> Clouds {
    const SIZE: usize = 256;
    let xs: Vec<f32> = (0..SIZE * SIZE).map(|i| (i % SIZE) as f32 / 22.0).collect();
    let zs: Vec<f32> = (0..SIZE * SIZE).map(|i| (i / SIZE) as f32 / 22.0).collect();
    let mut v = vec![0.0f32; SIZE * SIZE];
    kbx_native::noise::fbm2(&xs, &zs, seed ^ 0xC10D, 4, &mut v);
    // Density -> coverage: clear below 0.48, opaque from 0.70 (soft edge between).
    // The layer repeats: near its far edges it turns into what comes before
    // the near ones, so no seam shows.
    let mut tiled = v.clone();
    const BLEND: usize = 48;
    let (px, pz): (Vec<f32>, Vec<f32>) = (
        xs.iter().map(|x| x - SIZE as f32 / 22.0).collect(),
        zs.iter().map(|z| z - SIZE as f32 / 22.0).collect(),
    );
    let mut before = vec![0.0f32; SIZE * SIZE];
    let noise = |xs: &[f32], zs: &[f32], out: &mut [f32]| kbx_native::noise::fbm2(xs, zs, seed ^ 0xC10D, 4, out);
    let fade = |i: usize| smoothstep((SIZE - BLEND) as f32, SIZE as f32, i as f32);
    noise(&px, &zs, &mut before);
    (0..SIZE * SIZE).for_each(|i| tiled[i] += (before[i] - tiled[i]) * fade(i % SIZE));
    noise(&xs, &pz, &mut before);
    let mut corner = vec![0.0f32; SIZE * SIZE];
    noise(&px, &pz, &mut corner);
    (0..SIZE * SIZE).for_each(|i| {
        let above = before[i] + (corner[i] - before[i]) * fade(i % SIZE);
        tiled[i] += (above - tiled[i]) * fade(i / SIZE);
    });
    let coverage = tiled
        .iter()
        .map(|&d| {
            let density = (d * 0.9 + 0.5).clamp(0.0, 1.0);
            (((density - 0.48) / 0.22).clamp(0.0, 1.0) * 255.0) as u8
        })
        .collect();
    Clouds { coverage, size: SIZE, height: 118.0, texel: 5.0, offset: [0.0, 0.0], color: 0xFFFFFF, opacity: 0.8 }
}

/// "HH:MM" for a time of day (sunrise = 06:00).
pub fn clock(time: f32) -> String {
    let minutes = ((time.rem_euclid(1.0) * 24.0 + 6.0) % 24.0 * 60.0) as u32;
    format!("{:02}:{:02}", minutes / 60, minutes % 60)
}
