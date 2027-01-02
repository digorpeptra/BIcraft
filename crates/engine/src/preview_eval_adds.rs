//! Which values of a visual are, in a total, the sum of what its rows show: a sum or a count of the rows of a
//! table, over groups that share none of them. (`../preview_untotalled.rs` reads it where a total could not
//! be computed.)
//! Role: find measure table

use bicraft_dax::ast::Expr;
use bicraft_model::NameCase;
use bicraft_report::{FieldRef, Visual};

use super::super::{Agg, agg_of_pbir};
use super::{Ctx, Engine, Fail, Field, Item, TabId};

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
        .map(|f| {
            let of = eng.counted(f).filter(|_| known);
            // (an aggregation table that answers has rows of its own, and may hold the columns grouped by)
            of.is_some_and(|t| {
                eng.shares_no_row(t, &by) || eng.summed_instead(f).is_some_and(|t| eng.shares_no_row(t, &by))
            })
        })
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

/// Whether every value of `v` is blank in a cell of its groups that the click on the columns `clicked` is not of: each needs rows of
/// tables that the clicked ones filter. `plain`: and is the aggregation of a column.
pub(in crate::preview) fn blank_outside(
    ctx: &mut Ctx<'_>,
    v: &Visual,
    clicked: &[FieldRef],
    plain: bool,
) -> bool {
    let mut eng = Engine::of_visual(ctx);
    let (mut groups, mut values, mut from) = (Vec::new(), Vec::new(), Vec::new());
    let grouped = v.fields.iter().map(|b| (&b.field, false));
    for (f, is_clicked) in grouped.chain(clicked.iter().map(|f| (f, true))) {
        match f {
            FieldRef::Column { table, column } => {
                let found = eng.col_id(table, column).map(|c| (c, eng.col_table(c)));
                let Some((c, Ok(t))) = found else { return false };
                groups.push(c);
                if is_clicked {
                    from.push(t);
                }
            }
            FieldRef::Measure { table, measure } => match eng.measure_def(Some(table), measure) {
                Some(m) if !plain || eng.counted(f).is_some() => values.push(Field::Measure(m)),
                _ => return false,
            },
            FieldRef::Aggregation {
                table,
                column,
                function,
            } => match (agg_of_pbir(function), eng.col_id(table, column)) {
                (Some(agg), Some(c)) => values.push(Field::Agg(agg, c)),
                _ => return false,
            },
            FieldRef::Other { .. } => return false,
        }
    }
    let fc = super::FCtx::default();
    let items = values.iter().filter_map(Field::item);
    let Some(needed) = eng.rows_needed(items, &super::Env::new(), &fc, &groups) else {
        return false;
    };
    // (the tables whose filters reach those rows)
    needed.iter().all(|n| {
        let reached = eng.reached_by(&fc, *n).ok();
        let by = |t: &TabId| t == n || reached.as_ref().and_then(|r| r.get(*t)) == Some(&true);
        from.iter().all(by)
    })
}

/// Whether the click on `clicked`, several columns where `pairs`, would be one filter with those on `others`, or have the rows of a cell
/// alone, were it a filter given to the query of `v`: as the model's value filter behavior says of these, and not of what a
/// `CALCULATE` sets. No value tells where each is a sum or a count of rows.
pub(in crate::preview) fn made_one(
    ctx: &mut Ctx<'_>,
    v: &Visual,
    (clicked, pairs): (&[FieldRef], bool),
    others: &[FieldRef],
) -> bool {
    let mut eng = Engine::of_visual(ctx);
    if eng.filters_are_independent() {
        return false;
    }
    let same = |a: &str, b: &str| a.same_name(b);
    let meets = |f: &FieldRef| {
        clicked.iter().any(|c| match (c, f) {
            (
                FieldRef::Column { table, column },
                FieldRef::Column {
                    table: t,
                    column: other,
                },
            ) => same(table, t) && !same(column, other),
            _ => false,
        })
    };
    (pairs || others.iter().any(meets))
        && v.fields.iter().any(|b| match &b.field {
            f @ FieldRef::Measure { .. } => eng.counted(f).is_none(),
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

    /// The table whose rows the measure `field` is evaluated over, where that is a sum of one of its columns: that of the session's
    /// model, or the one that summarizes it (`preview_user_aggs.rs`), whose measures of counts are blank for none.
    fn summed_instead(&mut self, field: &FieldRef) -> Option<TabId> {
        let FieldRef::Measure { table, measure } = field else {
            return None;
        };
        let def = self.measure_def(Some(table), measure)?;
        self.summed(def.expr.as_ref()?, 0)
    }

    /// The table of which `e` is the sum of a column, blank instead of zero or not, and turned into another type or not.
    fn summed(&self, e: &Expr, depth: usize) -> Option<TabId> {
        let d = depth.checked_add(1).filter(|d| *d < 8)?;
        let Expr::Call { name, args, .. } = e else {
            return None;
        };
        match (name.to_ascii_uppercase().as_str(), args.as_slice()) {
            ("SUM", [Some(Expr::Column { table: Some(t), .. })]) => self.table_id(t),
            ("CONVERT", [Some(of), Some(_)]) => self.summed(of, d),
            (
                "IF",
                [
                    Some(Expr::Binary { lhs, .. }),
                    Some(Expr::Call { name: blank, .. }),
                    Some(of),
                ],
            ) if blank.eq_ignore_ascii_case("BLANK") => {
                let t = self.summed(of, d)?;
                (self.summed(lhs, d) == Some(t)).then_some(t)
            }
            _ => None,
        }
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
                // (an implicit count that an aggregation table answers)
                if own.is_none() && measure.starts_with(super::super::user_aggs::HIDDEN) {
                    return self.summed(def.expr.as_ref()?, 0);
                }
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
