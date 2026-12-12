//! Kebitx audio: own synthesiser and mixer over `winmm` (no audio crates,
//! no sound files). A mixer thread keeps a short ring of 16-bit PCM buffers
//! queued; the game only calls `play`.

#[cfg(windows)]
#[path = "winmm.rs"]
mod device;
#[cfg(target_os = "linux")]
#[path = "linux.rs"]
mod device;
pub mod synth;
// Pure protocol code: also built for tests on every system.
#[cfg(any(target_os = "linux", test))]
mod alsaproto;
#[cfg(any(target_os = "linux", test))]
mod pulseproto;

#[cfg(not(any(windows, target_os = "linux")))]
compile_error!("kbx_audio implements Windows (winmm) and Linux (PulseAudio protocol, ALSA).");

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{Arc, Mutex};

pub use synth::{Material, RATE, Sound};

/// Samples per device buffer (~5.8 ms) and buffers queued (~29 ms).
const BUF_LEN: usize = 256;
const BUF_COUNT: usize = 5;
const MAX_VOICES: usize = 32;
const VARIANTS: u32 = 3;

struct Voice {
    data: Arc<[i16]>,
    pos: usize,
    /// Left and right gain, 0..=256.
    gain: [u32; 2],
}

#[derive(Default)]
struct Mixer {
    voices: Vec<Voice>,
    /// 0..=256
    master: u32,
}

impl Mixer {
    /// Sums every voice into the interleaved stereo `out` (saturating) and
    /// drops finished voices.
    fn mix(&mut self, out: &mut [i16]) {
        let mut acc = vec![0i32; out.len()];
        let frames = out.len() / 2;
        for v in &mut self.voices {
            let n = (v.data.len() - v.pos).min(frames);
            mix_voice(
                &mut acc[..2 * n],
                &v.data[v.pos..v.pos + n],
                v.gain[0] as i32,
                v.gain[1] as i32,
            );
            v.pos += n;
        }
        self.voices.retain(|v| v.pos < v.data.len());
        mix_out(out, &acc, self.master as i32);
    }
}

/// Mixing kernel: a mono voice into the interleaved stereo accumulator,
/// `acc[2i] += src[i] * left >> 8`, `acc[2i + 1] += src[i] * right >> 8`.
/// (Rust kept the mixer in language-competition round 5: no challenger won
/// consistently, and it costs ~0.3 us per 5.8 ms buffer.)
pub fn mix_voice(acc: &mut [i32], src: &[i16], left: i32, right: i32) {
    for (a, &s) in acc.chunks_exact_mut(2).zip(src) {
        a[0] += (s as i32 * left) >> 8;
        a[1] += (s as i32 * right) >> 8;
    }
}

/// `out = clamp(acc * master >> 8)` to 16 bits.
pub fn mix_out(out: &mut [i16], acc: &[i32], master: i32) {
    for (o, &a) in out.iter_mut().zip(acc) {
        *o = ((a * master) >> 8).clamp(i16::MIN as i32, i16::MAX as i32) as i16;
    }
}

/// The game's audio output. Dropping it stops the mixer thread.
pub struct Audio {
    /// The sound system that plays.
    pub backend: &'static str,
    mixer: Arc<Mutex<Mixer>>,
    bank: HashMap<Sound, Vec<Arc<[i16]>>>,
    next: AtomicU32,
    stop: Arc<AtomicBool>,
    thread: Option<std::thread::JoinHandle<()>>,
}

impl Audio {
    /// Opens the default output and synthesises the sound bank. `None` if
    /// there is no audio device (the game then runs silent).
    pub fn new() -> Option<Audio> {
        let mut device = device::Device::open(RATE, BUF_COUNT, BUF_LEN)?;
        let backend = device.name();
        let bank = Sound::all()
            .into_iter()
            .map(|s| {
                (
                    s,
                    (0..VARIANTS)
                        .map(|v| Arc::from(synth::render(s, v)))
                        .collect(),
                )
            })
            .collect();
        let mixer = Arc::new(Mutex::new(Mixer {
            voices: Vec::new(),
            master: 256,
        }));
        let stop = Arc::new(AtomicBool::new(false));
        let (m, st) = (Arc::clone(&mixer), Arc::clone(&stop));
        let thread = std::thread::Builder::new()
            .name("kbx-audio".into())
            .spawn(move || {
                while !st.load(Ordering::Relaxed) {
                    device.pump(|buf| m.lock().unwrap().mix(buf));
                    std::thread::sleep(std::time::Duration::from_millis(1));
                }
            })
            .ok()?;
        Some(Audio {
            backend,
            mixer,
            bank,
            next: AtomicU32::new(0),
            stop,
            thread: Some(thread),
        })
    }

