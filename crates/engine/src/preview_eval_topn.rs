//! `TOPN` selection helpers of the preview evaluator ([`super`]).
//!
//! DAX semantics kept (the reference is the generic selection of `top_n_table`):
//! - the order is DAX's sort order per key (blank first, then numbers and dates, text, booleans),
//!   each key ascending or descending;
//! - every row that ties with the `n`-th on all keys is kept, so the result can have more than
//!   `n` rows;
//! - the kept rows come in that order, ties by position.
//!
//! The first key is read once into a typed array when its values allow it (numbers and dates,
//! Currency, booleans, with blanks): its `n`-th value bounds the rows that can be kept (a row
//! after it on the first key is after the `n`-th row on every key), so only those few candidates
//! are compared on every key.

use std::cell::OnceCell;
use std::cmp::Ordering;
use std::rc::Rc;

use bicraft_dax::ast::Expr;
use bicraft_scan::pool;

use super::super::{currency, whole};
use super::{ColId, Engine, Env, FCtx, MeasureDef, TCol, Tab, V, arg, num};

/// One order key of every row, read once.
pub(super) enum TopKey {
    /// (sort rank, exact value): Currency units, or booleans.
    Int(Vec<(u8, i64)>),
    /// (sort rank, value): numbers and dates (and Currency mixed with them, where a double tells
    /// every amount from its neighbours).
    Float(Vec<(u8, f64)>),
}

impl TopKey {
    /// The key of rows `0..len`, `None` when a value is text, NaN, or booleans mix with numbers.
    /// Long keys are read by shares on several threads.
    pub(super) fn read<'v>(len: usize, at: impl Fn(usize) -> &'v V + Sync) -> Option<TopKey> {
        let shares = par_shares(len);
        let chunk = len.div_ceil(shares).max(1);
        let rows = |i: usize| {
            let lo = i.saturating_mul(chunk).min(len);
            lo..lo.saturating_add(chunk).min(len)
        };
        // (Currency, numbers, booleans) of each share, `None` for text or NaN
        let kinds = on_shares(shares, &|s| {
            let (mut cur, mut numeric, mut boolean) = (false, false, false);
            // (some whole number a double may not hold, some value that is not whole)
            let (mut big, mut other) = (false, false);
            // (some amount that shares its double)
            let mut near = false;
            for i in rows(s) {
                match at(i) {
                    V::Blank => {}
                    V::Cur(n) => {
                        cur = true;
                        near |= !currency::is_small(*n);
                    }
                    V::Whole(_) => big = true,
                    V::Num(x) | V::Date(x) => {
                        if x.is_nan() {
                            return None;
                        }
                        other |= whole::of_f64(*x).is_none();
                        numeric = true;
                    }
                    V::Bool(_) => boolean = true,
                    V::Text(_) | V::Large(_) => return None,
                }
            }
            Some((cur, numeric, boolean, big, other, near))
        });
        let (mut cur, mut numeric, mut boolean) = (false, false, false);
        let (mut big, mut other, mut near) = (false, false, false);
        for k in kinds {
            let (c, n, b, w, o, e) = k?;
            (cur, numeric, boolean) = (cur || c, numeric || n, boolean || b);
            (big, other, near) = (big || w, other || o, near || e);
        }
        // (amounts beside other numbers are compared as doubles, which must tell them apart)
        if near && numeric {
            return None;
        }
        if boolean && (cur || numeric || big) || big && (cur || other) {
            return None;
        }
        // whole numbers alone are compared as such
        let numeric = numeric && !big;
        if numeric {
            let parts = on_shares(shares, &|s| {
                rows(s)
                    .map(|i| match at(i) {
                        V::Blank => Some((0, 0.0)),
                        x => Some((1, num(x).ok().flatten()?)),
                    })
                    .collect::<Option<Vec<_>>>()
            });
            let mut v = Vec::with_capacity(len);
            for p in parts {
                v.extend(p?);
            }
            return Some(TopKey::Float(v));
        }
        let parts = on_shares(shares, &|s| {
            rows(s)
                .map(|i| match at(i) {
                    V::Cur(n) | V::Whole(n) => (1, *n),
                    V::Num(x) | V::Date(x) => (1, whole::of_f64(*x).unwrap_or(0)),
                    V::Bool(b) => (3, i64::from(*b)),
                    _ => (0, 0),
                })
                .collect::<Vec<_>>()
        });
        let mut v = Vec::with_capacity(len);
        for p in parts {
            v.extend(p);
        }
        Some(TopKey::Int(v))
    }

    fn len(&self) -> usize {
        match self {
            TopKey::Int(v) => v.len(),
            TopKey::Float(v) => v.len(),
        }
    }

    /// Rows `a` and `b` in ascending order of this key.
    pub(super) fn cmp_rows(&self, a: usize, b: usize) -> Ordering {
        match self {
            TopKey::Int(v) => match (v.get(a), v.get(b)) {
                (Some(x), Some(y)) => x.cmp(y),
                _ => Ordering::Equal,
            },
            TopKey::Float(v) => match (v.get(a), v.get(b)) {
                (Some(x), Some(y)) => cmp_f(x, y),
                _ => Ordering::Equal,
            },
        }
    }

    /// The rows not after the `take`-th on this key (in its direction): a superset of `TOPN`'s
    /// rows, in position order. Every row when `take` is 0 or reaches the row count.
    pub(super) fn candidates(&self, take: usize, desc: bool) -> Vec<usize> {
        match self {
            TopKey::Int(v) => bound(v, take, desc, |x, y| x.cmp(y)),
            TopKey::Float(v) => bound(v, take, desc, cmp_f),
        }
        .unwrap_or_else(|| (0..self.len()).collect())
    }
}

