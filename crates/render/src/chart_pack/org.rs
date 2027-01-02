//! BIcraft Org Chart (docs/formats/chart-pack.md "Organization chart"): a hierarchy from id and
//! parent id columns drawn as a compact tidy tree, top-down or left to right, by itself where
//! more names stand whole (or with the leaves in equal slots), each node a box with its label (and value), collapsible; a tree larger than the visual is moved. The Rust twin of `crates/engine/src/chart_pack/org.ts`.

use std::collections::{HashMap, HashSet};

use serde_json::{Value, json};

use super::table::{BAR, Scroll, scroll_bar};
use super::{
    Out, PAD, cell_label, cell_num, cell_text, circle, est, fit, highlighted, hl_num, line, link_ink,
    look_of, opt_bool, opt_color, opt_enum, opt_num, opt_texts, options_of, outlined, rect, respelled_in,
    rows_of, text, text_in, two_lines,
};
use crate::hits::ScrollView;
use crate::inks::Ink;
use crate::look::{mix, text_w};
use crate::named::Named;
use crate::spec::{Prim, dressed, fmt_auto, local_num, styled};

pub use crate::cuts::MAX_ROWS;
/// Most nodes drawn.
pub const MAX_NODES: usize = 1000;
/// Most ids kept in the toggled list.
pub const MAX_TOGGLED: usize = 500;

/// The smallest box a tree is shrunk to so that all of it fits (a box is also high enough for its
/// label): a larger tree is moved instead.
const MIN_BOX: (f64, f64) = (32.0, 16.0);
/// The part of a box under its button.
const BUTTON: f64 = 7.0;
/// The smallest box of a tree that is moved: it has the room to be read (its value too).
const ROOMY_BOX: (f64, f64) = (72.0, 30.0);
/// The widest box, wider for a name that needs it, and the highest, higher for one on two lines.
const WIDE: (f64, f64) = (160.0, 220.0);
const HIGH: f64 = 44.0;
/// Which way the tree grows (`auto`: down, unless more names are whole from left to right).
const DIRECTIONS: &[&str] = &["auto", "down", "across"];
/// The pixels one step of a tree's scroll bars moves it.
pub const STEP: f64 = 8.0;
/// Longest image URL drawn (about 370 KB of picture).
pub const MAX_IMAGE_URL: usize = 500_000;

/// Whether an image cell holds a picture the visual draws: a `data:` URL of a PNG, JPEG, GIF or
/// WebP picture in Base64, which needs no web access; anything else (a web address, an SVG, a
/// name) keeps the node's placeholder.
pub fn is_picture(v: Option<&Value>) -> bool {
    let Some(url) = v.and_then(Value::as_str).filter(|s| s.len() <= MAX_IMAGE_URL) else {
        return false;
    };
    let Some((kind, data)) = url
        .strip_prefix("data:image/")
        .and_then(|r| r.split_once(";base64,"))
    else {
        return false;
    };
    let body = data.strip_suffix("==").or(data.strip_suffix('=')).unwrap_or(data);
    matches!(kind, "png" | "jpeg" | "gif" | "webp")
        && !body.is_empty()
        && body
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || c == b'+' || c == b'/')
}

/// A node's colours: its own, its card's fill and edge, the gradient's top, its inks.
struct Paint {
    color: String,
    fill: String,
    edge: String,
    grad: String,
    ink: String,
    value_ink: String,
}

struct Node {
    id: String,
    label: String,
    value: Option<f64>,
    row: usize,
    parent: Option<usize>,
    kids: Vec<usize>,
    tree: Vec<usize>,
    depth: usize,
    shown: Vec<usize>,
    /// Its image cell is a non-empty text (the `image` role).
    image: bool,
    /// That text is a picture the visual draws ([`is_picture`]).
    picture: bool,
    x: f64,
}

/// The rows of the nodes drawn when there are more than [`MAX_NODES`]: level by level from the roots, in
/// the order of the rows, so that no node is drawn without the parent it has; then those of a cycle.
/// `None`: all of them.
fn top_of(rows: &[&[Value]]) -> Option<HashSet<usize>> {
    let mut place: HashMap<String, usize> = HashMap::new();
    let mut nodes: Vec<(usize, String)> = Vec::new();
    for (i, r) in rows.iter().enumerate() {
        let id = cell_text(r.first());
        if !id.is_empty() && !place.contains_key(&id) {
            place.insert(id, nodes.len());
            nodes.push((i, cell_text(r.get(1))));
        }
    }
    if nodes.len() <= MAX_NODES {
        return None;
    }
    let mut kids: Vec<Vec<usize>> = vec![Vec::new(); nodes.len()];
    let mut order: Vec<usize> = Vec::with_capacity(nodes.len());
    for (n, (_, parent)) in nodes.iter().enumerate() {
        match place
            .get(parent)
            .filter(|p| **p != n)
            .and_then(|p| kids.get_mut(*p))
        {
            Some(k) => k.push(n),
            None => order.push(n),
        }
    }
    let mut at = 0;
    while let Some(n) = order.get(at).copied().filter(|_| order.len() < MAX_NODES) {
        order.extend(kids.get(n).into_iter().flatten());
        at += 1;
    }
    let mut out: HashSet<usize> = order
        .iter()
        .take(MAX_NODES)
        .filter_map(|n| Some(nodes.get(*n)?.0))
        .collect();
    for (row, _) in &nodes {
        if out.len() >= MAX_NODES {
            break;
        }
        out.insert(*row);
    }
    Some(out)
}

