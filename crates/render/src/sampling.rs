//! The points of a chart over a continuous axis, reduced for drawing (#35). Power BI does not
//! scroll a continuous (date or number) axis: it draws the whole range with fewer points.
//! Microsoft Learn's "High-density line sampling in Power BI" gives the bound, 3,500 points a
//! visual, and the rule, the high and the low of each bin, binned series by series; it does not
//! say how many bins or how they are laid. BIcraft's own choices (docs/dev/render.md, "Continuous axes past their
//! points"): bins of equal numbers of categories in the axis' order, as many as
//! the bound allows for every line (a series of a value field) at once (then more, as long as
//! the categories kept stay within it), the categories that hold a line's low or high in a bin
//! kept with every row of theirs (so the lines and stacks stay whole), and the first and last
//! categories kept too, so the axis spans every category. The bound counts a category once per
//! legend series, not per value field: Power BI Desktop 2.161.851.0 drew 3,500 points of one
//! line, about 1,154 points of each of three legend series, and about 3,477 points of each of
//! three value fields (docs/dev/render.md, "Continuous axes past their points").
//! Role: cap row visual

use std::borrow::Borrow;
use std::cmp::Ordering;
use std::collections::HashMap;

use serde_json::Value;

/// Most points (categories × legend series) a chart over a continuous axis draws (Learn's bound).
pub const MAX_POINTS: usize = 3_500;

/// The points of a line or an area over a place of `x` from left to right, when there are more than [`MAX_POINTS`]: of
/// those in one device pixel (`scale` of them in one of the page's) the first, the last, the lowest and
/// the highest, in their order, so that the line covers what it covered. Fewer points stay as they are.
pub(crate) fn in_pixels(points: Vec<(f32, f32)>, scale: f32) -> Vec<(f32, f32)> {
    if points.len() <= MAX_POINTS {
        return points;
    }
    let column = |p: &(f32, f32)| (p.0 * scale).floor();
    let mut out: Vec<(f32, f32)> = Vec::new();
    for l in points.chunk_by(|a, b| column(a) == column(b)) {
        let (mut low, mut high) = (0, 0);
        let y = |i: usize| l.get(i).map_or(0.0, |p| p.1);
        for i in 0..l.len() {
            if y(i) < y(low) {
                low = i;
            }
            if y(i) > y(high) {
                high = i;
            }
        }
        let mut kept = [0, low, high, l.len().saturating_sub(1)];
        kept.sort_unstable();
        let mut last = None;
        for i in kept {
            if last != Some(i) {
                out.extend(l.get(i));
                last = Some(i);
            }
        }
    }
    out
}

/// A category's place on a continuous axis: a number, or a date (an ISO text) as an OLE serial.
fn axis_value(x: &Value) -> Option<f64> {
    let t = match x {
        Value::Number(n) => n.as_f64(),
        Value::String(s) => crate::fmt::iso_serial(s).or_else(|| s.trim().parse::<f64>().ok()),
        _ => None,
    };
    t.filter(|t| t.is_finite())
}

/// The rows of chart data `d` (its `columns`, its `rows` of category × series) to keep for
/// drawing over a continuous axis: `None` when every category fits ([`MAX_POINTS`] over the
/// legend's series) or `d` has no category column. A category kept keeps every row of its; a
/// category whose value is no number or date is kept. Each bin keeps up to two categories a
/// line (a series of a value field); the bins are as many as keep the categories kept within
/// the budget, at least as many as two categories a line and bin allow ([`most_bins`]).
pub fn continuous_keep(d: &Value) -> Option<Vec<bool>> {
    let cols = d.get("columns")?.as_array()?;
    let rows = d.get("rows")?.as_array()?;
    let (ci, li, vals) = point_columns(cols)?;
    let cats: Vec<&Value> = rows.iter().map(|r| r.get(ci).unwrap_or(&NULL)).collect();
    let series: Option<Vec<Option<&Value>>> = li.map(|li| rows.iter().map(|r| r.get(li)).collect());
    let kept = keep_points(&cats, series.as_deref(), vals.len(), |r, j| {
        let vi = vals.get(j)?;
        rows.get(r)?.get(*vi)?.as_f64()
    })?;
    Some(kept.rows)
}

