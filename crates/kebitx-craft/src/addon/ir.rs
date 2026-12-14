//! From what an add-on says to a small typed program: names are resolved and
//! every mistake is found here, before any code is made.

use kbx_life::species::{self, Motion, Part, Species};
use kbx_render::texture::{PATTERNS, pattern};
use kbx_voxel::block::{self, Block};
use kbx_voxel::custom::{Behaviour, CLEAR_TEXEL, Face, MAX_NAME};
use kbx_voxel::worldgen::Biome;

use super::value::{Error, Kind, Value, err};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Op {
    Add,
    Sub,
    Mul,
    Div,
    Mod,
    Eq,
    Ne,
    Lt,
    Le,
    Gt,
    Ge,
    And,
    Or,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Func {
    Block,
    Surface,
    Random,
    Min,
    Max,
    Abs,
    /// Player's block position on an axis.
    Player(u8),
    Hour,
    Raining,
    /// Of a place: 0 plains, 1 forest, 2 desert, 3 tundra.
    Biome,
    Target,
    TargetAt(u8),
}

#[derive(Clone, Debug, PartialEq)]
pub enum Expr {
    Const(i32),
    /// A variable of the add-on: kept while the world is open.
    Var(usize),
    /// An event's or command's value, or a loop counter.
    Local(usize),
    Bin(Op, Box<Expr>, Box<Expr>),
    Not(Box<Expr>),
    Neg(Box<Expr>),
    Call(Func, Vec<Expr>),
}

#[derive(Clone, Debug, PartialEq)]
pub enum Piece {
    Text(String),
    Number(Expr),
}

#[derive(Clone, Debug, PartialEq)]
pub enum Stmt {
    Set(usize, Expr),
    Say(Vec<Piece>),
    Place {
        block: Expr,
        at: [Expr; 3],
    },
    Give {
        block: Expr,
        count: Expr,
    },
    Spawn {
        kind: i32,
        at: [Expr; 2],
    },
    Sound(i32),
    Hour(Expr),
    Weather(bool),
    /// Structure + 256 * quarters of a turn, and where its middle goes.
    Build {
        what: Expr,
        at: [Expr; 3],
    },
    If(Expr, Vec<Stmt>, Vec<Stmt>),
    /// `counter` is the local that goes from 0 to `times` - 1.
    Repeat {
        times: Expr,
        counter: usize,
        body: Vec<Stmt>,
    },
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Trigger {
    Start,
    Broken,
    Placed,
    /// Seconds.
    Every(f32),
    /// The day or the night begins, it starts or stops raining.
    Dawn,
    Dusk,
    Rain,
    Clear,
}

/// Something built with blocks.
pub struct Structure {
    pub name: String,
    /// Where from its middle, at its lowest layer, and what.
    pub blocks: Vec<([i32; 3], Block)>,
    /// Appears by itself in new land: on these blocks, once in so many
    /// columns.
    pub appears: Option<(Vec<Block>, u32)>,
}

impl Structure {
    /// Its blocks, turned some quarters.
    pub fn turned(&self, quarters: i32) -> impl Iterator<Item = ([i32; 3], Block)> {
        self.blocks.iter().map(move |&([x, y, z], b)| {
            let (x, z) = match quarters.rem_euclid(4) {
                0 => (x, z),
                1 => (-z, x),
                2 => (-x, -z),
                _ => (z, -x),
            };
            ([x, y, z], b)
        })
    }
}

/// Code that runs on its own: its first locals are the event's values.
#[derive(Debug, PartialEq)]
pub struct Entry {
    pub locals: usize,
    pub body: Vec<Stmt>,
}

pub struct Command {
    pub name: String,
    /// Name and value if the player does not give one.
    pub args: Vec<(String, i32)>,
    pub entry: Entry,
}

pub struct Program {
    pub name: String,
    pub vars: Vec<(String, i32)>,
    /// Ingredients and result.
    pub recipes: Vec<(Vec<(Block, u16)>, (Block, u16))>,
    pub on: Vec<(Trigger, Entry)>,
    pub commands: Vec<Command>,
    pub structures: Vec<Structure>,
}

/// Most values an event carries: x, y, z, block; commands take as many.
pub const MAX_ARGS: usize = 4;
const MAX_VARS: usize = 256;
/// Most levels of nesting in an expression or of actions inside actions.
const MAX_DEPTH: usize = 40;
/// By index, the sounds of the mod API (`mods::SOUNDS`).
const SOUNDS: [&str; 11] = [
    "pickup",
    "click",
    "splash",
    "chat",
    "mossling",
    "dunehopper",
    "frosthorn",
    "glimmer",
    "skylark",
    "duskfox",
    "hushwing",
];
const _: () = assert!(SOUNDS.len() == crate::mods::SOUNDS.len());
const FUNCTIONS: [(&str, Func, usize); 7] = [
    ("biome", Func::Biome, 2),
    ("block", Func::Block, 3),
    ("surface", Func::Surface, 2),
    ("random", Func::Random, 1),
    ("min", Func::Min, 2),
    ("max", Func::Max, 2),
    ("abs", Func::Abs, 1),
];
const READINGS: [(&str, Func); 9] = [
    ("raining", Func::Raining),
    ("player.x", Func::Player(0)),
    ("player.y", Func::Player(1)),
    ("player.z", Func::Player(2)),
    ("hour", Func::Hour),
    ("target", Func::Target),
    ("target.x", Func::TargetAt(0)),
    ("target.y", Func::TargetAt(1)),
    ("target.z", Func::TargetAt(2)),
];

/// The blocks an add-on may name: those of the mod API and those of every
/// add-on (registered before any is compiled).
fn block_named(name: &str) -> Option<Block> {
    block::named(name)
}

/// Names that stand for a number: blocks, and what `biome` gives.
fn number_named(name: &str) -> Option<i32> {
    let biome = || {
        Biome::ALL
            .into_iter()
            .find(|b| b.name() == name)
            .map(|b| b as i32)
    };
    block_named(name).map(|b| b as i32).or_else(biome)
}

/// The `structures` of an add-on: layers from the ground up, each a drawing
/// of 1 character a block (rows are z, columns x).
fn structures(v: &Value) -> Result<Vec<Structure>, Error> {
    const MOST: usize = 8192;
    let mut out: Vec<Structure> = Vec::new();
    for (at, name, v) in object(v, &[])? {
        if out.len() >= 255 || name.is_empty() {
            return err(
                *at,
                "an add-on has at most 255 structures, each with a name",
            );
        }
        let f = object(v, &["blocks", "layers", "appears"])?;
        let mut legend: Vec<(char, Block)> = Vec::new();
        let named = |v: &Value| block_named(text(v)?).map_or_else(|| err(v.at, "not a block"), Ok);
        for (at, key, b) in object(need(v, f, "blocks")?, &[])? {
            let mut k = key.chars();
            let (Some(ch), None) = (k.next(), k.next()) else {
                return err(*at, "each block is drawn with one character");
            };
            legend.push((ch, named(b)?));
        }
        let layers = list(need(v, f, "layers")?)?;
        let mut cells: Vec<([i32; 3], Block)> = Vec::new();
        let (mut wide, mut deep) = (0, 0);
        for (y, l) in layers.iter().enumerate() {
            // (The end of a text block leaves an empty line.)
            for (z, row) in text(l)?.trim_end_matches('\n').lines().enumerate() {
                for (x, ch) in row.chars().enumerate().filter(|(_, ch)| *ch != ' ') {
                    let Some(&(_, b)) = legend.iter().find(|k| k.0 == ch) else {
                        return err(l.at, format!("the character '{ch}' is not in \"blocks\""));
                    };
                    cells.push(([x as i32, y as i32, z as i32], b));
                    (wide, deep) = (wide.max(x as i32), deep.max(z as i32));
                }
            }
        }
        if cells.is_empty() || cells.len() > MOST || wide > 47 || deep > 47 || layers.len() > 96 {
            return err(
                v.at,
                format!("a structure has 1 to {MOST} blocks, 48 wide, 48 deep and 96 high at most"),
            );
        }
        cells
            .iter_mut()
            .for_each(|c| (c.0[0], c.0[2]) = (c.0[0] - wide / 2, c.0[2] - deep / 2));
        let appears = match get(f, "appears") {
            None => None,
            Some(a) => {
                let af = object(a, &["on", "one_in"])?;
                let on = list(need(a, af, "on")?)?
                    .iter()
                    .map(named)
                    .collect::<Result<Vec<_>, _>>()?;
                let n = need(a, af, "one_in")?;
                match integer(n)? {
                    k @ 4..=1_000_000 => Some((on, k as u32)),
                    _ => return err(n.at, "\"one_in\" is a number of columns, from 4"),
                }
            }
        };
        out.push(Structure {
            name: name.clone(),
            blocks: cells,
            appears,
        });
    }
    Ok(out)
}

// ---- blocks ------------------------------------------------------------------

/// What breaking a block of an add-on gives.
pub enum Drops {
    Itself,
    Nothing,
    /// Another block, by name and where it was named.
    Named(usize, String),
}

pub struct BlockDef {
    pub at: usize,
    pub name: String,
    pub behaviour: Behaviour,
    pub sounds_like: Block,
    pub drops: Drops,
    pub faces: Box<[Face; 3]>,
}

const SOUND_OF: [(&str, Block); 7] = [
    ("stone", block::STONE),
    ("dirt", block::DIRT),
    ("sand", block::SAND),
    ("wood", block::PLANKS),
    ("glass", block::GLASS),
    ("leaves", block::LEAVES),
    ("snow", block::SNOW),
];

/// The `blocks` of an add-on (they get their ids before anything is
/// compiled, so that every add-on can use every block by name).
pub fn blocks(root: &Value) -> Result<Vec<BlockDef>, Error> {
    let Some(list) = (match &root.kind {
        Kind::Object(f) => get(f, "blocks"),
        _ => None,
    }) else {
        return Ok(Vec::new());
    };
    let mut out: Vec<BlockDef> = Vec::new();
    for (at, name, v) in object(list, &[])? {
        let valid = !name.is_empty()
            && name.len() <= MAX_NAME
            && name
                .bytes()
                .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_');
        if !valid {
            return err(
                *at,
                format!("a block's name has 1 to {MAX_NAME} of a-z, 0-9 and _"),
            );
        }
        if (0..=255).any(|b| block::is_own(b) && block::name(b) == name)
            || ["x", "y", "z"].contains(&name.as_str())
        {
            return err(*at, format!("\"{name}\" is already a block of the game"));
        }
        let f = object(v, &["texture", "light", "clear", "falls", "sound", "drops"])?;
        let flag = |k: &str| match get(f, k).map(|v| &v.kind) {
            None | Some(Kind::Bool(false)) => Ok(false),
            Some(Kind::Bool(true)) => Ok(true),
            _ => err(get(f, k).unwrap().at, format!("\"{k}\" is true or false")),
        };
        let light = get(f, "light")
            .map(|v| {
                integer(v).and_then(|l| {
                    if (0..=15).contains(&l) {
                        Ok(l)
                    } else {
                        err(v.at, "light goes from 0 to 15")
                    }
                })
            })
            .transpose()?;
        let behaviour = match (light.filter(|&l| l > 0), flag("clear")?, flag("falls")?) {
            (None, false, false) => Behaviour::Solid,
            (Some(l), false, false) => Behaviour::Glowing(l as u8),
            (None, true, false) => Behaviour::Clear,
            (None, false, true) => Behaviour::Loose,
            _ => {
                return err(
                    v.at,
                    "a block may have one of light, clear or falls, not more",
                );
            }
        };
        let sounds_like = match get(f, "sound") {
            None => block::STONE,
            Some(s) => SOUND_OF[index_of(&SOUND_OF.map(|s| s.0), s, "sound of blocks")? as usize].1,
        };
        let drops = match get(f, "drops") {
            None => Drops::Itself,
            Some(Value {
                kind: Kind::Text(t),
                ..
            }) if t == "nothing" => Drops::Nothing,
            Some(Value {
                kind: Kind::Text(t),
                at,
            }) => Drops::Named(*at, t.clone()),
            Some(d) => return err(d.at, "\"drops\" is the name of a block, or nothing"),
        };
        let texture = need(v, f, "texture")?;
        let clear = behaviour == Behaviour::Clear;
        let seed = out.len() as i32 * 7919 + name.len() as i32;
        let faces = texture_of(texture, clear, seed)?;
        out.push(BlockDef {
            at: *at,
            name: name.clone(),
            behaviour,
            sounds_like,
            drops,
            faces: Box::new(faces),
        });
    }
    Ok(out)
}

/// A creature of an add-on: its kind, with the textures of its parts still
/// to get ids (parts point into `textures`).
pub struct CreatureDef {
    pub at: usize,
    pub species: Species,
    pub textures: Vec<[Face; 3]>,
}

const BEHAVIOURS: [&str; 5] = ["curious", "shy", "herd", "flying", "swimming"];
const VOICES: [&str; 7] = [
    "mossling",
    "dunehopper",
    "frosthorn",
    "glimmer",
    "skylark",
    "duskfox",
    "hushwing",
];
const MOTIONS: [&str; 5] = ["still", "leg", "wing", "head", "tail"];

fn number(v: &Value, range: std::ops::RangeInclusive<f64>) -> Result<f32, Error> {
    match v.kind {
        Kind::Number(n) if range.contains(&n) => Ok(n as f32),
        _ => err(
            v.at,
            format!(
                "expected a number from {} to {}",
                range.start(),
                range.end()
            ),
        ),
    }
}

/// The `creatures` of an add-on.
pub fn creatures(root: &Value) -> Result<Vec<CreatureDef>, Error> {
    let Some(all) = (match &root.kind {
        Kind::Object(f) => get(f, "creatures"),
        _ => None,
    }) else {
        return Ok(Vec::new());
    };
    let mut out = Vec::new();
    for (at, name, v) in object(all, &[])? {
        let valid = !name.is_empty()
            && name.len() <= MAX_NAME
            && name
                .bytes()
                .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_');
        if !valid {
            return err(
                *at,
                format!("a creature's name has 1 to {MAX_NAME} of a-z, 0-9 and _"),
            );
        }
        if species::all()[..species::GAME]
            .iter()
            .any(|s| s.name == *name)
        {
            return err(*at, format!("\"{name}\" is already a creature of the game"));
        }
        let f = object(
            v,
            &[
                "behaviour",
                "lives_on",
                "time",
                "voice",
                "glows",
                "speed",
                "parts",
            ],
        )?;
        let behaviour = species::Behaviour::ALL
            [index_of(&BEHAVIOURS, need(v, f, "behaviour")?, "behaviour")? as usize];
        // What it does not say, it takes from the game's creature of its ways.
        let mut s = behaviour.example().clone();
        s.parts.clear();
        let swims = behaviour == species::Behaviour::Swimming;
        (s.name, s.behaviour, s.night, s.glows) = (name.clone(), behaviour, false, false);
        s.lives_on = list(need(v, f, "lives_on")?)?
            .iter()
            .map(|b| {
                block_named(text(b)?)
                    .filter(|&k| k != block::AIR && block::is_water(k) == swims)
                    .map_or_else(
                        || {
                            err(
                                b.at,
                                if swims {
                                    "what swims lives on water"
                                } else {
                                    "not a block it can stand on"
                                },
                            )
                        },
                        Ok,
                    )
            })
            .collect::<Result<_, _>>()?;
        if s.lives_on.is_empty() {
            return err(v.at, "\"lives_on\" needs at least one block");
        }
        if let Some(t) = get(f, "time") {
            s.night = index_of(&["day", "night"], t, "time")? == 1;
        }
        if let Some(vo) = get(f, "voice") {
            s.voice = index_of(&VOICES, vo, "voice")? as u8;
        }
        if let Some(g) = get(f, "glows") {
            s.glows = matches!(g.kind, Kind::Bool(true));
        }
        if let Some(sp) = get(f, "speed") {
            s.walk = number(sp, 0.2..=8.0)?;
            s.run = s.run.max(s.walk * 2.5);
        }
        let mut textures: Vec<[Face; 3]> = Vec::new();
        let mut texture = |faces: [Face; 3]| -> u8 {
            let i = textures
                .iter()
                .position(|t| *t == faces)
                .unwrap_or_else(|| {
                    textures.push(faces);
                    textures.len() - 1
                });
            i as u8
        };
        let parts = list(need(v, f, "parts")?)?;
        if parts.is_empty() || parts.len() > 24 {
            return err(v.at, "a creature has 1 to 24 parts");
        }
        for (k, p) in parts.iter().enumerate() {
            let pf = object(p, &["at", "size", "texture", "face", "moves"])?;
            let xyz =
                |key: &str, range: std::ops::RangeInclusive<f64>| -> Result<[f32; 3], Error> {
                    let l = list(need(p, pf, key)?)?;
                    match l {
                        [x, y, z] => Ok([
                            number(x, range.clone())?,
                            number(y, range.clone())?,
                            number(z, range)?,
                        ]),
                        _ => err(need(p, pf, key)?.at, format!("\"{key}\" takes [x, y, z]")),
                    }
                };
            let faces = texture_of(need(p, pf, "texture")?, false, k as i32 * 31 + 7)?;
            let face = get(pf, "face")
                .map(|v| face(v, false, k as i32 * 31 + 8))
                .transpose()?;
            let motion = match get(pf, "moves") {
                None => Motion::Still,
                Some(m) => Motion::ALL[index_of(&MOTIONS, m, "way to move")? as usize],
            };
            s.parts.push(Part {
                at: xyz("at", -2.0..=3.0)?,
                size: xyz("size", 0.01..=3.0)?,
                texture: texture(faces),
                face: face.map(|f| texture([f; 3])),
                motion,
            });
        }
        if textures.len() > 8 {
            return err(v.at, "a creature has at most 8 different textures");
        }
        s.fit_to_parts();
        out.push(CreatureDef {
            at: *at,
            species: s,
            textures,
        });
    }
    Ok(out)
}

/// The textures of a block or a part: the same on every face, or `top`,
/// `side` and `bottom`.
fn texture_of(texture: &Value, clear: bool, seed: i32) -> Result<[Face; 3], Error> {
    Ok(match object(texture, &[]) {
        Ok(t) if get(t, "side").is_some() => {
            object(texture, &["top", "side", "bottom"])?;
            let side = face(need(texture, t, "side")?, clear, seed)?;
            let other = |k| get(t, k).map_or(Ok(side), |v| face(v, clear, seed + 1));
            [other("top")?, side, other("bottom")?]
        }
        _ => [face(texture, clear, seed)?; 3],
    })
}

/// `#rrggbb`.
fn color(v: &Value) -> Result<u32, Error> {
    match text(v)?
        .strip_prefix('#')
        .filter(|h| h.len() == 6)
        .and_then(|h| u32::from_str_radix(h, 16).ok())
    {
        Some(c) => Ok(c),
        None => err(v.at, "a colour is written #rrggbb, like #ff8000"),
    }
}

/// One face: a pattern and its colours, or 16 lines of 16 letters.
fn face(v: &Value, clear: bool, seed: i32) -> Result<Face, Error> {
    let f = object(v, &["pattern", "colors", "pixels"])?;
    if let Some(p) = get(f, "pixels") {
        let colors = need(v, f, "colors")?;
        let mut palette = Vec::new();
        for (at, key, c) in object(colors, &[])? {
            let mut k = key.chars();
            let (Some(ch), None) = (k.next(), k.next()) else {
                return err(*at, "each colour is named by one character");
            };
            let rgb = match &c.kind {
                Kind::Text(t) if t == "clear" && clear => CLEAR_TEXEL,
                Kind::Text(t) if t == "clear" => {
                    return err(c.at, "only blocks with \"clear: true\" may have holes");
                }
                _ => color(c)?,
            };
            palette.push((ch, rgb));
        }
        let rows: Vec<&str> = text(p)?
            .lines()
            .map(str::trim)
            .filter(|l| !l.is_empty())
            .collect();
        if rows.len() != 16 || rows.iter().any(|r| r.chars().count() != 16) {
            return err(p.at, "\"pixels\" are 16 lines of 16 characters");
        }
        let mut out = [0; 256];
        for (i, ch) in rows.iter().flat_map(|r| r.chars()).enumerate() {
            match palette.iter().find(|p| p.0 == ch) {
                Some(&(_, c)) => out[i] = c,
                None => {
                    return err(
                        p.at,
                        format!("the character '{ch}' has no colour in \"colors\""),
                    );
                }
            }
        }
        return Ok(out);
    }
    object(v, &["pattern", "colors"])?;
    let (p, colors) = (need(v, f, "pattern")?, need(v, f, "colors")?);
    let colors: Vec<u32> = match &colors.kind {
        Kind::List(l) => l.iter().map(color).collect::<Result<_, _>>()?,
        _ => vec![color(colors)?],
    };
    let name = text(p)?;
    match PATTERNS.iter().find(|q| q.0 == name) {
        None => err(
            p.at,
            format!(
                "there is no pattern \"{name}\": use {}",
                PATTERNS.map(|q| q.0).join(", ")
            ),
        ),
        Some(&(_, n)) if n != colors.len() => err(
            v.at,
            format!(
                "the pattern \"{name}\" takes {n} colour{}",
                if n == 1 { "" } else { "s" }
            ),
        ),
        Some(_) => Ok(pattern(name, &colors, seed).expect("checked above")),
    }
}

fn index_of(list: &[&str], v: &Value, what: &str) -> Result<i32, Error> {
    let name = text(v)?;
    match list.iter().position(|n| *n == name) {
        Some(i) => Ok(i as i32),
        None => err(
            v.at,
            format!("\"{name}\" is not a {what}: use {}", list.join(", ")),
        ),
    }
}

// ---- shapes -----------------------------------------------------------------

type Fields<'a> = &'a [(usize, String, Value)];

fn object<'a>(v: &'a Value, allowed: &[&str]) -> Result<Fields<'a>, Error> {
    let Kind::Object(f) = &v.kind else {
        return err(v.at, format!("expected fields, found {}", v.kind.name()));
    };
    match f
        .iter()
        .find(|f| !allowed.is_empty() && !allowed.contains(&f.1.as_str()))
    {
        Some((at, name, _)) => err(
            *at,
            format!("unknown field \"{name}\": expected {}", allowed.join(", ")),
        ),
        None => Ok(f),
    }
}

