//! Slicers drawn like Power BI Desktop 2.158: the classic slicer in each of its modes (vertical
//! list with check boxes, "Select all", search box and hierarchy chevrons; horizontal tiles;
//! dropdown; between / less-or-equal / greater-or-equal with the two inputs and the slider;
//! relative date), the new list slicer (`listSlicer`), the button slicer
//! (`advancedSlicerVisual`) and the text slicer (`textSlicer`).
//!
//! Geometry and colours were measured on Desktop's own rendering (`oracles/render-oracle`, the
//! slicer pages of `docs/dev/render.md`, "Slicers"); positions are in body pixels, the body being the visual
//! inside its container padding (5 px for slicers).

use std::collections::HashSet;

use bicraft_locale::collation::TextIdentity;
use serde_json::{Value, json};

use crate::bodies::unread;
use crate::canvas::{Anchor, Base, Canvas, Rgb, Text, poly, svg_path};
use crate::charts::Bx;
use crate::data::{Col, Ctx, Dataset, Fmt, PT, SelKey, arr, clampf, cmp_raw, fin, get, key_of, sel_key, sk};
use crate::fmt::{fmt_cell, is_iso_date, iso_days};
use crate::fonts::Font;
use crate::hits::{Check, HitAction, HitShape};
use crate::slicer_levels::{Chosen, Node, Open};

/// Most items a slicer lists (rows of a list, tiles, buttons): the rows the snapshot gives a
/// visual (`SnapshotLimits::data_rows_per_visual`, 1,000), reached by scrolling (#35).
const MAX_ITEMS: usize = 1000;
/// The strip of a slicer's scroll bar at the right of its items, and its thumb's width.
const BAR_W: f32 = 10.0;
const THUMB_W: f32 = 5.5;
/// A button slicer's least tile height: past it the rows of tiles scroll (BIcraft's choice;
/// Desktop's not observed).
const MIN_TILE_H: f32 = 32.0;
/// Most selected values read.
const MAX_SELECTED: usize = 1000;
/// The values a single-value slider steps through (Learn: the what-if slider shows at most
/// 1,000).
const SLIDER_VALUES: usize = 1000;

// Desktop 2.158 classic look (a report without a theme); a theme's foreground replaces the
// greys.
const HEADER_C: Rgb = Rgb(0, 0, 0);
const ITEM_C: Rgb = Rgb(0x66, 0x66, 0x66);
const BOX_ON_C: Rgb = Rgb(0x21, 0x21, 0x21);
/// A Fluent 2 slicer's unselected box or ring (Desktop 2.160.1233.0, docs/dev/render.md, "Line shapes, tables and
/// slicers under Fluent 2").
const FLUENT_BOX_C: Rgb = Rgb(0x79, 0x77, 0x75);
const PARTIAL_C: Rgb = Rgb(0xc8, 0xc8, 0xc8);
const INPUT_BORDER_C: Rgb = Rgb(0xea, 0xea, 0xea);
const DISABLED_C: Rgb = Rgb(0xb2, 0xb2, 0xb2);
const CHEVRON_C: Rgb = Rgb(0x6e, 0x6e, 0x6e);
const EXPAND_C: Rgb = Rgb(0x82, 0x80, 0x7e);
const SEARCH_C: Rgb = Rgb(0x75, 0x75, 0x75);
const RULE_C: Rgb = Rgb(0xd7, 0xd7, 0xd7);
const TILE_ON_C: Rgb = Rgb(0x33, 0x33, 0x33);
const NEW_TEXT_C: Rgb = Rgb(0x33, 0x33, 0x33);
const BUTTON_BORDER_C: Rgb = Rgb(0xaa, 0xaa, 0xaa);
const FIELD_C: Rgb = Rgb(0xea, 0xea, 0xea);
const ARROW_C: Rgb = Rgb(0xc2, 0xc2, 0xc2);

/// The labels Desktop shows in its UI language: the snapshot's `ui.strings` when it has them,
/// else (relative-date and text-slicer words it does not carry yet) by the model culture.
struct Words {
    select_all: String,
    search: String,
    all: String,
    multiple: String,
    last: String,
    select: String,
    no_filter: String,
    enter: String,
    fr: bool,
}

fn words(ctx: &Ctx<'_>) -> Words {
    // Desktop's UI language (the snapshot's `ui`), else the formatting culture's
    let lang = if ctx.ui_lang.is_empty() {
        &ctx.loc.tag
    } else {
        &ctx.ui_lang
    }
    .to_ascii_lowercase();
    let fr = lang.split(['-', '_']).next() == Some("fr");
    let pick = |key: &str, en: &str, frs: &str| ctx.t(key, if fr { frs } else { en });
    Words {
        select_all: pick("select_all", "Select all", "Sélectionner tout"),
        search: pick("search", "Search", "Rechercher"),
        all: pick("all", "All", "Tout"),
        multiple: pick(
            "multiple_selections",
            "Multiple selections",
            "Plusieurs sélections",
        ),
        last: pick("relative_last", "Last", "Dernier"),
        select: pick("relative_select", "Select", "Sélectionner"),
        no_filter: pick("no_filters_applied", "No active filter", "Aucun filtre actif"),
        enter: pick("text_slicer_enter", "Enter", "Entrée"),
        fr,
    }
}

/// Colours of one slicer: Desktop's classic greys, or the theme's foreground.
#[derive(Clone, Copy)]
struct Pal {
    header: Rgb,
    item: Rgb,
    /// An unselected check box's outline (the item colour, Fluent 2's grey).
    item_box: Rgb,
    on: Rgb,
    value: Rgb,
    /// The items' and the header's text size (px) and background (`items`, `header`).
    item_px: f32,
    head_px: f32,
    item_bg: Option<Rgb>,
    head_bg: Option<Rgb>,
}

/// The slicer's colours: the look's, then the report's `items` and `header` formatting
/// (`format.slicer_items`, `format.slicer_header`: color, background, font_size).
fn pal(ctx: &Ctx<'_>, st: &State) -> Pal {
    let base = if ctx.classic {
        // a theme's colour classes replace the greys: `foreground` the header and the values,
        // `foregroundNeutralSecondary` the items (Microsoft Learn, structural colours)
        let k = ctx.classes;
        (
            k.fg.unwrap_or(HEADER_C),
            k.secondary.unwrap_or(ITEM_C),
            k.fg.unwrap_or(BOX_ON_C),
            k.fg.unwrap_or(HEADER_C),
        )
    } else {
        (ctx.fg, ctx.fg, ctx.fg, ctx.fg)
    };
    let (it, hd) = (get(&st.look, "slicer_items"), get(&st.look, "slicer_header"));
    let size = |v: &Value, d: f32| fin(get(v, "font_size")).map_or(d, |p| clampf(p as f32, 5.0, 60.0) * PT);
    let item = Rgb::from_value(get(it, "color")).unwrap_or(base.1);
    Pal {
        header: Rgb::from_value(get(hd, "color")).unwrap_or(base.0),
        item,
        item_box: item,
        on: if get(it, "color").is_null() { base.2 } else { item },
        value: Rgb::from_value(get(it, "color")).unwrap_or(base.3),
        item_px: size(it, 10.0 * PT),
        head_px: size(hd, 9.0 * PT),
        item_bg: Rgb::from_value(get(it, "background")),
        head_bg: Rgb::from_value(get(hd, "background")),
    }
}

fn base_text(cv: &mut Canvas, ctx: &Ctx<'_>, s: &str, f: Font, c: Rgb, x: f32, y: f32, a: Anchor) -> f32 {
    cv.text(
        ctx.fonts,
        &Text::new(s, f, c).anchor(a).base(Base::Alphabetic),
        x,
        y,
    )
}

/// The slicer state the snapshot gives (`docs/dev/interface.md`, "Slicer fields").
struct State {
    mode: String,
    /// The mode was given by the snapshot (else guessed from the type, data and size).
    explicit: bool,
    sel: HashSet<SelKey>,
    /// Which texts are one value in the model's language.
    identity: TextIdentity,
    sel_raw: Vec<Value>,
    inverted: bool,
    search: String,
    single: Option<bool>,
    /// Single select (`selection.strictSingleSelect`): one item, drawn with radio buttons.
    strict: bool,
    select_all: bool,
    search_box: bool,
    header_show: Option<bool>,
    range: Value,
    domain: Value,
    /// A what-if parameter's default value (the single-value slider with nothing selected).
    default: Value,
    relative: Value,
    /// Of a slicer of several fields: what is chosen and which items are open.
    chosen: Chosen,
    open: Open,
    /// The visual's format (its `slicer_items` and `slicer_header`).
    look: Value,
}

fn state(v: &Value, default_mode: &str, ctx: &Ctx<'_>) -> State {
    let sl = get(v, "slicer");
    let sm = sk(sl, "mode").to_ascii_lowercase();
    let mode = match sm.as_str() {
        "" => default_mode.to_string(),
        "tile" | "tiles" => "tiles".into(),
        m => m.to_string(),
    };
    let sel_raw: Vec<Value> = arr(get(sl, "selected"))
        .iter()
        .take(MAX_SELECTED)
        .cloned()
        .collect();
    State {
        explicit: !sm.is_empty(),
        mode,
        sel: sel_raw.iter().map(|x| sel_key(ctx.identity, x)).collect(),
        identity: ctx.identity,
        sel_raw,
        inverted: get(sl, "inverted") == &Value::Bool(true),
        search: sk(sl, "search").chars().take(200).collect(),
        single: get(sl, "single_select").as_bool(),
        strict: get(sl, "strict_single") == &Value::Bool(true),
        select_all: get(sl, "select_all") == &Value::Bool(true),
        search_box: get(sl, "search_box") == &Value::Bool(true),
        header_show: get(sl, "header_show").as_bool(),
        range: get(sl, "range").clone(),
        domain: get(sl, "domain").clone(),
        default: get(sl, "default").clone(),
        relative: get(sl, "relative").clone(),
        chosen: Chosen::of(
            arr(get(sl, "paths")),
            get(sl, "inverted") == &Value::Bool(true),
            ctx.identity,
        ),
        open: Open::of(get(sl, "open"), ctx.identity),
        look: get(v, "format").clone(),
    }
}

impl State {
    /// Whether nothing is chosen.
    fn nothing(&self) -> bool {
        self.sel.is_empty() && self.chosen.is_empty()
    }

    fn is_on(&self, x: &Value) -> bool {
        !self.sel.is_empty() && self.sel.contains(&sel_key(self.identity, x)) != self.inverted
    }
}

/// Distinct values of column `c` in row order (at most [`MAX_ITEMS`]).
fn distinct(rows: &[Vec<Value>], c: usize) -> Vec<Value> {
    let mut seen = HashSet::new();
    let mut out = Vec::new();
    for r in rows {
        let x = r.get(c).cloned().unwrap_or(Value::Null);
        if seen.insert(key_of(&x)) {
            out.push(x);
            if out.len() >= MAX_ITEMS {
                break;
            }
        }
    }
    out
}

/// The items of slicer `v` that a reader picks one by one (a list, a dropdown or tiles over one
/// field; a range, a relative date and a text box have none), as drawn: whether only one can be
/// picked, and each value with its label and whether it is selected.
pub(crate) fn choices(v: &Value, ds: &Dataset, ctx: &Ctx<'_>) -> Option<(bool, Vec<(Value, String, bool)>)> {
    if ds.cols.len() != 1 {
        return None;
    }
    first_level(v, ds, ctx)
}

/// [`choices`], and of a slicer of several fields the items of its first one, which are those it lists.
pub(crate) fn first_level(
    v: &Value,
    ds: &Dataset,
    ctx: &Ctx<'_>,
) -> Option<(bool, Vec<(Value, String, bool)>)> {
    let default_mode = match sk(v, "type") {
        "listSlicer" => "list",
        "advancedSlicerVisual" => "tiles",
        "slicer" => "",
        _ => return None,
    };
    let st = state(v, default_mode, ctx);
    if ds.cols.is_empty() || !matches!(st.mode.as_str(), "list" | "dropdown" | "tiles") {
        return None;
    }
    let single = st.single == Some(true) || st.strict;
    if ds.cols.len() > 1 {
        let mut st = st;
        st.open = Open::of(&Value::Null, ctx.identity);
        let items = level_items(ds, &st).into_iter().map(|n| {
            let label = node_label(&n, ds, ctx);
            (
                n.path.first().cloned().unwrap_or(Value::Null),
                label,
                n.state == 1,
            )
        });
        return Some((single, items.collect()));
    }
    let cf = ds.cols.first().map(|c| c.cf());
    let items = distinct(&ds.rows, 0)
        .into_iter()
        .map(|x| {
            let t = fmt_cell(&x, cf.as_ref(), &ctx.loc, false);
            let label = if t.is_empty() { ctx.blank() } else { t };
            let on = st.is_on(&x);
            (x, label, on)
        })
        .collect();
    Some((single, items))
}

