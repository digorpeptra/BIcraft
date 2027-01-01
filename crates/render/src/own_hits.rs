//! The interactions of BIcraft's own visuals in the app (the ten of `crate::bvis`,
//! `crate::chart_pack` and the Spec visual, `crate::spec`): what their TypeScript runtime does
//! inside Power BI (docs/dev/community-visuals.md "Runtime"), drawn and recorded by the renderer so
//! the desktop and browser app, and the live viewer, behave the same.
//!
//! A layout says which primitives draw which data rows (a *target*: a bin, a box, a bullet, a
//! node, a link, a set…). Here each target becomes hit regions (`crate::hits`) whose click is a
//! `view.interact` `select` of the target's rows, as their selection ids over the visual's
//! identity columns (the TypeScript's `idOf` / `idRole`): one point per row, `point` the first
//! and `points` all of them when there are several (a list, or past 200 a set of rows,
//! `crate::row_set`). A target is drawn at [`crate::hits::DIM`]
//! when the visual is the source of a selection that leaves any of its rows out (the runtime's
//! `rowsOf` / `dimmed`), or when the layout faded it because another visual's selection
//! highlights none of its rows (`faded`, docs/formats/bicraft-visuals.md "Highlights"). Tooltips
//! are the TypeScript's rows, values written with their column's format.

use std::collections::HashSet;

use serde_json::{Value, json};

use crate::canvas::Canvas;
use crate::data::{Col, Ctx, Dataset, arr, get};
use crate::hits::{DIM, HitAction, HitShape, cell};
use crate::row_set::MAX_LISTED;
use crate::spec::{Prim, est};

/// Most identity columns of a point (the engine's cap).
const MAX_ID_COLUMNS: usize = 16;
/// Half the thickness of the hit band around a line, in pixels.
const LINE_SLOP: f64 = 3.0;

/// One thing the user selects and hovers: its data rows, the primitives drawn for it, points of
/// a line it is at (`at`), and its tooltip.
#[derive(Debug, Clone, Default)]
pub struct Target {
    pub rows: Vec<usize>,
    pub prims: Vec<usize>,
    /// Primitives that fade with it, and answer no pointer of their own: what an org chart's box holds.
    pub with: Vec<usize>,
    pub at: Vec<(f64, f64)>,
    pub tip: Vec<(String, String)>,
    /// Drawn dimmed: another visual's selection highlights none of its rows.
    pub faded: bool,
    /// The data column of the measure it shows: See records follows it, where the visual has several.
    pub measure: Option<usize>,
    /// A `view.interact` action its click sends instead of selecting its rows (the org chart's
    /// collapse button: `{"action": "tree_toggle", "id"}`); the page and visual are added.
    pub send: Option<Value>,
    /// Its category in a line chart's plot ([`crate::hits::Hit::stop`]).
    pub stop: Option<(u32, u32)>,
    /// A mark of events over a line chart: it selects nothing, the keyboard reaches it, and the web
    /// address it opens (empty: none).
    pub event: Option<String>,
    /// Those events, as their table gives them (`chart_pack::events`).
    pub events: Option<Value>,
    /// The data column of its measure, when a click selects that measure's mark alone (a waterfall's
    /// step beside other measures); without rows, the measure is all it selects.
    pub mark: Option<usize>,
    /// The part of the drawing it is, when the data does not give its rows ([`crate::crowd::Part`]): a click
    /// selects the rows the engine finds there.
    pub part: Option<Value>,
    /// Under later marks as large ([`crate::crowd::on_top`]): drawn, but the pointer is never on it.
    pub under: bool,
}

impl Target {
    /// Whether a click on it does what a click on `other` does. (Every field is named: a new one says here whether a
    /// click depends on it.)
    fn selects_as(&self, other: &Target) -> bool {
        let Target {
            rows,
            measure,
            send,
            event,
            mark,
            part,
            prims: _,
            with: _,
            at: _,
            events: _,
            tip: _,
            faded: _,
            stop: _,
            under: _,
        } = self;
        (rows, measure, send, event, mark, part)
            == (
                &other.rows,
                &other.measure,
                &other.send,
                &other.event,
                &other.mark,
                &other.part,
            )
    }
}

/// The dataset columns of the visual's identity roles that can be selected (grouping columns:
/// a measure gives no selection id).
pub fn id_cols(ds: &Dataset, roles: &[&str]) -> Vec<usize> {
    ds.cols
        .iter()
        .enumerate()
        .filter(|(_, c)| roles.iter().any(|r| c.role.eq_ignore_ascii_case(r)))
        .filter(|(_, c)| c.kind != "measure" && c.kind != "aggregation")
        .map(|(i, _)| i)
        .take(MAX_ID_COLUMNS)
        .collect()
}

