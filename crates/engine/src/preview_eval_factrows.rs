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
//! Joined conditions are taken apart. A condition on one column is evaluated once per value of it.
//! One on several columns is evaluated by blocks of rows (`preview_eval_blocks.rs`), or once per
//! combination of values when these are few and it is compared with a value of the filter
//! context, another in each cell ([`CondRows`]): the cells then share one scan grouped by the
//! columns too. A measure in the condition is first written as an expression over the row
//! (`preview_eval_rowmeasure.rs`). A table variable holds the filters its rows are made of
//! ([`Engine::table_bind`]) and makes the rows when something reads them.
//!
//! The general path runs for everything else: a table with a blank row under `ALL`, a table
//! reached by two ways, columns with too many combinations for the rows asked for so far when the
//! condition is not evaluated by blocks, and any evaluation error, which that path reports or not
//! as before.

use std::collections::{HashMap, VecDeque};
use std::hash::{Hash, Hasher};
use std::rc::Rc;
use std::sync::{Arc, OnceLock};

use bicraft_dax::ast::Expr;

use super::super::store::ColData;
use super::once::Rows;
use super::storage::blocks::{Program, rows_of_combos};
use super::storage::{MAX_SET_CARD, RelKey, rel_key, rel_key_of};
use super::topn::Lazy;
use super::{
    Agg, Bind, ColId, Engine, Env, FCtx, FKind, Fail, Filter, Link, NONE, RelOverride, Scope, Tab, TabId, V,
    hops_to, internal, truth,
};

/// Fewest rows of a table filtered this way.
const MIN_ROWS: usize = 64;

/// Fewest rows of a table at the one side of a relationship filtered this way: the rows kept of a
/// smaller one are a set of codes of its key ([`Engine::row_codes`]).
#[cfg(not(test))]
const MIN_ONE_SIDE: usize = MAX_SET_CARD;
#[cfg(test)]
const MIN_ONE_SIDE: usize = MAX_SET_CARD / 16;

/// Conditions of several columns whose rows are held for the cells to come.
const HELD_CONDS: usize = 8;

/// Combinations of values a condition is evaluated for whatever the rows asked for (few in tests, so
/// that they pass them).
#[cfg(not(test))]
const FEW_COMBOS: usize = 1 << 12;
#[cfg(test)]
const FEW_COMBOS: usize = 64;

/// Most combinations of values a condition with a value of the filter context is evaluated for in
/// each cell, the cells' scan grouped by the columns.
const MAX_GROUPED_COMBOS: usize = 1 << 12;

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

/// The rows where a condition on several columns holds.
#[derive(Debug)]
pub(super) struct CondRows {
    /// Its content hash: of what it is made of.
    pub(super) fp: u64,
    /// When the combinations of the columns' codes are few: the columns' data and those it keeps.
    few: Option<Few>,
    rows: usize,
    /// The rows kept (one more slot, never kept: the virtual blank row), made when first read.
    mask: OnceLock<Arc<Vec<bool>>>,
}

type Few = (Vec<Arc<ColData>>, Vec<Vec<u32>>);

impl CondRows {
    /// The combinations of the columns' codes it keeps; none: they are not known, or none is.
    pub(super) fn combos(&self) -> &[Vec<u32>] {
        self.few.as_ref().map_or(&[], |(_, kept)| kept.as_slice())
    }
}

