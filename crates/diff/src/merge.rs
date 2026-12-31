//! Three-way merge of one JSON file by object (`docs/dev/diff.md`, "Merging branches"): `model.bim`,
//! PBIR's files, the legacy `report.json`, and the other JSON files of a PBIP project.
//! Role: merge json tmsl report
//!
//! - Objects merge key by key. A value changed on one side takes that side's; changed on both to
//!   different values is a [`Conflict`]. The merged text holds ours' value there
//!   ([`Merged::text`]), theirs' ([`Merged::theirs`]) or both between git's conflict markers
//!   ([`Merged::marked`]).
//! - Arrays whose items have an identity ([`identity`]: a name, a visual's field, a formatting
//!   entry's selector) merge item by item, matched by it and by `lineageTag` (a rename on one side
//!   follows the item). Other arrays of objects of one length on all three sides merge index by
//!   index; any other array is one value. So is an expression: half of each side's would be
//!   neither's.
//! - The order of keys and items is ours', and what theirs added follows what it follows in theirs.
//!   Where the order says something ([`ORDERED`]: pages, a table's columns, hierarchy levels), a
//!   change of order merges like any other.
//! - Numbers and strings keep the characters their version wrote ([`crate::tree`]). When the merge
//!   equals ours, ours' bytes come back unchanged; otherwise the file is laid out again with ours'
//!   indentation, line endings and final newline.
//!
//! Bounded: each input is at most [`MAX_BYTES`], and below [`MAX_DEPTH`] levels values are
//! compared whole.

use std::borrow::Cow;
use std::collections::{HashMap, HashSet};

use bicraft_model::order::merge_order;
use serde_json::Value;

pub use crate::merge_write::{MARKER_OURS, MARKER_SPLIT, MARKER_THEIRS};
use crate::merge_write::{Out, Style, Take, write};
use crate::tree::{Kind, Member, Tree, read, same};

/// Largest input merged.
pub const MAX_BYTES: usize = 64 * 1024 * 1024;
/// Deepest level merged key by key; deeper values are compared whole.
pub const MAX_DEPTH: usize = 64;

/// Arrays of names.
const NAMES: &[&str] = &[
    "pageOrder",
    "children",
    "targetVisualNames",
    "publicCustomVisuals",
    QUERY_ORDER,
];
/// Arrays whose order is part of what they say, with the fields of a visual ([`is_fields`]).
const ORDERED: &[&str] = &[
    "pageOrder",
    "children",
    "items",
    "levels",
    "calculationItems",
    "sections",
    QUERY_ORDER,
];
/// Arrays whose items number themselves (`ordinal`); `sections` are a legacy report's pages.
const NUMBERED: &[&str] = &["levels", "calculationItems", "sections"];
/// The annotation that lists the model's queries in the editor's order.
const QUERY_ORDER: &str = "PBI_QueryOrder";
/// Annotations Desktop rewrites on every save.
const TOOL_STAMPS: &[&str] = &["PBIDesktopVersion", "PBI_ProTooling"];
/// Values that are one whole.
const WHOLE: &[&str] = &["expr", "expression", "field", "filter"];
/// Objects that only hold others under their names.
const HOLDERS: &[&str] = &["objects", "visualContainerObjects", "filterConfig", "queryState"];
/// Texts that hold JSON in the legacy `report.json`.
const JSON_TEXTS: &[&str] = &["config", "filters", "query", "dataTransforms"];
/// Where the author last was: ours' is kept.
const VIEW_STATE: &[&str] = &[
    "activePageName",
    "activeSectionIndex",
    "scrollPosition",
    "selectedDiagram",
    "zoomValue",
];

/// One value both sides changed in different ways.
#[derive(Debug, Clone, PartialEq)]
pub struct Conflict {
    /// The object, e.g. `model.tables[Sales].measures[Total]`; empty at the top level.
    pub path: String,
    /// The key, e.g. `expression`; `object` for an array item deleted on one side and changed on
    /// the other, `order` for items ordered in two ways.
    pub property: String,
    pub base: Option<Value>,
    pub ours: Option<Value>,
    pub theirs: Option<Value>,
}

/// A merged file and its conflicts.
#[derive(Debug, Clone, PartialEq)]
pub struct Merged {
    /// The merge, with ours' value in each conflict.
    pub text: String,
    pub conflicts: Vec<Conflict>,
    /// The merge with both values between markers, and with theirs'; `None` without a conflict.
    others: Option<Box<(String, String)>>,
}

impl Merged {
    /// The merge with git's markers around both values of each conflict. Keeping one part of
    /// every conflict and removing the markers leaves a valid document.
    pub fn marked(&self) -> &str {
        self.others.as_ref().map_or(&self.text, |o| &o.0)
    }

    /// The merge with theirs' value in each conflict.
    pub fn theirs(&self) -> &str {
        self.others.as_ref().map_or(&self.text, |o| &o.1)
    }

    fn clean(text: &str) -> Merged {
        Merged {
            text: text.to_string(),
            conflicts: Vec::new(),
            others: None,
        }
    }
}

