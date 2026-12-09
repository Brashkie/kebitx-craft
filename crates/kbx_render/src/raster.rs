//! Multithreaded CPU rasterizer.
//!
//! Frame pipeline:
//! 1. Frustum-cull draw items (16^3 sections) against the camera.
//! 2. Geometry phase (parallel): back-face cull, light (time of day), mip
//!    factor, transform, near-clip and project quads into screen-space
//!    triangles; each task bins its triangles into screen bands.
//! 3. Raster phase (parallel): each band clears itself (sky gradient) and
//!    rasterizes only the triangles binned to it. Rows are cut into exact
//!    spans and shaded by `span` (AVX2 when available, else scalar).
//!    Bands never overlap, so no locking is needed on the framebuffer.

use std::sync::Mutex;

use kbx_jobs::{JobPool, SyncPtr};
use kbx_math::Vec3;
use kbx_voxel::Quad;
use kbx_voxel::mesh::FACE_NORMALS;

use crate::span::{Attr, Shading, span_scalar};
use crate::texture::{Slot, TEX_STRIDE, Textures};

const NEAR: f32 = 0.05;
/// Screen bands per thread (measured: 3 balances best on 12 threads).
const BANDS_PER_THREAD: usize = 3;
/// Directional light per face (0..=256): +X, -X, +Y, -Y, +Z, -Z.
const FACE_SHADE: [u32; 6] = [208, 188, 256, 140, 228, 172];
/// Mip bias: switch to the next level once a pixel covers this many texels.
const MIP_BIAS: f32 = 1.0 / 1.3;
/// Most foreshortening accounted for (very grazing angles blur instead of
/// shimmer; there is no anisotropic filtering).
const MIN_COS: f32 = 0.2;

pub struct Camera {
    pub pos: Vec3,
    pub yaw: f32,
    pub pitch: f32,
    pub fov_y: f32,
}

impl Camera {
    pub fn forward(&self) -> Vec3 {
        let cp = self.pitch.cos();
        Vec3::new(cp * self.yaw.sin(), self.pitch.sin(), cp * self.yaw.cos())
    }

    /// (right, up, forward) unit vectors.
    pub fn basis(&self) -> (Vec3, Vec3, Vec3) {
        let f = self.forward();
        let r = Vec3::UP.cross(f).normalize();
        let u = f.cross(r);
        (r, u, f)
    }
}

/// A batch of compressed quads: one section, with its world-space bounds.
pub struct DrawItem<'a> {
    pub quads: &'a [Quad],
    /// World position of the section (quad coordinates are relative to it).
    pub origin: Vec3,
    /// Cell size in blocks: 1, or 2 for LOD meshes.
    pub scale: f32,
    pub min: Vec3,
    pub max: Vec3,
}

#[derive(Default, Clone, Copy, Debug)]
pub struct RenderStats {
    pub items_total: usize,
    pub items_visible: usize,
    pub quads: usize,
    pub triangles: usize,
    pub geometry_ms: f32,
    pub raster_ms: f32,
}

#[derive(Clone, Copy, Default)]
struct ClipVert {
    x: f32,
    y: f32,
    z: f32,
    u: f32,
    v: f32,
    l: f32,
}

#[derive(Clone, Copy, Default)]
struct Vert {
    x: f32,
    y: f32,
    iw: f32,
    uw: f32,
    vw: f32,
    lw: f32,
}

#[derive(Clone, Copy)]
struct Tri {
    v: [Vert; 3],
    /// Texels per pixel at view depth 1 (mip selection), 0 = mips off.
    lod_k: f32,
    tex: u16,
    shade: u16,
    /// Inclusive range of pixel rows covered.
    y0: i16,
    y1: i16,
}

struct View {
    pos: Vec3,
    r: Vec3,
    u: Vec3,
    f: Vec3,
    fpx: f32,
    cx: f32,
    cy: f32,
    tan_x: f32,
    tan_y: f32,
    w: f32,
    h: f32,
}

