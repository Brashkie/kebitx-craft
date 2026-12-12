//! x86-64 machine code for a compiled add-on, with no assembler in between.
//!
//! Every entry is `extern "C" fn(env: *mut Env, args: *const i32)`. The code
//! only touches its own stack frame, its variables and `Env`, and calls the
//! very functions native mods call (`KbxApi`), which check their arguments.
//! Each turn of a loop burns one unit of `Env::fuel`, so nothing runs for
//! ever.
//!
//! Frame: rbx = env, r12 = variables; from rbp down: rbx and r12, 16 bytes
//! of scratch (`OUT`), locals, temporaries, and at rsp the outgoing area
//! (Win64 shadow space and the fifth argument).

use std::mem::offset_of;

use super::ir::{Entry, Expr, Func, Op, Piece, Stmt};
use super::run::Env;
use crate::mods::Api;

const RAX: u8 = 0;
const RCX: u8 = 1;
const RDX: u8 = 2;
const RBX: u8 = 3;
const RSP: u8 = 4;
const RBP: u8 = 5;
const R12: u8 = 12;
/// Integer argument registers of this system.
#[cfg(windows)]
const ARGS: [u8; 4] = [RCX, RDX, 8, 9];
#[cfg(not(windows))]
const ARGS: [u8; 5] = [7, 6, RDX, RCX, 8];
/// The float argument that comes after one integer argument.
const FLOAT_ARG: u8 = if cfg!(windows) { 1 } else { 0 };
/// Where the fifth argument goes on Win64.
const STACK_ARG: i32 = 32;
const OUTGOING: i32 = 48;
/// Scratch for the functions that return a position.
const OUT: i32 = -32;
/// A bigger frame could step over the stack's guard page.
const MAX_FRAME: i32 = 4000;

// Condition codes of jcc / setcc.
const E: u8 = 4;
const NE: u8 = 5;
const S: u8 = 8;
const NS: u8 = 9;
const L: u8 = 12;
const GE: u8 = 13;
const LE: u8 = 14;
const G: u8 = 15;

/// A forward jump waiting for its target.
struct Jump(usize);

pub struct Assembler {
    code: Vec<u8>,
    /// Texts, placed after the code; (position of a disp32, offset in `texts`).
    texts: Vec<u8>,
    text_refs: Vec<(usize, usize)>,
    /// Locals of the current entry, and temporaries in use.
    locals: usize,
    temps: usize,
    most_temps: usize,
    /// Jumps to the exit taken when the fuel runs out.
    empty: Vec<Jump>,
}

/// An operand that needs no code of its own.
enum Simple {
    Const(i32),
    Mem(u8, i32),
}

impl Assembler {
    pub fn new() -> Assembler {
        Assembler {
            code: Vec::new(),
            texts: Vec::new(),
            text_refs: Vec::new(),
            locals: 0,
            temps: 0,
            most_temps: 0,
            empty: Vec::new(),
        }
    }

    /// Compiles one entry; returns its offset.
    pub fn entry(&mut self, e: &Entry, args: usize) -> Result<usize, String> {
        while self.code.len() % 16 != 0 {
            self.code.push(0xCC);
        }
        let start = self.code.len();
        (self.locals, self.temps, self.most_temps) = (e.locals, 0, 0);
        self.bytes(&[0x55, 0x48, 0x89, 0xE5, 0x53, 0x41, 0x54]); // push rbp; mov rbp, rsp; push rbx; push r12
        self.bytes(&[0x48, 0x81, 0xEC]); // sub rsp, frame
        let frame = self.code.len();
        self.imm(0);
        self.mov64(RBX, ARGS[0]);
        self.mov64(RAX, ARGS[1]);
        self.mem(&[0x8B], R12, RBX, offset_of!(Env, vars) as i32, true);
        for k in 0..args {
            self.mem(&[0x8B], RCX, RAX, k as i32 * 4, false);
            self.mem(&[0x89], RCX, RBP, self.local(k), false);
        }
        self.block(&e.body);
        let done = self.jump();
        for j in std::mem::take(&mut self.empty) {
            self.land(j);
        }
        self.mem(&[0xC7], 0, RBX, offset_of!(Env, stopped) as i32, false); // mov dword [rbx + stopped], 1
        self.imm(1);
        self.land(done);
        self.bytes(&[0x48, 0x8D, 0x65, 0xF0, 0x41, 0x5C, 0x5B, 0x5D, 0xC3]); // lea rsp, [rbp-16]; pop r12; pop rbx; pop rbp; ret
        let size = (16 + 8 * (self.locals + self.most_temps) as i32 + OUTGOING + 15) & !15;
        if size > MAX_FRAME {
            return Err("an expression is too complex: split it using variables".into());
        }
        self.code[frame..frame + 4].copy_from_slice(&size.to_le_bytes());
        Ok(start)
    }