fn list(v: &Value) -> Result<&[Value], Error> {
    match &v.kind {
        Kind::List(l) => Ok(l),
        k => err(v.at, format!("expected a list, found {}", k.name())),
    }
}

fn text(v: &Value) -> Result<&str, Error> {
    match &v.kind {
        Kind::Text(t) => Ok(t),
        k => err(v.at, format!("expected a text, found {}", k.name())),
    }
}

fn integer(v: &Value) -> Result<i32, Error> {
    match v.kind {
        Kind::Number(n) if n == n.trunc() && n.abs() <= i32::MAX as f64 => Ok(n as i32),
        _ => err(v.at, "expected a whole number"),
    }
}

fn get<'a>(f: Fields<'a>, name: &str) -> Option<&'a Value> {
    f.iter().find(|f| f.1 == name).map(|f| &f.2)
}

fn need<'a>(v: &Value, f: Fields<'a>, name: &str) -> Result<&'a Value, Error> {
    get(f, name).map_or_else(|| err(v.at, format!("\"{name}\" is missing")), Ok)
}

// ---- the add-on --------------------------------------------------------------

/// Checks an add-on already read from its file.
pub fn load(root: &Value) -> Result<Program, Error> {
    let f = object(
        root,
        &[
            "name",
            "format",
            "vars",
            "recipes",
            "commands",
            "on",
            "blocks",
            "creatures",
            "structures",
        ],
    )?;
    let format = need(root, f, "format")?;
    if integer(format)? != 1 {
        return err(format.at, "this game reads format 1");
    }
    let name = need(root, f, "name")?;
    let structures = get(f, "structures").map_or(Ok(Vec::new()), structures)?;
    let names = structures.iter().map(|s| s.name.clone()).collect();
    let mut c = Compiler {
        vars: Vec::new(),
        locals: Vec::new(),
        most: 0,
        structures: names,
    };
    let mut p = Program {
        name: kbx_net::protocol::clean_chat(text(name)?)
            .map_or_else(|| err(name.at, "the name is empty"), Ok)?,
        vars: Vec::new(),
        recipes: Vec::new(),
        on: Vec::new(),
        commands: Vec::new(),
        structures,
    };
    if let Some(v) = get(f, "vars") {
        for (at, name, v) in object(v, &[])? {
            c.declare(*at, name)?;
            p.vars.push((name.clone(), integer(v)?));
            c.vars.push(name.clone());
        }
        if p.vars.len() > MAX_VARS {
            return err(v.at, format!("too many variables (the most is {MAX_VARS})"));
        }
    }
    for r in get(f, "recipes").map_or(Ok(&[][..]), list)? {
        let rf = object(r, &["in", "out"])?;
        let stacks = |v: &Value| -> Result<Vec<(Block, u16)>, Error> {
            object(v, &[])?
                .iter()
                .map(|(at, name, n)| match (block_named(name), integer(n)?) {
                    (None | Some(block::AIR | block::WATER), _) => {
                        err(*at, format!("\"{name}\" is not an item"))
                    }
                    (Some(b), n @ 1..=64) => Ok((b, n as u16)),
                    _ => err(n.at, "expected an amount from 1 to 64"),
                })
                .collect()
        };
        let (inputs, out) = (need(r, rf, "in")?, need(r, rf, "out")?);
        match (stacks(inputs)?, &stacks(out)?[..]) {
            (i, _) if i.is_empty() || i.len() > 3 => {
                return err(inputs.at, "a recipe takes 1 to 3 ingredients");
            }
            (i, &[o]) => p.recipes.push((i, o)),
            _ => return err(out.at, "a recipe gives exactly one thing"),
        }
    }
    if let Some(v) = get(f, "commands") {
        for (at, name, v) in object(v, &[])? {
            if name.is_empty()
                || !name
                    .bytes()
                    .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_')
            {
                return err(*at, "a command's name has only a-z, 0-9 and _ (no /)");
            }
            let cf = object(v, &["args", "do"])?;
            let mut args = Vec::new();
            if let Some(a) = get(cf, "args") {
                for (at, name, v) in object(a, &[])? {
                    c.declare(*at, name)?;
                    args.push((name.clone(), integer(v)?));
                }
                if args.len() > MAX_ARGS {
                    return err(a.at, format!("too many values (the most is {MAX_ARGS})"));
                }
            }
            let names: Vec<&str> = args.iter().map(|a| a.0.as_str()).collect();
            let entry = c.entry(&names, None, need(v, cf, "do")?)?;
            p.commands.push(Command {
                name: name.clone(),
                args,
                entry,
            });
        }
    }
    for h in get(f, "on").map_or(Ok(&[][..]), list)? {
        let hf = object(h, &["event", "every", "if", "do"])?;
        let here: &[&str] = &["x", "y", "z", "block"];
        let (trigger, names) = match (get(hf, "event"), get(hf, "every")) {
            (Some(e), None) => match text(e)? {
                "start" => (Trigger::Start, &[][..]),
                "broken" => (Trigger::Broken, here),
                "placed" => (Trigger::Placed, here),
                "dawn" => (Trigger::Dawn, &[][..]),
                "dusk" => (Trigger::Dusk, &[][..]),
                "rain" => (Trigger::Rain, &[][..]),
                "clear" => (Trigger::Clear, &[][..]),
                other => {
                    return err(
                        e.at,
                        format!(
                            "\"{other}\" is not an event: use start, broken, placed, dawn, dusk, rain or clear"
                        ),
                    );
                }
            },
            (None, Some(s)) => match s.kind {
                Kind::Number(n) if (0.05..=86_400.0).contains(&n) => {
                    (Trigger::Every(n as f32), &[][..])
                }
                _ => return err(s.at, "\"every\" takes seconds, from 0.05 to 86400"),
            },
            _ => {
                return err(
                    h.at,
                    "each entry of \"on\" needs either \"event\" or \"every\"",
                );
            }
        };
        p.on.push((trigger, c.entry(names, get(hf, "if"), need(h, hf, "do")?)?));
    }
    Ok(p)
}

