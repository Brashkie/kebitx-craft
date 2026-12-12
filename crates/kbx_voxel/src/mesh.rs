//! Greedy meshing with smooth lighting, ambient occlusion and LOD.
//!
//! Every visible face gets 4 per-vertex (sky, block) brightness values (light
//! averaged from the 4 cells touching the vertex, times an AO factor). Faces
//! are merged into larger quads only when block type and all brightness
//! values match, so uniformly lit areas still collapse into few primitives.
//!
//! Distant columns are meshed at level of detail 1: on a grid of 2x2x2-block
//! cells (see `lod.rs`), with flat lighting, which yields ~4x fewer quads.
//!
//! Quads are stored compressed: 16 bytes each, positions in cells relative to
//! the section origin. The renderer expands them with `Quad::corners`.

use std::cell::RefCell;

use crate::block::{AIR, Block, emission, face_visible, occludes, water_height};
use crate::chunk::{ALL_CONNECTED, CHUNK_W, Column, SECTIONS};
use crate::light::Region;
use crate::lod::LodGrid;

/// Face directions: 0 +X, 1 -X, 2 +Y, 3 -Y, 4 +Z, 5 -Z.
pub const FACE_NORMALS: [[f32; 3]; 6] = [
    [1.0, 0.0, 0.0],
    [-1.0, 0.0, 0.0],
    [0.0, 1.0, 0.0],
    [0.0, -1.0, 0.0],
    [0.0, 0.0, 1.0],
    [0.0, 0.0, -1.0],
];

/// A compressed quad: 16 bytes (an uncompressed float quad is 92).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[repr(C)]
pub struct Quad {
    /// Corner 0 in cells, relative to the section origin; the coordinate on
    /// the face axis is the plane of the face.
    pub x: u8,
    pub y: u8,
    pub z: u8,
    /// Extent along the face's u and v axes, in cells.
    pub w: u8,
    pub h: u8,
    pub face: u8,
    pub block: Block,
    /// Bit 0: corners rotated by one (split along the brighter diagonal).
    /// Water only, in eighths of a block: bits 1-3, how far the top edge is
    /// below the top of its cell; bits 4-6, how far the bottom edge of a
    /// side is above the bottom (where lower water touches it).
    pub flags: u8,
    /// Per-vertex sky-light brightness (AO included), 0..=255. Scaled by the
    /// time of day at render time.
    pub sky: [u8; 4],
    /// Per-vertex block-light brightness (AO included), 0..=255.
    pub blk: [u8; 4],
}

const _: () = assert!(size_of::<Quad>() == 16);

/// A quad expanded to world space. UVs are in texels (16 per block) and
/// never negative, so the renderer can wrap them with a bit mask.
pub struct Corners {
    pub pos: [[f32; 3]; 4],
    pub uv: [[f32; 2]; 4],
    pub sky: [u8; 4],
    pub blk: [u8; 4],
}

impl Quad {
    /// World coordinate of the face plane along the face axis.
    #[inline]
    pub fn plane(&self, origin: [f32; 3], scale: f32) -> f32 {
        let axis = self.face as usize / 2;
        let at = origin[axis] + [self.x, self.y, self.z][axis] as f32 * scale;
        if self.face == 2 { at - self.drop() } else { at }
    }

    /// How far the top edge is below the top of its cell, in blocks.
    #[inline]
    fn drop(&self) -> f32 {
        (self.flags >> 1 & 7) as f32 * 0.125
    }

