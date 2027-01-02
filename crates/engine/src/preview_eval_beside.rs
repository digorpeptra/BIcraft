//! Which groups of a query the filters on columns of several tables together leave where a group is by another column of a filtered
//! table: by day and country under pairs of a country and a year, a day has a row for the countries kept with its own year, and for no
//! other (Power BI Desktop 2.161.851.0, G1494). The groups are listed table by table, each narrowed by its own part of the filter; here
//! the rows of each table are looked at again, for the values that they have together (docs/formats/dax-functions.md, "Filters").
//!
//! Role: filter row table

use std::collections::HashSet;
use std::sync::Arc;

use super::together::Together;
use super::{
    CCond, ColData, ColId, Combos, Cond, Engine, FCtx, FKind, Fail, TabId, V, hops_to, mem, visible,
};

/// Bytes of a combination listed apart, its codes left out.
const PER_COMBINATION: usize = 48;

/// Where a value is that a filter asks for: of a group, or of a row of one of the tables.
#[derive(Clone, Copy)]
enum At {
    Group(usize),
    Row(usize, usize),
}

enum Test {
    Together(Together),
    Cond(Vec<Arc<ColData>>, CCond),
}

/// A table of the groups: its different rows, as the codes of its grouping columns then of the columns that are filtered and not
/// grouped, in order.
struct Own {
    /// The places of its columns among the groups.
    at: Vec<usize>,
    beside: usize,
    rows: Combos,
    /// The rows, in the order of their codes.
    sorted: Vec<u32>,
    _held: mem::Charge,
}

/// The filters over columns of several tables some of which are not among the groups, with what the rows of these tables have there.
pub(super) struct Beside {
    tables: Vec<Own>,
    tests: Vec<(Vec<At>, Test)>,
    /// The combinations of the only filter.
    listed: Vec<Vec<u32>>,
    _held: mem::Charge,
}

impl Own {
    fn row(&self, i: usize) -> &[u32] {
        let at = self.sorted.get(i).map_or(usize::MAX, |r| *r as usize);
        self.rows.get(at).unwrap_or(&[])
    }

    fn first(&self, below: impl Fn(&[u32]) -> bool) -> usize {
        self.sorted
            .partition_point(|r| below(self.rows.get(*r as usize).unwrap_or(&[])))
    }

    /// The places in order of the rows of the group `combo`.
    fn of(&self, combo: &[u32]) -> std::ops::Range<usize> {
        let key: Vec<u32> = (self.at.iter())
            .map(|i| combo.get(*i).copied().unwrap_or(0))
            .collect();
        let own = |row: &[u32]| row.get(..key.len()).map(<[u32]>::to_vec).unwrap_or_default();
        self.first(|row| own(row) < key)..self.first(|row| own(row) <= key)
    }

    fn has(&self, row: &[u32]) -> bool {
        let at = self.first(|r| r < row);
        at < self.sorted.len() && self.row(at) == row
    }
}

impl Beside {
    /// How many filters it holds.
    pub(super) fn filters(&self) -> usize {
        self.tests.len()
    }

    /// Whether rows of the tables, one of each with the values of the group `combo`, have together what every filter asks for.
    pub(super) fn holds(&self, combo: &[u32]) -> bool {
        let of: Vec<std::ops::Range<usize>> = self.tables.iter().map(|t| t.of(combo)).collect();
        let many = of.iter().fold(1usize, |n, r| n.saturating_mul(r.len().max(1)));
        // (fewer combinations kept than rows to put together)
        if let [(at, Test::Together(_))] = self.tests.as_slice()
            && !self.listed.is_empty()
            && self.listed.len() < many
        {
            return self.listed.iter().any(|kept| self.meets(combo, at, kept));
        }
        let mut turn: Vec<usize> = of.iter().map(|r| r.start).collect();
        loop {
            // (no row: that of the members that the table lacks, blank in every column)
            let value = |at: &At| match at {
                At::Group(i) => combo.get(*i).copied().unwrap_or(0),
                At::Row(t, c) => {
                    let (Some(own), Some(r), Some(i)) = (self.tables.get(*t), of.get(*t), turn.get(*t))
                    else {
                        return 0;
                    };
                    match r.contains(i) {
                        true => own.row(*i).get(own.at.len().saturating_add(*c)).copied(),
                        false => None,
                    }
                    .unwrap_or(0)
                }
            };
            let holds = self.tests.iter().all(|(at, test)| match test {
                Test::Together(k) => k.holds(&at.iter().map(value).collect()),
                Test::Cond(values, holds) => {
                    let read = at.iter().zip(values);
                    holds.holds(
                        &read
                            .map(|(a, d)| V::of_code(&d.values, value(a)))
                            .collect::<Vec<_>>(),
                    )
                }
            });
            if holds {
                return true;
            }
            // the next rows, the first table's first
            let mut more = false;
            for (i, r) in turn.iter_mut().zip(&of) {
                *i = i.saturating_add(1);
                if *i < r.end {
                    more = true;
                    break;
                }
                *i = r.start;
            }
            if !more {
                return false;
            }
        }
    }

