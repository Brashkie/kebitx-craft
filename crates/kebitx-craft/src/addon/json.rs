//! JSON reader (RFC 8259) that remembers where everything is, so that an
//! add-on's mistakes are reported by line and column.

/// A mistake in an add-on, at a byte of its text.
#[derive(Debug, PartialEq)]
pub struct Error {
    pub at: usize,
    pub what: String,
}

pub fn err<T>(at: usize, what: impl Into<String>) -> Result<T, Error> {
    Err(Error { at, what: what.into() })
}

#[derive(Debug, PartialEq)]
pub struct Value {
    /// Where it starts (for strings: the first character inside).
    pub at: usize,
    pub kind: Kind,
}

#[derive(Debug, PartialEq)]
pub enum Kind {
    Null,
    Bool(bool),
    Number(f64),
    Text(String),
    List(Vec<Value>),
    /// In the order written; names are unique.
    Object(Vec<(usize, String, Value)>),
}

impl Kind {
    pub fn name(&self) -> &'static str {
        match self {
            Kind::Null => "null",
            Kind::Bool(_) => "true/false",
            Kind::Number(_) => "a number",
            Kind::Text(_) => "a text",
            Kind::List(_) => "a list",
            Kind::Object(_) => "an object",
        }
    }
}

const MAX_DEPTH: usize = 64;

struct Reader<'a> {
    s: &'a [u8],
    i: usize,
}

pub fn parse(text: &str) -> Result<Value, Error> {
    // Some editors put a byte-order mark first.
    let skip = if text.starts_with('\u{feff}') { 3 } else { 0 };
    let mut r = Reader { s: text.as_bytes(), i: skip };
    let v = r.value(0)?;
    r.space();
    if r.i < r.s.len() { err(r.i, "unexpected text after the end") } else { Ok(v) }
}

/// (line, column) of a byte, both from 1.
pub fn position(text: &str, at: usize) -> (usize, usize) {
    let before = &text.as_bytes()[..at.min(text.len())];
    let start = before.iter().rposition(|&b| b == b'\n').map_or(0, |p| p + 1);
    (before.iter().filter(|&&b| b == b'\n').count() + 1, String::from_utf8_lossy(&before[start..]).chars().count() + 1)
}