    /// The finished code, texts included.
    pub fn finish(mut self) -> Vec<u8> {
        let base = self.code.len();
        for (at, offset) in self.text_refs {
            let rel = (base + offset) as i32 - (at as i32 + 4);
            self.code[at..at + 4].copy_from_slice(&rel.to_le_bytes());
        }
        self.code.extend(self.texts);
        self.code
    }

    // ---- encoding ------------------------------------------------------------

    fn bytes(&mut self, b: &[u8]) {
        self.code.extend_from_slice(b);
    }

    fn imm(&mut self, v: i32) {
        self.bytes(&v.to_le_bytes());
    }

    /// An instruction whose operand is `[base + disp]`.
    fn mem(&mut self, op: &[u8], reg: u8, base: u8, disp: i32, wide: bool) {
        // A mandatory prefix goes before REX.
        let (prefix, op) = op.split_at((op[0] == 0x66) as usize);
        self.bytes(prefix);
        let rex = 0x40 | (wide as u8) << 3 | (reg >> 3) << 2 | base >> 3;
        if rex != 0x40 {
            self.code.push(rex);
        }
        self.bytes(op);
        self.code.push(0x80 | (reg & 7) << 3 | base & 7);
        if base & 7 == RSP {
            self.code.push(0x24); // rsp and r12 need a SIB byte
        }
        self.imm(disp);
    }

    fn mov64(&mut self, to: u8, from: u8) {
        self.bytes(&[
            0x48 | (from >> 3) << 2 | to >> 3,
            0x89,
            0xC0 | (from & 7) << 3 | to & 7,
        ]);
    }

    fn jump_if(&mut self, cond: u8) -> Jump {
        self.bytes(&[0x0F, 0x80 | cond]);
        self.imm(0);
        Jump(self.code.len())
    }

    fn jump(&mut self) -> Jump {
        self.code.push(0xE9);
        self.imm(0);
        Jump(self.code.len())
    }

    /// Makes a jump arrive here.
    fn land(&mut self, j: Jump) {
        let rel = (self.code.len() - j.0) as i32;
        self.code[j.0 - 4..j.0].copy_from_slice(&rel.to_le_bytes());
    }

    fn land_all(&mut self, list: Vec<Jump>) {
        list.into_iter().for_each(|j| self.land(j));
    }

    fn jump_back(&mut self, to: usize) {
        self.code.push(0xE9);
        self.imm(to as i32 - (self.code.len() as i32 + 4));
    }

    // ---- frame ---------------------------------------------------------------

    fn local(&self, k: usize) -> i32 {
        OUT - 8 * (k as i32 + 1)
    }

    /// Saves eax in a new temporary; give it back by lowering `temps`.
    fn save(&mut self) -> i32 {
        let at = self.local(self.locals + self.temps);
        self.temps += 1;
        self.most_temps = self.most_temps.max(self.temps);
        self.mem(&[0x89], RAX, RBP, at, false);
        at
    }

    // ---- calls ---------------------------------------------------------------

    /// Calls the mod API function at `field`: ctx, then `args` (evaluated in
    /// order). The result is in eax.
    fn api(&mut self, field: usize, args: &[&Expr]) {
        self.arguments(args);
        self.call_api(field);
    }

    /// Evaluates `args` and puts them after the first argument of a call.
    fn arguments(&mut self, args: &[&Expr]) {
        let before = self.temps;
        let mut at = Vec::new();
        for a in args {
            self.expr(a);
            at.push(self.save());
        }
        self.temps = before;
        for (k, &from) in at.iter().enumerate() {
            match ARGS.get(k + 1) {
                Some(&r) => self.mem(&[0x8B], r, RBP, from, false),
                None => {
                    self.mem(&[0x8B], RAX, RBP, from, false);
                    self.mem(&[0x89], RAX, RSP, STACK_ARG, false);
                }
            }
        }
    }

    /// The call itself, once the other arguments are in place.
    fn call_api(&mut self, field: usize) {
        self.mem(&[0x8B], RAX, RBX, offset_of!(Env, api) as i32, true);
        self.mem(&[0x8B], ARGS[0], RAX, offset_of!(Api, ctx) as i32, true);
        self.mem(&[0xFF], 2, RAX, field as i32, false); // call [rax + field]
    }

    /// Calls a helper of `Env`: env, then whatever is in place.
    fn call_env(&mut self, field: usize) {
        self.mov64(ARGS[0], RBX);
        self.mem(&[0xFF], 2, RBX, field as i32, false);
    }

