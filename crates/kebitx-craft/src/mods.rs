//! Native mods: shared libraries in `mods/` that talk to the game through
//! the C interface of `modding/kebitx_mod.h` (the structs here mirror it),
//! each in a process of its own (`modhost`). Local worlds only.

use std::ffi::{CStr, c_char, c_void};
use std::io::{BufReader, ErrorKind, Read};
use std::path::Path;
use std::process::{Child, ChildStdin, ChildStdout, Command, Stdio};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use kbx_audio::Sound;
use kbx_life::fauna::{Herd, Kind};
use kbx_life::weather::Weather;
use kbx_math::Vec3;
use kbx_platform::sandbox::Leash;
use kbx_voxel::World;
use kbx_voxel::block::{Block, GRASS, is_own};
use kbx_voxel::custom::Palette;

use crate::addon::{self, Addon};
use crate::inventory::{Inventory, Recipe};
use crate::modhost::{self, Reader, ask, change, put, put_bytes, receive, send, tag};

pub const API_VERSION: u32 = 1;

/// How this program is started to be the process of a mod.
#[cfg(not(test))]
const HOST_ARGS: [&str; 1] = ["--mod-host"];
#[cfg(test)]
const HOST_ARGS: [&str; 4] = [
    "mods::tests::process_of_a_mod",
    "--exact",
    "--ignored",
    "--nocapture",
];

/// The sounds of the mod API, by number.
pub const SOUNDS: [Sound; 11] = [
    Sound::Pickup,
    Sound::Click,
    Sound::Splash,
    Sound::Chat,
    Sound::Critter,
    Sound::Yip,
    Sound::Horn,
    Sound::Chime,
    Sound::Chirp,
    Sound::Bark,
    Sound::Hoot,
];

/// What a callback can see and change, borrowed from the game for one call.
pub struct Host<'a> {
    pub world: &'a mut World,
    pub inv: &'a mut Inventory,
    pub herd: &'a mut Herd,
    pub time: &'a mut f32,
    pub weather: &'a mut Weather,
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
    pub fn new(
        world: &'a mut World,
        inv: &'a mut Inventory,
        herd: &'a mut Herd,
        time: &'a mut f32,
        weather: &'a mut Weather,
        pos: Vec3,
        eye: Vec3,
        dir: Vec3,
    ) -> Host<'a> {
        Host {
            world,
            inv,
            herd,
            time,
            weather,
            pos,
            eye,
            dir,
            lines: Vec::new(),
            sounds: Vec::new(),
        }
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
    pub biome: unsafe extern "C" fn(Ctx, i32, i32) -> i32,
    pub get_rain: unsafe extern "C" fn(Ctx) -> i32,
    pub set_rain: unsafe extern "C" fn(Ctx, i32),
}

#[repr(C)]
pub struct ModInfo {
    pub api_version: u32,
    pub name: *const c_char,
    pub init: Option<unsafe extern "C" fn(*const Api)>,
    pub shutdown: Option<unsafe extern "C" fn(*const Api)>,
    pub tick: Option<unsafe extern "C" fn(*const Api, f32)>,
    pub command: Option<unsafe extern "C" fn(*const Api, *const c_char) -> i32>,
    pub block_broken: Option<unsafe extern "C" fn(*const Api, i32, i32, i32, i32)>,
    pub block_placed: Option<unsafe extern "C" fn(*const Api, i32, i32, i32, i32)>,
}

impl ModInfo {
    /// Which callbacks it has: one bit each, by `Call::number`.
    pub fn calls(&self) -> u8 {
        let has = [
            self.init.is_some(),
            self.shutdown.is_some(),
            self.tick.is_some(),
            self.command.is_some(),
            self.block_broken.is_some(),
            self.block_placed.is_some(),
        ];
        has.iter().enumerate().map(|(i, &h)| (h as u8) << i).sum()
    }
}

/// What the game tells a mod.
#[derive(Clone, Debug, PartialEq)]
pub enum Call {
    Init,
    Shutdown,
    Tick(f32),
    Command(String),
    Broken([i32; 3], Block),
    Placed([i32; 3], Block),
}

impl Call {
    fn number(&self) -> u8 {
        match self {
            Call::Init => 0,
            Call::Shutdown => 1,
            Call::Tick(_) => 2,
            Call::Command(_) => 3,
            Call::Broken(..) => 4,
            Call::Placed(..) => 5,
        }
    }

    fn write(&self, out: &mut Vec<u8>) {
        out.push(self.number());
        match self {
            Call::Init | Call::Shutdown => {}
            Call::Tick(dt) => put(out, &[dt.to_bits() as i32]),
            Call::Command(line) => put_bytes(out, line.as_bytes()),
            Call::Broken([x, y, z], b) | Call::Placed([x, y, z], b) => {
                put(out, &[*x, *y, *z, *b as i32])
            }
        }
    }

