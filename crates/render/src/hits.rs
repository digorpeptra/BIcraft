//! The hit map of a rendered page (`RenderOptions::hits`): where a click lands and what it
//! does, so a native front end (`apps/bicraft-desktop`) behaves like the live viewer. The
//! regions and their actions are the ones `crates/view/src/page.html` registers (`ixHit`,
//! `ixMark`, `ixRect`, `slActs`): the same `view.interact` actions
//! (`docs/dev/viewer.md`, "Selecting data points"), the same tooltip rows. Rules stay in the engine:
//! a hit only says what was clicked.

use std::cell::RefCell;
use std::sync::Arc;

use bicraft_locale::collation::TextIdentity;
use serde_json::{Value, json};

use crate::data::{ChartData, Col, Ctx, SelKey, arr, get, sel_key, sk};

/// Most hit regions a page records.
pub const MAX_HITS: usize = 50_000;
/// Opacity of a point the selection leaves out, in its own visual (the viewer's `IX_DIM`).
pub const DIM: f32 = 0.4;

/// The area a hit covers, in logical (report) pixels of the page.
#[derive(Debug, Clone, PartialEq)]
pub enum HitShape {
    Rect {
        x: f32,
        y: f32,
        w: f32,
        h: f32,
    },
    Circle {
        cx: f32,
        cy: f32,
        r: f32,
    },
    /// A ring sector (pie and donut slices): radii and angles in radians, clockwise from 12 o'clock.
    Sector {
        cx: f32,
        cy: f32,
        r0: f32,
        r1: f32,
        a0: f32,
        a1: f32,
    },
    /// Polygons with holes (a shape map's areas): a point is inside when it crosses the rings'
    /// edges an odd number of times.
    Polygon {
        rings: Vec<Vec<(f32, f32)>>,
    },
    /// A line of any number of points: what is within `half` of it. One region for the whole line, so what its
    /// click selects is kept once, not once a segment.
    Band {
        points: Vec<(f32, f32)>,
        half: f32,
    },
}

/// How far `p` is from the line through `points`.
fn to_line(p: (f32, f32), points: &[(f32, f32)]) -> f32 {
    let alone = points.first().map_or(f32::MAX, |a| to_segment(p, *a, *a));
    points.windows(2).fold(alone, |best, w| match w {
        [a, b] => best.min(to_segment(p, *a, *b)),
        _ => best,
    })
}

/// Whether `(px, py)` is inside `rings` (even-odd rule).
fn in_rings(rings: &[Vec<(f32, f32)>], px: f32, py: f32) -> bool {
    let mut inside = false;
    for r in rings {
        let n = r.len();
        for i in 0..n {
            let (Some(&(xa, ya)), Some(&(xb, yb))) = (r.get(i), r.get((i + 1) % n)) else {
                continue;
            };
            if (ya > py) != (yb > py) && px < xa + (py - ya) / (yb - ya) * (xb - xa) {
                inside = !inside;
            }
        }
    }
    inside
}

/// How far `p` is from the segment `a`–`b`.
fn to_segment(p: (f32, f32), a: (f32, f32), b: (f32, f32)) -> f32 {
    let (dx, dy) = (b.0 - a.0, b.1 - a.1);
    let len = dx * dx + dy * dy;
    let t = if len > 0.0 {
        (((p.0 - a.0) * dx + (p.1 - a.1) * dy) / len).clamp(0.0, 1.0)
    } else {
        0.0
    };
    (p.0 - a.0 - t * dx).hypot(p.1 - a.1 - t * dy)
}

impl HitShape {
    fn moved(&self, dx: f32, dy: f32) -> HitShape {
        if let HitShape::Polygon { rings } = self {
            return HitShape::Polygon {
                rings: rings
                    .iter()
                    .map(|r| r.iter().map(|(x, y)| (x + dx, y + dy)).collect())
                    .collect(),
            };
        }
        if let HitShape::Band { points, half } = self {
            return HitShape::Band {
                points: points.iter().map(|(x, y)| (x + dx, y + dy)).collect(),
                half: *half,
            };
        }
        match *self {
            HitShape::Polygon { .. } | HitShape::Band { .. } => self.clone(),
            HitShape::Rect { x, y, w, h } => HitShape::Rect {
                x: x + dx,
                y: y + dy,
                w,
                h,
            },
            HitShape::Circle { cx, cy, r } => HitShape::Circle {
                cx: cx + dx,
                cy: cy + dy,
                r,
            },
            HitShape::Sector {
                cx,
                cy,
                r0,
                r1,
                a0,
                a1,
            } => HitShape::Sector {
                cx: cx + dx,
                cy: cy + dy,
                r0,
                r1,
                a0,
                a1,
            },
        }
    }

    /// The shape as in a mirror: what was at `x` is at `axis - x`.
    fn mirrored(&self, axis: f32) -> HitShape {
        match *self {
            HitShape::Band { ref points, half } => HitShape::Band {
                points: points.iter().map(|(x, y)| (axis - x, *y)).collect(),
                half,
            },
            HitShape::Polygon { ref rings } => HitShape::Polygon {
                rings: rings
                    .iter()
                    .map(|r| r.iter().map(|(x, y)| (axis - x, *y)).collect())
                    .collect(),
            },
            HitShape::Rect { x, y, w, h } => HitShape::Rect {
                x: axis - x - w,
                y,
                w,
                h,
            },
            HitShape::Circle { cx, cy, r } => HitShape::Circle { cx: axis - cx, cy, r },
            // clockwise becomes counterclockwise: the sector's ends change places
            HitShape::Sector {
                cx,
                cy,
                r0,
                r1,
                a0,
                a1,
            } => HitShape::Sector {
                cx: axis - cx,
                cy,
                r0,
                r1,
                a0: -a1,
                a1: -a0,
            },
        }
    }

    /// Whether the point is inside.
    pub fn contains(&self, px: f32, py: f32) -> bool {
        match *self {
            HitShape::Polygon { ref rings } => in_rings(rings, px, py),
            HitShape::Band { ref points, half } => to_line((px, py), points) <= half,
            HitShape::Rect { x, y, w, h } => px >= x && px <= x + w && py >= y && py <= y + h,
            HitShape::Circle { cx, cy, r } => (px - cx).powi(2) + (py - cy).powi(2) <= r * r,
            HitShape::Sector {
                cx,
                cy,
                r0,
                r1,
                a0,
                a1,
            } => {
                let (dx, dy) = (px - cx, py - cy);
                let d = (dx * dx + dy * dy).sqrt();
                if d < r0 || d > r1 {
                    return false;
                }
                let tau = std::f32::consts::TAU;
                // clockwise from 12 o'clock, like the drawing
                let a = dx.atan2(-dy).rem_euclid(tau);
                let lo = a0.rem_euclid(tau);
                let span = (a1 - a0).clamp(0.0, tau);
                (a - lo).rem_euclid(tau) <= span
            }
        }
    }