/// The rows [`keep_points`] keeps, and what it found reading them.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Kept {
    /// Whether each row is kept.
    pub rows: Vec<bool>,
    /// The categories of every row (their values told apart as their JSON texts are).
    pub categories: usize,
    /// The categories of the rows kept.
    pub kept: usize,
    /// The first row of each series, in order of first appearance (a row without a series cell
    /// counts as one series).
    pub series_rows: Vec<usize>,
}

static NULL: Value = Value::Null;

/// The columns of chart data whose `columns` are `cols` that [`keep_points`] reads: its category
/// column, its series column (the legend) if any, and its value columns (the others but
/// tooltips), as indexes; `None` without a category column.
pub fn point_columns(cols: &[Value]) -> Option<(usize, Option<usize>, Vec<usize>)> {
    let role = |i: usize, r: &str| {
        cols.get(i)
            .and_then(|c| c.get("role"))
            .and_then(Value::as_str)
            .is_some_and(|x| x.eq_ignore_ascii_case(r))
    };
    let ci = (0..cols.len()).find(|i| role(*i, "Category"))?;
    let li = (0..cols.len()).find(|i| role(*i, "Series"));
    let vals: Vec<usize> = (0..cols.len())
        .filter(|i| *i != ci && Some(*i) != li && !role(*i, "Tooltips"))
        .collect();
    Some((ci, li, vals))
}

/// A category's or a series' value told apart as its JSON text tells it apart, without writing
/// that text: `Missing` for no cell (a row shorter than its columns).
#[derive(Clone, PartialEq, Eq, Hash)]
enum Ident<'a> {
    Missing,
    Null,
    Bool(bool),
    Unsigned(u64),
    Signed(i64),
    Float(u64),
    Text(&'a str),
    Other(String),
}

fn ident(x: Option<&Value>) -> Ident<'_> {
    match x {
        None => Ident::Missing,
        Some(Value::Null) => Ident::Null,
        Some(Value::Bool(b)) => Ident::Bool(*b),
        Some(Value::Number(n)) if n.is_f64() => n.as_f64().map_or(Ident::Null, |f| Ident::Float(f.to_bits())),
        Some(Value::Number(n)) => match (n.as_u64(), n.as_i64()) {
            (Some(u), _) => Ident::Unsigned(u),
            (None, Some(i)) => Ident::Signed(i),
            (None, None) => Ident::Other(n.to_string()),
        },
        Some(Value::String(t)) => Ident::Text(t),
        Some(other) => Ident::Other(other.to_string()),
    }
}

/// Values numbered in order of first appearance: by a short list while they are few (a chart's
/// series), by a map past it.
#[derive(Default)]
struct Numbers<'a> {
    list: Vec<Ident<'a>>,
    map: Option<HashMap<Ident<'a>, usize>>,
}

impl<'a> Numbers<'a> {
    /// Past this many values, a map.
    const SHORT: usize = 32;

    /// `x`'s number, and whether it is new.
    fn number(&mut self, x: Ident<'a>) -> (usize, bool) {
        let n = self.list.len();
        if let Some(map) = &mut self.map {
            let k = *map.entry(x.clone()).or_insert(n);
            if k == n {
                self.list.push(x);
            }
            return (k, k == n);
        }
        if let Some(k) = self.list.iter().position(|y| *y == x) {
            return (k, false);
        }
        if n >= Self::SHORT {
            let mut map: HashMap<Ident<'a>, usize> = self
                .list
                .iter()
                .cloned()
                .enumerate()
                .map(|(k, y)| (y, k))
                .collect();
            map.insert(x.clone(), n);
            self.map = Some(map);
        }
        self.list.push(x);
        (n, true)
    }

