//! Kebitx Craft — native voxel sandbox with a CPU-only renderer.

mod daycycle;
mod entity;
mod hud;
mod inventory;
mod player;
mod png;
mod save;
mod stats;

use std::path::PathBuf;
use std::time::Instant;

use kbx_jobs::JobPool;
use kbx_math::Vec3;
use kbx_platform::{Window, keys};
use kbx_render::{Camera, DrawItem, FreeQuad, Renderer, Textures};
use kbx_voxel::block::{self, BEDROCK, HOTBAR, drop_of};
use kbx_voxel::{CHUNK_W, World};

use entity::Entities;
use hud::{Canvas, text_width};
use inventory::{HOTBAR_SLOTS, Inventory, RECIPES, SLOTS};
use player::{MoveInput, Player};
use save::Level;
use stats::FrameStats;

/// Fluid simulation rate and per-tick work bound.
const FLUID_TICK: f32 = 0.2;
const FLUID_MAX_UPDATES: usize = 4096;
const AUTOSAVE_SECONDS: f32 = 60.0;

struct Config {
    width: usize,
    height: usize,
    distance: i32,
    seed: u32,
    threads: usize,
    bench_frames: Option<usize>,
    shot: Option<String>,
    /// Fixed camera: eye x, y, z, yaw, pitch (radians).
    view: Option<[f32; 5]>,
    /// Start time of day (0 sunrise, 0.25 noon, 0.5 sunset, 0.75 midnight).
    time: f32,
    no_simd: bool,
    no_mips: bool,
    /// Chunks beyond which columns use half-resolution meshes (0 = off).
    lod: Option<i32>,
    /// World name; `None` = the default "world" (benchmarks then do not save).
    world: Option<String>,
    no_save: bool,
    creative: bool,
    /// Showcase scene: "world" (water + dropped items) or "ui" (crafting).
    demo: Option<String>,
}

fn parse_args() -> Config {
    let mut c = Config {
        width: 960,
        height: 540,
        distance: 8,
        seed: 1337,
        threads: 0,
        bench_frames: None,
        shot: None,
        view: None,
        time: 0.18,
        no_simd: false,
        no_mips: false,
        lod: None,
        world: None,
        no_save: false,
        creative: false,
        demo: None,
    };
    let args: Vec<String> = std::env::args().skip(1).collect();
    let mut i = 0;
    let usage = || -> ! {
        eprintln!(
            "usage: kebitx [--world NAME] [--no-save] [--creative] [--seed N] [--res WxH] [--dist CHUNKS] [--lod CHUNKS]\n\
             \x20             [--threads N] [--time T] [--no-simd] [--no-mips]\n\
             \x20             [--bench FRAMES] [--shot FILE.png] [--view X,Y,Z,YAW,PITCH] [--demo world|ui]\n\
             defaults: --world world --res 960x540 --dist 8 --seed 1337 (new worlds) --time 0.18"
        );
        std::process::exit(2);
    };
    while i < args.len() {
        // Flags without a value.
        let flag = match args[i].as_str() {
            "--no-simd" => Some(&mut c.no_simd),
            "--no-mips" => Some(&mut c.no_mips),
            "--no-save" => Some(&mut c.no_save),
            "--creative" => Some(&mut c.creative),
            _ => None,
        };
        if let Some(f) = flag {
            *f = true;
            i += 1;
            continue;
        }
        let val = args.get(i + 1).cloned().unwrap_or_default();
        match args[i].as_str() {
            "--world" => c.world = Some(val),
            "--demo" if val == "world" || val == "ui" => c.demo = Some(val),
            "--time" => c.time = val.parse().unwrap_or_else(|_| usage()),
            "--lod" => c.lod = Some(val.parse().unwrap_or_else(|_| usage())),
            "--res" => {
                let (w, h) = val.split_once('x').unwrap_or_else(|| usage());
                c.width = w.parse().unwrap_or_else(|_| usage());
                c.height = h.parse().unwrap_or_else(|_| usage());
            }
            "--dist" => c.distance = val.parse().unwrap_or_else(|_| usage()),
            "--seed" => c.seed = val.parse().unwrap_or_else(|_| usage()),
            "--threads" => c.threads = val.parse().unwrap_or_else(|_| usage()),
            "--bench" => c.bench_frames = Some(val.parse().unwrap_or_else(|_| usage())),
            "--shot" => c.shot = Some(val),
            "--view" => {
                let v: Vec<f32> = val.split(',').filter_map(|p| p.trim().parse().ok()).collect();
                if v.len() != 5 {
                    usage();
                }
                c.view = Some([v[0], v[1], v[2], v[3], v[4]]);
            }
            _ => usage(),
        }
        i += 2;
    }
    if c.world.as_deref().is_some_and(|w| w.is_empty() || w.contains(['/', '\\', '.', ':'])) {
        eprintln!("--world: use a plain name (letters, digits, - and _)");
        std::process::exit(2);
    }
    c.distance = c.distance.clamp(2, 32);
    c
}

