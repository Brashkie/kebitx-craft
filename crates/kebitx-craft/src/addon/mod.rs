//! Add-ons: YAML or TOML files in `addons/`, compiled to x86-64 when the
//! world opens (`x64`); on other CPUs their program is walked (`interp`). They are the high-level way to change the game; native mods
//! (`mods`) are the low-level one, and both end up in the same `KbxApi`.
//!
//! Unlike a native mod, an add-on can only do what its language allows: it
//! never touches memory that is not its own, and it cannot hang the game.

mod interp;
mod ir;
mod run;
#[cfg(test)]
mod tests;
mod toml;
mod value;
mod x64;
mod yaml;

use std::path::{Path, PathBuf};

use ir::{Drops, MAX_ARGS, Program, Structure, Trigger};
use run::Env;

use crate::inventory::Recipe;
use crate::mods::{Host, with_api};
use kbx_platform::Code;
use kbx_voxel::Block;
use kbx_voxel::block;
use kbx_voxel::custom::{Custom, Palette};

struct Command {
    name: String,
    args: Vec<(String, i32)>,
    entry: usize,
}

pub struct Addon {
    pub name: String,
    /// Its file, without the folder: variables are saved under it.
    pub file: String,
    var_names: Vec<String>,
    pub recipes: Vec<Recipe>,
    vars: Vec<i32>,
    /// When, where in `code`, and seconds since it last ran.
    on: Vec<(Trigger, usize, f32)>,
    commands: Vec<Command>,
    structures: Vec<Structure>,
    /// Whether it was day, and raining, the last time it was looked.
    sky: Option<[bool; 2]>,
    engine: Engine,
    seed: u32,
    /// Whether the player was told that an event was cut short.
    warned: bool,
}

/// What an add-on file is written in.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Language {
    Yaml,
    Toml,
}

impl Language {
    /// By the extension of the file. JSON is a part of YAML.
    pub fn of(path: &Path) -> Option<Language> {
        match path.extension()?.to_str()?.to_ascii_lowercase().as_str() {
            "yaml" | "yml" | "json" => Some(Language::Yaml),
            "toml" => Some(Language::Toml),
            _ => None,
        }
    }
}

type EntryFn = unsafe extern "C" fn(*mut Env, *const i32);

/// How an add-on runs; an entry (of `on` and `commands`) is an offset in
/// the machine code, or an index in the list of the walker.
enum Engine {
    /// x86-64 code and texts, and its size in bytes.
    Machine(Code, usize),
    /// Each entry and how many values it is given.
    Walk(Vec<(ir::Entry, usize)>),
}

/// Whether add-ons become machine code here: on x86-64 (with SSE4.1), unless
/// `KBX_ADDON_ENGINE=interpreter` asks for the walker.
fn machine_code() -> bool {
    cfg!(target_arch = "x86_64")
        && kbx_native::has!("sse4.1")
        && std::env::var_os("KBX_ADDON_ENGINE").is_none_or(|v| v != "interpreter")
}

impl Addon {
    #[cfg(test)]
    /// Compiles one add-on on its own (no blocks of other add-ons, ids
    /// that are not kept); a mistake is reported as `line:column: what`.
    pub fn compile(source: &str, language: Language) -> Result<Addon, String> {
        let mut out = compile_all(
            vec![("".into(), source.to_string(), language)],
            &mut Palette::default(),
        );
        out.pop()
            .unwrap()
            .1
            .map_err(|e| e.trim_start_matches(':').to_string())
    }

    fn build(p: Program) -> Result<Addon, String> {
        let machine = machine_code();
        let mut a = x64::Assembler::new();
        let mut walk = Vec::new();
        let mut entry = |e: ir::Entry, args: usize| -> Result<usize, String> {
            if machine {
                a.entry(&e, args)
            } else {
                walk.push((e, args));
                Ok(walk.len() - 1)
            }
        };
        let (mut on, mut commands) = (Vec::new(), Vec::new());
        for (t, e) in p.on {
            let args = if matches!(t, Trigger::Broken | Trigger::Placed) {
                4
            } else {
                0
            };
            on.push((t, entry(e, args)?, 0.0));
        }
        for c in p.commands {
            commands.push(Command {
                entry: entry(c.entry, c.args.len())?,
                name: c.name,
                args: c.args,
            });
        }
        let engine = if machine {
            let mut bytes = a.finish();
            let size = bytes.len();
            bytes.push(0xCC); // never empty, even with nothing but recipes
            Engine::Machine(Code::new(&bytes)?, size)
        } else {
            Engine::Walk(walk)
        };
        let (var_names, vars) = p.vars.into_iter().unzip();
        Ok(Addon {
            name: p.name,
            file: String::new(),
            var_names,
            recipes: p
                .recipes
                .into_iter()
                .map(|(inputs, output)| Recipe {
                    inputs: inputs.into(),
                    output,
                })
                .collect(),
            vars,
            on,
            commands,
            structures: p.structures,
            sky: None,
            engine,
            seed: 0x9E37_79B9,
            warned: false,
        })
    }

