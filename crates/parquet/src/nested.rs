//! Nested columns (groups, repeated fields) read as trees: those of `Parquet.Document`'s files and of the
//! checkpoints of a Delta table's log (`docs/formats/parquet.md`, *Nested columns*). Only the leaves the
//! caller selects are decoded.
//!
//! Role: decode column
//!
//! A leaf's definition and repetition levels say, for each of its entries, how much of its path
//! is present and which repeated field starts a new item (Apache Parquet, *Nested Encoding*).
//! Each leaf's entries are decoded first, then a row is put together by walking the schema: a
//! group is null when its leaves' definition level is under its own, and a repeated field goes
//! on while the next entries' repetition level is its own.

use std::sync::Arc;

use crate::column::{self, Leaf};
use crate::encoding::{self as enc, Cur};
use crate::meta::{self, ChunkMeta, FileMeta, Logical, SchemaElement};
use crate::{Budget, Caps, ColumnType, Error, Result, Source, Value, codec, footer, malformed};

/// Deepest nesting of groups read.
const MAX_DEPTH: usize = 32;

/// One value of a nested column.
#[derive(Debug, Clone, PartialEq)]
pub enum Nested {
    /// An absent group or value.
    Null,
    Value(Value),
    /// A group's selected fields, in schema order.
    Group(Vec<(Arc<str>, Nested)>),
    /// The items of a repeated field.
    List(Vec<Nested>),
}

impl Nested {
    /// A field of a group.
    pub fn get(&self, name: &str) -> Option<&Nested> {
        match self {
            Nested::Group(fields) => fields.iter().find(|(n, _)| &**n == name).map(|(_, v)| v),
            _ => None,
        }
    }
}

#[derive(Debug)]
enum Shape {
    /// Its index among the selected leaves.
    Leaf(usize),
    /// Its selected fields: at least one.
    Group(Vec<Node>),
}

/// What a field holds, each time it occurs.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Value(ColumnType),
    Group,
    /// A group annotated `LIST`: its one field repeats, an item each time.
    List,
    /// A group annotated `MAP`: its one field repeats, a key and a value each time.
    Map,
}

/// A field with at least one selected leaf ([`Reader::fields`]).
#[derive(Debug)]
pub struct Node {
    name: Arc<str>,
    id: Option<i32>,
    kind: Kind,
    /// The definition level from which the field is present.
    def: u32,
    /// A repeated field's own repetition level.
    repeated: Option<u32>,
    shape: Shape,
}

impl Node {
    pub fn name(&self) -> &str {
        &self.name
    }

    /// The number the file's writer gave the field.
    pub fn id(&self) -> Option<i32> {
        self.id
    }

    pub fn kind(&self) -> Kind {
        self.kind
    }

    /// The selected fields of a group.
    pub fn fields(&self) -> &[Node] {
        match &self.shape {
            Shape::Group(fields) => fields,
            Shape::Leaf(_) => &[],
        }
    }

    /// Whether the field repeats: its trees are [`Nested::List`]s.
    pub fn is_repeated(&self) -> bool {
        self.repeated.is_some()
    }
}

/// What a group's annotation says it is: the logical type, else the converted one.
fn group_kind(e: &SchemaElement, fields: &[Node]) -> Kind {
    let kind = match (e.logical, e.converted) {
        (Some(Logical::List), _) | (None, Some(3)) => Kind::List,
        // `MAP_KEY_VALUE` too, which older writers put there
        (Some(Logical::Map), _) | (None, Some(1 | 2)) => Kind::Map,
        _ => Kind::Group,
    };
    match fields {
        [only] if only.is_repeated() => kind,
        _ => Kind::Group,
    }
}

/// A selected leaf.
#[derive(Debug)]
struct Selected {
    leaf: Leaf,
    /// Its index among all the leaves (the row groups' column chunks).
    column: usize,
    max_def: u32,
    max_rep: u32,
}

struct Entry {
    def: u32,
    rep: u32,
    value: Value,
}

