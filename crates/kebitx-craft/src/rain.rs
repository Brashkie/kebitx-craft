//! How the weather looks and sounds around the player: where rain or snow
//! gets to, the drops, and the noise they make. The weather itself is
//! `kbx_life::weather`; the drops are drawn by a C kernel (`c/fall.c`).

use std::collections::HashMap;

use kbx_audio::Sound;
use kbx_jobs::JobPool;
use kbx_math::{Rng, Vec3};
use kbx_native::fall::{Fall, GRID};
use kbx_render::{Camera, Renderer, lerp_rgb};
use kbx_voxel::block::AIR;
use kbx_voxel::chunk::{CHUNK_H, Column};
use kbx_voxel::worldgen::Biome;
use kbx_voxel::{CHUNK_W, World};

use crate::sound::Sfx;

const DROPS: usize = 4096;
/// The pattern of drops repeats after these many blocks: no farther than
/// the grid of heights reaches.
const BOX: [f32; 3] = [30.0, 20.0, 30.0];
const HALF: i32 = GRID as i32 / 2;
/// At this height it snows everywhere (mountain tops have snow).
const SNOW_LINE: i32 = 92;
/// Blocks per second.
const RAIN_SPEED: Vec3 = Vec3::new(1.6, -15.0, 0.5);
const SNOW_SPEED: Vec3 = Vec3::new(0.5, -1.7, 0.2);

pub struct Rain {
    seed: Vec<f32>,
    /// Block of the camera and `World::mesh_version` the rest is for.
    key: Option<([i32; 3], u64)>,
    /// Height under which no rain gets, and no snow, around the camera.
    tops: [Vec<f32>; 2],
    biomes: HashMap<(i32, i32), [Biome; CHUNK_W * CHUNK_W]>,
    /// Seconds: of the fall, since the grid was made, until the next sound.
    time: f64,
    age: f32,
    noise: f32,
    /// How much of the sky near the player lets rain through, 0..1.
    open: f32,
}

impl Rain {
    pub fn new() -> Rain {
        let mut rng = Rng::new(0xD209);
        let mut drops: Vec<[f32; 3]> = (0..DROPS)
            .map(|_| [rng.unit(), rng.unit(), rng.unit()])
            .collect();
        // Neighbours together: the kernel takes 8 at a time, and skips those
        // of a place that is behind the camera.
        let cell = |d: &[f32; 3]| d.map(|v| (v * 8.0) as u32);
        drops.sort_by_key(|d| {
            let [x, y, z] = cell(d);
            (x, if x % 2 == 0 { z } else { 7 - z }, y)
        });
        Rain {
            seed: (0..3)
                .flat_map(|a| drops.iter().map(move |d| d[a]))
                .collect(),
            key: None,
            tops: [vec![0.0; GRID * GRID], vec![0.0; GRID * GRID]],
            biomes: HashMap::new(),
            time: 0.0,
            age: 0.0,
            noise: 0.0,
            open: 0.0,
        }
    }

    /// Looks at the world around `eye` if something may have changed, and
    /// makes the sound. `rain`: 0..1.
    pub fn update(&mut self, world: &World, eye: Vec3, rain: f32, sfx: &Sfx, dt: f32) {
        if rain <= 0.0 {
            self.key = None;
            return;
        }
        self.time += dt as f64;
        self.age += dt;
        let cell = [eye.x, eye.y, eye.z].map(|v| v.floor() as i32);
        let version = world.mesh_version();
        let stale = self
            .key
            .is_none_or(|(c, v)| c != cell || (v != version && self.age > 0.25));
        if stale {
            self.key = Some((cell, version));
            self.age = 0.0;
            self.look(world, cell);
        }
        self.noise -= dt;
        if self.noise <= 0.0 && dt > 0.0 {
            self.noise = kbx_audio::synth::RAIN_SECONDS * 0.5;
            // Under a roof it is still heard, far away.
            sfx.play(
                Sound::Rain,
                rain * (0.12 + 0.88 * self.open)
                    * if self.open > 0.0 || self.rains_near() {
                        1.0
                    } else {
                        0.0
                    },
            );
        }
    }

    fn rains_near(&self) -> bool {
        self.tops[0].iter().any(|&t| t < 1e8)
    }