/// View-frustum test, usable outside the renderer (visibility walks, etc.).
pub struct Frustum(View);

impl Frustum {
    pub fn aabb_visible(&self, min: Vec3, max: Vec3) -> bool {
        self.0.aabb_visible(min, max)
    }
}

impl View {
    fn new(cam: &Camera, width: usize, height: usize) -> View {
        let (w, h) = (width as f32, height as f32);
        let tan_y = (cam.fov_y * 0.5).tan();
        let (r, u, f) = cam.basis();
        View {
            pos: cam.pos,
            r,
            u,
            f,
            fpx: (h * 0.5) / tan_y,
            cx: w * 0.5,
            cy: h * 0.5,
            tan_x: tan_y * w / h,
            tan_y,
            w,
            h,
        }
    }

    #[inline]
    fn to_view(&self, p: Vec3) -> (f32, f32, f32) {
        let d = p - self.pos;
        (d.dot(self.r), d.dot(self.u), d.dot(self.f))
    }

    /// Bit set for every frustum plane the point is outside of.
    #[inline]
    fn outcode(&self, x: f32, y: f32, z: f32) -> u32 {
        ((x > z * self.tan_x) as u32)
            | (((x < -z * self.tan_x) as u32) << 1)
            | (((y > z * self.tan_y) as u32) << 2)
            | (((y < -z * self.tan_y) as u32) << 3)
            | (((z < NEAR) as u32) << 4)
    }

    fn aabb_visible(&self, min: Vec3, max: Vec3) -> bool {
        let mut all = 0x1F;
        for i in 0..8 {
            let p = Vec3::new(
                if i & 1 == 0 { min.x } else { max.x },
                if i & 2 == 0 { min.y } else { max.y },
                if i & 4 == 0 { min.z } else { max.z },
            );
            let (x, y, z) = self.to_view(p);
            all &= self.outcode(x, y, z);
            if all == 0 {
                return true;
            }
        }
        false
    }

    #[inline]
    fn project(&self, c: ClipVert) -> Vert {
        let iw = 1.0 / c.z;
        Vert {
            x: self.cx + c.x * self.fpx * iw,
            y: self.cy - c.y * self.fpx * iw,
            iw,
            uw: c.u * iw,
            vw: c.v * iw,
            lw: c.l * iw,
        }
    }
}

/// Output of one geometry task: its triangles, plus per screen band the
/// indices of the triangles that touch that band (in submission order).
#[derive(Default)]
struct TaskOut {
    tris: Vec<Tri>,
    bins: Vec<Vec<u32>>,
}

/// Per-frame values the geometry phase needs besides the camera.
struct Lighting {
    daylight: f32,
    /// Texels per pixel at depth 1 for a surface facing the camera.
    mip_scale: f32,
}

pub struct Renderer {
    pub width: usize,
    pub height: usize,
    /// Final image, 0x00RRGGBB, top-down rows.
    pub color: Vec<u32>,
    depth: Vec<f32>,
    lists: Vec<Mutex<TaskOut>>,
    row_sky: Vec<u32>,
    /// Sky colour straight up; the horizon colour is also the fog colour.
    pub sky_zenith: u32,
    pub sky_horizon: u32,
    pub fog_start: f32,
    pub fog_end: f32,
    /// Sky-light multiplier, 0..=1 (time of day). Block light is unaffected.
    pub daylight: f32,
    pub mipmaps: bool,
    /// Use the AVX2 span shader (only settable when the CPU supports it).
    simd: bool,
    pub stats: RenderStats,
}

impl Renderer {
    pub fn new(width: usize, height: usize) -> Renderer {
        assert!(width > 0 && height > 0 && height < i16::MAX as usize);
        Renderer {
            width,
            height,
            color: vec![0; width * height],
            depth: vec![0.0; width * height],
            lists: Vec::new(),
            row_sky: vec![0; height],
            sky_zenith: 0x5E8FD8,
            sky_horizon: 0xA8C8EC,
            fog_start: 60.0,
            fog_end: 100.0,
            daylight: 1.0,
            mipmaps: true,
            simd: Self::simd_supported(),
            stats: RenderStats::default(),
        }
    }

