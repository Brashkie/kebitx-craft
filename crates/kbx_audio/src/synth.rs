//! Every sound of the game, synthesised from code at start-up: filtered
//! noise, envelopes and oscillators. No audio files.

use std::f32::consts::TAU;

use kbx_math::Rng;

pub const RATE: u32 = 44_100;
pub const RAIN_SECONDS: f32 = 1.6;

/// What a block sounds like.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Material {
    Stone,
    Dirt,
    Sand,
    Wood,
    Glass,
    Leaves,
    Snow,
}

impl Material {
    pub const ALL: [Material; 7] = [
        Material::Stone,
        Material::Dirt,
        Material::Sand,
        Material::Wood,
        Material::Glass,
        Material::Leaves,
        Material::Snow,
    ];
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Sound {
    Break(Material),
    Place(Material),
    Step(Material),
    Splash,
    /// A piece of rain without beginning or end: started again every half
    /// of its length (`RAIN_SECONDS`), the pieces join.
    Rain,
    Pickup,
    Click,
    Chat,
    /// The calls of the creatures: mossling, dunehopper, frosthorn, glimmer.
    Critter,
    Yip,
    Horn,
    Chime,
    /// A bird, and a fox or a stag.
    Chirp,
    Bark,
    /// An owl at night: two soft hoots, the second longer.
    Hoot,
}

impl Sound {
    /// Every sound, for building the bank.
    pub fn all() -> Vec<Sound> {
        let mut v = Vec::new();
        for m in Material::ALL {
            v.extend([Sound::Break(m), Sound::Place(m), Sound::Step(m)]);
        }
        v.extend([
            Sound::Splash,
            Sound::Pickup,
            Sound::Click,
            Sound::Chat,
            Sound::Critter,
            Sound::Yip,
            Sound::Horn,
            Sound::Chime,
            Sound::Rain,
            Sound::Chirp,
            Sound::Bark,
            Sound::Hoot,
        ]);
        v
    }
}

/// One-pole low-pass coefficient for a cutoff in Hz.
fn lp_k(hz: f32) -> f32 {
    1.0 - (-TAU * hz / RATE as f32).exp()
}

/// Attack (2 ms) then exponential decay with time constant `tau` seconds.
fn env(t: f32, tau: f32) -> f32 {
    let attack = (t / 0.002).min(1.0);
    attack * (-t / tau).exp()
}

/// Noise burst through a band (high-pass `lo` + low-pass `hi`), optionally
/// chopped into grains (`grain` = probability a 3 ms grain is audible).
fn noise_burst(out: &mut [f32], rng: &mut Rng, lo: f32, hi: f32, tau: f32, grain: f32, gain: f32) {
    let (kl, kh) = (lp_k(lo), lp_k(hi));
    let (mut low, mut band) = (0.0f32, 0.0f32);
    let grain_len = (RATE as f32 * 0.003) as usize;
    let mut on = 1.0;
    for (i, s) in out.iter_mut().enumerate() {
        if grain < 1.0 && i % grain_len == 0 {
            on = if (rng.signed() * 0.5 + 0.5) < grain {
                1.0
            } else {
                0.15
            };
        }
        let x = rng.signed();
        low += kl * (x - low);
        band += kh * ((x - low) - band);
        let t = i as f32 / RATE as f32;
        *s += band * env(t, tau) * on * gain;
    }
}

/// A decaying sine whose pitch glides from `f0` to `f1`.
fn tone(out: &mut [f32], f0: f32, f1: f32, tau: f32, gain: f32) {
    let n = out.len() as f32;
    let mut phase = 0.0f32;
    for (i, s) in out.iter_mut().enumerate() {
        let k = i as f32 / n;
        phase += TAU * (f0 + (f1 - f0) * k) / RATE as f32;
        let t = i as f32 / RATE as f32;
        *s += phase.sin() * env(t, tau) * gain;
    }
}

/// Renders one variant of a sound (variants differ in noise and pitch).
pub fn render(sound: Sound, variant: u32) -> Vec<i16> {
    let mut rng =
        Rng::new(0x9E37_79B9 ^ variant.wrapping_mul(0x85EB_CA6B) ^ (sound_id(sound) << 8));
    let pitch = 1.0 + (variant % 3) as f32 * 0.06 - 0.06;
    let secs = |s: f32| (s * RATE as f32) as usize;
    let (len, volume) = match sound {
        Sound::Break(_) => (secs(0.24), 0.85),
        Sound::Place(_) => (secs(0.14), 0.6),
        Sound::Step(_) => (secs(0.09), 0.32),
        Sound::Splash => (secs(0.5), 0.6),
        Sound::Rain => (secs(RAIN_SECONDS), 0.34),
        Sound::Pickup => (secs(0.12), 0.35),
        Sound::Click => (secs(0.03), 0.3),
        Sound::Chat => (secs(0.16), 0.3),
        Sound::Critter => (secs(0.28), 0.45),
        Sound::Yip => (secs(0.2), 0.4),
        Sound::Horn => (secs(0.9), 0.55),
        Sound::Chime => (secs(0.6), 0.3),
        Sound::Chirp => (secs(0.55), 0.22),
        Sound::Bark => (secs(0.26), 0.4),
        Sound::Hoot => (secs(0.9), 0.45),
    };
    let mut buf = vec![0.0f32; len];
    let b = &mut buf[..];
    match sound {
        Sound::Break(m) | Sound::Place(m) | Sound::Step(m) => {
            // Place and step: shorter, darker versions of the break sound.
            let (t, dark) = match sound {
                Sound::Break(_) => (1.0, 1.0),
                Sound::Place(_) => (0.7, 0.7),
                _ => (0.45, 0.8),
            };
            match m {
                Material::Stone => {
                    noise_burst(
                        b,
                        &mut rng,
                        300.0,
                        3200.0 * dark * pitch,
                        0.05 * t,
                        0.85,
                        1.0,
                    );
                    tone(b, 120.0 * pitch, 80.0, 0.04 * t, 0.6);
                }
                Material::Dirt => {
                    noise_burst(b, &mut rng, 60.0, 900.0 * dark * pitch, 0.055 * t, 0.9, 1.2);
                    tone(b, 85.0 * pitch, 60.0, 0.035 * t, 0.5);
                }
                Material::Sand => {
                    noise_burst(b, &mut rng, 1400.0, 7000.0 * dark, 0.06 * t, 0.55, 1.0)
                }
                Material::Snow => {
                    noise_burst(b, &mut rng, 700.0, 3500.0 * dark, 0.06 * t, 0.6, 0.9)
                }
                Material::Leaves => noise_burst(
                    b,
                    &mut rng,
                    900.0,
                    4500.0 * dark * pitch,
                    0.05 * t,
                    0.4,
                    1.1,
                ),
                Material::Wood => {
                    noise_burst(b, &mut rng, 200.0, 2000.0 * dark, 0.012 * t, 1.0, 0.9);
                    tone(b, 190.0 * pitch, 175.0 * pitch, 0.07 * t, 0.55);
                    tone(b, 430.0 * pitch, 410.0 * pitch, 0.04 * t, 0.3);
                }
                Material::Glass => {
                    noise_burst(b, &mut rng, 2500.0, 9000.0, 0.02 * t, 0.7, 0.5);
                    for (k, f) in [1700.0, 2650.0, 3900.0, 5200.0].iter().enumerate() {
                        let detune = 1.0 + rng.signed() * 0.03;
                        tone(
                            b,
                            f * pitch * detune,
                            f * pitch * detune,
                            (0.12 - 0.02 * k as f32) * t,
                            0.3 * dark,
                        );
                    }
                }
            }
        }
        Sound::Splash => {
            // Falling cut-off "whoosh" plus a few bubbles.
            let (mut low, mut band) = (0.0f32, 0.0f32);
            let n = b.len() as f32;
            for (i, s) in b.iter_mut().enumerate() {
                let k = i as f32 / n;
                let (kl, kh) = (lp_k(150.0), lp_k(3200.0 - 2600.0 * k));
                let x = rng.signed();
                low += kl * (x - low);
                band += kh * ((x - low) - band);
                *s += band * env(i as f32 / RATE as f32, 0.14) * 1.4;
            }
            for _ in 0..4 {
                let start = ((rng.signed() * 0.5 + 0.5) * 0.25 * RATE as f32) as usize;
                let f = 450.0 + (rng.signed() * 0.5 + 0.5) * 500.0;
                let end = (start + secs(0.05)).min(b.len());
                tone(&mut b[start..end], f, f * 1.6, 0.015, 0.25);
            }
        }
        Sound::Chirp => {
            // A few notes that slide, of different heights.
            let mut at = 0;
            for _ in 0..4 {
                let (long, f) = (
                    secs(0.05 + (rng.signed() + 1.0) * 0.03),
                    2600.0 + rng.signed() * 900.0,
                );
                let end = (at + long).min(b.len());
                tone(
                    &mut b[at..end],
                    f * pitch,
                    f * pitch * (1.0 + rng.signed() * 0.35),
                    0.02,
                    0.9,
                );
                at = (end + secs(0.03)).min(b.len());
            }
        }
        Sound::Bark => {
            noise_burst(b, &mut rng, 350.0, 1700.0 * pitch, 0.05, 1.0, 1.0);
            tone(b, 520.0 * pitch, 250.0 * pitch, 0.045, 0.9);
            tone(b, 1040.0 * pitch, 480.0 * pitch, 0.04, 0.35);
        }
        Sound::Hoot => {
            let (one, gap) = (secs(0.24), secs(0.34));
            tone(&mut b[..one], 430.0 * pitch, 395.0 * pitch, 0.16, 0.9);
            tone(&mut b[gap..], 415.0 * pitch, 350.0 * pitch, 0.3, 1.0);
            tone(&mut b[gap..], 830.0 * pitch, 700.0 * pitch, 0.2, 0.12);
            noise_burst(&mut b[gap..], &mut rng, 200.0, 900.0, 0.12, 1.0, 0.25);
        }
        Sound::Rain => {
            // Two layers of noise, the far hiss and the near patter, under a
            // window whose halves add up to one.
            let (mut low, mut hiss, mut near, mut patter) = (0.0f32, 0.0f32, 0.0f32, 0.0f32);
            let n = b.len() as f32;
            for (i, s) in b.iter_mut().enumerate() {
                let x = rng.signed();
                low += lp_k(900.0) * (x - low);
                hiss += lp_k(6500.0) * ((x - low) - hiss);
                if i % 37 == 0 && rng.signed() > 0.82 {
                    patter = 1.0; // a drop close by
                }
                near += lp_k(2600.0) * (rng.signed() * patter - near);
                patter *= 0.994;
                let w = (std::f32::consts::PI * (i as f32 + 0.5) / n).sin();
                *s = (hiss * 0.8 + near * 1.1) * w * w;
            }
        }
        Sound::Pickup => {
            tone(b, 660.0 * pitch, 1320.0 * pitch, 0.05, 0.8);
            tone(b, 1320.0 * pitch, 2640.0 * pitch, 0.03, 0.2);
        }
        Sound::Click => tone(b, 1250.0 * pitch, 1150.0 * pitch, 0.008, 1.0),
        Sound::Chat => {
            let mid = b.len() * 2 / 5;
            tone(&mut b[..mid], 880.0 * pitch, 880.0 * pitch, 0.03, 0.8);
            tone(&mut b[mid..], 1320.0 * pitch, 1320.0 * pitch, 0.04, 0.8);
        }
        Sound::Critter => {
            // A soft two-syllable chirp with vibrato.
            let n = b.len();
            let mut phase = 0.0f32;
            for (i, s) in b.iter_mut().enumerate() {
                let t = i as f32 / RATE as f32;
                let syl = if i < n / 2 {
                    t
                } else {
                    t - n as f32 / 2.0 / RATE as f32
                };
                let f =
                    (520.0 + 380.0 * (syl * 9.0).min(1.0)) * pitch + (t * 40.0 * TAU).sin() * 25.0;
                phase += TAU * f / RATE as f32;
                let e = (syl / 0.015).min(1.0) * (-syl / 0.05).exp();
                *s += (phase.sin() + 0.25 * (2.0 * phase).sin()) * e;
            }
        }
        Sound::Yip => {
            // Two quick rising squeaks, the second higher.
            let mid = b.len() * 2 / 5;
            tone(&mut b[..mid], 1150.0 * pitch, 1900.0 * pitch, 0.03, 0.7);
            tone(&mut b[mid..], 1500.0 * pitch, 2500.0 * pitch, 0.035, 0.9);
        }
        Sound::Horn => {
            // A low, breathy hoot that swells and falls, like a far horn.
            let n = b.len() as f32;
            let (mut phase, mut breath) = (0.0f32, 0.0f32);
            for (i, s) in b.iter_mut().enumerate() {
                let k = i as f32 / n;
                phase +=
                    TAU * (92.0 + 34.0 * (k * std::f32::consts::PI).sin()) * pitch / RATE as f32;
                breath += lp_k(500.0) * (rng.signed() - breath);
                let e = (k / 0.18).min(1.0) * (1.0 - k).powf(1.4);
                *s += (phase.sin()
                    + 0.5 * (2.0 * phase).sin()
                    + 0.22 * (3.0 * phase).sin()
                    + breath * 0.8)
                    * e;
            }
        }
        Sound::Chime => {
            // Three glassy notes overlapping.
            for (k, f) in [1568.0, 2093.0, 2637.0].iter().enumerate() {
                let start = secs(0.09) * k;
                let f = f * pitch * (1.0 + rng.signed() * 0.01);
                tone(&mut b[start..], f, f, 0.11, 0.5);
                tone(&mut b[start..], f * 2.76, f * 2.76, 0.05, 0.12);
            }
        }
    }
    // Normalise to the sound's volume and fade the last 5 ms (no click).
    let peak = buf.iter().fold(0.0f32, |m, s| m.max(s.abs())).max(1e-6);
    let fade = secs(0.005).min(buf.len());
    let n = buf.len();
    buf.iter()
        .enumerate()
        .map(|(i, s)| {
            let tail = if i + fade >= n {
                (n - i) as f32 / fade as f32
            } else {
                1.0
            };
            (s / peak * volume * tail * 32767.0) as i16
        })
        .collect()
}

fn sound_id(s: Sound) -> u32 {
    Sound::all().iter().position(|x| *x == s).unwrap_or(0) as u32
}