/// Whether an item one side deleted stays all the same: its list (`pageOrder`) and its name.
pub type Keep<'r> = &'r dyn Fn(&str, &str) -> bool;

/// Whose value a conflict takes: theirs' (`true`), ours', or none is chosen and it stays a conflict.
pub type Choose<'r> = &'r dyn Fn(&Conflict) -> Option<bool>;

/// Merges `ours` and `theirs`, two versions of one JSON file derived from `base` (empty: the file
/// was added on both sides).
pub fn merge_json(base: &str, ours: &str, theirs: &str) -> Result<Merged, String> {
    merge_root("", base, ours, theirs, Rules::default())
}

/// [`merge_json`], where an item one side deleted from a list of names and the other left alone
/// stays when `keep` says so: the page a conflict keeps, in `pageOrder`.
pub fn merge_json_keeping(base: &str, ours: &str, theirs: &str, keep: Keep<'_>) -> Result<Merged, String> {
    let rules = Rules {
        keep: Some(keep),
        ..Rules::default()
    };
    merge_root("", base, ours, theirs, rules)
}

/// [`merge_json`] of a running session's model or report, in the JSON of `bicraft-model` and
/// `bicraft-report`: objects are followed by their `lineage_tag`, and the order of every list counts
/// (a page moved, a column moved). `choose` settles what both sides changed.
pub fn merge_live(base: &str, ours: &str, theirs: &str, choose: Choose<'_>) -> Result<Merged, String> {
    let rules = Rules {
        live: true,
        choose: Some(choose),
        ..Rules::default()
    };
    merge_root("", base, ours, theirs, rules)
}

/// Whether two JSON files say the same but for what every save rewrites; `false` when one does not
/// read.
pub fn same_json(a: &str, b: &str) -> bool {
    let tree = |s| read(str::trim_start_matches(s, '\u{feff}'));
    match (tree(a), tree(b)) {
        (Ok(a), Ok(b)) => !changed("", &a, &b),
        _ => a == b,
    }
}

/// Merges JSON held in a text under `name` (an annotation's value, a culture's linguistic
/// metadata), laid out as ours is; `None` when a version is not a JSON object or array, or when a
/// conflict is left.
pub fn merge_json_text(name: &str, base: &str, ours: &str, theirs: &str) -> Option<String> {
    let holds = |s: &str| s.trim_start().starts_with(['{', '[']);
    if !(holds(ours) && holds(theirs) && (holds(base) || base.trim().is_empty())) {
        return None;
    }
    let m = merge_root(name, base, ours, theirs, Rules::default()).ok()?;
    m.conflicts.is_empty().then_some(m.text)
}

/// How a merge departs from a file's.
#[derive(Clone, Copy, Default)]
struct Rules<'r> {
    keep: Option<Keep<'r>>,
    /// A session's own JSON ([`merge_live`]).
    live: bool,
    choose: Option<Choose<'r>>,
}

fn merge_root(
    name: &str,
    base: &str,
    ours: &str,
    theirs: &str,
    Rules { keep, live, choose }: Rules<'_>,
) -> Result<Merged, String> {
    if [base, ours, theirs].iter().any(|t| t.len() > MAX_BYTES) {
        return Err(format!("a version is larger than {MAX_BYTES} bytes"));
    }
    if ours == theirs || (base == theirs && keep.is_none()) {
        return Ok(Merged::clean(ours));
    }
    if base == ours && keep.is_none() {
        return Ok(Merged::clean(theirs));
    }
    fn tree<'a>(what: &str, text: &'a str) -> Result<Tree<'a>, String> {
        read(text.strip_prefix('\u{feff}').unwrap_or(text)).map_err(|e| format!("{what}: {e}"))
    }
    let b = match base.trim_start_matches('\u{feff}').trim() {
        "" => None,
        _ => Some(tree("base", base)?),
    };
    let (o, t) = (tree("ours", ours)?, tree("theirs", theirs)?);
    let mut merge = Merge {
        conflicts: Vec::new(),
        taken: false,
        keep,
        live,
        choose,
    };
    let at = At {
        path: "",
        prop: name,
        depth: 0,
        within: Within::Plain,
    };
    let root = merge
        .value(at, b.as_ref(), Some(&o), Some(&t))
        .unwrap_or_else(|| Out::Text("null".into()));
    let style = Style::of(ours);
    let text = if merge.taken {
        write(&root, Take::Ours, &style)
    } else {
        ours.to_string()
    };
    let others = (!merge.conflicts.is_empty()).then(|| {
        Box::new((
            write(&root, Take::Markers, &style),
            write(&root, Take::Theirs, &style),
        ))
    });
    Ok(Merged {
        text,
        conflicts: merge.conflicts,
        others,
    })
}

struct Merge<'r> {
    conflicts: Vec<Conflict>,
    /// Something of theirs is in the result.
    taken: bool,
    keep: Option<Keep<'r>>,
    /// [`Rules::live`].
    live: bool,
    choose: Option<Choose<'r>>,
}

