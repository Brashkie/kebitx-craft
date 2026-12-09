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

use crate::block::{AIR, Block, emission, face_visible, occludes};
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
        origin[axis] + [self.x, self.y, self.z][axis] as f32 * scale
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
    /// Smooth lighting + AO (full resolution) or flat lighting (LOD).
    fn smooth(&self) -> bool;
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
    fn smooth(&self) -> bool {
        true
    }
}

#[inline]
fn light_at(level: f32) -> f32 {
    let lo = level.floor() as usize;
    let hi = (lo + 1).min(15);
    let t = level - lo as f32;
    LIGHT_CURVE[lo] + (LIGHT_CURVE[hi] - LIGHT_CURVE[lo]) * t
}

/// (sky, block) brightness at the 4 corners of a face whose front cell is `f`.
/// Corner order matches `Quad::corners`: (0,0) (1,0) (1,1) (0,1) in the
/// face's (u, v) axes.
fn vertex_light<G: Grid>(g: &G, f: [i32; 3], ua: usize, va: usize) -> ([u8; 4], [u8; 4]) {
    let pair = |p: [i32; 3]| {
        let (s, b) = g.light_pair(p[0], p[1], p[2]);
        (s as f32, b as f32)
    };
    let base = pair(f);
    if !g.smooth() {
        let s = (light_at(base.0) * 255.0 + 0.5) as u8;
        let b = (light_at(base.1) * 255.0 + 0.5) as u8;
        return ([s; 4], [b; 4]);
    }
    let at = |d: [i32; 3]| [f[0] + d[0], f[1] + d[1], f[2] + d[2]];
    let mut sky = [0u8; 4];
    let mut blk = [0u8; 4];
    for (c, (cu, cv)) in [(-1, -1), (1, -1), (1, 1), (-1, 1)].into_iter().enumerate() {
        let mut du = [0i32; 3];
        du[ua] = cu;
        let mut dv = [0i32; 3];
        dv[va] = cv;
        let s1 = at(du);
        let s2 = at(dv);
        let cr = at([du[0] + dv[0], du[1] + dv[1], du[2] + dv[2]]);
        let o1 = occludes(g.block(s1[0], s1[1], s1[2]));
        let o2 = occludes(g.block(s2[0], s2[1], s2[2]));
        let oc = occludes(g.block(cr[0], cr[1], cr[2]));
        let ao = if o1 && o2 { 0 } else { 3 - o1 as usize - o2 as usize - oc as usize };

        let (mut ss, mut sb) = base;
        let mut n = 1.0;
        let mut add = |p: [i32; 3]| {
            let (s, b) = pair(p);
            ss += s;
            sb += b;
            n += 1.0;
        };
        if !o1 {
            add(s1);
        }
        if !o2 {
            add(s2);
        }
        if !oc && !(o1 && o2) {
            add(cr);
        }
        let to_u8 = |level: f32| (light_at(level) * AO_CURVE[ao] * 255.0 + 0.5) as u8;
        sky[c] = to_u8(ss / n);
        blk[c] = to_u8(sb / n);
    }
    (sky, blk)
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
        } else if b == crate::block::GLASS {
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
                let v = !air[rb] & (na | (nw & !water[rb]) | (ng & !glass[rb]) | (nl & !leaves[rb])) & inner;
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
                            if emission(b) > 0 { ([0; 4], [255; 4]) } else { vertex_light(g, f, ua, va) };
                        key = b as u128 | (u32::from_le_bytes(sky) as u128) << 8 | (u32::from_le_bytes(blk) as u128) << 40;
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
                        flags: flip as u8,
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
        assert_eq!(crate::persist::crc32(&bytes), 801_837_263, "{} bytes", bytes.len());
    }
}