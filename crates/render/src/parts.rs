//! Part-of-whole and indicator charts: pie, donut, gauge, KPI, funnel and treemap, laid out like
//! Power BI Desktop 2.158 (measured with `cargo xtask oracle-gen parts`; docs/dev/render.md, "The other visuals").

use serde_json::{Value, json};

use crate::canvas::{Anchor, Base, Canvas, Rgb, Text, annulus};
use crate::charts::{Bx, fit, font, lbl, place_legend, tx, tx_w};
use crate::data::{
    Ctx, Dataset, Fmt, PT, Rc, amount, chart_data, clampf, fin, get, is_num_col, plot_data, sk,
};
use crate::fmt::{ColFmt, fmt_kpi, fmt_label, fmt_val};
use crate::hits;
use crate::inks::{Kind, tell_apart};
use crate::nothing::{self, Why};

/// Desktop's pie, donut and funnel labels: 12 px, in `wf_standard-font` (DIN) in the classic
/// look (Desktop 2.158 DOM; DIN is not a system font, so Segoe UI stands in). Themed reports
/// label in the theme's font.
const LABEL_PX: f32 = 12.0;
/// Pie and donut labels under the Fluent 2 base theme: 9.5 pt (12.67 px; Power BI Desktop
/// 2.161.732.0, docs/dev/render.md "Pie and donut, and their labels").
const FLUENT2_LABEL_PT: f32 = 9.5;

fn label_face(ctx: &Ctx<'_>, px: f32) -> crate::fonts::Font {
    if ctx.classic {
        crate::fonts::Font::new(&format!("DIN, {}", ctx.font), px)
    } else {
        font(ctx, px)
    }
}

/// A label in [`label_face`], centred vertically on `y`.
#[allow(clippy::too_many_arguments)]
fn label_tx(cv: &mut Canvas, ctx: &Ctx<'_>, x: f32, y: f32, s: &str, px: f32, color: Rgb, anchor: Anchor) {
    cv.text(
        ctx.fonts,
        &Text::new(s, label_face(ctx, px), color)
            .anchor(anchor)
            .base(Base::Central),
        x,
        y,
    );
}

/// Desktop's plot area in body coordinates: the body itself (the container already places it
/// where Desktop's plot area is: classic charts 5 px padding, 4 px under the title).
fn viewport(_f: &Fmt, _ctx: &Ctx<'_>, b: Bx) -> (f32, f32, f32, f32) {
    (0.0, 0.0, b.w, b.h)
}

/// The `format.labels` font: size (pt), colour, bold.
fn label_font(f: &Fmt, default_px: f32, default_color: Rgb) -> (f32, Rgb, u16) {
    let l = get(&f.raw, "labels");
    let px = fin(get(l, "font_size")).map_or(default_px, |s| clampf(s as f32, 5.0, 40.0) * PT);
    let color = Rgb::from_value(get(l, "color")).unwrap_or(default_color);
    let bold = get(l, "bold").as_bool() == Some(true);
    (px, color, if bold { 700 } else { 400 })
}

// --- pie / donut -----------------------------------------------------------------------------

struct Slice {
    name: String,
    v: f64,
    col: ColFmt,
    color: Rgb,
    /// The category and series it comes from (hits, highlights).
    i: Option<usize>,
    j: Option<usize>,
}

/// A slice label: its parts (first line, rest) per Desktop's label style; `v` is the value
/// shown (the highlighted part under a highlight, `None` when blank) and `share` its share of
/// the whole pie.
fn slice_text(
    s: &Slice,
    v: Option<f64>,
    share: f64,
    most: f64,
    style: &str,
    f: &Fmt,
    ctx: &Ctx<'_>,
) -> (String, String) {
    let l = get(&f.raw, "labels");
    // Fluent 2: up to two decimals, trailing zeros dropped ("(15,1%)", Desktop 2.161.732.0)
    let (pmin, pmax) = match fin(get(l, "percent_precision")) {
        Some(p) => (p.clamp(0.0, 6.0) as usize, p.clamp(0.0, 6.0) as usize),
        None if crate::charts::fluent2_bars(ctx) => (0, 2),
        None => (2, 2),
    };
    let pct = || ctx.loc.percent(share, pmin, pmax);
    // auto display units: one for the whole pie, its largest slice's (Power BI Desktop
    // 2.161.851.0, 2026-12-18: `2K`, `0,2K`, `0,01K`)
    let val = || {
        v.map(|v| {
            crate::fmt::fmt_label_in(
                v,
                Some(&s.col),
                &ctx.loc,
                fin(get(l, "display_units")),
                fin(get(l, "precision")).map(|p| p.clamp(0.0, 10.0) as usize),
                most,
            )
        })
        .unwrap_or_default()
    };
    let name = s.name.clone();
    let (l1, l2) = match style.to_ascii_lowercase().as_str() {
        "data" => (val(), String::new()),
        "percent of total" => (pct(), String::new()),
        "both" => (name, val()),
        "category, percent of total" => (name, pct()),
        "data value, percent of total" => (val(), format!("({})", pct())),
        "category, data value, percent of total" => (name, format!("{} ({})", val(), pct())),
        _ => (name, String::new()),
    };
    // a blank value leaves the rest ("(0%)")
    match (l1.is_empty(), l2.trim_start()) {
        (true, rest) => (rest.to_string(), String::new()),
        _ => (l1, l2),
    }
}

/// The total in a donut's hole under a Fluent 2 base theme: Power BI Desktop 2.161.732.0 wrote
/// it in the labels' units ("910K"), 28 px Segoe UI Semibold in the theme's foreground, centred
/// in the hole (docs/dev/render.md "Pie and donut, and their labels"). Left out when the hole is too narrow
/// for it.
const DONUT_TOTAL_PX: f32 = 28.0;

fn donut_total(
    cv: &mut Canvas,
    ctx: &Ctx<'_>,
    f: &Fmt,
    hole: (f32, f32, f32),
    total: f64,
    col: Option<&ColFmt>,
) {
    let (cx, cy, ri) = hole;
    let t = lbl(total, col, f, ctx);
    let face = font(ctx, DONUT_TOTAL_PX).weight(600);
    if t.is_empty() || DONUT_TOTAL_PX > ri {
        return;
    }
    // too wide for the hole: cut, as Power BI Desktop 2.161.851.0 cuts it (G1180)
    let t = ctx.fonts.fit(&face, &t, ri * 1.8);
    tx_w(cv, ctx, cx, cy, &t, DONUT_TOTAL_PX, ctx.fg, Anchor::Middle, 600);
}

struct PieLabel {
    /// Slice edge point and wanted elbow.
    p1: (f32, f32),
    p2: (f32, f32),
    right: bool,
    lines: Vec<String>,
    y: f32,
    h: f32,
    v: f64,
    color: Option<Rgb>,
}

/// The width at the edge of the pie, in pixels, from which a slice is parted from another of its colour.
const MIN_PARTED: f32 = 4.0;

