//! A filter over the rows of a fact table (`CALCULATE([Sales], FILTER(Sales, Sales[Amount] >
//! 1000))`) kept as what selects the rows instead of as a list of them (`docs/storage-engine.md`,
//! "Filters over the fact table"; G239).
//! Role: filter table row (fast-path)
//!
//! `FILTER(T, condition)` as a filter argument filters every column of `T`'s expanded table: `T`
//! to the rows kept, and each table `T` reaches to the rows those reach. The reference makes that
//! of the rows themselves: a list of them, one mask per table, their content hashed, for each cell.
//! Here the filter holds **the filters `T` is seen under and the condition's own**, each on
//! the columns it reads ([`FactRows`]):
//!
//! - **An aggregation of `T`** reads its filters as if they had been written on the columns
//!   ([`Engine::unfold`]): the cells of a grouping differ by one code again, and share one
//!   grouped scan. What the filter says of the tables `T` reaches is left out there: every row
//!   kept passes it.
//! - **Anything else** (the values of a dimension, another fact, other relationships, a part of
//!   the columns removed by `ALL`) reads the masks the reference makes, made when first asked for
//!   ([`Engine::fact_mask`]).
//!
//! The condition is evaluated by the evaluator itself, once per distinct value of its column (or
//! combination of values), joined conditions apart. The general path runs for everything else: a
//! measure or a context transition in the condition, a table other tables are related to (it can
//! have a blank row), a table reached by two ways, columns with too many combinations for the
//! rows asked for so far, and any evaluation error, which that path reports or not as before.

use std::collections::HashMap;
use std::hash::{Hash, Hasher};
use std::sync::{Arc, OnceLock};

use bicraft_dax::ast::Expr;

use super::storage::{RelKey, rel_key, rel_key_of};
use super::{
    Agg, Bind, ColId, Engine, Env, FCtx, FKind, Fail, Filter, Link, NONE, RelOverride, Scope, Tab, TabId, V,
    hops_to, internal,
};

/// Fewest rows of a table filtered this way.
const MIN_ROWS: usize = 64;

/// Combinations of values a condition is evaluated for whatever the rows asked for (few in tests, so
/// that they pass them).
#[cfg(not(test))]
const FEW_COMBOS: usize = 1 << 12;
#[cfg(test)]
const FEW_COMBOS: usize = 64;

/// The way from a table to each table of its expanded table, as [`Engine::expanded_in`] lists it.
type Path = Vec<(TabId, Option<(usize, TabId)>)>;

/// The rows of a fact table a filter argument keeps.
#[derive(Debug)]
pub(super) struct FactRows {
    /// The filters whose conjunction the rows pass: those the table was seen under, then the
    /// condition's.
    filters: Vec<Filter>,
    /// The relationship overrides they were made in.
    rels: Vec<RelOverride>,
    shape: Arc<Shape>,
    /// The rows of each table of the path the filter keeps, made when first read.
    masks: Vec<OnceLock<Arc<Vec<bool>>>>,
    /// Its content hash, once computed.
    fp: OnceLock<u64>,
}

/// What every filter over a table's rows has in common, in one state of the relationships.
#[derive(Debug)]
struct Shape {
    path: Path,
    /// The columns of each table of `path`.
    cols: Vec<Arc<Vec<ColId>>>,
    links: Vec<Arc<Link>>,
}

/// A condition met in this evaluation.
#[derive(Debug)]
enum Known {
    /// The rows it was asked for so far.
    Asked(usize),
    Is(Filter),
    /// It is left to the general path.
    No,
}

/// What an evaluation keeps for its filters over fact tables.
#[derive(Debug, Default)]
pub(super) struct Facts {
    /// By table and state of the relationships; `None`: the general path.
    shapes: HashMap<(TabId, RelKey), Option<Arc<Shape>>>,
    /// Conditions whose value depends on the row alone, by their text (with their variables'
    /// values).
    conds: HashMap<(TabId, String, RelKey), Known>,
}

