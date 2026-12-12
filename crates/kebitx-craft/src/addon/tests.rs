//! The compiled code against an interpreter of the same programs, on random
//! programs and a fake game that records every call; then the example
//! add-ons in a real world.

use std::ffi::{CStr, c_char, c_void};
use std::path::{Path, PathBuf};

use super::ir::{Entry, Expr, Func, Op, Piece, Stmt, Structure, apply};
use super::run::{Env, FUEL};
use super::*;
use crate::inventory::Inventory;
use crate::mods::Api;
use kbx_life::fauna::{Herd, Kind};
use kbx_life::weather::Weather;
use kbx_math::Vec3;
use kbx_voxel::World;
use kbx_voxel::block::{AIR, GLASS, LAMP, SNOW, STONE};
use kbx_voxel::custom::Palette;

// ---- a fake game --------------------------------------------------------------

/// Answers with a hash of the question, and writes everything down.
#[derive(Default)]
struct Fake {
    calls: Vec<String>,
}

impl Fake {
    fn ask(&mut self, what: String) -> i32 {
        let h = what.bytes().fold(0x811C_9DC5u32, |h, b| {
            (h ^ b as u32).wrapping_mul(0x0100_0193)
        });
        self.calls.push(what);
        (h >> 7) as i32 % 200 - 60
    }
}

unsafe fn fake<'a>(c: *mut c_void) -> &'a mut Fake {
    unsafe { &mut *(c as *mut Fake) }
}

unsafe extern "C" fn log(c: *mut c_void, t: *const c_char) {
    let t = unsafe { CStr::from_ptr(t) }.to_str().unwrap().to_string();
    unsafe { fake(c) }.ask(format!("log {t}"));
}
unsafe extern "C" fn get_block(c: *mut c_void, x: i32, y: i32, z: i32) -> i32 {
    unsafe { fake(c) }.ask(format!("get {x} {y} {z}"))
}
unsafe extern "C" fn set_block(c: *mut c_void, x: i32, y: i32, z: i32, b: i32) -> i32 {
    unsafe { fake(c) }.ask(format!("set {x} {y} {z} {b}"))
}
unsafe extern "C" fn surface_y(c: *mut c_void, x: i32, z: i32) -> i32 {
    unsafe { fake(c) }.ask(format!("surface {x} {z}"))
}
unsafe extern "C" fn player_pos(c: *mut c_void, out: *mut f32) {
    unsafe { fake(c) }.ask("pos".into());
    unsafe { std::ptr::copy_nonoverlapping([-3.25f32, 71.999, 1e6].as_ptr(), out, 3) };
}
unsafe extern "C" fn player_dir(_: *mut c_void, _: *mut f32) {}
unsafe extern "C" fn player_target(c: *mut c_void, out: *mut i32) -> i32 {
    // Sometimes nothing is in sight: `out` stays as it was.
    let n = unsafe { fake(c) }.calls.len();
    unsafe { fake(c) }.ask("target".into());
    if n % 3 == 0 {
        return 0;
    }
    unsafe { std::ptr::copy_nonoverlapping([n as i32, -7, 12].as_ptr(), out, 3) };
    1
}
unsafe extern "C" fn give(c: *mut c_void, b: i32, n: i32) -> i32 {
    unsafe { fake(c) }.ask(format!("give {b} {n}"))
}
unsafe extern "C" fn get_time(c: *mut c_void) -> f32 {
    let n = unsafe { fake(c) }.calls.len();
    unsafe { fake(c) }.ask("time".into());
    (n % 97) as f32 / 97.0
}
unsafe extern "C" fn set_time(c: *mut c_void, t: f32) {
    unsafe { fake(c) }.ask(format!("set time {:08x}", t.to_bits()));
}
unsafe extern "C" fn spawn_mossling(_: *mut c_void, _: i32, _: i32) -> i32 {
    unreachable!()
}
unsafe extern "C" fn play_sound(c: *mut c_void, s: i32) {
    unsafe { fake(c) }.ask(format!("sound {s}"));
}
unsafe extern "C" fn spawn_creature(c: *mut c_void, k: i32, x: i32, z: i32) -> i32 {
    unsafe { fake(c) }.ask(format!("spawn {k} {x} {z}"))
}