pub fn pie_chart(cv: &mut Canvas, ds: &Dataset, b: Bx, f: &Fmt, ctx: &Ctx<'_>, donut: bool) {
    let cd = crate::data::pie_data(ds, ctx, Some(f), crate::charts::MAX_SCROLLED_CATEGORIES);
    let by_series = cd.cats.len() <= 1 && cd.series.len() > 1;
    // the Details well: a slice for each of its members in each of the legend's, in the legend's colour (G1182)
    let detailed = !by_series && cd.ci.is_some() && cd.li.is_some();
    let mut sl: Vec<Slice> = if by_series {
        cd.series
            .iter()
            .enumerate()
            .map(|(j, s)| Slice {
                name: s.name.clone(),
                v: s.vals.first().copied().flatten().unwrap_or(f64::NAN),
                col: s.cf(0),
                color: s.color,
                i: None,
                j: Some(j),
            })
            .collect()
    } else if let Some(s0) = cd.series.first() {
        // Desktop colours slices in the categories' own order (its query order), whatever the
        // sort that lays them out
        let mut order: Vec<usize> = (0..cd.rest.unwrap_or(cd.cats.len())).collect();
        order.sort_by(|a, b| match (cd.raw.get(*a), cd.raw.get(*b)) {
            (Some(x), Some(y)) => crate::data::cmp_raw(ctx.order, x, y),
            _ => a.cmp(b),
        });
        let mut rank = vec![0usize; cd.cats.len()];
        for (k, i) in order.iter().enumerate() {
            if let Some(r) = rank.get_mut(*i) {
                *r = k;
            }
        }
        cd.cats
            .iter()
            .enumerate()
            .flat_map(|(i, c)| {
                let color = s0.pts.get(i).copied().flatten();
                let color = color.unwrap_or_else(|| ctx.color(rank.get(i).copied().unwrap_or(i)));
                let of = move |j: usize, s: &crate::data::Series| Slice {
                    name: if detailed && cd.rest != Some(i) {
                        format!("{c} {}", s.name)
                    } else {
                        c.clone()
                    },
                    v: s.vals.get(i).copied().flatten().unwrap_or(f64::NAN),
                    col: s.cf(i),
                    color,
                    i: Some(i),
                    j: detailed.then_some(j),
                };
                let shown = if detailed { cd.series.len() } else { 1 };
                cd.series
                    .iter()
                    .take(shown)
                    .enumerate()
                    .map(move |(j, s)| of(j, s))
            })
            .collect()
    } else {
        Vec::new()
    };
    // the legend keeps a negative member, whose slice is not drawn (Power BI Desktop 2.161.851.0, G1180)
    let mut its: Vec<(String, Rgb)> = sl
        .iter()
        .filter(|x| x.v.is_finite() && x.v != 0.0)
        .map(|x| (x.name.clone(), x.color))
        .collect();
    if detailed {
        let given = |i: &usize| {
            sl.iter()
                .any(|x| x.i == Some(*i) && x.v.is_finite() && x.v != 0.0)
        };
        let color = |i: usize| sl.iter().find(|x| x.i == Some(i)).map(|x| x.color);
        let named = |i: usize| Some((cd.cats.get(i)?.clone(), color(i)?));
        its = (0..cd.cats.len()).filter(given).filter_map(named).collect();
    }
    sl.retain(|x| x.v.is_finite() && x.v > 0.0);
    if sl.is_empty() {
        let why = if cd.series.is_empty() {
            Why::Fields
        } else {
            Why::Above
        };
        return nothing::draw(cv, ctx, b, "pie", why);
    }
    let lab = get(&f.raw, "labels");
    tell_apart(its.iter().map(|x| x.1), Kind::Fill);
    // Desktop 2.158: no legend unless the report turns it on; the labels name the slices
    if f.legend_show == Some(true)
        && crate::charts::side_legend(cv, ctx, f, &its, &cd.cat_name, b, true, |cv, b, f| {
            pie_chart(cv, ds, b, f, ctx, donut)
        })
    {
        return;
    }
    let (lt, lb) = if f.legend_show == Some(true) && crate::charts::legend_fits(ctx, f, b) {
        place_legend(cv, ctx, f, &its, &cd.cat_name, b)
    } else {
        (0.0, 0.0)
    };
    let total: f64 = sl.iter().map(|x| x.v).sum();
    let (vx, vy0, vw, vh0) = viewport(f, ctx, b);
    let vy = if lt > 0.0 { lt } else { vy0 };
    let vh = (vy0 + vh0 - lb - vy).max(1.0);
    let show_lab = f.labels != Some(false) && vw > 40.0 && vh > 30.0;
    // radius: 80 % of min(w, h) / 2, or with labels / (2 + a logistic of the aspect): BIcraft's
    // empirical formula, checked against the parts render oracle's pie captures (docs/dev/render.md, "Pie and donut,
    // and their labels")
    let small = vw.min(vh);
    let denom = if show_lab {
        let hw = vh / vw.max(1.0);
        2.0 + 1.0 / (1.0 + (-5.0 * (hw - 1.0)).exp())
    } else {
        2.0
    };
    let r = small / denom * 0.8;
    if r.is_nan() || r < 4.0 {
        return;
    }
    let (cx, cy) = (vx + vw / 2.0, vy + vh / 2.0);
    // `format.pie.inner_radius`: the donut hole in percent of the radius (Desktop: 60)
    let pie = get(&f.raw, "pie");
    let ratio = fin(get(pie, "inner_radius"))
        .map(|x| if x > 1.0 { x / 100.0 } else { x })
        .map(|x| clampf(x as f32, 0.0, 0.95));
    let ri = if donut { r * ratio.unwrap_or(0.6) } else { 0.0 };
    // `format.pie.start_angle`: degrees clockwise from 12 o'clock
    let start = fin(get(pie, "start_angle")).map_or(0.0, |a| (a.clamp(-3600.0, 3600.0) as f32).to_radians());
    let mut a = -std::f32::consts::FRAC_PI_2 + start;
    let mut mids = Vec::with_capacity(sl.len());
    let mut arcs = Vec::with_capacity(sl.len());
    for s in &sl {
        let da = (s.v / total) as f32 * std::f32::consts::TAU;
        if da > 0.0 {
            let pt = hits::cd_point(&cd, s.i, s.j);
            // highlighted: the slice's highlighted share as that share of its area, from the centre
            let h = s.i.and_then(|i| hits::hv(&cd, i, s.j.unwrap_or(0)));
            let alpha = if h.is_some() { hits::DIM } else { ctx.ix.alpha(&pt) };
            if let Some(p) = annulus(cx, cy, ri, r, a, a + da) {
                cv.fill_path(&p, s.color, alpha);
            }
            if let Some(h) = h {
                let ratio = match h {
                    Some(h) if s.v > 0.0 && h.is_finite() => (h / s.v).clamp(0.0, 1.0) as f32,
                    _ => 0.0,
                };
                if ratio > 0.0
                    && let Some(p) = annulus(
                        cx,
                        cy,
                        ri,
                        (ri * ri + ratio * (r * r - ri * ri)).sqrt(),
                        a,
                        a + da,
                    )
                {
                    cv.fill_path(&p, s.color, 1.0);
                }
            }
            if ctx.ix.on() {
                let q = std::f32::consts::FRAC_PI_2;
                let shape = hits::HitShape::Sector {
                    cx,
                    cy,
                    r0: ri,
                    r1: r,
                    a0: a + q,
                    a1: a + da + q,
                };
                let tip = hits::cd_tip(&cd, s.i.unwrap_or(0), s.j.unwrap_or(0), ctx);
                // (a slice of a value among several is of its measure)
                let measure = s.j.and_then(|j| cd.series.get(j)).and_then(|x| x.src);
                let action = match measure.filter(|_| pt.is_empty()) {
                    // (a slice of a value of the whole visual selects nothing: its menu is about it)
                    Some(m) if s.i.is_none() && ctx.ix.scope.borrow().panel.is_none() => {
                        ctx.ix.menu("value", json!({"measure": m}))
                    }
                    _ => ctx.ix.select_value(&pt, measure),
                };
                cv.hit(ctx.ix.hit(shape, action, tip));
            }
        }
        mids.push(a + da / 2.0);
        arcs.push((a, da));
        a += da;
    }
    // slices of one colour, parted where both are wide enough to keep it beside the line (G1192)
    let wide = |da: f32| da * r >= MIN_PARTED;
    for (w, arc) in sl.windows(2).zip(arcs.windows(2)) {
        if detailed
            && let ([was, now], [(_, before), (a0, after)]) = (w, arc)
            && was.i == now.i
            && wide(*before)
            && wide(*after)
        {
            let at = |r: f32| (cx + r * a0.cos(), cy + r * a0.sin());
            let ((x1, y1), (x2, y2)) = (at(ri), at(r));
            cv.line(x1, y1, x2, y2, ctx.bg, 1.0, None);
        }
    }
    if donut && crate::charts::fluent2_bars(ctx) {
        let first = cd.series.first();
        let cf = first.map(|s| s.col.total_cf());
        // the value of the whole visual, as the engine evaluated it (G1170), negative slices not drawn counted
        // too; of several values, the first one's (Power BI Desktop 2.161.851.0, G1180)
        let whole = match first.and_then(|s| s.src) {
            _ if by_series && cd.li.is_none() => first.and_then(|s| s.vals.first().copied().flatten()),
            Some(j) if ds.no_wider(j) => None,
            Some(j) => match ds.wider().and_then(|l| l.data.first()) {
                Some(r) => r.get(j).and_then(amount),
                None => Some(ds.rows.iter().filter_map(|r| fin(r.get(j)?)).sum()),
            },
            None => Some(total),
        };
        if let Some(whole) = whole {
            donut_total(cv, ctx, f, (cx, cy, ri), whole, cf.as_ref());
        }
    }
    if !show_lab {
        return;
    }
    let style = {
        let s = sk(lab, "label_style");
        if s.is_empty() && !ctx.classic {
            "Category, percent of total"
        } else {
            s
        }
    };
    let pos = sk(lab, "position");
    let inside = matches!(pos, "inside" | "insidecenter" | "preferinside");
    // Fluent 2: 9.5 pt labels (12.67 px, Desktop 2.161.732.0)
    let default_px = if crate::charts::fluent2_bars(ctx) {
        FLUENT2_LABEL_PT * PT
    } else {
        LABEL_PX
    };
    let fluent2 = crate::charts::fluent2_bars(ctx);
    // Fluent 2: Desktop's labels are #616161 (the third reading)
    let default_color = if fluent2 {
        ctx.fluent2_secondary()
    } else {
        ctx.muted
    };
    let (lpx, lcolor, lweight) = label_font(f, default_px, default_color);
    let line_h = lpx * 1.05;
    let plot = crate::pie_labels::Plot {
        cx,
        cy,
        r,
        left: vx,
        right: vx + vw,
        top: vy,
        bottom: vy + vh,
    };
    // the value a label shows: under a highlight its highlighted part (blank: none) and that
    // part's share of the whole pie (Power BI Desktop 2.161.851.0, 2026-12-18, docs/dev/render.md
    // "Highlights and selections")
    let shown = |s: &Slice| -> (Option<f64>, f64) {
        match s.i.and_then(|i| hits::hv(&cd, i, s.j.unwrap_or(0))) {
            Some(h) => {
                let h = h.filter(|h| h.is_finite() && *h != 0.0);
                (h, h.unwrap_or(0.0) / total)
            }
            None => (Some(s.v), s.v / total),
        }
    };
    let most = sl
        .iter()
        .map(|s| s.v.abs())
        .filter(|v| v.is_finite())
        .fold(0.0, f64::max);
    // a label's own colour: a rule's, or the one given to its category
    let own = |s: &Slice| {
        let of = cd.series.get(s.j.unwrap_or(0))?;
        of.lpts.get(s.i?).copied().flatten()
    };
    let slice_labels = || -> Vec<crate::pie_labels::SliceLabel> {
        sl.iter()
            .zip(&arcs)
            .map(|(s, (a0, da))| {
                let (l1, l2) = slice_text(s, shown(s).0, shown(s).1, most, style, f, ctx);
                crate::pie_labels::SliceLabel {
                    l1,
                    l2,
                    a0: *a0,
                    da: *da,
                    color: own(s),
                }
            })
            .collect()
    };
    if inside && fluent2 {
        // Fluent 2 (the third reading): white text on a light half-transparent box, at half or
        // three quarters of the radius by turns; under "prefer inside" the labels left out go
        // outside
        let (_, icolor, _) = label_font(f, default_px, ctx.bg);
        let lf = label_face(ctx, lpx).weight(lweight);
        let measure = |t: &str| ctx.fonts.measure(&lf, t);
        let labels = slice_labels();
        let (placed, out) = crate::pie_labels::place_inside(&plot, ri, &labels, &measure, lpx);
        crate::pie_labels::draw_inside(cv, ctx, &placed, &lf, icolor);
        if pos == "preferinside" && !out.is_empty() {
            let rest: Vec<crate::pie_labels::SliceLabel> = labels
                .into_iter()
                .enumerate()
                .filter(|(i, _)| out.contains(i))
                .map(|(_, l)| l)
                .collect();
            let oh = lpx * crate::pie_labels::LINE;
            let lbg = crate::axes::label_background(f);
            let outside = crate::pie_labels::place(&plot, &rest, &measure, oh);
            crate::pie_labels::draw(cv, ctx, &plot, &outside, &lf, lcolor, ctx.muted, oh, lbg);
        }
        return;
    }
    if inside {
        // inside labels: white on a half-transparent black box at the slice's centroid
        let rc = (ri + r) / 2.0;
        let ring = r - ri;
        // Desktop 2.158 draws them at the label weight (400 unless `labels.bold`)
        let bold = label_face(ctx, lpx).weight(lweight);
        for (s, m) in sl.iter().zip(&mids) {
            let (l1, l2) = slice_text(s, shown(s).0, shown(s).1, most, style, f, ctx);
            let one = if l2.is_empty() {
                l1.clone()
            } else {
                format!("{l1} {l2}")
            };
            let lines = if !l2.is_empty() && ctx.fonts.measure(&bold, &one) > ring {
                vec![l1, l2]
            } else {
                vec![one]
            };
            let w = lines
                .iter()
                .map(|t| ctx.fonts.measure(&bold, t))
                .fold(0.0f32, f32::max);
            let h = lines.len() as f32 * lpx * 1.1 + 2.0;
            let (x, y) = (cx + m.cos() * rc, cy + m.sin() * rc);
            cv.round_rect(
                x - w / 2.0 - 4.0,
                y - h / 2.0,
                w + 8.0,
                h,
                3.0,
                Some((Rgb(0, 0, 0), 0.5)),
                None,
            );
            for (k, t) in lines.iter().enumerate() {
                let ly = y - h / 2.0 + 1.0 + (k as f32 + 0.5) * lpx * 1.1;
                cv.text(
                    ctx.fonts,
                    &Text::new(t, bold.clone(), own(s).unwrap_or(Rgb(255, 255, 255)))
                        .anchor(Anchor::Middle)
                        .base(Base::Central),
                    x,
                    ly,
                );
            }
        }
        return;
    }
    let line_c = if ctx.classic {
        Rgb(0x66, 0x66, 0x66)
    } else {
        ctx.muted
    };
    let lbg = crate::axes::label_background(f);
    let lf = label_face(ctx, lpx).weight(lweight);
    if fluent2 {
        // Fluent 2: Desktop 2.161.732.0's placement (crate::pie_labels)
        let labels = slice_labels();
        let line_h = lpx * crate::pie_labels::LINE;
        let measure = |t: &str| ctx.fonts.measure(&lf, t);
        let placed = crate::pie_labels::place(&plot, &labels, &measure, line_h);
        crate::pie_labels::draw(cv, ctx, &plot, &placed, &lf, lcolor, line_c, line_h, lbg);
        return;
    }
    // outside labels with leader lines: a radial segment to 1.13 r, then 13 px across
    let mut labels: Vec<PieLabel> = Vec::new();
    for (s, m) in sl.iter().zip(&mids) {
        let (c, si) = (m.cos(), m.sin());
        let right = c >= 0.0;
        let p1 = (cx + c * r, cy + si * r);
        let p2 = (cx + c * r * 1.13, cy + si * r * 1.13);
        let tx0 = p2.0 + if right { 17.0 } else { -17.0 };
        // the text may run to the visual's edge (the body's padding)
        let room = if right { b.w + 5.0 - tx0 } else { tx0 + 5.0 }.max(0.0);
        let (l1, l2) = slice_text(s, shown(s).0, shown(s).1, most, style, f, ctx);
        let one = if l2.is_empty() {
            l1.clone()
        } else {
            format!("{l1} {l2}")
        };
        let lines = if ctx.fonts.measure(&lf, &one) <= room || l2.is_empty() {
            vec![ctx.fonts.fit(&lf, &one, room)]
        } else {
            vec![ctx.fonts.fit(&lf, &l1, room), ctx.fonts.fit(&lf, &l2, room)]
        };
        // a label cut down to its ellipsis says nothing
        if lines.iter().all(|t| t.is_empty() || t == "…") {
            continue;
        }
        let h = lines.len() as f32 * line_h;
        labels.push(PieLabel {
            p1,
            p2,
            right,
            lines,
            y: p2.1,
            h,
            v: s.v,
            color: own(s),
        });
    }
    // collision avoidance per side: drop the smallest slices' labels until they fit, then spread
    let (top, bottom) = (vy - 2.0, vy + vh + 2.0);
    for right in [false, true] {
        loop {
            let need: f32 = labels
                .iter()
                .filter(|l| l.right == right)
                .map(|l| l.h + 1.0)
                .sum();
            if need <= bottom - top {
                break;
            }
            let Some(k) = labels
                .iter()
                .enumerate()
                .filter(|(_, l)| l.right == right)
                .min_by(|a, b| a.1.v.partial_cmp(&b.1.v).unwrap_or(std::cmp::Ordering::Equal))
                .map(|(k, _)| k)
            else {
                break;
            };
            labels.remove(k);
        }
        let mut idx: Vec<usize> = (0..labels.len())
            .filter(|k| labels.get(*k).is_some_and(|l| l.right == right))
            .collect();
        idx.sort_by(|a, b| {
            let ya = labels.get(*a).map_or(0.0, |l| l.y);
            let yb = labels.get(*b).map_or(0.0, |l| l.y);
            ya.partial_cmp(&yb).unwrap_or(std::cmp::Ordering::Equal)
        });
        // downwards: no overlap
        let mut prev: Option<(f32, f32)> = None;
        for k in &idx {
            if let Some(l) = labels.get_mut(*k) {
                let lo = match prev {
                    Some((py, ph)) => py + (ph + l.h) / 2.0 + 1.0,
                    None => top + l.h / 2.0,
                };
                l.y = l.y.max(lo);
                prev = Some((l.y, l.h));
            }
        }
        // upwards: inside the plot
        let mut next: Option<(f32, f32)> = None;
        for k in idx.iter().rev() {
            if let Some(l) = labels.get_mut(*k) {
                let hi = match next {
                    Some((ny, nh)) => ny - (nh + l.h) / 2.0 - 1.0,
                    None => bottom - l.h / 2.0,
                };
                l.y = l.y.min(hi);
                next = Some((l.y, l.h));
            }
        }
    }
    for l in &labels {
        let dir = if l.right { 1.0 } else { -1.0 };
        let p2 = (l.p2.0, l.y);
        let p3 = (p2.0 + dir * 13.0, l.y);
        cv.polyline(&[l.p1, p2, p3], line_c, 1.0, 1.0, None);
        let x = p3.0 + dir * 4.0;
        let n = l.lines.len() as f32;
        for (k, t) in l.lines.iter().enumerate() {
            let y = l.y + (k as f32 - (n - 1.0) / 2.0) * line_h;
            if let Some(bg) = lbg {
                let anchor = if l.right { Anchor::Start } else { Anchor::End };
                crate::axes::label_box(cv, ctx, x, y, t, lpx, anchor, bg);
            }
            cv.text(
                ctx.fonts,
                &Text::new(t, lf.clone(), l.color.unwrap_or(lcolor))
                    .anchor(if l.right { Anchor::Start } else { Anchor::End })
                    .base(Base::Central),
                x,
                y,
            );
        }
    }
}