/// The `view.interact` points of `rows`: each row's values in the identity columns, without
/// duplicates; one more than [`MAX_LISTED`] says that there are more than are listed.
pub fn points(ds: &Dataset, ids: &[usize], rows: &[usize]) -> Vec<Value> {
    let mut out: Vec<Value> = Vec::new();
    if ids.is_empty() {
        return out;
    }
    let point = |row: &Vec<Value>| {
        let of = |c: &usize| {
            let mut o = serde_json::Map::new();
            o.insert("c".into(), Value::from(*c));
            o.insert("v".into(), row.get(*c).cloned().unwrap_or(Value::Null));
            Value::Object(o)
        };
        Value::Array(ids.iter().map(of).collect())
    };
    if let [one] = rows {
        return ds.rows.get(*one).map(point).into_iter().collect();
    }
    let mut seen: HashSet<String> = HashSet::new();
    for r in rows {
        let Some(row) = ds.rows.get(*r) else { continue };
        let p = point(row);
        if seen.insert(p.to_string()) {
            out.push(p);
            if out.len() > MAX_LISTED {
                break;
            }
        }
    }
    out
}

/// The rows the visual's own selection matches (`interaction.selected.rows`); `None` when the
/// visual is not the source of a selection.
fn selected_rows(v: &Value) -> Option<HashSet<usize>> {
    let sel = get(get(v, "interaction"), "selected");
    if !sel.is_object() {
        return None;
    }
    Some(
        arr(get(sel, "rows"))
            .iter()
            .take(100_000)
            .filter_map(|r| r.as_u64().and_then(|r| usize::try_from(r).ok()))
            .collect(),
    )
}

/// The marks of measures the visual's own selection holds (`interaction.selected.marks`): each its
/// measure's data column and its rows. Empty: the selection is of whole rows.
fn selected_marks(v: &Value) -> Vec<(usize, HashSet<usize>)> {
    let index = |x: &Value| x.as_u64().and_then(|x| usize::try_from(x).ok());
    arr(get(get(get(v, "interaction"), "selected"), "marks"))
        .iter()
        .take(MAX_LISTED)
        .filter_map(|m| {
            let rows = arr(get(m, "rows")).iter().take(100_000).filter_map(index);
            Some((index(get(m, "measure"))?, rows.collect()))
        })
        .collect()
}

/// The parts of the drawing that the visual's own selection holds (`interaction.selected.parts`).
fn selected_parts(v: &Value) -> &[Value] {
    arr(get(get(get(v, "interaction"), "selected"), "parts"))
}

/// Whether a target is drawn dimmed: the visual has a selection and the target has rows not all
/// of which it selects; with marks of measures, when none of them is its own.
fn dimmed(t: &Target, sel: Option<&HashSet<usize>>, marks: &[(usize, HashSet<usize>)]) -> bool {
    if let (Some(m), false) = (t.mark, marks.is_empty()) {
        return !marks.iter().any(|(measure, rows)| {
            *measure == m && t.rows.is_empty() == rows.is_empty() && t.rows.iter().all(|r| rows.contains(r))
        });
    }
    match sel {
        Some(s) => !t.rows.is_empty() && !t.rows.iter().all(|r| s.contains(r)),
        None => false,
    }
}

/// Whether a column holds values worked out for each row: a measure's or an aggregation's.
fn is_value(c: Option<&Col>) -> bool {
    c.is_some_and(|c| matches!(c.kind.as_str(), "measure" | "aggregation"))
}

