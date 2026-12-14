//! Multithreaded CPU rasterizer.
//!
//! Frame pipeline:
//! 1. Frustum-cull draw items (16^3 sections) against the camera.
//! 2. Geometry phase (parallel): back-face cull, light (time of day), mip
//!    factor, transform, near-clip and project quads into screen-space
//!    triangles; each task bins its triangles into screen bands.
//! 3. Raster phase (parallel): each band clears itself (sky gradient) and
//!    rasterizes only the triangles binned to it: rows are cut into exact
//!    spans and shaded, by `band` with AVX2 or by the scalar `span`.
//!    Bands never overlap, so no locking is needed on the framebuffer.
//! 4. Sections that were hidden in the last frame skip phases 2 and 3: each
//!    band checks that they still are (`cull`). The few that are not go
//!    through a second, small pass.
//! 5. Per band, after the opaque geometry: translucent water blended over
//!    it, then clouds on sky pixels, then colour grading and vignette.

use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};

use kbx_jobs::{JobPool, SyncPtr};
use kbx_math::Vec3;
use kbx_native::geom::{GLOW, GeomCtx, Tri, Vert};
use kbx_voxel::Quad;
use kbx_voxel::mesh::FACE_NORMALS;

use crate::cull::{BoxRect, HiddenSet};
use crate::span::{Attr, LightColors, Shading, span_blend, span_scalar};
use crate::texture::{Slot, TEX_STRIDE, Textures};
use crate::vivid::{Vivid, tag_of};

pub(crate) const NEAR: f32 = 0.05;
/// Screen bands per thread (measured: 3 balances best on 12 threads).
const BANDS_PER_THREAD: usize = 3;
/// Side of a coarse depth tile, in pixels.
pub(crate) const TILE: usize = 8;
/// How many times smaller the mirror image of water is, each way.
const MIRROR_SCALE: usize = 2;
/// With fewer quads than this, the geometry phase runs on one thread.
const INLINE_QUADS: usize = 1000;
/// Default directional light per face (0..=256): +X, -X, +Y, -Y, +Z, -Z.
/// The game replaces it every frame from the sun's direction.
pub const DEFAULT_FACE_SHADE: [u16; 6] = [208, 188, 256, 140, 228, 172];
/// Mip bias: switch to the next level once a pixel covers this many texels.
const MIP_BIAS: f32 = 1.0 / 1.3;
/// Most foreshortening accounted for (very grazing angles blur instead of
/// shimmer; there is no anisotropic filtering).
const MIN_COS: f32 = 0.2;

#[derive(Clone, Copy)]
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
    /// Items skipped whole: behind nearer terrain.
    pub items_hidden: usize,
    /// Items that were hidden in the last frame and are not any more.
    pub items_late: usize,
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
    /// Sky and block light, 0..=255.
    ls: f32,
    lb: f32,
}

pub(crate) struct View {
    pub pos: Vec3,
    pub r: Vec3,
    pub u: Vec3,
    pub f: Vec3,
    pub fpx: f32,
    pub cx: f32,
    pub cy: f32,
    tan_x: f32,
    tan_y: f32,
    pub w: f32,
    pub h: f32,
    /// Nothing below this height is drawn.
    clip: f32,
    /// Frustum planes: normal and least distance of the points inside (with
    /// a little slack for rounding), relative to the camera.
    planes: [(Vec3, f32); 5],
}

impl View {
    pub fn new(cam: &Camera, width: usize, height: usize) -> View {
        let (w, h) = (width as f32, height as f32);
        let tan_y = (cam.fov_y * 0.5).tan();
        let (r, u, f) = cam.basis();
        let tan_x = tan_y * w / h;
        View {
            planes: [
                (f * tan_x - r, -1e-3),
                (f * tan_x + r, -1e-3),
                (f * tan_y - u, -1e-3),
                (f * tan_y + u, -1e-3),
                (f, NEAR - 1e-3),
            ],
            pos: cam.pos,
            r,
            u,
            f,
            fpx: (h * 0.5) / tan_y,
            cx: w * 0.5,
            cy: h * 0.5,
            tan_x,
            tan_y,
            w,
            h,
            clip: f32::NEG_INFINITY,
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

    /// Where on the screen a ball may be seen: first and last column and
    /// row. `None` if nowhere.
    pub fn ball(&self, centre: Vec3, radius: f32) -> Option<[f32; 4]> {
        let (x, y, z) = self.to_view(centre);
        if z < -radius {
            return None;
        }
        // Seen from the eye its edges are the two tangents, in each plane.
        let span = |a: f32| {
            let (d, n) = (a * a + z * z - radius * radius, z * z - radius * radius);
            if z <= radius + NEAR || d <= 0.0 {
                return [f32::MIN, f32::MAX]; // around the eye, or next to it
            }
            let r = radius * d.sqrt();
            [(a * z - r) / n, (a * z + r) / n]
        };
        let ([x0, x1], [y0, y1]) = (span(x), span(y));
        // (Rows go down.)
        let b = [
            self.cx + x0 * self.fpx,
            self.cx + x1 * self.fpx,
            self.cy - y1 * self.fpx,
            self.cy - y0 * self.fpx,
        ];
        (b[0] < self.w && b[1] > 0.0 && b[2] < self.h && b[3] > 0.0).then_some(b)
    }

    /// Whether any of the box is on the inner side of every plane: for each
    /// plane, only the corner that is farthest along it matters.
    fn aabb_visible(&self, min: Vec3, max: Vec3) -> bool {
        let (lo, hi) = (min - self.pos, max - self.pos);
        self.planes.iter().all(|&(n, d)| {
            let far = |n: f32, lo: f32, hi: f32| if n > 0.0 { n * hi } else { n * lo };
            far(n.x, lo.x, hi.x) + far(n.y, lo.y, hi.y) + far(n.z, lo.z, hi.z) >= d
        })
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
            sw: c.ls * iw,
            bw: c.lb * iw,
        }
    }
}

/// Output of one geometry task: its triangles, plus per screen band the
/// indices of the triangles that touch that band (in submission order).
/// Water triangles go to a second list: drawn after everything opaque.
#[derive(Default)]
struct TaskOut {
    tris: Vec<Tri>,
    bins: Vec<Vec<u32>>,
    water: Vec<Tri>,
    water_bins: Vec<Vec<u32>>,
}

impl TaskOut {
    fn clear(&mut self, bands: usize) {
        self.tris.clear();
        self.water.clear();
        for bins in [&mut self.bins, &mut self.water_bins] {
            bins.resize_with(bands, Vec::new);
            bins.iter_mut().for_each(Vec::clear);
        }
    }

