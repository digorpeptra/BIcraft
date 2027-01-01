//! What the pointer reads on a drawn page (G332, docs/formats/tooltips.md "Near a point"): the
//! plot areas of line and area charts, where any height reads the category nearest in x
//! ([`Plot`]), and the marks too small to aim at, read from a few pixels away ([`REACH`]). A
//! click keeps to the regions under the pointer (`crate::hits::hit_at`): nothing here widens
//! what it does. [`Index`] finds both without going through every region of the page, since the
//! lookup runs at each move of the pointer.
//!
//! Role: find visual value

use serde_json::{Value, json};

use crate::canvas::{Canvas, Rgb};
use crate::data::{ChartData, Ctx};
use crate::hits::{Hit, HitAction, HitShape, MAX_HITS};

/// How far from a small mark, in report pixels, the pointer still reads it.
pub const REACH: f32 = 5.0;
/// A mark narrower or shorter than this, in report pixels, is a small one.
pub const SMALL: f32 = 12.0;
/// Most rows a tooltip shows, and a [`Stop`] keeps.
pub const MAX_ROWS: usize = 12;
/// Most dots a page's stops keep, all plots together.
const MAX_DOTS: usize = 200_000;
/// Most categories [`plots_json`] writes.
const MAX_JSON_STOPS: usize = 5_000;
/// Least contrast of a plot's guide line with what it is drawn on.
const GUIDE_CONTRAST: f32 = 3.0;

/// The plot area of a line or area chart (one per small-multiple panel).
#[derive(Debug, Clone, PartialEq)]
pub struct Plot {
    pub visual: String,
    /// x, y, w, h in the page's report pixels.
    pub area: (f32, f32, f32, f32),
    /// The colour of the guide line, as painted (set once the page is drawn, [`set_guides`]).
    pub guide: [u8; 3],
    /// The categories where a line has a value, by x (from the right in a turned visual).
    pub stops: Vec<Stop>,
}

/// One category of a [`Plot`].
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Stop {
    pub x: f32,
    /// The tooltip: its bold head, its rows and each row's series colour (as [`Hit`]'s).
    pub head: Option<String>,
    pub rows: Vec<(String, String)>,
    pub marks: Vec<Option<[u8; 3]>>,
    /// Each line's value there: its y and its line's colour, as painted.
    pub dots: Vec<(f32, [u8; 3])>,
}

impl Plot {
    fn moved(&self, dx: f32, dy: f32, (w, h): (f32, f32)) -> Plot {
        // the part of it the canvas it was drawn on shows
        let (x, y, aw, ah) = self.area;
        let (x0, y0) = (x.max(0.0), y.max(0.0));
        let (x1, y1) = ((x + aw).min(w), (y + ah).min(h));
        let mut out = self.clone();
        out.area = (x0 + dx, y0 + dy, (x1 - x0).max(0.0), (y1 - y0).max(0.0));
        for s in &mut out.stops {
            s.x += dx;
            for d in &mut s.dots {
                d.0 += dy;
            }
        }
        out
    }

    /// The plot in a visual turned from right to left, as [`Hit::mirrored`]: its stops keep their
    /// numbers, so their x go down.
    pub(crate) fn mirrored(&self, axis: f32) -> Plot {
        let mut out = self.clone();
        out.area.0 = axis - self.area.0 - self.area.2;
        for s in &mut out.stops {
            s.x = axis - s.x;
        }
        out
    }

    /// Whether the point is in the plot area.
    pub fn contains(&self, x: f32, y: f32) -> bool {
        let (ax, ay, w, h) = self.area;
        w > 0.0 && h > 0.0 && x >= ax && x <= ax + w && y >= ay && y <= ay + h
    }