fn cmp_f(x: &(u8, f64), y: &(u8, f64)) -> Ordering {
    x.0.cmp(&y.0)
        .then(x.1.partial_cmp(&y.1).unwrap_or(Ordering::Equal))
}

/// The fewest rows of a key a thread takes when it is read or bounded on several.
const PAR_ROWS: usize = 1 << 14;

/// The shares a key of `len` rows is read in: one per thread, of at least [`PAR_ROWS`] rows.
fn par_shares(len: usize) -> usize {
    bicraft_scan::configured_threads().min(len / PAR_ROWS).max(1)
}

/// The positions of `v` not after its `take`-th value in ascending (or descending) order.
fn bound<T: Copy + Send + Sync>(
    v: &[T],
    take: usize,
    desc: bool,
    cmp: impl Fn(&T, &T) -> Ordering + Sync,
) -> Option<Vec<usize>> {
    bound_with(v, take, desc, &cmp, par_shares(v.len()))
}

/// [`bound`] on `threads` threads: each keeps the `take` best values of its share in a buffer of
/// at most `2 * take` whose worst kept value rejects the others with one comparison (a top-k with
/// a threshold), the `take`-th of what they kept is the bound, then each share lists its
/// positions not after it, in position order.
pub(super) fn bound_with<T: Copy + Send + Sync>(
    v: &[T],
    take: usize,
    desc: bool,
    cmp: &(impl Fn(&T, &T) -> Ordering + Sync),
    threads: usize,
) -> Option<Vec<usize>> {
    let at = take.checked_sub(1)?;
    if at >= v.len().saturating_sub(1) {
        return None;
    }
    let ord = |x: &T, y: &T| if desc { cmp(y, x) } else { cmp(x, y) };
    let best = |part: &[T]| -> Vec<T> {
        let cap = take.saturating_mul(2).min(part.len()).max(1);
        let mut buf: Vec<T> = Vec::with_capacity(cap);
        let mut worst: Option<T> = None;
        for x in part {
            if worst.as_ref().is_some_and(|w| ord(x, w) != Ordering::Less) {
                continue;
            }
            buf.push(*x);
            if buf.len() >= cap && buf.len() > take {
                buf.select_nth_unstable_by(at, ord);
                buf.truncate(take);
                worst = buf.get(at).copied();
            }
        }
        if buf.len() > take {
            buf.select_nth_unstable_by(at, ord);
            buf.truncate(take);
        }
        buf
    };
    let chunk = v.len().div_ceil(threads.max(1)).max(1);
    let parts: Vec<&[T]> = v.chunks(chunk).collect();
    let part = |i: usize| parts.get(i).copied().unwrap_or(&[]);
    let mut kept: Vec<T> = on_shares(parts.len(), &|i| best(part(i)))
        .into_iter()
        .flatten()
        .collect();
    if kept.len() <= at {
        return None;
    }
    kept.select_nth_unstable_by(at, ord);
    let thr = *kept.get(at)?;
    drop(kept);
    let out = on_shares(parts.len(), &|i| {
        let base = i.saturating_mul(chunk);
        part(i)
            .iter()
            .enumerate()
            .filter(|(_, x)| ord(x, &thr) != Ordering::Greater)
            .map(|(j, _)| base.saturating_add(j))
            .collect::<Vec<_>>()
    });
    Some(out.into_iter().flatten().collect())
}

