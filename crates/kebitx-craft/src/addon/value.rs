//! What an add-on file says, whatever it is written in: `yaml` and `toml`
//! both end here. Every value remembers where it is in the text, so that
//! mistakes are reported by line and column.

/// A mistake in an add-on, at a byte of its text.
#[derive(Debug, PartialEq)]
pub struct Error {
    pub at: usize,
    pub what: String,
}

pub fn err<T>(at: usize, what: impl Into<String>) -> Result<T, Error> {
    Err(Error {
        at,
        what: what.into(),
    })
}

#[derive(Clone, Debug, PartialEq)]
pub struct Value {
    /// Where it starts (for texts in quotes: the first character inside).
    pub at: usize,
    pub kind: Kind,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Kind {
    Null,
    Bool(bool),
    Number(f64),
    Text(String),
    List(Vec<Value>),
    Object(Fields),
}

/// Fields in the order written; names are unique.
pub type Fields = Vec<(usize, String, Value)>;

impl Kind {
    pub fn name(&self) -> &'static str {
        match self {
            Kind::Null => "nothing",
            Kind::Bool(_) => "true/false",
            Kind::Number(_) => "a number",
            Kind::Text(_) => "a text",
            Kind::List(_) => "a list",
            Kind::Object(_) => "a group of fields",
        }
    }
}

/// Most levels of values inside values.
pub const MAX_DEPTH: usize = 64;

/// Adds a field, unless its name is already there.
pub fn add(fields: &mut Fields, at: usize, name: String, v: Value) -> Result<(), Error> {
    if fields.iter().any(|f| f.1 == name) {
        return err(at, format!("\"{name}\" is repeated"));
    }
    fields.push((at, name, v));
    Ok(())
}

/// (line, column) of a byte, both from 1.
pub fn position(text: &str, at: usize) -> (usize, usize) {
    let before = &text.as_bytes()[..at.min(text.len())];
    let start = before
        .iter()
        .rposition(|&b| b == b'\n')
        .map_or(0, |p| p + 1);
    (
        before.iter().filter(|&&b| b == b'\n').count() + 1,
        String::from_utf8_lossy(&before[start..]).chars().count() + 1,
    )
}

/// A place in the text, with what both languages read alike.
pub struct Cursor<'a> {
    pub s: &'a str,
    pub i: usize,
}

impl<'a> Cursor<'a> {
    pub fn new(s: &'a str) -> Cursor<'a> {
        // Some editors put a byte-order mark first.
        Cursor {
            s,
            i: if s.starts_with('\u{feff}') { 3 } else { 0 },
        }
    }

    /// The byte here, or 0 at the end.
    pub fn here(&self) -> u8 {
        self.byte(0)
    }

    pub fn byte(&self, ahead: usize) -> u8 {
        self.s.as_bytes().get(self.i + ahead).copied().unwrap_or(0)
    }

    pub fn ended(&self) -> bool {
        self.i >= self.s.len()
    }

    pub fn rest(&self) -> &'a str {
        &self.s[self.i..]
    }

    /// Takes `word` if it comes next.
    pub fn take(&mut self, word: &str) -> bool {
        let found = self.rest().starts_with(word);
        self.i += if found { word.len() } else { 0 };
        found
    }

    pub fn fail<T>(&self, what: impl Into<String>) -> Result<T, Error> {
        err(self.i, what)
    }

    /// Spaces and tabs on this line, and a comment if there is one.
    pub fn blanks(&mut self) {
        while matches!(self.here(), b' ' | b'\t' | b'\r') {
            self.i += 1;
        }
        if self.here() == b'#' {
            self.i = self.line_end();
        }
    }

    /// Everything that means nothing, over any number of lines.
    pub fn gaps(&mut self) {
        loop {
            self.blanks();
            if self.here() != b'\n' {
                return;
            }
            self.i += 1;
        }
    }

    pub fn line_end(&self) -> usize {
        self.rest().find('\n').map_or(self.s.len(), |n| self.i + n)
    }

    /// Bytes from the start of the line.
    pub fn column(&self) -> usize {
        self.i - self.s[..self.i].rfind('\n').map_or(0, |n| n + 1)
    }

    /// The character after a backslash (already taken).
    pub fn escape(&mut self, out: &mut String) -> Result<(), Error> {
        let at = self.i;
        let Some(c) = self.rest().chars().next() else {
            return err(at, "the text ends after \\");
        };
        self.i += c.len_utf8();
        out.push(match c {
            '"' | '\\' | '/' => c,
            'b' => '\u{8}',
            'f' => '\u{c}',
            'n' => '\n',
            'r' => '\r',
            't' => '\t',
            'e' => '\u{1b}',
            'x' => return self.unicode(2, out),
            'U' => return self.unicode(8, out),
            'u' => return self.unicode(4, out),
            _ => return err(at, "unknown escape after \\"),
        });
        Ok(())
    }

    fn unicode(&mut self, digits: usize, out: &mut String) -> Result<(), Error> {
        let at = self.i;
        let hex = |c: &mut Self| -> Option<u32> {
            let h =
                c.s.get(c.i..c.i + digits)
                    .filter(|h| h.bytes().all(|b| b.is_ascii_hexdigit()))?;
            c.i += digits;
            u32::from_str_radix(h, 16).ok()
        };
        let Some(mut code) = hex(self) else {
            return err(at, format!("expected {digits} hexadecimal digits"));
        };
        // JSON writes characters beyond ￿ as two halves.
        if digits == 4 && (0xD800..0xDC00).contains(&code) && self.take("\\u") {
            match hex(self) {
                Some(low @ 0xDC00..0xE000) => {
                    code = 0x10000 + ((code - 0xD800) << 10) + (low - 0xDC00)
                }
                _ => return err(at, "not a valid \\u pair"),
            }
        }
        match char::from_u32(code) {
            Some(c) => out.push(c),
            None => return err(at, "not a valid character"),
        }
        Ok(())
    }

    /// A text between `"` on one line; `i` is after the first.
    pub fn quoted(&mut self) -> Result<String, Error> {
        let start = self.i;
        let mut out = String::new();
        loop {
            let Some(c) = self.rest().chars().next().filter(|&c| c != '\n') else {
                return err(
                    start.saturating_sub(1),
                    "this text has no closing quote on its line",
                );
            };
            self.i += c.len_utf8();
            match c {
                '"' => return Ok(out),
                '\\' => self.escape(&mut out)?,
                _ => out.push(c),
            }
        }
    }
}