/// Tracks key transitions between frames.
struct Keys {
    prev: [bool; 256],
    cur: [bool; 256],
}

impl Keys {
    fn update(&mut self, w: &Window) {
        self.prev = self.cur;
        for (vk, k) in self.cur.iter_mut().enumerate() {
            *k = w.key_down(vk as i32);
        }
    }
    fn down(&self, vk: i32) -> bool {
        self.cur[vk as usize]
    }
    fn pressed(&self, vk: i32) -> bool {
        self.cur[vk as usize] && !self.prev[vk as usize]
    }
}

/// Inventory / crafting screen state and on-screen messages.
struct Ui {
    open: bool,
    recipe: usize,
    message: String,
    message_time: f32,
}

impl Ui {
    fn say(&mut self, s: impl Into<String>) {
        self.message = s.into();
        self.message_time = 2.5;
    }
}

fn main() {
    let cfg = parse_args();
    let bench = cfg.bench_frames.is_some();
    let pool = if cfg.threads > 0 { JobPool::new(cfg.threads - 1) } else { JobPool::with_available_parallelism() };

    // Persistence: off on request, and in benchmarks unless a world is named
    // explicitly (benchmarks must be reproducible).
    let save_dir = (!cfg.no_save && (!bench || cfg.world.is_some()))
        .then(|| PathBuf::from("saves").join(cfg.world.as_deref().unwrap_or("world")));
    let level = save_dir.as_deref().and_then(Level::load);
    let seed = level.as_ref().map_or(cfg.seed, |l| l.seed);

    println!(
        "Kebitx Craft v{} | render {}x{} | distance {} chunks | seed {} | {} threads",
        env!("CARGO_PKG_VERSION"),
        cfg.width,
        cfg.height,
        cfg.distance,
        seed,
        pool.threads()
    );
    match (&save_dir, &level) {
        (Some(d), Some(_)) => println!("world: {} (loaded)", d.display()),
        (Some(d), None) => println!("world: {} (new)", d.display()),
        (None, _) => println!("world: not saved"),
    }

    let mut window = match Window::new("Kebitx Craft", 1280, 720) {
        Ok(w) => w,
        Err(e) => {
            eprintln!("cannot create window: {e}");
            std::process::exit(1);
        }
    };

    let textures = Textures::generate();
    // Background streaming threads: a third of the cores (min 2); the job pool
    // keeps all cores for rendering.
    let stream_threads = (pool.threads() / 3).max(2);
    let mut world = World::new(seed, stream_threads, save_dir.as_ref().map(|d| d.join("columns")));
    // Default: full detail for the nearest ~2/3 of the view distance.
    world.lod_start = match cfg.lod.unwrap_or((cfg.distance * 2 / 3).max(4)) {
        0 => 10_000,
        n => n,
    };
    let mut renderer = Renderer::new(cfg.width, cfg.height);
    renderer.fog_end = (cfg.distance * CHUNK_W as i32) as f32 - 6.0;
    renderer.fog_start = renderer.fog_end * 0.55;
    renderer.set_simd(!cfg.no_simd);
    renderer.mipmaps = !cfg.no_mips;
    println!(
        "rasterizer: {} | mipmaps: {}",
        if renderer.simd() { "AVX2 (8 px/iteration)" } else { "scalar" },
        if renderer.mipmaps { "on" } else { "off" }
    );

    // Initial world load around the spawn point.
    let load_start = Instant::now();
    let (sx, sz) = match (&cfg.view, &level) {
        (Some(v), _) => (v[0], v[2]),
        (None, Some(l)) => (l.pos[0], l.pos[2]),
        _ => (8.5, 8.5),
    };
    let (scx, scz) = ((sx.floor() as i32).div_euclid(CHUNK_W as i32), (sz.floor() as i32).div_euclid(CHUNK_W as i32));
    loop {
        let s = world.stream(scx, scz, cfg.distance);
        if s.pending == 0 {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(1));
        if !window.pump() {
            return;
        }
    }
    println!(
        "spawn area ready: {} columns in {:.0} ms",
        world.columns.len(),
        load_start.elapsed().as_secs_f64() * 1000.0
    );

    let spawn_y = world.surface_y(8, 8).unwrap_or(80) + 1;
    let mut player = Player::new(Vec3::new(8.5, spawn_y as f32, 8.5));
    let mut cam = Camera { pos: player.eye(), yaw: 0.6, pitch: -0.15, fov_y: 70f32.to_radians() };
    let mut inv = Inventory::default();
    let mut time_of_day = cfg.time;
    if let Some(l) = &level {
        player.pos = Vec3::new(l.pos[0], l.pos[1], l.pos[2]);
        player.flying = l.flying;
        cam.yaw = l.yaw;
        cam.pitch = l.pitch;
        inv = l.inventory.clone();
        time_of_day = l.time;
    }
    inv.creative |= cfg.creative;
    if let Some(v) = cfg.view {
        player.pos = Vec3::new(v[0], v[1] - player::EYE, v[2]);
        player.flying = true;
        cam.yaw = v[3];
        cam.pitch = v[4];
    } else if bench {
        player.flying = true;
        player.pos.y += 20.0;
    }

    let mut entities = Entities::default();
    let mut free_quads: Vec<FreeQuad> = Vec::new();
    let mut ui = Ui { open: false, recipe: 0, message: String::new(), message_time: 0.0 };
    if let Some(demo) = &cfg.demo {
        cam.pos = player.eye();
        setup_demo(demo, &mut world, &cam, &mut inv, &mut entities, &mut ui);
    }
    let mut keys = Keys { prev: [false; 256], cur: [false; 256] };
    let mut stats = FrameStats::new(2000);
    let mut bench_stats = FrameStats::new(cfg.bench_frames.unwrap_or(1).max(1));
    let mut cooldown = 0.0f32;
    let mut title_timer = 0.0f32;
    let mut fluid_timer = 0.0f32;
    let mut autosave_timer = 0.0f32;
    let mut frame = 0usize;
    let mut phase = [0.0f64; 7];
    let mut last = Instant::now();
    const SENSITIVITY: f32 = 0.0025;

    let save_everything = |world: &mut World, player: &Player, cam: &Camera, inv: &Inventory, time: f32| {
        let Some(dir) = save_dir.as_deref() else { return };
        let level = Level {
            seed,
            time,
            pos: [player.pos.x, player.pos.y, player.pos.z],
            yaw: cam.yaw,
            pitch: cam.pitch,
            flying: player.flying,
            inventory: inv.clone(),
        };
        match world.save_all().and_then(|n| level.save(dir).map(|_| n)) {
            Ok(n) => println!("saved: {n} modified columns + level.dat"),
            Err(e) => eprintln!("error: save failed: {e}"),
        }
    };

    while window.pump() {
        let now = Instant::now();
        let real_dt = (now - last).as_secs_f32();
        last = now;
        // Bench mode uses a fixed step so the camera path is reproducible.
        let dt = if bench { 1.0 / 60.0 } else { real_dt.min(0.1) };
        frame += 1;

        // ---- Input -------------------------------------------------------
        keys.update(&window);
        if keys.pressed(keys::key(b'E')) && !bench {
            ui.open = !ui.open;
            window.set_mouse_captured(!ui.open);
        }
        if keys.pressed(keys::ESCAPE) {
            if ui.open {
                ui.open = false;
            }
            window.set_mouse_captured(false);
        }
        if !ui.open && !window.mouse_captured() && keys.pressed(keys::LBUTTON) && window.is_focused() && !bench {
            window.set_mouse_captured(true);
            cooldown = 0.25; // the capturing click must not break a block
        }
        let (mdx, mdy) = window.mouse_delta();
        cam.yaw += mdx as f32 * SENSITIVITY;
        cam.pitch = (cam.pitch - mdy as f32 * SENSITIVITY).clamp(-1.55, 1.55);
        for (n, c) in (b'1'..=b'9').enumerate() {
            if keys.pressed(keys::key(c)) {
                inv.selected = n;
            }
        }
        if keys.pressed(keys::key(b'F')) {
            player.flying = !player.flying;
        }
        if keys.pressed(keys::key(b'C')) {
            inv.creative = !inv.creative;
            ui.say(if inv.creative { "CREATIVE MODE" } else { "SURVIVAL MODE" });
        }
        if keys.pressed(keys::key(b'M')) {
            renderer.mipmaps = !renderer.mipmaps;
        }
        if keys.pressed(keys::key(b'V')) {
            let on = !renderer.simd();
            renderer.set_simd(on);
        }
        if ui.open {
            if keys.pressed(keys::UP) {
                ui.recipe = (ui.recipe + RECIPES.len() - 1) % RECIPES.len();
            }
            if keys.pressed(keys::DOWN) {
                ui.recipe = (ui.recipe + 1) % RECIPES.len();
            }
            if keys.pressed(keys::ENTER) {
                let r = &RECIPES[ui.recipe];
                if inv.craft(r) {
                    ui.say(format!("CRAFTED {} {}", r.output.1, block::name(r.output.0)));
                } else if !inv.can_craft(r) {
                    ui.say("MISSING INGREDIENTS");
                } else {
                    ui.say("INVENTORY FULL");
                }
            }
        }
        // Time passes (frozen in bench mode); hold T to fast-forward.
        if !bench {
            let speed = if keys.down(keys::key(b'T')) { 60.0 } else { 1.0 };
            time_of_day = (time_of_day + dt * speed / daycycle::DAY_SECONDS).rem_euclid(1.0);
        }

        let fwd = Vec3::new(cam.yaw.sin(), 0.0, cam.yaw.cos());
        let right = Vec3::new(cam.yaw.cos(), 0.0, -cam.yaw.sin());
        let mut wish = Vec3::ZERO;
        for (k, d) in [(b'W', fwd), (b'S', -fwd), (b'D', right), (b'A', -right)] {
            if keys.down(keys::key(k)) {
                wish += d;
            }
        }
        let mut input = MoveInput {
            wish,
            jump: keys.down(keys::SPACE),
            descend: keys.down(keys::SHIFT),
            sprint: keys.down(keys::CONTROL),
        };
        if ui.open || (bench && cfg.view.is_some()) {
            input = MoveInput::NONE;
        } else if bench {
            cam.yaw = frame as f32 * 0.004;
            cam.pitch = -0.25;
            input = MoveInput { wish: Vec3::new(1.0, 0.0, 0.3), ..MoveInput::NONE };
        }

        // ---- Simulation --------------------------------------------------
        player.update(&world, &input, dt);
        cam.pos = player.eye();

        cooldown -= dt;
        if window.mouse_captured() && !ui.open && cooldown <= 0.0 {
            let breaking = keys.down(keys::LBUTTON);
            let placing = keys.down(keys::RBUTTON);
            if breaking || placing {
                if let Some(hit) = world.raycast(cam.pos, cam.forward(), 6.0) {
                    let [x, y, z] = hit.block;
                    let target = world.get_block(x, y, z);
                    if breaking && target != BEDROCK {
                        world.set_block(x, y, z, block::AIR);
                        if !inv.creative {
                            if let Some(d) = drop_of(target) {
                                entities.drop_item(d, x, y, z, frame as u32);
                            }
                        }
                    } else if placing {
                        let [px, py, pz] = hit.before;
                        if let Some(b) = inv.held() {
                            if !player.overlaps_block(px, py, pz) && world.set_block(px, py, pz, b) {
                                inv.consume_held();
                            }
                        }
                    }
                }
                cooldown = 0.2;
            }
        }

        fluid_timer += dt;
        while fluid_timer >= FLUID_TICK {
            fluid_timer -= FLUID_TICK;
            world.tick_fluids(FLUID_MAX_UPDATES);
        }
        if entities.update(&world, player.centre(), &mut inv, dt) > 0 && ui.message_time <= 0.0 {
            ui.say("");
        }
        ui.message_time -= dt;

        let pcx = (player.pos.x.floor() as i32).div_euclid(CHUNK_W as i32);
        let pcz = (player.pos.z.floor() as i32).div_euclid(CHUNK_W as i32);
        let t_stream = Instant::now();
        world.stream(pcx, pcz, cfg.distance);
        let stream_s = t_stream.elapsed().as_secs_f64();

        autosave_timer += dt;
        if autosave_timer >= AUTOSAVE_SECONDS {
            autosave_timer = 0.0;
            save_everything(&mut world, &player, &cam, &inv, time_of_day);
        }

        // ---- Render ------------------------------------------------------
        let t_render = Instant::now();
        let sky = daycycle::sky_at(time_of_day);
        renderer.daylight = sky.daylight;
        renderer.sky_zenith = sky.zenith;
        renderer.sky_horizon = sky.horizon;
        free_quads.clear();
        entities.quads(&world, sky.daylight, &mut free_quads);
        {
            let frustum = renderer.frustum(&cam);
            let visible = world.visible_sections(cam.pos, cfg.distance, |min, max| frustum.aabb_visible(min, max));
            let items: Vec<DrawItem> = visible
                .iter()
                .map(|&(cx, cz, sy)| {
                    let col = &world.columns[&(cx, cz)];
                    let min = Vec3::new((cx * CHUNK_W as i32) as f32, (sy * 16) as f32, (cz * CHUNK_W as i32) as f32);
                    DrawItem {
                        quads: &col.sections[sy],
                        origin: min,
                        scale: (1u32 << col.mesh_lod) as f32,
                        min,
                        max: min + Vec3::new(16.0, 16.0, 16.0),
                    }
                })
                .collect();
            renderer.render(&cam, &items, &free_quads, &textures, &pool);
        }
        let disc = renderer.height as f32 * 0.035;
        if sky.sun_height > -0.1 {
            renderer.draw_sky_disc(&cam, sky.sun_dir, disc, 0xFFF4D6);
        }
        if sky.sun_height < 0.1 {
            renderer.draw_sky_disc(&cam, -sky.sun_dir, disc * 0.8, 0xDDE3EE);
        }
        {
            let (w, h) = (renderer.width, renderer.height);
            let mut canvas = Canvas { px: &mut renderer.color, w, h };
            draw_hud(&mut canvas, &textures, &inv, &ui);
        }
        let render_s = t_render.elapsed().as_secs_f64();
        let t_present = Instant::now();
        window.present(&renderer.color, renderer.width, renderer.height);
        let present_s = t_present.elapsed().as_secs_f64();

        // ---- Metrics -----------------------------------------------------
        stats.push(real_dt);
        title_timer += real_dt;
        if title_timer >= 0.5 {
            title_timer = 0.0;
            let s = stats.summary();
            let rs = renderer.stats;
            let ram = kbx_platform::process_memory().map_or(0.0, |m| m.working_set as f64 / 1048576.0);
            window.set_title(&format!(
                "Kebitx Craft | {:.0} FPS | 1% low {:.0} | {:.2} ms | {} tris | chunks {} | RAM {:.0} MB | {:.1} {:.1} {:.1} | {} | {}{}{}",
                s.avg_fps,
                s.low1_fps,
                s.avg_ms,
                rs.triangles,
                world.columns.len(),
                ram,
                player.pos.x,
                player.pos.y,
                player.pos.z,
                daycycle::clock(time_of_day),
                if renderer.simd() { "AVX2" } else { "scalar" },
                if player.flying { " | FLY" } else { "" },
                if inv.creative { " | CREATIVE" } else { "" },
            ));
        }

        if let Some(n) = cfg.bench_frames {
            // Skip warm-up frames (first 60) for stable numbers.
            if frame > 60 {
                bench_stats.push(real_dt);
                phase[0] += stream_s;
                phase[1] += render_s;
                phase[2] += present_s;
                phase[3] += renderer.stats.triangles as f64;
                phase[4] += renderer.stats.quads as f64;
                phase[5] += renderer.stats.geometry_ms as f64;
                phase[6] += renderer.stats.raster_ms as f64;
            }
            if frame >= n + 60 {
                print_bench(&cfg, n, &bench_stats, &phase, &world);
                if let Some(path) = &cfg.shot {
                    let png = png::encode(&renderer.color, renderer.width, renderer.height);
                    match std::fs::write(path, png) {
                        Ok(()) => println!("screenshot saved: {path}"),
                        Err(e) => eprintln!("cannot write {path}: {e}"),
                    }
                }
                break;
            }
        }
    }

    save_everything(&mut world, &player, &cam, &inv, time_of_day);
}