    /// Plays a sound at `gain` (0..1), centred; variants rotate so repeats differ.
    pub fn play(&self, sound: Sound, gain: f32) {
        self.play_panned(sound, gain, 0.0);
    }

    /// Plays a sound at `gain` (0..1) and `pan` (-1 = left .. 1 = right).
    pub fn play_panned(&self, sound: Sound, gain: f32, pan: f32) {
        let Some(vars) = self.bank.get(&sound) else {
            return;
        };
        let [l, r] = pan_gains(gain, pan);
        if l == 0 && r == 0 {
            return;
        }
        let gain = [l, r];
        let i = self.next.fetch_add(1, Ordering::Relaxed) as usize % vars.len();
        let mut m = self.mixer.lock().unwrap();
        if m.voices.len() < MAX_VOICES {
            m.voices.push(Voice {
                data: Arc::clone(&vars[i]),
                pos: 0,
                gain,
            });
        }
    }

    /// Master volume, 0..1.
    pub fn set_volume(&self, v: f32) {
        self.mixer.lock().unwrap().master = (v.clamp(0.0, 1.0) * 256.0) as u32;
    }

    pub fn volume(&self) -> f32 {
        self.mixer.lock().unwrap().master as f32 / 256.0
    }
}

impl Drop for Audio {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}

/// Left / right gains (0..=256): the far ear drops to 30% at full pan.
pub fn pan_gains(gain: f32, pan: f32) -> [u32; 2] {
    let (g, p) = (gain.clamp(0.0, 1.0), pan.clamp(-1.0, 1.0));
    let side = |s: f32| (g * (1.0 - 0.7 * s.max(0.0)) * 256.0) as u32;
    [side(p), side(-p)]
}

/// Gain of a sound heard `dist` blocks away (full up to 2 blocks, silent at 24).
pub fn falloff(dist: f32) -> f32 {
    (1.0 - (dist - 2.0).max(0.0) / 22.0).clamp(0.0, 1.0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_sound_is_audible_bounded_and_deterministic() {
        for s in Sound::all() {
            let a = synth::render(s, 0);
            assert!(
                a.len() > 1000 && a.len() < 2 * RATE as usize,
                "{s:?}: {} samples",
                a.len()
            );
            let peak = a.iter().map(|x| x.unsigned_abs()).max().unwrap();
            assert!(peak > 5000, "{s:?} is too quiet ({peak})");
            assert!(a == synth::render(s, 0), "{s:?} is not deterministic");
            assert!(a != synth::render(s, 1), "{s:?} variants are identical");
            // Ends silently (no click when it stops).
            assert!(
                a.last().unwrap().unsigned_abs() < 200,
                "{s:?} ends with a click"
            );
        }
    }

    #[test]
    fn mixer_sums_saturates_and_drops_finished_voices() {
        let loud: Arc<[i16]> = Arc::from(vec![30000i16; 100]);
        let mut m = Mixer {
            voices: Vec::new(),
            master: 256,
        };
        for _ in 0..3 {
            m.voices.push(Voice {
                data: Arc::clone(&loud),
                pos: 0,
                gain: [256, 256],
            });
        }
        // Panned hard right: the left ear gets 30%.
        m.voices.push(Voice {
            data: Arc::from(vec![1000i16; 300]),
            pos: 0,
            gain: pan_gains(1.0, 1.0),
        });
        let mut out = [0i16; 512]; // 256 stereo frames
        m.mix(&mut out);
        assert_eq!(
            (out[0], out[1]),
            (i16::MAX, i16::MAX),
            "saturates instead of wrapping"
        );
        assert_eq!((out[300], out[301]), (296, 1000), "frame 150: panned right");
        assert_eq!(m.voices.len(), 1, "finished voices are dropped");
        m.mix(&mut out);
        assert_eq!(out[87], 1000, "frame 43 is the last one");
        assert_eq!((out[88], out[89]), (0, 0));
        assert!(m.voices.is_empty());
    }

    #[test]
    fn distance_falloff() {
        assert_eq!(falloff(0.0), 1.0);
        assert_eq!(falloff(2.0), 1.0);
        assert!((falloff(13.0) - 0.5).abs() < 1e-6);
        assert_eq!(falloff(30.0), 0.0);
    }
}
