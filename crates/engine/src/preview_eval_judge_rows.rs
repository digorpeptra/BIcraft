//! What the judge of the tests evaluates of an expression, one row and one cell at a time
//! (`preview_eval_judge.rs`).
//!
//! Role: evaluate dax-expression row (in tests)

use super::*;

/// Pushes the row contexts of row `i` of `t` (a model row, plus the columns added to it);
/// returns how many.
pub(in crate::preview::general) fn push_row(t: &Tab, i: usize, rc: &mut Vec<RowB>) -> usize {
    match t {
        Tab::Rows { table, rows, ext } => {
            let Some(r) = rows.get(i) else {
                return 0;
            };
            rc.push(RowB::Row {
                table: *table,
                row: *r,
            });
            match ext {
                Some(e) => {
                    rc.push(RowB::Tuple {
                        cols: Arc::clone(&e.cols),
                        vals: e.vals.row(i).unwrap_or_default(),
                    });
                    2
                }
                None => 1,
            }
        }
        Tab::Tuples { cols, rows, .. } => match rows.row(i) {
            Some(vals) => {
                rc.push(RowB::Tuple {
                    cols: Arc::clone(cols),
                    vals,
                });
                1
            }
            None => 0,
        },
    }
}

/// The sum of numbers, each counted for some rows, without an error but its last rounding: the same in any
/// order (`docs/dev/engine.md`, "Sums of doubles").
pub(in crate::preview::general) fn real_sum(items: impl Iterator<Item = (f64, u64)>) -> f64 {
    let mut sum = bicraft_scan::RealSum::NEW;
    items.for_each(|(x, n)| sum.add_times(x, n));
    sum.value()
}

impl<'c, 'a> Engine<'c, 'a> {
    /// `f`, one expression deeper, and one measure deeper (`measure`).
    pub(in crate::preview::general) fn deeper<R>(
        &mut self,
        measure: bool,
        f: impl FnOnce(&mut Self) -> Result<R, Fail>,
    ) -> Result<R, Fail> {
        let (levels, measures) = self.nested;
        if measure && measures >= MAX_MEASURE_DEPTH {
            return unsupported("measure references nest too deeply");
        }
        if levels >= MAX_LEVELS {
            return unsupported("the expression nests too deeply");
        }
        self.nested = (
            levels.saturating_add(1),
            measures.saturating_add(usize::from(measure)),
        );
        let r = f(self);
        self.nested = (levels, measures);
        r
    }

    /// The value of the column `[name]` an iterator added (no lineage) or of a query's own table
    /// ([`query_tables`]), from the innermost row context that has a column of that name; `None`
    /// when that is a model column (or none).
    pub(in crate::preview::general) fn ext_value(&self, name: &str, rc: &[RowB]) -> Option<V> {
        for b in rc.iter().rev() {
            match b {
                RowB::Row { table, row } => {
                    let t = self.tabs.get(*table);
                    let own = t
                        .into_iter()
                        .flat_map(|t| &t.cols)
                        .find_map(|c| self.cols.get(*c).filter(|i| i.name.eq_ignore_ascii_case(name)));
                    if let Some(c) = own {
                        // a query's own table: its column, even where a measure has its name
                        let d = c.data.as_ref().filter(|_| t.is_some_and(|t| t.query))?;
                        let code = d.codes.get(*row as usize).unwrap_or(0);
                        return Some(V::of_code(&d.values, code));
                    }
                }
                RowB::Tuple { cols, vals } => {
                    if let Some(i) = cols
                        .iter()
                        .position(|c| self.tcol_name(c).eq_ignore_ascii_case(name))
                    {
                        let c = cols.get(i)?;
                        return if c.lin.is_none() {
                            Some(vals.get(i).cloned().unwrap_or(V::Blank))
                        } else {
                            None
                        };
                    }
                }
            }
        }
        None
    }

    /// The value `[name]` reads in the innermost row context that has a column of that name: one added
    /// ([`Engine::ext_value`]), or a model column in the rows of a table of the expression, whose other name
    /// (`SELECTCOLUMNS(T, "h", T[g])`) says nothing of the rows that hold `T[g]` further in. A measure of that
    /// name goes before a model column.
    pub(in crate::preview::general) fn named_value(&mut self, name: &str, rc: &[RowB]) -> Option<V> {
        let added = self.ext_value(name, rc);
        if added.is_some() || self.measure_def(None, name).is_some() {
            return added;
        }
        for b in rc.iter().rev() {
            match b {
                RowB::Row { table, .. } => {
                    let cols = self.tabs.get(*table).into_iter().flat_map(|t| &t.cols);
                    let mut named = cols.filter_map(|c| self.cols.get(*c));
                    if named.any(|i| i.name.eq_ignore_ascii_case(name)) {
                        return None;
                    }
                }
                RowB::Tuple { cols, vals } => {
                    let mut named = cols.iter();
                    if let Some(i) = named.position(|c| self.tcol_name(c).eq_ignore_ascii_case(name)) {
                        return Some(vals.get(i).cloned().unwrap_or(V::Blank));
                    }
                }
            }
        }
        None
    }

    pub(in crate::preview::general) fn eval_measure(
        &mut self,
        def: &Rc<MeasureDef>,
        s: &Scope,
    ) -> Result<V, Fail> {
        let transitioned;
        let fc = if s.rc.is_empty() {
            s.fc
        } else {
            transitioned = self.transitioned(s.fc, s.rc)?;
            &transitioned
        };
        if let Some(v) = self.measure_with_items(def, fc)? {
            return Ok(v);
        }
        self.measure_body(def, fc)
    }

    /// A measure's own expression in `fc` (row contexts already transitioned).
    pub(in crate::preview::general) fn measure_body(
        &mut self,
        def: &Rc<MeasureDef>,
        fc: &FCtx,
    ) -> Result<V, Fail> {
        let Some(expr) = &def.expr else {
            return unsupported(format!("measure [{}] does not parse", def.name));
        };
        let env = Env::new();
        let inner = Scope {
            fc,
            rc: &[],
            env: &env,
        };
        self.deeper(true, |eng| eng.measure_value(def, expr, &inner))
    }

    pub(in crate::preview::general) fn measure_value(
        &mut self,
        def: &Rc<MeasureDef>,
        expr: &Expr,
        inner: &Scope,
    ) -> Result<V, Fail> {
        if def.in_model {
            self.in_model_measure = self.in_model_measure.saturating_add(1);
        }
        let nested = def.active.get();
        if nested == 1
            && let Some(cycle) = self.measure_cycle(def)
        {
            return unsupported(format!("circular dependency: {cycle}"));
        }
        def.active.set(nested.saturating_add(1));
        let v = self.roomy(|eng| eng.scalar_of(expr, inner));
        def.active.set(nested);
        if def.in_model {
            self.in_model_measure = self.in_model_measure.saturating_sub(1);
        }
        v.map_err(|e| match e {
            // a budget runs out in whichever measure is read last: the one the visual or query
            // asked for spent it
            Fail::Unsupported(r) if timed_out(&r) || r.ends_with(WORK_CAP) => {
                let cap = if timed_out(&r) { TIME_CAP } else { WORK_CAP };
                Fail::Unsupported(format!("measure [{}]: {cap}", def.name))
            }
            Fail::Unsupported(r) if !r.starts_with("measure [") => {
                Fail::Unsupported(format!("measure [{}]: {r}", def.name))
            }
            Fail::Dax(e) => Fail::Dax(e.within(super::super::Culprit::Measure, &def.name)),
            other => other,
        })
    }

