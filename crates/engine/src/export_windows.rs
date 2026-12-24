//! The windows an exported page draws its visuals from (#35): a page exported (`report.render`,
//! `report.export_pdf`, a viewer's PNG or PDF) is drawn as the app draws it on screen. Each
//! visual whose result has more rows than the snapshot gives (`bicraft_render::further`, the
//! app's rule) reads the window the app reads at the reader's scroll position (`scroll`, the
//! first item shown; the first item when absent) through `visual.rows`, from the same whole
//! result kept for the app's windows: a table's scroll bar spans its whole result, a chart's its
//! every category, a chart over a continuous axis draws its whole range reduced, small
//! multiples and a matrix's body rows are drawn from where the reader scrolled.
//! Role: export row visual page

use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use serde_json::{Value, json};

use crate::Session;
use bicraft_render::further;

/// Most visuals a `scroll` parameter names.
const MAX_SCROLLED: usize = 10_000;

/// The reader's scroll positions `scroll` of an export's params: `{visual name: first item
/// shown}` (a table's or matrix's body row, a chart's category or step, a slicer's item, a small
/// multiple; a grid's first column under `bicraft_render::hits::across_key`, a legend's first entry
/// under `legend_key`), as the app keeps them. Empty when absent.
pub(crate) fn scroll_param(p: &Value) -> Result<HashMap<String, usize>, String> {
    let bad = || {
        format!(
            "`scroll` must be an object of at most {MAX_SCROLLED} visual names, each with the first item shown (a whole number from 0 to {})",
            crate::visual_rows::MAX_OFFSET
        )
    };
    match p.get("scroll") {
        None | Some(Value::Null) => Ok(HashMap::new()),
        Some(Value::Object(m)) if m.len() <= MAX_SCROLLED => m
            .iter()
            .map(|(k, v)| {
                v.as_u64()
                    .and_then(|n| usize::try_from(n).ok())
                    .filter(|n| *n <= crate::visual_rows::MAX_OFFSET)
                    .map(|n| (k.clone(), n))
                    .ok_or_else(bad)
            })
            .collect(),
        Some(_) => Err(bad()),
    }
}

/// What the renderer takes for the rows read past the snapshot's
/// (`RenderOptions::read_further`, `windows`).
#[derive(Debug, Default)]
pub(crate) struct Drawn {
    pub read_further: HashSet<String>,
    pub windows: HashMap<String, Arc<Value>>,
}

/// The windows pages `pages` of snapshot `snap` are drawn with under reader state `view`, the
/// visuals scrolled to `scroll`. A visual whose window is refused keeps the snapshot's rows, as
/// in the app; a visual name found on two of the pages keeps the snapshot's rows too (the
/// renderer takes windows by visual name).
pub(crate) fn windows(
    s: &Session,
    view: &crate::Interactions,
    snap: &Value,
    pages: &[usize],
    scroll: &HashMap<String, usize>,
) -> Drawn {
    let all = snap.pointer("/report/pages").and_then(Value::as_array);
    let mut seen: HashMap<String, usize> = HashMap::new();
    let mut wanted: Vec<(String, String, further::Further)> = Vec::new();
    for page in pages.iter().filter_map(|i| all.and_then(|a| a.get(*i))) {
        let page_name = page.get("name").and_then(Value::as_str).unwrap_or("");
        for v in page
            .get("visuals")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
        {
            let name = v.get("name").and_then(Value::as_str).unwrap_or("");
            if name.is_empty() {
                continue;
            }
            let n = seen.entry(name.to_string()).or_insert(0);
            *n = n.saturating_add(1);
            if let Some(reads) = further::further(v) {
                wanted.push((page_name.to_string(), name.to_string(), reads));
            }
        }
    }
    let mut out = Drawn::default();
    let read = |page: &str, visual: &str, offset: usize| -> Option<Value> {
        let p = json!({"page": page, "visual": visual, "offset": offset, "limit": further::WINDOW});
        let r = crate::visual_rows::rows_in(s, view, &p).ok()?;
        let d = r.get("data")?;
        (d.get("status").and_then(Value::as_str) == Some("ok")).then(|| d.clone())
    };
    for (page, name, reads) in wanted {
        if seen.get(&name).copied().unwrap_or(0) > 1 {
            continue;
        }
        let first = scroll.get(&name).copied().unwrap_or(0);
        let Some(offset) = reads.window_from(first) else {
            // the snapshot's rows hold those in view; the scroll range spans the whole result
            out.read_further.insert(name);
            continue;
        };
        let (_, in_view) = reads.reach();
        // from a little above the first in view, as the app reads it; from the first itself
        // when that window cannot hold the items in view
        let got = match read(&page, &name, offset) {
            Some(d) if offset != first && !further::covers(&d, offset, first, in_view) => {
                read(&page, &name, first).or(Some(d))
            }
            got => got,
        };
        if let Some(d) = got {
            out.read_further.insert(name.clone());
            out.windows.insert(name, Arc::new(d));
        }
    }
    out
}
