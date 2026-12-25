//! `view.set_direct_query`: lets the session query DirectQuery tables' sources live (G10, first
//! lot; BIcraft's own design, docs/formats/model-objects.md "Storage mode").
//!
//! A DirectQuery table stores no rows. When the session allows the connector family its query
//! calls (the same names as `model.refresh`'s `allow_connectors`), visuals and `dax.evaluate`
//! read it from its source: the table's M query runs through BIcraft's Power Query evaluator with
//! that connector, the model's columns selected and, for a visual, the filters it can send
//! folded into the source query; the rows are kept for the session (`preview_dq.rs`) and DAX is
//! evaluated over them as over imported rows. Nothing is written into the saved file. Without the
//! connector allowed, the table stays "not evaluated: DirectQuery", as before.

use serde_json::{Value, json};

use crate::Session;
use crate::params::allow;

/// Rows a DirectQuery table may bring back by default, and at most.
pub(crate) const DEFAULT_MAX_ROWS: usize = 1_000_000;
pub(crate) const MAX_MAX_ROWS: usize = 50_000_000;

/// The session's DirectQuery settings (never saved or journaled).
#[derive(Debug, Clone, Default, Hash)]
pub(crate) struct Settings {
    /// The connector families DirectQuery tables may query (lower-cased, in
    /// [`crate::refresh::CONNECTORS`] order). Empty: none.
    pub allow: Vec<String>,
    /// Most rows one source query may return (0: [`DEFAULT_MAX_ROWS`]).
    pub max_rows: usize,
    /// Bumped by every change and by `model.refresh`: the rows kept from the sources are read
    /// again.
    pub epoch: u64,
    /// Visuals read the tables' rows even when their source could group them
    /// (`preview_dq_agg.rs`): tests compare both paths with it.
    pub rows_only: bool,
    /// A visual's one dimension is joined at the source, not read whole beside the fact's groups
    /// (`preview_dq_agg.rs`): tests check the join with it.
    pub joined: bool,
    /// A top N filter is asked of the source however few values its column has
    /// (`preview_dq_having.rs`): tests check the query with it.
    pub sent: bool,
    /// Visuals read every column of the tables' rows, not only those they may need
    /// (`preview_dq.rs`, G141): tests compare both with it.
    pub every_column: bool,
}

impl Settings {
    pub(crate) fn max_rows(&self) -> usize {
        if self.max_rows == 0 {
            DEFAULT_MAX_ROWS
        } else {
            self.max_rows
        }
    }

    /// The rows kept from the sources are stale (a refresh): they are read again.
    pub(crate) fn invalidate(&mut self) {
        self.epoch = self.epoch.wrapping_add(1);
    }
}

/// `view.set_direct_query {allow_connectors, max_rows?}`.
pub(crate) fn view_set_direct_query(s: &mut Session, p: &Value) -> Result<Value, String> {
    allow(p, &["allow_connectors", "max_rows"])?;
    if p.get("allow_connectors").is_none_or(Value::is_null) {
        return Err(
            "`allow_connectors` is required: the connector families DirectQuery tables may query \
             (e.g. [\"sqlserver\"]), or [] to stop querying sources"
                .into(),
        );
    }
    let given = crate::refresh::string_list(p, "allow_connectors")?.unwrap_or_default();
    let mut wanted: Vec<String> = Vec::new();
    for name in &given {
        let lower = name.trim().to_ascii_lowercase();
        if !crate::refresh::CONNECTORS.contains(&lower.as_str()) {
            return Err(format!(
                "unknown connector `{name}` in allow_connectors (bicraft runs: {})",
                crate::refresh::CONNECTORS.join(", ")
            ));
        }
        if !wanted.contains(&lower) {
            wanted.push(lower);
        }
    }
    let ordered: Vec<String> = crate::refresh::CONNECTORS
        .iter()
        .filter(|c| wanted.iter().any(|w| w == *c))
        .map(|c| (*c).to_string())
        .collect();
    let max_rows = match p.get("max_rows") {
        None | Some(Value::Null) => s.direct_query.max_rows(),
        Some(v) => v
            .as_u64()
            .and_then(|n| usize::try_from(n).ok())
            .filter(|n| (1..=MAX_MAX_ROWS).contains(n))
            .ok_or_else(|| format!("`max_rows` must be a whole number from 1 to {MAX_MAX_ROWS}"))?,
    };
    if !ordered.is_empty() {
        crate::sandbox::require_network(s, "DirectQuery evaluation")?;
    }
    s.direct_query.allow = ordered;
    s.direct_query.max_rows = max_rows;
    s.direct_query.invalidate();
    s.preview.dq_clear();
    Ok(json!({
        "allow_connectors": s.direct_query.allow,
        "max_rows": max_rows,
        "tables": tables(s),
    }))
}

