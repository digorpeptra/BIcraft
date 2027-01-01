//! BIcraft Waterfall+ (docs/formats/waterfall-gauge.md "Waterfall+"): a running total drawn step by
//! step, each step a bar floating from the total before it to the total after it, with subtotal
//! bars (after each group of the group role, after a row whose subtotal flag is set, or after
//! every N steps) and a final total; upright, lying, or lying as an income statement (every name
//! whole, totals in a neutral colour, no scale), and by default lying only when the names would
//! not all stand whole under the bars; steps coloured by sign, by category or by a rule; connectors between bars; value and percent labels; a target drawn as a marker
//! across the final bar with the variance of the total from it. Several measures in the value
//! role become the steps themselves (each measure's total over the rows), or, broken down, a
//! step for each category of each measure with a subtotal after each measure. Drawn with
//! BIcraft's look (docs/formats/visual-look.md). The Rust twin of
//! `crates/engine/src/chart_pack/waterfall.ts`.

use serde_json::{Value, json};

use super::{
    GRID_STYLES, Out, PAD, axis_ink, cell_label, cell_num, cell_text, compact, est, fit, grid_line,
    highlighted, lang_of, legend, legend_aside, legend_foot, legend_place, legend_row, legend_title, line,
    link_ink, look_of, opt_bool, opt_color, opt_enum, opt_num, opt_num_or_none, options_of, outlined,
    plot_back, rows_of, styled_line, text, text_in, two_lines,
};
use crate::cuts::{Cuts, unread};
use crate::data::{Ctx, Dataset};
use crate::inks::Ink;
use crate::legends::Key;
use crate::look::{Look, dim, mix, part, text_w};
use crate::named::Named;
use crate::own_hits::{Target, num_text, role_col, tip_line, word};
use crate::room;
use crate::spec::{
    Prim, TextOpts, domain, dressed, fmt_auto, fmt_fixed, local_num, r2, tick_decimals, unit_text,
};
use crate::visual_words;

/// Most rows read.
pub use crate::cuts::MAX_ROWS;
/// Most bars drawn (steps, subtotals and the total); the steps past them are one step, Other.
pub const MAX_STEPS: usize = 200;
/// The least width of a bar's place: past those it leaves room for, the steps are one, Other.
const LEAST: f64 = 2.5;
/// The thickest bar of a statement, whose rows are lines of text.
const THICKEST: f64 = 34.0;
/// How the bars stand (`auto`: upright while every name is whole under its bar).
const ORIENTATIONS: &[&str] = &["auto", "vertical", "horizontal", "statement"];
/// The narrowest visual that lies down by itself, and the share of a lying one its names may take.
const NARROW: f64 = 160.0;
const NAMES: f64 = 0.4;
/// The narrowest lying one with two figures side by side, and the width names leave to the bars.
const ROOMY: f64 = 240.0;
const BARS: f64 = 80.0;
/// Most measures in the value role.
pub const MAX_MEASURES: usize = 8;
/// Values beyond this size are not read (they would make the scale meaningless).
pub const MAX_ABS: f64 = 1e15;
/// The cells before the measures: category, group, subtotal flag, target.
pub const FIRST_MEASURE: usize = 4;
pub const INCREASE: &str = "#1F9D55";
pub const DECREASE: &str = "#D64545";
pub const RULE_ABOVE: &str = "#1C8FCC";
pub const RULE_BELOW: &str = "#BF8700";

/// One bar: a step (`step`), a subtotal (`sub`) or the total (`total`).
struct Item {
    kind: &'static str,
    label: String,
    /// A step's change, a subtotal's or the total's value.
    value: f64,
    start: f64,
    end: f64,
    /// The row of a step (-1: none, several measures or a total).
    row: i64,
    measure: usize,
    /// The step's index among the steps (its colour by category).
    index: usize,
    /// The highlighted part of a step's change (`None`: none).
    hl: Option<f64>,
    /// The step that adds up those past the last place.
    other: bool,
}

/// A finite number of moderate size.
pub(crate) fn num_of(v: Option<&Value>) -> Option<f64> {
    cell_num(v).filter(|n| n.abs() <= MAX_ABS)
}

/// A number written with a column's whole format string (`f`: scaling commas, quoted and escaped
/// text, sections, as the runtime's `formatNumber` reads them; [`super::gauge::full_format`]), or
/// as BIcraft writes numbers without one. A format `FORMAT` refuses keeps the digits and the
/// currency, a negative value under a one-section format the sign before the formatted size
/// (`-$40.00`), as the runtime's `formatNumber` writes it.
pub(crate) fn fmt_num(v: f64, f: &str, lang: &str) -> String {
    let g: String = f.chars().take(200).collect();
    if g.trim().is_empty() {
        return local_num(&fmt_auto(v), lang);
    }
    let loc = crate::fmt::Locale::new(visual_words::culture_of(lang).name);
    if let Some(s) = super::gauge::full_format(v, &g, &loc) {
        return s;
    }
    if v < 0.0 && !g.contains(';') {
        return format!("-{}", fmt_num(-v, &g, lang));
    }
    let col = crate::fmt::ColFmt {
        fmt: g,
        kind: "measure".into(),
        data_type: "double".into(),
    };
    crate::fmt::fmt_val(v, Some(&col), &loc, false)
}

/// `s` with a plus sign when `v` is above zero and the text has no sign of its own.
pub(crate) fn signed(v: f64, s: String) -> String {
    if v > 0.0 && !s.is_empty() && !s.starts_with('+') && !s.starts_with('-') {
        format!("+{s}")
    } else {
        s
    }
}

/// A change as a signed percentage with one decimal.
pub(crate) fn pct_text(p: f64, lang: &str) -> String {
    let s = local_num(&fmt_fixed(p * 100.0, 1), lang);
    signed(p, visual_words::percent(&s, lang))
}

/// A value axis tick with `d` decimals, its digits grouped and its decimals marked by the
/// culture: `1,000.5` in English, `1 000,5` in French (a no-break space, as the runtime's
/// `formatNumber` groups them).
pub(crate) fn tick_text(t: f64, d: u32, lang: &str) -> String {
    local_num(&fmt_fixed(t, d), lang)
}

/// Whether a subtotal flag cell is set: true, a number other than 0, or a text other than "",
/// "0", "false", "no", "non".
pub(crate) fn flag_set(v: Option<&Value>) -> bool {
    match v {
        Some(Value::Bool(b)) => *b,
        Some(Value::Number(n)) => n.as_f64().is_some_and(|x| x.is_finite() && x != 0.0),
        Some(Value::String(s)) => {
            let t = s.trim().to_lowercase();
            !matches!(t.as_str(), "" | "0" | "false" | "no" | "non")
        }
        _ => false,
    }
}

