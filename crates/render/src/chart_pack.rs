//! BIcraft's chart pack (ROADMAP M12.3, docs/formats/chart-pack.md): the layouts of five of
//! BIcraft's custom visuals, the organization chart, the Venn diagram, the Marimekko, the
//! calendar heatmap and the Sankey diagram, and their drawing by the renderer (`report.render`, PDF export, the app).
//!
//! The same layouts are written in TypeScript for the visuals that run inside Power BI
//! (`crates/engine/src/chart_pack/*.ts`): both compute the same primitives and hits from the same
//! input, `{rows: [[cell…]…], options: {…}, lang: "en" | "fr" | "de" | "es" | "pt" | "ja" | "zh"}`, which the engine's golden tests
//! compare (`crates/engine/tests/report/chart_pack_tests.rs`). Any change here goes to the
//! TypeScript too. The arithmetic stays within what both languages compute alike (IEEE doubles,
//! `floor`, `sqrt`, our own number formatting); text widths are estimated, never measured.
//!
//! The input is hostile: rows, texts and lists are capped and every loop is bounded.

use std::collections::{HashMap, HashSet};

use bicraft_locale::collation::{EquivalenceKey, TextIdentity};
use serde_json::{Map, Value, json};

use crate::canvas::Canvas;
use crate::charts::Bx;
use crate::cuts::{self, Cuts};
use crate::data::{Ctx, Dataset, arr, get, sk};
use crate::fmt::FormatUnit;
use crate::inks::Ink;
use crate::legends::{Key, LegendView, Place};
use crate::look::{Look, clip_to, width_units};
use crate::side_legend;
use crate::spec::{Prim, TextOpts, dressed, fmt_auto, r2, text_opts};
use crate::zones::{self, Described, Drawing, Pass, Zones};

pub mod bands;
pub mod calendar;
pub mod card;
pub mod events;
pub mod gauge;
pub mod linearea;
pub mod map;
pub mod map_data;
pub mod map_density;
pub mod map_own;
pub mod map_plan;
pub mod matrix;
pub mod mekko;
pub(crate) mod multiples;
pub mod org;
mod pivot;
mod ranking;
pub mod ring;
pub mod sankey;
pub(crate) mod scales;
pub mod scatter;
pub mod slicer;
mod story;
pub mod table;
pub mod venn;
pub mod waterfall;

pub(crate) const PAD: f64 = 8.0;
pub(crate) const MS_PER_DAY: f64 = 86_400_000.0;

/// The kinds of the pack, as the snapshot's `chart_pack.kind` and the layouts name them.
pub const KINDS: &[&str] = &[
    "org",
    "venn",
    "mekko",
    "calendar",
    "sankey",
    "scatter",
    "linearea",
    "waterfall",
    "gauge",
    "card",
    "slicer",
    "matrix",
    "map",
    "ring",
];

/// The data roles each kind reads, in the order of its input's cells.
pub fn roles(kind: &str) -> &'static [&'static str] {
    match kind {
        "org" => &["id", "parent", "label", "value", "image"],
        "venn" => &["item", "set"],
        "mekko" => &["category", "series", "value"],
        "calendar" => &["date", "value"],
        "sankey" => &["source", "destination", "weight", "steps"],
        "scatter" => &["details", "legend", "x", "y", "size", "cellColors"],
        "linearea" => &["axis", "series", "value", "value2", "note", "events"],
        "waterfall" => &["category", "group", "subtotal", "target", "values"],
        "gauge" => &[
            "trend",
            "value",
            "target",
            "min",
            "max",
            "threshold1",
            "threshold2",
            "threshold3",
            "previous",
            "multiples",
        ],
        "card" => &["category", "values"],
        "ring" => &["category", "value", "around", "multiples"],
        "slicer" => &["field"],
        "matrix" => &["Rows", "Columns", "Values"],
        "map" => &[
            "location",
            "latitude",
            "longitude",
            "destination",
            "legend",
            "value",
        ],
        _ => &[],
    }
}

/// The roles whose values a visual of the pack may add up (`SUMMED` of base.ts).
const SUMMED: &[&str] = &["value", "values", "weight"];

/// The role of a kind that takes several fields, the last of [`roles`] (each of its fields one
/// cell from there on, its fields' names the input's `names`), and the most fields it takes.
pub fn multi_role(kind: &str) -> Option<(&'static str, usize)> {
    match kind {
        "waterfall" => Some(("values", waterfall::MAX_MEASURES)),
        "sankey" => Some(("steps", sankey::MAX_STEPS)),
        "card" => Some(("values", card::MAX_FIELDS)),
        _ => None,
    }
}

/// Most points of a selection that a drawing is told of.
const MAX_SELECTED: usize = 1000;

/// The most fields a Tooltips well takes (G151).
pub const MAX_TOOLTIPS: usize = 10;

/// The tooltip lines of the Tooltips well's fields at `row`, in the well's order (G151): each
/// field's name and its value written with its format, after the point's own lines.
pub(crate) fn tooltip_lines(ds: &Dataset, row: usize, ctx: &Ctx<'_>) -> Vec<(String, String)> {
    (0..ds.cols.len())
        .filter(|i| {
            ds.cols
                .get(*i)
                .is_some_and(|c| c.role.eq_ignore_ascii_case("tooltips"))
        })
        .take(MAX_TOOLTIPS)
        .flat_map(|c| crate::own_hits::tip_line(ds, Some(c), row, ctx))
        .collect()
}

/// A value of a line chart of thousands of points, which has no target of its own: its place from the plot's corner,
/// its line's colour and what it stands for, as a hit.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Near {
    pub x: f64,
    pub y: f64,
    pub color: String,
    pub hit: Value,
}

/// A layout's result: the primitives and the elements that belong to data.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Out {
    pub prims: Vec<Prim>,
    /// `{row, prim, …}`: `prim` indexes `prims`, `row` the input row (or -1).
    pub hits: Vec<Value>,
    /// The points of thousands that others hide from the pointer: their primitive, their row and whether they
    /// are faded. A selection dims them as the others.
    pub(crate) under: Vec<(usize, usize, bool)>,
    /// The primitives a visual read from right to left keeps as they are (a dial).
    pub kept: Vec<crate::direction::Kept>,
    /// A line chart's plot area (x, y, w, h), its points among the hits (`series`, `point`) or in `near`.
    pub plot: Option<(f64, f64, f64, f64)>,
    pub(crate) near: Vec<Near>,
    /// The events each mark over a line chart stands for, by its primitive.
    pub(crate) events: HashMap<usize, Value>,
    /// The scroll bars (the table pack's visuals, an organization chart larger than its visual, a
    /// gauge's small multiples).
    pub scroll: Vec<table::Scroll>,
    /// The legend whose entries overflow its row.
    pub legend: Option<crate::legends::LegendView>,
    /// The primitives from the first number on, and the plot area, stand the second number of
    /// pixels further right (a legend at the left).
    pub(crate) moved: Option<(usize, f64)>,
    /// What the layout leaves out past its limits.
    pub cuts: Cuts,
    /// What part of the world a map shows, which its reader moves.
    pub view: Option<map::View>,
    /// The plot area of a visual with axes (x, y, w, h).
    pub(crate) chart: Option<[f64; 4]>,
    /// Its legend, for a layout run for it (`crate::zones`).
    pub(crate) key: Option<Described>,
    /// Where its zones stand, when one is set.
    pub zones: Option<Zones>,
}

impl Drawing for Out {
    fn prims(&mut self) -> &mut Vec<Prim> {
        &mut self.prims
    }

    fn plot(&self) -> Option<[f64; 4]> {
        self.chart
    }

    fn take_key(&mut self) -> Option<Described> {
        self.key.take()
    }

    fn move_rest(&mut self, dx: f64, dy: f64) {
        for s in &mut self.scroll {
            s.shift_x(dx);
            s.shift_y(dy);
        }
        if let Some(v) = &mut self.view {
            v.area[0] = r2(v.area[0] + dx);
            v.area[1] = r2(v.area[1] + dy);
        }
        for k in &mut self.kept {
            k.cx += dx;
        }
        if let Some((x, y, _, _)) = &mut self.plot {
            *x += dx;
            *y += dy;
        }
    }

    fn put(&mut self, legend: Option<LegendView>, zones: Zones) {
        self.legend = legend;
        self.zones = Some(zones);
    }
}

impl Out {
    /// The golden tests' form (the TypeScript writes the same object).
    pub fn json(&self) -> Value {
        let mut o = json!({
            "prims": self.prims.iter().map(Prim::json).collect::<Vec<_>>(),
            "hits": self.hits,
        });
        if let Some(l) = &self.legend {
            o["legend"] = l.json();
        }
        if let Some(v) = &self.view {
            o["view"] = v.json();
        }
        if let Some(z) = &self.zones {
            o["zones"] = z.json();
        }
        o
    }

    /// [`Self::json`] with the scroll bars (the table pack's golden form).
    pub fn json_scrolled(&self) -> Value {
        let mut o = self.json();
        o["scroll"] = self.scroll.iter().map(table::Scroll::json).collect();
        o
    }

    /// Notes the legend `title` over `names`, at `place`, for a layout run for it.
    #[allow(clippy::too_many_arguments)]
    fn describe(
        &mut self,
        k: &Look,
        place: &'static str,
        title: &str,
        names: &[String],
        colors: &[String],
        text: &TextOpts,
        key: Key,
        ink: &dyn Fn(usize) -> Ink,
    ) {
        if k.pass != Pass::Key || self.key.is_some() {
            return;
        }
        let items = names.iter().zip(colors).enumerate();
        self.key = Some(Described {
            title: title.to_string(),
            items: items.map(|(i, (n, c))| (n.clone(), c.clone(), ink(i))).collect(),
            key,
            text: text.clone(),
            ink: k.label.to_string(),
            place,
            tails: Vec::new(),
            round: false,
        });
    }

    pub(crate) fn hit(&mut self, row: i64, extra: Value) {
        self.hit_at(row, self.prims.len(), extra);
    }

    /// What is drawn from now on stands beside a column `wide` pixels wide at `place`.
    pub(crate) fn beside(&mut self, place: &str, wide: f64) {
        if place == "Left" {
            self.moved = Some((self.prims.len(), wide));
        }
    }

    /// A hit on the primitive `prim` (one already drawn).
    pub(crate) fn hit_at(&mut self, row: i64, prim: usize, extra: Value) {
        let mut o = Map::new();
        o.insert("row".into(), json!(row));
        o.insert("prim".into(), json!(prim));
        if let Value::Object(e) = extra {
            o.extend(e);
        }
        self.hits.push(Value::Object(o));
    }
}

/// Row `row`'s colour of property `key` (`object.property`) in the input's `fills` (a
/// conditional format's, `data.row_colors`), when one is set (fills.ts `rowColorIn`).
pub(crate) fn fill_at(input: &Value, key: &str, row: i64) -> Option<String> {
    let i = usize::try_from(row).ok()?;
    input
        .get("fills")?
        .as_object()?
        .get(key)?
        .as_array()?
        .get(i)?
        .as_str()
        .filter(|c| crate::bvis::is_color(c))
        .map(str::to_ascii_uppercase)
}

