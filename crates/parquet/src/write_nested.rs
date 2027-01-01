//! A writer of nested Parquet files for tests: [`Nested`] rows under a schema of groups and
//! repeated fields, as a Delta table's checkpoints hold them ([`crate::nested`] reads them).
//!
//! Role: write parquet
//!
//! Every column is a text, `INT64`, `INT32` or boolean one; one row group, one page per column.

use crate::nested::Nested;
use crate::thrift::{Writer, ty};
use crate::write::{Codec, hybrid_packed, pack};
use crate::{Value, encoding};

/// What a field holds.
#[derive(Debug, Clone)]
pub enum Kind {
    Text,
    Int64,
    Int32,
    Bool,
    Group(Vec<Field>),
}

/// How often a field occurs.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Occurs {
    Required,
    Optional,
    Repeated,
}

#[derive(Debug, Clone)]
pub struct Field {
    pub name: String,
    pub occurs: Occurs,
    pub kind: Kind,
    /// The number a table format gives the field.
    pub id: Option<i32>,
}

impl Field {
    fn of(name: &str, occurs: Occurs, kind: Kind) -> Self {
        let name = name.into();
        let id = None;
        Self {
            name,
            occurs,
            kind,
            id,
        }
    }

    /// The field numbered `id`.
    pub fn numbered(self, id: i32) -> Self {
        let id = Some(id);
        Self { id, ..self }
    }

    /// An optional value.
    pub fn value(name: &str, kind: Kind) -> Self {
        Self::of(name, Occurs::Optional, kind)
    }

    /// An optional group.
    pub fn group(name: &str, fields: Vec<Field>) -> Self {
        Self::of(name, Occurs::Optional, Kind::Group(fields))
    }

    /// An optional list of `element`s.
    pub fn list_of(name: &str, element: Field) -> Self {
        let list = Self::of("list", Occurs::Repeated, Kind::Group(vec![element]));
        Self::group(name, vec![list])
    }

    /// An optional list of texts, in the three-level form of the format's `LIST`.
    pub fn list(name: &str) -> Self {
        Self::list_of(name, Self::value("element", Kind::Text))
    }

    /// An optional map of texts, in the form of the format's `MAP`.
    pub fn map(name: &str) -> Self {
        let key = Self::of("key", Occurs::Required, Kind::Text);
        let pair = Kind::Group(vec![key, Self::value("value", Kind::Text)]);
        Self::group(name, vec![Self::of("key_value", Occurs::Repeated, pair)])
    }
}

/// How the pages are written.
#[derive(Debug, Clone, Copy, Default)]
pub struct Pages {
    pub snappy: bool,
    /// Data pages v2.
    pub v2: bool,
    /// Text columns through a dictionary page.
    pub dictionary: bool,
}

/// A leaf's column: its path, its levels and its values, PLAIN-encoded one by one.
struct Leaf {
    path: Vec<String>,
    code: i32,
    max_def: u32,
    max_rep: u32,
    defs: Vec<u32>,
    reps: Vec<u32>,
    values: Vec<Vec<u8>>,
}

fn code(kind: &Kind) -> i32 {
    match kind {
        Kind::Bool => 0,
        Kind::Int32 => 1,
        Kind::Int64 => 2,
        Kind::Text | Kind::Group(_) => 6,
    }
}

fn plain(v: &Value, kind: &Kind) -> Vec<u8> {
    match (v, kind) {
        (Value::Bool(b), _) => vec![u8::from(*b)],
        (Value::Int(i), Kind::Int32) => (*i as i32).to_le_bytes().to_vec(),
        (Value::Int(i), _) => i.to_le_bytes().to_vec(),
        (Value::Text(t), _) => [&(t.len() as u32).to_le_bytes()[..], t.as_bytes()].concat(),
        _ => Vec::new(),
    }
}

fn collect(fields: &[Field], path: &[String], (def, rep): (u32, u32), out: &mut Vec<Leaf>) {
    for f in fields {
        let def = def + u32::from(f.occurs != Occurs::Required);
        let rep = rep + u32::from(f.occurs == Occurs::Repeated);
        let path = [path, std::slice::from_ref(&f.name)].concat();
        match &f.kind {
            Kind::Group(fields) => collect(fields, &path, (def, rep), out),
            kind => out.push(Leaf {
                path,
                code: code(kind),
                max_def: def,
                max_rep: rep,
                defs: Vec::new(),
                reps: Vec::new(),
                values: Vec::new(),
            }),
        }
    }
}