/// Draws `prims` with the targets' selection state and records each target's hits.
pub(crate) fn draw(
    cv: &mut Canvas,
    prims: &[Prim],
    targets: &[Target],
    v: &Value,
    ds: &Dataset,
    ids: &[usize],
    ctx: &Ctx<'_>,
) {
    let sel = selected_rows(v);
    let marks = selected_marks(v);
    let parts = selected_parts(v);
    let left = |t: &Target| sel.is_some() && t.part.as_ref().is_some_and(|p| !parts.contains(p));
    let mut alpha = vec![1.0_f64; prims.len()];
    for t in targets
        .iter()
        .filter(|t| t.faded || dimmed(t, sel.as_ref(), &marks) || (t.rows.is_empty() && left(t)))
    {
        for p in t.prims.iter().chain(&t.with) {
            if let Some(a) = alpha.get_mut(*p) {
                *a = f64::from(DIM);
            }
        }
    }
    crate::spec::draw_with(cv, prims, ctx, &|i| alpha.get(i).copied().unwrap_or(1.0));
    // (a cell that is not drawn has its outline when it is chosen)
    for t in targets
        .iter()
        .filter(|t| sel.is_some() && !dimmed(t, sel.as_ref(), &marks))
    {
        if let ([i], false) = (&t.prims[..], t.rows.is_empty())
            && let Some(Prim::Poly { points, opacity, .. }) = prims.get(*i)
            && *opacity <= 0.0
        {
            let l: Vec<(f32, f32)> = points.iter().map(|p| (p.0 as f32, p.1 as f32)).collect();
            if let Some(p) = crate::canvas::poly(&l, true) {
                cv.stroke_plain(&p, ctx.fg, 1.0, 2.0, None);
            }
        }
    }
    if !ctx.ix.on() {
        return;
    }
    let off = ctx.ix.scope.borrow().panel.is_some();
    let (page, visual) = ctx.ix.page_visual();
    let all = crate::row_set::Rows::new(&ds.rows, ids);
    let several = ds.cols.iter().filter(|c| is_value(Some(c))).count() > 1;
    let mut select = serde_json::Map::new();
    for (k, v) in [("action", "select"), ("page", &page), ("visual", &visual)] {
        select.insert(k.into(), Value::from(v));
    }
    let mut before: Option<(&Target, HitAction)> = None;
    for t in targets.iter().filter(|t| !t.under) {
        // (a node and its name, the dots of a trend: they select the same, which is kept once)
        let again = before.take().filter(|(b, _)| b.selects_as(t));
        let pts = if again.is_some() {
            Vec::new()
        } else {
            points(ds, ids, &t.rows)
        };
        let action = match (pts.first(), &t.send) {
            _ if again.is_some() => again.map_or(HitAction::None, |(_, action)| action),
            (_, Some(send)) if !off => {
                let mut a = send.clone();
                if let Some(o) = a.as_object_mut() {
                    o.insert("page".into(), json!(page));
                    o.insert("visual".into(), json!(visual));
                }
                HitAction::Send {
                    action: a.into(),
                    ctrl: false,
                }
            }
            (_, Some(_)) => HitAction::None,
            _ if t.event.is_some() => {
                HitAction::Menu(json!({"kind": "event", "page": page, "visual": visual, "link": t.event, "events": t.events}))
            }
            _ if t.part.is_some() && t.rows.is_empty() && !off => HitAction::Send {
                action: json!({"action": "select", "page": page, "visual": visual, "point": [], "points": t.part}).into(),
                ctrl: true,
            },
            (Some(first), None) if !off => {
                let mut o = select.clone();
                o.insert("point".into(), first.clone());
                let mut a = Value::Object(o);
                if let Some(m) = t.measure.filter(|m| several && is_value(ds.cols.get(*m))) {
                    a["measure"] = json!(m);
                }
                if pts.len() > MAX_LISTED {
                    a["points"] = all.set(&t.rows);
                } else if pts.len() > 1 {
                    a["points"] = Value::Array(pts);
                }
                if let Some(m) = t.mark {
                    a["measure"] = json!(m);
                }
                HitAction::Send {
                    action: a.into(),
                    ctrl: true,
                }
            }
            (None, None) if !off && t.rows.is_empty() && t.mark.is_some() => HitAction::Send {
                action: json!({"action": "select", "page": page, "visual": visual, "point": [], "measure": t.mark}).into(),
                ctrl: true,
            },
            _ => HitAction::None,
        };
        let mut shapes: Vec<HitShape> = t
            .prims
            .iter()
            .filter_map(|p| prims.get(*p))
            .flat_map(shapes_of)
            .collect();
        shapes.extend(t.at.iter().map(|(x, y)| HitShape::Circle {
            cx: *x as f32,
            cy: *y as f32,
            r: 5.0,
        }));
        for s in shapes {
            cv.hit(ctx.ix.hit(s, action.clone(), t.tip.clone()).map(|mut h| {
                h.stop = t.stop;
                h
            }));
        }
        before = Some((t, action));
    }
}

