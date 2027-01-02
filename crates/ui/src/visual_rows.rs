//! A visual's rows past those the snapshot gives (#35). The snapshot carries a visual's first
//! rows (1,000); a table, a multi-row card or a one-field list or tile slicer whose result has
//! more scrolls through all of them: its scroll bar spans the whole result (`data.total_rows`),
//! and when the reader scrolls past the rows the app holds, the app reads the rows around the
//! scroll position from the engine (`visual.rows`, a window of [`WINDOW`] rows from a little
//! above the first row in view), which the renderer draws instead of the snapshot's
//! (`bicraft_render::RenderOptions::windows`); the rows not there yet are pale lines until they come.
//! A matrix with row fields whose result has more rows than the snapshot gives reads its body
//! rows (members, subtotal rows, leaves) in windows from its first one, so its scroll range
//! counts every body row (`data.body`). The app keeps one window per visual of the page shown,
//! so the rows it holds stay bounded however far the reader scrolls; a window is dropped when
//! the visual's data in the snapshot changes (a filter, a sort, an edit) or its page is left.
//! A column, bar, combo, line or area chart, or a waterfall with a breakdown, whose result has
//! more rows than the snapshot gives reads its categories in windows from its first one too
//! (every series of each category, a waterfall's steps), so its category scroll bar spans every
//! category (`data.categories`); over a continuous axis its one window is its whole range, its
//! points reduced for drawing (`data.categories.sampled`), read at once. A chart split into
//! small multiples reads its multiples in windows instead (`data.multiples`, every row of each
//! panel), so its grid scrolls through every multiple; an axis expanded several levels reads
//! windows of its categories at every level. A chart whose categories the engine cannot window
//! (a waterfall expanded several levels) keeps the snapshot's, and the visual says so, the status
//! bar why ([`Further::unread`]). A
//! hierarchy slicer (a slicer of several fields) reads its top-level items in windows from its
//! first one the same way, each with the rows of the levels under it.
//! A table's total row and a matrix's subtotals and grand total are the whole result's (the
//! engine evaluates them in every window). A dropdown slicer whose list is open reads its values
//! past the snapshot's as a list slicer does (its list's first row in view is its scroll
//! position), and a search typed in that list reads the windows of the values that match it,
//! among all of them ([`search_of`]). The table of Show as a table (`crate::focus`) reads the rows
//! of its visual, whatever its type, as a table lists them (`visual.rows` `as_table`).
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
pub use bicraft_render::further::WINDOW;

/// A window of a visual's rows: where it starts in the whole result, its rows (a matrix's body
/// rows), its `data` as `visual.rows` gives it, the visual's snapshot data it was read for
/// ([`stamp`]) and the search its rows match (empty: every row).
#[derive(Debug, Clone)]
struct Held {
    offset: usize,
    rows: usize,
    /// The offset asked for: a window that cannot hold the rows in view (a row cap) is not
    /// asked for again from the same offset.
    asked: usize,
    data: Arc<Value>,
    stamp: u64,
    search: String,
}

/// What an answer of `visual.rows` is for ([`Then::Rows`]): the visual, the window's offset, the
/// visual's snapshot data and the search it was asked for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Step {
    pub visual: String,
    pub offset: usize,
    pub stamp: u64,
    pub search: String,
}

/// The rows read past the snapshot's, per visual of the page shown (the app's view state).
#[derive(Debug, Default)]
pub struct Rows {
    /// The page these windows are of.
    page: usize,
    /// The snapshot (its `seq`) and page whose visuals [`Rows::tables`] lists, the page's name
    /// and its visuals with rows past the snapshot's: read once per snapshot.
    seen: Option<(u64, usize)>,
    page_name: String,
    tables: Vec<Table>,
    held: HashMap<String, Held>,
    /// The window asked for, per visual: one request in flight per visual.
    pending: HashMap<String, Step>,
    /// The visuals whose rows past the snapshot's could not be read (their data's stamp, the
    /// search asked, why): not asked again until their data or the search changes.
    refused: HashMap<String, (u64, String, String)>,
    /// Tests: windows are asked for and never come, as while a slow one is read.
    #[cfg(test)]
    pub(crate) stalled: bool,
}

/// The renderer's view of the rows read further: the visuals whose scroll range spans their
/// whole result, their windows, those that cannot be read further, and a key of them all for the
/// page cache.
#[derive(Debug, Clone, Default)]
pub struct Further {
    pub visuals: HashSet<String>,
    pub windows: HashMap<String, Arc<Value>>,
    /// The visuals whose rows past the snapshot's cannot be read, with why: they say so.
    pub unread: HashMap<String, String>,
    pub key: u64,
}

