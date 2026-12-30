//! A bounded JSON reader producing M values (`Json.Document`): objects become
//! records, arrays lists, numbers numbers.

use std::borrow::Cow;
use std::collections::HashMap;
use std::rc::Rc;

use super::value::{Record, Value};

pub(crate) struct JsonError(pub String);

/// Fields of an object from which their names are looked up by hash.
const MANY_FIELDS: usize = 32;

struct P<'a> {
    text: &'a str,
    /// The bytes of `text`.
    s: &'a [u8],
    pos: usize,
    depth: usize,
    max_depth: usize,
    items: usize,
    max_items: usize,
    /// The last object read at each depth: the next one there often has the same names.
    shapes: Vec<Option<Rc<Shape>>>,
}

/// The names of an object's fields.
struct Shape {
    names: Rc<Vec<Rc<str>>>,
    /// Each one as a key of the text, quotes included, up to the first one with an escape there.
    keys: Vec<String>,
}

impl Shape {
    fn new(names: Vec<Rc<str>>) -> Self {
        let keys = names.iter().map_while(|n| key_text(n)).collect();
        Self {
            names: Rc::new(names),
            keys,
        }
    }
}

/// `name` as a key of a JSON text; `None` when it has an escape there.
pub(crate) fn key_text(name: &str) -> Option<String> {
    let plain = !name.bytes().any(|c| c == b'"' || c == b'\\' || c < 0x20);
    plain.then(|| format!("\"{name}\""))
}

/// Parses JSON text. `max_depth` bounds nesting and `max_items` the total number of values.
pub(crate) fn parse(text: &str, max_depth: usize, max_items: usize) -> Result<Value, JsonError> {
    let mut p = P {
        text,
        s: text.as_bytes(),
        pos: 0,
        depth: 0,
        max_depth,
        items: 0,
        max_items,
        shapes: Vec::new(),
    };
    p.ws();
    let v = p.value()?;
    p.ws();
    if p.pos != p.s.len() {
        return Err(p.err("unexpected text after the JSON value"));
    }
    Ok(v)
}

impl<'a> P<'a> {
    fn err(&self, m: &str) -> JsonError {
        JsonError(format!("{m} (at byte {})", self.pos))
    }

    fn peek(&self) -> Option<u8> {
        self.s.get(self.pos).copied()
    }

    fn ws(&mut self) {
        while matches!(self.peek(), Some(b' ' | b'\t' | b'\r' | b'\n')) {
            self.pos += 1;
        }
    }

    fn lit(&mut self, word: &str, v: Value) -> Result<Value, JsonError> {
        if self.s.get(self.pos..self.pos + word.len()) == Some(word.as_bytes()) {
            self.pos += word.len();
            Ok(v)
        } else {
            Err(self.err("invalid literal"))
        }
    }

    fn value(&mut self) -> Result<Value, JsonError> {
        self.items += 1;
        if self.items > self.max_items {
            return Err(JsonError(format!("more than {} JSON values", self.max_items)));
        }
        match self.peek() {
            Some(b'{') => self.nested(true),
            Some(b'[') => self.nested(false),
            Some(b'"') => Ok(Value::text(&*self.string_of()?)),
            Some(b't') => self.lit("true", Value::Logical(true)),
            Some(b'f') => self.lit("false", Value::Logical(false)),
            Some(b'n') => self.lit("null", Value::Null),
            Some(b'-' | b'0'..=b'9') => self.number(),
            _ => Err(self.err("expected a JSON value")),
        }
    }

    fn nested(&mut self, object: bool) -> Result<Value, JsonError> {
        self.depth += 1;
        if self.depth > self.max_depth {
            return Err(JsonError(format!("JSON nested deeper than {}", self.max_depth)));
        }
        self.pos += 1;
        self.ws();
        let v = if object { self.object()? } else { self.array()? };
        self.depth -= 1;
        Ok(v)
    }

    /// After a value: whether another follows (after a `,`), else the `close` read.
    fn more(&mut self, close: u8) -> Result<bool, JsonError> {
        self.ws();
        match self.peek() {
            Some(b',') => self.pos += 1,
            Some(c) if c == close => {
                self.pos += 1;
                return Ok(false);
            }
            _ => return Err(self.err("expected `,` or a closing bracket")),
        }
        self.ws();
        Ok(true)
    }

    fn array(&mut self) -> Result<Value, JsonError> {
        let mut items: Vec<Value> = Vec::new();
        if self.peek() == Some(b']') {
            self.pos += 1;
            return Ok(Value::list(items));
        }
        loop {
            items.push(self.value()?);
            if !self.more(b']')? {
                return Ok(Value::list(items));
            }
        }
    }