/// The hit regions of a primitive: its own shape, a band around a line, a text's box.
pub(crate) fn shapes_of(p: &Prim) -> Vec<HitShape> {
    let f = |x: f64| x as f32;
    match p {
        Prim::Rect { x, y, w, h, .. } => vec![HitShape::Rect {
            x: f(*x),
            y: f(*y),
            w: f(w.max(1.0)),
            h: f(h.max(1.0)),
        }],
        Prim::Circle { cx, cy, r, .. } => vec![HitShape::Circle {
            cx: f(*cx),
            cy: f(*cy),
            r: f(r.max(4.0)),
        }],
        Prim::Poly { points, .. } if points.len() >= 3 => vec![HitShape::Polygon {
            rings: vec![points.iter().map(|(x, y)| (f(*x), f(*y))).collect()],
        }],
        Prim::Poly { .. } | Prim::Bands { .. } | Prim::Icon { .. } => Vec::new(),
        Prim::Line {
            x1,
            y1,
            x2,
            y2,
            width,
            ..
        } => band((*x1, *y1), (*x2, *y2), *width).into_iter().collect(),
        // (what shows of a line of more points than a line takes)
        Prim::Path { points, width, .. } if points.len() >= 2 => vec![HitShape::Band {
            points: crate::sampling::in_pixels(points.iter().map(|(x, y)| (f(*x), f(*y))).collect(), 1.0),
            half: f((width / 2.0).max(LINE_SLOP)),
        }],
        Prim::Path { .. } => Vec::new(),
        Prim::Text {
            x,
            y,
            text,
            size,
            anchor,
            rotate,
            ..
        } if *rotate == 0.0 && !text.is_empty() => {
            let w = est(text, *size);
            let x0 = match *anchor {
                "middle" => x - w / 2.0,
                "end" => x - w,
                _ => *x,
            };
            vec![HitShape::Rect {
                x: f(x0),
                y: f(y - size / 2.0),
                w: f(w),
                h: f(*size),
            }]
        }
        Prim::Text { .. } => Vec::new(),
    }
}

/// A band of half-width `width / 2` (at least [`LINE_SLOP`]) around the segment `a`–`b`.
fn band(a: (f64, f64), b: (f64, f64), width: f64) -> Option<HitShape> {
    let (dx, dy) = (b.0 - a.0, b.1 - a.1);
    let len = (dx * dx + dy * dy).sqrt();
    let half = (width / 2.0).max(LINE_SLOP);
    if !(len.is_finite() && half.is_finite()) {
        return None;
    }
    let (nx, ny) = if len > 1e-9 {
        (-dy / len * half, dx / len * half)
    } else {
        (0.0, half)
    };
    // a degenerate segment: a square around its point
    let (ex, ey) = if len > 1e-9 { (0.0, 0.0) } else { (half, 0.0) };
    let ring = vec![
        ((a.0 + nx - ex) as f32, (a.1 + ny - ey) as f32),
        ((b.0 + nx + ex) as f32, (b.1 + ny + ey) as f32),
        ((b.0 - nx + ex) as f32, (b.1 - ny + ey) as f32),
        ((a.0 - nx - ex) as f32, (a.1 - ny - ey) as f32),
    ];
    Some(HitShape::Polygon { rings: vec![ring] })
}

// ---------------------------------------------------------------------------------------------
// Tooltips (the TypeScript's, in the UI's language)

/// The phrase `en` of the visuals' catalogue in the UI's language.
pub(crate) fn word(ctx: &Ctx<'_>, en: &'static str) -> String {
    crate::visual_words::word(&ctx.ui_lang, en).to_string()
}

/// Column `c`'s cell at row `r`, written with its own format, else its column's (`(Blank)` for a
/// blank).
pub(crate) fn cell_text(ds: &Dataset, c: usize, r: usize, ctx: &Ctx<'_>) -> Option<String> {
    let x = ds.rows.get(r)?.get(c)?;
    Some(if x.is_null() {
        ctx.blank()
    } else {
        crate::hits::cell_as(x, ds.shown_as(r, c)?.as_ref(), ctx)
    })
}

/// A number written with column `c`'s format (none: as BIcraft writes numbers).
pub(crate) fn num_text(ds: &Dataset, c: Option<usize>, x: f64, ctx: &Ctx<'_>) -> String {
    if !x.is_finite() {
        return ctx.blank();
    }
    match c.and_then(|c| ds.cols.get(c)) {
        Some(col) => cell(&json!(x), col, ctx),
        None => crate::spec::fmt_auto(x),
    }
}

/// The first column of `role`.
pub(crate) fn role_col(ds: &Dataset, role: &str) -> Option<usize> {
    ds.cols.iter().position(|c| c.role.eq_ignore_ascii_case(role))
}

