//! The items of a slicer of several fields (Year, then Month): its rows as a tree, the items that are
//! open, and which of them are ticked.
//! Role: parse hierarchy filter
//!
//! **What is chosen** is a list of paths (`slicer.paths`), each the values of an item, top level first. An
//! item follows the nearest item above it; a path of the list turns that round, so `[[2024], [2024, "Jan"]]` is
//! 2024 without January, and the same list `inverted` is every year but 2024, with January 2024. One rule
//! serves the click (`crates/engine/src/interact_levels.rs`), the filter it makes and the drawing.
//!
//! **What is open** is `slicer.open`: `{levels: [true…], toggled: [path…]}`, per level whether its items are
//! open and the items that are the exceptions, as a matrix's expansion.

use std::collections::{HashMap, HashSet};

use bicraft_locale::collation::TextIdentity;
use serde_json::Value;

use crate::data::{SelKey, arr, get, sel_key};

/// Most levels of a slicer.
pub const MAX_LEVELS: usize = 8;

/// What tells an item from another: its path, as the model's language tells texts apart.
pub type PathKey = Vec<SelKey>;

/// The key of `path`: two paths with one key name one item.
pub fn path_key(same: TextIdentity, path: &[Value]) -> PathKey {
    path.iter().map(|x| sel_key(same, x)).collect()
}

/// The items open.
#[derive(Debug, Clone)]
pub struct Open {
    levels: Vec<bool>,
    toggled: HashSet<PathKey>,
    /// Which texts are one value in the model's language.
    same: TextIdentity,
}

impl Open {
    /// What `slicer.open` says.
    pub fn of(v: &Value, same: TextIdentity) -> Open {
        let on = |x: &Value| x == &Value::Bool(true);
        Open {
            levels: arr(get(v, "levels")).iter().take(MAX_LEVELS).map(on).collect(),
            toggled: arr(get(v, "toggled"))
                .iter()
                .map(|p| path_key(same, arr(p)))
                .collect(),
            same,
        }
    }

    /// Whether no item can be open.
    pub fn is_empty(&self) -> bool {
        self.toggled.is_empty() && !self.levels.contains(&true)
    }

    /// Whether the item at `path` is open.
    pub fn is_open(&self, path: &[Value]) -> bool {
        let level = path.len().checked_sub(1).and_then(|l| self.levels.get(l));
        // (most slicers have no exception: their keys are not written)
        let turned = !self.toggled.is_empty() && self.toggled.contains(&path_key(self.same, path));
        level.copied().unwrap_or(false) != turned
    }
}

/// The items chosen.
#[derive(Debug, Clone)]
pub struct Chosen {
    inverted: bool,
    /// The paths that turn round what is above them.
    turns: HashSet<PathKey>,
    /// The items above one of them.
    above: HashSet<PathKey>,
    alone: Option<Vec<Value>>,
    same: TextIdentity,
}

impl Chosen {
    /// The paths `paths` (a value alone is an item of the first level), `inverted`: everything but them.
    pub fn of(paths: &[Value], inverted: bool, same: TextIdentity) -> Chosen {
        let mut out = Chosen {
            inverted,
            turns: HashSet::new(),
            above: HashSet::new(),
            alone: match paths {
                [p] if !inverted => Some(p.as_array().cloned().unwrap_or_else(|| vec![p.clone()])),
                _ => None,
            },
            same,
        };
        for p in paths {
            let path = p
                .as_array()
                .map_or_else(|| std::slice::from_ref(p), Vec::as_slice);
            let key = path_key(same, path);
            for k in 1..key.len() {
                out.above.insert(key.get(..k).unwrap_or_default().to_vec());
            }
            out.turns.insert(key);
        }
        out
    }

    /// The path chosen, when it is the only one.
    pub(crate) fn alone(&self) -> Option<&[Value]> {
        self.alone.as_deref()
    }

    /// Whether `path` is one of the list's.
    pub(crate) fn is(&self, path: &[Value]) -> bool {
        self.turns.contains(&path_key(self.same, path))
    }

    /// Whether nothing is chosen: every row passes and no item is ticked.
    pub fn is_empty(&self) -> bool {
        self.turns.is_empty()
    }
}

