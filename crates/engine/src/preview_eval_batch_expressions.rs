//! An aggregation of an expression over the rows of a table (`SUMX(Sales, Sales[Qty] * RELATED(Prod[Price]))`), in the
//! plan by blocks (`docs/batch-evaluation.md`): asked of the store whole, as that of a column is, for every cell at once.
//! Filter, value, cell and sum are then one pass over blocks, and nothing as long as the table is made between them.
//!
//! Role: aggregate row value (fast-path)

use bicraft_dax::ast::Expr;
use bicraft_env::seams::Seam;
use bicraft_model::DataType;

use super::super::super::storage::pure_function;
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

#[cfg(test)]
thread_local! {
    static HITS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// How many aggregations of expressions the store answered.
#[cfg(test)]
pub(in super::super) fn expression_hits() -> usize {
    HITS.with(std::cell::Cell::get)
}

impl Planner<'_, '_, '_> {
    /// Whether `e` reads nothing but the columns of the row it is computed for, or of a row that one leads to: neither a
    /// variable, nor a measure, nor an aggregation, which the filters around it would change.
    pub(in super::super) fn of_the_row(&mut self, e: &Expr, depth: usize) -> bool {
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
            Expr::Unary { operand, .. } => self.of_the_row(operand, d),
            Expr::Binary { lhs, rhs, .. } => self.of_the_row(lhs, d) && self.of_the_row(rhs, d),
            Expr::Chain { operands, .. } => operands.iter().all(|x| self.of_the_row(x, d)),
            Expr::Call { name, args, .. } => {
                let up = name.to_ascii_uppercase();
                (up == "RELATED" || pure_function(&up, args.len()))
                    && args.iter().flatten().all(|a| self.of_the_row(a, d))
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
        let scope = Scope {
            fc: &ctx.base,
            rc: &[],
            env: &self.env,
            depth: 0,
            mdepth: 0,
        };
        let Some(made) = self.eng.vector_iter(&e, &scope, &ctx.base, &cols, &combos, 0)? else {
            return Ok(None);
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