/// Adds `v`'s entries to the leaves of `f`, which start at `leaf`; returns the leaf after them.
fn shred(f: &Field, v: &Nested, (def, rep, depth): (u32, u32, u32), leaf: usize, out: &mut [Leaf]) -> usize {
    let present = def + u32::from(f.occurs != Occurs::Required);
    let one = |v: &Nested, (def, rep, depth): (u32, u32, u32), out: &mut [Leaf]| match &f.kind {
        Kind::Group(fields) => {
            let mut at = leaf;
            for f in fields {
                let v = v.get(&f.name).unwrap_or(&Nested::Null);
                at = shred(f, v, (def, rep, depth), at, out);
            }
            at
        }
        kind => {
            if let Some(l) = out.get_mut(leaf) {
                l.defs.push(def);
                l.reps.push(rep);
                if let (Nested::Value(v), true) = (v, def == l.max_def) {
                    l.values.push(plain(v, kind));
                }
            }
            leaf + 1
        }
    };
    // an absent field's leaves each get one entry at the level of what is above it
    let absent = |out: &mut [Leaf]| {
        let mut leaves = Vec::new();
        collect(std::slice::from_ref(f), &[], (0, 0), &mut leaves);
        for l in out.iter_mut().skip(leaf).take(leaves.len()) {
            l.defs.push(def);
            l.reps.push(rep);
        }
        leaf + leaves.len()
    };
    match (v, f.occurs) {
        (Nested::Null, _) => absent(out),
        (Nested::List(items), Occurs::Repeated) => {
            let mut next = None;
            for (i, item) in items.iter().enumerate() {
                let rep = if i == 0 { rep } else { depth + 1 };
                next = Some(one(item, (present, rep, depth + 1), out));
            }
            next.unwrap_or_else(|| absent(out))
        }
        (v, _) => one(v, (present, rep, depth), out),
    }
}

fn levels(v: &[u32], max: u32) -> Vec<u8> {
    if max == 0 {
        Vec::new()
    } else {
        hybrid_packed(v, 32 - max.leading_zeros())
    }
}

fn header(kind: i32, unc: usize, comp: usize, inner: impl FnOnce(&mut Writer)) -> Vec<u8> {
    let mut w = Writer::default();
    w.begin();
    w.i32(1, kind);
    w.i32(2, unc as i32);
    w.i32(3, comp as i32);
    inner(&mut w);
    w.end();
    w.out
}

fn pages(l: &Leaf, how: Pages, codec: Codec) -> Vec<u8> {
    let mut out = Vec::new();
    let n = l.defs.len() as i32;
    let (encoding, data) = if how.dictionary && l.code == 6 {
        let mut entries: Vec<&Vec<u8>> = l.values.iter().collect();
        entries.sort();
        entries.dedup();
        let page: Vec<u8> = entries.iter().flat_map(|e| e.iter().copied()).collect();
        let body = codec.compress(&page);
        out.extend(header(2, page.len(), body.len(), |w| {
            w.field_struct(7);
            w.i32(1, entries.len() as i32);
            w.i32(2, encoding::PLAIN);
            w.end();
        }));
        out.extend(body);
        let codes: Vec<u32> = l
            .values
            .iter()
            .map(|v| entries.binary_search(&v).unwrap_or(0) as u32)
            .collect();
        (
            encoding::RLE_DICTIONARY,
            [vec![16], hybrid_packed(&codes, 16)].concat(),
        )
    } else if l.code == 0 {
        let bits: Vec<u64> = l
            .values
            .iter()
            .map(|v| u64::from(v.first() == Some(&1)))
            .collect();
        (encoding::PLAIN, pack(&bits, 1))
    } else {
        (encoding::PLAIN, l.values.concat())
    };
    let (reps, defs) = (levels(&l.reps, l.max_rep), levels(&l.defs, l.max_def));
    if how.v2 {
        let body = codec.compress(&data);
        let unc = reps.len() + defs.len() + data.len();
        out.extend(header(3, unc, reps.len() + defs.len() + body.len(), |w| {
            w.field_struct(8);
            w.i32(1, n);
            w.i32(2, n - l.values.len() as i32);
            w.i32(3, l.reps.iter().filter(|r| **r == 0).count() as i32);
            w.i32(4, encoding);
            w.i32(5, defs.len() as i32);
            w.i32(6, reps.len() as i32);
            w.end();
        }));
        out.extend([reps, defs, body].concat());
        return out;
    }
    let mut page = Vec::new();
    for (levels, max) in [(reps, l.max_rep), (defs, l.max_def)] {
        if max > 0 {
            page.extend((levels.len() as u32).to_le_bytes());
            page.extend(levels);
        }
    }
    page.extend(data);
    let body = codec.compress(&page);
    out.extend(header(0, page.len(), body.len(), |w| {
        w.field_struct(5);
        w.i32(1, n);
        w.i32(2, encoding);
        w.i32(3, encoding::RLE);
        w.i32(4, encoding::RLE);
        w.end();
    }));
    out.extend(body);
    out
}

