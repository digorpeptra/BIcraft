//! The rows a project keeps from its last refresh (`refresh.rs`), as a `DataModel` written from the
//! project gets them (gaps G638, G644): which tables they stand for, partition by partition, and
//! when each was read.
//!
//! Role: load table (import-mode)
//!
//! For each import table the newest rows of its definition are written, and no source is asked for
//! rows that are kept:
//!
//! - rows the last refresh read by the table's present query, when they are newer than
//!   `.pbi/cache.abf`, or when the cache does not hold the table as it is defined now;
//! - else the cache's; a table neither holds runs its query (`pbix_struct.rs`).
//!
//! The evaluator reads a table of the snapshot only while its whole definition is the one it was
//! computed for (`refresh::OwnData::fresh`). Its rows depend on less: [`NOTE`] says which query gave
//! them, and which column each came from, so that a table or a column renamed since, a column removed
//! or a calculated column changed keeps them. It also tells the rows of each partition apart, for a
//! table of several; those of a refresh policy have their ranges.

use std::sync::{Arc, Mutex, PoisonError};

use bicraft_data::store::{Snapshot, StoredTable};
use bicraft_model::{Column, SemanticModel, Table};
use bicraft_pbix::structural::Changes;
use serde_json::{Map, Value, json};

use crate::refresh::{
    MAX_NOTE_BYTES, OwnData, RANGES, TableTimes, active_snapshot, read_own, readable_snapshot_path,
    stored_fingerprint,
};
use crate::refresh_ranges::{State, ranged};
use crate::{Session, Source};

/// The snapshot note with where each import table's rows came from:
/// `{table: {query, tag, columns: [[name, source column, type]], partitions: [rows]}}`.
pub(crate) const NOTE: &str = "rows_of";

/// The data columns of `t`: those its query gives.
pub(crate) fn data_columns(t: &Table) -> impl Iterator<Item = &Column> {
    t.columns
        .iter()
        .filter(|c| c.expression.is_none() && !c.is_row_number())
}

/// Where a data column comes from, whatever its name: its source column and its type.
fn origin(c: &Column) -> (&str, String) {
    let source = c.source_column.as_deref().unwrap_or(&c.name);
    (source, format!("{:?}", c.data_type))
}

/// What the rows of `t` depend on but its columns: its partitions, the queries they read, the
/// model's cultures. `ranges`: read by the ranges of its refresh policy.
pub(crate) fn query_print(model: &SemanticModel, t: &Table, ranges: bool) -> String {
    let mut of = t.clone();
    of.columns.clear();
    format!("{:016x}", stored_fingerprint(model, &of, ranges))
}

/// What [`NOTE`] says of `t`, whose partitions have `partitions` rows (empty: not known, or one).
pub(crate) fn entry(model: &SemanticModel, t: &Table, ranges: bool, partitions: &[usize]) -> Value {
    let columns: Vec<Value> = data_columns(t)
        .map(|c| {
            let (source, kind) = origin(c);
            json!([c.name, source, kind])
        })
        .collect();
    json!({"query": query_print(model, t, ranges), "tag": t.lineage_tag, "columns": columns,
           "partitions": partitions})
}

/// [`NOTE`] with `entries`; `None` when it is too long for a snapshot.
pub(crate) fn note(entries: Map<String, Value>) -> Option<(String, String)> {
    let text = Value::Object(entries).to_string();
    (text.len() <= MAX_NOTE_BYTES).then(|| (NOTE.into(), text))
}

/// The entries of [`NOTE`] among a snapshot's notes.
pub(crate) fn entries(notes: &[(String, String)]) -> Map<String, Value> {
    let found = notes.iter().find(|(k, _)| k == NOTE);
    match found.and_then(|(_, v)| serde_json::from_str(v).ok()) {
        Some(Value::Object(o)) => o,
        _ => Map::new(),
    }
}

/// The rows of each partition an entry gives, when they add up to `rows`.
pub(crate) fn partition_rows(entry: Option<&Value>, rows: usize) -> Option<Vec<usize>> {
    let counts = entry?.get("partitions")?.as_array()?.iter();
    let counts: Vec<usize> = counts
        .map(|n| usize::try_from(n.as_u64()?).ok())
        .collect::<Option<_>>()?;
    let total = counts.iter().fold(0usize, |a, n| a.saturating_add(*n));
    (total == rows).then_some(counts)
}

/// The rows of one partition, and when they were read (ISO time).
type Part = (u64, String);

/// The rows kept for a table.
#[derive(Debug)]
struct Rows {
    /// Its name in the model, and in the snapshot.
    table: String,
    stored: String,
    /// Its data columns, by the same two names.
    columns: Vec<(String, String)>,
    parts: Vec<Part>,
    /// The names of the partitions, those of its refresh policy.
    ranges: Option<Vec<String>>,
}

