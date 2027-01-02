//! Row-level security for View as (Desktop's Modeling › View as; `view.interact {action:
//! "view_as"}`, `docs/dev/viewer.md` "View as").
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
//! The same state serves a server's model roles (`docs/dev/auth.md`, "How roles reach the engine"): the roles and
//! user a call runs under, and the text `CUSTOMDATA()` returns for it
//! ([`Session::security_now`]: the served roles, narrowed by View as) key it, so callers with other
//! roles, another user or another text never read each other's rows.
//!
//! Callers share a state, and its answers, when it holds the same rows for them ([`Share`]): those
//! with the same roles, and, when a role's filter reads who the caller is, those for whom it keeps
//! exactly the same rows. An evaluation on a shared state that reads the caller's user name or text
//! gives its answer to that caller alone, who has a state of its own from then on, and the shared one
//! is dropped: what was computed for one caller is never given to another.
//!
//! A session keeps one secured state per set of rows ([`SecuredStates`]), so readers
//! with different roles evaluate side by side instead of rebuilding each other's state: at most
//! [`MAX_SECURED`] of them, together at most a [`SECURED_SHARE`]th of the memory budget (when
//! there is one), the least recently used going first. A state built on other data (a refresh,
//! an edit, an undo) is dropped when the next secured evaluation ends.

use bicraft_model::NameCase;
use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, TryLockError};

#[path = "preview_rls_groups.rs"]
pub(super) mod groups;

use super::fork::{Beside, Entered, Inherited, StateRef, harvest};
use super::general::rls::source;
use super::store::{Codes, ColData, Derived, LiteralTable, Miss, keyed_table, literal_key};
use super::{Ctx, PreviewCache, PreviewLimits, State, general, memory};
use bicraft_scan::RowSet;
use bicraft_vertipaq::CellValue;

use crate::Session;
use crate::interact::ViewAs;

/// Fewest rows kept for their column to stay compressed ([`keep_rows`]); fewer hold a code each.
#[cfg(not(test))]
const MIN_PACKED_ROWS: usize = 1 << 16;
#[cfg(test)]
const MIN_PACKED_ROWS: usize = 32;

/// The rows each secured table keeps under one View as state.
#[derive(Debug, Default)]
pub(super) struct Security {
    /// Lower-cased table name → rows kept; tables not listed keep every row.
    keep: HashMap<String, Arc<RowSet>>,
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
    /// The DirectQuery tables as their rows were found, by lower-cased name, when some were read with the
    /// roles' conditions: the places of `keep` are of these.
    reads: Reads,
    /// What their sources were asked, by lower-cased name.
    told: HashMap<String, general::rls::source::Told>,
    /// The rows of the tables stored here alone: those read from a source are asked for as the roles leave them.
    beside: bool,
    /// Built for a server's model roles: an object-level security error names no object, so
    /// that a measure's error does not tell the reader what it reads (`docs/dev/auth.md`,
    /// "Names they are not told").
    served: bool,
}

/// Tables read for the roles.
#[derive(Default)]
struct Reads(HashMap<String, Arc<LiteralTable>>);

impl std::fmt::Debug for Reads {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_set().entries(self.0.keys()).finish()
    }
}

impl PartialEq for Reads {
    /// The same reads: the same places of two others are other rows.
    fn eq(&self, other: &Self) -> bool {
        self.0.len() == other.0.len()
            && (self.0.iter()).all(|(k, t)| other.0.get(k).is_some_and(|o| Arc::ptr_eq(t, o)))
    }
}

impl PartialEq for Security {
    /// Whether two callers are kept the same rows, so that they may share their answers.
    fn eq(&self, o: &Self) -> bool {
        self.keep == o.keep
            && self.reads == o.reads
            && self.error == o.error
            && self.blank_rows == o.blank_rows
            && self.hidden_blank == o.hidden_blank
            && self.hidden_tables == o.hidden_tables
            && self.hidden_columns == o.hidden_columns
            && self.beside == o.beside
            && self.served == o.served
    }
}

impl Security {
    /// Only the rows `keep` of the tables stored here, beside sources asked for no other than those the roles keep.
    fn beside(keep: &HashMap<String, RowSet>, served: bool) -> Security {
        Security {
            keep: (keep.iter())
                .map(|(t, rows)| (t.clone(), Arc::new(rows.clone())))
                .collect(),
            beside: true,
            served,
            ..Security::default()
        }
    }

    pub(super) fn is_beside(&self) -> bool {
        self.beside
    }

    /// The rows of `self`, made by [`Security::beside`], of the tables that are not among `read` (lower-cased), which hold here those the roles keep and no other:
    /// their places in the rows stored are not theirs. `None`: nothing is left to keep.
    pub(super) fn but(&self, read: &HashSet<String>) -> Option<Security> {
        let keep = self.keep.iter().filter(|(t, _)| !read.contains(*t));
        let keep: HashMap<_, _> = keep.map(|(t, rows)| (t.clone(), Arc::clone(rows))).collect();
        (!keep.is_empty()).then(|| Security {
            keep,
            beside: true,
            served: self.served,
            ..Security::default()
        })
    }

    /// The table `table` (lower-cased) as its rows were read for the roles.
    pub(super) fn read_of(&self, table: &str) -> Option<Arc<LiteralTable>> {
        self.reads.0.get(table).cloned()
    }

    /// What the source of `table` (lower-cased) was asked for the roles.
    pub(super) fn told_of(&self, table: &str) -> Option<&general::rls::source::Told> {
        self.told.get(table)
    }

    /// Why the rows the roles keep are not known, when they could not be computed.
    pub(super) fn failed(&self) -> Option<&str> {
        self.error.as_deref()
    }

    /// Whether they could not for want of memory alone: whoever asks next, once there is more, has them.
    fn failed_for_now(&self) -> bool {
        self.error.as_deref().is_some_and(short_of_memory)
    }

