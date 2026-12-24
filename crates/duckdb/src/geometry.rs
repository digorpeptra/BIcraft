//! GEOMETRY values as well-known text, from the three layouts DuckDB stores them in: well-known
//! binary, the `spatial` extension's own blobs, and columns of coordinates for a row group whose
//! geometries are all of one kind (docs/formats/duckdb.md, *GEOMETRY*).
//!
//! Role: format duckdb value

use std::fmt::Write as _;

use crate::value::{Phys, Ty, Type, Value};
use crate::{Result, corrupt, unsupported};

/// DuckDB's own bound on geometries inside geometries (`Geometry::MAX_RECURSION_DEPTH`).
const MAX_DEPTH: u32 = 16;

/// How a column of geometries is stored in one row group (`GeometryStorageType`).
#[derive(Debug, Clone)]
pub(crate) enum Layout {
    /// Blobs in the form of the `spatial` extension, as storage versions before 1.5's hold them.
    Spatial,
    /// Little-endian well-known binary.
    Wkb,
    /// Lists of coordinates: the kind of every geometry, and the column's type.
    Coordinates { name: String, ty: Ty },
}

/// A geometry stored whole, as text, whose bytes `text_left` pays for ([`crate::value::string_cell`]).
pub(crate) fn cell(layout: &Layout, bytes: &[u8], what: &str, text_left: &mut usize) -> Result<Value> {
    let text = layout
        .text(bytes)
        .ok_or_else(|| corrupt(format!("a GEOMETRY of {what}")))?;
    paid(text, what, text_left)
}

/// A geometry read from columns of coordinates ([`Layout::Coordinates`]).
pub(crate) fn coordinates_cell(name: &str, v: &Value, what: &str, text_left: &mut usize) -> Result<Value> {
    if matches!(v, Value::Null) {
        return Ok(Value::Null);
    }
    let text = coordinates_text(name, v).ok_or_else(|| corrupt(format!("a GEOMETRY of {what}")))?;
    paid(text, what, text_left)
}

fn paid(text: String, what: &str, text_left: &mut usize) -> Result<Value> {
    *text_left = text_left.checked_sub(text.len()).ok_or_else(|| {
        unsupported(format!(
            "{what} holds more text in one row group than BIcraft reads at once"
        ))
    })?;
    Ok(Value::Text(text))
}

const KINDS: [&str; 7] = [
    "POINT",
    "LINESTRING",
    "POLYGON",
    "MULTIPOINT",
    "MULTILINESTRING",
    "MULTIPOLYGON",
    "GEOMETRYCOLLECTION",
];

fn kind_name(kind: u32) -> Option<&'static str> {
    KINDS.get(usize::try_from(kind.checked_sub(1)?).ok()?).copied()
}

fn dimensions(z: bool, m: bool) -> &'static str {
    match (z, m) {
        (false, false) => " ",
        (true, false) => " Z ",
        (false, true) => " M ",
        (true, true) => " ZM ",
    }
}

impl Layout {
    /// The layout a column's extra data names; the coordinates' come from 16, 32, 64 and 96 for
    /// XY, XYZ, XYM and XYZM.
    pub(crate) fn of(id: u64) -> Result<Layout> {
        let (z, m) = match id {
            0 => return Ok(Layout::Spatial),
            1 => return Ok(Layout::Wkb),
            17..=22 => (false, false),
            33..=38 => (true, false),
            65..=70 => (false, true),
            97..=102 => (true, true),
            _ => {
                return Err(unsupported(format!(
                    "the GEOMETRY layout {id} (a newer DuckDB feature)"
                )));
            }
        };
        let kind = (id % 16) as u32;
        let name = kind_name(kind).ok_or_else(|| corrupt("a GEOMETRY layout"))?;
        let plain = |ty: Type, phys: Phys, children: Vec<Ty>| Ty {
            ty,
            phys,
            children,
            scale_to_us: 1,
        };
        let axes: Vec<&str> = [("x", true), ("y", true), ("z", z), ("m", m)]
            .into_iter()
            .filter_map(|(n, held)| held.then_some(n))
            .collect();
        let mut ty = plain(
            Type::Struct(axes.iter().map(|n| ((*n).to_string(), Type::Double)).collect()),
            Phys::Struct,
            axes.iter()
                .map(|_| plain(Type::Double, Phys::F64, Vec::new()))
                .collect(),
        );
        // a line and a multipoint are lists of points, the others lists of those
        let lists = match kind {
            1 => 0,
            2 | 4 => 1,
            3 | 5 => 2,
            _ => 3,
        };
        for _ in 0..lists {
            ty = plain(Type::List(Box::new(ty.ty.clone())), Phys::List, vec![ty]);
        }
        Ok(Layout::Coordinates {
            name: format!("{name}{}", dimensions(z, m)),
            ty,
        })
    }

