//! The rows of a `dax.evaluate` answer, as JSON objects or as their compact text, written as the
//! rows are read: a caller that sends text ([`crate::Session::execute_text`]) builds no object per
//! row. The text is, byte for byte, what `serde_json` writes for the objects.
//!
//! Role: write query row json

use std::borrow::Cow;

use serde_json::{Map, Value, json};

use super::{V, currency, ymd};

/// An answer whose rows may be held apart, as text: `value` then has empty `rows` in each of its
/// `results`, and `rows` the text of each.
pub(crate) struct Answer {
    pub(super) value: Value,
    pub(super) rows: Vec<Vec<u8>>,
}

impl Answer {
    pub(crate) fn into_parts(self) -> (Value, Vec<Vec<u8>>) {
        (self.value, self.rows)
    }
}

/// `value` with its `rows`, held apart as text, back in it.
pub(crate) fn with_rows(mut value: Value, rows: &[Vec<u8>]) -> Value {
    let results = value.get_mut("results").and_then(Value::as_array_mut);
    for (r, rows) in results.into_iter().flatten().zip(rows) {
        if let (Some(r), Ok(rows)) = (r.get_mut("rows"), serde_json::from_slice(rows)) {
            *r = rows;
        }
    }
    value
}

/// The compact JSON text of a command's result, the `rows` of its `results` taken from `rows` when
/// they were held apart ([`Answer`]).
pub(crate) fn text_of(value: &Value, rows: &[Vec<u8>]) -> Result<String, String> {
    let write = |out: &mut Vec<u8>, v: &Value| serde_json::to_writer(out, v).map_err(|e| e.to_string());
    let object = |out: &mut Vec<u8>, o: &Map<String, Value>, f: &dyn Fn(&mut Vec<u8>, &str, &Value) -> _| {
        out.push(b'{');
        for (i, (k, v)) in o.iter().enumerate() {
            if i > 0 {
                out.push(b',');
            }
            push_text(out, k);
            out.push(b':');
            f(out, k, v)?;
        }
        out.push(b'}');
        Ok::<(), String>(())
    };
    let mut out = Vec::with_capacity(rows.iter().map(Vec::len).sum::<usize>().saturating_add(512));
    match value {
        Value::Object(top) if !rows.is_empty() => object(&mut out, top, &|out, k, v| match v {
            Value::Array(results) if k == "results" => {
                out.push(b'[');
                for (i, r) in results.iter().enumerate() {
                    if i > 0 {
                        out.push(b',');
                    }
                    let (Value::Object(r), Some(rows)) = (r, rows.get(i)) else {
                        write(out, r)?;
                        continue;
                    };
                    object(out, r, &|out, k, v| {
                        if k == "rows" {
                            out.extend_from_slice(rows);
                            return Ok(());
                        }
                        write(out, v)
                    })?;
                }
                out.push(b']');
                Ok(())
            }
            v => write(out, v),
        })?,
        v => write(&mut out, v)?,
    }
    String::from_utf8(out).map_err(|e| e.to_string())
}

/// A JSON string.
fn push_text(out: &mut Vec<u8>, t: &str) {
    // (writing to memory does not fail)
    let _ = serde_json::to_writer(out, t);
}

/// The rows of one `EVALUATE`, each cell under its column's name.
pub(super) enum Rows<'n> {
    Objects(&'n [String], Vec<Value>),
    /// The text of what precedes each cell of a row (`{` or `,`, the name, `:`), and the text so far.
    Text(Vec<Vec<u8>>, Vec<u8>),
}

