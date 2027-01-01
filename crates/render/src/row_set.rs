//! The rows a mark of many rows stands for, as a click sends them (G547): which rows of the visual's data,
//! not each row's values, so that the action of a mark of any number of rows is short (a server takes
//! 64 KiB) and whole. The engine reads the values from the same rows, and refuses them when they are no
//! longer those the mark was drawn from.
//! Role: write row visual

use std::collections::HashSet;

use serde_json::{Value, json};

use crate::data::{arr, get};

/// Most rows a set names (the most the renderer reads of a visual's data).
pub const MAX_ROWS: usize = 100_000;
/// Most points a mark sends one by one; past them it sends a set.
pub const MAX_LISTED: usize = 200;
/// Most columns of a point.
const MAX_COLUMNS: usize = 16;

/// The rows of a visual, to write the sets of its marks.
pub(crate) struct Rows<'a> {
    all: &'a [Vec<Value>],
    ids: &'a [usize],
    /// What each row holds, worked out for the first set (the marks may share their rows).
    seals: std::cell::OnceCell<Vec<u64>>,
}

impl<'a> Rows<'a> {
    pub(crate) fn new(all: &'a [Vec<Value>], ids: &'a [usize]) -> Rows<'a> {
        Rows {
            all,
            ids,
            seals: std::cell::OnceCell::new(),
        }
    }

    /// The rows `rows` as a set: `{"c": [data columns], "of": rows of the visual, "rows": one bit a row
    /// ([`packed`]), "seal": what they hold}`.
    pub(crate) fn set(&self, rows: &[usize]) -> Value {
        let seals = self.seals.get_or_init(|| {
            let of = |r: &Vec<Value>| seal(self.ids.iter().map(|c| r.get(*c).unwrap_or(&Value::Null)));
            self.all.iter().take(MAX_ROWS).map(of).collect()
        });
        let mut bits = vec![0u8; seals.len().div_ceil(4)];
        for r in rows.iter().filter(|r| **r < seals.len()) {
            if let Some(b) = bits.get_mut(r / 4) {
                *b |= 1 << (r % 4);
            }
        }
        let text: String = bits
            .iter()
            .filter_map(|b| char::from_digit(u32::from(*b), 16))
            .collect();
        let sum = chosen(&text, seals).fold(0, |a, x| joined(a, *x));
        json!({"c": self.ids, "of": self.all.len(), "rows": packed(&text), "seal": format!("{sum:016x}")})
    }
}

/// The digits of a set with its zeros counted, `(12)` for twelve of them, where that is shorter: a set is as long as
/// the rows it names, not as the visual's, so that all the marks of a visual are about as long as its rows.
fn packed(digits: &str) -> String {
    let mut out = String::new();
    for run in digits.as_bytes().chunk_by(|a, b| a == b) {
        match run {
            [b'0', _, _, _, ..] => out.push_str(&format!("({})", run.len())),
            _ => out.extend(run.iter().map(|b| char::from(*b))),
        }
    }
    out
}

/// The digits [`packed`] wrote; `None` for a text it does not write, or for more digits than a set has.
fn unpacked(text: &str) -> Option<String> {
    const MOST: usize = MAX_ROWS.div_ceil(4);
    let mut out = String::new();
    let mut rest = text;
    while let Some((digits, after)) = rest.split_once('(') {
        let (n, next) = after.split_once(')')?;
        let n = n.parse::<usize>().ok().filter(|n| *n <= MOST)?;
        out.push_str(digits);
        out.extend(std::iter::repeat_n('0', n));
        if out.len() > MOST {
            return None;
        }
        rest = next;
    }
    out.push_str(rest);
    (out.len() <= MOST && out.bytes().all(|b| b.is_ascii_hexdigit())).then_some(out)
}

/// The points of `set` in `all`, the rows the visual has now: each row's values in the set's columns, a
/// point once.
pub fn points(set: &Value, all: &[Value]) -> Result<Vec<Value>, String> {
    let ids: Vec<usize> = arr(get(set, "c"))
        .iter()
        .take(MAX_COLUMNS)
        .filter_map(|c| c.as_u64().and_then(|c| usize::try_from(c).ok()))
        .collect();
    let (Some(text), Some(sealed)) = (get(set, "rows").as_str(), get(set, "seal").as_str()) else {
        return Err(
            "a set of rows is {c, of, rows, seal}, as a mark sends it: give `points` as a list".into(),
        );
    };
    let Some(text) = unpacked(text).filter(|_| !ids.is_empty()) else {
        return Err("the set of rows cannot be read: give `points` as a list".into());
    };
    let changed = || "the visual's rows have changed since it was drawn: click its mark again".to_string();
    if get(set, "of").as_u64() != u64::try_from(all.len()).ok() {
        return Err(changed());
    }
    let mut sum = 0;
    let mut seen = HashSet::new();
    let mut out = Vec::new();
    for row in chosen(&text, all) {
        let cell = |c: &usize| row.get(*c).cloned().unwrap_or(Value::Null);
        sum = joined(sum, seal(ids.iter().map(|c| row.get(*c).unwrap_or(&Value::Null))));
        let point = Value::Array(ids.iter().map(|c| json!({"c": c, "v": cell(c)})).collect());
        if seen.insert(point.to_string()) {
            out.push(point);
        }
    }
    if format!("{sum:016x}") != sealed {
        return Err(changed());
    }
    Ok(out)
}

