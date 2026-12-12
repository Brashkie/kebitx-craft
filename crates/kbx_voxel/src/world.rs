//! The world: loaded columns, block access, streaming and ray picking.

use std::collections::{HashMap, HashSet};
use std::hash::{BuildHasher, Hasher};
use std::path::PathBuf;
use std::sync::Arc;

use kbx_math::Vec3;
use kbx_native::walk::{Grid, Node, START, walk};

use crate::block::{AIR, Block, FLOW_1, FLOW_7, is_solid, is_targetable};
use crate::chunk::{ALL_CONNECTED, CHUNK_H, CHUNK_W, Column, SECTIONS};
use crate::fluid::FluidQueue;
use crate::light::{copy_columns, new_block_buffer};
use crate::living::Living;
use crate::stream::{Done, Job, Streamer};
use crate::worldgen::WorldGen;

/// Jobs allowed in flight per streaming thread. Small enough that the queue
/// can be re-prioritised quickly when the player moves.
const IN_FLIGHT_PER_WORKER: usize = 3;
/// The same while nobody is playing yet: what comes back at once would make
/// a frame late, but there are no frames.
const IN_FLIGHT_LOADING: usize = 16;

pub struct RayHit {
    /// The block that was hit.
    pub block: [i32; 3],
    /// The empty cell in front of the hit face (where a new block goes).
    pub before: [i32; 3],
}

#[derive(Default, Clone, Copy, Debug)]
pub struct StreamStats {
    pub generated: usize,
    /// Of `generated`: read from disk instead of generated.
    pub loaded: usize,
    pub meshed: usize,
    /// Work still waiting after this call (columns to generate + to mesh).
    pub pending: usize,
}

/// Hash of column coordinates: one multiplication, instead of the standard
/// library's keyed hash (nobody picks these keys to attack us).
#[derive(Clone, Copy, Default)]
pub struct ColumnHash;

pub struct ColumnHasher(u64);

impl BuildHasher for ColumnHash {
    type Hasher = ColumnHasher;
    fn build_hasher(&self) -> ColumnHasher {
        ColumnHasher(0)
    }
}

impl Hasher for ColumnHasher {
    fn write(&mut self, bytes: &[u8]) {
        bytes.iter().for_each(|&b| self.write_i32(b as i32));
    }
    fn write_i32(&mut self, v: i32) {
        self.0 = (self.0.rotate_left(32) ^ v as u32 as u64).wrapping_mul(0x9E37_79B9_7F4A_7C15);
    }
    fn finish(&self) -> u64 {
        self.0 ^ self.0 >> 29
    }
}

/// The loaded columns, by chunk coordinates.
pub type Columns = HashMap<(i32, i32), Column, ColumnHash>;

pub struct World {
    pub columns: Columns,
    pub generator: Arc<WorldGen>,
    streamer: Streamer,
    pending_gen: HashSet<(i32, i32)>,
    pending_mesh: HashSet<(i32, i32)>,
    /// Recycled 3x3 region buffers (memory pool).
    spare: Vec<Box<[Block]>>,
    /// Columns farther than this many chunks are meshed at half resolution.
    pub lod_start: i32,
    /// Where modified columns are saved (`None` = no persistence).
    save_dir: Option<PathBuf>,
    /// Columns being written by a streaming thread; never regenerated until
    /// the save finishes, or the edit would be lost.
    pending_save: HashSet<(i32, i32)>,
    /// Cells whose water may need to move (see `fluid.rs`).
    pub(crate) fluid: FluidQueue,
    /// Columns whose flowing water waits for their neighbours.
    pub(crate) asleep: HashSet<(i32, i32)>,
    /// Columns made by the generator since the last `take_fresh`: nobody has
    /// changed them yet.
    fresh: Vec<(i32, i32)>,
    /// While the first columns load, before anybody plays.
    pub loading: bool,
    /// Server mode: no meshes are ever built.
    pub headless: bool,
    /// When set, every block change is recorded in `changes` (a server
    /// sends them to its clients).
    pub record_changes: bool,
    changes: Vec<([i32; 3], Block)>,
    /// Whether loose blocks fall and so on here (off in a client: its
    /// server does it).
    pub simulate: bool,
    pub(crate) living: Living,
    /// Grows when a mesh changes or a column goes: `sight` is then stale.
    mesh_version: u64,
    sight: Option<Sight>,
}