pub(crate) fn format_at(input: &Value, k: usize) -> String {
    input
        .get("formats")
        .and_then(|l| l.get(k))
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string()
}

/// The highlighted part of measure `m` of row `i` (`None`: not highlighted).
fn hl_at(input: &Value, i: usize, m: usize) -> Option<f64> {
    if !highlighted(input) {
        return None;
    }
    num_of(input.get("highlights")?.get(i)?.as_array()?.get(m))
}

/// `items` within `most` bars: the steps past them become one, Other, so that the total stays the
/// total of them all; how many steps it stands for (0: every step has its bar).
fn grouped(items: &mut Vec<Item>, most: usize, lang: &str) -> usize {
    if items.len() <= most {
        return 0;
    }
    let rest = items.split_off(most.saturating_sub(1));
    let steps: Vec<&Item> = rest.iter().filter(|i| i.kind == "step").collect();
    let (Some(first), Some(last)) = (steps.first(), steps.last()) else {
        return 0;
    };
    let hs: Vec<f64> = steps.iter().filter_map(|i| i.hl).collect();
    let mut value = 0.0;
    for i in &steps {
        value += i.value;
    }
    let mut part = 0.0;
    for h in &hs {
        part += h;
    }
    items.push(Item {
        kind: "step",
        label: visual_words::word(lang, "Other").into(),
        value,
        start: first.start,
        end: last.end,
        row: -1,
        measure: 0,
        index: first.index,
        hl: (!hs.is_empty()).then_some(part),
        other: true,
    });
    steps.len()
}

/// The steps, subtotals and total of the input. Without every row (the input's `unread`) there is
/// no total: it would be the total of a part.
fn items_of(input: &Value, o: &Value, lang: &str, most: usize, cuts: &mut Cuts) -> Vec<Item> {
    let rows = rows_of(input, MAX_ROWS);
    let mut nm = 0usize;
    for r in &rows {
        nm = nm.max(r.len().saturating_sub(FIRST_MEASURE).min(MAX_MEASURES));
    }
    let names: Vec<String> = (0..nm)
        .map(|m| {
            input
                .get("names")
                .and_then(|l| l.get(m))
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string()
        })
        .collect();
    let every = opt_num(o, "subtotalEvery", 0.0, 100.0, 0.0).floor() as usize;
    let sub_name = visual_words::word(lang, "Subtotal");
    let mut items: Vec<Item> = Vec::new();
    let mut run = 0.0;
    let mut steps = 0usize;
    let sub = |items: &mut Vec<Item>, label: String, run: f64| {
        if items.last().is_some_and(|l| l.kind == "step") {
            items.push(Item {
                kind: "sub",
                label,
                value: run,
                start: 0.0,
                end: run,
                row: -1,
                measure: 0,
                index: usize::MAX,
                hl: None,
                other: false,
            });
        }
    };
    let mut step = |items: &mut Vec<Item>, run: &mut f64, label: String, v: f64, row: i64, m: usize, hl| {
        items.push(Item {
            kind: "step",
            label,
            value: v,
            start: *run,
            end: *run + v,
            row,
            measure: m,
            index: steps,
            hl,
            other: false,
        });
        *run += v;
        steps += 1;
        steps
    };
    if nm == 1 {
        let mut group: Option<String> = None;
        let mut group_label = String::new();
        for (i, r) in rows.iter().enumerate() {
            let Some(v) = num_of(r.get(FIRST_MEASURE)) else {
                continue;
            };
            let g = cell_text(r.get(1));
            if group.as_ref().is_some_and(|x| *x != g) {
                sub(&mut items, group_label.clone(), run);
            }
            let n = step(
                &mut items,
                &mut run,
                cell_label(input, 0, r.first()),
                v,
                i as i64,
                0,
                hl_at(input, i, 0),
            );
            group = Some(g);
            group_label = cell_label(input, 1, r.get(1));
            if flag_set(r.get(2)) || (every > 0 && n.is_multiple_of(every)) {
                sub(&mut items, sub_name.to_string(), run);
            }
        }
    } else if nm > 1 && opt_bool(o, "breakdown", false) {
        // each measure broken down by category: a step per row, a subtotal after each measure
        // named after it
        for (m, name) in names.iter().enumerate() {
            for (i, r) in rows.iter().enumerate() {
                let Some(v) = num_of(r.get(FIRST_MEASURE + m)) else {
                    continue;
                };
                let n = step(
                    &mut items,
                    &mut run,
                    cell_label(input, 0, r.first()),
                    v,
                    i as i64,
                    m,
                    hl_at(input, i, m),
                );
                if every > 0 && n.is_multiple_of(every) {
                    sub(&mut items, sub_name.to_string(), run);
                }
            }
            let label = if name.is_empty() { sub_name } else { name.as_str() };
            sub(&mut items, label.to_string(), run);
        }
    } else if nm > 1 {
        for (m, name) in names.iter().enumerate() {
            let (mut sum, mut any, mut hs, mut lit) = (0.0, false, 0.0, false);
            for (i, r) in rows.iter().enumerate() {
                if let Some(v) = num_of(r.get(FIRST_MEASURE + m)) {
                    sum += v;
                    any = true;
                }
                if let Some(h) = hl_at(input, i, m) {
                    hs += h;
                    lit = true;
                }
            }
            if !any {
                continue;
            }
            let n = step(&mut items, &mut run, name.clone(), sum, -1, m, lit.then_some(hs));
            if every > 0 && n.is_multiple_of(every) {
                sub(&mut items, sub_name.to_string(), run);
            }
        }
    }
    let large = rows
        .iter()
        .flat_map(|r| r.iter().skip(FIRST_MEASURE - 1).take(nm + 1))
        .filter(|v| cell_num(Some(v)).is_some_and(|n| n.abs() > MAX_ABS))
        .count();
    let total = steps > 0 && opt_bool(o, "showTotal", true) && unread(input, MAX_ROWS).is_none();
    if total && items.last().is_some_and(|l| l.kind == "sub") {
        items.pop();
    }
    let most = if total { most - 1 } else { most };
    cuts.add("Steps grouped as Other: {0}", grouped(&mut items, most, lang));
    cuts.add("Values too large to draw: {0}", large);
    cuts.sums(input, rows.len() > 1);
    if total {
        items.push(Item {
            kind: "total",
            label: visual_words::word(lang, "Total").into(),
            value: run,
            start: 0.0,
            end: run,
            row: -1,
            measure: 0,
            index: usize::MAX,
            hl: None,
            other: false,
        });
    }
    items
}

