//! The part of the kernel's PCM interface (`sound/asound.h`) Kebitx needs:
//! layouts and numbers only, checked when compiling and tested everywhere.

/// `struct snd_pcm_hw_params` on 64-bit Linux.
#[repr(C)]
pub struct HwParams {
    flags: u32,
    masks: [[u32; 8]; 3],
    reserved_masks: [[u32; 8]; 5],
    intervals: [Interval; 12],
    reserved_intervals: [Interval; 9],
    /// Which parameters to look at: all.
    asked: u32,
    changed: u32,
    info: u32,
    msbits: u32,
    rate_num: u32,
    rate_den: u32,
    fifo: u64,
    reserved: [u8; 64],
}

/// A range of values, both ends allowed unless a flag says otherwise.
#[repr(C)]
#[derive(Clone, Copy)]
struct Interval {
    min: u32,
    max: u32,
    /// Bits: open minimum, open maximum, whole numbers only, empty.
    flags: u32,
}

/// `struct snd_xferi`.
#[repr(C)]
pub struct Transfer {
    pub result: i64,
    pub buf: *const u8,
    pub frames: u64,
}

const _: () = assert!(size_of::<HwParams>() == 608 && size_of::<Transfer>() == 24);

/// ioctl number: direction (1 write, 2 read), size, 'A' and the request.
const fn code(dir: u64, size: usize, nr: u64) -> u64 {
    dir << 30 | (size as u64) << 16 | (b'A' as u64) << 8 | nr
}
pub const HW_PARAMS: u64 = code(3, size_of::<HwParams>(), 0x11);
pub const PREPARE: u64 = code(0, 0, 0x40);
pub const WRITEI: u64 = code(1, size_of::<Transfer>(), 0x50);

// Positions in `masks` and `intervals`.
const ACCESS: usize = 0;
const FORMAT: usize = 1;
const SUBFORMAT: usize = 2;
const CHANNELS: usize = 2;
const RATE: usize = 3;
const PERIOD_SIZE: usize = 5;
const PERIODS: usize = 7;
const BUFFER_SIZE: usize = 9;
const RW_INTERLEAVED: u32 = 3;
const S16_LE: u32 = 2;
const S32_LE: u32 = 10;

impl HwParams {
    /// Stereo at `rate`; `roomy` accepts a longer delay (up to ~0.2 s).
    pub fn request(rate: u32, wide: bool, roomy: bool) -> HwParams {
        let any = Interval {
            min: 0,
            max: u32::MAX,
            flags: 0,
        };
        let mut p = HwParams {
            flags: 0,
            masks: [[u32::MAX; 8]; 3],
            reserved_masks: [[u32::MAX; 8]; 5],
            intervals: [any; 12],
            reserved_intervals: [any; 9],
            asked: u32::MAX,
            changed: 0,
            info: u32::MAX,
            msbits: 0,
            rate_num: 0,
            rate_den: 0,
            fifo: 0,
            reserved: [0; 64],
        };
        let only = |bit: u32| {
            let mut m = [0; 8];
            m[(bit / 32) as usize] = 1 << (bit % 32);
            m
        };
        p.masks[ACCESS] = only(RW_INTERLEAVED);
        p.masks[FORMAT] = only(if wide { S32_LE } else { S16_LE });
        p.masks[SUBFORMAT] = only(0);
        let range = |min, max| Interval { min, max, flags: 4 };
        p.intervals[CHANNELS] = range(2, 2);
        p.intervals[RATE] = range(rate, rate);
        p.intervals[PERIOD_SIZE] = range(64, if roomy { 4096 } else { 1024 });
        p.intervals[PERIODS] = range(2, 64);
        p.intervals[BUFFER_SIZE] = range(512, if roomy { 8192 } else { 2048 });
        p
    }
}

/// What to ask a device for, best first: (rate, 32-bit samples, long delay).
pub fn choices(rate: u32) -> impl Iterator<Item = (u32, bool, bool)> {
    [false, true].into_iter().flat_map(move |roomy| {
        [rate, 48_000, 96_000]
            .into_iter()
            .flat_map(move |hz| [false, true].map(|wide| (hz, wide, roomy)))
    })
}

/// `pcmC0D3p` -> card 0, device 3. Capture devices end in `c`.
pub fn playback_device(name: &str) -> Option<(u32, u32)> {
    let (card, dev) = name
        .strip_prefix("pcmC")?
        .strip_suffix('p')?
        .split_once('D')?;
    Some((card.parse().ok()?, dev.parse().ok()?))
}

