//! A native mod in a process of its own: what the game and that process say
//! to each other, and the side of the process. The game's side is `mods`.
//!
//! The mod gets the same `KbxApi` as always, but behind it there is a pipe.
//! So that a mod can touch thousands of blocks, the process keeps a copy of
//! every chunk column it looks at for the length of one call, answers from
//! there, and sends the changes together.

use std::cell::RefCell;
use std::collections::HashMap;
use std::ffi::{CStr, CString, c_char, c_void};
use std::fs::File;
use std::io::{Read, Write};
use std::path::Path;

use kbx_platform::Library;
use kbx_voxel::chunk::{CHUNK_H, CHUNK_W, COLUMN_VOLUME, Column};

use crate::mods::{API_VERSION, Api, Call, ModInfo, View};

/// Comes first, so that nothing printed before it can be taken for a message.
pub const MAGIC: &[u8] = b"\0KBXMOD1";
/// Longest message: a column, or a batch of changes, with room to spare.
pub const MAX_FRAME: usize = 1 << 20;
/// The changes go out when there are this many bytes of them.
const BATCH: usize = 1 << 16;

/// First byte of every message.
pub mod tag {
    // Game -> process.
    pub const LOAD: u8 = 1;
    pub const CALL: u8 = 2;
    pub const REPLY: u8 = 3;
    // Process -> game. Those from ASK on begin with a batch of changes.
    pub const HELLO: u8 = 10;
    pub const FAILED: u8 = 11;
    pub const MORE: u8 = 12;
    pub const ASK: u8 = 13;
    pub const DONE: u8 = 14;
}

/// One change of a batch.
pub mod change {
    pub const SET: u8 = 1;
    pub const LOG: u8 = 2;
    pub const TIME: u8 = 3;
    pub const SOUND: u8 = 4;
    pub const RAIN: u8 = 5;
}

/// A question the process waits for.
pub mod ask {
    pub const COLUMN: u8 = 1;
    pub const TARGET: u8 = 2;
    pub const GIVE: u8 = 3;
    pub const SPAWN: u8 = 4;
    pub const MOSSLING: u8 = 5;
    pub const BIOME: u8 = 6;
}

pub fn put(out: &mut Vec<u8>, v: &[i32]) {
    v.iter()
        .for_each(|v| out.extend_from_slice(&v.to_le_bytes()));
}

pub fn put_bytes(out: &mut Vec<u8>, b: &[u8]) {
    put(out, &[b.len() as i32]);
    out.extend_from_slice(b);
}

/// Reads what `put` and `put_bytes` wrote; `None` as soon as it is too short.
pub struct Reader<'a>(pub &'a [u8]);

impl<'a> Reader<'a> {
    pub fn take(&mut self, n: usize) -> Option<&'a [u8]> {
        let (a, b) = self.0.split_at_checked(n)?;
        self.0 = b;
        Some(a)
    }
    pub fn u8(&mut self) -> Option<u8> {
        self.take(1).map(|b| b[0])
    }
    pub fn i32(&mut self) -> Option<i32> {
        self.take(4)
            .map(|b| i32::from_le_bytes(b.try_into().unwrap()))
    }
    pub fn f32(&mut self) -> Option<f32> {
        self.i32().map(|v| f32::from_bits(v as u32))
    }
    pub fn bytes(&mut self) -> Option<&'a [u8]> {
        let n = self.i32()?;
        self.take(usize::try_from(n).ok()?)
    }
}

/// Sends one message: its length, then what it says.
pub fn send(to: &mut impl Write, body: &[u8]) -> std::io::Result<()> {
    let mut m = Vec::with_capacity(body.len() + 4);
    put_bytes(&mut m, body);
    to.write_all(&m)
}

/// Waits for one message.
pub fn receive(from: &mut impl Read, body: &mut Vec<u8>) -> std::io::Result<()> {
    let mut n = [0; 4];
    from.read_exact(&mut n)?;
    let n = u32::from_le_bytes(n) as usize;
    if n == 0 || n > MAX_FRAME {
        return Err(std::io::ErrorKind::InvalidData.into());
    }
    body.resize(n, 0);
    from.read_exact(body)
}

