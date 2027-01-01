//! A condition over columns of several tables that no one table's relationships reach together
//! (docs/dev/interface.md "Selecting data points", docs/gaps.md G29 and G49): a data-point selection over
//! columns of unrelated tables, a filter's `Or` across a table on the many side or with no
//! relationship.
//!
//! BIcraft reads such a condition as a filter table over the cross join of its columns' values
//! and applies it as the expanded-table rule does: each table is filtered by the condition's
//! part over the columns its expanded table holds (its own and those of the tables its active
//! many-to-one relationships reach), a row kept when some values of the other columns meet the
//! condition with the row's values. A table whose filter would flow to it from a table it
//! reaches, over the same columns, is left out. The selection's whole tuples thus filter a fact
//! table by the tuples' part it reaches (`(Category, Country)` of `(Category, Channel, Country)`
//! when `Channel` has no relationship), never by every combination of each table's values.
//! Not compared with Power BI Desktop (no oracle state clicks such points).

use std::collections::HashMap;
use std::sync::Arc;

use super::{CCond, ColId, Engine, FKind, Fail, Filter, Key, TabId, V, text_key};

/// Most value combinations one condition's projection tests in all.
const MAX_COMBINATIONS: usize = 1_000_000;

impl CCond {
    /// The value positions the condition reads.
    fn positions(&self, out: &mut Vec<usize>) {
        let mut add = |p: usize| {
            if !out.contains(&p) {
                out.push(p);
            }
        };
        match self {
            CCond::In { at, .. } => at.iter().for_each(|p| add(*p)),
            CCond::Cmp { at, .. } | CCond::Text { at, .. } => add(*at),
            CCond::Not(x) => x.positions(out),
            CCond::And(a, b) | CCond::Or(a, b) => {
                a.positions(out);
                b.positions(out);
            }
        }
    }

    /// Whether some values of the unknown positions (those with a domain in `domains`) make the
    /// condition hold with the known values of `vals`; `None` when that takes more than `budget`
    /// combinations. `vals` is left as it was given.
    pub(super) fn exists(
        &self,
        vals: &mut [V],
        domains: &[Option<Arc<Vec<V>>>],
        budget: &mut usize,
    ) -> Option<bool> {
        let mut ps = Vec::new();
        self.positions(&mut ps);
        let unknown: Vec<usize> = ps
            .into_iter()
            .filter(|p| domains.get(*p).is_some_and(Option::is_some))
            .collect();
        if unknown.is_empty() {
            *budget = budget.checked_sub(1)?;
            return Some(self.holds(vals));
        }
        match self {
            // a tuple of the list that matches the known values
            CCond::In { at, set, texts, .. } => {
                *budget = budget.checked_sub(set.len().max(1))?;
                let known: Vec<(usize, Option<Key>)> = at
                    .iter()
                    .enumerate()
                    .filter(|(_, p)| !unknown.contains(p))
                    .map(|(k, p)| (k, text_key(vals.get(*p).unwrap_or(&V::Blank), texts)))
                    .collect();
                Some(
                    set.iter()
                        .any(|t| known.iter().all(|(k, key)| t.get(*k) == Some(key))),
                )
            }
            CCond::Or(a, b) => Some(a.exists(vals, domains, budget)? || b.exists(vals, domains, budget)?),
            CCond::And(a, b) => {
                let (mut pa, mut pb) = (Vec::new(), Vec::new());
                a.positions(&mut pa);
                b.positions(&mut pb);
                if !pa.iter().any(|p| unknown.contains(p) && pb.contains(p)) {
                    // no unknown value in common: each part on its own
                    return Some(a.exists(vals, domains, budget)? && b.exists(vals, domains, budget)?);
                }
                self.enumerate(vals, domains, &unknown, budget)
            }
            _ => self.enumerate(vals, domains, &unknown, budget),
        }
    }