/// The walk of the flat schema list.
struct Schema<'a> {
    rest: std::slice::Iter<'a, SchemaElement>,
    select: &'a dyn Fn(&[&str]) -> bool,
    path: Vec<&'a str>,
    leaves: Vec<Selected>,
    /// All leaves passed so far.
    columns: usize,
}

impl Schema<'_> {
    fn fields(&mut self, count: i32, def: u32, rep: u32) -> Result<Vec<Node>> {
        if self.path.len() >= MAX_DEPTH {
            return Err(Error::Limit(format!(
                "Parquet columns nested deeper than {MAX_DEPTH}"
            )));
        }
        let mut out = Vec::new();
        for _ in 0..count {
            let e = self
                .rest
                .next()
                .ok_or_else(|| malformed("a group counts more fields than the schema holds"))?;
            self.path.push(&e.name);
            let node = self.field(e, def, rep);
            self.path.pop();
            out.extend(node?);
        }
        Ok(out)
    }

    fn field(&mut self, e: &SchemaElement, def: u32, rep: u32) -> Result<Option<Node>> {
        let (def, rep) = match e.repetition {
            Some(1) => (def + 1, rep),
            Some(2) => (def + 1, rep + 1),
            _ => (def, rep),
        };
        let node = |kind, shape| {
            Some(Node {
                name: Arc::from(e.name.as_str()),
                id: e.field_id,
                kind,
                def,
                repeated: (e.repetition == Some(2)).then_some(rep),
                shape,
            })
        };
        if e.ty.is_none() {
            let fields = self.fields(e.num_children.unwrap_or(0), def, rep)?;
            return Ok(if fields.is_empty() {
                None
            } else {
                node(group_kind(e, &fields), Shape::Group(fields))
            });
        }
        let column = self.columns;
        self.columns += 1;
        if !(self.select)(&self.path) {
            return Ok(None);
        }
        let name = self.path.join(".");
        let named = |err| column::name_error(err, &name);
        let phys = column::phys_type(e).map_err(named)?;
        let (ty, conv) = column::leaf_type(e, phys).map_err(named)?;
        self.leaves.push(Selected {
            leaf: Leaf {
                name: name.clone(),
                phys,
                optional: def > 0,
                ty,
                conv,
            },
            column,
            max_def: def,
            max_rep: rep,
        });
        Ok(node(Kind::Value(ty), Shape::Leaf(self.leaves.len() - 1)))
    }
}

/// An open Parquet file whose columns may be nested, read one row group at a time.
#[derive(Debug)]
pub struct Reader<S> {
    src: S,
    meta: FileMeta,
    caps: Caps,
    fields: Vec<Node>,
    leaves: Vec<Selected>,
    budget: Budget,
    /// The entries (leaf values, nulls included) still allowed: [`Caps::max_cells`].
    entries: u64,
}

impl<S: Source> Reader<S> {
    /// Reads the footer; `select` is given each leaf's path and says whether it is read.
    pub fn open(mut src: S, caps: &Caps, select: &dyn Fn(&[&str]) -> bool) -> Result<Self> {
        let meta = footer(&mut src, caps)?;
        let (root, rest) = meta
            .schema
            .split_first()
            .ok_or_else(|| malformed("an empty schema"))?;
        let mut schema = Schema {
            rest: rest.iter(),
            select,
            path: Vec::new(),
            leaves: Vec::new(),
            columns: 0,
        };
        let fields = schema.fields(root.num_children.unwrap_or(0), 0, 0)?;
        if schema.rest.next().is_some() {
            return Err(malformed("the schema holds more fields than its groups count"));
        }
        let (leaves, columns) = (schema.leaves, schema.columns);
        if leaves.len() > caps.max_columns {
            return Err(Error::Limit(format!(
                "{} columns (max {})",
                leaves.len(),
                caps.max_columns
            )));
        }
        if meta.row_groups.iter().any(|g| g.columns.len() != columns) {
            return Err(malformed(
                "a row group has another number of columns than the schema",
            ));
        }
        Ok(Self {
            src,
            caps: caps.clone(),
            fields,
            leaves,
            budget: Budget::new(caps.max_value_bytes, caps.max_value_total),
            entries: caps.max_cells,
            meta,
        })
    }

