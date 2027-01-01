//! `SUMMARIZE` in the plan by blocks (`docs/dev/engine.md`, "Subtotals"): the groups of a table's rows are its columns'
//! different values, and what is made of each group is evaluated where these values are filters; with `ROLLUP`, each level is
//! such a grouping by fewer columns, one after the other.
//!
//! Role: group dax-expression row

use super::*;
use bicraft_model::NameCase;

/// The columns `SUMMARIZE` groups by: their number, and those `ROLLUP` rolls up together, by their places.
struct By {
    cols: Vec<Expr>,
    units: Vec<Vec<usize>>,
    rolled: bool,
}

fn grouped_by(args: &[Option<Expr>]) -> Out<By> {
    let mut by = By {
        cols: Vec::new(),
        units: Vec::new(),
        rolled: false,
    };
    for a in args.iter().skip(1).flatten() {
        match a {
            Expr::Str { .. } => break,
            Expr::Column { .. } => by.cols.push(a.clone()),
            Expr::Call { name, args, .. }
                if !by.rolled
                    && (name.eq_ignore_ascii_case("ROLLUP") || name.eq_ignore_ascii_case("ROLLUPGROUP")) =>
            {
                by.rolled = true;
                let bare = name.eq_ignore_ascii_case("ROLLUPGROUP");
                for r in args.iter().flatten() {
                    let from = by.cols.len();
                    match r {
                        Expr::Call { name, args, .. }
                            if !bare && name.eq_ignore_ascii_case("ROLLUPGROUP") =>
                        {
                            by.cols.extend(args.iter().flatten().cloned());
                        }
                        c => by.cols.push(c.clone()),
                    }
                    by.units.push((from..by.cols.len()).collect());
                }
            }
            _ => return undone("SUMMARIZE with columns made in it"),
        }
    }
    match by.cols.iter().all(|c| matches!(c, Expr::Column { .. })) {
        true => Ok(by),
        false => undone("SUMMARIZE with columns made in it"),
    }
}

/// Takes out of `x`, computed where the row `own` is a filter, each measure that makes it one again and nothing else.
fn filtered_once(x: &mut X, own: Rows, depth: usize) {
    let Some(d) = depth.checked_add(1).filter(|d| *d < MAX_DEPTH) else {
        return;
    };
    let all = |xs: &mut [X]| xs.iter_mut().for_each(|x| filtered_once(x, own, d));
    match x {
        X::Calc(c, of) => {
            let bare = c.same.is_empty() && c.set.is_empty() && c.when.is_empty() && c.kept.is_empty();
            if bare && c.selected.is_empty() && c.rows.iter().all(|r| r.rows == own) {
                filtered_once(of, own, d);
                *x = std::mem::replace(of, X::Const(V::Blank));
            }
        }
        X::Named(_, x) | X::Blank(x) | X::Fails(x) => filtered_once(x, own, d),
        X::Fun(_, xs) | X::Asked(_, xs) | X::First(xs) | X::Text(_, xs) => all(xs),
        X::Cmp(_, _, xs) | X::Both(_, xs) => all(xs.as_mut_slice()),
        X::If(xs) => all(xs.as_mut_slice()),
        _ => {}
    }
}

/// Whether `x` reads the row it is computed in and what this leads to, and no filter.
fn of_the_row(x: &X, depth: usize) -> bool {
    let Some(d) = depth.checked_add(1).filter(|d| *d < MAX_DEPTH) else {
        return false;
    };
    let all = |xs: &[X]| xs.iter().all(|x| of_the_row(x, d));
    match x {
        X::Const(_) | X::Row(..) | X::Related(..) => true,
        X::Named(_, x) | X::Blank(x) | X::Fails(x) => of_the_row(x, d),
        X::Caught(a, b) => of_the_row(a, d) && of_the_row(b, d),
        X::Fun(_, xs) | X::Text(_, xs) | X::First(xs) => all(xs),
        X::Cmp(_, _, xs) | X::Both(_, xs) => all(xs.as_slice()),
        X::If(xs) => all(xs.as_slice()),
        _ => false,
    }
}