    /// Whether this CPU can run the AVX2 span shader.
    pub fn simd_supported() -> bool {
        #[cfg(target_arch = "x86_64")]
        {
            is_x86_feature_detected!("avx2") && is_x86_feature_detected!("fma")
        }
        #[cfg(not(target_arch = "x86_64"))]
        {
            false
        }
    }

    pub fn simd(&self) -> bool {
        self.simd
    }

    /// Enables the AVX2 path if supported; returns whether it is active.
    pub fn set_simd(&mut self, on: bool) -> bool {
        self.simd = on && Self::simd_supported();
        self.simd
    }

    pub fn frustum(&self, cam: &Camera) -> Frustum {
        Frustum(View::new(cam, self.width, self.height))
    }

    /// Projects a direction (a point at infinity) to the screen.
    pub fn project_dir(&self, cam: &Camera, dir: Vec3) -> Option<(f32, f32)> {
        let v = View::new(cam, self.width, self.height);
        let z = dir.dot(v.f);
        if z <= 0.01 {
            return None;
        }
        Some((v.cx + dir.dot(v.r) * v.fpx / z, v.cy - dir.dot(v.u) * v.fpx / z))
    }

    /// Draws a disc on sky pixels only (sun, moon), with a soft edge.
    pub fn draw_sky_disc(&mut self, cam: &Camera, dir: Vec3, radius: f32, color: u32) {
        let Some((sx, sy)) = self.project_dir(cam, dir) else { return };
        let r_out = radius + 1.5;
        let x0 = (sx - r_out).floor().max(0.0) as usize;
        let x1 = (sx + r_out).ceil().min(self.width as f32 - 1.0);
        let y0 = (sy - r_out).floor().max(0.0) as usize;
        let y1 = (sy + r_out).ceil().min(self.height as f32 - 1.0);
        if x1 < 0.0 || y1 < 0.0 {
            return;
        }
        for y in y0..=y1 as usize {
            for x in x0..=x1 as usize {
                let i = y * self.width + x;
                if self.depth[i] != 0.0 {
                    continue; // terrain in front
                }
                let d = ((x as f32 + 0.5 - sx).powi(2) + (y as f32 + 0.5 - sy).powi(2)).sqrt();
                let a = ((r_out - d) / 1.5).clamp(0.0, 1.0);
                if a > 0.0 {
                    self.color[i] = lerp_rgb(self.color[i], color, a);
                }
            }
        }
    }

