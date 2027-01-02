//! The cache between refreshes (gap G126): `model.refresh` reuses an import table's previous rows
//! when nothing they came from can have changed, instead of running its query again.
//!
//! A table is reused when, since the refresh that loaded it:
//!
//! - its definition is the same: its partitions' M text, every query and parameter they
//!   reference, its columns and the model's cultures (`refresh::table_fingerprint`);
//! - the evaluation's options are the same: data root, privacy levels, local offset, the
//!   connectors allowed;
//! - every local file and folder the query read has the same stamp (`bicraft_data::stamp`: a
//!   file's size and modification time, a folder's entries).
//!
//! A query that read anything without a stamp (a connector: web, databases; the clock:
//! `DateTime.LocalNow`, `DateTimeZone.UtcNow`, random numbers) is never reused, nor one whose
//! source is missing, and `model.refresh {full: true}` runs every query again. Nothing is kept
//! in memory between refreshes: the entries travel in the project's data snapshot as notes, next
//! to the rows they describe, and a reused table's rows are read back from that snapshot. Those of a
//! PBIX are in the session and this user's cache folder (`refresh_kept.rs`).

use std::path::{Path, PathBuf};

use bicraft_data::SourceOptions;
use bicraft_data::stamp::{SourceKind, Trace, stamp};
use bicraft_data::store::fingerprint;
use serde_json::{Value, json};

/// The snapshot note that holds one table's entry.
pub(crate) const NOTE: &str = "reuse";

/// Entries a snapshot keeps at most: its reader takes 4,096 notes, a few are the refresh's own.
pub(crate) const MAX_NOTES: usize = 4_000;
/// The longest entry a snapshot keeps (its reader takes texts up to 1 MiB): a table whose query
/// read more sources is not reused.
pub(crate) const MAX_NOTE_BYTES: usize = 512 * 1024;

/// What one table's rows were read from.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Entry {
    pub table: String,
    pub key: u64,
    pub sources: Vec<(SourceKind, PathBuf)>,
    /// What the refresh that read them said of its values ([`remarks`]): true of them as long as they stay.
    pub said: Vec<String>,
}

/// What a partition's rows depend on besides its sources' stamps: its M text, the queries and
/// parameters it references, the culture, file roots, privacy levels, local offset, limits and
/// the connectors allowed. The UTC clock is not part of it: a query that reads it is volatile.
pub(crate) fn options_text(expr: &str, o: &SourceOptions) -> String {
    // (what a step holds in memory changes no row, and follows the memory of the machine)
    let limits = bicraft_data::Limits {
        held_bytes: 0,
        ..o.limits
    };
    format!(
        "{expr}\u{1}{:?}\u{1}{:?}\u{1}{:?}\u{1}{:?}\u{1}{:?}\u{1}{:?}\u{1}{:?}\u{1}{}\u{1}{}\u{1}{:?}\u{1}{:?}",
        o.shared,
        o.culture,
        o.file_roots,
        o.privacy,
        o.clock_local_offset_minutes,
        o.local_zone,
        limits,
        o.strict_errors,
        o.stored_text,
        o.connectors.names(),
        o.currencies,
    )
}

fn key(definition: u64, options: &[String], stamps: &[(SourceKind, &Path, u64)]) -> u64 {
    let mut parts: Vec<String> = vec!["bicraft-reuse/1".into(), definition.to_string()];
    parts.extend(options.iter().cloned());
    for (kind, path, st) in stamps {
        parts.push(kind.name().into());
        parts.push(path.to_string_lossy().into_owned());
        parts.push(st.to_string());
    }
    let refs: Vec<&str> = parts.iter().map(String::as_str).collect();
    fingerprint(&refs)
}

/// What a refresh says of the values of `table` that did not read as their column's type: the load leaves
/// them blank, so a source that changed would lose them without a word.
fn unread_remark(table: &str, trace: &Trace) -> Option<String> {
    const MOST: usize = 10;
    let columns = trace.unread_columns();
    let mut said: Vec<String> = columns
        .iter()
        .take(MOST)
        .map(|(column, n)| format!("`{column}` ({n})"))
        .collect();
    if columns.len() > MOST {
        said.push(format!("{} more columns", columns.len() - MOST));
    }
    (!said.is_empty()).then(|| {
        format!(
            "table '{table}': values that do not read as their column's type are left blank, in {}: change the \
             type in the query, or replace these values there",
            said.join(", ")
        )
    })
}

/// What a load says of the numbers of `table` that a type of whole numbers rounded, which raises no error: a
/// type found from the first rows of a source loses the decimals of the later ones without a word.
fn rounded_remark(table: &str, trace: &Trace) -> Option<String> {
    let said = some_of(&trace.rounded_columns())?;
    Some(format!(
        "table '{table}': numbers with decimals are rounded to whole ones by their column's type, in {said}: \
         give the column a decimal type in the query to keep them"
    ))
}

/// What a load says of the texts of `table` read as numbers although their separators are not where thousands
/// are: `1,5` is 15 to a culture that groups with commas, without an error.
fn misgrouped_remark(table: &str, trace: &Trace) -> Option<String> {
    let said = some_of(&trace.misgrouped_columns())?;
    Some(format!(
        "table '{table}': numbers are read past separators that are not between thousands, in {said}: if these \
         are decimal separators, give the type step the culture of the source"
    ))
}

/// What a load says of the codes of `table` read as numbers: `00123` is 123, without an error, where the type found
/// from the first rows of a source met none.
fn unzeroed_remark(table: &str, trace: &Trace) -> Option<String> {
    let said = some_of(&trace.unzeroed_columns())?;
    Some(format!(
        "table '{table}': codes are read as numbers without their zeros in front, in {said}: give the column the \
         type text in the query to keep them"
    ))
}