/// Where a value is.
#[derive(Clone, Copy)]
struct At<'p> {
    /// Its object.
    path: &'p str,
    prop: &'p str,
    depth: usize,
    within: Within,
}

/// What is known of the object a value is a member of.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Within {
    Plain,
    /// One of [`TOOL_STAMPS`].
    ToolStamp,
    /// The [`QUERY_ORDER`] annotation.
    QueryOrder,
    /// An item of a [`NUMBERED`] array.
    Numbered,
    /// One object both sides added under two names: ours' is kept.
    Twin,
}

type Node<'a> = Option<&'a Tree<'a>>;

fn alike(a: Node<'_>, b: Node<'_>) -> bool {
    match (a, b) {
        (None, None) => true,
        (Some(a), Some(b)) => same(a, b),
        _ => false,
    }
}

/// Whether `v` differs from `base` by more than what every save rewrites, and for an item of a
/// [`NUMBERED`] list by more than its place.
fn changed(list: &str, base: &Tree<'_>, v: &Tree<'_>) -> bool {
    if same(base, v) {
        return false;
    }
    let (a, b) = (base.value(), v.value());
    let ignore: &[&str] = if NUMBERED.contains(&list) {
        &["ordinal"]
    } else {
        &[]
    };
    let mut props = Vec::new();
    crate::json::Differ::new(&mut props, ignore).values("", Some(&a), Some(&b));
    !props.is_empty()
}

/// A merged list or object, without the side that has nothing left in it: the writers leave an
/// empty one out.
fn not_empty(merged: Out<'_>) -> Option<Out<'_>> {
    match (merged.holds(Take::Ours), merged.holds(Take::Theirs)) {
        (true, true) => Some(merged),
        (false, false) => None,
        (ours, _) => {
            let left = Some(Box::new(merged));
            let (ours, theirs) = if ours { (left, None) } else { (None, left) };
            Some(Out::Conflict { ours, theirs })
        }
    }
}

fn child(path: &str, prop: &str) -> String {
    match (path.is_empty(), prop.is_empty()) {
        (_, true) => path.to_string(),
        (true, false) => prop.to_string(),
        (false, false) => format!("{path}.{prop}"),
    }
}

fn boxed<'a>(v: Node<'a>) -> Option<Box<Out<'a>>> {
    v.map(|v| Box::new(Out::Is(v)))
}

static NO_ITEMS: Tree<'static> = Tree {
    raw: "[]",
    kind: Kind::Array(Vec::new()),
};
static NO_MEMBERS: Tree<'static> = Tree {
    raw: "{}",
    kind: Kind::Object(Vec::new()),
};

/// What `v`, a list or a holder of named objects, is on the side that has none left: the writers
/// leave an empty one out. `None`: `v` is an object of its own.
fn emptied(prop: &str, v: &Tree<'_>) -> Option<&'static Tree<'static>> {
    match &v.kind {
        Kind::Array(a) => identities(prop, a).map(|_| &NO_ITEMS),
        Kind::Object(_) if HOLDERS.contains(&prop) => Some(&NO_MEMBERS),
        _ => None,
    }
}

/// A conflict's value, clipped when large.
fn shown(v: Node<'_>) -> Option<Value> {
    v.map(|v| crate::json::clip(&v.value()))
}

impl<'r> Merge<'r> {
    /// The merge of one value; `None`: absent in the result.
    fn value<'a>(&mut self, at: At<'_>, b: Node<'a>, o: Node<'a>, t: Node<'a>) -> Option<Out<'a>> {
        if alike(o, t) {
            return o.map(Out::Is);
        }
        // whose value it is, when one side only changed it
        let one_side = match (alike(b, t), alike(b, o)) {
            (true, _) => Some(false),
            (_, true) => Some(true),
            _ => None,
        };
        let list = |v: Node<'a>| v.is_some_and(|v| !matches!(v.kind, Kind::Scalar));
        // with `keep`, a list below may not lose all that one side lost
        let look_inside = self.keep.is_some() && list(o) && list(t);
        if let (Some(theirs), false) = (one_side, look_inside) {
            self.taken |= theirs;
            return if theirs { t } else { o }.map(Out::Is);
        }
        // the last object of a list deleted on one side, the list changed on the other
        if let (Some(b), Some(side), true) = (b, o.or(t), o.is_none() || t.is_none())
            && at.depth < MAX_DEPTH
            && emptied(at.prop, side).is_some()
            && let Some(empty) = emptied(at.prop, b)
            && let Some(merged) = self.inside(at, Some(b), o.unwrap_or(empty), t.unwrap_or(empty))
        {
            return not_empty(merged);
        }
        if let (Some(ot), Some(tt)) = (o, t)
            && at.depth < MAX_DEPTH
            && !WHOLE.contains(&at.prop)
            && let Some(merged) = self.inside(at, b, ot, tt)
        {
            // in a model.bim an empty list is left out; a report's file may have to hold one
            let in_model = at.path == "model" || at.path.starts_with("model.");
            return if in_model && matches!(ot.kind, Kind::Array(_)) {
                not_empty(merged)
            } else {
                Some(merged)
            };
        }
        if let Some(theirs) = one_side.or_else(|| settled(at, b, o, t)) {
            self.taken |= theirs;
            return if theirs { t } else { o }.map(Out::Is);
        }
        let conflict = Conflict {
            path: at.path.to_string(),
            property: at.prop.to_string(),
            base: shown(b),
            ours: shown(o),
            theirs: shown(t),
        };
        self.conflict(conflict, boxed(o), boxed(t))
    }