    fn len(&self) -> usize {
        self.list.len()
    }
}

/// [`continuous_keep`] over rows given apart: row `r`'s category `cats[r]` (a row without one
/// reads `null`), its series `series[r]` (`None`: every row in one series), and its `vals` values,
/// `y(r, j)` value `j` (a number, or none). The rule of [`continuous_keep`], which reads chart
/// data through it, so a caller that holds its rows in another form keeps the same rows.
pub fn keep_points<C: Borrow<Value>>(
    cats: &[C],
    series: Option<&[Option<&Value>]>,
    vals: usize,
    y: impl Fn(usize, usize) -> Option<f64>,
) -> Option<Kept> {
    // categories and series, numbered in order of first appearance. While the rows come in the
    // axis' order (a sorted result), a row's category is the one before or a new one placed past
    // every one before, told apart without a lookup; at the first row that is neither, every
    // category so far goes into a map that numbers the rest
    let mut cat_t: Vec<Option<f64>> = Vec::new();
    let mut cat_row: Vec<usize> = Vec::new();
    let mut cat_at: Option<HashMap<Ident<'_>, usize>> = None;
    let mut ser = Numbers::default();
    let mut series_rows: Vec<usize> = Vec::new();
    let mut of: Vec<(usize, usize)> = Vec::with_capacity(cats.len());
    for (r, x) in cats.iter().enumerate() {
        let x: &Value = x.borrow();
        let id = ident(Some(x));
        let n = cat_t.len();
        let c = match &mut cat_at {
            Some(at) => *at.entry(id).or_insert(n),
            None => {
                let last = cat_row.last().and_then(|r| cats.get(*r));
                if last.is_some_and(|l| ident(Some(l.borrow())) == id) {
                    n.saturating_sub(1)
                } else {
                    let t = axis_value(x);
                    let past = match (t, cat_t.last()) {
                        (Some(t), Some(Some(l))) => t > *l,
                        (Some(_), None) => true,
                        _ => false,
                    };
                    if past {
                        n
                    } else {
                        let mut at: HashMap<Ident<'_>, usize> = HashMap::with_capacity(n.saturating_mul(2));
                        for (k, row) in cat_row.iter().enumerate() {
                            at.insert(ident(cats.get(*row).map(Borrow::borrow)), k);
                        }
                        let c = *at.entry(id).or_insert(n);
                        cat_at = Some(at);
                        c
                    }
                }
            }
        };
        if c == n {
            cat_t.push(axis_value(x));
            cat_row.push(r);
        }
        let (s, new) = ser.number(ident(series.and_then(|s| s.get(r).copied().flatten())));
        if new {
            series_rows.push(r);
        }
        of.push((c, s));
    }
    let of = |r: usize| of.get(r).copied().unwrap_or((usize::MAX, 0));
    let (rows, kept) = keep_numbered(&cat_t, (cats.len(), ser.len()), of, vals, y)?;
    Some(Kept {
        rows,
        categories: cat_t.len(),
        kept,
        series_rows,
    })
}

/// A value's place on a continuous axis, for a caller of [`keep_numbered`].
pub fn place_of(x: &Value) -> Option<f64> {
    axis_value(x)
}

