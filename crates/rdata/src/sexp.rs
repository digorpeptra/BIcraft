//! The items of R's XDR serialization (`docs/formats/rdata.md`, *Items*): every item type is
//! walked so the stream stays in step, and the vectors, lists, symbols and attributes a data
//! frame is made of are kept; functions, environments, byte code and language objects are read
//! past and kept only as what they are.
//!
//! Role: parse rdata
//!
//! Lengths are checked against the bytes left before anything is allocated, pairlists are walked
//! in a loop (their tails are not nested calls), and every nested item counts against
//! [`Caps::max_depth`](crate::Caps::max_depth).

use std::rc::Rc;

use crate::frame::{Native, decode_lossy};
use crate::{Caps, Error, Result, malformed};

/// The encoding mark of a string (its `CHARSXP`'s general-purpose bits).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Enc {
    /// No mark: the encoding the file declares (version 3), or none.
    Native,
    Utf8,
    Latin1,
    /// Raw bytes, no encoding.
    Bytes,
    Ascii,
}

/// A string's bytes and its encoding mark.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct RStr {
    pub bytes: Vec<u8>,
    pub enc: Enc,
}

/// What an item holds, as far as a data frame needs it.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Value {
    Null,
    Symbol(Rc<str>),
    /// One string (`CHARSXP`); `None` is R's missing string.
    Char(Option<RStr>),
    /// Logical values as R stores them: 0, 1, or `i32::MIN` for NA.
    Logical(Vec<i32>),
    /// `i32::MIN` is NA.
    Int(Vec<i32>),
    Real(Vec<f64>),
    Str(Vec<Option<RStr>>),
    /// A generic vector (`list`), a data frame among them.
    List(Vec<Obj>),
    /// A pairlist's cells: tag and value.
    Pairlist(Vec<(Option<Rc<str>>, Obj)>),
    /// Anything else, read past: what it is, in words.
    Other(&'static str),
}

/// An item with its attributes (the tagged cells of its attribute pairlist).
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Obj {
    pub value: Value,
    pub attrs: Vec<(Rc<str>, Obj)>,
}

impl Obj {
    fn new(value: Value) -> Self {
        Obj {
            value,
            attrs: Vec::new(),
        }
    }

    /// The attribute named `name`.
    pub fn attr(&self, name: &str) -> Option<&Obj> {
        self.attrs.iter().find(|(n, _)| &**n == name).map(|(_, o)| o)
    }
}

// Item types (the low byte of an item's flags), as `rdata`'s `RObjectType` and `librdata`'s
// `RDATA_SEXPTYPE_*` / `RDATA_PSEUDO_SXP_*` name them.
const NIL: u32 = 0;
const SYM: u32 = 1;
const LIST: u32 = 2;
const CLO: u32 = 3;
const ENV: u32 = 4;
const PROM: u32 = 5;
const LANG: u32 = 6;
const SPECIAL: u32 = 7;
const BUILTIN: u32 = 8;
const CHAR: u32 = 9;
const LGL: u32 = 10;
const INT: u32 = 13;
const REAL: u32 = 14;
const CPLX: u32 = 15;
const STR: u32 = 16;
const DOT: u32 = 17;
const VEC: u32 = 19;
const EXPR: u32 = 20;
const BCODE: u32 = 21;
const EXTPTR: u32 = 22;
const WEAKREF: u32 = 23;
const RAW: u32 = 24;
const S4: u32 = 25;
const ALTREP: u32 = 238;
const ATTRLIST: u32 = 239;
const ATTRLANG: u32 = 240;
const BASEENV: u32 = 241;
const EMPTYENV: u32 = 242;
const BCREPREF: u32 = 243;
const BCREPDEF: u32 = 244;
const PERSIST: u32 = 247;
const PACKAGE: u32 = 248;
const NAMESPACE: u32 = 249;
const BASENAMESPACE: u32 = 250;
const MISSINGARG: u32 = 251;
const UNBOUNDVALUE: u32 = 252;
const GLOBALENV: u32 = 253;
const NILVALUE: u32 = 254;
const REF: u32 = 255;

// Flag bits above the type.
const HAS_ATTR: u32 = 1 << 9;
const HAS_TAG: u32 = 1 << 10;

// Encoding marks of a `CHARSXP` (its general-purpose bits, 12 to 27 of the flags).
const MARK_BYTES: u32 = 1 << 1;
const MARK_LATIN1: u32 = 1 << 2;
const MARK_UTF8: u32 = 1 << 3;
const MARK_ASCII: u32 = 1 << 6;

