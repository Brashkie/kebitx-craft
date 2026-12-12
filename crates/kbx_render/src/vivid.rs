//! Vivid mode: modern lighting, optional, still all on the CPU.
//!
//! 1. Shadow map: the terrain around the camera seen from the sun, kept from
//!    frame to frame and redrawn only when the sun, the world or the camera
//!    have moved enough.
//! 2. Surfaces: the band rasterizer writes unlit texels, light levels and
//!    which way each pixel faces, instead of colours.
//! 3. Lighting (`c/vivid.c`): each visible pixel once, with sun and shadow,
//!    coloured sky, lamps, moving lights, haze and a filmic tone curve.
//! 4. Water: waves, reflections of the sky and of what is on the screen,
//!    depth colour and glints.
//! 5. Glow: bright light spreads, and the sun draws shafts past the edges of
//!    what covers it. Computed on 8x8 tiles.

use std::ops::Range;

use kbx_jobs::{JobPool, SyncPtr};
use kbx_math::Vec3;
use kbx_native::lightvol::{self, Cells};
use kbx_native::vivid::{Frame, Image, Light, Mirror};
use kbx_voxel::{CHUNK_W, World, block, world::Columns};

use crate::raster::{DrawItem, FreeQuad, TILE, View};
use crate::shadow::{Caster, bounds, cast, cast_free};

/// Texels along a side of the shadow map, and blocks it covers.
const SHADOW_SIZE: usize = 1536;
const SHADOW_SPAN: f32 = 176.0;
/// Blocks the camera may move, and cosine of the angle the sun may, before
/// the map is drawn again (a quarter of a degree).
const SHADOW_SLACK: f32 = 8.0;
const SHADOW_TURN: f32 = 0.999_99;
/// Least seconds between two maps when only the terrain has changed.
const SHADOW_WAIT: f32 = 0.1;
const TEXELS: f32 = SHADOW_SIZE as f32 / SHADOW_SPAN;
/// Moving lights used at once (the nearest).
pub const MAX_LIGHTS: usize = 16;

/// The light of the moment, in linear colours (1 = full white).
#[derive(Clone, Copy, Debug)]
pub struct Ambience {
    /// Towards the sun, or the moon at night.
    pub sun_dir: Vec3,
    pub sun: [f32; 3],
    /// Light from above and from below on surfaces in shadow.
    pub sky: [f32; 3],
    pub ground: [f32; 3],
    pub lamp: [f32; 3],
    pub horizon: [f32; 3],
    pub zenith: [f32; 3],
    /// Colour of the halo around the sun, and strength of its shafts.
    pub glow: [f32; 3],
    pub shafts: f32,
    pub exposure: f32,
}

/// A light that is not part of the terrain.
#[derive(Clone, Copy, Debug)]
pub struct PointLight {
    pub pos: Vec3,
    pub radius: f32,
    pub color: [f32; 3],
}

/// Textures that shine by themselves.
#[inline]
pub(crate) fn emits(tex: u16) -> bool {
    // Past the blocks' textures come the avatars'.
    if tex as usize >= crate::texture::BLOCK_TEXTURES {
        return false;
    }
    let b = (tex / 3) as u8;
    b == block::GLIMMER || block::emission(b) > 0
}

/// What a shadow map was drawn for.
#[derive(Clone, Copy, PartialEq)]
struct ShadowKey {
    centre: Vec3,
    sun: Vec3,
    version: u64,
}

struct Shadow {
    map: Vec<f32>,
    key: Option<ShadowKey>,
    /// `Vivid::time` when it was drawn.
    drawn: f32,
    /// World position (relative to the centre) -> texel column, row, height.
    su: Vec3,
    sv: Vec3,
    /// What moves is drawn over the map anew in every frame: the texels that
    /// were there before, to put them back.
    under: Vec<f32>,
    /// Where they go: first and last column, first and last row.
    moved: Vec<[usize; 4]>,
}

/// Where the light of a moving light arrives.
struct Volume {
    /// The place and radius `light` was made for.
    at: Option<(Vec3, f32)>,
    /// Cell of the light and `World::mesh_version` `cells` is for.
    key: ([i32; 3], u64),
    cells: Cells,
    light: Vec<u16>,
}

pub struct Vivid {
    pub ambience: Ambience,
    pub lights: Vec<PointLight>,
    /// Bodies that cast a shadow but are not drawn: the player's own.
    pub unseen: Vec<FreeQuad>,
    /// One for each of the first of `lights`, after `block_lights`.
    volumes: Vec<Volume>,
    /// Seconds, for the waves.
    pub time: f32,
    shadow: Shadow,
    mat: Vec<u32>,
    water: Vec<f32>,
    water_mat: Vec<u32>,
    bloom: Vec<f32>,
    /// Tiles with any terrain.
    solids: Vec<u8>,
    tables: Tables,
    near: Vec<Light>,
    /// First and last row each of `near` may reach.
    rows: Vec<[f32; 2]>,
    /// Milliseconds spent on the shadow map the last time it was drawn.
    pub shadow_ms: f32,
}

/// By face tag.
struct Tables {
    lambert: [f32; 256],
    bias: [f32; 256],
    up: [f32; 256],
    normals: [f32; 768],
}

/// The buffers the bands of a frame share, each its own rows.
#[derive(Clone, Copy)]
pub struct Buffers {
    pub mat: SyncPtr<u32>,
    pub water: SyncPtr<f32>,
    pub water_mat: SyncPtr<u32>,
    bloom: SyncPtr<f32>,
    solids: SyncPtr<u8>,
    shafts: f32,
    /// Rows of each of `Frame::lights`.
    light_rows: SyncPtr<[f32; 2]>,
}

// Tags: 0..=5 are the block faces; 16.. are 10 heights of 24 directions.
const PITCHES: usize = 10;
const YAWS: usize = 24;

/// The tag of any direction (unit vector).
pub(crate) fn tag_of(n: Vec3) -> u8 {
    for axis in 0..3 {
        if n.get(axis).abs() > 0.999 {
            return (axis * 2) as u8 + (n.get(axis) < 0.0) as u8;
        }
    }
    let pitch = (n.y.clamp(-1.0, 1.0).asin() / std::f32::consts::PI + 0.5) * (PITCHES - 1) as f32;
    let yaw = (n.x.atan2(n.z) / std::f32::consts::TAU).rem_euclid(1.0) * YAWS as f32;
    (16 + pitch.round() as usize * YAWS + yaw.round() as usize % YAWS) as u8
}