    /// Second argument = address of `OUT`.
    fn pass_out(&mut self) {
        self.mem(&[0x8D], ARGS[1], RBP, OUT, true);
    }

    /// Second argument = eax.
    fn pass_eax(&mut self) {
        self.bytes(&[0x89, 0xC0 | ARGS[1]]);
    }

    // ---- expressions ---------------------------------------------------------

    fn simple(&self, e: &Expr) -> Option<Simple> {
        match e {
            Expr::Const(v) => Some(Simple::Const(*v)),
            Expr::Var(k) => Some(Simple::Mem(R12, *k as i32 * 4)),
            Expr::Local(k) => Some(Simple::Mem(RBP, self.local(*k))),
            _ => None,
        }
    }

    /// Puts a constant or a memory operand in eax or ecx.
    fn load(&mut self, reg: u8, s: &Simple) {
        match *s {
            Simple::Const(0) => self.bytes(&[0x31, 0xC0 | reg << 3 | reg]), // xor reg, reg
            Simple::Const(v) => {
                self.code.push(0xB8 | reg);
                self.imm(v);
            }
            Simple::Mem(base, disp) => self.mem(&[0x8B], reg, base, disp, false),
        }
    }

    /// Leaves `a` in eax and returns where `b` is: to be used at once, as it
    /// may be in a temporary that is free again.
    fn operands(&mut self, a: &Expr, b: &Expr) -> Simple {
        self.expr(a);
        if let Some(s) = self.simple(b) {
            return s;
        }
        let left = self.save();
        self.expr(b);
        let right = self.save();
        self.temps -= 2;
        self.mem(&[0x8B], RAX, RBP, left, false);
        Simple::Mem(RBP, right)
    }

    /// `op eax, operand`; `ext` is the /digit of the immediate form.
    fn alu(&mut self, op: u8, ext: u8, s: &Simple) {
        match *s {
            Simple::Const(v) => {
                self.bytes(&[0x81, 0xC0 | ext << 3]);
                self.imm(v);
            }
            Simple::Mem(base, disp) => self.mem(&[op], RAX, base, disp, false),
        }
    }

    /// Value of `e` in eax.
    fn expr(&mut self, e: &Expr) {
        if let Some(s) = self.simple(e) {
            return self.load(RAX, &s);
        }
        match e {
            Expr::Neg(a) => {
                self.expr(a);
                self.bytes(&[0xF7, 0xD8]);
            }
            Expr::Bin(op @ (Op::Add | Op::Sub | Op::Mul | Op::Div | Op::Mod), a, b) => {
                let s = self.operands(a, b);
                match op {
                    Op::Add => self.alu(0x03, 0, &s),
                    Op::Sub => self.alu(0x2B, 5, &s),
                    Op::Mul => match s {
                        Simple::Const(v) => {
                            self.bytes(&[0x69, 0xC0]); // imul eax, eax, imm
                            self.imm(v);
                        }
                        Simple::Mem(base, disp) => self.mem(&[0x0F, 0xAF], RAX, base, disp, false),
                    },
                    _ => {
                        self.load(RCX, &s);
                        self.divide(*op == Op::Mod);
                    }
                }
            }
            // Conditions as values.
            Expr::Not(_) | Expr::Bin(..) => {
                let no = self.unless(e);
                self.load(RAX, &Simple::Const(1));
                let done = self.jump();
                self.land_all(no);
                self.load(RAX, &Simple::Const(0));
                self.land(done);
            }
            Expr::Call(f, args) => self.call(*f, args),
            Expr::Const(_) | Expr::Var(_) | Expr::Local(_) => unreachable!("simple"),
        }
    }

    /// eax = eax / ecx or eax % ecx, rounded as `ir::apply` says, without
    /// ever faulting.
    fn divide(&mut self, remainder: bool) {
        self.bytes(&[0x85, 0xC9]); // test ecx, ecx
        let zero = self.jump_if(E);
        self.bytes(&[0x83, 0xF9, 0xFF]); // cmp ecx, -1 (idiv faults on MIN / -1)
        let minus = self.jump_if(E);
        self.bytes(&[0x99, 0xF7, 0xF9, 0x85, 0xD2]); // cdq; idiv ecx; test edx, edx
        let exact = self.jump_if(NS);
        // A negative remainder: one divisor more, one quotient away from 0.
        self.bytes(&[0x85, 0xC9]);
        let negative = self.jump_if(S);
        self.bytes(&[0x01, 0xCA, 0xFF, 0xC8]); // add edx, ecx; dec eax
        let fixed = self.jump();
        self.land(negative);
        self.bytes(&[0x29, 0xCA, 0xFF, 0xC0]); // sub edx, ecx; inc eax
        self.land(fixed);
        self.land(exact);
        if remainder {
            self.bytes(&[0x89, 0xD0]); // mov eax, edx
        }
        let done = self.jump();
        self.land(minus);
        if remainder {
            self.load(RAX, &Simple::Const(0));
        } else {
            self.bytes(&[0xF7, 0xD8]); // neg eax
        }
        let negated = self.jump();
        self.land(zero);
        self.load(RAX, &Simple::Const(0));
        self.land(done);
        self.land(negated);
    }

