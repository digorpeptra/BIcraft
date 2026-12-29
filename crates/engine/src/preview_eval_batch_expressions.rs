//! An aggregation of an expression over the rows of a table (`SUMX(Sales, Sales[Qty] * RELATED(Prod[Price]))`), in the
//! plan by blocks (`docs/batch-evaluation.md`): asked of the store whole, as that of a column is, for every cell at once.
//! Filter, value, cell and sum are then one pass over blocks, and nothing as long as the table is made between them.
//!
//! Role: aggregate row value (fast-path)

use std::hash::{Hash as _, Hasher as _};

use bicraft_dax::ast::Expr;
use bicraft_env::seams::Seam;
use bicraft_model::DataType;

use super::super::super::storage::{pure_function, word_argument};
use super::super::plan::Planner;
use super::*;

/// How deep an expression is looked into.
const MAX_DEPTH: usize = 48;
/// A text column of at most so many values is read by a function in no time, whatever the rows are. Beyond that it is left to
/// the plan, whose functions of texts are made for it: what the store does not compute itself (`IFERROR`, `VALUE`) is asked of
/// the evaluator there, once for each value, on one thread.
const FEW_TEXTS: Seam = Seam::new(
    "batch::expressions::FEW_TEXTS",
    if cfg!(test) { 8 } else { 1 << 16 },
)
.or(1 << 16);

/// Most cells whose values are kept for the next question that asks them.
const MOST_KEPT: usize = 1 << 16;

#[cfg(test)]
thread_local! {
    /// The aggregations of expressions whose values were kept.
    pub(in super::super) static AGAIN: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    static HITS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// How many aggregations of expressions the store answered.
#[cfg(test)]
pub(in super::super) fn expression_hits() -> usize {
    HITS.with(std::cell::Cell::get)
}

impl Planner<'_, '_, '_> {
    /// Whether `e` reads nothing but the columns of the row it is computed for, or of a row that one leads to: neither a
    /// measure, nor an aggregation, which the filters around it would change, nor a variable but those `e` defines itself.
    pub(in super::super) fn of_the_row(&mut self, e: &Expr, depth: usize) -> bool {
        self.of_the_row_with(e, &mut Vec::new(), depth)
    }

    /// [`Planner::of_the_row`] beneath the variables `own`, which are of the row themselves.
    fn of_the_row_with<'e>(&mut self, e: &'e Expr, own: &mut Vec<&'e str>, depth: usize) -> bool {
        let Some(d) = depth.checked_add(1).filter(|d| *d < MAX_DEPTH) else {
            return false;
        };
        match e {
            Expr::Number { .. } | Expr::Str { .. } | Expr::Date { .. } | Expr::Bool { .. } => true,
            Expr::Column {
                table: Some(t),
                name,
                variation: None,
                ..
            } => self.eng.measure_def(Some(t), name).is_none() && self.eng.col_id(t, name).is_some(),
            Expr::Name { name, .. } => own.iter().any(|v| v.eq_ignore_ascii_case(name)),
            Expr::Unary { operand, .. } => self.of_the_row_with(operand, own, d),
            Expr::Binary { lhs, rhs, .. } => {
                self.of_the_row_with(lhs, own, d) && self.of_the_row_with(rhs, own, d)
            }
            Expr::Chain { operands, .. } => operands.iter().all(|x| self.of_the_row_with(x, own, d)),
            Expr::Var { bindings, body, .. } => {
                let around = own.len();
                let read = bindings.iter().all(|b| {
                    let read = self.of_the_row_with(&b.value, own, d);
                    own.push(&b.name);
                    read
                }) && self.of_the_row_with(body, own, d);
                own.truncate(around);
                read
            }
            Expr::Call { name, args, .. } => {
                let up = name.to_ascii_uppercase();
                // (the unit of `DATEDIFF` is a word, which the store knows)
                let word = |i: usize| up == "DATEDIFF" && word_argument(&up, i);
                (up == "RELATED" || pure_function(&up, args.len()))
                    && (0..)
                        .zip(args)
                        .filter_map(|(i, a)| a.as_ref().filter(|_| !word(i)))
                        .all(|a| self.of_the_row_with(a, own, d))
            }
            _ => false,
        }
    }

    /// Whether `e` is the rows of a table of the model, or those of them that conditions on the row keep.
    pub(in super::super) fn rows_of_a_table(&mut self, e: &Expr, depth: usize) -> bool {
        match e {
            Expr::Name { name, .. } => !self.names_a_variable(name) && self.eng.table_id(name).is_some(),
            Expr::Call { name, args, .. } if name.eq_ignore_ascii_case("FILTER") && depth < MAX_DEPTH => {
                matches!(args.as_slice(), [Some(src), Some(x)]
                    if self.rows_of_a_table(src, depth.saturating_add(1)) && self.of_the_row(x, 0))
            }
            _ => false,
        }
    }
}

