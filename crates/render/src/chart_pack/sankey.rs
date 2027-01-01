//! BIcraft Sankey (docs/formats/chart-pack.md "Sankey"): weighted links from a source to a
//! destination, through the row's steps when it has some (each consecutive pair a link), nodes in columns by their longest path from a node without incoming
//! links, node heights proportional to the larger of their incoming and outgoing flows, links as
//! ribbons between cubic Bézier edges, the order within each column set by a fixed number of
//! barycentre sweeps. A link that skips columns runs through a waypoint in each column between
//! its ends, the waypoints sorted by the sweeps as nodes are, so it passes between the nodes
//! rather than over them. Labels sit beside their nodes on the outer side (the first column's on
//! the left, the last column's on the right, in margins kept for them), a middle column's on a side
//! clear of the ribbons or else over a halo; a label that would overlap a larger node's label in its
//! column is left out. A link that closes a cycle is left out and counted in a note. Drawn with
//! BIcraft's look (docs/formats/visual-look.md): nodes in its colours, rounded and shaded as its
//! bars, labels bolder in Bold. The Rust twin of `crates/engine/src/chart_pack/sankey.ts`.

use std::collections::{HashMap, HashSet};

use serde_json::{Value, json};

use super::{
    Out, PAD, cell_label, cell_num, cell_text, fit, highlighted, hl_num, lang_of, look_of, opt_bool,
    opt_color, opt_num, options_of, outlined, poly, rect, rows_of, text, text_in,
};
use crate::clear::{snug, whole_or_cut, wide, wrapped};
use crate::identity::{Mark, Row};
use crate::inks::Ink;
use crate::look::text_w;
use crate::named::Named;
use crate::visual_words;

/// Most link rows read.
pub use crate::cuts::MAX_ROWS;
/// Most distinct nodes (sources and destinations).
pub const MAX_NODES: usize = 100;
/// Most distinct source and destination pairs.
pub const MAX_LINKS: usize = 1000;
/// Barycentre sweeps, each one left to right then right to left.
pub const SWEEPS: usize = 4;
/// Segments of each Bézier edge of a ribbon.
pub const STEPS: usize = 16;
/// The colour of every link with `linkColor` `fixed` (unless `linkFill` says another).
pub const FIXED_LINK: &str = "#8C8C8C";
/// Most step fields (the `steps` role) between a row's source and destination.
pub const MAX_STEPS: usize = 4;
/// Nodes with a colour option (`nodeColor1` … `nodeColor12`), in the order seen.
pub const NODE_COLORS: usize = 12;
/// Most node colours by value read (`nodeColors`).
pub const MAX_NAMED_COLORS: usize = 1000;

/// The nodes' colours by value (`nodeColors`: `[[cell, "#RRGGBB"], …]`, the format pane's colour
/// of a node, saved with the node's value as its selector): each node's text to its colour, the
/// first one for a text kept.
pub(crate) fn named_colors(o: &Value) -> HashMap<String, String> {
    let mut out = HashMap::new();
    for pair in o
        .get("nodeColors")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .take(MAX_NAMED_COLORS)
    {
        let Some(c) = pair.get(1).and_then(Value::as_str).filter(|c| {
            c.len() == 7 && c.starts_with('#') && c.bytes().skip(1).all(|b| b.is_ascii_hexdigit())
        }) else {
            continue;
        };
        let name = cell_text(pair.get(0));
        if !name.is_empty() {
            out.entry(name).or_insert_with(|| c.to_ascii_uppercase());
        }
    }
    out
}

struct Node {
    name: String,
    /// Its text drawn: a date written with its column's format string.
    label: String,
    first: usize,
    inflow: f64,
    outflow: f64,
    col: usize,
    y: f64,
    h: f64,
}

struct Link {
    s: usize,
    t: usize,
    value: f64,
    first: usize,
    kept: bool,
    sy: f64,
    ty: f64,
    /// The nodes it runs through: its source, its waypoints, its destination.
    hops: Vec<usize>,
    /// The highlighted part of its weight (`None`: none of its rows is highlighted).
    hl: Option<f64>,
}

/// One column-to-next-column piece of a link, between nodes or waypoints.
struct Seg {
    s: usize,
    t: usize,
    value: f64,
}

/// Adds the piece from `s` to `t`.
fn piece(
    segs: &mut Vec<Seg>,
    ins: &mut [Vec<usize>],
    outs: &mut [Vec<usize>],
    s: usize,
    t: usize,
    value: f64,
) {
    if let Some(x) = outs.get_mut(s) {
        x.push(segs.len());
    }
    if let Some(x) = ins.get_mut(t) {
        x.push(segs.len());
    }
    segs.push(Seg { s, t, value });
}

impl Node {
    fn value(&self) -> f64 {
        self.inflow.max(self.outflow)
    }

    fn centre(&self) -> f64 {
        self.y + self.h / 2.0
    }
}

/// The node named `name`, added (first seen at `row`) unless there are [`MAX_NODES`] already.
fn node_of(
    nodes: &mut Vec<Node>,
    ix: &mut HashMap<String, usize>,
    name: String,
    label: impl FnOnce() -> String,
    row: usize,
) -> Option<usize> {
    if let Some(&i) = ix.get(&name) {
        return Some(i);
    }
    if nodes.len() >= MAX_NODES {
        return None;
    }
    ix.insert(name.clone(), nodes.len());
    nodes.push(Node {
        name,
        label: label(),
        first: row,
        inflow: 0.0,
        outflow: 0.0,
        col: 0,
        y: 0.0,
        h: 0.0,
    });
    Some(nodes.len() - 1)
}

