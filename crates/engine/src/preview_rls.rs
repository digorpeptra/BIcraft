//! Row-level security for View as (Desktop's Modeling › View as; `view.interact {action:
//! "view_as"}`, `docs/view-snapshot.md` "View as").
//!
//! Under View as every evaluation (visuals, slicers, cards, `dax.evaluate`, `table.rows`,
//! `visual.records`, a slicer's values, the Filters pane's lists) reads the data through the
//! roles' row filters. The rows a table keeps are computed once per (session revision, data,
//! View as state) on the data as stored ([`general::rls::secured_rows`]): each role's DAX filter
//! is evaluated in the row context of each row of its table, the rows kept filter the tables
//! their active relationships reach (always from the one side into the many side, also back
//! when the relationship's `securityFilteringBehavior` is `bothDirections`), and the rows the
//! selected roles keep are united (a role that restricts nothing keeps everything).
//!
//! The evaluations then run on a state of their own (the **secured state**, [`SecuredSlot`]),
//! whose columns hold only those rows: `ALL`, `REMOVEFILTERS` or a relationship's blank row never
//! see the others, as row-level security is applied by the engine before any query. Its caches
//! (results, relationship maps, the storage engine's, `table.rows` orders) are its own and never
//! merge into the main state; report-derived aggregations are off there. A role filter that
//! cannot be evaluated fails every read under View as (never the data unfiltered).
//!
//! The same state serves a server's model roles (`docs/auth.md`, "Model roles"): the roles and
//! user a call runs under, and the text `CUSTOMDATA()` returns for it
//! ([`Session::security_now`]: the served roles, narrowed by View as) key it, so callers with other
//! roles, another user or another text never read each other's rows.
//!
//! A session keeps one secured state per set of roles and user ([`SecuredStates`]), so readers
//! with different roles evaluate side by side instead of rebuilding each other's state: at most
//! [`MAX_SECURED`] of them, together at most a [`SECURED_SHARE`]th of the memory budget (when
//! there is one), the least recently used going first. A state built on other data (a refresh,
//! an edit, an undo) is dropped when the next secured evaluation ends.

use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, TryLockError};

use super::fork::{Inherited, StateRef};
use super::store::{Codes, ColData, Derived, Miss};
use super::{Ctx, PreviewCache, PreviewLimits, State, general, memory};
use crate::Session;
use crate::interact::ViewAs;

/// Largest table (in rows) View as reads to apply a role's filters.
const RLS_TABLE_ROWS: usize = 2_000_000;

/// The rows each secured table keeps under one View as state.
#[derive(Debug, Default)]
pub(super) struct Security {
    /// Lower-cased table name → rows kept (ascending); tables not listed keep every row.
    keep: HashMap<String, Arc<Vec<u32>>>,
    /// A role filter could not be evaluated: every read under View as fails with this.
    error: Option<String>,
    /// Lower-cased table name → whether it shows its virtual blank row under the roles.
    blank_rows: HashMap<String, bool>,
    /// Lower-cased tables whose blank row is hidden but still takes the facts whose key matches
    /// none of their rows (several roles, `preview_eval_rls.rs`).
    hidden_blank: HashSet<String>,
    /// Object-level security: the lower-cased tables, and (table, column), hidden from every
    /// selected role (`metadataPermission: none`).
    hidden_tables: HashSet<String>,
    hidden_columns: HashSet<(String, String)>,
    /// Built for a server's model roles: an object-level security error names no object, so
    /// that a measure's error does not tell the reader what it reads (`docs/auth.md`).
    served: bool,
}

impl Security {
    /// The rows table `table` keeps (`None`: every row); the error of a failed computation.
    pub(super) fn rows_of(&self, table: &str) -> Result<Option<Arc<Vec<u32>>>, Miss> {
        if let Some(e) = &self.error {
            return Err(Miss::Error(e.clone()));
        }
        if self.hidden_tables.contains(&table.to_lowercase()) {
            return Err(self.hidden(format!("table '{table}'")));
        }
        Ok(self.keep.get(&table.to_lowercase()).cloned())
    }

