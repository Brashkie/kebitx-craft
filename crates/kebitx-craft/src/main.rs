//! Kebitx Craft — native voxel sandbox with a CPU-only renderer.

mod addon;
mod creature;
mod daycycle;
mod entity;
mod hud;
mod inventory;
mod menu;
mod modhost;
mod mods;
mod netplay;
mod player;
mod png;
mod rain;
mod save;
mod sound;
mod stats;

use std::path::PathBuf;
use std::time::Instant;

use kbx_jobs::JobPool;
use kbx_life::fauna::Kind;
use kbx_life::weather::Weather;
use kbx_math::Vec3;
use kbx_platform::{Window, keys};
use kbx_render::vivid::PointLight;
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
    /// It rains from the start.
    rain: bool,
    no_simd: bool,
    no_mips: bool,
    no_clouds: bool,
    no_grading: bool,
    /// Modern lighting, whatever the settings say.
    vivid: bool,
    /// Where the camera is, whatever the settings say.
    camera: Option<menu::View>,
    mute: bool,
    no_mods: bool,
    sound_test: Option<String>,
    /// Compile an add-on, report its mistakes, and exit.
    check_addon: Option<String>,
    /// `--dist` was given (it then overrides the saved setting).
    dist_set: bool,
    /// Chunks beyond which columns use half-resolution meshes (0 = off).
    lod: Option<i32>,
    /// World name; `None` = the default "world" (benchmarks then do not save).
    world: Option<String>,
    no_save: bool,
    creative: bool,
    /// Showcase scene: "world" (water + dropped items) or "ui" (crafting).
    demo: Option<String>,
    /// Run a dedicated server instead of the game.
    server: bool,
    port: u16,
    max_players: usize,
    max_view: i32,
    /// Join a server: `host` or `host:port`.
    connect: Option<String>,
    name: String,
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
        rain: false,
        no_simd: false,
        no_mips: false,
        no_clouds: false,
        no_grading: false,
        vivid: false,
        camera: None,
        mute: false,
        no_mods: false,
        sound_test: None,
        check_addon: None,
        dist_set: false,
        lod: None,
        world: None,
        no_save: false,
        creative: false,
        demo: None,
        server: false,
        port: kbx_net::DEFAULT_PORT,
        max_players: 32,
        max_view: 16,
        connect: None,
        name: "Player".into(),
    };
    let args: Vec<String> = std::env::args().skip(1).collect();
    let mut i = 0;
    let usage = || -> ! {
        eprintln!(
            "usage: kebitx-craft [--world NAME] [--no-save] [--creative] [--seed N] [--res WxH] [--dist CHUNKS] [--lod CHUNKS]\n\
             \x20             [--connect HOST[:PORT]] [--name NAME]      join a server\n\
             \x20             [--server] [--port N] [--world NAME] [--max-players N] [--max-view CHUNKS]   run a dedicated server\n\
             \x20             [--threads N] [--time T] [--rain] [--no-simd] [--no-mips] [--no-clouds] [--no-grading] [--vivid] [--camera first|behind|front] [--mute] [--no-mods]\n\
             \x20             [--bench FRAMES] [--shot FILE.png] [--view X,Y,Z,YAW,PITCH] [--demo world|ui|chat|menu|creatures] [--sound-test FILE.wav] [--check-addon FILE.json]\n\
             defaults: --world world --res 960x540 --dist 8 --seed 1337 (new worlds) --time 0.18"
        );
        std::process::exit(2);
    };
    while i < args.len() {
        // Flags without a value.
        let flag = match args[i].as_str() {
            "--no-simd" => Some(&mut c.no_simd),
            "--no-mips" => Some(&mut c.no_mips),
            "--no-clouds" => Some(&mut c.no_clouds),
            "--no-grading" => Some(&mut c.no_grading),
            "--vivid" => Some(&mut c.vivid),
            "--rain" => Some(&mut c.rain),
            "--mute" => Some(&mut c.mute),
            "--no-mods" => Some(&mut c.no_mods),
            "--no-save" => Some(&mut c.no_save),
            "--creative" => Some(&mut c.creative),
            "--server" => Some(&mut c.server),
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
            "--connect" => c.connect = Some(val),
            "--name" => c.name = val,
            "--port" => c.port = val.parse().unwrap_or_else(|_| usage()),
            "--max-players" => {
                c.max_players = val
                    .parse()
                    .ok()
                    .filter(|&n| n > 0)
                    .unwrap_or_else(|| usage())
            }
            "--max-view" => {
                c.max_view = val
                    .parse()
                    .ok()
                    .filter(|n| (3..=32).contains(n))
                    .unwrap_or_else(|| usage())
            }
            "--demo" if ["world", "ui", "chat", "menu", "creatures"].contains(&val.as_str()) => {
                c.demo = Some(val)
            }
            "--time" => c.time = val.parse().unwrap_or_else(|_| usage()),
            "--camera" => {
                c.camera = Some(match val.as_str() {
                    "first" => menu::View::First,
                    "behind" => menu::View::Behind,
                    "front" => menu::View::Front,
                    _ => usage(),
                })
            }
            "--lod" => c.lod = Some(val.parse().unwrap_or_else(|_| usage())),
            "--res" => {
                let (w, h) = val.split_once('x').unwrap_or_else(|| usage());
                c.width = w.parse().unwrap_or_else(|_| usage());
                c.height = h.parse().unwrap_or_else(|_| usage());
            }
            "--dist" => {
                c.distance = val.parse().unwrap_or_else(|_| usage());
                c.dist_set = true;
            }
            "--seed" => c.seed = val.parse().unwrap_or_else(|_| usage()),
            "--threads" => c.threads = val.parse().unwrap_or_else(|_| usage()),
            "--bench" => c.bench_frames = Some(val.parse().unwrap_or_else(|_| usage())),
            "--shot" => c.shot = Some(val),
            "--sound-test" => c.sound_test = Some(val),
            "--check-addon" => c.check_addon = Some(val),
            "--view" => {
                let v: Vec<f32> = val
                    .split(',')
                    .filter_map(|p| p.trim().parse().ok())
                    .collect();
                if v.len() != 5 {
                    usage();
                }
                c.view = Some([v[0], v[1], v[2], v[3], v[4]]);
            }
            _ => usage(),
        }
        i += 2;
    }
    if c.world
        .as_deref()
        .is_some_and(|w| w.is_empty() || w.contains(['/', '\\', '.', ':']))
    {
        eprintln!("--world: use a plain name (letters, digits, - and _)");
        std::process::exit(2);
    }
    if c.connect.is_some() && !kbx_net::protocol::valid_name(&c.name) {
        eprintln!("--name: 1-16 letters, digits, _ or -");
        std::process::exit(2);
    }
    c.distance = c.distance.clamp(2, 32);
    c
}

/// Tracks key transitions between frames.
struct Keys {
    prev: [bool; 256],
    cur: [bool; 256],
    /// While typing in the chat the game sees no keys. Edges still track
    /// the real state, so a key held while the chat closes does not fire.
    masked: bool,
}

