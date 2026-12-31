//! A PDF file's structure (ISO 32000-1 §7.5): the cross-reference tables and streams with their
//! `/Prev` chain, object streams, the trailer, indirect objects resolved on demand and streams
//! decoded. A file whose cross-reference does not read is rebuilt by scanning for `n g obj`
//! headers. Files encrypted with an empty password are decrypted as they are read ([`Crypt`]).
//!
//! Role: parse pdf

use std::collections::{HashMap, HashSet};
use std::rc::Rc;
use std::time::Instant;

use super::crypt::Crypt;
use super::filter;
use super::object::{Dict, Lexer, Obj, Tok, get, next_object};
use super::{Caps, PdfError, R, bad};

#[derive(Debug, Clone, Copy)]
enum Loc {
    Offset(usize),
    InStream(u32, usize),
    Free,
}

struct ObjStm {
    data: Vec<u8>,
    offsets: Vec<(u32, usize)>,
}

/// Nesting of reference chains and of objects fetched while fetching another.
const MAX_FETCH_DEPTH: usize = 16;
/// Cross-reference sections followed through `/Prev`.
const MAX_SECTIONS: usize = 64;

pub(crate) struct Doc<'a> {
    data: &'a [u8],
    xref: HashMap<u32, Loc>,
    pub(crate) trailer: Dict,
    objstm: HashMap<u32, Rc<ObjStm>>,
    pub(crate) caps: Caps,
    work: u64,
    decoded: usize,
    depth: usize,
    crypt: Option<Crypt>,
    /// The numbers of the streams met in an encrypted file, by where their data starts.
    numbers: HashMap<usize, (u32, u16)>,
}