/// Showcase scenes for screenshots / visual checks.
fn setup_demo(demo: &str, world: &mut World, cam: &Camera, inv: &mut Inventory, entities: &mut Entities, ui: &mut Ui) {
    use kbx_voxel::block::*;
    for (b, n) in [(LOG, 12), (SAND, 9), (DIRT, 30), (COBBLE, 20), (GLASS, 2), (PLANKS, 7)] {
        inv.add(b, n);
    }
    if demo == "ui" {
        ui.open = true;
        ui.recipe = 4;
        return;
    }
    // A stone pillar topped with a water source where the camera looks, and
    // a few dropped items next to it.
    let f = Vec3::new(cam.yaw.sin(), 0.0, cam.yaw.cos());
    let Some(hit) = world.raycast(cam.pos, cam.forward(), 80.0) else { return };
    let [x, _, z] = hit.block;
    let p = Vec3::new(x as f32 + 0.5, 0.0, z as f32 + 0.5);
    let ground = world.surface_y(x, z).unwrap_or(60);
    for y in ground + 1..=ground + 4 {
        world.set_block(x, y, z, STONE);
    }
    world.set_block(x, ground + 5, z, WATER);
    let side = Vec3::new(f.z, 0.0, -f.x);
    for (k, b) in [LOG, BRICK, LAMP, SAND, PLANKS].into_iter().enumerate() {
        let q = p + side * (2.0 + k as f32 * 0.7) - f * 2.0;
        let (ix, iz) = (q.x.floor() as i32, q.z.floor() as i32);
        let gy = world.surface_y(ix, iz).unwrap_or(ground);
        entities.drop_item(b, ix, gy + 1, iz, k as u32 * 7919);
    }
}

