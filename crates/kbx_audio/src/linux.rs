//! Linux: the sound server if there is one, else the sound card itself.

#[path = "alsa.rs"]
mod alsa;
#[path = "pulse.rs"]
mod pulse;

pub enum Device {
    Pulse(pulse::Device),
    Alsa(alsa::Device),
}

impl Device {
    pub fn open(rate: u32, count: usize, len: usize) -> Option<Device> {
        pulse::Device::open(rate, count, len)
            .map(Device::Pulse)
            .or_else(|| alsa::Device::open(rate, count, len).map(Device::Alsa))
    }

    pub fn name(&self) -> &'static str {
        match self {
            Device::Pulse(_) => "PulseAudio / PipeWire",
            Device::Alsa(_) => "ALSA",
        }
    }

    pub fn pump(&mut self, fill: impl FnMut(&mut [i16])) -> usize {
        match self {
            Device::Pulse(d) => d.pump(fill),
            Device::Alsa(d) => d.pump(fill),
        }
    }
}