/// The avatar of a node with an image in a box `bw` × `bh` whose left edge is `left`: its
/// circle's centre and radius, or `None` when the box is too small (less than 20 px high, or less
/// than 24 px left for the text beside it).
pub(crate) fn avatar_of(left: f64, top: f64, bw: f64, bh: f64, strip: f64) -> Option<(f64, f64, f64)> {
    let r = f64::min(16.0, (bh - 8.0) / 2.0);
    if bh < 20.0 || bw - 8.0 - strip - (2.0 * r + 6.0) < 24.0 {
        return None;
    }
    Some((left + strip + 6.0 + r, top + bh / 2.0, r))
}

/// Places the subtrees of `list` left to right, one unit at least between any two nodes of a
/// level, in the least width. `lc` and `rc` are each subtree's left and right contours (by depth
/// below its root, relative to the root); `off` gets each root's place, relative to the first.
/// Returns the merged contours.
///
/// Each subtree is packed as far left as those before it allow, then as far right as those after
/// it allow without widening the row. One with no play between the two holds its place; the ones
/// between two of those share the room evenly, and never closer than the contours allow.
fn place(list: &[usize], lc: &[Vec<f64>], rc: &[Vec<f64>], off: &mut [f64]) -> (Vec<f64>, Vec<f64>) {
    let empty: Vec<f64> = Vec::new();
    let l_of = |k: usize| lc.get(k).unwrap_or(&empty);
    let r_of = |k: usize| rc.get(k).unwrap_or(&empty);
    // the least place of subtree `k` right of the contour `right`
    let after = |right: &[f64], k: usize| {
        right
            .iter()
            .zip(l_of(k))
            .map(|(a, b)| a + 1.0 - b)
            .reduce(f64::max)
            .unwrap_or(0.0)
    };
    // the subtree `k` at `s` joins a contour: its levels replace the contour's
    let join = |side: &mut Vec<f64>, own: &[f64], s: f64| {
        for (d, v) in own.iter().enumerate() {
            match side.get_mut(d) {
                Some(x) => *x = s + v,
                None => side.push(s + v),
            }
        }
    };
    let mut right: Vec<f64> = Vec::new();
    let mut lo: Vec<f64> = Vec::with_capacity(list.len());
    for &k in list {
        let s = after(&right, k);
        join(&mut right, r_of(k), s);
        lo.push(s);
    }
    let mut left: Vec<f64> = Vec::new();
    let mut hi = lo.clone();
    for (i, &k) in list.iter().enumerate().rev() {
        let s = left
            .iter()
            .zip(r_of(k))
            .map(|(a, b)| a - 1.0 - b)
            .reduce(f64::min)
            .unwrap_or_else(|| lo.get(i).copied().unwrap_or(0.0));
        join(&mut left, l_of(k), s);
        if let Some(h) = hi.get_mut(i) {
            *h = s;
        }
    }
    let at = |v: &[f64], i: usize| v.get(i).copied().unwrap_or(0.0);
    let last = list.len().saturating_sub(1);
    let holds = |i: usize| i == 0 || i >= last || at(&hi, i) - at(&lo, i) < 1e-6;
    let (mut left, mut right): (Vec<f64>, Vec<f64>) = (Vec::new(), Vec::new());
    // the held subtrees around the one being placed
    let (mut from, mut to) = (0usize, 0usize);
    for (i, &k) in list.iter().enumerate() {
        if holds(i) {
            from = i;
            to = (i + 1..list.len()).find(|j| holds(*j)).unwrap_or(last);
        }
        let mut s = at(&lo, i);
        if !holds(i) {
            let share = (i - from) as f64 / (to - from).max(1) as f64;
            let want = s + (at(&hi, i) - s) * share;
            s = f64::min(at(&hi, i), f64::max(after(&right, k), want));
        }
        if let Some(o) = off.get_mut(k) {
            *o = s;
        }
        join(&mut right, r_of(k), s);
        let start = left.len();
        left.extend(l_of(k).iter().skip(start).map(|v| s + v));
    }
    (left, right)
}