impl Keys {
    fn update(&mut self, w: &Window) {
        self.prev = self.cur;
        for (vk, k) in self.cur.iter_mut().enumerate() {
            *k = w.key_down(vk as i32);
        }
    }
    fn down(&self, vk: i32) -> bool {
        !self.masked && self.cur[vk as usize]
    }
    fn pressed(&self, vk: i32) -> bool {
        !self.masked && self.cur[vk as usize] && !self.prev[vk as usize]
    }
}

/// One line of the chat log.
struct ChatLine {
    text: String,
    color: u32,
    /// Seconds since it arrived (lines fade out after `CHAT_SHOW`).
    age: f32,
}

const CHAT_SHOW: f32 = 10.0;
const CHAT_KEEP: usize = 50;

/// Inventory / crafting screen state and on-screen messages.
struct Ui {
    open: bool,
    /// The game's own and those of the add-ons.
    recipes: Vec<inventory::Recipe>,
    recipe: usize,
    message: String,
    message_time: f32,
    chat: Vec<ChatLine>,
    /// The line being typed, while the chat input is open.
    typing: Option<String>,
    blink: f32,
}

impl Ui {
    fn say(&mut self, s: impl Into<String>) {
        self.message = s.into();
        self.message_time = 2.5;
    }

    fn log(&mut self, text: impl Into<String>, color: u32) {
        self.chat.push(ChatLine {
            text: text.into(),
            color,
            age: 0.0,
        });
        if self.chat.len() > CHAT_KEEP {
            self.chat.remove(0);
        }
    }
}

/// Built-in chat commands (never sent to the server). `None` if unknown.
#[allow(clippy::too_many_arguments)]
fn chat_command(
    cmd: &str,
    mods: &mods::Mods,
    inv: &mut Inventory,
    weather: Option<&mut Weather>,
    seed: u32,
    pos: Vec3,
    time: f32,
) -> Option<String> {
    let mut words = cmd.split_whitespace();
    Some(match words.next().unwrap_or("") {
        "/help" => "commands: /help /seed /pos /time /weather /mods /give".to_string(),
        "/give" if !inv.creative => "/give works in creative mode (C)".to_string(),
        "/give" => {
            let (name, count) = (
                words.next().unwrap_or(""),
                words.next().map_or(Some(64), |n| n.parse().ok()),
            );
            match (
                block::named(name).filter(|&b| kbx_voxel::custom::is_item(b)),
                count,
            ) {
                (Some(b), Some(n @ 1..=999)) => format!("given: {} {name}", n - inv.add(b, n)),
                _ => "usage: /give BLOCK [COUNT]".to_string(),
            }
        }
        "/weather" => match (words.next(), weather) {
            (None, Some(w)) => format!("weather: {}", if w.raining() { "rain" } else { "clear" }),
            (Some(to @ ("rain" | "clear")), Some(w)) if inv.creative => {
                w.set(to == "rain");
                format!("weather: {to}")
            }
            (Some("rain" | "clear"), Some(_)) => "/weather works in creative mode (C)".to_string(),
            (_, None) => "the server decides the weather".to_string(),
            _ => "usage: /weather rain|clear".to_string(),
        },
        "/seed" => format!("seed: {seed}"),
        "/pos" => format!("position: {:.1} {:.1} {:.1}", pos.x, pos.y, pos.z),
        "/time" => format!("time: {}", daycycle::clock(time)),
        "/mods" if mods.names().is_empty() => "no mods loaded".to_string(),
        "/mods" => format!("mods: {}", mods.names().join(", ")),
        _ => return None,
    })
}

