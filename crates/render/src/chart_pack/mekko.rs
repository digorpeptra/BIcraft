//! BIcraft Marimekko (docs/formats/chart-pack.md "Marimekko"): 100 % stacked columns whose width
//! is each category's share of the total, so every segment's area is its share of the whole.
//! The Rust twin of `crates/engine/src/chart_pack/mekko.ts`.

use serde_json::{Value, json};

use super::{
    Out, PAD, axis_ink, cell_label, cell_num, cell_text, est, grid_line, highlighted, hl_num, lang_of,
    legend, legend_aside, legend_foot, legend_place, legend_row, legend_title, line, look_of, names_of,
    opt_bool, opt_color, opt_num, options_of, other_ink, outlined, pct_label, places_of, plot_back, rows_of,
    text, text_in, title_above, title_below, title_row,
};
use crate::clear::wrapped;
use crate::inks::Ink;
use crate::legends::Key;
use crate::look::text_w;
use crate::named::Named;
use crate::room;
use crate::spec::{Prim, TextOpts, dressed};
use crate::whole;

pub use crate::cuts::MAX_ROWS;
/// Most columns, and most series; past them the last one, Other, adds up the rest, so that every
/// share is of all the data.
pub const MAX_CATEGORIES: usize = 50;
pub const MAX_SERIES: usize = 20;
/// Series with a colour option (`color1` … `color20`): every series drawn.
pub const SERIES_COLORS: usize = MAX_SERIES;