    /// Records every band each triangle touches, so a band only visits its
    /// own triangles.
    fn bin(&mut self, band_h: usize) {
        for (tris, bins) in [
            (&self.tris, &mut self.bins),
            (&self.water, &mut self.water_bins),
        ] {
            for (i, tri) in tris.iter().enumerate() {
                for b in tri.y0 as usize / band_h..=tri.y1 as usize / band_h {
                    bins[b].push(i as u32);
                }
            }
        }
    }
}

/// Per-frame values the geometry phase needs besides the camera.
struct Lighting {
    /// Vivid mode: `shade` says which face it is, and shining is lit later.
    vivid: bool,
    /// Texels per pixel at depth 1 for a surface facing the camera.
    mip_scale: f32,
    face_shade: [u16; 6],
}

/// A flat cloud layer: a tiling density texture at a fixed height, drawn on
/// sky pixels by intersecting each view ray with its plane.
pub struct Clouds {
    /// `size * size` cloud coverage (0 = clear sky, 255 = opaque cloud);
    /// `size` must be a power of two.
    pub coverage: Vec<u8>,
    pub size: usize,
    /// Height of the layer (world y).
    pub height: f32,
    /// Blocks per texel.
    pub texel: f32,
    /// Wind offset in blocks (x, z).
    pub offset: [f32; 2],
    pub color: u32,
    /// Overall opacity 0..1.
    pub opacity: f32,
}

/// Translucency of water, out of 256.
pub(crate) const WATER_ALPHA: u32 = 150;

pub struct Renderer {
    pub width: usize,
    pub height: usize,
    /// Final image, 0x00RRGGBB, top-down rows.
    pub color: Vec<u32>,
    depth: Vec<f32>,
    /// Coarse depth, 8x8 pixels per entry (see `band`).
    tile_min: Vec<f32>,
    tile_dirty: Vec<u8>,
    hidden: HiddenSet,
    /// Modern lighting, if the player wants it (see `vivid`).
    pub vivid: Option<Box<Vivid>>,
    /// Output of the geometry tasks, per pass.
    lists: [Vec<Mutex<TaskOut>>; 2],
    row_sky: Vec<u32>,
    /// Sky colour straight up; the horizon colour is also the fog colour.
    pub sky_zenith: u32,
    pub sky_horizon: u32,
    pub fog_start: f32,
    pub fog_end: f32,
    /// Light colours for this frame (sun, skylight, lamps): time of day.
    pub light: LightColors,
    /// Directional shade per face (+X, -X, +Y, -Y, +Z, -Z), 0..=256: faces
    /// turned to the sun are brighter.
    pub face_shade: [u16; 6],
    pub clouds: Option<Clouds>,
    /// Colour grading (tone curve, warm highlights, cool shadows) + vignette.
    pub grading: bool,
    /// Grading tone curve per channel, pre-shifted into place (r<<16, g<<8, b).
    lut: [[u32; 256]; 3],
    vig_x: Vec<u16>,
    vig_y: Vec<u16>,
    pub mipmaps: bool,
    /// Vivid mode: the world turned over at the height of the water, smaller,
    /// for the water to mirror; and that height, if it was drawn.
    mirror: Option<(Box<Renderer>, f32)>,
    mirrored: bool,
    /// There was the surface of some water to see in the last frame.
    wet: bool,
    /// This one is a mirror image: nothing below here, and no water.
    clip: Option<f32>,
    /// Use the AVX2 rasterizer (only settable when the CPU supports it).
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
            tile_min: vec![0.0; width.div_ceil(TILE) * height.div_ceil(TILE)],
            tile_dirty: vec![0; width.div_ceil(TILE) * height.div_ceil(TILE)],
            hidden: HiddenSet::new(),
            vivid: None,
            lists: Default::default(),
            row_sky: vec![0; height],
            sky_zenith: 0x5E8FD8,
            sky_horizon: 0xA8C8EC,
            fog_start: 60.0,
            fog_end: 100.0,
            light: LightColors {
                sun: [225, 195, 145],
                sky: [50, 70, 110],
                lamp: [256, 168, 86],
            },
            face_shade: DEFAULT_FACE_SHADE,
            clouds: None,
            grading: true,
            lut: grading_lut(),
            vig_x: vignette(width, 0.20),
            vig_y: vignette(height, 0.26),
            mipmaps: true,
            mirror: None,
            mirrored: false,
            wet: false,
            clip: None,
            simd: Self::simd_supported(),
            stats: RenderStats::default(),
        }
    }

    /// Whether this CPU can run the AVX2 rasterizer.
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

    /// Whether frames are drawn in vivid mode: it needs AVX2.
    pub fn vivid_on(&self) -> bool {
        self.simd && self.vivid.is_some()
    }

    /// Turns vivid mode on or off; returns whether it is active.
    pub fn set_vivid(&mut self, on: bool) -> bool {
        if on && self.vivid.is_none() && Self::simd_supported() {
            self.vivid = Some(Box::new(Vivid::new(self.width, self.height)));
        } else if !on {
            self.vivid = None;
        }
        self.vivid_on()
    }

    pub fn simd(&self) -> bool {
        self.simd
    }

    /// Enables the AVX2 path if supported; returns whether it is active.
    pub fn set_simd(&mut self, on: bool) -> bool {
        self.simd = on && Self::simd_supported();
        self.simd
    }

    /// The planes of the view frustum, relative to the camera: normal, and
    /// the least distance along it of the points inside.
    pub fn frustum_planes(&self, cam: &Camera) -> [(Vec3, f32); 5] {
        View::new(cam, self.width, self.height).planes
    }

    /// Projects a direction (a point at infinity) to the screen.
    pub fn project_dir(&self, cam: &Camera, dir: Vec3) -> Option<(f32, f32)> {
        let v = View::new(cam, self.width, self.height);
        let z = dir.dot(v.f);
        if z <= 0.01 {
            return None;
        }
        Some((
            v.cx + dir.dot(v.r) * v.fpx / z,
            v.cy - dir.dot(v.u) * v.fpx / z,
        ))
    }

    /// Projects a world point to the screen (None if behind the camera).
    pub fn project_point(&self, cam: &Camera, p: Vec3) -> Option<(f32, f32)> {
        let v = View::new(cam, self.width, self.height);
        let (x, y, z) = v.to_view(p);
        if z <= NEAR {
            return None;
        }
        Some((v.cx + x * v.fpx / z, v.cy - y * v.fpx / z))
    }

    /// Draws a disc on sky pixels only (sun, moon), with a soft edge.
    pub fn draw_sky_disc(&mut self, cam: &Camera, dir: Vec3, radius: f32, color: u32) {
        let Some((sx, sy)) = self.project_dir(cam, dir) else {
            return;
        };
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

    /// Whether a light may light anything in the image, or in the one that
    /// water mirrors.
    pub fn light_matters(&self, cam: &Camera, l: &crate::vivid::PointLight) -> bool {
        self.wet
            || View::new(cam, self.width, self.height)
                .ball(l.pos, l.radius)
                .is_some()
    }

    /// Whether `render_mirror` would draw anything: there is water in sight.
    pub fn wants_mirror(&self) -> bool {
        self.vivid_on() && self.wet
    }

    /// Vivid mode, before `render`: draws what the water of the view will
    /// mirror, whether it is on the screen or not. `near`: every item around
    /// the camera, seen or not, the nearest first.
    pub fn render_mirror(
        &mut self,
        cam: &Camera,
        near: &[DrawItem],
        free: &[FreeQuad],
        textures: &Textures,
        pool: &JobPool,
    ) {
        self.mirrored = false;
        if !self.wants_mirror() {
            return;
        }
        let view = View::new(cam, self.width, self.height);
        let Some(plane) = crate::vivid::mirror_height(
            near.iter().filter(|it| view.aabb_visible(it.min, it.max)),
            cam.pos,
        ) else {
            return;
        };
        // Half the pixels each way: waves blur it anyway.
        let size = (
            (self.width / MIRROR_SCALE).next_multiple_of(8),
            (self.height / MIRROR_SCALE).max(2),
        );
        let (mut m, _) = match self.mirror.take() {
            Some(m) if (m.0.width, m.0.height) == size => m,
            _ => (Box::new(Renderer::new(size.0, size.1)), 0.0),
        };
        m.set_vivid(true);
        (m.grading, m.clouds, m.clip) = (false, None, Some(plane));
        (m.fog_start, m.fog_end, m.mipmaps) = (self.fog_start, self.fog_end, self.mipmaps);
        let (v, w) = (self.vivid.as_mut().unwrap(), m.vivid.as_mut().unwrap());
        v.cast_moving(free);
        v.lend(w);
        let under = Vec3::new(cam.pos.x, 2.0 * plane - cam.pos.y, cam.pos.z);
        m.render(
            &Camera {
                pos: under,
                yaw: cam.yaw,
                pitch: -cam.pitch,
                fov_y: cam.fov_y,
            },
            near,
            free,
            textures,
            pool,
        );
        self.vivid.as_mut().unwrap().lend(m.vivid.as_mut().unwrap());
        // `lend` copies the moment too: both have the same one.
        self.mirror = Some((m, plane));
        self.mirrored = true;
    }

    /// Draws rain or snow over the finished image, behind what is nearer.
    /// `q` says which and how; the camera and the screen are filled in here.
    pub fn draw_fall(
        &mut self,
        cam: &Camera,
        q: &kbx_native::fall::Fall,
        top: &[f32],
        seed: &[f32],
        pool: &JobPool,
    ) {
        let v = View::new(cam, self.width, self.height);
        let xyz = |v: Vec3| [v.x, v.y, v.z];
        let q = kbx_native::fall::Fall {
            r: xyz(v.r),
            u: xyz(v.u),
            f: xyz(v.f),
            fpx: v.fpx,
            cx: v.cx,
            cy: v.cy,
            w: self.width as i32,
            h: self.height as i32,
            ..q.clone()
        };
        // Every band places all the drops (cheap) and draws its part.
        let bands = pool.threads();
        let rows = self.height.div_ceil(bands);
        let (color, depth) = (
            SyncPtr(self.color.as_mut_ptr()),
            SyncPtr(self.depth.as_mut_ptr()),
        );
        let h = self.height;
        pool.run(bands, |b| {
            let part = kbx_native::fall::Fall {
                y0: (b * rows).min(h) as i32,
                y1: ((b + 1) * rows).min(h) as i32,
                ..q.clone()
            };
            // SAFETY: the buffers have the size of the image; bands cover
            // disjoint rows.
            unsafe { kbx_native::fall::draw(&part, top, color.get(), depth.get(), seed) };
        });
    }

    /// Draws `items`. Pass them sorted near to far: the order is preserved
    /// through the pipeline, so the depth test rejects hidden pixels early.
    pub fn render(
        &mut self,
        cam: &Camera,
        items: &[DrawItem],
        free: &[FreeQuad],
        textures: &Textures,
        pool: &JobPool,
    ) {
        let mut view = View::new(cam, self.width, self.height);
        view.clip = self.clip.unwrap_or(f32::NEG_INFINITY);
        let lighting = Lighting {
            mip_scale: if self.mipmaps {
                16.0 / view.fpx * MIP_BIAS
            } else {
                0.0
            },
            // Vivid mode lights each pixel later: here, which face it is.
            face_shade: if self.vivid_on() {
                [0, 1, 2, 3, 4, 5]
            } else {
                self.face_shade
            },
            vivid: self.vivid_on(),
        };
        self.update_sky_rows(&view);

        // 1. Frustum culling.
        let visible: Vec<&DrawItem> = items
            .iter()
            .filter(|it| view.aabb_visible(it.min, it.max))
            .collect();

        // 2. Screen bands: whole rows of 8x8 depth tiles.
        let band_h = self
            .height
            .div_ceil(pool.threads() * BANDS_PER_THREAD)
            .next_multiple_of(TILE);
        let bands = self.height.div_ceil(band_h);
        let tiles_x = self.width.div_ceil(TILE);
        let tasks = pool.threads() * 4;
        for lists in &mut self.lists {
            if lists.len() != tasks {
                *lists = (0..tasks).map(|_| Mutex::new(TaskOut::default())).collect();
            }
            for l in lists {
                l.get_mut().unwrap().clear(bands);
            }
        }
        let total_quads: usize = visible.iter().map(|it| it.quads.len()).sum();
        // What was hidden in the last frame most likely still is: those items
        // wait until the rest is drawn (see `cull`).
        let (now, later): (Vec<&DrawItem>, Vec<&DrawItem>) = if self.simd {
            visible
                .iter()
                .partition(|it| !self.hidden.contains(it.origin))
        } else {
            (visible.clone(), Vec::new())
        };
        #[cfg_attr(not(target_arch = "x86_64"), allow(unused_mut))]
        let mut rects: Vec<BoxRect> = Vec::new();
        #[cfg(target_arch = "x86_64")]
        if self.simd {
            // SAFETY: `simd` is only true when AVX2 was detected.
            unsafe {
                crate::cull::box_rects(
                    &view,
                    now.iter().chain(&later).map(|it| (it.min, it.max)),
                    &mut rects,
                )
            };
        }
        let seen: Vec<AtomicBool> = rects.iter().map(|_| AtomicBool::new(false)).collect();
        let redo: Vec<AtomicBool> = (0..bands).map(|_| AtomicBool::new(false)).collect();

        // The mirror image was drawn with the shadows of what moves.
        let mirrored = std::mem::take(&mut self.mirrored);
        let reflection = self.clip.is_some();
        let frame = self.vivid_on().then(|| {
            let v = self.vivid.as_mut().unwrap();
            if !mirrored && !reflection {
                v.cast_moving(free);
            }
            v.frame(&view, self.fog_start, self.fog_end)
        });
        let mirror = self.mirror.as_ref().filter(|_| mirrored).map(|(m, plane)| {
            let under = Vec3::new(cam.pos.x, 2.0 * plane - cam.pos.y, cam.pos.z);
            let v = View::new(
                &Camera {
                    pos: under,
                    yaw: cam.yaw,
                    pitch: -cam.pitch,
                    fov_y: cam.fov_y,
                },
                m.width,
                m.height,
            );
            crate::vivid::mirror_of(&v, plane - cam.pos.y, &m.color)
        });
        let Renderer {
            vivid: vivid_state,
            width,
            height,
            color,
            depth,
            tile_min,
            tile_dirty,
            lists,
            row_sky,
            sky_horizon,
            fog_start,
            fog_end,
            simd,
            hidden,
            light,
            clouds,
            grading,
            lut,
            vig_x,
            vig_y,
            ..
        } = self;
        let (width, height, simd, light, grading) = (*width, *height, *simd, *light, *grading);
        let (clouds, lut, vig_x, vig_y, row_sky) = (&*clouds, &*lut, &*vig_x, &*vig_y, &*row_sky);
        let (lists, view, lighting) = (&*lists, &view, &lighting);
        let fog = Fog {
            start: *fog_start,
            scale: 256.0 / (*fog_end - *fog_start).max(1.0),
            color: *sky_horizon,
        };
        let (cptr, dptr) = (SyncPtr(color.as_mut_ptr()), SyncPtr(depth.as_mut_ptr()));
        let (tmin, tdirty) = (
            SyncPtr(tile_min.as_mut_ptr()),
            SyncPtr(tile_dirty.as_mut_ptr()),
        );

        let vivid = frame
            .as_ref()
            .map(|f| (f, vivid_state.as_mut().unwrap().buffers()));

        // Transforms and bins a run of items. Each task takes a contiguous
        // run with about the same number of quads: list order == item order.
        let geometry = |pass: usize, items: &[&DrawItem], free: &[FreeQuad]| {
            let quads: usize = items.iter().map(|it| it.quads.len()).sum();
            // A few quads are not worth waking the other threads.
            let tasks = if quads < INLINE_QUADS { 1 } else { tasks };
            let mut bounds = Vec::with_capacity(tasks + 1);
            bounds.push(0);
            let mut acc = 0;
            for (i, it) in items.iter().enumerate() {
                acc += it.quads.len();
                if acc * tasks >= quads * bounds.len() && bounds.len() < tasks {
                    bounds.push(i + 1);
                }
            }
            bounds.resize(tasks + 1, items.len());
            pool.run(tasks, |t| {
                let mut guard = lists[pass][t].lock().unwrap();
                let out = &mut *guard;
                if t == 0 {
                    setup_free_quads(view, lighting, free, vivid.is_some(), &mut out.tris);
                }
                for item in &items[bounds[t]..bounds[t + 1]] {
                    let origin = [item.origin.x, item.origin.y, item.origin.z];
                    setup_batch(
                        view,
                        lighting,
                        item.quads,
                        origin,
                        item.scale,
                        &mut out.tris,
                        &mut out.water,
                    );
                }
                if reflection {
                    out.water.clear();
                }
                out.bin(band_h);
            });
        };
        // Draws one pass, band by band: the second only touches the bands the
        // first left open.
        let raster = |pass: usize, bands: &[usize]| {
            let done: Vec<_> = lists[..=pass]
                .iter()
                .map(|l| l.iter().map(|m| m.lock().unwrap()).collect::<Vec<_>>())
                .collect();
            let done: Vec<Vec<&TaskOut>> = done
                .iter()
                .map(|l| l.iter().map(|g| &**g).collect())
                .collect();
            pool.run(bands.len(), |i| {
                let b = bands[i];
                let y_lo = b * band_h;
                let y_hi = (y_lo + band_h).min(height);
                let len = (y_hi - y_lo) * width;
                let (tile0, tiles) = (
                    y_lo / TILE * tiles_x,
                    (y_hi - y_lo).div_ceil(TILE) * tiles_x,
                );
                // SAFETY: bands cover disjoint row ranges of the buffers,
                // and whole rows of tiles.
                let (color, depth, tile_min, tile_dirty) = unsafe {
                    (
                        std::slice::from_raw_parts_mut(cptr.get().add(y_lo * width), len),
                        std::slice::from_raw_parts_mut(dptr.get().add(y_lo * width), len),
                        std::slice::from_raw_parts_mut(tmin.get().add(tile0), tiles),
                        std::slice::from_raw_parts_mut(tdirty.get().add(tile0), tiles),
                    )
                };
                if pass == 0 {
                    for (row, sky) in color.chunks_mut(width).zip(&row_sky[y_lo..y_hi]) {
                        row.fill(*sky);
                    }
                    depth.fill(0.0);
                    tile_min.fill(0.0);
                    tile_dirty.fill(0);
                }
                #[cfg(target_arch = "x86_64")]
                if simd {
                    let band = crate::band::Band {
                        color: color.as_mut_ptr(),
                        depth: depth.as_mut_ptr(),
                        textures: textures.data.as_ptr(),
                        width: width as u32,
                        y_lo: y_lo as u32,
                        y_hi: y_hi as u32,
                        fog_start: fog.start,
                        fog_scale: fog.scale,
                        fog_color: fog.color,
                        sun: light.sun,
                        sky: light.sky,
                        lamp: light.lamp,
                        tile_min: tile_min.as_mut_ptr(),
                        tile_dirty: tile_dirty.as_mut_ptr(),
                        mat: vivid.map_or(std::ptr::null_mut(), |(_, v)| {
                            v.mat.get().wrapping_add(y_lo * width)
                        }),
                        water: vivid.map_or(std::ptr::null_mut(), |(_, v)| {
                            v.water.get().wrapping_add(y_lo * width)
                        }),
                        water_mat: vivid.map_or(std::ptr::null_mut(), |(_, v)| {
                            v.water_mat.get().wrapping_add(y_lo * width)
                        }),
                    };
                    if let (Some((_, v)), 0) = (vivid, pass) {
                        // SAFETY: this band's rows.
                        unsafe { v.water.get().add(y_lo * width).write_bytes(0, len) };
                    }
                    // SAFETY: `simd` is only true when AVX2 + FMA were
                    // detected; the buffers are this band's own, and the
                    // indices were made from `out.tris` for this band.
                    unsafe {
                        for out in &done[pass] {
                            if vivid.is_some() {
                                crate::band::draw::<{ crate::band::SURFACE }>(
                                    &band,
                                    &out.tris,
                                    &out.bins[b],
                                );
                            } else {
                                crate::band::draw::<{ crate::band::OPAQUE }>(
                                    &band,
                                    &out.tris,
                                    &out.bins[b],
                                );
                            }
                        }
                        if pass == 0 {
                            // Which items are hidden behind all this? If a
                            // postponed one is not, the band must wait for it.
                            let rows = (y_lo / TILE) as u16..=((y_hi - 1) / TILE) as u16;
                            let mut open = false;
                            for (i, r) in rects.iter().enumerate() {
                                let postponed = i >= now.len();
                                if r.ty0 > *rows.end()
                                    || r.ty1 < *rows.start()
                                    || (!postponed && seen[i].load(Relaxed))
                                {
                                    continue;
                                }
                                if !crate::band::hidden(&band, r) {
                                    seen[i].store(true, Relaxed);
                                    open |= postponed;
                                }
                            }
                            if open {
                                redo[b].store(true, Relaxed);
                                return;
                            }
                        }
                        // Translucent water over the finished opaque image.
                        for out in done.iter().flatten() {
                            if vivid.is_some() {
                                crate::band::draw::<{ crate::band::WATER_SURFACE }>(
                                    &band,
                                    &out.water,
                                    &out.water_bins[b],
                                );
                            } else {
                                crate::band::draw::<{ crate::band::WATER }>(
                                    &band,
                                    &out.water,
                                    &out.water_bins[b],
                                );
                            }
                        }
                        if let Some((f, v)) = vivid {
                            crate::vivid::light_rows(f, v, y_lo..y_hi, width, color, depth);
                        }
                    }
                }
                if !simd {
                    for out in &done[pass] {
                        for &i in &out.bins[b] {
                            let t = &out.tris[i as usize];
                            let tex = &textures.data[t.tex as usize * TEX_STRIDE..][..TEX_STRIDE];
                            raster_tri(
                                t,
                                y_lo,
                                y_hi,
                                width,
                                color,
                                depth,
                                tex,
                                &fog,
                                &light,
                                Mode::Opaque,
                            );
                        }
                    }
                    for out in done.iter().flatten() {
                        for &i in &out.water_bins[b] {
                            let t = &out.water[i as usize];
                            let tex = &textures.data[t.tex as usize * TEX_STRIDE..][..TEX_STRIDE];
                            raster_tri(
                                t,
                                y_lo,
                                y_hi,
                                width,
                                color,
                                depth,
                                tex,
                                &fog,
                                &light,
                                Mode::Blend,
                            );
                        }
                    }
                }
                if let Some(cl) = clouds {
                    draw_clouds(cl, view, y_lo, y_hi, width, color, depth);
                }
                if grading && vivid.is_none() {
                    grade_rows(color, y_lo..y_hi, width, lut, vig_x, vig_y);
                }
            });
        };

        let (mut geometry_ms, mut raster_ms, mut skipped, mut wrong) = (0.0, 0.0, 0, 0);
        let timed = |ms: &mut f32, f: &dyn Fn()| {
            let t = std::time::Instant::now();
            f();
            *ms += t.elapsed().as_secs_f32() * 1000.0;
        };
        timed(&mut geometry_ms, &|| geometry(0, &now, free));
        timed(&mut raster_ms, &|| {
            raster(0, &(0..bands).collect::<Vec<_>>())
        });
        if simd {
            let mut late: Vec<&DrawItem> = Vec::new();
            for (i, it) in now.iter().chain(&later).enumerate() {
                if !seen[i].load(Relaxed) {
                    hidden.was_hidden(it.origin);
                } else if i < now.len() {
                    hidden.was_seen(it.origin);
                } else {
                    hidden.was_wrong(it.origin);
                    late.push(it);
                }
            }
            (skipped, wrong) = (later.len() - late.len(), late.len());
            if !late.is_empty() {
                timed(&mut geometry_ms, &|| geometry(1, &late, &[]));
                timed(&mut raster_ms, &|| {
                    raster(
                        1,
                        &(0..bands)
                            .filter(|&b| redo[b].load(Relaxed))
                            .collect::<Vec<_>>(),
                    )
                });
            }
        }

        // Vivid mode: water needs the whole lit image, and the glow the water.
        let surface = std::sync::atomic::AtomicU32::new(0);
        if let Some((f, v)) = vivid.filter(|_| !reflection) {
            let wet = lists
                .iter()
                .flatten()
                .any(|l| !l.lock().unwrap().water.is_empty());
            timed(&mut raster_ms, &|| {
                let image = (cptr, dptr);
                if wet {
                    let tops = crate::vivid::tops(v, width, height);
                    let mut f = f.clone();
                    f.top = tops.as_ptr();
                    f.mirror = mirror.as_ref().map_or(std::ptr::null(), |m| m);
                    let f = &f;
                    pool.run(bands, |b| {
                        // SAFETY: each band writes its own rows, and only
                        // pixels with water, which are never mirrored.
                        let n = unsafe {
                            crate::vivid::water_rows(
                                f,
                                v,
                                b * band_h..((b + 1) * band_h).min(height),
                                width,
                                height,
                                image,
                            )
                        };
                        surface.fetch_add(n as u32, Relaxed);
                    });
                }
                let glow = crate::vivid::glow(f, v, width, height, image.1.get(), pool);
                pool.run(bands, |b| {
                    let rows = b * band_h..((b + 1) * band_h).min(height);
                    // SAFETY: bands cover disjoint rows.
                    let color = unsafe {
                        std::slice::from_raw_parts_mut(
                            cptr.get().add(rows.start * width),
                            rows.len() * width,
                        )
                    };
                    crate::vivid::add_glow(&glow, rows.clone(), width, color);
                    if grading {
                        grade_rows(color, rows, width, lut, vig_x, vig_y);
                    }
                });
            });
        }

        self.wet = surface.into_inner() > 0;
        self.stats = RenderStats {
            items_total: items.len(),
            items_visible: visible.len(),
            items_hidden: skipped,
            items_late: wrong,
            quads: total_quads,
            triangles: self
                .lists
                .iter()
                .flatten()
                .map(|l| l.lock().unwrap())
                .map(|l| l.tris.len() + l.water.len())
                .sum(),
            geometry_ms,
            raster_ms,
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

/// Tone curve per channel: a gentle S-curve for contrast, warm highlights
/// and slightly lifted, cool shadows (the Kebitx grade).
fn grading_lut() -> [[u32; 256]; 3] {
    let mut lut = [[0u32; 256]; 3];
    for v in 0..256 {
        let x = v as f32 / 255.0;
        let s = x * x * (3.0 - 2.0 * x);
        let y = x + (s - x) * 0.35;
        let ch = [
            y * 1.04 - 0.01,             // red: warmer highlights
            y,                           // green
            y * 0.95 + 0.04 * (1.0 - y), // blue: cooler, lifted shadows
        ];
        for k in 0..3 {
            lut[k][v] = ((ch[k].clamp(0.0, 1.0) * 255.0 + 0.5) as u32) << (16 - 8 * k);
        }
    }
    lut
}

/// Vignette weights along one axis (256 = no darkening).
fn vignette(n: usize, strength: f32) -> Vec<u16> {
    (0..n)
        .map(|i| {
            let d = (i as f32 + 0.5) / n as f32 * 2.0 - 1.0;
            ((1.0 - strength * d * d) * 256.0) as u16
        })
        .collect()
}

/// Tone curve and vignette over rows `ys` (the band starts at `ys.start`).
/// Exact per channel: `(lut[c] * v) >> 8`, done on r and b at once (the
/// products never overlap: b * v < 2^16) and g on its own.
fn grade_rows(
    color: &mut [u32],
    ys: std::ops::Range<usize>,
    width: usize,
    lut: &[[u32; 256]; 3],
    vig_x: &[u16],
    vig_y: &[u16],
) {
    let y0 = ys.start;
    for y in ys {
        kbx_native::post::grade_row(
            &mut color[(y - y0) * width..][..width],
            lut,
            vig_x,
            vig_y[y] as u32,
        );
    }
}

/// Clouds on the sky pixels (depth 0) of rows `y_lo..y_hi`. With no camera
/// roll, a row's view rays share their vertical component, so the cloud
/// plane distance is per row and the hit point moves linearly along it:
/// 16.16 fixed point, and texels whose 2x2 footprint is clear are skipped.
fn draw_clouds(
    cl: &Clouds,
    v: &View,
    y_lo: usize,
    y_hi: usize,
    width: usize,
    color: &mut [u32],
    depth: &[f32],
) {
    let size_f = cl.size as f32;
    let cov = &cl.coverage[..];
    for y in y_lo..y_hi {
        let ay = (v.cy - y as f32 - 0.5) / v.fpx;
        let dy = v.f.y + v.u.y * ay;
        let t = (cl.height - v.pos.y) / dy;
        if dy <= 0.02 || t <= 0.0 {
            continue; // looking below the horizon, or above the clouds
        }
        // Fade towards the horizon (far away) so the layer has no hard edge.
        let fade = (1.0 - t * dy.max(0.05) / 260.0).clamp(0.0, 1.0) * (dy * 6.0).min(1.0);
        let k = (cl.opacity * fade * 256.0) as u32; // row strength, 0..=256
        if k == 0 {
            continue;
        }
        let row = &mut color[(y - y_lo) * width..][..width];
        let drow = &depth[(y - y_lo) * width..][..width];
        let dir_at = |x: f32| {
            let ax = (x + 0.5 - v.cx) / v.fpx;
            (
                v.f.x + v.r.x * ax + v.u.x * ay,
                v.f.z + v.r.z * ax + v.u.z * ay,
            )
        };
        let (dx0, dz0) = dir_at(0.0);
        let (dx1, dz1) = dir_at(1.0);
        let inv = 1.0 / cl.texel;
        let fix = |f: f32| (f * 65536.0) as i64 as i32;
        let u = fix(((v.pos.x + dx0 * t + cl.offset[0]) * inv).rem_euclid(size_f));
        let w = fix(((v.pos.z + dz0 * t + cl.offset[1]) * inv).rem_euclid(size_f));
        let (du, dw) = (fix((dx1 - dx0) * t * inv), fix((dz1 - dz0) * t * inv));
        kbx_native::post::clouds_row(row, drow, cov, cl.size, (u, w), (du, dw), k, cl.color);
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
                ls: a.ls + (b.ls - a.ls) * t,
                lb: a.lb + (b.lb - a.lb) * t,
            };
            n += 1;
        }
    }
    n
}

#[allow(clippy::too_many_arguments)]
/// By block: 1 water, 2 shines (classic mode draws its texture unlit; vivid
/// mode lights it itself), 4 and 8 its texture has no beginning across and
/// down, so each face may start anywhere in it.
static KIND: [[u8; 256]; 2] = {
    let mut t = [[0u8; 256]; 2];
    let mut i = 0;
    while i < 256 {
        let water = kbx_voxel::block::is_water(i as u8) as u8;
        let anywhere = {
            use kbx_voxel::block::*;
            match i as u8 {
                // Their sides have a top: moss or snow that hangs over.
                GRASS | FROST_NEEDLES => 4,
                STONE | DIRT | SAND | SNOW | COBBLE | MOSSY => 12,
                b if is_leaves(b) => 12,
                _ => 0,
            }
        };
        t[0][i] = water | ((kbx_voxel::block::emission(i as u8) > 0) as u8) << 1 | anywhere;
        t[1][i] = water | anywhere;
        i += 1;
    }
    t
};

/// Triangles of a whole section: the C kernel does every quad in front of
/// the camera; the few that cross the near plane go through the scalar
/// clipper, in their place in the order.
fn setup_batch(
    view: &View,
    lighting: &Lighting,
    quads: &[Quad],
    origin: [f32; 3],
    scale: f32,
    out: &mut Vec<Tri>,
    water: &mut Vec<Tri>,
) {
    let v3 = |v: Vec3| [v.x, v.y, v.z];
    let ctx = GeomCtx {
        pos: v3(view.pos),
        r: v3(view.r),
        u: v3(view.u),
        f: v3(view.f),
        fpx: view.fpx,
        cx: view.cx,
        cy: view.cy,
        tan_x: view.tan_x,
        tan_y: view.tan_y,
        w: view.w,
        h: view.h,
        mip_scale: lighting.mip_scale,
        origin,
        scale,
        clip: view.clip,
        kind: &KIND[lighting.vivid as usize],
        face_shade: lighting.face_shade,
    };
    // SAFETY: `Quad` is `repr(C)`, made of 16 `u8`s.
    let raw: &[[u8; 16]] =
        unsafe { std::slice::from_raw_parts(quads.as_ptr() as *const [u8; 16], quads.len()) };
    let mut i = 0;
    loop {
        // SAFETY: the mesher only makes faces 0..=5.
        i += unsafe { kbx_native::geom::setup(&ctx, &raw[i..], out, water) };
        if i >= quads.len() {
            break;
        }
        setup_quads(view, lighting, &quads[i..i + 1], origin, scale, out, water);
        i += 1;
    }
}

/// One quad at a time, with near-plane clipping.
fn setup_quads(
    view: &View,
    lighting: &Lighting,
    quads: &[Quad],
    origin: [f32; 3],
    scale: f32,
    out: &mut Vec<Tri>,
    water: &mut Vec<Tri>,
) {
    for quad in quads {
        let face = quad.face as usize;
        let axis = face / 2;
        // Back-face culling before decompressing: one subtraction per quad.
        let d = view.pos.get(axis) - quad.plane(origin, scale);
        if (face % 2 == 0 && d <= 0.0) || (face % 2 == 1 && d >= 0.0) {
            continue;
        }
        let mut q = quad.corners(origin, scale);
        let kind = KIND[lighting.vivid as usize][quad.block as usize];
        // (As in the C kernel.)
        let n = [quad.x, quad.y, quad.z]
            .iter()
            .zip(origin)
            .zip([0x9E37_79B1u32, 0x85EB_CA77, 0xC2B2_AE3D])
            .fold(0, |n, ((&p, o), k)| {
                n ^ (o as i32 + p as i32).wrapping_mul(k as i32)
            }) as u32;
        let n = n ^ n >> 15;
        for uv in &mut q.uv {
            uv[0] += if kind & 4 != 0 { (n & 15) as f32 } else { 0.0 };
            uv[1] += if kind & 8 != 0 {
                (n >> 4 & 15) as f32
            } else {
                0.0
            };
        }
        let sky: [f32; 4] = q.sky.map(|v| v as f32);
        let blk: [f32; 4] = q.blk.map(|v| v as f32);
        let slot = match face {
            2 => Slot::Top,
            3 => Slot::Bottom,
            _ => Slot::Side,
        };
        let tex = Textures::index(quad.block, slot) as u16;
        let target = if kbx_voxel::block::is_water(quad.block) {
            &mut *water
        } else {
            &mut *out
        };
        emit(
            view,
            lighting,
            &q.pos,
            &q.uv,
            &sky,
            &blk,
            FACE_NORMALS[face],
            tex,
            if kind & 2 != 0 {
                GLOW
            } else {
                lighting.face_shade[face]
            },
            target,
        );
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
    /// Sky light 0..=255 (the time of day is applied by the renderer).
    pub light: f32,
    /// Light of its own, 0..=255: the colour of lamps, day or night.
    pub glow: f32,
}

fn setup_free_quads(
    view: &View,
    lighting: &Lighting,
    quads: &[FreeQuad],
    vivid: bool,
    out: &mut Vec<Tri>,
) {
    for q in quads {
        let (p0, p1, p3) = (
            Vec3::from(q.pos[0]),
            Vec3::from(q.pos[1]),
            Vec3::from(q.pos[3]),
        );
        let n = (p1 - p0).cross(p3 - p0).normalize();
        // Cull faces pointing away (corners are counter-clockwise seen from outside).
        if n.dot(view.pos - p0) <= 0.0 {
            continue;
        }
        emit(
            view,
            lighting,
            &q.pos,
            &q.uv,
            &[q.light; 4],
            &[q.glow; 4],
            [n.x, n.y, n.z],
            q.tex,
            if vivid { tag_of(n) as u16 } else { q.shade },
            out,
        );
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
    sky: &[f32; 4],
    blk: &[f32; 4],
    normal: [f32; 3],
    tex: u16,
    shade: u16,
    out: &mut Vec<Tri>,
) {
    // In a mirror image nothing is under the water.
    if pos.iter().all(|p| p[1] <= view.clip) {
        return;
    }
    let pos = &pos.map(|[x, y, z]| [x, y.max(view.clip), z]);
    let mut cv = [ClipVert::default(); 4];
    let mut all_out = 0x1F;
    let mut all_front = true;
    for c in 0..4 {
        let (x, y, z) = view.to_view(Vec3::from(pos[c]));
        all_out &= view.outcode(x, y, z);
        all_front &= z >= NEAR;
        cv[c] = ClipVert {
            x,
            y,
            z,
            u: uv[c][0],
            v: uv[c][1],
            ls: sky[c],
            lb: blk[c],
        };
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
        let cos =
            (to.x * normal[0] + to.y * normal[1] + to.z * normal[2]).abs() / to.length().max(1e-4);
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
        out.push(Tri {
            v,
            lod_k,
            tex,
            shade,
            y0: y0 as i16,
            y1: y1 as i16,
        });
    }
}
struct Fog {
    start: f32,
    scale: f32,
    color: u32,
}

#[derive(Clone, Copy)]
enum Mode {
    /// The scalar reference (`band` draws opaque triangles with AVX2).
    Opaque,
    /// Translucent: blended, no depth write.
    Blend,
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
    light: &LightColors,
    mode: Mode,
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
    let (dsw_dx, dsw_dy) = grad(a.sw, b.sw, c.sw);
    let (dbw_dx, dbw_dy) = grad(a.bw, b.bw, c.bw);
    let step = Attr {
        iw: diw_dx,
        uw: duw_dx,
        vw: dvw_dx,
        sw: dsw_dx,
        bw: dbw_dx,
    };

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
        light: *light,
    };
    let width_n = (x1 - x0) as f32;
    for y in y0..=y1 {
        let py = y as f32 + 0.5;
        let px = x0 as f32 + 0.5;

        // Exact span of this row: solve e_k(px + n) = e_k + s_k * n >= 0 for
        // each edge, instead of testing every pixel of the bounding box.
        let (mut lo, mut hi) = (0.0f32, width_n);
        for (e, s, inv) in [
            (edge(b, c, px, py), s0, inv_s[0]),
            (edge(c, a, px, py), s1, inv_s[1]),
            (edge(a, b, px, py), s2, inv_s[2]),
        ] {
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
            sw: a.sw + dsw_dx * dx + dsw_dy * dy,
            bw: a.bw + dbw_dx * dx + dbw_dy * dy,
        };
        let row = (y - y_lo) * width + x0;
        let span_color = &mut color[row + n_lo..=row + n_hi];
        let span_depth = &mut depth[row + n_lo..=row + n_hi];
        match mode {
            Mode::Blend => span_blend(span_color, span_depth, start, step, &shading, WATER_ALPHA),
            Mode::Opaque => span_scalar(span_color, span_depth, start, step, &shading),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The AVX2 band rasterizer (coarse depth culling included) gives the
    /// scalar path's image and depths, bit for bit, on real terrain, also when
    /// sections are skipped or come late.
    #[test]
    fn avx2_frames_match_scalar() {
        if !Renderer::simd_supported() {
            return;
        }
        use kbx_voxel::block::{AIR, LAMP, WATER};
        use kbx_voxel::{mesh::mesh_column, worldgen::WorldGen};
        let g = WorldGen::new(1337);
        // Terrain with a lake up to height 52.
        let flooded = |cx, cz| {
            let mut c = g.generate(cx, cz);
            for i in 0..256 * 12 {
                let (x, y, z) = (i % 16, 41 + i / 256, i / 16 % 16);
                if c.get(x, y, z) == AIR {
                    c.set(x, y, z, WATER);
                }
            }
            // Lamps, which shine with their own colours.
            for i in 0..16 {
                c.set(i, 60 + i % 4, (i * 7) % 16, LAMP);
            }
            c
        };
        let mut meshes = Vec::new();
        for (cx, cz) in [
            (0, 0),
            (0, 1),
            (1, 0),
            (-1, 0),
            (0, -1),
            (1, 1),
            (-1, -1),
            (2, 1),
            (1, 2),
        ] {
            let cols: Vec<_> = (0..9)
                .map(|n| flooded(cx + n % 3 - 1, cz + n / 3 - 1))
                .collect();
            meshes.push((
                cx,
                cz,
                mesh_column(std::array::from_fn(|i| &cols[i]), (cx == 2) as u8),
            ));
        }
        let mut items = Vec::new();
        for (cx, cz, m) in &meshes {
            for (sy, quads) in m.sections.iter().enumerate() {
                let min = Vec3::new(*cx as f32 * 16.0, sy as f32 * 16.0, *cz as f32 * 16.0);
                items.push(DrawItem {
                    quads,
                    origin: min,
                    scale: (1 << m.lod) as f32,
                    min,
                    max: min + Vec3::new(16.0, 16.0, 16.0),
                });
            }
        }
        let (textures, pool) = (Textures::generate(), JobPool::new(2));
        let (mut hidden, mut late, mut wet) = (0, 0, 0);
        // Widths that are and are not multiples of the 8-pixel tiles.
        for (w, h) in [(320, 200), (333, 187), (5, 9)] {
            let (mut a, mut b) = (Renderer::new(w, h), Renderer::new(w, h));
            assert!(a.set_simd(true) && !b.set_simd(false));
            (a.fog_start, a.fog_end) = (20.0, 45.0);
            (b.fog_start, b.fog_end) = (20.0, 45.0);
            // Jumps between views, then a walk: what one frame hides, the next
            // may show.
            for k in 0..120 {
                let cam = if k < 20 {
                    let pos = Vec3::new(8.3, [50.9, 75.0, 57.0, 30.0][k % 4], 7.9);
                    Camera {
                        pos,
                        yaw: k as f32 * 0.7,
                        pitch: (k % 5) as f32 * 0.3 - 0.8,
                        fov_y: 1.2,
                    }
                } else {
                    let t = k as f32;
                    Camera {
                        pos: Vec3::new(t * 0.2, 46.0 + t * 0.12, 24.0 - t * 0.3),
                        yaw: t * 0.13,
                        pitch: -0.1,
                        fov_y: 1.2,
                    }
                };
                (a.mipmaps, b.mipmaps) = (k % 3 != 0, k % 3 != 0);
                a.render(&cam, &items, &[], &textures, &pool);
                b.render(&cam, &items, &[], &textures, &pool);
                hidden += a.stats.items_hidden;
                late += a.stats.items_late;
                wet += a
                    .lists
                    .iter()
                    .flatten()
                    .map(|l| l.lock().unwrap().water.len())
                    .sum::<usize>();
                assert!(a.color == b.color, "{w}x{h}, camera {k}: colour");
                assert!(
                    a.depth
                        .iter()
                        .zip(&b.depth)
                        .all(|(x, y)| x.to_bits() == y.to_bits()),
                    "{w}x{h}, camera {k}: depth"
                );
            }
        }
        assert!(
            hidden > 100 && late > 10 && wet > 5_000,
            "not exercised: {hidden} hidden, {late} late, {wet} water"
        );
    }

    /// Every point of a ball that is on the screen is inside what `ball`
    /// says, and that is not much more than needed.
    #[test]
    fn balls_are_seen_where_they_say() {
        let mut r = kbx_math::Rng::new(3);
        let (mut seen, mut close, mut none) = (0, 0, 0);
        for k in 0..3000 {
            let cam = Camera {
                pos: Vec3::new(1.0, 2.0, 3.0),
                yaw: k as f32,
                pitch: r.signed() * 1.5,
                fov_y: 1.2,
            };
            let v = View::new(&cam, 320, 200);
            let mut at = |m: f32| Vec3::new(r.signed(), r.signed(), r.signed()) * m;
            let (centre, radius) = (cam.pos + at(20.0), 0.5 + (k % 13) as f32);
            let b = v.ball(centre, radius);
            let mut edge = [f32::MAX, f32::MIN, f32::MAX, f32::MIN];
            for _ in 0..200 {
                let (x, y, z) = v.to_view(centre + at(1.0).normalize() * radius);
                let (sx, sy) = (v.cx + x * v.fpx / z, v.cy - y * v.fpx / z);
                if z > NEAR && (0.0..320.0).contains(&sx) && (0.0..200.0).contains(&sy) {
                    let b = b.expect("on the screen");
                    assert!(
                        b[0] <= sx + 0.1
                            && sx <= b[1] + 0.1
                            && b[2] <= sy + 0.1
                            && sy <= b[3] + 0.1,
                        "{b:?} {sx} {sy}"
                    );
                    edge = [
                        edge[0].min(sx),
                        edge[1].max(sx),
                        edge[2].min(sy),
                        edge[3].max(sy),
                    ];
                    seen += 1;
                }
            }
            none += b.is_none() as u32;
            close += b.is_some_and(|b| edge[0] - b[0] < 15.0 && b[1] - edge[1] < 15.0) as u32;
        }
        assert!(
            seen > 10_000 && none > 500 && close > 100,
            "{seen} {none} {close}"
        );
    }

    /// The C kernel gives exactly the triangles of the scalar path, in
    /// order, on real terrain: near-plane crossings, water and LOD included.
    #[test]
    fn batch_geometry_matches_scalar() {
        use kbx_voxel::{mesh::mesh_column, worldgen::WorldGen};
        let g = WorldGen::new(1337);
        let (mut clipped, mut wet) = (0, 0);
        for lod in [0u8, 1] {
            let mut cols: Vec<_> = (0..9).map(|n| g.generate(n % 3 - 1, n / 3 - 1)).collect();
            for i in 0..64 {
                cols[4].set(4 + i % 8, 53, 4 + i / 8, kbx_voxel::block::WATER); // a pool in the air
            }
            let mesh = mesh_column(std::array::from_fn(|i| &cols[i]), lod);
            for k in 0..40 {
                let pos = Vec3::new(
                    1.3 + (k % 7) as f32 * 2.0,
                    44.2 + (k % 9) as f32,
                    3.1 + (k % 5) as f32 * 2.3,
                );
                let cam = Camera {
                    pos,
                    yaw: k as f32 * 0.8,
                    pitch: (k % 6) as f32 * 0.4 - 1.0,
                    fov_y: 1.2,
                };
                let view = View::new(&cam, 960, 540);
                let lighting = Lighting {
                    mip_scale: if k % 4 == 0 { 0.0 } else { 0.03 },
                    face_shade: DEFAULT_FACE_SHADE,
                    vivid: k % 5 == 0,
                };
                for (sy, quads) in mesh.sections.iter().enumerate() {
                    let o = [0.0, sy as f32 * 16.0, 0.0];
                    let scale = (1 << lod) as f32;
                    let (mut a, mut b, mut c, mut d) = (vec![], vec![], vec![], vec![]);
                    setup_quads(&view, &lighting, quads, o, scale, &mut a, &mut b);
                    setup_batch(&view, &lighting, quads, o, scale, &mut c, &mut d);
                    assert!(a == c && b == d, "lod {lod}, camera {k}, section {sy}");
                    wet += b.len();
                    clipped += a
                        .iter()
                        .filter(|t| t.v.iter().any(|v| v.iw == 1.0 / NEAR))
                        .count();
                }
            }
        }
        assert!(
            clipped > 0 && wet > 0,
            "not exercised: clipped {clipped}, water {wet}"
        );
    }

    /// The packed grading pass equals the plain per-channel formula for every
    /// channel value and every vignette weight.
    #[test]
    fn packed_grading_is_exact() {
        let lut = grading_lut();
        let vig_x: Vec<u16> = (0..=255).collect();
        let vig_y = vec![256u16];
        for c in 0..256u32 {
            let mut row: Vec<u32> = (0..256)
                .map(|_| c << 16 | (255 - c) << 8 | (c * 7 & 255))
                .collect();
            let src = row.clone();
            grade_rows(&mut row, 0..1, 256, &lut, &vig_x, &vig_y);
            for (x, (&got, &p)) in row.iter().zip(&src).enumerate() {
                let v = x as u32;
                let ch = |k: usize, s: u32| {
                    (((lut[k][(p >> s & 255) as usize] >> (16 - 8 * k)) * v) >> 8) << s
                };
                assert_eq!(
                    got,
                    ch(0, 16) | ch(1, 8) | ch(2, 0),
                    "pixel {p:06x}, vignette {v}"
                );
            }
        }
    }
}
