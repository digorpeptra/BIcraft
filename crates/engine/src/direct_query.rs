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

use std::time::Duration;

use serde_json::{Value, json};

use crate::Session;
use crate::params::allow;

/// Rows a DirectQuery table may bring back by default, and at most.
pub(crate) const DEFAULT_MAX_ROWS: usize = 1_000_000;
pub(crate) const MAX_MAX_ROWS: usize = 50_000_000;
/// The longest age of the rows kept that can be asked for, in seconds.
const MAX_MAX_AGE: u64 = crate::live_refresh::MAX_SECONDS;
/// How long the error of a source that the network failed is told before the source is asked again: a network that is down makes
/// whoever asks wait each time.
pub(crate) const RETRY: Duration = Duration::from_secs(if cfg!(test) { 1 } else { 30 });

/// The session's DirectQuery settings (never saved or journaled).
#[derive(Debug, Clone, Default, Hash)]
pub(crate) struct Settings {
    /// The connector families DirectQuery tables may query (lower-cased, in
    /// [`crate::refresh::CONNECTORS`] order). Empty: none.
    pub allow: Vec<String>,
    /// Most rows one source query may return (0: [`DEFAULT_MAX_ROWS`]).
    pub max_rows: usize,
    /// What the command said of Databricks' large results through cloud storage (`None`: the workspace's
    /// own setting, [`crate::cloud_tokens`]).
    pub links: Option<bool>,
    /// Bumped by every change, by `model.refresh` and by the settings of the sources
    /// ([`changes_sources`]): the rows kept from the sources are read again.
    pub epoch: u64,
    /// Oldest the rows kept may be when something is asked, in seconds (0: until a refresh; `None`: as the report says,
    /// [`crate::live_refresh`]).
    pub max_age: Option<u64>,
    /// How many times sources that failed were left to be asked again ([`renew`]).
    pub retries: u64,
    /// The sign-ins that had ended when the rows were last dropped ([`crate::signin::SignIns::ended`]).
    pub signed_in: u64,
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
    /// Rows are read one by one, never grouped and counted (`preview_dq_counted.rs`): tests compare both with it.
    pub every_row: bool,
    /// Rows are grouped and counted however few they are, or however few are alike: tests check them with it.
    pub counted: bool,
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

/// What of the values kept from the sources is to be read again.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Due {
    Nothing,
    /// What the sources that failed did not tell.
    Failures,
    All,
}

/// How long the values kept from the sources still hold: until they are as old as the session or the report lets them be, or
/// as `every`, how often the page shown asks again; until a source that failed is asked again; no more once a sign-in ended. `None`:
/// until a refresh.
pub(crate) fn holds(s: &Session, every: Option<Duration>) -> Option<Duration> {
    if s.direct_query.allow.is_empty() {
        return None;
    }
    if s.sign_ins.ended() != s.direct_query.signed_in {
        return Some(Duration::ZERO);
    }
    let retry = s.preview.dq_retry_in();
    // (a source that does not answer makes each visual wait: a page does not ask it at each of its intervals)
    let every = every.filter(|_| retry.is_none());
    let most = [max_age(s), every].into_iter().flatten().min();
    let age = most.and_then(|most| s.preview.dq_old_in(most));
    [retry, age].into_iter().flatten().min()
}

/// The oldest the values may be: as the session was told, else as the report says.
fn max_age(s: &Session) -> Option<Duration> {
    let told = match s.direct_query.max_age {
        Some(n) => Some(n),
        None => s.report.as_ref().and_then(crate::live_refresh::of_report),
    };
    told.filter(|n| *n > 0).map(Duration::from_secs)
}

/// What [`holds`] says is over.
pub(crate) fn due(s: &Session, every: Option<Duration>) -> Due {
    if holds(s, every) != Some(Duration::ZERO) {
        return Due::Nothing;
    }
    let failures = s.preview.dq_retry_in() == Some(Duration::ZERO);
    let old = max_age(s).and_then(|most| s.preview.dq_old_in(most)) == Some(Duration::ZERO);
    if failures && !old && s.sign_ins.ended() == s.direct_query.signed_in {
        Due::Failures
    } else {
        Due::All
    }
}

/// Drops what is `due`: the next question reads it again.
pub(crate) fn renew(s: &mut Session, due: Due) {
    match due {
        Due::Nothing => {}
        Due::Failures => {
            s.direct_query.retries = s.direct_query.retries.wrapping_add(1);
            s.preview.dq_forget_failures();
        }
        Due::All => read_again(s),
    }
}

/// Nothing kept from the sources is shown any more.
pub(crate) fn read_again(s: &mut Session) {
    s.direct_query.signed_in = s.sign_ins.ended();
    s.direct_query.invalidate();
    s.preview.dq_clear();
}

/// How long the error of a source is told before the source is asked again, for one that answered nothing for `took`, the
/// network having failed it or not; `None`: until a refresh (it refused, and would again).
pub(crate) fn retry_after(network: bool, took: Duration, most: Duration) -> Option<Duration> {
    if took >= most {
        // (as long as it was given: a statement too heavy for its source is not sent to it again and again)
        Some(most)
    } else {
        network.then_some(RETRY)
    }
}

/// Whether the command `id` changes how the sources are read: as whom, through what, or how their data
/// may be combined. It counts as a refresh, as a change of a query does: another account may see other rows.
pub(crate) fn changes_sources(id: &str, p: &Value) -> bool {
    match id {
        "source.credentials" | "source.sign_in" | "source.sign_out" | "source.privacy"
        | "source.firewall" => true,
        // (without a setting, it tells the proxy in use)
        "source.proxy" => p.as_object().is_some_and(|o| o.values().any(|v| !v.is_null())),
        _ => false,
    }
}

/// `view.set_direct_query {allow_connectors, max_rows?, max_age_seconds?}`.
pub(crate) fn view_set_direct_query(s: &mut Session, p: &Value) -> Result<Value, String> {
    allow(
        p,
        &[
            "allow_connectors",
            "max_rows",
            "max_age_seconds",
            "external_links",
        ],
    )?;
    let links = crate::params::opt_bool(p, "external_links")?;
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
    let max_age = match p.get("max_age_seconds") {
        None | Some(Value::Null) => s.direct_query.max_age,
        Some(v) => v
            .as_u64()
            .filter(|n| *n <= MAX_MAX_AGE)
            .map(Some)
            .ok_or_else(|| format!("`max_age_seconds` must be a whole number from 0 to {MAX_MAX_AGE}"))?,
    };
    if !ordered.is_empty() {
        crate::sandbox::require_network(s, "DirectQuery evaluation")?;
    }
    s.direct_query.allow = ordered;
    s.direct_query.max_rows = max_rows;
    s.direct_query.links = links;
    s.direct_query.max_age = max_age;
    read_again(s);
    Ok(json!({
        "allow_connectors": s.direct_query.allow,
        "max_rows": max_rows,
        "max_age_seconds": max_age_told(s),
        "tables": tables(s),
    }))
}

/// [`max_age`] in seconds, 0 for none.
fn max_age_told(s: &Session) -> u64 {
    max_age(s).map_or(0, |d| d.as_secs())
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