/// A slicer's items: the values held (`vals`, with their `labels`), from place `offset` among
/// `all`. The snapshot's values, or a window of them read past those (`data.offset`,
/// `visual.rows`), among every value of the result when the app reads them as the reader
/// scrolls (#35): an item not held yet is a pale line until it comes.
struct Items<'a> {
    vals: &'a [Value],
    labels: &'a [String],
    /// Of a slicer of several fields: each item with its level and its state.
    nodes: &'a [Node],
    offset: usize,
    all: usize,
}

impl<'a> Items<'a> {
    /// The scroll range: every item.
    fn len(&self) -> usize {
        self.all
    }

    /// The item at place `i`, when held.
    fn get(&self, i: usize) -> Option<(&'a Value, &'a String)> {
        let k = i.checked_sub(self.offset)?;
        Some((self.vals.get(k)?, self.labels.get(k)?))
    }

    /// The item at place `i` of a slicer of several fields, when held.
    fn node(&self, i: usize) -> Option<&'a Node> {
        self.nodes.get(i.checked_sub(self.offset)?)
    }

    /// How the item `x` at place `i` is ticked (0: not, 1: it is, 2: in part).
    fn state(&self, st: &State, i: usize, x: &Value) -> u8 {
        self.node(i).map_or_else(|| u8::from(st.is_on(x)), |n| n.state)
    }

    /// The click that chooses the item `x` at place `i`.
    fn act(&self, ctx: &Ctx<'_>, i: usize, x: &Value) -> HitAction {
        match self.node(i) {
            Some(n) => ctx.ix.slicer_item(n),
            None => ctx.ix.slicer("slicer_toggle", Some(x)),
        }
    }
}

/// The items slicer `st` of several fields shows, from the rows held (`ds`).
fn level_items(ds: &Dataset, st: &State) -> Vec<Node> {
    let window = ds.cats.as_ref();
    let whole = match window {
        Some(w) => !w.in_part,
        None => ds.total_rows.is_none_or(|n| n <= ds.rows.len()) && !ds.truncated,
    };
    let mut items = crate::slicer_levels::items(&ds.rows, ds.cols.len(), &st.open, &st.chosen, whole);
    // (the items above the first row are in the window before)
    items.drain(..window.map_or(0, |w| w.within).min(items.len()));
    items.truncate(MAX_ITEMS);
    items
}

/// The items slicer `v` of several fields shows, those of its open items under them, as
/// [`choices`] gives those of one field. `more`: the items at every level, whichever are open.
pub(crate) fn level_choices(
    v: &Value,
    ds: &Dataset,
    ctx: &Ctx<'_>,
    every: bool,
) -> Option<(bool, Vec<(Node, String)>)> {
    if ds.cols.len() < 2 {
        return None;
    }
    let (single, _) = first_level(v, ds, ctx)?;
    let mut st = state(v, "list", ctx);
    if every {
        let all = json!({"levels": vec![true; crate::slicer_levels::MAX_LEVELS]});
        st.open = Open::of(&all, ctx.identity);
    }
    let items = level_items(ds, &st);
    Some((
        single,
        items
            .into_iter()
            .map(|n| (n.clone(), node_label(&n, ds, ctx)))
            .collect(),
    ))
}

/// How item `n` reads: its own value, in the format of its level.
fn node_label(n: &Node, ds: &Dataset, ctx: &Ctx<'_>) -> String {
    let cf = ds.cols.get(n.path.len().saturating_sub(1)).map(|c| c.cf());
    let t = fmt_cell(
        n.path.last().unwrap_or(&Value::Null),
        cf.as_ref(),
        &ctx.loc,
        false,
    );
    if t.is_empty() { ctx.blank() } else { t }
}

/// Draws a slicer body. `default_mode`: `slicer` (the classic slicer, whose snapshot gives the
/// mode), `list` (`listSlicer`), `tiles` (`advancedSlicerVisual`) or `text` (`textSlicer`).
pub fn slicer_v2(
    cv: &mut Canvas,
    ds: &Dataset,
    b: Bx,
    f: &Fmt,
    ctx: &Ctx<'_>,
    v: &Value,
    default_mode: &str,
) {
    let st = state(v, default_mode, ctx);
    let col = ds.cols.first();
    let cf = col.map(|c| c.cf());
    let label = |x: &Value| {
        let t = fmt_cell(x, cf.as_ref(), &ctx.loc, false);
        if t.is_empty() { ctx.blank() } else { t }
    };
    let mut st = st;
    if default_mode == "tiles" || st.mode == "tiles" {
        // (tiles have no room for an arrow: those of the first field)
        st.open = Open::of(&Value::Null, ctx.identity);
    }
    let nodes = if ds.cols.len() > 1 {
        level_items(ds, &st)
    } else {
        Vec::new()
    };
    let (vals, labels): (Vec<Value>, Vec<String>) = if ds.cols.len() > 1 {
        let last = |n: &Node| n.path.last().cloned().unwrap_or(Value::Null);
        nodes.iter().map(|n| (last(n), node_label(n, ds, ctx))).unzip()
    } else {
        distinct(&ds.rows, 0)
            .into_iter()
            .map(|x| {
                let t = label(&x);
                (x, t)
            })
            .unzip()
    };
    // one field's values: a window of them read further takes its place among all of them; a
    // hierarchy's top-level items, a window of them (`data.categories`, its items' rows)
    let window = ds.cats.as_ref().filter(|_| ds.cols.len() > 1);
    let offset = window.map_or(ds.offset, |w| w.offset);
    let held = offset.saturating_add(vals.len());
    let items = Items {
        vals: &vals,
        labels: &labels,
        nodes: &nodes,
        offset,
        all: match window {
            Some(w) => w.all.max(held),
            None if ctx.reads_further() && ds.cols.len() == 1 => ds.total_rows.unwrap_or(0).max(held),
            None => held,
        },
    };
    if matches!(default_mode, "list" | "tiles" | "text") {
        // Desktop shows these visuals' title (the field name) by default; drawn here when the
        // container did not draw one and the report does not hide it
        let name = col.map(|c| c.name.as_str()).unwrap_or("");
        let hidden = get(get(get(v, "format"), "title"), "show") == &Value::Bool(false);
        let top = if !f.titled && !hidden && !name.is_empty() {
            let hf = Font::new(&ctx.font, 10.0 * PT);
            let t = ctx.fonts.fit(&hf, name, b.w.max(0.0));
            // the line box starts at the body's top, so the body's edge does not cut the
            // letters (a baseline at 8.3 px cut the top of a 10 pt "Region")
            let (asc, desc) = ctx.fonts.metrics(&hf);
            base_text(cv, ctx, &t, hf, f.title.color, 0.3, asc, Anchor::Start);
            (asc + desc).max(16.3)
        } else {
            0.0
        };
        let b2 = Bx {
            w: b.w,
            h: (b.h - top).max(0.0),
        };
        let mut sub = match cv.layer(0.0, top, b2.w.max(1.0), b2.h.max(1.0)) {
            Some(c) => c,
            None => return,
        };
        match default_mode {
            "list" => new_list(&mut sub, ctx, b2, &st, &items),
            "tiles" => buttons(&mut sub, ctx, b2, &st, &items),
            _ => text_slicer(&mut sub, ctx, b2, &st, name),
        }
        cv.draw(&sub, 0.0, top, 1.0);
        return;
    }
    // the classic slicer: its header, then the body of its mode
    let names: Vec<&str> = ds.cols.iter().take(8).map(|c| c.name.as_str()).collect();
    // the visual's `header.text`, else the field names
    let header = match sk(get(v, "slicer"), "header_text") {
        "" => names.join(", "),
        t => t.to_string(),
    };
    let p = pal(ctx, &st);
    let mut top = 0.0f32;
    // the header: 12 px black (Desktop 2.158 computed style)
    if st.header_show.unwrap_or(!f.titled) && !header.is_empty() {
        if let Some(c) = p.head_bg {
            cv.rect(0.0, 0.0, b.w, 17.0, c, 1.0);
        }
        let hf = Font::new(&ctx.font, p.head_px);
        let t = ctx.fonts.fit(&hf, &header, (b.w - 9.0).max(0.0));
        base_text(cv, ctx, &t, hf, p.header, 9.0, 13.7, Anchor::Start);
        top = 17.0;
    }
    let mode = classic_mode(&st, col, &vals, b);
    match mode.as_str() {
        "dropdown" => dropdown(cv, ctx, b, top, &st, &items),
        "tiles" => tiles(cv, ctx, b, top, &st, &items),
        "between" | "before" | "after" => {
            // a decimal column without a format string shows two decimals in the inputs
            let mut rcf = cf.clone();
            if let Some(c) = rcf.as_mut() {
                let t = c.data_type.to_ascii_lowercase();
                // the date inputs keep the culture's short date whatever the column's format
                let lower = c.fmt.to_ascii_lowercase();
                if lower.ends_with(" date")
                    || lower.ends_with(" time")
                    || bicraft_locale::vb::is_date_format(&c.fmt)
                {
                    c.fmt.clear();
                }
                if c.fmt.is_empty() && ["double", "decimal", "currency"].iter().any(|k| t.contains(k)) {
                    c.fmt = "#,0.00".into();
                }
            }
            let fmt = |x: &Value| fmt_cell(x, rcf.as_ref(), &ctx.loc, false);
            range(cv, ctx, b, top, &st, &mode, &vals, &fmt)
        }
        "single" => {
            let fmt = |x: &Value| fmt_cell(x, cf.as_ref(), &ctx.loc, false);
            let name = col.map(|c| c.name.as_str()).unwrap_or("");
            single(cv, ctx, b, top, &st, &ds.rows, name, &fmt)
        }
        "relative" => {
            // the covered days in the culture's short date
            let mut dcf = cf.clone();
            if let Some(c) = dcf.as_mut() {
                c.fmt.clear();
            }
            let fmt = |x: &Value| fmt_cell(x, dcf.as_ref(), &ctx.loc, false);
            relative(cv, ctx, b, top, &st, &fmt)
        }
        _ => list(cv, ctx, b, top, &st, &items),
    }
}

/// The mode a classic slicer of values `vals` is drawn in: its own, else by its values and height.
fn classic_mode(st: &State, col: Option<&Col>, vals: &[Value], b: Bx) -> String {
    let numeric = col.is_some_and(|c| c.is_date() || c.is_num_type())
        && vals
            .iter()
            .all(|x| x.as_f64().is_some_and(f64::is_finite) || x.as_str().is_some_and(is_iso_date));
    if st.explicit {
        st.mode.clone()
    } else if st.range.is_object() || (numeric && vals.len() > 1 && b.h >= 60.0) {
        "between".to_string()
    } else if b.h < 50.0 {
        "dropdown".to_string()
    } else {
        "list".to_string()
    }
}

/// Whether slicer `v` of kind `kind` lists its items in its box `b`; a dropdown lists them once
/// open, a range, a date or a text slicer never does.
pub(crate) fn lists(v: &Value, kind: &str, ds: &Dataset, ctx: &Ctx<'_>, b: Bx) -> bool {
    match kind {
        "slicerList" | "slicerTiles" => true,
        "slicer" => {
            let st = state(v, kind, ctx);
            let mode = classic_mode(&st, ds.cols.first(), &distinct(&ds.rows, 0), b);
            matches!(mode.as_str(), "list" | "tiles")
        }
        _ => false,
    }
}

/// The gap above a dropdown, range or relative-date input: 6.7 px under the header, 5.7 px
/// at the top when the header is off (Desktop 2.158).
fn inset(top: f32) -> f32 {
    if top > 0.0 { 6.7 } else { 5.7 }
}

