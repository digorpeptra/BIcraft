//! Spatial values of G108's fifth lot (2026-12-02): `Geography.FromWellKnownText`,
//! `Geography.ToWellKnownText`, `GeographyPoint.From` and their `Geometry` twins. A spatial value
//! is a record, as the public Power Query M reference describes: `Kind` (the shape's name in
//! capitals), then for a point its coordinates (`Longitude` and `Latitude` for geography, `X` and
//! `Y` for geometry, then `Z` and `M` when it has them), for a line string `Points` (a list of
//! points), for a polygon `Rings` (a list of line strings), and for the multi shapes and
//! collections `Components` (a list of shapes). The text is Well-Known Text (OGC Simple Features,
//! the public standard); the `SRID=…;` prefix and the shapes' spacing on output are our reading
//! (`docs/formats/data-sources.md`, "Added in G108").

use super::{Builtin, arg, b, number, opt_number, record, text};
use crate::m::eval::Interp;
use crate::m::value::{Res, Value, err, expr_err};

pub(crate) static FUNCS: &[Builtin] = &[
    b("Geography.FromWellKnownText", 1, 1, geography_from),
    b("Geography.ToWellKnownText", 1, 2, geography_to),
    b("GeographyPoint.From", 2, 5, geography_point),
    b("Geometry.FromWellKnownText", 1, 1, geometry_from),
    b("Geometry.ToWellKnownText", 1, 2, geometry_to),
    b("GeometryPoint.From", 2, 5, geometry_point),
];

/// How deep collections may nest, in text or in records.
const MAX_DEPTH: usize = 64;

/// The coordinate names of each flavour.
#[derive(Clone, Copy)]
struct Axes {
    x: &'static str,
    y: &'static str,
}

const GEOGRAPHY: Axes = Axes {
    x: "Longitude",
    y: "Latitude",
};
const GEOMETRY: Axes = Axes { x: "X", y: "Y" };

fn bad<T>(message: impl Into<String>) -> Res<T> {
    err("DataFormat.Error", message)
}

// ---------------------------------------------------------------------------------------------
// Points
// ---------------------------------------------------------------------------------------------

fn geography_point(_: &mut Interp, a: &[Value]) -> Res<Value> {
    point_from(a, GEOGRAPHY)
}

fn geometry_point(_: &mut Interp, a: &[Value]) -> Res<Value> {
    point_from(a, GEOMETRY)
}

/// `GeographyPoint.From(longitude, latitude, z, m, srid)`: a point record; `Z`, `M` and `SRID`
/// are fields only when given.
fn point_from(a: &[Value], axes: Axes) -> Res<Value> {
    let mut fields = vec![
        ("Kind", Value::text("POINT")),
        (axes.x, Value::num(finite(number(arg(a, 0))?)?)),
        (axes.y, Value::num(finite(number(arg(a, 1))?)?)),
    ];
    for (name, i) in [("Z", 2), ("M", 3)] {
        if let Some(v) = opt_number(arg(a, i))? {
            fields.push((name, Value::num(finite(v)?)));
        }
    }
    if let Some(srid) = opt_number(arg(a, 4))? {
        if srid.fract() != 0.0 || !(0.0..=f64::from(i32::MAX)).contains(&srid) {
            return expr_err(format!("The spatial reference {srid} must be a whole number."));
        }
        fields.push(("SRID", Value::num(srid)));
    }
    Ok(Value::record(fields))
}

fn finite(x: f64) -> Res<f64> {
    if x.is_finite() {
        Ok(x)
    } else {
        expr_err("A coordinate must be a finite number.")
    }
}

// ---------------------------------------------------------------------------------------------
// Reading Well-Known Text
// ---------------------------------------------------------------------------------------------

fn geography_from(interp: &mut Interp, a: &[Value]) -> Res<Value> {
    if arg(a, 0).is_null() {
        return Ok(Value::Null);
    }
    read(interp, text(arg(a, 0))?, GEOGRAPHY)
}

fn geometry_from(interp: &mut Interp, a: &[Value]) -> Res<Value> {
    if arg(a, 0).is_null() {
        return Ok(Value::Null);
    }
    read(interp, text(arg(a, 0))?, GEOMETRY)
}

