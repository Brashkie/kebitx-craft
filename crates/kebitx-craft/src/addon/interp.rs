//! Add-ons on CPUs other than x86-64: the same program `ir` makes for `x64`,
//! walked instead of turned into machine code. It does what that code does,
//! step for step: the same order of evaluation, the same arithmetic
//! (`ir::apply`), the same calls through `Env` and the mod API, the same
//! fuel. On x86-64, `KBX_ADDON_ENGINE=interpreter` makes it run there too,
//! and the tests of add-ons pass with both.

use super::ir::{Entry, Expr, Func, Op, Piece, Stmt, apply};
use super::run::Env;

/// The fuel ran out: the event is cut short.
struct Stop;

/// Runs an entry with its first `args.len()` locals set.
pub fn run(e: &Entry, env: &mut Env, args: &[i32]) {
    let mut w = Walker {
        locals: vec![0; e.locals.max(args.len())],
        env,
    };
    w.locals[..args.len()].copy_from_slice(args);
    if w.block(&e.body).is_err() {
        w.env.stopped = 1;
    }
}

struct Walker<'a> {
    locals: Vec<i32>,
    env: &'a mut Env,
}

/// What `cvttss2si` gives: towards zero, and `i32::MIN` when it does not fit.
fn truncate(f: f32) -> i32 {
    if f.is_nan() || f >= 2_147_483_648.0 || f < -2_147_483_648.0 {
        i32::MIN
    } else {
        f as i32
    }
}