fn normal_of(tag: usize) -> Vec3 {
    if tag < 6 {
        let mut n = Vec3::ZERO;
        n.set(tag / 2, if tag % 2 == 0 { 1.0 } else { -1.0 });
        return n;
    }
    let k = tag.max(16) - 16;
    let pitch = ((k / YAWS) as f32 / (PITCHES - 1) as f32 - 0.5) * std::f32::consts::PI;
    let yaw = (k % YAWS) as f32 / YAWS as f32 * std::f32::consts::TAU;
    Vec3::new(
        pitch.cos() * yaw.sin(),
        pitch.sin(),
        pitch.cos() * yaw.cos(),
    )
}

/// 1 for blocks light goes through.
static SEE_THROUGH: [u8; 256] = {
    let mut t = [0u8; 256];
    let mut i = 0;
    while i < 256 {
        t[i] =
            (block::is_water(i as u8) || block::is_clear(i as u8) || i as u8 == block::AIR) as u8;
        i += 1;
    }
    t
};

impl Vivid {
    pub fn new(width: usize, height: usize) -> Vivid {
        let n = width * height;
        let mut normals = [0.0; 768];
        for tag in 0..256 {
            let v = normal_of(tag);
            normals[tag * 3..][..3].copy_from_slice(&[v.x, v.y, v.z]);
        }
        Vivid {
            ambience: Ambience {
                sun_dir: Vec3::new(0.4, 0.8, 0.45).normalize(),
                sun: [2.6, 2.3, 1.8],
                sky: [0.55, 0.75, 1.1],
                ground: [0.3, 0.28, 0.25],
                lamp: [2.2, 1.2, 0.5],
                horizon: [0.45, 0.6, 0.85],
                zenith: [0.08, 0.2, 0.6],
                glow: [1.0, 0.8, 0.5],
                shafts: 0.0,
                exposure: 1.0,
            },
            lights: Vec::new(),
            unseen: Vec::new(),
            volumes: Vec::new(),
            time: 0.0,
            shadow: Shadow {
                map: Vec::new(),
                key: None,
                drawn: 0.0,
                su: Vec3::ZERO,
                sv: Vec3::ZERO,
                under: Vec::new(),
                moved: Vec::new(),
            },
            mat: vec![0; n],
            water: vec![0.0; n],
            water_mat: vec![0; n],
            bloom: vec![0.0; width.div_ceil(TILE) * height.div_ceil(TILE) * 3],
            solids: vec![0; width.div_ceil(TILE) * height.div_ceil(TILE)],
            tables: Tables {
                lambert: [0.0; 256],
                bias: [0.0; 256],
                up: [0.0; 256],
                normals,
            },
            near: Vec::new(),
            rows: Vec::new(),
            shadow_ms: 0.0,
        }
    }

    /// Whether the shadow map is out of date for a camera at `eye` in a
    /// world whose meshes have changed `version` times.
    pub fn needs_shadows(&self, eye: Vec3, version: u64) -> bool {
        let sun = self.ambience.sun_dir;
        self.shadow.key.is_none_or(|k| {
            let d = eye - k.centre;
            // Terrain that loads far away changes the version all the time.
            let changed =
                k.version != version && (self.time - self.shadow.drawn).abs() >= SHADOW_WAIT;
            changed
                || d.x.abs().max(d.y.abs()).max(d.z.abs()) > SHADOW_SLACK
                || k.sun.dot(sun) < SHADOW_TURN
        })
    }

    /// How far from the camera terrain can cast a shadow that matters.
    pub fn shadow_reach() -> f32 {
        SHADOW_SPAN * 0.5
    }

    /// Draws the shadow map from `items`: everything near `eye`, seen or not.
    pub fn draw_shadows(&mut self, eye: Vec3, version: u64, items: &[DrawItem], pool: &JobPool) {
        let start = std::time::Instant::now();
        let sun = self.ambience.sun_dir;
        // A low sun would stretch shadows for ever.
        let side = if sun.x.abs() < 0.9 {
            Vec3::new(1.0, 0.0, 0.0)
        } else {
            Vec3::new(0.0, 0.0, 1.0)
        };
        let right = side.cross(sun).normalize();
        let (su, sv) = (right * TEXELS, sun.cross(right) * TEXELS);
        self.shadow.map.resize(SHADOW_SIZE * SHADOW_SIZE, 0.0);
        let half = SHADOW_SIZE as f32 * 0.5;
        // On a plane across an axis, height changes linearly with the texel.
        let axes = [
            Vec3::new(1.0, 0.0, 0.0),
            Vec3::new(0.0, 1.0, 0.0),
            Vec3::new(0.0, 0.0, 1.0),
        ];
        let grad = std::array::from_fn(|a| {
            let (p, q) = (axes[(a + 1) % 3], axes[(a + 2) % 3]);
            let (u1, v1, h1) = (p.dot(su), p.dot(sv), p.dot(sun));
            let (u2, v2, h2) = (q.dot(su), q.dot(sv), q.dot(sun));
            let det = u1 * v2 - u2 * v1;
            if det.abs() < 1e-6 {
                [0.0, 0.0]
            } else {
                [(h1 * v2 - h2 * v1) / det, (u1 * h2 - u2 * h1) / det]
            }
        });
        // Rows each item may touch.
        let boxes: Vec<(f32, f32)> = items
            .iter()
            .map(|it| {
                let (c, e) = ((it.min + it.max) * 0.5 - eye, (it.max - it.min) * 0.5);
                let (mid, r) = (
                    c.dot(sv) + half,
                    e.x * sv.x.abs() + e.y * sv.y.abs() + e.z * sv.z.abs() + 1.0,
                );
                (mid - r, mid + r)
            })
            .collect();
        let bands = pool.threads() * 3;
        let rows = SHADOW_SIZE.div_ceil(bands);
        let map = SyncPtr(self.shadow.map.as_mut_ptr());
        pool.run(bands, |b| {
            let (y0, y1) = (
                (b * rows).min(SHADOW_SIZE),
                ((b + 1) * rows).min(SHADOW_SIZE),
            );
            // SAFETY: bands cover disjoint rows of the map.
            unsafe {
                std::slice::from_raw_parts_mut(
                    map.get().add(y0 * SHADOW_SIZE),
                    (y1 - y0) * SHADOW_SIZE,
                )
            }
            .fill(-1e9);
            for (it, &(lo, hi)) in items.iter().zip(&boxes) {
                if hi < y0 as f32 || lo > y1 as f32 || it.quads.is_empty() {
                    continue;
                }
                let o = it.origin - eye;
                let c = Caster {
                    su: [su.x, su.y, su.z, half],
                    sv: [sv.x, sv.y, sv.z, half],
                    sh: [sun.x, sun.y, sun.z, 0.0],
                    grad,
                    origin: [o.x, o.y, o.z],
                    scale: it.scale,
                    see_through: &SEE_THROUGH,
                    map: map.get(),
                    n: SHADOW_SIZE as i32,
                    y0: y0 as i32,
                    y1: y1 as i32,
                };
                // SAFETY: vivid mode exists only with AVX2; this band's rows.
                unsafe { cast(&c, it.quads) };
            }
        });
        self.shadow.moved.clear(); // gone with the old map
        (self.shadow.su, self.shadow.sv) = (su, sv);
        self.shadow.key = Some(ShadowKey {
            centre: eye,
            sun,
            version,
        });
        self.shadow.drawn = self.time;
        self.shadow_ms = start.elapsed().as_secs_f32() * 1000.0;
    }

