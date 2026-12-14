//! PDF objects and their syntax (ISO 32000-1 §7.2, §7.3): the lexer shared by the file's
//! indirect objects, content streams and CMaps, and the objects it builds.
//!
//! Role: parse pdf

use super::{PdfError, R, bad};

/// A dictionary: its entries in file order (dictionaries are small; looked up linearly).
pub(crate) type Dict = Vec<(Vec<u8>, Obj)>;

/// A PDF object. A stream keeps its dictionary and the byte range of its raw data in the file.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Obj {
    Null,
    Bool(bool),
    Int(i64),
    Real(f64),
    Str(Vec<u8>),
    Name(Vec<u8>),
    Array(Vec<Obj>),
    Dict(Dict),
    Ref(u32),
    Stream(Dict, usize, usize),
}

impl Obj {
    pub(crate) fn number(&self) -> Option<f64> {
        match self {
            Obj::Int(i) => Some(*i as f64),
            Obj::Real(r) if r.is_finite() => Some(*r),
            _ => None,
        }
    }

    pub(crate) fn int(&self) -> Option<i64> {
        match self {
            Obj::Int(i) => Some(*i),
            _ => None,
        }
    }

    pub(crate) fn name(&self) -> Option<&[u8]> {
        match self {
            Obj::Name(n) => Some(n),
            _ => None,
        }
    }

    pub(crate) fn dict(&self) -> Option<&Dict> {
        match self {
            Obj::Dict(d) | Obj::Stream(d, _, _) => Some(d),
            _ => None,
        }
    }
}

/// The value of `key` in a dictionary (unresolved).
pub(crate) fn get<'d>(d: &'d Dict, key: &[u8]) -> Option<&'d Obj> {
    d.iter().find(|(k, _)| k == key).map(|(_, v)| v)
}

/// A lexical token.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Tok<'a> {
    Int(i64),
    Real(f64),
    Str(Vec<u8>),
    Name(Vec<u8>),
    ArrOpen,
    ArrClose,
    DictOpen,
    DictClose,
    /// A keyword or operator (`obj`, `R`, `Tj`, `true`, …), and the stray `{`, `}` of
    /// PostScript calculator functions.
    Word(&'a [u8]),
}

pub(crate) fn is_space(c: u8) -> bool {
    matches!(c, 0 | 9 | 10 | 12 | 13 | 32)
}

fn is_delim(c: u8) -> bool {
    matches!(
        c,
        b'(' | b')' | b'<' | b'>' | b'[' | b']' | b'{' | b'}' | b'/' | b'%'
    )
}

fn is_regular(c: u8) -> bool {
    !is_space(c) && !is_delim(c)
}

fn hex(c: u8) -> Option<u8> {
    match c {
        b'0'..=b'9' => Some(c - b'0'),
        b'a'..=b'f' => Some(c - b'a' + 10),
        b'A'..=b'F' => Some(c - b'A' + 10),
        _ => None,
    }
}

/// Nesting of arrays and dictionaries a parse accepts.
const MAX_NESTING: usize = 64;

/// A cursor over PDF syntax.
pub(crate) struct Lexer<'a> {
    pub(crate) data: &'a [u8],
    pub(crate) pos: usize,
}

impl<'a> Lexer<'a> {
    pub(crate) fn new(data: &'a [u8], pos: usize) -> Self {
        Lexer { data, pos }
    }

    fn peek(&self) -> Option<u8> {
        self.data.get(self.pos).copied()
    }

    pub(crate) fn skip_space(&mut self) {
        while let Some(c) = self.peek() {
            if is_space(c) {
                self.pos += 1;
            } else if c == b'%' {
                while let Some(c) = self.peek() {
                    if c == b'\n' || c == b'\r' {
                        break;
                    }
                    self.pos += 1;
                }
            } else {
                break;
            }
        }
    }

