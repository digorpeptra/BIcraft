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
    pub unread: HashMap<String, String>,
}

/// The windows pages `pages` of snapshot `snap` are drawn with under reader state `view`, the
/// visuals scrolled to `scroll`. A visual whose window is refused keeps the snapshot's rows and
/// says so (`unread`), as in the app; a visual name found on two of the pages keeps the snapshot's
/// rows too (the renderer takes windows by visual name).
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
    let read = |page: &str, visual: &str, offset: usize| -> Result<Value, String> {
        let p = json!({"page": page, "visual": visual, "offset": offset, "limit": further::WINDOW});
        let mut r = crate::visual_rows::rows_in(s, view, &p)?;
        let d = r.get_mut("data").map(Value::take).unwrap_or_default();
        if d.get("status").and_then(Value::as_str) == Some("ok") {
            return Ok(d);
        }
        let why = d.get("reason").and_then(Value::as_str);
        Err(why.unwrap_or("the rows could not be read").to_string())
    };
    for (page, name, reads) in wanted {
        if seen.get(&name).copied().unwrap_or(0) > 1 {
            let why = "two visuals of the pages drawn have this name";
            out.unread.insert(name, why.into());
            continue;
        }
        let mut first = scroll.get(&name).copied().unwrap_or(0);
        let Some(mut offset) = reads.window_from(first) else {
            // the snapshot's rows hold those in view; the scroll range spans the whole result
            out.read_further.insert(name);
            continue;
        };
        let (_, in_view) = reads.reach();
        // from a little above the first in view, as the app reads it; from the first itself
        // when that window cannot hold the items in view
        let mut got = read(&page, &name, offset);
        // scrolled past the last row read: the window that ends on it
        if let Ok(d) = &got
            && further::within(d, first) < first
        {
            first = further::within(d, first);
            offset = reads.window_from(first).unwrap_or(0);
            got = read(&page, &name, offset);
        }
        let got = match got {
            Ok(d) if offset != first && !further::covers(&d, offset, first, in_view) => {
                read(&page, &name, first).or(Ok(d))
            }
            got => got,
        };
        match got {
            Ok(d) => {
                out.read_further.insert(name.clone());
                out.windows.insert(name, Arc::new(d));
            }
            Err(why) => {
                out.unread.insert(name, why);
            }
        }
    }
    out
}