    /// Draws `items`. Pass them sorted near to far: the order is preserved
    /// through the pipeline, so the depth test rejects hidden pixels early.
    pub fn render(&mut self, cam: &Camera, items: &[DrawItem], free: &[FreeQuad], textures: &Textures, pool: &JobPool) {
        let view = View::new(cam, self.width, self.height);
        let lighting = Lighting {
            daylight: self.daylight.clamp(0.0, 1.0),
            mip_scale: if self.mipmaps { 16.0 / view.fpx * MIP_BIAS } else { 0.0 },
        };
        self.update_sky_rows(&view);

        // 1. Frustum culling.
        let visible: Vec<&DrawItem> = items.iter().filter(|it| view.aabb_visible(it.min, it.max)).collect();

        // 2. Geometry phase. Each task takes a contiguous run of items with
        //    about the same number of quads, so list order == item order.
        let tasks = pool.threads() * 4;
        let band_h = self.height.div_ceil(pool.threads() * BANDS_PER_THREAD).max(2);
        let bands = self.height.div_ceil(band_h);
        if self.lists.len() != tasks {
            self.lists = (0..tasks).map(|_| Mutex::new(TaskOut::default())).collect();
        }
        for l in &mut self.lists {
            let out = l.get_mut().unwrap();
            out.tris.clear();
            out.bins.resize_with(bands, Vec::new);
            out.bins.iter_mut().for_each(Vec::clear);
        }
        let total_quads: usize = visible.iter().map(|it| it.quads.len()).sum();
        let mut bounds = Vec::with_capacity(tasks + 1);
        bounds.push(0);
        let mut acc = 0;
        for (i, it) in visible.iter().enumerate() {
            acc += it.quads.len();
            if acc * tasks >= total_quads * bounds.len() && bounds.len() < tasks {
                bounds.push(i + 1);
            }
        }
        while bounds.len() <= tasks {
            bounds.push(visible.len());
        }
        let t_geo = std::time::Instant::now();
        {
            let lists = &self.lists;
            let (visible, view, bounds, lighting) = (&visible, &view, &bounds, &lighting);
            pool.run(tasks, |t| {
                let mut guard = lists[t].lock().unwrap();
                let out = &mut *guard;
                if t == 0 {
                    setup_free_quads(view, lighting, free, &mut out.tris);
                }
                for item in &visible[bounds[t]..bounds[t + 1]] {
                    let origin = [item.origin.x, item.origin.y, item.origin.z];
                    setup_quads(view, lighting, item.quads, origin, item.scale, &mut out.tris);
                }
                // Binning: record every band each triangle touches, so a band
                // only visits its own triangles.
                for (i, tri) in out.tris.iter().enumerate() {
                    for b in tri.y0 as usize / band_h..=tri.y1 as usize / band_h {
                        out.bins[b].push(i as u32);
                    }
                }
            });
        }
        let geometry_ms = t_geo.elapsed().as_secs_f32() * 1000.0;

        // 3. Raster phase.
        let t_raster = std::time::Instant::now();
        let Renderer { width, height, color, depth, lists, row_sky, sky_horizon, fog_start, fog_end, simd, .. } = self;
        let (width, height, simd) = (*width, *height, *simd);
        let lists: Vec<&TaskOut> = lists.iter_mut().map(|m| &*m.get_mut().unwrap()).collect();
        let fog = Fog { start: *fog_start, scale: 256.0 / (*fog_end - *fog_start).max(1.0), color: *sky_horizon };
        let cptr = SyncPtr(color.as_mut_ptr());
        let dptr = SyncPtr(depth.as_mut_ptr());
        let (lists_ref, row_sky) = (&lists, &*row_sky);
        pool.run(bands, |b| {
            let y_lo = b * band_h;
            let y_hi = (y_lo + band_h).min(height);
            let len = (y_hi - y_lo) * width;
            // SAFETY: bands cover disjoint row ranges of the buffers.
            let (color, depth) = unsafe {
                (
                    std::slice::from_raw_parts_mut(cptr.get().add(y_lo * width), len),
                    std::slice::from_raw_parts_mut(dptr.get().add(y_lo * width), len),
                )
            };
            for (row, sky) in color.chunks_mut(width).zip(&row_sky[y_lo..y_hi]) {
                row.fill(*sky);
            }
            depth.fill(0.0);
            for out in lists_ref {
                for &i in &out.bins[b] {
                    let t = &out.tris[i as usize];
                    let tex = &textures.data[t.tex as usize * TEX_STRIDE..][..TEX_STRIDE];
                    raster_tri(t, y_lo, y_hi, width, color, depth, tex, &fog, simd);
                }
            }
        });

        self.stats = RenderStats {
            items_total: items.len(),
            items_visible: visible.len(),
            quads: total_quads,
            triangles: lists.iter().map(|l| l.tris.len()).sum(),
            geometry_ms,
            raster_ms: t_raster.elapsed().as_secs_f32() * 1000.0,
        };
    }