impl Rows {
    /// Rows held in windows, every visual together.
    pub fn held_rows(&self) -> usize {
        self.held.values().map(|h| h.rows).sum()
    }

    /// The window of visual `visual` asked for and not answered.
    #[cfg(test)]
    pub(crate) fn asked(&self, visual: &str) -> Option<Step> {
        self.pending.get(visual).cloned()
    }

    /// The first row of visual `visual`'s window in the whole result, if it has one.
    pub fn window_of(&self, visual: &str) -> Option<usize> {
        self.held.get(visual).map(|h| h.offset)
    }

    /// The rows read past the snapshot's for visual `visual`, when they hold its row `from`: the
    /// place of the first and their `data`.
    pub fn window_with(&self, visual: &str, from: usize) -> Option<(usize, Arc<Value>)> {
        let h = self.held.get(visual).filter(|h| h.search.is_empty())?;
        (h.offset <= from && from < h.offset.saturating_add(h.rows)).then(|| (h.offset, Arc::clone(&h.data)))
    }

    /// The visuals whose rows could not be read further, with why.
    pub fn refused(&self, visual: &str) -> Option<&str> {
        self.refused.get(visual).map(|(_, _, why)| why.as_str())
    }

    /// How many visuals' rows could not be read further.
    pub fn refusals(&self) -> usize {
        self.refused.len()
    }

    /// Why visual `visual`'s rows that match `search` (empty: every row) could not be read.
    pub fn refused_for(&self, visual: &str, search: &str) -> Option<&str> {
        self.refused
            .get(visual)
            .filter(|(_, s, _)| s == search)
            .map(|(_, _, why)| why.as_str())
    }

    /// The search the window held for visual `visual` matches (empty: every row), if it has one.
    pub fn held_search(&self, visual: &str) -> Option<&str> {
        self.held.get(visual).map(|h| h.search.as_str())
    }

    /// Whether the first window of visual `visual` is being read: its scroll range is not known.
    pub fn waits_for_first(&self, visual: &str) -> bool {
        self.pending.contains_key(visual) && !self.held.contains_key(visual)
    }

    /// Whether visual `visual`, scrolled to item `first`, waits for it: the reader scrolled there
    /// and neither the snapshot nor the window held has it yet.
    pub fn waits_for(&self, visual: &str, first: usize) -> bool {
        first > 0
            && self.pending.contains_key(visual)
            && self
                .tables
                .iter()
                .any(|t| t.name == visual && t.reads.window_from(first).is_some())
            && !self
                .held
                .get(visual)
                .is_some_and(|h| h.offset <= first && first < h.offset.saturating_add(h.rows))
    }

    /// Whether visual `visual` of the page shown has rows past those the snapshot gives.
    pub fn reads_further(&self, visual: &str) -> bool {
        self.tables.iter().any(|t| t.name == visual)
    }
}

/// The search typed in the open list of dropdown slicer `visual` (empty: none): the windows of
/// that slicer hold the values that match it.
pub fn search_of<'a>(app: &'a App, visual: &str) -> &'a str {
    app.popup
        .as_ref()
        .filter(|p| {
            p.spec.get("kind").and_then(Value::as_str) == Some("dropdown")
                && p.spec.get("visual").and_then(Value::as_str) == Some(visual)
        })
        .map_or("", |p| p.search.trim())
}

/// A visual of the page that has rows past those the snapshot gives: its name, what it reads in
/// windows (`bicraft_render::further`: its rows in the snapshot, none for a matrix whose body
/// rows are read in windows from the first; whether it reads small multiples) and its data's
/// stamp.
#[derive(Debug, Clone)]
struct Table {
    name: String,
    reads: bicraft_render::further::Further,
    stamp: u64,
    /// The visual whose rows it lists, as a table does: the table of Show as a table
    /// (`crate::focus`), else none.
    lists: Option<String>,
}

/// What the data table `v` of Show as a table reads past the snapshot's rows of its visual: every
/// row from the first, a chart's rows in the snapshot being those it draws first.
fn table_reads(v: &Value) -> Option<bicraft_render::further::Further> {
    let d = v.get("data")?;
    let given = d.get("rows").and_then(Value::as_array).map_or(0, Vec::len);
    let all = d.get("total_rows").and_then(Value::as_u64);
    let more = d.get("truncated").and_then(Value::as_bool) == Some(true)
        || all.is_some_and(|n| usize::try_from(n).unwrap_or(usize::MAX) > given);
    (d.get("status").and_then(Value::as_str) == Some("ok") && more).then_some(
        bicraft_render::further::Further {
            given: 0,
            multiples: false,
        },
    )
}