/// The layout of a visual of the pack by its kind (an unknown kind draws nothing), turned from
/// right to left as its Style card says for the input's `locale` ([`crate::direction`]; kit.ts
/// `turn`).
pub fn layout(kind: &str, input: &Value, w: f64, h: f64) -> Out {
    let k = look_of(input);
    let icons = icons_of(input, &k);
    let plain = laid(kind, input, &k, w, h);
    let (mut out, room) = match &icons {
        Some(t) => {
            let mut own = input.clone();
            own["$icons"] = t.json();
            let with = laid(kind, &own, &k, w, h);
            // a name goes before its icon does
            if t.keeps_names(&with.0.prims, &plain.0.prims) {
                with
            } else {
                plain
            }
        }
        None => plain,
    };
    let said = room < h;
    let notice = zones::Notice::of(&k, w, h);
    let lang = lang_of(input);
    let mut drawn_rows = Vec::new();
    if k.id.is_some() || icons.is_some() {
        let cells = rows_of(input, most_rows(kind));
        let drawn: Vec<(usize, usize)> = out
            .hits
            .iter()
            .filter_map(|h| {
                let at = |key: &str| usize::try_from(h.get(key)?.as_i64()?).ok();
                Some((at("row")?, at("prim")?))
            })
            .collect();
        let mut rows = crate::identity::rows_drawn(drawn.into_iter(), |r| {
            let names = cells
                .get(r)
                .map(|c| c.iter().map(|x| cell_text(Some(x))).collect());
            let rule = fill_at(input, crate::identity::ACCENT_RULE, r as i64);
            (names.unwrap_or_default(), rule)
        });
        if kind == "map" {
            map::rows_of_marks(&out, &mut rows);
        }
        if kind == "ring" {
            ring::rows_of_parts(&out, &mut rows);
        }
        if icons.is_some() {
            drawn_rows.clone_from(&rows);
        }
        match kind {
            "sankey" => sankey::rows_of_flows(&out, &mut rows),
            "calendar" => calendar::values_of_days(&out, &mut rows),
            _ => {}
        }
        crate::identity::stand_out(&mut out.prims, &k, rows);
    }
    crate::readable::settle(&mut out.prims, &k, w, h);
    if let Some(t) = &icons {
        let scene = crate::value_icons::Scene {
            w,
            h,
            rows: &drawn_rows,
            kept: &mut out.kept,
        };
        crate::value_icons::put(&mut out.prims, &k, t, scene);
        out.hits.iter_mut().for_each(crate::value_icons::untag);
        if let Some(l) = &mut out.legend {
            l.untag();
        }
    }
    let given = input.get("rows").or_else(|| input.get("body"));
    let items = given.and_then(Value::as_array).map_or(0, Vec::len);
    // (a matrix's headers are not its data)
    let drawn = out
        .hits
        .iter()
        .any(|h| !matches!(h.get("part").and_then(Value::as_str), Some("col" | "corner")));
    let unplaced = KINDS.contains(&kind) && out.cuts.unplaced(drawn, items, w, h);
    if out.cuts.empty() || unplaced {
        out.prims.clear();
        out.hits.clear();
        out.under.clear();
        out.scroll.clear();
        out.legend = None;
        out.plot = None;
        out.near.clear();
        out.view = None;
        out.zones = None;
    } else if said {
        out.cuts.say(&mut out.prims, &k, lang, (w, h), notice.as_ref());
    }
    // (a slicer without an item is a slicer)
    if unplaced || (kind != "slicer" && KINDS.contains(&kind)) {
        out.cuts.say_empty(&mut out.prims, &k, lang, (w, h), items);
    }
    if turned_input(input) {
        crate::direction::mirror(&mut out.prims, w, &out.kept);
        if let Some((x, _, wide, _)) = &mut out.plot {
            *x = w - *x - *wide;
            for q in &mut out.near {
                q.x = *wide - q.x;
            }
        }
        for s in &mut out.scroll {
            s.mirror(w);
        }
        if let Some(l) = &mut out.legend {
            l.mirror(w);
        }
        if let Some(v) = &mut out.view {
            v.area[0] = r2(w - v.area[0] - v.area[2]);
        }
        if let Some(z) = &mut out.zones {
            z.mirror(w);
        }
    }
    out
}

/// The layout of `input` with what it leaves out counted, and the height it was given: less than `h` when a
/// line under it says so.
fn laid(kind: &str, input: &Value, k: &Look, w: f64, h: f64) -> (Out, f64) {
    let notice = zones::Notice::of(k, w, h);
    let mut out = laid_out(kind, input, k, (w, h), h);
    // what it leaves out is said on a line under it: laid out again a line lower
    let room = out.cuts.room(h, notice.as_ref());
    let mut said = room < h;
    if said {
        let lower = laid_out(kind, input, k, (w, h), room);
        // (the line is not worth the data it would take the room of)
        said = if k.earlier {
            !lower.prims.is_empty() || out.prims.is_empty()
        } else {
            !lower.hits.is_empty() || out.hits.is_empty()
        };
        if said {
            out = lower;
        }
    }
    settle_beside(&mut out);
    (out, if said { room } else { h })
}

/// The icons of the values of `input`, when look `k` has some: each row's names are its texts, its figure
/// its one number.
fn icons_of(input: &Value, k: &Look) -> Option<crate::value_icons::Table> {
    use crate::value_icons::{Given, Table};
    k.icons.as_ref()?;
    let given: Vec<Given> = match input.get("body").and_then(Value::as_array) {
        // a matrix's lines, with their labels
        Some(l) => l
            .iter()
            .take(cuts::MAX_ROWS)
            .filter(|r| r.get("total") != Some(&Value::Bool(true)))
            .filter_map(|r| r.get("label")?.as_str())
            .map(|s| Given {
                names: vec![s.to_string()],
                figure: None,
                target: None,
            })
            .collect(),
        None => rows_of(input, cuts::MAX_ROWS)
            .iter()
            .map(|r| Given {
                names: r
                    .iter()
                    .filter(|c| c.is_string())
                    .map(|c| cell_text(Some(c)))
                    .collect(),
                // (of several numbers, which one would it be?)
                figure: match r
                    .iter()
                    .filter_map(|c| cell_num(Some(c)))
                    .collect::<Vec<_>>()
                    .as_slice()
                {
                    [one] => Some(*one),
                    _ => None,
                },
                target: None,
            })
            .collect(),
    };
    Table::of(k, given.into_iter())
}

/// Moves what stands beside a legend at the left over.
fn settle_beside(out: &mut Out) {
    if let Some((from, by)) = out.moved.take() {
        for p in out.prims.iter_mut().skip(from) {
            p.shift_x(by);
        }
        if let Some((x, ..)) = &mut out.plot {
            *x += by;
        }
        if let Some([x, ..]) = &mut out.chart {
            *x += by;
        }
    }
}

/// Whether the input's visual is read from right to left (the Style card's `direction` and the
/// host's `locale`; kit.ts `turnedInput`).
fn turned_input(input: &Value) -> bool {
    let direction = options_of(input).get("styleDirection").and_then(Value::as_str);
    let locale = input.get("locale").and_then(Value::as_str).unwrap_or("");
    crate::direction::turned(direction, locale)
}

/// The most rows read by the visuals of `kind`.
fn most_rows(kind: &str) -> usize {
    match kind {
        "scatter" => scatter::MAX_POINTS,
        _ => cuts::MAX_ROWS,
    }
}

/// The layout of a `w`×`h` visual whose notice leaves `room` of its height, each part in its zone
/// when one is set (`crate::zones`).
fn laid_out(kind: &str, input: &Value, k: &Look, (w, h): (f64, f64), room: f64) -> Out {
    let mut out = if zones::inside(k) {
        let mut own = input.clone();
        let first = table::whole(input.get("legendFirst"), 1_000_000, 0);
        zones::arrange(k, turned_input(input), first, (w, h), room, &mut |pass, w, h| {
            pass.put(&mut own["theme"]);
            let mut out = layout_of(kind, &own, w, h);
            settle_beside(&mut out);
            out
        })
    } else {
        layout_of(kind, input, w, room)
    };
    match cuts::unread(input, most_rows(kind)) {
        // Scatter+ names its points in its own note
        Some((_, Some(_))) if kind == "scatter" => {}
        Some((read, all)) => out.cuts.rows(read, all),
        None => {}
    }
    out.cuts
        .named(crate::pictures::MISSING, crate::pictures::missing(k));
    out
}

fn layout_of(kind: &str, input: &Value, w: f64, h: f64) -> Out {
    match kind {
        "org" => org::layout(input, w, h),
        "venn" => venn::layout(input, w, h),
        "mekko" => mekko::layout(input, w, h),
        "calendar" => calendar::layout(input, w, h),
        "sankey" => sankey::layout(input, w, h),
        "scatter" => scatter::layout(input, w, h),
        "linearea" => linearea::layout(input, w, h),
        "waterfall" => waterfall::layout(input, w, h),
        "gauge" => gauge::layout(input, w, h),
        "card" => card::layout(input, w, h),
        "slicer" => slicer::layout(input, w, h),
        "matrix" => matrix::layout(input, w, h),
        "map" => map::layout(input, w, h),
        "ring" => ring::layout(input, w, h),
        _ => Out::default(),
    }
}

// ---------------------------------------------------------------------------------------------
// Shared helpers (the same in kit.ts)
// ---------------------------------------------------------------------------------------------

pub(crate) fn chars(s: &str) -> usize {
    s.chars().count()
}

/// A text's estimated width (no font is measured, so both drawers agree).
pub(crate) fn est(s: &str, size: f64) -> f64 {
    width_units(s) as f64 * size * 0.55
}

pub(crate) fn clip(s: &str, n: usize) -> String {
    if chars(s) <= n {
        return s.to_string();
    }
    let mut out: String = s.chars().take(n.saturating_sub(1)).collect();
    out.push('…');
    out
}

/// `s` shortened with an ellipsis so its estimated width fits `width` ("" when not 2
/// characters fit).
pub(crate) fn fit(s: &str, size: f64, width: f64) -> String {
    if est(s, size) <= width {
        return s.to_string();
    }
    let n = (width / (size * 0.55)).floor();
    if n < 2.0 || !n.is_finite() {
        return String::new();
    }
    clip_to(s, n.min(1e6) as usize)
}

/// `s` whole in `width` pixels, on two lines cut at a space when one is too short and `high`
/// pixels hold them, the last shortened when they are too short too (kit.ts `twoLines`).
pub(crate) fn two_lines(s: &str, size: f64, width: f64, high: f64) -> Vec<String> {
    if est(s, size) > width && high >= 2.0 * size + 1.0 {
        // the last space the first line holds
        let cut = s
            .match_indices(' ')
            .map(|(i, _)| s.split_at(i))
            .take_while(|(a, _)| est(a, size) <= width)
            .last();
        if let Some((a, b)) = cut.filter(|(a, _)| !a.trim().is_empty()) {
            let b = fit(b.trim_start(), size, width);
            if !b.is_empty() {
                return vec![a.to_string(), b];
            }
        }
    }
    let one = fit(s, size, width);
    if one.is_empty() { Vec::new() } else { vec![one] }
}

