//! A table's rows past those the snapshot gives (#35). The snapshot carries a visual's first
//! rows (1,000); a table whose result has more scrolls through all of them: its scroll bar spans
//! the whole result (`data.total_rows`), and when the reader scrolls past the rows the app
//! holds, the app reads the rows around the scroll position from the engine (`visual.rows`, a
//! window of [`WINDOW`] rows from a little above the first row in view), which the renderer
//! draws instead of the snapshot's (`bicraft_render::RenderOptions::windows`); the rows not
//! there yet are blank until they come. The app keeps one window per table of the page shown,
//! so the rows it holds stay bounded however far the reader scrolls; a window is dropped when
//! the visual's data in the snapshot changes (a filter, a sort, an edit) or its page is left.
//! The table's total row is the whole result's (the engine evaluates it in every window).
//! Role: load row visual (ui)

use std::collections::{HashMap, HashSet};
use std::hash::{Hash, Hasher};
use std::sync::Arc;

use serde_json::{Value, json};

use crate::App;
use crate::actions::Call;
use crate::app::Then;

/// The command that reads a window of a visual's rows.
pub const COMMAND: &str = "visual.rows";
/// Rows one window holds (the engine's cap, the snapshot's rows of a visual).
pub const WINDOW: usize = 1_000;
/// Rows read above the first row in view, so a scroll back up stays within the window.
const ABOVE: usize = 200;
/// Most rows a table shows at once (`grid_table`'s cap), the rows a window must hold from the
/// first one in view.
const IN_VIEW: usize = 201;

/// A window of a table's rows: where it starts in the whole result, its `data` as `visual.rows`
/// gives it, and the visual's snapshot data it was read for ([`stamp`]).
#[derive(Debug, Clone)]
struct Held {
    offset: usize,
    rows: usize,
    data: Arc<Value>,
    stamp: u64,
}

/// What an answer of `visual.rows` is for ([`Then::Rows`]): the visual, the window's offset and
/// the visual's snapshot data it was asked for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Step {
    pub visual: String,
    pub offset: usize,
    pub stamp: u64,
}

/// The rows read past the snapshot's, per table of the page shown (the app's view state).
#[derive(Debug, Default)]
pub struct Rows {
    /// The page these windows are of.
    page: usize,
    /// The snapshot (its `seq`) and page whose tables [`Rows::tables`] lists, the page's name
    /// and its tables with rows past the snapshot's: read once per snapshot.
    seen: Option<(u64, usize)>,
    page_name: String,
    tables: Vec<Table>,
    held: HashMap<String, Held>,
    /// The window asked for, per visual: one request in flight per visual.
    pending: HashMap<String, Step>,
    /// The visuals whose rows past the snapshot's could not be read (why): not asked again until
    /// their data changes.
    refused: HashMap<String, (u64, String)>,
}

/// The renderer's view of the rows read further: the tables whose scroll range spans their whole
/// result, their windows, and a key of both for the page cache.
#[derive(Debug, Clone, Default)]
pub struct Further {
    pub visuals: HashSet<String>,
    pub windows: HashMap<String, Arc<Value>>,
    pub key: u64,
}

impl Rows {
    /// Rows held in windows, every table together.
    pub fn held_rows(&self) -> usize {
        self.held.values().map(|h| h.rows).sum()
    }

    /// The first row of visual `visual`'s window in the whole result, if it has one.
    pub fn window_of(&self, visual: &str) -> Option<usize> {
        self.held.get(visual).map(|h| h.offset)
    }

    /// The visuals whose rows could not be read further, with why.
    pub fn refused(&self, visual: &str) -> Option<&str> {
        self.refused.get(visual).map(|(_, why)| why.as_str())
    }
}

/// A table of the page that has rows past those the snapshot gives: its name, its rows in the
/// snapshot and its data's stamp.
#[derive(Debug, Clone)]
struct Table {
    name: String,
    given: usize,
    stamp: u64,
}

/// What identifies visual data `d`: the window read for it is dropped when it changes.
fn stamp(d: &Value) -> u64 {
    let mut h = std::collections::hash_map::DefaultHasher::new();
    d.to_string().hash(&mut h);
    h.finish()
}

/// The tables of page `page` of `snap` whose results have more rows than the snapshot gives.
fn tables(snap: &Value, page: usize) -> (String, Vec<Table>) {
    let Some(p) = snap
        .pointer("/report/pages")
        .and_then(Value::as_array)
        .and_then(|a| a.get(page))
    else {
        return (String::new(), Vec::new());
    };
    let name = p.get("name").and_then(Value::as_str).unwrap_or("").to_string();
    let list = p
        .get("visuals")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter(|v| v.get("type").and_then(Value::as_str) == Some("tableEx"))
        .filter_map(|v| {
            let d = v.get("data")?;
            if d.get("status").and_then(Value::as_str) != Some("ok") {
                return None;
            }
            let given = d.get("rows").and_then(Value::as_array).map_or(0, Vec::len);
            let all = d
                .get("total_rows")
                .and_then(Value::as_u64)
                .and_then(|n| usize::try_from(n).ok())?;
            (all > given).then(|| Table {
                name: v.get("name").and_then(Value::as_str).unwrap_or("").to_string(),
                given,
                stamp: stamp(d),
            })
        })
        .filter(|t| !t.name.is_empty())
        .collect();
    (name, list)
}