    /// Whether `table` (lower-cased) shows its virtual blank row under the roles (`None`: not
    /// computed, as the data has it).
    pub(super) fn blank_row_of(&self, table: &str) -> Option<bool> {
        self.blank_rows.get(table).copied()
    }

    /// Whether `table` (lower-cased) has a hidden blank row under the roles: listed by no table
    /// expression, yet the facts whose key matches none of its rows group under it.
    pub(super) fn hidden_blank_of(&self, table: &str) -> bool {
        self.hidden_blank.contains(table)
    }

    /// Err when object-level security hides column `column` of `table` (or the table) from the
    /// roles: a visual or a measure that reads it fails, as for a column that does not exist.
    pub(super) fn check_column(&self, table: &str, column: &str) -> Result<(), Miss> {
        let t = table.to_lowercase();
        if self.hidden_tables.contains(&t) {
            return Err(self.hidden(format!("table '{table}'")));
        }
        if self.hidden_columns.contains(&(t, column.to_lowercase())) {
            return Err(self.hidden(format!("column '{table}'[{column}]")));
        }
        Ok(())
    }

    /// The error of reading the hidden `object`, which it names unless built for a server's
    /// model roles.
    fn hidden(&self, object: String) -> Miss {
        let object = if self.served {
            "a table or column this needs".to_string()
        } else {
            object
        };
        Miss::Error(format!("View as: cannot find {object} (object-level security)"))
    }
}

/// The hidden tables, and the hidden columns as (table, column).
pub(crate) type Hidden = (HashSet<String>, HashSet<(String, String)>);

/// What object-level security hides from the members of `roles`: an object is hidden when every
/// role hides it (a role that does not secure it grants read). `Err` when row-level and
/// object-level security come from different roles, which the engine refuses at query time
/// (Microsoft Learn, "Object-level security", Restrictions).
pub(crate) fn object_security(roles: &[&bicraft_model::Role]) -> Result<Hidden, String> {
    let none = |v: Option<&serde_json::Value>| v.and_then(serde_json::Value::as_str) == Some("none");
    let mut per_role = Vec::with_capacity(roles.len());
    for r in roles {
        let mut tables = HashSet::new();
        let mut columns = HashSet::new();
        for tp in &r.table_permissions {
            let t = tp.table.to_lowercase();
            if none(tp.extra.get("metadataPermission")) {
                tables.insert(t.clone());
            }
            for cp in tp
                .extra
                .get("columnPermissions")
                .and_then(serde_json::Value::as_array)
                .into_iter()
                .flatten()
            {
                if none(cp.get("metadataPermission"))
                    && let Some(c) = cp.get("name").and_then(serde_json::Value::as_str)
                {
                    columns.insert((t.clone(), c.to_lowercase()));
                }
            }
        }
        let rls = r.table_permissions.iter().any(|tp| {
            tp.filter_expression
                .as_deref()
                .is_some_and(|f| !f.trim().is_empty())
        });
        per_role.push((r.name.as_str(), rls, tables, columns));
    }
    let ols_role = per_role
        .iter()
        .find(|x| !x.2.is_empty() || !x.3.is_empty())
        .map(|x| x.0);
    if let Some(o) = ols_role
        && let Some(r) = per_role.iter().find(|x| x.1 && x.0 != o)
    {
        return Err(format!(
            "View as: roles `{}` (row-level security) and `{o}` (object-level security) cannot be \
             combined: row-level and object-level security from different roles are refused",
            r.0
        ));
    }
    let mut it = per_role.into_iter();
    let Some((_, _, mut tables, mut columns)) = it.next() else {
        return Ok((HashSet::new(), HashSet::new()));
    };
    for (_, _, t, c) in it {
        tables.retain(|x| t.contains(x));
        columns.retain(|x| c.contains(x));
    }
    Ok((tables, columns))
}