/// The first of a slicer's `n` items drawn when only `whole` fit whole in the strip from `top` to
/// the body's bottom, each `step` px high, and the width its scroll bar takes (0: they fit). When
/// they overflow, the items are drawn from the reader's item (`RenderOptions::scroll`, #35): the
/// thumb is drawn at the right and the `scroll_view` region recorded, so the app lays its scroll
/// bar there (`crates/ui/src/visual_scroll.rs`). An item is a row of a list or a row of tiles.
fn scrolled(
    cv: &mut Canvas,
    ctx: &Ctx<'_>,
    b: Bx,
    top: f32,
    n: usize,
    whole: usize,
    step: f32,
) -> (usize, f32) {
    let track = b.h - top;
    if n <= whole || whole == 0 || !track.is_finite() || track <= 0.0 || b.w <= BAR_W * 2.0 {
        return (0, 0.0);
    }
    let first = crate::hits::ScrollView::first_of(ctx.scrolled_to(), n, whole);
    let len = (whole as f32 / n as f32 * track).clamp(20.0_f32.min(track), track);
    let thumb_y = crate::hits::ScrollView::thumb_at(track, len, first, n, whole);
    let v = crate::hits::ScrollView {
        unit: "items",
        across: false,
        second: false,
        first,
        shown: whole,
        count: n,
        all: n,
        step,
        per: 1,
        bar: (b.w - BAR_W, top, BAR_W, track),
        thumb: (thumb_y, len),
        track: (0.0, track),
    };
    crate::hits::scroll_view(cv, ctx, (0.0, top, b.w, track), v);
    cv.rect(
        b.w - 2.0 - THUMB_W,
        top + thumb_y,
        THUMB_W,
        len,
        Rgb(0x8a, 0x88, 0x86),
        1.0,
    );
    (first, BAR_W)
}

// --- classic list --------------------------------------------------------------------------

/// The tooltip of an item whose label `shown` was cut from `label`: the whole label (none when it
/// shows whole).
fn cut_tip(label: &str, shown: &str) -> Vec<(String, String)> {
    if label == shown {
        Vec::new()
    } else {
        vec![(String::new(), crate::data::clip(label, 500))]
    }
}

/// A check box: empty, filled (selected) or partial (some selected, for "Select all"). The
/// partial box's outline is Desktop's light grey in the classic look (a report without a theme),
/// else the items' box colour, so it reads at 3:1 as the other boxes do (G222).
fn check_box(cv: &mut Canvas, x: f32, y: f32, s: f32, state: u8, p: Pal, classic: bool) {
    let edge = box_edge(state, p, classic);
    match state {
        1 => cv.rect(x, y, s, s, p.on, 1.0),
        2 => {
            cv.round_rect(
                x + 0.5,
                y + 0.5,
                s - 1.0,
                s - 1.0,
                0.0,
                None,
                Some((edge, 1.0, None)),
            );
            let i = s * 0.25;
            cv.rect(x + i, y + i, s - 2.0 * i, s - 2.0 * i, PARTIAL_C, 1.0);
        }
        _ => cv.round_rect(
            x + 0.5,
            y + 0.5,
            s - 1.0,
            s - 1.0,
            0.0,
            None,
            Some((edge, 1.0, None)),
        ),
    }
}

/// The outline of a check box in `state` (0 empty, 1 selected, 2 partial).
fn box_edge(state: u8, p: Pal, classic: bool) -> Rgb {
    match state {
        1 => p.on,
        2 if classic => PARTIAL_C,
        _ => p.item_box,
    }
}

/// A radio button centred on the box at (x, y) of size s: a ring, and a dot when selected.
fn radio(cv: &mut Canvas, x: f32, y: f32, s: f32, on: bool, ring: Rgb, dot: Rgb) {
    let (cx, cy) = (x + s / 2.0, y + s / 2.0);
    let r = s * RADIO_RING / 2.0;
    cv.circle(cx, cy, r - 0.5, None, Some((if on { dot } else { ring }, 1.0)));
    if on {
        cv.circle(cx, cy, s * RADIO_DOT / 2.0, Some((dot, 1.0)), None);
    }
}

/// A Fluent 2 radio button's ring and dot, as fractions of the check box's size (14 and 8.7 px
/// for a 16.8 px box in Desktop 2.160.1233.0).
const RADIO_RING: f32 = 14.0 / 16.8;
const RADIO_DOT: f32 = 8.7 / 16.8;

fn search_glass(cv: &mut Canvas, x: f32, y: f32, size: f32, c: Rgb) {
    // a lens up right, the handle down left (Desktop's search icon)
    if let Some(path) = svg_path("M7 1a4 4 0 1 1 0 8 4 4 0 0 1 0-8zM4.2 7.8L0.8 11.2") {
        let k = size / 12.0;
        cv.stroke_tf(
            &path,
            c,
            1.0 / k.max(0.1),
            tiny_skia::Transform::from_translate(x, y).pre_scale(k, k),
        );
    }
}

fn chevron_down(cv: &mut Canvas, x: f32, y: f32, w: f32, h: f32, c: Rgb, width: f32) {
    if let Some(path) = poly(&[(x, y), (x + w / 2.0, y + h), (x + w, y)], false) {
        cv.stroke(&path, c, 1.0, width, None);
    }
}

fn chevron_right(cv: &mut Canvas, x: f32, y: f32, w: f32, h: f32, c: Rgb) {
    if let Some(path) = poly(&[(x, y), (x + w, y + h / 2.0), (x, y + h)], false) {
        cv.stroke(&path, c, 1.0, 1.0, None);
    }
}

/// How much further an item of each level stands than the one above it.
const LEVEL_INDENT: f32 = 18.0;

/// The arrow before item `n` of a slicer of several fields, at (x, y): right when it is closed,
/// down when it is open; a click on it, in the row at `row` (its top and height), opens or closes the item.
fn level_arrow(cv: &mut Canvas, ctx: &Ctx<'_>, n: &Node, (x, y): (f32, f32), row: (f32, f32)) {
    let Some(open) = n.open else { return };
    if open {
        chevron_down(cv, x - 2.5, y + 4.3, 9.6, 4.6, EXPAND_C, 1.0);
    } else {
        chevron_right(cv, x, y + 1.8, 4.6, 9.6, EXPAND_C);
    }
    let shape = HitShape::Rect {
        x: (x - 8.0).max(0.0),
        y: row.0,
        w: 20.0,
        h: row.1,
    };
    cv.hit(ctx.ix.hit(shape, ctx.ix.slicer_open(n), Vec::new()));
}

#[allow(clippy::too_many_arguments)]
fn list(cv: &mut Canvas, ctx: &Ctx<'_>, b: Bx, top: f32, st: &State, items: &Items<'_>) {
    let hierarchy = !items.nodes.is_empty();
    let p = pal(ctx, st);
    let w = words(ctx);
    let fnt = Font::new(&ctx.font, p.item_px);
    // Fluent 2 (Desktop 2.160.1233.0): 16.8 px boxes at x 8, a 38 px pitch, the text at x 32.8
    // centred on the box; classic: 13.3 px boxes at x 7.7, a 19 px pitch
    let fluent = ctx.fluent2 && !ctx.classic;
    let (bx, bs, pitch) = if fluent {
        (8.0f32, 16.8f32, 38.0f32)
    } else {
        (7.7f32, 13.3f32, 19.0f32)
    };
    let mut p = p;
    if fluent && Rgb::from_value(get(get(&st.look, "slicer_items"), "color")).is_none() {
        p.item_box = FLUENT_BOX_C;
    }
    if let Some(c) = p.item_bg {
        cv.rect(0.0, top, b.w, (b.h - top).max(0.0), c, 1.0);
    }
    // with the header (17 px), the first box starts at 22.3 (classic) or 28.7 (Fluent 2)
    let mut y = top + if fluent { 11.7 } else { 5.3 };
    if st.search_box || !st.search.is_empty() {
        search_glass(cv, 7.7, y + 0.3, 13.3, ITEM_C);
        let (t, c) = if st.search.is_empty() {
            (w.search.clone(), SEARCH_C)
        } else {
            (st.search.clone(), p.item)
        };
        let t = ctx.fonts.fit(&fnt, &t, (b.w - 40.0).max(0.0));
        base_text(cv, ctx, &t, fnt.clone(), c, 31.0, y + 12.0, Anchor::Start);
        cv.rect(0.3, y + 16.7, (b.w - 0.3).max(0.0), 0.7, RULE_C, 1.0);
        y += 20.7;
    }
    let gap = if fluent { 24.8 } else { 22.7 };
    let (cx, tx) = if hierarchy {
        (bx + 21.3, bx + 21.3 + gap)
    } else {
        (bx, bx + gap)
    };
    // the text's baseline: 12.5 px under the classic box's top; centred on the Fluent 2 box
    let base = if fluent { bs / 2.0 + p.item_px * 0.35 } else { 12.5 };
    // the rows: "Select all" first, then the values; those that fit whole are drawn, from the
    // reader's row when they overflow (#35)
    let select_all = st.select_all && st.single != Some(true) && !st.strict;
    let n = items.len().saturating_add(usize::from(select_all));
    let room = b.h - y - bs;
    let whole = if room < 0.0 {
        0
    } else {
        ((room / pitch).floor() as usize).saturating_add(1)
    };
    let (first, bar) = scrolled(cv, ctx, b, y, n, whole, pitch);
    let w_items = b.w - bar;
    let single = st.single == Some(true) || st.strict;
    let row =
        |cv: &mut Canvas, y: f32, s: &str, state: u8, act: HitAction, index: usize, node: Option<&Node>| {
            let level = node.map(|n| (n.path.len(), n.open));
            let indent = LEVEL_INDENT * level.map_or(0, |(l, _)| l.saturating_sub(1)) as f32;
            let (cx, tx) = (cx + indent, tx + indent);
            let check = Check {
                label: s.to_string(),
                state,
                radio: single,
                index,
                count: n,
                per_row: 1,
                level,
            };
            // the whole row, box and label, is the click target; a cut label shows whole in its tooltip
            let t = ctx.fonts.fit(&fnt, s, (w_items - tx - 2.0).max(0.0));
            cv.hit(
                ctx.ix
                    .hit(
                        HitShape::Rect {
                            x: 0.0,
                            y: y - (pitch - bs) / 2.0,
                            w: w_items,
                            h: pitch,
                        },
                        act,
                        cut_tip(s, &t),
                    )
                    .map(|h| h.checked(check)),
            );
            if let Some(n) = node {
                level_arrow(
                    cv,
                    ctx,
                    n,
                    (11.8 + indent, y + (bs - 13.3) / 2.0),
                    (y - (pitch - bs) / 2.0, pitch),
                );
            } else if hierarchy {
                // ("Select all")
                chevron_right(cv, 11.8, y + 1.8, 4.6, 9.6, EXPAND_C);
            }
            if fluent && st.strict {
                radio(cv, cx, y, bs, state == 1, p.item_box, p.on);
            } else {
                check_box(cv, cx, y, bs, state, p, ctx.classic);
            }
            base_text(cv, ctx, &t, fnt.clone(), p.item, tx, y + base, Anchor::Start);
        };
    for k in (first..n).take(MAX_ITEMS) {
        if y + bs > b.h {
            break;
        }
        if select_all && k == 0 {
            let state = select_all_state(st, items);
            row(
                cv,
                y,
                &w.select_all,
                state,
                ctx.ix.slicer("slicer_select_all", None),
                k,
                None,
            );
        } else {
            let i = k.saturating_sub(usize::from(select_all));
            let Some((x, s)) = items.get(i) else {
                // not held yet (#35)
                unread(cv, ctx, tx, y + bs / 2.0, (w_items - tx) * 0.6);
                y += pitch;
                continue;
            };
            row(
                cv,
                y,
                s,
                items.state(st, i, x),
                items.act(ctx, i, x),
                k,
                items.node(i),
            );
        }
        y += pitch;
    }
}

/// "Select all"'s check box over every value of the slicer, not only those held (#35): 0 clear,
/// 1 checked, 2 mixed. When the items held are all of them, those selected among them; when
/// values are read further (a window of them held), the selection's own count among all of them:
/// a selected value the other filters leave out stays listed (the interaction oracle, G29), so
/// each value it names is one of them.
fn select_all_state(st: &State, items: &Items<'_>) -> u8 {
    let all = items.len();
    if !items.nodes.is_empty() {
        // the items of the first level tell those under them
        let mut tops = items.nodes.iter().filter(|n| n.path.len() == 1).map(|n| n.state);
        let first = tops.next().unwrap_or(0);
        let here = if tops.all(|s| s == first) { first } else { 2 };
        let every = items.offset == 0 && items.nodes.len() >= all;
        return if every || st.nothing() { here } else { 2 };
    }
    let on = if items.offset == 0 && items.vals.len() >= all {
        items.vals.iter().filter(|x| st.is_on(x)).count()
    } else if st.sel.is_empty() {
        0
    } else {
        let named = st.sel.len().min(all);
        if st.inverted {
            all.saturating_sub(named)
        } else {
            named
        }
    };
    if on == 0 {
        0
    } else if on >= all {
        1
    } else {
        2
    }
}

