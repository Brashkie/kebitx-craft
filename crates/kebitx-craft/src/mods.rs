//! Native mods: shared libraries in `mods/` that talk to the game through
//! the C interface of `modding/kebitx_mod.h` (the structs here mirror it).
//! Local worlds only.

use std::ffi::{CStr, CString, c_char, c_void};
use std::path::Path;

use kbx_audio::Sound;
use kbx_life::fauna::{Herd, Kind};
use kbx_math::Vec3;
use kbx_platform::Library;
use kbx_voxel::World;
use kbx_voxel::custom::Palette;
use kbx_voxel::block::{Block, CACTUS, GRASS};

use crate::addon::{self, Addon};
use crate::inventory::{Inventory, Recipe};

pub const API_VERSION: u32 = 1;

/// The sounds of the mod API, by number.
pub const SOUNDS: [Sound; 8] = [Sound::Pickup, Sound::Click, Sound::Splash, Sound::Chat, Sound::Critter, Sound::Yip, Sound::Horn, Sound::Chime];

/// What a callback can see and change, borrowed from the game for one call.
pub struct Host<'a> {
    pub world: &'a mut World,
    pub inv: &'a mut Inventory,
    pub herd: &'a mut Herd,
    pub time: &'a mut f32,
    pub pos: Vec3,
    pub eye: Vec3,
    pub dir: Vec3,
    /// Chat lines the mods wrote, and sounds they asked for.
    pub lines: Vec<String>,
    pub sounds: Vec<Sound>,
}

impl<'a> Host<'a> {
    /// The world as seen from a player at `pos` looking along `dir`.
    #[allow(clippy::too_many_arguments)]
    pub fn new(world: &'a mut World, inv: &'a mut Inventory, herd: &'a mut Herd, time: &'a mut f32, pos: Vec3, eye: Vec3, dir: Vec3) -> Host<'a> {
        Host { world, inv, herd, time, pos, eye, dir, lines: Vec::new(), sounds: Vec::new() }
    }
}

type Ctx = *mut c_void;

#[repr(C)]
pub struct Api {
    pub version: u32,
    pub size: u32,
    pub ctx: Ctx,
    pub log: unsafe extern "C" fn(Ctx, *const c_char),
    pub get_block: unsafe extern "C" fn(Ctx, i32, i32, i32) -> i32,
    pub set_block: unsafe extern "C" fn(Ctx, i32, i32, i32, i32) -> i32,
    pub surface_y: unsafe extern "C" fn(Ctx, i32, i32) -> i32,
    pub player_pos: unsafe extern "C" fn(Ctx, *mut f32),
    pub player_dir: unsafe extern "C" fn(Ctx, *mut f32),
    pub player_target: unsafe extern "C" fn(Ctx, *mut i32) -> i32,
    pub give: unsafe extern "C" fn(Ctx, i32, i32) -> i32,
    pub get_time: unsafe extern "C" fn(Ctx) -> f32,
    pub set_time: unsafe extern "C" fn(Ctx, f32),
    pub spawn_mossling: unsafe extern "C" fn(Ctx, i32, i32) -> i32,
    pub play_sound: unsafe extern "C" fn(Ctx, i32),
    pub spawn_creature: unsafe extern "C" fn(Ctx, i32, i32, i32) -> i32,
}

#[repr(C)]
struct ModInfo {
    api_version: u32,
    name: *const c_char,
    init: Option<unsafe extern "C" fn(*const Api)>,
    shutdown: Option<unsafe extern "C" fn(*const Api)>,
    tick: Option<unsafe extern "C" fn(*const Api, f32)>,
    command: Option<unsafe extern "C" fn(*const Api, *const c_char) -> i32>,
    block_broken: Option<unsafe extern "C" fn(*const Api, i32, i32, i32, i32)>,
    block_placed: Option<unsafe extern "C" fn(*const Api, i32, i32, i32, i32)>,
}

// The functions mods call. SAFETY (all of them): `ctx` is the `Host` that
// `with_api` put there, alive and exclusively ours during the callback;
// pointers from the mod are trusted to be what the header documents.
// None may panic on bad arguments: that would abort the game.

