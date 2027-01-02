//! The Card's cards as a ranking (docs/formats/table-pack.md "Ranking"): one row per value of the
//! category from the first to the last, with its rank, the places won or lost since the previous
//! value, its value and its gap to the first. The Rust twin of
//! `crates/engine/src/table_pack/ranking.ts`.
//! Role: render visual

use std::cmp::Ordering;

use serde_json::{Value, json};

use super::table::{BAR, Scroll, carded, scroll_bar, value_text, value_text_as, whole};
use super::{
    Out, PAD, cell_num, est, lang_of, opt_bool, opt_color, opt_enum, opt_num, outlined, own_format, poly,
    rect,
};
use crate::clear::wrapped;
use crate::identity::{wider, wider_in};
use crate::look::{Look, mix, text_w};
use crate::room;
use crate::spec::{Prim, TextOpts, dressed, text};
use crate::visual_words::word;

/// Why there is no place won or lost, and why there is no ranking.
const NO_PREVIOUS: &str = "Add a field to Previous value to show the places won and lost.";
const NOTHING_BEFORE: &str = "No previous value to compare with.";
const NO_CATEGORY: &str = "A ranking needs a category: one row for each of its values.";

/// The lowest and the highest row, and the space between two by default.
const ROW: f64 = 26.0;
const TALL: f64 = 52.0;
const GAP: f64 = 4.0;
/// The space between two columns, and the side of the triangle of a move.
const COL: f64 = 14.0;
const MARK: f64 = 9.0;

/// The rank of each value: 1 for the first, equals share theirs and the next one counts them; `None`
/// for a value that is not there. `low`: the lowest is first.
pub(crate) fn ranks(values: &[Option<f64>], low: bool) -> Vec<Option<usize>> {
    let mut order: Vec<(usize, f64)> = values
        .iter()
        .enumerate()
        .filter_map(|(i, v)| v.map(|v| (i, v)))
        .collect();
    order.sort_by(|a, b| {
        if low {
            a.1.total_cmp(&b.1)
        } else {
            b.1.total_cmp(&a.1)
        }
    });
    let mut out = vec![None; values.len()];
    let mut last: Option<(f64, usize)> = None;
    for (n, (i, v)) in order.into_iter().enumerate() {
        let rank = match last {
            Some((x, r)) if x == v => r,
            _ => n + 1,
        };
        last = Some((v, rank));
        if let Some(slot) = out.get_mut(i) {
            *slot = Some(rank);
        }
    }
    out
}

/// What the message under the cards says, when there is something to say.
fn message(input: &Value, before: &[Option<f64>]) -> Option<&'static str> {
    match input.get("previous") {
        None | Some(Value::Null) => Some(NO_PREVIOUS),
        _ if before.iter().all(Option::is_none) => Some(NOTHING_BEFORE),
        _ => None,
    }
}

/// Writes `key` at the foot of a `w`×`h` visual on at most two lines; the height they take.
fn say(out: &mut Out, k: &Look, input: &Value, key: &'static str, w: f64, h: f64) -> f64 {
    out.cuts.drawn(key, &[]);
    let lines = wrapped(word(lang_of(input), key), k.tick, w - 2.0 * PAD, 2);
    let row = k.tick + 3.0;
    let high = lines.len() as f64 * row + 4.0;
    if lines.is_empty() || h < 72.0 {
        return 0.0;
    }
    for (i, l) in lines.into_iter().enumerate() {
        let y = h - high + (i as f64 + 0.5) * row;
        out.prims.push(text(PAD, y, l, k.tick, &k.text, "start", 0.0));
    }
    high
}

/// Says that a ranking without a category is none; the height it takes at the foot.
pub(super) fn no_category(out: &mut Out, k: &Look, input: &Value, w: f64, h: f64) -> f64 {
    say(out, k, input, NO_CATEGORY, w, h)
}

/// The value's text `p` of row `row` in the colour a measure gives that row, or the one set for the
/// values (`valueColor`), over its text's own.
pub(crate) fn valued(input: &Value, o: &Value, row: usize, mut p: Prim) -> Prim {
    if let Prim::Text { fill, .. } = &mut p {
        let row = i64::try_from(row).unwrap_or(-1);
        *fill = super::fill_at(input, "cards.valueColor", row)
            .unwrap_or_else(|| opt_color(o, "valueColor", fill));
    }
    p
}