impl Planner<'_, '_, '_> {
    /// `SUMMARIZE` with expressions, subtotals or both; `None`: it has neither.
    pub(super) fn summarized(&mut self, args: &[Option<Expr>]) -> Out<Option<(T, Shape)>> {
        let plain = |a: &Expr| matches!(a, Expr::Column { .. });
        if args.iter().skip(1).flatten().all(plain) {
            return Ok(None);
        }
        let by = grouped_by(args)?;
        let Some(source) = arg(args, 0) else {
            return undone("a missing argument");
        };
        let from = args
            .iter()
            .skip(1)
            .position(|a| matches!(a, Some(Expr::Str { .. })));
        let from = from.map_or(args.len(), |i| i.saturating_add(1));
        let items = pairs(args, from, "SUMMARIZE")?;
        let mut levels = Vec::new();
        let mut shape: Option<Shape> = None;
        for level in 0..=by.units.len() {
            let rolled: Vec<usize> = by
                .units
                .iter()
                .skip(by.units.len().saturating_sub(level))
                .flatten()
                .copied()
                .collect();
            let (t, s) = match self.level(source, &by.cols, &rolled, &items) {
                Err(Stop::Refused(_)) => self.level_of_rows(source, &by.cols, &rolled, &items)?,
                made => made?,
            };
            // (its reader sees of a subtotal row the columns it reads alone)
            let t = match by.rolled {
                false => t,
                true => {
                    let level = X::Const(V::Num(level as f64));
                    let (rows, ()) = self.within(&s, |_| Ok(()))?;
                    T::Select(Box::new(t), rows, true, vec![level])
                }
            };
            shape.get_or_insert(s);
            levels.push(t);
        }
        let Some(shape) = shape else {
            return undone("SUMMARIZE without a column");
        };
        Ok(Some(match levels.len() {
            1 => (
                levels
                    .pop()
                    .map_or_else(|| undone("SUMMARIZE without a column"), Ok)?,
                shape,
            ),
            _ => {
                let mut read = vec![false; shape.cols.len()];
                let mut own = |e: &Expr| self.eng.level_reads(e, &shape.cols, &mut read, 0);
                let whole = !items.iter().all(|(_, e)| own(e));
                let all = Box::new(T::Set(SetOf::Union, levels, Vec::new()));
                let all = T::Leveled(all, self.columns_in_turn(source, &by.cols)?, shape.cols.len());
                (
                    T::Levels(Box::new(all), super::ByLevel { read, whole, by: 1 }),
                    shape,
                )
            }
        }))
    }

    /// The columns `by` in the order that sorts the rows of each level of a `ROLLUP`: the last one of the table first, those
    /// it leads to before.
    fn columns_in_turn(&mut self, source: &Expr, by: &[Expr]) -> Out<Vec<usize>> {
        let shape = self.table(source)?.1;
        let mut at = Vec::with_capacity(by.len());
        for (i, c) in by.iter().enumerate() {
            let place = match (c, self.model_column(c)) {
                (
                    Expr::Column {
                        table: None, name, ..
                    },
                    _,
                ) => {
                    let named = |x: &TCol| self.eng.tcol_name(x).same_name(name);
                    shape.cols.iter().position(named)
                }
                (_, Some(c)) => shape.cols.iter().position(|x| x.lin == Some(c)),
                _ => None,
            };
            at.push((place.unwrap_or(usize::MAX), i));
        }
        at.sort_unstable();
        Ok(at.into_iter().rev().map(|(_, i)| i).collect())
    }

    /// The groups of the rows of `source` by the columns `by` but those `rolled` up, which are blank.
    fn level(
        &mut self,
        source: &Expr,
        by: &[Expr],
        rolled: &[usize],
        items: &[(String, &Expr)],
    ) -> Out<(T, Shape)> {
        let kept = by.iter().enumerate().filter(|(i, _)| !rolled.contains(i));
        let kept: Vec<Option<Expr>> = kept.map(|(_, c)| Some(c.clone())).collect();
        // (every row the filters show, for the group's to be those its columns' values leave, and the condition they are kept by)
        let (home, kept_by) = match self.table(source)?.0 {
            T::Model(home, false) => (home, false),
            T::Filter(t, _, tests) => match *t {
                T::Model(home, false) if tests.iter().all(|x| of_the_row(x, 0)) => (home, true),
                _ => return refuse("SUMMARIZE with columns made of rows that something else keeps"),
            },
            _ => return refuse("SUMMARIZE with columns made of rows that are not all a table's"),
        };
        let mut conditions = Vec::with_capacity(items.len());
        for _ in items {
            conditions.push(match kept_by {
                true => Some(self.kept(source, true)?),
                false => None,
            });
        }
        let mut columns = Vec::with_capacity(by.len());
        for c in by {
            let Some(c) = self.model_column(c) else {
                return refuse("SUMMARIZE by something other than a column of the model");
            };
            columns.push(c);
        }
        let (groups, shape) = if kept.is_empty() {
            // the rows as one group, when there is one
            let (t, s) = self.table(source)?;
            let (rows, xs) = self.within(&s, |_| Ok(vec![X::Const(V::Num(1.0))]))?;
            let one = T::Select(Box::new(t), rows, false, xs);
            let cols = vec![TCol::named("", None)];
            (T::Distinct(Box::new(one)), Shape { cols, model: None })
        } else {
            let mut args = vec![Some(source.clone())];
            args.extend(kept);
            self.table_call(source, "SUMMARIZE", &args)?
        };
        let mut cols: Vec<TCol> = columns.iter().map(|c| TCol::of(*c)).collect();
        // (the columns rolled up are in the row, blank: an expression may read them)
        let (groups, shape) = match rolled {
            [] => (groups, shape),
            _ => {
                let (rows, xs) = self.within(&shape, |p| {
                    let rows = p.contexts.last().map_or(0, |c| c.rows);
                    let at = |c: &ColId| shape.cols.iter().position(|x| x.lin == Some(*c));
                    let one = |c| at(c).map_or(X::Const(V::Blank), |i| X::Row(rows, i));
                    Ok(columns.iter().map(one).collect())
                })?;
                let all = Shape {
                    cols: cols.clone(),
                    model: None,
                };
                (T::Select(Box::new(groups), rows, false, xs), all)
            }
        };
        for (n, e) in items {
            let scope = self.model_shape(home).cols;
            let ty = self.eng.type_in(e, &scope);
            let made = self.column_made(n, ty, e, &scope);
            cols.push(made);
        }
        self.eng.check_names(&cols, "SUMMARIZE")?;
        let out: Vec<ColId> = rolled.iter().filter_map(|i| columns.get(*i).copied()).collect();
        let around = self.rolled.len();
        let made = self.within(&shape, |p| {
            let rows = p.contexts.last().map_or(0, |c| c.rows);
            if let Some(c) = p.contexts.last_mut() {
                c.rolled.clone_from(&out);
            }
            p.rolled.push((columns.clone(), out, rows));
            let mut xs = Vec::with_capacity(cols.len());
            for c in &columns {
                let at = shape.cols.iter().position(|x| x.lin == Some(*c));
                xs.push(at.map_or(X::Const(V::Blank), |i| X::Row(rows, i)));
            }
            for ((_, e), condition) in items.iter().zip(conditions) {
                let mut x = p.scalar(e)?;
                p.keep_what_is_freed(&mut x, (home, rows), false, 0);
                if !p.only_reads(&x, home, 0) {
                    return refuse("SUMMARIZE with values of other rows than the group's");
                }
                let Some(own) = p.group_alone(home) else {
                    return refuse("SUMMARIZE in rows that filter its table otherwise");
                };
                // (the rows kept are those the condition keeps of the group's: it reads the row alone)
                let x = match condition {
                    None => x,
                    Some(kept) => {
                        filtered_once(&mut x, rows, 0);
                        let calc = Calc {
                            places: Places {
                                kept: vec![0],
                                ..Places::default()
                            },
                            kept: vec![kept],
                            ..Calc::default()
                        };
                        X::Calc(Rc::new(calc), Box::new(x))
                    }
                };
                let calc = Calc {
                    rows: vec![own],
                    of_group: true,
                    ..Calc::default()
                };
                xs.push(X::Calc(Rc::new(calc), Box::new(x)));
            }
            Ok(xs)
        });
        self.rolled.truncate(around);
        let (rows, xs) = made?;
        Ok((
            T::Select(Box::new(groups), rows, false, xs),
            Shape { cols, model: None },
        ))
    }

    /// The innermost row, that of a group of rows of `home`, as the filter these are: they replace the filters that the rows
    /// around are, where these are all on columns that `home` leads to. `None`: some are not.
    fn group_alone(&mut self, home: TabId) -> Option<Turned> {
        let (own, around) = self.contexts.split_last()?;
        let theirs = self.eng.expanded_cols(home);
        for c in around {
            let row = turned(c);
            let model = row.model.map(|t| self.eng.expanded_cols(t));
            let mut cols = row.cols.iter().map(|(_, c)| c).chain(model.iter().flatten());
            if !cols.all(|c| theirs.contains(c)) {
                return None;
            }
        }
        Some(turned(own))
    }

    /// [`Planner::level`] of any table: each value under the filter that the rows of its group are.
    fn level_of_rows(
        &mut self,
        source: &Expr,
        by: &[Expr],
        rolled: &[usize],
        items: &[(String, &Expr)],
    ) -> Out<(T, Shape)> {
        let (t, shape) = self.table(source)?;
        let slot = self.fresh();
        let (rows, made) = self.within(&shape, |p| {
            let rows = p.contexts.last().map_or(0, |c| c.rows);
            let mut made: Vec<(TCol, X)> = Vec::with_capacity(by.len());
            for (i, c) in by.iter().enumerate() {
                let (col, x) = p.group_column(c, &shape, rows)?;
                made.push(match rolled.contains(&i) {
                    true => (col, X::Const(V::Blank)),
                    false => (col, x),
                });
            }
            Ok(made)
        })?;
        let (own, keys): (Vec<TCol>, Vec<X>) = made.into_iter().unzip();
        let mut cols = own.clone();
        for (n, e) in items {
            let ty = self.eng.type_in(e, &shape.cols);
            let made = self.column_made(n, ty, e, &shape.cols);
            cols.push(made);
        }
        self.eng.check_names(&cols, "SUMMARIZE")?;
        let all: Vec<ColId> = own.iter().filter_map(|c| c.lin).collect();
        let out: Vec<ColId> = (rolled.iter())
            .filter_map(|i| own.get(*i).and_then(|c| c.lin))
            .collect();
        let lineage = shape.cols.iter().enumerate();
        let lineage: Vec<(usize, ColId)> = lineage.filter_map(|(i, c)| Some((i, c.lin?))).collect();
        let around: Vec<Turned> = self.contexts.iter().map(turned).collect();
        // (all the rows of a table that the filters show: those of a group are what the values of its columns leave)
        let whole = match t {
            T::Model(home, false) if own.iter().all(|c| c.lin.is_some()) => Some(home),
            _ => None,
        };
        let outer = self.rolled.len();
        let group = Shape {
            cols: own,
            model: None,
        };
        let made = self.within(&group, |p| {
            if let Some(c) = p.contexts.last_mut() {
                c.rolled.clone_from(&out);
                p.rolled.push((all, out, c.rows));
            }
            let mut xs = Vec::with_capacity(items.len());
            for (_, e) in items {
                let mut x = p.scalar(e)?;
                if let (Some(home), Some(own)) = (whole, p.contexts.last().map(|c| c.rows)) {
                    p.keep_what_is_freed(&mut x, (home, own), false, 0);
                }
                let own = whole.filter(|home| p.only_reads(&x, *home, 0));
                if let Some(own) = own.and_then(|home| p.group_alone(home)) {
                    let calc = Calc {
                        rows: vec![own],
                        of_group: true,
                        ..Calc::default()
                    };
                    xs.push(X::Calc(Rc::new(calc), Box::new(x)));
                    continue;
                }
                let calc = Calc {
                    unwritten: true,
                    rows: around.clone(),
                    kept: vec![Kept {
                        table: T::Slot(slot),
                        keeps: keeps(p.eng, shape.model, lineage.clone())?,
                        keep: false,
                        dates: false,
                    }],
                    places: Places {
                        kept: vec![0],
                        ..Places::default()
                    },
                    ..Calc::default()
                };
                xs.push(X::Calc(Rc::new(calc), Box::new(x)));
            }
            Ok(xs)
        });
        self.rolled.truncate(outer);
        let (own, values) = made?;
        let made = Summed {
            source: t,
            rows,
            by: keys,
            slot,
            own,
            values,
        };
        Ok((T::Summed(Box::new(made)), Shape { cols, model: None }))
    }

    /// A column that `SUMMARIZE` groups the rows `rows` of `shape` by: one of theirs, or of a table they lead to.
    pub(super) fn group_column(&mut self, c: &Expr, shape: &Shape, rows: Rows) -> Out<(TCol, X)> {
        let Expr::Column {
            table,
            name,
            variation,
            ..
        } = c
        else {
            return not_led(self.eng, c);
        };
        // (a variation is a column of a table of dates)
        let here = match variation {
            None => self.column_in(shape, table.as_deref(), name),
            Some(_) => None,
        };
        if let Some(i) = here {
            let col = shape.cols.get(i).cloned();
            return Ok((col.unwrap_or_else(|| TCol::named(name, None)), X::Row(rows, i)));
        }
        if let (Some(m), Some(from)) = (self.model_column(c), shape.model) {
            let home = self.eng.col_table(m)?;
            if self.eng.expanded(from).iter().any(|(to, _)| *to == home) {
                return Ok((TCol::of(m), X::Related(rows, m)));
            }
        }
        not_led(self.eng, c)
    }

    /// `ISSUBTOTAL`: whether the level being made rolls the column up; an error where the innermost row that has the column is
    /// none of that `SUMMARIZE`'s.
    pub(super) fn is_subtotal(&mut self, e: &Expr) -> Out<X> {
        let Some(c) = self.model_column(e) else {
            return undone("ISSUBTOTAL of a column that is not grouped by");
        };
        let home = self.eng.col_table(c)?;
        // (of the `SUMMARIZE`s around, the one whose groups the innermost row that has the column is)
        for x in self.contexts.iter().rev() {
            let own = self.rolled.iter().find(|(_, _, rows)| *rows == x.rows);
            if let Some((_, out, _)) = own.filter(|(by, ..)| by.contains(&c)) {
                return Ok(X::Const(V::Bool(out.contains(&c))));
            }
            if x.shape.model == Some(home) || x.shape.cols.iter().any(|t| t.lin == Some(c)) {
                break;
            }
        }
        Self::error(self.eng.not_a_subtotal(c))
    }

    /// Takes out of `x`, computed in the row `own` of a group of rows of `home`, each `CALCULATE` that only takes away filters on
    /// other tables' columns: the rows of the group filter the columns of `home` as well, the keys that lead to these tables and what is
    /// grouped by among them, so that the rows left are the same ones. `written`: a filter on such a table is set between the
    /// group and `x`, by an argument or by a row around that is turned into one; that filter is taken away, and the `CALCULATE` stays.
    fn keep_what_is_freed(&mut self, x: &mut X, of: (TabId, Rows), written: bool, depth: usize) {
        let Some(d) = depth.checked_add(1).filter(|d| *d < MAX_DEPTH) else {
            return;
        };
        match x {
            X::Named(_, x) | X::Blank(x) | X::Fails(x) => self.keep_what_is_freed(x, of, written, d),
            X::Fun(_, xs) | X::Asked(_, xs) | X::First(xs) | X::Text(_, xs) => {
                xs.iter_mut()
                    .for_each(|x| self.keep_what_is_freed(x, of, written, d));
            }
            X::Cmp(_, _, xs) | X::Both(_, xs) => xs
                .iter_mut()
                .for_each(|x| self.keep_what_is_freed(x, of, written, d)),
            X::If(xs) => xs
                .iter_mut()
                .for_each(|x| self.keep_what_is_freed(x, of, written, d)),
            X::Caught(a, b) => {
                self.keep_what_is_freed(a, of, written, d);
                self.keep_what_is_freed(b, of, written, d);
            }
            X::Calc(c, inner) => {
                let within = written || self.writes_on_others(c, of);
                self.keep_what_is_freed(inner, of, within, d);
                // (the rows of other tables are another matter: the group's do not filter them so)
                if !written && self.frees_others(c, of) && self.only_reads(inner, of.0, d) {
                    let inner = std::mem::replace(inner.as_mut(), X::Const(V::Blank));
                    *x = inner;
                }
            }
            _ => {}
        }
    }

    /// Whether `c` may set a filter on a column of another table than `home`, whose group of rows `own` is a filter already.
    fn writes_on_others(&self, c: &Calc, (home, own): (TabId, Rows)) -> bool {
        let of_home = |c: &ColId| self.eng.col_table(*c).is_ok_and(|t| t == home);
        !(c.kept.is_empty()
            && c.selected.is_empty()
            && c.rows.iter().all(|r| r.rows == own)
            && c.set.iter().all(|s| of_home(&s.0))
            && c.when.iter().all(|w| of_home(&w.0))
            && c.same.iter().all(|s| {
                matches!(&s.written, Expr::Call { name, .. }
                if ["ALL", "REMOVEFILTERS"].iter().any(|f| name.eq_ignore_ascii_case(f)))
            }))
    }

    /// Whether `c` takes away filters on tables other than `home`, and does nothing else but turn the row `own` into filters.
    fn frees_others(&mut self, c: &Calc, (home, own): (TabId, Rows)) -> bool {
        let alone = c.set.is_empty() && c.when.is_empty() && c.kept.is_empty() && c.selected.is_empty();
        let others = |e: &Expr| {
            let Expr::Call { name, args, .. } = e else {
                return false;
            };
            let frees = ["ALL", "REMOVEFILTERS"]
                .iter()
                .any(|f| name.eq_ignore_ascii_case(f));
            frees
                && args.iter().flatten().next().is_some()
                && args.iter().flatten().all(|a| match a {
                    Expr::Name { name, .. } => (self.eng.table_id(name))
                        .is_some_and(|t| !self.eng.expanded(t).iter().any(|(x, _)| *x == home)),
                    Expr::Column {
                        table: Some(t), name, ..
                    } => {
                        let c = self.eng.col_id(t, name);
                        c.and_then(|c| self.eng.col_table(c).ok())
                            .is_some_and(|t| t != home)
                    }
                    _ => false,
                })
        };
        alone
            && !c.same.is_empty()
            && c.rows.iter().all(|r| r.rows == own)
            && c.same.iter().all(|s| others(&s.written))
    }

    /// Whether `x` reads the rows of `home` alone, under no less than the filters around it: the rows of a group are then those
    /// its columns' values filter.
    fn only_reads(&mut self, x: &X, home: TabId, depth: usize) -> bool {
        let Some(d) = depth.checked_add(1).filter(|d| *d < MAX_DEPTH) else {
            return false;
        };
        match x {
            X::Const(_) | X::Raised(_) | X::Row(..) | X::Slot(_) => true,
            X::Named(_, x) | X::Blank(x) | X::Fails(x) => self.only_reads(x, home, d),
            X::Caught(a, b) => self.only_reads(a, home, d) && self.only_reads(b, home, d),
            X::Text(_, xs) => xs.iter().all(|x| self.only_reads(x, home, d)),
            X::Agg(_, c) => self.eng.col_table(*c).is_ok_and(|t| t == home),
            X::Count(t) => matches!(t.as_ref(), T::Model(t, false) if *t == home),
            X::Fun(_, xs) | X::Asked(_, xs) | X::First(xs) => xs.iter().all(|x| self.only_reads(x, home, d)),
            X::Cmp(_, _, xs) | X::Both(_, xs) => xs.iter().all(|x| self.only_reads(x, home, d)),
            X::If(xs) => xs.iter().all(|x| self.only_reads(x, home, d)),
            X::Let(bs, x) => {
                bs.iter().all(|(_, b)| match b {
                    Bound::X(x) => self.only_reads(x, home, d),
                    Bound::T(_) => false,
                }) && self.only_reads(x, home, d)
            }
            X::Calc(c, x) => {
                let more = c.set.iter().all(|s| s.3) && c.when.iter().all(|w| w.3);
                c.same.is_empty()
                    && c.kept.is_empty()
                    && c.selected.is_empty()
                    && more
                    && self.only_reads(x, home, d)
            }
            X::Iter(_, t, _, x) => {
                matches!(t.as_ref(), T::Model(t, false) if *t == home) && self.only_reads(x, home, d)
            }
            _ => false,
        }
    }
}