// --- gauge -----------------------------------------------------------------------------------

/// A gauge number: the format string for percentages, else auto display units (picked from the
/// value, or from `scale` for zero) with no decimals, unless `fmt` (a `callout`/`labels`-like
/// object) sets units or precision.
fn gauge_num(v: f64, scale: f64, col: Option<&ColFmt>, fmt: &Value, ctx: &Ctx<'_>) -> String {
    let units = fin(get(fmt, "display_units")).filter(|u| *u != 0.0);
    let prec = fin(get(fmt, "precision")).map(|p| p.clamp(0.0, 10.0) as usize);
    let pct = col.is_some_and(|c| crate::fmt::fmt_parts(&c.fmt).pct);
    // percentages keep their format string (Desktop ignores label units and precision here)
    if pct {
        return fmt_val(v, col, &ctx.loc, true);
    }
    let auto = |x: f64| {
        let a = x.abs();
        if a >= 1e12 {
            1e12
        } else if a >= 1e9 {
            1e9
        } else if a >= 1e6 {
            1e6
        } else if a >= 1e3 {
            1e3
        } else {
            1.0
        }
    };
    let u = units.unwrap_or_else(|| auto(if v == 0.0 { scale } else { v }));
    let u = if u < 0.0 {
        auto(if v == 0.0 { scale } else { v })
    } else {
        u
    };
    fmt_label(v, col, &ctx.loc, Some(u), Some(prec.unwrap_or(0)))
}

/// A gauge's minimum, maximum and target labels under a Fluent 2 base theme (page px).
const FLUENT2_GAUGE_PX: f32 = 16.8;

