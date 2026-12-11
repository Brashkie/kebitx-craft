//! Add-ons: JSON files in `addons/`, compiled to x86-64 when the world
//! opens. They are the high-level way to change the game; native mods
//! (`mods`) are the low-level one, and both end up in the same `KbxApi`.
//!
//! Unlike a native mod, an add-on can only do what its language allows: it
//! never touches memory that is not its own, and it cannot hang the game.

mod ir;
mod json;
mod run;
#[cfg(test)]
mod tests;
mod x64;

use std::path::{Path, PathBuf};

use ir::{MAX_ARGS, Program, Trigger};
use run::Env;

use crate::inventory::Recipe;
use crate::mods::{Host, with_api};
use kbx_platform::Code;
use kbx_voxel::Block;

struct Command {
    name: String,
    args: Vec<(String, i32)>,
    entry: usize,
}

pub struct Addon {
    pub name: String,
    pub recipes: Vec<Recipe>,
    vars: Vec<i32>,
    /// When, where in `code`, and seconds since it last ran.
    on: Vec<(Trigger, usize, f32)>,
    commands: Vec<Command>,
    code: Code,
    /// Machine code and texts, in bytes.
    pub size: usize,
    seed: u32,
    /// Whether the player was told that an event was cut short.
    warned: bool,
}

type EntryFn = unsafe extern "C" fn(*mut Env, *const i32);

impl Addon {
    /// Compiles an add-on; a mistake is reported as `line:column: what`.
    pub fn compile(source: &str) -> Result<Addon, String> {
        if !std::arch::is_x86_feature_detected!("sse4.1") {
            return Err(" add-ons need a CPU with SSE4.1".into());
        }
        let p = ir::load(source).map_err(|e| {
            let (line, column) = json::position(source, e.at);
            format!("{line}:{column}: {}", e.what)
        })?;
        Addon::build(p)
    }

    fn build(p: Program) -> Result<Addon, String> {
        let mut a = x64::Assembler::new();
        let (mut on, mut commands) = (Vec::new(), Vec::new());
        for (t, e) in &p.on {
            let args = if matches!(t, Trigger::Broken | Trigger::Placed) { 4 } else { 0 };
            on.push((*t, a.entry(e, args)?, 0.0));
        }
        for c in p.commands {
            commands.push(Command { entry: a.entry(&c.entry, c.args.len())?, name: c.name, args: c.args });
        }
        let mut bytes = a.finish();
        let size = bytes.len();
        bytes.push(0xCC); // never empty, even with nothing but recipes
        Ok(Addon {
            name: p.name,
            recipes: p.recipes.into_iter().map(|(inputs, output)| Recipe { inputs: inputs.into(), output }).collect(),
            vars: p.vars.into_iter().map(|v| v.1).collect(),
            on,
            commands,
            code: Code::new(&bytes)?,
            size,
            seed: 0x9E37_79B9,
            warned: false,
        })
    }

    fn run(&mut self, h: &mut Host, entry: usize, args: [i32; MAX_ARGS]) {
        let (vars, seed, code) = (self.vars.as_mut_ptr(), self.seed, self.code.at(entry));
        let stopped;
        (stopped, self.seed) = with_api(h, |api| {
            let mut env = Env::new(api, vars, seed);
            // SAFETY: `x64` made this entry with this signature; `env`, the
            // variables, the API table and the host outlive the call.
            unsafe {
                let f: EntryFn = std::mem::transmute(code);
                f(&mut env, args.as_ptr());
            }
            (env.stopped != 0, env.seed)
        });
        if stopped && !self.warned {
            self.warned = true;
            h.lines.push(format!("add-on {}: too much work in one event, it was cut short", self.name));
        }
    }

    fn fire(&mut self, h: &mut Host, when: Trigger, args: [i32; MAX_ARGS]) {
        for i in 0..self.on.len() {
            if self.on[i].0 == when {
                self.run(h, self.on[i].1, args);
            }
        }
    }

    pub fn start(&mut self, h: &mut Host) {
        self.seed = (h.world.generator.seed ^ 0x9E37_79B9) | 1;
        self.fire(h, Trigger::Start, [0; MAX_ARGS]);
    }

    pub fn block_broken(&mut self, h: &mut Host, [x, y, z]: [i32; 3], b: Block) {
        self.fire(h, Trigger::Broken, [x, y, z, b as i32]);
    }

    pub fn block_placed(&mut self, h: &mut Host, [x, y, z]: [i32; 3], b: Block) {
        self.fire(h, Trigger::Placed, [x, y, z, b as i32]);
    }

    pub fn tick(&mut self, h: &mut Host, dt: f32) {
        for i in 0..self.on.len() {
            let (Trigger::Every(period), entry, since) = &mut self.on[i] else { continue };
            *since += dt;
            if *since >= *period {
                // After a long frame it runs once, not many times.
                *since = (*since - *period).min(*period);
                let entry = *entry;
                self.run(h, entry, [0; MAX_ARGS]);
            }
        }
    }

    /// Runs `/name values...` if it is one of this add-on's commands.
    pub fn command(&mut self, h: &mut Host, line: &str) -> bool {
        let mut words = line.trim_start_matches('/').split_whitespace();
        let name = words.next().unwrap_or("");
        let Some(c) = self.commands.iter().find(|c| c.name == name) else { return false };
        let words: Vec<&str> = words.collect();
        let mut args = [0; MAX_ARGS];
        let mut valid = words.len() <= c.args.len();
        for (k, (_, default)) in c.args.iter().enumerate() {
            match words.get(k).map(|w| w.parse()) {
                None => args[k] = *default,
                Some(Ok(v)) => args[k] = v,
                Some(Err(_)) => valid = false,
            }
        }
        if valid {
            self.run(h, c.entry, args);
        } else {
            let names: String = c.args.iter().map(|a| format!(" [{}]", a.0)).collect();
            h.lines.push(format!("usage: /{name}{names} (whole numbers)"));
        }
        true
    }
}

/// Compiles every `.json` of `dir`, in name order. A wrong one is reported
/// in `lines` and skipped.
pub fn load(dir: &Path, lines: &mut Vec<String>) -> Vec<Addon> {
    let mut files: Vec<PathBuf> = std::fs::read_dir(dir).map(|d| d.flatten().map(|e| e.path()).collect()).unwrap_or_default();
    files.retain(|p| p.extension().is_some_and(|e| e == "json"));
    files.sort();
    let mut out = Vec::new();
    for p in files {
        match check(&p) {
            Ok(a) => out.push(a),
            Err(e) => {
                eprintln!("add-on not loaded: {e}");
                lines.push(format!("add-on not loaded: {e}"));
            }
        }
    }
    out
}

/// Compiles one file and says so; an error begins with `file:line:column`.
pub fn check(path: &Path) -> Result<Addon, String> {
    let name = path.display().to_string().replace('\\', "/");
    let source = std::fs::read_to_string(path).map_err(|e| format!("{name}: {e}"))?;
    let start = std::time::Instant::now();
    let a = Addon::compile(&source).map_err(|e| format!("{name}:{e}"))?;
    let us = start.elapsed().as_micros();
    println!("add-on compiled: {} ({name}): {} bytes of x86-64 in {us} us", a.name, a.size);
    Ok(a)
}