/// Stereo from one rate to another, straight lines between samples: many
/// devices only run at 48000 Hz. (One pass over ~50,000 samples a second:
/// nothing a frame would notice.)
pub struct Resampler {
    /// Input frames per output frame, 32.32 fixed point.
    step: u64,
    /// Place of the next output frame after `last`.
    at: u64,
    last: [i16; 2],
}

impl Resampler {
    pub fn new(from: u32, to: u32) -> Resampler {
        Resampler {
            step: ((from as u64) << 32) / to as u64,
            at: 1 << 32,
            last: [0; 2],
        }
    }

    /// Appends `frames` (interleaved) as little-endian samples.
    pub fn run(&mut self, frames: &[i16], wide: bool, out: &mut Vec<u8>) {
        let n = (frames.len() / 2) as u64;
        // Frame 0 is the last one of the previous call.
        while self.at >> 32 <= n {
            let i = (self.at >> 32) as usize;
            let t = (self.at >> 16 & 0xFFFF) as i64;
            if i as u64 == n && t != 0 {
                break; // the next frame is in the next block
            }
            for c in 0..2 {
                let get = |i: usize| if i == 0 { self.last[c] } else { frames[i * 2 - 2 + c] } as i64;
                let (a, b) = (get(i), if t == 0 { 0 } else { get(i + 1) });
                // 16 more bits than a sample.
                let v = if t == 0 {
                    a << 16
                } else {
                    (a << 16) + (b - a) * t
                };
                if wide {
                    out.extend_from_slice(&(v as i32).to_le_bytes());
                } else {
                    out.extend_from_slice(&((v >> 16) as i16).to_le_bytes());
                }
            }
            self.at += self.step;
        }
        self.at -= n << 32;
        if n > 0 {
            self.last = [frames[frames.len() - 2], frames[frames.len() - 1]];
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::mem::offset_of;

    #[test]
    fn layout_is_the_kernels() {
        // Checked against <sound/asound.h> with a C compiler.
        assert_eq!(HW_PARAMS, 0xC260_4111);
        assert_eq!(PREPARE, 0x4140);
        assert_eq!(WRITEI, 0x4018_4150);
        assert_eq!(
            [
                offset_of!(HwParams, intervals),
                offset_of!(HwParams, asked),
                offset_of!(HwParams, fifo)
            ],
            [260, 512, 536]
        );
        let p = HwParams::request(48_000, true, false);
        assert_eq!(p.masks[FORMAT][0], 1 << 10);
        assert_eq!(
            (p.intervals[RATE].min, p.intervals[RATE].max),
            (48_000, 48_000)
        );
        assert_eq!(choices(44_100).next(), Some((44_100, false, false)));
        assert_eq!(choices(44_100).count(), 12);
        assert_eq!(playback_device("pcmC1D10p"), Some((1, 10)));
        assert_eq!(playback_device("pcmC1D0c"), None);
        assert_eq!(playback_device("controlC0"), None);
    }

    #[test]
    fn resampling_keeps_pitch_and_level() {
        let tone: Vec<i16> = (0..44_100)
            .flat_map(|i| {
                let v =
                    ((i as f32 * 441.0 * std::f32::consts::TAU / 44_100.0).sin() * 10_000.0) as i16;
                [v, -v]
            })
            .collect();
        let run = |to: u32, wide: bool| {
            let mut r = Resampler::new(44_100, to);
            let mut out = Vec::new();
            tone.chunks(512).for_each(|b| r.run(b, wide, &mut out));
            out
        };
        // The same rate changes nothing.
        let same: Vec<u8> = tone.iter().flat_map(|s| s.to_le_bytes()).collect();
        assert!(run(44_100, false) == same);
        let out: Vec<i16> = run(48_000, false)
            .chunks_exact(4)
            .map(|f| i16::from_le_bytes([f[0], f[1]]))
            .collect();
        assert!((47_990..=48_001).contains(&out.len()), "{}", out.len());
        let crossings = out.windows(2).filter(|w| w[0] < 0 && w[1] >= 0).count();
        assert!((439..=442).contains(&crossings), "{crossings} Hz");
        let peak = out.iter().map(|v| v.unsigned_abs()).max().unwrap();
        assert!((9_900..=10_000).contains(&peak), "{peak}");
        assert!(
            out.windows(2)
                .all(|w| (w[1] as i32 - w[0] as i32).abs() < 700),
            "no clicks between blocks"
        );
        assert_eq!(run(48_000, true).len(), out.len() * 8);
    }
}