impl<'n> Rows<'n> {
    pub(super) fn new(names: &'n [String], rows: usize, text: bool) -> Rows<'n> {
        if !text {
            return Rows::Objects(names, Vec::with_capacity(rows));
        }
        let before = names.iter().enumerate().map(|(i, name)| {
            let mut t = vec![if i == 0 { b'{' } else { b',' }];
            push_text(&mut t, name);
            t.push(b':');
            t
        });
        Rows::Text(before.collect(), vec![b'['])
    }

    /// Adds a row; `types`: its columns' types, by name.
    pub(super) fn push(&mut self, row: &[V], types: &[&'static str]) {
        let cell = |j: usize| {
            let ty = types.get(j).copied().unwrap_or("unknown");
            row.get(j).map_or(Cell::Null, |v| Cell::of(v, ty))
        };
        match self {
            Rows::Objects(names, rows) => {
                let mut o = Map::with_capacity(names.len());
                for (j, name) in names.iter().enumerate() {
                    o.insert(name.clone(), cell(j).json());
                }
                rows.push(Value::Object(o));
            }
            Rows::Text(before, out) => {
                if out.len() > 1 {
                    out.push(b',');
                }
                if before.is_empty() {
                    out.push(b'{');
                }
                for (j, name) in before.iter().enumerate() {
                    out.extend_from_slice(name);
                    cell(j).write(out);
                }
                out.push(b'}');
            }
        }
    }

    /// The rows for the answer's value (none when they are text), and their text.
    pub(super) fn done(self) -> (Value, Option<Vec<u8>>) {
        match self {
            Rows::Objects(_, rows) => (Value::Array(rows), None),
            Rows::Text(_, mut out) => {
                out.push(b']');
                (Value::Array(Vec::new()), Some(out))
            }
        }
    }
}

/// A value as an answer shows it.
enum Cell<'v> {
    Null,
    Bool(bool),
    Int(i64),
    /// (one that is not finite has no JSON number: null)
    Num(f64),
    Text(Cow<'v, str>),
}

impl Cell<'_> {
    /// `ty`: the type of its column.
    fn of<'v>(v: &'v V, ty: &str) -> Cell<'v> {
        match v {
            V::Blank => Cell::Null,
            // (a zero is one value, whichever row of its group had a minus)
            V::Num(x) => Cell::number(*x + 0.0, ty == "int64"),
            V::Whole(n) => Cell::Int(*n),
            V::Cur(n) => Cell::number(currency::to_f64(*n), false),
            V::Large(n) => match currency::wide_whole(**n) {
                Some(n) => Cell::Int(n),
                None => Cell::number(currency::wide_to_f64(**n), false),
            },
            V::Date(x) => iso_date(*x).map_or(Cell::Num(*x), |t| Cell::Text(Cow::Owned(t))),
            V::Text(t) => Cell::Text(Cow::Borrowed(t)),
            V::Bool(b) => Cell::Bool(*b),
        }
    }

    fn number(x: f64, int: bool) -> Cell<'static> {
        let named = |t| Cell::Text(Cow::Borrowed(t));
        if x.is_nan() {
            named("NaN")
        } else if x.is_infinite() {
            named(if x > 0.0 { "Infinity" } else { "-Infinity" })
        } else if int && x.fract() == 0.0 && x.abs() < 9.0e15 {
            Cell::Int(x as i64)
        } else {
            Cell::Num(x)
        }
    }

    fn json(self) -> Value {
        match self {
            Cell::Null => Value::Null,
            Cell::Bool(b) => Value::Bool(b),
            Cell::Int(n) => json!(n),
            Cell::Num(x) => json!(x),
            Cell::Text(t) => Value::String(t.into_owned()),
        }
    }

    fn write(&self, out: &mut Vec<u8>) {
        // (writing to memory does not fail)
        let _ = match self {
            Cell::Null => serde_json::to_writer(out, &()),
            Cell::Bool(b) => serde_json::to_writer(out, b),
            Cell::Int(n) => serde_json::to_writer(out, n),
            Cell::Num(x) => serde_json::to_writer(out, x),
            Cell::Text(t) => serde_json::to_writer(out, t.as_ref()),
        };
    }
}