/// The process: gives up its permissions, loads the mod it is told to, and
/// does what the game asks until the game goes away.
pub fn run() -> ! {
    let mut pipe = match kbx_platform::sandbox::take_stdout() {
        Ok(out) => Pipe {
            out,
            input: std::io::stdin().lock(),
        },
        Err(e) => {
            eprintln!("mod host: {e}");
            std::process::exit(1);
        }
    };
    let _ = pipe.out.write_all(MAGIC);
    let mut body = Vec::new();
    let loaded = receive(&mut pipe.input, &mut body)
        .map_err(|e| e.to_string())
        .and_then(|_| load(&body));
    let mut hello = Vec::new();
    let (info, valid, _lib) = match loaded {
        Ok(l) => l,
        Err(e) => {
            hello.push(tag::FAILED);
            put_bytes(&mut hello, e.as_bytes());
            let _ = send(&mut pipe.out, &hello);
            std::process::exit(1);
        }
    };
    // SAFETY: checked when loading: the name is null or a C string.
    let name = if info.name.is_null() {
        "unnamed".into()
    } else {
        unsafe { CStr::from_ptr(info.name) }.to_string_lossy()
    };
    hello.push(tag::HELLO);
    hello.push(info.calls());
    put_bytes(&mut hello, name.as_bytes());
    pipe.send(&hello);
    let remote = RefCell::new(Remote {
        pipe,
        valid,
        batch: Vec::new(),
        columns: HashMap::new(),
        view: View::default(),
    });
    loop {
        remote.borrow_mut().pipe.receive(&mut body);
        let Some(result) = serve(info, &remote, &body) else {
            std::process::exit(1)
        };
        let mut r = remote.borrow_mut();
        r.columns.clear();
        let mut done = Vec::new();
        put(&mut done, &[result]);
        r.flush(tag::DONE, &done);
    }
}

/// `LOAD`: which blocks exist, and the path of the library.
fn load(body: &[u8]) -> Result<(&'static ModInfo, Vec<u8>, Library), String> {
    let mut r = Reader(body);
    let (Some(tag::LOAD), Some(valid), Some(path)) = (r.u8(), r.take(256), r.bytes()) else {
        return Err("bad request".into());
    };
    let path = String::from_utf8_lossy(path).into_owned();
    // Before any code of the mod runs: a library runs some when it loads.
    kbx_platform::sandbox::confine().map_err(|e| format!("it could not be isolated: {e}"))?;
    let lib = Library::open(Path::new(&path))?;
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
            return Err(format!(
                "it needs mod API {version}, this game has {API_VERSION}"
            ));
        }
        Ok((&*info, valid.to_vec(), lib))
    }
}

/// `CALL`: one callback of the mod.
fn serve(info: &ModInfo, remote: &RefCell<Remote>, body: &[u8]) -> Option<i32> {
    let mut r = Reader(body);
    if r.u8()? != tag::CALL {
        return None;
    }
    let call = Call::read(&mut r)?;
    remote.borrow_mut().view = View::read(&mut r)?;
    let api = Api {
        version: API_VERSION,
        size: size_of::<Api>() as u32,
        ctx: remote as *const RefCell<Remote> as *mut c_void,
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
        biome,
        get_rain,
        set_rain,
    };
    let a: *const Api = &api;
    // SAFETY: the mod declared API version 1, whose signatures these are,
    // and the game only asks for callbacks the mod has.
    unsafe {
        match call {
            Call::Init => info.init?(a),
            Call::Shutdown => info.shutdown?(a),
            Call::Tick(dt) => info.tick?(a, dt),
            Call::Command(line) => {
                return Some(info.command?(a, CString::new(line).ok()?.as_ptr()));
            }
            Call::Broken([x, y, z], b) => info.block_broken?(a, x, y, z, b as i32),
            Call::Placed([x, y, z], b) => info.block_placed?(a, x, y, z, b as i32),
        }
    }
    Some(0)
}