/// What the visibility walk needs to know of the columns around the camera.
/// Gathering it touches memory all over the world, and it seldom changes:
/// it is kept from frame to frame.
struct Sight {
    /// Chunk of the camera, view distance and `mesh_version` it is for.
    key: (i32, i32, i32, u64),
    grid: Grid,
    /// `grid.visited` before a walk: closed beyond the view distance.
    closed: Vec<u8>,
}

#[inline]
fn split(w: i32) -> (i32, usize) {
    let s = CHUNK_W as i32;
    (w.div_euclid(s), w.rem_euclid(s) as usize)
}

impl World {
    /// `stream_threads`: background threads for loading, generation, meshing
    /// and saving. `save_dir`: folder for modified columns (`None` = off).
    pub fn new(seed: u32, stream_threads: usize, save_dir: Option<PathBuf>) -> World {
        let generator = Arc::new(WorldGen::new(seed));
        World {
            columns: HashMap::default(),
            streamer: Streamer::new(stream_threads, Arc::clone(&generator), save_dir.clone()),
            generator,
            pending_gen: HashSet::new(),
            pending_mesh: HashSet::new(),
            spare: Vec::new(),
            lod_start: 10_000, // effectively off; squared it still fits an i32
            save_dir,
            pending_save: HashSet::new(),
            fluid: FluidQueue::default(),
            asleep: HashSet::new(),
            fresh: Vec::new(),
            loading: false,
            headless: false,
            record_changes: false,
            changes: Vec::new(),
            simulate: true,
            living: Living::default(),
            mesh_version: 0,
            sight: None,
        }
    }

    /// Block changes recorded since the last call (see `record_changes`).
    pub fn take_changes(&mut self) -> Vec<([i32; 3], Block)> {
        std::mem::take(&mut self.changes)
    }

    /// New columns since the last call, to put things in them.
    pub fn take_fresh(&mut self) -> Vec<(i32, i32)> {
        std::mem::take(&mut self.fresh)
    }

    /// Whether the column at these chunk coordinates and the 8 around it are
    /// there.
    pub fn is_surrounded(&self, (cx, cz): (i32, i32)) -> bool {
        (0..9).all(|n| self.columns.contains_key(&(cx + n % 3 - 1, cz + n / 3 - 1)))
    }

    /// Installs a column received from a server, replacing the locally
    /// generated one if present. Its light and faces affect the neighbours,
    /// so the 3x3 block is remeshed.
    pub fn apply_column(&mut self, mut col: Column) {
        let key = (col.cx, col.cz);
        col.custom = true;
        match self.columns.get_mut(&key) {
            Some(existing) => {
                existing.blocks = col.blocks;
                existing.custom = true;
            }
            None => {
                self.columns.insert(key, col);
            }
        }
        for dz in -1..=1 {
            for dx in -1..=1 {
                if let Some(c) = self.columns.get_mut(&(key.0 + dx, key.1 + dz)) {
                    c.needs_mesh = true;
                    c.version = c.version.wrapping_add(1);
                }
            }
        }
    }

    pub fn is_loaded(&self, x: i32, z: i32) -> bool {
        self.columns.contains_key(&(split(x).0, split(z).0))
    }

    /// Writes every modified column now (blocking). Returns how many.
    pub fn save_all(&mut self) -> std::io::Result<usize> {
        self.settle_all();
        let Some(dir) = self.save_dir.as_deref() else {
            return Ok(0);
        };
        let mut n = 0;
        for col in self.columns.values_mut().filter(|c| c.modified) {
            crate::persist::save_column(dir, col.cx, col.cz, &col.blocks)?;
            col.modified = false;
            n += 1;
        }
        Ok(n)
    }

