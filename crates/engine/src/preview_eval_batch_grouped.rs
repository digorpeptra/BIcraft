//! `SUMMARIZE` in the plan by blocks (`docs/batch-evaluation.md`, "Subtotals"): the groups of a table's rows are its columns'
//! different values, and what is made of each group is evaluated where these values are filters; with `ROLLUP`, each level is
//! such a grouping by fewer columns, one after the other.
//!
//! Role: group dax-expression row

use super::*;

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
            _ => return refuse("SUMMARIZE with columns made in it"),
        }
    }
    match by.cols.iter().all(|c| matches!(c, Expr::Column { .. })) {
        true => Ok(by),
        false => refuse("SUMMARIZE with columns made in it"),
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
            return refuse("a missing argument");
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
            return refuse("SUMMARIZE without a column");
        };
        Ok(Some(match levels.len() {
            1 => (
                levels
                    .pop()
                    .map_or_else(|| refuse("SUMMARIZE without a column"), Ok)?,
                shape,
            ),
            _ => {
                let mut read = vec![false; shape.cols.len()];
                let mut own = |e: &Expr| self.eng.level_reads(e, &shape.cols, &mut read, 0);
                let whole = !items.iter().all(|(_, e)| own(e));
                let all = Box::new(T::Set(SetOf::Union, levels));
                let all = T::Leveled(all, self.columns_in_turn(source, &by.cols)?, shape.cols.len());
                (T::Levels(Box::new(all), super::ByLevel { read, whole }), shape)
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
                    let named = |x: &TCol| self.eng.tcol_name(x).eq_ignore_ascii_case(name);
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
        // (every row the filters show, for the group's to be those its columns' values leave)
        let T::Model(home, false) = self.table(source)?.0 else {
            return refuse("SUMMARIZE with columns made of rows that are not all a table's");
        };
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
        for (n, e) in items {
            let scope = self.model_shape(home).cols;
            cols.push(TCol::named(n.clone(), self.eng.type_in(e, &scope)));
        }
        self.eng.check_names(&cols, "SUMMARIZE")?;
        let out: Vec<ColId> = rolled.iter().filter_map(|i| columns.get(*i).copied()).collect();
        let was = std::mem::replace(&mut self.rolled, (columns.clone(), out));
        let made = self.within(&shape, |p| {
            let rows = p.contexts.last().map_or(0, |c| c.rows);
            let mut xs = Vec::with_capacity(cols.len());
            for c in &columns {
                let at = shape.cols.iter().position(|x| x.lin == Some(*c));
                xs.push(at.map_or(X::Const(V::Blank), |i| X::Row(rows, i)));
            }
            for (_, e) in items {
                let x = p.scalar(e)?;
                if !p.only_reads(&x, home, 0) {
                    return refuse("SUMMARIZE with values of other rows than the group's");
                }
                let Some(own) = p.group_alone(home) else {
                    return refuse("SUMMARIZE in rows that filter its table otherwise");
                };
                let calc = Calc {
                    rows: vec![own],
                    ..Calc::default()
                };
                xs.push(X::Calc(Rc::new(calc), Box::new(x)));
            }
            Ok(xs)
        });
        self.rolled = was;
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
            cols.push(TCol::named(n.clone(), self.eng.type_in(e, &shape.cols)));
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
        let was = std::mem::replace(&mut self.rolled, (all, out.clone()));
        let group = Shape {
            cols: own,
            model: None,
        };
        let made = self.within(&group, |p| {
            if let Some(c) = p.contexts.last_mut() {
                c.rolled = out;
            }
            let mut xs = Vec::with_capacity(items.len());
            for (_, e) in items {
                let x = p.scalar(e)?;
                let own = whole.filter(|home| p.only_reads(&x, *home, 0));
                if let Some(own) = own.and_then(|home| p.group_alone(home)) {
                    let calc = Calc {
                        rows: vec![own],
                        ..Calc::default()
                    };
                    xs.push(X::Calc(Rc::new(calc), Box::new(x)));
                    continue;
                }
                let calc = Calc {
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
        self.rolled = was;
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
        let Expr::Column { table, name, .. } = c else {
            return not_led(self.eng, c);
        };
        if let Some(i) = self.column_in(shape, table.as_deref(), name) {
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

    /// `ISSUBTOTAL`: whether the level being made rolls the column up.
    pub(super) fn is_subtotal(&mut self, e: &Expr) -> Out<X> {
        match self.model_column(e) {
            Some(c) if self.rolled.0.contains(&c) => Ok(X::Const(V::Bool(self.rolled.1.contains(&c)))),
            _ => refuse("ISSUBTOTAL of a column that is not grouped by"),
        }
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