unsafe extern "C" fn biome(c: *mut c_void, x: i32, z: i32) -> i32 {
    unsafe { fake(c) }.ask(format!("biome {x} {z}"))
}
unsafe extern "C" fn get_rain(c: *mut c_void) -> i32 {
    unsafe { fake(c) }.ask("rain".into()) & 1
}
unsafe extern "C" fn set_rain(c: *mut c_void, r: i32) {
    unsafe { fake(c) }.ask(format!("set rain {r}"));
}

/// Two small ones, for the random programs.
fn some_structures() -> Vec<Structure> {
    let s = |n: i32| Structure {
        name: n.to_string(),
        blocks: (0..n)
            .map(|k| ([k, k / 3, k % 3 - 1], (k % 4) as u8))
            .collect(),
        appears: None,
    };
    vec![s(7), s(40)]
}

fn fake_api(f: &mut Fake) -> Api {
    Api {
        version: 1,
        size: size_of::<Api>() as u32,
        ctx: f as *mut Fake as *mut c_void,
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
    }
}

// ---- the reference --------------------------------------------------------------

/// Runs a program directly. `Err` = out of fuel.
struct Interpreter<'a> {
    env: &'a mut Env,
    vars: &'a mut [i32],
    locals: Vec<i32>,
}

impl Interpreter<'_> {
    fn eval(&mut self, e: &Expr) -> i32 {
        let api = self.env.api;
        let env: *mut Env = self.env;
        match e {
            Expr::Const(v) => *v,
            Expr::Var(k) => self.vars[*k],
            Expr::Local(k) => self.locals[*k],
            Expr::Not(a) => (self.eval(a) == 0) as i32,
            Expr::Neg(a) => self.eval(a).wrapping_neg(),
            Expr::Bin(Op::And, a, b) => (self.eval(a) != 0 && self.eval(b) != 0) as i32,
            Expr::Bin(Op::Or, a, b) => (self.eval(a) != 0 || self.eval(b) != 0) as i32,
            Expr::Bin(op, a, b) => {
                let a = self.eval(a);
                apply(*op, a, self.eval(b))
            }
            Expr::Call(f, args) => {
                let v: Vec<i32> = args.iter().map(|a| self.eval(a)).collect();
                let (mut pos, mut target) = ([0f32; 3], [0i32; 3]);
                unsafe {
                    let ctx = (*api).ctx;
                    match f {
                        Func::Block => ((*api).get_block)(ctx, v[0], v[1], v[2]),
                        Func::Surface => ((*api).surface_y)(ctx, v[0], v[1]),
                        Func::Biome => ((*api).biome)(ctx, v[0], v[1]),
                        Func::Raining => ((*api).get_rain)(ctx),
                        Func::Random => ((*env).random)(env, v[0]),
                        Func::Min => v[0].min(v[1]),
                        Func::Max => v[0].max(v[1]),
                        Func::Abs => v[0].wrapping_abs(),
                        Func::Player(a) => {
                            ((*api).player_pos)(ctx, pos.as_mut_ptr());
                            pos[*a as usize].floor() as i32
                        }
                        Func::Hour => (((*api).get_time)(ctx) * 24.0 + 6.0) as i32 % 24,
                        Func::Target => ((*api).player_target)(ctx, target.as_mut_ptr()),
                        Func::TargetAt(a) => {
                            ((*api).player_target)(ctx, target.as_mut_ptr());
                            target[*a as usize]
                        }
                    }
                }
            }
        }
    }

    fn run(&mut self, body: &[Stmt]) -> Result<(), ()> {
        for s in body {
            let (api, env): (_, *mut Env) = (self.env.api, self.env);
            unsafe {
                let ctx = (*api).ctx;
                match s {
                    Stmt::Set(k, e) => self.vars[*k] = self.eval(e),
                    Stmt::Say(pieces) => {
                        for p in pieces {
                            match p {
                                Piece::Text(t) => ((*env).text)(env, t.as_ptr(), t.len() as u32),
                                Piece::Number(e) => {
                                    let n = self.eval(e);
                                    ((*env).number)(env, n);
                                }
                            }
                        }
                        ((*env).say)(env);
                    }
                    Stmt::Place {
                        block,
                        at: [x, y, z],
                    } => {
                        let (x, y, z) = (self.eval(x), self.eval(y), self.eval(z));
                        ((*api).set_block)(ctx, x, y, z, self.eval(block));
                    }
                    Stmt::Give { block, count } => {
                        let b = self.eval(block);
                        ((*api).give)(ctx, b, self.eval(count));
                    }
                    Stmt::Spawn { kind, at: [x, z] } => {
                        let x = self.eval(x);
                        ((*api).spawn_creature)(ctx, *kind, x, self.eval(z));
                    }
                    Stmt::Sound(n) => ((*api).play_sound)(ctx, *n),
                    Stmt::Weather(r) => ((*api).set_rain)(ctx, *r as i32),
                    Stmt::Build {
                        what,
                        at: [x, y, z],
                    } => {
                        let (w, x, y) = (self.eval(what), self.eval(x), self.eval(y));
                        let z = self.eval(z);
                        ((*env).build)(env, w, x, y, z);
                    }
                    Stmt::Hour(e) => {
                        ((*api).set_time)(ctx, self.eval(e).wrapping_sub(6) as f32 / 24.0)
                    }
                    Stmt::If(t, yes, no) => {
                        let body = if self.eval(t) != 0 { yes } else { no };
                        self.run(body)?;
                    }
                    Stmt::Repeat {
                        times,
                        counter,
                        body,
                    } => {
                        let n = self.eval(times);
                        self.locals[*counter] = 0;
                        while self.locals[*counter] < n {
                            self.env.fuel -= 1;
                            if self.env.fuel < 0 {
                                return Err(());
                            }
                            self.run(body)?;
                            self.locals[*counter] += 1;
                        }
                    }
                }
            }
        }
        Ok(())
    }
}

