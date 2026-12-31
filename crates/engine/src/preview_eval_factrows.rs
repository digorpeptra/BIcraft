//! A filter over the rows of a fact table (`CALCULATE([Sales], FILTER(Sales, Sales[Amount] >
//! 1000))`) kept as what selects the rows instead of as a list of them (`docs/dev/storage-engine.md`,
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
//! (`preview_eval_rowmeasure.rs`), or its values are found by a key of the row
//! (`preview_eval_keyed.rs`); such a condition, and one with variables, is evaluated by blocks alone.
//! A table variable holds the filters its rows are made of ([`Engine::table_bind`]) and makes the
//! rows when something reads them.
//!
//! The general path runs for everything else: a table with a blank row under `ALL`, a table
//! reached by two ways, columns with too many combinations for the rows asked for so far when the
//! condition is not evaluated by blocks, and any evaluation error, which that path reports or not
//! as before.

use std::collections::{HashMap, HashSet, VecDeque};
use std::hash::{Hash, Hasher};
use std::rc::Rc;
use std::sync::{Arc, OnceLock};

use bicraft_dax::ast::Expr;
use bicraft_scan::pool::Once as _;

use super::super::store::ColData;
use super::once::{Bound, Rows};
use super::storage::blocks::{Part, Program, Shared, rows_of_combos};
use super::storage::keyed::{ByKey, for_blocks, ours};
use super::storage::{MAX_SET_CARD, RelKey, most_codes, pure_function, rel_key, rel_key_of, word_argument};
use super::topn::Lazy;
use super::{
    Agg, Bind, ColId, Engine, Env, FCtx, FKind, Fail, Filter, Link, NONE, RelOverride, Scope, Tab, TabId, V,
    hops_to, internal, truth,
};
use crate::preview::{bound, limit};

/// Fewest rows of a table filtered this way.
const MIN_ROWS: usize = 64;

/// Rows from which the numbers of a column of many are judged where the rows are.
pub(super) const ONE_A_ROW: usize = limit(1 << 16, 16);

/// Rows whose numbers are judged by vectors in the time one value of a column is judged alone, about.
pub(super) const ROWS_A_VALUE: usize = 16;

/// Fewest rows of a table at the one side of a relationship filtered this way: the rows kept of a
/// smaller one are a set of codes of its key ([`Engine::row_codes`]).
const MIN_ONE_SIDE: usize = limit(MAX_SET_CARD, MAX_SET_CARD / 16);

/// Conditions of several columns whose rows are held for the cells to come.
const HELD_CONDS: usize = 8;

/// The rows of a table compared one by one while a filter over the whole table is made, as a part of
/// the table ([`Engine::better_listed`]).
const LISTED: usize = 256;
const MAX_ASKED: usize = 4096;

/// Combinations of values a condition is evaluated for whatever the rows asked for (few in tests, so
/// that they pass them).
const FEW_COMBOS: usize = limit(1 << 12, 64);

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
    /// The rows compared one by one with a condition, by its text ([`Engine::better_listed`]).
    asked: HashMap<(TabId, String, RelKey), usize>,
    /// The last conditions of several columns evaluated by blocks, by their content hash.
    held: VecDeque<Arc<CondRows>>,
    /// The combinations of values of the columns of a table.
    combos: HashMap<(TabId, Vec<ColId>), Combos>,
    /// The values of measures by a key of the row, under the names conditions read them by
    /// ([`Engine::by_key`]); `None`: the general path.
    pub(super) by_key: HashMap<String, Option<Rc<ByKey>>>,
    /// The values of the columns that expressions evaluated by blocks read.
    pub(super) shared: Vec<Shared>,
    /// Those of the parts of such expressions that read one column, by their text (with their
    /// variables' values).
    pub(super) parts: HashMap<(TabId, String, RelKey), Part>,
    /// Measures written over the row of the condition being read ([`Engine::over_row`]).
    pub(super) written: usize,
}