unsafe fn host<'a>(ctx: Ctx) -> &'a mut Host<'a> {
    unsafe { &mut *(ctx as *mut Host<'a>) }
}

/// Blocks a mod may place or give: the 16 ids of the header, and those of
/// the add-ons.
fn valid_block(b: i32) -> Option<Block> {
    let b = u8::try_from(b).ok()?;
    (b <= CACTUS || kbx_voxel::custom::get(b).is_some()).then_some(b)
}

unsafe extern "C" fn log(ctx: Ctx, text: *const c_char) {
    if text.is_null() {
        return;
    }
    let text = unsafe { CStr::from_ptr(text) }.to_string_lossy();
    if let Some(line) = kbx_net::protocol::clean_chat(&text) {
        unsafe { host(ctx) }.lines.push(line);
    }
}

unsafe extern "C" fn get_block(ctx: Ctx, x: i32, y: i32, z: i32) -> i32 {
    let w = &unsafe { host(ctx) }.world;
    if w.is_loaded(x, z) { w.get_block(x, y, z) as i32 } else { -1 }
}

unsafe extern "C" fn set_block(ctx: Ctx, x: i32, y: i32, z: i32, block: i32) -> i32 {
    match valid_block(block) {
        // Layer 0 stays bedrock: nothing may fall out of the world.
        Some(b) if y >= 1 => unsafe { host(ctx) }.world.set_block(x, y, z, b) as i32,
        _ => 0,
    }
}

unsafe extern "C" fn surface_y(ctx: Ctx, x: i32, z: i32) -> i32 {
    unsafe { host(ctx) }.world.surface_y(x, z).unwrap_or(-1)
}

unsafe fn write3<T: Copy>(out: *mut T, v: [T; 3]) {
    if !out.is_null() {
        unsafe { std::ptr::copy_nonoverlapping(v.as_ptr(), out, 3) };
    }
}

unsafe extern "C" fn player_pos(ctx: Ctx, out: *mut f32) {
    let p = unsafe { host(ctx) }.pos;
    unsafe { write3(out, [p.x, p.y, p.z]) };
}

unsafe extern "C" fn player_dir(ctx: Ctx, out: *mut f32) {
    let d = unsafe { host(ctx) }.dir;
    unsafe { write3(out, [d.x, d.y, d.z]) };
}

unsafe extern "C" fn player_target(ctx: Ctx, out: *mut i32) -> i32 {
    let h = unsafe { host(ctx) };
    match h.world.raycast(h.eye, h.dir, 64.0) {
        Some(hit) => {
            unsafe { write3(out, hit.block) };
            1
        }
        None => 0,
    }
}

unsafe extern "C" fn give(ctx: Ctx, block: i32, count: i32) -> i32 {
    let n = count.clamp(0, 9999) as u16;
    match valid_block(block) {
        Some(b) if b != 0 => n as i32 - unsafe { host(ctx) }.inv.add(b, n) as i32,
        _ => 0,
    }
}

unsafe extern "C" fn get_time(ctx: Ctx) -> f32 {
    *unsafe { host(ctx) }.time
}

unsafe extern "C" fn set_time(ctx: Ctx, time: f32) {
    if time.is_finite() {
        *unsafe { host(ctx) }.time = time.rem_euclid(1.0);
    }
}

unsafe extern "C" fn spawn_mossling(ctx: Ctx, x: i32, z: i32) -> i32 {
    let h = unsafe { host(ctx) };
    let grass = h.world.surface_y(x, z).is_some_and(|y| h.world.get_block(x, y, z) == GRASS);
    if grass { unsafe { spawn_creature(ctx, Kind::MOSSLING.0 as i32, x, z) } } else { 0 }
}

unsafe extern "C" fn spawn_creature(ctx: Ctx, kind: i32, x: i32, z: i32) -> i32 {
    let h = unsafe { host(ctx) };
    let Some(kind) = u8::try_from(kind).ok().and_then(Kind::from_u8) else { return 0 };
    (h.herd.mobs.len() < 200 && h.herd.place(kind, h.world, x, z).is_some()) as i32
}

unsafe extern "C" fn play_sound(ctx: Ctx, sound: i32) {
    let Some(&s) = usize::try_from(sound).ok().and_then(|i| SOUNDS.get(i)) else { return };
    unsafe { host(ctx) }.sounds.push(s);
}

/// Runs `f` with an `Api` bound to `h`.
pub fn with_api<R>(h: &mut Host, f: impl FnOnce(*const Api) -> R) -> R {
    let api = Api {
        version: API_VERSION,
        size: size_of::<Api>() as u32,
        ctx: h as *mut Host as Ctx,
        log,
        get_block,
        set_block,
        surface_y,
        player_pos,
        player_dir,
        player_target,
        give,
        get_time,
        set_time,
        spawn_mossling,
        play_sound,
        spawn_creature,
    };
    f(&api)
}

struct Mod {
    name: String,
    info: &'static ModInfo,
    /// Keeps the code mapped for as long as `info` is used.
    _lib: Library,
}

#[derive(Default)]
pub struct Mods {
    list: Vec<Mod>,
    addons: Vec<Addon>,
}

impl Mods {
    /// Loads every library of `dir` and compiles every add-on of `addons`,
    /// in name order. A broken one is reported and skipped.
    pub fn load(dir: &Path, addons: &Path, palette: &mut Palette, h: &mut Host) -> Mods {
        let mut files: Vec<_> = std::fs::read_dir(dir)
            .map(|d| d.flatten().map(|e| e.path()).collect())
            .unwrap_or_default();
        files.retain(|p| p.extension().is_some_and(|e| e == std::env::consts::DLL_EXTENSION));
        files.sort();
        let mut mods = Mods::default();
        for p in files {
            match open(&p) {
                Ok(m) => {
                    println!("mod loaded: {} ({})", m.name, p.display());
                    if let Some(f) = m.info.init {
                        // SAFETY: the mod declared API version 1, whose
                        // signatures these are (as for every call below).
                        with_api(h, |a| unsafe { f(a) });
                    }
                    mods.list.push(m);
                }
                Err(e) => eprintln!("mod {} not loaded: {e}", p.display()),
            }
        }
        mods.addons = addon::load(addons, palette, &mut h.lines);
        for a in &mut mods.addons {
            a.start(h);
        }
        mods
    }

    /// Native mods first, then add-ons.
    pub fn names(&self) -> Vec<&str> {
        self.list.iter().map(|m| m.name.as_str()).chain(self.addons.iter().map(|a| a.name.as_str())).collect()
    }

    /// The recipes the add-ons bring.
    pub fn take_recipes(&mut self) -> Vec<Recipe> {
        self.addons.iter_mut().flat_map(|a| std::mem::take(&mut a.recipes)).collect()
    }

    pub fn tick(&mut self, h: &mut Host, dt: f32) {
        for f in self.list.iter().filter_map(|m| m.info.tick) {
            with_api(h, |a| unsafe { f(a, dt) });
        }
        for a in &mut self.addons {
            a.tick(h, dt);
        }
    }

    /// Offers a `/command` to the mods in order; true if one took it.
    pub fn command(&mut self, h: &mut Host, line: &str) -> bool {
        let Ok(text) = CString::new(line) else { return false };
        self.list.iter().filter_map(|m| m.info.command).any(|f| with_api(h, |a| unsafe { f(a, text.as_ptr()) }) != 0)
            || self.addons.iter_mut().any(|a| a.command(h, line))
    }

    pub fn block_broken(&mut self, h: &mut Host, [x, y, z]: [i32; 3], b: Block) {
        for f in self.list.iter().filter_map(|m| m.info.block_broken) {
            with_api(h, |a| unsafe { f(a, x, y, z, b as i32) });
        }
        for a in &mut self.addons {
            a.block_broken(h, [x, y, z], b);
        }
    }

    pub fn block_placed(&mut self, h: &mut Host, [x, y, z]: [i32; 3], b: Block) {
        for f in self.list.iter().filter_map(|m| m.info.block_placed) {
            with_api(h, |a| unsafe { f(a, x, y, z, b as i32) });
        }
        for a in &mut self.addons {
            a.block_placed(h, [x, y, z], b);
        }
    }

    pub fn shutdown(&mut self, h: &mut Host) {
        for m in self.list.drain(..) {
            if let Some(f) = m.info.shutdown {
                with_api(h, |a| unsafe { f(a) });
            }
        }
    }
}

fn open(path: &Path) -> Result<Mod, String> {
    let lib = Library::open(path)?;
    let entry = lib.symbol("kbx_mod").ok_or("it does not export kbx_mod")?;
    // SAFETY: the symbol is documented as `const KbxMod *kbx_mod(void)`.
    // The version is read first: later fields only exist if it matches.
    unsafe {
        let entry: unsafe extern "C" fn() -> *const ModInfo = std::mem::transmute(entry);
        let info = entry();
        if info.is_null() {
            return Err("kbx_mod returned null".into());
        }
        let version = (*info).api_version;
        if version != API_VERSION {
            return Err(format!("it needs mod API {version}, this game has {API_VERSION}"));
        }
        let info = &*info;
        let name = if info.name.is_null() { "unnamed".into() } else { CStr::from_ptr(info.name).to_string_lossy().into_owned() };
        Ok(Mod { name, info, _lib: lib })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use kbx_voxel::block::{AIR, GLASS, LAMP};
    use std::path::PathBuf;
    use std::process::Command;

    fn run(c: &mut Command) {
        let o = c.output().unwrap_or_else(|e| panic!("{c:?}: {e}"));
        assert!(o.status.success(), "{c:?}\n{}", String::from_utf8_lossy(&o.stderr));
    }

    /// Compiles the four example mods (C, Zig, Rust, assembly) with the
    /// commands of modding/README.md, loads them, and uses each one.
    #[test]
    fn example_mods_in_four_languages() {
        let modding = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../modding");
        let dir = std::env::temp_dir().join(format!("kbx-mods-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let ext = std::env::consts::DLL_EXTENSION;
        let src = |f: &str| modding.join("examples").join(f);
        let out = |f: &str| dir.join(format!("{f}.{ext}"));
        let zig = || {
            let mut c = Command::new("zig");
            c.current_dir(&dir);
            c
        };
        let pic: &[&str] = if cfg!(windows) { &[] } else { &["-fPIC"] };
        run(zig().args(["cc", "-shared", "-O2"]).args(pic).arg("-o").arg(out("builder")).arg(src("builder.c")));
        run(zig().args(["cc", "-shared"]).args(pic).arg("-o").arg(out("lucky_miner")).arg(src("lucky_miner.S")));
        let emit = format!("-femit-bin={}", out("town_crier").display());
        run(zig().args(["build-lib", "-dynamic", "-lc", "-O", "ReleaseSafe"]).arg("-I").arg(&modding).arg(emit).arg(src("town_crier.zig")));
        let mut rustc = Command::new("rustc");
        run(rustc.args(["--edition", "2024", "-O", "--crate-type", "cdylib", "-o"]).arg(out("shepherd")).arg(src("shepherd.rs")));
        std::fs::write(out("broken"), b"not a library").unwrap();

        let mut world = World::new(1337, 2, None);
        world.headless = true;
        while world.stream(0, 0, 4).pending > 0 {
            std::thread::sleep(std::time::Duration::from_millis(2));
        }
        let (mut inv, mut herd, mut time) = (Inventory::default(), Herd::new(1), 0.49f32);
        let ground = world.surface_y(8, 8).unwrap();
        let pos = Vec3::new(8.5, ground as f32 + 1.0, 8.5);
        let mut h = Host::new(&mut world, &mut inv, &mut herd, &mut time, pos, pos + Vec3::new(0.0, 1.6, 0.0), Vec3::new(0.0, -1.0, 0.0));
        let mut mods = Mods::load(&dir, &dir.join("none"), &mut Palette::default(), &mut h);
        assert_eq!(mods.names(), ["builder (C)", "lucky miner (ASM)", "shepherd (Rust)", "town crier (Zig)"]);

        // C: a hollow glass ball on the block under the player.
        assert!(mods.command(&mut h, "/sphere 4"));
        assert_eq!(h.world.get_block(8, ground + 1, 8), GLASS, "bottom of the ball");
        assert_eq!(h.world.get_block(8, ground + 5, 8), AIR, "it is hollow");
        assert!(h.lines.pop().unwrap().starts_with("sphere: "));
        assert!(!mods.command(&mut h, "/nobody-knows"));

        // Rust: creatures around the player.
        assert!(mods.command(&mut h, "/herd 5"));
        assert_eq!(h.herd.mobs.len(), 5);
        assert_eq!(h.lines.pop().unwrap(), "5 mosslings heard you");

        // Assembly: a lamp for every tenth broken block.
        for k in 1..=25 {
            mods.block_broken(&mut h, [k, 60, 0], 1);
            assert_eq!(h.inv.count(LAMP), k as u32 / 10);
        }

        // Zig: the sunset is announced once.
        mods.tick(&mut h, 0.1);
        *h.time = 0.51;
        mods.tick(&mut h, 0.1);
        mods.tick(&mut h, 0.1);
        assert_eq!(h.lines, ["The sun sets."]);

        // The game refuses nonsense instead of crashing.
        let ctx = &mut h as *mut Host as Ctx;
        unsafe {
            assert_eq!(set_block(ctx, 8, 0, 8, 1), 0, "bedrock layer");
            assert_eq!(set_block(ctx, 8, 60, 8, 99), 0);
            assert_eq!(set_block(ctx, 8, 500, 8, 1), 0);
            assert_eq!(get_block(ctx, 1_000_000, 60, 0), -1);
            assert_eq!(give(ctx, -1, 5), 0);
            assert_eq!(spawn_creature(ctx, 200, 8, 8), 0, "no such kind");
            assert_eq!(spawn_creature(ctx, -1, 8, 8), 0);
            assert_eq!(spawn_creature(ctx, 2, 4, 12), 1);
            assert_eq!(give(ctx, 1, -5), 0);
            set_time(ctx, f32::NAN);
            log(ctx, std::ptr::null());
        }
        assert_eq!(*h.time, 0.51);
        mods.shutdown(&mut h);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