/// `f` of every share `0..shares`, one task each on the scans' worker pool when there are
/// several (no thread started); when a task fails, every share is computed again on this thread.
fn on_shares<R: Send>(shares: usize, f: &(dyn Fn(usize) -> R + Sync)) -> Vec<R> {
    if shares < 2 {
        return (0..shares).map(f).collect();
    }
    pool::map(shares, f).unwrap_or_else(|| (0..shares).map(f).collect())
}

/// Whether a variable of the query defined as `e` is evaluated on first use: a `TOPN` over a grouping
/// builds only the rows it keeps, and a `FILTER` used as a filter can be read from codes without
/// its table.
pub(in crate::preview) fn waits(e: &Expr) -> bool {
    let Expr::Call { name, args, .. } = e else {
        return false;
    };
    let of = |f: &str| name.eq_ignore_ascii_case(f);
    of("FILTER")
        || of("SUMMARIZECOLUMNS")
        || of("SUMMARIZE")
        || (of("ADDCOLUMNS")
            && matches!(arg(args, 0), Some(Expr::Call { name, .. }) if name.eq_ignore_ascii_case("SUMMARIZE")))
        || lists(e)
}

/// Whether `e` is a list of rows of which a page may be all that is read: a `TOPN`, or the columns made of
/// other rows (`preview_eval_rowpage.rs`).
pub(super) fn lists(e: &Expr) -> bool {
    let of = ["TOPN", "SELECTCOLUMNS", "ADDCOLUMNS"];
    matches!(e, Expr::Call { name, .. } if of.iter().any(|f| name.eq_ignore_ascii_case(f)))
}

impl Engine<'_, '_> {
    /// The evaluator's state that depends on where an expression is evaluated, reset to the
    /// query's top level (where its variables are defined).
    pub(super) fn take_dynamic(&mut self) -> Dynamic {
        Dynamic {
            group_cols: std::mem::take(&mut self.group_cols),
            rolled: std::mem::take(&mut self.rolled),
            type_scope: std::mem::take(&mut self.type_scope),
            outer: std::mem::take(&mut self.outer),
            selected: std::mem::take(&mut self.selected),
            show_hidden_blank: std::mem::take(&mut self.show_hidden_blank),
        }
    }

    pub(super) fn restore_dynamic(&mut self, d: Dynamic) {
        self.group_cols = d.group_cols;
        self.rolled = d.rolled;
        self.type_scope = d.type_scope;
        self.outer = d.outer;
        self.selected = d.selected;
        self.show_hidden_blank = d.show_hidden_blank;
    }
}

/// State saved by [`Engine::take_dynamic`].
pub(super) struct Dynamic {
    group_cols: Vec<ColId>,
    rolled: Vec<(super::Cols, Vec<ColId>)>,
    type_scope: Vec<TCol>,
    outer: FCtx,
    selected: Vec<Rc<MeasureDef>>,
    show_hidden_blank: bool,
}

/// A query variable holding a table, evaluated on first use: `VAR __DS0Core =
/// SUMMARIZECOLUMNS(…)` read only by `TOPN` never builds its rows.
#[derive(Debug)]
pub(super) struct Lazy {
    pub(super) expr: Expr,
    /// The variables defined before it.
    pub(super) env: Env,
    pub(super) cell: OnceCell<Tab>,
    /// The relationships turned on or off where it is defined: its rows are a filter by these (Power BI Desktop 2.161.851.0, G942).
    pub(super) rels: Vec<super::RelOverride>,
}