/// Most secured states a session keeps at once.
const MAX_SECURED: usize = 8;

/// The secured states together keep at most this share of the session's memory budget: the
/// least recently used beyond it are dropped (the one in use always stays).
const SECURED_SHARE: usize = 4;

/// What a secured state is built for besides the data: the roles and user (or why they fail),
/// and whether a server's model roles gave them. Compared whole, never through a hash.
type Ident = (Result<ViewAs, String>, bool);

/// The data a secured state was built on: (revision, data fingerprint, data generation).
type DataKey = (u64, u64, u64);

/// A secured state and what it was built for.
#[derive(Default)]
pub(super) struct SecuredSlot {
    key: Option<(DataKey, Ident)>,
    pub(super) state: State,
}

/// The session's secured states, one per [`Ident`] (`preview.rs`, `PreviewCache::secured`).
#[derive(Default)]
pub(super) struct SecuredStates {
    slots: [Mutex<SecuredSlot>; MAX_SECURED],
    /// Which slot holds which ident. Locked briefly, never while waiting for a slot: a slot is
    /// only tried (`try_lock`) under it, and an evaluation ending takes it with its slot held.
    index: Mutex<Index>,
    /// Secured states built, and dropped to make room (`dax.memory`'s `secured`).
    builds: AtomicU64,
    evictions: AtomicU64,
}

#[derive(Default)]
struct Index {
    tick: u64,
    entries: [Option<Entry>; MAX_SECURED],
    /// (states kept, their bytes) as last added to the process-wide gauges (`obs.rs`) and to
    /// [`Index::gauge`].
    reported: (usize, usize),
    /// The gauge of the session's group (a server's workspace), kept up to date beside the
    /// process-wide one.
    gauge: Option<Arc<crate::obs::SecuredGauge>>,
}

impl Index {
    /// (states kept, the bytes they hold alone).
    fn kept(&self) -> (usize, usize) {
        let kept = self.entries.iter().flatten().filter(|e| e.data.is_some());
        kept.fold((0usize, 0usize), |(n, b), e| {
            (n.saturating_add(1), b.saturating_add(e.bytes))
        })
    }

    /// Brings the process-wide gauges (`/metrics`) and the group's to what this index keeps now.
    fn publish(&mut self) {
        let now = self.kept();
        self.report(now);
    }

    /// Moves the gauges from what was last reported to `now`.
    fn report(&mut self, now: (usize, usize)) {
        crate::obs::secured_changed(self.reported, now);
        if let Some(g) = &self.gauge {
            g.changed(self.reported, now);
        }
        self.reported = now;
    }
}

struct Entry {
    ident: Ident,
    /// [`Index::tick`] when it was last used.
    used: u64,
    /// What its state holds alone, counted when its last evaluation ended.
    bytes: usize,
    /// The data its state was built on (`None`: not built yet).
    data: Option<DataKey>,
}

impl SecuredStates {
    fn index(&self) -> std::sync::MutexGuard<'_, Index> {
        self.index
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    /// The slot that holds (or will hold) the state of `ident`: its own, else a free one, else
    /// the least recently used one not in use (its state dropped), else the least recently used.
    fn place(&self, ident: &Ident) -> (usize, &Mutex<SecuredSlot>) {
        let mut ix = self.index();
        ix.tick = ix.tick.wrapping_add(1);
        let tick = ix.tick;
        let found = ix
            .entries
            .iter()
            .position(|e| e.as_ref().is_some_and(|e| &e.ident == ident));
        let i = match found {
            Some(i) => i,
            None => {
                let free = ix.entries.iter().position(Option::is_none);
                let i = free.unwrap_or_else(|| {
                    let order = lru_order(&ix, None);
                    let idle = order.iter().copied().find(|&j| self.try_clear(j));
                    if idle.is_some() {
                        self.evictions.fetch_add(1, Ordering::Relaxed);
                        crate::obs::secured_evicted();
                    }
                    idle.or_else(|| order.first().copied()).unwrap_or(0)
                });
                if let Some(e) = ix.entries.get_mut(i) {
                    *e = Some(Entry {
                        ident: ident.clone(),
                        used: tick,
                        bytes: 0,
                        data: None,
                    });
                }
                i
            }
        };
        if let Some(Some(e)) = ix.entries.get_mut(i) {
            e.used = tick;
        }
        ix.publish();
        let [first, ..] = &self.slots;
        self.slots.get(i).map_or((0, first), |m| (i, m))
    }