    /// The text of a geometry stored whole.
    fn text(&self, bytes: &[u8]) -> Option<String> {
        let converted;
        let wkb = match self {
            Layout::Spatial => {
                converted = from_spatial(bytes)?;
                converted.as_slice()
            }
            _ => bytes,
        };
        let mut out = String::new();
        let mut r = Reader(wkb);
        geometry(&mut r, &mut out, None, 0)?;
        r.0.is_empty().then_some(out)
    }
}

/// The text of a geometry read from columns of coordinates.
fn coordinates_text(name: &str, v: &Value) -> Option<String> {
    let mut out = String::from(name);
    match v {
        Value::Struct(_) => {
            out.push('(');
            nested(v, &mut out)?;
            out.push(')');
        }
        v => nested(v, &mut out)?,
    }
    Some(out)
}

fn nested(v: &Value, out: &mut String) -> Option<()> {
    match v {
        Value::Struct(axes) => {
            for (i, (_, x)) in axes.iter().enumerate() {
                let Value::Double(x) = x else { return None };
                if i > 0 {
                    out.push(' ');
                }
                number(*x, out);
            }
        }
        Value::List(items) if items.is_empty() => out.push_str("EMPTY"),
        Value::List(items) => {
            for (i, v) in items.iter().enumerate() {
                out.push_str(if i == 0 { "(" } else { ", " });
                nested(v, out)?;
            }
            out.push(')');
        }
        _ => return None,
    }
    Some(())
}

/// A coordinate as DuckDB prints it: the shortest digits that read back as it, without `.0`, and
/// with an exponent of at least two digits below 1e-4 and from 1e16 on.
fn number(x: f64, out: &mut String) {
    let written = format!("{x:e}");
    let split = written
        .split_once('e')
        .and_then(|(m, e)| Some((m, e.parse::<i32>().ok()?)));
    // writing to a String does not fail
    let _ = match split {
        Some((digits, e)) if x != 0.0 && !(-4..16).contains(&e) => {
            let sign = if e < 0 { '-' } else { '+' };
            write!(out, "{digits}e{sign}{:02}", e.unsigned_abs())
        }
        _ if x.is_nan() => write!(out, "{}", if x.is_sign_negative() { "-nan" } else { "nan" }),
        _ => write!(out, "{x}"),
    };
}

struct Reader<'a>(&'a [u8]);

impl<'a> Reader<'a> {
    fn take(&mut self, n: usize) -> Option<&'a [u8]> {
        let (head, rest) = self.0.split_at_checked(n)?;
        self.0 = rest;
        Some(head)
    }

    fn u8(&mut self) -> Option<u8> {
        self.take(1)?.first().copied()
    }

    fn u32(&mut self) -> Option<u32> {
        Some(u32::from_le_bytes(self.take(4)?.try_into().ok()?))
    }

    fn f64(&mut self) -> Option<f64> {
        Some(f64::from_le_bytes(self.take(8)?.try_into().ok()?))
    }
}

/// A geometry's byte order, kind and dimensions: `(kind, z, m)`.
fn header(r: &mut Reader<'_>) -> Option<(u32, bool, bool)> {
    if r.u8()? != 1 {
        return None;
    }
    let meta = r.u32()? & 0xFFFF;
    let flags = meta / 1000;
    Some((meta % 1000, flags & 1 != 0, flags & 2 != 0))
}

/// One vertex; `EMPTY` for a point whose coordinates are all NaN when `point`.
fn vertex(r: &mut Reader<'_>, out: &mut String, axes: usize, point: bool) -> Option<bool> {
    let mut xs = [0f64; 4];
    let xs = xs.get_mut(..axes)?;
    for x in xs.iter_mut() {
        *x = r.f64()?;
    }
    if point && xs.iter().all(|x| x.is_nan()) {
        return Some(false);
    }
    for (i, x) in xs.iter().enumerate() {
        if i > 0 {
            out.push(' ');
        }
        number(*x, out);
    }
    Some(true)
}

