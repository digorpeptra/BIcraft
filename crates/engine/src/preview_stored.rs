//! Which stored rows the session's model still stands for: those of a PBIX until its next save, and those
//! of a project's `cache.abf`, which no save of BIcraft writes again. They are kept under the names
//! they were saved with; since then the session may have renamed a table or a column, given
//! a table another source, or given a name to another object, by edits, undo past a save or redo.
//! [`view`] matches the session's tables and columns with the stored model's as the save does
//! (`bicraft_pbix::structural::diff`), and [`super::store::VertipaqStore::viewed`] reads the backup that way:
//!
//! - a renamed table or column reads its own rows, whatever has its old name now;
//! - a table of another definition is loaded from its definition, as the save loads it
//!   (`crate::pbix_struct`);
//! - a calculated column whose expression follows the renames keeps its stored values. One of
//!   another expression is computed again, and so are the calculated tables and columns that read
//!   what an edit changed (`crate::recalc`).
//!
//! Which tables of a project take their rows elsewhere, and which rows are older than the model, is
//! `crate::newest_rows`'s to say.
//!
//! Role: map table column (import-mode)

use bicraft_model::NameCase;
use std::collections::HashSet;

use bicraft_model::{Column, SemanticModel, Table};
use bicraft_pbix::structural;

use crate::{Session, Source, recalc};

/// How the session's names read the backup, where they differ from the saved ones. All names are
/// lower-cased, as the store's.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub(crate) struct View {
    /// (stored, new).
    pub tables: Vec<(String, String)>,
    /// (table by its new name, stored, new).
    pub columns: Vec<(String, String, String)>,
    /// Tables of the session that are not the stored ones of that name.
    pub other_tables: Vec<String>,
    /// (table, column) of the session that are not the stored ones of that name.
    pub other_columns: Vec<(String, String)>,
    /// Tables whose rows come from their definition: new ones, those of another definition, and the
    /// calculated tables that read one of them.
    pub defined: HashSet<String>,
    /// Stored tables with a data column the backup does not have, or has as another definition gave
    /// it: read from their source when it can run.
    pub incomplete: HashSet<String>,
}

/// What [`View::over`] is told of the tables of the session (their names).
#[derive(Debug, Default)]
pub(crate) struct Given {
    /// Those whose rows are not the backup's: a later refresh gave them.
    pub elsewhere: Vec<String>,
    /// Those a query they read (a parameter) changed for, their own text the same.
    pub asked_otherwise: Vec<String>,
    /// Import tables of another query are [`View::incomplete`]: what the backup has of them is shown when the
    /// query cannot run here. Else they are [`View::defined`].
    pub keep_older: bool,
    /// Those of [`Given::keep_older`] left out of it: a later refresh read rows of theirs.
    pub read_since: Vec<String>,
}

/// The view of the session's backup; `None` when every name reads what is stored under it.
pub(super) fn view(s: &Session) -> Option<View> {
    if matches!(s.source, Some(Source::Project { .. })) {
        return crate::newest_rows::of(s)?.view.clone();
    }
    if !matches!(s.source, Some(Source::Package { .. })) {
        return None;
    }
    let saved = crate::history::saved_model(s)?;
    let v = View::of(saved.get(), s.model.as_ref()?);
    (v != View::default()).then_some(v)
}

impl View {
    /// Whether the backup reads the same under both.
    pub fn reads_as(&self, o: &View) -> bool {
        self.tables == o.tables
            && self.columns == o.columns
            && self.other_tables == o.other_tables
            && self.other_columns == o.other_columns
            && self.incomplete == o.incomplete
    }

    /// Whether something of the table of that name, lower-cased, is not read as it is stored.
    pub fn touches(&self, table: &str) -> bool {
        self.tables
            .iter()
            .any(|(stored, new)| stored == table || new == table)
            || self.columns.iter().any(|(t, ..)| t == table)
            || self.other_tables.iter().any(|t| t == table)
            || self.other_columns.iter().any(|(t, _)| t == table)
            || self.defined.contains(table)
            || self.incomplete.contains(table)
    }

    fn of(saved: &SemanticModel, now: &SemanticModel) -> View {
        View::over(saved, now, &Given::default())
    }