    /// The rows of roles that cannot be applied, for `why`.
    pub(super) fn unknown(why: &str) -> Security {
        Security {
            error: Some(why.to_string()),
            ..Security::default()
        }
    }

    /// The rows table `table` keeps (`None`: every row); the error of a failed computation.
    pub(super) fn rows_of(&self, table: &str) -> Result<Option<Arc<RowSet>>, Miss> {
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

    /// Whether object-level security hides `table` (lower-cased).
    pub(super) fn hides_table(&self, table: &str) -> bool {
        self.hidden_tables.contains(table)
    }

    /// The columns object-level security hides, as lower-cased (table, column), in one order.
    pub(super) fn unseen_columns(&self) -> Vec<&(String, String)> {
        let mut out: Vec<_> = self.hidden_columns.iter().collect();
        out.sort_unstable();
        out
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

    /// Why a column of a filtered table could not be read, as its reader is told: under a server's
    /// model roles without the reason, which may size the rows it does not see (the memory they
    /// take).
    pub(super) fn unread(&self, why: Miss) -> Miss {
        match why {
            Miss::Error(_) if self.served => {
                Miss::Error("a column this needs cannot be read now under your roles".into())
            }
            why => why,
        }
    }

    /// The error of reading the hidden `object`, which it names unless built for a server's
    /// model roles.
    fn hidden(&self, object: String) -> Miss {
        let object = if self.served {
            "a table or column this needs".to_string()
        } else {
            object
        };
        Miss::Error(format!("View as: cannot find {object} {HIDDEN}"))
    }
}

/// The hidden tables, and the hidden columns as (table, column).
pub(crate) type Hidden = (HashSet<String>, HashSet<(String, String)>);

/// What object-level security hides from the members of `roles`: an object is hidden when every
/// role hides it (a role that does not secure it grants read); a role that hides a table hides its
/// columns, so a column another role hides is seen by neither. `Err` when row-level and
/// object-level security come from different roles, which the engine refuses at query time
/// (Microsoft Learn, "Object-level security", Restrictions), whatever the order of the roles.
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
    let secures =
        |x: &&(&str, bool, HashSet<String>, HashSet<(String, String)>)| !x.2.is_empty() || !x.3.is_empty();
    for o in per_role.iter().filter(secures) {
        if let Some(r) = per_role.iter().find(|x| x.1 && x.0 != o.0) {
            return Err(format!(
                "View as: roles `{}` (row-level security) and `{}` (object-level security) cannot be \
                 combined: row-level and object-level security from different roles are refused",
                r.0, o.0
            ));
        }
    }
    let tables = match per_role.split_first() {
        Some((first, rest)) => first
            .2
            .iter()
            .filter(|t| rest.iter().all(|r| r.2.contains(*t)))
            .cloned()
            .collect(),
        None => HashSet::new(),
    };
    let columns = per_role
        .iter()
        .flat_map(|r| &r.3)
        .filter(|c| per_role.iter().all(|r| r.3.contains(*c) || r.2.contains(&c.0)))
        .cloned()
        .collect();
    Ok((tables, columns))
}

/// Most secured states a session keeps at once.
const MAX_SECURED: usize = 32;

/// The secured states together keep at most this share of the session's memory budget: the
/// least recently used beyond it are dropped (the one in use always stays).
const SECURED_SHARE: usize = 4;

/// What a secured state is built for besides the data. Compared whole, never through a hash.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub(crate) struct Ident {
    /// The roles (or why they fail); with the user and the text, but for [`Share::Roles`].
    pub(super) who: Result<ViewAs, String>,
    /// A server's model roles gave them.
    pub(super) served: bool,
    pub(super) share: Share,
    pub(super) when: When,
}

impl Ident {
    /// The same callers at another time.
    fn at_another_time(&self, o: &Ident) -> bool {
        self.when != o.when && (&self.who, self.served, self.share) == (&o.who, o.served, o.share)
    }
}

/// The time a secured state is of: callers of one role who set different dates have each their own, and neither waits
/// for the other's.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
pub(crate) struct When {
    /// [`clock`].
    clock: u64,
    /// The caller gave it (`as_of`), and may give it again; one that was not is never read once it is past.
    set: bool,
}

impl When {
    pub(super) fn of(s: &Session) -> When {
        When {
            clock: clock(s),
            set: s.as_of_now().is_some(),
        }
    }

    /// Whether nothing asks for what is of this time once it is `now`.
    fn is_past(self, now: When) -> bool {
        !self.set && !now.set && self != now
    }
}

/// Who reads a secured state.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) enum Share {
    /// Whoever holds its roles: nothing reads who they are.
    Roles,
    /// Whoever its roles keep the same rows for: the first of them names it.
    Rows,
    /// One caller: something evaluated for it reads who it is.
    Own,
}

/// Most states of one [`Ident`] at times that its callers set: one who walks through a year takes no other reader's.
const MAX_TIMES: usize = 4;

/// The callers told apart from those who hold the same roles, at most: past it every caller is.
const MAX_TOLD_APART: usize = 4096;

/// The data a secured state was built on: (revision, data fingerprint, data generation), and the clock
/// its filters read ([`clock`]).
pub(super) type DataKey = (u64, u64, u64, u64);

/// The clock as the roles' filters read it (`TODAY()`): like the answers, the rows they keep are those
/// of the day, of the minute when one reads `NOW()`, or of the moment a caller sets.
fn clock(s: &Session) -> u64 {
    let limits = unlimited(s);
    // (no filter of a role reads the reader's language)
    super::moment::Moments::of(s).shared_clock(s, super::every_readers_clock(s, &limits), &limits)
}