#[derive(Debug, Clone, PartialEq)]
enum Tok {
    Word(String),
    Num(f64),
    Open,
    Close,
    Comma,
}

fn tokens(s: &str) -> Res<Vec<Tok>> {
    let mut out = Vec::new();
    let mut chars = s.char_indices().peekable();
    while let Some(&(i, c)) = chars.peek() {
        match c {
            c if c.is_whitespace() => {
                chars.next();
            }
            '(' => {
                chars.next();
                out.push(Tok::Open);
            }
            ')' => {
                chars.next();
                out.push(Tok::Close);
            }
            ',' => {
                chars.next();
                out.push(Tok::Comma);
            }
            c if c.is_ascii_alphabetic() => {
                let mut w = String::new();
                while let Some(&(_, c)) = chars.peek() {
                    if !c.is_ascii_alphabetic() {
                        break;
                    }
                    w.push(c.to_ascii_uppercase());
                    chars.next();
                }
                out.push(Tok::Word(w));
            }
            c if c.is_ascii_digit() || matches!(c, '-' | '+' | '.') => {
                let mut end = i;
                while let Some(&(j, c)) = chars.peek() {
                    let exp_sign =
                        matches!(c, '-' | '+') && s.get(..j).is_some_and(|p| p.ends_with(['e', 'E']));
                    if !(c.is_ascii_digit() || c == '.' || matches!(c, 'e' | 'E') || exp_sign || j == i) {
                        break;
                    }
                    end = j + c.len_utf8();
                    chars.next();
                }
                let n: f64 = s
                    .get(i..end)
                    .and_then(|t| t.parse().ok())
                    .filter(|n: &f64| n.is_finite())
                    .map_or_else(
                        || bad(format!("'{}' is not a coordinate.", s.get(i..end).unwrap_or(""))),
                        Ok,
                    )?;
                out.push(Tok::Num(n));
            }
            other => return bad(format!("Unexpected character '{other}' in Well-Known Text.")),
        }
    }
    Ok(out)
}

struct Reader<'a> {
    toks: Vec<Tok>,
    at: usize,
    axes: Axes,
    interp: &'a mut Interp,
}

/// How many numbers a point holds and which of them are `Z` and `M`.
#[derive(Clone, Copy)]
enum Dims {
    /// No `Z`/`M` tag: two numbers, a third is `Z`, a fourth `M`.
    Free,
    Z,
    M,
    Zm,
}

fn read(interp: &mut Interp, s: &str, axes: Axes) -> Res<Value> {
    let (srid, body) = match s.trim_start().get(..5) {
        Some(p) if p.eq_ignore_ascii_case("SRID=") => {
            let rest = s.trim_start().get(5..).unwrap_or("");
            let Some((n, body)) = rest.split_once(';') else {
                return bad("A spatial reference must end with ';'.");
            };
            match n.trim().parse::<i32>() {
                Ok(n) if n >= 0 => (Some(n), body),
                _ => return bad(format!("'{}' is not a spatial reference.", n.trim())),
            }
        }
        _ => (None, s),
    };
    let mut r = Reader {
        toks: tokens(body)?,
        at: 0,
        axes,
        interp,
    };
    let v = r.shape(0)?;
    if r.at != r.toks.len() {
        return bad("Unexpected text after the shape.");
    }
    Ok(match (srid, v) {
        (Some(n), Value::Record(rec)) => {
            let mut fields: Vec<(&str, Value)> = rec
                .names
                .iter()
                .map(|n| &**n)
                .zip(rec.values.iter().cloned())
                .collect();
            fields.push(("SRID", Value::num(f64::from(n))));
            Value::record(fields)
        }
        (_, v) => v,
    })
}