    /// How far a point is from the shape: 0 inside.
    pub fn distance(&self, px: f32, py: f32) -> f32 {
        if self.contains(px, py) {
            return 0.0;
        }
        match *self {
            HitShape::Band { ref points, half } => to_line((px, py), points) - half,
            HitShape::Polygon { ref rings } => {
                let mut best = f32::MAX;
                for r in rings {
                    for (i, a) in r.iter().enumerate() {
                        if let Some(b) = r.get((i + 1) % r.len().max(1)) {
                            best = best.min(to_segment((px, py), *a, *b));
                        }
                    }
                }
                best
            }
            HitShape::Rect { x, y, w, h } => (px - px.max(x).min(x + w)).hypot(py - py.max(y).min(y + h)),
            HitShape::Circle { cx, cy, r } => (px - cx).hypot(py - cy) - r,
            HitShape::Sector {
                cx,
                cy,
                r0,
                r1,
                a0,
                a1,
            } => {
                let d = (px - cx).hypot(py - cy);
                let whole = HitShape::Sector {
                    cx,
                    cy,
                    r0: 0.0,
                    r1: f32::MAX,
                    a0,
                    a1,
                };
                if whole.contains(px, py) {
                    return (r0 - d).max(d - r1);
                }
                let at = |a: f32, r: f32| (cx + a.sin() * r, cy - a.cos() * r);
                let edge = |a: f32| to_segment((px, py), at(a, r0), at(a, r1));
                edge(a0).min(edge(a1))
            }
        }
    }

    /// The shape's shorter side: a thin slice's at its rim, a polygon's as its box.
    pub fn thickness(&self) -> f32 {
        let (_, _, w, h) = self.bounds();
        match *self {
            HitShape::Sector { r0, r1, a0, a1, .. } => (r1 - r0).min((a1 - a0).abs() * r1),
            _ => w.min(h),
        }
    }

    /// The bounding box `(x, y, w, h)`.
    pub fn bounds(&self) -> (f32, f32, f32, f32) {
        let around = |points: &mut dyn Iterator<Item = &(f32, f32)>, half: f32| {
            let (mut x0, mut y0, mut x1, mut y1) = (f32::MAX, f32::MAX, f32::MIN, f32::MIN);
            for &(x, y) in points {
                x0 = x0.min(x - half);
                y0 = y0.min(y - half);
                x1 = x1.max(x + half);
                y1 = y1.max(y + half);
            }
            if x1 < x0 {
                (0.0, 0.0, 0.0, 0.0)
            } else {
                (x0, y0, x1 - x0, y1 - y0)
            }
        };
        match *self {
            HitShape::Polygon { ref rings } => around(&mut rings.iter().flatten(), 0.0),
            HitShape::Band { ref points, half } => around(&mut points.iter(), half),
            HitShape::Rect { x, y, w, h } => (x, y, w, h),
            HitShape::Circle { cx, cy, r } => (cx - r, cy - r, 2.0 * r, 2.0 * r),
            HitShape::Sector { cx, cy, r1, .. } => (cx - r1, cy - r1, 2.0 * r1, 2.0 * r1),
        }
    }
}

/// What a click on a hit does.
#[derive(Debug, Clone, PartialEq)]
pub enum HitAction {
    /// Nothing (a tooltip only).
    None,
    /// A `view.interact` action; `ctrl`: the front end adds `"ctrl": true|false` from the
    /// click's modifier (slicer items, data points). The regions of one mark share the action, which
    /// names every point it stands for.
    Send { action: Arc<Value>, ctrl: bool },
    /// The front end asks for more first: `{"kind": "dropdown" | "range" | "relative" |
    /// "text", "page", "visual", …}` (the viewer's popups: `slDropPopup`, `slRangePopup`,
    /// `slRelativePopup`, `slTextPopup`); `"sort"` and `"filters"`, the buttons over a table: its sort menu, and
    /// the Filters pane on it.
    Popup(Value),
    /// No click action of its own; a right click opens a menu about it: `{"kind": "matrix_row",
    /// "page", "visual", "path": [values], "open": bool|null}` (a matrix row header); `"kind":
    /// "event", "link": string, "events": [{"title", "date", …}]}`: a mark of events over a line chart, the web address it
    /// opens and the events it stands for.
    Menu(Value),
}

/// One clickable or hoverable region of a page.
#[derive(Debug, Clone, PartialEq)]
pub struct Hit {
    /// The visual it belongs to.
    pub visual: String,
    pub shape: HitShape,
    pub action: HitAction,
    /// Tooltip rows (label, value).
    pub tip: Vec<(String, String)>,
    /// A bold line over the tooltip rows (a line chart's category, as Desktop heads it).
    pub tip_head: Option<String>,
    /// Each tooltip row's series colour, drawn as a dot before it (a line chart's rows); empty
    /// when the rows have none.
    pub tip_marks: Vec<Option<[u8; 3]>>,
    /// The navigator button it is (a page or bookmark name): the front end draws that button in
    /// its hover or press state (`crate::states::Pointer::item`).
    pub item: Option<String>,
    /// A slicer item's check box or radio button, for the front end's accessibility tree and
    /// keyboard (G173): what the drawing shows of it.
    pub check: Option<Check>,
    /// The table's or matrix's cell it covers (G190): the app copies its text and selects cells.
    pub cell: Option<GridCell>,
    /// A line chart's point: its plot in [`crate::PageImage::plots`] and its category among the
    /// plot's stops, whose tooltip it shows (G332, [`crate::hover`]).
    pub stop: Option<(u32, u32)>,
}

/// A table's or matrix's cell as the drawing shows it ([`Hit::cell`]): its place in the whole
/// grid, its text and its column's header, so the app can copy one cell or a selection of them.
#[derive(Debug, Clone, PartialEq)]
pub struct GridCell {
    /// Its body row in the whole grid (rows scrolled out and rows before a window counted);
    /// `None`: a header cell (a matrix's column member or value name).
    pub row: Option<usize>,
    /// Its grid column (a matrix's row headers are column 0; a column group's header, the
    /// first column it spans).
    pub col: usize,
    /// The text drawn in it.
    pub text: String,
    /// Its value without the formatting (`fmt::plain_cell`), for Copy value; `None`: a cell
    /// that shows no data value (a header, a total's label), copied as its text.
    pub value: Option<String>,
    /// The header drawn over its column (a matrix's lowest header row).
    pub head: String,
    /// Body rows of the whole grid, drawn or not.
    pub rows: usize,
}

pub use crate::fmt::CELL_CHARS;

/// The text of a cell drawn as `text` whose value without its formatting is `value`, whole: a text
/// is drawn up to its first [`CELL_CHARS`] characters.
pub fn whole_text<'a>(text: &'a str, value: Option<&'a str>) -> &'a str {
    value
        .filter(|v| v.len() > text.len() && text.chars().count() == CELL_CHARS && v.starts_with(text))
        .unwrap_or(text)
}

/// A slicer item as the drawing shows it ([`Hit::check`]): its visible label, its state and its
/// place among the slicer's items, so the app can expose it and walk the items from the keyboard
/// (`crates/ui/src/slicer_items.rs`).
#[derive(Debug, Clone, PartialEq)]
pub struct Check {
    pub label: String,
    /// 0: clear, 1: checked, 2: mixed ("Select all" with some items selected).
    pub state: u8,
    /// Single select: a radio button rather than a check box.
    pub radio: bool,
    /// Its place among the slicer's items ("Select all" first when shown) and their number.
    pub index: usize,
    pub count: usize,
    /// Items per scroll step: 1 for a list, the tiles of a row for a button slicer.
    pub per_row: usize,
    /// Of a slicer of several fields: the item's level (from 1), and whether the items under it are shown
    /// (`None`: it has none).
    pub level: Option<(usize, Option<bool>)>,
}