/// A count, then as many items in parentheses, or `EMPTY`.
fn items(
    r: &mut Reader<'_>,
    out: &mut String,
    mut one: impl FnMut(&mut Reader<'_>, &mut String) -> Option<()>,
) -> Option<()> {
    let n = r.u32()?;
    if n == 0 {
        out.push_str("EMPTY");
        return Some(());
    }
    // each item takes bytes, so the input's length bounds the loop
    for i in 0..n {
        out.push_str(if i == 0 { "(" } else { ", " });
        one(r, out)?;
    }
    out.push(')');
    Some(())
}

/// The geometry at `r` as text; `outer` holds the dimensions of the one it is in, which must be its
/// own. `None` when the bytes are not one.
fn geometry(r: &mut Reader<'_>, out: &mut String, outer: Option<(bool, bool)>, depth: u32) -> Option<()> {
    if depth >= MAX_DEPTH {
        return None;
    }
    let (kind, z, m) = header(r)?;
    if outer.is_some_and(|o| o != (z, m)) {
        return None;
    }
    out.push_str(kind_name(kind)?);
    out.push_str(dimensions(z, m));
    body(r, out, kind, (z, m), depth)
}

fn body(r: &mut Reader<'_>, out: &mut String, kind: u32, zm: (bool, bool), depth: u32) -> Option<()> {
    let axes = 2 + usize::from(zm.0) + usize::from(zm.1);
    let line = |r: &mut Reader<'_>, out: &mut String| {
        items(r, out, |r, out| vertex(r, out, axes, false).map(|_| ()))
    };
    match kind {
        1 => {
            let at = out.len();
            out.push('(');
            if vertex(r, out, axes, true)? {
                out.push(')');
            } else {
                out.truncate(at);
                out.push_str("EMPTY");
            }
            Some(())
        }
        2 => line(r, out),
        3 => items(r, out, line),
        // the parts' kind is the multi-geometry's own, unnamed; points without parentheses
        4..=6 => items(r, out, |r, out| {
            if header(r)? != (kind - 3, zm.0, zm.1) {
                return None;
            }
            if kind == 4 {
                if !vertex(r, out, axes, true)? {
                    out.push_str("EMPTY");
                }
                return Some(());
            }
            body(r, out, kind - 3, zm, depth)
        }),
        7 => items(r, out, |r, out| geometry(r, out, Some(zm), depth + 1)),
        _ => None,
    }
}

/// A blob of the `spatial` extension as well-known binary: a header, a bounding box, then each
/// geometry's kind and count before its parts, a polygon's ring sizes before its vertices.
fn from_spatial(bytes: &[u8]) -> Option<Vec<u8>> {
    let mut r = Reader(bytes);
    r.u8()?;
    let flags = r.u8()?;
    r.take(6)?;
    let (z, m, boxed) = (flags & 1 != 0, flags & 2 != 0, flags & 4 != 0);
    // another version of the extension's format
    if flags & 0xC0 != 0 {
        return None;
    }
    let axes = 2 + usize::from(z) + usize::from(m);
    if boxed {
        r.take(axes * 8)?;
    }
    let width = axes * 8;
    let mut out = Vec::with_capacity(bytes.len());
    while !r.0.is_empty() {
        let kind = r.u32()?.checked_add(1).filter(|k| *k <= 7)?;
        let n = r.u32()?;
        let count = usize::try_from(n).ok()?;
        out.push(1);
        let meta = kind + if z { 1000 } else { 0 } + if m { 2000 } else { 0 };
        out.extend(meta.to_le_bytes());
        match kind {
            1 if n == 0 => {
                for _ in 0..axes {
                    out.extend(f64::NAN.to_le_bytes());
                }
            }
            1 => out.extend(r.take(count.checked_mul(width)?)?.get(..width)?),
            2 => {
                out.extend(n.to_le_bytes());
                out.extend(r.take(count.checked_mul(width)?)?);
            }
            3 => {
                out.extend(n.to_le_bytes());
                // the sizes are padded to eight bytes
                let mut sizes = Reader(r.take(count.checked_add(count % 2)?.checked_mul(4)?)?);
                for _ in 0..n {
                    let size = sizes.u32()?;
                    out.extend(size.to_le_bytes());
                    out.extend(r.take(usize::try_from(size).ok()?.checked_mul(width)?)?);
                }
            }
            _ => out.extend(n.to_le_bytes()),
        }
    }
    Some(out)
}