    /// Drops the state of slot `j` when no evaluation uses it; `false` when one does.
    fn try_clear(&self, j: usize) -> bool {
        let Some(m) = self.slots.get(j) else {
            return false;
        };
        match m.try_lock() {
            Ok(mut g) => {
                *g = SecuredSlot::default();
                true
            }
            Err(TryLockError::Poisoned(p)) => {
                *p.into_inner() = SecuredSlot::default();
                m.clear_poison();
                true
            }
            Err(TryLockError::WouldBlock) => false,
        }
    }

    /// An evaluation on slot `i` ended: its size is counted, states built on other data are
    /// dropped, then the least recently used ones while all of them pass their share of the
    /// budget.
    pub(super) fn settle(&self, i: usize, slot: &SecuredSlot) {
        let Some((data, ident)) = &slot.key else {
            return;
        };
        let bytes = held_bytes(&slot.state);
        let cap = slot.state.memory.budget().map(|b| (b / SECURED_SHARE).max(1));
        let mut ix = self.index();
        match ix.entries.get_mut(i) {
            Some(Some(e)) if &e.ident == ident => {
                e.bytes = bytes;
                e.data = Some(*data);
            }
            // the slot was given to other roles meanwhile: they build their own state
            _ => return,
        }
        for j in 0..MAX_SECURED {
            let stale = j != i
                && ix
                    .entries
                    .get(j)
                    .and_then(Option::as_ref)
                    .and_then(|e| e.data)
                    .is_some_and(|d| d != *data);
            if stale
                && self.try_clear(j)
                && let Some(e) = ix.entries.get_mut(j)
            {
                *e = None;
            }
        }
        let Some(cap) = cap else {
            ix.publish();
            return;
        };
        for j in lru_order(&ix, Some(i)) {
            let total = ix
                .entries
                .iter()
                .flatten()
                .fold(0usize, |t, e| t.saturating_add(e.bytes));
            if total <= cap {
                break;
            }
            if self.try_clear(j)
                && let Some(e) = ix.entries.get_mut(j)
            {
                *e = None;
                self.evictions.fetch_add(1, Ordering::Relaxed);
                crate::obs::secured_evicted();
            }
        }
        ix.publish();
    }

    /// Drops every secured state (View as stopped).
    fn clear(&self) {
        // the index first, released before waiting for the slots (an evaluation ending holds its
        // slot and then takes the index)
        {
            let mut ix = self.index();
            ix.report((0, 0));
            let gauge = ix.gauge.take();
            *ix = Index {
                gauge,
                ..Index::default()
            };
        }
        for m in &self.slots {
            let mut g = m.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
            *g = SecuredSlot::default();
            drop(g);
            m.clear_poison();
        }
    }

    /// Counts the states in `gauge` too from now on (in place of the gauge given before, which
    /// they leave).
    fn set_gauge(&self, gauge: Option<Arc<crate::obs::SecuredGauge>>) {
        let mut ix = self.index();
        if let Some(g) = &ix.gauge {
            g.changed(ix.reported, (0, 0));
        }
        if let Some(g) = &gauge {
            g.changed((0, 0), ix.reported);
        }
        ix.gauge = gauge;
    }

