//! The calculation groups of a model that no measure of a visual is under ([`super`], G1114): what tells which rows its cells have
//! reads the measures as they are written, which a calculation item may change. Where none can apply, the groups are set aside while the
//! rows are found, and are there again for the values.
//!
//! Role: infer visual measure (fast-path)

use std::collections::HashSet;

use bicraft_dax::ast::Expr;

use super::super::{Engine, FCtx, Fail, Field, MAX_EXPR_DEPTH};

/// Steps up to which the measures of a visual are followed.
const MOST_STEPS: usize = 10_000;

impl Engine<'_, '_> {
    /// Sets the calculation groups aside where no item of theirs can apply to a value of `fields` under `base`: none that applies
    /// where nothing is selected, and no filter, column nor measure that names one.
    pub(in crate::preview::general) fn set_groups_aside(
        &mut self,
        fields: &[Field],
        base: &FCtx,
    ) -> Result<(), Fail> {
        if self.groups.is_empty() || self.groups.iter().any(|g| g.unfiltered.is_some()) {
            return Ok(());
        }
        let tables: HashSet<usize> = self.groups.iter().map(|g| g.table).collect();
        let mut named = base.filters.iter().any(|f| tables.contains(&f.table));
        for c in base
            .filters
            .iter()
            .flat_map(|f| f.cols.iter())
            .chain(&self.group_cols)
        {
            named = named || tables.contains(&self.col_table(*c)?);
        }
        named = named || (self.rels.iter()).any(|r| tables.contains(&r.from_t) || tables.contains(&r.to_t));
        let names: HashSet<String> = (tables.iter())
            .filter_map(|t| Some(self.tabs.get(*t)?.name.to_lowercase()))
            .collect();
        let mut seen = HashSet::new();
        for f in fields {
            let Field::Measure(def) = f else { continue };
            named = named
                || def
                    .expr
                    .as_ref()
                    .is_none_or(|e| self.may_name(e, &names, &mut seen, 0));
        }
        if !named {
            self.groups_aside = std::mem::take(&mut self.groups);
        }
        Ok(())
    }

    /// The calculation groups set aside are there again.
    pub(in crate::preview::general) fn bring_groups_back(&mut self) {
        if !self.groups_aside.is_empty() {
            self.groups = std::mem::take(&mut self.groups_aside);
        }
    }

    /// `f` with the calculation groups that were set aside, which are again after it.
    pub(in crate::preview::general) fn with_groups<R>(&mut self, f: impl FnOnce(&mut Self) -> R) -> R {
        let aside = !self.groups_aside.is_empty();
        self.bring_groups_back();
        let made = f(self);
        if aside {
            self.groups_aside = std::mem::take(&mut self.groups);
        }
        made
    }

    /// Whether `e`, or a measure it reads (`seen`: those met), may name one of the tables `names`.
    fn may_name(
        &mut self,
        e: &Expr,
        names: &HashSet<String>,
        seen: &mut HashSet<String>,
        depth: usize,
    ) -> bool {
        if depth > MAX_EXPR_DEPTH || seen.len() > MOST_STEPS {
            return true;
        }
        let d = depth.saturating_add(1);
        match e {
            Expr::Number { .. } | Expr::Str { .. } | Expr::Date { .. } | Expr::Bool { .. } => false,
            Expr::Name { name, .. } => names.contains(&name.to_lowercase()),
            Expr::Column { table, name, .. } => {
                if table.as_ref().is_some_and(|t| names.contains(&t.to_lowercase())) {
                    return true;
                }
                match self.measure_def(table.as_deref(), name) {
                    Some(def) => {
                        seen.insert(def.name.to_lowercase())
                            && (def.expr.as_ref()).is_none_or(|e| self.may_name(e, names, seen, d))
                    }
                    // (a column without its table may be one of theirs)
                    None => table.is_none(),
                }
            }
            Expr::Unary { operand, .. } => self.may_name(operand, names, seen, d),
            Expr::Binary { lhs, rhs, .. } => {
                self.may_name(lhs, names, seen, d) || self.may_name(rhs, names, seen, d)
            }
            Expr::Var { bindings, body, .. } => {
                bindings.iter().any(|b| self.may_name(&b.value, names, seen, d))
                    || self.may_name(body, names, seen, d)
            }
            Expr::Call { args, .. } => (args.iter().flatten()).any(|a| self.may_name(a, names, seen, d)),
            Expr::Chain { operands: all, .. }
            | Expr::TableCtor { rows: all, .. }
            | Expr::Tuple { items: all, .. } => all.iter().any(|x| self.may_name(x, names, seen, d)),
        }
    }
}
