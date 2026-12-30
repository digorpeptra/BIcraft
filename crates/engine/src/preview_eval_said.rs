//! What the rows of a table that filter say to that table itself, across a one-to-one relationship (G894).
//! Role: evaluate filter row
//!
//! The rows of a table given as a filter (`CALCULATE(COUNTROWS(Info), Info)`) filter the tables they lead to as well: two
//! filters are made, on `Info` and on `Prod`. A one-to-one relationship filters both ways, so the second would come back to
//! `Info` and take away its rows without a match, which lead to no row of `Prod`. Every row of a table is in that table: a
//! filter made of the rows of `Info` says nothing more to `Info` while the filter on these rows is there. Once that one
//! is taken away (`ALL(Info)` in a `CALCULATE` further in), the other says all it holds.

use std::collections::HashMap;
use std::sync::{Arc, Weak};

use super::{Engine, FCtx, FKind, Filter, RelOverride, TabId};

type Mask = Arc<Vec<bool>>;

/// A filter made of rows, by its rows' place in memory.
struct Made {
    /// The rows, whose place no others take while this is here.
    rows: Weak<Vec<bool>>,
    /// The filter argument, or the row, it was made of: `true` with a number of the plan by blocks.
    of: (bool, usize),
    /// It is on the rows themselves, not on what they lead to.
    own: bool,
    rels: Vec<RelOverride>,
}

/// The filters made of rows that lead to others one to one.
#[derive(Default)]
pub(super) struct Said {
    made: HashMap<usize, Made>,
    count: usize,
    /// How many are noted before those nobody holds any more are let go of.
    most: usize,
}

impl Said {
    fn note(&mut self, rows: &Mask, made: Made) {
        if self.made.len() > self.most {
            self.made.retain(|_, m| m.rows.strong_count() > 0);
            self.most = self.made.len().saturating_mul(2).max(FEW);
        }
        self.made.insert(place(rows), made);
    }
}

/// Filters noted that are not worth looking through.
const FEW: usize = 256;

fn place(rows: &Mask) -> usize {
    Arc::as_ptr(rows) as usize
}

impl Engine<'_, '_> {
    /// Notes that the filters `all`, the first on the rows of a table and the others on the tables they lead to in `fc`, are
    /// made of the same rows.
    pub(super) fn note_led(&mut self, fc: &FCtx, all: &[Filter]) {
        let of = self.said.count;
        self.said.count = of.saturating_add(1);
        for (i, f) in all.iter().enumerate() {
            self.note_made(f, (false, of), i == 0, &fc.rels);
        }
    }

    /// Notes that `f` is made of the rows `of`, those of its own table (`own`) or of one that leads to it
    /// under the relationships `rels`.
    pub(super) fn note_made(&mut self, f: &Filter, of: (bool, usize), own: bool, rels: &[RelOverride]) {
        if let FKind::Rows(rows) = &f.kind {
            let made = Made {
                rows: Arc::downgrade(rows),
                of,
                own,
                rels: rels.to_vec(),
            };
            self.said.note(rows, made);
        }
    }

    /// Notes that `new` is the filter `old` on fewer columns.
    pub(super) fn note_shorter(&mut self, old: &Mask, new: &Mask) {
        // (more rows than those it was made of: what these lead to is said by the filters on the other tables)
        if let Some(m) = self.said.made.get(&place(old)).filter(|m| !m.own || old == new) {
            let made = Made {
                rows: Arc::downgrade(new),
                of: m.of,
                own: m.own,
                rels: m.rels.clone(),
            };
            self.said.note(new, made);
        }
    }

    /// Whether `rows` are those of a filter noted, for two filters that keep the same rows and say other things to be told apart.
    pub(super) fn led_as(&self, rows: &Mask) -> Option<bool> {
        self.said.made.get(&place(rows)).map(|m| m.own)
    }

    /// Whether `f` is made of rows of one of the tables `among` that filter it in `fc` themselves.
    pub(super) fn is_said(&self, fc: &FCtx, f: &Filter, among: impl Fn(TabId) -> bool) -> bool {
        let FKind::Rows(rows) = &f.kind else { return false };
        let Some(led) = self.said.made.get(&place(rows)).filter(|m| !m.own) else {
            return false;
        };
        // (by other relationships the rows lead elsewhere)
        led.rels == fc.rels
            && fc.filters.iter().any(|g| {
                let FKind::Rows(rows) = &g.kind else { return false };
                let own = self.said.made.get(&place(rows));
                among(g.table) && own.is_some_and(|m| m.own && m.of == led.of)
            })
    }

    /// `fc` without the filters that say nothing more to the rows of `t`; `None`: it has none.
    pub(super) fn without_said(&self, fc: &FCtx, t: TabId) -> Option<FCtx> {
        if self.said.made.is_empty() {
            return None;
        }
        let said = |f: &Filter| self.is_said(fc, f, |x| x == t);
        if !fc.filters.iter().any(said) {
            return None;
        }
        let mut out = fc.child();
        out.filters.retain(|f| !said(f));
        Some(out)
    }
}