    /// (states kept, the bytes they hold alone, states built, states dropped to make room).
    pub(super) fn stats(&self) -> (usize, usize, u64, u64) {
        let (n, bytes) = self.index().kept();
        (
            n,
            bytes,
            self.builds.load(Ordering::Relaxed),
            self.evictions.load(Ordering::Relaxed),
        )
    }
}

impl Drop for SecuredStates {
    /// The session's states leave the process-wide gauges and its group's with it.
    fn drop(&mut self) {
        let ix = self
            .index
            .get_mut()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        ix.report((0, 0));
    }
}

/// The slots in use, least recently used first, `except` left out.
fn lru_order(ix: &Index, except: Option<usize>) -> Vec<usize> {
    let mut order: Vec<(u64, usize)> = ix
        .entries
        .iter()
        .enumerate()
        .filter(|(j, _)| Some(*j) != except)
        .filter_map(|(j, e)| e.as_ref().map(|e| (e.used, j)))
        .collect();
    order.sort_unstable();
    order.into_iter().map(|(_, j)| j).collect()
}

/// What a secured state holds alone: its filtered copies of the secured columns, the columns no
/// other state shares, and its storage engine's caches.
fn held_bytes(st: &State) -> usize {
    let copies = st
        .secured_columns
        .values()
        .filter_map(|c| c.as_ref().ok())
        .fold(0usize, |t, c| t.saturating_add(memory::base_bytes(c)));
    let own = st
        .columns
        .values()
        .filter_map(|c| c.as_ref().ok())
        .filter(|c| Arc::strong_count(c) == 1)
        .fold(0usize, |t, c| t.saturating_add(memory::base_bytes(c)));
    copies.saturating_add(own).saturating_add(
        st.storage
            .as_ref()
            .map_or(0, general::storage::Store::approx_bytes),
    )
}

/// The rows `keep` of column `c` (its distinct values renumbered: only those the rows use).
pub(super) fn keep_rows(c: &ColData, keep: &[u32]) -> Result<ColData, Miss> {
    let n = c.codes.len();
    let mut remap: HashMap<u32, u32> = HashMap::new();
    let mut values = vec![bicraft_vertipaq::CellValue::Null];
    let mut codes = Vec::with_capacity(keep.len());
    for &row in keep {
        let i = usize::try_from(row).map_err(|_| Miss::Error("row out of range".into()))?;
        if i >= n {
            return Err(Miss::Error(
                "View as: the rows of a secured table changed under it".into(),
            ));
        }
        let code = c.codes.get(i).unwrap_or(0);
        if code == 0 {
            codes.push(0);
            continue;
        }
        let next = u32::try_from(values.len()).map_err(|_| Miss::Error("too many distinct values".into()))?;
        let new = *remap.entry(code).or_insert(next);
        if new == next {
            let v = usize::try_from(code)
                .ok()
                .and_then(|k| c.values.get(k))
                .cloned()
                .unwrap_or(bicraft_vertipaq::CellValue::Null);
            values.push(v);
        }
        codes.push(new);
    }
    Ok(ColData {
        codes: Codes::Plain(codes),
        values,
        derived: Derived::default(),
    })
}

impl PreviewCache {
    /// The state an evaluation of `s` runs on: under View as or a server's model roles
    /// ([`Session::security_now`]) the secured state, else [`PreviewCache::acquire_raw`].
    pub(in crate::preview) fn acquire<'a>(&'a self, s: &'a Session) -> StateRef<'a> {
        match s.security_now() {
            None => self.acquire_raw(s),
            Some(v) => self.secured(s, &v),
        }
    }

    /// Drops the secured states (View as stopped; the next View as builds its state again).
    pub(crate) fn drop_secured(&self) {
        self.secured.clear();
    }