    /// Expands the quad; `origin` is the section's world position and
    /// `scale` the cell size in blocks (1, or 2 for LOD).
    #[inline]
    pub fn corners(&self, origin: [f32; 3], scale: f32) -> Corners {
        let axis = self.face as usize / 2;
        let (ua, va) = ((axis + 1) % 3, (axis + 2) % 3);
        let (wf, hf) = (self.w as f32, self.h as f32);
        let base = [self.x as f32, self.y as f32, self.z as f32];
        let t = 16.0 * scale; // texels per cell
        let mut pos = [[0.0f32; 3]; 4];
        let mut uv = [[0.0f32; 2]; 4];
        for (c, (du, dv)) in [(0.0, 0.0), (wf, 0.0), (wf, hf), (0.0, hf)].into_iter().enumerate() {
            let mut p = base;
            p[ua] += du;
            p[va] += dv;
            pos[c] = [origin[0] + p[0] * scale, origin[1] + p[1] * scale, origin[2] + p[2] * scale];
            let top = if axis == 0 { du > 0.0 } else { axis == 1 && self.face == 2 || axis == 2 && dv > 0.0 };
            if top {
                pos[c][1] -= self.drop();
            } else if axis != 1 {
                pos[c][1] += (self.flags >> 4 & 7) as f32 * 0.125;
            }
            // Texture space: sides keep "up" pointing up (v grows downwards).
            uv[c] = match axis {
                0 => [dv * t, (wf - du) * t], // u-axis = y, v-axis = z
                1 => [dv * t, du * t],        // u-axis = z, v-axis = x
                _ => [du * t, (hf - dv) * t], // u-axis = x, v-axis = y
            };
        }
        let (mut sky, mut blk) = (self.sky, self.blk);
        if self.flags & 1 != 0 {
            pos.rotate_left(1);
            uv.rotate_left(1);
            sky.rotate_left(1);
            blk.rotate_left(1);
        }
        Corners { pos, uv, sky, blk }
    }
}

/// Brightness for light levels 0..=15 (each level ~20% dimmer, plus ambient).
const LIGHT_CURVE: [f32; 16] = {
    let mut t = [0.0f32; 16];
    let mut i = 0;
    while i < 16 {
        let mut v = 1.0f32;
        let mut k = i;
        while k < 15 {
            v *= 0.8;
            k += 1;
        }
        t[i] = 0.04 + 0.96 * v;
        i += 1;
    }
    t
};
/// Ambient-occlusion factor for 0..=3 open neighbours.
const AO_CURVE: [f32; 4] = [0.50, 0.66, 0.82, 1.0];

thread_local! {
    /// Per-thread scratch buffers, reused for every column meshed.
    static SCRATCH: RefCell<(Region, LodGrid)> = RefCell::new((Region::new(), LodGrid::new()));
}

pub struct ColumnMesh {
    pub sections: Vec<Vec<Quad>>,
    pub connectivity: [u64; SECTIONS],
    /// Level of detail the sections were built at (0 = full, 1 = half).
    pub lod: u8,
}

/// Meshes the centre column; `cols[(dz + 1) * 3 + (dx + 1)]`, centre = 4.
pub fn mesh_column(cols: [&Column; 9], lod: u8) -> ColumnMesh {
    let (cx, cz) = (cols[4].cx, cols[4].cz);
    SCRATCH.with_borrow_mut(|(region, grid)| {
        region.load(cols);
        mesh_region(region, grid, cx, cz, lod)
    })
}

/// Meshes a block buffer prepared with `light::copy_columns` (zero-copy:
/// the buffer is swapped in and handed back).
pub fn mesh_buffer(blocks: &mut Box<[Block]>, cx: i32, cz: i32, lod: u8) -> ColumnMesh {
    SCRATCH.with_borrow_mut(|(region, grid)| {
        region.swap_blocks(blocks);
        let mesh = mesh_region(region, grid, cx, cz, lod);
        region.swap_blocks(blocks);
        mesh
    })
}

/// Lights and meshes the centre column of a loaded region.
pub fn mesh_region(region: &mut Region, grid: &mut LodGrid, _cx: i32, _cz: i32, lod: u8) -> ColumnMesh {
    region.compute_light();
    if lod > 0 {
        grid.build(region);
    }
    let mut connectivity = [ALL_CONNECTED; SECTIONS];
    let sections = (0..SECTIONS)
        .map(|sy| {
            let mut quads = Vec::new();
            if !region.center_section_empty(sy) {
                if lod > 0 {
                    mesh_section(&*grid, 8, sy * 8, &mut quads);
                } else {
                    mesh_section(&*region, 16, sy * 16, &mut quads);
                }
                connectivity[sy] = section_connectivity(region, sy);
            }
            quads.shrink_to_fit();
            quads
        })
        .collect();
    ColumnMesh { sections, connectivity, lod }
}

