//! Linux audio without a sound server: ALSA's PCM devices (`/dev/snd`),
//! through the kernel's own ioctls. No libasound. Used when neither
//! PulseAudio nor PipeWire answers.

use std::fs::File;
use std::os::fd::AsRawFd;
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};

use crate::alsaproto::{self as proto, HwParams, Transfer};

unsafe extern "C" {
    fn ioctl(fd: i32, request: u64, ...) -> i32;
}
const O_NONBLOCK: i32 = 0x800;
const EAGAIN: i32 = 11;

/// An open stereo output refilled in blocks of `len` frames.
pub struct Device {
    file: File,
    /// Frames of 32-bit samples instead of 16.
    wide: bool,
    rate: proto::Resampler,
    block: Vec<i16>,
    /// In the device's rate and format, and how much of it has gone out.
    ready: Vec<u8>,
    sent: usize,
    broken: bool,
}

/// Playback devices, the most likely first: those of `ALSA_CARD`, then
/// analogue and digital outputs, HDMI (often a silent monitor) at the end.
fn devices() -> Vec<PathBuf> {
    let wanted: Option<u32> = std::env::var("ALSA_CARD").ok().and_then(|v| v.parse().ok());
    let mut v: Vec<(u32, u32)> = std::fs::read_dir("/dev/snd")
        .map(|d| {
            d.flatten()
                .filter_map(|e| proto::playback_device(e.file_name().to_str()?))
                .collect()
        })
        .unwrap_or_default();
    v.sort_by_key(|&(card, dev)| {
        let info = std::fs::read_to_string(format!("/proc/asound/card{card}/pcm{dev}p/info"))
            .unwrap_or_default();
        (
            wanted.is_some_and(|w| w != card),
            info.contains("HDMI") || info.contains("DisplayPort"),
            card,
            dev,
        )
    });
    v.into_iter()
        .map(|(c, d)| format!("/dev/snd/pcmC{c}D{d}p").into())
        .collect()
}

impl Device {
    pub fn open(rate: u32, _count: usize, len: usize) -> Option<Device> {
        devices().iter().find_map(|p| Device::open_at(p, rate, len))
    }

    fn open_at(path: &Path, rate: u32, len: usize) -> Option<Device> {
        // Non-blocking: a device in use says so at once.
        let file = std::fs::OpenOptions::new()
            .read(true)
            .write(true)
            .custom_flags(O_NONBLOCK)
            .open(path)
            .ok()?;
        let fd = file.as_raw_fd();
        for (hz, wide, roomy) in proto::choices(rate) {
            let mut p = HwParams::request(hz, wide, roomy);
            // SAFETY: the struct is the kernel's (its size is checked when
            // compiling); the descriptor is open.
            let ok = unsafe {
                ioctl(fd, proto::HW_PARAMS, &mut p as *mut HwParams) >= 0
                    && ioctl(fd, proto::PREPARE) >= 0
            };
            if ok {
                return Some(Device {
                    file,
                    wide,
                    rate: proto::Resampler::new(rate, hz),
                    block: vec![0; len * 2],
                    ready: Vec::new(),
                    sent: 0,
                    broken: false,
                });
            }
        }
        None
    }

    /// Writes blocks filled by `fill` until the device is full. Returns how
    /// many. If the device goes away the game goes on, silent.
    pub fn pump(&mut self, mut fill: impl FnMut(&mut [i16])) -> usize {
        let frame = if self.wide { 8 } else { 4 };
        let (mut blocks, mut tries) = (0, 0);
        while !self.broken {
            if self.sent == self.ready.len() {
                fill(&mut self.block);
                blocks += 1;
                self.ready.clear();
                self.sent = 0;
                self.rate.run(&self.block, self.wide, &mut self.ready);
                continue;
            }
            let left = &self.ready[self.sent..];
            let mut t = Transfer {
                result: 0,
                buf: left.as_ptr(),
                frames: (left.len() / frame) as u64,
            };
            let fd = self.file.as_raw_fd();
            // SAFETY: `left` holds that many frames for the whole call.
            let r = unsafe { ioctl(fd, proto::WRITEI, &mut t as *mut Transfer) };
            if r >= 0 {
                self.sent += (t.result.max(0) as usize) * frame;
                tries = 0;
                if t.result > 0 {
                    continue;
                }
                break;
            }
            if std::io::Error::last_os_error().raw_os_error() == Some(EAGAIN) {
                break; // full
            }
            // It ran dry (or the machine slept): start again.
            tries += 1;
            self.broken = tries > 3 || unsafe { ioctl(fd, proto::PREPARE) } < 0;
        }
        blocks
    }
}