    /// The selected columns, in schema order.
    pub fn fields(&self) -> &[Node] {
        &self.fields
    }

    /// Counts what is read against `budget`, which other readers share.
    pub fn count_in(&mut self, budget: Budget) {
        self.budget = budget;
    }

    /// The number of row groups.
    pub fn groups(&self) -> usize {
        self.meta.row_groups.len()
    }

    /// The rows of row group `i`, each a [`Nested::Group`] of the selected columns.
    pub fn read_group(&mut self, i: usize) -> Result<Vec<Nested>> {
        self.read_first(i, usize::MAX)
    }

    /// The first `max` rows of row group `i`: of each column, only the pages they need are decoded.
    pub fn read_first(&mut self, i: usize, max: usize) -> Result<Vec<Nested>> {
        let g = self
            .meta
            .row_groups
            .get(i)
            .ok_or_else(|| malformed("no such row group"))?;
        let rows = usize::try_from(g.num_rows).map_err(|_| malformed("a negative row count"))?;
        if rows.min(max) > self.caps.max_rows {
            return Err(Error::Limit(format!("more than {} rows", self.caps.max_rows)));
        }
        if self.leaves.is_empty() {
            return Ok(Vec::new());
        }
        let whole = max >= rows;
        let mut columns: Vec<Vec<Entry>> = Vec::with_capacity(self.leaves.len());
        for s in &self.leaves {
            let named = |e| column::name_error(e, &s.leaf.name);
            let chunk = g
                .columns
                .get(s.column)
                .ok_or_else(|| malformed("missing column chunk"))?;
            let (start, len) = column::chunk_range(chunk).map_err(named)?;
            if len > self.caps.max_chunk_bytes {
                return Err(Error::Limit(format!(
                    "a Parquet column chunk is larger than {} bytes",
                    self.caps.max_chunk_bytes
                )));
            }
            let over = || Error::Limit(format!("more than {} cells", self.caps.max_cells));
            let n = u64::try_from(chunk.num_values).map_err(|_| malformed("a negative value count"))?;
            if whole {
                self.entries = self.entries.checked_sub(n).ok_or_else(over)?;
            }
            let data = self
                .src
                .read_at(start, len)
                .map_err(|_| named(malformed("a column chunk lies outside the file")))?;
            let read = entries(&data, chunk, s, (&self.caps, max), &mut self.budget).map_err(named)?;
            if !whole {
                self.entries = self.entries.checked_sub(read.len() as u64).ok_or_else(over)?;
            }
            columns.push(read);
        }
        let mut walk = Walk {
            at: vec![0; columns.len()],
            columns,
        };
        let mut out = Vec::with_capacity(rows.min(walk.columns.first().map_or(0, Vec::len)));
        for _ in 0..rows.min(max) {
            if (0..walk.columns.len()).any(|leaf| walk.peek(leaf).is_none_or(|e| e.rep != 0)) {
                return Err(malformed("a column holds fewer rows than its row group"));
            }
            out.push(walk.group(&self.fields)?);
        }
        if whole && (0..walk.columns.len()).any(|leaf| walk.peek(leaf).is_some()) {
            return Err(malformed("a column holds more rows than its row group"));
        }
        Ok(out)
    }
}

fn leaves_of(node: &Node, out: &mut Vec<usize>) {
    match &node.shape {
        Shape::Leaf(i) => out.push(*i),
        Shape::Group(fields) => fields.iter().for_each(|f| leaves_of(f, out)),
    }
}

/// The leaves' entries, each read once in order.
struct Walk {
    columns: Vec<Vec<Entry>>,
    /// The next entry of each leaf.
    at: Vec<usize>,
}

impl Walk {
    fn peek(&self, leaf: usize) -> Option<&Entry> {
        self.columns.get(leaf)?.get(*self.at.get(leaf)?)
    }

    fn take(&mut self, leaf: usize) -> Result<Value> {
        let missing = || malformed("a nested column without an entry");
        let at = self.at.get_mut(leaf).ok_or_else(missing)?;
        let entry = self.columns.get_mut(leaf).and_then(|c| c.get_mut(*at));
        let entry = entry.ok_or_else(missing)?;
        *at += 1;
        Ok(std::mem::replace(&mut entry.value, Value::Null))
    }