impl Hit {
    /// The hit with a slicer item's accessible data.
    pub(crate) fn checked(self, check: Check) -> Hit {
        Hit {
            check: Some(check),
            ..self
        }
    }

    /// The hit over a table's or matrix's cell.
    pub(crate) fn at_cell(self, cell: GridCell) -> Hit {
        Hit {
            cell: Some(cell),
            ..self
        }
    }

    pub(crate) fn moved(self, dx: f32, dy: f32) -> Hit {
        Hit {
            shape: self.shape.moved(dx, dy),
            ..self
        }
    }

    /// The hit in a visual turned from right to left ([`crate::canvas::Canvas::set_mirrored`]):
    /// what was at `x` is at `axis - x`. A scroll bar's region keeps its strip's area on the
    /// mirrored side, and a sideways one is `reversed`: its first item is at the right. So is a
    /// slider's popup, whose value box keeps its place beside the mirrored track.
    pub(crate) fn mirrored(&self, axis: f32) -> Hit {
        let mut action = self.action.clone();
        if let HitAction::Popup(Value::Object(m)) = &mut action
            && m.get("kind").and_then(Value::as_str) == Some("slider")
        {
            m.insert("reversed".into(), Value::Bool(true));
            if let Some([dx, _, w, _]) = m
                .get_mut("box")
                .and_then(Value::as_array_mut)
                .map(Vec::as_mut_slice)
            {
                let n = |x: &Value| x.as_f64().unwrap_or(0.0) as f32;
                *dx = json!(self.shape.bounds().2 - n(dx) - n(w));
            }
        }
        if let HitAction::Menu(Value::Object(m)) = &mut action
            && m.get("kind").and_then(Value::as_str) == Some("scroll_view")
        {
            let strip = self.shape.bounds().2;
            let num = |k: &str| m.get(k).and_then(Value::as_f64).unwrap_or(0.0) as f32;
            let opposite = |at: &str, len: &str| strip - num(at) - num(len);
            let mut put = vec![("area_x", json!(opposite("area_x", "area_w")))];
            if m.get("across") == Some(&Value::Bool(true)) {
                put.push(("thumb_at", json!(opposite("thumb_at", "thumb_len"))));
                put.push(("track_at", json!(opposite("track_at", "track_len"))));
                put.push(("reversed", Value::Bool(true)));
            }
            for (k, x) in put {
                m.insert(k.into(), x);
            }
        }
        // the app lays a Gantt's controls where its body is drawn
        if let HitAction::Menu(Value::Object(m)) = &mut action
            && m.get("kind").and_then(Value::as_str) == Some("gantt_view")
        {
            m.insert("reversed".into(), Value::Bool(true));
        }
        Hit {
            shape: self.shape.mirrored(axis),
            action,
            ..self.clone()
        }
    }

    /// The action to send for a click with or without Ctrl (`None`: a popup or nothing).
    pub fn action_for(&self, ctrl: bool) -> Option<Value> {
        match &self.action {
            HitAction::Send { action, ctrl: true } => {
                let mut a = Value::clone(action);
                if let Some(o) = a.as_object_mut() {
                    o.insert("ctrl".into(), Value::Bool(ctrl));
                }
                Some(a)
            }
            HitAction::Send { action, .. } => Some(Value::clone(action)),
            _ => None,
        }
    }

    /// The hit as the live viewer's page reads it (`drawing.hits`, docs/dev/viewer.md
    /// "The older HTML page"): its shape (`rect`, `circle` or `poly`; a sector as its bounds), the
    /// `view.interact` action of a click and whether Ctrl adds, the tooltip rows, and a slicer
    /// item's `check` (G175). A `scroll_view` region (#35) comes as its shape and its `scroll`
    /// data, where the page lays its scroll bar, and a slicer's box as its `popup`, which the page
    /// opens. `None` for a hit with neither an action to send,
    /// a popup, a tooltip nor a scroll bar.
    pub fn to_json(&self) -> Option<Value> {
        let (action, ctrl) = match &self.action {
            HitAction::Send { action, ctrl } => (Value::clone(action), *ctrl),
            HitAction::None if !self.tip.is_empty() => (Value::Null, false),
            HitAction::Popup(_) => (Value::Null, false),
            HitAction::Menu(m) if m.get("kind").and_then(Value::as_str) == Some("event") => {
                (Value::Null, false)
            }
            HitAction::Menu(m) if m.get("kind").and_then(Value::as_str) == Some("scroll_view") => {
                return Some(json!({"shape": self.shape_json(), "scroll": m}));
            }
            _ => return None,
        };
        let mut out = json!({
            "shape": self.shape_json(),
            "action": action,
            "ctrl": ctrl,
            "tip": self.tip.iter().map(|(k, v)| json!([k, v])).collect::<Vec<_>>(),
        });
        if let (HitAction::Popup(p), Some(o)) = (&self.action, out.as_object_mut()) {
            o.insert("popup".into(), p.clone());
        }
        if self.stop.is_some()
            && let Some(o) = out.as_object_mut()
        {
            o.insert("stop".into(), Value::Bool(true));
        }
        if let (Some(c), Some(o)) = (&self.check, out.as_object_mut()) {
            o.insert(
                "check".into(),
                json!({"label": c.label, "state": c.state, "radio": c.radio, "index": c.index,
                       "count": c.count, "per_row": c.per_row}),
            );
            if let (Some((level, open)), Some(o)) =
                (c.level, out.get_mut("check").and_then(Value::as_object_mut))
            {
                o.insert("level".into(), json!(level));
                o.insert("open".into(), json!(open));
            }
        }
        Some(out)
    }

    /// Whether a click here selects what a click on `other` does, kept once: one more piece of its mark, or its name.
    fn same_action(&self, other: &Hit) -> bool {
        let one = match (&self.action, &other.action) {
            (HitAction::Send { action: a, ctrl: c }, HitAction::Send { action: b, ctrl: d }) => {
                Arc::ptr_eq(a, b) && c == d
            }
            _ => false,
        };
        one && self.check.is_none() && other.check.is_none() && self.visual == other.visual
    }

    /// The shape as the page reads it: `rect`, `circle`, `poly` (with its other `rings`) or
    /// `line` (what is within `half` of it); a sector as its bounds.
    fn shape_json(&self) -> Value {
        match &self.shape {
            HitShape::Rect { x, y, w, h } => json!({"rect": [x, y, w, h]}),
            HitShape::Circle { cx, cy, r } => json!({"circle": [cx, cy, r]}),
            HitShape::Polygon { rings } => {
                let ring = |r: &Vec<(f32, f32)>| r.iter().map(|(x, y)| json!([x, y])).collect::<Vec<_>>();
                let mut out = json!({"poly": rings.first().map(ring).unwrap_or_default()});
                if rings.len() > 1
                    && let Some(o) = out.as_object_mut()
                {
                    // a country's islands and enclaves: inside an odd number of rings
                    o.insert("rings".into(), rings.iter().skip(1).map(ring).collect());
                }
                out
            }
            HitShape::Band { points, half } => {
                json!({"line": points.iter().map(|(x, y)| json!([x, y])).collect::<Vec<_>>(), "half": half})
            }
            s @ HitShape::Sector { .. } => {
                let (x, y, w, h) = s.bounds();
                json!({"rect": [x, y, w, h]})
            }
        }
    }
}