/// A secured state and what it was built for.
#[derive(Default)]
pub(super) struct SecuredSlot {
    key: Option<(DataKey, Ident)>,
    /// The caller of the evaluation running on a state others share.
    caller: Option<ViewAs>,
    /// (on the heap: a session holds [`MAX_SECURED`] slots, and is moved over threads' stacks)
    pub(super) state: Box<State>,
}

impl SecuredSlot {
    /// The evaluation to come is asked by `v`, on a state that is `shared` with others or not.
    fn asked_by(&mut self, v: &Result<ViewAs, String>, shared: bool) {
        let who = v.as_ref().ok();
        self.caller = who.filter(|_| shared).cloned();
        self.state.user = Some(user_of(v));
        self.state.custom_data = who.and_then(|v| v.custom_data.clone());
        self.state.asked_who.store(false, Ordering::Relaxed);
    }
}

/// `x` as a key of [`SeenValues::numbers`] (0 has one).
pub(crate) fn number_bits(x: f64) -> u64 {
    if x == 0.0 { 0 } else { x.to_bits() }
}

/// Where a secured state is, and what the evaluations beside the one that holds it start from.
#[derive(Default)]
struct Place {
    slot: Mutex<SecuredSlot>,
    beside: Beside,
}

/// The session's secured states, one per [`Ident`] (`preview.rs`, `PreviewCache::secured`).
#[derive(Default)]
pub(super) struct SecuredStates {
    slots: [Place; MAX_SECURED],
    /// Which slot holds which ident. Locked briefly, never while waiting for a slot: a slot is
    /// only tried (`try_lock`) under it, and an evaluation ending takes it with its slot held.
    index: Mutex<Index>,
    /// The callers whose evaluations read who they are.
    told_apart: Mutex<ToldApart>,
    /// The models as the roles leave them, for the questions a source answers.
    seen: groups::SeenModels,
    /// Secured states built, and dropped to make room (`dax.memory`'s `secured`).
    builds: AtomicU64,
    evictions: AtomicU64,
}

/// Whose evaluations read who the caller is, in one revision of the session. A caller missing here
/// costs a state built for nothing, never another caller's answer ([`SecuredStates::settle`]).
#[derive(Default)]
struct ToldApart {
    revision: Option<u64>,
    /// The last time `rows` and `kept` were asked for at.
    when: When,
    /// Every caller: a measure reads it.
    all: bool,
    /// The roles whose filters read it.
    roles: HashSet<String>,
    callers: HashSet<ViewAs>,
    /// The state each caller with one of these roles shares, once the rows it keeps are known.
    rows: HashMap<(ViewAs, bool, When), Ident>,
    /// The rows of those states, while they are kept.
    kept: Vec<(std::sync::Weak<Security>, Ident)>,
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