    fn object(&mut self) -> Result<Value, JsonError> {
        let last = self.shapes.get(self.depth).cloned().flatten();
        let expected = last.as_deref().map_or(&[][..], |l| l.keys.as_slice());
        let mut values: Vec<Value> = Vec::with_capacity(expected.len());
        // the names, once one is not the last object's in the same place
        let mut names: Option<Vec<Rc<str>>> = None;
        // their places, once there are too many to look through for each new one
        let mut places: HashMap<Rc<str>, usize> = HashMap::new();
        let mut more = self.peek() != Some(b'}');
        if !more {
            self.pos += 1;
        }
        while more {
            if self.peek() != Some(b'"') {
                return Err(self.err("expected a field name"));
            }
            let same = expected
                .get(values.len())
                .filter(|_| names.is_none())
                .filter(|k| {
                    self.s
                        .get(self.pos..)
                        .is_some_and(|s| s.starts_with(k.as_bytes()))
                });
            let k = match same {
                Some(k) => {
                    self.pos += k.len();
                    None
                }
                None => Some(self.string_of()?),
            };
            self.ws();
            if self.peek() != Some(b':') {
                return Err(self.err("expected `:`"));
            }
            self.pos += 1;
            self.ws();
            let v = self.value()?;
            match k {
                None => values.push(v),
                Some(k) => {
                    let names = names.get_or_insert_with(|| {
                        let before = last.iter().flat_map(|l| l.names.iter());
                        before.take(values.len()).cloned().collect()
                    });
                    // A repeated key keeps the last value, in the first key's position.
                    let place = if places.is_empty() {
                        names.iter().position(|n| **n == *k)
                    } else {
                        places.get(&*k).copied()
                    };
                    match place {
                        Some(i) => {
                            if let Some(slot) = values.get_mut(i) {
                                *slot = v;
                            }
                        }
                        None => {
                            let k: Rc<str> = Rc::from(&*k);
                            if !places.is_empty() {
                                places.insert(Rc::clone(&k), names.len());
                            }
                            names.push(k);
                            values.push(v);
                            if places.is_empty() && names.len() >= MANY_FIELDS {
                                places = names.iter().cloned().zip(0..).collect();
                            }
                        }
                    }
                }
            }
            more = self.more(b'}')?;
        }
        let names = match (names, last) {
            (None, Some(l)) if l.names.len() == values.len() => Rc::clone(&l.names),
            (names, last) => {
                let names = names.unwrap_or_else(|| {
                    let before = last.iter().flat_map(|l| l.names.iter());
                    before.take(values.len()).cloned().collect()
                });
                let shape = Rc::new(Shape::new(names));
                let names = Rc::clone(&shape.names);
                if self.shapes.len() <= self.depth {
                    self.shapes.resize(self.depth + 1, None);
                }
                if let Some(slot) = self.shapes.get_mut(self.depth) {
                    *slot = Some(shape);
                }
                names
            }
        };
        Ok(Value::Record(Rc::new(Record {
            names,
            values: values.into(),
            view_error: false,
            ty: None,
        })))
    }

    fn hex4(&mut self) -> Result<u32, JsonError> {
        let h = self
            .s
            .get(self.pos..self.pos + 4)
            .ok_or_else(|| self.err("bad \\u escape"))?;
        let h = std::str::from_utf8(h).map_err(|_| self.err("bad \\u escape"))?;
        let n = u32::from_str_radix(h, 16).map_err(|_| self.err("bad \\u escape"))?;
        self.pos += 4;
        Ok(n)
    }

    fn string(&mut self) -> Result<String, JsonError> {
        self.pos += 1;
        let mut out = String::new();
        loop {
            let start = self.pos;
            while let Some(c) = self.peek() {
                if c == b'"' || c == b'\\' || c < 0x20 {
                    break;
                }
                self.pos += 1;
            }
            let chunk = self.s.get(start..self.pos).unwrap_or(&[]);
            out.push_str(std::str::from_utf8(chunk).map_err(|_| self.err("invalid UTF-8"))?);
            match self.peek() {
                Some(b'"') => {
                    self.pos += 1;
                    return Ok(out);
                }
                Some(b'\\') => {
                    self.pos += 1;
                    let e = self.peek().ok_or_else(|| self.err("unterminated string"))?;
                    self.pos += 1;
                    match e {
                        b'"' => out.push('"'),
                        b'\\' => out.push('\\'),
                        b'/' => out.push('/'),
                        b'b' => out.push('\u{8}'),
                        b'f' => out.push('\u{c}'),
                        b'n' => out.push('\n'),
                        b'r' => out.push('\r'),
                        b't' => out.push('\t'),
                        b'u' => {
                            let mut c = self.hex4()?;
                            if (0xD800..0xDC00).contains(&c)
                                && self.s.get(self.pos..self.pos + 2) == Some(b"\\u")
                            {
                                self.pos += 2;
                                let lo = self.hex4()?;
                                if (0xDC00..0xE000).contains(&lo) {
                                    c = 0x10000 + ((c - 0xD800) << 10) + (lo - 0xDC00);
                                }
                            }
                            out.push(char::from_u32(c).unwrap_or('\u{fffd}'));
                        }
                        _ => return Err(self.err("bad escape")),
                    }
                }
                _ => return Err(self.err("unterminated string")),
            }
        }
    }