/// The choice `paths` (`inverted`: everything but them) once the item at `path` is ticked, or no longer.
///
/// `was`: whether it is ticked as drawn; `None`: as the choice alone tells, an item ticked in part being not.
/// An item ticked whole takes with it what the choice says of the items under it.
pub fn turned(
    paths: &[Value],
    inverted: bool,
    path: &[Value],
    was: Option<bool>,
    same: TextIdentity,
) -> (Vec<Value>, bool) {
    let key = path_key(same, path);
    let keys: Vec<PathKey> = paths
        .iter()
        .map(|p| {
            path_key(
                same,
                p.as_array()
                    .map_or_else(|| std::slice::from_ref(p), Vec::as_slice),
            )
        })
        .collect();
    let on_at = |at: &[SelKey]| {
        let turns = keys.iter().filter(|k| at.starts_with(k)).count();
        inverted != (turns % 2 == 1)
    };
    let in_part = || keys.iter().any(|k| k.len() > key.len() && k.starts_with(&key));
    let was = was.unwrap_or_else(|| on_at(&key) && !in_part());
    let above = on_at(key.split_last().map_or(&[][..], |(_, above)| above));
    let mut out: Vec<Value> = paths
        .iter()
        .zip(&keys)
        .filter(|(_, k)| !k.starts_with(&key))
        .map(|(p, _)| p.clone())
        .collect();
    if above == was {
        out.push(Value::Array(path.to_vec()));
    }
    let inverted = inverted && !out.is_empty();
    (out, inverted)
}

/// One item.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Node {
    /// Its values, top level first.
    pub path: Vec<Value>,
    /// 0: clear, 1: ticked, 2: ticked in part.
    pub state: u8,
    /// Whether it is open; `None`: it has no level under it.
    pub open: Option<bool>,
    /// The level a click with Ctrl acts on: the item's own, or that of an item above it whose other items
    /// already are as the click leaves this one. So the last month unticked unticks its year, and the last one
    /// ticked ticks it.
    pub whole: usize,
}

impl Node {
    /// What a click says beside its path: how the item is ticked, and the level it acts on when that is one
    /// above the item's.
    pub fn told(&self) -> serde_json::Map<String, Value> {
        let mut o = serde_json::Map::new();
        o.insert("on".into(), Value::Bool(self.state == 1));
        if self.whole < self.path.len() {
            o.insert("whole".into(), Value::from(self.whole));
        }
        o
    }
}

/// An item while the rows are read.
#[derive(Default)]
struct Item {
    path: Vec<Value>,
    parent: Option<usize>,
    children: Vec<usize>,
    /// What the nearest path of the list above it, or it, makes of it.
    on: bool,
    /// A path of the list is under it.
    turned_under: bool,
    /// The rows under it, and those ticked.
    rows: usize,
    ticked: usize,
    state: u8,
}