/// Whether a measure gives the steps their colour.
fn ruled(input: &Value) -> bool {
    input
        .get("fills")
        .and_then(Value::as_object)
        .is_some_and(|f| f.keys().any(|k| k.starts_with("colors.")))
}

/// The fill of an item (a step's colour by sign from a measure, row by row, when one is bound).
fn fill_of(input: &Value, k: &Look, o: &Value, it: &Item, statement: bool, by_name: &Named) -> String {
    // a statement keeps the colours for what goes up and down
    let own = if statement {
        mix(&k.label, &k.surface, 0.42)
    } else {
        k.color(if k.staged() { 2 } else { 0 })
    };
    let total = opt_color(o, "totalFill", &own);
    match it.kind {
        "total" => return total,
        "sub" if statement => return opt_color(o, "subtotalFill", &total),
        "sub" => return opt_color(o, "subtotalFill", &mix(&total, "#FFFFFF", 0.35)),
        _ => {}
    }
    // a step named has its colour however the others are coloured, but where a measure gives each its own
    let own = by_name.ink(&it.label, String::new());
    if !own.is_empty() && !ruled(input) {
        return own;
    }
    match o.get("colorBy").and_then(Value::as_str) {
        Some("category") => k.color(it.index),
        Some("rule") => {
            let t = opt_num(o, "ruleValue", -MAX_ABS, MAX_ABS, 0.0);
            if it.value >= t {
                opt_color(o, "ruleAbove", RULE_ABOVE)
            } else {
                opt_color(o, "ruleBelow", RULE_BELOW)
            }
        }
        _ => {
            let key = if it.value >= 0.0 {
                "colors.increase"
            } else {
                "colors.decrease"
            };
            if let Some(c) = super::fill_at(input, key, it.row) {
                c
            } else if it.value >= 0.0 {
                opt_color(
                    o,
                    "increaseFill",
                    &if k.staged() {
                        k.color(0)
                    } else {
                        crate::identity::seen(k, INCREASE)
                    },
                )
            } else {
                opt_color(
                    o,
                    "decreaseFill",
                    &if k.staged() {
                        k.color(1)
                    } else {
                        crate::identity::seen(k, DECREASE)
                    },
                )
            }
        }
    }
}

/// The Data labels card's background (`labelBackground`, `labelBackgroundColor`, white by
/// default, `labelBackgroundTransparency` in percent), when it is on: (colour, opacity).
fn label_back(o: &Value) -> Option<(String, f64)> {
    opt_bool(o, "labelBackground", false).then(|| {
        (
            opt_color(o, "labelBackgroundColor", "#FFFFFF"),
            r2(1.0 - opt_num(o, "labelBackgroundTransparency", 0.0, 100.0, 0.0) / 100.0),
        )
    })
}

/// Puts the label background `back` behind the value label at `at`: a box 8 px beyond its
/// estimated width and 3 px above and below it, its corners rounded 3 px, as BIcraft draws a
/// label background on Power BI's own charts.
fn back_label(prims: &mut Vec<Prim>, at: usize, back: &(String, f64)) {
    let Some(Prim::Text {
        x,
        y,
        text: s,
        size,
        anchor,
        ..
    }) = prims.get(at)
    else {
        return;
    };
    let w = est(s, *size) + 16.0;
    let h = size + 6.0;
    let x0 = match *anchor {
        "start" => x - 8.0,
        "end" => x - w + 8.0,
        _ => x - w / 2.0,
    };
    let mut chip = super::rect(x0, y - h / 2.0, w, h, &back.0, back.1);
    if let Prim::Rect { deco, .. } = &mut chip {
        deco.rx = 3.0;
        deco.role = "pill";
    }
    prims.insert(at, chip);
}

/// What tells a fall from a rise in high contrast: it is hatched, a rise and a total are plain.
fn told(it: &Item) -> Ink {
    if it.kind == "step" && it.value < 0.0 {
        Ink::Hatch(1)
    } else {
        Ink::Plain
    }
}

/// What an item's label says.
#[derive(Default)]
struct Said {
    /// The value and the percentage, each where the label mode (`value`, `percent`, `both`,
    /// `none`) asks for it.
    value: String,
    share: String,
}

impl Said {
    /// Both on one line.
    fn line(&self) -> String {
        if self.value.is_empty() || self.share.is_empty() {
            format!("{}{}", self.value, self.share)
        } else {
            format!("{} ({})", self.value, self.share)
        }
    }
}

fn label_of(input: &Value, it: &Item, mode: &str, lang: &str, t: &TextOpts, max_abs: f64) -> Said {
    if mode == "none" {
        return Said::default();
    }
    let k = FIRST_MEASURE + it.measure;
    let own = usize::try_from(it.row)
        .ok()
        .and_then(|r| super::own_format(input, k, r));
    let f = own.map_or_else(|| format_at(input, k), str::to_string);
    // the Data labels card's display units and decimals, when set, over the field's format
    let num = unit_text(t, it.value, max_abs, lang, fmt_num(it.value, &f, lang));
    let mut value = if it.kind == "step" {
        signed(it.value, num)
    } else {
        num
    };
    let mut share = String::new();
    if mode != "value" && it.kind == "step" && it.start != 0.0 {
        share = pct_text(it.value / it.start.abs(), lang);
        if mode == "percent" {
            value.clear();
        }
    }
    Said { value, share }
}

/// Whether the names stand whole under upright bars `slot` wide, and the labels of two figures
/// over them.
fn stands(items: &[Item], said: &[Said], t: &TextOpts, named: bool, slot: f64, w: f64, size: f64) -> bool {
    let mut names = room::Names::new(items.iter().map(|i| i.label.as_str()), t.set.size, slot, w);
    items.iter().zip(said).enumerate().all(|(i, (it, s))| {
        let cx = w - PAD - slot * (items.len() as f64 - i as f64 - 0.5);
        let whole =
            !named || it.label.is_empty() || names.at(i, cx, &it.label).is_some_and(|(_, n)| n == it.label);
        whole && (s.value.is_empty() || s.share.is_empty() || est(&s.line(), size) <= slot + 6.0)
    })
}

/// A field's name as an axis title takes it (its first 80 characters; empty when not a text).
fn title_text(v: Option<&Value>) -> String {
    v.and_then(Value::as_str)
        .map(|s| s.chars().take(80).collect())
        .unwrap_or_default()
}

/// The value axis title: the measures' names, joined by commas.
fn measure_title(input: &Value) -> String {
    let names = input.get("names").and_then(Value::as_array);
    let list: Vec<String> = names
        .into_iter()
        .flatten()
        .take(MAX_MEASURES)
        .map(|n| title_text(Some(n)))
        .filter(|s| !s.is_empty())
        .collect();
    list.join(", ")
}