    /// Every combination of the unknown positions' values, until one makes the condition hold.
    fn enumerate(
        &self,
        vals: &mut [V],
        domains: &[Option<Arc<Vec<V>>>],
        unknown: &[usize],
        budget: &mut usize,
    ) -> Option<bool> {
        let doms: Vec<&Vec<V>> = unknown
            .iter()
            .map(|p| domains.get(*p).and_then(Option::as_ref).map(AsRef::as_ref))
            .collect::<Option<_>>()?;
        let mut total: usize = 1;
        for d in &doms {
            total = total.checked_mul(d.len())?;
        }
        *budget = budget.checked_sub(total)?;
        if total == 0 {
            return Some(false);
        }
        let saved: Vec<V> = unknown
            .iter()
            .map(|p| vals.get(*p).cloned().unwrap_or(V::Blank))
            .collect();
        let mut idx = vec![0usize; doms.len()];
        let mut found = false;
        'all: loop {
            for ((p, d), i) in unknown.iter().zip(&doms).zip(&idx) {
                if let (Some(slot), Some(v)) = (vals.get_mut(*p), d.get(*i)) {
                    *slot = v.clone();
                }
            }
            if self.holds(vals) {
                found = true;
                break;
            }
            // the next combination
            for (k, i) in idx.iter_mut().enumerate() {
                *i += 1;
                if *i < doms.get(k).map_or(0, |d| d.len()) {
                    continue 'all;
                }
                *i = 0;
            }
            break;
        }
        for (p, v) in unknown.iter().zip(saved) {
            if let Some(slot) = vals.get_mut(*p) {
                *slot = v;
            }
        }
        Some(found)
    }
}

impl Engine<'_, '_> {
    /// The filters of a condition over columns `cols` of the tables `need` that no table reaches
    /// together (see the module docs): `Err` when testing it takes too many combinations.
    pub(super) fn projection_filters(
        &mut self,
        cc: &CCond,
        cols: &[ColId],
        need: &[TabId],
    ) -> Result<Result<Vec<Filter>, String>, Fail> {
        let tabs = self.tabs.len();
        // the needed tables each table reaches (itself included)
        let reach: Vec<Vec<TabId>> = (0..tabs)
            .map(|t| {
                let ex = self.expanded(t);
                need.iter()
                    .copied()
                    .filter(|n| ex.iter().any(|(x, _)| x == n))
                    .collect()
            })
            .collect();
        let empty = Vec::new();
        let of = |t: TabId| reach.get(t).unwrap_or(&empty);
        let homes: Vec<TabId> = (0..tabs)
            .filter(|h| !of(*h).is_empty())
            .filter(|h| {
                // the filter flows to h from a table it reaches over the same columns
                !self.expanded(*h).iter().any(|(o, _)| o != h && of(*o) == of(*h))
            })
            .collect();
        // the values of each column, for the rows that do not hold it
        let mut domains: Vec<Option<Arc<Vec<V>>>> = Vec::with_capacity(cols.len());
        for c in cols {
            let d = self.col(*c)?;
            self.tick(d.values.len())?;
            domains.push(Some(Arc::new(d.values.cells().map(|v| V::of_cell(&v)).collect())));
        }
        let mut budget = MAX_COMBINATIONS;
        let mut out = Vec::new();
        for h in homes {
            let held: Vec<bool> = cols
                .iter()
                .map(|c| self.col_table(*c).map(|t| of(h).contains(&t)))
                .collect::<Result<_, _>>()?;
            let n = self.rows(h)?;
            self.tick(n.saturating_mul(cols.len()))?;
            let mut values: Vec<Option<Vec<V>>> = Vec::with_capacity(cols.len());
            for (c, k) in cols.iter().zip(&held) {
                values.push(if *k {
                    Some(self.values_from(h, *c, n)?)
                } else {
                    None
                });
            }
            let ds: Vec<Option<Arc<Vec<V>>>> = domains
                .iter()
                .zip(&held)
                .map(|(d, k)| if *k { None } else { d.clone() })
                .collect();
            let mut memo: HashMap<Vec<Option<Key>>, bool> = HashMap::new();
            let mut m: Vec<bool> = Vec::with_capacity(n.saturating_add(1));
            // each row, then the virtual blank row
            for row in 0..=n {
                let mut vals: Vec<V> = values
                    .iter()
                    .map(|v| v.as_ref().and_then(|v| v.get(row).cloned()).unwrap_or(V::Blank))
                    .collect();
                // (texts as they are: the condition says which ones are equal)
                let key: Vec<Option<Key>> = vals
                    .iter()
                    .map(|v| match v {
                        V::Text(t) => Some(Key::Text(t.clone())),
                        other => other.equal_key(),
                    })
                    .collect();
                let keep = match memo.get(&key) {
                    Some(k) => *k,
                    None => {
                        let Some(k) = cc.exists(&mut vals, &ds, &mut budget) else {
                            return Ok(Err(format!(
                                "a condition over columns of several tables that no table's relationships reach together, whose parts take more than {MAX_COMBINATIONS} combinations to test"
                            )));
                        };
                        memo.insert(key, k);
                        k
                    }
                };
                m.push(keep);
            }
            self.tick(MAX_COMBINATIONS.saturating_sub(budget))?;
            out.push(Filter {
                table: h,
                cols: Arc::new(self.table_cols(h)),
                kind: FKind::Rows(Arc::new(m)),
            });
        }
        Ok(Ok(out))
    }
}