    fn call(&mut self, f: Func, args: &[Expr]) {
        let all: Vec<&Expr> = args.iter().collect();
        match f {
            Func::Block => self.api(offset_of!(Api, get_block), &all),
            Func::Surface => self.api(offset_of!(Api, surface_y), &all),
            Func::Biome => self.api(offset_of!(Api, biome), &all),
            Func::Raining => self.call_api(offset_of!(Api, get_rain)),
            Func::Random => {
                self.expr(&args[0]);
                self.pass_eax();
                self.call_env(offset_of!(Env, random));
            }
            Func::Min | Func::Max => {
                let s = self.operands(&args[0], &args[1]);
                self.load(RCX, &s);
                // cmp eax, ecx; cmovg / cmovl eax, ecx
                self.bytes(&[
                    0x39,
                    0xC8,
                    0x0F,
                    0x40 | if f == Func::Min { G } else { L },
                    0xC1,
                ]);
            }
            Func::Abs => {
                self.expr(&args[0]);
                self.bytes(&[0x89, 0xC1, 0xF7, 0xD8, 0x0F, 0x48, 0xC1]); // mov ecx, eax; neg eax; cmovs eax, ecx
            }
            Func::Player(axis) => {
                self.pass_out();
                self.call_api(offset_of!(Api, player_pos));
                // roundss xmm0, [out + axis], down; cvttss2si eax, xmm0
                self.mem(
                    &[0x66, 0x0F, 0x3A, 0x0A],
                    0,
                    RBP,
                    OUT + axis as i32 * 4,
                    false,
                );
                self.code.push(9);
                self.bytes(&[0xF3, 0x0F, 0x2C, 0xC0]);
            }
            Func::Hour => {
                self.call_api(offset_of!(Api, get_time));
                // 0 is sunrise, 6 in the morning: (time * 24 + 6) % 24
                for (op, v) in [(0x59, 24.0f32), (0x58, 6.0)] {
                    self.code.push(0xB8);
                    self.imm(v.to_bits() as i32);
                    self.bytes(&[0x66, 0x0F, 0x6E, 0xC8, 0xF3, 0x0F, op, 0xC1]); // movd xmm1, eax; op xmm0, xmm1
                }
                // cvttss2si eax, xmm0; lea ecx, [rax-24]; cmp eax, 24; cmovge eax, ecx
                self.bytes(&[
                    0xF3, 0x0F, 0x2C, 0xC0, 0x8D, 0x48, 0xE8, 0x83, 0xF8, 24, 0x0F, 0x4D, 0xC1,
                ]);
            }
            Func::Target | Func::TargetAt(_) => {
                self.load(RAX, &Simple::Const(0));
                self.mem(&[0x89], RAX, RBP, OUT, true); // 12 bytes of zeros
                self.mem(&[0x89], RAX, RBP, OUT + 8, false);
                self.pass_out();
                self.call_api(offset_of!(Api, player_target));
                if let Func::TargetAt(axis) = f {
                    self.mem(&[0x8B], RAX, RBP, OUT + axis as i32 * 4, false);
                }
            }
        }
    }

    /// Jumps taken when `e` is false (0); falls through when it is true.
    fn unless(&mut self, e: &Expr) -> Vec<Jump> {
        match e {
            Expr::Bin(Op::And, a, b) => {
                let mut no = self.unless(a);
                no.extend(self.unless(b));
                no
            }
            Expr::Bin(Op::Or, a, b) => {
                let first = self.unless(a);
                let yes = self.jump();
                self.land_all(first);
                let no = self.unless(b);
                self.land(yes);
                no
            }
            Expr::Not(a) => {
                let yes = self.unless(a);
                let no = self.jump();
                self.land_all(yes);
                vec![no]
            }
            Expr::Bin(op, a, b)
                if !matches!(op, Op::Add | Op::Sub | Op::Mul | Op::Div | Op::Mod) =>
            {
                let s = self.operands(a, b);
                self.alu(0x3B, 7, &s); // cmp
                let opposite = match op {
                    Op::Eq => NE,
                    Op::Ne => E,
                    Op::Lt => GE,
                    Op::Le => G,
                    Op::Gt => LE,
                    _ => L,
                };
                vec![self.jump_if(opposite)]
            }
            _ => {
                self.expr(e);
                self.bytes(&[0x85, 0xC0]); // test eax, eax
                vec![self.jump_if(E)]
            }
        }
    }