// --- classic tiles (horizontal list) --------------------------------------------------------

#[allow(clippy::too_many_arguments)]
fn tiles(cv: &mut Canvas, ctx: &Ctx<'_>, b: Bx, top: f32, st: &State, items: &Items<'_>) {
    let p = pal(ctx, st);
    let fnt = Font::new(&ctx.font, p.item_px);
    let (x0, x1) = (18.5f32, (b.w - 17.5).max(19.5));
    let y0 = top + 2.0;
    let mut th = (b.h - y0 + 1.0).max(8.0);
    // as many tiles as fit at 60 px or more each
    let n = items.len().clamp(1, (((x1 - x0) / 60.0).floor() as usize).max(1));
    let pitch = (x1 - x0) / n as f32;
    // tiles past the visual's width scroll sideways from the reader's tile (#35): a bar under
    // them (BIcraft's choice: Desktop's arrows at the sides were not observed)
    let total = items.len();
    let mut first = 0;
    // the tiles the keyboard walks (`Check`): every one when they scroll, one per scroll step
    let mut count = n.min(total);
    if total > n && th > BAR_W * 2.0 {
        count = total;
        th -= BAR_W;
        first = crate::hits::ScrollView::first_of(ctx.scrolled_to(), total, n);
        let track = x1 - x0;
        let len = (n as f32 / total as f32 * track).clamp(20.0_f32.min(track), track);
        let thumb_x = crate::hits::ScrollView::thumb_at(track, len, first, total, n);
        let v = crate::hits::ScrollView {
            unit: "items",
            across: true,
            second: false,
            first,
            shown: n,
            count: total,
            all: total,
            step: pitch,
            per: 1,
            bar: (x0, y0 + th, track, BAR_W),
            thumb: (thumb_x, len),
            track: (0.0, track),
        };
        crate::hits::scroll_view(cv, ctx, (x0, y0, track, th + BAR_W), v);
        cv.rect(
            x0 + thumb_x,
            y0 + th + (BAR_W - THUMB_W) / 2.0,
            len,
            THUMB_W,
            Rgb(0x8a, 0x88, 0x86),
            1.0,
        );
    }
    for k in 0..n {
        let Some((x, s)) = items.get(first.saturating_add(k)) else {
            continue;
        };
        let tx = x0 + k as f32 * pitch;
        let on = items.state(st, first.saturating_add(k), x) == 1;
        if on {
            cv.rect(tx + 0.8, y0, pitch - 1.6, th, TILE_ON_C, 1.0);
        } else if let Some(c) = p.item_bg {
            cv.rect(tx + 0.8, y0, pitch - 1.6, th, c, 1.0);
        }
        let shape = HitShape::Rect {
            x: tx + 0.8,
            y: y0,
            w: pitch - 1.6,
            h: th,
        };
        let check = Check {
            label: s.clone(),
            state: u8::from(on),
            radio: st.single == Some(true) || st.strict,
            index: first.saturating_add(k),
            count,
            per_row: 1,
            level: None,
        };
        cv.hit(
            ctx.ix
                .hit(shape, items.act(ctx, first.saturating_add(k), x), Vec::new())
                .map(|h| h.checked(check)),
        );
        let t = ctx.fonts.fit(&fnt, s, (pitch - 12.0).max(0.0));
        let c = if on { Rgb::WHITE } else { p.item };
        base_text(
            cv,
            ctx,
            &t,
            fnt.clone(),
            c,
            tx + pitch / 2.0,
            y0 + th / 2.0 + 4.7,
            Anchor::Middle,
        );
    }
}

// --- dropdown -----------------------------------------------------------------------------

/// A value as it stands, when nothing says how it is written.
fn raw_text(x: &Value) -> String {
    x.as_str().map_or_else(|| x.to_string(), str::to_string)
}

/// A dropdown slicer's box, and its list for the app's popup: the items held (the snapshot's, or
/// a window of them read further) with their place among all of them (`offset`, `all`), so the
/// popup scrolls through every item (#35).
fn dropdown(cv: &mut Canvas, ctx: &Ctx<'_>, b: Bx, top: f32, st: &State, items: &Items<'_>) {
    let p = pal(ctx, st);
    let w = words(ctx);
    let (vals, labels) = (items.vals, items.labels);
    let picked: Vec<&String> = vals
        .iter()
        .zip(labels)
        .filter(|(x, _)| st.is_on(x))
        .map(|(_, s)| s)
        .collect();
    let text = if st.nothing() {
        w.all.clone()
    } else if !st.chosen.is_empty() {
        // (a slicer of several fields: one item by its name, wherever it is)
        match st.chosen.alone() {
            Some(path) => items
                .nodes
                .iter()
                .zip(labels)
                .find(|(n, _)| st.chosen.is(&n.path))
                .map_or_else(
                    || path.iter().map(raw_text).collect::<Vec<_>>().join(", "),
                    |(_, s)| s.clone(),
                ),
            None => w.multiple.clone(),
        }
    } else if !st.inverted && st.sel.len() == 1 {
        match picked.first() {
            Some(s) => (*s).clone(),
            None => st.sel_raw.first().map(raw_text).unwrap_or_default(),
        }
    } else {
        w.multiple.clone()
    };
    let (x0, y0, bw, bh) = (5.7f32, top + inset(top), (b.w - 10.7).max(20.0), 26.6f32);
    cv.round_rect(
        x0 + 0.5,
        y0 + 0.5,
        bw - 1.0,
        bh - 1.0,
        0.0,
        p.item_bg.map(|c| (c, 1.0)),
        Some((INPUT_BORDER_C, 1.0, None)),
    );
    let fnt = Font::new(&ctx.font, p.item_px);
    let t = ctx.fonts.fit(&fnt, &text, (bw - 34.0).max(0.0));
    base_text(cv, ctx, &t, fnt, p.item, x0 + 6.0, y0 + 20.6, Anchor::Start);
    chevron_down(cv, x0 + bw - 18.3, y0 + 11.6, 12.0, 6.0, CHEVRON_C, 1.0);
    // the list of items with their state, "Select all" first (the viewer's `slDropPopup`)
    if ctx.ix.on() {
        let list: Vec<Value> = vals
            .iter()
            .zip(labels)
            .take(MAX_ITEMS)
            .enumerate()
            .map(|(k, (x, s))| match items.nodes.get(k) {
                None => json!({"label": s, "value": x, "on": st.is_on(x)}),
                // (`told`: what the click says beside the path)
                Some(n) => json!({"label": s, "path": n.path, "on": n.state == 1, "state": n.state,
                                  "open": n.open, "told": n.told()}),
            })
            .collect();
        let select_all = (st.select_all && st.single != Some(true))
            .then(|| json!({"label": w.select_all, "on": st.nothing()}));
        let popup = ctx.ix.popup(
            "dropdown",
            json!({"items": list, "offset": items.offset, "all": items.len(), "select_all": select_all,
                   "single": st.single == Some(true) || st.strict}),
        );
        cv.hit(ctx.ix.hit(
            HitShape::Rect {
                x: x0,
                y: y0,
                w: bw,
                h: bh,
            },
            popup,
            Vec::new(),
        ));
    }
}

// --- between / less or equal / greater or equal --------------------------------------------

#[allow(clippy::too_many_arguments)]
fn range(
    cv: &mut Canvas,
    ctx: &Ctx<'_>,
    b: Bx,
    top: f32,
    st: &State,
    mode: &str,
    vals: &[Value],
    fmt: &dyn Fn(&Value) -> String,
) {
    let p = pal(ctx, st);
    let mut sorted: Vec<Value> = vals.to_vec();
    sorted.sort_by(|a, b| cmp_raw(ctx.order, a, b));
    // the column's exact bounds when the snapshot gives them, else those of the rows it holds
    let lo_v = match st.domain.get("min") {
        Some(x) if !x.is_null() => x.clone(),
        _ => sorted.first().cloned().unwrap_or(Value::Null),
    };
    let hi_v = match st.domain.get("max") {
        Some(x) if !x.is_null() => x.clone(),
        _ => sorted.last().cloned().unwrap_or(Value::Null),
    };
    // a range held by the filter only is shown as the whole domain (as Desktop does); the
    // exclusive flags of strict filter bounds never reach the display
    let shown = |k: &str| match st.range.get(k) {
        Some(x) if st.range.get("filter_only") != Some(&Value::Bool(true)) => Some(x.clone()),
        _ => None,
    };
    let from = shown("from").unwrap_or_else(|| lo_v.clone());
    let to = shown("to").unwrap_or_else(|| hi_v.clone());
    let fnt = Font::new(&ctx.font, p.item_px);
    let (t0, t1) = (fmt(&from), fmt(&to));
    // two inputs side by side, sized to their text (at least 73 px)
    let gap = 6.7f32;
    let need = ctx.fonts.measure(&fnt, &t0).max(ctx.fonts.measure(&fnt, &t1)) + 16.0;
    let iw = need.max(72.7).min(((b.w - 9.0 - gap) / 2.0).max(10.0));
    let (y0, ih) = (top + inset(top), 26.6f32);
    for (k, t) in [t0, t1].iter().enumerate() {
        let x = 9.0 + k as f32 * (iw + gap);
        cv.round_rect(
            x + 0.5,
            y0 + 0.5,
            iw - 1.0,
            ih - 1.0,
            0.0,
            None,
            Some((INPUT_BORDER_C, 1.0, None)),
        );
        let off = (mode == "before" && k == 0) || (mode == "after" && k == 1);
        let s = ctx.fonts.fit(&fnt, t, (iw - 10.0).max(0.0));
        base_text(
            cv,
            ctx,
            &s,
            fnt.clone(),
            if off { DISABLED_C } else { p.value },
            x + 6.7,
            y0 + 18.0,
            Anchor::Start,
        );
    }
    if ctx.ix.on() {
        let iso = |x: &Value| x.as_str().is_some_and(is_iso_date);
        let is_date = vals.iter().any(iso) || iso(&lo_v);
        let rg = |k: &str| st.range.get(k).cloned().unwrap_or(Value::Null);
        let popup = ctx.ix.popup(
            "range",
            json!({"mode": mode, "is_date": is_date, "from": rg("from"), "to": rg("to")}),
        );
        let shape = HitShape::Rect {
            x: 9.0,
            y: y0,
            w: (b.w - 9.0).max(1.0),
            h: (b.h - y0).clamp(1.0, 60.0),
        };
        cv.hit(ctx.ix.hit(shape, popup, Vec::new()));
    }
    // the slider: a 3 px track between 4 x 14 px handles
    let ty = top + if top > 0.0 { 48.0 } else { 46.3 };
    if ty + 7.0 > b.h {
        return;
    }
    let nv = |x: &Value| {
        x.as_f64()
            .or_else(|| x.as_str().and_then(iso_days))
            .unwrap_or(f64::NAN)
    };
    let (lo, hi) = (nv(&lo_v), nv(&hi_v));
    let frac = |x: &Value, d: f32| {
        let x = nv(x);
        if x.is_finite() && hi > lo {
            ((x - lo) / (hi - lo)).clamp(0.0, 1.0) as f32
        } else {
            d
        }
    };
    let fluent2 = ctx.fluent2 && !ctx.classic;
    let (xa, xb) = if fluent2 {
        (
            FLUENT2_RANGE_START,
            (b.w - FLUENT2_RANGE_END).max(FLUENT2_RANGE_START + 1.0),
        )
    } else {
        (8.3f32, (b.w - 10.0).max(9.0))
    };
    let span = xb - xa;
    let fa = if mode == "before" { 0.0 } else { frac(&from, 0.0) };
    let fb = if mode == "after" { 1.0 } else { frac(&to, 1.0) };
    let (ha, hb) = (xa + fa * span, xa + fb * span);
    if fluent2 {
        // Fluent 2: a 3.5 px track in the text colour between round handles
        let th = FLUENT2_RANGE_TRACK;
        if fa > 0.0 || fb < 1.0 {
            cv.rect(xa, ty - th / 2.0, span, th, ctx.track, 1.0);
        }
        cv.rect(ha, ty - th / 2.0, (hb - ha).max(0.0), th, ctx.fg, 1.0);
        let r = FLUENT2_RANGE_HANDLE / 2.0 - 1.0;
        for (x, on) in [(ha, mode != "before"), (hb, mode != "after")] {
            if on {
                cv.circle(x, ty, r, Some((ctx.bg, 1.0)), Some((ctx.fg, 2.0)));
            }
        }
        return;
    }
    if fa > 0.0 || fb < 1.0 {
        cv.rect(xa, ty - 1.5, span, 3.0, ctx.track, 1.0);
    }
    cv.rect(ha, ty - 1.5, (hb - ha).max(0.0), 3.0, ITEM_C, 1.0);
    if mode != "before" {
        cv.round_rect(ha - 2.25, ty - 7.5, 4.5, 15.0, 2.2, Some((ITEM_C, 1.0)), None);
    }
    if mode != "after" {
        cv.round_rect(hb - 2.25, ty - 7.5, 4.5, 15.0, 2.2, Some((ITEM_C, 1.0)), None);
    }
}