/// The hits as the live viewer's page reads them ([`Hit::to_json`]), each with its hit. A region that selects what
/// the one before does is its shape and `"same": true`, with its `tip` and `stop` when they differ: what a mark
/// selects may be thousands of points, written once.
pub fn list_json(hits: &[Hit]) -> impl Iterator<Item = (Value, &Hit)> {
    let mut before: Option<&Hit> = None;
    hits.iter().filter_map(move |h| {
        let out = match before {
            Some(b) if h.same_action(b) => {
                let mut out = json!({"shape": h.shape_json(), "same": true});
                if h.tip != b.tip {
                    out["tip"] = h.tip.iter().map(|(k, v)| json!([k, v])).collect();
                }
                if h.stop.is_some() != b.stop.is_some() {
                    out["stop"] = json!(h.stop.is_some());
                }
                out
            }
            _ => h.to_json()?,
        };
        before = Some(h);
        Some((out, h))
    })
}

/// The topmost hit under a point (hits are recorded back to front).
pub fn hit_at(hits: &[Hit], x: f32, y: f32) -> Option<&Hit> {
    hits.iter().rev().find(|h| h.shape.contains(x, y))
}

/// A point: the grouping values of one data point (`{c, v}`: a `data.columns` index and its
/// value), as `view.interact` `select` takes it.
pub type Point = Vec<(usize, Value)>;

pub fn point_json(p: &Point) -> Value {
    Value::Array(p.iter().map(|(c, v)| json!({"c": c, "v": v})).collect())
}

/// The visual being drawn: its page and name, and the selection it is the source of.
#[derive(Debug, Default)]
pub struct Scope {
    pub on: bool,
    pub page: String,
    pub visual: String,
    /// The visual its points select: itself, or the visual whose data it lists (the table of Show
    /// as a table: `points_of`).
    pub points_of: String,
    /// Selected points of this visual (`interaction.selected.points`).
    pub selected: Vec<Point>,
    /// The keys of their values ([`sel_key`], by `identity`).
    selected_keys: Vec<Vec<(usize, SelKey)>>,
    /// The data rows they match, and the parts of a heat map they came from (`interaction.selected`): a
    /// scatter chart's points and cells are told by them. `None` without a selection.
    pub(crate) selected_rows: Option<std::sync::Arc<std::collections::HashSet<usize>>>,
    pub(crate) selected_parts: Option<Vec<Value>>,
    /// Which texts are one value in the model's language.
    identity: TextIdentity,
    /// The small-multiple panel being drawn: the visual's split data column and the panel's
    /// value. A panel's data columns skip the split one: its points are widened back to the
    /// visual's columns, the panel's value added ([`widen_in`]).
    pub panel: Option<(usize, Value)>,
    /// The tables' and matrices' body rows drawn on the page ([`GridRows`]).
    pub grids: Vec<GridRows>,
}

/// Most visuals whose body rows a page records ([`Scope::grids`]).
const MAX_GRIDS: usize = 64;

/// A table's or matrix's body rows as the renderer built them from the data it drew: every row
/// of that data (the snapshot's or a window read past it), in view or scrolled out, so the app
/// can copy a selection of cells over rows never drawn (G190, `crates/ui/src/cell_select.rs`).
#[derive(Debug, Clone, PartialEq, Default)]
pub struct GridRows {
    pub visual: String,
    /// The row of the whole grid of `rows`' first.
    pub offset: usize,
    /// The whole grid's body rows, given or not.
    pub total: usize,
    /// Each grid column's header.
    pub heads: Vec<String>,
    /// Per row, its cells: (grid column, text drawn, value without its formatting).
    pub rows: std::sync::Arc<Vec<Vec<(usize, String, Option<String>)>>>,
}

/// The renderer's interaction context (part of `Ctx`).
#[derive(Debug, Default)]
pub struct Ix {
    pub scope: RefCell<Scope>,
}

impl Ix {
    pub fn new(on: bool) -> Ix {
        Ix {
            scope: RefCell::new(Scope {
                on,
                ..Scope::default()
            }),
        }
    }

    /// Enters visual `v` of page `page`, whose values are told apart by `identity`.
    pub fn enter(&self, page: &str, v: &Value, identity: TextIdentity) {
        let mut s = self.scope.borrow_mut();
        s.page = page.to_string();
        s.visual = sk(v, "name").to_string();
        s.points_of = match sk(v, "points_of") {
            "" => s.visual.clone(),
            other => other.to_string(),
        };
        s.panel = None;
        s.selected = arr(get(get(get(v, "interaction"), "selected"), "points"))
            .iter()
            .take(1000)
            .map(|p| {
                arr(p)
                    .iter()
                    .take(16)
                    .filter_map(|e| Some((get(e, "c").as_u64()? as usize, get(e, "v").clone())))
                    .collect()
            })
            .collect();
        let selected = get(get(v, "interaction"), "selected");
        s.selected_rows = get(selected, "rows")
            .as_array()
            .filter(|_| !s.selected.is_empty())
            .map(|l| {
                let of = |r: &Value| r.as_u64().and_then(|r| usize::try_from(r).ok());
                std::sync::Arc::new(l.iter().filter_map(of).collect())
            });
        s.selected_parts = (!s.selected.is_empty()).then(|| arr(get(selected, "parts")).to_vec());
        s.identity = identity;
        s.selected_keys = s.selected.iter().map(|p| keys_of(identity, p)).collect();
    }

    pub fn on(&self) -> bool {
        self.scope.borrow().on
    }

    /// Whether a small-multiple panel is being drawn.
    pub fn in_panel(&self) -> bool {
        self.scope.borrow().panel.is_some()
    }

    /// Enters (`Some((split column, value))`) or leaves a small-multiple panel.
    pub fn set_panel(&self, panel: Option<(usize, Value)>) {
        self.scope.borrow_mut().panel = panel;
    }

    /// Records the body rows of the grid being drawn (hits on; the visual's name filled in).
    pub fn grid(&self, rows: GridRows) {
        let mut s = self.scope.borrow_mut();
        if s.on && s.grids.len() < MAX_GRIDS {
            let visual = s.visual.clone();
            s.grids.push(GridRows { visual, ..rows });
        }
    }

    /// How many grids are recorded.
    pub(crate) fn grids_held(&self) -> usize {
        self.scope.borrow().grids.len()
    }

    /// The grids recorded after the first `n`.
    pub(crate) fn grids_since(&self, n: usize) -> Vec<GridRows> {
        self.scope.borrow().grids.get(n..).unwrap_or_default().to_vec()
    }