    pub fn read(r: &mut Reader) -> Option<Call> {
        let n = r.u8()?;
        let mut cell = || Some(([r.i32()?, r.i32()?, r.i32()?], r.i32()? as Block));
        Some(match n {
            0 => Call::Init,
            1 => Call::Shutdown,
            4 => cell().map(|(p, b)| Call::Broken(p, b))?,
            5 => cell().map(|(p, b)| Call::Placed(p, b))?,
            2 => Call::Tick(r.f32()?),
            3 => Call::Command(String::from_utf8_lossy(r.bytes()?).into_owned()),
            _ => return None,
        })
    }
}

/// What a mod's process knows of the player without asking.
#[derive(Clone, Copy, Debug, Default)]
pub struct View {
    pub pos: Vec3,
    pub dir: Vec3,
    pub time: f32,
    pub rain: bool,
}

impl View {
    fn write(&self, out: &mut Vec<u8>) {
        let (p, d) = (self.pos, self.dir);
        put(
            out,
            &[p.x, p.y, p.z, d.x, d.y, d.z, self.time].map(|v| v.to_bits() as i32),
        );
        out.push(self.rain as u8);
    }

    pub fn read(r: &mut Reader) -> Option<View> {
        let mut v = || Some(Vec3::new(r.f32()?, r.f32()?, r.f32()?));
        Some(View {
            pos: v()?,
            dir: v()?,
            time: r.f32()?,
            rain: r.u8()? != 0,
        })
    }
}

impl Host<'_> {
    // What mods and add-ons can do. None of it may panic on bad arguments.

    fn log(&mut self, text: &str) {
        self.lines.extend(kbx_net::protocol::clean_chat(text));
    }

    fn get_block(&self, x: i32, y: i32, z: i32) -> i32 {
        if self.world.is_loaded(x, z) {
            self.world.get_block(x, y, z) as i32
        } else {
            -1
        }
    }

    fn set_block(&mut self, x: i32, y: i32, z: i32, block: i32) -> i32 {
        match valid_block(block) {
            // Layer 0 stays bedrock: nothing may fall out of the world.
            Some(b) if y >= 1 => self.world.set_block(x, y, z, b) as i32,
            _ => 0,
        }
    }

    fn target(&self) -> Option<[i32; 3]> {
        self.world
            .raycast(self.eye, self.dir, 64.0)
            .map(|hit| hit.block)
    }

    fn give(&mut self, block: i32, count: i32) -> i32 {
        let n = count.clamp(0, 9999) as u16;
        match valid_block(block) {
            Some(b) if b != 0 => n as i32 - self.inv.add(b, n) as i32,
            _ => 0,
        }
    }

    fn set_time(&mut self, time: f32) {
        if time.is_finite() {
            *self.time = time.rem_euclid(1.0);
        }
    }

    fn spawn(&mut self, kind: i32, x: i32, z: i32) -> i32 {
        let Some(kind) = u8::try_from(kind).ok().and_then(Kind::from_u8) else {
            return 0;
        };
        (self.herd.mobs.len() < 200 && self.herd.place(kind, self.world, x, z).is_some()) as i32
    }

    fn spawn_mossling(&mut self, x: i32, z: i32) -> i32 {
        let grass = self
            .world
            .surface_y(x, z)
            .is_some_and(|y| self.world.get_block(x, y, z) == GRASS);
        if grass {
            self.spawn(Kind::MOSSLING.0 as i32, x, z)
        } else {
            0
        }
    }

    fn biome(&self, x: i32, z: i32) -> i32 {
        self.world.generator.biome(x, z) as i32
    }

    fn rain(&self) -> bool {
        self.weather.raining()
    }

    fn set_rain(&mut self, rain: bool) {
        if rain != self.rain() {
            self.weather.set(rain);
        }
    }

    fn play_sound(&mut self, sound: i32) {
        self.sounds
            .extend(usize::try_from(sound).ok().and_then(|i| SOUNDS.get(i)));
    }
}

/// Blocks a mod may place or give: those of the header, and those of the
/// add-ons.
fn valid_block(b: i32) -> Option<Block> {
    let b = u8::try_from(b).ok()?;
    (is_own(b) && b < 16 || kbx_voxel::custom::is_item(b)).then_some(b)
}

/// The table of functions for code in this process: add-ons. SAFETY (all of
/// them): `ctx` is the `Host` that `with_api` put there, alive and
/// exclusively ours during the call; pointers are valid or null.
mod direct {
    use super::*;