/// Before page `page` is drawn: drops the windows of other pages and of data that changed, and
/// asks for the window of each table scrolled past the rows held. Returns what the renderer
/// takes.
pub fn update(app: &mut App, page: usize) -> Further {
    let Some((seq, snap)) = app.loaded.as_ref().map(|l| (l.seq, Arc::clone(&l.snap))) else {
        return Further::default();
    };
    if app.rows.page != page {
        app.rows = Rows {
            page,
            ..Rows::default()
        };
    }
    if app.rows.seen != Some((seq, page)) {
        let (name, list) = tables(&snap, page);
        app.rows.seen = Some((seq, page));
        app.rows.page_name = name;
        app.rows.tables = list;
    }
    let page_name = app.rows.page_name.clone();
    let list = app.rows.tables.clone();
    // windows of tables gone or whose data changed go
    let stamps: HashMap<&str, u64> = list.iter().map(|t| (t.name.as_str(), t.stamp)).collect();
    let current = |name: &str, stamp: u64| stamps.get(name) == Some(&stamp);
    app.rows.held.retain(|name, h| current(name, h.stamp));
    app.rows.pending.retain(|name, s| current(name, s.stamp));
    app.rows.refused.retain(|name, (s, _)| current(name, *s));
    let mut out = Further::default();
    for t in &list {
        if app.rows.refused.contains_key(&t.name) {
            continue;
        }
        out.visuals.insert(t.name.clone());
        let first = app.scroll.get(&t.name).copied().unwrap_or(0);
        let want_end = first.saturating_add(IN_VIEW);
        // in the snapshot's rows: no window
        if want_end <= t.given {
            app.rows.held.remove(&t.name);
            continue;
        }
        let covered = app
            .rows
            .held
            .get(&t.name)
            .is_some_and(|h| h.offset <= first && want_end <= h.offset.saturating_add(h.rows.max(1)));
        // a window that ends the result covers whatever follows it
        let at_end = app.rows.held.get(&t.name).is_some_and(|h| {
            h.offset <= first
                && h.data
                    .get("truncated")
                    .and_then(Value::as_bool)
                    .is_some_and(|more| !more)
        });
        if covered || at_end || app.rows.pending.contains_key(&t.name) {
            continue;
        }
        let offset = first.saturating_sub(ABOVE);
        let step = Step {
            visual: t.name.clone(),
            offset,
            stamp: t.stamp,
        };
        let call = Call {
            id: COMMAND,
            params: json!({"page": page_name, "visual": t.name, "offset": offset, "limit": WINDOW}),
        };
        if app.run(call, Then::Rows(step.clone())) {
            app.rows.pending.insert(t.name.clone(), step);
        }
    }
    let mut keys: Vec<(&String, usize, u64)> = app
        .rows
        .held
        .iter()
        .filter(|(n, _)| out.visuals.contains(*n))
        .map(|(n, h)| (n, h.offset, h.stamp))
        .collect();
    keys.sort();
    let mut names: Vec<&String> = out.visuals.iter().collect();
    names.sort();
    let mut h = std::collections::hash_map::DefaultHasher::new();
    keys.hash(&mut h);
    names.hash(&mut h);
    out.key = if names.is_empty() { 0 } else { h.finish() | 1 };
    out.windows = app
        .rows
        .held
        .iter()
        .filter(|(n, _)| out.visuals.contains(*n))
        .map(|(n, h)| (n.clone(), Arc::clone(&h.data)))
        .collect();
    out
}

/// The answer of `visual.rows` for `step`: the visual's window, or why its rows past the
/// snapshot's cannot be read (said in the status bar, and the table scrolls through the rows
/// given only).
pub fn answer(app: &mut App, step: Step, r: Result<Value, String>) {
    if app.rows.pending.get(&step.visual) == Some(&step) {
        app.rows.pending.remove(&step.visual);
    } else {
        // asked for data that has changed since, or for another page
        return;
    }
    let refused = match r {
        Ok(v) => match v.get("data") {
            Some(d) if d.get("status").and_then(Value::as_str) == Some("ok") => {
                let rows = d.get("rows").and_then(Value::as_array).map_or(0, Vec::len);
                app.rows.held.insert(
                    step.visual.clone(),
                    Held {
                        offset: step.offset,
                        rows,
                        data: Arc::new(d.clone()),
                        stamp: step.stamp,
                    },
                );
                None
            }
            Some(d) => Some(
                d.get("reason")
                    .and_then(Value::as_str)
                    .unwrap_or("the rows could not be read")
                    .to_string(),
            ),
            None => Some("the rows could not be read".to_string()),
        },
        Err(e) => Some(e),
    };
    if let Some(why) = refused {
        let l = app.lang;
        app.status = format!(
            "{} {why}",
            l.t(
                "The table's rows past those shown first could not be read:",
                "Les lignes de la table au-delà des premières n'ont pas pu être lues :"
            )
        );
        app.rows.refused.insert(step.visual, (step.stamp, why));
    }
}