impl Rows {
    /// The rows of each partition of `t`, as the model written has them; `None`: not known.
    fn by_partition(&self, t: &Table) -> Option<Vec<Part>> {
        let same = match &self.ranges {
            Some(names) => t.partitions.iter().map(|p| &p.name).eq(names),
            None => t.partitions.len() == self.parts.len(),
        };
        if same {
            return Some(self.parts.clone());
        }
        // all of them in the one partition, as old as the oldest
        let oldest = self.parts.iter().map(|(_, at)| at).min();
        let rows = self.parts.iter().fold(0u64, |a, (n, _)| a.saturating_add(*n));
        (t.partitions.len() == 1).then(|| vec![(rows, oldest.cloned().unwrap_or_default())])
    }
}

/// What [`Kept::rows`] gives of a table.
pub(crate) struct Given<'k> {
    pub stored: &'k StoredTable,
    /// Its data columns, by their names in the model and in `stored`.
    pub columns: &'k [(String, String)],
    /// The rows of each partition.
    pub partitions: Vec<u64>,
}

/// See the module documentation.
#[derive(Debug)]
pub(crate) struct Kept {
    own: OwnData,
    /// The tables whose rows can be written.
    tables: Vec<Rows>,
    /// Newer than the backup written into: every table takes its rows here.
    newest: bool,
    /// The tables that took their rows here.
    used: Mutex<Vec<String>>,
    /// The tables written with the backup's rows although the last refresh read newer ones.
    older: Mutex<Vec<String>>,
}

fn locked(m: &Mutex<Vec<String>>) -> std::sync::MutexGuard<'_, Vec<String>> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

impl Kept {
    /// The rows the open project keeps for the tables of `model`; `None` when it keeps none, or when
    /// an explicit `cache_abf` is the data asked for. `newest`: they replace those of an older cache
    /// (else they stand only for what the cache does not hold).
    pub(crate) fn of(s: &Session, model: &SemanticModel, newest: bool) -> Result<Option<Arc<Self>>, String> {
        let Some(Source::Project { project, .. }) = &s.source else {
            return Ok(None);
        };
        if s.cache_abf.is_some() {
            return Ok(None);
        }
        let Some(path) = readable_snapshot_path(project) else {
            return Ok(None);
        };
        let own = read_own(&path)?;
        let entries = entries(&own.snapshot.notes);
        let imported = model.tables.iter().filter(|t| imported(model, t));
        let tables = imported
            .filter_map(|t| rows_of(&own, &entries, model, t))
            .collect();
        Ok(Some(Arc::new(Self {
            own,
            tables,
            newest: newest && active_snapshot(s).is_some(),
            used: Mutex::default(),
            older: Mutex::default(),
        })))
    }

    /// The rows of `t`, and those of each of its partitions.
    fn find(&self, t: &Table) -> Option<(&Rows, Vec<Part>)> {
        let rows = self.tables.iter().find(|r| r.table == t.name)?;
        Some((rows, rows.by_partition(t)?))
    }

    /// Whether they are newer than the project's `cache.abf`.
    pub(crate) fn is_newest(&self) -> bool {
        self.newest
    }

    /// Whether the rows of `t` are here.
    pub(crate) fn has(&self, t: &Table) -> bool {
        self.find(t).is_some()
    }

    /// The import tables of `model` that the last refresh read, whose rows are no longer those of their
    /// definition: a backup's are older still.
    pub(crate) fn outdated(&self, model: &SemanticModel) -> Vec<String> {
        let entries = entries(&self.own.snapshot.notes);
        let read = |t: &Table| {
            let tag = |e: &Value| e.get("tag").and_then(Value::as_str) == t.lineage_tag.as_deref();
            self.own.snapshot.table(&t.name).is_some() || t.lineage_tag.is_some() && entries.values().any(tag)
        };
        let of = model.tables.iter().filter(|t| imported(model, t));
        of.filter(|t| !self.has(t) && read(t))
            .map(|t| t.name.clone())
            .collect()
    }

    /// `model` with the partitions the rows were read by, for the tables of an applied refresh policy: a
    /// project's refresh leaves its definition files as they are.
    pub(crate) fn shaped(&self, model: &SemanticModel) -> SemanticModel {
        let mut out = model.clone();
        for r in self.tables.iter().filter(|r| self.newest && r.ranges.is_some()) {
            if let Some(t) = out.tables.iter_mut().find(|t| t.name == r.table)
                && let Some(state) = ranges(&self.own.snapshot, &r.stored)
                && let Some(query) = crate::refresh_policy::query_of(t)
            {
                // the query stays in the policy once no partition holds it
                crate::refresh_policy::keep_query(t, &query);
                t.partitions = state.partitions(t);
            }
        }
        out
    }