    /// Two values of one thing: the one that is chosen (`None`: the thing goes), else both.
    fn conflict<'a>(
        &mut self,
        conflict: Conflict,
        ours: Option<Box<Out<'a>>>,
        theirs: Option<Box<Out<'a>>>,
    ) -> Option<Out<'a>> {
        if let Some(take) = self.choose.and_then(|choose| choose(&conflict)) {
            self.taken |= take;
            return if take { theirs } else { ours }.map(|v| *v);
        }
        self.conflicts.push(conflict);
        Some(Out::Conflict { ours, theirs })
    }

    /// The merge of two values that hold others; `None`: they are compared whole.
    fn inside<'a>(&mut self, at: At<'_>, b: Node<'a>, o: &'a Tree<'a>, t: &'a Tree<'a>) -> Option<Out<'a>> {
        match (&o.kind, &t.kind) {
            (Kind::Object(om), Kind::Object(tm)) => {
                let bm = match b {
                    None => &[],
                    Some(b) => b.members()?,
                };
                let here = child(at.path, at.prop);
                Some(self.object(&here, at.within, bm, om, tm, at.depth))
            }
            (Kind::Array(oa), Kind::Array(ta)) => {
                let ba = match b {
                    None => &[],
                    Some(b) => b.items()?,
                };
                self.array(at, ba, oa, ta)
            }
            (Kind::Scalar, Kind::Scalar) => self.json_text(at, b, o, t),
            _ => None,
        }
    }

    /// JSON held in a text: merged as JSON, written back on one line. A conflict inside is a
    /// conflict on the whole text, which has no lines of its own to mark.
    fn json_text<'a>(
        &mut self,
        at: At<'_>,
        b: Node<'a>,
        o: &'a Tree<'a>,
        t: &'a Tree<'a>,
    ) -> Option<Out<'a>> {
        let prop = match at.within {
            Within::QueryOrder if at.prop == "value" => QUERY_ORDER,
            _ if JSON_TEXTS.contains(&at.prop) => at.prop,
            _ => return None,
        };
        let (ot, tt) = (o.text()?, t.text()?);
        let bt = match b {
            Some(b) => b.text()?,
            None => Cow::Borrowed(""),
        };
        fn holds<'t>(s: &'t str) -> Option<Tree<'t>> {
            read(s).ok().filter(|t| !matches!(t.kind, Kind::Scalar))
        }
        let (ov, tv) = (holds(&ot)?, holds(&tt)?);
        let bv = if bt.trim().is_empty() {
            None
        } else {
            Some(holds(&bt)?)
        };
        let before = self.conflicts.len();
        let inner = At {
            prop,
            depth: at.depth.saturating_add(1),
            within: Within::Plain,
            ..at
        };
        let merged = self.value(inner, bv.as_ref(), Some(&ov), Some(&tv))?;
        let style = Style::of(&ot);
        let text = |take| Out::Text(Value::String(write(&merged, take, &style)).to_string());
        Some(if self.conflicts.len() == before {
            text(Take::Ours)
        } else {
            Out::Conflict {
                ours: Some(Box::new(text(Take::Ours))),
                theirs: Some(Box::new(text(Take::Theirs))),
            }
        })
    }

    fn object<'a>(
        &mut self,
        path: &str,
        within: Within,
        b: &'a [Member<'a>],
        o: &'a [Member<'a>],
        t: &'a [Member<'a>],
        depth: usize,
    ) -> Out<'a> {
        fn by_key<'a>(m: &'a [Member<'a>]) -> HashMap<&'a str, &'a Tree<'a>> {
            m.iter().map(|m| (m.key.as_ref(), &m.value)).collect()
        }
        let (bv, ov, tv) = (by_key(b), by_key(o), by_key(t));
        let mut number: HashMap<&str, usize> = HashMap::new();
        let mut members: Vec<&'a Member<'a>> = Vec::new();
        for m in o.iter().chain(t) {
            number.entry(m.key.as_ref()).or_insert_with(|| {
                members.push(m);
                members.len().saturating_sub(1)
            });
        }
        let list = |m: &[Member<'a>]| -> Vec<usize> {
            m.iter()
                .filter_map(|m| number.get(m.key.as_ref()).copied())
                .collect()
        };
        let name = |i: usize| members.get(i).map(|m| m.key.to_string()).unwrap_or_default();
        let order = merge_order(&[], &list(o), &list(t), false, &name);
        let mut out = Vec::with_capacity(order.items.len());
        for m in order.items.iter().filter_map(|&i| members.get(i)) {
            let k = m.key.as_ref();
            let at = At {
                path,
                prop: k,
                depth: depth.saturating_add(1),
                within,
            };
            if let Some(v) = self.value(at, bv.get(k).copied(), ov.get(k).copied(), tv.get(k).copied()) {
                out.push((m.raw, v));
            }
        }
        Out::Object(out)
    }

    /// Arrays of items with an identity, or arrays of objects of one length index by index.
    fn array<'a>(
        &mut self,
        at: At<'_>,
        b: &'a [Tree<'a>],
        o: &'a [Tree<'a>],
        t: &'a [Tree<'a>],
    ) -> Option<Out<'a>> {
        let here = child(at.path, at.prop);
        let ids = (
            identities(at.prop, b),
            identities(at.prop, o),
            identities(at.prop, t),
        );
        let (Some(bid), Some(oid), Some(tid)) = ids else {
            return self.by_index(&here, at.depth, b, o, t);
        };
        // base's items by their place in ours and in theirs, then what both sides added
        let (mut o2b, mut t2b) = (vec![None; o.len()], vec![None; t.len()]);
        for (bi, oi) in pair(b, &bid, o, &oid, &|_| true).into_iter().enumerate() {
            if let Some(slot) = oi.and_then(|i| o2b.get_mut(i)) {
                *slot = Some(bi);
            }
        }
        for (bi, ti) in pair(b, &bid, t, &tid, &|_| true).into_iter().enumerate() {
            if let Some(slot) = ti.and_then(|i| t2b.get_mut(i)) {
                *slot = Some(bi);
            }
        }
        let b2t: HashMap<usize, usize> = t2b
            .iter()
            .enumerate()
            .filter_map(|(ti, bi)| bi.map(|bi| (bi, ti)))
            .collect();
        let added = |list: &[Option<usize>]| -> Vec<usize> {
            list.iter()
                .enumerate()
                .filter(|(_, bi)| bi.is_none())
                .map(|(i, _)| i)
                .collect()
        };
        let mut o2t: Vec<Option<usize>> = o2b
            .iter()
            .map(|bi| bi.and_then(|bi| b2t.get(&bi).copied()))
            .collect();
        let mut twins: HashSet<usize> = HashSet::new();
        for (oi, ti) in both_added(at.prop, (o, &oid, &added(&o2b)), (t, &tid, &added(&t2b))) {
            if oid.get(oi) != tid.get(ti) {
                twins.insert(oi);
            }
            if let Some(slot) = o2t.get_mut(oi) {
                *slot = Some(ti);
            }
        }
        // ours' items are numbered by their place, theirs' own after them
        let t2o: HashMap<usize, usize> = o2t
            .iter()
            .enumerate()
            .filter_map(|(oi, ti)| ti.map(|ti| (ti, oi)))
            .collect();
        let number = |ti: usize| t2o.get(&ti).copied().unwrap_or(o.len().saturating_add(ti));
        let mut merged: HashMap<usize, Out<'a>> = HashMap::new();
        for (oi, ov) in o.iter().enumerate() {
            let bv = o2b.get(oi).copied().flatten().and_then(|i| b.get(i));
            let tv = o2t.get(oi).copied().flatten().and_then(|i| t.get(i));
            let id = oid.get(oi).map(Cow::as_ref).unwrap_or_default();
            let item = match (bv, tv) {
                (None, None) => Some(Out::Is(ov)),
                (Some(_), None) if self.keep.is_some_and(|k| k(at.prop, id)) => Some(Out::Is(ov)),
                (Some(bv), None) if !changed(at.prop, bv, ov) => {
                    self.taken = true;
                    None
                }
                (Some(_), None) => self.deleted(&here, id, bv, Some(ov), None),
                (bv, Some(tv)) => {
                    let at = At {
                        path: &item_path(&here, id),
                        prop: "",
                        depth: at.depth.saturating_add(1),
                        within: within(at.prop, id, twins.contains(&oi)),
                    };
                    self.value(at, bv, Some(ov), Some(tv))
                }
            };
            if let Some(item) = item {
                merged.insert(oi, item);
            }
        }
        for (ti, tv) in t.iter().enumerate() {
            if t2o.contains_key(&ti) {
                continue;
            }
            let id = tid.get(ti).map(Cow::as_ref).unwrap_or_default();
            let item = match t2b.get(ti).copied().flatten().and_then(|i| b.get(i)) {
                None => {
                    self.taken = true;
                    Out::Is(tv)
                }
                Some(_) if self.keep.is_some_and(|k| k(at.prop, id)) => {
                    self.taken = true;
                    Out::Is(tv)
                }
                Some(bv) if !changed(at.prop, bv, tv) => continue,
                Some(bv) => match self.deleted(&here, id, Some(bv), None, Some(tv)) {
                    Some(item) => item,
                    None => continue,
                },
            };
            merged.insert(number(ti), item);
        }
        // the order
        let numbered = NUMBERED.contains(&at.prop) && [b, o, t].iter().all(|a| ordinals(a).is_some());
        let sorted = |items: &[Tree<'_>]| -> Vec<usize> {
            let mut at: Vec<usize> = (0..items.len()).collect();
            if let (true, Some(n)) = (numbered, ordinals(items)) {
                at.sort_by_key(|&i| n.get(i).copied());
            }
            at
        };
        let b2o: HashMap<usize, usize> = o2b
            .iter()
            .enumerate()
            .filter_map(|(oi, bi)| bi.map(|bi| (bi, oi)))
            .collect();
        let there = |i: &usize| merged.contains_key(i);
        let base_order: Vec<usize> = sorted(b)
            .into_iter()
            .filter_map(|bi| {
                b2o.get(&bi)
                    .copied()
                    .or_else(|| b2t.get(&bi).map(|&ti| number(ti)))
            })
            .filter(there)
            .collect();
        let ours_order: Vec<usize> = sorted(o).into_iter().filter(there).collect();
        let theirs_order: Vec<usize> = sorted(t).into_iter().map(number).filter(there).collect();
        let name = |i: usize| -> String {
            let id = oid
                .get(i)
                .or_else(|| i.checked_sub(o.len()).and_then(|i| tid.get(i)));
            id.map(Cow::to_string).unwrap_or_default()
        };
        let order = merge_order(
            &base_order,
            &ours_order,
            &theirs_order,
            self.live || ORDERED.contains(&at.prop) || is_fields(o) || is_fields(t),
            &name,
        );
        let mine: HashSet<usize> = ours_order.iter().copied().collect();
        if !order
            .items
            .iter()
            .filter(|i| mine.contains(i))
            .eq(ours_order.iter())
        {
            self.taken = true;
        }
        let list = |items: &[usize]| -> Vec<Out<'a>> {
            let items: Vec<Out<'a>> = items.iter().filter_map(|i| merged.get(i).cloned()).collect();
            if numbered { renumber(items) } else { items }
        };
        let ours = Out::Array(list(&order.items));
        let Some(theirs_way) = &order.theirs else {
            return Some(ours);
        };
        let names = |items: &[usize]| Some(Value::from(items.iter().map(|&i| name(i)).collect::<Vec<_>>()));
        let (path, property) = if NAMES.contains(&at.prop) {
            (at.path.to_string(), at.prop.to_string())
        } else {
            (here, "order".to_string())
        };
        let conflict = Conflict {
            path,
            property,
            base: names(&base_order),
            ours: names(&ours_order),
            theirs: names(&theirs_order),
        };
        let theirs = Out::Array(list(theirs_way));
        self.conflict(conflict, Some(Box::new(ours)), Some(Box::new(theirs)))
    }

    fn by_index<'a>(
        &mut self,
        path: &str,
        depth: usize,
        b: &'a [Tree<'a>],
        o: &'a [Tree<'a>],
        t: &'a [Tree<'a>],
    ) -> Option<Out<'a>> {
        let objects = |a: &[Tree<'_>]| a.iter().all(|v| v.members().is_some());
        if b.len() != o.len() || o.len() != t.len() || ![b, o, t].iter().all(|a| objects(a)) {
            return None;
        }
        let mut out = Vec::with_capacity(o.len());
        for (i, ((b, o), t)) in b.iter().zip(o).zip(t).enumerate() {
            let at = At {
                path: &format!("{path}[{i}]"),
                prop: "",
                depth: depth.saturating_add(1),
                within: Within::Plain,
            };
            out.extend(self.value(at, Some(b), Some(o), Some(t)));
        }
        Some(Out::Array(out))
    }

    /// An item one side deleted and the other changed.
    fn deleted<'a>(
        &mut self,
        path: &str,
        id: &str,
        b: Node<'a>,
        o: Node<'a>,
        t: Node<'a>,
    ) -> Option<Out<'a>> {
        let conflict = Conflict {
            path: item_path(path, id),
            property: "object".to_string(),
            base: shown(b),
            ours: shown(o),
            theirs: shown(t),
        };
        self.conflict(conflict, boxed(o), boxed(t))
    }
}