impl Engine<'_, '_> {
    /// The filters of the filter argument `e` when it is a fact table, or `FILTER` of one (of all
    /// its rows, with `ALL`) by conditions on its columns; `None`: the general path.
    pub(super) fn fact_filters(&mut self, e: &Expr, s: &Scope) -> Result<Option<Vec<Filter>>, Fail> {
        if off() || self.store.is_none() {
            return Ok(None);
        }
        let mut conds = Vec::new();
        let Some((t, all)) = self.fact_source(e, s.env, &mut conds) else {
            return Ok(None);
        };
        let Some(shape) = self.fact_shape(s.fc, t)? else {
            return Ok(None);
        };
        let mut filters = if all {
            Vec::new()
        } else {
            let unfolded = self.unfold(s.fc, t)?;
            let reach = self.reach(s.fc, t)?;
            let seen = unfolded.as_ref().unwrap_or(s.fc);
            let reaches = |f: &&Filter| reach.get(f.table).copied().unwrap_or(true);
            seen.filters.iter().filter(reaches).cloned().collect()
        };
        for c in conds {
            let work = self.work;
            // (an error is left to the general path, which may not meet it)
            let Ok(Some(f)) = self.fact_condition(t, all, c, s) else {
                self.work = work;
                return Ok(None);
            };
            filters.push(f);
        }
        hit();
        let fact = Arc::new(FactRows {
            filters,
            rels: s.fc.rels.clone(),
            masks: shape.path.iter().map(|_| OnceLock::new()).collect(),
            shape: Arc::clone(&shape),
            fp: OnceLock::new(),
        });
        let mut out = Vec::with_capacity(shape.path.len().saturating_add(shape.links.len()));
        for (i, ((d, _), cols)) in shape.path.iter().zip(&shape.cols).enumerate() {
            out.push(Filter {
                table: *d,
                cols: Arc::clone(cols),
                kind: FKind::Fact(Arc::clone(&fact), i),
            });
        }
        let own = shape.cols.first().cloned().unwrap_or_default();
        out.extend(shape.links.iter().map(|l| Filter {
            table: t,
            cols: Arc::clone(&own),
            kind: FKind::Link(Arc::clone(l)),
        }));
        Ok(Some(out))
    }