/// A row of each combination of the values of some columns: the row, and the codes.
type Combos = Arc<Vec<(u32, Vec<u32>)>>;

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
    /// The last conditions of several columns evaluated by blocks, by their content hash.
    held: VecDeque<Arc<CondRows>>,
    /// The combinations of values of the columns of a table.
    combos: HashMap<(TabId, Vec<ColId>), Combos>,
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
        // (`ALL` lists the blank row, which no filter here keeps)
        if all && self.has_blank_row(t)? {
            return Ok(None);
        }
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
            let Ok(Some(f)) = self.row_condition(&shape, all, c, s, &filters) else {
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
        let one_side = |r: &super::Rel| (r.to_t == t && r.to_one) || (r.from_t == t && r.from_one);
        let least = if self.rels.iter().any(one_side) {
            MIN_ONE_SIDE
        } else {
            MIN_ROWS
        };
        if n < least || self.tabs.iter().any(|x| x.hidden_blank) {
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

    /// [`Engine::fact_condition`], the measures of the condition written over the row first.
    fn row_condition(
        &mut self,
        shape: &Shape,
        all: bool,
        e: &Expr,
        s: &Scope,
        seen: &[Filter],
    ) -> Result<Option<Filter>, Fail> {
        let t = shape.path.first().map_or(0, |(t, _)| *t);
        if let Some((env, body)) = self.free_vars(e, s, &Rows::of_table(t)) {
            return self.row_condition(shape, all, body, &Scope { env: &env, ..*s }, seen);
        }
        let mut found = false;
        let once = self.over_row(e, t, s.env, 1, &mut found)?;
        if !found {
            return self.fact_condition(t, all, e, s, seen);
        }
        let Some(once) = once else {
            return Ok(None);
        };
        // the context transition must leave no filter that reaches `t` besides the row's
        if !s.rc.is_empty() || !self.groups.is_empty() {
            return Ok(None);
        }
        let reach = self.reach(s.fc, t)?;
        let replaced = |f: &Filter| {
            !reach.get(f.table).copied().unwrap_or(true) || shape.path.iter().any(|(d, _)| *d == f.table)
        };
        if !s.fc.filters.iter().all(replaced) {
            return Ok(None);
        }
        let Some(equal) = self.equal_rows(t)? else {
            return Ok(None);
        };
        let Some(first) = self.fact_condition(t, all, &once, s, seen)? else {
            return Ok(None);
        };
        if equal.rows.is_empty() {
            return Ok(Some(first));
        }
        let mut by_times = Vec::with_capacity(equal.times.len());
        for times in &equal.times {
            let Some(e) = self.over_row(e, t, s.env, *times, &mut found)? else {
                return Ok(None);
            };
            match self.fact_condition(t, all, &e, s, seen)? {
                Some(f) => by_times.push((*times, f)),
                None => return Ok(None),
            }
        }
        let mut h = std::collections::hash_map::DefaultHasher::new();
        (t, self.filter_fp(&first)?).hash(&mut h);
        for (times, f) in &by_times {
            (times, self.filter_fp(f)?).hash(&mut h);
        }
        let fp = h.finish();
        let cols = Arc::new(self.value_cols(t));
        if let Some(k) = self.held_cond(fp) {
            return Ok(Some(cond_filter(t, cols, k)));
        }
        let mut m = self.rows_passing(t, std::slice::from_ref(&first), s.fc)?;
        for (times, f) in &by_times {
            let own = self.rows_passing(t, std::slice::from_ref(f), s.fc)?;
            for (r, _) in equal.rows.iter().filter(|(_, n)| n == times) {
                if let (Some(k), Some(o)) = (m.get_mut(*r as usize), own.get(*r as usize)) {
                    *k = *o;
                }
            }
        }
        let k = self.hold_cond(fp, m)?;
        Ok(Some(cond_filter(t, cols, k)))
    }

    /// The rows of `t` that `filters` keep in the relationship state of `fc`, never its blank row.
    fn rows_passing(&mut self, t: TabId, filters: &[Filter], fc: &FCtx) -> Result<Vec<bool>, Fail> {
        let fc = FCtx {
            filters: filters.to_vec(),
            rels: fc.rels.clone(),
            ..FCtx::default()
        };
        let n = self.rows(t)?;
        let mut m = match self.pred(&fc, t)? {
            Some(p) => self.materialize(&p)?,
            None => vec![true; n.saturating_add(1)],
        };
        if let Some(b) = m.get_mut(n) {
            *b = false;
        }
        Ok(m)
    }

    /// The condition whose content hash is `fp`, when its rows are still held.
    fn held_cond(&self, fp: u64) -> Option<Arc<CondRows>> {
        self.facts.held.iter().find(|k| k.fp == fp).map(Arc::clone)
    }

    /// Holds the rows `m` of the condition whose content hash is `fp`.
    fn hold_cond(&mut self, fp: u64, m: Vec<bool>) -> Result<Arc<CondRows>, Fail> {
        let rows = m.len().saturating_sub(1);
        let m = Arc::new(m);
        self.hold_mask(&m, &move || format!("the rows of a condition over {rows} rows"))?;
        let k = Arc::new(CondRows {
            fp,
            few: None,
            rows,
            mask: OnceLock::from(m),
        });
        if self.facts.held.len() >= HELD_CONDS {
            self.facts.held.pop_front();
        }
        self.facts.held.push_back(Arc::clone(&k));
        Ok(k)
    }

    /// The rows a condition on several columns keeps.
    pub(super) fn cond_mask(&mut self, k: &CondRows) -> Result<Arc<Vec<bool>>, Fail> {
        if let Some(m) = k.mask.get() {
            return Ok(Arc::clone(m));
        }
        let Some((datas, kept)) = &k.few else {
            return internal();
        };
        let rows = k.rows;
        self.tick(rows)?;
        let Some(m) = rows_of_combos(rows, datas, kept) else {
            return internal();
        };
        let m = Arc::new(m);
        self.hold_mask(&m, &move || format!("the rows of a condition over {rows} rows"))?;
        Ok(Arc::clone(k.mask.get_or_init(|| m)))
    }

    /// The rows of `t` the condition `e` keeps (`all`: of every row, else of those `s` shows), as a
    /// filter on the columns it reads; `None`: the general path. `seen`: the filters the rows it is
    /// asked for pass, which a condition with a value of the filter context is evaluated among.
    fn fact_condition(
        &mut self,
        t: TabId,
        all: bool,
        e: &Expr,
        s: &Scope,
        seen: &[Filter],
    ) -> Result<Option<Filter>, Fail> {
        let rows = Rows::of_table(t);
        let mut deps = Vec::new();
        let by_row = self.row_deps(s.fc, e, t, s.env, &mut deps, 0)?;
        if !by_row {
            // a value read in the filter context (`MAX('Date'[Date])`): another in each cell
            deps.clear();
            if !self.with_parts(e, s, &rows, |eng| eng.row_deps(s.fc, e, t, s.env, &mut deps, 0))? {
                return Ok(None);
            }
        }
        let n = self.rows(t)?;
        let mut combos = 1usize;
        for c in &deps {
            combos = combos.saturating_mul(self.col(*c)?.values.len());
        }
        if !by_row && deps.len() > 1 && combos <= MAX_GROUPED_COMBOS {
            return self.combos_kept(t, &deps, e, s);
        }
        let key = (t, cond_text(e, s.env), rel_key(s.fc));
        let asked = match self.facts.conds.get(&key).filter(|_| by_row) {
            Some(Known::Is(f)) => return Ok(Some(f.clone())),
            Some(Known::No) => return Ok(None),
            Some(Known::Asked(rows)) => *rows,
            None => 0,
        };
        let ordered = deps.len() == 1 && self.with_parts(e, s, &rows, |eng| eng.compares_values(e, t, s))?;
        let cheap = ordered || deps.len() < 2 && combos.min(n) <= FEW_COMBOS;
        // (a condition of few values that is the same in every cell is evaluated once)
        let program = if ordered || cheap && by_row {
            None
        } else {
            self.block_program(e, t, s)?
        };
        if !cheap && program.is_none() && combos.min(n) > FEW_COMBOS {
            if !by_row {
                return Ok(None);
            }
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
            [] => Ok(None),
            [c] => self.codes_kept(t, *c, e, s, program.as_ref()),
            _ => {
                let seen = if by_row { &[][..] } else { seen };
                self.rows_kept_by(t, &deps, e, s, program.as_ref(), seen)
            }
        };
        if !by_row {
            return made;
        }
        let made = made.ok().flatten();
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

    /// The values of `c`, the one column of `t` the condition `e` reads, for which it holds
    /// (`program`: `e` by blocks).
    fn codes_kept(
        &mut self,
        t: TabId,
        c: ColId,
        e: &Expr,
        s: &Scope,
        program: Option<&Program>,
    ) -> Result<Option<Filter>, Fail> {
        let d = self.col(c)?;
        let Some(first) = d.rows_of_codes() else {
            return Ok(None);
        };
        // a row of each value
        let rows: Vec<u32> = first.iter().copied().filter(|r| *r != NONE).collect();
        let kept = match program {
            Some(p) => {
                self.tick(rows.len())?;
                let Some(vals) = p.values(&rows) else {
                    return Ok(None);
                };
                let mut kept = Vec::new();
                for (r, v) in rows.iter().zip(&vals) {
                    if truth(v)? {
                        kept.push(*r);
                    }
                }
                kept
            }
            None => match self.filter_tab(&Tab::rows_of(t, rows), e, s)? {
                Tab::Rows { rows, .. } => rows.to_vec(),
                Tab::Tuples { .. } => return Ok(None),
            },
        };
        let codes: Vec<u32> = kept.iter().filter_map(|r| d.codes.get(*r as usize)).collect();
        self.codes_filter(c, &codes).map(Some)
    }

    /// The rows of `t` for which the condition `e`, which reads its columns `cols`, holds
    /// (`program`: `e` by blocks), among those the filters `seen` keep.
    #[allow(clippy::too_many_arguments)]
    fn rows_kept_by(
        &mut self,
        t: TabId,
        cols: &[ColId],
        e: &Expr,
        s: &Scope,
        program: Option<&Program>,
        seen: &[Filter],
    ) -> Result<Option<Filter>, Fail> {
        let cols = Arc::new(cols.to_vec());
        let mut h = std::collections::hash_map::DefaultHasher::new();
        (t, cond_text(e, s.env), rel_key(s.fc)).hash(&mut h);
        if let Some(p) = program {
            p.hash_constants(&mut h);
            for f in seen {
                self.filter_fp(f)?.hash(&mut h);
            }
            let fp = h.finish();
            if let Some(k) = self.held_cond(fp) {
                return Ok(Some(cond_filter(t, cols, k)));
            }
            let of = match seen {
                [] => None,
                _ => Some(self.rows_passing(t, seen, s.fc)?),
            };
            if let Some(m) = self.rows_by_blocks(t, p, of.as_deref())? {
                let k = self.hold_cond(fp, m)?;
                return Ok(Some(cond_filter(t, cols, k)));
            }
            return Ok(None);
        }
        let n = self.rows(t)?;
        let every = Tab::rows_of(t, (0..n).filter_map(|r| u32::try_from(r).ok()).collect());
        let kept = self.with_parts(e, s, &Rows::of_table(t), |eng| eng.filter_by_codes(&every, e, s))?;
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
            cols,
            kind: FKind::Rows(m),
        }))
    }

    /// The combinations of the values of `cols`, few, for which the condition `e` over the rows of
    /// `t` holds.
    fn combos_kept(&mut self, t: TabId, cols: &[ColId], e: &Expr, s: &Scope) -> Result<Option<Filter>, Fail> {
        let datas = cols.iter().map(|c| self.col(*c)).collect::<Result<Vec<_>, _>>()?;
        let n = self.rows(t)?;
        let key = (t, cols.to_vec());
        let combos = match self.facts.combos.get(&key) {
            Some(c) => Arc::clone(c),
            None => {
                self.tick(n)?;
                let Some(first) = first_rows_of_combos(n, &datas) else {
                    return internal();
                };
                let c = Arc::new(first);
                self.facts.combos.insert(key, Arc::clone(&c));
                c
            }
        };
        let rows = Tab::rows_of(t, combos.iter().map(|(r, _)| *r).collect());
        let Tab::Rows { rows, .. } = self.filter_tab(&rows, e, s)? else {
            return Ok(None);
        };
        // (both ascending)
        let mut kept = Vec::with_capacity(rows.len());
        let mut left = rows.iter().peekable();
        for (r, codes) in combos.iter() {
            if left.next_if(|k| *k == r).is_some() {
                kept.push(codes.clone());
            }
        }
        let mut h = std::collections::hash_map::DefaultHasher::new();
        (t, cols, &kept).hash(&mut h);
        let k = Arc::new(CondRows {
            fp: h.finish(),
            few: Some((datas, kept)),
            rows: n,
            mask: OnceLock::new(),
        });
        Ok(Some(cond_filter(t, Arc::new(cols.to_vec()), k)))
    }

    /// The binding of a table variable whose expression is `e`: a filter over a fact table's rows
    /// by what selects them, its rows made when something reads them ([`Engine::force_lazy`]).
    pub(super) fn table_bind(&mut self, e: &Expr, s: &Scope) -> Result<Bind, Fail> {
        if matches!(e, Expr::Call { .. })
            && let Some(filters) = self.fact_filters(e, s)?
        {
            return Ok(Bind::L(Rc::new(Lazy {
                expr: e.clone(),
                env: Env::new(),
                cell: Default::default(),
                fact: Some(FactVar {
                    filters,
                    rels: rel_key(s.fc),
                }),
            })));
        }
        Ok(Bind::T(self.table(e, s)?))
    }

    /// The rows of a table variable held as the filters that select them.
    pub(super) fn fact_var_rows(&mut self, f: &FactVar) -> Result<Tab, Fail> {
        let made = f.filters.iter().find_map(|f| match &f.kind {
            FKind::Fact(k, 0) => Some((f.table, Arc::clone(k))),
            _ => None,
        });
        let Some((t, k)) = made else {
            return internal();
        };
        let m = self.fact_mask(&k, 0)?;
        self.tick(m.len())?;
        let kept = m.iter().enumerate().filter(|(_, k)| **k);
        let rows: Vec<u32> = kept.filter_map(|(r, _)| u32::try_from(r).ok()).collect();
        let n = rows.len();
        let tab = Tab::rows_of(t, rows);
        self.hold_tab(&tab, &move || format!("the table of a variable ({n} rows)"))?;
        Ok(tab)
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

/// A table variable held as the filters its rows are made of, and the relationship state they were
/// made in: the filter it is elsewhere covers the tables its rows reach there.
#[derive(Debug)]
pub(super) struct FactVar {
    filters: Vec<Filter>,
    rels: RelKey,
}

impl Lazy {
    /// The filters of the variable, a fact table's rows, as a filter argument in `fc`; `None`: from
    /// its rows.
    pub(super) fn fact_filters(&self, fc: &FCtx) -> Option<Vec<Filter>> {
        let f = self.fact.as_ref()?;
        (f.rels == rel_key(fc)).then(|| f.filters.clone())
    }
}

/// The filter on the columns `cols` of `t` that the condition `k` is.
fn cond_filter(t: TabId, cols: Arc<Vec<ColId>>, k: Arc<CondRows>) -> Filter {
    Filter {
        table: t,
        cols,
        kind: FKind::Cond(k),
    }
}

/// The first row of each combination of the values of `datas`, few, over `n` rows, in the order of
/// the rows.
fn first_rows_of_combos(n: usize, datas: &[Arc<ColData>]) -> Option<Vec<(u32, Vec<u32>)>> {
    let parts = datas.iter().map(|d| bicraft_scan::KeyPart {
        codes: d.codes.col(),
        lut: None,
        card: d.values.len(),
    });
    let key = bicraft_scan::Key::new(parts.collect())?;
    let sel = bicraft_scan::Selection::all(n);
    let first = bicraft_scan::scan_groups(&sel, &key, None, 4, bicraft_scan::FirstRow::new)?;
    let mut out: Vec<(u32, Vec<u32>)> = first
        .0
        .iter()
        .enumerate()
        .filter(|(_, r)| **r != NONE)
        .map(|(g, r)| (*r, key.codes(g)))
        .collect();
    out.sort_unstable();
    Some(out)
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
pub(super) fn cond_text(e: &Expr, env: &Env) -> String {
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
        Expr::Var { bindings, body, .. } => {
            bindings.iter().for_each(|b| names_of(&b.value, out, d));
            names_of(body, out, d);
        }
        Expr::TableCtor { rows: items, .. }
        | Expr::Tuple { items, .. }
        | Expr::Chain { operands: items, .. } => {
            items.iter().for_each(|a| names_of(a, out, d));
        }
        Expr::Number { .. } | Expr::Str { .. } | Expr::Bool { .. } | Expr::Column { .. } => {}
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
            (FKind::Cond(x), FKind::Cond(y)) => x.fp == y.fp,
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
