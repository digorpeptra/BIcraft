//! A set of the text values a DirectQuery source holds, as runs of them in the source's order
//! (G141, BIcraft's own design): a text condition or filter that keeps too many values to list,
//! and drops too many to list them instead, is sent as a few ranges `c >= "first" and c <= "last"`
//! when the values it keeps are consecutive in the source's binary order.
//!
//! Role: filter column (direct-query)
//!
//! The source's order is its binary collation's (`RowCond::TextCmp`, the order comparisons of a
//! text filter): code points (PostgreSQL's `COLLATE "C"` on UTF-8 data, MySQL's `_bin`
//! collations, Snowflake's `utf8`, Databricks' `UTF8_BINARY`, Vertica's binary collation), UTF-16
//! code units (M's own order, and how a SQL Server `BIN2` collation may order characters past
//! U+FFFF, which it stores as surrogate pairs), the bytes of a code page (a SQL Server `varchar`
//! in Windows-1252, a PostgreSQL database in that encoding), each with or without SQL's padding of
//! the shorter text with spaces (SQL Server, MySQL's `PAD SPACE` collations) or after trimming
//! trailing spaces (Databricks' `UTF8_BINARY_RTRIM`). The runs are found in code-point order and
//! kept only when each one is a run in every one of these orders too, its first and last values
//! bounding exactly its own values: the ranges then pick the same values whichever order the
//! source uses. Values that make the orders differ (control characters, trailing spaces,
//! characters from U+E000 on, the Windows-1252 characters placed apart from their code points)
//! are where a run may fail that check, and the condition then reads the rows.

use std::cmp::Ordering;

use super::m_text;

/// One part of a set of a column's values: one value, or every value from the first to the last.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Part<'a> {
    One(&'a str),
    Range(&'a str, &'a str),
}

/// How a source may order its texts (see the module docs).
type Order = fn(&str, &str) -> Ordering;

/// The space SQL pads the shorter text with.
const SPACE: u32 = 0x20;

/// The Windows-1252 bytes 0x80–0x9F that stand for characters other than U+0080–U+009F, by byte.
const CP1252_HIGH: [(u8, char); 27] = [
    (0x80, '\u{20AC}'),
    (0x82, '\u{201A}'),
    (0x83, '\u{0192}'),
    (0x84, '\u{201E}'),
    (0x85, '\u{2026}'),
    (0x86, '\u{2020}'),
    (0x87, '\u{2021}'),
    (0x88, '\u{02C6}'),
    (0x89, '\u{2030}'),
    (0x8A, '\u{0160}'),
    (0x8B, '\u{2039}'),
    (0x8C, '\u{0152}'),
    (0x8E, '\u{017D}'),
    (0x91, '\u{2018}'),
    (0x92, '\u{2019}'),
    (0x93, '\u{201C}'),
    (0x94, '\u{201D}'),
    (0x95, '\u{2022}'),
    (0x96, '\u{2013}'),
    (0x97, '\u{2014}'),
    (0x98, '\u{02DC}'),
    (0x99, '\u{2122}'),
    (0x9A, '\u{0161}'),
    (0x9B, '\u{203A}'),
    (0x9C, '\u{0153}'),
    (0x9E, '\u{017E}'),
    (0x9F, '\u{0178}'),
];

/// `c` as a Windows-1252 byte, or past every byte (its code point plus 0x100) when the code page
/// does not hold it: such a character is never in a column of that code page.
fn cp1252(c: char) -> u32 {
    let u = u32::from(c);
    if u < 0x80 || (0xA0..=0xFF).contains(&u) {
        return u;
    }
    CP1252_HIGH
        .iter()
        .find(|(_, x)| *x == c)
        .map_or(u.saturating_add(0x100), |(b, _)| u32::from(*b))
}

/// Two sequences compared as SQL pads the shorter with spaces.
fn padded(mut a: impl Iterator<Item = u32>, mut b: impl Iterator<Item = u32>) -> Ordering {
    loop {
        match (a.next(), b.next()) {
            (None, None) => return Ordering::Equal,
            (x, y) => match x.unwrap_or(SPACE).cmp(&y.unwrap_or(SPACE)) {
                Ordering::Equal => {}
                o => return o,
            },
        }
    }
}

fn code_points(a: &str, b: &str) -> Ordering {
    a.cmp(b)
}

