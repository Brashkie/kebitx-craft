//! From an add-on's JSON to a small typed program: names are resolved and
//! every mistake is found here, before any code is made.

use kbx_life::fauna;
use kbx_voxel::block::{self, Block};

use super::json::{Error, Kind, Value, err, parse};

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
    Place { block: Expr, at: [Expr; 3] },
    Give { block: Expr, count: Expr },
    Spawn { kind: i32, at: [Expr; 2] },
    Sound(i32),
    Hour(Expr),
    If(Expr, Vec<Stmt>, Vec<Stmt>),
    /// `counter` is the local that goes from 0 to `times` - 1.
    Repeat { times: Expr, counter: usize, body: Vec<Stmt> },
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Trigger {
    Start,
    Broken,
    Placed,
    /// Seconds.
    Every(f32),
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
}

/// Most values an event carries: x, y, z, block; commands take as many.
pub const MAX_ARGS: usize = 4;
const MAX_VARS: usize = 256;
/// Most levels of nesting in an expression or of actions inside actions.
const MAX_DEPTH: usize = 40;
const SOUNDS: [&str; 8] = ["pickup", "click", "splash", "chat", "mossling", "dunehopper", "frosthorn", "glimmer"];
const CREATURES: [&str; 4] = ["mossling", "dunehopper", "frosthorn", "glimmer"];
const FUNCTIONS: [(&str, Func, usize); 6] = [
    ("block", Func::Block, 3),
    ("surface", Func::Surface, 2),
    ("random", Func::Random, 1),
    ("min", Func::Min, 2),
    ("max", Func::Max, 2),
    ("abs", Func::Abs, 1),
];
const READINGS: [(&str, Func); 8] = [
    ("player.x", Func::Player(0)),
    ("player.y", Func::Player(1)),
    ("player.z", Func::Player(2)),
    ("hour", Func::Hour),
    ("target", Func::Target),
    ("target.x", Func::TargetAt(0)),
    ("target.y", Func::TargetAt(1)),
    ("target.z", Func::TargetAt(2)),
];

/// The blocks an add-on may name: those of the mod API.
fn block_named(name: &str) -> Option<Block> {
    (0..=block::CACTUS).find(|&b| block::name(b) == name)
}

fn index_of(list: &[&str], v: &Value, what: &str) -> Result<i32, Error> {
    let name = text(v)?;
    match list.iter().position(|n| *n == name) {
        Some(i) => Ok(i as i32),
        None => err(v.at, format!("\"{name}\" is not a {what}: use {}", list.join(", "))),
    }
}

// ---- shapes -----------------------------------------------------------------

type Fields<'a> = &'a [(usize, String, Value)];

fn object<'a>(v: &'a Value, allowed: &[&str]) -> Result<Fields<'a>, Error> {
    let Kind::Object(f) = &v.kind else { return err(v.at, format!("expected an object, found {}", v.kind.name())) };
    match f.iter().find(|f| !allowed.is_empty() && !allowed.contains(&f.1.as_str())) {
        Some((at, name, _)) => err(*at, format!("unknown field \"{name}\": expected {}", allowed.join(", "))),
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

pub fn load(source: &str) -> Result<Program, Error> {
    let root = parse(source)?;
    let f = object(&root, &["name", "format", "vars", "recipes", "commands", "on"])?;
    let format = need(&root, f, "format")?;
    if integer(format)? != 1 {
        return err(format.at, "this game reads format 1");
    }
    let name = need(&root, f, "name")?;
    let mut c = Compiler { vars: Vec::new(), locals: Vec::new(), most: 0 };
    let mut p = Program {
        name: kbx_net::protocol::clean_chat(text(name)?).map_or_else(|| err(name.at, "the name is empty"), Ok)?,
        vars: Vec::new(),
        recipes: Vec::new(),
        on: Vec::new(),
        commands: Vec::new(),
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
                    (None | Some(block::AIR | block::WATER), _) => err(*at, format!("\"{name}\" is not an item")),
                    (Some(b), n @ 1..=64) => Ok((b, n as u16)),
                    _ => err(n.at, "expected an amount from 1 to 64"),
                })
                .collect()
        };
        let (inputs, out) = (need(r, rf, "in")?, need(r, rf, "out")?);
        match (stacks(inputs)?, &stacks(out)?[..]) {
            (i, _) if i.is_empty() || i.len() > 3 => return err(inputs.at, "a recipe takes 1 to 3 ingredients"),
            (i, &[o]) => p.recipes.push((i, o)),
            _ => return err(out.at, "a recipe gives exactly one thing"),
        }
    }
    if let Some(v) = get(f, "commands") {
        for (at, name, v) in object(v, &[])? {
            if name.is_empty() || !name.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_') {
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
            p.commands.push(Command { name: name.clone(), args, entry });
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
                other => return err(e.at, format!("\"{other}\" is not an event: use start, broken or placed")),
            },
            (None, Some(s)) => match s.kind {
                Kind::Number(n) if (0.05..=86_400.0).contains(&n) => (Trigger::Every(n as f32), &[][..]),
                _ => return err(s.at, "\"every\" takes seconds, from 0.05 to 86400"),
            },
            _ => return err(h.at, "each entry of \"on\" needs either \"event\" or \"every\""),
        };
        p.on.push((trigger, c.entry(names, get(hf, "if"), need(h, hf, "do")?)?));
    }
    Ok(p)
}