fn item_hit(i: usize, it: &Item) -> Value {
    let mut hit = json!({"item": i, "kind": it.kind, "label": it.label, "value": it.value,
           "start": it.start, "end": it.end, "measure": it.measure});
    if it.other {
        hit["other"] = json!(true);
    }
    hit
}

/// The legend's items where a colour tells a rise from a fall (not one by category or by rule, nor
/// set by a measure row by row): the kinds of bar there are, their colours and what tells them apart in
/// high contrast.
fn legend_items(
    input: &Value,
    k: &Look,
    o: &Value,
    items: &[Item],
    lang: &str,
    statement: bool,
) -> (Vec<String>, Vec<String>, Vec<Ink>) {
    let mut out = (Vec::new(), Vec::new(), Vec::new());
    let by = o.get("colorBy").and_then(Value::as_str);
    if matches!(by, Some("category" | "rule")) || ruled(input) {
        return out;
    }
    let step = |i: &&Item| i.kind == "step";
    let kinds = [
        (
            "Increase",
            Ink::Hatch(0),
            items.iter().find(|i| step(i) && i.value >= 0.0),
        ),
        (
            "Decrease",
            Ink::Hatch(1),
            items.iter().find(|i| step(i) && i.value < 0.0),
        ),
        ("Total", Ink::Hatch(0), items.iter().rfind(|i| !step(i))),
    ];
    for (name, ink, item) in kinds {
        if let Some(it) = item {
            out.0.push(visual_words::word(lang, name).to_string());
            // (the colour of the kind, not that of a step with one of its own)
            out.1.push(fill_of(input, k, o, it, statement, &Named::default()));
            out.2.push(ink);
        }
    }
    out
}

