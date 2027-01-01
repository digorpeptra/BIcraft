//! What a report asks of every customer at once (`docs/dev/engine.md`, "Measures computed for all the cells"):
//! an aggregation whose `CALCULATE` replaces other filters (a first purchase date whatever the
//! period) and `RANKX` among all of them, over the rows of a table of values or the cells of a
//! grouping. The context of each row differs from the others by the codes of its own columns
//! only, so one grouped scan gives every row's value and one sorted list every rank.
//! Role: evaluate dax-expression measure row (fast-path)

use std::sync::Arc;

use bicraft_dax::ast::Expr;

use super::{Bind, Engine, Env, Tab, V};

impl Engine<'_, '_> {
    /// The values of the column `[name]` an iterator added to `t`, when that is what `e` reads in
    /// its rows ([`Engine::ext_value`]).
    pub(super) fn added_values(&self, t: &Tab, e: &Expr) -> Option<Arc<Vec<V>>> {
        let Tab::Tuples { cols, rows, .. } = t else {
            return None;
        };
        let Expr::Column {
            table: None,
            name,
            variation: None,
            ..
        } = e
        else {
            return None;
        };
        let at = cols
            .iter()
            .position(|c| self.tcol_name(c).eq_ignore_ascii_case(name))?;
        cols.get(at)?.lin.is_none().then(|| rows.vals(at))
    }

    /// Whether the `CALCULATE` filter `a` gives the same filter for every row: `ALL`,
    /// `ALLNOBLANKROW`, `REMOVEFILTERS` or `ALLEXCEPT` of tables and columns, or a comparison of a
    /// model column with a constant or a scalar variable, in `KEEPFILTERS` or not.
    pub(super) fn rowless_filter(&mut self, a: &Expr, env: &Env) -> bool {
        match a {
            Expr::Call { name, args, .. } if name.eq_ignore_ascii_case("KEEPFILTERS") => {
                matches!(args.as_slice(), [Some(f)] if self.rowless_filter(f, env))
            }
            Expr::Call { name, args, .. } => {
                ["ALL", "ALLNOBLANKROW", "REMOVEFILTERS", "ALLEXCEPT"]
                    .iter()
                    .any(|f| name.eq_ignore_ascii_case(f))
                    && args.iter().flatten().all(|x| match x {
                        Expr::Name { .. } => true,
                        x => self.col_ref(x).is_some(),
                    })
            }
            Expr::Binary { op, lhs, rhs, .. } => {
                matches!(op.as_str(), "=" | "==" | "<>" | "<" | "<=" | ">" | ">=")
                    && ((self.col_ref(lhs).is_some() && fixed(rhs, env))
                        || (fixed(lhs, env) && self.col_ref(rhs).is_some()))
            }
            _ => false,
        }
    }
}

/// Whether `e` is a constant or a scalar variable of `env`.
fn fixed(e: &Expr, env: &Env) -> bool {
    match e {
        Expr::Number { .. } | Expr::Str { .. } | Expr::Date { .. } | Expr::Bool { .. } => true,
        Expr::Unary { op, operand, .. } => op == "-" && matches!(**operand, Expr::Number { .. }),
        Expr::Name { name, .. } => {
            let lower = name.to_lowercase();
            matches!(
                env.iter().rev().find(|(n, _)| *n == lower),
                Some((_, Bind::S(_) | Bind::C(_) | Bind::D(_)))
            )
        }
        _ => false,
    }
}