struct Compiler {
    vars: Vec<String>,
    locals: Vec<String>,
    most: usize,
    structures: Vec<String>,
}

impl Compiler {
    /// Checks that a new name is valid and free.
    fn declare(&self, at: usize, name: &str) -> Result<(), Error> {
        let mut chars = name.chars();
        let valid = chars
            .next()
            .is_some_and(|c| c.is_ascii_alphabetic() || c == '_')
            && chars.all(|c| c.is_ascii_alphanumeric() || c == '_');
        if !valid {
            return err(
                at,
                format!("\"{name}\" is not a valid name: use letters, digits and _"),
            );
        }
        let taken = READINGS.iter().any(|r| r.0 == name)
            || FUNCTIONS.iter().any(|f| f.0 == name)
            || ["x", "y", "z"].contains(&name)
            || number_named(name).is_some();
        if taken || self.vars.iter().chain(&self.locals).any(|v| v == name) {
            return err(at, format!("the name \"{name}\" is already taken"));
        }
        Ok(())
    }

    fn entry(
        &mut self,
        names: &[&str],
        condition: Option<&Value>,
        body: &Value,
    ) -> Result<Entry, Error> {
        self.locals = names.iter().map(|n| n.to_string()).collect();
        self.most = names.len();
        let test = condition.map(|v| self.expr(v)).transpose()?;
        let mut body = self.actions(body, 0)?;
        if let Some(t) = test {
            body = vec![Stmt::If(t, body, Vec::new())];
        }
        self.locals.clear();
        Ok(Entry {
            locals: self.most,
            body,
        })
    }