/// The items of `rows` (the values of `levels` levels each) in the order drawn: the first level's in order of
/// first appearance, those of an open item under it. `whole`: every row of the slicer is there, so an item
/// ticked in part is told by the rows under it.
pub fn items(rows: &[Vec<Value>], levels: usize, open: &Open, chosen: &Chosen, whole: bool) -> Vec<Node> {
    let levels = levels.min(MAX_LEVELS);
    let mut all: Vec<Item> = Vec::new();
    let mut roots: Vec<usize> = Vec::new();
    let mut at: HashMap<PathKey, usize> = HashMap::new();
    for r in rows {
        let mut key = PathKey::new();
        let mut parent: Option<usize> = None;
        let mut on = chosen.inverted;
        let mut line: [Option<usize>; MAX_LEVELS] = [None; MAX_LEVELS];
        for (level, slot) in line.iter_mut().enumerate().take(levels) {
            let x = r.get(level).unwrap_or(&Value::Null);
            key.push(sel_key(chosen.same, x));
            let i = match at.get(&key) {
                Some(i) => *i,
                None => {
                    let above = parent.and_then(|p| all.get(p));
                    let mut path = above.map(|p| p.path.clone()).unwrap_or_default();
                    path.push(x.clone());
                    let i = all.len();
                    all.push(Item {
                        path,
                        parent,
                        on: above.map_or(chosen.inverted, |p| p.on) != chosen.turns.contains(&key),
                        turned_under: chosen.above.contains(&key),
                        ..Item::default()
                    });
                    match parent.and_then(|p| all.get_mut(p)) {
                        Some(p) => p.children.push(i),
                        None => roots.push(i),
                    }
                    at.insert(key.clone(), i);
                    i
                }
            };
            on = all.get(i).is_some_and(|n| n.on);
            parent = Some(i);
            *slot = Some(i);
        }
        for i in line.into_iter().flatten() {
            if let Some(n) = all.get_mut(i) {
                n.rows = n.rows.saturating_add(1);
                n.ticked = n.ticked.saturating_add(usize::from(on));
            }
        }
    }
    for n in &mut all {
        n.state = match () {
            // (everything but nothing: every item)
            () if chosen.is_empty() => u8::from(chosen.inverted),
            () if !n.turned_under => u8::from(n.on),
            () if whole && n.ticked == 0 => 0,
            () if whole && n.ticked == n.rows => 1,
            () => 2,
        };
    }
    // the level a click acts on, from the item up while its siblings are as the click leaves it
    let acts_on = |i: usize| -> usize {
        let Some(mut n) = all.get(i) else { return 1 };
        let to = u8::from(n.state != 1);
        let mut at = i;
        while let Some(p) = n.parent.filter(|_| whole).and_then(|p| all.get(p)) {
            let alike = |c: &usize| *c == at || all.get(*c).is_some_and(|c| c.state == to);
            if !p.children.iter().all(alike) {
                break;
            }
            at = n.parent.unwrap_or(at);
            n = p;
        }
        n.path.len()
    };
    let mut out = Vec::new();
    let mut next: Vec<usize> = roots.into_iter().rev().collect();
    while let Some(i) = next.pop() {
        let Some(n) = all.get(i) else { continue };
        let is_open = (n.path.len() < levels).then(|| open.is_open(&n.path));
        out.push(Node {
            path: n.path.clone(),
            state: n.state,
            open: is_open,
            whole: acts_on(i),
        });
        if is_open == Some(true) {
            next.extend(n.children.iter().rev());
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn rows() -> Vec<Vec<Value>> {
        let mut out = Vec::new();
        for y in [2024, 2025] {
            for m in ["Jan", "Feb", "Mar"] {
                out.push(vec![json!(y), json!(m)]);
            }
        }
        out
    }

    /// Each item drawn: its last value, its state, the level a click acts on.
    fn drawn(open: Value, paths: Value, inverted: bool) -> Vec<(String, u8, usize)> {
        let same = TextIdentity::default();
        let chosen = Chosen::of(arr(&paths), inverted, same);
        items(&rows(), 2, &Open::of(&open, same), &chosen, true)
            .into_iter()
            .map(|n| (n.path.last().unwrap().to_string(), n.state, n.whole))
            .collect()
    }

    #[test]
    fn an_open_item_shows_the_level_under_it_alone() {
        let open = json!({"toggled": [[2025]]});
        let names: Vec<String> = drawn(open, json!([]), false).into_iter().map(|n| n.0).collect();
        assert_eq!(names, ["2024", "2025", "\"Jan\"", "\"Feb\"", "\"Mar\""]);
        // a level open but for one of its items
        let open = json!({"levels": [true], "toggled": [[2025]]});
        assert_eq!(drawn(open, json!([]), false).len(), 5);
    }

    #[test]
    fn a_parent_is_ticked_in_part_or_whole_as_its_items_are() {
        let open = || json!({"levels": [true]});
        let states = |paths: Value, inverted: bool| -> Vec<u8> {
            drawn(open(), paths, inverted).into_iter().map(|n| n.1).collect()
        };
        assert_eq!(states(json!([]), false), [0; 8]);
        assert_eq!(states(json!([[2024]]), false), [1, 1, 1, 1, 0, 0, 0, 0]);
        assert_eq!(states(json!([[2024, "Feb"]]), false), [2, 0, 1, 0, 0, 0, 0, 0]);
        assert_eq!(
            states(json!([[2024], [2024, "Feb"]]), false),
            [2, 1, 0, 1, 0, 0, 0, 0]
        );
        assert_eq!(states(json!([[2024, "Feb"]]), true), [2, 1, 0, 1, 1, 1, 1, 1]);
        // every month of a year, one by one
        let all = json!([[2024, "Jan"], [2024, "Feb"], [2024, "Mar"]]);
        assert_eq!(states(all, false), [1, 1, 1, 1, 0, 0, 0, 0]);
    }

    #[test]
    fn a_click_turns_an_item_and_what_is_under_it() {
        let turn = |paths: Value, inverted: bool, path: Value, was: Option<bool>| {
            let (p, i) = turned(arr(&paths), inverted, arr(&path), was, TextIdentity::default());
            (Value::from(p), i)
        };
        // a month of a year ticked whole is left out of it, then back in it
        let out = turn(json!([[2024]]), false, json!([2024, "Jan"]), None);
        assert_eq!(out, (json!([[2024], [2024, "Jan"]]), false));
        assert_eq!(
            turn(out.0, false, json!([2024, "Jan"]), None),
            (json!([[2024]]), false)
        );
        // a year ticked in part is ticked whole, and one whose months are ticked one by one is cleared
        let some = json!([[2024, "Jan"], [2025]]);
        assert_eq!(
            turn(some.clone(), false, json!([2024]), None).0,
            json!([[2025], [2024]])
        );
        assert_eq!(turn(some, false, json!([2024]), Some(true)).0, json!([[2025]]));
        // everything but a year: one of its months comes back, and without an exception nothing is chosen
        assert_eq!(
            turn(json!([[2024]]), true, json!([2024, "Jan"]), None),
            (json!([[2024], [2024, "Jan"]]), true)
        );
        assert_eq!(
            turn(json!([[2024]]), true, json!([2024]), None),
            (json!([]), false)
        );
    }

    #[test]
    fn the_last_item_of_a_parent_acts_on_the_parent() {
        let open = json!({"levels": [true]});
        // two months of three: the third ticks the year, another one only itself
        let two = json!([[2024, "Jan"], [2024, "Feb"]]);
        let whole: Vec<usize> = drawn(open, two, false).into_iter().map(|n| n.2).collect();
        assert_eq!(whole.get(1..4), Some(&[2usize, 2, 1][..]));
    }
}