pub fn gauge_chart(cv: &mut Canvas, ds: &Dataset, b: Bx, f: &Fmt, ctx: &Ctx<'_>) {
    // the report's gauge axis (`format.gauge`: literal min, max, target) wins over the fields
    let g = get(&f.raw, "gauge");
    let (cols, rows) = (&ds.cols, &ds.rows);
    let empty = Vec::new();
    let r0 = rows.first().unwrap_or(&empty);
    let at = |rc: Rc| {
        cols.iter()
            .enumerate()
            .position(|(i, c)| c.rc == rc && is_num_col(c, rows, i))
    };
    let vi = at(Rc::Val).or_else(|| {
        cols.iter().enumerate().position(|(i, c)| {
            is_num_col(c, rows, i) && !matches!(c.rc, Rc::Min | Rc::Max | Rc::Goal | Rc::Tip)
        })
    });
    let Some(vi) = vi else {
        return nothing::draw(cv, ctx, b, "gauge", Why::Fields);
    };
    let cell = |i: Option<usize>| i.and_then(|i| r0.get(i)).and_then(fin);
    // a bound is a literal, or `{field, column}` (Desktop's fx binding) read from the data
    let bound = |k: &str| {
        let x = get(g, k);
        fin(x).or_else(|| fin(get(x, "column")).and_then(|c| cell(Some(c.clamp(0.0, 4096.0) as usize))))
    };
    let col = ds.cf(0, vi);
    // (an infinite value fills the arc)
    let given = r0.get(vi).and_then(crate::data::amount);
    let blank = given.is_none();
    let value = given.unwrap_or(0.0);
    let lo = bound("min").or(cell(at(Rc::Min))).unwrap_or(0.0);
    let mut hi = bound("max").or(cell(at(Rc::Max))).unwrap_or(f64::NAN);
    let pct = col.as_ref().is_some_and(|c| crate::fmt::fmt_parts(&c.fmt).pct);
    if (hi.is_nan() || hi <= lo) && pct && (0.0..=1.0).contains(&value) && lo < 1.0 {
        // a percentage gauge without a maximum runs to 100 % (Desktop 2.158)
        hi = 1.0;
    }
    if hi.is_nan() || hi <= lo {
        hi = if value > lo && value.is_finite() {
            lo + (value - lo) * 2.0
        } else {
            lo + 1.0
        };
    }
    let target = bound("target").or(cell(at(Rc::Goal)));
    let pi = std::f32::consts::PI;
    let ang = |x: f64| pi + pi * (((x - lo) / (hi - lo)).clamp(0.0, 1.0) as f32);
    let callout = get(g, "callout");
    let tl = get(g, "target_label");
    let show_target_label = tl.get("show").and_then(Value::as_bool) != Some(false);
    let (vx, vy, vw, vh) = viewport(f, ctx, b);
    // room the target label needs above the arc's top
    let lift = |r: f32| match target {
        Some(t) if show_target_label => ((r + 8.0) * ang(t).sin().abs() + 13.0 - r).max(0.0),
        _ => 0.0,
    };
    let half = vw / 2.0;
    // under a Fluent 2 base theme Desktop 2.161.732.0 writes the ends and the target in 16.8 px
    // and the callout in a light face in its secondary text colour (docs/dev/render.md "Gauge")
    let fluent2 = crate::charts::fluent2_bars(ctx);
    let spx = if fluent2 { FLUENT2_GAUGE_PX } else { 10.67 * 0.92 };
    let lab = get(&f.raw, "labels");
    let scale = lo.abs().max(hi.abs());
    let lpx = fin(get(lab, "font_size")).map_or(spx, |s| clampf(s as f32, 5.0, 40.0) * PT);
    // min / max labels under the ends: their row's centre 13.3 px under the arc
    let below = (13.3 + lpx * 0.6).max(21.0);
    let (lt, ht) = (
        gauge_num(lo, scale, col.as_ref(), lab, ctx),
        gauge_num(hi, scale, col.as_ref(), lab, ctx),
    );
    // the room a minimum or maximum label beside an end takes: 30 px, or the wider label's
    // width and its 4 px gap, so that "100.0%" stays inside the visual
    let side = if lab.get("show").and_then(Value::as_bool) != Some(false) {
        let w = |t: &str| ctx.fonts.measure(&font(ctx, lpx), t);
        (w(&lt).max(w(&ht)) + 5.0).max(30.0)
    } else {
        30.0
    };
    let (r, cy, beside) = if vh - lift(half) - below >= half {
        // width-bound: the arc and its labels centred
        let t = lift(half);
        let top = vy + (vh - (t + half + below)) / 2.0 + t;
        (half, top + half, false)
    } else {
        // height-bound: min and max beside the ends
        let mut r = vh - 6.0;
        for _ in 0..3 {
            r = (vh - lift(r) - 6.0).min(half - side);
        }
        let t = lift(r);
        (r, vy + t + 0.7 + r, true)
    };
    if r.is_nan() || r < 6.0 {
        return;
    }
    let th = r * 0.3;
    let inner = r - th;
    let cx = vx + vw / 2.0;
    if let Some(p) = annulus(cx, cy, inner, r, pi, pi * 2.0) {
        cv.fill_path(&p, ctx.track, 1.0);
    }
    if ang(value) > pi + 1e-3
        && let Some(p) = annulus(cx, cy, inner, r, pi, ang(value))
    {
        let fill = Rgb::from_value(get(g, "fill_color")).unwrap_or(ctx.color(0));
        cv.fill_path(&p, fill, 1.0);
    }
    let lcolor = Rgb::from_value(get(lab, "color")).unwrap_or(ctx.muted);
    // the target label's box: an end's label under it is left out
    let mut target_box = None;
    if let Some(t) = target {
        let a = ang(t);
        let (c, si) = (a.cos(), a.sin());
        let tcol = Rgb::from_value(get(g, "target_color")).unwrap_or(if ctx.classic {
            Rgb(0x37, 0x46, 0x49)
        } else {
            ctx.fg
        });
        cv.line(
            cx + inner * c,
            cy + inner * si,
            cx + r * c,
            cy + r * si,
            tcol,
            2.0,
            None,
        );
        if show_target_label {
            let text = gauge_num(t, scale, col.as_ref(), tl, ctx);
            let tpx = fin(get(tl, "font_size")).map_or(spx, |s| clampf(s as f32, 5.0, 40.0) * PT);
            let color = Rgb::from_value(get(tl, "color")).unwrap_or(lcolor);
            let (ox, oy) = (cx + r * c, cy + r * si);
            let (x, anchor) = if c > 0.1 {
                (ox + 5.0, Anchor::Start)
            } else {
                (ox + 2.0, Anchor::End)
            };
            let y = oy - if si.abs() > 0.5 { 8.0 } else { 5.0 };
            tx(cv, ctx, x, y, &text, tpx, color, anchor);
            let w = crate::charts::tw(ctx, &text, tpx);
            let x0 = if anchor == Anchor::Start { x } else { x - w };
            target_box = Some((x0, y - tpx / 2.0, x0 + w, y + tpx / 2.0));
        }
    }
    // the callout: light digits in the hole, sized by the hole
    if callout.get("show").and_then(Value::as_bool) != Some(false) {
        // no value is not zero: the word the cards write
        let text = if blank {
            ctx.blank()
        } else if callout.get("display_units").is_some() || callout.get("precision").is_some() {
            gauge_num(value, value, col.as_ref(), callout, ctx)
        } else {
            fmt_val(value, col.as_ref(), &ctx.loc, true)
        };
        let gw = if callout.get("bold").and_then(Value::as_bool) == Some(true) {
            700
        } else if ctx.classic || fluent2 {
            300
        } else {
            600
        };
        let per_px = ctx.fonts.measure(&font(ctx, 10.0).weight(gw), &text).max(1.0) / 10.0;
        let want = fin(get(callout, "font_size")).map(|s| clampf(s as f32, 5.0, 200.0) * PT);
        let vpx = clampf(
            want.unwrap_or((inner * 0.51).min(57.0)).min(inner * 1.8 / per_px),
            6.0,
            120.0,
        );
        let color =
            Rgb::from_value(get(callout, "color")).unwrap_or(if fluent2 { ctx.muted } else { ctx.fg });
        cv.text(
            ctx.fonts,
            &Text::new(&text, font(ctx, vpx).weight(gw), color)
                .anchor(Anchor::Middle)
                .base(Base::Alphabetic),
            cx,
            cy - 0.263 * inner + vpx * 0.35,
        );
    }
    if lab.get("show").and_then(Value::as_bool) != Some(false) {
        let ends = if beside {
            [
                (&lt, cx - r - 4.0, cy - 3.4, Anchor::End),
                (&ht, cx + r + 4.0, cy - 3.4, Anchor::Start),
            ]
        } else {
            [
                (&lt, cx - r, cy + 13.3, Anchor::Start),
                (&ht, cx + r, cy + 13.3, Anchor::End),
            ]
        };
        for (t, x, y, anchor) in ends {
            let w = crate::charts::tw(ctx, t, lpx);
            let x0 = if anchor == Anchor::Start { x } else { x - w };
            let hidden = target_box
                .is_some_and(|q| x0 < q.2 && x0 + w > q.0 && y - lpx * 0.4 < q.3 && y + lpx * 0.4 > q.1);
            if !hidden {
                tx(cv, ctx, x, y, t, lpx, lcolor, anchor);
            }
        }
    }
}

// --- KPI -------------------------------------------------------------------------------------

/// A classic KPI's value size without `indicator.fontSize` (page px).
const KPI_VALUE_PX: f32 = 59.7;
/// Narrower (page px, inside its margins) than any classic KPI seen in Power BI Desktop, which keeps that size
/// at 200 px and lets a long value overflow: there the value is made as small as it takes to be whole, as
/// `253.46K` cut on both sides reads `53.46` (G1087).
const KPI_SEEN_W: f32 = 180.0;

/// A KPI under a Fluent 2 base theme (Power BI Desktop 2.161.732.0, docs/dev/render.md "KPI"): the value 28 px Segoe
/// UI Semibold, the goal and distance 16.8 px regular, their
/// centre 23 px under the value's.
const KPI_FLUENT2_VALUE_PX: f32 = 28.0;
const KPI_FLUENT2_GOAL_PX: f32 = 16.8;
const KPI_FLUENT2_GOAL_DY: f32 = 23.0;

/// The indicator's words of a KPI whose value series is `se` ([`kpi_chart`]): its last value, in the display
/// units and precision of the visual (Desktop's rule).
fn kpi_words(se: &crate::data::Series, f: &Fmt, ctx: &Ctx<'_>) -> String {
    let at = se.vals.iter().rposition(Option::is_some);
    let ind = f.raw.get("kpi");
    let units = ind.and_then(|k| k.get("display_units")).and_then(Value::as_f64);
    let precision = ind
        .and_then(|k| k.get("precision"))
        .and_then(Value::as_f64)
        .filter(|p| p.is_finite() && *p >= 0.0)
        .map(|p| p.min(10.0) as usize);
    match at.and_then(|i| se.vals.get(i).copied().flatten()) {
        Some(v) => fmt_kpi(v, Some(&se.cf(at.unwrap_or(0))), &ctx.loc, units, precision),
        None => ctx.blank(),
    }
}

/// The figure a KPI shows; `None`: it lacks a field.
pub(crate) fn kpi_figure(ds: &Dataset, f: &Fmt, ctx: &Ctx<'_>) -> Option<String> {
    let cd = plot_data(ds, ctx, Some(f), crate::cuts::MAX_ROWS);
    ds.cols
        .iter()
        .any(|c| c.rc == Rc::Cat)
        .then(|| cd.series.first().map(|se| kpi_words(se, f, ctx)))
        .flatten()
}