    fn run(&mut self, h: &mut Host, entry: usize, args: [i32; MAX_ARGS]) {
        let (vars, seed, engine, structures) = (
            self.vars.as_mut_ptr(),
            self.seed,
            &self.engine,
            &self.structures[..],
        );
        let stopped;
        (stopped, self.seed) = with_api(h, |api| {
            let mut env = Env::new(api, vars, seed, structures);
            match engine {
                // SAFETY: `x64` made this entry with this signature; `env`,
                // the variables, the API table and the host outlive the call.
                Engine::Machine(code, _) => unsafe {
                    let f: EntryFn = std::mem::transmute(code.at(entry));
                    f(&mut env, args.as_ptr());
                },
                Engine::Walk(entries) => {
                    let (e, n) = &entries[entry];
                    interp::run(e, &mut env, &args[..*n]);
                }
            }
            (env.stopped != 0, env.seed)
        });
        if stopped && !self.warned {
            self.warned = true;
            h.lines.push(format!(
                "add-on {}: too much work in one event, it was cut short",
                self.name
            ));
        }
    }

    /// What it became: so many bytes of x86-64, or entries to walk.
    pub fn what(&self) -> String {
        match &self.engine {
            Engine::Machine(_, size) => format!("{size} bytes of x86-64"),
            Engine::Walk(e) => format!("{} entries for the interpreter", e.len()),
        }
    }

    fn fire(&mut self, h: &mut Host, when: Trigger, args: [i32; MAX_ARGS]) {
        for i in 0..self.on.len() {
            if self.on[i].0 == when {
                self.run(h, self.on[i].1, args);
            }
        }
    }

    /// Its variables: name and value.
    pub fn variables(&self) -> impl Iterator<Item = (&str, i32)> {
        self.var_names
            .iter()
            .map(String::as_str)
            .zip(self.vars.iter().copied())
    }