/// The tooltip line of column `c` at row `r` (none without the column): its name and value.
pub(crate) fn tip_line(ds: &Dataset, c: Option<usize>, r: usize, ctx: &Ctx<'_>) -> Vec<(String, String)> {
    let Some(c) = c else { return Vec::new() };
    // (a picture has no tooltip)
    if !ctx.ix.on() {
        return Vec::new();
    }
    match (ds.cols.get(c), cell_text(ds, c, r, ctx)) {
        (Some(col), Some(t)) => vec![(col_name(col), t)],
        _ => Vec::new(),
    }
}

fn col_name(c: &Col) -> String {
    crate::data::clip(&c.name, 120)
}

/// Every field of row `r` (a one-row target's tooltip, the TypeScript's `rowTooltip`).
pub(crate) fn row_tip(ds: &Dataset, r: usize, ctx: &Ctx<'_>) -> Vec<(String, String)> {
    (0..ds.cols.len().min(16))
        .flat_map(|c| tip_line(ds, Some(c), r, ctx))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lines_texts_and_shapes_have_hit_regions() {
        let l = crate::spec::line(0.0, 10.0, 100.0, 10.0, "#000000", 1.0);
        let s = shapes_of(&l);
        assert_eq!(s.len(), 1);
        assert!(s[0].contains(50.0, 12.0) && !s[0].contains(50.0, 14.0));
        let t = crate::spec::text(50.0, 20.0, "Hello".into(), 10.0, "#000000", "middle", 0.0);
        let s = shapes_of(&t);
        assert!(s[0].contains(50.0, 20.0) && !s[0].contains(80.0, 20.0));
        let p = Prim::Path {
            points: vec![(0.0, 0.0), (10.0, 10.0), (20.0, 0.0)],
            stroke: "#000000".into(),
            width: 2.0,
            ink: crate::inks::Ink::Plain,
        };
        // one region holds the whole line, whatever its segments
        let s = shapes_of(&p);
        assert_eq!(s.len(), 1);
        assert!(
            [(5.0, 5.0), (10.0, 10.0), (15.0, 5.0)]
                .iter()
                .all(|p| s[0].contains(p.0, p.1))
        );
        assert!(!s[0].contains(10.0, 0.0));
        assert!(s[0].distance(10.0, 0.0) > 1.0);
        // a degenerate segment still has an area
        assert!(band((5.0, 5.0), (5.0, 5.0), 1.0).is_some_and(|b| b.contains(5.0, 5.0)));
    }

    #[test]
    fn a_target_is_dimmed_when_the_selection_leaves_a_row_out() {
        let t = Target {
            rows: vec![1, 2],
            ..Target::default()
        };
        assert!(!dimmed(&t, None, &[]));
        assert!(!dimmed(&t, Some(&HashSet::from([1, 2, 3])), &[]));
        assert!(dimmed(&t, Some(&HashSet::from([1])), &[]));
        assert!(dimmed(&t, Some(&HashSet::from([])), &[]));
        assert!(!dimmed(&Target::default(), Some(&HashSet::from([1])), &[]));
    }

    /// A flow of a map is drawn in pieces, each in its own shade: dimmed, it is as light where two
    /// pieces meet as along them.
    #[test]
    fn a_dimmed_curve_in_pieces_has_no_bead_where_they_meet() {
        let fonts = crate::FontBook::bundled_only();
        let snap = json!({"report": {"theme": Value::Null, "pages": []}});
        let ctx = Ctx::new(&snap, &fonts, None);
        let piece = |a: f64, b: f64| Prim::Path {
            points: vec![(a, 20.0), (b, 20.0)],
            stroke: "#000000".into(),
            width: 16.0,
            ink: crate::inks::Ink::Plain,
        };
        let mut cv = Canvas::new(100.0, 40.0, 1.0).unwrap();
        cv.rect(0.0, 0.0, 100.0, 40.0, crate::canvas::Rgb::WHITE, 1.0);
        let pieces = [piece(10.0, 50.0), piece(50.0, 90.0)];
        crate::spec::draw_with(&mut cv, &pieces, &ctx, &|_| f64::from(DIM));
        let shade = |x: u32| cv.pm.pixel(x, 20).unwrap().red();
        let meet: Vec<u8> = (44..56).map(shade).collect();
        assert!(meet.iter().all(|s| *s == shade(30)), "{meet:?}, {}", shade(30));
        assert!(shade(30) < 255);
    }
}