    /// Records the grids of a visual whose picture is kept.
    pub(crate) fn put_grids(&self, grids: &[GridRows]) {
        let mut s = self.scope.borrow_mut();
        let room = MAX_GRIDS.saturating_sub(s.grids.len());
        s.grids.extend(grids.iter().take(room).cloned());
    }

    /// The grids recorded ([`Ix::grid`]), taken.
    pub fn take_grids(&self) -> Vec<GridRows> {
        std::mem::take(&mut self.scope.borrow_mut().grids)
    }

    pub fn page_visual(&self) -> (String, String) {
        let s = self.scope.borrow();
        (s.page.clone(), s.visual.clone())
    }

    /// Whether `point` shows as selected in its own visual (`None`: the visual has no
    /// selection), as the viewer's `ptSel`: it matches a selected point when every value they
    /// share is equal.
    pub fn selected(&self, point: &Point) -> Option<bool> {
        let s = self.scope.borrow();
        if s.selected.is_empty() {
            return None;
        }
        let point = keys_of(s.identity, &widen_in(s.panel.as_ref(), point));
        Some(s.selected_keys.iter().any(|sp| {
            sp.iter()
                .all(|(c, v)| match point.iter().find(|(pc, _)| pc == c) {
                    None => true,
                    Some((_, pv)) => pv == v,
                })
        }))
    }

    /// The first `most` data rows the visual's own selection holds, in their order.
    pub(crate) fn rows_selected(&self, most: usize) -> Vec<usize> {
        let s = self.scope.borrow();
        let mut rows: Vec<usize> = s.selected_rows.iter().flat_map(|r| r.iter().copied()).collect();
        rows.sort_unstable();
        rows.truncate(most);
        rows
    }

    /// The opacity of a data point: [`DIM`] when the selection leaves it out.
    pub fn alpha(&self, point: &Point) -> f32 {
        if self.selected(point) == Some(false) {
            DIM
        } else {
            1.0
        }
    }

    /// The `select` action of a point (`None`: hits off, or no grouping value).
    pub fn select(&self, point: &Point) -> HitAction {
        self.select_value(point, None)
    }

    /// The `select` action of a point of the value in data column `measure` (a chart series'
    /// mark, a matrix's value cell): the action also names that column, which See records
    /// follows and a bookmark of a matrix cell names as its measure (`view.interact`).
    pub fn select_value(&self, point: &Point, measure: Option<usize>) -> HitAction {
        let s = self.scope.borrow();
        if !s.on || point.is_empty() {
            return HitAction::None;
        }
        let wide = widen_in(s.panel.as_ref(), point);
        let mut action =
            json!({"action": "select", "page": s.page, "visual": s.points_of, "point": point_json(&wide)});
        if let (Some(m), Some(o)) = (measure, action.as_object_mut()) {
            let m = match &s.panel {
                Some((ci, _)) if m >= *ci => m.saturating_add(1),
                _ => m,
            };
            o.insert("measure".into(), json!(m));
        }
        HitAction::Send {
            action: Arc::new(action),
            ctrl: true,
        }
    }

    /// A slicer action (`slicer_toggle` with `value`, `slicer_select_all`, …).
    pub fn slicer(&self, action: &str, value: Option<&Value>) -> HitAction {
        let s = self.scope.borrow();
        if !s.on {
            return HitAction::None;
        }
        let mut a = json!({"action": action, "page": s.page, "visual": s.visual});
        let toggle = action == "slicer_toggle";
        if toggle {
            a["value"] = value.cloned().unwrap_or(Value::Null);
        }
        HitAction::Send {
            action: Arc::new(a),
            ctrl: toggle,
        }
    }

    /// The click on item `n` of a slicer of several fields: it is chosen, or no longer.
    pub(crate) fn slicer_item(&self, n: &crate::slicer_levels::Node) -> HitAction {
        let s = self.scope.borrow();
        if !s.on {
            return HitAction::None;
        }
        let mut a = json!({"action": "slicer_toggle", "page": s.page, "visual": s.visual, "path": n.path});
        if let Some(o) = a.as_object_mut() {
            o.extend(n.told());
        }
        HitAction::Send {
            action: Arc::new(a),
            ctrl: true,
        }
    }

    /// The click on the arrow of item `n` of a slicer of several fields: it opens, or closes.
    pub(crate) fn slicer_open(&self, n: &crate::slicer_levels::Node) -> HitAction {
        let s = self.scope.borrow();
        let Some(open) = n.open.filter(|_| s.on) else {
            return HitAction::None;
        };
        let a = json!({"action": "slicer_open", "page": s.page, "visual": s.visual, "path": n.path,
                       "open": !open});
        HitAction::Send {
            action: Arc::new(a),
            ctrl: false,
        }
    }

    /// A popup of this visual (`kind` plus `extra` fields).
    pub fn popup(&self, kind: &str, extra: Value) -> HitAction {
        let s = self.scope.borrow();
        if !s.on {
            return HitAction::None;
        }
        let mut p = json!({"kind": kind, "page": s.page, "visual": s.visual});
        if let (Some(o), Value::Object(e)) = (p.as_object_mut(), extra) {
            o.extend(e);
        }
        HitAction::Popup(p)
    }

    /// A context-menu region of this visual (`kind` plus `extra` fields).
    pub fn menu(&self, kind: &str, extra: Value) -> HitAction {
        let s = self.scope.borrow();
        if !s.on {
            return HitAction::None;
        }
        let mut p = json!({"kind": kind, "page": s.page, "visual": s.visual});
        if let (Some(o), Value::Object(e)) = (p.as_object_mut(), extra) {
            o.extend(e);
        }
        HitAction::Menu(p)
    }

    /// An action without Ctrl (`page`, `button`).
    pub fn plain(&self, action: Value) -> HitAction {
        if !self.on() {
            return HitAction::None;
        }
        HitAction::Send {
            action: Arc::new(action),
            ctrl: false,
        }
    }

    pub fn hit(&self, shape: HitShape, action: HitAction, tip: Vec<(String, String)>) -> Option<Hit> {
        let s = self.scope.borrow();
        if !s.on {
            return None;
        }
        if action == HitAction::None && tip.is_empty() {
            return None;
        }
        Some(Hit {
            visual: s.visual.clone(),
            shape,
            action,
            tip,
            tip_head: None,
            tip_marks: Vec::new(),
            item: None,
            check: None,
            cell: None,
            stop: None,
        })
    }
}

/// A point of the data being drawn as a point of the visual: in a small-multiple panel, its
/// columns past the split one moved up by one and the panel's value added.
fn widen_in(panel: Option<&(usize, Value)>, point: &Point) -> Point {
    let Some((ci, value)) = panel else {
        return point.clone();
    };
    let mut out: Point = point
        .iter()
        .map(|(c, v)| (if c >= ci { c.saturating_add(1) } else { *c }, v.clone()))
        .collect();
    out.push((*ci, value.clone()));
    out
}