    /// The value of a column in the row contexts.
    pub(in crate::preview::general) fn row_value(&mut self, c: ColId, rc: &[RowB]) -> Result<V, Fail> {
        let t = self.col_table(c)?;
        for b in rc.iter().rev() {
            match b {
                RowB::Row { table, row } if *table == t => {
                    let d = self.col(c)?;
                    let code = d.codes.get(*row as usize).unwrap_or(0);
                    return Ok(V::of_code(&d.values, code));
                }
                RowB::Tuple { cols, vals } => {
                    if let Some(i) = lineage_at(cols, c) {
                        return Ok(vals.get(i).cloned().unwrap_or(V::Blank));
                    }
                }
                RowB::Row { .. } => {}
            }
        }
        Err(self.without_a_row(c))
    }

    pub(in crate::preview::general) fn scalar(&mut self, e: &Expr, s: &Scope) -> Result<V, Fail> {
        match e {
            // (they hold no expression; the one of a measure looks at the stack itself)
            Expr::Number { .. }
            | Expr::Str { .. }
            | Expr::Bool { .. }
            | Expr::Name { .. }
            | Expr::Column { .. } => self.scalar_of(e, s),
            _ => self.roomy(|eng| eng.scalar_of(e, s)),
        }
    }

    pub(in crate::preview::general) fn scalar_of(&mut self, e: &Expr, s: &Scope) -> Result<V, Fail> {
        self.deeper(false, |eng| eng.scalar_in(e, s))
    }

    fn scalar_in(&mut self, e: &Expr, s: &Scope) -> Result<V, Fail> {
        match e {
            Expr::Number { text, .. } => match V::literal(text) {
                Some(v) => Ok(v),
                None => unsupported(format!("number `{text}`")),
            },
            Expr::Str { value, .. } => Ok(V::Text(value.clone())),
            Expr::Date { serial, .. } => Ok(V::Date(*serial)),
            Expr::Bool { value, .. } => Ok(V::Bool(*value)),
            Expr::Name { name, .. } => {
                let lower = name.to_lowercase();
                match s.env.iter().rev().find(|(n, _)| *n == lower) {
                    Some((_, Bind::S(v) | Bind::C(v) | Bind::D(v))) => Ok(v.clone()),
                    Some((_, Bind::T(t))) => {
                        let t = t.clone();
                        self.tab_scalar(&t)
                    }
                    Some((_, Bind::L(l))) => match l.cell.get().cloned() {
                        Some(t) => self.tab_scalar(&t),
                        None => internal(),
                    },
                    None => unsupported(format!("`{name}` is not a value the preview evaluates")),
                }
            }
            Expr::Column {
                table,
                name,
                variation: Some(_),
                ..
            } => {
                // In a row context of the variation's own table, its value; in a row context of
                // the base table, the related value (the engine follows the variation's
                // relationship, like RELATED).
                let c = self.resolve_col(e, table.as_deref(), name, s.rc)?;
                let t = self.col_table(c)?;
                let own_row = s.rc.iter().any(|b| match b {
                    RowB::Row { table, .. } => *table == t,
                    RowB::Tuple { cols, .. } => cols.iter().any(|x| x.lin == Some(c)),
                });
                if own_row {
                    self.row_value(c, s.rc)
                } else {
                    self.related_value(c, s.rc, s.fc, true)
                }
            }
            Expr::Column { table, name, .. } => {
                if table.is_none()
                    && let Some(v) = self.named_value(name, s.rc)
                {
                    return Ok(v);
                }
                if let Some(c) = self.known_ref(table.as_deref(), name, None) {
                    return self.row_value(c, s.rc);
                }
                if let Some(def) = self.measure_def(table.as_deref(), name) {
                    return self.eval_measure(&def, s);
                }
                // `[_<measure> FormatString]`: the measure's format string
                if let Some(def) = bicraft_dax::format_string_ref(name)
                    .and_then(|m| self.measure_def(table.as_deref(), m))
                    .filter(|_| self.col_id(table.as_deref().unwrap_or_default(), name).is_none())
                {
                    let transitioned;
                    let fc = if s.rc.is_empty() {
                        s.fc
                    } else {
                        transitioned = self.transitioned(s.fc, s.rc)?;
                        &transitioned
                    };
                    return self.format_of(&def, fc);
                }
                let c = self.resolve_col(e, table.as_deref(), name, s.rc)?;
                self.row_value(c, s.rc)
            }
            Expr::Unary { op, operand, .. } => {
                let v = self.scalar(operand, s)?;
                match op.to_ascii_uppercase().as_str() {
                    "-" => negate(&v),
                    "+" => Ok(v),
                    "NOT" => Ok(V::Bool(!truth(&v)?)),
                    other => unsupported(format!("operator `{other}`")),
                }
            }
            Expr::Binary { op, lhs, rhs, .. } => self.binary(op, lhs, rhs, s),
            Expr::Chain { ops, operands, span } => self.chain(ops, operands, *span, s),
            Expr::Var { bindings, body, .. } => {
                let mut env = s.env.clone();
                for b in bindings {
                    let filled = self.listed_in_a_filter(&b.name, &b.value, &Scope { env: &env, ..*s });
                    env.extend(filled);
                    let val = {
                        let inner = Scope { env: &env, ..*s };
                        if self.is_table_expr(&b.value, &env) {
                            self.table_bind(&b.value, &inner)?
                        } else {
                            self.scalar_bind(&b.value, &inner)?
                        }
                    };
                    env.push((b.name.to_lowercase(), val));
                }
                let inner = Scope { env: &env, ..*s };
                self.scalar(body, &inner)
            }
            Expr::Call { name, args, .. } => self.call(e, name, args, s),
            Expr::TableCtor { .. } => {
                let t = self.table(e, s)?;
                self.tab_scalar(&t)
            }
            Expr::Tuple { .. } => unsupported("a row value where a scalar is expected"),
        }
    }

    /// A one-cell table as a scalar.
    pub(in crate::preview::general) fn tab_scalar(&mut self, t: &Tab) -> Result<V, Fail> {
        match t {
            Tab::Tuples { cols, rows, .. } if cols.len() == 1 => match rows.len() {
                0 => Ok(V::Blank),
                1 => Ok(rows.first().and_then(|r| r.first()).cloned().unwrap_or(V::Blank)),
                _ => dax_error("a table of multiple values was supplied where a single value was expected"),
            },
            Tab::Rows { rows, .. } if rows.is_empty() => Ok(V::Blank),
            Tab::Tuples { rows, .. } if rows.is_empty() => Ok(V::Blank),
            _ => dax_error("a table of multiple values was supplied where a single value was expected"),
        }
    }