    fn look(&mut self, world: &World, [ex, ey, ez]: [i32; 3]) {
        const W: i32 = CHUNK_W as i32;
        if self.biomes.len() > 64 {
            self.biomes.clear();
        }
        let (mut near, mut open) = (0, 0);
        for i in 0..GRID * GRID {
            let (x, z) = (ex - HALF + (i % GRID) as i32, ez - HALF + (i / GRID) as i32);
            let (key, lx, lz) = (
                (x.div_euclid(W), z.div_euclid(W)),
                x.rem_euclid(W) as usize,
                z.rem_euclid(W) as usize,
            );
            let top = world.columns.get(&key).map_or(0, |c| {
                (0..CHUNK_H)
                    .rev()
                    .find(|&y| c.blocks[Column::index(lx, y, lz)] != AIR)
                    .map_or(0, |y| y as i32 + 1)
            });
            let biome = self
                .biomes
                .entry(key)
                .or_insert_with(|| world.generator.biomes(key.0, key.1))[lz * CHUNK_W + lx];
            let snow = biome == Biome::Tundra || top >= SNOW_LINE;
            let (rains, snows) = (biome != Biome::Desert && !snow, snow);
            self.tops[0][i] = if rains { top as f32 } else { 1e9 };
            self.tops[1][i] = if snows { top as f32 } else { 1e9 };
            if (x - ex).abs() <= 4 && (z - ez).abs() <= 4 {
                near += 1;
                open += (rains && top <= ey + 1) as i32;
            }
        }
        self.open = open as f32 / near as f32;
    }

    /// Draws what falls. `sky`: the colour of the horizon.
    pub fn draw(&self, r: &mut Renderer, cam: &Camera, rain: f32, sky: u32, pool: &JobPool) {
        let Some((cell, _)) = self.key else { return };
        let eye = [cam.pos.x, cam.pos.y, cam.pos.z];
        let org = [
            (cell[0] - HALF) as f32 - eye[0],
            (cell[2] - HALF) as f32 - eye[2],
        ];
        for (k, speed) in [RAIN_SPEED, SNOW_SPEED].into_iter().enumerate() {
            if self.tops[k].iter().all(|&t| t > 1e8) {
                continue;
            }
            let top: Vec<f32> = self.tops[k].iter().map(|t| t - eye[1]).collect();
            // The pattern stays in the world while the camera moves.
            let v = [speed.x, speed.y, speed.z];
            let shift = std::array::from_fn(|a| {
                ((v[a] as f64 * self.time - eye[a] as f64) / BOX[a] as f64 + 0.5).rem_euclid(1.0)
                    as f32
            });
            let streak = speed * (1.0 / 26.0); // as long as an eye, or a camera, blurs
            let q = match k {
                0 => Fall {
                    step: [streak.x, streak.y, streak.z],
                    width: 0.016,
                    color: lerp_rgb(sky, 0xFFFFFF, 0.30),
                    alpha: 135.0 * rain,
                    ..Fall::default()
                },
                _ => Fall {
                    step: [0.0, -0.065, 0.0],
                    sway: 0.35,
                    phase: (self.time * 0.23).rem_euclid(1.0) as f32,
                    width: 0.065,
                    color: lerp_rgb(sky, 0xFFFFFF, 0.70),
                    alpha: 240.0 * rain,
                    ..Fall::default()
                },
            };
            r.draw_fall(
                cam,
                &Fall {
                    shift,
                    size: BOX,
                    org,
                    ..q
                },
                &top,
                &self.seed,
                pool,
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use kbx_voxel::block::STONE;

    #[test]
    fn rain_stops_at_roofs_and_deserts() {
        let mut w = World::new(1337, 2, None);
        w.headless = true;
        while w.stream(0, 0, 3).pending > 0 {
            std::thread::sleep(std::time::Duration::from_millis(1));
        }
        let ground = w.surface_y(8, 8).unwrap();
        for i in 0..81 {
            w.set_block(4 + i % 9, ground + 8, 4 + i / 9, STONE);
        }
        let mut r = Rain::new();
        let eye = Vec3::new(8.5, ground as f32 + 2.6, 8.5);
        let sfx = Sfx::new(false);
        r.update(&w, eye, 1.0, &sfx, 0.016);
        let top = |r: &Rain, x: i32, z: i32| {
            let i = ((z - 8 + HALF) * GRID as i32 + x - 8 + HALF) as usize;
            r.tops[0][i].min(r.tops[1][i])
        };
        assert_eq!(
            (top(&r, 8, 8), r.open),
            (ground as f32 + 9.0, 0.0),
            "under the roof"
        );
        assert!(top(&r, 0, 8) < ground as f32 + 8.0, "beside it");
        // Each place has one kind of weather at most, and a desert none.
        let g = kbx_voxel::worldgen::WorldGen::new(1337);
        let far = (0..4000)
            .map(|i| (i % 63 - 31, i / 63 - 31))
            .find(|&(x, z)| g.biomes(x, z).iter().all(|&b| b == Biome::Desert))
            .expect("a desert");
        r.look(&w, [far.0 * 16 + 8, 70, far.1 * 16 + 8]);
        let i = HALF as usize * GRID + HALF as usize;
        assert!(r.tops[0][i] > 1e8 && r.tops[1][i] > 1e8);
        assert!((0..GRID * GRID).all(|i| r.tops[0][i] > 1e8 || r.tops[1][i] > 1e8));
    }
}