    /// A list of actions, or just one.
    fn actions(&mut self, v: &Value, depth: usize) -> Result<Vec<Stmt>, Error> {
        if depth > MAX_DEPTH {
            return err(v.at, "too many actions inside actions");
        }
        match &v.kind {
            Kind::List(l) => l.iter().map(|a| self.action(a, depth)).collect(),
            _ => Ok(vec![self.action(v, depth)?]),
        }
    }

    fn action(&mut self, v: &Value, depth: usize) -> Result<Stmt, Error> {
        if let Kind::Text(t) = &v.kind {
            return self.assignment(v.at, t);
        }
        const ACTIONS: &str = "say, place, build, give, spawn, sound, hour, weather, if, repeat, or a text like \"count = count + 1\"";
        let Kind::Object(f) = &v.kind else {
            return err(v.at, format!("expected an action ({ACTIONS})"));
        };
        let verbs = [
            "say", "place", "build", "give", "spawn", "sound", "hour", "weather", "if", "repeat",
        ];
        let Some((_, verb, arg)) = f.iter().find(|f| verbs.contains(&f.1.as_str())) else {
            return err(v.at, format!("no action here: use {ACTIONS}"));
        };
        let fields = |names: &[&str]| object(v, names).map(|_| ());
        Ok(match verb.as_str() {
            "say" => {
                fields(&["say"])?;
                Stmt::Say(self.pieces(arg)?)
            }
            "place" => {
                fields(&["place", "at"])?;
                Stmt::Place {
                    at: self.place_at(v, f)?,
                    block: self.expr(arg)?,
                }
            }
            "build" => {
                fields(&["build", "at", "turn"])?;
                let name = text(arg)?;
                let Some(k) = self.structures.iter().position(|s| s == name) else {
                    return err(
                        arg.at,
                        format!("there is no structure \"{name}\" in this add-on"),
                    );
                };
                let turn = get(f, "turn").map_or(Ok(Expr::Const(0)), |t| self.expr(t))?;
                let quarters = binary(
                    Op::Mul,
                    binary(Op::Mod, turn, Expr::Const(4)),
                    Expr::Const(256),
                );
                Stmt::Build {
                    what: binary(Op::Add, quarters, Expr::Const(k as i32)),
                    at: self.place_at(v, f)?,
                }
            }
            "weather" => {
                fields(&["weather"])?;
                Stmt::Weather(index_of(&["clear", "rain"], arg, "weather")? == 1)
            }
            "give" => {
                fields(&["give", "count"])?;
                let count = get(f, "count").map_or(Ok(Expr::Const(1)), |n| self.expr(n))?;
                Stmt::Give {
                    block: self.expr(arg)?,
                    count,
                }
            }
            "spawn" => {
                fields(&["spawn", "at"])?;
                let name = text(arg)?;
                let Some(kind) = species::find(name) else {
                    let all: Vec<String> = species::all().iter().map(|s| s.name.clone()).collect();
                    return err(
                        arg.at,
                        format!("\"{name}\" is not a creature: use {}", all.join(", ")),
                    );
                };
                let kind = kind as i32;
                Stmt::Spawn {
                    kind,
                    at: self.place_at(v, f)?,
                }
            }
            "sound" => {
                fields(&["sound"])?;
                Stmt::Sound(index_of(&SOUNDS, arg, "sound")?)
            }
            "hour" => {
                fields(&["hour"])?;
                Stmt::Hour(self.expr(arg)?)
            }
            "if" => {
                fields(&["if", "then", "else"])?;
                let test = self.expr(arg)?;
                let then = self.actions(need(v, f, "then")?, depth + 1)?;
                let other =
                    get(f, "else").map_or(Ok(Vec::new()), |o| self.actions(o, depth + 1))?;
                Stmt::If(test, then, other)
            }
            _ => {
                fields(&["repeat", "as", "do"])?;
                let times = self.expr(arg)?;
                // The counter exists only inside; unnamed, it gets a name
                // nobody can write.
                let name = match get(f, "as") {
                    Some(n) => {
                        self.declare(n.at, text(n)?)?;
                        text(n)?.to_string()
                    }
                    None => String::new(),
                };
                self.locals.push(name);
                self.most = self.most.max(self.locals.len());
                let body = self.actions(need(v, f, "do")?, depth + 1);
                self.locals.pop();
                Stmt::Repeat {
                    times,
                    counter: self.locals.len(),
                    body: body?,
                }
            }
        })
    }