/// Flood-fills the open (non-occluding) cells of a 16^3 section and records,
/// for every connected pocket, which of the 6 section faces it touches.
/// Two faces are "connected" if some pocket touches both.
pub fn section_connectivity(region: &Region, sy: usize) -> u64 {
    const S: usize = 16;
    // Local copy of the section (x fastest, then z, then y).
    let mut cells = [AIR; S * S * S];
    for y in 0..S {
        for z in 0..S {
            let src = Region::idx(CHUNK_W, sy * S + y, CHUNK_W + z);
            cells[(y * S + z) * S..][..S].copy_from_slice(&region.blocks[src..src + S]);
        }
    }
    let mut visited = [false; S * S * S];
    let mut stack: Vec<u16> = Vec::new();
    let mut result = 0u64;
    for start in 0..S * S * S {
        if visited[start] || occludes(cells[start]) {
            continue;
        }
        visited[start] = true;
        stack.push(start as u16);
        let mut faces = 0u8;
        while let Some(i) = stack.pop() {
            let i = i as usize;
            let (x, z, y) = (i % S, (i / S) % S, i / (S * S));
            if x == S - 1 {
                faces |= 1 << 0
            }
            if x == 0 {
                faces |= 1 << 1
            }
            if y == S - 1 {
                faces |= 1 << 2
            }
            if y == 0 {
                faces |= 1 << 3
            }
            if z == S - 1 {
                faces |= 1 << 4
            }
            if z == 0 {
                faces |= 1 << 5
            }
            let mut push = |n: usize| {
                if !visited[n] && !occludes(cells[n]) {
                    visited[n] = true;
                    stack.push(n as u16);
                }
            };
            if x + 1 < S {
                push(i + 1)
            }
            if x > 0 {
                push(i - 1)
            }
            if z + 1 < S {
                push(i + S)
            }
            if z > 0 {
                push(i - S)
            }
            if y + 1 < S {
                push(i + S * S)
            }
            if y > 0 {
                push(i - S * S)
            }
        }
        for a in 0..6 {
            if faces & (1 << a) != 0 {
                for b in 0..6 {
                    if faces & (1 << b) != 0 {
                        result |= 1 << (a * 6 + b);
                    }
                }
            }
        }
        if result == ALL_CONNECTED {
            break;
        }
    }
    result
}

/// A block grid the mesher can read: full-resolution `Region` or `LodGrid`.
/// Coordinates are in cells; the centre column starts at (`size`, _, `size`).
pub trait Grid {
    fn block(&self, x: i32, y: i32, z: i32) -> Block;
    /// The block as seen by a neighbouring face when deciding whether that
    /// face is hidden. LOD cells only hide faces when they are fully solid.
    fn cover(&self, x: i32, y: i32, z: i32) -> Block {
        self.block(x, y, z)
    }
    /// (sky light, block light), 0..=15.
    fn light_pair(&self, x: i32, y: i32, z: i32) -> (u8, u8);
    /// (sky, block) brightness at the 4 corners of the face whose front cell
    /// is `f`: smooth light + AO at full resolution, flat for LOD.
    fn vertex_light(&self, f: [i32; 3], ua: usize, va: usize) -> ([u8; 4], [u8; 4]);
}