    /// Whether the group `combo` has rows with the values `kept`, of the places `at`.
    fn meets(&self, combo: &[u32], at: &[At], kept: &[u32]) -> bool {
        let same = at.iter().zip(kept).all(|(a, code)| match a {
            At::Group(i) => combo.get(*i) == Some(code),
            At::Row(..) => true,
        });
        same && self.tables.iter().enumerate().all(|(t, own)| {
            let mut row: Vec<u32> = (own.at.iter())
                .map(|i| combo.get(*i).copied().unwrap_or(0))
                .collect();
            let grouped = row.len();
            row.resize(grouped.saturating_add(own.beside), 0);
            for (a, code) in at.iter().zip(kept) {
                if let At::Row(of, c) = a
                    && *of == t
                    && let Some(slot) = row.get_mut(grouped.saturating_add(*c))
                {
                    *slot = *code;
                }
            }
            own.has(&row)
        })
    }
}

/// The groups that the rows of a table given as a filter lead to, by the places of their columns among the groups.
pub(super) struct Led {
    at: Vec<usize>,
    there: There,
    _held: mem::Charge,
}

enum There {
    /// One mark for each combination of codes, and how many values each column has.
    Marked(Vec<bool>, Vec<usize>),
    Listed(HashSet<Vec<u32>>),
}

/// The most combinations of codes with a mark each.
const MARKS: usize = crate::preview::limit(1 << 24, 16);

/// The place of a combination of codes among those of columns of so many values.
fn mark(codes: impl Iterator<Item = u32>, of: &[usize]) -> usize {
    let place = |at: usize, (code, n): (u32, &usize)| at.saturating_mul(*n).saturating_add(code as usize);
    codes.zip(of).fold(0, place)
}

impl Led {
    pub(super) fn holds(&self, combo: &[u32]) -> bool {
        let codes = self.at.iter().map(|i| combo.get(*i).copied().unwrap_or(0));
        match &self.there {
            There::Marked(marks, of) => marks.get(mark(codes, of)).copied().unwrap_or(false),
            There::Listed(all) => all.contains(&codes.collect::<Vec<u32>>()),
        }
    }
}