    /// The model table `e` filters, whether all its rows are (`ALL`), and the conditions its rows
    /// must meet (`&&` taken apart), in `conds`.
    fn fact_source<'e>(
        &mut self,
        mut e: &'e Expr,
        env: &Env,
        conds: &mut Vec<&'e Expr>,
    ) -> Option<(TabId, bool)> {
        loop {
            match e {
                Expr::Name { name, .. } => {
                    if env.iter().any(|(n, _)| n.eq_ignore_ascii_case(name)) {
                        return None;
                    }
                    // the conditions of the innermost `FILTER` first
                    conds.reverse();
                    return self.table_id(name).map(|t| (t, false));
                }
                Expr::Call { name, args, .. } => match args.as_slice() {
                    [Some(src), Some(cond)] if name.eq_ignore_ascii_case("FILTER") => {
                        conjuncts(cond, conds);
                        e = src;
                    }
                    [Some(src @ Expr::Name { .. })]
                        if !conds.is_empty() && name.eq_ignore_ascii_case("ALL") =>
                    {
                        // (`ALL` names a table of the model, whatever the variables)
                        return self.fact_source(src, &Env::new(), conds).map(|(t, _)| (t, true));
                    }
                    _ => return None,
                },
                _ => return None,
            }
        }
    }

    /// What the filters over the rows of `t` have in common in the relationship state of `fc`;
    /// `None`: `t` is not a table this covers.
    fn fact_shape(&mut self, fc: &FCtx, t: TabId) -> Result<Option<Arc<Shape>>, Fail> {
        let key = (t, rel_key(fc));
        if let Some(s) = self.facts.shapes.get(&key) {
            return Ok(s.clone());
        }
        let shape = self.make_shape(fc, t)?.map(Arc::new);
        self.facts.shapes.insert(key, shape.clone());
        Ok(shape)
    }

    fn make_shape(&mut self, fc: &FCtx, t: TabId) -> Result<Option<Shape>, Fail> {
        let n = self.rows(t)?;
        // a table at the one side of a relationship can have a blank row
        let one_side = |r: &super::Rel| (r.to_t == t && r.to_one) || (r.from_t == t && r.from_one);
        if n < MIN_ROWS || self.rels.iter().any(one_side) || self.tabs.iter().any(|x| x.hidden_blank) {
            return Ok(None);
        }
        let path = self.expanded_in(fc, t);
        // a filter on a table of the path comes back to `t` by that path alone: each row kept
        // passes the filter its own rows make there
        for (d, _) in path.iter().skip(1) {
            let mut ways = Vec::new();
            let mut visited = vec![false; self.tabs.len()];
            let mut seen = visited.clone();
            let target = Some(*d);
            self.walk(
                fc,
                t,
                None,
                &mut visited,
                0,
                target,
                &mut Vec::new(),
                &mut ways,
                &mut seen,
            );
            let [way] = ways.as_slice() else {
                return Ok(None);
            };
            let hops: Vec<usize> = way.iter().map(|(r, _)| *r).collect();
            if !way.iter().all(|(_, to_one)| *to_one) || hops_to(&path, *d) != Some(hops) {
                return Ok(None);
            }
        }
        Ok(Some(Shape {
            cols: path.iter().map(|(d, _)| Arc::new(self.table_cols(*d))).collect(),
            links: self.replaceable_links(t, &path)?,
            path,
        }))
    }

    /// The rows of `t` the condition `e` keeps (`all`: of every row, else of those `s` shows), as a
    /// filter on the columns it reads; `None`: the general path.
    fn fact_condition(&mut self, t: TabId, all: bool, e: &Expr, s: &Scope) -> Result<Option<Filter>, Fail> {
        let mut deps = Vec::new();
        let by_row = self.row_deps(s.fc, e, t, s.env, &mut deps, 0)?;
        if !by_row {
            // a value read in the filter context (`MAX('Date'[Date])`): another in each cell
            deps.clear();
            if !self.with_parts(e, s, |eng| eng.row_deps(s.fc, e, t, s.env, &mut deps, 0))? {
                return Ok(None);
            }
        }
        let n = self.rows(t)?;
        let mut combos = 1usize;
        for c in &deps {
            combos = combos.saturating_mul(self.col(*c)?.values.len());
        }
        let cheap = combos.min(n) <= FEW_COMBOS
            || deps.len() == 1 && self.with_parts(e, s, |eng| eng.compares_values(e, t, s))?;
        if !by_row {
            return match (deps.as_slice(), cheap) {
                ([c], true) => self.codes_kept(t, *c, e, s),
                _ => Ok(None),
            };
        }
        let key = (t, cond_text(e, s.env), rel_key(s.fc));
        let asked = match self.facts.conds.get(&key) {
            Some(Known::Is(f)) => return Ok(Some(f.clone())),
            Some(Known::No) => return Ok(None),
            Some(Known::Asked(rows)) => *rows,
            None => 0,
        };
        if !cheap {
            // evaluated for every combination once the rows asked for would have cost as much
            let shown = if all { n } else { self.rows_shown(t, s.fc)? };
            // (a list of rows costs a pass over the table besides)
            let asked = asked.saturating_add(shown).saturating_add(n / 16);
            if asked < combos.min(n) {
                self.facts.conds.insert(key, Known::Asked(asked));
                return Ok(None);
            }
        }
        let made = match deps.as_slice() {
            [] => None,
            [c] => self.codes_kept(t, *c, e, s).ok().flatten(),
            _ => self.rows_kept_by(t, &deps, e, s).ok().flatten(),
        };
        let known = made.clone().map_or(Known::No, Known::Is);
        self.facts.conds.insert(key, known);
        Ok(made)
    }

    /// The rows of `t` visible in `fc`.
    fn rows_shown(&mut self, t: TabId, fc: &FCtx) -> Result<usize, Fail> {
        let Some(c) = self.value_cols(t).first().copied() else {
            return Ok(0);
        };
        Ok(match self.aggregate_storage(Agg::CountRows, c, fc)? {
            Some(V::Num(n)) => n as usize,
            _ => 0,
        })
    }

    /// The values of `c`, the one column of `t` the condition `e` reads, for which it holds.
    fn codes_kept(&mut self, t: TabId, c: ColId, e: &Expr, s: &Scope) -> Result<Option<Filter>, Fail> {
        let d = self.col(c)?;
        let Some(first) = d.rows_of_codes() else {
            return Ok(None);
        };
        // a row of each value
        let rows: Vec<u32> = first.iter().copied().filter(|r| *r != NONE).collect();
        let Tab::Rows { rows, .. } = self.filter_tab(&Tab::rows_of(t, rows), e, s)? else {
            return Ok(None);
        };
        let codes: Vec<u32> = rows.iter().filter_map(|r| d.codes.get(*r as usize)).collect();
        self.codes_filter(c, &codes).map(Some)
    }

    /// The rows of `t` for which the condition `e`, which reads its columns `cols`, holds.
    fn rows_kept_by(
        &mut self,
        t: TabId,
        cols: &[ColId],
        e: &Expr,
        s: &Scope,
    ) -> Result<Option<Filter>, Fail> {
        let n = self.rows(t)?;
        let every = Tab::rows_of(t, (0..n).filter_map(|r| u32::try_from(r).ok()).collect());
        let kept = self.with_parts(e, s, |eng| eng.filter_by_codes(&every, e, s))?;
        let Some(Tab::Rows { rows, .. }) = kept else {
            return Ok(None);
        };
        let mut m = vec![false; n.saturating_add(1)];
        for r in rows.iter() {
            if let Some(k) = m.get_mut(*r as usize) {
                *k = true;
            }
        }
        let m = Arc::new(m);
        self.hold_mask(&m, &move || format!("the rows of a condition over {n} rows"))?;
        Ok(Some(Filter {
            table: t,
            cols: Arc::new(cols.to_vec()),
            kind: FKind::Rows(m),
        }))
    }

    /// `fc` for the rows of `t`, its filters over `t`'s rows replaced by those they are made of and
    /// what they say of the tables `t` reaches left out. The same rows of `t`, whose virtual blank
    /// row none of them keeps. `None`: `fc` has no such filter made in its relationship state.
    pub(super) fn unfold(&self, fc: &FCtx, t: TabId) -> Result<Option<FCtx>, Fail> {
        let facts: Vec<&Arc<FactRows>> = fc
            .filters
            .iter()
            .filter(|f| f.table == t)
            .filter_map(|f| match &f.kind {
                FKind::Fact(k, 0) if k.rels == fc.rels => Some(k),
                _ => None,
            })
            .collect();
        if facts.is_empty() {
            return Ok(None);
        }
        let mut out: Vec<Filter> = Vec::with_capacity(fc.filters.len());
        let mut add = |f: &Filter| {
            if !out.iter().any(|o| same_filter(o, f)) {
                out.push(f.clone());
            }
        };
        for f in &fc.filters {
            match &f.kind {
                FKind::Fact(k, i) if facts.iter().any(|x| Arc::ptr_eq(x, k)) => {
                    if *i == 0 {
                        k.filters.iter().for_each(&mut add);
                    }
                }
                // (a link made of the relationships still followed keeps every row)
                FKind::Link(l)
                    if facts
                        .iter()
                        .any(|k| k.shape.links.iter().any(|x| Arc::ptr_eq(x, l))) => {}
                _ => add(f),
            }
        }
        Ok(Some(FCtx {
            filters: out,
            rels: fc.rels.clone(),
            applied: fc.applied,
            memo: Default::default(),
        }))
    }

    /// The rows the filter keeps of table `i` of its path (one more slot: the virtual blank row),
    /// as [`Engine::rows_filters`] makes them.
    pub(super) fn fact_mask(&mut self, k: &FactRows, i: usize) -> Result<Arc<Vec<bool>>, Fail> {
        let (Some(slot), Some((d, how))) = (k.masks.get(i), k.shape.path.get(i)) else {
            return internal();
        };
        if let Some(m) = slot.get() {
            return Ok(Arc::clone(m));
        }
        let n = self.rows(*d)?;
        let m = match how {
            None => {
                let fc = FCtx {
                    filters: k.filters.clone(),
                    rels: k.rels.clone(),
                    ..FCtx::default()
                };
                let mut m = match self.pred(&fc, *d)? {
                    Some(p) => self.materialize(&p)?,
                    None => vec![true; n.saturating_add(1)],
                };
                // the table's rows, never its blank row
                if let Some(b) = m.get_mut(n) {
                    *b = false;
                }
                m
            }
            Some((r, from)) => {
                // (each table of the path comes after the one it is reached from)
                let at = k.shape.path.iter().take(i).position(|(x, _)| x == from);
                let Some(at) = at else {
                    return internal();
                };
                let sub = self.fact_mask(k, at)?;
                self.propagate(*r, true, &sub, n)?
            }
        };
        let m = Arc::new(m);
        self.hold_mask(&m, &move || format!("a row mask of {n} rows"))?;
        Ok(Arc::clone(slot.get_or_init(|| m)))
    }

    /// The content hash of a filter over a fact table's rows: of the filters it is made of.
    pub(super) fn fact_fp(&mut self, k: &FactRows) -> Result<u64, Fail> {
        if let Some(fp) = k.fp.get() {
            return Ok(*fp);
        }
        let mut fps = Vec::with_capacity(k.filters.len());
        for f in &k.filters {
            fps.push(self.filter_fp(f)?);
        }
        fps.sort_unstable();
        let mut h = std::collections::hash_map::DefaultHasher::new();
        (k.parts().0, fps, rel_key_of(&k.rels)).hash(&mut h);
        Ok(*k.fp.get_or_init(|| h.finish()))
    }
}

