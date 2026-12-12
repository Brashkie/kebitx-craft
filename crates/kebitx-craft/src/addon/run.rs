//! What compiled add-on code runs against.

use std::ffi::CString;

use super::ir::Structure;
use crate::mods::Api;

/// Turns of a loop allowed in one event: far more than a sensible add-on
/// needs, and over in milliseconds.
pub const FUEL: i32 = 100_000;

/// The world as the compiled code sees it: `x64` knows these offsets.
#[repr(C)]
pub struct Env {
    pub api: *const Api,
    pub vars: *mut i32,
    /// Turns of a loop left.
    pub fuel: i32,
    /// Set when the fuel ran out: the event was cut short.
    pub stopped: i32,
    pub random: unsafe extern "C" fn(*mut Env, i32) -> i32,
    pub text: unsafe extern "C" fn(*mut Env, *const u8, u32),
    pub number: unsafe extern "C" fn(*mut Env, i32),
    pub say: unsafe extern "C" fn(*mut Env),
    /// Builds structure `which % 256`, turned `which / 256` quarters.
    pub build: unsafe extern "C" fn(*mut Env, i32, i32, i32, i32),
    structures: *const [Structure],
    /// State of `random`, never 0.
    pub seed: u32,
    line: String,
}

impl Env {
    pub fn new(api: *const Api, vars: *mut i32, seed: u32, structures: &[Structure]) -> Env {
        Env {
            api,
            vars,
            fuel: FUEL,
            stopped: 0,
            random,
            text,
            number,
            say,
            build,
            structures,
            seed,
            line: String::new(),
        }
    }
}

unsafe extern "C" fn build(env: *mut Env, which: i32, x: i32, y: i32, z: i32) {
    let env = unsafe { &mut *env };
    // SAFETY: the structures of the add-on outlive its events.
    let Some(s) = unsafe { &*env.structures }.get((which & 255) as usize) else {
        return;
    };
    // A block costs less than a turn of a loop.
    env.fuel = env.fuel.saturating_sub(s.blocks.len() as i32 / 16);
    if env.fuel < 0 {
        env.stopped = 1;
        return;
    }
    for (p, b) in s.turned(which >> 8) {
        // SAFETY: the API table is alive for the whole event.
        unsafe {
            ((*env.api).set_block)(
                (*env.api).ctx,
                x.wrapping_add(p[0]),
                y.wrapping_add(p[1]),
                z.wrapping_add(p[2]),
                b as i32,
            )
        };
    }
}

/// Whole number in 0..n.
unsafe extern "C" fn random(env: *mut Env, n: i32) -> i32 {
    let env = unsafe { &mut *env };
    let mut r = kbx_math::Rng::resume(env.seed);
    let v = r.below(n.max(0) as u32) as i32;
    env.seed = r.state();
    v
}

/// A line longer than this is cut by the chat anyway.
const MAX_LINE: usize = 1000;

unsafe extern "C" fn text(env: *mut Env, p: *const u8, len: u32) {
    let env = unsafe { &mut *env };
    if env.line.len() < MAX_LINE {
        // SAFETY: the compiler only passes its own UTF-8 texts.
        env.line.push_str(unsafe {
            std::str::from_utf8_unchecked(std::slice::from_raw_parts(p, len as usize))
        });
    }
}

unsafe extern "C" fn number(env: *mut Env, n: i32) {
    let env = unsafe { &mut *env };
    if env.line.len() < MAX_LINE {
        env.line.push_str(&n.to_string());
    }
}

unsafe extern "C" fn say(env: *mut Env) {
    let env = unsafe { &mut *env };
    // A text may hold \u0000; a C string cannot.
    let line = std::mem::take(&mut env.line).replace('\0', "");
    let line = CString::new(line).unwrap_or_default();
    // SAFETY: the API table is alive for the whole event.
    unsafe { ((*env.api).log)((*env.api).ctx, line.as_ptr()) };
}