    /// The index of the stop nearest in x.
    pub fn nearest(&self, x: f32) -> Option<usize> {
        let down = matches!((self.stops.first(), self.stops.last()), (Some(a), Some(b)) if a.x > b.x);
        let after = self
            .stops
            .partition_point(|s| if down { s.x > x } else { s.x < x });
        let gap = |i: usize| self.stops.get(i).map(|s| (s.x - x).abs());
        match (after.checked_sub(1).and_then(gap), gap(after)) {
            (Some(a), Some(b)) if a <= b => after.checked_sub(1),
            (_, Some(_)) => Some(after),
            (Some(_), None) => after.checked_sub(1),
            (None, None) => None,
        }
    }

    fn to_json(&self) -> Value {
        let hex = |c: &[u8; 3]| format!("#{:02x}{:02x}{:02x}", c[0], c[1], c[2]);
        let (x, y, w, h) = self.area;
        json!({
            "area": [x, y, w, h],
            "guide": hex(&self.guide),
            "stops": self.stops.iter().map(|s| json!({
                "x": s.x,
                "head": s.head,
                "rows": s.rows.iter().map(|(k, v)| json!([k, v])).collect::<Vec<_>>(),
                "marks": s.marks.iter().map(|m| m.as_ref().map(hex)).collect::<Vec<_>>(),
                "dots": s.dots.iter().map(|(y, c)| json!([y, hex(c)])).collect::<Vec<_>>(),
            })).collect::<Vec<_>>(),
        })
    }
}

/// A page's plots as the live viewer's page reads them (`plots`, docs/dev/interface.md "The older HTML page"), up to
/// [`MAX_JSON_STOPS`] categories.
pub fn plots_json(plots: &[Plot]) -> Vec<Value> {
    let mut left = MAX_JSON_STOPS;
    plots
        .iter()
        .take_while(|p| {
            let n = p.stops.len();
            let fits = n <= left;
            left = left.saturating_sub(n);
            fits
        })
        .map(Plot::to_json)
        .collect()
}

/// Points looked at along each side of a plot for the colour behind it.
const SAMPLES: usize = 24;

/// Gives each plot of the finished page its guide line's colour, by what is drawn there (the
/// page's, the visual's or an image's background): the theme's muted text colour, or its text
/// colour, black or white when that one does not stand out; high contrast included.
pub(crate) fn set_guides(cv: &mut Canvas, ctx: &Ctx<'_>) {
    let mut plots = std::mem::take(&mut cv.plots);
    for p in &mut plots {
        p.guide = guide_on(ground(cv, p.area).unwrap_or_else(|| ctx.bg.shown()), ctx);
    }
    cv.plots = plots;
}

/// The colour most of an area shows.
fn ground(cv: &Canvas, (x, y, w, h): (f32, f32, f32, f32)) -> Option<Rgb> {
    let mut seen: Vec<(Rgb, usize)> = Vec::new();
    let place = |k: usize| (k as f32 + 0.5) / SAMPLES as f32;
    for i in 0..SAMPLES {
        for j in 0..SAMPLES {
            let (px, py) = ((x + w * place(i)) * cv.scale, (y + h * place(j)) * cv.scale);
            if !(px >= 0.0 && py >= 0.0) {
                continue;
            }
            let Some(c) = cv.pm.pixel(px as u32, py as u32).filter(|c| c.alpha() == 255) else {
                continue;
            };
            let c = Rgb(c.red(), c.green(), c.blue());
            match seen.iter_mut().find(|s| s.0 == c) {
                Some(s) => s.1 += 1,
                None => seen.push((c, 1)),
            }
        }
    }
    seen.into_iter().max_by_key(|s| s.1).map(|s| s.0)
}

/// A guide line's colour over `bg`, both as painted.
fn guide_on(bg: Rgb, ctx: &Ctx<'_>) -> [u8; 3] {
    let ratio = |a: Rgb, b: Rgb| {
        let (a, b) = (a.lum() + 0.05, b.lum() + 0.05);
        (a / b).max(b / a)
    };
    let c = [ctx.muted, ctx.fg]
        .map(Rgb::shown)
        .into_iter()
        .find(|c| ratio(*c, bg) >= GUIDE_CONTRAST)
        .unwrap_or(if ratio(Rgb::WHITE, bg) > ratio(Rgb(0, 0, 0), bg) {
            Rgb::WHITE
        } else {
            Rgb(0, 0, 0)
        });
    [c.0, c.1, c.2]
}