impl Reader<'_> {
    fn space(&mut self) {
        while self.s.get(self.i).is_some_and(|b| matches!(b, b' ' | b'\t' | b'\n' | b'\r')) {
            self.i += 1;
        }
    }

    fn peek(&mut self) -> Option<u8> {
        self.space();
        self.s.get(self.i).copied()
    }

    fn expect(&mut self, b: u8) -> Result<(), Error> {
        if self.peek() == Some(b) {
            self.i += 1;
            Ok(())
        } else {
            err(self.i, format!("expected '{}'", b as char))
        }
    }

    fn value(&mut self, depth: usize) -> Result<Value, Error> {
        if depth > MAX_DEPTH {
            return err(self.i, "too many nested levels");
        }
        let first = self.peek();
        let mut at = self.i;
        let kind = match first {
            Some(b'"') => {
                at += 1;
                Kind::Text(self.text()?)
            }
            Some(b'[') => {
                self.i += 1;
                let mut list = Vec::new();
                if self.peek() == Some(b']') {
                    self.i += 1;
                } else {
                    loop {
                        list.push(self.value(depth + 1)?);
                        if self.peek() == Some(b',') {
                            self.i += 1;
                        } else {
                            self.expect(b']')?;
                            break;
                        }
                    }
                }
                Kind::List(list)
            }
            Some(b'{') => {
                self.i += 1;
                let mut fields: Vec<(usize, String, Value)> = Vec::new();
                if self.peek() == Some(b'}') {
                    self.i += 1;
                } else {
                    loop {
                        if self.peek() != Some(b'"') {
                            return err(self.i, "expected a name in quotes");
                        }
                        let at = self.i + 1;
                        let name = self.text()?;
                        if fields.iter().any(|f| f.1 == name) {
                            return err(at, format!("\"{name}\" is repeated"));
                        }
                        self.expect(b':')?;
                        fields.push((at, name, self.value(depth + 1)?));
                        if self.peek() == Some(b',') {
                            self.i += 1;
                        } else {
                            self.expect(b'}')?;
                            break;
                        }
                    }
                }
                Kind::Object(fields)
            }
            Some(b'-' | b'0'..=b'9') => {
                let end = self.s[self.i..].iter().position(|b| !matches!(b, b'0'..=b'9' | b'-' | b'+' | b'.' | b'e' | b'E'));
                let word = &self.s[self.i..end.map_or(self.s.len(), |e| self.i + e)];
                let word = std::str::from_utf8(word).unwrap_or("");
                let digits = word.strip_prefix('-').unwrap_or(word);
                // What Rust accepts and JSON does not: 01, 1., .5
                let strict = digits.starts_with(|c: char| c.is_ascii_digit())
                    && !(digits.len() > 1 && digits.starts_with('0') && digits.as_bytes()[1].is_ascii_digit())
                    && !digits.contains(".e")
                    && !digits.contains(".E")
                    && !digits.ends_with('.');
                match word.parse::<f64>() {
                    Ok(n) if strict && n.is_finite() => {
                        self.i += word.len();
                        Kind::Number(n)
                    }
                    _ => return err(self.i, "not a valid number"),
                }
            }
            Some(_) => {
                let words = [("true", Kind::Bool(true)), ("false", Kind::Bool(false)), ("null", Kind::Null)];
                let Some((w, k)) = words.into_iter().find(|(w, _)| self.s[self.i..].starts_with(w.as_bytes())) else {
                    return err(self.i, "expected a value");
                };
                self.i += w.len();
                k
            }
            None => return err(self.i, "the file ends too soon"),
        };
        Ok(Value { at, kind })
    }

    /// A string; `i` is at its opening quote.
    fn text(&mut self) -> Result<String, Error> {
        let start = self.i;
        self.i += 1;
        let mut out = Vec::new();
        loop {
            let Some(&b) = self.s.get(self.i) else { return err(start, "this text has no closing quote") };
            self.i += 1;
            match b {
                b'"' => break,
                b'\\' => {
                    let Some(&e) = self.s.get(self.i) else { return err(start, "this text has no closing quote") };
                    self.i += 1;
                    let c = match e {
                        b'"' | b'\\' | b'/' => e as char,
                        b'b' => '\u{8}',
                        b'f' => '\u{c}',
                        b'n' => '\n',
                        b'r' => '\r',
                        b't' => '\t',
                        b'u' => {
                            let hi = self.hex4()?;
                            let code = if (0xD800..0xDC00).contains(&hi) && self.s[self.i..].starts_with(b"\\u") {
                                self.i += 2;
                                let lo = self.hex4()?;
                                if !(0xDC00..0xE000).contains(&lo) {
                                    return err(self.i - 4, "not a valid \\u pair");
                                }
                                0x10000 + ((hi - 0xD800) << 10) + (lo - 0xDC00)
                            } else {
                                hi
                            };
                            match char::from_u32(code) {
                                Some(c) => c,
                                None => return err(self.i - 4, "not a valid \\u character"),
                            }
                        }
                        _ => return err(self.i - 1, "unknown escape after \\"),
                    };
                    out.extend_from_slice(c.encode_utf8(&mut [0; 4]).as_bytes());
                }
                0..=0x1F => return err(self.i - 1, "a text cannot span lines: use \\n"),
                _ => out.push(b),
            }
        }
        // The input was UTF-8 and is only ever cut at ASCII characters.
        Ok(String::from_utf8(out).expect("UTF-8 in, UTF-8 out"))
    }

    fn hex4(&mut self) -> Result<u32, Error> {
        let h = self.s.get(self.i..self.i + 4).filter(|h| h.iter().all(u8::is_ascii_hexdigit));
        let Some(h) = h else { return err(self.i, "\\u needs 4 hexadecimal digits") };
        self.i += 4;
        Ok(h.iter().fold(0, |v, &b| v * 16 + (b as char).to_digit(16).unwrap()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_json_and_says_where_it_is_wrong() {
        let v = parse("{ \"a\": [1, -2.5e1, true, null], \"ñ\\u00e9\\ud83d\\ude00\": \"x\\n\\\"\" }").unwrap();
        let Kind::Object(f) = &v.kind else { panic!() };
        let Kind::List(l) = &f[0].2.kind else { panic!() };
        assert_eq!(l.iter().map(|v| &v.kind).collect::<Vec<_>>(), [&Kind::Number(1.0), &Kind::Number(-25.0), &Kind::Bool(true), &Kind::Null]);
        assert_eq!((f[1].1.as_str(), &f[1].2.kind), ("ñé😀", &Kind::Text("x\n\"".into())));
        for (bad, line, col) in [
            ("{\n  \"a\": 1,\n  \"a\": 2 }", 3, 4),
            ("[1, 2", 1, 6),
            ("[01]", 1, 2),
            ("{ a: 1 }", 1, 3),
            ("\"ñ\\q\"", 1, 4),
            ("[1] 2", 1, 5),
            ("\"\\ud800\"", 1, 4),
            ("", 1, 1),
            ("[1,]", 1, 4),
        ] {
            let e = parse(bad).unwrap_err();
            assert_eq!(position(bad, e.at), (line, col), "{bad}: {e:?}");
        }
        assert!(parse(&"[".repeat(100_000)).is_err(), "deep nesting must not overflow the stack");
    }
}