struct Pipe {
    out: File,
    input: std::io::StdinLock<'static>,
}

impl Pipe {
    // Without the game there is nothing left to do.
    fn send(&mut self, body: &[u8]) {
        if send(&mut self.out, body).is_err() {
            std::process::exit(0);
        }
    }
    fn receive(&mut self, body: &mut Vec<u8>) {
        if receive(&mut self.input, body).is_err() {
            std::process::exit(0);
        }
    }
}

/// The game, as the mod's process sees it during one call.
struct Remote {
    pipe: Pipe,
    /// 1 for the blocks a mod may place.
    valid: Vec<u8>,
    batch: Vec<u8>,
    /// Columns looked at in this call (`None`: not loaded).
    columns: HashMap<(i32, i32), Option<Box<[u8]>>>,
    view: View,
}

impl Remote {
    fn flush(&mut self, tag: u8, rest: &[u8]) {
        let mut m = vec![tag];
        put_bytes(&mut m, &self.batch);
        m.extend_from_slice(rest);
        self.batch.clear();
        self.pipe.send(&m);
    }

    fn change(&mut self, kind: u8, args: &[i32], text: &[u8]) {
        self.batch.push(kind);
        put(&mut self.batch, args);
        if kind == change::LOG {
            put_bytes(&mut self.batch, text);
        }
        if self.batch.len() >= BATCH {
            self.flush(tag::MORE, &[]);
        }
    }

    /// Asks the game something; the changes so far go first.
    fn ask(&mut self, what: u8, args: &[i32]) -> Vec<u8> {
        let mut q = vec![what];
        put(&mut q, args);
        self.flush(tag::ASK, &q);
        let mut answer = Vec::new();
        self.pipe.receive(&mut answer);
        if answer[0] != tag::REPLY {
            std::process::exit(1);
        }
        answer.remove(0);
        answer
    }

    fn ask_number(&mut self, what: u8, args: &[i32]) -> i32 {
        Reader(&self.ask(what, args)).i32().unwrap_or(0)
    }

    /// The blocks of the column of (x, z), and where (x, z) is in it.
    fn column(&mut self, x: i32, z: i32) -> Option<(&mut Box<[u8]>, usize, usize)> {
        let w = CHUNK_W as i32;
        let key = (x.div_euclid(w), z.div_euclid(w));
        if !self.columns.contains_key(&key) {
            let a = self.ask(ask::COLUMN, &[key.0, key.1]);
            self.columns.insert(
                key,
                (a.len() == COLUMN_VOLUME).then(|| a.into_boxed_slice()),
            );
        }
        let blocks = self.columns.get_mut(&key)?.as_mut()?;
        Some((blocks, x.rem_euclid(w) as usize, z.rem_euclid(w) as usize))
    }
}

// The functions the mod calls. SAFETY (all of them): `ctx` is the `RefCell`
// that `serve` put there, alive during the callback; pointers from the mod
// are trusted to be what the header documents, and if they are not, it is
// this process that ends.

fn with<R>(ctx: *mut c_void, f: impl FnOnce(&mut Remote) -> R) -> R {
    f(&mut unsafe { &*(ctx as *const RefCell<Remote>) }.borrow_mut())
}

unsafe fn write3<T: Copy>(out: *mut T, v: [T; 3]) {
    if !out.is_null() {
        unsafe { std::ptr::copy_nonoverlapping(v.as_ptr(), out, 3) };
    }
}

unsafe extern "C" fn log(ctx: *mut c_void, text: *const c_char) {
    if !text.is_null() {
        let text = unsafe { CStr::from_ptr(text) }.to_bytes();
        // Longer lines are cut by the chat anyway.
        with(ctx, |r| {
            r.change(change::LOG, &[], &text[..text.len().min(1000)])
        });
    }
}

