//! Game sound effects on top of `kbx_audio`: which sound each block makes,
//! footsteps, splashes. Everything is optional: with no audio device (or
//! `--mute`) every call is a no-op.

use kbx_audio::{Audio, Material, Sound};
use kbx_voxel::Block;
use kbx_voxel::block::{self, *};

use crate::player::Player;

/// Blocks walked per footstep.
const STRIDE: f32 = 1.7;

pub fn material_of(b: Block) -> Option<Material> {
    Some(match b {
        STONE | COBBLE | BEDROCK | BRICK | block::MOSSY => Material::Stone,
        DIRT | GRASS => Material::Dirt,
        SAND => Material::Sand,
        _ if block::is_log(b) => Material::Wood,
        PLANKS | CACTUS => Material::Wood,
        GLASS | LAMP => Material::Glass,
        _ if block::is_leaves(b) => Material::Leaves,
        SNOW => Material::Snow,
        _ => return kbx_voxel::custom::get(b).and_then(|c| material_of(c.sounds_like)),
    })
}

pub struct Sfx {
    audio: Option<Audio>,
    walked: f32,
    was_in_water: bool,
}

impl Sfx {
    pub fn new(enabled: bool) -> Sfx {
        let audio = if enabled { Audio::new() } else { None };
        Sfx {
            audio,
            walked: 0.0,
            was_in_water: false,
        }
    }

    pub fn describe(&self) -> String {
        self.audio
            .as_ref()
            .map_or("off (muted, or no audio device)".into(), |a| {
                format!("{} 44.1 kHz stereo, synthesised", a.backend)
            })
    }

    pub fn play(&self, s: Sound, gain: f32) {
        if let Some(a) = &self.audio {
            a.play(s, gain);
        }
    }

    /// A sound at world position `at`, heard by a listener at `ear` facing
    /// `yaw`: quieter with distance, panned to the side it comes from.
    pub fn play_at(&self, s: Sound, at: kbx_math::Vec3, ear: kbx_math::Vec3, yaw: f32) {
        let Some(a) = &self.audio else { return };
        let d = at - ear;
        let dist = d.length();
        let right = kbx_math::Vec3::new(yaw.cos(), 0.0, -yaw.sin());
        let pan = if dist > 0.5 { d.dot(right) / dist } else { 0.0 };
        a.play_panned(s, kbx_audio::falloff(dist), pan);
    }

    pub fn broke(&self, b: Block) {
        if let Some(m) = material_of(b) {
            self.play(Sound::Break(m), 1.0);
        }
    }

    pub fn placed(&self, b: Block) {
        if let Some(m) = material_of(b) {
            self.play(Sound::Place(m), 1.0);
        }
    }

    pub fn set_volume(&self, v: f32) {
        if let Some(a) = &self.audio {
            a.set_volume(v);
        }
    }

    /// Footsteps on the ground below, and a splash when entering water.
    pub fn player(&mut self, p: &Player, below: Block, dt: f32) {
        if p.in_water && !self.was_in_water && p.vel.y < -2.0 {
            self.play(Sound::Splash, 0.8);
        }
        self.was_in_water = p.in_water;
        if !p.on_ground || p.flying || p.in_water {
            self.walked = STRIDE * 0.6; // the first step after landing comes soon
            return;
        }
        self.walked += (p.vel.x * p.vel.x + p.vel.z * p.vel.z).sqrt() * dt;
        if self.walked >= STRIDE {
            self.walked -= STRIDE;
            if let Some(m) = material_of(below) {
                self.play(Sound::Step(m), 1.0);
            }
        }
    }
}

/// Writes every sound of the game, one after another, to a 16-bit mono WAV
/// (`--sound-test FILE.wav`), to listen to the synthesiser without playing.
pub fn write_sound_test(path: &str) -> std::io::Result<usize> {
    let mut pcm: Vec<i16> = Vec::new();
    let gap = vec![0i16; kbx_audio::RATE as usize / 5];
    let sounds = Sound::all();
    for &s in &sounds {
        for v in 0..2 {
            pcm.extend(kbx_audio::synth::render(s, v));
            pcm.extend(&gap);
        }
    }
    let data_len = (pcm.len() * 2) as u32;
    let mut out = Vec::with_capacity(44 + data_len as usize);
    out.extend(b"RIFF");
    out.extend((36 + data_len).to_le_bytes());
    out.extend(b"WAVEfmt ");
    out.extend(16u32.to_le_bytes());
    out.extend(1u16.to_le_bytes()); // PCM
    out.extend(1u16.to_le_bytes()); // mono
    out.extend(kbx_audio::RATE.to_le_bytes());
    out.extend((kbx_audio::RATE * 2).to_le_bytes());
    out.extend(2u16.to_le_bytes());
    out.extend(16u16.to_le_bytes());
    out.extend(b"data");
    out.extend(data_len.to_le_bytes());
    for s in pcm {
        out.extend(s.to_le_bytes());
    }
    std::fs::write(path, out)?;
    Ok(sounds.len())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_world_block_but_air_and_water_has_a_material() {
        for b in (0..=255).filter(|&b| block::is_own(b)) {
            let silent = b == AIR || block::is_water(b);
            assert_eq!(material_of(b).is_none(), silent, "block {b}");
        }
    }
}