/// Where a line chart's stops come from: its data as the tooltips read it, its lines (indices of
/// series), the categories drawn, and where a category and a line's value lie on the canvas.
pub(crate) struct Lines<'a> {
    pub cd: &'a ChartData,
    pub lines: &'a [usize],
    pub shown: &'a [usize],
    pub x: &'a dyn Fn(usize) -> f32,
    pub y: &'a dyn Fn(usize, usize) -> Option<f32>,
}

/// Records the plot area of a line chart. Returns, by category, its stop as [`Hit::stop`] names
/// it.
pub(crate) fn record(
    cv: &mut Canvas,
    ctx: &Ctx<'_>,
    area: (f32, f32, f32, f32),
    from: &Lines<'_>,
) -> std::collections::HashMap<usize, (u32, u32)> {
    let mut at = std::collections::HashMap::new();
    if !ctx.ix.on() {
        return at;
    }
    let mut stops: Vec<(usize, Stop)> = Vec::new();
    for &i in from.shown {
        let dots: Vec<(f32, [u8; 3])> = from
            .lines
            .iter()
            .filter_map(|j| {
                let c = from.cd.series.get(*j)?.color.shown();
                Some(((from.y)(*j, i)?, [c.0, c.1, c.2]))
            })
            .collect();
        let (head, rows, marks) = crate::hits::line_tip(from.cd, from.lines, i, MAX_ROWS, ctx);
        if rows.is_empty() {
            continue;
        }
        stops.push((
            i,
            Stop {
                x: (from.x)(i),
                head,
                rows,
                marks,
                // a value past the axis' range has its row and no dot
                dots: dots
                    .into_iter()
                    .filter(|(y, _)| *y >= area.1 - 1.0 && *y <= area.1 + area.3 + 1.0)
                    .collect(),
            },
        ));
    }
    stops.sort_by(|a, b| a.1.x.total_cmp(&b.1.x));
    let Ok(plot) = u32::try_from(cv.plots.len()) else {
        return at;
    };
    for (k, (i, _)) in stops.iter().enumerate() {
        if let Ok(k) = u32::try_from(k) {
            at.insert(*i, (plot, k));
        }
    }
    cv.plot(Plot {
        visual: ctx.ix.page_visual().1,
        area,
        guide: [0; 3],
        stops: stops.into_iter().map(|(_, s)| s).collect(),
    });
    at
}

/// A value of a line drawn by one of BIcraft's own visuals: its place, its line's colour, and which tooltip says it.
pub(crate) struct LinePoint {
    pub x: f32,
    pub y: f32,
    pub color: Rgb,
    pub of: usize,
}