    /// Sky gradient: per row, from the elevation of the view ray through the
    /// centre of that row (camera roll is always zero).
    fn update_sky_rows(&mut self, v: &View) {
        for (y, c) in self.row_sky.iter_mut().enumerate() {
            let dir = (v.f + v.u * ((v.cy - y as f32 - 0.5) / v.fpx)).normalize();
            let t = (dir.y * 1.8).clamp(0.0, 1.0).sqrt();
            *c = lerp_rgb(self.sky_horizon, self.sky_zenith, t);
        }
    }
}

pub fn lerp_rgb(a: u32, b: u32, t: f32) -> u32 {
    let t = (t.clamp(0.0, 1.0) * 256.0) as u32;
    let ch = |s: u32| {
        let (x, y) = ((a >> s) & 255, (b >> s) & 255);
        ((x * (256 - t) + y * t) >> 8) << s
    };
    ch(16) | ch(8) | ch(0)
}

fn clip_near(input: &[ClipVert], out: &mut [ClipVert; 8]) -> usize {
    let mut n = 0;
    for i in 0..input.len() {
        let a = input[i];
        let b = input[(i + 1) % input.len()];
        let a_in = a.z >= NEAR;
        if a_in {
            out[n] = a;
            n += 1;
        }
        if a_in != (b.z >= NEAR) {
            let t = (NEAR - a.z) / (b.z - a.z);
            out[n] = ClipVert {
                x: a.x + (b.x - a.x) * t,
                y: a.y + (b.y - a.y) * t,
                z: NEAR,
                u: a.u + (b.u - a.u) * t,
                v: a.v + (b.v - a.v) * t,
                l: a.l + (b.l - a.l) * t,
            };
            n += 1;
        }
    }
    n
}

fn setup_quads(view: &View, lighting: &Lighting, quads: &[Quad], origin: [f32; 3], scale: f32, out: &mut Vec<Tri>) {
    for quad in quads {
        let face = quad.face as usize;
        let axis = face / 2;
        // Back-face culling before decompressing: one subtraction per quad.
        let d = view.pos.get(axis) - quad.plane(origin, scale);
        if (face % 2 == 0 && d <= 0.0) || (face % 2 == 1 && d >= 0.0) {
            continue;
        }
        let q = quad.corners(origin, scale);
        // Time of day only scales sky light; lamps keep their light.
        let light: [f32; 4] = std::array::from_fn(|c| (q.sky[c] as f32 * lighting.daylight).max(q.blk[c] as f32));
        let slot = match face {
            2 => Slot::Top,
            3 => Slot::Bottom,
            _ => Slot::Side,
        };
        let tex = Textures::index(quad.block, slot) as u16;
        emit(view, lighting, &q.pos, &q.uv, &light, FACE_NORMALS[face], tex, FACE_SHADE[face] as u16, out);
    }
}

/// A world-space quad that is not on the block grid (entities, items).
#[derive(Clone, Copy, Debug)]
pub struct FreeQuad {
    pub pos: [[f32; 3]; 4],
    /// Texels (16 per block); must stay non-negative.
    pub uv: [[f32; 2]; 4],
    /// Texture index (`Textures::index`).
    pub tex: u16,
    /// Directional shade, 0..=256.
    pub shade: u16,
    /// Brightness 0..=255 (already including time of day).
    pub light: f32,
}

fn setup_free_quads(view: &View, lighting: &Lighting, quads: &[FreeQuad], out: &mut Vec<Tri>) {
    for q in quads {
        let (p0, p1, p3) = (Vec3::from(q.pos[0]), Vec3::from(q.pos[1]), Vec3::from(q.pos[3]));
        let n = (p1 - p0).cross(p3 - p0).normalize();
        // Cull faces pointing away (corners are counter-clockwise seen from outside).
        if n.dot(view.pos - p0) <= 0.0 {
            continue;
        }
        emit(view, lighting, &q.pos, &q.uv, &[q.light; 4], [n.x, n.y, n.z], q.tex, q.shade, out);
    }
}

