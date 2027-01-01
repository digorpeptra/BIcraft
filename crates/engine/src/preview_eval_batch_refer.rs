//! What the plan by blocks makes of the functions of dates, and of measures in a model that has calculation groups
//! (`docs/dev/engine.md`, "Functions of dates" and "Calculation groups"): the first are tables of dates that filter,
//! the second
//! references, whose expressions are translated once, apart from who refers to them.
//!
//! Role: parse dax-expression measure

use bicraft_dax::ast::Expr;
use bicraft_env::seams::Seam;
use bicraft_model::DataType;

use super::super::super::calc::{TypeItems, one_name};
use super::super::super::moves_dates;
use super::super::func::blank;
use super::*;

/// How many `FIRSTNONBLANK` one in another tell the error of the value they choose alone.
const CHOSEN: Seam = Seam::new("batch::refer::CHOSEN", 2);

/// Most measures translated with all that items make of them.
const REFERRED: Seam = Seam::new("batch::refer::REFERRED", 1 << 16).among(&[1 << 16]);

/// Whether `up` gives dates of the column of its first argument.
pub(super) fn of_dates(up: &str) -> bool {
    let edge = (up.starts_with("STARTOF") || up.starts_with("ENDOF")) && in_months(up);
    moves_dates(up) || edge || matches!(up, "DATESINPERIOD" | "DATESBETWEEN" | "FIRSTDATE" | "LASTDATE")
}

pub(super) fn is_balance(up: &str) -> bool {
    (up.starts_with("OPENINGBALANCE") || up.starts_with("CLOSINGBALANCE")) && in_months(up)
}

fn in_months(up: &str) -> bool {
    ["MONTH", "QUARTER", "YEAR"].iter().any(|p| up.ends_with(p))
}

/// The measures `e` names, and whether it names the selected one; `false`: too deep to tell.
fn measures<'e>(
    e: &'e Expr,
    out: &mut Vec<(Option<&'e str>, &'e str)>,
    selected: &mut bool,
    depth: usize,
) -> bool {
    if depth > MAX_DEPTH {
        return false;
    }
    let d = depth.saturating_add(1);
    match e {
        Expr::Column {
            table,
            name,
            variation: None,
            ..
        } => {
            out.push((table.as_deref(), name));
            true
        }
        Expr::Unary { operand, .. } => measures(operand, out, selected, d),
        Expr::Binary { lhs, rhs, .. } => measures(lhs, out, selected, d) && measures(rhs, out, selected, d),
        Expr::Chain { operands, .. } => operands.iter().all(|x| measures(x, out, selected, d)),
        Expr::TableCtor { rows: items, .. } | Expr::Tuple { items, .. } => {
            items.iter().all(|x| measures(x, out, selected, d))
        }
        Expr::Var { bindings, body, .. } => {
            bindings.iter().all(|b| measures(&b.value, out, selected, d)) && measures(body, out, selected, d)
        }
        Expr::Call { name, args, .. } => {
            *selected |= name.eq_ignore_ascii_case("SELECTEDMEASURE");
            args.iter().flatten().all(|x| measures(x, out, selected, d))
        }
        _ => true,
    }
}

/// Whether `e` may change what the tables `of` are filtered to: it names one, or removes every filter.
fn filters(e: &Expr, of: &[String], depth: usize) -> bool {
    if depth > MAX_DEPTH {
        return true;
    }
    let d = depth.saturating_add(1);
    let one = |name: &str| {
        of.iter()
            .any(|t| t.eq_ignore_ascii_case(name) || t.to_lowercase() == name.to_lowercase())
    };
    let any = |items: &[Expr]| items.iter().any(|x| filters(x, of, d));
    match e {
        Expr::Name { name, .. } => one(name),
        Expr::Column { table, variation, .. } => variation.is_some() || table.as_deref().is_some_and(one),
        Expr::Unary { operand, .. } => filters(operand, of, d),
        Expr::Binary { lhs, rhs, .. } => filters(lhs, of, d) || filters(rhs, of, d),
        Expr::Chain { operands, .. } => any(operands),
        Expr::TableCtor { rows: items, .. } | Expr::Tuple { items, .. } => any(items),
        Expr::Var { bindings, body, .. } => {
            bindings.iter().any(|b| filters(&b.value, of, d)) || filters(body, of, d)
        }
        Expr::Call { name, args, .. } => {
            let up = name.to_uppercase();
            let every = args.is_empty() && (up.starts_with("ALL") || up == "REMOVEFILTERS");
            every || args.iter().flatten().any(|x| filters(x, of, d))
        }
        Expr::Number { .. } | Expr::Str { .. } | Expr::Date { .. } | Expr::Bool { .. } => false,
    }
}

