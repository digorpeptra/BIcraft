//! Which values of a visual are, in a total, the sum of what its rows show: a sum or a count of the rows of a
//! table, over groups that share none of them. (`../preview_untotalled.rs` reads it where a total could not
//! be computed.)
//! Role: find measure table

use bicraft_dax::ast::Expr;
use bicraft_model::NameCase;
use bicraft_report::{FieldRef, Visual};

use super::super::{Agg, agg_of_pbir};
use super::{Ctx, Engine, Fail, Item, TabId};

/// For each of `fields`, those of a visual that groups by the columns among them, whether its total is the sum of
/// the rows': no for all that is not known to be.
pub(in crate::preview) fn adding(ctx: &mut Ctx<'_>, fields: &[&FieldRef]) -> Vec<bool> {
    let mut eng = Engine::new(ctx);
    // the tables grouped by; an unknown one, or a calculation item, may change any value
    let mut by: Vec<TabId> = Vec::new();
    let mut known = eng.groups.is_empty();
    for f in fields {
        match f {
            FieldRef::Column { table, column } => match eng.col_id(table, column).map(|c| eng.col_table(c)) {
                Some(Ok(t)) => by.push(t),
                _ => known = false,
            },
            FieldRef::Other { .. } => known = false,
            _ => {}
        }
    }
    fields
        .iter()
        .map(|f| known && eng.counted(f).is_some_and(|t| eng.shares_no_row(t, &by)))
        .collect()
}

/// Refuses filter `item`, with the reason, when it cannot be applied.
pub(in crate::preview) fn applies(ctx: &mut Ctx<'_>, item: &Item) -> Result<(), Fail> {
    Engine::of_visual(ctx).outer_ctx(std::slice::from_ref(item))?;
    Ok(())
}

/// Whether a measure of `v` may read what `ALLSELECTED` goes back to.
pub(in crate::preview) fn goes_back(ctx: &mut Ctx<'_>, v: &Visual) -> bool {
    let mut eng = Engine::of_visual(ctx);
    if !eng.shadow {
        return false;
    }
    let mut seen = std::collections::HashSet::new();
    v.fields.iter().any(|b| match &b.field {
        // (a calculation item may)
        FieldRef::Measure { .. } if !eng.groups.is_empty() => true,
        FieldRef::Measure { table, measure } => {
            let body = eng.measure_def(Some(table), measure).and_then(|m| m.expr.clone());
            body.is_some_and(|e| eng.reads_shown(&e, 0, &mut seen))
        }
        _ => false,
    })
}

impl Engine<'_, '_> {
    /// The expression the session's model has for `measure`, where another one is evaluated: over the groups of a source any
    /// measure they hold is a sum of a column, which its rows imported do not say.
    fn written(&self, measure: &str) -> Option<Expr> {
        self.ctx.st.dq_model.as_ref()?;
        let model = self.ctx.s.model.as_ref()?;
        let mut of = model.tables.iter().flat_map(|t| &t.measures);
        let m = of.find(|m| m.name.same_name(measure))?;
        bicraft_dax::parse_expression(&m.expression).0
    }

    /// The table whose rows `field` adds up or counts, when it does nothing else.
    fn counted(&mut self, field: &FieldRef) -> Option<TabId> {
        match field {
            FieldRef::Aggregation {
                table,
                column,
                function,
            } => {
                let adds = matches!(agg_of_pbir(function)?, Agg::Sum | Agg::Count);
                let c = self.col_id(table, column).filter(|_| adds)?;
                self.col_table(c).ok()
            }
            FieldRef::Measure { table, measure } => {
                let own = self.written(measure);
                let def = self.measure_def(Some(table), measure)?;
                let Some(Expr::Call { name, args, .. }) = own.as_ref().or(def.expr.as_ref()) else {
                    return None;
                };
                let [Some(of)] = args.as_slice() else {
                    return None;
                };
                match (name.to_ascii_uppercase().as_str(), of) {
                    (
                        "SUM" | "COUNT" | "COUNTA",
                        Expr::Column {
                            table: Some(t),
                            name,
                            variation: None,
                            ..
                        },
                    ) => {
                        let c = self.col_id(t, name)?;
                        self.col_table(c).ok()
                    }
                    ("COUNTROWS", Expr::Name { name, .. }) => self.table_id(name),
                    _ => None,
                }
            }
            _ => None,
        }
    }

    /// Whether each row of `t` is of one group at most, and of one group shown, when they are made by columns of the
    /// tables `by`: its own, or those it leads to by many-to-one relationships.
    fn shares_no_row(&self, t: TabId, by: &[TabId]) -> bool {
        let led = self.expanded(t);
        by.iter().all(|b| {
            led.iter().any(|(x, _)| x == b)
                // (a blank member that the roles hide holds rows that no group shows)
                && (*b == t || self.tabs.get(*b).is_some_and(|i| !i.hidden_blank))
        })
    }
}
