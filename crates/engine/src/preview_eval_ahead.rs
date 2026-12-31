//! The members ahead of each cell (`docs/dev/storage-engine.md`, "Members ahead of the cell's"; G805): a rank and the
//! sum of the best written by hand, `VAR me = [Sales] RETURN COUNTROWS(FILTER(ALL(Product[Name]), [Sales] > me)) + 1`,
//! `SUMX(FILTER(ALL(Product[Name]), [Sales] >= me), [Sales])`.
//! Role: rank measure cell (fast-path)
//!
//! [`super::over`] would compare every member with the value of every cell. The members and their values are the
//! same in the cells: they are computed once for each different context they can see, sorted by the value
//! compared, and the cells, sorted by theirs, are gone through beside them. A count is a place in that order; a
//! sum goes on from one cell to the next, exact and rounded once, so that it does not depend on the order.

use std::rc::Rc;

use bicraft_dax::ast::Expr;

use super::super::super::{Fail, currency, num, whole};
use super::{At, Cells, Done, Engine, Halt, Node, V, arg, need};

/// The largest number compared as a double: past it two whole numbers may share theirs.
const MAX_NUMBER: f64 = 9_007_199_254_740_992.0;

/// Conditions joined by `&&` looked at, at most.
const MAX_CONDITIONS: usize = 16;

/// The members of one context in the order of the value compared, each with the value to add.
struct Sorted {
    rows: Vec<(f64, V)>,
}

/// The sum of the members met so far, as `SUMX` adds them.
struct Running {
    /// Present values, and whether they are all Currency.
    met: usize,
    all_currency: bool,
    currency: i128,
    real: bicraft_scan::RealSum,
}

impl Running {
    fn new() -> Running {
        Running {
            met: 0,
            all_currency: true,
            currency: 0,
            real: bicraft_scan::RealSum::NEW,
        }
    }

    fn add(&mut self, v: &V) -> Result<(), Fail> {
        if v.is_blank() {
            return Ok(());
        }
        self.met = self.met.saturating_add(1);
        match v {
            V::Cur(n) => self.currency = self.currency.saturating_add(i128::from(*n)),
            V::Large(n) => self.currency = self.currency.saturating_add(**n),
            _ => self.all_currency = false,
        }
        if let Some(x) = num(v)? {
            self.real.add(x);
        }
        Ok(())
    }

    fn value(&self) -> Done<V> {
        match (self.met, self.all_currency) {
            (0, _) => Ok(V::Blank),
            (_, true) => V::amount_of(Some(self.currency)).map_err(|_| Halt::Leave),
            _ => Ok(V::Num(self.real.value())),
        }
    }
}

/// A number, a date or a blank (0) as `<` and `>` compare it.
fn compared(v: &V) -> Done<f64> {
    match v {
        V::Blank => Ok(0.0),
        // (an amount that a double does not tell from the next one)
        V::Cur(n) if !currency::is_small(*n) => Err(Halt::Leave),
        V::Num(_) | V::Whole(_) | V::Date(_) | V::Cur(_) => match num(v)? {
            Some(x) if x.is_finite() && x.abs() < MAX_NUMBER => Ok(x),
            _ => Err(Halt::Leave),
        },
        _ => Err(Halt::Leave),
    }
}

/// The conditions `e` joins by `&&`.
fn joined<'e>(e: &'e Expr, out: &mut Vec<&'e Expr>) -> Option<()> {
    match e {
        Expr::Binary { op, lhs, rhs, .. } if op == "&&" => {
            joined(lhs, out)?;
            joined(rhs, out)
        }
        _ => {
            out.push(e);
            (out.len() <= MAX_CONDITIONS).then_some(())
        }
    }
}

/// A comparison of a value of the member with a variable of the cell: the value, whether the members kept are
/// above, whether those equal are too, and the variable.
fn against<'e>(e: &'e Expr, at: &At) -> Option<(&'e Expr, bool, bool, &'e Expr)> {
    let Expr::Binary { op, lhs, rhs, .. } = e else {
        return None;
    };
    let (above, equal) = match op.as_str() {
        ">" => (true, false),
        ">=" => (true, true),
        "<" => (false, false),
        "<=" => (false, true),
        _ => return None,
    };
    let slot = |x: &Expr| matches!(x, Expr::Name { name, .. } if at.names.slot(name).is_some());
    match (slot(lhs), slot(rhs)) {
        (false, true) if !at.names.in_expr(lhs) => Some((lhs, above, equal, rhs)),
        (true, false) if !at.names.in_expr(rhs) => Some((rhs, !above, equal, lhs)),
        _ => None,
    }
}

