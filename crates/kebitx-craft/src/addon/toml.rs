//! TOML reader (1.0, plus the line breaks inside `{ }` of 1.1). Only dates
//! are missing: an add-on has no use for them.

use std::collections::HashSet;

use super::value::{Cursor, Error, Fields, Kind, MAX_DEPTH, Value, add, err};

pub fn parse(text: &str) -> Result<Value, Error> {
    let mut r = Reader {
        c: Cursor::new(text),
    };
    let mut root = Value {
        at: 0,
        kind: Kind::Object(Fields::new()),
    };
    // Tables that have had their own header, to find repeated ones.
    let mut headers = HashSet::new();
    let mut table: Vec<(usize, String)> = Vec::new();
    loop {
        r.c.gaps();
        if r.c.ended() {
            return Ok(root);
        }
        let at = r.c.i;
        if r.c.take("[") {
            let many = r.c.take("[");
            table = r.path()?;
            if !r.c.take(if many { "]]" } else { "]" }) {
                return r.c.fail(if many { "expected ]]" } else { "expected ]" });
            }
            let (last, parents) = table.split_last().unwrap();
            let parent = open(&mut root, parents)?;
            if many {
                let new = Value {
                    at,
                    kind: Kind::Object(Fields::new()),
                };
                match parent.iter_mut().find(|f| f.1 == last.1) {
                    None => parent.push((
                        last.0,
                        last.1.clone(),
                        Value {
                            at,
                            kind: Kind::List(vec![new]),
                        },
                    )),
                    Some((
                        _,
                        _,
                        Value {
                            kind: Kind::List(l),
                            ..
                        },
                    )) if l.iter().all(|v| matches!(v.kind, Kind::Object(_))) => l.push(new),
                    Some(_) => {
                        return err(last.0, format!("\"{}\" is already something else", last.1));
                    }
                }
            }
            // Inside a list, the same header may come once per element.
            let key = place(&root, &table);
            if !many && !headers.insert(key) {
                return err(last.0, format!("the table [{}] is repeated", last.1));
            }
            open(&mut root, &table)?;
        } else {
            let names = r.path()?;
            if !r.c.take("=") {
                return r.c.fail("expected = after the name");
            }
            r.c.blanks();
            let v = r.value(0)?;
            let (last, parents) = names.split_last().unwrap();
            let full: Vec<_> = table.iter().chain(parents).cloned().collect();
            add(open(&mut root, &full)?, last.0, last.1.clone(), v)?;
        }
        r.c.blanks();
        if !matches!(r.c.here(), b'\n' | 0) {
            return r.c.fail("unexpected text: one thing per line");
        }
    }
}

/// The fields of the table at `path`, made if needed; in a list of tables,
/// those of the last one.
fn open<'a>(root: &'a mut Value, path: &[(usize, String)]) -> Result<&'a mut Fields, Error> {
    let Kind::Object(fields) = &mut root.kind else {
        unreachable!("always called on a table")
    };
    let mut fields = fields;
    for (at, name) in path {
        let i = fields.iter().position(|f| f.1 == *name).unwrap_or_else(|| {
            fields.push((
                *at,
                name.clone(),
                Value {
                    at: *at,
                    kind: Kind::Object(Fields::new()),
                },
            ));
            fields.len() - 1
        });
        let inner = match &mut fields[i].2.kind {
            Kind::List(l) => l.last_mut().map(|v| &mut v.kind),
            k => Some(k),
        };
        fields = match inner {
            Some(Kind::Object(f)) => f,
            _ => return err(*at, format!("\"{name}\" is not a table")),
        };
    }
    Ok(fields)
}

/// A path with the element of each list it goes through.
fn place(root: &Value, path: &[(usize, String)]) -> String {
    let (mut v, mut out) = (Some(root), String::new());
    for (_, name) in path {
        out += &format!("{name:?}.");
        v = v.and_then(|v| match &v.kind {
            Kind::Object(f) => f.iter().find(|f| f.1 == *name).map(|f| &f.2),
            _ => None,
        });
        if let Some(Kind::List(l)) = v.map(|v| &v.kind) {
            out += &format!("{}.", l.len());
            v = l.last();
        }
    }
    out
}

struct Reader<'a> {
    c: Cursor<'a>,
}