    /// Draws the shadows of what moves (`quads`, boxes of 6, and `unseen`)
    /// in place of those of the last frame.
    pub(crate) fn cast_moving(&mut self, quads: &[FreeQuad]) {
        const N: usize = SHADOW_SIZE;
        let s = &mut self.shadow;
        let Some(key) = s.key else { return };
        // Back to the terrain, last first: the places may overlap.
        let mut end = s.under.len();
        for &[x0, x1, y0, y1] in s.moved.iter().rev() {
            let w = x1 - x0 + 1;
            end -= w * (y1 - y0 + 1);
            for (k, y) in (y0..=y1).enumerate() {
                s.map[y * N + x0..][..w].copy_from_slice(&s.under[end + k * w..][..w]);
            }
        }
        s.under.clear();
        s.moved.clear();
        let half = N as f32 * 0.5;
        // World positions -> the map.
        let row = |v: Vec3, c: f32| [v.x, v.y, v.z, c - v.dot(key.centre)];
        let c = Caster {
            su: row(s.su, half),
            sv: row(s.sv, half),
            sh: row(key.sun, 0.0),
            grad: [[0.0; 2]; 3],
            origin: [0.0; 3],
            scale: 1.0,
            see_through: &SEE_THROUGH,
            map: s.map.as_mut_ptr(),
            n: N as i32,
            y0: 0,
            y1: N as i32,
        };
        for part in quads.chunks(6).chain(self.unseen.chunks(6)) {
            let Some(at @ [x0, x1, y0, y1]) = bounds(&c, part.iter().flat_map(|q| q.pos)) else {
                continue;
            };
            for y in y0..=y1 {
                s.under.extend_from_slice(&s.map[y * N + x0..=y * N + x1]);
            }
            s.moved.push(at);
            for q in part {
                // SAFETY: vivid mode exists only with AVX2; the map is ours.
                unsafe { cast_free(&c, &q.pos) };
            }
        }
    }

    /// Finds out where each of the nearest lights arrives in `world`: not
    /// behind its walls. Sorts `lights`, the nearest to `eye` first.
    pub fn block_lights(&mut self, eye: Vec3, world: &World, pool: &JobPool) {
        self.lights
            .sort_by(|p, q| (p.pos - eye).length().total_cmp(&(q.pos - eye).length()));
        self.lights.truncate(MAX_LIGHTS);
        let version = world.mesh_version();
        let cell = |l: &PointLight| [l.pos.x, l.pos.y, l.pos.z].map(|v| v.floor() as i32);
        // A volume whose cells are still right goes to the light that is in
        // that cell now, whatever its place in the list was.
        for (i, l) in self.lights.iter().enumerate() {
            let key = (cell(l), version);
            if let Some(j) = (i..self.volumes.len()).find(|&j| self.volumes[j].key == key) {
                self.volumes.swap(i, j);
            } else {
                // Any after `i` may still be right for another light: the
                // new one is made at the end and swapped in.
                let key = ([i32::MIN; 3], 0);
                let spare = (i..self.volumes.len()).rev().find(|&j| {
                    !self.lights[i..]
                        .iter()
                        .any(|l| self.volumes[j].key == (cell(l), version))
                });
                let j = spare.unwrap_or_else(|| {
                    self.volumes.push(Volume {
                        at: None,
                        key,
                        cells: Cells::default(),
                        light: vec![0; lightvol::CELLS],
                    });
                    self.volumes.len() - 1
                });
                self.volumes.swap(i, j);
            }
        }
        let (lights, columns) = (&self.lights, &world.columns);
        let out = SyncPtr(self.volumes.as_mut_ptr());
        let make = |i: usize| {
            // SAFETY: every task has its own volume.
            let v = unsafe { &mut *out.get().add(i) };
            let l = &lights[i];
            let key = (cell(l), version);
            if v.key == key && v.at == Some((l.pos, l.radius)) {
                return; // it has not moved
            }
            v.at = Some((l.pos, l.radius));
            if v.key != key {
                v.key = key;
                fill_cells(&mut v.cells, key.0, columns);
            }
            let frac = [l.pos.x, l.pos.y, l.pos.z].map(|p| p - p.floor());
            // SAFETY: vivid mode exists only with AVX2.
            unsafe {
                v.cells.light(
                    frac,
                    (l.radius.ceil() as i32 + 1).clamp(1, 16),
                    &mut v.light,
                )
            };
        };
        // A few take less than waking other threads.
        if lights.len() < 4 {
            (0..lights.len()).for_each(make)
        } else {
            pool.run(lights.len(), make)
        }
    }

    /// Lends to `other` what does not depend on the view (or takes it back).
    pub(crate) fn lend(&mut self, other: &mut Vivid) {
        std::mem::swap(&mut self.lights, &mut other.lights);
        std::mem::swap(&mut self.volumes, &mut other.volumes);
        std::mem::swap(&mut self.shadow, &mut other.shadow);
        (other.ambience, other.time) = (self.ambience, self.time);
    }