fn item_path(path: &str, id: &str) -> String {
    /// Longest identity shown (a selector is JSON).
    const MAX: usize = 120;
    if id.is_empty() {
        return path.to_string();
    }
    match id.char_indices().nth(MAX) {
        Some((cut, _)) => format!("{path}[{}…]", id.get(..cut).unwrap_or_default()),
        None => format!("{path}[{id}]"),
    }
}

fn within(prop: &str, id: &str, twin: bool) -> Within {
    if twin {
        Within::Twin
    } else if NUMBERED.contains(&prop) {
        Within::Numbered
    } else if prop == "annotations" && TOOL_STAMPS.contains(&id) {
        Within::ToolStamp
    } else if prop == "annotations" && id == QUERY_ORDER {
        Within::QueryOrder
    } else {
        Within::Plain
    }
}

/// A value whose two changes are no conflict: whether theirs' is the one to keep.
fn settled(at: At<'_>, b: Node<'_>, o: Node<'_>, t: Node<'_>) -> Option<bool> {
    let ours = Some(false);
    match (at.prop, at.within) {
        ("name" | "lineageTag", Within::Twin) => ours,
        // two people added one object: its tag was drawn at random on each side
        ("lineageTag", _) if b.is_none() => ours,
        // the place of the item is merged with the order of its list
        ("ordinal", Within::Numbered) => ours,
        (_, Within::ToolStamp) => ours,
        ("$schema", _) => newer(o, t).or(ours),
        ("compatibilityLevel", _) => newer(o, t),
        ("version", _) if at.path.is_empty() => newer(o, t),
        (p, _) if VIEW_STATE.contains(&p) || crate::json::NOISE.contains(&p) => ours,
        _ => None,
    }
}