    fn number(&mut self) -> Result<Value, JsonError> {
        let start = self.pos;
        while matches!(self.peek(), Some(b'-' | b'+' | b'.' | b'e' | b'E' | b'0'..=b'9')) {
            self.pos += 1;
        }
        let t = std::str::from_utf8(self.s.get(start..self.pos).unwrap_or(&[])).unwrap_or("");
        crate::m::value::Num::parse(t)
            .map(Value::Number)
            .ok_or_else(|| self.err("bad number"))
    }
}

/// A JSON value that is not an object or an array, borrowed from the text where it can be.
pub(crate) enum Scalar<'a> {
    Null,
    Bool(bool),
    /// A number's text (as [`parse`] reads it: a run of `-+.eE` and digits, not checked yet).
    Num(&'a str),
    Str(Cow<'a, str>),
}

/// A field's key.
pub(crate) enum Key<'a> {
    /// One of the expected ones, by its place among them.
    Expected(usize),
    Other(Cow<'a, str>),
}

/// How a text holds its records.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Layout {
    /// The items of one array.
    Array,
    /// One a line, each line a text of its own.
    Lines,
}

/// The limits of [`parse`].
#[derive(Debug, Clone, Copy)]
pub(crate) struct Most {
    pub depth: usize,
    pub items: usize,
}

/// Why [`Records`] stopped.
pub(crate) enum Stop {
    /// Not a list of flat records: an object or an array as a field's value, an item that is not
    /// an object.
    Shape,
    /// Text [`parse`] refuses, or more values than it allows.
    Bad,
}

/// The records of a text, read one at a time as [`parse`] reads them, without making a value of each.
pub(crate) struct Records<'a> {
    p: P<'a>,
    layout: Layout,
    /// Before the first item.
    first: bool,
    /// The array and the text after it are read, or every line.
    done: bool,
}

/// The expected keys looked at for a field: a record may lack some of them.
const AHEAD: usize = 3;

impl<'a> Records<'a> {
    /// The records of `text`: an array (after white space), or a line each.
    pub(crate) fn new(text: &'a str, layout: Layout, most: Most) -> Result<Self, Stop> {
        let mut records = Self::resume(text, 0, layout, most);
        if layout == Layout::Lines {
            return Ok(records);
        }
        let p = &mut records.p;
        p.ws();
        if p.peek() != Some(b'[') {
            return Err(Stop::Shape);
        }
        p.count()?;
        // an array of objects is nested twice
        if most.depth < 2 {
            return Err(Stop::Bad);
        }
        p.pos += 1;
        records.first = true;
        Ok(records)
    }

    /// The records from byte `at` of `text`, just after the `,` or the line break before one, as
    /// [`Records::next`] reads them there; its values are counted from 0.
    pub(crate) fn resume(text: &'a str, at: usize, layout: Layout, most: Most) -> Self {
        Records {
            p: P {
                text,
                s: text.as_bytes(),
                pos: at,
                // a record's own values are nested in it, and it in the array
                depth: if layout == Layout::Lines { 1 } else { 2 },
                max_depth: most.depth,
                items: 0,
                max_items: most.items,
                shapes: Vec::new(),
            },
            layout,
            first: false,
            done: layout == Layout::Lines && at >= text.len(),
        }
    }

    /// Where the next record is read from: just after the `[`, a `,` or a line break; the end of the text
    /// once the last one is read.
    pub(crate) fn position(&self) -> usize {
        self.p.pos
    }

    /// The values counted so far.
    pub(crate) fn items(&self) -> usize {
        self.p.items
    }

    /// Whether the last record is read.
    pub(crate) fn is_done(&self) -> bool {
        self.done
    }