    fn told_apart(&self, s: &Session) -> std::sync::MutexGuard<'_, ToldApart> {
        let mut g = self
            .told_apart
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if g.revision != Some(s.revision) {
            *g = ToldApart {
                revision: Some(s.revision),
                ..ToldApart::default()
            };
            // what the model's own text says, before the first evaluation finds it out
            if let Some(m) = s.model.as_ref() {
                let mut measures = m.tables.iter().flat_map(|t| &t.measures);
                g.all = measures.any(|x| reads_who(&x.expression));
                for r in &m.roles {
                    let mut filters = r.table_permissions.iter();
                    if filters.any(|t| t.filter_expression.as_deref().is_some_and(reads_who)) {
                        g.roles.insert(r.name.clone());
                    }
                }
            }
        }
        let now = When::of(s);
        if g.when != now {
            g.when = now;
            g.rows.retain(|_, i| !i.when.is_past(now));
            g.kept
                .retain(|(rows, i)| !i.when.is_past(now) && rows.strong_count() > 0);
            if g.rows.len() >= MAX_TOLD_APART {
                g.rows.retain(|_, i| i.when == now);
            }
        }
        g
    }

    /// The state `v` reads: the one of its roles, unless something evaluated for this caller, or for
    /// whoever holds one of these roles, reads who the caller is.
    pub(super) fn ident(&self, s: &Session, v: &Result<ViewAs, String>, served: bool) -> Ident {
        let when = When::of(s);
        let own = Ident {
            who: v.clone(),
            served,
            share: Share::Own,
            when,
        };
        let Ok(who) = v else { return own };
        let g = self.told_apart(s);
        if g.all || g.callers.len() >= MAX_TOLD_APART || g.callers.contains(who) {
            return own;
        }
        if who.roles.iter().any(|r| g.roles.contains(r)) {
            let known = g.rows.get(&(who.clone(), served, when)).cloned();
            return known.unwrap_or(own);
        }
        let mut roles = who.roles.clone();
        roles.sort_unstable();
        Ident {
            who: Ok(ViewAs {
                roles,
                ..ViewAs::default()
            }),
            served,
            share: Share::Roles,
            when,
        }
    }

    /// The state the caller `own` names shares now that its roles' filters are known to keep
    /// `security`: the one of a caller they keep the same rows for, else one it is the first of.
    /// `None`: it shares none.
    fn share_rows(&self, s: &Session, own: &Ident, security: &Arc<Security>) -> Option<Ident> {
        let who = own.who.as_ref().ok()?;
        let mut g = self.told_apart(s);
        if security.error.is_some()
            || g.all
            || g.callers.contains(who)
            || g.rows.len() >= MAX_TOLD_APART
            || !who.roles.iter().any(|r| g.roles.contains(r))
        {
            return None;
        }
        g.kept.retain(|(rows, _)| rows.strong_count() > 0);
        let same = g
            .kept
            .iter()
            .filter(|(_, i)| (i.served, i.when) == (own.served, own.when))
            .filter(|(_, i)| i.who.as_ref().is_ok_and(|w| w.roles == who.roles))
            .find(|(rows, _)| rows.upgrade().is_some_and(|r| r == *security))
            .map(|(_, ident)| ident.clone());
        let ident = same.unwrap_or_else(|| Ident {
            share: Share::Rows,
            ..own.clone()
        });
        g.rows.insert((who.clone(), own.served, own.when), ident.clone());
        Some(ident)
    }

    /// The state of `ident` keeps the rows of `security`.
    fn note_rows(&self, s: &Session, ident: &Ident, security: &Arc<Security>) {
        if ident.share == Share::Rows {
            let mut g = self.told_apart(s);
            g.kept.retain(|(_, i)| i != ident);
            g.kept.push((Arc::downgrade(security), ident.clone()));
        }
    }

    /// Tests: the columns of the rows some roles keep that were taken from the evaluation that made them.
    #[cfg(test)]
    pub(super) fn columns_taken(&self) -> u64 {
        let of = |p: &Place| locked(&p.slot).state.together.kept.taken();
        self.slots.iter().map(of).sum()
    }

    #[cfg(test)]
    pub(super) fn besides(&self) -> impl Iterator<Item = &Beside> {
        self.slots.iter().map(|p| &p.beside)
    }

    /// Drops what the index says of slot `i`, if it is still for `ident`.
    fn forget(&self, i: usize, ident: &Ident) {
        let mut ix = self.index();
        if let Some(e) = ix.entries.get_mut(i)
            && e.as_ref().is_some_and(|e| e.ident == *ident)
        {
            *e = None;
        }
        ix.publish();
    }

    /// The slot that holds (or will hold) the state of `ident`: its own, else a free one, else
    /// the least recently used one not in use (its state dropped), else the least recently used.
    fn place(&self, ident: &Ident) -> (usize, &Place) {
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
                self.drop_other_times(&mut ix, ident);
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

    /// Drops the states of the callers of `ident` at times that are past, and the least recently used of those they set but
    /// for [`MAX_TIMES`], the one to come included.
    fn drop_other_times(&self, ix: &mut Index, ident: &Ident) {
        let mut set: Vec<usize> = Vec::new();
        for j in lru_order(ix, None) {
            let Some(Some(e)) = ix.entries.get_mut(j) else {
                continue;
            };
            if !e.ident.at_another_time(ident) {
                continue;
            }
            if !e.ident.when.is_past(ident.when) {
                set.push(j);
            } else if self.try_clear(j)
                && let Some(e) = ix.entries.get_mut(j)
            {
                *e = None;
            }
        }
        let extra = set.len().saturating_add(1).saturating_sub(MAX_TIMES);
        for j in set.into_iter().take(extra) {
            if self.try_clear(j)
                && let Some(e) = ix.entries.get_mut(j)
            {
                *e = None;
                self.evictions.fetch_add(1, Ordering::Relaxed);
                crate::obs::secured_evicted();
            }
        }
    }

    /// Drops the state of slot `j` when no evaluation uses it; `false` when one does.
    fn try_clear(&self, j: usize) -> bool {
        let Some(Place { slot: m, beside }) = self.slots.get(j) else {
            return false;
        };
        match m.try_lock() {
            Ok(mut g) => {
                *g = SecuredSlot::default();
                beside.forget();
                true
            }
            Err(TryLockError::Poisoned(p)) => {
                *p.into_inner() = SecuredSlot::default();
                m.clear_poison();
                beside.forget();
                true
            }
            Err(TryLockError::WouldBlock) => false,
        }
    }

    /// An evaluation on slot `i` ended: what it holds is offered to those beside it, and counted.
    pub(super) fn settle(&self, i: usize, slot: &mut SecuredSlot) {
        self.settle_held(i, slot);
        if let Some(Place { beside, .. }) = self.slots.get(i) {
            match &slot.key {
                Some(key) => beside.publish(&slot.state, Some(key)),
                None => beside.forget(),
            }
            beside.leaving();
        }
    }

    /// An evaluation beside slot `i` ended: what it made goes to the state it came from, unless it read who its
    /// caller is on a state that others share.
    pub(super) fn settle_fork(&self, cache: &PreviewCache, i: usize, fork: &mut SecuredSlot) {
        let caller = fork.caller.take().filter(|_| fork.state.asked_who());
        let h = harvest(&mut fork.state);
        drop(std::mem::take(&mut fork.state));
        if let Some(caller) = caller {
            // (what it made is not told from what others would have: it goes with it)
            locked(&self.told_apart).callers.insert(caller);
            return;
        }
        let Some(Place { slot, beside }) = self.slots.get(i).filter(|_| !h.is_empty()) else {
            return;
        };
        match slot.try_lock() {
            Ok(mut g) => {
                g.state.follow_emptied();
                beside.drain(cache, &mut g.state);
                beside.apply(cache, &mut g.state, h);
                if let Some(key) = &g.key {
                    beside.publish(&g.state, Some(key));
                }
            }
            Err(TryLockError::WouldBlock) => beside.wait_for_holder(h),
            // (it is built again)
            Err(TryLockError::Poisoned(_)) => {}
        }
    }

    /// [`SecuredStates::settle`] of the state that slot `i` holds: its size is counted, states built on other data are
    /// dropped, then the least recently used ones while all of them pass their share of the
    /// budget.
    fn settle_held(&self, i: usize, slot: &mut SecuredSlot) {
        if slot.state.asked_who()
            && let Some(caller) = slot.caller.take()
        {
            // a state others share, that read who this caller is
            let gone = std::mem::take(slot);
            self.told_apart
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .callers
                .insert(caller);
            if let Some((_, ident)) = &gone.key {
                self.forget(i, ident);
            }
            return;
        }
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
                    // (of another clock only: a caller who sets one does not end the others' states)
                    .is_some_and(|d| (d.0, d.1, d.2) != (data.0, data.1, data.2));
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

    /// The session's caches were emptied ([`super::emptied`]): so are those of each state, now or, where an evaluation
    /// holds it, before the next one.
    pub(super) fn emptied(&self) {
        for Place { slot, beside } in &self.slots {
            match slot.try_lock() {
                Ok(mut g) if g.key.is_some() => {
                    g.state.follow_emptied();
                }
                Err(TryLockError::WouldBlock) => {
                    beside.clear_derived();
                }
                // (empty, or built again)
                Ok(_) | Err(TryLockError::Poisoned(_)) => {}
            }
        }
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
        for Place { slot: m, beside } in &self.slots {
            beside.forget();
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

fn locked<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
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
    let rows = st.security.as_ref().map_or(0, |sec| {
        // (the tables read with the roles' conditions are these callers' alone)
        let read = (sec.reads.0.iter())
            .filter(|(name, _)| sec.told.get(*name).is_some_and(|t| t.read.is_some()))
            .flat_map(|(_, t)| t.columns.values())
            .fold(0usize, |t, c| t.saturating_add(memory::base_bytes(c)));
        (sec.keep.values()).fold(read, |t, r| t.saturating_add(r.bytes()))
    });
    copies.saturating_add(own).saturating_add(rows).saturating_add(
        st.storage
            .as_ref()
            .map_or(0, general::storage::Store::approx_bytes),
    )
}

/// The rows `keep` of column `c` (its distinct values renumbered as those rows first meet them: no
/// value, no number and no order of another row stays). A column of many rows stays compressed, as
/// the storage engine reads any other.
pub(super) fn keep_rows(c: &ColData, keep: &RowSet) -> Result<ColData, Miss> {
    if c.codes.len() != keep.rows() {
        return Err(Miss::Error(
            "View as: the rows of a secured table changed under it".into(),
        ));
    }
    if keep.len() >= MIN_PACKED_ROWS
        && let Some(kept) = c.keep_packed(keep)?
    {
        return Ok(kept);
    }
    let mut remap: HashMap<u32, u32> = HashMap::new();
    let mut values = vec![CellValue::Null];
    let mut codes = Vec::with_capacity(keep.len());
    for i in keep.iter() {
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
                .map_or(CellValue::Null, |k| c.values.cell(k).into_owned());
            values.push(v);
        }
        codes.push(new);
    }
    Ok(ColData {
        codes: Codes::Plain(codes),
        values: values.into(),
        derived: Derived::default(),
    })
}

impl PreviewCache {
    /// The state an evaluation of `s` runs on: under View as or a server's model roles
    /// ([`Session::security_now`]) the secured state, else [`PreviewCache::acquire_raw`].
    pub(in crate::preview) fn acquire<'a>(&'a self, s: &'a Session) -> StateRef<'a> {
        self.acquire_at(s, super::moment::At::of(s))
    }

    /// The same for an evaluation asked at `at`. What is computed in the session reads its clock there, but under roles:
    /// they keep the rows of the session's own.
    pub(in crate::preview) fn acquire_at<'a>(
        &'a self,
        s: &'a Session,
        at: super::moment::At,
    ) -> StateRef<'a> {
        match s.security_now() {
            None => self.acquire_raw_at(s, at),
            Some(v) => self.secured_with(s, &v, None),
        }
    }

    /// Drops the secured states (View as stopped; the next View as builds its state again).
    pub(crate) fn drop_secured(&self) {
        self.secured.clear();
    }

    /// The secured state for `v` (`Err`: every read fails with it), built again when the
    /// revision or the data changed: callers with different roles or users each have their own. `rows`: those
    /// the roles keep for this caller, when already computed.
    fn secured_with<'a>(
        &'a self,
        s: &'a Session,
        v: &Result<ViewAs, String>,
        rows: Option<Arc<Security>>,
    ) -> StateRef<'a> {
        let served = crate::call_scope::served_now().is_some();
        let ident = self.secured.ident(s, v, served);
        let (i, Place { slot: m, beside }) = self.secured.place(&ident);
        let now = clock(s);
        // (what is computed under roles goes by the session's clock, whatever time the caller names)
        let at = super::moment::At::of(s);
        // the secured state first, then the main one (never the other way round)
        let entered = beside.enter(m, s, at, |seed| {
            seed.whose()
                .is_some_and(|((revision, .., at), id)| *revision == s.revision && *at == now && *id == ident)
        });
        let mut slot = match entered {
            Entered::Held(Ok(g)) => g,
            // a panic while evaluating under View as: built again
            Entered::Held(Err(mut g)) => {
                *g = SecuredSlot::default();
                m.clear_poison();
                beside.forget();
                g
            }
            Entered::Fork(state) => {
                let mut fork = SecuredSlot {
                    state,
                    ..SecuredSlot::default()
                };
                fork.asked_by(v, ident.share != Share::Own);
                return StateRef::SecuredFork(self, i, Box::new(fork));
            }
            Entered::Left => return StateRef::left(),
        };
        beside.hold(Some(std::time::Instant::now()));
        // (the data changes with the revision only: a state of this one needs no look at the main
        // state, which another evaluation may hold)
        let built = slot.key.as_ref();
        let here = slot.state.read_clock.holds(&at);
        if !here
            || built
                .is_none_or(|((revision, .., at), id)| *revision != s.revision || *at != now || *id != ident)
        {
            let mut main = self.acquire_raw(s);
            let data = (s.revision, main.source_fp.unwrap_or(0), main.generation, now);
            let again = rows.is_some();
            let security = rows.unwrap_or_else(|| {
                main.asked_who.store(false, Ordering::Relaxed);
                let rows = compute(s, &mut main, v);
                // a filter reads who the caller is, which its text did not say
                if main.asked_who.swap(false, Ordering::Relaxed)
                    && let Ok(who) = v
                {
                    let mut told = self.secured.told_apart(s);
                    told.roles.extend(who.roles.iter().cloned());
                }
                Arc::new(Security { served, ..rows })
            });
            // the rows known, whoever keeps the same shares one state
            let now = match ident.share {
                Share::Rows => ident.clone(),
                _ if again || s.is_cancelled() => ident.clone(),
                Share::Roles => self.secured.ident(s, v, served),
                Share::Own => ident.clone(),
            };
            let now = match now.share {
                Share::Own if !again && !s.is_cancelled() => {
                    self.secured.share_rows(s, &now, &security).unwrap_or(now)
                }
                _ => now,
            };
            if now != ident {
                drop(main);
                drop(slot);
                beside.leaving();
                self.secured.forget(i, &ident);
                return self.secured_with(s, v, Some(security));
            }
            self.secured.note_rows(s, &ident, &security);
            let for_now = security.failed_for_now();
            let mut literal = main.literal.clone();
            if let Some(model) = s.model.as_ref() {
                for (name, t) in &security.reads.0 {
                    if let Some(of) = keyed_table(model, name) {
                        literal.insert(name.clone(), (literal_key(of), Ok(Arc::clone(t))));
                    }
                }
            }
            let mut mem = memory::Memory::background(main.memory.setting, main.memory.pool());
            mem.background = false;
            mem.query_setting = main.memory.query_setting;
            let state = State {
                revision: main.revision,
                source_fp: main.source_fp,
                source_marks: main.source_marks,
                generation: main.generation,
                store: main.store.clone(),
                opened: main.opened.clone(),
                view: main.view.clone(),
                newest: main.newest.clone(),
                own: main.own.clone(),
                literal,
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
                security: Some(security),
                at: main.at,
                read_clock: Arc::clone(&main.read_clock),
                emptied: main.emptied,
                results: super::answers::Results {
                    answers: Arc::clone(&self.answers),
                    rows: Some(Arc::new(ident.clone())),
                },
                memory: mem,
                ..State::default()
            };
            // the old secured state goes before the new one counts its memory
            slot.state = Box::default();
            slot.state = Box::new(state);
            // filters stopped halfway because their caller left are nobody else's rows, nor are those there was no memory for
            slot.key = (!s.is_cancelled() && !for_now).then_some((data, ident));
            self.secured.builds.fetch_add(1, Ordering::Relaxed);
            crate::obs::secured_built();
        }
        slot.state.sync(s);
        slot.state.at = at;
        slot.state.follow_emptied();
        beside.drain(self, &mut slot.state);
        // those of the same rows may start beside this evaluation while it runs
        if let Some(key) = &slot.key {
            beside.publish(&slot.state, Some(key));
        }
        // who asks, for this evaluation
        let shared = slot.key.as_ref().is_some_and(|(_, id)| id.share != Share::Own);
        slot.asked_by(v, shared);
        StateRef::Secured(&self.secured, i, slot)
    }

    /// The secured states: (kept, the bytes they hold alone, built, dropped to make room).
    pub(crate) fn secured_stats(&self) -> (usize, usize, u64, u64) {
        self.secured.stats()
    }
}