fn main() {
    if std::env::args().nth(1).as_deref() == Some("--mod-host") {
        modhost::run(); // this process is for a mod (see `mods`)
    }
    let mut cfg = parse_args();
    let bench = cfg.bench_frames.is_some();
    if let Some(path) = &cfg.check_addon {
        if let Err(e) = addon::check(std::path::Path::new(path)) {
            eprintln!("error: {e}");
            std::process::exit(1);
        }
        return;
    }
    if let Some(path) = &cfg.sound_test {
        match sound::write_sound_test(path) {
            Ok(n) => println!("sound test: {n} sounds x 2 variants written to {path}"),
            Err(e) => eprintln!("error: cannot write {path}: {e}"),
        }
        return;
    }
    let pool = if cfg.threads > 0 {
        JobPool::new(cfg.threads - 1)
    } else {
        JobPool::with_available_parallelism()
    };

    if cfg.server {
        netplay::run_server(netplay::ServerConfig {
            world: cfg.world.clone().unwrap_or_else(|| "server".into()),
            no_save: cfg.no_save,
            seed: cfg.seed,
            port: cfg.port,
            max_players: cfg.max_players,
            max_view: cfg.max_view,
            threads: (pool.threads() / 2).max(2),
            day_seconds: daycycle::DAY_SECONDS,
        });
        return;
    }

    // Player settings (kebitx-craft.cfg); command-line options win, and
    // benchmarks ignore the file so they stay reproducible.
    let mut settings = if bench {
        menu::Settings::default()
    } else {
        menu::Settings::load()
    };
    if bench || cfg.dist_set {
        settings.distance = cfg.distance;
    }
    settings.clouds &= !cfg.no_clouds;
    settings.grading &= !cfg.no_grading;
    settings.vivid |= cfg.vivid;
    settings.view = cfg.camera.unwrap_or(settings.view);
    if bench {
        // Reproducible, and each name looks its own way.
        let name = cfg
            .name
            .bytes()
            .fold(0u32, |h, b| h.wrapping_mul(31).wrapping_add(b as u32));
        settings.look = entity::Look::from_seed(name);
    }
    cfg.distance = settings.distance;

    // Online: the server owns the world (seed, edits, saving).
    let mut online = match &cfg.connect {
        Some(addr) => {
            match netplay::Online::connect(addr, &cfg.name, cfg.distance, settings.look) {
                Ok(o) => {
                    println!("connected to {addr} as {} (seed {})", cfg.name, o.seed());
                    Some(o)
                }
                Err(e) => {
                    eprintln!("{e}");
                    std::process::exit(1);
                }
            }
        }
        None => None,
    };

    // Persistence: off on request, online, and in benchmarks unless a world
    // is named explicitly (benchmarks must be reproducible).
    let save_dir = (!cfg.no_save && online.is_none() && (!bench || cfg.world.is_some()))
        .then(|| PathBuf::from("saves").join(cfg.world.as_deref().unwrap_or("world")));
    let level = save_dir.as_deref().and_then(Level::load);
    let seed = online
        .as_ref()
        .map(|o| o.seed())
        .unwrap_or(level.as_ref().map_or(cfg.seed, |l| l.seed));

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

    // The blocks of a world's add-ons keep their ids (`blocks.txt`).
    let mut palette = save_dir
        .as_deref()
        .map(save::load_palette)
        .unwrap_or_default();
    palette.register_missing();
    let mut textures = Textures::generate();
    // Background streaming threads: a third of the cores (min 2); the job pool
    // keeps all cores for rendering.
    let stream_threads = (pool.threads() / 3).max(2);
    let mut world = World::new(
        seed,
        stream_threads,
        save_dir.as_ref().map(|d| d.join("columns")),
    );
    world.simulate = online.is_none();
    let mut renderer = Renderer::new(cfg.width, cfg.height);
    renderer.set_simd(!cfg.no_simd);
    renderer.mipmaps = !cfg.no_mips;
    println!(
        "rasterizer: {} | mipmaps: {}",
        if renderer.simd() {
            "AVX2 (8 px/iteration)"
        } else {
            "scalar"
        },
        if renderer.mipmaps { "on" } else { "off" }
    );
    // Benchmarks stay silent (and free of audio-thread noise).
    let mut sfx = sound::Sfx::new(!cfg.mute && !bench);
    println!("audio: {}", sfx.describe());
    apply_settings(&settings, cfg.lod, seed, &mut world, &mut renderer, &sfx);
    let mut menu = menu::Menu::default();
    menu.open = cfg.demo.as_deref() == Some("menu");
    if menu.open {
        menu.show_player();
    }
    // Creatures live offline only (a server does not simulate them yet).
    let mut herd = kbx_life::fauna::Herd::new(seed ^ 0x00C0_FFEE);
    let mut was_captured = false;

    // Initial world load around the spawn point.
    let load_start = Instant::now();
    let (sx, sz) = match (&cfg.view, &level, &online) {
        (Some(v), _, _) => (v[0], v[2]),
        (None, _, Some(o)) => (o.spawn()[0], o.spawn()[2]),
        (None, Some(l), None) => (l.pos[0], l.pos[2]),
        _ => (8.5, 8.5),
    };
    let (scx, scz) = (
        (sx.floor() as i32).div_euclid(CHUNK_W as i32),
        (sz.floor() as i32).div_euclid(CHUNK_W as i32),
    );
    world.loading = true;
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
    world.loading = false;
    println!(
        "spawn area ready: {} columns in {:.0} ms",
        world.columns.len(),
        load_start.elapsed().as_secs_f64() * 1000.0
    );

    let spawn_y = world.surface_y(8, 8).unwrap_or(80) + 1;
    let mut player = Player::new(Vec3::new(8.5, spawn_y as f32, 8.5));
    let mut cam = Camera {
        pos: player.eye(),
        yaw: 0.6,
        pitch: -0.15,
        fov_y: 70f32.to_radians(),
    };
    let mut inv = Inventory::default();
    let mut time_of_day = cfg.time;
    let mut weather = Weather::new(seed);
    let mut falling = rain::Rain::new();
    if let Some(l) = &level {
        player.pos = Vec3::new(l.pos[0], l.pos[1], l.pos[2]);
        player.flying = l.flying;
        cam.yaw = l.yaw;
        cam.pitch = l.pitch;
        inv = l.inventory.clone();
        time_of_day = l.time;
        weather.resume(&l.weather);
    }
    if cfg.rain {
        weather.resume("1,3600");
    }
    inv.creative |= cfg.creative;
    if let Some(o) = &online {
        let s = o.spawn();
        player.pos = Vec3::new(s[0], s[1], s[2]);
        time_of_day = o.time();
    }
    if let Some(v) = cfg.view {
        player.pos = Vec3::new(v[0], v[1] - player::EYE, v[2]);
        player.flying = true;
        cam.yaw = v[3];
        cam.pitch = v[4];
    } else if bench && cfg.demo.is_none() {
        player.flying = true;
        player.pos.y += 20.0;
    }

    let mut entities = Entities::default();
    let mut free_quads: Vec<FreeQuad> = Vec::new();
    let mut ui = Ui {
        open: false,
        recipes: RECIPES.to_vec(),
        recipe: 0,
        message: String::new(),
        message_time: 0.0,
        chat: Vec::new(),
        typing: None,
        blink: 0.0,
    };
    if let Some(demo) = &cfg.demo {
        cam.pos = player.eye();
        setup_demo(demo, &mut world, &cam, &mut inv, &mut entities, &mut ui);
    }
    if cfg.demo.as_deref() == Some("creatures") {
        // Two of each kind on the ground in front of the camera.
        let f = Vec3::new(cam.yaw.sin(), 0.0, cam.yaw.cos());
        let r = Vec3::new(cam.yaw.cos(), 0.0, -cam.yaw.sin());
        // Two of each, in rows: the smallest in front.
        let spots = [
            (6.0, -3.6),
            (4.6, 2.6),
            (9.5, -5.5),
            (4.0, -1.0),
            (10.5, 3.6),
            (3.6, 0.9),
            (5.4, 0.2),
            (0.0, 0.0),
            (4.4, -2.2),
            (6.6, 1.6),
            (3.4, 3.4),
            (7.8, -0.9),
            (2.6, -0.4),
        ];
        for (kind, (a, b)) in Kind::game().zip(spots).filter(|(k, _)| !k.swims()) {
            for (da, db) in [(0.0, 0.0), (1.1, 0.9)] {
                let p = cam.pos + f * (a + da) + r * (b + db);
                if let Some(id) = herd.place(kind, &world, p.x.floor() as i32, p.z.floor() as i32) {
                    herd.face(id, cam.pos - r * 2.0);
                }
            }
        }
        println!("demo: {} creatures", herd.mobs.len());
    }
    let mut keys = Keys {
        prev: [false; 256],
        cur: [false; 256],
        masked: false,
    };
    let mut stats = FrameStats::new(2000);
    let mut bench_stats = FrameStats::new(cfg.bench_frames.unwrap_or(1).max(1));
    let mut cooldown = 0.0f32;
    let mut title_timer = 0.0f32;
    // Frames per second for the corner (if wanted), and seconds played.
    let mut fps_text = String::new();
    let mut clock = 0.0f32;
    let mut fluid_timer = 0.0f32;
    let mut autosave_timer = 0.0f32;
    let mut frame = 0usize;
    let mut phase = [0.0f64; 9];
    let mut last = Instant::now();

    let save_everything = |world: &mut World,
                           player: &Player,
                           cam: &Camera,
                           inv: &Inventory,
                           time: f32,
                           weather: &Weather,
                           mods: &mods::Mods| {
        let Some(dir) = save_dir.as_deref() else {
            return;
        };
        let level = Level {
            seed,
            time,
            weather: weather.to_text(),
            pos: [player.pos.x, player.pos.y, player.pos.z],
            yaw: cam.yaw,
            pitch: cam.pitch,
            flying: player.flying,
            inventory: inv.clone(),
        };
        match world.save_all().and_then(|n| {
            level
                .save(dir)
                .and_then(|_| save::save_variables(dir, &mods.variables()))
                .map(|_| n)
        }) {
            Ok(n) => println!("saved: {n} modified columns + level.dat"),
            Err(e) => eprintln!("error: save failed: {e}"),
        }
    };

    // What the mods may touch, borrowed for one call.
    // Lines the mods wrote, for the chat.
    let mut mod_lines: Vec<String> = Vec::new();
    macro_rules! host {
        () => {
            mods::Host::new(
                &mut world,
                &mut inv,
                &mut herd,
                &mut time_of_day,
                &mut weather,
                player.pos,
                player.eye(),
                cam.forward(),
            )
        };
    }
    // Runs `$body` with the mods' view of the game in `$h`, then shows what
    // they wrote and plays what they asked for.
    macro_rules! with_mods {
        ($h:ident => $body:expr) => {{
            let mut $h = host!();
            let r = $body;
            mod_lines.append(&mut $h.lines);
            for s in $h.sounds.drain(..) {
                sfx.play(s, 0.7);
            }
            r
        }};
    }
    // Mods: local worlds only (a server would reject their changes), and
    // never in benchmarks.
    let mut game_mods = mods::Mods::default();
    if online.is_none() && !bench && !cfg.no_mods {
        let saved = save_dir
            .as_deref()
            .map(save::load_variables)
            .unwrap_or_default();
        let dirs = (std::path::Path::new("mods"), std::path::Path::new("addons"));
        game_mods = with_mods!(h => mods::Mods::load(dirs.0, dirs.1, &mut palette, &saved, &mut h));
        ui.recipes.extend(game_mods.take_recipes());
        if let Some(dir) = &save_dir {
            save::save_palette(dir, &palette);
        }
        // The add-ons' blocks have textures now.
        textures = Textures::generate();
    }

    while window.pump() {
        let now = Instant::now();
        let real_dt = (now - last).as_secs_f32();
        last = now;
        // Bench mode uses a fixed step so the camera path is reproducible.
        let dt = if bench { 1.0 / 60.0 } else { real_dt.min(0.1) };
        frame += 1;

        // ---- Input -------------------------------------------------------
        keys.update(&window);
        // Chat: Enter opens the input line; while it is open the typed text
        // goes there and the game ignores the keyboard.
        let typed = window.take_chars();
        let was_typing = ui.typing.is_some();
        if let Some(mut line) = ui.typing.take() {
            let mut open = true;
            for ch in typed {
                match ch {
                    '\r' => {
                        open = false;
                        if let Some(text) = kbx_net::protocol::clean_chat(&line) {
                            if text.starts_with('/') {
                                match chat_command(
                                    &text,
                                    &game_mods,
                                    &mut inv,
                                    online.is_none().then_some(&mut weather),
                                    seed,
                                    player.pos,
                                    time_of_day,
                                ) {
                                    Some(line) => ui.log(line, netplay::CHAT_EVENT),
                                    None => {
                                        if online.is_some() {
                                            online.as_mut().unwrap().chat(&text); // the server's add-ons may know it
                                        } else if !with_mods!(h => game_mods.command(&mut h, &text))
                                        {
                                            mod_lines.push("unknown command (try /help)".into());
                                        }
                                    }
                                }
                            } else if let Some(o) = &mut online {
                                o.chat(&text);
                            } else {
                                ui.log(format!("<{}> {text}", cfg.name), netplay::CHAT_TEXT);
                                sfx.play(kbx_audio::Sound::Chat, 0.6);
                            }
                        }
                        break;
                    }
                    '\u{1b}' => {
                        open = false;
                        break;
                    }
                    '\u{8}' => {
                        line.pop();
                    }
                    c if !c.is_control() && line.chars().count() < kbx_net::protocol::MAX_CHAT => {
                        line.push(c)
                    }
                    _ => {}
                }
            }
            if open {
                ui.typing = Some(line);
            }
        } else if keys.pressed(keys::ENTER) && !ui.open && !menu.open && !bench {
            ui.typing = Some(String::new());
            ui.blink = 0.0;
        }
        keys.masked = was_typing || ui.typing.is_some();
        if keys.pressed(keys::key(b'E')) && !bench && !menu.open {
            ui.open = !ui.open;
            sfx.play(kbx_audio::Sound::Click, 0.6);
            window.set_mouse_captured(!ui.open);
        }
        // Esc: closes the inventory, else opens / closes the pause menu.
        // Losing the focus while playing opens the menu too.
        let lost_focus =
            was_captured && !window.mouse_captured() && !ui.open && ui.typing.is_none();
        if (keys.pressed(keys::ESCAPE) || lost_focus) && !bench {
            if ui.open {
                ui.open = false;
                window.set_mouse_captured(true);
            } else {
                menu.open = !menu.open || lost_focus;
                window.set_mouse_captured(!menu.open);
                sfx.play(kbx_audio::Sound::Click, 0.6);
                if !menu.open {
                    cooldown = 0.25;
                }
            }
        }
        let mut quit = false;
        if menu.open {
            let (cw, ch) = window.client_size();
            let (mx, my) = window.cursor_pos();
            let inp = menu::MenuInput {
                up: keys.pressed(keys::UP),
                down: keys.pressed(keys::DOWN),
                left: keys.pressed(keys::LEFT),
                right: keys.pressed(keys::RIGHT),
                enter: keys.pressed(keys::ENTER),
                cursor: (cw > 0 && ch > 0)
                    .then(|| (mx * cfg.width as i32 / cw, my * cfg.height as i32 / ch)),
                click: keys.pressed(keys::LBUTTON),
                right_click: keys.pressed(keys::RBUTTON),
            };
            match menu.handle(&inp, &mut settings, (cfg.width as i32, cfg.height as i32)) {
                menu::MenuAction::Resume => {
                    menu.open = false;
                    window.set_mouse_captured(true);
                    cooldown = 0.25;
                }
                menu::MenuAction::Quit => quit = true,
                menu::MenuAction::Changed => {
                    cfg.distance = settings.distance;
                    apply_settings(&settings, cfg.lod, seed, &mut world, &mut renderer, &sfx);
                    settings.save();
                    sfx.play(kbx_audio::Sound::Click, 0.6);
                }
                menu::MenuAction::None => {}
            }
        }
        if quit {
            break;
        }
        if !ui.open
            && !menu.open
            && !window.mouse_captured()
            && keys.pressed(keys::LBUTTON)
            && window.is_focused()
            && !bench
        {
            window.set_mouse_captured(true);
            cooldown = 0.25; // the capturing click must not break a block
        }
        was_captured = window.mouse_captured();
        let (mdx, mdy) = window.mouse_delta();
        let look = settings.mouse_scale();
        let up = if settings.invert { -1.0 } else { 1.0 };
        cam.yaw += mdx as f32 * look;
        cam.pitch = (cam.pitch - mdy as f32 * look * up).clamp(-1.55, 1.55);
        cam.fov_y = (settings.fov as f32).to_radians();
        // The pause menu stops the world (offline only: a server never waits).
        let dt = if menu.open && online.is_none() {
            0.0
        } else {
            dt
        };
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
            ui.say(if inv.creative {
                "CREATIVE MODE"
            } else {
                "SURVIVAL MODE"
            });
        }
        if keys.pressed(keys::key(b'M')) {
            renderer.mipmaps = !renderer.mipmaps;
        }
        if keys.pressed(keys::key(b'G')) {
            renderer.grading = !renderer.grading;
            ui.say(if renderer.grading {
                "COLOR GRADING ON"
            } else {
                "COLOR GRADING OFF"
            });
        }
        if keys.pressed(keys::key(b'L')) {
            settings.vivid = renderer.set_vivid(!settings.vivid);
            settings.save();
            ui.say(if settings.vivid {
                "VIVID VISUALS ON"
            } else {
                "VIVID VISUALS OFF"
            });
        }
        if keys.pressed(keys::F5) {
            settings.view = settings.view.next();
            settings.save();
        }
        if keys.pressed(keys::F3) {
            settings.show_fps = !settings.show_fps;
            settings.save();
        }
        if keys.pressed(keys::key(b'V')) {
            let on = !renderer.simd();
            renderer.set_simd(on);
        }
        if ui.open {
            if keys.pressed(keys::UP) {
                ui.recipe = (ui.recipe + ui.recipes.len() - 1) % ui.recipes.len();
            }
            if keys.pressed(keys::DOWN) {
                ui.recipe = (ui.recipe + 1) % ui.recipes.len();
            }
            if keys.pressed(keys::ENTER) {
                let r = ui.recipes[ui.recipe].clone();
                if inv.craft(&r) {
                    ui.say(format!(
                        "CRAFTED {} {}",
                        r.output.1,
                        block::name(r.output.0)
                    ));
                    sfx.play(kbx_audio::Sound::Place(kbx_audio::Material::Wood), 0.8);
                } else if !inv.can_craft(&r) {
                    ui.say("MISSING INGREDIENTS");
                } else {
                    ui.say("INVENTORY FULL");
                }
            }
        }
        // Online: apply what the server sent (edits, columns, players, time).
        if let Some(o) = &mut online {
            for (line, color) in o.update(&mut world, &mut time_of_day, &mut weather, dt) {
                ui.log(line, color);
                sfx.play(kbx_audio::Sound::Chat, 0.6);
            }
            // What the server's add-ons bring: blocks need their textures.
            if std::mem::take(&mut o.new_content) {
                textures = Textures::generate();
                ui.recipes.append(&mut o.recipes);
            }
            for (b, n) in o.gifts.drain(..) {
                inv.add(b, n);
            }
            for s in o.sounds.drain(..) {
                sfx.play(s, 0.7);
            }
            if o.is_closed() {
                eprintln!("disconnected from the server");
                break;
            }
        }
        // Time passes (frozen in bench mode); hold T to fast-forward. Online,
        // the server's clock wins (it is re-sent every few seconds).
        if !bench {
            let speed = if keys.down(keys::key(b'T')) {
                60.0
            } else {
                1.0
            };
            time_of_day = (time_of_day + dt * speed / daycycle::DAY_SECONDS).rem_euclid(1.0);
            weather.update(dt * speed);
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
        if ui.open || menu.open || (bench && cfg.view.is_some()) {
            input = MoveInput::NONE;
        } else if bench && cfg.demo.is_none() {
            cam.yaw = frame as f32 * 0.004;
            cam.pitch = -0.25;
            input = MoveInput {
                wish: Vec3::new(1.0, 0.0, 0.3),
                ..MoveInput::NONE
            };
        }

        // ---- Simulation --------------------------------------------------
        player.update(&world, &input, dt);
        cam.pos = player.eye();
        let below = world.get_block(
            player.pos.x.floor() as i32,
            (player.pos.y - 0.05).floor() as i32,
            player.pos.z.floor() as i32,
        );
        sfx.player(&player, below, dt);
        // Creatures: simulated here offline, by the server online.
        let calls: Vec<(Kind, Vec3)> = match &mut online {
            None => {
                let daylight = kbx_life::fauna::daylight(time_of_day);
                let ids = herd.update(&world, &[player.pos], daylight, dt);
                ids.iter()
                    .filter_map(|&id| herd.get(id))
                    .map(|m| (m.kind, m.pos))
                    .collect()
            }
            Some(o) => o.take_mob_calls(),
        };
        for (kind, p) in calls {
            sfx.play_at(creature::call_of(kind), p, player.eye(), cam.yaw);
        }

        cooldown -= dt;
        if window.mouse_captured() && !ui.open && cooldown <= 0.0 {
            let breaking = keys.down(keys::LBUTTON);
            let placing = keys.down(keys::RBUTTON);
            if breaking || placing {
                // A creature in front of the targeted block takes the hit.
                let block_hit = world.raycast(cam.pos, cam.forward(), 6.0);
                let reach = block_hit.as_ref().map_or(4.5, |h| {
                    let c = Vec3::new(
                        h.block[0] as f32 + 0.5,
                        h.block[1] as f32 + 0.5,
                        h.block[2] as f32 + 0.5,
                    );
                    ((c - cam.pos).length() - 0.5).min(4.5)
                });
                let mob_hit = match &mut online {
                    _ if !breaking => None,
                    None => herd
                        .pick(cam.pos, cam.forward(), reach)
                        .and_then(|(id, _)| {
                            herd.knock(id, cam.forward(), cam.pos);
                            herd.get(id).map(|m| m.kind)
                        }),
                    Some(o) => o.hit_mob(cam.pos, cam.forward(), reach),
                };
                if let Some(kind) = mob_hit {
                    sfx.play(creature::call_of(kind), 1.0); // knocked back; no block broken this click
                } else if let Some(hit) = block_hit {
                    let [x, y, z] = hit.block;
                    let target = world.get_block(x, y, z);
                    if breaking && target != BEDROCK {
                        world.set_block(x, y, z, block::AIR);
                        sfx.broke(target);
                        with_mods!(h => game_mods.block_broken(&mut h, [x, y, z], target));
                        if let Some(o) = &mut online {
                            o.edit([x, y, z], block::AIR);
                        }
                        if !inv.creative {
                            if let Some(d) = drop_of(target) {
                                entities.drop_item(d, x, y, z, frame as u32);
                            }
                        }
                    } else if placing {
                        let [px, py, pz] = hit.before;
                        if let Some(b) = inv.held() {
                            if !player.overlaps_block(px, py, pz) && world.set_block(px, py, pz, b)
                            {
                                inv.consume_held();
                                sfx.placed(b);
                                with_mods!(h => game_mods.block_placed(&mut h, [px, py, pz], b));
                                if let Some(o) = &mut online {
                                    o.edit([px, py, pz], b);
                                }
                            }
                        }
                    }
                }
                cooldown = 0.2;
            }
        }

        if let Some(o) = &mut online {
            o.send_state(player.pos, cam.yaw, cam.pitch, dt);
        }
        // Water: simulated by the server when online (its changes arrive as edits).
        fluid_timer += dt;
        while online.is_none() && fluid_timer >= FLUID_TICK {
            fluid_timer -= FLUID_TICK;
            world.tick_fluids(FLUID_MAX_UPDATES);
        }
        // Loose blocks and growth: online, only the picture of what falls.
        world.tick_physics(dt);
        if online.is_none() && !bench {
            let c = |v: f32| (v.floor() as i32).div_euclid(CHUNK_W as i32);
            world.tick_growth(&[(c(player.pos.x), c(player.pos.z))], dt);
        }
        world.take_falls();
        if entities.update(&world, player.centre(), &mut inv, dt) > 0 {
            sfx.play(kbx_audio::Sound::Pickup, 0.7);
            if ui.message_time <= 0.0 {
                ui.say("");
            }
        }
        if dt > 0.0 {
            with_mods!(h => game_mods.tick(&mut h, dt));
        }
        for line in mod_lines.drain(..) {
            ui.log(line, netplay::CHAT_EVENT);
        }
        ui.message_time -= dt;
        ui.blink += dt;
        for l in &mut ui.chat {
            l.age += dt;
        }

        let pcx = (player.pos.x.floor() as i32).div_euclid(CHUNK_W as i32);
        let pcz = (player.pos.z.floor() as i32).div_euclid(CHUNK_W as i32);
        let t_stream = Instant::now();
        world.stream(pcx, pcz, cfg.distance);
        let stream_s = t_stream.elapsed().as_secs_f64();

        autosave_timer += dt;
        if autosave_timer >= AUTOSAVE_SECONDS {
            autosave_timer = 0.0;
            save_everything(
                &mut world,
                &player,
                &cam,
                &inv,
                time_of_day,
                &weather,
                &game_mods,
            );
        }

        // ---- Render ------------------------------------------------------
        let t_render = Instant::now();
        falling.update(&world, cam.pos, weather.rain, &sfx, dt);
        let sky = daycycle::sky_at(time_of_day, weather.rain);
        // Rain hides what is far.
        let far = (cfg.distance * CHUNK_W as i32) as f32 - 6.0;
        renderer.fog_end = far * (1.0 - 0.3 * weather.rain);
        renderer.fog_start = renderer.fog_end * (0.55 - 0.4 * weather.rain);
        renderer.light = sky.light;
        renderer.face_shade = sky.face_shade;
        if let Some(cl) = &mut renderer.clouds {
            cl.color = sky.cloud;
            cl.opacity = sky.cloud_opacity;
            // Wind: the layer drifts slowly along +x.
            cl.offset[0] += dt * 1.6;
            cl.offset[1] += dt * 0.4;
        }
        renderer.sky_zenith = sky.zenith;
        renderer.sky_horizon = sky.horizon;
        free_quads.clear();
        entities.quads(&world, &mut free_quads);
        entity::falling_quads(&world, &mut free_quads);
        match &online {
            None => creature::herd_quads(&herd, &world, &mut free_quads),
            Some(o) => o.mob_quads(&world, &mut free_quads),
        }
        if let Some(o) = &online {
            o.quads(&world, &mut free_quads);
        }
        clock += dt;
        let pose = entity::Pose {
            yaw: cam.yaw,
            pitch: cam.pitch,
            walk: player.walk,
            swing: player.swing,
            time: clock,
        };
        // Seen from outside, the player is there too.
        let view = outside_view(&cam, settings.view, &world);
        if settings.view != menu::View::First {
            let light = entity::light_at(&world, player.pos + Vec3::new(0.0, 1.6, 0.0));
            entity::push_avatar(&mut free_quads, player.pos, pose, settings.look, light);
        }
        if renderer.vivid_on() {
            let held = inv.held() == Some(block::LAMP);
            let mut lights = Vec::new();
            if held {
                let (f, u) = (cam.forward(), Vec3::UP);
                lights.push(PointLight {
                    pos: cam.pos + f * 0.5 - u * 0.3,
                    radius: 13.0,
                    color: [1.5, 0.8, 0.33],
                });
            }
            for g in creature::lights(&herd, online.as_ref()) {
                lights.push(PointLight {
                    pos: g,
                    radius: 7.0,
                    color: [1.1, 0.55, 0.2],
                });
            }
            entities.lights(&mut lights);
            lights.retain(|l| renderer.light_matters(&view, l));
            let v = renderer.vivid.as_mut().unwrap();
            v.lights = lights;
            v.ambience = daycycle::ambience_at(time_of_day, weather.rain);
            v.time += dt;
            v.block_lights(view.pos, &world, &pool);
            // The player's own body: nobody sees it from the eyes, but the
            // sun does.
            v.unseen.clear();
            if settings.view == menu::View::First {
                entity::push_avatar(&mut v.unseen, player.pos, pose, settings.look, 0.0);
            }
            if v.needs_shadows(view.pos, world.mesh_version()) {
                let near =
                    world.sections_around(view.pos, kbx_render::vivid::Vivid::shadow_reach());
                let items: Vec<DrawItem> = near
                    .iter()
                    .map(|&(cx, cz, sy, col)| draw_item(cx, cz, sy, col))
                    .collect();
                v.draw_shadows(view.pos, world.mesh_version(), &items, &pool);
            }
        }
        if renderer.wants_mirror() {
            // What water mirrors may be anywhere around, seen or not.
            let mut near = world.sections_around(view.pos, renderer.fog_end.min(112.0));
            let d2 = |&(cx, cz, ..): &(i32, i32, usize, &kbx_voxel::Column)| {
                let (x, z) = (
                    (cx * 16 + 8) as f32 - view.pos.x,
                    (cz * 16 + 8) as f32 - view.pos.z,
                );
                x * x + z * z
            };
            near.sort_by(|a, b| d2(a).total_cmp(&d2(b)));
            let near: Vec<DrawItem> = near
                .iter()
                .map(|&(cx, cz, sy, col)| draw_item(cx, cz, sy, col))
                .collect();
            renderer.render_mirror(&view, &near, &free_quads, &textures, &pool);
        }
        {
            let visible =
                world.visible_sections(view.pos, cfg.distance, &renderer.frustum_planes(&view));
            let items: Vec<DrawItem> = visible
                .iter()
                .map(|&(cx, cz, sy, col)| draw_item(cx, cz, sy, col))
                .collect();
            renderer.render(&view, &items, &free_quads, &textures, &pool);
        }
        let disc = renderer.height as f32 * 0.035;
        // Neither sun nor moon through the clouds.
        if sky.sun_height > -0.1 && weather.rain < 0.5 {
            renderer.draw_sky_disc(&view, sky.sun_dir, disc, 0xFFF4D6);
        }
        if sky.sun_height < 0.1 && weather.rain < 0.5 {
            renderer.draw_sky_disc(&view, -sky.sun_dir, disc * 0.8, 0xDDE3EE);
        }
        if weather.rain > 0.0 {
            falling.draw(&mut renderer, &view, weather.rain, sky.horizon, &pool);
        }
        {
            let (w, h) = (renderer.width, renderer.height);
            let mut canvas = Canvas {
                px: &mut renderer.color,
                w,
                h,
            };
            draw_hud(
                &mut canvas,
                &textures,
                &inv,
                &ui,
                settings.view != menu::View::Front,
            );
            if settings.show_fps && !fps_text.is_empty() {
                let s = if h >= 500 { 2 } else { 1 };
                let tw = text_width(&fps_text, s);
                canvas.shade(2 * s, 2 * s, tw + 6 * s, 11 * s, 110);
                canvas.text(5 * s, 4 * s, s, 0xF0E0A0, &fps_text);
            }
            if menu.open {
                menu.draw(&mut canvas, &settings, online.is_some(), &textures);
            }
        }
        if let Some(o) = &online {
            // Name tags over other players (within 48 blocks, in front of the camera).
            let tags: Vec<(f32, f32, String)> = o
                .name_tags()
                .into_iter()
                .filter(|(p, _)| (*p - view.pos).length() < 48.0)
                .filter_map(|(p, n)| {
                    renderer
                        .project_point(&view, p)
                        .map(|(x, y)| (x, y, n.to_uppercase()))
                })
                .collect();
            let (w, h) = (renderer.width, renderer.height);
            let mut canvas = Canvas {
                px: &mut renderer.color,
                w,
                h,
            };
            for (x, y, name) in tags {
                let tw = text_width(&name, 1);
                canvas.shade(x as i32 - tw / 2 - 2, y as i32 - 2, tw + 5, 11, 120);
                canvas.text(x as i32 - tw / 2, y as i32, 1, 0xFFFFFF, &name);
            }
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
            fps_text = format!("{:.0} FPS", s.avg_fps);
            let rs = renderer.stats;
            let ram =
                kbx_platform::process_memory().map_or(0.0, |m| m.working_set as f64 / 1048576.0);
            window.set_title(&format!(
                "Kebitx Craft | {:.0} FPS | 1% low {:.0} | {:.2} ms | {} tris | chunks {} | RAM {:.0} MB | {:.1} {:.1} {:.1} | {} | {}{}{}{}",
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
                online.as_ref().map_or(String::new(), |o| format!(" | ONLINE: {} players", o.players_online())),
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
                phase[7] += renderer.stats.items_visible as f64;
                phase[8] += renderer.stats.items_hidden as f64;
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

    with_mods!(h => game_mods.shutdown(&mut h));
    save_everything(
        &mut world,
        &player,
        &cam,
        &inv,
        time_of_day,
        &weather,
        &game_mods,
    );
    if let Some(o) = &mut online {
        o.disconnect();
    }
}

/// Showcase scenes for screenshots / visual checks.
fn setup_demo(
    demo: &str,
    world: &mut World,
    cam: &Camera,
    inv: &mut Inventory,
    entities: &mut Entities,
    ui: &mut Ui,
) {
    use kbx_voxel::block::*;
    for (b, n) in [
        (LOG, 12),
        (SAND, 9),
        (DIRT, 30),
        (COBBLE, 20),
        (GLASS, 2),
        (PLANKS, 7),
    ] {
        inv.add(b, n);
    }
    if demo == "ui" {
        ui.open = true;
        ui.recipe = 4;
        return;
    }
    if demo == "chat" {
        ui.log("Beto joined the game", netplay::CHAT_EVENT);
        ui.log("<Beto> ¡Hola! ¿Dónde está la base?", netplay::CHAT_TEXT);
        ui.log("<Ana> Al norte, junto al lago. Traje 64 de ladrillo y 12 lámparas para el muelle; síganme", netplay::CHAT_TEXT);
        ui.log("[server] Guardado automático en 10 s", netplay::CHAT_SERVER);
        ui.log("<Carla> 100% de acuerdo :)", netplay::CHAT_TEXT);
        ui.typing = Some("voy en camino, mañana seguimos con la torre".into());
        return;
    }
    if demo != "world" {
        return;
    }
    // A stone pillar topped with a water source where the camera looks, and
    // a few dropped items next to it.
    let f = Vec3::new(cam.yaw.sin(), 0.0, cam.yaw.cos());
    let Some(hit) = world.raycast(cam.pos, cam.forward(), 80.0) else {
        return;
    };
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

fn print_bench(cfg: &Config, n: usize, bench_stats: &FrameStats, phase: &[f64; 9], world: &World) {
    let s = bench_stats.summary();
    println!(
        "BENCH {} frames @ {}x{} dist {}: avg {:.1} FPS ({:.2} ms) | 1% low {:.1} | 0.1% low {:.1} | worst {:.2} ms",
        n,
        cfg.width,
        cfg.height,
        cfg.distance,
        s.avg_fps,
        s.avg_ms,
        s.low1_fps,
        s.low01_fps,
        s.worst_ms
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
    println!(
        "  render split: geometry {:.2} ms | raster {:.2} ms | {:.0} sections, {:.0} hidden",
        phase[5] / n as f64,
        phase[6] / n as f64,
        phase[7] / n as f64,
        phase[8] / n as f64
    );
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

/// Section `sy` of a column, as the renderer takes it.
fn draw_item(cx: i32, cz: i32, sy: usize, col: &kbx_voxel::Column) -> DrawItem<'_> {
    let min = Vec3::new(
        (cx * CHUNK_W as i32) as f32,
        (sy * 16) as f32,
        (cz * CHUNK_W as i32) as f32,
    );
    DrawItem {
        quads: &col.sections[sy],
        origin: min,
        scale: (1u32 << col.mesh_lod) as f32,
        min,
        max: min + Vec3::new(16.0, 16.0, 16.0),
    }
}

/// Applies the player settings to the world, the renderer and the sound.
fn apply_settings(
    st: &menu::Settings,
    lod: Option<i32>,
    seed: u32,
    world: &mut World,
    r: &mut Renderer,
    sfx: &sound::Sfx,
) {
    // Full detail for the nearest half of the view distance.
    world.lod_start = match lod.unwrap_or((st.distance / 2).max(5)) {
        0 => 10_000,
        n => n,
    };
    if st.clouds != r.clouds.is_some() {
        r.clouds = st.clouds.then(|| daycycle::cloud_layer(seed));
    }
    r.grading = st.grading;
    r.set_vivid(st.vivid);
    sfx.set_volume(st.volume as f32 / 10.0);
}

/// Chat log (recent lines, or the whole tail while typing) and the input
/// line, bottom left, above `bottom`.
fn draw_chat(c: &mut Canvas, ui: &Ui, s: i32, bottom: i32) {
    let typing = ui.typing.is_some();
    let line_h = 9 * s;
    let max_w = (c.w as i32 * 3 / 5).max(200);
    let per_line = ((max_w - 8) / (hud::GLYPH_ADVANCE as i32 * s)).max(8) as usize;
    let mut y = bottom;
    if let Some(input) = &ui.typing {
        // Show the end of the input if it is longer than the box.
        let cursor = if (ui.blink * 2.0) as i32 % 2 == 0 {
            "_"
        } else {
            " "
        };
        let full = format!("> {input}{cursor}");
        let n = full.chars().count();
        let shown: String = full.chars().skip(n.saturating_sub(per_line)).collect();
        y -= line_h + 4;
        c.shade(4, y - 2, max_w, line_h + 3, 170);
        c.text(8, y, s, 0xFFFFFF, &shown);
        y -= 4;
    }
    // Newest last; wrap long lines, then draw upwards.
    let mut rows: Vec<(String, u32)> = Vec::new();
    for l in ui.chat.iter().rev().take(10) {
        if !typing && l.age > CHAT_SHOW {
            break;
        }
        let mut parts = wrap_words(&l.text, per_line);
        while let Some(part) = parts.pop() {
            rows.push((part, l.color));
        }
    }
    for (text, color) in rows.iter().take(if typing { 14 } else { 8 }) {
        y -= line_h;
        c.shade(4, y - 1, max_w, line_h, 110);
        c.text(8, y, s, *color, text);
    }
}

/// Splits text into lines of at most `width` characters, breaking at
/// spaces where possible (a word longer than a line is cut).
fn wrap_words(text: &str, width: usize) -> Vec<String> {
    let mut lines = Vec::new();
    let mut cur = String::new();
    for word in text.split(' ') {
        let mut word: Vec<char> = word.chars().collect();
        let len = cur.chars().count();
        if len > 0 && len + 1 + word.len() <= width {
            cur.push(' ');
        } else if len > 0 {
            lines.push(std::mem::take(&mut cur));
        }
        while word.len() > width {
            let rest = word.split_off(width);
            lines.push(word.into_iter().collect());
            word = rest;
        }
        cur.extend(word);
    }
    lines.push(cur);
    lines
}

/// Crosshair, hotbar, messages and the inventory / crafting screen.
fn draw_hud(c: &mut Canvas, textures: &Textures, inv: &Inventory, ui: &Ui, aim: bool) {
    let (w, h) = (c.w as i32, c.h as i32);
    let s = if h >= 500 { 2 } else { 1 }; // UI scale

    // Crosshair (inverted colours); none when the camera looks back.
    let (cx, cy) = (w / 2, h / 2);
    for d in (-5..=5).filter(|_| aim) {
        for (x, y) in [(cx + d, cy), (cx, cy + d)] {
            let i = (y * w + x) as usize;
            c.px[i] = !c.px[i] & 0x00FF_FFFF;
        }
    }

    // Hotbar.
    let cell = 16 * s + 6;
    let x0 = (w - cell * HOTBAR_SLOTS as i32) / 2;
    let y0 = h - cell - 4;
    c.shade(
        x0 - 2,
        y0 - 2,
        cell * HOTBAR_SLOTS as i32 + 4,
        cell + 4,
        150,
    );
    for i in 0..HOTBAR_SLOTS {
        let bx = x0 + i as i32 * cell;
        let selected = i == inv.selected;
        c.frame(
            bx,
            y0,
            cell,
            cell,
            if selected { 3 } else { 1 },
            if selected { 0xFFFFFF } else { 0x505050 },
        );
        let (block, count) = if inv.creative {
            (HOTBAR[i], 0)
        } else {
            (inv.slots[i].block, inv.slots[i].count)
        };
        if inv.creative || count > 0 {
            c.icon(bx + 3, y0 + 3, 16 * s, textures, block);
        }
        if count > 1 {
            let t = count.to_string();
            c.text(
                bx + cell - 2 - text_width(&t, 1),
                y0 + cell - 9,
                1,
                0xFFFFFF,
                &t,
            );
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

    draw_chat(c, ui, s, y0 - 18);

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
        let (bx, by) = (
            gx + col * cell,
            gy + row * cell + if row == 3 { 4 } else { 0 },
        );
        c.frame(
            bx,
            by,
            cell,
            cell,
            1,
            if i == inv.selected {
                0xFFFFFF
            } else {
                0x606060
            },
        );
        let st = inv.slots[i];
        if st.count > 0 {
            c.icon(bx + 3, by + 3, 16 * s, textures, st.block);
            if st.count > 1 {
                let t = st.count.to_string();
                c.text(
                    bx + cell - 2 - text_width(&t, 1),
                    by + cell - 9,
                    1,
                    0xFFFFFF,
                    &t,
                );
            }
        }
    }

    let rx = gx + 9 * cell + 16;
    if rx + 120 > px + pw {
        return; // too narrow for the recipe list
    }
    c.text(rx, py + 10, s, 0xFFFFFF, "CRAFTING");
    let line = 16 * s + 8;
    // As many as fit, with the chosen one always in sight.
    let rows = ((py + ph - 9 * s - 6 - gy) / line).max(1) as usize;
    let first = (ui.recipe + 1).saturating_sub(rows);
    for (i, r) in ui.recipes.iter().enumerate().skip(first).take(rows) {
        let y = gy + (i - first) as i32 * line;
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

#[cfg(test)]
mod tests {
    use super::wrap_words;

    #[test]
    fn chat_wraps_at_spaces() {
        assert_eq!(wrap_words("hola a todos", 20), ["hola a todos"]);
        assert_eq!(
            wrap_words("traje 64 de ladrillo", 10),
            ["traje 64", "de", "ladrillo"]
        );
        assert_eq!(wrap_words("abcdefghij", 4), ["abcd", "efgh", "ij"]);
        assert_eq!(wrap_words("", 4), [""]);
        for line in wrap_words("una frase bastante larga con palabras cortas y largas", 9) {
            assert!(line.chars().count() <= 9, "{line:?}");
        }
    }
}

/// The camera that draws the frame: the eyes, or a point behind or in front
/// of them that stops short of what is solid.
fn outside_view(cam: &Camera, view: menu::View, world: &World) -> Camera {
    let dir = cam.forward();
    let clear = |towards: Vec3, most: f32| {
        let mut d = 0.0;
        while d < most {
            let p = cam.pos + towards * (d + 0.35);
            if block::is_solid(world.get_block(
                p.x.floor() as i32,
                p.y.floor() as i32,
                p.z.floor() as i32,
            )) {
                break;
            }
            d += 0.1;
        }
        d
    };
    match view {
        menu::View::First => *cam,
        menu::View::Behind => Camera {
            pos: cam.pos - dir * clear(-dir, 4.0),
            ..*cam
        },
        menu::View::Front => Camera {
            pos: cam.pos + dir * clear(dir, 3.2),
            yaw: cam.yaw + std::f32::consts::PI,
            pitch: -cam.pitch,
            ..*cam
        },
    }
}
