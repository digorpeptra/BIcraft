//! The judge of the tests: DAX evaluated one row and one cell at a time, with nothing shared between them, as the answers of
//! the plan by blocks are compared with (`docs/dev/engine.md`, "The judge of the tests"). The evaluations of a thread whose storage engine is
//! off ([`super::set_storage_engine`]) ask it for whatever the product asks of the plan (`preview_eval_batch_callers.rs`).
//!
//! Role: evaluate dax-expression row (in tests)

use bicraft_dax::ast::{Define, EvaluateStatement, Expr, Query};
use bicraft_model::DataType;

use super::batch::callers::{InCells, Item, RowValues, Values};
use super::batch::{Answered, Answers, Failure, Wrong, carried};
use super::values::Reads;
use super::{
    Bind, ColId, Combos, Engine, Env, FCtx, Fail, RowB, Scope, TCol, Tab, TabId, V, dax_error, query,
};

/// The value of a cell or a row, or the error it is; `Err`: what ends the evaluation.
fn value(made: Result<V, Fail>) -> Result<Result<V, Wrong>, Fail> {
    match made {
        Ok(v) => Ok(Ok(v)),
        Err(e) => carried(e).map(Err),
    }
}

/// The scope of a question of its own, under `fc` and in the rows `rc`.
fn scope<'s>(fc: &'s FCtx, rc: &'s [RowB], env: &'s Env) -> Scope<'s> {
    Scope { fc, rc, env }
}

impl Engine<'_, '_> {
    /// Whether this evaluation is the judge's.
    pub(super) fn is_judge(&self) -> bool {
        self.store.is_none()
    }

    /// What each statement of `q` gives, its definitions made first.
    pub(super) fn judged_query(&mut self, q: &Query, text: &str) -> Result<Answers, Failure> {
        let fc = FCtx::default();
        let mut env = Env::new();
        for d in &q.defines {
            let made = match d {
                Define::Var { name, expr, .. } => self.judged_var(name, expr, &mut env),
                Define::Table {
                    name, expr, shape, ..
                } => self.table(expr, &scope(&fc, &[], &env)).and_then(|t| {
                    let t = match shape {
                        None => t,
                        Some(shape) => query::shape_over(self, name, &t, shape, &q.defines, text)?,
                    };
                    self.add_query_table(name, &t)?;
                    self.heed_measure_names(name, q, text);
                    Ok(())
                }),
                // (evaluated with its table)
                Define::Column { table, .. } if query::shaped(&q.defines, table) => Ok(()),
                Define::Column {
                    table, name, expr, ..
                } => self.judged_column(table, name, expr, &env).map(|()| {
                    self.heed_measure_names(table, q, text);
                }),
                Define::Measure { .. } | Define::Function { .. } => Ok(()),
            };
            let of = || match d {
                Define::Column { table, name, .. } => format!("COLUMN {table}[{name}]"),
                Define::Var { name, .. }
                | Define::Table { name, .. }
                | Define::Measure { name, .. }
                | Define::Function { name, .. } => format!("{} {name}", d.kind().to_uppercase()),
            };
            made.map_err(|f| (Some(of()), f))?;
        }
        Ok(q.statements
            .iter()
            .map(|s| self.judged_statement(s, &env))
            .collect())
    }

    /// Adds the variable `name` of a query to `env`.
    fn judged_var(&mut self, name: &str, e: &Expr, env: &mut Env) -> Result<(), Fail> {
        let fc = FCtx::default();
        let filled = self.listed_in_a_filter(name, e, &scope(&fc, &[], env));
        let (made, cols, ty) = if self.is_table_expr(e, env) {
            let t = self.table(e, &scope(&fc, &[], env))?;
            let cols = self.tab_cols(&t);
            (Bind::T(t), Some(cols), None)
        } else {
            let v = self.scalar_bind(e, &scope(&fc, &[], env))?;
            let ty = match &v {
                Bind::D(_) => Some(DataType::Double),
                _ => self.static_type(e, 0),
            };
            (v, None, ty)
        };
        self.define_type(name.to_string(), cols, ty);
        env.extend(filled);
        env.push((name.to_lowercase(), made));
        Ok(())
    }

    /// Adds the column `table[name]` of a query, computed row by row.
    fn judged_column(&mut self, table: &str, name: &str, e: &Expr, env: &Env) -> Result<(), Fail> {
        let made = query::open_column(self, table, name, e)?;
        let fc = FCtx::default();
        let mut values = Vec::new();
        for row in (0..self.rows(made.table)?).filter_map(|r| u32::try_from(r).ok()) {
            self.tick(1)?;
            let rc = [RowB::Row {
                table: made.table,
                row,
            }];
            values.push(self.scalar(&made.expr, &scope(&fc, &rc, env))?.stored()?);
        }
        query::close_column(self, &made, values, None)
    }