/// `YYYY-MM-DDTHH:MM:SS[.fff]` of a serial date; `None`: not one.
fn iso_date(x: f64) -> Option<String> {
    if !x.is_finite() || x.abs() > 3_000_000.0 {
        return None;
    }
    let day = x.floor();
    let ms = ((x - day) * 86_400_000.0).round() as i64;
    let (day, ms) = if ms >= 86_400_000 {
        (day as i64 + 1, 0)
    } else {
        (day as i64, ms)
    };
    let (y, m, d) = ymd(day);
    let (h, mi, s, f) = (ms / 3_600_000, ms / 60_000 % 60, ms / 1000 % 60, ms % 1000);
    let mut out = format!("{y:04}-{m:02}-{d:02}T{h:02}:{mi:02}:{s:02}");
    if f != 0 {
        out.push_str(&format!(".{f:03}"));
    }
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The text of rows is the text of their objects: every kind of value under every type, names
    /// and texts that need escapes, a row shorter than the columns, no column, no row.
    #[test]
    fn rows_as_text_are_the_bytes_of_their_objects() {
        let nasty: String = (0u8..0x20)
            .map(char::from)
            .chain("\"\\/\u{7f}é日😀\u{2028}".chars())
            .collect();
        let numbers = [
            0.0,
            -0.0,
            1.0,
            -7.0,
            0.1,
            1e300,
            5e-324,
            1e16,
            9.0e15,
            -8.9e15,
            2.5,
            f64::NAN,
            f64::INFINITY,
            f64::NEG_INFINITY,
            45_000.0,
            45_000.123_456,
            45_000.999_999_999,
            -3.25,
            4_000_000.0,
        ];
        let mut values = vec![
            V::Blank,
            V::Bool(true),
            V::Bool(false),
            V::Text(nasty.clone()),
            V::Text(String::new()),
        ];
        for x in numbers {
            values.extend([V::Num(x), V::Date(x)]);
        }
        for n in [0, 1, -1, 10_000, 12_345, i64::MAX, i64::MIN] {
            values.extend([V::Whole(n), V::Cur(n)]);
        }
        let types = ["int64", "double", "decimal", "dateTime", "string", "unknown"];
        let names: Vec<String> = [nasty.as_str(), "[x]", "T[c]", "", "é", "d"]
            .map(String::from)
            .to_vec();
        for width in 0..=names.len() {
            let names = &names[..width];
            for held in [0, 1, values.len()] {
                let (mut objects, mut text) = (Rows::new(names, held, false), Rows::new(names, held, true));
                for k in 0..held {
                    let row: Vec<V> = (0..5)
                        .map(|j| values[(k + 7 * j) % values.len()].clone())
                        .collect();
                    objects.push(&row, &types);
                    text.push(&row, &types);
                }
                let (objects, none) = objects.done();
                let (empty, text) = text.done();
                assert!(none.is_none() && empty == json!([]));
                let text = String::from_utf8(text.unwrap()).unwrap();
                assert_eq!(text, objects.to_string(), "{width} columns, {held} rows");
            }
        }
    }

    /// Rows held apart come back at their place, whatever else the answer holds.
    #[test]
    fn an_answer_is_joined_with_the_text_of_its_rows() {
        let whole = json!({
            "results": [
                {"columns": [{"name": "rows", "type": "int64"}], "rows": [{"rows": 1}, {"rows": 2}], "row_count": 2},
                {"columns": [], "rows": [], "truncated": false},
            ],
            "data_source": "DataModel",
            "detail": {"rows": [1], "results": [{"rows": 3}]},
        });
        let mut apart = whole.clone();
        let rows: Vec<Vec<u8>> = (0..2)
            .map(|i| apart["results"][i]["rows"].take().to_string().into_bytes())
            .collect();
        assert_eq!(text_of(&apart, &rows).unwrap(), whole.to_string());
        assert_eq!(text_of(&whole, &[]).unwrap(), whole.to_string());
    }
}