    /// The next token, `None` at the end.
    pub(crate) fn token(&mut self) -> R<Option<Tok<'a>>> {
        self.skip_space();
        let Some(c) = self.peek() else {
            return Ok(None);
        };
        let start = self.pos;
        self.pos += 1;
        Ok(Some(match c {
            b'[' => Tok::ArrOpen,
            b']' => Tok::ArrClose,
            b'<' if self.peek() == Some(b'<') => {
                self.pos += 1;
                Tok::DictOpen
            }
            b'>' if self.peek() == Some(b'>') => {
                self.pos += 1;
                Tok::DictClose
            }
            b'<' => Tok::Str(self.hex_string()?),
            b'(' => Tok::Str(self.literal_string()?),
            b'/' => Tok::Name(self.name()),
            b'{' | b'}' => Tok::Word(self.data.get(start..self.pos).unwrap_or_default()),
            b'0'..=b'9' | b'+' | b'-' | b'.' => {
                while self.peek().is_some_and(is_regular) {
                    self.pos += 1;
                }
                let raw = self.data.get(start..self.pos).unwrap_or_default();
                number(raw)
            }
            _ if is_regular(c) => {
                while self.peek().is_some_and(is_regular) {
                    self.pos += 1;
                }
                Tok::Word(self.data.get(start..self.pos).unwrap_or_default())
            }
            _ => return bad(format!("unexpected byte {c:#04x} at offset {start}")),
        }))
    }

    fn name(&mut self) -> Vec<u8> {
        let mut out = Vec::new();
        while let Some(c) = self.peek() {
            if !is_regular(c) {
                break;
            }
            self.pos += 1;
            if c == b'#'
                && let (Some(h), Some(l)) = (
                    self.data.get(self.pos).copied().and_then(hex),
                    self.data.get(self.pos + 1).copied().and_then(hex),
                )
            {
                out.push(h * 16 + l);
                self.pos += 2;
            } else {
                out.push(c);
            }
        }
        out
    }

    fn hex_string(&mut self) -> R<Vec<u8>> {
        let mut out = Vec::new();
        let mut high: Option<u8> = None;
        loop {
            let Some(c) = self.peek() else {
                return bad("unterminated hexadecimal string");
            };
            self.pos += 1;
            if c == b'>' {
                break;
            }
            if is_space(c) {
                continue;
            }
            let Some(v) = hex(c) else {
                return bad(format!("byte {c:#04x} in a hexadecimal string"));
            };
            match high.take() {
                Some(h) => out.push(h * 16 + v),
                None => high = Some(v),
            }
        }
        if let Some(h) = high {
            out.push(h * 16);
        }
        Ok(out)
    }

    fn literal_string(&mut self) -> R<Vec<u8>> {
        let mut out = Vec::new();
        let mut depth = 1usize;
        loop {
            let Some(c) = self.peek() else {
                return bad("unterminated string");
            };
            self.pos += 1;
            match c {
                b'(' => {
                    depth += 1;
                    out.push(c);
                }
                b')' => {
                    depth -= 1;
                    if depth == 0 {
                        break;
                    }
                    out.push(c);
                }
                b'\r' => {
                    if self.peek() == Some(b'\n') {
                        self.pos += 1;
                    }
                    out.push(b'\n');
                }
                b'\\' => {
                    let Some(e) = self.peek() else {
                        return bad("unterminated string");
                    };
                    self.pos += 1;
                    match e {
                        b'n' => out.push(b'\n'),
                        b'r' => out.push(b'\r'),
                        b't' => out.push(b'\t'),
                        b'b' => out.push(8),
                        b'f' => out.push(12),
                        b'0'..=b'7' => {
                            let mut v = u32::from(e - b'0');
                            for _ in 0..2 {
                                match self.peek() {
                                    Some(d @ b'0'..=b'7') => {
                                        v = v * 8 + u32::from(d - b'0');
                                        self.pos += 1;
                                    }
                                    _ => break,
                                }
                            }
                            out.push((v & 0xff) as u8);
                        }
                        b'\r' => {
                            if self.peek() == Some(b'\n') {
                                self.pos += 1;
                            }
                        }
                        b'\n' => {}
                        other => out.push(other),
                    }
                }
                _ => out.push(c),
            }
        }
        Ok(out)
    }
}

fn number(raw: &[u8]) -> Tok<'_> {
    let text = std::str::from_utf8(raw).unwrap_or("");
    if !raw.contains(&b'.')
        && let Ok(i) = text.parse::<i64>()
    {
        return Tok::Int(i);
    }
    match text.parse::<f64>() {
        Ok(r) if r.is_finite() => Tok::Real(r),
        // malformed numbers (`--5`, `1.2.3`) read as 0, as readers commonly do
        _ => Tok::Real(0.0),
    }
}