    fn place_at<const N: usize>(&self, v: &Value, f: Fields) -> Result<[Expr; N], Error> {
        let at = need(v, f, "at")?;
        let l = list(at)?;
        if l.len() != N {
            return err(
                at.at,
                if N == 3 {
                    "\"at\" takes [x, y, z]"
                } else {
                    "\"at\" takes [x, z]"
                },
            );
        }
        let all: Vec<Expr> = l.iter().map(|e| self.expr(e)).collect::<Result<_, _>>()?;
        Ok(all.try_into().unwrap())
    }

    /// `name = expression`, also `+=`, `-=`, `*=`.
    fn assignment(&self, at: usize, t: &str) -> Result<Stmt, Error> {
        let mut e = ExprReader {
            c: self,
            s: t,
            base: at,
            i: 0,
            depth: 0,
            links: 0,
        };
        let Token::Name(name) = e.next()? else {
            return err(at, "expected something like \"count = count + 1\"");
        };
        let Some(var) = self.vars.iter().position(|v| *v == name) else {
            return err(
                at,
                format!("\"{name}\" is not one of this add-on's \"vars\""),
            );
        };
        let op = match e.next()? {
            Token::Sign("=") => None,
            Token::Sign("+=") => Some(Op::Add),
            Token::Sign("-=") => Some(Op::Sub),
            Token::Sign("*=") => Some(Op::Mul),
            _ => return err(at, format!("expected = after \"{name}\"")),
        };
        let v = e.whole()?;
        Ok(Stmt::Set(
            var,
            match op {
                None => v,
                Some(op) => binary(op, Expr::Var(var), v),
            },
        ))
    }