    /// Gives a variable the value it had when the world was saved. One the
    /// add-on no longer has, or a value that is not a number, is ignored.
    pub fn restore(&mut self, name: Option<&str>, value: Option<&str>) {
        let at = self.var_names.iter().position(|n| Some(n.as_str()) == name);
        if let (Some(k), Some(Ok(v))) = (at, value.map(str::parse)) {
            self.vars[k] = v;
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

    /// Whether some structure of it appears in new land.
    pub fn settles(&self) -> bool {
        self.structures.iter().any(|s| s.appears.is_some())
    }

    /// Puts its structures in a new column, in one out of so many. Which and
    /// where depends only on the world: it is the same every time.
    pub fn settle(&self, h: &mut Host, (cx, cz): (i32, i32)) {
        use kbx_voxel::noise::hash3;
        for (k, s) in self.structures.iter().enumerate() {
            let Some((on, one_in)) = &s.appears else {
                continue;
            };
            let name = self
                .name
                .bytes()
                .chain(s.name.bytes())
                .fold(k as u32, |a, b| a.wrapping_mul(31).wrapping_add(b as u32));
            let seed = h.world.generator.seed ^ name;
            if hash3(cx, 0, cz, seed) % one_in != 0 {
                continue;
            }
            // The flattest of a few places.
            let corners = [[-3, -3], [3, -3], [-3, 3], [3, 3], [0, 0]];
            let place = (1..9).filter_map(|n| {
                let r = hash3(cx, n, cz, seed);
                let (x, z) = (cx * 16 + (r & 15) as i32, cz * 16 + (r >> 4 & 15) as i32);
                let ys: Vec<i32> = corners
                    .iter()
                    .filter_map(|c| h.world.surface_y(x + c[0], z + c[1]))
                    .collect();
                let (low, high) = (*ys.iter().min()?, *ys.iter().max()?);
                let y = h.world.surface_y(x, z)?;
                let dry = !block::is_water(h.world.get_block(x, y + 1, z));
                (ys.len() == 5
                    && high - low <= 3
                    && dry
                    && on.contains(&h.world.get_block(x, y, z)))
                .then_some((high - low, [x, y, z], (r >> 8) as i32 & 3))
            });
            let Some((_, [x, y, z], turn)) = place.min_by_key(|p| p.0) else {
                continue;
            };
            for ([dx, dy, dz], b) in s.turned(turn) {
                let p = [x + dx, y + 1 + dy, z + dz];
                h.world.set_block(p[0], p[1], p[2], b);
                // Its lowest layer stands on something.
                let mut under = p[1] - 1;
                while dy == 0
                    && b != block::AIR
                    && under > p[1] - 6
                    && !block::is_solid(h.world.get_block(p[0], under, p[2]))
                {
                    h.world.set_block(p[0], under, p[2], b);
                    under -= 1;
                }
            }
        }
    }

    pub fn tick(&mut self, h: &mut Host, dt: f32) {
        let now = [(0.0..0.5).contains(&*h.time), h.weather.raining()];
        if let Some([day, rain]) = self.sky.replace(now) {
            if day != now[0] {
                self.fire(
                    h,
                    if now[0] { Trigger::Dawn } else { Trigger::Dusk },
                    [0; MAX_ARGS],
                );
            }
            if rain != now[1] {
                self.fire(
                    h,
                    if now[1] {
                        Trigger::Rain
                    } else {
                        Trigger::Clear
                    },
                    [0; MAX_ARGS],
                );
            }
        }
        for i in 0..self.on.len() {
            let (Trigger::Every(period), entry, since) = &mut self.on[i] else {
                continue;
            };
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
        let Some(c) = self.commands.iter().find(|c| c.name == name) else {
            return false;
        };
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
            h.lines
                .push(format!("usage: /{name}{names} (whole numbers)"));
        }
        true
    }
}

/// Reads, checks and compiles add-ons: (name of the file, text, language)
/// each, with what came of it. Their blocks get ids from `palette` (the
/// world's) and are registered before anything is compiled, so that every
/// add-on can use every block by name.
pub fn compile_all(
    files: Vec<(String, String, Language)>,
    palette: &mut Palette,
) -> Vec<(String, Result<Addon, String>)> {
    let at = |name: &str, text: &str, e: value::Error| {
        let (line, column) = value::position(text, e.at);
        format!("{name}:{line}:{column}: {}", e.what)
    };
    // 1. Read, and take the blocks.
    let mut read = Vec::new();
    for (name, text, language) in files {
        let parse = match language {
            Language::Yaml => yaml::parse,
            Language::Toml => toml::parse,
        };
        let r = parse(&text)
            .and_then(|v| Ok((ir::blocks(&v)?, v)))
            .map_err(|e| at(&name, &text, e));
        // Creatures are read after every block is known: they live on them.
        read.push((name, text, r));
    }
    // 2. Ids and registration; a name taken twice stops the second add-on.
    let mut taken: Vec<String> = Vec::new();
    let mut creatures: Vec<String> = Vec::new();
    for (name, text, r) in &mut read {
        let Ok((defs, _)) = r else { continue };
        let clash = defs
            .iter()
            .find(|d| taken.contains(&d.name))
            .map(|d| (d.at, d.name.clone()));
        if let Some((pos, block)) = clash {
            *r = Err(at(
                name,
                text,
                value::Error {
                    at: pos,
                    what: format!("another add-on already has a block \"{block}\""),
                },
            ));
            continue;
        }
        for d in defs.iter() {
            let Some(id) = palette.assign(&d.name, d.behaviour) else {
                *r = Err(at(
                    name,
                    text,
                    value::Error {
                        at: d.at,
                        what: "too many blocks of this kind in this world".into(),
                    },
                ));
                break;
            };
            taken.push(d.name.clone());
            let custom = Custom {
                name: d.name.clone(),
                sounds_like: d.sounds_like,
                drops: Some(id),
                faces: d.faces.clone(),
            };
            kbx_voxel::custom::register(id, custom);
        }
    }
    // Drops may name blocks of any add-on: only now are they all known.
    for (name, text, r) in &mut read {
        let Ok((defs, _)) = r else { continue };
        for d in defs.iter() {
            let Some(id) = kbx_voxel::custom::find(&d.name) else {
                continue;
            };
            let drops = match &d.drops {
                Drops::Itself => Some(id),
                Drops::Nothing => None,
                Drops::Named(pos, other) => {
                    match block::named(other).filter(|&b| kbx_voxel::custom::is_item(b)) {
                        Some(b) => Some(b),
                        None => {
                            *r = Err(at(
                                name,
                                text,
                                value::Error {
                                    at: *pos,
                                    what: format!("\"{other}\" is not a block that can be held"),
                                },
                            ));
                            break;
                        }
                    }
                }
            };
            let mut c = kbx_voxel::custom::get(id).unwrap().clone();
            c.drops = drops;
            kbx_voxel::custom::register(id, c);
        }
    }
    palette.register_missing();
    // Creatures, which may stand on the blocks of any add-on.
    for (name, text, r) in &mut read {
        let Ok((_, v)) = r else { continue };
        let defs = match ir::creatures(v) {
            Ok(d) => d,
            Err(e) => {
                *r = Err(at(name, text, e));
                continue;
            }
        };
        for mut d in defs {
            if creatures.contains(&d.species.name) {
                *r = Err(at(
                    name,
                    text,
                    value::Error {
                        at: d.at,
                        what: format!(
                            "another add-on already has a creature \"{}\"",
                            d.species.name
                        ),
                    },
                ));
                break;
            }
            // Textures get their ids now: parts said which of theirs.
            let mut ids = Vec::new();
            for t in &d.textures {
                match kbx_voxel::custom::texture_id(t) {
                    Some(id) => {
                        kbx_voxel::custom::register_texture(id, *t);
                        ids.push(id);
                    }
                    None => break,
                }
            }
            if ids.len() < d.textures.len() {
                *r = Err(at(
                    name,
                    text,
                    value::Error {
                        at: d.at,
                        what: "there is no room for more creature textures".into(),
                    },
                ));
                break;
            }
            for p in &mut d.species.parts {
                p.texture = ids[p.texture as usize];
                p.face = p.face.map(|f| ids[f as usize]);
            }
            creatures.push(d.species.name.clone());
            if kbx_life::species::register(d.species).is_none() {
                *r = Err(at(
                    name,
                    text,
                    value::Error {
                        at: d.at,
                        what: "too many kinds of creatures".into(),
                    },
                ));
                break;
            }
        }
    }
    // 3. Compile.
    read.into_iter()
        .map(|(name, text, r)| {
            let mut r = r
                .and_then(|(_, v)| ir::load(&v).map_err(|e| at(&name, &text, e)))
                .and_then(Addon::build);
            if let Ok(a) = &mut r {
                a.file = name
                    .rsplit('/')
                    .next()
                    .unwrap_or("")
                    .replace(['\t', '\n'], " ");
            }
            (name, r)
        })
        .collect()
}

/// Compiles every add-on of `dir`, in name order. A wrong one is reported
/// in `lines` and skipped.
pub fn load(dir: &Path, palette: &mut Palette, lines: &mut Vec<String>) -> Vec<Addon> {
    let mut files: Vec<PathBuf> = std::fs::read_dir(dir)
        .map(|d| d.flatten().map(|e| e.path()).collect())
        .unwrap_or_default();
    files.retain(|p| Language::of(p).is_some());
    files.sort();
    let mut sources = Vec::new();
    for p in files {
        let name = p.display().to_string().replace('\\', "/");
        match std::fs::read_to_string(&p) {
            Ok(text) => sources.push((name, text, Language::of(&p).unwrap())),
            Err(e) => lines.push(format!("add-on not loaded: {name}: {e}")),
        }
    }
    let start = std::time::Instant::now();
    let mut out = Vec::new();
    for (name, r) in compile_all(sources, palette) {
        match r {
            Ok(a) => {
                println!("add-on compiled: {} ({name}): {}", a.name, a.what());
                out.push(a);
            }
            Err(e) => {
                eprintln!("add-on not loaded: {e}");
                lines.push(format!("add-on not loaded: {e}"));
            }
        }
    }
    if !out.is_empty() {
        println!("add-ons ready in {} us", start.elapsed().as_micros());
    }
    out
}

/// Compiles one file and says so; an error begins with `file:line:column`.
pub fn check(path: &Path) -> Result<Addon, String> {
    let name = path.display().to_string().replace('\\', "/");
    let language =
        Language::of(path).ok_or_else(|| format!("{name}: an add-on is a .yaml or .toml file"))?;
    let text = std::fs::read_to_string(path).map_err(|e| format!("{name}: {e}"))?;
    let start = std::time::Instant::now();
    let a = compile_all(
        vec![(name.clone(), text, language)],
        &mut Palette::default(),
    )
    .pop()
    .unwrap()
    .1?;
    let blocks = kbx_voxel::custom::all().len();
    println!(
        "add-on compiled: {} ({name}): {}, {blocks} blocks, in {} us",
        a.name,
        a.what(),
        start.elapsed().as_micros()
    );
    Ok(a)
}

/// The blocks of add-ons are registered for the whole process, as a world
/// opens once per run. Tests that register or look them up take turns.
#[cfg(test)]
pub(crate) fn blocks_lock() -> std::sync::MutexGuard<'static, ()> {
    static BLOCKS: std::sync::Mutex<()> = std::sync::Mutex::new(());
    BLOCKS.lock().unwrap_or_else(|e| e.into_inner())
}
