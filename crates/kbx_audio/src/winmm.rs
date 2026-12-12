//! Hand-written FFI to the Windows waveform audio API (`winmm.dll`): one
//! output device, a ring of PCM buffers refilled by the mixer thread.

use std::ffi::c_void;

type HWaveOut = *mut c_void;

const WAVE_MAPPER: u32 = 0xFFFF_FFFF;
const CALLBACK_NULL: u32 = 0;
const WAVE_FORMAT_PCM: u16 = 1;
const WHDR_DONE: u32 = 0x1;
const MMSYSERR_NOERROR: u32 = 0;

#[repr(C)]
struct WaveFormatEx {
    format_tag: u16,
    channels: u16,
    samples_per_sec: u32,
    avg_bytes_per_sec: u32,
    block_align: u16,
    bits_per_sample: u16,
    cb_size: u16,
}

#[repr(C)]
struct WaveHdr {
    data: *mut i16,
    buffer_length: u32,
    bytes_recorded: u32,
    user: usize,
    flags: u32,
    loops: u32,
    next: *mut WaveHdr,
    reserved: usize,
}

#[link(name = "winmm")]
unsafe extern "system" {
    fn waveOutOpen(
        phwo: *mut HWaveOut,
        device: u32,
        fmt: *const WaveFormatEx,
        cb: usize,
        inst: usize,
        flags: u32,
    ) -> u32;
    fn waveOutPrepareHeader(hwo: HWaveOut, hdr: *mut WaveHdr, size: u32) -> u32;
    fn waveOutUnprepareHeader(hwo: HWaveOut, hdr: *mut WaveHdr, size: u32) -> u32;
    fn waveOutWrite(hwo: HWaveOut, hdr: *mut WaveHdr, size: u32) -> u32;
    fn waveOutReset(hwo: HWaveOut) -> u32;
    fn waveOutClose(hwo: HWaveOut) -> u32;
    fn timeBeginPeriod(ms: u32) -> u32;
    fn timeEndPeriod(ms: u32) -> u32;
}

/// An open stereo 16-bit output with `count` buffers of `len` frames
/// (interleaved left, right).
pub struct Device {
    hwo: HWaveOut,
    bufs: Vec<Box<[i16]>>,
    hdrs: Vec<Box<WaveHdr>>,
    queued: Vec<bool>,
}

// The handle is only used from the mixer thread that owns the Device.
unsafe impl Send for Device {}

impl Device {
    pub fn name(&self) -> &'static str {
        "winmm"
    }

    pub fn open(rate: u32, count: usize, len: usize) -> Option<Device> {
        let fmt = WaveFormatEx {
            format_tag: WAVE_FORMAT_PCM,
            channels: 2,
            samples_per_sec: rate,
            avg_bytes_per_sec: rate * 4,
            block_align: 4,
            bits_per_sample: 16,
            cb_size: 0,
        };
        let mut hwo: HWaveOut = std::ptr::null_mut();
        // SAFETY: plain FFI call with valid pointers; no callback.
        if unsafe { waveOutOpen(&mut hwo, WAVE_MAPPER, &fmt, 0, 0, CALLBACK_NULL) }
            != MMSYSERR_NOERROR
        {
            return None;
        }
        // 1 ms timer resolution so the short buffer ring never runs dry.
        unsafe { timeBeginPeriod(1) };
        let mut dev = Device {
            hwo,
            bufs: Vec::new(),
            hdrs: Vec::new(),
            queued: vec![false; count],
        };
        for _ in 0..count {
            let mut buf = vec![0i16; len * 2].into_boxed_slice();
            let mut hdr = Box::new(WaveHdr {
                data: buf.as_mut_ptr(),
                buffer_length: (len * 4) as u32,
                bytes_recorded: 0,
                user: 0,
                flags: 0,
                loops: 0,
                next: std::ptr::null_mut(),
                reserved: 0,
            });
            // SAFETY: the header and its buffer are boxed, so their addresses
            // stay fixed until they are unprepared in Drop.
            if unsafe { waveOutPrepareHeader(hwo, &mut *hdr, size_of::<WaveHdr>() as u32) }
                != MMSYSERR_NOERROR
            {
                return None;
            }
            dev.bufs.push(buf);
            dev.hdrs.push(hdr);
        }
        Some(dev)
    }

    /// Refills every buffer the device has finished playing with `fill`
    /// and queues it again. Returns how many buffers were refilled.
    pub fn pump(&mut self, mut fill: impl FnMut(&mut [i16])) -> usize {
        let mut n = 0;
        for i in 0..self.bufs.len() {
            // The device sets WHDR_DONE from its own thread.
            let flags = unsafe { std::ptr::read_volatile(&self.hdrs[i].flags) };
            if self.queued[i] && flags & WHDR_DONE == 0 {
                continue;
            }
            fill(&mut self.bufs[i]);
            // SAFETY: the buffer is not owned by the device (done or never queued).
            unsafe { waveOutWrite(self.hwo, &mut *self.hdrs[i], size_of::<WaveHdr>() as u32) };
            self.queued[i] = true;
            n += 1;
        }
        n
    }
}

impl Drop for Device {
    fn drop(&mut self) {
        // SAFETY: reset returns every buffer to us before unpreparing.
        unsafe {
            waveOutReset(self.hwo);
            for h in &mut self.hdrs {
                waveOutUnprepareHeader(self.hwo, &mut **h, size_of::<WaveHdr>() as u32);
            }
            waveOutClose(self.hwo);
            timeEndPeriod(1);
        }
    }
}