impl<'a> Doc<'a> {
    pub(crate) fn open(data: &'a [u8], caps: Caps) -> R<Doc<'a>> {
        let head = data.get(..data.len().min(1024)).unwrap_or_default();
        if find(head, b"%PDF-", 0).is_none() {
            return bad("no %PDF- header");
        }
        let mut doc = Doc {
            data,
            xref: HashMap::new(),
            trailer: Dict::new(),
            objstm: HashMap::new(),
            caps,
            work: 0,
            decoded: 0,
            depth: 0,
            crypt: None,
            numbers: HashMap::new(),
        };
        let read = doc.read_xref();
        doc.decrypted()?;
        let root = get(&doc.trailer, b"Root").cloned();
        // offsets that do not lead to the catalog (an edited file) are rebuilt too
        let has_root = match (&read, root) {
            (Ok(()), Some(r)) => matches!(doc.dict(Some(&r)), Ok(Some(_))),
            _ => false,
        };
        if !has_root {
            if let Err(e @ PdfError::Limit(_)) = read {
                return Err(e);
            }
            doc.xref.clear();
            doc.trailer.clear();
            doc.objstm.clear();
            doc.scan()?;
        }
        Ok(doc)
    }

    /// Reads how the file is encrypted, when its trailer says that it is.
    fn decrypted(&mut self) -> R<()> {
        self.crypt = None;
        self.numbers.clear();
        let Some(mut d) = self.dict(get(&self.trailer.clone(), b"Encrypt"))? else {
            return Ok(());
        };
        for (_, v) in &mut d {
            *v = self.resolve(v)?;
        }
        let id = match get(&self.trailer, b"ID").cloned() {
            Some(o) => match self.resolve(&o)? {
                Obj::Array(a) => match a.first().map(|o| self.resolve(o)).transpose()? {
                    Some(Obj::Str(s)) => s,
                    _ => Vec::new(),
                },
                _ => Vec::new(),
            },
            None => Vec::new(),
        };
        self.crypt = Some(Crypt::open(&d, &id)?);
        Ok(())
    }

    /// Counts work against the cap, and looks at the clock now and then.
    pub(crate) fn tick(&mut self, n: u64) -> R<()> {
        let before = self.work;
        self.work = self.work.saturating_add(n);
        if before >> 12 != self.work >> 12 && self.caps.deadline.is_some_and(|d| Instant::now() > d) {
            return Err(PdfError::Limit(
                "reading the PDF takes longer than the evaluation may".into(),
            ));
        }
        if self.work > self.caps.max_ops {
            return Err(PdfError::Limit(format!(
                "reading the PDF takes more than {} steps",
                self.caps.max_ops
            )));
        }
        Ok(())
    }

    fn insert(&mut self, num: u32, loc: Loc) -> R<()> {
        if self.xref.len() >= self.caps.max_objects && !self.xref.contains_key(&num) {
            return Err(PdfError::Limit(format!(
                "the PDF has more than {} objects",
                self.caps.max_objects
            )));
        }
        self.xref.entry(num).or_insert(loc);
        Ok(())
    }

    fn read_xref(&mut self) -> R<()> {
        let tail_from = self.data.len().saturating_sub(4096);
        let Some(at) = rfind(self.data, b"startxref", tail_from) else {
            return bad("no startxref");
        };
        let mut lex = Lexer::new(self.data, at + 9);
        let Some(Tok::Int(first)) = lex.token()? else {
            return bad("startxref without an offset");
        };
        let mut next = usize::try_from(first).ok();
        let mut seen = HashSet::new();
        while let Some(off) = next {
            if seen.len() >= MAX_SECTIONS || !seen.insert(off) {
                break;
            }
            let trailer = self.read_section(off)?;
            for (k, v) in &trailer {
                if get(&self.trailer, k).is_none() {
                    self.trailer.push((k.clone(), v.clone()));
                }
            }
            next = get(&trailer, b"Prev")
                .and_then(Obj::int)
                .and_then(|p| usize::try_from(p).ok());
        }
        Ok(())
    }

    /// One cross-reference section at `off`; its trailer dictionary.
    fn read_section(&mut self, off: usize) -> R<Dict> {
        let mut lex = Lexer::new(self.data, off);
        lex.skip_space();
        if self.data.get(lex.pos..).is_some_and(|d| d.starts_with(b"xref")) {
            lex.pos += 4;
            loop {
                match lex.token()? {
                    Some(Tok::Word(b"trailer")) => break,
                    Some(Tok::Int(start)) => {
                        let Some(Tok::Int(count)) = lex.token()? else {
                            return bad("a cross-reference subsection without a count");
                        };
                        let (Ok(start), Ok(count)) = (u32::try_from(start), u32::try_from(count)) else {
                            return bad("a cross-reference subsection out of range");
                        };
                        for i in 0..count {
                            self.tick(1)?;
                            let (Some(Tok::Int(o)), Some(Tok::Int(_)), Some(Tok::Word(kind))) =
                                (lex.token()?, lex.token()?, lex.token()?)
                            else {
                                return bad("a malformed cross-reference entry");
                            };
                            let Some(num) = start.checked_add(i) else {
                                return bad("a cross-reference subsection out of range");
                            };
                            let loc = match (kind, usize::try_from(o)) {
                                (b"n", Ok(o)) if o > 0 => Loc::Offset(o),
                                _ => Loc::Free,
                            };
                            self.insert(num, loc)?;
                        }
                    }
                    _ => return bad("a malformed cross-reference table"),
                }
            }
            let Obj::Dict(trailer) = next_object(&mut lex, true)? else {
                return bad("a trailer that is not a dictionary");
            };
            // a hybrid file's cross-reference stream comes before the older sections
            if let Some(stm) = get(&trailer, b"XRefStm")
                .and_then(Obj::int)
                .and_then(|o| usize::try_from(o).ok())
            {
                self.read_section(stm)?;
            }
            return Ok(trailer);
        }
        let obj = self.parse_at(off)?;
        let Obj::Stream(dict, _, _) = &obj else {
            return bad("the cross-reference offset points at no xref stream");
        };
        if get(dict, b"Type").and_then(Obj::name) != Some(b"XRef") {
            return bad("the cross-reference offset points at no xref stream");
        }
        let dict = dict.clone();
        let data = self.stream_data(&obj)?;
        let w: Vec<usize> = match get(&dict, b"W") {
            Some(Obj::Array(a)) => a
                .iter()
                .map(|v| v.int().and_then(|i| usize::try_from(i).ok()).filter(|w| *w <= 8))
                .collect::<Option<_>>()
                .unwrap_or_default(),
            _ => Vec::new(),
        };
        let [w0, w1, w2] = w.as_slice() else {
            return bad("an xref stream's W is not three widths");
        };
        let (w0, w1, w2) = (*w0, *w1, *w2);
        let size = get(&dict, b"Size").and_then(Obj::int).unwrap_or(0);
        let index: Vec<i64> = match get(&dict, b"Index") {
            Some(Obj::Array(a)) => a.iter().filter_map(Obj::int).collect(),
            _ => vec![0, size],
        };
        let entry = w0 + w1 + w2;
        if entry == 0 {
            return bad("an xref stream's entries are empty");
        }
        let mut rows = data.chunks_exact(entry);
        for pair in index.chunks(2) {
            let [start, count] = pair else { break };
            let (Ok(start), Ok(count)) = (u32::try_from(*start), u32::try_from(*count)) else {
                return bad("an xref stream's Index out of range");
            };
            for i in 0..count {
                self.tick(1)?;
                let Some(row) = rows.next() else {
                    return bad("an xref stream is shorter than its Index");
                };
                let (a, rest) = row.split_at(w0);
                let (b, c) = rest.split_at(w1);
                let kind = if w0 == 0 { 1 } else { be(a) };
                let Some(num) = start.checked_add(i) else {
                    return bad("an xref stream's Index out of range");
                };
                let loc = match kind {
                    1 => usize::try_from(be(b)).map_or(Loc::Free, Loc::Offset),
                    2 => match (u32::try_from(be(b)), usize::try_from(be(c))) {
                        (Ok(s), Ok(i)) => Loc::InStream(s, i),
                        _ => Loc::Free,
                    },
                    _ => Loc::Free,
                };
                self.insert(num, loc)?;
            }
        }
        Ok(dict)
    }

    /// Rebuilds the cross-reference from the `n g obj` headers (a later definition wins), the
    /// last `trailer` dictionary or an xref stream's, and the object streams' contents.
    fn scan(&mut self) -> R<()> {
        let data = self.data;
        let mut at = 0;
        let mut found: Vec<(u32, usize)> = Vec::new();
        while let Some(p) = find(data, b"obj", at) {
            at = p + 3;
            if data
                .get(p + 3)
                .is_some_and(|&c| !super::object::is_space(c) && !b"<[(/%".contains(&c))
            {
                continue;
            }
            if let Some((num, start)) = header_before(data, p) {
                found.push((num, start));
                if found.len() > self.caps.max_objects {
                    return Err(PdfError::Limit(format!(
                        "the PDF has more than {} objects",
                        self.caps.max_objects
                    )));
                }
            }
        }
        for (num, start) in &found {
            self.xref.insert(*num, Loc::Offset(*start));
        }
        if let Some(t) = rfind(data, b"trailer", 0) {
            let mut lex = Lexer::new(data, t + 7);
            if let Ok(Obj::Dict(d)) = next_object(&mut lex, true) {
                self.trailer = d;
            }
        }
        let mut nums: Vec<u32> = self.xref.keys().copied().collect();
        nums.sort_unstable();
        // a file without a trailer says that it is encrypted in a cross-reference stream
        if get(&self.trailer, b"Root").is_none() {
            for num in &nums {
                self.tick(1)?;
                if let Ok(Obj::Stream(d, _, _)) = self.get(*num)
                    && get(&d, b"Type").and_then(Obj::name) == Some(b"XRef")
                    && get(&d, b"Encrypt").is_some()
                {
                    self.trailer = d;
                }
            }
        }
        self.decrypted()?;
        let mut catalog = None;
        for num in nums {
            self.tick(1)?;
            let Ok(obj) = self.get(num) else { continue };
            let Some(d) = obj.dict() else { continue };
            match get(d, b"Type").and_then(Obj::name) {
                Some(b"ObjStm") => {
                    if let Ok(stm) = self.objstm(num) {
                        for (i, (n, _)) in stm.offsets.iter().enumerate() {
                            self.insert(*n, Loc::InStream(num, i))?;
                        }
                    }
                }
                Some(b"XRef") if get(&self.trailer, b"Root").is_none() => self.trailer = d.clone(),
                Some(b"Catalog") if catalog.is_none() => catalog = Some(num),
                _ => {}
            }
        }
        if get(&self.trailer, b"Root").is_none() {
            match catalog {
                Some(c) => self.trailer.push((b"Root".to_vec(), Obj::Ref(c))),
                None => return bad("no document catalog"),
            }
        }
        Ok(())
    }

    /// The object numbered `num` (generations are not checked); a free or missing object is null.
    pub(crate) fn get(&mut self, num: u32) -> R<Obj> {
        self.tick(1)?;
        let Some(loc) = self.xref.get(&num).copied() else {
            return Ok(Obj::Null);
        };
        if self.depth >= MAX_FETCH_DEPTH {
            return bad("objects refer to each other too deep");
        }
        self.depth += 1;
        let out = match loc {
            Loc::Free => Ok(Obj::Null),
            Loc::Offset(off) => self.parse_at(off),
            Loc::InStream(stm, i) => self.in_objstm(stm, i),
        };
        self.depth -= 1;
        out
    }

    fn in_objstm(&mut self, stm: u32, i: usize) -> R<Obj> {
        let s = self.objstm(stm)?;
        let Some(&(_, off)) = s.offsets.get(i) else {
            return Ok(Obj::Null);
        };
        let mut lex = Lexer::new(&s.data, off);
        next_object(&mut lex, true)
    }

    fn objstm(&mut self, num: u32) -> R<Rc<ObjStm>> {
        if let Some(s) = self.objstm.get(&num) {
            return Ok(Rc::clone(s));
        }
        let obj = self.get(num)?;
        let Obj::Stream(dict, _, _) = &obj else {
            return bad(format!("object {num} is not an object stream"));
        };
        let n = get(dict, b"N").and_then(Obj::int).unwrap_or(0);
        let first = get(dict, b"First").and_then(Obj::int).unwrap_or(0);
        let (Ok(n), Ok(first)) = (usize::try_from(n), usize::try_from(first)) else {
            return bad("an object stream's N or First is negative");
        };
        let data = self.stream_data(&obj)?;
        let mut lex = Lexer::new(&data, 0);
        let mut offsets = Vec::new();
        for _ in 0..n.min(self.caps.max_objects) {
            self.tick(1)?;
            match (lex.token()?, lex.token()?) {
                (Some(Tok::Int(o)), Some(Tok::Int(at))) => match (u32::try_from(o), usize::try_from(at)) {
                    (Ok(o), Ok(at)) => offsets.push((o, first.saturating_add(at))),
                    _ => return bad("an object stream's offsets out of range"),
                },
                _ => return bad("an object stream's offsets do not read"),
            }
        }
        let s = Rc::new(ObjStm { data, offsets });
        self.objstm.insert(num, Rc::clone(&s));
        Ok(s)
    }

    /// The indirect object `n g obj … endobj` at `off`.
    fn parse_at(&mut self, off: usize) -> R<Obj> {
        let mut lex = Lexer::new(self.data, off);
        let (num, gen_) = match (lex.token()?, lex.token()?, lex.token()?) {
            (Some(Tok::Int(n)), Some(Tok::Int(g)), Some(Tok::Word(b"obj"))) => (n, g),
            _ => return bad(format!("no object at offset {off}")),
        };
        let number = (u32::try_from(num).unwrap_or(0), u16::try_from(gen_).unwrap_or(0));
        let mut obj = next_object(&mut lex, true)?;
        if let Some(c) = &self.crypt {
            c.object(&mut obj, number);
        }
        let Obj::Dict(dict) = obj else {
            return Ok(obj);
        };
        if !matches!(lex.token(), Ok(Some(Tok::Word(b"stream")))) {
            return Ok(Obj::Dict(dict));
        }
        let mut start = lex.pos;
        if self.data.get(start) == Some(&b'\r') {
            start += 1;
        }
        if self.data.get(start) == Some(&b'\n') {
            start += 1;
        }
        let declared = match get(&dict, b"Length") {
            Some(Obj::Int(n)) => usize::try_from(*n).ok(),
            Some(Obj::Ref(r)) => self
                .get(*r)
                .ok()
                .and_then(|o| o.int())
                .and_then(|n| usize::try_from(n).ok()),
            _ => None,
        };
        let end = declared
            .and_then(|n| start.checked_add(n))
            .filter(|&e| {
                let mut l = Lexer::new(self.data, e);
                l.skip_space();
                self.data
                    .get(l.pos..)
                    .is_some_and(|d| d.starts_with(b"endstream"))
            })
            .or_else(|| {
                find(self.data, b"endstream", start).map(|e| {
                    let mut e = e;
                    if e > start && self.data.get(e - 1) == Some(&b'\n') {
                        e -= 1;
                    }
                    if e > start && self.data.get(e - 1) == Some(&b'\r') {
                        e -= 1;
                    }
                    e
                })
            });
        match end {
            Some(end) if end >= start => {
                if self.crypt.is_some() {
                    self.numbers.insert(start, number);
                }
                Ok(Obj::Stream(dict, start, end))
            }
            _ => bad(format!("a stream without its end at offset {off}")),
        }
    }

    /// Follows references (a missing object is null).
    pub(crate) fn resolve(&mut self, o: &Obj) -> R<Obj> {
        let mut cur = o.clone();
        for _ in 0..MAX_FETCH_DEPTH {
            match cur {
                Obj::Ref(n) => cur = self.get(n)?,
                other => return Ok(other),
            }
        }
        bad("references chain too long")
    }

    /// The dictionary `o` is or refers to (a stream's dictionary too).
    pub(crate) fn dict(&mut self, o: Option<&Obj>) -> R<Option<Dict>> {
        let Some(o) = o else { return Ok(None) };
        Ok(match self.resolve(o)? {
            Obj::Dict(d) | Obj::Stream(d, _, _) => Some(d),
            _ => None,
        })
    }

    /// A stream's data, decoded by its filters.
    pub(crate) fn stream_data(&mut self, o: &Obj) -> R<Vec<u8>> {
        let Obj::Stream(dict, start, end) = self.resolve(o)? else {
            return bad("a stream was expected");
        };
        let Some(raw) = self.data.get(start..end) else {
            return bad("a stream past the end of the file");
        };
        let names: Vec<Vec<u8>> = match get(&dict, b"Filter").map(|f| self.resolve(f)).transpose()? {
            None | Some(Obj::Null) => Vec::new(),
            Some(Obj::Name(n)) => vec![n],
            Some(Obj::Array(a)) => a.iter().filter_map(|n| n.name().map(<[u8]>::to_vec)).collect(),
            Some(_) => return bad("a stream's Filter is not a name"),
        };
        let params: Vec<Option<Dict>> =
            match get(&dict, b"DecodeParms").map(|p| self.resolve(p)).transpose()? {
                Some(Obj::Dict(d)) => vec![Some(d)],
                Some(Obj::Array(a)) => {
                    let mut v = Vec::new();
                    for p in &a {
                        v.push(self.dict(Some(p))?);
                    }
                    v
                }
                _ => Vec::new(),
            };
        let max = self.caps.max_stream_bytes;
        // a cross-reference stream is never encrypted, nor one that names a filter of its own for it
        let filter = params
            .first()
            .and_then(Option::as_ref)
            .and_then(|p| get(p, b"Name"));
        let plain = filter.is_none_or(|n| n.name() == Some(b"Identity"));
        let own = (plain && names.first().is_some_and(|n| n == b"Crypt"))
            || get(&dict, b"Type").and_then(Obj::name) == Some(b"XRef");
        let raw = match (&self.crypt, self.numbers.get(&start)) {
            (Some(c), Some(number)) if !own => c.stream(raw, *number)?,
            _ => raw.to_vec(),
        };
        let out = filter::decode(raw, &names, &params, max)?;
        self.decoded = self.decoded.saturating_add(out.len());
        if self.decoded > self.caps.max_total_bytes {
            return Err(PdfError::Limit(format!(
                "the PDF's streams decode to more than {} bytes",
                self.caps.max_total_bytes
            )));
        }
        Ok(out)
    }
}

fn be(b: &[u8]) -> u64 {
    b.iter().fold(0u64, |acc, &x| (acc << 8) | u64::from(x))
}

pub(crate) fn find(hay: &[u8], needle: &[u8], from: usize) -> Option<usize> {
    let tail = hay.get(from..)?;
    tail.windows(needle.len())
        .position(|w| w == needle)
        .map(|p| p + from)
}

fn rfind(hay: &[u8], needle: &[u8], from: usize) -> Option<usize> {
    let tail = hay.get(from..)?;
    tail.windows(needle.len())
        .rposition(|w| w == needle)
        .map(|p| p + from)
}

/// `num gen ` before the `obj` at `p`: the object number and the header's offset.
fn header_before(data: &[u8], p: usize) -> Option<(u32, usize)> {
    let mut i = p;
    let back_over = |i: &mut usize, f: fn(u8) -> bool| -> usize {
        let from = *i;
        while *i > 0 && data.get(*i - 1).is_some_and(|&c| f(c)) {
            *i -= 1;
        }
        from - *i
    };
    let space = |c: u8| super::object::is_space(c);
    let digit = |c: u8| c.is_ascii_digit();
    if back_over(&mut i, space) == 0 || back_over(&mut i, digit) == 0 {
        return None;
    }
    if back_over(&mut i, space) == 0 {
        return None;
    }
    let num_end = i;
    if back_over(&mut i, digit) == 0 {
        return None;
    }
    if i > 0 && data.get(i - 1).is_some_and(|c| c.is_ascii_alphanumeric()) {
        return None;
    }
    let num = std::str::from_utf8(data.get(i..num_end)?).ok()?.parse().ok()?;
    Some((num, i))
}