    /// Everything the kernels need for one frame.
    pub(crate) fn frame(&mut self, v: &View, fog_start: f32, fog_end: f32) -> Frame {
        let a = &self.ambience;
        let xyz = |v: Vec3| [v.x, v.y, v.z];
        for tag in 0..256 {
            let n = normal_of(tag);
            let d = n.dot(a.sun_dir);
            self.tables.lambert[tag] = d.max(0.0);
            // Half a texel of slope, more the more the light grazes.
            self.tables.bias[tag] =
                0.06 + 0.9 / TEXELS * ((1.0 - d * d).max(0.0).sqrt() / d.max(0.15));
            self.tables.up[tag] = n.y * 0.5 + 0.5;
        }
        let volumes = self.volumes.iter().map(Some).chain(std::iter::repeat(None));
        self.near.clear();
        self.rows.clear();
        for (l, vol) in self.lights.iter().take(MAX_LIGHTS).zip(volumes) {
            let Some([x0, x1, y0, y1]) = v.ball(l.pos, l.radius) else {
                continue;
            };
            let corner = l.pos.floor() - Vec3::new(1.0, 1.0, 1.0) * lightvol::CENTRE as f32 - v.pos;
            let cells = vol.map_or(std::ptr::null(), |v| v.light.as_ptr());
            self.near.push(Light {
                pos: xyz(l.pos - v.pos),
                radius: l.radius,
                color: l.color,
                corner: xyz(corner),
                x: [x0, x1],
                cells,
            });
            self.rows.push([y0, y1]);
        }
        // The map was drawn around another point: shift by how far we went.
        let shift = self.shadow.key.map_or(Vec3::ZERO, |k| v.pos - k.centre);
        let half = SHADOW_SIZE as f32 * 0.5;
        let sun = self.shadow.key.map_or(a.sun_dir, |k| k.sun);
        let (su, sv) = (self.shadow.su, self.shadow.sv);
        Frame {
            r: xyz(v.r),
            u: xyz(v.u),
            f: xyz(v.f),
            fpx: v.fpx,
            cx: v.cx,
            cy: v.cy,
            fog_start,
            fog_scale: 1.0 / (fog_end - fog_start).max(1.0),
            sun_dir: xyz(a.sun_dir),
            sun: a.sun,
            sky: a.sky,
            ground: a.ground,
            lamp: a.lamp,
            horizon: a.horizon,
            zenith: a.zenith,
            glow: a.glow,
            exposure: a.exposure,
            su: [su.x, su.y, su.z, shift.dot(su) + half],
            sv: [sv.x, sv.y, sv.z, shift.dot(sv) + half],
            sh: [sun.x, sun.y, sun.z, shift.dot(sun)],
            shadow: if self.shadow.key.is_some() {
                self.shadow.map.as_ptr()
            } else {
                std::ptr::null()
            },
            shadow_n: SHADOW_SIZE as i32,
            lights_n: self.near.len() as u32,
            lights: self.near.as_ptr(),
            lambert: self.tables.lambert.as_ptr(),
            bias: self.tables.bias.as_ptr(),
            up: self.tables.up.as_ptr(),
            normals: self.tables.normals.as_ptr(),
            pos: xyz(v.pos),
            time: self.time,
            width: (v.w as u32).next_multiple_of(8),
            height: v.h as u32,
            top: std::ptr::null(),
            mirror: std::ptr::null(),
        }
    }

    pub(crate) fn buffers(&mut self) -> Buffers {
        self.bloom.fill(0.0);
        self.solids.fill(0);
        Buffers {
            mat: SyncPtr(self.mat.as_mut_ptr()),
            water: SyncPtr(self.water.as_mut_ptr()),
            water_mat: SyncPtr(self.water_mat.as_mut_ptr()),
            bloom: SyncPtr(self.bloom.as_mut_ptr()),
            solids: SyncPtr(self.solids.as_mut_ptr()),
            shafts: self.ambience.shafts,
            light_rows: SyncPtr(self.rows.as_mut_ptr()),
        }
    }
}

/// Which cells around the one at `centre` light goes through.
fn fill_cells(cells: &mut Cells, centre: [i32; 3], columns: &Columns) {
    const W: i32 = CHUNK_W as i32;
    const H: i32 = kbx_voxel::chunk::CHUNK_H as i32;
    let [x0, y0, z0] = centre.map(|c| c - lightvol::CENTRE as i32);
    // At most 3 x 3 columns; what is not loaded is open.
    let (cx, cz) = (x0.div_euclid(W), z0.div_euclid(W));
    let near: [_; 9] =
        std::array::from_fn(|i| columns.get(&(cx + i as i32 % 3, cz + i as i32 / 3)));
    cells.fill(|y, z, row| {
        let (y, z) = (y0 + y as i32, z0 + z as i32);
        if !(0..H).contains(&y) {
            return row.fill(if y < 0 { 0 } else { 255 });
        }
        let (k, lz) = ((z.div_euclid(W) - cz) as usize, z.rem_euclid(W));
        for (i, c) in near[k * 3..][..3].iter().enumerate() {
            let from = (cx + i as i32) * W - x0;
            let (a, b) = (from.max(0), (from + W).min(lightvol::SIDE as i32));
            if a >= b {
                continue;
            }
            let part = &mut row[a as usize..b as usize];
            match c {
                Some(c) => {
                    let blocks = &c.blocks[((y * W + lz) * W + a - from) as usize..][..part.len()];
                    part.iter_mut()
                        .zip(blocks)
                        .for_each(|(p, &b)| *p = SEE_THROUGH[b as usize] * 255);
                }
                None => part.fill(255),
            }
        }
    });
}

/// The height of the water that fills most of the view, if any: the one
/// whose mirror image is worth drawing.
pub(crate) fn mirror_height<'a>(
    items: impl Iterator<Item = &'a DrawItem<'a>>,
    eye: Vec3,
) -> Option<f32> {
    let mut found: Vec<(f32, f32)> = Vec::new();
    for it in items {
        let d = (it.min + it.max) * 0.5 - eye;
        let d2 = d.dot(d);
        if d2 > 80.0 * 80.0 {
            continue;
        }
        for q in it
            .quads
            .iter()
            .filter(|q| q.face == 2 && block::is_water(q.block))
        {
            let y = q.plane([it.origin.x, it.origin.y, it.origin.z], it.scale);
            let weight = q.w as f32 * q.h as f32 * it.scale * it.scale / (d2 + 64.0);
            match found.iter_mut().find(|f| f.0 == y) {
                Some(f) => f.1 += weight,
                None => found.push((y, weight)),
            }
        }
    }
    found
        .into_iter()
        .filter(|f| eye.y > f.0 + 0.1)
        .max_by(|a, b| a.1.total_cmp(&b.1))
        .filter(|f| f.1 > 0.02)
        .map(|f| f.0)
}