    /// Text with `{expressions}`; `{{` and `}}` are plain braces.
    fn pieces(&self, v: &Value) -> Result<Vec<Piece>, Error> {
        let t = text(v)?;
        let (mut out, mut plain, mut i) = (Vec::new(), String::new(), 0);
        while let Some(c) = t[i..].chars().next() {
            let twice = t[i + c.len_utf8()..].starts_with(c);
            match c {
                '{' | '}' if twice => {
                    plain.push(c);
                    i += 2;
                }
                '{' => {
                    let Some(n) = t[i..].find('}') else {
                        return err(v.at + i, "this { has no }");
                    };
                    if !plain.is_empty() {
                        out.push(Piece::Text(std::mem::take(&mut plain)));
                    }
                    let inside = &t[i + 1..i + n];
                    out.push(Piece::Number(
                        ExprReader {
                            c: self,
                            s: inside,
                            base: v.at + i + 1,
                            i: 0,
                            depth: 0,
                            links: 0,
                        }
                        .whole()?,
                    ));
                    i += n + 1;
                }
                '}' => return err(v.at + i, "this } has no {"),
                _ => {
                    plain.push(c);
                    i += c.len_utf8();
                }
            }
        }
        if !plain.is_empty() {
            out.push(Piece::Text(plain));
        }
        Ok(out)
    }