/// Transforms, frustum-rejects, near-clips and projects one quad, then
/// appends its triangles.
#[allow(clippy::too_many_arguments)]
#[inline]
fn emit(
    view: &View,
    lighting: &Lighting,
    pos: &[[f32; 3]; 4],
    uv: &[[f32; 2]; 4],
    light: &[f32; 4],
    normal: [f32; 3],
    tex: u16,
    shade: u16,
    out: &mut Vec<Tri>,
) {
    let mut cv = [ClipVert::default(); 4];
    let mut all_out = 0x1F;
    let mut all_front = true;
    for c in 0..4 {
        let (x, y, z) = view.to_view(Vec3::from(pos[c]));
        all_out &= view.outcode(x, y, z);
        all_front &= z >= NEAR;
        cv[c] = ClipVert { x, y, z, u: uv[c][0], v: uv[c][1], l: light[c] };
    }
    if all_out != 0 {
        return;
    }

    // Mip factor: texels per pixel grow with depth and with how obliquely
    // the face is seen (cos between normal and the view ray).
    let lod_k = if lighting.mip_scale > 0.0 {
        let centre = Vec3::new(
            (pos[0][0] + pos[2][0]) * 0.5,
            (pos[0][1] + pos[2][1]) * 0.5,
            (pos[0][2] + pos[2][2]) * 0.5,
        );
        let to = centre - view.pos;
        let cos = (to.x * normal[0] + to.y * normal[1] + to.z * normal[2]).abs() / to.length().max(1e-4);
        lighting.mip_scale / cos.max(MIN_COS)
    } else {
        0.0
    };

    let mut clipped = [ClipVert::default(); 8];
    let poly: &[ClipVert] = if all_front {
        &cv
    } else {
        let n = clip_near(&cv, &mut clipped);
        &clipped[..n]
    };
    if poly.len() < 3 {
        return;
    }

    let mut pv = [Vert::default(); 8];
    for (i, c) in poly.iter().enumerate() {
        pv[i] = view.project(*c);
    }
    for i in 1..poly.len() - 1 {
        let v = [pv[0], pv[i], pv[i + 1]];
        let min_y = v[0].y.min(v[1].y).min(v[2].y);
        let max_y = v[0].y.max(v[1].y).max(v[2].y);
        let min_x = v[0].x.min(v[1].x).min(v[2].x);
        let max_x = v[0].x.max(v[1].x).max(v[2].x);
        // Rows whose pixel centres fall inside [min_y, max_y].
        let y0 = (min_y - 0.5).ceil().max(0.0);
        let y1 = (max_y - 0.5).floor().min(view.h - 1.0);
        if y0 > y1 || max_x < 0.0 || min_x > view.w {
            continue;
        }
        out.push(Tri { v, lod_k, tex, shade, y0: y0 as i16, y1: y1 as i16 });
    }
}
struct Fog {
    start: f32,
    scale: f32,
    color: u32,
}