/// Records the plot `area` of lines drawn as primitives: the category nearest in x is read at any height. `tip`
/// gives the lines of a point's tooltip; the first is the category with `headed`, and the next one is then the name
/// of its series with `named`. Returns the stop of each `of`, as [`Hit::stop`] names it.
pub(crate) fn record_points<'a>(
    cv: &mut Canvas,
    ctx: &Ctx<'_>,
    area: (f32, f32, f32, f32),
    mut points: Vec<LinePoint>,
    tip: &dyn Fn(usize) -> &'a [(String, String)],
    (headed, named): (bool, bool),
) -> Vec<(usize, (u32, u32))> {
    let mut at = Vec::new();
    let Ok(plot) = u32::try_from(cv.plots.len()) else {
        return at;
    };
    points.sort_by(|a, b| a.x.total_cmp(&b.x));
    let mut stops: Vec<Stop> = Vec::new();
    // the tooltips already in the last stop
    let mut said: Vec<usize> = Vec::new();
    for p in points {
        let lines = tip(p.of);
        if stops.last().is_none_or(|s| (s.x - p.x).abs() > 0.05) {
            stops.push(Stop {
                x: p.x,
                head: lines.first().filter(|_| headed).map(|l| l.1.clone()),
                ..Stop::default()
            });
            said.clear();
        }
        let k = stops.len().saturating_sub(1);
        let Some(stop) = stops.get_mut(k) else { continue };
        let painted = p.color.shown();
        if p.y >= area.1 - 1.0 && p.y <= area.1 + area.3 + 1.0 {
            stop.dots.push((p.y, [painted.0, painted.1, painted.2]));
        }
        if said.contains(&p.of) {
            continue;
        }
        said.push(p.of);
        if let Ok(k) = u32::try_from(k) {
            at.push((p.of, (plot, k)));
        }
        let mut lines = lines.get(usize::from(headed)..).unwrap_or_default();
        let mut name = None;
        if let ([first, rest @ ..], true) = (lines, named && lines.len() > 1) {
            (name, lines) = (Some(&first.1), rest);
        }
        for (n, l) in lines.iter().enumerate() {
            if stop.rows.len() >= MAX_ROWS {
                break;
            }
            let label = name.filter(|_| n == 0).unwrap_or(&l.0);
            stop.rows.push((label.clone(), l.1.clone()));
            stop.marks
                .push((n == 0).then_some([painted.0, painted.1, painted.2]));
        }
    }
    cv.plot(Plot {
        visual: ctx.ix.page_visual().1,
        area,
        guide: [0; 3],
        stops,
    });
    at
}

/// The stop of a whole line, which is no category's: its plot is read, not the line.
pub(crate) const LINE: u32 = u32::MAX;

/// Adds to `to` the plots of a canvas `size` large drawn on it at (`dx`, `dy`). Returns what a
/// hit's plot number there grows by; `None` when the page keeps no more of them.
pub(crate) fn absorb(
    to: &mut Vec<Plot>,
    from: &[Plot],
    (dx, dy): (f32, f32),
    size: (f32, f32),
) -> Option<u32> {
    let dots = |p: &[Plot]| -> usize { p.iter().flat_map(|p| &p.stops).map(|s| s.dots.len().max(1)).sum() };
    if from.is_empty() {
        return Some(0);
    }
    if dots(to).saturating_add(dots(from)) > MAX_DOTS {
        return None;
    }
    let base = u32::try_from(to.len()).ok()?;
    to.extend(from.iter().map(|p| p.moved(dx, dy, size)));
    Some(base)
}

/// What the pointer reads at a place of the page.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Hover<'a> {
    pub visual: &'a str,
    /// The region it reads: the one under the pointer, the nearest small mark, or at a stop the
    /// point nearest in height (its action names the point a report-page tooltip is asked for).
    pub hit: Option<&'a Hit>,
    /// The category it reads of a line chart's plot.
    pub stop: Option<(&'a Plot, &'a Stop)>,
}

impl<'a> Hover<'a> {
    /// The tooltip: its head, its rows and their marks.
    pub fn tip(&self) -> (Option<&'a str>, &'a [(String, String)], &'a [Option<[u8; 3]>]) {
        match (self.stop, self.hit) {
            (Some((_, s)), _) => (s.head.as_deref(), &s.rows, &s.marks),
            (None, Some(h)) => (h.tip_head.as_deref(), &h.tip, &h.tip_marks),
            (None, None) => (None, &[], &[]),
        }
    }
}

/// Least side of an [`Index`]'s cells, and most cells along a side.
const CELL: f32 = 32.0;
const MAX_CELLS: usize = 128;
/// A region over more cells than this is looked at everywhere instead.
const MAX_SPAN: usize = 64;

/// The page's regions by place: a grid of cells, each with the regions that reach it.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Index {
    side: f32,
    cols: usize,
    rows: usize,
    /// Cell `c` holds `items[starts[c]..starts[c + 1]]`, back to front.
    starts: Vec<u32>,
    items: Vec<u32>,
    /// The regions over many cells (backgrounds), back to front.
    wide: Vec<u32>,
    /// The points of each stop: (plot, stop, region), sorted.
    points: Vec<(u32, u32, u32)>,
}