impl Planner<'_, '_, '_> {
    /// `x` where the row contexts are filters.
    pub(super) fn in_filters(&mut self, x: X) -> Out<X> {
        let (calc, x) = self.calculated(Calc::default(), |_| Ok(x))?;
        Ok(match calc.rows.is_empty() {
            true => x,
            false => X::Calc(Rc::new(calc), Box::new(x)),
        })
    }

    // --- measures under calculation items ----------------------------------------------------

    /// `op` between `x`, the values of `sides`, whose types are told where the items that apply are known.
    pub(super) fn typed_later(&mut self, op: &str, sides: [&Expr; 2], x: [X; 2]) -> Out<X> {
        self.typed_after(op, sides, (Rc::default(), 0), x)
    }

    /// [`Planner::typed_later`] of a left side that is a chain: its first operand in `sides`, then those of `chain` up to a place.
    pub(super) fn typed_after(
        &mut self,
        op: &str,
        sides: [&Expr; 2],
        (chain, upto): (Rc<Vec<(&'static str, Expr)>>, usize),
        x: [X; 2],
    ) -> Out<X> {
        let ops = ["+", "-", "*", "ISINT64", "ISINTEGER", "ISDOUBLE", "GIVEN"];
        let Some(op) = ops.into_iter().find(|o| *o == op) else {
            return undone("an operator");
        };
        let groups: Vec<ColId> = (self.eng.groups.iter())
            .flat_map(|g| [g.name_col, g.ord_col])
            .flatten()
            .collect();
        let (mut at, ()) = self.calculated(Calc::default(), |_| Ok(()))?;
        at.rows.retain(|r| r.cols.iter().any(|(_, c)| groups.contains(c)));
        let typed = super::Typed {
            op,
            sides: sides.map(Expr::clone),
            chain,
            upto,
            results: None,
            scope: self.scope(),
            env: self.typed_vars(),
            selected: self.selected.clone(),
            at: Rc::new(at),
        };
        Ok(X::Under(Rc::new(typed), Box::new(x)))
    }

    /// `x`, the result `at` of those `written` in the function `up`, whose types the items its measures are under tell.
    pub(super) fn given_later(&mut self, up: &str, (written, at): (&Rc<Vec<Expr>>, usize), x: X) -> Out<X> {
        let Some(of) = written.get(at) else {
            return undone("a result that is not there");
        };
        let beside = X::Const(V::Blank);
        let mut made = self.typed_after("GIVEN", [of, of], (Rc::default(), at), [x, beside])?;
        if let X::Under(typed, _) = &mut made
            && let Some(typed) = Rc::get_mut(typed)
        {
            typed.results = Some((up.to_string(), Rc::clone(written)));
        }
        Ok(made)
    }

    /// The place of the measure `def` among those referred to.
    pub(super) fn refer(&mut self, def: &Rc<MeasureDef>) -> usize {
        let (shown, pairs) = (self.shown, self.pairs);
        let there = |r: &Referred| Rc::ptr_eq(&r.def, def) && r.shown == shown && r.pairs == pairs;
        if let Some(k) = self.items.iter().position(there) {
            return k;
        }
        self.items.push(Referred {
            def: Rc::clone(def),
            shown,
            pairs,
            written: Vec::new(),
        });
        self.items.len().saturating_sub(1)
    }

    /// The measures referred to, each with its expressions; those these refer to are among them.
    pub(in super::super) fn finish(&mut self) -> Out<Vec<Referred>> {
        self.referring = true;
        let mut at = 0usize;
        while let Some(r) = self.items.get(at) {
            if at >= REFERRED.get() {
                return undone("measures under too many calculation items");
            }
            let (def, shown, pairs) = (Rc::clone(&r.def), r.shown, r.pairs);
            let around = std::mem::replace(&mut self.pairs, pairs);
            let mut of: Vec<(Which, Option<Rc<Expr>>)> = Vec::new();
            for (gi, g) in self.eng.groups.iter().enumerate() {
                for a in g.every() {
                    if let Some([x, format]) = g.written(a) {
                        of.push((Which::Item(gi, a), x));
                        if format.is_some() {
                            of.push((Which::Format(gi, a), format));
                        }
                    }
                }
            }
            let own = u32::from(def.in_model);
            self.eng.in_model_measure = self.eng.in_model_measure.saturating_add(own);
            let body = self.apart(def.expr.as_ref(), None, shown, u64::MAX);
            self.eng.in_model_measure = self.eng.in_model_measure.saturating_sub(own);
            let mut written = vec![(Which::Body, body?)];
            if let Some(x) = &def.format_expr {
                written.push((Which::Own, self.apart(Some(x), Some(&def), shown, 0)?));
            }
            for (which, x) in of {
                // (the item's own group is applied; those of a lower precedence are not yet)
                let settled = match which {
                    Which::Item(gi, _) => u32::try_from(gi).ok().and_then(|i| 1u64.checked_shl(i)),
                    _ => None,
                };
                let made = self.apart(x.as_deref(), Some(&def), shown, settled.unwrap_or(0))?;
                written.push((which, made));
            }
            self.pairs = around;
            if let Some(r) = self.items.get_mut(at) {
                r.written = written;
            }
            at = at.saturating_add(1);
        }
        Ok(std::mem::take(&mut self.items))
    }

    /// `e` translated where nothing of what is around is seen, and no item of the groups `settled` applies as long as
    /// `e` leaves their filters alone.
    fn apart(
        &mut self,
        e: Option<&Expr>,
        selected: Option<&Rc<MeasureDef>>,
        shown: bool,
        settled: u64,
    ) -> Out<Written> {
        let Some(e) = e else {
            let why = match selected {
                Some(_) => "a calculation item, or a group's selection expression, that does not parse",
                None => "a measure that does not parse",
            };
            return Ok(Written::Made(X::Raised(Wrong::new(Fail::Unsupported(
                why.into(),
            )))));
        };
        let groups: Vec<String> = (self.eng.groups.iter())
            .filter_map(|g| g.name_col.or(g.ord_col))
            .filter_map(|c| self.eng.cols.get(c))
            .filter_map(|c| self.eng.tabs.get(c.table).map(|t| t.name.clone()))
            .collect();
        let settled = if filters(e, &groups, 0) { 0 } else { settled };
        let settled = std::mem::replace(&mut self.settled, settled);
        let was = std::mem::replace(&mut self.selected, selected.cloned());
        let before = std::mem::replace(&mut self.shown, shown);
        let env = std::mem::take(&mut self.env);
        let vars = std::mem::take(&mut self.vars);
        let r = self.scalar(e);
        self.vars = vars;
        self.env = env;
        self.shown = before;
        self.selected = was;
        self.settled = settled;
        match r {
            Ok(x) => Ok(Written::Made(x)),
            Err(Stop::Refused(why)) => Ok(Written::Refused(why)),
            Err(Stop::Failed(f)) if super::super::super::storage::blocks::stops(&f) => Err(Stop::Failed(f)),
            // (told where it is evaluated, if it is)
            Err(Stop::Failed(f)) => Ok(Written::Failed(f)),
        }
    }

    pub(super) fn format_of(&mut self, def: &Rc<MeasureDef>) -> Out<X> {
        let k = self.refer(def);
        self.in_filters(X::Format(k))
    }

    pub(super) fn selected(&mut self, up: &str, args: &[Option<Expr>]) -> Out<X> {
        let Some(def) = self.selected.clone() else {
            return Err(Stop::Failed(super::super::super::calc::no_selected()));
        };
        match up {
            "SELECTEDMEASURE" => self.measure(&def),
            "SELECTEDMEASURENAME" => Ok(X::Const(V::Text(
                crate::dax_rename::without_models_mark(&def.name).into(),
            ))),
            "SELECTEDMEASUREFORMATSTRING" => self.format_of(&def),
            _ => {
                let mut hit = false;
                for a in args {
                    match a {
                        Some(Expr::Column { name, .. }) => hit |= one_name(name, &def.name),
                        _ => return undone("ISSELECTEDMEASURE of something other than a measure"),
                    }
                }
                Ok(X::Const(V::Bool(hit)))
            }
        }
    }

    /// The type of `e` where measures may be under calculation items: told when no item changes that of a measure it names.
    pub(super) fn type_under_items(&mut self, e: &Expr, scope: &[TCol]) -> Option<DataType> {
        let (mut named, mut selected) = (Vec::new(), false);
        if !measures(e, &mut named, &mut selected, 0) {
            return None;
        }
        let mut defs: Vec<Rc<MeasureDef>> = Vec::new();
        for (t, name) in named {
            defs.extend(self.eng.measure_def(t, name));
        }
        if selected {
            defs.push(self.selected.clone()?);
        }
        let open = |gi: usize| {
            let bit = u32::try_from(gi).ok().and_then(|i| 1u64.checked_shl(i));
            bit.is_none_or(|b| self.settled & b == 0)
        };
        let by: Vec<ColId> = (self.eng.groups.iter().enumerate())
            .filter(|(gi, _)| open(*gi))
            .filter_map(|(_, g)| g.name_col)
            .collect();
        let none = FCtx::default();
        for def in defs {
            let alone = self.told_alone(None, |eng| eng.measure_type(&def));
            // (nothing told: several types)
            if alone.is_none() || self.eng.shown_type(&def, &none, &by) != alone {
                return None;
            }
        }
        let held = self.selected.clone();
        self.told_alone(held, |eng| eng.type_in(e, scope))
    }

    /// A type told where no item applies.
    fn told_alone(
        &mut self,
        selected: Option<Rc<MeasureDef>>,
        f: impl FnOnce(&mut Engine<'_, '_>) -> Option<DataType>,
    ) -> Option<DataType> {
        let mut items = TypeItems::default();
        items.selected = selected;
        self.eng.typing_under(items, &Env::new(), true, |eng| f(eng))
    }

    // --- dates -------------------------------------------------------------------------------

    pub(super) fn no_calendar(&mut self, dates: &Expr) -> Out<()> {
        match self.eng.calendar_of(dates) {
            Some(_) => refuse("a function of dates over a calendar of the model"),
            None => Ok(()),
        }
    }

    /// The dates a function reads, and their column: those of the filter context where the rows around are filters,
    /// or a table's.
    fn dates_read(&mut self, e: &Expr) -> Out<(T, ColId)> {
        self.no_calendar(e)?;
        if matches!(e, Expr::Column { .. }) {
            let Some(c) = self.model_column(e) else {
                return undone("the dates of something other than a column");
            };
            let (calc, t) = self.calculated(Calc::default(), |_| Ok(T::Values(c, false)))?;
            return Ok((
                match calc.rows.is_empty() {
                    true => t,
                    false => T::Calc(Rc::new(calc), Box::new(t)),
                },
                c,
            ));
        }
        let (t, shape) = self.table(e)?;
        match shape.cols.as_slice() {
            [TCol { lin: Some(c), .. }] => Ok((t, *c)),
            _ => undone("the dates of a table that is not a column of dates"),
        }
    }

    fn interval_of(&mut self, e: Option<&Expr>, up: &str) -> Out<Interval> {
        Ok(self.eng.interval(e, up)?)
    }

    /// The last day of the year as an argument gives it.
    fn year_end_of(&mut self, e: Option<&Expr>) -> Out<((i64, i64), Option<X>)> {
        let Some(e) = e else {
            return Ok(((12, 31), None));
        };
        match self.scalar(e)? {
            X::Const(v) => Ok((self.eng.year_end_of(v)?, None)),
            x => Ok(((12, 31), Some(x))),
        }
    }

    pub(super) fn dates(&mut self, up: &str, args: &[Option<Expr>]) -> Out<(T, Shape)> {
        let Some(first) = arg(args, 0) else {
            return undone("a missing argument");
        };
        let mut d = Dates {
            up: up.to_string(),
            col: 0,
            of: None,
            args: Vec::new(),
            shift: (0, Interval::Day),
            year_end: (12, 31),
            count: None,
            end: None,
        };
        if matches!(up, "DATESINPERIOD" | "DATESBETWEEN") {
            self.no_calendar(first)?;
            let Some(c) = self.model_column(first) else {
                return undone("the dates of something other than a column");
            };
            d.col = c;
            for i in 1..3 {
                match arg(args, i) {
                    Some(x) => d.args.push(self.scalar(x)?),
                    None => return undone("a missing argument"),
                }
            }
            if up == "DATESINPERIOD" {
                d.shift.1 = self.interval_of(arg(args, 3), up)?;
            }
        } else {
            let (t, c) = self.dates_read(first)?;
            (d.col, d.of) = (c, Some(t));
            if matches!(up, "DATEADD" | "PARALLELPERIOD") {
                let Some(k) = arg(args, 1) else {
                    return undone("a missing argument");
                };
                let k = match self.scalar(k)? {
                    X::Const(k) => super::super::super::shift_of(&k)?,
                    x => {
                        d.count = Some(x);
                        0
                    }
                };
                d.shift = (k, self.interval_of(arg(args, 2), up)?);
                if up == "PARALLELPERIOD" && d.shift.1 == Interval::Day {
                    return undone("PARALLELPERIOD by day");
                }
            } else if up == "DATESYTD" || up.ends_with("YEAR") && up != "SAMEPERIODLASTYEAR" {
                (d.year_end, d.end) = self.year_end_of(arg(args, 1))?;
            }
        }
        let shape = Shape {
            cols: vec![TCol::of(d.col)],
            model: None,
        };
        Ok((T::Dates(Box::new(d)), shape))
    }

    /// `OPENINGBALANCEMONTH` and its like: the expression under the day the balance is of.
    pub(super) fn balance(&mut self, up: &str, args: &[Option<Expr>]) -> Out<X> {
        let (Some(body), Some(dates)) = (arg(args, 0), arg(args, 1)) else {
            return undone("a missing argument");
        };
        let year = up.ends_with("YEAR");
        let (filter, end) = match (arg(args, 2), arg(args, 3)) {
            (Some(x @ Expr::Str { .. }), None) if year => (None, Some(x)),
            (f, None) => (f, None),
            (f, Some(x)) if year => (f, Some(x)),
            _ => return undone("a balance with other arguments"),
        };
        self.eng.refuse_nested_calendar(up, Some(dates))?;
        let (t, c) = self.dates_read(dates)?;
        let (year_end, end) = self.year_end_of(end)?;
        let d = Dates {
            up: up.to_string(),
            col: c,
            of: Some(t),
            args: Vec::new(),
            shift: (0, Interval::Day),
            year_end,
            count: None,
            end,
        };
        let filters: Vec<Option<Expr>> = filter.into_iter().map(|f| Some(f.clone())).collect();
        let mut calc = self.filters(&filters)?;
        calc.kept.push(Kept {
            table: T::Dates(Box::new(d)),
            keeps: Keeps::Column(0, c),
            keep: false,
            dates: true,
        });
        // (after the filter given, whose error is told first)
        calc.places.kept.push(usize::MAX);
        let (calc, x) = self.calculated(calc, |p| p.scalar(body))?;
        Ok(X::Calc(Rc::new(calc), Box::new(x)))
    }

    /// The first (last) value of a column for which an expression is not blank, and the values it is chosen among.
    fn first_not_blank(&mut self, up: &str, args: &[Option<Expr>]) -> Out<(T, Shape)> {
        let around = self.chosen;
        self.chosen = around.saturating_add(1);
        let made = self.first_told(up, args, around < CHOSEN.get());
        self.chosen = around;
        made
    }

    /// [`Planner::first_not_blank`]: which values are not blank is asked alone, which is fast; where one of them is an error, the
    /// errors are `kept` as values, and only that of the value chosen is told.
    fn first_told(&mut self, up: &str, args: &[Option<Expr>], kept: bool) -> Out<(T, Shape)> {
        let (fast, shape) = self.first_by(up, args, false)?;
        let (true, Some(body)) = (kept, arg(args, 1)) else {
            return Ok((fast, shape));
        };
        let (t, _) = self.first_by(up, args, true)?;
        let (rows, test) = self.within(&shape, |p| p.is_there(body))?;
        let slow = T::Filter(Box::new(t), rows, vec![test]);
        Ok((T::Instead(Box::new([fast, slow])), shape))
    }

    /// Whether an expression has a value.
    fn is_there(&mut self, body: &Expr) -> Out<X> {
        let Some((blank, not)) = Some(blank()).zip(unary("NOT")) else {
            return undone("an operator");
        };
        let x = self.scalar(body)?;
        Ok(X::Fun(not, vec![X::Fun(blank, vec![x])]))
    }

    /// The first (last) of the values for which an expression is not blank, or an error where these are `kept`.
    fn first_by(&mut self, up: &str, args: &[Option<Expr>], kept: bool) -> Out<(T, Shape)> {
        let (Some(of), Some(body)) = (arg(args, 0), arg(args, 1)) else {
            return undone("a missing argument");
        };
        let (t, shape) = match of {
            Expr::Column { .. } => match self.model_column(of) {
                Some(c) => (
                    T::Values(c, true),
                    Shape {
                        cols: vec![TCol::of(c)],
                        model: None,
                    },
                ),
                None => {
                    let c = self.column_arg(of, up)?;
                    (
                        T::Values(c, true),
                        Shape {
                            cols: vec![TCol::of(c)],
                            model: None,
                        },
                    )
                }
            },
            of => self.table(of)?,
        };
        if shape.cols.len() != 1 {
            return undone(format!(
                "{up}() of a table of {} columns: the reference describes one of a single column",
                shape.cols.len()
            ));
        }
        let (rows, test) = self.within(&shape, |p| p.is_there(body))?;
        let test = match kept {
            true => X::Caught(Box::new(test), Box::new(X::Const(V::Bool(true)))),
            false => test,
        };
        let kept = T::Filter(Box::new(t), rows, vec![test]);
        // (one row, where a table has the value several times:
        // https://learn.microsoft.com/dax/firstnonblank-function-dax, "Return value")
        let kept = match of {
            Expr::Column { .. } => kept,
            _ => T::Distinct(Box::new(kept)),
        };
        let own = self.fresh();
        let keys = vec![(X::Row(own, 0), up.starts_with("LAST"))];
        let one = Box::new(X::Const(V::Num(1.0)));
        Ok((T::Top(one, Box::new(kept), own, keys), shape))
    }

    pub(super) fn non_blank(&mut self, up: &str, args: &[Option<Expr>]) -> Out<(T, Shape)> {
        // (over a column the rows around are filters; what the expression reads of them is not seen there)
        if !matches!(arg(args, 0), Some(Expr::Column { .. })) || self.contexts.is_empty() {
            return self.first_not_blank(up, args);
        }
        let (calc, (t, shape)) = self.calculated(Calc::default(), |p| p.first_not_blank(up, args))?;
        Ok((T::Calc(Rc::new(calc), Box::new(t)), shape))
    }

    /// `FIRSTNONBLANKVALUE` and `LASTNONBLANKVALUE`: what the expression gives there, under that value.
    pub(super) fn non_blank_value(&mut self, up: &str, args: &[Option<Expr>]) -> Out<X> {
        let (Some(of), Some(body)) = (arg(args, 0), arg(args, 1)) else {
            return undone("a missing argument");
        };
        let call = Expr::Call {
            name: "CALCULATE".to_string(),
            name_span: body.span(),
            args: vec![Some(body.clone())],
            span: body.span(),
        };
        let args = [Some(of.clone()), Some(call.clone())];
        let up = up.trim_end_matches("VALUE");
        let (calc, x) = self.calculated(Calc::default(), |p| {
            let (t, shape) = p.first_not_blank(up, &args)?;
            let (rows, x) = p.within(&shape, |p| p.scalar(&call))?;
            Ok(X::Sole(Box::new(T::Select(Box::new(t), rows, false, vec![x]))))
        })?;
        Ok(match calc.rows.is_empty() {
            true => x,
            false => X::Calc(Rc::new(calc), Box::new(x)),
        })
    }

    pub(super) fn is_filtered(&mut self, e: &Expr) -> Out<X> {
        let cols: HashSet<ColId> = match e {
            Expr::Name { name, .. } => match self.eng.table_id(name) {
                Some(t) => self.eng.table_cols(t).into_iter().collect(),
                None => return undone("ISFILTERED of something other than a table or a column"),
            },
            other => match self.model_column(other) {
                Some(c) => HashSet::from([c]),
                None => return undone("ISFILTERED of something other than a table or a column"),
            },
        };
        Ok(X::Filtered(cols))
    }
}
