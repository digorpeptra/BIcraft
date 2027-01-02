//! Filters on columns of several tables in the plan by blocks (`docs/dev/engine.md`, "A filter stays a condition"):
//! where all that is read under one is the rows of a table that lead to one value of each of its columns, the filter is
//! rows of that table, found by one join for all the cells.
//!
//! Role: filter table row (fast-path)

use super::rows::Rowed;
use super::*;

/// A table of columns of several tables that filters, held until the other filters are known.
pub(super) struct Across {
    pub(super) t: Tables,
    /// Where its columns are in the table, and what they are, those that no row of `home` leads to left out.
    on: Vec<(usize, ColId)>,
    /// All of them: what a filter on one replaces.
    pub(super) cols: HashSet<ColId>,
    pub(super) keep: bool,
    /// The table whose rows are read.
    home: TabId,
}

impl Across {
    pub(super) fn of(t: Tables, cols: &[(usize, ColId)], keep: bool, (home, on): Reads) -> Across {
        Across {
            t,
            on,
            cols: cols.iter().map(|(_, c)| *c).collect(),
            keep,
            home,
        }
    }
}

/// The table whose rows are read, and which columns of a filter they lead to one value of.
pub(super) type Reads = (TabId, Vec<(usize, ColId)>);

impl Run<'_, '_, '_> {
    /// Whether a filter on `cols`, of several tables, can be rows of the one table that `read` reads: which, and the columns those
    /// rows are told by. `None`: another table is read too, a filter may be taken away beneath, or a row leads to several values.
    pub(super) fn across_as_rows(
        &mut self,
        read: Option<&Needs>,
        cols: &[(usize, ColId)],
        f: &Rc<Frame>,
    ) -> Out<Option<Reads>> {
        let Some(read) = read.filter(|n| !n.framed && !n.drawn) else {
            return Ok(None);
        };
        let mut tabs = read.tabs.iter();
        let (Some(home), None) = (tabs.next().copied(), tabs.next()) else {
            return Ok(None);
        };
        if cols.iter().any(|(_, c)| read.freed.contains(c)) || self.eng.has_blank_row(home)? {
            return Ok(None);
        }
        let reach = self.eng.reach(&f.ctx.base, home)?;
        let mut on = Vec::with_capacity(cols.len());
        for (i, c) in cols {
            let of = self.eng.col_table(*c)?;
            if of != home && reach.get(of) != Some(&true) {
                continue;
            }
            // (rows without a match are let in by a filter, even an empty one, where a role hides the blank they lead to)
            let hidden = self.eng.hides_blank(of) || self.eng.loses_blank(of)?;
            if hidden || self.led(&f.ctx.base, home, *c)?.is_none() {
                return Ok(None);
            }
            on.push((*i, *c));
        }
        Ok((!on.is_empty()).then_some((home, on)))
    }

    /// The frame `made`, which comes from the rows of `f`, under the filters `all` as well.
    pub(super) fn under_across(
        &mut self,
        all: Vec<Across>,
        made: Rc<Frame>,
        f: &Rc<Frame>,
    ) -> Out<Rc<Frame>> {
        let mut ctx = made.ctx.child();
        for a in all {
            // (one table for all is one filter of the store, beside what tells the rows apart)
            let one = a.t.count == 1;
            let (rows, cell) = self.rows_across(&a, one, &made)?;
            let mut cols: Vec<ColId> = a.cols.iter().copied().collect();
            cols.sort_unstable();
            if one {
                let mut mask = vec![false; self.eng.rows(a.home)?.saturating_add(1)];
                for r in &rows {
                    if let Some(m) = mask.get_mut(*r as usize) {
                        *m = true;
                    }
                }
                ctx.base.filters.push(Filter {
                    table: a.home,
                    cols: Arc::new(cols),
                    kind: FKind::Rows(Arc::new(mask)),
                });
                continue;
            }
            let (first, at) = lists(&Some(Arc::new(cell)), rows.len(), made.n);
            ctx.rowed.push(Rowed {
                table: a.home,
                cols: Rc::new(a.cols),
                at: Rc::clone(f),
                of: Arc::new(pool::table(f.n, row_number)),
                lists: Rc::new((first, gathered(&rows, &at))),
                from: self.origin(a.home, &[]).less(),
                of_cell: false,
            });
        }
        Ok(Frame::new(made.n, Some((Rc::clone(f), None)), Rc::new(ctx)))
    }

    /// The rows of the table read that lead to a row of `a`, each once, with the row of `f` whose table that is: under the values
    /// that filter `f` one for each row as well, so that no cell is given the rows of the others. `one`: for all of `f` at once.
    fn rows_across(&mut self, a: &Across, one: bool, f: &Rc<Frame>) -> Out<(Vec<u32>, Vec<u32>)> {
        let base = f.ctx.base.child();
        // (the combinations of codes there may be, and the columns they are of)
        let mut all: Vec<ColId> = a.on.iter().map(|(_, c)| *c).collect();
        let (mut cell, picked) = match one {
            true => (None, None),
            false => self.spread(&a.t, f.n)?,
        };
        let mut n = cell.as_ref().map_or(a.t.rel.n, |c| c.len());
        let mut left: Vec<Codes> = Vec::with_capacity(a.on.len());
        for (i, c) in &a.on {
            let v = self.rel_column(&a.t.rel, *i)?;
            let codes = Arc::new(self.codes_in(*c, &v, a.t.rel.n)?);
            left.push(self.moved(&codes, &picked)?);
        }
        // (a combination may be there twice, a row of the table read is not)
        let mut parts: Vec<(Codes, usize)> = left.iter().map(|k| (Arc::clone(k), 0)).collect();
        parts.extend(cell.iter().map(|c| (Arc::clone(c), f.n)));
        let g = self.combined(n, &parts)?;
        // (nor does one lead to a value that the column does not hold)
        let held = |r: &u32| left.iter().all(|k| k.get(*r as usize) != Some(&NONE));
        let own: Vec<u32> = g.first.iter().copied().filter(held).collect();
        if own.len() < n {
            n = own.len();
            left = left.iter().map(|k| Arc::new(gathered(k, &own))).collect();
            let whose = |i: &u32| {
                cell.as_ref()
                    .and_then(|c| c.get(*i as usize))
                    .copied()
                    .unwrap_or(0)
            };
            cell = Some(Arc::new(own.iter().map(whose).collect()));
        }
        let (m, seen) = self.visible(f, a.home)?;
        let mut right: Vec<Codes> = Vec::with_capacity(a.on.len());
        for (_, c) in &a.on {
            right.push(self.led_across(&base, (a.home, *c), &seen)?);
        }
        for (c, codes) in if one {
            Vec::new()
        } else {
            self.reaching(f, a.home)?
        } {
            if self.led(&base, a.home, c)?.is_none() {
                continue;
            }
            left.push(match &cell {
                Some(cell) => Arc::new(gathered(&codes, cell)),
                None => codes,
            });
            right.push(self.led_across(&base, (a.home, c), &seen)?);
            all.push(c);
        }
        let mut cards = Vec::with_capacity(all.len());
        for c in all {
            cards.push(self.dict(c)?.len().max(1));
        }
        // (each row looks for its combination, one number where they are few enough: the pairs of a row and the combination it has)
        let numbered = cards.iter().try_fold(1usize, |all, k| all.checked_mul(*k));
        if numbered.is_some_and(|all| u32::try_from(all).is_ok_and(|all| all != NONE)) {
            left = vec![one_number(&left, &cards, n)];
            right = vec![one_number(&right, &cards, m)];
        }
        let (y, x) = self.joined((m, right), (n, left))?;
        let cell = match cell {
            Some(cell) => gathered(&cell, &x),
            None => vec![0; x.len()],
        };
        let rows = match seen {
            Some(seen) => gathered(&seen, &y),
            None => y,
        };
        Ok((rows, cell))
    }

    fn led_across(&mut self, base: &FCtx, (home, c): (TabId, ColId), rows: &Map) -> Out<Codes> {
        match self.led(base, home, c)? {
            Some(lut) => self.led_at(&lut, c, rows),
            None => refuse(ACROSS),
        }
    }
}

/// The codes `of` of `n` rows, columns of `cards` codes each, as the digits of one number.
fn one_number(of: &[Codes], cards: &[usize], n: usize) -> Codes {
    Arc::new(pool::table(n, |i| {
        of.iter().zip(cards).fold(0u32, |all, (k, card)| {
            let code = k.get(i).copied().unwrap_or(0);
            all.wrapping_mul(row_number(*card)).wrapping_add(code)
        })
    }))
}