/// Each text's place among `most`, in the order seen: when there are more, those past the first
/// `most - 1` share the last place, Other; how many they are (0: every text has its own) (kit.ts
/// `placesOf`).
pub(crate) fn places_of(texts: impl Iterator<Item = String>, most: usize) -> (HashMap<String, usize>, usize) {
    let mut at: HashMap<String, usize> = HashMap::new();
    for t in texts {
        let n = at.len();
        at.entry(t).or_insert(n);
    }
    if at.len() <= most {
        return (at, 0);
    }
    let last = most.saturating_sub(1);
    let more = at.len() - last;
    for i in at.values_mut() {
        *i = (*i).min(last);
    }
    (at, more)
}

/// The ink of a line between two marks that belong together (a waterfall's steps, a parent and its
/// children): grey, and read at 3:1 at least (kit.ts `linkInk`).
pub(crate) fn link_ink(k: &Look) -> String {
    if k.minimal() || k.earlier {
        k.axis.to_string()
    } else {
        crate::look::mix(&k.text, &k.surface, 0.25)
    }
}

/// The colour of what is grouped as Other: a grey of the look (kit.ts `otherInk`).
pub(crate) fn other_ink(k: &Look) -> String {
    crate::look::mix(&k.text, &k.surface, 0.5)
}

/// A cell as text: numbers as BIcraft writes them, booleans as true / false, else "".
pub(crate) fn cell_text(v: Option<&Value>) -> String {
    match v {
        Some(Value::String(s)) => s.clone(),
        Some(Value::Number(n)) => n
            .as_f64()
            .filter(|x| x.is_finite())
            .map(fmt_auto)
            .unwrap_or_default(),
        Some(Value::Bool(b)) => b.to_string(),
        _ => String::new(),
    }
}

/// Whether the input names the field of cell `k` (its `names`, or `categoryName` for the first
/// cell when the names are those of a role of several fields).
fn named(input: &Value, k: usize) -> bool {
    let some = |v: Option<&Value>| v.and_then(Value::as_str).is_some_and(|s| !s.is_empty());
    match input.get("categoryName") {
        Some(first) => k == 0 && some(Some(first)),
        None => some(input.get("names").and_then(|l| l.get(k))),
    }
}

/// Cell `k` of a row as a label: a date or a number written with its column's format string (the input's
/// `formats[k]`, [`crate::fmt::date_label`]), else as [`cell_text`] writes it.
pub(crate) fn cell_label(input: &Value, k: usize, v: Option<&Value>) -> String {
    let f: String = input
        .get("formats")
        .and_then(|l| l.get(k))
        .and_then(Value::as_str)
        .unwrap_or("")
        .chars()
        .take(200)
        .collect();
    if let Some(Value::String(s)) = v
        && !f.is_empty()
        && let Some(l) =
            crate::spec::parse_iso(s).and_then(|ms| crate::fmt::date_label(ms, &f, lang_of(input)))
    {
        return l;
    }
    match v {
        // a blank of a field that is there (an unbound role has no name)
        None | Some(Value::Null) if named(input, k) => {
            crate::visual_words::word(lang_of(input), "(Blank)").to_string()
        }
        Some(Value::Number(_)) => cell_num(v)
            .and_then(|n| crate::bvis::number_text(n, &f, lang_of(input)))
            .unwrap_or_else(|| crate::spec::local_num(&cell_text(v), lang_of(input))),
        Some(Value::String(s)) => crate::value_icons::tagged(input, s, cell_text(v)),
        _ => cell_text(v),
    }
}

/// The format string of cell `k` of row `row` when its measure's is dynamic: the input's `own`,
/// one list of a format string per row for each such cell of the rows, else null (kit.ts
/// `ownFormat`).
pub(crate) fn own_format(input: &Value, k: usize, row: usize) -> Option<&str> {
    input.get("own")?.get(k)?.get(row)?.as_str()
}

/// `v`, cell `k` of row `row`, written with its own format string ([`own_format`]); `None`
/// without one (kit.ts `ownText`).
pub(crate) fn own_text(input: &Value, k: usize, row: usize, v: f64) -> Option<String> {
    let f = own_format(input, k, row).filter(|f| !f.trim().is_empty())?;
    Some(waterfall::fmt_num(v, f, lang_of(input)))
}

pub(crate) fn cell_num(v: Option<&Value>) -> Option<f64> {
    v.and_then(Value::as_f64).filter(|x| x.is_finite())
}

/// Whether another visual's selection highlights the visual: the input has `highlights`, the
/// highlighted part of each row's measure (docs/formats/bicraft-visuals.md "Highlights").
pub(crate) fn highlighted(input: &Value) -> bool {
    input.get("highlights").is_some_and(Value::is_array)
}

/// What the engine says of every row, when the input has some of them ([`crate::whole`]).
pub(crate) fn whole_of(input: &Value) -> &Value {
    input.get(crate::whole::KEY).unwrap_or(&Value::Null)
}

/// Row `i`'s highlighted part (`None`: not highlighted).
pub(crate) fn hl_num(input: &Value, i: usize) -> Option<f64> {
    cell_num(input.get("highlights").and_then(|h| h.get(i)))
}

/// The role whose `highlights` the input carries: the kind's measure (none for the Venn
/// diagram, which has no measure).
pub fn measure_role(kind: &str) -> Option<&'static str> {
    match kind {
        "org" | "mekko" | "calendar" | "linearea" | "gauge" | "map" | "ring" => Some("value"),
        "scatter" => Some("y"),
        "sankey" => Some("weight"),
        "waterfall" => Some("values"),
        _ => None,
    }
}

const NO_ROW: &[Value] = &[];

/// The input's rows (arrays), at most `max`; a row that is not an array is empty.
pub(crate) fn rows_of(input: &Value, max: usize) -> Vec<&[Value]> {
    input
        .get("rows")
        .and_then(Value::as_array)
        .map(|l| {
            l.iter()
                .take(max)
                .map(|r| r.as_array().map_or(NO_ROW, Vec::as_slice))
                .collect()
        })
        .unwrap_or_default()
}

/// Where the rows of `input` stand among those of the whole result, and how many it has (`window`: `{offset, all}`, set where
/// the app reads them as the reader scrolls, `crate::further`): `(0, None)` for all there are.
pub(crate) fn window_of(input: &Value) -> (usize, Option<usize>) {
    let at = |k: &str| {
        input
            .get("window")?
            .get(k)?
            .as_u64()
            .and_then(|n| usize::try_from(n).ok())
    };
    match at("all") {
        Some(all) => (at("offset").unwrap_or(0), Some(all.min(1_000_000_000))),
        None => (0, None),
    }
}

pub(crate) fn options_of(input: &Value) -> &Value {
    match input.get("options") {
        Some(o @ Value::Object(_)) => o,
        _ => &Value::Null,
    }
}

/// The look of the visual (docs/formats/visual-look.md): its flat Style options and the
/// input's `theme` (`{colors}`, the report theme's).
pub(crate) fn look_of(input: &Value) -> Look {
    Look::flat(options_of(input), input.get("theme"))
}

/// The language of the input's `lang` (`visual_words::lang_of`).
pub(crate) fn lang_of(input: &Value) -> &'static str {
    crate::visual_words::lang_of(input.get("lang").and_then(Value::as_str).unwrap_or(""))
}

pub(crate) fn opt_num(o: &Value, k: &str, lo: f64, hi: f64, def: f64) -> f64 {
    o.get(k)
        .and_then(Value::as_f64)
        .filter(|x| x.is_finite())
        .map_or(def, |v| v.max(lo).min(hi))
}

/// The format string of cell `k` of the input's rows ("": none; kit.ts `formatIn`).
pub(crate) fn format_in(input: &Value, k: usize) -> &str {
    let f = input.get("formats").and_then(|l| l.get(k));
    f.and_then(Value::as_str).unwrap_or("")
}

/// The label of tick `v` of an axis of numbers that are names (a year, a rank), as their format `f` writes it:
/// empty for a part of a whole number the format does not write (2017.5 in `0`), `None` without a format
/// (format.ts `tickText`).
pub(crate) fn tick_as(v: f64, f: &str, lang: &str) -> Option<String> {
    let s = crate::bvis::number_text(v, f, lang)?;
    let whole = v.round();
    let hidden = (v - whole).abs() >= 1e-9 && crate::bvis::number_text(whole, f, lang).as_ref() == Some(&s);
    Some(if hidden { String::new() } else { s })
}

/// What format string `f` says of the numbers written short or on an axis; nothing in a visual of an earlier
/// version, which wrote them without their unit (kit.ts `unitIn`).
pub(crate) fn unit_of(input: &Value, f: &str, lang: &str) -> FormatUnit {
    if input.pointer("/theme/earlier").and_then(Value::as_bool) == Some(true) {
        return FormatUnit::default();
    }
    FormatUnit::of(f, lang)
}

/// A number option within ±1e15 as set, else none (an axis end left automatic; kit.ts
/// `optNumOrNull`).
pub(crate) fn opt_num_or_none(o: &Value, k: &str) -> Option<f64> {
    o.get(k)
        .and_then(Value::as_f64)
        .filter(|v| v.is_finite() && v.abs() <= 1e15)
}

pub(crate) fn opt_bool(o: &Value, k: &str, def: bool) -> bool {
    o.get(k).and_then(Value::as_bool).unwrap_or(def)
}

pub(crate) fn opt_color(o: &Value, k: &str, def: &str) -> String {
    match o.get(k).and_then(Value::as_str) {
        Some(c) if c.len() == 7 && c.starts_with('#') && c.bytes().skip(1).all(|b| b.is_ascii_hexdigit()) => {
            c.to_ascii_uppercase()
        }
        _ => def.to_string(),
    }
}

/// `named` as `texts` spell them: a name that is one of them itself, else the first of them equal to
/// it in the model's language, the options' `modelLanguage` ("": up to the case of ASCII letters), else
/// the name (the TypeScript's `respelled`). BIcraft's own drawing has the values already as the model
/// tells them apart ([`spell`]).
pub(crate) fn respelled<'a>(
    options: &Value,
    named: &[String],
    texts: impl Iterator<Item = &'a str> + Clone,
) -> Vec<String> {
    let all: HashSet<&str> = texts.clone().collect();
    if named.iter().all(|n| all.contains(n.as_str())) {
        return named.to_vec();
    }
    let language = opt_text(options, "modelLanguage", 35);
    let same = TextIdentity::for_culture(Some(language.as_str()).filter(|l| !l.is_empty()));
    let mut low: HashMap<EquivalenceKey, &str> = HashMap::new();
    for t in texts {
        low.entry(same.key(t)).or_insert(t);
    }
    named
        .iter()
        .map(|n| {
            if all.contains(n.as_str()) {
                return n.clone();
            }
            low.get(&same.key(n))
                .map_or_else(|| n.clone(), |t| (*t).to_string())
        })
        .collect()
}