/// The compact tidy tree: children before parents, each node's children placed by [`place`] and
/// the node at the middle of its first and last child, then the roots placed the same way. Sets
/// every shown node's `x` (the leftmost 0) and returns the width in units.
fn tidy(nodes: &mut [Node], vis: &[usize], roots: &[usize]) -> f64 {
    let mut lc: Vec<Vec<f64>> = vec![Vec::new(); nodes.len()];
    let mut rc: Vec<Vec<f64>> = vec![Vec::new(); nodes.len()];
    let mut off: Vec<f64> = vec![0.0; nodes.len()];
    for &n in vis.iter().rev() {
        let Some(kids) = nodes.get(n).map(|node| node.shown.clone()) else {
            continue;
        };
        let (l, r) = if kids.is_empty() {
            (vec![0.0], vec![0.0])
        } else {
            let (l, r) = place(&kids, &lc, &rc, &mut off);
            let at = |k: Option<&usize>| k.and_then(|k| off.get(*k)).copied().unwrap_or(0.0);
            let mid = (at(kids.first()) + at(kids.last())) / 2.0;
            for k in &kids {
                if let Some(o) = off.get_mut(*k) {
                    *o -= mid;
                }
            }
            (
                std::iter::once(0.0).chain(l.iter().map(|v| v - mid)).collect(),
                std::iter::once(0.0).chain(r.iter().map(|v| v - mid)).collect(),
            )
        };
        if let Some(x) = lc.get_mut(n) {
            *x = l;
        }
        if let Some(x) = rc.get_mut(n) {
            *x = r;
        }
    }
    place(roots, &lc, &rc, &mut off);
    for &n in roots {
        if let (Some(node), Some(o)) = (nodes.get_mut(n), off.get(n)) {
            node.x = *o;
        }
    }
    for &n in vis {
        let Some((x, kids)) = nodes.get(n).map(|node| (node.x, node.shown.clone())) else {
            continue;
        };
        for k in kids {
            if let (Some(kn), Some(o)) = (nodes.get_mut(k), off.get(k)) {
                kn.x = x + o;
            }
        }
    }
    let lo = vis
        .iter()
        .filter_map(|n| nodes.get(*n))
        .map(|n| n.x)
        .fold(f64::INFINITY, f64::min);
    let hi = vis
        .iter()
        .filter_map(|n| nodes.get(*n))
        .map(|n| n.x)
        .fold(f64::NEG_INFINITY, f64::max);
    for &n in vis {
        if let Some(node) = nodes.get_mut(n) {
            node.x -= lo;
        }
    }
    hi - lo + 1.0
}