fn code_units(a: &str, b: &str) -> Ordering {
    a.encode_utf16().cmp(b.encode_utf16())
}

fn code_points_padded(a: &str, b: &str) -> Ordering {
    padded(a.chars().map(u32::from), b.chars().map(u32::from))
}

fn code_units_padded(a: &str, b: &str) -> Ordering {
    padded(a.encode_utf16().map(u32::from), b.encode_utf16().map(u32::from))
}

fn code_points_trimmed(a: &str, b: &str) -> Ordering {
    a.trim_end_matches(' ').cmp(b.trim_end_matches(' '))
}

fn bytes_1252(a: &str, b: &str) -> Ordering {
    a.chars().map(cp1252).cmp(b.chars().map(cp1252))
}

fn bytes_1252_padded(a: &str, b: &str) -> Ordering {
    padded(a.chars().map(cp1252), b.chars().map(cp1252))
}

/// The orders `values` may be sorted differently in (the module docs): code points always, the
/// others only when some value holds what makes them differ from it.
fn orders(values: &[String]) -> Vec<Order> {
    let mut out: Vec<Order> = vec![code_points];
    let any = |f: &dyn Fn(char) -> bool| values.iter().any(|v| v.chars().any(f));
    let units = any(&|c| u32::from(c) >= 0xE000);
    let pads = any(&|c| u32::from(c) < SPACE) || values.iter().any(|v| v.ends_with(' '));
    if units {
        out.push(code_units);
    }
    if pads {
        out.extend([code_points_padded as Order, code_points_trimmed]);
        if units {
            out.push(code_units_padded);
        }
    }
    if any(&|c| (0x80..0xA0).contains(&u32::from(c)) || CP1252_HIGH.iter().any(|(_, x)| *x == c)) {
        out.push(bytes_1252);
        if pads {
            out.push(bytes_1252_padded);
        }
    }
    out
}

/// The value at `i` of `values` (empty past the end, which the callers never reach).
fn at(values: &[String], i: usize) -> &str {
    values.get(i).map_or("", String::as_str)
}

/// The values `kept` marks among `values` (the distinct values the source holds, `kept` one flag
/// per value) as at most `max` runs, each the values between its first and last in every order
/// the source may use (the module docs); `None` when they make more runs, or a run is not one in
/// some order.
pub(super) fn runs<'a>(values: &'a [String], kept: &[bool], max: usize) -> Option<Vec<Part<'a>>> {
    if kept.len() != values.len() {
        return None;
    }
    let mut sorted: Vec<usize> = (0..values.len()).collect();
    sorted.sort_by(|a, b| at(values, *a).cmp(at(values, *b)));
    // the runs as ranges of positions in `sorted`
    let mut spans: Vec<(usize, usize)> = Vec::new();
    let mut open: Option<usize> = None;
    for (p, i) in sorted.iter().enumerate() {
        match (kept.get(*i).copied().unwrap_or(false), open) {
            (true, None) => open = Some(p),
            (false, Some(s)) => {
                spans.push((s, p.checked_sub(1)?));
                open = None;
            }
            _ => {}
        }
        if spans.len() > max {
            return None;
        }
    }
    if let Some(s) = open {
        spans.push((s, sorted.len().checked_sub(1)?));
    }
    if spans.is_empty() || spans.len() > max {
        return None;
    }
    for order in orders(values) {
        exact_in(values, &sorted, &spans, order)?;
    }
    spans
        .iter()
        .map(|(s, e)| {
            let lo = at(values, *sorted.get(*s)?);
            let hi = at(values, *sorted.get(*e)?);
            Some(if s == e {
                Part::One(lo)
            } else {
                Part::Range(lo, hi)
            })
        })
        .collect()
}

