//! YAML reader: the part of YAML 1.2 that people write by hand. Mappings and
//! lists by indentation or in brackets, plain and quoted texts, blocks with
//! `|` and `>`, and comments. Every JSON file is YAML, so it reads those too.
//!
//! Left out on purpose, with an explanation if found: anchors, tags, several
//! documents, tabs as indentation, and plain texts over several lines.

use super::value::{Cursor, Error, Fields, Kind, MAX_DEPTH, Value, add, err};

pub fn parse(text: &str) -> Result<Value, Error> {
    let mut r = Reader {
        c: Cursor::new(text),
    };
    r.next()?;
    if r.c.rest().starts_with("---") && matches!(r.c.byte(3), b'\n' | b'\r' | b' ' | 0) {
        r.c.i += 3;
    }
    if r.next()?.is_none() {
        return r.c.fail("the file is empty");
    }
    let v = r.block(0, 0)?;
    if r.next()?.is_some() {
        return r.c.fail("unexpected text: is the indentation right?");
    }
    Ok(v)
}

struct Reader<'a> {
    c: Cursor<'a>,
}

impl Reader<'_> {
    /// Goes to the next thing that is not a blank or a comment; returns its
    /// column, or `None` at the end.
    fn next(&mut self) -> Result<Option<usize>, Error> {
        self.c.gaps();
        if self.c.ended() {
            return Ok(None);
        }
        let column = self.c.column();
        let indent = &self.c.s[self.c.i - column..self.c.i];
        match indent
            .bytes()
            .take_while(|b| b.is_ascii_whitespace())
            .position(|b| b == b'\t')
        {
            Some(t) => err(self.c.i - column + t, "indent with spaces, not tabs"),
            None => Ok(Some(column)),
        }
    }

    fn is_dash(&self) -> bool {
        self.c.here() == b'-' && matches!(self.c.byte(1), b' ' | b'\n' | b'\r' | b'\t' | 0)
    }

    /// A value that may take several lines, all at column `least` or beyond.
    /// `i` is on its first character.
    fn block(&mut self, least: usize, depth: usize) -> Result<Value, Error> {
        if depth > MAX_DEPTH {
            return self.c.fail("too many nested levels");
        }
        let (at, column) = (self.c.i, self.c.column());
        debug_assert!(column >= least);
        if self.is_dash() {
            let mut list = Vec::new();
            loop {
                self.c.i += 1;
                let line = self.c.line_end();
                list.push(match self.next()? {
                    Some(c) if c > column => self.block(column + 1, depth + 1)?,
                    _ => Value {
                        at: self.c.i.min(line),
                        kind: Kind::Null,
                    },
                });
                match self.next()? {
                    Some(c) if c == column && self.is_dash() => {}
                    Some(c) if c > column => return self.c.fail("this is indented too much"),
                    _ => break,
                }
            }
            return Ok(Value {
                at,
                kind: Kind::List(list),
            });
        }
        let start = self.c.i;
        if self.key()?.is_none() {
            self.c.i = start;
            return self.inline(least, depth);
        }
        self.c.i = start;
        let mut fields = Fields::new();
        loop {
            let name_at = self.c.i;
            let Some((inside, name)) = self.key()? else {
                return err(name_at, "expected \"name: value\"");
            };
            let line = self.c.line_end();
            self.c.blanks();
            let v = if self.c.i < line {
                self.inline(column + 1, depth + 1)?
            } else {
                match self.next()? {
                    Some(c) if c > column || c == column && self.is_dash() => {
                        self.block(column, depth + 1)?
                    }
                    _ => Value {
                        at: line,
                        kind: Kind::Null,
                    },
                }
            };
            add(&mut fields, inside, name, v)?;
            match self.next()? {
                Some(c) if c == column && !self.is_dash() => {}
                Some(c) if c > column => return self.c.fail("this is indented too much"),
                _ => break,
            }
        }
        Ok(Value {
            at,
            kind: Kind::Object(fields),
        })
    }

    /// `name:` (and where the name is), or `None` if this is not a key.
    fn key(&mut self) -> Result<Option<(usize, String)>, Error> {
        let (at, name) = match self.c.here() {
            b'"' => {
                self.c.i += 1;
                (self.c.i, self.c.quoted()?)
            }
            b'\'' => {
                self.c.i += 1;
                (self.c.i, self.single()?)
            }
            b'[' | b'{' | b'|' | b'>' => return Ok(None),
            _ => {
                let line = &self.c.s[self.c.i..self.c.line_end()];
                let end = line.char_indices().find(|&(n, c)| {
                    c == ':' && line[n + 1..].chars().next().is_none_or(char::is_whitespace)
                });
                let Some((n, _)) = end else { return Ok(None) };
                if line[..n].contains(" #") {
                    return Ok(None);
                }
                let at = self.c.i;
                self.c.i += n;
                (at, line[..n].trim_end().to_string())
            }
        };
        while self.c.here() == b' ' {
            self.c.i += 1;
        }
        let colon =
            self.c.here() == b':' && matches!(self.c.byte(1), b' ' | b'\n' | b'\r' | b'\t' | 0);
        self.c.i += colon as usize;
        Ok(colon.then_some((at, name)))
    }

    /// A value that begins on this line; what follows of it is at column
    /// `least` or beyond.
    fn inline(&mut self, least: usize, depth: usize) -> Result<Value, Error> {
        if matches!(self.c.here(), b'|' | b'>') {
            return self.text_block(least);
        }
        let v = self.flow(false, depth)?;
        self.c.blanks();
        if !matches!(self.c.here(), b'\n' | 0) {
            return self.c.fail("unexpected text after the value");
        }
        Ok(v)
    }

    /// `|` keeps the lines, `>` joins them; `-` drops the last line break.
    fn text_block(&mut self, least: usize) -> Result<Value, Error> {
        let keep = self.c.here() == b'|';
        self.c.i += 1;
        let strip = self.c.take("-");
        self.c.blanks();
        if self.c.here() != b'\n' {
            return self.c.fail("expected a new line after | or >");
        }
        self.c.i += 1;
        let (mut at, mut indent, mut lines) = (self.c.i, None, Vec::new());
        while !self.c.ended() {
            let end = self.c.line_end();
            let line = self.c.s[self.c.i..end].trim_end_matches('\r');
            let spaces = line.len() - line.trim_start_matches(' ').len();
            if !line.trim().is_empty() {
                if spaces < least {
                    break;
                }
                if indent.is_none() {
                    (at, indent) = (self.c.i + spaces, Some(spaces));
                }
                if spaces < indent.unwrap() {
                    return err(
                        self.c.i + spaces,
                        "this line is indented less than the first of its text",
                    );
                }
            }
            lines.push(line.get(indent.unwrap_or(0)..).unwrap_or(""));
            self.c.i = (end + 1).min(self.c.s.len());
        }
        while lines.last().is_some_and(|l| l.trim().is_empty()) {
            lines.pop();
        }
        let mut text = if keep {
            lines.join("\n")
        } else {
            lines
                .iter()
                .map(|l| if l.is_empty() { "\n" } else { l })
                .collect::<Vec<_>>()
                .join(" ")
                .replace(" \n ", "\n")
                .replace(" \n", "\n")
        };
        if !strip && !text.is_empty() {
            text.push('\n');
        }
        Ok(Value {
            at,
            kind: Kind::Text(text),
        })
    }

    /// The text between `'`; `''` is one quote. `i` is after the first.
    fn single(&mut self) -> Result<String, Error> {
        let start = self.c.i;
        let mut out = String::new();
        loop {
            let line = &self.c.s[self.c.i..self.c.line_end()];
            let Some(n) = line.find('\'') else {
                return err(start - 1, "this text has no closing quote on its line");
            };
            out.push_str(&line[..n]);
            self.c.i += n + 1;
            if self.c.here() != b'\'' {
                return Ok(out);
            }
            out.push('\'');
            self.c.i += 1;
        }
    }

    /// A value in one piece: brackets (over any lines), quotes or plain.
    /// `inside`: within brackets, where `,` `]` `}` end a plain text.
    fn flow(&mut self, inside: bool, depth: usize) -> Result<Value, Error> {
        if depth > MAX_DEPTH {
            return self.c.fail("too many nested levels");
        }
        let at = self.c.i;
        let kind = match self.c.here() {
            b'"' => {
                self.c.i += 1;
                return Ok(Value {
                    at: at + 1,
                    kind: Kind::Text(self.c.quoted()?),
                });
            }
            b'\'' => {
                self.c.i += 1;
                return Ok(Value {
                    at: at + 1,
                    kind: Kind::Text(self.single()?),
                });
            }
            b'[' => {
                self.c.i += 1;
                let mut list = Vec::new();
                while !self.closes(b']')? {
                    list.push(self.flow(true, depth + 1)?);
                    self.comma(b']')?;
                }
                Kind::List(list)
            }
            b'{' => {
                self.c.i += 1;
                let mut fields = Fields::new();
                while !self.closes(b'}')? {
                    let (at, name) = self.flow_key()?;
                    self.c.gaps();
                    let v = self.flow(true, depth + 1)?;
                    add(&mut fields, at, name, v)?;
                    self.comma(b'}')?;
                }
                Kind::Object(fields)
            }
            b'&' | b'*' | b'!' | b'%' | b'@' | b'`' | b'?' | b',' | b']' | b'}' | b'|' | b'>' => {
                return self.c.fail(format!(
                    "a text that begins with {} needs quotes",
                    self.c.here() as char
                ));
            }
            0 => return self.c.fail("the file ends too soon"),
            _ => scalar(self.plain(inside)?),
        };
        Ok(Value { at, kind })
    }

    /// Whether the brackets end here (and takes the end).
    fn closes(&mut self, end: u8) -> Result<bool, Error> {
        self.c.gaps();
        if self.c.ended() {
            return self
                .c
                .fail(format!("the file ends before this {}", end as char));
        }
        let found = self.c.here() == end;
        self.c.i += found as usize;
        Ok(found)
    }

    fn comma(&mut self, end: u8) -> Result<(), Error> {
        self.c.gaps();
        if self.c.ended() {
            return self
                .c
                .fail(format!("the file ends before this {}", end as char));
        }
        if self.c.take(",") || self.c.here() == end {
            Ok(())
        } else {
            self.c.fail(format!("expected , or {}", end as char))
        }
    }

    fn flow_key(&mut self) -> Result<(usize, String), Error> {
        let quotes = matches!(self.c.here(), b'"' | b'\'');
        let v = self.flow(true, MAX_DEPTH)?;
        let name = match v.kind {
            Kind::Text(t) => t,
            Kind::Object(_) | Kind::List(_) => return err(v.at, "expected a name"),
            _ => self.c.s[v.at..self.c.i].trim().to_string(),
        };
        self.c.gaps();
        if !self.c.take(":") {
            return self.c.fail("expected : after the name");
        }
        if !quotes && !matches!(self.c.here(), b' ' | b'\n' | b'\r' | b'\t') {
            return self.c.fail("put a space after :");
        }
        Ok((v.at, name))
    }

    /// A text without quotes: to the end of the line, or to what ends it.
    fn plain(&mut self, inside: bool) -> Result<&str, Error> {
        let start = self.c.i;
        let line = &self.c.s[start..self.c.line_end()];
        let mut end = line.len();
        let mut before = ' ';
        for (n, c) in line.char_indices() {
            let spaced = || line[n + 1..].chars().next().is_none_or(char::is_whitespace);
            if c == '#' && before.is_whitespace()
                || inside && (matches!(c, ',' | ']' | '}' | '[' | '{') || c == ':' && spaced())
            {
                end = n;
                break;
            }
            if c == ':' && spaced() {
                return err(start + n, "a text with \": \" inside needs quotes");
            }
            before = c;
        }
        let text = line[..end].trim_end();
        self.c.i = start + text.len();
        if text.is_empty() {
            self.c.fail("expected a value")
        } else {
            Ok(text)
        }
    }
}