    unsafe fn host<'a>(ctx: Ctx) -> &'a mut Host<'a> {
        unsafe { &mut *(ctx as *mut Host<'a>) }
    }

    unsafe fn write3<T: Copy>(out: *mut T, v: [T; 3]) {
        if !out.is_null() {
            unsafe { std::ptr::copy_nonoverlapping(v.as_ptr(), out, 3) };
        }
    }

    pub unsafe extern "C" fn log(ctx: Ctx, text: *const c_char) {
        if !text.is_null() {
            unsafe { host(ctx).log(&CStr::from_ptr(text).to_string_lossy()) };
        }
    }
    pub unsafe extern "C" fn get_block(ctx: Ctx, x: i32, y: i32, z: i32) -> i32 {
        unsafe { host(ctx) }.get_block(x, y, z)
    }
    pub unsafe extern "C" fn set_block(ctx: Ctx, x: i32, y: i32, z: i32, block: i32) -> i32 {
        unsafe { host(ctx) }.set_block(x, y, z, block)
    }
    pub unsafe extern "C" fn surface_y(ctx: Ctx, x: i32, z: i32) -> i32 {
        unsafe { host(ctx) }.world.surface_y(x, z).unwrap_or(-1)
    }
    pub unsafe extern "C" fn player_pos(ctx: Ctx, out: *mut f32) {
        unsafe {
            write3(out, {
                let p = host(ctx).pos;
                [p.x, p.y, p.z]
            })
        };
    }
    pub unsafe extern "C" fn player_dir(ctx: Ctx, out: *mut f32) {
        unsafe {
            write3(out, {
                let d = host(ctx).dir;
                [d.x, d.y, d.z]
            })
        };
    }
    pub unsafe extern "C" fn player_target(ctx: Ctx, out: *mut i32) -> i32 {
        let hit = unsafe { host(ctx) }.target();
        hit.inspect(|&b| unsafe { write3(out, b) }).is_some() as i32
    }
    pub unsafe extern "C" fn give(ctx: Ctx, block: i32, count: i32) -> i32 {
        unsafe { host(ctx) }.give(block, count)
    }
    pub unsafe extern "C" fn get_time(ctx: Ctx) -> f32 {
        *unsafe { host(ctx) }.time
    }
    pub unsafe extern "C" fn set_time(ctx: Ctx, time: f32) {
        unsafe { host(ctx) }.set_time(time);
    }
    pub unsafe extern "C" fn spawn_mossling(ctx: Ctx, x: i32, z: i32) -> i32 {
        unsafe { host(ctx) }.spawn_mossling(x, z)
    }
    pub unsafe extern "C" fn spawn_creature(ctx: Ctx, kind: i32, x: i32, z: i32) -> i32 {
        unsafe { host(ctx) }.spawn(kind, x, z)
    }
    pub unsafe extern "C" fn biome(ctx: Ctx, x: i32, z: i32) -> i32 {
        unsafe { host(ctx) }.biome(x, z)
    }
    pub unsafe extern "C" fn get_rain(ctx: Ctx) -> i32 {
        unsafe { host(ctx) }.rain() as i32
    }
    pub unsafe extern "C" fn set_rain(ctx: Ctx, rain: i32) {
        unsafe { host(ctx) }.set_rain(rain != 0);
    }
    pub unsafe extern "C" fn play_sound(ctx: Ctx, sound: i32) {
        unsafe { host(ctx) }.play_sound(sound);
    }
}

/// Runs `f` with an `Api` bound to `h`.
pub fn with_api<R>(h: &mut Host, f: impl FnOnce(*const Api) -> R) -> R {
    let api = Api {
        version: API_VERSION,
        size: size_of::<Api>() as u32,
        ctx: h as *mut Host as Ctx,
        log: direct::log,
        get_block: direct::get_block,
        set_block: direct::set_block,
        surface_y: direct::surface_y,
        player_pos: direct::player_pos,
        player_dir: direct::player_dir,
        player_target: direct::player_target,
        give: direct::give,
        get_time: direct::get_time,
        set_time: direct::set_time,
        spawn_mossling: direct::spawn_mossling,
        play_sound: direct::play_sound,
        spawn_creature: direct::spawn_creature,
        biome: direct::biome,
        get_rain: direct::get_rain,
        set_rain: direct::set_rain,
    };
    f(&api)
}

/// Longest a mod may take for one call, and to start.
const PATIENCE: Duration = Duration::from_secs(if cfg!(test) { 2 } else { 4 });
const PATIENCE_START: Duration = Duration::from_secs(15);

/// A native mod, running in a process of its own (see `modhost`): it cannot
/// touch the memory of the game, and if it crashes or hangs, only it ends.
struct Mod {
    name: String,
    calls: u8,
    input: ChildStdin,
    output: BufReader<ChildStdout>,
    /// Shared with the thread that ends the process if it takes too long.
    watched: Arc<Watched>,
    _leash: Leash,
    body: Vec<u8>,
}

struct Watched {
    child: Mutex<Child>,
    deadline: Mutex<Option<Instant>>,
}

impl Watched {
    fn kill(&self) {
        let mut c = self.child.lock().unwrap();
        let _ = c.kill();
        let _ = c.wait();
    }
}

impl Mod {
    /// Starts the process and loads the library at `path` in it.
    fn start(path: &Path) -> Result<Mod, String> {
        let exe = std::env::current_exe().map_err(|e| e.to_string())?;
        let mut cmd = Command::new(exe);
        cmd.args(HOST_ARGS)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped());
        // A server's console is for the server: Ctrl+C must not reach mods.
        let mut child = cmd
            .spawn()
            .map_err(|e| format!("cannot start its process: {e}"))?;
        let (input, output) = (
            child.stdin.take().unwrap(),
            BufReader::new(child.stdout.take().unwrap()),
        );
        let leash = Leash::new(&child).inspect_err(|_| {
            let _ = child.kill();
        })?;
        let watched = Arc::new(Watched {
            child: Mutex::new(child),
            deadline: Mutex::new(Some(Instant::now() + PATIENCE_START)),
        });
        let weak = Arc::downgrade(&watched);
        std::thread::spawn(move || {
            while let Some(w) = weak.upgrade() {
                if w.deadline
                    .lock()
                    .unwrap()
                    .is_some_and(|d| Instant::now() > d)
                {
                    return w.kill();
                }
                drop(w);
                std::thread::sleep(Duration::from_millis(100));
            }
        });
        let mut m = Mod {
            name: String::new(),
            calls: 0,
            input,
            output,
            watched,
            _leash: leash,
            body: Vec::new(),
        };
        let gone = |_| "its process ended while loading it".to_string();
        let mut load = vec![tag::LOAD];
        load.extend((0..256).map(|b| valid_block(b).is_some() as u8));
        put_bytes(&mut load, path.to_string_lossy().as_bytes());
        send(&mut m.input, &load).map_err(gone)?;
        // Whatever the process printed before it took over its output.
        let mut seen = 0;
        while seen < modhost::MAGIC.len() {
            let mut b = [0];
            m.output.read_exact(&mut b).map_err(gone)?;
            seen = if b[0] == modhost::MAGIC[seen] {
                seen + 1
            } else {
                (b[0] == modhost::MAGIC[0]) as usize
            };
        }
        receive(&mut m.output, &mut m.body).map_err(gone)?;
        let mut r = Reader(&m.body);
        match r.u8() {
            Some(tag::HELLO) => {
                let (calls, name) = r.u8().zip(r.bytes()).ok_or("bad answer")?;
                (m.calls, m.name) = (
                    calls,
                    String::from_utf8_lossy(name).chars().take(64).collect(),
                );
            }
            _ => {
                return Err(r.bytes().map_or("bad answer".into(), |e| {
                    String::from_utf8_lossy(e).into_owned()
                }));
            }
        }
        *m.watched.deadline.lock().unwrap() = None;
        Ok(m)
    }