/// The rule of [`keep_points`] over `rows` rows whose categories and series are numbered already, in order of first
/// appearance: `places` is each category's place on the axis (none for no number or date), `of(r)` row `r`'s
/// category and series, one of `series`. The rows kept, and of how many categories.
pub fn keep_numbered(
    places: &[Option<f64>],
    (rows, series): (usize, usize),
    of: impl Fn(usize) -> (usize, usize),
    vals: usize,
    y: impl Fn(usize, usize) -> Option<f64>,
) -> Option<(Vec<bool>, usize)> {
    let cats = places.len();
    let nser = series.max(1);
    let lines = nser.saturating_mul(vals.max(1));
    if cats.saturating_mul(nser) <= MAX_POINTS {
        return None;
    }
    // the categories in the axis' order (those without a place last, ties in order of appearance); numbered in
    // that order already when the rows are sorted by it
    let t_of = |c: usize| places.get(c).copied().flatten();
    let rising = places.iter().all(Option::is_some) && places.is_sorted_by(|a, b| a < b);
    let mut order: Vec<usize> = Vec::new();
    let mut pos: Vec<usize> = Vec::new();
    if !rising {
        order.extend(0..cats);
        order.sort_unstable_by(|a, b| match (t_of(*a), t_of(*b)) {
            (Some(x), Some(y)) => x.total_cmp(&y).then(a.cmp(b)),
            (Some(_), None) => Ordering::Less,
            (None, Some(_)) => Ordering::Greater,
            (None, None) => a.cmp(b),
        });
        pos.resize(cats, 0);
        for (p, c) in order.iter().enumerate() {
            if let Some(x) = pos.get_mut(*c) {
                *x = p;
            }
        }
    }
    let ends = match rising {
        true => cats.checked_sub(1).map(|last| (0, last)),
        // (those without a place come last)
        false => {
            let mut placed = order.iter().copied().filter(|c| t_of(*c).is_some());
            placed.next().map(|a| (a, placed.next_back().unwrap_or(a)))
        }
    };
    let nv = vals.max(1);
    // every point (its category's place, its category, its line, its value) in the rows' order, read once: the
    // search below goes over them for each number of bins it tries
    let mut points: Vec<(usize, u32, u32, f64)> = Vec::with_capacity(rows.saturating_mul(vals));
    for r in 0..rows {
        let (c, s) = of(r);
        let place = if rising {
            c
        } else {
            pos.get(c).copied().unwrap_or(0)
        };
        for j in 0..vals {
            let line = s.saturating_mul(nv).saturating_add(j);
            if let (Some(y), Ok(c), Ok(line)) = (
                y(r, j).filter(|y| y.is_finite()),
                u32::try_from(c),
                u32::try_from(line),
            ) {
                points.push((place, c, line, y));
            }
        }
    }
    // the categories kept with `bins` bins, and how many: each line's low and high in each bin
    // (by (bin, series, value column): low, its category, high, its category), the ends, and
    // the categories without a place
    let kept_with = |bins: usize| -> (Vec<bool>, usize) {
        let mut keep_cat = vec![false; cats];
        let mut n = 0usize;
        let mut keep = |c: usize| {
            if let Some(k) = keep_cat.get_mut(c)
                && !*k
            {
                *k = true;
                n = n.saturating_add(1);
            }
        };
        if !rising {
            for c in (0..cats).filter(|c| t_of(*c).is_none()) {
                keep(c);
            }
        }
        if let Some((a, b)) = ends {
            keep(a);
            keep(b);
        }
        let slots = bins.saturating_mul(lines);
        let mut ext: Vec<Option<(f64, u32, f64, u32)>> = vec![None; slots];
        // the bin of the point before, and the places it holds: the next point is mostly in it too
        let mut bin = 0usize;
        let mut places = 0..0;
        for (p, c, line, y) in &points {
            if !places.contains(p) {
                bin = p.saturating_mul(bins) / cats;
                let from = |b: usize| b.saturating_mul(cats).div_ceil(bins.max(1));
                places = from(bin)..from(bin.saturating_add(1));
            }
            let at = bin.saturating_mul(lines).saturating_add(*line as usize);
            let Some(e) = ext.get_mut(at) else {
                continue;
            };
            match e {
                None => *e = Some((*y, *c, *y, *c)),
                Some(e) => {
                    if *y < e.0 {
                        (e.0, e.1) = (*y, *c);
                    }
                    if *y > e.2 {
                        (e.2, e.3) = (*y, *c);
                    }
                }
            }
        }
        for (_, lo, _, hi) in ext.iter().flatten() {
            keep(*lo as usize);
            keep(*hi as usize);
        }
        (keep_cat, n)
    };
    let (keep_cat, kept) = most_bins(nser, lines, kept_with);
    let on = (0..rows).map(|r| keep_cat.get(of(r).0).copied().unwrap_or(true));
    Some((on.collect(), kept))
}