impl Engine<'_, '_> {
    /// The filters of the filter argument `e` when it is a fact table, or `FILTER` of one (of all
    /// its rows, with `ALL`) by conditions on its columns; `None`: the general path.
    pub(super) fn fact_filters(&mut self, e: &Expr, s: &Scope) -> Result<Option<Vec<Filter>>, Fail> {
        if off() || self.store.is_none() {
            return Ok(None);
        }
        if let Some((env, e)) = self.listed_filter(e, s) {
            return self.fact_filters(&e, &Scope { env: &env, ..*s });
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
        let work = self.work;
        // (an error is left to the general path, which may not meet it)
        let mut kept = Vec::with_capacity(conds.len());
        for c in &conds {
            let Ok(Some(f)) = self.row_condition(&shape, all, c, s, &joined(&filters, &kept)) else {
                break;
            };
            kept.push(f);
        }
        if kept.len() < conds.len() {
            // one that fails alone may not in the rows the others leave it
            let Some(c) = together(&conds) else {
                self.work = work;
                return Ok(None);
            };
            let Ok(Some(f)) = self.row_condition(&shape, all, &c, s, &filters) else {
                self.work = work;
                return Ok(None);
            };
            kept = vec![f];
        }
        filters.extend(kept);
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

    /// [`Engine::kept_context`] for every cell of a grouping in `fc` at once: the table `src` filters
    /// (`FILTER(T, p)`), its name, and `fc` with the rows `p` keeps as filters on the columns it reads.
    /// `None`: another source, or a condition that reads more than the row, so that it is another in
    /// each cell.
    pub(super) fn kept_in_each_cell<'e>(
        &mut self,
        src: &'e Expr,
        s: &Scope,
        fc: &FCtx,
    ) -> Result<Option<(&'e Expr, TabId, FCtx)>, Fail> {
        if off() || self.store.is_none() || !s.rc.is_empty() {
            return Ok(None);
        }
        let mut conds = Vec::new();
        let Some((t, false)) = self.fact_source(src, s.env, &mut conds) else {
            return Ok(None);
        };
        // (no filter here keeps its blank row)
        if conds.is_empty()
            || self.rows(t)? < MIN_ROWS
            || self.has_blank_row(t)?
            || self.tabs.iter().any(|x| x.hidden_blank)
        {
            return Ok(None);
        }
        let mut out = fc.child();
        let inner = Scope { fc, ..*s };
        for c in &conds {
            if !self.row_deps(fc, c, t, s.env, &mut Vec::new(), 0)? {
                return Ok(None);
            }
        }
        // (an error is left to the general path, which may not meet it)
        let mut kept = Vec::with_capacity(conds.len());
        for c in &conds {
            let Ok(Some(f)) = self.fact_condition(t, false, c, &inner, &[]) else {
                break;
            };
            kept.push(f);
        }
        if kept.len() < conds.len() {
            // (one that fails alone may not in the rows the others leave it)
            let Some(c) = together(&conds) else {
                return Ok(None);
            };
            let Ok(Some(f)) = self.fact_condition(t, false, &c, &inner, &[]) else {
                return Ok(None);
            };
            kept = vec![f];
        }
        out.filters.extend(kept);
        let mut name = src;
        while let Expr::Call { args, .. } = name {
            let Some(Some(x)) = args.first() else {
                return Ok(None);
            };
            name = x;
        }
        hit();
        Ok(Some((name, t, out)))
    }

    /// The filter context whose rows of a fact table are those of `e`, `FILTER` of that table, and the
    /// table: what an iterator over `e` whose body reads the row alone, or a count of its rows, reads
    /// instead of a list. `None`: the general path.
    pub(super) fn kept_context(&mut self, e: &Expr, s: &Scope) -> Result<Option<(TabId, FCtx)>, Fail> {
        if off() || self.store.is_none() {
            return Ok(None);
        }
        let mut conds = Vec::new();
        let Some((t, all)) = self
            .fact_source(e, s.env, &mut conds)
            .filter(|_| !conds.is_empty())
        else {
            return Ok(None);
        };
        if !all && self.better_listed(t, &conds, e, s)? {
            return Ok(None);
        }
        let Some(filters) = self.fact_filters(e, s)? else {
            return Ok(None);
        };
        let mut fc = s.fc.child();
        let replaced: HashSet<ColId> = filters.iter().flat_map(|f| f.cols.iter().copied()).collect();
        self.remove_cols(&mut fc.filters, &replaced)?;
        // (`ALL` takes no filter around it, wherever it comes from)
        if all {
            let reach = self.reach(&fc, t)?;
            if fc
                .filters
                .iter()
                .any(|f| reach.get(f.table).copied().unwrap_or(true))
            {
                return Ok(None);
            }
        }
        fc.filters.extend(filters);
        Ok(Some((t, fc)))
    }

    /// Whether the few rows of `t` that `s` shows cost less to list, and to compare one by one, than the
    /// filter that `conds`, those of `e`, make over the whole table: when the condition reads a value
    /// of the filter context, or has not been asked for as many rows in all yet (another in each
    /// cell, by a variable, never is).
    fn better_listed(&mut self, t: TabId, conds: &[&Expr], e: &Expr, s: &Scope) -> Result<bool, Fail> {
        // (every row is shown)
        if s.fc.filters.is_empty() {
            return Ok(false);
        }
        let mut contextual = false;
        for c in conds {
            match self.cond_deps(c, t, s, &mut Vec::new(), &mut Vec::new(), 0)? {
                Some(of_context) => contextual |= of_context,
                // (a measure of the row: each is evaluated in a context of its own)
                None => return Ok(false),
            }
        }
        let shown = self.rows_shown(t, s.fc)?;
        let few = self.rows(t)? / LISTED;
        if contextual || shown >= few {
            return Ok(shown < few);
        }
        let key = (t, cond_text(e, s.env), rel_key(s.fc));
        if self.facts.asked.len() > MAX_ASKED {
            self.facts.asked.clear();
        }
        let asked = self.facts.asked.entry(key).or_insert(0);
        *asked = asked.saturating_add(shown);
        Ok(*asked < few)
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
        // the tables at the many side, whose rows a set of codes of its key selects
        let many: Vec<TabId> = self
            .rels
            .iter()
            .filter_map(|r| match (r.to_t == t && r.to_one, r.from_t == t && r.from_one) {
                (true, _) => Some(r.from_t),
                (_, true) => Some(r.to_t),
                _ => None,
            })
            .collect();
        let mut least = MIN_ROWS;
        for x in many {
            least = least.max(MIN_ONE_SIDE).max(most_codes(self.rows(x)?));
        }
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
            links: self.replaceable_links(&path)?,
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
        if let Some((env, e)) = self.split_vars(e, s, t) {
            return self.row_condition(shape, all, &e, &Scope { env: &env, ..*s }, seen);
        }
        if !self.turns_row(e, 0) {
            return self.fact_condition(t, all, e, s, seen);
        }
        if !self.groups.is_empty() {
            return Ok(None);
        }
        // (the rows around this one turn into filters too)
        let turned;
        let around = if s.rc.is_empty() {
            s.fc
        } else {
            turned = self.transitioned(s.fc, s.rc)?;
            &turned
        };
        let around = Scope { fc: around, ..*s };
        let mut counts = false;
        let Some(once) = self.over_row(e, t, &around, 1, &mut counts)? else {
            return Ok(None);
        };
        if !counts {
            return self.fact_condition(t, all, &once, s, seen);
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
            let Some(e) = self.over_row(e, t, &around, *times, &mut counts)? else {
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

    /// The rows of `t`, of all of them, the condition `e` keeps, a measure in it written over the row (one more slot,
    /// never kept: the virtual blank row); `None`: the general path.
    pub(super) fn fact_rows_where(
        &mut self,
        t: TabId,
        e: &Expr,
        s: &Scope,
    ) -> Result<Option<Arc<Vec<bool>>>, Fail> {
        if off() || self.store.is_none() {
            return Ok(None);
        }
        let Some(shape) = self.fact_shape(s.fc, t)? else {
            return Ok(None);
        };
        let Some(f) = self.row_condition(&shape, true, e, s, &[])? else {
            return Ok(None);
        };
        if let FKind::Cond(k) = &f.kind {
            // (known by what it is made of: its rows are neither copied nor read to tell it from others)
            let m = self.cond_mask(k)?;
            let fp = self.filter_fp(&f)?;
            self.know_rows(&m, fp)?;
            return Ok(Some(m));
        }
        Ok(Some(Arc::new(self.rows_passing(t, &[f], s.fc)?)))
    }

    /// The condition `e` over the rows of `t` with the variables it defines that read no row evaluated,
    /// in the variables in scope, and the others left (`VAR a = [Amount] VAR m = MAX('Date'[Month])
    /// RETURN a > m`); `None`: it has none of the first, or one is a table.
    pub(super) fn split_vars(&mut self, e: &Expr, s: &Scope, t: TabId) -> Option<(Env, Expr)> {
        let Expr::Var { bindings, body, span } = e else {
            return None;
        };
        self.store.as_ref()?;
        let mut env = s.env.clone();
        // (the values of the row, bound to a table: none of the filter context's reads them)
        let mut scope = s.env.clone();
        let mut left = Vec::new();
        let mut names: Vec<String> = Vec::new();
        for b in bindings {
            let name = b.name.to_lowercase();
            if names.contains(&name) || self.is_table_expr(&b.value, &scope) {
                return None;
            }
            if self.reads_no_row(&b.value, &scope, &Bound::default(), 0) {
                let v = self.scalar_bind(&b.value, &Scope { env: &env, ..*s }).ok()?;
                env.push((name.clone(), v.clone()));
                scope.push((name.clone(), v));
            } else {
                scope.push((name.clone(), Bind::T(Tab::rows_of(t, Vec::new()))));
                left.push(b.clone());
            }
            names.push(name);
        }
        if left.len() == bindings.len() {
            return None;
        }
        let e = match left.as_slice() {
            [] => (**body).clone(),
            _ => Expr::Var {
                bindings: left,
                body: body.clone(),
                span: *span,
            },
        };
        Some((env, e))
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

    /// The filter that keeps the rows `m` of `t`, whose content hash is `fp`.
    pub(super) fn rows_filter(&mut self, t: TabId, fp: u64, m: Vec<bool>) -> Result<Filter, Fail> {
        let k = match self.held_cond(fp) {
            Some(k) => k,
            None => self.hold_cond(fp, m)?,
        };
        Ok(cond_filter(t, Arc::new(self.value_cols(t)), k))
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
        self.tick_scan(rows)?;
        let Some(m) = rows_of_combos(rows, datas, kept) else {
            return internal();
        };
        let m = Arc::new(m);
        self.hold_mask(&m, &move || format!("the rows of a condition over {rows} rows"))?;
        Ok(Arc::clone(k.mask.once(|| m)))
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
        // (what the evaluator does not read, or reads by its variables: by blocks or not at all)
        let blocks = for_blocks(e, 0);
        let by_row = if blocks {
            match self.cond_deps(e, t, s, &mut Vec::new(), &mut deps, 0)? {
                Some(contextual) => !contextual,
                None => return Ok(None),
            }
        } else {
            self.row_deps(s.fc, e, t, s.env, &mut deps, 0)?
        };
        if !by_row && !blocks {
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
        if !by_row && deps.len() > 1 && combos <= bound(MAX_GROUPED_COMBOS, 1) {
            return self.combos_kept(t, &deps, e, s, blocks);
        }
        let key = (
            t,
            cond_text(e, s.env) + &self.around_text(&[e], s.fc)?,
            rel_key(s.fc),
        );
        let asked = match self.facts.conds.get(&key).filter(|_| by_row) {
            Some(Known::Is(f)) => return Ok(Some(f.clone())),
            Some(Known::No) => return Ok(None),
            Some(Known::Asked(rows)) => *rows,
            None => 0,
        };
        let ordered =
            !blocks && deps.len() == 1 && self.with_parts(e, s, &rows, |eng| eng.compares_values(e, t, s))?;
        // (many numbers are judged where the rows are, by vectors: sooner than each value alone, then each row by its value)
        if by_row
            && !blocks
            && !ordered
            && let [c] = deps.as_slice()
            && self.many_for_rows(*c, n)?
            && let Some(p) = self.block_program(e, t, s)?
            && let Ok(Some(f)) = self.rows_kept_by(t, &deps, e, s, Some(&p), &[])
        {
            #[cfg(test)]
            IN_ROWS.with(|n| n.set(n.get().saturating_add(1)));
            self.facts.conds.insert(key, Known::Is(f.clone()));
            return Ok(Some(f));
        }
        // (what the values of the one column tell needs no program, whose table of them all costs more)
        if by_row
            && !blocks
            && !ordered
            && let [c] = deps.as_slice()
        {
            let mut told = self.codes_kept(t, *c, e, s, None, true).ok().flatten();
            if told.is_none()
                && let Some(kept) = self.truths_by_code(e, t, s)?
            {
                told = Some(self.codes_allowed(*c, kept)?);
            }
            if let Some(f) = told {
                self.facts.conds.insert(key, Known::Is(f.clone()));
                return Ok(Some(f));
            }
        }
        let cheap = ordered || deps.len() < 2 && combos.min(n) <= FEW_COMBOS;
        // (a condition of few values that is the same in every cell is evaluated once)
        let program = if ordered || cheap && by_row && !blocks {
            None
        } else {
            self.block_program(e, t, s)?
        };
        if blocks && program.is_none() {
            return Ok(None);
        }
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
            // (one value for every row: all of them or none, by the values of any column)
            [] if blocks => match self.counted_col(t) {
                Some(c) => self.codes_kept(t, c, e, s, program.as_ref(), false),
                None => Ok(None),
            },
            [] => Ok(None),
            // (by its values when they tell, whatever the way by blocks: no row is looked for)
            [c] => match self.codes_kept(t, *c, e, s, None, !blocks)? {
                Some(f) => Ok(Some(f)),
                None => self.codes_kept(t, *c, e, s, program.as_ref(), false),
            },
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

    /// Whether the numbers of `c` are so many beside its `n` rows that a condition reads them where the rows are.
    fn many_for_rows(&mut self, c: ColId, n: usize) -> Result<bool, Fail> {
        let d = self.col(c)?;
        Ok(n > ONE_A_ROW && !d.values.texts() && d.values.len().saturating_mul(ROWS_A_VALUE) > n)
    }

    /// The columns of `t` the condition `e` reads, in `out`, through its variables (`locals`: those of
    /// the row) and what names of ours hold; whether it reads the filter context too. `None`: it
    /// reads something else.
    pub(super) fn cond_deps(
        &mut self,
        e: &Expr,
        t: TabId,
        s: &Scope,
        locals: &mut Vec<String>,
        out: &mut Vec<ColId>,
        depth: usize,
    ) -> Result<Option<bool>, Fail> {
        if depth > 64 {
            return Ok(None);
        }
        let d = depth.saturating_add(1);
        if let Expr::Name { name, .. } = e {
            if ours(name) {
                let Some(Some(k)) = self.facts.by_key.get(name) else {
                    return Ok(None);
                };
                for c in &k.cols {
                    if !out.contains(c) {
                        out.push(*c);
                    }
                }
                return Ok((k.table == t).then_some(false));
            }
            if locals.contains(&name.to_lowercase()) {
                return Ok(Some(false));
            }
        }
        if self.reads_no_row(e, s.env, &Bound::default(), 0) {
            let constant = self.row_deps(s.fc, e, t, s.env, &mut Vec::new(), 0)?;
            return Ok(Some(!constant));
        }
        let parts: Vec<&Expr> = match e {
            Expr::Var { bindings, body, .. } => {
                let mut env = s.env.clone();
                let outer = locals.len();
                let mut contextual = false;
                for b in bindings {
                    let inner = Scope { env: &env, ..*s };
                    match self.cond_deps(&b.value, t, &inner, locals, out, d)? {
                        Some(c) => contextual |= c,
                        None => return Ok(None),
                    }
                    let name = b.name.to_lowercase();
                    env.push((name.clone(), Bind::T(Tab::rows_of(t, Vec::new()))));
                    locals.push(name);
                }
                let inner = Scope { env: &env, ..*s };
                let body = self.cond_deps(body, t, &inner, locals, out, d)?;
                locals.truncate(outer);
                return Ok(body.map(|c| c || contextual));
            }
            Expr::Unary { operand, .. } => vec![operand],
            Expr::Binary { op, lhs, rhs, .. } if !op.eq_ignore_ascii_case("IN") => vec![lhs, rhs],
            Expr::Chain { operands, .. } => operands.iter().collect(),
            Expr::Call { name, args, .. }
                if ours(name) || pure_function(&name.to_ascii_uppercase(), args.len()) =>
            {
                let up = name.to_ascii_uppercase();
                let given = args.iter().enumerate().filter(|(i, _)| !word_argument(&up, *i));
                given.filter_map(|(_, a)| a.as_ref()).collect()
            }
            e => return Ok(self.row_deps(s.fc, e, t, s.env, out, 0)?.then_some(false)),
        };
        let mut contextual = false;
        for x in parts {
            match self.cond_deps(x, t, s, locals, out, d)? {
                Some(c) => contextual |= c,
                None => return Ok(None),
            }
        }
        Ok(Some(contextual))
    }

    /// The rows of `t` visible in `fc`.
    pub(super) fn rows_shown(&mut self, t: TabId, fc: &FCtx) -> Result<usize, Fail> {
        let Some(c) = self.counted_col(t) else {
            return Ok(0);
        };
        Ok(match self.aggregate_storage(Agg::CountRows, c, fc)? {
            Some(V::Num(n)) => n as usize,
            _ => 0,
        })
    }

    /// The filter of the rows of a table whose code of `c` is `kept`.
    fn codes_allowed(&mut self, c: ColId, mut kept: Vec<bool>) -> Result<Filter, Fail> {
        // (a blank no row holds is that of the blank row, which is not a row of the table)
        if let Some(blank) = kept.first_mut()
            && *blank
            && !self.col(c)?.codes.holds_blank()
        {
            *blank = false;
        }
        self.filter_allowing(c, kept)
    }

    /// The values of `c`, the one column of `t` the condition `e` reads, for which it holds
    /// (`by_value`: read off the values alone, or not told; else in a row of each, by blocks with
    /// `program`).
    fn codes_kept(
        &mut self,
        t: TabId,
        c: ColId,
        e: &Expr,
        s: &Scope,
        program: Option<&Program>,
        by_value: bool,
    ) -> Result<Option<Filter>, Fail> {
        if by_value {
            let Some(kept) = self.codes_holding(t, c, e, s)? else {
                return Ok(None);
            };
            return self.codes_allowed(c, kept).map(Some);
        }
        let d = self.col(c)?;
        let Some(first) = d.rows_of_codes() else {
            return Ok(None);
        };
        // a row of each value
        let rows: Vec<u32> = first.iter().copied().filter(|r| *r != NONE).collect();
        let kept = match program {
            Some(p) => match self.rows_true(p, &rows)? {
                Some(kept) => kept,
                None => return Ok(None),
            },
            None if let Some(made) = self.part_by_plan(t, &rows, e, s) => {
                let mut kept = Vec::with_capacity(rows.len());
                for (r, v) in rows.iter().zip(made?) {
                    if truth(&v.map_err(|e| Fail::clone(&e))?)? {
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

    /// Those of `rows` where the condition `p` holds; `None`: it fails in one.
    fn rows_true(&mut self, p: &Program, rows: &[u32]) -> Result<Option<Vec<u32>>, Fail> {
        self.tick(rows.len())?;
        let Some(vals) = p.values(rows) else {
            return Ok(None);
        };
        let mut kept = Vec::new();
        for (r, v) in rows.iter().zip(&vals) {
            if truth(v)? {
                kept.push(*r);
            }
        }
        Ok(Some(kept))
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
        let around = self.around_text(&[e], s.fc)?;
        (t, cond_text(e, s.env), around, rel_key(s.fc)).hash(&mut h);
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
    /// `t` holds (`blocks`: only the evaluation by blocks reads it).
    fn combos_kept(
        &mut self,
        t: TabId,
        cols: &[ColId],
        e: &Expr,
        s: &Scope,
        blocks: bool,
    ) -> Result<Option<Filter>, Fail> {
        let datas = cols.iter().map(|c| self.col(*c)).collect::<Result<Vec<_>, _>>()?;
        let n = self.rows(t)?;
        let key = (t, cols.to_vec());
        let combos = match self.facts.combos.get(&key) {
            Some(c) => Arc::clone(c),
            None => {
                self.tick_scan(n)?;
                let Some(first) = first_rows_of_combos(n, &datas) else {
                    return internal();
                };
                let c = Arc::new(first);
                self.facts.combos.insert(key, Arc::clone(&c));
                c
            }
        };
        let rows: Vec<u32> = combos.iter().map(|(r, _)| *r).collect();
        let rows = if blocks {
            let Some(p) = self.block_program(e, t, s)? else {
                return Ok(None);
            };
            match self.rows_true(&p, &rows)? {
                Some(kept) => Arc::new(kept),
                None => return Ok(None),
            }
        } else {
            match self.filter_tab(&Tab::rows_of(t, rows), e, s)? {
                Tab::Rows { rows, .. } => rows,
                Tab::Tuples { .. } => return Ok(None),
            }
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
    #[track_caller]
    pub(super) fn table_bind(&mut self, e: &Expr, s: &Scope) -> Result<Bind, Fail> {
        let door = self.enter();
        let r = self.table_bind_inside(e, s);
        self.leave(door);
        r
    }

    fn table_bind_inside(&mut self, e: &Expr, s: &Scope) -> Result<Bind, Fail> {
        if matches!(e, Expr::Call { .. })
            && let Some(filters) = self.fact_filters(e, s)?
        {
            return Ok(Bind::L(Rc::new(Lazy {
                expr: e.clone(),
                env: Env::new(),
                cell: Default::default(),
                fact: Some(FactVar { filters }),
                rels: s.fc.rels.clone(),
            })));
        }
        if self.store.is_some() && super::topn::lists(e) && self.at_top(s) {
            return Ok(Bind::L(Rc::new(Lazy {
                expr: e.clone(),
                env: s.env.clone(),
                cell: Default::default(),
                fact: None,
                rels: Vec::new(),
            })));
        }
        let made = self.table(e, s)?;
        // (rows filter by the relationships in use here, wherever they are a filter)
        if !s.fc.rels.is_empty() && matches!(made, Tab::Rows { .. }) {
            return Ok(Bind::L(Rc::new(Lazy {
                expr: e.clone(),
                env: Env::new(),
                cell: std::cell::OnceCell::from(made),
                fact: None,
                rels: s.fc.rels.clone(),
            })));
        }
        Ok(Bind::T(made))
    }

    /// Whether `s` is the top level of a query, where its own variables are evaluated: no filter, no row.
    fn at_top(&self, s: &Scope) -> bool {
        let fc = s.fc;
        let alone =
            fc.filters.is_empty() && fc.rels.is_empty() && fc.applied.is_empty() && fc.untold.is_empty();
        alone && s.rc.is_empty() && s.mdepth == 0 && self.no_dynamic()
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
    /// row none of them keeps. `None`: `fc` has no such filter made in its relationship state, or they are
    /// not one conjunction ([`Engine::one_conjunction`]).
    pub(super) fn unfold(&mut self, fc: &FCtx, t: TabId) -> Result<Option<FCtx>, Fail> {
        let facts: Vec<&Arc<FactRows>> = fc
            .filters
            .iter()
            .filter(|f| f.table == t)
            .filter_map(|f| match &f.kind {
                FKind::Fact(k, 0) if k.rels == fc.rels => Some(k),
                _ => None,
            })
            .collect();
        if facts.is_empty() || !self.one_conjunction(fc, t, &facts)? {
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
            applied: fc.applied.clone(),
            memo: Default::default(),
            untold: Vec::new(),
            back: None,
            visual: false,
        }))
    }

    /// Whether the rows of `t` that pass the filters `fc` holds and those each of `facts` is made of pass them
    /// all as one filter context. A row leads to one row of each table of its expanded table, where two filters
    /// may be read together; it may lead to several of another (many to many, or a relationship filtered both
    /// ways), each filter met by one of them: a sale of two teams, one of size 1 and one of size 2, is seen
    /// under the size 1 and, of those rows, under the size 2, but no team has both. There the filters are
    /// one context when one of the sets holds all the others.
    fn one_conjunction(&mut self, fc: &FCtx, t: TabId, facts: &[&Arc<FactRows>]) -> Result<bool, Fail> {
        let Some(first) = facts.first() else {
            return Ok(true);
        };
        let mut sets = Vec::with_capacity(facts.len().saturating_add(1));
        sets.push(self.met_apart(&fc.filters, &first.shape.path)?);
        for k in facts {
            sets.push(self.met_apart(&k.filters, &first.shape.path)?);
        }
        if sets.iter().all(Vec::is_empty) {
            return Ok(true);
        }
        let reach = self.reach(fc, t)?;
        let mut told: Vec<Vec<u64>> = Vec::with_capacity(sets.len());
        for set in sets {
            let mut own = Vec::with_capacity(set.len());
            // (one that does not reach the table changes nothing)
            for f in set.iter().filter(|f| reach.get(f.table).copied().unwrap_or(true)) {
                own.push(self.filter_fp(f)?);
            }
            told.push(own);
        }
        let largest = told.iter().max_by_key(|s| s.len()).cloned().unwrap_or_default();
        Ok(told.iter().flatten().all(|fp| largest.contains(fp)))
    }

    /// Those of `filters` on a table that is not on `path`, the expanded table of a fact.
    fn met_apart<'f>(&self, filters: &'f [Filter], path: &Path) -> Result<Vec<&'f Filter>, Fail> {
        let on = |t: TabId| path.iter().any(|(d, _)| *d == t);
        let mut out = Vec::new();
        for f in filters {
            let mut one = on(f.table);
            if let FKind::Together(_) = &f.kind {
                for c in f.cols.iter() {
                    one &= on(self.col_table(*c)?);
                }
            }
            if !one {
                out.push(f);
            }
        }
        Ok(out)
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
        Ok(Arc::clone(slot.once(|| m)))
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
        Ok(*k.fp.once(|| h.finish()))
    }
}

impl FactRows {
    /// The fact table, and the filters its rows pass.
    pub(super) fn parts(&self) -> (TabId, &[Filter]) {
        (self.shape.path.first().map_or(0, |(t, _)| *t), &self.filters)
    }
}

/// A table variable held as the filters its rows are made of: on the tables they reach by the relationships in use where it is
/// defined, wherever it is a filter.
#[derive(Debug)]
pub(super) struct FactVar {
    filters: Vec<Filter>,
}

impl Lazy {
    /// The table whose rows the variable holds, when it holds what selects them.
    pub(super) fn fact_table(&self) -> Option<TabId> {
        let filters = self.fact.iter().flat_map(|f| &f.filters);
        let mut own = filters.filter(|f| matches!(f.kind, FKind::Fact(_, 0)));
        own.next().map(|f| f.table)
    }

    /// The filters of the variable, a fact table's rows, as a filter argument; `None`: from its rows.
    pub(super) fn fact_filters(&self) -> Option<Vec<Filter>> {
        self.fact.as_ref().map(|f| f.filters.clone())
    }
}

/// Both lists of filters in one.
fn joined(a: &[Filter], b: &[Filter]) -> Vec<Filter> {
    a.iter().chain(b).cloned().collect()
}

/// The conditions `conds`, two or more, as one: each read in the rows those before it keep
/// (`NOT ISBLANK(T[c]) && VALUE(LEFT(T[c], 1)) > 4`: the second fails for a blank).
fn together(conds: &[&Expr]) -> Option<Expr> {
    let (first, rest) = conds.split_first().filter(|(_, rest)| !rest.is_empty())?;
    Some(rest.iter().fold((*first).clone(), |a, b| Expr::Binary {
        op: "&&".to_string(),
        span: a.span(),
        lhs: Box::new(a),
        rhs: Box::new((*b).clone()),
    }))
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
pub(super) fn first_rows_of_combos(n: usize, datas: &[Arc<ColData>]) -> Option<Vec<(u32, Vec<u32>)>> {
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
pub(super) fn conjuncts<'e>(e: &'e Expr, out: &mut Vec<&'e Expr>) {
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
                Bind::D(v) => ("D", v),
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
        Expr::Number { .. }
        | Expr::Str { .. }
        | Expr::Date { .. }
        | Expr::Bool { .. }
        | Expr::Column { .. } => {}
    }
}

/// Whether two filters are one (their rows or values held in the same place).
fn same_filter(a: &Filter, b: &Filter) -> bool {
    a.table == b.table
        && a.cols == b.cols
        && match (&a.kind, &b.kind) {
            (FKind::Code(x), FKind::Code(y)) | (FKind::Row(x), FKind::Row(y)) => x == y,
            (FKind::Codes(x), FKind::Codes(y)) | (FKind::Rows(x), FKind::Rows(y)) => Arc::ptr_eq(x, y),
            (FKind::Limits(x), FKind::Limits(y)) => x.told() == y.told(),
            (FKind::Fact(x, i), FKind::Fact(y, j)) => i == j && Arc::ptr_eq(x, y),
            (FKind::Link(x), FKind::Link(y)) => Arc::ptr_eq(x, y),
            (FKind::Cond(x), FKind::Cond(y)) => x.fp == y.fp,
            (FKind::Together(x), FKind::Together(y)) => x.fp == y.fp,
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

#[cfg(test)]
thread_local! {
    /// Conditions on one column of many numbers judged where the rows are.
    pub(super) static IN_ROWS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}