/// What identifies visual data `d`: the window read for it is dropped when it changes.
fn stamp(d: &Value) -> u64 {
    crate::last_state::stamp(d)
}

/// The visuals of page `page` of `snap` whose results have more rows than the snapshot gives.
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
        .filter_map(|v| {
            let lists = v.get("points_of").and_then(Value::as_str).map(str::to_string);
            let reads = match lists {
                Some(_) => table_reads(v)?,
                None => bicraft_render::further::further(v)?,
            };
            Some(Table {
                name: v.get("name").and_then(Value::as_str).unwrap_or("").to_string(),
                reads,
                // (sorted by one more field, the first rows can stay as they were; and the items counted of a
                // slicer of several fields are those shown: one opened changes them all)
                stamp: stamp(v.get("data")?)
                    ^ v.pointer("/format/table/sort")
                        .filter(|_| lists.is_some())
                        .map_or(0, stamp)
                    ^ v.pointer("/slicer/open").map_or(0, stamp),
                lists,
            })
        })
        .filter(|t| !t.name.is_empty())
        .collect();
    (name, list)
}

/// Before page `page` is drawn: drops the windows of other pages and of data that changed, and
/// asks for the window of each visual scrolled past the rows held. Returns what the renderer
/// takes.
pub fn update(app: &mut App, page: usize) -> Further {
    let Some((seq, snap)) = app.loaded.as_ref().map(|l| (l.seq, Arc::clone(&l.snap))) else {
        return Further::default();
    };
    // a viewer that asks its server nothing scrolls the snapshot's rows, and says so
    if app.shell.view_only {
        return Further {
            unread: bicraft_render::further::given_only(&snap, page),
            ..Further::default()
        };
    }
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
    // windows of tables gone, whose data changed or of another search go
    let stamps: HashMap<&str, u64> = list.iter().map(|t| (t.name.as_str(), t.stamp)).collect();
    let searches: HashMap<&str, String> = list
        .iter()
        .map(|t| (t.name.as_str(), search_of(app, &t.name).to_string()))
        .collect();
    let search = |name: &str| searches.get(name).map_or("", String::as_str);
    let current = |name: &str, stamp: u64| stamps.get(name) == Some(&stamp);
    app.rows
        .held
        .retain(|name, h| current(name, h.stamp) && h.search == search(name));
    app.rows
        .pending
        .retain(|name, s| current(name, s.stamp) && s.search == search(name));
    app.rows.refused.retain(|name, (s, _, _)| current(name, *s));
    let mut out = Further::default();
    for t in &list {
        let q = search(&t.name);
        if let Some((_, _, why)) = app.rows.refused.get(&t.name).filter(|(_, s, _)| s == q) {
            // (a search refused leaves the list, not the visual, without its matches)
            if q.is_empty() {
                out.unread.insert(t.name.clone(), why.clone());
            }
            continue;
        }
        out.visuals.insert(t.name.clone());
        let first = app.scroll.get(&t.name).copied().unwrap_or(0);
        // scrolled past the last row read, as its window says: on that row
        let first = app
            .rows
            .held
            .get(&t.name)
            .map_or(first, |h| bicraft_render::further::within(&h.data, first));
        let (above, in_view) = t.reads.reach();
        let want_end = first.saturating_add(in_view);
        // in the snapshot's rows: no window (a search reads its matches from the engine)
        if q.is_empty() && t.reads.window_from(first).is_none() {
            app.rows.held.remove(&t.name);
            continue;
        }
        let covered = app
            .rows
            .held
            .get(&t.name)
            .is_some_and(|h| h.offset <= first && want_end <= h.offset.saturating_add(h.rows.max(1)));
        // a window that ends the result, or what is read of it, covers whatever follows it
        let at_end = app.rows.held.get(&t.name).is_some_and(|h| {
            let end = h.offset.saturating_add(h.rows);
            h.offset <= first
                && (h.data.get("truncated").and_then(Value::as_bool) == Some(false)
                    || bicraft_render::further::read_to(&h.data).is_some_and(|n| h.rows > 0 && n <= end))
        });
        if covered || at_end || app.rows.pending.contains_key(&t.name) {
            continue;
        }
        // from a little above the first in view; from the first itself when that window was
        // already read and could not hold the rows in view; else no further read
        let asked = app.rows.held.get(&t.name).map(|h| h.asked);
        let Some(offset) = [first.saturating_sub(above), first]
            .into_iter()
            .find(|o| Some(*o) != asked)
        else {
            continue;
        };
        let step = Step {
            visual: t.name.clone(),
            offset,
            stamp: t.stamp,
            search: q.to_string(),
        };
        let mut params = json!({"page": page_name, "visual": t.lists.as_ref().unwrap_or(&t.name),
                                "offset": offset, "limit": WINDOW});
        if t.lists.is_some() {
            params["as_table"] = json!(true);
        }
        if !q.is_empty() {
            params["search"] = json!(q);
        }
        #[cfg(test)]
        if app.rows.stalled {
            app.rows.pending.insert(t.name.clone(), step);
            continue;
        }
        let call = Call { id: COMMAND, params };
        if app.run(call, Then::Rows(step.clone())) {
            app.rows.pending.insert(t.name.clone(), step);
        }
    }
    keyed(&app.rows.held, out)
}