/// Every DirectQuery table of the model, with the connectors its query calls and whether the
/// session can query it now (`reason` when not).
fn tables(s: &Session) -> Vec<Value> {
    let Some(m) = s.model.as_ref() else {
        return Vec::new();
    };
    m.tables
        .iter()
        .filter(|t| crate::storage_mode::is_direct_query(m, t))
        .map(|t| {
            let expr = source_query(t).unwrap_or_default();
            let needed = crate::query_folding::needed_connectors(s, &expr);
            match runnable(s, t) {
                Ok(()) => json!({"table": t.name, "connectors": needed, "queried": true}),
                Err(reason) => {
                    json!({"table": t.name, "connectors": needed, "queried": false, "reason": reason})
                }
            }
        })
        .collect()
}

/// The M query that reads table `t`'s rows: its partition's, or with several partitions their
/// queries combined (`Table.Combine({…})`, a `UNION ALL` when they fold at one source); `None`
/// when a partition has no query.
pub(crate) fn source_query(t: &bicraft_model::Table) -> Option<String> {
    let mut queries: Vec<&str> = Vec::with_capacity(t.partitions.len());
    for p in &t.partitions {
        queries.push(p.expression.as_deref()?);
    }
    match queries.as_slice() {
        [] => None,
        [one] => Some((*one).to_string()),
        many => {
            let items: Vec<String> = many.iter().map(|q| format!("(\n{q}\n)")).collect();
            Some(format!("Table.Combine({{\n{}\n}})", items.join(",\n")))
        }
    }
}

/// Whether the session may query DirectQuery table `t`'s source now; `Err`: why not.
pub(crate) fn runnable(s: &Session, t: &bicraft_model::Table) -> Result<(), String> {
    if t.partitions.is_empty() {
        return Err("it has no partition".into());
    }
    if let Some(part) = t
        .partitions
        .iter()
        .find(|p| !p.source_type.eq_ignore_ascii_case("m"))
    {
        return Err(format!(
            "its partition's source is `{}`, not a Power Query query",
            part.source_type
        ));
    }
    let expr = source_query(t).unwrap_or_default();
    let needed = crate::query_folding::needed_connectors(s, &expr);
    if needed.is_empty() {
        return Err("its query calls no connector BIcraft runs".into());
    }
    let missing: Vec<&str> = needed
        .iter()
        .copied()
        .filter(|f| !s.direct_query.allow.iter().any(|a| a == f))
        .collect();
    if !missing.is_empty() {
        return Err(format!(
            "querying the source live needs the connector allowed: view.set_direct_query \
             {{allow_connectors: [{}]}}",
            missing
                .iter()
                .map(|f| format!("\"{f}\""))
                .collect::<Vec<_>>()
                .join(", ")
        ));
    }
    Ok(())
}

#[cfg(test)]
#[path = "direct_query_tests.rs"]
mod tests;

#[cfg(test)]
#[path = "direct_query_agg_tests.rs"]
pub(crate) mod agg_tests;