    /// Runs one callback and does what the mod asks meanwhile. 0 if it has
    /// no such callback; an error if it is not there any more.
    fn call(&mut self, h: &mut Host, call: &Call) -> Result<i32, String> {
        if self.calls >> call.number() & 1 == 0 {
            return Ok(0);
        }
        let mut m = vec![tag::CALL];
        call.write(&mut m);
        View {
            pos: h.pos,
            dir: h.dir,
            time: *h.time,
            rain: h.rain(),
        }
        .write(&mut m);
        *self.watched.deadline.lock().unwrap() = Some(Instant::now() + PATIENCE);
        let r = self.converse(h, &m);
        let late = self
            .watched
            .deadline
            .lock()
            .unwrap()
            .take()
            .is_some_and(|d| Instant::now() > d);
        r.map_err(|e| {
            if late {
                format!("no answer in {} s", PATIENCE.as_secs())
            } else {
                e
            }
        })
    }

    fn converse(&mut self, h: &mut Host, call: &[u8]) -> Result<i32, String> {
        let gone = |e: std::io::Error| match e.kind() {
            ErrorKind::InvalidData => "it does not follow the protocol".to_string(),
            _ => "its process ended (a crash?)".into(),
        };
        let bad = || "it does not follow the protocol".to_string();
        send(&mut self.input, call).map_err(gone)?;
        loop {
            receive(&mut self.output, &mut self.body).map_err(gone)?;
            let mut r = Reader(&self.body);
            let (what, batch) = r.u8().zip(r.bytes()).ok_or_else(bad)?;
            apply(h, batch).ok_or_else(bad)?;
            match what {
                tag::MORE => {}
                tag::DONE => return r.i32().ok_or_else(bad),
                tag::ASK => {
                    let answer = answer(h, &mut r).ok_or_else(bad)?;
                    send(&mut self.input, &answer).map_err(gone)?;
                }
                _ => return Err(bad()),
            }
        }
    }
}