/// Lays out `{rows: [[category, group, subtotal, target, value…]], names, categoryName, formats,
/// options}` in a `w`×`h` visual.
pub fn layout(input: &Value, w: f64, h: f64) -> Out {
    let o = options_of(input);
    let k = look_of(input);
    let lang = lang_of(input);
    let mut out = Out::default();
    let tl = text_in(
        input,
        "labels",
        opt_num(o, "fontSize", 8.0, 20.0, k.value),
        &k.label,
    );
    let tcat = text_in(input, "x", k.tick, &k.text);
    let size = tl.set.size;
    let orientation = opt_enum(
        o,
        "orientation",
        ORIENTATIONS,
        if k.earlier { "vertical" } else { "auto" },
    );
    let statement = orientation == "statement";
    let mut horizontal = statement || orientation == "horizontal";
    // as many bars as the plot has the room to tell apart, a statement's rows as many as it has
    // the room to name
    let along = if horizontal { h - 48.0 } else { w - 60.0 };
    let line_h = tcat.set.size.max(size) + 4.0;
    let (least, fewest) = if statement { (line_h, 3.0) } else { (LEAST, 8.0) };
    let most = ((along / least).max(fewest) as usize).min(MAX_STEPS);
    let items = items_of(input, o, lang, most, &mut out.cuts);
    let k = match o.get("colorBy").and_then(Value::as_str) {
        Some("category") => k.led_by(
            items
                .iter()
                .filter(|i| i.kind == "step")
                .map(|i| i.label.as_str()),
        ),
        _ => k.led_by(["Increase", "Decrease", "Total"].map(|w| visual_words::word(lang, w))),
    };
    let by_name = Named::of(&k);
    let Some(last) = items.last() else {
        out.cuts.nothing(false);
        return out;
    };
    let mut target = 0.0;
    let mut has_target = false;
    for r in rows_of(input, MAX_ROWS) {
        if let Some(t) = num_of(r.get(3)) {
            target += t;
            has_target = true;
        }
    }
    // a target stands across the total: neither is drawn of a part of the rows
    has_target = has_target && unread(input, MAX_ROWS).is_none();
    let tval = text_in(input, "y", k.tick, &k.text);
    // (a statement's figures stand beside its bars: it has a scale when one is asked for)
    let (show_x, show_y) = (tcat.shown(true), tval.shown(!statement));
    // the axis titles, drawn when their card's Title switch is on: the category field's name and
    // the measures' names
    let tcat_title = text_in(input, "xTitle", k.tick, &k.text);
    let tval_title = text_in(input, "yTitle", k.tick, &k.text);
    let cat_title = if tcat_title.shown(false) && room::titled(h) {
        title_text(input.get("categoryName"))
    } else {
        String::new()
    };
    let val_title = if tval_title.shown(false) && room::titled(h) {
        measure_title(input)
    } else {
        String::new()
    };
    let mode_set = o
        .get("labelMode")
        .and_then(Value::as_str)
        .filter(|m| matches!(*m, "percent" | "both" | "none"))
        .unwrap_or("value");
    // the Data labels switch: off draws none, on draws the values when the mode is none
    let mode = if !tl.shown(mode_set != "none") {
        "none"
    } else if mode_set == "none" {
        "value"
    } else {
        mode_set
    };
    let connectors = opt_bool(o, "showConnectors", true);
    let back = label_back(o);
    let lit = highlighted(input);
    let mut levels: Vec<f64> = Vec::new();
    for it in &items {
        levels.push(it.start);
        levels.push(it.end);
    }
    if has_target {
        levels.push(target);
    }
    let dom = domain(
        &levels,
        true,
        opt_num_or_none(o, "yStart"),
        opt_num_or_none(o, "yEnd"),
        5.0,
    );
    let span = if dom.hi - dom.lo > 0.0 {
        dom.hi - dom.lo
    } else {
        1.0
    };
    let dec = tick_decimals(dom.step);
    let max_abs = dom.lo.abs().max(dom.hi.abs());
    let ticks: Vec<String> = dom
        .ticks
        .iter()
        .map(|t| unit_text(&tval, *t, max_abs, lang, tick_text(*t, dec, lang)))
        .collect();
    let mut labels: Vec<Said> = items
        .iter()
        .map(|it| label_of(input, it, mode, lang, &tl, max_abs))
        .collect();
    let n = items.len();
    let mut gutter: f64 = 0.0;
    for t in ticks.iter().filter(|_| show_y) {
        gutter = gutter.max(est(t, tval.set.size));
    }
    k.push_card(&mut out.prims, w, h);
    let fin = last.end;
    // the variance of the total from the target, in the header
    let mut header = String::new();
    if has_target {
        let f = format_at(input, FIRST_MEASURE);
        let diff = fin - target;
        header = signed(diff, fmt_num(diff, &f, lang));
        if target != 0.0 {
            header.push_str(&format!(" ({})", pct_text(diff / target.abs(), lang)));
        }
        header = visual_words::fill(lang, "vs target: {0}", &[&header]);
    }
    // the legend (an earlier version had none): what a rise, a fall and a total are coloured in (a
    // statement tells it by its signs, its names and its greys, and keeps the room for its rows)
    let tg = text_in(input, "legend", k.name, &k.label);
    let place = legend_place(input, "Top", w, h);
    let (names, colors, inks) = legend_items(input, &k, o, &items, lang, statement);
    let title = legend_title(input, 0);
    let listed = !k.earlier && !names.is_empty() && !place.is_empty() && tg.shown(!statement);
    let ink = |i: usize| inks.get(i).copied().unwrap_or(Ink::Hatch(0));
    let side = if listed {
        legend_aside(
            &mut out,
            input,
            &k,
            place,
            &title,
            &names,
            &colors,
            (w, h),
            &tg,
            Key::Bar,
            &ink,
        )
    } else {
        0.0
    };
    let w = w - side;
    let row = if listed && side == 0.0 {
        legend_row(&k, &tg)
    } else {
        0.0
    };
    let below = place == "Bottom";
    if row > 0.0 {
        let y = if below { legend_foot(&k, &tg, h) } else { PAD + 4.0 };
        let right = w - PAD;
        legend(
            &mut out,
            input,
            &k,
            &title,
            &names,
            &colors,
            PAD,
            y,
            right,
            &tg,
            Key::Bar,
            &ink,
        );
    }
    let h = h - if below { row } else { 0.0 };
    let head = PAD + if below { 0.0 } else { row };
    let mut top = head + if header.is_empty() { 0.0 } else { k.name + 8.0 };
    if !header.is_empty() {
        let s = fit(&header, k.name, w - 2.0 * PAD);
        if !s.is_empty() {
            out.hit(
                -1,
                json!({"kind": "variance", "value": fin - target, "total": fin, "target": target}),
            );
            let ink = opt_color(o, "varianceColor", &k.label);
            out.prims
                .push(text(w - PAD, head + k.name / 2.0 + 1.0, s, k.name, &ink, "end"));
        }
    }
    // left to itself it lies down when a name would be cut or left out under its bar, if each
    // has a row of its own then
    if orientation == "auto" {
        let slot = (w - 2.0 * PAD - gutter - 6.0) / n as f64;
        // (the room the drawing itself takes, its axis titles included)
        let titled =
            if cat_title.is_empty() { 0.0 } else { 16.0 } + if val_title.is_empty() { 0.0 } else { 14.0 };
        let rows = h - PAD - top - 8.0 - tval.set.size - titled;
        horizontal = w >= NARROW
            && rows / n as f64 >= line_h - 2.0
            && !stands(&items, &labels, &tcat, show_x, slot, w, size);
    }
    // the title of the axis along the side (the value axis upright, the categories lying) on a
    // row of its own above the plot, the other one's centred under the axis's labels
    let (up_title, up_t, down_title, down_t) = if horizontal {
        (&cat_title, &tcat_title, &val_title, &tval_title)
    } else {
        (&val_title, &tval_title, &cat_title, &tcat_title)
    };
    if !up_title.is_empty() {
        let grow = (up_t.set.size - k.tick).max(0.0);
        let s = fit(up_title, up_t.set.size, w - 2.0 * PAD);
        if !s.is_empty() {
            out.prims.push(dressed(
                text(PAD, top + 6.0 + grow / 2.0, s, up_t.set.size, &k.text, "start"),
                up_t,
            ));
        }
        top += 16.0 + grow;
    }
    let down_row = if down_title.is_empty() {
        0.0
    } else {
        14.0 + (down_t.set.size - k.tick).max(0.0)
    };
    let down_text = |prims: &mut Vec<crate::spec::Prim>, x0: f64, x1: f64| {
        let s = if down_title.is_empty() {
            String::new()
        } else {
            fit(down_title, down_t.set.size, x1 - x0)
        };
        if !s.is_empty() {
            prims.push(dressed(
                text(
                    (x0 + x1) / 2.0,
                    h - PAD - down_row / 2.0,
                    s,
                    down_t.set.size,
                    &k.text,
                    "middle",
                ),
                down_t,
            ));
        }
    };
    let pills = if k.pills { 10.0 } else { 0.0 };
    let lw = |s: &str| est(s, size) + pills;
    let target_fill = opt_color(o, "targetFill", &k.label);
    let target_w = opt_num(o, "targetWidth", 1.0, 10.0, k.target_width());
    let target_style = opt_enum(o, "targetStyle", GRID_STYLES, "solid");
    let connector = opt_color(o, "connectorColor", &link_ink(&k));
    let axis = axis_ink(o, &k);
    // a bar's share of its slot (`barWidth`, in percent)
    let bar_share = opt_num(o, "barWidth", 10.0, 100.0, if k.minimal() { 60.0 } else { 68.0 }) / 100.0;
    if !horizontal {
        let x0 = PAD + gutter + 6.0;
        let x1 = w - PAD;
        let y1 = h - PAD - if show_x { tcat.set.size } else { 0.0 } - 6.0 - down_row;
        // in a low place the bars come before their labels
        let mode = if y1 - top - size - 8.0 < 24.0 {
            "none"
        } else {
            mode
        };
        let pw = x1 - x0;
        // a value and its percentage too wide for a bar's place on one line take two
        let slot = pw / n as f64;
        let lw = |s: &Said| lw(&s.line());
        let stacked = |s: &Said| {
            !k.earlier
                && !s.share.is_empty()
                && !s.value.is_empty()
                && lw(s) > slot + 6.0
                && y1 - top - 2.0 * size >= 48.0
        };
        let more = if labels.iter().any(stacked) {
            size + 1.0 + pills * 0.6
        } else {
            0.0
        };
        let y0 = top + if mode == "none" { 4.0 } else { size + 8.0 + more };
        let ph = y1 - y0;
        if !(pw >= 20.0 && ph >= 20.0) {
            return out;
        }
        down_text(&mut out.prims, x0, x1);
        let y_of = |v: f64| y1 - ((v - dom.lo) / span) * ph;
        out.chart = Some([x0, y0, pw, ph]);
        plot_back(&mut out.prims, o, x0, y0, pw, ph);
        let every = room::ticks(&dom, ph, tval.set.size);
        for (i, (t, s)) in dom.ticks.iter().zip(&ticks).enumerate() {
            let y = y_of(*t);
            grid_line(&mut out.prims, o, &k, x0, y, x1, y);
            if show_y && i % every == 0 {
                out.prims.push(dressed(
                    text(x0 - 4.0, y, s.clone(), tval.set.size, &k.text, "end"),
                    &tval,
                ));
            }
        }
        let bw = slot * bar_share;
        // a value too wide for its slot is written short (`9.9bn`) when its format only groups
        for (it, s) in items.iter().zip(&mut labels).filter(|_| mode == "value") {
            let f = format_at(input, FIRST_MEASURE + it.measure);
            if lw(s) > slot && f.chars().all(|c| matches!(c, '#' | ',' | '0' | '.')) {
                let short = compact(it.value, None, lang);
                s.value = if it.kind == "step" {
                    signed(it.value, short)
                } else {
                    short
                };
            }
        }
        let mut names = room::Names::new(items.iter().map(|i| i.label.as_str()), tcat.set.size, slot, w);
        // the places of the labels drawn: one that would lie over another is left out
        let mut placed: Vec<[f64; 4]> = Vec::new();
        for (i, (it, s)) in items.iter().zip(&labels).enumerate() {
            let cx = x0 + slot * (i as f64 + 0.5);
            let a = y_of(it.start);
            let b = y_of(it.end);
            let y = a.min(b);
            let bh = (a - b).abs().max(1.0);
            let fill = fill_of(input, &k, o, it, statement, &by_name);
            // its free end rounded: the top of a rise, the foot of a fall
            let sq = if k.earlier && it.kind == "step" {
                ""
            } else if it.value >= 0.0 {
                "b"
            } else {
                "t"
            };
            out.hit(it.row, item_hit(i, it));
            let mark = outlined(k.bar(cx - bw / 2.0, y, bw, bh, &fill, sq), o, &k);
            let step = it.kind == "step";
            out.prims.push(if lit && step {
                dim(mark).inked(Ink::Empty)
            } else {
                mark.inked(told(it))
            });
            if let Some(hv) = part(it.value, it.hl.filter(|_| lit && step)) {
                let c = y_of(it.start + hv);
                out.hit(it.row, item_hit(i, it));
                out.prims.push(
                    outlined(
                        k.bar(cx - bw / 2.0, a.min(c), bw, (a - c).abs().max(1.0), &fill, sq),
                        o,
                        &k,
                    )
                    .inked(told(it)),
                );
            }
            if connectors && i + 1 < n {
                let ly = y_of(it.end);
                out.prims
                    .push(line(cx + bw / 2.0, ly, cx + slot - bw / 2.0, ly, &connector, 1.0));
            }
            // the lines of the label, the nearest to its bar first
            let two = stacked(s);
            let lines = match () {
                () if two && it.value >= 0.0 => vec![s.share.clone(), s.value.clone()],
                () if two => vec![s.value.clone(), s.share.clone()],
                () => vec![s.line()],
            };
            let wide = lines.iter().map(|s| est(s, size) + pills).fold(0.0, f64::max);
            let high = if two { more } else { 0.0 };
            // a fall's label is under its bar, over it when it would reach the names
            let up = it.value >= 0.0 || y + bh + 7.0 + high + size / 2.0 > y1 + 4.0;
            let (half, ly) = (wide / 2.0, if up { y - 7.0 - high } else { y + bh + 7.0 });
            let place = [
                cx - half - 1.0,
                ly - size / 2.0,
                cx + half + 1.0,
                ly + high + size / 2.0,
            ];
            let clear = place[0] >= -1.0
                && place[2] <= w + 1.0
                && !placed.iter().any(|b| super::scatter::meets(b, &place));
            if mode != "none" && wide > pills && wide <= slot + 6.0 && clear {
                placed.push(place);
                for (l, s) in lines.into_iter().enumerate() {
                    let by = 7.0 + l as f64 * high;
                    let at = if up {
                        k.value_label(&mut out.prims, cx, y, s, 'n', by, size)
                    } else {
                        k.value_label(&mut out.prims, cx, y + bh, s, 's', by, size)
                    };
                    if let Some(q) = out.prims.get_mut(at) {
                        *q = dressed(q.clone(), &tl);
                    }
                    if let Some(bk) = &back {
                        back_label(&mut out.prims, at, bk);
                    }
                }
            }
            if let Some((x, name)) = names.at(i, cx, &it.label).filter(|_| show_x) {
                out.prims.push(dressed(
                    text(
                        x,
                        y1 + 4.0 + tcat.set.size / 2.0,
                        name,
                        tcat.set.size,
                        &k.text,
                        "middle",
                    ),
                    &tcat,
                ));
            }
            if has_target && i == n - 1 {
                let ty = y_of(target);
                out.hit(-1, json!({"kind": "target", "value": target, "total": fin}));
                styled_line(
                    &mut out.prims,
                    (cx - bw / 2.0 - 4.0, ty),
                    (cx + bw / 2.0 + 4.0, ty),
                    &target_fill,
                    target_w,
                    target_style,
                );
            }
        }
        let zy = y_of(0.0);
        out.prims.push(line(x0, zy, x1, zy, &axis, 1.0));
        return out;
    }
    // lying: the steps top to bottom, the values along x; the names have two fifths of the width,
    // on two lines when they need more
    let mut gutter: f64 = 0.0;
    for it in items.iter().filter(|_| show_x) {
        gutter = gutter.max(est(&it.label, tcat.set.size));
    }
    // a statement has its percentages in a column of their own
    let columned =
        statement && w >= ROOMY && labels.iter().any(|s| !s.share.is_empty() && !s.value.is_empty());
    let beside = |s: &Said| {
        if columned { s.value.clone() } else { s.line() }
    };
    let shares = if columned {
        labels.iter().map(|s| est(&s.share, size)).fold(0.0, f64::max) + 10.0
    } else {
        0.0
    };
    let mut right: f64 = 0.0;
    for s in &labels {
        right = right.max(lw(&beside(s)));
    }
    right = right.min(
        w * if mode == "both" && w >= ROOMY && !k.earlier {
            0.36
        } else {
            0.25
        },
    );
    // the names give way to the bars, down to three tenths of the width
    let left = w - 2.0 * PAD - 12.0 - shares - right - BARS;
    let most = if k.earlier { 0.3 } else { NAMES };
    gutter = gutter.min(left.min(w * most).max(w * 0.3));
    let edge = w - if columned { PAD + shares } else { 2.0 };
    let x0 = PAD + gutter + 6.0;
    let x1 = w - PAD - shares - if right > 0.0 { right + 6.0 } else { 0.0 };
    let y0 = top + 2.0;
    let y1 = h - PAD - if show_y { tval.set.size } else { 0.0 } - 6.0 - down_row;
    let pw = x1 - x0;
    let ph = y1 - y0;
    if !(pw >= 20.0 && ph >= 20.0) {
        return out;
    }
    down_text(&mut out.prims, x0, x1);
    let x_of = |v: f64| x0 + ((v - dom.lo) / span) * pw;
    out.chart = Some([x0, y0, pw, ph]);
    plot_back(&mut out.prims, o, x0, y0, pw, ph);
    let widest = ticks.iter().map(|s| est(s, tval.set.size)).fold(0.0, f64::max);
    let every = room::every(ticks.len(), dom.step / span * pw, widest + 6.0);
    for (i, (t, s)) in dom.ticks.iter().zip(&ticks).enumerate() {
        let x = x_of(*t);
        if !statement || opt_bool(o, "gridShow", false) {
            grid_line(&mut out.prims, o, &k, x, y0, x, y1);
        }
        let half = est(s, tval.set.size) / 2.0;
        if show_y && i % every == 0 {
            out.prims.push(dressed(
                text(
                    x.max(half).min(w - half),
                    y1 + 4.0 + tval.set.size / 2.0,
                    s.clone(),
                    tval.set.size,
                    &k.text,
                    "middle",
                ),
                &tval,
            ));
        }
    }
    let slot = ph / n as f64;
    let bh = (slot * bar_share).min(if statement { THICKEST } else { f64::INFINITY });
    for (i, (it, s)) in items.iter().zip(&labels).enumerate() {
        let cy = y0 + slot * (i as f64 + 0.5);
        let a = x_of(it.start);
        let b = x_of(it.end);
        let x = a.min(b);
        let bw = (a - b).abs().max(1.0);
        let fill = fill_of(input, &k, o, it, statement, &by_name);
        let sq = if k.earlier && it.kind == "step" {
            ""
        } else if it.value >= 0.0 {
            "l"
        } else {
            "r"
        };
        out.hit(it.row, item_hit(i, it));
        let mark = outlined(k.bar(x, cy - bh / 2.0, bw, bh, &fill, sq), o, &k);
        let step = it.kind == "step";
        out.prims.push(if lit && step {
            dim(mark).inked(Ink::Empty)
        } else {
            mark.inked(told(it))
        });
        if let Some(hv) = part(it.value, it.hl.filter(|_| lit && step)) {
            let c = x_of(it.start + hv);
            out.hit(it.row, item_hit(i, it));
            out.prims.push(
                outlined(
                    k.bar(a.min(c), cy - bh / 2.0, (a - c).abs().max(1.0), bh, &fill, sq),
                    o,
                    &k,
                )
                .inked(told(it)),
            );
        }
        if connectors && i + 1 < n {
            let lx = x_of(it.end);
            out.prims
                .push(line(lx, cy + bh / 2.0, lx, cy + slot - bh / 2.0, &connector, 1.0));
        }
        // a rise's label after its bar's end; a fall's before its bar, inside the plot so it
        // keeps clear of the category names, else after the bar's other end; a statement's all
        // after their bars. Without room for both figures, the value alone
        let after = |s: &str| x + bw + 4.0 + lw(s) <= edge;
        let before = |s: &str| !statement && it.value < 0.0 && x - 4.0 - lw(s) >= x0 + 2.0;
        let line = Some(beside(s))
            .filter(|l| s.value.is_empty() || k.earlier || after(l) || before(l))
            .unwrap_or_else(|| s.value.clone());
        if !line.is_empty() && slot >= size + 2.0 {
            let at = if before(&line) {
                Some(k.value_label(&mut out.prims, x, cy, line, 'w', 4.0, size))
            } else if after(&line) {
                Some(k.value_label(&mut out.prims, x + bw, cy, line, 'e', 4.0, size))
            } else {
                None
            };
            if let Some(q) = at.and_then(|at| out.prims.get_mut(at)) {
                *q = dressed(q.clone(), &tl);
            }
            if let (Some(at), Some(bk)) = (at, &back) {
                back_label(&mut out.prims, at, bk);
            }
            if columned && !s.share.is_empty() {
                out.prims.push(dressed(
                    text(w - PAD, cy, s.share.clone(), size, &k.text, "end"),
                    &tl,
                ));
            }
        }
        let names = if show_x && slot >= tcat.set.size {
            two_lines(&it.label, tcat.set.size, gutter + 2.0, k.since(slot, 0.0))
        } else {
            Vec::new()
        };
        let lines = names.len() as f64;
        for (l, name) in names.into_iter().enumerate() {
            let ny = cy + (l as f64 - (lines - 1.0) / 2.0) * (tcat.set.size + 1.0);
            // a statement's totals stand out by their names too
            let (ink, weight) = if statement && it.kind != "step" {
                (k.label, 600)
            } else {
                (k.text, 400)
            };
            out.prims.push(dressed(
                text_w(x0 - 6.0, ny, name, tcat.set.size, &ink, "end", 0.0, weight),
                &tcat,
            ));
        }
        if has_target && i == n - 1 {
            let tx = x_of(target);
            out.hit(-1, json!({"kind": "target", "value": target, "total": fin}));
            styled_line(
                &mut out.prims,
                (tx, cy - bh / 2.0 - 4.0),
                (tx, cy + bh / 2.0 + 4.0),
                &target_fill,
                target_w,
                target_style,
            );
        }
    }
    if statement && !show_y {
        return out;
    }
    let zx = x_of(0.0);
    out.prims.push(line(zx, y0, zx, y1, &axis, 1.0));
    out
}