    pub(in crate::preview::general) fn binary(
        &mut self,
        op: &str,
        lhs: &Expr,
        rhs: &Expr,
        s: &Scope,
    ) -> Result<V, Fail> {
        // on every row: the parser writes `IN` in capitals, the other operators have no letters
        match op {
            "&&" => {
                let a = truth(&self.scalar(lhs, s)?)?;
                Ok(V::Bool(a && truth(&self.scalar(rhs, s)?)?))
            }
            "||" => {
                let a = truth(&self.scalar(lhs, s)?)?;
                Ok(V::Bool(a || truth(&self.scalar(rhs, s)?)?))
            }
            "IN" => {
                let left: Vec<V> = match lhs {
                    Expr::Tuple { items, .. } => items
                        .iter()
                        .map(|i| self.scalar(i, s))
                        .collect::<Result<_, _>>()?,
                    other => vec![self.scalar(other, s)?],
                };
                let t = self.table(rhs, s)?;
                let stored = self.in_stored(lhs, rhs, &t, s)?;
                let keys = self.text_keys();
                let rows = self.tab_values(&t)?;
                for r in rows.iter() {
                    if r.len() != left.len() {
                        return dax_error("IN compares rows of different widths");
                    }
                    let mut all = true;
                    for (a, b) in left.iter().zip(r) {
                        let same = if stored {
                            same_value(a, b, &keys, true)?
                        } else {
                            strictly_equal(a, b)?
                        };
                        if !same {
                            all = false;
                            break;
                        }
                    }
                    if all {
                        return Ok(V::Bool(true));
                    }
                }
                Ok(V::Bool(false))
            }
            "=" | "==" | "<>" | "<" | "<=" | ">" | ">=" => {
                let a = self.scalar(lhs, s)?;
                let b = self.scalar(rhs, s)?;
                if matches!(op, "=" | "==" | "<>")
                    && matches!((&a, &b), (V::Text(_), V::Text(_)))
                    && (self.column_against_constant(lhs, rhs, s)?
                        || self.column_against_constant(rhs, lhs, s)?)
                {
                    let same = same_value(&a, &b, &self.text_keys(), true)?;
                    return Ok(V::Bool(same != (op == "<>")));
                }
                if op == "==" {
                    return Ok(V::Bool(strictly_equal(&a, &b)?));
                }
                if matches!(op, "=" | "<>") {
                    return Ok(V::Bool(equal_vals(&a, &b)? == (op == "=")));
                }
                Ok(V::Bool(holds(op, compare_vals(self.lang, &a, &b)?)))
            }
            _ => {
                let a = self.scalar(lhs, s)?;
                let b = self.scalar(rhs, s)?;
                arith(op, &a, &b, |left| {
                    self.kind_in(if left { lhs } else { rhs }, (s.rc, Some(s.fc)), s.env)
                })
            }
        }
    }

