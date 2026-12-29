//! What the values of a visual let its first rows be made from ([`super`], G1078): the rows of the first values of its first
//! column alone, and how many rows it has without a value being made.
//! Role: count row visual (fast-path)

use super::super::storage::cells::CellItem;
use super::*;

impl Engine<'_, '_> {
    /// Whether each of `items` is, in a cell, what the rows of the cell alone make, and an error in none: one more filter that
    /// keeps the rows of the cell changes nothing of it, and a cell that is not made hides no error.
    pub(in crate::preview::general) fn of_own_rows(&mut self, items: &[CellItem<'_>]) -> Result<bool, Fail> {
        let env = Env::new();
        for item in items {
            let fine = match item {
                CellItem::Agg(agg, c) => self.agg_of_own_rows(*agg, *c)?,
                CellItem::Expr(e) => self.expr_of_own_rows(e, &env)?,
                CellItem::Measure(def) => match &def.expr {
                    Some(e) => self.expr_of_own_rows(e, &env)?,
                    None => false,
                },
            };
            if !fine {
                return Ok(false);
            }
        }
        Ok(true)
    }

    fn expr_of_own_rows(&mut self, e: &Expr, env: &Env) -> Result<bool, Fail> {
        if let Some((agg, c)) = self.direct_agg(e, env, 0) {
            return self.agg_of_own_rows(agg, c);
        }
        Ok(self.unmoved(e, env, &mut Vec::new(), 0) && self.all_within(std::iter::once(e), env)?)
    }

    fn agg_of_own_rows(&mut self, agg: Agg, c: ColId) -> Result<bool, Fail> {
        let number = matches!(
            self.col_type(c),
            Some(DataType::Int64 | DataType::Double | DataType::Decimal)
        );
        Ok(match agg {
            Agg::CountRows | Agg::Count => true,
            Agg::Min | Agg::Max => number,
            Agg::Sum | Agg::Avg if number => {
                let rows = u64::try_from(self.rows(self.col_table(c)?)?).unwrap_or(u64::MAX);
                let most = farthest(&*self.col(c)?).checked_mul(rows);
                most.is_some_and(|x| i64::try_from(x).is_ok())
            }
            _ => false,
        })
    }

    /// The rows of the tables `behind` that `fc` shows, by the code of `c` they lead to; `None`: a table is not reached by one path.
    pub(in crate::preview::general) fn rows_behind_codes(
        &mut self,
        behind: &[TabId],
        c: ColId,
        fc: &FCtx,
    ) -> Result<Option<Vec<(u32, u64)>>, Fail> {
        let mut counts = Vec::with_capacity(behind.len());
        for t in behind {
            match self.counted_col(*t) {
                Some(any) => counts.push((Agg::CountRows, any)),
                None => return Ok(None),
            }
        }
        self.rows_by_code(&counts, c, fc, false)
    }

    /// How many cells of `groups` show one of `items` in `fc`, where every combination that a row of the table `facts` holds does:
    /// one of these counts its rows, or aggregates a column that has a value in each. Past what is evaluated at once: some
    /// number past it. `None`: not known without the values.
    pub(in crate::preview::general) fn shown_cells(
        &mut self,
        items: &[CellItem<'_>],
        facts: TabId,
        groups: &[ColId],
        fc: &FCtx,
    ) -> Result<Option<usize>, Fail> {
        let env = Env::new();
        let mut sure = false;
        for item in items {
            let read = match item {
                CellItem::Agg(agg, c) => Some((*agg, *c)),
                CellItem::Expr(e) => self.direct_agg(e, &env, 0),
                CellItem::Measure(def) => def.expr.as_ref().and_then(|e| self.direct_agg(e, &env, 0)),
            };
            let Some((agg, c)) = read else { continue };
            sure = sure
                || self.col_table(c)? == facts
                    && (agg == Agg::CountRows
                        || matches!(agg, Agg::Count | Agg::Sum | Agg::Avg | Agg::Min | Agg::Max)
                            && self.col(c)?.codes.known_blank() == Some(false));
        }
        // (the rows of a member that View as hides are shown under no name, or not at all)
        let mut hidden = self.hides_blank(facts) || self.loses_blank(facts)?;
        for g in groups {
            let t = self.col_table(*g)?;
            hidden = hidden || self.hides_blank(t) || self.loses_blank(t)?;
        }
        if !sure || hidden {
            return Ok(None);
        }
        self.rows_hold(facts, fc, groups, super::super::max_column_candidates())
    }
}