impl Grid for Region {
    #[inline]
    fn block(&self, x: i32, y: i32, z: i32) -> Block {
        Region::block(self, x, y, z)
    }
    #[inline]
    fn light_pair(&self, x: i32, y: i32, z: i32) -> (u8, u8) {
        Region::light_pair(self, x, y, z)
    }
    #[inline]
    fn vertex_light(&self, f: [i32; 3], ua: usize, va: usize) -> ([u8; 4], [u8; 4]) {
        // Zig: won language-competition round 7 (x1.2 over Rust).
        let ctx = native_ctx(self);
        // SAFETY: the context points at this region's arrays and tables; the
        // mesher only asks for faces of the centre column (+-1 stays inside).
        unsafe { kbx_native::vlight::vertex_light(&ctx, f, ua, va) }
    }
}

#[inline]
fn light_at(level: f32) -> f32 {
    let lo = level.floor() as usize;
    let hi = (lo + 1).min(15);
    let t = level - lo as f32;
    LIGHT_CURVE[lo] + (LIGHT_CURVE[hi] - LIGHT_CURVE[lo]) * t
}

/// Flat lighting of a LOD face: the light of its front cell at all 4 corners.
pub(crate) fn flat_light<G: Grid>(g: &G, f: [i32; 3]) -> ([u8; 4], [u8; 4]) {
    let (s, b) = g.light_pair(f[0], f[1], f[2]);
    let s = (light_at(s as f32) * 255.0 + 0.5) as u8;
    let b = (light_at(b as f32) * 255.0 + 0.5) as u8;
    ([s; 4], [b; 4])
}

/// Which blocks occlude, as bytes (for the native kernels).
static OCCLUDES: [u8; 256] = {
    let mut t = [0u8; 256];
    let mut i = 0;
    while i < 256 {
        t[i] = occludes(i as u8) as u8;
        i += 1;
    }
    t
};

/// The region and the mesher's tables, for the native per-vertex light.
pub fn native_ctx(r: &Region) -> kbx_native::vlight::VlCtx {
    let (sky, blk) = r.light_arrays();
    kbx_native::vlight::VlCtx {
        blocks: r.blocks.as_ptr(),
        sky: sky.as_ptr(),
        blk: blk.as_ptr(),
        occludes: OCCLUDES.as_ptr(),
        light_curve: LIGHT_CURVE.as_ptr(),
        ao_curve: AO_CURVE.as_ptr(),
    }
}

/// Greedy-meshes one section of the centre column. `s` = section size in
/// cells (16 full, 8 LOD); `oy` = first cell row of the section.
/// Visibility classes for binary meshing (bit per class).
const CL_AIR: u8 = 1;
const CL_WATER: u8 = 2;
const CL_GLASS: u8 = 4;
const CL_LEAVES: u8 = 8;
const CLASS: [u8; 256] = {
    let mut t = [0u8; 256];
    let mut i = 0;
    while i < 256 {
        let b = i as u8;
        t[i] = if b == AIR {
            CL_AIR
        } else if crate::block::is_water(b) {
            CL_WATER
        } else if crate::block::is_clear(b) {
            CL_GLASS
        } else if b == crate::block::LEAVES {
            CL_LEAVES
        } else {
            0
        };
        i += 1;
    }
    t
};

/// The bitwise form of `face_visible` used by binary meshing:
/// visible = b is not air && (n is air || n is water && b is not
///           || n is glass && b is not || n is leaves && b is not).
const fn class_visible(cb: u8, cn: u8) -> bool {
    cb & CL_AIR == 0
        && (cn & CL_AIR != 0
            || (cn & CL_WATER != 0 && cb & CL_WATER == 0)
            || (cn & CL_GLASS != 0 && cb & CL_GLASS == 0)
            || (cn & CL_LEAVES != 0 && cb & CL_LEAVES == 0))
}

// Proof, at compile time, that the bitwise rule is exactly `face_visible`
// for all 65,536 (block, neighbour) pairs. If the block rules change, the
// build stops here instead of producing different meshes.
const _: () = {
    let mut b = 0;
    while b < 256 {
        let mut n = 0;
        while n < 256 {
            let expected = b != AIR as usize && face_visible(b as u8, n as u8);
            assert!(class_visible(CLASS[b], CLASS[n]) == expected, "face_visible changed: update CLASS");
            n += 1;
        }
        b += 1;
    }
};