/// Whether theirs is the later of two versions of one format, or level; `None` when they do not
/// compare.
fn newer(o: Node<'_>, t: Node<'_>) -> Option<bool> {
    let (o, t) = (o?, t?);
    if let (Ok(o), Ok(t)) = (o.raw.parse::<u64>(), t.raw.parse::<u64>()) {
        return Some(t > o);
    }
    /// The numbers of `2.1.0` in a text, and the text without them.
    fn parts(s: &str) -> Option<(String, Vec<u64>)> {
        let mut found = None;
        let rest: Vec<&str> = s
            .split('/')
            .filter(|p| {
                let n: Option<Vec<u64>> = p.split('.').map(|n| n.parse().ok()).collect();
                let is = found.is_none() && p.contains('.') && n.is_some();
                if is {
                    found = n;
                }
                !is
            })
            .collect();
        Some((rest.join("/"), found?))
    }
    let ((or, ov), (tr, tv)) = (parts(&o.text()?)?, parts(&t.text()?)?);
    (or == tr).then_some(tv > ov)
}

/// Whether an array lists the fields of a visual: `projections`, or in a legacy report the name of
/// their role.
fn is_fields(a: &[Tree<'_>]) -> bool {
    !a.is_empty() && a.iter().all(|v| v.get("queryRef").is_some())
}

/// What an item of the array `prop` is known by.
fn identity<'a>(prop: &str, v: &Tree<'a>) -> Option<Cow<'a, str>> {
    if NAMES.contains(&prop) {
        return v.text();
    }
    let members = v.members()?;
    match prop {
        "nodes" => v.text_of("nodeIndex").or_else(|| v.text_of("name")),
        "visualInteractions" => Some(Cow::Owned(format!(
            "{} -> {}",
            v.text_of("source")?,
            v.text_of("target")?
        ))),
        "visualContainers" => {
            let config = v.text_of("config")?;
            let config: Value = serde_json::from_str(&config).ok()?;
            Some(Cow::Owned(config.get("name")?.as_str()?.to_string()))
        }
        _ => ["queryRef", "name", "Name", "memberName"]
            .iter()
            .find_map(|k| v.text_of(k))
            .or_else(|| {
                // an entry of a formatting object: what it applies to
                let formatting = members
                    .iter()
                    .all(|m| matches!(m.key.as_ref(), "properties" | "selector"));
                formatting.then(|| {
                    v.get("selector")
                        .map_or(Cow::Borrowed(""), |s| Cow::Owned(s.value().to_string()))
                })
            }),
    }
}