// ---- random programs ---------------------------------------------------------------

struct Rng(kbx_math::Rng);

impl Rng {
    fn n(&mut self, n: u64) -> u64 {
        self.0.below(n as u32) as u64
    }
}

const VARS: usize = 5;

fn expr(r: &mut Rng, depth: u64, locals: usize) -> Expr {
    const EDGES: [i32; 12] = [0, 1, -1, 2, -2, 7, 16, -16, 100, i32::MAX, i32::MIN, 255];
    let sub = |r: &mut Rng| Box::new(expr(r, depth - 1, locals));
    if depth == 0 || r.n(5) == 0 {
        return match r.n(3) {
            0 => Expr::Const(EDGES[r.n(12) as usize]),
            1 if locals > 0 => Expr::Local(r.n(locals as u64) as usize),
            _ => Expr::Var(r.n(VARS as u64) as usize),
        };
    }
    const OPS: [Op; 13] = [
        Op::Add,
        Op::Sub,
        Op::Mul,
        Op::Div,
        Op::Mod,
        Op::Eq,
        Op::Ne,
        Op::Lt,
        Op::Le,
        Op::Gt,
        Op::Ge,
        Op::And,
        Op::Or,
    ];
    match r.n(16) {
        0 => Expr::Not(sub(r)),
        1 => Expr::Neg(sub(r)),
        2..=4 => {
            let (f, n) = [
                (Func::Block, 3),
                (Func::Surface, 2),
                (Func::Random, 1),
                (Func::Min, 2),
                (Func::Max, 2),
                (Func::Abs, 1),
                (Func::Player(0), 0),
                (Func::Player(1), 0),
                (Func::Player(2), 0),
                (Func::Hour, 0),
                (Func::Target, 0),
                (Func::TargetAt(0), 0),
                (Func::TargetAt(2), 0),
                (Func::Biome, 2),
                (Func::Raining, 0),
            ][r.n(15) as usize];
            Expr::Call(f, (0..n).map(|_| *sub(r)).collect())
        }
        _ => Expr::Bin(OPS[r.n(13) as usize], sub(r), sub(r)),
    }
}