/// The bins of a continuous axis over `series` legend series and `lines` lines (series × value
/// fields), past [`MAX_POINTS`] categories × series: at least as many as two categories a line
/// and bin and the ends allow within the budget (3,500 over the series), then the most whose
/// categories kept stay within it, by a binary search (Learn: "as many as possible"; Desktop
/// 2.161.851.0 drew about 3,477 categories of three value fields). `kept_with(bins)` gives the
/// categories kept with `bins` bins and how many; the result is that of the bins chosen.
pub fn most_bins<K>(
    series: usize,
    lines: usize,
    mut kept_with: impl FnMut(usize) -> (K, usize),
) -> (K, usize) {
    let budget = (MAX_POINTS / series.max(1)).max(2);
    let base = (budget.saturating_sub(2) / lines.saturating_mul(2)).max(1);
    let mut best = kept_with(base);
    if best.1 <= budget {
        // a bin keeps one category at least: past the budget's bins, too many
        let (mut lo, mut hi) = (base, budget.max(base));
        while lo < hi {
            let mid = lo.saturating_add((hi - lo).div_ceil(2));
            let k = kept_with(mid);
            if k.1 <= budget {
                lo = mid;
                best = k;
            } else {
                hi = mid.saturating_sub(1);
            }
        }
    }
    best
}

#[cfg(test)]
mod tests {
    use std::collections::HashMap;

    use serde_json::{Value, json};

    use super::{Kept, MAX_POINTS, axis_value, in_pixels, keep_points};

    #[test]
    fn a_line_of_many_points_a_pixel_keeps_what_shows_of_it() {
        let wave = |n: usize| -> Vec<(f32, f32)> {
            (0..n)
                .map(|i| (i as f32 / n as f32 * 300.0, ((i * 7_919) % 1_009) as f32))
                .collect()
        };
        let few = wave(MAX_POINTS);
        assert_eq!(in_pixels(few.clone(), 1.0), few);
        let all = wave(30_000);
        for scale in [1.0, 2.0] {
            let kept = in_pixels(all.clone(), scale);
            assert!(kept.len() <= 4 * 300 * scale as usize, "{}", kept.len());
            assert_eq!((kept.first(), kept.last()), (all.first(), all.last()));
            assert!(kept.windows(2).all(|w| w[0].0 < w[1].0), "in their order");
            // each pixel goes from as low to as high as with every point
            let reach = |l: &[(f32, f32)], c: f32| {
                l.iter()
                    .filter(|p| (p.0 * scale).floor() == c)
                    .fold((f32::MAX, f32::MIN), |r, p| (r.0.min(p.1), r.1.max(p.1)))
            };
            for c in 0..(300.0 * scale) as usize {
                assert_eq!(reach(&kept, c as f32), reach(&all, c as f32), "{c}");
            }
        }
    }