/// The values of a column a caller under a server's model roles may be told
/// ([`Session::seen_values`]).
#[derive(Debug, Clone)]
pub(crate) enum Seen {
    /// The roles keep every row of the table: they hide no value of it.
    Every,
    /// The values of the rows they keep.
    Only(Arc<SeenValues>),
    /// None can be told: the roles cannot be applied, the column is hidden or cannot be read.
    Nothing,
}

/// The values of the rows the roles keep in one column.
#[derive(Debug, Default)]
pub(crate) struct SeenValues {
    /// Texts, as the model tells them apart.
    pub(crate) texts: HashSet<bicraft_vertipaq::system::EquivalenceKey>,
    /// The same texts in lower case, for the conditions on a part of a text.
    pub(crate) lower: Vec<String>,
    /// Numbers and dates (serial numbers), as `f64` bits.
    pub(crate) numbers: HashSet<u64>,
    /// Dates as the reports' literals write them, without a time of midnight.
    pub(crate) dates: HashSet<String>,
}

impl Session {
    /// Why the model roles or View as of the current call cannot be applied, so that every read of
    /// the data fails; `None`: they can, or there are none. Finds the rows they keep, as the first
    /// visual would.
    pub fn roles_refused(&self) -> Option<String> {
        self.security_now().is_some().then_some(())?;
        if groups::known(self) {
            return None;
        }
        let st = self.preview.acquire(self);
        let why = st.security.as_ref()?.error.clone();
        // (a caller who left is told nothing)
        why.filter(|_| !self.is_cancelled())
    }

