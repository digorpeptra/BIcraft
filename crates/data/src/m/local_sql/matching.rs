//! The rows of a join that can go together, found by the values an equality asks to be equal rather than pair by
//! pair (docs/formats/local-sql.md, *Evaluation and limits*): the right side is indexed by them once, and the whole
//! condition is then asked of the pairs the index gives.
//!
//! Role: merge sql query

use std::collections::HashMap;

use super::super::ast::BinOp;
use super::super::val::{Key, Val, compare_class, equal_by_key};
use super::{B, Coerce, Cx};
use crate::m::value::Res;

/// Two expressions a condition asks to be equal: one of the rows on the left, one of those on the right.
struct Pair<'b> {
    left: &'b B,
    right: &'b B,
    /// As the comparison is made: the left's affinity first.
    how: Coerce,
}

/// The rows of a join's right side by the values that must equal the left's.
pub(super) struct Matches<'b> {
    pairs: Vec<Pair<'b>>,
    rows: HashMap<Vec<Key>, Vec<usize>>,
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
        right: &[Vec<Val>],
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
            pairs,
            rows: HashMap::new(),
        };
        let mut row = vec![Val::Null; before.saturating_add(width)];
        for (i, r) in right.iter().enumerate() {
            cx.tick(1)?;
            for (to, v) in row.iter_mut().skip(before).zip(r) {
                to.clone_from(v);
            }
            match out.key(cx, &row, false) {
                Ok(Some(k)) => out.rows.entry(k).or_default().push(i),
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

    /// The values of a row in the pairs, as their comparison takes them; `None` when one is null.
    fn key(&mut self, cx: &Cx<'_>, row: &[Val], left: bool) -> Res<Option<Vec<Key>>> {
        let mut key = Vec::with_capacity(self.pairs.len());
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
            key.push(cx.key(&v)?);
        }
        Ok(Some(key))
    }

    fn comparable(&self, cx: &Cx<'_>) -> bool {
        self.classes.iter().all(|c| equal_by_key(*c, cx.d))
    }

    /// The rows on the right a row on the left may go with, in their order; `None` when its values are of kinds the
    /// index does not answer for.
    pub(super) fn with(&mut self, cx: &Cx<'_>, left: &[Val]) -> Option<&[usize]> {
        let key = self.key(cx, left, true).ok()?;
        if !self.comparable(cx) {
            return None;
        }
        Some(key.and_then(|k| self.rows.get(&k)).map_or(&[], Vec::as_slice))
    }
}