/// Reads one object whose first token is `first`; `refs` reads `n g R` as a reference (file
/// objects; content streams have none).
pub(crate) fn object<'a>(lex: &mut Lexer<'a>, first: Tok<'a>, refs: bool, depth: usize) -> R<Obj> {
    if depth > MAX_NESTING {
        return bad("objects nested too deep");
    }
    Ok(match first {
        Tok::Int(i) => {
            if refs && let Some(r) = reference(lex, i)? {
                return Ok(r);
            }
            Obj::Int(i)
        }
        Tok::Real(r) => Obj::Real(r),
        Tok::Str(s) => Obj::Str(s),
        Tok::Name(n) => Obj::Name(n),
        Tok::ArrOpen => {
            let mut items = Vec::new();
            loop {
                match lex.token()? {
                    None => return bad("unterminated array"),
                    Some(Tok::ArrClose) => break,
                    Some(t) => items.push(object(lex, t, refs, depth + 1)?),
                }
            }
            Obj::Array(items)
        }
        Tok::DictOpen => Obj::Dict(dict_body(lex, refs, depth)?),
        Tok::Word(b"true") => Obj::Bool(true),
        Tok::Word(b"false") => Obj::Bool(false),
        Tok::Word(b"null") => Obj::Null,
        Tok::Word(w) => {
            return bad(format!(
                "unexpected keyword `{}` at offset {}",
                String::from_utf8_lossy(w),
                lex.pos
            ));
        }
        Tok::ArrClose | Tok::DictClose => {
            return bad(format!("unexpected end of a container at offset {}", lex.pos));
        }
    })
}

/// A dictionary's entries after its `<<`.
fn dict_body(lex: &mut Lexer<'_>, refs: bool, depth: usize) -> R<Dict> {
    let mut d = Dict::new();
    loop {
        match lex.token()? {
            None => return bad("unterminated dictionary"),
            Some(Tok::DictClose) => break,
            Some(Tok::Name(k)) => {
                let Some(t) = lex.token()? else {
                    return bad("unterminated dictionary");
                };
                if t == Tok::DictClose {
                    // a key without a value: read as null
                    d.push((k, Obj::Null));
                    break;
                }
                let v = object(lex, t, refs, depth + 1)?;
                d.push((k, v));
            }
            Some(_) => {
                return bad(format!(
                    "a dictionary key that is not a name at offset {}",
                    lex.pos
                ));
            }
        }
    }
    Ok(d)
}

/// `n g R` after the integer `n`: the reference, or `None` (the lexer left where it was).
fn reference(lex: &mut Lexer<'_>, n: i64) -> R<Option<Obj>> {
    let save = lex.pos;
    let is_ref = matches!(lex.token(), Ok(Some(Tok::Int(g))) if (0..=65_535).contains(&g))
        && matches!(lex.token(), Ok(Some(Tok::Word(b"R"))));
    if is_ref && let Ok(num) = u32::try_from(n) {
        return Ok(Some(Obj::Ref(num)));
    }
    lex.pos = save;
    Ok(None)
}

/// The next whole object, or an error at the end.
pub(crate) fn next_object(lex: &mut Lexer<'_>, refs: bool) -> R<Obj> {
    match lex.token()? {
        Some(t) => object(lex, t, refs, 0),
        None => Err(PdfError::Malformed("unexpected end of data".into())),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse(s: &str) -> Obj {
        next_object(&mut Lexer::new(s.as_bytes(), 0), true).unwrap()
    }

    #[test]
    fn objects_read_as_the_syntax_says() {
        assert_eq!(parse("(a\\(b\\)\\101\\\nc)"), Obj::Str(b"a(b)Ac".to_vec()));
        assert_eq!(parse("<48 65 6c6>"), Obj::Str(b"Hel`".to_vec()));
        assert_eq!(parse("/A#20B"), Obj::Name(b"A B".to_vec()));
        assert_eq!(
            parse("[1 0 R 2 -3.5 /N]"),
            Obj::Array(vec![
                Obj::Ref(1),
                Obj::Int(2),
                Obj::Real(-3.5),
                Obj::Name(b"N".to_vec())
            ])
        );
        assert_eq!(
            parse("<</K (v) % comment\n /L [true null]>>"),
            Obj::Dict(vec![
                (b"K".to_vec(), Obj::Str(b"v".to_vec())),
                (b"L".to_vec(), Obj::Array(vec![Obj::Bool(true), Obj::Null])),
            ])
        );
    }

    #[test]
    fn hostile_syntax_is_an_error() {
        for s in ["(abc", "<4g>", "[1 2", "<</K>", "<<1 2>>", &"[".repeat(1000)] {
            assert!(
                next_object(&mut Lexer::new(s.as_bytes(), 0), true).is_err(),
                "{s}"
            );
        }
    }
}