fn print_bench(cfg: &Config, n: usize, bench_stats: &FrameStats, phase: &[f64; 7], world: &World) {
    let s = bench_stats.summary();
    println!(
        "BENCH {} frames @ {}x{} dist {}: avg {:.1} FPS ({:.2} ms) | 1% low {:.1} | 0.1% low {:.1} | worst {:.2} ms",
        n, cfg.width, cfg.height, cfg.distance, s.avg_fps, s.avg_ms, s.low1_fps, s.low01_fps, s.worst_ms
    );
    let k = 1000.0 / n as f64;
    let world_quads: usize = world.columns.values().map(|c| c.quad_count()).sum();
    println!(
        "  per frame: stream {:.2} ms | render {:.2} ms | present {:.2} ms | {:.0} quads visible -> {:.0} triangles | world quads {}",
        phase[0] * k,
        phase[1] * k,
        phase[2] * k,
        phase[4] / n as f64,
        phase[3] / n as f64,
        world_quads
    );
    println!("  render split: geometry {:.2} ms | raster {:.2} ms", phase[5] / n as f64, phase[6] / n as f64);
    let mb = |b: usize| b as f64 / (1024.0 * 1024.0);
    let blocks_bytes = world.columns.len() * kbx_voxel::chunk::COLUMN_VOLUME;
    let mesh_bytes = world_quads * size_of::<kbx_voxel::Quad>();
    if let Some(m) = kbx_platform::process_memory() {
        println!(
            "  memory: working set {:.1} MB (peak {:.1}) | private {:.1} MB | blocks {:.1} MB | meshes {:.1} MB ({} B/quad)",
            mb(m.working_set),
            mb(m.peak_working_set),
            mb(m.private),
            mb(blocks_bytes),
            mb(mesh_bytes),
            size_of::<kbx_voxel::Quad>()
        );
    }
}

