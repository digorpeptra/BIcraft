//! The rows of an import table kept though its queries read another place now: a report moved from a test
//! database to the real one keeps its rows, older than the model, until a refresh (gap G50). A note on the
//! table says which queries read them.
//!
//! Role: match partition (import-mode)

use crate::{Annotation, Table};

/// The annotation of an import table that keeps its rows though its queries read another place now
/// ([`keep_rows`]): `ORIGIN>NOW@TIME`, the prints of the queries that read its rows and of those it has,
/// and when the rows were read. Nothing is kept once the queries are others than `NOW`.
pub const ROWS_KEPT: &str = "BIcraft_RowsKept";

/// A print of the texts of the partitions of `t`, whatever the ends of their lines.
fn queries_print(t: &Table) -> String {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for p in &t.partitions {
        let text = p.expression.as_deref().unwrap_or_default().trim();
        for b in text.bytes().filter(|b| *b != b'\r').chain([0]) {
            h = (h ^ u64::from(b)).wrapping_mul(0x0100_0000_01b3);
        }
    }
    format!("{h:016x}")
}

/// The print of the queries that read the rows `t` keeps, and when they did; `None`: it says of none.
fn kept_from(t: &Table) -> Option<(&str, i64)> {
    let mark = t.annotations.iter().find(|a| a.name == ROWS_KEPT)?;
    let (from, rest) = mark.value.split_once('>')?;
    let (now, at) = rest.split_once('@')?;
    (now == queries_print(t)).then_some((from, at.parse().ok()?))
}

/// The print of the queries that read the rows stored for `t`. `read`: when they were last read, where the
/// file says it: rows another program read since [`ROWS_KEPT`] was written are those of the queries `t` has.
fn read_from(t: &Table, read: Option<i64>) -> String {
    match kept_from(t) {
        Some((from, at)) if at == 0 || read.is_none_or(|r| r <= at) => from.to_string(),
        _ => queries_print(t),
    }
}

/// `t` keeps the rows stored for `o`, read at `read`, whatever its queries are now. Nothing is noted when
/// those are the ones that read them.
pub fn keep_rows(o: &Table, t: &mut Table, read: Option<i64>) {
    let from = read_from(o, read);
    t.annotations.retain(|a| a.name != ROWS_KEPT);
    let now = queries_print(t);
    if from != now {
        // (the time of a mark that holds is not the later one of a save)
        let at = read.or_else(|| kept_from(o).map(|(_, at)| at)).unwrap_or(0);
        t.annotations.push(Annotation {
            name: ROWS_KEPT.into(),
            value: format!("{from}>{now}@{at}"),
        });
    }
}

/// Whether the rows stored for `o`, read at `read`, came from other queries than those `t` has.
pub fn reads_elsewhere(o: &Table, t: &Table, read: Option<i64>) -> bool {
    read_from(o, read) != queries_print(t)
}

/// Whether the queries of `o` and `t` are the same, or `t` keeps the rows of `o` ([`ROWS_KEPT`]).
pub fn same_queries(o: &Table, t: &Table) -> bool {
    let equal = o
        .partitions
        .iter()
        .zip(&t.partitions)
        .all(|(a, b)| a.expression == b.expression);
    if equal || (kept_from(o).is_none() && kept_from(t).is_none()) {
        return equal;
    }
    // (what `t` keeps may have been read by the queries `o` has, or both keep what the same ones read)
    let of = read_from(t, None);
    of == read_from(o, None) || of == queries_print(o)
}