    /// The rule written plainly, as `continuous_keep` wrote it before G212 (with the budget per
    /// legend series of Desktop 2.161.851.0, G165): every value told apart by its JSON text,
    /// every category and every line's extremes through maps, the axis sorted stably.
    fn plain(
        cats: &[&Value],
        series: Option<&[Option<&Value>]>,
        vals: usize,
        ys: &[Vec<Option<f64>>],
    ) -> Option<Kept> {
        let mut cat_at: HashMap<String, usize> = HashMap::new();
        let mut cat_t: Vec<Option<f64>> = Vec::new();
        let mut ser_at: HashMap<String, usize> = HashMap::new();
        let mut series_rows = Vec::new();
        let mut of = Vec::new();
        for (r, x) in cats.iter().enumerate() {
            let n = cat_t.len();
            let c = *cat_at.entry(x.to_string()).or_insert(n);
            if c == n {
                cat_t.push(axis_value(x));
            }
            let sk = series.and_then(|s| s[r]).map_or(String::new(), Value::to_string);
            let n = ser_at.len();
            let s = *ser_at.entry(sk).or_insert(n);
            if s == n {
                series_rows.push(r);
            }
            of.push((c, s));
        }
        let n = cat_t.len();
        let series = ser_at.len().max(1);
        let lines = series * vals.max(1);
        if n * series <= MAX_POINTS {
            return None;
        }
        let mut order: Vec<usize> = (0..n).collect();
        order.sort_by(|a, b| match (cat_t[*a], cat_t[*b]) {
            (Some(x), Some(y)) => x.total_cmp(&y),
            (Some(_), None) => std::cmp::Ordering::Less,
            (None, Some(_)) => std::cmp::Ordering::Greater,
            (None, None) => a.cmp(b),
        });
        let mut pos = vec![0; n];
        for (p, c) in order.iter().enumerate() {
            pos[*c] = p;
        }
        let placed: Vec<usize> = order.iter().copied().filter(|c| cat_t[*c].is_some()).collect();
        let kept_with = |bins: usize| {
            let mut keep = vec![false; n];
            for c in 0..n {
                if cat_t[c].is_none() {
                    keep[c] = true;
                }
            }
            if let (Some(a), Some(b)) = (placed.first(), placed.last()) {
                keep[*a] = true;
                keep[*b] = true;
            }
            let mut ext: HashMap<(usize, usize, usize), (f64, usize, f64, usize)> = HashMap::new();
            for (r, (c, s)) in of.iter().enumerate() {
                for (j, y) in ys[r].iter().take(vals).enumerate() {
                    let Some(y) = y.filter(|y| y.is_finite()) else {
                        continue;
                    };
                    let e = ext.entry((pos[*c] * bins / n, *s, j)).or_insert((y, *c, y, *c));
                    if y < e.0 {
                        (e.0, e.1) = (y, *c);
                    }
                    if y > e.2 {
                        (e.2, e.3) = (y, *c);
                    }
                }
            }
            for (_, lo, _, hi) in ext.values() {
                keep[*lo] = true;
                keep[*hi] = true;
            }
            keep
        };
        // at least as many bins as two categories a line and bin allow within the budget, then
        // the most whose categories kept stay within it
        let budget = (MAX_POINTS / series).max(2);
        let count = |k: &[bool]| k.iter().filter(|x| **x).count();
        let base = ((budget - 2) / (lines * 2)).max(1);
        let mut keep = kept_with(base);
        if count(&keep) <= budget {
            let (mut lo, mut hi) = (base, budget.max(base));
            while lo < hi {
                let mid = lo + (hi - lo).div_ceil(2);
                let k = kept_with(mid);
                if count(&k) <= budget {
                    lo = mid;
                    keep = k;
                } else {
                    hi = mid - 1;
                }
            }
        }
        Some(Kept {
            rows: of.iter().map(|(c, _)| keep[*c]).collect(),
            categories: n,
            kept: keep.iter().filter(|k| **k).count(),
            series_rows,
        })
    }

    /// A shuffle of `0..n`, the same at every run.
    fn shuffled(n: usize, seed: u64) -> Vec<usize> {
        let mut x = seed;
        let mut v: Vec<usize> = (0..n).collect();
        for i in (1..n).rev() {
            x = x
                .wrapping_mul(6_364_136_223_846_793_005)
                .wrapping_add(1_442_695_040_888_963_407);
            v.swap(i, (x >> 33) as usize % (i + 1));
        }
        v
    }