/// The texts of the card the rows take: its values', its names' and its labels'.
pub(super) struct Texts<'a> {
    pub values: &'a TextOpts,
    pub names: &'a TextOpts,
    pub labels: &'a TextOpts,
    pub labelled: bool,
}

struct Row {
    row: usize,
    item: usize,
    rank: String,
    first: bool,
    name: String,
    value: String,
    gap: String,
    /// The places won (above 0) or lost, and their text.
    won: i64,
    moved: String,
}

/// Lays the ranking out under `top` in a `w`×`h` visual: `rows` are the input's
/// (`[category, value…]`), `field` the name of the value ranked.
#[allow(clippy::too_many_arguments)]
pub(super) fn layout(
    out: &mut Out,
    k: &Look,
    input: &Value,
    o: &Value,
    rows: &[&[Value]],
    field: &str,
    t: &Texts<'_>,
    (w, h, top): (f64, f64, f64),
) {
    let lang = lang_of(input);
    let low = opt_enum(o, "rankOrder", &["highest", "lowest"], "highest") == "lowest";
    let now: Vec<Option<f64>> = rows.iter().map(|r| cell_num(r.get(1))).collect();
    let before: Vec<Option<f64>> = (0..rows.len())
        .map(|i| cell_num(input.get("previous").and_then(|p| p.get(i))))
        .collect();
    let (rank, was) = (ranks(&now, low), ranks(&before, low));
    let missing = message(input, &before);
    let foot = missing.map_or(0.0, |m| say(out, k, input, m, w, h));
    let n = rows.len();
    let gap = opt_num(o, "cardGap", 0.0, 40.0, GAP);
    let (ns, ls) = (t.names.set.size, t.labels.set.size);
    let own = t.values.set.size.max(0.0);
    let least = ROW.max(own + 10.0).max(ns + 10.0);
    // the columns' names, where three rows keep theirs
    let room = h - top - foot;
    let head = if t.labelled && room >= 3.0 * least + ls + 6.0 {
        ls + 6.0
    } else {
        0.0
    };
    let (y0, room) = (top + head, room - head);
    if n == 0 || room < 12.0 {
        return;
    }
    let mut vis = n;
    let mut rw = w;
    if (room - gap * (n as f64 - 1.0)) / (n as f64) < least {
        rw = w - BAR;
        vis = (((room + gap) / (least + gap)).floor().max(1.0) as usize).min(n);
        if vis == n {
            rw = w;
        }
    }
    let rh = ((room - gap * (vis as f64 - 1.0)) / vis as f64).clamp(8.0, TALL);
    if rw < 24.0 {
        return;
    }
    let mut order: Vec<usize> = (0..n).collect();
    let at = |l: &[Option<usize>], i: usize| l.get(i).copied().flatten();
    order.sort_by(|a, b| match (at(&rank, *a), at(&rank, *b)) {
        (Some(x), Some(y)) => x.cmp(&y).then(a.cmp(b)),
        (Some(_), None) => Ordering::Less,
        (None, Some(_)) => Ordering::Greater,
        (None, None) => a.cmp(b),
    });
    let best = order.first().and_then(|i| now.get(*i).copied().flatten());
    let mut shared = vec![0usize; n + 1];
    for r in rank.iter().flatten() {
        if let Some(c) = shared.get_mut(*r) {
            *c += 1;
        }
    }
    let from = whole(input.get("first"), 1_000_000_000, 0).min(n.saturating_sub(vis));
    let write =
        |i: usize, v: Option<&Value>| value_text_as(input, 1, own_format(input, 1, i), v, Some(t.values));
    let list: Vec<Row> = order
        .iter()
        .enumerate()
        .skip(from)
        .take(vis)
        .map(|(item, &i)| {
            let r = rows.get(i).copied().unwrap_or_default();
            let (place, prior) = (at(&rank, i), at(&was, i));
            let won = match (place, prior) {
                (Some(a), Some(b)) => b as i64 - a as i64,
                _ => 0,
            };
            let moved = match (missing, place, prior) {
                (None, Some(_), Some(_)) if won == 0 => "=".to_string(),
                (None, Some(_), Some(_)) => won.unsigned_abs().to_string(),
                (None, Some(_), None) => word(lang, "new|rank").to_string(),
                _ => String::new(),
            };
            let away = match (now.get(i).copied().flatten(), best) {
                (Some(v), Some(b)) => Some(v - b),
                _ => None,
            };
            Row {
                row: i,
                item,
                rank: match place {
                    // equals share their rank, and say so
                    Some(p) if shared.get(p).is_some_and(|c| *c > 1) => format!("{p}="),
                    Some(p) => p.to_string(),
                    None => "–".to_string(),
                },
                first: place == Some(1),
                name: value_text(input, 0, r.first(), None),
                value: write(i, r.get(1)),
                gap: match away {
                    Some(0.0) => word(lang, "in the lead").to_string(),
                    Some(d) => {
                        let s = write(i, Some(&json!(d.abs())));
                        format!("{}{s}", if d < 0.0 { "−" } else { "+" })
                    }
                    None => String::new(),
                },
                won,
                moved,
            }
        })
        .collect();
    // the columns: the rank, the name, the places, the value, the gap when it is asked for; in a narrow visual the gap
    // gives way first, then the places
    let mut vs = if own > 0.0 {
        own
    } else {
        (rh * 0.42).clamp(12.0, 22.0)
    };
    let small = k.name.min(vs);
    // (the letters of an identity's font are wider than the layouts take one to be)
    let (fv, fl) = (wider_in(k, "values", t.values), wider_in(k, "names", t.labels));
    let (fnm, fk) = (wider_in(k, "names", t.names), wider(k, "names"));
    let widest =
        |f: &dyn Fn(&Row) -> &str, size: f64| list.iter().map(|r| est(f(r), size)).fold(0.0, f64::max);
    let chip = (widest(&|r| &r.rank, k.name) * fk + 12.0).max(ROW.min(rh));
    let named = |s: &str| {
        if head > 0.0 {
            (est(s, ls) * fl).min(110.0)
        } else {
            0.0
        }
    };
    let (places, to_first) = (word(lang, "Places"), word(lang, "Gap to the first"));
    let mut wv = (widest(&|r| &r.value, vs) * fv).max(named(field));
    let mut wg = if opt_bool(o, "rankGap", true) {
        (widest(&|r| &r.gap, small) * fk).max(named(to_first))
    } else {
        0.0
    };
    let moves = widest(&|r| &r.moved, small) * fk;
    let mut wm = if moves > 0.0 {
        (moves + MARK + 4.0).max(named(places))
    } else {
        0.0
    };
    let least_name = widest(&|r| &r.name, ns).min(ns * 0.55 * 8.0) * fnm;
    let left = rw - chip - 2.0 * 10.0;
    let takes = |c: f64| if c > 0.0 { c + COL } else { 0.0 };
    if least_name + takes(wm) + takes(wv) + takes(wg) > left {
        wg = 0.0;
    }
    if least_name + takes(wm) + takes(wv) > left {
        wm = 0.0;
    }
    // its title is written whole where the names leave it the room
    if wg > 0.0 && head > 0.0 {
        let free = left - least_name - takes(wm) - takes(wv) - COL;
        wg = wg.max((est(to_first, ls) * fl).min(free));
    }
    // (figures of a size set larger than their column leave the names as much as the others do)
    let kept = if own > 0.0 {
        least_name
    } else {
        ns * 0.55 * 4.0 * fnm
    };
    wv = wv.min((left - kept - COL).max(left * 0.4)).max(0.0);
    // a value too wide for its column is written smaller, before it is cut
    let long = widest(&|r| &r.value, 1.0).max(0.55) * fv;
    vs = vs.min((wv / long - 0.01).max(8.0));
    let end = rw - 10.0;
    let x_value = end - takes(wg);
    let x_moves = x_value - wv - takes(wm);
    let x_name = chip + 10.0;
    let wn = x_moves - COL - x_name + if wm > 0.0 { COL - 6.0 } else { 0.0 };
    if head > 0.0 {
        let y = top + ls / 2.0 + 1.0;
        let mut title = |x: f64, s: &str, room: f64, a: &'static str| {
            let s = room::name(s, ls, room / fl);
            if !s.is_empty() {
                out.prims
                    .push(dressed(text_w(x, y, s, ls, &k.text, a, 0.0, 400), t.labels));
            }
        };
        if wm > 0.0 {
            title(x_moves, places, wm, "start");
        }
        title(x_value, field, wv, "end");
        if wg > 0.0 {
            title(end, to_first, wg, "end");
        }
    }
    let ground = opt_color(o, "cardFill", &mix(&k.surface, &k.text, 0.07));
    let (up, down) = if k.night {
        ("#6FDCC4", "#FFA79B")
    } else {
        ("#0B6B58", "#B0261C")
    };
    let (up, down) = (opt_color(o, "rankUp", up), opt_color(o, "rankDown", down));
    let radius = if k.radius() > 0.0 { 3.0 } else { 0.0 };
    for (j, r) in list.iter().enumerate() {
        let oy = y0 + j as f64 * (rh + gap);
        let y = oy + rh / 2.0;
        let mark = out.prims.len();
        let round = |mut p: Prim| {
            if let Prim::Rect { deco, .. } = &mut p {
                deco.rx = radius;
            }
            p
        };
        out.prims
            .push(outlined(carded(round(rect(0.0, oy, rw, rh, &ground, 1.0))), o, k));
        let fill = if r.first {
            k.color(0)
        } else {
            mix(&k.text, &k.surface, 0.1)
        };
        // (a chip: high contrast draws it as one, the rank readable on it)
        let mut under = round(rect(0.0, oy, chip, rh, &fill, 1.0));
        if let Prim::Rect { deco, .. } = &mut under {
            deco.role = "pill";
        }
        out.prims.push(under);
        out.prims.push(text_w(
            chip / 2.0,
            y,
            r.rank.clone(),
            k.name,
            &k.on(&fill, &fill),
            "middle",
            0.0,
            700,
        ));
        let name = room::name(&r.name, ns, wn / fnm);
        if !name.is_empty() {
            out.prims.push(dressed(
                text_w(x_name, y, name, ns, &k.label, "start", 0.0, 600),
                t.names,
            ));
        }
        if wm > 0.0 && !r.moved.is_empty() {
            let ink = match r.won.cmp(&0) {
                Ordering::Greater => up.as_str(),
                Ordering::Less => down.as_str(),
                Ordering::Equal => &k.text,
            };
            if r.won != 0 {
                let (m, tip) = (MARK / 2.0, if r.won > 0 { -1.0 } else { 1.0 });
                let shape = [
                    (x_moves, y - tip * 3.5),
                    (x_moves + MARK, y - tip * 3.5),
                    (x_moves + m, y + tip * 4.0),
                ];
                out.prims.push(poly(&shape, ink, 1.0));
            }
            out.prims.push(text_w(
                x_moves + MARK + 4.0,
                y,
                r.moved.clone(),
                small,
                ink,
                "start",
                0.0,
                600,
            ));
        }
        let value = room::name(&r.value, vs, wv / fv);
        if !value.is_empty() {
            let p = dressed(text_w(x_value, y, value, vs, &k.label, "end", 0.0, 700), t.values);
            out.prims.push(valued(input, o, r.row, p));
        }
        if wg > 0.0 && !r.gap.is_empty() {
            out.prims
                .push(text_w(end, y, r.gap.clone(), small, &k.text, "end", 0.0, 400));
        }
        let with: Vec<usize> = (mark + 1..out.prims.len()).collect();
        let mut extra = json!({"with": with, "part": "card", "field": -1, "item": r.item, "rank": r.rank});
        if let Some(b) = at(&was, r.row) {
            extra["was"] = json!(b);
        }
        out.hit_at(r.row as i64, mark, extra);
    }
    if vis < n {
        let s = Scroll {
            unit: "cards",
            across: false,
            first: from,
            shown: vis,
            count: n,
            per: 1,
            step: rh + gap,
            area: [0.0, y0, w, room],
            bar: [w - BAR, y0, BAR, room],
            thumb: [0.0; 2],
            start: 0,
            reversed: false,
        };
        scroll_bar(out, k, s);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn equals_share_a_rank_and_a_missing_value_has_none() {
        let v = [Some(5.0), None, Some(9.0), Some(5.0), Some(1.0)];
        assert_eq!(ranks(&v, false), [Some(2), None, Some(1), Some(2), Some(4)]);
        assert_eq!(ranks(&v, true), [Some(2), None, Some(4), Some(2), Some(1)]);
    }
}
