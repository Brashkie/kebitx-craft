//! What compiled add-on code runs against.

use std::ffi::CString;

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
    /// State of `random`, never 0.
    pub seed: u32,
    line: String,
}

impl Env {
    pub fn new(api: *const Api, vars: *mut i32, seed: u32) -> Env {
        Env { api, vars, fuel: FUEL, stopped: 0, random, text, number, say, seed, line: String::new() }
    }
}

/// Whole number in 0..n.
unsafe extern "C" fn random(env: *mut Env, n: i32) -> i32 {
    let env = unsafe { &mut *env };
    let s = &mut env.seed;
    *s ^= *s << 13;
    *s ^= *s >> 17;
    *s ^= *s << 5;
    if n <= 0 { 0 } else { ((*s as u64 * n as u64) >> 32) as i32 }
}

/// A line longer than this is cut by the chat anyway.
const MAX_LINE: usize = 1000;

unsafe extern "C" fn text(env: *mut Env, p: *const u8, len: u32) {
    let env = unsafe { &mut *env };
    if env.line.len() < MAX_LINE {
        // SAFETY: the compiler only passes its own UTF-8 texts.
        env.line.push_str(unsafe { std::str::from_utf8_unchecked(std::slice::from_raw_parts(p, len as usize)) });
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