    pub fn get_block(&self, x: i32, y: i32, z: i32) -> Block {
        if y < 0 || y >= CHUNK_H as i32 {
            return AIR;
        }
        let (cx, lx) = split(x);
        let (cz, lz) = split(z);
        match self.columns.get(&(cx, cz)) {
            Some(c) => c.get(lx, y as usize, lz),
            None => AIR,
        }
    }

    /// Unloaded columns count as solid so the player cannot fall out of the world.
    pub fn is_solid_at(&self, x: i32, y: i32, z: i32) -> bool {
        if y < 0 {
            return true;
        }
        if y >= CHUNK_H as i32 {
            return false;
        }
        let (cx, lx) = split(x);
        let (cz, lz) = split(z);
        match self.columns.get(&(cx, cz)) {
            Some(c) => is_solid(c.get(lx, y as usize, lz)),
            None => true,
        }
    }

    pub fn set_block(&mut self, x: i32, y: i32, z: i32, b: Block) -> bool {
        if y < 0 || y >= CHUNK_H as i32 {
            return false;
        }
        let (cx, lx) = split(x);
        let (cz, lz) = split(z);
        let Some(col) = self.columns.get_mut(&(cx, cz)) else {
            return false;
        };
        let old = col.get(lx, y as usize, lz);
        if old == b {
            return true;
        }
        col.set(lx, y as usize, lz, b);
        col.modified = true;
        col.custom = true;
        if self.record_changes {
            self.changes.push(([x, y, z], b));
        }
        // Any change may let water move (or stop it).
        self.fluid.schedule_around([x, y, z]);
        // Light changes can reach up to 14 blocks away, i.e. into any of the
        // 8 neighbouring columns: remesh the whole 3x3 block, urgently.
        for dz in -1..=1 {
            for dx in -1..=1 {
                if let Some(c) = self.columns.get_mut(&(cx + dx, cz + dz)) {
                    c.needs_mesh = true;
                    c.edited = true;
                    c.version = c.version.wrapping_add(1);
                }
            }
        }
        self.disturb([x, y, z], old, b);
        true
    }

    /// Y of the highest solid block in a loaded column, if any.
    pub fn surface_y(&self, x: i32, z: i32) -> Option<i32> {
        let (cx, _) = split(x);
        let (cz, _) = split(z);
        self.columns.get(&(cx, cz))?;
        (0..CHUNK_H as i32)
            .rev()
            .find(|&y| is_solid(self.get_block(x, y, z)))
    }

    /// Streams the world around (ccx, ccz): collects finished background
    /// work, unloads far columns and submits new generation / meshing jobs,
    /// nearest first. Never blocks; call it once per frame.
    pub fn stream(&mut self, ccx: i32, ccz: i32, radius: i32) -> StreamStats {
        self.stream_around(&[(ccx, ccz)], radius)
    }