/// The identities of an array's items, if every item has one and none repeats.
fn identities<'a>(prop: &str, a: &[Tree<'a>]) -> Option<Vec<Cow<'a, str>>> {
    let ids: Vec<Cow<'a, str>> = a.iter().map(|v| identity(prop, v)).collect::<Option<_>>()?;
    let mut seen = HashSet::new();
    ids.iter().all(|id| seen.insert(id.as_ref())).then_some(ids)
}

/// Pairs items of `a` with items of `b` (those `free` says): one identity under one `lineageTag`,
/// then one tag under two names (a rename), then one identity under two tags (made again).
fn pair(
    a: &[Tree<'_>],
    aid: &[Cow<'_, str>],
    b: &[Tree<'_>],
    bid: &[Cow<'_, str>],
    free: &dyn Fn(usize) -> bool,
) -> Vec<Option<usize>> {
    let tags = |items: &[Tree<'_>]| -> Vec<Option<String>> {
        items
            .iter()
            .map(|v| {
                v.text_of("lineageTag")
                    .or_else(|| v.text_of("lineage_tag"))
                    .map(Cow::into_owned)
            })
            .collect()
    };
    let (ta, tb) = (tags(a), tags(b));
    let by_id: HashMap<&str, usize> = bid
        .iter()
        .enumerate()
        .filter(|(i, _)| free(*i))
        .map(|(i, k)| (k.as_ref(), i))
        .collect();
    let named = |i: usize| aid.get(i).and_then(|k| by_id.get(k.as_ref())).copied();
    let mut res: Vec<Option<usize>> = (0..a.len())
        .map(|i| {
            named(i).filter(|&j| match (ta.get(i), tb.get(j)) {
                (Some(Some(x)), Some(Some(y))) => x == y,
                _ => true,
            })
        })
        .collect();
    let mut used: HashSet<usize> = res.iter().flatten().copied().collect();
    let alone = |tags: &[Option<String>], skip: &dyn Fn(usize) -> bool| -> HashMap<String, Option<usize>> {
        let mut m: HashMap<String, Option<usize>> = HashMap::new();
        for (i, tag) in tags.iter().enumerate() {
            if let (false, Some(tag)) = (skip(i), tag) {
                m.entry(tag.clone()).and_modify(|e| *e = None).or_insert(Some(i));
            }
        }
        m
    };
    let left = alone(&ta, &|i| res.get(i).copied().flatten().is_some());
    let right = alone(&tb, &|j| used.contains(&j) || !free(j));
    for (tag, i) in left {
        if let (Some(i), Some(Some(j))) = (i, right.get(&tag))
            && let Some(slot) = res.get_mut(i)
        {
            *slot = Some(*j);
            used.insert(*j);
        }
    }
    for (i, slot) in res.iter_mut().enumerate() {
        if slot.is_none()
            && let Some(j) = named(i)
            && used.insert(j)
        {
            *slot = Some(j);
        }
    }
    res
}

type Side<'s, 'a> = (&'s [Tree<'a>], &'s [Cow<'a, str>], &'s [usize]);

/// The items both sides added: under one identity, or relationships between the same columns
/// (their names are drawn at random).
fn both_added(prop: &str, ours: Side<'_, '_>, theirs: Side<'_, '_>) -> Vec<(usize, usize)> {
    let mut left: HashMap<&str, usize> = theirs
        .2
        .iter()
        .filter_map(|&i| Some((theirs.1.get(i)?.as_ref(), i)))
        .collect();
    let mut out = Vec::new();
    let mut alone = Vec::new();
    for &oi in ours.2 {
        match ours.1.get(oi).and_then(|k| left.remove(k.as_ref())) {
            Some(ti) => out.push((oi, ti)),
            None => alone.push(oi),
        }
    }
    if prop == "relationships" {
        let ends = |v: &Tree<'_>| -> Option<[String; 4]> {
            let end = |k: &str| v.text_of(k).map(|s| s.to_lowercase());
            Some([
                end("fromTable")?,
                end("fromColumn")?,
                end("toTable")?,
                end("toColumn")?,
            ])
        };
        let mut by_ends: HashMap<[String; 4], usize> = left
            .into_values()
            .filter_map(|i| Some((ends(theirs.0.get(i)?)?, i)))
            .collect();
        for oi in alone {
            if let Some(ti) = ours.0.get(oi).and_then(ends).and_then(|e| by_ends.remove(&e)) {
                out.push((oi, ti));
            }
        }
    }
    out
}

/// The `ordinal` of every item, when each has one.
fn ordinals(items: &[Tree<'_>]) -> Option<Vec<u64>> {
    items
        .iter()
        .map(|v| v.get("ordinal").and_then(|n| n.raw.parse().ok()))
        .collect()
}

/// Items numbered again by their place, when their own numbers do not follow it.
fn renumber(items: Vec<Out<'_>>) -> Vec<Out<'_>> {
    fn number(v: &Out<'_>) -> Option<u64> {
        match v {
            Out::Is(t) => t.get("ordinal")?.raw.parse().ok(),
            Out::Object(m) => m.iter().find_map(|(k, v)| match v {
                Out::Is(t) if *k == "\"ordinal\"" => t.raw.parse().ok(),
                _ => None,
            }),
            // an item one side deleted
            Out::Conflict { ours, theirs } => match (ours, theirs) {
                (Some(v), None) | (None, Some(v)) => number(v),
                _ => None,
            },
            _ => None,
        }
    }
    fn numbered(v: Out<'_>, i: usize) -> Out<'_> {
        let members = match v {
            Out::Is(t) => t
                .members()
                .unwrap_or_default()
                .iter()
                .map(|m| (m.raw, Out::Is(&m.value)))
                .collect(),
            Out::Object(m) => m,
            Out::Conflict { ours, theirs } => {
                return Out::Conflict {
                    ours: ours.map(|v| Box::new(numbered(*v, i))),
                    theirs: theirs.map(|v| Box::new(numbered(*v, i))),
                };
            }
            other => return other,
        };
        Out::Object(
            members
                .into_iter()
                .map(|(k, v)| {
                    let v = if k == "\"ordinal\"" {
                        Out::Text(i.to_string())
                    } else {
                        v
                    };
                    (k, v)
                })
                .collect(),
        )
    }
    let numbers: Option<Vec<u64>> = items.iter().map(number).collect();
    let follow = numbers.is_some_and(|n| n.iter().zip(n.iter().skip(1)).all(|(a, b)| a < b));
    if follow {
        return items;
    }
    items
        .into_iter()
        .enumerate()
        .map(|(i, v)| numbered(v, i))
        .collect()
}

#[cfg(test)]
#[path = "merge_tests.rs"]
mod tests;