impl Reader<'_> {
    fn peek(&self) -> Option<&Tok> {
        self.toks.get(self.at)
    }

    fn next(&mut self) -> Option<Tok> {
        let t = self.toks.get(self.at).cloned();
        self.at += 1;
        t
    }

    fn expect(&mut self, t: Tok, what: &str) -> Res<()> {
        if self.next() == Some(t) {
            Ok(())
        } else {
            bad(format!("Expected {what} in Well-Known Text."))
        }
    }

    /// `KIND [Z|M|ZM] (EMPTY | body)`.
    fn shape(&mut self, depth: usize) -> Res<Value> {
        if depth > MAX_DEPTH {
            return bad("The shape's collections are nested too deeply.");
        }
        let kind = match self.next() {
            Some(Tok::Word(w)) => w,
            _ => return bad("Expected a shape's name in Well-Known Text."),
        };
        let dims = match self.peek() {
            Some(Tok::Word(w)) if w == "Z" || w == "M" || w == "ZM" => {
                let d = match w.as_str() {
                    "Z" => Dims::Z,
                    "M" => Dims::M,
                    _ => Dims::Zm,
                };
                self.at += 1;
                d
            }
            _ => Dims::Free,
        };
        let empty = matches!(self.peek(), Some(Tok::Word(w)) if w == "EMPTY");
        if empty {
            self.at += 1;
        }
        let head = ("Kind", Value::text(kind.as_str()));
        let list = |name: &'static str, items: Vec<Value>| {
            Value::record(vec![head.clone(), (name, Value::list(items))])
        };
        Ok(match kind.as_str() {
            "POINT" if empty => Value::record(vec![head]),
            "POINT" => {
                self.expect(Tok::Open, "'('")?;
                let p = self.point(dims)?;
                self.expect(Tok::Close, "')'")?;
                p
            }
            "LINESTRING" => list("Points", if empty { Vec::new() } else { self.points(dims)? }),
            "POLYGON" => list("Rings", if empty { Vec::new() } else { self.rings(dims)? }),
            "MULTIPOINT" => list(
                "Components",
                if empty {
                    Vec::new()
                } else {
                    self.items(|r| {
                        // `(1 2)` or a bare `1 2`
                        if r.peek() == Some(&Tok::Open) {
                            r.at += 1;
                            let p = r.point(dims)?;
                            r.expect(Tok::Close, "')'")?;
                            Ok(p)
                        } else {
                            r.point(dims)
                        }
                    })?
                },
            ),
            "MULTILINESTRING" => list(
                "Components",
                if empty {
                    Vec::new()
                } else {
                    self.items(|r| Ok(line("LINESTRING", r.points(dims)?)))?
                },
            ),
            "MULTIPOLYGON" => list(
                "Components",
                if empty {
                    Vec::new()
                } else {
                    self.items(|r| {
                        let rings = r.rings(dims)?;
                        Ok(Value::record(vec![
                            ("Kind", Value::text("POLYGON")),
                            ("Rings", Value::list(rings)),
                        ]))
                    })?
                },
            ),
            "GEOMETRYCOLLECTION" => list(
                "Components",
                if empty {
                    Vec::new()
                } else {
                    self.items(|r| r.shape(depth + 1))?
                },
            ),
            other => return bad(format!("'{other}' is not a shape of Well-Known Text.")),
        })
    }

    /// `( item, item, … )`.
    fn items(&mut self, mut item: impl FnMut(&mut Self) -> Res<Value>) -> Res<Vec<Value>> {
        self.expect(Tok::Open, "'('")?;
        let mut out = Vec::new();
        loop {
            self.interp.tick(1)?;
            out.push(item(self)?);
            match self.next() {
                Some(Tok::Comma) => {}
                Some(Tok::Close) => return Ok(out),
                _ => return bad("Expected ',' or ')' in Well-Known Text."),
            }
        }
    }

    /// `( point, point, … )`.
    fn points(&mut self, dims: Dims) -> Res<Vec<Value>> {
        self.items(|r| r.point(dims))
    }

    /// `( (points), (points), … )`: each ring a line string.
    fn rings(&mut self, dims: Dims) -> Res<Vec<Value>> {
        self.items(|r| Ok(line("LINESTRING", r.points(dims)?)))
    }

    /// The numbers of one point.
    fn point(&mut self, dims: Dims) -> Res<Value> {
        let mut nums = Vec::new();
        while let Some(Tok::Num(n)) = self.peek() {
            nums.push(*n);
            self.at += 1;
            if nums.len() > 4 {
                return bad("A point has at most four coordinates.");
            }
        }
        let names: &[&str] = match (dims, nums.len()) {
            (Dims::Free, 2) => &[self.axes.x, self.axes.y],
            (Dims::Free | Dims::Z, 3) => &[self.axes.x, self.axes.y, "Z"],
            (Dims::M, 3) => &[self.axes.x, self.axes.y, "M"],
            (Dims::Free | Dims::Zm, 4) => &[self.axes.x, self.axes.y, "Z", "M"],
            _ => return bad("A point has the wrong number of coordinates."),
        };
        let mut fields = vec![("Kind", Value::text("POINT"))];
        fields.extend(names.iter().zip(nums).map(|(n, x)| (*n, Value::num(x))));
        Ok(Value::record(fields))
    }
}

