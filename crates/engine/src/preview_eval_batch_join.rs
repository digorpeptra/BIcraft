//! `NATURALINNERJOIN` and `NATURALLEFTOUTERJOIN` in the plan by blocks (`docs/dev/engine.md`, "Functions of whole
//! tables"): the rows of the two sides that are the same on the columns they share, once for all the cells, by the
//! numbers of
//! their values.
//!
//! Role: join dax-expression table

use super::super::plan::{Joined, Side};
use super::tables::{through_cells, with_the_rowless};
use super::*;

/// A side of a join, read.
struct Read {
    tables: Tables,
    /// The columns it is joined by, then those its rows lead to that the join gives.
    keys: Vec<Column>,
    led: Vec<Column>,
}

impl Read {
    /// Its rows for each of the `n` rows of a frame.
    fn spread(self, run: &mut Run<'_, '_, '_>, n: usize) -> Out<Read> {
        let t = self.tables;
        if t.of.is_none() && t.count == n {
            return Ok(Read { tables: t, ..self });
        }
        let (cell, picked) = run.spread(&t, n)?;
        let mut at = |cols: Vec<Column>| cols.iter().map(|c| run.at(c, &picked)).collect::<Out<Vec<_>>>();
        let (keys, led) = (at(self.keys)?, at(self.led)?);
        Ok(Read {
            tables: Tables {
                rel: run.rel_at(&t.rel, &picked)?,
                cell,
                count: n,
                of: None,
                err: None,
                order: t.order.at(&picked),
            },
            keys,
            led,
        })
    }
}

impl Run<'_, '_, '_> {
    fn side(&mut self, s: &Side, f: &Rc<Frame>) -> Out<(Read, Option<Errors>)> {
        let t = self.table(&s.table, f)?;
        let needs = self.outer(s.rows, |r, n| {
            (s.keys.iter().chain(&s.led)).for_each(|x| r.needs_x(x, &HashSet::new(), n));
        });
        let (inner, t) = self.opened_alike(t, s.rows, f, &needs)?;
        let mut failing = None;
        let mut read = |xs: &[X]| -> Out<Vec<Column>> {
            let mut out = Vec::with_capacity(xs.len());
            for x in xs {
                let (c, err) = self.scalar(x, &inner)?.split();
                failing = either(failing.take(), err);
                out.push(c);
            }
            Ok(out)
        };
        let (keys, led) = (read(&s.keys)?, read(&s.led)?);
        let err = Tables {
            err: t.with_rows(failing),
            ..t.clone()
        }
        .failing(f.n);
        let tables = Tables { err: None, ..t };
        Ok((Read { tables, keys, led }, err))
    }

    /// The natural join of two tables for each row of `f`.
    pub(super) fn natural(&mut self, j: &Joined, f: &Rc<Frame>) -> Out<Tables> {
        let ((mut a, before), (mut b, after)) = (self.side(&j.left, f)?, self.side(&j.right, f)?);
        // (a side that is the same for every row is joined once, to all the tables of the other: but where a row without a
        // match stays, it does in each)
        let shared = a.tables.count == 1 && !j.outer || b.tables.count == 1;
        if !shared {
            (a, b) = (a.spread(self, f.n)?, b.spread(self, f.n)?);
        }
        let (x, y) = (a.tables, b.tables);
        let (n, m) = (x.rel.n, y.rel.n);
        let (mut left, mut right) = (Vec::new(), Vec::new());
        for (c, d) in a.keys.iter().zip(&b.keys) {
            let (p, q) = self.matched_numbers(c, n, d, m)?;
            left.push(p);
            right.push(q);
        }
        if !shared {
            let own = |t: &Tables| {
                t.cell
                    .clone()
                    .unwrap_or_else(|| Arc::new(pool::table(t.rel.n, row_number)))
            };
            left.push(own(&x));
            right.push(own(&y));
        }
        let (p, q) = self.joined((n, left), (m, right))?;
        let pairs = (Some(Arc::new(p)), Some(Arc::new(q)));
        let (p, q) = match j.outer {
            true => with_the_rowless(n, m, &pairs.0, &pairs.1),
            false => pairs,
        };
        let mut cols = Vec::with_capacity(j.width);
        // (a place for each, so that the others keep theirs)
        let none = || Column::constant(V::Blank);
        let unread = |i: usize| j.unread.get(i) == Some(&true);
        for i in 0..self.width(&x.rel) {
            cols.push(match unread(i) {
                true => none(),
                false => {
                    let c = self.rel_column(&x.rel, i)?;
                    self.at(&c, &p)?
                }
            });
        }
        for c in &a.led {
            cols.push(match unread(cols.len()) {
                true => none(),
                false => self.at(c, &p)?,
            });
        }
        let mut more = Vec::with_capacity(j.keep.len());
        for (k, i) in j.keep.iter().enumerate() {
            more.push(match unread(cols.len().saturating_add(k)) {
                true => none(),
                false => self.rel_column(&y.rel, *i)?,
            });
        }
        #[cfg(test)]
        UNREAD.with(|n| n.set(n.get().saturating_add(j.unread.iter().filter(|u| **u).count())));
        let more = Rel {
            n: m,
            cols: more,
            model: None,
        };
        let more = match j.outer {
            true => self.rel_or_blanks(&more, &q)?,
            false => self.rel_at(&more, &q)?,
        };
        cols.extend(more.cols);
        let order = match (&x.order, &y.order, j.outer) {
            // (the rows of the first in turn, each with those of the second)
            (Order::Same, Order::Same, false) => Order::Same,
            _ => Order::Both(Arc::new(x.order.at(&p)), Arc::new(y.order.at(&q))),
        };
        // (whose the rows are: those of the side that has several tables)
        let (cell, count, of) = match shared && x.count == 1 {
            true => (through_cells(&y.cell, &q), y.count, y.of),
            false => (through_cells(&x.cell, &p), x.count, x.of),
        };
        let cell = match (count, cell) {
            (1, _) => None,
            // (each row of a side is a table of its own)
            (_, None) if shared && x.count == 1 => q.clone(),
            (_, None) => p.clone(),
            (_, cell) => cell,
        };
        let made = Tables {
            rel: Rel {
                n: p.as_ref().map_or(n, |p| p.len()),
                cols,
                model: None,
            },
            cell,
            count,
            of,
            err: None,
            order,
        };
        Ok(made.after(either(before, after), f.n))
    }
}

#[cfg(test)]
thread_local! {
    /// The columns of natural joins that were not made, nobody reading them.
    pub(in super::super) static UNREAD: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}