impl Walker<'_> {
    fn api(&self) -> &crate::mods::Api {
        // SAFETY: the table outlives the event (`Addon::run`).
        unsafe { &*self.env.api }
    }

    fn var(&mut self, k: usize) -> &mut i32 {
        // SAFETY: `ir` checked every variable against the add-on's own,
        // which `vars` holds.
        unsafe { &mut *self.env.vars.add(k) }
    }

    fn values<const N: usize>(&mut self, args: [&Expr; N]) -> [i32; N] {
        let mut out = [0; N];
        for (o, a) in out.iter_mut().zip(args) {
            *o = self.expr(a); // in order, as the machine code
        }
        out
    }

    fn expr(&mut self, e: &Expr) -> i32 {
        match e {
            Expr::Const(v) => *v,
            Expr::Var(k) => *self.var(*k),
            Expr::Local(k) => self.locals[*k],
            Expr::Neg(a) => self.expr(a).wrapping_neg(),
            Expr::Not(_) | Expr::Bin(Op::And | Op::Or, ..) => self.holds(e) as i32,
            Expr::Bin(op, a, b) => {
                let [a, b] = self.values([&**a, &**b]);
                apply(*op, a, b)
            }
            Expr::Call(f, args) => self.call(*f, args),
        }
    }

    /// Whether `e` holds; `and` and `or` look at their right side only if
    /// they must.
    fn holds(&mut self, e: &Expr) -> bool {
        match e {
            Expr::Bin(Op::And, a, b) => self.holds(a) && self.holds(b),
            Expr::Bin(Op::Or, a, b) => self.holds(a) || self.holds(b),
            Expr::Not(a) => !self.holds(a),
            _ => self.expr(e) != 0,
        }
    }

    fn call(&mut self, f: Func, args: &[Expr]) -> i32 {
        let ctx = self.api().ctx;
        let arg = |k: usize| &args[k];
        // SAFETY: the functions of the mod API check their arguments; those
        // of `Env` are the game's own.
        unsafe {
            match f {
                Func::Block => {
                    let [x, y, z] = self.values([arg(0), arg(1), arg(2)]);
                    (self.api().get_block)(ctx, x, y, z)
                }
                Func::Surface => {
                    let [x, z] = self.values([arg(0), arg(1)]);
                    (self.api().surface_y)(ctx, x, z)
                }
                Func::Biome => {
                    let [x, z] = self.values([arg(0), arg(1)]);
                    (self.api().biome)(ctx, x, z)
                }
                Func::Raining => (self.api().get_rain)(ctx),
                Func::Random => {
                    let n = self.expr(arg(0));
                    (self.env.random)(self.env, n)
                }
                Func::Min | Func::Max => {
                    let [a, b] = self.values([arg(0), arg(1)]);
                    if f == Func::Min { a.min(b) } else { a.max(b) }
                }
                Func::Abs => self.expr(arg(0)).wrapping_abs(),
                Func::Player(axis) => {
                    let mut out = [0f32; 4];
                    (self.api().player_pos)(ctx, out.as_mut_ptr());
                    truncate(out[axis as usize].floor())
                }
                Func::Hour => {
                    // 0 is sunrise, 6 in the morning: (time * 24 + 6) % 24
                    let t = (self.api().get_time)(ctx) * 24.0 + 6.0;
                    let h = truncate(t);
                    if h >= 24 { h.wrapping_sub(24) } else { h }
                }
                Func::Target | Func::TargetAt(_) => {
                    let mut out = [0i32; 4];
                    let r = (self.api().player_target)(ctx, out.as_mut_ptr());
                    match f {
                        Func::TargetAt(axis) => out[axis as usize],
                        _ => r,
                    }
                }
            }
        }
    }

    fn block(&mut self, body: &[Stmt]) -> Result<(), Stop> {
        body.iter().try_for_each(|s| self.stmt(s))
    }

    fn stmt(&mut self, s: &Stmt) -> Result<(), Stop> {
        let ctx = self.api().ctx;
        // SAFETY: as in `call`.
        unsafe {
            match s {
                Stmt::Set(k, e) => {
                    let v = self.expr(e);
                    *self.var(*k) = v;
                }
                Stmt::Say(pieces) => {
                    for p in pieces {
                        match p {
                            Piece::Text(t) => (self.env.text)(self.env, t.as_ptr(), t.len() as u32),
                            Piece::Number(e) => {
                                let v = self.expr(e);
                                (self.env.number)(self.env, v)
                            }
                        }
                    }
                    (self.env.say)(self.env)
                }
                Stmt::Place {
                    block,
                    at: [x, y, z],
                } => {
                    let [x, y, z, b] = self.values([x, y, z, block]);
                    (self.api().set_block)(ctx, x, y, z, b);
                }
                Stmt::Give { block, count } => {
                    let [b, n] = self.values([block, count]);
                    (self.api().give)(ctx, b, n);
                }
                Stmt::Spawn { kind, at: [x, z] } => {
                    let [x, z] = self.values([x, z]);
                    (self.api().spawn_creature)(ctx, *kind, x, z);
                }
                Stmt::Weather(rain) => (self.api().set_rain)(ctx, *rain as i32),
                Stmt::Build {
                    what,
                    at: [x, y, z],
                } => {
                    let [w, x, y, z] = self.values([what, x, y, z]);
                    (self.env.build)(self.env, w, x, y, z)
                }
                Stmt::Sound(n) => (self.api().play_sound)(ctx, *n),
                Stmt::Hour(e) => {
                    let h = self.expr(e).wrapping_sub(6);
                    (self.api().set_time)(ctx, h as f32 / 24.0)
                }
                Stmt::If(test, then, other) => {
                    if self.holds(test) {
                        self.block(then)?
                    } else {
                        self.block(other)?
                    }
                }
                Stmt::Repeat {
                    times,
                    counter,
                    body,
                } => {
                    let limit = self.expr(times);
                    self.locals[*counter] = 0;
                    while self.locals[*counter] < limit {
                        // One unit of fuel a turn: nothing runs for ever.
                        self.env.fuel = self.env.fuel.wrapping_sub(1);
                        if self.env.fuel < 0 {
                            return Err(Stop);
                        }
                        self.block(body)?;
                        self.locals[*counter] = self.locals[*counter].wrapping_add(1);
                    }
                }
            }
        }
        Ok(())
    }
}