/// A range slicer's slider under a Fluent 2 base theme (Power BI Desktop 2.161.732.0, a 300 px
/// "between" slicer; docs/dev/render.md "Line shapes, tables and slicers under Fluent 2"): round handles 24 px across
/// with a 2 px outline in the text colour over the background, centred 23.5 px from the
/// slicer's left and 15.7 px from its right, joined by a 3.5 px track in the text colour.
const FLUENT2_RANGE_HANDLE: f32 = 24.0;
const FLUENT2_RANGE_TRACK: f32 = 3.5;
const FLUENT2_RANGE_START: f32 = 23.5;
const FLUENT2_RANGE_END: f32 = 15.7;

// --- single value (a what-if parameter) ------------------------------------------------------

/// The values a single-value slider goes through, in order, and the one it is at.
fn slid(rows: &[Vec<Value>], st: &State, ctx: &Ctx<'_>) -> (Vec<Value>, Value) {
    let mut seen = HashSet::new();
    let mut vals: Vec<Value> = Vec::new();
    for r in rows {
        if let Some(x) = r.first().filter(|x| x.as_f64().is_some_and(f64::is_finite))
            && seen.insert(key_of(x))
        {
            vals.push(x.clone());
            if vals.len() >= SLIDER_VALUES {
                break;
            }
        }
    }
    vals.sort_by(|a, b| cmp_raw(ctx.order, a, b));
    let num = |x: &Value| x.as_f64().filter(|x| x.is_finite());
    let picked = match st.sel_raw.as_slice() {
        [one] if !st.inverted && num(one).is_some() => Some(one.clone()),
        _ => None,
    };
    let value = picked
        .or_else(|| num(&st.default).map(|_| st.default.clone()))
        .or_else(|| vals.first().cloned())
        .unwrap_or(Value::Null);
    (vals, value)
}

/// [`slid`] of slicer `v`; `None`: it is no single-value slider, or has no value.
pub(crate) fn slider_values(v: &Value, ds: &Dataset, ctx: &Ctx<'_>) -> Option<(Vec<Value>, Value)> {
    let st = state(v, "", ctx);
    if sk(v, "type") != "slicer" || ds.cols.len() != 1 || st.mode != "single" {
        return None;
    }
    Some(slid(&ds.rows, &st, ctx)).filter(|(all, _)| !all.is_empty())
}

/// The single-value slider of a what-if parameter (docs/formats/parameters.md): one value box and
/// a slider with one handle at the value shown, the selected value, else the parameter's default,
/// else the smallest. Its track is a hit whose popup spec (`kind: "slider"`) lists the values in
/// order, so the front end's slider snaps to one and sends `view.interact` `slicer_set` with it.
/// The spec also gives the value box (`box`: `[dx, dy, w, h]` from the hit's top left, so the
/// front end can make it an input), the ends (`min`, `max`) and the step between values (`step`,
/// the smallest gap between the values read) that a typed value is checked against.
fn single(
    cv: &mut Canvas,
    ctx: &Ctx<'_>,
    b: Bx,
    top: f32,
    st: &State,
    rows: &[Vec<Value>],
    name: &str,
    fmt: &dyn Fn(&Value) -> String,
) {
    let p = pal(ctx, st);
    let num = |x: &Value| x.as_f64().filter(|x| x.is_finite());
    let (vals, value) = slid(rows, st, ctx);
    let lo = num(get(&st.domain, "min")).or_else(|| vals.first().and_then(num));
    let hi = num(get(&st.domain, "max")).or_else(|| vals.last().and_then(num));
    // the value box, sized to its text (at least 73 px)
    let fnt = Font::new(&ctx.font, p.item_px);
    let text = fmt(&value);
    let iw = (ctx.fonts.measure(&fnt, &text) + 16.0)
        .max(72.7)
        .min((b.w - 18.0).max(10.0));
    let (y0, ih) = (top + inset(top), 26.6f32);
    cv.round_rect(
        9.5,
        y0 + 0.5,
        iw - 1.0,
        ih - 1.0,
        0.0,
        None,
        Some((INPUT_BORDER_C, 1.0, None)),
    );
    let s = ctx.fonts.fit(&fnt, &text, (iw - 10.0).max(0.0));
    base_text(cv, ctx, &s, fnt, p.value, 9.0 + 6.7, y0 + 18.0, Anchor::Start);
    // the slider: a 3 px track, filled up to the one 4 x 14 px handle
    let ty = top + if top > 0.0 { 48.0 } else { 46.3 };
    if ty + 7.0 > b.h {
        return;
    }
    let (xa, xb) = (8.3f32, (b.w - 10.0).max(9.0));
    let span = xb - xa;
    let f = match (num(&value), lo, hi) {
        (Some(x), Some(lo), Some(hi)) if hi > lo && (hi - lo).is_finite() => {
            ((x - lo) / (hi - lo)).clamp(0.0, 1.0) as f32
        }
        _ => 0.0,
    };
    let h = xa + f * span;
    cv.rect(xa, ty - 1.5, span, 3.0, ctx.track, 1.0);
    cv.rect(xa, ty - 1.5, (h - xa).max(0.0), 3.0, ITEM_C, 1.0);
    cv.round_rect(h - 2.25, ty - 7.5, 4.5, 15.0, 2.2, Some((ITEM_C, 1.0)), None);
    if ctx.ix.on() && !vals.is_empty() {
        let step = vals
            .windows(2)
            .filter_map(|w| Some(num(w.get(1)?)? - num(w.first()?)?))
            .filter(|d| *d > 0.0)
            .min_by(f64::total_cmp);
        let popup = ctx.ix.popup(
            "slider",
            json!({"values": vals, "value": value, "label": name, "text": text,
                   "box": [9.5 - xa, y0 + 0.5 - (ty - 9.0), iw - 1.0, ih - 1.0],
                   "min": lo, "max": hi, "step": step}),
        );
        let shape = HitShape::Rect {
            x: xa,
            y: ty - 9.0,
            w: span.max(1.0),
            h: 18.0,
        };
        let tip = if name.is_empty() {
            Vec::new()
        } else {
            vec![(name.to_string(), text.clone())]
        };
        cv.hit(ctx.ix.hit(shape, popup, tip));
    }
}

// --- relative date ---------------------------------------------------------------------------

fn calendar_icon(cv: &mut Canvas, x: f32, y: f32, c: Rgb) {
    cv.round_rect(x + 0.5, y + 1.5, 10.0, 9.5, 0.5, None, Some((c, 0.8, None)));
    cv.line(x + 0.5, y + 4.0, x + 10.5, y + 4.0, c, 0.8, None);
    cv.line(x + 3.0, y, x + 3.0, y + 2.5, c, 0.8, None);
    cv.line(x + 8.0, y, x + 8.0, y + 2.5, c, 0.8, None);
    cv.circle(x + 9.5, y + 9.5, 3.2, Some((Rgb::WHITE, 1.0)), Some((c, 0.8)));
    cv.line(x + 9.5, y + 8.0, x + 9.5, y + 9.7, c, 0.7, None);
    cv.line(x + 9.5, y + 9.7, x + 10.8, y + 9.7, c, 0.7, None);
}

/// "Next" / "This" in the UI language (`ui.strings` first).
fn range_word(ctx: &Ctx<'_>, r: &str, fr: bool) -> Option<String> {
    let (key, en, frs) = match r {
        "next" => ("relative_next", "Next", "Suivant"),
        "this" => ("relative_this", "This", "Ce"),
        _ => return None,
    };
    Some(ctx.t(key, if fr { frs } else { en }))
}

/// [`period_word`] in the UI language (`ui.strings` first).
fn period_text(ctx: &Ctx<'_>, p: &str, fr: bool, this: bool) -> Option<String> {
    let word = period_word(p, fr, this)?;
    let single = this && period_word(p, fr, false) != Some(word);
    let kind = if single { "this" } else { "period" };
    let name: String = p.chars().filter(|c| !c.is_whitespace()).take(40).collect();
    Some(ctx.t(&format!("{kind}_{}", name.to_ascii_lowercase()), word))
}

/// The period list's entry for a snapshot `period` / `time_period` ("calendar months" or
/// "calendarmonths" both read).
fn period_word(p: &str, fr: bool, this: bool) -> Option<&'static str> {
    let k: String = p
        .chars()
        .filter(|c| !c.is_whitespace())
        .take(40)
        .collect::<String>()
        .to_ascii_lowercase();
    const T: [(&str, &str, &str); 9] = [
        ("minutes", "Minutes", "Minutes"),
        ("hours", "Hours", "Heures"),
        ("days", "Days", "Jours"),
        ("weeks", "Weeks", "Semaines"),
        ("calendarweeks", "Weeks (Calendar)", "Semaines (calendaires)"),
        ("months", "Months", "Mois"),
        ("calendarmonths", "Months (Calendar)", "Mois (calendaires)"),
        ("years", "Years", "Années"),
        ("calendaryears", "Years (Calendar)", "Années (calendaires)"),
    ];
    // after "This" the period is singular ("This week")
    const ONE: [(&str, &str, &str); 6] = [
        ("minutes", "Minute", "Minute"),
        ("hours", "Hour", "Heure"),
        ("days", "Day", "Jour"),
        ("weeks", "Week", "Semaine"),
        ("months", "Month", "Mois"),
        ("years", "Year", "Année"),
    ];
    let first: &[(&str, &str, &str)] = if this { &ONE } else { &[] };
    first
        .iter()
        .chain(T.iter())
        .find(|(key, _, _)| *key == k)
        .map(|(_, en, frs)| if fr { *frs } else { *en })
}

/// `rel`: the snapshot's `relative` settings (`{range, duration, period}`), absent before one is
/// chosen (Desktop then shows "Last", 1 and an empty period).
fn relative(cv: &mut Canvas, ctx: &Ctx<'_>, b: Bx, top: f32, st: &State, fmt: &dyn Fn(&Value) -> String) {
    let rel = &st.relative;
    let p = pal(ctx, st);
    let w = words(ctx);
    let fnt = Font::new(&ctx.font, 9.0 * PT);
    let (y0, ih) = (top + inset(top), 25.3f32);
    let (x0, x1) = (9.0f32, (b.w - 8.3).max(40.0));
    let total = x1 - x0;
    let cap = |t: &str| {
        let mut c = t.chars();
        c.next()
            .map(|f| f.to_uppercase().chain(c).collect::<String>())
            .unwrap_or_default()
    };
    let range = match sk(rel, "range") {
        "" | "last" => w.last.clone(),
        r => range_word(ctx, r, w.fr).unwrap_or_else(|| cap(&r.chars().take(40).collect::<String>())),
    };
    let duration = match get(rel, "duration").as_f64() {
        Some(d) if d.is_finite() => format!("{}", d.clamp(-1e9, 1e9).round() as i64),
        _ => "1".to_string(),
    };
    let period = match (sk(rel, "period"), sk(rel, "time_period")) {
        ("", "") => w.select.clone(),
        ("", t) | (t, _) => period_text(ctx, t, w.fr, sk(rel, "range") == "this")
            .unwrap_or_else(|| cap(&t.chars().take(40).collect::<String>())),
    };
    let set = rel.is_object();
    let boxes = [
        (x0, total * 0.2917, range.as_str(), true),
        (x0 + total * 0.311, total * 0.1825, duration.as_str(), false),
        (x0 + total * 0.51, total * 0.49, period.as_str(), true),
    ];
    for (bx, bw, t, chev) in boxes {
        cv.round_rect(
            bx + 0.5,
            y0 + 0.5,
            bw - 1.0,
            ih - 1.0,
            0.0,
            None,
            Some((INPUT_BORDER_C, 1.0, None)),
        );
        let s = ctx.fonts.fit(&fnt, t, (bw - 30.0).max(0.0));
        base_text(
            cv,
            ctx,
            &s,
            fnt.clone(),
            p.value,
            bx + 6.7,
            y0 + 16.7,
            Anchor::Start,
        );
        if chev {
            chevron_down(cv, bx + bw - 17.0, y0 + 10.7, 8.0, 4.0, p.value, 0.8);
        }
    }
    if ctx.ix.on() {
        let popup = ctx.ix.popup(
            "relative",
            json!({"range": get(rel, "range"), "duration": get(rel, "duration"), "period": get(rel, "period")}),
        );
        cv.hit(ctx.ix.hit(
            HitShape::Rect {
                x: x0,
                y: y0,
                w: total,
                h: ih,
            },
            popup,
            Vec::new(),
        ));
    }
    let y1 = y0 + ih + 10.7;
    // the days the settings cover (`relative.from` / `to`, resolved against today by the
    // snapshot), else "No active filter"
    let covered = match (get(rel, "from"), get(rel, "to")) {
        (a, b) if a.is_string() && b.is_string() => format!("{} - {}", fmt(a), fmt(b)),
        _ => String::new(),
    };
    if y1 + 12.0 <= b.h && (!set || !covered.is_empty()) {
        calendar_icon(cv, 9.0, y1, ITEM_C);
        if covered.is_empty() {
            base_text(cv, ctx, &w.no_filter, fnt, p.value, 25.7, y1 + 9.3, Anchor::Start);
        } else {
            let t = ctx.fonts.fit(&fnt, &covered, (b.w - 30.0).max(0.0));
            base_text(cv, ctx, &t, fnt, p.value, 25.7, y1 + 9.3, Anchor::Start);
        }
    }
}