    /// Reads the next record, giving each field (its key, its value) to `field`; `false` after
    /// the last one (the text after the array checked). `expected`: the text of the keys, quotes
    /// included and without escapes, that the fields usually have, in their order. A field that holds an
    /// object or an array is read and left out when `skip` says so of its key, else it stops the reading.
    pub(crate) fn next(
        &mut self,
        expected: &[String],
        skip: impl Fn(&Key<'a>) -> bool,
        mut field: impl FnMut(Key<'a>, Scalar<'a>),
    ) -> Result<bool, Stop> {
        if self.done {
            return Ok(false);
        }
        let start = self.p.pos;
        let p = &mut self.p;
        p.ws();
        if self.first && p.peek() == Some(b']') {
            p.pos += 1;
            p.end()?;
            self.done = true;
            return Ok(false);
        }
        self.first = false;
        // an item (after `[`, `,` or a line break)
        p.count()?;
        match p.peek() {
            Some(b'{') => {}
            Some(b'[' | b'"' | b't' | b'f' | b'n' | b'-' | b'0'..=b'9') => return Err(Stop::Shape),
            _ => return Err(Stop::Bad),
        }
        p.pos += 1;
        p.ws();
        if p.peek() == Some(b'}') {
            p.pos += 1;
        } else {
            // the first expected key not met yet
            let mut nth = 0usize;
            loop {
                p.ws();
                if p.peek() != Some(b'"') {
                    return Err(Stop::Bad);
                }
                let rest = p.s.get(p.pos..).unwrap_or_default();
                let near = expected.iter().enumerate().skip(nth).take(AHEAD);
                let k = match near.into_iter().find(|(_, k)| rest.starts_with(k.as_bytes())) {
                    Some((i, k)) => {
                        p.pos += k.len();
                        nth = i + 1;
                        Key::Expected(i)
                    }
                    None => Key::Other(p.string_cow()?),
                };
                p.ws();
                if p.peek() != Some(b':') {
                    return Err(Stop::Bad);
                }
                p.pos += 1;
                p.ws();
                if matches!(p.peek(), Some(b'{' | b'[')) {
                    if !skip(&k) {
                        return Err(Stop::Shape);
                    }
                    p.value().map_err(|_| Stop::Bad)?;
                } else {
                    p.count()?;
                    let v = match p.peek() {
                        Some(b'"') => Scalar::Str(p.string_cow()?),
                        Some(b't') => p.word("true", Scalar::Bool(true))?,
                        Some(b'f') => p.word("false", Scalar::Bool(false))?,
                        Some(b'n') => p.word("null", Scalar::Null)?,
                        Some(b'-' | b'0'..=b'9') => Scalar::Num(p.number_text()),
                        _ => return Err(Stop::Bad),
                    };
                    field(k, v);
                }
                p.ws();
                match p.peek() {
                    Some(b',') => p.pos += 1,
                    Some(b'}') => {
                        p.pos += 1;
                        break;
                    }
                    _ => return Err(Stop::Bad),
                }
            }
        }
        if self.layout == Layout::Lines {
            self.done = p.end_of_line(start)?;
            return Ok(true);
        }
        p.ws();
        match p.peek() {
            Some(b',') => p.pos += 1,
            Some(b']') => {
                p.pos += 1;
                p.end()?;
                self.done = true;
            }
            _ => return Err(Stop::Bad),
        }
        Ok(true)
    }
}

impl<'a> P<'a> {
    fn count(&mut self) -> Result<(), Stop> {
        self.items += 1;
        if self.items > self.max_items {
            return Err(Stop::Bad);
        }
        Ok(())
    }

    /// Reads the line break after a record that starts at `start`, on the same line; whether the text ends
    /// there.
    fn end_of_line(&mut self, start: usize) -> Result<bool, Stop> {
        let breaks = |c: &u8| matches!(c, b'\r' | b'\n');
        while matches!(self.peek(), Some(b' ' | b'\t')) {
            self.pos += 1;
        }
        if self
            .s
            .get(start..self.pos)
            .is_none_or(|record| record.iter().any(breaks))
        {
            return Err(Stop::Bad);
        }
        self.pos += match self.s.get(self.pos..).unwrap_or_default() {
            [] => 0,
            [b'\r', b'\n', ..] => 2,
            [b'\r' | b'\n', ..] => 1,
            _ => return Err(Stop::Bad),
        };
        Ok(self.pos == self.s.len())
    }

    /// White space, then the end of the text.
    fn end(&mut self) -> Result<(), Stop> {
        self.ws();
        if self.pos == self.s.len() {
            Ok(())
        } else {
            Err(Stop::Bad)
        }
    }