    /// Like `stream`, around several centres at once (a server keeps the
    /// world loaded around every connected player). Distances are to the
    /// nearest centre.
    pub fn stream_around(&mut self, centres: &[(i32, i32)], radius: i32) -> StreamStats {
        if centres.is_empty() {
            return StreamStats::default();
        }
        let centres = centres.to_vec();
        let dist2 = |x: i32, z: i32| {
            centres
                .iter()
                .map(|&(cx, cz)| (x - cx) * (x - cx) + (z - cz) * (z - cz))
                .min()
                .unwrap()
        };
        let unload = (radius + 4) * (radius + 4);
        let mut stats = StreamStats::default();

        // 1. Collect finished jobs.
        for done in self.streamer.poll() {
            match done {
                Done::Saved { x, z } => {
                    self.pending_save.remove(&(x, z));
                }
                Done::Generated { col, loaded } => {
                    let key = (col.cx, col.cz);
                    stats.loaded += loaded as usize;
                    self.pending_gen.remove(&key);
                    // No neighbour needs a remesh: a column is only meshed once
                    // all 8 of its neighbours exist, so none of them is meshed yet.
                    if dist2(key.0, key.1) <= unload && !self.columns.contains_key(&key) {
                        let mut col = col;
                        col.custom = loaded; // read from disk: differs from the seed
                        if loaded
                            && self.simulate
                            && col.blocks.iter().any(|b| (FLOW_1..=FLOW_7).contains(b))
                        {
                            self.asleep.insert(key);
                        }
                        if !loaded && self.simulate {
                            self.fresh.push(key);
                        }
                        self.columns.insert(key, col);
                        stats.generated += 1;
                    }
                }
                Done::Meshed {
                    x,
                    z,
                    version,
                    mesh,
                    blocks,
                } => {
                    self.pending_mesh.remove(&(x, z));
                    self.spare.push(blocks);
                    if let Some(col) = self.columns.get_mut(&(x, z)) {
                        self.mesh_version += 1;
                        col.sections = mesh.sections;
                        col.connectivity = mesh.connectivity;
                        col.mesh_lod = mesh.lod;
                        col.has_mesh = true;
                        if col.version == version {
                            col.needs_mesh = false;
                            col.edited = false;
                        }
                        stats.meshed += 1;
                    }
                }
            }
        }

        if !self.asleep.is_empty() {
            self.wake_water();
        }

        // 2. Unload far columns; modified ones are handed to a streaming
        //    thread to be saved (their block buffer moves, no copy).
        let far: Vec<(i32, i32)> = self
            .columns
            .keys()
            .copied()
            .filter(|&(x, z)| dist2(x, z) > unload)
            .collect();
        for key in far {
            let col = self.columns.remove(&key).unwrap();
            self.mesh_version += 1;
            if col.modified && self.save_dir.is_some() {
                self.pending_save.insert(key);
                self.streamer.submit(
                    Job::Save {
                        x: key.0,
                        z: key.1,
                        blocks: col.blocks,
                    },
                    false,
                );
            }
        }

        // 3. Find work. Meshing needs all 8 neighbours (lighting region), and
        //    a diagonal neighbour of a column at distance r can be r + 1.42
        //    away, so load two rings further than the render radius.
        let load_r = radius + 2;
        let mut missing: Vec<(i32, (i32, i32))> = Vec::new();
        let mut seen = HashSet::new();
        for &(ccx, ccz) in &centres {
            for z in ccz - load_r..=ccz + load_r {
                for x in ccx - load_r..=ccx + load_r {
                    let d = dist2(x, z);
                    if d <= load_r * load_r
                        && !self.columns.contains_key(&(x, z))
                        && !self.pending_gen.contains(&(x, z))
                        && !self.pending_save.contains(&(x, z))
                        && seen.insert((x, z))
                    {
                        missing.push((d, (x, z)));
                    }
                }
            }
        }
        // Level of detail with hysteresis: full resolution up to `lod_start`
        // chunks, half resolution beyond `lod_start + 1`, unchanged between.
        let lod_start = self.lod_start;
        let want_lod = |d2: i32, current: u8| {
            if d2 <= lod_start * lod_start {
                0
            } else if d2 > (lod_start + 1) * (lod_start + 1) {
                1
            } else {
                current
            }
        };
        for (&(x, z), col) in self.columns.iter_mut() {
            if col.has_mesh
                && !col.needs_mesh
                && want_lod(dist2(x, z), col.mesh_lod) != col.mesh_lod
            {
                col.needs_mesh = true;
            }
        }

        let mut todo: Vec<(bool, i32, (i32, i32))> = Vec::new();
        for (&(x, z), col) in &self.columns {
            let d = dist2(x, z);
            if !self.headless
                && col.needs_mesh
                && d <= radius * radius
                && !self.pending_mesh.contains(&(x, z))
                && self.is_surrounded((x, z))
            {
                todo.push((!col.edited, d, (x, z))); // edited first, then nearest
            }
        }
        missing.sort_unstable_by_key(|m| m.0);
        todo.sort_unstable();

        // What loading needed at once is not needed to play.
        if !self.loading {
            self.spare
                .truncate(self.streamer.workers() * IN_FLIGHT_PER_WORKER);
        }

        // 4. Submit, keeping the queue short. Player edits always go through.
        let cap = self.streamer.workers()
            * if self.loading {
                IN_FLIGHT_LOADING
            } else {
                IN_FLIGHT_PER_WORKER
            };
        for &(not_edited, _, (x, z)) in &todo {
            if not_edited && self.streamer.in_flight() >= cap {
                break;
            }
            let mut blocks = self.spare.pop().unwrap_or_else(new_block_buffer);
            let cols = &self.columns;
            copy_columns(
                &mut blocks,
                std::array::from_fn(|n| {
                    let n = n as i32;
                    &cols[&(x + n % 3 - 1, z + n / 3 - 1)]
                }),
            );
            let col = &cols[&(x, z)];
            let (version, lod) = (col.version, want_lod(dist2(x, z), col.mesh_lod));
            self.streamer.submit(
                Job::Mesh {
                    x,
                    z,
                    version,
                    lod,
                    blocks,
                },
                !not_edited,
            );
            self.pending_mesh.insert((x, z));
        }
        for &(_, (x, z)) in &missing {
            if self.streamer.in_flight() >= cap {
                break;
            }
            self.streamer.submit(Job::Generate { x, z }, false);
            self.pending_gen.insert((x, z));
        }

        stats.pending = missing.len() + todo.len() + self.streamer.in_flight();
        stats
    }

