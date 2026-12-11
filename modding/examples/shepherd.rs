//! Example mod in Rust: /herd N calls mosslings around you. The structs
//! mirror kebitx_mod.h (no crates needed: compile with rustc alone).

use std::ffi::{CStr, CString, c_char, c_void};

type Ctx = *mut c_void;

#[repr(C)]
pub struct Api {
    version: u32,
    size: u32,
    ctx: Ctx,
    log: extern "C" fn(Ctx, *const c_char),
    get_block: extern "C" fn(Ctx, i32, i32, i32) -> i32,
    set_block: extern "C" fn(Ctx, i32, i32, i32, i32) -> i32,
    surface_y: extern "C" fn(Ctx, i32, i32) -> i32,
    player_pos: extern "C" fn(Ctx, *mut f32),
    player_dir: extern "C" fn(Ctx, *mut f32),
    player_target: extern "C" fn(Ctx, *mut i32) -> i32,
    give: extern "C" fn(Ctx, i32, i32) -> i32,
    get_time: extern "C" fn(Ctx) -> f32,
    set_time: extern "C" fn(Ctx, f32),
    spawn_mossling: extern "C" fn(Ctx, i32, i32) -> i32,
    play_sound: extern "C" fn(Ctx, i32),
}

#[repr(C)]
pub struct Mod {
    api_version: u32,
    name: *const c_char,
    init: Option<extern "C" fn(&Api)>,
    shutdown: Option<extern "C" fn(&Api)>,
    tick: Option<extern "C" fn(&Api, f32)>,
    command: Option<extern "C" fn(&Api, *const c_char) -> i32>,
    block_broken: Option<extern "C" fn(&Api, i32, i32, i32, i32)>,
    block_placed: Option<extern "C" fn(&Api, i32, i32, i32, i32)>,
}

// SAFETY: immutable; the name points at a string literal.
unsafe impl Sync for Mod {}

extern "C" fn command(api: &Api, line: *const c_char) -> i32 {
    // SAFETY: the game passes a valid C string.
    let line = unsafe { CStr::from_ptr(line) }.to_string_lossy();
    let mut words = line.split_whitespace();
    if words.next() != Some("/herd") {
        return 0;
    }
    let want = words.next().and_then(|n| n.parse().ok()).unwrap_or(3).clamp(1, 20);
    let mut p = [0f32; 3];
    (api.player_pos)(api.ctx, p.as_mut_ptr());
    let mut came = 0;
    // Widening rings until enough of them found grass.
    for k in 0..400 {
        if came == want {
            break;
        }
        let (a, r) = (k as f32 * 2.4, 3.0 + k as f32 * 0.05);
        came += (api.spawn_mossling)(api.ctx, (p[0] + a.cos() * r) as i32, (p[2] + a.sin() * r) as i32);
    }
    let msg = CString::new(format!("{came} mosslings heard you")).unwrap();
    (api.log)(api.ctx, msg.as_ptr());
    (api.play_sound)(api.ctx, 4);
    1
}

static MOD: Mod = Mod {
    api_version: 1,
    name: c"shepherd (Rust)".as_ptr(),
    init: None,
    shutdown: None,
    tick: None,
    command: Some(command),
    block_broken: None,
    block_placed: None,
};

#[unsafe(no_mangle)]
pub extern "C" fn kbx_mod() -> *const Mod {
    &MOD
}