pub fn kpi_chart(cv: &mut Canvas, ds: &Dataset, b: Bx, f: &Fmt, ctx: &Ctx<'_>) {
    // (every step it is given: its value is that of the last one)
    let cd = plot_data(ds, ctx, Some(f), crate::cuts::MAX_ROWS);
    let Some(se) = cd.series.first() else {
        return nothing::draw(cv, ctx, b, "kpi", Why::Fields);
    };
    // Desktop draws nothing without a trend axis: the visual says that it lacks a field
    if !ds.cols.iter().any(|c| c.rc == Rc::Cat) && cd.cats.len() <= 1 {
        return nothing::draw(cv, ctx, b, "kpi", Why::Fields);
    }
    let at = se.vals.iter().rposition(Option::is_some);
    let value = at.and_then(|i| se.vals.get(i).copied().flatten());
    let gi = ds.cols.iter().position(|c| c.rc == Rc::Goal);
    let goal_at = gi.and_then(|gi| ds.rows.iter().rposition(|r| r.get(gi).and_then(fin).is_some()));
    let goal = gi.and_then(|gi| ds.rows.get(goal_at?)?.get(gi).and_then(fin));
    // the status colours (`status.goodColor` / `badColor`, or their conditional formats)
    let kpi_color =
        |k: &str| Rgb::from_value(f.raw.get("kpi").and_then(|x| x.get(k)).unwrap_or(&Value::Null));
    let bad = kpi_color("bad_color").unwrap_or_else(|| ctx.bad(Rgb(0xe8, 0x11, 0x23)));
    let good = kpi_color("good_color").unwrap_or_else(|| ctx.good());
    // the direction: high is good, unless the visual says that low is
    let low = f.raw.pointer("/kpi/low_is_good").and_then(Value::as_bool) == Some(true);
    let status = match (goal, value) {
        (Some(g), Some(v)) => Some(if low { v <= g } else { v >= g }),
        _ => None,
    };
    // at the goal, the Neutral colour when one is set (`status.neutralColor`, or its fx); without
    // one, the Good colour as before (no Desktop default observed)
    let neutral =
        kpi_color("neutral_color").filter(|_| matches!((goal, value), (Some(g), Some(v)) if v == g));
    let (color, area_alpha) = match status {
        Some(true) => (neutral.unwrap_or(good), 0.2),
        Some(false) => (bad, 0.2),
        None => (ctx.fg, 0.15),
    };
    // the trend, off or at the transparency the report gives it (`trendline`)
    let set = |k: &str| f.raw.get("kpi").and_then(|x| x.get(k)).unwrap_or(&Value::Null);
    let trend = set("trend") != &Value::Bool(false);
    let area_alpha =
        fin(set("trend_transparency")).map_or(area_alpha, |t| 1.0 - t.clamp(0.0, 100.0) as f32 / 100.0);
    let px = 10.67;
    let n = se.vals.len();
    let pts: Vec<(usize, f64)> = se
        .vals
        .iter()
        .enumerate()
        .filter_map(|(i, x)| x.filter(|x| x.is_finite()).map(|x| (i, x)))
        .collect();
    let (_, vy, _, vh) = viewport(f, ctx, b);
    let lo = pts.iter().map(|p| p.1).fold(f64::INFINITY, f64::min);
    let hi = pts.iter().map(|p| p.1).fold(f64::NEG_INFINITY, f64::max);
    // a flat trend draws no area (Desktop 2.158 on `oracle-gen kpis`, constant measures)
    if trend && pts.len() > 1 && hi > lo {
        // Desktop's trend area fills the plot under the indicator, the maximum at the top
        let bottom = vy + vh;
        let y = |x: f64| {
            bottom
                - (if hi > lo {
                    ((x - lo) / (hi - lo)) as f32
                } else {
                    0.5
                }) * (bottom - vy)
        };
        let x = |i: usize| {
            if n > 1 {
                i as f32 / (n - 1) as f32 * b.w
            } else {
                0.0
            }
        };
        let line: Vec<(f32, f32)> = pts.iter().map(|p| (x(p.0), y(p.1))).collect();
        let mut area = crate::sampling::in_pixels(line, cv.scale);
        if let (Some(l), Some(fp)) = (pts.last(), pts.first()) {
            area.push((x(l.0), b.h));
            area.push((x(fp.0), b.h));
        }
        cv.polygon(&area, color, area_alpha);
    }
    let ind = f.raw.get("kpi");
    let text = kpi_words(se, f, ctx);
    let weight = if ctx.classic { 300 } else { 600 };
    let fluent2 = crate::charts::fluent2_bars(ctx);
    // classic: a fixed 45 pt (Desktop 2.158 draws 59.7 page px in 200 x 165 to 400 x 330 KPIs
    // and lets a long value overflow); themed: fitted to the plot
    let per_px = ctx.fonts.measure(&font(ctx, 10.0).weight(weight), &text).max(1.0) / 10.0;
    let size_pt = ind
        .and_then(|k| k.get("font_size"))
        .and_then(Value::as_f64)
        .filter(|x| x.is_finite());
    let vpx = match size_pt {
        Some(pt) => clampf(pt as f32 * crate::data::PT, 6.0, 200.0),
        None if ctx.classic && b.w < KPI_SEEN_W => {
            let aside = if status.is_some() { 0.194 } else { 0.0 };
            KPI_VALUE_PX.min(b.w / (per_px + aside)).max(6.0)
        }
        None if ctx.classic => KPI_VALUE_PX,
        None if fluent2 => KPI_FLUENT2_VALUE_PX.min(b.w * 0.8 / per_px).max(6.0),
        None => clampf((vh * 0.19).min(b.w * 0.8 / per_px), 6.0, 72.0),
    };
    // classic: the value's box centred at 0.519 of the visual's height (-1.7 px), raised 0.12 of
    // its size above a goal, and shifted left by half the status icon (Desktop 2.158: 200 x 165
    // and 400 x 330 KPIs)
    let mid = if ctx.classic && size_pt.is_none() {
        b.h * 0.519 - 1.7
    } else {
        vy + vh / 2.0
    };
    let vc = if goal.is_some() { mid - vpx * 0.12 } else { mid };
    let cx = if ctx.classic && status.is_some() {
        b.w / 2.0 - vpx * 0.097
    } else {
        b.w / 2.0
    };
    // the indicator's own colour (`indicator.fontColor`) over the status colour
    let tcol = kpi_color("color").unwrap_or(if status.is_some() { color } else { ctx.fg });
    cv.text(
        ctx.fonts,
        &Text::new(&text, font(ctx, vpx).weight(weight), tcol)
            .anchor(Anchor::Middle)
            .base(Base::Alphabetic),
        cx,
        vc + vpx * 0.35,
    );
    // the status icon after the value: a check mark, or "!"
    if let Some(ok) = status {
        let tw_ = ctx.fonts.measure(&font(ctx, vpx).weight(weight), &text);
        let (ix, iy, s) = (cx + tw_ / 2.0 + vpx * 0.06, vc - vpx * 0.2, vpx * 0.2);
        if ok {
            cv.polyline(
                &[(ix, iy), (ix + s * 0.35, iy + s * 0.35), (ix + s, iy - s * 0.3)],
                color,
                1.0,
                (vpx * 0.035).max(1.0),
                None,
            );
        } else {
            // "!" drawn as a shape (Desktop's is an icon, no text)
            let (bx, bw, gh) = (ix + s * 0.2, (vpx * 0.035).max(1.0), s * 0.9);
            cv.rect(bx - bw / 2.0, iy - gh / 2.0, bw, gh * 0.68, color, 1.0);
            cv.rect(bx - bw / 2.0, iy + gh * 0.32, bw, bw, color, 1.0);
        }
    }
    // the goal line: Fluent 2's 16.8 px regular text, its centre 23 px under the value's
    let (px, gweight, gdy) = if fluent2 {
        (KPI_FLUENT2_GOAL_PX, 400, KPI_FLUENT2_GOAL_DY)
    } else {
        (px, 600, vpx * 0.57)
    };
    let px = fin(set("goal_font_size")).map_or(px, |s| clampf(s as f32, 5.0, 60.0) * PT);
    let named = set("goal_text").as_str().map(str::trim).filter(|t| !t.is_empty());
    let (goal_on, distance_on) = (
        set("goal") != &Value::Bool(false),
        set("distance") != &Value::Bool(false),
    );
    if let Some(g) = goal.filter(|_| goal_on || distance_on)
        && vh > vpx + px * 2.4
    {
        // the goal in its own format string ("Goal: 74 360" for a `#,0` goal beside a `#,0.00`
        // indicator, Desktop 2.158)
        let gcf = gi
            .and_then(|gi| ds.cf(goal_at?, gi))
            .unwrap_or_else(|| se.col.cf());
        let head = match goal_on {
            true => format!(
                "{}: {}",
                named.map_or_else(
                    || ctx.t("goal", "Goal").to_string(),
                    |t| crate::data::clip(t, 200)
                ),
                fmt_val(g, Some(&gcf), &ctx.loc, gcf.fmt.is_empty())
            ),
            false => String::new(),
        };
        // `goals.distanceLabel`: the difference, its percent of the goal (the default), or both
        let (as_value, as_percent) = match set("distance_label").as_str().unwrap_or("") {
            "value" => (true, false),
            "value, percent" => (true, true),
            _ => (false, true),
        };
        let apart = value.filter(|v| v.is_finite() && distance_on).map(|v| v - g);
        let sign = |d: f64| if d >= 0.0 { "+" } else { "" };
        let difference = apart.filter(|_| as_value).map(|d| {
            let t = fmt_val(d, Some(&gcf), &ctx.loc, gcf.fmt.is_empty());
            // a format with a plus sign of its own keeps it
            let plus = if t.starts_with('+') { "" } else { sign(d) };
            format!("{plus}{t}")
        });
        let mut percent = None;
        if let Some(d) = apart.filter(|_| as_percent && g != 0.0) {
            let d = d / g.abs();
            // the distance: the culture's digits; the percent pattern of the UI language: French
            // UI "(+5,26 %)", English UI "(+5,26%)" on the same fr-FR report (Desktop 2.158)
            let p = &ctx.loc.culture.display.percent;
            let (pre, suf) = if ctx.ui_lang.eq_ignore_ascii_case("en") {
                ("", "%")
            } else {
                (p.prefix, p.suffix)
            };
            percent = Some(format!(
                "{}{pre}{}{suf}",
                sign(d),
                ctx.loc.number(d * 100.0, 2, 2, true)
            ));
        }
        let shown: Vec<String> = difference.into_iter().chain(percent).collect();
        let dist = match shown.is_empty() {
            true => String::new(),
            false => format!("({})", shown.join("; ")),
        };
        // two runs, "Goal: …" and "(±x %)", centred together (Desktop's two text nodes)
        let gf = font(ctx, px).weight(gweight);
        let whole = [head.as_str(), dist.as_str()].join(" ").trim().to_string();
        // Fluent 2: 23 px under the centre of the value's line box (its baseline, drawn at
        // `vc + 0.35 vpx`, less half its ascent over its descent), as Desktop 2.161.732.0 drew
        // it on three sizes
        let y = if fluent2 {
            let (asc, desc) = ctx.fonts.metrics(&font(ctx, vpx).weight(weight));
            vc + vpx * 0.35 - (asc - desc) / 2.0 + gdy
        } else {
            vc + gdy
        };
        let full_w = ctx.fonts.measure(&gf, &whole);
        // the goal's and distance's colours (`goals.goalFontColor` / `distanceFontColor`)
        let gcolor = kpi_color("goal_color").unwrap_or(ctx.fg);
        let dcolor = kpi_color("distance_color").unwrap_or(ctx.fg);
        if dist.is_empty() || head.is_empty() || full_w > b.w - 4.0 {
            let t = ctx.fonts.fit(&gf, &whole, b.w - 4.0);
            let ink = if head.is_empty() { dcolor } else { gcolor };
            tx_w(cv, ctx, b.w / 2.0, y, &t, px, ink, Anchor::Middle, gweight);
        } else {
            let x0 = b.w / 2.0 - full_w / 2.0;
            let dx = ctx.fonts.measure(&gf, &format!("{head} "));
            tx_w(cv, ctx, x0, y, &head, px, gcolor, Anchor::Start, gweight);
            tx_w(cv, ctx, x0 + dx, y, &dist, px, dcolor, Anchor::Start, gweight);
        }
    }
}

// --- negative values ---------------------------------------------------------------------------

/// How many negative values pie, donut, funnel or treemap `ds` holds: a share of a whole has no
/// negative part, so none of them is drawn.
pub(crate) fn negatives(ds: &Dataset, f: &Fmt, ctx: &Ctx<'_>) -> usize {
    let cd = chart_data(ds, ctx, Some(f), crate::charts::MAX_SCROLLED_CATEGORIES);
    let below = |s: &crate::data::Series| s.vals.iter().filter(|x| x.is_some_and(|x| x < 0.0)).count();
    if cd.cats.len() <= 1 {
        // a pie of measures, a slice each
        return cd.series.iter().map(below).sum();
    }
    cd.series.first().map_or(0, below)
}

/// Says under a chart that `n` negative values are not drawn, when there is room for the words and
/// a chart over them, and returns the box left to the chart.
pub(crate) fn negatives_line(cv: &mut Canvas, ctx: &Ctx<'_>, b: Bx, n: usize) -> Bx {
    if n == 0 {
        return b;
    }
    let t = format!(
        "{}: {n}",
        ctx.t("negatives_not_drawn", "Negative values not drawn")
    );
    line_under(cv, ctx, b, t, format!("< 0: {n}"))
}