    fn word(&mut self, word: &str, v: Scalar<'a>) -> Result<Scalar<'a>, Stop> {
        if self.s.get(self.pos..self.pos + word.len()) == Some(word.as_bytes()) {
            self.pos += word.len();
            Ok(v)
        } else {
            Err(Stop::Bad)
        }
    }

    /// A number's text, as [`P::number`] reads it.
    fn number_text(&mut self) -> &'a str {
        let start = self.pos;
        while matches!(self.peek(), Some(b'-' | b'+' | b'.' | b'e' | b'E' | b'0'..=b'9')) {
            self.pos += 1;
        }
        self.text.get(start..self.pos).unwrap_or("")
    }

    /// A string, borrowed when it has no escape (read by [`P::string`] otherwise).
    fn string_cow(&mut self) -> Result<Cow<'a, str>, Stop> {
        self.string_of().map_err(|_| Stop::Bad)
    }

    fn string_of(&mut self) -> Result<Cow<'a, str>, JsonError> {
        let start = self.pos + 1;
        let mut i = start;
        while let Some(&c) = self.s.get(i) {
            if c == b'"' {
                // (both ends are ASCII: the slice is whole characters)
                let t = self.text.get(start..i).unwrap_or_default();
                self.pos = i + 1;
                return Ok(Cow::Borrowed(t));
            }
            if c == b'\\' || c < 0x20 {
                break;
            }
            i += 1;
        }
        self.string().map(Cow::Owned)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::m::tests_fastexcel::Rng;

    fn object(rng: &mut Rng, depth: usize) -> String {
        const KEYS: &[&str] = &["a", "b", "c", "é", "a\\\"b", "\\u0061", "", "a b"];
        let mut fields = Vec::new();
        for usual in KEYS.iter().take(rng.below(5)) {
            // most often the same names in the same places
            let key = if rng.below(6) > 0 { usual } else { rng.pick(KEYS) };
            let value = match rng.below(6) {
                0 if depth < 3 => object(rng, depth + 1),
                1 if depth < 3 => format!("[{}, 1,{}]", object(rng, depth + 1), object(rng, depth + 1)),
                2 => "null".into(),
                3 => "\"x\\n\"".into(),
                _ => rng.below(9).to_string(),
            };
            let space = ["", " "][rng.below(2)];
            fields.push(format!("{space}\"{key}\"{space}:{value}{space}"));
        }
        format!("{{{}}}", fields.join(","))
    }

    /// The objects of a list are those each gives read alone, whatever the names of the ones before:
    /// other names, fewer, more, repeated or escaped ones, objects inside them; a text cut short is
    /// refused at the same place.
    #[test]
    fn objects_after_others_are_those_read_alone() {
        let shown = |r: Result<Value, JsonError>| match r {
            Ok(v) => format!("{v:?}"),
            Err(e) => e.0,
        };
        let mut rng = Rng(0x0bad_cafe_1234_5678);
        let mut shared = 0;
        for _ in 0..2_000 {
            let objects: Vec<String> = (0..1 + rng.below(6)).map(|_| object(&mut rng, 0)).collect();
            let text = format!("[{}]", objects.join(","));
            let Ok(Value::List(all)) = parse(&text, 64, 10_000) else {
                panic!("{text}")
            };
            assert_eq!(all.len(), objects.len());
            for (v, o) in all.iter().zip(&objects) {
                assert_eq!(format!("{v:?}"), shown(parse(o, 64, 10_000)), "{text}");
            }
            for pair in all.windows(2) {
                if let [Value::Record(a), Value::Record(b)] = pair {
                    shared += usize::from(Rc::ptr_eq(&a.names, &b.names));
                }
            }
            // the last object cut short: refused as it is alone, that far further
            let last = objects.last().unwrap();
            let cut = (0..last.len()).filter(|i| last.is_char_boundary(*i));
            let cut: Vec<usize> = cut.collect();
            let cut = cut[rng.below(cut.len())];
            let before = text.len() - 1 - last.len();
            let alone = shown(parse(&last[..cut], 64, 10_000));
            let (what, at) = alone.rsplit_once("(at byte ").unwrap();
            let at: usize = at.trim_end_matches(')').parse().unwrap();
            let expected = format!("{what}(at byte {})", before + at);
            assert_eq!(
                shown(parse(&text[..before + cut], 64, 10_000)),
                expected,
                "{text}"
            );
        }
        assert!(shared > 300, "{shared}");
    }
}