fn line(kind: &str, points: Vec<Value>) -> Value {
    Value::record(vec![("Kind", Value::text(kind)), ("Points", Value::list(points))])
}

// ---------------------------------------------------------------------------------------------
// Writing Well-Known Text
// ---------------------------------------------------------------------------------------------

fn geography_to(interp: &mut Interp, a: &[Value]) -> Res<Value> {
    write(interp, a, GEOGRAPHY)
}

fn geometry_to(interp: &mut Interp, a: &[Value]) -> Res<Value> {
    write(interp, a, GEOMETRY)
}

/// `Geography.ToWellKnownText(input, omitSRID)`: the record as Well-Known Text, prefixed by
/// `SRID=n;` when it has an `SRID` field and `omitSRID` is not true.
fn write(interp: &mut Interp, a: &[Value], axes: Axes) -> Res<Value> {
    if arg(a, 0).is_null() {
        return Ok(Value::Null);
    }
    let r = record(arg(a, 0))?.clone();
    let omit = match arg(a, 1) {
        Value::Null => false,
        Value::Logical(b) => *b,
        other => return super::conv_err(other, "Logical"),
    };
    let mut out = String::new();
    if !omit && let Some(srid) = r.get("SRID") {
        let n = number(&srid.clone().check()?)?;
        out.push_str(&format!("SRID={};", coord(n)?));
    }
    shape_text(interp, &Value::Record(r), axes, 0, &mut out)?;
    Ok(Value::text(out))
}

fn coord(x: f64) -> Res<String> {
    if x.is_finite() {
        Ok(format!("{x}"))
    } else {
        expr_err("A coordinate must be a finite number.")
    }
}

fn kind_of(r: &crate::m::value::Record) -> Res<String> {
    match r.get("Kind") {
        Some(Value::Text(t)) => Ok(t.to_ascii_uppercase()),
        _ => expr_err("A spatial record needs a text field Kind."),
    }
}

fn list_field(r: &crate::m::value::Record, name: &str) -> Res<Vec<Value>> {
    match r.get(name) {
        Some(Value::List(l)) => Ok(l.to_vec()),
        Some(other) => super::conv_err(other, "List"),
        None => expr_err(format!("The spatial record lacks its field {name}.")),
    }
}