/// Says under a visual that it shows the first rows only, how many and of how many, and returns the
/// box left to it.
pub(crate) fn unread_line(cv: &mut Canvas, ctx: &Ctx<'_>, b: Bx, u: &crate::further::Unread) -> Bx {
    let n = |n: usize| ctx.loc.number(n as f64, 0, 0, true);
    let count = match u.all {
        Some(all) => format!("{} / {}", n(u.read), n(all)),
        None => n(u.read),
    };
    let t = format!("{}: {count}", ctx.t("first_rows_only", "First rows only"));
    line_under(cv, ctx, b, t, count)
}

/// Says under a chart that `n` of its series are not drawn ([`crate::data::series_left`]), and
/// returns the box left to it.
pub(crate) fn series_line(cv: &mut Canvas, ctx: &Ctx<'_>, b: Bx, n: usize) -> Bx {
    left_line(cv, ctx, b, ctx.t("series_not_drawn", "Series not drawn"), n)
}

/// Says under a matrix that `n` of its columns are not drawn, and returns the box left to it.
pub(crate) fn columns_line(cv: &mut Canvas, ctx: &Ctx<'_>, b: Bx, n: usize) -> Bx {
    left_line(cv, ctx, b, ctx.t("columns_not_drawn", "Columns not drawn"), n)
}

fn left_line(cv: &mut Canvas, ctx: &Ctx<'_>, b: Bx, what: String, n: usize) -> Bx {
    if n == 0 {
        return b;
    }
    let n = ctx.loc.number(n as f64, 0, 0, true);
    line_under(cv, ctx, b, format!("{what}: {n}"), format!("+{n}"))
}

/// Writes `t` under a visual, `short` when it is too narrow for it (cut words would lose the
/// number), and returns the box left to the visual; nothing when there is no room for both.
fn line_under(cv: &mut Canvas, ctx: &Ctx<'_>, b: Bx, t: String, short: String) -> Bx {
    let px = ctx.chart_px;
    let line = crate::axes::line_h(px) + 2.0;
    if b.h < line + 2.0 * crate::axes::CRAMPED {
        return b;
    }
    let t = if crate::charts::tw(ctx, &t, px) > b.w {
        short
    } else {
        t
    };
    tx(
        cv,
        ctx,
        0.0,
        b.h - line / 2.0 + 1.0,
        &t,
        px,
        ctx.muted,
        Anchor::Start,
    );
    Bx {
        w: b.w,
        h: b.h - line,
    }
}

// --- funnel ----------------------------------------------------------------------------------

/// The part of a funnel stage's height its bar takes.
const FUNNEL_BAR: f32 = 0.89;

/// A funnel's scroll bar along its stages (`right` edge, `top`, a stage's height `band`), showing
/// `shown` of its `n` stages from stage `from` on.
fn funnel_scroll(
    cv: &mut Canvas,
    ctx: &Ctx<'_>,
    b: Bx,
    (right, top, band): (f32, f32, f32),
    (from, shown, n): (usize, usize, usize),
) {
    let w = crate::axes::SCROLL;
    let track = band * shown as f32;
    let len = (track * shown as f32 / n.max(1) as f32).clamp(20.0_f32.min(track), track);
    let at = hits::ScrollView::thumb_at(track, len, from, n, shown);
    cv.rect(right - w, top, w, track, ctx.scroll_track, 1.0);
    cv.rect(right - w, top + at, w, len, ctx.scroll_thumb, 1.0);
    let v = hits::ScrollView {
        unit: "categories",
        across: false,
        second: false,
        first: from,
        shown,
        count: n,
        all: n,
        step: band,
        per: 1,
        bar: (right - w, top, w, track),
        thumb: (at, len),
        track: (0.0, track),
    };
    hits::scroll_view(cv, ctx, (0.0, 0.0, b.w, b.h), v);
}

/// Funnel, Desktop style: category labels on the left, centred bars with value labels, and
/// the conversion rates (first stage = 100 %, last / first) in brackets above and below, each
/// taking one stage's height (at least 22.7 px). Stages past those that leave each its name and its
/// value scroll from the reader's first one, over a scroll bar at the right; the rates stay the
/// first and the last stage's. A negative value has its name and its value, no bar.
pub fn funnel_chart(cv: &mut Canvas, ds: &Dataset, b: Bx, f: &Fmt, ctx: &Ctx<'_>) {
    let cd = chart_data(ds, ctx, Some(f), crate::charts::MAX_SCROLLED_CATEGORIES);
    let n = cd.cats.len();
    let Some(se) = cd.series.first().filter(|_| n > 0) else {
        return nothing::draw(cv, ctx, b, "funnel", Why::Fields);
    };
    crate::charts::tell_series_apart(ds, &cd.series);
    let px = 12.0;
    let (vx, vy, vw, vh) = viewport(f, ctx, b);
    // the figures, then the stages' names: their sizes and colours as the report sets them
    let (cpx, ink, weight) = label_font(f, LABEL_PX, ctx.muted);
    let own_ink = Rgb::from_value(get(get(&f.raw, "labels"), "color"));
    let (npx, name_ink) = (f.x.px.unwrap_or(LABEL_PX), f.x.color.unwrap_or(ctx.muted));
    let lbg = crate::axes::label_background(f);
    let cat_w = (vw * 0.3).min(
        cd.cats
            .iter()
            .map(|c| ctx.fonts.measure(&label_face(ctx, npx), c))
            .fold(0.0f32, f32::max)
            + 18.0,
    );
    let x0 = vx + cat_w;
    let mut w_all = (vw - cat_w - 4.0).max(1.0);
    // the conversion rate bar (`percentBarLabel.show`, on by default)
    let bar_on = get(get(&f.raw, "funnel"), "percent_bar").as_bool() != Some(false);
    let rates = bar_on && vh > px * 6.0 && n > 1;
    let slot = vh / (n as f32 + 2.0);
    // the label style (`labels.funnelLabelStyle`): the value, a percent of the first or the
    // previous stage, or both as "value (percent)"
    let style = sk(get(&f.raw, "labels"), "label_style").to_ascii_lowercase();
    let pp = fin(get(get(&f.raw, "labels"), "percent_precision")).map_or(1, |p| p.clamp(0.0, 6.0) as usize);
    let share = |i: usize| {
        // (the others are no stage)
        if cd.rest == Some(i) {
            return None;
        }
        let at = |k: usize| se.vals.get(k).copied().flatten().unwrap_or(0.0);
        let base = if style.contains("previous") {
            if i == 0 { at(0) } else { at(i - 1) }
        } else {
            at(0)
        };
        (base != 0.0).then(|| ctx.loc.percent(at(i) / base, pp, pp))
    };
    let reg = if rates { slot.max(22.7) } else { 0.0 };
    // the digits' height is what must fit in a stage's bar, not the whole line box
    let digits = cpx * 0.85;
    let mut band = (vh - 2.0 * reg) / n as f32;
    let (mut from, mut shown) = (0, n);
    if band * FUNNEL_BAR < digits && vw > crate::axes::SCROLL * 4.0 {
        shown = (((vh - 2.0 * reg) * FUNNEL_BAR / digits).floor() as usize).clamp(1, n);
        band = (vh - 2.0 * reg) / shown as f32;
        from = hits::ScrollView::first_of(ctx.scrolled_to(), n, shown);
        w_all = (w_all - crate::axes::SCROLL).max(1.0);
        funnel_scroll(cv, ctx, b, (vx + vw, vy + reg, band), (from, shown, n));
    }
    let gh = band * FUNNEL_BAR;
    let max = se
        .vals
        .iter()
        .map(|x| x.unwrap_or(0.0).abs())
        .fold(1e-9, f64::max);
    let width =
        |i: usize| ((se.vals.get(i).copied().flatten().unwrap_or(0.0).abs() / max) as f32 * w_all).max(1.0);
    // value labels at the label weight (Desktop 2.158: 400 unless `labels.bold`)
    let bold = label_face(ctx, cpx).weight(weight);
    for (i, c) in cd.cats.iter().enumerate().skip(from).take(shown) {
        let x = se.vals.get(i).copied().flatten().unwrap_or(0.0);
        let w = if x < 0.0 { 0.0 } else { width(i) };
        let y = vy + reg + (i - from) as f32 * band + (band - gh) / 2.0;
        let part = hits::hv(&cd, i, 0).map(|h| {
            h.filter(|h| *h != 0.0).map(|h| {
                let hw = ((h.abs() / max) as f32 * w_all).max(1.0);
                (x0 + (w_all - hw) / 2.0, y, hw, gh)
            })
        });
        if x >= 0.0 {
            hits::bar_mark(
                cv,
                ctx,
                &cd,
                i,
                None,
                (x0 + (w_all - w) / 2.0, y, w, gh),
                se.ptc(i),
                part,
            );
        }
        if band > npx * 0.8 {
            let t = ctx.fonts.fit(&label_face(ctx, npx), c, (cat_w - 4.0).max(0.0));
            label_tx(cv, ctx, vx, y + gh / 2.0, &t, npx, name_ink, Anchor::Start);
        }
        if f.labels == Some(false) {
            continue;
        }
        // auto display units are the visual's (from the largest stage: "0K" next to "78K")
        let t = if fin(get(get(&f.raw, "labels"), "display_units")).is_some_and(|u| u != 0.0) {
            lbl(x, Some(&se.cf(i)), f, ctx)
        } else {
            let u = [1e12, 1e9, 1e6, 1e3]
                .into_iter()
                .find(|u| max >= *u)
                .unwrap_or(1.0);
            let prec = fin(get(get(&f.raw, "labels"), "precision")).map(|p| p.clamp(0.0, 10.0) as usize);
            fmt_label(x, Some(&se.cf(i)), &ctx.loc, Some(u), prec)
        };
        let t = match (style.as_str(), share(i)) {
            ("percent of first" | "percent of previous", Some(p)) => p,
            (s, Some(p)) if s.starts_with("data, percent") => format!("{t} ({p})"),
            _ => t,
        };
        let tw_ = ctx.fonts.measure(&bold, &t);
        let of_rule = se.lpts.get(i).copied().flatten();
        if gh >= digits && tw_ + 6.0 < w {
            if let Some(bg) = lbg {
                crate::axes::label_box(
                    cv,
                    ctx,
                    x0 + w_all / 2.0,
                    y + gh / 2.0,
                    &t,
                    cpx,
                    Anchor::Middle,
                    bg,
                );
            }
            cv.text(
                ctx.fonts,
                &Text::new(
                    &t,
                    bold.clone(),
                    of_rule.or(own_ink).unwrap_or(lbg.map_or(ctx.bg, |b| b.0.on())),
                )
                .anchor(Anchor::Middle)
                .base(Base::Central),
                x0 + w_all / 2.0,
                y + gh / 2.0,
            );
        } else if gh >= digits && x0 + (w_all + w) / 2.0 + 8.0 + tw_ < x0 + w_all + 4.0 {
            // a bar too thin for its label: the label after it
            if let Some(bg) = lbg {
                crate::axes::label_box(
                    cv,
                    ctx,
                    x0 + (w_all + w) / 2.0 + 8.0,
                    y + gh / 2.0,
                    &t,
                    cpx,
                    Anchor::Start,
                    bg,
                );
            }
            // a colour chosen for the bars is kept off the page where it does not read on it
            let ink = if let Some(c) = of_rule {
                c
            } else if lbg.is_some() || ink.contrast(ctx.bg) >= 3.0 {
                ink
            } else {
                ctx.muted
            };
            label_tx(
                cv,
                ctx,
                x0 + (w_all + w) / 2.0 + 8.0,
                y + gh / 2.0,
                &t,
                cpx,
                ink,
                Anchor::Start,
            );
        }
    }
    if rates {
        let first = se.vals.first().copied().flatten().unwrap_or(0.0);
        // (the last stage is among the others: its rate is not told)
        let whole = cd.rest.is_none();
        let last = se.vals.get(n - 1).copied().flatten().unwrap_or(0.0);
        let cx = x0 + w_all / 2.0;
        let tick = (reg * 0.2).min(13.3);
        let bracket = |cv: &mut Canvas, w: f32, y: f32| {
            let (a, z) = (cx - w / 2.0, cx + w / 2.0);
            cv.line(a, y, z, y, ctx.faint, 1.0, None);
            cv.line(a, y - tick, a, y + tick, ctx.faint, 1.0, None);
            cv.line(z, y - tick, z, y + tick, ctx.faint, 1.0, None);
        };
        // no bar, no bracket's width, for a negative end
        let end_w = |i: usize, x: f64| if x < 0.0 { 1.0 } else { width(i) };
        bracket(cv, end_w(0, first), vy + reg * 0.62);
        label_tx(
            cv,
            ctx,
            cx,
            vy + reg * 0.28,
            &ctx.loc.percent(1.0, 0, 1),
            cpx,
            ctx.muted,
            Anchor::Middle,
        );
        let bottom = vy + vh;
        if whole {
            bracket(cv, end_w(n - 1, last), bottom - reg * 0.62);
        }
        if whole && first != 0.0 {
            label_tx(
                cv,
                ctx,
                cx,
                bottom - reg * 0.28,
                &ctx.loc.percent(last / first, 0, 1),
                cpx,
                ctx.muted,
                Anchor::Middle,
            );
        }
    }
}

