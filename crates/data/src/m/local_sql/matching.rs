//! The rows of a join that can go together, found by the values an equality asks to be equal rather than pair by
//! pair (docs/formats/local-sql.md, *Evaluation and limits*): the right side is indexed by them once, and the whole
//! condition is then asked of the pairs the index gives.
//!
//! Role: merge sql query

use super::super::ast::BinOp;
use super::super::store::{Hashes, Index, Store};
use super::super::val::{Val, compare_class, equal_by_key};
use super::{B, Coerce, Cx, reads_of, v};
use crate::m::value::Res;

/// Two expressions a condition asks to be equal: one of the rows on the left, one of those on the right.
struct Pair<'b> {
    left: &'b B,
    right: &'b B,
    /// As the comparison is made: the left's affinity first.
    how: Coerce,
}

/// The rows of a join's right side by the values that must equal the left's: by their hash, for the condition is asked of
/// each row found.
pub(super) struct Matches<'b> {
    pairs: Vec<Pair<'b>>,
    rows: Index,
    hashes: Hashes,
    /// The kinds of value met in each pair, as bits ([`compare_class`]).
    classes: Vec<u16>,
}

/// The columns an expression reads, from the first to the last; `None` for one that is not the same whatever else the
/// query holds (a subquery, an aggregate), `Some(None)` when it reads none.
fn reads(b: &B) -> Option<Option<(usize, usize)>> {
    let all = |parts: &[&B]| {
        parts.iter().try_fold(None, |acc: Option<(usize, usize)>, b| {
            Some(match (acc, reads(b)?) {
                (Some((a, z)), Some((b, y))) => Some((a.min(b), z.max(y))),
                (a, b) => a.or(b),
            })
        })
    };
    match b {
        B::Lit(_) => Some(None),
        B::Col(i) => Some(Some((*i, *i))),
        B::Neg(a) | B::Fold(a, _) | B::Scaled(a, _) | B::Cast(a, ..) => reads(a),
        B::Arith(_, a, c) | B::Concat(a, c) | B::Calendar(_, a, c) => all(&[a, c]),
        B::Func(_, args, _) => all(&args.iter().collect::<Vec<_>>()),
        _ => None,
    }
}

impl<'b> Matches<'b> {
    /// What `conditions` ask to be equal between the columns before `before` and the `width` after them, and the rows of
    /// `right` by it. `None` when nothing is, or when the values are of kinds whose comparison is not that of their
    /// keys: every pair is then asked.
    pub(super) fn of(
        cx: &Cx<'_>,
        conditions: &[&'b B],
        before: usize,
        right: &Store,
        width: usize,
    ) -> Res<Option<Self>> {
        let mut pairs = Vec::new();
        let mut waiting: Vec<&'b B> = conditions.iter().rev().copied().collect();
        while let Some(b) = waiting.pop() {
            match b {
                B::And(a, c) => waiting.extend([&**c, &**a]),
                B::Cmp(BinOp::Eq, a, c, how) => {
                    let (Some(Some(x)), Some(Some(y))) = (reads(a), reads(c)) else {
                        continue;
                    };
                    let on_left = |(_, z): (usize, usize)| z < before;
                    let on_right = |(f, z): (usize, usize)| f >= before && z < before.saturating_add(width);
                    if on_left(x) && on_right(y) {
                        pairs.push(Pair {
                            left: a,
                            right: c,
                            how: *how,
                        });
                    } else if on_right(x) && on_left(y) {
                        pairs.push(Pair {
                            left: c,
                            right: a,
                            how: Coerce(how.1, how.0, how.2),
                        });
                    }
                }
                _ => {}
            }
        }
        if pairs.is_empty() {
            return Ok(None);
        }
        let mut out = Self {
            classes: vec![0; pairs.len()],
            rows: Index::sized(right.len()),
            hashes: Hashes::default(),
            pairs,
        };
        let mut row = vec![Val::Null; before.saturating_add(width)];
        let asked = reads_of(out.pairs.iter().map(|p| p.right), row.len());
        let asked: Vec<usize> = asked.into_iter().filter_map(|c| c.checked_sub(before)).collect();
        cx.check_rows(right.len())?;
        // from the last one, so that those of a hash are found in their order
        for i in (0..right.len()).rev() {
            cx.tick(1)?;
            right.load(i, &asked, row.get_mut(before..).unwrap_or_default());
            match out.hash(cx, &row, false) {
                Ok(Some(hash)) => out.rows.add(i as u32, hash),
                // null equals nothing
                Ok(None) => {}
                // (its error is for a pair to give, if one does)
                Err(_) => return Ok(None),
            }
            if !out.comparable(cx) {
                return Ok(None);
            }
        }
        Ok(Some(out))
    }

    /// The hash of a row's values in the pairs, as their comparison takes them; `None` when one is null.
    fn hash(&mut self, cx: &Cx<'_>, row: &[Val], left: bool) -> Res<Option<u64>> {
        let mut values = Vec::with_capacity(self.pairs.len());
        for (p, class) in self.pairs.iter().zip(&mut self.classes) {
            let (b, affinity) = if left {
                (p.left, p.how.0)
            } else {
                (p.right, p.how.1)
            };
            let v = cx.eval(b, row, None)?;
            if v.is_null() {
                return Ok(None);
            }
            let v = cx.as_compared(v, affinity, p.how.2)?;
            *class |= compare_class(&v);
            values.push(v);
        }
        v(self.hashes.of(values.iter(), cx.d)).map(Some)
    }

    fn comparable(&self, cx: &Cx<'_>) -> bool {
        self.classes.iter().all(|c| equal_by_key(*c, cx.d))
    }

    /// The first row on the right that a row on the left may go with, if there is one; `None` when its values are of
    /// kinds the index does not answer for.
    pub(super) fn first(&mut self, cx: &Cx<'_>, left: &[Val]) -> Option<Option<u32>> {
        let hash = self.hash(cx, left, true).ok()?;
        if !self.comparable(cx) {
            return None;
        }
        Some(hash.and_then(|h| self.rows.first(h)))
    }

    /// The next one after `row`.
    pub(super) fn after(&self, row: u32) -> Option<u32> {
        self.rows.after(row)
    }
}