    /// The secured state for `v` (`Err`: every read fails with it), built again when the
    /// revision or the data changed: callers with different roles or users each have their own.
    fn secured<'a>(&'a self, s: &'a Session, v: &Result<ViewAs, String>) -> StateRef<'a> {
        let served = crate::call_scope::served_now().is_some();
        let ident: Ident = (v.clone(), served);
        let (i, m) = self.secured.place(&ident);
        // the secured state first, then the main one (never the other way round)
        let mut slot = match m.lock() {
            Ok(g) => g,
            // a panic while evaluating under View as: built again
            Err(p) => {
                let mut g = p.into_inner();
                *g = SecuredSlot::default();
                m.clear_poison();
                g
            }
        };
        let mut main = self.acquire_raw(s);
        let data = (s.revision, main.source_fp.unwrap_or(0), main.generation);
        if slot.key.as_ref().is_none_or(|(d, id)| *d != data || *id != ident) {
            let security = Security {
                served,
                ..compute(s, &mut main, v)
            };
            let mut mem = memory::Memory::background(main.memory.setting, main.memory.pool());
            mem.background = false;
            mem.query_setting = main.memory.query_setting;
            let state = State {
                revision: main.revision,
                source_fp: main.source_fp,
                generation: main.generation,
                store: main.store.clone(),
                own: main.own.clone(),
                literal: main.literal.clone(),
                literal_inputs: main.literal_inputs,
                model_hash: main.model_hash,
                registry: main.registry.clone(),
                measure_facts: main.measure_facts,
                inherited: Some(Inherited::of(&main.columns)),
                // the aggregations are built from every row: never under View as
                aggs_config: general::storage::aggs::AggConfig {
                    enabled: Some(false),
                    ..main.aggs_config
                },
                activity: Arc::clone(&main.activity),
                security: Some(Arc::new(security)),
                user: Some(user_of(v)),
                custom_data: v.as_ref().ok().and_then(|v| v.custom_data.clone()),
                memory: mem,
                ..State::default()
            };
            // the old secured state goes before the new one counts its memory
            slot.state = State::default();
            slot.state = state;
            slot.key = Some((data, ident));
            self.secured.builds.fetch_add(1, Ordering::Relaxed);
            crate::obs::secured_built();
        }
        drop(main);
        slot.state.sync(s);
        StateRef::Secured(&self.secured, i, slot)
    }

    /// The secured states: (kept, the bytes they hold alone, built, dropped to make room).
    pub(crate) fn secured_stats(&self) -> (usize, usize, u64, u64) {
        self.secured.stats()
    }
}

impl Session {
    /// Counts this session's secured states (model roles, View as) in `gauge` as well as in the
    /// process-wide totals (`engine_gauges`), in place of the gauge given before; `None` stops.
    /// `bicraft-cli serve` gives every session of a workspace the same gauge, for the
    /// `workspace` series of its metrics.
    pub fn set_secured_gauge(&self, gauge: Option<Arc<crate::obs::SecuredGauge>>) {
        self.preview.secured.set_gauge(gauge);
    }

    /// The gauge [`Session::set_secured_gauge`] gave, for a session taking this one's place.
    pub fn secured_gauge(&self) -> Option<Arc<crate::obs::SecuredGauge>> {
        self.preview.secured.index().gauge.clone()
    }
}

/// What `USERPRINCIPALNAME()` returns under `v` (empty text when it failed).
fn user_of(v: &Result<ViewAs, String>) -> String {
    v.as_ref().ok().and_then(|v| v.user.clone()).unwrap_or_default()
}