    /// The view of the backup of the model `saved` for the model `now`.
    pub fn over(saved: &SemanticModel, now: &SemanticModel, given: &Given) -> View {
        let mut v = View::default();
        let lower = |s: &str| s.to_lowercase();
        let mut changes = structural::diff(saved, now);
        for t in given.elsewhere.iter().chain(&given.asked_otherwise) {
            if !changes.tables_needing_data().any(|n| n == t) {
                changes.replaced_tables.push(t.clone());
            }
        }
        let stale = recalc::affected(saved, now, &changes);
        let keeping = recalc::keeping_values(saved, now, &changes);
        // the import tables of another query whose former rows may be shown
        let older: HashSet<&String> = changes
            .replaced_tables
            .iter()
            .filter(|n| given.keep_older && !given.elsewhere.contains(n) && !given.read_since.contains(n))
            .filter(|n| {
                let table = now.tables.iter().find(|t| t.name == **n);
                let then = structural::stored_table(saved, now, n);
                table.is_some_and(imported) && then.is_some_and(imported)
            })
            .collect();
        v.incomplete = older.iter().map(|n| lower(n)).collect();
        // the tables loaded from their definitions, then the calculated tables that read what changed
        v.defined = changes
            .tables_needing_data()
            .filter(|n| !older.contains(n))
            .map(|n| lower(n))
            .collect();
        v.defined.extend(stale.tables.iter().map(|n| lower(n)));
        let of = |list: &[(String, String)], t: &Table, c: &Column| {
            list.iter().any(|(x, y)| *x == t.name && *y == c.name)
        };
        for t in &now.tables {
            let table = lower(&t.name);
            if v.defined.contains(&table) {
                if saved.tables.iter().any(|o| o.name.same_name(&t.name)) {
                    v.other_tables.push(table);
                }
                continue;
            }
            let Some(o) = structural::stored_table(saved, now, &t.name) else {
                continue;
            };
            if lower(&o.name) != table {
                v.tables.push((lower(&o.name), table.clone()));
            }
            let another = older.contains(&t.name);
            for c in t.columns.iter().filter(|c| !c.is_row_number()) {
                let stored = structural::stored_column(o, t, c);
                if another {
                    // its own calculated columns are computed over the rows it shows
                    let data = |x: &&Column| c.expression.is_none() && x.expression.is_none();
                    match stored.filter(data) {
                        Some(x) if lower(&x.name) != lower(&c.name) => {
                            v.columns.push((table.clone(), lower(&x.name), lower(&c.name)));
                        }
                        Some(_) => {}
                        None if o.columns.iter().any(|x| x.name.same_name(&c.name)) => {
                            v.other_columns.push((table.clone(), lower(&c.name)));
                        }
                        None => {}
                    }
                    continue;
                }
                let key = (t.name.clone(), c.name.clone());
                let redefined = of(&changes.redefined_columns, t, c) && !keeping.contains(&key);
                let stored = if redefined && c.expression.is_none() && !from_expression(o) {
                    // read from another column of its source, or as another type
                    v.incomplete.insert(table.clone());
                    stored.filter(|x| x.expression.is_none())
                } else {
                    let computed = redefined
                        && (c.expression.is_some() || stored.is_some_and(|x| x.expression.is_some()));
                    stored.filter(|_| !computed && !of(&stale.columns, t, c))
                };
                match stored {
                    Some(x) if lower(&x.name) != lower(&c.name) => {
                        v.columns.push((table.clone(), lower(&x.name), lower(&c.name)));
                    }
                    Some(_) => {}
                    None => {
                        if c.expression.is_none() {
                            v.incomplete.insert(table.clone());
                        }
                        if o.columns.iter().any(|x| x.name.same_name(&c.name)) {
                            v.other_columns.push((table.clone(), lower(&c.name)));
                        }
                    }
                }
            }
        }
        v
    }
}

/// Whether a file whose model went from `old` to `new` still stores every row it had: each table under
/// some name, with its definition, and each of its columns, none with values the change moved.
pub(crate) fn keeps_rows(old: &SemanticModel, new: &SemanticModel) -> bool {
    let changes = structural::diff(old, new);
    changes.removed_tables.is_empty()
        && changes.replaced_tables.is_empty()
        && changes.removed_columns.is_empty()
        && recalc::affected(old, new, &changes) == recalc::Affected::default()
        && recalc::keeping_values(old, new, &changes).len() == changes.redefined_columns.len()
}

/// How many tables of `now` a file holding `saved` has no rows of, or not all their columns.
pub(crate) fn not_held(saved: &SemanticModel, now: &SemanticModel) -> usize {
    let v = View::of(saved, now);
    v.defined.len().saturating_add(v.incomplete.len())
}

/// The tables of `now`, loaded from a source and not from their own text, that a file holding `saved` has no rows of, or not all their columns.
pub(crate) fn loaded_not_held(saved: &SemanticModel, now: &SemanticModel) -> Vec<String> {
    let v = View::of(saved, now);
    let missing = |t: &&Table| {
        let name = t.name.to_lowercase();
        v.defined.contains(&name) || v.incomplete.contains(&name)
    };
    let loaded = |t: &&Table| imported(t) && !crate::storage_mode::reads_no_source(now, t);
    let tables = now.tables.iter().filter(missing).filter(loaded);
    tables.map(|t| t.name.clone()).collect()
}

/// Whether every partition of `t` is a Power Query query.
fn imported(t: &Table) -> bool {
    !t.partitions.is_empty()
        && t.partitions.iter().all(|p| {
            p.source_type.eq_ignore_ascii_case("m") || p.source_type.eq_ignore_ascii_case("policyRange")
        })
}

/// Whether `t` is a calculated table.
fn from_expression(t: &Table) -> bool {
    bicraft_dax::deps::calculated_table_expression(t).is_some()
}