    /// Filled sections potentially visible from `eye`, roughly ordered near
    /// to far: (chunk x, chunk z, section, its column).
    ///
    /// Breadth-first walk over 16^3 sections starting at the camera's section.
    /// A section is left through face `b` only if open space connects it to
    /// the face `a` it was entered through, the walk never turns back against
    /// a direction it already moved in, and every step must be inside the
    /// view frustum (`planes`: normal and least distance, relative to `eye`).
    /// Sealed caves behind terrain are never reached.
    pub fn visible_sections(
        &mut self,
        eye: Vec3,
        radius: i32,
        planes: &[(Vec3, f32); 5],
    ) -> Vec<(i32, i32, usize, &Column)> {
        let s = CHUNK_W as i32;
        let (ccx, ccz) = (
            (eye.x.floor() as i32).div_euclid(s),
            (eye.z.floor() as i32).div_euclid(s),
        );
        // The grid: the view distance and a closed ring around it.
        let side = 2 * radius + 3;
        let (x0, z0) = (ccx - radius - 1, ccz - radius - 1);
        let key = (ccx, ccz, radius, self.mesh_version);
        if self.sight.as_ref().is_none_or(|s| s.key != key) {
            self.sight = Some(self.look_around(key));
        }
        let Sight { grid, closed, .. } = self.sight.as_mut().unwrap();
        grid.visited.copy_from_slice(closed);
        // Distance of each section's farthest corner to each plane, split by
        // axis. The limits go with y.
        let table = |axis: usize, i: i32| -> [f32; 8] {
            std::array::from_fn(|p| {
                let Some(&(n, least)) = planes.get(p) else {
                    return 0.0;
                };
                let (n, lo) = (n.get(axis), (i * 16) as f32 - eye.get(axis));
                n * if n > 0.0 { lo + 16.0 } else { lo } - if axis == 1 { least } else { 0.0 }
            })
        };
        grid.px = (0..side).map(|i| table(0, x0 + i)).collect();
        grid.py = std::array::from_fn(|i| table(1, i as i32 - 1));
        grid.pz = (0..side).map(|i| table(2, z0 + i)).collect();

        let node = |x: i32, y: i32, z: i32, entered| Node {
            at: ((z * side + x) * 16 + y + 1) as u32,
            x: x as u8,
            z: z as u8,
            entered,
            dirs: 0,
        };
        let cy = (eye.y.floor() as i32).div_euclid(16);
        let mut seeds = Vec::new();
        if (0..SECTIONS as i32).contains(&cy) {
            seeds.push(node(radius + 1, cy, radius + 1, START));
        } else {
            // Camera above or below the world: enter through the nearest layer.
            let (layer, from) = if cy > 0 {
                (SECTIONS as i32 - 1, 2)
            } else {
                (0, 3)
            };
            for z in 1..side - 1 {
                for x in 1..side - 1 {
                    let n = node(x, layer, z, from);
                    let (a, b, c) = (
                        &grid.px[x as usize],
                        &grid.py[layer as usize + 1],
                        &grid.pz[z as usize],
                    );
                    if grid.visited[n.at as usize] == 0 && (0..5).all(|p| a[p] + b[p] + c[p] >= 0.0)
                    {
                        seeds.push(n);
                    }
                }
            }
            seeds.sort_by_key(|n| {
                let (dx, dz) = (n.x as i32 - radius - 1, n.z as i32 - radius - 1);
                (dx * dx + dz * dz, dx, dz)
            });
        }
        for n in &seeds {
            grid.visited[n.at as usize] = 1;
        }
        let found = walk(grid, &seeds);
        let section = |n: Node| {
            let (x, z) = (x0 + n.x as i32, z0 + n.z as i32);
            (x, z, (n.at as usize & 15) - 1, &self.columns[&(x, z)])
        };
        found.into_iter().map(section).collect()
    }