impl Reader<'_> {
    /// `a.b."c d"`, with where each name is.
    fn path(&mut self) -> Result<Vec<(usize, String)>, Error> {
        let mut out = Vec::new();
        loop {
            self.c.blanks();
            let mut at = self.c.i;
            let name = if self.c.take("\"") {
                at += 1;
                self.c.quoted()?
            } else if self.c.take("'") {
                at += 1;
                self.literal()?
            } else {
                let n = self
                    .c
                    .rest()
                    .find(|c: char| !c.is_ascii_alphanumeric() && c != '_' && c != '-')
                    .unwrap_or(self.c.rest().len());
                if n == 0 {
                    return self.c.fail("expected a name");
                }
                self.c.i += n;
                self.c.s[at..at + n].to_string()
            };
            out.push((at, name));
            if out.len() > MAX_DEPTH {
                return err(at, "too many nested levels");
            }
            self.c.blanks();
            if !self.c.take(".") {
                return Ok(out);
            }
        }
    }

    /// The text between `'`, as it is; `i` is after the first.
    fn literal(&mut self) -> Result<String, Error> {
        let line = &self.c.s[self.c.i..self.c.line_end()];
        let Some(n) = line.find('\'') else {
            return err(self.c.i - 1, "this text has no closing quote on its line");
        };
        self.c.i += n + 1;
        Ok(line[..n].to_string())
    }

    /// A text over several lines, between `"""` or `'''`.
    fn long(&mut self, quotes: &str) -> Result<(usize, String), Error> {
        let start = self.c.i;
        self.c.i += 3;
        // A line break right after the quotes does not count.
        let _ = self.c.take("\n") || self.c.take("\r\n");
        let at = self.c.i;
        let mut out = String::new();
        loop {
            let Some(c) = self.c.rest().chars().next() else {
                return err(start, format!("this text has no closing {quotes}"));
            };
            if self.c.take(quotes) {
                // Up to two quotes may touch the closing ones.
                for _ in 0..2 {
                    if self.c.take(&quotes[..1]) {
                        out.push_str(&quotes[..1]);
                    }
                }
                return Ok((at, out));
            }
            self.c.i += c.len_utf8();
            match c {
                '\r' if self.c.here() == b'\n' => {}
                '\\' if quotes == "\"\"\"" => {
                    // At the end of a line: the text goes on at the next word.
                    if self
                        .c
                        .rest()
                        .trim_start_matches([' ', '\t', '\r'])
                        .starts_with('\n')
                    {
                        let rest = self.c.rest();
                        self.c.i += rest.len() - rest.trim_start().len();
                    } else {
                        self.c.escape(&mut out)?;
                    }
                }
                _ => out.push(c),
            }
        }
    }

    fn value(&mut self, depth: usize) -> Result<Value, Error> {
        if depth > MAX_DEPTH {
            return self.c.fail("too many nested levels");
        }
        let at = self.c.i;
        for quotes in ["\"\"\"", "'''"] {
            if self.c.rest().starts_with(quotes) {
                let (at, t) = self.long(quotes)?;
                return Ok(Value {
                    at,
                    kind: Kind::Text(t),
                });
            }
        }
        if self.c.take("\"") {
            return Ok(Value {
                at: at + 1,
                kind: Kind::Text(self.c.quoted()?),
            });
        }
        if self.c.take("'") {
            return Ok(Value {
                at: at + 1,
                kind: Kind::Text(self.literal()?),
            });
        }
        let kind = if self.c.take("[") {
            let mut list = Vec::new();
            loop {
                self.c.gaps();
                if self.c.take("]") {
                    break Kind::List(list);
                }
                list.push(self.value(depth + 1)?);
                self.comma("]")?;
            }
        } else if self.c.take("{") {
            let mut table = Value {
                at,
                kind: Kind::Object(Fields::new()),
            };
            loop {
                self.c.gaps();
                if self.c.take("}") {
                    break table.kind;
                }
                let names = self.path()?;
                if !self.c.take("=") {
                    return self.c.fail("expected = after the name");
                }
                self.c.gaps();
                let v = self.value(depth + 1)?;
                let (last, parents) = names.split_last().unwrap();
                add(open(&mut table, parents)?, last.0, last.1.clone(), v)?;
                self.comma("}")?;
            }
        } else {
            let end = self
                .c
                .rest()
                .find(|c: char| {
                    !c.is_ascii_alphanumeric() && !matches!(c, '+' | '-' | '_' | '.' | ':')
                })
                .unwrap_or(self.c.rest().len());
            let word = &self.c.s[at..at + end];
            self.c.i += end;
            match (word, number(word)) {
                ("true", _) => Kind::Bool(true),
                ("false", _) => Kind::Bool(false),
                (_, Some(n)) => Kind::Number(n),
                _ => {
                    return err(
                        at,
                        if word.is_empty() {
                            "expected a value"
                        } else {
                            "not a value: texts need quotes"
                        },
                    );
                }
            }
        };
        Ok(Value { at, kind })
    }

    fn comma(&mut self, end: &str) -> Result<(), Error> {
        self.c.gaps();
        if self.c.take(",") || self.c.rest().starts_with(end) {
            Ok(())
        } else {
            self.c.fail(format!("expected , or {end}"))
        }
    }
}