/// `locals` in scope; `most` grows with the loops.
fn body(r: &mut Rng, depth: u64, locals: usize, most: &mut usize) -> Vec<Stmt> {
    (0..1 + r.n(4))
        .map(|_| {
            let e = |r: &mut Rng| expr(r, 3, locals);
            match r.n(if depth == 0 { 10 } else { 13 }) {
                0 | 1 | 2 => Stmt::Set(r.n(VARS as u64) as usize, e(r)),
                3 => Stmt::Say(vec![
                    Piece::Text("ñ=".into()),
                    Piece::Number(e(r)),
                    Piece::Text("; ".into()),
                    Piece::Number(e(r)),
                ]),
                4 => Stmt::Place {
                    block: e(r),
                    at: [e(r), e(r), e(r)],
                },
                5 => Stmt::Give {
                    block: e(r),
                    count: e(r),
                },
                6 => Stmt::Spawn {
                    kind: r.n(4) as i32,
                    at: [e(r), e(r)],
                },
                7 => {
                    if r.n(2) == 0 {
                        Stmt::Sound(r.n(8) as i32)
                    } else {
                        Stmt::Hour(e(r))
                    }
                }
                8 => Stmt::Weather(r.n(2) == 0),
                9 => Stmt::Build {
                    what: Expr::Bin(
                        Op::Add,
                        Box::new(Expr::Const(r.n(3) as i32)),
                        Box::new(Expr::Const(256 * r.n(5) as i32)),
                    ),
                    at: [e(r), e(r), e(r)],
                },
                10 | 11 => {
                    let test = e(r);
                    let then = body(r, depth - 1, locals, most);
                    let other = if r.n(2) == 0 {
                        Vec::new()
                    } else {
                        body(r, depth - 1, locals, most)
                    };
                    Stmt::If(test, then, other)
                }
                _ => {
                    *most = (*most).max(locals + 1);
                    let times = if r.n(20) == 0 {
                        e(r)
                    } else {
                        Expr::Const(r.n(5) as i32)
                    };
                    Stmt::Repeat {
                        times,
                        counter: locals,
                        body: body(r, depth - 1, locals + 1, most),
                    }
                }
            }
        })
        .collect()
}

#[test]
fn compiled_code_matches_the_interpreter() {
    let mut r = Rng(kbx_math::Rng::new(0xD00D_F00D));
    let structures = some_structures();
    let (mut calls, mut cut) = (0, 0);
    for k in 0..4000 {
        let mut most = MAX_ARGS;
        let b = body(&mut r, 3, MAX_ARGS, &mut most);
        let program = Entry {
            locals: most,
            body: b,
        };
        let args = [r.n(50) as i32 - 25, i32::MIN, 3, r.n(16) as i32];
        let start: Vec<i32> = (0..VARS).map(|_| r.n(200) as i32 - 100).collect();

        let mut a = x64::Assembler::new();
        let first = a
            .entry(
                &Entry {
                    locals: 0,
                    body: vec![Stmt::Say(vec![Piece::Text("decoy".into())])],
                },
                0,
            )
            .unwrap();
        let at = a.entry(&program, MAX_ARGS).unwrap();
        assert!(first == 0 && at % 16 == 0);
        let code = Code::new(&a.finish()).unwrap();

        let (mut f1, mut f2) = (Fake::default(), Fake::default());
        let (mut v1, mut v2) = (start.clone(), start);
        let (api1, api2) = (fake_api(&mut f1), fake_api(&mut f2));
        let fuel = 20;
        let mut e1 = Env::new(&api1, v1.as_mut_ptr(), 77, &structures);
        e1.fuel = fuel;
        unsafe {
            std::mem::transmute::<*const c_void, EntryFn>(code.at(at))(&mut e1, args.as_ptr())
        };
        let mut e2 = Env::new(&api2, std::ptr::null_mut(), 77, &structures);
        e2.fuel = fuel;
        let mut locals = args.to_vec();
        locals.resize(most, 0);
        let stopped = Interpreter {
            env: &mut e2,
            vars: &mut v2,
            locals,
        }
        .run(&program.body)
        .is_err();
        // A line left half written does not count.
        assert_eq!(f1.calls, f2.calls, "program {k}: {program:?}");
        assert_eq!(
            (&v1, e1.fuel, e1.seed, e1.stopped != 0),
            (&v2, e2.fuel, e2.seed, stopped),
            "program {k}: {program:?}"
        );
        calls += f1.calls.len();
        cut += stopped as usize;
    }
    assert!(
        calls > 20_000 && cut > 10,
        "not exercised: {calls} calls, {cut} cut short"
    );
}