    /// Why the model's `roles` could not be applied to anyone, from what they say alone (no data is
    /// read): a role the model lacks, a filter that does not parse or is on no table, security the
    /// engine refuses. For who opens the file, never for a reader.
    pub fn roles_unusable(&self, roles: &[String]) -> Option<String> {
        let model = self.model.as_ref()?;
        let mut held = Vec::with_capacity(roles.len());
        for name in roles {
            match model.roles.iter().find(|r| r.name.same_name(name)) {
                Some(r) => held.push(r),
                None => return Some(format!("the model has no role `{name}`")),
            }
        }
        for r in &held {
            for tp in &r.table_permissions {
                let Some(text) = tp.filter_expression.as_deref().filter(|t| !t.trim().is_empty()) else {
                    continue;
                };
                if super::model_table(model, &tp.table).is_none() {
                    return Some(format!(
                        "role `{}` filters table `{}`, which is not in the model",
                        r.name, tp.table
                    ));
                }
                let (e, diags) = bicraft_dax::parse_expression(text);
                if e.is_none() || diags.iter().any(|d| d.severity == bicraft_dax::Severity::Error) {
                    return Some(format!(
                        "role `{}`, table `{}`: the filter does not parse",
                        r.name, tp.table
                    ));
                }
            }
        }
        refused_model(model)
            .or_else(|| no_access(&held))
            .or_else(|| object_security(&held).err())
    }