/// The pairlist-like types: cells of a tag, a value and a tail.
fn is_pair(ty: u32) -> bool {
    matches!(ty, LIST | CLO | PROM | LANG | DOT | ATTRLIST | ATTRLANG)
}

/// A reader over the serialized bytes (after the `X\n` format line).
pub(crate) struct Parser<'a> {
    data: &'a [u8],
    pos: usize,
    /// The reference table: symbols by name, environments and the other referenced items as
    /// `None` (a reference to one is read as what it is, never followed).
    refs: Vec<Option<Rc<str>>>,
    depth: usize,
    max_depth: usize,
    /// Bytes compact sequences may still expand to.
    budget: usize,
    /// The native encoding a version 3 stream declares.
    encoding: Option<String>,
}

impl<'a> Parser<'a> {
    pub fn new(data: &'a [u8], caps: &Caps) -> Self {
        Parser {
            data,
            pos: 0,
            refs: Vec::new(),
            depth: 0,
            max_depth: caps.max_depth,
            budget: caps.max_bytes,
            encoding: None,
        }
    }

    fn left(&self) -> usize {
        self.data.len().saturating_sub(self.pos)
    }

    fn take(&mut self, n: usize) -> Result<&'a [u8]> {
        let end = self.pos.checked_add(n);
        let data: &'a [u8] = self.data;
        match end.and_then(|end| data.get(self.pos..end)) {
            Some(b) => {
                self.pos += n;
                Ok(b)
            }
            None => malformed("it ends in the middle of an item"),
        }
    }

    fn int(&mut self) -> Result<i32> {
        let b = self.take(4)?;
        let mut a = [0u8; 4];
        a.copy_from_slice(b);
        Ok(i32::from_be_bytes(a))
    }

    /// A vector's length, checked to leave room for `size` bytes per element (at least).
    fn count(&mut self, size: usize) -> Result<usize> {
        let n = self.int()?;
        if n == -1 {
            return Err(Error::Unsupported(
                "vectors of 2^31 elements or more (long vectors) are not read".into(),
            ));
        }
        let Ok(n) = usize::try_from(n) else {
            return malformed(format!("a length is negative ({n})"));
        };
        if n.checked_mul(size).is_none_or(|bytes| bytes > self.left()) {
            return malformed(format!("a vector of {n} elements runs past the end"));
        }
        Ok(n)
    }

    fn ints(&mut self) -> Result<Vec<i32>> {
        let n = self.count(4)?;
        let bytes = self.take(n.saturating_mul(4))?;
        Ok(bytes
            .as_chunks::<4>()
            .0
            .iter()
            .map(|c| i32::from_be_bytes(*c))
            .collect())
    }

    fn reals(&mut self) -> Result<Vec<f64>> {
        let n = self.count(8)?;
        let bytes = self.take(n.saturating_mul(8))?;
        Ok(bytes
            .as_chunks::<8>()
            .0
            .iter()
            .map(|c| f64::from_bits(u64::from_be_bytes(*c)))
            .collect())
    }

    /// The serialization header: format version (2 or 3), the writer's and the oldest reader's R
    /// versions, and in version 3 the native encoding's name.
    pub fn header(&mut self) -> Result<u32> {
        let version = self.int()?;
        let _writer = self.int()?;
        let _reader = self.int()?;
        match version {
            2 => {}
            3 => {
                let n = self.count(1)?;
                let name = self.take(n)?;
                self.encoding = Some(String::from_utf8_lossy(name).into_owned());
            }
            v => {
                return Err(Error::Unsupported(format!(
                    "serialization format version {v} is not read (versions 2 and 3 are)"
                )));
            }
        }
        Ok(version.unsigned_abs())
    }

    pub fn native_encoding(&self) -> Native {
        crate::frame::native(self.encoding.as_deref())
    }

    /// A workspace's objects: a pairlist of values tagged with their names (or nothing for an
    /// empty workspace).
    pub fn workspace(&mut self) -> Result<Vec<(String, Obj)>> {
        let mut flags = self.int()?.cast_unsigned();
        let mut objects = Vec::new();
        loop {
            match flags & 0xFF {
                NILVALUE => return Ok(objects),
                LIST => {}
                ty => return malformed(format!("the workspace is not a list of objects (type {ty})")),
            }
            if flags & HAS_ATTR != 0 {
                self.attributes()?;
            }
            let name = if flags & HAS_TAG != 0 {
                match self.item()?.value {
                    Value::Symbol(s) => s.to_string(),
                    _ => String::new(),
                }
            } else {
                String::new()
            };
            let value = self.item()?;
            objects.push((name, value));
            flags = self.int()?.cast_unsigned();
        }
    }

    /// One item, its flags first.
    pub fn item(&mut self) -> Result<Obj> {
        let flags = self.int()?.cast_unsigned();
        self.item_with(flags)
    }

    fn enter(&mut self) -> Result<()> {
        self.depth += 1;
        if self.depth > self.max_depth {
            return Err(Error::Limit(format!(
                "items nested more than {} levels deep",
                self.max_depth
            )));
        }
        Ok(())
    }

    fn leave(&mut self) {
        self.depth = self.depth.saturating_sub(1);
    }

    /// One item whose flags were read.
    fn item_with(&mut self, flags: u32) -> Result<Obj> {
        self.enter()?;
        let item = self.item_body(flags);
        self.leave();
        item
    }

    fn item_body(&mut self, flags: u32) -> Result<Obj> {
        let ty = flags & 0xFF;
        let value = match ty {
            NIL | NILVALUE => return Ok(Obj::new(Value::Null)),
            EMPTYENV | BASEENV | GLOBALENV | BASENAMESPACE => {
                return Ok(Obj::new(Value::Other("an environment")));
            }
            UNBOUNDVALUE | MISSINGARG => return Ok(Obj::new(Value::Other("a missing value"))),
            REF => {
                let index = (flags >> 8) as usize;
                return match index.checked_sub(1).and_then(|i| self.refs.get(i)) {
                    Some(Some(name)) => Ok(Obj::new(Value::Symbol(Rc::clone(name)))),
                    Some(None) => Ok(Obj::new(Value::Other("an environment"))),
                    None => malformed(format!("a reference to item {index}, not read before")),
                };
            }
            SYM => {
                let name: Rc<str> = match self.item()?.value {
                    Value::Char(Some(s)) => Rc::from(decode_lossy(&s, &self.native_encoding())),
                    Value::Char(None) => Rc::from("NA"),
                    _ => return malformed("a symbol's name is not a string"),
                };
                self.refs.push(Some(Rc::clone(&name)));
                return Ok(Obj::new(Value::Symbol(name)));
            }
            PERSIST | PACKAGE | NAMESPACE => {
                self.refs.push(None);
                let _placeholder = self.int()?;
                let n = self.count(4)?;
                for _ in 0..n {
                    if !matches!(self.item()?.value, Value::Char(_)) {
                        return malformed("a namespace's name is not a list of strings");
                    }
                }
                return Ok(Obj::new(Value::Other("an environment")));
            }
            ENV => {
                self.refs.push(None);
                let _locked = self.int()?;
                // enclosure, frame, hash table, attributes
                for _ in 0..4 {
                    self.item()?;
                }
                return Ok(Obj::new(Value::Other("an environment")));
            }
            LIST | CLO | PROM | LANG | DOT | ATTRLIST | ATTRLANG => return self.pairlist(flags),
            ALTREP => return self.altrep(),
            SPECIAL | BUILTIN => {
                let n = self.count(1)?;
                self.take(n)?;
                Value::Other("a built-in function")
            }
            CHAR => {
                let n = self.int()?;
                if n == -1 {
                    Value::Char(None)
                } else {
                    let Ok(n) = usize::try_from(n) else {
                        return malformed(format!("a string's length is negative ({n})"));
                    };
                    let bytes = self.take(n)?.to_vec();
                    let levels = flags >> 12;
                    let enc = if levels & MARK_ASCII != 0 {
                        Enc::Ascii
                    } else if levels & MARK_UTF8 != 0 {
                        Enc::Utf8
                    } else if levels & MARK_LATIN1 != 0 {
                        Enc::Latin1
                    } else if levels & MARK_BYTES != 0 {
                        Enc::Bytes
                    } else {
                        Enc::Native
                    };
                    Value::Char(Some(RStr { bytes, enc }))
                }
            }
            LGL => Value::Logical(self.ints()?),
            INT => Value::Int(self.ints()?),
            REAL => Value::Real(self.reals()?),
            CPLX => {
                let n = self.count(16)?;
                self.take(n.saturating_mul(16))?;
                Value::Other("complex numbers")
            }
            RAW => {
                let n = self.count(1)?;
                self.take(n)?;
                Value::Other("raw bytes")
            }
            STR => {
                let n = self.count(4)?;
                let mut v = Vec::with_capacity(n);
                for _ in 0..n {
                    match self.item()?.value {
                        Value::Char(c) => v.push(c),
                        _ => return malformed("a character vector holds something other than strings"),
                    }
                }
                Value::Str(v)
            }
            VEC | EXPR => {
                let n = self.count(4)?;
                let mut v = Vec::with_capacity(n);
                for _ in 0..n {
                    v.push(self.item()?);
                }
                if ty == EXPR {
                    Value::Other("an expression")
                } else {
                    Value::List(v)
                }
            }
            BCODE => {
                let _reps = self.int()?;
                self.bytecode()?;
                Value::Other("byte code")
            }
            EXTPTR => {
                self.refs.push(None);
                self.item()?;
                self.item()?;
                Value::Other("an external pointer")
            }
            WEAKREF => {
                self.refs.push(None);
                Value::Other("a weak reference")
            }
            S4 => Value::Other("an S4 object"),
            _ => return malformed(format!("an item of unknown type {ty}")),
        };
        let attrs = if flags & HAS_ATTR != 0 {
            self.attributes()?
        } else {
            Vec::new()
        };
        Ok(Obj { value, attrs })
    }

    /// An attribute pairlist: its tagged cells.
    fn attributes(&mut self) -> Result<Vec<(Rc<str>, Obj)>> {
        match self.item()?.value {
            Value::Pairlist(cells) => Ok(tagged(cells)),
            Value::Null => Ok(Vec::new()),
            _ => malformed("an item's attributes are not a list"),
        }
    }

    /// A pairlist-like item (a pairlist, closure, promise, call, `...`): cells of attributes (if
    /// flagged), a tag (if flagged), a value, then the tail, read in a loop while it is another
    /// cell. Only a pairlist's cells are kept.
    fn pairlist(&mut self, first: u32) -> Result<Obj> {
        let keep = matches!(first & 0xFF, LIST | ATTRLIST);
        let mut flags = first;
        let mut attrs = Vec::new();
        let mut cells = Vec::new();
        let mut head = true;
        loop {
            let ty = flags & 0xFF;
            if flags & HAS_ATTR != 0 || matches!(ty, ATTRLIST | ATTRLANG) {
                let a = self.attributes()?;
                if head {
                    attrs = a;
                }
            }
            let tag = if flags & HAS_TAG != 0 {
                match self.item()?.value {
                    Value::Symbol(s) => Some(s),
                    _ => None,
                }
            } else {
                None
            };
            let value = self.item()?;
            if keep {
                cells.push((tag, value));
            }
            head = false;
            let next = self.int()?.cast_unsigned();
            if is_pair(next & 0xFF) {
                flags = next;
                continue;
            }
            // the tail: nil, or (a dotted pair) any other item
            self.item_with(next)?;
            break;
        }
        if keep {
            Ok(Obj {
                value: Value::Pairlist(cells),
                attrs,
            })
        } else {
            Ok(Obj::new(Value::Other("a function or call")))
        }
    }

    /// Byte code (`librdata`'s `discard_bytecode1`): the code vector, then a count of constants,
    /// each a type followed by more byte code, a call or pairlist, or an ordinary item.
    fn bytecode(&mut self) -> Result<()> {
        self.enter()?;
        let r = self.bytecode_body();
        self.leave();
        r
    }

    fn bytecode_body(&mut self) -> Result<()> {
        self.item()?;
        let n = self.count(4)?;
        for _ in 0..n {
            let ty = self.int()?.cast_unsigned();
            match ty {
                BCODE => self.bytecode()?,
                LANG | LIST | BCREPDEF | BCREPREF | ATTRLANG | ATTRLIST => self.bc_lang(ty)?,
                _ => {
                    self.item()?;
                }
            }
        }
        Ok(())
    }

    /// A call or pairlist of byte code's constants (`librdata`'s `discard_bytecode_lang`):
    /// a back reference is an integer; a definition, call or pairlist has a position (for a
    /// definition) and its own type, attributes (for the `ATTR` types), a tag item, then its
    /// value and tail, each again typed. Tails are walked in a loop.
    fn bc_lang(&mut self, first: u32) -> Result<()> {
        self.enter()?;
        let r = self.bc_lang_body(first);
        self.leave();
        r
    }

    fn bc_lang_body(&mut self, first: u32) -> Result<()> {
        let mut ty = first;
        loop {
            match ty {
                BCREPREF => {
                    self.int()?;
                    return Ok(());
                }
                BCREPDEF | LANG | LIST | ATTRLANG | ATTRLIST => {
                    if ty == BCREPDEF {
                        let _position = self.int()?;
                        ty = self.int()?.cast_unsigned();
                    }
                    if matches!(ty, ATTRLANG | ATTRLIST) {
                        self.item()?;
                    }
                    self.item()?;
                    let car = self.int()?.cast_unsigned();
                    self.bc_lang(car)?;
                    ty = self.int()?.cast_unsigned();
                }
                _ => {
                    self.item()?;
                    return Ok(());
                }
            }
        }
    }

    /// An alternative representation: its class (a pairlist whose first value is the class's
    /// symbol), its state and its attributes. The compact integer and real sequences, the
    /// `wrap_*` wrappers and deferred strings of integers are expanded; any other is kept as what
    /// it is.
    fn altrep(&mut self) -> Result<Obj> {
        let info = self.item()?;
        let state = self.item()?;
        let attr = self.item()?;
        let class = match &info.value {
            Value::Pairlist(cells) => match cells.first() {
                Some((
                    _,
                    Obj {
                        value: Value::Symbol(s),
                        ..
                    },
                )) => Rc::clone(s),
                _ => return malformed("an alternative representation has no class"),
            },
            _ => return malformed("an alternative representation has no class"),
        };
        let attrs = match attr.value {
            Value::Pairlist(cells) => tagged(cells),
            Value::Null => Vec::new(),
            _ => return malformed("an alternative representation's attributes are not a list"),
        };
        let value = match &*class {
            "compact_intseq" | "compact_realseq" => self.sequence(&state, &*class == "compact_intseq")?,
            c if c.starts_with("wrap_") => match state.value {
                Value::List(mut v) if !v.is_empty() => v.swap_remove(0).value,
                _ => return malformed("a wrapper's state holds no vector"),
            },
            "deferred_string" => deferred_string(state),
            _ => Value::Other("an alternative representation BIcraft does not expand"),
        };
        Ok(Obj { value, attrs })
    }

    /// A compact sequence's values from its state, a double vector (length, first value,
    /// step).
    fn sequence(&mut self, state: &Obj, int: bool) -> Result<Value> {
        let Value::Real(s) = &state.value else {
            return malformed("a compact sequence's state is not numbers");
        };
        let &[n, start, step] = s.as_slice() else {
            return malformed("a compact sequence's state is not three numbers");
        };
        if !(n.is_finite() && (0.0..=f64::from(i32::MAX)).contains(&n) && n.fract() == 0.0) {
            return malformed(format!("a compact sequence's length is {n}"));
        }
        let n = n as usize;
        let bytes = n.saturating_mul(if int { 4 } else { 8 });
        if bytes > self.budget {
            return Err(Error::Limit(format!(
                "compact sequences expand to more than the {} bytes allowed",
                self.budget
            )));
        }
        self.budget -= bytes;
        if !int {
            return Ok(Value::Real((0..n).map(|i| start + (i as f64) * step).collect()));
        }
        let whole = |x: f64| {
            (x.is_finite() && x.fract() == 0.0 && x.abs() <= f64::from(i32::MAX)).then_some(x as i64)
        };
        let (Some(start), Some(step)) = (whole(start), whole(step)) else {
            return malformed("a compact integer sequence starts or steps outside the integers");
        };
        let mut v = Vec::with_capacity(n);
        for i in 0..n {
            let x = (i as i64)
                .checked_mul(step)
                .and_then(|d| d.checked_add(start))
                .and_then(|x| i32::try_from(x).ok())
                .filter(|&x| x != i32::MIN);
            match x {
                Some(x) => v.push(x),
                None => return malformed("a compact integer sequence leaves the integers"),
            }
        }
        Ok(Value::Int(v))
    }
}

/// A deferred string's text: its state is a pairlist whose first value is the vector to
/// convert. Integers are written as R writes them (`NA` stays missing); numbers of another type
/// are not converted here.
fn deferred_string(state: Obj) -> Value {
    let Value::Pairlist(mut cells) = state.value else {
        return Value::Other("a deferred conversion to text BIcraft does not expand");
    };
    if cells.is_empty() {
        return Value::Other("a deferred conversion to text BIcraft does not expand");
    }
    match cells.swap_remove(0).1.value {
        Value::Int(v) => Value::Str(
            v.into_iter()
                .map(|x| {
                    (x != i32::MIN).then(|| RStr {
                        bytes: x.to_string().into_bytes(),
                        enc: Enc::Ascii,
                    })
                })
                .collect(),
        ),
        _ => Value::Other("a deferred conversion of numbers to text BIcraft does not expand"),
    }
}

fn tagged(cells: Vec<(Option<Rc<str>>, Obj)>) -> Vec<(Rc<str>, Obj)> {
    cells.into_iter().filter_map(|(t, o)| t.map(|t| (t, o))).collect()
}