/// How fast the compiled code is, next to the interpreter:
/// `cargo test --release -p kebitx-craft addon_speed -- --ignored --nocapture`
#[test]
#[ignore]
fn addon_speed() {
    let source = r#"{ "format": 1, "name": "t", "vars": { "s": 0 }, "on": [ { "event": "start", "do":
        { "repeat": 99999, "as": "i", "do": { "if": "i % 3 == 0 && s < 1000000 || i * 7 > s", "then": "s += i / 2", "else": "s -= i + 1" } } } ] }"#;
    let p = ir::load(&yaml::parse(source).unwrap()).unwrap();
    let addon = Addon::compile(source, Language::Yaml).unwrap();
    let mut f = Fake::default();
    let api = fake_api(&mut f);
    let mut best = [f64::MAX; 2];
    let (mut v1, mut v2) = ([0], [0]);
    for _ in 0..50 {
        let t = std::time::Instant::now();
        let mut env = Env::new(&api, v1.as_mut_ptr(), 1, &[]);
        unsafe {
            std::mem::transmute::<*const c_void, EntryFn>(addon.code.at(addon.on[0].1))(
                &mut env,
                [0; 4].as_ptr(),
            )
        };
        best[0] = best[0].min(t.elapsed().as_secs_f64());
        let t = std::time::Instant::now();
        let mut env = Env::new(&api, std::ptr::null_mut(), 1, &[]);
        Interpreter {
            env: &mut env,
            vars: &mut v2,
            locals: vec![0; 1],
        }
        .run(&p.on[0].1.body)
        .unwrap();
        best[1] = best[1].min(t.elapsed().as_secs_f64());
    }
    assert_eq!(v1, v2);
    println!(
        "99999 turns: compiled {:.0} us, interpreted {:.0} us (x{:.1})",
        best[0] * 1e6,
        best[1] * 1e6,
        best[1] / best[0]
    );
}

// ---- the real game ------------------------------------------------------------------