/// What the water kernel needs to know of a mirror image.
pub(crate) fn mirror_of(v: &View, plane: f32, color: &[u32]) -> Mirror {
    let xyz = |v: Vec3| [v.x, v.y, v.z];
    let (width, height) = (v.w as i32, v.h as i32);
    assert!(color.len() == (width * height) as usize && width > 1 && height > 1);
    Mirror {
        r: xyz(v.r),
        u: xyz(v.u),
        f: xyz(v.f),
        fpx: v.fpx,
        cx: v.cx,
        cy: v.cy,
        plane,
        width,
        height,
        color: color.as_ptr(),
    }
}

/// A row with room up to a multiple of 8 pixels.
fn padded<T: Copy + Default>(row: &[T], to: &mut Vec<T>) {
    to.clear();
    to.extend_from_slice(row);
    to.resize(row.len().next_multiple_of(8), T::default());
}

/// Lights rows `ys` of a band in place (`color` and `depth` start there).
pub(crate) fn light_rows(
    f: &Frame,
    v: Buffers,
    ys: Range<usize>,
    width: usize,
    color: &mut [u32],
    depth: &[f32],
) {
    let tiles = width.div_ceil(TILE) * 3;
    let (mut c, mut m, mut d) = (Vec::new(), Vec::new(), Vec::new());
    // SAFETY: made by `frame`, one for each light; nobody writes them now.
    let (all, reach) = unsafe {
        (
            std::slice::from_raw_parts(f.lights, f.lights_n as usize),
            std::slice::from_raw_parts(v.light_rows.get(), f.lights_n as usize),
        )
    };
    let mut f = f.clone();
    let mut here: Vec<Light> = Vec::new();
    for y in ys.clone() {
        // The lights that reach this row of tiles.
        if y % TILE == 0 || y == ys.start {
            here.clear();
            here.extend(
                all.iter()
                    .zip(reach)
                    .filter(|(_, r)| r[0] < (y + TILE) as f32 && r[1] > y as f32)
                    .map(|(l, _)| *l),
            );
            (f.lights, f.lights_n) = (here.as_ptr(), here.len() as u32);
        }
        let f = &f;
        let k = (y - ys.start) * width;
        let (row, depth) = (&mut color[k..][..width], &depth[k..][..width]);
        // SAFETY: rows of this band; bands are whole rows of tiles. AVX2 is
        // there in vivid mode, and the tables of `f` outlive the frame.
        unsafe {
            let mat = std::slice::from_raw_parts(v.mat.get().add(y * width), width);
            let bloom = std::slice::from_raw_parts_mut(v.bloom.get().add(y / TILE * tiles), tiles);
            let solids = std::slice::from_raw_parts_mut(
                v.solids.get().add(y / TILE * (tiles / 3)),
                tiles / 3,
            );
            if width % 8 == 0 {
                kbx_native::vivid::row(f, row, mat, depth, y as u32, bloom, solids);
            } else {
                padded(row, &mut c);
                padded(mat, &mut m);
                padded(depth, &mut d);
                kbx_native::vivid::row(f, &mut c, &m, &d, y as u32, bloom, solids);
                row.copy_from_slice(&c[..width]);
            }
        }
    }
}

/// First row with terrain in every column of tiles.
pub(crate) fn tops(v: Buffers, width: usize, height: usize) -> Vec<f32> {
    let (w, h) = (width.div_ceil(TILE), height.div_ceil(TILE));
    // SAFETY: no band is running.
    let solids = unsafe { std::slice::from_raw_parts(v.solids.get(), w * h) };
    (0..w)
        .map(|x| ((0..h).find(|y| solids[y * w + x] != 0).unwrap_or(h) * TILE) as f32)
        .collect()
}

/// Draws the water of rows `ys` over the lit image. Returns how much of its
/// surface there is to see (groups of 8 pixels).
///
/// # Safety
/// `image` is the whole image; nobody else writes these rows, nor any pixel
/// without water.
pub(crate) unsafe fn water_rows(
    f: &Frame,
    v: Buffers,
    ys: Range<usize>,
    width: usize,
    height: usize,
    image: (SyncPtr<u32>, SyncPtr<f32>),
) -> i32 {
    let mut surface = 0;
    let tiles = width.div_ceil(TILE) * 3;
    let (mut c, mut w, mut m, mut d) = (Vec::new(), Vec::new(), Vec::new(), Vec::new());
    let image = (image.0.get(), image.1.get() as *const f32);
    let all = Image {
        color: image.0,
        depth: image.1,
        water: v.water.get(),
        stride: width as u32,
    };
    debug_assert!(ys.end <= height);
    for y in ys {
        unsafe {
            let at = y * width;
            let water = std::slice::from_raw_parts(v.water.get().add(at), width);
            let mat = std::slice::from_raw_parts(v.water_mat.get().add(at), width);
            let depth = std::slice::from_raw_parts(image.1.add(at), width);
            let bloom = std::slice::from_raw_parts_mut(v.bloom.get().add(y / TILE * tiles), tiles);
            if width % 8 == 0 {
                surface += kbx_native::vivid::water_row(
                    f,
                    image.0.add(at),
                    depth,
                    water,
                    mat,
                    all,
                    y as u32,
                    bloom,
                );
            } else {
                let row = std::slice::from_raw_parts_mut(image.0.add(at), width);
                padded(row, &mut c);
                padded(water, &mut w);
                padded(mat, &mut m);
                padded(depth, &mut d);
                surface += kbx_native::vivid::water_row(
                    f,
                    c.as_mut_ptr(),
                    &d,
                    &w,
                    &m,
                    all,
                    y as u32,
                    bloom,
                );
                for (x, p) in row.iter_mut().enumerate().filter(|(x, _)| water[*x] > 0.0) {
                    *p = c[x];
                }
            }
        }
    }
    surface
}

/// Light to add, one colour per 8x8 tile.
pub(crate) struct Glow {
    tiles: Vec<[f32; 3]>,
    w: usize,
    h: usize,
}