    // ---- actions -------------------------------------------------------------

    fn block(&mut self, body: &[Stmt]) {
        body.iter().for_each(|s| self.stmt(s));
    }

    fn stmt(&mut self, s: &Stmt) {
        match s {
            Stmt::Set(k, e) => {
                self.expr(e);
                self.mem(&[0x89], RAX, R12, *k as i32 * 4, false);
            }
            Stmt::Say(pieces) => {
                for p in pieces {
                    match p {
                        Piece::Text(t) => {
                            // lea arg1, [rip + text]
                            let r = ARGS[1];
                            self.bytes(&[0x48, 0x8D, 0x05 | r << 3]);
                            self.text_refs.push((self.code.len(), self.texts.len()));
                            self.imm(0);
                            self.texts.extend_from_slice(t.as_bytes());
                            // mov arg2, length
                            let r = ARGS[2];
                            if r >= 8 {
                                self.code.push(0x41);
                            }
                            self.code.push(0xB8 | r & 7);
                            self.imm(t.len() as i32);
                            self.call_env(offset_of!(Env, text));
                        }
                        Piece::Number(e) => {
                            self.expr(e);
                            self.pass_eax();
                            self.call_env(offset_of!(Env, number));
                        }
                    }
                }
                self.call_env(offset_of!(Env, say));
            }
            Stmt::Place {
                block,
                at: [x, y, z],
            } => self.api(offset_of!(Api, set_block), &[x, y, z, block]),
            Stmt::Give { block, count } => self.api(offset_of!(Api, give), &[block, count]),
            Stmt::Spawn { kind, at: [x, z] } => self.api(
                offset_of!(Api, spawn_creature),
                &[&Expr::Const(*kind), x, z],
            ),
            Stmt::Weather(rain) => {
                self.api(offset_of!(Api, set_rain), &[&Expr::Const(*rain as i32)])
            }
            Stmt::Build {
                what,
                at: [x, y, z],
            } => {
                self.arguments(&[what, x, y, z]);
                self.call_env(offset_of!(Env, build));
            }
            Stmt::Sound(n) => self.api(offset_of!(Api, play_sound), &[&Expr::Const(*n)]),
            Stmt::Hour(e) => {
                self.expr(e);
                self.bytes(&[0x83, 0xE8, 6]); // sub eax, 6
                let x = FLOAT_ARG;
                self.bytes(&[0x0F, 0x57, 0xC0 | x << 3 | x]); // xorps x, x
                self.bytes(&[0xF3, 0x0F, 0x2A, 0xC0 | x << 3]); // cvtsi2ss x, eax
                self.code.push(0xB8);
                self.imm(24.0f32.to_bits() as i32);
                self.bytes(&[0x66, 0x0F, 0x6E, 0xD0, 0xF3, 0x0F, 0x5E, 0xC2 | x << 3]); // movd xmm2, eax; divss x, xmm2
                self.call_api(offset_of!(Api, set_time));
            }
            Stmt::If(test, then, other) => {
                let no = self.unless(test);
                self.block(then);
                if other.is_empty() {
                    self.land_all(no);
                } else {
                    let done = self.jump();
                    self.land_all(no);
                    self.block(other);
                    self.land(done);
                }
            }
            Stmt::Repeat {
                times,
                counter,
                body,
            } => {
                self.expr(times);
                let limit = self.save();
                let counter = self.local(*counter);
                self.mem(&[0xC7], 0, RBP, counter, false); // mov dword [counter], 0
                self.imm(0);
                let top = self.code.len();
                self.mem(&[0x8B], RAX, RBP, counter, false);
                self.mem(&[0x3B], RAX, RBP, limit, false);
                let done = self.jump_if(GE);
                self.mem(&[0x83], 5, RBX, offset_of!(Env, fuel) as i32, false); // sub dword [rbx + fuel], 1
                self.code.push(1);
                let out = self.jump_if(S);
                self.empty.push(out);
                self.block(body);
                self.mem(&[0xFF], 0, RBP, counter, false); // inc dword [counter]
                self.jump_back(top);
                self.land(done);
                self.temps -= 1;
            }
        }
    }
}