/// Writes a value that two columns of a visual share in one spelling: `NORD` among a Sankey's
/// destinations is the node `Nord` of its sources, and a parent `NORD` the box `Nord` of an
/// organization chart. Two texts are one value when the model stores them as one (`same`), as a
/// relationship between the two columns takes them; each column keeps its own spelling, which only
/// the drawing gives up, for the first one read (a parent for its box's).
fn join_spellings(input: &mut Value, kind: &str, same: TextIdentity) {
    // the cells that say the spelling, in the order they are read, and those written so
    let (from, to): (&[usize], &[usize]) = match kind {
        "org" => (&[0], &[1]),
        "sankey" => (&[0, 3, 4, 5, 6, 1], &[0, 3, 4, 5, 6, 1]),
        _ => return,
    };
    let Some(rows) = input.get_mut("rows").and_then(Value::as_array_mut) else {
        return;
    };
    let mut first: HashMap<EquivalenceKey, String> = HashMap::new();
    let mut known: HashSet<String> = HashSet::new();
    for r in rows.iter() {
        for t in from.iter().filter_map(|c| r.get(*c)?.as_str()) {
            if !known.contains(t) {
                known.insert(t.to_string());
                first.entry(same.key(t)).or_insert_with(|| t.to_string());
            }
        }
    }
    let mut spelled: HashMap<String, Option<String>> = HashMap::new();
    for r in rows.iter_mut() {
        for c in to {
            let Some(Value::String(t)) = r.get_mut(*c) else {
                continue;
            };
            if !spelled.contains_key(t.as_str()) {
                let other = first.get(&same.key(t)).filter(|o| *o != t).cloned();
                spelled.insert(t.clone(), other);
            }
            if let Some(Some(other)) = spelled.get(t.as_str()) {
                t.clone_from(other);
            }
        }
    }
}

/// Writes the values the options of `input` name (a Sankey's node colours, an organization
/// chart's toggled nodes, a line's emphasized series, a slicer's choice) as its rows spell them:
/// two texts are one value when the model stores them as one (`same`, docs/dev/text-order.md).
/// `input.spelled` tells the layouts that no other spelling is one.
fn spell(input: &mut Value, kind: &str, same: TextIdentity) {
    let (path, cells): (&str, &[usize]) = match kind {
        "org" => ("/options/toggled", &[0]),
        "linearea" => ("/options/emphasize", &[1]),
        "slicer" => ("/selected", &[0]),
        "sankey" => ("/options/nodeColors", &[0, 1, 3, 4, 5, 6]),
        _ => return,
    };
    let named: Vec<&str> = match input.pointer(path) {
        Some(Value::String(s)) => vec![s.as_str()],
        Some(Value::Array(l)) => l.iter().filter_map(|x| x.get(0).unwrap_or(x).as_str()).collect(),
        _ => return,
    };
    // each spelling the rows have of a value named
    let keys: HashSet<EquivalenceKey> = named
        .iter()
        .filter(|n| !n.is_empty())
        .map(|n| same.key(n))
        .collect();
    if keys.is_empty() {
        return;
    }
    let mut seen: HashSet<&str> = HashSet::new();
    let mut spelled: HashMap<EquivalenceKey, Vec<String>> = HashMap::new();
    for t in arr(get(input, "rows"))
        .iter()
        .flat_map(|r| cells.iter().filter_map(|c| r.get(*c)?.as_str()))
    {
        if seen.insert(t) {
            let k = same.key(t);
            if keys.contains(&k) {
                spelled.entry(k).or_default().push(t.to_string());
            }
        }
    }
    let one = |n: &str| match spelled.get(&same.key(n)) {
        Some(l) if !l.iter().any(|t| t == n) => l.first().cloned(),
        _ => None,
    };
    let new = match input.pointer(path) {
        Some(Value::String(s)) => one(s).map(Value::from),
        // a node is one of several columns' values: each spelling takes the colour, after the
        // colours of the texts named themselves
        Some(Value::Array(l)) if kind == "sankey" => {
            let texts: HashSet<&str> = named.iter().copied().collect();
            let mut out = l.clone();
            let mut done: HashSet<EquivalenceKey> = HashSet::new();
            for p in l {
                let (Some(n), Some(c)) = (p.get(0).and_then(Value::as_str), p.get(1)) else {
                    continue;
                };
                if !done.insert(same.key(n)) {
                    continue;
                }
                for t in spelled.get(&same.key(n)).into_iter().flatten() {
                    if !texts.contains(t.as_str()) {
                        out.push(json!([t, c]));
                    }
                }
            }
            Some(Value::Array(out))
        }
        Some(Value::Array(l)) => Some(
            l.iter()
                .map(|x| x.as_str().and_then(one).map_or_else(|| x.clone(), Value::from))
                .collect(),
        ),
        _ => None,
    };
    if let (Some(new), Some(at)) = (new, input.pointer_mut(path)) {
        *at = new;
    }
    input["spelled"] = json!(true);
}

/// [`respelled`], unless [`spell`] did it.
pub(crate) fn respelled_in<'a>(
    input: &Value,
    named: Vec<String>,
    texts: impl Iterator<Item = &'a str> + Clone,
) -> Vec<String> {
    if input.get("spelled") == Some(&Value::Bool(true)) {
        named
    } else {
        respelled(options_of(input), &named, texts)
    }
}

/// A list of texts (at most `max`).
pub(crate) fn opt_texts(o: &Value, k: &str, max: usize) -> Vec<String> {
    o.get(k)
        .and_then(Value::as_array)
        .map(|l| {
            l.iter()
                .filter_map(Value::as_str)
                .take(max)
                .map(str::to_string)
                .collect()
        })
        .unwrap_or_default()
}

pub(crate) fn rect(x: f64, y: f64, w: f64, h: f64, fill: &str, opacity: f64) -> Prim {
    Prim::Rect {
        x: r2(x),
        y: r2(y),
        w: r2(w),
        h: r2(h),
        fill: fill.to_string(),
        opacity,
        deco: crate::spec::Deco::default(),
    }
}

pub(crate) fn line(x1: f64, y1: f64, x2: f64, y2: f64, stroke: &str, width: f64) -> Prim {
    Prim::Line {
        x1: r2(x1),
        y1: r2(y1),
        x2: r2(x2),
        y2: r2(y2),
        stroke: stroke.to_string(),
        width: r2(width),
        ink: Ink::Plain,
        dash: None,
    }
}

/// A filled polygon (a Sankey link's ribbon).
pub(crate) fn poly(points: &[(f64, f64)], fill: &str, opacity: f64) -> Prim {
    Prim::Poly {
        points: points.iter().map(|&(x, y)| (r2(x), r2(y))).collect(),
        fill: fill.to_string(),
        opacity,
        ink: Ink::Plain,
        deco: crate::spec::Deco::default(),
    }
}

pub(crate) fn circle(cx: f64, cy: f64, r: f64, fill: &str, opacity: f64) -> Prim {
    Prim::Circle {
        cx: r2(cx),
        cy: r2(cy),
        r: r2(r),
        fill: fill.to_string(),
        opacity,
        deco: crate::spec::Deco::default(),
    }
}

pub(crate) fn text(x: f64, y: f64, s: String, size: f64, fill: &str, anchor: &'static str) -> Prim {
    Prim::Text {
        x: r2(x),
        y: r2(y),
        text: s,
        size,
        fill: fill.to_string(),
        anchor,
        rotate: 0.0,
        weight: 400,
        font: crate::spec::TextFont::default(),
    }
}

fn hex(c: &str) -> (f64, f64, f64) {
    let p = |i: usize| {
        c.get(i..i + 2)
            .and_then(|h| u8::from_str_radix(h, 16).ok())
            .map_or(0.0, f64::from)
    };
    (p(1), p(3), p(5))
}

pub(crate) fn lerp_color(a: &str, b: &str, t: f64) -> String {
    let (a, b) = (hex(a), hex(b));
    let ch = |x: f64, y: f64| (x + (y - x) * t + 0.5).floor().clamp(0.0, 255.0) as u8;
    format!("#{:02X}{:02X}{:02X}", ch(a.0, b.0), ch(a.1, b.1), ch(a.2, b.2))
}

/// Text element `part`'s settings from the input's `text` (the text cards), `size` and `color`
/// by default (kit.ts `textIn`).
pub(crate) fn text_in(input: &Value, part: &str, size: f64, color: &str) -> TextOpts {
    text_opts(input.get("text").unwrap_or(&Value::Null), part, size, color)
}

/// The height a legend row of text `t` takes beyond the look's (larger text only).
pub(crate) fn legend_extra(k: &Look, t: &TextOpts) -> f64 {
    (t.set.size - k.name).max(0.0)
}

/// The height of a legend's row of text `t`, what follows it 11 px away.
pub(crate) fn legend_row(k: &Look, t: &TextOpts) -> f64 {
    20.0 + k.legend_gap() + legend_extra(k, t)
}

/// Where the legend's row at the foot of a visual `h` tall starts ([`legend`]'s `y`).
pub(crate) fn legend_foot(k: &Look, t: &TextOpts, h: f64) -> f64 {
    h - PAD - 16.0 - legend_extra(k, t)
}

/// A legend row at `y` (swatch in the shape `key` and name in the legend's text `t`) from `x0`, after the
/// legend's `title` (""), from the entry the reader scrolled to (the input's `legendFirst`) with
/// how many are out of view when they do not all fit; `ink` tells item `i` from the others in high
/// contrast.
#[allow(clippy::too_many_arguments)]
pub(crate) fn legend(
    out: &mut Out,
    input: &Value,
    k: &Look,
    title: &str,
    names: &[String],
    colors: &[String],
    x0: f64,
    y: f64,
    right: f64,
    t: &TextOpts,
    key: Key,
    ink: &dyn Fn(usize) -> Ink,
) {
    // (a layout run for its legend alone: the row's own place)
    let below = opt_enum(options_of(input), "legendPosition", side_legend::PLACES, "Top") == "Bottom";
    let place = if below { "Bottom" } else { "Top" };
    out.describe(k, place, title, names, colors, t, key, ink);
    let from = out.prims.len();
    let size = t.set.size;
    let extra = legend_extra(k, t);
    let cy = y + 5.0 + extra / 2.0;
    let at = Place {
        x0: title_before(&mut out.prims, k, title, x0, cy, right, t),
        right,
        top: y - 4.0,
        height: 20.0 + extra,
        bar: y + 12.0 + extra,
        gap: 14.0,
        size,
        key: key.reach(k),
    };
    let want = table::whole(input.get("legendFirst"), 1_000_000, 0);
    let row = crate::legends::row(names, &|s| fit(s, size, 140.0), at, want, &k.text);
    if row.squeezed && !k.earlier && !title.is_empty() {
        // the title left too little room for the entries: the entries alone
        out.prims.truncate(from);
        return legend(out, input, k, "", names, colors, x0, y, right, t, key, ink);
    }
    for (i, x, name) in row.entries {
        let color = colors.get(i).map_or("", String::as_str);
        key.push(&mut out.prims, k, x, cy, color, ink(i));
        out.prims
            .push(dressed(text(x + at.key, cy, name, size, &k.label, "start"), t));
    }
    if let Some((x, s)) = row.mark {
        out.prims
            .push(dressed(text(x, cy, s, size, &k.label, "start"), t));
    }
    crate::legends::settle(&mut out.prims, from, row.end, right, k);
    out.legend = row.view;
}