fn shape_text(interp: &mut Interp, v: &Value, axes: Axes, depth: usize, out: &mut String) -> Res<()> {
    if depth > MAX_DEPTH {
        return expr_err("The shape's collections are nested too deeply.");
    }
    interp.tick(1)?;
    let r = record(v)?.clone();
    let kind = kind_of(&r)?;
    match kind.as_str() {
        "POINT" => {
            if r.get(axes.x).is_none() && r.get(axes.y).is_none() {
                out.push_str("POINT EMPTY");
                return Ok(());
            }
            let has_z = r.get("Z").is_some_and(|z| !z.is_null());
            let has_m = r.get("M").is_some_and(|m| !m.is_null());
            out.push_str(if has_m && !has_z { "POINT M (" } else { "POINT (" });
            coords(&r, axes, out)?;
            out.push(')');
        }
        "LINESTRING" => {
            let points = list_field(&r, "Points")?;
            out.push_str("LINESTRING");
            out.push_str(m_tag(v, 0));
            out.push(' ');
            point_list(interp, &points, axes, out)?;
        }
        "POLYGON" => {
            let rings = list_field(&r, "Rings")?;
            out.push_str("POLYGON");
            out.push_str(m_tag(v, 0));
            out.push(' ');
            ring_list(interp, &rings, axes, out)?;
        }
        "MULTIPOINT" | "MULTILINESTRING" | "MULTIPOLYGON" | "GEOMETRYCOLLECTION" => {
            let parts = list_field(&r, "Components")?;
            out.push_str(&kind);
            if kind != "GEOMETRYCOLLECTION" {
                out.push_str(m_tag(v, 0));
            }
            if parts.is_empty() {
                out.push_str(" EMPTY");
                return Ok(());
            }
            out.push_str(" (");
            for (i, p) in parts.iter().enumerate() {
                if i > 0 {
                    out.push_str(", ");
                }
                let pr = record(p)?.clone();
                match kind.as_str() {
                    "MULTIPOINT" => {
                        out.push('(');
                        coords(&pr, axes, out)?;
                        out.push(')');
                    }
                    "MULTILINESTRING" => point_list(interp, &list_field(&pr, "Points")?, axes, out)?,
                    "MULTIPOLYGON" => ring_list(interp, &list_field(&pr, "Rings")?, axes, out)?,
                    _ => shape_text(interp, p, axes, depth + 1, out)?,
                }
            }
            out.push(')');
        }
        other => return expr_err(format!("'{other}' is not a shape of Well-Known Text.")),
    }
    Ok(())
}

/// `(x y, x y)` or `EMPTY`.
fn point_list(interp: &mut Interp, points: &[Value], axes: Axes, out: &mut String) -> Res<()> {
    if points.is_empty() {
        out.push_str("EMPTY");
        return Ok(());
    }
    out.push('(');
    bare_points(interp, points, axes, out)?;
    out.push(')');
    Ok(())
}

fn bare_points(interp: &mut Interp, points: &[Value], axes: Axes, out: &mut String) -> Res<()> {
    for (i, p) in points.iter().enumerate() {
        interp.tick(1)?;
        if i > 0 {
            out.push_str(", ");
        }
        coords(record(p)?, axes, out)?;
    }
    Ok(())
}

fn ring_list(interp: &mut Interp, rings: &[Value], axes: Axes, out: &mut String) -> Res<()> {
    if rings.is_empty() {
        out.push_str("EMPTY");
        return Ok(());
    }
    out.push('(');
    for (i, ring) in rings.iter().enumerate() {
        if i > 0 {
            out.push_str(", ");
        }
        out.push('(');
        bare_points(interp, &list_field(record(ring)?, "Points")?, axes, out)?;
        out.push(')');
    }
    out.push(')');
    Ok(())
}

/// `x y [z] [m]` of a point record.
fn coords(r: &crate::m::value::Record, axes: Axes, out: &mut String) -> Res<()> {
    let get = |name: &str| -> Res<Option<f64>> {
        match r.get(name) {
            None | Some(Value::Null) => Ok(None),
            Some(v) => number(&v.clone().check()?).map(Some),
        }
    };
    let (Some(x), Some(y)) = (get(axes.x)?, get(axes.y)?) else {
        return expr_err(format!("A point needs its {} and {}.", axes.x, axes.y));
    };
    let mut parts = vec![coord(x)?, coord(y)?];
    for name in ["Z", "M"] {
        if let Some(v) = get(name)? {
            parts.push(coord(v)?);
        }
    }
    out.push_str(&parts.join(" "));
    Ok(())
}

/// ` M` when the shape's first point has an `M` but no `Z` (without the tag a third number reads
/// as `Z`), else nothing.
fn m_tag(v: &Value, depth: usize) -> &'static str {
    let Value::Record(r) = v else { return "" };
    if depth > MAX_DEPTH {
        return "";
    }
    let has = |name: &str| r.get(name).is_some_and(|x| !x.is_null());
    if has("M") && !has("Z") {
        return " M";
    }
    for name in ["Points", "Rings", "Components"] {
        if let Some(Value::List(l)) = r.get(name) {
            return l.first().map_or("", |first| m_tag(first, depth + 1));
        }
    }
    ""
}