#[test]
fn example_addons_play() {
    let _blocks = crate::addon::blocks_lock();
    let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../modding/addons");
    let mut errors = Vec::new();
    let mut palette = Palette::default();
    let mut list = load(&dir, &mut palette, &mut errors);
    assert_eq!(errors, [""; 0]);
    let names: Vec<&str> = list.iter().map(|a| a.name.as_str()).collect();
    assert_eq!(
        names,
        [
            "architect",
            "critters",
            "fireflies",
            "gems",
            "ruins",
            "treasure hunt",
            "winter crafts"
        ]
    );
    // The blocks of gems, each in the range of what it does.
    use kbx_voxel::block::{emission, falls, is_clear, named};
    let id = |n: &str| named(n).unwrap_or_else(|| panic!("no {n}"));
    assert!(emission(id("moonstone")) == 11 && is_clear(id("frost_glass")) && falls(id("gravel")));
    assert!(emission(id("ruby")) == 0 && !is_clear(id("ruby")) && !falls(id("ruby")));
    let frost = kbx_voxel::custom::get(id("frost_glass")).unwrap();
    assert!(frost.faces[1][0] == 0xE8F4FF && frost.faces[1][19] == kbx_voxel::custom::CLEAR_TEXEL);
    let textures = kbx_render::Textures::generate();
    let side = |b| {
        textures.get(kbx_render::Textures::index(
            b,
            kbx_render::texture::Slot::Side,
        ))[0]
    };
    assert!(
        side(id("frost_glass")) == 0xE8F4FF && side(id("ruby")) != side(200),
        "textures of add-on blocks"
    );
    // The same ids next time, whatever else changes.
    let again = Palette::parse(&palette.to_text());
    assert_eq!(again, palette);

    let mut world = World::new(1337, 2, None);
    world.headless = true;
    while world.stream(0, 0, 4).pending > 0 {
        std::thread::sleep(std::time::Duration::from_millis(2));
    }
    let ground = world.surface_y(8, 8).unwrap();
    let pos = Vec3::new(8.5, ground as f32 + 1.0, 8.5);
    let (mut inv, mut herd, mut time) = (Inventory::default(), Herd::new(1), 0.25f32);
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
    for a in &mut list {
        a.start(&mut h);
    }
    let [
        architect,
        critters,
        fireflies,
        gems,
        _ruins,
        treasure,
        winter,
    ] = &mut list[..]
    else {
        unreachable!()
    };
    // The creatures of critters: their own kinds, bodies and textures.
    use kbx_life::species;
    let (puff, bat) = (
        species::find("puffball").unwrap(),
        species::find("ember_bat").unwrap(),
    );
    let (p, b) = (species::get(puff).unwrap(), species::get(bat).unwrap());
    assert!(
        puff >= 4
            && bat >= 4
            && p.lives_on == [kbx_voxel::block::GRASS]
            && !p.night
            && b.night
            && b.glows
    );
    assert!(
        p.parts.len() == 4
            && p.parts
                .iter()
                .all(|q| kbx_voxel::custom::texture(q.texture).is_some())
    );
    assert!(
        p.parts[0]
            .face
            .is_some_and(|f| kbx_voxel::custom::texture(f).unwrap()[1][0] == 0xF0D8E8),
        "the face"
    );
    assert!(
        p.height > 0.8 && p.height < 0.9 && p.half_width > 0.3,
        "size from the parts: {} {}",
        p.height,
        p.half_width
    );
    assert!(gems.recipes.iter().any(|r| r.output.0 == id("moonstone")));

    // A tower of the asked height where the player looks, with a lamp on top.
    assert!(architect.command(&mut h, "/tower 6"));
    assert_eq!(h.world.get_block(10, ground + 1, 8), STONE, "wall");
    assert_eq!(h.world.get_block(8, ground + 3, 8), AIR, "hollow");
    assert_eq!(h.world.get_block(8, ground + 7, 8), LAMP, "lamp on top");
    assert!(!architect.command(&mut h, "/towers"));
    h.lines.clear();
    assert!(architect.command(&mut h, "/tower six"));
    assert_eq!(
        h.lines.pop().unwrap(),
        "usage: /tower [height] (whole numbers)"
    );

    // Glimmers only at night.
    fireflies.tick(&mut h, 60.0);
    assert!(h.herd.mobs.is_empty());
    *h.time = 0.75;
    for _ in 0..20 {
        fireflies.tick(&mut h, 60.0);
    }
    assert!(
        h.herd.mobs.len() > 3 && h.herd.mobs.iter().all(|m| m.kind == Kind::GLIMMER),
        "{} glimmers",
        h.herd.mobs.len()
    );

    // Only deep stone counts, and the tenth gives a lamp.
    h.lines.clear();
    for k in 0..9 {
        treasure.block_broken(&mut h, [k, 20, 0], STONE);
        treasure.block_broken(&mut h, [k, 90, 0], STONE);
    }
    assert_eq!(h.inv.count(LAMP), 0);
    treasure.block_broken(&mut h, [9, 20, 0], STONE);
    assert!(
        h.inv.count(LAMP) == 1 && h.lines.iter().any(|l| l.contains("10")),
        "{:?}",
        h.lines
    );

    // /puffs: three of them where the player looks (down, at the ground).
    let before = h.herd.mobs.len();
    assert!(critters.command(&mut h, "/puffs"));
    let puffs: Vec<_> = h.herd.mobs[before..].iter().map(|m| m.kind.0).collect();
    assert!(
        !puffs.is_empty() && puffs.iter().all(|&k| k == puff),
        "{puffs:?}"
    );
    // Drawn from their parts, and a glowing one glows.
    let mut quads = Vec::new();
    crate::creature::push_creature(
        &mut quads,
        (kbx_life::fauna::Kind(puff), 1),
        h.world,
        pos,
        0.0,
        1.0,
        1.0,
    );
    assert!(quads.len() == 4 * 6 && quads.iter().all(|q| q.glow == 0.0));
    quads.clear();
    crate::creature::push_creature(
        &mut quads,
        (kbx_life::fauna::Kind(bat), 1),
        h.world,
        pos,
        0.0,
        1.0,
        1.0,
    );
    assert!(quads.len() == 3 * 6 && quads.iter().all(|q| q.glow == 255.0));
    let r = winter.recipes.iter().find(|r| r.output.0 == GLASS).unwrap();
    assert!(!h.inv.craft(r));
    h.inv.add(SNOW, 64);
    assert!(h.inv.craft(r) && h.inv.count(GLASS) > 0);

    // An endless add-on is cut short, says so once, and the game goes on.
    let mut endless = Addon::compile(
        r#"{ "format": 1, "name": "endless", "vars": { "n": 0 },
             "on": [ { "event": "placed", "do": { "repeat": 2000000000, "do": { "repeat": 2000000000, "do": "n += 1" } } } ],
             "commands": { "n": { "do": { "say": "{n}" } } } }"#,
        Language::Yaml,
    )
    .unwrap();
    h.lines.clear();
    endless.block_placed(&mut h, [0, 70, 0], STONE);
    endless.block_placed(&mut h, [0, 70, 0], STONE);
    assert!(endless.command(&mut h, "/n"));
    assert_eq!(h.lines.len(), 2, "{:?}", h.lines);
    assert!(
        h.lines[0].contains("cut short") && h.lines[1] == (2 * (FUEL - 1)).to_string(),
        "{:?}",
        h.lines
    );
}

