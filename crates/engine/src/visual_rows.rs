//! `visual.rows`: a window of a visual's rows past those the snapshot gives (#35). The snapshot
//! carries a visual's first rows (`SnapshotLimits::data_rows_per_visual`); as the reader scrolls
//! a table past them, the app reads the rows around its scroll position from here, a window at a
//! time, and keeps a bounded number of them (`crates/ui/src/visual_rows.rs`).
//! Role: load row visual

use serde_json::{Value, json};

use crate::Session;
use crate::params::allow;

/// Most rows one window holds (the snapshot's rows of a visual).
pub(crate) const MAX_WINDOW: usize = 1_000;
/// Largest offset taken: the storage engine's row limit (`preview::STORAGE_TABLE_ROWS`).
pub(crate) const MAX_OFFSET: usize = 2_000_000_000;

/// A whole number `key` from `min` to `max`, `default` when absent.
fn count(p: &Value, key: &str, default: usize, min: usize, max: usize) -> Result<usize, String> {
    match p.get(key) {
        None | Some(Value::Null) => Ok(default),
        Some(v) => v
            .as_u64()
            .and_then(|n| usize::try_from(n).ok())
            .filter(|n| (min..=max).contains(n))
            .ok_or_else(|| format!("`{key}` must be a whole number from {min} to {max}")),
    }
}

/// `visual.rows {page, visual, offset?, limit?}`: the visual's `data` as the snapshot gives it,
/// its rows from `offset` (`data.offset`), under the reader's state (slicer selections,
/// cross-filters) as the visual shows it.
pub(crate) fn visual_rows(s: &Session, p: &Value) -> Result<Value, String> {
    allow(p, &["page", "visual", "offset", "limit"])?;
    let offset = count(p, "offset", 0, 0, MAX_OFFSET)?;
    let limit = count(p, "limit", MAX_WINDOW, 1, MAX_WINDOW)?;
    let base = s
        .report
        .as_ref()
        .ok_or("no report is open (file.open a PBIX, PBIT or PBIP with a report)")?;
    if s.model.is_none() {
        return Err("the session has no model: the visual has no rows to read".into());
    }
    // the reader's View as, and its state, as the snapshot evaluates the visual
    let _view_as = crate::call_scope::view_as(s.interactions.view_as().cloned());
    let effective = crate::interact::effective_shown(s, &s.interactions, base);
    let report = effective.as_ref().map_or(base, |e| &e.data);
    let (page, v) = crate::interact::find_visual(report, p)?;
    let mut data = crate::preview::visual_window(s, report, page, v, offset, limit);
    if let Some(o) = data.as_object_mut() {
        o.insert("offset".into(), json!(offset));
    }
    Ok(json!({
        "page": page.name,
        "visual": v.name,
        "offset": offset,
        "limit": limit,
        "data": data,
    }))
}