/// A visual whose items (a grid's rows or columns, a multi-row card's cards, a chart's
/// categories) overflow it, scrolled to the reader's item (`RenderOptions::scroll`, #35): what
/// the app needs to lay its scroll bar over the drawing and scroll it ([`scroll_view`]).
#[derive(Debug, Clone, Copy)]
pub(crate) struct ScrollView {
    /// What the items are: `rows`, `columns`, `cards`, `categories`, `steps`, `multiples` or `entries`
    /// (the scroll bar's label).
    pub unit: &'static str,
    /// The strip runs sideways: its thumb moves along x (a grid's columns, a column chart's
    /// categories); else down.
    pub across: bool,
    /// The visual's second scroll position, kept under [`across_key`] (a grid's columns beside
    /// its rows); else under the visual's name.
    pub second: bool,
    /// The first item drawn, the items that fit whole, the items the renderer has (the scroll
    /// range) and the items of the whole result.
    pub first: usize,
    pub shown: usize,
    pub count: usize,
    pub all: usize,
    /// An item's length along the strip (the wheel's step).
    pub step: f32,
    /// The items one step scrolls (a row of small multiples' panels); 1 for others. The first
    /// item drawn is then a multiple of it.
    pub per: usize,
    /// The scroll bar's strip (x, y, w, h), in the pixels of the canvas the visual's items are
    /// drawn on, its thumb's start and length along that strip, and the start and length of the
    /// track that thumb runs in.
    pub bar: (f32, f32, f32, f32),
    pub thumb: (f32, f32),
    pub track: (f32, f32),
}

impl ScrollView {
    /// The first item drawn when the reader asked for `want`: the last items given end the view.
    pub fn first_of(want: usize, count: usize, shown: usize) -> usize {
        want.min(count.saturating_sub(shown))
    }

    /// Where a thumb `len` long starts down a track `track` long, `first` of `all` items scrolled
    /// past, `shown` of them in view.
    pub fn thumb_at(track: f32, len: f32, first: usize, all: usize, shown: usize) -> f32 {
        let free = (track - len).max(0.0);
        let above = first as f32 / all.saturating_sub(shown).max(1) as f32;
        (free * above).clamp(0.0, free)
    }
}

/// The key of a visual's second scroll position in `RenderOptions::scroll` (a grid's first
/// column shown, beside its first row under the visual's name).
pub fn across_key(visual: &str) -> String {
    format!("{visual}\u{1f}across")
}

/// The keys of a map's view in `RenderOptions::scroll`: its centre across and down
/// ([`crate::chart_pack::map::UNIT`]) and the world's side in pixels, whole numbers.
pub fn map_keys(visual: &str) -> [String; 3] {
    ["x", "y", "side"].map(|part| format!("{visual}\u{1f}map-{part}"))
}

/// The key of a chart legend's scroll position in `RenderOptions::scroll` (the first entry shown),
/// beside the chart's own under the visual's name.
pub fn legend_key(visual: &str) -> String {
    format!("{visual}\u{1f}legend")
}

/// Records the `scroll_view` region of a legend whose entries overflow it, as [`scroll_view`]: its
/// position under [`legend_key`], and `last`, the first entry shown at its end (names have
/// their own widths, so the entries in view change along the way). `reversed`: its first entry is at
/// the right (a visual of BIcraft's own that laid itself out from right to left).
pub(crate) fn legend_view(
    cv: &mut crate::canvas::Canvas,
    ctx: &Ctx<'_>,
    area: (f32, f32, f32, f32),
    v: ScrollView,
    last: usize,
    reversed: bool,
) {
    let mut more = json!({"last": last});
    if reversed {
        more["reversed"] = json!(true);
    }
    record_view(cv, ctx, area, v, more);
}

/// Records the `scroll_view` region of a scroll bar one of BIcraft's own visuals drew, as
/// [`scroll_view`]: `start` is the first item in view before the reader scrolled (a tree opens on
/// its root) and `reversed` says that a sideways bar has its first item at the right.
pub(crate) fn pack_view(
    cv: &mut crate::canvas::Canvas,
    ctx: &Ctx<'_>,
    area: (f32, f32, f32, f32),
    v: ScrollView,
    start: usize,
    reversed: bool,
) {
    let mut more = json!({});
    if start > 0 {
        more["start"] = json!(start);
    }
    if reversed {
        more["reversed"] = json!(true);
    }
    record_view(cv, ctx, area, v, more);
}

/// Records the `scroll_view` region of the visual being drawn: its scroll bar's strip, where the
/// app lays the scroll bar (`crates/ui/src/visual_scroll.rs`), with `area` (x, y, w, h, the same
/// pixels as the strip), where the wheel scrolls, as offsets from the strip's corner, and `key`,
/// where the app keeps the reader's position (`RenderOptions::scroll`). The strip alone: a click
/// elsewhere on the visual still reaches its background and its items.
pub(crate) fn scroll_view(
    cv: &mut crate::canvas::Canvas,
    ctx: &Ctx<'_>,
    area: (f32, f32, f32, f32),
    v: ScrollView,
) {
    record_view(cv, ctx, area, v, json!({}));
}

fn record_view(
    cv: &mut crate::canvas::Canvas,
    ctx: &Ctx<'_>,
    area: (f32, f32, f32, f32),
    v: ScrollView,
    more: Value,
) {
    // a small multiple's panel does not scroll: the grid holds the visual's position
    if !ctx.ix.on() || ctx.ix.in_panel() {
        return;
    }
    let (x, y, w, h) = v.bar;
    let shape = HitShape::Rect { x, y, w, h };
    let name = ctx.ix.page_visual().1;
    let key = if more.get("last").is_some() {
        legend_key(&name)
    } else if v.second {
        across_key(&name)
    } else {
        name
    };
    let mut info = json!({
        "unit": v.unit, "across": v.across, "key": key, "first": v.first, "shown": v.shown,
        "count": v.count, "all": v.all, "step": v.step, "per": v.per.max(1), "area_x": area.0 - x,
        "area_y": area.1 - y, "area_w": area.2, "area_h": area.3, "thumb_at": v.thumb.0,
        "thumb_len": v.thumb.1, "track_at": v.track.0, "track_len": v.track.1,
    });
    if let (Some(o), Value::Object(more)) = (info.as_object_mut(), more) {
        o.extend(more);
    }
    cv.hit(ctx.ix.hit(shape, ctx.ix.menu("scroll_view", info), Vec::new()));
}

/// The keys of a point's values.
fn keys_of(identity: TextIdentity, p: &Point) -> Vec<(usize, SelKey)> {
    p.iter().map(|(c, v)| (*c, sel_key(identity, v))).collect()
}

/// Whether two values are one: texts as the model's language stores them (`identity`:
/// [`Ctx::identity`]), others exactly.
pub fn same(identity: TextIdentity, a: &Value, b: &Value) -> bool {
    match (a, b) {
        (Value::String(x), Value::String(y)) => identity.same(x, y),
        (Value::Number(x), Value::Number(y)) => x.as_f64() == y.as_f64(),
        _ => a == b,
    }
}

