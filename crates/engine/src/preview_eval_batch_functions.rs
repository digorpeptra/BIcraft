//! What the plan by blocks makes of the functions that are none of its operators (`docs/dev/engine.md`, "Functions
//! of whole tables"): some are written with the operators there are, the others are asked once for each different
//! table and
//! values they are given, by the arithmetic they share with the evaluator.
//!
//! Role: evaluate dax-expression table (fast-path)

use std::borrow::Cow;
use std::sync::Arc;

use bicraft_scan::pool::Looking as _;

use super::super::super::calendar_ti::{Calendar, cal_reads, cal_value, takes_calendar};
use super::super::super::finance::{Flow, flows_worth, no_day, no_rate, worth};
use super::super::super::linest::{Through, blank_is_0, constant_flag, fitted_cols, fitted_row, no_value};
use super::super::super::math::Closed;
use super::super::super::pick::{count, sampled};
use super::super::super::tables::{datatable_items, sort_rows, typed};
use super::super::super::window::Shared;
use super::super::super::{Fail, Tab, dax_error, num, of_session, random_between, unsupported};
use super::super::cols::{Wrong, carried};
use super::*;

/// A whole table given to a function, and the values of expressions in its rows.
pub(in super::super) struct Whole {
    pub(in super::super) table: T,
    pub(in super::super) rows: Rows,
    pub(in super::super) cols: Vec<TCol>,
    pub(in super::super) made: Vec<X>,
}

/// The same, read.
pub(in super::super) struct Rowful {
    pub(in super::super) tab: Tab,
    /// The values of each expression.
    pub(in super::super) made: Vec<Vec<V>>,
}

/// What a function is given in a row of a frame.
pub(in super::super) struct Given<'g> {
    pub(in super::super) tables: &'g [Rc<Rowful>],
    pub(in super::super) args: &'g [Result<V, Wrong>],
    /// Something filters the frame.
    pub(in super::super) filtered: bool,
}

/// The value `i` of `args`.
fn read(args: &[Result<V, Wrong>], i: usize) -> Result<&V, Wrong> {
    match args.get(i) {
        Some(Ok(v)) => Ok(v),
        Some(Err(e)) => Err(Arc::clone(e)),
        None => Ok(&V::Blank),
    }
}

/// What `XNPV` or `XIRR` gives, `other` where it finds no rate and is given a second value.
fn told_worth(found: Option<V>, args: &[Result<V, Wrong>], other: bool) -> Result<Gives, Wrong> {
    Ok(Gives::Value(match found {
        Some(v) => v,
        None if other => read(args, 1)?.clone(),
        None => no_rate()?,
    }))
}

impl Given<'_> {
    fn arg(&self, i: usize) -> Result<&V, Wrong> {
        read(self.args, i)
    }

    fn number(&self, i: usize) -> Result<f64, Wrong> {
        Ok(num(self.arg(i)?)?.unwrap_or(0.0))
    }

    fn table(&self, i: usize) -> Result<&Rowful, Wrong> {
        self.tables.get(i).map(Rc::as_ref).ok_or_else(no_table)
    }

    /// The values of the expression `k` in the rows of table `i`.
    fn made(&self, i: usize, k: usize) -> Result<&[V], Wrong> {
        self.table(i)?.made.get(k).map(Vec::as_slice).ok_or_else(no_table)
    }
}

fn no_table() -> Wrong {
    Wrong::new(Fail::dax("internal error in a function of whole tables"))
}

/// What a function gives.
pub(in super::super) enum Gives {
    Value(V),
    Rows(Vec<Vec<V>>),
}

type Function = dyn Fn(&mut Engine<'_, '_>, &Given) -> Result<Gives, Wrong>;

/// The numbers of the expressions of a table in its rows, one after the other as the function reads them, 0 for a blank.
pub(in super::super) struct Flat<'g> {
    pub(in super::super) cols: Vec<Cow<'g, [f64]>>,
    /// Which of them have a blank.
    pub(in super::super) blank: Vec<bool>,
}

/// What a function gives of numbers and of its values: asked on every thread.
type OfNumbers = dyn Fn(&Flat, &[Result<V, Wrong>]) -> Result<Gives, Wrong> + Send + Sync;

/// What a function gives of its values beside a table it was made for.
pub(in super::super) type OfValues = dyn Fn(&[Result<V, Wrong>]) -> Result<Gives, Wrong> + Send + Sync;

/// What a function makes of a table, from the numbers of its one expression, blanks left out: once for each table.
type OfTable = dyn Fn(Vec<f64>) -> Box<OfValues> + Send + Sync;

/// A function of whole tables and of values, asked once for each different set of them.
pub(in super::super) struct Over {
    pub(in super::super) tables: Vec<Whole>,
    pub(in super::super) args: Vec<X>,
    /// The columns of the table it gives.
    pub(in super::super) cols: Vec<TCol>,
    pub(in super::super) of: Rc<Function>,
    /// The same where the expressions of its one table are numbers: its rows are not held value by value.
    pub(in super::super) flat: Option<Box<OfNumbers>>,
    /// The same where none of its values is a text: many rows have one table.
    pub(in super::super) each: Option<Box<OfTable>>,
}

/// A side of a natural join.
pub(in super::super) struct Side {
    pub(in super::super) table: T,
    pub(in super::super) rows: Rows,
    /// The columns shared, in the same order on both sides.
    pub(in super::super) keys: Vec<X>,
    /// Those of them that its rows only lead to, which the join gives.
    pub(in super::super) led: Vec<X>,
}

/// A natural join.
pub(in super::super) struct Joined {
    pub(in super::super) left: Side,
    pub(in super::super) right: Side,
    /// The columns of the second side that it gives, and how many it gives in all.
    pub(in super::super) keep: Vec<usize>,
    pub(in super::super) width: usize,
    /// Those of them that what reads its rows leaves alone: they are not made (empty: all are).
    pub(in super::super) unread: Vec<bool>,
    /// A row of the first that has none of the second stays, with blanks.
    pub(in super::super) outer: bool,
}

/// What is left of the filters around a table.
#[derive(Clone)]
pub(in super::super) enum Only {
    /// Those on this column (`FILTERS`).
    On(ColId),
    /// Those on these columns and no other (`ALLEXCEPT` as a table).
    Within(Rc<HashSet<ColId>>),
    /// All but those on these columns alone (`ALLSELECTED` of several columns as a table: the others of their table).
    But(Rc<HashSet<ColId>>),
}

fn rows_of(eng: &mut Engine<'_, '_>, t: Result<Tab, Fail>) -> Result<Gives, Wrong> {
    Ok(Gives::Rows(eng.tab_values(&t?)?.to_vec()))
}

fn missing<R>() -> Out<R> {
    undone("a missing argument")
}

/// The value `v`, or the error it is wherever it is read.
fn told(v: Result<V, Fail>) -> Out<X> {
    match v {
        Ok(v) => Ok(X::Const(v)),
        Err(f) => {
            let e = carried(f)?;
            Ok(X::Fun(Arc::new(move |_| Err(Arc::clone(&e))), Vec::new()))
        }
    }
}

/// What a function of weeks says without a calendar.
pub(super) fn week_without_a_calendar(up: &str) -> Out<X> {
    told(dax_error(format!(
        "{up}() needs a calendar: week functions only work with calendar-based time intelligence"
    )))
}

/// Whether values of these two types compare without an error.
fn comparable(a: Option<DataType>, b: Option<DataType>) -> bool {
    let number = |t| {
        matches!(
            t,
            DataType::Int64 | DataType::Double | DataType::Decimal | DataType::DateTime
        )
    };
    match (a, b) {
        (Some(a), Some(b)) => a == b && a != DataType::Variant || number(a) && number(b),
        _ => false,
    }
}