/// `Some` when each span of `sorted` (positions of `values` in code-point order) is, in `order`
/// too, exactly the values from its first to its last.
fn exact_in(values: &[String], sorted: &[usize], spans: &[(usize, usize)], order: Order) -> Option<()> {
    let n = values.len();
    let mut by: Vec<usize> = (0..n).collect();
    by.sort_by(|a, b| order(at(values, *a), at(values, *b)));
    // each value's rank in `order` (equal values share one), and the positions of each rank
    let mut rank = vec![0usize; n];
    let mut first: Vec<usize> = Vec::new();
    let mut last: Vec<usize> = Vec::new();
    for (p, i) in by.iter().enumerate() {
        let new = match p.checked_sub(1).and_then(|q| by.get(q)) {
            Some(prev) => order(at(values, *prev), at(values, *i)) != Ordering::Equal,
            None => true,
        };
        if new {
            first.push(p);
            last.push(p);
        } else if let Some(l) = last.last_mut() {
            *l = p;
        }
        *rank.get_mut(*i)? = first.len().checked_sub(1)?;
    }
    for (s, e) in spans {
        let lo = *rank.get(*sorted.get(*s)?)?;
        let hi = *rank.get(*sorted.get(*e)?)?;
        if lo > hi {
            return None;
        }
        for p in *s..=*e {
            let r = *rank.get(*sorted.get(p)?)?;
            if r < lo || r > hi {
                return None;
            }
        }
        // as many values between the bounds as in the run: no other value falls among them
        let between = last.get(hi)?.checked_sub(*first.get(lo)?)?.checked_add(1)?;
        if between != e.checked_sub(*s)?.checked_add(1)? {
            return None;
        }
    }
    Some(())
}

/// The M condition of the values `parts` on the field `f` (`[#"c"]`): each range `(f >= "first"
/// and f <= "last")`, the single values one `f = "v"` or a `List.Contains` of them, joined by
/// `or`; with its nodes as a row condition (`bicraft_data::connect::RowCond`). Never null for a
/// value that is not; the caller rules out a null `f`.
pub(super) fn m_of(f: &str, parts: &[Part<'_>]) -> (String, usize) {
    let mut out: Vec<String> = Vec::new();
    let mut singles: Vec<String> = Vec::new();
    let mut nodes = 0usize;
    for p in parts {
        match p {
            Part::One(v) => singles.push(m_text(v)),
            Part::Range(lo, hi) => {
                out.push(format!("({f} >= {} and {f} <= {})", m_text(lo), m_text(hi)));
                nodes = nodes.saturating_add(5);
            }
        }
    }
    match singles.as_slice() {
        [] => {}
        [one] => {
            out.push(format!("{f} = {one}"));
            nodes = nodes.saturating_add(2);
        }
        many => {
            out.push(format!("List.Contains({{{}}}, {f})", many.join(", ")));
            nodes = nodes.saturating_add(2).saturating_add(many.len());
        }
    }
    if out.len() > 1 {
        nodes = nodes.saturating_add(1);
    }
    (format!("({})", out.join(" or ")), nodes)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn texts(v: &[&str]) -> Vec<String> {
        v.iter().map(|t| (*t).to_string()).collect()
    }

    #[test]
    fn consecutive_values_make_one_range_and_scattered_ones_too_many() {
        let values = texts(&["b", "a", "d", "c", "e"]);
        let kept = [true, true, false, true, false];
        assert_eq!(runs(&values, &kept, 4), Some(vec![Part::Range("a", "c")]));
        let kept = [false, true, true, true, true];
        assert_eq!(
            runs(&values, &kept, 4),
            Some(vec![Part::One("a"), Part::Range("c", "e")])
        );
        assert_eq!(runs(&values, &kept, 1), None);
    }

    /// Runs that another order the source may use would cut are refused: a character past U+FFFF
    /// sorts after U+E000–U+FFFF by code point but before them by UTF-16 code unit; a tab sorts
    /// after the end of a text by code point but before it padded with spaces; `€` is U+20AC but
    /// byte 0x80 in Windows-1252.
    #[test]
    fn runs_cut_by_another_order_are_refused() {
        let values = texts(&["a", "a\u{E000}", "a\u{10000}"]);
        assert_eq!(runs(&values, &[true, true, false], 4), None);
        let values = texts(&["x", "x\t", "y"]);
        assert_eq!(runs(&values, &[true, true, false], 4), None);
        let values = texts(&["a\u{20AC}", "a\u{00E9}", "b"]);
        assert_eq!(runs(&values, &[true, false, true], 4), None);
        // single values stand apart in every order
        let values = texts(&["a", "a\u{E000}", "a\u{10000}", "b"]);
        assert_eq!(
            runs(&values, &[true, false, false, true], 4),
            Some(vec![Part::One("a"), Part::One("b")])
        );
    }
}