    /// What `test` says of the next entry of every one of `leaves`, which must agree.
    fn agree(&self, leaves: &[usize], test: impl Fn(Option<&Entry>) -> bool) -> Result<bool> {
        let mut answers = leaves.iter().map(|leaf| test(self.peek(*leaf)));
        let first = answers.next().unwrap_or(false);
        if answers.any(|a| a != first) {
            return Err(malformed("the columns of a group disagree on its shape"));
        }
        Ok(first)
    }

    fn group(&mut self, fields: &[Node]) -> Result<Nested> {
        let mut out = Vec::with_capacity(fields.len());
        for f in fields {
            out.push((Arc::clone(&f.name), self.field(f)?));
        }
        Ok(Nested::Group(out))
    }

    fn field(&mut self, node: &Node) -> Result<Nested> {
        let mut leaves = Vec::new();
        leaves_of(node, &mut leaves);
        if !self.agree(&leaves, |e| e.is_some_and(|e| e.def >= node.def))? {
            for leaf in leaves {
                self.take(leaf)?;
            }
            return Ok(match node.repeated {
                None => Nested::Null,
                Some(_) => Nested::List(Vec::new()),
            });
        }
        let Some(rep) = node.repeated else {
            return self.content(node);
        };
        let mut items = vec![self.content(node)?];
        while self.agree(&leaves, |e| e.is_some_and(|e| e.rep == rep))? {
            items.push(self.content(node)?);
        }
        Ok(Nested::List(items))
    }

    /// A present field's value, or one item of a repeated one.
    fn content(&mut self, node: &Node) -> Result<Nested> {
        match &node.shape {
            Shape::Group(fields) => self.group(fields),
            Shape::Leaf(leaf) => self.take(*leaf).map(Nested::Value),
        }
    }
}

/// `n` levels of at most `max`; none are written when `max` is 0.
fn levels(cur: &mut Cur, max: u32, n: usize) -> Result<Vec<u32>> {
    if max == 0 {
        return Ok(vec![0; n]);
    }
    let l = enc::hybrid(cur, 32 - max.leading_zeros(), n)?;
    if l.iter().any(|x| *x > max) {
        return Err(malformed("a level over the maximum"));
    }
    Ok(l)
}

/// The levels of a v1 data page: their length, then the runs.
fn levels_v1<'a>(cur: &mut Cur<'a>, max: u32, encoding: i32) -> Result<&'a [u8]> {
    if max == 0 {
        return Ok(&[]);
    }
    if encoding != enc::RLE {
        return Err(Error::Unsupported(format!(
            "{} levels are not read",
            enc::name(encoding)
        )));
    }
    let len = cur.u32_le()? as usize;
    cur.take(len)
}

