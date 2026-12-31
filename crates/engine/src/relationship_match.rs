//! What `model.validate` says of a relationship whose keys mostly find no match (customers' keys related to
//! products'): it opens, it draws, and most rows go to the blank member. The rows of the many side with a key are
//! counted against the keys of the other side; the ends of a one-to-one or a many-to-many relationship are counted
//! both ways and the better one is told, for one table may hold a part of the other's keys.
//!
//! Nothing is said where the session holds no rows, where they are at their source (DirectQuery), or to a caller a
//! server gave model roles, since the counts are those of every row.
//!
//! Role: check relationship

use std::collections::HashSet;

use bicraft_model::Relationship;
use bicraft_vertipaq::CellValue;
use bicraft_vertipaq::system::TextStorage;
use serde_json::{Value, json};

use crate::Session;
use crate::edit::dax_column;
use crate::preview::Key;

/// Rows read per column; a longer one is not checked.
const MAX_ROWS: usize = 5_000_000;
/// Most relationships told.
const MAX_LISTED: usize = 50;

/// The rows with a key, those whose key the other end lacks, and those whose key it would hold without the time of
/// day.
#[derive(Debug, Default, Clone, Copy)]
struct Counts {
    rows: usize,
    alone: usize,
    timed: usize,
}

/// One end: its values and how many rows hold each, blanks left out.
type End = Vec<(CellValue, usize)>;

fn keys_of(end: &End, text: &TextStorage) -> HashSet<Key> {
    end.iter().filter_map(|(v, _)| Key::related(v, text)).collect()
}

fn count(from: &End, to: &HashSet<Key>, text: &TextStorage) -> Counts {
    let mut c = Counts::default();
    let found = |v: &CellValue| Key::related(v, text).is_none_or(|k| to.contains(&k));
    for (v, n) in from {
        c.rows = c.rows.saturating_add(*n);
        if found(v) {
            continue;
        }
        c.alone = c.alone.saturating_add(*n);
        if let CellValue::DateTime(d) = v
            && d.floor() != *d
            && found(&CellValue::DateTime(d.floor()))
        {
            c.timed = c.timed.saturating_add(*n);
        }
    }
    c
}

/// Whether most of `c`'s rows find no match.
fn mostly_alone(c: &Counts) -> bool {
    c.alone.saturating_mul(2) > c.rows
}

fn warning(r: &Relationship, from: &str, to: &str, c: &Counts) -> Value {
    let next = if c.timed.saturating_mul(2) > c.alone {
        format!(
            "{from} holds a time of day, which no day of {to} has: keep the day alone in its query \
             (query.apply_step {{step: {{kind: \"change_type\", columns: [{{column, type: \"date\"}}]}}}}), then \
             refresh"
        )
    } else {
        format!(
            "relate the column that holds the same keys: relationship.set {{name: \"{}\", new_from, new_to}}, or \
             relationship.remove then relationship.autodetect, which proposes columns whose values match; \
             column.values shows what each holds",
            r.name
        )
    };
    json!({
        "kind": "unmatched_keys",
        "relationship": r.name,
        "from": from,
        "to": to,
        "rows": c.rows,
        "unmatched_rows": c.alone,
        "message": format!(
            "{} of the {} rows of {from} with a key find none in {to}: they show under a blank, not under the values \
             of its table",
            c.alone, c.rows
        ),
        "next": next,
    })
}

/// The relationships of the open model whose keys mostly find no match.
pub(crate) fn unmatched(s: &Session) -> Vec<Value> {
    let Some(m) = s.model.as_ref() else {
        return Vec::new();
    };
    if crate::call_scope::served_now().is_some() {
        return Vec::new();
    }
    let text = crate::datasrc::relationship_keys(m);
    let end = |t: &str, c: &str| -> Option<End> {
        if crate::preview::read_from_source(s, t) {
            return None;
        }
        // a column that cannot be read is said by the commands that need it
        crate::preview::value_counts(s, t, c, MAX_ROWS).ok().flatten()
    };
    let one =
        |c: &Option<String>, unsaid: bool| c.as_deref().map_or(unsaid, |c| c.eq_ignore_ascii_case("one"));
    let mut out = Vec::new();
    for r in &m.relationships {
        if out.len() >= MAX_LISTED {
            break;
        }
        let (Some(a), Some(b)) = (end(&r.from_table, &r.from_column), end(&r.to_table, &r.to_column)) else {
            continue;
        };
        if a.is_empty() || b.is_empty() {
            continue;
        }
        let (from, to) = (
            dax_column(&r.from_table, &r.from_column),
            dax_column(&r.to_table, &r.to_column),
        );
        let onward = || (count(&a, &keys_of(&b, &text), &text), &from, &to);
        let back = || (count(&b, &keys_of(&a, &text), &text), &to, &from);
        // without cardinalities the from side is the many side
        let (c, from, to) = match (one(&r.from_cardinality, false), one(&r.to_cardinality, true)) {
            (false, true) => onward(),
            (true, false) => back(),
            _ => {
                let (x, y) = (onward(), back());
                // the better matched end: a part of the other's keys is no fault
                if mostly_alone(&x.0) { y } else { x }
            }
        };
        if mostly_alone(&c) {
            out.push(warning(r, from, to, &c));
        }
    }
    out
}