/// Crosshair, hotbar, messages and the inventory / crafting screen.
fn draw_hud(c: &mut Canvas, textures: &Textures, inv: &Inventory, ui: &Ui) {
    let (w, h) = (c.w as i32, c.h as i32);
    let s = if h >= 500 { 2 } else { 1 }; // UI scale

    // Crosshair (inverted colours).
    let (cx, cy) = (w / 2, h / 2);
    for d in -5..=5 {
        for (x, y) in [(cx + d, cy), (cx, cy + d)] {
            let i = (y * w + x) as usize;
            c.px[i] = !c.px[i] & 0x00FF_FFFF;
        }
    }

    // Hotbar.
    let cell = 16 * s + 6;
    let x0 = (w - cell * HOTBAR_SLOTS as i32) / 2;
    let y0 = h - cell - 4;
    c.shade(x0 - 2, y0 - 2, cell * HOTBAR_SLOTS as i32 + 4, cell + 4, 150);
    for i in 0..HOTBAR_SLOTS {
        let bx = x0 + i as i32 * cell;
        let selected = i == inv.selected;
        c.frame(bx, y0, cell, cell, if selected { 3 } else { 1 }, if selected { 0xFFFFFF } else { 0x505050 });
        let (block, count) = if inv.creative { (HOTBAR[i], 0) } else { (inv.slots[i].block, inv.slots[i].count) };
        if inv.creative || count > 0 {
            c.icon(bx + 3, y0 + 3, 16 * s, textures, block);
        }
        if count > 1 {
            let t = count.to_string();
            c.text(bx + cell - 2 - text_width(&t, 1), y0 + cell - 9, 1, 0xFFFFFF, &t);
        }
    }
    if let Some(b) = inv.held() {
        let name = block::name(b).to_uppercase();
        c.text((w - text_width(&name, 1)) / 2, y0 - 12, 1, 0xE0E0E0, &name);
    }
    if inv.creative {
        c.text(6, 6, s, 0xFFD040, "CREATIVE");
    }
    if ui.message_time > 0.0 && !ui.message.is_empty() {
        let tw = text_width(&ui.message, s);
        c.text((w - tw) / 2, h / 2 + 24 * s, s, 0xFFFFFF, &ui.message);
    }

    if !ui.open {
        return;
    }

    // Inventory / crafting screen.
    c.shade(0, 0, w, h, 140);
    let pw = (cell * 9 + 24).max(w * 2 / 3).min(w - 8);
    let ph = (h * 3 / 4).min(h - cell - 16);
    let (px, py) = ((w - pw) / 2, (h - cell - 8 - ph) / 2);
    c.shade(px, py, pw, ph, 160);
    c.frame(px, py, pw, ph, 2, 0x909090);

    c.text(px + 10, py + 10, s, 0xFFFFFF, "INVENTORY");
    let gx = px + 10;
    let gy = py + 14 + 9 * s;
    for i in 0..SLOTS {
        let (col, row) = ((i % 9) as i32, (i / 9) as i32);
        // Show the hotbar row last, like the hotbar at the bottom.
        let row = (row + 3) % 4;
        let (bx, by) = (gx + col * cell, gy + row * cell + if row == 3 { 4 } else { 0 });
        c.frame(bx, by, cell, cell, 1, if i == inv.selected { 0xFFFFFF } else { 0x606060 });
        let st = inv.slots[i];
        if st.count > 0 {
            c.icon(bx + 3, by + 3, 16 * s, textures, st.block);
            if st.count > 1 {
                let t = st.count.to_string();
                c.text(bx + cell - 2 - text_width(&t, 1), by + cell - 9, 1, 0xFFFFFF, &t);
            }
        }
    }

    let rx = gx + 9 * cell + 16;
    if rx + 120 > px + pw {
        return; // too narrow for the recipe list
    }
    c.text(rx, py + 10, s, 0xFFFFFF, "CRAFTING");
    let line = 16 * s + 8;
    for (i, r) in RECIPES.iter().enumerate() {
        let y = gy + i as i32 * line;
        let ok = inv.can_craft(r);
        if i == ui.recipe {
            c.fill(rx - 4, y - 3, px + pw - rx - 4, line - 2, 0x30405A);
        }
        let mut x = rx;
        for (k, &(b, n)) in r.inputs.iter().enumerate() {
            if k > 0 {
                x += c.text(x, y + 4 * s, s, 0xC0C0C0, "+") + 4;
            }
            x += c.text(x, y + 4 * s, s, 0xC0C0C0, &n.to_string()) + 3;
            c.icon(x, y, 16 * s, textures, b);
            x += 16 * s + 4;
        }
        x += c.text(x, y + 4 * s, s, 0xC0C0C0, ">") + 6;
        c.icon(x, y, 16 * s, textures, r.output.0);
        x += 16 * s + 3;
        let out = format!("{} {}", r.output.1, block::name(r.output.0).to_uppercase());
        c.text(x, y + 4 * s, s, if ok { 0x80FF80 } else { 0x909090 }, &out);
    }
    let hint = "UP/DOWN: CHOOSE  ENTER: CRAFT  E: CLOSE  C: CREATIVE";
    c.text(px + 10, py + ph - 9 * s - 6, 1.max(s - 1), 0xB0B0B0, hint);
}