/// What each hit selects and shows, as `waterfall_visual.ts` `point` does: a step its row (none
/// with several measures), a subtotal, the total, the target and the variance only a tooltip.
pub(crate) fn targets(input: &Value, out: &Out, ds: &Dataset, ctx: &Ctx<'_>) -> Vec<Target> {
    let lang = visual_words::lang_of(&ctx.own_lang);
    let names: Vec<String> = input
        .get("names")
        .and_then(Value::as_array)
        .map(|l| {
            l.iter()
                .take(MAX_MEASURES)
                .map(|x| x.as_str().unwrap_or("").to_string())
                .collect()
        })
        .unwrap_or_default();
    let measure_cols: Vec<usize> = ds
        .cols
        .iter()
        .enumerate()
        .filter(|(_, c)| c.role.eq_ignore_ascii_case("values"))
        .map(|(i, _)| i)
        .collect();
    let first = measure_cols.first().copied();
    let value_name = |m: usize| {
        names
            .get(m)
            .filter(|n| !n.is_empty())
            .cloned()
            .unwrap_or_else(|| word(ctx, "Value"))
    };
    let num = |h: &Value, k: &str| h.get(k).and_then(Value::as_f64).unwrap_or(f64::NAN);
    let mut list = Vec::new();
    for h in &out.hits {
        let Some(prim) = h
            .get("prim")
            .and_then(Value::as_u64)
            .and_then(|p| usize::try_from(p).ok())
        else {
            continue;
        };
        let row = h
            .get("row")
            .and_then(Value::as_i64)
            .and_then(|r| usize::try_from(r).ok());
        let m = h
            .get("measure")
            .and_then(Value::as_u64)
            .and_then(|x| usize::try_from(x).ok())
            .unwrap_or(0);
        let col = measure_cols.get(m).copied().or(first);
        // without a format string, as the labels write numbers (`1 490` in French)
        let unformatted = col
            .and_then(|c| ds.cols.get(c))
            .is_none_or(|c| c.fmt.trim().is_empty());
        let value = |x: f64| {
            if unformatted && x.is_finite() {
                fmt_num(x, "", lang)
            } else {
                num_text(ds, col, x, ctx)
            }
        };
        // a step's own value, with its own format when its measure's is dynamic
        let step = |x: f64| match (row, col) {
            (Some(r), Some(c)) if ds.cols.get(c).is_some_and(crate::data::Col::has_own_formats) => {
                crate::own_hits::cell_text(ds, c, r, ctx).unwrap_or_else(|| value(x))
            }
            _ => value(x),
        };
        let kind = h.get("kind").and_then(Value::as_str).unwrap_or("");
        let mut tip: Vec<(String, String)> = Vec::new();
        match kind {
            "step" => {
                if let Some(r) = row {
                    tip.extend(tip_line(ds, role_col(ds, "category"), r, ctx));
                    tip.extend(tip_line(ds, role_col(ds, "group"), r, ctx));
                } else {
                    let label = h.get("label").and_then(Value::as_str).unwrap_or("").to_string();
                    tip.push((word(ctx, "Step"), label));
                }
                let v = num(h, "value");
                tip.push((value_name(m), signed(v, step(v))));
                tip.push((word(ctx, "Running total"), value(num(h, "end"))));
                let start = num(h, "start");
                if start != 0.0 && start.is_finite() {
                    tip.push((word(ctx, "Change"), pct_text(v / start.abs(), lang)));
                }
                if let Some(r) = row {
                    tip.extend(super::tooltip_lines(ds, r, ctx));
                }
            }
            "sub" | "total" => {
                let label = h.get("label").and_then(Value::as_str).unwrap_or("").to_string();
                let name = if kind == "total" {
                    word(ctx, "Total")
                } else {
                    word(ctx, "Subtotal")
                };
                tip.push((name, label));
                tip.push((value_name(0), value(num(h, "value"))));
            }
            "target" | "variance" => {
                let t = num(h, "target");
                let t = if t.is_finite() { t } else { num(h, "value") };
                tip.push((word(ctx, "Target"), value(t)));
                let total = num(h, "total");
                tip.push((word(ctx, "Total"), value(total)));
                let diff = total - t;
                let mut s = signed(diff, value(diff));
                if t != 0.0 {
                    s.push_str(&format!(" ({})", pct_text(diff / t.abs(), lang)));
                }
                tip.push((word(ctx, "Variance"), s));
            }
            _ => continue,
        }
        list.push(Target {
            rows: row.map(|r| vec![r]).unwrap_or_default(),
            prims: vec![prim],
            tip,
            measure: col,
            // beside other measures a step is its measure's, as `measureId` of `waterfall_visual.ts`
            mark: (kind == "step" && measure_cols.len() > 1 && h.get("other").is_none())
                .then_some(col)
                .flatten(),
            ..Target::default()
        });
    }
    list
}