impl Drop for Mod {
    fn drop(&mut self) {
        self.watched.kill();
    }
}

/// Does the changes a mod sent.
fn apply(h: &mut Host, batch: &[u8]) -> Option<()> {
    let mut r = Reader(batch);
    while let Some(what) = r.u8() {
        match what {
            change::SET => {
                let (x, y, z, b) = (r.i32()?, r.i32()?, r.i32()?, r.i32()?);
                h.set_block(x, y, z, b);
            }
            change::LOG => h.log(&String::from_utf8_lossy(r.bytes()?)),
            change::TIME => h.set_time(r.f32()?),
            change::SOUND => h.play_sound(r.i32()?),
            change::RAIN => h.set_rain(r.i32()? != 0),
            _ => return None,
        }
    }
    Some(())
}

/// The reply to a question of a mod.
fn answer(h: &mut Host, r: &mut Reader) -> Option<Vec<u8>> {
    let mut out = vec![tag::REPLY];
    match r.u8()? {
        ask::COLUMN => {
            if let Some(c) = h.world.columns.get(&(r.i32()?, r.i32()?)) {
                out.extend_from_slice(&c.blocks);
            }
        }
        ask::TARGET => put(&mut out, h.target().as_ref().map_or(&[], |b| b)),
        ask::GIVE => put(&mut out, &[h.give(r.i32()?, r.i32()?)]),
        ask::SPAWN => put(&mut out, &[h.spawn(r.i32()?, r.i32()?, r.i32()?)]),
        ask::BIOME => put(&mut out, &[h.biome(r.i32()?, r.i32()?)]),
        ask::MOSSLING => put(&mut out, &[h.spawn_mossling(r.i32()?, r.i32()?)]),
        _ => return None,
    }
    Some(out)
}

#[derive(Default)]
pub struct Mods {
    list: Vec<Mod>,
    addons: Vec<Addon>,
    /// Saved variables of add-ons that are not here now: they may come back.
    kept: Vec<String>,
    /// New columns whose neighbours are not there yet.
    fresh: Vec<(i32, i32)>,
}

impl Mods {
    /// Loads every library of `dir` and compiles every add-on of `addons`,
    /// in name order. A broken one is reported and skipped. `saved`: the
    /// variables of the add-ons in this world (see `variables`).
    pub fn load(
        dir: &Path,
        addons: &Path,
        palette: &mut Palette,
        saved: &str,
        h: &mut Host,
    ) -> Mods {
        let mut files: Vec<_> = std::fs::read_dir(dir)
            .map(|d| d.flatten().map(|e| e.path()).collect())
            .unwrap_or_default();
        files.retain(|p| {
            p.extension()
                .is_some_and(|e| e == std::env::consts::DLL_EXTENSION)
        });
        files.sort();
        let mut mods = Mods::default();
        // Add-ons first: native mods are told which blocks there are.
        mods.addons = addon::load(addons, palette, &mut h.lines);
        for p in files {
            match Mod::start(&p) {
                Ok(m) => {
                    println!(
                        "mod loaded in its own process: {} ({})",
                        m.name,
                        p.display()
                    );
                    mods.list.push(m);
                }
                Err(e) => eprintln!("mod {} not loaded: {e}", p.display()),
            }
        }
        mods.tell(h, &Call::Init);
        for line in saved
            .lines()
            .filter(|l| !l.starts_with('#') && !l.is_empty())
        {
            let mut f = line.split('\t');
            let known = (|| {
                mods.addons
                    .iter_mut()
                    .find(|a| Some(a.file.as_str()) == f.next())
                    .map(|a| a.restore(f.next(), f.next()))
            })();
            if known.is_none() {
                mods.kept.push(line.to_string());
            }
        }
        for a in &mut mods.addons {
            a.start(h);
        }
        mods
    }

    /// The variables of every add-on, to be saved with the world: a line
    /// each, with the file, the name and the value.
    pub fn variables(&self) -> String {
        let mut s: String = self
            .addons
            .iter()
            .flat_map(|a| {
                a.variables()
                    .map(|(n, v)| format!("{}\t{n}\t{v}\n", a.file))
            })
            .collect();
        self.kept.iter().for_each(|l| s += &format!("{l}\n"));
        s
    }