/// What a load says of the rows of `table` that a service left out of its answers.
fn cut_remarks(table: &str, trace: &Trace) -> Vec<String> {
    let cuts = trace.cuts();
    cuts.iter()
        .map(|said| format!("table '{table}': {said}"))
        .collect()
}

/// Columns, each with one of its values; `None`: none.
fn some_of(columns: &[(String, impl std::fmt::Display)]) -> Option<String> {
    const MOST: usize = 10;
    let mut said: Vec<String> = columns
        .iter()
        .take(MOST)
        .map(|(column, x)| format!("`{column}` ({x} is one)"))
        .collect();
    if columns.len() > MOST {
        said.push(format!("{} more columns", columns.len() - MOST));
    }
    (!said.is_empty()).then(|| said.join(", "))
}

/// [`cut_remarks`], [`unread_remark`], [`rounded_remark`], [`misgrouped_remark`] and [`unzeroed_remark`].
pub(crate) fn remarks(table: &str, trace: &Trace) -> impl Iterator<Item = String> {
    cut_remarks(table, trace)
        .into_iter()
        .chain(unread_remark(table, trace))
        .chain(rounded_remark(table, trace))
        .chain(misgrouped_remark(table, trace))
        .chain(unzeroed_remark(table, trace))
}

/// What a refresh says of `table` when its query answers with the columns and no row where the last one had
/// `before`: every figure over it is blank from now on, which a source that has not been filled yet does too.
pub(crate) fn emptied_remark(table: &str, before: usize, now: usize) -> Option<String> {
    (before > 0 && now == 0).then(|| {
        format!(
            "table '{table}': its source has the columns and no row, so the table is empty now; it had {before} \
             rows before this refresh"
        )
    })
}

impl Entry {
    /// The entry of a table just loaded, from what its evaluation read: `None` when it read
    /// anything without a stamp or a source it could not stamp.
    pub(crate) fn recorded(table: &str, definition: u64, options: &[String], trace: &Trace) -> Option<Self> {
        if trace.is_volatile() {
            return None;
        }
        let read = trace.sources();
        let mut stamps = Vec::with_capacity(read.len());
        for (kind, path, st) in &read {
            stamps.push((*kind, path.as_path(), (*st)?));
        }
        Some(Self {
            table: table.to_string(),
            key: key(definition, options, &stamps),
            sources: read.into_iter().map(|(k, p, _)| (k, p)).collect(),
            said: remarks(table, trace).collect(),
        })
    }

    /// Whether the table's rows would come back the same: the same definition and options, and
    /// every source has the stamp it had.
    pub(crate) fn current(&self, definition: u64, options: &[String]) -> bool {
        let mut stamps = Vec::with_capacity(self.sources.len());
        for (kind, path) in &self.sources {
            let Some(st) = stamp(*kind, path) else {
                return false;
            };
            stamps.push((*kind, path.as_path(), st));
        }
        key(definition, options, &stamps) == self.key
    }

    /// The snapshot note holding the entry.
    pub(crate) fn note(&self) -> (String, String) {
        let sources: Vec<Value> = self
            .sources
            .iter()
            .map(|(k, p)| json!([k.name(), p.to_string_lossy()]))
            .collect();
        let mut v = json!({"table": self.table, "key": format!("{:016x}", self.key), "sources": sources});
        if let Some(o) = v.as_object_mut().filter(|_| !self.said.is_empty()) {
            o.insert("said".into(), json!(self.said));
        }
        (NOTE.to_string(), v.to_string())
    }

    /// The entry a snapshot note holds; `None` for another note or one that does not parse.
    pub(crate) fn from_note(name: &str, value: &str) -> Option<Self> {
        if name != NOTE {
            return None;
        }
        let v: Value = serde_json::from_str(value).ok()?;
        let table = v.get("table")?.as_str()?.to_string();
        let key = u64::from_str_radix(v.get("key")?.as_str()?, 16).ok()?;
        let mut sources = Vec::new();
        for s in v.get("sources")?.as_array()? {
            let kind = SourceKind::from_name(s.get(0)?.as_str()?)?;
            sources.push((kind, PathBuf::from(s.get(1)?.as_str()?)));
        }
        let said = v.get("said").and_then(Value::as_array).into_iter().flatten();
        let said = said.filter_map(|s| s.as_str().map(str::to_string)).collect();
        Some(Self {
            table,
            key,
            sources,
            said,
        })
    }
}

/// What the last refresh of a PBIX read: its entries, valid while the file keeps the stamp it
/// had once written (a few paths a table; `refresh_kept.rs` keeps them for the next session).
#[derive(Debug, Clone)]
pub(crate) struct PbixReuse {
    pub path: PathBuf,
    pub file: u64,
    pub entries: Vec<Entry>,
}

impl PbixReuse {
    /// The entries, when `path` is the file they describe and it was not written since.
    pub(crate) fn valid_for(&self, path: &Path) -> Option<&[Entry]> {
        (self.path == path && stamp(SourceKind::File, path) == Some(self.file))
            .then_some(self.entries.as_slice())
    }
}

/// The entries among a snapshot's notes.
pub(crate) fn entries(notes: &[(String, String)]) -> Vec<Entry> {
    notes.iter().filter_map(|(n, v)| Entry::from_note(n, v)).collect()
}

#[cfg(test)]
#[path = "refresh_cache_tests.rs"]
mod tests;