    #[test]
    fn the_points_kept_are_those_of_the_plain_rule_whatever_the_rows_order() {
        // G212: categories numbered without a lookup while the rows come in the axis' order, a
        // short list of series, the extremes in a table: the same rows as the plain rule, for
        // rows in the axis' order, reversed, shuffled, with categories repeated far apart,
        // without a place, tied in place (5 and 5.0), and more than 32 series
        let mut cases: Vec<(Vec<Value>, Vec<Option<Value>>, Vec<Vec<Option<f64>>>)> = Vec::new();
        let y = |i: usize| {
            if i.is_multiple_of(7) {
                None
            } else if i == 4_000 {
                Some(1e6)
            } else {
                Some(((i * 37) % 101) as f64)
            }
        };
        // three series, a date axis, in order
        let (mut c, mut s, mut v) = (Vec::new(), Vec::new(), Vec::new());
        for i in 0..9_000usize {
            c.push(json!(format!(
                "{:04}-01-{:02}",
                1900 + i / 3 / 28,
                1 + (i / 3) % 28
            )));
            s.push(Some(json!(["A", "B", "C"][i % 3])));
            v.push(vec![y(i)]);
        }
        cases.push((c.clone(), s.clone(), v.clone()));
        // reversed, and shuffled
        cases.push((
            c.iter().rev().cloned().collect(),
            s.iter().rev().cloned().collect(),
            v.iter().rev().cloned().collect(),
        ));
        let order = shuffled(c.len(), 7);
        cases.push((
            order.iter().map(|i| c[*i].clone()).collect(),
            order.iter().map(|i| s[*i].clone()).collect(),
            order.iter().map(|i| v[*i].clone()).collect(),
        ));
        // a number axis in order, then a category seen far before, ties in place, no place
        let (mut c, mut s, mut v) = (Vec::new(), Vec::new(), Vec::new());
        for i in 0..5_000usize {
            c.push(json!(i));
            s.push(None);
            v.push(vec![y(i), y(i + 1)]);
        }
        for x in [
            json!(5_000),
            json!(5_000.0),
            json!(5_000),
            json!(17),
            json!(4_999.0),
            json!("x"),
            Value::Null,
            json!(17),
        ] {
            c.push(x);
            s.push(None);
            v.push(vec![Some(500.0), None]);
        }
        cases.push((c, s, v));
        // 40 series, some rows without a series cell
        let (mut c, mut s, mut v) = (Vec::new(), Vec::new(), Vec::new());
        for i in 0..8_000usize {
            c.push(json!(i / 40));
            s.push((!i.is_multiple_of(97)).then(|| json!(format!("s{}", i % 40))));
            v.push(vec![y(i)]);
        }
        cases.push((c, s, v));
        for (k, (c, s, v)) in cases.iter().enumerate() {
            let cats: Vec<&Value> = c.iter().collect();
            let ser: Vec<Option<&Value>> = s.iter().map(Option::as_ref).collect();
            let with = s.iter().any(Option::is_some).then_some(ser.as_slice());
            let vals = v.first().map_or(0, Vec::len);
            let got = keep_points(&cats, with, vals, |r, j| v[r][j]);
            let want = plain(&cats, with, vals, v);
            assert!(
                want.as_ref().is_some_and(|w| w.kept < w.categories),
                "case {k}: reduced"
            );
            assert_eq!(got, want, "case {k}");
        }
    }

    #[test]
    fn a_point_is_read_once_however_many_bins_are_tried() {
        // G1090: the search for the most bins read a million points again at each number it tried
        let cats: Vec<Value> = (0..20_000).map(|i| json!(i)).collect();
        let read = std::cell::Cell::new(0usize);
        let kept = keep_points(&cats, None, 2, |r, j| {
            read.set(read.get() + 1);
            Some(((r * 37 + j) % 101) as f64)
        });
        assert!(kept.is_some_and(|k| k.kept < k.categories), "reduced");
        assert_eq!(read.get(), 2 * cats.len());
    }
}