/// Spreads the bright light of the frame, and draws the shafts of the sun.
pub(crate) fn glow(
    f: &Frame,
    v: Buffers,
    width: usize,
    height: usize,
    depth: *const f32,
    pool: &JobPool,
) -> Glow {
    let (w, h) = (width.div_ceil(TILE), height.div_ceil(TILE));
    // SAFETY: no band is running.
    let bloom = unsafe { std::slice::from_raw_parts(v.bloom.get() as *const [f32; 3], w * h) };
    let mut tiles: Vec<[f32; 3]> = bloom
        .iter()
        .map(|c| c.map(|v| (v * (0.35 / 64.0)).min(1.5)))
        .collect();
    let mut other = vec![[0.0f32; 3]; w * h];
    // Three box blurs each way are close to a Gaussian.
    for radius in [1usize, 2, 4] {
        blur(&tiles, &mut other, w, h, radius);
        blur(&other, &mut tiles, h, w, radius);
    }

    // Shafts: how much open sky there is between each tile and the sun.
    let sun = Vec3::from(f.sun_dir);
    let z = sun.dot(Vec3::from(f.f));
    if v.shafts > 0.0 && z > 0.05 {
        let sx = (f.cx + sun.dot(Vec3::from(f.r)) * f.fpx / z) / TILE as f32;
        let sy = (f.cy - sun.dot(Vec3::from(f.u)) * f.fpx / z) / TILE as f32;
        let open: Vec<f32> = (0..w * h)
            .map(|i| {
                let (x, y) = (
                    (i % w * TILE + TILE / 2).min(width - 1),
                    (i / w * TILE + TILE / 2).min(height - 1),
                );
                // SAFETY: inside the image, which nobody is writing.
                (unsafe { *depth.add(y * width + x) } == 0.0) as u8 as f32
            })
            .collect();
        // Weaker as the sun leaves the view.
        let off = ((sx / w as f32 - 0.5).abs().max((sy / h as f32 - 0.5).abs()) - 0.5).max(0.0);
        let strength = v.shafts * (1.0 - off * 1.6).max(0.0) * z.min(1.0);
        if strength > 0.0 {
            let out = SyncPtr(tiles.as_mut_ptr());
            pool.run(h, |y| {
                // SAFETY: each row its own tiles.
                let row = unsafe {
                    std::slice::from_raw_parts_mut(out.get().add(y * w) as *mut f32, w * 3)
                };
                kbx_native::vivid::shafts_row(&open, row, (w, h, y), (sx, sy), strength, f.glow);
            });
        }
    }
    Glow { tiles, w, h }
}

/// Box blur of the rows of a `w * h` image, written turned over (`h * w`).
fn blur(from: &[[f32; 3]], to: &mut [[f32; 3]], w: usize, h: usize, radius: usize) {
    let k = 1.0 / (2 * radius + 1) as f32;
    for y in 0..h {
        let row = &from[y * w..][..w];
        let at = |x: isize| row[x.clamp(0, w as isize - 1) as usize];
        let mut sum = [0.0f32; 3];
        for x in -(radius as isize)..=radius as isize {
            let c = at(x);
            sum = std::array::from_fn(|i| sum[i] + c[i]);
        }
        for x in 0..w {
            to[x * h + y] = sum.map(|v| v * k);
            let (next, last) = (
                at(x as isize + radius as isize + 1),
                at(x as isize - radius as isize),
            );
            sum = std::array::from_fn(|i| sum[i] + next[i] - last[i]);
        }
    }
}