/// The grouping values of category `i` and series `j` of a chart (the viewer's `cdPoint`).
pub fn cd_point(cd: &ChartData, i: Option<usize>, j: Option<usize>) -> Point {
    let mut p = Vec::new();
    // (the others are no data point)
    if i.is_some() && i == cd.rest {
        return p;
    }
    if let (Some(ci), Some(i)) = (cd.ci, i) {
        p.push((ci, cd.raw.get(i).cloned().unwrap_or(Value::Null)));
        for (k, j) in cd.more.iter().enumerate() {
            let x = cd
                .raw_more
                .get(i)
                .and_then(|m| m.get(k))
                .cloned()
                .unwrap_or(Value::Null);
            p.push((*j, x));
        }
    }
    let se = j.and_then(|j| cd.series.get(j));
    if let (Some(li), Some(se)) = (cd.li, se)
        && !se.y2
    {
        p.push((li, se.raw.clone()));
    }
    p
}

/// Tooltip rows of category `i`, series `j` (the viewer's `cdTip`).
pub fn cd_tip(cd: &ChartData, i: usize, j: usize, ctx: &Ctx<'_>) -> Vec<(String, String)> {
    let Some(se) = cd.series.get(j) else {
        return Vec::new();
    };
    let mut rows = Vec::new();
    if cd.ci.is_some() {
        rows.push((cd.cat_name.clone(), cd.cats.get(i).cloned().unwrap_or_default()));
    }
    let legend = cd.li.is_some() && !se.y2;
    // (those of a pie are of no member of its details)
    let whole = cd.rest == Some(i) && se.pts.get(i).copied().flatten().is_some();
    if legend && !whole {
        rows.push((cd.legend_name.clone(), se.name.clone()));
    }
    let label = if legend {
        se.col.name.clone()
    } else {
        se.name.clone()
    };
    let fmt = |x: Option<f64>| match x {
        None => ctx.blank(),
        Some(x) => cell_as(&json!(x), &se.cf(i), ctx),
    };
    rows.push((label, fmt(se.vals.get(i).copied().flatten())));
    if let Some(h) = se.hvals.as_ref().map(|h| h.get(i).copied().flatten()) {
        rows.push((ctx.own("highlighted"), fmt(h)));
    }
    rows.extend(err_tip(se, i, ctx));
    rows
}

/// The error bar rows of point `i`'s tooltip (`error.tooltipShow`, `error.tooltipFormat`): the
/// upper and the lower bound, or the range.
fn err_tip(se: &crate::data::Series, i: usize, ctx: &Ctx<'_>) -> Vec<(String, String)> {
    let (Some(how), Some(v), Some((u, l))) = (
        se.err_tip,
        se.vals.get(i).copied().flatten(),
        se.err.get(i).copied(),
    ) else {
        return Vec::new();
    };
    let (up, down) = crate::error_text::texts(how, v, u, l, &|x| cell_as(&json!(x), &se.cf(i), ctx), &|x| {
        ctx.loc.percent(x, 0, 1)
    });
    let ranged = how == crate::error_text::BoundFormat::Range && u.is_some() && l.is_some();
    let upper = if ranged { "error_range" } else { "error_upper" };
    [(upper, up), ("error_lower", down)]
        .into_iter()
        .filter_map(|(name, t)| Some((ctx.own(name), t?)))
        .collect()
}

/// The tooltip of category `i` of a line chart's `lines` (indices of its series), as Power BI
/// Desktop 2.160.1233.0 shows it (docs/formats/tooltips.md): the category as a bold head, then
/// each line's value there, in series order, with the line's colour; a line without a value there
/// has no row. At most `max` rows. Returns the head, the rows and each row's colour.
pub fn line_tip(
    cd: &ChartData,
    lines: &[usize],
    i: usize,
    max: usize,
    ctx: &Ctx<'_>,
) -> (Option<String>, Vec<(String, String)>, Vec<Option<[u8; 3]>>) {
    let head = cd.ci.and_then(|_| cd.cats.get(i).cloned());
    let mut rows = Vec::new();
    let mut marks = Vec::new();
    for se in lines.iter().filter_map(|j| cd.series.get(*j)) {
        let Some(x) = se.vals.get(i).copied().flatten() else {
            continue;
        };
        if rows.len() >= max {
            break;
        }
        rows.push((se.name.clone(), cell_as(&json!(x), &se.cf(i), ctx)));
        let color = se.color.shown();
        marks.push(Some([color.0, color.1, color.2]));
        for row in err_tip(se, i, ctx) {
            if rows.len() >= max {
                break;
            }
            rows.push(row);
            marks.push(None);
        }
        if let Some(h) = se.hvals.as_ref().map(|h| h.get(i).copied().flatten())
            && rows.len() < max
        {
            let part = h.map_or_else(|| ctx.blank(), |h| cell_as(&json!(h), &se.cf(i), ctx));
            rows.push((ctx.own("highlighted"), part));
            marks.push(None);
        }
    }
    (head, rows, marks)
}

/// A cell as the viewer's `fmtCell` writes it.
pub fn cell(x: &Value, c: &Col, ctx: &Ctx<'_>) -> String {
    cell_as(x, &c.cf(), ctx)
}

/// [`cell`] under the format of the value itself.
pub fn cell_as(x: &Value, c: &crate::fmt::ColFmt, ctx: &Ctx<'_>) -> String {
    crate::fmt::fmt_cell(x, Some(c), &ctx.loc, false)
}

/// Draws one data-point rectangle of a chart as the viewer's `ixMark` + `hlBar`: the whole mark
/// faded when the selection leaves it out, or when the visual is highlighted (then the
/// highlighted part `part`, a rectangle, is drawn opaque over it); records its hit.
#[allow(clippy::too_many_arguments)]
pub(crate) fn bar_mark(
    cv: &mut crate::canvas::Canvas,
    ctx: &Ctx<'_>,
    cd: &ChartData,
    i: usize,
    j: Option<usize>,
    rect: (f32, f32, f32, f32),
    c: crate::canvas::Rgb,
    part: Option<Option<(f32, f32, f32, f32)>>,
) {
    let pt = cd_point(cd, Some(i), j);
    let (x, y, w, h) = rect;
    let alpha = match part {
        Some(_) => DIM,
        None => ctx.ix.alpha(&pt),
    };
    cv.rect(x, y, w, h, c, alpha);
    if let Some(Some((px, py, pw, ph))) = part {
        cv.rect(px, py, pw, ph, c, 1.0);
    }
    if ctx.ix.on() {
        let tip = cd_tip(cd, i, j.unwrap_or(0), ctx);
        let measure = j.and_then(|j| cd.series.get(j)).and_then(|se| se.src);
        cv.hit(ctx.ix.hit(
            HitShape::Rect { x, y, w, h },
            ctx.ix.select_value(&pt, measure),
            tip,
        ));
    }
}