/// The rows the roles of `v` keep, computed on the data as stored (`main`); `Err` fails every
/// read with it.
fn compute(s: &Session, main: &mut State, v: &Result<ViewAs, String>) -> Security {
    let v = match v {
        Ok(v) => v,
        Err(e) => {
            return Security {
                error: Some(e.clone()),
                ..Security::default()
            };
        }
    };
    let Some(model) = s.model.as_ref() else {
        return Security {
            error: Some("View as: no model is open".into()),
            ..Security::default()
        };
    };
    let mut roles = Vec::with_capacity(v.roles.len());
    for name in &v.roles {
        match model.roles.iter().find(|r| r.name.eq_ignore_ascii_case(name)) {
            Some(r) => roles.push(r),
            None => {
                return Security {
                    error: Some(format!("View as: the model has no role `{name}` any more")),
                    ..Security::default()
                };
            }
        }
    }
    if let Some(e) = refused_model(model) {
        return Security {
            error: Some(e),
            ..Security::default()
        };
    }
    if !roles.is_empty()
        && roles.iter().all(|r| {
            r.model_permission
                .as_deref()
                .is_some_and(|p| p.eq_ignore_ascii_case("none"))
        })
    {
        return Security {
            error: Some(format!(
                "View as: role `{}` has no read permission on the model (its members cannot \
                 connect to it)",
                v.roles.join("`, `")
            )),
            ..Security::default()
        };
    }
    let limits = PreviewLimits {
        rows_per_visual: 0,
        top_rows: false,
        offset: 0,
        reduce: false,
        table_rows: RLS_TABLE_ROWS,
        fallback_rows: RLS_TABLE_ROWS,
        budget: general::rls::MAX_TOTAL,
        now: super::filters::clock(s),
        utc_offset: super::filters::utc_offset(s),
    };
    // the user and the text the filters see (`USERPRINCIPALNAME()`, `CUSTOMDATA()`), on the main
    // state for this computation
    let before = main.user.replace(v.user.clone().unwrap_or_default());
    let data_before = std::mem::replace(&mut main.custom_data, v.custom_data.clone());
    let out = {
        let mut ctx = Ctx {
            s,
            st: main,
            model,
            limits: &limits,
        };
        // the stored data opened here, so the secured state shares it
        let _ = ctx.store();
        let _ = ctx.own();
        general::rls::secured_rows(&mut ctx, &roles)
    };
    main.user = before;
    main.custom_data = data_before;
    let (hidden_tables, hidden_columns) = match object_security(&roles) {
        Ok(h) => h,
        Err(e) => {
            return Security {
                error: Some(e),
                ..Security::default()
            };
        }
    };
    // a calculated table computed from a hidden object keeps its rows as stored: hidden too
    let hidden_tables = crate::role_metadata::derived_tables(model, hidden_tables, &hidden_columns);
    match out {
        Ok((keep, blank_rows, hidden_blank)) => Security {
            keep: keep.into_iter().map(|(t, rows)| (t, Arc::new(rows))).collect(),
            blank_rows,
            hidden_blank,
            error: None,
            hidden_tables,
            hidden_columns,
            served: false,
        },
        Err(e) => Security {
            error: Some(format!("View as: {e}")),
            ..Security::default()
        },
    }
}

/// Why the engine refuses the model's security, if it does: a table some role filters cannot be
/// the one side (`toTable`) of a relationship that applies security filters in both directions
/// (Desktop 2.160 refuses such a model when it is loaded).
fn refused_model(model: &bicraft_model::SemanticModel) -> Option<String> {
    for r in &model.relationships {
        let both = r
            .extra
            .get("securityFilteringBehavior")
            .and_then(serde_json::Value::as_str)
            .is_some_and(|b| b.eq_ignore_ascii_case("bothDirections"));
        if !both {
            continue;
        }
        for role in &model.roles {
            let secured = role.table_permissions.iter().any(|tp| {
                tp.table.eq_ignore_ascii_case(&r.to_table)
                    && tp
                        .filter_expression
                        .as_deref()
                        .is_some_and(|f| !f.trim().is_empty())
            });
            if secured {
                return Some(format!(
                    "View as: role `{}` filters table `{}`, which is the one side of relationship \
                     `{}` applying security filters in both directions; the engine refuses this \
                     model (set the relationship's security filter to one direction)",
                    role.name, r.to_table, r.name
                ));
            }
        }
    }
    None
}