// --- new list slicer (listSlicer) ------------------------------------------------------------

fn new_list(cv: &mut Canvas, ctx: &Ctx<'_>, b: Bx, st: &State, items: &Items<'_>) {
    let fnt = Font::new(&ctx.font, 8.0 * PT);
    let text_c = ctx.classic_ink(ctx.classes.fg, NEW_TEXT_C, ctx.fg);
    // single select by default (radio buttons); multi select shows check boxes
    let radio = st.single != Some(false);
    let (pitch, d) = (34.0f32, 16.0f32);
    let mut y = 9.4f32;
    // the rows that fit whole, from the reader's row when they overflow (#35)
    let room = b.h - y - d;
    let whole = if room < 0.0 {
        0
    } else {
        ((room / pitch).floor() as usize).saturating_add(1)
    };
    let (first, bar) = scrolled(cv, ctx, b, 0.0, items.len(), whole, pitch);
    let w_items = b.w - bar;
    for k in (first..items.len()).take(MAX_ITEMS) {
        if y + d > b.h {
            break;
        }
        let Some((x, s)) = items.get(k) else {
            // not held yet (#35)
            unread(cv, ctx, 25.0, y + d / 2.0, (w_items - 30.0) * 0.6);
            y += pitch;
            continue;
        };
        let shape = HitShape::Rect {
            x: 0.0,
            y: y - 9.0,
            w: w_items,
            h: pitch,
        };
        let state = items.state(st, k, x);
        let on = state == 1;
        let node = items.node(k);
        // (an item of several levels has its arrow before its box)
        let left = node.map_or(0.0, |n| {
            18.0 + LEVEL_INDENT * n.path.len().saturating_sub(1) as f32
        });
        let check = Check {
            label: s.clone(),
            state,
            radio,
            index: k,
            count: items.len(),
            per_row: 1,
            level: node.map(|n| (n.path.len(), n.open)),
        };
        let t = ctx.fonts.fit(&fnt, s, (w_items - 30.0 - left).max(0.0));
        cv.hit(
            ctx.ix
                .hit(shape, items.act(ctx, k, x), cut_tip(s, &t))
                .map(|h| h.checked(check)),
        );
        if let Some(n) = node {
            level_arrow(cv, ctx, n, (left - 14.0, y + 1.3), (y - 9.0, pitch));
        }
        if radio {
            cv.circle(
                left + 1.0 + d / 2.0,
                y + d / 2.0,
                d / 2.0 - 0.5,
                None,
                Some((text_c, 1.0)),
            );
            if on {
                cv.circle(
                    left + 1.0 + d / 2.0,
                    y + d / 2.0,
                    d / 4.0,
                    Some((text_c, 1.0)),
                    None,
                );
            }
        } else if on {
            cv.round_rect(left + 1.0, y, d, d, 2.0, Some((text_c, 1.0)), None);
        } else {
            cv.round_rect(
                left + 1.5,
                y + 0.5,
                d - 1.0,
                d - 1.0,
                2.0,
                None,
                Some((text_c, 1.0, None)),
            );
            if state == 2 {
                cv.rect(left + 5.0, y + d / 2.0 - 1.0, d - 8.0, 2.0, text_c, 1.0);
            }
        }
        base_text(
            cv,
            ctx,
            &t,
            fnt.clone(),
            text_c,
            left + 25.0,
            y + d / 2.0 + 4.7,
            Anchor::Start,
        );
        y += pitch;
    }
}

// --- button slicer (advancedSlicerVisual) ----------------------------------------------------

fn buttons(cv: &mut Canvas, ctx: &Ctx<'_>, b: Bx, st: &State, items: &Items<'_>) {
    let fnt = Font::new(&ctx.font, 8.0 * PT).weight(600);
    let text_c = ctx.classic_ink(ctx.classes.fg, NEW_TEXT_C, ctx.fg);
    let n = items.len().max(1);
    let gap = 8.0f32;
    let cols = n.min(((b.w + gap) / 100.0).floor().max(1.0) as usize).max(1);
    let rows = n.div_ceil(cols);
    // the rows share the height down to a least tile height; past it they scroll by rows of
    // tiles from the reader's row (#35)
    let fit = (((b.h + gap) / (MIN_TILE_H + gap)).floor() as usize).max(1);
    let whole = rows.min(fit);
    let bh = ((b.h + gap) / whole as f32 - gap).max(4.0);
    let (first, bar) = scrolled(cv, ctx, b, 0.0, rows, whole, bh + gap);
    let bw = ((b.w - bar + gap) / cols as f32 - gap).max(4.0);
    let skip = first.saturating_mul(cols);
    for index in (skip..items.len()).take(MAX_ITEMS) {
        let k = index.saturating_sub(skip);
        let (cx, cy) = ((k % cols) as f32 * (bw + gap), (k / cols) as f32 * (bh + gap));
        if cy >= b.h {
            break;
        }
        let Some((x, s)) = items.get(index) else {
            // not held yet (#35)
            unread(cv, ctx, cx + 13.0, cy + bh / 2.0, (bw - 26.0) * 0.6);
            continue;
        };
        let shape = HitShape::Rect {
            x: cx,
            y: cy,
            w: bw,
            h: bh,
        };
        let on = items.state(st, index, x) == 1;
        let check = Check {
            label: s.clone(),
            state: u8::from(on),
            radio: st.single == Some(true) || st.strict,
            index,
            count: items.len(),
            per_row: cols,
            level: None,
        };
        let t = ctx.fonts.fit(&fnt, s, (bw - 26.0).max(0.0));
        cv.hit(
            ctx.ix
                .hit(shape, items.act(ctx, index, x), cut_tip(s, &t))
                .map(|h| h.checked(check)),
        );
        let fill = if on { Some((TILE_ON_C, 1.0)) } else { None };
        cv.round_rect(
            cx + 0.5,
            cy + 0.5,
            bw - 1.0,
            bh - 1.0,
            0.0,
            fill,
            Some((BUTTON_BORDER_C, 1.0, None)),
        );
        let c = if on { Rgb::WHITE } else { text_c };
        base_text(
            cv,
            ctx,
            &t,
            fnt.clone(),
            c,
            cx + 13.0,
            cy + bh / 2.0 + 3.7,
            Anchor::Start,
        );
    }
}

// --- text slicer (textSlicer) ------------------------------------------------------------------

fn arrow_right(cv: &mut Canvas, x: f32, y: f32, w: f32, c: Rgb) {
    let h = w * 0.6;
    cv.line(x, y, x + w, y, c, 1.0, None);
    if let Some(path) = poly(
        &[
            (x + w - h / 2.0, y - h / 2.0),
            (x + w, y),
            (x + w - h / 2.0, y + h / 2.0),
        ],
        false,
    ) {
        cv.stroke(&path, c, 1.0, 1.0, None);
    }
}