/// A cubic Bézier coordinate at `t`.
fn bez(a: f64, b: f64, c: f64, d: f64, t: f64) -> f64 {
    let u = 1.0 - t;
    u * u * u * a + 3.0 * u * u * t * b + 3.0 * u * t * t * c + t * t * t * d
}

/// A box: `(x0, y0, x1, y1)`.
type Bx4 = (f64, f64, f64, f64);

/// Whether the segment from `a` to `b` meets the box `r` (Liang–Barsky clipping).
fn segment_meets_box(a: (f64, f64), b: (f64, f64), r: Bx4) -> bool {
    let (dx, dy) = (b.0 - a.0, b.1 - a.1);
    let (mut t0, mut t1) = (0.0f64, 1.0f64);
    for (p, q) in [
        (-dx, a.0 - r.0),
        (dx, r.2 - a.0),
        (-dy, a.1 - r.1),
        (dy, r.3 - a.1),
    ] {
        if p == 0.0 {
            if q < 0.0 {
                return false;
            }
        } else {
            let t = q / p;
            if p < 0.0 {
                t0 = t0.max(t);
            } else {
                t1 = t1.min(t);
            }
        }
    }
    t0 <= t1
}

/// Whether the polygon `pts` and the box `r` overlap: an edge meets the box, or the box's centre
/// is inside the polygon (even-odd).
pub fn polygon_meets_box(pts: &[(f64, f64)], r: Bx4) -> bool {
    let n = pts.len();
    if n < 3 {
        return false;
    }
    let (cx, cy) = ((r.0 + r.2) / 2.0, (r.1 + r.3) / 2.0);
    let mut inside = false;
    for (i, &a) in pts.iter().enumerate() {
        let Some(&b) = pts.get((i + 1) % n) else {
            continue;
        };
        if segment_meets_box(a, b, r) {
            return true;
        }
        if (a.1 > cy) != (b.1 > cy) && cx < a.0 + (cy - a.1) * (b.0 - a.0) / (b.1 - a.1) {
            inside = !inside;
        }
    }
    inside
}

/// Stacks the nodes of a column from the top, centred in the plot's height.
fn pack(nodes: &mut [Node], list: &[usize], y0: f64, ih: f64, pad: f64) {
    let mut total = 0.0;
    for &i in list {
        total += nodes.get(i).map_or(0.0, |n| n.h);
    }
    total += list.len().saturating_sub(1) as f64 * pad;
    let mut y = y0 + (ih - total) / 2.0;
    for &i in list {
        if let Some(n) = nodes.get_mut(i) {
            n.y = y;
            y += n.h + pad;
        }
    }
}

/// Sorts a column by the barycentre of its nodes' and waypoints' neighbours (`by`: each one's
/// pieces in piece order; `incoming`: the neighbour is the piece's source), ties in the column's
/// current order. A millionth of a pixel is a tie: `c * v / v` is not always `c`.
fn reorder(nodes: &[Node], links: &[Seg], list: &mut Vec<usize>, by: &[Vec<usize>], incoming: bool) {
    let mut keyed: Vec<(f64, usize, usize)> = Vec::with_capacity(list.len());
    for (rank, &i) in list.iter().enumerate() {
        let mut sum = 0.0;
        let mut weight = 0.0;
        for &li in by.get(i).map_or(&[][..], Vec::as_slice) {
            let Some(l) = links.get(li) else { continue };
            let other = if incoming { l.s } else { l.t };
            if let Some(o) = nodes.get(other) {
                sum += o.centre() * l.value;
                weight += l.value;
            }
        }
        let own = nodes.get(i).map_or(0.0, Node::centre);
        let b = if weight > 0.0 { sum / weight } else { own };
        keyed.push(((b * 1e6 + 0.5).floor(), rank, i));
    }
    keyed.sort_by(|a, b| {
        a.0.partial_cmp(&b.0)
            .unwrap_or(std::cmp::Ordering::Equal)
            .then(a.1.cmp(&b.1))
    });
    *list = keyed.into_iter().map(|k| k.2).collect();
}

/// The note under a drawing that left links out.
fn note(n: usize, lang: &str) -> String {
    if n == 1 {
        visual_words::word(lang, "1 link in a cycle not drawn").to_string()
    } else {
        visual_words::fill(lang, "{0} links in cycles not drawn", &[&n.to_string()])
    }
}

/// The path of a row: its source (cell 0), its non-empty steps (cells 3 …, at most
/// [`MAX_STEPS`]), its destination (cell 1), each with its cell index and its text; empty when
/// the source or the destination is.
pub fn path_of(r: &[Value]) -> Vec<(usize, String)> {
    let s = cell_text(r.first());
    let d = cell_text(r.get(1));
    if s.is_empty() || d.is_empty() {
        return Vec::new();
    }
    let mut out = vec![(0, s)];
    for k in 3..3 + MAX_STEPS {
        let t = cell_text(r.get(k));
        if !t.is_empty() {
            out.push((k, t));
        }
    }
    out.push((1, d));
    out
}

/// The rows whose path runs through each link (a source's and a destination's text) and each node.
#[derive(Debug, Default)]
pub struct Paths {
    pub links: HashMap<(String, String), Vec<usize>>,
    pub nodes: HashMap<String, Vec<usize>>,
}