    /// The tables of `model` that take their rows here, `ch` being what the model changes in the backup
    /// of the model `held`; `asked`: the tables whose query asks something else though its text is the same
    /// ([`crate::newest_rows::asked_otherwise`]).
    pub(crate) fn taken(
        &self,
        held: &SemanticModel,
        model: &SemanticModel,
        ch: &Changes,
        asked: &[String],
    ) -> Vec<String> {
        // a data column the backup lacks, or has the values of another source column of (those of another
        // type are converted)
        let resourced = |(t, c): &&(String, String)| {
            let find = |m: &SemanticModel, t: &str, c: &str| {
                let t = m.tables.iter().find(|x| x.name == t)?;
                let c = t.columns.iter().find(|x| x.name == c)?;
                Some(origin(c).0.to_string())
            };
            bicraft_pbix::structural::stored_name(held, model, t, c)
                .is_some_and(|(ht, hc)| find(held, &ht, &hc) != find(model, t, c))
        };
        let other = ch.redefined_columns.iter().filter(resourced);
        let other: Vec<&(String, String)> = ch.added_columns.iter().chain(other).collect();
        let new_column =
            |t: &Table| data_columns(t).any(|c| other.iter().any(|(n, x)| *n == t.name && *x == c.name));
        let mut taken = Vec::new();
        for t in &model.tables {
            let missing =
                ch.tables_needing_data().any(|n| *n == t.name) || new_column(t) || asked.contains(&t.name);
            if self.find(t).is_some() {
                if self.newest || missing {
                    taken.push(t.name.clone());
                }
            } else if self.newest
                && !missing
                && imported(model, t)
                && self.own.snapshot.table(&t.name).is_some()
                && held.tables.iter().any(|h| h.name == t.name)
            {
                locked(&self.older).push(t.name.clone());
            }
        }
        taken
    }

    /// The rows kept for `t`.
    pub(crate) fn rows(&self, t: &Table) -> Option<Given<'_>> {
        let (rows, parts) = self.find(t)?;
        let stored = self.own.snapshot.table(&rows.stored)?;
        let mut used = locked(&self.used);
        if !used.contains(&t.name) {
            used.push(t.name.clone());
        }
        Some(Given {
            stored,
            columns: &rows.columns,
            partitions: parts.iter().map(|(n, _)| *n).collect(),
        })
    }

    /// When the rows of each partition of `t` were read, as FILETIME ticks.
    pub(crate) fn read_at(&self, t: &Table) -> Vec<Option<i64>> {
        let parts = self.find(t).map(|(_, parts)| parts).unwrap_or_default();
        let ticks = parts.iter().map(|(_, at)| crate::refresh_info::iso_filetime(at));
        ticks.collect()
    }

    /// What to say of the rows written: how old those taken here are, and which tables have rows older
    /// than the last refresh's.
    pub(crate) fn said(&self) -> Vec<String> {
        let mut out = Vec::new();
        let times = TableTimes::of(&self.own.snapshot);
        let mut by_time = std::collections::BTreeMap::<&str, Vec<&str>>::new();
        let used = locked(&self.used);
        for r in self.tables.iter().filter(|r| used.contains(&r.table)) {
            by_time.entry(times.get(&r.stored)).or_default().push(&r.table);
        }
        if !by_time.is_empty() {
            let read: Vec<String> = by_time
                .iter()
                .map(|(at, tables)| format!("{} ({at})", named(tables)))
                .collect();
            out.push(format!(
                "the rows written are those the last refresh read, their sources were not asked again: {}",
                read.join("; ")
            ));
        }
        let older = locked(&self.older);
        if !older.is_empty() {
            let older: Vec<&str> = older.iter().map(String::as_str).collect();
            out.push(format!(
                "the rows written for {} are those of .pbi/cache.abf, older than the last refresh's, which are                  no longer those of the table as it is defined: refresh the report, then save again",
                named(&older)
            ));
        }
        out
    }
}

/// `tables` by name, ten at most.
pub(crate) fn named(tables: &[&str]) -> String {
    const MOST: usize = 10;
    let more = tables.len().saturating_sub(MOST);
    let first: Vec<&str> = tables.iter().take(MOST).copied().collect();
    let tail = if more > 0 {
        format!(" and {more} more")
    } else {
        String::new()
    };
    format!("{}{tail}", first.join(", "))
}