impl FactRows {
    /// The fact table, and the filters its rows pass.
    pub(super) fn parts(&self) -> (TabId, &[Filter]) {
        (self.shape.path.first().map_or(0, |(t, _)| *t), &self.filters)
    }
}

/// `e` as the conditions `&&` joins, the last first.
fn conjuncts<'e>(e: &'e Expr, out: &mut Vec<&'e Expr>) {
    let mut left = e;
    while let Expr::Binary { op, lhs, rhs, .. } = left
        && op == "&&"
    {
        out.push(rhs);
        left = lhs;
    }
    out.push(left);
}

/// The text of `e`, and the values of the variables it names.
fn cond_text(e: &Expr, env: &Env) -> String {
    let mut out = format!("{e:?}");
    let mut names = Vec::new();
    names_of(e, &mut names, 0);
    for name in names {
        let lower = name.to_lowercase();
        if let Some((_, b)) = env.iter().rev().find(|(n, _)| *n == lower) {
            // (a constant and a value computed from data do not match texts the same way)
            let (how, v) = match b {
                Bind::S(v) => ("S", v),
                Bind::C(v) => ("C", v),
                _ => continue,
            };
            out.push_str(&format!("\u{0}{lower}{how}{v:?}"));
        }
    }
    out
}

/// The names `e` holds (deeper than [`Engine::row_deps`] looks: none).
fn names_of<'e>(e: &'e Expr, out: &mut Vec<&'e str>, depth: usize) {
    if depth > 64 {
        return;
    }
    let d = depth.saturating_add(1);
    match e {
        Expr::Name { name, .. } => out.push(name),
        Expr::Unary { operand, .. } => names_of(operand, out, d),
        Expr::Binary { lhs, rhs, .. } => {
            names_of(lhs, out, d);
            names_of(rhs, out, d);
        }
        Expr::Call { args, .. } => args.iter().flatten().for_each(|a| names_of(a, out, d)),
        _ => {}
    }
}