/// A column chunk's entries: of its first rows, at least as many as asked, with the caps.
fn entries(
    data: &[u8],
    chunk: &ChunkMeta,
    s: &Selected,
    (caps, rows): (&Caps, usize),
    budget: &mut Budget,
) -> Result<Vec<Entry>> {
    column::check_type(chunk, &s.leaf)?;
    let total = usize::try_from(chunk.num_values).map_err(|_| malformed("a negative value count"))?;
    let mut out: Vec<Entry> = Vec::new();
    let mut dict: Option<Vec<Value>> = None;
    let mut pos = 0usize;
    // the entries that start a row: the last row wanted ends where the next one starts
    let mut started = 0usize;
    while out.len() < total && started <= rows {
        let rest = data
            .get(pos..)
            .filter(|r| !r.is_empty())
            .ok_or_else(|| malformed("the column chunk ends before all its values"))?;
        let (h, hlen) = meta::page_header(rest)?;
        let unc = column::size(h.uncompressed, caps)?;
        let comp = column::size(h.compressed, caps)?;
        let end = hlen.checked_add(comp).ok_or_else(|| malformed("bad page"))?;
        let body = rest
            .get(hlen..end)
            .ok_or_else(|| malformed("a page past its chunk"))?;
        pos = pos.checked_add(end).ok_or_else(|| malformed("bad page"))?;
        let count = |n: i32| {
            let n = usize::try_from(n).ok().filter(|n| *n <= total - out.len());
            let n = n.ok_or_else(|| malformed("a page holds more values than its column chunk"))?;
            // (before its levels are made: a few bytes say any number of them)
            if out.len().saturating_add(n) as u64 > caps.max_cells {
                return Err(Error::Limit(format!("more than {} cells", caps.max_cells)));
            }
            Ok(n)
        };
        let length = |n: i32| usize::try_from(n).map_err(|_| malformed("a negative level length"));
        let (n, encoding, reps, defs, values) = match h.ty {
            meta::DICTIONARY_PAGE => {
                if dict.is_some() {
                    return Err(malformed("a second dictionary page"));
                }
                let (p, _) = column::dictionary_page(&h, chunk.codec, body, unc, s.leaf.phys, Vec::new())?;
                dict = Some(column::convert(p, s.leaf.conv, budget)?);
                continue;
            }
            meta::DATA_PAGE => {
                let d = h
                    .data
                    .ok_or_else(|| malformed("a data page without its header"))?;
                let n = count(d.num_values)?;
                let page = codec::decompress(chunk.codec, body, unc, Vec::new())?;
                let mut cur = Cur::new(&page);
                let reps = levels(
                    &mut Cur::new(levels_v1(&mut cur, s.max_rep, d.rep_encoding)?),
                    s.max_rep,
                    n,
                )?;
                let defs = levels(
                    &mut Cur::new(levels_v1(&mut cur, s.max_def, d.def_encoding)?),
                    s.max_def,
                    n,
                )?;
                let left = cur.take(cur.left())?.to_vec();
                (n, d.encoding, reps, defs, left)
            }
            meta::DATA_PAGE_V2 => {
                let d = h.v2.ok_or_else(|| malformed("a data page without its header"))?;
                let n = count(d.num_values)?;
                let mut cur = Cur::new(body);
                let (rep_len, def_len) = (length(d.rep_len)?, length(d.def_len)?);
                let reps = levels(&mut Cur::new(cur.take(rep_len)?), s.max_rep, n)?;
                let defs = levels(&mut Cur::new(cur.take(def_len)?), s.max_def, n)?;
                let size = unc
                    .checked_sub(rep_len)
                    .and_then(|u| u.checked_sub(def_len))
                    .ok_or_else(|| malformed("levels longer than their page"))?;
                let left = cur.take(cur.left())?;
                let values = if d.compressed {
                    codec::decompress(chunk.codec, left, size, Vec::new())?.into_owned()
                } else {
                    left.to_vec()
                };
                (n, d.encoding, reps, defs, values)
            }
            // index pages and page types this reader does not know
            _ => continue,
        };
        let present = defs.iter().filter(|d| **d == s.max_def).count();
        let cur = &mut Cur::new(&values);
        let mut values =
            column::values(cur, encoding, &s.leaf, present, dict.as_deref(), budget)?.into_iter();
        out.try_reserve(n)
            .map_err(|_| Error::Limit(format!("cannot hold {n} Parquet values")))?;
        for (def, rep) in defs.into_iter().zip(reps) {
            let value = if def == s.max_def {
                values
                    .next()
                    .ok_or_else(|| malformed("fewer values than definition levels"))?
            } else {
                Value::Null
            };
            started = started.saturating_add(usize::from(rep == 0));
            out.push(Entry { def, rep, value });
        }
    }
    Ok(out)
}

/// Reads the selected columns of a whole file, one [`Nested::Group`] per row.
pub fn read(bytes: &[u8], caps: &Caps, select: &dyn Fn(&[&str]) -> bool) -> Result<Vec<Nested>> {
    let mut r = Reader::open(bytes, caps, select)?;
    let mut out = Vec::new();
    for i in 0..r.groups() {
        out.extend(r.read_group(i)?);
        if out.len() > caps.max_rows {
            return Err(Error::Limit(format!("more than {} rows", caps.max_rows)));
        }
    }
    Ok(out)
}