#[cfg(test)]
mod tests {
    use super::*;

    fn kinds(input: Value) -> Vec<(String, f64)> {
        items_of(&input, options_of(&input), "en", MAX_STEPS, &mut Cuts::default())
            .into_iter()
            .map(|i| (format!("{}:{}", i.kind, i.label), i.value))
            .collect()
    }

    /// Subtotals come after a flagged row and every N steps, never twice in a row nor first, and
    /// the total replaces a subtotal that would end the steps.
    #[test]
    fn subtotals_follow_flags_and_counts() {
        let rows = json!([
            ["a", null, "x", null, 1],
            ["b", null, null, null, 2],
            ["c", null, null, null, 3]
        ]);
        let got = kinds(json!({"rows": rows, "options": {"subtotalEvery": 1}}));
        let want: Vec<(String, f64)> = [
            ("step:a", 1.0),
            ("sub:Subtotal", 1.0),
            ("step:b", 2.0),
            ("sub:Subtotal", 3.0),
            ("step:c", 3.0),
            ("total:Total", 6.0),
        ]
        .into_iter()
        .map(|(k, v)| (k.to_string(), v))
        .collect();
        assert_eq!(got, want);
        let got = kinds(json!({"rows": rows, "options": {"showTotal": false}}));
        assert_eq!(got.len(), 4, "{got:?}");
        assert!(flag_set(Some(&json!("Oui"))) && !flag_set(Some(&json!("non"))));
        assert!(!flag_set(Some(&json!(0))) && flag_set(Some(&json!(-1))) && !flag_set(None));
    }