/// Lays out `{rows: [[category, series, value]], options}` in a `w`×`h` visual.
pub fn layout(input: &Value, w: f64, h: f64) -> Out {
    let o = options_of(input);
    let lang = lang_of(input);
    let k = look_of(input);
    let tl = text_in(
        input,
        "labels",
        opt_num(o, "fontSize", 8.0, 20.0, k.value),
        &k.label,
    );
    let tg = text_in(input, "legend", k.name, &k.label);
    let tx = text_in(input, "x", k.tick, &k.text);
    let ty = text_in(input, "y", k.tick, &k.text);
    let show_labels = tl.shown(opt_bool(o, "showLabels", true));
    let show_legend = tg.shown(opt_bool(o, "showLegend", true));
    let place = legend_place(input, "Top", w, h);
    let legend_top = place != "Bottom";
    let lg_title = legend_title(input, 1);
    // the axis titles, drawn when their card's Title switch is on: the fields' names
    let txt = text_in(input, "xTitle", k.tick, &k.text);
    let tyt = text_in(input, "yTitle", k.tick, &k.text);
    let titled = |t: &TextOpts, f: usize| {
        if t.shown(false) && room::titled(h) {
            names_of(input, &[f])
        } else {
            String::new()
        }
    };
    let (x_title, y_title) = (titled(&txt, 0), titled(&tyt, 2));
    let (show_x, show_y) = (tx.shown(true), ty.shown(true));
    // the labels' decimals (a share in percent)
    let dec = tl.decimals.unwrap_or(0);
    let size = tl.set.size;
    let sort_columns = opt_bool(o, "sortColumns", false);
    let width_axis = opt_bool(o, "widthAxis", false);
    let mut out = Out::default();
    let rows = rows_of(input, MAX_ROWS);
    let (cat_ix, more_cats) = places_of(rows.iter().map(|r| cell_text(r.first())), MAX_CATEGORIES);
    let (ser_ix, more_series) = places_of(rows.iter().map(|r| cell_text(r.get(1))), MAX_SERIES);
    // (of more rows than are drawn, what the engine says of them all)
    let whole = super::whole_of(input);
    let more_cats = whole::told(whole, "across").unwrap_or(more_cats);
    let more_series = whole::told(whole, "series").unwrap_or(more_series);
    let other = |more: usize, i: usize, most: usize| more > 0 && i + 1 == most;
    let other_name = crate::visual_words::word(lang, "Other");
    out.cuts.add("Categories grouped as Other: {0}", more_cats);
    out.cuts.add("Series grouped as Other: {0}", more_series);
    // the values below zero, and whether there is a value
    let mut negative = whole::told(whole, "below").unwrap_or(0);
    let mut any = negative > 0;
    let several = rows.len() > 1;
    let mut cats: Vec<String> = Vec::new();
    let mut series: Vec<String> = Vec::new();
    // (value, first row, highlighted part) by category, then series; the part is `None` when
    // none of its rows is highlighted
    let lit = highlighted(input);
    let mut cell: Vec<Vec<Option<(f64, usize, Option<f64>)>>> = Vec::new();
    for (i, r) in rows.into_iter().enumerate() {
        let (Some(&ci), Some(&si)) = (
            cat_ix.get(&cell_text(r.first())),
            ser_ix.get(&cell_text(r.get(1))),
        ) else {
            continue;
        };
        if ci == cats.len() {
            cats.push(if other(more_cats, ci, MAX_CATEGORIES) {
                other_name.to_string()
            } else {
                cell_label(input, 0, r.first())
            });
            cell.push(Vec::new());
        }
        if si == series.len() {
            series.push(if other(more_series, si, MAX_SERIES) {
                other_name.to_string()
            } else {
                cell_label(input, 1, r.get(1))
            });
        }
        let v = whole::sum_told(whole, i, 0, cell_num(r.get(2)));
        let Some(row) = cell.get_mut(ci) else { continue };
        if row.len() <= si {
            row.resize(si + 1, None);
        }
        let Some(slot) = row.get_mut(si) else { continue };
        let entry = slot.get_or_insert((0.0, i, None));
        if let Some(v) = v {
            any = true;
            if v > 0.0 {
                entry.0 += v;
            } else if v < 0.0 {
                negative += 1;
            }
        }
        if let Some(hv) = hl_num(input, i)
            && hv > 0.0
        {
            entry.2 = Some(entry.2.unwrap_or(0.0) + hv);
        }
    }
    out.cuts.add("Negative values not drawn: {0}", negative);
    out.cuts.sums(input, several);
    if !cell.iter().flatten().flatten().any(|c| c.0 > 0.0) {
        out.cuts.nothing(any);
        return out;
    }
    let k = k.led_by(series.iter().map(String::as_str));
    let by_name = Named::of(&k);
    // a series takes the look's palette colour (the theme's or BIcraft's), or its colour option
    // when one is set
    // over them, the default colour when set
    let colors: Vec<String> = (0..series.len())
        .map(|i| {
            if other(more_series, i, MAX_SERIES) {
                return other_ink(&k);
            }
            let base = opt_color(o, "segmentFill", &k.color(i));
            let own = if i < SERIES_COLORS {
                opt_color(o, &format!("color{}", i + 1), &base)
            } else {
                base
            };
            by_name.ink(series.get(i).map_or("", String::as_str), own)
        })
        .collect();
    k.push_card(&mut out.prims, w, h);
    // Modern and Bold part the columns and the segments with a surface gap
    let gap = if k.minimal() { 0.0 } else { 2.0 };
    // segments that touch have square corners
    let corner = k.since(0.0, 3.0);
    let named = show_legend
        && !place.is_empty()
        && !(series.len() == 1 && series.first().is_some_and(String::is_empty));
    // the legend at the left or right takes its column from the plot
    let side = if named {
        let size = (w, h);
        legend_aside(
            &mut out,
            input,
            &k,
            place,
            &lg_title,
            &series,
            &colors,
            size,
            &tg,
            Key::Bar,
            &Ink::Hatch,
        )
    } else {
        0.0
    };
    let w = w - side;
    let with_legend = named && side == 0.0;
    // the legend's row: at the top, or at the bottom under the category names
    let legend_row = if with_legend { legend_row(&k, &tg) } else { 0.0 };
    if with_legend && legend_top {
        legend(
            &mut out,
            input,
            &k,
            &lg_title,
            &series,
            &colors,
            PAD,
            PAD + 4.0,
            w - PAD,
            &tg,
            Key::Bar,
            &Ink::Hatch,
        );
    }
    let x0 = PAD
        + if show_y {
            36f64.max(est(&pct_label(100.0, 0, lang), ty.set.size) + 6.0)
        } else {
            6.0
        };
    let x1 = w - PAD;
    let title_top = if with_legend && legend_top {
        PAD + legend_row
    } else {
        PAD
    };
    let above = title_above(&mut out.prims, &k, &y_title, &tyt, title_top, w);
    let y0 = if with_legend && legend_top {
        PAD + legend_row + 4.0
    } else {
        PAD + 6.0
    } + above
        + if width_axis { 14.0 } else { 0.0 };
    let value = |ci: usize, si: usize| cell.get(ci).and_then(|r| r.get(si)).copied().flatten();
    let totals: Vec<f64> = (0..cats.len())
        .map(|ci| {
            let mut t = 0.0;
            for si in 0..series.len() {
                t += value(ci, si).map_or(0.0, |v| v.0);
            }
            t
        })
        .collect();
    let mut grand = 0.0;
    for t in &totals {
        grand += t;
    }
    // a name wider than its column is written on two lines when more of it is read so
    let name_of = |name: &str, cw: f64, most: usize| wrapped(name, tx.set.size, cw - 2.0, most);
    let two = !k.earlier
        && show_x
        && room::titled(h)
        && cats.iter().zip(&totals).any(|(name, t)| {
            let cw = ((x1 - x0) * t) / grand;
            *t > 0.0 && name_of(name, cw, 2).len() > 1
        });
    let x_row = if show_x {
        18.0 + (tx.set.size - k.tick).max(0.0) + if two { tx.set.size + 2.0 } else { 0.0 }
    } else {
        4.0
    };
    let foot = h - PAD - if legend_top { 0.0 } else { legend_row };
    let y1 = foot - x_row - title_row(&k, &x_title, &txt);
    if with_legend && !legend_top {
        legend(
            &mut out,
            input,
            &k,
            &lg_title,
            &series,
            &colors,
            PAD,
            legend_foot(&k, &tg, h),
            w - PAD,
            &tg,
            Key::Bar,
            &Ink::Hatch,
        );
    }
    let pw = x1 - x0;
    let ph = y1 - y0;
    if pw < 8.0 || ph < 8.0 {
        return out;
    }
    out.chart = Some([x0, y0, pw, ph]);
    plot_back(&mut out.prims, o, x0, y0, pw, ph);
    let axis = axis_ink(o, &k);
    let every = room::every(5, ph / 4.0, ty.set.size + 1.0);
    for (i, t) in [0.0, 25.0, 50.0, 75.0, 100.0].into_iter().enumerate() {
        let y = y1 - (ph * t) / 100.0;
        grid_line(&mut out.prims, o, &k, x0, y, x1, y);
        if show_y && i % every == 0 {
            out.prims.push(dressed(
                text(x0 - 4.0, y, pct_label(t, 0, lang), ty.set.size, &k.text, "end"),
                &ty,
            ));
        }
    }
    if width_axis {
        // the columns' widths: shares of the grand total along the top
        let every = room::every(5, pw / 4.0, est(&pct_label(100.0, 0, lang), k.tick) + 6.0);
        for (i, t) in [0.0, 25.0, 50.0, 75.0, 100.0].into_iter().enumerate() {
            let x = x0 + (pw * t) / 100.0;
            let anchor = if t == 0.0 {
                "start"
            } else if t == 100.0 {
                "end"
            } else {
                "middle"
            };
            out.prims.push(line(x, y0 - 3.0, x, y0, &axis, 1.0));
            if i % every != 0 {
                continue;
            }
            out.prims.push(text(
                x,
                y0 - 9.0,
                pct_label(t, 0, lang),
                k.tick - 1.0,
                &k.text,
                anchor,
            ));
        }
    }
    // the columns in row order, or widest first (ties in row order)
    let mut order: Vec<usize> = (0..cats.len()).collect();
    if sort_columns {
        let total = |i: &usize| totals.get(*i).copied().unwrap_or(0.0);
        order.sort_by(|a, b| total(b).total_cmp(&total(a)).then(a.cmp(b)));
    }
    if grand > 0.0 {
        let mut x = x0;
        for ci in order {
            let (Some(&total), Some(name)) = (totals.get(ci), cats.get(ci)) else {
                continue;
            };
            if total.partial_cmp(&0.0) != Some(std::cmp::Ordering::Greater) {
                continue;
            }
            let cw = (pw * total) / grand;
            let inner = if gap > 0.0 && cw >= 6.0 {
                cw - gap
            } else if cw >= 3.0 {
                cw - 1.0
            } else {
                cw
            };
            let mut base = y1;
            let mut lowest = true;
            for si in 0..series.len() {
                let Some((v, first, hsum)) = value(ci, si) else {
                    continue;
                };
                if v.partial_cmp(&0.0) != Some(std::cmp::Ordering::Greater) {
                    continue;
                }
                let share = v / total;
                let sh = ph * share;
                // a segment of Other stands for several categories or series: it has no row
                let grouped = other(more_cats, ci, MAX_CATEGORIES) || other(more_series, si, MAX_SERIES);
                let row = if grouped { -1 } else { first as i64 };
                let mut extra = json!({"category": ci, "series": si, "share": share});
                if grouped {
                    extra["other"] = json!(true);
                    extra["categoryLabel"] = json!(name);
                    extra["seriesLabel"] = json!(series.get(si));
                    extra["value"] = json!(v);
                }
                out.hit(row, extra.clone());
                // a colour from a measure on the segment's first row, else its series'
                let color = super::fill_at(input, "colors.default", row)
                    .or_else(|| colors.get(si).cloned())
                    .unwrap_or_else(|| k.color(0));
                // the gap under every segment but the lowest, when the segment keeps 2 px
                let g = if !lowest && sh - gap >= 2.0 { gap } else { 0.0 };
                let tile = k
                    .tile(x, base - sh, inner, sh - g, &color, corner, true)
                    .marked(crate::identity::Mark::Tile);
                let tile = outlined(tile, o, &k);
                let top = match &tile {
                    Prim::Rect { deco, .. } if !deco.grad.is_empty() => deco.grad.clone(),
                    _ => color.clone(),
                };
                out.prims.push(if lit {
                    crate::look::dim(tile).inked(Ink::Empty)
                } else {
                    tile.inked(Ink::Hatch(si))
                });
                // its highlighted part from its foot, over the dimmed segment
                if let Some(hv) = crate::look::part(v, hsum.filter(|_| lit)) {
                    let hp = ((sh - g) * hv) / v;
                    out.hit(row, extra);
                    out.prims.push(
                        k.tile(x, base - g - hp, inner, hp, &color, corner, true)
                            .marked(crate::identity::Mark::Tile)
                            .inked(Ink::Hatch(si)),
                    );
                }
                if show_labels {
                    let label = pct_label(share * 100.0, dec, lang);
                    if est(&label, size) + 4.0 <= inner && sh >= size + 4.0 {
                        let ink = k.on(&top, &color);
                        out.prims.push(dressed(
                            text_w(
                                x + inner / 2.0,
                                base - (sh + g) / 2.0,
                                label,
                                size,
                                &ink,
                                "middle",
                                0.0,
                                k.value_weight(),
                            ),
                            &tl,
                        ));
                    }
                }
                base -= sh;
                lowest = false;
            }
            let lines = if show_x {
                name_of(name, cw, if two { 2 } else { 1 })
            } else {
                Vec::new()
            };
            for (n, line) in lines.into_iter().enumerate() {
                out.prims.push(dressed(
                    text(
                        x + cw / 2.0,
                        y1 + 9.0 + (tx.set.size - k.tick) / 2.0 + n as f64 * (tx.set.size + 2.0),
                        line,
                        tx.set.size,
                        &k.text,
                        "middle",
                    ),
                    &tx,
                ));
            }
            x += cw;
        }
    }
    out.prims.push(line(x0, y1, x1, y1, &axis, 1.0));
    title_below(&mut out.prims, &k, &x_title, &txt, x0, x1, foot);
    out
}