impl Engine<'_, '_> {
    /// The groups that the rows of each table given as a filter (`FILTER(Sales, …)`) lead to, where the groups are of two of the tables
    /// that it filters or more: a land and a year without such a sale together are no group, whatever a measure gives there (Power BI
    /// Desktop 2.161.851.0, G1489). Not those of a table of `behind`, without a row of which no value is.
    pub(super) fn groups_led_to(
        &mut self,
        fc: &FCtx,
        groups: &[ColId],
        behind: Option<&[TabId]>,
    ) -> Result<Vec<Led>, Fail> {
        let mut out = Vec::new();
        if groups.len() < 2 {
            return Ok(out);
        }
        let mut done: Vec<TabId> = Vec::new();
        for f in &fc.filters {
            let t = f.table;
            if done.contains(&t)
                || behind.is_some_and(|b| b.contains(&t))
                || !self.is_of_rows(f, fc, &fc.filters)
            {
                continue;
            }
            done.push(t);
            let path = self.expanded_in(fc, t);
            let (mut at, mut read, mut tables) = (Vec::new(), Vec::new(), HashSet::new());
            for (i, c) in groups.iter().enumerate() {
                let of = self.col_table(*c)?;
                let Some(hops) = hops_to(&path, of) else {
                    continue;
                };
                let led = match hops.is_empty() {
                    true => None,
                    false => Some(self.leads(t, hops)?),
                };
                at.push(i);
                read.push((self.col(*c)?, led));
                tables.insert(of);
            }
            if tables.len() < 2 {
                continue;
            }
            let own = fc
                .filters
                .iter()
                .filter(|g| g.table == t && self.is_of_rows(g, fc, &fc.filters));
            let own = FCtx {
                filters: own.cloned().collect(),
                rels: fc.rels.clone(),
                ..FCtx::default()
            };
            let Some(rows) = self.mask(&own, t)? else {
                continue;
            };
            let n = self.rows(t)?;
            self.tick(n.saturating_mul(read.len()))?;
            let codes = |row: usize| {
                read.iter().map(move |(d, led)| {
                    let at = match led {
                        None => row,
                        Some(l) => l.get(row).map_or(usize::MAX, |r| *r as usize),
                    };
                    // (no row: the blank one)
                    d.codes.get(at).unwrap_or(0)
                })
            };
            let of: Vec<usize> = read.iter().map(|(d, _)| d.values.len().max(1)).collect();
            let all = of.iter().fold(1usize, |all, n| all.saturating_mul(*n));
            // (the blank row too, where the filter keeps it: that of products under sales of none)
            let last = match f.kind {
                FKind::Fact(..) => n,
                _ => n.saturating_add(1),
            };
            let kept = (0..last).filter(|r| visible(Some(&rows), *r));
            let (there, _held) = if all <= MARKS {
                let held =
                    self.charge_bytes(&move || format!("marks of {all} combinations of groups"), all)?;
                let mut marks = vec![false; all];
                for row in kept {
                    if let Some(m) = marks.get_mut(mark(codes(row), &of)) {
                        *m = true;
                    }
                }
                (There::Marked(marks, of), held)
            } else {
                let most = n.min(all);
                let held = self.charge_bytes(
                    &move || format!("the combinations of groups of {n} rows"),
                    most.saturating_mul(read.len().saturating_mul(4).saturating_add(PER_COMBINATION)),
                )?;
                (
                    There::Listed(kept.map(|row| codes(row).collect()).collect()),
                    held,
                )
            };
            out.push(Led { at, there, _held });
        }
        Ok(out)
    }