impl Paths {
    pub fn of(rows: &[&[Value]]) -> Paths {
        let mut out = Paths::default();
        let once = |l: &mut Vec<usize>, r: usize| {
            if l.last() != Some(&r) {
                l.push(r);
            }
        };
        for (i, r) in rows.iter().enumerate() {
            let path = path_of(r);
            for w in path.windows(2) {
                let [a, b] = w else { continue };
                once(out.links.entry((a.1.clone(), b.1.clone())).or_default(), i);
            }
            for (_, t) in path {
                once(out.nodes.entry(t).or_default(), i);
            }
        }
        out
    }
}

/// Lays out `{rows: [[source, destination, weight, step…]], options, lang}` in a `w`×`h` visual.
pub fn layout(input: &Value, w: f64, h: f64) -> Out {
    let o = options_of(input);
    let node_w = opt_num(o, "nodeWidth", 2.0, 60.0, 12.0);
    let padding = opt_num(o, "nodePadding", 0.0, 60.0, 10.0);
    let opacity = opt_num(o, "linkOpacity", 5.0, 100.0, 40.0) / 100.0;
    let mode = match o.get("linkColor").and_then(Value::as_str) {
        Some("destination") => "destination",
        Some("fixed") => "fixed",
        _ => "source",
    };
    let fixed = opt_color(o, "linkFill", FIXED_LINK);
    let lang = lang_of(input);
    let k = look_of(input);
    // the nodes' names: 11 in Minimal, a step larger with the modern look's value labels
    let tl = text_in(
        input,
        "labels",
        opt_num(
            o,
            "fontSize",
            8.0,
            20.0,
            if k.staged() { k.name } else { 1.0 + k.value },
        ),
        &k.label,
    );
    let show_labels = tl.shown(opt_bool(o, "showLabels", true));
    let size = tl.set.size;
    let mut out = Out::default();
    let mut nodes: Vec<Node> = Vec::new();
    let mut node_ix: HashMap<String, usize> = HashMap::new();
    let mut links: Vec<Link> = Vec::new();
    let mut link_ix: HashMap<(usize, usize), usize> = HashMap::new();
    // the values below zero, and whether there is a value
    let (mut negative, mut any) = (0, false);
    // the nodes and the links past the limits, by their texts, and the weight they take from the
    // nodes drawn: a node's incoming and outgoing totals count every link
    let mut left_nodes: HashSet<String> = HashSet::new();
    let mut left_links: HashSet<(String, String)> = HashSet::new();
    let mut lost: Vec<(f64, f64)> = vec![(0.0, 0.0); MAX_NODES];
    let mut lose = |s: Option<usize>, t: Option<usize>, v: f64| {
        if let Some(x) = s.and_then(|s| lost.get_mut(s)) {
            x.1 += v;
        }
        if let Some(x) = t.and_then(|t| lost.get_mut(t)) {
            x.0 += v;
        }
    };
    for (i, r) in rows_of(input, MAX_ROWS).into_iter().enumerate() {
        let Some(v) = cell_num(r.get(2)) else { continue };
        any = true;
        if v <= 0.0 {
            negative += usize::from(v < 0.0);
            continue;
        }
        // the row's nodes in order (none for one past MAX_NODES), then each consecutive pair a
        // link of its weight
        let mut hops: Vec<(Option<usize>, String)> = Vec::new();
        for (k, name) in path_of(r) {
            let x = node_of(
                &mut nodes,
                &mut node_ix,
                name.clone(),
                || cell_label(input, k, r.get(k)),
                i,
            );
            if x.is_none() {
                left_nodes.insert(name.clone());
            }
            hops.push((x, name));
        }
        for pair in hops.windows(2) {
            let [(s, from), (t, to)] = pair else { continue };
            let (Some(si), Some(ti)) = (*s, *t) else {
                left_links.insert((from.clone(), to.clone()));
                lose(*s, *t, v);
                continue;
            };
            let li = match link_ix.get(&(si, ti)) {
                Some(&li) => li,
                None => {
                    if links.len() >= MAX_LINKS {
                        left_links.insert((from.clone(), to.clone()));
                        lose(*s, *t, v);
                        continue;
                    }
                    link_ix.insert((si, ti), links.len());
                    links.push(Link {
                        s: si,
                        t: ti,
                        value: 0.0,
                        first: i,
                        kept: true,
                        sy: 0.0,
                        ty: 0.0,
                        hops: Vec::new(),
                        hl: None,
                    });
                    links.len() - 1
                }
            };
            if let Some(l) = links.get_mut(li) {
                l.value += v;
                if let Some(hv) = hl_num(input, i) {
                    l.hl = Some(l.hl.unwrap_or(0.0) + hv);
                }
            }
        }
    }
    let lit = highlighted(input);
    let n = nodes.len();
    let mut outs: Vec<Vec<usize>> = vec![Vec::new(); n];
    for (li, l) in links.iter().enumerate() {
        if let Some(x) = outs.get_mut(l.s) {
            x.push(li);
        }
    }
    // cycles: a depth-first walk from each node in the order seen, links in the order seen; a
    // link to a node still on the walk's path closes a cycle and is left out
    let mut state = vec![0u8; n];
    for start in 0..n {
        if state.get(start) != Some(&0) {
            continue;
        }
        if let Some(s) = state.get_mut(start) {
            *s = 1;
        }
        let mut stack: Vec<(usize, usize)> = vec![(start, 0)];
        while let Some(&(v, k)) = stack.last() {
            match outs.get(v).and_then(|l| l.get(k)).copied() {
                Some(li) => {
                    if let Some(top) = stack.last_mut() {
                        top.1 += 1;
                    }
                    let Some(l) = links.get_mut(li) else { continue };
                    let t = l.t;
                    match state.get(t).copied() {
                        Some(1) => l.kept = false,
                        Some(0) => {
                            if let Some(s) = state.get_mut(t) {
                                *s = 1;
                            }
                            stack.push((t, 0));
                        }
                        _ => {}
                    }
                }
                None => {
                    stack.pop();
                    if let Some(s) = state.get_mut(v) {
                        *s = 2;
                    }
                }
            }
        }
    }
    for l in links.iter().filter(|l| !l.kept) {
        lose(Some(l.s), Some(l.t), l.value);
    }
    let lost_at = |i: usize| lost.get(i).copied().unwrap_or_default();
    let broken = links.iter().filter(|l| !l.kept).count();
    match broken {
        0 => {}
        1 => out.cuts.drawn("1 link in a cycle not drawn", &[1]),
        n => out.cuts.drawn("{0} links in cycles not drawn", &[n]),
    }
    let mut ins: Vec<Vec<usize>> = vec![Vec::new(); n];
    let mut kept_outs: Vec<Vec<usize>> = vec![Vec::new(); n];
    let mut indeg = vec![0usize; n];
    for (li, l) in links.iter().enumerate() {
        if !l.kept {
            continue;
        }
        if let Some(x) = kept_outs.get_mut(l.s) {
            x.push(li);
        }
        if let Some(x) = ins.get_mut(l.t) {
            x.push(li);
        }
        if let Some(x) = indeg.get_mut(l.t) {
            *x += 1;
        }
        if let Some(x) = nodes.get_mut(l.s) {
            x.outflow += l.value;
        }
        if let Some(x) = nodes.get_mut(l.t) {
            x.inflow += l.value;
        }
    }
    // columns: the longest path from a node without incoming links (in topological order)
    let mut queue: Vec<usize> = (0..n).filter(|&i| indeg.get(i) == Some(&0)).collect();
    let mut head = 0;
    while let Some(&v) = queue.get(head) {
        head += 1;
        let cv = nodes.get(v).map_or(0, |x| x.col);
        for &li in kept_outs.get(v).map_or(&[][..], Vec::as_slice) {
            let Some(t) = links.get(li).map(|l| l.t) else {
                continue;
            };
            if let Some(x) = nodes.get_mut(t) {
                x.col = x.col.max(cv + 1);
            }
            if let Some(x) = indeg.get_mut(t) {
                *x = x.saturating_sub(1);
                if *x == 0 {
                    queue.push(t);
                }
            }
        }
    }
    let drawn: Vec<usize> = (0..n)
        .filter(|&i| nodes.get(i).is_some_and(|x| x.value() > 0.0))
        .collect();
    // the nodes left out, and those whose links all are
    let bare = (0..n).filter(|i| {
        let cut = left_nodes.len() + left_links.len() > 0;
        cut && lost_at(*i).0 + lost_at(*i).1 > 0.0 && !drawn.contains(i)
    });
    out.cuts
        .add("Nodes not drawn: {0}", left_nodes.len() + bare.count());
    out.cuts.add("Links not drawn: {0}", left_links.len());
    out.cuts.add("Negative values not drawn: {0}", negative);
    out.cuts.sums(input, rows_of(input, MAX_ROWS).len() > 1);
    let Some(ncols) = drawn
        .iter()
        .filter_map(|&i| nodes.get(i).map(|x| x.col + 1))
        .max()
    else {
        out.cuts.nothing(any);
        return out;
    };
    // the pieces of the links: a link that skips columns gets a waypoint in each column between
    // its ends (after the nodes, in link order)
    let mut segs: Vec<Seg> = Vec::new();
    let mut seg_ins: Vec<Vec<usize>> = vec![Vec::new(); n];
    let mut seg_outs: Vec<Vec<usize>> = vec![Vec::new(); n];
    for l in links.iter_mut() {
        if !l.kept {
            continue;
        }
        let (Some(sc), Some(tc)) = (nodes.get(l.s).map(|x| x.col), nodes.get(l.t).map(|x| x.col)) else {
            continue;
        };
        l.hops = vec![l.s];
        let mut prev = l.s;
        for c in sc + 1..tc {
            let d = nodes.len();
            nodes.push(Node {
                name: String::new(),
                label: String::new(),
                first: l.first,
                inflow: l.value,
                outflow: l.value,
                col: c,
                y: 0.0,
                h: 0.0,
            });
            seg_ins.push(Vec::new());
            seg_outs.push(Vec::new());
            piece(&mut segs, &mut seg_ins, &mut seg_outs, prev, d, l.value);
            l.hops.push(d);
            prev = d;
        }
        piece(&mut segs, &mut seg_ins, &mut seg_outs, prev, l.t, l.value);
        l.hops.push(l.t);
    }
    let with_note = broken > 0;
    // the first column's labels on the left of their nodes, the last column's on the right: room
    // beside the nodes for the widest of each (at most 30% of the width on each side, or the five
    // letters that still name one)
    let inner = w - 2.0 * PAD;
    let room = (inner * 0.3).max((5.0 * 0.55 * size + 7.0).min(inner * 0.4));
    // the margins that the outer names take of at most `room` each, a name wider than it on two lines
    let margins = |room: f64| {
        let (mut ml, mut mr) = (0.0f64, 0.0f64);
        if show_labels {
            for x in drawn.iter().filter_map(|&i| nodes.get(i)) {
                let wd = if k.earlier {
                    super::est(&x.label, size)
                } else {
                    wide(&wrapped(&x.label, size, room - 6.0, 2), size)
                };
                let wd = (wd + 6.0).min(room);
                if ncols > 1 && x.col == 0 {
                    ml = ml.max(wd);
                }
                if x.col + 1 == ncols {
                    mr = mr.max(wd);
                }
            }
        }
        (ml, mr)
    };
    // the room of the names of column `col` within these margins
    let avail_of = |col: usize, (ml, mr): (f64, f64)| {
        if ncols > 1 && col == 0 {
            ml - 6.0
        } else if col + 1 == ncols {
            mr - 6.0
        } else {
            (inner - ml - mr - node_w) / (ncols - 1) as f64 - node_w - 8.0
        }
    };
    // (at the visual's edges only the safe widths keep a name inside)
    let earlier = k.earlier;
    let lines_of = |x: &Node, avail: f64| {
        if earlier {
            wrapped(&x.label, size, avail, 1)
        } else if (ncols > 1 && x.col == 0) || x.col + 1 == ncols {
            wrapped(&x.label, size, avail, 2)
        } else {
            whole_or_cut(&x.label, size, avail, 2)
        }
    };
    // narrower margins, their names on two lines, where fewer names are cut so
    let mut best: Option<(usize, (f64, f64))> = None;
    // (a visual of an earlier version draws its names as it did: one line, one margin)
    let parts: &[f64] = if k.earlier { &[1.0] } else { &[1.0, 0.8, 0.65, 0.5] };
    for part in parts {
        let m = margins(room * part);
        let cut = drawn
            .iter()
            .filter_map(|&i| nodes.get(i))
            .filter(|x| {
                let l = lines_of(x, avail_of(x.col, m));
                l.is_empty() || (l.iter().any(|t| t.ends_with('…')) && !x.label.ends_with('…'))
            })
            .count();
        if show_labels && best.is_none_or(|(least, _)| cut < least) {
            best = Some((cut, m));
        }
    }
    let (ml, mr) = best.map_or((0.0, 0.0), |b| b.1);
    let x0 = PAD + ml;
    let x1 = w - PAD - mr;
    let y0 = PAD;
    let y1 = h - PAD - if with_note { 14.0 } else { 0.0 };
    let iw = x1 - x0;
    let ih = y1 - y0;
    if iw.is_nan() || ih.is_nan() || iw < node_w + 2.0 || ih < 8.0 {
        return out;
    }
    let mut cols: Vec<Vec<usize>> = vec![Vec::new(); ncols];
    for i in drawn.iter().copied().chain(n..nodes.len()) {
        if let Some(c) = nodes.get(i).and_then(|x| cols.get_mut(x.col)) {
            c.push(i);
        }
    }
    let step = if ncols > 1 {
        (iw - node_w) / (ncols - 1) as f64
    } else {
        0.0
    };
    let max_n = cols.iter().map(Vec::len).max().unwrap_or(1).max(1);
    let mut pad = padding;
    if max_n > 1 && (max_n - 1) as f64 * pad > ih / 2.0 {
        pad = ih / 2.0 / (max_n - 1) as f64;
    }
    let mut ky = f64::INFINITY;
    for c in &cols {
        let mut total = 0.0;
        for &i in c {
            total += nodes.get(i).map_or(0.0, Node::value);
        }
        if total > 0.0 {
            let k = (ih - c.len().saturating_sub(1) as f64 * pad) / total;
            if k < ky {
                ky = k;
            }
        }
    }
    if !ky.is_finite() {
        return out;
    }
    for c in &cols {
        for &i in c {
            if let Some(x) = nodes.get_mut(i) {
                x.h = x.value() * ky;
            }
        }
    }
    for c in &cols {
        pack(&mut nodes, c, y0, ih, pad);
    }
    // node and waypoint order: barycentre sweeps, left to right over incoming pieces, then right
    // to left over outgoing ones
    for _ in 0..SWEEPS {
        for c in 1..ncols {
            if let Some(list) = cols.get_mut(c) {
                reorder(&nodes, &segs, list, &seg_ins, true);
                pack(&mut nodes, list, y0, ih, pad);
            }
        }
        for c in (0..ncols - 1).rev() {
            if let Some(list) = cols.get_mut(c) {
                reorder(&nodes, &segs, list, &seg_outs, false);
                pack(&mut nodes, list, y0, ih, pad);
            }
        }
    }
    // each node's links stacked from its top, in the order of the nodes (or waypoints) at the
    // other end of their first or last piece
    let y_of = |i: usize| nodes.get(i).map_or(0.0, |x| x.y);
    let next_hop = |li: usize| links.get(li).and_then(|x| x.hops.get(1)).copied().unwrap_or(0);
    let prev_hop = |li: usize| {
        links
            .get(li)
            .and_then(|x| x.hops.len().checked_sub(2).and_then(|j| x.hops.get(j)))
            .copied()
            .unwrap_or(0)
    };
    let mut tops: Vec<(usize, f64)> = Vec::new();
    let mut bottoms: Vec<(usize, f64)> = Vec::new();
    for &i in &drawn {
        let mut l: Vec<usize> = kept_outs.get(i).cloned().unwrap_or_default();
        let other = |li: &usize| y_of(next_hop(*li));
        l.sort_by(|a, b| {
            other(a)
                .partial_cmp(&other(b))
                .unwrap_or(std::cmp::Ordering::Equal)
                .then(a.cmp(b))
        });
        let mut y = y_of(i);
        for li in l {
            tops.push((li, y));
            y += links.get(li).map_or(0.0, |x| x.value) * ky;
        }
        let mut l: Vec<usize> = ins.get(i).cloned().unwrap_or_default();
        let other = |li: &usize| y_of(prev_hop(*li));
        l.sort_by(|a, b| {
            other(a)
                .partial_cmp(&other(b))
                .unwrap_or(std::cmp::Ordering::Equal)
                .then(a.cmp(b))
        });
        let mut y = y_of(i);
        for li in l {
            bottoms.push((li, y));
            y += links.get(li).map_or(0.0, |x| x.value) * ky;
        }
    }
    for (li, y) in tops {
        if let Some(l) = links.get_mut(li) {
            l.sy = y;
        }
    }
    for (li, y) in bottoms {
        if let Some(l) = links.get_mut(li) {
            l.ty = y;
        }
    }
    let x_of = |col: usize| x0 + col as f64 * step;
    // a node takes its colour by value when one is set, else its colour option by place (the first
    // twelve), else the look's palette colour by its order seen; its links coloured by it follow
    let named = named_colors(o);
    let k = k.led_by(nodes.iter().map(|n| n.label.as_str()));
    let by_name = Named::of(&k);
    let color = |i: usize| {
        if let Some(c) = nodes.get(i).and_then(|n| named.get(&n.name)) {
            return c.clone();
        }
        let own = if i < NODE_COLORS {
            opt_color(o, &format!("nodeColor{}", i + 1), &k.color(i))
        } else {
            k.color(i)
        };
        by_name.ink(nodes.get(i).map_or("", |n| n.label.as_str()), own)
    };
    k.push_card(&mut out.prims, w, h);
    // each ribbon's column-to-column pieces, their bounding boxes first: the labels keep clear
    let mut pieces: Vec<(Bx4, Vec<(f64, f64)>)> = Vec::new();
    for (li, l) in links.iter().enumerate() {
        if !l.kept {
            continue;
        }
        let (Some(s), Some(t)) = (nodes.get(l.s), nodes.get(l.t)) else {
            continue;
        };
        let th = l.value * ky;
        // the top edge piece by piece, from the source through the waypoints, then the bottom
        // edge back
        let last = l.hops.len().saturating_sub(1);
        let top_of = |j: usize| {
            if j == 0 {
                l.sy
            } else if j == last {
                l.ty
            } else {
                l.hops.get(j).map_or(0.0, |&d| y_of(d))
            }
        };
        let col_of = |j: usize| l.hops.get(j).and_then(|&d| nodes.get(d)).map_or(0, |x| x.col);
        // the ribbon `th` thick below its top edge
        let ribbon = |th: f64| {
            let mut pts: Vec<(f64, f64)> = Vec::with_capacity(last * (2 * STEPS + 2));
            for j in 0..last {
                let sx = x_of(col_of(j)) + node_w;
                let tx = x_of(col_of(j + 1));
                let xm = (sx + tx) / 2.0;
                let (a, b) = (top_of(j), top_of(j + 1));
                for q in 0..=STEPS {
                    let u = q as f64 / STEPS as f64;
                    pts.push((bez(sx, xm, xm, tx, u), bez(a, a, b, b, u)));
                }
            }
            for j in (0..last).rev() {
                let sx = x_of(col_of(j)) + node_w;
                let tx = x_of(col_of(j + 1));
                let xm = (sx + tx) / 2.0;
                let (a, b) = (top_of(j) + th, top_of(j + 1) + th);
                for q in (0..=STEPS).rev() {
                    let u = q as f64 / STEPS as f64;
                    pts.push((bez(sx, xm, xm, tx, u), bez(a, a, b, b, u)));
                }
            }
            pts
        };
        for j in 0..last {
            let sx = x_of(col_of(j)) + node_w;
            let tx = x_of(col_of(j + 1));
            let xm = (sx + tx) / 2.0;
            let (a, b) = (top_of(j), top_of(j + 1));
            let mut pts: Vec<(f64, f64)> = Vec::with_capacity(2 * STEPS + 2);
            for q in 0..=STEPS {
                let u = q as f64 / STEPS as f64;
                pts.push((bez(sx, xm, xm, tx, u), bez(a, a, b, b, u)));
            }
            for q in (0..=STEPS).rev() {
                let u = q as f64 / STEPS as f64;
                pts.push((bez(sx, xm, xm, tx, u), bez(a + th, a + th, b + th, b + th, u)));
            }
            pieces.push(((sx.min(tx), a.min(b), sx.max(tx), a.max(b) + th), pts));
        }
        let fill = match mode {
            "destination" => color(l.t),
            "fixed" => fixed.clone(),
            _ => color(l.s),
        };
        let hit = json!({"link": li, "source": s.name, "target": t.name, "sourceLabel": s.label, "targetLabel": t.label, "value": l.value});
        out.hit(l.first as i64, hit.clone());
        let full = poly(&ribbon(th), &fill, opacity).marked(Mark::Flow);
        if !lit {
            out.prims.push(full);
            continue;
        }
        // highlighted: the full ribbon dimmed and its highlighted part along its top edge
        // (in high contrast the one an outline, the other filled)
        out.prims.push(crate::look::dim(full).inked(Ink::Empty));
        if let Some(hv) = crate::look::part(l.value, l.hl) {
            out.hit(l.first as i64, hit);
            out.prims.push(
                poly(&ribbon(hv * ky), &fill, opacity)
                    .inked(Ink::Hatch(0))
                    .marked(Mark::Flow),
            );
        }
    }
    for &i in &drawn {
        let Some(x) = nodes.get(i) else { continue };
        let mut hit = json!({"node": i, "name": x.name, "label": x.label, "value": x.value(),
            "inflow": x.inflow + lost_at(i).0, "outflow": x.outflow + lost_at(i).1});
        // highlighted: a node none of whose links is highlighted is dimmed
        if lit
            && !links
                .iter()
                .any(|l| l.kept && (l.s == i || l.t == i) && l.hl.is_some())
        {
            hit["fade"] = json!(true);
        }
        out.hit(x.first as i64, hit);
        let bar = k.block(x_of(x.col), x.y, node_w, x.h.max(1.0), &color(i));
        out.prims.push(outlined(bar, o, &k));
    }
    let weight = if k.bold() { 600 } else { 400 };
    if show_labels {
        // (node, room, lines) of each label that fits: a name too long for its room on two lines
        let row = size + 2.0;
        let mut labs: Vec<(usize, f64, Vec<String>)> = Vec::new();
        let mut along: Vec<(usize, f64)> = Vec::new();
        let half_of = |lines: &[String]| (lines.len().max(1) as f64 - 1.0) * row / 2.0 + size / 2.0;
        let y_of = |i: usize, lines: &[String]| {
            let half = half_of(lines);
            nodes.get(i).map_or(0.0, |x| x.centre().max(half).min(h - half))
        };
        for &i in &drawn {
            let Some(x) = nodes.get(i) else { continue };
            // the outer columns' labels in the room beside the plot, a middle column's in the gap
            // to the next column
            let avail = avail_of(x.col, (ml, mr));
            let lines = lines_of(x, avail);
            // a middle column's name without the room stands along its node, when the node is long enough
            let between = !(ncols > 1 && x.col == 0) && x.col + 1 != ncols;
            let cut = lines.is_empty() || (lines.iter().any(|t| t.ends_with('…')) && !x.label.ends_with('…'));
            let long = wide(std::slice::from_ref(&x.label), size) * if weight > 400 { 1.1 } else { 1.0 };
            if between && cut && !earlier && avail >= size && long + 4.0 <= x.h {
                along.push((i, long));
                continue;
            }
            if !lines.is_empty() {
                labs.push((i, avail, lines));
            }
        }
        // in each column, the larger nodes' labels first: one that would run into a label kept is cut
        // to one line, else left out
        let values: Vec<f64> = labs
            .iter()
            .map(|l| nodes.get(l.0).map_or(0.0, Node::value))
            .collect();
        let value_of = |j: usize| values.get(j).copied().unwrap_or(0.0);
        let mut order: Vec<usize> = (0..labs.len()).collect();
        order.sort_by(|&a, &b| {
            value_of(b)
                .partial_cmp(&value_of(a))
                .unwrap_or(std::cmp::Ordering::Equal)
                .then(a.cmp(&b))
        });
        let mut kept_y: Vec<Vec<(f64, f64)>> = vec![Vec::new(); ncols];
        let mut keep = vec![false; labs.len()];
        for j in order {
            let Some((i, avail, lines)) = labs.get(j) else {
                continue;
            };
            let Some((x, ys)) = nodes.get(*i).and_then(|x| Some((x, kept_y.get_mut(x.col)?))) else {
                continue;
            };
            let one = vec![crate::room::name(&x.label, size, *avail)];
            let fits = |l: &[String]| {
                let (y, half) = (y_of(*i, l), half_of(l));
                (!l.iter().any(String::is_empty)
                    && ys.iter().all(|(k, high)| (k - y).abs() >= high + half - 0.001))
                .then_some((y, half))
            };
            let (at, cut) = match fits(lines) {
                Some(at) => (Some(at), false),
                None => (fits(&one), true),
            };
            if let (Some(at), Some(f)) = (at, keep.get_mut(j)) {
                ys.push(at);
                *f = true;
                if let Some(lab) = labs.get_mut(j).filter(|_| cut) {
                    lab.2 = one;
                }
            }
        }
        // each label beside its node: the first column's on the left, the last one's on the
        // right, a middle column's on the first side (right, then left) clear of the ribbons and
        // the labels placed, else on the first side clear of the labels on a halo of the surface;
        // one with no side clear of the labels is left out
        let mut boxes: Vec<Bx4> = Vec::new();
        let on_ribbon = |r: Bx4| {
            pieces
                .iter()
                .any(|(c, pts)| c.0 < r.2 && r.0 < c.2 && c.1 < r.3 && r.1 < c.3 && polygon_meets_box(pts, r))
        };
        for ((i, avail, lines), kept) in labs.into_iter().zip(keep) {
            let Some(x) = nodes.get(i).filter(|_| kept) else {
                continue;
            };
            let nx = x_of(x.col);
            let (y, half) = (y_of(i, &lines), half_of(&lines));
            let wd = wide(&lines, size).min(avail.max(0.0));
            let right = (nx + node_w + 4.0, y - half, nx + node_w + 4.0 + wd, y + half);
            let left = (nx - 4.0 - wd, y - half, nx - 4.0, y + half);
            let sides: Vec<(Bx4, bool)> = if ncols > 1 && x.col == 0 {
                vec![(left, true)]
            } else if x.col + 1 == ncols {
                vec![(right, false)]
            } else {
                vec![(right, false), (left, true)]
            };
            let meets = |r: &Bx4| {
                boxes
                    .iter()
                    .any(|q| r.0 < q.2 && q.0 < r.2 && r.1 < q.3 && q.1 < r.3)
            };
            let clear = sides.iter().find(|(r, _)| !meets(r) && !on_ribbon(*r));
            let (pick, halo) = match clear {
                Some(s) => (Some(s), false),
                None => (sides.iter().find(|(r, _)| !meets(r)), true),
            };
            let Some(&(r, on_left)) = pick else {
                continue;
            };
            boxes.push(r);
            if halo {
                // the ground of the words alone
                let thick = if weight > 400 { 1.1 } else { 1.0 };
                let wide = snug(&lines, size) * thick + 6.0;
                let wide = k.since(wide, wd + 4.0);
                let edge = k.since(3.0, 2.0);
                let at = if on_left { r.2 + edge - wide } else { r.0 - edge };
                let mut ground = rect(at, r.1 - 1.0, wide, r.3 - r.1 + 2.0, &k.surface, 0.85);
                if let crate::spec::Prim::Rect { deco, .. } = &mut ground {
                    deco.rx = k.since(2.0, 0.0);
                }
                out.prims.push(ground);
            }
            let (lx, anchor) = if on_left {
                (nx - 4.0, "end")
            } else {
                (nx + node_w + 4.0, "start")
            };
            let first = y - (lines.len() as f64 - 1.0) * row / 2.0;
            for (n, line) in lines.into_iter().enumerate() {
                let y = first + n as f64 * row;
                out.prims.push(crate::spec::dressed(
                    text_w(lx, y, line, size, &k.label, anchor, 0.0, weight),
                    &tl,
                ));
            }
        }
        for (i, long) in along {
            let Some(x) = nodes.get(i) else { continue };
            let (nx, y) = (x_of(x.col), x.centre());
            let free = [nx + node_w + 4.0, nx - 4.0 - size]
                .into_iter()
                .map(|at| (at, y - long / 2.0, at + size, y + long / 2.0))
                .find(|r| {
                    !boxes
                        .iter()
                        .any(|q| r.0 < q.2 && q.0 < r.2 && r.1 < q.3 && q.1 < r.3)
                });
            let Some(r) = free else { continue };
            boxes.push(r);
            if on_ribbon(r) {
                let mut ground = rect(r.0 - 1.0, r.1 - 3.0, size + 3.0, long + 6.0, &k.surface, 0.85);
                if let crate::spec::Prim::Rect { deco, .. } = &mut ground {
                    deco.rx = 2.0;
                }
                out.prims.push(ground);
            }
            let name = text_w(
                r.0 + size / 2.0,
                y,
                x.label.clone(),
                size,
                &k.label,
                "middle",
                -90.0,
                weight,
            );
            out.prims.push(crate::spec::dressed(name, &tl));
        }
    }
    if with_note {
        let msg = fit(&note(broken, lang), k.tick, iw);
        if !msg.is_empty() {
            out.prims
                .push(text(PAD, h - PAD - 5.0, msg, k.tick, &k.text, "start"));
        }
    }
    out
}
/// What may stand out in `out`: each flow, by the names of its two ends, and a node by its own. The
/// largest, the smallest and the last are flows: `rows` has one for each row that a mark is of.
pub(super) fn rows_of_flows(out: &Out, rows: &mut Vec<Row>) {
    let ruled: HashMap<usize, Option<String>> = rows.iter().map(|r| (r.row, r.rule.clone())).collect();
    let (mut nodes, mut flows): (Vec<Row>, Vec<Row>) = (Vec::new(), Vec::new());
    let mut at: HashMap<u64, usize> = HashMap::new();
    for h in &out.hits {
        let number = |k: &str| h.get(k).and_then(Value::as_u64);
        let whole = |k: &str| number(k).and_then(|n| usize::try_from(n).ok());
        let (Some(row), Some(prim)) = (whole("row"), whole("prim")) else {
            continue;
        };
        let names = |l: &[&str]| -> Vec<String> {
            l.iter()
                .filter_map(|k| Some(h.get(*k)?.as_str()?.to_string()))
                .collect()
        };
        let Some(link) = number("link") else {
            nodes.push(Row {
                row,
                prims: vec![prim],
                names: names(&["name", "label"]),
                value: Some(f64::NAN),
                ..Row::default()
            });
            continue;
        };
        let i = *at.entry(link).or_insert_with(|| {
            flows.push(Row {
                row,
                names: names(&["source", "sourceLabel", "target", "targetLabel"]),
                value: h.get("value").and_then(Value::as_f64),
                rule: ruled.get(&row).cloned().flatten(),
                ..Row::default()
            });
            flows.len() - 1
        });
        if let Some(f) = flows.get_mut(i) {
            f.prims.push(prim);
        }
    }
    nodes.append(&mut flows);
    *rows = nodes;
}