    /// What the roles of the current call let its caller know of column `column` of `table`.
    pub(crate) fn seen_values(&self, table: &str, column: &str) -> Seen {
        let Some(model) = self.model.as_ref() else {
            return Seen::Nothing;
        };
        if let Some((data, restricted)) = groups::column(self, table, column, &unlimited(self)) {
            return match restricted {
                true => Seen::Only(Arc::new(values_seen(model, &data))),
                false => Seen::Every,
            };
        }
        let mut st = self.preview.acquire(self);
        let Some(security) = st.security.clone() else {
            return Seen::Every;
        };
        let key = (table.to_lowercase(), column.to_lowercase());
        if let Some(kept) = st.seen_values.get(&key) {
            return Seen::Only(Arc::clone(kept));
        }
        if security.check_column(table, column).is_err() {
            return Seen::Nothing;
        }
        match security.rows_of(table) {
            Ok(None) => return Seen::Every,
            Ok(Some(_)) => {}
            Err(_) => return Seen::Nothing,
        }
        let limits = unlimited(self);
        let mut ctx = Ctx {
            s: self,
            st: &mut st,
            model,
            limits: &limits,
        };
        let Ok(data) = ctx.column(table, column) else {
            return Seen::Nothing;
        };
        let out = Arc::new(values_seen(model, &data));
        st.seen_values.insert(key, Arc::clone(&out));
        Seen::Only(out)
    }

    /// The DirectQuery tables read for the roles of the current call, each with what of their filters was not sent.
    #[cfg(test)]
    pub(crate) fn role_reads(&self) -> Vec<(String, Vec<String>)> {
        let st = self.preview.acquire(self);
        let told = st.security.iter().flat_map(|x| &x.told);
        told.map(|(t, x)| (t.clone(), x.kept_here.clone())).collect()
    }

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

/// The values of `data`, a column of rows the roles keep: it holds none that no row of them uses (`keep_rows`).
fn values_seen(model: &bicraft_model::SemanticModel, data: &ColData) -> SeenValues {
    let keys = crate::datasrc::member_keys(Some(model));
    let mut out = SeenValues::default();
    for v in data.values.cells() {
        match v.as_ref() {
            CellValue::Text(t) => {
                out.texts.insert(keys.equivalence_key(t));
                out.lower.push(t.to_lowercase());
            }
            CellValue::Int(n) => {
                out.numbers.insert(number_bits(*n as f64));
            }
            CellValue::Real(x) => {
                out.numbers.insert(number_bits(*x));
            }
            CellValue::Decimal(n) => {
                out.numbers.insert(number_bits(*n as f64 / 10_000.0));
            }
            CellValue::DateTime(x) => {
                out.dates.extend(super::ole_to_iso(*x));
            }
            _ => {}
        }
    }
    out
}

/// Whether the DAX `text` may read who the caller is: a hint, the evaluations tell.
fn reads_who(text: &str) -> bool {
    let up = text.to_ascii_uppercase();
    ["USERPRINCIPALNAME", "USERNAME", "CUSTOMDATA"]
        .iter()
        .any(|f| up.contains(f))
}

/// What `USERPRINCIPALNAME()` returns under `v` (empty text when it failed).
fn user_of(v: &Result<ViewAs, String>) -> String {
    v.as_ref().ok().and_then(|v| v.user.clone()).unwrap_or_default()
}

/// The error under a server's model roles whose filters cannot be applied. Why is the author's to
/// know (View as says it): it may quote the row a filter fails on, or name another role.
const UNFILTERED: &str = "model roles: the row filters of your roles cannot be applied to this model, so \
                          nothing is shown (its author sees why with View as)";

/// The same where there was no memory to read the rows they keep: said as any refusal of it is (`Refused::is_said_in`), so
/// that no answer keeps it, and without a size, which may tell of rows the reader does not see.
const UNREAD: &str = "model roles: the rows of your roles cannot be read now, over the memory limit of this server, so \
                      nothing is shown";

/// Whether `why` ends with [`UNREAD`] and says nothing of memory before it.
pub(crate) fn is_unread_said_in(why: &str) -> bool {
    why.strip_suffix(UNREAD)
        .is_some_and(|before| !short_of_memory(before))
}

/// How the words end that say an object is hidden by the roles ([`Security::hidden`]).
const HIDDEN: &str = "(object-level security)";

/// Whether a reading failed because the roles hide what it reads.
pub(super) fn is_hidden_said_in(why: &str) -> bool {
    why.ends_with(HIDDEN)
}

/// Whether `why`, the error of a filter, is that it was refused memory.
pub(super) fn short_of_memory(why: &str) -> bool {
    super::wants_room(why) || why.contains(general::MORE_MEMORY)
}

/// The limits of what is read whole for the roles.
pub(super) fn unlimited(s: &Session) -> PreviewLimits {
    PreviewLimits {
        rows_per_visual: 0,
        top_rows: false,
        offset: 0,
        reduce: false,
        table_rows: super::STORAGE_TABLE_ROWS,
        fallback_rows: super::STORAGE_TABLE_ROWS,
        budget: general::rls::MAX_TOTAL,
        now: super::filters::clock(s),
        utc_offset: super::filters::utc_offset(s),
    }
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
        match model.roles.iter().find(|r| r.name.same_name(name)) {
            Some(r) => roles.push(r),
            None => {
                return Security {
                    error: Some(format!("View as: the model has no role `{name}` any more")),
                    ..Security::default()
                };
            }
        }
    }
    let served = crate::call_scope::served_now().is_some();
    if let Some(e) = refused_model(model) {
        return Security {
            error: Some(if served { UNFILTERED.into() } else { e }),
            ..Security::default()
        };
    }
    if let Some(e) = no_access(&roles) {
        return Security {
            error: Some(e),
            ..Security::default()
        };
    }
    let limits = unlimited(s);
    // the calculated tables the data does not hold are computed over every row, as a refresh does:
    // the secured state takes them, and computes none itself; one that fails says so when read
    for t in model.tables.iter().filter(|t| super::is_calculated(t)) {
        let _ = Ctx {
            s,
            st: &mut *main,
            model,
            limits: &limits,
        }
        .rows_raw(&t.name);
    }
    // over DirectQuery tables, a state of their own first, which reads them with the roles' conditions
    let cut = source::may(s, model).then(|| cut_rows(s, main, model, &roles, v, &limits));
    let (out, reads, told) = match cut {
        Some((Some(out), reads, told)) => (out, reads, told),
        // (nothing was sent: the rows read whole, for every caller)
        left => {
            let told = left.map_or_else(HashMap::new, |(_, _, told)| told);
            (
                whole_rows(s, main, model, &roles, v, &limits),
                Reads::default(),
                told,
            )
        }
    };
    let (mut hidden_tables, hidden_columns) = match object_security(&roles) {
        Ok(h) => h,
        Err(e) => {
            return Security {
                error: Some(e),
                ..Security::default()
            };
        }
    };
    if served {
        hidden_tables.extend(crate::role_metadata::aggregation_tables(model));
    }
    // a calculated table or column computed from a hidden object keeps its values as stored: hidden too
    let (hidden_tables, hidden_columns) =
        crate::role_metadata::derived_data(model, hidden_tables, hidden_columns);
    match out {
        Ok((keep, blank_rows, hidden_blank)) => Security {
            beside: false,
            keep: keep.into_iter().map(|(t, rows)| (t, Arc::new(rows))).collect(),
            blank_rows,
            hidden_blank,
            error: None,
            hidden_tables,
            hidden_columns,
            reads,
            told,
            served: false,
        },
        Err(e) => Security {
            error: Some(match served {
                true if short_of_memory(&e) => UNREAD.into(),
                true => UNFILTERED.into(),
                false => format!("View as: {e}"),
            }),
            // (the tables that were read to tell it)
            told,
            ..Security::default()
        },
    }
}

