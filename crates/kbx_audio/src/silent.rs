//! Systems without an audio backend yet (Linux): there is never a device,
//! so the game runs silent. The synthesiser and the mixer are portable.

pub enum Device {}

impl Device {
    pub fn open(_rate: u32, _count: usize, _len: usize) -> Option<Device> {
        None
    }

    pub fn pump(&mut self, _fill: impl FnMut(&mut [i16])) -> usize {
        match *self {}
    }
}