/// What a plain text means.
fn scalar(t: &str) -> Kind {
    let digits = t.strip_prefix(['-', '+']).unwrap_or(t);
    match t {
        "null" | "Null" | "NULL" | "~" => return Kind::Null,
        "true" | "True" | "TRUE" => return Kind::Bool(true),
        "false" | "False" | "FALSE" => return Kind::Bool(false),
        _ => {}
    }
    if let Some(n) = t
        .strip_prefix("0x")
        .and_then(|h| u32::from_str_radix(h, 16).ok())
    {
        return Kind::Number(n as f64);
    }
    let number = digits.starts_with(|c: char| c.is_ascii_digit() || c == '.')
        && digits.contains(|c: char| c.is_ascii_digit());
    match t.parse::<f64>() {
        Ok(n) if number && n.is_finite() => Kind::Number(n),
        _ => Kind::Text(t.to_string()),
    }
}

#[cfg(test)]
mod tests {
    use super::super::value::position;
    use super::*;

    fn show(v: &Value) -> String {
        match &v.kind {
            Kind::Null => "null".into(),
            Kind::Bool(b) => b.to_string(),
            Kind::Number(n) => n.to_string(),
            Kind::Text(t) => format!("{t:?}"),
            Kind::List(l) => format!("[{}]", l.iter().map(show).collect::<Vec<_>>().join(", ")),
            Kind::Object(f) => format!(
                "{{{}}}",
                f.iter()
                    .map(|(_, n, v)| format!("{n}: {}", show(v)))
                    .collect::<Vec<_>>()
                    .join(", ")
            ),
        }
    }