    /// An [`Expr::Chain`], from left to right: each operator as [`Engine::binary`] evaluates it,
    /// with the value of the ones before it on its left.
    pub(in crate::preview::general) fn chain(
        &mut self,
        ops: &[&'static str],
        operands: &[Expr],
        span: bicraft_dax::Span,
        s: &Scope,
    ) -> Result<V, Fail> {
        let (Some(op), [first, second, rest @ ..]) = (ops.first(), operands) else {
            return unsupported("a chain without an operator");
        };
        let mut v = self.binary(op, first, second, s)?;
        // the type of what stands before an operator, told as far as it was asked for
        let mut types = tables::ChainType::default();
        for (i, (op, rhs)) in ops.iter().skip(1).zip(rest).enumerate() {
            // a comparison's value is a boolean
            if let V::Bool(value) = v
                && matches!(*op, "IN" | "=" | "==" | "<>" | "<" | "<=" | ">" | ">=")
            {
                v = self.binary(op, &Expr::Bool { value, span }, rhs, s)?;
                continue;
            }
            let b = self.scalar(rhs, s)?;
            v = arith(op, &v, &b, |left| {
                if left {
                    self.kind_of_chain(
                        (ops, operands),
                        i.saturating_add(2),
                        &mut types,
                        (s.rc, Some(s.fc)),
                        s.env,
                    )
                } else {
                    self.kind_in(rhs, (s.rc, Some(s.fc)), s.env)
                }
            })?;
        }
        Ok(v)
    }

    /// Counts `width` values for each row of `t` against the query's cap while they are read.
    pub(in crate::preview::general) fn charge_values(
        &mut self,
        t: &Tab,
        width: usize,
    ) -> Result<mem::Charge, Fail> {
        let name = match t {
            Tab::Rows { table, .. } if self.mem.on() => {
                self.tabs.get(*table).map(|t| t.name.clone()).unwrap_or_default()
            }
            _ => String::new(),
        };
        let n = t.len();
        let what = move || format!("the {n} rows of '{name}' as values");
        self.charge_bytes(&what, n.saturating_mul(mem::row_bytes(width)))
    }

    pub(in crate::preview::general) fn call(
        &mut self,
        e: &Expr,
        name: &str,
        args: &[Option<Expr>],
        s: &Scope,
    ) -> Result<V, Fail> {
        let up = name.to_ascii_uppercase();
        let n = args.len();
        if let Some(agg) = agg_function(&up, n) {
            let c = self.col_arg(need(args, 0, &up)?, s.rc, &up)?;
            return self.aggregate(agg, c, s.fc);
        }
        match up.as_str() {
            "COUNTROWS" => {
                // (a measure's and a calculated column's name their table, `name_home_table`)
                if args.iter().all(Option::is_none) {
                    return unsupported(
                        "COUNTROWS() without a table, outside a measure or a calculated column",
                    );
                }
                let t = self.table(need(args, 0, &up)?, s)?;
                let t = self.level_view(t, &[])?;
                Ok(match t.len() {
                    0 => V::Blank,
                    k => V::Num(k as f64),
                })
            }
            "SUMX" | "AVERAGEX" | "MINX" | "MAXX" | "COUNTX" | "COUNTAX" => {
                let (src, body) = (need(args, 0, &up)?, need(args, 1, &up)?);
                let t = self.table(src, s)?;
                let t = self.level_view_of(t, &[body])?;
                let vals = self.each(&t, body, s)?;
                self.iterate_agg(&up, vals, (src, body), s.env)
            }
            "RANKX" => self.rankx(args, s),
            "CONCATENATEX" => self.concatenatex(args, s),
            "CALCULATE" => {
                let fc = self.calc_ctx(args, s)?;
                // The row contexts became filters (context transition): the expression no longer sees
                // them, so a measure in it does not transition again (Desktop 2.158).
                let inner = Scope {
                    fc: &fc,
                    rc: &[],
                    ..*s
                };
                self.scalar(need(args, 0, &up)?, &inner)
            }
            "TOTALYTD" | "TOTALQTD" | "TOTALMTD" | "TOTALWTD" => self.total_to_date(e, &up, args, s),
            // outside SUMMARIZECOLUMNS (which reads it), IGNORE is its argument; EVALUATEANDLOG is its
            // own everywhere: the trace event it also makes in the engine is of no use here
            "IGNORE" | "EVALUATEANDLOG" => self.scalar(need(args, 0, &up)?, s),
            "RAND" => Ok(V::Num(self.random())),
            "RANDBETWEEN" => {
                let low = num(&self.scalar(need(args, 0, &up)?, s)?)?.unwrap_or(0.0);
                let high = num(&self.scalar(need(args, 1, &up)?, s)?)?.unwrap_or(0.0);
                random_between(low, high, self.random())
            }
            "SELECTEDVALUE" => {
                let c = self.col_arg(need(args, 0, &up)?, s.rc, &up)?;
                let codes = self.values_codes(s.fc, c, true)?;
                match codes.as_slice() {
                    [one] => self.value_of_code(c, *one),
                    _ => match arg(args, 1) {
                        Some(x) => self.scalar(x, s),
                        None => Ok(V::Blank),
                    },
                }
            }
            "HASONEVALUE" => {
                let c = self.col_arg(need(args, 0, &up)?, s.rc, &up)?;
                Ok(V::Bool(self.values_codes(s.fc, c, true)?.len() == 1))
            }
            "ISFILTERED" => {
                let target = need(args, 0, &up)?;
                let cols: HashSet<ColId> = match target {
                    Expr::Name { name, .. } => match self.table_id(name) {
                        Some(t) => self.table_cols(t).into_iter().collect(),
                        None => return unsupported("ISFILTERED() of something other than a table or column"),
                    },
                    other => HashSet::from([self.col_arg(other, s.rc, &up)?]),
                };
                Ok(V::Bool(
                    s.fc.filters
                        .iter()
                        .any(|f| f.cols.iter().any(|c| cols.contains(c))),
                ))
            }
            "ISINSCOPE" => {
                let c = self.col_arg(need(args, 0, &up)?, s.rc, &up)?;
                Ok(V::Bool(self.group_cols.contains(&c)))
            }
            // Only in a `SUMMARIZE` expression, on a column of its row context (Desktop
            // 2.160): the innermost row context holding the column must be SUMMARIZE's; any
            // other (an iterator's, none at all as in SUMMARIZECOLUMNS or a measure) is an error.
            "ISSUBTOTAL" => {
                let c = self.col_arg(need(args, 0, &up)?, s.rc, &up)?;
                let t = self.col_table(c)?;
                for b in s.rc.iter().rev() {
                    match b {
                        RowB::Row { table, .. } if *table == t => break,
                        RowB::Tuple { cols, .. } if cols.iter().any(|x| x.lin == Some(c)) => {
                            if let Some((_, rolled)) =
                                self.rolled.iter().rev().find(|(g, _)| Arc::ptr_eq(g, cols))
                            {
                                return Ok(V::Bool(rolled.contains(&c)));
                            }
                            break;
                        }
                        _ => {}
                    }
                }
                Err(self.not_a_subtotal(c))
            }
            "ISEMPTY" => Ok(V::Bool(self.table(need(args, 0, &up)?, s)?.len() == 0)),
            "SELECTEDMEASURE"
            | "SELECTEDMEASURENAME"
            | "ISSELECTEDMEASURE"
            | "SELECTEDMEASUREFORMATSTRING" => self.selected_measure(&up, args, s),
            "RELATED" => self.related(need(args, 0, &up)?, s),
            "NAMEOF" => self.nameof(args, s),
            _ if values::handles(&up, n) => values::function(self, &up, args, s),
            _ if window::handles_scalar(&up) => self.window_scalar(&up, args, s),
            _ if outer::handles(&up) => self.outer_function(&up, args, s),
            "XNPV" | "XIRR" => self.cash_flows(&up, args, s),
            _ if described::handles_text(&up) => self.table_as_text(&up, args, s),
            _ if more::handles(&up) => self.more_function(&up, args, s),
            _ if is_table_function(&up) => {
                let t = self.table(e, s)?;
                self.tab_scalar(&t)
            }
            _ => unsupported(format!("{up}() is not evaluated by the preview")),
        }
    }

    pub(in crate::preview::general) fn day_arg(&mut self, e: &Expr, s: &Scope) -> Result<Option<i64>, Fail> {
        day_of(&self.scalar(e, s)?)
    }

    /// `DATEDIFF(start, end, interval)` ([`date_diff`]).
    pub(in crate::preview::general) fn int_arg(&mut self, e: &Expr, s: &Scope) -> Result<i64, Fail> {
        shift_of(&self.scalar(e, s)?)
    }

    /// `body` in each row of `t` (row context added). The filters `ALLSELECTED` would restore there (the
    /// rows iterated, spread over the tables they reach) are made only for a body that may read them:
    /// a measure with `ALLSELECTED` anywhere in the model does not slow the others.
    pub(in crate::preview::general) fn each(
        &mut self,
        t: &Tab,
        body: &Expr,
        s: &Scope,
    ) -> Result<Vec<V>, Fail> {
        let shadow = self.shadow;
        // (a variable not evaluated yet, a calculation item: not looked into)
        let hidden = !self.groups.is_empty() || s.env.iter().any(|(_, b)| matches!(b, Bind::L(_)));
        self.shadow = shadow && (hidden || self.reads_shown(body, 0, &mut HashSet::new()));
        let v = self.each_with(t, s, |eng, inner| eng.scalar(body, inner));
        self.shadow = shadow;
        v
    }

    /// Calls `f` for each row of `t`, with that row added to the row contexts.
    pub(in crate::preview::general) fn each_with<R>(
        &mut self,
        t: &Tab,
        s: &Scope,
        mut f: impl FnMut(&mut Self, &Scope) -> Result<R, Fail>,
    ) -> Result<Vec<R>, Fail> {
        let mut out = Vec::with_capacity(t.len());
        let mut rc: Vec<RowB> = s.rc.to_vec();
        self.tick(t.len())?;
        self.trace_one_by_one(t.len());
        // (what `ALLSELECTED` goes back to: the iterated rows in the place of the row)
        let own = if self.shadow {
            #[cfg(test)]
            SHADOWS.with(|c| c.set(c.get().saturating_add(1)));
            // rows without model lineage (GENERATESERIES, CALENDAR…) filter nothing
            let lineage = match t {
                Tab::Rows { .. } => true,
                Tab::Tuples { cols, .. } => cols.iter().any(|c| c.lin.is_some()),
            };
            match lineage {
                true => Some(s.fc.going_back_to(self.shadow_of(s.fc, t)?)),
                false => None,
            }
        } else {
            None
        };
        let fc = own.as_ref().unwrap_or(s.fc);
        let mut failed = None;
        for i in 0..t.len() {
            let pushed = push_row(t, i, &mut rc);
            let inner = Scope { rc: &rc, fc, ..*s };
            let v = f(self, &inner);
            rc.truncate(rc.len().saturating_sub(pushed));
            match v {
                Ok(v) => out.push(v),
                Err(e) => {
                    failed = Some(e);
                    break;
                }
            }
        }
        match failed {
            Some(e) => Err(e),
            None => Ok(out),
        }
    }

    /// `CONCATENATEX(table, expr [, delimiter [, orderBy [, ASC|DESC]]…])`: the text of `expr`
    /// for each row, joined by `delimiter`, rows sorted by the order keys (stable; table order
    /// otherwise); blank for an empty table.
    pub(in crate::preview::general) fn concatenatex(
        &mut self,
        args: &[Option<Expr>],
        s: &Scope,
    ) -> Result<V, Fail> {
        let t = self.table(need(args, 0, "CONCATENATEX")?, s)?;
        let body = need(args, 1, "CONCATENATEX")?;
        let delim = match arg(args, 2) {
            Some(d) => text_of(&self.scalar(d, s)?),
            None => String::new(),
        };
        let keys = joined_order(args);
        let mut read: Vec<&Expr> = vec![body];
        read.extend(keys.iter().map(|(k, _)| *k));
        let t = self.level_view_of(t, &read)?;
        let rows = self.each_with(&t, s, |eng, inner| {
            let v = eng.scalar(body, inner)?;
            let mut ks = Vec::with_capacity(keys.len());
            for (k, _) in &keys {
                ks.push(eng.scalar(k, inner)?);
            }
            Ok((v, ks))
        })?;
        let descending: Vec<bool> = keys.iter().map(|(_, desc)| *desc).collect();
        self.joined(&rows, &descending, &delim)
    }

    /// `RANKX`: one more than the values before that of the row. NaN is before none and none before it, but from the
    /// greatest down it is counted before a number that another one precedes (Power BI Desktop 2.161.851.0, 2026-12-29:
    /// NaN, 2, 1 and 0.5 are 1, 1, 3 and 4; the other direction and `DENSE` were not asked).
    pub(in crate::preview::general) fn rankx(&mut self, args: &[Option<Expr>], s: &Scope) -> Result<V, Fail> {
        let t = self.table(need(args, 0, "RANKX")?, s)?;
        let body = need(args, 1, "RANKX")?;
        let vals = self.each(&t, body, s)?;
        let v = match arg(args, 2) {
            Some(x) => self.scalar(x, s)?,
            None => self.scalar(body, s)?,
        };
        let asc = match arg(args, 3) {
            None => false,
            Some(e) => match keyword(e).as_deref() {
                Some("ASC") => true,
                Some("DESC") => false,
                _ => truth(&self.scalar(e, s)?)?,
            },
        };
        let dense = dense_ties(args)?;
        let x = place_of(&v)?;
        ranked_by_value(&vals, x, asc, dense)
    }

    pub(in crate::preview::general) fn total_to_date(
        &mut self,
        e: &Expr,
        up: &str,
        args: &[Option<Expr>],
        s: &Scope,
    ) -> Result<V, Fail> {
        // a calendar reference: calendar-based time intelligence (`preview_eval_calendar.rs`)
        if let Some(cal) = arg(args, 1).and_then(|a| self.calendar_of(a)) {
            return self.calendar_total(up, &cal, args, s);
        }
        self.refuse_nested_calendar(up, arg(args, 1))?;
        if up == "TOTALWTD" {
            return dax_error(
                "TOTALWTD() needs a calendar: week functions only work with calendar-based time intelligence",
            );
        }
        let cargs = to_date_args(e, up, args)?;
        let fc = self.calc_ctx(&cargs, s)?;
        // (as in `CALCULATE`: the rows around became filters, which a measure does not turn a second time)
        let inner = Scope {
            fc: &fc,
            rc: &[],
            ..*s
        };
        self.scalar(need(args, 0, up)?, &inner)
    }

    pub(in crate::preview::general) fn related(&mut self, e: &Expr, s: &Scope) -> Result<V, Fail> {
        let c = self.col_arg(e, s.rc, "RELATED")?;
        // not from a row of the column's own table: an outer row context reaching it is taken
        // (Power BI Desktop 2.161.851.0, `tests/dax_related_active`, `rd-filter-iter-row`)
        self.related_value(c, s.rc, s.fc, false)
    }

    /// The value of column `c` on the row related (many-to-one) to the innermost row context
    /// that reaches `c`'s table through the relationships `fc` leaves usable
    /// ([`Self::expanded_in`]); `own`: a row of `c`'s own table gives its own value.
    pub(in crate::preview::general) fn related_value(
        &mut self,
        c: ColId,
        rc: &[RowB],
        fc: &FCtx,
        own: bool,
    ) -> Result<V, Fail> {
        let target = self.col_table(c)?;
        for b in rc.iter().rev() {
            let RowB::Row { table, row } = b else {
                continue;
            };
            if !own && *table == target {
                continue;
            }
            let path = self.expanded_in(fc, *table);
            let Some(hops) = hops_to(&path, target) else {
                continue;
            };
            let mut cur = Some(*row as usize);
            for r in hops {
                let Some(rel) = self.rels.get(r) else {
                    return internal();
                };
                let (fc, tc) = (rel.from, rel.to);
                let fd = self.col(fc)?;
                let map = self.rel_map(r, true)?;
                let td = self.col(tc)?;
                // the first row holding the key's code, from the column's table of first rows
                // (built once per column: one pass instead of a search of the rows per call)
                match td.rows_of_codes() {
                    Some(rows_of) => {
                        cur = cur.and_then(|rw| {
                            let code = fd.codes.get(rw)?;
                            let tcode = map.get(code as usize).copied().filter(|m| *m != NONE)?;
                            let r = rows_of.get(tcode as usize).copied().filter(|r| *r != u32::MAX)?;
                            Some(r as usize)
                        });
                        self.tick(1)?;
                    }
                    None => {
                        cur = cur.and_then(|rw| {
                            let code = fd.codes.get(rw)?;
                            let tcode = map.get(code as usize).copied().filter(|m| *m != NONE)?;
                            td.codes.iter().position(|x| *x == tcode)
                        });
                        self.tick(td.codes.len())?;
                    }
                }
            }
            return match cur {
                Some(rw) => {
                    let d = self.col(c)?;
                    let code = d.codes.get(rw).unwrap_or(0);
                    Ok(V::of_code(&d.values, code))
                }
                None => Ok(V::Blank),
            };
        }
        Err(self.unrelated(c))
    }

    /// The filter context of `CALCULATE(args[0], args[1..])` evaluated in `s`.
    pub(in crate::preview::general) fn calc_ctx(
        &mut self,
        args: &[Option<Expr>],
        s: &Scope,
    ) -> Result<FCtx, Fail> {
        let filters: Vec<&Expr> = args.iter().skip(1).flatten().collect();
        self.calc_ctx_with(&filters, Vec::new(), s)
    }

    /// The context of `CALCULATE(…, filters…, tabs…)`: the filter arguments `filters`, then
    /// tables already evaluated (`tabs`, each a filter argument, as the balance functions'
    /// dates).
    pub(in crate::preview::general) fn calc_ctx_with(
        &mut self,
        filters: &[&Expr],
        tabs: Vec<Tab>,
        s: &Scope,
    ) -> Result<FCtx, Fail> {
        self.calc_ctx_removing(filters, tabs, None, s)
    }

    /// [`Engine::calc_ctx_with`] for calendar-based time intelligence when `removed` is given: the
    /// filters on those columns are removed first (as a `REMOVEFILTERS` of them before the other
    /// arguments), and the tables' filters do not remove the rest of a date table's filters
    /// (its untagged columns keep theirs).
    pub(in crate::preview::general) fn calc_ctx_removing(
        &mut self,
        filters: &[&Expr],
        tabs: Vec<Tab>,
        removed: Option<HashSet<ColId>>,
        s: &Scope,
    ) -> Result<FCtx, Fail> {
        let mut effects = Vec::new();
        let calendar = removed.is_some();
        if let Some(r) = removed {
            effects.push(ArgEff::Remove(r));
        }
        // View as's hidden blank rows take the unmatched facts in filter arguments (Desktop
        // 2.160: `CALCULATE(…, ISBLANK(Dim[Key]))` keeps them though `VALUES` lists no blank)
        let shown = self.show_hidden_blank;
        self.show_hidden_blank = true;
        let mut failed = None;
        for a in filters {
            if let Err(e) = self.filter_arg(a, s, false, &mut effects) {
                failed = Some(e);
                break;
            }
        }
        self.show_hidden_blank = shown;
        if let Some(e) = failed {
            return Err(e);
        }
        for tab in tabs {
            let filters = self.tab_filters(s.fc, &tab)?;
            effects.push(if calendar {
                ArgEff::Set {
                    filters,
                    keep: false,
                    also_remove: Vec::new(),
                }
            } else {
                self.set_effect(filters, false)
            });
        }
        // (what is set and taken away here is so in what `ALLSELECTED` goes back to)
        let back = match self.shadow && !(self.all_written(s.fc) && s.rc.is_empty()) {
            true => {
                let written = effects.iter().filter(|e| !matches!(e, ArgEff::Back(..)));
                let written: Vec<ArgEff> = written.cloned().collect();
                let back = self.back_of(s.fc);
                Some(match written.is_empty() {
                    true => back,
                    false => self.with_effects(written, back)?,
                })
            }
            false => None,
        };
        let fc = if s.rc.is_empty() {
            s.fc.child()
        } else {
            self.transitioned(s.fc, s.rc)?
        };
        let mut fc = self.with_effects(effects, fc)?;
        if let Some(back) = back {
            fc.back = Some(Rc::new(back));
        }
        Ok(fc)
    }

    pub(in crate::preview::general) fn filter_arg(
        &mut self,
        e: &Expr,
        s: &Scope,
        keep: bool,
        out: &mut Vec<ArgEff>,
    ) -> Result<(), Fail> {
        if let Expr::Call { name, args, .. } = e
            && name.eq_ignore_ascii_case("KEEPFILTERS")
        {
            return self.filter_arg(need(args, 0, "KEEPFILTERS")?, s, true, out);
        }
        if self.modifier(e, (s.fc, s.rc), out)? {
            return Ok(());
        }
        // a calendar-based time intelligence function (`preview_eval_calendar.rs`)
        if self.calendar_filter(e, s, keep, out)? {
            return Ok(());
        }
        let tab = if self.is_table_expr(e, s.env) {
            self.table(e, s)?
        } else {
            self.predicate_table(e, s)?
        };
        let rels = self.rels_of_rows(e, s, 0);
        let filters = match rels.filter(|_| matches!(tab, Tab::Rows { .. })) {
            Some(rels) => {
                let there = FCtx { rels, ..s.fc.child() };
                self.tab_filters(&there, &tab)?
            }
            None => self.tab_filters(s.fc, &tab)?,
        };
        out.push(self.set_effect(filters, keep));
        Ok(())
    }

    /// The table `e` of the variable `name` as a filter argument reads it, to stand before the variable: with the blank members that roles hide, as the same table
    /// written there has them (Desktop 2.160, `CALCULATE([Total], VALUES(Region[Region]))` of `tests/dax_rls`; G934). `None`: no
    /// table, or as elsewhere.
    pub(in crate::preview::general) fn listed_in_a_filter(
        &mut self,
        name: &str,
        e: &Expr,
        s: &Scope,
    ) -> Option<(String, Bind)> {
        if self.show_hidden_blank
            || !self.tabs.iter().any(|t| t.hidden_blank)
            || !self.is_table_expr(e, s.env)
        {
            return None;
        }
        self.show_hidden_blank = true;
        let made = self.table(e, s);
        self.show_hidden_blank = false;
        // (its error is told where it is evaluated for itself)
        made.ok().map(|t| (in_a_filter(name), Bind::T(t)))
    }

    /// A boolean filter argument as the table `FILTER(ALL(columns), predicate)`.
    pub(in crate::preview::general) fn predicate_table(&mut self, e: &Expr, s: &Scope) -> Result<Tab, Fail> {
        let mut found: Vec<ColId> = Vec::new();
        self.predicate_cols(e, &mut found, 0)?;
        let Some(first) = found.first().copied() else {
            return unsupported("a CALCULATE filter that references no column");
        };
        let t = self.col_table(first)?;
        for c in &found {
            if self.col_table(*c)? != t {
                return unsupported("a CALCULATE filter over columns of several tables");
            }
        }
        let all = self.all_tuples(&found)?;
        self.filter_tab(&all, e, s)
    }

    /// The rows of `t` where `pred` is true.
    pub(in crate::preview::general) fn filter_tab(
        &mut self,
        t: &Tab,
        pred: &Expr,
        s: &Scope,
    ) -> Result<Tab, Fail> {
        let keep = self.each(t, pred, s)?;
        let mut picked = Vec::new();
        for (i, k) in keep.iter().enumerate() {
            if truth(k)? {
                picked.push(i);
            }
        }
        Ok(subset(t, &picked))
    }

    /// The table `e` evaluates to, counted against the query's memory cap while it lives
    /// (`preview_eval_mem.rs`).
    pub(in crate::preview::general) fn table(&mut self, e: &Expr, s: &Scope) -> Result<Tab, Fail> {
        let t = self.roomy(|eng| eng.table_of(e, s))?;
        if self.mem.on() {
            let n = t.len();
            self.hold_tab(&t, &|| format!("the table of {} ({n} rows)", expr_label(e)))?;
        }
        Ok(t)
    }

    pub(in crate::preview::general) fn table_of(&mut self, e: &Expr, s: &Scope) -> Result<Tab, Fail> {
        self.deeper(false, |eng| eng.table_in(e, s))
    }

    fn table_in(&mut self, e: &Expr, s: &Scope) -> Result<Tab, Fail> {
        match e {
            Expr::Name { name, .. } => {
                let lower = name.to_lowercase();
                if let Some(t) = self.held_for_a_filter(name, s.env) {
                    return Ok(t);
                }
                if let Some((_, b)) = s.env.iter().rev().find(|(n, _)| *n == lower) {
                    return match b {
                        Bind::T(t) => Ok(t.clone()),
                        Bind::L(l) => l.cell.get().map_or_else(internal, |t| Ok(t.clone())),
                        Bind::S(_) | Bind::C(_) | Bind::D(_) => {
                            unsupported(format!("`{name}` is a scalar where a table is expected"))
                        }
                    };
                }
                match self.table_id(name) {
                    Some(t) => {
                        let rows = self.visible_rows(s.fc, t)?;
                        Ok(Tab::rows_of(t, rows))
                    }
                    None => unsupported(format!("unknown table `{name}`")),
                }
            }
            Expr::TableCtor { rows, .. } => {
                let mut out = Vec::with_capacity(rows.len());
                for r in rows {
                    out.push(match r {
                        Expr::Tuple { items, .. } => items
                            .iter()
                            .map(|i| self.scalar(i, s))
                            .collect::<Result<_, _>>()?,
                        other => vec![self.scalar(other, s)?],
                    });
                }
                self.constructed(rows, out)
            }
            Expr::Var { bindings, body, .. } => {
                let mut env = s.env.clone();
                for b in bindings {
                    let filled = self.listed_in_a_filter(&b.name, &b.value, &Scope { env: &env, ..*s });
                    env.extend(filled);
                    let val = {
                        let inner = Scope { env: &env, ..*s };
                        if self.is_table_expr(&b.value, &env) {
                            self.table_bind(&b.value, &inner)?
                        } else {
                            self.scalar_bind(&b.value, &inner)?
                        }
                    };
                    env.push((b.name.to_lowercase(), val));
                }
                let inner = Scope { env: &env, ..*s };
                self.table(body, &inner)
            }
            Expr::Call { name, args, .. } => self.table_call(name, args, s),
            _ => unsupported("an expression that is not a table where a table is expected"),
        }
    }

    pub(in crate::preview::general) fn table_call(
        &mut self,
        name: &str,
        args: &[Option<Expr>],
        s: &Scope,
    ) -> Result<Tab, Fail> {
        let up = name.to_ascii_uppercase();
        match up.as_str() {
            "FILTER" => {
                let t = self.table(need(args, 0, &up)?, s)?;
                let pred = need(args, 1, &up)?;
                if matches!(t, Tab::Tuples { levels: Some(_), .. }) {
                    // the rows of a SUMMARIZE with ROLLUP keep their levels, with the columns
                    // the condition reads (`preview_eval_levels.rs`)
                    let keep = self.each(&t, pred, s)?;
                    let mut picked = Vec::new();
                    for (i, k) in keep.iter().enumerate() {
                        if truth(k)? {
                            picked.push(i);
                        }
                    }
                    let out = subset(&t, &picked);
                    return self.keep_levels(&t, out, Some(&picked), &[pred]);
                }
                self.filter_tab(&t, pred, s)
            }
            "VALUES" | "DISTINCT" => match need(args, 0, &up)? {
                e @ Expr::Column { table, name, .. }
                    if table.is_some() || self.ext_value(name, s.rc).is_none() =>
                {
                    let c = self.col_arg(e, s.rc, &up)?;
                    let codes = self.values_codes(s.fc, c, up == "VALUES")?;
                    let d = self.col(c)?;
                    Ok(Tab::of_codes(c, d, codes))
                }
                other => self.values_table(&up, other, s),
            },
            // filters to remove, not a table (docs/dev/dax-oracle.md, `runtime-misplaced-filter-modifier`)
            "REMOVEFILTERS" | "ALLCROSSFILTERED" => {
                dax_error(format!("{up}() can only be used as a filter argument"))
            }
            "ALL" | "ALLNOBLANKROW" | "ALLSELECTED" => {
                let of = match need(args, 0, &up)? {
                    Expr::Name { name, .. } => match self.table_id(name) {
                        Some(t) => context::Every::Rows(t),
                        None => return unsupported(format!("{up}() of `{name}`")),
                    },
                    _ => {
                        let mut cols = Vec::new();
                        for a in args.iter().flatten() {
                            cols.push(self.col_arg(a, s.rc, &up)?);
                        }
                        context::Every::Values(cols)
                    }
                };
                self.every(&up, &of, s.fc)
            }
            "CALCULATETABLE" => {
                let fc = self.calc_ctx(args, s)?;
                let inner = Scope {
                    fc: &fc,
                    rc: &[],
                    ..*s
                };
                self.table(need(args, 0, &up)?, &inner)
            }
            "KEEPFILTERS" | "EVALUATEANDLOG" => self.table(need(args, 0, &up)?, s),
            "TABLEOF" => {
                let t = self.table_of_ref(need(args, 0, &up)?, s)?;
                let rows = self.visible_rows(s.fc, t)?;
                Ok(Tab::rows_of(t, rows))
            }
            "DETAILROWS" => self.detail_rows(need(args, 0, &up)?, s),
            "LINEST" | "LINESTX" => self.linest(&up, args, s),
            "COLUMNSTATISTICS" => self.column_statistics(!s.fc.filters.is_empty()),
            // which points are kept is not described; none, when none is asked for, is
            "SAMPLECARTESIANPOINTSBYCOVER" => {
                let size = num(&self.scalar(need(args, 0, &up)?, s)?)?.unwrap_or(0.0);
                let t = self.table(need(args, 1, &up)?, s)?;
                if size <= 0.0 {
                    Ok(subset(&t, &[]))
                } else {
                    unsupported(format!(
                        "{up}(): the reference does not say which points it keeps"
                    ))
                }
            }
            // Desktop's line charts sample a large axis down to `size` points; a table that is
            // not larger is returned as it is (Desktop 2.159). Sampling itself is not evaluated.
            "SAMPLEAXISWITHLOCALMINMAX" => {
                let size = num(&self.scalar(need(args, 0, &up)?, s)?)?.unwrap_or(0.0);
                let t = self.table(need(args, 1, &up)?, s)?;
                if (t.len() as f64) <= size {
                    Ok(t)
                } else {
                    unsupported(format!(
                        "SAMPLEAXISWITHLOCALMINMAX() sampling {} rows down to {size}",
                        t.len()
                    ))
                }
            }
            "TREATAS" => {
                let t = self.table(need(args, 0, &up)?, s)?;
                let rows = self.tab_values(&t)?;
                let mut cols = Vec::new();
                for a in args.iter().skip(1).flatten() {
                    cols.push(TCol::of(self.col_arg(a, s.rc, &up)?));
                }
                if rows.first().is_some_and(|r| r.len() != cols.len()) {
                    return dax_error("TREATAS() column count does not match the table");
                }
                Ok(Tab::Tuples {
                    cols: Arc::new(cols),
                    rows,
                    levels: None,
                })
            }
            _ if window::handles_table(&up) => self.window_table(&up, args, s),
            _ if pick::handles_table(&up) => self.pick_table(&up, args, s),
            _ => match self.table_function(&up, args, s)? {
                Some(t) => Ok(t),
                None => match self.more_table(&up, args, s)? {
                    Some(t) => Ok(t),
                    None => match self.info_table(&up, args, s)? {
                        Some(t) => Ok(t),
                        None => self.time_intelligence(&up, args, s),
                    },
                },
            },
        }
    }

    /// `DETAILROWS([Measure])`: the table of the measure's detail rows expression, its table's when it
    /// has none, else the rows of its table
    /// (<https://learn.microsoft.com/dax/detailrows-function-dax>, read 2026-12-23).
    pub(in crate::preview::general) fn detail_rows(&mut self, e: &Expr, s: &Scope) -> Result<Tab, Fail> {
        let body = match self.detail_expression(e)? {
            Ok(body) => body,
            Err(t) => {
                let rows = self.visible_rows(s.fc, t)?;
                return Ok(Tab::rows_of(t, rows));
            }
        };
        // (evaluated where the call stands, as the measure is: its row contexts filter)
        let fc = self.transitioned(s.fc, s.rc)?;
        let env = Env::new();
        let inner = Scope {
            fc: &fc,
            rc: &[],
            env: &env,
        };
        self.deeper(true, |eng| eng.table(&body, &inner))
    }

    /// The date column and the sorted values of a `dates` argument, with their times of day.
    pub(in crate::preview::general) fn date_values_arg(
        &mut self,
        e: &Expr,
        s: &Scope,
        f: &str,
    ) -> Result<(ColId, Vec<f64>), Fail> {
        let (c, vals): (ColId, Vec<V>) = match e {
            Expr::Column { table, name, .. } if self.measure_def(table.as_deref(), name).is_none() => {
                let c = self.resolve_col(e, table.as_deref(), name, s.rc)?;
                // a column argument is CALCULATETABLE(DISTINCT(column)): context transition
                let codes = if s.rc.is_empty() {
                    self.values_codes(s.fc, c, false)?
                } else {
                    let fc = self.transitioned(s.fc, s.rc)?;
                    self.values_codes(&fc, c, false)?
                };
                let vals = codes
                    .iter()
                    .map(|code| self.value_of_code(c, *code))
                    .collect::<Result<_, _>>()?;
                (c, vals)
            }
            other => match self.table(other, s)? {
                Tab::Tuples { cols, rows, .. } if cols.len() == 1 => match cols.first().and_then(|c| c.lin) {
                    Some(c) => (c, rows.iter().filter_map(|r| r.first().cloned()).collect()),
                    None => return unsupported(format!("{f}() of a table without a date column")),
                },
                _ => return unsupported(format!("{f}() of a table that is not one date column")),
            },
        };
        let mut dates: Vec<f64> = vals
            .iter()
            .filter_map(|v| num(v).ok().flatten())
            .filter(|x| x.is_finite() && x.abs() < 3_000_000.0)
            .collect();
        dates.sort_unstable_by(f64::total_cmp);
        Ok((c, dates))
    }

    /// The date column and the sorted days of a `dates` argument.
    pub(in crate::preview::general) fn dates_arg(
        &mut self,
        e: &Expr,
        s: &Scope,
        f: &str,
    ) -> Result<(ColId, Vec<i64>), Fail> {
        let (c, dates) = self.date_values_arg(e, s, f)?;
        let mut days: Vec<i64> = dates.into_iter().map(|x| x.floor() as i64).collect();
        days.dedup();
        Ok((c, days))
    }

    /// The fiscal year end (month, day) of an optional `year_end_date` argument.
    pub(in crate::preview::general) fn year_end(
        &mut self,
        e: Option<&Expr>,
        s: &Scope,
    ) -> Result<(i64, i64), Fail> {
        let Some(e) = e else {
            return Ok((12, 31));
        };
        let v = self.scalar(e, s)?;
        self.year_end_of(v)
    }

    pub(in crate::preview::general) fn time_intelligence(
        &mut self,
        up: &str,
        args: &[Option<Expr>],
        s: &Scope,
    ) -> Result<Tab, Fail> {
        let f = up;
        // a calendar reference: calendar-based time intelligence (`preview_eval_calendar.rs`)
        if calendar_ti::takes_calendar(up)
            && let Some(cal) = arg(args, 0).and_then(|a| self.calendar_of(a))
        {
            return Ok(self.calendar_table(up, &cal, args, s)?.0);
        }
        if calendar_ti::takes_calendar(up) {
            self.refuse_nested_calendar(up, arg(args, 0))?;
        }
        if matches!(
            up,
            "DATESWTD" | "STARTOFWEEK" | "ENDOFWEEK" | "PREVIOUSWEEK" | "NEXTWEEK"
        ) {
            return dax_error(format!(
                "{up}() needs a calendar: week functions only work with calendar-based time intelligence"
            ));
        }
        match up {
            _ if moves_dates(up) => {
                let (c, d) = self.dates_arg(need(args, 0, f)?, s, f)?;
                let shift = match up {
                    "DATEADD" | "PARALLELPERIOD" => {
                        let k = self.int_arg(need(args, 1, f)?, s)?;
                        (k, self.interval(arg(args, 2), f)?)
                    }
                    _ => (0, Interval::Day),
                };
                if d.is_empty() {
                    return Ok(Tab::empty_of(c));
                }
                if up == "PARALLELPERIOD" && shift.1 == Interval::Day {
                    return unsupported("PARALLELPERIOD() by day");
                }
                if self.takes_no_hole(up, c) && breaks_off(d.iter().copied(), &self.all_dates(c)?) {
                    return Err(broken_off(up));
                }
                let year_end = match up {
                    "DATESYTD" | "PREVIOUSYEAR" | "NEXTYEAR" => self.year_end(arg(args, 1), s)?,
                    _ => (12, 31),
                };
                self.dates_in(c, &moved_dates(up, &d, shift, year_end))
            }
            "DATESINPERIOD" => {
                let c = self.col_arg(need(args, 0, f)?, s.rc, f)?;
                let Some(start) = self.day_arg(need(args, 1, f)?, s)? else {
                    return Ok(Tab::empty_of(c));
                };
                let k = self.int_arg(need(args, 2, f)?, s)?;
                let iv = self.interval(arg(args, 3), f)?;
                match period_from(start, k, iv) {
                    Some(range) => self.dates_in(c, &[range]),
                    None => Ok(Tab::empty_of(c)),
                }
            }
            "DATESBETWEEN" => {
                let c = self.col_arg(need(args, 0, f)?, s.rc, f)?;
                let all = self.all_dates(c)?;
                let lo = match self.day_arg(need(args, 1, f)?, s)? {
                    Some(x) => x,
                    None => all.first().map_or(0, |p| p.0),
                };
                let hi = match self.day_arg(need(args, 2, f)?, s)? {
                    Some(x) => x,
                    None => all.last().map_or(0, |p| p.0),
                };
                self.dates_in(c, &[(lo, hi)])
            }
            "FIRSTDATE" | "LASTDATE" => {
                // (one value of the column, the earliest or latest in context: a day may have several)
                let (c, d) = self.date_values_arg(need(args, 0, f)?, s, f)?;
                let pick = if up == "FIRSTDATE" { d.first() } else { d.last() };
                Ok(Tab::tuples(
                    vec![TCol::of(c)],
                    pick.map(|x| vec![V::Date(*x)]).into_iter().collect(),
                ))
            }
            "STARTOFMONTH" | "STARTOFQUARTER" | "STARTOFYEAR" | "ENDOFMONTH" | "ENDOFQUARTER"
            | "ENDOFYEAR" => {
                let (c, d) = self.dates_arg(need(args, 0, f)?, s, f)?;
                let start = up.starts_with("START");
                let pivot = if start { d.first() } else { d.last() };
                let Some(&x) = pivot else {
                    return Ok(Tab::empty_of(c));
                };
                let ye = match up.ends_with("YEAR") {
                    true => self.year_end(arg(args, 1), s)?,
                    false => (12, 31),
                };
                let (lo, hi) = period_around(up, x, ye);
                let Tab::Tuples { rows, .. } = self.dates_in(c, &[(lo, hi)])? else {
                    return internal();
                };
                let one = if start { rows.first() } else { rows.last() };
                Ok(Tab::tuples(vec![TCol::of(c)], one.cloned().into_iter().collect()))
            }
            _ => unsupported(format!("{up}() is not evaluated by the preview")),
        }
    }
}

impl Engine<'_, '_> {
    /// [`iterate_agg`] of the values of `body` over `src`, whole numbers added as such.
    pub(in crate::preview::general) fn iterate_agg(
        &mut self,
        f: &str,
        vals: Vec<V>,
        (src, body): (&Expr, &Expr),
        env: &Env,
    ) -> Result<V, Fail> {
        let lang = self.lang;
        let vals = self.as_currency(f, vals, |v| v, (src, body), env);
        iterate_typed(lang, f, vals, || self.iterated_whole(src, body, env))
    }
}