/// Whether `t` is loaded from queries.
fn imported(model: &SemanticModel, t: &Table) -> bool {
    let query = |p: &bicraft_model::Partition| {
        p.source_type.eq_ignore_ascii_case("m") || p.source_type.eq_ignore_ascii_case("policyRange")
    };
    !t.partitions.is_empty()
        && t.partitions.iter().all(query)
        && !crate::storage_mode::is_direct_query(model, t)
}

/// The ranges of the refresh policy the rows of the snapshot's table `stored` were read by.
fn ranges(snap: &Snapshot, stored: &str) -> Option<State> {
    let st = snap.table(stored).filter(|st| st.origin == RANGES)?;
    State::of(&snap.notes, stored, st.row_count())
}

/// What [`NOTE`]'s `entries` say of `t`, and its name there: the table of its name, else the one renamed since.
pub(crate) fn entry_of<'e>(entries: &'e Map<String, Value>, t: &Table) -> Option<(&'e String, &'e Value)> {
    let tag = |e: &Value| e.get("tag").and_then(Value::as_str).map(str::to_string);
    let other = |e: &Value| tag(e).is_some() && t.lineage_tag.is_some() && tag(e) != t.lineage_tag;
    let named = entries.get_key_value(&t.name).filter(|(_, e)| !other(e));
    named.or_else(|| {
        let same = |e: &Value| t.lineage_tag.is_some() && tag(e) == t.lineage_tag;
        entries.iter().find(|(_, e)| same(e))
    })
}

/// The data columns of `t` by their names in the model and in the rows `e` tells of, when its query and its
/// columns still give them; whether they were read by the ranges of its refresh policy. `name`: that of the
/// table when its rows were read, which their print has in it.
pub(crate) fn columns_of(
    e: &Value,
    name: &str,
    model: &SemanticModel,
    t: &Table,
) -> Option<(Vec<(String, String)>, bool)> {
    let query = e.get("query")?.as_str()?;
    let print = |ranges| match name == t.name {
        true => query_print(model, t, ranges),
        false => {
            let name = name.to_string();
            query_print(model, &Table { name, ..t.clone() }, ranges)
        }
    };
    let ranges = [false, true].into_iter().find(|r| query == print(*r))?;
    let held: Vec<[&str; 3]> = e
        .get("columns")?
        .as_array()?
        .iter()
        .map(|c| Some([c.get(0)?.as_str()?, c.get(1)?.as_str()?, c.get(2)?.as_str()?]))
        .collect::<Option<_>>()?;
    let columns = data_columns(t).map(|c| {
        let (source, kind) = origin(c);
        let same = |h: &&[&str; 3]| h[1] == source && h[2] == kind;
        // two columns may come from one: its own name first
        let at = held.iter().filter(same).find(|h| h[0] == c.name);
        let at = at.or_else(|| held.iter().find(same))?;
        Some((c.name.clone(), at[0].to_string()))
    });
    Some((columns.collect::<Option<_>>()?, ranges))
}

/// The rows `own` holds for `t`, when its query and its columns still give them.
fn rows_of(own: &OwnData, entries: &Map<String, Value>, model: &SemanticModel, t: &Table) -> Option<Rows> {
    let snap = &own.snapshot;
    let (stored, columns, entry) = match entry_of(entries, t) {
        Some((name, e)) => (snap.table(name)?, columns_of(e, name, model, t)?.0, Some(e)),
        // a file of before the note
        None => {
            let same = |c: &Column| (c.name.clone(), c.name.clone());
            (own.fresh(model, t)?, data_columns(t).map(same).collect(), None)
        }
    };
    let there = |name: &str| stored.column(name).is_some();
    if !columns.iter().all(|(_, held)| there(held)) {
        return None;
    }
    let rows = stored.row_count();
    let at = TableTimes::of(snap).get(&stored.name).to_string();
    let part = |n: usize, at: &str| Some((u64::try_from(n).ok()?, at.to_string()));
    let state = ranges(snap, &stored.name);
    let parts: Option<Vec<Part>> = match &state {
        Some(state) => {
            let time = |h: &crate::refresh_ranges::Held| {
                let known = !h.refreshed.is_empty();
                part(h.rows, if known { &h.refreshed } else { &at })
            };
            state.parts.iter().map(time).collect()
        }
        None if ranged(t) => None,
        None if t.partitions.len() == 1 => part(rows, &at).map(|p| vec![p]),
        None => {
            let counts = partition_rows(entry, rows)?;
            counts.iter().map(|n| part(*n, &at)).collect()
        }
    };
    Some(Rows {
        table: t.name.clone(),
        stored: stored.name.clone(),
        columns,
        parts: parts?,
        ranges: state.map(|s| s.parts.into_iter().map(|h| h.name).collect()),
    })
}

#[cfg(test)]
#[path = "kept_rows_tests.rs"]
mod tests;
