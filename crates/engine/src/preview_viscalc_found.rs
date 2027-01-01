//! The rows of a level of the visual matrix by the values of some fields, for `LOOKUP` and `LOOKUPWITHTOTALS`
//! (`preview_viscalc.rs`): built once for each level and set of fields, in place of the level read for each cell.
//!
//! Role: find visual row
//!
//! A `LOOKUP` compares a cell with the value it looks for more widely than two cells are ([`super::lookup_eq`]): texts whatever
//! their case, a number with a text that writes it. So an index is made only of fields each of which holds one kind, texts or
//! numbers that a double holds, and it answers only for values of that kind: any other is looked for row by row.

use std::collections::HashMap;

use bicraft_locale::collation::TextOrder;

use super::cells::{Cell, Level, Words};
use super::{V, double, place};

/// The place of a blank among the values of a field.
const BLANK: u32 = 0;

/// The values of a field, those equal at one place, from 1 on.
enum Values {
    Texts(Vec<String>),
    Numbers(HashMap<u64, u32>),
}

/// A number a double holds as it is, as the bits by which equal ones are found.
fn bits(v: &V) -> Option<u64> {
    let x = match v {
        V::Num(_) | V::Cur(_) | V::Date(_) => double(v)?,
        _ => return None,
    };
    // (NaN equals nothing, itself included)
    (!x.is_nan()).then(|| if x == 0.0 { 0 } else { x.to_bits() })
}

impl Values {
    /// The values of `cells`, each once; `None`: of several kinds, or of one that is not told apart here.
    fn of(words: &Words, cells: &[Cell]) -> Option<Values> {
        let mut held = cells.iter().filter(|c| **c != Cell::BLANK).peekable();
        if !held.peek().is_some_and(|c| c.is_text()) {
            let mut numbers = HashMap::new();
            for c in held {
                let next = place(numbers.len()).saturating_add(1);
                numbers.entry(bits(&words.value(*c))?).or_insert(next);
            }
            return Some(Values::Numbers(numbers));
        }
        let text = |c: &Cell| match words.value(*c) {
            V::Text(t) => Some(t),
            _ => None,
        };
        let mut texts = held.map(text).collect::<Option<Vec<String>>>()?;
        let order = TextOrder::default();
        texts.sort_by(|a, b| order.compare_without_case(a, b));
        texts.dedup_by(|a, b| order.compare_without_case(a, b).is_eq());
        Some(Values::Texts(texts))
    }

    /// The place of `v`: `Some(None)` when no cell has it, `None` when it is of another kind.
    fn place(&self, v: &V) -> Option<Option<u32>> {
        match (self, v) {
            (_, V::Blank) => Some(Some(BLANK)),
            (Values::Texts(all), V::Text(t)) => {
                let found = all.binary_search_by(|x| TextOrder::default().compare_without_case(x, t));
                Some(found.ok().map(|i| place(i).saturating_add(1)))
            }
            (Values::Numbers(all), v) => Some(all.get(&bits(v)?).copied()),
            _ => None,
        }
    }
}

/// The rows of a level by the values of some fields.
pub(super) struct Found {
    values: Vec<Values>,
    rows: HashMap<Box<[u32]>, Vec<u32>>,
}

impl Found {
    /// The rows of `level` by `fields`; `None`: one holds several kinds of values.
    pub(super) fn of(words: &Words, level: &Level, fields: &[usize]) -> Option<Found> {
        let mut values = Vec::with_capacity(fields.len());
        // each cell of a field is looked for once
        let mut places: Vec<HashMap<Cell, u32>> = Vec::with_capacity(fields.len());
        for f in fields {
            let mut cells: Vec<Cell> = (0..level.len()).map(|r| level.cell(r, *f)).collect();
            cells.sort_unstable();
            cells.dedup();
            let of = Values::of(words, &cells)?;
            let at = |c: &Cell| Some((*c, of.place(&words.value(*c))??));
            places.push(cells.iter().map(at).collect::<Option<_>>()?);
            values.push(of);
        }
        let mut rows: HashMap<Box<[u32]>, Vec<u32>> = HashMap::new();
        for r in 0..level.len() {
            let at = fields
                .iter()
                .zip(&places)
                .map(|(f, p)| p.get(&level.cell(r, *f)).copied());
            rows.entry(at.collect::<Option<_>>()?).or_default().push(place(r));
        }
        Some(Found { values, rows })
    }

    /// The rows that hold the values `want`, one for each field; `None`: one of them is of another kind than the cells'.
    pub(super) fn rows(&self, want: &[(usize, V)]) -> Option<&[u32]> {
        let mut key = Vec::with_capacity(want.len());
        let mut missing = false;
        for ((_, v), of) in want.iter().zip(&self.values) {
            match of.place(v)? {
                Some(at) => key.push(at),
                None => missing = true,
            }
        }
        let found = self.rows.get(key.as_slice()).filter(|_| !missing);
        Some(found.map_or(&[][..], Vec::as_slice))
    }
}