impl Planner<'_, '_, '_> {
    fn scope_of<R>(&mut self, f: impl FnOnce(&mut Engine<'_, '_>, &Scope) -> R) -> R {
        let fc = FCtx::default();
        // (a variable's name is no word of a function, nor a table)
        let named = self.vars.iter().map(|(n, _)| (n.clone(), Bind::S(V::Blank)));
        let env: Env = named.collect();
        let scope = Scope {
            fc: &fc,
            rc: &[],
            env: &env,
        };
        f(self.eng, &scope)
    }

    /// A table that is an error wherever it is read.
    pub(super) fn failing(f: Fail, cols: Vec<TCol>) -> Out<(T, Shape)> {
        let e = carried(f)?;
        Ok(Self::over(Vec::new(), Vec::new(), cols, move |_, _| {
            Err(Arc::clone(&e))
        }))
    }

    /// [`Planner::failing`], the error of the table `e` told before.
    pub(super) fn failing_after(&mut self, e: &Expr, f: Fail) -> Out<(T, Shape)> {
        let own = carried(f)?;
        let (whole, _) = self.whole(e, &[])?;
        Ok(Self::over(vec![whole], Vec::new(), Vec::new(), move |_, _| {
            Err(Arc::clone(&own))
        }))
    }

    fn over(
        tables: Vec<Whole>,
        args: Vec<X>,
        cols: Vec<TCol>,
        of: impl Fn(&mut Engine<'_, '_>, &Given) -> Result<Gives, Wrong> + 'static,
    ) -> (T, Shape) {
        let shape = Shape {
            cols: cols.clone(),
            model: None,
        };
        let of = Rc::new(of);
        (
            T::Over(Box::new(Over {
                tables,
                args,
                cols,
                of,
                flat: None,
                each: None,
            })),
            shape,
        )
    }

    fn value_over(
        tables: Vec<Whole>,
        args: Vec<X>,
        of: impl Fn(&mut Engine<'_, '_>, &Given) -> Result<Gives, Wrong> + 'static,
    ) -> X {
        X::Over(Box::new(Over {
            tables,
            args,
            cols: Vec::new(),
            of: Rc::new(of),
            flat: None,
            each: None,
        }))
    }

    /// The table `e` whole, with the values of `made` in its rows.
    fn whole(&mut self, e: &Expr, made: &[&Expr]) -> Out<(Whole, Shape)> {
        let (table, shape) = self.table(e)?;
        let (rows, made) = self.within(&shape, |p| made.iter().map(|e| p.scalar(e)).collect())?;
        let cols = shape.cols.clone();
        Ok((
            Whole {
                table,
                rows,
                cols,
                made,
            },
            shape,
        ))
    }

    /// Whether `value` is made of constants alone, compared as a column stores its texts.
    fn constant(&self, value: &Expr) -> bool {
        let held = self.vars.iter().map(|(n, v)| match v {
            Var::Const(v, true) => (n.clone(), Bind::S(v.clone())),
            _ => (n.clone(), Bind::C(V::Blank)),
        });
        match value {
            Expr::Name { name, .. } => matches!(self.var(name), Some(Var::Const(_, true))),
            other => !reads_data(other, &held.collect(), 0),
        }
    }

    /// `x`, computed here and read inside other rows: itself when it is one value, else a variable added to `held`.
    fn beside(&mut self, x: X, held: &mut Vec<(Slot, Bound)>) -> X {
        if matches!(x, X::Const(_) | X::Slot(_)) {
            return x;
        }
        let slot = self.fresh();
        held.push((slot, Bound::X(x)));
        X::Slot(slot)
    }

    /// Whether a column of the rows `rows` is, strictly, the value `v`. `stored`: as the column stores its texts; `quiet`: what
    /// does not compare is not the same.
    fn is_value(
        &self,
        at: X,
        v: X,
        stored: bool,
        (types, quiet): ((Option<DataType>, Option<DataType>), bool),
    ) -> Out<X> {
        let Some(same) = comparison("==", stored, &self.known) else {
            return undone("an operator");
        };
        if quiet && !comparable(types.0, types.1) {
            let same: Kernel = Arc::new(move |v| Ok(same(v).unwrap_or(V::Bool(false))));
            return Ok(X::Fun(same, vec![at, v]));
        }
        Ok(X::Cmp("==", same, Box::new([at, v])))
    }

    /// Whether a row of `t` has the values `want` at their places (`stored`: a constant is compared as the column of the model
    /// stores its texts).
    fn holds(&mut self, (t, shape): (T, Shape), want: &[(usize, &Expr, bool)], quiet: bool) -> Out<X> {
        let mut held = Vec::new();
        let rows = self.fresh();
        let mut tests = Vec::with_capacity(want.len());
        for (i, e, stored) in want {
            let ty = self.type_of(e);
            let v = self.scalar(e)?;
            let v = self.beside(v, &mut held);
            let c = shape.cols.get(*i);
            let own = c.and_then(|c| c.ty.or_else(|| c.lin.and_then(|l| self.eng.col_type(l))));
            tests.push(self.is_value(X::Row(rows, *i), v, *stored, ((own, ty), quiet))?);
        }
        let Some(not) = unary("NOT") else {
            return undone("an operator");
        };
        self.iterated.push((rows, shape));
        let none = X::Empty(Box::new(T::Filter(Box::new(t), rows, tests)));
        let x = X::Fun(not, vec![none]);
        Ok(match held.is_empty() {
            true => x,
            false => X::Let(held, Box::new(x)),
        })
    }

    fn contains(&mut self, args: &[Option<Expr>]) -> Out<X> {
        let Some(of) = arg(args, 0) else { return missing() };
        let (t, shape) = self.table(of)?;
        let mut want = Vec::new();
        for pair in args.get(1..).unwrap_or_default().chunks(2) {
            let (
                Some(
                    c @ Expr::Column {
                        table,
                        name,
                        variation: None,
                        ..
                    },
                ),
                Some(e),
            ) = (arg(pair, 0), arg(pair, 1))
            else {
                return undone("CONTAINS of something other than columns and values");
            };
            let Some(i) = self.column_in(&shape, table.as_deref(), name) else {
                if self.model_column(c).is_none() {
                    return undone("CONTAINS of an unknown column");
                }
                return told(unsupported("CONTAINS() of a column that is not in the table"));
            };
            let lin = shape.cols.get(i).and_then(|c| c.lin);
            let stored = lin.is_some_and(|c| self.eng.imported_col(c)) && self.constant(e);
            want.push((i, e, stored));
        }
        self.holds((t, shape), &want, true)
    }

    fn contains_row(&mut self, args: &[Option<Expr>]) -> Out<X> {
        let Some(of) = arg(args, 0) else { return missing() };
        let (t, shape) = self.table(of)?;
        let want: Vec<&Expr> = args.iter().skip(1).flatten().collect();
        if want.len() != shape.cols.len() {
            return undone("CONTAINSROW of values of another width");
        }
        let mut all = Vec::with_capacity(want.len());
        for (i, e) in want.into_iter().enumerate() {
            let lin = shape.cols.get(i).and_then(|c| c.lin);
            let stored = lin.is_some_and(|c| self.eng.imported_col(c)) && self.constant(e);
            all.push((i, e, stored));
        }
        self.holds((t, shape), &all, true)
    }

    /// `(a, b) IN table` where some of the values are constant: these are compared with a stored column as it holds its texts.
    pub(super) fn among_rows(&mut self, items: &[Expr], rhs: &Expr) -> Out<X> {
        let (t, shape) = self.table(rhs)?;
        if shape.cols.len() != items.len() {
            return super::widths();
        }
        let mut stored = true;
        for (i, item) in items.iter().enumerate() {
            let lin = shape.cols.get(i).and_then(|c| c.lin);
            stored &= lin.is_some_and(|c| self.eng.imported_col(c)) && self.constant(item);
        }
        let want: Vec<(usize, &Expr, bool)> = items.iter().enumerate().map(|(i, e)| (i, e, stored)).collect();
        self.holds((t, shape), &want, false)
    }

    /// Every row of the table `t` whatever filters, without the one unmatched rows lead to.
    fn every_row(&self, t: TabId) -> (T, Shape) {
        (T::Fixed("ALLNOBLANKROW", Every::Rows(t)), self.model_shape(t))
    }

    fn looked_up(&mut self, args: &[Option<Expr>]) -> Out<X> {
        let Some(of) = arg(args, 0) else { return missing() };
        let Some(c) = self.model_column(of) else {
            return undone("LOOKUPVALUE of something other than a column");
        };
        let home = self.eng.col_table(c)?;
        let (mut all, shape) = self.every_row(home);
        // (a `CALCULATE` around, of another measure perhaps, may turn a relationship)
        let turned = self.eng.query_turns || self.eng.measure_facts().turns;
        let removed = match turned {
            true => (self.eng.lookup_removes_later(home, of.span()))
                .into_iter()
                .collect(),
            false => self.eng.lookup_removes(&FCtx::default(), home, of.span()),
        };
        if !removed.is_empty() {
            let mut calc = Calc::default();
            calc.same.extend(removed.into_iter().map(Same::modifier));
            let (calc, t) = self.calculated(calc, |_| Ok(T::Model(home, false)))?;
            all = T::Calc(Rc::new(calc), Box::new(t));
        }
        let place = |c: ColId| shape.cols.iter().position(|x| x.lin == Some(c));
        let (Some(own), pairs) = (place(c), args.len().saturating_sub(1) / 2) else {
            return undone("LOOKUPVALUE of something other than a column");
        };
        let rows = self.fresh();
        self.iterated.push((rows, shape.clone()));
        let (mut held, mut tests) = (Vec::new(), Vec::new());
        for pair in args.get(1..).unwrap_or_default().chunks(2).take(pairs) {
            let (Some(s), Some(e)) = (arg(pair, 0), arg(pair, 1)) else {
                return missing();
            };
            let Some(s) = self.model_column(s) else {
                return undone("LOOKUPVALUE by something other than a column");
            };
            let Some(i) = place(s) else {
                return told(unsupported("LOOKUPVALUE() with a search column of another table"));
            };
            let stored = self.eng.imported_col(s) && self.constant(e);
            let types = (self.eng.col_type(s), self.type_of(e));
            let v = self.scalar(e)?;
            let v = self.beside(v, &mut held);
            tests.push(self.is_value(X::Row(rows, i), v, stored, (types, false))?);
        }
        let other = args
            .len()
            .is_multiple_of(2)
            .then(|| args.last().and_then(Option::as_ref))
            .flatten();
        let made = self.fresh();
        self.iterated.push((made, shape));
        let t = T::Filter(Box::new(all), rows, tests);
        let t = T::Select(Box::new(t), made, false, vec![X::Row(made, own)]);
        let t = Box::new(T::Distinct(Box::new(t)));
        self.given = None;
        let x = match other {
            // (of one type: that of the column and of what stands for no row)
            Some(e) => {
                let own = self.eng.col_type(c);
                let e = self.last_of("LOOKUPVALUE", &[of, e], &[own])?;
                let x = X::Lone(t, Box::new(e));
                match own.zip(self.given.flatten()) {
                    Some((own, to)) => self.turned_into(x, own, to),
                    None => x,
                }
            }
            None => X::Sole(t),
        };
        Ok(match held.is_empty() {
            true => x,
            false => X::Let(held, Box::new(x)),
        })
    }

    /// `RANK.EQ`: the place of a value among those of the column, where it is among them.
    fn rank_eq(&mut self, args: &[Option<Expr>]) -> Out<X> {
        let (Some(v), Some(of)) = (arg(args, 0), arg(args, 1)) else {
            return missing();
        };
        let Some(col) = self.model_column(of) else {
            return undone("RANK.EQ in something other than a column");
        };
        let value = self.scalar(v)?;
        let asc = match arg(args, 2) {
            None => X::Const(V::Bool(false)),
            Some(e) => match keyword(e).as_deref() {
                Some("ASC") => X::Const(V::Bool(true)),
                Some("DESC") => X::Const(V::Bool(false)),
                _ => self.scalar(e)?,
            },
        };
        Ok(X::Stands(Box::new(Stands { col, value, asc })))
    }

    /// `AVERAGEA`, `MAXA` and `MINA`: of numbers the aggregation of the column, else that of the number each value counts for.
    fn of_every_value(&mut self, up: &str, args: &[Option<Expr>]) -> Out<X> {
        let Some(c) = arg(args, 0).map(|e| self.model_column(e)) else {
            return missing();
        };
        let Some(c) = c else {
            return undone("a statistic of something other than a column");
        };
        let home = self.eng.col_table(c)?;
        let Some(at) = self.eng.value_cols(home).iter().position(|x| *x == c) else {
            return undone("a statistic of something other than a column");
        };
        let number: Kernel = Arc::new(|v| {
            Ok(match v.get(0)? {
                V::Text(_) => V::Num(0.0),
                V::Bool(b) => V::Num(f64::from(u8::from(*b))),
                V::Blank => V::Blank,
                V::Whole(n) => V::Whole(*n),
                v => num(v)?.map_or(V::Blank, V::Num),
            })
        });
        let (agg, how) = match up {
            "AVERAGEA" => (Agg::Avg, "AVERAGEX"),
            "MAXA" => (Agg::Max, "MAXX"),
            _ => (Agg::Min, "MINX"),
        };
        let d = self.eng.col(c)?;
        // (an average of amounts is rounded as one, this one is not)
        if d.only_numbers() && (agg != Agg::Avg || !d.kinds().0) {
            return Ok(X::Fun(number, vec![X::Agg(agg, c)]));
        }
        let rows = self.fresh();
        if d.kinds().2 {
            self.whole.insert(rows);
        }
        let body = X::Fun(number, vec![X::Row(rows, at)]);
        Ok(X::Iter(
            how,
            Box::new(T::Model(home, false)),
            rows,
            Box::new(body),
        ))
    }

    /// `EARLIER` and `EARLIEST`, the value of a column in a row further out.
    pub(super) fn earlier(&mut self, up: &str, args: &[Option<Expr>]) -> Out<X> {
        let Some(
            e @ Expr::Column {
                table,
                name,
                variation: None,
                ..
            },
        ) = arg(args, 0)
        else {
            return told(unsupported(format!("{up}() of something other than a column")));
        };
        let n = match arg(args, 1) {
            None => 1.0,
            Some(x) => match self.scalar(x)? {
                X::Const(v) => match num(&v) {
                    Ok(x) => x.unwrap_or(0.0),
                    Err(f) => return told(Err(f)),
                },
                _ => return undone("EARLIER by a number of rows that is not constant"),
            },
        };
        if n < 1.0 || n.fract() != 0.0 {
            return told(dax_error(format!(
                "{up}(): the number of passes is a whole number from 1"
            )));
        }
        let held = self.holding(table.as_deref(), name);
        let label = super::super::super::expr_label(e);
        let at = |k: usize| match held.get(k) {
            Some((rows, i, _)) => Ok(X::Row(*rows, *i)),
            None => undone("a row that is not there"),
        };
        match (up, held.len()) {
            (_, 0) => told(dax_error(format!("{up}(): no row context holds {label}"))),
            (_, 1) if self.contexts.len() > 1 => told(unsupported(format!(
                "{up}() where one row context only holds {label}: the reference does not say whether \
                 those of other tables count"
            ))),
            ("EARLIEST", k) if k > 2 => told(unsupported(format!(
                "EARLIEST() where {k} row contexts hold {label}: the reference does not say which one it \
                 reads; EARLIER({label}, n) does"
            ))),
            ("EARLIEST", 2) => at(1),
            (_, k) if k as f64 > n => at(n as usize),
            _ => told(dax_error(format!(
                "{up}(): there is no row context that far out for {label}"
            ))),
        }
    }

    fn path(&mut self, args: &[Option<Expr>]) -> Out<X> {
        let (Some(id), Some(parent)) = (arg(args, 0), arg(args, 1)) else {
            return missing();
        };
        let (Some(c), Some(above)) = (self.model_column(id), self.model_column(parent)) else {
            return undone("PATH of something other than columns");
        };
        if let Err(f) = self.eng.path_table(c, above) {
            return told(Err(f));
        }
        let own = self.scalar(id)?;
        let shown = Whole {
            table: T::Values(c, true),
            rows: self.fresh(),
            cols: vec![TCol::of(c)],
            made: Vec::new(),
        };
        Ok(Self::value_over(vec![shown], vec![own], move |eng, g| {
            let Tab::Tuples { rows, .. } = &g.table(0)?.tab else {
                return Err(no_table());
            };
            let mut seen = HashSet::with_capacity(rows.len());
            for r in rows.iter() {
                seen.extend(eng.code_of(c, r.first().unwrap_or(&V::Blank))?);
            }
            let v = eng.path_to((c, above), g.arg(0)?, |code| seen.contains(&code))?;
            Ok(Gives::Value(v))
        }))
    }

    /// `XNPV` and `XIRR`.
    fn cash_flows(&mut self, up: &str, args: &[Option<Expr>]) -> Out<X> {
        let (Some(of), Some(paid), Some(days)) = (arg(args, 0), arg(args, 1), arg(args, 2)) else {
            return missing();
        };
        let (table, _) = self.whole(of, &[paid, days])?;
        let more = [arg(args, 3), arg(args, 4)];
        let given = more.map(|x| x.is_some());
        let args = self.scalars(&more.map(|x| x.cloned()))?;
        let up = up.to_string();
        let own = up.clone();
        let mut x = Self::value_over(vec![table], args, move |_, g| {
            let guess = match given {
                [true, _] => Some(g.arg(0)?),
                _ => None,
            };
            told_worth(
                flows_worth(&own, g.made(0, 0)?, g.made(0, 1)?, guess)?,
                g.args,
                given[1],
            )
        });
        if let X::Over(o) = &mut x {
            o.flat = Some(Box::new(move |t, args| {
                let [paid, days] = t.cols.as_slice() else {
                    return Err(no_table());
                };
                if t.blank.get(1) == Some(&true) {
                    no_day::<()>(&up)?;
                }
                let guess = match given {
                    [true, _] => Some(read(args, 0)?),
                    _ => None,
                };
                let flows: Vec<Flow> = days.iter().copied().zip(paid.iter().copied()).collect();
                told_worth(worth(&up, &flows, guess)?, args, given[1])
            }));
        }
        Ok(x)
    }

    /// Scalar functions that are none of the plan's operators; `None`: it is not one of them.
    pub(super) fn more_scalar(&mut self, up: &str, args: &[Option<Expr>]) -> Out<Option<X>> {
        Ok(Some(match up {
            // (the trace event it makes elsewhere is of no use here)
            "IGNORE" | "EVALUATEANDLOG" => match arg(args, 0) {
                Some(x) if !self.is_table(x) => self.scalar(x)?,
                _ => return Ok(None),
            },
            _ if of_session(up) && args.is_empty() => told(self.eng.session_value(up))?,
            "NAMEOF" => {
                let v = self.scope_of(|eng, s| eng.nameof(args, s));
                told(v)?
            }
            "RAND" => X::Random,
            "RANDBETWEEN" => {
                let (Some(low), Some(high)) = (arg(args, 0), arg(args, 1)) else {
                    return missing();
                };
                let of: Kernel = Arc::new(|v| {
                    let of = |i: usize| Ok::<f64, Wrong>(num(v.get(i)?)?.unwrap_or(0.0));
                    Ok(random_between(of(0)?, of(1)?, of(2)?)?)
                });
                X::Fun(of, vec![self.scalar(low)?, self.scalar(high)?, X::Random])
            }
            "PATH" => self.path(args)?,
            "CONTAINS" => self.contains(args)?,
            "CONTAINSROW" => self.contains_row(args)?,
            "LOOKUPVALUE" => self.looked_up(args)?,
            "RANK.EQ" => self.rank_eq(args)?,
            "AVERAGEA" | "MAXA" | "MINA" => self.of_every_value(up, args)?,
            "XNPV" | "XIRR" => self.cash_flows(up, args)?,
            "TOCSV" | "TOJSON" => {
                let Some(of) = arg(args, 0) else { return missing() };
                let (table, _) = self.whole(of, &[])?;
                let given = [1, 2, 3].map(|i| arg(args, i).is_some());
                let more = [1, 2, 3].map(|i| arg(args, i).cloned());
                let (args, up) = (self.scalars(&more)?, up.to_string());
                Self::value_over(vec![table], args, move |eng, g| {
                    let mut with = Vec::with_capacity(3);
                    for (i, there) in given.into_iter().enumerate() {
                        with.push(match there {
                            true => Some(g.arg(i)?.clone()),
                            false => None,
                        });
                    }
                    Ok(Gives::Value(eng.text_of_table(&up, &g.table(0)?.tab, &with)?))
                })
            }
            "NETWORKDAYS" => {
                let (Some(from), Some(to)) = (arg(args, 0), arg(args, 1)) else {
                    return missing();
                };
                let mut tables = Vec::new();
                if let Some(of) = arg(args, 3) {
                    let (mut t, shape) = self.whole(of, &[])?;
                    if shape.cols.len() == 1 {
                        t.made.push(X::Row(t.rows, 0));
                    }
                    if shape.cols.len() > 1 {
                        let why = "NETWORKDAYS(): the holidays must be a table of one column";
                        return told(dax_error(why)).map(Some);
                    }
                    tables.push(t);
                }
                let mut xs = vec![self.scalar(from)?, self.scalar(to)?];
                let coded = arg(args, 2).is_some();
                xs.extend(arg(args, 2).map(|x| self.scalar(x)).transpose()?);
                let mut x = Self::value_over(tables, xs, move |eng, g| {
                    let code = if coded { g.number(2)? } else { 1.0 };
                    let closed = match g.tables.first() {
                        Some(t) => eng.tab_values(&t.tab)?.to_vec(),
                        None => Vec::new(),
                    };
                    Ok(Gives::Value(eng.working_days(
                        [g.arg(0)?, g.arg(1)?],
                        code,
                        &closed,
                    )?))
                });
                if let X::Over(o) = &mut x {
                    o.each = Some(Box::new(move |days| {
                        let closed = Closed::of(days);
                        Box::new(move |args| {
                            let code = match coded {
                                true => num(read(args, 2)?)?.unwrap_or(0.0),
                                false => 1.0,
                            };
                            let days = [read(args, 0)?, read(args, 1)?];
                            Ok(Gives::Value(closed.between(days, code)?))
                        })
                    }));
                }
                x
            }
            "HASONEFILTER" => {
                let Some(c) = arg(args, 0).and_then(|c| self.model_column(c)) else {
                    return undone("HASONEFILTER of something other than a column");
                };
                let one = X::One(Box::new(T::Under(Only::On(c), Box::new(T::Values(c, true)))));
                X::If(Box::new([
                    X::Filtered(HashSet::from([c])),
                    one,
                    X::Const(V::Bool(false)),
                ]))
            }
            "ISCROSSFILTERED" => {
                let t = match arg(args, 0) {
                    Some(Expr::Name { name, .. }) => self.eng.table_id(name),
                    Some(c) => match self.model_column(c) {
                        Some(c) => Some(self.eng.col_table(c)?),
                        None => None,
                    },
                    None => None,
                };
                match t {
                    Some(t) => X::Crossed(t),
                    None => {
                        return undone("ISCROSSFILTERED of something other than a table or a column");
                    }
                }
            }
            _ => return Ok(None),
        }))
    }

    // --- tables ------------------------------------------------------------------------------

    /// The table of a whole one's columns.
    fn picked(
        whole: Whole,
        args: Vec<X>,
        of: impl Fn(&mut Engine<'_, '_>, &Given) -> Result<Tab, Wrong> + 'static,
    ) -> (T, Shape) {
        let cols = whole.cols.clone();
        Self::over(vec![whole], args, cols, move |eng, g| {
            let t = of(eng, g)?;
            Ok(Gives::Rows(eng.tab_values(&t)?.to_vec()))
        })
    }

    /// The columns that the rows of a table lead to, its own apart.
    fn reached_from(&self, shape: &Shape) -> Vec<ColId> {
        let Some(t) = shape.model else { return Vec::new() };
        let own: HashSet<ColId> = self.eng.table_cols(t).into_iter().collect();
        let number = |c: &ColId| self.eng.cols.get(*c).is_some_and(|i| i.row_number);
        let all = self.eng.expanded_cols(t).into_iter();
        let mut far: Vec<ColId> = all.filter(|c| !own.contains(c) && !number(c)).collect();
        far.sort_unstable();
        far
    }

    fn natural_join(&mut self, up: &str, args: &[Option<Expr>]) -> Out<(T, Shape)> {
        let (Some(a), Some(b)) = (arg(args, 0), arg(args, 1)) else {
            return missing();
        };
        let ((left, own), (right, other)) = (self.table(a)?, self.table(b)?);
        let (lfar, rfar) = (self.reached_from(&own), self.reached_from(&other));
        let by = match Shared::of(up, (&own.cols, &lfar), (&other.cols, &rfar)) {
            Ok(by) => by,
            // (an error of a side is told before that of the join)
            Err(f) => {
                let e = carried(f)?;
                let mut whole = |table: T, cols: Vec<TCol>| Whole {
                    table,
                    rows: self.fresh(),
                    cols,
                    made: Vec::new(),
                };
                let cols = own.cols.clone();
                let sides = vec![whole(left, own.cols), whole(right, other.cols)];
                return Ok(Self::over(sides, Vec::new(), cols, move |_, _| {
                    Err(Arc::clone(&e))
                }));
            }
        };
        let mut side = |table: T, shape: &Shape, led: &[ColId]| {
            let rows = self.rows_like(shape);
            let key = |at: Result<usize, ColId>| match at {
                Ok(i) => X::Row(rows, i),
                Err(c) => X::Related(rows, c),
            };
            Side {
                table,
                rows,
                keys: by.places(&shape.cols).into_iter().map(key).collect(),
                led: led.iter().map(|c| X::Related(rows, *c)).collect(),
            }
        };
        let (left, right) = (side(left, &own, &by.extra), side(right, &other, &[]));
        let shape = Shape {
            cols: by.cols,
            model: None,
        };
        let joined = Joined {
            left,
            right,
            keep: by.rkeep,
            width: shape.cols.len(),
            unread: Vec::new(),
            outer: up == "NATURALLEFTOUTERJOIN",
        };
        Ok((T::Joined(Box::new(joined)), shape))
    }

    fn line(&mut self, up: &str, args: &[Option<Expr>]) -> Out<(T, Shape)> {
        let over = up == "LINESTX";
        let mut exprs: Vec<&Expr> = args.iter().skip(usize::from(over)).flatten().collect();
        let mut through = Through::Anywhere;
        if let Some(last) = exprs.last().copied()
            && exprs.len() > 2
            && let Some(free) = constant_flag(last)
        {
            exprs.pop();
            through = Through::of(free);
        }
        if exprs.len() < 2 {
            let f = Fail::dax(format!("{up}() needs the values of y and of an x"));
            return Self::failing(f, Vec::new());
        }
        let cols = fitted_cols(exprs.len().saturating_sub(1), through);
        let whole = if over {
            let Some(of) = arg(args, 0) else { return missing() };
            self.whole(of, &exprs)?.0
        } else {
            let Some(c) = exprs.first().and_then(|y| self.model_column(y)) else {
                return undone("LINEST of something other than columns");
            };
            let t = self.eng.col_table(c)?;
            for x in &exprs {
                let Some(c) = self.model_column(x) else {
                    return undone("LINEST of something other than columns");
                };
                if self.eng.col_table(c)? != t {
                    return Self::failing(Fail::dax("LINEST() takes columns of one table"), cols);
                }
            }
            let shape = self.model_shape(t);
            let (rows, made) = self.within(&shape, |p| exprs.iter().map(|e| p.scalar(e)).collect())?;
            Whole {
                table: T::Model(t, false),
                rows,
                cols: shape.cols,
                made,
            }
        };
        let up = up.to_string();
        let own = up.clone();
        let (mut t, shape) = Self::over(vec![whole], Vec::new(), cols, move |eng, g| {
            let t = g.table(0)?;
            let made = eng.fitted(&own, &t.made, t.tab.len(), through);
            rows_of(eng, made)
        });
        if let T::Over(o) = &mut t {
            o.flat = Some(Box::new(move |t, _| {
                // (an ordinate left blank is 0 in the numbers)
                let counted = usize::from(blank_is_0(&up));
                if t.blank.iter().skip(counted).any(|b| *b) {
                    no_value::<()>(&up)?;
                }
                let n = t.cols.first().map_or(0, |y| y.len());
                let row = fitted_row(&up, &t.cols, n, through)?;
                Ok(Gives::Rows(vec![row.into_iter().map(V::Num).collect()]))
            }));
        }
        Ok((t, shape))
    }

    /// `TOPNSKIP`.
    fn page(&mut self, args: &[Option<Expr>]) -> Out<(T, Shape)> {
        let (mut args, mut ties) = (args, None);
        if args.len() > 3
            && let Some(Some(a @ Expr::Name { name, .. })) = args.last()
            && self.eng.table_id(name).is_none()
            && !self.names_a_variable(name)
        {
            ties = match keyword(a).as_deref() {
                Some("SKIP") => Some(false),
                Some("DENSE") => Some(true),
                _ => None,
            };
            if ties.is_some() {
                args = args.get(..args.len().saturating_sub(1)).unwrap_or_default();
            }
        }
        let (Some(take), Some(skip), Some(source)) = (arg(args, 0), arg(args, 1), arg(args, 2)) else {
            return missing();
        };
        let (take, skip) = (self.scalar(take)?, self.scalar(skip)?);
        let given = Engine::order_args(args, 3, true);
        let (table, shape) = self.table(source)?;
        let (rows, made) = self.within(&shape, |p| {
            given.iter().map(|(e, _)| p.scalar(e)).collect::<Out<Vec<X>>>()
        })?;
        let mut tied = ties == Some(true);
        for (e, _) in &given {
            tied |= match e {
                Expr::Column {
                    table,
                    name,
                    variation: None,
                    ..
                } => self.eng.measure_def(table.as_deref(), name).is_some(),
                _ => true,
            };
        }
        let keys = made
            .into_iter()
            .zip(given.iter().map(|(_, desc)| *desc))
            .collect();
        let paged = Paged {
            take,
            skip,
            table,
            rows,
            keys,
            tied,
            exact: false,
        };
        Ok((T::Page(Box::new(paged)), shape))
    }

    /// `SAMPLE`.
    fn sample(&mut self, args: &[Option<Expr>]) -> Out<(T, Shape)> {
        let (Some(n), Some(source)) = (arg(args, 0), arg(args, 1)) else {
            return missing();
        };
        let counts = vec![self.scalar(n)?];
        let keys = Engine::order_args(args, 2, false);
        let dirs: Vec<(bool, bool)> = keys.iter().map(|(_, desc)| (*desc, false)).collect();
        let exprs: Vec<&Expr> = keys.iter().map(|(e, _)| *e).collect();
        let (whole, _) = self.whole(source, &exprs)?;
        if dirs.is_empty() {
            let f = Fail::dax("SAMPLE() needs at least 3 arguments: an order key");
            return Self::failing(f, whole.cols);
        }
        Ok(Self::picked(whole, counts, move |eng, g| {
            let t = g.table(0)?;
            let mut order: Vec<usize> = (0..t.tab.len()).collect();
            let key = |r: usize, k: usize| t.made.get(k).and_then(|v| v.get(r)).unwrap_or(&V::Blank);
            sort_rows(eng.lang, &mut order, &dirs, &key);
            let n = count(num(g.arg(0)?)?);
            Ok(super::super::super::subset(&t.tab, &sampled(n, order)))
        }))
    }

    fn with_index(&mut self, args: &[Option<Expr>]) -> Out<(T, Shape)> {
        let (Some(a), Some(name), Some(b)) = (arg(args, 0), arg(args, 1), arg(args, 2)) else {
            return missing();
        };
        let Expr::Str { value: name, .. } = name else {
            return undone("SUBSTITUTEWITHINDEX without the name of its column");
        };
        let keys = Engine::order_args(args, 3, true);
        let dirs: Vec<(bool, bool)> = keys.iter().map(|(_, desc)| (*desc, false)).collect();
        let exprs: Vec<&Expr> = keys.iter().map(|(e, _)| *e).collect();
        let ((left, _), (right, _)) = (self.whole(a, &[])?, self.whole(b, &exprs)?);
        let cols = self.eng.shared_columns(&left.cols, &right.cols);
        let made = cols.and_then(|by| Ok((self.eng.indexed_cols(&left.cols, &by, name)?, by)));
        let (cols, by) = match made {
            Ok(made) => made,
            Err(f) => return Self::failing(f, left.cols),
        };
        Ok(Self::over(vec![left, right], Vec::new(), cols, move |eng, g| {
            let (l, r) = (g.table(0)?, g.table(1)?);
            let mut order: Vec<usize> = (0..r.tab.len()).collect();
            let key = |row: usize, k: usize| r.made.get(k).and_then(|v| v.get(row)).unwrap_or(&V::Blank);
            if !dirs.is_empty() {
                sort_rows(eng.lang, &mut order, &dirs, &key);
            }
            let (left, right) = (eng.tab_values(&l.tab)?, eng.tab_values(&r.tab)?);
            Ok(Gives::Rows(eng.indexed(&left, (&right, &order), &by)))
        }))
    }

    /// `ADDMISSINGITEMS`: a table with the combinations that must be there and are not, each level's listed by the grouping
    /// that lists them.
    fn completed(&mut self, args: &[Option<Expr>]) -> Out<(T, Shape)> {
        let (of, table) = match self.scope_of(|eng, s| eng.missing_of(args, s)) {
            Ok(of) => of,
            Err(f) => return Self::failing(f, Vec::new()),
        };
        let (t, shape) = self.table(table)?;
        let stages = match self.eng.missing_stages(&of, &shape.cols) {
            Ok(Some(stages)) => stages,
            Ok(None) => return Ok((t, shape)),
            Err(f) => return Self::failing(f, shape.cols),
        };
        let (cols, width) = (shape.cols.clone(), shape.cols.len());
        let slot = self.fresh();
        let mut all = vec![T::Slot(slot)];
        for s in &stages.of {
            // the rows of this level, by their flags
            let rows = self.rows_like(&shape);
            let flags = stages
                .at_flag
                .iter()
                .map(|i| X::Row(rows, *i))
                .collect::<Vec<_>>();
            let want = s.flags.clone();
            let level: Kernel = Arc::new(move |v| {
                for (i, want) in want.iter().enumerate() {
                    let v = v.get(i)?;
                    if (!v.is_blank() && truth(v)?) != *want {
                        return Ok(V::Bool(false));
                    }
                }
                Ok(V::Bool(true))
            });
            let own = match flags.is_empty() {
                true => T::Slot(slot),
                false => T::Filter(Box::new(T::Slot(slot)), rows, vec![X::Fun(level, flags)]),
            };
            let rows = self.rows_like(&shape);
            let there = s.at.iter().map(|i| X::Row(rows, *i)).collect();
            let there = T::Select(Box::new(own), rows, false, there);
            // the combinations of the level that none of them has
            let (domain, of) = self.cells(&s.domain)?;
            let rows = self.rows_like(&of);
            let listed = (0..s.at.len()).map(|k| X::Row(rows, k)).collect();
            let listed = T::Select(Box::new(domain), rows, false, listed);
            let made = vec![false; s.at.len()];
            let missing = T::Set(SetOf::Without, vec![listed, there], made);
            let missing = T::Distinct(Box::new(missing));
            let found = Shape {
                cols: s.at.iter().filter_map(|i| cols.get(*i).cloned()).collect(),
                model: None,
            };
            let rows = self.rows_like(&found);
            let value = |i: usize| match s.at.iter().position(|at| *at == i) {
                Some(k) => X::Row(rows, k),
                None => X::Const(match stages.at_flag.iter().position(|at| *at == i) {
                    Some(k) => V::Bool(s.flags.get(k) == Some(&true)),
                    None => V::Blank,
                }),
            };
            let whole = (0..width).map(value).collect();
            all.push(T::Select(Box::new(missing), rows, false, whole));
        }
        let all = T::Set(SetOf::Union, all, vec![false; width]);
        let held = vec![(slot, Bound::T(Rc::new(t)))];
        Ok((T::Let(held, Box::new(all)), Shape { cols, model: None }))
    }

    /// The number of the rows of a table of these columns.
    fn rows_like(&mut self, shape: &Shape) -> Rows {
        let rows = self.fresh();
        self.iterated.push((rows, shape.clone()));
        rows
    }

    /// The rows of `rows` whose values are not all constant.
    fn listed_rows(&mut self, rows: &[Expr]) -> Out<(T, Shape)> {
        let width = match rows.first() {
            Some(Expr::Tuple { items, .. }) => items.len(),
            _ => 1,
        };
        let cols = self.eng.ctor_cols(rows, width, 0);
        let mut xs = Vec::new();
        for r in rows {
            let items = match r {
                Expr::Tuple { items, .. } => items.as_slice(),
                other => std::slice::from_ref(other),
            };
            if items.len() != width {
                return Self::failing(Fail::dax("table constructor rows of different widths"), cols);
            }
            for (e, c) in items.iter().zip(&cols) {
                let x = self.scalar(e)?;
                xs.push(match self.eng.static_type(e, 0).zip(c.ty) {
                    Some((own, to)) => self.put_in_a_column(x, own, to),
                    None => x,
                });
            }
        }
        let texts: Vec<bool> = cols.iter().map(|c| c.ty == Some(DataType::String)).collect();
        let n = rows.len();
        Ok(Self::over(Vec::new(), xs, cols, move |eng, g| {
            let mut out = Vec::with_capacity(n);
            for r in (0..n).looking() {
                let at = |i: usize| g.arg(r.saturating_mul(width).saturating_add(i));
                let mut row = Vec::with_capacity(width);
                for (i, text) in texts.iter().enumerate() {
                    row.push(match at(i)? {
                        v @ (V::Blank | V::Text(_)) => v.clone(),
                        v if *text => V::Text(super::super::super::text_of(v)),
                        v => v.clone(),
                    });
                }
                out.push(row);
            }
            let keys = eng.text_keys();
            for (i, _) in texts.iter().enumerate().filter(|(_, text)| **text) {
                super::super::super::one_spelling(&mut out, i, &keys);
            }
            Ok(Gives::Rows(out))
        }))
    }

    /// A list of rows that is not constant.
    pub(super) fn constructed(&mut self, rows: &[Expr]) -> Out<(T, Shape)> {
        self.listed_rows(rows)
    }

    /// The rows of a calendar's table that a function of dates starts from: those the filters show, the rows around being filters.
    fn days_of(&mut self, up: &str, cal: &Calendar, at: &Expr) -> Out<Whole> {
        let mut calc = Calc::default();
        let unread = self.eng.cal_unread(up, cal);
        if !unread.is_empty() {
            calc.same.push(Same::modifier(self.eng.freed(&unread, at.span())));
        }
        let home = cal.table;
        let (calc, t) = self.calculated(calc, |_| Ok(T::Model(home, false)))?;
        Ok(Whole {
            table: T::Calc(Rc::new(calc), Box::new(t)),
            rows: self.fresh(),
            cols: self.model_shape(home).cols,
            made: Vec::new(),
        })
    }

    /// A function of dates over a calendar of the model.
    pub(super) fn over_calendar(
        &mut self,
        up: &str,
        cal: Calendar,
        args: &[Option<Expr>],
    ) -> Out<(T, Shape)> {
        let Some(at) = arg(args, 0) else { return missing() };
        let mut tables = Vec::new();
        if cal_reads(up) {
            tables.push(self.days_of(up, &cal, at)?);
        }
        let mut xs = Vec::new();
        for i in 1..3 {
            xs.push(match arg(args, i) {
                Some(e) if cal_value(up, i) => self.scalar(e)?,
                _ => X::Const(V::Blank),
            });
        }
        let cols = cal.given(up).into_iter().map(TCol::of).collect();
        let (up, args) = (up.to_string(), args.to_vec());
        Ok(Self::over(tables, xs, cols, move |eng, g| {
            let visible = match g.tables.first().map(|t| &t.tab) {
                Some(Tab::Rows { rows, .. }) => rows.to_vec(),
                None => Vec::new(),
                Some(_) => return Err(no_table()),
            };
            let given = [g.arg(0)?.clone(), g.arg(1)?.clone()];
            let made = eng.calendar_rows(&up, &cal, &args, &given, &visible);
            rows_of(eng, made.map(|(t, _)| t))
        }))
    }

    /// `OPENINGBALANCE…` and `CLOSINGBALANCE…` over a calendar of the model.
    pub(super) fn calendar_balance(&mut self, up: &str, cal: Calendar, args: &[Option<Expr>]) -> Out<X> {
        let (Some(body), Some(at)) = (arg(args, 0), arg(args, 1)) else {
            return missing();
        };
        if arg(args, 3).is_some() {
            return told(dax_error(format!(
                "{up}() takes at most 3 arguments with a calendar"
            )));
        }
        let c = match self.eng.cal_date(up, &cal) {
            Ok(c) => c,
            Err(f) => return told(Err(f)),
        };
        let (calc, t) = self.calculated(Calc::default(), |_| Ok(T::Values(c, false)))?;
        let days = Whole {
            table: T::Calc(Rc::new(calc), Box::new(t)),
            rows: self.fresh(),
            cols: vec![TCol::of(c)],
            made: Vec::new(),
        };
        let filters: Vec<Option<Expr>> = arg(args, 2).into_iter().map(|f| Some(f.clone())).collect();
        let mut calc = self.filters(&filters)?;
        calc.same
            .insert(0, Same::modifier(self.eng.freed(cal.replaced(up), at.span())));
        let up = up.to_string();
        let (table, _) = Self::over(vec![days], Vec::new(), vec![TCol::of(c)], move |eng, g| {
            let held: Vec<V> = (eng.tab_values(&g.table(0)?.tab)?.iter())
                .filter_map(|r| r.first().cloned())
                .collect();
            let made = eng.balance_dates(&up, &cal, &held);
            rows_of(eng, made)
        });
        calc.kept.push(Kept {
            table,
            keeps: Keeps::Column(0, c),
            keep: false,
            dates: true,
        });
        calc.tagged.push(c);
        calc.places.kept.push(usize::MAX);
        let (calc, x) = self.calculated(calc, |p| p.scalar(body))?;
        Ok(X::Calc(Rc::new(calc), Box::new(x)))
    }

    /// Table functions that are none of the plan's operators; `None`: it is not one of them.
    pub(super) fn more_table(
        &mut self,
        e: &Expr,
        up: &str,
        args: &[Option<Expr>],
    ) -> Out<Option<(T, Shape)>> {
        if takes_calendar(up) {
            if let Some(cal) = arg(args, 0).and_then(|a| self.eng.calendar_of(a)) {
                return self.over_calendar(up, cal, args).map(Some);
            }
            if let Err(f) = self.eng.refuse_nested_calendar(up, arg(args, 0)) {
                return Self::failing(f, vec![TCol::named("Date", Some(DataType::DateTime))]).map(Some);
            }
        }
        let whole_number = |p: &mut Self, e: &Expr| p.eng.static_type(e, 0) == Some(DataType::Int64);
        Ok(Some(match up {
            "IGNORE" | "EVALUATEANDLOG" => match arg(args, 0) {
                Some(x) => self.table(x)?,
                None => return missing(),
            },
            "TABLEOF" => {
                let Some(of) = arg(args, 0) else { return missing() };
                let t = self.scope_of(|eng, s| eng.table_of_ref(of, s))?;
                (T::Model(t, false), self.model_shape(t))
            }
            "FILTERS" => {
                let Some(c) = arg(args, 0).and_then(|c| self.model_column(c)) else {
                    return undone("FILTERS of something other than a column");
                };
                let shape = Shape {
                    cols: vec![TCol::of(c)],
                    model: None,
                };
                (T::Under(Only::On(c), Box::new(T::Values(c, true))), shape)
            }
            "ALLEXCEPT" => {
                let (t, kept) = self.scope_of(|eng, s| eng.except_cols(args, s.rc))?;
                (
                    T::Under(Only::Within(Rc::new(kept)), Box::new(T::Model(t, true))),
                    self.model_shape(t),
                )
            }
            "DETAILROWS" => {
                let Some(of) = arg(args, 0) else { return missing() };
                let body = self.eng.detail_expression(of)?;
                // (as the measure: it sees none of the variables around it, and the rows around are filters)
                let vars = std::mem::take(&mut self.vars);
                let group = self.group.take();
                let env = std::mem::take(&mut self.env);
                let made = match &body {
                    Ok(body) => self.calculated(Calc::default(), |p| p.table(body)),
                    // (its table's rows where the call stands)
                    Err(t) => Ok((Calc::default(), (T::Model(*t, false), self.model_shape(*t)))),
                };
                self.vars = vars;
                self.group = group;
                self.env = env;
                let (calc, (t, shape)) = made?;
                match calc.rows.is_empty() {
                    true => (t, shape),
                    false => (T::Calc(Rc::new(calc), Box::new(t)), shape),
                }
            }
            "LINEST" | "LINESTX" => self.line(up, args)?,
            "NATURALINNERJOIN" | "NATURALLEFTOUTERJOIN" => self.natural_join(up, args)?,
            "SAMPLE" => self.sample(args)?,
            "TOPNSKIP" => self.page(args)?,
            "SUBSTITUTEWITHINDEX" => self.with_index(args)?,
            "ADDMISSINGITEMS" => self.completed(args)?,
            "SAMPLEAXISWITHLOCALMINMAX" => {
                let (Some(n), Some(of)) = (arg(args, 0), arg(args, 1)) else {
                    return missing();
                };
                let n = self.scalar(n)?;
                let (whole, _) = self.whole(of, &[])?;
                Self::picked(whole, vec![n], |_, g| {
                    let (size, t) = (g.number(0)?, &g.table(0)?.tab);
                    if (t.len() as f64) <= size {
                        return Ok(t.clone());
                    }
                    Ok(unsupported(format!(
                        "SAMPLEAXISWITHLOCALMINMAX() sampling {} rows down to {size}",
                        t.len()
                    ))?)
                })
            }
            "SAMPLECARTESIANPOINTSBYCOVER" => {
                let (Some(n), Some(of)) = (arg(args, 0), arg(args, 1)) else {
                    return missing();
                };
                let n = self.scalar(n)?;
                let (whole, _) = self.whole(of, &[])?;
                Self::picked(whole, vec![n], |_, g| {
                    let (size, t) = (g.number(0)?, &g.table(0)?.tab);
                    // which points are kept is not described; none, when none is asked for, is
                    if size <= 0.0 {
                        return Ok(super::super::super::subset(t, &[]));
                    }
                    Ok(unsupported(
                        "SAMPLECARTESIANPOINTSBYCOVER(): the reference does not say which points it keeps",
                    )?)
                })
            }
            "GENERATESERIES" => {
                let (mut xs, mut real, mut int) = (Vec::new(), [false; 3], true);
                for (i, real) in real.iter_mut().enumerate() {
                    xs.push(match arg(args, i) {
                        Some(e) => {
                            *real = self.kind(e).is_some_and(|k| k != Kind::Int);
                            int &= whole_number(self, e);
                            self.scalar(e)?
                        }
                        None if i < 2 => return missing(),
                        None => X::Const(V::Num(1.0)),
                    });
                }
                let ty = self
                    .eng
                    .static_cols(e, 0)
                    .and_then(|c| c.first().and_then(|c| c.ty));
                let cols = vec![TCol::named("Value", ty)];
                Self::over(Vec::new(), xs, cols, move |eng, g| {
                    let made = eng.series([g.arg(0)?, g.arg(1)?, g.arg(2)?], real, int);
                    rows_of(eng, made)
                })
            }
            "CALENDAR" => {
                let (Some(lo), Some(hi)) = (arg(args, 0), arg(args, 1)) else {
                    return missing();
                };
                let xs = vec![self.scalar(lo)?, self.scalar(hi)?];
                let cols = vec![TCol::named("Date", Some(DataType::DateTime))];
                Self::over(Vec::new(), xs, cols, |eng, g| {
                    let day = |i: usize| Ok::<_, Wrong>(super::super::super::day_of(g.arg(i)?)?);
                    let (Some(lo), Some(hi)) = (day(0)?, day(1)?) else {
                        return Ok(dax_error("CALENDAR(): a blank start or end date")?);
                    };
                    let made = eng.calendar(lo, hi);
                    rows_of(eng, made)
                })
            }
            "CALENDARAUTO" => {
                let last = match arg(args, 0) {
                    Some(e) => self.scalar(e)?,
                    None => X::Const(V::Num(12.0)),
                };
                let cols = vec![TCol::named("Date", Some(DataType::DateTime))];
                Self::over(Vec::new(), vec![last], cols, |eng, g| {
                    let month = num(g.arg(0)?)?.map(f64::trunc);
                    let made = match month {
                        Some(x) if (1.0..=12.0).contains(&x) => eng.calendar_auto(x as i64),
                        _ => dax_error("CALENDARAUTO(): the fiscal year end month must be 1 to 12"),
                    };
                    rows_of(eng, made)
                })
            }
            "DATATABLE" => {
                let (cols, rows) = self.eng.datatable_cols(args)?;
                let mut xs = Vec::new();
                for r in rows {
                    for e in datatable_items(r, cols.len())? {
                        xs.push(self.scalar(e)?);
                    }
                }
                let types: Vec<Option<DataType>> = cols.iter().map(|c| c.ty).collect();
                let n = rows.len();
                Self::over(Vec::new(), xs, cols, move |_, g| {
                    let width = types.len();
                    let row = |r: usize| {
                        let of = |(i, ty): (usize, &Option<DataType>)| {
                            Ok(typed(*ty, g.arg(r.saturating_mul(width).saturating_add(i))?)?)
                        };
                        types.iter().enumerate().map(of).collect()
                    };
                    let rows: Result<Vec<Vec<V>>, Wrong> = (0..n).map(row).collect();
                    Ok(Gives::Rows(rows?))
                })
            }
            "COLUMNSTATISTICS" => {
                let cols = super::super::super::described::statistics_cols();
                Self::over(Vec::new(), Vec::new(), cols, |eng, g| {
                    let made = eng.column_statistics(g.filtered);
                    rows_of(eng, made)
                })
            }
            _ if up.starts_with("INFO.") => {
                let Some(cols) = super::super::super::info::columns(up) else {
                    let f = Fail::Unsupported(format!(
                        "{up}() lists what a running engine holds or works out, which bicraft does not have"
                    ));
                    return Self::failing(f, Vec::new()).map(Some);
                };
                if let Err(f) = self.eng.info_allowed(up) {
                    return Self::failing(f, cols).map(Some);
                }
                let given: Vec<bool> = args.iter().map(Option::is_some).collect();
                let (xs, up) = (self.scalars(args)?, up.to_string());
                Self::over(Vec::new(), xs, cols, move |eng, g| {
                    let mut with = Vec::with_capacity(given.len());
                    for (i, there) in given.iter().enumerate() {
                        with.push(match there {
                            true => Some(g.arg(i)?.clone()),
                            false => None,
                        });
                    }
                    let made = eng.info_rows(&up, &with);
                    rows_of(eng, made)
                })
            }
            "DATESWTD" | "STARTOFWEEK" | "ENDOFWEEK" | "PREVIOUSWEEK" | "NEXTWEEK" => {
                let f = Fail::dax(format!(
                    "{up}() needs a calendar: week functions only work with calendar-based time intelligence"
                ));
                Self::failing(f, vec![TCol::named("Date", Some(DataType::DateTime))])?
            }
            _ => return Ok(None),
        }))
    }
}