    /// Grows whenever a mesh changes or goes.
    pub fn mesh_version(&self) -> u64 {
        self.mesh_version
    }

    /// Every filled section within `reach` blocks of `eye` (horizontally),
    /// seen or not.
    pub fn sections_around(&self, eye: Vec3, reach: f32) -> Vec<(i32, i32, usize, &Column)> {
        let c = |v: f32| (v.floor() as i32).div_euclid(CHUNK_W as i32);
        let mut out = Vec::new();
        for cz in c(eye.z - reach)..=c(eye.z + reach) {
            for cx in c(eye.x - reach)..=c(eye.x + reach) {
                let Some(col) = self.columns.get(&(cx, cz)) else {
                    continue;
                };
                out.extend(
                    col.sections
                        .iter()
                        .enumerate()
                        .filter(|(_, q)| !q.is_empty())
                        .map(|(sy, _)| (cx, cz, sy, col)),
                );
            }
        }
        out
    }

    /// Gathers the connectivity and the filled sections of every column of
    /// the view; `key` as in `Sight`.
    fn look_around(&self, key: (i32, i32, i32, u64)) -> Sight {
        let (ccx, ccz, radius, _) = key;
        let side = 2 * radius + 3;
        let cells = (side * side) as usize;
        let mut grid = Grid {
            side: side as usize,
            px: Vec::new(),
            py: [[0.0; 8]; 16],
            pz: Vec::new(),
            conn: vec![ALL_CONNECTED; cells * SECTIONS], // unknown: assume open
            filled: vec![0; cells],
            visited: vec![0; cells * 16],
        };
        let mut closed = vec![1; cells * 16];
        for z in -radius..=radius {
            for x in -radius..=radius {
                if x * x + z * z > radius * radius {
                    continue;
                }
                let i = ((z + radius + 1) * side + x + radius + 1) as usize;
                closed[i * 16 + 1..][..SECTIONS].fill(0);
                let Some(c) = self.columns.get(&(ccx + x, ccz + z)) else {
                    continue;
                };
                if c.has_mesh {
                    grid.conn[i * SECTIONS..][..SECTIONS].copy_from_slice(&c.connectivity);
                }
                for (y, q) in c.sections.iter().enumerate() {
                    grid.filled[i] |= (!q.is_empty() as u8) << y;
                }
            }
        }
        Sight { key, grid, closed }
    }