/// Whether a region is a mark small enough to be read from [`REACH`] away.
fn small(h: &Hit) -> bool {
    if h.tip.is_empty() || h.stop.is_some() || h.cell.is_some() || h.item.is_some() || h.check.is_some() {
        return false;
    }
    let mark = match &h.action {
        HitAction::Send { action, .. } => {
            action.get("action").and_then(Value::as_str) == Some("select")
                && action.get("point").is_some_and(|p| !p.is_null())
        }
        // a mark with no field to select by; a rectangle may be a text cut short, not a mark
        HitAction::None => !matches!(h.shape, HitShape::Rect { .. }),
        HitAction::Menu(m) => m.get("kind").and_then(Value::as_str) == Some("event"),
        _ => false,
    };
    mark && h.shape.thickness() < SMALL
}

impl Index {
    /// The index of a `w` × `h` page's regions.
    pub fn new(hits: &[Hit], w: f32, h: f32) -> Index {
        let size = |v: f32| if v.is_finite() { v.clamp(1.0, 1e6) } else { 1.0 };
        let (w, h) = (size(w), size(h));
        let side = (w.max(h) / MAX_CELLS as f32).max(CELL);
        let count = |v: f32| ((v / side).ceil() as usize).clamp(1, MAX_CELLS);
        let (cols, rows) = (count(w), count(h));
        let mut out = Index {
            side,
            cols,
            rows,
            ..Index::default()
        };
        // the cells each region reaches: column and row ranges, both ends included
        let cell = |v: f32, n: usize| ((v / side).max(0.0) as usize).min(n.saturating_sub(1));
        let mut spans: Vec<(u32, usize, usize, usize, usize)> = Vec::with_capacity(hits.len());
        let mut counts = vec![0u32; cols.saturating_mul(rows).saturating_add(1)];
        for (k, hit) in hits.iter().enumerate().take(MAX_HITS) {
            let Ok(k) = u32::try_from(k) else { break };
            if let Some((p, s)) = hit.stop {
                out.points.push((p, s, k));
            }
            let (x, y, bw, bh) = hit.shape.bounds();
            let r = if small(hit) { REACH } else { 0.0 };
            if !(x.is_finite() && y.is_finite() && bw.is_finite() && bh.is_finite()) {
                out.wide.push(k);
                continue;
            }
            let (c0, c1) = (cell(x - r, cols), cell(x + bw + r, cols));
            let (r0, r1) = (cell(y - r, rows), cell(y + bh + r, rows));
            let n = c1.saturating_sub(c0).saturating_add(1);
            if n.saturating_mul(r1.saturating_sub(r0).saturating_add(1)) > MAX_SPAN {
                out.wide.push(k);
                continue;
            }
            for row in r0..=r1 {
                for col in c0..=c1 {
                    if let Some(c) = counts.get_mut(row * cols + col + 1) {
                        *c = c.saturating_add(1);
                    }
                }
            }
            spans.push((k, c0, c1, r0, r1));
        }
        out.points.sort_unstable();
        let mut sum = 0u32;
        for c in &mut counts {
            sum = sum.saturating_add(*c);
            *c = sum;
        }
        out.items = vec![0; sum as usize];
        let mut next = counts.clone();
        for (k, c0, c1, r0, r1) in spans {
            for row in r0..=r1 {
                for col in c0..=c1 {
                    if let Some(at) = next.get_mut(row * cols + col) {
                        if let Some(i) = out.items.get_mut(*at as usize) {
                            *i = k;
                        }
                        *at = at.saturating_add(1);
                    }
                }
            }
        }
        out.starts = counts;
        out
    }

    /// The regions that may reach a point, in the cell it is in.
    fn cell(&self, x: f32, y: f32) -> &[u32] {
        if self.side <= 0.0 || !(x.is_finite() && y.is_finite()) {
            return &[];
        }
        let at = |v: f32, n: usize| ((v / self.side).max(0.0) as usize).min(n.saturating_sub(1));
        let c = at(y, self.rows) * self.cols + at(x, self.cols);
        let end = |c: usize| self.starts.get(c).map(|s| *s as usize);
        match (end(c), end(c.saturating_add(1))) {
            (Some(a), Some(b)) => self.items.get(a..b).unwrap_or_default(),
            _ => &[],
        }
    }