/// JSON is a part of YAML: add-ons of 1.7 and 1.8 keep working, and their
/// machine code is the same as in TOML.
#[test]
fn json_yaml_and_toml_say_the_same() {
    let _blocks = crate::addon::blocks_lock();
    let json = r#"{"format": 1, "name": "t", "vars": {"n": 0}, "on": [{"event": "broken", "if": "y < 40", "do": ["n += 1", {"say": "{n}"}]}]}"#;
    let yaml = "format: 1\nname: t\nvars: {n: 0}\non:\n  - event: broken\n    if: y < 40\n    do:\n      - n += 1\n      - say: \"{n}\"\n";
    let toml = "format = 1\nname = 't'\nvars = { n = 0 }\n[[on]]\nevent = 'broken'\nif = 'y < 40'\ndo = ['n += 1', { say = '{n}' }]\n";
    let code = |s: &str, l| {
        let a = Addon::compile(s, l).unwrap();
        // SAFETY: inside the mapping.
        unsafe { std::slice::from_raw_parts(a.code.at(0) as *const u8, a.size).to_vec() }
    };
    let j = code(json, Language::Yaml);
    assert_eq!(j, code(yaml, Language::Yaml));
    assert_eq!(j, code(toml, Language::Toml));
    assert_eq!(Language::of(Path::new("a.JSON")), Some(Language::Yaml));
    assert_eq!(Language::of(Path::new("a.txt")), None);
}

/// No file, however broken, makes a reader panic.
#[test]
fn broken_files_are_refused_never_crash() {
    let _blocks = crate::addon::blocks_lock();
    let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../modding/addons");
    let mut r = Rng(kbx_math::Rng::new(0xFEED_5EED));
    for entry in std::fs::read_dir(dir).unwrap().flatten() {
        let Some(language) = Language::of(&entry.path()) else {
            continue;
        };
        let text = std::fs::read_to_string(entry.path()).unwrap();
        for _ in 0..400 {
            let mut b = text.clone().into_bytes();
            for _ in 0..1 + r.n(4) {
                let at = r.n(b.len() as u64) as usize;
                match r.n(3) {
                    0 => {
                        let noise = b"[]{}:,-#'\"|> \n\tx0.=\\";
                        b[at] = noise[r.n(noise.len() as u64) as usize];
                    }
                    1 => drop(b.remove(at)),
                    _ => b.insert(at, b"\n  - : ["[r.n(8) as usize]),
                }
            }
            let s = String::from_utf8_lossy(&b).into_owned();
            let _ = compile_all(
                vec![("x".into(), s, language)],
                &mut kbx_voxel::custom::Palette::default(),
            );
        }
    }
}