impl Run<'_, '_, '_> {
    /// Whether a function in `e` reads a column of many texts (`within`: `e` is in such a function).
    fn reads_many_texts(&mut self, e: &Expr, within: bool, depth: usize) -> Out<bool> {
        let Some(d) = depth.checked_add(1).filter(|d| *d < MAX_DEPTH) else {
            return Ok(true);
        };
        let (within, parts): (bool, Vec<&Expr>) = match e {
            Expr::Column {
                table: Some(t),
                name,
                variation: None,
                ..
            } if within => {
                let Some(c) = self.eng.col_id(t, name) else {
                    return Ok(false);
                };
                if self.eng.col_type(c) != Some(DataType::String) {
                    return Ok(false);
                }
                return Ok(self.eng.col(c)?.values.len() > FEW_TEXTS.get());
            }
            Expr::Unary { operand, .. } => (within, vec![&**operand]),
            Expr::Binary { lhs, rhs, .. } => (within, vec![&**lhs, &**rhs]),
            Expr::Chain { operands, .. } => (within, operands.iter().collect()),
            Expr::Call { name, args, .. } => {
                // (these hand a value on, or a truth: they make nothing of a text)
                let passes = [
                    "RELATED", "IF", "SWITCH", "AND", "OR", "NOT", "FILTER", "SUMX", "AVERAGEX", "MINX",
                    "MAXX", "COUNTX", "COUNTAX",
                ]
                .iter()
                .any(|f| name.eq_ignore_ascii_case(f));
                (within || !passes, args.iter().flatten().collect())
            }
            // (what reads the variable may be a function)
            Expr::Var { bindings, body, .. } => {
                for b in bindings {
                    if self.reads_many_texts(&b.value, true, d)? {
                        return Ok(true);
                    }
                }
                (within, vec![&**body])
            }
            _ => return Ok(false),
        };
        for x in parts {
            if self.reads_many_texts(x, within, d)? {
                return Ok(true);
            }
        }
        Ok(false)
    }

    /// The iterator `rows` over the rows of the table `t` in each row of `f`, by the store. `None`: it is not one that
    /// reads the row alone, a filter of the cells is more than a value, or the store leaves it.
    pub(super) fn expression(&mut self, rows: Rows, t: &T, f: &Rc<Frame>) -> Out<Option<Column>> {
        let Some(e) = self.asked.get(&rows).cloned() else {
            return Ok(None);
        };
        let mut src = t;
        while let T::Filter(inner, ..) = src {
            src = inner;
        }
        let T::Model(home, false) = src else {
            return Ok(None);
        };
        if self.reads_many_texts(&e, false, 0)? {
            return Ok(None);
        }
        if !f.ctx.by_value() || !f.ctx.base.rels.is_empty() || self.blind(f, *home)?.is_some() {
            return Ok(None);
        }
        let ctx = Rc::clone(&f.ctx);
        let (cols, combos, of) = self.cells_seen(f, *home, true)?;
        // (it reads no variable of what is around, by [`Planner::of_the_row`])
        let env = Env::new();
        let scope = Scope {
            fc: &ctx.base,
            rc: &[],
            env: &env,
            depth: 0,
            mdepth: 0,
        };
        // (asked again after an edit elsewhere, or by another page: the grouped scans of columns are kept too)
        let key = match combos.len() <= MOST_KEPT {
            true => {
                let mut h = std::collections::hash_map::DefaultHasher::new();
                (&cols, combos.len()).hash(&mut h);
                combos.iter().for_each(|c| c.hash(&mut h));
                let cells = format!("cells {cols:?} {:x}", h.finish());
                self.eng
                    .table_cache_key(&cells, &[Some(e.as_ref().clone())], &scope)?
            }
            false => None,
        };
        let kept = match &key {
            Some(key) => self.eng.cached_table(key)?,
            None => None,
        };
        let made = match kept {
            Some(Tab::Tuples { rows, .. }) => {
                #[cfg(test)]
                AGAIN.with(|n| n.set(n.get().saturating_add(1)));
                rows.iter()
                    .map(|r| r.first().cloned().unwrap_or(V::Blank))
                    .collect()
            }
            _ => {
                let Some(made) = self.eng.vector_iter(&e, &scope, &ctx.base, &cols, &combos, 0)? else {
                    return Ok(None);
                };
                if let Some(key) = key {
                    let rows = made.iter().map(|v| vec![v.clone()]).collect();
                    self.eng.keep_table(key, &Tab::tuples(Vec::new(), rows))?;
                }
                made
            }
        };
        #[cfg(test)]
        HITS.with(|h| h.set(h.get() + 1));
        let made = built(made.len(), |i| Ok(made.get(i).cloned().unwrap_or(V::Blank)));
        Ok(Some(match of {
            None => made,
            Some(of) => made.at(&of),
        }))
    }
}