#[cfg(test)]
mod tests {
    use super::super::{CmpOp, Cond, Matched, Operand, Val};
    use super::*;

    fn col(c: &str) -> Operand {
        Operand::Col {
            table: "T".into(),
            column: c.into(),
        }
    }

    fn text(s: &str) -> V {
        V::Text(s.into())
    }

    #[test]
    fn a_projection_asks_whether_some_unknown_values_complete_the_condition() {
        let (a, b) = (col("a"), col("b"));
        let pos = |o: &Operand| Some(if *o == col("a") { 0 } else { 1 });
        // (a, b) in {(x, 1), (y, 2)}
        let list = Cond::In {
            exprs: vec![a.clone(), b.clone()],
            rows: vec![
                vec![Val::Text("x".into()), Val::Num(1.0)],
                vec![Val::Text("y".into()), Val::Num(2.0)],
            ],
        };
        let cc = CCond::compile(&list, &pos, &|_| Matched::default(), Default::default()).unwrap();
        let doms = vec![None, Some(Arc::new(vec![V::Num(1.0), V::Num(2.0), V::Num(3.0)]))];
        let mut budget = 100;
        assert_eq!(
            cc.exists(&mut [text("x"), V::Blank], &doms, &mut budget),
            Some(true)
        );
        assert_eq!(
            cc.exists(&mut [text("z"), V::Blank], &doms, &mut budget),
            Some(false)
        );
        // NOT(a = x && b = 1): true for a = x with b = 2
        let both = Cond::And(
            Box::new(Cond::Cmp {
                op: CmpOp::Eq,
                left: a.clone(),
                right: Val::Text("x".into()),
            }),
            Box::new(Cond::Cmp {
                op: CmpOp::Eq,
                left: b.clone(),
                right: Val::Num(1.0),
            }),
        );
        let not = CCond::compile(
            &Cond::Not(Box::new(both)),
            &pos,
            &|_| Matched::default(),
            Default::default(),
        )
        .unwrap();
        let mut vals = [text("x"), V::Blank];
        assert_eq!(not.exists(&mut vals, &doms, &mut budget), Some(true));
        assert_eq!(vals[1], V::Blank, "the values given back");
        // with b's only value 1, nothing completes it
        let one = vec![None, Some(Arc::new(vec![V::Num(1.0)]))];
        assert_eq!(
            not.exists(&mut [text("x"), V::Blank], &one, &mut budget),
            Some(false)
        );
        // past the budget: no answer
        let mut tiny = 1;
        assert_eq!(not.exists(&mut [text("x"), V::Blank], &doms, &mut tiny), None);
    }
}