    /// Voxel ray traversal (Amanatides & Woo).
    pub fn raycast(&self, origin: Vec3, dir: Vec3, max_dist: f32) -> Option<RayHit> {
        let mut cell = [
            origin.x.floor() as i32,
            origin.y.floor() as i32,
            origin.z.floor() as i32,
        ];
        let d = [dir.x, dir.y, dir.z];
        let o = [origin.x, origin.y, origin.z];
        let mut step = [0i32; 3];
        let mut t_max = [f32::INFINITY; 3];
        let mut t_delta = [f32::INFINITY; 3];
        for a in 0..3 {
            if d[a] > 0.0 {
                step[a] = 1;
                t_delta[a] = 1.0 / d[a];
                t_max[a] = (cell[a] as f32 + 1.0 - o[a]) / d[a];
            } else if d[a] < 0.0 {
                step[a] = -1;
                t_delta[a] = -1.0 / d[a];
                t_max[a] = (o[a] - cell[a] as f32) / -d[a];
            }
        }
        let mut before = cell;
        loop {
            if is_targetable(self.get_block(cell[0], cell[1], cell[2])) {
                return Some(RayHit {
                    block: cell,
                    before,
                });
            }
            let a = if t_max[0] < t_max[1] {
                if t_max[0] < t_max[2] { 0 } else { 2 }
            } else if t_max[1] < t_max[2] {
                1
            } else {
                2
            };
            if t_max[a] > max_dist {
                return None;
            }
            before = cell;
            cell[a] += step[a];
            t_max[a] += t_delta[a];
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::block::{BRICK, GLASS};

    /// Streams around (cx, cz) until all work, including saves, is done.
    fn settle(w: &mut World, cx: i32, cz: i32, r: i32) {
        for _ in 0..20_000 {
            if w.stream(cx, cz, r).pending == 0 {
                return;
            }
            std::thread::sleep(std::time::Duration::from_millis(1));
        }
        panic!("streaming did not settle");
    }

    /// The kept grid is never stale: after edits and unloading, a walk gives
    /// the same as one that gathers everything again.
    #[test]
    fn visibility_follows_the_world() {
        let mut w = World::new(42, 2, None);
        let planes = [(Vec3::ZERO, -1.0); 5]; // look everywhere
        let eye = Vec3::new(3.5, 90.0, 3.5);
        let look = |w: &mut World, eye: Vec3| -> Vec<(i32, i32, usize)> {
            w.visible_sections(eye, 3, &planes)
                .iter()
                .map(|s| (s.0, s.1, s.2))
                .collect()
        };
        settle(&mut w, 0, 0, 3);
        let start = look(&mut w, eye);
        assert!(start.len() > 20, "{}", start.len());
        assert!(start.iter().all(|&(x, z, _)| x * x + z * z <= 9));
        assert!(w.set_block(3, 120, 3, BRICK)); // fills an empty section
        settle(&mut w, 0, 0, 3);
        let kept = look(&mut w, eye);
        assert!(!start.contains(&(0, 0, 7)) && kept.contains(&(0, 0, 7)));
        for (cx, y) in [(0, 90.0), (0, 400.0), (0, -50.0), (30, 90.0)] {
            settle(&mut w, cx, 0, 3);
            let eye = Vec3::new(cx as f32 * 16.0 + 3.5, y, 3.5);
            let kept = look(&mut w, eye);
            w.sight = None;
            assert_eq!(kept, look(&mut w, eye), "camera at {eye:?}");
            assert!(!kept.is_empty());
        }
    }

    #[test]
    fn edits_survive_unload_and_restart() {
        let dir = std::env::temp_dir().join(format!("kbx_persist_test_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let y;
        {
            let mut w = World::new(42, 2, Some(dir.clone()));
            settle(&mut w, 0, 0, 2);
            y = w.surface_y(3, 3).unwrap() + 1;
            assert!(w.set_block(3, y, 3, BRICK));

            // Walk far away: the column unloads and is saved asynchronously.
            settle(&mut w, 200, 0, 2);
            assert!(!w.columns.contains_key(&(0, 0)));
            assert!(dir.join("c.0.0.kbxc").exists(), "column file not written");

            // Come back: it must be loaded from disk, not regenerated.
            settle(&mut w, 0, 0, 2);
            assert_eq!(w.get_block(3, y, 3), BRICK);

            assert!(w.set_block(4, y, 3, GLASS));
            assert_eq!(w.save_all().unwrap(), 1);
        }
        {
            // "Restart": a fresh world on the same folder.
            let mut w = World::new(42, 2, Some(dir.clone()));
            settle(&mut w, 0, 0, 2);
            assert_eq!(w.get_block(3, y, 3), BRICK);
            assert_eq!(w.get_block(4, y, 3), GLASS);
        }
        let _ = std::fs::remove_dir_all(&dir);
    }
}