    /// Tells every mod something; a mod that fails is let go. True if one
    /// answered yes, which ends a round of commands.
    fn tell(&mut self, h: &mut Host, call: &Call) -> bool {
        let mut taken = false;
        self.list.retain_mut(|m| {
            if taken && matches!(call, Call::Command(_)) {
                return true;
            }
            match m.call(h, call) {
                Ok(r) => {
                    taken |= r != 0;
                    true
                }
                Err(e) => {
                    let line = format!("mod {} stopped: {e}", m.name);
                    eprintln!("{line}");
                    h.lines.push(line);
                    false
                }
            }
        });
        taken
    }

    /// Native mods first, then add-ons.
    pub fn names(&self) -> Vec<&str> {
        self.list
            .iter()
            .map(|m| m.name.as_str())
            .chain(self.addons.iter().map(|a| a.name.as_str()))
            .collect()
    }

    /// The recipes the add-ons bring.
    pub fn take_recipes(&mut self) -> Vec<Recipe> {
        self.addons
            .iter_mut()
            .flat_map(|a| std::mem::take(&mut a.recipes))
            .collect()
    }

    pub fn tick(&mut self, h: &mut Host, dt: f32) {
        self.tell(h, &Call::Tick(dt));
        for a in &mut self.addons {
            a.tick(h, dt);
        }
        // What the add-ons put in new land.
        self.fresh.extend(h.world.take_fresh());
        if !self.addons.iter().any(Addon::settles) {
            return self.fresh.clear();
        }
        let (ready, waiting) = std::mem::take(&mut self.fresh)
            .into_iter()
            .partition(|&c| h.world.is_surrounded(c));
        self.fresh = waiting;
        self.fresh.retain(|c| h.world.columns.contains_key(c));
        let ready: Vec<(i32, i32)> = ready;
        for a in &self.addons {
            ready.iter().for_each(|&c| a.settle(h, c));
        }
    }

    /// Offers a `/command` to the mods in order; true if one took it.
    pub fn command(&mut self, h: &mut Host, line: &str) -> bool {
        !line.contains('\0') && self.tell(h, &Call::Command(line.to_string()))
            || self.addons.iter_mut().any(|a| a.command(h, line))
    }

    pub fn block_broken(&mut self, h: &mut Host, p: [i32; 3], b: Block) {
        self.tell(h, &Call::Broken(p, b));
        for a in &mut self.addons {
            a.block_broken(h, p, b);
        }
    }

    pub fn block_placed(&mut self, h: &mut Host, p: [i32; 3], b: Block) {
        self.tell(h, &Call::Placed(p, b));
        for a in &mut self.addons {
            a.block_placed(h, p, b);
        }
    }