    /// The table of a statement, with its keys that are none of its columns evaluated in each of its rows.
    fn judged_statement(&mut self, stmt: &EvaluateStatement, env: &Env) -> Result<Answered, Fail> {
        let fc = FCtx::default();
        let s = scope(&fc, &[], env);
        let tab = self.table(&stmt.expr, &s)?;
        let cols = self.tab_cols(&tab);
        let mut keys = Vec::new();
        for k in &stmt.order_by {
            let own =
                matches!(tab, Tab::Tuples { .. }).then(|| query::result_column_key(self, &cols, &k.expr));
            if own.flatten().is_none() {
                keys.push(self.each_with(&tab, &s, |eng, inner| value(eng.scalar(&k.expr, inner)))?);
            }
        }
        // (one that names a parameter of the query is refused where the answer is put in order)
        let start = stmt.start_at.iter().map(|e| value(self.scalar(e, &s)));
        let start = start.collect::<Result<_, _>>()?;
        Ok(Answered::judged(tab, keys, start))
    }

    /// The table `e`, nothing filtering.
    pub(super) fn judged_table(&mut self, e: &Expr) -> Result<Tab, Fail> {
        self.table(e, &scope(&FCtx::default(), &[], &Env::new()))
    }

    /// The value of `e` in each of the rows `rows` of `t` (`None`: in every one), nothing filtering.
    pub(super) fn judged_rows(
        &mut self,
        t: TabId,
        e: &Expr,
        rows: Option<&[u32]>,
    ) -> Result<RowValues, Fail> {
        let all: Vec<u32> = match rows {
            Some(rows) => rows.to_vec(),
            None => (0..self.rows(t)?).filter_map(|r| u32::try_from(r).ok()).collect(),
        };
        // (no function iterates these rows: `ALLSELECTED` has none to go back to, whose filters would read each column of the
        // table, the one being computed too)
        let (fc, env) = (FCtx::default(), Env::new());
        let mut made = Vec::with_capacity(all.len());
        for row in all {
            self.tick(1)?;
            let rc = [RowB::Row { table: t, row }];
            made.push(value(self.scalar(e, &scope(&fc, &rc, &env)))?);
        }
        Ok(RowValues::of(&made))
    }

    /// The value of `e` in each of the rows `rows` of `t` under the scope `s`.
    pub(super) fn judged_part(
        &mut self,
        t: TabId,
        rows: &[u32],
        e: &Expr,
        s: &Scope,
    ) -> Result<Values, Fail> {
        self.each_with(&Tab::rows_of(t, rows.to_vec()), s, |eng, inner| {
            value(eng.scalar(e, inner))
        })
    }

    /// The value of `e` in the row `vals` of the columns `cols`, nothing filtering.
    pub(super) fn judged_row(&mut self, cols: Vec<TCol>, vals: Vec<V>, e: &Expr) -> Result<V, Fail> {
        let rc = [RowB::Tuple {
            vals,
            cols: std::sync::Arc::new(cols),
        }];
        self.scalar(e, &scope(&FCtx::default(), &rc, &Env::new()))
    }

    /// The values of `items` in the cells `combos` of the columns `groups`, under `base`.
    pub(super) fn judged_cells(
        &mut self,
        items: &[Item],
        base: &FCtx,
        groups: &[ColId],
        combos: &Combos,
    ) -> Result<InCells, Fail> {
        let mut made: Vec<Values> = items.iter().map(|_| Vec::with_capacity(combos.len())).collect();
        let cuts = self.cuts(base, groups)?;
        for cand in combos.iter() {
            let mut fc = base.child();
            for (c, code) in groups.iter().zip(cand) {
                fc.filters.push(self.codes_filter(*c, &[*code])?);
            }
            for cut in &cuts {
                fc.filters.extend(self.cut_filters(cut, cand, base)?);
            }
            for (item, made) in items.iter().zip(&mut made) {
                let env = Env::new();
                let s = scope(&fc, &[], &env);
                let v = match item {
                    Item::Measure(def) => self.eval_measure(def, &s),
                    Item::Agg(agg, c) => self.aggregate(*agg, *c, &fc),
                    Item::Format(def) => self.format_of(def, &fc),
                };
                made.push(value(v)?);
            }
        }
        Ok(InCells::of(&made, combos.len()))
    }
}

impl<'c, 'a: 'c> Reads<'c, 'a> for Engine<'c, 'a> {
    #[inline]
    fn scalar(&mut self, e: &Expr, s: &Scope) -> Result<V, Fail> {
        Engine::scalar(self, e, s)
    }

    fn listed(&mut self, f: &str, e: &Expr, s: &Scope) -> Result<Vec<Vec<V>>, Fail> {
        let t = self.table(e, s)?;
        if self.tab_cols(&t).len() > 1 {
            return dax_error(format!("{f}(): the holidays must be a table of one column"));
        }
        Ok(self.tab_values(&t)?.to_vec())
    }

    #[inline]
    fn eng(&mut self) -> &mut Engine<'c, 'a> {
        self
    }
}