/// The highlighted value of series `j` at category `i`: `None` when the visual is not
/// highlighted, `Some(None)` when nothing of that point is.
pub(crate) fn hv(cd: &ChartData, i: usize, j: usize) -> Option<Option<f64>> {
    cd.series
        .get(j)
        .and_then(|s| s.hvals.as_ref())
        .map(|h| h.get(i).copied().flatten())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shapes_contain_their_points() {
        let r = HitShape::Rect {
            x: 10.0,
            y: 10.0,
            w: 5.0,
            h: 5.0,
        };
        assert!(r.contains(12.0, 12.0));
        assert!(!r.contains(16.0, 12.0));
        let c = HitShape::Circle {
            cx: 0.0,
            cy: 0.0,
            r: 2.0,
        };
        assert!(c.contains(1.0, 1.0) && !c.contains(2.0, 2.0));
        let q = std::f32::consts::FRAC_PI_2;
        // the first quarter clockwise from 12 o'clock: up-right
        let s = HitShape::Sector {
            cx: 0.0,
            cy: 0.0,
            r0: 1.0,
            r1: 10.0,
            a0: 0.0,
            a1: q,
        };
        assert!(s.contains(3.0, -3.0));
        assert!(!s.contains(-3.0, -3.0) && !s.contains(3.0, 3.0) && !s.contains(0.1, -0.1));
        // a sector crossing 12 o'clock
        let w = HitShape::Sector {
            cx: 0.0,
            cy: 0.0,
            r0: 0.0,
            r1: 10.0,
            a0: -q,
            a1: q,
        };
        assert!(w.contains(-3.0, -3.0) && w.contains(3.0, -3.0) && !w.contains(0.0, 3.0));
        assert_eq!(r.moved(1.0, 2.0).bounds(), (11.0, 12.0, 5.0, 5.0));
    }

    #[test]
    fn selection_matches_shared_values_without_case() {
        let ix = Ix::new(true);
        ix.enter(
            "P",
            &json!({"name": "V", "interaction": {"selected": {"points": [[{"c": 0, "v": "Bikes"}]]}}}),
            TextIdentity::default(),
        );
        assert_eq!(
            ix.selected(&vec![(0, json!("bikes")), (1, json!(2025))]),
            Some(true)
        );
        assert_eq!(ix.selected(&vec![(0, json!("Cars"))]), Some(false));
        assert_eq!(ix.alpha(&vec![(0, json!("Cars"))]), DIM);
        ix.enter("P", &json!({"name": "W"}), TextIdentity::default());
        assert_eq!(ix.selected(&vec![(0, json!("Cars"))]), None);
        let HitAction::Send { action, ctrl } = ix.select(&vec![(0, json!("Cars"))]) else {
            panic!("a select action");
        };
        assert!(ctrl);
        assert_eq!(action["visual"], "W");
        let hit = ix.hit(
            HitShape::Circle {
                cx: 0.0,
                cy: 0.0,
                r: 1.0,
            },
            ix.select(&vec![(0, json!(1))]),
            vec![],
        );
        assert_eq!(
            hit.and_then(|h| h.action_for(true)).map(|a| a["ctrl"].clone()),
            Some(json!(true))
        );
        // hits off: nothing recorded, no action
        let off = Ix::new(false);
        assert_eq!(off.select(&vec![(0, json!(1))]), HitAction::None);
        assert!(
            off.hit(
                HitShape::Circle {
                    cx: 0.0,
                    cy: 0.0,
                    r: 1.0
                },
                HitAction::None,
                vec![("a".into(), "b".into())]
            )
            .is_none()
        );
    }

    /// The pieces of one mark are sent with what it selects written once; another mark has its own, though it
    /// selects the same.
    #[test]
    fn a_mark_of_many_pieces_is_sent_its_action_once() {
        let action = |v: &str| Arc::new(json!({"action": "select", "point": [{"c": 0, "v": v}]}));
        let (a, b) = (action("a"), action("a"));
        let hit = |x: f32, action: &Arc<Value>, tip: &str| Hit {
            visual: "V".into(),
            shape: HitShape::Circle {
                cx: x,
                cy: 0.0,
                r: 4.0,
            },
            action: HitAction::Send {
                action: action.clone(),
                ctrl: true,
            },
            tip: vec![("K".into(), tip.into())],
            tip_head: None,
            tip_marks: Vec::new(),
            item: None,
            check: None,
            cell: None,
            stop: None,
        };
        let hits = [
            hit(0.0, &a, "a"),
            hit(9.0, &a, "a"),
            hit(12.0, &a, "name"),
            hit(18.0, &b, "a"),
        ];
        let sent: Vec<Value> = list_json(&hits).map(|(j, _)| j).collect();
        assert_eq!(sent.len(), 4);
        assert_eq!(sent[0]["action"], *a);
        assert_eq!(
            sent[1],
            json!({"shape": {"circle": [9.0, 0.0, 4.0]}, "same": true})
        );
        assert_eq!(
            sent[2],
            json!({"shape": {"circle": [12.0, 0.0, 4.0]}, "same": true, "tip": [["K", "name"]]})
        );
        assert_eq!(sent[3]["action"], *b);
    }

    /// Moved from the engine's viewer drawings with `Hit::to_json` (the viewer's high-contrast
    /// pages use it too).
    #[test]
    fn hits_become_json_shapes() {
        let h = Hit {
            visual: "v".into(),
            shape: HitShape::Polygon {
                rings: vec![vec![(0.0, 0.0), (4.0, 0.0), (4.0, 3.0)]],
            },
            action: HitAction::Send {
                action: Arc::new(json!({"action": "select", "point": [{"c": 0, "v": "a"}]})),
                ctrl: true,
            },
            tip: vec![("K".into(), "a".into())],
            tip_head: None,
            tip_marks: Vec::new(),
            item: None,
            check: None,
            cell: None,
            stop: None,
        };
        let j = h.to_json().unwrap();
        assert_eq!(j["shape"]["poly"], json!([[0.0, 0.0], [4.0, 0.0], [4.0, 3.0]]));
        assert_eq!(j["ctrl"], true);
        assert_eq!(j["tip"], json!([["K", "a"]]));
        let none = Hit {
            action: HitAction::None,
            tip: Vec::new(),
            ..h.clone()
        };
        assert!(none.to_json().is_none());
        // a slicer item keeps its check (G175), a scroll bar's region its scroll data (#35);
        // another menu region stays out
        let item = Hit {
            check: Some(Check {
                label: "North".into(),
                state: 2,
                radio: false,
                index: 3,
                count: 9,
                per_row: 1,
                level: None,
            }),
            ..h.clone()
        };
        let j = item.to_json().unwrap();
        assert_eq!(j["check"]["label"], "North");
        assert_eq!(
            (j["check"]["state"].as_u64(), j["check"]["count"].as_u64()),
            (Some(2), Some(9))
        );
        let bar = Hit {
            action: HitAction::Menu(json!({"kind": "scroll_view", "first": 4, "across": true})),
            shape: HitShape::Rect {
                x: 1.0,
                y: 2.0,
                w: 3.0,
                h: 4.0,
            },
            ..h.clone()
        };
        let j = bar.to_json().unwrap();
        assert_eq!(j["scroll"]["first"], 4);
        assert_eq!(j["shape"]["rect"], json!([1.0, 2.0, 3.0, 4.0]));
        // a slicer's box says what it opens
        let list = Hit {
            action: HitAction::Popup(json!({"kind": "dropdown", "visual": "v"})),
            tip: Vec::new(),
            ..h.clone()
        };
        let j = list.to_json().unwrap();
        assert_eq!(
            (&j["popup"]["kind"], &j["action"]),
            (&json!("dropdown"), &Value::Null)
        );
        let menu = Hit {
            action: HitAction::Menu(json!({"kind": "matrix_row"})),
            tip: Vec::new(),
            ..h
        };
        assert!(menu.to_json().is_none());
    }
}