    /// The topmost region under a point: `crate::hits::hit_at`'s answer.
    pub fn hit_at<'a>(&self, hits: &'a [Hit], x: f32, y: f32) -> Option<&'a Hit> {
        let top = |list: &[u32]| {
            list.iter()
                .rev()
                .copied()
                .find(|k| hits.get(*k as usize).is_some_and(|h| h.shape.contains(x, y)))
        };
        let k = top(self.cell(x, y)).max(top(&self.wide))?;
        hits.get(k as usize)
    }

    /// The point of stop `at` nearest in height to `y`.
    fn point_of<'a>(&self, hits: &'a [Hit], at: (u32, u32), y: f32) -> Option<&'a Hit> {
        let from = self.points.partition_point(|p| (p.0, p.1) < at);
        self.points
            .get(from..)?
            .iter()
            .take_while(|p| (p.0, p.1) == at)
            .filter_map(|p| hits.get(p.2 as usize))
            .min_by(|a, b| {
                let far = |h: &Hit| {
                    let (_, t, _, s) = h.shape.bounds();
                    (t + s / 2.0 - y).abs()
                };
                far(a).total_cmp(&far(b))
            })
    }

    /// What the pointer reads at a point of the page: the mark, label or button right under it;
    /// else, in a line chart's plot, the category nearest in x; else the nearest small mark
    /// within [`REACH`]. A visual over another hides it, as it does for a click.
    pub fn hover<'a>(&self, hits: &'a [Hit], plots: &'a [Plot], x: f32, y: f32) -> Option<Hover<'a>> {
        let top = self.hit_at(hits, x, y);
        // a visual's own area says nothing by itself
        let bare = |h: &Hit| {
            h.tip.is_empty()
                && match &h.action {
                    HitAction::None => h.item.is_none() && h.check.is_none() && h.cell.is_none(),
                    HitAction::Send { action, .. } => {
                        action.get("action").and_then(Value::as_str) == Some("select")
                            && action.get("point").is_some_and(Value::is_null)
                    }
                    _ => false,
                }
        };
        let plain = |hit: &'a Hit| Hover {
            visual: &hit.visual,
            hit: Some(hit),
            stop: None,
        };
        if let Some(h) = top.filter(|h| !bare(h) && h.stop.is_none()) {
            return Some(plain(h));
        }
        let mine = |v: &str| top.is_none_or(|t| t.visual == v);
        // the plot under the pointer, or the one of the point under it at the plot's very edge
        let place = plots
            .iter()
            .enumerate()
            .rfind(|(_, p)| mine(&p.visual) && p.contains(x, y))
            .and_then(|(k, p)| Some((u32::try_from(k).ok()?, u32::try_from(p.nearest(x)?).ok()?)))
            .or(top.and_then(|t| t.stop));
        if let Some((k, s)) = place
            && let Some(plot) = plots.get(k as usize)
            && let Some(stop) = plot.stops.get(s as usize)
        {
            return Some(Hover {
                visual: &plot.visual,
                hit: self
                    .point_of(hits, (k, s), y)
                    .or(top.filter(|t| t.stop.is_some())),
                stop: Some((plot, stop)),
            });
        }
        // back to front: of two as near, the one on top
        let mut best: Option<(f32, &'a Hit)> = None;
        for h in self.cell(x, y).iter().filter_map(|k| hits.get(*k as usize)) {
            let d = h.shape.distance(x, y);
            if d <= REACH && best.is_none_or(|(b, _)| d <= b) && mine(&h.visual) && small(h) {
                best = Some((d, h));
            }
        }
        best.map(|(_, h)| h).or(top).map(plain)
    }
}

#[cfg(test)]
#[path = "hover_tests.rs"]
mod tests;