/// A legend's title before its items, its middle at `cy`, when it fits; where the items start.
pub(crate) fn title_before(
    out: &mut Vec<Prim>,
    k: &Look,
    title: &str,
    x0: f64,
    cy: f64,
    right: f64,
    t: &TextOpts,
) -> f64 {
    let size = t.set.size;
    let s = fit(title, size, 140.0);
    let wd = est(&s, size);
    if s.is_empty() || x0 + wd > right {
        return x0;
    }
    let p = crate::look::text_w(x0, cy, s, size, &k.label, "start", 0.0, 600);
    out.push(dressed(p, t));
    x0 + wd + 14.0
}

/// The legend's place in the input's options (`legendPosition`, else `def`), before the layout is
/// turned, in a `w`×`h` visual ("": it has no room, [`crate::room::legend`]).
pub(crate) fn legend_place(input: &Value, def: &'static str, w: f64, h: f64) -> &'static str {
    let place = opt_enum(options_of(input), "legendPosition", side_legend::PLACES, def);
    if Pass::of(input.get("theme")) == Pass::Chart {
        // (the legend stands in its own zone)
        return "";
    }
    crate::room::legend(side_legend::placed(place, turned_input(input)), w, h)
}

/// The legend's title: the text set (`legendTitle`), else field `field`'s name; "" while its
/// switch (`legendTitleShow`) is off.
pub(crate) fn legend_title(input: &Value, field: usize) -> String {
    let o = options_of(input);
    if !opt_bool(o, "legendTitleShow", false) {
        return String::new();
    }
    let own = opt_text(o, "legendTitle", 200);
    match own.trim() {
        "" => names_of(input, &[field]),
        s => s.to_string(),
    }
}

/// Draws the legend at the left or right (`place`) of a visual `w` by `h` and moves over what is
/// drawn after it; the width it takes (0: at the top or bottom, or no room).
#[allow(clippy::too_many_arguments)]
pub(crate) fn legend_aside(
    out: &mut Out,
    input: &Value,
    k: &Look,
    place: &'static str,
    title: &str,
    names: &[String],
    colors: &[String],
    (w, h): (f64, f64),
    t: &TextOpts,
    key: Key,
    ink: &dyn Fn(usize) -> Ink,
) -> f64 {
    if !side_legend::aside(place) {
        return 0.0;
    }
    out.describe(k, place, title, names, colors, t, key, ink);
    let wide = side_legend::width(k, title, names.iter().map(String::as_str), key, t.set.size, w);
    if wide > 0.0 {
        let side = side_legend::Side {
            place,
            wide,
            title,
            ink: &k.label,
            key,
            first: table::whole(input.get("legendFirst"), 1_000_000, 0),
        };
        let items = names
            .iter()
            .map(String::as_str)
            .zip(colors.iter().map(String::as_str));
        out.legend = side_legend::draw(&mut out.prims, k, &side, items, t, (w, h), ink);
        out.beside(place, wide);
    }
    wide
}

/// One of `items` (`def` when the option is missing or not one of them).
pub(crate) fn opt_enum(o: &Value, k: &str, items: &[&'static str], def: &'static str) -> &'static str {
    let v = o.get(k).and_then(Value::as_str);
    items.iter().copied().find(|i| Some(*i) == v).unwrap_or(def)
}

/// A text option, at most `max` characters ("" when missing).
pub(crate) fn opt_text(o: &Value, k: &str, max: usize) -> String {
    o.get(k)
        .and_then(Value::as_str)
        .map(|s| s.chars().take(max).collect())
        .unwrap_or_default()
}

/// A share in percent with `d` decimals: `42%`, `42,5 %` in French (a no-break space).
pub(crate) fn pct_label(v: f64, d: u32, lang: &str) -> String {
    crate::visual_words::percent(&crate::spec::local_num(&crate::spec::fmt_fixed(v, d), lang), lang)
}

/// A number short enough for an axis or a label, as `lang`'s culture writes it: in thousands from
/// 10,000, in millions or billions with its suffix (`1.5M`, `1,5 Mio.`; one decimal when not whole),
/// else with `d` decimals (`None`: 0 or 2, as [`fmt_auto`]).
pub(crate) fn compact(v: f64, d: Option<u32>, lang: &str) -> String {
    let a = v.abs();
    let u = if a >= 1e9 {
        1e9
    } else if a >= 1e6 {
        1e6
    } else if a >= 1e4 {
        1e3
    } else {
        return crate::spec::num_text(v, d, 1.0, lang);
    };
    let x = v / u;
    let d = u32::from((x - x.floor()).abs() >= 1e-9);
    crate::spec::num_text(v, Some(d), u, lang)
}

/// Most dashes one call draws.
pub(crate) const MAX_DASHES: usize = 4000;

/// A dashed polyline as line primitives (`on` pixels drawn, `off` skipped, the pattern carried
/// across corners), at most [`MAX_DASHES`]; pushed onto `out`.
pub(crate) fn dashes(
    out: &mut Vec<Prim>,
    points: &[(f64, f64)],
    stroke: &str,
    width: f64,
    on: f64,
    off: f64,
) {
    let mut phase = 0.0;
    let mut n = 0;
    let period = on + off;
    if on.partial_cmp(&0.0) != Some(std::cmp::Ordering::Greater) || off.is_nan() || off < 0.0 {
        return;
    }
    for w in points.windows(2) {
        if n >= MAX_DASHES {
            break;
        }
        let [a, b] = w else { continue };
        let (dx, dy) = (b.0 - a.0, b.1 - a.1);
        let len = (dx * dx + dy * dy).sqrt();
        if len.partial_cmp(&0.0) != Some(std::cmp::Ordering::Greater) || !len.is_finite() {
            continue;
        }
        let mut s = 0.0;
        while s < len && n < MAX_DASHES {
            let in_on = phase < on;
            let step = (if in_on { on - phase } else { period - phase }).min(len - s);
            if in_on {
                let (t0, t1) = (s / len, (s + step) / len);
                out.push(line(
                    a.0 + dx * t0,
                    a.1 + dy * t0,
                    a.0 + dx * t1,
                    a.1 + dy * t1,
                    stroke,
                    width,
                ));
                n += 1;
            }
            s += step;
            phase += step;
            if phase >= period - 1e-9 {
                phase = 0.0;
            }
        }
    }
}

/// The gridline styles (`gridStyle`).
pub(crate) const GRID_STYLES: &[&str] = &["solid", "dashed", "dotted"];

/// A gridline from (`x1`, `y1`) to (`x2`, `y2`) as the options draw it (`gridShow`, `gridColor`,
/// `gridWidth`, `gridStyle`: solid, dashed or dotted), else as the look does (solid, 1 px)
/// (kit.ts `gridLine`).
#[allow(clippy::too_many_arguments)]
pub(crate) fn grid_line(out: &mut Vec<Prim>, o: &Value, k: &Look, x1: f64, y1: f64, x2: f64, y2: f64) {
    let (show, width, style) = crate::identity::grid_of(k);
    if !opt_bool(o, "gridShow", show) {
        return;
    }
    let c = opt_color(o, "gridColor", &k.grid);
    let w = opt_num(o, "gridWidth", 0.5, 10.0, width);
    let s = opt_enum(o, "gridStyle", GRID_STYLES, style);
    styled_line(out, (x1, y1), (x2, y2), &c, w, s);
}

/// A line in style `s` ([`GRID_STYLES`]): one line, or dashes 4 by 3 widths, or dots 1 by 2.
pub(crate) fn styled_line(out: &mut Vec<Prim>, a: (f64, f64), b: (f64, f64), c: &str, w: f64, s: &str) {
    match s {
        "dashed" => dashes(out, &[a, b], c, w, 4.0 * w, 3.0 * w),
        "dotted" => dashes(out, &[a, b], c, w, w, 2.0 * w),
        _ => out.push(line(a.0, a.1, b.0, b.1, c, w)),
    }
}

/// The ink of an axis or zero line (`axisColor`, else the look's).
pub(crate) fn axis_ink(o: &Value, k: &Look) -> String {
    opt_color(o, "axisColor", &k.axis)
}

/// The plot area's background (`plotColor` with `plotTransparency` in percent), when one is set.
pub(crate) fn plot_back(out: &mut Vec<Prim>, o: &Value, x: f64, y: f64, w: f64, h: f64) {
    let c = opt_color(o, "plotColor", "");
    if !c.is_empty() {
        let t = opt_num(o, "plotTransparency", 0.0, 100.0, 0.0);
        out.push(plot_rect(x, y, w, h, &c, r2(1.0 - t / 100.0)));
    }
}

/// A plot area's background (`role: plot`: left out in high contrast).
pub(crate) fn plot_rect(x: f64, y: f64, w: f64, h: f64, fill: &str, opacity: f64) -> Prim {
    let mut p = rect(x, y, w, h, fill, opacity);
    if let Prim::Rect { deco, .. } = &mut p {
        deco.role = "plot";
    }
    p
}

/// The input's names of its `fields` (columns of `names`), joined by commas: an axis title.
pub(crate) fn names_of(input: &Value, fields: &[usize]) -> String {
    let l: Vec<String> = fields
        .iter()
        .filter_map(|i| input.get("names")?.get(*i)?.as_str())
        .filter(|s| !s.is_empty())
        .map(|s| s.chars().take(80).collect())
        .collect();
    l.join(", ")
}

/// The value axis's title `s` in a row above the plot from `top`; the row's height (0 without a
/// title).
pub(crate) fn title_above(out: &mut Vec<Prim>, k: &Look, s: &str, t: &TextOpts, top: f64, w: f64) -> f64 {
    if s.is_empty() {
        return 0.0;
    }
    let size = t.set.size;
    let grow = (size - k.tick).max(0.0);
    let f = fit(s, size, w - 2.0 * PAD);
    if !f.is_empty() {
        out.push(dressed(
            text(PAD, top + 6.0 + grow / 2.0, f, size, &k.text, "start"),
            t,
        ));
    }
    16.0 + grow
}

/// The height of the category axis's title row (0 without a title).
pub(crate) fn title_row(k: &Look, s: &str, t: &TextOpts) -> f64 {
    if s.is_empty() {
        0.0
    } else {
        14.0 + (t.set.size - k.tick).max(0.0)
    }
}

/// The category axis's title `s` between `x0` and `x1`, its row ending at `foot`.
pub(crate) fn title_below(out: &mut Vec<Prim>, k: &Look, s: &str, t: &TextOpts, x0: f64, x1: f64, foot: f64) {
    let size = t.set.size;
    let f = fit(s, size, x1 - x0);
    if !f.is_empty() {
        let y = foot - 5.0 - (size - k.tick).max(0.0) / 2.0;
        out.push(dressed(text(x1, y, f, size, &k.text, "end"), t));
    }
}

/// A mark with the outline the options set (`outlineShow`, `outlineColor`, `outlineWidth`).
pub(crate) fn outlined(mut p: Prim, o: &Value, k: &Look) -> Prim {
    if opt_bool(o, "outlineShow", false)
        && let Prim::Rect { deco, .. } | Prim::Circle { deco, .. } = &mut p
    {
        deco.stroke = opt_color(o, "outlineColor", &k.label);
        deco.sw = r2(opt_num(o, "outlineWidth", 0.5, 10.0, 1.0));
        deco.own = true;
    }
    p
}

// ---------------------------------------------------------------------------------------------
// Drawing (report.render, PDF export, the app's canvas)
// ---------------------------------------------------------------------------------------------

/// The input of a visual's layout from its snapshot (`chart_pack: {kind, options}`) and data:
/// one row per data row with the cells of the kind's roles in order (null when unbound).
pub fn input_of(v: &Value, ds: &Dataset, lang: &str) -> Value {
    let cp = get(v, "chart_pack");
    let kind = sk(cp, "kind");
    let multi = multi_role(kind);
    let mut cols: Vec<Option<usize>> = roles(kind)
        .iter()
        .filter(|r| multi.is_none_or(|(m, _)| m != **r))
        .map(|r| ds.cols.iter().position(|c| c.role.eq_ignore_ascii_case(r)))
        .collect();
    // a role of several fields: one cell for each, their names in `names`
    let many: Vec<usize> = multi
        .map(|(m, max)| {
            (0..ds.cols.len())
                .filter(|i| ds.cols.get(*i).is_some_and(|c| c.role.eq_ignore_ascii_case(m)))
                .take(max)
                .collect()
        })
        .unwrap_or_default();
    cols.extend(many.iter().map(|i| Some(*i)));
    let rows: Vec<Value> = if ds.empty {
        Vec::new()
    } else {
        ds.rows
            .iter()
            .map(|r| {
                Value::Array(
                    cols.iter()
                        .map(|c| c.and_then(|i| r.get(i)).cloned().unwrap_or(Value::Null))
                        .collect(),
                )
            })
            .collect()
    };
    let formats: Vec<&str> = cols
        .iter()
        .map(|c| c.and_then(|i| ds.cols.get(i)).map_or("", |c| c.fmt.as_str()))
        .collect();
    // the fields' names (Scatter+ titles its axes with them)
    let names: Vec<String> = cols
        .iter()
        .map(|c| {
            c.and_then(|i| ds.cols.get(i))
                .map_or_else(String::new, |c| c.name.chars().take(80).collect())
        })
        .collect();
    let mut input = json!({
        "rows": rows,
        "formats": formats,
        "names": names,
        "options": get(cp, "options"),
        "lang": crate::visual_words::lang_of(lang),
    });
    // the measures whose rows do not add up to their total (`Cuts::sums`)
    let mut not_adding: Vec<String> = Vec::new();
    for c in ds.cols.iter().filter(|c| c.not_adding) {
        let name: String = c.name.chars().take(80).collect();
        if SUMMED.iter().any(|r| c.role.eq_ignore_ascii_case(r)) && !not_adding.contains(&name) {
            not_adding.push(name);
        }
    }
    if !not_adding.is_empty() {
        input["notAdding"] = json!(not_adding);
    }
    // the format strings of the values whose measure has a dynamic one, row by row
    let own: Vec<Option<Vec<String>>> = cols
        .iter()
        .map(|c| {
            let c = c.filter(|c| ds.cols.get(*c).is_some_and(crate::data::Col::has_own_formats))?;
            Some(
                (0..ds.rows.len())
                    .map(|r| ds.cf(r, c).map_or_else(String::new, |f| f.fmt))
                    .collect(),
            )
        })
        .collect();
    if let Some(u) = cuts::unread_value(ds) {
        input["unread"] = u;
    }
    if !ds.empty && own.iter().any(Option::is_some) {
        input["own"] = json!(own);
    }
    // the colours a measure sets row by row (`data.row_colors`), when the data has a category: Power
    // BI gives a row its own colour only on the categories' rows
    let grouping: &[&str] = match kind {
        "waterfall" => &["category", "group", "subtotal"],
        "scatter" => &["details", "legend"],
        "mekko" => &["category", "series"],
        "gauge" => &["trend", "multiples"],
        "card" => &["category"],
        "ring" => &["category", "legend"],
        "map" => &[
            "location",
            "latitude",
            "longitude",
            "destination",
            "legend",
            map::WITHIN,
        ],
        "org" => &["id", "parent", "label"],
        "sankey" => &["source", "destination"],
        "calendar" => &["date"],
        _ => &[],
    };
    if !ds.row_colors.is_empty()
        && !ds.empty
        && ds
            .cols
            .iter()
            .any(|c| grouping.iter().any(|r| c.role.eq_ignore_ascii_case(r)))
    {
        input["fills"] = json!(ds.row_colors);
    }
    // the text cards' settings (`{part: {key: value}}`)
    if let Some(t) = cp.get("text").filter(|t| t.is_object()) {
        input["text"] = t.clone();
    }
    // today, as the snapshot resolved it (Line / Area+'s forecast from today)
    if let Some(t) = cp.get("today").and_then(Value::as_f64).filter(|t| t.is_finite()) {
        input["today"] = json!(t);
    }
    let whole = &get(v, "data")[crate::whole::KEY];
    if matches!(kind, "mekko" | "linearea") && whole.is_object() {
        input[crate::whole::KEY] = whole.clone();
    }
    // what the engine says of all of a Scatter+'s points, when it gives some of them (`crate::crowd`)
    let crowd = &get(v, "data")[crate::crowd::KEY];
    if kind == "scatter" && crowd.is_object() {
        input["crowd"] = crowd.clone();
        input["figures"] = get(crowd, "figures").clone();
    }
    // the measures of Scatter+'s thresholds, each its values row by row (`bands::thresholds`)
    if kind == "scatter" && !ds.empty {
        let of = |role: &str, most: usize| -> Vec<Value> {
            let own = ds.cols.iter().enumerate();
            own.filter(|(_, c)| c.role.eq_ignore_ascii_case(role))
                .take(most)
                .map(|(i, _)| {
                    ds.rows
                        .iter()
                        .map(|r| r.get(i).cloned().unwrap_or(Value::Null))
                        .collect()
                })
                .collect()
        };
        let most = bands::MAX_THRESHOLDS;
        let (x, y) = (of("xThresholds", most), of("yThresholds", most));
        // (and those of its zones' names and colours: `bands::told`)
        let (names, colors) = (
            of("zoneNames", bands::MAX_ZONES),
            of("zoneColors", bands::MAX_ZONES),
        );
        if ![&x, &y, &names, &colors].iter().all(|l| l.is_empty()) {
            input["limits"] = json!({"x": x, "y": y, "names": names, "colors": colors});
        }
    }
    // the value a ranking of cards compares with
    let previous = ds
        .cols
        .iter()
        .position(|c| kind == "card" && c.role.eq_ignore_ascii_case("previous"));
    if let Some(p) = previous {
        input["previous"] = if ds.empty {
            json!([])
        } else {
            ds.rows
                .iter()
                .map(|r| r.get(p).cloned().unwrap_or(Value::Null))
                .collect()
        };
    }
    if multi.is_some() {
        // the first role's field name (the Waterfall+'s category axis title)
        input["categoryName"] = json!(names.first().cloned().unwrap_or_default());
        let names: Vec<&str> = many
            .iter()
            .map(|i| ds.cols.get(*i).map_or("", |c| c.name.as_str()))
            .collect();
        input["names"] = json!(names);
        // highlighted: each row's parts of the role's fields
        if let (Some(h), false) = (&ds.hl, ds.empty) {
            let parts: Vec<Value> = (0..ds.rows.len())
                .map(|r| {
                    Value::Array(
                        many.iter()
                            .map(|c| h.get(r).and_then(|x| x.get(*c)).cloned().unwrap_or(Value::Null))
                            .collect(),
                    )
                })
                .collect();
            input["highlights"] = Value::Array(parts);
        }
        return input;
    }
    // another visual's selection highlighting this one: the measure's highlighted parts
    let measure =
        measure_role(kind).and_then(|r| ds.cols.iter().position(|c| c.role.eq_ignore_ascii_case(r)));
    if let (Some(h), Some(m), false) = (&ds.hl, measure, ds.empty) {
        let parts: Vec<Value> = (0..ds.rows.len())
            .map(|r| h.get(r).and_then(|x| x.get(m)).cloned().unwrap_or(Value::Null))
            .collect();
        input["highlights"] = Value::Array(parts);
    }
    input
}

/// Which totals BIcraft Matrix `v` draws, and their name, for its report in words.
pub(crate) fn matrix_totals_shown(v: &Value, ctx: &Ctx<'_>) -> crate::tables::TotalsShown {
    let input = json!({"options": get(get(v, "chart_pack"), "options"), "lang": ctx.own_lang});
    let o = options_of(&input);
    crate::tables::TotalsShown::of_ours(
        opt_bool(o, "rowSubtotals", true),
        opt_bool(o, "columnSubtotals", true),
        pivot::total_name(&input),
    )
}

/// The first figure BIcraft Card `v` shows, as it is written there; `None`: it makes a card for each value of a
/// category.
pub(crate) fn card_figure(v: &Value, ds: &Dataset, ctx: &Ctx<'_>) -> Option<String> {
    let mut input = input_of(v, ds, &ctx.own_lang);
    input["theme"] = crate::spec::theme_value(v, ctx);
    input["locale"] = json!(ctx.locale);
    card::figure(&input)
}

/// The body of a visual of the pack: its layout over its data, drawn as its TypeScript draws
/// it in Power BI (unselected, every node as its saved collapse state says); what it leaves out
/// past its limits, in English.
pub(crate) fn body(
    cv: &mut Canvas,
    v: &Value,
    ds: &Dataset,
    b: Bx,
    ctx: &Ctx<'_>,
) -> Result<Option<String>, String> {
    let kind = sk(get(v, "chart_pack"), "kind");
    if !KINDS.contains(&kind) {
        return Err(format!("unknown chart pack kind `{}`", clip(kind, 40)));
    }
    let mut input = input_of(v, ds, &ctx.own_lang);
    input["theme"] = crate::spec::theme_value(v, ctx);
    input["locale"] = json!(ctx.locale);
    input["first"] = json!(ctx.scrolled_to());
    input["legendFirst"] = json!(ctx.scrolled_legend());
    if crate::reads_rtl(v) {
        crate::direction::set(&mut input["options"], "styleDirection");
    }
    if kind == "slicer" {
        slicer::add_input(&mut input, v);
    }
    // the rows past these are read as the reader scrolls: nothing is left out
    if matches!(kind, "slicer" | "card")
        && ctx.reads_further()
        && let Some(all) = ds.total_rows
        && let Some(o) = input.as_object_mut()
    {
        o.remove("unread");
        let all = all.max(ds.offset.saturating_add(ds.rows.len()));
        o.insert("window".into(), json!({"offset": ds.offset, "all": all}));
    }
    join_spellings(&mut input, kind, ctx.identity);
    spell(&mut input, kind, ctx.identity);
    if kind == "matrix" {
        input["firstAcross"] = json!(ctx.scrolled_across());
        input["sort"] = pivot::sort_input(v);
        let pivot = pivot::Pivot::read(&mut input, ds, ctx);
        let out = layout(kind, &input, f64::from(b.w), f64::from(b.h));
        pivot.draw(cv, &input, &out, v, ds, ctx);
        table::scroll_regions(cv, ctx, &out.scroll, 0);
        cv.zones = out.zones;
        return Ok(out.cuts.note());
    }
    if kind == "slicer" {
        // its items are choices, not data points: a click filters the page
        let out = layout(kind, &input, f64::from(b.w), f64::from(b.h));
        crate::own_hits::draw(cv, &out.prims, &[], v, ds, &[], ctx);
        slicer::hits(cv, &input, &out, ds, ctx);
        table::scroll_regions(cv, ctx, &out.scroll, 0);
        cv.zones = out.zones;
        return Ok(out.cuts.note());
    }
    if kind == "org" {
        // where the reader moved a tree larger than the visual; nowhere yet: its own start
        let name = ctx.ix.page_visual().1;
        for (k, key) in [
            ("first", name.clone()),
            ("firstAcross", crate::hits::across_key(&name)),
        ] {
            input[k] = ctx.scroll.get(&key).map_or(Value::Null, |n| json!(n));
        }
        if !input["options"].is_object() {
            input["options"] = json!({});
        }
        input["options"]["whole"] = json!(ctx.whole_trees);
        // a file has no button to press
        input["options"]["still"] = json!(!ctx.ix.on());
    }
    if kind == "scatter" {
        input["asks"] = json!(ctx.ix.on());
        // (its labels may be those of the points selected)
        input["selected"] = json!(ctx.ix.rows_selected(MAX_SELECTED));
    }
    if matches!(kind, "gauge" | "ring") {
        crate::item_scroll::Reader::add(&mut input, ctx);
    }
    if kind == "map" {
        map::add_input(&mut input, ds, ctx);
    }
    let mut out = layout(kind, &input, f64::from(b.w), f64::from(b.h));
    crate::legends::push_bar(&mut out.prims, out.legend.as_ref(), ctx);
    let mut targets = targets(kind, &input, &out, ds, ctx);
    if let Some(area) = out.plot.filter(|_| ctx.ix.on()) {
        linearea::stops(cv, (kind, &input, &out), area, &mut targets, ds, ctx);
    }
    // the columns of the selection ids (the TypeScript's `idOf` columns)
    let id_roles: &[&str] = match kind {
        "org" => &["id"],
        "venn" => &["set"],
        "mekko" => &["category", "series"],
        "calendar" => &["date"],
        "scatter" => &["details", "legend"],
        "linearea" => &["axis", "series"],
        "waterfall" => &["category", "group", "subtotal"],
        "gauge" => &["trend", "multiples"],
        "card" => &["category"],
        "ring" => &["category", "around", "multiples"],
        "map" => &["location", "latitude", "longitude", "destination", "legend"],
        _ => &["source", "destination", "steps"],
    };
    let ids = crate::own_hits::id_cols(ds, id_roles);
    crate::own_hits::draw(cv, &out.prims, &targets, v, ds, &ids, ctx);
    if kind == "org" {
        pictures(cv, &input, &out);
        reset_region(cv, &out, ctx);
    }
    if kind == "map" {
        map::region(cv, &out, ctx);
    }
    crate::legends::regions(cv, out.legend.as_ref(), ctx);
    table::scroll_regions(cv, ctx, &out.scroll, 0);
    cv.zones = out.zones;
    Ok(out.cuts.note())
}

/// Most pixels decoded for the pictures of one organization chart; the nodes past it keep their
/// placeholder.
const MAX_PICTURE_PIXELS: u64 = 64_000_000;

/// Draws an organization chart's pictures over their avatars, clipped round, as its TypeScript
/// does: those inside their `data:` URL only ([`org::is_picture`]), so nothing is ever fetched. A
/// broken one leaves the avatar's letter.
fn pictures(cv: &mut Canvas, input: &Value, out: &Out) {
    let rows = rows_of(input, cuts::MAX_ROWS);
    // a small picture's worth of pixels a device pixel: sharp when a PDF or an SVG is zoomed in
    let density = cv.scale.clamp(0.1, 16.0) * if cv.recording() { 4.0 } else { 1.0 };
    let mut left = MAX_PICTURE_PIXELS;
    let mut done: std::collections::HashMap<&str, Option<tiny_skia::Pixmap>> = Default::default();
    for h in &out.hits {
        if h.get("picture").and_then(Value::as_bool) != Some(true) {
            continue;
        }
        let at = |k: &str| {
            h.get(k)
                .and_then(Value::as_u64)
                .and_then(|n| usize::try_from(n).ok())
        };
        let url = at("row")
            .and_then(|r| rows.get(r))
            .and_then(|r| r.get(4))
            .and_then(Value::as_str);
        let (Some(url), Some(Prim::Circle { cx, cy, r, .. })) =
            (url, at("avatar").and_then(|a| out.prims.get(a)))
        else {
            continue;
        };
        let (cx, cy, r) = (*cx as f32, *cy as f32, *r as f32);
        let img = done.entry(url).or_insert_with(|| {
            if left == 0 {
                return None;
            }
            let img = crate::imgs::picture(url)?;
            left = left.saturating_sub(u64::from(img.width()) * u64::from(img.height()));
            // every avatar of a chart has one size
            crate::imgs::round(&img, (2.0 * r * density).ceil() as u32)
        });
        if let Some(img) = img {
            cv.image(img, cx - r, cy - r, 2.0 * r, 2.0 * r, 1.0);
        }
    }
}

/// Records where the button that takes a moved tree back to its start is, for the app, which lays
/// its own over it (`crates/ui/src/visual_scroll.rs`): the position is the reader's view state.
fn reset_region(cv: &mut Canvas, out: &Out, ctx: &Ctx<'_>) {
    let button = out
        .hits
        .iter()
        .find(|h| h.get("reset").is_some())
        .and_then(|h| h.get("prim"))
        .and_then(Value::as_u64)
        .and_then(|p| out.prims.get(usize::try_from(p).ok()?));
    if let Some(shape) = button.and_then(|p| crate::own_hits::shapes_of(p).into_iter().next()) {
        cv.hit(
            ctx.ix
                .hit(shape, ctx.ix.menu("tree_reset", json!({})), Vec::new()),
        );
    }
}

/// What each hit of a layout selects and shows, as the visual's TypeScript (`*_visual.ts`
/// `point`) does: an org chart node its row, a Venn circle every row of its set (a region shows
/// its count only), a Marimekko segment and a calendar day their row, a Sankey link its source
/// and destination's rows and a node every row it is in. An org chart's collapse button selects
/// nothing: its click sends `view.interact` `tree_toggle` for its node (the TypeScript's `flip`),
/// which the app saves as `tree.toggled` (`visual.toggle_node`).
fn targets(
    kind: &str,
    input: &Value,
    out: &Out,
    ds: &Dataset,
    ctx: &Ctx<'_>,
) -> Vec<crate::own_hits::Target> {
    let mut list = match kind {
        "waterfall" => waterfall::targets(input, out, ds, ctx),
        "gauge" => gauge::targets(out, ds, ctx),
        "card" => card::targets(out, ds, ctx),
        "map" => map::targets(out, ds, ctx),
        "ring" => ring::targets(out, ds, ctx),
        _ => row_targets(kind, input, out, ds, ctx),
    };
    let measure = measure_role(kind).and_then(|r| crate::own_hits::role_col(ds, r));
    for t in list.iter_mut().filter(|t| t.measure.is_none()) {
        t.measure = measure;
    }
    list
}

/// [`targets`] of the kinds without their own.
fn row_targets(
    kind: &str,
    input: &Value,
    out: &Out,
    ds: &Dataset,
    ctx: &Ctx<'_>,
) -> Vec<crate::own_hits::Target> {
    use crate::own_hits::{Target, num_text, role_col, tip_line, word};
    let rows = rows_of(input, 100_000);
    let col = |role: &str| role_col(ds, role);
    let text_at = |r: usize, k: usize| cell_text(rows.get(r).and_then(|x| x.get(k)));
    let field = |k: usize, en: &'static str| {
        let role = roles(kind).get(k).copied().unwrap_or("");
        col(role)
            .and_then(|c| ds.cols.get(c))
            .map(|c| c.name.clone())
            .filter(|n| !n.is_empty())
            .unwrap_or_else(|| word(ctx, en))
    };
    let num = |h: &Value, k: &str| h.get(k).and_then(Value::as_f64).unwrap_or(f64::NAN);
    let s = |h: &Value, k: &str| h.get(k).map(|x| cell_text(Some(x))).unwrap_or_default();
    // the drawn Venn sets' names, by their index in the layout
    let mut sets: Vec<String> = Vec::new();
    if kind == "venn" {
        for h in &out.hits {
            if let (Some(j), Some(r)) = (
                h.get("set").and_then(Value::as_u64),
                h.get("row").and_then(Value::as_u64),
            ) {
                let j = usize::try_from(j).unwrap_or(usize::MAX).min(8);
                if sets.len() <= j {
                    sets.resize(j + 1, String::new());
                }
                if let Some(x) = sets.get_mut(j) {
                    *x = text_at(usize::try_from(r).unwrap_or(usize::MAX), 1);
                }
            }
        }
    }
    let paths = if kind == "sankey" {
        sankey::Paths::of(&rows)
    } else {
        sankey::Paths::default()
    };
    let days = if kind == "calendar" {
        calendar::rows_by_day(&rows)
    } else {
        HashMap::new()
    };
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
        let one = |r: Option<usize>| r.map(|r| vec![r]).unwrap_or_default();
        let at = |c: Option<usize>| row.map(|r| tip_line(ds, c, r, ctx)).unwrap_or_default();
        // the Tooltips well's fields, after the point's own lines
        let extra = |r: Option<usize>| r.map(|r| tooltip_lines(ds, r, ctx)).unwrap_or_default();
        let (rows_sel, tip): (Vec<usize>, Vec<(String, String)>) = match kind {
            // the button that takes the tree back ([`reset_region`])
            "org" if h.get("reset").is_some() => continue,
            "org" => {
                if h.get("toggle").and_then(Value::as_bool) == Some(true) {
                    // the collapse button (its dot, then its sign): a click toggles the node,
                    // `view.interact` `tree_toggle` (the app saves it, `visual.toggle_node`)
                    let open =
                        matches!(out.prims.get(prim + 1), Some(Prim::Text { text, .. }) if text == "−");
                    let label = row.map(|r| text_at(r, 2)).filter(|s| !s.is_empty());
                    let id = s(h, "id");
                    let what = if open {
                        word(ctx, "Collapse")
                    } else {
                        word(ctx, "Expand")
                    };
                    list.push(Target {
                        prims: vec![prim, prim + 1],
                        tip: vec![(what, label.unwrap_or_else(|| id.clone()))],
                        send: Some(json!({"action": "tree_toggle", "id": id})),
                        ..Target::default()
                    });
                    continue;
                }
                let mut tip = at(col("label"));
                tip.extend(at(col("id")));
                tip.extend(at(col("parent")));
                tip.extend(at(col("value")));
                (one(row), tip)
            }
            "venn" => {
                let items = (word(ctx, "Items"), num_text(ds, None, num(h, "n"), ctx));
                match h.get("set").and_then(Value::as_u64) {
                    Some(_) => {
                        let name = row.map(|r| text_at(r, 1)).unwrap_or_default();
                        let members: Vec<usize> =
                            (0..rows.len()).filter(|r| text_at(*r, 1) == name).collect();
                        let mut tip = at(col("set"));
                        tip.push(items);
                        (members, tip)
                    }
                    None => {
                        let m = h.get("region").and_then(Value::as_u64).unwrap_or(0);
                        let (mut inside, mut outside) = (Vec::new(), Vec::new());
                        for (j, n) in sets.iter().enumerate() {
                            if m & (1 << j) != 0 {
                                inside.push(n.clone());
                            } else {
                                outside.push(n.clone());
                            }
                        }
                        let mut name = inside.join(" ∩ ");
                        if !outside.is_empty() {
                            name.push_str(&format!(
                                " ({})",
                                crate::visual_words::fill(&ctx.ui_lang, "not {0}", &[&outside.join(", ")])
                            ));
                        }
                        (Vec::new(), vec![(word(ctx, "Region"), name), items])
                    }
                }
            }
            "mekko" => {
                let mut tip = at(col("category"));
                tip.extend(at(col("series")));
                tip.extend(at(col("value")));
                if h.get("other").is_some() {
                    // several rows' values, under a category or a series named Other
                    tip.push((field(0, "Category"), s(h, "categoryLabel")));
                    if col("series").is_some() {
                        tip.push((field(1, "Series"), s(h, "seriesLabel")));
                    }
                    tip.push((
                        field(2, "Value"),
                        num_text(ds, col("value"), num(h, "value"), ctx),
                    ));
                }
                let share = num(h, "share");
                if share.is_finite() {
                    let pct = crate::fmt::ColFmt {
                        fmt: "0.0%".into(),
                        kind: String::new(),
                        data_type: "double".into(),
                    };
                    tip.push((
                        word(ctx, "Share of the category"),
                        crate::fmt::fmt_cell(&json!(share), Some(&pct), &ctx.loc, false),
                    ));
                }
                tip.extend(extra(row));
                (one(row), tip)
            }
            "calendar" => {
                let mut tip = at(col("date"));
                if let Some(vc) = col("value") {
                    let name = ds.cols.get(vc).map(|c| c.name.clone()).unwrap_or_default();
                    let v = num(h, "value");
                    // a day that one row gives keeps the format of its value
                    let own = row
                        .filter(|r| cell_num(ds.rows.get(*r).and_then(|x| x.get(vc))) == Some(v))
                        .and_then(|r| crate::own_hits::cell_text(ds, vc, r, ctx));
                    tip.push((name, own.unwrap_or_else(|| num_text(ds, Some(vc), v, ctx))));
                }
                // every row of the day: a date may have its hours
                let day = h.get("day").and_then(Value::as_i64);
                let sel = day.and_then(|z| days.get(&z)).cloned();
                (sel.unwrap_or_else(|| one(row)), tip)
            }
            // the words that draw the points the other way
            "scatter" if h.get("drawing").is_some() => {
                let what = match sk(h, "drawing") {
                    "points" => "Show the points",
                    _ => "Show the heat map",
                };
                list.push(Target {
                    prims: vec![prim],
                    tip: vec![(String::new(), word(ctx, what))],
                    send: Some(json!({"action": "scatter_drawing", "drawing": sk(h, "drawing")})),
                    ..Target::default()
                });
                continue;
            }
            "scatter" => match h.get("rows").and_then(Value::as_array) {
                // a density cell: its rows, and how many points it holds
                Some(all) => {
                    let sel: Vec<usize> = all
                        .iter()
                        .filter_map(|r| r.as_u64().and_then(|r| usize::try_from(r).ok()))
                        .collect();
                    let mut tip = Vec::new();
                    if h.get("zone").is_some() {
                        tip.push((word(ctx, "Zone"), s(h, "zone")));
                    }
                    tip.push((word(ctx, "Points"), num_text(ds, None, num(h, "n"), ctx)));
                    let lead = get(h, "lead");
                    if let (Some(name), Some(n)) = (lead.get(0).and_then(Value::as_str), lead.get(1)) {
                        let n = num_text(ds, None, n.as_f64().unwrap_or(0.0), ctx);
                        tip.push((word(ctx, "Most of them"), format!("{name} ({n})")));
                    }
                    if let Some(c) = col("cellColors").filter(|_| num(h, "value").is_finite()) {
                        let name = ds.cols.get(c).map(|c| c.name.clone()).unwrap_or_default();
                        let said = crate::visual_words::fill(&ctx.ui_lang, "Average of {0}", &[&name]);
                        tip.push((said, num_text(ds, Some(c), num(h, "value"), ctx)));
                    }
                    for (role, key) in [("x", "x"), ("y", "y")] {
                        let ends = get(h, key);
                        let of = |i: usize| ends.get(i).and_then(Value::as_f64);
                        if let (Some(c), Some(a), Some(b)) = (col(role), of(0), of(1)) {
                            let name = ds.cols.get(c).map(|c| c.name.clone()).unwrap_or_default();
                            let (a, b) = (num_text(ds, Some(c), a, ctx), num_text(ds, Some(c), b, ctx));
                            tip.push((name, if a == b { a } else { format!("{a} – {b}") }));
                        }
                    }
                    let part = h.get("part").filter(|p| p.is_object()).cloned();
                    if let Some(more) = h.get("more").and_then(Value::as_array) {
                        // a zone's name: its swatch, its words and its number in the zone
                        let more = more.iter().filter_map(|p| usize::try_from(p.as_u64()?).ok());
                        list.push(Target {
                            rows: sel,
                            prims: std::iter::once(prim).chain(more).collect(),
                            tip,
                            part,
                            ..Target::default()
                        });
                        continue;
                    }
                    if part.is_some() {
                        list.push(Target {
                            prims: vec![prim],
                            tip,
                            part,
                            faded: h.get("fade").and_then(Value::as_bool) == Some(true),
                            ..Target::default()
                        });
                        continue;
                    }
                    (sel, tip)
                }
                None => {
                    let mut tip = at(col("details"));
                    for role in ["legend", "x", "y", "size"] {
                        tip.extend(at(col(role)));
                    }
                    if h.get("zone").is_some() {
                        tip.push((word(ctx, "Zone"), s(h, "zone")));
                    }
                    tip.extend(extra(row));
                    (one(row), tip)
                }
            },
            "linearea" => {
                if let Some(tip) = h.get("tip").and_then(Value::as_array) {
                    // a mark of events: nothing to select, its own words
                    let part = |l: &Value, i: usize| {
                        l.get(i).and_then(Value::as_str).unwrap_or_default().to_string()
                    };
                    list.push(Target {
                        prims: vec![prim],
                        tip: tip.iter().map(|l| (part(l, 0), part(l, 1))).collect(),
                        event: Some(s(h, "link")),
                        events: out.events.get(&prim).cloned(),
                        ..Target::default()
                    });
                    continue;
                }
                if h.get("line").is_some() {
                    // a whole line (too many points for one target each): its series' rows
                    let name = row.map(|r| text_at(r, 1)).unwrap_or_default();
                    let sel = (0..rows.len()).filter(|r| text_at(*r, 1) == name).collect();
                    (sel, at(col("series")))
                } else if h.get("other").is_some() {
                    // several series' values: no row of its own
                    let mut tip = at(col("axis"));
                    tip.push((field(1, "Series"), word(ctx, "Other")));
                    tip.push((
                        field(2, "Value"),
                        num_text(ds, col("value"), num(h, "value"), ctx),
                    ));
                    (Vec::new(), tip)
                } else {
                    let mut tip = at(col("axis"));
                    for role in ["series", "value", "value2"] {
                        tip.extend(at(col(role)));
                    }
                    tip.extend(extra(row));
                    (one(row), tip)
                }
            }
            _ => {
                let wc = col("weight");
                let value = |x: f64| num_text(ds, wc, x, ctx);
                if h.get("link").is_some() {
                    let (src, dst) = (s(h, "source"), s(h, "target"));
                    // the rows whose path runs through the link (G113: through their steps)
                    let sel = paths.links.get(&(src, dst)).cloned().unwrap_or_default();
                    let tip = vec![
                        (field(0, "Source"), s(h, "sourceLabel")),
                        (field(1, "Destination"), s(h, "targetLabel")),
                        (field(2, "Weight"), value(num(h, "value"))),
                    ];
                    (sel, tip)
                } else {
                    let name = s(h, "name");
                    let sel = paths.nodes.get(&name).cloned().unwrap_or_default();
                    let mut tip = vec![(word(ctx, "Node"), s(h, "label"))];
                    for (k, en) in [("inflow", "Incoming"), ("outflow", "Outgoing")] {
                        let x = num(h, k);
                        if x > 0.0 {
                            tip.push((word(ctx, en), value(x)));
                        }
                    }
                    (sel, tip)
                }
            }
        };
        // what is drawn with the mark (an org chart's bar, avatar and texts) goes with it
        let more = h.get("more").and_then(Value::as_array).into_iter().flatten();
        let more = more.filter_map(|p| usize::try_from(p.as_u64()?).ok());
        list.push(Target {
            rows: rows_sel,
            prims: vec![prim],
            with: more.collect(),
            at: Vec::new(),
            tip,
            faded: h.get("fade").and_then(Value::as_bool) == Some(true),
            ..Target::default()
        });
    }
    list.extend(out.under.iter().map(|(prim, row, faded)| Target {
        rows: vec![*row],
        prims: vec![*prim],
        faded: *faded,
        under: true,
        ..Target::default()
    }));
    list
}

#[cfg(test)]
#[path = "chart_pack_tests.rs"]
mod tests;

#[cfg(test)]
#[path = "chart_pack_org_tests.rs"]
mod org_tests;