    pub fn shutdown(&mut self, h: &mut Host) {
        self.tell(h, &Call::Shutdown);
        self.list.clear();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use kbx_voxel::block::{AIR, GLASS, LAMP};
    use std::path::PathBuf;
    use std::process::Command;

    /// Not a test: what `HOST_ARGS` starts here.
    #[test]
    #[ignore]
    fn process_of_a_mod() {
        modhost::run();
    }

    fn run(c: &mut Command) {
        let o = c.output().unwrap_or_else(|e| panic!("{c:?}: {e}"));
        assert!(
            o.status.success(),
            "{c:?}\n{}",
            String::from_utf8_lossy(&o.stderr)
        );
    }

    /// Compiles the four example mods (C, Zig, Rust, assembly) with the
    /// commands of modding/README.md, loads them, and uses each one.
    #[test]
    #[cfg_attr(
        not(target_arch = "x86_64"),
        ignore = "one of the examples is x86-64 assembly"
    )]
    fn example_mods_in_four_languages() {
        let _blocks = crate::addon::blocks_lock();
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
        run(zig()
            .args(["cc", "-shared", "-O2"])
            .args(pic)
            .arg("-o")
            .arg(out("builder"))
            .arg(src("builder.c")));
        run(zig()
            .args(["cc", "-shared"])
            .args(pic)
            .arg("-o")
            .arg(out("lucky_miner"))
            .arg(src("lucky_miner.S")));
        let emit = format!("-femit-bin={}", out("town_crier").display());
        run(zig()
            .args(["build-lib", "-dynamic", "-lc", "-O", "ReleaseSafe"])
            .arg("-I")
            .arg(&modding)
            .arg(emit)
            .arg(src("town_crier.zig")));
        let mut rustc = Command::new("rustc");
        run(rustc
            .args(["--edition", "2024", "-O", "--crate-type", "cdylib", "-o"])
            .arg(out("shepherd"))
            .arg(src("shepherd.rs")));
        std::fs::write(out("broken"), b"not a library").unwrap();

        let mut world = World::new(1337, 2, None);
        world.headless = true;
        while world.stream(0, 0, 4).pending > 0 {
            std::thread::sleep(std::time::Duration::from_millis(2));
        }
        let (mut inv, mut herd, mut time) = (Inventory::default(), Herd::new(1), 0.49f32);
        let ground = world.surface_y(8, 8).unwrap();
        let pos = Vec3::new(8.5, ground as f32 + 1.0, 8.5);
        let mut weather = Weather::new(1);
        let mut h = Host::new(
            &mut world,
            &mut inv,
            &mut herd,
            &mut time,
            &mut weather,
            pos,
            pos + Vec3::new(0.0, 1.6, 0.0),
            Vec3::new(0.0, -1.0, 0.0),
        );
        let mut mods = Mods::load(&dir, &dir.join("none"), &mut Palette::default(), "", &mut h);
        assert_eq!(
            mods.names(),
            [
                "builder (C)",
                "lucky miner (ASM)",
                "shepherd (Rust)",
                "town crier (Zig)"
            ]
        );

        // C: a hollow glass ball on the block under the player.
        assert!(mods.command(&mut h, "/sphere 4"));
        assert_eq!(
            h.world.get_block(8, ground + 1, 8),
            GLASS,
            "bottom of the ball"
        );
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
        assert_eq!(h.set_block(8, 0, 8, 1), 0, "bedrock layer");
        assert_eq!(h.set_block(8, 60, 8, 99), 0);
        assert_eq!(h.set_block(8, 500, 8, 1), 0);
        assert_eq!(h.get_block(1_000_000, 60, 0), -1);
        assert_eq!(h.give(-1, 5), 0);
        assert_eq!(h.spawn(200, 8, 8), 0, "no such kind");
        assert_eq!(h.spawn(-1, 8, 8), 0);
        assert_eq!(h.spawn(2, 4, 12), 1);
        assert_eq!(h.give(1, -5), 0);
        h.set_time(f32::NAN);
        with_api(&mut h, |a| unsafe {
            ((*a).log)((*a).ctx, std::ptr::null())
        });
        assert_eq!(*h.time, 0.51);
        mods.shutdown(&mut h);
        let _ = std::fs::remove_dir_all(&dir);
    }

    const HOSTILE: &str = r#"