    /// What the filters of `fc`, and the conditions `over` that no filter of it lists, say of the groups by `groups` where they are
    /// on other columns of two of their tables or more. `None`: there is no such filter.
    pub(super) fn beside_groups(
        &mut self,
        fc: &FCtx,
        groups: &[ColId],
        over: &[(Vec<ColId>, Cond)],
    ) -> Result<Option<Beside>, Fail> {
        // (most questions have no such filter, and nothing is looked for)
        let together = |k: &FKind| matches!(k, FKind::Together(_));
        if groups.len() < 2 || over.is_empty() && !fc.filters.iter().any(|f| together(&f.kind)) {
            return Ok(None);
        }
        let by_table = self.by_table(groups)?;
        let place = |t: TabId| by_table.iter().position(|(x, _)| *x == t);
        // the columns of each filter on the tables of the groups, where one of them is not grouped
        let mut found: Vec<(Vec<ColId>, Test)> = Vec::new();
        let mut seen: HashSet<u64> = HashSet::new();
        for f in &fc.filters {
            let FKind::Together(k) = &f.kind else { continue };
            let Some(cols) = self.beside_of(k.columns(), groups)? else {
                continue;
            };
            let part = k.part(|c| cols.contains(c));
            if seen.insert(part.fp) {
                found.push((part.columns().to_vec(), Test::Together(part)));
            }
        }
        for (cols, cond) in over {
            // (one on a table that is not grouped too says nothing of these alone)
            if self
                .beside_of(cols, groups)?
                .is_none_or(|own| own.len() < cols.len())
            {
                continue;
            }
            let Some(holds) = self.compiled(cond, &cond.operands()) else {
                continue;
            };
            let values = cols
                .iter()
                .map(|c| self.col_values(*c))
                .collect::<Result<_, _>>()?;
            found.push((cols.clone(), Test::Cond(values, holds)));
        }
        if found.is_empty() {
            return Ok(None);
        }
        // the rows of each table that has such a column
        let mut beside: Vec<Vec<ColId>> = vec![Vec::new(); by_table.len()];
        for c in found.iter().flat_map(|(cols, _)| cols) {
            let of = place(self.col_table(*c)?).and_then(|t| beside.get_mut(t));
            if let Some(of) = of.filter(|of| !groups.contains(c) && !of.contains(c)) {
                of.push(*c);
            }
        }
        let mut tables = Vec::new();
        let mut places: Vec<(ColId, At)> = Vec::new();
        for ((t, at), more) in by_table.iter().zip(beside) {
            if more.is_empty() {
                continue;
            }
            places.extend(
                more.iter()
                    .enumerate()
                    .map(|(i, c)| (*c, At::Row(tables.len(), i))),
            );
            let mut cols: Vec<ColId> = at.iter().filter_map(|i| groups.get(*i).copied()).collect();
            cols.extend(&more);
            // (as the groups themselves are listed: [`Engine::combos`])
            let whole = self.members_of.as_ref().filter(|(of, _)| of.contains(t));
            let whole = whole.map(|(_, fc)| std::rc::Rc::clone(fc));
            let own = self.on_its_own(whole.as_deref().unwrap_or(fc), *t);
            let held = match self.store.is_some() {
                true => self.combos_storage(&own, *t, &cols)?,
                false => None,
            };
            let rows = match held {
                Some(rows) => rows,
                None => self.combos_table(&own, *t, &cols, usize::MAX)?,
            };
            let n = rows.len();
            self.tick(n)?;
            let _held = self.charge_bytes(
                &move || format!("the order of {n} combinations of a table"),
                n.saturating_mul(4),
            )?;
            let mut sorted: Vec<u32> = (0..u32::try_from(n).unwrap_or(u32::MAX)).collect();
            sorted.sort_unstable_by(|a, b| rows.get(*a as usize).cmp(&rows.get(*b as usize)));
            tables.push(Own {
                at: at.clone(),
                beside: more.len(),
                rows,
                sorted,
                _held,
            });
        }
        let mut tests = Vec::with_capacity(found.len());
        for (cols, test) in found {
            let at = cols.iter().filter_map(|c| {
                let group = groups.iter().position(|g| g == c).map(At::Group);
                group.or_else(|| places.iter().find(|(x, _)| x == c).map(|(_, at)| *at))
            });
            tests.push((at.collect(), test));
        }
        // (several rows of two tables for a group: the combinations kept may be fewer than theirs)
        let only = match tests.as_slice() {
            [(_, Test::Together(k))] if tables.len() > 1 => Some(k),
            _ => None,
        };
        let (n, width) = only.map_or((0, 0), |k| (k.len(), k.columns().len()));
        self.tick(n)?;
        let _held = self.charge_bytes(
            &move || format!("the {n} combinations of a filter"),
            n.saturating_mul(width.saturating_mul(4).saturating_add(PER_COMBINATION)),
        )?;
        let listed = only.map_or_else(Vec::new, |k| k.combos().into_iter().collect());
        Ok(Some(Beside {
            tables,
            tests,
            listed,
            _held,
        }))
    }

    /// Those of `cols` on a table of `groups`, where they are on two of these tables or more and one is not grouped.
    fn beside_of(&self, cols: &[ColId], groups: &[ColId]) -> Result<Option<Vec<ColId>>, Fail> {
        let mut of = HashSet::new();
        for g in groups {
            of.insert(self.col_table(*g)?);
        }
        let (mut own, mut met) = (Vec::new(), HashSet::new());
        for c in cols {
            let t = self.col_table(*c)?;
            if of.contains(&t) {
                own.push(*c);
                met.insert(t);
            }
        }
        Ok((met.len() > 1 && own.iter().any(|c| !groups.contains(c))).then_some(own))
    }
}