/// Lays out `{rows: [[id, parent, label, value]], options}` in a `w`×`h` visual.
pub fn layout(input: &Value, w: f64, h: f64) -> Out {
    let o = options_of(input);
    let lk = look_of(input);
    let own = opt_color(o, "color", "");
    let color0 = if own.is_empty() { lk.color(0) } else { own.clone() };
    // Modern and Bold give each branch under a root its own colour, unless one colour is set
    let by_branch = own.is_empty() && !lk.minimal();
    // Minimal: a solid box with white text; Modern: a tinted card with an accent strip and the
    // look's inks; Bold: a solid shaded card, its ink white or dark as reads best
    let modern = !lk.minimal() && !lk.bold();
    let tint = if lk.night {
        lk.surface.clone()
    } else {
        "#FFFFFF".to_string()
    };
    let paint = |color: String| -> Paint {
        let (fill, edge) = if modern {
            (mix(&color, &tint, 0.88), mix(&color, &tint, 0.6))
        } else {
            (color.clone(), mix(&color, "#000000", 0.2))
        };
        let grad = if lk.bold() {
            lk.grad_top(&color)
        } else {
            String::new()
        };
        let auto_ink = if lk.minimal() {
            lk.since(lk.on(&color, &color), "#FFFFFF".to_string())
        } else if modern {
            lk.label.to_string()
        } else {
            lk.on(if grad.is_empty() { &color } else { &grad }, &color)
        };
        let ink = opt_color(o, "textColor", &auto_ink);
        let value_ink = if modern && opt_color(o, "textColor", "").is_empty() {
            lk.text.to_string()
        } else {
            ink.clone()
        };
        Paint {
            color,
            fill,
            edge,
            grad,
            ink,
            value_ink,
        }
    };
    let (label_weight, link) = if lk.minimal() {
        (400, 1.0)
    } else {
        (lk.value_weight(), if lk.staged() { 3.0 } else { 1.5 })
    };
    let link = opt_num(o, "linkWidth", 0.5, 10.0, link);
    let link_ink = opt_color(o, "linkColor", &link_ink(&lk));
    // the Data labels card: the values (show, colour, units, decimals) and the font of names and
    // values
    let tl = text_in(
        input,
        "labels",
        opt_num(o, "fontSize", 8.0, 24.0, lk.name.min(12.0)),
        &lk.text,
    );
    let size = tl.set.size;
    let show_values = tl.shown(opt_bool(o, "showValues", true));
    let levels = opt_num(o, "levels", 0.0, 20.0, 0.0).floor() as usize;
    let compact = opt_bool(o, "compact", true);
    let mut out = Out::default();
    let mut nodes: Vec<Node> = Vec::new();
    let mut index: HashMap<String, usize> = HashMap::new();
    let mut parents: Vec<String> = Vec::new();
    let mut left: HashSet<String> = HashSet::new();
    let rows = rows_of(input, MAX_ROWS);
    let kept = top_of(&rows);
    for (i, r) in rows.into_iter().enumerate() {
        let id = cell_text(r.first());
        if id.is_empty() || index.contains_key(&id) {
            continue;
        }
        if kept.as_ref().is_some_and(|k| !k.contains(&i)) {
            left.insert(id);
            continue;
        }
        let label = if cell_text(r.get(2)).is_empty() {
            String::new()
        } else {
            cell_label(input, 2, r.get(2))
        };
        index.insert(id.clone(), nodes.len());
        parents.push(cell_text(r.get(1)));
        nodes.push(Node {
            label: if label.is_empty() {
                cell_label(input, 0, r.first())
            } else {
                label
            },
            id,
            value: cell_num(r.get(3)),
            image: !cell_text(r.get(4)).is_empty(),
            picture: is_picture(r.get(4)),
            row: i,
            parent: None,
            kids: Vec::new(),
            tree: Vec::new(),
            depth: 0,
            shown: Vec::new(),
            x: 0.0,
        });
    }
    out.cuts.add("Nodes not drawn: {0}", left.len());
    if nodes.is_empty() {
        out.cuts.nothing(false);
        return out;
    }
    for (i, p) in parents.iter().enumerate() {
        if let Some(&p) = index.get(p)
            && p != i
        {
            if let Some(n) = nodes.get_mut(i) {
                n.parent = Some(p);
            }
            if let Some(n) = nodes.get_mut(p) {
                n.kids.push(i);
            }
        }
    }
    // the tree: from each root (no known parent) in order, then from each node a cycle kept
    // unreached; a node's tree children are its children not reached yet
    let mut seen = vec![false; nodes.len()];
    let mut roots: Vec<usize> = Vec::new();
    for pass in 0..2 {
        for i in 0..nodes.len() {
            let has_parent = nodes.get(i).is_some_and(|n| n.parent.is_some());
            if seen.get(i).copied().unwrap_or(true) || (pass == 0 && has_parent) {
                continue;
            }
            roots.push(i);
            if let Some(s) = seen.get_mut(i) {
                *s = true;
            }
            let mut stack = vec![i];
            while let Some(n) = stack.pop() {
                let (kids, depth) = match nodes.get(n) {
                    Some(node) => (node.kids.clone(), node.depth),
                    None => continue,
                };
                let mut fresh = Vec::new();
                for k in kids {
                    if seen.get(k) == Some(&false) {
                        if let Some(s) = seen.get_mut(k) {
                            *s = true;
                        }
                        if let Some(kn) = nodes.get_mut(k) {
                            kn.depth = depth + 1;
                        }
                        fresh.push(k);
                    }
                }
                stack.extend(fresh.iter().rev());
                if let Some(node) = nodes.get_mut(n) {
                    node.tree = fresh;
                }
            }
        }
    }
    // what is shown: a node is open when its depth is within `levels` (0: all), toggled otherwise
    let toggled: HashSet<String> = respelled_in(
        input,
        opt_texts(o, "toggled", MAX_TOGGLED),
        nodes.iter().map(|n| n.id.as_str()),
    )
    .into_iter()
    .collect();
    let mut vis: Vec<usize> = Vec::new();
    let mut stack: Vec<usize> = roots.iter().rev().copied().collect();
    let mut depths = 0usize;
    while let Some(n) = stack.pop() {
        let Some(node) = nodes.get_mut(n) else { continue };
        vis.push(n);
        depths = depths.max(node.depth + 1);
        let by_default = levels == 0 || node.depth + 1 < levels;
        let open = if toggled.contains(&node.id) {
            !by_default
        } else {
            by_default
        };
        node.shown = if open { node.tree.clone() } else { Vec::new() };
        stack.extend(node.shown.iter().rev());
    }
    let units = if compact {
        tidy(&mut nodes, &vis, &roots)
    } else {
        // the visible leaves in equal slots, left to right
        let mut leaves = 0usize;
        for &n in &vis {
            if let Some(node) = nodes.get_mut(n)
                && node.shown.is_empty()
            {
                node.x = leaves as f64;
                leaves += 1;
            }
        }
        let x_of = |nodes: &[Node], k: Option<&usize>| k.and_then(|k| nodes.get(*k)).map_or(0.0, |n| n.x);
        for &n in vis.iter().rev() {
            let (first, last) = match nodes.get(n) {
                Some(node) if !node.shown.is_empty() => {
                    (x_of(&nodes, node.shown.first()), x_of(&nodes, node.shown.last()))
                }
                _ => continue,
            };
            if let Some(node) = nodes.get_mut(n) {
                node.x = (first + last) / 2.0;
            }
        }
        leaves as f64
    };
    let aw = w - 2.0 * PAD;
    let ah = h - 2.0 * PAD;
    if aw < 8.0 || ah < 8.0 {
        return out;
    }
    let levels = depths as f64;
    // the slots and levels of a tree in a room `rw` × `rh`, at least `min` boxes large: a slot's
    // and a level's length, and the tree's width and height. Top-down: the leaves' slots across,
    // the levels down; left to right: the slots down, the levels across
    let sized = |ltr: bool, rw: f64, rh: f64, min: (f64, f64)| {
        if ltr {
            let slot = f64::max(rh / units, min.1 / 0.85);
            let lh = f64::max(rw / levels, min.0 / 0.75);
            (slot, lh, lh * levels, slot * units)
        } else {
            let slot = f64::max(rw / units, min.0 / 0.85);
            let lh = f64::max(rh / levels, min.1 / 0.6);
            (slot, lh, slot * units, lh * levels)
        }
    };
    // top-down, a node's button takes the foot of its box
    let foot_of = |ltr: bool| if ltr { 0.0 } else { BUTTON };
    let min_of = |ltr: bool| {
        let texts = size + if ltr { 4.0 } else { foot_of(ltr) };
        (MIN_BOX.0, f64::max(MIN_BOX.1, texts))
    };
    // what a box has besides its name: its margins, its strip and its avatar
    let strip_of = |bw: f64| if modern && bw >= 16.0 { 4.0 } else { 0.0 };
    let beside = |n: &Node, bw: f64, bh: f64| {
        let av = avatar_of(0.0, 0.0, bw, bh, strip_of(bw)).filter(|_| n.image);
        8.0 + av.map_or(0.0, |(ax, _, ar)| ax + ar + 2.0)
    };
    let shown = || vis.iter().filter_map(|n| nodes.get(*n));
    let longest = shown().map(|n| est(&n.label, size) + if n.image { 48.0 } else { 8.0 });
    let longest = longest.fold(0.0, f64::max);
    let valued = show_values && shown().any(|n| n.value.is_some());
    // a box of a tree's slots and levels
    let box_of = |ltr: bool, slot: f64, lh: f64| {
        let (across, along) = if ltr {
            (lh * 0.75, slot * 0.85)
        } else {
            (slot * 0.85, lh * 0.6)
        };
        let bw = across.min(longest.clamp(WIDE.0, lk.since(WIDE.1, WIDE.0)));
        let texts = size * if valued { 3.3 } else { 2.2 } + foot_of(ltr) + 4.0;
        let high = if longest > bw && !lk.earlier {
            texts.max(HIGH)
        } else {
            HIGH
        };
        (bw, along.min(high))
    };
    // the height a node's name may take, over its value (`valued`) and its button (`foot`)
    let name_high = |bh: f64, foot: f64, valued: bool| {
        // (an earlier version had them on one line)
        lk.since(bh - foot - if valued { size * 1.1 } else { 0.0 }, 0.0)
    };
    let valued_in = |n: &Node, bh: f64, foot: f64| {
        show_values
            && n.value.is_some()
            && bh >= 2.0 * size + 6.0
            && (foot == 0.0 || bh >= 2.15 * size + foot)
    };
    // whether the tree is larger than the visual, and how many of its names are not whole
    let judged = |ltr: bool| {
        let (slot, lh, tw, th) = sized(ltr, aw, ah, min_of(ltr));
        let (bw, bh) = box_of(ltr, slot, lh);
        let cut = |n: &&Node| {
            let foot = if n.tree.is_empty() { 0.0 } else { foot_of(ltr) };
            let high = name_high(bh, foot, valued_in(n, bh, foot));
            bh < size + 2.0 || two_lines(&n.label, size, bw - beside(n, bw, bh), high).join(" ") != n.label
        };
        (tw > aw + 0.01 || th > ah + 0.01, shown().filter(cut).count())
    };
    let ltr = match opt_enum(o, "treeDirection", DIRECTIONS, "auto") {
        "across" => true,
        "down" => false,
        _ => o.get("leftToRight").and_then(Value::as_bool).unwrap_or_else(|| {
            let (moves, cut) = judged(false);
            (moves || cut > 0) && !lk.earlier && {
                let (m, c) = judged(true);
                !m && (moves || c < cut)
            }
        }),
    };
    let foot = foot_of(ltr);
    let mut min = min_of(ltr);
    // the room left by the scroll bars: one along each side the tree is larger than
    let (mut down, mut sideways) = (false, false);
    let (mut vw, mut vh) = (aw, ah);
    let (mut slot, mut lh, mut tw, mut th) = sized(ltr, aw, ah, min);
    for _ in 0..4 {
        let (d, s) = (down || th > vh + 0.01, sideways || tw > vw + 0.01);
        if (d, s) == (down, sideways) {
            break;
        }
        (down, sideways) = (d, s);
        let texts = if show_values && !ltr {
            2.15 * size + foot + 1.0
        } else {
            2.0 * size + 6.0
        };
        min = (ROOMY_BOX.0, f64::clamp(texts, ROOMY_BOX.1, 44.0));
        vw = if down { aw - BAR } else { aw };
        vh = if sideways { ah - BAR } else { ah };
        (slot, lh, tw, th) = sized(ltr, vw, vh, min);
    }
    // a front end that cannot move the tree, or a room smaller than a box: the whole tree
    if opt_bool(o, "whole", false) || vw < min.0 || vh < min.1 {
        (down, sideways) = (false, false);
        (vw, vh) = (aw, ah);
        (slot, lh, _, _) = sized(ltr, aw, ah, (0.0, 0.0));
    }
    let moves = down || sideways;
    let (bw, bh) = box_of(ltr, slot, lh);
    if bw < 2.0 || bh < 2.0 {
        return out;
    }
    // where the tree is moved to, along a side it is larger than: the steps past its start, and
    // the pixels. It starts with its first root in the middle
    let root_at = slot * (roots.first().and_then(|r| nodes.get(*r)).map_or(0.0, |n| n.x) + 0.5);
    let along = |on: bool, tree: f64, room: f64, slots: bool, want: &str| {
        if !on {
            return (0, 0, 0, 0, 0.0);
        }
        let count = (tree / STEP).ceil() as usize;
        let shown = (room / STEP).floor() as usize;
        let middle = if slots {
            ((root_at - room / 2.0) / STEP + 0.5).floor().max(0.0) as usize
        } else {
            0
        };
        let start = ScrollView::first_of(middle, count, shown);
        let first = match input.get(want).and_then(Value::as_f64).filter(|x| x.is_finite()) {
            Some(x) => ScrollView::first_of(x.clamp(0.0, 1e9).floor() as usize, count, shown),
            None => start,
        };
        (
            count,
            shown,
            start,
            first,
            f64::min(first as f64 * STEP, tree - room),
        )
    };
    let (count_x, shown_x, start_x, first_x, dx) = along(sideways, tw, vw, !ltr, "firstAcross");
    let (count_y, shown_y, start_y, first_y, dy) = along(down, th, vh, ltr, "first");
    // a node's box: its centre's x and its top
    let cx = |n: &Node| {
        (if ltr {
            PAD + lh * n.depth as f64 + bw / 2.0
        } else {
            PAD + slot * (n.x + 0.5)
        }) - dx
    };
    let top = |n: &Node| {
        (if ltr {
            PAD + slot * (n.x + 0.5) - bh / 2.0
        } else {
            PAD + lh * n.depth as f64
        }) - dy
    };
    // the part of the visual a tree that moves is seen through
    let (x0, y0, x1, y1) = (PAD, PAD, PAD + vw, PAD + vh);
    let inside = |l: f64, t: f64, r: f64, b: f64| {
        !moves || (l >= x0 - 0.01 && t >= y0 - 0.01 && r <= x1 + 0.01 && b <= y1 + 0.01)
    };
    // a connector (level or upright), cut to that part
    let wire = |out: &mut Out, xa: f64, ya: f64, xb: f64, yb: f64| {
        if !moves {
            out.prims.push(line(xa, ya, xb, yb, &link_ink, link));
            return;
        }
        let (l, r) = (f64::max(f64::min(xa, xb), x0), f64::min(f64::max(xa, xb), x1));
        let (t, b) = (f64::max(f64::min(ya, yb), y0), f64::min(f64::max(ya, yb), y1));
        if l <= r && t <= b && (r > l || b > t) {
            out.prims.push(line(l, t, r, b, &link_ink, link));
        }
    };
    lk.push_card(&mut out.prims, w, h);
    // each node's branch: the rank of its ancestor one level under a root (vis is in
    // preorder; -1 for a root)
    let mut branch: HashMap<usize, i64> = HashMap::new();
    let (mut cur, mut branches) = (-1i64, 0i64);
    for &n in &vis {
        match nodes.get(n).map(|x| x.depth) {
            Some(0) => cur = -1,
            Some(1) => {
                cur = branches;
                branches += 1;
            }
            _ => {}
        }
        branch.insert(n, cur);
    }
    // under Bold the root or the branch named is the one in colour
    let heads = vis.iter().filter_map(|n| nodes.get(*n));
    let heads = heads.filter(|n| n.depth <= 1).map(|n| n.label.as_str());
    let hued = lk.clone().led_by(heads);
    // (a branch takes the colour given to the name of its head)
    let by_name = Named::of(&hued);
    let branch_names: Vec<String> = vis
        .iter()
        .filter_map(|n| nodes.get(*n))
        .filter(|n| n.depth == 1)
        .map(|n| n.label.clone())
        .collect();
    // connectors: the parent's stem, the bar over its children, each child's stem (left to
    // right: from the parent's right edge, the bar left of the children)
    for &n in &vis {
        let Some(node) = nodes.get(n) else { continue };
        if node.shown.is_empty() {
            continue;
        }
        if ltr {
            let right = cx(node) + bw / 2.0;
            let mx = right + (lh - bw) / 2.0;
            let my = |m: &Node| top(m) + bh / 2.0;
            wire(&mut out, right, my(node), mx, my(node));
            if node.shown.len() > 1
                && let (Some(a), Some(b)) = (
                    node.shown.first().and_then(|k| nodes.get(*k)),
                    node.shown.last().and_then(|k| nodes.get(*k)),
                )
            {
                wire(&mut out, mx, my(a), mx, my(b));
            }
            for k in &node.shown {
                if let Some(kn) = nodes.get(*k) {
                    wire(&mut out, mx, my(kn), cx(kn) - bw / 2.0, my(kn));
                }
            }
            continue;
        }
        let mid = top(node) + bh + (lh - bh) / 2.0;
        wire(&mut out, cx(node), top(node) + bh, cx(node), mid);
        if node.shown.len() > 1
            && let (Some(a), Some(b)) = (
                node.shown.first().and_then(|k| nodes.get(*k)),
                node.shown.last().and_then(|k| nodes.get(*k)),
            )
        {
            wire(&mut out, cx(a), mid, cx(b), mid);
        }
        for k in &node.shown {
            if let Some(kn) = nodes.get(*k) {
                wire(&mut out, cx(kn), mid, cx(kn), top(kn));
            }
        }
    }
    // the values' largest size, for automatic display units
    let lang = super::lang_of(input);
    let format = super::format_in(input, 3);
    let unit = super::unit_of(input, format, lang);
    let most = nodes
        .iter()
        .filter_map(|n| n.value)
        .fold(0.0_f64, |m, v| m.max(v.abs()));
    let toggles = bw >= 16.0 && bh >= 12.0;
    for &n in &vis {
        let Some(node) = nodes.get(n) else { continue };
        let (x, y) = (cx(node), top(node));
        // its box, cut to the part seen; what is written on it is drawn when all of it is seen
        let whole = inside(x - bw / 2.0, y, x + bw / 2.0, y + bh);
        let (l, t, seen_w, seen_h) = if whole {
            (x - bw / 2.0, y, bw, bh)
        } else {
            let (l, t) = (f64::max(x - bw / 2.0, x0), f64::max(y, y0));
            (l, t, f64::min(x + bw / 2.0, x1) - l, f64::min(y + bh, y1) - t)
        };
        if seen_w < 2.0 || seen_h < 2.0 {
            continue;
        }
        let own = match branch.get(&n) {
            Some(b) if by_branch => hued.color((b + 1).max(0) as usize),
            _ => color0.clone(),
        };
        let head = branch
            .get(&n)
            .and_then(|b| usize::try_from(*b).ok())
            .and_then(|b| branch_names.get(b));
        let pc = paint(by_name.ink(head.unwrap_or(&node.label), own));
        // a node with an image: a round avatar at the box's left (its picture is drawn over it), the
        // texts centred in the rest of the box
        let strip = strip_of(bw);
        let av = if node.image && whole {
            avatar_of(x - bw / 2.0, y, bw, bh, strip)
        } else {
            None
        };
        // highlighted: a node whose row is not is dimmed (docs/formats/bicraft-visuals.md "Highlights")
        if highlighted(input) && hl_num(input, node.row).is_none() {
            out.hit(node.row as i64, json!({"id": node.id, "fade": true}));
        } else {
            out.hit(node.row as i64, json!({"id": node.id}));
        }
        let (hit_at, first) = (out.hits.len() - 1, out.prims.len());
        if lk.minimal() && !lk.rounded && !lk.shadow {
            // high contrast: an outline, which its texts read on
            let node = rect(l, t, seen_w, seen_h, &pc.color, 1.0).marked(crate::identity::Mark::Plate);
            out.prims.push(outlined(node, o, &lk).inked(Ink::Empty));
        } else {
            let mut card = lk.card(l, t, seen_w, seen_h, &pc.fill, &pc.edge);
            if let Prim::Rect { deco, .. } = &mut card {
                deco.grad = pc.grad.clone();
            }
            out.prims.push(outlined(card, o, &lk).inked(Ink::Empty));
            if modern && bw >= 16.0 && (whole || (l == x - bw / 2.0 && seen_w > 4.0)) {
                out.prims.push(lk.accent(l, t, 4.0, seen_h, &pc.color));
            }
        }
        let mut tx0 = x;
        let mut tw = bw - 8.0;
        if let Some((ax, ay, ar)) = av {
            // the avatar: a tint of the node's colour with the label's first letter, the picture's
            // place (its circle's primitive in the hit)
            if let Some(Value::Object(h)) = out.hits.get_mut(hit_at) {
                h.insert("avatar".into(), json!(out.prims.len()));
                if node.picture {
                    h.insert("picture".into(), json!(true));
                }
            }
            let av_fill = mix(&pc.color, &tint, 0.55);
            out.prims.push(circle(ax, ay, ar, &av_fill, 1.0));
            let first: String = node
                .label
                .chars()
                .next()
                .map(|c| c.to_uppercase().collect())
                .unwrap_or_default();
            out.prims.push(text(
                ax,
                ay,
                first,
                ar.round(),
                &lk.on(&av_fill, &av_fill),
                "middle",
            ));
            let used = ax + ar + 2.0 - (x - bw / 2.0);
            tx0 = x + used / 2.0;
            tw = bw - 8.0 - used;
        }
        if whole && bh >= size + 2.0 {
            let foot = if toggles && !node.tree.is_empty() {
                foot
            } else {
                0.0
            };
            // the texts' middle, raised for texts `up` over it and `down` under it to end over the button
            let mid = |up: f64, down: f64| {
                let over = if foot > 0.0 {
                    bh / 2.0 + down - (bh - foot)
                } else {
                    0.0
                };
                y + bh / 2.0 - over.max(0.0).min((bh / 2.0 - up).max(0.0))
            };
            let value = match node.value {
                Some(v) if valued_in(node, bh, foot) => {
                    let s = super::own_text(input, 3, node.row, v)
                        .or_else(|| crate::bvis::number_text(v, format, lang))
                        .unwrap_or_else(|| local_num(&fmt_auto(v), lang));
                    unit.label(&tl, v, most, lang, s)
                }
                _ => String::new(),
            };
            let names = two_lines(&node.label, size, tw, name_high(bh, foot, !value.is_empty()));
            // the rows' middles, in heights of the text, and how far they reach over and under theirs
            let two = names.len() > 1;
            let (rows, vy, up, down) = match (two, value.is_empty()) {
                (false, true) => ([0.0, 0.0], 0.0, 0.5, 0.5),
                (false, false) => ([-0.55, 0.0], 0.6, 1.05, 1.1),
                (true, true) => ([-0.55, 0.55], 0.0, 1.05, 1.05),
                (true, false) => ([-1.1, 0.0], 1.1, 1.6, 1.6),
            };
            let middle = mid(size * up, size * down);
            for (label, by) in names.into_iter().zip(rows) {
                out.prims.push(styled(
                    text_w(
                        tx0,
                        middle + size * by,
                        label,
                        size,
                        &pc.ink,
                        "middle",
                        0.0,
                        label_weight,
                    ),
                    &tl.set,
                ));
            }
            let vt = fit(&value, size - 1.0, tw);
            if !vt.is_empty() {
                out.prims.push(dressed(
                    text(tx0, middle + size * vy, vt, size - 1.0, &pc.value_ink, "middle"),
                    &tl,
                ));
            }
        }
        // its bar, its avatar and its texts fade with its box
        let more: Vec<usize> = (first + 1..out.prims.len()).collect();
        if !lk.earlier
            && !more.is_empty()
            && let Some(Value::Object(h)) = out.hits.get_mut(hit_at)
        {
            h.insert("more".into(), json!(more));
        }
        // on the box's bottom edge (left to right: its right edge)
        let (tx, ty) = if ltr {
            (x + bw / 2.0, y + bh / 2.0)
        } else {
            (x, y + bh)
        };
        if toggles && !node.tree.is_empty() && inside(tx - 6.5, ty - 6.5, tx + 6.5, ty + 6.5) {
            out.hit(node.row as i64, json!({"id": node.id, "toggle": true}));
            let sign = if node.shown.is_empty() { "+" } else { "−" };
            if lk.minimal() {
                out.prims
                    .push(circle(tx, ty, 6.0, &opt_color(o, "toggleColor", "#605E5C"), 1.0));
                out.prims.push(text(
                    tx,
                    ty,
                    sign.to_string(),
                    10.0,
                    &opt_color(o, "toggleInk", "#FFFFFF"),
                    "middle",
                ));
            } else {
                let fill = opt_color(o, "toggleColor", &pc.color);
                out.prims.push(lk.dot(tx, ty, 6.5, &fill, 1.0));
                let on = opt_color(o, "toggleInk", &lk.on(&fill, &fill));
                out.prims
                    .push(text_w(tx, ty, sign.to_string(), 11.0, &on, "middle", 0.0, 700));
            }
        }
    }
    // the scroll bars of a tree that moves, and the button that takes it back once moved
    let area = [x0, y0, vw, vh];
    for (on, across, first, shown, count, start, bar) in [
        (down, false, first_y, shown_y, count_y, start_y, [x1, y0, BAR, vh]),
        (
            sideways,
            true,
            first_x,
            shown_x,
            count_x,
            start_x,
            [x0, y1, vw, BAR],
        ),
    ] {
        if on {
            let s = Scroll {
                unit: "tree",
                across,
                first,
                shown,
                count,
                per: 1,
                step: STEP,
                area,
                bar,
                thumb: [0.0, 0.0],
                start,
                reversed: false,
            };
            scroll_bar(&mut out, &lk, s);
        }
    }
    let moved = (first_x, first_y) != (start_x, start_y);
    if moved && !opt_bool(o, "still", false) {
        let label = crate::visual_words::word(lang, "Back to the start").to_string();
        let (rw, rh) = (est(&label, lk.name) + 16.0, lk.name + 10.0);
        if rw <= vw && rh <= vh {
            out.hit(-1, json!({"reset": true}));
            out.prims.push(
                lk.card(x1 - rw, y0, rw, rh, &lk.surface, &lk.axis)
                    .inked(Ink::Empty),
            );
            out.prims.push(text(
                x1 - rw / 2.0,
                y0 + rh / 2.0,
                label,
                lk.name,
                &lk.label,
                "middle",
            ));
        }
    }
    out
}