impl Engine<'_, '_> {
    /// `COUNTROWS` or `SUMX` (`f`) of `FILTER(ALL(…), value > variable)` in every cell; [`Halt::Leave`]:
    /// something else.
    pub(super) fn ahead_node(
        &mut self,
        f: &str,
        args: &[Option<Expr>],
        at: &At,
        cells: &mut Cells<'_>,
    ) -> Done<Node> {
        let body = match f {
            "COUNTROWS" => None,
            "SUMX" => Some(need(args, 1, f)?),
            _ => return Err(Halt::Leave),
        };
        let Some(Expr::Call {
            name,
            args: of,
            name_span,
            span,
        }) = arg(args, 0)
        else {
            return Err(Halt::Leave);
        };
        let [Some(members), Some(cond)] = of.as_slice() else {
            return Err(Halt::Leave);
        };
        // (a list that is the same in every cell, or in many)
        let same = matches!(members, Expr::Call { name, .. }
            if name.eq_ignore_ascii_case("ALL") || name.eq_ignore_ascii_case("ALLSELECTED"));
        if !name.eq_ignore_ascii_case("FILTER") || !same || at.row.is_some() {
            return Err(Halt::Leave);
        }
        let mut conds = Vec::new();
        joined(cond, &mut conds).ok_or(Halt::Leave)?;
        let (told, left): (Vec<&Expr>, Vec<&Expr>) = conds.into_iter().partition(|c| at.names.in_expr(c));
        let [told] = told.as_slice() else {
            return Err(Halt::Leave);
        };
        let (value, above, equal, bound) = against(told, at).ok_or(Halt::Leave)?;
        if body.is_some_and(|b| at.names.in_expr(b)) {
            return Err(Halt::Leave);
        }
        // the members the other conditions keep
        let mut src = members.clone();
        for c in left {
            src = Expr::Call {
                name: name.clone(),
                name_span: *name_span,
                args: vec![Some(src), Some(c.clone())],
                span: *span,
            };
        }
        let mut bodies = vec![value];
        bodies.extend(body);
        let mut fold = |eng: &mut Self, vals: Vec<V>, len: usize| -> Done<Rc<Sorted>> {
            eng.tick(vals.len())?;
            let mut vals = vals.into_iter();
            let mut rows = Vec::with_capacity(len);
            for v in vals.by_ref().take(len) {
                rows.push((compared(&v)?, V::Blank));
            }
            let mut size = 0.0f64;
            for (row, v) in rows.iter_mut().zip(vals) {
                size += match &v {
                    V::Num(x) => x.abs(),
                    V::Whole(n) => (*n as f64).abs(),
                    V::Cur(_) | V::Date(_) | V::Blank => 0.0,
                    _ => return Err(Halt::Leave),
                };
                row.1 = v;
            }
            // (whole numbers past what a double adds are added otherwise)
            if whole::is_past(size) {
                return Err(Halt::Leave);
            }
            rows.sort_by(|a, b| match above {
                true => b.0.total_cmp(&a.0),
                false => a.0.total_cmp(&b.0),
            });
            Ok(Rc::new(Sorted { rows }))
        };
        let lists = self.over_steps(&src, &bodies, at, cells, &mut fold)?;

        // the cells of each list, by the value they compare with
        let n = cells.combos.len();
        let bounds = self.told_values(bound, at, cells)?;
        let mut asked: Vec<(usize, f64, usize)> = Vec::with_capacity(n);
        for (i, x) in bounds.iter().enumerate() {
            asked.push((lists.keys.at(i), compared(x)?, i));
        }
        asked.sort_by(|a, b| {
            let by = match above {
                true => b.1.total_cmp(&a.1),
                false => a.1.total_cmp(&b.1),
            };
            a.0.cmp(&b.0).then(by)
        });
        let keeps = |m: f64, x: f64| m == x && equal || if above { m > x } else { m < x };
        let mut out = vec![V::Blank; n];
        for of in asked.chunk_by(|a, b| a.0 == b.0) {
            let list = of
                .first()
                .and_then(|(k, ..)| lists.of.get(*k))
                .ok_or(Halt::Leave)?;
            self.tick(of.len().saturating_add(list.rows.len()))?;
            let mut rows = list.rows.iter().peekable();
            let (mut count, mut sum) = (0usize, Running::new());
            for (_, x, i) in of {
                while let Some((_, v)) = rows.next_if(|(m, _)| keeps(*m, *x)) {
                    count = count.saturating_add(1);
                    sum.add(v)?;
                }
                *out.get_mut(*i).ok_or(Halt::Leave)? = match (body, count) {
                    (None, 0) => V::Blank,
                    (None, _) => V::Num(count as f64),
                    (Some(_), _) => sum.value()?,
                };
            }
        }
        hit();
        Ok(Node::Values(out, None))
    }
}

#[cfg(test)]
thread_local! {
    /// The measures computed so on this thread, for the tests.
    static HITS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

#[cfg(test)]
pub(in crate::preview::general) fn ahead_hits() -> usize {
    HITS.with(std::cell::Cell::get)
}

fn hit() {
    #[cfg(test)]
    HITS.with(|h| h.set(h.get().saturating_add(1)));
}