// --- treemap ---------------------------------------------------------------------------------

/// Treemap: d3 v3's squarified layout (golden-ratio aspect target, rows along the shorter side,
/// largest first), which matches the parts render oracle's treemap captures; colours follow the
/// data's order.
/// A treemap's tile labels under a Fluent 2 base theme: 14 px regular (Power BI Desktop
/// 2.161.732.0, docs/dev/render.md "Funnel and treemap").
const TREEMAP_FLUENT2_PX: f32 = 14.0;
/// The name of a treemap's detail at its tile's bottom left under a Fluent 2 base theme: 12.67 px
/// (Power BI Desktop 2.161.732.0, docs/dev/render.md "Funnel and treemap").
const TREEMAP_DETAIL_FLUENT2_PX: f32 = 12.67;

pub fn treemap_chart(cv: &mut Canvas, ds: &Dataset, b: Bx, f: &Fmt, ctx: &Ctx<'_>) {
    let cd = chart_data(ds, ctx, Some(f), crate::charts::MAX_SCROLLED_CATEGORIES);
    let Some(se) = cd.series.first() else {
        return nothing::draw(cv, ctx, b, "treemap", Why::Fields);
    };
    let mut items: Vec<(String, f64, Rgb, f64, usize)> = cd
        .cats
        .iter()
        .enumerate()
        .filter_map(|(i, c)| {
            let v = se.vals.get(i).copied().flatten()?;
            (v.is_finite() && v > 0.0).then(|| {
                (
                    c.clone(),
                    v,
                    se.pts.get(i).copied().flatten().unwrap_or_else(|| ctx.color(i)),
                    0.0,
                    i,
                )
            })
        })
        .collect();
    let total: f64 = items.iter().map(|x| x.1).sum();
    if items.is_empty() || total <= 0.0 {
        return nothing::draw(cv, ctx, b, "treemap", Why::Above);
    }
    // stable descending sort (d3 pops the largest of an ascending sort)
    items.sort_by(|a, b| b.1.partial_cmp(&a.1).unwrap_or(std::cmp::Ordering::Equal));
    // with details (a second category column), each tile sits in its group's block, coloured by
    // its group, the groups in descending order of their totals and the legend listing them
    // (Power BI Desktop 2.161.732.0, docs/dev/render.md "Funnel and treemap")
    let groups = treemap_groups(ds, &cd, &items, ctx);
    // a group's colour: the one the report gives it, else the theme's
    let group_colors: Vec<Rgb> = groups
        .iter()
        .flatten()
        .enumerate()
        .map(|(gi, g)| {
            let own = g.2.first().and_then(|k| items.get(*k));
            own.and_then(|it| se.pts.get(it.4).copied().flatten())
                .unwrap_or_else(|| ctx.color(gi))
        })
        .collect();
    let group_color = |gi: usize| group_colors.get(gi).copied().unwrap_or_else(|| ctx.color(gi));
    if let Some(gs) = &groups {
        for (gi, g) in gs.iter().enumerate() {
            for k in &g.2 {
                if let Some(it) = items.get_mut(*k) {
                    it.2 = group_color(gi);
                }
            }
        }
    }
    // the legend, when shown (the Fluent 2 base theme shows it under the tiles, in their order)
    let its: Vec<(String, Rgb)> = match &groups {
        Some(gs) => gs
            .iter()
            .enumerate()
            .map(|(gi, g)| (g.0.clone(), group_color(gi)))
            .collect(),
        None => items.iter().map(|it| (it.0.clone(), it.2)).collect(),
    };
    tell_apart(its.iter().map(|x| x.1), Kind::Fill);
    if f.legend_show == Some(true)
        && crate::charts::side_legend(cv, ctx, f, &its, &cd.cat_name, b, false, |cv, b, f| {
            treemap_chart(cv, ds, b, f, ctx)
        })
    {
        return;
    }
    let (lt, lb) = if f.legend_show == Some(true) && crate::charts::legend_fits(ctx, f, b) {
        place_legend(cv, ctx, f, &its, &cd.cat_name, b)
    } else {
        (0.0, 0.0)
    };
    let (vx, vy, vw, vh) = viewport(f, ctx, b);
    let (vy, vh) = (vy + lt, (vh - lt - lb).max(1.0));
    let area = f64::from(vw) * f64::from(vh);
    for it in &mut items {
        it.3 = it.1 / total * area;
    }
    // the tiles (item, x, y, w, h) and, with details, the groups' blocks (label, colour, x, y, w, h)
    let mut rects: Vec<(usize, f64, f64, f64, f64)> = Vec::new();
    let mut blocks: Vec<(String, Rgb, f64, f64, f64, f64)> = Vec::new();
    // the details whose tile starts at its block's top, under the group's name
    let mut under_name: Vec<usize> = Vec::new();
    match &groups {
        Some(gs) => {
            let g_areas: Vec<f64> = gs.iter().map(|g| g.1 / total * area).collect();
            for (gk, gx, gy, gw, gh) in squarify(
                &g_areas,
                f64::from(vx),
                f64::from(vy),
                f64::from(vw),
                f64::from(vh),
            ) {
                let Some(g) = gs.get(gk) else { continue };
                let areas: Vec<f64> = g.2.iter().map(|k| items.get(*k).map_or(0.0, |it| it.3)).collect();
                for (j, x, y, w, h) in squarify(&areas, gx, gy, gw, gh) {
                    if let Some(k) = g.2.get(j) {
                        rects.push((*k, x, y, w, h));
                        if (y - gy).abs() < 0.5 {
                            under_name.push(*k);
                        }
                    }
                }
                blocks.push((g.0.clone(), group_color(gk), gx, gy, gw, gh));
            }
        }
        None => {
            let areas: Vec<f64> = items.iter().map(|it| it.3).collect();
            rects = squarify(&areas, f64::from(vx), f64::from(vy), f64::from(vw), f64::from(vh));
        }
    }
    let fluent2 = crate::charts::fluent2_bars(ctx);
    let lab = get(&f.raw, "labels");
    let size = |of: &Value| fin(get(of, "font_size")).map(|s| s.clamp(5.0, 72.0) as f32 * PT);
    // the names' size and the values', each the report's own when it sets one
    let own = size(get(&f.raw, "category_labels"));
    let px = own.unwrap_or(if fluent2 { TREEMAP_FLUENT2_PX } else { 12.0 });
    let dpx = own.unwrap_or(if fluent2 { TREEMAP_DETAIL_FLUENT2_PX } else { px });
    let vsize = size(lab);
    let vcolor = Rgb::from_value(get(lab, "color"));
    // the theme's background colour, as the inside labels of bars (`axes::inside_color`)
    // In a dark theme, whose background does not read on a dark tile, its text colour there
    let (back, text) = (ctx.bg, ctx.fg);
    let on = move |tile: Rgb| match back.lum() < text.lum() && back.contrast(tile) < text.contrast(tile) {
        true => text,
        false => back,
    };
    let given = Rgb::from_value(get(get(&f.raw, "category_labels"), "color"));
    let name_on = |tile: Rgb| given.unwrap_or_else(|| on(tile));
    let lw = if ctx.classic {
        500
    } else if fluent2 {
        400
    } else {
        600
    };
    for (k, rx, ry, rw, rh) in rects {
        let Some(it) = items.get(k) else { continue };
        let (rx, ry, rw, rh) = (rx as f32, ry as f32, rw as f32, rh as f32);
        let (tw_, th_) = ((rw - 1.5).max(0.5), (rh - 1.5).max(0.5));
        let part = hits::hv(&cd, it.4, 0).map(|h| {
            let f = match h {
                Some(h) if it.1 > 0.0 && h.is_finite() => (h / it.1).clamp(0.0, 1.0) as f32,
                _ => 0.0,
            };
            (f > 0.0).then_some((rx, ry + th_ - th_ * f, tw_, th_ * f))
        });
        hits::bar_mark(cv, ctx, &cd, it.4, None, (rx, ry, tw_, th_), it.2, part);
        if groups.is_some() && cd.rest != Some(it.4) {
            // a detail's name at its tile's bottom left, its value above it, both under the
            // group's name in the block's top tiles
            let room = rh - if under_name.contains(&k) { px * 2.1 } else { 0.0 };
            if rw > dpx * 3.0 && room > dpx * 1.6 {
                let name = cd.raw_more.get(it.4).map_or_else(String::new, |xs| {
                    xs.iter()
                        .zip(&cd.more)
                        .map(|(x, j)| {
                            let t = crate::fmt::fmt_cell(
                                x,
                                ds.cols.get(*j).map(|c| c.cf()).as_ref(),
                                &ctx.loc,
                                false,
                            );
                            if t.is_empty() { ctx.blank() } else { t }
                        })
                        .collect::<Vec<_>>()
                        .join(" ")
                });
                let t = fit(ctx, &name, rw - dpx * 1.1, dpx);
                let base = ry + rh - dpx * 0.9;
                tx(
                    cv,
                    ctx,
                    rx + px * 0.55,
                    base,
                    &t,
                    dpx,
                    name_on(it.2),
                    Anchor::Start,
                );
                if room > dpx * 4.0 && f.labels == Some(true) {
                    let vpx = vsize.unwrap_or(dpx * 0.85);
                    let t = fit(ctx, &lbl(it.1, Some(&se.cf(it.4)), f, ctx), rw - dpx * 1.1, vpx);
                    tx(
                        cv,
                        ctx,
                        rx + px * 0.55,
                        base - dpx * 1.2,
                        &t,
                        vpx,
                        se.lpts
                            .get(it.4)
                            .copied()
                            .flatten()
                            .or(vcolor)
                            .unwrap_or_else(|| on(it.2)),
                        Anchor::Start,
                    );
                }
            }
            continue;
        }
        // (its block has the name)
        if groups.is_none() && rw > px * 3.0 && rh > px * 1.6 {
            let t = ctx.fonts.fit(&font(ctx, px).weight(lw), &it.0, rw - px * 1.1);
            tx_w(
                cv,
                ctx,
                rx + px * 0.55,
                ry + px * 1.05,
                &t,
                px,
                name_on(it.2),
                Anchor::Start,
                lw,
            );
            if rh > px * 3.0 && f.labels == Some(true) {
                let vpx = vsize.unwrap_or(px * 0.85);
                let t = fit(ctx, &lbl(it.1, Some(&se.cf(it.4)), f, ctx), rw - px * 1.1, vpx);
                tx(
                    cv,
                    ctx,
                    rx + px * 0.55,
                    // whole over the tile's foot, whatever its size
                    ry + rh - (vpx * 0.7).max(9.0),
                    &t,
                    vpx,
                    se.lpts
                        .get(it.4)
                        .copied()
                        .flatten()
                        .or(vcolor)
                        .unwrap_or_else(|| on(it.2)),
                    Anchor::Start,
                );
            }
        }
    }
    // each group's name at its block's top left; under Fluent 2 where Desktop 2.161.732.0 put it
    // (docs/dev/render.md "Funnel and treemap"): its line box 5 px in and 3.66 px down, the line box 4/3
    // of the size tall
    let fluent2 = crate::charts::fluent2_bars(ctx);
    let (dx, dy) = if fluent2 {
        (TREEMAP_GROUP_AT.0, TREEMAP_GROUP_AT.1 + px * 2.0 / 3.0)
    } else {
        (px * 0.55, px * 1.05)
    };
    for (name, tile, gx, gy, gw, gh) in blocks {
        let (gx, gy, gw, gh) = (gx as f32, gy as f32, gw as f32, gh as f32);
        if gw > px * 3.0 && gh > px * 1.6 {
            let t = ctx.fonts.fit(&font(ctx, px).weight(lw), &name, gw - px * 1.1);
            tx_w(
                cv,
                ctx,
                gx + dx,
                gy + dy,
                &t,
                px,
                name_on(tile),
                Anchor::Start,
                lw,
            );
        }
    }
}