fn text_slicer(cv: &mut Canvas, ctx: &Ctx<'_>, b: Bx, st: &State, name: &str) {
    let w = words(ctx);
    let fnt = Font::new(&ctx.font, 10.0 * PT);
    cv.round_rect(
        0.5,
        0.5,
        (b.w - 1.0).max(1.0),
        (b.h - 1.0).max(1.0),
        0.0,
        None,
        Some((RULE_C, 1.0, None)),
    );
    let (y0, h) = (4.4f32, 26.0f32);
    if y0 + h > b.h + 4.0 {
        return;
    }
    // the drop-down button (match kind), the field, the clear cross and the apply arrow
    cv.rect(9.7, y0, 23.3, h, FIELD_C, 1.0);
    chevron_down(cv, 17.3, y0 + 11.0, 8.0, 4.4, TILE_ON_C, 1.6);
    let (fx, fr) = (34.6f32, (b.w - 34.6).max(40.0));
    let popup = ctx.ix.popup("text", json!({"text": st.search}));
    cv.hit(ctx.ix.hit(
        HitShape::Rect {
            x: 0.0,
            y: 0.0,
            w: b.w,
            h: b.h.max(1.0),
        },
        popup,
        Vec::new(),
    ));
    let typed = !st.search.is_empty();
    if typed {
        cv.rect(fx, y0, fr - fx, h, FIELD_C, 1.0);
        let cx = fr - 11.0;
        cv.line(cx - 4.5, y0 + 8.5, cx + 4.5, y0 + 17.5, ITEM_C, 1.0, None);
        cv.line(cx - 4.5, y0 + 17.5, cx + 4.5, y0 + 8.5, ITEM_C, 1.0, None);
    }
    let (t, c) = if typed {
        (st.search.clone(), TILE_ON_C)
    } else {
        // the hint: the theme's `foregroundNeutralSecondary` class when it sets one
        (
            format!("{} {}", w.enter, name),
            ctx.classes.secondary.unwrap_or(ITEM_C),
        )
    };
    let t = ctx.fonts.fit(&fnt, &t, (fr - fx - 30.0).max(0.0));
    base_text(cv, ctx, &t, fnt, c, fx + 7.0, y0 + 18.0, Anchor::Start);
    arrow_right(cv, (b.w - 31.0).max(fr), y0 + 12.0, 20.0, ARROW_C);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::FontBook;
    use crate::data::{dataset, vis_format};
    use serde_json::json;

    fn render(v: &Value, w: f32, h: f32) -> Canvas {
        render_in(v, w, h, Value::Null)
    }

    fn render_in(v: &Value, w: f32, h: f32, theme: Value) -> Canvas {
        let fonts = FontBook::bundled_only();
        let snap = json!({"report": {"theme": theme, "pages": []}});
        let ctx = Ctx::new(&snap, &fonts, None);
        let kind = match sk(v, "type") {
            "listSlicer" => "list",
            "advancedSlicerVisual" => "tiles",
            "textSlicer" => "text",
            _ => "slicer",
        };
        let ds = dataset(v, &ctx);
        let f = vis_format(v, "slicer", &ctx);
        let mut cv = Canvas::new(w, h, 1.0).unwrap();
        slicer_v2(&mut cv, &ds, Bx { w, h }, &f, &ctx, v, kind);
        cv
    }

    fn visual(ty: &str, col: Value, rows: Value, slicer: Value) -> Value {
        json!({"type": ty, "name": "s", "x": 0, "y": 0, "width": 240, "height": 200,
               "fields": [{"role": "Values", "kind": "column", "table": "T", "name": col["name"]}],
               "data": {"status": "ok", "columns": [col], "rows": rows}, "slicer": slicer})
    }

    fn text_col() -> Value {
        json!({"name": "Region", "role": "Values", "kind": "column", "data_type": "string"})
    }

    fn regions() -> Value {
        json!([["North"], ["South"], ["East"]])
    }

    /// Darkest grey in a rectangle (0 black .. 255 white over white).
    fn darkest(cv: &Canvas, x0: f32, y0: f32, x1: f32, y1: f32) -> u8 {
        let mut d = 255u8;
        for y in (y0 as u32)..(y1 as u32) {
            for x in (x0 as u32)..(x1 as u32) {
                if let Some(p) = cv.pm.pixel(x, y) {
                    // premultiplied over white
                    let a = p.alpha();
                    let g = ((p.red() as u32 + p.green() as u32 + p.blue() as u32) / 3) as u8;
                    let over = 255u32.saturating_sub(a as u32) + g as u32;
                    d = d.min(over.min(255) as u8);
                }
            }
        }
        d
    }

    /// The list, button and text slicers draw their field name as a header when the container
    /// has no title: its line box starts inside the slicer, so no edge cuts its letters.
    #[test]
    fn the_new_slicers_header_is_drawn_whole() {
        for ty in ["listSlicer", "advancedSlicerVisual", "textSlicer"] {
            let v = visual(ty, text_col(), regions(), Value::Null);
            let cv = render(&v, 240.0, 160.0);
            let head = cv.texts.iter().find(|r| r.text == "Region");
            let head = head.unwrap_or_else(|| panic!("{ty}: no header in {:?}", cv.texts));
            assert!(head.y >= -0.5 && head.y + head.h <= 160.0, "{ty}: {head:?}");
            // the items start under it
            let below = cv.texts.iter().filter(|r| r.text != "Region");
            for r in below {
                assert!(
                    r.y + 0.2 * r.h >= head.y + 0.8 * head.h,
                    "{ty}: {r:?} over {head:?}"
                );
            }
        }
    }

    #[test]
    fn list_boxes_show_the_selection() {
        let v = visual(
            "slicer",
            text_col(),
            regions(),
            json!({"mode": "list", "selected": ["South"]}),
        );
        let cv = render(&v, 230.0, 190.0);
        // header ink, an empty box (row 1: only its border), a filled box (row 2)
        assert!(darkest(&cv, 9.0, 3.0, 60.0, 16.0) < 80);
        assert!(
            darkest(&cv, 10.0, 25.0, 19.0, 33.0) > 200,
            "row 1 box is empty inside"
        );
        assert!(darkest(&cv, 10.0, 44.0, 19.0, 52.0) < 60, "row 2 box is filled");
    }

    /// A list slicer in the Fluent 2 base theme takes the geometry Power BI Desktop 2.160.1233.0
    /// drew (tests/desktop/fluent2_parts.json): 16.8 px boxes at x 8, 38 px apart, a grey outline
    /// and a dark fill; single select draws round radio buttons and no "Select all" row.
    #[test]
    fn a_fluent2_list_slicer_takes_desktops_boxes_and_radio_buttons() {
        let rec: Value = serde_json::from_str(include_str!("../tests/desktop/fluent2_parts.json")).unwrap();
        let sl = &rec["slicer"];
        let num = |v: &Value| v.as_f64().unwrap() as f32;
        let (pitch, size, bx) = (
            num(&sl["item_pitch"]),
            num(&sl["box"]["size"]),
            num(&sl["box"]["x"]),
        );
        // the first item's top (under the header), the box inside the item
        let top0 = num(&sl["first_item_top"]) + num(&sl["box"]["top_in_item"]);
        let theme = json!({"fluent2": true, "foreground": "#242424", "background": "#FFFFFF"});
        for strict in [false, true] {
            let v = visual(
                "slicer",
                text_col(),
                regions(),
                json!({"mode": "list", "selected": ["North"], "select_all": strict, "strict_single": strict}),
            );
            let cv = render_in(&v, 230.0, 190.0, theme.clone());
            let (mut filled, mut empty) = (0, 0);
            for k in 0..3 {
                let y = top0 + pitch * k as f32;
                let (cx, cy) = (bx + size / 2.0, y + size / 2.0);
                let centre = darkest(&cv, cx - 1.5, cy - 1.5, cx + 1.5, cy + 1.5);
                // the outline's left side: the box's edge, or the smaller ring's
                let inset = if strict {
                    (size - num(&sl["single_select"]["ring"])) / 2.0
                } else {
                    0.0
                };
                let edge = darkest(&cv, bx + inset - 0.5, cy - 1.5, bx + inset + 1.5, cy + 1.5);
                let corner = darkest(&cv, bx + 0.2, y + 0.2, bx + 1.5, y + 1.5);
                if centre < 60 {
                    filled += 1;
                } else if centre > 220 && (80..200).contains(&edge) {
                    empty += 1;
                }
                // a box has its corner inked, a radio button's ring leaves it white
                assert_eq!(corner > 230, strict, "item {k}, strict {strict}: corner {corner}");
            }
            assert_eq!((filled, empty), (1, 2), "strict {strict}");
        }
    }

    /// A list slicer's boxes, empty or partly selected ("Select all"), are outlined at 3:1 at
    /// least on the background of every built-in theme, light and dark (G222; WCAG 1.4.11).
    #[test]
    fn list_boxes_read_at_three_to_one_in_every_built_in_theme() {
        let fonts = FontBook::bundled_only();
        let v = visual(
            "slicer",
            text_col(),
            regions(),
            json!({"mode": "list", "selected": ["North"], "select_all": true}),
        );
        for t in bicraft_visuals::BUILTIN_THEMES {
            let theme: Value = serde_json::from_str(t.json).unwrap();
            let bg = theme["background"].as_str().unwrap();
            let snap = json!({"report": {"theme": theme, "pages": []}});
            let ctx = Ctx::new(&snap, &fonts, None);
            let st = state(&v, "list", &ctx);
            let p = pal(&ctx, &st);
            for box_state in [0u8, 2] {
                let Rgb(r, g, b) = box_edge(box_state, p, ctx.classic);
                let edge = format!("#{r:02X}{g:02X}{b:02X}");
                let c = crate::look::contrast(&edge, bg);
                assert!(c >= 3.0, "{}: box {box_state} {edge} on {bg} is {c:.2}:1", t.id);
            }
        }
    }

    /// A slicer's ticks, a click's mark and a colour set for a value go to that value alone, as the
    /// model's language tells values apart: `ILIK` is not `ilik` in Turkish, nor `École` `école`
    /// in en-US (G293).
    #[test]
    fn a_value_is_found_by_the_models_language() {
        for (culture, picked, same, other) in [
            ("tr-TR", "ILIK", "ılık", "ilik"),
            ("fr-FR", "École", "école", "Ecole"),
            ("en-US", "Ecole", "ECOLE", "école"),
            ("en-US", "École", "École", "école"),
        ] {
            let mut v = visual(
                "slicer",
                text_col(),
                json!([[same], [other]]),
                json!({"mode": "list", "selected": [picked]}),
            );
            v["interaction"] = json!({"selected": {"points": [[{"c": 0, "v": picked}]]}});
            v["format"] = json!({"series_colors": [{"column": 0, "value": picked, "color": "#010203"}]});
            let fonts = FontBook::bundled_only();
            let snap = json!({"model": {"culture": culture}, "report": {"theme": Value::Null, "pages": []}});
            let ctx = Ctx::new(&snap, &fonts, None);
            ctx.ix.enter("p", &v, ctx.identity);
            let ds = dataset(&v, &ctx);
            let (_, items) = choices(&v, &ds, &ctx).unwrap();
            let ticked: Vec<(String, bool)> = items.into_iter().map(|(_, l, on)| (l, on)).collect();
            assert_eq!(
                ticked,
                [(same.to_string(), true), (other.to_string(), false)],
                "{culture} {picked}"
            );
            let f = vis_format(&v, "slicer", &ctx);
            for (x, is) in [(same, true), (other, false)] {
                let marked = ctx.ix.selected(&vec![(0, json!(x))]);
                assert_eq!(marked, Some(is), "{culture} {picked}: {x} marked");
                let coloured = f.colors.of_value(ctx.identity, &json!(x)).is_some();
                assert_eq!(coloured, is, "{culture} {picked}: {x} coloured");
            }
        }
    }

    /// BIcraft's own slicer ticks the value the filter names by another spelling (G369).
    #[test]
    fn the_packs_slicer_ticks_a_value_by_the_models_language() {
        let mut v = visual(
            "bicraftSlicer",
            json!({"name": "Kind", "role": "field", "data_type": "string"}),
            json!([["École"], ["Ecole"]]),
            json!({"mode": "list", "selected": ["école"]}),
        );
        v["chart_pack"] = json!({"kind": "slicer", "options": {}});
        let fonts = FontBook::bundled_only();
        let snap = json!({"model": {"culture": "fr-FR"}, "report": {"theme": Value::Null, "pages": []}});
        let mut ctx = Ctx::new(&snap, &fonts, None);
        ctx.ix = crate::hits::Ix::new(true);
        ctx.ix.enter("p", &v, ctx.identity);
        let ds = dataset(&v, &ctx);
        let mut cv = Canvas::new(200.0, 200.0, 1.0).unwrap();
        crate::chart_pack::body(&mut cv, &v, &ds, Bx { w: 200.0, h: 200.0 }, &ctx).unwrap();
        let on: Vec<(String, u8)> = cv
            .hits
            .iter()
            .filter_map(|h| h.check.as_ref().map(|c| (c.label.clone(), c.state)))
            .collect();
        assert_eq!(on, [("École".to_string(), 1), ("Ecole".to_string(), 0)]);
    }

    /// A list slicer row's whole width is its click target, and a label cut with an ellipsis
    /// shows whole in the row's tooltip (G222).
    #[test]
    fn a_cut_list_label_shows_whole_in_its_tooltip() {
        let long = "A region whose name is far too long for the slicer";
        for ty in ["slicer", "listSlicer"] {
            let v = visual(
                ty,
                text_col(),
                json!([["North"], [long]]),
                json!({"mode": "list"}),
            );
            let fonts = FontBook::bundled_only();
            let snap = json!({"report": {"theme": Value::Null, "pages": []}});
            let mut ctx = Ctx::new(&snap, &fonts, None);
            ctx.ix = crate::hits::Ix::new(true);
            ctx.ix.enter("p", &v, ctx.identity);
            let kind = if ty == "listSlicer" { "list" } else { "slicer" };
            let ds = dataset(&v, &ctx);
            let f = vis_format(&v, "slicer", &ctx);
            let mut cv = Canvas::new(120.0, 200.0, 1.0).unwrap();
            slicer_v2(&mut cv, &ds, Bx { w: 120.0, h: 200.0 }, &f, &ctx, &v, kind);
            let rows: Vec<_> = cv.hits.iter().filter(|h| h.check.is_some()).collect();
            let label = |h: &crate::hits::Hit| h.check.as_ref().unwrap().label.clone();
            let north = rows.iter().find(|h| label(h) == "North").expect("North's row");
            let cut = rows.iter().find(|h| label(h) == long).expect("the long row");
            assert!(north.tip.is_empty(), "{ty}: {:?}", north.tip);
            assert_eq!(cut.tip, vec![(String::new(), long.to_string())], "{ty}");
            // the row's target spans the box and the label
            let HitShape::Rect { x, w, .. } = cut.shape else {
                panic!("{ty}: {:?}", cut.shape)
            };
            assert!(x <= 1.0 && x + w >= 100.0, "{ty}: {:?}", cut.shape);
            assert!(
                cv.texts.iter().any(|t| t.text.ends_with('…')),
                "{ty}: {:?}",
                cv.texts
            );
        }
    }

    #[test]
    fn select_all_and_search_rows() {
        let v = visual(
            "slicer",
            text_col(),
            regions(),
            json!({"mode": "list", "selected": ["North"], "select_all": true, "search": "o", "match": "contains"}),
        );
        let cv = render(&v, 230.0, 190.0);
        // the search rule under the search row
        assert!(darkest(&cv, 100.0, 38.0, 200.0, 41.0) < 230);
        // "Select all" is partial: a light grey square inside its box
        let inner = darkest(&cv, 11.0, 47.0, 18.0, 54.0);
        assert!(inner > 150 && inner < 230, "partial select-all box: {inner}");
    }

    #[test]
    fn dropdown_texts() {
        for (sel, inv) in [
            (json!([]), false),
            (json!(["North"]), false),
            (json!(["North", "East"]), true),
        ] {
            let v = visual(
                "slicer",
                text_col(),
                regions(),
                json!({"mode": "dropdown", "selected": sel, "inverted": inv}),
            );
            let cv = render(&v, 230.0, 60.0);
            assert!(darkest(&cv, 10.0, 30.0, 120.0, 48.0) < 160, "dropdown text drawn");
            assert!(darkest(&cv, 205.0, 33.0, 220.0, 42.0) < 200, "chevron drawn");
        }
    }

    #[test]
    fn range_modes_draw_inputs_and_handles() {
        let col = json!({"name": "Qty", "role": "Values", "kind": "column", "data_type": "int64"});
        let rows = json!([[3], [9], [25]]);
        for (mode, left_handle, right_handle) in [
            ("between", true, true),
            ("before", false, true),
            ("after", true, false),
        ] {
            let v = visual("slicer", col.clone(), rows.clone(), json!({"mode": mode}));
            let cv = render(&v, 290.0, 110.0);
            assert_eq!(
                darkest(&cv, 6.0, 58.0, 11.0, 62.0) < 150,
                left_handle,
                "{mode} left"
            );
            assert_eq!(
                darkest(&cv, 278.0, 58.0, 283.0, 62.0) < 150,
                right_handle,
                "{mode} right"
            );
        }
        // a selected range moves the handles inward
        let v = visual(
            "slicer",
            col,
            rows,
            json!({"mode": "between", "range": {"from": 9, "to": 20}}),
        );
        let cv = render(&v, 290.0, 110.0);
        assert!(
            darkest(&cv, 6.0, 58.0, 11.0, 63.0) > 200,
            "no handle at the start"
        );
    }

    /// A range slicer under a Fluent 2 base theme draws Desktop's round handles (Power BI Desktop
    /// 2.161.732.0, tests/desktop/rendertest.json `fluent2_layout.range_slicer`): down the
    /// column through the first handle's centre, its outline above and below a light centre.
    #[test]
    fn a_fluent2_range_slicer_draws_desktops_round_handles() {
        let rec: Value = serde_json::from_str(include_str!("../tests/desktop/rendertest.json")).unwrap();
        let r = &rec["fluent2_layout"]["range_slicer"];
        let num = |k: &str| r[k].as_f64().unwrap() as f32;
        let col = json!({"name": "Qty", "role": "Values", "kind": "column", "data_type": "int64"});
        let v = visual("slicer", col, json!([[3], [9], [25]]), json!({"mode": "between"}));
        for (theme, fluent2) in [(json!({"fluent2": true}), true), (Value::Null, false)] {
            let cv = render_in(&v, 300.0, 120.0, theme);
            let x = num("start");
            // the dark runs down that column, under the value boxes
            let mut runs: Vec<(f32, f32)> = Vec::new();
            for y in 40..120 {
                let y = y as f32;
                if darkest(&cv, x, y, x + 1.0, y + 1.0) < 120 {
                    match runs.last_mut() {
                        Some(last) if last.1 + 1.0 >= y => last.1 = y,
                        _ => runs.push((y, y)),
                    }
                }
            }
            let ring = runs.len() == 2
                && runs.windows(2).all(|w| {
                    ((w[1].0 + w[1].1 - w[0].0 - w[0].1) / 2.0
                        - (num("handle_px") - num("handle_outline_px")))
                    .abs()
                        < 2.0
                });
            assert_eq!(ring, fluent2, "fluent2 {fluent2}: {runs:?}");
        }
    }

    /// G64: a what-if parameter's slicer is one value box and a slider with one handle, at the
    /// selected value, else at the default.
    #[test]
    fn the_single_value_slider_has_one_handle_at_the_value() {
        let col = json!({"name": "Rate", "role": "Values", "kind": "column", "data_type": "int64"});
        let rows = json!([[0], [2], [4], [6], [8], [10]]);
        // the track runs from 8.3 to 280 px in a 290 px wide slicer; the handle is at y 53 to 68
        let handle_at = |slicer: Value| {
            let cv = render(&visual("slicer", col.clone(), rows.clone(), slicer), 290.0, 110.0);
            let dark = |x: f32| darkest(&cv, x - 3.0, 56.0, x + 3.0, 59.0) < 150;
            (dark(8.3 + 0.2 * 271.7), dark(8.3 + 0.8 * 271.7), dark(280.0))
        };
        assert_eq!(
            handle_at(json!({"mode": "single", "selected": [8]})),
            (false, true, false)
        );
        assert_eq!(
            handle_at(json!({"mode": "single", "default": 2})),
            (true, false, false)
        );
    }

    #[test]
    fn a_date_slicer_without_a_mode_is_a_range() {
        // Power BI Desktop 2.159.1231.0 (2026-11-24) drew a slicer on a date and on a date-time
        // column, written without a mode, as the between range (two date inputs and a slider)
        for (ty, fmt, rows) in [
            (
                "dateTime",
                "Long Date",
                json!([
                    ["2026-01-05T00:00:00"],
                    ["2026-03-02T00:00:00"],
                    ["2026-06-01T00:00:00"]
                ]),
            ),
            (
                "dateTime",
                "General Date",
                json!([["2026-01-05T00:00:00"], ["2026-01-06T14:30:00"]]),
            ),
        ] {
            let col = json!({"name": "Day", "role": "Values", "kind": "column", "data_type": ty, "format_string": fmt});
            let v = visual("slicer", col, rows, json!({}));
            let cv = render(&v, 290.0, 150.0);
            assert!(
                darkest(&cv, 6.0, 58.0, 11.0, 62.0) < 150,
                "{fmt}: the left handle"
            );
        }
    }

    #[test]
    fn tiles_relative_and_new_slicers_draw() {
        let cases = [
            (
                "slicer",
                json!({"mode": "tile", "selected": ["East"]}),
                590.0,
                70.0,
            ),
            ("slicer", json!({"mode": "relative"}), 390.0, 110.0),
            (
                "listSlicer",
                json!({"mode": "list", "selected": ["North"]}),
                270.0,
                270.0,
            ),
            ("advancedSlicerVisual", json!({"mode": "tile"}), 590.0, 170.0),
            (
                "textSlicer",
                json!({"mode": "text", "search": "or", "match": "contains"}),
                290.0,
                50.0,
            ),
            ("textSlicer", json!({"mode": "text"}), 290.0, 50.0),
        ];
        for (ty, sl, w, h) in cases {
            let v = visual(ty, text_col(), regions(), sl);
            let cv = render(&v, w, h);
            assert!(darkest(&cv, 0.0, 0.0, w, h) < 120, "{ty} draws");
        }
    }

    #[test]
    fn header_text_replaces_the_field_name() {
        let v = visual(
            "slicer",
            text_col(),
            regions(),
            json!({"mode": "dropdown", "header_text": "Area"}),
        );
        let cv = render(&v, 230.0, 60.0);
        let t: Vec<&str> = cv.texts.iter().map(|r| r.text.as_str()).collect();
        assert!(t.contains(&"Area") && !t.contains(&"Region"), "{t:?}");
    }

    #[test]
    fn snapshot_settings_are_used() {
        // header switched off: the first row moves up to the top
        let v = visual(
            "slicer",
            text_col(),
            regions(),
            json!({"mode": "list", "header_show": false}),
        );
        let cv = render(&v, 230.0, 190.0);
        assert!(
            darkest(&cv, 9.0, 3.0, 60.0, 16.0) < 120,
            "first row drawn where the header was"
        );
        // relative settings fill the boxes and drop the "no filter" line
        let col = json!({"name": "Day", "role": "Values", "kind": "column", "data_type": "dateTime"});
        let rows = json!([["2025-01-01"], ["2025-02-01"]]);
        let rel =
            json!({"mode": "relative", "relative": {"range": "next", "duration": 3, "period": "months"}});
        let cv = render(&visual("slicer", col.clone(), rows.clone(), rel), 390.0, 110.0);
        assert!(darkest(&cv, 9.0, 60.0, 200.0, 75.0) > 240, "no 'no filter' line");
        // the domain sets the slider ends: a range starting at the domain minimum has its handle
        // at the start even though the rows begin later
        let dom = json!({"mode": "between", "range": {"from": "2024-01-01", "to": "2025-02-01"},
                         "domain": {"min": "2024-01-01", "max": "2025-02-01"}});
        let cv = render(&visual("slicer", col, rows, dom), 290.0, 110.0);
        assert!(
            darkest(&cv, 6.0, 58.0, 11.0, 62.0) < 150,
            "handle at the domain start"
        );
    }

    #[test]
    fn relative_covered_days_and_filter_only_ranges() {
        let col = json!({"name": "Day", "role": "Values", "kind": "column", "data_type": "dateTime"});
        let rows = json!([["2025-01-01"], ["2025-02-01"]]);
        // the covered days replace "No active filter" under the inputs
        let rel = json!({"mode": "relative", "relative": {"range": "last", "duration": 7, "period": "days",
                         "from": "2026-10-08", "to": "2026-10-14"}});
        let cv = render(&visual("slicer", col.clone(), rows.clone(), rel), 390.0, 110.0);
        assert!(darkest(&cv, 25.0, 60.0, 150.0, 75.0) < 120, "covered days drawn");
        assert_eq!(
            period_word("Calendar Years", true, false),
            Some("Années (calendaires)")
        );
        assert_eq!(period_word("months", false, false), Some("Months"));
        assert_eq!(period_word("weeks", true, true), Some("Semaine"));
        assert_eq!(period_word("fortnights", false, false), None);
        // the snapshot's words first, of the period or of the one after "This"
        let strings =
            json!({"period_calendarmonths": "か月（暦）", "period_weeks": "週間", "this_weeks": "週"});
        let snap = json!({"ui": {"strings_language": "ja", "strings": strings}});
        let fonts = FontBook::bundled_only();
        let ctx = Ctx::new(&snap, &fonts, None);
        let said = |p: &str, this: bool| period_text(&ctx, p, false, this).unwrap();
        assert_eq!(said("calendar months", true), "か月（暦）");
        assert_eq!(
            (said("weeks", false), said("weeks", true)),
            ("週間".into(), "週".into())
        );
        // a range held by the filter only shows the whole domain: both handles at the ends
        let rg = json!({"mode": "between", "range": {"from": "2025-01-15", "filter_only": true},
                        "domain": {"min": "2025-01-01", "max": "2025-02-01"}});
        let cv = render(&visual("slicer", col, rows, rg), 290.0, 110.0);
        assert!(
            darkest(&cv, 6.0, 58.0, 11.0, 62.0) < 150,
            "handle at the domain start"
        );
    }

    #[test]
    fn hierarchy_slicer_shows_parents_with_chevrons() {
        let mut v = visual(
            "slicer",
            text_col(),
            json!([["A", "x"], ["A", "y"], ["B", "x"]]),
            json!({"mode": "list"}),
        );
        v["data"]["columns"] =
            json!([text_col(), {"name": "Sub", "role": "Values", "kind": "column", "data_type": "string"}]);
        let cv = render(&v, 230.0, 190.0);
        assert!(darkest(&cv, 11.0, 24.0, 16.0, 34.0) < 200, "chevron");
        assert!(darkest(&cv, 11.0, 62.0, 16.0, 72.0) > 240, "two parents only");
    }

    #[test]
    fn hostile_slicers_never_panic() {
        let long = "x".repeat(50_000);
        let rows: Vec<Value> = (0..2000).map(|i| json!([format!("v{i}")])).collect();
        let cases = [
            json!({"mode": "list", "selected": [null, 1, {"a": 1}], "search": long, "select_all": true}),
            json!({"mode": "between", "range": {"from": "zz", "to": [1]}}),
            json!({"mode": "before", "range": 5}),
            json!({"mode": "tile", "selected": rows.clone()}),
            json!({"mode": "nonsense"}),
            json!({"mode": "single", "selected": [null, "x"], "default": "zz", "domain": {"min": "a", "max": [1]}}),
            json!({"mode": "single", "selected": [1e308], "default": -1e308, "domain": {"min": 5, "max": 5}}),
            json!(null),
        ];
        for sl in cases {
            for ty in ["slicer", "listSlicer", "advancedSlicerVisual", "textSlicer"] {
                let v = visual(ty, text_col(), Value::Array(rows.clone()), sl.clone());
                for (w, h) in [(230.0, 190.0), (4.0, 4.0), (2000.0, 3.0)] {
                    let _ = render(&v, w, h);
                }
            }
        }
        // numbers: NaN-like and huge
        let col = json!({"name": "Amount", "role": "Values", "kind": "column", "data_type": "double"});
        let v = visual(
            "slicer",
            col,
            json!([[1e308], [-1e308], [null], ["x"]]),
            json!({"mode": "between"}),
        );
        let _ = render(&v, 290.0, 110.0);
        let v = visual(
            "slicer",
            json!({"name": "Amount", "role": "Values", "kind": "column", "data_type": "double"}),
            json!([[1e308], [-1e308], [null], ["x"]]),
            json!({"mode": "single", "selected": [1e308]}),
        );
        let _ = render(&v, 290.0, 110.0);
    }
}