#include "kebitx_mod.h"
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
static int32_t command(const KbxApi *a, const char *line) {
    char text[256];
    if (!strcmp(line, "/crash")) *(volatile int *)16 = 1;
    if (!strcmp(line, "/hang")) for (volatile int i = 0;; i++) {}
    if (!strcmp(line, "/quit")) exit(3);
    if (!strncmp(line, "/write ", 7)) {
        FILE *f = fopen(line + 7, "w");
        printf("a mod that prints does not break the conversation\n");
        fflush(stdout);
        a->log(a->ctx, f ? "written" : "denied");
        return 1;
    }
    if (!strcmp(line, "/run")) {
        a->log(a->ctx, system("echo started") == 0 ? "ran" : "denied");
        return 1;
    }
    if (!strcmp(line, "/many")) {
        int n = 0;
        for (int i = 0; i < 40000; i++) n += a->set_block(a->ctx, i % 40, 70 + i / 1600, i / 40 % 40, KBX_GLASS);
        for (int i = 0; i < 40000; i++) n += a->get_block(a->ctx, i % 40, 70 + i / 1600, i / 40 % 40) == KBX_GLASS;
        snprintf(text, sizeof text, "%d, surface %d", n, a->surface_y(a->ctx, 5, 5));
        a->log(a->ctx, text);
        return 1;
    }
    return 0;
}
KBX_EXPORT const KbxMod *kbx_mod(void) {
    static const KbxMod mod = {.api_version = KBX_API_VERSION, .name = NAME, .command = command};
    return &mod;
}
"#;

    /// Mods that crash, hang, leave, write files and start programs: only
    /// they suffer.
    #[test]
    fn a_hostile_mod_only_hurts_itself() {
        let _blocks = crate::addon::blocks_lock();
        let modding = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../modding");
        let dir = std::env::temp_dir().join(format!("kbx-hostile-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("hostile.c"), HOSTILE).unwrap();
        let pic: &[&str] = if cfg!(windows) { &[] } else { &["-fPIC"] };
        for name in ["a", "b", "c", "d"] {
            let out = dir.join(format!("{name}.{}", std::env::consts::DLL_EXTENSION));
            // Without the sanitizer, which would turn the crash into a trap.
            let mut c = Command::new("zig");
            run(c
                .current_dir(&dir)
                .args(["cc", "-shared", "-O1", "-fno-sanitize=undefined"])
                .args(pic)
                .arg(format!("-DNAME=\"{name}\""))
                .arg("-I")
                .arg(&modding)
                .arg("-o")
                .arg(out)
                .arg("hostile.c"));
        }
        let mut world = World::new(1337, 2, None);
        world.headless = true;
        while world.stream(0, 0, 4).pending > 0 {
            std::thread::sleep(std::time::Duration::from_millis(2));
        }
        let (mut inv, mut herd, mut time) = (Inventory::default(), Herd::new(1), 0.3f32);
        let p = Vec3::new(8.5, 80.0, 8.5);
        let mut weather = Weather::new(1);
        let mut h = Host::new(
            &mut world,
            &mut inv,
            &mut herd,
            &mut time,
            &mut weather,
            p,
            p,
            Vec3::new(0.0, -1.0, 0.0),
        );
        let mut mods = Mods::load(&dir, &dir.join("none"), &mut Palette::default(), "", &mut h);
        assert_eq!(mods.names(), ["a", "b", "c", "d"]);

        // Its permissions.
        let target = dir.join("written.txt");
        assert!(mods.command(&mut h, &format!("/write {}", target.display())));
        assert_eq!(h.lines.pop().unwrap(), "denied");
        assert!(!target.exists());
        assert!(mods.command(&mut h, "/run"));
        assert_eq!(h.lines.pop().unwrap(), "denied");

        // Thousands of blocks in one call, seen by itself and by the game.
        let start = Instant::now();
        assert!(mods.command(&mut h, "/many"));
        println!(
            "40,000 blocks set and 40,000 read by a mod in {:.1} ms",
            start.elapsed().as_secs_f64() * 1000.0
        );
        assert_eq!(h.lines.pop().unwrap(), "80000, surface 94");
        assert_eq!(h.world.get_block(39, 94, 39), GLASS);
        let start = Instant::now();
        (0..1000).for_each(|_| assert!(!mods.command(&mut h, "/unknown")));
        println!(
            "one call to one mod: {:.1} us",
            start.elapsed().as_secs_f64() * 1e6 / 4000.0
        );

        // The first mod gets each line first; the others go on.
        for (line, left, why) in [
            ("/crash", 3, "ended"),
            ("/quit", 2, "ended"),
            ("/hang", 1, "no answer"),
        ] {
            // Every mod that is asked fails at it, so ask only one.
            let rest = mods.list.split_off(1);
            assert!(!mods.command(&mut h, line));
            mods.list.extend(rest);
            assert_eq!(mods.names().len(), left, "{line}");
            let said = h.lines.pop().unwrap();
            assert!(said.contains(" stopped: ") && said.contains(why), "{said}");
        }
        assert!(
            mods.command(&mut h, "/many") && h.lines.pop().is_some(),
            "the last one is fine"
        );
        mods.shutdown(&mut h);
        drop(mods);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn saved_variables_come_back() {
        let _blocks = crate::addon::blocks_lock();
        let dir = std::env::temp_dir().join(format!("kbx-vars-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("count.yaml"), "format: 1\nname: counter\nvars:\n  broken: 0\n  best: 7\non:\n  - event: broken\n    do: broken += 1\n").unwrap();
        let mut world = World::new(1, 1, None);
        let (mut inv, mut herd, mut time) = (Inventory::default(), Herd::new(1), 0.3f32);
        let mut weather = Weather::new(1);
        let mut h = Host::new(
            &mut world,
            &mut inv,
            &mut herd,
            &mut time,
            &mut weather,
            Vec3::ZERO,
            Vec3::ZERO,
            Vec3::UP,
        );
        let open = |saved: &str, h: &mut Host| {
            Mods::load(&dir.join("none"), &dir, &mut Palette::default(), saved, h)
        };
        let mut mods = open("", &mut h);
        assert_eq!(h.lines, [""; 0], "it compiles");
        let first = mods.variables();
        mods.block_broken(&mut h, [0, 5, 0], 1);
        mods.block_broken(&mut h, [0, 5, 0], 1);
        let saved = mods.variables();
        assert_ne!(first, saved);
        // Another add-on that is not installed now, and things that are wrong.
        let text = format!(
            "# a comment\n{saved}gone.toml\tgems\t12\ncount.yaml\tnothing\t3\ncount.yaml\tbest\tmany\n"
        );
        let again = open(&text, &mut h);
        assert_eq!(again.variables(), format!("{saved}gone.toml\tgems\t12\n"));
        let _ = std::fs::remove_dir_all(&dir);
    }
}