struct Compiler {
    vars: Vec<String>,
    locals: Vec<String>,
    most: usize,
}

impl Compiler {
    /// Checks that a new name is valid and free.
    fn declare(&self, at: usize, name: &str) -> Result<(), Error> {
        let mut chars = name.chars();
        let valid = chars.next().is_some_and(|c| c.is_ascii_alphabetic() || c == '_') && chars.all(|c| c.is_ascii_alphanumeric() || c == '_');
        if !valid {
            return err(at, format!("\"{name}\" is not a valid name: use letters, digits and _"));
        }
        let taken = READINGS.iter().any(|r| r.0 == name) || FUNCTIONS.iter().any(|f| f.0 == name) || ["x", "y", "z"].contains(&name) || block_named(name).is_some();
        if taken || self.vars.iter().chain(&self.locals).any(|v| v == name) {
            return err(at, format!("the name \"{name}\" is already taken"));
        }
        Ok(())
    }

    fn entry(&mut self, names: &[&str], condition: Option<&Value>, body: &Value) -> Result<Entry, Error> {
        self.locals = names.iter().map(|n| n.to_string()).collect();
        self.most = names.len();
        let test = condition.map(|v| self.expr(v)).transpose()?;
        let mut body = self.actions(body, 0)?;
        if let Some(t) = test {
            body = vec![Stmt::If(t, body, Vec::new())];
        }
        self.locals.clear();
        Ok(Entry { locals: self.most, body })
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
        const ACTIONS: &str = "say, place, give, spawn, sound, hour, if, repeat, or a text like \"count = count + 1\"";
        let Kind::Object(f) = &v.kind else { return err(v.at, format!("expected an action ({ACTIONS})")) };
        let verbs = ["say", "place", "give", "spawn", "sound", "hour", "if", "repeat"];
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
                Stmt::Place { at: self.place_at(v, f)?, block: self.expr(arg)? }
            }
            "give" => {
                fields(&["give", "count"])?;
                let count = get(f, "count").map_or(Ok(Expr::Const(1)), |n| self.expr(n))?;
                Stmt::Give { block: self.expr(arg)?, count }
            }
            "spawn" => {
                fields(&["spawn", "at"])?;
                let kind = index_of(&CREATURES, arg, "creature")?;
                debug_assert!(CREATURES.len() == fauna::Kind::ALL.len());
                Stmt::Spawn { kind, at: self.place_at(v, f)? }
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
                let other = get(f, "else").map_or(Ok(Vec::new()), |o| self.actions(o, depth + 1))?;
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
                Stmt::Repeat { times, counter: self.locals.len(), body: body? }
            }
        })
    }

    fn place_at<const N: usize>(&self, v: &Value, f: Fields) -> Result<[Expr; N], Error> {
        let at = need(v, f, "at")?;
        let l = list(at)?;
        if l.len() != N {
            return err(at.at, if N == 3 { "\"at\" takes [x, y, z]" } else { "\"at\" takes [x, z]" });
        }
        let all: Vec<Expr> = l.iter().map(|e| self.expr(e)).collect::<Result<_, _>>()?;
        Ok(all.try_into().unwrap())
    }

    /// `name = expression`, also `+=`, `-=`, `*=`.
    fn assignment(&self, at: usize, t: &str) -> Result<Stmt, Error> {
        let mut e = ExprReader { c: self, s: t, base: at, i: 0, depth: 0, links: 0 };
        let Token::Name(name) = e.next()? else { return err(at, "expected something like \"count = count + 1\"") };
        let Some(var) = self.vars.iter().position(|v| *v == name) else {
            return err(at, format!("\"{name}\" is not one of this add-on's \"vars\""));
        };
        let op = match e.next()? {
            Token::Sign("=") => None,
            Token::Sign("+=") => Some(Op::Add),
            Token::Sign("-=") => Some(Op::Sub),
            Token::Sign("*=") => Some(Op::Mul),
            _ => return err(at, format!("expected = after \"{name}\"")),
        };
        let v = e.whole()?;
        Ok(Stmt::Set(var, match op {
            None => v,
            Some(op) => binary(op, Expr::Var(var), v),
        }))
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
                    let Some(n) = t[i..].find('}') else { return err(v.at + i, "this { has no }") };
                    if !plain.is_empty() {
                        out.push(Piece::Text(std::mem::take(&mut plain)));
                    }
                    let inside = &t[i + 1..i + n];
                    out.push(Piece::Number(ExprReader { c: self, s: inside, base: v.at + i + 1, i: 0, depth: 0, links: 0 }.whole()?));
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
            Kind::Text(t) => ExprReader { c: self, s: t, base: v.at, i: 0, depth: 0, links: 0 }.whole(),
            Kind::Bool(b) => Ok(Expr::Const(*b as i32)),
            _ => integer(v).map(Expr::Const).or_else(|_| err(v.at, "expected a whole number or a text with an expression")),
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
        Op::Div => if b == 0 { 0 } else { a.wrapping_div_euclid(b) },
        Op::Mod => if b == 0 { 0 } else { a.wrapping_rem_euclid(b) },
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
        let Some(c) = rest.chars().next() else { return Ok(Token::End) };
        if c.is_ascii_digit() {
            let n = rest.find(|c: char| !c.is_ascii_digit()).unwrap_or(rest.len());
            let Ok(v) = rest[..n].parse() else { return self.fail("this number is too big") };
            self.i += n;
            return Ok(Token::Number(v));
        }
        if c.is_ascii_alphabetic() || c == '_' {
            let n = rest.find(|c: char| !c.is_ascii_alphanumeric() && c != '_' && c != '.').unwrap_or(rest.len());
            self.i += n;
            return Ok(Token::Name(rest[..n].to_string()));
        }
        let signs = ["||", "&&", "==", "!=", "<=", ">=", "+=", "-=", "*=", "<", ">", "+", "-", "*", "/", "%", "!", "(", ")", ",", "="];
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
        let Some(ops) = LEVELS.get(l) else { return self.unary() };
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
                    return self.fail(format!("there is no function \"{n}\": use {}", FUNCTIONS.map(|f| f.0).join(", ")));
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
                let reading = || READINGS.iter().find(|r| r.0 == n).map(|r| Expr::Call(r.1, Vec::new()));
                match local.or_else(var).or_else(reading).or_else(|| block_named(&n).map(|b| Expr::Const(b as i32))) {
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
    use super::super::json::position;
    use super::*;

    fn fails(source: &str) -> (usize, usize, String) {
        match load(source) {
            Ok(_) => panic!("accepted: {source}"),
            Err(e) => {
                let (l, c) = position(source, e.at);
                (l, c, e.what)
            }
        }
    }

    #[test]
    fn mistakes_are_placed_and_explained() {
        let with = |action: &str| format!("{{\"format\": 1, \"name\": \"t\", \"vars\": {{\"n\": 0}},\n\"on\": [{{\"event\": \"broken\", \"do\": {action}}}]}}");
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
            assert!((l, c) == (2, column) && what.contains(words), "{marked}: {l}:{c} {what}");
        }
        assert!(fails("{\"name\": \"t\"}").2.contains("format"));
        assert!(fails("{\"format\": 2, \"name\": \"t\"}").2.contains("format 1"));
        assert!(fails("{\"format\": 1, \"name\": \"t\", \"vars\": {\"stone\": 1}}").2.contains("taken"));
        assert!(load(&with(&format!("\"n = {}1\"", "(".repeat(50_000)))).is_err());
        assert!(load(&with(&format!("\"n = 1{}\"", " + n".repeat(50_000)))).is_err());
    }

    #[test]
    fn operators_bind_as_expected() {
        let c = Compiler { vars: vec!["n".into()], locals: vec![], most: 0 };
        let e = |s: &str| ExprReader { c: &c, s, base: 0, i: 0, depth: 0, links: 0 }.whole().unwrap();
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
        ] {
            assert_eq!(e(s), Expr::Const(v), "{s}");
        }
        assert_eq!(e("n - 1"), Expr::Bin(Op::Sub, Box::new(Expr::Var(0)), Box::new(Expr::Const(1))));
    }
}
