//! A column that a question defines (`DEFINE COLUMN`), numbered by the values of the one column its expression reads, or
//! by the rows of the several it reads (`docs/dev/batch-evaluation.md`, "Keys made in the question"): what `GROUPBY` of the
//! same expression does to tell its groups. No row has a value of its own made, only the number of one.
//!
//! Role: group dax-expression column (fast-path)

use super::super::super::super::context::Every;
use super::*;

/// Rows whose numbers are made together.
const READ: usize = 1 << 11;

#[cfg(test)]
thread_local! {
    /// Columns numbered so since they were counted.
    pub(in super::super::super) static NUMBERED: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

impl Run<'_, '_, '_> {
    /// The one column of `t`, an expression in each row of a table, as [`Run::numbered_rows`].
    pub(in super::super::super) fn numbered_column(
        &mut self,
        t: &T,
        f: &Rc<Frame>,
    ) -> Out<Option<(Dict, Codes)>> {
        let T::Select(src, own, false, xs) = t else {
            return Ok(None);
        };
        let (T::Fixed("ALLNOBLANKROW", Every::Rows(home)), [x]) = (src.as_ref(), xs.as_slice()) else {
            return Ok(None);
        };
        self.numbered_rows(*home, *own, x, f)
    }

    /// `x` in each row of the table `home`, whose rows are `own` to it: its different values, and the number of each row's
    /// among them. `None`: it is made in another way, which tells the errors too.
    pub(in super::super::super) fn numbered_rows(
        &mut self,
        home: TabId,
        own: Rows,
        x: &X,
        f: &Rc<Frame>,
    ) -> Out<Option<(Dict, Codes)>> {
        #[cfg(test)]
        if OFF.with(std::cell::Cell::get) {
            return Ok(None);
        }
        // (what another way may answer is not asked row by row here)
        let was = std::mem::replace(&mut self.stuck, true);
        let made = self.numbered(home, own, x, f);
        self.stuck = was;
        match made {
            Err(Stop::Refused(_)) => Ok(None),
            made => made,
        }
    }

    fn numbered(&mut self, home: TabId, own: Rows, x: &X, f: &Rc<Frame>) -> Out<Option<(Dict, Codes)>> {
        let n = self.eng.rows(home)?;
        if n < LEAST.get() || !alone(f) || !f.ctx.base.filters.is_empty() {
            return Ok(None);
        }
        let layer = Layer { own, makes: None };
        let u = Under {
            t: home,
            cols: self.eng.value_cols(home),
            layers: vec![layer],
            f: Rc::clone(f),
        };
        let mut parts = Vec::new();
        if !self.parts(&u, (x, 0), &[], &mut parts, MAX_DEPTH) {
            return Ok(None);
        }
        let one = match parts.as_slice() {
            [one] if one.x.is_some_and(|o| std::ptr::eq(o, x)) => *one,
            _ => return self.numbered_by_rows(&u, x, n),
        };
        // (the first letters of a text, the month of a date)
        if let Some(part) = self.parted(&u, &one, n)?
            && let Some(made) = self.by_part(&u, &one, &part)?
        {
            let len = part.of.len();
            return self.by_number(n, made, len, |from, out| read(part.by.col(), from, out));
        }
        let (Read::Own(c) | Read::Led(c)) = one.of;
        let len = self.dict(c)?.len();
        // (texts nearly all different are numbered as they are made)
        if len > SAMPLE.get().saturating_mul(4) && !self.few_values_of(&u, &one, len, Some(most_cells(n)))? {
            return Ok(None);
        }
        let Some((own, _, through)) = self.read_as(&u, one.of)? else {
            return Ok(None);
        };
        let data = self.eng.col(own)?;
        if data.codes.len() != n {
            return Ok(None);
        }
        let codes = |from: usize, out: &mut [u32]| {
            read(data.codes.col(), from, out);
            if let Some(to) = &through {
                for c in out.iter_mut() {
                    *c = to.get(*c as usize).copied().unwrap_or(0);
                }
            }
        };
        // (few values are each computed, whatever is made of them)
        if len <= SAMPLE.get() {
            return match self.by_value_of(&u, &one, None)? {
                Some(made) => self.by_number(n, made, len, codes),
                None => Ok(None),
            };
        }
        let Some(classes) = self.classes_of(&u, &one)? else {
            return Ok(None);
        };
        self.by_number(n, classes.values().clone(), classes.card, |from, out| {
            codes(from, out);
            classes.of_each(out);
        })
    }

    /// The same for `x`, which reads several columns, of few values itself.
    fn numbered_by_rows(&mut self, u: &Under<'_>, x: &X, n: usize) -> Out<Option<(Dict, Codes)>> {
        let Some((f, marked)) = self.marked(u, x, 0, n)? else {
            return Ok(None);
        };
        if self.sampled_apart(u, x, 0, n)? {
            return Ok(None);
        }
        let Some(classes) = self.classes_in_rows(x, &f, &marked, n)? else {
            return Ok(None);
        };
        self.by_number(n, classes.values().clone(), classes.card, |from, out| {
            for (c, row) in out.iter_mut().zip(from..) {
                *c = row_number(row);
            }
            classes.of_each(out);
        })
    }

    /// `values`, `len` of them, in the `n` rows whose numbers `fill` writes from a row on.
    fn by_number(
        &mut self,
        n: usize,
        values: Column,
        len: usize,
        fill: impl Fn(usize, &mut [u32]) + Sync,
    ) -> Out<Option<(Dict, Codes)>> {
        if values.fails() {
            return Ok(None);
        }
        // (many seconds are one hour: each value once)
        let (of, card) = numbered(&values, len);
        let mut each: Vec<Option<V>> = vec![None; card];
        for (i, k) in of.iter().enumerate() {
            if let Some(v) = each.get_mut(*k as usize).filter(|v| v.is_none()) {
                *v = Some(values.get(i).into_owned());
            }
        }
        let same = card == len && (0u32..).zip(of.iter()).all(|(i, k)| i == *k);
        self.step(n, n.saturating_mul(4))?;
        let codes = pool::filled(n, |from, out: &mut [u32]| {
            for (k, out) in out.chunks_mut(READ).enumerate() {
                fill(from.saturating_add(k.saturating_mul(READ)), out);
                if !same {
                    for c in out.iter_mut() {
                        *c = of.get(*c as usize).copied().unwrap_or(0);
                    }
                }
            }
        });
        #[cfg(test)]
        NUMBERED.with(|c| c.set(c.get().saturating_add(1)));
        // (a number that nothing has is read by no row)
        let each = each.into_iter().map(|v| v.unwrap_or(V::Blank)).collect();
        let each = Column::of(Data::Vals(Arc::new(each)));
        Ok(Some((Dict::Own(Arc::new(each), card, false), Arc::new(codes))))
    }
}

/// The codes of the rows from `from` on.
fn read(col: scan::Col<'_>, from: usize, out: &mut [u32]) {
    let mut held = Vec::new();
    let codes = col.block(from, out.len(), &mut held);
    if codes.len() == out.len() {
        out.copy_from_slice(codes);
    }
}