/// `1_000`, `0xFF`, `0b101`, `-2.5e3`...
fn number(t: &str) -> Option<f64> {
    let digits = t.strip_prefix(['-', '+']).unwrap_or(t);
    let split = |s: &str| {
        s.split('_').all(|p| {
            !p.is_empty()
                && p.starts_with(|c: char| c.is_ascii_alphanumeric())
                && p.ends_with(|c: char| c.is_ascii_alphanumeric())
        })
    };
    if !digits.starts_with(|c: char| c.is_ascii_digit()) || !split(digits) {
        return None;
    }
    let plain = digits.replace('_', "");
    for (prefix, radix) in [("0x", 16), ("0o", 8), ("0b", 2)] {
        if let Some(h) = plain.strip_prefix(prefix) {
            return (digits == t).then(|| u64::from_str_radix(h, radix).ok().map(|n| n as f64))?;
        }
    }
    if plain.len() > 1 && plain.starts_with('0') && plain.as_bytes()[1].is_ascii_digit()
        || plain.ends_with('.')
        || plain.contains(".e")
    {
        return None;
    }
    let n: f64 = plain.parse().ok()?;
    n.is_finite()
        .then_some(if t.starts_with('-') { -n } else { n })
}

#[cfg(test)]
mod tests {
    use super::super::yaml;
    use super::*;

    /// Takes away positions, to compare with the same thing in YAML.
    fn bare(v: Value) -> Value {
        let kind = match v.kind {
            Kind::List(l) => Kind::List(l.into_iter().map(bare).collect()),
            Kind::Object(f) => {
                let mut f: Fields = f.into_iter().map(|(_, n, v)| (0, n, bare(v))).collect();
                f.sort_by(|a, b| a.1.cmp(&b.1));
                Kind::Object(f)
            }
            k => k,
        };
        Value { at: 0, kind }
    }

    #[test]
    fn says_the_same_as_yaml() {
        for (toml, yaml) in [
            (
                "a = 1\nb = -2.5e1 # note\nc = 'C:\\x'\nd = \"x\\n\\u00e9\"\ne = [1, 2,\n 3, ]\nf = 1_000\ng = 0x1F",
                "{a: 1, b: -25, c: 'C:\\x', d: \"x\\né\", e: [1, 2, 3], f: 1000, g: 31}",
            ),
            (
                "x.y = 1\n[a]\nb.c = 2\n[a.d]\ne = true\n['q r']\n\"s\" = {}",
                "{x: {y: 1}, a: {b: {c: 2}, d: {e: true}}, 'q r': {s: {}}}",
            ),
            (
                "[[on]]\nevent = 'broken'\n[on.deep]\nk = 1\n[[on]]\nevent = 'placed'\n[on.deep]\nk = 2",
                "on: [{event: broken, deep: {k: 1}}, {event: placed, deep: {k: 2}}]",
            ),
            (
                "p = \"\"\"\nab\n c \\\n   d\n\"\"\"\nq = '''\nx\\n''\n'''",
                "{p: \"ab\\n c d\\n\", q: \"x\\\\n''\\n\"}",
            ),
            (
                "do = [\"n += 1\", { if = \"n > 3\",\n then = [{ say = \"a, b\" }] }]",
                "do: ['n += 1', {if: n > 3, then: [{say: 'a, b'}]}]",
            ),
            ("", "{}"),
        ] {
            let (t, y) = (
                parse(toml).unwrap_or_else(|e| panic!("{toml}\n{e:?}")),
                yaml::parse(yaml).unwrap(),
            );
            assert_eq!(bare(t), bare(y), "{toml}");
            assert_eq!(
                bare(parse(&toml.replace('\n', "\r\n")).unwrap()),
                bare(parse(toml).unwrap())
            );
        }
    }

    #[test]
    fn says_where_toml_is_wrong() {
        for (marked, words) in [
            ("a = 1\n^a = 2", "repeated"),
            ("[a]\n[b]\n[^a]", "repeated"),
            ("a = 1\n[^a]", "not a table"),
            ("a = ^hello", "need quotes"),
            ("a = ^01", "not a value"),
            ("a = ^", "expected a value"),
            ("a ^1", "expected ="),
            ("a = 1 ^b = 2", "one thing per line"),
            ("a = [1 ^2]", "expected ,"),
            ("[[a^]", "expected ]]"),
            ("a = ^\"\"\"x", "closing"),
            ("a = 1\n[[^a]]", "already"),
        ] {
            let at = marked.find('^').unwrap();
            let e = parse(&marked.replace('^', "")).expect_err(marked);
            assert!(
                e.at == at && e.what.contains(words),
                "{marked:?}: {} {}",
                e.at,
                e.what
            );
        }
        assert!(parse(&format!("a = {}", "[".repeat(100_000))).is_err());
        assert!(parse(&format!("a{} = 1", ".b".repeat(100_000))).is_err());
    }
}
