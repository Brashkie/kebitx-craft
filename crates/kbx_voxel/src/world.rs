//! The world: loaded columns, block access, streaming and ray picking.

use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::Arc;

use kbx_math::Vec3;

use crate::block::{AIR, Block, is_solid, is_targetable};
use crate::fluid::FluidQueue;
use crate::chunk::{ALL_CONNECTED, CHUNK_H, CHUNK_W, Column, SECTIONS, faces_connected};
use crate::light::{copy_columns, new_block_buffer};
use crate::stream::{Done, Job, Streamer};
use crate::worldgen::WorldGen;

/// Jobs allowed in flight per streaming thread. Small enough that the queue
/// can be re-prioritised quickly when the player moves.
const IN_FLIGHT_PER_WORKER: usize = 3;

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

pub struct World {
    pub columns: HashMap<(i32, i32), Column>,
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
    /// Server mode: no meshes are ever built.
    pub headless: bool,
    /// When set, every block change is recorded in `changes` (a server
    /// sends them to its clients).
    pub record_changes: bool,
    changes: Vec<([i32; 3], Block)>,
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
            columns: HashMap::new(),
            streamer: Streamer::new(stream_threads, Arc::clone(&generator), save_dir.clone()),
            generator,
            pending_gen: HashSet::new(),
            pending_mesh: HashSet::new(),
            spare: Vec::new(),
            lod_start: 10_000, // effectively off; squared it still fits an i32
            save_dir,
            pending_save: HashSet::new(),
            fluid: FluidQueue::default(),
            headless: false,
            record_changes: false,
            changes: Vec::new(),
        }
    }

    /// Block changes recorded since the last call (see `record_changes`).
    pub fn take_changes(&mut self) -> Vec<([i32; 3], Block)> {
        std::mem::take(&mut self.changes)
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
        let Some(dir) = self.save_dir.as_deref() else { return Ok(0) };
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
        let Some(col) = self.columns.get_mut(&(cx, cz)) else { return false };
        if col.get(lx, y as usize, lz) == b {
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
        true
    }

    /// Y of the highest solid block in a loaded column, if any.
    pub fn surface_y(&self, x: i32, z: i32) -> Option<i32> {
        let (cx, _) = split(x);
        let (cz, _) = split(z);
        self.columns.get(&(cx, cz))?;
        (0..CHUNK_H as i32).rev().find(|&y| is_solid(self.get_block(x, y, z)))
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
            centres.iter().map(|&(cx, cz)| (x - cx) * (x - cx) + (z - cz) * (z - cz)).min().unwrap()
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
                        self.columns.insert(key, col);
                        stats.generated += 1;
                    }
                }
                Done::Meshed { x, z, version, mesh, blocks } => {
                    self.pending_mesh.remove(&(x, z));
                    self.spare.push(blocks);
                    if let Some(col) = self.columns.get_mut(&(x, z)) {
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

        // 2. Unload far columns; modified ones are handed to a streaming
        //    thread to be saved (their block buffer moves, no copy).
        let far: Vec<(i32, i32)> = self.columns.keys().copied().filter(|&(x, z)| dist2(x, z) > unload).collect();
        for key in far {
            let col = self.columns.remove(&key).unwrap();
            if col.modified && self.save_dir.is_some() {
                self.pending_save.insert(key);
                self.streamer.submit(Job::Save { x: key.0, z: key.1, blocks: col.blocks }, false);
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
            if col.has_mesh && !col.needs_mesh && want_lod(dist2(x, z), col.mesh_lod) != col.mesh_lod {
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
                && (0..9).all(|n| self.columns.contains_key(&(x + n % 3 - 1, z + n / 3 - 1)))
            {
                todo.push((!col.edited, d, (x, z))); // edited first, then nearest
            }
        }
        missing.sort_unstable_by_key(|m| m.0);
        todo.sort_unstable();

        // 4. Submit, keeping the queue short. Player edits always go through.
        let cap = self.streamer.workers() * IN_FLIGHT_PER_WORKER;
        for &(not_edited, _, (x, z)) in &todo {
            if not_edited && self.streamer.in_flight() >= cap {
                break;
            }
            let mut blocks = self.spare.pop().unwrap_or_else(new_block_buffer);
            let cols = &self.columns;
            copy_columns(&mut blocks, std::array::from_fn(|n| {
                let n = n as i32;
                &cols[&(x + n % 3 - 1, z + n / 3 - 1)]
            }));
            let col = &cols[&(x, z)];
            let (version, lod) = (col.version, want_lod(dist2(x, z), col.mesh_lod));
            self.streamer.submit(Job::Mesh { x, z, version, lod, blocks }, !not_edited);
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

    /// Sections potentially visible from `eye`, roughly ordered near to far.
    ///
    /// Breadth-first walk over 16^3 sections starting at the camera's section.
    /// A section is left through face `b` only if open space connects it to
    /// the face `a` it was entered through, the walk never turns back against
    /// a direction it already moved in, and every step must be inside the
    /// view frustum. Sealed caves behind terrain are never reached.
    pub fn visible_sections(
        &self,
        eye: Vec3,
        radius: i32,
        in_frustum: impl Fn(Vec3, Vec3) -> bool,
    ) -> Vec<(i32, i32, usize)> {
        const DIRS: [[i32; 3]; 6] = [[1, 0, 0], [-1, 0, 0], [0, 1, 0], [0, -1, 0], [0, 0, 1], [0, 0, -1]];
        let s = CHUNK_W as i32;
        let (ex, ey, ez) = (eye.x.floor() as i32, eye.y.floor() as i32, eye.z.floor() as i32);
        let (ccx, ccz) = (ex.div_euclid(s), ez.div_euclid(s));
        let secs = SECTIONS as i32;
        let aabb = |x: i32, y: i32, z: i32| {
            let min = Vec3::new((x * s) as f32, (y * 16) as f32, (z * s) as f32);
            (min, min + Vec3::new(16.0, 16.0, 16.0))
        };
        let within = |x: i32, z: i32| {
            let (dx, dz) = (x - ccx, z - ccz);
            dx * dx + dz * dz <= radius * radius
        };

        // Dense visited grid over the square around the camera.
        let side = (2 * radius + 1) as usize;
        let mut visited = vec![false; side * side * SECTIONS];
        let slot = |x: i32, y: i32, z: i32| {
            (((z - ccz + radius) as usize * side) + (x - ccx + radius) as usize) * SECTIONS + y as usize
        };

        let mut out = Vec::new();
        let mut queue = std::collections::VecDeque::new();
        let cy = ey.div_euclid(16);
        if (0..secs).contains(&cy) {
            visited[slot(ccx, cy, ccz)] = true;
            queue.push_back((ccx, cy, ccz, usize::MAX, 0u8));
        } else {
            // Camera above or below the world: enter through the nearest layer.
            let layer = if cy >= secs { secs - 1 } else { 0 };
            let from = if cy >= secs { 2 } else { 3 }; // entered via top / bottom
            let mut start = Vec::new();
            for z in ccz - radius..=ccz + radius {
                for x in ccx - radius..=ccx + radius {
                    let (min, max) = aabb(x, layer, z);
                    if within(x, z) && in_frustum(min, max) {
                        let (dx, dz) = (x - ccx, z - ccz);
                        start.push((dx * dx + dz * dz, x, z));
                    }
                }
            }
            start.sort_unstable();
            for (_, x, z) in start {
                visited[slot(x, layer, z)] = true;
                queue.push_back((x, layer, z, from, 0u8));
            }
        }

        while let Some((x, y, z, entered, dirs)) = queue.pop_front() {
            let col = self.columns.get(&(x, z));
            let conn = match col {
                Some(c) if c.has_mesh => c.connectivity[y as usize],
                _ => ALL_CONNECTED, // unknown: assume open
            };
            if let Some(c) = col {
                if c.sections.get(y as usize).is_some_and(|q| !q.is_empty()) {
                    out.push((x, z, y as usize));
                }
            }
            for (face, d) in DIRS.iter().enumerate() {
                let opposite = face ^ 1;
                if dirs & (1 << opposite) != 0 {
                    continue;
                }
                if entered != usize::MAX && !faces_connected(conn, entered, face) {
                    continue;
                }
                let (nx, ny, nz) = (x + d[0], y + d[1], z + d[2]);
                if !(0..secs).contains(&ny) || !within(nx, nz) {
                    continue;
                }
                let v = slot(nx, ny, nz);
                if visited[v] {
                    continue;
                }
                let (min, max) = aabb(nx, ny, nz);
                if !in_frustum(min, max) {
                    continue;
                }
                visited[v] = true;
                queue.push_back((nx, ny, nz, opposite, dirs | (1 << face)));
            }
        }
        out
    }

    /// Voxel ray traversal (Amanatides & Woo).
    pub fn raycast(&self, origin: Vec3, dir: Vec3, max_dist: f32) -> Option<RayHit> {
        let mut cell = [origin.x.floor() as i32, origin.y.floor() as i32, origin.z.floor() as i32];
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
                return Some(RayHit { block: cell, before });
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