/// Where a treemap group's name sits from its block's top left under the Fluent 2 base theme: its
/// line box's left and top (page px).
const TREEMAP_GROUP_AT: (f32, f32) = (5.0, 3.66);

/// A treemap's groups when it has details (`ChartData::more`, a second category column): per
/// group of the first column its label, total and items (indices into `items`, largest first),
/// the groups largest first. `None` without details.
fn treemap_groups(
    ds: &Dataset,
    cd: &crate::data::ChartData,
    items: &[(String, f64, Rgb, f64, usize)],
    ctx: &Ctx<'_>,
) -> Option<Vec<(String, f64, Vec<usize>)>> {
    if cd.more.is_empty() {
        return None;
    }
    let col = cd.ci.and_then(|i| ds.cols.get(i)).map(|c| c.cf());
    let mut groups: Vec<(String, f64, Vec<usize>, String)> = Vec::new();
    for (k, it) in items.iter().enumerate() {
        let raw = cd.raw.get(it.4).unwrap_or(&Value::Null);
        let other = cd.rest == Some(it.4);
        // (the others are a group of their own, no blank one)
        let key = if other {
            "{rest}".into()
        } else {
            crate::data::key_of(raw)
        };
        let at = match groups.iter().position(|g| g.3 == key) {
            Some(at) => at,
            None if other => {
                groups.push((it.0.clone(), 0.0, Vec::new(), key));
                groups.len() - 1
            }
            None => {
                let t = crate::fmt::fmt_cell(raw, col.as_ref(), &ctx.loc, false);
                let t = if t.is_empty() { ctx.blank() } else { t };
                groups.push((t, 0.0, Vec::new(), key));
                groups.len() - 1
            }
        };
        if let Some(g) = groups.get_mut(at) {
            g.1 += it.1;
            g.2.push(k);
        }
    }
    groups.sort_by(|a, b| b.1.partial_cmp(&a.1).unwrap_or(std::cmp::Ordering::Equal));
    Some(groups.into_iter().map(|g| (g.0, g.1, g.2)).collect())
}

/// `squarify` and `position` of `d3.layout.treemap`, ported from d3 v3.5.17 (`src/layout/treemap.js`
/// @9cc9a875e636a1dcf36cc1e07bdf77e1ad6e2c74, BSD-3-Clause, Copyright (c) 2010-2016 Michael Bostock;
/// see `crates/render/LICENSE-BSD-d3` and THIRD_PARTY_NOTICES.md): `areas` sorted largest first, already
/// scaled to the rectangle; rows along the shorter side while the golden-ratio aspect score improves.
/// Returns (index, x, y, w, h) per tile.
fn squarify(areas: &[f64], x0: f64, y0: f64, w0: f64, h0: f64) -> Vec<(usize, f64, f64, f64, f64)> {
    let phi = 0.5 * (1.0 + 5f64.sqrt());
    let worst = |row: &[usize], s: f64, u: f64| -> f64 {
        let (mut rmin, mut rmax) = (f64::INFINITY, 0.0f64);
        for k in row {
            if let Some(it) = areas.get(*k) {
                rmin = rmin.min(*it);
                rmax = rmax.max(*it);
            }
        }
        let (s2, u2) = (s * s, u * u);
        if s2 > 0.0 && rmin > 0.0 {
            ((u2 * rmax * phi) / s2).max(s2 / (u2 * rmin * phi))
        } else {
            f64::INFINITY
        }
    };
    let (mut x, mut y, mut w, mut h) = (x0, y0, w0, h0);
    let mut rects: Vec<(usize, f64, f64, f64, f64)> = Vec::new();
    let mut row: Vec<usize> = Vec::new();
    let mut row_area = 0.0;
    let mut best = f64::INFINITY;
    let mut i = 0;
    let mut guard = 0;
    // d3.layout.treemap's `position`: lay one row along the shorter side
    let mut place =
        |row: &[usize], row_area: f64, flush: bool, x: &mut f64, y: &mut f64, w: &mut f64, h: &mut f64| {
            let u = w.min(*h);
            let mut v = if u > 0.0 { row_area / u } else { 0.0 };
            if u == *w {
                if flush || v > *h {
                    v = *h;
                }
                let mut ox = *x;
                for (k, it) in row.iter().enumerate() {
                    let a = areas.get(*it).copied().unwrap_or(0.0);
                    let mut dw = (*x + *w - ox).min(if v > 0.0 { a / v } else { 0.0 });
                    if k + 1 == row.len() {
                        dw = *x + *w - ox;
                    }
                    rects.push((*it, ox, *y, dw, v));
                    ox += dw;
                }
                *y += v;
                *h -= v;
            } else {
                if flush || v > *w {
                    v = *w;
                }
                let mut oy = *y;
                for (k, it) in row.iter().enumerate() {
                    let a = areas.get(*it).copied().unwrap_or(0.0);
                    let mut dh = (*y + *h - oy).min(if v > 0.0 { a / v } else { 0.0 });
                    if k + 1 == row.len() {
                        dh = *y + *h - oy;
                    }
                    rects.push((*it, *x, oy, v, dh));
                    oy += dh;
                }
                *x += v;
                *w -= v;
            }
        };
    while i < areas.len() && guard < 10_000 {
        guard += 1;
        let u = w.min(h);
        let a = areas.get(i).copied().unwrap_or(0.0);
        row.push(i);
        row_area += a;
        let score = worst(&row, row_area, u);
        if score <= best {
            best = score;
            i += 1;
        } else {
            row.pop();
            row_area -= a;
            place(&row, row_area, false, &mut x, &mut y, &mut w, &mut h);
            row.clear();
            row_area = 0.0;
            best = f64::INFINITY;
        }
    }
    if !row.is_empty() {
        place(&row, row_area, true, &mut x, &mut y, &mut w, &mut h);
    }
    rects
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn squarify_keeps_desktop_rows() {
        // Desktop 2.158 (389 x 303): the two largest of three share the left column
        let (w, h) = (389.0, 303.0);
        let vals = [411.0, 303.0, 197.0];
        let total: f64 = vals.iter().sum();
        let areas: Vec<f64> = vals.iter().map(|v| v / total * w * h).collect();
        let r = squarify(&areas, 0.0, 0.0, w, h);
        assert_eq!(r.len(), 3);
        let (a, b, c) = (r[0], r[1], r[2]);
        assert!((a.1 - b.1).abs() < 1e-9 && a.3 > 300.0 && a.3 < 310.0, "{r:?}");
        assert!(c.1 > 300.0 && (c.4 - h).abs() < 1e-6, "{r:?}");
        let sum: f64 = r.iter().map(|t| t.3 * t.4).sum();
        assert!((sum - w * h).abs() < 1e-6);
    }

    #[test]
    fn squarify_survives_hostile_areas() {
        for areas in [
            vec![],
            vec![0.0, 0.0],
            vec![f64::MAX, 1.0],
            vec![1.0; 500],
            vec![1e-300, 5.0],
        ] {
            let r = squarify(&areas, 0.0, 0.0, 100.0, 50.0);
            assert!(r.len() <= areas.len());
        }
        let r = squarify(&[1.0, 2.0], 0.0, 0.0, 0.0, 0.0);
        assert!(r.len() <= 2);
    }
}