/// What [`update`] gives of page `page` when the reader comes to it, before they scroll anything there: the page
/// is drawn ahead with it ([`crate::play`]).
pub fn ahead(app: &App, page: usize) -> Further {
    let Some(snap) = app.loaded.as_ref().map(|l| &l.snap) else {
        return Further::default();
    };
    if app.shell.view_only {
        return Further {
            unread: bicraft_render::further::given_only(snap, page),
            ..Further::default()
        };
    }
    let mut out = Further::default();
    out.visuals
        .extend(tables(snap, page).1.into_iter().map(|t| t.name));
    keyed(&HashMap::new(), out)
}

/// `out` with the windows `held` of its visuals, and its key.
fn keyed(held: &HashMap<String, Held>, mut out: Further) -> Further {
    let mut keys: Vec<(&String, usize, u64, &String)> = held
        .iter()
        .filter(|(n, _)| out.visuals.contains(*n))
        .map(|(n, h)| (n, h.offset, h.stamp, &h.search))
        .collect();
    keys.sort();
    let mut names: Vec<&String> = out.visuals.iter().collect();
    names.sort();
    let mut unread: Vec<(&String, &String)> = out.unread.iter().collect();
    unread.sort();
    let mut h = std::collections::hash_map::DefaultHasher::new();
    keys.hash(&mut h);
    names.hash(&mut h);
    unread.hash(&mut h);
    let none = names.is_empty() && unread.is_empty();
    out.key = if none { 0 } else { h.finish() | 1 };
    out.windows = held
        .iter()
        .filter(|(n, _)| out.visuals.contains(*n))
        .map(|(n, h)| (n.clone(), Arc::clone(&h.data)))
        .collect();
    out
}

/// The answer of `visual.rows` for `step`: the visual's window, or why its rows past the
/// snapshot's cannot be read (said in the status bar and under the visual, which scrolls through
/// the rows given only).
pub fn answer(app: &mut App, step: Step, r: Result<Value, String>) {
    if app.rows.pending.get(&step.visual) == Some(&step) {
        app.rows.pending.remove(&step.visual);
    } else {
        // asked for data that has changed since, or for another page
        return;
    }
    let mut r = r;
    let refused = match &mut r {
        Ok(v) => match v.get_mut("data") {
            Some(d) if d.get("status").and_then(Value::as_str) == Some("ok") => {
                // a matrix's window: its body rows; a chart's: its categories, a waterfall's
                // steps (from its first category's first step), its small multiples
                let (offset, rows) = bicraft_render::further::window_span(d, step.offset);
                let mut data = d.take();
                if step.visual == crate::focus::TABLE_VISUAL {
                    data = crate::focus::table_data(data);
                }
                let data = Arc::new(data);
                app.kept.keep(&data);
                app.rows.held.insert(
                    step.visual.clone(),
                    Held {
                        offset,
                        rows,
                        asked: step.offset,
                        data,
                        stamp: step.stamp,
                        search: step.search.clone(),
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
        Err(e) => Some(e.clone()),
    };
    crate::discard::later(r);
    if let Some(why) = refused {
        let l = app.lang;
        app.status = crate::tr!(
            l,
            "The visual's rows past those shown first could not be read: {why}",
            "Les lignes du visuel au-delà des premières n'ont pas pu être lues : {why}",
            why
        );
        app.rows
            .refused
            .insert(step.visual, (step.stamp, step.search, why));
    }
}