/// The rows `roles` keep, over the tables `main` reads.
fn whole_rows(
    s: &Session,
    main: &mut State,
    model: &bicraft_model::SemanticModel,
    roles: &[&bicraft_model::Role],
    v: &ViewAs,
    limits: &PreviewLimits,
) -> Result<general::rls::Secured, String> {
    // the user and the text the filters see (`USERPRINCIPALNAME()`, `CUSTOMDATA()`), on the main
    // state for this computation
    let before = main.user.replace(v.user.clone().unwrap_or_default());
    let data_before = std::mem::replace(&mut main.custom_data, v.custom_data.clone());
    main.row_filters = true;
    let out = {
        let mut ctx = Ctx {
            s,
            st: &mut *main,
            model,
            limits,
        };
        // the stored data opened here, so the secured state shares it
        let _ = ctx.store();
        let _ = ctx.own();
        general::rls::secured_rows(&mut ctx, roles, &HashMap::new(), &HashMap::new())
    };
    main.row_filters = false;
    main.user = before;
    main.custom_data = data_before;
    out
}

/// The rows `roles` keep, their DirectQuery tables read with the conditions of the roles where a source
/// takes them (`preview_eval_rls_source.rs`): those tables, and what was asked. `None`: nothing was sent.
#[allow(clippy::type_complexity)]
fn cut_rows(
    s: &Session,
    main: &mut State,
    model: &bicraft_model::SemanticModel,
    roles: &[&bicraft_model::Role],
    v: &ViewAs,
    limits: &PreviewLimits,
) -> (
    Option<Result<general::rls::Secured, String>>,
    Reads,
    HashMap<String, source::Told>,
) {
    {
        // (the stored data opened there, for every state to share)
        let mut ctx = Ctx {
            s,
            st: &mut *main,
            model,
            limits,
        };
        let _ = ctx.store();
        let _ = ctx.own();
    }
    let mut st = super::dq::isolated(main);
    st.user = Some(v.user.clone().unwrap_or_default());
    st.custom_data.clone_from(&v.custom_data);
    st.row_filters = true;
    // none read whole for others is one the conditions left something out of
    let mut ctx = Ctx {
        s,
        st: &mut st,
        model,
        limits,
    };
    let cuts = source::cut(&mut ctx, roles);
    if cuts.own.is_empty() {
        return (None, Reads::default(), cuts.told);
    }
    let out = general::rls::secured_rows(&mut ctx, roles, &cuts.own, &cuts.found);
    let mut reads = HashMap::new();
    for (name, (_, t)) in &st.literal {
        let live = keyed_table(model, name)
            .is_some_and(|t| cuts.told.contains_key(name) || crate::storage_mode::is_direct_query(model, t));
        if let (true, Ok(t)) = (live, t) {
            reads.insert(name.clone(), Arc::clone(t));
        }
    }
    (Some(out), Reads(reads), cuts.told)
}

/// Why nobody reads the model through `roles`, when none of them may.
fn no_access(roles: &[&bicraft_model::Role]) -> Option<String> {
    let none = |r: &&bicraft_model::Role| {
        r.model_permission
            .as_deref()
            .is_some_and(|p| p.eq_ignore_ascii_case("none"))
    };
    let names: Vec<&str> = roles.iter().map(|r| r.name.as_str()).collect();
    (!roles.is_empty() && roles.iter().all(none)).then(|| {
        format!(
            "View as: role `{}` has no read permission on the model (its members cannot connect to it)",
            names.join("`, `")
        )
    })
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