    /// The steps stop at [`MAX_STEPS`] bars and at [`MAX_MEASURES`] measures.
    #[test]
    fn caps_hold() {
        let many: Vec<Value> = (0..5000)
            .map(|i| json!([format!("c{i}"), null, null, null, 1]))
            .collect();
        assert_eq!(kinds(json!({"rows": many})).len(), MAX_STEPS);
        let cells: Vec<Value> = (0..20)
            .map(|i| if i < 4 { Value::Null } else { json!(1) })
            .collect();
        assert_eq!(kinds(json!({"rows": [cells]})).len(), MAX_MEASURES + 1);
    }

    #[test]
    fn numbers_take_their_format() {
        assert_eq!(fmt_num(1234.5, "", "en"), "1,234.50");
        // without a format string, French marks in French (Desktop 2.160.1151.0 showed the
        // English `1,490` on a French canvas, 2026-12-02)
        assert_eq!(fmt_num(1490.0, "", "fr"), "1 490");
        assert_eq!(fmt_num(-1234.5, "", "fr"), "-1 234,50");
        assert_eq!(fmt_num(1234.5, "#,0", "en"), "1,235");
        // scaling commas, at the end of the digits or after the decimals, and quoted text
        assert_eq!(fmt_num(1_234_567.0, "#,##0,\"K\"", "en"), "1,235K");
        assert_eq!(fmt_num(7_433_915.0, "$#,0.00,,\"M\"", "en"), "$7.43M");
        assert_eq!(fmt_num(-7_433_915.0, "$#,0.0,,\"M\"", "en"), "-$7.4M");
        assert_eq!(signed(3.0, "3".into()), "+3");
        assert_eq!(signed(-3.0, "-3".into()), "-3");
        assert_eq!(pct_text(-0.4, "en"), "-40.0%");
    }
}