/// The rows of `all` whose bit is on in `text`.
fn chosen<'a, T>(text: &'a str, all: &'a [T]) -> impl Iterator<Item = &'a T> {
    let bits = text.chars().map(|h| h.to_digit(16).unwrap_or(0));
    let on = bits.flat_map(|b| (0..4).map(move |i| b & (1 << i) != 0));
    all.iter().zip(on).filter_map(|(row, on)| on.then_some(row))
}

/// The prime of 64-bit FNV-1a.
const PRIME: u64 = 0x0100_0000_01b3;

/// A sum of the values of a row (64-bit FNV-1a): enough to see that a refresh, a sort or a filter changed
/// them.
fn seal<'v>(cells: impl Iterator<Item = &'v Value>) -> u64 {
    let mut sum: u64 = 0xcbf2_9ce4_8422_2325;
    for v in cells {
        // (a whole number past 2^53 is its digits in one place and a number in the other)
        let text = match v {
            Value::Null => "\u{1}".to_string(),
            Value::String(s) => s.clone(),
            v => v.to_string(),
        };
        for b in text.bytes().chain([0]) {
            sum = (sum ^ u64::from(b)).wrapping_mul(PRIME);
        }
    }
    sum
}

/// The sum of the rows before and of the next one: their order counts.
fn joined(sum: u64, row: u64) -> u64 {
    (sum ^ row).wrapping_mul(PRIME).rotate_left(23)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rows(n: usize) -> Vec<Vec<Value>> {
        (0..n)
            .map(|i| vec![json!(format!("Row {i}")), json!(i % 7)])
            .collect()
    }

    fn values(all: &[Vec<Value>]) -> Vec<Value> {
        all.iter().cloned().map(Value::Array).collect()
    }

    /// Every row of a scattered mark comes back, in an action a server takes.
    #[test]
    fn a_set_gives_back_every_row_and_stays_short() {
        let all = rows(30_000);
        let odd: Vec<usize> = (0..30_000).filter(|i| i % 2 == 1).collect();
        let set = Rows::new(&all, &[0]).set(&odd);
        assert!(set.to_string().len() < 16 * 1024);
        let back = points(&set, &values(&all)).unwrap();
        assert_eq!(back.len(), odd.len());
        assert_eq!(back[0], json!([{"c": 0, "v": "Row 1"}]));
        // rows that hold the same values are one point
        assert_eq!(
            points(&Rows::new(&all, &[1]).set(&odd), &values(&all))
                .unwrap()
                .len(),
            7
        );
    }

    /// The sets of all the marks of a visual are about as long as its rows, wherever each mark's rows are.
    #[test]
    fn the_sets_of_many_marks_grow_as_the_rows() {
        let long = |rows_of_each: usize, marks: usize| {
            let all = rows(rows_of_each * marks);
            let sets = Rows::new(&all, &[0]);
            (0..marks)
                .map(|m| {
                    let mine: Vec<usize> = (0..rows_of_each).map(|i| i * marks + m).collect();
                    let set = sets.set(&mine);
                    assert_eq!(points(&set, &values(&all)).unwrap().len(), rows_of_each);
                    set.to_string().len()
                })
                .sum::<usize>()
        };
        let (few, many) = (long(100, 10), long(100, 100));
        // (ten times the rows in ten times the marks: as many bits for every mark would be a hundred times as much)
        assert!(many < few * 30, "{few} then {many}");
    }

    #[test]
    fn rows_that_changed_or_a_set_that_is_none_are_refused() {
        let all = rows(40);
        let set = Rows::new(&all, &[0]).set(&[3, 39]);
        let mut other = all.clone();
        other.swap(3, 4);
        assert!(points(&set, &values(&other)).unwrap_err().contains("changed"));
        assert!(points(&set, &values(&all[..39])).unwrap_err().contains("changed"));
        // a row the mark does not stand for may change
        let mut other = all.clone();
        other[5][0] = json!("Else");
        assert_eq!(points(&set, &values(&other)).unwrap().len(), 2);
        for bad in [
            json!({}),
            json!({"c": [0], "of": 40, "rows": "zz", "seal": ""}),
            json!({"c": [], "of": 40, "rows": "1", "seal": ""}),
            json!({"c": [99], "of": 40, "rows": "f".repeat(30_000), "seal": "0"}),
            json!({"c": [0], "of": 40, "rows": "(99999999999)", "seal": "0"}),
            json!({"c": [0], "of": 40, "rows": "(20000)(20000)", "seal": "0"}),
            json!({"c": [0], "of": 40, "rows": "1(4", "seal": "0"}),
            json!({"c": [0], "of": 40, "rows": "1)4(", "seal": "0"}),
            json!({"c": "x", "of": -1, "rows": 5, "seal": null}),
        ] {
            assert!(points(&bad, &values(&all)).is_err(), "{bad}");
        }
    }
}