fn schema(fields: &[Field], out: &mut Vec<Vec<u8>>) {
    for f in fields {
        let mut w = Writer::default();
        w.begin();
        if !matches!(f.kind, Kind::Group(_)) {
            w.i32(1, code(&f.kind));
        }
        w.i32(
            3,
            match f.occurs {
                Occurs::Required => 0,
                Occurs::Optional => 1,
                Occurs::Repeated => 2,
            },
        );
        w.bin(4, f.name.as_bytes());
        match &f.kind {
            Kind::Group(fields) => {
                w.i32(5, fields.len() as i32);
                match fields.as_slice() {
                    // LIST, MAP
                    [only] if only.occurs == Occurs::Repeated && only.name == "list" => w.i32(6, 3),
                    [only] if only.occurs == Occurs::Repeated && only.name == "key_value" => w.i32(6, 1),
                    _ => {}
                }
            }
            // UTF8
            Kind::Text => w.i32(6, 0),
            _ => {}
        }
        if let Some(id) = f.id {
            w.i32(9, id);
        }
        w.end();
        out.push(w.out);
        if let Kind::Group(fields) = &f.kind {
            schema(fields, out);
        }
    }
}

/// The bytes of a file holding `rows` (each a [`Nested::Group`]) under `fields`.
pub fn to_bytes(fields: &[Field], rows: &[Nested], how: Pages) -> Vec<u8> {
    let codec = if how.snappy {
        Codec::Snappy
    } else {
        Codec::Uncompressed
    };
    let mut leaves = Vec::new();
    collect(fields, &[], (0, 0), &mut leaves);
    for row in rows {
        let mut at = 0;
        for f in fields {
            let v = row.get(&f.name).unwrap_or(&Nested::Null);
            at = shred(f, v, (0, 0, 0), at, &mut leaves);
        }
    }
    let mut out = b"PAR1".to_vec();
    let mut chunks = Vec::new();
    for l in &leaves {
        let start = out.len();
        out.extend(pages(l, how, codec));
        chunks.push((l, start, out.len() - start));
    }
    let mut elements = Vec::new();
    schema(fields, &mut elements);
    let mut w = Writer::default();
    w.begin();
    w.i32(1, 1);
    w.list(2, ty::STRUCT, elements.len() + 1);
    w.begin();
    w.bin(4, b"schema");
    w.i32(5, fields.len() as i32);
    w.end();
    elements.iter().for_each(|e| w.out.extend(e));
    w.i64(3, rows.len() as i64);
    w.list(4, ty::STRUCT, 1);
    w.begin();
    w.list(1, ty::STRUCT, chunks.len());
    for (l, start, len) in chunks {
        w.begin();
        w.i64(2, start as i64);
        w.field_struct(3);
        w.i32(1, l.code);
        w.list(2, ty::I32, 1);
        w.elem_i32(encoding::PLAIN);
        w.list(3, ty::BINARY, l.path.len());
        l.path.iter().for_each(|p| w.elem_bin(p.as_bytes()));
        w.i32(4, codec.id());
        w.i64(5, l.defs.len() as i64);
        w.i64(6, len as i64);
        w.i64(7, len as i64);
        w.i64(9, start as i64);
        w.end();
        w.end();
    }
    w.i64(2, 0);
    w.i64(3, rows.len() as i64);
    w.end();
    w.end();
    let meta = w.out;
    out.extend(&meta);
    out.extend((meta.len() as u32).to_le_bytes());
    out.extend(b"PAR1");
    out
}