    #[test]
    fn reads_yaml() {
        for (text, want) in [
            (
                "a: 1\nb: -2.5e1 # note\nc: 'it''s'\nd: \"x\\n\\u00e9\"\ne:\nf: ~",
                "{a: 1, b: -25, c: \"it's\", d: \"x\\né\", e: null, f: null}",
            ),
            (
                "---\n# hello\n\na:\n  b:\n    c: yes\n  d: true\ne: 0x1F",
                "{a: {b: {c: \"yes\"}, d: true}, e: 31}",
            ),
            (
                "- 1\n- - 2\n  - 3\n- a: 4\n  b: 5\n-\n  c: 6\n-",
                "[1, [2, 3], {a: 4, b: 5}, {c: 6}, null]",
            ),
            (
                "on:\n- event: broken\n  if: block == stone && y < 40\n  do:\n    - n += 1\n    - { say: \"a, b\", k: [x, 'y', 3] }\nz: 1",
                "{on: [{event: \"broken\", if: \"block == stone && y < 40\", do: [\"n += 1\", {say: \"a, b\", k: [\"x\", \"y\", 3]}]}], z: 1}",
            ),
            (
                "p: |\n  ab\n   c\n\n  d\nq: >-\n  one\n  two\nr: 2",
                "{p: \"ab\\n c\\n\\nd\\n\", q: \"one two\", r: 2}",
            ),
            (
                "{\"a\": [1, {\"b\":2},\n  null], # c\n \"d\" : \"\\ud83d\\ude00\",}",
                "{a: [1, {b: 2}, null], d: \"😀\"}",
            ),
            ("url: http://x.y/z#k", "{url: \"http://x.y/z#k\"}"),
            ("[]", "[]"),
            ("just text", "\"just text\""),
        ] {
            match parse(text) {
                Ok(v) => assert_eq!(show(&v), want, "{text}"),
                Err(e) => panic!("{text}\n{:?} {}", position(text, e.at), e.what),
            }
        }
        // Windows line endings change nothing.
        let t = "a: 1\nb:\n  - x\n  - |\n    k\n    l\n";
        assert_eq!(
            show(&parse(t).unwrap()),
            show(&parse(&t.replace('\n', "\r\n")).unwrap())
        );
    }

    #[test]
    fn says_where_yaml_is_wrong() {
        // ^ marks where the mistake must be reported.
        for (marked, words) in [
            ("a: 1\n^a: 2", "repeated"),
            ("a: 1\n  ^b: 2", "indented too much"),
            ("a:\n^\tb: 2", "tabs"),
            ("a: ^!x", "needs quotes"),
            ("a: ^*x", "needs quotes"),
            ("a: b^: c", "needs quotes"),
            ("a: [1, 2^", "ends before"),
            ("a: {b: 1 c^: 2}", "expected ,"),
            ("a: ^\"x", "closing quote"),
            ("a: \"x\" ^y", "after the value"),
            ("a: 1\n^b", "name: value"),
            ("a: \"\\^q\"", "unknown escape"),
            ("- 1\n^b: 2", "indentation"),
            ("^", "empty"),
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
        for deep in [
            "[".repeat(100_000),
            "- ".repeat(100_000),
            "{a: ".repeat(50_000),
        ] {
            assert!(
                parse(&deep).is_err(),
                "deep nesting must not overflow the stack"
            );
        }
    }
}