    /// A number, or a text with an expression.
    fn expr(&self, v: &Value) -> Result<Expr, Error> {
        match &v.kind {
            Kind::Text(t) => ExprReader {
                c: self,
                s: t,
                base: v.at,
                i: 0,
                depth: 0,
                links: 0,
            }
            .whole(),
            Kind::Bool(b) => Ok(Expr::Const(*b as i32)),
            _ => integer(v)
                .map(Expr::Const)
                .or_else(|_| err(v.at, "expected a whole number or a text with an expression")),
        }
    }
}

// ---- expressions ---------------------------------------------------------------

#[derive(Debug, PartialEq)]
enum Token {
    Number(i32),
    Name(String),
    Sign(&'static str),
    End,
}

struct ExprReader<'a> {
    c: &'a Compiler,
    s: &'a str,
    /// Where `s` starts in the file.
    base: usize,
    i: usize,
    depth: usize,
    /// Operators so far: a long chain is a deep tree too.
    links: usize,
}

/// Binary operators, weakest first.
const LEVELS: [&[(&str, Op)]; 6] = [
    &[("||", Op::Or)],
    &[("&&", Op::And)],
    &[("==", Op::Eq), ("!=", Op::Ne)],
    &[("<=", Op::Le), (">=", Op::Ge), ("<", Op::Lt), (">", Op::Gt)],
    &[("+", Op::Add), ("-", Op::Sub)],
    &[("*", Op::Mul), ("/", Op::Div), ("%", Op::Mod)],
];

/// The value of `a op b`. Arithmetic wraps; division rounds so that the
/// remainder is never negative (what coordinates need), and dividing by 0
/// gives 0.
pub fn apply(op: Op, a: i32, b: i32) -> i32 {
    match op {
        Op::Add => a.wrapping_add(b),
        Op::Sub => a.wrapping_sub(b),
        Op::Mul => a.wrapping_mul(b),
        Op::Div => {
            if b == 0 {
                0
            } else {
                a.wrapping_div_euclid(b)
            }
        }
        Op::Mod => {
            if b == 0 {
                0
            } else {
                a.wrapping_rem_euclid(b)
            }
        }
        Op::Eq => (a == b) as i32,
        Op::Ne => (a != b) as i32,
        Op::Lt => (a < b) as i32,
        Op::Le => (a <= b) as i32,
        Op::Gt => (a > b) as i32,
        Op::Ge => (a >= b) as i32,
        Op::And => (a != 0 && b != 0) as i32,
        Op::Or => (a != 0 || b != 0) as i32,
    }
}

/// `a op b`, done now if both are known.
fn binary(op: Op, a: Expr, b: Expr) -> Expr {
    match (&a, &b) {
        (&Expr::Const(x), &Expr::Const(y)) => Expr::Const(apply(op, x, y)),
        _ => Expr::Bin(op, Box::new(a), Box::new(b)),
    }
}

impl ExprReader<'_> {
    fn fail<T>(&self, what: impl Into<String>) -> Result<T, Error> {
        err(self.base + self.i, what)
    }

    fn skip(&mut self) {
        self.i += self.s[self.i..].len() - self.s[self.i..].trim_start().len();
    }

    fn next(&mut self) -> Result<Token, Error> {
        self.skip();
        let rest = &self.s[self.i..];
        let Some(c) = rest.chars().next() else {
            return Ok(Token::End);
        };
        if c.is_ascii_digit() {
            let n = rest
                .find(|c: char| !c.is_ascii_digit())
                .unwrap_or(rest.len());
            let Ok(v) = rest[..n].parse() else {
                return self.fail("this number is too big");
            };
            self.i += n;
            return Ok(Token::Number(v));
        }
        if c.is_ascii_alphabetic() || c == '_' {
            let n = rest
                .find(|c: char| !c.is_ascii_alphanumeric() && c != '_' && c != '.')
                .unwrap_or(rest.len());
            self.i += n;
            return Ok(Token::Name(rest[..n].to_string()));
        }
        let signs = [
            "||", "&&", "==", "!=", "<=", ">=", "+=", "-=", "*=", "<", ">", "+", "-", "*", "/",
            "%", "!", "(", ")", ",", "=",
        ];
        match signs.into_iter().find(|s| rest.starts_with(s)) {
            Some(s) => {
                self.i += s.len();
                Ok(Token::Sign(s))
            }
            None => self.fail(format!("unexpected '{c}'")),
        }
    }

    /// Takes the sign if it comes next.
    fn take(&mut self, sign: &str) -> bool {
        self.skip();
        let found = self.s[self.i..].starts_with(sign);
        self.i += if found { sign.len() } else { 0 };
        found
    }

    /// An expression and nothing after it.
    fn whole(mut self) -> Result<Expr, Error> {
        let e = self.level(0)?;
        self.skip();
        if self.i < self.s.len() {
            return self.fail("expected an operator (to compare, use ==)");
        }
        Ok(e)
    }

    fn level(&mut self, l: usize) -> Result<Expr, Error> {
        let Some(ops) = LEVELS.get(l) else {
            return self.unary();
        };
        let mut a = self.level(l + 1)?;
        while let Some(&(_, op)) = ops.iter().find(|o| self.take(o.0)) {
            self.links += 1;
            if self.links > 500 {
                return self.fail("this expression is too long");
            }
            a = binary(op, a, self.level(l + 1)?);
        }
        Ok(a)
    }

    fn unary(&mut self) -> Result<Expr, Error> {
        self.depth += 1;
        if self.depth > MAX_DEPTH {
            return self.fail("this expression is too deep");
        }
        let start = self.i;
        let e = match self.next()? {
            Token::Number(n) => Expr::Const(n),
            Token::Sign("-") => match self.unary()? {
                Expr::Const(n) => Expr::Const(n.wrapping_neg()),
                e => Expr::Neg(Box::new(e)),
            },
            Token::Sign("!") => match self.unary()? {
                Expr::Const(n) => Expr::Const((n == 0) as i32),
                e => Expr::Not(Box::new(e)),
            },
            Token::Sign("(") => {
                let e = self.level(0)?;
                if !self.take(")") {
                    return self.fail("expected )");
                }
                e
            }
            Token::Name(n) if self.take("(") => {
                let Some(&(_, f, count)) = FUNCTIONS.iter().find(|f| f.0 == n) else {
                    self.i = start;
                    return self.fail(format!(
                        "there is no function \"{n}\": use {}",
                        FUNCTIONS.map(|f| f.0).join(", ")
                    ));
                };
                let mut args = Vec::new();
                for k in 0..count {
                    if k > 0 && !self.take(",") {
                        return self.fail(format!("{n} takes {count} values"));
                    }
                    args.push(self.level(0)?);
                }
                if !self.take(")") {
                    return self.fail(format!("expected ) ({n} takes {count})"));
                }
                Expr::Call(f, args)
            }
            Token::Name(n) => {
                let local = self.c.locals.iter().position(|l| *l == n).map(Expr::Local);
                let var = || self.c.vars.iter().position(|v| *v == n).map(Expr::Var);
                let reading = || {
                    READINGS
                        .iter()
                        .find(|r| r.0 == n)
                        .map(|r| Expr::Call(r.1, Vec::new()))
                };
                match local
                    .or_else(var)
                    .or_else(reading)
                    .or_else(|| number_named(&n).map(Expr::Const))
                {
                    Some(e) => e,
                    None => {
                        self.i = start;
                        self.skip();
                        return self.fail(format!("\"{n}\" is not known here"));
                    }
                }
            }
            _ => {
                self.i = start;
                self.skip();
                return self.fail("expected a value");
            }
        };
        self.depth -= 1;
        Ok(e)
    }
}