/// Whether two filters are one (their rows or values held in the same place).
fn same_filter(a: &Filter, b: &Filter) -> bool {
    a.table == b.table
        && a.cols == b.cols
        && match (&a.kind, &b.kind) {
            (FKind::Code(x), FKind::Code(y)) => x == y,
            (FKind::Codes(x), FKind::Codes(y)) | (FKind::Rows(x), FKind::Rows(y)) => Arc::ptr_eq(x, y),
            (FKind::Fact(x, i), FKind::Fact(y, j)) => i == j && Arc::ptr_eq(x, y),
            (FKind::Link(x), FKind::Link(y)) => Arc::ptr_eq(x, y),
            _ => false,
        }
}

#[cfg(test)]
thread_local! {
    /// The path turned off (every filter over a table's rows is a list of rows), and the filters
    /// it made, for the tests.
    static OFF: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    static HITS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// Turns the path off (`true`) or on, on this thread (tests).
#[cfg(test)]
pub(super) fn set_facts_off(off: bool) {
    OFF.with(|o| o.set(off));
}

/// The filters made this way so far on this thread.
#[cfg(test)]
pub(super) fn facts_hits() -> usize {
    HITS.with(std::cell::Cell::get)
}

fn off() -> bool {
    #[cfg(test)]
    {
        OFF.with(std::cell::Cell::get)
    }
    #[cfg(not(test))]
    {
        false
    }
}

fn hit() {
    #[cfg(test)]
    HITS.with(|h| h.set(h.get().saturating_add(1)));
}