fn mesh_section<G: Grid>(g: &G, s: usize, oy: usize, out: &mut Vec<Quad>) {
    let off = s as i32; // centre column offset inside the 3x3 grid
    let oy = oy as i32;
    // Mask key: block id | 4 x sky | 4 x block brightness. 0 = no face.
    let mut mask = [0u128; 16 * 16];

    // Binary meshing. Class bit rows over the section plus a 1-cell border:
    // row (y, z) for y, z in -1..=s, bit x+1 for x in -1..=s. Across a column
    // border a neighbour is seen through `cover` (LOD rule); a cell of this
    // column always as itself.
    const N: usize = 18;
    let n = s + 2;
    let (mut air, mut water, mut glass, mut leaves) = ([0u32; N * N], [0u32; N * N], [0u32; N * N], [0u32; N * N]);
    for y in -1..=s as i32 {
        for z in -1..=s as i32 {
            let r = (y + 1) as usize * n + (z + 1) as usize;
            for x in -1..=s as i32 {
                let (rx, ry, rz) = (x + off, y + oy, z + off);
                let border = rx < off || rx >= 2 * off || rz < off || rz >= 2 * off;
                let c = CLASS[if border { g.cover(rx, ry, rz) } else { g.block(rx, ry, rz) } as usize];
                let bit = 1u32 << (x + 1);
                air[r] |= if c & CL_AIR != 0 { bit } else { 0 };
                water[r] |= if c & CL_WATER != 0 { bit } else { 0 };
                glass[r] |= if c & CL_GLASS != 0 { bit } else { 0 };
                leaves[r] |= if c & CL_LEAVES != 0 { bit } else { 0 };
            }
        }
    }
    // Water whose surface is as high as its cell: more water, or something
    // that nothing can be seen through, is on top.
    let mut full = [0u32; N * N];
    for r in 0..(s + 1) * n {
        let up = r + n;
        full[r] = water[up] | !(air[up] | water[up] | glass[up] | leaves[up]);
    }
    let height = |b: Block, full: bool| if full { 8 } else { water_height(b) };
    // Visible faces per direction: vis[face][y * s + z], bit x+1. Also which
    // slices of each direction contain any face at all.
    let inner = ((1u32 << s) - 1) << 1;
    let mut vis = [[0u32; 16 * 16]; 6];
    let mut slice_any = [0u32; 6];
    for face in 0..6usize {
        let axis = face / 2;
        let sign: i32 = if face % 2 == 0 { 1 } else { -1 };
        for y in 0..s as i32 {
            for z in 0..s as i32 {
                let rb = (y + 1) as usize * n + (z + 1) as usize;
                let (rn, shift) = match axis {
                    0 => (rb, sign),
                    1 => ((y + 1 + sign) as usize * n + (z + 1) as usize, 0),
                    _ => ((y + 1) as usize * n + (z + 1 + sign) as usize, 0),
                };
                // Align the neighbour's bit with the cell's bit.
                let al = |m: u32| match shift {
                    1 => m >> 1,
                    -1 => m << 1,
                    _ => m,
                };
                let (na, nw, ng, nl) = (al(air[rn]), al(water[rn]), al(glass[rn]), al(leaves[rn]));
                let mut v = !air[rb] & (na | (nw & !water[rb]) | (ng & !glass[rb]) | (nl & !leaves[rb])) & inner;
                // Water next to lower water shows the step between them. Most
                // water is level: two tests of whole rows say so.
                let both = water[rb] & nw & inner;
                if both != 0 && axis != 1 {
                    for x in (0..s as i32).filter(|x| both >> (x + 1) & 1 != 0) {
                        let at = |x: i32, z: i32, r: usize| height(g.block(x + off, y + oy, z + off), full[r] >> (x + 1) & 1 != 0);
                        let (dx, dz) = if axis == 0 { (sign, 0) } else { (0, sign) };
                        if at(x, z, rb) > at(x + dx, z + dz, rn) {
                            v |= 1 << (x + 1);
                        }
                    }
                }
                vis[face][y as usize * s + z as usize] = v;
                if v != 0 {
                    slice_any[face] |= match axis {
                        0 => v >> 1, // slice = x
                        1 => 1 << y,
                        _ => 1 << z,
                    };
                }
            }
        }
    }

    for face in 0..6usize {
        let axis = face / 2;
        let sign: i32 = if face % 2 == 0 { 1 } else { -1 };
        let ua = (axis + 1) % 3;
        let va = (axis + 2) % 3;

        for k in 0..s as i32 {
            if slice_any[face] & (1 << k) == 0 {
                continue; // no visible face in this slice
            }
            // 1. Visibility + lighting mask of this slice.
            for j in 0..s as i32 {
                for i in 0..s as i32 {
                    let mut p = [0i32; 3];
                    p[axis] = k;
                    p[ua] = i;
                    p[va] = j;
                    let mut key = 0u128;
                    if vis[face][p[1] as usize * s + p[2] as usize] & (1 << (p[0] + 1)) != 0 {
                        let rp = [p[0] + off, p[1] + oy, p[2] + off];
                        let b = g.block(rp[0], rp[1], rp[2]);
                        let mut f = rp;
                        f[axis] += sign;
                        let (sky, blk) =
                            if emission(b) > 0 { ([0; 4], [255; 4]) } else { g.vertex_light(f, ua, va) };
                        // Where the edges of water are (see `Quad::flags`).
                        let mut edges = 0;
                        if crate::block::is_water(b) && face != 3 {
                            let row = |y: i32, z: i32| (y + 1) as usize * n + (z + 1) as usize;
                            let top = height(b, full[row(p[1], p[2])] >> (p[0] + 1) & 1 != 0);
                            edges = (8 - top) << 1;
                            if axis != 1 {
                                let mut q = p;
                                q[axis] += sign;
                                if water[row(q[1], q[2])] >> (q[0] + 1) & 1 != 0 {
                                    edges |= height(g.block(f[0], f[1], f[2]), full[row(q[1], q[2])] >> (q[0] + 1) & 1 != 0) << 4;
                                }
                            }
                        }
                        key = (edges as u128) << 72 | b as u128 | (u32::from_le_bytes(sky) as u128) << 8 | (u32::from_le_bytes(blk) as u128) << 40;
                    }
                    mask[j as usize * s + i as usize] = key;
                }
            }

            // 2. Greedy merge of equal cells into rectangles.
            for j in 0..s {
                let mut i = 0;
                while i < s {
                    let m = mask[j * s + i];
                    if m == 0 {
                        i += 1;
                        continue;
                    }
                    let mut w = 1;
                    while i + w < s && mask[j * s + i + w] == m {
                        w += 1;
                    }
                    let mut h = 1;
                    'grow: while j + h < s {
                        for t in 0..w {
                            if mask[(j + h) * s + i + t] != m {
                                break 'grow;
                            }
                        }
                        h += 1;
                    }
                    for jj in 0..h {
                        mask[(j + jj) * s + i..(j + jj) * s + i + w].fill(0);
                    }
                    let mut c = [0u8; 3];
                    c[axis] = (k + if sign > 0 { 1 } else { 0 }) as u8;
                    c[ua] = i as u8;
                    c[va] = j as u8;
                    let sky = ((m >> 8) as u32).to_le_bytes();
                    let blk = ((m >> 40) as u32).to_le_bytes();
                    let light = |n: usize| sky[n].max(blk[n]) as u32;
                    // The renderer splits quads along the 0-2 diagonal: flag a
                    // rotation so the split follows the brighter diagonal
                    // (otherwise AO gradients look creased).
                    let flip = light(0) + light(2) < light(1) + light(3);
                    out.push(Quad {
                        x: c[0],
                        y: c[1],
                        z: c[2],
                        w: w as u8,
                        h: h as u8,
                        face: face as u8,
                        block: m as u8,
                        flags: flip as u8 | (m >> 72) as u8,
                        sky,
                        blk,
                    });
                    i += w;
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::worldgen::WorldGen;

    /// Water in a trench: a source, flowing water that gets lower, and the
    /// steps between them.
    #[test]
    fn water_has_heights() {
        use crate::block::{STONE, WATER, flow_block};
        let col = |f: &dyn Fn(&mut Column)| {
            let mut c = Column::new(0, 0);
            (0..256).for_each(|i| (0..4).for_each(|y| c.set(i % 16, y, i / 16, STONE)));
            f(&mut c);
            c
        };
        let mid = col(&|c| {
            c.set(4, 3, 5, WATER);
            (5..9).for_each(|x| c.set(x, 3, 5, flow_block(12 - x as u8))); // 7, 6, 5, 4
            c.set(12, 3, 5, WATER); // under a stone
            c.set(12, 4, 5, STONE);
            c.set(2, 3, 9, WATER); // two deep
            c.set(2, 4, 9, WATER);
            c.set(3, 3, 9, flow_block(6));
        });
        let flat = col(&|_| {});
        let m = mesh_column(std::array::from_fn(|i| if i == 4 { &mid } else { &flat }), 0);
        let quads: Vec<&Quad> = m.sections.iter().flatten().filter(|q| crate::block::is_water(q.block)).collect();
        let ys = |q: &Quad| {
            let c = q.corners([0.0; 3], 1.0);
            let ys = c.pos.map(|p| p[1]);
            (ys.iter().copied().fold(f32::MAX, f32::min), ys.iter().copied().fold(f32::MIN, f32::max))
        };
        let top = |x: u8, z: u8| quads.iter().find(|q| q.face == 2 && q.x <= x && x < q.x + q.h && q.z == z).map(|q| ys(q).1);
        assert_eq!([4, 5, 6, 7, 8].map(|x| top(x, 5)), [3.875, 3.875, 3.75, 3.625, 3.5].map(Some));
        assert_eq!((top(12, 5), top(2, 9), top(3, 9)), (None, Some(4.875), Some(3.75)));
        // Steps look towards the lower water, as tall as the difference.
        let step = |x: u8, z: u8| quads.iter().find(|q| q.face == 0 && q.x == x + 1 && q.z == z && q.y == 3).map(|q| ys(q));
        assert_eq!((step(4, 5), step(5, 5), step(6, 5)), (None, Some((3.75, 3.875)), Some((3.625, 3.75))));
        assert_eq!(step(2, 9), Some((3.75, 4.0)), "under more water it is full");
        assert!(quads.iter().all(|q| q.face != 1 || q.y != 3), "nothing looks towards higher water");
    }

    /// Golden test for the whole meshing pipeline: lighting (C), AO, greedy
    /// merge and LOD. Optimizations of any language must keep the quads
    /// bit-identical; update the value only for intended visual changes.
    #[test]
    fn meshes_are_stable() {
        let g = WorldGen::new(1337);
        let mut bytes = Vec::new();
        for (cx, cz) in [(0, 0), (5, -3), (-20, 14), (40, 40), (-7, 9), (12, 30)] {
            let cols: Vec<Column> = (0..9).map(|n| g.generate(cx + n % 3 - 1, cz + n / 3 - 1)).collect();
            for lod in [0, 1] {
                let m = mesh_column(std::array::from_fn(|i| &cols[i]), lod);
                for q in m.sections.iter().flatten() {
                    bytes.extend_from_slice(&[q.x, q.y, q.z, q.w, q.h, q.face, q.block, q.flags]);
                    bytes.extend_from_slice(&q.sky);
                    bytes.extend_from_slice(&q.blk);
                }
                for c in m.connectivity {
                    bytes.extend_from_slice(&c.to_le_bytes());
                }
            }
        }
        assert_eq!(crate::persist::crc32(&bytes), 2_200_081_658, "{} bytes", bytes.len());
    }
}