/// Adds the glow to rows `ys` (`color` starts there).
pub(crate) fn add_glow(g: &Glow, ys: Range<usize>, width: usize, color: &mut [u32]) {
    let mut line = vec![0.0f32; (g.w + 2) * 3];
    let mut pad = Vec::new();
    for y in ys.clone() {
        // Between the centres of the tiles above and below.
        let t = (y as f32 + 0.5) / TILE as f32 - 0.5;
        let (a, k) = (t.floor(), t - t.floor());
        let tile = |r: f32| &g.tiles[(r.max(0.0) as usize).min(g.h - 1) * g.w..][..g.w];
        let (up, down) = (tile(a), tile(a + 1.0));
        for x in 0..g.w + 2 {
            let i = x.clamp(1, g.w) - 1;
            for c in 0..3 {
                line[x * 3 + c] = up[i][c] + (down[i][c] - up[i][c]) * k;
            }
        }
        let row = &mut color[(y - ys.start) * width..][..width];
        // SAFETY: vivid mode exists only with AVX2.
        unsafe {
            if width % 8 == 0 {
                kbx_native::vivid::glow_row(row, &line);
            } else {
                padded(row, &mut pad);
                kbx_native::vivid::glow_row(&mut pad, &line);
                row.copy_from_slice(&pad[..width]);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::raster::{Camera, Renderer};
    use crate::texture::Textures;
    use kbx_voxel::{Column, mesh::mesh_column};

    /// A stone floor at height 40 with a roof over part of it, a lamp, and a
    /// pool; seen from above.
    fn scene() -> Vec<kbx_voxel::mesh::ColumnMesh> {
        let col = || {
            let mut c = Column::new(0, 0);
            for i in 0..256 {
                (0..=40).for_each(|y| c.set(i % 16, y, i / 16, block::STONE));
            }
            c
        };
        let mut mid = col();
        for i in 0..36 {
            mid.set(5 + i % 6, 46, 5 + i / 6, block::PLANKS);
        }
        for i in 0..9 {
            mid.set(12 + i % 3, 40, 1 + i / 3, block::WATER);
        }
        let cols: Vec<Column> = (0..9)
            .map(|n| if n == 4 { col_clone(&mid) } else { col() })
            .collect();
        vec![mesh_column(std::array::from_fn(|i| &cols[i]), 0)]
    }

    fn col_clone(c: &Column) -> Column {
        let mut d = Column::new(0, 0);
        d.blocks.copy_from_slice(&c.blocks);
        d
    }

    fn items(m: &kbx_voxel::mesh::ColumnMesh) -> Vec<DrawItem<'_>> {
        let cell = |sy: usize| Vec3::new(0.0, sy as f32 * 16.0, 0.0);
        m.sections
            .iter()
            .enumerate()
            .map(|(sy, quads)| DrawItem {
                quads,
                origin: cell(sy),
                scale: 1.0,
                min: cell(sy),
                max: cell(sy) + Vec3::new(16.0, 16.0, 16.0),
            })
            .collect()
    }

    #[test]
    fn shadows_water_and_lights_land_where_they_must() {
        if !Renderer::simd_supported() {
            return;
        }
        let meshes = scene();
        let items = items(&meshes[0]);
        let textures = Textures::generate();
        // Straight above the floor, looking down past the roof.
        let cam = Camera {
            pos: Vec3::new(1.5, 52.0, 1.5),
            yaw: 0.785,
            pitch: -1.0,
            fov_y: 1.5,
        };
        let render = |threads: usize, (w, h): (usize, usize), setup: &dyn Fn(&mut Vivid)| {
            let pool = JobPool::new(threads);
            let mut r = Renderer::new(w, h);
            r.grading = false;
            (r.fog_start, r.fog_end) = (1000.0, 2000.0);
            assert!(r.set_vivid(true));
            let v = r.vivid.as_mut().unwrap();
            v.ambience.sun_dir = Vec3::new(0.0, 0.9, 0.436).normalize();
            setup(v);
            if v.needs_shadows(cam.pos, 1) && v.time == 0.0 {
                v.draw_shadows(cam.pos, 1, &items, &pool);
                assert!(
                    !v.needs_shadows(cam.pos, 1) && !v.needs_shadows(cam.pos, 2),
                    "too soon"
                );
                v.time = 0.2;
                assert!(!v.needs_shadows(cam.pos, 1) && v.needs_shadows(cam.pos, 2));
                v.time = 0.0;
            }
            for _ in 0..3 {
                r.render(&cam, &items, &[], &textures, &pool);
            }
            r
        };
        let size = (480, 320);
        let sun = render(3, size, &|_| {});
        let at = |r: &Renderer, p: Vec3| {
            let (x, y) = r.project_point(&cam, p).unwrap();
            assert!(
                x >= 1.0 && y >= 1.0 && (x as usize) < r.width - 1 && (y as usize) < r.height - 1,
                "{p:?} is off the screen"
            );
            let c = r.color[y as usize * r.width + x as usize];
            [c >> 16 & 255, c >> 8 & 255, c & 255].map(|v| v as i32)
        };
        let light = |r: &Renderer, p: Vec3| at(r, p).iter().sum::<i32>();
        // The roof is 5 above the floor and the sun leans to +z: its shadow
        // falls about 2.4 towards -z.
        let floor = |x: f32, z: f32| Vec3::new(x, 41.0, z);
        let (shade, open) = (light(&sun, floor(8.0, 3.6)), light(&sun, floor(3.2, 3.6)));
        assert!(
            shade * 10 < open * 7,
            "in shadow {shade}, in the sun {open}"
        );
        // Without a shadow map there is none.
        let flat = render(3, size, &|v| v.time = 1.0);
        assert!(light(&flat, floor(8.0, 3.6)) * 10 > light(&flat, floor(3.2, 3.6)) * 8);
        // Water is bluer than the stone next to it.
        let (wet, dry) = (at(&sun, floor(13.5, 2.5)), at(&sun, floor(3.2, 2.5)));
        assert!(
            wet[2] - wet[0] > dry[2] - dry[0] + 15,
            "water {wet:?}, stone {dry:?}"
        );
        // A moving light at night lights what is near it, not what is far.
        let night = |on: bool| {
            render(3, size, &move |v| {
                (v.ambience.sun, v.ambience.sky, v.ambience.ground) =
                    ([0.0; 3], [0.02; 3], [0.01; 3]);
                if on {
                    v.lights.push(PointLight {
                        pos: Vec3::new(3.0, 42.0, 3.0),
                        radius: 5.0,
                        color: [2.0, 1.0, 0.4],
                    });
                }
            })
        };
        let (dark, lit) = (night(false), night(true));
        assert!(light(&lit, floor(3.5, 3.5)) > light(&dark, floor(3.5, 3.5)) + 100);
        assert_eq!(at(&lit, floor(13.0, 10.5)), at(&dark, floor(13.0, 10.5)));

        // The image does not depend on the number of threads, and sizes that
        // are not multiples of 8 work.
        let one = render(0, size, &|_| {});
        assert!(one.color == sun.color, "threads change the image");
        for size in [(333, 187), (5, 9), (8, 8), (641, 360)] {
            let (a, b) = (render(0, size, &|_| {}), render(5, size, &|_| {}));
            assert!(a.color == b.color, "{size:?}");
        }
    }

    /// On a platform in the sky: a lamp beside a wall, a body in the sun, and
    /// a tower that only the water of a pool shows.
    #[test]
    fn walls_stop_lights_bodies_cast_shadows_and_water_mirrors_everything() {
        if !Renderer::simd_supported() {
            return;
        }
        let mut world = World::new(7, 2, None);
        let settle = |w: &mut World| {
            while w.stream(0, 0, 2).pending > 0 {
                std::thread::sleep(std::time::Duration::from_millis(1));
            }
        };
        settle(&mut world);
        for i in 0..32 * 32 {
            let (x, z) = (i % 32 - 8, i / 32 - 8);
            world.set_block(
                x,
                100,
                z,
                if (2..14).contains(&x) && z > 12 {
                    block::WATER
                } else {
                    block::STONE
                },
            );
            world.set_block(x, 99, z, block::STONE);
        }
        for i in 0..6 * 12 {
            world.set_block(0, 101 + i / 12, i % 12 - 4, block::STONE); // the wall, at x = 0
        }
        for i in 0..12 * 12 {
            world.set_block(2 + i % 12, 101 + i / 12, 23, block::LAMP); // the tower
        }
        settle(&mut world);
        let textures = Textures::generate();
        let pool = JobPool::new(2);
        let all = world.sections_around(Vec3::new(8.0, 100.0, 8.0), 40.0);
        let items: Vec<DrawItem> = all
            .iter()
            .map(|&(cx, cz, sy, col)| {
                let min = Vec3::new(cx as f32 * 16.0, sy as f32 * 16.0, cz as f32 * 16.0);
                DrawItem {
                    quads: &col.sections[sy],
                    origin: min,
                    scale: 1.0,
                    min,
                    max: min + Vec3::new(16.0, 16.0, 16.0),
                }
            })
            .collect();
        let shot = |cam: &Camera, free: &[FreeQuad], mirror: bool, setup: &dyn Fn(&mut Vivid)| {
            let mut r = Renderer::new(320, 240);
            (r.grading, r.fog_start, r.fog_end) = (false, 1000.0, 2000.0);
            r.set_vivid(true);
            let v = r.vivid.as_mut().unwrap();
            v.ambience.sun_dir = Vec3::new(0.0, 0.8, 0.6);
            setup(v);
            v.block_lights(cam.pos, &world, &pool);
            v.draw_shadows(cam.pos, 1, &items, &pool);
            for _ in 0..3 {
                if mirror {
                    r.render_mirror(cam, &items, free, &textures, &pool);
                }
                r.render(cam, &items, free, &textures, &pool);
            }
            r
        };
        let light = |r: &Renderer, cam: &Camera, p: Vec3| {
            let (x, y) = r.project_point(cam, p).expect("in front");
            let c = r.color[y as usize * r.width + x as usize];
            [c >> 16 & 255, c >> 8 & 255, c & 255].map(|v| v as i32)
        };
        let sum = |c: [i32; 3]| c.iter().sum::<i32>();

        // Night: the lamp is 2 blocks before the wall.
        let above = Camera {
            pos: Vec3::new(0.5, 113.0, 1.0),
            yaw: 0.0,
            pitch: -1.5,
            fov_y: 1.3,
        };
        let night = |on: bool| {
            shot(&above, &[], false, &move |v| {
                (v.ambience.sun, v.ambience.sky, v.ambience.ground) =
                    ([0.0; 3], [0.02; 3], [0.01; 3]);
                if on {
                    v.lights.push(PointLight {
                        pos: Vec3::new(-1.6, 102.3, 1.4),
                        radius: 9.0,
                        color: [2.0, 1.5, 1.0],
                    });
                }
            })
        };
        let (dark, lit) = (night(false), night(true));
        let at = |x: f32| Vec3::new(x, 101.0, 1.5);
        assert!(
            sum(light(&lit, &above, at(-3.0))) > sum(light(&dark, &above, at(-3.0))) + 120,
            "its side is lit"
        );
        for x in [1.3, 2.0, 3.5] {
            // (A little is the glow of the lit side, which is on the image.)
            let more = sum(light(&lit, &above, at(x))) - sum(light(&dark, &above, at(x)));
            assert!(more < 12, "light behind the wall at {x}: {more}");
        }

        // Day: a box in the air, sun from +z: the shadow is on the -z side.
        let box_at = |c: Vec3| -> Vec<FreeQuad> {
            let h = 0.5;
            let p = |x: f32, y: f32, z: f32| [c.x + x * h, c.y + y * h, c.z + z * h];
            let faces = [
                [
                    p(1.0, -1.0, 1.0),
                    p(1.0, -1.0, -1.0),
                    p(1.0, 1.0, -1.0),
                    p(1.0, 1.0, 1.0),
                ],
                [
                    p(-1.0, -1.0, -1.0),
                    p(-1.0, -1.0, 1.0),
                    p(-1.0, 1.0, 1.0),
                    p(-1.0, 1.0, -1.0),
                ],
                [
                    p(-1.0, -1.0, 1.0),
                    p(1.0, -1.0, 1.0),
                    p(1.0, 1.0, 1.0),
                    p(-1.0, 1.0, 1.0),
                ],
                [
                    p(1.0, -1.0, -1.0),
                    p(-1.0, -1.0, -1.0),
                    p(-1.0, 1.0, -1.0),
                    p(1.0, 1.0, -1.0),
                ],
                [
                    p(-1.0, 1.0, 1.0),
                    p(1.0, 1.0, 1.0),
                    p(1.0, 1.0, -1.0),
                    p(-1.0, 1.0, -1.0),
                ],
                [
                    p(-1.0, -1.0, -1.0),
                    p(1.0, -1.0, -1.0),
                    p(1.0, -1.0, 1.0),
                    p(-1.0, -1.0, 1.0),
                ],
            ];
            faces
                .map(|pos| FreeQuad {
                    pos,
                    uv: [[0.0; 2]; 4],
                    tex: 3,
                    shade: 256,
                    light: 255.0,
                    glow: 0.0,
                })
                .to_vec()
        };
        let body = box_at(Vec3::new(6.0, 104.0, 3.0));
        let (alone, with) = (
            shot(&above, &[], false, &|_| {}),
            shot(&above, &body, false, &|_| {}),
        );
        let shade = Vec3::new(6.0, 101.0, 3.0 - 3.0 * 0.75);
        assert!(
            sum(light(&with, &above, shade)) * 10 < sum(light(&alone, &above, shade)) * 7,
            "no shadow"
        );
        assert_eq!(
            light(&with, &above, Vec3::new(3.0, 101.0, 4.0)),
            light(&alone, &above, Vec3::new(3.0, 101.0, 4.0))
        );
        // It leaves no trace when it goes; the player's own body is not drawn.
        let mut r = shot(&above, &body, false, &|_| {});
        r.render(&above, &items, &[], &textures, &pool);
        assert!(r.color == alone.color, "the shadow stayed");
        let own = shot(&above, &[], false, &|v| {
            v.unseen = box_at(Vec3::new(6.0, 104.0, 3.0))
        });
        assert_eq!(light(&own, &above, shade), light(&with, &above, shade));

        // Looking down at the pool: the tower is above the top of the image.
        let down = Camera {
            pos: Vec3::new(8.0, 102.2, 11.5),
            yaw: 0.0,
            pitch: -0.55,
            fov_y: 0.8,
        };
        let (without, mirrors) = (
            shot(&down, &[], false, &|_| {}),
            shot(&down, &[], true, &|_| {}),
        );
        assert!(
            without
                .project_point(&down, Vec3::new(8.0, 106.0, 23.0))
                .is_none_or(|p| p.1 < 0.0),
            "the tower is on the screen"
        );
        let pond = Vec3::new(8.0, 100.875, 17.2);
        let (a, b) = (light(&without, &down, pond), light(&mirrors, &down, pond));
        assert!(
            b[0] - b[2] > a[0] - a[2] + 25,
            "no warm reflection of the lamps: {a:?} -> {b:?}"
        );
    }

    #[test]
    fn tags_keep_the_direction() {
        for k in 0..2000 {
            let (a, b) = (k as f32 * 0.7, (k as f32 * 0.37).sin());
            let n = Vec3::new(
                a.sin() * (1.0 - b * b).sqrt(),
                b,
                a.cos() * (1.0 - b * b).sqrt(),
            );
            assert!(normal_of(tag_of(n) as usize).dot(n) > 0.95, "{n:?}");
        }
        for f in 0..6 {
            assert_eq!(tag_of(normal_of(f)) as usize, f);
        }
    }
}