/// Structures: built where a rule says, turned, and by themselves in new
/// land; and the events of the sky.
#[test]
fn structures_stand_and_the_sky_has_events() {
    let _blocks = crate::addon::blocks_lock();
    let source = r##"format: 1
name: houses
vars: {dawns: 0, dusks: 0, rains: 0, clears: 0, here: 9}
structures:
  post:
    blocks: {"X": brick, "o": lamp, ".": air}
    layers:
      - "XXX"
      - "X.o"
    appears: {on: [grass, sand, snow, stone], one_in: 4}
on:
  - {event: dawn, do: dawns += 1}
  - {event: dusk, do: dusks += 1}
  - {event: rain, do: rains += 1}
  - {event: clear, do: clears += 1}
commands:
  post:
    args: {t: 0}
    do:
      - {build: post, at: [player.x, 110, player.z], turn: t}
      - here = biome(player.x, player.z) == plains || biome(player.x, player.z) == forest
  wet: {do: {weather: rain}}
"##;
    let mut world = World::new(1337, 2, None);
    world.headless = true;
    while world.stream(0, 0, 4).pending > 0 {
        std::thread::sleep(std::time::Duration::from_millis(1));
    }
    let dir = std::env::temp_dir().join(format!("kbx-houses-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("houses.yaml"), source).unwrap();
    let (mut inv, mut herd, mut time, mut weather) =
        (Inventory::default(), Herd::new(1), 0.1f32, Weather::new(1));
    let p = Vec3::new(8.5, 100.0, 8.5);
    let mut h = Host::new(
        &mut world,
        &mut inv,
        &mut herd,
        &mut time,
        &mut weather,
        p,
        p,
        Vec3::UP,
    );
    let mut mods =
        crate::mods::Mods::load(&dir.join("none"), &dir, &mut Palette::default(), "", &mut h);
    assert!(h.lines.is_empty(), "{:?}", h.lines);
    use kbx_voxel::block::BRICK;
    for (turn, lamp) in [(0, [9, 8]), (1, [8, 9]), (2, [7, 8]), (-1, [8, 7])] {
        assert!(mods.command(&mut h, &format!("/post {turn}")));
        assert_eq!(
            h.world.get_block(lamp[0], 111, lamp[1]),
            LAMP,
            "turn {turn}"
        );
        assert_eq!(
            (h.world.get_block(8, 110, 8), h.world.get_block(8, 111, 8)),
            (BRICK, AIR)
        );
    }
    // In new land, some columns get one, with its feet on the ground.
    mods.tick(&mut h, 0.05);
    let mut found = 0;
    for (x, z) in (0..96 * 96).map(|i| (i % 96 - 48, i / 96 - 48)) {
        let Some(y) = h
            .world
            .surface_y(x, z)
            .filter(|&y| h.world.get_block(x, y, z) == LAMP && y < 105)
        else {
            continue;
        };
        assert_eq!(h.world.get_block(x, y - 1, z), BRICK);
        assert!(kbx_voxel::block::is_solid(h.world.get_block(x, y - 2, z)));
        found += 1;
    }
    assert!((4..40).contains(&found), "{found} posts");
    // A day goes by, with a shower.
    for t in [0.2, 0.49, 0.51, 0.9, 0.99, 0.01, 0.3] {
        *h.time = t;
        mods.tick(&mut h, 0.05);
    }
    assert!(mods.command(&mut h, "/wet"));
    mods.tick(&mut h, 0.05);
    h.weather.set(false);
    mods.tick(&mut h, 0.05);
    let v = mods.variables();
    for want in ["dawns\t1", "dusks\t1", "rains\t1", "clears\t1", "here\t1"] {
        assert!(v.contains(want), "{want} in {v}");
    }
    let _ = std::fs::remove_dir_all(&dir);
}