#[allow(clippy::too_many_arguments)]
#[inline(always)]
fn raster_tri(
    t: &Tri,
    y_lo: usize,
    y_hi: usize,
    width: usize,
    color: &mut [u32],
    depth: &mut [f32],
    tex: &[u32],
    fog: &Fog,
    simd: bool,
) {
    let [a, mut b, mut c] = t.v;
    let mut area = (b.x - a.x) * (c.y - a.y) - (b.y - a.y) * (c.x - a.x);
    if area.abs() < 1e-6 {
        return;
    }
    if area < 0.0 {
        std::mem::swap(&mut b, &mut c);
        area = -area;
    }
    let inv_area = 1.0 / area;

    // Screen-space gradients of the linearly interpolated attributes.
    let grad = |fa: f32, fb: f32, fc: f32| {
        let dx = ((fb - fa) * (c.y - a.y) - (fc - fa) * (b.y - a.y)) * inv_area;
        let dy = ((fc - fa) * (b.x - a.x) - (fb - fa) * (c.x - a.x)) * inv_area;
        (dx, dy)
    };
    let (diw_dx, diw_dy) = grad(a.iw, b.iw, c.iw);
    let (duw_dx, duw_dy) = grad(a.uw, b.uw, c.uw);
    let (dvw_dx, dvw_dy) = grad(a.vw, b.vw, c.vw);
    let (dlw_dx, dlw_dy) = grad(a.lw, b.lw, c.lw);
    let step = Attr { iw: diw_dx, uw: duw_dx, vw: dvw_dx, lw: dlw_dx };

    let min_x = a.x.min(b.x).min(c.x);
    let max_x = a.x.max(b.x).max(c.x);
    let x0 = (min_x - 0.5).ceil().max(0.0) as usize;
    let x1 = ((max_x - 0.5).floor()).min(width as f32 - 1.0);
    if x1 < 0.0 || (x0 as f32) > x1 {
        return;
    }
    let x1 = x1 as usize;
    let y0 = (t.y0 as usize).max(y_lo);
    let y1 = (t.y1 as usize).min(y_hi - 1);

    // Edge functions: e(P) = (q.x - p.x)(P.y - p.y) - (q.y - p.y)(P.x - p.x).
    let edge = |p: Vert, q: Vert, x: f32, y: f32| (q.x - p.x) * (y - p.y) - (q.y - p.y) * (x - p.x);
    let (s0, s1, s2) = (-(c.y - b.y), -(a.y - c.y), -(b.y - a.y));
    let inv = |s: f32| if s != 0.0 { 1.0 / s } else { 0.0 };
    let inv_s = [inv(s0), inv(s1), inv(s2)];

    let shading = Shading {
        tex,
        shade: t.shade as u32,
        lod_k: t.lod_k,
        fog_start: fog.start,
        fog_scale: fog.scale,
        fog_color: fog.color,
    };
    let width_n = (x1 - x0) as f32;
    for y in y0..=y1 {
        let py = y as f32 + 0.5;
        let px = x0 as f32 + 0.5;

        // Exact span of this row: solve e_k(px + n) = e_k + s_k * n >= 0 for
        // each edge, instead of testing every pixel of the bounding box.
        let (mut lo, mut hi) = (0.0f32, width_n);
        for (e, s, inv) in [(edge(b, c, px, py), s0, inv_s[0]), (edge(c, a, px, py), s1, inv_s[1]), (edge(a, b, px, py), s2, inv_s[2])] {
            if s > 0.0 {
                lo = lo.max((-e * inv).ceil());
            } else if s < 0.0 {
                hi = hi.min((-e * inv).floor());
            } else if e < 0.0 {
                hi = -1.0;
            }
        }
        if lo > hi {
            continue;
        }
        let (n_lo, n_hi) = (lo as usize, hi as usize);

        let (dx, dy) = (px + lo - a.x, py - a.y);
        let start = Attr {
            iw: a.iw + diw_dx * dx + diw_dy * dy,
            uw: a.uw + duw_dx * dx + duw_dy * dy,
            vw: a.vw + dvw_dx * dx + dvw_dy * dy,
            lw: a.lw + dlw_dx * dx + dlw_dy * dy,
        };
        let row = (y - y_lo) * width + x0;
        let span_color = &mut color[row + n_lo..=row + n_hi];
        let span_depth = &mut depth[row + n_lo..=row + n_hi];
        #[cfg(target_arch = "x86_64")]
        // Measured: AVX2 wins even on 1-3 pixel spans, so there is no
        // scalar fallback for short spans.
        if simd {
            // SAFETY: `simd` is only true when AVX2 + FMA were detected;
            // both slices have the same length.
            unsafe { crate::span::span_avx2(span_color, span_depth, start, step, &shading) };
            continue;
        }
        let _ = simd;
        span_scalar(span_color, span_depth, start, step, &shading);
    }
}