unsafe extern "C" fn get_block(ctx: *mut c_void, x: i32, y: i32, z: i32) -> i32 {
    with(ctx, |r| match r.column(x, z) {
        Some((b, lx, lz)) if (0..CHUNK_H as i32).contains(&y) => {
            b[Column::index(lx, y as usize, lz)] as i32
        }
        Some(_) => 0,
        None => -1,
    })
}

unsafe extern "C" fn set_block(ctx: *mut c_void, x: i32, y: i32, z: i32, block: i32) -> i32 {
    with(ctx, |r| {
        let valid = u8::try_from(block).is_ok_and(|b| r.valid[b as usize] != 0);
        if !valid || !(1..CHUNK_H as i32).contains(&y) {
            return 0;
        }
        let Some((b, lx, lz)) = r.column(x, z) else {
            return 0;
        };
        let cell = &mut b[Column::index(lx, y as usize, lz)];
        if *cell != block as u8 {
            *cell = block as u8;
            r.change(change::SET, &[x, y, z, block], &[]);
        }
        1
    })
}

unsafe extern "C" fn surface_y(ctx: *mut c_void, x: i32, z: i32) -> i32 {
    with(ctx, |r| {
        let Some((b, lx, lz)) = r.column(x, z) else {
            return -1;
        };
        (0..CHUNK_H)
            .rev()
            .find(|&y| kbx_voxel::block::is_solid(b[Column::index(lx, y, lz)]))
            .map_or(-1, |y| y as i32)
    })
}

unsafe extern "C" fn player_pos(ctx: *mut c_void, out: *mut f32) {
    let p = with(ctx, |r| r.view.pos);
    unsafe { write3(out, [p.x, p.y, p.z]) };
}

unsafe extern "C" fn player_dir(ctx: *mut c_void, out: *mut f32) {
    let d = with(ctx, |r| r.view.dir);
    unsafe { write3(out, [d.x, d.y, d.z]) };
}

unsafe extern "C" fn player_target(ctx: *mut c_void, out: *mut i32) -> i32 {
    let a = with(ctx, |r| r.ask(ask::TARGET, &[]));
    let mut r = Reader(&a);
    let (Some(x), Some(y), Some(z)) = (r.i32(), r.i32(), r.i32()) else {
        return 0;
    };
    unsafe { write3(out, [x, y, z]) };
    1
}

unsafe extern "C" fn give(ctx: *mut c_void, block: i32, count: i32) -> i32 {
    with(ctx, |r| r.ask_number(ask::GIVE, &[block, count]))
}

unsafe extern "C" fn get_time(ctx: *mut c_void) -> f32 {
    with(ctx, |r| r.view.time)
}

unsafe extern "C" fn set_time(ctx: *mut c_void, time: f32) {
    if time.is_finite() {
        with(ctx, |r| {
            r.view.time = time.rem_euclid(1.0);
            r.change(change::TIME, &[time.to_bits() as i32], &[]);
        });
    }
}

unsafe extern "C" fn spawn_mossling(ctx: *mut c_void, x: i32, z: i32) -> i32 {
    with(ctx, |r| r.ask_number(ask::MOSSLING, &[x, z]))
}

unsafe extern "C" fn play_sound(ctx: *mut c_void, sound: i32) {
    with(ctx, |r| r.change(change::SOUND, &[sound], &[]));
}

unsafe extern "C" fn spawn_creature(ctx: *mut c_void, kind: i32, x: i32, z: i32) -> i32 {
    with(ctx, |r| r.ask_number(ask::SPAWN, &[kind, x, z]))
}

unsafe extern "C" fn biome(ctx: *mut c_void, x: i32, z: i32) -> i32 {
    with(ctx, |r| r.ask_number(ask::BIOME, &[x, z]))
}

unsafe extern "C" fn get_rain(ctx: *mut c_void) -> i32 {
    with(ctx, |r| r.view.rain as i32)
}

unsafe extern "C" fn set_rain(ctx: *mut c_void, rain: i32) {
    with(ctx, |r| {
        r.view.rain = rain != 0;
        r.change(change::RAIN, &[rain], &[]);
    });
}