#[cfg(test)]
mod tests {
    use super::super::value::position;
    use super::super::yaml;
    use super::*;

    fn read(source: &str) -> Result<Program, Error> {
        load(&yaml::parse(source)?)
    }

    fn fails(source: &str) -> (usize, usize, String) {
        match read(source) {
            Ok(_) => panic!("accepted: {source}"),
            Err(e) => {
                let (l, c) = position(source, e.at);
                (l, c, e.what)
            }
        }
    }

    #[test]
    fn mistakes_are_placed_and_explained() {
        let with = |action: &str| {
            format!(
                "{{\"format\": 1, \"name\": \"t\", \"vars\": {{\"n\": 0}},\n\"on\": [{{\"event\": \"broken\", \"do\": {action}}}]}}"
            )
        };
        // ^ marks where the mistake must be reported.
        for (marked, words) in [
            (r#""n = ^m + 1""#, "\"m\" is not known"),
            (r#""^k = 1""#, "\"vars\""),
            (r#""n = (1 + 2^""#, "expected )"),
            (r#""n = block(1, 2^)""#, "block takes 3"),
            (r#""n = ^99999999999""#, "too big"),
            (r#"{"say": "a ^{n"}"#, "has no }"),
            (r#"{"sound": "^moo"}"#, "frosthorn"),
            (r#"^{"place": 1}"#, "\"at\" is missing"),
            (r#"{"place": 1, "at": ^[1, 2]}"#, "[x, y, z]"),
            (r#"^{"shout": 1}"#, "no action"),
            (r#"{"say": "a", "^to": 1}"#, "unknown field"),
            (r#"{"repeat": 3, "as": "^n", "do": []}"#, "already taken"),
            (r#""n = n ^= 1""#, "use =="),
        ] {
            let source = with(marked);
            let line = source.lines().nth(1).unwrap();
            let column = line.find('^').unwrap() + 1;
            let (l, c, what) = fails(&source.replace('^', ""));
            assert!(
                (l, c) == (2, column) && what.contains(words),
                "{marked}: {l}:{c} {what}"
            );
        }
        assert!(fails("{\"name\": \"t\"}").2.contains("format"));
        assert!(
            fails("{\"format\": 2, \"name\": \"t\"}")
                .2
                .contains("format 1")
        );
        assert!(
            fails("{\"format\": 1, \"name\": \"t\", \"vars\": {\"stone\": 1}}")
                .2
                .contains("taken")
        );
        assert!(read(&with(&format!("\"n = {}1\"", "(".repeat(50_000)))).is_err());
        assert!(read(&with(&format!("\"n = 1{}\"", " + n".repeat(50_000)))).is_err());
    }

    #[test]
    fn operators_bind_as_expected() {
        let c = Compiler {
            vars: vec!["n".into()],
            locals: vec![],
            most: 0,
            structures: vec![],
        };
        let e = |s: &str| {
            ExprReader {
                c: &c,
                s,
                base: 0,
                i: 0,
                depth: 0,
                links: 0,
            }
            .whole()
            .unwrap()
        };
        for (s, v) in [
            ("1 + 2 * 3", 7),
            ("(1 + 2) * 3", 9),
            ("10 - 4 - 3", 3),
            ("-7 % 5", 3),
            ("-7 / 5", -2),
            ("5 / 0", 0),
            ("1 < 2 && 3 >= 4 || !0", 1),
            ("2147483647 + 1", i32::MIN),
            ("grass == 3", 1),
            ("desert + tundra", 5),
        ] {
            assert_eq!(e(s), Expr::Const(v), "{s}");
        }
        assert_eq!(
            e("n - 1"),
            Expr::Bin(Op::Sub, Box::new(Expr::Var(0)), Box::new(Expr::Const(1)))
        );
    }
}
